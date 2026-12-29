#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::FootnotePlacementKind;
use pgx2::{BudgetViolation, PagesDocument};
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use pgx2_layout::ParagraphMetricDescriptor;
use pgx2_layout::{
    solve_paragraph_line_split, BalancedColumnSolver, BreakChainBitset, FpPt,
    ParagraphBreakFlags64, ParagraphSplitDecision,
};
use pgx2_layout::{FacingSpreadSlot, SpreadLayoutPlan};
use pgx2_legacy09::{
    export_iwa_to_pages09, migrate_pages09_to_iwa, parse_pages09_xml, write_pages09_xml,
};
use pgx2_model::{expand_smart_field_template, SmartFieldContext, StyleRun, TocNumberPosition};
use pgx2_model::{
    FacingPagesSpec, FootnoteLayoutPolicy, FootnoteMarkFormat, FrameColumnSpec, HeaderFooterTriad,
    LinkedTextFrame, LinkedTextThreadGraph, MasterBackgroundWatermark, MasterBorderOrnament,
    PageNumberFormat, SectionPageNumbering, SectionStartKind, ThreadColorTag, TocDefinition,
    TocLeaderKind,
};
use pgx2_query::{LogicalPlan, PhysicalScanStrategy};
use pgx2_wire::ObjectId;
use std::fs;

#[test]
fn suite_69_all_six_real_samples_wave4_layout_digests_and_facing_spread_svg() {
    for &(name, expected_bytes) in REAL_SAMPLE_CORPUS {
        let path = sample_pages_path(name);
        let bytes = fs::read(&path).expect("read sample");
        assert_eq!(bytes.len(), expected_bytes);

        let mut ed = Editor::open_bytes(&bytes).expect("open real sample");
        let report = ed.inspect_layout(Dpi::Css96).expect("inspect layout");
        assert!(report.page_count >= 1, "sample {} had 0 pages", name);
        assert_eq!(report.page_digests_fnv64.len(), report.page_count);
        for &d in &report.page_digests_fnv64 {
            assert_ne!(d, 0, "sample {} produced zero digest", name);
        }

        for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144] {
            let spread_svg = ed.render_facing_spreads_svg(dpi).expect("spread svg");
            assert!(spread_svg.starts_with("<svg "));
            assert!(spread_svg.contains("id=\"pgx2-page-1\""));
            assert!(spread_svg.trim_end().ends_with("</svg>"));
        }

        let _ = ed
            .session_mut()
            .doc
            .harvest_toc_headings()
            .expect("harvest headings");
    }
}

#[test]
fn suite_70_page_layout_dtp_mode_canvas_backgrounds_and_zip_roundtrip() {
    let mut ed = Editor::new_page_layout_a4(4).unwrap();
    assert_eq!(ed.document_mode().unwrap(), DocumentMode::PageLayout);

    {
        let mut graph = ed.session_mut().doc.linked_thread_graph().unwrap();
        assert_eq!(graph.canvas_pages.len(), 4);
        graph.canvas_pages[0].background_rgba = Some(RgbaColor {
            r: 248,
            g: 250,
            b: 252,
            a: 255,
        });
        graph.canvas_pages[0].suppress_master_objects = true;
        ed.session_mut()
            .doc
            .set_linked_thread_graph(&graph)
            .unwrap();
    }

    ed.set_three_slot_header_footer(
        0,
        ("DTP 매거진", "특집호", "{page}/{pages}"),
        ("pgx2 v0.8.0", "", "PageLayout"),
    )
    .unwrap();

    let saved = ed.save_pages_bytes().unwrap();
    let mut reopened = Editor::open_bytes(&saved).unwrap();
    assert_eq!(reopened.document_mode().unwrap(), DocumentMode::PageLayout);

    let (scene, _) = reopened.layout(Dpi::Css96).unwrap();
    assert_eq!(scene.document_mode, DocumentMode::PageLayout);
    assert_eq!(scene.pages.len(), 4);
    assert!(scene.pages[0].master_info.is_none());
    assert!(scene.pages[1].master_info.is_some());

    let p0_svg = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
    assert!(p0_svg.contains("#f8fafc"));
}

#[test]
fn suite_71_facing_pages_mirrored_margins_binding_gutter_and_book_spreads() {
    let body = (0..120)
        .map(|i| {
            format!(
                "양면 펼침면 여백 대칭 검증 {}번째 본문 문단입니다. 홀수 페이지는 좌측 제본 여백이 넓고 짝수 페이지는 우측 제본 여백이 넓게 배치됩니다.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut doc = PagesDocument::new_blank_korean_a4(&body).unwrap();
    let mut facing = FacingPagesSpec::mirrored(72.0, 44.0, 14.0);
    facing.creep_per_sheet_pt = 0.5;
    doc.set_facing_pages_spec(&facing).unwrap();

    let mut ed = Editor::from_session(pgx2::EditorSession::new(doc), pgx2::LayoutConfig::default());
    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    assert!(scene.pages.len() >= 3);

    let p0_left = scene.pages[0].left_margin.to_f32();
    let p0_right = scene.pages[0].right_margin.to_f32();
    let p1_left = scene.pages[1].left_margin.to_f32();
    let p1_right = scene.pages[1].right_margin.to_f32();
    assert!((p0_left - 86.0).abs() < 0.5);
    assert!((p0_right - 44.0).abs() < 0.5);
    assert!((p1_left - 44.0).abs() < 1.0);
    assert!((p1_right - 86.0).abs() < 1.0);

    let plan = SpreadLayoutPlan::build(scene.pages.len(), &facing);
    assert!(matches!(
        plan.slots[0],
        FacingSpreadSlot::SoloRectoRight { page_index: 0 }
    ));
    assert!(matches!(
        plan.slots[1],
        FacingSpreadSlot::FacingPair {
            verso_left_page: 1,
            recto_right_page: 2
        }
    ));

    let spread_svg = scene.render_facing_spreads_svg(Dpi::Css96);
    assert!(spread_svg.contains("spine-crease"));
    assert!(spread_svg.contains("id=\"pgx2-page-1\""));
    assert!(spread_svg.contains("id=\"pgx2-page-2\""));
}

#[test]
fn suite_72_section_odd_even_parity_inserts_automatic_blank_pages() {
    let mut ed = DocumentBuilder::a4_korean()
        .heading1("제1장 홀수 시작 섹션")
        .paragraph_justified("1페이지에만 놓이는 짧은 도입 섹션입니다.")
        .section_break_columns(
            "제2장 다음 홀수 페이지 시작",
            SectionStartKind::OddPage,
            1,
            0.0,
            false,
        )
        .heading1("제2장 본론")
        .paragraph_justified(
            "2페이지를 빈 패리티 페이지로 비우고 3페이지 홀수 면에서 정확히 시작해야 합니다.",
        )
        .build_editor()
        .unwrap();
    ed.set_facing_pages(FacingPagesSpec::mirrored(64.0, 48.0, 8.0))
        .unwrap();

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    assert_eq!(scene.pages.len(), 3);
    assert!(!scene.pages[0].lines.is_empty());
    assert!(scene.pages[1].lines.is_empty());
    assert!(scene.pages[1]
        .master_info
        .as_ref()
        .map(|m| m.is_blank_parity_page)
        .unwrap_or(false));
    assert!(scene.pages[2]
        .lines
        .iter()
        .any(|l| l.text.contains("제2장 본론")));
}

#[test]
fn suite_73_section_master_three_slot_headers_first_page_hide_and_recto_verso_triads() {
    let body = (0..110)
        .map(|i| format!("마스터 머리말 꼬리말 3슬롯 검증 {}번 문단입니다. 충분한 분량으로 3페이지 이상을 생성합니다.", i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let doc = PagesDocument::new_blank_korean_a4(&body).unwrap();
    let mut ed = Editor::from_session(pgx2::EditorSession::new(doc), pgx2::LayoutConfig::default());
    ed.set_facing_pages(FacingPagesSpec::mirrored(60.0, 48.0, 6.0))
        .unwrap();
    ed.configure_section_master(0, |m| {
        m.hide_on_first_page = true;
        m.match_previous_section = false;
        m.different_left_right = true;
        m.odd_recto_header =
            HeaderFooterTriad::from_three_strings("홀수좌측", "중앙제목", "P.{page}/{pages}");
        m.even_verso_header =
            HeaderFooterTriad::from_three_strings("P.{page}", "짝수중앙", "짝수우측");
        m.odd_recto_footer = HeaderFooterTriad::from_three_strings("pgx2", "", "{section}");
        m.even_verso_footer = HeaderFooterTriad::from_three_strings("{section}", "", "pgx2");
    })
    .unwrap();

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    assert!(scene.pages.len() >= 3);
    let m0 = scene.pages[0].master_info.as_ref().unwrap();
    assert!(m0.header_band.is_none());
    assert!(m0.footer_band.is_none());

    let m1 = scene.pages[1].master_info.as_ref().unwrap();
    let h1_summary = &m1.header_band.as_ref().unwrap().summary_text;
    assert!(h1_summary.contains("P.2"));
    assert!(h1_summary.contains("짝수중앙"));

    let m2 = scene.pages[2].master_info.as_ref().unwrap();
    let h2_summary = &m2.header_band.as_ref().unwrap().summary_text;
    assert!(h2_summary.contains("홀수좌측"));
    assert!(h2_summary.contains("P.3/"));
}

#[test]
fn suite_74_eleven_page_number_formats_section_restarts_and_smart_fields() {
    assert_eq!(PageNumberFormat::Arabic.format_number(14), "14");
    assert_eq!(PageNumberFormat::RomanLower.format_number(4), "iv");
    assert_eq!(PageNumberFormat::RomanUpper.format_number(19), "XIX");
    assert_eq!(PageNumberFormat::AlphaLower.format_number(27), "aa");
    assert_eq!(PageNumberFormat::AlphaUpper.format_number(3), "C");
    assert_eq!(PageNumberFormat::KoreanGanada.format_number(1), "가");
    assert_eq!(PageNumberFormat::KoreanGanada.format_number(3), "다");
    assert_eq!(PageNumberFormat::KoreanCircled.format_number(2), "②");
    assert_eq!(PageNumberFormat::CjkIdeograph.format_number(12), "十二");
    assert_eq!(PageNumberFormat::PaddedArabic2.format_number(5), "05");
    assert_eq!(PageNumberFormat::PaddedArabic3.format_number(5), "005");

    let roman = SectionPageNumbering::restart_roman_lower(1);
    assert_eq!(roman.format_display_label(2), "ii");

    let ctx = SmartFieldContext {
        display_page_label: "1".to_string(),
        raw_page_number: 3,
        total_pages: 10,
        section_number: 2,
        section_page_number: 1,
        section_page_count: 8,
        section_name: "본문 섹션".to_string(),
        chapter_title: "제1장 서론".to_string(),
        document_title: "순수 Rust 백서".to_string(),
        iso_date: "2026-12-23".to_string(),
        ..SmartFieldContext::default()
    };
    let expanded = expand_smart_field_template(
        "{title} | {section_name} | {chapter} | {page}/{section_pages} (총 {pages})",
        &ctx,
    );
    assert_eq!(
        expanded,
        "순수 Rust 백서 | 본문 섹션 | 제1장 서론 | 1/8 (총 10)"
    );
}

#[test]
fn suite_75_master_watermark_crop_marks_and_gradient_svg_rendering() {
    let mut ed = Editor::new_page_layout_a4(1).unwrap();
    ed.configure_section_master(0, |m| {
        let mut bg = MasterBackgroundWatermark::confidential_watermark("대외비 DRAFT");
        bg.border_ornament = MasterBorderOrnament::CornerCropMarks;
        bg.fill_top_rgba = Some(RgbaColor {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        });
        bg.fill_bottom_rgba = Some(RgbaColor {
            r: 241,
            g: 245,
            b: 249,
            a: 255,
        });
        m.background = bg;
    })
    .unwrap();

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    let svg = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
    assert!(svg.contains("master-bg-p1"));
    assert!(svg.contains("대외비 DRAFT"));
    assert!(svg.contains("rotate("));
}

#[test]
fn suite_76_multi_page_subcolumn_linked_text_threads_and_overflow_badge_svg() {
    let mut ed = Editor::new_page_layout_a4(3).unwrap();
    let story = (0..45)
        .map(|i| format!("연결 텍스트 프레임 스트리밍 {}번 문장입니다.", i + 1))
        .collect::<Vec<_>>()
        .join(" ");
    let tid = ed
        .create_linked_text_thread(
            ThreadColorTag::Green,
            &story,
            vec![
                (0, 56.0, 72.0, 180.0, 95.0),
                (1, 56.0, 72.0, 260.0, 110.0),
                (2, 56.0, 72.0, 180.0, 95.0),
            ],
        )
        .unwrap();

    {
        let mut graph = ed.session_mut().doc.linked_thread_graph().unwrap();
        for f in &mut graph.frames {
            if f.page_index == 1 {
                f.columns = FrameColumnSpec::equal(2, 12.0);
                f.columns.show_column_rule = true;
            }
        }
        ed.session_mut()
            .doc
            .set_linked_thread_graph(&graph)
            .unwrap();
    }

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    let sum = scene.thread_layout.summaries.get(&tid).unwrap();
    assert_eq!(sum.total_frames, 3);
    assert_eq!(sum.occupied_frames, 3);
    assert!(sum.is_overflowing);
    assert_eq!(sum.capacity_mask.occupied_frame_count(), 3);

    let p1_svg = scene.render_page_svg_dpi(1, Dpi::Css96).unwrap();
    assert!(p1_svg.contains("<circle "));
    let p2_svg = scene.render_page_svg_dpi(2, Dpi::Css96).unwrap();
    assert!(p2_svg.contains("#dc2626"));
}

#[test]
fn suite_77_linked_thread_mutations_reflow_unlink_merge_hit_test_and_caret() {
    let mut ed = Editor::new_page_layout_a4(3).unwrap();
    let story = (0..18)
        .map(|i| format!("프레임 재배치 및 히트 테스트 {}번 항목입니다.", i + 1))
        .collect::<Vec<_>>()
        .join(" ");
    let tid = ed
        .create_linked_text_thread(
            ThreadColorTag::Blue,
            &story,
            vec![
                (0, 50.0, 70.0, 190.0, 90.0),
                (1, 50.0, 70.0, 190.0, 90.0),
                (2, 50.0, 70.0, 240.0, 260.0),
            ],
        )
        .unwrap();

    let (scene1, _) = ed.layout(Dpi::Css96).unwrap();
    let f1_start = scene1.thread_layout.frames[1].utf16_start;
    let caret1 = scene1.locate_thread_caret(tid, f1_start).unwrap();
    assert_eq!(caret1.page_index, 1);

    let f0_hit_rect = &scene1.thread_layout.frames[0].line_hits[0];
    let graph_snap = ed.session_mut().doc.linked_thread_graph().unwrap();
    let hit = scene1
        .hit_test_linked_thread(
            &graph_snap,
            0,
            FpPt(f0_hit_rect.x.0 + 32),
            FpPt(f0_hit_rect.y.0 + 32),
        )
        .unwrap();
    assert_eq!(hit.thread_id, tid);

    let mid_frame_id = graph_snap.ordered_frames_for_thread(tid)[1].frame_id;
    let mut graph_mut = graph_snap;
    assert!(graph_mut.remove_frame_and_reflow(mid_frame_id));
    ed.session_mut()
        .doc
        .set_linked_thread_graph(&graph_mut)
        .unwrap();

    let (scene2, _) = ed.layout(Dpi::Css96).unwrap();
    let sum2 = scene2.thread_layout.summaries.get(&tid).unwrap();
    assert_eq!(sum2.total_frames, 2);
    assert!(!sum2.is_overflowing);
    assert_eq!(sum2.consumed_utf16, sum2.total_utf16);
}

#[test]
fn suite_78_security_budgets_pgx2_b012_thread_hops_and_b014_page_cap() {
    let mut budget = SecurityBudget::strict_default();
    budget = budget.with_max_linked_frame_hops(4);

    let mut graph = LinkedTextThreadGraph::new(ObjectId(5000));
    let mut frames = Vec::new();
    for idx in 0..6u32 {
        frames.push(LinkedTextFrame::new_box(
            ObjectId(5100 + idx as u64),
            0,
            idx,
            ThreadColorTag::Red,
            idx,
            40.0,
            40.0,
            180.0,
            180.0,
        ));
    }
    graph.create_thread(
        ObjectId(5200),
        ThreadColorTag::Red,
        "예산 초과 검증",
        frames,
    );
    let err = graph.validate_budget(&budget).unwrap_err();
    assert!(matches!(
        err,
        BudgetViolation::LinkedFrameHopsExceeded { .. }
    ));

    let mut page_budget = SecurityBudget::strict_default();
    page_budget = page_budget.with_max_paginated_pages(10);
    let perr = page_budget.check_paginated_pages(11).unwrap_err();
    assert!(matches!(
        perr,
        BudgetViolation::PaginatedPageLimitExceeded { .. }
    ));
}

#[test]
fn suite_79_keep_with_next_chains_widow_orphan_and_balanced_column_solver() {
    let mk_desc = |lines: usize, keep_next: bool, keep_together: bool| ParagraphMetricDescriptor {
        flags: ParagraphBreakFlags64::pack(
            keep_next,
            keep_together,
            false,
            false,
            true,
            keep_next,
            false,
            false,
            2,
            2,
            if keep_next { 1 } else { 0 },
            0,
            lines,
            (lines as i32) * FpPt::from_f32(14.0).0,
        ),
        line_count: lines,
        line_height_q26: FpPt::from_f32(14.0).0,
        space_before_q26: 0,
        space_after_q26: FpPt::from_f32(4.0).0,
        extra_box_padding_q26: 0,
    };

    let descs = vec![
        mk_desc(1, true, true),
        mk_desc(1, true, true),
        mk_desc(4, false, false),
        mk_desc(4, false, false),
        mk_desc(4, false, false),
    ];
    let chains = BreakChainBitset::from_descriptors(&descs);
    let split = solve_paragraph_line_split(
        &descs[2],
        FpPt::from_f32(45.0).0,
        FpPt::from_f32(300.0).0,
        false,
        0,
    );
    assert_eq!(
        split,
        ParagraphSplitDecision::SplitAfterLines {
            lines_in_current_slot: 2
        }
    );

    let bal = BalancedColumnSolver::solve(&descs, &chains, 3, FpPt::from_f32(400.0).0);
    assert_eq!(bal.column_used_heights_q26.len(), 3);
    assert_eq!(
        bal.paragraph_start_columns[0],
        bal.paragraph_start_columns[1]
    );
    assert_eq!(
        bal.paragraph_start_columns[1],
        bal.paragraph_start_columns[2]
    );
}

#[test]
fn suite_80_oversized_footnote_splits_across_pages_with_typographic_marks() {
    let long_note = (0..36)
        .map(|i| format!("장문 각주 분할 검증 {}번 해설 문장입니다.", i + 1))
        .collect::<Vec<_>>()
        .join(" ");
    let mut ed = DocumentBuilder::a4_korean()
        .paragraph_with_footnote(
            "본문 첫 문단에 매우 긴 학술 각주를 연결합니다.",
            &long_note,
            "",
            TextAlignment::Justified,
        )
        .paragraph_justified("후속 본문 문단입니다.")
        .build_editor()
        .unwrap();

    let policy = FootnoteLayoutPolicy {
        mark_format: FootnoteMarkFormat::TypographicSymbols,
        max_page_height_ratio: 0.18,
        ..FootnoteLayoutPolicy::default()
    };
    ed.set_footnote_policy(policy).unwrap();

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    assert!(scene.pages.len() >= 2);
    assert!(scene.pages[0].lines.iter().any(|l| l.text.contains("[*]")));
    assert!(scene.pages[1]
        .primitives
        .iter()
        .any(|p| matches!(p, pgx2_layout::PagePrimitive::FootnoteSeparator { .. })));
}

#[test]
fn suite_81_section_endnotes_and_document_endnotes_bundle_and_roundtrip() {
    let mut ed = DocumentBuilder::a4_korean()
        .heading1("1. 본문 섹션")
        .paragraph_with_footnote(
            "첫 번째 미주 참조 문장입니다.",
            "첫 번째 미주 상세 해설",
            "",
            TextAlignment::Justified,
        )
        .paragraph_with_footnote(
            "두 번째 미주 참조 문장입니다.",
            "두 번째 미주 상세 해설",
            "",
            TextAlignment::Justified,
        )
        .build_editor()
        .unwrap();

    let policy = FootnoteLayoutPolicy {
        placement: FootnotePlacementKind::DocumentEndnote,
        mark_format: FootnoteMarkFormat::RomanLower,
        endnote_heading: "문서 미주 모음".to_string(),
        ..FootnoteLayoutPolicy::default()
    };
    ed.set_footnote_policy(policy).unwrap();

    let zip = ed.save_pages_bytes().unwrap();
    let mut reopened = Editor::open_bytes(&zip).unwrap();
    let report = reopened.inspect_layout(Dpi::Css96).unwrap();
    assert_eq!(
        report.footnote_placement,
        FootnotePlacementKind::DocumentEndnote
    );
    assert!(report.page_count >= 2);

    let (scene, _) = reopened.layout(Dpi::Css96).unwrap();
    let last_page = scene.pages.last().unwrap();
    assert!(last_page
        .lines
        .iter()
        .any(|l| l.text.contains("문서 미주 모음")));
    assert!(last_page
        .lines
        .iter()
        .any(|l| l.text.contains("[i] 첫 번째 미주 상세 해설")));
}

#[test]
fn suite_82_multi_page_toc_fixed_point_ripple_convergence_and_svg_anchors() {
    let mut builder = DocumentBuilder::a4_korean();
    for idx in 0..34 {
        builder = builder
            .heading1(&format!("제{}장 대규모 아키텍처 설계 검증", idx + 1))
            .paragraph_justified(
                "다중 페이지 목차가 문서 앞부분에 삽입되어 본문 페이지 번호가 뒤로 밀리더라도 고정점 루프가 정확한 페이지 번호로 수렴해야 합니다.",
            )
            .paragraph_justified(
                "추가 본문 분량을 배치해 여러 페이지에 걸쳐 장 제목이 분포하도록 구성합니다.",
            );
    }
    let mut ed = builder.build_editor().unwrap();
    let toc_id = ed.session_mut().doc.allocate_object_id().unwrap();
    let mut toc = TocDefinition::standard_document_toc(toc_id, "전체 목차", 0);
    if let Some(rule0) = toc.level_rules.first_mut() {
        rule0.leader = TocLeaderKind::Dots;
        rule0.number_position = TocNumberPosition::RightAlignedWithLeader;
    }
    ed.session_mut().doc.upsert_toc_definition(&toc).unwrap();

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    assert_eq!(scene.toc_entries.len(), 34);
    assert!(scene.toc_report.converged);
    assert!(scene.toc_report.passes_executed <= 4);
    assert!(scene.toc_report.toc_pages_spanned >= 2);

    let first_entry = &scene.toc_entries[0];
    assert_eq!(
        first_entry.target_page_index,
        scene.toc_report.toc_pages_spanned
    );
    assert_eq!(
        first_entry.formatted_page_label,
        (scene.toc_report.toc_pages_spanned + 1).to_string()
    );

    let toc_svg = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
    let expected_href = format!("href=\"#pgx2-page-{}\"", first_entry.target_page_index + 1);
    assert!(toc_svg.contains(&expected_href));
    assert!(toc_svg.contains("stroke-dasharray="));

    if let Some(pgx2_layout::PagePrimitive::TocBlockSlice(slice)) = scene.pages[0]
        .primitives
        .iter()
        .find(|p| matches!(p, pgx2_layout::PagePrimitive::TocBlockSlice(_)))
    {
        let hr = &slice.entries[0].hit_rect;
        let nav = scene
            .hit_test_toc_entry(0, FpPt(hr.x.0 + 32), FpPt(hr.y.0 + 32))
            .unwrap();
        assert_eq!(nav.target_page_index, first_entry.target_page_index);
    } else {
        panic!("missing TocBlockSlice on page 0");
    }
}

#[test]
fn suite_83_legacy_pages09_dual_mode_page_layout_and_linked_thread_roundtrip() {
    let mut ed = Editor::new_page_layout_a4(2).unwrap();
    ed.set_facing_pages(FacingPagesSpec::mirrored(66.0, 46.0, 10.0))
        .unwrap();
    ed.create_linked_text_thread(
        ThreadColorTag::Teal,
        "Pages '09 호환 연결 스레드 첫 문단\n두 번째 프레임까지 이어지는 본문",
        vec![(0, 50.0, 80.0, 200.0, 140.0), (1, 50.0, 80.0, 200.0, 140.0)],
    )
    .unwrap();

    let doc09 = export_iwa_to_pages09(&mut ed.session_mut().doc).unwrap();
    assert!(doc09.page_layout_mode);
    assert!(doc09.facing_pages);

    let xml = write_pages09_xml(&doc09);
    assert!(xml.contains("sl:page-layout=\"true\""));
    assert!(xml.contains("sl:facing-pages=\"true\""));
    assert!(xml.contains("sf:text-thread-id="));

    let reparsed09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).unwrap();
    assert!(reparsed09.page_layout_mode);
    assert!(reparsed09.facing_pages);

    let mut migrated = migrate_pages09_to_iwa(&reparsed09).unwrap();
    assert_eq!(migrated.document_mode().unwrap(), DocumentMode::PageLayout);
    assert!(migrated.facing_pages_spec().unwrap().enabled);
    let graph = migrated.linked_thread_graph().unwrap();
    assert_eq!(graph.frames.len(), 2);
    assert_eq!(graph.stories.len(), 1);
}

#[test]
fn suite_84_optimizer_page_prefix_digest_reuse_and_manifest_v080_audit() {
    let manifest = EngineCapabilityManifest::current();
    assert_eq!(manifest.engine_version, env!("CARGO_PKG_VERSION"));
    assert!(manifest.abi_version_hex >= 0x000C_0000);
    assert!(manifest.active_wave >= 8);
    assert!(manifest.commands.iter().any(|c| c.name == "inspect-layout"));

    let text = (0..220)
        .map(|i| {
            format!(
                "페이지 프리픽스 다이제스트 재사용 적합성 검증 {}번째 문단입니다. 마지막 페이지 편집 시 앞 페이지 SVG 캐시가 그대로 재사용됩니다.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
    let mut ed = Editor::from_session(pgx2::EditorSession::new(doc), pgx2::LayoutConfig::default());
    let (scene1, _) = ed.layout(Dpi::Css96).unwrap();
    assert!(scene1.pages.len() >= 5);
    let prev_svgs: Vec<String> = (0..scene1.pages.len())
        .map(|i| scene1.render_page_svg_dpi(i, Dpi::Css96).unwrap())
        .collect();
    let prev_digests = scene1.page_digests_fnv64.clone();

    let total_u16 = ed.session().utf_index().total_utf16();
    ed.session_mut()
        .replace_text_utf16(
            Utf16Offset(total_u16.0.saturating_sub(3)),
            total_u16,
            "끝!",
            "tail_update",
        )
        .unwrap();

    let (svgs2, mask, plan) = ed
        .incremental_page_svgs(&prev_svgs, &prev_digests, Dpi::Css96)
        .unwrap();
    assert_eq!(svgs2.len(), scene1.pages.len());
    assert_eq!(mask.changed_page_count(), 1);
    assert_eq!(mask.unchanged_prefix_pages(), scene1.pages.len() - 1);
    for idx in 0..(scene1.pages.len() - 1) {
        assert_eq!(svgs2[idx], prev_svgs[idx]);
    }

    if let PhysicalScanStrategy::PagePrefixDigestReuseScan {
        total_pages,
        reused_prefix_pages,
        rerendered_pages,
        ..
    } = plan.scan_strategy
    {
        assert_eq!(total_pages, scene1.pages.len());
        assert_eq!(reused_prefix_pages, scene1.pages.len() - 1);
        assert_eq!(rerendered_pages, 1);
    } else {
        panic!("expected PagePrefixDigestReuseScan");
    }

    let _ = StyleRun {
        utf16_index: 0,
        style_id: None,
    };
    let _ = LogicalPlan::TocConvergencePlanQuery {
        toc_count: 1,
        candidate_headings: 10,
        estimated_toc_pages: 1,
        prev_toc_digest: Some(42),
        curr_toc_digest: 42,
    };
}
