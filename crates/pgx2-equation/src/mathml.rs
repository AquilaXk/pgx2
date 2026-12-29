#![forbid(unsafe_code)]

use crate::latex_parser::{EquationError, MathNode, MatrixEnvKind};
use crate::symbols::{
    classify_ascii_math_char, map_styled_unicode_string, AccentKind, AtomClass, DelimiterKind,
    MathFontVariant,
};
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
        MathNode::SubSup {
            base,
            sub,
            sup,
            limits_override,
        } => {
            let movable = match base.as_ref() {
                MathNode::Symbol { movable_limits, .. } => *movable_limits,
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
                if mid_items.len() == 1 && matches!(mid_items[0], MathNode::Matrix { .. }) {
                    if let Some(MathNode::Matrix { rows, .. }) = mid_items.pop() {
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
                        MathNode::Matrix { env, rows }
                    } else {
                        MathNode::Row(Vec::new())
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
            if let Some(col_str) = elem.attr("mathcolor") {
                if let Some(hex) = col_str.strip_prefix('#') {
                    if hex.len() == 6 {
                        if let Ok(rgb) = u32::from_str_radix(hex, 16) {
                            return Ok(MathNode::ColorStyled {
                                rgba: (rgb << 8) | 0xFF,
                                inner: Box::new(node),
                            });
                        }
                    }
                }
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
            let upright = elem
                .attr("mathvariant")
                .map_or(elem.text.chars().count() > 1, |v| v == "normal");
            let class = if elem.text.chars().count() > 1 {
                AtomClass::Op
            } else {
                AtomClass::Ord
            };
            Ok(MathNode::Symbol {
                text: elem.text.clone(),
                class,
                movable_limits: matches!(elem.text.as_str(), "lim" | "max" | "min" | "sup" | "inf"),
                upright,
            })
        }
        "mn" => Ok(MathNode::Number(elem.text.clone())),
        "mtext" => Ok(MathNode::TextRun(elem.text.clone())),
        "mspace" => Ok(MathNode::SpaceMu(4)),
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
            let movable = matches!(elem.text.as_str(), "∑" | "∏" | "∐" | "⋃" | "⋂");
            Ok(MathNode::Symbol {
                text: elem.text.clone(),
                class: cls,
                movable_limits: movable,
                upright: true,
            })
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
            let has_bar = elem.attr("linethickness") != Some("0");
            Ok(MathNode::Fraction {
                numer: Box::new(numer),
                denom: Box::new(denom),
                has_bar,
                display_override: None,
            })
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
            Ok(MathNode::Matrix {
                env: MatrixEnvKind::Plain,
                rows,
            })
        }
        _ => Ok(MathNode::Row(Vec::new())),
    }
}
