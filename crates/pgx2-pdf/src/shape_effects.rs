#![forbid(unsafe_code)]

//! PDF 1.7 Type 2/3 multi-stop gradient stitching functions (with inflection & alpha `/SMask`),
//! `FloatingShapeBox` unified onto `DrawableGraphicStyle`, smooth `/SMask` luminosity shadows
//! and fading reflections, and `ImageFill` layout.

use crate::content_stream::PdfContentStream;
use crate::objects::{PdfDocumentBuilder, PdfError, PdfObjId, PdfValue};
use crate::writer::PageResourceCollector;
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    ArrowheadKind, BezierPath, ColorRgba8, DrawableFill, DrawableGraphicStyle, DrawableStroke,
    DropShadowSpec, FillRule, GradientStop, ImageFillTechnique, PathVerb, PointF32, RectF32,
    ReflectionSpec, ShadowDetails, ShadowKind,
};
use pgx2_image::RasterImage;

/// Computes the PDF Type 2 exponential interpolation `/N` exponent from a gradient stop `inflection`
/// (`0.5` maps to `1.0`, otherwise `ln(0.5) / ln(inflection)` clamped to `[0.05, 20.0]`).
#[inline]
pub(crate) fn gradient_inflection_exponent(inflection: f32) -> f32 {
    let inf = if inflection.is_finite() {
        inflection.clamp(0.05, 0.95)
    } else {
        0.5
    };
    if (inf - 0.5).abs() <= 1.0e-4 {
        1.0
    } else {
        (0.5f32.ln() / inf.ln()).clamp(0.05, 20.0)
    }
}

/// Returns `true` when gradient stops have varying alpha channels requiring a luminosity `/SMask`.
pub(crate) fn stops_have_varying_alpha(stops: &[GradientStop]) -> bool {
    if stops.len() < 2 {
        return false;
    }
    let first_a = stops[0].color.a;
    stops.iter().any(|s| s.color.a != first_a)
}

/// Returns the uniform stop alpha (`0.0..=1.0`) when all stops share the same alpha channel.
pub(crate) fn uniform_stops_alpha(stops: &[GradientStop]) -> f32 {
    stops
        .first()
        .map(|s| (s.color.a as f32) / 255.0)
        .unwrap_or(1.0)
}

/// Builds a PDF shading color function: Type 2 for <=2 stops, or Type 3 Stitching Function
/// combining `N - 1` Type 2 exponential segments (honoring `inflection`) over `/Bounds`.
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
        let n_exp = stops
            .first()
            .map(|s| gradient_inflection_exponent(s.inflection))
            .unwrap_or(1.0);
        return build_type2_function(doc, c0, c1, n_exp, budget);
    }

    let ordered = normalize_gradient_stops(stops);
    let mut segments: Vec<(f32, f32, ColorRgba8, ColorRgba8, f32)> = Vec::new();
    for pair in ordered.windows(2) {
        let (f0, c0, inf0) = pair[0];
        let (f1, c1, _) = pair[1];
        if (f1 - f0).abs() > 1.0e-5 {
            segments.push((f0, f1, c0, c1, gradient_inflection_exponent(inf0)));
        }
    }

    if segments.is_empty() {
        let n_exp = gradient_inflection_exponent(ordered[0].2);
        return build_type2_function(
            doc,
            ordered[0].1,
            ordered[ordered.len() - 1].1,
            n_exp,
            budget,
        );
    }
    if segments.len() == 1 {
        let seg = segments[0];
        return build_type2_function(doc, seg.2, seg.3, seg.4, budget);
    }

    let mut fn_refs = Vec::with_capacity(segments.len());
    let mut bounds = Vec::with_capacity(segments.len() - 1);
    let mut encode = Vec::with_capacity(segments.len() * 2);

    for (idx, &(_, f1, c0, c1, n_exp)) in segments.iter().enumerate() {
        let seg_fn = build_type2_function(doc, c0, c1, n_exp, budget)?;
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

/// Builds a 1-component (`DeviceGray`) PDF Type 2 or Type 3 alpha interpolation function
/// encoding per-stop opacity multiplied by `opacity` and honoring each stop's `inflection`.
pub(crate) fn build_alpha_gradient_function(
    doc: &mut PdfDocumentBuilder,
    stops: &[GradientStop],
    opacity: f32,
    budget: &SecurityBudget,
) -> Result<PdfObjId, PdfError> {
    let op = opacity.clamp(0.0, 1.0);
    if stops.len() <= 2 {
        let a0 = stops
            .first()
            .map(|s| ((s.color.a as f32) / 255.0) * op)
            .unwrap_or(op);
        let a1 = stops
            .last()
            .map(|s| ((s.color.a as f32) / 255.0) * op)
            .unwrap_or(op);
        let n_exp = stops
            .first()
            .map(|s| gradient_inflection_exponent(s.inflection))
            .unwrap_or(1.0);
        return build_type2_scalar_function(doc, a0, a1, n_exp, budget);
    }

    let ordered = normalize_gradient_stops(stops);
    let mut segments: Vec<(f32, f32, f32, f32, f32)> = Vec::new();
    for pair in ordered.windows(2) {
        let (f0, c0, inf0) = pair[0];
        let (f1, c1, _) = pair[1];
        if (f1 - f0).abs() > 1.0e-5 {
            segments.push((
                f0,
                f1,
                ((c0.a as f32) / 255.0) * op,
                ((c1.a as f32) / 255.0) * op,
                gradient_inflection_exponent(inf0),
            ));
        }
    }

    if segments.is_empty() {
        let a0 = ((ordered[0].1.a as f32) / 255.0) * op;
        let a1 = ((ordered[ordered.len() - 1].1.a as f32) / 255.0) * op;
        return build_type2_scalar_function(
            doc,
            a0,
            a1,
            gradient_inflection_exponent(ordered[0].2),
            budget,
        );
    }
    if segments.len() == 1 {
        let seg = segments[0];
        return build_type2_scalar_function(doc, seg.2, seg.3, seg.4, budget);
    }

    let mut fn_refs = Vec::with_capacity(segments.len());
    let mut bounds = Vec::with_capacity(segments.len() - 1);
    let mut encode = Vec::with_capacity(segments.len() * 2);

    for (idx, &(_, f1, a0, a1, n_exp)) in segments.iter().enumerate() {
        let seg_fn = build_type2_scalar_function(doc, a0, a1, n_exp, budget)?;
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

fn normalize_gradient_stops(stops: &[GradientStop]) -> Vec<(f32, ColorRgba8, f32)> {
    let mut ordered: Vec<(f32, ColorRgba8, f32)> = stops
        .iter()
        .map(|s| (s.fraction.clamp(0.0, 1.0), s.color, s.inflection))
        .collect();
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0));

    if ordered[0].0 > 1.0e-4 {
        ordered.insert(0, (0.0, ordered[0].1, 0.5));
    } else {
        ordered[0].0 = 0.0;
    }
    if let Some(&(last_f, last_c, _)) = ordered.last() {
        if last_f < 1.0 - 1.0e-4 {
            ordered.push((1.0, last_c, 0.5));
        } else if let Some(last) = ordered.last_mut() {
            last.0 = 1.0;
        }
    }
    ordered
}

fn rgb_pdf_array(c: ColorRgba8) -> PdfValue {
    PdfValue::Array(vec![
        PdfValue::Real((c.r as f32) / 255.0),
        PdfValue::Real((c.g as f32) / 255.0),
        PdfValue::Real((c.b as f32) / 255.0),
    ])
}

/// Builds a PDF Type 2 exponential interpolation function between `c0` and `c1` with exponent `n_exp`.
fn build_type2_function(
    doc: &mut PdfDocumentBuilder,
    c0: ColorRgba8,
    c1: ColorRgba8,
    n_exp: f32,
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
            ("N".to_string(), PdfValue::Real(n_exp)),
        ]),
        budget,
    )
}

/// Builds a scalar (1-component) PDF Type 2 exponential interpolation function.
pub(crate) fn build_type2_scalar_function(
    doc: &mut PdfDocumentBuilder,
    c0: f32,
    c1: f32,
    n_exp: f32,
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
                PdfValue::Array(vec![PdfValue::Real(c0.clamp(0.0, 1.0))]),
            ),
            (
                "C1".to_string(),
                PdfValue::Array(vec![PdfValue::Real(c1.clamp(0.0, 1.0))]),
            ),
            ("N".to_string(), PdfValue::Real(n_exp)),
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

/// Converts legacy `FloatingShapeBox` style fields onto a unified [`DrawableGraphicStyle`].
pub(crate) fn floating_shape_to_graphic_style(
    fill_color: Option<ColorRgba8>,
    stroke_color: Option<ColorRgba8>,
    stroke_width_pt: f32,
    has_shadow: bool,
    tail_arrow: bool,
) -> DrawableGraphicStyle {
    let fill = match fill_color {
        Some(c) if c.a > 0 => DrawableFill::Solid(c),
        _ => DrawableFill::None,
    };
    let stroke = stroke_color.filter(|c| c.a > 0).map(|c| {
        let mut st = DrawableStroke::solid(c, stroke_width_pt.max(0.75));
        if tail_arrow {
            st.start_arrow = ArrowheadKind::FilledTriangle;
        }
        st
    });
    let shadow = has_shadow.then_some(DropShadowSpec {
        color: ColorRgba8::SLATE_900,
        angle_deg: 301.0,
        offset_pt: 2.9,
        blur_radius_pt: 3.0,
        opacity: 0.165,
    });
    DrawableGraphicStyle {
        fill,
        stroke,
        opacity: 1.0,
        shadow,
        reflection: None,
        text_inset_ltrb_pt: [0.0; 4],
    }
}

/// Emits a `FloatingShapeBox`'s vector geometry unified onto [`DrawableGraphicStyle`]
/// (custom `bezier_path`, centered 1D line, or rounded rect), smooth shadow, fill, stroke,
/// and filled `tail_arrow` matching `pgx2-raster`.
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
    let style = floating_shape_to_graphic_style(
        fill_color,
        stroke_color,
        stroke_width_pt,
        has_shadow,
        tail_arrow,
    );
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

    if let Some(sh) = style.shadow {
        if !is_open_path {
            let shadow_path = custom_path.clone().unwrap_or_else(|| {
                BezierPath::rounded_rect(RectF32::from_xywh(fx, fy, fw, fh), rx)
            });
            emit_pdf_soft_drop_shadow(
                doc,
                cs,
                res,
                &shadow_path,
                FillRule::NonZero,
                &sh,
                None,
                style.opacity,
                budget,
            )?;
        }
    }

    if !is_open_path {
        if let DrawableFill::Solid(fc) = style.fill {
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

    if let Some(st) = &style.stroke {
        let sc = st.color;
        let sw = st.width_pt.max(0.75);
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
            cs.set_line_cap(st.cap);
            cs.set_line_join(st.join);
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

/// Maximum per-axis shadow `/SMask` raster resolution (px) before `SecurityBudget` check.
const MAX_SHADOW_MASK_DIM: u32 = 192;

/// Emits a smooth translucent drop, contact, or curved shadow for `world_path` using a
/// zero-padded 3-pass blurred luminosity `/SMask` Form XObject bounded by `SecurityBudget`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_soft_drop_shadow(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    world_path: &BezierPath,
    fill_rule: FillRule,
    shadow: &DropShadowSpec,
    details: Option<ShadowDetails>,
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
    let kind = details.map(|d| d.kind).unwrap_or(ShadowKind::Drop);

    let shape_bounds = world_path.exact_bounds();
    if !shape_bounds.is_valid() || shape_bounds.width() < 0.25 || shape_bounds.height() < 0.25 {
        return Ok(());
    }

    let (shadow_geom, eff_rule, eff_blur) = match kind {
        ShadowKind::Contact => {
            let det = details.unwrap_or_default();
            let h_ratio = det.contact_height.clamp(0.05, 0.6);
            let cy = shape_bounds.max_y
                + det.contact_offset.max(1.5)
                + shape_bounds.height() * h_ratio * 0.25;
            let rx = (shape_bounds.width() * (0.48 + 0.08 * det.contact_perspective)).max(2.0);
            let ry = (shape_bounds.height() * h_ratio * 0.35).max(2.0);
            let cx = shape_bounds.center().x;
            let ellipse =
                BezierPath::ellipse(RectF32::from_xywh(cx - rx, cy - ry, 2.0 * rx, 2.0 * ry));
            (ellipse, FillRule::NonZero, blur.max(4.0))
        }
        ShadowKind::Curved => {
            let det = details.unwrap_or_default();
            let curve_sag =
                (shape_bounds.height() * 0.14 * det.curve.clamp(-1.0, 1.0)).clamp(-18.0, 18.0);
            let mut cp = BezierPath::with_capacity(6);
            let x0 = shape_bounds.min_x + dx;
            let x1 = shape_bounds.max_x + dx;
            let y0 = shape_bounds.min_y + dy + shape_bounds.height() * 0.15;
            let y1 = shape_bounds.max_y + dy;
            let mx = 0.5 * (x0 + x1);
            cp.move_to(x0, y0)
                .line_to(x1, y0)
                .line_to(x1, y1 + curve_sag.max(0.0))
                .quad_to(mx, y1 - curve_sag, x0, y1 + curve_sag.max(0.0))
                .close();
            (cp, FillRule::NonZero, blur.max(3.5))
        }
        ShadowKind::Drop => {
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
            let shifted = world_path.map_points(|p| PointF32::new(p.x + dx, p.y + dy));
            (shifted, fill_rule, blur)
        }
    };

    let sb = shadow_geom.exact_bounds();
    let pad = (eff_blur * 2.2).ceil().clamp(2.0, 64.0);
    let box_x = sb.min_x - pad;
    let box_y = sb.min_y - pad;
    let box_w = (sb.width() + 2.0 * pad).max(2.0);
    let box_h = (sb.height() + 2.0 * pad).max(2.0);

    let max_pixels = (budget.max_raster_framebuffer_pixels() as usize).clamp(1024, 36_864);
    let mut scale = (1.5f32).min((MAX_SHADOW_MASK_DIM as f32) / box_w.max(box_h).max(1.0));
    let est_w = (box_w * scale).ceil().max(4.0);
    let est_h = (box_h * scale).ceil().max(4.0);
    if (est_w * est_h) > (max_pixels as f32) {
        scale *= ((max_pixels as f32) / (est_w * est_h)).sqrt();
    }
    let mw = ((box_w * scale).ceil() as u32).clamp(4, MAX_SHADOW_MASK_DIM);
    let mh = ((box_h * scale).ceil() as u32).clamp(4, MAX_SHADOW_MASK_DIM);
    budget.check_image_dimensions(mw, mh)?;
    budget.check_raster_framebuffer(mw, mh)?;

    let sx = (mw as f32) / box_w;
    let sy = (mh as f32) / box_h;
    let max_segs = budget.max_raster_path_segments().clamp(64, 16_384);
    let mut mask = rasterize_path_alpha_mask(
        &shadow_geom,
        eff_rule,
        box_x,
        box_y,
        sx,
        sy,
        mw,
        mh,
        max_segs,
    );
    let blur_rad = ((eff_blur * sx.min(sy) * 0.55).round() as usize).clamp(1, 40);
    blur_mask_3pass_zero_padded(&mut mask, mw as usize, mh as usize, blur_rad);

    let img_dict = vec![
        ("Type".to_string(), PdfValue::name("XObject")),
        ("Subtype".to_string(), PdfValue::name("Image")),
        ("Width".to_string(), PdfValue::Int(mw as i64)),
        ("Height".to_string(), PdfValue::Int(mh as i64)),
        ("ColorSpace".to_string(), PdfValue::name("DeviceGray")),
        ("BitsPerComponent".to_string(), PdfValue::Int(8)),
        ("Interpolate".to_string(), PdfValue::Bool(true)),
    ];
    let img_id = doc.add_deduped_stream(
        0x5348_4457_4D53_4B00 ^ ((mw as u64) << 32) ^ (mh as u64),
        img_dict,
        mask,
        false,
        budget,
    )?;

    let y_bot = cs.map_y(box_y + box_h);
    let y_top = cs.map_y(box_y);
    let mut mask_cs = PdfContentStream::new(cs.page_height_pt);
    mask_cs.draw_image_xobject("M1", box_x, box_y, box_w, box_h);
    let mask_form_dict = vec![
        ("Type".to_string(), PdfValue::name("XObject")),
        ("Subtype".to_string(), PdfValue::name("Form")),
        ("FormType".to_string(), PdfValue::Int(1)),
        (
            "BBox".to_string(),
            PdfValue::rect(box_x, y_bot, box_x + box_w, y_top),
        ),
        (
            "Group".to_string(),
            PdfValue::Dict(vec![
                ("Type".to_string(), PdfValue::name("Group")),
                ("S".to_string(), PdfValue::name("Transparency")),
                ("CS".to_string(), PdfValue::name("DeviceGray")),
                ("I".to_string(), PdfValue::Bool(true)),
            ]),
        ),
        (
            "Resources".to_string(),
            PdfValue::Dict(vec![(
                "XObject".to_string(),
                PdfValue::Dict(vec![("M1".to_string(), PdfValue::Ref(img_id))]),
            )]),
        ),
    ];
    let mask_form_id = doc.add_stream(mask_form_dict, mask_cs.into_bytes(), false, budget)?;
    let gs_name = res.register_smask_gs(doc, mask_form_id, base_alpha, budget)?;

    cs.save_state();
    cs.set_ext_gstate(&gs_name);
    cs.set_fill_color(shadow.color);
    cs.rect_topdown(box_x, box_y, box_w, box_h);
    cs.fill(FillRule::NonZero);
    cs.restore_state();
    Ok(())
}

/// Flattens `path` into line segments and scanline-fills an 8-bit alpha mask (`mw x mh`).
#[allow(clippy::too_many_arguments)]
fn rasterize_path_alpha_mask(
    path: &BezierPath,
    rule: FillRule,
    ox: f32,
    oy: f32,
    sx: f32,
    sy: f32,
    mw: u32,
    mh: u32,
    max_segs: usize,
) -> Vec<u8> {
    let w = mw as usize;
    let h = mh as usize;
    let mut edges: Vec<(f32, f32, f32, f32, i32)> = Vec::with_capacity(64);
    let mut cur = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut has_open = false;

    let push_seg = |a: (f32, f32), b: (f32, f32), out: &mut Vec<(f32, f32, f32, f32, i32)>| {
        if out.len() >= max_segs || (a.1 - b.1).abs() < 1.0e-4 {
            return;
        }
        if a.1 < b.1 {
            out.push((a.0, a.1, b.0, b.1, 1));
        } else {
            out.push((b.0, b.1, a.0, a.1, -1));
        }
    };

    for &verb in &path.verbs {
        if edges.len() >= max_segs {
            break;
        }
        match verb {
            PathVerb::MoveTo(p) => {
                if has_open && (cur.0 - start.0).abs() + (cur.1 - start.1).abs() > 1.0e-3 {
                    push_seg(cur, start, &mut edges);
                }
                cur = ((p.x - ox) * sx, (p.y - oy) * sy);
                start = cur;
                has_open = true;
            }
            PathVerb::LineTo(p) => {
                let nxt = ((p.x - ox) * sx, (p.y - oy) * sy);
                push_seg(cur, nxt, &mut edges);
                cur = nxt;
            }
            PathVerb::QuadTo { ctrl, to } => {
                let c = ((ctrl.x - ox) * sx, (ctrl.y - oy) * sy);
                let e = ((to.x - ox) * sx, (to.y - oy) * sy);
                let steps = 8usize;
                let mut prev = cur;
                for i in 1..=steps {
                    let t = (i as f32) / (steps as f32);
                    let u = 1.0 - t;
                    let px = u * u * cur.0 + 2.0 * u * t * c.0 + t * t * e.0;
                    let py = u * u * cur.1 + 2.0 * u * t * c.1 + t * t * e.1;
                    push_seg(prev, (px, py), &mut edges);
                    prev = (px, py);
                }
                cur = e;
            }
            PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                let c1 = ((ctrl1.x - ox) * sx, (ctrl1.y - oy) * sy);
                let c2 = ((ctrl2.x - ox) * sx, (ctrl2.y - oy) * sy);
                let e = ((to.x - ox) * sx, (to.y - oy) * sy);
                let steps = 12usize;
                let mut prev = cur;
                for i in 1..=steps {
                    let t = (i as f32) / (steps as f32);
                    let u = 1.0 - t;
                    let px = u * u * u * cur.0
                        + 3.0 * u * u * t * c1.0
                        + 3.0 * u * t * t * c2.0
                        + t * t * t * e.0;
                    let py = u * u * u * cur.1
                        + 3.0 * u * u * t * c1.1
                        + 3.0 * u * t * t * c2.1
                        + t * t * t * e.1;
                    push_seg(prev, (px, py), &mut edges);
                    prev = (px, py);
                }
                cur = e;
            }
            PathVerb::Close => {
                if has_open {
                    push_seg(cur, start, &mut edges);
                    cur = start;
                    has_open = false;
                }
            }
        }
    }
    if has_open && (cur.0 - start.0).abs() + (cur.1 - start.1).abs() > 1.0e-3 {
        push_seg(cur, start, &mut edges);
    }

    let mut mask = vec![0u8; w * h];
    if edges.is_empty() {
        return mask;
    }

    let mut x_crossings: Vec<(f32, i32)> = Vec::with_capacity(32);
    for y in 0..h {
        let sy_mid = (y as f32) + 0.5;
        x_crossings.clear();
        for &(x0, y0, x1, y1, dir) in &edges {
            if sy_mid >= y0 && sy_mid < y1 {
                let t = (sy_mid - y0) / (y1 - y0);
                x_crossings.push((x0 + t * (x1 - x0), dir));
            }
        }
        if x_crossings.is_empty() {
            continue;
        }
        x_crossings.sort_by(|a, b| a.0.total_cmp(&b.0));

        let row = &mut mask[y * w..(y + 1) * w];
        let mut winding = 0i32;
        for pair in x_crossings.windows(2) {
            winding += pair[0].1;
            let inside = match rule {
                FillRule::NonZero => winding != 0,
                FillRule::EvenOdd => (winding & 1) != 0,
            };
            if inside {
                let x_start = (pair[0].0.floor().max(0.0) as usize).min(w);
                let x_end = (pair[1].0.ceil().max(0.0) as usize).min(w);
                for px in &mut row[x_start..x_end] {
                    *px = 255;
                }
            }
        }
    }
    mask
}

/// Applies a 3-pass separable box blur with zero-padded out-of-bounds boundaries so shadow masks
/// fade smoothly to zero without edge clamping artifacts.
pub(crate) fn blur_mask_3pass_zero_padded(
    mask: &mut [u8],
    width: usize,
    height: usize,
    radius: usize,
) {
    if radius == 0 || width == 0 || height == 0 || mask.len() < width * height {
        return;
    }
    let r = radius.min(width.max(height));
    let win = (2 * r + 1) as u32;
    let mut tmp = vec![0u8; width * height];

    for _ in 0..3 {
        for y in 0..height {
            let row = &mask[y * width..(y + 1) * width];
            let dst = &mut tmp[y * width..(y + 1) * width];
            let mut sum = 0u32;
            for &px in row.iter().take(r.min(width - 1) + 1) {
                sum += px as u32;
            }
            for x in 0..width {
                dst[x] = ((sum + win / 2) / win).min(255) as u8;
                let add_idx = x + r + 1;
                if add_idx < width {
                    sum += row[add_idx] as u32;
                }
                if x >= r {
                    sum = sum.saturating_sub(row[x - r] as u32);
                }
            }
        }
        for x in 0..width {
            let mut sum = 0u32;
            for y in 0..=r.min(height - 1) {
                sum += tmp[y * width + x] as u32;
            }
            for y in 0..height {
                mask[y * width + x] = ((sum + win / 2) / win).min(255) as u8;
                let add_idx = y + r + 1;
                if add_idx < height {
                    sum += tmp[add_idx * width + x] as u32;
                }
                if y >= r {
                    sum = sum.saturating_sub(tmp[(y - r) * width + x] as u32);
                }
            }
        }
    }
}

/// Emits a vertically flipped, smoothly fading reflection below `bounds` using a luminosity
/// gradient `/SMask` Form XObject instead of discrete clip bands.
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

    let rx0 = bounds.min_x - 2.0;
    let rx1 = bounds.max_x + 2.0;
    let ry_top_td = bounds.max_y + gap;
    let ry_bot_td = ry_top_td + fade_h;
    let ry_top_pdf = cs.map_y(ry_top_td);
    let ry_bot_pdf = cs.map_y(ry_bot_td);

    let fn_id = build_type2_scalar_function(doc, base_op, 0.0, 1.35, budget)?;
    let sh_id = doc.add_value(
        PdfValue::Dict(vec![
            ("ShadingType".to_string(), PdfValue::Int(2)),
            ("ColorSpace".to_string(), PdfValue::name("DeviceGray")),
            (
                "Coords".to_string(),
                PdfValue::rect(0.0, ry_top_pdf, 0.0, ry_bot_pdf),
            ),
            ("Function".to_string(), PdfValue::Ref(fn_id)),
            (
                "Extend".to_string(),
                PdfValue::Array(vec![PdfValue::Bool(true), PdfValue::Bool(true)]),
            ),
        ]),
        budget,
    )?;

    let mut mask_cs = PdfContentStream::new(cs.page_height_pt);
    mask_cs.paint_shading("ShR");
    let mask_form_dict = vec![
        ("Type".to_string(), PdfValue::name("XObject")),
        ("Subtype".to_string(), PdfValue::name("Form")),
        ("FormType".to_string(), PdfValue::Int(1)),
        (
            "BBox".to_string(),
            PdfValue::rect(rx0, ry_bot_pdf, rx1, ry_top_pdf),
        ),
        (
            "Group".to_string(),
            PdfValue::Dict(vec![
                ("Type".to_string(), PdfValue::name("Group")),
                ("S".to_string(), PdfValue::name("Transparency")),
                ("CS".to_string(), PdfValue::name("DeviceGray")),
                ("I".to_string(), PdfValue::Bool(true)),
            ]),
        ),
        (
            "Resources".to_string(),
            PdfValue::Dict(vec![(
                "Shading".to_string(),
                PdfValue::Dict(vec![("ShR".to_string(), PdfValue::Ref(sh_id))]),
            )]),
        ),
    ];
    let mask_form_id = doc.add_stream(mask_form_dict, mask_cs.into_bytes(), false, budget)?;
    let gs_name = res.register_smask_gs(doc, mask_form_id, 1.0, budget)?;

    cs.save_state();
    cs.rect_topdown(rx0, ry_top_td, rx1 - rx0, fade_h);
    cs.clip(FillRule::NonZero);
    cs.set_ext_gstate(&gs_name);
    cs.concat_matrix(1.0, 0.0, 0.0, -1.0, 0.0, flip_ty_pdf);
    draw_subject(doc, cs, res)?;
    cs.restore_state();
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
