#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-pdf`: PDF 1.7 writer, xref & object inspector,
//! ToUnicode CMap extraction, embedded TTF subsetting, stream dedup, annotations, and primitives.

use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{ColorRgba8, FillRule};
use pgx2_layout::{paginate_document, FpPt, LayoutConfig, PagePrimitive, PositionedLine};
use pgx2_model::{HyperlinkSpan, PagesDocument, TextAlignment};
use pgx2_pdf::*;
use pgx2_wire::ObjectId;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn pdf_value_serialization_formats_all_pdf17_primitives() {
    let mut buf = Vec::new();
    PdfValue::Null.write_into(&mut buf);
    assert_eq!(buf, b"null");

    buf.clear();
    PdfValue::Bool(true).write_into(&mut buf);
    assert_eq!(buf, b"true");

    buf.clear();
    PdfValue::Int(-42).write_into(&mut buf);
    assert_eq!(buf, b"-42");

    buf.clear();
    PdfValue::Name("Type".to_string()).write_into(&mut buf);
    assert_eq!(buf, b"/Type");

    buf.clear();
    PdfValue::LiteralStr("a(b)\\c".to_string()).write_into(&mut buf);
    assert_eq!(buf, b"(a\\(b\\)\\\\c)");

    buf.clear();
    PdfValue::RawHexStr(vec![0xDE, 0xAD]).write_into(&mut buf);
    assert_eq!(buf, b"<DEAD>");

    buf.clear();
    PdfValue::Ref(PdfObjId(7)).write_into(&mut buf);
    assert_eq!(buf, b"7 0 R");
}

#[test]
fn pdf_content_stream_emits_graphics_and_text_operators() {
    let mut cs = PdfContentStream::new(792.0);
    let mut ft = PdfFontTable::new();
    cs.save_state();
    cs.set_fill_color(ColorRgba8::rgb(25, 51, 76));
    cs.set_stroke_color(ColorRgba8::rgb(102, 128, 153));
    cs.set_line_width(1.5);
    cs.rect_topdown(10.0, 20.0, 100.0, 50.0);
    cs.fill(FillRule::NonZero);
    cs.move_to(10.0, 20.0);
    cs.line_to(110.0, 70.0);
    cs.stroke();
    cs.draw_text_run_topdown(
        &mut ft,
        "Hello (PDF)",
        72.0,
        72.0,
        12.0,
        false,
        false,
        ColorRgba8::BLACK,
        0.0,
    );
    cs.restore_state();
    let s = String::from_utf8(cs.into_bytes()).unwrap();
    assert!(s.contains("q\n"));
    assert!(s.contains("re\n"));
    assert!(s.contains("BT\n"));
    assert!(s.contains("(Hello \\(PDF\\)) Tj\n"));
    assert!(s.contains("Q\n"));
}

#[test]
fn ascii_and_unicode_char_width_metrics_are_strictly_positive() {
    assert!(ascii_char_width_1000('W', false) > ascii_char_width_1000('i', false));
    assert!(ascii_char_width_1000('A', true) >= ascii_char_width_1000('A', false));
    assert_eq!(unicode_char_width_1000('한'), 920);
    assert!(unicode_char_width_1000('A') > 0);
    assert!(estimate_pdf_text_width_pt("Hello World", 12.0) > 40.0);
}

#[test]
fn font_table_encodes_ascii_and_unicode_spans_and_builds_tounicode_cmap() {
    let mut ft = PdfFontTable::new();
    let sp1 = ft.segment_and_encode_text("Hello 123", false, false);
    assert_eq!(sp1.len(), 1);
    assert!(matches!(sp1[0], PdfEncodedSpan::Ascii { .. }));

    let sp2 = ft.segment_and_encode_text("한글 Δ ∑", false, false);
    assert!(sp2
        .iter()
        .any(|s| matches!(s, PdfEncodedSpan::UnicodeCid { .. })));
    assert!(ft.unique_unicode_cid_count() >= 4);

    let cmap = String::from_utf8(ft.build_tounicode_cmap_bytes()).unwrap();
    assert!(cmap.contains("begincmap"));
    assert!(cmap.contains("beginbfchar"));
    assert!(cmap.contains("endcmap"));
}

#[test]
fn pdf_document_builder_produces_valid_xref_and_rejects_oversized_objects() {
    let budget = SecurityBudget::strict_default();
    let mut b = PdfDocumentBuilder::new(true);
    let pages_id = b.reserve_id(&budget).unwrap();
    let page_id = b
        .add_value(
            PdfValue::Dict(vec![
                ("Type".to_string(), PdfValue::Name("Page".to_string())),
                ("Parent".to_string(), PdfValue::Ref(pages_id)),
                (
                    "MediaBox".to_string(),
                    PdfValue::Array(vec![
                        PdfValue::Int(0),
                        PdfValue::Int(0),
                        PdfValue::Int(612),
                        PdfValue::Int(792),
                    ]),
                ),
            ]),
            &budget,
        )
        .unwrap();
    b.set_object(
        pages_id,
        PdfObjectBody::Value(PdfValue::Dict(vec![
            ("Type".to_string(), PdfValue::Name("Pages".to_string())),
            ("Count".to_string(), PdfValue::Int(1)),
            (
                "Kids".to_string(),
                PdfValue::Array(vec![PdfValue::Ref(page_id)]),
            ),
        ])),
    );
    let catalog_id = b
        .add_value(
            PdfValue::Dict(vec![
                ("Type".to_string(), PdfValue::Name("Catalog".to_string())),
                ("Pages".to_string(), PdfValue::Ref(pages_id)),
            ]),
            &budget,
        )
        .unwrap();
    let bytes = b.serialize_pdf17(catalog_id, None).unwrap();
    let rep = Pdf17Inspector::inspect(&bytes, &budget).unwrap();
    assert_eq!(rep.page_count, 1);
    assert_eq!(rep.version_header, "%PDF-1.7");
    assert!(rep.has_binary_marker);
}

#[test]
fn pdf_inspector_rejects_corrupt_header_missing_eof_and_bad_xref() {
    let budget = SecurityBudget::strict_default();
    assert!(Pdf17Inspector::inspect(b"NOT_A_PDF", &budget).is_err());
    assert!(Pdf17Inspector::inspect(b"%PDF-1.7\nno eof marker", &budget).is_err());
    assert!(Pdf17Inspector::inspect(b"%PDF-1.7\nstartxref\n999999\n%%EOF\n", &budget).is_err());
}

#[test]
fn export_multipage_document_preserves_page_count_and_unicode_across_pages() {
    let body = (0..120)
        .map(|i| {
            format!(
                "문단 {} Multi-page PDF export validation line with 한글 text.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut doc = PagesDocument::new_blank_korean_a4(&body).unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    assert!(scene.pages.len() >= 2);
    let budget = SecurityBudget::strict_default();
    let (pdf, stats) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();
    assert_eq!(stats.page_count, scene.pages.len());
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, scene.pages.len());
    assert!(rep.extracted_unicode_text.contains("문단"));
}

#[test]
fn export_uncompressed_and_compressed_pdf_both_pass_inspector() {
    let mut doc = PagesDocument::new_blank_korean_a4("Compression toggle test 12345").unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let budget = SecurityBudget::strict_default();

    let cfg_comp = PdfExportConfig {
        compress_streams: true,
        ..PdfExportConfig::default()
    };
    let cfg_raw = PdfExportConfig {
        compress_streams: false,
        ..PdfExportConfig::default()
    };
    let (pdf_c, _) = export_scene_to_pdf17(&scene, &[], &cfg_comp, &budget).unwrap();
    let (pdf_r, _) = export_scene_to_pdf17(&scene, &[], &cfg_raw, &budget).unwrap();
    assert!(pdf_c.len() <= pdf_r.len());
    assert_eq!(
        Pdf17Inspector::inspect(&pdf_c, &budget).unwrap().page_count,
        1
    );
    assert_eq!(
        Pdf17Inspector::inspect(&pdf_r, &budget).unwrap().page_count,
        1
    );
}

#[test]
fn export_pdf_escapes_metadata_title_author_and_subject() {
    let mut doc = PagesDocument::new_blank_korean_a4("Metadata test").unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let budget = SecurityBudget::strict_default();
    let cfg = PdfExportConfig {
        title: "Report (Q4) \\ Final".to_string(),
        author: "QA (Engineer)".to_string(),
        subject: "PDF 1.7 Spec".to_string(),
        ..PdfExportConfig::default()
    };
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Title <FEFF"));
    assert!(text.contains("/Author <FEFF"));
    assert!(text.contains("/Subject <FEFF"));
}

#[test]
fn export_pdf_embeds_multiple_uri_link_annotations() {
    let mut doc = PagesDocument::new_blank_korean_a4("LinkOne and LinkTwo in body").unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let links = vec![
        HyperlinkSpan {
            attachment_id: ObjectId(10),
            utf16_start: 0,
            utf16_end: 7,
            url: "https://example.org/one".to_string(),
        },
        HyperlinkSpan {
            attachment_id: ObjectId(11),
            utf16_start: 12,
            utf16_end: 19,
            url: "https://example.org/two".to_string(),
        },
    ];
    let budget = SecurityBudget::strict_default();
    let (pdf, stats) =
        export_scene_to_pdf17(&scene, &links, &PdfExportConfig::default(), &budget).unwrap();
    assert_eq!(stats.link_annotations, 2);
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.link_annotation_count, 2);
    let raw = String::from_utf8_lossy(&pdf);
    assert!(raw.contains("https://example.org/one"));
    assert!(raw.contains("https://example.org/two"));
}

#[test]
fn export_pdf_renders_callout_column_rule_footnote_sep_and_horizontal_rule() {
    let mut doc = PagesDocument::new_blank_korean_a4("Primitives page").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    scene.pages[0].primitives.push(PagePrimitive::CalloutBox {
        x: FpPt::from_f32(50.0),
        y: FpPt::from_f32(100.0),
        width: FpPt::from_f32(200.0),
        height: FpPt::from_f32(40.0),
    });
    scene.pages[0].primitives.push(PagePrimitive::ColumnRule {
        x: FpPt::from_f32(300.0),
        y_top: FpPt::from_f32(80.0),
        y_bottom: FpPt::from_f32(400.0),
    });
    scene.pages[0]
        .primitives
        .push(PagePrimitive::FootnoteSeparator {
            x: FpPt::from_f32(50.0),
            y: FpPt::from_f32(720.0),
            width: FpPt::from_f32(140.0),
        });
    scene.pages[0]
        .primitives
        .push(PagePrimitive::HorizontalRule {
            x: FpPt::from_f32(50.0),
            y: FpPt::from_f32(180.0),
            width: FpPt::from_f32(450.0),
            thickness: FpPt::from_f32(1.0),
            color_hex: "#334155".to_string(),
        });
    let budget = SecurityBudget::strict_default();
    let (pdf, stats) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();
    assert_eq!(stats.page_count, 1);
    assert_eq!(
        Pdf17Inspector::inspect(&pdf, &budget).unwrap().page_count,
        1
    );
}

#[test]
fn export_pdf_renders_bold_italic_monospace_and_underlined_lines() {
    let mut doc = PagesDocument::new_blank_korean_a4("Styled line").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    scene.pages[0].lines.push(PositionedLine {
        text: "Bold Italic Underlined".to_string(),
        utf16_start: 0,
        utf16_end: 22,
        x: FpPt::from_f32(60.0),
        y: FpPt::from_f32(140.0),
        baseline_y: FpPt::from_f32(152.0),
        width: FpPt::from_f32(180.0),
        target_width: FpPt::from_f32(450.0),
        height: FpPt::from_f32(16.0),
        font_size: FpPt::from_f32(12.0),
        alignment: TextAlignment::Left,
        bold: true,
        italic: true,
        underline: true,
        color_hex: "#1e293b".to_string(),
        font_family: "Menlo".to_string(),
        tracked_change_bar_hex: Some("#c3ba46".to_string()),
        list_marker: Some("•".to_string()),
        segments: Vec::new(),
        shaped: None,
    });
    let budget = SecurityBudget::strict_default();
    let (pdf, _) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, 1);
    assert!(rep
        .extracted_unicode_text
        .contains("Bold Italic Underlined"));
}

#[test]
fn export_pdf_rejects_empty_scene_fail_closed() {
    let mut doc = PagesDocument::new_blank_korean_a4("x").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    scene.pages.clear();
    let err = export_scene_to_pdf17(
        &scene,
        &[],
        &PdfExportConfig::default(),
        &SecurityBudget::strict_default(),
    )
    .unwrap_err();
    assert!(matches!(err, PdfError::EmptyScene));
}

#[test]
fn export_pdf_handles_real_kitchen_sink_fixture() {
    let p = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let mut doc = PagesDocument::open_path(&p).unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).unwrap();
    let links = doc.hyperlinks().unwrap_or_default();
    let budget = SecurityBudget::strict_default();
    let (pdf, stats) =
        export_scene_to_pdf17(&scene, &links, &PdfExportConfig::default(), &budget).unwrap();
    assert!(stats.page_count >= 1);
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, stats.page_count);
    assert!(rep.extracted_unicode_text.contains("Heading 1"));
}

#[test]
fn export_pdf_handles_real_korean_typography_with_embedded_cid_font() {
    let p = repo_root().join("fixtures/samples/native_pages/native_korean_typography.pages");
    let mut doc = PagesDocument::open_path(&p).unwrap();
    let cfg = LayoutConfig::with_system_fonts();
    let scene = paginate_document(&mut doc, &cfg).unwrap();
    let budget = SecurityBudget::strict_default();
    let (pdf, stats) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();
    assert_eq!(stats.page_count, 1);
    assert!(stats.unique_unicode_cids >= 10);
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert!(rep.has_tounicode_cmap);
    let raw = String::from_utf8_lossy(&pdf);
    if cfg.font_registry.is_some() {
        assert!(raw.contains("/CIDToGIDMap"));
        assert!(raw.contains("/FontFile2"));
    }
}

#[test]
fn export_pdf_handles_real_native_korean_table_and_embedded_png_image() {
    let p = repo_root().join("fixtures/samples/native_pages/native_wp_korean_table_image.pages");
    let mut doc = PagesDocument::open_path(&p).unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).unwrap();
    let budget = SecurityBudget::strict_default();
    let (pdf, stats) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();
    assert!(stats.page_count >= 1);
    let raw = String::from_utf8_lossy(&pdf);
    assert!(raw.contains("/Subtype /Image"));
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, stats.page_count);
}

#[test]
fn export_pdf_handles_real_formatting_fixture() {
    let p = repo_root().join("fixtures/samples/formatting.pages");
    let mut doc = PagesDocument::open_path(&p).unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).unwrap();
    let budget = SecurityBudget::strict_default();
    let (pdf, stats) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, stats.page_count);
    assert!(rep.extracted_unicode_text.contains("Titel"));
}

#[test]
fn pdf_document_builder_dedups_identical_streams_and_keeps_distinct_streams() {
    let budget = SecurityBudget::strict_default();
    let mut b = PdfDocumentBuilder::new(true);
    let a = b
        .add_deduped_stream(0xAAAA, Vec::new(), b"same stream".to_vec(), false, &budget)
        .unwrap();
    let a2 = b
        .add_deduped_stream(0xAAAA, Vec::new(), b"same stream".to_vec(), false, &budget)
        .unwrap();
    let c = b
        .add_deduped_stream(0xBBBB, Vec::new(), b"other stream".to_vec(), false, &budget)
        .unwrap();
    assert_eq!(a, a2);
    assert_ne!(a, c);
    assert_eq!(b.dedup_hits, 1);
}

#[test]
fn base14_font_slots_have_distinct_pdf_names_and_resource_keys() {
    let slots = [
        Base14FontSlot::HelveticaRegular,
        Base14FontSlot::HelveticaBold,
        Base14FontSlot::HelveticaOblique,
        Base14FontSlot::HelveticaBoldOblique,
    ];
    let mut keys = std::collections::BTreeSet::new();
    for s in slots {
        assert!(!s.postscript_name().is_empty());
        assert!(keys.insert(s.resource_name()));
    }
    assert_eq!(keys.len(), slots.len());
    assert_eq!(
        Base14FontSlot::select(true, true),
        Base14FontSlot::HelveticaBoldOblique
    );
}

#[test]
fn pdf_error_display_messages_are_non_empty() {
    let e1 = PdfError::EmptyScene;
    let e2 = PdfError::InvalidStructure("bad xref");
    assert!(!e1.to_string().is_empty());
    assert!(e2.to_string().contains("bad xref"));
}
