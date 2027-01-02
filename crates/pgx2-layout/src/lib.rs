#![forbid(unsafe_code)]

//! IWA (`.pages`) layout engine: shaping, column pagination, text wrap, TOC, and SVG scene graphs.

mod frame_threader;
mod keep_widow_solver;
mod master_header_footer;
mod opentype;
mod pixel_grid;
mod shaping_bridge;
mod svg_canvas;
mod table_paginator;
mod toc_paginator;
pub(crate) mod wave4_orchestrator;
mod wrap_bitgrid;

#[doc(hidden)]
pub use table_paginator::RichTablePaginatedPlan;

#[doc(hidden)]
pub use frame_threader::{
    LaidOutLinkedFrame, LinkedFrameCapacityMask64, LinkedThreadFlowEngine, LinkedThreadHitResult,
    LinkedThreadLayoutResult, ThreadCaretLocation, ThreadLayoutSummary,
};
#[doc(hidden)]
pub use keep_widow_solver::{
    solve_paragraph_line_split, BalancedColumnAssignment, BalancedColumnSolver, BreakChainBitset,
    EndnoteSectionBundle, FootnoteEndnotePaginator, FootnotePageSlice, ParagraphBreakFlags64,
    ParagraphMetricDescriptor, ParagraphSplitDecision, PreShapedFootnoteInput,
};
#[doc(hidden)]
pub use master_header_footer::{
    expand_triad_into_band, finalize_page_masters_on_pages, horizontal_margins_for_page,
    render_facing_spreads_svg, section_requires_blank_parity_page, FacingSpreadSlot,
    ResolvedHeaderFooterBand, ResolvedPageMasterInfo, SpreadLayoutPlan, StampedMasterBackdrop,
};
#[doc(hidden)]
pub use opentype::{OpenTypeMetrics, OpenTypeMetricsError};
#[doc(hidden)]
pub use pixel_grid::distribute_justify_glue_q26;
pub use pixel_grid::Dpi;
#[doc(hidden)]
pub use shaping_bridge::GlyphRenderMode;
#[doc(hidden)]
pub use shaping_bridge::{
    emit_shaped_line_vector_svg, render_vertical_body_page_svg_fragment,
    shape_and_wrap_paragraph_opentype,
};
#[doc(hidden)]
pub use svg_canvas::{
    emit_embedded_page_into_svg, render_single_page_svg, render_workspace_canvas_svg,
};
#[doc(hidden)]
pub use toc_paginator::{
    LaidOutTocEntryLine, LaidOutTocPageSlice, TocConvergenceReport, TocFixedPointSolver,
    TocNavigationHit, TocPageDigest64,
};
#[doc(hidden)]
pub use wave4_orchestrator::{
    compute_page_digests_fnv64, compute_single_page_digest_fnv64, enhance_word_processing_scene,
    paginate_page_layout_mode,
};
#[doc(hidden)]
pub use wrap_bitgrid::{naive_resolve_band_scan, BandPlacement, FloatingWrapBitGrid, WrapObstacle};

mod fast_relayout;
mod paginator;
mod paginator_attachments;
mod paginator_objects;
mod scene_types;
mod shaping_wrap;

#[doc(hidden)]
pub use fast_relayout::paginate_document;
#[doc(hidden)]
pub use fast_relayout::{paginate_document_cached, try_fast_single_block_relayout_in_place};
#[doc(hidden)]
pub use paginator::paginate_snapshot_cached;
#[doc(hidden)]
pub use pgx2_table::{BncVertAlign, BorderLineStyle};
#[doc(hidden)]
pub use scene_types::{
    BlockLayoutMetric, CachedDocMetadata, CachedShapedParagraph, FloatingHitRect,
    FloatingLayoutMetric, FpPt, HitRect, InlineSegment, InlineTextEffects, LayoutMemoCache,
    PositionedLine, RenderedTableCell, RenderedTableRow, RubyAnnotationOverlay,
    TableCellBorderEdge, TableCellInlineImageLayout, TableCellMaskVerbQ26,
    TableCellRichParagraphLayout, TableCellRichRunLayout, TableCellVisualStyle, TextDecorationKind,
    TextShadowSpec,
};
#[doc(hidden)]
pub use scene_types::{HitTarget, KoreanWrapMode, PagePrimitive};
pub use scene_types::{LayoutConfig, PageScene, SceneGraph};
pub(crate) use shaping_wrap::{
    build_rendered_table_row, fallback_para_style, layout_floating_shape_box,
    shape_paragraph_unmemoized,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_model::{
        ColumnLayoutSpec, FloatingShape, PagesDocument, RgbaColor, ShapeAnchor, StyleRun,
        TextWrapMode, VerticalTextAlign,
    };
    use std::path::Path;

    #[test]
    fn parses_live_noto_sans_cjk_ttc_and_measures_hangul_advances() {
        let p = Path::new("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc");
        if p.exists() {
            let ot = OpenTypeMetrics::load_path(p, "KR").expect("parse NotoSansCJK TTC");
            assert!(ot.units_per_em >= 1000);
            let adv_kor = ot.advance_q26('가', FpPt::from_f32(12.0));
            let adv_cap_a = ot.advance_q26('A', FpPt::from_f32(12.0));
            let adv_lat_i = ot.advance_q26('i', FpPt::from_f32(12.0));
            assert_eq!(adv_kor, 707);
            assert_eq!(adv_cap_a, 467);
            assert_eq!(adv_lat_i, 211);
        }
    }

    #[test]
    fn multi_column_and_floating_wrap_bitgrid_narrow_lines_and_hit_test_zorder() {
        let body = (0..12)
            .map(|i| {
                format!(
                    "{}번 다단 본문 문단입니다. 부동 텍스트 상자 주변으로 줄바꿈 폭이 자동으로 좁아지고 다단 구분선이 정밀하게 배치됩니다.",
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut doc = PagesDocument::new_blank_korean_a4(&body).unwrap();
        let col_id = doc
            .create_column_style("TwoCol", true, &ColumnLayoutSpec::equal(2, 18.0), true)
            .unwrap();
        let mut snap = doc.read_body_snapshot().unwrap();
        snap.column_runs = vec![StyleRun {
            utf16_index: 0,
            style_id: Some(col_id),
        }];
        doc.write_body_snapshot(&snap).unwrap();

        let sh_id = doc.allocate_object_id().unwrap();
        let st_id = doc.allocate_object_id().unwrap();
        let sty_id = doc.allocate_object_id().unwrap();
        let shape = FloatingShape {
            shape_id: sh_id,
            style_id: Some(sty_id),
            storage_id: st_id,
            anchor: ShapeAnchor::PageFloating { page_index: 0 },
            x_pt: 210.0,
            y_pt: 110.0,
            width_pt: 170.0,
            height_pt: 90.0,
            corner_radius_pt: 6.0,
            padding_pt: [10.0, 8.0, 10.0, 8.0],
            fill_color: Some(RgbaColor {
                r: 254,
                g: 249,
                b: 195,
                a: 255,
            }),
            stroke_color: Some(RgbaColor {
                r: 30,
                g: 58,
                b: 95,
                a: 255,
            }),
            stroke_width_pt: 1.0,
            has_shadow: true,
            wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 10.0 },
            vertical_align: VerticalTextAlign::Middle,
            internal_columns: ColumnLayoutSpec::single(),
            z_order: 1,
            text: "부동 발췌 상자\n2단 본문 중앙 여백 둘러싸기 검증".to_string(),
            para_runs: Vec::new(),
            char_runs: Vec::new(),
            bezier_path: None,
            tail_arrow: false,
        };
        doc.register_floating_shape(&shape).unwrap();

        let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        assert!(!scene.pages.is_empty());
        assert!(scene.block_metrics.iter().any(|b| b.column_index == 0));
        assert!(scene.block_metrics.iter().any(|b| b.column_index == 1));
        assert!(scene.pages[0]
            .primitives
            .iter()
            .any(|p| matches!(p, PagePrimitive::ColumnRule { .. })));
        assert!(scene.pages[0]
            .primitives
            .iter()
            .any(|p| matches!(p, PagePrimitive::FloatingShapeBox { .. })));

        let narrowed = scene.pages[0].lines.iter().any(|l| {
            l.y.to_f32() >= 100.0 && l.y.to_f32() <= 200.0 && l.target_width.to_f32() < 200.0
        });
        assert!(narrowed);

        for ln in &scene.pages[0].lines {
            let ly0 = ln.y.to_f32();
            let ly1 = (ln.y.0 + ln.height.0) as f32 / 64.0;
            if ly1 > 100.5 && ly0 < 209.5 {
                let lx0 = ln.x.to_f32();
                let lx1 = (ln.x.0 + ln.width.0) as f32 / 64.0;
                assert!(
                    lx1 <= 200.5 || lx0 >= 389.5,
                    "2-col line overlapped center floating box: x={}..{} y={}..{}",
                    lx0,
                    lx1,
                    ly0,
                    ly1
                );
            }
        }
        let hit = scene
            .hit_test_target(0, FpPt::from_f32(250.0), FpPt::from_f32(150.0))
            .expect("hit floating box");
        assert!(matches!(hit, HitTarget::FloatingShape { shape_id, .. } if shape_id == sh_id));
    }
}
