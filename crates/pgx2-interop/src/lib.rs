#![forbid(unsafe_code)]

//! Bidirectional DOCX (OOXML+OMML), HTML5 (+MathML/SVG), and EPUB 3.3 importers and exporters.

mod docx;
mod epub3;
mod extensions;
mod html5;
mod ir;
mod markdown;
mod rtf;
pub(crate) mod xml_pull;

pub use docx::DocxExportStats;
#[doc(hidden)]
pub use docx::{
    export_ir_to_docx, export_ir_with_extensions_to_docx, omml_node_to_latex,
    parse_docx_into_ir_with_extensions, write_omml_math_node, DocxInspectionReport, DocxInspector,
};
#[doc(hidden)]
pub use docx::{export_pages_to_docx, import_docx_to_pages};
pub use epub3::Epub3ExportStats;
#[doc(hidden)]
pub use epub3::{
    export_ir_to_epub3, export_ir_to_epub3_with_options, export_pages_to_epub3_with_options,
    verify_ocf_uncompressed_mimetype, Epub3InspectionReport, Epub3Inspector, EpubExportOptions,
};
#[doc(hidden)]
pub use epub3::{export_pages_to_epub3, import_epub3_to_pages};
#[doc(hidden)]
pub use extensions::{
    extract_ir_with_extensions, materialize_ir_with_extensions, InteropBlockExt, InteropBookmark,
    InteropBreakKind, InteropCapitalization, InteropCellExt, InteropCellVAlign, InteropComment,
    InteropFloatingTextbox, InteropIrExtensions, InteropSectionExt, InteropSpanExt,
    InteropTrackedChange,
};
pub use html5::Html5ExportStats;
#[doc(hidden)]
pub use html5::{
    build_html5_stylesheet, export_ir_to_html5, parse_html_or_xhtml_into_ir, render_ir_blocks_xhtml,
};
#[doc(hidden)]
pub use html5::{export_pages_to_html5, import_html5_to_pages};
#[doc(hidden)]
pub use ir::{
    InteropBlock, InteropChart, InteropDocumentIr, InteropEquation, InteropFootnote, InteropImage,
    InteropSpan, InteropTable, InteropTableCell,
};
#[doc(hidden)]
pub use markdown::{import_markdown_to_pages, parse_markdown_into_ir};
#[doc(hidden)]
pub use rtf::{
    export_ir_to_rtf, export_pages_to_rtf, import_rtf_to_pages, parse_rtf_into_ir, RtfExportStats,
};
pub use xml_pull::InteropError;
#[doc(hidden)]
pub use xml_pull::{
    decode_xml_entities, escape_xml_attr, escape_xml_text, read_opc_ocf_zip, split_qname,
    write_opc_ocf_zip, XmlArena, XmlNode, XmlNodeId, XmlNodeKind, XmlWriter, ZipOutEntry,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;
    use pgx2_model::{CellAlign, TextAlignment};

    fn sample_rich_ir() -> InteropDocumentIr {
        let mut ir = InteropDocumentIr {
            title: "Wave 8 순수 Rust 상호운용성 테스트".to_string(),
            language: "ko".to_string(),
            header_text: "PGX2 OOXML / HTML5 / EPUB 3.3".to_string(),
            footer_text: "Page Footer 2026".to_string(),
            ..InteropDocumentIr::default()
        };
        ir.blocks.push(InteropBlock::Heading {
            level: 1,
            spans: vec![InteropSpan::plain("1장 문서 상호운용 아키텍처")],
        });
        ir.blocks.push(InteropBlock::Paragraph {
            alignment: TextAlignment::Natural,
            spans: vec![
                InteropSpan::plain("한글과 English 혼합 본문 및 "),
                InteropSpan {
                    text: "굵은 하이퍼링크".to_string(),
                    bold: true,
                    link_url: Some("urn:pgx2:ref:chapter-2".to_string()),
                    ..InteropSpan::default()
                },
                InteropSpan {
                    footnote_id: Some(1),
                    ..InteropSpan::default()
                },
            ],
        });
        ir.blocks.push(InteropBlock::ListItem {
            ordered: true,
            level: 0,
            spans: vec![InteropSpan::plain("ECMA-376 OOXML WordprocessingML 변환")],
        });
        ir.blocks.push(InteropBlock::Table(InteropTable {
            name: "분기실적".to_string(),
            rows: 2,
            cols: 2,
            header_rows: 1,
            col_widths_pt: vec![160.0, 160.0],
            cells: vec![
                vec![
                    InteropTableCell {
                        text: "항목".to_string(),
                        align: CellAlign::Center,
                        bold: true,
                        shaded: true,
                        ..InteropTableCell::default()
                    },
                    InteropTableCell {
                        text: "수치".to_string(),
                        align: CellAlign::Right,
                        bold: true,
                        shaded: true,
                        ..InteropTableCell::default()
                    },
                ],
                vec![
                    InteropTableCell {
                        text: "매출".to_string(),
                        ..InteropTableCell::default()
                    },
                    InteropTableCell {
                        text: "420".to_string(),
                        number: Some(420.0),
                        align: CellAlign::Right,
                        ..InteropTableCell::default()
                    },
                ],
            ],
        }));
        ir.blocks.push(InteropBlock::Equation(InteropEquation {
            latex_source: r"\frac{a+b}{2} + \sqrt{x^2 + 1}".to_string(),
            mathml: String::new(),
            display_mode: true,
            font_size_pt: 14.0,
        }));
        ir.blocks.push(InteropBlock::Heading {
            level: 1,
            spans: vec![InteropSpan::plain("2장 전자책 챕터 분할")],
        });
        ir.blocks.push(InteropBlock::Paragraph {
            alignment: TextAlignment::Center,
            spans: vec![InteropSpan::plain("두 번째 챕터 본문입니다.")],
        });
        ir.footnotes.push(InteropFootnote {
            number: 1,
            text: "양방향 각주 보존 검증".to_string(),
        });
        ir
    }

    #[test]
    fn docx_ooxml_and_omml_bidirectional_roundtrip_preserves_structure() {
        let budget = SecurityBudget::strict_default();
        let ir = sample_rich_ir();
        let mut src_doc = ir.materialize_into_pages(&budget).unwrap();
        let (docx_bytes, stats) =
            export_pages_to_docx(&mut src_doc, Some("Wave 8 DOCX"), &budget).unwrap();
        assert!(stats.docx_bytes > 1000);
        assert_eq!(stats.table_count, 1);
        assert_eq!(stats.equation_count, 1);
        assert_eq!(stats.hyperlink_count, 1);
        assert_eq!(stats.footnote_count, 1);

        let inspection = DocxInspector::inspect(&docx_bytes, &budget).unwrap();
        assert!(inspection.has_content_types && inspection.has_root_rels && inspection.has_styles);
        assert_eq!(inspection.table_count, 1);
        assert_eq!(inspection.omml_equation_count, 1);
        assert!(inspection.extracted_text.contains("상호운용"));

        let mut imported = import_docx_to_pages(&docx_bytes, &budget).unwrap();
        let md = imported.to_markdown().unwrap();
        assert!(md.contains("# 1장 문서 상호운용 아키텍처"));
        assert!(md.contains("[**굵은 하이퍼링크**](urn:pgx2:ref:chapter-2)"));
        assert!(md.contains("420"));
        assert_eq!(imported.tables().unwrap().len(), 1);
        assert_eq!(imported.equations().unwrap().len(), 1);
        assert_eq!(imported.footnotes().unwrap().len(), 1);
    }

    #[test]
    fn html5_and_epub3_ocf_bidirectional_roundtrip_and_budgets_enforce() {
        let budget = SecurityBudget::strict_default();
        let ir = sample_rich_ir();
        let mut src_doc = ir.materialize_into_pages(&budget).unwrap();

        let (html, hstats) =
            export_pages_to_html5(&mut src_doc, Some("Wave 8 HTML5"), &budget).unwrap();
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("@page"));
        assert!(html.contains("role=\"doc-toc\""));
        assert_eq!(hstats.table_count, 1);
        assert_eq!(hstats.mathml_equation_count, 1);

        let mut html_imported = import_html5_to_pages(&html, &budget).unwrap();
        assert_eq!(html_imported.tables().unwrap().len(), 1);
        assert_eq!(html_imported.equations().unwrap().len(), 1);
        assert_eq!(html_imported.footnotes().unwrap().len(), 1);

        let (epub_bytes, estats) =
            export_pages_to_epub3(&mut src_doc, Some("Wave 8 EPUB3"), &budget).unwrap();
        assert!(verify_ocf_uncompressed_mimetype(&epub_bytes));
        assert_eq!(estats.chapter_count, 2);
        assert!(estats.has_mathml);

        let erep = Epub3Inspector::inspect(&epub_bytes, &budget).unwrap();
        assert!(erep.valid_ocf_mimetype_header);
        assert_eq!(erep.package_version, "3.0");
        assert_eq!(erep.spine_chapter_count, 2);
        assert!(erep.has_nav_document);
        assert!(erep.extracted_text.contains("전자책 챕터 분할"));

        let mut epub_imported = import_epub3_to_pages(&epub_bytes, &budget).unwrap();
        let epub_md = epub_imported.to_markdown().unwrap();
        assert!(epub_md.contains("두 번째 챕터 본문입니다."));
        assert_eq!(epub_imported.tables().unwrap().len(), 1);
        assert_eq!(epub_imported.equations().unwrap().len(), 1);

        let mut depth_budget = SecurityBudget::strict_default();
        depth_budget = depth_budget.with_max_interop_xml_depth(3);
        let deep_xml = "<a><b><c><d>overflow</d></c></b></a>";
        let derr = XmlArena::parse_xml(deep_xml, false, &depth_budget).unwrap_err();
        assert!(matches!(derr, InteropError::Budget(b) if b.code() == "PGX2-B024"));

        let mut arch_budget = SecurityBudget::strict_default();
        arch_budget = arch_budget.with_max_interop_archive_entries(2);
        let aerr = DocxInspector::inspect(&epub_bytes, &arch_budget).unwrap_err();
        assert!(matches!(aerr, InteropError::Budget(b) if b.code() == "PGX2-B025"));
    }
}
