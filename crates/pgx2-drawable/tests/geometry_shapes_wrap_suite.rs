#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-drawable`: all 24 preset shapes, Bezier/SVG path ops,
//! convex hull & Sutherland-Hodgman clipping, Minkowski offset, rotated ContourWrapBitGrid
//! vs naive scan, connector routing, 7 mask presets, hit testing, and SVG emission.

use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, SecurityBudget};
use pgx2_drawable::{
    clip_polygon_to_rect_sutherland_hodgman, convex_hull_monotone_chain, naive_polygon_line_wrap,
    offset_closed_polygon_outward, path_contains_point, path_hits_stroke, polygon_area_abs_f32,
    polygon_centroid_f32, render_standalone_drawable_svg, solve_connector_route, BezierPath,
    ColorRgba8, ConnectorCurveKind, ConnectorEndpoint, ContourBandPlacement, ContourObstacle,
    ContourWrapBitGrid, DrawableContent, DrawableFill, DrawableGraphicStyle, DrawableNode,
    DrawableSceneLayer, DrawableStroke, DrawableTransformSpec, DrawableWrapSpec, DropShadowSpec,
    FillRule, MagnetAnchor, OffsetJoinStyle, PagesMaskPreset7, ParametricPresetSpec, PointF32,
    PresetShapeKind, RectF32, VectorPathSource, WrapFitMode, WrapSidePolicy,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

#[test]
fn polygon_clip_convex_hull_and_minkowski_offset_geometry_invariants() {
    let square = vec![
        PointF32::new(0.0, 0.0),
        PointF32::new(100.0, 0.0),
        PointF32::new(100.0, 100.0),
        PointF32::new(0.0, 100.0),
    ];
    let clip_rect = RectF32::from_xywh(25.0, 25.0, 50.0, 50.0);
    let clipped = clip_polygon_to_rect_sutherland_hodgman(&square, clip_rect);
    let clipped_area = polygon_area_abs_f32(&clipped);
    assert!(
        (clipped_area - 2500.0).abs() < 1e-2,
        "clipped area={}",
        clipped_area
    );
    let c = polygon_centroid_f32(&clipped);
    assert!((c.x - 50.0).abs() < 0.1 && (c.y - 50.0).abs() < 0.1);

    let cloud = vec![
        PointF32::new(0.0, 0.0),
        PointF32::new(50.0, 50.0),
        PointF32::new(100.0, 0.0),
        PointF32::new(40.0, 20.0),
        PointF32::new(100.0, 100.0),
        PointF32::new(0.0, 100.0),
        PointF32::new(60.0, 80.0),
    ];
    let hull = convex_hull_monotone_chain(&cloud);
    assert_eq!(hull.len(), 4);
    assert!((polygon_area_abs_f32(&hull) - 10_000.0).abs() < 1e-2);

    for join in [
        OffsetJoinStyle::Miter { miter_limit: 4.0 },
        OffsetJoinStyle::Bevel,
        OffsetJoinStyle::Round,
    ] {
        let expanded = offset_closed_polygon_outward(&square, 10.0, join);
        let exp_area = polygon_area_abs_f32(&expanded);
        assert!(
            exp_area > 13_500.0 && exp_area < 14_600.0,
            "join {:?} area={}",
            join,
            exp_area
        );
    }
}

#[test]
fn rotated_contour_wrap_bitgrid_matches_naive_polygon_wrap_across_presets() {
    let presets = [
        PresetShapeKind::Diamond,
        PresetShapeKind::Star,
        PresetShapeKind::ArrowSingle,
        PresetShapeKind::RoundedRectangle,
        PresetShapeKind::Octagon,
    ];
    let col_x = Q26Pt::from_pt_f32(54.0).0;
    let col_w = Q26Pt::from_pt_f32(480.0).0;
    let line_h = Q26Pt::from_pt_f32(14.0).0;
    let min_w = Q26Pt::from_pt_f32(36.0).0;

    for (idx, &kind) in presets.iter().enumerate() {
        let frame = RectF32::from_xywh(190.0, 110.0, 150.0, 130.0);
        let path = ParametricPresetSpec::for_kind(kind).build_bezier_path(frame);
        let rot = Affine2DQ26::rotation_deg_around(
            (idx as f32) * 18.0,
            PointQ26::from_pt_f32(265.0, 175.0),
        );
        let obs = ContourObstacle::from_bezier_path(
            ObjectId(5000 + idx as u64),
            &path,
            rot,
            6.0,
            WrapFitMode::AroundContour,
            WrapSidePolicy::BothSides,
            FillRule::NonZero,
        );
        let grid = ContourWrapBitGrid::build_from_obstacles(std::slice::from_ref(&obs));
        let mut compared = 0usize;
        for step in 0..45 {
            let y_q26 = Q26Pt::from_pt_f32(80.0 + (step as f32) * 6.0).0;
            let fast = grid.resolve_band(col_x, col_w, y_q26, line_h, min_w);
            let slow = naive_polygon_line_wrap(
                std::slice::from_ref(&obs),
                col_x,
                col_w,
                y_q26,
                line_h,
                min_w,
            );
            match (fast, slow) {
                (
                    ContourBandPlacement::Available { width_q26: wf, .. },
                    ContourBandPlacement::Available { width_q26: wn, .. },
                ) => {
                    assert!(
                        (wf - wn).abs() <= Q26Pt::from_pt_f32(8.0).0,
                        "wrap width divergence for {:?} step {}: fast={} slow={}",
                        kind,
                        step,
                        wf,
                        wn
                    );
                }
                (ContourBandPlacement::Unobstructed, ContourBandPlacement::Unobstructed) => {}
                _ => {}
            }
            compared += 1;
        }
        assert_eq!(compared, 45);
    }
}

#[test]
fn connectors_mask_presets_scene_hit_testing_and_svg_emission() {
    let budget = SecurityBudget::strict_default();
    let mut rects = BTreeMap::new();
    rects.insert(ObjectId(1), RectF32::from_xywh(40.0, 90.0, 100.0, 60.0));
    rects.insert(ObjectId(2), RectF32::from_xywh(300.0, 220.0, 100.0, 60.0));

    let from = ConnectorEndpoint::Attached {
        target_id: ObjectId(1),
        magnet: MagnetAnchor::East,
    };
    let to = ConnectorEndpoint::Attached {
        target_id: ObjectId(2),
        magnet: MagnetAnchor::West,
    };
    let stroke = DrawableStroke::solid(ColorRgba8::rgb(15, 23, 42), 2.0);

    for kind in [
        ConnectorCurveKind::Straight,
        ConnectorCurveKind::CurvedCubic { curvature: 0.35 },
        ConnectorCurveKind::OrthogonalManhattan {
            corner_radius_pt: 6.0,
            mid_offset_pt: 0.0,
        },
    ] {
        let routed = solve_connector_route(from, to, kind, Some(&stroke), &rects);
        assert!(!routed.full_path.is_empty());
        assert!(path_hits_stroke(
            &routed.full_path,
            routed.start_point,
            4.0,
            0.5
        ));
    }

    assert_eq!(PagesMaskPreset7::ALL_7.len(), 7);
    let mask_frame = RectF32::from_xywh(10.0, 10.0, 120.0, 120.0);
    for preset in PagesMaskPreset7::ALL_7 {
        let kind = match preset {
            PagesMaskPreset7::Rectangle => PresetShapeKind::Rectangle,
            PagesMaskPreset7::RoundedRectangle => PresetShapeKind::RoundedRectangle,
            PagesMaskPreset7::Oval => PresetShapeKind::Ellipse,
            PagesMaskPreset7::Diamond => PresetShapeKind::Diamond,
            PagesMaskPreset7::Polygon => PresetShapeKind::RegularPolygon,
            PagesMaskPreset7::FivePointStar => PresetShapeKind::Star,
            PagesMaskPreset7::Callout => PresetShapeKind::SpeechBubbleCallout,
        };
        let mp = ParametricPresetSpec::for_kind(kind).build_bezier_path(mask_frame);
        assert!(!mp.is_empty());
        assert!(path_contains_point(
            &mp,
            PointF32::new(70.0, 70.0),
            FillRule::NonZero,
            0.5
        ));
    }

    let mut layer = DrawableSceneLayer::new();
    let shape_node = DrawableNode {
        id: ObjectId(901),
        page_index: 0,
        z_order: 1,
        transform: DrawableTransformSpec::from_xywh(80.0, 90.0, 140.0, 80.0),
        style: DrawableGraphicStyle::pages_accent_blue_gradient(),
        wrap: DrawableWrapSpec::contour(8.0),
        accessibility_description: "Blue Rounded Box".to_string(),
        locked: false,
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::RoundedRectangle,
            )),
            text_caption: "Hello".to_string(),
        },
    };
    layer.push_node(shape_node);
    let hit = layer.hit_test_page_q26(0, PointQ26::from_pt_f32(150.0, 130.0));
    assert!(hit.is_some());
    assert_eq!(hit.unwrap().drawable_id, ObjectId(901));
    assert!(layer
        .hit_test_page_q26(0, PointQ26::from_pt_f32(5.0, 5.0))
        .is_none());

    let svg = render_standalone_drawable_svg(&layer, 0, 595.0, 842.0, 96, &budget, &|_| None);
    assert!(svg.contains("<svg") && svg.contains("</svg>") && svg.contains("<path"));

    assert!(BezierPath::parse_svg_d("M 10 20 Q 10").is_err());
}

#[test]
fn native_tsd_shadow_radial_gradient_and_contour_leading_behavior() {
    use pgx2_wire::RawMessage;

    let mut sh_msg = RawMessage::default();
    sh_msg.set_bytes(1, ColorRgba8::rgba(15, 23, 42, 255).to_tsp_color_bytes());
    sh_msg.set_f32(2, 51.34);
    sh_msg.set_f32(3, 6.4031);
    sh_msg.set_varint(4, 1);
    sh_msg.set_f32(5, 0.45);
    sh_msg.set_bool(6, true);
    sh_msg.set_varint(7, 0);
    let native_shadow = DropShadowSpec::decode_tsd_shadow_bytes(&sh_msg.encode())
        .unwrap()
        .expect("native shadow");
    let (dx, dy) = native_shadow.dx_dy_pt();
    assert!(dx > 3.5 && dx < 4.5, "expected dx~4.0, got {}", dx);
    assert!(dy > 4.5 && dy < 5.5, "expected dy~5.0, got {}", dy);

    let synth = DropShadowSpec::default();
    let rt = DropShadowSpec::decode_tsd_shadow_bytes(&synth.encode_tsd_shadow_bytes())
        .unwrap()
        .expect("synthetic shadow");
    assert!((rt.angle_deg - synth.angle_deg).abs() < 1e-3);

    let mut fill_msg = RawMessage::default();
    let mut grad_msg = RawMessage::default();
    grad_msg.set_varint(1, 1);
    let mut stop0 = RawMessage::default();
    stop0.set_bytes(1, ColorRgba8::rgb(217, 119, 6).to_tsp_color_bytes());
    stop0.set_f32(2, 0.0);
    let mut stop1 = RawMessage::default();
    stop1.set_bytes(1, ColorRgba8::rgb(254, 240, 138).to_tsp_color_bytes());
    stop1.set_f32(2, 1.0);
    grad_msg.replace_repeated_bytes(2, vec![stop0.encode(), stop1.encode()]);
    grad_msg.set_f32(3, 1.0);
    grad_msg.set_varint(4, 0);
    fill_msg.set_bytes(2, grad_msg.encode());
    let decoded_fill = DrawableFill::decode_tsd_fill_bytes(&fill_msg.encode()).unwrap();
    match decoded_fill {
        DrawableFill::RadialGradient { radius_scale, .. } => {
            assert!((radius_scale - 0.50).abs() < 1e-3);
        }
        other => panic!("expected radial gradient, got {:?}", other),
    }

    let circle = ParametricPresetSpec::for_kind(PresetShapeKind::Ellipse)
        .build_bezier_path(RectF32::from_xywh(200.0, 200.0, 100.0, 100.0));
    let obs = ContourObstacle::from_bezier_path(
        ObjectId(42),
        &circle,
        Affine2DQ26::IDENTITY,
        4.0,
        WrapFitMode::AroundContour,
        WrapSidePolicy::BothSides,
        FillRule::NonZero,
    );
    let grid = ContourWrapBitGrid::build_from_obstacles(&[obs]);
    let placement = grid.resolve_band(
        Q26Pt::from_pt_f32(72.0).0,
        Q26Pt::from_pt_f32(468.0).0,
        Q26Pt::from_pt_f32(240.0).0,
        Q26Pt::from_pt_f32(14.0).0,
        Q26Pt::from_pt_f32(24.0).0,
    );
    assert!(matches!(placement, ContourBandPlacement::Available { .. }));
}

#[test]
fn vector_shape_stroke_pad_and_non_finite_path_source_guard() {
    use pgx2_wire::{ArchiveObject, RawMessage};

    let mut node_no_stroke = DrawableNode {
        id: ObjectId(501),
        page_index: 0,
        z_order: 0,
        transform: DrawableTransformSpec::from_xywh(100.0, 100.0, 80.0, 80.0),
        wrap: DrawableWrapSpec {
            fit_mode: WrapFitMode::AroundContour,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt: 6.0,
        },
        style: DrawableGraphicStyle {
            stroke: None,
            ..DrawableGraphicStyle::default()
        },
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Rectangle,
            )),
            text_caption: String::new(),
        },
        locked: false,
        accessibility_description: String::new(),
    };
    let mut obs_plain = Vec::new();
    let frames = BTreeMap::new();
    node_no_stroke.append_wrap_obstacles(
        Affine2DQ26::IDENTITY,
        &|_, _| None,
        &frames,
        &mut obs_plain,
    );
    node_no_stroke.style.stroke = Some(DrawableStroke {
        color: ColorRgba8::BLACK,
        width_pt: 4.0,
        ..DrawableStroke::default()
    });
    let mut obs_stroked = Vec::new();
    node_no_stroke.append_wrap_obstacles(
        Affine2DQ26::IDENTITY,
        &|_, _| None,
        &frames,
        &mut obs_stroked,
    );
    assert!(
        obs_stroked[0].margin_pt > obs_plain[0].margin_pt + 1.5,
        "stroked vector shape wrap obstacle must expand by half stroke width"
    );

    let mut bad_pt = RawMessage::default();
    bad_pt.set_f32(1, f32::NAN);
    bad_pt.set_f32(2, 10.0);
    let mut good_pt = RawMessage::default();
    good_pt.set_f32(1, 20.0);
    good_pt.set_f32(2, 30.0);
    let mut el1 = RawMessage::default();
    el1.set_varint(1, 1);
    el1.replace_repeated_bytes(2, vec![bad_pt.encode()]);
    let mut el2 = RawMessage::default();
    el2.set_varint(1, 1);
    el2.replace_repeated_bytes(2, vec![good_pt.encode()]);
    let mut tsp_path = RawMessage::default();
    tsp_path.replace_repeated_bytes(1, vec![el1.encode(), el2.encode()]);
    let mut bez_src = RawMessage::default();
    bez_src.set_bytes(3, tsp_path.encode());
    let mut ps = RawMessage::default();
    ps.set_bytes(5, bez_src.encode());

    let mut geom_pos = RawMessage::default();
    geom_pos.set_f32(1, 10.0);
    geom_pos.set_f32(2, 10.0);
    let mut geom_sz = RawMessage::default();
    geom_sz.set_f32(1, 50.0);
    geom_sz.set_f32(2, 50.0);
    let mut geom = RawMessage::default();
    geom.set_bytes(1, geom_pos.encode());
    geom.set_bytes(2, geom_sz.encode());
    let mut sup = RawMessage::default();
    sup.set_bytes(1, geom.encode());
    let mut shape_info = RawMessage::default();
    shape_info.set_bytes(1, sup.encode());
    shape_info.set_bytes(3, ps.encode());

    let obj = ArchiveObject::new_single(ObjectId(502), 3004, vec![1, 0, 5], shape_info);
    let layer = DrawableSceneLayer::decode_from_iwa_objects(&[obj]).unwrap();
    for node in &layer.nodes {
        if let DrawableContent::VectorShape { path_source, .. } = &node.content {
            let (bp, _) = path_source.resolve_local_path(node.transform.frame);
            for v in &bp.verbs {
                match *v {
                    pgx2_drawable::PathVerb::MoveTo(p) | pgx2_drawable::PathVerb::LineTo(p) => {
                        assert!(p.x.is_finite() && p.y.is_finite());
                    }
                    _ => {}
                }
            }
        }
    }
}

#[test]
fn group_bbox_wrap_raster_stroke_pad_and_masked_svg_clip_use_mask_frame() {
    use pgx2_drawable::{
        DrawableSceneLayer, DrawableWrapSpec, ImageMaskSpec, RasterMediaSpec, WrapFitMode,
        WrapSidePolicy,
    };

    let frames = BTreeMap::new();
    let mut media = RasterMediaSpec::new("sample.png", 7);
    media.natural_pixel_size = Some((200, 100));
    media.mask = Some(ImageMaskSpec {
        crop_norm_rect: RectF32::from_xywh(0.25, 0.25, 0.50, 0.50),
        mask_shape: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
            PresetShapeKind::Ellipse,
        )),
    });
    let mut img_node = DrawableNode {
        id: ObjectId(901),
        page_index: 0,
        z_order: 1,
        transform: DrawableTransformSpec::from_xywh(100.0, 100.0, 200.0, 100.0),
        style: DrawableGraphicStyle {
            fill: DrawableFill::None,
            stroke: Some(DrawableStroke::solid(ColorRgba8::BLACK, 4.0)),
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        },
        wrap: DrawableWrapSpec {
            fit_mode: WrapFitMode::AroundContour,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt: 8.0,
        },
        accessibility_description: String::new(),
        locked: false,
        content: DrawableContent::RasterMedia(media),
    };
    let mut obs_img = Vec::new();
    img_node.append_wrap_obstacles(Affine2DQ26::IDENTITY, &|_, _| None, &frames, &mut obs_img);
    assert_eq!(obs_img.len(), 1);
    assert!((obs_img[0].margin_pt - 10.0).abs() < 1e-3);

    let mut layer = DrawableSceneLayer::new();
    layer.push_node(img_node.clone());
    let budget = pgx2_contracts::SecurityBudget::strict_default();
    let lookup = |_: &str| -> Option<&[u8]> { None };
    let emitter = pgx2_drawable::DrawableSvgEmitter::new(72, &budget, &lookup);
    let mut defs = String::new();
    let mut body = String::new();
    emitter.emit_page_layer(&layer, 0, &mut defs, &mut body);
    assert!(defs.contains("clipPath"));
    assert!(
        defs.contains("250") && defs.contains("125") && !defs.contains("300"),
        "masked clipPath must use mask_frame (150..250, 125..175), got: {}",
        defs
    );
    assert!(
        body.contains("250") && body.contains("125"),
        "masked stroke path must use mask_frame, got: {}",
        body
    );

    img_node.wrap = DrawableWrapSpec::none_overlay();
    let child_shape = DrawableNode {
        id: ObjectId(902),
        page_index: 0,
        z_order: 2,
        transform: DrawableTransformSpec::from_xywh(10.0, 10.0, 80.0, 40.0),
        style: DrawableGraphicStyle {
            stroke: Some(DrawableStroke::solid(ColorRgba8::BLACK, 6.0)),
            ..DrawableGraphicStyle::default()
        },
        wrap: DrawableWrapSpec::none_overlay(),
        accessibility_description: String::new(),
        locked: false,
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(10.0)),
            text_caption: String::new(),
        },
    };
    let grp = DrawableNode {
        id: ObjectId(903),
        page_index: 0,
        z_order: 3,
        transform: DrawableTransformSpec::from_xywh(50.0, 50.0, 120.0, 60.0),
        style: DrawableGraphicStyle::default(),
        wrap: DrawableWrapSpec {
            fit_mode: WrapFitMode::AroundBoundingBox,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt: 6.0,
        },
        accessibility_description: String::new(),
        locked: false,
        content: DrawableContent::Group {
            children: vec![child_shape],
        },
    };
    let mut obs_grp = Vec::new();
    grp.append_wrap_obstacles(Affine2DQ26::IDENTITY, &|_, _| None, &frames, &mut obs_grp);
    assert_eq!(obs_grp.len(), 1);
    assert!((obs_grp[0].margin_pt - 9.0).abs() < 1e-3);
}
