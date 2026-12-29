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

#[test]
fn table_cell_visual_style_renders_custom_fills_borders_spans_and_cjk_fallback() {
    use pgx2_layout::{
        BncVertAlign, BorderLineStyle, FpPt, PagePrimitive, PageScene, RenderedTableCell,
        RenderedTableRow, TableCellBorderEdge, TableCellVisualStyle,
    };
    use pgx2_model::{CellAlign, PagesTable, TableCell, TableRichMetadata};
    use pgx2_wire::ObjectId;

    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_blank_korean_a4("한글 ひらがな カタカナ 漢字").unwrap();
    let isolated_reg = pgx2_font::FontRegistry::new();
    let lcfg = LayoutConfig {
        font_registry: Some(isolated_reg),
        ..LayoutConfig::default()
    };
    let mut scene = paginate_document(&mut doc, &lcfg).unwrap();

    let mut tbl = PagesTable {
        attachment_id: ObjectId(8101),
        table_info_id: ObjectId(8102),
        table_model_id: ObjectId(8103),
        tile_id: ObjectId(8104),
        string_table_id: ObjectId(8105),
        anchor_utf16: 0,
        name: "VisualSidecar".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: false,
        col_widths_pt: vec![140.0, 140.0],
        default_row_height_pt: 26.0,
        cells: std::collections::BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };
    let mut hdr_cell = TableCell::text("Merged Banner");
    hdr_cell.col_span = 2;
    hdr_cell.bold = true;
    tbl.set_cell(0, 0, hdr_cell);
    tbl.set_cell(1, 0, TableCell::text("Left"));
    tbl.set_cell(1, 1, TableCell::number(42.0));

    let mut vis_hdr = tbl.resolved_cell_visual(0, 0);
    vis_hdr.bg_rgba = Some(0x2563_EBFF);
    vis_hdr.fg_rgba = Some(0xFFFF_FFFF);
    vis_hdr.font_size_pt = 12.0;
    vis_hdr.bold = true;
    vis_hdr.col_span = 2;
    vis_hdr.padding_pt = [4.0, 4.0, 4.0, 4.0];

    let mut vis_body = tbl.resolved_cell_visual(1, 0);
    vis_body.bg_rgba = Some(0xDCFC_E7FF);
    vis_body.fg_rgba = Some(0x1453_2DFF);
    vis_body.font_size_pt = 11.0;
    vis_body.vert_align = BncVertAlign::Top;
    vis_body.padding_pt = [4.0, 4.0, 4.0, 4.0];

    let mut hdr_sidecar = TableCellVisualStyle::from_resolved(vis_hdr);
    let mut edge_double = TableCellBorderEdge::from_stroke(
        pgx2_model::decode_tsd_stroke_archive(&pgx2_wire::RawMessage::default().encode())
            .expect("default stroke"),
    );
    edge_double.style = BorderLineStyle::Double;
    edge_double.width = FpPt::from_f32(1.5);
    edge_double.rgba = 0x0F17_2AFF;
    hdr_sidecar.borders[2] = Some(edge_double);

    let mut body_sidecar = TableCellVisualStyle::from_resolved(vis_body);
    let mut edge_hairline = edge_double;
    edge_hairline.style = BorderLineStyle::Hairline;
    edge_hairline.width = FpPt::from_f32(0.35);
    edge_hairline.rgba = 0x0000_00FF;
    let mut edge_dashed = edge_double;
    edge_dashed.style = BorderLineStyle::Dashed;
    edge_dashed.width = FpPt::from_f32(1.0);
    edge_dashed.rgba = 0x1E29_3BFF;
    body_sidecar.borders[0] = Some(edge_hairline);
    body_sidecar.borders[1] = Some(edge_dashed);

    let rows = vec![
        RenderedTableRow {
            height: FpPt::from_f32(28.0),
            cells: vec![
                RenderedTableCell {
                    display: "Merged Banner".to_string(),
                    align: CellAlign::Center,
                    bold: true,
                    shaded: true,
                    is_header: true,
                    legacy_style: false,
                },
                RenderedTableCell {
                    display: String::new(),
                    align: CellAlign::Auto,
                    bold: false,
                    shaded: false,
                    is_header: true,
                    legacy_style: false,
                },
            ],
            cell_visuals: vec![hdr_sidecar, body_sidecar.clone()],
        },
        RenderedTableRow {
            height: FpPt::from_f32(26.0),
            cells: vec![
                RenderedTableCell {
                    display: "Left".to_string(),
                    align: CellAlign::Auto,
                    bold: false,
                    shaded: false,
                    is_header: false,
                    legacy_style: false,
                },
                RenderedTableCell {
                    display: "42".to_string(),
                    align: CellAlign::Right,
                    bold: false,
                    shaded: false,
                    is_header: false,
                    legacy_style: false,
                },
            ],
            cell_visuals: vec![body_sidecar.clone(), body_sidecar],
        },
    ];

    let page: &mut PageScene = &mut scene.pages[0];
    page.primitives.push(PagePrimitive::TableSlice {
        x: FpPt::from_f32(60.0),
        y: FpPt::from_f32(160.0),
        col_widths: vec![FpPt::from_f32(140.0), FpPt::from_f32(140.0)],
        rows,
    });

    let pngs = render_scene_pages_png_parallel(&scene, &RasterConfig::default(), &budget).unwrap();
    let img = decode_png(&pngs[0].0, &budget).unwrap();

    let mut blue_px = 0usize;
    let mut green_px = 0usize;
    let mut cjk_top_ink = 0usize;
    for y in 0..img.height {
        for x in 0..img.width {
            let idx = ((y * img.width + x) * 4) as usize;
            let (r, g, b) = (img.rgba[idx], img.rgba[idx + 1], img.rgba[idx + 2]);
            if b > 200 && r < 80 {
                blue_px += 1;
            }
            if g > 235 && r < 235 && b < 240 {
                green_px += 1;
            }
            if y < 140 && (r < 220 || g < 220 || b < 220) {
                cjk_top_ink += 1;
            }
        }
    }
    assert!(
        blue_px > 4_000,
        "merged header cell must paint across both columns (blue_px={})",
        blue_px
    );
    assert!(
        green_px > 4_000,
        "body cells must paint custom TableCellVisualStyle bg fill (green_px={})",
        green_px
    );
    assert!(
        cjk_top_ink > 200,
        "isolated fallback design outlines must render Hangul/Kana/Hanzi ink (ink={})",
        cjk_top_ink
    );
}

#[test]
fn rotated_masked_raster_media_rotates_pixels_and_clips_to_circle() {
    let budget = SecurityBudget::strict_default();
    let mut raw_rgba = vec![0u8; 64 * 64 * 4];
    for y in 0..64usize {
        for x in 0..64usize {
            let idx = (y * 64 + x) * 4;
            if x < 32 {
                raw_rgba[idx] = 230;
                raw_rgba[idx + 1] = 30;
                raw_rgba[idx + 2] = 30;
                raw_rgba[idx + 3] = 255;
            } else {
                raw_rgba[idx] = 30;
                raw_rgba[idx + 1] = 60;
                raw_rgba[idx + 2] = 230;
                raw_rgba[idx + 3] = 255;
            }
        }
    }
    let src_img = pgx2_image::RasterImage::new_rgba(64, 64, raw_rgba).unwrap();
    let png_bytes = src_img.to_png_bytes().unwrap();

    let mut doc = PagesDocument::new_blank_korean_a4("Rotated masked image").unwrap();
    let mut raw_assets = std::collections::BTreeMap::new();
    raw_assets.insert("Data/split.png".to_string(), png_bytes);
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    scene.pages[0].raw_media_assets = std::sync::Arc::new(raw_assets);

    let mut media = pgx2_drawable::RasterMediaSpec::new("split.png", 1);
    media.mask = Some(pgx2_drawable::ImageMaskSpec::from_pages_preset7(
        pgx2_drawable::PagesMaskPreset7::Oval,
    ));
    let mut xf = pgx2_drawable::DrawableTransformSpec::from_xywh(120.0, 120.0, 120.0, 120.0);
    xf.rotation_deg = 90.0;
    let node = pgx2_drawable::DrawableNode {
        id: pgx2_wire::ObjectId(7001),
        page_index: 0,
        z_order: 1,
        transform: xf,
        style: pgx2_drawable::DrawableGraphicStyle {
            fill: pgx2_drawable::DrawableFill::None,
            stroke: Some(pgx2_drawable::DrawableStroke::solid(
                ColorRgba8::rgb(20, 20, 20),
                2.0,
            )),
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        },
        wrap: pgx2_drawable::DrawableWrapSpec::none_overlay(),
        accessibility_description: "split".to_string(),
        locked: false,
        content: pgx2_drawable::DrawableContent::RasterMedia(media),
    };
    scene.pages[0].drawable_scene.push_node(node);

    let pngs = render_scene_pages_png_parallel(&scene, &RasterConfig::default(), &budget).unwrap();
    let out = decode_png(&pngs[0].0, &budget).unwrap();

    let top_px = out.pixel_rgba(240, 200);
    let bot_px = out.pixel_rgba(240, 280);
    let corner_px = out.pixel_rgba(164, 164);
    assert!(
        top_px[0] > 180 && top_px[2] < 80,
        "90-deg CW rotation must map left-half red to top half: {:?}",
        top_px
    );
    assert!(
        bot_px[2] > 180 && bot_px[0] < 80,
        "90-deg CW rotation must map right-half blue to bottom half: {:?}",
        bot_px
    );
    assert!(
        corner_px[0] > 240 && corner_px[1] > 240 && corner_px[2] > 240,
        "circular clip mask must keep square corners transparent/white: {:?}",
        corner_px
    );
}

#[test]
fn svg_equation_path_translate_and_rotated_chart_label_rasterize_in_place() {
    use pgx2_layout::{FpPt, PagePrimitive};

    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_blank_korean_a4("").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();

    let eq = pgx2_equation::compile_latex_equation(
        r"\sqrt{x^2 + y^2}",
        18.0,
        true,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let eq_svg = pgx2_equation::render_equation_group_svg(&eq.typeset, 0.0, 0.0, 96);
    scene.pages[0].primitives.push(PagePrimitive::EquationBox {
        equation_id: pgx2_wire::ObjectId(8001),
        x: FpPt::from_f32(180.0),
        y: FpPt::from_f32(120.0),
        width: FpPt::from_f32(eq.typeset.width_pt),
        ascent: FpPt::from_f32(eq.typeset.ascent_pt),
        descent: FpPt::from_f32(eq.typeset.descent_pt),
        baseline_shift: FpPt::from_f32(eq.typeset.baseline_shift_pt),
        display_mode: true,
        svg_group_pt: eq_svg,
    });

    let mut chart_spec = pgx2_chart::ChartSpec::new(
        "Quarterly Revenue",
        pgx2_chart::ChartKind::ColumnClustered,
        360.0,
        220.0,
    );
    chart_spec.categories = vec!["Q1".to_string(), "Q2".to_string(), "Q3".to_string()];
    chart_spec.primary_y_axis.title = "USD Millions".to_string();
    chart_spec
        .series
        .push(pgx2_chart::ChartSeries::new("2026", vec![12.0, 18.0, 24.0]));
    let ov = pgx2_chart::ChartStyleOverrides::new()
        .with_background_fill(0xF8FA_FCFF)
        .with_plot_background_fill(0xFFFF_FFFF);
    let styled = pgx2_chart::solve_chart_layout_with_overrides(&chart_spec, &ov, &budget).unwrap();
    let chart_svg = pgx2_chart::render_styled_chart_group_svg(&styled, 0.0, 0.0, 96);
    scene.pages[0]
        .primitives
        .push(PagePrimitive::VectorChartBox {
            chart_id: pgx2_wire::ObjectId(8002),
            x: FpPt::from_f32(80.0),
            y: FpPt::from_f32(220.0),
            width: FpPt::from_f32(360.0),
            height: FpPt::from_f32(220.0),
            digest_fnv64: styled.base.digest.0,
            svg_group_pt: chart_svg,
        });

    let pngs = render_scene_pages_png_parallel(&scene, &RasterConfig::default(), &budget).unwrap();
    let img = decode_png(&pngs[0].0, &budget).unwrap();

    let mut eq_ink = 0usize;
    for y in 155..210u32 {
        for x in 235..390u32 {
            let p = img.pixel_rgba(x, y);
            if p[0] < 200 {
                eq_ink += 1;
            }
        }
    }
    assert!(
        eq_ink > 60,
        "translated equation radical path must render ink (eq_ink={})",
        eq_ink
    );

    let mut yaxis_rot_ink = 0usize;
    for y in 360..480u32 {
        for x in 110..135u32 {
            let p = img.pixel_rgba(x, y);
            if p[0] < 180 {
                yaxis_rot_ink += 1;
            }
        }
    }
    assert!(
        yaxis_rot_ink > 40,
        "rotated -90deg Y-axis title must paint vertical strip along left edge (ink={})",
        yaxis_rot_ink
    );
}

#[test]
fn merged_table_omits_interior_borders_and_toc_renders_dot_leaders() {
    use pgx2_layout::{
        BorderLineStyle, FpPt, PagePrimitive, RenderedTableCell, RenderedTableRow,
        TableCellBorderEdge, TableCellVisualStyle,
    };
    use pgx2_model::CellAlign;

    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_blank_korean_a4("").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();

    let mut solid_edge = TableCellBorderEdge::from_stroke(
        pgx2_model::decode_tsd_stroke_archive(&pgx2_wire::RawMessage::default().encode())
            .expect("default stroke"),
    );
    solid_edge.style = BorderLineStyle::Solid;
    solid_edge.width = FpPt::from_f32(1.5);
    solid_edge.rgba = 0x0000_00FF;

    let tmp_tbl = pgx2_model::PagesTable {
        attachment_id: pgx2_wire::ObjectId(9001),
        table_info_id: pgx2_wire::ObjectId(9002),
        table_model_id: pgx2_wire::ObjectId(9003),
        tile_id: pgx2_wire::ObjectId(9004),
        string_table_id: pgx2_wire::ObjectId(9005),
        anchor_utf16: 0,
        name: "Merged".to_string(),
        rows: 2,
        cols: 3,
        header_rows: 0,
        repeat_header_rows: false,
        col_widths_pt: vec![90.0, 90.0, 90.0],
        default_row_height_pt: 30.0,
        cells: std::collections::BTreeMap::new(),
        ext: pgx2_model::TableRichMetadata::default(),
    };
    let mut origin_vis = tmp_tbl.resolved_cell_visual(0, 0);
    origin_vis.row_span = 2;
    origin_vis.col_span = 2;
    origin_vis.bg_rgba = Some(0xFFF0_F0FF);
    let mut origin_sidecar = TableCellVisualStyle::from_resolved(origin_vis);
    origin_sidecar.borders = [Some(solid_edge); 4];

    let mut normal_vis = tmp_tbl.resolved_cell_visual(0, 2);
    normal_vis.bg_rgba = Some(0xFFFF_FFFF);
    let mut normal_sidecar = TableCellVisualStyle::from_resolved(normal_vis);
    normal_sidecar.borders = [Some(solid_edge); 4];

    let mk_cell = |text: &str| RenderedTableCell {
        display: text.to_string(),
        align: CellAlign::Auto,
        bold: false,
        shaded: false,
        is_header: false,
        legacy_style: false,
    };
    let rows = vec![
        RenderedTableRow {
            height: FpPt::from_f32(30.0),
            cells: vec![mk_cell(""), mk_cell(""), mk_cell("R0C2")],
            cell_visuals: vec![
                origin_sidecar,
                normal_sidecar.clone(),
                normal_sidecar.clone(),
            ],
        },
        RenderedTableRow {
            height: FpPt::from_f32(30.0),
            cells: vec![mk_cell(""), mk_cell(""), mk_cell("R1C2")],
            cell_visuals: vec![
                normal_sidecar.clone(),
                normal_sidecar.clone(),
                normal_sidecar,
            ],
        },
    ];
    scene.pages[0].primitives.push(PagePrimitive::TableSlice {
        x: FpPt::from_f32(60.0),
        y: FpPt::from_f32(60.0),
        col_widths: vec![
            FpPt::from_f32(90.0),
            FpPt::from_f32(90.0),
            FpPt::from_f32(90.0),
        ],
        rows,
    });

    let toc_def =
        pgx2_model::TocDefinition::standard_document_toc(pgx2_wire::ObjectId(9100), "Contents", 0);
    let toc_entries = vec![pgx2_model::TocResolvedEntry {
        toc_id: pgx2_wire::ObjectId(9100),
        entry_index: 0,
        heading_level: 1,
        display_title: "1. Introduction".to_string(),
        anchor_id: "h1".to_string(),
        target_page_index: 2,
        formatted_page_label: "3".to_string(),
        indent_pt: 0.0,
        font_size_pt: 12.0,
        bold: true,
        italic: false,
        color: pgx2_model::RgbaColor::BLACK,
        leader: pgx2_model::TocLeaderKind::Dots,
        number_position: pgx2_model::TocNumberPosition::RightAlignedWithLeader,
        space_before_pt: 2.0,
        space_after_pt: 2.0,
    }];
    let slices = pgx2_layout::TocFixedPointSolver::layout_toc_into_page_slices(
        &toc_def,
        &toc_entries,
        0,
        FpPt::from_f32(60.0),
        FpPt::from_f32(200.0),
        FpPt::from_f32(420.0),
        FpPt::from_f32(360.0),
        FpPt::from_f32(60.0),
        FpPt::from_f32(360.0),
        false,
        &LayoutConfig::default(),
    );
    scene.pages[0]
        .primitives
        .push(PagePrimitive::TocBlockSlice(slices[0].clone()));

    let pngs = render_scene_pages_png_parallel(&scene, &RasterConfig::default(), &budget).unwrap();
    let img = decode_png(&pngs[0].0, &budget).unwrap();

    let interior_mid = img.pixel_rgba(200, 120);
    assert!(
        interior_mid[0] > 235 && interior_mid[1] > 220 && interior_mid[2] > 220,
        "2x2 merged cell interior intersection must NOT draw inner border: {:?}",
        interior_mid
    );

    let ent = &slices[0].entries[0];
    let pt_px = 96.0f32 / 72.0f32;
    let lx0 = ((ent.leader_x0.to_f32() * pt_px).ceil() as u32).min(img.width);
    let lx1 = ((ent.leader_x1.to_f32() * pt_px).floor() as u32).min(img.width);
    let ly = (ent.leader_baseline_y.to_f32() * pt_px).round() as u32;
    assert!(
        lx1 > lx0 + 40,
        "TOC dot leader span must cover gap between title and page number ({lx0}..{lx1})"
    );
    let mut leader_dots = 0usize;
    for y in ly.saturating_sub(8)..(ly + 6).min(img.height) {
        for x in lx0..lx1 {
            let p = img.pixel_rgba(x, y);
            if p[0] < 220 && p[1] < 225 {
                leader_dots += 1;
            }
        }
    }
    assert!(
        leader_dots > 30,
        "TOC dot leaders must paint visible dots between title and page number (dots={})",
        leader_dots
    );
}

#[test]
fn rotated_linear_gradient_and_svg_serif_family_fallback_render_cleanly() {
    use pgx2_drawable::{
        DrawableContent, DrawableFill, DrawableGraphicStyle, DrawableNode, DrawableSceneLayer,
        DrawableStroke, DrawableTransformSpec, DrawableWrapSpec, VectorPathSource,
    };
    use pgx2_layout::{FpPt, PagePrimitive};
    use pgx2_wire::ObjectId;

    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_blank_korean_a4("").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let mut dscene = DrawableSceneLayer::new();
    let node = DrawableNode {
        id: ObjectId(701),
        page_index: 0,
        z_order: 1,
        transform: DrawableTransformSpec::from_xywh(40.0, 40.0, 140.0, 60.0).with_rotation(8.0),
        style: DrawableGraphicStyle {
            fill: DrawableFill::two_stop_linear(
                135.0,
                ColorRgba8::rgb(29, 78, 216),
                ColorRgba8::rgb(16, 185, 129),
            ),
            stroke: Some(DrawableStroke::solid(ColorRgba8::rgb(15, 23, 42), 1.5)),
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [4.0; 4],
        },
        wrap: DrawableWrapSpec::none_overlay(),
        accessibility_description: String::new(),
        locked: false,
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(10.0)),
            text_caption: String::new(),
        },
    };
    dscene.push_node(node);
    scene.pages[0].drawable_scene = dscene;
    scene.pages[0].primitives.push(PagePrimitive::EquationBox {
        equation_id: ObjectId(702),
        x: FpPt::from_f32(40.0),
        y: FpPt::from_f32(130.0),
        width: FpPt::from_f32(120.0),
        ascent: FpPt::from_f32(14.0),
        descent: FpPt::from_f32(4.0),
        baseline_shift: FpPt::from_f32(-4.0),
        display_mode: false,
        svg_group_pt: "<g><text x=\"0\" y=\"12\" font-family=\"NonExistentSerif, Cambria, Times New Roman, serif\" font-size=\"12\" fill=\"#000000\">Chart Title</text></g>".to_string(),
    });

    let pngs = render_scene_pages_png_parallel(&scene, &RasterConfig::default(), &budget).unwrap();
    let img = decode_png(&pngs[0].0, &budget).unwrap();
    let mid = img.pixel_rgba(145, 92);
    assert!(
        mid[2] > 100 || mid[1] > 100,
        "rotated linear gradient should paint colored interior, got {:?}",
        mid
    );
    let mut text_ink = 0usize;
    for y in 168..210u32 {
        for x in 48..190u32 {
            let p = img.pixel_rgba(x, y);
            if p[0] < 180 && p[1] < 180 && p[2] < 180 {
                text_ink += 1;
            }
        }
    }
    assert!(
        text_ink > 25,
        "SVG serif fallback text should paint visible ink pixels (ink={text_ink})"
    );
}

#[test]
fn large_text_stem_darkening_mid_contrast_and_thin_space_advance() {
    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_blank_korean_a4("A\u{2007}\u{2009}B").unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let cfg = RasterConfig {
        dpi: 96,
        force_procedural_glyphs: true,
        ..RasterConfig::default()
    };
    let (img, _) = render_page_scene_rgba(&scene.pages[0], &cfg, &budget).unwrap();
    assert!(count_non_background_pixels(&img, ColorRgba8::WHITE, 4) > 20);

    let mut c1 = RasterCanvas::new_rgba(140, 60, 96, ColorRgba8::WHITE, &budget).unwrap();
    render_plain_text_run(
        &mut c1,
        &scene.pages[0],
        "A\u{2007}B",
        10.0,
        36.0,
        22.0,
        false,
        false,
        ColorRgba8::rgb(110, 110, 110),
        true,
        &budget,
    )
    .unwrap();
    let im1 = c1.into_raster_image().unwrap();

    let mut c2 = RasterCanvas::new_rgba(140, 60, 96, ColorRgba8::WHITE, &budget).unwrap();
    render_plain_text_run(
        &mut c2,
        &scene.pages[0],
        "A\u{2007}\u{2009}B",
        10.0,
        36.0,
        22.0,
        false,
        false,
        ColorRgba8::rgb(110, 110, 110),
        true,
        &budget,
    )
    .unwrap();
    let im2 = c2.into_raster_image().unwrap();
    let max_ink_x = |im: &pgx2_image::RasterImage| -> u32 {
        let mut mx = 0u32;
        for y in 0..im.height {
            for x in 0..im.width {
                let p = im.pixel_rgba(x, y);
                if p[0] < 240 || p[1] < 240 || p[2] < 240 {
                    mx = mx.max(x);
                }
            }
        }
        mx
    };
    let x1 = max_ink_x(&im1);
    let x2 = max_ink_x(&im2);
    assert!(
        x2 >= x1 + 3,
        "U+2009 thin space must advance pen_x right (x1={x1}, x2={x2})"
    );
}

#[test]
fn group_textbox_bt601_contrast_and_adversarial_word_wrap_stay_bounded() {
    use pgx2_drawable::{
        DrawableContent, DrawableFill, DrawableGraphicStyle, DrawableNode, DrawableTransformSpec,
        DrawableWrapSpec, ParametricPresetSpec, PresetShapeKind, VectorPathSource,
    };
    use pgx2_wire::ObjectId;

    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_blank_korean_a4("").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let long_caption = "token ".repeat(120);
    let dark_bg = DrawableNode {
        id: ObjectId(101),
        page_index: 0,
        z_order: 1,
        transform: DrawableTransformSpec::from_xywh(20.0, 20.0, 120.0, 60.0),
        style: DrawableGraphicStyle {
            fill: DrawableFill::Solid(ColorRgba8::rgb(24, 58, 128)),
            stroke: None,
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        },
        wrap: DrawableWrapSpec::default(),
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
        accessibility_description: String::new(),
        locked: false,
    };
    let overlay_txt = DrawableNode {
        id: ObjectId(102),
        page_index: 0,
        z_order: 2,
        transform: DrawableTransformSpec::from_xywh(24.0, 24.0, 112.0, 52.0),
        style: DrawableGraphicStyle {
            fill: DrawableFill::None,
            stroke: None,
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        },
        wrap: DrawableWrapSpec::default(),
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: long_caption,
        },
        accessibility_description: String::new(),
        locked: false,
    };
    let grp = DrawableNode {
        id: ObjectId(100),
        page_index: 0,
        z_order: 0,
        transform: DrawableTransformSpec::from_xywh(20.0, 20.0, 120.0, 60.0),
        style: DrawableGraphicStyle::default(),
        wrap: DrawableWrapSpec::default(),
        content: DrawableContent::Group {
            children: vec![dark_bg, overlay_txt],
        },
        accessibility_description: String::new(),
        locked: false,
    };
    scene.pages[0].drawable_scene.nodes.push(grp);
    let cfg = RasterConfig {
        dpi: 96,
        force_procedural_glyphs: true,
        ..RasterConfig::default()
    };
    let (img, _stats) = render_page_scene_rgba(&scene.pages[0], &cfg, &budget).unwrap();
    let mut bright_px = 0usize;
    for y in 26..105 {
        for x in 26..180 {
            if x < img.width && y < img.height {
                let p = img.pixel_rgba(x, y);
                if p[0] > 180 && p[1] > 180 && p[2] > 180 {
                    bright_px += 1;
                }
            }
        }
    }
    assert!(
        bright_px > 20,
        "transparent group caption over dark blue must pick white ink (bright_px={bright_px})"
    );
}
