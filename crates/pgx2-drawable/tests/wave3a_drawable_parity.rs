#![forbid(unsafe_code)]

//! Wave 3A drawable parity and fail-closed security regression tests covering
//! P0-10, P0-11, P0-12, P1-8 (drawable), P1-9 (drawable), and P2-4 (inline SVG `f23`).

use pgx2_contracts::SecurityBudget;
use pgx2_drawable::*;
use pgx2_image::RasterImage;
use pgx2_wire::{encode_reference, ArchiveObject, ObjectId, RawMessage};
use std::collections::BTreeMap;

fn make_geom(x: f32, y: f32, w: f32, h: f32, rot_deg: f32, flags: u64) -> Vec<u8> {
    let mut pt = RawMessage::default();
    pt.set_f32(1, x);
    pt.set_f32(2, y);
    let mut sz = RawMessage::default();
    sz.set_f32(1, w);
    sz.set_f32(2, h);
    let mut g = RawMessage::default();
    g.set_bytes(1, pt.encode());
    g.set_bytes(2, sz.encode());
    g.set_varint(3, flags);
    if rot_deg.abs() > 1.0e-4 {
        g.set_f32(4, rot_deg);
    }
    g.encode()
}

fn make_tsp_size(w: f32, h: f32) -> Vec<u8> {
    let mut sz = RawMessage::default();
    sz.set_f32(1, w);
    sz.set_f32(2, h);
    sz.encode()
}

fn make_tsp_point(x: f32, y: f32) -> Vec<u8> {
    let mut pt = RawMessage::default();
    pt.set_f32(1, x);
    pt.set_f32(2, y);
    pt.encode()
}

fn make_data_ref(id: u64) -> Vec<u8> {
    let mut d = RawMessage::default();
    d.set_varint(1, id);
    d.encode()
}

#[test]
fn p0_10_image_fill_native_and_synthetic_wire_tags() {
    let mut native_im = RawMessage::default();
    native_im.set_bytes(1, make_data_ref(11));
    native_im.set_bytes(3, ColorRgba8::rgba(200, 100, 50, 128).to_tsp_color_bytes());
    native_im.set_bytes(4, make_tsp_size(320.0, 240.0));
    native_im.set_bytes(6, make_data_ref(77));
    native_im.set_bytes(9, ColorRgba8::rgb(12, 34, 56).to_tsp_color_bytes());
    let mut fill_msg = RawMessage::default();
    fill_msg.set_bytes(3, native_im.encode());

    let (fill, extra) = DrawableFill::decode_tsd_fill_with_extra(&fill_msg.encode()).unwrap();
    match fill {
        DrawableFill::ImageFill {
            asset_name,
            technique,
            tint,
            ..
        } => {
            assert_eq!(technique, ImageFillTechnique::OriginalSize);
            assert_eq!(DrawableFill::parse_image_data_id(&asset_name), Some(77));
            assert_eq!(tint, Some(ColorRgba8::rgba(200, 100, 50, 128)));
        }
        other => panic!("expected ImageFill, got {:?}", other),
    }
    let im_ext = extra.image_fill.expect("image_fill_extra");
    assert_eq!(im_ext.data_id, Some(77));
    assert_eq!(im_ext.fill_size_pt, Some((320.0, 240.0)));
    assert_eq!(im_ext.reference_color, Some(ColorRgba8::rgb(12, 34, 56)));

    let mut tile_im = RawMessage::default();
    tile_im.set_bytes(1, make_data_ref(55));
    tile_im.set_varint(2, 2);
    let mut tile_fill = RawMessage::default();
    tile_fill.set_bytes(3, tile_im.encode());
    let (fill2, extra2) = DrawableFill::decode_tsd_fill_with_extra(&tile_fill.encode()).unwrap();
    assert!(matches!(
        fill2,
        DrawableFill::ImageFill {
            technique: ImageFillTechnique::Tile,
            ..
        }
    ));
    assert_eq!(extra2.image_fill.and_then(|e| e.data_id), Some(55));

    let synthetic = DrawableFill::ImageFill {
        asset_name: "brick.png".to_string(),
        technique: ImageFillTechnique::ScaleToFit,
        tint: Some(ColorRgba8::PAGES_BLUE),
        scale: 1.5,
    };
    let rt = DrawableFill::decode_tsd_fill_bytes(&synthetic.encode_tsd_fill_bytes()).unwrap();
    assert_eq!(rt, synthetic);
}

#[test]
fn p0_10_callout_point_scalar_bezier_editable_bezier_and_3004_path_sources() {
    let wrap_shape_3004 = |id: u64, frame: RectF32, ps_bytes: Vec<u8>| {
        let mut dr = RawMessage::default();
        dr.set_bytes(
            1,
            make_geom(
                frame.min_x,
                frame.min_y,
                frame.width(),
                frame.height(),
                0.0,
                3,
            ),
        );
        let mut sh = RawMessage::default();
        sh.set_bytes(1, dr.encode());
        sh.set_bytes(3, ps_bytes);
        ArchiveObject::new_single(ObjectId(id), MSG_TSD_SHAPE, vec![1, 0, 5], sh)
    };

    let mut callout = RawMessage::default();
    callout.set_bytes(1, make_tsp_size(200.0, 100.0));
    callout.set_bytes(2, make_tsp_point(40.0, 130.0));
    callout.set_f32(3, 24.0);
    callout.set_f32(4, 15.0);
    callout.set_bool(5, true);
    let mut ps_callout = RawMessage::default();
    ps_callout.set_bytes(6, callout.encode());
    let obj_callout = wrap_shape_3004(
        101,
        RectF32::from_xywh(10.0, 20.0, 200.0, 100.0),
        ps_callout.encode(),
    );
    let scene_c = DrawableSceneLayer::decode_from_iwa_objects(&[obj_callout]).unwrap();
    match &scene_c.nodes[0].content {
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(spec),
            ..
        } => {
            assert_eq!(spec.kind, PresetShapeKind::SpeechBubbleCallout);
            assert!((spec.scalar_a - 15.0).abs() < 1e-3);
            assert!((spec.scalar_b - 1.0).abs() < 1e-3);
            assert!((spec.tail_tip_norm.x - 0.20).abs() < 1e-3);
            assert!((spec.tail_tip_norm.y - 1.30).abs() < 1e-3);
            assert!((spec.tail_width_ratio - 0.24).abs() < 1e-3);
            let bp = spec.build_bezier_path(scene_c.nodes[0].transform.frame);
            assert!(bp.exact_bounds().max_y > 145.0);
        }
        other => panic!("expected callout preset, got {:?}", other),
    }

    let make_point_ps = |ptype: u64, px: f32, py: f32, sw: f32, sh: f32| {
        let mut pm = RawMessage::default();
        pm.set_varint(1, ptype);
        pm.set_bytes(2, make_tsp_point(px, py));
        pm.set_bytes(3, make_tsp_size(sw, sh));
        let mut ps = RawMessage::default();
        ps.set_bytes(3, pm.encode());
        ps.encode()
    };
    let frame = RectF32::from_xywh(0.0, 0.0, 100.0, 60.0);
    let left_obj = wrap_shape_3004(102, frame, make_point_ps(0, 30.0, 15.0, 100.0, 60.0));
    let right_obj = wrap_shape_3004(103, frame, make_point_ps(1, 70.0, 15.0, 100.0, 60.0));
    let dbl_obj = wrap_shape_3004(104, frame, make_point_ps(10, 22.0, 12.0, 100.0, 60.0));
    let plus_obj = wrap_shape_3004(105, frame, make_point_ps(200, 20.0, 10.0, 100.0, 60.0));
    let scene_p =
        DrawableSceneLayer::decode_from_iwa_objects(&[left_obj, right_obj, dbl_obj, plus_obj])
            .unwrap();
    let get_path = |id: u64| {
        let n = scene_p.nodes.iter().find(|n| n.id == ObjectId(id)).unwrap();
        match &n.content {
            DrawableContent::VectorShape { path_source, .. } => {
                path_source.resolve_local_path(n.transform.frame).0
            }
            _ => panic!("expected vector shape"),
        }
    };
    let left_p = get_path(102);
    let right_p = get_path(103);
    let left_has_left_tip = left_p.verbs.iter().any(|v| {
        matches!(v, PathVerb::LineTo(p) | PathVerb::MoveTo(p) if p.x.abs() < 1e-2 && (p.y - 30.0).abs() < 1e-2)
    });
    let right_has_right_tip = right_p.verbs.iter().any(|v| {
        matches!(v, PathVerb::LineTo(p) | PathVerb::MoveTo(p) if (p.x - 100.0).abs() < 1e-2 && (p.y - 30.0).abs() < 1e-2)
    });
    assert!(left_has_left_tip, "LeftSingleArrow must point left");
    assert!(right_has_right_tip, "RightSingleArrow must point right");
    assert_ne!(left_p, right_p);
    let dbl_node = scene_p
        .nodes
        .iter()
        .find(|n| n.id == ObjectId(104))
        .unwrap();
    if let DrawableContent::VectorShape {
        path_source: VectorPathSource::Preset(spec),
        ..
    } = &dbl_node.content
    {
        assert!((spec.scalar_a - 0.22).abs() < 1e-3);
        assert!((spec.scalar_b - 0.60).abs() < 1e-3);
    } else {
        panic!("expected DoubleArrow preset");
    }
    let plus_node = scene_p
        .nodes
        .iter()
        .find(|n| n.id == ObjectId(105))
        .unwrap();
    if let DrawableContent::VectorShape {
        path_source: VectorPathSource::Preset(spec),
        ..
    } = &plus_node.content
    {
        assert!((spec.scalar_a - 0.60).abs() < 1e-3);
        assert!((spec.scalar_b - (1.0 - 20.0 / 60.0)).abs() < 1e-3);
    } else {
        panic!("expected PlusCross preset");
    }

    let mut sc_msg = RawMessage::default();
    sc_msg.set_varint(1, 0);
    sc_msg.set_f32(2, 10.0);
    sc_msg.set_bytes(3, make_tsp_size(100.0, 100.0));
    sc_msg.set_bool(4, true);
    let mut ps_sc = RawMessage::default();
    ps_sc.set_bytes(4, sc_msg.encode());
    let sc_obj = wrap_shape_3004(
        106,
        RectF32::from_xywh(0.0, 0.0, 200.0, 200.0),
        ps_sc.encode(),
    );
    let scene_sc = DrawableSceneLayer::decode_from_iwa_objects(&[sc_obj]).unwrap();
    if let DrawableContent::VectorShape {
        path_source: VectorPathSource::Preset(spec),
        ..
    } = &scene_sc.nodes[0].content
    {
        assert!((spec.scalar_a - 20.0).abs() < 1e-3);
        assert!((spec.scalar_b - 1.0).abs() < 1e-3);
        let cont_p = spec.build_bezier_path(scene_sc.nodes[0].transform.frame);
        let circ_p = BezierPath::rounded_rect(scene_sc.nodes[0].transform.frame, 20.0);
        assert_ne!(cont_p, circ_p);
    } else {
        panic!("expected RoundedRectangle preset");
    }

    let mk_el = |et: u64, pts: &[PointF32]| {
        let mut e = RawMessage::default();
        e.set_varint(1, et);
        let encoded_pts: Vec<Vec<u8>> = pts.iter().map(|p| make_tsp_point(p.x, p.y)).collect();
        e.replace_repeated_bytes(2, encoded_pts);
        e.encode()
    };
    let mut teardrop_path = RawMessage::default();
    teardrop_path.replace_repeated_bytes(
        1,
        vec![
            mk_el(1, &[PointF32::new(50.0, 0.0)]),
            mk_el(
                4,
                &[
                    PointF32::new(70.0, 30.0),
                    PointF32::new(100.0, 50.0),
                    PointF32::new(80.0, 80.0),
                ],
            ),
            mk_el(
                4,
                &[
                    PointF32::new(70.0, 95.0),
                    PointF32::new(60.0, 100.0),
                    PointF32::new(50.0, 100.0),
                ],
            ),
            mk_el(
                4,
                &[
                    PointF32::new(40.0, 100.0),
                    PointF32::new(30.0, 95.0),
                    PointF32::new(20.0, 80.0),
                ],
            ),
            mk_el(
                4,
                &[
                    PointF32::new(0.0, 50.0),
                    PointF32::new(30.0, 30.0),
                    PointF32::new(50.0, 0.0),
                ],
            ),
            mk_el(5, &[]),
        ],
    );
    let mut bsrc = RawMessage::default();
    bsrc.set_bytes(2, make_tsp_size(100.0, 100.0));
    bsrc.set_bytes(3, teardrop_path.encode());
    let mut ps_bez = RawMessage::default();
    ps_bez.set_bytes(5, bsrc.encode());
    let bez_obj = wrap_shape_3004(
        107,
        RectF32::from_xywh(0.0, 0.0, 100.0, 100.0),
        ps_bez.encode(),
    );
    let scene_bez = DrawableSceneLayer::decode_from_iwa_objects(&[bez_obj]).unwrap();
    assert!(
        matches!(
            scene_bez.nodes[0].content,
            DrawableContent::VectorShape {
                path_source: VectorPathSource::CustomBezier { .. },
                ..
            }
        ),
        "4-cubic BezierPathSource must NOT be replaced with Ellipse"
    );

    let mk_node = |x: f32, y: f32| {
        let mut n = RawMessage::default();
        n.set_bytes(1, make_tsp_point(x, y));
        n.set_bytes(2, make_tsp_point(x, y));
        n.set_bytes(3, make_tsp_point(x, y));
        n.encode()
    };
    let mut sub = RawMessage::default();
    sub.replace_repeated_bytes(
        1,
        vec![
            mk_node(25.0, 25.0),
            mk_node(75.0, 25.0),
            mk_node(75.0, 75.0),
            mk_node(25.0, 75.0),
        ],
    );
    sub.set_bool(2, true);
    let mut ebsrc = RawMessage::default();
    ebsrc.replace_repeated_bytes(1, vec![sub.encode()]);
    ebsrc.set_bytes(2, make_tsp_size(100.0, 100.0));
    let mut ps_eb = RawMessage::default();
    ps_eb.set_bytes(8, ebsrc.encode());
    let eb_obj = wrap_shape_3004(
        108,
        RectF32::from_xywh(0.0, 0.0, 200.0, 200.0),
        ps_eb.encode(),
    );
    let scene_eb = DrawableSceneLayer::decode_from_iwa_objects(&[eb_obj]).unwrap();
    if let DrawableContent::VectorShape { path_source, .. } = &scene_eb.nodes[0].content {
        let (resolved, _) = path_source.resolve_local_path(scene_eb.nodes[0].transform.frame);
        let b = resolved.exact_bounds();
        assert!(
            (b.min_x - 50.0).abs() < 0.2,
            "expected min_x=50, got {:?}",
            b
        );
        assert!(
            (b.max_x - 150.0).abs() < 0.2,
            "expected max_x=150, got {:?}",
            b
        );
        assert!((b.min_y - 50.0).abs() < 0.2);
        assert!((b.max_y - 150.0).abs() < 0.2);
    } else {
        panic!("expected editable bezier vector shape");
    }
}

#[test]
fn p0_10_native_connection_line_3009_quadratic_vs_orthogonal() {
    let build_conn = |oid: u64, cl_type: u64| {
        let mut el0 = RawMessage::default();
        el0.set_varint(1, 1);
        el0.set_bytes(2, make_tsp_point(0.0, 0.0));
        let mut el1 = RawMessage::default();
        el1.set_varint(1, 2);
        el1.set_bytes(2, make_tsp_point(120.0, 60.0));
        let mut tsp_path = RawMessage::default();
        tsp_path.replace_repeated_bytes(1, vec![el0.encode(), el1.encode()]);
        let mut bsrc = RawMessage::default();
        bsrc.set_bytes(2, make_tsp_size(120.0, 60.0));
        bsrc.set_bytes(3, tsp_path.encode());
        let mut clps = RawMessage::default();
        clps.set_bytes(1, bsrc.encode());
        clps.set_varint(2, cl_type);
        clps.set_f32(3, 4.0);
        clps.set_f32(4, 6.0);
        let mut ps = RawMessage::default();
        ps.set_bytes(7, clps.encode());
        let mut dr = RawMessage::default();
        dr.set_bytes(1, make_geom(10.0, 20.0, 120.0, 60.0, 0.0, 3));
        let mut shape_super = RawMessage::default();
        shape_super.set_bytes(1, dr.encode());
        shape_super.set_bytes(3, ps.encode());
        let mut conn = RawMessage::default();
        conn.set_bytes(1, shape_super.encode());
        conn.set_bytes(2, encode_reference(ObjectId(500)));
        conn.set_bytes(3, encode_reference(ObjectId(501)));
        ArchiveObject::new_single(ObjectId(oid), MSG_TSD_CONNECTION_LINE, vec![1, 0, 5], conn)
    };

    let scene =
        DrawableSceneLayer::decode_from_iwa_objects(&[build_conn(601, 0), build_conn(602, 1)])
            .unwrap();
    assert_eq!(scene.nodes.len(), 2);
    let n_quad = scene.nodes.iter().find(|n| n.id == ObjectId(601)).unwrap();
    let n_ortho = scene.nodes.iter().find(|n| n.id == ObjectId(602)).unwrap();
    assert!(matches!(
        n_quad.content,
        DrawableContent::ConnectionLine {
            start: ConnectorEndpoint::Attached {
                target_id: ObjectId(500),
                ..
            },
            end: ConnectorEndpoint::Attached {
                target_id: ObjectId(501),
                ..
            },
            curve: ConnectorCurveKind::CurvedCubic { .. },
        }
    ));
    assert!(matches!(
        n_ortho.content,
        DrawableContent::ConnectionLine {
            curve: ConnectorCurveKind::OrthogonalManhattan { .. },
            ..
        }
    ));
    assert_eq!(n_quad.ext.connector_outsets_pt, Some((4.0, 6.0)));
    assert!(n_quad.ext.native_connector_path.is_some());
}

#[test]
fn p0_11_shadow_reflection_defaults_mask_transform_and_instant_alpha() {
    let mut sh_omitted = RawMessage::default();
    sh_omitted.set_f32(2, 45.0);
    sh_omitted.set_f32(3, 5.0);
    sh_omitted.set_varint(4, 8);
    sh_omitted.set_f32(5, 0.4);
    let (sh, det) = DropShadowSpec::decode_tsd_shadow_with_details(&sh_omitted.encode())
        .unwrap()
        .expect("omitted f6 must default to enabled");
    assert_eq!(det.kind, ShadowKind::Drop);
    assert!((sh.opacity - 0.4).abs() < 1e-4);

    let mut sh_disabled = sh_omitted.clone();
    sh_disabled.set_bool(6, false);
    assert!(
        DropShadowSpec::decode_tsd_shadow_bytes(&sh_disabled.encode())
            .unwrap()
            .is_none()
    );

    let mut contact = RawMessage::default();
    contact.set_f32(2, 0.35);
    contact.set_f32(4, 12.0);
    contact.set_f32(5, 0.5);
    let mut sh_contact = RawMessage::default();
    sh_contact.set_varint(7, 1);
    sh_contact.set_bytes(9, contact.encode());
    let (_, det_c) = DropShadowSpec::decode_tsd_shadow_with_details(&sh_contact.encode())
        .unwrap()
        .expect("contact shadow");
    assert_eq!(det_c.kind, ShadowKind::Contact);
    assert!((det_c.contact_height - 0.35).abs() < 1e-4);
    assert!((det_c.contact_offset - 12.0).abs() < 1e-4);
    assert!((det_c.contact_perspective - 0.5).abs() < 1e-4);

    let mut curved = RawMessage::default();
    curved.set_f32(1, -0.45);
    let mut sh_curved = RawMessage::default();
    sh_curved.set_varint(7, 2);
    sh_curved.set_bytes(10, curved.encode());
    let (_, det_cv) = DropShadowSpec::decode_tsd_shadow_with_details(&sh_curved.encode())
        .unwrap()
        .expect("curved shadow");
    assert_eq!(det_cv.kind, ShadowKind::Curved);
    assert!((det_cv.curve - (-0.45)).abs() < 1e-4);

    assert!(
        ReflectionSpec::decode_tsd_reflection_bytes(&[])
            .unwrap()
            .is_none(),
        "0-byte empty ReflectionArchive placeholder must decode as None"
    );
    let mut refl_default = RawMessage::default();
    refl_default.set_varint(2, 1);
    let refl_nonempty_default = ReflectionSpec::decode_tsd_reflection_bytes(&refl_default.encode())
        .unwrap()
        .expect("non-empty ReflectionArchive omitting f1 defaults opacity to 0.5");
    assert!((refl_nonempty_default.opacity - 0.5).abs() < 1e-4);

    let mut refl_zero = RawMessage::default();
    refl_zero.set_f32(1, 0.0);
    assert!(
        ReflectionSpec::decode_tsd_reflection_bytes(&refl_zero.encode())
            .unwrap()
            .is_none()
    );

    let mut mask_dr = RawMessage::default();
    mask_dr.set_bytes(1, make_geom(-20.0, -10.0, 140.0, 120.0, 30.0, 3 | 4));
    let mut mask_msg = RawMessage::default();
    mask_msg.set_bytes(1, mask_dr.encode());
    let mask_obj = ArchiveObject::new_single(ObjectId(701), MSG_TSD_MASK, vec![1, 0, 5], mask_msg);

    let mut ia_el0 = RawMessage::default();
    ia_el0.set_varint(1, 1);
    ia_el0.set_bytes(2, make_tsp_point(10.0, 10.0));
    let mut ia_el1 = RawMessage::default();
    ia_el1.set_varint(1, 2);
    ia_el1.set_bytes(2, make_tsp_point(90.0, 10.0));
    let mut ia_el2 = RawMessage::default();
    ia_el2.set_varint(1, 2);
    ia_el2.set_bytes(2, make_tsp_point(50.0, 90.0));
    let mut ia_el3 = RawMessage::default();
    ia_el3.set_varint(1, 5);
    let mut ia_path = RawMessage::default();
    ia_path.replace_repeated_bytes(
        1,
        vec![
            ia_el0.encode(),
            ia_el1.encode(),
            ia_el2.encode(),
            ia_el3.encode(),
        ],
    );

    let mut img_dr = RawMessage::default();
    img_dr.set_bytes(1, make_geom(50.0, 60.0, 100.0, 100.0, 0.0, 3));
    let mut img_msg = RawMessage::default();
    img_msg.set_bytes(1, img_dr.encode());
    img_msg.set_bytes(5, encode_reference(ObjectId(701)));
    img_msg.set_bytes(9, make_tsp_size(100.0, 100.0));
    img_msg.set_bytes(10, ia_path.encode());
    img_msg.set_bytes(11, make_data_ref(99));
    let img_obj = ArchiveObject::new_single(ObjectId(702), MSG_TSD_IMAGE, vec![1, 0, 5], img_msg);

    let scene = DrawableSceneLayer::decode_from_iwa_objects(&[mask_obj, img_obj]).unwrap();
    if let DrawableContent::RasterMedia(rm) = &scene.nodes[0].content {
        let m = rm.mask.as_ref().expect("mask");
        assert!(
            m.crop_norm_rect.min_x < -0.15,
            "negative mask min_x must not be clamped"
        );
        assert!(
            m.crop_norm_rect.width() > 1.35,
            "mask width > 1.0 must not be clamped"
        );
        let mt = rm.mask_transform().expect("mask_transform");
        assert!((mt.rotation_deg - (-30.0)).abs() < 1e-3);
        assert!(mt.flip_x);
        assert!(rm.instant_alpha_path().is_some());
    } else {
        panic!("expected RasterMedia");
    }
}

#[test]
fn p0_12_stroke_phase_dot_dashes_line_ends_transform_gradient_and_shape_rich_text() {
    let mut pat = RawMessage::default();
    pat.set_varint(1, 0);
    pat.set_f32(2, 3.5);
    pat.set_varint(3, 2);
    let mut packed = Vec::new();
    packed.extend_from_slice(&0.001f32.to_le_bytes());
    packed.extend_from_slice(&2.0f32.to_le_bytes());
    pat.set_bytes(4, packed);
    let mut stroke_msg = RawMessage::default();
    stroke_msg.set_bytes(1, ColorRgba8::BLACK.to_tsp_color_bytes());
    stroke_msg.set_f32(2, 2.0);
    stroke_msg.set_varint(3, 1);
    stroke_msg.set_bytes(6, pat.encode());

    let (st, phase) = DrawableStroke::decode_tsd_stroke_with_phase(&stroke_msg.encode())
        .unwrap()
        .expect("dot dash stroke");
    assert!((phase - 3.5).abs() < 1e-4);
    let segs = st.dash.resolve_segments_pt(st.width_pt);
    assert!(
        (segs[0] - 0.001).abs() < 1e-4,
        "dot segment must not clamp to 0.25: {:?}",
        segs
    );
    assert!((segs[1] - 2.0).abs() < 1e-4);

    let mut le_open_circle = RawMessage::default();
    le_open_circle.set_bool(4, false);
    le_open_circle.set_str(5, "TSDLineEndOpenCircle");
    let mut tsd_props = RawMessage::default();
    tsd_props.set_bytes(1, Vec::new());
    tsd_props.set_bytes(2, stroke_msg.encode());
    tsd_props.set_bytes(6, le_open_circle.encode());
    let mut tsd_st = RawMessage::default();
    tsd_st.set_bytes(11, tsd_props.encode());
    let mut style_2025 = RawMessage::default();
    style_2025.set_bytes(1, tsd_st.encode());
    let style_obj = ArchiveObject::new_single(ObjectId(801), 2025, vec![1, 0, 5], style_2025);

    let mut el0 = RawMessage::default();
    el0.set_varint(1, 1);
    el0.set_bytes(2, make_tsp_point(0.0, 0.0));
    let mut el1 = RawMessage::default();
    el1.set_varint(1, 4);
    el1.replace_repeated_bytes(
        2,
        vec![
            make_tsp_point(30.0, 0.0),
            make_tsp_point(60.0, 40.0),
            make_tsp_point(100.0, 40.0),
        ],
    );
    let mut curve_path = RawMessage::default();
    curve_path.replace_repeated_bytes(1, vec![el0.encode(), el1.encode()]);
    let mut bsrc = RawMessage::default();
    bsrc.set_bytes(2, make_tsp_size(100.0, 40.0));
    bsrc.set_bytes(3, curve_path.encode());
    let mut ps = RawMessage::default();
    ps.set_bytes(5, bsrc.encode());

    let mut dr = RawMessage::default();
    dr.set_bytes(1, make_geom(10.0, 20.0, 100.0, 40.0, 0.0, 3));
    let mut sh_super = RawMessage::default();
    sh_super.set_bytes(1, dr.encode());
    sh_super.set_bytes(2, encode_reference(ObjectId(801)));
    sh_super.set_bytes(3, ps.encode());
    sh_super.set_f32(6, 1.5);
    let mut sh_2011 = RawMessage::default();
    sh_2011.set_bytes(1, sh_super.encode());
    let sh_obj = ArchiveObject::new_single(ObjectId(802), 2011, vec![1, 0, 5], sh_2011);

    let scene = DrawableSceneLayer::decode_from_iwa_objects(&[style_obj, sh_obj]).unwrap();
    let grp = &scene.nodes[0];
    assert!((grp.ext.dash_phase_pt - 5.0).abs() < 1e-3);
    assert!((grp.ext.stroke_pattern_offset_distance_pt - 1.5).abs() < 1e-3);
    match &grp.content {
        DrawableContent::Group { children } => {
            assert_eq!(
                children.len(),
                2,
                "curved open line must expand into shaft + OpenCircle"
            );
            assert_eq!(
                children[1].style.fill,
                DrawableFill::None,
                "OpenCircle must NOT be filled"
            );
            assert!(
                children[1].style.stroke.is_some(),
                "OpenCircle must be stroked"
            );
        }
        other => panic!("expected arrowed curve Group, got {:?}", other),
    }

    let mut le_el0 = RawMessage::default();
    le_el0.set_varint(1, 1);
    le_el0.set_bytes(2, make_tsp_point(0.0, 0.0));
    let mut le_el1 = RawMessage::default();
    le_el1.set_varint(1, 2);
    le_el1.set_bytes(2, make_tsp_point(3.0, 6.0));
    let mut le_el2 = RawMessage::default();
    le_el2.set_varint(1, 2);
    le_el2.set_bytes(2, make_tsp_point(6.0, 0.0));
    let mut le_el3 = RawMessage::default();
    le_el3.set_varint(1, 5);
    let mut le_tsp = RawMessage::default();
    le_tsp.replace_repeated_bytes(
        1,
        vec![
            le_el0.encode(),
            le_el1.encode(),
            le_el2.encode(),
            le_el3.encode(),
        ],
    );
    let mut le_custom = RawMessage::default();
    le_custom.set_bytes(1, le_tsp.encode());
    le_custom.set_bytes(3, make_tsp_point(3.0, 1.0));
    le_custom.set_bool(4, true);
    le_custom.set_str(5, "TSDLineEndCustomArrow");
    let mut tsd_props_poly = RawMessage::default();
    tsd_props_poly.set_bytes(1, Vec::new());
    tsd_props_poly.set_bytes(2, stroke_msg.encode());
    tsd_props_poly.set_bytes(6, le_custom.encode());
    let mut tsd_st_poly = RawMessage::default();
    tsd_st_poly.set_bytes(11, tsd_props_poly.encode());
    let style_3025 = ArchiveObject::new_single(ObjectId(803), 3025, vec![1, 0, 5], tsd_st_poly);

    let mut pl0 = RawMessage::default();
    pl0.set_varint(1, 1);
    pl0.set_bytes(2, make_tsp_point(0.0, 0.0));
    let mut pl1 = RawMessage::default();
    pl1.set_varint(1, 2);
    pl1.set_bytes(2, make_tsp_point(50.0, 0.0));
    let mut pl2 = RawMessage::default();
    pl2.set_varint(1, 2);
    pl2.set_bytes(2, make_tsp_point(50.0, 60.0));
    let mut poly_path = RawMessage::default();
    poly_path.replace_repeated_bytes(1, vec![pl0.encode(), pl1.encode(), pl2.encode()]);
    let mut poly_bsrc = RawMessage::default();
    poly_bsrc.set_bytes(2, make_tsp_size(50.0, 60.0));
    poly_bsrc.set_bytes(3, poly_path.encode());
    let mut poly_ps = RawMessage::default();
    poly_ps.set_bytes(5, poly_bsrc.encode());
    let mut poly_dr = RawMessage::default();
    poly_dr.set_bytes(1, make_geom(0.0, 0.0, 50.0, 60.0, 0.0, 3));
    let mut poly_3004 = RawMessage::default();
    poly_3004.set_bytes(1, poly_dr.encode());
    poly_3004.set_bytes(2, encode_reference(ObjectId(803)));
    poly_3004.set_bytes(3, poly_ps.encode());
    let poly_obj =
        ArchiveObject::new_single(ObjectId(804), MSG_TSD_SHAPE, vec![1, 0, 5], poly_3004);
    let poly_scene = DrawableSceneLayer::decode_from_iwa_objects(&[style_3025, poly_obj]).unwrap();
    let poly_grp = &poly_scene.nodes[0];
    assert!(poly_grp
        .ext
        .end_line_end
        .as_ref()
        .is_some_and(|le| le.path.is_some() && le.is_filled));
    assert!(matches!(
        &poly_grp.content,
        DrawableContent::Group { children } if children.len() == 2
    ));

    let mut tg = RawMessage::default();
    tg.set_bytes(1, make_tsp_point(20.0, 10.0));
    tg.set_bytes(2, make_tsp_point(80.0, 90.0));
    tg.set_bytes(3, make_tsp_size(100.0, 100.0));
    let mut stop0 = RawMessage::default();
    stop0.set_bytes(1, ColorRgba8::WHITE.to_tsp_color_bytes());
    stop0.set_f32(2, 0.0);
    let mut stop1 = RawMessage::default();
    stop1.set_bytes(1, ColorRgba8::PAGES_BLUE.to_tsp_color_bytes());
    stop1.set_f32(2, 1.0);
    let mut grad = RawMessage::default();
    grad.set_varint(1, 0);
    grad.replace_repeated_bytes(2, vec![stop0.encode(), stop1.encode()]);
    grad.set_bytes(6, tg.encode());
    let mut fill_tg = RawMessage::default();
    fill_tg.set_bytes(2, grad.encode());
    let (_, fext) = DrawableFill::decode_tsd_fill_with_extra(&fill_tg.encode()).unwrap();
    let tgg = fext.transform_gradient.expect("transform_gradient");
    assert!(!tgg.is_radial);
    assert!((tgg.start_norm.x - 0.2).abs() < 1e-4);
    assert!((tgg.start_norm.y - 0.1).abs() < 1e-4);
    assert!((tgg.end_norm.x - 0.8).abs() < 1e-4);
    assert!((tgg.end_norm.y - 0.9).abs() < 1e-4);

    let mut p_cprops = RawMessage::default();
    p_cprops.set_f32(3, 14.0);
    p_cprops.set_str(5, "Helvetica");
    let mut p_pprops = RawMessage::default();
    p_pprops.set_varint(1, 2);
    let mut pstyle_2022 = RawMessage::default();
    pstyle_2022.set_bytes(11, p_cprops.encode());
    pstyle_2022.set_bytes(12, p_pprops.encode());
    let pstyle_obj = ArchiveObject::new_single(ObjectId(810), 2022, vec![1, 0, 5], pstyle_2022);

    let mut c_props = RawMessage::default();
    c_props.set_bool(1, true);
    c_props.set_bytes(7, ColorRgba8::rgb(220, 38, 38).to_tsp_color_bytes());
    let mut cstyle_2021 = RawMessage::default();
    cstyle_2021.set_bytes(11, c_props.encode());
    let cstyle_obj = ArchiveObject::new_single(ObjectId(811), 2021, vec![1, 0, 5], cstyle_2021);

    let mut pe0 = RawMessage::default();
    pe0.set_varint(1, 0);
    pe0.set_bytes(2, encode_reference(ObjectId(810)));
    let mut ptbl = RawMessage::default();
    ptbl.replace_repeated_bytes(1, vec![pe0.encode()]);
    let mut ce0 = RawMessage::default();
    ce0.set_varint(1, 6);
    ce0.set_bytes(2, encode_reference(ObjectId(811)));
    let mut ctbl = RawMessage::default();
    ctbl.replace_repeated_bytes(1, vec![ce0.encode()]);
    let mut stor = RawMessage::default();
    stor.replace_repeated_bytes(3, vec![b"Hello Bold\nLine2".to_vec()]);
    stor.set_bytes(5, ptbl.encode());
    stor.set_bytes(8, ctbl.encode());
    let stor_obj = ArchiveObject::new_single(ObjectId(812), 2001, vec![1, 0, 5], stor);

    let mut sdr = RawMessage::default();
    sdr.set_bytes(1, make_geom(0.0, 0.0, 150.0, 80.0, 0.0, 3));
    let mut ssup = RawMessage::default();
    ssup.set_bytes(1, sdr.encode());
    let mut s2011 = RawMessage::default();
    s2011.set_bytes(1, ssup.encode());
    s2011.set_bytes(2, encode_reference(ObjectId(812)));
    let s2011_obj = ArchiveObject::new_single(ObjectId(813), 2011, vec![1, 0, 5], s2011);

    let rscene =
        DrawableSceneLayer::decode_from_iwa_objects(&[pstyle_obj, cstyle_obj, stor_obj, s2011_obj])
            .unwrap();
    let rnode = &rscene.nodes[0];
    let rt = rnode.ext.rich_text.as_ref().expect("rich_text preserved");
    assert_eq!(rt.paragraphs.len(), 2);
    assert_eq!(rt.paragraphs[0].alignment, ShapeTextAlignment::Center);
    assert_eq!(rt.paragraphs[0].runs.len(), 2);
    assert_eq!(rt.paragraphs[0].runs[0].text, "Hello ");
    assert!(!rt.paragraphs[0].runs[0].bold);
    assert_eq!(rt.paragraphs[0].runs[1].text, "Bold");
    assert!(rt.paragraphs[0].runs[1].bold);
    assert_eq!(
        rt.paragraphs[0].runs[1].color,
        Some(ColorRgba8::rgb(220, 38, 38))
    );
    assert_eq!(rt.paragraphs[0].runs[1].font_size_pt, Some(14.0));
}

#[test]
fn p1_8_p1_9_p2_4_blend_modes_prebaked_adjustments_movie_captions_and_inline_svg() {
    let mut pdf_names = std::collections::BTreeSet::new();
    for mode in ExtendedBlendMode::ALL_16 {
        assert!(pdf_names.insert(mode.pdf_name()));
        let blended = mode.blend_rgba8_pixel([120, 180, 60, 255], [200, 80, 160, 255]);
        assert_eq!(blended[3], 255);
    }
    assert_eq!(
        ExtendedBlendMode::Difference.blend_rgba8_pixel([200, 100, 50, 255], [50, 100, 200, 255]),
        [150, 0, 150, 255]
    );

    let budget = SecurityBudget::strict_default();
    let img = RasterImage::new_rgba(4, 4, [100, 120, 140, 255].repeat(16)).unwrap();
    let png_bytes = img.to_png_bytes().unwrap();

    let mut adj = RawMessage::default();
    adj.set_f32(1, 1.5);
    adj.set_f32(4, 0.4);
    adj.set_f32(5, -0.3);
    adj.set_f32(7, 0.25);
    adj.set_bool(13, true);

    let mut title_stor = RawMessage::default();
    title_stor.replace_repeated_bytes(3, vec![b"Figure 1".to_vec()]);
    let title_obj = ArchiveObject::new_single(ObjectId(900), 2001, vec![1, 0, 5], title_stor);

    let mut cap_stor = RawMessage::default();
    cap_stor.replace_repeated_bytes(3, vec![b"Visible Caption".to_vec()]);
    let cap_obj = ArchiveObject::new_single(ObjectId(901), 2001, vec![1, 0, 5], cap_stor);

    let mut prebaked_dr = RawMessage::default();
    prebaked_dr.set_bytes(1, make_geom(10.0, 20.0, 80.0, 80.0, 0.0, 3));
    prebaked_dr.set_bytes(10, encode_reference(ObjectId(901)));
    prebaked_dr.set_bytes(11, encode_reference(ObjectId(900)));
    prebaked_dr.set_bool(12, false);
    prebaked_dr.set_bool(13, false);
    let mut prebaked_msg = RawMessage::default();
    prebaked_msg.set_bytes(1, prebaked_dr.encode());
    prebaked_msg.set_bytes(11, make_data_ref(10));
    prebaked_msg.set_bytes(14, adj.encode());
    prebaked_msg.set_bytes(17, make_data_ref(20));
    prebaked_msg.set_str(12, "prebaked.png");
    let prebaked_obj =
        ArchiveObject::new_single(ObjectId(902), MSG_TSD_IMAGE, vec![1, 0, 5], prebaked_msg);

    let mut movie_dr = RawMessage::default();
    movie_dr.set_bytes(1, make_geom(120.0, 20.0, 160.0, 90.0, 0.0, 3));
    let mut movie_msg = RawMessage::default();
    movie_msg.set_bytes(1, movie_dr.encode());
    movie_msg.set_bytes(15, make_data_ref(303));
    let movie_obj =
        ArchiveObject::new_single(ObjectId(903), MSG_TSD_MOVIE, vec![1, 0, 5], movie_msg);

    let svg_payload = br##"<svg viewBox="0 0 100 100">
        <defs><rect x="0" y="0" width="100" height="100" fill="red"/></defs>
        <g transform="translate(10,10) scale(0.8)" fill="#2563EB">
            <rect x="0" y="0" width="50" height="40" rx="6"/>
            <circle cx="70" cy="60" r="15" style="fill:orange;stroke:#111111;stroke-width:2"/>
            <polygon points="10,80 30,60 50,80" fill="rgba(0,128,0,0.5)"/>
        </g>
    </svg>"##;
    let mut svg_dr = RawMessage::default();
    svg_dr.set_bytes(1, make_geom(10.0, 140.0, 100.0, 100.0, 0.0, 3));
    let mut svg_img_msg = RawMessage::default();
    svg_img_msg.set_bytes(1, svg_dr.encode());
    svg_img_msg.set_bytes(23, svg_payload.to_vec());
    let svg_obj =
        ArchiveObject::new_single(ObjectId(904), MSG_TSD_IMAGE, vec![1, 0, 5], svg_img_msg);

    let scene = DrawableSceneLayer::decode_from_iwa_objects(&[
        title_obj,
        cap_obj,
        prebaked_obj,
        movie_obj,
        svg_obj,
    ])
    .unwrap();
    assert_eq!(scene.nodes.len(), 3);

    let n_img = scene.nodes.iter().find(|n| n.id == ObjectId(902)).unwrap();
    let cm = n_img.ext.caption_meta.as_ref().expect("caption_meta");
    assert_eq!(cm.title.as_deref(), Some("Figure 1"));
    assert_eq!(cm.caption.as_deref(), Some("Visible Caption"));
    if let DrawableContent::RasterMedia(rm) = &n_img.content {
        assert!(rm.uses_prebaked_adjustments);
        let ea = rm.extra_adjustments();
        assert!((ea.highlights - 0.4).abs() < 1e-4);
        assert!((ea.shadows - (-0.3)).abs() < 1e-4);
        assert!((ea.denoise - 0.25).abs() < 1e-4);
        assert!(ea.enhance);
    } else {
        panic!("expected RasterMedia");
    }

    let n_mov = scene.nodes.iter().find(|n| n.id == ObjectId(903)).unwrap();
    if let DrawableContent::RasterMedia(rm) = &n_mov.content {
        assert!(rm.is_movie_poster);
        assert_eq!(rm.data_id, 303);
    } else {
        panic!("expected movie poster RasterMedia");
    }

    let n_svg = scene.nodes.iter().find(|n| n.id == ObjectId(904)).unwrap();
    if let DrawableContent::RasterMedia(rm) = &n_svg.content {
        let doc = rm.inline_svg().expect("parsed inline SVG");
        assert_eq!(doc.shapes.len(), 3, "defs shape must be excluded");
    } else {
        panic!("expected inline SVG RasterMedia");
    }

    let mut assets = BTreeMap::new();
    assets.insert("prebaked.png".to_string(), png_bytes.clone());
    let emitted = render_standalone_drawable_svg(&scene, 0, 400.0, 300.0, 72, &budget, &|k| {
        assets.get(k).map(|v| v.as_slice())
    });
    let expected_raw_uri = pgx2_image::raw_bytes_to_svg_data_uri_fast(&png_bytes, &budget).unwrap();
    assert!(
        emitted.contains(&expected_raw_uri),
        "prebaked image must NOT double-apply adjustments in svg_emit"
    );
    assert!(emitted.contains("Figure 1"));
    assert!(emitted.contains("Visible Caption"));
    assert!(emitted.contains("#2563EB"));
}

#[test]
fn p2_4_inline_svg_subset_adversarial_fail_closed() {
    let budget = SecurityBudget::strict_default();

    let xxe = b"<!DOCTYPE svg [ <!ENTITY bomb \"AAAA\"> ]><svg><path d=\"M 0 0 L 10 10\"/></svg>";
    assert!(parse_svg_subset(xxe, &budget).is_err());

    let custom_ent = b"<svg viewBox=\"0 0 10 10\"><path d=\"&evil;\"/></svg>";
    assert!(parse_svg_subset(custom_ent, &budget).is_err());

    let mut deep = String::from("<svg viewBox=\"0 0 10 10\">");
    for _ in 0..70 {
        deep.push_str("<g>");
    }
    deep.push_str("<rect width=\"1\" height=\"1\"/>");
    for _ in 0..70 {
        deep.push_str("</g>");
    }
    deep.push_str("</svg>");
    assert!(matches!(
        parse_svg_subset(deep.as_bytes(), &budget),
        Err(DrawableError::MaxGroupDepthExceeded { .. })
    ));

    let unclosed = b"<svg viewBox=\"0 0 10 10\"><g><rect width=\"5\" height=\"5\"/></svg>";
    assert!(parse_svg_subset(unclosed, &budget).is_err());

    let not_svg = b"<html><body>nope</body></html>";
    assert!(parse_svg_subset(not_svg, &budget).is_err());

    let invalid_utf8 = &[0xFF, 0xFE, 0xFD];
    assert!(parse_svg_subset(invalid_utf8, &budget).is_err());
}
