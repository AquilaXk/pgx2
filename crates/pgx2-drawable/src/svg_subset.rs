#![forbid(unsafe_code)]

//! Pure-Rust, [`SecurityBudget`]-bounded SVG vector subset parser for `TSD.ImageArchive.f23`.

use crate::bezier::{BezierPath, DrawableError, PointF32, RectF32};
use crate::node::{
    DrawableContent, DrawableNode, DrawableTransformSpec, DrawableWrapSpec, VectorPathSource,
};
use crate::path_ops::FillRule;
use crate::style::{
    ArrowheadKind, ColorRgba8, DashPattern, DrawableFill, DrawableGraphicStyle, DrawableStroke,
    LineCap, LineJoin,
};
use pgx2_contracts::SecurityBudget;
use pgx2_wire::ObjectId;

/// One flattened vector shape extracted from an inline SVG subset (`TSD.ImageArchive.f23`).
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct InlineSvgShape {
    pub path: BezierPath,
    pub fill: DrawableFill,
    pub fill_rule: FillRule,
    pub stroke: Option<DrawableStroke>,
    pub dash_phase_pt: f32,
    pub opacity: f32,
}

/// Parsed pure-Rust inline SVG subset document bounded by [`SecurityBudget`].
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct InlineSvgDocument {
    pub view_box: RectF32,
    pub shapes: Vec<InlineSvgShape>,
}

impl InlineSvgDocument {
    /// Converts all parsed vector shapes into [`DrawableNode`]s mapped into `target_frame`.
    pub fn to_drawable_nodes(
        &self,
        base_id: ObjectId,
        target_frame: RectF32,
        page_index: u32,
        z_order: u32,
    ) -> Vec<DrawableNode> {
        if !target_frame.is_valid()
            || target_frame.width() <= 0.0
            || target_frame.height() <= 0.0
            || self.shapes.is_empty()
        {
            return Vec::new();
        }
        let vb = if self.view_box.is_valid()
            && self.view_box.width() > 1.0e-4
            && self.view_box.height() > 1.0e-4
        {
            self.view_box
        } else {
            let mut acc = RectF32::EMPTY;
            for sh in &self.shapes {
                acc = acc.union(sh.path.exact_bounds());
            }
            if acc.is_valid() && acc.width() > 1.0e-4 && acc.height() > 1.0e-4 {
                acc
            } else {
                RectF32::from_xywh(0.0, 0.0, target_frame.width(), target_frame.height())
            }
        };
        let sx = target_frame.width() / vb.width();
        let sy = target_frame.height() / vb.height();
        let stroke_scale = (sx * sy).abs().sqrt().max(0.01);

        let mut out = Vec::with_capacity(self.shapes.len());
        for (idx, sh) in self.shapes.iter().enumerate() {
            let mapped_path = sh
                .path
                .map_points(|p| PointF32::new((p.x - vb.min_x) * sx, (p.y - vb.min_y) * sy))
                .with_natural_size(target_frame.width(), target_frame.height());
            let stroke = sh.stroke.as_ref().map(|st| {
                let mut cloned = st.clone();
                cloned.width_pt = (cloned.width_pt * stroke_scale).max(0.1);
                cloned
            });
            let mut node = DrawableNode::new(
                ObjectId(base_id.0.wrapping_mul(131).wrapping_add((idx as u64) + 1)),
                DrawableTransformSpec::from_xywh(
                    target_frame.min_x,
                    target_frame.min_y,
                    target_frame.width(),
                    target_frame.height(),
                ),
                DrawableContent::VectorShape {
                    path_source: VectorPathSource::CustomBezier {
                        path: mapped_path,
                        fill_rule: sh.fill_rule,
                    },
                    text_caption: String::new(),
                },
            )
            .with_page_and_z(page_index, z_order)
            .with_wrap(DrawableWrapSpec::none_overlay())
            .with_style(DrawableGraphicStyle {
                fill: sh.fill.clone(),
                stroke,
                opacity: sh.opacity.clamp(0.0, 1.0),
                shadow: None,
                reflection: None,
                text_inset_ltrb_pt: [0.0; 4],
            });
            node.ext.dash_phase_pt = sh.dash_phase_pt * stroke_scale;
            out.push(node);
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
struct SvgAffine {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl SvgAffine {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    #[inline]
    fn multiply(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            e: self.a * rhs.e + self.c * rhs.f + self.e,
            f: self.b * rhs.e + self.d * rhs.f + self.f,
        }
    }

    #[inline]
    fn apply(self, p: PointF32) -> PointF32 {
        PointF32::new(
            self.a * p.x + self.c * p.y + self.e,
            self.b * p.x + self.d * p.y + self.f,
        )
    }

    #[inline]
    fn avg_scale(self) -> f32 {
        let det = (self.a * self.d - self.b * self.c).abs();
        if det.is_finite() && det > 1.0e-8 {
            det.sqrt()
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone)]
struct SvgPaintState {
    transform: SvgAffine,
    fill: Option<ColorRgba8>,
    fill_opacity: f32,
    fill_rule: FillRule,
    stroke: Option<ColorRgba8>,
    stroke_width: f32,
    stroke_opacity: f32,
    stroke_cap: LineCap,
    stroke_join: LineJoin,
    stroke_miter: f32,
    stroke_dash: DashPattern,
    stroke_dash_offset: f32,
    opacity: f32,
    current_color: ColorRgba8,
    hidden: bool,
    in_defs: bool,
}

impl Default for SvgPaintState {
    fn default() -> Self {
        Self {
            transform: SvgAffine::IDENTITY,
            fill: Some(ColorRgba8::BLACK),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            stroke: None,
            stroke_width: 1.0,
            stroke_opacity: 1.0,
            stroke_cap: LineCap::Butt,
            stroke_join: LineJoin::Miter,
            stroke_miter: 4.0,
            stroke_dash: DashPattern::Solid,
            stroke_dash_offset: 0.0,
            opacity: 1.0,
            current_color: ColorRgba8::BLACK,
            hidden: false,
            in_defs: false,
        }
    }
}

/// Parses a `SecurityBudget`-bounded pure-Rust SVG vector subset from UTF-8 XML bytes.
///
/// Rejects DTD/entity declarations, non-predefined entity references, excessive nesting depth,
/// oversized inputs, and excessive element/path-verb counts fail-closed.
#[doc(hidden)]
pub fn parse_svg_subset(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<InlineSvgDocument, DrawableError> {
    if budget.validate().is_err() {
        return Err(DrawableError::InvalidDimensions);
    }
    let max_bytes = budget.max_entry_bytes().min(4 * 1024 * 1024);
    if bytes.is_empty() || bytes.len() > max_bytes {
        return Err(DrawableError::SyntaxError {
            offset: 0,
            message: "inline SVG byte size out of security budget",
        });
    }
    let text = std::str::from_utf8(bytes).map_err(|_| DrawableError::SyntaxError {
        offset: 0,
        message: "inline SVG is not valid UTF-8",
    })?;
    let upper_check = text.as_bytes();
    if contains_ascii_ci(upper_check, b"<!doctype") || contains_ascii_ci(upper_check, b"<!entity") {
        return Err(DrawableError::SyntaxError {
            offset: 0,
            message: "DTD and ENTITY declarations are forbidden in inline SVG",
        });
    }

    let max_depth = budget.max_xml_depth().clamp(1, 64);
    let max_nodes = budget.max_xml_nodes().clamp(1, 4_096);
    let max_attrs = budget.max_xml_attributes_per_node().clamp(1, 128);
    let max_verbs = budget.max_raster_path_segments().clamp(1, 65_536);

    let mut cursor = 0usize;
    let len = text.len();
    let mut stack: Vec<(String, SvgPaintState)> = Vec::new();
    let mut node_count = 0usize;
    let mut verb_count = 0usize;
    let mut saw_svg_root = false;
    let mut view_box = RectF32::EMPTY;
    let mut root_w: Option<f32> = None;
    let mut root_h: Option<f32> = None;
    let mut shapes: Vec<InlineSvgShape> = Vec::new();

    while cursor < len {
        let Some(lt_rel) = text[cursor..].find('<') else {
            break;
        };
        cursor += lt_rel;
        let rest = &text[cursor..];
        if rest.starts_with("<!--") {
            if let Some(end_rel) = rest.find("-->") {
                cursor += end_rel + 3;
                continue;
            }
            return Err(DrawableError::SyntaxError {
                offset: cursor,
                message: "unterminated XML comment in inline SVG",
            });
        }
        if rest.starts_with("<?") {
            if let Some(end_rel) = rest.find("?>") {
                cursor += end_rel + 2;
                continue;
            }
            return Err(DrawableError::SyntaxError {
                offset: cursor,
                message: "unterminated processing instruction in inline SVG",
            });
        }
        if rest.starts_with("<![CDATA[") {
            if let Some(end_rel) = rest.find("]]>") {
                cursor += end_rel + 3;
                continue;
            }
            return Err(DrawableError::SyntaxError {
                offset: cursor,
                message: "unterminated CDATA section in inline SVG",
            });
        }
        if rest.starts_with("<!") {
            return Err(DrawableError::SyntaxError {
                offset: cursor,
                message: "disallowed XML declaration in inline SVG",
            });
        }
        if rest.starts_with("</") {
            let Some(gt_rel) = rest.find('>') else {
                return Err(DrawableError::SyntaxError {
                    offset: cursor,
                    message: "unterminated closing tag in inline SVG",
                });
            };
            let close_name = rest[2..gt_rel].trim();
            let close_local = strip_xml_prefix(close_name);
            if let Some((open_name, _)) = stack.pop() {
                if !open_name.eq_ignore_ascii_case(close_local) {
                    return Err(DrawableError::SyntaxError {
                        offset: cursor,
                        message: "mismatched closing tag in inline SVG",
                    });
                }
            } else {
                return Err(DrawableError::SyntaxError {
                    offset: cursor,
                    message: "unexpected closing tag in inline SVG",
                });
            }
            cursor += gt_rel + 1;
            continue;
        }

        let (tag_name_raw, attrs, self_closing, next_cursor) =
            parse_open_tag(text, cursor, max_attrs)?;
        cursor = next_cursor;

        node_count += 1;
        if node_count > max_nodes {
            return Err(DrawableError::SyntaxError {
                offset: cursor,
                message: "inline SVG node count exceeds security budget",
            });
        }
        if !self_closing && stack.len() + 1 > max_depth {
            return Err(DrawableError::MaxGroupDepthExceeded {
                depth: (stack.len() + 1) as u32,
                max_depth: max_depth as u32,
            });
        }

        let tag_local = strip_xml_prefix(&tag_name_raw).to_ascii_lowercase();
        let parent_state = stack.last().map(|(_, st)| st.clone()).unwrap_or_default();
        let mut state = parent_state;
        apply_attributes_to_state(&attrs, &mut state);

        if tag_local == "svg" {
            saw_svg_root = true;
            if let Some(vb_str) = find_attr(&attrs, "viewbox") {
                if let Some(r) = parse_view_box(vb_str) {
                    view_box = r;
                }
            }
            if let Some(w_str) = find_attr(&attrs, "width") {
                root_w = parse_svg_length(w_str).filter(|&v| v > 0.0);
            }
            if let Some(h_str) = find_attr(&attrs, "height") {
                root_h = parse_svg_length(h_str).filter(|&v| v > 0.0);
            }
        } else if matches!(
            tag_local.as_str(),
            "defs"
                | "clippath"
                | "mask"
                | "style"
                | "title"
                | "desc"
                | "metadata"
                | "lineargradient"
                | "radialgradient"
                | "pattern"
                | "filter"
        ) {
            state.in_defs = true;
        }

        if !state.in_defs && !state.hidden {
            if let Some(raw_path) = build_primitive_path(&tag_local, &attrs)? {
                let transformed = raw_path.map_points(|p| state.transform.apply(p));
                verb_count = verb_count.saturating_add(transformed.verb_count());
                if verb_count > max_verbs {
                    return Err(DrawableError::SyntaxError {
                        offset: cursor,
                        message: "inline SVG path verb count exceeds security budget",
                    });
                }
                let fill = match state.fill {
                    Some(c) => {
                        let a = ((c.a as f32) * state.fill_opacity.clamp(0.0, 1.0))
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        if a == 0 {
                            DrawableFill::None
                        } else {
                            DrawableFill::Solid(c.with_alpha(a))
                        }
                    }
                    None => DrawableFill::None,
                };
                let xf_scale = state.transform.avg_scale();
                let stroke = state.stroke.and_then(|c| {
                    let w = state.stroke_width * xf_scale;
                    let a = ((c.a as f32) * state.stroke_opacity.clamp(0.0, 1.0))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    if w <= 0.0 || a == 0 {
                        return None;
                    }
                    Some(DrawableStroke {
                        color: c.with_alpha(a),
                        width_pt: w,
                        cap: state.stroke_cap,
                        join: state.stroke_join,
                        miter_limit: state.stroke_miter,
                        dash: state.stroke_dash.clone(),
                        start_arrow: ArrowheadKind::None,
                        end_arrow: ArrowheadKind::None,
                        arrow_scale: 1.0,
                    })
                });
                if fill != DrawableFill::None || stroke.is_some() {
                    shapes.push(InlineSvgShape {
                        path: transformed,
                        fill,
                        fill_rule: state.fill_rule,
                        stroke,
                        dash_phase_pt: state.stroke_dash_offset * xf_scale,
                        opacity: state.opacity.clamp(0.0, 1.0),
                    });
                }
            }
        }

        if !self_closing {
            stack.push((tag_local, state));
        }
    }

    if !saw_svg_root {
        return Err(DrawableError::SyntaxError {
            offset: 0,
            message: "missing <svg> root element in inline SVG",
        });
    }
    if !stack.is_empty() {
        return Err(DrawableError::SyntaxError {
            offset: len,
            message: "unclosed element in inline SVG",
        });
    }

    if !view_box.is_valid() || view_box.width() <= 1.0e-4 || view_box.height() <= 1.0e-4 {
        if let (Some(w), Some(h)) = (root_w, root_h) {
            view_box = RectF32::from_xywh(0.0, 0.0, w, h);
        } else {
            let mut acc = RectF32::EMPTY;
            for sh in &shapes {
                acc = acc.union(sh.path.exact_bounds());
            }
            view_box = if acc.is_valid() && acc.width() > 1.0e-4 && acc.height() > 1.0e-4 {
                acc
            } else {
                RectF32::from_xywh(0.0, 0.0, 100.0, 100.0)
            };
        }
    }

    Ok(InlineSvgDocument { view_box, shapes })
}

fn contains_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() || haystack.len() < needle_lower.len() {
        return false;
    }
    haystack.windows(needle_lower.len()).any(|w| {
        w.iter()
            .zip(needle_lower.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    })
}

fn strip_xml_prefix(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

type ParsedOpenTag = (String, Vec<(String, String)>, bool, usize);

fn parse_open_tag(
    text: &str,
    start: usize,
    max_attrs: usize,
) -> Result<ParsedOpenTag, DrawableError> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = start + 1;
    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let name_start = i;
    while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    if i == name_start {
        return Err(DrawableError::SyntaxError {
            offset: start,
            message: "empty XML tag name in inline SVG",
        });
    }
    let tag_name = text[name_start..i].to_string();
    let mut attrs = Vec::new();
    let mut self_closing = false;

    loop {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            return Err(DrawableError::SyntaxError {
                offset: start,
                message: "unterminated opening tag in inline SVG",
            });
        }
        if bytes[i] == b'>' {
            i += 1;
            break;
        }
        if bytes[i] == b'/' {
            if i + 1 < len && bytes[i + 1] == b'>' {
                self_closing = true;
                i += 2;
                break;
            }
            return Err(DrawableError::SyntaxError {
                offset: i,
                message: "unexpected '/' in SVG tag",
            });
        }

        let k_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if i == k_start {
            return Err(DrawableError::SyntaxError {
                offset: i,
                message: "malformed attribute name in inline SVG",
            });
        }
        let key = text[k_start..i].to_ascii_lowercase();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            return Err(DrawableError::SyntaxError {
                offset: i,
                message: "expected '=' after attribute name in inline SVG",
            });
        }
        i += 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || (bytes[i] != b'"' && bytes[i] != b'\'') {
            return Err(DrawableError::SyntaxError {
                offset: i,
                message: "expected quoted attribute value in inline SVG",
            });
        }
        let quote = bytes[i];
        i += 1;
        let v_start = i;
        while i < len && bytes[i] != quote {
            i += 1;
        }
        if i >= len {
            return Err(DrawableError::SyntaxError {
                offset: v_start,
                message: "unterminated attribute quote in inline SVG",
            });
        }
        let raw_val = &text[v_start..i];
        let val = decode_safe_xml_entities(raw_val, v_start)?;
        i += 1;

        if attrs.len() >= max_attrs {
            return Err(DrawableError::SyntaxError {
                offset: i,
                message: "inline SVG attribute count exceeds security budget",
            });
        }
        attrs.push((key, val));
    }

    Ok((tag_name, attrs, self_closing, i))
}

fn decode_safe_xml_entities(raw: &str, base_offset: usize) -> Result<String, DrawableError> {
    if !raw.contains('&') {
        return Ok(raw.to_string());
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            return Err(DrawableError::SyntaxError {
                offset: base_offset + amp,
                message: "unterminated XML entity in inline SVG",
            });
        };
        let ent = &after[..semi];
        match ent {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            num if num.starts_with('#') => {
                let code =
                    if let Some(hex) = num.strip_prefix("#x").or_else(|| num.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        num[1..].parse::<u32>().ok()
                    };
                let Some(ch) = code.and_then(char::from_u32) else {
                    return Err(DrawableError::SyntaxError {
                        offset: base_offset + amp,
                        message: "invalid numeric XML entity in inline SVG",
                    });
                };
                out.push(ch);
            }
            _ => {
                return Err(DrawableError::SyntaxError {
                    offset: base_offset + amp,
                    message: "custom XML entity reference rejected in inline SVG",
                });
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn find_attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn apply_attributes_to_state(attrs: &[(String, String)], state: &mut SvgPaintState) {
    if let Some(c_str) = find_attr(attrs, "color") {
        if let Some(Some(c)) = parse_svg_color(c_str, state.current_color) {
            state.current_color = c;
        }
    }
    for (k, v) in attrs {
        apply_single_style_prop(k, v, state);
    }
    if let Some(style_str) = find_attr(attrs, "style") {
        for decl in style_str.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                apply_single_style_prop(&key, val, state);
            }
        }
    }
    if let Some(tf) = find_attr(attrs, "transform") {
        if let Some(m) = parse_svg_transform_list(tf) {
            state.transform = state.transform.multiply(m);
        }
    }
}

fn apply_single_style_prop(key: &str, val: &str, state: &mut SvgPaintState) {
    let trimmed = val.trim();
    match key {
        "display" => {
            if trimmed.eq_ignore_ascii_case("none") {
                state.hidden = true;
            }
        }
        "visibility" => {
            if trimmed.eq_ignore_ascii_case("hidden") || trimmed.eq_ignore_ascii_case("collapse") {
                state.hidden = true;
            } else if trimmed.eq_ignore_ascii_case("visible") {
                state.hidden = false;
            }
        }
        "opacity" => {
            if let Ok(v) = trimmed.parse::<f32>() {
                if v.is_finite() {
                    state.opacity = (state.opacity * v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                }
            }
        }
        "fill" => {
            if let Some(opt_c) = parse_svg_color(trimmed, state.current_color) {
                state.fill = opt_c;
            }
        }
        "fill-opacity" => {
            if let Ok(v) = trimmed.parse::<f32>() {
                if v.is_finite() {
                    state.fill_opacity = v.clamp(0.0, 1.0);
                }
            }
        }
        "fill-rule" => {
            if trimmed.eq_ignore_ascii_case("evenodd") {
                state.fill_rule = FillRule::EvenOdd;
            } else if trimmed.eq_ignore_ascii_case("nonzero") {
                state.fill_rule = FillRule::NonZero;
            }
        }
        "stroke" => {
            if let Some(opt_c) = parse_svg_color(trimmed, state.current_color) {
                state.stroke = opt_c;
            }
        }
        "stroke-width" => {
            if let Some(w) = parse_svg_length(trimmed) {
                if w >= 0.0 {
                    state.stroke_width = w;
                }
            }
        }
        "stroke-opacity" => {
            if let Ok(v) = trimmed.parse::<f32>() {
                if v.is_finite() {
                    state.stroke_opacity = v.clamp(0.0, 1.0);
                }
            }
        }
        "stroke-linecap" => {
            if trimmed.eq_ignore_ascii_case("round") {
                state.stroke_cap = LineCap::Round;
            } else if trimmed.eq_ignore_ascii_case("square") {
                state.stroke_cap = LineCap::Square;
            } else if trimmed.eq_ignore_ascii_case("butt") {
                state.stroke_cap = LineCap::Butt;
            }
        }
        "stroke-linejoin" => {
            if trimmed.eq_ignore_ascii_case("round") {
                state.stroke_join = LineJoin::Round;
            } else if trimmed.eq_ignore_ascii_case("bevel") {
                state.stroke_join = LineJoin::Bevel;
            } else if trimmed.eq_ignore_ascii_case("miter") {
                state.stroke_join = LineJoin::Miter;
            }
        }
        "stroke-miterlimit" => {
            if let Ok(v) = trimmed.parse::<f32>() {
                if v.is_finite() && v >= 1.0 {
                    state.stroke_miter = v;
                }
            }
        }
        "stroke-dasharray" => {
            if trimmed.eq_ignore_ascii_case("none") {
                state.stroke_dash = DashPattern::Solid;
            } else {
                let nums = parse_number_list(trimmed);
                if !nums.is_empty() && nums.iter().any(|&v| v > 0.0) {
                    let norm = state.stroke_width.max(0.75);
                    let scaled = nums.into_iter().map(|v| (v.max(0.0)) / norm).collect();
                    state.stroke_dash = DashPattern::Custom(scaled);
                }
            }
        }
        "stroke-dashoffset" => {
            if let Some(v) = parse_svg_length(trimmed) {
                state.stroke_dash_offset = v;
            }
        }
        _ => {}
    }
}

fn build_primitive_path(
    tag: &str,
    attrs: &[(String, String)],
) -> Result<Option<BezierPath>, DrawableError> {
    match tag {
        "path" => {
            let Some(d) = find_attr(attrs, "d") else {
                return Ok(None);
            };
            if d.trim().is_empty() {
                return Ok(None);
            }
            let p = BezierPath::parse_svg_d(d)?;
            Ok((!p.is_empty()).then_some(p))
        }
        "rect" => {
            let x = find_attr(attrs, "x")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let y = find_attr(attrs, "y")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let w = find_attr(attrs, "width")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let h = find_attr(attrs, "height")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            if w <= 0.0 || h <= 0.0 {
                return Ok(None);
            }
            let rx = find_attr(attrs, "rx").and_then(parse_svg_length);
            let ry = find_attr(attrs, "ry").and_then(parse_svg_length);
            let r = rx.or(ry).unwrap_or(0.0).max(0.0);
            let rect = RectF32::from_xywh(x, y, w, h);
            let path = if r > 1.0e-4 {
                BezierPath::rounded_rect(rect, r)
            } else {
                BezierPath::rect(rect)
            };
            Ok(Some(path))
        }
        "circle" => {
            let cx = find_attr(attrs, "cx")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let cy = find_attr(attrs, "cy")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let r = find_attr(attrs, "r")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            if r <= 0.0 {
                return Ok(None);
            }
            Ok(Some(BezierPath::circle(PointF32::new(cx, cy), r)))
        }
        "ellipse" => {
            let cx = find_attr(attrs, "cx")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let cy = find_attr(attrs, "cy")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let rx = find_attr(attrs, "rx")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let ry = find_attr(attrs, "ry")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            if rx <= 0.0 || ry <= 0.0 {
                return Ok(None);
            }
            Ok(Some(BezierPath::ellipse(RectF32::from_xywh(
                cx - rx,
                cy - ry,
                2.0 * rx,
                2.0 * ry,
            ))))
        }
        "line" => {
            let x1 = find_attr(attrs, "x1")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let y1 = find_attr(attrs, "y1")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let x2 = find_attr(attrs, "x2")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let y2 = find_attr(attrs, "y2")
                .and_then(parse_svg_length)
                .unwrap_or(0.0);
            let mut p = BezierPath::with_capacity(2);
            p.move_to(x1, y1).line_to(x2, y2);
            Ok(Some(p))
        }
        "polyline" | "polygon" => {
            let Some(pts_str) = find_attr(attrs, "points") else {
                return Ok(None);
            };
            let nums = parse_number_list(pts_str);
            if nums.len() < 4 {
                return Ok(None);
            }
            let pts: Vec<PointF32> = nums
                .as_chunks::<2>()
                .0
                .iter()
                .map(|ch| PointF32::new(ch[0], ch[1]))
                .collect();
            Ok(Some(BezierPath::from_polyline(&pts, tag == "polygon")))
        }
        _ => Ok(None),
    }
}

fn parse_view_box(s: &str) -> Option<RectF32> {
    let nums = parse_number_list(s);
    if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
        Some(RectF32::from_xywh(nums[0], nums[1], nums[2], nums[3]))
    } else {
        None
    }
}

fn parse_svg_length(s: &str) -> Option<f32> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.ends_with('%') {
        return None;
    }
    let (num_str, factor) = if let Some(n) = trimmed.strip_suffix("px") {
        (n, 1.0f32)
    } else if let Some(n) = trimmed.strip_suffix("pt") {
        (n, 1.0f32)
    } else if let Some(n) = trimmed.strip_suffix("in") {
        (n, 72.0f32)
    } else if let Some(n) = trimmed.strip_suffix("cm") {
        (n, 72.0 / 2.54)
    } else if let Some(n) = trimmed.strip_suffix("mm") {
        (n, 72.0 / 25.4)
    } else {
        (trimmed, 1.0f32)
    };
    let v = num_str.trim().parse::<f32>().ok()?;
    let res = v * factor;
    res.is_finite().then_some(res)
}

fn parse_number_list(s: &str) -> Vec<f32> {
    let mut out = Vec::new();
    for tok in s.split(|c: char| c.is_ascii_whitespace() || c == ',') {
        if tok.is_empty() {
            continue;
        }
        if let Ok(v) = tok.parse::<f32>() {
            if v.is_finite() {
                out.push(v);
            }
        }
    }
    out
}

fn parse_svg_transform_list(s: &str) -> Option<SvgAffine> {
    let mut cur = SvgAffine::IDENTITY;
    let mut any = false;
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some(open) = rest.find('(') else {
            break;
        };
        let fn_name = rest[..open]
            .trim()
            .trim_start_matches(',')
            .trim()
            .to_ascii_lowercase();
        let after = &rest[open + 1..];
        let Some(close) = after.find(')') else {
            break;
        };
        let args = parse_number_list(&after[..close]);
        let next_m = match fn_name.as_str() {
            "translate" if !args.is_empty() => Some(SvgAffine {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: args[0],
                f: args.get(1).copied().unwrap_or(0.0),
            }),
            "scale" if !args.is_empty() => {
                let sx = args[0];
                let sy = args.get(1).copied().unwrap_or(sx);
                Some(SvgAffine {
                    a: sx,
                    b: 0.0,
                    c: 0.0,
                    d: sy,
                    e: 0.0,
                    f: 0.0,
                })
            }
            "rotate" if !args.is_empty() => {
                let (sin_a, cos_a) = args[0].to_radians().sin_cos();
                let rot = SvgAffine {
                    a: cos_a,
                    b: sin_a,
                    c: -sin_a,
                    d: cos_a,
                    e: 0.0,
                    f: 0.0,
                };
                if args.len() >= 3 {
                    let cx = args[1];
                    let cy = args[2];
                    let t1 = SvgAffine {
                        e: cx,
                        f: cy,
                        ..SvgAffine::IDENTITY
                    };
                    let t2 = SvgAffine {
                        e: -cx,
                        f: -cy,
                        ..SvgAffine::IDENTITY
                    };
                    Some(t1.multiply(rot).multiply(t2))
                } else {
                    Some(rot)
                }
            }
            "skewx" if !args.is_empty() => Some(SvgAffine {
                a: 1.0,
                b: 0.0,
                c: args[0].to_radians().tan(),
                d: 1.0,
                e: 0.0,
                f: 0.0,
            }),
            "skewy" if !args.is_empty() => Some(SvgAffine {
                a: 1.0,
                b: args[0].to_radians().tan(),
                c: 0.0,
                d: 1.0,
                e: 0.0,
                f: 0.0,
            }),
            "matrix" if args.len() >= 6 => Some(SvgAffine {
                a: args[0],
                b: args[1],
                c: args[2],
                d: args[3],
                e: args[4],
                f: args[5],
            }),
            _ => None,
        };
        if let Some(m) = next_m {
            cur = cur.multiply(m);
            any = true;
        }
        rest = after[close + 1..].trim();
    }
    any.then_some(cur)
}

fn parse_svg_color(raw: &str, current_color: ColorRgba8) -> Option<Option<ColorRgba8>> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower == "none" || lower == "transparent" {
        return Some(None);
    }
    if lower == "currentcolor" {
        return Some(Some(current_color));
    }
    if let Some(hex) = lower.strip_prefix('#') {
        if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            return Some(Some(ColorRgba8::rgb(r * 17, g * 17, b * 17)));
        }
        if hex.len() == 4 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            let a = u8::from_str_radix(&hex[3..4], 16).ok()?;
            return Some(Some(ColorRgba8::rgba(r * 17, g * 17, b * 17, a * 17)));
        }
        return ColorRgba8::from_hex(&lower).map(Some);
    }
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let nums = parse_number_list(inner);
        if nums.len() >= 3 {
            return Some(Some(ColorRgba8::rgb(
                nums[0].round().clamp(0.0, 255.0) as u8,
                nums[1].round().clamp(0.0, 255.0) as u8,
                nums[2].round().clamp(0.0, 255.0) as u8,
            )));
        }
    }
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let nums = parse_number_list(inner);
        if nums.len() >= 4 {
            let a = if nums[3] <= 1.0 {
                (nums[3].clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                nums[3].round().clamp(0.0, 255.0) as u8
            };
            return Some(Some(ColorRgba8::rgba(
                nums[0].round().clamp(0.0, 255.0) as u8,
                nums[1].round().clamp(0.0, 255.0) as u8,
                nums[2].round().clamp(0.0, 255.0) as u8,
                a,
            )));
        }
    }
    let named = match lower.as_str() {
        "black" => ColorRgba8::rgb(0, 0, 0),
        "white" => ColorRgba8::rgb(255, 255, 255),
        "red" => ColorRgba8::rgb(255, 0, 0),
        "green" => ColorRgba8::rgb(0, 128, 0),
        "lime" => ColorRgba8::rgb(0, 255, 0),
        "blue" => ColorRgba8::rgb(0, 0, 255),
        "yellow" => ColorRgba8::rgb(255, 255, 0),
        "cyan" | "aqua" => ColorRgba8::rgb(0, 255, 255),
        "magenta" | "fuchsia" => ColorRgba8::rgb(255, 0, 255),
        "gray" | "grey" => ColorRgba8::rgb(128, 128, 128),
        "silver" => ColorRgba8::rgb(192, 192, 192),
        "maroon" => ColorRgba8::rgb(128, 0, 0),
        "olive" => ColorRgba8::rgb(128, 128, 0),
        "navy" => ColorRgba8::rgb(0, 0, 128),
        "purple" => ColorRgba8::rgb(128, 0, 128),
        "teal" => ColorRgba8::rgb(0, 128, 128),
        "orange" => ColorRgba8::rgb(255, 165, 0),
        _ => return None,
    };
    Some(Some(named))
}
