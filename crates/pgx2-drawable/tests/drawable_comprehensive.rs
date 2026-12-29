#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-drawable`: Bezier path ops, polygon geometry, clipping,
//! convex hull, offset expansion, 24 parametric presets, connectors, styles, hit testing, and SVG.

use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, SecurityBudget};
use pgx2_drawable::*;
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

#[test]
fn bezier_path_svg_roundtrip_and_arc_length_sampling() {
    let d = "M 0 0 L 100 0 C 100 50 50 100 0 100 Z";
    let path = BezierPath::parse_svg_d(d).unwrap();
    assert!(!path.is_empty());
    let b = path.exact_bounds();
    assert!((b.min_x - 0.0).abs() < 0.1);
    assert!((b.max_x - 100.0).abs() < 0.1);
    assert!((b.max_y - 100.0).abs() < 0.1);

    let tbl = path.arc_length_table(16);
    assert!(tbl.total_length_pt > 300.0);
    let (mid, _tan) = tbl.point_and_tangent_at_fraction(0.5);
    assert!(mid.x.is_finite() && mid.y.is_finite());
}

#[test]
fn bezier_path_invalid_svg_d_fails_closed() {
    assert!(
        BezierPath::parse_svg_d("").is_err() || BezierPath::parse_svg_d("").unwrap().is_empty()
    );
    assert!(BezierPath::parse_svg_d("M 10").is_err());
    assert!(BezierPath::parse_svg_d("X 1 2 3").is_err());
}

#[test]
fn polygon_area_centroid_winding_hull_and_clipping_invariants() {
    let sq = vec![
        PointF32::new(0.0, 0.0),
        PointF32::new(100.0, 0.0),
        PointF32::new(100.0, 100.0),
        PointF32::new(0.0, 100.0),
    ];
    assert!((polygon_area_abs_f32(&sq) - 10_000.0).abs() < 0.5);
    let c = polygon_centroid_f32(&sq);
    assert!((c.x - 50.0).abs() < 0.5 && (c.y - 50.0).abs() < 0.5);
    assert!(polygon_contains_point(
        &sq,
        PointF32::new(50.0, 50.0),
        FillRule::NonZero
    ));
    assert!(!polygon_contains_point(
        &sq,
        PointF32::new(150.0, 50.0),
        FillRule::NonZero
    ));
    assert_ne!(winding_number_polygon(PointF32::new(25.0, 25.0), &sq), 0);

    let mut cw = sq.clone();
    ensure_clockwise_screen(&mut cw);
    let mut ccw = sq.clone();
    ensure_ccw_screen(&mut ccw);
    assert!(polygon_signed_area_f32(&cw) * polygon_signed_area_f32(&ccw) <= 0.0);

    let clip = RectF32::from_xywh(50.0, 50.0, 100.0, 100.0);
    let clipped = clip_polygon_to_rect_sutherland_hodgman(&sq, clip);
    assert!((polygon_area_abs_f32(&clipped) - 2500.0).abs() < 1.0);

    let pts = vec![
        PointF32::new(0.0, 0.0),
        PointF32::new(50.0, 50.0),
        PointF32::new(100.0, 0.0),
        PointF32::new(100.0, 100.0),
        PointF32::new(0.0, 100.0),
        PointF32::new(30.0, 40.0),
    ];
    let hull = convex_hull_monotone_chain(&pts);
    assert_eq!(hull.len(), 4);
}

#[test]
fn polygon_offset_outward_expands_area_and_segment_geometry() {
    let sq = vec![
        PointF32::new(10.0, 10.0),
        PointF32::new(50.0, 10.0),
        PointF32::new(50.0, 50.0),
        PointF32::new(10.0, 50.0),
    ];
    for join in [
        OffsetJoinStyle::Miter { miter_limit: 4.0 },
        OffsetJoinStyle::Bevel,
        OffsetJoinStyle::Round,
    ] {
        let off = offset_closed_polygon_outward(&sq, 5.0, join);
        assert!(polygon_area_abs_f32(&off) > polygon_area_abs_f32(&sq));
    }

    let (p, t) = closest_point_on_segment(
        PointF32::new(50.0, 20.0),
        PointF32::new(0.0, 0.0),
        PointF32::new(100.0, 0.0),
    );
    assert!((p.x - 50.0).abs() < 0.01 && p.y.abs() < 0.01);
    assert!((t - 0.5).abs() < 0.01);

    let hit = segment_intersection(
        PointF32::new(0.0, 0.0),
        PointF32::new(10.0, 10.0),
        PointF32::new(0.0, 10.0),
        PointF32::new(10.0, 0.0),
    );
    let pt = hit.expect("diagonals intersect");
    assert!((pt.x - 5.0).abs() < 0.01 && (pt.y - 5.0).abs() < 0.01);
}

#[test]
fn stroke_hit_testing_and_scanline_chords() {
    let mut line = BezierPath::new();
    line.move_to(10.0, 20.0);
    line.line_to(110.0, 20.0);
    assert!(path_hits_stroke(
        &line,
        PointF32::new(60.0, 22.0),
        6.0,
        0.25
    ));
    assert!(!path_hits_stroke(
        &line,
        PointF32::new(60.0, 40.0),
        6.0,
        0.25
    ));

    let sq = vec![
        PointF32::new(20.0, 10.0),
        PointF32::new(80.0, 10.0),
        PointF32::new(80.0, 70.0),
        PointF32::new(20.0, 70.0),
    ];
    let chords = scanline_x_chords_for_polygons(&[sq], 40.0, FillRule::NonZero);
    assert_eq!(chords.len(), 1);
    assert!((chords[0].0 - 20.0).abs() < 0.1 && (chords[0].1 - 80.0).abs() < 0.1);
}

#[test]
fn all_preset_shapes_and_star_and_polygon_builders_work() {
    let frame = RectF32::from_xywh(10.0, 10.0, 120.0, 80.0);
    for kind in PresetShapeKind::ALL_24 {
        let spec = ParametricPresetSpec::for_kind(kind);
        let p = spec.build_bezier_path(frame);
        assert!(!p.is_empty());
        let off = offset_path_outward_polygons(&p, 4.0, OffsetJoinStyle::Bevel, 0.5);
        assert!(!off.is_empty());
    }
    let star7 = ParametricPresetSpec::with_star(7, 0.45).build_bezier_path(frame);
    assert!(!star7.is_empty());
}

#[test]
fn connector_router_supports_straight_elbow_and_curved_with_anchors() {
    let src = RectF32::from_xywh(20.0, 40.0, 100.0, 60.0);
    let dst = RectF32::from_xywh(260.0, 140.0, 100.0, 60.0);
    let mut frames = BTreeMap::new();
    frames.insert(ObjectId(1), src);
    frames.insert(ObjectId(2), dst);
    let mut stroke = DrawableStroke::solid(ColorRgba8::BLACK, 1.5);
    stroke.end_arrow = ArrowheadKind::FilledTriangle;
    for kind in [
        ConnectorCurveKind::Straight,
        ConnectorCurveKind::CurvedCubic { curvature: 0.45 },
        ConnectorCurveKind::OrthogonalManhattan {
            corner_radius_pt: 8.0,
            mid_offset_pt: 0.0,
        },
    ] {
        let routed = solve_connector_route(
            ConnectorEndpoint::Attached {
                target_id: ObjectId(1),
                magnet: MagnetAnchor::East,
            },
            ConnectorEndpoint::Attached {
                target_id: ObjectId(2),
                magnet: MagnetAnchor::West,
            },
            kind,
            Some(&stroke),
            &frames,
        );
        assert!(!routed.full_path.is_empty());
        assert!(routed.start_point.x < routed.end_point.x);
    }
}

#[test]
fn color_rgba8_hex_parsing_formatting_and_style_preview() {
    let c = ColorRgba8::from_hex("#2563EB").unwrap();
    assert_eq!((c.r, c.g, c.b, c.a), (0x25, 0x63, 0xEB, 0xFF));
    assert!(ColorRgba8::from_hex("not-hex").is_none());

    let style = DrawableGraphicStyle {
        fill: DrawableFill::LinearGradient {
            angle_deg: 45.0,
            stops: vec![
                GradientStop::new(0.0, ColorRgba8::PAGES_BLUE),
                GradientStop::new(1.0, ColorRgba8::PAGES_SKY_LIGHT),
            ],
            opacity: 1.0,
        },
        stroke: Some(DrawableStroke {
            color: ColorRgba8::BLACK,
            width_pt: 1.5,
            cap: LineCap::Round,
            join: LineJoin::Round,
            miter_limit: 4.0,
            dash: DashPattern::Dashed,
            start_arrow: ArrowheadKind::None,
            end_arrow: ArrowheadKind::SimpleOpen,
            arrow_scale: 1.0,
        }),
        shadow: Some(DropShadowSpec::default()),
        ..DrawableGraphicStyle::default()
    };
    let summary = preview_style_summary(&style);
    assert!(!summary.is_empty());
}

#[test]
fn drawable_scene_layer_hit_test_and_standalone_svg_emission() {
    let budget = SecurityBudget::strict_default();
    let frame = RectF32::from_xywh(40.0, 40.0, 140.0, 90.0);
    let node = DrawableNode {
        id: ObjectId(42),
        page_index: 0,
        z_order: 1,
        transform: DrawableTransformSpec::from_xywh(
            frame.min_x,
            frame.min_y,
            frame.width(),
            frame.height(),
        ),
        style: DrawableGraphicStyle::default(),
        wrap: DrawableWrapSpec::default(),
        accessibility_description: "Rounded box".to_string(),
        locked: false,
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::RoundedRectangle,
            )),
            text_caption: "Label".to_string(),
        },
    };
    let mut layer = DrawableSceneLayer::new();
    layer.push_node(node);
    let hit = layer.hit_test_page(0, PointF32::new(100.0, 80.0));
    assert!(hit.is_some());
    assert_eq!(hit.unwrap().drawable_id, ObjectId(42));
    assert!(layer
        .hit_test_page(0, PointF32::new(500.0, 500.0))
        .is_none());

    let svg = render_standalone_drawable_svg(&layer, 0, 300.0, 200.0, 96, &budget, &|_| None);
    assert!(svg.contains("<svg"));
    assert!(svg.contains("</svg>"));
}

#[test]
fn contour_wrap_bitgrid_excludes_interior_of_rotated_box() {
    let frame = RectF32::from_xywh(100.0, 100.0, 120.0, 120.0);
    let rect_path =
        ParametricPresetSpec::for_kind(PresetShapeKind::Rectangle).build_bezier_path(frame);
    let xf = Affine2DQ26::rotation_deg_around(30.0, PointQ26::from_pt_f32(160.0, 160.0));
    let obs = ContourObstacle::from_bezier_path(
        ObjectId(99),
        &rect_path,
        xf,
        6.0,
        WrapFitMode::AroundContour,
        WrapSidePolicy::LargestArea,
        FillRule::NonZero,
    );
    let grid = ContourWrapBitGrid::build_from_obstacles(std::slice::from_ref(&obs));
    let col_x = Q26Pt::from_pt_f32(40.0).0;
    let col_w = Q26Pt::from_pt_f32(480.0).0;
    let y0 = Q26Pt::from_pt_f32(150.0).0;
    let line_h = Q26Pt::from_pt_f32(16.0).0;
    let min_w = Q26Pt::from_pt_f32(24.0).0;
    assert!(grid.intersects_vertical_span(y0, line_h));
    let placement = grid.resolve_band(col_x, col_w, y0, line_h, min_w);
    assert!(!matches!(placement, ContourBandPlacement::Unobstructed));
}

#[test]
fn tsd_image_with_nested_media_geometry_defaults_to_no_border_or_fill() {
    use pgx2_wire::{ArchiveObject, RawMessage};

    let mut pos = RawMessage::default();
    pos.set_f32(1, 72.0);
    pos.set_f32(2, 120.0);
    let mut sz = RawMessage::default();
    sz.set_f32(1, 240.0);
    sz.set_f32(2, 160.0);
    let mut geom = RawMessage::default();
    geom.set_bytes(1, pos.encode());
    geom.set_bytes(2, sz.encode());

    let mut drawable_arch = RawMessage::default();
    drawable_arch.set_bytes(1, geom.encode());
    let mut media_arch = RawMessage::default();
    media_arch.set_bytes(1, drawable_arch.encode());

    let mut data_ref = RawMessage::default();
    data_ref.set_varint(1, 555);
    let mut img_msg = RawMessage::default();
    img_msg.set_bytes(1, media_arch.encode());
    img_msg.set_bytes(11, data_ref.encode());
    img_msg.set_str(12, "photo.png");

    let obj = ArchiveObject::new_single(ObjectId(808), MSG_TSD_IMAGE, vec![1, 0, 5], img_msg);
    let layer = DrawableSceneLayer::decode_from_iwa_objects(&[obj]).unwrap();
    assert_eq!(layer.nodes.len(), 1);
    let node = &layer.nodes[0];
    assert_eq!(node.style.fill, DrawableFill::None);
    assert!(node.style.stroke.is_none());
    assert!((node.transform.frame.min_x - 72.0).abs() < 0.1);
    assert!((node.transform.frame.width() - 240.0).abs() < 0.1);
}

#[test]
fn tsd_stroke_pattern_archive_distinguishes_solid_dashed_and_empty_patterns() {
    use pgx2_wire::RawMessage;

    let mut color = RawMessage::default();
    color.set_f32(1, 0.2);
    color.set_f32(2, 0.4);
    color.set_f32(3, 0.8);
    color.set_f32(4, 1.0);

    let mut pat_empty = RawMessage::default();
    pat_empty.set_varint(1, 2);
    pat_empty.set_varint(3, 0);
    let mut s_empty = RawMessage::default();
    s_empty.set_bytes(1, color.encode());
    s_empty.set_f32(2, 2.0);
    s_empty.set_bytes(6, pat_empty.encode());
    assert!(DrawableStroke::decode_tsd_stroke_bytes(&s_empty.encode())
        .unwrap()
        .is_none());

    let mut pat_solid = RawMessage::default();
    pat_solid.set_varint(1, 1);
    let mut s_solid = RawMessage::default();
    s_solid.set_bytes(1, color.encode());
    s_solid.set_f32(2, 1.5);
    s_solid.set_bytes(6, pat_solid.encode());
    let dec_solid = DrawableStroke::decode_tsd_stroke_bytes(&s_solid.encode())
        .unwrap()
        .expect("solid");
    assert_eq!(dec_solid.dash, DashPattern::Solid);
    assert!((dec_solid.width_pt - 1.5).abs() < 1e-4);

    let mut pat_dashed = RawMessage::default();
    pat_dashed.set_varint(1, 0);
    pat_dashed.set_f32(2, 1.0);
    pat_dashed.set_varint(3, 2);
    let mut packed = Vec::new();
    packed.extend_from_slice(&6.0f32.to_le_bytes());
    packed.extend_from_slice(&3.0f32.to_le_bytes());
    pat_dashed.set_bytes(4, packed);
    let mut s_dashed = RawMessage::default();
    s_dashed.set_bytes(1, color.encode());
    s_dashed.set_f32(2, 2.0);
    s_dashed.set_bytes(6, pat_dashed.encode());
    let dec_dashed = DrawableStroke::decode_tsd_stroke_bytes(&s_dashed.encode())
        .unwrap()
        .expect("dashed");
    assert_eq!(dec_dashed.dash, DashPattern::Custom(vec![3.0, 1.5]));
    assert!((dec_dashed.width_pt - 2.0).abs() < 1e-4);
}

#[test]
fn media_style_3016_and_drawables_zorder_10015_decode_and_sort_nodes() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let make_image = |oid: u64, x: f32, style_id: Option<ObjectId>| {
        let mut pos = RawMessage::default();
        pos.set_f32(1, x);
        pos.set_f32(2, 72.0);
        let mut sz = RawMessage::default();
        sz.set_f32(1, 100.0);
        sz.set_f32(2, 80.0);
        let mut geom = RawMessage::default();
        geom.set_bytes(1, pos.encode());
        geom.set_bytes(2, sz.encode());
        let mut drawable_arch = RawMessage::default();
        drawable_arch.set_bytes(1, geom.encode());
        let mut media_arch = RawMessage::default();
        media_arch.set_bytes(1, drawable_arch.encode());
        let mut data_ref = RawMessage::default();
        data_ref.set_varint(1, oid);
        let mut img_msg = RawMessage::default();
        img_msg.set_bytes(1, media_arch.encode());
        if let Some(sid) = style_id {
            img_msg.set_bytes(3, encode_reference(sid));
        }
        img_msg.set_bytes(11, data_ref.encode());
        img_msg.set_str(12, "img.png");
        ArchiveObject::new_single(ObjectId(oid), MSG_TSD_IMAGE, vec![1, 0, 5], img_msg)
    };

    let mut color = RawMessage::default();
    color.set_f32(1, 0.1);
    color.set_f32(2, 0.2);
    color.set_f32(3, 0.9);
    color.set_f32(4, 1.0);
    let mut pat = RawMessage::default();
    pat.set_varint(1, 1);
    let mut stroke = RawMessage::default();
    stroke.set_bytes(1, color.encode());
    stroke.set_f32(2, 2.5);
    stroke.set_bytes(6, pat.encode());
    let mut mprops = RawMessage::default();
    mprops.set_bytes(1, stroke.encode());
    mprops.set_f32(2, 0.75);
    let mut mstyle = RawMessage::default();
    mstyle.set_bytes(11, mprops.encode());
    let style_obj =
        ArchiveObject::new_single(ObjectId(3016), MSG_TSD_MEDIA_STYLE, vec![1, 0, 5], mstyle);

    let mut zorder_msg = RawMessage::default();
    zorder_msg.replace_repeated_bytes(
        1,
        vec![
            encode_reference(ObjectId(902)),
            encode_reference(ObjectId(901)),
        ],
    );
    let zorder_obj = ArchiveObject::new_single(
        ObjectId(10_015),
        MSG_TP_DRAWABLES_ZORDER,
        vec![1, 0, 5],
        zorder_msg,
    );

    let objs = vec![
        style_obj,
        make_image(901, 50.0, Some(ObjectId(3016))),
        make_image(902, 180.0, None),
        zorder_obj,
    ];
    let layer = DrawableSceneLayer::decode_from_iwa_objects(&objs).unwrap();
    assert_eq!(layer.nodes.len(), 2);
    assert_eq!(layer.nodes[0].id, ObjectId(902));
    assert_eq!(layer.nodes[1].id, ObjectId(901));
    assert!((layer.nodes[1].style.opacity - 0.75).abs() < 1e-4);
    assert!(layer.nodes[1].style.stroke.is_some());
}

#[test]
fn wave2_tsd_empty_stroke_transform_gradient_cmyk_p3_path_sources_and_group_decode() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};

    let mut cmyk = RawMessage::default();
    cmyk.set_varint(1, 2);
    cmyk.set_f32(7, 1.0);
    cmyk.set_f32(8, 0.0);
    cmyk.set_f32(9, 0.0);
    cmyk.set_f32(10, 0.0);
    cmyk.set_f32(6, 1.0);
    assert_eq!(
        ColorRgba8::from_tsp_color_bytes(&cmyk.encode()).unwrap(),
        ColorRgba8::rgba(0, 255, 255, 255)
    );

    let mut p3_red = RawMessage::default();
    p3_red.set_varint(1, 1);
    p3_red.set_f32(3, 0.8);
    p3_red.set_f32(4, 0.2);
    p3_red.set_f32(5, 0.2);
    p3_red.set_f32(6, 1.0);
    p3_red.set_varint(12, 2);
    let p3_conv = ColorRgba8::from_tsp_color_bytes(&p3_red.encode()).unwrap();
    assert!(
        p3_conv.r > 204,
        "Display P3 red should expand slightly in sRGB: {:?}",
        p3_conv
    );

    let mut pat_empty_with_residual = RawMessage::default();
    pat_empty_with_residual.set_varint(1, 2);
    pat_empty_with_residual.set_varint(3, 2);
    let mut residual = Vec::new();
    residual.extend_from_slice(&4.0f32.to_le_bytes());
    residual.extend_from_slice(&2.0f32.to_le_bytes());
    pat_empty_with_residual.set_bytes(4, residual);
    let mut stroke_empty = RawMessage::default();
    stroke_empty.set_bytes(1, ColorRgba8::BLACK.to_tsp_color_bytes());
    stroke_empty.set_f32(2, 2.0);
    stroke_empty.set_bytes(6, pat_empty_with_residual.encode());
    assert!(
        DrawableStroke::decode_tsd_stroke_bytes(&stroke_empty.encode())
            .unwrap()
            .is_none(),
        "StrokePatternType=2 must unconditionally decode as None"
    );

    let mut start_pt = RawMessage::default();
    start_pt.set_f32(1, 30.0);
    start_pt.set_f32(2, 40.0);
    let mut end_pt = RawMessage::default();
    end_pt.set_f32(1, 80.0);
    end_pt.set_f32(2, 40.0);
    let mut base_sz = RawMessage::default();
    base_sz.set_f32(1, 100.0);
    base_sz.set_f32(2, 100.0);
    let mut tg = RawMessage::default();
    tg.set_bytes(1, start_pt.encode());
    tg.set_bytes(2, end_pt.encode());
    tg.set_bytes(3, base_sz.encode());
    let mut stop0 = RawMessage::default();
    stop0.set_bytes(1, ColorRgba8::WHITE.to_tsp_color_bytes());
    stop0.set_f32(2, 0.0);
    let mut grad_m = RawMessage::default();
    grad_m.set_varint(1, 1);
    grad_m.replace_repeated_bytes(2, vec![stop0.encode()]);
    grad_m.set_bytes(6, tg.encode());
    let mut fill_m = RawMessage::default();
    fill_m.set_bytes(2, grad_m.encode());
    match DrawableFill::decode_tsd_fill_bytes(&fill_m.encode()).unwrap() {
        DrawableFill::RadialGradient {
            center_norm,
            radius_scale,
            ..
        } => {
            assert!((center_norm.x - 0.3).abs() < 1e-3);
            assert!((center_norm.y - 0.4).abs() < 1e-3);
            assert!((radius_scale - (50.0 / 100.0f32.hypot(100.0))).abs() < 1e-3);
        }
        other => panic!("expected RadialGradient, got {:?}", other),
    }

    let mk_geom = |x: f32, y: f32, w: f32, h: f32| {
        let mut p = RawMessage::default();
        p.set_f32(1, x);
        p.set_f32(2, y);
        let mut s = RawMessage::default();
        s.set_f32(1, w);
        s.set_f32(2, h);
        let mut g = RawMessage::default();
        g.set_bytes(1, p.encode());
        g.set_bytes(2, s.encode());
        g.encode()
    };

    let mut img_dr = RawMessage::default();
    img_dr.set_bytes(1, mk_geom(10.0, 20.0, 80.0, 60.0));
    img_dr.set_bool(5, true);
    img_dr.set_str(8, "RotatedMaskedImage");
    let mut dref_orig = RawMessage::default();
    dref_orig.set_varint(1, 100);
    let mut dref_enh = RawMessage::default();
    dref_enh.set_varint(1, 200);
    let mut adj = RawMessage::default();
    adj.set_f32(1, 0.25);
    adj.set_f32(3, 0.15);
    let mut img_msg = RawMessage::default();
    img_msg.set_bytes(1, img_dr.encode());
    img_msg.set_bytes(11, dref_orig.encode());
    img_msg.set_bytes(14, adj.encode());
    img_msg.set_bytes(17, dref_enh.encode());
    let img_obj = ArchiveObject::new_single(ObjectId(9501), MSG_TSD_IMAGE, vec![1, 0, 5], img_msg);

    let mut grp_dr = RawMessage::default();
    grp_dr.set_bytes(1, mk_geom(100.0, 50.0, 120.0, 90.0));
    let mut grp_msg = RawMessage::default();
    grp_msg.set_bytes(1, grp_dr.encode());
    grp_msg.replace_repeated_bytes(2, vec![encode_reference(ObjectId(9501))]);
    let grp_obj = ArchiveObject::new_single(ObjectId(9502), MSG_TSD_GROUP, vec![1, 0, 5], grp_msg);

    let scene = DrawableSceneLayer::decode_from_iwa_objects(&[img_obj, grp_obj]).unwrap();
    let grp = scene
        .nodes
        .iter()
        .find(|n| n.id == ObjectId(9502))
        .expect("group node");
    match &grp.content {
        DrawableContent::Group { children } => {
            assert_eq!(children.len(), 1);
            let ch = &children[0];
            assert!(ch.locked);
            assert_eq!(ch.accessibility_description, "RotatedMaskedImage");
            assert!((ch.transform.frame.min_x - 110.0).abs() < 1e-3);
            assert!((ch.transform.frame.min_y - 70.0).abs() < 1e-3);
            match &ch.content {
                DrawableContent::RasterMedia(rm) => {
                    assert_eq!(rm.data_id, 200);
                    assert!((rm.adjustments.exposure_ev - 0.25).abs() < 1e-4);
                    assert!((rm.adjustments.contrast - 0.15).abs() < 1e-4);
                }
                other => panic!("expected RasterMedia child, got {:?}", other),
            }
        }
        other => panic!("expected Group, got {:?}", other),
    }

    let mut style_tsd_props = RawMessage::default();
    style_tsd_props.set_bytes(
        2,
        DrawableStroke::solid(ColorRgba8::BLACK, 1.5).encode_tsd_stroke_bytes(),
    );
    let mut refl = RawMessage::default();
    refl.set_f32(1, 0.35);
    style_tsd_props.set_bytes(5, refl.encode());
    let mut le_head = RawMessage::default();
    le_head.set_str(4, "TSDLineEndCircle");
    let mut le_tail = RawMessage::default();
    le_tail.set_str(4, "TSDLineEndInvertedArrow");
    style_tsd_props.set_bytes(6, le_head.encode());
    style_tsd_props.set_bytes(7, le_tail.encode());
    let mut style_tsd = RawMessage::default();
    style_tsd.set_bytes(11, style_tsd_props.encode());
    let mut style_2025 = RawMessage::default();
    style_2025.set_bytes(1, style_tsd.encode());
    let style_obj = ArchiveObject::new_single(ObjectId(9503), 2025, vec![1, 0, 5], style_2025);

    let mut p_star = RawMessage::default();
    p_star.set_varint(1, 100);
    let mut star_pt = RawMessage::default();
    star_pt.set_f32(1, 6.0);
    star_pt.set_f32(2, 0.42);
    p_star.set_bytes(2, star_pt.encode());
    let mut ps_star = RawMessage::default();
    ps_star.set_bool(1, true);
    ps_star.set_bytes(3, p_star.encode());
    let mut sh_dr = RawMessage::default();
    sh_dr.set_bytes(1, mk_geom(20.0, 30.0, 90.0, 90.0));
    let mut sh_super = RawMessage::default();
    sh_super.set_bytes(1, sh_dr.encode());
    sh_super.set_bytes(2, encode_reference(ObjectId(9503)));
    sh_super.set_bytes(3, ps_star.encode());
    let mut sh_2011 = RawMessage::default();
    sh_2011.set_bytes(1, sh_super.encode());
    let sh_obj = ArchiveObject::new_single(ObjectId(9504), 2011, vec![1, 0, 5], sh_2011);

    let scene2 = DrawableSceneLayer::decode_from_iwa_objects(&[style_obj, sh_obj]).unwrap();
    assert_eq!(scene2.nodes.len(), 1);
    let n = &scene2.nodes[0];
    assert!(n.style.reflection.is_some());
    let st = n.style.stroke.as_ref().expect("shape stroke");
    assert_eq!(st.end_arrow, ArrowheadKind::Circle);
    assert_eq!(st.start_arrow, ArrowheadKind::StealthBarb);
    assert!(matches!(
        n.content,
        DrawableContent::VectorShape {
            path_source: VectorPathSource::CustomBezier { .. },
            ..
        }
    ));
}

#[test]
fn native_2011_open_line_with_simple_arrow_expands_into_shaft_and_filled_head_group() {
    use pgx2_wire::{encode_reference, ArchiveObject, RawMessage};
    let mut path_el0 = RawMessage::default();
    path_el0.set_varint(1, 1);
    let mut pt0 = RawMessage::default();
    pt0.set_f32(1, 0.0);
    pt0.set_f32(2, 0.0);
    path_el0.set_bytes(2, pt0.encode());
    let mut path_el1 = RawMessage::default();
    path_el1.set_varint(1, 2);
    let mut pt1 = RawMessage::default();
    pt1.set_f32(1, 40.0);
    pt1.set_f32(2, 0.0);
    path_el1.set_bytes(2, pt1.encode());
    let mut tsp_path = RawMessage::default();
    tsp_path.replace_repeated_bytes(1, vec![path_el0.encode(), path_el1.encode()]);
    let mut sz = RawMessage::default();
    sz.set_f32(1, 40.0);
    sz.set_f32(2, 0.0);
    let mut bsrc = RawMessage::default();
    bsrc.set_bytes(2, sz.encode());
    bsrc.set_bytes(3, tsp_path.encode());
    let mut psrc = RawMessage::default();
    psrc.set_bytes(5, bsrc.encode());

    let mut le_head = RawMessage::default();
    le_head.set_bool(4, true);
    le_head.set_str(5, "simple arrow");
    let mut style_tsd_props = RawMessage::default();
    style_tsd_props.set_bytes(1, Vec::new());
    style_tsd_props.set_bytes(
        2,
        DrawableStroke::solid(ColorRgba8::PAGES_BLUE, 2.0).encode_tsd_stroke_bytes(),
    );
    style_tsd_props.set_bytes(6, le_head.encode());
    let mut style_tsd = RawMessage::default();
    style_tsd.set_bytes(11, style_tsd_props.encode());
    let mut style_2025 = RawMessage::default();
    style_2025.set_bytes(1, style_tsd.encode());
    let style_obj = ArchiveObject::new_single(ObjectId(9601), 2025, vec![1, 0, 5], style_2025);

    let mut pos = RawMessage::default();
    pos.set_f32(1, 100.0);
    pos.set_f32(2, 50.0);
    let mut gm = RawMessage::default();
    gm.set_bytes(1, pos.encode());
    gm.set_bytes(2, sz.encode());
    let mut dr = RawMessage::default();
    dr.set_bytes(1, gm.encode());
    let mut sh_super = RawMessage::default();
    sh_super.set_bytes(1, dr.encode());
    sh_super.set_bytes(2, encode_reference(ObjectId(9601)));
    sh_super.set_bytes(3, psrc.encode());
    let mut sh_2011 = RawMessage::default();
    sh_2011.set_bytes(1, sh_super.encode());
    let sh_obj = ArchiveObject::new_single(ObjectId(9602), 2011, vec![1, 0, 5], sh_2011);

    let scene = DrawableSceneLayer::decode_from_iwa_objects(&[style_obj, sh_obj]).unwrap();
    assert_eq!(scene.nodes.len(), 1);
    match &scene.nodes[0].content {
        DrawableContent::Group { children } => {
            assert_eq!(children.len(), 2, "expected shaft + arrowhead children");
            assert!(children[0].style.stroke.is_some());
            assert_eq!(children[0].style.fill, DrawableFill::None);
            assert!(
                children[0].transform.frame.max_x < 140.0,
                "shaft should pull back from tip"
            );
            assert_eq!(
                children[1].style.fill,
                DrawableFill::Solid(ColorRgba8::PAGES_BLUE)
            );
            assert!(children[1].style.stroke.is_none());
            assert!((children[1].transform.frame.max_x - 140.0).abs() < 0.2);
        }
        other => panic!("expected arrowed line Group, got {:?}", other),
    }

    let mut deg_pt = RawMessage::default();
    deg_pt.set_f32(1, f32::NAN);
    deg_pt.set_f32(2, 0.0);
    let mut deg_el = RawMessage::default();
    deg_el.set_varint(1, 2);
    deg_el.set_bytes(2, deg_pt.encode());
    let mut deg_path = RawMessage::default();
    deg_path.replace_repeated_bytes(1, vec![path_el0.encode(), deg_el.encode()]);
    let mut deg_bsrc = RawMessage::default();
    deg_bsrc.set_bytes(2, sz.encode());
    deg_bsrc.set_bytes(3, deg_path.encode());
    let mut deg_psrc = RawMessage::default();
    deg_psrc.set_bytes(5, deg_bsrc.encode());
    let mut deg_super = RawMessage::default();
    deg_super.set_bytes(1, dr.encode());
    deg_super.set_bytes(2, encode_reference(ObjectId(9601)));
    deg_super.set_bytes(3, deg_psrc.encode());
    let mut deg_2011 = RawMessage::default();
    deg_2011.set_bytes(1, deg_super.encode());
    let deg_obj = ArchiveObject::new_single(ObjectId(9603), 2011, vec![1, 0, 5], deg_2011);
    let deg_scene = DrawableSceneLayer::decode_from_iwa_objects(&[
        ArchiveObject::new_single(
            ObjectId(9601),
            2025,
            vec![1, 0, 5],
            RawMessage::decode(&{
                let mut m = RawMessage::default();
                m.set_bytes(1, style_tsd.encode());
                m.encode()
            })
            .unwrap(),
        ),
        deg_obj,
    ])
    .unwrap();
    assert_eq!(deg_scene.nodes.len(), 1);
}
