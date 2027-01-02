#![forbid(unsafe_code)]

//! Subpixel 4x4 POPCNT anti-aliased rasterizer, Porter-Duff blending, dirty tiles, and SSIM metrics.

mod glyph_scene;
mod paint_blend;
mod subpixel_edge;

pub use glyph_scene::RasterConfig;
#[doc(hidden)]
pub use glyph_scene::{
    compute_page_tile_digests, compute_ssim_luma_rgba, count_non_background_pixels,
    estimate_text_width_px, rasterize_svg_group_fragment, render_cell_control_widget,
    render_page_into_canvas, render_page_scene_rgba_exact_dpi, render_pages_table_direct,
    render_plain_text_run, render_raster_cell_fill, render_table_title_bar, resize_rgba_bilinear,
    synthesize_fallback_glyph_paths_px, IncrementalPageFramebuffer, RasterCellControlWidget,
    RasterCellFill,
};
#[doc(hidden)]
pub use glyph_scene::{
    compute_visual_parity_metrics, render_page_scene_rgba, render_scene_pages_png_parallel,
    PageRasterStats, VisualParityMetrics,
};
#[doc(hidden)]
pub use paint_blend::{
    blend_pixel_rgba8, blur_coverage_mask_3pass, div255_u32, expand_stroke_to_path_px, BlendMode,
    PaintShader, RasterCanvas, StrokeStylePx,
};
pub use subpixel_edge::RasterError;
#[doc(hidden)]
pub use subpixel_edge::{
    naive_point_in_poly_supersample_4x4, rasterize_path_coverage_4x4_popcnt,
    rasterize_segments_coverage_4x4_popcnt, IntRectPx, PixelCoverageMask, RasterPath2D,
    RasterVerbPx, TileDirtyBitmask64, TILE_SIZE_PX,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;
    use pgx2_drawable::{
        ColorRgba8, FillRule, GradientStop, LineCap, LineJoin, ParametricPresetSpec,
        PresetShapeKind, RectF32,
    };
    use pgx2_image::decode_png;
    use pgx2_layout::{paginate_document, LayoutConfig};
    use pgx2_model::PagesDocument;

    #[test]
    fn subpixel_4x4_popcnt_matches_naive_supersampler_on_polygons_and_evenodd_rings() {
        let budget = SecurityBudget::strict_default();
        let clip = IntRectPx::new(0, 0, 128, 128);

        let star = ParametricPresetSpec::with_star(5, 0.44)
            .build_bezier_path(RectF32::from_xywh(14.3, 12.7, 98.4, 96.2));
        let rpath = RasterPath2D::from_bezier_path_px(&star, 1.0, 0.0, 0.0);
        let segs = rpath.flatten_segments_px(0.125, true, &budget).unwrap();

        let fast = rasterize_segments_coverage_4x4_popcnt(&segs, FillRule::NonZero, clip).unwrap();
        let slow = naive_point_in_poly_supersample_4x4(&segs, FillRule::NonZero, clip);
        assert_eq!((fast.width, fast.height), (slow.width, slow.height));
        assert!(fast.non_zero_pixel_count() > 2500);

        let mut max_diff = 0i32;
        let mut exact_matches = 0usize;
        for (&a, &b) in fast.alphas.iter().zip(slow.alphas.iter()) {
            let d = (a as i32 - b as i32).abs();
            if d == 0 {
                exact_matches += 1;
            }
            max_diff = max_diff.max(d);
        }
        let match_ratio = (exact_matches as f64) / (fast.alphas.len().max(1) as f64);
        assert!(
            match_ratio > 0.992 && max_diff <= 32,
            "match_ratio={} max_diff={}",
            match_ratio,
            max_diff
        );

        let donut = ParametricPresetSpec::for_kind(PresetShapeKind::DonutRing)
            .build_bezier_path(RectF32::from_xywh(16.0, 16.0, 96.0, 96.0));
        let d_path = RasterPath2D::from_bezier_path_px(&donut, 1.0, 0.0, 0.0);
        let d_mask =
            rasterize_path_coverage_4x4_popcnt(&d_path, FillRule::EvenOdd, clip, &budget).unwrap();
        assert_eq!(d_mask.alpha_at_canvas(64, 64), 0);
        assert_eq!(d_mask.alpha_at_canvas(24, 64), 255);
    }

    #[test]
    fn gradients_strokes_drop_shadows_and_budgets_enforce_invariants() {
        let mut strict = SecurityBudget::strict_default();
        strict = strict.with_max_raster_framebuffer_pixels(10_000);
        let err = RasterCanvas::new_rgba(200, 200, 96, ColorRgba8::WHITE, &strict).unwrap_err();
        assert!(matches!(err, RasterError::Budget(b) if b.code() == "PGX2-B021"));

        let mut seg_budget = SecurityBudget::strict_default();
        seg_budget = seg_budget.with_max_raster_path_segments(4);
        let circle = RasterPath2D::circle_px(50.0, 50.0, 40.0);
        let serr = circle
            .flatten_segments_px(0.05, true, &seg_budget)
            .unwrap_err();
        assert!(matches!(serr, RasterError::Budget(b) if b.code() == "PGX2-B022"));

        let budget = SecurityBudget::strict_default();
        let mut canvas = RasterCanvas::new_rgba(160, 120, 96, ColorRgba8::WHITE, &budget).unwrap();
        let box_path = RasterPath2D::rounded_rect_px(20.0, 18.0, 110.0, 74.0, 12.0);
        let grad = PaintShader::linear_in_rect(
            RectF32::from_xywh(20.0, 18.0, 110.0, 74.0),
            45.0,
            &[
                GradientStop::new(0.0, ColorRgba8::rgb(37, 99, 235)),
                GradientStop::new(1.0, ColorRgba8::rgb(16, 185, 129)),
            ],
            1.0,
        );
        canvas
            .fill_path(
                &box_path,
                FillRule::NonZero,
                &grad,
                BlendMode::SrcOver,
                &budget,
            )
            .unwrap();
        let mut st = StrokeStylePx::solid(3.0);
        st.cap = LineCap::Round;
        st.join = LineJoin::Round;
        st.dash_segments_px = vec![8.0, 5.0];
        canvas
            .stroke_path(
                &box_path,
                &st,
                &PaintShader::Solid(ColorRgba8::SLATE_900),
                BlendMode::SrcOver,
                &budget,
            )
            .unwrap();

        let img = canvas.into_raster_image().unwrap();
        assert!(count_non_background_pixels(&img, ColorRgba8::WHITE, 4) > 7000);
        assert_ne!(img.pixel_rgba(35, 35), img.pixel_rgba(115, 78));
    }

    #[test]
    fn incremental_tile_dirty_bitmask_equals_full_page_render_and_parallel_png_encodes() {
        let text = (0..18)
            .map(|i| {
                format!(
                    "{}번 문단: 한글과 English 12345 서브픽셀 POPCNT 안티앨리어싱 타일 증분 렌더링 검증.",
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
        let scene_a = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();

        let budget = SecurityBudget::strict_default();
        let cfg = RasterConfig {
            dpi: 96,
            force_procedural_glyphs: true,
            ..RasterConfig::default()
        };
        let (mut inc, init_stats) =
            IncrementalPageFramebuffer::new_for_page(&scene_a.pages[0], &cfg, &budget).unwrap();
        assert!(init_stats.total_tiles >= 180);

        let mut snap = doc.read_body_snapshot().unwrap();
        snap.text = snap.text.replacen("1번 문단", "1번 수정됨", 1);
        doc.write_body_snapshot(&snap).unwrap();
        let scene_b = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();

        let inc_stats = inc
            .update_page_incremental(&scene_b.pages[0], &cfg, &budget)
            .unwrap();
        assert!(
            inc_stats.dirty_tiles_rendered > 0
                && inc_stats.dirty_tiles_rendered < inc_stats.total_tiles / 3,
            "expected localized dirty tiles, got {}/{}",
            inc_stats.dirty_tiles_rendered,
            inc_stats.total_tiles
        );

        let inc_img = inc.snapshot_image().unwrap();
        let (full_img, _) = render_page_scene_rgba(&scene_b.pages[0], &cfg, &budget).unwrap();
        assert_eq!(inc_img.rgba, full_img.rgba);
        assert!((compute_ssim_luma_rgba(&inc_img, &full_img) - 1.0).abs() < 1.0e-9);

        let png_batch = render_scene_pages_png_parallel(&scene_b, &cfg, &budget).unwrap();
        assert_eq!(png_batch.len(), scene_b.pages.len());
        let decoded = decode_png(&png_batch[0].0, &budget).unwrap();
        assert_eq!(decoded.rgba, full_img.rgba);

        let (exact_img, exact_stats) =
            render_page_scene_rgba_exact_dpi(&scene_b.pages[0], 87.574, &cfg, &budget).unwrap();
        assert_eq!(exact_img.width, 724);
        assert_eq!(exact_img.height, 1024);
        assert!(exact_stats.dirty_tiles_rendered > 0);
    }

    #[test]
    fn analytic_256_level_coverage_exact_area_and_distinct_ramp_levels() {
        let budget = SecurityBudget::strict_default();
        let clip = IntRectPx::new(0, 0, 128, 128);

        let frac_rect = RasterPath2D::rect_px(10.25, 5.5, 10.5, 9.5);
        let mask = subpixel_edge::rasterize_path_coverage_analytic(
            &frac_rect,
            FillRule::NonZero,
            clip,
            &budget,
        )
        .unwrap();
        assert_eq!(mask.alpha_at_canvas(9, 5), 0);
        assert_eq!(mask.alpha_at_canvas(10, 5), 96);
        assert_eq!(mask.alpha_at_canvas(15, 5), 128);
        assert_eq!(mask.alpha_at_canvas(15, 10), 255);
        assert_eq!(mask.alpha_at_canvas(20, 10), 191);
        assert_eq!(mask.alpha_at_canvas(21, 10), 0);

        let circle = RasterPath2D::circle_px(64.3, 64.7, 41.2);
        let cmask = subpixel_edge::rasterize_path_coverage_analytic(
            &circle,
            FillRule::NonZero,
            clip,
            &budget,
        )
        .unwrap();
        let mut seen = [false; 256];
        for &a in &cmask.alphas {
            seen[a as usize] = true;
        }
        let mid_levels = seen[1..255].iter().filter(|&&v| v).count();
        assert!(
            mid_levels > 40,
            "expected true 256-level analytic AA (>40 distinct partial levels), got {}",
            mid_levels
        );

        let donut = ParametricPresetSpec::for_kind(PresetShapeKind::DonutRing)
            .build_bezier_path(RectF32::from_xywh(16.0, 16.0, 96.0, 96.0));
        let dpath = RasterPath2D::from_bezier_path_px(&donut, 1.0, 0.0, 0.0);
        let dmask = subpixel_edge::rasterize_path_coverage_analytic(
            &dpath,
            FillRule::EvenOdd,
            clip,
            &budget,
        )
        .unwrap();
        assert_eq!(dmask.alpha_at_canvas(64, 64), 0);
        assert_eq!(dmask.alpha_at_canvas(24, 64), 255);
    }

    #[test]
    fn gamma_text_blending_and_synthetic_bold_dilation_invariants() {
        let budget = SecurityBudget::strict_default();

        let mut dark_on_white = [255u8, 255, 255, 255];
        paint_blend::blend_pixel_gamma_rgba8(
            &mut dark_on_white,
            [0, 0, 0, 255],
            128,
            BlendMode::SrcOver,
            255,
        );
        assert!(
            (96..=128).contains(&dark_on_white[0]),
            "dark-on-white 50% coverage with optical stem darkening should reinforce stems, got {:?}",
            dark_on_white
        );

        let mut dark_unweighted = [255u8, 255, 255, 255];
        paint_blend::blend_pixel_gamma_rgba8(
            &mut dark_unweighted,
            [0, 0, 0, 255],
            128,
            BlendMode::SrcOver,
            0,
        );
        assert!(
            dark_unweighted[0] > dark_on_white[0] && dark_unweighted[0] > 150,
            "stem_scale=0 should remain pure linear-light gamma blend, got {:?}",
            dark_unweighted
        );

        let mut white_on_dark = [0u8, 0, 0, 255];
        paint_blend::blend_pixel_gamma_rgba8(
            &mut white_on_dark,
            [255, 255, 255, 255],
            128,
            BlendMode::SrcOver,
            255,
        );
        assert!(
            white_on_dark[0] > 140,
            "white-on-dark 50% coverage should brighten in linear light, got {:?}",
            white_on_dark
        );

        let pulse = [0u8, 0, 255, 0, 0];
        let mut smoothed = [0u8; 5];
        subpixel_edge::smooth_coverage_row_symmetric(&pulse, &mut smoothed, 0.25);
        assert_eq!(smoothed[0], 0);
        assert_eq!(smoothed[2], 255);
        assert_eq!(smoothed[1], smoothed[3]);
        assert!((60..=68).contains(&smoothed[1]), "got {:?}", smoothed);
        assert_eq!(smoothed[4], 0);

        let src_row = [0u8, 0, 255, 0, 0, 0];
        let mut dst_row = [0u8; 6];
        subpixel_edge::dilate_coverage_row_horizontal(&src_row, &mut dst_row, 0.5);
        assert_eq!(dst_row[1], 0);
        assert_eq!(dst_row[2], 255);
        assert!(dst_row[3] >= 120 && dst_row[3] <= 136);
        assert_eq!(dst_row[4], 0);

        let stem = RasterPath2D::rect_px(10.0, 10.0, 2.0, 20.0);
        let mut c_reg = RasterCanvas::new_rgba(40, 40, 96, ColorRgba8::WHITE, &budget).unwrap();
        let mut c_bold = RasterCanvas::new_rgba(40, 40, 96, ColorRgba8::WHITE, &budget).unwrap();
        c_reg
            .fill_text_path(
                &stem,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::BLACK),
                BlendMode::SrcOver,
                0.0,
                &budget,
            )
            .unwrap();
        c_bold
            .fill_text_path(
                &stem,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::BLACK),
                BlendMode::SrcOver,
                1.0,
                &budget,
            )
            .unwrap();
        let reg_ink =
            count_non_background_pixels(&c_reg.into_raster_image().unwrap(), ColorRgba8::WHITE, 4);
        let bold_ink =
            count_non_background_pixels(&c_bold.into_raster_image().unwrap(), ColorRgba8::WHITE, 4);
        assert!(
            bold_ink > reg_ink,
            "bold_ink={} reg_ink={}",
            bold_ink,
            reg_ink
        );
    }

    #[test]
    fn area_box_downsampling_prevents_checkerboard_aliasing_and_alpha_fringe() {
        let budget = SecurityBudget::strict_default();
        let mut checker = vec![0u8; 64 * 64 * 4];
        for y in 0..64usize {
            for x in 0..64usize {
                let v = if (x + y) % 2 == 0 { 0u8 } else { 255u8 };
                let idx = (y * 64 + x) * 4;
                checker[idx] = v;
                checker[idx + 1] = v;
                checker[idx + 2] = v;
                checker[idx + 3] = 255;
            }
        }
        let src_img = pgx2_image::RasterImage::new_rgba(64, 64, checker).unwrap();
        let mut canvas = RasterCanvas::new_rgba(32, 32, 96, ColorRgba8::WHITE, &budget).unwrap();
        canvas.blit_rgba_image(
            &src_img,
            RectF32::from_xywh(0.0, 0.0, 16.0, 16.0),
            None,
            pgx2_drawable::ImageFillTechnique::Stretch,
            1.0,
            None,
        );
        let out = canvas.into_raster_image().unwrap();
        let mid = out.pixel_rgba(8, 8);
        assert!(
            (120..=136).contains(&mid[0]) && mid[0] == mid[1] && mid[1] == mid[2],
            "area-box downsampled checkerboard should average near 128, got {:?}",
            mid
        );

        let mut half_alpha = vec![0u8; 32 * 32 * 4];
        for y in 0..32usize {
            for x in 0..16usize {
                let idx = (y * 32 + x) * 4;
                half_alpha[idx..idx + 4].copy_from_slice(&[255, 220, 0, 255]);
            }
        }
        let alpha_img = pgx2_image::RasterImage::new_rgba(32, 32, half_alpha).unwrap();
        let mut c2 = RasterCanvas::new_rgba(16, 16, 96, ColorRgba8::WHITE, &budget).unwrap();
        c2.blit_rgba_image(
            &alpha_img,
            RectF32::from_xywh(0.0, 0.0, 8.0, 8.0),
            None,
            pgx2_drawable::ImageFillTechnique::Stretch,
            1.0,
            None,
        );
        let out2 = c2.into_raster_image().unwrap();
        let px_left = out2.pixel_rgba(1, 4);
        assert_eq!(px_left, [255, 220, 0, 255]);
        let px_right = out2.pixel_rgba(6, 4);
        assert_eq!(px_right, [255, 255, 255, 255]);
    }

    #[test]
    fn bezier_parser_supports_relative_commands_and_preserves_open_polylines() {
        let (rel_path, rel_open, _) = glyph_scene::parse_pages_bezier_to_raster_path(
            "M10,20 l15,0 v10 h-15 z",
            0.0,
            0.0,
            1.0,
        )
        .unwrap();
        assert!(!rel_open);
        assert!(rel_path.verbs.len() >= 5);

        let (_, multi_open, first_seg) = glyph_scene::parse_pages_bezier_to_raster_path(
            "M 0 0 L 20 0 L 20 15 L 45 15 L 45 30",
            5.0,
            5.0,
            1.0,
        )
        .unwrap();
        assert!(multi_open, "4-segment open polyline must remain open");
        assert_eq!(first_seg, Some((5.0, 5.0, 25.0, 5.0)));

        let (quad_path, quad_open, _) = glyph_scene::parse_pages_bezier_to_raster_path(
            "m 0 0 q 10 20 20 0 c 5 -10 15 -10 20 0",
            0.0,
            0.0,
            1.0,
        )
        .unwrap();
        assert!(quad_open);
        assert!(quad_path.verbs.len() >= 3);
    }

    #[test]
    fn tab_stops_advance_pen_x_without_overlapping() {
        let budget = SecurityBudget::strict_default();
        let mut doc = PagesDocument::new_blank_korean_a4("Left\tRight").unwrap();
        let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        let mut c_tab = RasterCanvas::new_rgba(400, 120, 96, ColorRgba8::WHITE, &budget).unwrap();
        let mut c_notab = RasterCanvas::new_rgba(400, 120, 96, ColorRgba8::WHITE, &budget).unwrap();
        render_plain_text_run(
            &mut c_tab,
            &scene.pages[0],
            "Left\tRight",
            20.0,
            60.0,
            14.0,
            false,
            false,
            ColorRgba8::BLACK,
            true,
            &budget,
        )
        .unwrap();
        render_plain_text_run(
            &mut c_notab,
            &scene.pages[0],
            "LeftRight",
            20.0,
            60.0,
            14.0,
            false,
            false,
            ColorRgba8::BLACK,
            true,
            &budget,
        )
        .unwrap();
        assert_ne!(
            c_tab.rgba, c_notab.rgba,
            "tab character must advance to a tab stop rather than collapsing to zero width"
        );
    }

    #[test]
    fn baseline_snapping_and_low_dpi_optical_calibration_invariants() {
        let budget = SecurityBudget::strict_default();

        let s_low = glyph_scene::snap_baseline_px(91.24, 14.0, 1.333);
        let s_high = glyph_scene::snap_baseline_px(91.76, 14.0, 1.333);
        assert!(
            s_low > 91.0 && s_low < 91.20,
            "expected damped snap toward 91.0, got {}",
            s_low
        );
        assert!(
            s_high > 91.80 && s_high < 92.0,
            "expected damped snap toward 92.0, got {}",
            s_high
        );
        assert!((glyph_scene::snap_baseline_px(91.50, 14.0, 1.333) - 91.5).abs() < 1.0e-6);
        assert!((glyph_scene::snap_baseline_px(91.00, 14.0, 1.333) - 91.0).abs() < 1.0e-6);
        assert!((glyph_scene::snap_baseline_px(91.24, 6.0, 1.333) - 91.24).abs() < 1.0e-6);
        assert!((glyph_scene::snap_baseline_px(91.24, 12.0, 0.608) - 91.24).abs() < 1.0e-6);

        let mut prev = glyph_scene::snap_baseline_px(50.0, 14.0, 1.333);
        for step in 1..=100 {
            let y = 50.0 + (step as f32) * 0.01;
            let cur = glyph_scene::snap_baseline_px(y, 14.0, 1.333);
            assert!(
                cur >= prev - 1.0e-6,
                "snap_baseline_px must be monotonic: y={} cur={} prev={}",
                y,
                cur,
                prev
            );
            prev = cur;
        }

        let thin_stem = RasterPath2D::rect_px(10.25, 10.0, 0.5, 10.0);
        let mut c_tiny = RasterCanvas::new_rgba(32, 32, 96, ColorRgba8::WHITE, &budget).unwrap();
        let mut c_body = RasterCanvas::new_rgba(32, 32, 96, ColorRgba8::WHITE, &budget).unwrap();
        let mut c_head = RasterCanvas::new_rgba(32, 32, 96, ColorRgba8::WHITE, &budget).unwrap();
        c_tiny
            .fill_text_path_sized(
                &thin_stem,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::BLACK),
                BlendMode::SrcOver,
                0.0,
                5.5,
                &budget,
            )
            .unwrap();
        c_body
            .fill_text_path_sized(
                &thin_stem,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::BLACK),
                BlendMode::SrcOver,
                0.0,
                12.0,
                &budget,
            )
            .unwrap();
        c_head
            .fill_text_path_sized(
                &thin_stem,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::BLACK),
                BlendMode::SrcOver,
                0.0,
                22.0,
                &budget,
            )
            .unwrap();

        let sum_ink = |rgba: &[u8]| -> u64 {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .map(|px| (255u64).saturating_sub(px[0] as u64))
                .sum()
        };
        let tiny_ink = sum_ink(&c_tiny.rgba);
        let body_ink = sum_ink(&c_body.rgba);
        let head_ink = sum_ink(&c_head.rgba);
        assert!(tiny_ink > 0 && body_ink > 0 && head_ink > 0);
        assert!(
            tiny_ink < body_ink,
            "low-DPI <7.5px stem ink ({}) must stay attenuated below body size ({})",
            tiny_ink,
            body_ink
        );
        assert!(
            head_ink < body_ink,
            "heading >14.5px stem ink ({}) should taper smoothly below body peak ({})",
            head_ink,
            body_ink
        );
    }
}
