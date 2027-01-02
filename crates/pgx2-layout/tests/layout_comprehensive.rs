#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-layout`: pagination, memoized relayout, keep/widow/orphan,
//! floating wrap bitgrid, column balancing, footnotes/endnotes, TOC fixed-point, and SVG output.

use pgx2_contracts::Q26Pt;
use pgx2_layout::*;
use pgx2_model::{
    ColumnLayoutSpec, DocumentMode, FacingPagesSpec, FootnoteEntry, FootnoteLayoutPolicy,
    PageSetup, PagesDocument, SectionStartKind,
};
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
fn fp_pt_conversions_and_pixel_grid_justify_distribution() {
    let p = FpPt::from_f32(12.5);
    assert!((p.to_f32() - 12.5).abs() < 0.02);
    assert_eq!(FpPt(10 * 64).to_f32(), 10.0);

    let gaps = distribute_justify_glue_q26(100, 4);
    assert_eq!(gaps.len(), 4);
    assert_eq!(gaps.iter().sum::<i32>(), 100);

    let uneven = distribute_justify_glue_q26(10, 3);
    assert_eq!(uneven.iter().sum::<i32>(), 10);
    assert!(distribute_justify_glue_q26(10, 0).is_empty());
}

#[test]
fn paginate_document_cached_reuses_memo_and_fast_relayout_matches_full() {
    let text = (0..30)
        .map(|i| {
            format!(
                "Paragraph {} with repeatable pure-Rust layout content.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
    let cfg = LayoutConfig::default();
    let mut memo = LayoutMemoCache::default();

    let scene1 = paginate_document_cached(&mut doc, &cfg, &mut memo).unwrap();
    let scene2 = paginate_document_cached(&mut doc, &cfg, &mut memo).unwrap();
    assert_eq!(scene1.pages.len(), scene2.pages.len());
    assert_eq!(scene1.page_digests_fnv64, scene2.page_digests_fnv64);
    assert!(!scene1.pages[0].lines.is_empty());

    let svg = render_single_page_svg(&scene1.pages[0], Dpi::Css96);
    assert!(svg.contains("<svg"));
    assert!(svg.contains("</svg>"));
    let ws_svg = render_workspace_canvas_svg(&scene1, Dpi::Css96);
    assert!(ws_svg.contains("<svg"));
}

#[test]
fn page_digests_are_stable_and_change_on_content_edit() {
    let mut d1 = PagesDocument::new_blank_korean_a4("Alpha\nBeta").unwrap();
    let mut d2 = PagesDocument::new_blank_korean_a4("Alpha\nGamma").unwrap();
    let s1 = paginate_document(&mut d1, &LayoutConfig::default()).unwrap();
    let s2 = paginate_document(&mut d2, &LayoutConfig::default()).unwrap();
    let dig1 = compute_page_digests_fnv64(&s1.pages);
    let dig2 = compute_page_digests_fnv64(&s2.pages);
    assert_eq!(dig1[0], compute_single_page_digest_fnv64(&s1.pages[0]));
    assert_ne!(dig1, dig2);
}

#[test]
fn keep_widow_orphan_solver_enforces_lines_together_and_widow_controls() {
    let desc_together = ParagraphMetricDescriptor {
        flags: ParagraphBreakFlags64::pack(
            false,
            true,
            false,
            false,
            true,
            false,
            false,
            false,
            2,
            2,
            0,
            0,
            6,
            6 * 14 * 64,
        ),
        line_count: 6,
        line_height_q26: 14 * 64,
        space_before_q26: 0,
        space_after_q26: 0,
        extra_box_padding_q26: 0,
    };
    let split = solve_paragraph_line_split(&desc_together, 42 * 64, 500 * 64, false, 0);
    assert_eq!(split, ParagraphSplitDecision::AdvanceSlotBeforeParagraph);

    let desc_wo = ParagraphMetricDescriptor {
        flags: ParagraphBreakFlags64::pack(
            false,
            false,
            false,
            false,
            true,
            false,
            false,
            false,
            2,
            2,
            0,
            0,
            5,
            5 * 14 * 64,
        ),
        line_count: 5,
        line_height_q26: 14 * 64,
        space_before_q26: 0,
        space_after_q26: 0,
        extra_box_padding_q26: 0,
    };
    assert_eq!(
        solve_paragraph_line_split(&desc_wo, 16 * 64, 500 * 64, false, 0),
        ParagraphSplitDecision::AdvanceSlotBeforeParagraph
    );
    assert_eq!(
        solve_paragraph_line_split(&desc_wo, 58 * 64, 500 * 64, false, 0),
        ParagraphSplitDecision::SplitAfterLines {
            lines_in_current_slot: 3
        }
    );
    assert_eq!(
        solve_paragraph_line_split(&desc_wo, 80 * 64, 500 * 64, false, 0),
        ParagraphSplitDecision::FitEntireParagraph
    );
}

#[test]
fn break_chain_bitset_and_balanced_column_solver_handle_keep_chains() {
    let descs = vec![
        ParagraphMetricDescriptor {
            flags: ParagraphBreakFlags64::pack(
                true,
                true,
                false,
                false,
                true,
                true,
                false,
                false,
                2,
                2,
                1,
                0,
                2,
                44 * 64,
            ),
            line_count: 2,
            line_height_q26: 20 * 64,
            space_before_q26: 0,
            space_after_q26: 4 * 64,
            extra_box_padding_q26: 0,
        },
        ParagraphMetricDescriptor {
            flags: ParagraphBreakFlags64::pack(
                false,
                false,
                false,
                false,
                true,
                false,
                false,
                false,
                2,
                2,
                0,
                0,
                5,
                74 * 64,
            ),
            line_count: 5,
            line_height_q26: 14 * 64,
            space_before_q26: 0,
            space_after_q26: 4 * 64,
            extra_box_padding_q26: 0,
        },
        ParagraphMetricDescriptor {
            flags: ParagraphBreakFlags64::pack(
                false,
                false,
                false,
                false,
                true,
                false,
                false,
                false,
                2,
                2,
                0,
                0,
                6,
                88 * 64,
            ),
            line_count: 6,
            line_height_q26: 14 * 64,
            space_before_q26: 0,
            space_after_q26: 4 * 64,
            extra_box_padding_q26: 0,
        },
        ParagraphMetricDescriptor {
            flags: ParagraphBreakFlags64::pack(
                false,
                false,
                false,
                false,
                true,
                false,
                false,
                false,
                2,
                2,
                0,
                0,
                4,
                60 * 64,
            ),
            line_count: 4,
            line_height_q26: 14 * 64,
            space_before_q26: 0,
            space_after_q26: 4 * 64,
            extra_box_padding_q26: 0,
        },
    ];
    let chain = BreakChainBitset::from_descriptors(&descs);
    assert_eq!(chain.count_headings(), 1);
    assert_eq!(chain.keep_with_next_run_len(0), 1);
    assert!(chain.mandatory_lookahead_height_q26(&descs, 0, true, 400 * 64) > 0);

    let res = BalancedColumnSolver::solve(&descs, &chain, 2, 400 * 64);
    assert_eq!(res.column_used_heights_q26.len(), 2);
    assert!(res.target_column_height_q26 > 0);
}

#[test]
fn floating_wrap_bitgrid_matches_naive_scan_for_multiple_obstacles() {
    let obstacles = vec![
        WrapObstacle {
            shape_id: ObjectId(1),
            x_left_q26: Q26Pt::from_int_pt(112).0,
            x_right_q26: Q26Pt::from_int_pt(268).0,
            y_top_q26: Q26Pt::from_int_pt(92).0,
            y_bottom_q26: Q26Pt::from_int_pt(188).0,
            full_width_barrier: false,
        },
        WrapObstacle {
            shape_id: ObjectId(2),
            x_left_q26: Q26Pt::from_int_pt(314).0,
            x_right_q26: Q26Pt::from_int_pt(446).0,
            y_top_q26: Q26Pt::from_int_pt(194).0,
            y_bottom_q26: Q26Pt::from_int_pt(266).0,
            full_width_barrier: true,
        },
    ];
    let mut grid = FloatingWrapBitGrid::new();
    for o in &obstacles {
        grid.insert_obstacle(*o);
    }
    assert_eq!(grid.obstacle_count(), 2);
    let col_x = Q26Pt::from_int_pt(56).0;
    let col_w = Q26Pt::from_int_pt(480).0;
    let line_h = Q26Pt::from_int_pt(14).0;
    let min_w = Q26Pt::from_int_pt(36).0;
    for y_pt in [80, 130, 175, 220, 300] {
        let y0 = Q26Pt::from_int_pt(y_pt).0;
        let fast = grid.resolve_band(col_x, col_w, y0, line_h, min_w);
        let slow = naive_resolve_band_scan(&obstacles, col_x, col_w, y0, line_h, min_w);
        assert_eq!(fast, slow, "mismatch at y_pt={}", y_pt);
    }
}

#[test]
fn footnote_endnote_paginator_assigns_marks_and_paginates() {
    let entries = vec![
        (
            FootnoteEntry {
                attachment_id: ObjectId(10),
                storage_id: ObjectId(11),
                anchor_utf16: 4,
                number: 1,
                text: "First footnote".to_string(),
                raw_text: "\u{FFFC} First footnote".to_string(),
            },
            0usize,
            0usize,
        ),
        (
            FootnoteEntry {
                attachment_id: ObjectId(12),
                storage_id: ObjectId(13),
                anchor_utf16: 20,
                number: 2,
                text: "Second footnote".to_string(),
                raw_text: "\u{FFFC} Second footnote".to_string(),
            },
            0usize,
            0usize,
        ),
    ];
    let policy = FootnoteLayoutPolicy::default();
    let marks = FootnoteEndnotePaginator::assign_formatted_marks(&entries, &policy);
    assert_eq!(marks.len(), 2);
    assert_ne!(marks[0], marks[1]);
}

#[test]
fn facing_pages_margins_and_parity_blank_rules_work() {
    let spec = FacingPagesSpec::mirrored(72.0, 48.0, 10.0);
    let setup = PageSetup::default();
    let (p0, l0, r0, _, _) = horizontal_margins_for_page(0, &setup, &spec);
    let (p1, l1, r1, _, _) = horizontal_margins_for_page(1, &setup, &spec);
    assert!(p0.is_recto());
    assert!(p1.is_verso());
    assert!(l0.0 > r0.0);
    assert!(r1.0 > l1.0);
    assert!(section_requires_blank_parity_page(
        1,
        SectionStartKind::OddPage,
        &spec
    ));
    assert!(!section_requires_blank_parity_page(
        0,
        SectionStartKind::OddPage,
        &spec
    ));
}

#[test]
fn page_layout_mode_canvas_pagination_and_korean_wrap_modes() {
    let mut doc = PagesDocument::new_page_layout_a4(2).unwrap();
    assert_eq!(doc.document_mode().unwrap(), DocumentMode::PageLayout);
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    assert!(scene.pages.len() >= 2);

    let mut wp = PagesDocument::new_blank_korean_a4(
        "가나다라마바사아자차카타파하 테스트 문장입니다. Korean keep-all vs char-wrap verification.",
    )
    .unwrap();
    let mut cfg_keep = LayoutConfig::default();
    cfg_keep.wrap_mode = KoreanWrapMode::KeepAllWordBoundary;
    let mut cfg_char = LayoutConfig::default();
    cfg_char.wrap_mode = KoreanWrapMode::CjkCharacterBoundary;
    let s_keep = paginate_document(&mut wp, &cfg_keep).unwrap();
    let s_char = paginate_document(&mut wp, &cfg_char).unwrap();
    assert_eq!(s_keep.pages.len(), 1);
    assert_eq!(s_char.pages.len(), 1);
}

#[test]
fn real_fixtures_kitchen_sink_and_synthetic_footnote_footer_paginate_without_overlap() {
    let cfg = LayoutConfig::with_system_fonts();
    let p_ks = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let mut ks = PagesDocument::open_path(&p_ks).unwrap();
    let scene_ks = paginate_document(&mut ks, &cfg).unwrap();
    assert!(!scene_ks.pages.is_empty());
    assert!(scene_ks.pages[0]
        .lines
        .iter()
        .any(|l| l.text.contains("Heading 2")));

    let mut doc = PagesDocument::new_blank_korean_a4("Main text with footnote\u{FFFC}").unwrap();
    doc.set_header_footer("TOP HEADER BANNER", "BOTTOM FOOTER BANNER")
        .unwrap();
    let fn_att = doc.allocate_object_id().unwrap();
    let fn_st = doc.allocate_object_id().unwrap();
    let (fa, fs) = pgx2_model::build_footnote_objects(
        fn_att,
        fn_st,
        doc.stylesheet_id,
        "Footnote body must sit cleanly above the footer",
    );
    doc.upsert_document_objects(vec![fa, fs]).unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.footnote_runs.push(pgx2_model::StyleRun {
        utf16_index: 23,
        style_id: Some(fn_att),
    });
    doc.write_body_snapshot(&snap).unwrap();

    let scene_hf = paginate_document(&mut doc, &cfg).unwrap();
    assert_eq!(scene_hf.pages.len(), 1);
    assert_eq!(scene_hf.pages[0].footer_resolved, "BOTTOM FOOTER BANNER");
    let fn_line = scene_hf.pages[0]
        .lines
        .iter()
        .find(|l| l.text.contains("Footnote body"))
        .expect("footnote line");
    assert!(
        fn_line.y.to_f32() + fn_line.height.to_f32() <= scene_hf.pages[0].footer_y.to_f32(),
        "footnote bottom {} must sit above footer y {}",
        fn_line.y.to_f32() + fn_line.height.to_f32(),
        scene_hf.pages[0].footer_y.to_f32()
    );

    let _ = ColumnLayoutSpec::equal(2, 14.0);
}

#[test]
fn opentype_metrics_rejects_missing_path_and_invalid_bytes_with_structured_error() {
    let e1 =
        OpenTypeMetrics::load_path(std::path::Path::new("/nonexistent/font.ttf"), "").unwrap_err();
    assert!(matches!(e1, OpenTypeMetricsError::Io(_)));
    let e2 = OpenTypeMetrics::from_bytes(b"invalid", "").unwrap_err();
    assert!(matches!(e2, OpenTypeMetricsError::Font(_)));
}

#[test]
fn layout_config_hides_comments_by_default_and_shapes_inline_monospace_runs() {
    let cfg = LayoutConfig::default();
    assert!(!cfg.show_comments);

    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf();
    let mag_path = root.join("fixtures/samples/iwaread_go-magnetar.pages");
    let mut doc = PagesDocument::open_path(&mag_path).unwrap();
    let scene = paginate_document(&mut doc, &cfg).unwrap();
    assert!(!scene.pages.is_empty());
    assert!(
        scene.pages[0].lines.iter().any(|l| !l.segments.is_empty()),
        "expected inline segmented runs on iwaread_go-magnetar"
    );
}

#[test]
fn formatting_and_emoji_fixtures_preserve_nbsp_list_indents_and_emoji_line_height() {
    let cfg = LayoutConfig::with_system_fonts();
    let root = repo_root();

    let mut fmt_doc =
        PagesDocument::open_path(&root.join("fixtures/samples/formatting.pages")).unwrap();
    let fmt_scene = paginate_document(&mut fmt_doc, &cfg).unwrap();
    assert_eq!(fmt_scene.pages.len(), 2);
    assert!(fmt_scene
        .pages
        .iter()
        .flat_map(|p| p.lines.iter())
        .any(|l| l.text.contains("Headline")));
    assert!(fmt_scene.pages[0]
        .lines
        .iter()
        .any(|l| l.list_marker.as_deref() == Some("•")));
    assert!(fmt_scene.pages[0]
        .lines
        .iter()
        .any(|l| l.list_marker.as_deref() == Some("1.")));

    let isolated_reg = pgx2_font::FontRegistry::new();
    assert!(!isolated_reg.allows_system_emoji());
    assert!(pgx2_font::FontRegistry::shared_system_defaults().allows_system_emoji());

    let mut emoji_doc =
        PagesDocument::open_path(&root.join("fixtures/samples/emoji.pages")).unwrap();
    let emoji_scene = paginate_document(&mut emoji_doc, &cfg).unwrap();
    assert_eq!(emoji_scene.pages.len(), 1);
    assert!(emoji_scene.pages[0]
        .lines
        .iter()
        .any(|l| l.height.to_f32() >= 18.0));

    let mut nbsp_doc =
        PagesDocument::new_blank_korean_a4("Alpha\u{00A0}Beta\u{00A0}Gamma").unwrap();
    let nbsp_scene = paginate_document(&mut nbsp_doc, &cfg).unwrap();
    assert_eq!(nbsp_scene.pages.len(), 1);
    assert!(nbsp_scene.pages[0]
        .lines
        .iter()
        .any(|l| l.text.contains('\u{00A0}')));
}

#[test]
fn tracked_changes_tint_insertions_only_and_cjk_breaks_preserve_latin_words() {
    let cfg = LayoutConfig::with_system_fonts();
    let root = repo_root();

    let mut fmt_doc =
        PagesDocument::open_path(&root.join("fixtures/samples/formatting.pages")).unwrap();
    let fmt_scene = paginate_document(&mut fmt_doc, &cfg).unwrap();
    let h2_line = fmt_scene.pages[0]
        .lines
        .iter()
        .find(|l| l.text == "Heading 2" && l.tracked_change_bar_hex.is_some())
        .expect("Heading 2 tracked-change line");
    assert!(
        h2_line
            .segments
            .iter()
            .any(|s| s.text == "Heading" && s.color_hex == "#000000" && !s.strikethrough),
        "unchanged prefix on Heading 2 must remain black without strikethrough: {:?}",
        h2_line.segments
    );
    assert!(
        h2_line
            .segments
            .iter()
            .any(|s| s.text.contains('2') && s.color_hex != "#000000" && s.strikethrough),
        "deleted '2' tracked change on Heading 2 must carry author color and strikethrough: {:?}",
        h2_line.segments
    );

    let mut pl_doc = PagesDocument::open_path(
        &root.join("fixtures/samples/native_pages/native_page_layout.pages"),
    )
    .unwrap();
    let mut cjk_cfg = cfg.clone();
    cjk_cfg.wrap_mode = KoreanWrapMode::CjkCharacterBoundary;
    let pl_scene = paginate_document(&mut pl_doc, &cjk_cfg).unwrap();
    let col_a_lines: Vec<String> = pl_scene.pages[0]
        .primitives
        .iter()
        .filter_map(|p| match p {
            PagePrimitive::FloatingShapeBox { lines, .. }
                if lines.iter().any(|l| l.text.contains("Column A")) =>
            {
                Some(lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>())
            }
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        col_a_lines.iter().any(|t| t.contains("한글 텍")),
        "UAX #14 CJK line break should split Hangul syllable while keeping Latin intact: {:?}",
        col_a_lines
    );
    assert!(
        col_a_lines.iter().any(|t| t.contains("floating"))
            && col_a_lines.iter().any(|t| t.contains("metrics.")),
        "Latin words must remain intact under CjkCharacterBoundary: {:?}",
        col_a_lines
    );
}

#[test]
fn table_visual_sidecar_and_inline_number_attachment_resolve_dynamically() {
    let cfg = LayoutConfig::default();
    let mut doc = PagesDocument::new_blank_korean_a4("Page \u{FFFC} of \u{FFFC}").unwrap();
    let na1 = doc.allocate_object_id().unwrap();
    let na2 = doc.allocate_object_id().unwrap();
    let mut m1 = pgx2_wire::RawMessage::default();
    m1.set_varint(2, 0);
    let mut m2 = pgx2_wire::RawMessage::default();
    m2.set_varint(2, 1);
    doc.upsert_document_objects(vec![
        pgx2_wire::ArchiveObject::new_single(
            na1,
            pgx2_model::MSG_NUMBER_ATTACHMENT,
            vec![1, 0, 5],
            m1,
        ),
        pgx2_wire::ArchiveObject::new_single(
            na2,
            pgx2_model::MSG_NUMBER_ATTACHMENT,
            vec![1, 0, 5],
            m2,
        ),
    ])
    .unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.attachment_runs.push(pgx2_model::StyleRun {
        utf16_index: 5,
        style_id: Some(na1),
    });
    snap.attachment_runs.push(pgx2_model::StyleRun {
        utf16_index: 10,
        style_id: Some(na2),
    });
    doc.write_body_snapshot(&snap).unwrap();

    let scene = paginate_document(&mut doc, &cfg).unwrap();
    assert_eq!(scene.pages[0].lines[0].text, "Page 1 of 1");

    let mut tbl_doc = PagesDocument::new_blank_korean_a4("Table:\n\u{FFFC}").unwrap();
    let att_id = tbl_doc.allocate_object_id().unwrap();
    let info_id = tbl_doc.allocate_object_id().unwrap();
    let model_id = tbl_doc.allocate_object_id().unwrap();
    let tile_id = tbl_doc.allocate_object_id().unwrap();
    let str_id = tbl_doc.allocate_object_id().unwrap();
    let mut tbl = pgx2_model::PagesTable::new(
        att_id,
        info_id,
        model_id,
        tile_id,
        str_id,
        7,
        "VisualSidecarTable",
        2,
        2,
    );
    tbl.set_cell(
        0,
        0,
        pgx2_model::TableCell::header("H1", pgx2_model::CellAlign::Auto),
    );
    tbl.set_cell(
        0,
        1,
        pgx2_model::TableCell::header("H2", pgx2_model::CellAlign::Auto),
    );
    tbl.set_cell(1, 0, pgx2_model::TableCell::number(42.0));
    tbl.set_cell(1, 1, pgx2_model::TableCell::text("val"));
    let mut ts = pgx2_model::TableTextStyleSpec::default();
    ts.align = Some(pgx2_model::CellAlign::Auto);
    ts.explicit_left = true;
    tbl.ext.cell_text_styles.insert((1, 0), ts);
    let tbl_objs = pgx2_model::encode_table_archive_objects(&tbl);
    tbl_doc.upsert_document_objects(tbl_objs).unwrap();
    let mut tbl_snap = tbl_doc.read_body_snapshot().unwrap();
    tbl_snap.attachment_runs.push(pgx2_model::StyleRun {
        utf16_index: 7,
        style_id: Some(att_id),
    });
    tbl_doc.write_body_snapshot(&tbl_snap).unwrap();

    let tbl_scene = paginate_document(&mut tbl_doc, &LayoutConfig::with_system_fonts()).unwrap();
    let prim_idx = tbl_scene.pages[0]
        .primitives
        .iter()
        .position(|p| matches!(p, PagePrimitive::TableSlice { .. }))
        .expect("TableSlice primitive");
    let vis = tbl_scene.pages[0]
        .table_cell_visual(prim_idx, 1, 0)
        .expect("TableCellVisualStyle sidecar");
    assert!(vis.explicit_left);
    assert_eq!(vis.align, pgx2_model::CellAlign::Auto);
}

#[test]
fn drop_cap_style_scales_initial_glyph_and_indents_wrapped_lines() {
    let body = "Typography governs readability across every multi-line paragraph so that a three-line drop cap indents only the first three lines while the fourth and subsequent lines return cleanly to the left margin of the page column without clipping.";
    let mut doc = PagesDocument::new_blank_korean_a4(body).unwrap();

    let dc_id = doc.allocate_object_id().unwrap();
    let mut dc_props = pgx2_wire::RawMessage::default();
    dc_props.set_varint(1, 1);
    dc_props.set_varint(2, 3);
    dc_props.set_varint(3, 1);
    dc_props.set_f32(6, 5.0);
    dc_props.set_f32(7, 1.0);
    let mut dc_msg = pgx2_wire::RawMessage::default();
    dc_msg.set_bytes(11, dc_props.encode());
    let dc_obj = pgx2_wire::ArchiveObject::new_single(dc_id, 10_024, vec![1, 0, 5], dc_msg);

    let ps_id = doc.allocate_object_id().unwrap();
    let mut ps_props = pgx2_wire::RawMessage::default();
    ps_props.set_bytes(43, pgx2_wire::encode_reference(dc_id));
    let mut ps_msg = pgx2_wire::RawMessage::default();
    ps_msg.set_bytes(12, ps_props.encode());
    let ps_obj = pgx2_wire::ArchiveObject::new_single(
        ps_id,
        pgx2_model::MSG_PARA_STYLE,
        vec![1, 0, 5],
        ps_msg,
    );
    doc.upsert_document_objects(vec![dc_obj, ps_obj]).unwrap();

    let mut snap = doc.read_body_snapshot().unwrap();
    snap.para_runs = vec![pgx2_model::StyleRun {
        utf16_index: 0,
        style_id: Some(ps_id),
    }];
    doc.write_body_snapshot(&snap).unwrap();

    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let lines = &scene.pages[0].lines;
    assert!(
        lines.len() >= 5,
        "expected drop-cap + >=4 wrapped lines, got {}",
        lines.len()
    );

    let dc_line = &lines[0];
    let body_line1 = &lines[1];
    let body_line2 = &lines[2];
    let body_line3 = &lines[3];
    let body_line4 = &lines[4];
    assert_eq!(dc_line.text, "T");
    assert!(
        dc_line.font_size.to_f32() > body_line1.font_size.to_f32() * 2.5,
        "drop cap font size must span 3 lines: dc={} body={}",
        dc_line.font_size.to_f32(),
        body_line1.font_size.to_f32()
    );
    assert_eq!(
        dc_line.baseline_y, body_line3.baseline_y,
        "3-line drop cap baseline must align with line 3 baseline"
    );
    assert!(body_line1.x.0 > dc_line.x.0 + dc_line.width.0);
    assert_eq!(body_line1.x, body_line2.x);
    assert_eq!(body_line2.x, body_line3.x);
    assert_eq!(
        body_line4.x, dc_line.x,
        "line 4 must return to the left margin beneath the 3-line drop cap"
    );
}

#[test]
fn inline_equation_expands_line_box_and_aligns_baseline() {
    let mut doc = PagesDocument::new_blank_korean_a4("Formula \u{FFFC} inline text.").unwrap();
    let att_id = doc.allocate_object_id().unwrap();
    let eq_id = doc.allocate_object_id().unwrap();
    let eq = pgx2_model::PagesEquation::from_latex(
        eq_id,
        pgx2_model::ShapeAnchor::TextAnchored {
            attachment_id: att_id,
            anchor_utf16: 8,
        },
        r"\frac{a^2 + b^2}{\sqrt{c + d}}",
        false,
        14.0,
        0x0000_00FF,
        &pgx2_contracts::SecurityBudget::strict_default(),
    )
    .unwrap();
    doc.upsert_equation(&eq).unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.attachment_runs.push(pgx2_model::StyleRun {
        utf16_index: 8,
        style_id: Some(att_id),
    });
    doc.write_body_snapshot(&snap).unwrap();

    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let line = &scene.pages[0].lines[0];
    let eq_prim = scene.pages[0]
        .primitives
        .iter()
        .find_map(|p| match p {
            PagePrimitive::EquationBox {
                y,
                ascent,
                descent,
                svg_group_pt,
                ..
            } => Some((*y, *ascent, *descent, svg_group_pt.as_str())),
            _ => None,
        })
        .expect("EquationBox primitive");
    assert_eq!(
        eq_prim.0 .0 + eq_prim.1 .0,
        line.baseline_y.0,
        "inline equation baseline must equal enclosing line baseline"
    );
    assert!(
        line.height.0 >= eq_prim.1 .0 + eq_prim.2 .0,
        "enclosing line height must accommodate inline fraction ascent+descent"
    );
    assert!(eq_prim.3.contains("pgx2-eq-path"));
}

#[test]
fn uax14_hyphen_break_and_forced_line_break_justification_and_footnote_0x0e() {
    let cfg = LayoutConfig::default();
    assert_eq!(cfg.wrap_mode, KoreanWrapMode::CjkCharacterBoundary);

    let mut narrow_setup = pgx2_model::PageSetup::default();
    narrow_setup.page_width_pt = 235.0;
    narrow_setup.left_margin_pt = 36.0;
    narrow_setup.right_margin_pt = 36.0;
    let mut doc = PagesDocument::new_with_setup(
        "Narrow column with source-rectangle wrapping and -5 intact.",
        narrow_setup,
    )
    .unwrap();
    let scene = paginate_document(&mut doc, &cfg).unwrap();
    let joined: Vec<&str> = scene.pages[0]
        .lines
        .iter()
        .map(|l| l.text.as_str())
        .collect();
    assert!(
        joined.iter().any(|l| l.ends_with("source-")),
        "expected UAX #14 hyphen break after 'source-', got lines: {:?}",
        joined
    );
    assert!(
        joined.iter().any(|l| l.contains("-5")),
        "negative number '-5' must remain unbroken: {:?}",
        joined
    );

    let mut jsetup = pgx2_model::PageSetup::default();
    jsetup.page_width_pt = 240.0;
    jsetup.left_margin_pt = 36.0;
    jsetup.right_margin_pt = 36.0;
    let mut jdoc = PagesDocument::new_with_setup(
        "First forced line\u{2028}Second wrapped line with enough words to overflow naturally into a third line for justification checking.",
        jsetup,
    )
    .unwrap();
    let ps_id = jdoc.allocate_object_id().unwrap();
    let mut sup = pgx2_wire::RawMessage::default();
    sup.set_str(1, "JustifiedBody");
    let mut pp = pgx2_wire::RawMessage::default();
    pp.set_varint(1, 3);
    let mut pmsg = pgx2_wire::RawMessage::default();
    pmsg.set_bytes(1, sup.encode());
    pmsg.set_bytes(12, pp.encode());
    jdoc.upsert_stylesheet_style(pgx2_wire::ArchiveObject::new_single(
        ps_id,
        pgx2_model::MSG_PARA_STYLE,
        vec![1, 0, 5],
        pmsg,
    ))
    .unwrap();
    let mut jsnap = jdoc.read_body_snapshot().unwrap();
    jsnap.para_runs = vec![pgx2_model::StyleRun {
        utf16_index: 0,
        style_id: Some(ps_id),
    }];
    jdoc.write_body_snapshot(&jsnap).unwrap();
    let jscene = paginate_document(&mut jdoc, &cfg).unwrap();
    assert!(jscene.pages[0].lines.len() >= 3);
    assert_eq!(
        jscene.pages[0].lines[0].alignment,
        pgx2_model::TextAlignment::Left,
        "line ended by forced break U+2028 must not be justified"
    );
    assert_eq!(
        jscene.pages[0].lines[1].alignment,
        pgx2_model::TextAlignment::Justified,
        "soft-wrapped line in justified paragraph must stay justified"
    );

    let mut fdoc =
        PagesDocument::new_blank_korean_a4("Inline footnote\u{000E} stays in one paragraph.")
            .unwrap();
    let fn_id = fdoc.allocate_object_id().unwrap();
    let fn_att_id = fdoc.allocate_object_id().unwrap();
    let mut fn_att = pgx2_wire::RawMessage::default();
    fn_att.set_bytes(1, pgx2_wire::encode_reference(fn_id));
    let mut fn_storage = pgx2_wire::RawMessage::default();
    fn_storage.set_str(3, "Footnote body text");
    fdoc.upsert_document_objects(vec![
        pgx2_wire::ArchiveObject::new_single(
            fn_att_id,
            pgx2_model::MSG_FOOTNOTE_ATTACHMENT,
            vec![1, 0, 5],
            fn_att,
        ),
        pgx2_wire::ArchiveObject::new_single(
            fn_id,
            pgx2_model::MSG_STORAGE,
            vec![1, 0, 5],
            fn_storage,
        ),
    ])
    .unwrap();
    let mut fsnap = fdoc.read_body_snapshot().unwrap();
    fsnap.attachment_runs.push(pgx2_model::StyleRun {
        utf16_index: 15,
        style_id: Some(fn_att_id),
    });
    fdoc.write_body_snapshot(&fsnap).unwrap();
    let fscene = paginate_document(&mut fdoc, &cfg).unwrap();
    assert_eq!(
        fscene.pages[0].lines.len(),
        1,
        "U+000E inline footnote must not split the paragraph"
    );
}

#[test]
fn drop_cap_shape_enabled_emits_box_and_cap_ratio_handles_descender_and_cjk() {
    let mut doc = PagesDocument::new_blank_korean_a4(
        "Quality drop cap typography verifies baseline alignment and shape fill across wrapped lines without clipping or overlap.",
    )
    .unwrap();
    let dc_id = doc.allocate_object_id().unwrap();
    let mut dc_f11 = pgx2_wire::RawMessage::default();
    dc_f11.set_bool(1, true);
    let mut dc_inner = pgx2_wire::RawMessage::default();
    dc_inner.set_varint(1, 1);
    dc_inner.set_varint(2, 3);
    dc_inner.set_bool(7, true);
    dc_inner.set_varint(10, 1);
    dc_inner.set_f64(12, 4.5);
    let mut fill_col = pgx2_wire::RawMessage::default();
    fill_col.set_varint(1, 1);
    fill_col.set_f32(3, 0.9);
    fill_col.set_f32(4, 0.9);
    fill_col.set_f32(5, 0.95);
    fill_col.set_f32(6, 1.0);
    let mut shape_fill = pgx2_wire::RawMessage::default();
    shape_fill.set_bytes(1, fill_col.encode());
    let mut dc_f12 = pgx2_wire::RawMessage::default();
    dc_f12.set_bytes(1, dc_inner.encode());
    dc_f12.set_bytes(5, shape_fill.encode());
    let mut dc_msg = pgx2_wire::RawMessage::default();
    dc_msg.set_bytes(11, dc_f11.encode());
    dc_msg.set_bytes(12, dc_f12.encode());
    doc.upsert_stylesheet_style(pgx2_wire::ArchiveObject::new_single(
        dc_id,
        10_024,
        vec![1, 0, 5],
        dc_msg,
    ))
    .unwrap();

    let ps_id = doc.allocate_object_id().unwrap();
    let mut pp = pgx2_wire::RawMessage::default();
    pp.set_bytes(43, pgx2_wire::encode_reference(dc_id));
    let mut pmsg = pgx2_wire::RawMessage::default();
    pmsg.set_bytes(12, pp.encode());
    doc.upsert_stylesheet_style(pgx2_wire::ArchiveObject::new_single(
        ps_id,
        pgx2_model::MSG_PARA_STYLE,
        vec![1, 0, 5],
        pmsg,
    ))
    .unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.para_runs = vec![pgx2_model::StyleRun {
        utf16_index: 0,
        style_id: Some(ps_id),
    }];
    doc.write_body_snapshot(&snap).unwrap();

    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let has_dc_box = scene.pages[0].primitives.iter().any(|p| {
        matches!(
            p,
            PagePrimitive::FloatingShapeBox {
                fill_hex: Some(_),
                lines,
                ..
            } if lines.first().is_some_and(|l| l.text == "Q" && l.bold)
        )
    });
    assert!(
        has_dc_box,
        "shape_enabled=true drop cap with f12.f5 fill must emit FloatingShapeBox"
    );
}

#[test]
fn display_equation_space_after_collapses_and_inline_eq_pads_precisely() {
    let mut doc = PagesDocument::new_blank_korean_a4("Intro\n\u{FFFC}\nClosing").unwrap();
    let eq_id = doc.allocate_object_id().unwrap();
    let eq_att_id = doc.allocate_object_id().unwrap();
    let mut eq_m = pgx2_wire::RawMessage::default();
    eq_m.set_str(1, "x = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}");
    eq_m.set_bool(3, true);
    eq_m.set_f64(4, 12.0);
    eq_m.set_f64(6, 120.0);
    eq_m.set_f64(7, 16.0);
    eq_m.set_f64(8, 12.0);
    let mut att_m = pgx2_wire::RawMessage::default();
    att_m.set_bytes(1, pgx2_wire::encode_reference(eq_id));
    doc.upsert_document_objects(vec![
        pgx2_wire::ArchiveObject::new_single(
            eq_id,
            pgx2_model::MSG_EQUATION_ARCHIVE,
            vec![1, 0, 5],
            eq_m,
        ),
        pgx2_wire::ArchiveObject::new_single(
            eq_att_id,
            pgx2_model::MSG_DRAWABLE_ATTACHMENT,
            vec![1, 0, 5],
            att_m,
        ),
    ])
    .unwrap();

    let ps_eq_id = doc.allocate_object_id().unwrap();
    let mut pp_eq = pgx2_wire::RawMessage::default();
    pp_eq.set_f32(20, 10.0);
    let mut pmsg_eq = pgx2_wire::RawMessage::default();
    pmsg_eq.set_bytes(12, pp_eq.encode());
    doc.upsert_stylesheet_style(pgx2_wire::ArchiveObject::new_single(
        ps_eq_id,
        pgx2_model::MSG_PARA_STYLE,
        vec![1, 0, 5],
        pmsg_eq,
    ))
    .unwrap();

    let mut snap = doc.read_body_snapshot().unwrap();
    snap.attachment_runs.push(pgx2_model::StyleRun {
        utf16_index: 6,
        style_id: Some(eq_att_id),
    });
    snap.para_runs = vec![
        pgx2_model::StyleRun {
            utf16_index: 0,
            style_id: None,
        },
        pgx2_model::StyleRun {
            utf16_index: 6,
            style_id: Some(ps_eq_id),
        },
        pgx2_model::StyleRun {
            utf16_index: 8,
            style_id: None,
        },
    ];
    doc.write_body_snapshot(&snap).unwrap();

    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let eq_box = scene.pages[0]
        .primitives
        .iter()
        .find_map(|p| match p {
            PagePrimitive::EquationBox {
                y, ascent, descent, ..
            } => Some((y.0, ascent.0 + descent.0)),
            _ => None,
        })
        .expect("display equation primitive");
    let closing_line = scene.pages[0]
        .lines
        .iter()
        .find(|l| l.text.contains("Closing"))
        .expect("closing paragraph line");
    let gap_pt = (closing_line.y.0 - (eq_box.0 + eq_box.1)) as f32 / (FpPt::SCALE as f32);
    assert!(
        gap_pt >= 15.0,
        "display equation space_after_pt must advance following paragraph (gap={gap_pt:.2}pt)"
    );
}

#[test]
fn substitute_kerning_wrap_and_dynamic_wrap_preserve_resolved_face_id() {
    let budget = pgx2_contracts::SecurityBudget::strict_default();
    let mut reg = pgx2_font::FontRegistry::new();
    let loaded = reg.load_font_dir(&repo_root().join("assets").join("fonts"), &budget);
    assert_eq!(loaded, 16);

    let fixture = repo_root()
        .join("fixtures")
        .join("samples")
        .join("native_pages")
        .join("native_advanced_image_mask_rotate.pages");
    let mut doc = PagesDocument::open_path(&fixture).expect("open image mask fixture");
    let mut cfg = LayoutConfig::default();
    cfg.font_registry = Some(reg);
    let scene = paginate_document(&mut doc, &cfg).expect("paginate with bundled fonts");
    assert!(!scene.pages.is_empty());

    let mut shaped_count = 0usize;
    for line in &scene.pages[0].lines {
        if let Some(ref shaped) = line.shaped {
            if !shaped.glyphs.is_empty() {
                shaped_count += 1;
                let expected = cfg
                    .resolve_face_for_style(&line.font_family, line.bold, line.italic, false)
                    .map(|(fid, _)| fid);
                for g in &shaped.glyphs {
                    assert!(
                        g.face_id < 16,
                        "glyph face_id {} out of bundled registry bounds",
                        g.face_id
                    );
                }
                if let Some(exp_fid) = expected {
                    assert!(
                        shaped.glyphs.iter().any(|g| g.face_id == exp_fid),
                        "expected resolved face_id {} for family '{}' bold={} on line '{}'",
                        exp_fid,
                        line.font_family,
                        line.bold,
                        line.text
                    );
                }
            }
        }
    }
    assert!(shaped_count >= 3, "expected shaped dynamic-wrap lines");
}

#[test]
fn tracked_deletion_span_emits_strikethrough_and_author_color_segment() {
    let fixture = repo_root()
        .join("fixtures")
        .join("samples")
        .join("kitchen-sink.pages");
    let mut doc = PagesDocument::open_path(&fixture).expect("open kitchen-sink fixture");
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).expect("paginate");
    let deleted_seg = scene.pages[0]
        .lines
        .iter()
        .flat_map(|l| l.segments.iter())
        .find(|s| s.strikethrough && s.text.contains('2'));
    assert!(
        deleted_seg.is_some(),
        "expected tracked deletion '2' segment with strikethrough"
    );
    let seg = deleted_seg.unwrap();
    assert_ne!(
        seg.color_hex, "#000000",
        "tracked deletion must use tracked change author color"
    );
}

#[test]
fn academic_paper_centers_figure_and_keeps_references_in_first_column() {
    let fixture = repo_root()
        .join("fixtures")
        .join("samples")
        .join("native_pages")
        .join("native_academic_paper_showcase.pages");
    let mut doc = PagesDocument::open_path(&fixture).expect("open academic paper fixture");
    let scene =
        paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).expect("paginate academic");
    assert_eq!(scene.pages.len(), 1, "academic showcase must fit on 1 page");
    let p0 = &scene.pages[0];
    let v_ref = p0
        .lines
        .iter()
        .find(|l| l.text.contains("V. References"))
        .expect("V. References heading");
    assert!(
        v_ref.x.to_f32() < 150.0,
        "V. References must stay in column 1, got x={:.1}pt",
        v_ref.x.to_f32()
    );
    let fig_img = p0
        .primitives
        .iter()
        .find_map(|pr| match pr {
            PagePrimitive::ImageBox { x, width, .. } => Some((x.to_f32(), width.to_f32())),
            _ => None,
        })
        .expect("Figure 1 ImageBox");
    assert!(
        fig_img.0 > p0.left_margin.to_f32() + 8.0 && fig_img.1 > 100.0,
        "centered Figure 1 must be inset from column left edge: {:?}",
        fig_img
    );
}

#[test]
fn resume_cv_emits_small_caps_tracked_headings_and_masked_avatar_table() {
    let fixture = repo_root()
        .join("fixtures")
        .join("samples")
        .join("native_pages")
        .join("native_resume_cv_layout.pages");
    let mut doc = PagesDocument::open_path(&fixture).expect("open resume fixture");
    let scene =
        paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).expect("paginate resume");
    assert_eq!(scene.pages.len(), 1);
    let p0 = &scene.pages[0];
    let exec_line = p0
        .lines
        .iter()
        .find(|l| l.text == "EXECUTIVE SUMMARY")
        .expect("EXECUTIVE SUMMARY heading");
    assert!(
        exec_line
            .segments
            .iter()
            .any(|s| s.font_size_override.is_some()),
        "SmallCaps heading must emit reduced-size lowercase segments"
    );
    assert!(
        exec_line.shaped.is_some(),
        "tracked SmallCaps heading must carry shaped glyph advances"
    );
    let has_avatar_cell = p0.primitives.iter().any(|pr| match pr {
        PagePrimitive::TableSlice { rows, .. } => rows.iter().any(|r| {
            r.cell_visuals.iter().any(|v| {
                v.cell_image
                    .as_ref()
                    .is_some_and(|ci| !ci.mask_verbs.is_empty())
            })
        }),
        _ => false,
    });
    assert!(
        has_avatar_cell,
        "resume header table must carry masked avatar"
    );
}

#[test]
fn centered_chart_box_aligns_horizontally_and_tall_fraction_stays_bounded() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let chart_path =
        manifest_dir.join("../../fixtures/samples/native_pages/native_chart_suite_multitype.pages");
    if chart_path.exists() {
        let mut doc = PagesDocument::open_path(&chart_path).expect("open chart");
        let scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts())
            .expect("paginate chart");
        let p0 = &scene.pages[0];
        let chart_x = p0.primitives.iter().find_map(|pr| match pr {
            PagePrimitive::VectorChartBox { x, width, .. } => Some((x.to_f32(), width.to_f32())),
            _ => None,
        });
        let (cx, cw) = chart_x.expect("centered VectorChartBox");
        let expected_left = 54.0 + ((504.0 - cw).max(0.0) * 0.5);
        assert!(
            (cx - expected_left).abs() < 4.0,
            "centered chart x={cx} should align near {expected_left}"
        );
    }

    let budget = pgx2_contracts::SecurityBudget::strict_default();
    let mut eq = pgx2_model::PagesEquation::from_latex(
        pgx2_wire::ObjectId(9001),
        pgx2_model::ShapeAnchor::PageFloating { page_index: 0 },
        r"E(P, Q) = \frac{\sum_{i=1}^{N} (2\mu_i\nu_i + c_1)}{\sqrt{N(\sigma^2 + c_2)}}",
        true,
        10.6,
        0x1E29_3BFF,
        &budget,
    )
    .expect("build equation");
    eq.width_pt = 139.0;
    eq.ascent_pt = 16.0;
    eq.descent_pt = 22.7;
    eq.baseline_shift_pt = -22.7;
    let ts = eq.typeset(&budget).expect("compile tall display fraction");
    assert!(ts.width_pt.is_finite() && ts.total_height_pt.is_finite());
    assert!(
        ts.total_height_pt < 38.0,
        "tall display fraction must not over-inflate (got {}pt)",
        ts.total_height_pt
    );
}

#[test]
fn floating_shape_middle_vertical_align_keeps_multiline_text_in_bounds() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dtp_path = manifest_dir
        .join("../../fixtures/samples/native_pages/native_dtp_brochure_pagelayout.pages");
    if !dtp_path.exists() {
        return;
    }
    let mut doc = PagesDocument::open_path(&dtp_path).expect("open brochure");
    let scene =
        paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).expect("paginate brochure");
    let p0 = &scene.pages[0];
    let mut checked = 0usize;
    for pr in &p0.primitives {
        if let PagePrimitive::FloatingShapeBox {
            y, height, lines, ..
        } = pr
        {
            if lines.len() >= 3 {
                let top = y.to_f32();
                let bot = top + height.to_f32();
                for ln in lines {
                    assert!(
                        ln.y.to_f32() >= top - 1.0
                            && ln.y.to_f32() + ln.height.to_f32() <= bot + 1.0,
                        "multiline floating shape line out of vertical bounds"
                    );
                }
                checked += 1;
            }
        }
    }
    assert!(
        checked >= 3,
        "expected >=3 multiline brochure cards, got {checked}"
    );
}

#[test]
fn multilingual_cjk_rtl_bidi_and_footnotes_layout_regression() {
    let cfg = LayoutConfig::with_system_fonts();
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let multi =
        base.join("../../fixtures/samples/native_pages/native_multilingual_cjk_rtl_bidi.pages");
    if multi.exists() {
        let mut doc = PagesDocument::open_path(&multi).expect("open multilingual");
        let scene = paginate_document(&mut doc, &cfg).expect("paginate multilingual");
        assert!(!scene.pages.is_empty());
        assert!(scene.pages[0].lines.len() >= 18);
        assert!(scene.pages[0].lines.iter().any(|l| l.shaped.is_some()));
    }
    let fn_path =
        base.join("../../fixtures/samples/native_pages/native_modern_footnotes_endnotes.pages");
    if fn_path.exists() {
        let mut doc = PagesDocument::open_path(&fn_path).expect("open footnotes");
        let scene = paginate_document(&mut doc, &cfg).expect("paginate footnotes");
        assert!(!scene.pages.is_empty());
        assert!(scene.pages[0].lines.len() >= 15);
        let eff_cnt = scene.pages[0]
            .primitives
            .iter()
            .filter_map(|p| match p {
                PagePrimitive::TextEffectsMetadata { effects, .. } => Some(effects.len()),
                _ => None,
            })
            .sum::<usize>();
        assert!(eff_cnt <= 2);
    }
    let eq_path = base.join("../../fixtures/samples/native_pages/native_advanced_equation.pages");
    if eq_path.exists() {
        let mut doc = PagesDocument::open_path(&eq_path).expect("open equation");
        let scene = paginate_document(&mut doc, &cfg).expect("paginate equation");
        assert!(!scene.pages.is_empty());
        assert!(scene.pages[0]
            .primitives
            .iter()
            .any(|p| matches!(p, PagePrimitive::EquationBox { .. })));
    }
}

#[test]
fn p0_8_p1_3_p1_4_layout_invariants_and_fail_closed_bounds() {
    let mut eff = InlineTextEffects::default();
    assert!(eff.is_empty());
    eff.underline_kind = TextDecorationKind::Wavy;
    assert!(!eff.is_empty());

    let cfg = LayoutConfig::with_system_fonts();
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixtures = [
        (
            "../../fixtures/samples/native_pages/native_resume_cv_layout.pages",
            10usize,
        ),
        (
            "../../fixtures/samples/native_pages/native_nested_lists_links_callouts.pages",
            15usize,
        ),
        (
            "../../fixtures/samples/native_pages/native_modern_headers_footers_pagenum.pages",
            5usize,
        ),
        (
            "../../fixtures/samples/native_pages/native_advanced_multicolumn.pages",
            10usize,
        ),
    ];
    for (rel, min_lines) in fixtures {
        let p = base.join(rel);
        if !p.exists() {
            continue;
        }
        let mut doc = PagesDocument::open_path(&p).expect("open fixture");
        let scene = paginate_document(&mut doc, &cfg).expect("paginate fixture");
        assert!(!scene.pages.is_empty(), "empty scene for {rel}");
        assert!(
            scene.pages[0].lines.len() >= min_lines,
            "too few lines on {rel}: {}",
            scene.pages[0].lines.len()
        );
        assert!(
            !scene.pages[0].header_resolved.contains("2026-12-23")
                && !scene.pages[0].footer_resolved.contains("2026-12-23"),
            "hardcoded date leaked in {rel}"
        );
    }

    let mut vertical_cfg = LayoutConfig::with_system_fonts();
    vertical_cfg.writing_mode = pgx2_shaping::WritingMode::VerticalRl;
    let multi = base.join("../../fixtures/samples/native_pages/native_korean_typography.pages");
    if multi.exists() {
        let mut doc = PagesDocument::open_path(&multi).expect("open korean");
        let scene = paginate_document(&mut doc, &vertical_cfg).expect("paginate vertical");
        assert!(!scene.pages.is_empty());
        assert!(scene.pages[0]
            .primitives
            .iter()
            .any(|p| matches!(p, PagePrimitive::VerticalTextFlow { .. })));
    }
}

#[test]
fn resume_tab_leaders_and_academic_tall_equation_invariants() {
    let cfg = LayoutConfig::with_system_fonts();
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let resume_path =
        base.join("../../fixtures/samples/native_pages/native_resume_cv_layout.pages");
    if resume_path.exists() {
        let mut doc = PagesDocument::open_path(&resume_path).expect("open resume");
        let scene = paginate_document(&mut doc, &cfg).expect("paginate resume");
        let leaders: Vec<_> = scene.pages[0]
            .lines
            .iter()
            .filter(|l| l.text.starts_with("..."))
            .collect();
        assert!(
            leaders.len() >= 4,
            "expected >=4 dot leader lines on resume, got {}",
            leaders.len()
        );
        for l in &leaders {
            assert!(
                (l.font_size.to_f32() - 9.5).abs() < 0.25,
                "expected dot leader font size ~9.5pt from tab run, got {}",
                l.font_size.to_f32()
            );
        }
    }

    let acad_path =
        base.join("../../fixtures/samples/native_pages/native_academic_paper_showcase.pages");
    if acad_path.exists() {
        let mut doc = PagesDocument::open_path(&acad_path).expect("open academic");
        let scene = paginate_document(&mut doc, &cfg).expect("paginate academic");
        let eq_box = scene.pages[0].primitives.iter().find_map(|p| match p {
            PagePrimitive::EquationBox {
                width,
                ascent,
                descent,
                display_mode,
                ..
            } if *display_mode => Some((width.to_f32(), ascent.to_f32() + descent.to_f32())),
            _ => None,
        });
        let (eq_w, eq_h) = eq_box.expect("display EquationBox in academic paper");
        assert!(
            eq_w > 105.0 && eq_w < 165.0,
            "unexpected display equation width: {eq_w}"
        );
        assert!(
            eq_h > 32.0 && eq_h < 45.0,
            "unexpected display equation height: {eq_h}"
        );
    }
}

#[test]
fn leading_section_break_preserves_heading_style_and_consecutive_page_breaks_emit_blanks() {
    let cfg = LayoutConfig::with_system_fonts();
    let mut doc = PagesDocument::new_blank_korean_a4(
        "Cover\n\u{0005}\u{0005}Intro\u{0005}\u{0005}\nBody\n\u{0004}Section Heading",
    )
    .unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    let sec_h_u16 = snap
        .text
        .find("Section Heading")
        .map(|b| snap.text[..b].encode_utf16().count() as u32)
        .expect("heading offset");
    snap.para_runs = vec![
        pgx2_model::StyleRun {
            utf16_index: 0,
            style_id: Some(pgx2_wire::ObjectId(101)),
        },
        pgx2_model::StyleRun {
            utf16_index: sec_h_u16,
            style_id: Some(pgx2_wire::ObjectId(102)),
        },
    ];
    doc.write_body_snapshot(&snap).unwrap();

    let scene = paginate_document(&mut doc, &cfg).expect("paginate breaks");
    assert_eq!(
        scene.pages.len(),
        5,
        "Cover (p1) + blank (p2) + Intro (p3) + blank (p4) + Body/Section (p5)"
    );
    assert!(scene.pages[1].lines.is_empty(), "p2 must be blank");
    assert!(scene.pages[3].lines.is_empty(), "p4 must be blank");
    let sec_line = scene
        .pages
        .iter()
        .flat_map(|p| p.lines.iter())
        .find(|l| l.text.contains("Section Heading"))
        .expect("section heading line");
    assert!(
        sec_line.bold && sec_line.font_size.to_f32() >= 17.5,
        "heading after leading U+0004 must keep Heading 1 style: bold={} size={}",
        sec_line.bold,
        sec_line.font_size.to_f32()
    );
}
