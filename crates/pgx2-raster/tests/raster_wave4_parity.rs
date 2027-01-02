#![forbid(unsafe_code)]

//! Wave 4 rasterizer parity tests covering P0-10, P0-11, P0-12, P1-6, P1-7, P1-8, P1-9, P2-4, and P2-5.

use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    parse_svg_subset, ArrowheadKind, BezierPath, ColorRgba8, ConnectorCurveKind, ConnectorEndpoint,
    DashPattern, DrawableCaptionMeta, DrawableContent, DrawableFill, DrawableGraphicStyle,
    DrawableNode, DrawableSceneLayer, DrawableStroke, DrawableTransformSpec, DropShadowSpec,
    ExtendedBlendMode, ExtendedImageAdjustments, FillRule, GradientStop, ImageFillTechnique,
    ImageMaskSpec, LineCap, LineJoin, NativeLineEndSpec, ParametricPresetSpec, PointF32,
    PresetShapeKind, RasterMediaSpec, RectF32, ReflectionSpec, ShadowDetails, ShadowKind,
    ShapeRichText, ShapeRichTextParagraph, ShapeRichTextRun, ShapeTextAlignment, VectorPathSource,
};
use pgx2_image::{ImageAdjustments, RasterImage};
use pgx2_layout::{
    paginate_document, FpPt, LayoutConfig, PagePrimitive, PageScene, RenderedTableCell,
    RenderedTableRow, TableCellVisualStyle,
};
use pgx2_model::{
    CellAlign, PagesDocument, PagesTable, TableCell, TableCellRichParagraph, TableCellRichRun,
};
use pgx2_raster::{
    blend_pixel_rgba8, blur_coverage_mask_3pass, count_non_background_pixels,
    expand_stroke_to_path_px, rasterize_svg_group_fragment, render_cell_control_widget,
    render_page_scene_rgba, render_pages_table_direct, render_raster_cell_fill, BlendMode,
    IntRectPx, PaintShader, PixelCoverageMask, RasterCanvas, RasterCellControlWidget,
    RasterCellFill, RasterConfig, RasterError, RasterPath2D, StrokeStylePx,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;
use std::sync::Arc;

fn make_blank_page(w_pt: f32, h_pt: f32) -> PageScene {
    let mut doc = PagesDocument::new_blank_korean_a4(" ").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let mut page = scene.pages.remove(0);
    page.width = FpPt::from_f32(w_pt);
    page.height = FpPt::from_f32(h_pt);
    page.lines.clear();
    page.primitives.clear();
    page.drawable_scene = DrawableSceneLayer::new();
    page.master_info = None;
    page.header_resolved.clear();
    page.footer_resolved.clear();
    page
}

fn make_two_half_png(w: u32, h: u32, left: [u8; 4], right: [u8; 4]) -> Vec<u8> {
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let idx = (y * (w as usize) + x) * 4;
            let px = if x < (w as usize) / 2 { left } else { right };
            rgba[idx..idx + 4].copy_from_slice(&px);
        }
    }
    RasterImage::new_rgba(w, h, rgba)
        .unwrap()
        .to_png_bytes()
        .unwrap()
}

#[test]
fn p0_10_image_fill_tile_cover_crop_original_size_tint_and_budget() {
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(72).with_force_procedural_glyphs(true);

    let wide_png = make_two_half_png(64, 32, [220, 30, 30, 255], [30, 30, 220, 255]);
    let tile_png = make_two_half_png(16, 16, [240, 20, 20, 255], [20, 200, 20, 255]);

    let mut assets = BTreeMap::new();
    assets.insert("wide.png".to_string(), wide_png);
    assets.insert("tile.png".to_string(), tile_png);
    let shared_assets = Arc::new(assets);

    let mut page_tile = make_blank_page(160.0, 120.0);
    page_tile.raw_media_assets = Arc::clone(&shared_assets);
    let tile_node = DrawableNode::new(
        ObjectId(101),
        DrawableTransformSpec::from_xywh(16.0, 16.0, 96.0, 64.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::ImageFill {
            asset_name: "tile.png".to_string(),
            technique: ImageFillTechnique::Tile,
            tint: None,
            scale: 1.0,
        },
        stroke: None,
        ..DrawableGraphicStyle::default()
    });
    page_tile.drawable_scene.push_node(tile_node);
    let (img_tile, _) = render_page_scene_rgba(&page_tile, &cfg, &budget).unwrap();
    let p_a = img_tile.pixel_rgba(20, 32);
    let p_b = img_tile.pixel_rgba(28, 32);
    let p_c = img_tile.pixel_rgba(36, 32);
    assert!(
        p_a[0] > 200 && p_a[1] < 60,
        "tile col 0 left red: {:?}",
        p_a
    );
    assert!(
        p_b[1] > 160 && p_b[0] < 60,
        "tile col 0 right green: {:?}",
        p_b
    );
    assert!(
        p_c[0] > 200 && p_c[1] < 60,
        "tile col 1 repeats red: {:?}",
        p_c
    );

    let mut tight_budget = SecurityBudget::strict_default();
    tight_budget = tight_budget.with_max_raster_path_segments(8);
    let err = render_page_scene_rgba(&page_tile, &cfg, &tight_budget).unwrap_err();
    assert!(
        matches!(err, RasterError::Budget(_)),
        "excessive tile count must fail closed under SecurityBudget"
    );

    let mut page_orig = make_blank_page(160.0, 120.0);
    page_orig.raw_media_assets = Arc::clone(&shared_assets);
    let orig_node = DrawableNode::new(
        ObjectId(102),
        DrawableTransformSpec::from_xywh(10.0, 10.0, 100.0, 100.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::ImageFill {
            asset_name: "wide.png".to_string(),
            technique: ImageFillTechnique::OriginalSize,
            tint: Some(ColorRgba8::rgba(0, 255, 0, 128)),
            scale: 0.5,
        },
        stroke: None,
        ..DrawableGraphicStyle::default()
    });
    page_orig.drawable_scene.push_node(orig_node);
    let (img_orig, _) = render_page_scene_rgba(&page_orig, &cfg, &budget).unwrap();
    assert_eq!(
        img_orig.pixel_rgba(14, 14),
        [255, 255, 255, 255],
        "OriginalSize 0.5x image must stay centered and not fill outer corners"
    );
    let tinted_center_left = img_orig.pixel_rgba(52, 60);
    assert!(
        tinted_center_left[1] > 100 && tinted_center_left[0] > 80,
        "tint overlay must blend green over red half: {:?}",
        tinted_center_left
    );

    let mut page_cover = make_blank_page(120.0, 120.0);
    page_cover.raw_media_assets = Arc::clone(&shared_assets);
    let cover_node = DrawableNode::new(
        ObjectId(103),
        DrawableTransformSpec::from_xywh(10.0, 10.0, 64.0, 64.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::ImageFill {
            asset_name: "wide.png".to_string(),
            technique: ImageFillTechnique::ScaleToFill,
            tint: None,
            scale: 1.0,
        },
        stroke: None,
        ..DrawableGraphicStyle::default()
    });
    page_cover.drawable_scene.push_node(cover_node);
    let (img_cover, _) = render_page_scene_rgba(&page_cover, &cfg, &budget).unwrap();
    assert!(img_cover.pixel_rgba(20, 40)[0] > 180);
    assert!(img_cover.pixel_rgba(64, 40)[2] > 180);
}

#[test]
fn p0_11_isolated_group_opacity_shadows_mask_transform_instant_alpha_and_reflections() {
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(72).with_force_procedural_glyphs(true);

    let mut page = make_blank_page(160.0, 160.0);
    let child_red = DrawableNode::new(
        ObjectId(201),
        DrawableTransformSpec::from_xywh(20.0, 20.0, 60.0, 60.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::rgb(255, 0, 0)),
        stroke: None,
        ..DrawableGraphicStyle::default()
    });
    let child_blue = DrawableNode::new(
        ObjectId(202),
        DrawableTransformSpec::from_xywh(40.0, 20.0, 60.0, 60.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::rgb(0, 0, 255)),
        stroke: None,
        ..DrawableGraphicStyle::default()
    });
    let group = DrawableNode::new(
        ObjectId(200),
        DrawableTransformSpec::from_xywh(20.0, 20.0, 80.0, 60.0),
        DrawableContent::Group {
            children: vec![child_red, child_blue],
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: None,
        opacity: 0.5,
        ..DrawableGraphicStyle::default()
    });
    page.drawable_scene.push_node(group);
    let (img_grp, _) = render_page_scene_rgba(&page, &cfg, &budget).unwrap();
    let overlap_px = img_grp.pixel_rgba(55, 50);
    let blue_only_px = img_grp.pixel_rgba(90, 50);
    assert_eq!(
        overlap_px, blue_only_px,
        "isolated group opacity must prevent red child bleeding through opaque blue child: overlap={:?} blue_only={:?}",
        overlap_px, blue_only_px
    );
    assert!(
        (overlap_px[0] as i32 - 128).abs() <= 4 && (overlap_px[2] as i32 - 255).abs() <= 2,
        "50% blue over white should be ~[128,128,255,255], got {:?}",
        overlap_px
    );

    let mut page_sh = make_blank_page(220.0, 220.0);
    let faint_shadow_node = DrawableNode::new(
        ObjectId(203),
        DrawableTransformSpec::from_xywh(40.0, 40.0, 60.0, 60.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::WHITE),
        stroke: None,
        shadow: Some(DropShadowSpec {
            color: ColorRgba8::rgba(0, 0, 0, 20),
            angle_deg: 270.0,
            offset_pt: 20.0,
            blur_radius_pt: 1.0,
            opacity: 0.5,
        }),
        reflection: None,
        ..DrawableGraphicStyle::default()
    });
    page_sh.drawable_scene.push_node(faint_shadow_node);
    let (img_sh, _) = render_page_scene_rgba(&page_sh, &cfg, &budget).unwrap();
    let shadow_px = img_sh.pixel_rgba(70, 110);
    assert!(
        shadow_px[0] >= 240,
        "faint shadow without 0.35 clamp must remain faint (>=240), got {:?}",
        shadow_px
    );

    let mut page_refl = make_blank_page(160.0, 200.0);
    let refl_shape = DrawableNode::new(
        ObjectId(204),
        DrawableTransformSpec::from_xywh(30.0, 20.0, 80.0, 60.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::rgb(20, 90, 220)),
        stroke: None,
        reflection: Some(ReflectionSpec {
            opacity: 0.6,
            fade_height_ratio: 0.5,
            gap_pt: 2.0,
        }),
        ..DrawableGraphicStyle::default()
    });
    page_refl.drawable_scene.push_node(refl_shape);
    let (img_refl, _) = render_page_scene_rgba(&page_refl, &cfg, &budget).unwrap();
    let refl_px = img_refl.pixel_rgba(70, 90);
    assert!(
        refl_px[2] > refl_px[0] + 20,
        "VectorShape reflection must render tinted pixels below shape, got {:?}",
        refl_px
    );

    let mut page_ia = make_blank_page(140.0, 140.0);
    let solid_png = make_two_half_png(32, 32, [20, 160, 40, 255], [20, 160, 40, 255]);
    let mut assets = BTreeMap::new();
    assets.insert("solid.png".to_string(), solid_png);
    page_ia.raw_media_assets = Arc::new(assets);
    let mut media = RasterMediaSpec::new("solid.png", 1);
    media.mask = Some(ImageMaskSpec {
        crop_norm_rect: RectF32::from_xywh(0.0, 0.0, 1.0, 1.0),
        mask_shape: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
            PresetShapeKind::Rectangle,
        )),
    });
    media.extra_mut().mask_transform =
        Some(DrawableTransformSpec::from_xywh(0.0, 0.0, 80.0, 80.0).with_rotation(45.0));
    let mut ia_path = BezierPath::new();
    ia_path
        .move_to_pt(PointF32::new(20.0, 20.0))
        .line_to_pt(PointF32::new(60.0, 20.0))
        .line_to_pt(PointF32::new(60.0, 60.0))
        .line_to_pt(PointF32::new(20.0, 60.0))
        .close();
    media.extra_mut().instant_alpha_path = Some(ia_path);
    let ia_node = DrawableNode::new(
        ObjectId(205),
        DrawableTransformSpec::from_xywh(20.0, 20.0, 80.0, 80.0),
        DrawableContent::RasterMedia(media),
    )
    .with_style(DrawableGraphicStyle::pages_image_frame());
    page_ia.drawable_scene.push_node(ia_node);
    let (img_ia, _) = render_page_scene_rgba(&page_ia, &cfg, &budget).unwrap();
    assert_eq!(
        img_ia.pixel_rgba(24, 24),
        [255, 255, 255, 255],
        "rotated mask + instantAlphaPath must clip outer corner to white"
    );
    assert!(
        img_ia.pixel_rgba(60, 60)[1] > 120,
        "center inside instantAlphaPath must remain green"
    );
}

#[test]
fn p0_12_dash_phase_dot_round_cap_open_line_ends_focal_radial_and_shape_rich_text() {
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(72).with_force_procedural_glyphs(true);

    let radial = PaintShader::radial_in_rect(
        RectF32::from_xywh(0.0, 0.0, 100.0, 100.0),
        PointF32::new(0.5, 0.5),
        PointF32::new(0.85, 0.5),
        0.5,
        &[
            GradientStop::new(0.0, ColorRgba8::rgb(255, 0, 0)),
            GradientStop::new(1.0, ColorRgba8::rgb(0, 0, 255)),
        ],
        1.0,
    );
    let at_focal = radial.sample_rgba(85.0, 50.0);
    assert!(
        at_focal[0] >= 250 && at_focal[2] <= 5,
        "exact focal radial equation must hit t=0 at focal point: {:?}",
        at_focal
    );
    let r = 100.0f32.hypot(100.0) * 0.5;
    let on_outer = radial.sample_rgba(50.0 + r, 50.0);
    assert!(
        on_outer[2] >= 250 && on_outer[0] <= 5,
        "exact focal radial equation must hit t=1 on outer circle: {:?}",
        on_outer
    );

    let mut page_dash = make_blank_page(180.0, 100.0);
    let mut line_path = BezierPath::new();
    line_path
        .move_to_pt(PointF32::new(10.0, 30.0))
        .line_to_pt(PointF32::new(160.0, 30.0));
    let mut st_dot = DrawableStroke::solid(ColorRgba8::BLACK, 4.0);
    st_dot.cap = LineCap::Round;
    st_dot.dash = DashPattern::Custom(vec![0.001, 3.0]);
    let mut dot_node = DrawableNode::new(
        ObjectId(301),
        DrawableTransformSpec::from_xywh(10.0, 20.0, 150.0, 20.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::CustomBezier {
                path: line_path.clone(),
                fill_rule: FillRule::NonZero,
            },
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: Some(st_dot.clone()),
        ..DrawableGraphicStyle::default()
    });
    let mut page_phase = make_blank_page(180.0, 100.0);
    page_dash.drawable_scene.push_node(dot_node.clone());
    dot_node.ext.dash_phase_pt = 6.0;
    page_phase.drawable_scene.push_node(dot_node);
    let (img_d0, _) = render_page_scene_rgba(&page_dash, &cfg, &budget).unwrap();
    let (img_d1, _) = render_page_scene_rgba(&page_phase, &cfg, &budget).unwrap();
    assert!(count_non_background_pixels(&img_d0, ColorRgba8::WHITE, 8) > 30);
    assert_ne!(
        img_d0.rgba, img_d1.rgba,
        "non-zero dash_phase_pt must shift dot positions"
    );

    let mut page_arrow = make_blank_page(200.0, 100.0);
    let mut conn = DrawableNode::new(
        ObjectId(302),
        DrawableTransformSpec::from_xywh(20.0, 40.0, 140.0, 20.0),
        DrawableContent::ConnectionLine {
            start: ConnectorEndpoint::FreePoint(PointF32::new(20.0, 50.0)),
            end: ConnectorEndpoint::FreePoint(PointF32::new(160.0, 50.0)),
            curve: ConnectorCurveKind::Straight,
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: Some(DrawableStroke::solid(ColorRgba8::rgb(0, 0, 200), 2.0)),
        ..DrawableGraphicStyle::default()
    });
    conn.ext.end_line_end = Some(NativeLineEndSpec {
        kind: ArrowheadKind::Circle,
        path: None,
        end_point: PointF32::ZERO,
        is_filled: false,
        line_join: LineJoin::Round,
        scale: 1.5,
        identifier: "OpenCircle".to_string(),
    });
    page_arrow.drawable_scene.push_node(conn);
    let (img_arrow, _) = render_page_scene_rgba(&page_arrow, &cfg, &budget).unwrap();
    assert!(count_non_background_pixels(&img_arrow, ColorRgba8::WHITE, 12) > 80);

    let mut page_rich = make_blank_page(220.0, 120.0);
    let mut rich_node = DrawableNode::new(
        ObjectId(303),
        DrawableTransformSpec::from_xywh(20.0, 20.0, 180.0, 80.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: "Fallback".to_string(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::WHITE),
        stroke: Some(DrawableStroke::solid(ColorRgba8::SLATE_600, 1.0)),
        ..DrawableGraphicStyle::default()
    });
    rich_node.ext.rich_text = Some(ShapeRichText {
        paragraphs: vec![ShapeRichTextParagraph {
            alignment: ShapeTextAlignment::Center,
            runs: vec![ShapeRichTextRun {
                text: "Rich Shape Title".to_string(),
                font_size_pt: Some(14.0),
                bold: true,
                underline: true,
                color: Some(ColorRgba8::rgb(220, 20, 20)),
                ..ShapeRichTextRun::default()
            }],
            ..ShapeRichTextParagraph::default()
        }],
    });
    page_rich.drawable_scene.push_node(rich_node);
    let (img_rich, _) = render_page_scene_rgba(&page_rich, &cfg, &budget).unwrap();
    let red_ink = img_rich
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 180 && px[1] < 80 && px[2] < 80)
        .count();
    assert!(
        red_ink > 40,
        "DrawableNode.ext.rich_text must render red styled runs inside shape, got {}",
        red_ink
    );
}

#[test]
fn p1_6_p2_5_table_wrap_clip_title_controls_error_badge_accounting_and_blur_zero_pad() {
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(72).with_force_procedural_glyphs(true);

    let full_edge_mask = PixelCoverageMask::full_opaque(0, 0, 12, 12);
    let blurred = blur_coverage_mask_3pass(&full_edge_mask, 3, IntRectPx::new(0, 0, 24, 24));
    let corner_alpha = blurred.alpha_at_canvas(0, 0);
    let inner_alpha = blurred.alpha_at_canvas(6, 6);
    assert!(
        corner_alpha < inner_alpha,
        "0-padded 3-pass blur must attenuate at boundary (0,0)={} < inner(6,6)={}",
        corner_alpha,
        inner_alpha
    );

    let mut page = make_blank_page(260.0, 200.0);
    let cell_long = RenderedTableCell {
        display: "AlphaBetaGammaDeltaEpsilonZetaEtaTheta".to_string(),
        align: CellAlign::Auto,
        bold: false,
        shaded: false,
        is_header: false,
        legacy_style: false,
    };
    let cell_empty = RenderedTableCell {
        display: String::new(),
        align: CellAlign::Auto,
        bold: false,
        shaded: false,
        is_header: false,
        legacy_style: false,
    };
    let cell_err = RenderedTableCell {
        display: "#DIV/0!".to_string(),
        align: CellAlign::Auto,
        bold: false,
        shaded: false,
        is_header: false,
        legacy_style: false,
    };
    let dummy_tbl = PagesTable::new(
        ObjectId(901),
        ObjectId(902),
        ObjectId(903),
        ObjectId(904),
        ObjectId(905),
        0,
        "ClipTest",
        1,
        3,
    );
    let mut resolved_multi = dummy_tbl.resolved_cell_visual(0, 0);
    resolved_multi.bg_rgba = Some(0xFFFF_FFFF);
    resolved_multi.fg_rgba = Some(0x0000_00FF);
    resolved_multi.font_size_pt = 10.0;
    resolved_multi.padding_pt = [2.0; 4];
    let mut run1 = TableCellRichRun::default();
    run1.text = "VeryLongFirstRunWord ".to_string();
    run1.font_size_pt = Some(10.0);
    run1.bold = Some(true);
    run1.fg_rgba = Some(0x0000_00FF);
    let mut run2 = TableCellRichRun::default();
    run2.text = "SecondRunShouldWrapToLineTwo".to_string();
    run2.font_size_pt = Some(10.0);
    run2.bold = Some(false);
    run2.fg_rgba = Some(0x0000_FFFF);
    let mut para = TableCellRichParagraph::default();
    para.runs = vec![run1, run2];
    para.line_spacing_mult = Some(1.0);
    para.align = Some(CellAlign::Auto);
    resolved_multi.rich_paragraphs = vec![para];
    let vis_multi = TableCellVisualStyle::from_resolved(resolved_multi);
    let mut resolved_plain = dummy_tbl.resolved_cell_visual(0, 1);
    resolved_plain.bg_rgba = Some(0xFFFF_FFFF);
    resolved_plain.fg_rgba = Some(0x0000_00FF);
    resolved_plain.font_size_pt = 10.0;
    resolved_plain.padding_pt = [2.0; 4];
    let vis_plain = TableCellVisualStyle::from_resolved(resolved_plain);

    page.primitives.push(PagePrimitive::TableSlice {
        x: FpPt::from_f32(10.0),
        y: FpPt::from_f32(10.0),
        col_widths: vec![
            FpPt::from_f32(60.0),
            FpPt::from_f32(60.0),
            FpPt::from_f32(60.0),
        ],
        rows: vec![RenderedTableRow {
            height: FpPt::from_f32(44.0),
            cells: vec![cell_long, cell_empty, cell_err],
            cell_visuals: vec![vis_multi, vis_plain.clone(), vis_plain],
        }],
    });
    let (img_tbl, _) = render_page_scene_rgba(&page, &cfg, &budget).unwrap();
    let mut bleed_pixels = 0usize;
    for y in 14..50u32 {
        for x in 74..126u32 {
            let px = img_tbl.pixel_rgba(x, y);
            if px[0] < 245 || px[1] < 245 || px[2] < 245 {
                bleed_pixels += 1;
            }
        }
    }
    assert_eq!(
        bleed_pixels, 0,
        "cell clip rect must prevent multi-run text from bleeding into adjacent empty cell"
    );
    let mut red_badge_px = 0usize;
    for y in 12..52u32 {
        for x in 132..188u32 {
            let px = img_tbl.pixel_rgba(x, y);
            if px[0] > 180 && px[1] < 80 && px[2] < 80 {
                red_badge_px += 1;
            }
        }
    }
    assert!(
        red_badge_px > 20,
        "formula error cell '#DIV/0!' must render red '!' error badge, got {} px",
        red_badge_px
    );

    let mut canvas = RasterCanvas::new_rgba(320, 180, 72, ColorRgba8::WHITE, &budget).unwrap();
    let mut tbl = PagesTable::new(
        ObjectId(401),
        ObjectId(402),
        ObjectId(403),
        ObjectId(404),
        ObjectId(405),
        0,
        "Quarterly Revenue",
        2,
        2,
    );
    tbl.ext.title_enabled = true;
    tbl.ext.title_border_enabled = true;
    tbl.ext.title_height_pt = 20.0;
    tbl.col_widths_pt = vec![120.0, 120.0];
    tbl.set_cell(0, 0, TableCell::text("Item"));
    tbl.set_cell(0, 1, TableCell::number(-42.5));
    tbl.set_cell(1, 0, TableCell::text("Err"));
    tbl.ext
        .formula_error_cells
        .insert((1, 0), "#DIV/0!".to_string());
    let mut fills = BTreeMap::new();
    fills.insert(
        (0, 0),
        RasterCellFill::LinearGradient {
            angle_deg: 0.0,
            stops: vec![
                GradientStop::new(0.0, ColorRgba8::rgb(255, 200, 200)),
                GradientStop::new(1.0, ColorRgba8::rgb(200, 200, 255)),
            ],
            opacity: 1.0,
        },
    );
    let mut cache = BTreeMap::new();
    render_pages_table_direct(
        &mut canvas,
        &page,
        &tbl,
        10.0,
        10.0,
        &fills,
        &mut cache,
        &cfg,
        &budget,
    )
    .unwrap();
    for (idx, widget) in [
        RasterCellControlWidget::Checkbox { checked: true },
        RasterCellControlWidget::StarRating {
            rating: 4.0,
            max_stars: 5,
        },
        RasterCellControlWidget::Slider { fraction: 0.65 },
        RasterCellControlWidget::Stepper {
            label: "12".to_string(),
        },
        RasterCellControlWidget::PopUpMenu {
            label: "Option A".to_string(),
        },
    ]
    .iter()
    .enumerate()
    {
        let rect = RectF32::from_xywh(10.0 + (idx as f32) * 60.0, 130.0, 56.0, 24.0);
        render_cell_control_widget(
            &mut canvas,
            &page,
            widget,
            rect,
            4.0,
            4.0,
            10.0,
            ColorRgba8::BLACK,
            1.0,
            &cfg,
            &budget,
        )
        .unwrap();
    }
    render_raster_cell_fill(
        &mut canvas,
        &page,
        RectF32::from_xywh(260.0, 10.0, 40.0, 40.0),
        &RasterCellFill::RadialGradient {
            center_norm: PointF32::new(0.5, 0.5),
            radius_scale: 0.5,
            stops: vec![
                GradientStop::new(0.0, ColorRgba8::rgb(255, 255, 0)),
                GradientStop::new(1.0, ColorRgba8::rgb(0, 128, 0)),
            ],
            opacity: 1.0,
        },
        &mut cache,
        &budget,
    )
    .unwrap();
    let img_direct = canvas.into_raster_image().unwrap();
    assert!(count_non_background_pixels(&img_direct, ColorRgba8::WHITE, 8) > 2000);
}

#[test]
fn p1_7_svg_defs_linear_gradient_and_budget() {
    let budget = SecurityBudget::strict_default();
    let page = make_blank_page(200.0, 120.0);
    let svg = r##"<g>
      <defs>
        <linearGradient id="pgx2-chart-grad-0" x1="0.0%" y1="0.0%" x2="100.0%" y2="0.0%">
          <stop offset="0.0%" stop-color="#FF0000" stop-opacity="1.00"/>
          <stop offset="100.0%" stop-color="#0000FF" stop-opacity="1.00"/>
        </linearGradient>
      </defs>
      <rect x="10" y="10" width="120" height="60" fill="url(#pgx2-chart-grad-0)"/>
    </g>"##;
    let mut canvas = RasterCanvas::new_rgba(160, 100, 72, ColorRgba8::WHITE, &budget).unwrap();
    rasterize_svg_group_fragment(&mut canvas, &page, svg, 0.0, 0.0, 1.0, true, &budget).unwrap();
    let img = canvas.into_raster_image().unwrap();
    let left = img.pixel_rgba(15, 40);
    let mid = img.pixel_rgba(70, 40);
    let right = img.pixel_rgba(125, 40);
    assert!(left[0] > 220 && left[2] < 40, "left stop red: {:?}", left);
    assert!(
        mid[0] > 90 && mid[2] > 90,
        "midpoint blended purple: {:?}",
        mid
    );
    assert!(
        right[2] > 220 && right[0] < 40,
        "right stop blue: {:?}",
        right
    );

    let tiny_budget = SecurityBudget::strict_default().with_max_entry_bytes(32);
    let mut c2 = RasterCanvas::new_rgba(64, 64, 72, ColorRgba8::WHITE, &budget).unwrap();
    let err = rasterize_svg_group_fragment(&mut c2, &page, svg, 0.0, 0.0, 1.0, true, &tiny_budget)
        .unwrap_err();
    assert!(matches!(err, RasterError::Budget(_)));
}

#[test]
fn p1_8_p1_9_p2_4_premul_bilinear_concave_join_16_blends_shadows_adjustments_movie_and_svg_f23() {
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(72).with_force_procedural_glyphs(true);

    let mut rgba_edge = vec![0u8; 2 * 2 * 4];
    rgba_edge[0..4].copy_from_slice(&[255, 220, 0, 255]);
    rgba_edge[4..8].copy_from_slice(&[0, 0, 0, 0]);
    rgba_edge[8..12].copy_from_slice(&[255, 220, 0, 255]);
    rgba_edge[12..16].copy_from_slice(&[0, 0, 0, 0]);
    let edge_img = RasterImage::new_rgba(2, 2, rgba_edge).unwrap();
    let mut c_premul = RasterCanvas::new_rgba(32, 32, 72, ColorRgba8::WHITE, &budget).unwrap();
    c_premul.blit_rgba_image(
        &edge_img,
        RectF32::from_xywh(0.0, 0.0, 16.0, 16.0),
        None,
        ImageFillTechnique::Stretch,
        1.0,
        None,
    );
    let out_premul = c_premul.into_raster_image().unwrap();
    for x in 0..16u32 {
        let px = out_premul.pixel_rgba(x, 8);
        assert!(
            px[0] >= 250 && px[1] >= 215,
            "premultiplied bilinear over white must never create dark halo at x={}: {:?}",
            x,
            px
        );
    }

    let mut hairpin = RasterPath2D::new();
    hairpin
        .move_to(20.0, 40.0)
        .line_to(80.0, 40.0)
        .line_to(20.0, 44.0);
    let mut st = StrokeStylePx::solid(12.0);
    st.join = LineJoin::Miter;
    st.miter_limit = 10.0;
    let expanded = expand_stroke_to_path_px(&hairpin, &st, &budget).unwrap();
    let bounds = expanded.control_bounds_px();
    assert!(
        bounds.min_x >= 0.0
            && bounds.max_x <= 200.0
            && bounds.min_y >= 10.0
            && bounds.max_y <= 80.0,
        "concave inner-corner clamp must prevent runaway spikes: {:?}",
        bounds
    );

    let all_16 = [
        BlendMode::SrcOver,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::ColorDodge,
        BlendMode::ColorBurn,
        BlendMode::HardLight,
        BlendMode::SoftLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];
    for mode in all_16 {
        let mut px = [200u8, 100, 50, 255];
        blend_pixel_rgba8(&mut px, [50, 100, 200, 255], 255, mode);
        assert_eq!(px[3], 255);
    }
    let mut diff_px = [200u8, 100, 50, 255];
    blend_pixel_rgba8(
        &mut diff_px,
        [50, 100, 200, 255],
        255,
        BlendMode::Difference,
    );
    assert_eq!(diff_px, [150, 0, 150, 255]);

    let mut page_sh = make_blank_page(200.0, 160.0);
    let mut contact_node = DrawableNode::new(
        ObjectId(501),
        DrawableTransformSpec::from_xywh(20.0, 20.0, 60.0, 50.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::WHITE),
        stroke: None,
        shadow: Some(DropShadowSpec {
            color: ColorRgba8::BLACK,
            angle_deg: 270.0,
            offset_pt: 8.0,
            blur_radius_pt: 4.0,
            opacity: 0.7,
        }),
        ..DrawableGraphicStyle::default()
    });
    contact_node.ext.shadow_details = Some(ShadowDetails {
        kind: ShadowKind::Contact,
        contact_height: 0.3,
        contact_offset: 0.2,
        contact_perspective: 0.2,
        curve: 0.0,
    });
    let mut curved_node = contact_node.clone();
    curved_node.id = ObjectId(502);
    curved_node.transform = DrawableTransformSpec::from_xywh(110.0, 20.0, 60.0, 50.0);
    curved_node.ext.shadow_details = Some(ShadowDetails {
        kind: ShadowKind::Curved,
        curve: 0.8,
        ..ShadowDetails::default()
    });
    page_sh.drawable_scene.push_node(contact_node);
    page_sh.drawable_scene.push_node(curved_node);
    let (img_c_sh, _) = render_page_scene_rgba(&page_sh, &cfg, &budget).unwrap();
    assert!(
        img_c_sh.pixel_rgba(50, 80)[0] < 245,
        "contact shadow must render below left box"
    );
    assert!(
        img_c_sh.pixel_rgba(116, 80)[0] < 245,
        "curved shadow must render below right box"
    );

    let gray_png = make_two_half_png(24, 24, [100, 100, 100, 255], [100, 100, 100, 255]);
    let mut assets = BTreeMap::new();
    assets.insert("gray.png".to_string(), gray_png);
    let shared_gray = Arc::new(assets);

    let mut page_raw = make_blank_page(100.0, 100.0);
    page_raw.raw_media_assets = Arc::clone(&shared_gray);
    let mut raw_media = RasterMediaSpec::new("gray.png", 10);
    raw_media.uses_prebaked_adjustments = false;
    raw_media.adjustments = ImageAdjustments {
        brightness: 0.35,
        ..ImageAdjustments::default()
    };
    raw_media.extra_mut().extra_adjustments = ExtendedImageAdjustments {
        shadows: 0.6,
        highlights: 0.2,
        denoise: 0.3,
        enhance: false,
    };
    page_raw.drawable_scene.push_node(
        DrawableNode::new(
            ObjectId(503),
            DrawableTransformSpec::from_xywh(10.0, 10.0, 60.0, 60.0),
            DrawableContent::RasterMedia(raw_media.clone()),
        )
        .with_style(DrawableGraphicStyle::pages_image_frame()),
    );

    let mut page_prebaked = make_blank_page(100.0, 100.0);
    page_prebaked.raw_media_assets = Arc::clone(&shared_gray);
    let mut baked_media = raw_media;
    baked_media.uses_prebaked_adjustments = true;
    page_prebaked.drawable_scene.push_node(
        DrawableNode::new(
            ObjectId(504),
            DrawableTransformSpec::from_xywh(10.0, 10.0, 60.0, 60.0),
            DrawableContent::RasterMedia(baked_media),
        )
        .with_style(DrawableGraphicStyle::pages_image_frame()),
    );
    let (img_raw, _) = render_page_scene_rgba(&page_raw, &cfg, &budget).unwrap();
    let (img_baked, _) = render_page_scene_rgba(&page_prebaked, &cfg, &budget).unwrap();
    assert!(
        img_raw.pixel_rgba(40, 40)[0] > img_baked.pixel_rgba(40, 40)[0] + 40,
        "raw adjustments must brighten unbaked image ({:?}) while prebaked stays unchanged ({:?})",
        img_raw.pixel_rgba(40, 40),
        img_baked.pixel_rgba(40, 40)
    );

    let mut page_misc = make_blank_page(220.0, 160.0);
    let mut movie_media = RasterMediaSpec::new("missing_poster.png", 99);
    movie_media.is_movie_poster = true;
    let mut movie_node = DrawableNode::new(
        ObjectId(505),
        DrawableTransformSpec::from_xywh(16.0, 30.0, 80.0, 60.0),
        DrawableContent::RasterMedia(movie_media),
    )
    .with_style(DrawableGraphicStyle::pages_image_frame());
    movie_node.ext.caption_meta = Some(DrawableCaptionMeta {
        title: Some("Clip Title".to_string()),
        caption: Some("Clip Caption".to_string()),
        ..DrawableCaptionMeta::default()
    });
    page_misc.drawable_scene.push_node(movie_node);

    let inline_svg_bytes = br##"<svg viewBox="0 0 40 40"><rect x="4" y="4" width="32" height="32" fill="#E11D48"/></svg>"##;
    let parsed_svg = parse_svg_subset(inline_svg_bytes, &budget).unwrap();
    let mut svg_media = RasterMediaSpec::new("inline_icon.svg", 100);
    svg_media.extra_mut().inline_svg = Some(parsed_svg);
    let mut svg_node = DrawableNode::new(
        ObjectId(506),
        DrawableTransformSpec::from_xywh(120.0, 30.0, 64.0, 64.0),
        DrawableContent::RasterMedia(svg_media),
    )
    .with_style(DrawableGraphicStyle::pages_image_frame());
    svg_node.ext.blend_mode = ExtendedBlendMode::Normal;
    page_misc.drawable_scene.push_node(svg_node);

    let (img_misc, _) = render_page_scene_rgba(&page_misc, &cfg, &budget).unwrap();
    let play_center = img_misc.pixel_rgba(56, 60);
    assert!(
        play_center[0] > 200 && play_center[1] > 200 && play_center[2] > 200,
        "movie placeholder center play icon must be bright white: {:?}",
        play_center
    );
    let svg_center = img_misc.pixel_rgba(152, 62);
    assert!(
        svg_center[0] > 200 && svg_center[1] < 60,
        "inline SVG f23 must rasterize crimson rect: {:?}",
        svg_center
    );
}

#[test]
fn p0_11_isolated_group_recursion_enforces_security_budget_group_depth() {
    let cfg = RasterConfig::with_dpi(72).with_force_procedural_glyphs(true);
    let leaf_a = DrawableNode::new(
        ObjectId(601),
        DrawableTransformSpec::from_xywh(10.0, 10.0, 40.0, 40.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::rgb(220, 40, 40)),
        ..DrawableGraphicStyle::default()
    });
    let leaf_b = DrawableNode::new(
        ObjectId(602),
        DrawableTransformSpec::from_xywh(20.0, 20.0, 40.0, 40.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::rgb(40, 40, 220)),
        ..DrawableGraphicStyle::default()
    });

    let mut nested = DrawableNode::new(
        ObjectId(610),
        DrawableTransformSpec::from_xywh(0.0, 0.0, 100.0, 100.0),
        DrawableContent::Group {
            children: vec![leaf_a, leaf_b],
        },
    )
    .with_style(DrawableGraphicStyle {
        opacity: 0.6,
        ..DrawableGraphicStyle::default()
    });
    for level in 1..=4u64 {
        nested = DrawableNode::new(
            ObjectId(610 + level),
            DrawableTransformSpec::from_xywh(0.0, 0.0, 100.0, 100.0),
            DrawableContent::Group {
                children: vec![nested.clone(), nested],
            },
        )
        .with_style(DrawableGraphicStyle {
            opacity: 0.85,
            ..DrawableGraphicStyle::default()
        });
    }

    let mut page = make_blank_page(120.0, 120.0);
    page.drawable_scene.push_node(nested);

    let tight_budget = SecurityBudget::strict_default().with_max_drawable_group_depth(2);
    let err = render_page_scene_rgba(&page, &cfg, &tight_budget).unwrap_err();
    assert!(
        matches!(err, RasterError::Budget(_)),
        "nested isolated groups exceeding max_drawable_group_depth must fail closed: {:?}",
        err
    );
}

#[test]
fn drawable_ext_auto_enhance_rich_text_wrap_captions_arrowheads_and_transform_gradient() {
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(72).with_force_procedural_glyphs(true);

    let mut low_contrast = vec![0u8; 16 * 16 * 4];
    for (idx, chunk) in low_contrast.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let v = 90u8 + ((idx % 16) as u8) * 3;
        chunk.copy_from_slice(&[v, v.saturating_add(5), v.saturating_sub(5), 255]);
    }
    let lc_png = RasterImage::new_rgba(16, 16, low_contrast)
        .unwrap()
        .to_png_bytes()
        .unwrap();
    let mut assets = BTreeMap::new();
    assets.insert("lc.png".to_string(), lc_png);

    let mut page = make_blank_page(260.0, 260.0);
    page.raw_media_assets = Arc::new(assets);

    let mut enh_media = RasterMediaSpec::new("lc.png", 1);
    enh_media.uses_prebaked_adjustments = false;
    enh_media.extra_mut().extra_adjustments = ExtendedImageAdjustments {
        highlights: 0.25,
        shadows: 0.25,
        denoise: 0.4,
        enhance: true,
    };
    page.drawable_scene.push_node(
        DrawableNode::new(
            ObjectId(701),
            DrawableTransformSpec::from_xywh(10.0, 10.0, 64.0, 64.0),
            DrawableContent::RasterMedia(enh_media),
        )
        .with_style(DrawableGraphicStyle::pages_image_frame()),
    );

    let mut rich_shape = DrawableNode::new(
        ObjectId(702),
        DrawableTransformSpec::from_xywh(90.0, 30.0, 130.0, 90.0).with_rotation(5.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::LinearGradient {
            angle_deg: 0.0,
            stops: vec![
                GradientStop::new(0.0, ColorRgba8::rgb(255, 240, 200)),
                GradientStop::new(1.0, ColorRgba8::rgb(200, 220, 255)),
            ],
            opacity: 1.0,
        },
        stroke: Some(DrawableStroke::solid(ColorRgba8::SLATE_900, 1.5)),
        ..DrawableGraphicStyle::default()
    });
    rich_shape.ext.transform_gradient = Some(pgx2_drawable::TransformGradientGeometry {
        start_norm: PointF32::new(0.0, 0.0),
        end_norm: PointF32::new(1.0, 1.0),
        base_size: (130.0, 90.0),
        is_radial: false,
    });
    rich_shape.ext.rich_text = Some(ShapeRichText {
        paragraphs: vec![
            ShapeRichTextParagraph {
                alignment: ShapeTextAlignment::Center,
                space_before_pt: 2.0,
                space_after_pt: 3.0,
                line_spacing_multiple: 1.15,
                runs: vec![
                    ShapeRichTextRun {
                        text: "SuperLongUnbreakableTokenForWrapCheck ".to_string(),
                        font_family: Some("HelveticaNeue".to_string()),
                        font_size_pt: Some(11.0),
                        bold: true,
                        italic: true,
                        underline: true,
                        strikethrough: true,
                        color: Some(ColorRgba8::rgb(20, 40, 120)),
                        background_color: Some(ColorRgba8::rgba(255, 245, 150, 200)),
                        baseline_shift_pt: 1.5,
                    },
                    ShapeRichTextRun {
                        text: "SecondRun".to_string(),
                        font_family: None,
                        font_size_pt: Some(10.0),
                        bold: false,
                        italic: false,
                        underline: false,
                        strikethrough: false,
                        color: None,
                        background_color: None,
                        baseline_shift_pt: 0.0,
                    },
                ],
            },
            ShapeRichTextParagraph {
                alignment: ShapeTextAlignment::Left,
                space_before_pt: 0.0,
                space_after_pt: 0.0,
                line_spacing_multiple: 1.0,
                runs: vec![ShapeRichTextRun {
                    text: "Inherited continuation line".to_string(),
                    font_family: None,
                    font_size_pt: None,
                    bold: false,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                    color: None,
                    background_color: None,
                    baseline_shift_pt: 0.0,
                }],
            },
            ShapeRichTextParagraph {
                alignment: ShapeTextAlignment::Right,
                space_before_pt: 1.0,
                space_after_pt: 0.0,
                line_spacing_multiple: 1.0,
                runs: vec![ShapeRichTextRun {
                    text: "Right Aligned".to_string(),
                    font_family: None,
                    font_size_pt: Some(9.5),
                    bold: false,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                    color: Some(ColorRgba8::SLATE_900),
                    background_color: None,
                    baseline_shift_pt: 0.0,
                }],
            },
        ],
    });
    rich_shape.ext.caption_meta = Some(DrawableCaptionMeta {
        title: Some("Fallback Title".to_string()),
        caption: Some("Fallback Caption".to_string()),
        title_rich: Some(ShapeRichText {
            paragraphs: vec![ShapeRichTextParagraph {
                alignment: ShapeTextAlignment::Center,
                space_before_pt: 0.0,
                space_after_pt: 0.0,
                line_spacing_multiple: 1.0,
                runs: vec![ShapeRichTextRun {
                    text: "Rich Title".to_string(),
                    font_family: None,
                    font_size_pt: Some(10.0),
                    bold: true,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                    color: Some(ColorRgba8::SLATE_900),
                    background_color: None,
                    baseline_shift_pt: 0.0,
                }],
            }],
        }),
        caption_rich: Some(ShapeRichText {
            paragraphs: vec![ShapeRichTextParagraph {
                alignment: ShapeTextAlignment::Center,
                space_before_pt: 0.0,
                space_after_pt: 0.0,
                line_spacing_multiple: 1.0,
                runs: vec![ShapeRichTextRun {
                    text: "Rich Caption".to_string(),
                    font_family: None,
                    font_size_pt: Some(9.0),
                    bold: false,
                    italic: true,
                    underline: false,
                    strikethrough: false,
                    color: Some(ColorRgba8::SLATE_600),
                    background_color: None,
                    baseline_shift_pt: 0.0,
                }],
            }],
        }),
        ..DrawableCaptionMeta::default()
    });
    page.drawable_scene.push_node(rich_shape);

    let mut open_curve = BezierPath::new();
    open_curve.move_to(0.0, 20.0);
    open_curve.quad_to(30.0, 0.0, 60.0, 20.0);
    open_curve.cubic_to(80.0, 40.0, 100.0, 0.0, 120.0, 20.0);
    let mut arrow_node = DrawableNode::new(
        ObjectId(703),
        DrawableTransformSpec::from_xywh(20.0, 170.0, 120.0, 40.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::CustomBezier {
                path: open_curve,
                fill_rule: FillRule::NonZero,
            },
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: Some(DrawableStroke::solid(ColorRgba8::rgb(180, 20, 40), 2.5)),
        ..DrawableGraphicStyle::default()
    });
    arrow_node.ext.start_line_end = Some(NativeLineEndSpec {
        kind: ArrowheadKind::Circle,
        path: None,
        end_point: PointF32::ZERO,
        is_filled: false,
        line_join: LineJoin::Round,
        scale: 1.2,
        identifier: "OpenCircle".to_string(),
    });
    arrow_node.ext.end_line_end = Some(NativeLineEndSpec {
        kind: ArrowheadKind::Diamond,
        path: None,
        end_point: PointF32::ZERO,
        is_filled: true,
        line_join: LineJoin::Miter,
        scale: 1.0,
        identifier: "Diamond".to_string(),
    });
    page.drawable_scene.push_node(arrow_node);

    let (rendered, _) = render_page_scene_rgba(&page, &cfg, &budget).unwrap();
    assert!(count_non_background_pixels(&rendered, ColorRgba8::WHITE, 8) > 1_000);
}

#[test]
fn reflection_calibrates_gap_curve_and_supports_zero_height_horizontal_line() {
    let def_refl = ReflectionSpec::default();
    assert!((def_refl.gap_pt - 1.0).abs() < 1e-5);
    assert!((def_refl.fade_height_ratio - 0.40).abs() < 1e-5);

    let budget = SecurityBudget::strict_default();
    let mut cfg = RasterConfig::default();
    cfg.dpi = 96;
    cfg.force_procedural_glyphs = true;

    let mut page = make_blank_page(260.0, 220.0);
    let solid_rect = DrawableNode::new(
        ObjectId(8101),
        DrawableTransformSpec::from_xywh(30.0, 20.0, 120.0, 90.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::BLACK),
        stroke: None,
        reflection: Some(ReflectionSpec {
            opacity: 0.50,
            ..ReflectionSpec::default()
        }),
        ..DrawableGraphicStyle::default()
    });
    page.drawable_scene.push_node(solid_rect);

    let mut hline = BezierPath::new();
    hline.move_to(0.0, 0.0).line_to(180.0, 0.0);
    let line_node = DrawableNode::new(
        ObjectId(8102),
        DrawableTransformSpec::from_xywh(30.0, 180.0, 180.0, 0.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::CustomBezier {
                path: hline,
                fill_rule: FillRule::NonZero,
            },
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: Some(DrawableStroke::solid(ColorRgba8::BLACK, 2.0)),
        reflection: Some(ReflectionSpec {
            opacity: 0.40,
            ..ReflectionSpec::default()
        }),
        ..DrawableGraphicStyle::default()
    });
    page.drawable_scene.push_node(line_node);

    let (img, _) = render_page_scene_rgba(&page, &cfg, &budget).unwrap();

    let top_refl_px = img.pixel_rgba(100, 149);
    assert!(
        top_refl_px[0] < 160,
        "solid shape reflection must start immediately after 1pt gap (no stroke_pad double gap), got {:?}",
        top_refl_px
    );
    let mid_refl_px = img.pixel_rgba(100, 172);
    assert!(
        mid_refl_px[0] > 200 && mid_refl_px[0] < 245,
        "reflection midpoint must follow gamma decay (~216 vs linear 191), got {:?}",
        mid_refl_px
    );

    let line_refl_darkest = (242..=245)
        .map(|y| img.pixel_rgba(120, y)[0])
        .min()
        .unwrap_or(255);
    assert!(
        line_refl_darkest < 245,
        "zero-height stroked horizontal line must emit visible reflection pixels below 1pt gap, got min luma {}",
        line_refl_darkest
    );
}
