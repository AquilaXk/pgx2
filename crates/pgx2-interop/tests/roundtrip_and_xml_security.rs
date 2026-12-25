#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-interop`: DOCX/HTML5/EPUB 3.3 semantic roundtrips,
//! OMML <-> LaTeX math conversion, OCF uncompressed mimetype compliance,
//! and adversarial XML bomb / deep-nesting / ZIP path-traversal fail-closed guards.

use pgx2_contracts::SecurityBudget;
use pgx2_interop::{
    decode_xml_entities, escape_xml_attr, escape_xml_text, export_ir_to_docx, export_ir_to_epub3,
    export_ir_to_html5, import_docx_to_pages, import_epub3_to_pages, import_html5_to_pages,
    omml_node_to_latex, read_opc_ocf_zip, verify_ocf_uncompressed_mimetype, write_opc_ocf_zip,
    DocxInspector, Epub3Inspector, InteropBlock, InteropDocumentIr, InteropEquation,
    InteropFootnote, InteropSpan, InteropTable, InteropTableCell, XmlArena, ZipOutEntry,
};
use pgx2_model::{CellAlign, TextAlignment};

fn rich_multilingual_ir() -> InteropDocumentIr {
    let mut ir = InteropDocumentIr {
        title: "Pure-Rust Interop Conformance 2026".to_string(),
        language: "ko".to_string(),
        header_text: "PGX2 Header".to_string(),
        footer_text: "PGX2 Footer".to_string(),
        ..InteropDocumentIr::default()
    };
    ir.blocks.push(InteropBlock::Heading {
        level: 1,
        spans: vec![InteropSpan::plain("1장 아키텍처 개요")],
    });
    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Natural,
        spans: vec![
            InteropSpan::plain("Mixed Korean 한글 and English "),
            InteropSpan {
                text: "Bold Hyperlink".to_string(),
                bold: true,
                link_url: Some("https://example.org/pgx2".to_string()),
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
        spans: vec![InteropSpan::plain("Zero third-party dependencies")],
    });
    ir.blocks.push(InteropBlock::Table(InteropTable {
        name: "Financials".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        col_widths_pt: vec![150.0, 150.0],
        cells: vec![
            vec![
                InteropTableCell {
                    text: "Metric".to_string(),
                    align: CellAlign::Center,
                    bold: true,
                    shaded: true,
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "Value".to_string(),
                    align: CellAlign::Right,
                    bold: true,
                    shaded: true,
                    ..InteropTableCell::default()
                },
            ],
            vec![
                InteropTableCell {
                    text: "Revenue".to_string(),
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "2650".to_string(),
                    number: Some(2650.0),
                    ..InteropTableCell::default()
                },
            ],
        ],
    }));
    ir.blocks.push(InteropBlock::Equation(InteropEquation {
        latex_source: "\\frac{a+b}{c}".to_string(),
        mathml: "<math><mfrac><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow><mi>c</mi></mfrac></math>"
            .to_string(),
        display_mode: true,
        font_size_pt: 12.0,
    }));
    ir.footnotes.push(InteropFootnote {
        number: 1,
        text: "First conformance footnote.".to_string(),
    });
    ir
}

#[test]
fn docx_html5_and_epub3_preserve_semantic_content_and_structures() {
    let budget = SecurityBudget::strict_default();
    let ir = rich_multilingual_ir();

    let (docx_bytes, docx_stats) = export_ir_to_docx(&ir, &budget).unwrap();
    assert!(docx_stats.paragraph_count >= 2 && docx_stats.table_count == 1);
    let docx_report = DocxInspector::inspect(&docx_bytes, &budget).unwrap();
    assert!(docx_report.has_content_types && docx_report.has_styles);
    let from_docx = import_docx_to_pages(&docx_bytes, &budget).unwrap();
    let (docx_text, _, _) = from_docx.body_text_and_runs().unwrap();
    for needle in [
        "1장 아키텍처 개요",
        "Mixed Korean 한글",
        "Bold Hyperlink",
        "Zero third-party",
    ] {
        assert!(
            docx_text.contains(needle),
            "DOCX roundtrip lost '{}': {}",
            needle,
            docx_text
        );
    }

    let (html_str, html_stats) = export_ir_to_html5(&ir);
    assert!(html_stats.paragraph_count >= 1);
    assert!(
        html_str.contains("<html") && html_str.contains("<table") && html_str.contains("<math")
    );
    let from_html = import_html5_to_pages(&html_str, &budget).unwrap();
    let (html_text, _, _) = from_html.body_text_and_runs().unwrap();
    for needle in [
        "1장 아키텍처 개요",
        "Mixed Korean 한글",
        "Bold Hyperlink",
        "Zero third-party",
    ] {
        assert!(
            html_text.contains(needle),
            "HTML5 roundtrip lost '{}': {}",
            needle,
            html_text
        );
    }

    let (epub_bytes, epub_stats) = export_ir_to_epub3(&ir, &budget).unwrap();
    assert!(epub_stats.chapter_count >= 1);
    assert!(verify_ocf_uncompressed_mimetype(&epub_bytes));
    let epub_report = Epub3Inspector::inspect(&epub_bytes, &budget).unwrap();
    assert!(epub_report.valid_ocf_mimetype_header && !epub_report.opf_path.is_empty());
    let from_epub = import_epub3_to_pages(&epub_bytes, &budget).unwrap();
    let (epub_text, _, _) = from_epub.body_text_and_runs().unwrap();
    for needle in ["1장 아키텍처 개요", "Mixed Korean 한글", "Bold Hyperlink"] {
        assert!(
            epub_text.contains(needle),
            "EPUB3 roundtrip lost '{}': {}",
            needle,
            epub_text
        );
    }
}

#[test]
fn xml_entities_omml_conversion_and_adversarial_security_guards() {
    let budget = SecurityBudget::strict_default();
    let raw = "5 < 10 & \"quote\" 'apos' > 0";
    assert_eq!(decode_xml_entities(&escape_xml_text(raw)), raw);
    assert_eq!(decode_xml_entities(&escape_xml_attr(raw)), raw);
    assert_eq!(decode_xml_entities("&#xD55C;&#44544;"), "한글");

    let omml_xml = "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"><m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f></m:oMath>";
    let arena = XmlArena::parse_xml(omml_xml, false, &budget).unwrap();
    let root = arena.find_first_local(arena.root, "oMath").unwrap();
    let latex = omml_node_to_latex(&arena, root);
    assert!(latex.contains("\\frac") && latex.contains('x') && latex.contains('y'));

    let mut tight = SecurityBudget::strict_default();
    tight = tight.with_max_xml_depth(8);
    let deep_xml = format!("{}{}{}", "<a>".repeat(32), "x", "</a>".repeat(32));
    assert!(XmlArena::parse_xml(&deep_xml, false, &tight).is_err());

    let mut small_nodes = SecurityBudget::strict_default();
    small_nodes = small_nodes.with_max_xml_nodes(16);
    let wide_xml = format!("<r>{}</r>", "<x/>".repeat(64));
    assert!(XmlArena::parse_xml(&wide_xml, false, &small_nodes).is_err());

    let traversal_zip = write_opc_ocf_zip(
        &[ZipOutEntry {
            path: "../etc/passwd".to_string(),
            data: b"evil".to_vec(),
            compress_deflate: false,
        }],
        &budget,
    )
    .unwrap();
    assert!(read_opc_ocf_zip(&traversal_zip, &budget).is_err());
}
