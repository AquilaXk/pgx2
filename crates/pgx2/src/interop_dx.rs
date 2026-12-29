#![forbid(unsafe_code)]

//! Cooperative cancellation, fidelity loss reporting, and cross-format interop extensions for [`Editor`].

use crate::diagnostics::{DiagnosticStage, Pgx2Diagnostic};
use crate::{Editor, EditorSession};
#[cfg(feature = "legacy09")]
use pgx2_container::ContainerError;
use pgx2_container::{
    extract_quicklook_thumbnail_with_budget, properties_plist_indicates_encrypted,
    read_zip_entries_with_budget,
};
use pgx2_contracts::SecurityBudget;
use pgx2_image::{
    decode_image_with_diagnostics, ImageFormat, MediaContainerDiagnostic, MediaDecodeStatus,
};
#[cfg(feature = "interop")]
use pgx2_interop::{
    export_pages_to_docx, export_pages_to_epub3, export_pages_to_epub3_with_options,
    export_pages_to_html5, export_pages_to_rtf, import_docx_to_pages, import_epub3_to_pages,
    import_html5_to_pages, import_markdown_to_pages, import_rtf_to_pages, DocxExportStats,
    DocxInspectionReport, DocxInspector, Epub3ExportStats, Epub3InspectionReport, Epub3Inspector,
    EpubExportOptions, Html5ExportStats, RtfExportStats,
};
#[cfg(feature = "legacy09")]
use pgx2_legacy09::{migrate_pages09_to_iwa, open_pages09_zip_bytes};
#[cfg(feature = "legacy09")]
use pgx2_model::ModelError;
use pgx2_model::{PagesDocument, RgbaColor};
#[cfg(feature = "query")]
use pgx2_query::{BlockMaxWandCorpusIndex, CorpusSearchHit, PhysicalPlan, WandExecutionMetrics};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Thread-safe cooperative cancellation token for long-running open/layout/export boundaries.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn check(&self) -> Result<(), Pgx2Diagnostic> {
        if self.is_cancelled() {
            Err(Pgx2Diagnostic::cancelled(
                "operation cancelled by caller CancelToken",
            ))
        } else {
            Ok(())
        }
    }
}

/// Classification of fidelity trade-offs when writing or exporting `.pages` documents.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PagesWriteLossKind {
    HeicPassthroughPlaceholder,
    PdfVectorPassthroughPlaceholder,
    EquationSvgRasterizedInTarget,
    FloatingDrawableAnchoredInReflow,
    SectionBackgroundApproximated,
    TrackedChangesFlattenedInTarget,
}

/// Structured write/export fidelity warning item for host office shell format-bridge reporting.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PagesWriteLoss {
    pub kind: PagesWriteLossKind,
    pub code: &'static str,
    pub asset_or_object: String,
    pub detail: String,
}

/// Output of `Editor::save_pages_with_report`, pairing serialized bytes with fidelity warnings.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PagesWriteReport {
    pub bytes: Vec<u8>,
    pub warnings: Vec<PagesWriteLoss>,
}

/// Tab-stop leader style (`TSWP.TabArchive` leader fill pattern).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TabStopLeaderKind {
    #[default]
    None,
    Dots,
    Dashes,
    UnderlineSolid,
    MiddleDots,
}

impl TabStopLeaderKind {
    pub const fn leader_glyph(self) -> Option<char> {
        match self {
            Self::None => None,
            Self::Dots => Some('.'),
            Self::Dashes => Some('-'),
            Self::UnderlineSolid => Some('_'),
            Self::MiddleDots => Some('\u{00B7}'),
        }
    }
}

/// Paragraph tab-stop position and leader line specification in points.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TabStopSpec {
    pub position_pt: f32,
    pub leader: TabStopLeaderKind,
}

impl TabStopSpec {
    /// Constructs a tab-stop specification at `position_pt` with the given `leader`.
    pub fn new(position_pt: f32, leader: TabStopLeaderKind) -> Self {
        Self {
            position_pt,
            leader,
        }
    }
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

impl Editor {
    pub fn open_bytes_with_budget(
        bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Self, Pgx2Diagnostic> {
        budget.validate()?;
        Self::open_bytes_with_budget_and_cancel(bytes, budget, None)
    }

    pub fn open_bytes_with_budget_and_cancel(
        bytes: &[u8],
        budget: &SecurityBudget,
        cancel: Option<&CancelToken>,
    ) -> Result<Self, Pgx2Diagnostic> {
        budget.validate()?;
        if let Some(tok) = cancel {
            tok.check()?;
        }
        budget.check_entry_bytes(bytes.len())?;
        let doc = match PagesDocument::open_zip_bytes_with_budget(bytes, budget) {
            Ok(d) => d,
            #[cfg(feature = "legacy09")]
            Err(ModelError::Container(ContainerError::LegacyIwork09Unsupported)) => {
                if let Some(tok) = cancel {
                    tok.check()?;
                }
                let doc09 = open_pages09_zip_bytes(bytes, budget)?;
                migrate_pages09_to_iwa(&doc09)?
            }
            Err(e) => return Err(Pgx2Diagnostic::from(e)),
        };
        if let Some(tok) = cancel {
            tok.check()?;
        }
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    pub fn open_template_bytes(
        template_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Self, Pgx2Diagnostic> {
        budget.validate()?;
        let mut editor = Self::open_bytes_with_budget(template_bytes, budget)?;
        let uuid_str = {
            #[cfg(feature = "crypto")]
            {
                let fresh_seed = pgx2_crypto::sha256_digest(template_bytes);
                format!(
                    "PGX2-TMPL-{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}",
                    fresh_seed[0],
                    fresh_seed[1],
                    fresh_seed[2],
                    fresh_seed[3],
                    fresh_seed[4],
                    fresh_seed[5]
                )
            }
            #[cfg(not(feature = "crypto"))]
            {
                let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                for &b in template_bytes {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x0000_0100_0000_01B3);
                }
                format!(
                    "PGX2-TMPL-{:08X}-{:04X}",
                    (h >> 32) as u32,
                    (h & 0xFFFF) as u16
                )
            }
        };
        editor.session.doc.package.raw_assets.insert(
            "Metadata/DocumentIdentifier".to_string(),
            uuid_str.into_bytes(),
        );
        Ok(editor)
    }

    #[doc(hidden)]
    pub fn extract_quicklook_thumbnail_bytes(
        archive_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Option<Vec<u8>>, Pgx2Diagnostic> {
        budget.validate()?;
        budget.check_entry_bytes(archive_bytes.len())?;
        Ok(extract_quicklook_thumbnail_with_budget(
            archive_bytes,
            budget,
        )?)
    }

    #[doc(hidden)]
    pub fn detect_properties_plist_encrypted(
        archive_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<bool, Pgx2Diagnostic> {
        budget.validate()?;
        let entries = read_zip_entries_with_budget(archive_bytes, budget)?;
        for (name, payload) in &entries {
            if name == ".iwpv2" || name.ends_with("/.iwpv2") {
                return Ok(true);
            }
            if (name == "Metadata/Properties.plist" || name.ends_with("/Metadata/Properties.plist"))
                && properties_plist_indicates_encrypted(payload)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Audits every embedded media asset in the document using pure-Rust container inspection,
    /// returning explicit decode/fallback diagnostics so media fallbacks are never silent.
    #[doc(hidden)]
    pub fn audit_media_diagnostics(
        &mut self,
        budget: &SecurityBudget,
    ) -> Result<Vec<(String, MediaContainerDiagnostic)>, Pgx2Diagnostic> {
        budget.validate()?;
        self.session.flush_to_document()?;
        let assets = self.session.doc.probe_all_media_headers(false, budget)?;
        let mut out = Vec::with_capacity(assets.len());
        for asset in &assets {
            if let Some(raw) = self.session.doc.package.raw_assets.get(&asset.archive_key) {
                if let Ok((_, diag)) = decode_image_with_diagnostics(raw, budget) {
                    out.push((asset.archive_key.clone(), diag));
                }
            }
        }
        Ok(out)
    }

    #[doc(hidden)]
    pub fn audit_write_losses(
        &mut self,
        target_format: &str,
    ) -> Result<Vec<PagesWriteLoss>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let mut losses = Vec::new();
        let assets = self.session.doc.probe_all_media_headers(false, &budget)?;
        for asset in &assets {
            let hdr = &asset.header;
            let raw_opt = self.session.doc.package.raw_assets.get(&asset.archive_key);
            if hdr.format == ImageFormat::Heic {
                let diag = raw_opt.and_then(|r| decode_image_with_diagnostics(r, &budget).ok());
                let (code, detail) = match diag {
                    Some((_, d)) if d.status == MediaDecodeStatus::EmbeddedPreviewExtracted => {
                        ("PGX2-W704-PREVIEW", d.detail)
                    }
                    Some((_, d)) => ("PGX2-W704", d.detail),
                    None => (
                        "PGX2-W704",
                        format!(
                            "HEIC media {}x{} preserved untouched in .pages; raster exports use placeholder",
                            hdr.oriented_width, hdr.oriented_height
                        ),
                    ),
                };
                losses.push(PagesWriteLoss {
                    kind: PagesWriteLossKind::HeicPassthroughPlaceholder,
                    code,
                    asset_or_object: asset.archive_key.clone(),
                    detail,
                });
            } else if hdr.format == ImageFormat::PdfVector {
                let diag = raw_opt.and_then(|r| decode_image_with_diagnostics(r, &budget).ok());
                match diag {
                    Some((_, d)) if d.status == MediaDecodeStatus::PdfRasterStreamExtracted => {}
                    Some((_, d)) => {
                        losses.push(PagesWriteLoss {
                            kind: PagesWriteLossKind::PdfVectorPassthroughPlaceholder,
                            code: d.warning_code.unwrap_or("PGX2-W705"),
                            asset_or_object: asset.archive_key.clone(),
                            detail: d.detail,
                        });
                    }
                    None => {
                        losses.push(PagesWriteLoss {
                            kind: PagesWriteLossKind::PdfVectorPassthroughPlaceholder,
                            code: "PGX2-W705",
                            asset_or_object: asset.archive_key.clone(),
                            detail: format!(
                                "PDF vector media {}x{}pt preserved untouched in .pages; raster exports use placeholder",
                                hdr.oriented_width, hdr.oriented_height
                            ),
                        });
                    }
                }
            }
        }
        let target_lc = target_format.to_ascii_lowercase();
        if target_lc == "epub" || target_lc == "html" || target_lc == "html5" {
            let shapes = self.session.doc.floating_shapes()?;
            if !shapes.is_empty() {
                losses.push(PagesWriteLoss {
                    kind: PagesWriteLossKind::FloatingDrawableAnchoredInReflow,
                    code: "PGX2-W801",
                    asset_or_object: format!("floating_shapes[{}]", shapes.len()),
                    detail: "Page-floating drawables are anchored inline for reflowable HTML5/EPUB3 output".to_string(),
                });
            }
        }
        if target_lc != "pages" {
            let tracked = self.session.doc.tracked_changes()?;
            if !tracked.is_empty() {
                losses.push(PagesWriteLoss {
                    kind: PagesWriteLossKind::TrackedChangesFlattenedInTarget,
                    code: "PGX2-W802",
                    asset_or_object: format!("tracked_changes[{}]", tracked.len()),
                    detail: "Tracked insertions/deletions flatten to active body text outside native .pages".to_string(),
                });
            }
        }
        Ok(losses)
    }

    pub fn save_pages_with_report(&mut self) -> Result<PagesWriteReport, Pgx2Diagnostic> {
        let warnings = self.audit_write_losses("pages")?;
        let bytes = self.save_pages_bytes()?;
        Ok(PagesWriteReport { bytes, warnings })
    }

    #[doc(hidden)]
    pub fn set_section_background_color(
        &mut self,
        section_index: usize,
        color: Option<RgbaColor>,
    ) -> Result<bool, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let sections = self.session.doc.sections()?;
        let Some(sec) = sections.get(section_index) else {
            return Ok(false);
        };
        Ok(self
            .session
            .doc
            .set_section_background_color(sec.section_id, color)?)
    }

    #[doc(hidden)]
    pub fn accept_all_tracked_changes(&mut self) -> Result<usize, Pgx2Diagnostic> {
        Ok(self.session.accept_all_tracked_changes()?)
    }

    #[doc(hidden)]
    pub fn reject_all_tracked_changes(&mut self) -> Result<usize, Pgx2Diagnostic> {
        Ok(self.session.reject_all_tracked_changes()?)
    }

    pub fn to_json_metadata(&mut self) -> Result<String, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let setup = self.session.doc.page_setup()?;
        let mode = match self.session.doc.document_mode()? {
            pgx2_model::DocumentMode::WordProcessing => "word_processing",
            pgx2_model::DocumentMode::PageLayout => "page_layout_canvas",
            _ => "word_processing",
        };
        let tables = self.session.doc.tables()?.len();
        let charts = self.session.doc.charts()?.len();
        let equations = self.session.doc.equations()?.len();
        let authors = self.session.doc.annotation_authors()?;
        let author_json: Vec<String> = authors
            .iter()
            .map(|a| format!("\"{}\"", escape_json_str(&a.name)))
            .collect();
        Ok(format!(
            "{{\"engine_version\":\"{}\",\"mode\":\"{}\",\"page_width_pt\":{:.2},\"page_height_pt\":{:.2},\"header\":\"{}\",\"footer\":\"{}\",\"tables\":{},\"charts\":{},\"equations\":{},\"authors\":[{}]}}",
            env!("CARGO_PKG_VERSION"),
            mode,
            setup.page_width_pt,
            setup.page_height_pt,
            escape_json_str(&setup.header_text),
            escape_json_str(&setup.footer_text),
            tables,
            charts,
            equations,
            author_json.join(",")
        ))
    }

    #[cfg(feature = "interop")]
    pub fn export_docx_bytes(
        &mut self,
        title_override: Option<&str>,
    ) -> Result<(Vec<u8>, DocxExportStats), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        self.export_docx_bytes_with_budget(title_override, &budget, None)
    }

    #[cfg(feature = "interop")]
    #[doc(hidden)]
    pub fn export_docx_bytes_with_budget(
        &mut self,
        title_override: Option<&str>,
        budget: &SecurityBudget,
        cancel: Option<&CancelToken>,
    ) -> Result<(Vec<u8>, DocxExportStats), Pgx2Diagnostic> {
        budget.validate()?;
        if let Some(tok) = cancel {
            tok.check()?;
        }
        self.session.flush_to_document()?;
        Ok(export_pages_to_docx(
            &mut self.session.doc,
            title_override,
            budget,
        )?)
    }

    #[cfg(feature = "interop")]
    pub fn import_docx_bytes(docx_bytes: &[u8]) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Self::import_docx_bytes_with_budget(docx_bytes, &budget, None)
    }

    #[cfg(feature = "interop")]
    #[doc(hidden)]
    pub fn import_docx_bytes_with_budget(
        docx_bytes: &[u8],
        budget: &SecurityBudget,
        cancel: Option<&CancelToken>,
    ) -> Result<Self, Pgx2Diagnostic> {
        budget.validate()?;
        if let Some(tok) = cancel {
            tok.check()?;
        }
        let doc = import_docx_to_pages(docx_bytes, budget)?;
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    #[cfg(feature = "interop")]
    pub fn inspect_docx_bytes(docx_bytes: &[u8]) -> Result<DocxInspectionReport, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(DocxInspector::inspect(docx_bytes, &budget)?)
    }

    #[cfg(feature = "interop")]
    pub fn export_html5(
        &mut self,
        title_override: Option<&str>,
    ) -> Result<(String, Html5ExportStats), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        self.session.flush_to_document()?;
        Ok(export_pages_to_html5(
            &mut self.session.doc,
            title_override,
            &budget,
        )?)
    }

    #[cfg(feature = "interop")]
    pub fn import_html5(html_str: &str) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let doc = import_html5_to_pages(html_str, &budget)?;
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    #[cfg(feature = "interop")]
    pub fn export_epub3_bytes(
        &mut self,
        title_override: Option<&str>,
    ) -> Result<(Vec<u8>, Epub3ExportStats), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        self.export_epub3_bytes_with_budget(title_override, &budget, None)
    }

    #[cfg(feature = "interop")]
    #[doc(hidden)]
    pub fn export_epub3_bytes_with_budget(
        &mut self,
        title_override: Option<&str>,
        budget: &SecurityBudget,
        cancel: Option<&CancelToken>,
    ) -> Result<(Vec<u8>, Epub3ExportStats), Pgx2Diagnostic> {
        budget.validate()?;
        if let Some(tok) = cancel {
            tok.check()?;
        }
        self.session.flush_to_document()?;
        Ok(export_pages_to_epub3(
            &mut self.session.doc,
            title_override,
            budget,
        )?)
    }

    #[cfg(feature = "interop")]
    pub fn import_epub3_bytes(epub_bytes: &[u8]) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let doc = import_epub3_to_pages(epub_bytes, &budget)?;
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    #[cfg(feature = "interop")]
    pub fn inspect_epub3_bytes(epub_bytes: &[u8]) -> Result<Epub3InspectionReport, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(Epub3Inspector::inspect(epub_bytes, &budget)?)
    }

    /// Exports the active document to EPUB 3.3 using custom [`EpubExportOptions`].
    #[cfg(feature = "interop")]
    #[doc(hidden)]
    pub fn export_epub3_bytes_with_options(
        &mut self,
        options: &EpubExportOptions,
        budget: &SecurityBudget,
    ) -> Result<(Vec<u8>, Epub3ExportStats), Pgx2Diagnostic> {
        budget.validate()?;
        self.session.flush_to_document()?;
        Ok(export_pages_to_epub3_with_options(
            &mut self.session.doc,
            options,
            budget,
        )?)
    }

    /// Exports the active document to RTF 1.9 text.
    #[cfg(feature = "interop")]
    #[doc(hidden)]
    pub fn export_rtf(
        &mut self,
        title_override: Option<&str>,
    ) -> Result<(String, RtfExportStats), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        self.session.flush_to_document()?;
        Ok(export_pages_to_rtf(
            &mut self.session.doc,
            title_override,
            &budget,
        )?)
    }

    /// Imports RTF 1.9 bytes into an [`Editor`].
    #[cfg(feature = "interop")]
    #[doc(hidden)]
    pub fn import_rtf_bytes(rtf_bytes: &[u8]) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let doc = import_rtf_to_pages(rtf_bytes, &budget)?;
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    /// Imports Markdown text (CommonMark + GFM tables) into an [`Editor`].
    #[cfg(feature = "interop")]
    #[doc(hidden)]
    pub fn import_markdown(markdown: &str) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let doc = import_markdown_to_pages(markdown, &budget)?;
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    #[cfg(feature = "query")]
    pub fn search_corpus_block_max_wand(
        &mut self,
        index: &mut BlockMaxWandCorpusIndex,
        query: &str,
        top_k: usize,
    ) -> (Vec<CorpusSearchHit>, WandExecutionMetrics, PhysicalPlan) {
        self.optimizer.execute_corpus_wand_query(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            index,
            query,
            top_k,
        )
    }
}

impl Pgx2Diagnostic {
    pub fn cancelled(msg: &str) -> Self {
        Self {
            code: "PGX2-B099",
            stage: DiagnosticStage::Cancelled,
            message: msg.to_string(),
            hint: "Reset or create a fresh CancelToken before retrying the document operation.",
            utf16_offset: None,
        }
    }
}
