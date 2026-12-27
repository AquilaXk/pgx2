#![forbid(unsafe_code)]

use crate::font_cmap::{
    PdfEncodedSpan, PdfFontTable, PdfTjItem, StyledPdfSpan, SYNTHETIC_BOLD_STROKE_EM,
};
use pgx2_drawable::{
    BezierPath, ColorRgba8, DashPattern, FillRule, LineCap, LineJoin, PathVerb, KAPPA_CIRCLE_CUBIC,
};
use std::fmt::Write as _;

#[derive(Debug, Clone)]
pub struct PdfContentStream {
    pub page_height_pt: f32,
    buf: String,
}

impl PdfContentStream {
    pub fn new(page_height_pt: f32) -> Self {
        Self {
            page_height_pt: page_height_pt.max(1.0),
            buf: String::with_capacity(8192),
        }
    }

    #[inline]
    pub fn map_y(&self, y_topdown_pt: f32) -> f32 {
        self.page_height_pt - y_topdown_pt
    }

    #[inline]
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf.into_bytes()
    }

    #[inline]
    pub fn save_state(&mut self) {
        self.buf.push_str("q\n");
    }

    #[inline]
    pub fn restore_state(&mut self) {
        self.buf.push_str("Q\n");
    }

    pub fn set_ext_gstate(&mut self, gs_name: &str) {
        let _ = writeln!(self.buf, "/{} gs", gs_name);
    }

    /// Concatenates a 2D affine matrix onto the current PDF graphics transformation matrix.
    pub(crate) fn concat_matrix(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        let _ = writeln!(
            self.buf,
            "{:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm",
            a, b, c, d, e, f
        );
    }

    pub fn set_fill_color(&mut self, c: ColorRgba8) {
        let _ = writeln!(
            self.buf,
            "{:.3} {:.3} {:.3} rg",
            (c.r as f32) / 255.0,
            (c.g as f32) / 255.0,
            (c.b as f32) / 255.0
        );
    }

    pub fn set_stroke_color(&mut self, c: ColorRgba8) {
        let _ = writeln!(
            self.buf,
            "{:.3} {:.3} {:.3} RG",
            (c.r as f32) / 255.0,
            (c.g as f32) / 255.0,
            (c.b as f32) / 255.0
        );
    }

    pub fn set_line_width(&mut self, w_pt: f32) {
        let _ = writeln!(self.buf, "{:.3} w", w_pt.max(0.1));
    }

    pub fn set_line_cap(&mut self, cap: LineCap) {
        let code = match cap {
            LineCap::Butt => 0,
            LineCap::Round => 1,
            LineCap::Square => 2,
        };
        let _ = writeln!(self.buf, "{} J", code);
    }

    pub fn set_line_join(&mut self, join: LineJoin) {
        let code = match join {
            LineJoin::Miter => 0,
            LineJoin::Round => 1,
            LineJoin::Bevel => 2,
        };
        let _ = writeln!(self.buf, "{} j", code);
    }

    pub fn set_miter_limit(&mut self, limit: f32) {
        let _ = writeln!(self.buf, "{:.2} M", limit.max(1.0));
    }

    pub fn set_dash(&mut self, segs_pt: &[f32]) {
        if segs_pt.is_empty() {
            self.buf.push_str("[] 0 d\n");
            return;
        }
        self.buf.push('[');
        for (i, &s) in segs_pt.iter().enumerate() {
            if i > 0 {
                self.buf.push(' ');
            }
            let _ = write!(self.buf, "{:.2}", s.max(0.2));
        }
        self.buf.push_str("] 0 d\n");
    }

    pub fn move_to(&mut self, x: f32, y_top: f32) {
        let y = self.map_y(y_top);
        let _ = writeln!(self.buf, "{:.3} {:.3} m", x, y);
    }

    pub fn line_to(&mut self, x: f32, y_top: f32) {
        let y = self.map_y(y_top);
        let _ = writeln!(self.buf, "{:.3} {:.3} l", x, y);
    }

    pub fn cubic_to(&mut self, c1x: f32, c1y_top: f32, c2x: f32, c2y_top: f32, x: f32, y_top: f32) {
        let _ = writeln!(
            self.buf,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            c1x,
            self.map_y(c1y_top),
            c2x,
            self.map_y(c2y_top),
            x,
            self.map_y(y_top)
        );
    }

    pub fn quad_to(
        &mut self,
        prev_x: f32,
        prev_y_top: f32,
        cx: f32,
        cy_top: f32,
        x: f32,
        y_top: f32,
    ) {
        let c1x = prev_x + (2.0 / 3.0) * (cx - prev_x);
        let c1y = prev_y_top + (2.0 / 3.0) * (cy_top - prev_y_top);
        let c2x = x + (2.0 / 3.0) * (cx - x);
        let c2y = y_top + (2.0 / 3.0) * (cy_top - y_top);
        self.cubic_to(c1x, c1y, c2x, c2y, x, y_top);
    }

    #[inline]
    pub fn close_path(&mut self) {
        self.buf.push_str("h\n");
    }

    pub fn rect_topdown(&mut self, x: f32, y_top: f32, w: f32, h: f32) {
        let y_bot = self.map_y(y_top + h);
        let _ = writeln!(self.buf, "{:.3} {:.3} {:.3} {:.3} re", x, y_bot, w, h);
    }

    pub fn rounded_rect_topdown(&mut self, x: f32, y_top: f32, w: f32, h: f32, radius: f32) {
        let r = radius.clamp(0.0, 0.5 * w.min(h));
        if r <= 0.05 {
            self.rect_topdown(x, y_top, w, h);
            return;
        }
        let k = r * KAPPA_CIRCLE_CUBIC;
        let x0 = x;
        let y0 = y_top;
        let x1 = x + w;
        let y1 = y_top + h;

        self.move_to(x0 + r, y0);
        self.line_to(x1 - r, y0);
        self.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
        self.line_to(x1, y1 - r);
        self.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
        self.line_to(x0 + r, y1);
        self.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
        self.line_to(x0, y0 + r);
        self.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
        self.close_path();
    }

    pub fn ellipse_topdown(&mut self, cx: f32, cy_top: f32, rx: f32, ry: f32) {
        if rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let kx = rx * KAPPA_CIRCLE_CUBIC;
        let ky = ry * KAPPA_CIRCLE_CUBIC;
        self.move_to(cx, cy_top - ry);
        self.cubic_to(cx + kx, cy_top - ry, cx + rx, cy_top - ky, cx + rx, cy_top);
        self.cubic_to(cx + rx, cy_top + ky, cx + kx, cy_top + ry, cx, cy_top + ry);
        self.cubic_to(cx - kx, cy_top + ry, cx - rx, cy_top + ky, cx - rx, cy_top);
        self.cubic_to(cx - rx, cy_top - ky, cx - kx, cy_top - ry, cx, cy_top - ry);
        self.close_path();
    }

    pub fn append_bezier_path(&mut self, path: &BezierPath, ox: f32, oy: f32) {
        let mut cur_x = ox;
        let mut cur_y = oy;
        let mut start_x = ox;
        let mut start_y = oy;
        for &v in &path.verbs {
            match v {
                PathVerb::MoveTo(p) => {
                    cur_x = p.x + ox;
                    cur_y = p.y + oy;
                    start_x = cur_x;
                    start_y = cur_y;
                    self.move_to(cur_x, cur_y);
                }
                PathVerb::LineTo(p) => {
                    cur_x = p.x + ox;
                    cur_y = p.y + oy;
                    self.line_to(cur_x, cur_y);
                }
                PathVerb::QuadTo { ctrl, to } => {
                    let nx = to.x + ox;
                    let ny = to.y + oy;
                    self.quad_to(cur_x, cur_y, ctrl.x + ox, ctrl.y + oy, nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                }
                PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                    let nx = to.x + ox;
                    let ny = to.y + oy;
                    self.cubic_to(
                        ctrl1.x + ox,
                        ctrl1.y + oy,
                        ctrl2.x + ox,
                        ctrl2.y + oy,
                        nx,
                        ny,
                    );
                    cur_x = nx;
                    cur_y = ny;
                }
                PathVerb::Close => {
                    self.close_path();
                    cur_x = start_x;
                    cur_y = start_y;
                }
            }
        }
    }

    pub fn fill(&mut self, rule: FillRule) {
        match rule {
            FillRule::NonZero => self.buf.push_str("f\n"),
            FillRule::EvenOdd => self.buf.push_str("f*\n"),
        }
    }

    pub fn stroke(&mut self) {
        self.buf.push_str("S\n");
    }

    pub fn clip(&mut self, rule: FillRule) {
        match rule {
            FillRule::NonZero => self.buf.push_str("W n\n"),
            FillRule::EvenOdd => self.buf.push_str("W* n\n"),
        }
    }

    pub fn paint_shading(&mut self, shading_name: &str) {
        let _ = writeln!(self.buf, "/{} sh", shading_name);
    }

    pub fn draw_image_xobject(&mut self, img_name: &str, x: f32, y_top: f32, w: f32, h: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let y_bot = self.map_y(y_top + h);
        self.save_state();
        let _ = writeln!(
            self.buf,
            "{:.3} 0 0 {:.3} {:.3} {:.3} cm /{} Do",
            w, h, x, y_bot, img_name
        );
        self.restore_state();
    }

    /// Emits pre-encoded [`StyledPdfSpan`] runs (CIDFontType2 `TJ`/`Tj` or Base14 fallback) at `(x_pt, baseline_y_top_pt)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_styled_spans_topdown(
        &mut self,
        spans: &[StyledPdfSpan],
        x_pt: f32,
        baseline_y_top_pt: f32,
        font_size_pt: f32,
        color: ColorRgba8,
        extra_word_space_pt: f32,
    ) -> f32 {
        if spans.is_empty() || color.a == 0 {
            return x_pt;
        }
        let pdf_y = self.map_y(baseline_y_top_pt);
        let any_synthetic_bold = spans.iter().any(|s| {
            matches!(
                s,
                StyledPdfSpan::CidTj {
                    synthetic_bold: true,
                    ..
                }
            )
        });
        let any_ascii = spans
            .iter()
            .any(|s| matches!(s, StyledPdfSpan::Ascii { .. }));
        if any_synthetic_bold {
            self.save_state();
            self.set_stroke_color(color);
            self.set_line_width(font_size_pt * SYNTHETIC_BOLD_STROKE_EM);
        }
        self.set_fill_color(color);
        self.buf.push_str("BT\n");
        if any_ascii && extra_word_space_pt.abs() > 1.0e-3 {
            let _ = writeln!(self.buf, "{:.3} Tw", extra_word_space_pt);
        }

        let mut pen_x = x_pt;
        for span in spans {
            match span {
                StyledPdfSpan::Ascii {
                    slot,
                    literal,
                    advance_1000,
                } => {
                    let spaces = literal.chars().filter(|&c| c == ' ').count() as f32;
                    let _ = writeln!(
                        self.buf,
                        "/{} {:.2} Tf 1 0 0 1 {:.3} {:.3} Tm",
                        slot.resource_name(),
                        font_size_pt,
                        pen_x,
                        pdf_y
                    );
                    self.buf.push('(');
                    escape_pdf_literal_into(literal, &mut self.buf);
                    self.buf.push_str(") Tj\n");
                    pen_x += (*advance_1000 as f32) * font_size_pt * 0.001
                        + spaces * extra_word_space_pt;
                }
                StyledPdfSpan::CidTj {
                    resource_name,
                    items,
                    synthetic_bold,
                    synthetic_italic,
                    advance_1000,
                } => {
                    if *synthetic_bold {
                        self.buf.push_str("2 Tr\n");
                    }
                    if *synthetic_italic {
                        let _ = write!(
                            self.buf,
                            "/{} {:.2} Tf 1 0 0.18 1 {:.3} {:.3} Tm ",
                            resource_name, font_size_pt, pen_x, pdf_y
                        );
                    } else {
                        let _ = write!(
                            self.buf,
                            "/{} {:.2} Tf 1 0 0 1 {:.3} {:.3} Tm ",
                            resource_name, font_size_pt, pen_x, pdf_y
                        );
                    }
                    emit_tj_items_into(items, &mut self.buf);
                    if *synthetic_bold {
                        self.buf.push_str("0 Tr\n");
                    }
                    pen_x += (*advance_1000 as f32) * font_size_pt * 0.001;
                }
            }
        }

        if any_ascii && extra_word_space_pt.abs() > 1.0e-3 {
            self.buf.push_str("0 Tw\n");
        }
        self.buf.push_str("ET\n");
        if any_synthetic_bold {
            self.restore_state();
        }
        pen_x
    }

    /// Encodes and draws a styled text run using per-family embedded TrueType fonts and GPOS kerning.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_styled_text_run_topdown(
        &mut self,
        fonts: &mut PdfFontTable,
        text: &str,
        family: &str,
        x_pt: f32,
        baseline_y_top_pt: f32,
        font_size_pt: f32,
        bold: bool,
        italic: bool,
        monospace: bool,
        color: ColorRgba8,
        extra_word_space_pt: f32,
    ) -> f32 {
        if text.is_empty() || color.a == 0 {
            return x_pt;
        }
        let spans = fonts.encode_styled_text_with_kerning(
            text,
            family,
            font_size_pt,
            bold,
            italic,
            monospace,
            extra_word_space_pt,
        );
        self.draw_styled_spans_topdown(
            &spans,
            x_pt,
            baseline_y_top_pt,
            font_size_pt,
            color,
            extra_word_space_pt,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_run_topdown(
        &mut self,
        fonts: &mut PdfFontTable,
        text: &str,
        x_pt: f32,
        baseline_y_top_pt: f32,
        font_size_pt: f32,
        bold: bool,
        italic: bool,
        color: ColorRgba8,
        extra_word_space_pt: f32,
    ) -> f32 {
        if fonts.has_truetype_source() {
            return self.draw_styled_text_run_topdown(
                fonts,
                text,
                "",
                x_pt,
                baseline_y_top_pt,
                font_size_pt,
                bold,
                italic,
                false,
                color,
                extra_word_space_pt,
            );
        }
        if text.is_empty() || color.a == 0 {
            return x_pt;
        }
        let spans = fonts.segment_and_encode_text(text, bold, italic);
        if spans.is_empty() {
            return x_pt;
        }

        let pdf_y = self.map_y(baseline_y_top_pt);
        let synthetic_bold = bold
            && fonts.bold_is_synthetic()
            && spans
                .iter()
                .any(|s| matches!(s, PdfEncodedSpan::UnicodeCid { .. }));
        if synthetic_bold {
            self.save_state();
            self.set_stroke_color(color);
            self.set_line_width(font_size_pt * SYNTHETIC_BOLD_STROKE_EM);
        }
        self.set_fill_color(color);
        self.buf.push_str("BT\n");
        if extra_word_space_pt.abs() > 1.0e-3 {
            let _ = writeln!(self.buf, "{:.3} Tw", extra_word_space_pt);
        }

        let mut pen_x = x_pt;
        for span in spans {
            match span {
                PdfEncodedSpan::Ascii {
                    slot,
                    literal,
                    advance_1000,
                } => {
                    let spaces = literal.chars().filter(|&c| c == ' ').count() as f32;
                    let _ = writeln!(
                        self.buf,
                        "/{} {:.2} Tf 1 0 0 1 {:.3} {:.3} Tm",
                        slot.resource_name(),
                        font_size_pt,
                        pen_x,
                        pdf_y
                    );
                    self.buf.push('(');
                    escape_pdf_literal_into(&literal, &mut self.buf);
                    self.buf.push_str(") Tj\n");
                    pen_x +=
                        (advance_1000 as f32) * font_size_pt * 0.001 + spaces * extra_word_space_pt;
                }
                PdfEncodedSpan::UnicodeCid {
                    resource_name,
                    hex_cids,
                    advance_1000,
                } => {
                    if synthetic_bold {
                        self.buf.push_str("2 Tr\n");
                    }
                    if italic {
                        let _ = writeln!(
                            self.buf,
                            "/{} {:.2} Tf 1 0 0.18 1 {:.3} {:.3} Tm <{}> Tj",
                            resource_name, font_size_pt, pen_x, pdf_y, hex_cids
                        );
                    } else {
                        let _ = writeln!(
                            self.buf,
                            "/{} {:.2} Tf 1 0 0 1 {:.3} {:.3} Tm <{}> Tj",
                            resource_name, font_size_pt, pen_x, pdf_y, hex_cids
                        );
                    }
                    if synthetic_bold {
                        self.buf.push_str("0 Tr\n");
                    }
                    pen_x += (advance_1000 as f32) * font_size_pt * 0.001;
                }
            }
        }

        if extra_word_space_pt.abs() > 1.0e-3 {
            self.buf.push_str("0 Tw\n");
        }
        self.buf.push_str("ET\n");
        if synthetic_bold {
            self.restore_state();
        }
        pen_x
    }

    pub fn emit_svg_group_fragment(
        &mut self,
        fonts: &mut PdfFontTable,
        svg: &str,
        base_ox_pt: f32,
        base_oy_pt: f32,
    ) {
        let mut tx_stack: Vec<(f32, f32)> = vec![(base_ox_pt, base_oy_pt)];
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
                if rest.trim() == "g" && tx_stack.len() > 1 {
                    tx_stack.pop();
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
            let (cur_ox, cur_oy) = *tx_stack.last().unwrap_or(&(base_ox_pt, base_oy_pt));

            match tag_name {
                "g" => {
                    let (mut dx, mut dy) = (0.0f32, 0.0f32);
                    if let Some(tf) = xml_attr(clean_tag, "transform") {
                        if let Some(tpos) = tf.find("translate(") {
                            let inner = &tf[tpos + 10..];
                            if let Some(end_p) = inner.find(')') {
                                let nums: Vec<f32> = inner[..end_p]
                                    .split(|c: char| c == ',' || c.is_whitespace())
                                    .filter(|s| !s.is_empty())
                                    .filter_map(|s| s.parse::<f32>().ok())
                                    .collect();
                                if let Some(&nx) = nums.first() {
                                    dx = nx;
                                }
                                if let Some(&ny) = nums.get(1) {
                                    dy = ny;
                                }
                            }
                        }
                    }
                    if !self_closing {
                        tx_stack.push((cur_ox + dx, cur_oy + dy));
                    }
                }
                "rect" => {
                    let rx = xml_attr_f32(clean_tag, "x", 0.0) + cur_ox;
                    let ry = xml_attr_f32(clean_tag, "y", 0.0) + cur_oy;
                    let rw = xml_attr_f32(clean_tag, "width", 0.0);
                    let rh = xml_attr_f32(clean_tag, "height", 0.0);
                    let rad = xml_attr_f32(clean_tag, "rx", 0.0);
                    if rw > 0.0 && rh > 0.0 {
                        self.emit_styled_svg_shape(clean_tag, true, |cs| {
                            cs.rounded_rect_topdown(rx, ry, rw, rh, rad);
                        });
                    }
                }
                "line" => {
                    let x1 = xml_attr_f32(clean_tag, "x1", 0.0) + cur_ox;
                    let y1 = xml_attr_f32(clean_tag, "y1", 0.0) + cur_oy;
                    let x2 = xml_attr_f32(clean_tag, "x2", 0.0) + cur_ox;
                    let y2 = xml_attr_f32(clean_tag, "y2", 0.0) + cur_oy;
                    self.emit_styled_svg_shape(clean_tag, false, |cs| {
                        cs.move_to(x1, y1);
                        cs.line_to(x2, y2);
                    });
                }
                "circle" => {
                    let cx = xml_attr_f32(clean_tag, "cx", 0.0) + cur_ox;
                    let cy = xml_attr_f32(clean_tag, "cy", 0.0) + cur_oy;
                    let r = xml_attr_f32(clean_tag, "r", 0.0);
                    if r > 0.0 {
                        self.emit_styled_svg_shape(clean_tag, true, |cs| {
                            cs.ellipse_topdown(cx, cy, r, r);
                        });
                    }
                }
                "ellipse" => {
                    let cx = xml_attr_f32(clean_tag, "cx", 0.0) + cur_ox;
                    let cy = xml_attr_f32(clean_tag, "cy", 0.0) + cur_oy;
                    let rx = xml_attr_f32(clean_tag, "rx", 0.0);
                    let ry = xml_attr_f32(clean_tag, "ry", 0.0);
                    if rx > 0.0 && ry > 0.0 {
                        self.emit_styled_svg_shape(clean_tag, true, |cs| {
                            cs.ellipse_topdown(cx, cy, rx, ry);
                        });
                    }
                }
                "polygon" | "polyline" => {
                    if let Some(pts_str) = xml_attr(clean_tag, "points") {
                        let nums: Vec<f32> = pts_str
                            .split(|c: char| c == ',' || c.is_whitespace())
                            .filter(|s| !s.is_empty())
                            .filter_map(|s| s.parse::<f32>().ok())
                            .collect();
                        if nums.len() >= 4 {
                            let closed = tag_name == "polygon";
                            self.emit_styled_svg_shape(clean_tag, closed, |cs| {
                                cs.move_to(nums[0] + cur_ox, nums[1] + cur_oy);
                                for pair in nums[2..].as_chunks::<2>().0 {
                                    cs.line_to(pair[0] + cur_ox, pair[1] + cur_oy);
                                }
                                if closed {
                                    cs.close_path();
                                }
                            });
                        }
                    }
                }
                "path" => {
                    if let Some(d_str) = xml_attr(clean_tag, "d") {
                        if let Ok(bp) = BezierPath::parse_svg_d(d_str) {
                            self.emit_styled_svg_shape(clean_tag, true, |cs| {
                                cs.append_bezier_path(&bp, cur_ox, cur_oy);
                            });
                        }
                    }
                }
                "text" if !self_closing => {
                    if let Some(rel_close) = svg[idx..].find("</text>") {
                        let raw_inner = &svg[idx..idx + rel_close];
                        idx += rel_close + 7;
                        let text_str = unescape_xml_text(raw_inner);
                        if !text_str.is_empty() {
                            let mut tx = xml_attr_f32(clean_tag, "x", 0.0) + cur_ox;
                            let ty = xml_attr_f32(clean_tag, "y", 0.0) + cur_oy;
                            let fsz = xml_attr_f32(clean_tag, "font-size", 10.0).max(4.0);
                            let anchor = xml_attr(clean_tag, "text-anchor").unwrap_or("start");
                            let est_w = estimate_pdf_text_width_pt(&text_str, fsz);
                            if anchor == "middle" {
                                tx -= 0.5 * est_w;
                            } else if anchor == "end" {
                                tx -= est_w;
                            }
                            let col = xml_attr(clean_tag, "fill")
                                .and_then(ColorRgba8::from_hex)
                                .unwrap_or(ColorRgba8::SLATE_900);
                            let bold = xml_attr(clean_tag, "font-weight")
                                .map(|w| w == "bold" || w == "700" || w == "600")
                                .unwrap_or(false);
                            let italic = xml_attr(clean_tag, "font-style")
                                .map(|s| s == "italic")
                                .unwrap_or(false);
                            let _ = self.draw_text_run_topdown(
                                fonts, &text_str, tx, ty, fsz, bold, italic, col, 0.0,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        let _ = DashPattern::Solid;
    }

    fn emit_styled_svg_shape<F: FnMut(&mut Self)>(
        &mut self,
        tag_attrs: &str,
        default_fill: bool,
        mut build_geom: F,
    ) {
        let fill_str = xml_attr(tag_attrs, "fill");
        let do_fill = match fill_str {
            Some(f) => !f.eq_ignore_ascii_case("none") && !f.starts_with("url("),
            None => default_fill,
        };
        let rule = match xml_attr(tag_attrs, "fill-rule") {
            Some("evenodd") => FillRule::EvenOdd,
            _ => FillRule::NonZero,
        };
        if do_fill {
            let fc = fill_str
                .and_then(ColorRgba8::from_hex)
                .unwrap_or(ColorRgba8::SLATE_900);
            self.save_state();
            self.set_fill_color(fc);
            build_geom(self);
            self.fill(rule);
            self.restore_state();
        }
        if let Some(st_str) = xml_attr(tag_attrs, "stroke") {
            if !st_str.eq_ignore_ascii_case("none") {
                let sc = ColorRgba8::from_hex(st_str).unwrap_or(ColorRgba8::SLATE_900);
                let sw = xml_attr_f32(tag_attrs, "stroke-width", 1.0).max(0.25);
                self.save_state();
                self.set_stroke_color(sc);
                self.set_line_width(sw);
                if let Some(da) = xml_attr(tag_attrs, "stroke-dasharray") {
                    let segs: Vec<f32> = da
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    if segs.len() >= 2 {
                        self.set_dash(&segs);
                    }
                }
                build_geom(self);
                self.stroke();
                self.restore_state();
            }
        }
    }
}

#[inline]
fn push_hex_u16_str(out: &mut String, val: u16) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = [
        HEX[((val >> 12) & 0xF) as usize],
        HEX[((val >> 8) & 0xF) as usize],
        HEX[((val >> 4) & 0xF) as usize],
        HEX[(val & 0xF) as usize],
    ];
    if let Ok(s) = std::str::from_utf8(&bytes) {
        out.push_str(s);
    }
}

#[inline]
fn push_i32_str(out: &mut String, v: i32) {
    let mut tmp = [0u8; 16];
    let mut pos = tmp.len();
    let neg = v < 0;
    let mut mag = v.unsigned_abs();
    if mag == 0 {
        out.push('0');
        return;
    }
    while mag > 0 {
        pos -= 1;
        tmp[pos] = b'0' + (mag % 10) as u8;
        mag /= 10;
    }
    if neg {
        pos -= 1;
        tmp[pos] = b'-';
    }
    if let Ok(s) = std::str::from_utf8(&tmp[pos..]) {
        out.push_str(s);
    }
}

fn emit_tj_items_into(items: &[PdfTjItem], out: &mut String) {
    let has_adjust = items
        .iter()
        .any(|it| matches!(it, PdfTjItem::Adjust(adj) if *adj != 0));
    if !has_adjust {
        out.push('<');
        for it in items {
            if let PdfTjItem::Cid(cid) = it {
                push_hex_u16_str(out, *cid);
            }
        }
        out.push_str("> Tj\n");
        return;
    }

    out.push('[');
    let mut in_hex = false;
    for &it in items {
        match it {
            PdfTjItem::Cid(cid) => {
                if !in_hex {
                    out.push('<');
                    in_hex = true;
                }
                push_hex_u16_str(out, cid);
            }
            PdfTjItem::Adjust(adj) if adj != 0 => {
                if in_hex {
                    out.push('>');
                    in_hex = false;
                }
                out.push(' ');
                push_i32_str(out, adj);
                out.push(' ');
            }
            PdfTjItem::Adjust(_) => {}
        }
    }
    if in_hex {
        out.push('>');
    }
    out.push_str("] TJ\n");
}

fn escape_pdf_literal_into(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (0x20..=0x7E).contains(&(c as u32)) => out.push(c),
            _ => out.push('?'),
        }
    }
}

pub fn estimate_pdf_text_width_pt(text: &str, font_size_pt: f32) -> f32 {
    let mut sum_1000 = 0u32;
    for ch in text.chars() {
        if (0x20..=0x7E).contains(&(ch as u32)) {
            sum_1000 += crate::font_cmap::ascii_char_width_1000(ch, false);
        } else if (ch as u32) >= 0x80 {
            sum_1000 += crate::font_cmap::unicode_char_width_1000(ch) as u32;
        }
    }
    (sum_1000 as f32) * font_size_pt * 0.001
}

fn xml_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0usize;
    while let Some(pos) = tag[from..].find(name) {
        let abs = from + pos;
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
        from = after;
    }
    None
}

fn xml_attr_f32(tag: &str, name: &str, default_val: f32) -> f32 {
    xml_attr(tag, name)
        .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
        .unwrap_or(default_val)
}

fn unescape_xml_text(s: &str) -> String {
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
