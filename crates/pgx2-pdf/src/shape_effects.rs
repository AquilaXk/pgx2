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

fn rgb_pdf_array(c: ColorRgba8) -> PdfValue {
    PdfValue::Array(vec![
        PdfValue::Real((c.r as f32) / 255.0),
        PdfValue::Real((c.g as f32) / 255.0),
        PdfValue::Real((c.b as f32) / 255.0),
    ])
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
            ("C0".to_string(), rgb_pdf_array(c0)),
            ("C1".to_string(), rgb_pdf_array(c1)),
            ("N".to_string(), PdfValue::Real(1.0)),
        ]),
        budget,
    )
}

/// Parsed floating-shape path result: `(world_bezier_pt, is_open, first_segment_endpoints)`.
pub(crate) type ParsedFloatingBezier = (BezierPath, bool, Option<(f32, f32, f32, f32)>);

struct BezierScanner<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> BezierScanner<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn skip_sep(&mut self) {
        let bytes = self.src.as_bytes();
        while self.pos < bytes.len()
            && (bytes[self.pos].is_ascii_whitespace() || bytes[self.pos] == b',')
        {
            self.pos += 1;
        }
    }

    fn peek_cmd(&mut self) -> Option<u8> {
        self.skip_sep();
        let b = *self.src.as_bytes().get(self.pos)?;
        b.is_ascii_alphabetic().then_some(b)
    }

    fn next_f32(&mut self) -> Option<f32> {
        self.skip_sep();
        let bytes = self.src.as_bytes();
        let start = self.pos;
        if matches!(bytes.get(self.pos), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut dot = false;
        let mut exp = false;
        while let Some(&c) = bytes.get(self.pos) {
            if c.is_ascii_digit() {
                self.pos += 1;
            } else if c == b'.' && !dot && !exp {
                dot = true;
                self.pos += 1;
            } else if matches!(c, b'e' | b'E') && !exp {
                exp = true;
                self.pos += 1;
                if matches!(bytes.get(self.pos), Some(b'+' | b'-')) {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        self.src[start..self.pos].parse::<f32>().ok()
    }

    fn next_pair(&mut self) -> Option<(f32, f32)> {
        Some((self.next_f32()?, self.next_f32()?))
    }

    fn has_more(&mut self) -> bool {
        self.skip_sep();
        self.pos < self.src.len()
    }
}

/// Parses an SVG/IWA Bezier path (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `Q/q`, `Z/z`) in local shape
/// point coordinates offset by `(fx, fy)`, returning `(BezierPath, is_open, first_segment)`.
pub(crate) fn parse_pages_bezier_to_pdf_path(
    d: &str,
    fx: f32,
    fy: f32,
) -> Option<ParsedFloatingBezier> {
    let mut sc = BezierScanner::new(d);
    if !sc.has_more() {
        return None;
    }

    let mut path = BezierPath::new();
    let mut active_cmd = 0u8;
    let mut pen = (fx, fy);
    let mut sub_start = (fx, fy);
    let mut started = false;
    let mut closed = false;
    let mut segs = 0usize;
    let mut first_seg: Option<(f32, f32, f32, f32)> = None;

    while sc.has_more() {
        if let Some(letter) = sc.peek_cmd() {
            sc.pos += 1;
            if matches!(
                letter,
                b'M' | b'm'
                    | b'L'
                    | b'l'
                    | b'H'
                    | b'h'
                    | b'V'
                    | b'v'
                    | b'C'
                    | b'c'
                    | b'Q'
                    | b'q'
                    | b'Z'
                    | b'z'
            ) {
                active_cmd = letter;
                if matches!(letter, b'Z' | b'z') {
                    path.close();
                    pen = sub_start;
                    closed = true;
                }
            }
            continue;
        }

        let is_rel = active_cmd.is_ascii_lowercase();
        let origin = |rel: bool, cur: (f32, f32)| if rel { cur } else { (fx, fy) };
        match active_cmd {
            b'M' | b'm' => {
                let (x, y) = sc.next_pair()?;
                let (ox, oy) = origin(is_rel && started, pen);
                pen = (ox + x, oy + y);
                sub_start = pen;
                path.move_to(pen.0, pen.1);
                started = true;
                active_cmd = if is_rel { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let (x, y) = sc.next_pair()?;
                let (ox, oy) = origin(is_rel, pen);
                let dst = (ox + x, oy + y);
                first_seg.get_or_insert((pen.0, pen.1, dst.0, dst.1));
                path.line_to(dst.0, dst.1);
                pen = dst;
                segs += 1;
            }
            b'H' | b'h' => {
                let x = sc.next_f32()?;
                let dst_x = if is_rel { pen.0 + x } else { fx + x };
                first_seg.get_or_insert((pen.0, pen.1, dst_x, pen.1));
                path.line_to(dst_x, pen.1);
                pen.0 = dst_x;
                segs += 1;
            }
            b'V' | b'v' => {
                let y = sc.next_f32()?;
                let dst_y = if is_rel { pen.1 + y } else { fy + y };
                first_seg.get_or_insert((pen.0, pen.1, pen.0, dst_y));
                path.line_to(pen.0, dst_y);
                pen.1 = dst_y;
                segs += 1;
            }
            b'Q' | b'q' => {
                let (cx, cy) = sc.next_pair()?;
                let (x, y) = sc.next_pair()?;
                let (ox, oy) = origin(is_rel, pen);
                let ctrl = (ox + cx, oy + cy);
                let dst = (ox + x, oy + y);
                first_seg.get_or_insert((pen.0, pen.1, ctrl.0, ctrl.1));
                path.quad_to(ctrl.0, ctrl.1, dst.0, dst.1);
                pen = dst;
                segs += 1;
            }
            b'C' | b'c' => {
                let (x1, y1) = sc.next_pair()?;
                let (x2, y2) = sc.next_pair()?;
                let (x3, y3) = sc.next_pair()?;
                let (ox, oy) = origin(is_rel, pen);
                let p1 = (ox + x1, oy + y1);
                let p2 = (ox + x2, oy + y2);
                let p3 = (ox + x3, oy + y3);
                first_seg.get_or_insert((pen.0, pen.1, p1.0, p1.1));
                path.cubic_to(p1.0, p1.1, p2.0, p2.1, p3.0, p3.1);
                pen = p3;
                segs += 1;
            }
            _ => {
                sc.pos += 1;
            }
        }
    }

    if segs == 0 {
        return None;
    }
    let geom_closed =
        segs >= 2 && (pen.0 - sub_start.0).abs() <= 0.5 && (pen.1 - sub_start.1).abs() <= 0.5;
    let is_open = !closed && !geom_closed;
    if !closed && geom_closed {
        path.close();
    }
    Some((path, is_open, first_seg))
}

fn apply_opacity_if_translucent(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    alpha: u8,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    if alpha < 254 {
        if let Some(gs) = res.ensure_opacity_gs(doc, alpha, budget)? {
            cs.set_ext_gstate(&gs);
        }
    }
    Ok(())
}

fn append_shape_geometry(
    cs: &mut PdfContentStream,
    custom_path: Option<&BezierPath>,
    offset: (f32, f32),
    rect: (f32, f32, f32, f32),
    rx: f32,
) {
    match custom_path {
        Some(bp) => cs.append_bezier_path(bp, offset.0, offset.1),
        None => cs.rounded_rect_topdown(rect.0 + offset.0, rect.1 + offset.1, rect.2, rect.3, rx),
    }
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
        None if is_horiz_rule || is_vert_rule => {
            let (x0, y0, x1, y1) = if is_horiz_rule {
                let cy = fy + raw_fh * 0.5;
                (fx, cy, fx + raw_fw, cy)
            } else {
                let cx = fx + raw_fw * 0.5;
                (cx, fy, cx, fy + raw_fh)
            };
            let mut lp = BezierPath::new();
            lp.move_to(x0, y0);
            lp.line_to(x1, y1);
            (Some(lp), true, Some((x0, y0, x1, y1)))
        }
        None => (None, false, None),
    };

    if has_shadow && !is_open_path {
        if let Some(gs) = res.ensure_opacity_gs(doc, 42, budget)? {
            cs.save_state();
            cs.set_ext_gstate(&gs);
            cs.set_fill_color(ColorRgba8::SLATE_900);
            append_shape_geometry(cs, custom_path.as_ref(), (1.5, 2.5), (fx, fy, fw, fh), rx);
            cs.fill(FillRule::NonZero);
            cs.restore_state();
        }
    }

    if !is_open_path {
        if let Some(fc) = fill_color {
            if fc.a > 0 {
                cs.save_state();
                apply_opacity_if_translucent(doc, cs, res, fc.a, budget)?;
                cs.set_fill_color(fc);
                append_shape_geometry(cs, custom_path.as_ref(), (0.0, 0.0), (fx, fy, fw, fh), rx);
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
                    let (dx, dy) = (x0 - x1, y0 - y1);
                    let len = dx.hypot(dy);
                    if len > head_len * 0.75 {
                        let trim = head_len * 0.60;
                        if let Some(PathVerb::MoveTo(pt)) = bp.verbs.first_mut() {
                            if (pt.x - x0).abs() <= 0.5 && (pt.y - y0).abs() <= 0.5 {
                                *pt = PointF32::new(
                                    pt.x - (dx / len) * trim,
                                    pt.y - (dy / len) * trim,
                                );
                            }
                        }
                    }
                }
            }

            cs.save_state();
            apply_opacity_if_translucent(doc, cs, res, sc.a, budget)?;
            cs.set_stroke_color(sc);
            cs.set_line_width(sw);
            append_shape_geometry(cs, stroke_bp.as_ref(), (0.0, 0.0), (fx, fy, fw, fh), rx);
            cs.stroke();

            if tail_arrow {
                if let Some((x0, y0, x1, y1)) = tail_seg {
                    let (dx, dy) = (x0 - x1, y0 - y1);
                    let len = dx.hypot(dy);
                    if len > 1.0e-3 {
                        let (ux, uy) = (dx / len, dy / len);
                        let (px, py) = (-uy, ux);
                        let head_half_w = head_len * 0.44;
                        let (base_x, base_y) = (x0 - ux * head_len, y0 - uy * head_len);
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

    let single = [(0.0f32, base_alpha)];
    let multi = [
        (blur * 0.45, base_alpha * 0.22),
        (blur * 0.22, base_alpha * 0.36),
        (0.0, base_alpha * 0.55),
    ];
    let layers: &[(f32, f32)] = if blur <= 0.6 { &single } else { &multi };

    for &(spread, layer_a) in layers {
        let a_u8 = (layer_a * 255.0).round().clamp(1.0, 255.0) as u8;
        cs.save_state();
        if let Some(gs) = res.ensure_opacity_gs(doc, a_u8, budget)? {
            cs.set_ext_gstate(&gs);
        }
        cs.set_fill_color(shadow.color);
        if spread > 0.1 {
            for (ox, oy) in [
                (dx - spread, dy),
                (dx + spread, dy),
                (dx, dy - spread),
                (dx, dy + spread),
            ] {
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
        ImageFillTechnique::ScaleToFit
        | ImageFillTechnique::ScaleToFill
        | ImageFillTechnique::OriginalSize => {
            let s = match technique {
                ImageFillTechnique::ScaleToFit => (bw / iw).min(bh / ih),
                ImageFillTechnique::ScaleToFill => (bw / iw).max(bh / ih),
                _ => eff_scale,
            };
            let (dw, dh) = (iw * s, ih * s);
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
                    cs.draw_image_xobject(
                        im_name,
                        bounds.min_x + (c as f32) * tw,
                        bounds.min_y + (r as f32) * th,
                        tw,
                        th,
                    );
                }
            }
        }
    }

    if let Some(tc) = tint {
        if tc.a > 0 {
            cs.save_state();
            apply_opacity_if_translucent(doc, cs, res, tc.a, budget)?;
            cs.set_fill_color(tc);
            cs.rect_topdown(bounds.min_x, bounds.min_y, bw, bh);
            cs.fill(FillRule::NonZero);
            cs.restore_state();
        }
    }

    Ok(())
}
