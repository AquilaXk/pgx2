#![forbid(unsafe_code)]

//! Wave 2 comprehensive interop round-trip and adversarial malformed-input tests
//! covering InteropIrExtensions, DOCX, RTF 1.9, Markdown, EPUB 3.3, and HTML5.

use pgx2_contracts::SecurityBudget;
use pgx2_image::encode_png_rgba;
use pgx2_interop::{
    export_ir_to_html5, export_ir_with_extensions_to_docx, export_pages_to_docx,
    export_pages_to_epub3_with_options, export_pages_to_html5, export_pages_to_rtf,
    import_docx_to_pages, import_epub3_to_pages, import_html5_to_pages, import_markdown_to_pages,
    import_rtf_to_pages, materialize_ir_with_extensions, parse_docx_into_ir_with_extensions,
    parse_html_or_xhtml_into_ir, parse_markdown_into_ir, parse_rtf_into_ir, read_opc_ocf_zip,
    verify_ocf_uncompressed_mimetype, write_opc_ocf_zip, EpubExportOptions, InteropBlock,
    InteropBlockExt, InteropBookmark, InteropBreakKind, InteropCapitalization, InteropCellExt,
    InteropCellVAlign, InteropComment, InteropDocumentIr, InteropError, InteropFloatingTextbox,
    InteropFootnote, InteropImage, InteropIrExtensions, InteropSectionExt, InteropSpan,
    InteropSpanExt, InteropTable, InteropTableCell, InteropTrackedChange, ZipOutEntry,
};
use pgx2_model::{CellAlign, PagesDocument, TextAlignment, TrackedChangeKind};

fn tiny_png() -> Vec<u8> {
    let rgba = vec![
        30, 64, 175, 255, 255, 255, 255, 255, 255, 255, 255, 255, 30, 64, 175, 255,
    ];
    encode_png_rgba(2, 2, &rgba, None).unwrap()
}

#[test]
fn docx_roundtrip_preserves_comments_revisions_bookmarks_sections_cell_styles_and_textboxes() {
    let budget = SecurityBudget::strict_default();
    let mut ir = InteropDocumentIr {
        title: "Wave 2 DOCX Parity".to_string(),
        language: "en".to_string(),
        header_text: "Default Header".to_string(),
        footer_text: "Default Footer".to_string(),
        ..InteropDocumentIr::default()
    };
    let mut ext = InteropIrExtensions::default();

    ir.blocks.push(InteropBlock::Heading {
        level: 1,
        spans: vec![InteropSpan::plain("Executive Overview")],
    });
    let mut bm = InteropBookmark::default();
    bm.id = 1;
    bm.name = "exec_overview".to_string();
    bm.block_idx = 0;
    ext.bookmarks.push(bm);

    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Justified,
        spans: vec![
            InteropSpan::plain("Reviewed "),
            InteropSpan {
                text: "inserted phrase".to_string(),
                bold: true,
                ..InteropSpan::default()
            },
            InteropSpan::plain(" and "),
            InteropSpan::plain("deleted phrase"),
        ],
    });
    let mut cm = InteropComment::default();
    cm.id = 1;
    cm.author = "QA Reviewer".to_string();
    cm.text = "Verify figures before publication".to_string();
    cm.date_iso = Some("2026-12-27T12:00:00Z".to_string());
    ext.comments.push(cm);

    let mut se_ins = InteropSpanExt::default();
    se_ins.font_family = Some("Georgia".to_string());
    se_ins.background_color_hex = Some("#FEF08A".to_string());
    se_ins.tracking_em = Some(0.05);
    se_ins.capitalization = InteropCapitalization::SmallCaps;
    se_ins.comment_ids = vec![1];
    se_ins.tracked_change = Some(InteropTrackedChange::Insertion {
        author: "Alice".to_string(),
        date_iso: Some("2026-12-27T12:00:00Z".to_string()),
    });
    ext.span_ext.insert((1, 1), se_ins);

    let mut se_del = InteropSpanExt::default();
    se_del.tracked_change = Some(InteropTrackedChange::Deletion {
        author: "Bob".to_string(),
        date_iso: Some("2026-12-27T12:05:00Z".to_string()),
    });
    ext.span_ext.insert((1, 3), se_del);

    ir.blocks.push(InteropBlock::Table(InteropTable {
        name: "StyledGrid".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        col_widths_pt: vec![180.0, 140.0],
        cells: vec![
            vec![
                InteropTableCell {
                    text: "Metric".to_string(),
                    bold: true,
                    shaded: true,
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "Score".to_string(),
                    align: CellAlign::Right,
                    bold: true,
                    shaded: true,
                    ..InteropTableCell::default()
                },
            ],
            vec![
                InteropTableCell {
                    text: "Fidelity".to_string(),
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "99.5".to_string(),
                    number: Some(99.5),
                    align: CellAlign::Right,
                    ..InteropTableCell::default()
                },
            ],
        ],
    }));
    let mut ce = InteropCellExt::default();
    ce.bg_hex = Some("#1E3A5F".to_string());
    ce.fg_hex = Some("#FFFFFF".to_string());
    ce.border_hex = Some("#0F172A".to_string());
    ce.border_width_pt = Some(1.5);
    ce.v_align = InteropCellVAlign::Bottom;
    ce.font_size_pt = Some(12.0);
    ce.italic = true;
    ext.cell_ext.insert((2, 0, 0), ce);

    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Left,
        spans: vec![InteropSpan::plain("Second section landscape body")],
    });
    let mut be_sec = InteropBlockExt::default();
    be_sec.break_before = InteropBreakKind::SectionBreakNextPage;
    ext.block_ext.insert(3, be_sec);

    let mut sec = InteropSectionExt::default();
    sec.block_idx = 0;
    sec.page_width_pt = 841.89;
    sec.page_height_pt = 595.28;
    sec.margins_tblr_pt = [48.0, 48.0, 60.0, 60.0];
    sec.landscape = true;
    sec.column_count = 2;
    sec.title_page = true;
    sec.even_and_odd_headers = true;
    sec.first_header_text = Some("Cover Header".to_string());
    sec.even_header_text = Some("Even Page Header".to_string());
    sec.first_footer_text = Some("Cover Footer".to_string());
    sec.even_footer_text = Some("Even Page Footer".to_string());
    ext.sections.push(sec);

    let mut tb = InteropFloatingTextbox::default();
    tb.x_pt = 72.0;
    tb.y_pt = 144.0;
    tb.width_pt = 220.0;
    tb.height_pt = 80.0;
    tb.text = "Sidebar callout note".to_string();
    tb.fill_hex = Some("#EFF6FF".to_string());
    tb.stroke_hex = Some("#2563EB".to_string());
    tb.after_block_idx = 1;
    ext.floating_textboxes.push(tb);

    let (docx_bytes, stats) = export_ir_with_extensions_to_docx(&ir, &ext, &budget).unwrap();
    assert!(stats.docx_bytes > 1000);

    let parts = read_opc_ocf_zip(&docx_bytes, &budget).unwrap();
    assert!(parts.contains_key("word/comments.xml"));
    assert!(parts.contains_key("word/settings.xml"));
    let doc_xml = std::str::from_utf8(parts.get("word/document.xml").unwrap()).unwrap();
    assert!(doc_xml.contains("w:commentRangeStart"));
    assert!(doc_xml.contains("w:ins "));
    assert!(doc_xml.contains("w:del "));
    assert!(doc_xml.contains("w:delText"));
    assert!(doc_xml.contains("w:bookmarkStart"));
    assert!(doc_xml.contains("w:tcBorders"));
    assert!(doc_xml.contains("w:fill=\"1E3A5F\""));
    assert!(doc_xml.contains("wp:anchor"));
    assert!(doc_xml.contains("w:txbxContent"));
    assert!(doc_xml.contains("w:orient=\"landscape\""));
    assert!(doc_xml.contains("w:cols w:num=\"2\""));
    assert!(doc_xml.contains("w:titlePg"));

    let (parsed_ir, parsed_ext) = parse_docx_into_ir_with_extensions(&docx_bytes, &budget).unwrap();
    assert_eq!(parsed_ext.comments.len(), 1);
    assert_eq!(parsed_ext.comments[0].author, "QA Reviewer");
    assert_eq!(parsed_ext.bookmarks.len(), 1);
    assert_eq!(parsed_ext.bookmarks[0].name, "exec_overview");
    assert_eq!(parsed_ext.floating_textboxes.len(), 1);
    assert_eq!(
        parsed_ext.floating_textboxes[0].text,
        "Sidebar callout note"
    );
    assert_eq!(
        parsed_ext
            .cell_ext
            .get(&(2, 0, 0))
            .and_then(|c| c.bg_hex.as_deref()),
        Some("#1E3A5F")
    );
    assert_eq!(
        parsed_ext
            .cell_ext
            .get(&(2, 0, 0))
            .and_then(|c| c.border_hex.as_deref()),
        Some("#0F172A")
    );
    assert_eq!(parsed_ir.header_text, "Default Header");
    assert_eq!(parsed_ir.footer_text, "Default Footer");

    let mut imported_pages = import_docx_to_pages(&docx_bytes, &budget).unwrap();
    assert_eq!(imported_pages.comments().unwrap().len(), 1);
    let tc = imported_pages.tracked_changes().unwrap();
    assert!(tc.iter().any(|c| c.kind == TrackedChangeKind::Insertion));
    assert!(tc.iter().any(|c| c.kind == TrackedChangeKind::Deletion));
    assert_eq!(imported_pages.floating_shapes().unwrap().len(), 1);
    assert_eq!(
        imported_pages.floating_shapes().unwrap()[0].text,
        "Sidebar callout note"
    );

    let (reexported_docx, _) = export_pages_to_docx(&mut imported_pages, None, &budget).unwrap();
    let re_parts = read_opc_ocf_zip(&reexported_docx, &budget).unwrap();
    assert!(re_parts.contains_key("word/comments.xml"));
}

#[test]
fn docx_styles_xml_inheritance_and_cycle_guard() {
    let budget = SecurityBudget::strict_default();
    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="BaseAccent">
    <w:rPr><w:color w:val="DC2626"/><w:i/><w:rFonts w:ascii="Georgia"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="DerivedAccent">
    <w:basedOn w:val="BaseAccent"/>
    <w:pPr><w:jc w:val="center"/></w:pPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="CyclicA"><w:basedOn w:val="CyclicB"/></w:style>
  <w:style w:type="paragraph" w:styleId="CyclicB"><w:basedOn w:val="CyclicA"/></w:style>
</w:styles>"#;
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="DerivedAccent"/></w:pPr><w:r><w:t>Inherited style text</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="CyclicA"/></w:pPr><w:r><w:t>Cycle safe text</w:t></w:r></w:p>
  </w:body>
</w:document>"#;

    let zip_bytes = write_opc_ocf_zip(
        &[
            ZipOutEntry::deflated("word/document.xml", doc_xml.as_bytes().to_vec()),
            ZipOutEntry::deflated("word/styles.xml", styles_xml.as_bytes().to_vec()),
        ],
        &budget,
    )
    .unwrap();

    let (ir, ext) = parse_docx_into_ir_with_extensions(&zip_bytes, &budget).unwrap();
    assert_eq!(ir.blocks.len(), 2);
    match &ir.blocks[0] {
        InteropBlock::Paragraph { alignment, spans } => {
            assert_eq!(*alignment, TextAlignment::Center);
            assert!(spans[0].italic);
            assert_eq!(spans[0].color_hex.as_deref(), Some("#DC2626"));
        }
        other => panic!("expected paragraph, got {:?}", other),
    }
    assert_eq!(
        ext.span_ext
            .get(&(0, 0))
            .and_then(|s| s.font_family.as_deref()),
        Some("Georgia")
    );
}

#[test]
fn rtf_19_roundtrip_preserves_unicode_styles_lists_tables_and_footnotes() {
    let budget = SecurityBudget::strict_default();
    let mut ir = InteropDocumentIr {
        title: "RTF Parity".to_string(),
        header_text: "RTF Header".to_string(),
        footer_text: "RTF Footer".to_string(),
        ..InteropDocumentIr::default()
    };
    ir.blocks.push(InteropBlock::Heading {
        level: 1,
        spans: vec![InteropSpan::plain("한글 제목 🚀")],
    });
    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Center,
        spans: vec![
            InteropSpan {
                text: "BoldRed".to_string(),
                bold: true,
                color_hex: Some("#DC2626".to_string()),
                font_size_pt: Some(13.0),
                ..InteropSpan::default()
            },
            InteropSpan::plain(" "),
            InteropSpan {
                text: "ItalicUnderline".to_string(),
                italic: true,
                underline: true,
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
        spans: vec![InteropSpan::plain("Bullet alpha")],
    });
    ir.blocks.push(InteropBlock::ListItem {
        ordered: true,
        level: 1,
        spans: vec![InteropSpan::plain("Ordered beta")],
    });
    ir.blocks.push(InteropBlock::Table(InteropTable {
        name: "Grid".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        col_widths_pt: vec![120.0, 120.0],
        cells: vec![
            vec![
                InteropTableCell {
                    text: "Key".to_string(),
                    bold: true,
                    shaded: true,
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "Val".to_string(),
                    align: CellAlign::Right,
                    bold: true,
                    shaded: true,
                    ..InteropTableCell::default()
                },
            ],
            vec![
                InteropTableCell {
                    text: "항목".to_string(),
                    ..InteropTableCell::default()
                },
                InteropTableCell {
                    text: "42".to_string(),
                    number: Some(42.0),
                    align: CellAlign::Right,
                    ..InteropTableCell::default()
                },
            ],
        ],
    }));
    ir.footnotes.push(InteropFootnote {
        number: 1,
        text: "RTF footnote body".to_string(),
    });

    let mut pages_doc =
        materialize_ir_with_extensions(&ir, &InteropIrExtensions::default(), &budget).unwrap();
    let (rtf_str, stats) = export_pages_to_rtf(&mut pages_doc, None, &budget).unwrap();
    assert!(rtf_str.starts_with("{\\rtf1\\ansi\\ansicpg65001"));
    assert_eq!(stats.table_count, 1);
    assert_eq!(stats.list_item_count, 2);
    assert!(stats.color_table_entries >= 1);

    let (parsed_ir, _) = parse_rtf_into_ir(rtf_str.as_bytes(), &budget).unwrap();
    assert_eq!(parsed_ir.header_text, "RTF Header");
    assert_eq!(parsed_ir.footer_text, "RTF Footer");
    assert_eq!(parsed_ir.footnotes.len(), 1);
    assert_eq!(parsed_ir.footnotes[0].text, "RTF footnote body");

    let mut reimported = import_rtf_to_pages(rtf_str.as_bytes(), &budget).unwrap();
    let md = reimported.to_markdown().unwrap();
    assert!(md.contains("한글 제목 🚀"));
    assert!(md.contains("BoldRed"));
    assert!(md.contains("Bullet alpha"));
    assert!(md.contains("Ordered beta"));
    assert_eq!(reimported.tables().unwrap().len(), 1);
    assert_eq!(reimported.footnotes().unwrap().len(), 1);

    let cp1252_rtf = b"{\\rtf1\\ansi\\ansicpg1252 Caf\\'e9 \\u26085?\\par}";
    let (cp_ir, _) = parse_rtf_into_ir(cp1252_rtf, &budget).unwrap();
    match &cp_ir.blocks[0] {
        InteropBlock::Paragraph { spans, .. } => {
            let txt: String = spans.iter().map(|s| s.text.as_str()).collect();
            assert!(txt.contains("Café"));
            assert!(txt.contains('日'));
        }
        other => panic!("expected paragraph, got {:?}", other),
    }
}

#[test]
fn rtf_adversarial_malformed_inputs_fail_closed() {
    let budget = SecurityBudget::strict_default().with_max_interop_xml_depth(8);

    assert!(matches!(
        parse_rtf_into_ir(b"not rtf at all", &budget),
        Err(InteropError::MalformedXml(_))
    ));

    let deep_bomb = format!("{{\\rtf1 {}{} }}", "{".repeat(20), "}".repeat(20));
    assert!(matches!(
        parse_rtf_into_ir(deep_bomb.as_bytes(), &budget),
        Err(InteropError::Budget(b)) if b.code() == "PGX2-B024"
    ));

    assert!(matches!(
        parse_rtf_into_ir(b"{\\rtf1 unclosed", &budget),
        Err(InteropError::MalformedXml(_))
    ));
    assert!(matches!(
        parse_rtf_into_ir(b"{\\rtf1 }extra}", &budget),
        Err(InteropError::MalformedXml(_))
    ));
    assert!(matches!(
        parse_rtf_into_ir(b"{\\rtf1 \\'a}", &budget),
        Err(InteropError::MalformedXml(_))
    ));

    let tiny_budget = SecurityBudget::strict_default().with_max_entry_bytes(32);
    assert!(matches!(
        parse_rtf_into_ir(&[b'a'; 64], &tiny_budget),
        Err(InteropError::Budget(_))
    ));
}

#[test]
fn markdown_import_preserves_headings_inline_lists_quotes_hr_and_gfm_tables() {
    let budget = SecurityBudget::strict_default();
    let md_src = concat!(
        "# Architecture Guide\n\n",
        "This has **bold**, *italic*, `code`, ~~deleted~~, and [Docs](https://example.org/docs).\n\n",
        "> Important architectural quote\n\n",
        "---\n\n",
        "- Top bullet\n",
        "  - Nested bullet\n",
        "1. First ordered\n",
        "2. Second ordered\n\n",
        "| Feature | Status | Score |\n",
        "| :--- | :---: | ---: |\n",
        "| DOCX | Ready | 100 |\n",
        "| RTF | Ready | 98 |\n"
    );

    let (ir, ext) = parse_markdown_into_ir(md_src, &budget).unwrap();
    assert_eq!(ir.title, "Architecture Guide");
    assert!(ext.block_ext.values().any(|b| b.is_blockquote));
    assert!(ext.block_ext.values().any(|b| b.is_horizontal_rule));

    let mut doc = import_markdown_to_pages(md_src, &budget).unwrap();
    let out_md = doc.to_markdown().unwrap();
    assert!(out_md.contains("# Architecture Guide"));
    assert!(out_md.contains("**bold**"));
    assert!(out_md.contains("*italic*"));
    assert!(out_md.contains("`code`"));
    assert!(out_md.contains("[Docs](https://example.org/docs)"));
    assert_eq!(doc.tables().unwrap().len(), 1);
    let tbl = &doc.tables().unwrap()[0];
    assert_eq!(tbl.rows, 3);
    assert_eq!(tbl.cols, 3);
    assert_eq!(tbl.get_cell(1, 2).align, CellAlign::Right);
    assert_eq!(tbl.get_cell(1, 1).align, CellAlign::Center);
}

#[test]
fn markdown_adversarial_inputs_enforce_security_budget() {
    let tiny = SecurityBudget::strict_default().with_max_entry_bytes(64);
    assert!(matches!(
        import_markdown_to_pages(&"x".repeat(128), &tiny),
        Err(InteropError::Budget(_))
    ));

    let shallow = SecurityBudget::strict_default().with_max_interop_xml_depth(4);
    let nested = format!(
        "{}deep{}",
        "[".repeat(8),
        "](https://example.org)".repeat(8)
    );
    assert!(matches!(
        parse_markdown_into_ir(&nested, &shallow),
        Err(InteropError::Budget(b)) if b.code() == "PGX2-B024"
    ));
}

#[test]
fn epub3_options_externalize_images_cover_fixed_layout_and_roundtrip_relative_imgs() {
    let budget = SecurityBudget::strict_default();
    let png = tiny_png();
    let mut ir = InteropDocumentIr {
        title: "Illustrated Book".to_string(),
        language: "en".to_string(),
        ..InteropDocumentIr::default()
    };
    ir.blocks.push(InteropBlock::Heading {
        level: 1,
        spans: vec![InteropSpan::plain("Chapter One")],
    });
    ir.blocks.push(InteropBlock::Image(InteropImage {
        file_name: "diagram.png".to_string(),
        mime_type: "image/png".to_string(),
        bytes: png.clone(),
        width_pt: 200.0,
        height_pt: 150.0,
    }));

    let mut doc =
        materialize_ir_with_extensions(&ir, &InteropIrExtensions::default(), &budget).unwrap();
    let opts = EpubExportOptions::default()
        .with_author("Custom Author")
        .with_modified_iso("2026-12-28T01:00:00Z")
        .with_cover_image("cover.png", "image/png", png.clone())
        .with_externalize_images(true)
        .with_fixed_layout(true);

    let (epub_bytes, stats) = export_pages_to_epub3_with_options(&mut doc, &opts, &budget).unwrap();
    assert!(verify_ocf_uncompressed_mimetype(&epub_bytes));
    assert_eq!(stats.chapter_count, 1);

    let parts = read_opc_ocf_zip(&epub_bytes, &budget).unwrap();
    assert!(parts.contains_key("OEBPS/images/cover.png"));
    assert!(parts.keys().any(|k| k.starts_with("OEBPS/images/img_")));
    let opf = std::str::from_utf8(parts.get("OEBPS/content.opf").unwrap()).unwrap();
    assert!(opf.contains("Custom Author"));
    assert!(opf.contains("2026-12-28T01:00:00Z"));
    assert!(opf.contains("properties=\"cover-image\""));
    assert!(opf.contains("rendition:layout"));
    assert!(opf.contains("pre-paginated"));
    let ch1 = std::str::from_utf8(parts.get("OEBPS/chapter_001.xhtml").unwrap()).unwrap();
    assert!(!ch1.contains("data:image/"));
    assert!(ch1.contains("images/img_"));
    assert!(ch1.contains("name=\"viewport\""));

    let mut imported = import_epub3_to_pages(&epub_bytes, &budget).unwrap();
    let imgs = imported.inline_images().unwrap();
    assert_eq!(imgs.len(), 1);
}

#[test]
fn html5_inline_css_blockquote_and_hr_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let html = r#"<!DOCTYPE html>
<html lang="en">
<head><title>Styled HTML</title></head>
<body>
<article>
<p style="text-align:right"><span style="color:rgb(220, 38, 38);font-size:16pt;background-color:#FEF08A;font-family:Georgia">Styled Run</span></p>
<blockquote><p>Quoted wisdom</p></blockquote>
<hr>
</article>
</body>
</html>"#;

    let mut doc = import_html5_to_pages(html, &budget).unwrap();
    let cstyles = doc.character_styles().unwrap();
    assert!(cstyles.values().any(|cs| {
        cs.font_size_pt.is_some_and(|s| (s - 16.0).abs() < 0.1)
            && cs.background_color.is_some()
            && cs.font_family.as_deref() == Some("Georgia")
    }));
    let pstyles = doc.paragraph_styles().unwrap();
    assert!(pstyles.iter().any(|ps| ps.is_callout));

    let (out_html, _) = export_pages_to_html5(&mut doc, None, &budget).unwrap();
    assert!(out_html
        .to_ascii_lowercase()
        .contains("background-color:#fef08a"));
    assert!(out_html.contains("<blockquote>"));
    assert!(out_html.contains("Styled Run"));
}

#[test]
fn page_layout_doc_auto_enables_fixed_layout_epub3() {
    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_page_layout_a4(2).unwrap();
    let opts = EpubExportOptions::default();
    let (epub_bytes, _) = export_pages_to_epub3_with_options(&mut doc, &opts, &budget).unwrap();
    let parts = read_opc_ocf_zip(&epub_bytes, &budget).unwrap();
    let opf = std::str::from_utf8(parts.get("OEBPS/content.opf").unwrap()).unwrap();
    assert!(opf.contains("pre-paginated"));
}

#[test]
fn docx_multibyte_utf8_color_attributes_do_not_panic() {
    let budget = SecurityBudget::strict_default();
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r>
        <w:rPr>
          <w:color w:val="가나"/>
          <w:shd w:fill="가나"/>
        </w:rPr>
        <w:t>Safe UTF-8 color fallback</w:t>
      </w:r>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:tc>
          <w:tcPr>
            <w:shd w:fill="가나"/>
            <w:tcBorders><w:top w:color="가나" w:sz="4"/></w:tcBorders>
          </w:tcPr>
          <w:p><w:r><w:rPr><w:color w:val="가나"/></w:rPr><w:t>Cell</w:t></w:r></w:p>
        </w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

    let zip_bytes = write_opc_ocf_zip(
        &[ZipOutEntry::deflated(
            "word/document.xml",
            doc_xml.as_bytes().to_vec(),
        )],
        &budget,
    )
    .unwrap();
    let mut doc = import_docx_to_pages(&zip_bytes, &budget).unwrap();
    let md = doc.to_markdown().unwrap();
    assert!(md.contains("Safe UTF-8 color fallback"));
}

#[test]
fn docx_and_html_unbounded_gridspan_colspan_fail_closed_before_alloc() {
    let budget = SecurityBudget::strict_default().with_max_table_cells(1_000);

    let mut docx_rows = String::new();
    docx_rows.push_str("<w:tr>");
    for _ in 0..4 {
        docx_rows.push_str(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="65535"/></w:tcPr><w:p><w:r><w:t>X</w:t></w:r></w:p></w:tc>"#,
        );
    }
    docx_rows.push_str("</w:tr>");
    for _ in 0..5 {
        docx_rows.push_str("<w:tr><w:tc><w:p><w:r><w:t>Y</w:t></w:r></w:p></w:tc></w:tr>");
    }
    let docx_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:tbl>{}</w:tbl></w:body>
</w:document>"#,
        docx_rows
    );
    let zip_bytes = write_opc_ocf_zip(
        &[ZipOutEntry::deflated(
            "word/document.xml",
            docx_xml.as_bytes().to_vec(),
        )],
        &budget,
    )
    .unwrap();
    let derr = parse_docx_into_ir_with_extensions(&zip_bytes, &budget).unwrap_err();
    assert!(matches!(derr, InteropError::Budget(_)), "got {:?}", derr);

    let html_huge = r#"<html><body><table><tr><td colspan="65535">A</td><td colspan="65535">B</td></tr><tr><td>C</td></tr></table></body></html>"#;
    let herr = parse_html_or_xhtml_into_ir(html_huge, true, &budget).unwrap_err();
    assert!(matches!(herr, InteropError::Budget(_)), "got {:?}", herr);

    let html_overflow = format!(
        r#"<html><body><table><tr><td colspan="{}">A</td><td colspan="10">B</td></tr></table></body></html>"#,
        usize::MAX
    );
    let herr2 = parse_html_or_xhtml_into_ir(&html_overflow, true, &budget).unwrap_err();
    assert!(matches!(herr2, InteropError::Budget(_)), "got {:?}", herr2);
}

#[test]
fn rtf_extreme_cellx_values_do_not_overflow_i32() {
    let budget = SecurityBudget::strict_default();
    let rtf =
        b"{\\rtf1\\ansi\\trowd\\cellx-2000000000\\cellx2000000000 Alpha\\cell Beta\\cell\\row}";
    let (ir, _) = parse_rtf_into_ir(rtf, &budget).unwrap();
    assert!(ir
        .blocks
        .iter()
        .any(|b| matches!(b, InteropBlock::Table(_))));
}

#[test]
fn markdown_repeated_unclosed_brackets_parse_in_linear_time() {
    let budget = SecurityBudget::strict_default();
    let md = format!("{}{}", "[".repeat(50_000), " tail");
    let (ir, _) = parse_markdown_into_ir(&md, &budget).unwrap();
    assert_eq!(ir.blocks.len(), 1);

    let md2 = format!("{}]()", "[".repeat(50_000));
    let (ir2, _) = parse_markdown_into_ir(&md2, &budget).unwrap();
    assert_eq!(ir2.blocks.len(), 1);
}

#[test]
fn html5_export_strips_unsafe_uri_schemes_and_keeps_safe_hrefs() {
    let mut ir = InteropDocumentIr {
        title: "Link Scheme Policy".to_string(),
        ..InteropDocumentIr::default()
    };
    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Natural,
        spans: vec![
            InteropSpan {
                text: "EvilJS".to_string(),
                link_url: Some("javascript:alert(1)".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                text: "EvilData".to_string(),
                link_url: Some("data:text/html,<script>alert(1)</script>".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                text: "EvilVbs".to_string(),
                link_url: Some("vbscript:msgbox(1)".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                text: "SafeHttps".to_string(),
                link_url: Some("https://example.org/docs".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                text: "SafeMail".to_string(),
                link_url: Some("mailto:info@example.org".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                text: "SafeFrag".to_string(),
                link_url: Some("#section-1".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                text: "SafeRel".to_string(),
                link_url: Some("chapter2.html".to_string()),
                ..InteropSpan::default()
            },
        ],
    });
    let (html, _) = export_ir_to_html5(&ir);
    assert!(!html.contains("javascript:"));
    assert!(!html.contains("vbscript:"));
    assert!(!html.contains("data:text/html"));
    assert!(html.contains("EvilJS"));
    assert!(html.contains("<a href=\"https://example.org/docs\">SafeHttps</a>"));
    assert!(html.contains("<a href=\"mailto:info@example.org\">SafeMail</a>"));
    assert!(html.contains("<a href=\"#section-1\">SafeFrag</a>"));
    assert!(html.contains("<a href=\"chapter2.html\">SafeRel</a>"));
}

#[test]
fn rtf_19_export_and_import_comprehensive_styles_escapes_cp1252_tables_and_blocks() {
    use pgx2_interop::{export_ir_to_rtf, InteropChart, InteropEquation};

    let budget = SecurityBudget::strict_default();
    let mut ir = InteropDocumentIr {
        title: "Full RTF Spec".to_string(),
        header_text: "Header Line".to_string(),
        footer_text: "Footer Line".to_string(),
        ..InteropDocumentIr::default()
    };
    let mut ext = InteropIrExtensions::default();
    assert!(ext.is_empty());

    for lv in 1..=6u8 {
        ir.blocks.push(InteropBlock::Heading {
            level: lv,
            spans: vec![InteropSpan::plain(format!("Heading Level {lv}"))],
        });
    }
    let para_idx = ir.blocks.len();
    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Right,
        spans: vec![
            InteropSpan {
                text: "Styled {\\}\t\n\u{00A0}".to_string(),
                bold: true,
                italic: true,
                underline: true,
                strikethru: true,
                superscript: true,
                font_size_pt: Some(14.0),
                color_hex: Some("#f0a".to_string()),
                ..InteropSpan::default()
            },
            InteropSpan {
                text: "SubMono".to_string(),
                subscript: true,
                monospace: true,
                link_url: Some("https://example.org".to_string()),
                ..InteropSpan::default()
            },
        ],
    });
    let mut se0 = InteropSpanExt::default();
    se0.font_family = Some("Georgia\\{1}".to_string());
    se0.background_color_hex = Some("#FEF08A".to_string());
    ext.span_ext.insert((para_idx, 0), se0);
    let mut be_quote = InteropBlockExt::default();
    be_quote.is_blockquote = true;
    ext.block_ext.insert(para_idx, be_quote);
    assert!(!ext.is_empty());

    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Justified,
        spans: vec![InteropSpan::plain("Justified body")],
    });
    ir.blocks.push(InteropBlock::Equation(InteropEquation {
        latex_source: "E = mc^2".to_string(),
        mathml: String::new(),
        display_mode: true,
        font_size_pt: 12.0,
    }));
    ir.blocks.push(InteropBlock::Chart(InteropChart {
        title: "Revenue".to_string(),
        kind_name: "ColumnClustered".to_string(),
        width_pt: 320.0,
        height_pt: 200.0,
        svg_markup: "<svg/>".to_string(),
    }));
    ir.blocks.push(InteropBlock::Image(InteropImage {
        file_name: "photo.png".to_string(),
        mime_type: "image/png".to_string(),
        bytes: tiny_png(),
        width_pt: 120.0,
        height_pt: 80.0,
    }));

    let (rtf_out, stats) = export_ir_to_rtf(&ir, &ext, &budget).unwrap();
    assert!(stats.paragraph_count >= 10);
    assert!(rtf_out.contains("\\qr"));
    assert!(rtf_out.contains("\\qj"));
    assert!(rtf_out.contains("\\li720"));
    assert!(rtf_out.contains("\\strike"));
    assert!(rtf_out.contains("\\super"));
    assert!(rtf_out.contains("\\sub"));
    assert!(rtf_out.contains("\\highlight"));
    assert!(rtf_out.contains("[Chart: Revenue (ColumnClustered)]"));
    assert!(rtf_out.contains("[Image: photo.png]"));
    assert!(rtf_out.contains("E = mc^2"));

    let mut cp1252_hex = String::new();
    for b in 0x80u8..=0x9Fu8 {
        cp1252_hex.push_str(&format!("\\'{:02x}", b));
    }
    let rich_rtf = format!(
        concat!(
            "\u{FEFF}{{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1",
            "{{\\fonttbl{{\\f0 Helvetica;}}{{\\f1 Menlo;}}}}",
            "{{\\colortbl;\\red255\\green0\\blue0;;\\red0\\green128\\blue0;}}",
            "{{\\stylesheet IgnoredStyle}}{{\\*\\generator IgnoredGen}}",
            "\\paperw12240\\paperh15840\\margt1440\\margb1440\\margl1440\\margr1440",
            "{{\\header TopHdr}}{{\\footer BotFtr}}",
            "\\pard\\ql\\b\\fs44 TitleOne\\b0\\fs22\\par",
            "\\pard\\qc\\b\\fs34 SubHeadingTwo\\b0\\fs22\\par",
            "\\pard\\qr\\b\\fs28 SubHeadingThree\\b0\\fs22\\par",
            "\\pard\\qj\\li720 {{\\f1\\ul\\strike\\super\\cf1\\cb3 MonoSup}}\\nosupersub\\ulnone\\plain ",
            "Esc\\\\\\{{\\}}~\\~_\\_\\emdash\\endash\\lquote\\rquote\\ldblquote\\rdblquote\\tab\\bullet\\line ",
            "Surrogate\\u-10179?\\u-8640?\\uc2\\u26085?? CP1252:{} \\\n",
            "\\pard\\ls1\\ilvl2 NestedListItem\\par",
            "\\trowd\\trhdr\\cellx2400\\cellx4800",
            "\\pard\\intbl\\qc H1\\par Cont\\cell\\pard\\intbl\\qr H2\\cell\\row",
            "\\trowd\\cellx2400\\cellx4800",
            "\\pard\\intbl Row1A\\cell\\row",
            "{{\\footnote FootnoteBody}}",
            "}}"
        ),
        cp1252_hex
    );

    let (parsed, parsed_ext) = parse_rtf_into_ir(rich_rtf.as_bytes(), &budget).unwrap();
    assert_eq!(parsed.title, "TitleOne");
    assert_eq!(parsed.header_text, "TopHdr");
    assert_eq!(parsed.footer_text, "BotFtr");
    assert!((parsed.page_setup.page_width_pt - 612.0).abs() < 0.5);
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b, InteropBlock::Heading { level: 1, .. })));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b, InteropBlock::Heading { level: 2, .. })));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b, InteropBlock::Heading { level: 3, .. })));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b, InteropBlock::ListItem { level: 2, .. })));
    assert!(parsed_ext.block_ext.values().any(|be| be.is_blockquote));
    let tbl = parsed
        .blocks
        .iter()
        .find_map(|b| match b {
            InteropBlock::Table(t) => Some(t),
            _ => None,
        })
        .expect("parsed RTF table");
    assert_eq!(tbl.rows, 2);
    assert_eq!(tbl.cols, 2);
    assert_eq!(tbl.header_rows, 1);

    let utf8_hex_rtf = b"{\\rtf1\\ansi\\ansicpg65001 \\'ed\\'95\\'9c\\par}";
    let (u8_ir, _) = parse_rtf_into_ir(utf8_hex_rtf, &budget).unwrap();
    match &u8_ir.blocks[0] {
        InteropBlock::Paragraph { spans, .. } => assert!(spans[0].text.contains('한')),
        other => panic!("expected paragraph, got {:?}", other),
    }

    let mut pages_from_full = materialize_ir_with_extensions(&ir, &ext, &budget).unwrap();
    let (ext_ir, ext_out) =
        pgx2_interop::extract_ir_with_extensions(&mut pages_from_full, None, &budget).unwrap();
    assert!(!ext_ir.blocks.is_empty());
    assert!(!ext_out.is_empty());
}
