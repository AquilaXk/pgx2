#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-interop`: XML pull arena & writer, OPC/OCF ZIP codec,
//! bidirectional DOCX (OOXML+OMML), HTML5 (+MathML/SVG), and EPUB 3.3 roundtrips & budgets.

use pgx2_contracts::SecurityBudget;
use pgx2_equation::parse_latex_equation;
use pgx2_interop::*;
use pgx2_model::{CellAlign, PagesDocument, TextAlignment};

fn build_sample_ir() -> InteropDocumentIr {
    let mut ir = InteropDocumentIr {
        title: "Pure-Rust Interop Spec".to_string(),
        language: "ko".to_string(),
        header_text: "Header Text".to_string(),
        footer_text: "Footer Text".to_string(),
        ..InteropDocumentIr::default()
    };
    ir.blocks.push(InteropBlock::Heading {
        level: 1,
        spans: vec![InteropSpan::plain("Chapter 1 Overview")],
    });
    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Left,
        spans: vec![
            InteropSpan::plain("Normal text with "),
            InteropSpan {
                text: "bold italic link".to_string(),
                bold: true,
                italic: true,
                underline: true,
                link_url: Some("https://example.org/spec".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                footnote_id: Some(1),
                ..InteropSpan::default()
            },
        ],
    });
    ir.blocks.push(InteropBlock::ListItem {
        ordered: false,
        level: 0,
        spans: vec![InteropSpan::plain("Bullet item one")],
    });
    ir.blocks.push(InteropBlock::ListItem {
        ordered: true,
        level: 0,
        spans: vec![InteropSpan::plain("Numbered item one")],
    });
    ir.blocks.push(InteropBlock::Table(InteropTable {
        name: "Summary".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        col_widths_pt: vec![150.0, 150.0],
        cells: vec![
            vec![
                InteropTableCell {
                    text: "Key".to_string(),
                    bold: true,
                    shaded: true,
                    align: CellAlign::Center,
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "Val".to_string(),
                    bold: true,
                    shaded: true,
                    align: CellAlign::Right,
                    ..InteropTableCell::default()
                },
            ],
            vec![
                InteropTableCell {
                    text: "Score".to_string(),
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "98.5".to_string(),
                    number: Some(98.5),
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
    ir.footnotes.push(InteropFootnote {
        number: 1,
        text: "First interop footnote body.".to_string(),
    });
    ir
}

#[test]
fn xml_pull_writer_escape_and_arena_roundtrip_with_depth_budget() {
    let budget = SecurityBudget::strict_default();
    assert_eq!(split_qname("w:body"), ("w", "body"));
    assert_eq!(split_qname("plain"), ("", "plain"));
    let raw = "A < B & C > D \"q\" 's'";
    assert_eq!(decode_xml_entities(&escape_xml_text(raw)), raw);
    assert_eq!(decode_xml_entities(&escape_xml_attr(raw)), raw);

    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("w:doc", &[("xmlns:w", "urn:test"), ("id", "a&b")]);
    w.text("Hello <world>");
    w.empty_tag("w:br", &[]);
    w.close_tag("w:doc");
    let xml = w.into_string();
    let arena = XmlArena::parse_xml(&xml, false, &budget).unwrap();
    let root = arena.root;
    assert!(arena.collect_text(root).contains("Hello <world>"));

    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_interop_xml_depth(4);
    let deep = format!("{}{}", "<a>".repeat(12), "</a>".repeat(12));
    assert!(XmlArena::parse_xml(&deep, false, &tiny).is_err());
}

#[test]
fn opc_ocf_zip_roundtrip_and_entry_budget_enforcement() {
    let budget = SecurityBudget::strict_default();
    let entries = vec![
        ZipOutEntry::stored("mimetype", b"application/epub+zip".to_vec()),
        ZipOutEntry::deflated("META-INF/container.xml", b"<container/>".to_vec()),
    ];
    let bytes = write_opc_ocf_zip(&entries, &budget).unwrap();
    assert!(verify_ocf_uncompressed_mimetype(&bytes));
    let read_back = read_opc_ocf_zip(&bytes, &budget).unwrap();
    assert_eq!(read_back.len(), 2);
    assert_eq!(read_back["mimetype"], b"application/epub+zip");

    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_interop_archive_entries(1);
    assert!(read_opc_ocf_zip(&bytes, &tiny).is_err());
}

#[test]
fn omml_math_node_roundtrip_preserves_fractions_and_radicals() {
    let budget = SecurityBudget::strict_default();
    let ast = parse_latex_equation(r"\frac{x+1}{y-1} + \sqrt{z^2}", &budget).unwrap();
    let mut w = XmlWriter::new();
    write_omml_math_node(&mut w, &ast);
    let omml = format!(
        "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">{}</m:oMath>",
        w.into_string()
    );
    let arena = XmlArena::parse_xml(&omml, false, &budget).unwrap();
    let omath = arena
        .find_first_local(arena.root, "oMath")
        .expect("oMath root element");
    let latex = omml_node_to_latex(&arena, omath);
    assert!(latex.contains(r"\frac"));
    assert!(latex.contains(r"\sqrt"));
}

#[test]
fn docx_export_inspect_and_reimport_roundtrips_rich_content() {
    let budget = SecurityBudget::strict_default();
    let ir = build_sample_ir();
    let (docx, stats) = export_ir_to_docx(&ir, &budget).unwrap();
    assert!(stats.paragraph_count >= 2);
    assert!(stats.table_count >= 1);
    assert!(stats.equation_count >= 1);
    let report = DocxInspector::inspect(&docx, &budget).unwrap();
    assert!(report.has_content_types);
    assert!(report.has_root_rels);
    assert!(report.omml_equation_count >= 1);

    let mut pages = import_docx_to_pages(&docx, &budget).unwrap();
    let snap = pages.read_body_snapshot().unwrap();
    assert!(snap.text.contains("Chapter 1 Overview"));
    assert!(snap.text.contains("Normal text"));
    assert!(!pages.tables().unwrap().is_empty());

    let (docx2, _) = export_pages_to_docx(&mut pages, None, &budget).unwrap();
    assert!(
        DocxInspector::inspect(&docx2, &budget)
            .unwrap()
            .has_content_types
    );
}

#[test]
fn html5_export_parse_and_reimport_preserves_structure_and_mathml() {
    let budget = SecurityBudget::strict_default();
    let ir = build_sample_ir();
    let css = build_html5_stylesheet(&ir);
    assert!(css.contains("font-family"));
    let mut xhtml = String::new();
    let mut xstats = Html5ExportStats::default();
    render_ir_blocks_xhtml(&ir.blocks, true, &mut xhtml, &mut xstats);
    assert!(xhtml.contains("<h1"));
    assert!(xhtml.contains("<table"));
    assert!(xhtml.contains("<math"));

    let (html, stats) = export_ir_to_html5(&ir);
    assert!(stats.html_bytes > 500);
    assert!(html.contains("<!DOCTYPE html>"));
    let parsed_ir = parse_html_or_xhtml_into_ir(&html, true, &budget).unwrap();
    assert!(!parsed_ir.blocks.is_empty());

    let mut pages = import_html5_to_pages(&html, &budget).unwrap();
    let snap = pages.read_body_snapshot().unwrap();
    assert!(snap.text.contains("Chapter 1 Overview"));
    let (html2, _) = export_pages_to_html5(&mut pages, None, &budget).unwrap();
    assert!(html2.contains("Chapter 1 Overview"));
}

#[test]
fn epub3_export_inspect_and_reimport_verifies_ocf_mimetype_and_chapters() {
    let budget = SecurityBudget::strict_default();
    let ir = build_sample_ir();
    let (epub, stats) = export_ir_to_epub3(&ir, &budget).unwrap();
    assert!(stats.chapter_count >= 1);
    assert!(verify_ocf_uncompressed_mimetype(&epub));
    let rep = Epub3Inspector::inspect(&epub, &budget).unwrap();
    assert!(rep.valid_ocf_mimetype_header);
    assert!(rep.spine_chapter_count >= 1);

    let mut pages = import_epub3_to_pages(&epub, &budget).unwrap();
    assert!(pages
        .read_body_snapshot()
        .unwrap()
        .text
        .contains("Chapter 1 Overview"));
    let (epub2, _) = export_pages_to_epub3(&mut pages, None, &budget).unwrap();
    assert!(
        Epub3Inspector::inspect(&epub2, &budget)
            .unwrap()
            .valid_ocf_mimetype_header
    );
}

#[test]
fn pages_document_direct_roundtrip_across_all_three_interop_formats() {
    let budget = SecurityBudget::strict_default();
    let mut doc =
        PagesDocument::new_blank_korean_a4("상호운용 라운드트립 문서\n두 번째 단락").unwrap();
    let (docx, _) = export_pages_to_docx(&mut doc, None, &budget).unwrap();
    let (html, _) = export_pages_to_html5(&mut doc, None, &budget).unwrap();
    let (epub, _) = export_pages_to_epub3(&mut doc, None, &budget).unwrap();

    assert!(import_docx_to_pages(&docx, &budget)
        .unwrap()
        .read_body_snapshot()
        .unwrap()
        .text
        .contains("상호운용"));
    assert!(import_html5_to_pages(&html, &budget)
        .unwrap()
        .read_body_snapshot()
        .unwrap()
        .text
        .contains("상호운용"));
    assert!(import_epub3_to_pages(&epub, &budget)
        .unwrap()
        .read_body_snapshot()
        .unwrap()
        .text
        .contains("상호운용"));
}

#[test]
fn corrupt_docx_and_epub_inputs_fail_closed() {
    let budget = SecurityBudget::strict_default();
    assert!(DocxInspector::inspect(b"not a zip", &budget).is_err());
    assert!(import_docx_to_pages(b"not a zip", &budget).is_err());
    assert!(Epub3Inspector::inspect(b"not an epub", &budget).is_err());
    assert!(import_epub3_to_pages(b"not an epub", &budget).is_err());
    assert!(!verify_ocf_uncompressed_mimetype(b"invalid"));
}

#[test]
fn interop_export_preserves_unmodified_native_table_cached_values() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples/native_pages/native_invoice_live_formulas_table.pages");
    let Ok(bytes) = std::fs::read(&fixture) else {
        return;
    };
    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::open_zip_bytes(&bytes).unwrap();
    let before = doc.tables().unwrap();
    assert!(!before.is_empty());
    assert!(before.iter().all(|t| t.is_native_archive()));

    let _ir = InteropDocumentIr::extract_from_pages(&mut doc, None, &budget).unwrap();
    let _ext = pgx2_interop::extract_ir_with_extensions(&mut doc, None, &budget).unwrap();

    let after = doc.tables().unwrap();
    assert_eq!(before.len(), after.len());
    for (b, a) in before.iter().zip(&after) {
        assert!(a.is_native_archive());
        assert_eq!(b.cells, a.cells);
        assert_eq!(b.ext.typed_values, a.ext.typed_values);
    }
}
