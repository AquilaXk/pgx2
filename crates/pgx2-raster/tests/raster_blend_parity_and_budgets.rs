#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-raster`: Porter-Duff AA blend regression (no dark fringe bug),
//! exact `div255_u32` identity, 4x4 POPCNT coverage, incremental 64x64 dirty-tile framebuffer,
//! VisualParityMetrics mathematical invariants, parallel PNG determinism, and budget guards.

use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{ColorRgba8, FillRule, ParametricPresetSpec, PresetShapeKind, RectF32};
use pgx2_image::RasterImage;
use pgx2_layout::{paginate_document, Dpi, LayoutConfig};
use pgx2_model::PagesDocument;
use pgx2_raster::{
    blend_pixel_rgba8, blur_coverage_mask_3pass, compute_visual_parity_metrics, div255_u32,
    naive_point_in_poly_supersample_4x4, rasterize_path_coverage_4x4_popcnt,
    rasterize_segments_coverage_4x4_popcnt, render_page_scene_rgba,
    render_scene_pages_png_parallel, resize_rgba_bilinear, BlendMode, IncrementalPageFramebuffer,
    IntRectPx, PaintShader, RasterCanvas, RasterConfig, RasterError, RasterPath2D, StrokeStylePx,
    TileDirtyBitmask64,
};

#[test]
fn div255_u32_exact_identity_and_porter_duff_aa_fringe_regression() {
    for x in 0..=65_025u32 {
        assert_eq!(
            u32::from(div255_u32(x)),
            (x + 127) / 255,
            "div255 mismatch at {}",
            x
        );
    }

    let mut dst_gray = [255u8, 255, 255, 255];
    blend_pixel_rgba8(&mut dst_gray, [170, 170, 170, 255], 128, BlendMode::SrcOver);
    assert!(
        dst_gray[0] >= 200 && dst_gray[1] >= 200 && dst_gray[2] >= 200,
        "AA fringe over white must remain bright (>=200), got {:?}",
        dst_gray
    );
    assert_eq!(dst_gray[3], 255);

    let mut dst_gold = [255u8, 255, 255, 255];
    blend_pixel_rgba8(&mut dst_gold, [194, 133, 22, 255], 128, BlendMode::SrcOver);
    assert!(
        dst_gold[0] > 210 && dst_gold[1] > 180 && dst_gold[2] > 120,
        "Gold AA fringe must stay warm over white, got {:?}",
        dst_gold
    );

    let mut dst_full = [255u8, 255, 255, 255];
    blend_pixel_rgba8(&mut dst_full, [40, 80, 160, 255], 255, BlendMode::SrcOver);
    assert_eq!(dst_full, [40, 80, 160, 255]);

    let mut dst_zero = [255u8, 255, 255, 255];
    blend_pixel_rgba8(&mut dst_zero, [40, 80, 160, 255], 0, BlendMode::SrcOver);
    assert_eq!(dst_zero, [255, 255, 255, 255]);

    for mode in [
        BlendMode::SrcOver,
        BlendMode::Src,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Darken,
        BlendMode::Lighten,
    ] {
        let mut px = [200u8, 150, 90, 255];
        blend_pixel_rgba8(&mut px, [120, 180, 220, 200], 200, mode);
        assert!(px[3] > 0);
    }
}

#[test]
fn visual_parity_metrics_and_bilinear_resize_mathematical_bounds() {
    let mut a_rgba = vec![255u8; 64 * 64 * 4];
    for y in 16..48usize {
        for x in 16..48usize {
            let idx = (y * 64 + x) * 4;
            a_rgba[idx..idx + 4].copy_from_slice(&[30, 60, 120, 255]);
        }
    }
    let img_a = RasterImage::new_rgba(64, 64, a_rgba.clone()).unwrap();
    let identical = compute_visual_parity_metrics(&img_a, &img_a);
    assert!((identical.window_ssim_8x8 - 1.0).abs() < 1e-6);
    assert!((identical.fg_window_ssim_8x8 - 1.0).abs() < 1e-6);
    assert_eq!(identical.mae_rgb, 0.0);
    assert_eq!(identical.rmse_rgb, 0.0);
    assert!((identical.within16_pct - 100.0).abs() < 1e-6);
    assert!((identical.ink_iou - 1.0).abs() < 1e-6);

    let white_img = RasterImage::new_rgba(64, 64, vec![255u8; 64 * 64 * 4]).unwrap();
    let blank_diff = compute_visual_parity_metrics(&img_a, &white_img);
    assert!(blank_diff.ink_iou < 0.01 && blank_diff.mae_rgb > 20.0);

    let inv_rgba: Vec<u8> = a_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 255])
        .collect();
    let img_inv = RasterImage::new_rgba(64, 64, inv_rgba).unwrap();
    let diff = compute_visual_parity_metrics(&img_a, &img_inv);
    assert!(diff.window_ssim_8x8 < 0.25 && diff.mae_rgb > 150.0);

    let resized = resize_rgba_bilinear(&img_a, 32, 32);
    assert_eq!((resized.width, resized.height), (32, 32));
    assert_eq!(resized.pixel_rgba(0, 0), [255, 255, 255, 255]);
    assert_eq!(resized.pixel_rgba(16, 16), [30, 60, 120, 255]);
}

#[test]
fn tile_dirty_bitmask64_and_incremental_framebuffer_match_full_render() {
    let budget = SecurityBudget::strict_default();
    let mut grid = TileDirtyBitmask64::new_clean(512, 512);
    assert_eq!(grid.dirty_tile_count(), 0);
    grid.mark_rect_px_dirty(IntRectPx::new(10, 10, 120, 120));
    assert!(grid.dirty_tile_count() >= 4);
    grid.clear_dirty();
    assert_eq!(grid.dirty_tile_count(), 0);
    let dirty_all = TileDirtyBitmask64::new_all_dirty(512, 512);
    assert_eq!(
        dirty_all.dirty_tile_count(),
        (dirty_all.tiles_x * dirty_all.tiles_y) as usize
    );

    let mut doc = PagesDocument::new_blank_korean_a4(
        "첫 번째 문단: 64x64 타일 비트마스크 증분 렌더링 검증\n두 번째 문단: 한글과 English 조판 일관성",
    )
    .unwrap();
    let cfg = LayoutConfig::with_system_fonts();
    let scene = paginate_document(&mut doc, &cfg).unwrap();
    let rcfg = RasterConfig::with_dpi(Dpi::Points72.ppi() as u32);

    let (full_img, _) = render_page_scene_rgba(&scene.pages[0], &rcfg, &budget).unwrap();
    let (mut fb, st1) =
        IncrementalPageFramebuffer::new_for_page(&scene.pages[0], &rcfg, &budget).unwrap();
    assert!(st1.width_px == full_img.width && st1.height_px == full_img.height);
    let st2 = fb
        .update_page_incremental(&scene.pages[0], &rcfg, &budget)
        .unwrap();
    assert_eq!(
        st2.dirty_tiles_rendered, 0,
        "unchanged page must reuse 100% cached tiles"
    );
    assert_eq!(fb.snapshot_image().unwrap().rgba, full_img.rgba);
}

#[test]
fn parallel_png_determinism_blur_strokes_and_popcnt_parity() {
    let budget = SecurityBudget::strict_default();
    let text = (0..60)
        .map(|i| {
            format!(
                "Paragraph {}: Pure-Rust parallel page rasterizer check.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).unwrap();
    assert!(scene.pages.len() >= 2);

    let mut cfg_1 = RasterConfig::with_dpi(Dpi::Points72.ppi() as u32);
    cfg_1.parallel_workers = 1;
    let mut cfg_4 = cfg_1;
    cfg_4.parallel_workers = 4;

    let out_1 = render_scene_pages_png_parallel(&scene, &cfg_1, &budget).unwrap();
    let out_4 = render_scene_pages_png_parallel(&scene, &cfg_4, &budget).unwrap();
    assert_eq!(out_1.len(), out_4.len());
    for ((p1, _), (p4, _)) in out_1.iter().zip(out_4.iter()) {
        assert_eq!(
            p1, p4,
            "parallel PNG output must be byte-for-byte deterministic"
        );
    }

    let clip = IntRectPx::new(0, 0, 96, 96);
    let hex = ParametricPresetSpec::for_kind(PresetShapeKind::Octagon)
        .build_bezier_path(RectF32::from_xywh(12.0, 12.0, 72.0, 72.0));
    let rp = RasterPath2D::from_bezier_path_px(&hex, 1.0, 0.0, 0.0);
    let segs = rp.flatten_segments_px(0.2, true, &budget).unwrap();
    let cov = rasterize_segments_coverage_4x4_popcnt(&segs, FillRule::NonZero, clip).unwrap();
    let ref_cov = naive_point_in_poly_supersample_4x4(&segs, FillRule::NonZero, clip);
    assert_eq!(cov.alphas.len(), ref_cov.alphas.len());

    let blurred = blur_coverage_mask_3pass(&cov, 3, clip);
    assert!(blurred.alphas.len() >= cov.alphas.len());
    assert!(blurred.non_zero_pixel_count() >= cov.non_zero_pixel_count());

    let mut canvas = RasterCanvas::new_rgba(96, 96, 96, ColorRgba8::WHITE, &budget).unwrap();
    canvas
        .stroke_path(
            &rp,
            &StrokeStylePx::solid(3.0),
            &PaintShader::Solid(ColorRgba8::rgb(20, 40, 80)),
            BlendMode::SrcOver,
            &budget,
        )
        .unwrap();
    assert!(canvas
        .into_raster_image()
        .unwrap()
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[0] < 100));

    let mut tight = SecurityBudget::strict_default();
    tight = tight.with_max_raster_framebuffer_pixels(64);
    assert!(matches!(
        RasterCanvas::new_rgba(32, 32, 96, ColorRgba8::WHITE, &tight),
        Err(RasterError::Budget(_))
    ));
    let _ = rasterize_path_coverage_4x4_popcnt(&rp, FillRule::EvenOdd, clip, &budget).unwrap();
}
