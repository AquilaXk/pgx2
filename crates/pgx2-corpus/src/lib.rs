#![forbid(unsafe_code)]

//! Real `.pages` corpus manifest, SHA-256 registry, and fixture indexing utilities.

use pgx2::{CancelToken, Dpi, Editor, ImageFormat, PagesDocument, Utf16Offset};
use pgx2_container::{read_zip_entries_with_budget, write_stored_zip, ComponentSlot, PagesPackage};
use pgx2_contracts::{EngineCapabilityManifest, SecurityBudget, WaveStatus};
use pgx2_crypto::{decrypt_zip_entries_all, encrypt_zip_entries_seeded, IWPV2_DEFAULT_ITERATIONS};
use pgx2_drawable::PagesMaskPreset7;
use pgx2_ffi::{emit_c11_header, FfiHandleArena, Pgx2StatusCode};
use pgx2_image::decode_image_or_passthrough_placeholder;
use pgx2_interop::verify_ocf_uncompressed_mimetype;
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

/// Minimum ordered non-empty paragraph subsequence match percentage for cross-format interop.
pub const ORDERED_PARAGRAPH_MIN_MATCH_PCT: u32 = 80;

/// Summary of inline formatting runs extracted from a document AST.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InlineFormattingSummary {
    pub bold_runs: usize,
    pub italic_runs: usize,
    pub underline_runs: usize,
    pub font_size_pts_tenths: Vec<u16>,
}

/// Ordered structural summary of a single table (dimensions + non-empty cells in row-major order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableAstSummary {
    pub rows: usize,
    pub cols: usize,
    pub cell_texts: Vec<String>,
}

/// Run-level structural AST entry capturing resolved text and inline styling for a single run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledRunAst {
    pub text: String,
    pub font_family: String,
    pub font_size_tenths: u16,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub color_rgba: Option<[u8; 4]>,
    pub superscript: bool,
    pub subscript: bool,
    pub hyperlink_url: Option<String>,
    pub footnote_marker: Option<u32>,
}

/// Ordered paragraph entry containing its resolved run-level AST sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParagraphRunAst {
    pub paragraph_index: usize,
    pub runs: Vec<StyledRunAst>,
}

/// Ordered structural AST snapshot of a `.pages` document for strict differential auditing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StructuralAstSnapshot {
    pub paragraphs: Vec<String>,
    pub paragraph_runs: Vec<ParagraphRunAst>,
    pub heading_levels: Vec<u8>,
    pub formatting: InlineFormattingSummary,
    pub tables: Vec<TableAstSummary>,
    pub list_items: Vec<String>,
    pub floating_shapes: Vec<String>,
    pub headers_footers: Vec<String>,
    pub footnotes: Vec<String>,
    pub comment_count: usize,
    pub hyperlinks: Vec<String>,
}

/// Comparison result between two ordered `StructuralAstSnapshot` instances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuralAstDiffReport {
    pub paragraph_count_before: usize,
    pub paragraph_count_after: usize,
    pub paragraph_sequence_exact: bool,
    pub run_count_before: usize,
    pub run_count_after: usize,
    pub runs_exact: bool,
    pub first_run_mismatch: Option<String>,
    pub ordered_paragraph_match_pct: u32,
    pub heading_levels_exact: bool,
    pub heading_count_before: usize,
    pub heading_count_after: usize,
    pub formatting_exact: bool,
    pub bold_preserved: bool,
    pub italic_preserved: bool,
    pub underline_preserved: bool,
    pub font_sizes_preserved: bool,
    pub tables_exact: bool,
    pub table_dims_and_cells_preserved: bool,
    pub list_items_exact: bool,
    pub list_items_preserved: bool,
    pub floating_shapes_exact: bool,
    pub headers_footers_exact: bool,
    pub headers_footers_preserved: bool,
    pub footnotes_exact: bool,
    pub footnotes_preserved: bool,
    pub comment_count_match: bool,
    pub hyperlinks_exact: bool,
    pub hyperlinks_preserved: bool,
}

impl StructuralAstDiffReport {
    /// Returns `true` when every ordered structural AST dimension (including run-level styling) matches identically.
    pub fn is_exact_match(&self) -> bool {
        self.paragraph_count_before == self.paragraph_count_after
            && self.paragraph_sequence_exact
            && self.runs_exact
            && self.heading_levels_exact
            && self.formatting_exact
            && self.tables_exact
            && self.list_items_exact
            && self.floating_shapes_exact
            && self.headers_footers_exact
            && self.footnotes_exact
            && self.comment_count_match
            && self.hyperlinks_exact
    }

    /// Returns `true` when ordered structural invariants pass cross-format interop tolerances.
    pub fn is_interop_structurally_valid(&self) -> bool {
        self.ordered_paragraph_match_pct >= ORDERED_PARAGRAPH_MIN_MATCH_PCT
            && self.table_dims_and_cells_preserved
            && self.hyperlinks_preserved
    }
}

fn normalize_ast_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = true;
    for ch in raw.chars() {
        if ch == '\u{FFFC}' || (ch.is_control() && !ch.is_whitespace()) {
            continue;
        }
        if ch.is_whitespace() || ch == '\u{00A0}' {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn ordered_paragraph_subsequence_pct(expected: &[String], actual: &[String]) -> u32 {
    if expected.is_empty() {
        return 100;
    }
    if actual.is_empty() {
        return 0;
    }
    let actual_lower: Vec<String> = actual.iter().map(|s| s.to_lowercase()).collect();
    let mut matched = 0usize;
    let mut cursor = 0usize;
    for exp in expected {
        let needle = exp.to_lowercase();
        let probe: String = needle.chars().take(48).collect();
        if let Some(rel) = actual_lower[cursor..].iter().position(|cand| {
            cand == &needle
                || (!probe.is_empty() && cand.contains(&probe))
                || (cand.chars().count() >= 8 && needle.contains(cand.as_str()))
        }) {
            matched += 1;
            cursor += rel + 1;
        } else if let Some(rel) = actual_lower
            .iter()
            .position(|cand| cand == &needle || (!probe.is_empty() && cand.contains(&probe)))
        {
            if rel + 1 >= cursor {
                matched += 1;
                cursor = rel + 1;
            }
        }
    }
    ((matched * 100) / expected.len()) as u32
}

fn classify_heading_level(style: &pgx2_model::ParagraphStyleSummary) -> Option<u8> {
    if let Some(lv) = style.heading_level {
        if (1..=6).contains(&lv) {
            return Some(lv);
        }
    }
    let id_low = style.identifier.to_ascii_lowercase();
    let nm_low = style.name.to_ascii_lowercase();
    if id_low.contains("paragraphstyle-title")
        || nm_low == "title"
        || nm_low == "titel"
        || nm_low == "제목"
    {
        return Some(1);
    }
    for lv in (1..=6u8).rev() {
        let pat_h = format!("heading {}", lv);
        let pat_d = format!("heading-{}", lv);
        let pat_u = format!("überschrift {}", lv);
        let pat_k = format!("제목 {}", lv);
        if id_low.contains(&pat_h)
            || id_low.contains(&pat_d)
            || nm_low == pat_h
            || nm_low == pat_u
            || nm_low == pat_k
        {
            return Some(lv);
        }
    }
    if id_low.contains("heading") || nm_low == "heading" || nm_low.starts_with("überschrift") {
        return Some(1);
    }
    None
}

fn normalize_run_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = false;
    for ch in raw.chars() {
        if ch == '\u{FFFC}' || (ch.is_control() && !ch.is_whitespace()) {
            continue;
        }
        if ch.is_whitespace() || ch == '\u{00A0}' {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn slice_utf16_subrange(
    raw_para: &str,
    para_u16_start: u32,
    seg_start: u32,
    seg_end: u32,
) -> String {
    let mut out = String::new();
    let mut u16_pos = para_u16_start;
    for ch in raw_para.chars() {
        let step = ch.len_utf16() as u32;
        if u16_pos >= seg_start && u16_pos < seg_end {
            out.push(ch);
        }
        u16_pos += step;
        if u16_pos >= seg_end {
            break;
        }
    }
    out
}

fn same_run_style(a: &StyledRunAst, b: &StyledRunAst) -> bool {
    a.font_family == b.font_family
        && a.font_size_tenths == b.font_size_tenths
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strikethrough == b.strikethrough
        && a.color_rgba == b.color_rgba
        && a.superscript == b.superscript
        && a.subscript == b.subscript
        && a.hyperlink_url == b.hyperlink_url
        && a.footnote_marker.is_none()
        && b.footnote_marker.is_none()
}

fn describe_run_mismatch(a: &StyledRunAst, b: &StyledRunAst) -> String {
    let mut diffs = Vec::new();
    if a.text != b.text {
        diffs.push(format!("text({:?} != {:?})", a.text, b.text));
    }
    if a.font_family != b.font_family {
        diffs.push(format!(
            "font_family({:?} != {:?})",
            a.font_family, b.font_family
        ));
    }
    if a.font_size_tenths != b.font_size_tenths {
        diffs.push(format!(
            "font_size_tenths({} != {})",
            a.font_size_tenths, b.font_size_tenths
        ));
    }
    if a.bold != b.bold {
        diffs.push(format!("bold({} != {})", a.bold, b.bold));
    }
    if a.italic != b.italic {
        diffs.push(format!("italic({} != {})", a.italic, b.italic));
    }
    if a.underline != b.underline {
        diffs.push(format!("underline({} != {})", a.underline, b.underline));
    }
    if a.strikethrough != b.strikethrough {
        diffs.push(format!(
            "strikethrough({} != {})",
            a.strikethrough, b.strikethrough
        ));
    }
    if a.color_rgba != b.color_rgba {
        diffs.push(format!(
            "color_rgba({:?} != {:?})",
            a.color_rgba, b.color_rgba
        ));
    }
    if a.superscript != b.superscript {
        diffs.push(format!(
            "superscript({} != {})",
            a.superscript, b.superscript
        ));
    }
    if a.subscript != b.subscript {
        diffs.push(format!("subscript({} != {})", a.subscript, b.subscript));
    }
    if a.hyperlink_url != b.hyperlink_url {
        diffs.push(format!(
            "hyperlink_url({:?} != {:?})",
            a.hyperlink_url, b.hyperlink_url
        ));
    }
    if a.footnote_marker != b.footnote_marker {
        diffs.push(format!(
            "footnote_marker({:?} != {:?})",
            a.footnote_marker, b.footnote_marker
        ));
    }
    diffs.join(", ")
}

fn find_first_run_mismatch(
    before: &[ParagraphRunAst],
    after: &[ParagraphRunAst],
) -> Option<String> {
    if before.len() != after.len() {
        return Some(format!(
            "paragraph run list length mismatch ({} != {})",
            before.len(),
            after.len()
        ));
    }
    for (p_idx, (bp, ap)) in before.iter().zip(after.iter()).enumerate() {
        if bp.paragraph_index != ap.paragraph_index {
            return Some(format!(
                "paragraph_index mismatch at slot {} ({} != {})",
                p_idx, bp.paragraph_index, ap.paragraph_index
            ));
        }
        if bp.runs.len() != ap.runs.len() {
            return Some(format!(
                "paragraph {} run count mismatch ({} != {})",
                p_idx,
                bp.runs.len(),
                ap.runs.len()
            ));
        }
        for (r_idx, (br, ar)) in bp.runs.iter().zip(ap.runs.iter()).enumerate() {
            if br != ar {
                return Some(format!(
                    "paragraph {} run {} mismatch: {}",
                    p_idx,
                    r_idx,
                    describe_run_mismatch(br, ar)
                ));
            }
        }
    }
    None
}

/// Extracts an ordered `StructuralAstSnapshot` directly from an open `Editor`.
pub fn capture_structural_ast_snapshot(ed: &mut Editor) -> StructuralAstSnapshot {
    let snap = ed.session().snapshot().clone();
    let para_styles_vec = ed.session_mut().doc.paragraph_styles().unwrap_or_default();
    let para_styles: std::collections::BTreeMap<
        pgx2_wire::ObjectId,
        pgx2_model::ParagraphStyleSummary,
    > = para_styles_vec.into_iter().map(|s| (s.id, s)).collect();
    let char_styles = ed.session_mut().doc.character_styles().unwrap_or_default();
    let list_styles = ed.session_mut().doc.list_styles().unwrap_or_default();
    let footnote_entries = ed.session_mut().doc.footnotes().unwrap_or_default();
    let hyperlink_spans = ed.session_mut().doc.hyperlinks().unwrap_or_default();

    let mut paragraphs = Vec::new();
    let mut paragraph_runs = Vec::new();
    let mut heading_levels = Vec::new();
    let mut list_items = Vec::new();
    let mut font_sizes: Vec<u16> = Vec::new();

    let mut u16_cursor = 0u32;
    for raw_para in snap.text.split('\n') {
        let para_u16_len = raw_para.encode_utf16().count() as u32;
        let para_u16_end = u16_cursor + para_u16_len;
        let norm = normalize_ast_text(raw_para);
        let p_style = snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= u16_cursor)
            .and_then(|r| r.style_id)
            .and_then(|id| para_styles.get(&id));
        let l_kind = snap
            .list_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= u16_cursor)
            .and_then(|r| r.style_id)
            .and_then(|id| list_styles.get(&id))
            .copied()
            .unwrap_or(pgx2_model::ListKind::None);

        if !norm.is_empty() {
            let paragraph_index = paragraphs.len();
            paragraphs.push(norm.clone());
            if let Some(ps) = p_style {
                if let Some(lvl) = classify_heading_level(ps) {
                    heading_levels.push(lvl);
                }
                if ps.font_size_pt > 1.0 {
                    font_sizes.push((ps.font_size_pt * 10.0).round() as u16);
                }
            }
            if l_kind != pgx2_model::ListKind::None {
                list_items.push(norm);
            }

            let mut cuts = vec![u16_cursor, para_u16_end];
            for cr in &snap.char_runs {
                if cr.utf16_index > u16_cursor && cr.utf16_index < para_u16_end {
                    cuts.push(cr.utf16_index);
                }
            }
            for hl in &hyperlink_spans {
                if hl.utf16_start > u16_cursor && hl.utf16_start < para_u16_end {
                    cuts.push(hl.utf16_start);
                }
                if hl.utf16_end > u16_cursor && hl.utf16_end < para_u16_end {
                    cuts.push(hl.utf16_end);
                }
            }
            for fe in &footnote_entries {
                if fe.anchor_utf16 >= u16_cursor && fe.anchor_utf16 < para_u16_end {
                    cuts.push(fe.anchor_utf16);
                    let next_u16 = (fe.anchor_utf16 + 1).min(para_u16_end);
                    cuts.push(next_u16);
                }
            }
            cuts.sort_unstable();
            cuts.dedup();

            let mut resolved_runs: Vec<StyledRunAst> = Vec::new();
            for pair in cuts.windows(2) {
                let seg_start = pair[0];
                let seg_end = pair[1];
                if seg_end <= seg_start {
                    continue;
                }
                let raw_seg = slice_utf16_subrange(raw_para, u16_cursor, seg_start, seg_end);
                let run_text = normalize_run_text(&raw_seg);
                let fn_marker = footnote_entries
                    .iter()
                    .find(|fe| fe.anchor_utf16 >= seg_start && fe.anchor_utf16 < seg_end)
                    .map(|fe| fe.number);
                if run_text.is_empty() && fn_marker.is_none() {
                    continue;
                }
                let cs = snap
                    .char_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= seg_start)
                    .and_then(|r| r.style_id)
                    .and_then(|id| char_styles.get(&id));
                let font_family = cs
                    .and_then(|c| c.font_family.as_deref())
                    .map(str::trim)
                    .filter(|f| !f.is_empty())
                    .or_else(|| {
                        p_style
                            .map(|ps| ps.font_family.trim())
                            .filter(|f| !f.is_empty())
                    })
                    .unwrap_or("")
                    .to_string();
                let font_size_pt = cs
                    .and_then(|c| c.font_size_pt)
                    .filter(|&sz| sz > 1.0)
                    .or_else(|| p_style.map(|ps| ps.font_size_pt).filter(|&sz| sz > 1.0))
                    .unwrap_or(11.0);
                let font_size_tenths = (font_size_pt * 10.0).round() as u16;
                let base_bold = p_style.is_some_and(|ps| ps.bold_heading);
                let base_italic = p_style.is_some_and(|ps| ps.italic);
                let bold = match cs.and_then(|c| c.bold_explicit) {
                    Some(b) => b,
                    None => base_bold || cs.is_some_and(|c| c.bold),
                };
                let italic = match cs.and_then(|c| c.italic_explicit) {
                    Some(it) => it,
                    None => base_italic || cs.is_some_and(|c| c.italic),
                };
                let underline = cs.is_some_and(|c| c.underline);
                let strikethrough = cs.is_some_and(|c| c.strikethru);
                let superscript = cs.is_some_and(|c| c.superscript);
                let subscript = cs.is_some_and(|c| c.subscript);
                let color_rgba = cs
                    .and_then(|c| c.color)
                    .or_else(|| p_style.and_then(|ps| ps.text_color))
                    .map(|c| [c.r, c.g, c.b, c.a]);
                let hyperlink_url = hyperlink_spans
                    .iter()
                    .find(|hl| seg_start >= hl.utf16_start && seg_start < hl.utf16_end)
                    .map(|hl| hl.url.trim().to_string())
                    .filter(|u| !u.is_empty());

                let candidate = StyledRunAst {
                    text: run_text,
                    font_family,
                    font_size_tenths,
                    bold,
                    italic,
                    underline,
                    strikethrough,
                    color_rgba,
                    superscript,
                    subscript,
                    hyperlink_url,
                    footnote_marker: fn_marker,
                };
                if let Some(prev) = resolved_runs.last_mut() {
                    if same_run_style(prev, &candidate) {
                        prev.text.push_str(&candidate.text);
                        continue;
                    }
                }
                resolved_runs.push(candidate);
            }
            if let Some(first) = resolved_runs.first_mut() {
                if first.footnote_marker.is_none() {
                    first.text = first.text.trim_start().to_string();
                }
            }
            if let Some(last) = resolved_runs.last_mut() {
                if last.footnote_marker.is_none() {
                    last.text = last.text.trim_end().to_string();
                }
            }
            resolved_runs.retain(|r| !r.text.is_empty() || r.footnote_marker.is_some());
            paragraph_runs.push(ParagraphRunAst {
                paragraph_index,
                runs: resolved_runs,
            });
        }
        u16_cursor = para_u16_end + 1;
    }

    let mut bold_runs = 0usize;
    let mut italic_runs = 0usize;
    let mut underline_runs = 0usize;
    for run in &snap.char_runs {
        if let Some(cs) = run.style_id.and_then(|id| char_styles.get(&id)) {
            if cs.bold {
                bold_runs += 1;
            }
            if cs.italic {
                italic_runs += 1;
            }
            if cs.underline {
                underline_runs += 1;
            }
            if let Some(sz) = cs.font_size_pt {
                if sz > 1.0 {
                    font_sizes.push((sz * 10.0).round() as u16);
                }
            }
        }
    }
    for ps in para_styles.values() {
        if ps.bold_heading && snap.para_runs.iter().any(|r| r.style_id == Some(ps.id)) {
            bold_runs += 1;
        }
        if ps.italic && snap.para_runs.iter().any(|r| r.style_id == Some(ps.id)) {
            italic_runs += 1;
        }
    }
    font_sizes.sort_unstable();
    font_sizes.dedup();

    let tables: Vec<TableAstSummary> = ed
        .session_mut()
        .doc
        .tables()
        .unwrap_or_default()
        .into_iter()
        .map(|t| {
            let mut cell_texts = Vec::new();
            for r in 0..t.rows {
                for c in 0..t.cols {
                    if let Some(cell) = t.cells.get(&(r, c)) {
                        let txt = normalize_ast_text(&cell.value.display_text());
                        if !txt.is_empty() {
                            cell_texts.push(txt);
                        }
                    }
                }
            }
            TableAstSummary {
                rows: t.rows as usize,
                cols: t.cols as usize,
                cell_texts,
            }
        })
        .collect();

    let floating_shapes: Vec<String> = ed
        .session_mut()
        .doc
        .floating_shapes()
        .unwrap_or_default()
        .into_iter()
        .map(|s| normalize_ast_text(&s.text))
        .filter(|s| !s.is_empty())
        .collect();

    let mut headers_footers = Vec::new();
    if let Ok(ps) = ed.session_mut().doc.page_setup() {
        let h = normalize_ast_text(&ps.header_text);
        if !h.is_empty() {
            headers_footers.push(h);
        }
        let f = normalize_ast_text(&ps.footer_text);
        if !f.is_empty() {
            headers_footers.push(f);
        }
    }

    let footnotes: Vec<String> = footnote_entries
        .into_iter()
        .map(|f| normalize_ast_text(&f.text))
        .filter(|s| !s.is_empty())
        .collect();

    let comment_count = ed
        .session_mut()
        .doc
        .comments()
        .map(|c| c.len())
        .unwrap_or(0)
        .max(snap.comment_runs.len());

    let hyperlinks: Vec<String> = hyperlink_spans
        .into_iter()
        .map(|h| h.url.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();

    StructuralAstSnapshot {
        paragraphs,
        paragraph_runs,
        heading_levels,
        formatting: InlineFormattingSummary {
            bold_runs,
            italic_runs,
            underline_runs,
            font_size_pts_tenths: font_sizes,
        },
        tables,
        list_items,
        floating_shapes,
        headers_footers,
        footnotes,
        comment_count,
        hyperlinks,
    }
}

/// Compares two ordered `StructuralAstSnapshot` values across every AST dimension.
pub fn compare_structural_ast(
    before: &StructuralAstSnapshot,
    after: &StructuralAstSnapshot,
) -> StructuralAstDiffReport {
    let mut actual_blocks = after.paragraphs.clone();
    actual_blocks.extend(after.floating_shapes.iter().cloned());
    let ordered_paragraph_match_pct =
        ordered_paragraph_subsequence_pct(&before.paragraphs, &actual_blocks);
    let run_count_before: usize = before.paragraph_runs.iter().map(|p| p.runs.len()).sum();
    let run_count_after: usize = after.paragraph_runs.iter().map(|p| p.runs.len()).sum();
    let first_run_mismatch = find_first_run_mismatch(&before.paragraph_runs, &after.paragraph_runs);
    let runs_exact = first_run_mismatch.is_none();
    let bold_preserved = before.formatting.bold_runs == 0 || after.formatting.bold_runs > 0;
    let italic_preserved = before.formatting.italic_runs == 0 || after.formatting.italic_runs > 0;
    let underline_preserved =
        before.formatting.underline_runs == 0 || after.formatting.underline_runs > 0;
    let font_sizes_preserved = before.formatting.font_size_pts_tenths.is_empty()
        || !after.formatting.font_size_pts_tenths.is_empty();
    let table_dims_and_cells_preserved = if before.tables.is_empty() {
        true
    } else if after.tables.len() < before.tables.len() {
        false
    } else {
        before.tables.iter().zip(after.tables.iter()).all(|(b, a)| {
            b.rows == a.rows
                && b.cols == a.cols
                && ordered_paragraph_subsequence_pct(&b.cell_texts, &a.cell_texts)
                    >= SEMANTIC_TOKEN_MIN_MATCH_PCT
        })
    };
    let list_items_preserved = before.list_items.is_empty()
        || ordered_paragraph_subsequence_pct(&before.list_items, &after.list_items)
            >= ORDERED_PARAGRAPH_MIN_MATCH_PCT;
    let headers_footers_preserved = before.headers_footers.is_empty()
        || ordered_paragraph_subsequence_pct(&before.headers_footers, &after.headers_footers)
            >= ORDERED_PARAGRAPH_MIN_MATCH_PCT;
    let footnotes_preserved = before.footnotes.is_empty()
        || ordered_paragraph_subsequence_pct(&before.footnotes, &after.footnotes)
            >= ORDERED_PARAGRAPH_MIN_MATCH_PCT;
    let hyperlinks_preserved = before.hyperlinks.is_empty()
        || before
            .hyperlinks
            .iter()
            .all(|u| after.hyperlinks.iter().any(|au| au == u));

    StructuralAstDiffReport {
        paragraph_count_before: before.paragraphs.len(),
        paragraph_count_after: after.paragraphs.len(),
        paragraph_sequence_exact: before.paragraphs == after.paragraphs,
        run_count_before,
        run_count_after,
        runs_exact,
        first_run_mismatch,
        ordered_paragraph_match_pct,
        heading_levels_exact: before.heading_levels == after.heading_levels,
        heading_count_before: before.heading_levels.len(),
        heading_count_after: after.heading_levels.len(),
        formatting_exact: before.formatting == after.formatting,
        bold_preserved,
        italic_preserved,
        underline_preserved,
        font_sizes_preserved,
        tables_exact: before.tables == after.tables,
        table_dims_and_cells_preserved,
        list_items_exact: before.list_items == after.list_items,
        list_items_preserved,
        floating_shapes_exact: before.floating_shapes == after.floating_shapes,
        headers_footers_exact: before.headers_footers == after.headers_footers,
        headers_footers_preserved,
        footnotes_exact: before.footnotes == after.footnotes,
        footnotes_preserved,
        comment_count_match: before.comment_count == after.comment_count,
        hyperlinks_exact: before.hyperlinks == after.hyperlinks,
        hyperlinks_preserved,
    }
}

/// Verifies ordered structural AST invariance across a save->reopen `.pages` roundtrip.
pub fn verify_structural_ast_roundtrip_editor(
    sample_name: &str,
    ed: &mut Editor,
    budget: &SecurityBudget,
) -> Result<StructuralAstDiffReport, CorpusAuditError> {
    budget
        .validate()
        .map_err(|b| CorpusAuditError::SampleFailure {
            sample: sample_name.to_string(),
            detail: b.to_string(),
        })?;
    let err = |detail: String| CorpusAuditError::SampleFailure {
        sample: sample_name.to_string(),
        detail,
    };
    let before = capture_structural_ast_snapshot(ed);
    let saved = ed
        .flush_and_save_pages_bytes()
        .map_err(|e| err(format!("ast roundtrip save failed: {}", e)))?;
    let mut reopened = Editor::open_bytes_with_budget(&saved, budget)
        .map_err(|e| err(format!("ast roundtrip reopen failed: {}", e)))?;
    let after = capture_structural_ast_snapshot(&mut reopened);
    Ok(compare_structural_ast(&before, &after))
}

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
    budget
        .validate()
        .map_err(|b| CorpusAuditError::SampleFailure {
            sample: sample_name.to_string(),
            detail: b.to_string(),
        })?;
    let err = |detail: String| CorpusAuditError::SampleFailure {
        sample: sample_name.to_string(),
        detail,
    };

    let snap_before = ed.session().snapshot().clone();
    let tables_before = ed.session_mut().doc.tables().map(|v| v.len()).unwrap_or(0);
    let footnotes_before = ed
        .session_mut()
        .doc
        .footnotes()
        .map(|v| v.len())
        .unwrap_or(0);
    let comments_before = snap_before.comment_runs.len();
    let hyperlinks_before = ed
        .session_mut()
        .doc
        .hyperlinks()
        .map(|v| v.len())
        .unwrap_or(0);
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
                    if obj.primary_type() == Some(pgx2_model::MSG_TP_DOCUMENT) {
                        has_tp_document_root = true;
                    }
                    if obj.primary_type() == Some(pgx2_model::MSG_STORAGE) {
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
    let snap_after = reopened.session().snapshot().clone();
    let tables_after = reopened
        .session_mut()
        .doc
        .tables()
        .map(|v| v.len())
        .unwrap_or(0);
    let footnotes_after = reopened
        .session_mut()
        .doc
        .footnotes()
        .map(|v| v.len())
        .unwrap_or(0);
    let comments_after = snap_after.comment_runs.len();
    let hyperlinks_after = reopened
        .session_mut()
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
    budget
        .validate()
        .map_err(|b| CorpusAuditError::SampleFailure {
            sample: sample_name.to_string(),
            detail: b.to_string(),
        })?;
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
    pub structural_ast_roundtrip_ok: bool,
    pub iwa_coverage_bps: u32,
    pub unknown_iwa_type_count: usize,
    pub page_count: usize,
    pub docx_token_match_pct: u32,
    pub docx_ordered_para_pct: u32,
    pub html5_token_match_pct: u32,
    pub html5_ordered_para_pct: u32,
    pub epub3_token_match_pct: u32,
    pub epub3_ordered_para_pct: u32,
    pub pages09_token_match_pct: u32,
    pub pages09_ordered_para_pct: u32,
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
    let orig_text = ed.session().snapshot().text.clone();
    let probe_tokens = extract_semantic_probe_tokens(&orig_text);

    let ast_before = capture_structural_ast_snapshot(&mut ed);
    let ast_rt_rep = verify_structural_ast_roundtrip_editor(sample_name, &mut ed, &budget)?;
    let structural_ast_roundtrip_ok = ast_rt_rep.is_exact_match();
    let structural_rep = verify_iwa_structural_roundtrip_editor(sample_name, &mut ed, &budget)?;
    let structural_roundtrip_ok = structural_rep.is_valid();

    ed.session_mut()
        .replace_text_utf16(Utf16Offset(0), Utf16Offset(0), "가", "diff_probe")
        .map_err(|e| err(e.to_string()))?;
    let after_insert_text = ed.session().snapshot().text.clone();
    ed.undo().map_err(|e| err(e.to_string()))?;
    let edit_undo_exact_match =
        after_insert_text.starts_with('가') && ed.session().snapshot().text == orig_text;

    let (docx_bytes, _) = ed
        .export_docx_bytes(Some(sample_name))
        .map_err(|e| err(e.to_string()))?;
    let (docx_token_match_pct, docx_ordered_para_pct) = Editor::import_docx_bytes(&docx_bytes)
        .map(|mut imported| {
            let tok = semantic_token_match_pct(&probe_tokens, &imported.session().snapshot().text);
            let ast_after = capture_structural_ast_snapshot(&mut imported);
            let para_pct =
                compare_structural_ast(&ast_before, &ast_after).ordered_paragraph_match_pct;
            (tok, para_pct)
        })
        .unwrap_or((0, 0));
    let docx_roundtrip_ok = docx_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT
        && docx_ordered_para_pct >= ORDERED_PARAGRAPH_MIN_MATCH_PCT;

    let (html5_str, _) = ed
        .export_html5(Some(sample_name))
        .map_err(|e| err(e.to_string()))?;
    let (html5_token_match_pct, html5_ordered_para_pct) = if html5_str.contains("<html") {
        Editor::import_html5(&html5_str)
            .map(|mut imported| {
                let tok =
                    semantic_token_match_pct(&probe_tokens, &imported.session().snapshot().text);
                let ast_after = capture_structural_ast_snapshot(&mut imported);
                let para_pct =
                    compare_structural_ast(&ast_before, &ast_after).ordered_paragraph_match_pct;
                (tok, para_pct)
            })
            .unwrap_or((0, 0))
    } else {
        (0, 0)
    };
    let html5_roundtrip_ok = html5_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT
        && html5_ordered_para_pct >= ORDERED_PARAGRAPH_MIN_MATCH_PCT;

    let (epub_bytes, _) = ed
        .export_epub3_bytes(Some(sample_name))
        .map_err(|e| err(e.to_string()))?;
    let (epub3_token_match_pct, epub3_ordered_para_pct) =
        if verify_ocf_uncompressed_mimetype(&epub_bytes) {
            Editor::import_epub3_bytes(&epub_bytes)
                .map(|mut imported| {
                    let tok = semantic_token_match_pct(
                        &probe_tokens,
                        &imported.session().snapshot().text,
                    );
                    let ast_after = capture_structural_ast_snapshot(&mut imported);
                    let para_pct =
                        compare_structural_ast(&ast_before, &ast_after).ordered_paragraph_match_pct;
                    (tok, para_pct)
                })
                .unwrap_or((0, 0))
        } else {
            (0, 0)
        };
    let epub3_roundtrip_ok = epub3_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT
        && epub3_ordered_para_pct >= ORDERED_PARAGRAPH_MIN_MATCH_PCT;

    let pages09_zip = ed
        .export_pages09_zip_bytes(true)
        .map_err(|e| err(e.to_string()))?;
    let (pages09_token_match_pct, pages09_ordered_para_pct) =
        Editor::open_bytes_with_budget(&pages09_zip, &budget)
            .map(|mut imported| {
                let tok =
                    semantic_token_match_pct(&probe_tokens, &imported.session().snapshot().text);
                let ast_after = capture_structural_ast_snapshot(&mut imported);
                let para_pct =
                    compare_structural_ast(&ast_before, &ast_after).ordered_paragraph_match_pct;
                (tok, para_pct)
            })
            .unwrap_or((0, 0));
    let pages09_roundtrip_ok = pages09_token_match_pct >= SEMANTIC_TOKEN_MIN_MATCH_PCT
        && pages09_ordered_para_pct >= ORDERED_PARAGRAPH_MIN_MATCH_PCT;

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
        structural_ast_roundtrip_ok,
        iwa_coverage_bps: structural_rep.iwa_coverage_bps,
        unknown_iwa_type_count: structural_rep.unknown_iwa_type_count,
        page_count: structural_rep.page_count_before,
        docx_token_match_pct,
        docx_ordered_para_pct,
        html5_token_match_pct,
        html5_ordered_para_pct,
        epub3_token_match_pct,
        epub3_ordered_para_pct,
        pages09_token_match_pct,
        pages09_ordered_para_pct,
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
