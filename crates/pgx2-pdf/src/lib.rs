#![forbid(unsafe_code)]

//! Pure-Rust PDF 1.7 document writer, ToUnicode CMap/CID font embedding, and xref inspector.

mod content_stream;
mod font_cmap;
mod objects;
mod shape_effects;
mod table_render;
mod writer;

#[doc(hidden)]
pub use content_stream::{estimate_pdf_text_width_pt, PdfContentStream};
#[doc(hidden)]
pub use font_cmap::{
    ascii_char_width_1000, unicode_char_width_1000, Base14FontSlot, PdfEncodedSpan, PdfFontTable,
    CID_BOLD_RESOURCE, CID_REGULAR_RESOURCE, SYNTHETIC_BOLD_STROKE_EM,
};
#[doc(hidden)]
pub use objects::Pdf17Inspector;
pub use objects::{Pdf17InspectionReport, PdfError};
#[doc(hidden)]
pub use objects::{PdfDocumentBuilder, PdfObjId, PdfObjectBody, PdfValue};
#[doc(hidden)]
pub use writer::export_scene_to_pdf17;
#[doc(hidden)]
pub use writer::export_scene_to_pdf17_with_comments;
pub use writer::{PdfExportConfig, PdfExportStats};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;
    use pgx2_layout::{paginate_document, LayoutConfig};
    use pgx2_model::{HyperlinkSpan, PagesDocument};
    use pgx2_wire::ObjectId;

    #[test]
    fn exports_searchable_korean_and_english_pdf17_and_passes_xref_inspector() {
        let body =
            "러스트 PDF 1.7 네이티브 내보내기 검증\nIWA Vector Engine 2026 수식 ± √ ∑ 테스트";
        let mut doc = PagesDocument::new_blank_korean_a4(body).unwrap();
        let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        let links = vec![HyperlinkSpan {
            attachment_id: ObjectId(901),
            utf16_start: 25,
            utf16_end: 36,
            url: "https://example.org/pgx2".to_string(),
        }];

        let budget = SecurityBudget::strict_default();
        let cfg = PdfExportConfig {
            title: "순수 Rust 테스트 문서".to_string(),
            ..PdfExportConfig::default()
        };
        let (pdf_bytes, stats) = export_scene_to_pdf17(&scene, &links, &cfg, &budget).unwrap();
        assert_eq!(stats.page_count, 1);
        assert!(stats.unique_unicode_cids >= 10);
        assert_eq!(stats.link_annotations, 1);

        let report = Pdf17Inspector::inspect(&pdf_bytes, &budget).unwrap();
        assert_eq!(report.version_header, "%PDF-1.7");
        assert!(report.has_binary_marker);
        assert_eq!(report.page_count, 1);
        assert_eq!(report.verified_object_offsets, report.xref_entry_count - 1);
        assert_eq!(report.link_annotation_count, 1);
        assert!(report.has_tounicode_cmap);
        assert!(report.extracted_unicode_text.contains("러스트"));
        assert!(report.extracted_unicode_text.contains("내보내기"));
        assert!(report.extracted_unicode_text.contains("IWA Vector Engine"));
    }

    #[test]
    fn enforces_pdf_object_budget_pgx2_b023_and_deduplicates_streams() {
        let mut tiny_budget = SecurityBudget::strict_default();
        tiny_budget = tiny_budget.with_max_pdf_objects(3);
        let mut doc = PagesDocument::new_blank_korean_a4("예산 초과 검증").unwrap();
        let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        let err = export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &tiny_budget)
            .unwrap_err();
        assert!(matches!(err, PdfError::Budget(b) if b.code() == "PGX2-B023"));

        let normal_budget = SecurityBudget::strict_default();
        let mut builder = PdfDocumentBuilder::new(true);
        let payload = vec![0x42u8; 256];
        let id1 = builder
            .add_deduped_stream(0x1111, Vec::new(), payload.clone(), false, &normal_budget)
            .unwrap();
        let id2 = builder
            .add_deduped_stream(0x1111, Vec::new(), payload, false, &normal_budget)
            .unwrap();
        assert_eq!(id1, id2);
        assert_eq!(builder.dedup_hits, 1);
    }
}
