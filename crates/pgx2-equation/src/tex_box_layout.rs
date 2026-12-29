#![forbid(unsafe_code)]

use crate::latex_parser::{MathNode, MatrixEnvKind};
use crate::symbols::{
    build_radical_sign_svg_path, build_stretchy_delimiter_svg_path, map_styled_unicode_string,
    AccentKind, AtomClass, DelimiterKind, MathFontVariant,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathStyleLevel {
    Display,
    Text,
    Script,
    ScriptScript,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MathStyle {
    pub level: MathStyleLevel,
    pub cramped: bool,
}

impl MathStyle {
    pub const DISPLAY: Self = Self {
        level: MathStyleLevel::Display,
        cramped: false,
    };
    pub const TEXT: Self = Self {
        level: MathStyleLevel::Text,
        cramped: false,
    };

    pub const fn scale_factor(self) -> f32 {
        match self.level {
            MathStyleLevel::Display | MathStyleLevel::Text => 1.0,
            MathStyleLevel::Script => 0.71,
            MathStyleLevel::ScriptScript => 0.52,
        }
    }

    pub const fn is_script_or_smaller(self) -> bool {
        matches!(
            self.level,
            MathStyleLevel::Script | MathStyleLevel::ScriptScript
        )
    }

    pub const fn as_cramped(self) -> Self {
        Self {
            level: self.level,
            cramped: true,
        }
    }

    pub const fn fraction_numer(self) -> Self {
        match self.level {
            MathStyleLevel::Display => Self {
                level: MathStyleLevel::Text,
                cramped: self.cramped,
            },
            MathStyleLevel::Text => Self {
                level: MathStyleLevel::Script,
                cramped: self.cramped,
            },
            MathStyleLevel::Script | MathStyleLevel::ScriptScript => Self {
                level: MathStyleLevel::ScriptScript,
                cramped: self.cramped,
            },
        }
    }

    pub const fn fraction_denom(self) -> Self {
        self.fraction_numer().as_cramped()
    }

    pub const fn superscript(self) -> Self {
        match self.level {
            MathStyleLevel::Display | MathStyleLevel::Text => Self {
                level: MathStyleLevel::Script,
                cramped: self.cramped,
            },
            MathStyleLevel::Script | MathStyleLevel::ScriptScript => Self {
                level: MathStyleLevel::ScriptScript,
                cramped: self.cramped,
            },
        }
    }

    pub const fn subscript(self) -> Self {
        self.superscript().as_cramped()
    }
}

pub const TEX_ATOM_SPACING_BITLUT: [u32; 8] = [
    0x2000_4310,
    0x2000_4011,
    0x3003_0033,
    0x4004_0044,
    0x0000_0000,
    0x2000_4310,
    0x2222_2022,
    0x2202_4312,
];

#[inline]
pub fn lookup_atom_spacing_mu_bitlut(left: AtomClass, right: AtomClass, style: MathStyle) -> i16 {
    let code = (TEX_ATOM_SPACING_BITLUT[left as usize] >> ((right as usize) << 2)) & 0xF;
    match code {
        0 => 0,
        1 => 3,
        2 => {
            if style.is_script_or_smaller() {
                0
            } else {
                3
            }
        }
        3 => {
            if style.is_script_or_smaller() {
                0
            } else {
                4
            }
        }
        4 => {
            if style.is_script_or_smaller() {
                0
            } else {
                5
            }
        }
        _ => 0,
    }
}

pub fn naive_atom_spacing_mu(left: AtomClass, right: AtomClass, style: MathStyle) -> i16 {
    let non_script = !style.is_script_or_smaller();
    match (left, right) {
        (AtomClass::Ord, AtomClass::Op) => 3,
        (AtomClass::Ord, AtomClass::Bin) if non_script => 4,
        (AtomClass::Ord, AtomClass::Rel) if non_script => 5,
        (AtomClass::Ord, AtomClass::Inner) if non_script => 3,
        (AtomClass::Op, AtomClass::Ord) => 3,
        (AtomClass::Op, AtomClass::Op) => 3,
        (AtomClass::Op, AtomClass::Rel) if non_script => 5,
        (AtomClass::Op, AtomClass::Inner) if non_script => 3,
        (AtomClass::Bin, AtomClass::Ord) if non_script => 4,
        (AtomClass::Bin, AtomClass::Op) if non_script => 4,
        (AtomClass::Bin, AtomClass::Open) if non_script => 4,
        (AtomClass::Bin, AtomClass::Inner) if non_script => 4,
        (AtomClass::Rel, AtomClass::Ord) if non_script => 5,
        (AtomClass::Rel, AtomClass::Op) if non_script => 5,
        (AtomClass::Rel, AtomClass::Open) if non_script => 5,
        (AtomClass::Rel, AtomClass::Inner) if non_script => 5,
        (AtomClass::Close, AtomClass::Op) => 3,
        (AtomClass::Close, AtomClass::Bin) if non_script => 4,
        (AtomClass::Close, AtomClass::Rel) if non_script => 5,
        (AtomClass::Close, AtomClass::Inner) if non_script => 3,
        (AtomClass::Punct, AtomClass::Ord) if non_script => 3,
        (AtomClass::Punct, AtomClass::Op) if non_script => 3,
        (AtomClass::Punct, AtomClass::Rel) if non_script => 3,
        (AtomClass::Punct, AtomClass::Open) if non_script => 3,
        (AtomClass::Punct, AtomClass::Close) if non_script => 3,
        (AtomClass::Punct, AtomClass::Punct) if non_script => 3,
        (AtomClass::Punct, AtomClass::Inner) if non_script => 3,
        (AtomClass::Inner, AtomClass::Ord) if non_script => 3,
        (AtomClass::Inner, AtomClass::Op) => 3,
        (AtomClass::Inner, AtomClass::Bin) if non_script => 4,
        (AtomClass::Inner, AtomClass::Rel) if non_script => 5,
        (AtomClass::Inner, AtomClass::Open) if non_script => 3,
        (AtomClass::Inner, AtomClass::Punct) if non_script => 3,
        (AtomClass::Inner, AtomClass::Inner) if non_script => 3,
        _ => 0,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LocalMathCmd {
    Glyph {
        x: f32,
        y_baseline_rel: f32,
        text: String,
        font_size_pt: f32,
        italic: bool,
        bold: bool,
        monospace: bool,
        sans_serif: bool,
        color_rgba: u32,
    },
    Rule {
        x: f32,
        y_rel: f32,
        width: f32,
        thickness: f32,
        color_rgba: u32,
    },
    StrokePath {
        x_off: f32,
        y_off: f32,
        path_d: String,
        stroke_width: f32,
        color_rgba: u32,
    },
}

#[derive(Debug, Clone)]
struct MathBox {
    width: f32,
    ascent: f32,
    descent: f32,
    class: AtomClass,
    italic_corr: f32,
    cmds: Vec<LocalMathCmd>,
}

impl MathBox {
    fn empty() -> Self {
        Self {
            width: 0.0,
            ascent: 0.0,
            descent: 0.0,
            class: AtomClass::Ord,
            italic_corr: 0.0,
            cmds: Vec::new(),
        }
    }

    fn total_height(&self) -> f32 {
        self.ascent + self.descent
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EquationPrimitive {
    GlyphRun {
        x_pt: f32,
        y_baseline_pt: f32,
        text: String,
        font_size_pt: f32,
        italic: bool,
        bold: bool,
        monospace: bool,
        sans_serif: bool,
        color_rgba: u32,
    },
    RuleLine {
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        thickness_pt: f32,
        color_rgba: u32,
    },
    VectorPath {
        x_offset_pt: f32,
        y_offset_pt: f32,
        path_d: String,
        stroke_width_pt: f32,
        color_rgba: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TypesetEquation {
    pub width_pt: f32,
    pub ascent_pt: f32,
    pub descent_pt: f32,
    pub total_height_pt: f32,
    pub baseline_y_pt: f32,
    pub baseline_shift_pt: f32,
    pub math_axis_y_pt: f32,
    pub base_font_size_pt: f32,
    pub display_mode: bool,
    pub primitives: Vec<EquationPrimitive>,
}

#[derive(Debug, Clone, Copy)]
struct TypesetCtx {
    base_size_pt: f32,
    style: MathStyle,
    variant: Option<MathFontVariant>,
    color_rgba: u32,
}

impl TypesetCtx {
    fn font_size(self) -> f32 {
        (self.base_size_pt * self.style.scale_factor()).max(5.5)
    }

    fn math_axis(self) -> f32 {
        self.font_size() * 0.25
    }

    fn rule_thickness(self) -> f32 {
        (self.base_size_pt * 0.060).max(0.70)
    }

    fn mu_to_pt(self, mu: i16) -> f32 {
        (self.font_size() / 18.0) * (mu as f32)
    }
}

pub fn typeset_math_node(
    root: &MathNode,
    base_font_size_pt: f32,
    display_mode: bool,
    default_color_rgba: u32,
) -> TypesetEquation {
    let base_pt = base_font_size_pt.clamp(6.0, 96.0);
    let ctx = TypesetCtx {
        base_size_pt: base_pt,
        style: if display_mode {
            MathStyle::DISPLAY
        } else {
            MathStyle::TEXT
        },
        variant: None,
        color_rgba: default_color_rgba,
    };

    let mbox = layout_node(root, ctx);
    let pad_x = 1.5f32;
    let pad_y = 0.5f32;
    let ascent = mbox.ascent.max(base_pt * 0.72) + pad_y;
    let descent = mbox.descent.max(base_pt * 0.20) + pad_y;
    let width = (mbox.width + pad_x * 2.0).max(4.0);
    let baseline_y = ascent;
    let math_axis_y = baseline_y - base_pt * 0.25;

    let mut primitives = Vec::with_capacity(mbox.cmds.len());
    flatten_cmds(&mbox.cmds, pad_x, baseline_y, &mut primitives);

    TypesetEquation {
        width_pt: width,
        ascent_pt: ascent,
        descent_pt: descent,
        total_height_pt: ascent + descent,
        baseline_y_pt: baseline_y,
        baseline_shift_pt: -descent,
        math_axis_y_pt: math_axis_y,
        base_font_size_pt: base_pt,
        display_mode,
        primitives,
    }
}

fn flatten_cmds(
    cmds: &[LocalMathCmd],
    origin_x: f32,
    baseline_y: f32,
    out: &mut Vec<EquationPrimitive>,
) {
    for cmd in cmds {
        match cmd {
            LocalMathCmd::Glyph {
                x,
                y_baseline_rel,
                text,
                font_size_pt,
                italic,
                bold,
                monospace,
                sans_serif,
                color_rgba,
            } => {
                out.push(EquationPrimitive::GlyphRun {
                    x_pt: origin_x + *x,
                    y_baseline_pt: baseline_y + *y_baseline_rel,
                    text: text.clone(),
                    font_size_pt: *font_size_pt,
                    italic: *italic,
                    bold: *bold,
                    monospace: *monospace,
                    sans_serif: *sans_serif,
                    color_rgba: *color_rgba,
                });
            }
            LocalMathCmd::Rule {
                x,
                y_rel,
                width,
                thickness,
                color_rgba,
            } => {
                out.push(EquationPrimitive::RuleLine {
                    x_pt: origin_x + *x,
                    y_pt: baseline_y + *y_rel,
                    width_pt: *width,
                    thickness_pt: *thickness,
                    color_rgba: *color_rgba,
                });
            }
            LocalMathCmd::StrokePath {
                x_off,
                y_off,
                path_d,
                stroke_width,
                color_rgba,
            } => {
                out.push(EquationPrimitive::VectorPath {
                    x_offset_pt: origin_x + *x_off,
                    y_offset_pt: baseline_y + *y_off,
                    path_d: path_d.clone(),
                    stroke_width_pt: *stroke_width,
                    color_rgba: *color_rgba,
                });
            }
        }
    }
}

fn shift_cmds(cmds: &[LocalMathCmd], dx: f32, dy: f32, dst: &mut Vec<LocalMathCmd>) {
    for cmd in cmds {
        match cmd {
            LocalMathCmd::Glyph {
                x,
                y_baseline_rel,
                text,
                font_size_pt,
                italic,
                bold,
                monospace,
                sans_serif,
                color_rgba,
            } => dst.push(LocalMathCmd::Glyph {
                x: *x + dx,
                y_baseline_rel: *y_baseline_rel + dy,
                text: text.clone(),
                font_size_pt: *font_size_pt,
                italic: *italic,
                bold: *bold,
                monospace: *monospace,
                sans_serif: *sans_serif,
                color_rgba: *color_rgba,
            }),
            LocalMathCmd::Rule {
                x,
                y_rel,
                width,
                thickness,
                color_rgba,
            } => dst.push(LocalMathCmd::Rule {
                x: *x + dx,
                y_rel: *y_rel + dy,
                width: *width,
                thickness: *thickness,
                color_rgba: *color_rgba,
            }),
            LocalMathCmd::StrokePath {
                x_off,
                y_off,
                path_d,
                stroke_width,
                color_rgba,
            } => dst.push(LocalMathCmd::StrokePath {
                x_off: *x_off + dx,
                y_off: *y_off + dy,
                path_d: path_d.clone(),
                stroke_width: *stroke_width,
                color_rgba: *color_rgba,
            }),
        }
    }
}

fn measure_text_advance(text: &str, font_size_pt: f32, bold: bool, monospace: bool) -> f32 {
    let mut ems = 0.0f32;
    for ch in text.chars() {
        let adv = if monospace {
            0.60
        } else if ch.is_ascii_digit() {
            0.52
        } else if matches!(
            ch,
            'i' | 'j' | 'l' | 't' | 'f' | 'I' | '.' | ',' | ':' | ';' | '\'' | '′'
        ) {
            0.30
        } else if matches!(ch, '(' | ')' | '[' | ']' | '|' | '!') {
            0.33
        } else if matches!(ch, 'm' | 'w' | 'M' | 'W') {
            0.78
        } else if ch.is_ascii_uppercase() {
            0.65
        } else if ch.is_ascii_lowercase() {
            0.50
        } else if matches!(ch, '−' | '-') {
            0.60
        } else if matches!(
            ch,
            '+' | '=' | '±' | '∓' | '×' | '÷' | '≤' | '≥' | '≠' | '≈' | '≡' | '<' | '>'
        ) {
            0.66
        } else if ch == '∞' {
            0.72
        } else if ('\u{03B1}'..='\u{03C9}').contains(&ch) {
            0.50
        } else if matches!(ch, '∑' | '∏' | '∐' | '⋃' | '⋂' | '⨁' | '⨂') {
            0.88
        } else if matches!(ch, '∫' | '∬' | '∭' | '∮') {
            0.35
        } else if ('\u{AC00}'..='\u{D7AF}').contains(&ch) || ('\u{4E00}'..='\u{9FFF}').contains(&ch)
        {
            1.00
        } else {
            0.54
        };
        ems += adv;
    }
    let weight_mul = if bold { 1.06 } else { 1.0 };
    ems * font_size_pt * weight_mul
}

fn layout_node(node: &MathNode, ctx: TypesetCtx) -> MathBox {
    match node {
        MathNode::Row(items) => layout_row(items, ctx),
        MathNode::Symbol {
            text,
            class,
            upright,
            ..
        } => {
            let is_integral =
                *class == AtomClass::Op && matches!(text.as_str(), "∫" | "∬" | "∭" | "∮");
            let is_big_op = is_integral
                || (*class == AtomClass::Op
                    && matches!(text.as_str(), "∑" | "∏" | "∐" | "⋃" | "⋂" | "⨁" | "⨂"));
            let big_mul = if is_integral {
                if ctx.style.level == MathStyleLevel::Display {
                    2.20
                } else {
                    1.32
                }
            } else if is_big_op {
                if ctx.style.level == MathStyleLevel::Display {
                    1.55
                } else {
                    1.18
                }
            } else {
                1.0
            };
            let fs = ctx.font_size() * big_mul;
            let mapped = match ctx.variant {
                Some(v) => map_styled_unicode_string(text, v),
                None if text == "-" && (*upright || *class == AtomClass::Bin) => "−".to_string(),
                None => text.clone(),
            };
            let (italic, bold, monospace, sans_serif) = match ctx.variant {
                Some(MathFontVariant::Italic) => (true, false, false, false),
                Some(MathFontVariant::Roman) | Some(MathFontVariant::BlackboardBold) => {
                    (false, false, false, false)
                }
                Some(MathFontVariant::Bold) => (false, true, false, false),
                Some(MathFontVariant::BoldItalic) => (true, true, false, false),
                Some(MathFontVariant::Calligraphic) => (true, false, false, false),
                Some(MathFontVariant::SansSerif) => (false, false, false, true),
                Some(MathFontVariant::Monospace) => (false, false, true, false),
                None => (!*upright, false, false, false),
            };
            let w = measure_text_advance(&mapped, fs, bold, monospace);
            let italic_corr = if italic { fs * 0.04 } else { 0.0 };
            let (asc, desc, y_shift) = if is_integral {
                let half = fs * 0.50;
                let axis = ctx.math_axis();
                (
                    axis + half,
                    (half - axis).max(fs * 0.30),
                    half - axis - fs * 0.14,
                )
            } else if is_big_op {
                let half = fs * 0.46;
                let axis = ctx.math_axis();
                (
                    axis + half,
                    (half - axis).max(fs * 0.22),
                    half - axis - fs * 0.12,
                )
            } else {
                (fs * 0.74, fs * 0.21, 0.0)
            };
            MathBox {
                width: w + italic_corr,
                ascent: asc,
                descent: desc,
                class: *class,
                italic_corr,
                cmds: vec![LocalMathCmd::Glyph {
                    x: 0.0,
                    y_baseline_rel: y_shift,
                    text: mapped,
                    font_size_pt: fs,
                    italic,
                    bold,
                    monospace,
                    sans_serif,
                    color_rgba: ctx.color_rgba,
                }],
            }
        }
        MathNode::Number(num) => {
            let fs = ctx.font_size();
            let bold = matches!(
                ctx.variant,
                Some(MathFontVariant::Bold | MathFontVariant::BoldItalic)
            );
            let mono = ctx.variant == Some(MathFontVariant::Monospace);
            let sans = ctx.variant == Some(MathFontVariant::SansSerif);
            let w = measure_text_advance(num, fs, bold, mono);
            MathBox {
                width: w,
                ascent: fs * 0.73,
                descent: fs * 0.16,
                class: AtomClass::Ord,
                italic_corr: 0.0,
                cmds: vec![LocalMathCmd::Glyph {
                    x: 0.0,
                    y_baseline_rel: 0.0,
                    text: num.clone(),
                    font_size_pt: fs,
                    italic: false,
                    bold,
                    monospace: mono,
                    sans_serif: sans,
                    color_rgba: ctx.color_rgba,
                }],
            }
        }
        MathNode::TextRun(txt) => {
            let fs = ctx.font_size();
            let w = measure_text_advance(txt, fs, false, false);
            MathBox {
                width: w,
                ascent: fs * 0.76,
                descent: fs * 0.22,
                class: AtomClass::Ord,
                italic_corr: 0.0,
                cmds: vec![LocalMathCmd::Glyph {
                    x: 0.0,
                    y_baseline_rel: 0.0,
                    text: txt.clone(),
                    font_size_pt: fs,
                    italic: false,
                    bold: false,
                    monospace: false,
                    sans_serif: true,
                    color_rgba: ctx.color_rgba,
                }],
            }
        }
        MathNode::Styled { variant, inner } => {
            let mut sub_ctx = ctx;
            sub_ctx.variant = Some(*variant);
            layout_node(inner, sub_ctx)
        }
        MathNode::ColorStyled { rgba, inner } => {
            let mut sub_ctx = ctx;
            sub_ctx.color_rgba = *rgba;
            layout_node(inner, sub_ctx)
        }
        MathNode::SpaceMu(mu) => MathBox {
            width: ctx.mu_to_pt(*mu),
            ascent: 0.0,
            descent: 0.0,
            class: AtomClass::Ord,
            italic_corr: 0.0,
            cmds: Vec::new(),
        },
        MathNode::SubSup {
            base,
            sub,
            sup,
            limits_override,
        } => layout_subsup(base, sub.as_deref(), sup.as_deref(), *limits_override, ctx),
        MathNode::Fraction {
            numer,
            denom,
            has_bar,
            display_override,
        } => layout_fraction(numer, denom, *has_bar, *display_override, ctx),
        MathNode::Radical { degree, radicand } => layout_radical(degree.as_deref(), radicand, ctx),
        MathNode::Accent { kind, base } => layout_accent(*kind, base, ctx),
        MathNode::LeftRight { left, right, body } => layout_leftright(*left, *right, body, ctx),
        MathNode::Matrix { env, rows } => layout_matrix(*env, rows, ctx),
    }
}

fn layout_row(items: &[MathNode], ctx: TypesetCtx) -> MathBox {
    if items.is_empty() {
        return MathBox::empty();
    }
    let mut boxes: Vec<(MathBox, bool)> = Vec::with_capacity(items.len());
    for it in items {
        let is_explicit_space = matches!(it, MathNode::SpaceMu(_));
        boxes.push((layout_node(it, ctx), is_explicit_space));
    }

    let mut prev_effective: Option<AtomClass> = None;
    for i in 0..boxes.len() {
        if boxes[i].1 {
            continue;
        }
        if boxes[i].0.class == AtomClass::Bin {
            let coerce_unary = matches!(
                prev_effective,
                None | Some(
                    AtomClass::Bin
                        | AtomClass::Op
                        | AtomClass::Rel
                        | AtomClass::Open
                        | AtomClass::Punct
                )
            );
            if coerce_unary || i + 1 == boxes.len() {
                boxes[i].0.class = AtomClass::Ord;
            }
        }
        prev_effective = Some(boxes[i].0.class);
    }

    let mut x = 0.0f32;
    let mut max_asc = 0.0f32;
    let mut max_desc = 0.0f32;
    let mut cmds = Vec::new();
    let mut last_class: Option<AtomClass> = None;

    for (b, is_space) in &boxes {
        if !*is_space {
            if let Some(lc) = last_class {
                let mu = lookup_atom_spacing_mu_bitlut(lc, b.class, ctx.style);
                if mu != 0 {
                    x += ctx.mu_to_pt(mu);
                }
            }
            last_class = Some(b.class);
        }
        shift_cmds(&b.cmds, x, 0.0, &mut cmds);
        x += b.width;
        max_asc = max_asc.max(b.ascent);
        max_desc = max_desc.max(b.descent);
    }

    let out_class = if boxes.len() == 1 {
        boxes[0].0.class
    } else {
        AtomClass::Ord
    };

    MathBox {
        width: x.max(0.0),
        ascent: max_asc,
        descent: max_desc,
        class: out_class,
        italic_corr: boxes.last().map_or(0.0, |b| b.0.italic_corr),
        cmds,
    }
}

fn layout_subsup(
    base: &MathNode,
    sub: Option<&MathNode>,
    sup: Option<&MathNode>,
    limits_override: Option<bool>,
    ctx: TypesetCtx,
) -> MathBox {
    let b_box = layout_node(base, ctx);
    let movable = match base {
        MathNode::Symbol { movable_limits, .. } => *movable_limits,
        _ => false,
    };
    let use_limits =
        limits_override.unwrap_or(ctx.style.level == MathStyleLevel::Display && movable);

    let mut sup_ctx = ctx;
    sup_ctx.style = ctx.style.superscript();
    let mut sub_ctx = ctx;
    sub_ctx.style = ctx.style.subscript();

    let sup_box = sup.map(|n| layout_node(n, sup_ctx));
    let sub_box = sub.map(|n| layout_node(n, sub_ctx));

    if use_limits {
        let max_w = b_box
            .width
            .max(sup_box.as_ref().map_or(0.0, |s| s.width))
            .max(sub_box.as_ref().map_or(0.0, |s| s.width));
        let mut cmds = Vec::new();
        let bx = (max_w - b_box.width) * 0.5;
        shift_cmds(&b_box.cmds, bx, 0.0, &mut cmds);

        let gap = ctx.rule_thickness() * 2.5;
        let mut asc = b_box.ascent;
        let mut desc = b_box.descent;

        if let Some(sp) = sup_box {
            let sx = (max_w - sp.width) * 0.5 + b_box.italic_corr * 0.4;
            let sy = -(b_box.ascent + gap + sp.descent);
            shift_cmds(&sp.cmds, sx, sy, &mut cmds);
            asc = b_box.ascent + gap + sp.total_height();
        }
        if let Some(sb) = sub_box {
            let sx = (max_w - sb.width) * 0.5 - b_box.italic_corr * 0.4;
            let sy = b_box.descent + gap + sb.ascent;
            shift_cmds(&sb.cmds, sx, sy, &mut cmds);
            desc = b_box.descent + gap + sb.total_height();
        }

        return MathBox {
            width: max_w,
            ascent: asc,
            descent: desc,
            class: b_box.class,
            italic_corr: 0.0,
            cmds,
        };
    }

    let fs = ctx.font_size();
    let base_is_integral = matches!(
        base,
        MathNode::Symbol { text, .. } if matches!(text.as_str(), "∫" | "∬" | "∭" | "∮")
    );
    let mut u = if ctx.style.cramped {
        fs * 0.34
    } else {
        fs * 0.42
    };
    u = if base_is_integral {
        u.max(b_box.ascent - fs * 0.32)
    } else {
        u.max(b_box.ascent - fs * 0.28)
    };
    let mut v = if base_is_integral {
        (fs * 0.22).max(b_box.descent - fs * 0.18)
    } else {
        (fs * 0.22).max(b_box.descent + fs * 0.10)
    };

    if let (Some(ref sp), Some(ref sb)) = (&sup_box, &sub_box) {
        let min_clr = ctx.rule_thickness() * 4.0;
        let actual_clr = (u - sp.descent) - (sb.ascent - v);
        if actual_clr < min_clr {
            let diff = min_clr - actual_clr;
            u += diff * 0.65;
            v += diff * 0.35;
        }
    } else if let Some(ref sb) = sub_box {
        v = v.max(sb.ascent - fs * 0.32);
    }

    let mut cmds = Vec::new();
    shift_cmds(&b_box.cmds, 0.0, 0.0, &mut cmds);

    let script_pad = if base_is_integral {
        0.0
    } else {
        ctx.mu_to_pt(1)
    };
    let mut right_edge = b_box.width;
    let mut asc = b_box.ascent;
    let mut desc = b_box.descent;

    if let Some(sp) = sup_box {
        let sx = b_box.width + script_pad;
        shift_cmds(&sp.cmds, sx, -u, &mut cmds);
        right_edge = right_edge.max(sx + sp.width);
        asc = asc.max(u + sp.ascent);
        desc = desc.max((sp.descent - u).max(0.0));
    }
    if let Some(sb) = sub_box {
        let sx = if base_is_integral {
            (b_box.width - fs * 0.16).max(0.0)
        } else {
            (b_box.width - b_box.italic_corr * 0.6).max(0.0) + script_pad
        };
        shift_cmds(&sb.cmds, sx, v, &mut cmds);
        right_edge = right_edge.max(sx + sb.width);
        desc = desc.max(v + sb.descent);
        asc = asc.max((sb.ascent - v).max(0.0));
    }

    let trail_pad = if base_is_integral {
        0.0
    } else {
        ctx.mu_to_pt(1)
    };
    MathBox {
        width: right_edge + trail_pad,
        ascent: asc,
        descent: desc,
        class: b_box.class,
        italic_corr: 0.0,
        cmds,
    }
}

fn layout_fraction(
    numer: &MathNode,
    denom: &MathNode,
    has_bar: bool,
    display_override: Option<bool>,
    ctx: TypesetCtx,
) -> MathBox {
    let mut eff_ctx = ctx;
    if let Some(disp) = display_override {
        eff_ctx.style = if disp {
            MathStyle::DISPLAY
        } else {
            MathStyle::TEXT
        };
    }

    let mut n_ctx = eff_ctx;
    n_ctx.style = eff_ctx.style.fraction_numer();
    let mut d_ctx = eff_ctx;
    d_ctx.style = eff_ctx.style.fraction_denom();

    let n_box = layout_node(numer, n_ctx);
    let d_box = layout_node(denom, d_ctx);

    let axis = eff_ctx.math_axis();
    let theta = if has_bar {
        eff_ctx.rule_thickness()
    } else {
        0.0
    };
    let side_pad = eff_ctx.mu_to_pt(2);
    let inner_w = n_box.width.max(d_box.width);
    let bar_w = inner_w + side_pad * 2.0;

    let min_gap = if eff_ctx.style.level == MathStyleLevel::Display {
        theta * 1.8 + 0.6
    } else {
        theta * 1.4 + 0.7
    };

    let numer_shift_up =
        (axis + theta * 0.5 + min_gap + n_box.descent).max(eff_ctx.font_size() * 0.56);
    let denom_shift_down =
        ((min_gap + theta * 0.5 + d_box.ascent) - axis).max(eff_ctx.font_size() * 0.48);

    let mut cmds = Vec::new();
    let nx = side_pad + (inner_w - n_box.width) * 0.5;
    let dx = side_pad + (inner_w - d_box.width) * 0.5;
    shift_cmds(&n_box.cmds, nx, -numer_shift_up, &mut cmds);
    shift_cmds(&d_box.cmds, dx, denom_shift_down, &mut cmds);

    if has_bar {
        cmds.push(LocalMathCmd::Rule {
            x: side_pad * 0.4,
            y_rel: -axis,
            width: bar_w - side_pad * 0.8,
            thickness: theta,
            color_rgba: ctx.color_rgba,
        });
    }

    MathBox {
        width: bar_w,
        ascent: numer_shift_up + n_box.ascent,
        descent: denom_shift_down + d_box.descent,
        class: AtomClass::Inner,
        italic_corr: 0.0,
        cmds,
    }
}

fn layout_radical(degree: Option<&MathNode>, radicand: &MathNode, ctx: TypesetCtx) -> MathBox {
    let mut r_ctx = ctx;
    r_ctx.style = ctx.style.as_cramped();
    let r_box = layout_node(radicand, r_ctx);

    let theta = ctx.rule_thickness();
    let clr = theta + ctx.font_size() * 0.10;
    let top_rel = -(r_box.ascent + clr + theta);
    let bot_rel = r_box.descent + theta * 0.6;
    let hook_w = (ctx.font_size() * 0.50).max(4.5);
    let rad_pad = ctx.mu_to_pt(1);

    let mut cmds = Vec::new();
    let mut x_hook = 0.0f32;
    let mut asc = (-top_rel) + theta;

    if let Some(deg_node) = degree {
        let mut d_ctx = ctx;
        d_ctx.style = MathStyle {
            level: MathStyleLevel::ScriptScript,
            cramped: false,
        };
        let d_box = layout_node(deg_node, d_ctx);
        let deg_shift_up = (r_box.ascent * 0.55).max(ctx.font_size() * 0.36);
        shift_cmds(&d_box.cmds, 0.5, -deg_shift_up, &mut cmds);
        x_hook = (d_box.width - hook_w * 0.38).max(0.0);
        asc = asc.max(deg_shift_up + d_box.ascent);
    }

    let rad_path = build_radical_sign_svg_path(
        x_hook,
        top_rel,
        bot_rel,
        hook_w,
        r_box.width + rad_pad * 1.5,
    );
    cmds.push(LocalMathCmd::StrokePath {
        x_off: 0.0,
        y_off: 0.0,
        path_d: rad_path,
        stroke_width: theta * 1.15,
        color_rgba: ctx.color_rgba,
    });
    shift_cmds(&r_box.cmds, x_hook + hook_w + rad_pad * 0.6, 0.0, &mut cmds);

    MathBox {
        width: x_hook + hook_w + r_box.width + rad_pad * 1.8,
        ascent: asc,
        descent: bot_rel,
        class: AtomClass::Ord,
        italic_corr: 0.0,
        cmds,
    }
}

fn layout_accent(kind: AccentKind, base: &MathNode, ctx: TypesetCtx) -> MathBox {
    let b_box = layout_node(base, ctx);
    let theta = ctx.rule_thickness();
    if matches!(
        kind,
        AccentKind::Phantom | AccentKind::HPhantom | AccentKind::VPhantom
    ) {
        return match kind {
            AccentKind::Phantom => MathBox {
                width: b_box.width,
                ascent: b_box.ascent,
                descent: b_box.descent,
                class: b_box.class,
                italic_corr: b_box.italic_corr,
                cmds: Vec::new(),
            },
            AccentKind::HPhantom => MathBox {
                width: b_box.width,
                ascent: 0.0,
                descent: 0.0,
                class: b_box.class,
                italic_corr: 0.0,
                cmds: Vec::new(),
            },
            AccentKind::VPhantom => MathBox {
                width: 0.0,
                ascent: b_box.ascent,
                descent: b_box.descent,
                class: b_box.class,
                italic_corr: 0.0,
                cmds: Vec::new(),
            },
            _ => MathBox::empty(),
        };
    }

    if kind == AccentKind::Boxed {
        let pad = (ctx.font_size() * 0.22).max(2.0);
        let box_w = b_box.width + pad * 2.0;
        let box_asc = b_box.ascent + pad;
        let box_desc = b_box.descent + pad;
        let mut cmds = Vec::with_capacity(b_box.cmds.len() + 1);
        shift_cmds(&b_box.cmds, pad, 0.0, &mut cmds);
        let path = format!(
            "M 0.00 {:.2} L {:.2} {:.2} L {:.2} {:.2} L 0.00 {:.2} Z",
            -box_asc, box_w, -box_asc, box_w, box_desc, box_desc
        );
        cmds.push(LocalMathCmd::StrokePath {
            x_off: 0.0,
            y_off: 0.0,
            path_d: path,
            stroke_width: theta * 1.1,
            color_rgba: ctx.color_rgba,
        });
        return MathBox {
            width: box_w,
            ascent: box_asc,
            descent: box_desc,
            class: AtomClass::Ord,
            italic_corr: 0.0,
            cmds,
        };
    }

    let mut cmds = Vec::new();
    shift_cmds(&b_box.cmds, 0.0, 0.0, &mut cmds);

    let mut asc = b_box.ascent;
    let mut desc = b_box.descent;
    let w = b_box.width.max(ctx.font_size() * 0.45);

    match kind {
        AccentKind::Cancel | AccentKind::BackCancel | AccentKind::CrossCancel => {
            let y_top = -(b_box.ascent + theta);
            let y_bot = b_box.descent + theta;
            let path = match kind {
                AccentKind::Cancel => format!("M 0.00 {:.2} L {:.2} {:.2}", y_bot, w, y_top),
                AccentKind::BackCancel => format!("M 0.00 {:.2} L {:.2} {:.2}", y_top, w, y_bot),
                _ => format!(
                    "M 0.00 {:.2} L {:.2} {:.2} M 0.00 {:.2} L {:.2} {:.2}",
                    y_bot, w, y_top, y_top, w, y_bot
                ),
            };
            cmds.push(LocalMathCmd::StrokePath {
                x_off: 0.0,
                y_off: 0.0,
                path_d: path,
                stroke_width: theta * 1.1,
                color_rgba: ctx.color_rgba,
            });
            asc += theta;
            desc += theta;
        }
        AccentKind::Overline | AccentKind::Bar => {
            let y = -(b_box.ascent + theta * 2.0);
            cmds.push(LocalMathCmd::Rule {
                x: 0.0,
                y_rel: y,
                width: w,
                thickness: theta,
                color_rgba: ctx.color_rgba,
            });
            asc += theta * 3.5;
        }
        AccentKind::Underline => {
            let y = b_box.descent + theta * 1.8;
            cmds.push(LocalMathCmd::Rule {
                x: 0.0,
                y_rel: y,
                width: w,
                thickness: theta,
                color_rgba: ctx.color_rgba,
            });
            desc += theta * 3.5;
        }
        AccentKind::Vec => {
            let y = -(b_box.ascent + theta * 2.4);
            let aw = (theta * 3.2).min(w * 0.35);
            let path = format!(
                "M 0.5 {:.2} L {:.2} {:.2} M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                y,
                w - 0.5,
                y,
                w - 0.5 - aw,
                y - aw * 0.7,
                w - 0.5,
                y,
                w - 0.5 - aw,
                y + aw * 0.7
            );
            cmds.push(LocalMathCmd::StrokePath {
                x_off: 0.0,
                y_off: 0.0,
                path_d: path,
                stroke_width: theta,
                color_rgba: ctx.color_rgba,
            });
            asc += theta * 5.0;
        }
        AccentKind::Hat | AccentKind::WideHat => {
            let span = if kind == AccentKind::WideHat {
                w
            } else {
                w.min(ctx.font_size() * 0.55)
            };
            let x0 = (w - span) * 0.5;
            let y_base = -(b_box.ascent + theta * 1.4);
            let apex = y_base - (ctx.font_size() * 0.18).max(2.0);
            let path = format!(
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                x0,
                y_base,
                x0 + span * 0.5,
                apex,
                x0 + span,
                y_base
            );
            cmds.push(LocalMathCmd::StrokePath {
                x_off: 0.0,
                y_off: 0.0,
                path_d: path,
                stroke_width: theta,
                color_rgba: ctx.color_rgba,
            });
            asc = (-apex) + theta;
        }
        AccentKind::Overbrace => {
            let y_bot = -(b_box.ascent + theta * 1.4);
            let bh = (ctx.font_size() * 0.24).max(2.5);
            let mx = w * 0.5;
            let path = format!(
                "M 0 {:.2} Q 0 {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2}",
                y_bot,
                y_bot - bh * 0.5,
                w * 0.12,
                y_bot - bh * 0.5,
                mx - w * 0.08,
                y_bot - bh * 0.5,
                mx,
                y_bot - bh * 0.5,
                mx,
                y_bot - bh,
                mx,
                y_bot - bh * 0.5,
                mx + w * 0.08,
                y_bot - bh * 0.5,
                w * 0.88,
                y_bot - bh * 0.5,
                w,
                y_bot - bh * 0.5,
                w,
                y_bot
            );
            cmds.push(LocalMathCmd::StrokePath {
                x_off: 0.0,
                y_off: 0.0,
                path_d: path,
                stroke_width: theta,
                color_rgba: ctx.color_rgba,
            });
            asc = -(y_bot - bh) + theta;
        }
        AccentKind::Underbrace => {
            let y_top = b_box.descent + theta * 1.4;
            let bh = (ctx.font_size() * 0.24).max(2.5);
            let mx = w * 0.5;
            let path = format!(
                "M 0 {:.2} Q 0 {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2}",
                y_top,
                y_top + bh * 0.5,
                w * 0.12,
                y_top + bh * 0.5,
                mx - w * 0.08,
                y_top + bh * 0.5,
                mx,
                y_top + bh * 0.5,
                mx,
                y_top + bh,
                mx,
                y_top + bh * 0.5,
                mx + w * 0.08,
                y_top + bh * 0.5,
                w * 0.88,
                y_top + bh * 0.5,
                w,
                y_top + bh * 0.5,
                w,
                y_top
            );
            cmds.push(LocalMathCmd::StrokePath {
                x_off: 0.0,
                y_off: 0.0,
                path_d: path,
                stroke_width: theta,
                color_rgba: ctx.color_rgba,
            });
            desc = y_top + bh + theta;
        }
        other => {
            let fs = ctx.font_size() * 0.78;
            let glyph = other.mathml_glyph();
            let gw = measure_text_advance(glyph, fs, false, false);
            cmds.push(LocalMathCmd::Glyph {
                x: (w - gw) * 0.5,
                y_baseline_rel: -(b_box.ascent * 0.35),
                text: glyph.to_string(),
                font_size_pt: fs,
                italic: false,
                bold: false,
                monospace: false,
                sans_serif: false,
                color_rgba: ctx.color_rgba,
            });
            asc += fs * 0.28;
        }
    }

    MathBox {
        width: w,
        ascent: asc,
        descent: desc,
        class: b_box.class,
        italic_corr: b_box.italic_corr,
        cmds,
    }
}

fn layout_leftright(
    left: DelimiterKind,
    right: DelimiterKind,
    body: &MathNode,
    ctx: TypesetCtx,
) -> MathBox {
    let b_box = layout_node(body, ctx);
    let axis = ctx.math_axis();
    let half_span = (b_box.ascent - axis)
        .max(b_box.descent + axis)
        .max(ctx.font_size() * 0.48)
        + ctx.rule_thickness();
    let y_top = -axis - half_span;
    let total_h = half_span * 2.0;
    let delim_w = (ctx.font_size() * 0.34 + total_h * 0.06).clamp(3.0, ctx.font_size() * 0.85);
    let theta = ctx.rule_thickness() * 1.15;

    let mut x = 0.0f32;
    let mut cmds = Vec::new();

    if let Some(ld_path) = build_stretchy_delimiter_svg_path(left, x, y_top, delim_w, total_h) {
        cmds.push(LocalMathCmd::StrokePath {
            x_off: 0.0,
            y_off: 0.0,
            path_d: ld_path,
            stroke_width: theta,
            color_rgba: ctx.color_rgba,
        });
        x += delim_w + ctx.mu_to_pt(1);
    }

    shift_cmds(&b_box.cmds, x, 0.0, &mut cmds);
    x += b_box.width;

    if right != DelimiterKind::DotNone {
        x += ctx.mu_to_pt(1);
        if let Some(rd_path) = build_stretchy_delimiter_svg_path(right, x, y_top, delim_w, total_h)
        {
            cmds.push(LocalMathCmd::StrokePath {
                x_off: 0.0,
                y_off: 0.0,
                path_d: rd_path,
                stroke_width: theta,
                color_rgba: ctx.color_rgba,
            });
            x += delim_w;
        }
    }

    MathBox {
        width: x,
        ascent: (axis + half_span).max(b_box.ascent),
        descent: (half_span - axis).max(b_box.descent),
        class: AtomClass::Inner,
        italic_corr: 0.0,
        cmds,
    }
}

fn layout_matrix(env: MatrixEnvKind, rows: &[Vec<MathNode>], ctx: TypesetCtx) -> MathBox {
    if rows.is_empty() {
        return MathBox::empty();
    }
    let mut cell_ctx = ctx;
    if cell_ctx.style.level == MathStyleLevel::Display {
        cell_ctx.style = MathStyle::TEXT;
    }

    let num_rows = rows.len();
    let num_cols = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
    let mut grid: Vec<Vec<MathBox>> = Vec::with_capacity(num_rows);
    let mut col_widths = vec![0.0f32; num_cols];
    let mut row_asc = vec![cell_ctx.font_size() * 0.65; num_rows];
    let mut row_desc = vec![cell_ctx.font_size() * 0.18; num_rows];

    for (ri, r) in rows.iter().enumerate() {
        let mut r_boxes = Vec::with_capacity(num_cols);
        for (ci, cw) in col_widths.iter_mut().enumerate().take(num_cols) {
            let mb = r
                .get(ci)
                .map(|n| layout_node(n, cell_ctx))
                .unwrap_or_else(MathBox::empty);
            *cw = cw.max(mb.width);
            row_asc[ri] = row_asc[ri].max(mb.ascent);
            row_desc[ri] = row_desc[ri].max(mb.descent);
            r_boxes.push(mb);
        }
        grid.push(r_boxes);
    }

    let col_gap = if matches!(env, MatrixEnvKind::Aligned) {
        cell_ctx.mu_to_pt(4)
    } else if matches!(env, MatrixEnvKind::Cases | MatrixEnvKind::RightCases) {
        cell_ctx.font_size() * 0.80
    } else {
        cell_ctx.font_size() * 0.72
    };
    let row_gap = if matches!(env, MatrixEnvKind::Gathered | MatrixEnvKind::Aligned) {
        cell_ctx.font_size() * 0.34
    } else {
        cell_ctx.font_size() * 0.20
    };

    let inner_w: f32 =
        col_widths.iter().sum::<f32>() + col_gap * ((num_cols.saturating_sub(1)) as f32);
    let total_h: f32 = row_asc.iter().sum::<f32>()
        + row_desc.iter().sum::<f32>()
        + row_gap * ((num_rows.saturating_sub(1)) as f32);

    let axis = ctx.math_axis();
    let top_rel = -axis - total_h * 0.5;

    let mut inner_cmds = Vec::new();
    let mut cur_y = top_rel;
    for ri in 0..num_rows {
        let baseline_rel = cur_y + row_asc[ri];
        let mut cur_x = 0.0f32;
        for ci in 0..num_cols {
            let cell = &grid[ri][ci];
            let align_offset = match env {
                MatrixEnvKind::Cases | MatrixEnvKind::RightCases => 0.0,
                MatrixEnvKind::Aligned => {
                    if (ci & 1) == 0 {
                        col_widths[ci] - cell.width
                    } else {
                        0.0
                    }
                }
                _ => (col_widths[ci] - cell.width) * 0.5,
            };
            shift_cmds(
                &cell.cmds,
                cur_x + align_offset,
                baseline_rel,
                &mut inner_cmds,
            );
            cur_x += col_widths[ci] + col_gap;
        }
        cur_y += row_asc[ri] + row_desc[ri] + row_gap;
    }

    let inner_box = MathBox {
        width: inner_w,
        ascent: (axis + total_h * 0.5).max(0.0),
        descent: (total_h * 0.5 - axis).max(0.0),
        class: AtomClass::Inner,
        italic_corr: 0.0,
        cmds: inner_cmds,
    };

    let (ld, rd) = env.surrounding_delimiters();
    if ld == DelimiterKind::DotNone && rd == DelimiterKind::DotNone {
        return inner_box;
    }

    let half_span = (total_h * 0.5) + ctx.rule_thickness();
    let delim_y_top = -axis - half_span;
    let delim_h = half_span * 2.0;
    let delim_w = (ctx.font_size() * 0.34 + delim_h * 0.06).clamp(3.2, ctx.font_size() * 0.90);
    let theta = ctx.rule_thickness() * 1.15;

    let mut x = 0.0f32;
    let mut cmds = Vec::new();
    if let Some(lp) = build_stretchy_delimiter_svg_path(ld, x, delim_y_top, delim_w, delim_h) {
        cmds.push(LocalMathCmd::StrokePath {
            x_off: 0.0,
            y_off: 0.0,
            path_d: lp,
            stroke_width: theta,
            color_rgba: ctx.color_rgba,
        });
        x += delim_w + ctx.mu_to_pt(2);
    }
    shift_cmds(&inner_box.cmds, x, 0.0, &mut cmds);
    x += inner_box.width;
    if rd != DelimiterKind::DotNone {
        x += ctx.mu_to_pt(2);
        if let Some(rp) = build_stretchy_delimiter_svg_path(rd, x, delim_y_top, delim_w, delim_h) {
            cmds.push(LocalMathCmd::StrokePath {
                x_off: 0.0,
                y_off: 0.0,
                path_d: rp,
                stroke_width: theta,
                color_rgba: ctx.color_rgba,
            });
            x += delim_w;
        }
    }

    MathBox {
        width: x,
        ascent: axis + half_span,
        descent: (half_span - axis).max(0.0),
        class: AtomClass::Inner,
        italic_corr: 0.0,
        cmds,
    }
}
