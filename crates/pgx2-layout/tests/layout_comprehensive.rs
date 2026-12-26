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
    let cfg_keep = LayoutConfig {
        wrap_mode: KoreanWrapMode::KeepAllWordBoundary,
        ..LayoutConfig::default()
    };
    let cfg_char = LayoutConfig {
        wrap_mode: KoreanWrapMode::CjkCharacterBoundary,
        ..LayoutConfig::default()
    };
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
