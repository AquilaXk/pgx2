#![forbid(unsafe_code)]

use crate::bezier::{PointF32, RectF32};
use crate::connector::solve_connector_route_with_line_ends;
use crate::node::{
    DrawableCaptionMeta, DrawableContent, DrawableNode, DrawableSceneLayer, RasterMediaSpec,
};
use crate::path_ops::FillRule;
use crate::style::{
    ColorRgba8, DrawableFill, DrawableGraphicStyle, DrawableStroke, DropShadowSpec,
    ExtendedBlendMode, TransformGradientGeometry,
};
use crate::svg_subset::{parse_svg_subset, InlineSvgDocument};
use pgx2_contracts::{Affine2DQ26, SecurityBudget};
use pgx2_image::{
    apply_image_adjustments, crop_rgba_image, decode_image, raw_bytes_to_svg_data_uri_fast,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub struct DrawableSvgEmitter<'a> {
    pub dpi: u32,
    pub scale_px_per_pt: f32,
    pub budget: &'a SecurityBudget,
    pub media_lookup: &'a (dyn Fn(&str) -> Option<&'a [u8]> + 'a),
}

impl<'a> DrawableSvgEmitter<'a> {
    pub fn new(
        dpi: u32,
        budget: &'a SecurityBudget,
        media_lookup: &'a (dyn Fn(&str) -> Option<&'a [u8]> + 'a),
    ) -> Self {
        let eff_dpi = if dpi == 0 { 96 } else { dpi };
        Self {
            dpi: eff_dpi,
            scale_px_per_pt: (eff_dpi as f32) / 72.0,
            budget,
            media_lookup,
        }
    }

    pub fn emit_page_layer(
        &self,
        scene: &DrawableSceneLayer,
        page_index: u32,
        defs_out: &mut String,
        body_out: &mut String,
    ) {
        let sorted = scene.page_nodes_sorted(page_index);
        if sorted.is_empty() {
            return;
        }
        let frames = scene.page_frame_lookup(page_index);
        let mut seq = 0u32;
        for node in sorted {
            self.emit_node(
                node,
                page_index,
                Affine2DQ26::IDENTITY,
                &frames,
                &mut seq,
                defs_out,
                body_out,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_node(
        &self,
        node: &DrawableNode,
        page_index: u32,
        parent_xf: Affine2DQ26,
        frames: &BTreeMap<ObjectId, RectF32>,
        seq: &mut u32,
        defs_out: &mut String,
        body_out: &mut String,
    ) {
        *seq += 1;
        let uid = format!("p{}d{}s{}", page_index, node.id.0, *seq);
        let scale = self.scale_px_per_pt;

        let filter_attr = if let Some(sh) = &node.style.shadow {
            let fid = format!("flt-{}", uid);
            emit_shadow_filter_def(&fid, sh, scale, defs_out);
            format!(" filter=\"url(#{})\"", fid)
        } else {
            String::new()
        };

        let opacity_attr = if node.style.opacity < 0.999 {
            format!(" opacity=\"{:.3}\"", node.style.opacity.clamp(0.0, 1.0))
        } else {
            String::new()
        };

        let blend_attr = if node.ext.blend_mode != ExtendedBlendMode::Normal {
            format!(
                " style=\"mix-blend-mode:{}\"",
                node.ext.blend_mode.svg_mix_blend_mode()
            )
        } else {
            String::new()
        };

        let xf_attr = build_svg_transform_attr(
            &node.transform.frame,
            node.transform.rotation_deg,
            node.transform.flip_x,
            node.transform.flip_y,
            scale,
        );

        match &node.content {
            DrawableContent::Group { children } => {
                let _ = writeln!(
                    body_out,
                    "  <g data-drawable-id=\"{}\" data-kind=\"group\"{}{}{}{}>",
                    node.id.0, xf_attr, opacity_attr, filter_attr, blend_attr
                );
                let world_xf = node.transform.to_world_affine_q26().compose(parent_xf);
                for child in children {
                    self.emit_node(child, page_index, world_xf, frames, seq, defs_out, body_out);
                }
                emit_caption_meta_svg(
                    node.ext.caption_meta.as_ref(),
                    node.transform.frame,
                    scale,
                    body_out,
                );
                body_out.push_str("  </g>\n");
            }
            DrawableContent::VectorShape {
                path_source,
                text_caption,
            } => {
                let (local_path, fill_rule) = path_source.resolve_local_path(node.transform.frame);
                let scaled_path =
                    local_path.map_points(|p| PointF32::new(p.x * scale, p.y * scale));
                let half_px = node
                    .style
                    .stroke
                    .as_ref()
                    .map(|s| ((s.width_pt * scale).round() as i32) & 1 == 1)
                    .unwrap_or(false);
                let d_str = scaled_path.to_pixel_snapped_svg_d(72, half_px);

                let fill_attrs = self.emit_fill_defs_and_attrs(
                    &uid,
                    &node.style.fill,
                    node.ext.transform_gradient.as_ref(),
                    node.transform.frame,
                    defs_out,
                );
                let stroke_attrs =
                    emit_stroke_attrs(node.style.stroke.as_ref(), node.ext.dash_phase_pt, scale);
                let rule_attr = if fill_rule == FillRule::EvenOdd {
                    " fill-rule=\"evenodd\""
                } else {
                    ""
                };

                let _ = writeln!(
                    body_out,
                    "  <g data-drawable-id=\"{}\" data-kind=\"vector-shape\"{}{}{}{}>",
                    node.id.0, xf_attr, opacity_attr, filter_attr, blend_attr
                );
                let _ = writeln!(
                    body_out,
                    "    <path d=\"{}\"{}{}{}/>",
                    d_str, rule_attr, fill_attrs, stroke_attrs
                );

                if !text_caption.trim().is_empty() {
                    let tbox = path_source
                        .interior_text_box(node.transform.frame, node.style.text_inset_ltrb_pt);
                    let cx_px = tbox.center().x * scale;
                    let cy_px = tbox.center().y * scale + 4.0 * scale;
                    let _ = writeln!(
                        body_out,
                        "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-size=\"{:.2}\" fill=\"#0F172A\">{}</text>",
                        cx_px,
                        cy_px,
                        11.0 * scale,
                        xml_escape_minimal(text_caption)
                    );
                }

                if let Some(refl) = &node.style.reflection {
                    let bottom_px = node.transform.frame.max_y * scale;
                    let gap_px = refl.gap_pt * scale;
                    let refl_ty = 2.0 * bottom_px + gap_px;
                    let _ = writeln!(
                        body_out,
                        "    <path d=\"{}\" transform=\"translate(0,{:.2}) scale(1,-1)\" opacity=\"{:.3}\"{}{}/>",
                        d_str,
                        refl_ty,
                        (refl.opacity * 0.65).clamp(0.02, 0.8),
                        rule_attr,
                        fill_attrs
                    );
                }
                emit_caption_meta_svg(
                    node.ext.caption_meta.as_ref(),
                    node.transform.frame,
                    scale,
                    body_out,
                );
                body_out.push_str("  </g>\n");
            }
            DrawableContent::RasterMedia(media) => {
                self.emit_raster_media_node(
                    node,
                    media,
                    &uid,
                    &xf_attr,
                    &opacity_attr,
                    &filter_attr,
                    &blend_attr,
                    defs_out,
                    body_out,
                );
            }
            DrawableContent::ConnectionLine { start, end, curve } => {
                let routed = solve_connector_route_with_line_ends(
                    *start,
                    *end,
                    *curve,
                    node.style.stroke.as_ref(),
                    node.ext.start_line_end.as_ref(),
                    node.ext.end_line_end.as_ref(),
                    frames,
                );
                let scaled_stroke_path = routed
                    .stroke_path
                    .map_points(|p| PointF32::new(p.x * scale, p.y * scale));
                let stroke_spec = node
                    .style
                    .stroke
                    .clone()
                    .unwrap_or_else(|| DrawableStroke::solid(ColorRgba8::SLATE_600, 1.5));
                let stroke_attrs =
                    emit_stroke_attrs(Some(&stroke_spec), node.ext.dash_phase_pt, scale);

                let _ = writeln!(
                    body_out,
                    "  <g data-drawable-id=\"{}\" data-kind=\"connection-line\"{}{}{}>",
                    node.id.0, opacity_attr, filter_attr, blend_attr
                );
                let _ = writeln!(
                    body_out,
                    "    <path d=\"{}\" fill=\"none\"{}/>",
                    scaled_stroke_path.to_svg_d(2),
                    stroke_attrs
                );

                for (m_path, is_filled) in [&routed.start_marker, &routed.end_marker]
                    .into_iter()
                    .flatten()
                {
                    let sm_path = m_path.map_points(|p| PointF32::new(p.x * scale, p.y * scale));
                    if *is_filled {
                        let _ = writeln!(
                            body_out,
                            "    <path d=\"{}\" fill=\"{}\" fill-opacity=\"{:.3}\" stroke=\"none\"/>",
                            sm_path.to_svg_d(2),
                            stroke_spec.color.to_hex_rgb(),
                            stroke_spec.color.alpha_f32()
                        );
                    } else {
                        let _ = writeln!(
                            body_out,
                            "    <path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                            sm_path.to_svg_d(2),
                            stroke_spec.color.to_hex_rgb(),
                            (stroke_spec.width_pt * scale).max(1.0)
                        );
                    }
                }
                body_out.push_str("  </g>\n");
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_raster_media_node(
        &self,
        node: &DrawableNode,
        media: &RasterMediaSpec,
        uid: &str,
        xf_attr: &str,
        opacity_attr: &str,
        filter_attr: &str,
        blend_attr: &str,
        defs_out: &mut String,
        body_out: &mut String,
    ) {
        let scale = self.scale_px_per_pt;
        let frame = node.transform.frame;
        let x_px = (frame.min_x * scale).round();
        let y_px = (frame.min_y * scale).round();
        let w_px = (frame.width() * scale).round().max(1.0);
        let h_px = (frame.height() * scale).round().max(1.0);

        let clip_attr = if let Some(mask) = &media.mask {
            let cid = format!("clip-{}", uid);
            let c = mask.crop_norm_rect;
            let mask_frame = RectF32::from_xywh(
                frame.min_x + c.min_x * frame.width(),
                frame.min_y + c.min_y * frame.height(),
                (c.width() * frame.width()).max(1.0),
                (c.height() * frame.height()).max(1.0),
            );
            let (mpath, rule) = mask.mask_shape.resolve_local_path(mask_frame);
            let spath = mpath.map_points(|p| PointF32::new(p.x * scale, p.y * scale));
            let rule_str = if rule == FillRule::EvenOdd {
                " clip-rule=\"evenodd\""
            } else {
                ""
            };
            let mask_xf = media
                .mask_transform()
                .map(|mt| {
                    build_svg_transform_attr(
                        &mask_frame,
                        mt.rotation_deg,
                        mt.flip_x,
                        mt.flip_y,
                        scale,
                    )
                })
                .unwrap_or_default();
            let _ = writeln!(
                defs_out,
                "    <clipPath id=\"{}\"><path d=\"{}\"{}{}/></clipPath>",
                cid,
                spath.to_svg_d(2),
                rule_str,
                mask_xf
            );
            format!(" clip-path=\"url(#{})\"", cid)
        } else if let Some(ia_path) = media.instant_alpha_path() {
            let cid = format!("ia-clip-{}", uid);
            let fitted = ia_path.fit_into_rect(frame);
            let spath = fitted.map_points(|p| PointF32::new(p.x * scale, p.y * scale));
            let _ = writeln!(
                defs_out,
                "    <clipPath id=\"{}\"><path d=\"{}\"/></clipPath>",
                cid,
                spath.to_svg_d(2)
            );
            format!(" clip-path=\"url(#{})\"", cid)
        } else {
            String::new()
        };

        let inline_svg_doc: Option<InlineSvgDocument> = media.inline_svg().cloned().or_else(|| {
            let name = media.svg_asset_name()?;
            let raw = (self.media_lookup)(name).or_else(|| {
                let prefixed = format!("Data/{}", name);
                (self.media_lookup)(&prefixed)
            })?;
            parse_svg_subset(raw, self.budget).ok()
        });

        let resolved_uri = if inline_svg_doc.is_none() {
            self.resolve_media_data_uri(media)
        } else {
            None
        };
        let par = match media.scale_fit {
            pgx2_image::ImageScaleFit::StretchToFill => "none",
            pgx2_image::ImageScaleFit::ScaleToFit
            | pgx2_image::ImageScaleFit::OriginalSizeCentered => "xMidYMid meet",
            pgx2_image::ImageScaleFit::ScaleToFillCrop => "xMidYMid slice",
        };

        let _ = writeln!(
            body_out,
            "  <g data-drawable-id=\"{}\" data-kind=\"raster-media\"{}{}{}{}{}>",
            node.id.0, xf_attr, opacity_attr, filter_attr, blend_attr, clip_attr
        );

        if let Some(ref svg_doc) = inline_svg_doc {
            let vec_nodes =
                svg_doc.to_drawable_nodes(node.id, frame, node.page_index, node.z_order);
            for (v_idx, vnode) in vec_nodes.iter().enumerate() {
                if let DrawableContent::VectorShape { path_source, .. } = &vnode.content {
                    let (lp, fr) = path_source.resolve_local_path(frame);
                    let sp = lp.map_points(|p| PointF32::new(p.x * scale, p.y * scale));
                    let v_uid = format!("{}-svg{}", uid, v_idx);
                    let f_attr = self.emit_fill_defs_and_attrs(
                        &v_uid,
                        &vnode.style.fill,
                        None,
                        frame,
                        defs_out,
                    );
                    let s_attr = emit_stroke_attrs(
                        vnode.style.stroke.as_ref(),
                        vnode.ext.dash_phase_pt,
                        scale,
                    );
                    let r_attr = if fr == FillRule::EvenOdd {
                        " fill-rule=\"evenodd\""
                    } else {
                        ""
                    };
                    let op_attr = if vnode.style.opacity < 0.999 {
                        format!(" opacity=\"{:.3}\"", vnode.style.opacity)
                    } else {
                        String::new()
                    };
                    let _ = writeln!(
                        body_out,
                        "    <path d=\"{}\"{}{}{}{}/>",
                        sp.to_svg_d(2),
                        r_attr,
                        f_attr,
                        s_attr,
                        op_attr
                    );
                }
            }
        } else if let Some(uri) = resolved_uri {
            let _ = writeln!(
                body_out,
                "    <image x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" preserveAspectRatio=\"{}\" href=\"{}\"/>",
                x_px, y_px, w_px, h_px, par, uri
            );
        } else {
            let _ = writeln!(
                body_out,
                "    <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#E2E8F0\" stroke=\"#94A3B8\" stroke-width=\"1\"/>",
                x_px, y_px, w_px, h_px
            );
        }

        if let Some(st) = &node.style.stroke {
            let border_path = match &media.mask {
                Some(m) => {
                    let c = m.crop_norm_rect;
                    let mask_frame = RectF32::from_xywh(
                        frame.min_x + c.min_x * frame.width(),
                        frame.min_y + c.min_y * frame.height(),
                        (c.width() * frame.width()).max(1.0),
                        (c.height() * frame.height()).max(1.0),
                    );
                    m.mask_shape.resolve_local_path(mask_frame).0
                }
                None => crate::bezier::BezierPath::rect(frame),
            };
            let sp = border_path.map_points(|p| PointF32::new(p.x * scale, p.y * scale));
            let st_attrs = emit_stroke_attrs(Some(st), node.ext.dash_phase_pt, scale);
            let _ = writeln!(
                body_out,
                "    <path d=\"{}\" fill=\"none\"{}/>",
                sp.to_svg_d(2),
                st_attrs
            );
        }
        emit_caption_meta_svg(node.ext.caption_meta.as_ref(), frame, scale, body_out);
        body_out.push_str("  </g>\n");
    }

    fn resolve_media_data_uri(&self, media: &RasterMediaSpec) -> Option<String> {
        let raw = (self.media_lookup)(&media.asset_name).or_else(|| {
            let prefixed = format!("Data/{}", media.asset_name);
            (self.media_lookup)(&prefixed)
        })?;

        let needs_crop = media.mask.as_ref().is_some_and(|m| {
            let r = m.crop_norm_rect;
            r.min_x > 0.001 || r.min_y > 0.001 || r.max_x < 0.999 || r.max_y < 0.999
        });
        let apply_adj = !media.uses_prebaked_adjustments && !media.adjustments.is_identity();

        if !apply_adj && !needs_crop {
            if let Ok(fast_uri) = raw_bytes_to_svg_data_uri_fast(raw, self.budget) {
                return Some(fast_uri);
            }
        }

        let mut decoded = decode_image(raw, self.budget).ok()?;
        if apply_adj {
            decoded = apply_image_adjustments(&decoded, &media.adjustments);
        }
        if let Some(mask) = &media.mask {
            let cr = mask.crop_norm_rect;
            if cr.min_x > 0.001 || cr.min_y > 0.001 || cr.max_x < 0.999 || cr.max_y < 0.999 {
                let nx0 = cr.min_x.clamp(0.0, 1.0);
                let ny0 = cr.min_y.clamp(0.0, 1.0);
                let nx1 = cr.max_x.clamp(nx0, 1.0);
                let ny1 = cr.max_y.clamp(ny0, 1.0);
                let cx = ((nx0 * (decoded.width as f32)).round() as u32)
                    .min(decoded.width.saturating_sub(1));
                let cy = ((ny0 * (decoded.height as f32)).round() as u32)
                    .min(decoded.height.saturating_sub(1));
                let cw = (((nx1 - nx0) * (decoded.width as f32)).round() as u32)
                    .clamp(1, decoded.width - cx);
                let ch = (((ny1 - ny0) * (decoded.height as f32)).round() as u32)
                    .clamp(1, decoded.height - cy);
                if let Ok(cropped) = crop_rgba_image(&decoded, cx, cy, cw, ch) {
                    decoded = cropped;
                }
            }
        }
        decoded.to_svg_data_uri().ok()
    }

    fn emit_fill_defs_and_attrs(
        &self,
        uid: &str,
        fill: &DrawableFill,
        transform_grad: Option<&TransformGradientGeometry>,
        frame: RectF32,
        defs_out: &mut String,
    ) -> String {
        match fill {
            DrawableFill::None => " fill=\"none\"".to_string(),
            DrawableFill::Solid(c) => {
                if c.a == 0 {
                    " fill=\"none\"".to_string()
                } else if c.a == 255 {
                    format!(" fill=\"{}\"", c.to_hex_rgb())
                } else {
                    format!(
                        " fill=\"{}\" fill-opacity=\"{:.3}\"",
                        c.to_hex_rgb(),
                        c.alpha_f32()
                    )
                }
            }
            DrawableFill::LinearGradient {
                angle_deg,
                stops,
                opacity,
            } => {
                let gid = format!("lg-{}", uid);
                let (x1, y1, x2, y2) = if let Some(tg) = transform_grad.filter(|g| !g.is_radial) {
                    (
                        tg.start_norm.x * 100.0,
                        tg.start_norm.y * 100.0,
                        tg.end_norm.x * 100.0,
                        tg.end_norm.y * 100.0,
                    )
                } else {
                    let rad = angle_deg.to_radians();
                    let (s, c) = rad.sin_cos();
                    (
                        50.0 - 50.0 * c,
                        50.0 - 50.0 * s,
                        50.0 + 50.0 * c,
                        50.0 + 50.0 * s,
                    )
                };
                let _ = writeln!(
                    defs_out,
                    "    <linearGradient id=\"{}\" x1=\"{:.1}%\" y1=\"{:.1}%\" x2=\"{:.1}%\" y2=\"{:.1}%\">",
                    gid, x1, y1, x2, y2
                );
                for st in stops {
                    let _ = writeln!(
                        defs_out,
                        "      <stop offset=\"{:.1}%\" stop-color=\"{}\" stop-opacity=\"{:.3}\"/>",
                        st.fraction * 100.0,
                        st.color.to_hex_rgb(),
                        st.color.alpha_f32() * opacity
                    );
                }
                defs_out.push_str("    </linearGradient>\n");
                format!(" fill=\"url(#{})\"", gid)
            }
            DrawableFill::RadialGradient {
                center_norm,
                focal_norm,
                radius_scale,
                stops,
                opacity,
            } => {
                let gid = format!("rg-{}", uid);
                let _ = writeln!(
                    defs_out,
                    "    <radialGradient id=\"{}\" cx=\"{:.1}%\" cy=\"{:.1}%\" fx=\"{:.1}%\" fy=\"{:.1}%\" r=\"{:.1}%\">",
                    gid,
                    center_norm.x * 100.0,
                    center_norm.y * 100.0,
                    focal_norm.x * 100.0,
                    focal_norm.y * 100.0,
                    radius_scale * 100.0
                );
                for st in stops {
                    let _ = writeln!(
                        defs_out,
                        "      <stop offset=\"{:.1}%\" stop-color=\"{}\" stop-opacity=\"{:.3}\"/>",
                        st.fraction * 100.0,
                        st.color.to_hex_rgb(),
                        st.color.alpha_f32() * opacity
                    );
                }
                defs_out.push_str("    </radialGradient>\n");
                format!(" fill=\"url(#{})\"", gid)
            }
            DrawableFill::ImageFill {
                asset_name,
                technique,
                tint,
                ..
            } => {
                let raw_opt = (self.media_lookup)(asset_name).or_else(|| {
                    let prefixed = format!("Data/{}", asset_name);
                    (self.media_lookup)(&prefixed)
                });
                if let Some(raw) = raw_opt {
                    let uri_opt = raw_bytes_to_svg_data_uri_fast(raw, self.budget)
                        .ok()
                        .or_else(|| {
                            decode_image(raw, self.budget)
                                .ok()
                                .and_then(|im| im.to_svg_data_uri().ok())
                        });
                    if let Some(uri) = uri_opt {
                        let pid = format!("pat-{}", uid);
                        let w_px = (frame.width() * self.scale_px_per_pt).max(1.0);
                        let h_px = (frame.height() * self.scale_px_per_pt).max(1.0);
                        let _ = writeln!(
                            defs_out,
                            "    <pattern id=\"{}\" patternUnits=\"objectBoundingBox\" width=\"1\" height=\"1\">",
                            pid
                        );
                        let _ = writeln!(
                            defs_out,
                            "      <image width=\"{:.2}\" height=\"{:.2}\" preserveAspectRatio=\"{}\" href=\"{}\"/>",
                            w_px,
                            h_px,
                            technique.svg_preserve_aspect_ratio(),
                            uri
                        );
                        defs_out.push_str("    </pattern>\n");
                        return format!(" fill=\"url(#{})\"", pid);
                    }
                }
                let fb = tint.unwrap_or(ColorRgba8::rgb(226, 232, 240));
                format!(" fill=\"{}\"", fb.to_hex_rgb())
            }
        }
    }
}

fn emit_shadow_filter_def(id: &str, sh: &DropShadowSpec, scale: f32, defs_out: &mut String) {
    let (dx_pt, dy_pt) = sh.dx_dy_pt();
    let dx_px = dx_pt * scale;
    let dy_px = dy_pt * scale;
    let blur_px = (0.5 * sh.blur_radius_pt * scale).max(0.5);
    let _ = writeln!(
        defs_out,
        "    <filter id=\"{}\" x=\"-25%\" y=\"-25%\" width=\"160%\" height=\"160%\">",
        id
    );
    let _ = writeln!(
        defs_out,
        "      <feDropShadow dx=\"{:.2}\" dy=\"{:.2}\" stdDeviation=\"{:.2}\" flood-color=\"{}\" flood-opacity=\"{:.3}\"/>",
        dx_px,
        dy_px,
        blur_px,
        sh.color.to_hex_rgb(),
        sh.opacity.clamp(0.0, 1.0)
    );
    defs_out.push_str("    </filter>\n");
}

fn emit_caption_meta_svg(
    meta_opt: Option<&DrawableCaptionMeta>,
    frame: RectF32,
    scale: f32,
    body_out: &mut String,
) {
    let Some(meta) = meta_opt else {
        return;
    };
    let cx_px = frame.center().x * scale;
    let font_px = 10.0 * scale;
    if let Some(ref title) = meta.title {
        if !meta.title_hidden && !title.trim().is_empty() {
            let ty_px = (frame.min_y - 4.0) * scale;
            let _ = writeln!(
                body_out,
                "    <text data-role=\"drawable-title\" x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-size=\"{:.2}\" fill=\"#0F172A\">{}</text>",
                cx_px,
                ty_px,
                font_px,
                xml_escape_minimal(title.trim())
            );
        }
    }
    if let Some(ref caption) = meta.caption {
        if !meta.caption_hidden && !caption.trim().is_empty() {
            let cy_px = (frame.max_y + 12.0) * scale;
            let _ = writeln!(
                body_out,
                "    <text data-role=\"drawable-caption\" x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-size=\"{:.2}\" fill=\"#334155\">{}</text>",
                cx_px,
                cy_px,
                font_px,
                xml_escape_minimal(caption.trim())
            );
        }
    }
}

fn emit_stroke_attrs(
    stroke_opt: Option<&DrawableStroke>,
    dash_phase_pt: f32,
    scale: f32,
) -> String {
    let st = match stroke_opt {
        Some(s) if s.width_pt > 0.0 && s.color.a > 0 => s,
        _ => return " stroke=\"none\"".to_string(),
    };
    let mut out = String::new();
    let _ = write!(
        out,
        " stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\"",
        st.color.to_hex_rgb(),
        (st.width_pt * scale).max(0.5),
        st.cap.svg_attr(),
        st.join.svg_attr()
    );
    if st.color.a < 255 {
        let _ = write!(out, " stroke-opacity=\"{:.3}\"", st.color.alpha_f32());
    }
    if let Some(da) = st.dash.to_svg_dasharray(st.width_pt * scale) {
        let _ = write!(out, " stroke-dasharray=\"{}\"", da);
        if dash_phase_pt.is_finite() && dash_phase_pt.abs() > 1.0e-4 {
            let _ = write!(out, " stroke-dashoffset=\"{:.2}\"", dash_phase_pt * scale);
        }
    }
    out
}

fn build_svg_transform_attr(
    frame: &RectF32,
    rotation_deg: f32,
    flip_x: bool,
    flip_y: bool,
    scale: f32,
) -> String {
    if rotation_deg.abs() <= 1.0e-3 && !flip_x && !flip_y {
        return String::new();
    }
    let cx = frame.center().x * scale;
    let cy = frame.center().y * scale;
    let mut parts = Vec::new();
    if rotation_deg.abs() > 1.0e-3 {
        parts.push(format!("rotate({:.2} {:.2} {:.2})", rotation_deg, cx, cy));
    }
    if flip_x || flip_y {
        let sx = if flip_x { -1.0 } else { 1.0 };
        let sy = if flip_y { -1.0 } else { 1.0 };
        parts.push(format!(
            "translate({:.2} {:.2}) scale({:.0} {:.0}) translate({:.2} {:.2})",
            cx, cy, sx, sy, -cx, -cy
        ));
    }
    format!(" transform=\"{}\"", parts.join(" "))
}

fn xml_escape_minimal(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if (ch as u32) < 0x20 && ch != '\t' && ch != '\n' && ch != '\r' {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

pub fn render_standalone_drawable_svg<'a>(
    scene: &DrawableSceneLayer,
    page_index: u32,
    page_width_pt: f32,
    page_height_pt: f32,
    dpi: u32,
    budget: &'a SecurityBudget,
    media_lookup: &'a (dyn Fn(&str) -> Option<&'a [u8]> + 'a),
) -> String {
    let emitter = DrawableSvgEmitter::new(dpi, budget, media_lookup);
    let w_px = (page_width_pt * emitter.scale_px_per_pt).round().max(1.0) as u32;
    let h_px = (page_height_pt * emitter.scale_px_per_pt).round().max(1.0) as u32;

    let mut defs = String::new();
    let mut body = String::new();
    emitter.emit_page_layer(scene, page_index, &mut defs, &mut body);

    let mut svg = String::with_capacity(defs.len() + body.len() + 256);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">",
        w_px, h_px, w_px, h_px
    );
    if !defs.is_empty() {
        svg.push_str("  <defs>\n");
        svg.push_str(&defs);
        svg.push_str("  </defs>\n");
    }
    svg.push_str(&body);
    svg.push_str("</svg>\n");
    svg
}

pub fn preview_style_summary(style: &DrawableGraphicStyle) -> String {
    let fill_desc = match &style.fill {
        DrawableFill::None => "none".to_string(),
        DrawableFill::Solid(c) => format!("solid({})", c.to_hex_rgb()),
        DrawableFill::LinearGradient {
            angle_deg, stops, ..
        } => format!("linear-grad({:.0}deg,{}stops)", angle_deg, stops.len()),
        DrawableFill::RadialGradient { stops, .. } => format!("radial-grad({}stops)", stops.len()),
        DrawableFill::ImageFill { asset_name, .. } => format!("image-fill({})", asset_name),
    };
    let stroke_desc = match &style.stroke {
        Some(s) => format!("{}:{:.2}pt", s.color.to_hex_rgb(), s.width_pt),
        None => "none".to_string(),
    };
    format!("fill={} stroke={}", fill_desc, stroke_desc)
}
