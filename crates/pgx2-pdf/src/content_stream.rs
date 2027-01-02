#![forbid(unsafe_code)]

use crate::font_cmap::{
    PdfEncodedSpan, PdfFontTable, PdfTjItem, StyledPdfSpan, SYNTHETIC_BOLD_STROKE_EM,
};
use crate::objects::{PdfDocumentBuilder, PdfError};
use crate::writer::PageResourceCollector;
use pgx2_contracts::{Affine2DQ26, SecurityBudget};
use pgx2_drawable::{
    BezierPath, ColorRgba8, DashPattern, FillRule, GradientStop, LineCap, LineJoin, PathVerb,
    PointF32, RectF32, KAPPA_CIRCLE_CUBIC,
};
use pgx2_font::{GlyphOutline, OutlineCommand};
use std::collections::BTreeMap;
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
        let clean = |v: f32| {
            if !v.is_finite() || v.abs() < 1.0e-5 {
                0.0
            } else {
                v
            }
        };
        let _ = writeln!(
            self.buf,
            "{:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm",
            clean(a),
            clean(b),
            clean(c),
            clean(d),
            clean(e),
            clean(f)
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
        self.set_dash_with_phase(segs_pt, 0.0);
    }

    /// Sets the PDF dash pattern and phase (`d` operator), preserving dot dashes (`0.001`) with `RoundCap`.
    pub(crate) fn set_dash_with_phase(&mut self, segs_pt: &[f32], phase_pt: f32) {
        if segs_pt.is_empty() || !segs_pt.iter().any(|&s| s.is_finite() && s > 0.0) {
            self.buf.push_str("[] 0 d\n");
            return;
        }
        self.buf.push('[');
        for (i, &raw) in segs_pt.iter().enumerate() {
            if i > 0 {
                self.buf.push(' ');
            }
            let s = if raw.is_finite() && raw >= 0.0 {
                raw
            } else {
                0.0
            };
            if s <= 1.0e-5 {
                self.buf.push('0');
            } else if s < 0.01 {
                let _ = write!(self.buf, "{:.3}", s);
            } else {
                let _ = write!(self.buf, "{:.2}", s);
            }
        }
        let ph = if phase_pt.is_finite() { phase_pt } else { 0.0 };
        if ph.abs() < 1.0e-4 {
            self.buf.push_str("] 0 d\n");
        } else {
            let _ = writeln!(self.buf, "] {:.2} d", ph);
        }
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

    /// Appends a font `GlyphOutline` (top-down page coordinates in `Q26Pt`) to the current PDF path.
    pub(crate) fn append_glyph_outline(&mut self, outline: &GlyphOutline) {
        let mut cur_x = 0.0f32;
        let mut cur_y = 0.0f32;
        let mut start_x = 0.0f32;
        let mut start_y = 0.0f32;
        for &cmd in &outline.commands {
            match cmd {
                OutlineCommand::MoveTo(p) => {
                    cur_x = p.x.to_pt_f32();
                    cur_y = p.y.to_pt_f32();
                    start_x = cur_x;
                    start_y = cur_y;
                    self.move_to(cur_x, cur_y);
                }
                OutlineCommand::LineTo(p) => {
                    cur_x = p.x.to_pt_f32();
                    cur_y = p.y.to_pt_f32();
                    self.line_to(cur_x, cur_y);
                }
                OutlineCommand::QuadTo(c, p) => {
                    let nx = p.x.to_pt_f32();
                    let ny = p.y.to_pt_f32();
                    self.quad_to(cur_x, cur_y, c.x.to_pt_f32(), c.y.to_pt_f32(), nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                }
                OutlineCommand::CubicTo(c1, c2, p) => {
                    let nx = p.x.to_pt_f32();
                    let ny = p.y.to_pt_f32();
                    self.cubic_to(
                        c1.x.to_pt_f32(),
                        c1.y.to_pt_f32(),
                        c2.x.to_pt_f32(),
                        c2.y.to_pt_f32(),
                        nx,
                        ny,
                    );
                    cur_x = nx;
                    cur_y = ny;
                }
                OutlineCommand::Close => {
                    self.close_path();
                    cur_x = start_x;
                    cur_y = start_y;
                }
            }
        }
    }

    /// Invokes a named Form XObject (`/name Do`).
    pub(crate) fn draw_form_xobject(&mut self, form_name: &str) {
        let _ = writeln!(self.buf, "/{} Do", form_name);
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

    /// Draws an image XObject mapped from `local_frame` through `world_xf` via a full PDF `cm` matrix
    /// (preserving rotation, horizontal/vertical flips, and parent group transforms).
    pub(crate) fn draw_image_xobject_affine(
        &mut self,
        img_name: &str,
        local_frame: RectF32,
        world_xf: Affine2DQ26,
    ) {
        if local_frame.width() <= 0.0 || local_frame.height() <= 0.0 {
            return;
        }
        let bl_w =
            world_xf.transform_point(PointF32::new(local_frame.min_x, local_frame.max_y).to_q26());
        let br_w =
            world_xf.transform_point(PointF32::new(local_frame.max_x, local_frame.max_y).to_q26());
        let tl_w =
            world_xf.transform_point(PointF32::new(local_frame.min_x, local_frame.min_y).to_q26());

        let bl_x = bl_w.x.to_pt_f32();
        let bl_y = self.map_y(bl_w.y.to_pt_f32());
        let br_x = br_w.x.to_pt_f32();
        let br_y = self.map_y(br_w.y.to_pt_f32());
        let tl_x = tl_w.x.to_pt_f32();
        let tl_y = self.map_y(tl_w.y.to_pt_f32());

        let a = br_x - bl_x;
        let b = br_y - bl_y;
        let c = tl_x - bl_x;
        let d = tl_y - bl_y;

        self.save_state();
        let _ = writeln!(
            self.buf,
            "{:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm /{} Do",
            a, b, c, d, bl_x, bl_y, img_name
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

    /// Encodes and draws a styled text run with optional PDF character spacing (`Tc`, in points).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_styled_text_run_with_tracking_topdown(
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
        tracking_pt: f32,
    ) -> f32 {
        if text.is_empty() || color.a == 0 {
            return x_pt;
        }
        let has_track = tracking_pt.is_finite() && tracking_pt.abs() > 1.0e-3;
        if has_track {
            let _ = writeln!(self.buf, "{:.3} Tc", tracking_pt);
        }
        let end_x = self.draw_styled_text_run_topdown(
            fonts,
            text,
            family,
            x_pt,
            baseline_y_top_pt,
            font_size_pt,
            bold,
            italic,
            monospace,
            color,
            extra_word_space_pt,
        );
        if has_track {
            self.buf.push_str("0 Tc\n");
            let chars = text.chars().count();
            end_x + (chars as f32) * tracking_pt
        } else {
            end_x
        }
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
        let _ = self.emit_svg_group_fragment_inner(None, fonts, svg, base_ox_pt, base_oy_pt);
    }

    /// Emits an SVG fragment (chart or equation) with full PDF resource integration for
    /// `transform="rotate(...)"`, `fill-opacity`/`stroke-opacity` `ExtGState`, `<linearGradient>`
    /// shadings, and real font-metric `text-anchor` alignment.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit_svg_group_fragment_with_resources(
        &mut self,
        doc: &mut PdfDocumentBuilder,
        res: &mut PageResourceCollector,
        fonts: &mut PdfFontTable,
        svg: &str,
        base_ox_pt: f32,
        base_oy_pt: f32,
        budget: &SecurityBudget,
    ) -> Result<(), PdfError> {
        let mut ctx = SvgPdfCtx { doc, res, budget };
        self.emit_svg_group_fragment_inner(Some(&mut ctx), fonts, svg, base_ox_pt, base_oy_pt)
    }

    fn emit_svg_group_fragment_inner(
        &mut self,
        mut pdf_ctx: Option<&mut SvgPdfCtx<'_>>,
        fonts: &mut PdfFontTable,
        svg: &str,
        base_ox_pt: f32,
        base_oy_pt: f32,
    ) -> Result<(), PdfError> {
        let gradients = parse_svg_linear_gradients(svg);
        let mut tx_stack: Vec<(f32, f32, bool)> = vec![(base_ox_pt, base_oy_pt, false)];
        let mut idx = 0usize;
        let bytes = svg.as_bytes();
        let mut in_defs = false;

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
                if close_name == "defs" {
                    in_defs = false;
                } else if close_name == "g" && tx_stack.len() > 1 {
                    if let Some((_, _, pushed_ctm)) = tx_stack.pop() {
                        if pushed_ctm {
                            self.restore_state();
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
            if tag_name == "defs" {
                if !self_closing {
                    in_defs = true;
                }
                continue;
            }
            if in_defs || tag_name == "linearGradient" || tag_name == "stop" {
                continue;
            }
            let (cur_ox, cur_oy, _) = *tx_stack.last().unwrap_or(&(base_ox_pt, base_oy_pt, false));

            match tag_name {
                "g" => {
                    let tf_opt = xml_attr(clean_tag, "transform");
                    if !self_closing {
                        if let Some(tf) = tf_opt {
                            if let Some((dx, dy)) = parse_svg_pure_translate(tf) {
                                tx_stack.push((cur_ox + dx, cur_oy + dy, false));
                            } else if let Some(mat) = parse_svg_transform_matrix(tf) {
                                let shifted = compose_topdown_translate_then(cur_ox, cur_oy, mat);
                                let ctm = topdown_matrix_to_pdf_ctm(shifted, self.page_height_pt);
                                self.save_state();
                                self.concat_matrix(ctm[0], ctm[1], ctm[2], ctm[3], ctm[4], ctm[5]);
                                tx_stack.push((0.0, 0.0, true));
                            } else {
                                tx_stack.push((cur_ox, cur_oy, false));
                            }
                        } else {
                            tx_stack.push((cur_ox, cur_oy, false));
                        }
                    }
                }
                "rect" => {
                    let rx = xml_attr_f32(clean_tag, "x", 0.0) + cur_ox;
                    let ry = xml_attr_f32(clean_tag, "y", 0.0) + cur_oy;
                    let rw = xml_attr_f32(clean_tag, "width", 0.0);
                    let rh = xml_attr_f32(clean_tag, "height", 0.0);
                    let rad = xml_attr_f32(clean_tag, "rx", 0.0);
                    if rw > 0.0 && rh > 0.0 {
                        let bbox = RectF32::from_xywh(rx, ry, rw, rh);
                        self.emit_styled_svg_shape(
                            pdf_ctx.as_deref_mut(),
                            &gradients,
                            clean_tag,
                            cur_ox,
                            cur_oy,
                            bbox,
                            true,
                            |cs| {
                                cs.rounded_rect_topdown(rx, ry, rw, rh, rad);
                            },
                        )?;
                    }
                }
                "line" => {
                    let x1 = xml_attr_f32(clean_tag, "x1", 0.0) + cur_ox;
                    let y1 = xml_attr_f32(clean_tag, "y1", 0.0) + cur_oy;
                    let x2 = xml_attr_f32(clean_tag, "x2", 0.0) + cur_ox;
                    let y2 = xml_attr_f32(clean_tag, "y2", 0.0) + cur_oy;
                    let bbox = RectF32::from_xywh(
                        x1.min(x2),
                        y1.min(y2),
                        (x1 - x2).abs().max(1.0),
                        (y1 - y2).abs().max(1.0),
                    );
                    self.emit_styled_svg_shape(
                        pdf_ctx.as_deref_mut(),
                        &gradients,
                        clean_tag,
                        cur_ox,
                        cur_oy,
                        bbox,
                        false,
                        |cs| {
                            cs.move_to(x1, y1);
                            cs.line_to(x2, y2);
                        },
                    )?;
                }
                "circle" => {
                    let cx = xml_attr_f32(clean_tag, "cx", 0.0) + cur_ox;
                    let cy = xml_attr_f32(clean_tag, "cy", 0.0) + cur_oy;
                    let r = xml_attr_f32(clean_tag, "r", 0.0);
                    if r > 0.0 {
                        let bbox = RectF32::from_xywh(cx - r, cy - r, 2.0 * r, 2.0 * r);
                        self.emit_styled_svg_shape(
                            pdf_ctx.as_deref_mut(),
                            &gradients,
                            clean_tag,
                            cur_ox,
                            cur_oy,
                            bbox,
                            true,
                            |cs| {
                                cs.ellipse_topdown(cx, cy, r, r);
                            },
                        )?;
                    }
                }
                "ellipse" => {
                    let cx = xml_attr_f32(clean_tag, "cx", 0.0) + cur_ox;
                    let cy = xml_attr_f32(clean_tag, "cy", 0.0) + cur_oy;
                    let rx = xml_attr_f32(clean_tag, "rx", 0.0);
                    let ry = xml_attr_f32(clean_tag, "ry", 0.0);
                    if rx > 0.0 && ry > 0.0 {
                        let bbox = RectF32::from_xywh(cx - rx, cy - ry, 2.0 * rx, 2.0 * ry);
                        self.emit_styled_svg_shape(
                            pdf_ctx.as_deref_mut(),
                            &gradients,
                            clean_tag,
                            cur_ox,
                            cur_oy,
                            bbox,
                            true,
                            |cs| {
                                cs.ellipse_topdown(cx, cy, rx, ry);
                            },
                        )?;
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
                            let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
                            let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
                            for pair in nums.as_chunks::<2>().0 {
                                let px = pair[0] + cur_ox;
                                let py = pair[1] + cur_oy;
                                min_x = min_x.min(px);
                                min_y = min_y.min(py);
                                max_x = max_x.max(px);
                                max_y = max_y.max(py);
                            }
                            let bbox = RectF32::from_xywh(
                                min_x,
                                min_y,
                                (max_x - min_x).max(1.0),
                                (max_y - min_y).max(1.0),
                            );
                            self.emit_styled_svg_shape(
                                pdf_ctx.as_deref_mut(),
                                &gradients,
                                clean_tag,
                                cur_ox,
                                cur_oy,
                                bbox,
                                closed,
                                |cs| {
                                    cs.move_to(nums[0] + cur_ox, nums[1] + cur_oy);
                                    for pair in nums[2..].as_chunks::<2>().0 {
                                        cs.line_to(pair[0] + cur_ox, pair[1] + cur_oy);
                                    }
                                    if closed {
                                        cs.close_path();
                                    }
                                },
                            )?;
                        }
                    }
                }
                "path" => {
                    if let Some(d_str) = xml_attr(clean_tag, "d") {
                        if let Ok(bp) = BezierPath::parse_svg_d(d_str) {
                            let raw_b = bp.exact_bounds();
                            let bbox = RectF32::from_xywh(
                                raw_b.min_x + cur_ox,
                                raw_b.min_y + cur_oy,
                                raw_b.width().max(1.0),
                                raw_b.height().max(1.0),
                            );
                            self.emit_styled_svg_shape(
                                pdf_ctx.as_deref_mut(),
                                &gradients,
                                clean_tag,
                                cur_ox,
                                cur_oy,
                                bbox,
                                true,
                                |cs| {
                                    cs.append_bezier_path(&bp, cur_ox, cur_oy);
                                },
                            )?;
                        }
                    }
                }
                "text" if !self_closing => {
                    if let Some(rel_close) = svg[idx..].find("</text>") {
                        let raw_inner = &svg[idx..idx + rel_close];
                        idx += rel_close + 7;
                        let text_str = unescape_xml_text(raw_inner);
                        if !text_str.is_empty() {
                            let raw_x = xml_attr_f32(clean_tag, "x", 0.0);
                            let raw_y = xml_attr_f32(clean_tag, "y", 0.0);
                            let mut tx = raw_x + cur_ox;
                            let ty = raw_y + cur_oy;
                            let fsz = xml_attr_f32(clean_tag, "font-size", 10.0).max(4.0);
                            let family = xml_attr(clean_tag, "font-family")
                                .and_then(|s| s.split(',').next())
                                .map(|s| s.trim().trim_matches(|c| c == '\'' || c == '"'))
                                .unwrap_or("HelveticaNeue");
                            let bold = xml_attr(clean_tag, "font-weight")
                                .map(|w| w == "bold" || w == "700" || w == "600" || w == "500")
                                .unwrap_or(false);
                            let italic = xml_attr(clean_tag, "font-style")
                                .map(|s| s == "italic")
                                .unwrap_or(false);
                            let anchor = xml_attr(clean_tag, "text-anchor").unwrap_or("start");
                            let measured_w = fonts.measure_text_width_pt(
                                &text_str, family, fsz, bold, italic, false, 0.0,
                            );
                            if anchor == "middle" {
                                tx -= 0.5 * measured_w;
                            } else if anchor == "end" {
                                tx -= measured_w;
                            }
                            let col = xml_attr(clean_tag, "fill")
                                .and_then(ColorRgba8::from_hex)
                                .unwrap_or(ColorRgba8::SLATE_900);
                            let base_op = xml_attr_f32(clean_tag, "opacity", 1.0).clamp(0.0, 1.0);
                            let fill_op =
                                xml_attr_f32(clean_tag, "fill-opacity", 1.0).clamp(0.0, 1.0);
                            let eff_alpha_u8 =
                                (((col.a as f32) / 255.0) * base_op * fill_op * 255.0)
                                    .round()
                                    .clamp(0.0, 255.0) as u8;
                            let tf_ctm = xml_attr(clean_tag, "transform")
                                .and_then(parse_svg_transform_matrix)
                                .map(|m| {
                                    let shifted = conjugate_topdown_origin(m, cur_ox, cur_oy);
                                    topdown_matrix_to_pdf_ctm(shifted, self.page_height_pt)
                                });
                            let need_state = tf_ctm.is_some() || eff_alpha_u8 < 254;
                            if need_state {
                                self.save_state();
                            }
                            if let Some(ctm) = tf_ctm {
                                self.concat_matrix(ctm[0], ctm[1], ctm[2], ctm[3], ctm[4], ctm[5]);
                            }
                            if eff_alpha_u8 < 254 {
                                if let Some(ctx) = pdf_ctx.as_deref_mut() {
                                    if let Some(gs) = ctx.res.ensure_opacity_gs(
                                        ctx.doc,
                                        eff_alpha_u8,
                                        ctx.budget,
                                    )? {
                                        self.set_ext_gstate(&gs);
                                    }
                                }
                            }
                            if eff_alpha_u8 > 0 {
                                let _ = self.draw_styled_text_run_topdown(
                                    fonts, &text_str, family, tx, ty, fsz, bold, italic, false,
                                    col, 0.0,
                                );
                            }
                            if need_state {
                                self.restore_state();
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        while tx_stack.len() > 1 {
            if let Some((_, _, pushed_ctm)) = tx_stack.pop() {
                if pushed_ctm {
                    self.restore_state();
                }
            }
        }
        let _ = DashPattern::Solid;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_styled_svg_shape<F: FnMut(&mut Self)>(
        &mut self,
        mut pdf_ctx: Option<&mut SvgPdfCtx<'_>>,
        gradients: &BTreeMap<String, SvgLinearGradientDef>,
        tag_attrs: &str,
        cur_ox: f32,
        cur_oy: f32,
        bbox: RectF32,
        default_fill: bool,
        mut build_geom: F,
    ) -> Result<(), PdfError> {
        let tf_ctm = xml_attr(tag_attrs, "transform")
            .and_then(parse_svg_transform_matrix)
            .map(|m| {
                let shifted = conjugate_topdown_origin(m, cur_ox, cur_oy);
                topdown_matrix_to_pdf_ctm(shifted, self.page_height_pt)
            });
        let base_op = xml_attr_f32(tag_attrs, "opacity", 1.0).clamp(0.0, 1.0);
        let fill_op = xml_attr_f32(tag_attrs, "fill-opacity", 1.0).clamp(0.0, 1.0);
        let stroke_op = xml_attr_f32(tag_attrs, "stroke-opacity", 1.0).clamp(0.0, 1.0);
        let rule = match xml_attr(tag_attrs, "fill-rule") {
            Some("evenodd") => FillRule::EvenOdd,
            _ => FillRule::NonZero,
        };

        let grad_url_id = extract_svg_fill_url_id(tag_attrs);
        let fill_str = xml_attr(tag_attrs, "fill");

        if let Some(gid) = grad_url_id {
            if let Some(gdef) = gradients.get(gid) {
                if let Some(ctx) = pdf_ctx.as_deref_mut() {
                    let x0 = bbox.min_x + gdef.x1 * bbox.width();
                    let y0 = bbox.min_y + gdef.y1 * bbox.height();
                    let x1 = bbox.min_x + gdef.x2 * bbox.width();
                    let y1 = bbox.min_y + gdef.y2 * bbox.height();
                    let eff_op = (base_op * fill_op).clamp(0.0, 1.0);
                    if eff_op > 1.0e-3 {
                        let (sh_name, smask_gs) = ctx.res.register_linear_shading_points(
                            ctx.doc,
                            self.page_height_pt,
                            (x0, y0),
                            (x1, y1),
                            bbox,
                            &gdef.stops,
                            eff_op,
                            ctx.budget,
                        )?;
                        self.save_state();
                        if let Some(ctm) = tf_ctm {
                            self.concat_matrix(ctm[0], ctm[1], ctm[2], ctm[3], ctm[4], ctm[5]);
                        }
                        if let Some(gs) = smask_gs {
                            self.set_ext_gstate(&gs);
                        }
                        build_geom(self);
                        self.clip(rule);
                        self.paint_shading(&sh_name);
                        self.restore_state();
                    }
                }
            } else if let Some(f) = fill_str {
                if !f.eq_ignore_ascii_case("none") && !f.starts_with("url(") {
                    self.emit_svg_solid_fill(
                        pdf_ctx.as_deref_mut(),
                        f,
                        base_op * fill_op,
                        rule,
                        tf_ctm,
                        &mut build_geom,
                    )?;
                }
            }
        } else {
            let do_fill = match fill_str {
                Some(f) => !f.eq_ignore_ascii_case("none") && !f.starts_with("url("),
                None => default_fill,
            };
            if do_fill {
                let fc = fill_str
                    .and_then(ColorRgba8::from_hex)
                    .unwrap_or(ColorRgba8::SLATE_900);
                let eff_a = (((fc.a as f32) / 255.0) * base_op * fill_op * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                if eff_a > 0 {
                    self.save_state();
                    if let Some(ctm) = tf_ctm {
                        self.concat_matrix(ctm[0], ctm[1], ctm[2], ctm[3], ctm[4], ctm[5]);
                    }
                    if eff_a < 254 {
                        if let Some(ctx) = pdf_ctx.as_deref_mut() {
                            if let Some(gs) =
                                ctx.res.ensure_opacity_gs(ctx.doc, eff_a, ctx.budget)?
                            {
                                self.set_ext_gstate(&gs);
                            }
                        }
                    }
                    self.set_fill_color(fc);
                    build_geom(self);
                    self.fill(rule);
                    self.restore_state();
                }
            }
        }

        if let Some(st_str) = xml_attr(tag_attrs, "stroke") {
            if !st_str.eq_ignore_ascii_case("none") {
                let sc = ColorRgba8::from_hex(st_str).unwrap_or(ColorRgba8::SLATE_900);
                let eff_a = (((sc.a as f32) / 255.0) * base_op * stroke_op * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                if eff_a > 0 {
                    let sw = xml_attr_f32(tag_attrs, "stroke-width", 1.0).max(0.25);
                    self.save_state();
                    if let Some(ctm) = tf_ctm {
                        self.concat_matrix(ctm[0], ctm[1], ctm[2], ctm[3], ctm[4], ctm[5]);
                    }
                    if eff_a < 254 {
                        if let Some(ctx) = pdf_ctx {
                            if let Some(gs) =
                                ctx.res.ensure_opacity_gs(ctx.doc, eff_a, ctx.budget)?
                            {
                                self.set_ext_gstate(&gs);
                            }
                        }
                    }
                    self.set_stroke_color(sc);
                    self.set_line_width(sw);
                    if let Some(cap) = xml_attr(tag_attrs, "stroke-linecap") {
                        match cap {
                            "round" => self.set_line_cap(LineCap::Round),
                            "square" => self.set_line_cap(LineCap::Square),
                            _ => self.set_line_cap(LineCap::Butt),
                        }
                    }
                    if let Some(join) = xml_attr(tag_attrs, "stroke-linejoin") {
                        match join {
                            "round" => self.set_line_join(LineJoin::Round),
                            "bevel" => self.set_line_join(LineJoin::Bevel),
                            _ => self.set_line_join(LineJoin::Miter),
                        }
                    }
                    if let Some(da) = xml_attr(tag_attrs, "stroke-dasharray") {
                        let segs: Vec<f32> = da
                            .split(|c: char| c == ',' || c.is_whitespace())
                            .filter(|s| !s.is_empty())
                            .filter_map(|s| s.parse::<f32>().ok())
                            .collect();
                        if !segs.is_empty() {
                            let phase = xml_attr_f32(tag_attrs, "stroke-dashoffset", 0.0);
                            self.set_dash_with_phase(&segs, phase);
                        }
                    }
                    build_geom(self);
                    self.stroke();
                    self.restore_state();
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_svg_solid_fill<F: FnMut(&mut Self)>(
        &mut self,
        pdf_ctx: Option<&mut SvgPdfCtx<'_>>,
        fill_hex: &str,
        eff_op: f32,
        rule: FillRule,
        tf_ctm: Option<[f32; 6]>,
        build_geom: &mut F,
    ) -> Result<(), PdfError> {
        let fc = ColorRgba8::from_hex(fill_hex).unwrap_or(ColorRgba8::SLATE_900);
        let eff_a = (((fc.a as f32) / 255.0) * eff_op * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
        if eff_a == 0 {
            return Ok(());
        }
        self.save_state();
        if let Some(ctm) = tf_ctm {
            self.concat_matrix(ctm[0], ctm[1], ctm[2], ctm[3], ctm[4], ctm[5]);
        }
        if eff_a < 254 {
            if let Some(ctx) = pdf_ctx {
                if let Some(gs) = ctx.res.ensure_opacity_gs(ctx.doc, eff_a, ctx.budget)? {
                    self.set_ext_gstate(&gs);
                }
            }
        }
        self.set_fill_color(fc);
        build_geom(self);
        self.fill(rule);
        self.restore_state();
        Ok(())
    }
}

/// Borrowed PDF document/resource context for emitting SVG gradients and opacity `ExtGState`.
struct SvgPdfCtx<'a> {
    doc: &'a mut PdfDocumentBuilder,
    res: &'a mut PageResourceCollector,
    budget: &'a SecurityBudget,
}

/// Parsed `<linearGradient>` definition from an SVG `<defs>` block.
struct SvgLinearGradientDef {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    stops: Vec<GradientStop>,
}

/// Parses bounded `<linearGradient>` definitions from an SVG fragment.
fn parse_svg_linear_gradients(svg: &str) -> BTreeMap<String, SvgLinearGradientDef> {
    let mut map = BTreeMap::new();
    let mut pos = 0usize;
    while map.len() < 128 {
        let Some(rel) = svg[pos..].find("<linearGradient") else {
            break;
        };
        let start = pos + rel;
        let Some(gt_rel) = svg[start..].find('>') else {
            break;
        };
        let open_tag = &svg[start + 1..start + gt_rel];
        let body_start = start + gt_rel + 1;
        let Some(close_rel) = svg[body_start..].find("</linearGradient>") else {
            break;
        };
        let body = &svg[body_start..body_start + close_rel];
        pos = body_start + close_rel + 17;

        let Some(id) = xml_attr(open_tag, "id").filter(|s| !s.is_empty()) else {
            continue;
        };
        let x1 = xml_attr_pct_or_unit(open_tag, "x1", 0.0);
        let y1 = xml_attr_pct_or_unit(open_tag, "y1", 0.0);
        let x2 = xml_attr_pct_or_unit(open_tag, "x2", 1.0);
        let y2 = xml_attr_pct_or_unit(open_tag, "y2", 0.0);

        let mut stops = Vec::new();
        let mut spos = 0usize;
        while stops.len() < 64 {
            let Some(srel) = body[spos..].find("<stop") else {
                break;
            };
            let sstart = spos + srel;
            let Some(sgt) = body[sstart..].find('>') else {
                break;
            };
            let stag = &body[sstart + 1..sstart + sgt];
            spos = sstart + sgt + 1;

            let offset = xml_attr_pct_or_unit(stag, "offset", 0.0).clamp(0.0, 1.0);
            let mut col = xml_attr(stag, "stop-color")
                .and_then(ColorRgba8::from_hex)
                .unwrap_or(ColorRgba8::SLATE_900);
            let stop_op = xml_attr_f32(stag, "stop-opacity", 1.0).clamp(0.0, 1.0);
            col.a = (((col.a as f32) / 255.0) * stop_op * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            stops.push(GradientStop::new(offset, col));
        }
        if stops.len() >= 2 {
            map.insert(
                id.to_string(),
                SvgLinearGradientDef {
                    x1,
                    y1,
                    x2,
                    y2,
                    stops,
                },
            );
        }
    }
    map
}

fn xml_attr_pct_or_unit(tag: &str, name: &str, default_val: f32) -> f32 {
    let Some(raw) = xml_attr(tag, name) else {
        return default_val;
    };
    let trimmed = raw.trim();
    if let Some(pct) = trimmed.strip_suffix('%') {
        pct.trim()
            .parse::<f32>()
            .map(|v| v * 0.01)
            .unwrap_or(default_val)
    } else {
        trimmed.parse::<f32>().unwrap_or(default_val)
    }
}

fn extract_svg_fill_url_id(tag_attrs: &str) -> Option<&str> {
    if let Some(f) = xml_attr(tag_attrs, "fill") {
        if let Some(id) = parse_url_fragment_id(f) {
            return Some(id);
        }
    }
    if let Some(style) = xml_attr(tag_attrs, "style") {
        for decl in style.split(';') {
            let mut parts = decl.splitn(2, ':');
            let key = parts.next().map(str::trim).unwrap_or("");
            let val = parts.next().map(str::trim).unwrap_or("");
            if key.eq_ignore_ascii_case("fill") {
                if let Some(id) = parse_url_fragment_id(val) {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn parse_url_fragment_id(val: &str) -> Option<&str> {
    let trimmed = val.trim();
    let rest = trimmed.strip_prefix("url(")?;
    let end = rest.find(')')?;
    let inner = rest[..end].trim().trim_matches(|c| c == '\'' || c == '"');
    inner.strip_prefix('#').filter(|s| !s.is_empty())
}

fn parse_svg_pure_translate(tf: &str) -> Option<(f32, f32)> {
    let trimmed = tf.trim();
    let rest = trimmed.strip_prefix("translate(")?;
    let end = rest.find(')')?;
    if !rest[end + 1..].trim().is_empty() {
        return None;
    }
    let nums: Vec<f32> = rest[..end]
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    let dx = *nums.first()?;
    let dy = nums.get(1).copied().unwrap_or(0.0);
    Some((dx, dy))
}

/// Multiplies two top-down 2D affine matrices `left * right` stored as `[a, b, c, d, e, f]`
/// where `x' = a*x + c*y + e` and `y' = b*x + d*y + f`.
#[inline]
fn mul_topdown_matrix(l: [f32; 6], r: [f32; 6]) -> [f32; 6] {
    [
        l[0] * r[0] + l[2] * r[1],
        l[1] * r[0] + l[3] * r[1],
        l[0] * r[2] + l[2] * r[3],
        l[1] * r[2] + l[3] * r[3],
        l[0] * r[4] + l[2] * r[5] + l[4],
        l[1] * r[4] + l[3] * r[5] + l[5],
    ]
}

/// Parses an SVG `transform` list (`translate`, `rotate`, `scale`, `matrix`) into a top-down affine matrix.
pub(crate) fn parse_svg_transform_matrix(tf: &str) -> Option<[f32; 6]> {
    let mut acc = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut found = false;
    let mut rest = tf.trim();
    while !rest.is_empty() {
        let Some(lp) = rest.find('(') else {
            break;
        };
        let op = rest[..lp].trim().trim_start_matches(',');
        let after_lp = &rest[lp + 1..];
        let Some(rp) = after_lp.find(')') else {
            break;
        };
        let args_str = &after_lp[..rp];
        rest = after_lp[rp + 1..].trim();
        let nums: Vec<f32> = args_str
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        let m = match op.trim() {
            "translate" if !nums.is_empty() => [
                1.0,
                0.0,
                0.0,
                1.0,
                nums[0],
                nums.get(1).copied().unwrap_or(0.0),
            ],
            "scale" if !nums.is_empty() => {
                let sx = nums[0];
                let sy = nums.get(1).copied().unwrap_or(sx);
                [sx, 0.0, 0.0, sy, 0.0, 0.0]
            }
            "rotate" if !nums.is_empty() => {
                let (s, c) = nums[0].to_radians().sin_cos();
                if nums.len() >= 3 {
                    let cx = nums[1];
                    let cy = nums[2];
                    [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy]
                } else {
                    [c, s, -s, c, 0.0, 0.0]
                }
            }
            "matrix" if nums.len() >= 6 => [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]],
            _ => continue,
        };
        acc = mul_topdown_matrix(acc, m);
        found = true;
    }
    found.then_some(acc)
}

#[inline]
fn compose_topdown_translate_then(ox: f32, oy: f32, mat: [f32; 6]) -> [f32; 6] {
    mul_topdown_matrix([1.0, 0.0, 0.0, 1.0, ox, oy], mat)
}

/// Conjugates a local top-down transform `mat` around group origin `(ox, oy)` so coordinates
/// already offset by `(ox, oy)` receive the exact same geometric transformation.
#[inline]
fn conjugate_topdown_origin(mat: [f32; 6], ox: f32, oy: f32) -> [f32; 6] {
    let t_fwd = [1.0, 0.0, 0.0, 1.0, ox, oy];
    let t_inv = [1.0, 0.0, 0.0, 1.0, -ox, -oy];
    mul_topdown_matrix(mul_topdown_matrix(t_fwd, mat), t_inv)
}

/// Converts a top-down 2D affine matrix `[a, b, c, d, e, f]` into a PDF bottom-up `cm` matrix.
#[inline]
pub(crate) fn topdown_matrix_to_pdf_ctm(m: [f32; 6], page_h_pt: f32) -> [f32; 6] {
    [
        m[0],
        -m[1],
        -m[2],
        m[3],
        m[4] + m[2] * page_h_pt,
        (1.0 - m[3]) * page_h_pt - m[5],
    ]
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
