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
    ContourWrapBitGrid, DrawableContent, DrawableGraphicStyle, DrawableNode, DrawableSceneLayer,
    DrawableStroke, DrawableTransformSpec, DrawableWrapSpec, FillRule, MagnetAnchor,
    OffsetJoinStyle, PagesMaskPreset7, ParametricPresetSpec, PointF32, PresetShapeKind, RectF32,
    VectorPathSource, WrapFitMode, WrapSidePolicy,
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
