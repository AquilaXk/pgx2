#![forbid(unsafe_code)]

//! Vector drawable scene graph, Bezier paths, arrowheads, gradients, shadows, and contour wrap.

mod bezier;
mod connector;
mod contour_wrap;
mod node;
mod path_ops;
mod presets;
mod style;
mod svg_emit;
mod svg_subset;

#[doc(hidden)]
pub use bezier::{
    ArcLengthSample, BezierPath, CubicSegment, PathArcLengthTable, PathVerb, SubpathPolyline,
    KAPPA_CIRCLE_CUBIC,
};
#[doc(hidden)]
pub use bezier::{DrawableError, PointF32, RectF32};
#[doc(hidden)]
pub use connector::{
    solve_connector_route, solve_connector_route_with_line_ends, ConnectorCurveKind,
    ConnectorEndpoint, MagnetAnchor, RoutedConnectorGeometry,
};
#[doc(hidden)]
pub use contour_wrap::{
    naive_polygon_line_wrap, ContourBandPlacement, ContourObstacle, ContourWrapBitGrid,
    WrapChordQ26, WrapFitMode, WrapSidePolicy,
};
#[doc(hidden)]
pub use node::{
    DrawableCaptionMeta, DrawableContent, DrawableHitResult, DrawableHitZone,
    DrawableNodeExtensions, DrawableTransformSpec, DrawableWrapSpec, ExtendedImageAdjustments,
    ImageMaskSpec, RasterMediaExtra, RasterMediaSpec, ShapeRichText, ShapeRichTextParagraph,
    ShapeRichTextRun, ShapeTextAlignment, VectorPathSource, MSG_TP_DRAWABLES_ZORDER,
    MSG_TSD_CONNECTION_LINE, MSG_TSD_GROUP, MSG_TSD_IMAGE, MSG_TSD_MASK, MSG_TSD_MEDIA_STYLE,
    MSG_TSD_MOVIE, MSG_TSD_SHAPE,
};
#[doc(hidden)]
pub use node::{DrawableNode, DrawableSceneLayer, PagesMaskPreset7};
#[doc(hidden)]
pub use path_ops::{
    clip_polygon_to_rect_sutherland_hodgman, closest_point_on_segment, convex_hull_monotone_chain,
    ensure_ccw_screen, ensure_clockwise_screen, offset_closed_polygon_outward,
    offset_path_outward_polygons, path_contains_point, path_hits_stroke, polygon_area_abs_f32,
    polygon_centroid_f32, polygon_contains_point, polygon_signed_area_f32,
    scanline_x_chords_for_polygons, segment_intersection, winding_number_polygon, FillRule,
    OffsetJoinStyle,
};
#[doc(hidden)]
pub use presets::{ParametricPresetSpec, PresetShapeKind};
#[doc(hidden)]
pub use style::ColorRgba8;
#[doc(hidden)]
pub use style::{
    ArrowheadKind, DashPattern, DrawableFill, DrawableGraphicStyle, DrawableStroke, DropShadowSpec,
    ExtendedBlendMode, FillDecodeExtra, GradientStop, ImageFillExtra, ImageFillTechnique, LineCap,
    LineJoin, NativeLineEndSpec, ReflectionSpec, ShadowDetails, ShadowKind,
    TransformGradientGeometry,
};
#[doc(hidden)]
pub use svg_emit::{preview_style_summary, render_standalone_drawable_svg, DrawableSvgEmitter};
#[doc(hidden)]
pub use svg_subset::{parse_svg_subset, InlineSvgDocument, InlineSvgShape};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, SecurityBudget};
    use pgx2_image::RasterImage;
    use pgx2_wire::ObjectId;
    use std::collections::BTreeMap;

    #[test]
    fn svg_path_codec_cubic_tight_bounds_and_24_presets_roundtrip() {
        let d = "M 10 20 L 90 20 Q 110 20 110 40 C 110 80 70 100 50 100 A 20 20 0 0 1 10 60 Z";
        let parsed = BezierPath::parse_svg_d(d).unwrap();
        assert!(parsed.verb_count() >= 6);
        let bounds = parsed.exact_bounds();
        assert!(bounds.width() >= 95.0 && bounds.height() >= 75.0);

        let re_d = parsed.to_svg_d(3);
        let reparsed = BezierPath::parse_svg_d(&re_d).unwrap();
        let rb = reparsed.exact_bounds();
        assert!(
            (bounds.min_x - rb.min_x).abs() < 0.05,
            "bounds={:?} rb={:?} re_d={}",
            bounds,
            rb,
            re_d
        );
        assert!((bounds.max_y - rb.max_y).abs() < 0.05);

        let frame = RectF32::from_xywh(40.0, 50.0, 160.0, 120.0);
        for kind in PresetShapeKind::ALL_24 {
            let spec = ParametricPresetSpec::for_kind(kind);
            let path = spec.build_bezier_path(frame);
            assert!(!path.is_empty(), "preset {:?} produced empty path", kind);
            let eb = path.exact_bounds();
            assert!(eb.width() > 50.0 && eb.height() > 40.0);
            let tbox = spec.interior_text_box(frame, [4.0, 4.0, 4.0, 4.0]);
            assert!(tbox.width() > 10.0 && tbox.height() > 10.0);
        }
    }

    #[test]
    fn donut_evenodd_hit_test_and_contour_wrap_bitgrid_match_naive_scan() {
        let frame = RectF32::from_xywh(120.0, 100.0, 160.0, 160.0);
        let donut =
            ParametricPresetSpec::for_kind(PresetShapeKind::DonutRing).build_bezier_path(frame);
        assert!(!path_contains_point(
            &donut,
            PointF32::new(200.0, 180.0),
            FillRule::EvenOdd,
            0.25
        ));
        assert!(path_contains_point(
            &donut,
            PointF32::new(135.0, 180.0),
            FillRule::EvenOdd,
            0.25
        ));

        let diamond =
            ParametricPresetSpec::for_kind(PresetShapeKind::Diamond).build_bezier_path(frame);
        let obs = ContourObstacle::from_bezier_path(
            ObjectId(7001),
            &diamond,
            Affine2DQ26::IDENTITY,
            8.0,
            WrapFitMode::AroundContour,
            WrapSidePolicy::LeftOnly,
            FillRule::NonZero,
        );
        let grid = ContourWrapBitGrid::build_from_obstacles(std::slice::from_ref(&obs));
        assert!(grid.occupied_band_count() > 10);

        let col_x = Q26Pt::from_pt_f32(72.0).0;
        let col_w = Q26Pt::from_pt_f32(468.0).0;
        let line_h = Q26Pt::from_pt_f32(14.0).0;
        let min_w = Q26Pt::from_pt_f32(36.0).0;

        let apex_band = grid.resolve_band(col_x, col_w, Q26Pt::from_pt_f32(104.0).0, line_h, min_w);
        let equator_band =
            grid.resolve_band(col_x, col_w, Q26Pt::from_pt_f32(174.0).0, line_h, min_w);
        match (apex_band, equator_band) {
            (
                ContourBandPlacement::Available {
                    width_q26: w_apex, ..
                },
                ContourBandPlacement::Available {
                    width_q26: w_eq, ..
                },
            ) => {
                assert!(
                    w_apex > w_eq + Q26Pt::from_pt_f32(40.0).0,
                    "diamond apex line should be wider than equator line: {} vs {}",
                    w_apex,
                    w_eq
                );
            }
            other => panic!("expected available bands on diamond contour: {:?}", other),
        }

        let naive_eq = naive_polygon_line_wrap(
            std::slice::from_ref(&obs),
            col_x,
            col_w,
            Q26Pt::from_pt_f32(174.0).0,
            line_h,
            min_w,
        );
        if let (
            ContourBandPlacement::Available { width_q26: wf, .. },
            ContourBandPlacement::Available { width_q26: wn, .. },
        ) = (equator_band, naive_eq)
        {
            assert!((wf - wn).abs() <= Q26Pt::from_pt_f32(4.0).0);
        }
    }

    #[test]
    fn group_connector_masked_image_iwa_roundtrip_and_svg_emit() {
        let budget = SecurityBudget::strict_default();
        let mut rgba = vec![0u8; 32 * 32 * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[30, 144, 255, 255]);
        }
        let img = RasterImage::new_rgba(32, 32, rgba).unwrap();
        let png_bytes = img.to_png_bytes().unwrap();

        let box_a = DrawableNode {
            id: ObjectId(9101),
            page_index: 0,
            z_order: 1,
            transform: DrawableTransformSpec::from_xywh(60.0, 80.0, 120.0, 70.0),
            style: DrawableGraphicStyle::pages_accent_blue_gradient(),
            wrap: DrawableWrapSpec::contour(10.0),
            accessibility_description: "Start Star".to_string(),
            locked: false,
            content: DrawableContent::VectorShape {
                path_source: VectorPathSource::Preset(ParametricPresetSpec::with_star(5, 0.45)),
                text_caption: "Alpha".to_string(),
            },
            ext: Box::default(),
        };

        let mut media = RasterMediaSpec::new("hero.png", 42);
        media.natural_pixel_size = Some((32, 32));
        media.mask = Some(ImageMaskSpec {
            crop_norm_rect: RectF32::from_xywh(0.0, 0.0, 1.0, 1.0),
            mask_shape: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Ellipse,
            )),
        });
        let img_node = DrawableNode {
            id: ObjectId(9102),
            page_index: 0,
            z_order: 2,
            transform: DrawableTransformSpec::from_xywh(300.0, 180.0, 110.0, 110.0),
            style: DrawableGraphicStyle::pages_image_frame(),
            wrap: DrawableWrapSpec::alpha_channel(8.0, 128),
            accessibility_description: "Masked Avatar".to_string(),
            locked: false,
            content: DrawableContent::RasterMedia(media),
            ext: Box::default(),
        };

        let conn_node = DrawableNode {
            id: ObjectId(9103),
            page_index: 0,
            z_order: 3,
            transform: DrawableTransformSpec::from_xywh(180.0, 115.0, 120.0, 120.0),
            style: DrawableGraphicStyle::pages_connector_slate(ArrowheadKind::StealthBarb),
            wrap: DrawableWrapSpec::none_overlay(),
            accessibility_description: "Flow Connector".to_string(),
            locked: false,
            content: DrawableContent::ConnectionLine {
                start: ConnectorEndpoint::Attached {
                    target_id: ObjectId(9101),
                    magnet: MagnetAnchor::AutoNearest,
                },
                end: ConnectorEndpoint::Attached {
                    target_id: ObjectId(9102),
                    magnet: MagnetAnchor::AutoNearest,
                },
                curve: ConnectorCurveKind::OrthogonalManhattan {
                    corner_radius_pt: 8.0,
                    mid_offset_pt: 0.0,
                },
            },
            ext: Box::default(),
        };

        let mut scene = DrawableSceneLayer::new();
        scene.push_node(box_a);
        scene.push_node(img_node);
        scene.push_node(conn_node);
        scene.validate_budget(&budget).unwrap();

        let hit = scene
            .hit_test_page_q26(0, PointQ26::from_pt_f32(120.0, 115.0))
            .unwrap();
        assert_eq!(hit.drawable_id, ObjectId(9101));

        let iwa_objs = scene.encode_to_iwa_objects();
        assert_eq!(iwa_objs.len(), 3);
        let decoded_scene = DrawableSceneLayer::decode_from_iwa_objects(&iwa_objs).unwrap();
        assert_eq!(decoded_scene.nodes.len(), 3);

        let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        assets.insert("Data/hero.png".to_string(), png_bytes);
        let svg =
            render_standalone_drawable_svg(&decoded_scene, 0, 612.0, 792.0, 96, &budget, &|k| {
                assets.get(k).map(|v| v.as_slice())
            });
        assert!(svg.contains("<linearGradient"));
        assert!(svg.contains("<clipPath"));
        assert!(svg.contains("data:image/png;base64,"));
        assert!(svg.contains("data-kind=\"connection-line\""));
    }
}
