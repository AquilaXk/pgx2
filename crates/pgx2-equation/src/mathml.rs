#![forbid(unsafe_code)]

use crate::latex_parser::{
    parse_color_spec_rgba_opt, ColumnAlign, EquationError, MathLength, MathNode, MatrixEnvKind,
    MultiScriptPair, RowAlign, StyleOverrideAttrs, TableLayoutAttrs,
};
use crate::symbols::{
    classify_ascii_math_char, map_styled_unicode_string, AccentKind, AtomClass, DelimiterKind,
    MathFontVariant,
};
use crate::tex_box_layout::MathStyleLevel;
use pgx2_contracts::SecurityBudget;
use std::fmt::Write as _;

pub fn escape_mathml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_mathml_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#x2212;", "-")
        .replace("&minus;", "-")
        .replace("&times;", "×")
        .replace("&amp;", "&")
}

pub fn math_node_to_mathml(root: &MathNode, raw_latex: Option<&str>, display_mode: bool) -> String {
    let disp_attr = if display_mode { "block" } else { "inline" };
    let mut out = String::with_capacity(1024);
    let _ = write!(
        out,
        "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"{}\">",
        disp_attr
    );
    if let Some(tex) = raw_latex {
        out.push_str("<semantics>");
        emit_mathml_node(root, display_mode, None, &mut out);
        let _ = write!(
            out,
            "<annotation encoding=\"application/x-tex\">{}</annotation></semantics>",
            escape_mathml_text(tex)
        );
    } else {
        emit_mathml_node(root, display_mode, None, &mut out);
    }
    out.push_str("</math>");
    out
}

fn emit_mathml_node(
    node: &MathNode,
    display_mode: bool,
    inherited_variant: Option<MathFontVariant>,
    out: &mut String,
) {
    match node {
        MathNode::Row(items) => {
            out.push_str("<mrow>");
            for it in items {
                emit_mathml_node(it, display_mode, inherited_variant, out);
            }
            out.push_str("</mrow>");
        }
        MathNode::Symbol {
            text,
            class,
            upright,
            ..
        } => {
            let rendered = match inherited_variant {
                Some(v) => map_styled_unicode_string(text, v),
                None => text.clone(),
            };
            let is_operator = matches!(
                class,
                AtomClass::Op
                    | AtomClass::Bin
                    | AtomClass::Rel
                    | AtomClass::Open
                    | AtomClass::Close
                    | AtomClass::Punct
            ) && !rendered.chars().all(|c| c.is_ascii_alphabetic());
            if is_operator {
                let _ = write!(out, "<mo>{}</mo>", escape_mathml_text(&rendered));
            } else {
                let variant_attr = if let Some(v) = inherited_variant {
                    format!(" mathvariant=\"{}\"", v.mathml_attr())
                } else if *upright && rendered.chars().count() > 1 {
                    " mathvariant=\"normal\"".to_string()
                } else {
                    String::new()
                };
                let _ = write!(
                    out,
                    "<mi{}>{}</mi>",
                    variant_attr,
                    escape_mathml_text(&rendered)
                );
            }
        }
        MathNode::Number(n) => {
            let _ = write!(out, "<mn>{}</mn>", escape_mathml_text(n));
        }
        MathNode::TextRun(t) => {
            let _ = write!(out, "<mtext>{}</mtext>", escape_mathml_text(t));
        }
        MathNode::Styled { variant, inner } => {
            emit_mathml_node(inner, display_mode, Some(*variant), out);
        }
        MathNode::SpaceMu(mu) => {
            if *mu != 0 {
                let em = (*mu as f32) / 18.0;
                let _ = write!(out, "<mspace width=\"{:.3}em\"/>", em);
            }
        }
        MathNode::SpaceLength {
            width,
            height,
            depth,
        } => {
            let _ = write!(out, "<mspace width=\"{}\"", width.to_mathml_attr());
            if let Some(h) = height {
                let _ = write!(out, " height=\"{}\"", h.to_mathml_attr());
            }
            if let Some(d) = depth {
                let _ = write!(out, " depth=\"{}\"", d.to_mathml_attr());
            }
            out.push_str("/>");
        }
        MathNode::SubSup {
            base,
            sub,
            sup,
            limits_override,
        } => {
            let movable = match base.as_ref() {
                MathNode::Symbol { movable_limits, .. }
                | MathNode::Operator { movable_limits, .. } => *movable_limits,
                _ => false,
            };
            let use_under_over = limits_override.unwrap_or(display_mode && movable);
            match (sub, sup) {
                (Some(sb), Some(sp)) => {
                    let tag = if use_under_over {
                        "munderover"
                    } else {
                        "msubsup"
                    };
                    let _ = write!(out, "<{}>", tag);
                    emit_mathml_node(base, display_mode, inherited_variant, out);
                    emit_mathml_node(sb, false, inherited_variant, out);
                    emit_mathml_node(sp, false, inherited_variant, out);
                    let _ = write!(out, "</{}>", tag);
                }
                (Some(sb), None) => {
                    let tag = if use_under_over { "munder" } else { "msub" };
                    let _ = write!(out, "<{}>", tag);
                    emit_mathml_node(base, display_mode, inherited_variant, out);
                    emit_mathml_node(sb, false, inherited_variant, out);
                    let _ = write!(out, "</{}>", tag);
                }
                (None, Some(sp)) => {
                    let tag = if use_under_over { "mover" } else { "msup" };
                    let _ = write!(out, "<{}>", tag);
                    emit_mathml_node(base, display_mode, inherited_variant, out);
                    emit_mathml_node(sp, false, inherited_variant, out);
                    let _ = write!(out, "</{}>", tag);
                }
                (None, None) => {
                    emit_mathml_node(base, display_mode, inherited_variant, out);
                }
            }
        }
        MathNode::Fraction {
            numer,
            denom,
            has_bar,
            ..
        } => {
            if *has_bar {
                out.push_str("<mfrac>");
            } else {
                out.push_str("<mfrac linethickness=\"0\">");
            }
            emit_mathml_node(numer, false, inherited_variant, out);
            emit_mathml_node(denom, false, inherited_variant, out);
            out.push_str("</mfrac>");
        }
        MathNode::ExtendedFraction {
            numer,
            denom,
            bevelled,
            line_thickness,
            line_thickness_scale,
            ..
        } => {
            out.push_str("<mfrac");
            if *bevelled {
                out.push_str(" bevelled=\"true\"");
            }
            if let Some(lt) = line_thickness {
                let _ = write!(out, " linethickness=\"{}\"", lt.to_mathml_attr());
            } else if let Some(scale) = line_thickness_scale {
                if *scale <= 0.0 {
                    out.push_str(" linethickness=\"0\"");
                } else {
                    let pct = (*scale * 100.0).round() as i32;
                    let _ = write!(out, " linethickness=\"{}%\"", pct);
                }
            }
            out.push('>');
            emit_mathml_node(numer, false, inherited_variant, out);
            emit_mathml_node(denom, false, inherited_variant, out);
            out.push_str("</mfrac>");
        }
        MathNode::Radical { degree, radicand } => {
            if let Some(deg) = degree {
                out.push_str("<mroot>");
                emit_mathml_node(radicand, display_mode, inherited_variant, out);
                emit_mathml_node(deg, false, inherited_variant, out);
                out.push_str("</mroot>");
            } else {
                out.push_str("<msqrt>");
                emit_mathml_node(radicand, display_mode, inherited_variant, out);
                out.push_str("</msqrt>");
            }
        }
        MathNode::Accent { kind, base } => match kind {
            AccentKind::Boxed => {
                out.push_str("<menclose notation=\"box\">");
                emit_mathml_node(base, display_mode, inherited_variant, out);
                out.push_str("</menclose>");
            }
            AccentKind::Cancel => {
                out.push_str("<menclose notation=\"updiagonalstrike\">");
                emit_mathml_node(base, display_mode, inherited_variant, out);
                out.push_str("</menclose>");
            }
            AccentKind::BackCancel => {
                out.push_str("<menclose notation=\"downdiagonalstrike\">");
                emit_mathml_node(base, display_mode, inherited_variant, out);
                out.push_str("</menclose>");
            }
            AccentKind::CrossCancel => {
                out.push_str("<menclose notation=\"updiagonalstrike downdiagonalstrike\">");
                emit_mathml_node(base, display_mode, inherited_variant, out);
                out.push_str("</menclose>");
            }
            AccentKind::Phantom | AccentKind::HPhantom | AccentKind::VPhantom => {
                out.push_str("<mphantom>");
                emit_mathml_node(base, display_mode, inherited_variant, out);
                out.push_str("</mphantom>");
            }
            _ => {
                let tag = if kind.is_under() { "munder" } else { "mover" };
                let _ = write!(out, "<{} accent=\"true\">", tag);
                emit_mathml_node(base, display_mode, inherited_variant, out);
                let _ = write!(out, "<mo>{}</mo></{}>", kind.mathml_glyph(), tag);
            }
        },
        MathNode::LeftRight { left, right, body } => {
            out.push_str("<mrow>");
            if *left != DelimiterKind::DotNone {
                let _ = write!(
                    out,
                    "<mo stretchy=\"true\">{}</mo>",
                    escape_mathml_text(left.unicode_glyph())
                );
            }
            emit_mathml_node(body, display_mode, inherited_variant, out);
            if *right != DelimiterKind::DotNone {
                let _ = write!(
                    out,
                    "<mo stretchy=\"true\">{}</mo>",
                    escape_mathml_text(right.unicode_glyph())
                );
            }
            out.push_str("</mrow>");
        }
        MathNode::Matrix { env, rows } => {
            let (ld, rd) = env.surrounding_delimiters();
            out.push_str("<mrow>");
            if ld != DelimiterKind::DotNone {
                let _ = write!(
                    out,
                    "<mo stretchy=\"true\">{}</mo>",
                    escape_mathml_text(ld.unicode_glyph())
                );
            }
            out.push_str("<mtable>");
            for row in rows {
                out.push_str("<mtr>");
                for cell in row {
                    out.push_str("<mtd>");
                    emit_mathml_node(cell, false, inherited_variant, out);
                    out.push_str("</mtd>");
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable>");
            if rd != DelimiterKind::DotNone {
                let _ = write!(
                    out,
                    "<mo stretchy=\"true\">{}</mo>",
                    escape_mathml_text(rd.unicode_glyph())
                );
            }
            out.push_str("</mrow>");
        }
        MathNode::ColorStyled { rgba, inner } => {
            let r = (rgba >> 24) & 0xFF;
            let g = (rgba >> 16) & 0xFF;
            let b = (rgba >> 8) & 0xFF;
            let _ = write!(out, "<mstyle mathcolor=\"#{:02X}{:02X}{:02X}\">", r, g, b);
            emit_mathml_node(inner, display_mode, inherited_variant, out);
            out.push_str("</mstyle>");
        }
        MathNode::StyleGroup { attrs, inner } => {
            out.push_str("<mstyle");
            if let Some(lvl) = attrs.style_level {
                match lvl {
                    MathStyleLevel::Display => out.push_str(" displaystyle=\"true\""),
                    MathStyleLevel::Text => out.push_str(" displaystyle=\"false\""),
                    MathStyleLevel::Script => out.push_str(" scriptlevel=\"1\""),
                    MathStyleLevel::ScriptScript => out.push_str(" scriptlevel=\"2\""),
                }
            }
            if let Some(pt) = attrs.size_pt {
                let _ = write!(out, " mathsize=\"{:.2}pt\"", pt);
            } else if let Some(sc) = attrs.size_scale {
                let pct = (sc * 100.0).round() as i32;
                let _ = write!(out, " mathsize=\"{}%\"", pct);
            }
            if let Some(rgba) = attrs.color_rgba {
                let _ = write!(
                    out,
                    " mathcolor=\"#{:02X}{:02X}{:02X}\"",
                    (rgba >> 24) & 0xFF,
                    (rgba >> 16) & 0xFF,
                    (rgba >> 8) & 0xFF
                );
            }
            if let Some(rgba) = attrs.background_rgba {
                let _ = write!(
                    out,
                    " mathbackground=\"#{:02X}{:02X}{:02X}\"",
                    (rgba >> 24) & 0xFF,
                    (rgba >> 16) & 0xFF,
                    (rgba >> 8) & 0xFF
                );
            }
            if let Some(v) = attrs.variant {
                let _ = write!(out, " mathvariant=\"{}\"", v.mathml_attr());
            }
            out.push('>');
            let next_disp = match attrs.style_level {
                Some(MathStyleLevel::Display) => true,
                Some(
                    MathStyleLevel::Text | MathStyleLevel::Script | MathStyleLevel::ScriptScript,
                ) => false,
                None => display_mode,
            };
            emit_mathml_node(inner, next_disp, attrs.variant.or(inherited_variant), out);
            out.push_str("</mstyle>");
        }
        MathNode::Operator {
            text,
            movable_limits,
            large_op,
            lspace,
            rspace,
            ..
        } => {
            out.push_str("<mo");
            if let Some(ls) = lspace {
                let _ = write!(out, " lspace=\"{}\"", ls.to_mathml_attr());
            }
            if let Some(rs) = rspace {
                let _ = write!(out, " rspace=\"{}\"", rs.to_mathml_attr());
            }
            if *movable_limits {
                out.push_str(" movablelimits=\"true\"");
            }
            if let Some(lo) = large_op {
                let _ = write!(out, " largeop=\"{}\"", if *lo { "true" } else { "false" });
            }
            let _ = write!(out, ">{}</mo>", escape_mathml_text(text));
        }
        MathNode::SizedDelimiter { kind, size, .. } => {
            if *kind != DelimiterKind::DotNone {
                let h = size.height_em();
                let _ = write!(
                    out,
                    "<mo stretchy=\"true\" minsize=\"{:.2}em\" maxsize=\"{:.2}em\">{}</mo>",
                    h,
                    h,
                    escape_mathml_text(kind.unicode_glyph())
                );
            }
        }
        MathNode::MultiScripts {
            base,
            post_scripts,
            pre_scripts,
        } => {
            out.push_str("<mmultiscripts>");
            emit_mathml_node(base, display_mode, inherited_variant, out);
            for pair in post_scripts {
                if let Some(ref sb) = pair.sub {
                    emit_mathml_node(sb, false, inherited_variant, out);
                } else {
                    out.push_str("<none/>");
                }
                if let Some(ref sp) = pair.sup {
                    emit_mathml_node(sp, false, inherited_variant, out);
                } else {
                    out.push_str("<none/>");
                }
            }
            if !pre_scripts.is_empty() {
                out.push_str("<mprescripts/>");
                for pair in pre_scripts {
                    if let Some(ref sb) = pair.sub {
                        emit_mathml_node(sb, false, inherited_variant, out);
                    } else {
                        out.push_str("<none/>");
                    }
                    if let Some(ref sp) = pair.sup {
                        emit_mathml_node(sp, false, inherited_variant, out);
                    } else {
                        out.push_str("<none/>");
                    }
                }
            }
            out.push_str("</mmultiscripts>");
        }
        MathNode::StyledMatrix { env, rows, attrs } => {
            let (ld, rd) = env.surrounding_delimiters();
            out.push_str("<mrow>");
            if ld != DelimiterKind::DotNone {
                let _ = write!(
                    out,
                    "<mo stretchy=\"true\">{}</mo>",
                    escape_mathml_text(ld.unicode_glyph())
                );
            }
            out.push_str("<mtable");
            if !attrs.column_align.is_empty() {
                out.push_str(" columnalign=\"");
                for (i, a) in attrs.column_align.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(a.as_mathml_str());
                }
                out.push('"');
            }
            if !attrs.row_align.is_empty() {
                out.push_str(" rowalign=\"");
                for (i, a) in attrs.row_align.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(a.as_mathml_str());
                }
                out.push('"');
            }
            if !attrs.column_spacing.is_empty() {
                out.push_str(" columnspacing=\"");
                for (i, s) in attrs.column_spacing.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(&s.to_mathml_attr());
                }
                out.push('"');
            }
            if !attrs.row_spacing.is_empty() {
                out.push_str(" rowspacing=\"");
                for (i, s) in attrs.row_spacing.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(&s.to_mathml_attr());
                }
                out.push('"');
            }
            out.push('>');
            for row in rows {
                out.push_str("<mtr>");
                for cell in row {
                    out.push_str("<mtd>");
                    emit_mathml_node(cell, false, inherited_variant, out);
                    out.push_str("</mtd>");
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable>");
            if rd != DelimiterKind::DotNone {
                let _ = write!(
                    out,
                    "<mo stretchy=\"true\">{}</mo>",
                    escape_mathml_text(rd.unicode_glyph())
                );
            }
            out.push_str("</mrow>");
        }
    }
}

#[derive(Debug, Clone)]
struct SimpleXmlElem {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<SimpleXmlElem>,
}

impl SimpleXmlElem {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

pub fn parse_mathml_equation(
    xml: &str,
    budget: &SecurityBudget,
) -> Result<(MathNode, Option<String>, bool), EquationError> {
    budget.validate()?;
    let mut reader = XmlCursor {
        src: xml.trim(),
        pos: 0,
        nodes: 0,
        budget,
    };
    let root = reader.parse_element(1)?;
    let display_mode = root
        .attr("display")
        .is_some_and(|d| d.eq_ignore_ascii_case("block"));
    let mut tex_annotation = None;
    let ast = convert_mathml_elem(&root, &mut tex_annotation, 1, budget)?;
    Ok((ast, tex_annotation, display_mode))
}

struct XmlCursor<'a> {
    src: &'a str,
    pos: usize,
    nodes: usize,
    budget: &'a SecurityBudget,
}

impl<'a> XmlCursor<'a> {
    fn skip_misc(&mut self) {
        loop {
            while self.pos < self.src.len() && self.src.as_bytes()[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.src[self.pos..].starts_with("<?") {
                if let Some(end) = self.src[self.pos..].find("?>") {
                    self.pos += end + 2;
                    continue;
                }
            }
            break;
        }
    }

    fn parse_element(&mut self, depth: usize) -> Result<SimpleXmlElem, EquationError> {
        self.budget.check_equation_ast_depth(depth)?;
        self.nodes = self.nodes.saturating_add(1);
        self.budget.check_equation_nodes(self.nodes)?;
        self.skip_misc();

        if !self.src[self.pos..].starts_with('<') {
            return Err(EquationError::Syntax {
                offset: self.pos,
                message: "expected '<' starting MathML tag".to_string(),
            });
        }
        self.pos += 1;
        let tag_start = self.pos;
        while self.pos < self.src.len() {
            let b = self.src.as_bytes()[self.pos];
            if b.is_ascii_whitespace() || b == b'>' || b == b'/' {
                break;
            }
            self.pos += 1;
        }
        let raw_tag = &self.src[tag_start..self.pos];
        let local_tag = raw_tag
            .rsplit_once(':')
            .map(|(_, l)| l)
            .unwrap_or(raw_tag)
            .to_string();

        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            while self.pos < self.src.len() && self.src.as_bytes()[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos >= self.src.len() {
                return Err(EquationError::Syntax {
                    offset: self.pos,
                    message: "unclosed MathML start tag".to_string(),
                });
            }
            if self.src[self.pos..].starts_with("/>") {
                self.pos += 2;
                self_closing = true;
                break;
            }
            if self.src.as_bytes()[self.pos] == b'>' {
                self.pos += 1;
                break;
            }
            let k_start = self.pos;
            while self.pos < self.src.len() {
                let b = self.src.as_bytes()[self.pos];
                if b == b'=' || b.is_ascii_whitespace() || b == b'>' || b == b'/' {
                    break;
                }
                self.pos += 1;
            }
            let key = self.src[k_start..self.pos].to_string();
            while self.pos < self.src.len() && self.src.as_bytes()[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            let mut val = String::new();
            if self.pos < self.src.len() && self.src.as_bytes()[self.pos] == b'=' {
                self.pos += 1;
                while self.pos < self.src.len()
                    && self.src.as_bytes()[self.pos].is_ascii_whitespace()
                {
                    self.pos += 1;
                }
                if self.pos < self.src.len() {
                    let quote = self.src.as_bytes()[self.pos];
                    if quote == b'"' || quote == b'\'' {
                        self.pos += 1;
                        let v_start = self.pos;
                        while self.pos < self.src.len() && self.src.as_bytes()[self.pos] != quote {
                            self.pos += 1;
                        }
                        val = unescape_mathml_entities(&self.src[v_start..self.pos]);
                        if self.pos < self.src.len() {
                            self.pos += 1;
                        }
                    }
                }
            }
            if !key.is_empty() {
                attrs.push((key, val));
            }
        }

        if self_closing {
            return Ok(SimpleXmlElem {
                tag: local_tag,
                attrs,
                text: String::new(),
                children: Vec::new(),
            });
        }

        let mut text = String::new();
        let mut children = Vec::new();
        loop {
            if self.pos >= self.src.len() {
                return Err(EquationError::Syntax {
                    offset: self.pos,
                    message: format!("missing closing tag for <{}>", local_tag),
                });
            }
            if self.src[self.pos..].starts_with("</") {
                if let Some(gt) = self.src[self.pos..].find('>') {
                    self.pos += gt + 1;
                    break;
                } else {
                    return Err(EquationError::Syntax {
                        offset: self.pos,
                        message: "malformed closing tag".to_string(),
                    });
                }
            }
            if self.src.as_bytes()[self.pos] == b'<' {
                let child = self.parse_element(depth + 1)?;
                children.push(child);
            } else {
                let t_start = self.pos;
                while self.pos < self.src.len() && self.src.as_bytes()[self.pos] != b'<' {
                    self.pos += 1;
                }
                let seg = unescape_mathml_entities(self.src[t_start..self.pos].trim());
                if !seg.is_empty() {
                    text.push_str(&seg);
                }
            }
        }

        Ok(SimpleXmlElem {
            tag: local_tag,
            attrs,
            text,
            children,
        })
    }
}

fn convert_mathml_elem(
    elem: &SimpleXmlElem,
    out_tex: &mut Option<String>,
    depth: usize,
    budget: &SecurityBudget,
) -> Result<MathNode, EquationError> {
    budget.check_equation_ast_depth(depth)?;
    match elem.tag.as_str() {
        "math" | "mrow" | "mstyle" | "mpadded" | "mtd" => {
            let first_stretchy = elem
                .children
                .first()
                .filter(|c| c.tag == "mo" && c.attr("stretchy") == Some("true"))
                .and_then(|c| DelimiterKind::from_latex_token(c.text.trim()));
            let last_stretchy = if elem.children.len() >= 2 {
                elem.children
                    .last()
                    .filter(|c| c.tag == "mo" && c.attr("stretchy") == Some("true"))
                    .and_then(|c| DelimiterKind::from_latex_token(c.text.trim()))
            } else {
                None
            };

            let node = if first_stretchy.is_some() || last_stretchy.is_some() {
                let left_d = first_stretchy.unwrap_or(DelimiterKind::DotNone);
                let right_d = last_stretchy.unwrap_or(DelimiterKind::DotNone);
                let start_i = usize::from(first_stretchy.is_some());
                let end_i = elem
                    .children
                    .len()
                    .saturating_sub(usize::from(last_stretchy.is_some()));
                let mut mid_items = Vec::with_capacity(end_i.saturating_sub(start_i));
                for ch in &elem.children[start_i..end_i] {
                    mid_items.push(convert_mathml_elem(ch, out_tex, depth + 1, budget)?);
                }
                if mid_items.len() == 1
                    && matches!(
                        mid_items[0],
                        MathNode::Matrix { .. } | MathNode::StyledMatrix { .. }
                    )
                {
                    let env = match (left_d, right_d) {
                        (DelimiterKind::ParenL, DelimiterKind::ParenR) => MatrixEnvKind::Paren,
                        (DelimiterKind::BracketL, DelimiterKind::BracketR) => {
                            MatrixEnvKind::Bracket
                        }
                        (DelimiterKind::BraceL, DelimiterKind::BraceR) => MatrixEnvKind::Brace,
                        (DelimiterKind::Pipe, DelimiterKind::Pipe) => MatrixEnvKind::VBar,
                        (DelimiterKind::DoublePipe, DelimiterKind::DoublePipe) => {
                            MatrixEnvKind::DoubleVBar
                        }
                        (DelimiterKind::BraceL, DelimiterKind::DotNone) => MatrixEnvKind::Cases,
                        _ => MatrixEnvKind::Plain,
                    };
                    match mid_items.pop() {
                        Some(MathNode::Matrix { rows, .. }) => MathNode::Matrix { env, rows },
                        Some(MathNode::StyledMatrix { rows, attrs, .. }) => {
                            MathNode::StyledMatrix { env, rows, attrs }
                        }
                        _ => MathNode::Row(Vec::new()),
                    }
                } else {
                    let body = if mid_items.len() == 1 {
                        mid_items.pop().unwrap_or_else(|| MathNode::Row(Vec::new()))
                    } else {
                        MathNode::Row(mid_items)
                    };
                    MathNode::LeftRight {
                        left: left_d,
                        right: right_d,
                        body: Box::new(body),
                    }
                }
            } else {
                let mut items: Vec<MathNode> = Vec::with_capacity(elem.children.len());
                for ch in &elem.children {
                    let parsed = convert_mathml_elem(ch, out_tex, depth + 1, budget)?;
                    let attached = match parsed {
                        MathNode::SubSup {
                            base,
                            sub,
                            sup,
                            limits_override,
                        } if matches!(&*base, MathNode::Row(v) if v.is_empty()) => {
                            if let Some(prev) = items.pop() {
                                MathNode::SubSup {
                                    base: Box::new(prev),
                                    sub,
                                    sup,
                                    limits_override,
                                }
                            } else {
                                MathNode::SubSup {
                                    base,
                                    sub,
                                    sup,
                                    limits_override,
                                }
                            }
                        }
                        other => other,
                    };
                    items.push(attached);
                }
                if items.len() == 1 {
                    items.pop().unwrap_or_else(|| MathNode::Row(Vec::new()))
                } else {
                    MathNode::Row(items)
                }
            };
            let style_attrs = parse_mstyle_attrs(elem);
            if !style_attrs.is_empty() {
                if style_attrs.color_rgba.is_some()
                    && style_attrs.background_rgba.is_none()
                    && style_attrs.size_scale.is_none()
                    && style_attrs.size_pt.is_none()
                    && style_attrs.variant.is_none()
                    && style_attrs.style_level.is_none()
                {
                    if let Some(rgba) = style_attrs.color_rgba {
                        return Ok(MathNode::ColorStyled {
                            rgba,
                            inner: Box::new(node),
                        });
                    }
                }
                return Ok(MathNode::StyleGroup {
                    attrs: style_attrs,
                    inner: Box::new(node),
                });
            }
            Ok(node)
        }
        "semantics" => {
            for ch in &elem.children {
                if ch.tag == "annotation"
                    && ch
                        .attr("encoding")
                        .is_none_or(|e| e.contains("tex") || e.contains("TeX"))
                {
                    *out_tex = Some(ch.text.clone());
                }
            }
            if let Some(first) = elem.children.first() {
                convert_mathml_elem(first, out_tex, depth + 1, budget)
            } else {
                Ok(MathNode::Row(Vec::new()))
            }
        }
        "mi" => {
            let explicit_variant = elem
                .attr("mathvariant")
                .and_then(MathFontVariant::from_mathml_attr);
            let upright = match explicit_variant {
                Some(MathFontVariant::Roman) => true,
                Some(MathFontVariant::Italic | MathFontVariant::BoldItalic) => false,
                Some(_) => true,
                None => elem.text.chars().count() > 1,
            };
            let class = if elem.text.chars().count() > 1 {
                AtomClass::Op
            } else {
                AtomClass::Ord
            };
            let sym = MathNode::Symbol {
                text: elem.text.clone(),
                class,
                movable_limits: matches!(elem.text.as_str(), "lim" | "max" | "min" | "sup" | "inf"),
                upright,
            };
            if let Some(variant) = explicit_variant {
                Ok(MathNode::Styled {
                    variant,
                    inner: Box::new(sym),
                })
            } else {
                Ok(sym)
            }
        }
        "mn" => Ok(MathNode::Number(elem.text.clone())),
        "mtext" => Ok(MathNode::TextRun(elem.text.clone())),
        "mspace" => {
            let width = elem
                .attr("width")
                .and_then(parse_mathml_length)
                .unwrap_or(MathLength::Em(0.0))
                .clamp_bounds(-2.0, 20.0, -24.0, 240.0);
            let height = elem
                .attr("height")
                .and_then(parse_mathml_length)
                .map(|l| l.clamp_bounds(0.0, 10.0, 0.0, 120.0));
            let depth = elem
                .attr("depth")
                .and_then(parse_mathml_length)
                .map(|l| l.clamp_bounds(0.0, 10.0, 0.0, 120.0));
            Ok(MathNode::SpaceLength {
                width,
                height,
                depth,
            })
        }
        "mo" => {
            let first_ch = elem.text.chars().next().unwrap_or('+');
            let (cls, _) = match elem.text.as_str() {
                "∑" | "∏" | "∐" | "⋃" | "⋂" => (AtomClass::Op, true),
                "∫" | "∬" | "∭" | "∮" => (AtomClass::Op, true),
                "±" | "∓" | "×" | "÷" | "·" | "⊕" | "⊗" => (AtomClass::Bin, true),
                "≤" | "≥" | "≠" | "≈" | "≡" | "→" | "⇒" | "∈" | "⊆" => {
                    (AtomClass::Rel, true)
                }
                _ => classify_ascii_math_char(first_ch),
            };
            let default_movable = matches!(elem.text.as_str(), "∑" | "∏" | "∐" | "⋃" | "⋂");
            let explicit_movable = elem.attr("movablelimits").and_then(parse_mathml_bool);
            let movable = explicit_movable.unwrap_or(default_movable);
            let large_op = elem.attr("largeop").and_then(parse_mathml_bool);
            let lspace = elem
                .attr("lspace")
                .and_then(parse_mathml_length)
                .map(|l| l.clamp_bounds(-1.0, 5.0, -12.0, 60.0));
            let rspace = elem
                .attr("rspace")
                .and_then(parse_mathml_length)
                .map(|l| l.clamp_bounds(-1.0, 5.0, -12.0, 60.0));
            if lspace.is_some()
                || rspace.is_some()
                || large_op.is_some()
                || explicit_movable.is_some()
            {
                Ok(MathNode::Operator {
                    text: elem.text.clone(),
                    class: cls,
                    movable_limits: movable,
                    large_op,
                    lspace,
                    rspace,
                })
            } else {
                Ok(MathNode::Symbol {
                    text: elem.text.clone(),
                    class: cls,
                    movable_limits: movable,
                    upright: true,
                })
            }
        }
        "mfrac" => {
            let numer = elem
                .children
                .first()
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .unwrap_or_else(|| MathNode::Row(Vec::new()));
            let denom = elem
                .children
                .get(1)
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .unwrap_or_else(|| MathNode::Row(Vec::new()));
            let bevelled = elem
                .attr("bevelled")
                .and_then(parse_mathml_bool)
                .unwrap_or(false);
            let (lt_len, lt_scale) = elem
                .attr("linethickness")
                .map(parse_linethickness)
                .unwrap_or((None, None));
            let is_zero_thickness =
                lt_scale.is_some_and(|s| s <= 0.0) || lt_len.is_some_and(|l| l.to_pt(12.0) <= 0.0);
            if bevelled
                || (lt_len.is_some() && !is_zero_thickness)
                || (lt_scale.is_some() && !is_zero_thickness)
            {
                Ok(MathNode::ExtendedFraction {
                    numer: Box::new(numer),
                    denom: Box::new(denom),
                    bevelled,
                    line_thickness: lt_len,
                    line_thickness_scale: lt_scale,
                    display_override: None,
                })
            } else {
                Ok(MathNode::Fraction {
                    numer: Box::new(numer),
                    denom: Box::new(denom),
                    has_bar: !is_zero_thickness,
                    display_override: None,
                })
            }
        }
        "msqrt" => {
            let mut items = Vec::with_capacity(elem.children.len());
            for c in &elem.children {
                items.push(convert_mathml_elem(c, out_tex, depth + 1, budget)?);
            }
            let rad = if items.len() == 1 {
                items.pop().unwrap_or_else(|| MathNode::Row(Vec::new()))
            } else {
                MathNode::Row(items)
            };
            Ok(MathNode::Radical {
                degree: None,
                radicand: Box::new(rad),
            })
        }
        "mroot" => {
            let rad = elem
                .children
                .first()
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .unwrap_or_else(|| MathNode::Row(Vec::new()));
            let deg = elem
                .children
                .get(1)
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .filter(|d| !matches!(d, MathNode::Row(items) if items.is_empty()));
            Ok(MathNode::Radical {
                degree: deg.map(Box::new),
                radicand: Box::new(rad),
            })
        }
        "msub" | "munder" => {
            let is_accent =
                elem.attr("accentunder") == Some("true") || elem.attr("accent") == Some("true");
            let base = elem
                .children
                .first()
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .unwrap_or_else(|| MathNode::Row(Vec::new()));
            if is_accent {
                return Ok(MathNode::Accent {
                    kind: AccentKind::Underline,
                    base: Box::new(base),
                });
            }
            let sub = elem
                .children
                .get(1)
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?;
            let base_movable = matches!(
                base,
                MathNode::Symbol {
                    movable_limits: true,
                    ..
                } | MathNode::Operator {
                    movable_limits: true,
                    ..
                }
            );
            Ok(MathNode::SubSup {
                base: Box::new(base),
                sub: sub.map(Box::new),
                sup: None,
                limits_override: if elem.tag == "munder" && !base_movable {
                    Some(true)
                } else {
                    None
                },
            })
        }
        "msup" | "mover" => {
            let is_accent = elem.attr("accent") == Some("true");
            let base = elem
                .children
                .first()
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .unwrap_or_else(|| MathNode::Row(Vec::new()));
            if is_accent {
                let glyph = elem.children.get(1).map(|c| c.text.as_str()).unwrap_or("^");
                let kind = match glyph {
                    "~" => AccentKind::Tilde,
                    "¯" => AccentKind::Bar,
                    "→" => AccentKind::Vec,
                    "˙" => AccentKind::Dot,
                    "¨" => AccentKind::Ddot,
                    "⏞" => AccentKind::Overbrace,
                    _ => AccentKind::Hat,
                };
                return Ok(MathNode::Accent {
                    kind,
                    base: Box::new(base),
                });
            }
            let sup = elem
                .children
                .get(1)
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?;
            let base_movable = matches!(
                base,
                MathNode::Symbol {
                    movable_limits: true,
                    ..
                } | MathNode::Operator {
                    movable_limits: true,
                    ..
                }
            );
            Ok(MathNode::SubSup {
                base: Box::new(base),
                sub: None,
                sup: sup.map(Box::new),
                limits_override: if elem.tag == "mover" && !base_movable {
                    Some(true)
                } else {
                    None
                },
            })
        }
        "msubsup" | "munderover" => {
            let base = elem
                .children
                .first()
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .unwrap_or_else(|| MathNode::Row(Vec::new()));
            let sub = elem
                .children
                .get(1)
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?;
            let sup = elem
                .children
                .get(2)
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?;
            let base_movable = matches!(
                base,
                MathNode::Symbol {
                    movable_limits: true,
                    ..
                } | MathNode::Operator {
                    movable_limits: true,
                    ..
                }
            );
            Ok(MathNode::SubSup {
                base: Box::new(base),
                sub: sub.map(Box::new),
                sup: sup.map(Box::new),
                limits_override: if elem.tag == "munderover" && !base_movable {
                    Some(true)
                } else {
                    None
                },
            })
        }
        "mfenced" => {
            let open_s = elem.attr("open").unwrap_or("(");
            let close_s = elem.attr("close").unwrap_or(")");
            let left = if open_s.is_empty() {
                DelimiterKind::DotNone
            } else {
                DelimiterKind::from_latex_token(open_s).unwrap_or(DelimiterKind::ParenL)
            };
            let right = if close_s.is_empty() {
                DelimiterKind::DotNone
            } else {
                DelimiterKind::from_latex_token(close_s).unwrap_or(DelimiterKind::ParenR)
            };
            let mut items = Vec::with_capacity(elem.children.len());
            for c in &elem.children {
                items.push(convert_mathml_elem(c, out_tex, depth + 1, budget)?);
            }
            Ok(MathNode::LeftRight {
                left,
                right,
                body: Box::new(MathNode::Row(items)),
            })
        }
        "menclose" => {
            let notation = elem.attr("notation").unwrap_or("box");
            let has_up = notation.contains("updiagonalstrike");
            let has_down = notation.contains("downdiagonalstrike");
            let kind = match (has_up, has_down) {
                (true, true) => AccentKind::CrossCancel,
                (true, false) => AccentKind::Cancel,
                (false, true) => AccentKind::BackCancel,
                (false, false) => AccentKind::Boxed,
            };
            let mut items = Vec::with_capacity(elem.children.len());
            for c in &elem.children {
                items.push(convert_mathml_elem(c, out_tex, depth + 1, budget)?);
            }
            let base = if items.len() == 1 {
                items.pop().unwrap_or_else(|| MathNode::Row(Vec::new()))
            } else {
                MathNode::Row(items)
            };
            Ok(MathNode::Accent {
                kind,
                base: Box::new(base),
            })
        }
        "mphantom" => {
            let mut items = Vec::with_capacity(elem.children.len());
            for c in &elem.children {
                items.push(convert_mathml_elem(c, out_tex, depth + 1, budget)?);
            }
            let base = if items.len() == 1 {
                items.pop().unwrap_or_else(|| MathNode::Row(Vec::new()))
            } else {
                MathNode::Row(items)
            };
            Ok(MathNode::Accent {
                kind: AccentKind::Phantom,
                base: Box::new(base),
            })
        }
        "mmultiscripts" => {
            let base = elem
                .children
                .first()
                .map(|c| convert_mathml_elem(c, out_tex, depth + 1, budget))
                .transpose()?
                .unwrap_or_else(|| MathNode::Row(Vec::new()));
            let mut post_scripts = Vec::new();
            let mut pre_scripts = Vec::new();
            let mut in_pre = false;
            let mut idx = 1usize;
            while idx < elem.children.len() {
                if elem.children[idx].tag == "mprescripts" {
                    in_pre = true;
                    idx += 1;
                    continue;
                }
                let sub_elem = &elem.children[idx];
                let sub_node = if sub_elem.tag == "none" {
                    None
                } else {
                    Some(convert_mathml_elem(sub_elem, out_tex, depth + 1, budget)?)
                };
                idx += 1;
                let sup_node =
                    if idx < elem.children.len() && elem.children[idx].tag != "mprescripts" {
                        let sup_elem = &elem.children[idx];
                        idx += 1;
                        if sup_elem.tag == "none" {
                            None
                        } else {
                            Some(convert_mathml_elem(sup_elem, out_tex, depth + 1, budget)?)
                        }
                    } else {
                        None
                    };
                let pair = MultiScriptPair {
                    sub: sub_node,
                    sup: sup_node,
                };
                if in_pre {
                    pre_scripts.push(pair);
                } else {
                    post_scripts.push(pair);
                }
            }
            Ok(MathNode::MultiScripts {
                base: Box::new(base),
                post_scripts,
                pre_scripts,
            })
        }
        "mtable" => {
            let mut rows = Vec::with_capacity(elem.children.len());
            for tr in &elem.children {
                if tr.tag == "mtr" || tr.tag == "mlabeledtr" {
                    let mut row_cells = Vec::with_capacity(tr.children.len());
                    for td in &tr.children {
                        if td.tag == "mtd" {
                            row_cells.push(convert_mathml_elem(td, out_tex, depth + 1, budget)?);
                        }
                    }
                    rows.push(row_cells);
                }
            }
            let attrs = parse_mtable_attrs(elem);
            if attrs.is_empty() {
                Ok(MathNode::Matrix {
                    env: MatrixEnvKind::Plain,
                    rows,
                })
            } else {
                Ok(MathNode::StyledMatrix {
                    env: MatrixEnvKind::Plain,
                    rows,
                    attrs,
                })
            }
        }
        _ => Ok(MathNode::Row(Vec::new())),
    }
}

fn parse_mathml_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_mathml_length(raw: &str) -> Option<MathLength> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let named_mu = match lower.as_str() {
        "veryverythinmathspace" => Some(1.0f32),
        "verythinmathspace" => Some(2.0),
        "thinmathspace" => Some(3.0),
        "mediummathspace" => Some(4.0),
        "thickmathspace" => Some(5.0),
        "verythickmathspace" => Some(6.0),
        "veryverythickmathspace" => Some(7.0),
        "negativeveryverythinmathspace" => Some(-1.0),
        "negativeverythinmathspace" => Some(-2.0),
        "negativethinmathspace" => Some(-3.0),
        "negativemediummathspace" => Some(-4.0),
        "negativethickmathspace" => Some(-5.0),
        "negativeverythickmathspace" => Some(-6.0),
        "negativeveryverythickmathspace" => Some(-7.0),
        _ => None,
    };
    if let Some(mu) = named_mu {
        return Some(MathLength::Em(mu / 18.0));
    }
    if let Some(num) = lower.strip_suffix("em") {
        let v: f32 = num.trim().parse().ok()?;
        return v.is_finite().then_some(MathLength::Em(v));
    }
    if let Some(num) = lower.strip_suffix("ex") {
        let v: f32 = num.trim().parse().ok()?;
        return v.is_finite().then_some(MathLength::Ex(v));
    }
    if let Some(num) = lower.strip_suffix("pt") {
        let v: f32 = num.trim().parse().ok()?;
        return v.is_finite().then_some(MathLength::Pt(v));
    }
    if let Some(num) = lower.strip_suffix("px") {
        let v: f32 = num.trim().parse().ok()?;
        return v.is_finite().then_some(MathLength::Px(v));
    }
    if let Some(num) = lower.strip_suffix("mu") {
        let v: f32 = num.trim().parse().ok()?;
        return v.is_finite().then_some(MathLength::Em(v / 18.0));
    }
    if let Some(num) = lower.strip_suffix('%') {
        let v: f32 = num.trim().parse().ok()?;
        return v.is_finite().then_some(MathLength::Em(v / 100.0));
    }
    let bare: f32 = lower.parse().ok()?;
    if bare.is_finite() && bare == 0.0 {
        Some(MathLength::Em(0.0))
    } else {
        None
    }
}

fn parse_linethickness(raw: &str) -> (Option<MathLength>, Option<f32>) {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "thin" => (None, Some(0.5)),
        "medium" => (None, Some(1.0)),
        "thick" => (None, Some(2.0)),
        "0" => (None, Some(0.0)),
        _ => {
            if let Some(pct) = lower.strip_suffix('%') {
                if let Ok(v) = pct.trim().parse::<f32>() {
                    if v.is_finite() {
                        return (None, Some((v / 100.0).clamp(0.0, 5.0)));
                    }
                }
            }
            if let Some(len) = parse_mathml_length(&lower) {
                return (Some(len.clamp_bounds(0.0, 0.5, 0.0, 6.0)), None);
            }
            (None, None)
        }
    }
}

fn parse_mstyle_attrs(elem: &SimpleXmlElem) -> StyleOverrideAttrs {
    let mut attrs = StyleOverrideAttrs::default();
    if let Some(col) = elem.attr("mathcolor").and_then(parse_color_spec_rgba_opt) {
        attrs.color_rgba = Some(col);
    }
    if let Some(bg) = elem
        .attr("mathbackground")
        .and_then(parse_color_spec_rgba_opt)
    {
        attrs.background_rgba = Some(bg);
    }
    if let Some(v) = elem
        .attr("mathvariant")
        .and_then(MathFontVariant::from_mathml_attr)
    {
        attrs.variant = Some(v);
    }
    if let Some(disp) = elem.attr("displaystyle").and_then(parse_mathml_bool) {
        attrs.style_level = Some(if disp {
            MathStyleLevel::Display
        } else {
            MathStyleLevel::Text
        });
    }
    if let Some(sl) = elem.attr("scriptlevel") {
        let trimmed = sl.trim();
        let parsed = match trimmed {
            "0" => Some(MathStyleLevel::Text),
            "1" | "+1" => Some(MathStyleLevel::Script),
            "2" | "+2" => Some(MathStyleLevel::ScriptScript),
            _ => None,
        };
        if let Some(lvl) = parsed {
            if attrs.style_level.is_none() || lvl != MathStyleLevel::Text {
                attrs.style_level = Some(lvl);
            }
        }
    }
    if let Some(ms) = elem.attr("mathsize") {
        let lower = ms.trim().to_ascii_lowercase();
        match lower.as_str() {
            "small" => attrs.size_scale = Some(0.75),
            "normal" => attrs.size_scale = Some(1.0),
            "big" => attrs.size_scale = Some(1.35),
            _ => {
                if let Some(pct) = lower.strip_suffix('%') {
                    if let Ok(v) = pct.trim().parse::<f32>() {
                        if v.is_finite() && v > 0.0 {
                            attrs.size_scale = Some((v / 100.0).clamp(0.25, 4.0));
                        }
                    }
                } else if let Some(len) = parse_mathml_length(&lower) {
                    match len {
                        MathLength::Em(v) if v > 0.0 => {
                            attrs.size_scale = Some(v.clamp(0.25, 4.0));
                        }
                        MathLength::Ex(v) if v > 0.0 => {
                            attrs.size_scale = Some((v * 0.45).clamp(0.25, 4.0));
                        }
                        MathLength::Pt(v) if v > 0.0 => {
                            attrs.size_pt = Some(v.clamp(4.0, 96.0));
                        }
                        MathLength::Px(v) if v > 0.0 => {
                            attrs.size_pt = Some((v * 0.75).clamp(4.0, 96.0));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    attrs
}

fn parse_mtable_attrs(elem: &SimpleXmlElem) -> TableLayoutAttrs {
    let mut attrs = TableLayoutAttrs::default();
    if let Some(ca) = elem.attr("columnalign") {
        for tok in ca.split_whitespace() {
            match tok.to_ascii_lowercase().as_str() {
                "left" => attrs.column_align.push(ColumnAlign::Left),
                "center" => attrs.column_align.push(ColumnAlign::Center),
                "right" => attrs.column_align.push(ColumnAlign::Right),
                _ => {}
            }
        }
    }
    if let Some(ra) = elem.attr("rowalign") {
        for tok in ra.split_whitespace() {
            match tok.to_ascii_lowercase().as_str() {
                "top" => attrs.row_align.push(RowAlign::Top),
                "bottom" => attrs.row_align.push(RowAlign::Bottom),
                "center" => attrs.row_align.push(RowAlign::Center),
                "baseline" => attrs.row_align.push(RowAlign::Baseline),
                "axis" => attrs.row_align.push(RowAlign::Axis),
                _ => {}
            }
        }
    }
    if let Some(cs) = elem.attr("columnspacing") {
        for tok in cs.split_whitespace() {
            if let Some(len) = parse_mathml_length(tok) {
                attrs
                    .column_spacing
                    .push(len.clamp_bounds(0.0, 6.0, 0.0, 72.0));
            }
        }
    }
    if let Some(rs) = elem.attr("rowspacing") {
        for tok in rs.split_whitespace() {
            if let Some(len) = parse_mathml_length(tok) {
                attrs
                    .row_spacing
                    .push(len.clamp_bounds(0.0, 6.0, 0.0, 72.0));
            }
        }
    }
    attrs
}
