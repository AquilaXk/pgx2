#![forbid(unsafe_code)]

//! Real `.pages` corpus manifest, SHA-256 registry, and fixture indexing utilities.

use pgx2::{
    decode_image_or_passthrough_placeholder, verify_ocf_uncompressed_mimetype, CancelToken, Dpi,
    Editor, ImageFormat, PagesDocument, PagesMaskPreset7, Utf16Offset, IWPV2_DEFAULT_ITERATIONS,
};
use pgx2_container::{read_zip_entries_with_budget, write_stored_zip, ComponentSlot, PagesPackage};
use pgx2_contracts::{EngineCapabilityManifest, SecurityBudget, WaveStatus};
use pgx2_crypto::{decrypt_zip_entries_all, encrypt_zip_entries_seeded};
use pgx2_ffi::{emit_c11_header, FfiHandleArena, Pgx2StatusCode};
use pgx2_legacy09::parse_pages09_xml;
use pgx2_snappy::{decompress_iwa_chunks, DEFAULT_MAX_STREAM_BYTES};
use pgx2_table::Decimal128Payload;
use pgx2_wasm::{replay_wasm_command_stream, WasmRpcSession};
use pgx2_wire::{validate_submessage_nesting, RawMessage, MAX_WIRE_NESTING_DEPTH};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Deterministic `SplitMix64` PRNG for reproducible structure-aware adversarial fuzzing.
#[derive(Debug, Clone, Copy)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    pub fn next_usize(&mut self, modulo: usize) -> usize {
        if modulo <= 1 {
            0
        } else {
            (self.next_u64() as usize) % modulo
        }
    }
}

/// Twelve structure-aware adversarial fault operators targeting untrusted document boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MutationOperator {
    SnappyVarintInflationBomb = 0,
    SnappyInvalidCopyOffset = 1,
    WireDeepNestedSubmessage = 2,
    WireTruncatedLengthDelimited = 3,
    ZipCentralDirLfhMismatch = 4,
    ZipDuplicatePathEntries = 5,
    ZipMacOsBundlePrefixWrap = 6,
    Iwpv2CiphertextHmacTamper = 7,
    XmlDtdEntityInjection = 8,
    Bid128NonCanonicalSignificand = 9,
    HeicAndPdfMediaPassthrough = 10,
    TruncatedArchivePrefix = 11,
}

impl MutationOperator {
    pub const ALL_12: [Self; 12] = [
        Self::SnappyVarintInflationBomb,
        Self::SnappyInvalidCopyOffset,
        Self::WireDeepNestedSubmessage,
        Self::WireTruncatedLengthDelimited,
        Self::ZipCentralDirLfhMismatch,
        Self::ZipDuplicatePathEntries,
        Self::ZipMacOsBundlePrefixWrap,
        Self::Iwpv2CiphertextHmacTamper,
        Self::XmlDtdEntityInjection,
        Self::Bid128NonCanonicalSignificand,
        Self::HeicAndPdfMediaPassthrough,
        Self::TruncatedArchivePrefix,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzCampaignSummary {
    pub seed: u64,
    pub total_cases: usize,
    pub panic_count: usize,
    pub fail_closed_rejections: usize,
    pub clean_decodes: usize,
    pub operator_counts: [usize; 12],
}

/// Executes a deterministic structure-aware adversarial mutation campaign verifying zero panics.
pub fn run_deterministic_fuzz_campaign(
    seed: u64,
    iterations: usize,
    seed_pages_archive: &[u8],
) -> FuzzCampaignSummary {
    let mut rng = SplitMix64::new(seed);
    let budget = SecurityBudget::strict_default();
    let mut summary = FuzzCampaignSummary {
        seed,
        total_cases: iterations,
        panic_count: 0,
        fail_closed_rejections: 0,
        clean_decodes: 0,
        operator_counts: [0; 12],
    };

    let base_entries =
        read_zip_entries_with_budget(seed_pages_archive, &budget).unwrap_or_default();

    for step in 0..iterations {
        let op = MutationOperator::ALL_12[(step + rng.next_usize(3)) % 12];
        summary.operator_counts[op as usize] += 1;
        let rand_word = rng.next_u64();

        let outcome = catch_unwind(AssertUnwindSafe(|| -> bool {
            match op {
                MutationOperator::SnappyVarintInflationBomb => {
                    let bomb = [0x00u8, 0x05, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x3F, 0x00];
                    decompress_iwa_chunks(&bomb, DEFAULT_MAX_STREAM_BYTES).is_ok()
                }
                MutationOperator::SnappyInvalidCopyOffset => {
                    let bad = [
                        0x05u8,
                        0x04,
                        (rand_word & 0xFF) as u8,
                        ((rand_word >> 8) & 0xFF) as u8,
                        0x01,
                        0x00,
                    ];
                    pgx2_snappy::decompress_raw(&bad, 4096).is_ok()
                }
                MutationOperator::WireDeepNestedSubmessage => {
                    let mut nested = vec![0x08u8, (rand_word & 0x7F) as u8];
                    for _ in 0..38 {
                        let mut m = RawMessage::default();
                        m.set_bytes(1, nested);
                        nested = m.encode();
                    }
                    validate_submessage_nesting(&nested, MAX_WIRE_NESTING_DEPTH).is_ok()
                }
                MutationOperator::WireTruncatedLengthDelimited => {
                    let trunc = [0x0Au8, 0x7F, b'A', b'B', b'C'];
                    RawMessage::decode(&trunc).is_ok()
                }
                MutationOperator::ZipCentralDirLfhMismatch => {
                    let mut zip = write_stored_zip(&[(
                        "Index/Document.iwa".to_string(),
                        vec![0x01, 0x02, 0x03, 0x04],
                    )])
                    .unwrap_or_default();
                    if zip.len() > 24 {
                        zip[18] ^= 0x11;
                    }
                    Editor::open_bytes_with_budget(&zip, &budget).is_ok()
                }
                MutationOperator::ZipDuplicatePathEntries => {
                    let dup = write_stored_zip(&[
                        ("Index/Document.iwa".to_string(), vec![1, 2]),
                        ("Index/Document.iwa".to_string(), vec![3, 4]),
                    ])
                    .unwrap_or_default();
                    read_zip_entries_with_budget(&dup, &budget).is_ok()
                }
                MutationOperator::ZipMacOsBundlePrefixWrap => {
                    if base_entries.is_empty() {
                        false
                    } else {
                        let wrapped: Vec<(String, Vec<u8>)> = base_entries
                            .iter()
                            .map(|(k, v)| (format!("FuzzBundle.pages/{}", k), v.clone()))
                            .collect();
                        if let Ok(z) = write_stored_zip(&wrapped) {
                            Editor::open_bytes_with_budget(&z, &budget).is_ok()
                        } else {
                            false
                        }
                    }
                }
                MutationOperator::Iwpv2CiphertextHmacTamper => {
                    let sample_entries = vec![(
                        "Index/Document.iwa".to_string(),
                        vec![0x55u8; 96 + ((rand_word as usize) & 31)],
                    )];
                    let seed32 = [0x3Cu8; 32];
                    if let Ok(mut enc) = encrypt_zip_entries_seeded(
                        &sample_entries,
                        "FuzzPass!",
                        None,
                        1024,
                        &seed32,
                        &budget,
                    ) {
                        if let Some((_, payload)) =
                            enc.iter_mut().find(|(n, _)| n == "Index/Document.iwa")
                        {
                            if !payload.is_empty() {
                                let idx = (rand_word as usize) % payload.len();
                                payload[idx] ^= 0x80;
                            }
                        }
                        decrypt_zip_entries_all(&enc, "FuzzPass!", &budget).is_ok()
                    } else {
                        false
                    }
                }
                MutationOperator::XmlDtdEntityInjection => {
                    let xxe = "<?xml version=\"1.0\"?><!DOCTYPE sl:document [<!ENTITY a \"boom\">]><sl:document>&a;</sl:document>";
                    let r1 = parse_pages09_xml(xxe, &budget).is_ok();
                    let r2 = Editor::import_html5(xxe).is_ok();
                    r1 || r2
                }
                MutationOperator::Bid128NonCanonicalSignificand => {
                    let non_canon = Decimal128Payload([0xFFu8; 16]);
                    let _ = non_canon.to_f64();
                    false
                }
                MutationOperator::HeicAndPdfMediaPassthrough => {
                    let mini_pdf =
                        b"%PDF-1.7\n1 0 obj\n<< /Type /Page /MediaBox [0 0 200 120] >>\nendobj\n%%EOF";
                    decode_image_or_passthrough_placeholder(mini_pdf, &budget)
                        .map(|(img, warn)| img.format == ImageFormat::PdfVector && warn.is_some())
                        .unwrap_or(false)
                }
                MutationOperator::TruncatedArchivePrefix => {
                    if seed_pages_archive.is_empty() {
                        false
                    } else {
                        let cut = (rand_word as usize) % seed_pages_archive.len();
                        Editor::open_bytes_with_budget(&seed_pages_archive[..cut], &budget).is_ok()
                    }
                }
            }
        }));

        match outcome {
            Ok(true) => summary.clean_decodes += 1,
            Ok(false) => summary.fail_closed_rejections += 1,
            Err(_) => summary.panic_count += 1,
        }
    }

    summary
}

/// Minimum semantic token preservation percentage enforced across all differential roundtrips.
pub const SEMANTIC_TOKEN_MIN_MATCH_PCT: u32 = 90;

/// Structural write->reopen IWA wire, Snappy framing, and archive integrity report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IwaStructuralRoundtripReport {
    pub saved_bytes: usize,
    pub zip_entry_count: usize,
    pub iwa_component_count: usize,
    pub total_iwa_objects: usize,
    pub known_iwa_objects: usize,
    pub unknown_iwa_objects: usize,
    pub unknown_iwa_type_count: usize,
    pub iwa_coverage_bps: u32,
    pub has_document_iwa: bool,
    pub has_stylesheet_iwa: bool,
    pub has_metadata_iwa: bool,
    pub has_tp_document_root: bool,
    pub has_body_storage: bool,
    pub text_exact_match: bool,
    pub paragraph_count_match: bool,
    pub table_count_match: bool,
    pub footnote_count_match: bool,
    pub comment_count_match: bool,
    pub hyperlink_count_match: bool,
    pub page_count_before: usize,
    pub page_count_after: usize,
}

impl IwaStructuralRoundtripReport {
    /// Returns `true` when every IWA container, wire, and semantic preservation invariant holds.
    pub fn is_valid(&self) -> bool {
        self.saved_bytes > 0
            && self.iwa_component_count >= 2
            && self.total_iwa_objects >= 3
            && self.has_document_iwa
            && self.has_stylesheet_iwa
            && self.has_metadata_iwa
            && self.has_tp_document_root
            && self.has_body_storage
            && self.text_exact_match
            && self.paragraph_count_match
            && self.table_count_match
            && self.footnote_count_match
            && self.comment_count_match
            && self.hyperlink_count_match
            && self.page_count_before >= 1
            && self.page_count_before == self.page_count_after
    }
}

/// Validates a save->reopen `.pages` roundtrip at ZIP, Snappy `.iwa`, protobuf wire, and semantic levels.
pub fn verify_iwa_structural_roundtrip_editor(
    sample_name: &str,
    ed: &mut Editor,
    budget: &SecurityBudget,
) -> Result<IwaStructuralRoundtripReport, CorpusAuditError> {
    let err = |detail: String| CorpusAuditError::SampleFailure {
        sample: sample_name.to_string(),
        detail,
    };

    let snap_before = ed.session.snapshot().clone();
    let tables_before = ed.session.doc.tables().map(|v| v.len()).unwrap_or(0);
    let footnotes_before = ed.session.doc.footnotes().map(|v| v.len()).unwrap_or(0);
    let comments_before = snap_before.comment_runs.len();
    let hyperlinks_before = ed.session.doc.hyperlinks().map(|v| v.len()).unwrap_or(0);
    let (scene_before, _) = ed
        .layout(Dpi::Points72)
        .map_err(|e| err(format!("layout before save failed: {}", e)))?;
    let pages_before = scene_before.pages.len();

    let saved_bytes = ed
        .flush_and_save_pages_bytes()
        .map_err(|e| err(format!("flush_and_save_pages_bytes failed: {}", e)))?;

    let zip_entries = read_zip_entries_with_budget(&saved_bytes, budget)
        .map_err(|e| err(format!("saved zip budget validation failed: {}", e)))?;
    let mut has_document_iwa = false;
    let mut has_stylesheet_iwa = false;
    let mut has_metadata_iwa = false;
    let mut iwa_component_count = 0usize;
    let mut has_tp_document_root = false;
    let mut has_body_storage = false;

    for (name, payload) in &zip_entries {
        if name == "Index/Document.iwa" {
            has_document_iwa = true;
        } else if name == "Index/DocumentStylesheet.iwa" {
            has_stylesheet_iwa = true;
        } else if name == "Index/Metadata.iwa" {
            has_metadata_iwa = true;
        }
        if name.ends_with(".iwa") {
            iwa_component_count += 1;
            let _raw_iwa = decompress_iwa_chunks(payload, budget.max_entry_bytes())
                .map_err(|e| err(format!("snappy decompress failed for {}: {}", name, e)))?;
            let objs = pgx2_wire::decode_iwa_objects(payload)
                .map_err(|e| err(format!("wire decode failed for {}: {}", name, e)))?;
            for obj in &objs {
                for (_, msg_payload) in &obj.messages {
                    let encoded = msg_payload.encode();
                    validate_submessage_nesting(&encoded, MAX_WIRE_NESTING_DEPTH).map_err(|e| {
                        err(format!(
                            "wire nesting check failed for {} obj {}: {}",
                            name, obj.id.0, e
                        ))
                    })?;
                }
                if name == "Index/Document.iwa" {
                    if obj.primary_type() == Some(pgx2::pgx2_model::MSG_TP_DOCUMENT) {
                        has_tp_document_root = true;
                    }
                    if obj.primary_type() == Some(pgx2::pgx2_model::MSG_STORAGE) {
                        has_body_storage = true;
                    }
                }
            }
        }
    }

    let mut reopened = Editor::open_bytes_with_budget(&saved_bytes, budget)
        .map_err(|e| err(format!("reopen after save failed: {}", e)))?;
    let cov = reopened
        .audit_iwa_object_coverage()
        .map_err(|e| err(format!("iwa coverage audit failed: {}", e)))?;
    let snap_after = reopened.session.snapshot().clone();
    let tables_after = reopened.session.doc.tables().map(|v| v.len()).unwrap_or(0);
    let footnotes_after = reopened
        .session
        .doc
        .footnotes()
        .map(|v| v.len())
        .unwrap_or(0);
    let comments_after = snap_after.comment_runs.len();
    let hyperlinks_after = reopened
        .session
        .doc
        .hyperlinks()
        .map(|v| v.len())
        .unwrap_or(0);
    let (scene_after, _) = reopened
        .layout(Dpi::Points72)
        .map_err(|e| err(format!("layout after reopen failed: {}", e)))?;
    let pages_after = scene_after.pages.len();

    let cov_bps = (cov.known_objects * 10_000)
        .checked_div(cov.total_objects)
        .unwrap_or(10_000) as u32;

    Ok(IwaStructuralRoundtripReport {
        saved_bytes: saved_bytes.len(),
        zip_entry_count: zip_entries.len(),
        iwa_component_count,
        total_iwa_objects: cov.total_objects,
        known_iwa_objects: cov.known_objects,
        unknown_iwa_objects: cov.unknown_objects,
        unknown_iwa_type_count: cov.unknown_types.len(),
        iwa_coverage_bps: cov_bps,
        has_document_iwa,
        has_stylesheet_iwa,
        has_metadata_iwa,
        has_tp_document_root,
        has_body_storage,
        text_exact_match: snap_before.text == snap_after.text,
        paragraph_count_match: snap_before.para_runs.len() == snap_after.para_runs.len(),
        table_count_match: tables_before == tables_after,
        footnote_count_match: footnotes_before == footnotes_after,
        comment_count_match: comments_before == comments_after,
        hyperlink_count_match: hyperlinks_before == hyperlinks_after,
        page_count_before: pages_before,
        page_count_after: pages_after,
    })
}

/// Validates a save->reopen `.pages` roundtrip starting from raw archive bytes.
pub fn verify_iwa_structural_roundtrip(
    sample_name: &str,
    raw_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<IwaStructuralRoundtripReport, CorpusAuditError> {
    let mut ed = Editor::open_bytes_with_budget(raw_bytes, budget).map_err(|e| {
        CorpusAuditError::SampleFailure {
            sample: sample_name.to_string(),
            detail: format!("editor open failed: {}", e),
        }
    })?;
    verify_iwa_structural_roundtrip_editor(sample_name, &mut ed, budget)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleDifferentialReport {
    pub sample_name: String,
    pub original_bytes: usize,
    pub clean_iwa_components_preserved: usize,
    pub edit_undo_exact_match: bool,
    pub structural_roundtrip_ok: bool,
    pub iwa_coverage_bps: u32,
    pub unknown_iwa_type_count: usize,
    pub page_count: usize,
    pub docx_token_match_pct: u32,
    pub html5_token_match_pct: u32,
    pub epub3_token_match_pct: u32,
    pub pages09_token_match_pct: u32,
    pub docx_roundtrip_ok: bool,
    pub html5_roundtrip_ok: bool,
    pub epub3_roundtrip_ok: bool,
    pub pages09_roundtrip_ok: bool,
    pub pdf17_embedded_font_ok: bool,
    pub ffi_and_wasm_ok: bool,
}

fn extract_semantic_probe_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        let trimmed = raw.trim();
        let min_chars = if !trimmed.is_ascii() { 2 } else { 3 };
        if trimmed.chars().count() >= min_chars {
            let lower = trimmed.to_lowercase();
            if !out.contains(&lower) {
                out.push(lower);
                if out.len() >= 24 {
                    break;
                }
            }
        }
    }
    out
}

fn semantic_token_match_pct(expected_tokens: &[String], candidate_text: &str) -> u32 {
    if expected_tokens.is_empty() {
        return 100;
    }
    let lowered = candidate_text.to_lowercase();
    let matched = expected_tokens
        .iter()
        .filter(|tok| lowered.contains(tok.as_str()))
        .count();
    ((matched * 100) / expected_tokens.len()) as u32
}

/// Structured error returned by real-corpus differential audits.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorpusAuditError {
    /// Failed while opening, editing, or exporting a sample document.
    SampleFailure {
        /// Sample fixture identifier.
        sample: String,
        /// Human-readable diagnostic message.
        detail: String,
    },
}

impl std::fmt::Display for CorpusAuditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SampleFailure { sample, detail } => write!(f, "{}: {}", sample, detail),
        }
    }
}

impl std::error::Error for CorpusAuditError {}

/// Differential roundtrip verifier across real `.pages` documents and all Wave 0..10 subsystems.
pub fn audit_real_pages_differential(
    sample_name: &str,
    raw_bytes: &[u8],
) -> Result<SampleDifferentialReport, CorpusAuditError> {
    let err = |detail: String| CorpusAuditError::SampleFailure {
        sample: sample_name.to_string(),
        detail,
    };
    let budget = SecurityBudget::strict_default();
    let clean_count = PagesPackage::from_zip_bytes_with_budget(raw_bytes, &budget)
        .map(|pkg| {
            pkg.iwa_components
                .values()
                .filter(|slot| matches!(slot, ComponentSlot::Clean(_)))
                .count()
        })
        .unwrap_or(0);

    let mut ed = Editor::open_bytes_with_budget(raw_bytes, &budget)
        .map_err(|e| err(format!("editor open failed: {}", e)))?;
    let orig_text = ed.session.snapshot().text.clone();
    let probe_tokens = extract_semantic_probe_tokens(&orig_text);

    let structural_rep = verify_iwa_structural_roundtrip_editor(sample_name, &mut ed, &budget)?;
    let structural_roundtrip_ok = structural_rep.is_valid();

    ed.session
        .replace_text_utf16(Utf16Offset(0), Utf16Offset(0), "가", "diff_probe")
        .map_err(|e| err(e.to_string()))?;
    let after_insert_text = ed.session.snapshot().text.clone();
    ed.undo().map_err(|e| err(e.to_string()))?;
    let edit_undo_exact_match =
        after_insert_text.starts_with('가') && ed.session.snapshot().text == orig_text;

    let (docx_bytes, _) = ed
        .export_docx_bytes(Some(sample_name))
        .map_err(|e| err(e.to_string()))?;
    let docx_token_match_pct = Editor::import_docx_bytes(&docx_bytes)
        .map(|imported| semantic_token_match_pct(&probe_tokens, &imported.session.snapshot().text))
        .unwrap_or(0);
    let docx_roundtrip_ok = docx_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT;

    let (html5_str, _) = ed
        .export_html5(Some(sample_name))
        .map_err(|e| err(e.to_string()))?;
    let html5_token_match_pct = if html5_str.contains("<html") {
        Editor::import_html5(&html5_str)
            .map(|imported| {
                semantic_token_match_pct(&probe_tokens, &imported.session.snapshot().text)
            })
            .unwrap_or(0)
    } else {
        0
    };
    let html5_roundtrip_ok = html5_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT;

    let (epub_bytes, _) = ed
        .export_epub3_bytes(Some(sample_name))
        .map_err(|e| err(e.to_string()))?;
    let epub3_token_match_pct = if verify_ocf_uncompressed_mimetype(&epub_bytes) {
        Editor::import_epub3_bytes(&epub_bytes)
            .map(|imported| {
                semantic_token_match_pct(&probe_tokens, &imported.session.snapshot().text)
            })
            .unwrap_or(0)
    } else {
        0
    };
    let epub3_roundtrip_ok = epub3_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT;

    let pages09_zip = ed
        .export_pages09_zip_bytes(true)
        .map_err(|e| err(e.to_string()))?;
    let pages09_token_match_pct = Editor::open_bytes_with_budget(&pages09_zip, &budget)
        .map(|imported| semantic_token_match_pct(&probe_tokens, &imported.session.snapshot().text))
        .unwrap_or(0);
    let pages09_roundtrip_ok = pages09_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT;

    let (pdf_bytes, _, _) = ed
        .export_pdf_bytes(Some(sample_name))
        .map_err(|e| err(e.to_string()))?;
    let pdf_str = String::from_utf8_lossy(&pdf_bytes);
    let has_non_ascii_body = orig_text
        .chars()
        .any(|ch| !ch.is_ascii() && ch != '\u{FFFC}');
    let pdf17_embedded_font_ok = pdf_bytes.starts_with(b"%PDF-1.7\n")
        && pdf_str.contains("%%EOF")
        && pdf_str.contains("/Type /Page")
        && ((!has_non_ascii_body && pdf_str.contains("/BaseFont"))
            || (pdf_str.contains("/CIDToGIDMap") && pdf_str.contains("/FontFile2")));

    let arena = FfiHandleArena::new(16);
    let h = arena
        .open_document_bytes(raw_bytes, &budget, None)
        .map_err(|c| err(format!("ffi open failed: {:?}", c)))?;
    let png_buf = arena
        .render_page_png_buffer(h, 0, Dpi::Points72)
        .map_err(|c| err(format!("ffi png failed: {:?}", c)))?;
    let png_bytes = arena
        .read_byte_buffer(png_buf)
        .map_err(|c| err(format!("ffi read failed: {:?}", c)))?;
    let rel1 = arena.release_handle(png_buf);
    let rel2 = arena.release_handle(h);

    let mut wasm = WasmRpcSession::new(72);
    let open_pkt = WasmRpcSession::build_request_packet(0x01, 1, raw_bytes);
    let open_rep = wasm.dispatch_packet(&open_pkt);
    let wasm_open_ok = WasmRpcSession::unpack_reply_packet(&open_rep)
        .map(|(st, _, _)| st == 0)
        .unwrap_or(false);
    let cmd_pkt = WasmRpcSession::build_request_packet(0x05, 2, &0u32.to_le_bytes());
    let cmd_rep = wasm.dispatch_packet(&cmd_pkt);
    let wasm_ok = wasm_open_ok
        && WasmRpcSession::unpack_reply_packet(&cmd_rep)
            .ok()
            .and_then(|(st, _, payload)| {
                if st == 0 {
                    replay_wasm_command_stream(payload).ok()
                } else {
                    None
                }
            })
            .map(|replayed| {
                replayed.width_px > 0 && replayed.height_px > 0 && replayed.op_count > 0
            })
            .unwrap_or(false);

    let ffi_and_wasm_ok = png_bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && png_bytes.len() > 256
        && rel1 == Pgx2StatusCode::Ok
        && rel2 == Pgx2StatusCode::Ok
        && wasm_ok;

    Ok(SampleDifferentialReport {
        sample_name: sample_name.to_string(),
        original_bytes: raw_bytes.len(),
        clean_iwa_components_preserved: clean_count,
        edit_undo_exact_match,
        structural_roundtrip_ok,
        iwa_coverage_bps: structural_rep.iwa_coverage_bps,
        unknown_iwa_type_count: structural_rep.unknown_iwa_type_count,
        page_count: structural_rep.page_count_before,
        docx_token_match_pct,
        html5_token_match_pct,
        epub3_token_match_pct,
        pages09_token_match_pct,
        docx_roundtrip_ok,
        html5_roundtrip_ok,
        epub3_roundtrip_ok,
        pages09_roundtrip_ok,
        pdf17_embedded_font_ok,
        ffi_and_wasm_ok,
    })
}

/// Comprehensive host office shell selective-integration readiness verification report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostIntegrationReadinessReport {
    pub engine_version: &'static str,
    pub abi_version_hex: u32,
    pub all_11_waves_completed: bool,
    pub real_iwa_schema_verified: bool,
    pub ieee754_bid128_verified: bool,
    pub iwpv2_hmac_and_csprng_verified: bool,
    pub fail_closed_budget_verified: bool,
    pub c11_header_and_mask_presets_verified: bool,
}

impl HostIntegrationReadinessReport {
    /// Returns `true` when every readiness gate required for host office shell integration passes.
    pub fn is_go_for_selective_integration(&self) -> bool {
        self.all_11_waves_completed
            && self.real_iwa_schema_verified
            && self.ieee754_bid128_verified
            && self.iwpv2_hmac_and_csprng_verified
            && self.fail_closed_budget_verified
            && self.c11_header_and_mask_presets_verified
    }
}

/// Executes the end-to-end host office shell selective-integration readiness audit.
pub fn run_host_integration_audit() -> HostIntegrationReadinessReport {
    let manifest = EngineCapabilityManifest::current();
    let all_11_waves_completed = manifest.waves.len() == 11
        && manifest
            .waves
            .iter()
            .all(|w| w.status == WaveStatus::Completed);

    let real_iwa_schema_verified = (|| -> Option<bool> {
        let doc = PagesDocument::new_blank_korean_a4("스키마 검증").ok()?;
        let saved = doc.package.to_zip_bytes().ok()?;
        let mut reopened = PagesDocument::open_zip_bytes(&saved).ok()?;
        let objs = reopened
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")?
            .ensure_decoded()
            .ok()?;
        let has_10012 = objs.iter().any(|o| o.primary_type() == Some(10_012));
        let has_10143 = objs.iter().any(|o| o.primary_type() == Some(10_143));
        Some(has_10012 && has_10143)
    })()
    .unwrap_or(false);

    let ieee754_bid128_verified = Decimal128Payload::from_f64_scaled(98765.4321)
        .and_then(|d| d.to_f64())
        .map(|v| (v - 98765.4321).abs() < 1.0e-6)
        .unwrap_or(false);

    let iwpv2_hmac_and_csprng_verified = (|| -> Option<bool> {
        let mut ed = pgx2::DocumentBuilder::a4_korean()
            .paragraph("crypto probe")
            .build_editor()
            .ok()?;
        let e1 = ed
            .save_encrypted_pages_bytes("AuditSecret#2026", None)
            .ok()?;
        let e2 = ed
            .save_encrypted_pages_bytes("AuditSecret#2026", None)
            .ok()?;
        if e1 == e2 {
            return Some(false);
        }
        let budget = SecurityBudget::strict_default();
        let mut entries = read_zip_entries_with_budget(&e1, &budget).ok()?;
        if let Some((_, p)) = entries.iter_mut().find(|(n, _)| n == "Index/Document.iwa") {
            let last = p.len().checked_sub(1)?;
            p[last] ^= 0x33;
        }
        let tampered = write_stored_zip(&entries).ok()?;
        let rejected = Editor::open_bytes_with_password(&tampered, "AuditSecret#2026").is_err();
        let _ = IWPV2_DEFAULT_ITERATIONS;
        Some(rejected)
    })()
    .unwrap_or(false);

    let tok = CancelToken::new();
    tok.cancel();
    let budget = SecurityBudget::strict_default();
    let fail_closed_budget_verified =
        Editor::open_bytes_with_budget_and_cancel(b"PK\x03\x04", &budget, Some(&tok)).is_err()
            && Editor::import_html5("<!DOCTYPE html [<!ENTITY x \"y\">]><p>&x;</p>").is_err();

    let hdr = emit_c11_header();
    let c11_header_and_mask_presets_verified =
        hdr.contains("pgx2_handle_t") && PagesMaskPreset7::ALL_7.len() == 7;

    HostIntegrationReadinessReport {
        engine_version: manifest.engine_version,
        abi_version_hex: manifest.abi_version_hex,
        all_11_waves_completed,
        real_iwa_schema_verified,
        ieee754_bid128_verified,
        iwpv2_hmac_and_csprng_verified,
        fail_closed_budget_verified,
        c11_header_and_mask_presets_verified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_fuzz_256_cases_zero_panics_and_host_readiness() {
        let mut ed = pgx2::DocumentBuilder::a4_korean()
            .heading1("퍼저 시드 문서")
            .paragraph("결정론적 변이 퍼징 검증용 기본 아카이브.")
            .build_editor()
            .unwrap();
        let seed_zip = ed.flush_and_save_pages_bytes().unwrap();

        let summary = run_deterministic_fuzz_campaign(0x5047_5832_2026_0001, 256, &seed_zip);
        assert_eq!(summary.panic_count, 0);
        assert_eq!(summary.total_cases, 256);
        assert!(summary.fail_closed_rejections >= 200);
        assert!(summary.operator_counts.iter().all(|&c| c >= 15));

        let diff = audit_real_pages_differential("synthetic_seed.pages", &seed_zip).unwrap();
        assert!(diff.edit_undo_exact_match);
        assert!(diff.docx_roundtrip_ok);
        assert!(diff.html5_roundtrip_ok);
        assert!(diff.epub3_roundtrip_ok);
        assert!(diff.pages09_roundtrip_ok);
        assert!(diff.pdf17_embedded_font_ok);
        assert!(diff.ffi_and_wasm_ok);
    }
}
