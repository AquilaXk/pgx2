#![forbid(unsafe_code)]

//! Inline SVG chart/equation rasterizer and 8x8 SSIM / InkIoU parity metrics.

use crate::paint_blend::{BlendMode, PaintShader, RasterCanvas, StrokeStylePx};
use crate::subpixel_edge::{RasterError, RasterPath2D};
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    BezierPath, ColorRgba8, DashPattern, FillRule, GradientStop, LineCap, LineJoin,
};
use pgx2_image::RasterImage;
use pgx2_layout::PageScene;
use std::collections::BTreeMap;

use super::text_render::{
    measure_text_run_styled_px, render_text_run_styled_rotated, snap_baseline_px,
};
use super::tiles::parse_css_color;

/// Parses `translate(dx[, dy])` from an SVG `transform` attribute in points, converted to pixels.
fn parse_svg_translate_px(tag: &str, pt_to_px: f32) -> (f32, f32) {
    let Some(tf) = extract_xml_attr(tag, "transform") else {
        return (0.0, 0.0);
    };
    let Some(tpos) = tf.find("translate(") else {
        return (0.0, 0.0);
    };
    let inner = &tf[tpos + 10..];
    let Some(end_p) = inner.find(')') else {
        return (0.0, 0.0);
    };
    let mut nums = inner[..end_p]
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok());
    let dx = nums.next().unwrap_or(0.0) * pt_to_px;
    let dy = nums.next().unwrap_or(0.0) * pt_to_px;
    (dx, dy)
}

/// Parses `rotate(deg [cx cy])` from an SVG `transform` attribute into `(deg, cx_px, cy_px)`.
fn parse_svg_rotate_px(
    tag: &str,
    cur_ox: f32,
    cur_oy: f32,
    pt_to_px: f32,
) -> Option<(f32, f32, f32)> {
    let tf = extract_xml_attr(tag, "transform")?;
    let rpos = tf.find("rotate(")?;
    let inner = &tf[rpos + 7..];
    let end_p = inner.find(')')?;
    let mut nums = inner[..end_p]
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok());
    let deg = nums.next()?;
    if deg.abs() <= 1.0e-3 {
        return None;
    }
    let cx = nums.next().map(|v| v * pt_to_px + cur_ox).unwrap_or(cur_ox);
    let cy = nums.next().map(|v| v * pt_to_px + cur_oy).unwrap_or(cur_oy);
    Some((deg, cx, cy))
}

/// Resolves an SVG `font-family` list into a concrete family token and monospace flag.
fn resolve_svg_font_family<'a>(tag: &'a str, page: &PageScene) -> (&'a str, bool) {
    let Some(raw) = extract_xml_attr(tag, "font-family") else {
        return ("HelveticaNeue", false);
    };
    let lower = raw.to_ascii_lowercase();
    let is_mono =
        lower.contains("menlo") || lower.contains("courier") || lower.contains("monospace");
    if is_mono {
        return ("Menlo", true);
    }
    for cand in raw.split(',') {
        let name = cand.trim().trim_matches(|c| c == '"' || c == '\'');
        if name.is_empty() {
            continue;
        }
        let lc = name.to_ascii_lowercase();
        if matches!(lc.as_str(), "sans-serif" | "serif" | "monospace") {
            continue;
        }
        let norm_cand: String = lc.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if let Some(reg) = &page.font_registry {
            if let Some((_, face)) = reg.resolve_font_style(name, false, false, false) {
                let ps: String = face
                    .names
                    .postscript_name
                    .to_ascii_lowercase()
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect();
                if !norm_cand.is_empty()
                    && !ps.is_empty()
                    && (ps.contains(&norm_cand) || norm_cand.contains(&ps))
                {
                    return (name, false);
                }
            }
        }
    }
    if lower.contains("times")
        || lower.contains("stix")
        || lower.contains("cambria")
        || lower.contains("serif") && !lower.contains("sans-serif")
    {
        return ("TimesNewRoman", false);
    }
    ("HelveticaNeue", false)
}

const MAX_SVG_LINEAR_GRADIENTS: usize = 256;
const MAX_SVG_GRADIENT_STOPS: usize = 64;

#[derive(Debug, Clone)]
struct SvgLinearGradientDef {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    user_space_on_use: bool,
    stops: Vec<GradientStop>,
}

fn parse_svg_grad_coord(raw: Option<&str>, default_val: f32) -> f32 {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default_val;
    };
    if let Some(pct) = s.strip_suffix('%') {
        if let Ok(v) = pct.trim().parse::<f32>() {
            if v.is_finite() {
                return v / 100.0;
            }
        }
        return default_val;
    }
    if let Ok(v) = s.trim_end_matches("px").parse::<f32>() {
        if v.is_finite() {
            return v;
        }
    }
    default_val
}

fn extract_style_prop<'a>(tag: &'a str, prop: &str) -> Option<&'a str> {
    let style = extract_xml_attr(tag, "style")?;
    for decl in style.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            if k.trim().eq_ignore_ascii_case(prop) {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn parse_svg_stop_element(tag: &str) -> Option<GradientStop> {
    let offset_raw = extract_xml_attr(tag, "offset").unwrap_or("0");
    let fraction = if let Some(pct) = offset_raw.trim().strip_suffix('%') {
        pct.trim().parse::<f32>().ok().unwrap_or(0.0) / 100.0
    } else {
        offset_raw.trim().parse::<f32>().ok().unwrap_or(0.0)
    }
    .clamp(0.0, 1.0);
    let color_str = extract_xml_attr(tag, "stop-color")
        .or_else(|| extract_style_prop(tag, "stop-color"))
        .unwrap_or("#000000");
    let mut color = parse_css_color(color_str, ColorRgba8::BLACK);
    let op = extract_xml_attr(tag, "stop-opacity")
        .or_else(|| extract_style_prop(tag, "stop-opacity"))
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    color.a = ((color.a as f32) * op).round().clamp(0.0, 255.0) as u8;
    Some(GradientStop::new(fraction, color))
}

fn extract_url_fragment_id(raw: &str) -> Option<&str> {
    let t = raw.trim();
    let inner = t.strip_prefix("url(")?.strip_suffix(')')?.trim();
    let unquoted = inner.trim_matches(|c| c == '"' || c == '\'').trim();
    let id = unquoted.strip_prefix('#')?;
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

fn build_svg_gradient_shader(
    def: &SvgLinearGradientDef,
    path: &RasterPath2D,
    ox: f32,
    oy: f32,
    pt_to_px: f32,
    opacity: f32,
) -> Option<PaintShader> {
    if def.stops.is_empty() {
        return None;
    }
    let (x0, y0, x1, y1) = if def.user_space_on_use {
        (
            def.x1 * pt_to_px + ox,
            def.y1 * pt_to_px + oy,
            def.x2 * pt_to_px + ox,
            def.y2 * pt_to_px + oy,
        )
    } else {
        let bounds = path.control_bounds_px();
        if !bounds.is_valid() {
            return None;
        }
        let bw = bounds.width().max(1.0);
        let bh = bounds.height().max(1.0);
        (
            bounds.min_x + def.x1 * bw,
            bounds.min_y + def.y1 * bh,
            bounds.min_x + def.x2 * bw,
            bounds.min_y + def.y2 * bh,
        )
    };
    Some(PaintShader::linear_from_points(
        x0,
        y0,
        x1,
        y1,
        &def.stops,
        opacity.clamp(0.0, 1.0),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn rasterize_svg_group_fragment(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    svg: &str,
    base_ox_px: f32,
    base_oy_px: f32,
    pt_to_px: f32,
    force_procedural: bool,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    budget.validate()?;
    let max_bytes = budget.max_entry_bytes().min(4 * 1024 * 1024);
    if svg.len() > max_bytes {
        return Err(RasterError::Budget(
            pgx2_contracts::BudgetViolation::EntryBytesExceeded {
                actual: svg.len(),
                limit: max_bytes,
            },
        ));
    }
    let max_gradients = budget.max_xml_nodes().clamp(1, MAX_SVG_LINEAR_GRADIENTS);
    let mut tx_stack: Vec<(f32, f32)> = vec![(base_ox_px, base_oy_px)];
    let mut gradients: BTreeMap<String, SvgLinearGradientDef> = BTreeMap::new();
    let mut active_grad: Option<(String, SvgLinearGradientDef)> = None;
    let mut in_defs = false;
    let mut idx = 0usize;
    let bytes = svg.as_bytes();

    while idx < bytes.len() {
        let Some(rel_lt) = svg[idx..].find('<') else {
            break;
        };
        let tag_start = idx + rel_lt;
        let Some(rel_gt) = svg[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + rel_gt;
        let tag_body = svg[tag_start + 1..tag_end].trim();
        idx = tag_end + 1;

        if let Some(rest) = tag_body.strip_prefix('/') {
            let close_name = rest.trim();
            if close_name == "g" && tx_stack.len() > 1 {
                tx_stack.pop();
            } else if close_name == "defs" {
                in_defs = false;
            } else if close_name == "linearGradient" {
                if let Some((gid, mut gdef)) = active_grad.take() {
                    if !gdef.stops.is_empty() && gradients.len() < max_gradients {
                        gdef.stops.sort_by(|a, b| a.fraction.total_cmp(&b.fraction));
                        gradients.insert(gid, gdef);
                    }
                }
            }
            continue;
        }
        if tag_body.starts_with('!') || tag_body.starts_with('?') {
            continue;
        }

        let self_closing = tag_body.ends_with('/');
        let clean_tag = if self_closing {
            tag_body[..tag_body.len() - 1].trim()
        } else {
            tag_body
        };
        let tag_name = clean_tag.split_whitespace().next().unwrap_or("");
        let (cur_ox, cur_oy) = *tx_stack.last().unwrap_or(&(base_ox_px, base_oy_px));

        match tag_name {
            "defs" => {
                if !self_closing {
                    in_defs = true;
                }
            }
            "linearGradient" => {
                if gradients.len() < max_gradients {
                    if let Some(gid) = extract_xml_attr(clean_tag, "id").filter(|s| !s.is_empty()) {
                        let user_space = extract_xml_attr(clean_tag, "gradientUnits")
                            .is_some_and(|u| u.trim() == "userSpaceOnUse");
                        let gdef = SvgLinearGradientDef {
                            x1: parse_svg_grad_coord(extract_xml_attr(clean_tag, "x1"), 0.0),
                            y1: parse_svg_grad_coord(extract_xml_attr(clean_tag, "y1"), 0.0),
                            x2: parse_svg_grad_coord(extract_xml_attr(clean_tag, "x2"), 1.0),
                            y2: parse_svg_grad_coord(extract_xml_attr(clean_tag, "y2"), 0.0),
                            user_space_on_use: user_space,
                            stops: Vec::new(),
                        };
                        if !self_closing {
                            active_grad = Some((gid.to_string(), gdef));
                        }
                    }
                }
            }
            "stop" => {
                if let Some((_, ref mut gdef)) = active_grad {
                    if gdef.stops.len() < MAX_SVG_GRADIENT_STOPS {
                        if let Some(st) = parse_svg_stop_element(clean_tag) {
                            gdef.stops.push(st);
                        }
                    }
                }
            }
            _ if in_defs => {}
            "g" => {
                let (dx, dy) = parse_svg_translate_px(clean_tag, pt_to_px);
                if !self_closing {
                    tx_stack.push((cur_ox + dx, cur_oy + dy));
                }
            }
            "rect" => {
                let (tdx, tdy) = parse_svg_translate_px(clean_tag, pt_to_px);
                let ox = cur_ox + tdx;
                let oy = cur_oy + tdy;
                let rx = attr_f32(clean_tag, "x", 0.0) * pt_to_px + ox;
                let ry = attr_f32(clean_tag, "y", 0.0) * pt_to_px + oy;
                let rw = attr_f32(clean_tag, "width", 0.0) * pt_to_px;
                let rh = attr_f32(clean_tag, "height", 0.0) * pt_to_px;
                let rad = attr_f32(clean_tag, "rx", 0.0) * pt_to_px;
                if rw > 0.0 && rh > 0.0 {
                    let mut p = RasterPath2D::rounded_rect_px(rx, ry, rw, rh, rad);
                    if let Some((deg, cx, cy)) = parse_svg_rotate_px(clean_tag, ox, oy, pt_to_px) {
                        p = p.rotated_around_px(cx, cy, deg);
                    }
                    paint_svg_element_path(
                        canvas, &p, clean_tag, ox, oy, pt_to_px, true, &gradients, budget,
                    )?;
                }
            }
            "line" => {
                let (tdx, tdy) = parse_svg_translate_px(clean_tag, pt_to_px);
                let ox = cur_ox + tdx;
                let oy = cur_oy + tdy;
                let x1 = attr_f32(clean_tag, "x1", 0.0) * pt_to_px + ox;
                let y1 = attr_f32(clean_tag, "y1", 0.0) * pt_to_px + oy;
                let x2 = attr_f32(clean_tag, "x2", 0.0) * pt_to_px + ox;
                let y2 = attr_f32(clean_tag, "y2", 0.0) * pt_to_px + oy;
                let mut p = RasterPath2D::with_capacity(2);
                p.move_to(x1, y1).line_to(x2, y2);
                if let Some((deg, cx, cy)) = parse_svg_rotate_px(clean_tag, ox, oy, pt_to_px) {
                    p = p.rotated_around_px(cx, cy, deg);
                }
                paint_svg_element_path(
                    canvas, &p, clean_tag, ox, oy, pt_to_px, false, &gradients, budget,
                )?;
            }
            "circle" => {
                let (tdx, tdy) = parse_svg_translate_px(clean_tag, pt_to_px);
                let ox = cur_ox + tdx;
                let oy = cur_oy + tdy;
                let cx = attr_f32(clean_tag, "cx", 0.0) * pt_to_px + ox;
                let cy = attr_f32(clean_tag, "cy", 0.0) * pt_to_px + oy;
                let r = attr_f32(clean_tag, "r", 0.0) * pt_to_px;
                if r > 0.0 {
                    let p = RasterPath2D::circle_px(cx, cy, r);
                    paint_svg_element_path(
                        canvas, &p, clean_tag, ox, oy, pt_to_px, true, &gradients, budget,
                    )?;
                }
            }
            "ellipse" => {
                let (tdx, tdy) = parse_svg_translate_px(clean_tag, pt_to_px);
                let ox = cur_ox + tdx;
                let oy = cur_oy + tdy;
                let cx = attr_f32(clean_tag, "cx", 0.0) * pt_to_px + ox;
                let cy = attr_f32(clean_tag, "cy", 0.0) * pt_to_px + oy;
                let rx = attr_f32(clean_tag, "rx", 0.0) * pt_to_px;
                let ry = attr_f32(clean_tag, "ry", 0.0) * pt_to_px;
                if rx > 0.0 && ry > 0.0 {
                    let p = RasterPath2D::ellipse_px(cx, cy, rx, ry);
                    paint_svg_element_path(
                        canvas, &p, clean_tag, ox, oy, pt_to_px, true, &gradients, budget,
                    )?;
                }
            }
            "polygon" | "polyline" => {
                let (tdx, tdy) = parse_svg_translate_px(clean_tag, pt_to_px);
                let ox = cur_ox + tdx;
                let oy = cur_oy + tdy;
                if let Some(pts_str) = extract_xml_attr(clean_tag, "points") {
                    let nums: Vec<f32> = pts_str
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    if nums.len() >= 4 {
                        let mut p = RasterPath2D::with_capacity(nums.len() / 2 + 1);
                        p.move_to(nums[0] * pt_to_px + ox, nums[1] * pt_to_px + oy);
                        for pair in nums[2..].as_chunks::<2>().0 {
                            p.line_to(pair[0] * pt_to_px + ox, pair[1] * pt_to_px + oy);
                        }
                        let closed = tag_name == "polygon";
                        if closed {
                            p.close();
                        }
                        if let Some((deg, cx, cy)) =
                            parse_svg_rotate_px(clean_tag, ox, oy, pt_to_px)
                        {
                            p = p.rotated_around_px(cx, cy, deg);
                        }
                        paint_svg_element_path(
                            canvas, &p, clean_tag, ox, oy, pt_to_px, closed, &gradients, budget,
                        )?;
                    }
                }
            }
            "path" => {
                let (tdx, tdy) = parse_svg_translate_px(clean_tag, pt_to_px);
                let ox = cur_ox + tdx;
                let oy = cur_oy + tdy;
                if let Some(d_str) = extract_xml_attr(clean_tag, "d") {
                    if let Ok(bp) = BezierPath::parse_svg_d(d_str) {
                        let mut p = RasterPath2D::from_bezier_path_px(&bp, pt_to_px, ox, oy);
                        if let Some((deg, cx, cy)) =
                            parse_svg_rotate_px(clean_tag, ox, oy, pt_to_px)
                        {
                            p = p.rotated_around_px(cx, cy, deg);
                        }
                        paint_svg_element_path(
                            canvas, &p, clean_tag, ox, oy, pt_to_px, true, &gradients, budget,
                        )?;
                    }
                }
            }
            "text" if !self_closing => {
                if let Some(rel_close) = svg[idx..].find("</text>") {
                    let raw_inner = &svg[idx..idx + rel_close];
                    idx += rel_close + 7;
                    let text_str = strip_xml_tags_and_unescape(raw_inner);
                    if !text_str.is_empty() {
                        let (tdx, tdy) = parse_svg_translate_px(clean_tag, pt_to_px);
                        let ox = cur_ox + tdx;
                        let oy = cur_oy + tdy;
                        let mut tx = attr_f32(clean_tag, "x", 0.0) * pt_to_px + ox;
                        let raw_ty = attr_f32(clean_tag, "y", 0.0) * pt_to_px + oy;
                        let fsz = (attr_f32(clean_tag, "font-size", 10.0) * pt_to_px).max(4.5);
                        let rot = parse_svg_rotate_px(clean_tag, ox, oy, pt_to_px);
                        let ty = if rot.is_some() {
                            raw_ty
                        } else {
                            snap_baseline_px(raw_ty, fsz, pt_to_px)
                        };
                        let (font_family, is_mono) = resolve_svg_font_family(clean_tag, page);
                        let anchor = extract_xml_attr(clean_tag, "text-anchor").unwrap_or("start");
                        let bold = extract_xml_attr(clean_tag, "font-weight")
                            .map(|w| w == "bold" || w == "700" || w == "600")
                            .unwrap_or(false);
                        let italic = extract_xml_attr(clean_tag, "font-style")
                            .map(|s| s == "italic")
                            .unwrap_or(false);
                        if anchor == "middle" || anchor == "end" {
                            let measured = measure_text_run_styled_px(
                                page,
                                &text_str,
                                0.0,
                                fsz,
                                font_family,
                                bold,
                                italic,
                                is_mono,
                                0.0,
                                pt_to_px / 64.0,
                                force_procedural,
                            );
                            if anchor == "middle" {
                                tx -= 0.5 * measured;
                            } else {
                                tx -= measured;
                            }
                        }
                        let fill_c = extract_xml_attr(clean_tag, "fill")
                            .map(|f| parse_css_color(f, ColorRgba8::SLATE_900))
                            .unwrap_or(ColorRgba8::SLATE_900);
                        let _ = render_text_run_styled_rotated(
                            canvas,
                            page,
                            &text_str,
                            tx,
                            ty,
                            fsz,
                            font_family,
                            bold,
                            italic,
                            is_mono,
                            fill_c,
                            force_procedural,
                            rot,
                            budget,
                        )?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_svg_element_path(
    canvas: &mut RasterCanvas,
    path: &RasterPath2D,
    tag_attrs: &str,
    ox: f32,
    oy: f32,
    pt_to_px: f32,
    default_fill: bool,
    gradients: &BTreeMap<String, SvgLinearGradientDef>,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let fill_opacity =
        attr_f32(tag_attrs, "fill-opacity", 1.0) * attr_f32(tag_attrs, "opacity", 1.0);
    let stroke_opacity =
        attr_f32(tag_attrs, "stroke-opacity", 1.0) * attr_f32(tag_attrs, "opacity", 1.0);

    let fr = match extract_xml_attr(tag_attrs, "fill-rule") {
        Some("evenodd") => FillRule::EvenOdd,
        _ => FillRule::NonZero,
    };
    let fill_str =
        extract_xml_attr(tag_attrs, "fill").or_else(|| extract_style_prop(tag_attrs, "fill"));
    if let Some(grad_id) = fill_str.and_then(extract_url_fragment_id) {
        if let Some(gdef) = gradients.get(grad_id) {
            if let Some(shader) =
                build_svg_gradient_shader(gdef, path, ox, oy, pt_to_px, fill_opacity)
            {
                canvas.fill_path(path, fr, &shader, BlendMode::SrcOver, budget)?;
            }
        }
    } else {
        let should_fill = match fill_str {
            Some(f) => !f.eq_ignore_ascii_case("none") && !f.starts_with("url("),
            None => default_fill,
        };
        if should_fill {
            let mut fc = fill_str
                .map(|f| parse_css_color(f, ColorRgba8::SLATE_900))
                .unwrap_or(ColorRgba8::SLATE_900);
            fc.a = ((fc.a as f32) * fill_opacity.clamp(0.0, 1.0)).round() as u8;
            if fc.a > 0 {
                canvas.fill_path(
                    path,
                    fr,
                    &PaintShader::Solid(fc),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }
    }

    if let Some(st_str) =
        extract_xml_attr(tag_attrs, "stroke").or_else(|| extract_style_prop(tag_attrs, "stroke"))
    {
        if !st_str.eq_ignore_ascii_case("none") {
            let stroke_shader = if let Some(grad_id) = extract_url_fragment_id(st_str) {
                gradients.get(grad_id).and_then(|gdef| {
                    build_svg_gradient_shader(gdef, path, ox, oy, pt_to_px, stroke_opacity)
                })
            } else {
                let mut sc = parse_css_color(st_str, ColorRgba8::SLATE_900);
                sc.a = ((sc.a as f32) * stroke_opacity.clamp(0.0, 1.0)).round() as u8;
                (sc.a > 0).then_some(PaintShader::Solid(sc))
            };
            let sw = (attr_f32(tag_attrs, "stroke-width", 1.0) * pt_to_px).max(0.75);
            if let Some(shader) = stroke_shader {
                if sw > 0.0 {
                    let mut st = StrokeStylePx::solid(sw);
                    if let Some(cap) = extract_xml_attr(tag_attrs, "stroke-linecap") {
                        st.cap = match cap {
                            "round" => LineCap::Round,
                            "square" => LineCap::Square,
                            _ => LineCap::Butt,
                        };
                    }
                    if let Some(join) = extract_xml_attr(tag_attrs, "stroke-linejoin") {
                        st.join = match join {
                            "round" => LineJoin::Round,
                            "bevel" => LineJoin::Bevel,
                            _ => LineJoin::Miter,
                        };
                    }
                    if let Some(da) = extract_xml_attr(tag_attrs, "stroke-dasharray") {
                        let segs: Vec<f32> = da
                            .split(|c: char| c == ',' || c.is_whitespace())
                            .filter(|s| !s.is_empty())
                            .filter_map(|s| s.parse::<f32>().ok())
                            .map(|v| (v * pt_to_px).max(0.0))
                            .collect();
                        if segs.len() >= 2 {
                            st.dash_segments_px = segs;
                        }
                    }
                    let _ = DashPattern::Solid;
                    canvas.stroke_path(path, &st, &shader, BlendMode::SrcOver, budget)?;
                }
            }
        }
    }
    Ok(())
}

fn extract_xml_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut search_from = 0usize;
    while let Some(pos) = tag[search_from..].find(name) {
        let abs = search_from + pos;
        let prev_ok = abs == 0 || tag.as_bytes()[abs - 1].is_ascii_whitespace();
        let after = abs + name.len();
        if prev_ok && after < tag.len() {
            let rest = tag[after..].trim_start();
            if let Some(eq_rest) = rest.strip_prefix('=') {
                let val_rest = eq_rest.trim_start();
                if let Some(q) = val_rest.chars().next() {
                    if q == '"' || q == '\'' {
                        let inner = &val_rest[1..];
                        if let Some(end_q) = inner.find(q) {
                            return Some(&inner[..end_q]);
                        }
                    }
                }
            }
        }
        search_from = after;
    }
    None
}

fn attr_f32(tag: &str, name: &str, default_val: f32) -> f32 {
    extract_xml_attr(tag, name)
        .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
        .unwrap_or(default_val)
}

fn strip_xml_tags_and_unescape(s: &str) -> String {
    let mut raw = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        if ch == '<' {
            in_tag = true;
            continue;
        }
        if ch == '>' {
            in_tag = false;
            continue;
        }
        if !in_tag {
            raw.push(ch);
        }
    }
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub fn count_non_background_pixels(img: &RasterImage, bg: ColorRgba8, tolerance: u8) -> usize {
    let tol = tolerance as i32;
    img.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| {
            (px[0] as i32 - bg.r as i32).abs() > tol
                || (px[1] as i32 - bg.g as i32).abs() > tol
                || (px[2] as i32 - bg.b as i32).abs() > tol
                || (px[3] as i32 - bg.a as i32).abs() > tol
        })
        .count()
}

pub fn compute_ssim_luma_rgba(a: &RasterImage, b: &RasterImage) -> f64 {
    if a.width != b.width || a.height != b.height || a.rgba.is_empty() {
        return 0.0;
    }
    let n = (a.width as usize) * (a.height as usize);
    let n_f = n as f64;
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    for (pa, pb) in a
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
    {
        let lx = 0.299 * (pa[0] as f64) + 0.587 * (pa[1] as f64) + 0.114 * (pa[2] as f64);
        let ly = 0.299 * (pb[0] as f64) + 0.587 * (pb[1] as f64) + 0.114 * (pb[2] as f64);
        sum_x += lx;
        sum_y += ly;
    }
    let mu_x = sum_x / n_f;
    let mu_y = sum_y / n_f;
    let mut var_x = 0.0f64;
    let mut var_y = 0.0f64;
    let mut cov_xy = 0.0f64;
    for (pa, pb) in a
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
    {
        let lx = 0.299 * (pa[0] as f64) + 0.587 * (pa[1] as f64) + 0.114 * (pa[2] as f64);
        let ly = 0.299 * (pb[0] as f64) + 0.587 * (pb[1] as f64) + 0.114 * (pb[2] as f64);
        let dx = lx - mu_x;
        let dy = ly - mu_y;
        var_x += dx * dx;
        var_y += dy * dy;
        cov_xy += dx * dy;
    }
    let denom_n = (n_f - 1.0).max(1.0);
    var_x /= denom_n;
    var_y /= denom_n;
    cov_xy /= denom_n;

    let c1 = (0.01 * 255.0f64).powi(2);
    let c2 = (0.03 * 255.0f64).powi(2);
    let num = (2.0 * mu_x * mu_y + c1) * (2.0 * cov_xy + c2);
    let den = (mu_x * mu_x + mu_y * mu_y + c1) * (var_x + var_y + c2);
    if den <= 1.0e-12 {
        1.0
    } else {
        (num / den).clamp(-1.0, 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct VisualParityMetrics {
    pub width: u32,
    pub height: u32,
    pub mae_rgb: f64,
    pub rmse_rgb: f64,
    pub within16_pct: f64,
    pub exact_pct: f64,
    pub fg_within16_pct: f64,
    pub fg_mae_rgb: f64,
    pub ink_iou: f64,
    pub ref_ink_pixels: usize,
    pub gen_ink_pixels: usize,
    pub global_ssim: f64,
    pub window_ssim_8x8: f64,
    pub fg_window_ssim_8x8: f64,
}

pub fn resize_rgba_bilinear(src: &RasterImage, dst_w: u32, dst_h: u32) -> RasterImage {
    if src.width == dst_w && src.height == dst_h {
        return src.clone();
    }
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    let mut out = vec![255u8; (dw as usize) * (dh as usize) * 4];
    let sw = src.width.max(1) as f32;
    let sh = src.height.max(1) as f32;
    let sx_scale = sw / (dw as f32);
    let sy_scale = sh / (dh as f32);
    for y in 0..dh {
        let fy = ((y as f32) + 0.5) * sy_scale - 0.5;
        let y0 = (fy.floor() as i32).clamp(0, src.height as i32 - 1) as u32;
        let y1 = (y0 + 1).min(src.height - 1);
        let wy = (fy - (y0 as f32)).clamp(0.0, 1.0);
        for x in 0..dw {
            let fx = ((x as f32) + 0.5) * sx_scale - 0.5;
            let x0 = (fx.floor() as i32).clamp(0, src.width as i32 - 1) as u32;
            let x1 = (x0 + 1).min(src.width - 1);
            let wx = (fx - (x0 as f32)).clamp(0.0, 1.0);
            let p00 = src.pixel_rgba(x0, y0);
            let p10 = src.pixel_rgba(x1, y0);
            let p01 = src.pixel_rgba(x0, y1);
            let p11 = src.pixel_rgba(x1, y1);
            let idx = ((y * dw + x) as usize) * 4;
            let w00 = (1.0 - wx) * (1.0 - wy);
            let w10 = wx * (1.0 - wy);
            let w01 = (1.0 - wx) * wy;
            let w11 = wx * wy;
            let wa00 = w00 * (p00[3] as f32);
            let wa10 = w10 * (p10[3] as f32);
            let wa01 = w01 * (p01[3] as f32);
            let wa11 = w11 * (p11[3] as f32);
            let sum_a = wa00 + wa10 + wa01 + wa11;
            if sum_a <= 1.0e-5 {
                out[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let inv_a = 1.0 / sum_a;
                for c in 0..3 {
                    let premul = wa00 * (p00[c] as f32)
                        + wa10 * (p10[c] as f32)
                        + wa01 * (p01[c] as f32)
                        + wa11 * (p11[c] as f32);
                    out[idx + c] = (premul * inv_a).round().clamp(0.0, 255.0) as u8;
                }
                out[idx + 3] = sum_a.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    RasterImage::new_rgba(dw, dh, out).unwrap_or_else(|_| src.clone())
}

pub fn compute_visual_parity_metrics(
    generated: &RasterImage,
    reference: &RasterImage,
) -> VisualParityMetrics {
    let ref_aligned = if reference.width != generated.width || reference.height != generated.height
    {
        resize_rgba_bilinear(reference, generated.width, generated.height)
    } else {
        reference.clone()
    };
    let w = generated.width as usize;
    let h = generated.height as usize;
    let n = (w * h).max(1);

    let mut abs_sum = 0.0f64;
    let mut sq_sum = 0.0f64;
    let mut exact_cnt = 0usize;
    let mut within16_cnt = 0usize;
    let mut fg_union_cnt = 0usize;
    let mut fg_inter_cnt = 0usize;
    let mut fg_within16_cnt = 0usize;
    let mut fg_abs_sum = 0.0f64;
    let mut ref_ink_cnt = 0usize;
    let mut gen_ink_cnt = 0usize;

    let mut luma_g = vec![0.0f64; n];
    let mut luma_r = vec![0.0f64; n];

    for idx in 0..n {
        let base = idx * 4;
        let gp = &generated.rgba[base..base + 4];
        let rp = &ref_aligned.rgba[base..base + 4];
        let dr = (gp[0] as i32 - rp[0] as i32).abs();
        let dg = (gp[1] as i32 - rp[1] as i32).abs();
        let db = (gp[2] as i32 - rp[2] as i32).abs();
        let max_d = dr.max(dg).max(db);
        let mean_d = ((dr + dg + db) as f64) / 3.0;
        abs_sum += mean_d;
        sq_sum += ((dr * dr + dg * dg + db * db) as f64) / 3.0;
        if max_d == 0 {
            exact_cnt += 1;
        }
        if max_d <= 16 {
            within16_cnt += 1;
        }
        let lg = 0.299 * (gp[0] as f64) + 0.587 * (gp[1] as f64) + 0.114 * (gp[2] as f64);
        let lr = 0.299 * (rp[0] as f64) + 0.587 * (rp[1] as f64) + 0.114 * (rp[2] as f64);
        luma_g[idx] = lg;
        luma_r[idx] = lr;

        let g_ink = lg < 240.0;
        let r_ink = lr < 240.0;
        if r_ink {
            ref_ink_cnt += 1;
        }
        if g_ink {
            gen_ink_cnt += 1;
        }
        if g_ink || r_ink {
            fg_union_cnt += 1;
            fg_abs_sum += mean_d;
            if max_d <= 16 {
                fg_within16_cnt += 1;
            }
        }
        if g_ink && r_ink {
            fg_inter_cnt += 1;
        }
    }

    let c1 = (0.01 * 255.0f64).powi(2);
    let c2 = (0.03 * 255.0f64).powi(2);
    let mut win_sum = 0.0f64;
    let mut win_cnt = 0usize;
    let mut fg_win_sum = 0.0f64;
    let mut fg_win_cnt = 0usize;
    let mut wy = 0usize;
    while wy + 8 <= h {
        let mut wx = 0usize;
        while wx + 8 <= w {
            let mut sx = 0.0f64;
            let mut sy = 0.0f64;
            let mut has_fg = false;
            for dy in 0..8 {
                let row = (wy + dy) * w + wx;
                for dx in 0..8 {
                    let gx = luma_g[row + dx];
                    let ry = luma_r[row + dx];
                    sx += gx;
                    sy += ry;
                    if gx < 240.0 || ry < 240.0 {
                        has_fg = true;
                    }
                }
            }
            let mx = sx / 64.0;
            let my = sy / 64.0;
            let mut vx = 0.0f64;
            let mut vy = 0.0f64;
            let mut cov = 0.0f64;
            for dy in 0..8 {
                let row = (wy + dy) * w + wx;
                for dx in 0..8 {
                    let dxv = luma_g[row + dx] - mx;
                    let dyv = luma_r[row + dx] - my;
                    vx += dxv * dxv;
                    vy += dyv * dyv;
                    cov += dxv * dyv;
                }
            }
            vx /= 63.0;
            vy /= 63.0;
            cov /= 63.0;
            let num = (2.0 * mx * my + c1) * (2.0 * cov + c2);
            let den = (mx * mx + my * my + c1) * (vx + vy + c2);
            let ssim = if den <= 1.0e-12 {
                1.0
            } else {
                (num / den).clamp(-1.0, 1.0)
            };
            win_sum += ssim;
            win_cnt += 1;
            if has_fg {
                fg_win_sum += ssim;
                fg_win_cnt += 1;
            }
            wx += 8;
        }
        wy += 8;
    }

    VisualParityMetrics {
        width: generated.width,
        height: generated.height,
        mae_rgb: abs_sum / (n as f64),
        rmse_rgb: (sq_sum / (n as f64)).sqrt(),
        within16_pct: (within16_cnt as f64) * 100.0 / (n as f64),
        exact_pct: (exact_cnt as f64) * 100.0 / (n as f64),
        fg_within16_pct: if fg_union_cnt > 0 {
            (fg_within16_cnt as f64) * 100.0 / (fg_union_cnt as f64)
        } else {
            100.0
        },
        fg_mae_rgb: if fg_union_cnt > 0 {
            fg_abs_sum / (fg_union_cnt as f64)
        } else {
            0.0
        },
        ink_iou: if fg_union_cnt > 0 {
            (fg_inter_cnt as f64) / (fg_union_cnt as f64)
        } else {
            1.0
        },
        ref_ink_pixels: ref_ink_cnt,
        gen_ink_pixels: gen_ink_cnt,
        global_ssim: compute_ssim_luma_rgba(generated, &ref_aligned),
        window_ssim_8x8: if win_cnt > 0 {
            win_sum / (win_cnt as f64)
        } else {
            1.0
        },
        fg_window_ssim_8x8: if fg_win_cnt > 0 {
            fg_win_sum / (fg_win_cnt as f64)
        } else {
            1.0
        },
    }
}
