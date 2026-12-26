#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-raster`: 4x4 POPCNT scanline coverage, Porter-Duff blending,
//! 3-pass Gaussian shadow blur, tile dirty bitmasks, incremental framebuffer, SSIM, and PNG output.

use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    ColorRgba8, FillRule, GradientStop, LineCap, LineJoin, ParametricPresetSpec, PointF32,
    PresetShapeKind, RectF32,
};
use pgx2_image::{decode_png, RasterImage};
use pgx2_layout::{paginate_document, LayoutConfig};
use pgx2_model::PagesDocument;
use pgx2_raster::*;

#[test]
fn blend_pixel_covers_all_porter_duff_and_separable_modes() {
    let base = [200u8, 100, 50, 255];
    let src = [40u8, 180, 220, 128];
    for mode in [
        BlendMode::SrcOver,
        BlendMode::Src,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Darken,
        BlendMode::Lighten,
    ] {
        let mut dst = base;
        blend_pixel_rgba8(&mut dst, src, 255, mode);
        assert_ne!(dst, base);
    }
    assert_eq!(div255_u32(255 * 255), 255);
    assert_eq!(div255_u32(0), 0);
    assert_eq!(div255_u32(128 * 255), 128);
}

#[test]
fn tile_dirty_bitmask64_tracks_and_iterates_dirty_tiles() {
    let mut mask = TileDirtyBitmask64::new_clean(256, 192);
    assert_eq!(mask.dirty_tile_count(), 0);
    mask.mark_tile_dirty(0, 0);
    mask.mark_tile_dirty(3, 2);
    mask.mark_rect_px_dirty(IntRectPx::new(
        TILE_SIZE_PX as i32,
        0,
        TILE_SIZE_PX as i32 + 10,
        10,
    ));
    assert!(mask.dirty_tile_count() >= 3);
    assert!(mask.total_tiles() >= 12);
    let b0 = mask.tile_bounds_px(0);
    assert_eq!(b0.x0, 0);
    mask.clear_dirty();
    assert_eq!(mask.dirty_tile_count(), 0);
}

#[test]
fn blur_coverage_mask_3pass_softens_hard_square_edges() {
    let mut mask = PixelCoverageMask {
        x0: 0,
        y0: 0,
        width: 48,
        height: 48,
        alphas: vec![0u8; 48 * 48],
    };
    for y in 16..32 {
        for x in 16..32 {
            mask.alphas[y * 48 + x] = 255;
        }
    }
    let blurred = blur_coverage_mask_3pass(&mask, 3, IntRectPx::new(0, 0, 48, 48));
    assert_eq!((blurred.width, blurred.height), (48, 48));
    let halo = blurred.alphas[14 * 48 + 24];
    let center = blurred.alphas[24 * 48 + 24];
    assert!(halo > 0 && halo < center, "halo={} center={}", halo, center);
}

#[test]
fn stroke_expansion_and_canvas_primitives_render_non_background_ink() {
    let budget = SecurityBudget::strict_default();
    let mut canvas = RasterCanvas::new_rgba(128, 128, 96, ColorRgba8::WHITE, &budget).unwrap();
    let circle = RasterPath2D::circle_px(64.0, 64.0, 40.0);
    let mut st = StrokeStylePx::solid(4.0);
    st.cap = LineCap::Round;
    st.join = LineJoin::Round;
    let expanded = expand_stroke_to_path_px(&circle, &st, &budget).unwrap();
    assert!(!expanded.verbs.is_empty());

    let radial = PaintShader::radial_in_rect(
        RectF32::from_xywh(24.0, 24.0, 80.0, 80.0),
        PointF32::new(0.5, 0.5),
        PointF32::new(0.5, 0.5),
        1.0,
        &[
            GradientStop::new(0.0, ColorRgba8::rgb(239, 68, 68)),
            GradientStop::new(1.0, ColorRgba8::rgb(59, 130, 246)),
        ],
        1.0,
    );
    canvas
        .fill_path(
            &circle,
            FillRule::NonZero,
            &radial,
            BlendMode::SrcOver,
            &budget,
        )
        .unwrap();
    canvas
        .stroke_path(
            &circle,
            &st,
            &PaintShader::Solid(ColorRgba8::BLACK),
            BlendMode::SrcOver,
            &budget,
        )
        .unwrap();
    let img = RasterImage::new_rgba(128, 128, canvas.rgba.clone()).unwrap();
    let non_bg = count_non_background_pixels(&img, ColorRgba8::WHITE, 4);
    assert!(non_bg > 4000);
}

#[test]
fn render_page_scene_rgba_is_deterministic_and_incremental_matches_full() {
    let budget = SecurityBudget::strict_default();
    let mut doc_a = PagesDocument::new_blank_korean_a4("Line A\nLine B\nLine C").unwrap();
    let mut doc_b = PagesDocument::new_blank_korean_a4("Line A\nLine B modified!\nLine C").unwrap();
    let scene_a = paginate_document(&mut doc_a, &LayoutConfig::default()).unwrap();
    let scene_b = paginate_document(&mut doc_b, &LayoutConfig::default()).unwrap();

    let cfg = RasterConfig::default();
    let (img1, stats1) = render_page_scene_rgba(&scene_a.pages[0], &cfg, &budget).unwrap();
    let (img2, _) = render_page_scene_rgba(&scene_a.pages[0], &cfg, &budget).unwrap();
    assert_eq!(img1.rgba, img2.rgba);
    assert!(stats1.width_px > 400 && stats1.height_px > 600);

    let (mut fb, _) =
        IncrementalPageFramebuffer::new_for_page(&scene_a.pages[0], &cfg, &budget).unwrap();
    let _ = fb
        .update_page_incremental(&scene_a.pages[0], &cfg, &budget)
        .unwrap();
    assert_eq!(fb.snapshot_image().unwrap().rgba, img1.rgba);

    let (full_b, _) = render_page_scene_rgba(&scene_b.pages[0], &cfg, &budget).unwrap();
    let inc_stats = fb
        .update_page_incremental(&scene_b.pages[0], &cfg, &budget)
        .unwrap();
    assert_eq!(fb.snapshot_image().unwrap().rgba, full_b.rgba);
    assert!(inc_stats.dirty_tiles_rendered < inc_stats.total_tiles);
}

#[test]
fn visual_parity_metrics_and_ssim_detect_identity_and_differences() {
    let mut a_buf = vec![255u8; 64 * 64 * 4];
    let mut b_buf = a_buf.clone();
    for y in 16..48 {
        for x in 16..48 {
            let i = (y * 64 + x) * 4;
            a_buf[i..i + 4].copy_from_slice(&[20, 40, 60, 255]);
            b_buf[i..i + 4].copy_from_slice(&[20, 40, 60, 255]);
        }
    }
    let a = RasterImage::new_rgba(64, 64, a_buf).unwrap();
    let b_same = RasterImage::new_rgba(64, 64, b_buf.clone()).unwrap();
    let ssim_same = compute_ssim_luma_rgba(&a, &b_same);
    assert!((ssim_same - 1.0).abs() < 1e-6);
    let m_same = compute_visual_parity_metrics(&a, &b_same);
    assert!(m_same.mae_rgb < 1e-6);
    assert!(m_same.ink_iou > 0.99);

    for y in 16..48 {
        for x in 16..48 {
            let i = (y * 64 + x) * 4;
            b_buf[i..i + 4].copy_from_slice(&[240, 240, 240, 255]);
        }
    }
    let b_diff = RasterImage::new_rgba(64, 64, b_buf).unwrap();
    let m_diff = compute_visual_parity_metrics(&a, &b_diff);
    assert!(m_diff.mae_rgb > 10.0);
    assert!(compute_ssim_luma_rgba(&a, &b_diff) < 0.9);
}

#[test]
fn resize_rgba_bilinear_and_svg_fragment_and_parallel_png_render() {
    let budget = SecurityBudget::strict_default();
    let src = RasterImage::new_rgba(16, 16, vec![100u8; 16 * 16 * 4]).unwrap();
    let resized = resize_rgba_bilinear(&src, 8, 8);
    assert_eq!((resized.width, resized.height), (8, 8));

    let mut doc = PagesDocument::new_blank_korean_a4("Parallel PNG render test").unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let mut canvas = RasterCanvas::new_rgba(120, 80, 96, ColorRgba8::WHITE, &budget).unwrap();
    rasterize_svg_group_fragment(
        &mut canvas,
        &scene.pages[0],
        "<g><rect x=\"10\" y=\"10\" width=\"40\" height=\"25\" fill=\"#2563eb\"/></g>",
        0.0,
        0.0,
        1.0,
        false,
        &budget,
    )
    .unwrap();
    let cimg = RasterImage::new_rgba(120, 80, canvas.rgba.clone()).unwrap();
    assert!(count_non_background_pixels(&cimg, ColorRgba8::WHITE, 4) > 500);

    let pngs = render_scene_pages_png_parallel(&scene, &RasterConfig::default(), &budget).unwrap();
    assert_eq!(pngs.len(), 1);
    let dec = decode_png(&pngs[0].0, &budget).unwrap();
    assert!(dec.width > 400 && dec.height > 600);
}

#[test]
fn fallback_glyph_synthesis_and_tile_digest_determinism() {
    let (fill_p, stroke_p) = synthesize_fallback_glyph_paths_px('H', 10.0, 30.0, 9.0, 14.0, false);
    assert!(!fill_p.verbs.is_empty() || !stroke_p.verbs.is_empty());
    assert!(estimate_text_width_px("Hello World", 12.0) > 30.0);

    let mut doc = PagesDocument::new_blank_korean_a4("Digest check").unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let grid = TileDirtyBitmask64::new_clean(800, 1120);
    let d1 = compute_page_tile_digests(&scene.pages[0], &grid, 96);
    let d2 = compute_page_tile_digests(&scene.pages[0], &grid, 96);
    assert_eq!(d1, d2);
    assert!(!d1.is_empty());

    let shape = ParametricPresetSpec::for_kind(PresetShapeKind::Triangle)
        .build_bezier_path(RectF32::from_xywh(10.0, 10.0, 60.0, 60.0));
    let rp = RasterPath2D::from_bezier_path_px(&shape, 1.0, 0.0, 0.0);
    let cov = rasterize_path_coverage_4x4_popcnt(
        &rp,
        FillRule::NonZero,
        IntRectPx::new(0, 0, 80, 80),
        &SecurityBudget::strict_default(),
    )
    .unwrap();
    assert!(cov.non_zero_pixel_count() > 1000);
}

#[test]
fn isolated_font_registry_blocks_host_system_emoji_leakage() {
    let budget = SecurityBudget::strict_default();
    let isolated_reg = pgx2_font::FontRegistry::new();
    assert!(!isolated_reg.allows_system_emoji());
    let sys_reg = pgx2_font::FontRegistry::shared_system_defaults();
    assert!(sys_reg.allows_system_emoji());

    let mut doc = PagesDocument::new_blank_korean_a4("😀 🎉 Bold word here.").unwrap();
    let cfg_isolated = LayoutConfig {
        font_registry: Some(isolated_reg),
        ..LayoutConfig::default()
    };
    let scene_iso = paginate_document(&mut doc, &cfg_isolated).unwrap();
    let rcfg = RasterConfig::default();
    let pngs_iso_a = render_scene_pages_png_parallel(&scene_iso, &rcfg, &budget).unwrap();
    let pngs_iso_b = render_scene_pages_png_parallel(&scene_iso, &rcfg, &budget).unwrap();
    assert_eq!(pngs_iso_a[0].0, pngs_iso_b[0].0);

    let cfg_sys = LayoutConfig::with_system_fonts();
    let scene_sys = paginate_document(&mut doc, &cfg_sys).unwrap();
    let pngs_sys = render_scene_pages_png_parallel(&scene_sys, &rcfg, &budget).unwrap();
    let dec_iso = decode_png(&pngs_iso_a[0].0, &budget).unwrap();
    let dec_sys = decode_png(&pngs_sys[0].0, &budget).unwrap();
    assert_eq!(
        (dec_iso.width, dec_iso.height),
        (dec_sys.width, dec_sys.height)
    );
}
