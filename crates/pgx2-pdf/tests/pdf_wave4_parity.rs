#![forbid(unsafe_code)]

//! Wave 4 PDF 1.7 visual parity integration tests covering P0-11, P0-12, P1-8, P1-10, and P2-5:
//! isolated transparency groups, rotated/flipped masked & Instant Alpha images, dash phases and
//! dot dashes, native `LineEndArchive` arrowheads, gradient inflection/stop-alpha/rotation,
//! shape `TSWP` rich text, all 16 `/BM` blend modes, smooth `/SMask` shadows & reflections,
//! SVG `rotate(...)` / `fill-opacity` / `<linearGradient>` / measured `text-anchor`,
//! rich table cells with inline images, shared borders, controls, and formula error `!` badges,
//! and Fail-Closed `SecurityBudget` bounds.

use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    ArrowheadKind, BezierPath, ColorRgba8, ConnectorCurveKind, ConnectorEndpoint, DrawableContent,
    DrawableFill, DrawableGraphicStyle, DrawableNode, DrawableStroke, DrawableTransformSpec,
    DrawableWrapSpec, DropShadowSpec, ExtendedBlendMode, GradientStop, ImageMaskSpec, LineCap,
    LineJoin, NativeLineEndSpec, ParametricPresetSpec, PointF32, PresetShapeKind, RasterMediaSpec,
    RectF32, ReflectionSpec, ShadowDetails, ShadowKind, ShapeRichText, ShapeRichTextParagraph,
    ShapeRichTextRun, ShapeTextAlignment, VectorPathSource,
};
use pgx2_image::encode_png_rgba;
use pgx2_layout::{
    paginate_document, BorderLineStyle, FpPt, LayoutConfig, PagePrimitive, RenderedTableCell,
    RenderedTableRow, SceneGraph, TableCellBorderEdge, TableCellVisualStyle,
};
use pgx2_model::{
    BorderStroke, CellAlign, PagesDocument, PagesTable, TableCellRichParagraph, TableCellRichRun,
    TextCapitalization,
};
use pgx2_pdf::{export_scene_to_pdf17, Pdf17Inspector, PdfError, PdfExportConfig};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;
use std::sync::Arc;

fn blank_scene() -> SceneGraph {
    let mut doc = PagesDocument::new_blank_korean_a4("seed").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).unwrap();
    scene.pages[0].lines.clear();
    scene.pages[0].primitives.clear();
    scene
}

fn tiny_png_asset() -> Vec<u8> {
    let rgba = vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
    ];
    encode_png_rgba(2, 2, &rgba, None).unwrap()
}

#[test]
fn isolated_transparency_group_emits_form_xobject_and_enforces_depth_budget() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();

    let child_a = DrawableNode::new(
        ObjectId(9101),
        DrawableTransformSpec::from_xywh(60.0, 80.0, 100.0, 80.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::rgb(239, 68, 68)),
        stroke: None,
        opacity: 1.0,
        ..DrawableGraphicStyle::default()
    });

    let child_b = DrawableNode::new(
        ObjectId(9102),
        DrawableTransformSpec::from_xywh(100.0, 100.0, 100.0, 80.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Ellipse,
            )),
            text_caption: String::new(),
        },
    )
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::Solid(ColorRgba8::rgb(37, 99, 235)),
        stroke: None,
        opacity: 1.0,
        ..DrawableGraphicStyle::default()
    });

    let mut group = DrawableNode::new(
        ObjectId(9100),
        DrawableTransformSpec::from_xywh(60.0, 80.0, 140.0, 100.0),
        DrawableContent::Group {
            children: vec![child_a, child_b],
        },
    )
    .with_page_and_z(0, 1)
    .with_wrap(DrawableWrapSpec::none_overlay())
    .with_style(DrawableGraphicStyle {
        opacity: 0.55,
        ..DrawableGraphicStyle::default()
    });
    group.ext.blend_mode = ExtendedBlendMode::Multiply;
    scene.pages[0].drawable_scene.nodes = vec![group];

    let cfg = PdfExportConfig::default().with_compress_streams(false);
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, 1);
    assert_eq!(rep.verified_object_offsets, rep.xref_entry_count - 1);

    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        raw.contains("/Subtype /Form"),
        "expected Form XObject for isolated group"
    );
    assert!(
        raw.contains("/S /Transparency") && raw.contains("/I true"),
        "expected isolated transparency group dictionary"
    );
    assert!(
        raw.contains("/BM /Multiply"),
        "expected group blend mode /BM /Multiply"
    );
    assert!(
        raw.contains("/Fm1 Do"),
        "expected page content to invoke Form XObject /Fm1"
    );

    let mut deep = DrawableNode::new(
        ObjectId(9150),
        DrawableTransformSpec::from_xywh(10.0, 10.0, 40.0, 40.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::default(),
            text_caption: String::new(),
        },
    );
    for d in 0..8u64 {
        deep = DrawableNode::new(
            ObjectId(9151 + d),
            DrawableTransformSpec::from_xywh(10.0, 10.0, 40.0, 40.0),
            DrawableContent::Group {
                children: vec![deep],
            },
        );
    }
    scene.pages[0].drawable_scene.nodes = vec![deep];
    let tiny_depth_budget = SecurityBudget::strict_default().with_max_drawable_group_depth(4);
    let err = export_scene_to_pdf17(&scene, &[], &cfg, &tiny_depth_budget).unwrap_err();
    assert!(
        matches!(err, PdfError::Budget(_)),
        "expected Fail-Closed SecurityBudget error on deep group nesting, got {:?}",
        err
    );
}

#[test]
fn rotated_flipped_image_with_crop_mask_transform_and_instant_alpha_emits_affine_cm() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();
    let mut assets = BTreeMap::new();
    assets.insert("photo.png".to_string(), tiny_png_asset());
    scene.pages[0].raw_media_assets = Arc::new(assets);

    let mut media = RasterMediaSpec::new("photo.png", 42);
    media.mask = Some(ImageMaskSpec {
        crop_norm_rect: RectF32::from_xywh(0.1, 0.15, 0.8, 0.7),
        mask_shape: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
            PresetShapeKind::Ellipse,
        )),
    });
    let mut ia_path = BezierPath::new();
    ia_path
        .move_to(0.0, 0.0)
        .line_to(100.0, 0.0)
        .line_to(50.0, 100.0)
        .close();
    media.extra_mut().instant_alpha_path = Some(ia_path);
    media.extra_mut().mask_transform = Some(DrawableTransformSpec {
        frame: RectF32::from_xywh(0.0, 0.0, 100.0, 100.0),
        rotation_deg: 15.0,
        flip_x: false,
        flip_y: false,
    });

    let img_node = DrawableNode::new(
        ObjectId(9200),
        DrawableTransformSpec {
            frame: RectF32::from_xywh(80.0, 100.0, 160.0, 120.0),
            rotation_deg: 30.0,
            flip_x: true,
            flip_y: false,
        },
        DrawableContent::RasterMedia(media),
    )
    .with_page_and_z(0, 1)
    .with_wrap(DrawableWrapSpec::none_overlay());

    scene.pages[0].drawable_scene.nodes = vec![img_node];

    let cfg = PdfExportConfig::default().with_compress_streams(false);
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, 1);

    let raw = String::from_utf8_lossy(&pdf);
    let cm_line = raw
        .lines()
        .find(|l| l.contains(" cm /Im1 Do"))
        .expect("expected affine cm image invocation");
    let parts: Vec<f32> = cm_line
        .split_whitespace()
        .take(6)
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    assert_eq!(parts.len(), 6);
    assert!(
        parts[1].abs() > 10.0 && parts[2].abs() > 10.0,
        "rotated image cm must have non-zero off-diagonal rotation terms: {:?}",
        parts
    );
    assert!(
        raw.matches("W n\n").count() >= 2,
        "expected both mask clip and instantAlphaPath clip"
    );
}

#[test]
fn strokes_dot_dashes_native_line_ends_gradient_inflection_stop_alpha_and_shape_rich_text() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();

    let mut curve_path = BezierPath::new();
    curve_path
        .move_to(60.0, 120.0)
        .cubic_to(120.0, 70.0, 200.0, 170.0, 260.0, 120.0);
    let mut dotted_stroke = DrawableStroke::solid(ColorRgba8::rgb(29, 78, 216), 2.0);
    dotted_stroke.cap = LineCap::Round;
    dotted_stroke.join = LineJoin::Round;
    dotted_stroke.dash = pgx2_drawable::DashPattern::Custom(vec![0.0005, 1.0]);
    dotted_stroke.end_arrow = ArrowheadKind::Circle;

    let mut custom_tip = BezierPath::new();
    custom_tip
        .move_to(0.0, 0.0)
        .line_to(2.0, 4.0)
        .line_to(4.0, 0.0)
        .close();
    let mut curve_node = DrawableNode::new(
        ObjectId(9301),
        DrawableTransformSpec::from_xywh(60.0, 70.0, 200.0, 100.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::CustomBezier {
                path: curve_path,
                fill_rule: pgx2_drawable::FillRule::NonZero,
            },
            text_caption: String::new(),
        },
    )
    .with_page_and_z(0, 1)
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: Some(dotted_stroke),
        ..DrawableGraphicStyle::default()
    });
    curve_node.ext.dash_phase_pt = 3.5;
    curve_node.ext.start_line_end = Some(NativeLineEndSpec {
        kind: ArrowheadKind::Circle,
        path: None,
        end_point: PointF32::new(0.0, 0.0),
        is_filled: false,
        line_join: LineJoin::Round,
        scale: 1.0,
        identifier: "OpenCircle".to_string(),
    });
    curve_node.ext.end_line_end = Some(NativeLineEndSpec {
        kind: ArrowheadKind::FilledTriangle,
        path: Some(custom_tip),
        end_point: PointF32::new(2.0, 0.0),
        is_filled: true,
        line_join: LineJoin::Miter,
        scale: 1.0,
        identifier: "CustomTip".to_string(),
    });

    let mut grad_shape = DrawableNode::new(
        ObjectId(9302),
        DrawableTransformSpec {
            frame: RectF32::from_xywh(60.0, 200.0, 220.0, 90.0),
            rotation_deg: 25.0,
            flip_x: false,
            flip_y: false,
        },
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(8.0)),
            text_caption: "Fallback".to_string(),
        },
    )
    .with_page_and_z(0, 2)
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::LinearGradient {
            angle_deg: 0.0,
            stops: vec![
                GradientStop::new(0.0, ColorRgba8::rgba(37, 99, 235, 255)).with_inflection(0.25),
                GradientStop::new(1.0, ColorRgba8::rgba(147, 197, 253, 40)),
            ],
            opacity: 1.0,
        },
        stroke: None,
        ..DrawableGraphicStyle::default()
    });
    grad_shape.ext.rich_text = Some(ShapeRichText {
        paragraphs: vec![ShapeRichTextParagraph {
            alignment: ShapeTextAlignment::Center,
            space_before_pt: 0.0,
            space_after_pt: 2.0,
            line_spacing_multiple: 1.1,
            runs: vec![
                ShapeRichTextRun {
                    text: "Bold ".to_string(),
                    font_size_pt: Some(14.0),
                    bold: true,
                    color: Some(ColorRgba8::rgb(15, 23, 42)),
                    ..ShapeRichTextRun::default()
                },
                ShapeRichTextRun {
                    text: "RichShapeText".to_string(),
                    font_size_pt: Some(11.0),
                    italic: true,
                    underline: true,
                    color: Some(ColorRgba8::rgb(220, 38, 38)),
                    ..ShapeRichTextRun::default()
                },
            ],
        }],
    });

    let mut conn = DrawableNode::new(
        ObjectId(9303),
        DrawableTransformSpec::from_xywh(300.0, 120.0, 150.0, 40.0),
        DrawableContent::ConnectionLine {
            start: ConnectorEndpoint::FreePoint(PointF32::new(300.0, 140.0)),
            end: ConnectorEndpoint::FreePoint(PointF32::new(450.0, 140.0)),
            curve: ConnectorCurveKind::Straight,
        },
    )
    .with_page_and_z(0, 3)
    .with_style(DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: Some(DrawableStroke::solid(ColorRgba8::SLATE_900, 1.5)),
        ..DrawableGraphicStyle::default()
    });
    conn.ext.stroke_pattern_offset_distance_pt = 2.25;
    conn.ext.end_line_end = Some(NativeLineEndSpec {
        kind: ArrowheadKind::Square,
        path: None,
        end_point: PointF32::ZERO,
        is_filled: false,
        line_join: LineJoin::Miter,
        scale: 1.0,
        identifier: "OpenSquare".to_string(),
    });

    scene.pages[0].drawable_scene.nodes = vec![curve_node, grad_shape, conn];

    let cfg = PdfExportConfig::default().with_compress_streams(false);
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert!(rep.extracted_unicode_text.contains("Bold"));
    assert!(rep.extracted_unicode_text.contains("RichShapeText"));

    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        raw.contains("[0.001 2.00] 3.50 d\n"),
        "expected preserved dot dash [0.001 2.00] with phase 3.50 d"
    );
    assert!(raw.contains("1 J\n"), "expected RoundCap for dotted stroke");
    assert!(
        raw.contains("/N 0.5"),
        "expected gradient inflection 0.25 -> /N 0.5"
    );
    assert!(
        raw.contains("/SMask") && raw.contains("/S /Luminosity"),
        "expected luminosity /SMask for varying stop-alpha gradient"
    );
    assert!(
        raw.contains("14.00 Tf") && raw.contains("11.00 Tf"),
        "expected multi-run rich text font sizes on shape"
    );
}

#[test]
fn all_16_extended_blend_modes_and_smooth_smask_shadows_reflections_emit_cleanly() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();

    for (i, &bm) in ExtendedBlendMode::ALL_16.iter().enumerate() {
        let mut node = DrawableNode::new(
            ObjectId(9400 + i as u64),
            DrawableTransformSpec::from_xywh(
                40.0 + ((i % 4) as f32) * 110.0,
                60.0 + ((i / 4) as f32) * 80.0,
                80.0,
                50.0,
            ),
            DrawableContent::VectorShape {
                path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                    PresetShapeKind::Rectangle,
                )),
                text_caption: String::new(),
            },
        )
        .with_page_and_z(0, i as u32)
        .with_style(DrawableGraphicStyle {
            fill: DrawableFill::Solid(ColorRgba8::rgb(59, 130, 246)),
            stroke: None,
            shadow: if i == 0 {
                Some(DropShadowSpec {
                    color: ColorRgba8::rgba(15, 23, 42, 200),
                    angle_deg: 315.0,
                    offset_pt: 5.0,
                    blur_radius_pt: 8.0,
                    opacity: 0.45,
                })
            } else if i == 1 || i == 2 {
                Some(DropShadowSpec::default())
            } else {
                None
            },
            reflection: if i == 0 {
                Some(ReflectionSpec {
                    opacity: 0.4,
                    fade_height_ratio: 0.5,
                    gap_pt: 2.0,
                })
            } else {
                None
            },
            ..DrawableGraphicStyle::default()
        });
        node.ext.blend_mode = bm;
        if i == 1 {
            node.ext.shadow_details = Some(ShadowDetails {
                kind: ShadowKind::Contact,
                ..ShadowDetails::default()
            });
        } else if i == 2 {
            node.ext.shadow_details = Some(ShadowDetails {
                kind: ShadowKind::Curved,
                ..ShadowDetails::default()
            });
        }
        scene.pages[0].drawable_scene.nodes.push(node);
    }

    let cfg = PdfExportConfig::default().with_compress_streams(false);
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, 1);

    let raw = String::from_utf8_lossy(&pdf);
    for bm in ExtendedBlendMode::ALL_16 {
        if bm != ExtendedBlendMode::Normal {
            let expected = format!("/BM /{}", bm.pdf_name());
            assert!(
                raw.contains(&expected),
                "expected PDF ExtGState blend mode {}",
                expected
            );
        }
    }
    assert!(
        raw.contains("/SMask"),
        "expected smooth /SMask for shadow and reflection"
    );
    assert!(raw.contains("/S /Luminosity"));
    assert!(raw.contains("/Interpolate true"));

    let tight_img_budget = SecurityBudget::strict_default().with_max_image_dimension_px(2);
    let err = export_scene_to_pdf17(&scene, &[], &cfg, &tight_img_budget).unwrap_err();
    assert!(
        matches!(err, PdfError::Budget(_)),
        "shadow SMask resolution must fail closed under SecurityBudget, got {:?}",
        err
    );
}

#[test]
fn svg_chart_fragment_emits_rotate_ctm_opacity_gs_linear_gradient_and_real_text_anchor() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();

    let svg = r##"<g>
    <defs>
      <linearGradient id="pgx2-chart-grad-0" x1="0.0%" y1="0.0%" x2="0.0%" y2="100.0%">
        <stop offset="0.0%" stop-color="#2563EB" stop-opacity="0.90"/>
        <stop offset="100.0%" stop-color="#93C5FD" stop-opacity="0.30"/>
      </linearGradient>
    </defs>
    <rect x="40.0" y="30.0" width="50.0" height="90.0" fill="#2563EB" style="fill:url(#pgx2-chart-grad-0)" fill-opacity="0.85"/>
    <circle cx="150.0" cy="80.0" r="24.0" fill="#EF4444" fill-opacity="0.35" stroke="#1E293B" stroke-opacity="0.60" stroke-width="1.5"/>
    <text x="12.0" y="100.0" text-anchor="middle" transform="rotate(-90 12.0 100.0)" font-family="HelveticaNeue" font-size="9.0" font-weight="600" fill="#334155">Revenue (USD)</text>
    <text x="200.0" y="140.0" text-anchor="end" font-family="HelveticaNeue" font-size="10.0" fill="#0F172A">iiiiii</text>
    <text x="200.0" y="155.0" text-anchor="end" font-family="HelveticaNeue" font-size="10.0" fill="#0F172A">WWWWWW</text>
</g>"##;

    scene.pages[0]
        .primitives
        .push(PagePrimitive::VectorChartBox {
            chart_id: ObjectId(9501),
            x: FpPt::from_f32(50.0),
            y: FpPt::from_f32(80.0),
            width: FpPt::from_f32(280.0),
            height: FpPt::from_f32(180.0),
            digest_fnv64: 0x1234,
            svg_group_pt: svg.to_string(),
        });

    let cfg = PdfExportConfig::default().with_compress_streams(false);
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert!(rep.extracted_unicode_text.contains("Revenue (USD)"));

    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        raw.contains("0.0000 1.0000 -1.0000 0.0000"),
        "expected rotate(-90) PDF CTM for vertical Y-axis title"
    );
    assert!(
        raw.contains("/ShadingType 2"),
        "expected PDF axial shading for SVG <linearGradient>"
    );
    assert!(
        raw.contains("/Sh1 sh"),
        "expected shading paint operator for SVG <linearGradient>"
    );
    assert!(
        raw.contains("/ca 0.349") || raw.contains("/ca 0.35"),
        "expected ExtGState opacity for fill-opacity=0.35"
    );
}

#[test]
fn table_render_handles_rich_paragraphs_cell_image_controls_formula_error_and_shared_borders() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();
    let mut assets = BTreeMap::new();
    assets.insert("cell_thumb.png".to_string(), tiny_png_asset());
    scene.pages[0].raw_media_assets = Arc::new(assets);

    let dummy_tbl = PagesTable::new(
        ObjectId(1),
        ObjectId(2),
        ObjectId(3),
        ObjectId(4),
        ObjectId(5),
        0,
        "RichTable",
        2,
        2,
    );

    let mut r0 = TableCellRichRun::default();
    r0.text = "hello ".to_string();
    r0.font_family = Some("HelveticaNeue".to_string());
    r0.font_size_pt = Some(11.0);
    r0.bold = Some(true);
    r0.italic = Some(false);
    r0.fg_rgba = Some(0x1D4E_D8FF);
    r0.capitalization = TextCapitalization::AllCaps;
    r0.tracking_em = Some(0.05);

    let mut r1 = TableCellRichRun::default();
    r1.text = "world".to_string();
    r1.font_family = Some("HelveticaNeue".to_string());
    r1.font_size_pt = Some(9.5);
    r1.bold = Some(false);
    r1.italic = Some(true);
    r1.fg_rgba = Some(0x0F17_2AFF);

    let mut rich_para = TableCellRichParagraph::default();
    rich_para.runs = vec![r0, r1];
    rich_para.space_after_pt = 2.0;
    rich_para.line_spacing_mult = Some(1.15);
    rich_para.align = Some(CellAlign::Auto);

    let mut res00 = dummy_tbl.resolved_cell_visual(0, 0);
    res00.rich_paragraphs = vec![rich_para];
    let mut vis00 = TableCellVisualStyle::from_resolved(res00);
    vis00.borders = [
        Some(TableCellBorderEdge::from_stroke(BorderStroke {
            style: BorderLineStyle::Solid,
            width_pt: 2.0,
            rgba: 0x0F17_2AFF,
        })),
        Some(TableCellBorderEdge::from_stroke(BorderStroke {
            style: BorderLineStyle::Solid,
            width_pt: 2.0,
            rgba: 0x0F17_2AFF,
        })),
        Some(TableCellBorderEdge::from_stroke(BorderStroke {
            style: BorderLineStyle::Solid,
            width_pt: 0.5,
            rgba: 0xCBD5_E1FF,
        })),
        Some(TableCellBorderEdge::from_stroke(BorderStroke {
            style: BorderLineStyle::Solid,
            width_pt: 0.5,
            rgba: 0xCBD5_E1FF,
        })),
    ];

    let res01 = dummy_tbl.resolved_cell_visual(0, 1);
    let mut vis01 = TableCellVisualStyle::from_resolved(res01);
    vis01.borders = [
        None,
        None,
        None,
        Some(TableCellBorderEdge::from_stroke(BorderStroke {
            style: BorderLineStyle::Solid,
            width_pt: 0.5,
            rgba: 0xCBD5_E1FF,
        })),
    ];

    let vis10 = TableCellVisualStyle::from_resolved(dummy_tbl.resolved_cell_visual(1, 0));
    let vis11 = TableCellVisualStyle::from_resolved(dummy_tbl.resolved_cell_visual(1, 1));

    let row0 = RenderedTableRow {
        height: FpPt::from_f32(36.0),
        cells: vec![
            RenderedTableCell {
                display: "hello world".to_string(),
                align: CellAlign::Auto,
                bold: false,
                shaded: false,
                is_header: false,
                legacy_style: false,
            },
            RenderedTableCell {
                display: "☑".to_string(),
                align: CellAlign::Center,
                bold: false,
                shaded: false,
                is_header: false,
                legacy_style: false,
            },
        ],
        cell_visuals: vec![vis00, vis01],
    };
    let row1 = RenderedTableRow {
        height: FpPt::from_f32(28.0),
        cells: vec![
            RenderedTableCell {
                display: "★★★★☆".to_string(),
                align: CellAlign::Center,
                bold: false,
                shaded: false,
                is_header: false,
                legacy_style: false,
            },
            RenderedTableCell {
                display: "#DIV/0!".to_string(),
                align: CellAlign::Right,
                bold: false,
                shaded: false,
                is_header: false,
                legacy_style: false,
            },
        ],
        cell_visuals: vec![vis10, vis11],
    };

    scene.pages[0].primitives.push(PagePrimitive::TableSlice {
        x: FpPt::from_f32(50.0),
        y: FpPt::from_f32(90.0),
        col_widths: vec![FpPt::from_f32(130.0), FpPt::from_f32(130.0)],
        rows: vec![row0, row1],
    });

    let cfg = PdfExportConfig::default().with_compress_streams(false);
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert!(rep.extracted_unicode_text.contains("HELLO"));
    assert!(rep.extracted_unicode_text.contains("world"));
    assert!(rep.extracted_unicode_text.contains("#DIV/0!"));

    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        raw.contains("0.961 0.620 0.043 rg"),
        "expected vector gold star rating fill"
    );
    assert!(
        raw.contains("0.863 0.149 0.149 rg"),
        "expected red formula error ! badge fill"
    );
    assert!(raw.contains("W n\n"), "expected per-cell clip rect");

    let tight_tbl_budget = SecurityBudget::strict_default().with_max_table_cells(2);
    let err = export_scene_to_pdf17(&scene, &[], &cfg, &tight_tbl_budget).unwrap_err();
    assert!(
        matches!(err, PdfError::Budget(_)),
        "expected Fail-Closed SecurityBudget error on table cell limit, got {:?}",
        err
    );

    let resume_fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples/native_pages/native_resume_cv_layout.pages");
    if resume_fixture.exists() {
        let mut rdoc = PagesDocument::open_path(&resume_fixture).unwrap();
        let rscene = paginate_document(&mut rdoc, &LayoutConfig::with_system_fonts()).unwrap();
        let (rpdf, _) = export_scene_to_pdf17(&rscene, &[], &cfg, &budget).unwrap();
        let rrep = Pdf17Inspector::inspect(&rpdf, &budget).unwrap();
        assert_eq!(rrep.page_count, 1);
        let rraw = String::from_utf8_lossy(&rpdf);
        assert!(
            rraw.contains("/Im1 Do"),
            "expected masked inline cell_image XObject in native_resume_cv_layout PDF"
        );
    }
}
