#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-model`: document creation, UTF-16 run invariants,
//! styles, tables, shapes, masters, linked threads, TOC, footnotes, hyperlinks, and Markdown.

use pgx2_contracts::SecurityBudget;
use pgx2_model::*;
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn blank_korean_a4_and_custom_page_setup_roundtrip_zip_bytes() {
    let mut doc = PagesDocument::new_blank_korean_a4("안녕하세요 모델 테스트").unwrap();
    let setup = doc.page_setup().unwrap();
    assert!((setup.page_width_pt - 595.28).abs() < 1.0);
    assert!((setup.page_height_pt - 841.89).abs() < 1.0);
    let bytes = doc.package.to_zip_bytes().unwrap();
    let reopened = PagesDocument::open_zip_bytes(&bytes).unwrap();
    assert_eq!(
        reopened.read_body_snapshot().unwrap().text,
        "안녕하세요 모델 테스트"
    );
}

#[test]
fn paper_presets_cover_a4_letter_legal_and_orientation_swap() {
    let a4 = PaperPreset::IsoA4.dimensions_for_orientation(PageOrientation::Portrait);
    let a4_land = PaperPreset::IsoA4.dimensions_for_orientation(PageOrientation::Landscape);
    assert!((a4.0 - a4_land.1).abs() < 0.01);
    assert!((a4.1 - a4_land.0).abs() < 0.01);

    let letter = PaperPreset::UsLetter.dimensions_for_orientation(PageOrientation::Portrait);
    assert!((letter.0 - 612.0).abs() < 0.5);
    assert!((letter.1 - 792.0).abs() < 0.5);
    assert_eq!(
        PaperPreset::from_paper_id("na-letter"),
        PaperPreset::UsLetter
    );
    assert_eq!(PaperPreset::IsoA4.canonical_id(), "iso-a4");
}

#[test]
fn utf16_slice_handles_surrogate_pairs_and_empty_ranges() {
    let s = "A😀한B";
    assert_eq!(slice_utf16_range(s, 0, 1), "A");
    assert_eq!(slice_utf16_range(s, 1, 3), "😀");
    assert_eq!(slice_utf16_range(s, 3, 4), "한");
    assert_eq!(slice_utf16_range(s, 4, 5), "B");
    assert_eq!(slice_utf16_range(s, 5, 2), "");
    assert_eq!(slice_utf16_range(s, 10, 20), "");
}

#[test]
fn strip_leading_footnote_mark_removes_only_leading_markers() {
    assert_eq!(
        strip_leading_footnote_mark("\u{FFFC} First note"),
        "First note"
    );
    assert_eq!(
        strip_leading_footnote_mark("\u{FFFC}\tTabbed note"),
        "Tabbed note"
    );
    assert_eq!(strip_leading_footnote_mark("Plain note"), "Plain note");
}

#[test]
fn rgba_color_css_hex_and_tsp_color_roundtrip() {
    let c = RgbaColor {
        r: 0x12,
        g: 0x34,
        b: 0x56,
        a: 0xFF,
    };
    assert_eq!(c.to_css_hex(), "#123456");
    let raw = c.to_tsp_color_bytes();
    assert!(!raw.is_empty());
    let decoded = RgbaColor::from_tsp_color_bytes(&raw).expect("decode TSP color");
    assert!((decoded.r as i16 - c.r as i16).abs() <= 1);
    assert!((decoded.g as i16 - c.g as i16).abs() <= 1);
    assert!((decoded.b as i16 - c.b as i16).abs() <= 1);
}

#[test]
fn object_attribute_table_and_para_data_table_roundtrip() {
    let runs = vec![
        StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(101)),
        },
        StyleRun {
            utf16_index: 12,
            style_id: Some(ObjectId(102)),
        },
        StyleRun {
            utf16_index: 25,
            style_id: None,
        },
    ];
    let enc = encode_object_attribute_table(&runs);
    let dec = decode_object_attribute_table(&enc).unwrap();
    assert_eq!(dec, runs);

    let pdata = vec![
        ParaDataEntry {
            utf16_index: 0,
            first: 1,
            second: 0,
        },
        ParaDataEntry {
            utf16_index: 14,
            first: 2,
            second: 1,
        },
    ];
    let penc = encode_para_data_table(&pdata);
    let pdec = decode_para_data_table(&penc).unwrap();
    assert_eq!(pdec, pdata);
}

#[test]
fn paired_object_spans_closes_open_and_explicitly_terminated_runs() {
    let runs = vec![
        StyleRun {
            utf16_index: 2,
            style_id: Some(ObjectId(500)),
        },
        StyleRun {
            utf16_index: 7,
            style_id: None,
        },
        StyleRun {
            utf16_index: 10,
            style_id: Some(ObjectId(501)),
        },
    ];
    let spans = paired_object_spans(&runs, 15);
    assert_eq!(spans, vec![(2, 7, ObjectId(500)), (10, 15, ObjectId(501))]);
}

#[test]
fn smart_field_template_parsing_and_expansion_supports_all_tokens() {
    let tpl =
        "Page {page} of {pages} | {section_name} | {chapter} | {date} | {author} | {prop:doc_id}";
    let tokens = parse_smart_field_template(tpl);
    assert!(tokens.len() >= 7);
    let mut custom = BTreeMap::new();
    custom.insert("doc_id".to_string(), "PGX-42".to_string());
    let ctx = SmartFieldContext {
        display_page_label: "III".to_string(),
        raw_page_number: 3,
        total_pages: 10,
        section_number: 2,
        section_page_number: 2,
        section_page_count: 5,
        document_title: "Spec".to_string(),
        section_name: "Architecture".to_string(),
        chapter_title: "Overview".to_string(),
        iso_date: "2026-12-25".to_string(),
        author_name: "QA".to_string(),
        custom_properties: custom,
    };
    let expanded = expand_smart_field_template(tpl, &ctx);
    assert!(expanded.contains("Page III of 10"));
    assert!(expanded.contains("Architecture"));
    assert!(expanded.contains("Overview"));
    assert!(expanded.contains("2026-12-25"));
    assert!(expanded.contains("QA"));
    assert!(expanded.contains("PGX-42"));
}

#[test]
fn page_number_formats_render_arabic_roman_alpha_and_korean() {
    assert_eq!(PageNumberFormat::Arabic.format_number(4), "4");
    assert_eq!(PageNumberFormat::RomanLower.format_number(4), "iv");
    assert_eq!(PageNumberFormat::RomanUpper.format_number(9), "IX");
    assert_eq!(PageNumberFormat::AlphaLower.format_number(1), "a");
    assert_eq!(PageNumberFormat::AlphaUpper.format_number(26), "Z");
    assert_eq!(PageNumberFormat::KoreanGanada.format_number(1), "가");
    assert_eq!(PageNumberFormat::PaddedArabic3.format_number(7), "007");
}

#[test]
fn facing_pages_mirrored_margins_resolve_recto_and_verso() {
    let spec = FacingPagesSpec::mirrored(72.0, 48.0, 12.0);
    let odd = spec.resolve_horizontal_margins_q26(0, 54.0, 54.0);
    let even = spec.resolve_horizontal_margins_q26(1, 54.0, 54.0);
    assert!(odd.parity.is_recto());
    assert!(even.parity.is_verso());
    assert!(odd.left_margin_q26 > odd.right_margin_q26);
    assert!(even.right_margin_q26 > even.left_margin_q26);
}

#[test]
fn document_mode_and_facing_pages_persist_across_save_and_reopen() {
    let mut doc = PagesDocument::new_blank_korean_a4("Mode persistence").unwrap();
    doc.set_document_mode(DocumentMode::PageLayout).unwrap();
    doc.set_facing_pages_spec(&FacingPagesSpec::mirrored(64.0, 40.0, 8.0))
        .unwrap();
    let bytes = doc.package.to_zip_bytes().unwrap();
    let mut reopened = PagesDocument::open_zip_bytes(&bytes).unwrap();
    assert_eq!(reopened.document_mode().unwrap(), DocumentMode::PageLayout);
    assert!(reopened.facing_pages_spec().unwrap().enabled);
}

#[test]
fn character_list_and_paragraph_styles_roundtrip_in_stylesheet() {
    let mut doc = PagesDocument::new_blank_korean_a4("Styled text").unwrap();
    let cid = doc.allocate_object_id().unwrap();
    let cobj = build_character_style_object(
        cid,
        doc.stylesheet_id,
        &CharacterStyleSummary {
            id: cid,
            bold: true,
            italic: true,
            underline: true,
            strikethru: true,
            superscript: false,
            subscript: false,
            monospace: true,
            font_size_pt: Some(15.0),
            color: Some(RgbaColor {
                r: 20,
                g: 40,
                b: 200,
                a: 255,
            }),
            ..CharacterStyleSummary::default()
        },
    );
    doc.upsert_stylesheet_style(cobj).unwrap();
    let lid = doc.allocate_object_id().unwrap();
    let lobj = build_list_style_object(lid, doc.stylesheet_id, ListKind::Numbered);
    doc.upsert_stylesheet_style(lobj).unwrap();

    let cstyles = doc.character_styles().unwrap();
    let cs = cstyles.get(&cid).expect("char style decoded");
    assert!(cs.bold && cs.italic && cs.underline && cs.strikethru);
    assert_eq!(cs.font_size_pt, Some(15.0));

    let lstyles = doc.list_styles().unwrap();
    assert_eq!(lstyles.get(&lid), Some(&ListKind::Numbered));
}

#[test]
fn hyperlinks_and_footnotes_persist_and_decode_accurately() {
    let mut doc = PagesDocument::new_blank_korean_a4("Visit site\u{FFFC}").unwrap();
    let hid = doc.allocate_object_id().unwrap();
    let hobj = build_hyperlink_object(hid, "https://host.example/docs", 4);
    let fn_att = doc.allocate_object_id().unwrap();
    let fn_st = doc.allocate_object_id().unwrap();
    let (fa, fs) = build_footnote_objects(fn_att, fn_st, doc.stylesheet_id, "Reference citation");
    doc.upsert_document_objects(vec![hobj, fa, fs]).unwrap();

    let mut snap = doc.read_body_snapshot().unwrap();
    snap.smartfield_runs.push(StyleRun {
        utf16_index: 6,
        style_id: Some(hid),
    });
    snap.smartfield_runs.push(StyleRun {
        utf16_index: 10,
        style_id: None,
    });
    snap.footnote_runs.push(StyleRun {
        utf16_index: 10,
        style_id: Some(fn_att),
    });
    doc.write_body_snapshot(&snap).unwrap();

    let links = doc.hyperlinks().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].url, "https://host.example/docs");

    let fns = doc.footnotes().unwrap();
    assert_eq!(fns.len(), 1);
    assert_eq!(fns[0].text, "Reference citation");
}

#[test]
fn media_asset_registration_and_inline_image_decoding() {
    let mut doc = PagesDocument::new_blank_korean_a4("\u{FFFC}").unwrap();
    let fake_png = pgx2_image::encode_png_rgba(2, 2, &[255u8; 16], None).unwrap();
    let data_id = doc.register_media_asset("photo.png", fake_png).unwrap();
    let att_id = doc.allocate_object_id().unwrap();
    let img_id = doc.allocate_object_id().unwrap();
    let img = InlineImage {
        attachment_id: att_id,
        image_id: img_id,
        data_id,
        anchor_utf16: 0,
        file_name: "photo.png".to_string(),
        width_pt: 120.0,
        height_pt: 80.0,
    };
    let (a_obj, i_obj) = build_inline_image_objects(&img);
    doc.upsert_document_objects(vec![a_obj, i_obj]).unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.attachment_runs.push(StyleRun {
        utf16_index: 0,
        style_id: Some(att_id),
    });
    doc.write_body_snapshot(&snap).unwrap();

    let imgs = doc.inline_images().unwrap();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].file_name, "photo.png");
    assert!((imgs[0].width_pt - 120.0).abs() < 0.1);
}

#[test]
fn table_archive_objects_encode_and_decode_cells_numbers_and_alignments() {
    let mut doc = PagesDocument::new_blank_korean_a4("\u{FFFC}").unwrap();
    let att_id = doc.allocate_object_id().unwrap();
    let table_info_id = doc.allocate_object_id().unwrap();
    let table_model_id = doc.allocate_object_id().unwrap();
    let tile_id = doc.allocate_object_id().unwrap();
    let string_table_id = doc.allocate_object_id().unwrap();
    let mut cells = BTreeMap::new();
    cells.insert((0, 0), TableCell::text("Item"));
    cells.insert((0, 1), TableCell::text("Cost"));
    cells.insert((1, 0), TableCell::text("Engine"));
    cells.insert((1, 1), TableCell::number(42.5));
    let tbl = PagesTable {
        attachment_id: att_id,
        table_info_id,
        table_model_id,
        tile_id,
        string_table_id,
        anchor_utf16: 0,
        name: "Budget".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: true,
        col_widths_pt: vec![120.0, 120.0],
        default_row_height_pt: 24.0,
        cells,
        ext: Default::default(),
    };
    let objs = encode_table_archive_objects(&tbl);
    doc.upsert_document_objects(objs).unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.attachment_runs.push(StyleRun {
        utf16_index: 0,
        style_id: Some(att_id),
    });
    doc.write_body_snapshot(&snap).unwrap();

    let decoded = doc.tables().unwrap();
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].rows, 2);
    assert_eq!(decoded[0].cols, 2);
    assert_eq!(decoded[0].get_cell(0, 0).value.display_text(), "Item");
    assert_eq!(decoded[0].get_cell(1, 1).value.display_text(), "42.5");
}

#[test]
fn floating_shape_roundtrip_and_drawable_node_conversion() {
    let mut doc = PagesDocument::new_blank_korean_a4("Body").unwrap();
    let shape_id = doc.allocate_object_id().unwrap();
    let storage_id = doc.allocate_object_id().unwrap();
    let style_id = doc.allocate_object_id().unwrap();
    let shape = FloatingShape {
        shape_id,
        style_id: Some(style_id),
        storage_id,
        anchor: ShapeAnchor::PageFloating { page_index: 0 },
        x_pt: 120.0,
        y_pt: 150.0,
        width_pt: 200.0,
        height_pt: 90.0,
        corner_radius_pt: 6.0,
        padding_pt: [8.0, 8.0, 8.0, 8.0],
        fill_color: Some(RgbaColor {
            r: 230,
            g: 240,
            b: 255,
            a: 255,
        }),
        stroke_color: Some(RgbaColor {
            r: 20,
            g: 60,
            b: 140,
            a: 255,
        }),
        stroke_width_pt: 1.5,
        has_shadow: true,
        wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 10.0 },
        vertical_align: VerticalTextAlign::Middle,
        internal_columns: ColumnLayoutSpec::single(),
        z_order: 2,
        text: "Callout box".to_string(),
        para_runs: Vec::new(),
        char_runs: Vec::new(),
        bezier_path: None,
        tail_arrow: false,
    };
    let node = floating_shape_to_drawable_node(&shape);
    assert_eq!(node.id, shape_id);
    doc.register_floating_shape(&shape).unwrap();
    let loaded = doc.floating_shapes().unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].text, "Callout box");
    assert_eq!(loaded[0].z_order, 2);
}

#[test]
fn column_layout_spec_resolves_equal_and_custom_widths() {
    let eq = ColumnLayoutSpec::equal(3, 12.0);
    assert_eq!(eq.column_count(), 3);
    let geom = eq.resolve_columns_q26(450 * 64, 64);
    assert_eq!(geom.len(), 3);
    assert_eq!(geom[0].0, 0);
    assert!(geom[1].0 > geom[0].1);
    assert!(geom[2].0 > geom[1].0 + geom[1].1);
}

#[test]
fn section_master_set_selects_first_even_and_odd_headers_footers() {
    let mut master = SectionMasterSet {
        different_left_right: true,
        hide_on_first_page: true,
        ..SectionMasterSet::default()
    };
    master.odd_recto_header.left.template = "Odd Header".to_string();
    master.even_verso_header.right.template = "Even Header".to_string();
    master.first_page_header.center.template = "First Header".to_string();

    let (h_first, _) = master.select_header_footer_for_page(true, PageParity::RectoOdd, true);
    assert!(h_first.is_none());

    master.hide_on_first_page = false;
    let (h_even, _) = master.select_header_footer_for_page(false, PageParity::VersoEven, true);
    assert_eq!(h_even.unwrap().right.template, "Even Header");

    let (h_odd, _) = master.select_header_footer_for_page(false, PageParity::RectoOdd, true);
    assert_eq!(h_odd.unwrap().left.template, "Odd Header");
}

#[test]
fn linked_text_thread_graph_persists_stories_and_frames() {
    let mut doc = PagesDocument::new_blank_korean_a4("").unwrap();
    let mut graph = LinkedTextThreadGraph::default();
    graph
        .canvas_pages
        .push(CanvasPageSpec::standard(0, ObjectId(10)));
    let frame = LinkedTextFrame {
        frame_id: ObjectId(9001),
        thread_id: 1,
        order_in_thread: 0,
        color_tag: ThreadColorTag::Blue,
        name: "Frame 1".to_string(),
        page_index: 0,
        x_pt: 50.0,
        y_pt: 80.0,
        width_pt: 220.0,
        height_pt: 180.0,
        rotation_deg: 0.0,
        padding: FrameInsetPadding::default(),
        columns: FrameColumnSpec::default(),
        wrap_mode: TextWrapMode::NoneOverlay,
        wrap_margin_pt: 0.0,
        vertical_align: VerticalTextAlign::Top,
        fill_rgba: None,
        stroke_rgba: None,
        stroke_width_pt: 0.0,
        corner_radius_pt: 0.0,
        locked: false,
    };
    let _tid = graph.create_thread(
        ObjectId(9000),
        ThreadColorTag::Blue,
        "Linked story text",
        vec![frame],
    );
    doc.set_linked_thread_graph(&graph).unwrap();
    let loaded = doc.linked_thread_graph().unwrap();
    assert_eq!(loaded.stories.len(), 1);
    assert_eq!(loaded.frames.len(), 1);
}

#[test]
fn toc_candidate_harvesting_extracts_body_headings_with_levels() {
    let mut doc = PagesDocument::new_blank_korean_a4("Chapter 1\nBody paragraph").unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.para_runs = vec![
        StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(102)),
        },
        StyleRun {
            utf16_index: 10,
            style_id: Some(ObjectId(101)),
        },
    ];
    doc.write_body_snapshot(&snap).unwrap();
    let styles = doc.paragraph_styles().unwrap();
    let candidates = harvest_toc_candidates(&snap, &styles, &[0], None, false);
    assert!(!candidates.is_empty());
    assert_eq!(candidates[0].raw_title, "Chapter 1");
    let toc_def = TocDefinition::standard_document_toc(ObjectId(9100), "Contents", 0);
    assert_eq!(toc_def.title, "Contents");
}

#[test]
fn markdown_renderer_formats_headings_and_paragraphs() {
    let mut doc = PagesDocument::new_blank_korean_a4("Main Title\nBody line").unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.para_runs = vec![
        StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(102)),
        },
        StyleRun {
            utf16_index: 11,
            style_id: Some(ObjectId(101)),
        },
    ];
    doc.write_body_snapshot(&snap).unwrap();
    let md = doc.to_markdown().unwrap();
    assert!(md.contains("# Main Title"));
    assert!(md.contains("Body line"));
}

#[test]
fn real_kitchen_sink_fixture_decodes_tracked_changes_and_footnotes() {
    let p = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let mut doc = PagesDocument::open_path(&p).unwrap();
    let tc = doc.tracked_changes().unwrap();
    assert!(tc.iter().any(|c| c.kind == TrackedChangeKind::Insertion));
    assert!(tc.iter().any(|c| c.kind == TrackedChangeKind::Deletion));
    let fns = doc.footnotes().unwrap();
    assert_eq!(fns.len(), 1);
    assert!(fns[0].text.contains("What about it"));
}

#[test]
fn real_native_dir_bundle_opens_and_decodes_media_data_names() {
    let p = repo_root().join("fixtures/samples/native_pages/native_dir_bundle.pages");
    let mut doc = PagesDocument::open_path(&p).unwrap();
    let media = doc.media_data_names().unwrap();
    assert!(!media.is_empty());
    let snap = doc.read_body_snapshot().unwrap();
    assert!(!snap.text.is_empty());
}

#[test]
fn write_body_snapshot_rejects_out_of_bounds_utf16_run_fail_closed() {
    let mut doc = PagesDocument::new_blank_korean_a4("Short").unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.char_runs.push(StyleRun {
        utf16_index: 9999,
        style_id: Some(ObjectId(101)),
    });
    let err = doc.write_body_snapshot(&snap).unwrap_err();
    assert!(matches!(err, ModelError::InvalidUtf16RunBounds { .. }));
    let _ = SecurityBudget::strict_default();
}

#[test]
fn paragraph_style_field13_linespace_field17_rule_offset_and_shape_f2_vertical_align() {
    let p_fmt = repo_root().join("fixtures/samples/formatting.pages");
    let mut doc_fmt = PagesDocument::open_path(&p_fmt).unwrap();
    let styles = doc_fmt.paragraph_styles().unwrap();
    let h3 = styles
        .iter()
        .find(|s| s.name == "Heading 3")
        .expect("Heading 3 style");
    assert!(
        h3.line_spacing_multiple
            .is_some_and(|m| (m - 1.2).abs() < 0.01),
        "expected Heading 3 field 13 line spacing 1.2, got {:?}",
        h3.line_spacing_multiple
    );
    assert!(
        (h3.border_offset_pt + 3.0).abs() < 0.01,
        "expected Heading 3 field 17 rule offset -3.0, got {}",
        h3.border_offset_pt
    );

    let p_mag = repo_root().join("fixtures/samples/iwaread_go-magnetar.pages");
    let mut doc_mag = PagesDocument::open_path(&p_mag).unwrap();
    let mag_styles = doc_mag.paragraph_styles().unwrap();
    let child = mag_styles
        .iter()
        .find(|s| s.id == ObjectId(1_733_723))
        .expect("child style 1733723");
    assert!(
        child
            .line_spacing_multiple
            .is_some_and(|m| (m - 1.0).abs() < 0.01),
        "empty child field 13 must override parent 1.2x back to 1.0x, got {:?}",
        child.line_spacing_multiple
    );

    let p_nat =
        repo_root().join("fixtures/samples/native_pages/native_wp_korean_table_image.pages");
    let mut doc_nat = PagesDocument::open_path(&p_nat).unwrap();
    let shapes = doc_nat.floating_shapes().unwrap();
    assert!(
        shapes
            .iter()
            .any(|sh| sh.vertical_align == VerticalTextAlign::Middle),
        "expected Callout Shape to decode field 2 VerticalTextAlign::Middle"
    );
}

#[test]
fn list_style_metrics_decode_indents_and_table_header_styles_on_real_fixtures() {
    let p_fmt = repo_root().join("fixtures/samples/formatting.pages");
    let mut doc_fmt = PagesDocument::open_path(&p_fmt).unwrap();
    let metrics = doc_fmt.list_style_metrics().unwrap();
    assert!(!metrics.is_empty());
    let bullet = metrics
        .values()
        .find(|m| m.kind == ListKind::Bullet && !m.label_indents_pt.is_empty())
        .expect("bullet list style with label indents");
    let (l0, t0) = bullet.indent_for_level(0, 11.0);
    let (l1, t1) = bullet.indent_for_level(1, 11.0);
    let (l9, _t9) = bullet.indent_for_level(9, 11.0);
    assert!(l0 >= 0.0 && t0 >= 6.0);
    assert!(l1 >= l0 && t1 >= 6.0);
    assert!(l9 > l1);

    let fallback = ListStyleMetrics {
        kind: ListKind::Bullet,
        label_indents_pt: Vec::new(),
        text_indents_em: Vec::new(),
    };
    assert_eq!(fallback.indent_for_level(2, 12.0), (28.0, 14.0));

    let p_2013 = repo_root().join("fixtures/samples/apache_tika/testPages2013.pages");
    let mut doc_2013 = PagesDocument::open_path(&p_2013).unwrap();
    let tables = doc_2013.tables().unwrap();
    assert_eq!(tables.len(), 1);
    assert!(tables[0].header_rows >= 1);
    assert!(tables[0].ext.rich_styles.contains_key(&(0, 0)));
    assert!(tables[0].get_cell(0, 0).shaded);
    assert!(
        !tables[0].ext.borders.is_empty(),
        "expected TST.TableStyleArchive non-banded black 1pt grid strokes to populate ext.borders"
    );
    let b00 = tables[0]
        .ext
        .borders
        .get(&(0, 0))
        .expect("cell (0,0) decoded grid border");
    assert!(b00.top.is_some_and(|s| s.width_pt >= 0.9));
    assert_eq!(tables[0].get_cell(0, 0).align, CellAlign::Center);

    let budget = SecurityBudget::strict_default();
    let _ = doc_2013.evaluate_all_charts(&budget).unwrap();
    let tables_after = doc_2013.tables().unwrap();
    assert!(
        !tables_after[0].ext.borders.is_empty(),
        "read-only chart/table evaluation must not clobber formula-free table grid borders"
    );
    assert_eq!(
        tables_after[0].get_cell(0, 0).align,
        CellAlign::Center,
        "read-only chart/table evaluation must preserve header alignment"
    );

    let p_nat =
        repo_root().join("fixtures/samples/native_pages/native_wp_korean_table_image.pages");
    let mut doc_nat = PagesDocument::open_path(&p_nat).unwrap();
    let nat_tables = doc_nat.tables().unwrap();
    assert_eq!(nat_tables.len(), 1);
    assert!(
        nat_tables[0].ext.borders.is_empty(),
        "banded modern table must keep default banded styling"
    );
}

#[test]
fn character_style_variation_inherits_parent_bold_and_color() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let mut doc = PagesDocument::new_blank_korean_a4("Inherited style").unwrap();
    let parent_id = doc.allocate_object_id().unwrap();
    let parent_obj = build_character_style_object(
        parent_id,
        doc.stylesheet_id,
        &CharacterStyleSummary {
            id: parent_id,
            bold: true,
            bold_explicit: Some(true),
            color: Some(RgbaColor::ACCENT_BLUE),
            ..CharacterStyleSummary::default()
        },
    );
    doc.upsert_stylesheet_style(parent_obj).unwrap();

    let child_id = doc.allocate_object_id().unwrap();
    let mut sup = RawMessage::default();
    sup.set_bytes(3, encode_reference(parent_id));
    sup.set_bool(4, true);
    sup.set_bytes(5, encode_reference(doc.stylesheet_id));
    let mut props = RawMessage::default();
    props.set_bool(2, true);
    let mut msg = RawMessage::default();
    msg.set_bytes(1, sup.encode());
    msg.set_varint(10, 1);
    msg.set_bytes(11, props.encode());
    let child_obj = ArchiveObject::new_single(child_id, MSG_CHAR_STYLE, vec![1, 0, 5], msg);
    doc.upsert_stylesheet_style(child_obj).unwrap();

    let styles = doc.character_styles().unwrap();
    let child = styles.get(&child_id).expect("child character style");
    assert!(child.bold, "child variation must inherit bold from parent");
    assert!(child.italic, "child variation must keep own italic");
    assert_eq!(child.color, Some(RgbaColor::ACCENT_BLUE));
}

#[test]
fn known_iwa_message_name_covers_canonical_table_and_style_ids() {
    for (id, expected) in [
        (2004u32, "TSWP.NumberAttachmentArchive"),
        (2031, "TSWP.BookmarkFieldArchive"),
        (2062, "TSWP.ChangeSessionArchive"),
        (2411, "TSWP.DocumentBookmarkStorageArchive"),
        (3016, "TSD.MediaStyleArchive"),
        (5028, "TSCH.ChartSeriesStyleArchive"),
        (6003, "TST.TableStyleArchive"),
        (6008, "TST.TableStylePresetArchive"),
        (6247, "TST.TableStyleNetworkArchive"),
        (10_015, "TP.DrawablesZOrderArchive"),
    ] {
        assert_eq!(
            known_iwa_message_name(id),
            Some(expected),
            "missing canonical IWA name for {id}"
        );
    }
}

#[test]
fn extended_styles_number_attachments_and_table_visual_decode() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};
    let mut doc = PagesDocument::new_blank_korean_a4("Body \u{FFFC} end").unwrap();

    let ps_id = doc.allocate_object_id().unwrap();
    let mut sup = RawMessage::default();
    sup.set_str(1, "ExactPara");
    sup.set_bytes(5, encode_reference(doc.stylesheet_id));
    let mut ls = RawMessage::default();
    ls.set_varint(1, 2);
    ls.set_f32(2, 18.0);
    let mut tab = RawMessage::default();
    tab.set_f32(1, 144.0);
    tab.set_varint(2, 2);
    tab.set_str(3, ".");
    let mut tabs = RawMessage::default();
    tabs.replace_repeated_bytes(1, vec![tab.encode()]);
    let mut pp = RawMessage::default();
    pp.set_bytes(13, ls.encode());
    pp.set_f32(19, 24.0);
    pp.set_bytes(25, tabs.encode());
    let mut pmsg = RawMessage::default();
    pmsg.set_bytes(1, sup.encode());
    pmsg.set_bytes(12, pp.encode());
    let pobj = ArchiveObject::new_single(ps_id, MSG_PARA_STYLE, vec![1, 0, 5], pmsg);
    doc.upsert_stylesheet_style(pobj).unwrap();

    let ext_paras = doc.extended_paragraph_styles().unwrap();
    let ep = ext_paras.get(&ps_id).expect("extended para style");
    assert_eq!(ep.line_spacing, Some(LineSpacingMode::ExactPt(18.0)));
    assert!((ep.right_indent_pt - 24.0).abs() < 1e-4);
    assert_eq!(ep.tabs.len(), 1);
    assert_eq!(ep.tabs[0].alignment, TabStopAlignment::Right);
    assert_eq!(ep.tabs[0].leader, ".");

    let na_id = doc.allocate_object_id().unwrap();
    let mut na_msg = RawMessage::default();
    na_msg.set_varint(2, 0);
    na_msg.set_str(3, "1");
    let na_obj = ArchiveObject::new_single(na_id, MSG_NUMBER_ATTACHMENT, vec![1, 0, 5], na_msg);
    doc.upsert_document_objects(vec![na_obj]).unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.attachment_runs.push(StyleRun {
        utf16_index: 5,
        style_id: Some(na_id),
    });
    doc.write_body_snapshot(&snap).unwrap();

    let num_atts = doc.number_attachments().unwrap();
    assert_eq!(num_atts.len(), 1);
    assert_eq!(num_atts[0].kind, NumberAttachmentKind::PageNumber);
    assert_eq!(num_atts[0].utf16_index, 5);

    let mut tbl = PagesTable {
        attachment_id: ObjectId(9001),
        table_info_id: ObjectId(9002),
        table_model_id: ObjectId(9003),
        tile_id: ObjectId(9004),
        string_table_id: ObjectId(9005),
        anchor_utf16: 0,
        name: "StyledTable".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: true,
        col_widths_pt: vec![120.0, 120.0],
        default_row_height_pt: 22.0,
        cells: std::collections::BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };
    tbl.set_cell(1, 0, TableCell::number(42.0));
    let mut ts = TableTextStyleSpec::default();
    ts.align = Some(CellAlign::Auto);
    ts.explicit_left = true;
    tbl.ext.cell_text_styles.insert((1, 0), ts);
    let vis = tbl.resolved_cell_visual(1, 0);
    assert!(vis.explicit_left);
    assert_eq!(vis.align, CellAlign::Auto);
}

#[test]
fn native_toc_2051_2026_and_drop_cap_10024_decode_and_inherit() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let mut doc = PagesDocument::new_blank_korean_a4("Chapter 1\nBody paragraph").unwrap();

    let h1_id = doc.allocate_object_id().unwrap();
    let mut h1_sup = RawMessage::default();
    h1_sup.set_str(1, "Heading 1");
    h1_sup.set_str(2, "paragraph-style-heading-1");
    h1_sup.set_bytes(5, encode_reference(doc.stylesheet_id));
    let mut h1_pp = RawMessage::default();
    h1_pp.set_varint(27, 0);
    let mut h1_msg = RawMessage::default();
    h1_msg.set_bytes(1, h1_sup.encode());
    h1_msg.set_bytes(12, h1_pp.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        h1_id,
        MSG_PARA_STYLE,
        vec![1, 0, 5],
        h1_msg,
    ))
    .unwrap();

    let es_parent_id = doc.allocate_object_id().unwrap();
    let mut esp_sup = RawMessage::default();
    esp_sup.set_str(1, "TOC Base");
    esp_sup.set_str(2, "toc-entry-base");
    let mut esp_ch = RawMessage::default();
    esp_ch.set_f32(3, 13.0);
    esp_ch.set_str(5, "HelveticaNeue-Bold");
    esp_ch.set_bool(1, true);
    let mut esp_tab = RawMessage::default();
    esp_tab.set_f32(1, 450.0);
    esp_tab.set_varint(2, 2);
    esp_tab.set_str(3, "·");
    let mut esp_tabs = RawMessage::default();
    esp_tabs.replace_repeated_bytes(1, vec![esp_tab.encode()]);
    let mut esp_pp = RawMessage::default();
    esp_pp.set_f32(11, 14.0);
    esp_pp.set_bytes(25, esp_tabs.encode());
    let mut esp_inner = RawMessage::default();
    esp_inner.set_bytes(1, esp_sup.encode());
    esp_inner.set_bytes(11, esp_ch.encode());
    esp_inner.set_bytes(12, esp_pp.encode());
    let mut esp_msg = RawMessage::default();
    esp_msg.set_bytes(1, esp_inner.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        es_parent_id,
        MSG_TOC_ENTRY_STYLE,
        vec![1, 0, 5],
        esp_msg,
    ))
    .unwrap();

    let es_child_id = doc.allocate_object_id().unwrap();
    let mut esc_sup = RawMessage::default();
    esc_sup.set_str(1, "TOC Heading 1");
    esc_sup.set_str(2, "toc-entry-h1");
    esc_sup.set_bytes(3, encode_reference(es_parent_id));
    let mut esc_inner = RawMessage::default();
    esc_inner.set_bytes(1, esc_sup.encode());
    let mut esc_props = RawMessage::default();
    esc_props.set_bool(2, true);
    let mut esc_msg = RawMessage::default();
    esc_msg.set_bytes(1, esc_inner.encode());
    esc_msg.set_bytes(11, esc_props.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        es_child_id,
        MSG_TOC_ENTRY_STYLE,
        vec![1, 0, 5],
        esc_msg,
    ))
    .unwrap();

    let settings_id = doc.allocate_object_id().unwrap();
    let mut entry_m = RawMessage::default();
    entry_m.set_bytes(1, encode_reference(h1_id));
    entry_m.set_bool(2, true);
    entry_m.set_bool(3, true);
    entry_m.set_bytes(4, encode_reference(es_child_id));
    let mut set_m = RawMessage::default();
    set_m.set_str(1, "Contents");
    set_m.set_varint(2, 1);
    set_m.replace_repeated_bytes(3, vec![entry_m.encode()]);
    let set_obj = ArchiveObject::new_single(settings_id, MSG_TOC_SETTINGS, vec![1, 0, 5], set_m);

    let toc_info_id = doc.allocate_object_id().unwrap();
    let mut info_m = RawMessage::default();
    info_m.set_bytes(2, encode_reference(settings_id));
    let info_obj = ArchiveObject::new_single(toc_info_id, 2050, vec![1, 0, 5], info_m);
    doc.upsert_document_objects(vec![set_obj, info_obj])
        .unwrap();

    let native_settings = doc.native_toc_settings().unwrap();
    assert_eq!(native_settings.len(), 1);
    assert_eq!(native_settings[0].display_name, "Contents");
    assert_eq!(native_settings[0].scope, TocScope::CurrentSection);

    let entry_styles = doc.native_toc_entry_styles().unwrap();
    let resolved_es = entry_styles
        .get(&es_child_id)
        .expect("resolved child 2026 entry style");
    assert_eq!(resolved_es.font_size_pt, Some(13.0));
    assert!(resolved_es.bold);
    assert_eq!(resolved_es.indent_pt, Some(14.0));
    assert_eq!(resolved_es.leader, TocLeaderKind::MidDots);

    let tocs = doc.toc_definitions().unwrap();
    assert_eq!(tocs.len(), 1);
    assert_eq!(tocs[0].toc_id, toc_info_id);
    assert_eq!(tocs[0].title, "Contents");
    assert_eq!(tocs[0].level_rules[0].leader, TocLeaderKind::MidDots);
    assert!((tocs[0].level_rules[0].font_size_pt - 13.0).abs() < 1e-4);

    let dc_id = doc.allocate_object_id().unwrap();
    let mut dc_sup = RawMessage::default();
    dc_sup.set_str(1, "Lead DropCap");
    dc_sup.set_str(2, "drop-cap-lead");
    let mut dc_props = RawMessage::default();
    dc_props.set_varint(1, 2);
    dc_props.set_varint(2, 3);
    dc_props.set_varint(3, 1);
    dc_props.set_f32(6, 4.0);
    dc_props.set_f32(7, 1.15);
    dc_props.set_bool(8, true);
    let mut dc_msg = RawMessage::default();
    dc_msg.set_bytes(1, dc_sup.encode());
    dc_msg.set_bytes(11, dc_props.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        dc_id,
        10_024,
        vec![1, 0, 5],
        dc_msg,
    ))
    .unwrap();

    let para_dc_id = doc.allocate_object_id().unwrap();
    let mut pd_sup = RawMessage::default();
    pd_sup.set_str(1, "Body DropCap");
    let mut pd_pp = RawMessage::default();
    pd_pp.set_bytes(43, encode_reference(dc_id));
    let mut pd_msg = RawMessage::default();
    pd_msg.set_bytes(1, pd_sup.encode());
    pd_msg.set_bytes(12, pd_pp.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        para_dc_id,
        MSG_PARA_STYLE,
        vec![1, 0, 5],
        pd_msg,
    ))
    .unwrap();

    let dcs = doc.drop_cap_styles().unwrap();
    let dc = dcs.get(&dc_id).expect("decoded 10024 drop cap");
    assert_eq!(dc.name, "Lead DropCap");
    assert_eq!(dc.number_of_lines, Some(3));
    assert_eq!(dc.number_of_characters, Some(1));
    assert_eq!(dc.outdent, Some(true));

    let ext_paras = doc.extended_paragraph_styles().unwrap();
    assert_eq!(
        ext_paras.get(&para_dc_id).and_then(|e| e.drop_cap_lines),
        Some(3)
    );
}

#[test]
fn native_tsch_5021_chart_and_tsp_color_grayscale_cmyk_decode() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let mut gray_msg = RawMessage::default();
    gray_msg.set_varint(1, 3);
    gray_msg.set_f32(6, 1.0);
    gray_msg.set_f32(11, 0.5);
    let gray = RgbaColor::from_tsp_color_bytes(&gray_msg.encode()).unwrap();
    assert_eq!((gray.r, gray.g, gray.b, gray.a), (128, 128, 128, 255));

    let mut cmyk_msg = RawMessage::default();
    cmyk_msg.set_varint(1, 2);
    cmyk_msg.set_f32(6, 1.0);
    cmyk_msg.set_f32(7, 0.0);
    cmyk_msg.set_f32(8, 1.0);
    cmyk_msg.set_f32(9, 1.0);
    cmyk_msg.set_f32(10, 0.0);
    let cmyk_red = RgbaColor::from_tsp_color_bytes(&cmyk_msg.encode()).unwrap();
    assert_eq!((cmyk_red.r, cmyk_red.g, cmyk_red.b), (255, 0, 0));

    let grid_id = ObjectId(7010);
    let mut row_val_1 = RawMessage::default();
    row_val_1.set_f64(1, 12.5);
    let mut row_val_2 = RawMessage::default();
    row_val_2.set_f64(1, 28.0);
    let mut grid_row_1 = RawMessage::default();
    grid_row_1.replace_repeated_bytes(1, vec![row_val_1.encode()]);
    let mut grid_row_2 = RawMessage::default();
    grid_row_2.replace_repeated_bytes(1, vec![row_val_2.encode()]);
    let mut grid_msg = RawMessage::default();
    grid_msg.replace_repeated_bytes(1, vec![b"Q1".to_vec(), b"Q2".to_vec()]);
    grid_msg.replace_repeated_bytes(2, vec![b"Revenue".to_vec()]);
    grid_msg.replace_repeated_bytes(3, vec![grid_row_1.encode(), grid_row_2.encode()]);
    let grid_obj = ArchiveObject::new_single(grid_id, 5002, vec![1, 0, 5], grid_msg);

    let chart_id = ObjectId(7011);
    let mut model_msg = RawMessage::default();
    model_msg.set_bytes(4, encode_reference(grid_id));
    let mut chart_msg = RawMessage::default();
    chart_msg.set_varint(2, 0);
    chart_msg.set_bytes(3, model_msg.encode());
    let chart_obj =
        ArchiveObject::new_single(chart_id, MSG_CHART_ARCHIVE, vec![1, 0, 5], chart_msg);

    let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
    all_objs.insert(grid_id, &grid_obj);
    all_objs.insert(chart_id, &chart_obj);
    let (charts, overrides) =
        decode_all_charts_with_overrides(&BTreeMap::new(), &all_objs).unwrap();
    assert_eq!(charts.len(), 1);
    assert_eq!(charts[0].chart_id, chart_id);
    assert!(overrides.contains_key(&chart_id));
    assert_eq!(charts[0].spec.categories, vec!["Q1", "Q2"]);
    assert_eq!(charts[0].spec.series.len(), 1);
    assert_eq!(charts[0].spec.series[0].values, vec![12.5, 28.0]);
}

#[test]
fn table_decode_rejects_unbounded_rows_cols_budget() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let info_id = ObjectId(8100);
    let model_id = ObjectId(8101);
    let mut info_msg = RawMessage::default();
    info_msg.set_bytes(2, encode_reference(model_id));
    let info_obj = ArchiveObject::new_single(info_id, MSG_TABLE_INFO, vec![1, 0, 5], info_msg);

    let mut model_msg = RawMessage::default();
    model_msg.set_varint(6, u32::MAX as u64);
    model_msg.set_varint(7, 1);
    let model_obj = ArchiveObject::new_single(model_id, MSG_TABLE_MODEL, vec![1, 0, 5], model_msg);

    let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
    all_objs.insert(info_id, &info_obj);
    all_objs.insert(model_id, &model_obj);

    let err = decode_table_from_info_object(ObjectId(8099), info_id, 0, None, &all_objs)
        .expect_err("unbounded table rows must fail closed with budget error");
    assert!(matches!(err, ModelError::Budget(_)));
}

#[test]
fn native_toc_2051_256_entries_does_not_overflow_u8() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let mut raw_entries = Vec::with_capacity(256);
    for i in 0..256u64 {
        let mut em = RawMessage::default();
        em.set_bytes(1, encode_reference(ObjectId(9000 + i)));
        em.set_bool(2, true);
        em.set_bool(3, true);
        raw_entries.push(em.encode());
    }
    let mut toc_msg = RawMessage::default();
    toc_msg.set_str(1, "Overflow Guard TOC");
    toc_msg.set_varint(2, 0);
    toc_msg.replace_repeated_bytes(3, raw_entries);
    let toc_obj =
        ArchiveObject::new_single(ObjectId(8999), MSG_TOC_SETTINGS, vec![1, 0, 5], toc_msg);

    let settings = decode_toc_settings_2051(&toc_obj)
        .unwrap()
        .expect("decoded 256-entry 2051 TOC settings");
    assert_eq!(settings.entries.len(), 256);

    let def = build_toc_definition_from_native_2051(&settings, &BTreeMap::new(), &[]);
    let levels: Vec<u8> = def.level_rules.iter().map(|r| r.heading_level).collect();
    assert_eq!(levels, vec![1, 2, 3, 4, 5, 6]);
}

#[test]
fn table_style_6003_strokes_visibility_and_sidecar_6246_decode_accurately() {
    use pgx2_table::{BorderLineStyle, BorderStroke};
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let mk_stroke = |w: f32, rgba: u32| {
        encode_tsd_stroke_archive(BorderStroke {
            style: BorderLineStyle::Solid,
            width_pt: w,
            rgba,
        })
    };

    let mut style_props = RawMessage::default();
    style_props.set_varint(33, 1);
    style_props.set_varint(34, 0);
    style_props.set_varint(35, 1);
    style_props.set_varint(36, 1);
    style_props.set_varint(37, 1);
    style_props.set_varint(38, 1);
    style_props.set_varint(39, 1);
    style_props.set_varint(42, 1);
    style_props.set_varint(43, 1);
    style_props.set_varint(44, 1);
    style_props.set_bytes(46, mk_stroke(1.5, 0x1122_33FF));
    style_props.set_bytes(47, mk_stroke(0.5, 0x2233_44FF));
    style_props.set_bytes(48, mk_stroke(0.4, 0x3344_55FF));
    style_props.set_bytes(49, mk_stroke(0.4, 0x3344_55FF));
    style_props.set_bytes(50, mk_stroke(0.6, 0x4455_66FF));
    style_props.set_bytes(51, mk_stroke(1.25, 0x5566_77FF));
    style_props.set_bytes(52, mk_stroke(0.4, 0x6677_88FF));
    style_props.set_bytes(53, mk_stroke(0.4, 0x6677_88FF));
    style_props.set_bytes(54, mk_stroke(1.75, 0x7788_99FF));
    style_props.set_bytes(55, mk_stroke(0.5, 0x8899_AAFF));
    style_props.set_bytes(56, mk_stroke(0.4, 0x99AA_BBFF));
    style_props.set_bytes(57, mk_stroke(0.4, 0x99AA_BBFF));
    style_props.set_bytes(58, mk_stroke(0.75, 0xAABB_CCFF));
    style_props.set_bytes(59, mk_stroke(0.75, 0xBBCC_DDFF));
    style_props.set_bytes(60, mk_stroke(0.5, 0xCCDD_EEFF));
    style_props.set_bytes(61, mk_stroke(0.5, 0xDDEE_FFFF));
    let mut style_msg = RawMessage::default();
    style_msg.set_bytes(11, style_props.encode());
    let style_id = ObjectId(9201);
    let style_obj = ArchiveObject::new_single(style_id, MSG_TABLE_STYLE, vec![1, 0, 5], style_msg);

    let mut run_lo = RawMessage::default();
    run_lo.set_varint(1, 1);
    run_lo.set_varint(2, 2);
    run_lo.set_bytes(3, mk_stroke(1.0, 0x00FF_00FF));
    run_lo.set_varint(4, 1);
    let mut run_hi = RawMessage::default();
    run_hi.set_varint(1, 1);
    run_hi.set_varint(2, 1);
    run_hi.set_bytes(3, mk_stroke(2.25, 0xFF00_00FF));
    run_hi.set_varint(4, 3);
    let mut top_layer_msg = RawMessage::default();
    top_layer_msg.set_varint(1, 2);
    top_layer_msg.replace_repeated_bytes(2, vec![run_lo.encode(), run_hi.encode()]);
    let top_layer_id = ObjectId(9202);
    let top_layer_obj = ArchiveObject::new_single(top_layer_id, 6201, vec![1, 0, 5], top_layer_msg);

    let mut sidecar_msg = RawMessage::default();
    sidecar_msg.set_varint(1, 3);
    sidecar_msg.set_varint(2, 3);
    sidecar_msg.set_varint(3, 4);
    sidecar_msg.replace_repeated_bytes(6, vec![encode_reference(top_layer_id)]);
    let sidecar_id = ObjectId(9203);
    let sidecar_obj = ArchiveObject::new_single(sidecar_id, 6246, vec![1, 0, 5], sidecar_msg);

    let base_tbl = PagesTable {
        attachment_id: ObjectId(9200),
        table_info_id: ObjectId(9205),
        table_model_id: ObjectId(9204),
        tile_id: ObjectId(9206),
        string_table_id: ObjectId(9207),
        anchor_utf16: 0,
        name: "StyledTable".to_string(),
        rows: 4,
        cols: 3,
        header_rows: 1,
        repeat_header_rows: true,
        col_widths_pt: vec![100.0, 100.0, 100.0],
        default_row_height_pt: 22.0,
        cells: BTreeMap::new(),
        ext: TableRichMetadata {
            header_cols: 1,
            footer_rows: 1,
            ..TableRichMetadata::default()
        },
    };
    let mut base_objs = encode_table_archive_objects(&base_tbl);
    for obj in &mut base_objs {
        if obj.id == ObjectId(9204) {
            let mm = obj.primary_message_mut().unwrap();
            mm.set_bytes(3, encode_reference(style_id));
            mm.set_bytes(49, encode_reference(sidecar_id));
        }
    }

    let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
    all_objs.insert(style_id, &style_obj);
    all_objs.insert(top_layer_id, &top_layer_obj);
    all_objs.insert(sidecar_id, &sidecar_obj);
    for obj in &base_objs {
        all_objs.insert(obj.id, obj);
    }

    let tbl = decode_table_from_info_object(ObjectId(9200), ObjectId(9205), 0, None, &all_objs)
        .unwrap()
        .expect("decoded table");

    let hdr_body_sep = tbl.resolved_cell_visual(1, 1);
    assert_eq!(hdr_body_sep.borders.top.unwrap().rgba, 0x1122_33FF);
    assert_eq!(hdr_body_sep.borders.left.unwrap().rgba, 0x5566_77FF);
    assert_eq!(
        hdr_body_sep.borders.bottom.unwrap().style,
        BorderLineStyle::None
    );

    let hdr_row_cell = tbl.resolved_cell_visual(0, 1);
    assert_eq!(hdr_row_cell.borders.left.unwrap().rgba, 0x3344_55FF);

    let sidecar_hi = tbl.resolved_cell_visual(2, 1);
    assert_eq!(sidecar_hi.borders.top.unwrap().rgba, 0xFF00_00FF);
    assert!((sidecar_hi.borders.top.unwrap().width_pt - 2.25).abs() < 1e-4);

    let sidecar_lo = tbl.resolved_cell_visual(2, 2);
    assert_eq!(sidecar_lo.borders.top.unwrap().rgba, 0x00FF_00FF);

    let footer_sep = tbl.resolved_cell_visual(3, 1);
    assert_eq!(footer_sep.borders.top.unwrap().rgba, 0x7788_99FF);
}

#[test]
fn register_media_asset_computes_sha1_and_deduplicates_and_nan_attachment_is_safe() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let mut doc = PagesDocument::new_blank_korean_a4("Hello").unwrap();
    let id1 = doc
        .register_media_asset("dup_a.bin", b"abc".to_vec())
        .unwrap();
    let id2 = doc
        .register_media_asset("dup_b.bin", b"abc".to_vec())
        .unwrap();
    let id3 = doc
        .register_media_asset("other.bin", b"abcd".to_vec())
        .unwrap();
    assert_eq!(
        id1, id2,
        "identical media bytes must deduplicate to same data_id"
    );
    assert_ne!(id1, id3, "distinct media bytes must allocate a new data_id");

    let meta_objs = doc
        .package
        .iwa_components
        .get_mut("Index/Metadata.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    let meta = meta_objs
        .iter()
        .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
        .unwrap();
    let entries = meta.primary_message().unwrap().get_all_bytes(4);
    assert_eq!(
        entries.len(),
        2,
        "PackageMetadata #4 must not duplicate entries"
    );
    let first = RawMessage::decode(entries[0]).unwrap();
    let expected_sha1_abc: [u8; 20] = [
        0xA9, 0x99, 0x3E, 0x36, 0x47, 0x06, 0x81, 0x6A, 0xBA, 0x3E, 0x25, 0x71, 0x78, 0x50, 0xC2,
        0x6C, 0x9C, 0xD0, 0xD8, 0x9D,
    ];
    assert_eq!(first.get_bytes(2), Some(&expected_sha1_abc[..]));

    let att_id = ObjectId(9301);
    let target_id = ObjectId(9302);
    let mut am = RawMessage::default();
    am.set_bytes(1, encode_reference(target_id));
    am.set_f32(3, f32::NAN);
    am.set_varint(4, 0);
    am.set_f32(5, f32::NAN);
    let att_obj = ArchiveObject::new_single(att_id, MSG_DRAWABLE_ATTACHMENT, vec![1, 0, 5], am);
    doc.upsert_document_objects(vec![att_obj]).unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.text = "\u{FFFC}".to_string();
    snap.attachment_runs = vec![StyleRun {
        utf16_index: 0,
        style_id: Some(att_id),
    }];
    doc.write_body_snapshot(&snap).unwrap();

    let offsets = doc.anchored_drawable_para_offsets().unwrap();
    let &(_, v_off) = offsets.get(&target_id).expect("target offset entry");
    assert!(
        v_off.is_finite(),
        "NaN attachment offset must not propagate"
    );
}

#[test]
fn sha1_boundary_vectors_sidecar_dos_cap_empty_stroke_and_drop_cap_override() {
    use pgx2_table::BorderLineStyle;
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};
    use std::time::Instant;

    let mut doc = PagesDocument::new_blank_korean_a4("Security").unwrap();
    let vectors: &[(&str, Vec<u8>, [u8; 20])] = &[
        (
            "empty.bin",
            Vec::new(),
            [
                0xDA, 0x39, 0xA3, 0xEE, 0x5E, 0x6B, 0x4B, 0x0D, 0x32, 0x55, 0xBF, 0xEF, 0x95, 0x60,
                0x18, 0x90, 0xAF, 0xD8, 0x07, 0x09,
            ],
        ),
        (
            "a55.bin",
            vec![b'a'; 55],
            [
                0xC1, 0xC8, 0xBB, 0xDC, 0x22, 0x79, 0x6E, 0x28, 0xC0, 0xE1, 0x51, 0x63, 0xD2, 0x08,
                0x99, 0xB6, 0x56, 0x21, 0xD6, 0x5A,
            ],
        ),
        (
            "a56.bin",
            vec![b'a'; 56],
            [
                0xC2, 0xDB, 0x33, 0x0F, 0x60, 0x83, 0x85, 0x4C, 0x99, 0xD4, 0xB5, 0xBF, 0xB6, 0xE8,
                0xF2, 0x9F, 0x20, 0x1B, 0xE6, 0x99,
            ],
        ),
        (
            "a64.bin",
            vec![b'a'; 64],
            [
                0x00, 0x98, 0xBA, 0x82, 0x4B, 0x5C, 0x16, 0x42, 0x7B, 0xD7, 0xA1, 0x12, 0x2A, 0x5A,
                0x44, 0x2A, 0x25, 0xEC, 0x64, 0x4D,
            ],
        ),
    ];
    for (name, bytes, _) in vectors {
        doc.register_media_asset(name, bytes.clone()).unwrap();
    }
    let meta_objs = doc
        .package
        .iwa_components
        .get_mut("Index/Metadata.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    let meta = meta_objs
        .iter()
        .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
        .unwrap();
    let entries: Vec<RawMessage> = meta
        .primary_message()
        .unwrap()
        .get_all_bytes(4)
        .into_iter()
        .map(|b| RawMessage::decode(b).unwrap())
        .collect();
    assert_eq!(entries.len(), 4);
    for (idx, (_, _, expected)) in vectors.iter().enumerate() {
        assert_eq!(entries[idx].get_bytes(2), Some(&expected[..]));
    }

    let mut empty_pat = RawMessage::default();
    empty_pat.set_varint(1, 2);
    empty_pat.set_f32(4, 4.0);
    let mut empty_stroke = RawMessage::default();
    empty_stroke.set_bytes(
        1,
        RgbaColor {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        }
        .to_tsp_color_bytes(),
    );
    empty_stroke.set_f32(2, 2.0);
    empty_stroke.set_bytes(6, empty_pat.encode());
    let decoded_empty = decode_tsd_stroke_archive(&empty_stroke.encode()).unwrap();
    assert_eq!(decoded_empty.style, BorderLineStyle::None);

    let solid_stroke = {
        let mut sm = RawMessage::default();
        sm.set_bytes(
            1,
            RgbaColor {
                r: 12,
                g: 34,
                b: 56,
                a: 255,
            }
            .to_tsp_color_bytes(),
        );
        sm.set_f32(2, 1.5);
        sm.encode()
    };
    let mut run_msg = RawMessage::default();
    run_msg.set_varint(1, 0);
    run_msg.set_varint(2, 512);
    run_msg.set_bytes(3, solid_stroke.clone());
    run_msg.set_varint(4, 1);
    let run_bytes = run_msg.encode();

    let mut wrap_run = RawMessage::default();
    wrap_run.set_varint(1, 1u64 << 32);
    wrap_run.set_varint(2, 1);
    wrap_run.set_bytes(3, solid_stroke);
    wrap_run.set_varint(4, 99);

    let layer_id = ObjectId(88_001);
    let mut layer_msg = RawMessage::default();
    layer_msg.set_varint(1, 0);
    layer_msg.replace_repeated_bytes(2, vec![run_bytes; 1_024]);
    let layer_obj = ArchiveObject::new_single(layer_id, 6201, vec![1, 0, 5], layer_msg);

    let wrap_layer_id = ObjectId(88_002);
    let mut wrap_layer_msg = RawMessage::default();
    wrap_layer_msg.set_varint(1, 1u64 << 32);
    wrap_layer_msg.replace_repeated_bytes(2, vec![wrap_run.encode()]);
    let wrap_layer_obj =
        ArchiveObject::new_single(wrap_layer_id, 6201, vec![1, 0, 5], wrap_layer_msg);

    let sidecar_id = ObjectId(88_003);
    let mut sidecar_msg = RawMessage::default();
    let mut refs = vec![encode_reference(layer_id); 4_096];
    refs.push(encode_reference(wrap_layer_id));
    sidecar_msg.replace_repeated_bytes(6, refs);
    let sidecar_obj = ArchiveObject::new_single(sidecar_id, 6246, vec![1, 0, 5], sidecar_msg);

    let base_tbl = PagesTable {
        attachment_id: ObjectId(88_000),
        table_info_id: ObjectId(88_005),
        table_model_id: ObjectId(88_004),
        tile_id: ObjectId(88_006),
        string_table_id: ObjectId(88_007),
        anchor_utf16: 0,
        name: "BombTable".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 0,
        repeat_header_rows: false,
        col_widths_pt: vec![100.0, 100.0],
        default_row_height_pt: 20.0,
        cells: BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };
    let mut base_objs = encode_table_archive_objects(&base_tbl);
    for obj in &mut base_objs {
        if obj.id == ObjectId(88_004) {
            obj.primary_message_mut()
                .unwrap()
                .set_bytes(49, encode_reference(sidecar_id));
        }
    }
    let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
    all_objs.insert(layer_id, &layer_obj);
    all_objs.insert(wrap_layer_id, &wrap_layer_obj);
    all_objs.insert(sidecar_id, &sidecar_obj);
    for obj in &base_objs {
        all_objs.insert(obj.id, obj);
    }

    let t0 = Instant::now();
    let decoded_tbl =
        decode_table_from_info_object(ObjectId(88_000), ObjectId(88_005), 0, None, &all_objs)
            .unwrap()
            .expect("decoded sidecar bomb table");
    assert!(
        t0.elapsed().as_secs() < 2,
        "duplicated sidecar stroke layers must stay bounded (elapsed={:?})",
        t0.elapsed()
    );
    let c00 = decoded_tbl.resolved_cell_visual(0, 0);
    assert_eq!(
        c00.borders.top.map(|b| b.rgba),
        Some(0x0C22_38FF),
        "valid row 0 stroke applies while 1<<32 wrapped layer is rejected"
    );

    let mut dc_doc = PagesDocument::new_blank_korean_a4("DropCap").unwrap();
    let parent_id = ObjectId(88_101);
    let child_id = ObjectId(88_102);
    let make_dc = |parent: Option<ObjectId>, shape_enabled: bool| -> RawMessage {
        let mut sup = RawMessage::default();
        if let Some(pid) = parent {
            sup.set_bytes(3, encode_reference(pid));
        }
        let mut inner = RawMessage::default();
        inner.set_varint(2, 3);
        inner.set_bool(7, shape_enabled);
        let mut f12 = RawMessage::default();
        f12.set_bytes(1, inner.encode());
        let mut m = RawMessage::default();
        m.set_bytes(1, sup.encode());
        m.set_bytes(12, f12.encode());
        m
    };
    dc_doc
        .upsert_stylesheet_style(ArchiveObject::new_single(
            parent_id,
            10_024,
            vec![1, 0, 5],
            make_dc(None, true),
        ))
        .unwrap();
    dc_doc
        .upsert_stylesheet_style(ArchiveObject::new_single(
            child_id,
            10_024,
            vec![1, 0, 5],
            make_dc(Some(parent_id), false),
        ))
        .unwrap();
    let dcs = dc_doc.drop_cap_styles().unwrap();
    assert!(dcs.get(&parent_id).unwrap().shape_enabled);
    assert!(
        !dcs.get(&child_id).unwrap().shape_enabled,
        "explicit child shape_enabled=false must not be overridden by parent"
    );
}
