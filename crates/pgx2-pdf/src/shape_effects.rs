#![forbid(unsafe_code)]

//! PDF 1.7 Type 3 multi-stop gradient stitching functions, SVG/IWA `FloatingShapeBox`
//! Bezier/arrow/1D-line geometry, soft drop shadows, fading reflections, and `ImageFill` layout.

use crate::content_stream::PdfContentStream;
use crate::objects::{PdfDocumentBuilder, PdfError, PdfObjId, PdfValue};
use crate::writer::PageResourceCollector;
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    BezierPath, ColorRgba8, DropShadowSpec, FillRule, GradientStop, ImageFillTechnique, PathVerb,
    PointF32, RectF32, ReflectionSpec,
};
use pgx2_image::RasterImage;

/// Builds a PDF shading color function: Type 2 for <=2 stops, or Type 3 Stitching Function
/// combining `N - 1` Type 2 linear segments over `/Bounds` for multi-stop gradients (`N > 2`).
pub(crate) fn build_gradient_function(
    doc: &mut PdfDocumentBuilder,
    stops: &[GradientStop],
    fallback_c0: ColorRgba8,
    fallback_c1: ColorRgba8,
    budget: &SecurityBudget,
) -> Result<PdfObjId, PdfError> {
    if stops.len() <= 2 {
        let c0 = stops.first().map(|s| s.color).unwrap_or(fallback_c0);
        let c1 = stops.last().map(|s| s.color).unwrap_or(fallback_c1);
        return build_type2_function(doc, c0, c1, budget);
    }

    let mut ordered: Vec<(f32, ColorRgba8)> = stops
        .iter()
        .map(|s| (s.fraction.clamp(0.0, 1.0), s.color))
        .collect();
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0));

    if ordered[0].0 > 1.0e-4 {
        ordered.insert(0, (0.0, ordered[0].1));
    } else {
        ordered[0].0 = 0.0;
    }
    if let Some(&(last_f, last_c)) = ordered.last() {
        if last_f < 1.0 - 1.0e-4 {
            ordered.push((1.0, last_c));
        } else if let Some(last) = ordered.last_mut() {
            last.0 = 1.0;
        }
    }

    let mut segments: Vec<(f32, f32, ColorRgba8, ColorRgba8)> = Vec::new();
    for pair in ordered.windows(2) {
        let (f0, c0) = pair[0];
        let (f1, c1) = pair[1];
        if (f1 - f0).abs() > 1.0e-5 {
            segments.push((f0, f1, c0, c1));
        }
    }

    if segments.is_empty() {
        return build_type2_function(doc, ordered[0].1, ordered[ordered.len() - 1].1, budget);
    }
    if segments.len() == 1 {
        let seg = segments[0];
        return build_type2_function(doc, seg.2, seg.3, budget);
    }

    let mut fn_refs = Vec::with_capacity(segments.len());
    let mut bounds = Vec::with_capacity(segments.len() - 1);
    let mut encode = Vec::with_capacity(segments.len() * 2);

    for (idx, &(_, f1, c0, c1)) in segments.iter().enumerate() {
        let seg_fn = build_type2_function(doc, c0, c1, budget)?;
        fn_refs.push(PdfValue::Ref(seg_fn));
        encode.push(PdfValue::Real(0.0));
        encode.push(PdfValue::Real(1.0));
        if idx + 1 < segments.len() {
            bounds.push(PdfValue::Real(f1));
        }
    }

    doc.add_value(
        PdfValue::Dict(vec![
            ("FunctionType".to_string(), PdfValue::Int(3)),
            (
                "Domain".to_string(),
                PdfValue::Array(vec![PdfValue::Real(0.0), PdfValue::Real(1.0)]),
            ),
            ("Functions".to_string(), PdfValue::Array(fn_refs)),
            ("Bounds".to_string(), PdfValue::Array(bounds)),
            ("Encode".to_string(), PdfValue::Array(encode)),
        ]),
        budget,
    )
}

/// Builds a PDF Type 2 exponential interpolation function between `c0` and `c1`.
fn build_type2_function(
    doc: &mut PdfDocumentBuilder,
    c0: ColorRgba8,
    c1: ColorRgba8,
    budget: &SecurityBudget,
) -> Result<PdfObjId, PdfError> {
    doc.add_value(
        PdfValue::Dict(vec![
            ("FunctionType".to_string(), PdfValue::Int(2)),
            (
                "Domain".to_string(),
                PdfValue::Array(vec![PdfValue::Real(0.0), PdfValue::Real(1.0)]),
            ),
            (
                "C0".to_string(),
                PdfValue::Array(vec![
                    PdfValue::Real((c0.r as f32) / 255.0),
                    PdfValue::Real((c0.g as f32) / 255.0),
                    PdfValue::Real((c0.b as f32) / 255.0),
                ]),
            ),
            (
                "C1".to_string(),
                PdfValue::Array(vec![
                    PdfValue::Real((c1.r as f32) / 255.0),
                    PdfValue::Real((c1.g as f32) / 255.0),
                    PdfValue::Real((c1.b as f32) / 255.0),
                ]),
            ),
            ("N".to_string(), PdfValue::Real(1.0)),
        ]),
        budget,
    )
}

/// Parsed floating-shape path result: `(world_bezier_pt, is_open, first_segment_endpoints)`.
pub(crate) type ParsedFloatingBezier = (BezierPath, bool, Option<(f32, f32, f32, f32)>);

/// Tokenizes an SVG/IWA Bezier path string into command letters and numeric strings.
fn tokenize_pages_bezier(d: &str) -> Vec<&str> {
    let bytes = d.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            out.push(&d[i..i + 1]);
            i += 1;
            continue;
        }
        let start = i;
        if b == b'+' || b == b'-' {
            i += 1;
        }
        let mut seen_dot = false;
        let mut seen_exp = false;
        while i < bytes.len() {
            let c = bytes[i];
            if c.is_ascii_digit() {
                i += 1;
            } else if c == b'.' && !seen_dot && !seen_exp {
                seen_dot = true;
                i += 1;
            } else if (c == b'e' || c == b'E') && !seen_exp {
                seen_exp = true;
                i += 1;
                if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if i > start {
            out.push(&d[start..i]);
        } else {
            i += 1;
        }
    }
    out
}

/// Parses an SVG/IWA Bezier path (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `Q/q`, `Z/z`) in local shape
/// point coordinates offset by `(fx, fy)`, returning `(BezierPath, is_open, first_segment)`.
pub(crate) fn parse_pages_bezier_to_pdf_path(
    d: &str,
    fx: f32,
    fy: f32,
) -> Option<ParsedFloatingBezier> {
    let tokens = tokenize_pages_bezier(d);
    if tokens.is_empty() {
        return None;
    }
    let mut path = BezierPath::new();
    let mut i = 0usize;
    let mut cmd = "";
    let mut cur_x = fx;
    let mut cur_y = fy;
    let mut sub_start_x = fx;
    let mut sub_start_y = fy;
    let mut has_started = false;
    let mut has_close = false;
    let mut segment_count = 0usize;
    let mut first_seg: Option<(f32, f32, f32, f32)> = None;

    while i < tokens.len() {
        let tok = tokens[i];
        if matches!(
            tok,
            "M" | "m" | "L" | "l" | "H" | "h" | "V" | "v" | "C" | "c" | "Q" | "q" | "Z" | "z"
        ) {
            cmd = tok;
            i += 1;
            if cmd == "Z" || cmd == "z" {
                path.close();
                cur_x = sub_start_x;
                cur_y = sub_start_y;
                has_close = true;
            }
            continue;
        }
        match cmd {
            "M" | "m" => {
                let x = tokens.get(i)?.parse::<f32>().ok()?;
                let y = tokens.get(i + 1)?.parse::<f32>().ok()?;
                i += 2;
                let (px, py) = if cmd == "m" && has_started {
                    (cur_x + x, cur_y + y)
                } else {
                    (fx + x, fy + y)
                };
                path.move_to(px, py);
                cur_x = px;
                cur_y = py;
                sub_start_x = px;
                sub_start_y = py;
                has_started = true;
                cmd = if cmd == "m" { "l" } else { "L" };
            }
            "L" | "l" => {
                let x = tokens.get(i)?.parse::<f32>().ok()?;
                let y = tokens.get(i + 1)?.parse::<f32>().ok()?;
                i += 2;
                let (px, py) = if cmd == "l" {
                    (cur_x + x, cur_y + y)
                } else {
                    (fx + x, fy + y)
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, px, py));
                }
                path.line_to(px, py);
                cur_x = px;
                cur_y = py;
                segment_count += 1;
            }
            "H" | "h" => {
                let x = tokens.get(i)?.parse::<f32>().ok()?;
                i += 1;
                let px = if cmd == "h" { cur_x + x } else { fx + x };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, px, cur_y));
                }
                path.line_to(px, cur_y);
                cur_x = px;
                segment_count += 1;
            }
            "V" | "v" => {
                let y = tokens.get(i)?.parse::<f32>().ok()?;
                i += 1;
                let py = if cmd == "v" { cur_y + y } else { fy + y };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, cur_x, py));
                }
                path.line_to(cur_x, py);
                cur_y = py;
                segment_count += 1;
            }
            "Q" | "q" => {
                let cx = tokens.get(i)?.parse::<f32>().ok()?;
                let cy = tokens.get(i + 1)?.parse::<f32>().ok()?;
                let x = tokens.get(i + 2)?.parse::<f32>().ok()?;
                let y = tokens.get(i + 3)?.parse::<f32>().ok()?;
                i += 4;
                let (pcx, pcy, px, py) = if cmd == "q" {
                    (cur_x + cx, cur_y + cy, cur_x + x, cur_y + y)
                } else {
                    (fx + cx, fy + cy, fx + x, fy + y)
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, pcx, pcy));
                }
                path.quad_to(pcx, pcy, px, py);
                cur_x = px;
                cur_y = py;
                segment_count += 1;
            }
            "C" | "c" => {
                let x1 = tokens.get(i)?.parse::<f32>().ok()?;
                let y1 = tokens.get(i + 1)?.parse::<f32>().ok()?;
                let x2 = tokens.get(i + 2)?.parse::<f32>().ok()?;
                let y2 = tokens.get(i + 3)?.parse::<f32>().ok()?;
                let x3 = tokens.get(i + 4)?.parse::<f32>().ok()?;
                let y3 = tokens.get(i + 5)?.parse::<f32>().ok()?;
                i += 6;
                let (px1, py1, px2, py2, px3, py3) = if cmd == "c" {
                    (
                        cur_x + x1,
                        cur_y + y1,
                        cur_x + x2,
                        cur_y + y2,
                        cur_x + x3,
                        cur_y + y3,
                    )
                } else {
                    (fx + x1, fy + y1, fx + x2, fy + y2, fx + x3, fy + y3)
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, px1, py1));
                }
                path.cubic_to(px1, py1, px2, py2, px3, py3);
                cur_x = px3;
                cur_y = py3;
                segment_count += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    if segment_count == 0 {
        return None;
    }
    let geom_closed = segment_count >= 2
        && (cur_x - sub_start_x).abs() <= 0.5
        && (cur_y - sub_start_y).abs() <= 0.5;
    let is_open = !has_close && !geom_closed;
    if !has_close && geom_closed {
        path.close();
    }
    Some((path, is_open, first_seg))
}

/// Emits a `FloatingShapeBox`'s vector geometry (custom `bezier_path`, centered 1D line, or rounded
/// rect), optional drop shadow, fill, stroke, and filled `tail_arrow` matching `pgx2-raster`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_floating_shape_geometry(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fx: f32,
    fy: f32,
    raw_fw: f32,
    raw_fh: f32,
    rx: f32,
    fill_color: Option<ColorRgba8>,
    stroke_color: Option<ColorRgba8>,
    stroke_width_pt: f32,
    has_shadow: bool,
    bezier_path: Option<&str>,
    tail_arrow: bool,
    has_text_lines: bool,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let fw = raw_fw.max(4.0);
    let fh = raw_fh.max(4.0);
    let parsed_custom = bezier_path.and_then(|bp| parse_pages_bezier_to_pdf_path(bp, fx, fy));
    let is_horiz_rule = parsed_custom.is_none() && !has_text_lines && raw_fh <= 1.5 && raw_fw > 4.0;
    let is_vert_rule = parsed_custom.is_none() && !has_text_lines && raw_fw <= 1.5 && raw_fh > 4.0;

    let (custom_path, is_open_path, tail_seg) = match parsed_custom {
        Some((p, open, seg)) => (Some(p), open, seg),
        None if is_horiz_rule => {
            let cy = fy + raw_fh * 0.5;
            let mut lp = BezierPath::new();
            lp.move_to(fx, cy);
            lp.line_to(fx + raw_fw, cy);
            (Some(lp), true, Some((fx, cy, fx + raw_fw, cy)))
        }
        None if is_vert_rule => {
            let cx = fx + raw_fw * 0.5;
            let mut lp = BezierPath::new();
            lp.move_to(cx, fy);
            lp.line_to(cx, fy + raw_fh);
            (Some(lp), true, Some((cx, fy, cx, fy + raw_fh)))
        }
        None => (None, false, None),
    };

    if has_shadow && !is_open_path {
        if let Some(gs) = res.ensure_opacity_gs(doc, 42, budget)? {
            cs.save_state();
            cs.set_ext_gstate(&gs);
            cs.set_fill_color(ColorRgba8::SLATE_900);
            match &custom_path {
                Some(bp) => cs.append_bezier_path(bp, 1.5, 2.5),
                None => cs.rounded_rect_topdown(fx + 1.5, fy + 2.5, fw, fh, rx),
            }
            cs.fill(FillRule::NonZero);
            cs.restore_state();
        }
    }

    if !is_open_path {
        if let Some(fc) = fill_color {
            if fc.a > 0 {
                cs.save_state();
                if fc.a < 254 {
                    if let Some(gs) = res.ensure_opacity_gs(doc, fc.a, budget)? {
                        cs.set_ext_gstate(&gs);
                    }
                }
                cs.set_fill_color(fc);
                match &custom_path {
                    Some(bp) => cs.append_bezier_path(bp, 0.0, 0.0),
                    None => cs.rounded_rect_topdown(fx, fy, fw, fh, rx),
                }
                cs.fill(FillRule::NonZero);
                cs.restore_state();
            }
        }
    }

    if let Some(sc) = stroke_color {
        let sw = stroke_width_pt.max(0.75);
        if sc.a > 0 {
            let head_len = 9.0f32.max(sw * 4.2);
            let mut stroke_bp = custom_path.clone();
            if tail_arrow && is_open_path {
                if let (Some(bp), Some((x0, y0, x1, y1))) = (&mut stroke_bp, tail_seg) {
                    let dx = x0 - x1;
                    let dy = y0 - y1;
                    let len = dx.hypot(dy);
                    if len > head_len * 0.75 {
                        let ux = dx / len;
                        let uy = dy / len;
                        let trim = head_len * 0.60;
                        if let Some(PathVerb::MoveTo(pt)) = bp.verbs.first_mut() {
                            if (pt.x - x0).abs() <= 0.5 && (pt.y - y0).abs() <= 0.5 {
                                *pt = PointF32::new(pt.x - ux * trim, pt.y - uy * trim);
                            }
                        }
                    }
                }
            }

            cs.save_state();
            if sc.a < 254 {
                if let Some(gs) = res.ensure_opacity_gs(doc, sc.a, budget)? {
                    cs.set_ext_gstate(&gs);
                }
            }
            cs.set_stroke_color(sc);
            cs.set_line_width(sw);
            match &stroke_bp {
                Some(bp) => cs.append_bezier_path(bp, 0.0, 0.0),
                None => cs.rounded_rect_topdown(fx, fy, fw, fh, rx),
            }
            cs.stroke();

            if tail_arrow {
                if let Some((x0, y0, x1, y1)) = tail_seg {
                    let dx = x0 - x1;
                    let dy = y0 - y1;
                    let len = dx.hypot(dy);
                    if len > 1.0e-3 {
                        let ux = dx / len;
                        let uy = dy / len;
                        let px = -uy;
                        let py = ux;
                        let head_half_w = head_len * 0.44;
                        let base_x = x0 - ux * head_len;
                        let base_y = y0 - uy * head_len;
                        cs.set_fill_color(sc);
                        cs.move_to(x0, y0);
                        cs.line_to(base_x + px * head_half_w, base_y + py * head_half_w);
                        cs.line_to(base_x - px * head_half_w, base_y - py * head_half_w);
                        cs.close_path();
                        cs.fill(FillRule::NonZero);
                    }
                }
            }
            cs.restore_state();
        }
    }

    Ok(())
}

/// Emits a soft translucent vector drop shadow for `world_path` using concentric ExtGState alpha layers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_soft_drop_shadow(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    world_path: &BezierPath,
    fill_rule: FillRule,
    shadow: &DropShadowSpec,
    eff_opacity: f32,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let base_alpha =
        ((shadow.color.a as f32 / 255.0) * shadow.opacity * eff_opacity).clamp(0.0, 1.0);
    if base_alpha <= 1.0e-3 {
        return Ok(());
    }
    let (dx, dy) = shadow.dx_dy_pt();
    let blur = shadow.blur_radius_pt.max(0.0);

    if blur <= 0.6 {
        let a_u8 = (base_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
        cs.save_state();
        if let Some(gs) = res.ensure_opacity_gs(doc, a_u8, budget)? {
            cs.set_ext_gstate(&gs);
        }
        cs.set_fill_color(shadow.color);
        cs.append_bezier_path(world_path, dx, dy);
        cs.fill(fill_rule);
        cs.restore_state();
        return Ok(());
    }

    let layers: [(f32, f32); 3] = [
        (blur * 0.45, base_alpha * 0.22),
        (blur * 0.22, base_alpha * 0.36),
        (0.0, base_alpha * 0.55),
    ];
    for (spread, layer_a) in layers {
        let a_u8 = (layer_a * 255.0).round().clamp(1.0, 255.0) as u8;
        cs.save_state();
        if let Some(gs) = res.ensure_opacity_gs(doc, a_u8, budget)? {
            cs.set_ext_gstate(&gs);
        }
        cs.set_fill_color(shadow.color);
        if spread > 0.1 {
            let offsets = [
                (dx - spread, dy),
                (dx + spread, dy),
                (dx, dy - spread),
                (dx, dy + spread),
            ];
            for (ox, oy) in offsets {
                cs.append_bezier_path(world_path, ox, oy);
            }
        } else {
            cs.append_bezier_path(world_path, dx, dy);
        }
        cs.fill(fill_rule);
        cs.restore_state();
    }
    Ok(())
}

/// Emits a vertically flipped, alpha-fading reflection below `bounds` using ExtGState clip bands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_reflection_bands<F>(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    bounds: RectF32,
    refl: &ReflectionSpec,
    eff_opacity: f32,
    mut draw_subject: F,
    budget: &SecurityBudget,
) -> Result<(), PdfError>
where
    F: FnMut(
        &mut PdfDocumentBuilder,
        &mut PdfContentStream,
        &mut PageResourceCollector,
    ) -> Result<(), PdfError>,
{
    let base_op = (refl.opacity * eff_opacity).clamp(0.0, 1.0);
    if base_op <= 1.0e-3 || bounds.width() <= 0.5 || bounds.height() <= 0.5 {
        return Ok(());
    }
    let gap = refl.gap_pt.max(0.0);
    let fade_h = (bounds.height() * refl.fade_height_ratio.clamp(0.05, 1.0)).max(1.0);
    let y_axis_top = bounds.max_y + gap * 0.5;
    let flip_ty_pdf = 2.0 * (cs.page_height_pt - y_axis_top);
    let band_weights: [f32; 3] = [0.75, 0.40, 0.15];
    let band_h = fade_h / (band_weights.len() as f32);

    for (bi, &weight) in band_weights.iter().enumerate() {
        let a_u8 = ((base_op * weight) * 255.0).round().clamp(1.0, 255.0) as u8;
        let band_y = bounds.max_y + gap + (bi as f32) * band_h;
        cs.save_state();
        cs.rect_topdown(
            bounds.min_x - 2.0,
            band_y,
            bounds.width() + 4.0,
            band_h + 0.25,
        );
        cs.clip(FillRule::NonZero);
        if let Some(gs) = res.ensure_opacity_gs(doc, a_u8, budget)? {
            cs.set_ext_gstate(&gs);
        }
        cs.concat_matrix(1.0, 0.0, 0.0, -1.0, 0.0, flip_ty_pdf);
        draw_subject(doc, cs, res)?;
        cs.restore_state();
    }
    Ok(())
}

/// Emits an `ImageFill` XObject inside the already-clipped `bounds`, honoring `ImageFillTechnique`,
/// scale, and optional color `tint` overlay.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_image_fill_with_technique(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    im_name: &str,
    img: &RasterImage,
    bounds: RectF32,
    technique: ImageFillTechnique,
    scale: f32,
    tint: Option<ColorRgba8>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let bw = bounds.width().max(1.0);
    let bh = bounds.height().max(1.0);
    let iw = (img.width.max(1)) as f32;
    let ih = (img.height.max(1)) as f32;
    let eff_scale = scale.clamp(0.05, 16.0);

    match technique {
        ImageFillTechnique::Stretch => {
            cs.draw_image_xobject(im_name, bounds.min_x, bounds.min_y, bw, bh);
        }
        ImageFillTechnique::ScaleToFit => {
            let s = (bw / iw).min(bh / ih);
            let dw = iw * s;
            let dh = ih * s;
            let dx = bounds.min_x + 0.5 * (bw - dw);
            let dy = bounds.min_y + 0.5 * (bh - dh);
            cs.draw_image_xobject(im_name, dx, dy, dw, dh);
        }
        ImageFillTechnique::ScaleToFill => {
            let s = (bw / iw).max(bh / ih);
            let dw = iw * s;
            let dh = ih * s;
            let dx = bounds.min_x + 0.5 * (bw - dw);
            let dy = bounds.min_y + 0.5 * (bh - dh);
            cs.draw_image_xobject(im_name, dx, dy, dw, dh);
        }
        ImageFillTechnique::OriginalSize => {
            let dw = iw * eff_scale;
            let dh = ih * eff_scale;
            let dx = bounds.min_x + 0.5 * (bw - dw);
            let dy = bounds.min_y + 0.5 * (bh - dh);
            cs.draw_image_xobject(im_name, dx, dy, dw, dh);
        }
        ImageFillTechnique::Tile => {
            let tw = (iw * eff_scale).max(4.0);
            let th = (ih * eff_scale).max(4.0);
            let cols = ((bw / tw).ceil() as usize).clamp(1, 64);
            let rows = ((bh / th).ceil() as usize).clamp(1, 64);
            for r in 0..rows {
                for c in 0..cols {
                    let dx = bounds.min_x + (c as f32) * tw;
                    let dy = bounds.min_y + (r as f32) * th;
                    cs.draw_image_xobject(im_name, dx, dy, tw, th);
                }
            }
        }
    }

    if let Some(tc) = tint {
        if tc.a > 0 {
            cs.save_state();
            if tc.a < 254 {
                if let Some(gs) = res.ensure_opacity_gs(doc, tc.a, budget)? {
                    cs.set_ext_gstate(&gs);
                }
            }
            cs.set_fill_color(tc);
            cs.rect_topdown(bounds.min_x, bounds.min_y, bw, bh);
            cs.fill(FillRule::NonZero);
            cs.restore_state();
        }
    }

    Ok(())
}
