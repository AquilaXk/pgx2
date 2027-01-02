#![forbid(unsafe_code)]

use crate::symbols::{
    classify_ascii_math_char, lookup_latex_symbol, AccentKind, AtomClass, DelimiterKind,
    MathFontVariant,
};
use crate::tex_box_layout::MathStyleLevel;
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatrixEnvKind {
    Plain,
    Paren,
    Bracket,
    Brace,
    VBar,
    DoubleVBar,
    Cases,
    RightCases,
    Aligned,
    Gathered,
}

impl MatrixEnvKind {
    pub fn from_env_name(name: &str) -> Option<Self> {
        match name.trim() {
            "matrix" | "array" | "smallmatrix" => Some(MatrixEnvKind::Plain),
            "pmatrix" => Some(MatrixEnvKind::Paren),
            "bmatrix" => Some(MatrixEnvKind::Bracket),
            "Bmatrix" => Some(MatrixEnvKind::Brace),
            "vmatrix" => Some(MatrixEnvKind::VBar),
            "Vmatrix" => Some(MatrixEnvKind::DoubleVBar),
            "cases" | "dcases" => Some(MatrixEnvKind::Cases),
            "rcases" | "drcases" => Some(MatrixEnvKind::RightCases),
            "aligned" | "align" | "align*" | "split" | "eqnarray" | "eqnarray*" => {
                Some(MatrixEnvKind::Aligned)
            }
            "gather" | "gather*" | "gathered" | "multline" | "multline*" => {
                Some(MatrixEnvKind::Gathered)
            }
            _ => None,
        }
    }

    pub const fn surrounding_delimiters(self) -> (DelimiterKind, DelimiterKind) {
        match self {
            MatrixEnvKind::Plain | MatrixEnvKind::Aligned | MatrixEnvKind::Gathered => {
                (DelimiterKind::DotNone, DelimiterKind::DotNone)
            }
            MatrixEnvKind::Paren => (DelimiterKind::ParenL, DelimiterKind::ParenR),
            MatrixEnvKind::Bracket => (DelimiterKind::BracketL, DelimiterKind::BracketR),
            MatrixEnvKind::Brace => (DelimiterKind::BraceL, DelimiterKind::BraceR),
            MatrixEnvKind::VBar => (DelimiterKind::Pipe, DelimiterKind::Pipe),
            MatrixEnvKind::DoubleVBar => (DelimiterKind::DoublePipe, DelimiterKind::DoublePipe),
            MatrixEnvKind::Cases => (DelimiterKind::BraceL, DelimiterKind::DotNone),
            MatrixEnvKind::RightCases => (DelimiterKind::DotNone, DelimiterKind::BraceR),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MathLength {
    Em(f32),
    Ex(f32),
    Pt(f32),
    Px(f32),
}

impl MathLength {
    pub fn to_pt(self, font_size_pt: f32) -> f32 {
        let raw = match self {
            MathLength::Em(v) => v * font_size_pt,
            MathLength::Ex(v) => v * font_size_pt * 0.45,
            MathLength::Pt(v) => v,
            MathLength::Px(v) => v * 0.75,
        };
        if raw.is_finite() {
            raw
        } else {
            0.0
        }
    }

    pub fn clamp_bounds(self, min_em: f32, max_em: f32, min_pt: f32, max_pt: f32) -> Self {
        match self {
            MathLength::Em(v) => MathLength::Em(if v.is_finite() {
                v.clamp(min_em, max_em)
            } else {
                0.0
            }),
            MathLength::Ex(v) => MathLength::Ex(if v.is_finite() {
                v.clamp(min_em / 0.45, max_em / 0.45)
            } else {
                0.0
            }),
            MathLength::Pt(v) => MathLength::Pt(if v.is_finite() {
                v.clamp(min_pt, max_pt)
            } else {
                0.0
            }),
            MathLength::Px(v) => MathLength::Px(if v.is_finite() {
                v.clamp(min_pt / 0.75, max_pt / 0.75)
            } else {
                0.0
            }),
        }
    }

    pub fn to_mathml_attr(self) -> String {
        match self {
            MathLength::Em(v) => format!("{:.3}em", v),
            MathLength::Ex(v) => format!("{:.3}ex", v),
            MathLength::Pt(v) => format!("{:.2}pt", v),
            MathLength::Px(v) => format!("{:.2}px", v),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnAlign {
    Left,
    Center,
    Right,
}

impl ColumnAlign {
    pub const fn as_mathml_str(self) -> &'static str {
        match self {
            ColumnAlign::Left => "left",
            ColumnAlign::Center => "center",
            ColumnAlign::Right => "right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAlign {
    Top,
    Bottom,
    Center,
    Baseline,
    Axis,
}

impl RowAlign {
    pub const fn as_mathml_str(self) -> &'static str {
        match self {
            RowAlign::Top => "top",
            RowAlign::Bottom => "bottom",
            RowAlign::Center => "center",
            RowAlign::Baseline => "baseline",
            RowAlign::Axis => "axis",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableLayoutAttrs {
    pub column_align: Vec<ColumnAlign>,
    pub row_align: Vec<RowAlign>,
    pub column_spacing: Vec<MathLength>,
    pub row_spacing: Vec<MathLength>,
}

impl TableLayoutAttrs {
    pub fn is_empty(&self) -> bool {
        self.column_align.is_empty()
            && self.row_align.is_empty()
            && self.column_spacing.is_empty()
            && self.row_spacing.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelimiterSize {
    Big,
    Big2,
    Big3,
    Big4,
}

impl DelimiterSize {
    pub const fn height_em(self) -> f32 {
        match self {
            DelimiterSize::Big => 1.20,
            DelimiterSize::Big2 => 1.80,
            DelimiterSize::Big3 => 2.40,
            DelimiterSize::Big4 => 3.00,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StyleOverrideAttrs {
    pub style_level: Option<MathStyleLevel>,
    pub size_scale: Option<f32>,
    pub size_pt: Option<f32>,
    pub color_rgba: Option<u32>,
    pub background_rgba: Option<u32>,
    pub variant: Option<MathFontVariant>,
}

impl StyleOverrideAttrs {
    pub fn is_empty(&self) -> bool {
        self.style_level.is_none()
            && self.size_scale.is_none()
            && self.size_pt.is_none()
            && self.color_rgba.is_none()
            && self.background_rgba.is_none()
            && self.variant.is_none()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MultiScriptPair {
    pub sub: Option<MathNode>,
    pub sup: Option<MathNode>,
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum MathNode {
    Row(Vec<MathNode>),
    Symbol {
        text: String,
        class: AtomClass,
        movable_limits: bool,
        upright: bool,
    },
    Number(String),
    TextRun(String),
    Styled {
        variant: MathFontVariant,
        inner: Box<MathNode>,
    },
    SpaceMu(i16),
    SpaceLength {
        width: MathLength,
        height: Option<MathLength>,
        depth: Option<MathLength>,
    },
    SubSup {
        base: Box<MathNode>,
        sub: Option<Box<MathNode>>,
        sup: Option<Box<MathNode>>,
        limits_override: Option<bool>,
    },
    Fraction {
        numer: Box<MathNode>,
        denom: Box<MathNode>,
        has_bar: bool,
        display_override: Option<bool>,
    },
    ExtendedFraction {
        numer: Box<MathNode>,
        denom: Box<MathNode>,
        bevelled: bool,
        line_thickness: Option<MathLength>,
        line_thickness_scale: Option<f32>,
        display_override: Option<bool>,
    },
    Radical {
        degree: Option<Box<MathNode>>,
        radicand: Box<MathNode>,
    },
    Accent {
        kind: AccentKind,
        base: Box<MathNode>,
    },
    LeftRight {
        left: DelimiterKind,
        right: DelimiterKind,
        body: Box<MathNode>,
    },
    SizedDelimiter {
        kind: DelimiterKind,
        size: DelimiterSize,
        class: AtomClass,
    },
    Matrix {
        env: MatrixEnvKind,
        rows: Vec<Vec<MathNode>>,
    },
    StyledMatrix {
        env: MatrixEnvKind,
        rows: Vec<Vec<MathNode>>,
        attrs: TableLayoutAttrs,
    },
    ColorStyled {
        rgba: u32,
        inner: Box<MathNode>,
    },
    StyleGroup {
        attrs: StyleOverrideAttrs,
        inner: Box<MathNode>,
    },
    Operator {
        text: String,
        class: AtomClass,
        movable_limits: bool,
        large_op: Option<bool>,
        lspace: Option<MathLength>,
        rspace: Option<MathLength>,
    },
    MultiScripts {
        base: Box<MathNode>,
        post_scripts: Vec<MultiScriptPair>,
        pre_scripts: Vec<MultiScriptPair>,
    },
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EquationError {
    Budget(BudgetViolation),
    Syntax { offset: usize, message: String },
}

impl fmt::Display for EquationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EquationError::Budget(b) => write!(f, "{}", b),
            EquationError::Syntax { offset, message } => {
                write!(f, "equation syntax error at byte {}: {}", offset, message)
            }
        }
    }
}

impl std::error::Error for EquationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EquationError::Budget(b) => Some(b),
            EquationError::Syntax { .. } => None,
        }
    }
}

impl From<BudgetViolation> for EquationError {
    fn from(v: BudgetViolation) -> Self {
        EquationError::Budget(v)
    }
}

pub fn strip_outer_math_delimiters(raw: &str) -> (&str, Option<bool>) {
    let s = raw.trim();
    if s.starts_with("$$") && s.ends_with("$$") && s.len() >= 4 {
        return (s[2..s.len() - 2].trim(), Some(true));
    }
    if s.starts_with("\\[") && s.ends_with("\\]") && s.len() >= 4 {
        return (s[2..s.len() - 2].trim(), Some(true));
    }
    if s.starts_with("\\(") && s.ends_with("\\)") && s.len() >= 4 {
        return (s[2..s.len() - 2].trim(), Some(false));
    }
    if s.starts_with('$') && s.ends_with('$') && s.len() >= 2 {
        return (s[1..s.len() - 1].trim(), Some(false));
    }
    (s, None)
}

pub fn parse_latex_equation(
    latex: &str,
    budget: &SecurityBudget,
) -> Result<MathNode, EquationError> {
    budget.validate()?;
    let (body, _) = strip_outer_math_delimiters(latex);
    let mut parser = LatexParser {
        src: body,
        pos: 0,
        node_count: 0,
        budget,
    };
    let root = parser.parse_sequence(1, StopCond::Eof)?;
    Ok(root)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopCond {
    Eof,
    RBrace,
    RBracket,
    RightCmd,
}

struct LatexParser<'a> {
    src: &'a str,
    pos: usize,
    node_count: usize,
    budget: &'a SecurityBudget,
}

impl<'a> LatexParser<'a> {
    fn bump_node(&mut self, depth: usize) -> Result<(), EquationError> {
        self.budget.check_equation_ast_depth(depth)?;
        self.node_count = self.node_count.saturating_add(1);
        self.budget.check_equation_nodes(self.node_count)?;
        Ok(())
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn next_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn starts_with(&self, lit: &str) -> bool {
        self.src[self.pos..].starts_with(lit)
    }

    fn parse_sequence(&mut self, depth: usize, stop: StopCond) -> Result<MathNode, EquationError> {
        self.bump_node(depth)?;
        let mut items: Vec<MathNode> = Vec::new();
        let mut infix_split: Option<(usize, bool)> = None;

        loop {
            self.skip_ws();
            if self.pos >= self.src.len() {
                match stop {
                    StopCond::Eof => break,
                    StopCond::RBrace => {
                        return Err(EquationError::Syntax {
                            offset: self.pos,
                            message: "unclosed '{' group".to_string(),
                        });
                    }
                    StopCond::RBracket => {
                        return Err(EquationError::Syntax {
                            offset: self.pos,
                            message: "unclosed '[' optional argument".to_string(),
                        });
                    }
                    StopCond::RightCmd => break,
                }
            }

            match stop {
                StopCond::RBrace if self.peek_char() == Some('}') => {
                    self.pos += 1;
                    break;
                }
                StopCond::RBracket if self.peek_char() == Some(']') => {
                    self.pos += 1;
                    break;
                }
                StopCond::RightCmd if self.starts_with("\\right") && !self.is_ident_after(6) => {
                    break;
                }
                _ => {}
            }

            if self.peek_char() == Some('}') {
                return Err(EquationError::Syntax {
                    offset: self.pos,
                    message: "unexpected '}'".to_string(),
                });
            }

            if self.starts_with("\\over") && !self.is_ident_after(5) {
                self.pos += 5;
                infix_split = Some((items.len(), true));
                continue;
            }
            if self.starts_with("\\choose") && !self.is_ident_after(7) {
                self.pos += 7;
                infix_split = Some((items.len(), false));
                continue;
            }
            if let Some((cmd_len, level)) = self.match_style_switch_cmd() {
                self.pos += cmd_len;
                let rest = self.parse_sequence(depth + 1, stop)?;
                items.push(MathNode::StyleGroup {
                    attrs: StyleOverrideAttrs {
                        style_level: Some(level),
                        ..StyleOverrideAttrs::default()
                    },
                    inner: Box::new(rest),
                });
                break;
            }

            let atom = self.parse_scripted_atom(depth + 1)?;
            items.push(atom);
        }

        if let Some((split_at, has_bar)) = infix_split {
            let right = items.split_off(split_at);
            let numer = collapse_vec(items);
            let denom = collapse_vec(right);
            let frac = MathNode::Fraction {
                numer: Box::new(numer),
                denom: Box::new(denom),
                has_bar,
                display_override: None,
            };
            if has_bar {
                return Ok(frac);
            } else {
                return Ok(MathNode::LeftRight {
                    left: DelimiterKind::ParenL,
                    right: DelimiterKind::ParenR,
                    body: Box::new(frac),
                });
            }
        }

        Ok(collapse_vec(items))
    }

    fn is_ident_after(&self, byte_len: usize) -> bool {
        self.src[self.pos + byte_len..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
    }

    fn match_style_switch_cmd(&self) -> Option<(usize, MathStyleLevel)> {
        for (tok, lvl) in [
            ("\\scriptscriptstyle", MathStyleLevel::ScriptScript),
            ("\\displaystyle", MathStyleLevel::Display),
            ("\\scriptstyle", MathStyleLevel::Script),
            ("\\textstyle", MathStyleLevel::Text),
        ] {
            if self.starts_with(tok) && !self.is_ident_after(tok.len()) {
                return Some((tok.len(), lvl));
            }
        }
        None
    }

    fn parse_scripted_atom(&mut self, depth: usize) -> Result<MathNode, EquationError> {
        let base = self.parse_primary_atom(depth)?;
        let mut sub: Option<Box<MathNode>> = None;
        let mut sup: Option<Box<MathNode>> = None;
        let mut limits_override: Option<bool> = None;
        let mut primes = String::new();

        loop {
            self.skip_ws();
            if self.peek_char() == Some('\'') {
                self.pos += 1;
                primes.push('′');
                continue;
            }
            if self.starts_with("\\limits") && !self.is_ident_after(7) {
                self.pos += 7;
                limits_override = Some(true);
                continue;
            }
            if self.starts_with("\\nolimits") && !self.is_ident_after(9) {
                self.pos += 9;
                limits_override = Some(false);
                continue;
            }
            if self.peek_char() == Some('_') {
                if sub.is_some() {
                    return Err(EquationError::Syntax {
                        offset: self.pos,
                        message: "double subscript '_'".to_string(),
                    });
                }
                self.pos += 1;
                let s_node = self.parse_required_arg(depth + 1)?;
                sub = Some(Box::new(s_node));
                continue;
            }
            if self.peek_char() == Some('^') {
                if sup.is_some() {
                    return Err(EquationError::Syntax {
                        offset: self.pos,
                        message: "double superscript '^'".to_string(),
                    });
                }
                self.pos += 1;
                let p_node = self.parse_required_arg(depth + 1)?;
                sup = Some(Box::new(p_node));
                continue;
            }
            break;
        }

        if !primes.is_empty() {
            let prime_sym = MathNode::Symbol {
                text: primes,
                class: AtomClass::Ord,
                movable_limits: false,
                upright: true,
            };
            sup = match sup {
                None => Some(Box::new(prime_sym)),
                Some(existing) => Some(Box::new(MathNode::Row(vec![prime_sym, *existing]))),
            };
        }

        if sub.is_some() || sup.is_some() || limits_override.is_some() {
            self.bump_node(depth)?;
            Ok(MathNode::SubSup {
                base: Box::new(base),
                sub,
                sup,
                limits_override,
            })
        } else {
            Ok(base)
        }
    }

    fn parse_required_arg(&mut self, depth: usize) -> Result<MathNode, EquationError> {
        self.skip_ws();
        if self.peek_char() == Some('{') {
            self.pos += 1;
            self.parse_sequence(depth, StopCond::RBrace)
        } else {
            self.parse_primary_atom(depth)
        }
    }

    fn parse_raw_braced_text(&mut self) -> Result<String, EquationError> {
        self.skip_ws();
        if self.peek_char() != Some('{') {
            let ch = self.next_char().ok_or_else(|| EquationError::Syntax {
                offset: self.pos,
                message: "expected '{' argument".to_string(),
            })?;
            return Ok(ch.to_string());
        }
        self.pos += 1;
        let start = self.pos;
        let mut brace_depth = 1usize;
        while let Some(ch) = self.next_char() {
            if ch == '{' {
                brace_depth += 1;
            } else if ch == '}' {
                brace_depth -= 1;
                if brace_depth == 0 {
                    let end = self.pos - 1;
                    return Ok(self.src[start..end].to_string());
                }
            }
        }
        Err(EquationError::Syntax {
            offset: self.pos,
            message: "unclosed braced text argument".to_string(),
        })
    }

    fn parse_primary_atom(&mut self, depth: usize) -> Result<MathNode, EquationError> {
        self.skip_ws();
        self.bump_node(depth)?;
        let Some(ch) = self.peek_char() else {
            return Err(EquationError::Syntax {
                offset: self.pos,
                message: "unexpected end of equation".to_string(),
            });
        };

        if ch == '{' {
            self.pos += 1;
            return self.parse_sequence(depth + 1, StopCond::RBrace);
        }

        if ch == '\\' {
            self.pos += 1;
            return self.parse_command(depth + 1);
        }

        if ch.is_ascii_digit() {
            let start = self.pos;
            while let Some(c) = self.peek_char() {
                if c.is_ascii_digit() || c == '.' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            return Ok(MathNode::Number(self.src[start..self.pos].to_string()));
        }

        self.pos += ch.len_utf8();
        let (class, upright) = classify_ascii_math_char(ch);
        Ok(MathNode::Symbol {
            text: ch.to_string(),
            class,
            movable_limits: false,
            upright,
        })
    }

    fn parse_command(&mut self, depth: usize) -> Result<MathNode, EquationError> {
        let Some(first) = self.peek_char() else {
            return Ok(MathNode::SpaceMu(4));
        };

        if !first.is_ascii_alphabetic() {
            self.pos += first.len_utf8();
            return match first {
                ',' => Ok(MathNode::SpaceMu(3)),
                ':' | '>' => Ok(MathNode::SpaceMu(4)),
                ';' => Ok(MathNode::SpaceMu(5)),
                '!' => Ok(MathNode::SpaceMu(-3)),
                ' ' => Ok(MathNode::SpaceMu(4)),
                '{' => Ok(MathNode::Symbol {
                    text: "{".to_string(),
                    class: AtomClass::Open,
                    movable_limits: false,
                    upright: true,
                }),
                '}' => Ok(MathNode::Symbol {
                    text: "}".to_string(),
                    class: AtomClass::Close,
                    movable_limits: false,
                    upright: true,
                }),
                '|' => Ok(MathNode::Symbol {
                    text: "‖".to_string(),
                    class: AtomClass::Ord,
                    movable_limits: false,
                    upright: true,
                }),
                '%' | '#' | '&' | '_' | '$' => Ok(MathNode::Symbol {
                    text: first.to_string(),
                    class: AtomClass::Ord,
                    movable_limits: false,
                    upright: true,
                }),
                _ => Ok(MathNode::Symbol {
                    text: first.to_string(),
                    class: AtomClass::Ord,
                    movable_limits: false,
                    upright: true,
                }),
            };
        }

        let start = self.pos;
        while let Some(c) = self.peek_char() {
            if c.is_ascii_alphabetic() {
                self.pos += 1;
            } else {
                break;
            }
        }
        let cmd = &self.src[start..self.pos];

        match cmd {
            "quad" => Ok(MathNode::SpaceMu(18)),
            "qquad" => Ok(MathNode::SpaceMu(36)),
            "thinspace" => Ok(MathNode::SpaceMu(3)),
            "medspace" => Ok(MathNode::SpaceMu(4)),
            "thickspace" => Ok(MathNode::SpaceMu(5)),
            "negthinspace" => Ok(MathNode::SpaceMu(-3)),
            "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" => {
                Ok(MathNode::SpaceMu(0))
            }
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let disp = match cmd {
                    "dfrac" | "cfrac" => Some(true),
                    "tfrac" => Some(false),
                    _ => None,
                };
                let numer = self.parse_required_arg(depth + 1)?;
                let denom = self.parse_required_arg(depth + 1)?;
                Ok(MathNode::Fraction {
                    numer: Box::new(numer),
                    denom: Box::new(denom),
                    has_bar: true,
                    display_override: disp,
                })
            }
            "binom" | "dbinom" | "tbinom" => {
                let disp = match cmd {
                    "dbinom" => Some(true),
                    "tbinom" => Some(false),
                    _ => None,
                };
                let numer = self.parse_required_arg(depth + 1)?;
                let denom = self.parse_required_arg(depth + 1)?;
                let inner = MathNode::Fraction {
                    numer: Box::new(numer),
                    denom: Box::new(denom),
                    has_bar: false,
                    display_override: disp,
                };
                Ok(MathNode::LeftRight {
                    left: DelimiterKind::ParenL,
                    right: DelimiterKind::ParenR,
                    body: Box::new(inner),
                })
            }
            "sqrt" => {
                self.skip_ws();
                let degree = if self.peek_char() == Some('[') {
                    self.pos += 1;
                    Some(Box::new(
                        self.parse_sequence(depth + 1, StopCond::RBracket)?,
                    ))
                } else {
                    None
                };
                let radicand = self.parse_required_arg(depth + 1)?;
                Ok(MathNode::Radical {
                    degree,
                    radicand: Box::new(radicand),
                })
            }
            "left" => {
                let left_delim = self.parse_delimiter_token()?;
                let body = self.parse_sequence(depth + 1, StopCond::RightCmd)?;
                self.skip_ws();
                let right_delim = if self.starts_with("\\right") && !self.is_ident_after(6) {
                    self.pos += 6;
                    self.parse_delimiter_token()?
                } else {
                    DelimiterKind::DotNone
                };
                Ok(MathNode::LeftRight {
                    left: left_delim,
                    right: right_delim,
                    body: Box::new(body),
                })
            }
            "begin" => {
                let env_name = self.parse_raw_braced_text()?;
                self.parse_environment(&env_name, depth + 1)
            }
            "text" | "mbox" | "hbox" => {
                let txt = self.parse_raw_braced_text()?;
                Ok(MathNode::TextRun(txt))
            }
            "textrm" => {
                let txt = self.parse_raw_braced_text()?;
                Ok(MathNode::Styled {
                    variant: MathFontVariant::Roman,
                    inner: Box::new(MathNode::TextRun(txt)),
                })
            }
            "textbf" => {
                let txt = self.parse_raw_braced_text()?;
                Ok(MathNode::Styled {
                    variant: MathFontVariant::Bold,
                    inner: Box::new(MathNode::TextRun(txt)),
                })
            }
            "textit" => {
                let txt = self.parse_raw_braced_text()?;
                Ok(MathNode::Styled {
                    variant: MathFontVariant::Italic,
                    inner: Box::new(MathNode::TextRun(txt)),
                })
            }
            "operatorname" => {
                let name = self.parse_raw_braced_text()?;
                Ok(MathNode::Symbol {
                    text: name,
                    class: AtomClass::Op,
                    movable_limits: false,
                    upright: true,
                })
            }
            "mathrm" | "rm" => self.parse_styled(MathFontVariant::Roman, depth + 1),
            "mathbf" | "bf" => self.parse_styled(MathFontVariant::Bold, depth + 1),
            "boldsymbol" | "bm" => self.parse_styled(MathFontVariant::BoldItalic, depth + 1),
            "mathit" | "it" => self.parse_styled(MathFontVariant::Italic, depth + 1),
            "mathbb" => self.parse_styled(MathFontVariant::BlackboardBold, depth + 1),
            "mathcal" | "mathscr" => self.parse_styled(MathFontVariant::Calligraphic, depth + 1),
            "mathfrak" => self.parse_styled(MathFontVariant::Fraktur, depth + 1),
            "mathsf" => self.parse_styled(MathFontVariant::SansSerif, depth + 1),
            "mathtt" => self.parse_styled(MathFontVariant::Monospace, depth + 1),
            "big" | "bigl" | "bigr" | "bigm" | "Big" | "Bigl" | "Bigr" | "Bigm" | "bigg"
            | "biggl" | "biggr" | "biggm" | "Bigg" | "Biggl" | "Biggr" | "Biggm" => {
                let size = match cmd {
                    "big" | "bigl" | "bigr" | "bigm" => DelimiterSize::Big,
                    "Big" | "Bigl" | "Bigr" | "Bigm" => DelimiterSize::Big2,
                    "bigg" | "biggl" | "biggr" | "biggm" => DelimiterSize::Big3,
                    _ => DelimiterSize::Big4,
                };
                let explicit_class = if cmd.ends_with('l') {
                    Some(AtomClass::Open)
                } else if cmd.ends_with('r') {
                    Some(AtomClass::Close)
                } else if cmd.ends_with('m') {
                    Some(AtomClass::Rel)
                } else {
                    None
                };
                let kind = self.parse_delimiter_token()?;
                let class = explicit_class.unwrap_or(match kind {
                    DelimiterKind::ParenL
                    | DelimiterKind::BracketL
                    | DelimiterKind::BraceL
                    | DelimiterKind::AngleL
                    | DelimiterKind::FloorL
                    | DelimiterKind::CeilL => AtomClass::Open,
                    DelimiterKind::ParenR
                    | DelimiterKind::BracketR
                    | DelimiterKind::BraceR
                    | DelimiterKind::AngleR
                    | DelimiterKind::FloorR
                    | DelimiterKind::CeilR => AtomClass::Close,
                    _ => AtomClass::Ord,
                });
                Ok(MathNode::SizedDelimiter { kind, size, class })
            }
            "hat" => self.parse_accent(AccentKind::Hat, depth + 1),
            "widehat" => self.parse_accent(AccentKind::WideHat, depth + 1),
            "tilde" => self.parse_accent(AccentKind::Tilde, depth + 1),
            "widetilde" => self.parse_accent(AccentKind::WideTilde, depth + 1),
            "bar" => self.parse_accent(AccentKind::Bar, depth + 1),
            "overline" => self.parse_accent(AccentKind::Overline, depth + 1),
            "underline" => self.parse_accent(AccentKind::Underline, depth + 1),
            "vec" | "overrightarrow" => self.parse_accent(AccentKind::Vec, depth + 1),
            "dot" => self.parse_accent(AccentKind::Dot, depth + 1),
            "ddot" => self.parse_accent(AccentKind::Ddot, depth + 1),
            "check" => self.parse_accent(AccentKind::Check, depth + 1),
            "acute" => self.parse_accent(AccentKind::Acute, depth + 1),
            "grave" => self.parse_accent(AccentKind::Grave, depth + 1),
            "breve" => self.parse_accent(AccentKind::Breve, depth + 1),
            "overbrace" => self.parse_accent(AccentKind::Overbrace, depth + 1),
            "underbrace" => self.parse_accent(AccentKind::Underbrace, depth + 1),
            "boxed" => self.parse_accent(AccentKind::Boxed, depth + 1),
            "cancel" => self.parse_accent(AccentKind::Cancel, depth + 1),
            "bcancel" => self.parse_accent(AccentKind::BackCancel, depth + 1),
            "xcancel" => self.parse_accent(AccentKind::CrossCancel, depth + 1),
            "phantom" => self.parse_accent(AccentKind::Phantom, depth + 1),
            "hphantom" => self.parse_accent(AccentKind::HPhantom, depth + 1),
            "vphantom" => self.parse_accent(AccentKind::VPhantom, depth + 1),
            "overset" | "stackrel" => {
                let top = self.parse_required_arg(depth + 1)?;
                let base = self.parse_required_arg(depth + 1)?;
                match base {
                    MathNode::SubSup {
                        base: inner,
                        sub: Some(sb),
                        sup: None,
                        limits_override: Some(true),
                    } => Ok(MathNode::SubSup {
                        base: inner,
                        sub: Some(sb),
                        sup: Some(Box::new(top)),
                        limits_override: Some(true),
                    }),
                    other => Ok(MathNode::SubSup {
                        base: Box::new(other),
                        sub: None,
                        sup: Some(Box::new(top)),
                        limits_override: Some(true),
                    }),
                }
            }
            "underset" => {
                let bot = self.parse_required_arg(depth + 1)?;
                let base = self.parse_required_arg(depth + 1)?;
                match base {
                    MathNode::SubSup {
                        base: inner,
                        sub: None,
                        sup: Some(sp),
                        limits_override: Some(true),
                    } => Ok(MathNode::SubSup {
                        base: inner,
                        sub: Some(Box::new(bot)),
                        sup: Some(sp),
                        limits_override: Some(true),
                    }),
                    other => Ok(MathNode::SubSup {
                        base: Box::new(other),
                        sub: Some(Box::new(bot)),
                        sup: None,
                        limits_override: Some(true),
                    }),
                }
            }
            "textcolor" | "color" => {
                let color_name = self.parse_raw_braced_text()?;
                let rgba = parse_color_spec_rgba(&color_name);
                let inner = self.parse_required_arg(depth + 1)?;
                Ok(MathNode::ColorStyled {
                    rgba,
                    inner: Box::new(inner),
                })
            }
            "langle" => Ok(MathNode::Symbol {
                text: "⟨".to_string(),
                class: AtomClass::Open,
                movable_limits: false,
                upright: true,
            }),
            "rangle" => Ok(MathNode::Symbol {
                text: "⟩".to_string(),
                class: AtomClass::Close,
                movable_limits: false,
                upright: true,
            }),
            "lfloor" => Ok(MathNode::Symbol {
                text: "⌊".to_string(),
                class: AtomClass::Open,
                movable_limits: false,
                upright: true,
            }),
            "rfloor" => Ok(MathNode::Symbol {
                text: "⌋".to_string(),
                class: AtomClass::Close,
                movable_limits: false,
                upright: true,
            }),
            "lceil" => Ok(MathNode::Symbol {
                text: "⌈".to_string(),
                class: AtomClass::Open,
                movable_limits: false,
                upright: true,
            }),
            "rceil" => Ok(MathNode::Symbol {
                text: "⌉".to_string(),
                class: AtomClass::Close,
                movable_limits: false,
                upright: true,
            }),
            other => {
                if let Some(sym) = lookup_latex_symbol(other) {
                    Ok(MathNode::Symbol {
                        text: sym.unicode.to_string(),
                        class: sym.class,
                        movable_limits: sym.movable_limits,
                        upright: sym.upright,
                    })
                } else {
                    Ok(MathNode::Symbol {
                        text: other.to_string(),
                        class: AtomClass::Op,
                        movable_limits: false,
                        upright: true,
                    })
                }
            }
        }
    }

    fn parse_styled(
        &mut self,
        variant: MathFontVariant,
        depth: usize,
    ) -> Result<MathNode, EquationError> {
        let inner = self.parse_required_arg(depth)?;
        Ok(MathNode::Styled {
            variant,
            inner: Box::new(inner),
        })
    }

    fn parse_accent(&mut self, kind: AccentKind, depth: usize) -> Result<MathNode, EquationError> {
        let base = self.parse_required_arg(depth)?;
        Ok(MathNode::Accent {
            kind,
            base: Box::new(base),
        })
    }

    fn parse_delimiter_token(&mut self) -> Result<DelimiterKind, EquationError> {
        self.skip_ws();
        let Some(ch) = self.peek_char() else {
            return Ok(DelimiterKind::DotNone);
        };
        if ch == '\\' {
            let start = self.pos;
            self.pos += 1;
            if let Some(nc) = self.peek_char() {
                if !nc.is_ascii_alphabetic() {
                    self.pos += nc.len_utf8();
                } else {
                    while let Some(c) = self.peek_char() {
                        if c.is_ascii_alphabetic() {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                }
            }
            let tok = &self.src[start..self.pos];
            Ok(DelimiterKind::from_latex_token(tok).unwrap_or(DelimiterKind::Pipe))
        } else {
            self.pos += ch.len_utf8();
            let s = ch.to_string();
            Ok(DelimiterKind::from_latex_token(&s).unwrap_or(DelimiterKind::DotNone))
        }
    }

    fn parse_environment(
        &mut self,
        env_name: &str,
        depth: usize,
    ) -> Result<MathNode, EquationError> {
        let kind = MatrixEnvKind::from_env_name(env_name).ok_or_else(|| EquationError::Syntax {
            offset: self.pos,
            message: format!("unsupported LaTeX math environment '{}'", env_name),
        })?;
        if env_name.trim() == "array" {
            self.skip_ws();
            if self.peek_char() == Some('{') {
                let _ = self.parse_raw_braced_text()?;
            }
        }

        let end_marker = format!("\\end{{{}}}", env_name);
        let content_start = self.pos;
        let mut nested = 1usize;
        let begin_marker = format!("\\begin{{{}}}", env_name);
        let mut scan = self.pos;
        let mut content_end = None;
        while scan < self.src.len() {
            if self.src[scan..].starts_with(&begin_marker) {
                nested += 1;
                self.budget
                    .check_equation_ast_depth(depth.saturating_add(nested))?;
                scan += begin_marker.len();
                continue;
            }
            if self.src[scan..].starts_with(&end_marker) {
                nested -= 1;
                if nested == 0 {
                    content_end = Some(scan);
                    self.pos = scan + end_marker.len();
                    break;
                }
                scan += end_marker.len();
                continue;
            }
            let Some(ch) = self.src[scan..].chars().next() else {
                break;
            };
            scan += ch.len_utf8();
        }

        let Some(end_idx) = content_end else {
            return Err(EquationError::Syntax {
                offset: self.pos,
                message: format!("missing {}", end_marker),
            });
        };

        let raw_body = &self.src[content_start..end_idx];
        let raw_rows = split_top_level_latex(raw_body, "\\\\");
        let mut matrix_rows = Vec::with_capacity(raw_rows.len());
        for rr in raw_rows {
            if rr.trim().is_empty() {
                continue;
            }
            let raw_cells = split_top_level_latex(rr, "&");
            let mut row_cells = Vec::with_capacity(raw_cells.len());
            for rc in raw_cells {
                let mut sub_parser = LatexParser {
                    src: rc.trim(),
                    pos: 0,
                    node_count: self.node_count,
                    budget: self.budget,
                };
                let cell_node = sub_parser.parse_sequence(depth + 1, StopCond::Eof)?;
                self.node_count = sub_parser.node_count;
                row_cells.push(cell_node);
            }
            matrix_rows.push(row_cells);
        }

        Ok(MathNode::Matrix {
            env: kind,
            rows: matrix_rows,
        })
    }
}

fn collapse_vec(mut items: Vec<MathNode>) -> MathNode {
    if items.len() == 1 {
        items.pop().unwrap_or_else(|| MathNode::Row(Vec::new()))
    } else {
        MathNode::Row(items)
    }
}

fn split_top_level_latex<'a>(input: &'a str, sep: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut brace_depth = 0usize;
    let mut env_depth = 0usize;
    let mut seg_start = 0usize;
    let mut idx = 0usize;
    while idx < input.len() {
        if input[idx..].starts_with("\\begin{") {
            env_depth += 1;
            idx += 7;
            continue;
        }
        if input[idx..].starts_with("\\end{") {
            env_depth = env_depth.saturating_sub(1);
            idx += 5;
            continue;
        }
        if brace_depth == 0 && env_depth == 0 && input[idx..].starts_with(sep) {
            parts.push(&input[seg_start..idx]);
            idx += sep.len();
            seg_start = idx;
            continue;
        }
        let Some(ch) = input[idx..].chars().next() else {
            break;
        };
        if ch == '\\' {
            idx += 1;
            if let Some(nc) = input[idx..].chars().next() {
                idx += nc.len_utf8();
            }
            continue;
        }
        if ch == '{' {
            brace_depth += 1;
        } else if ch == '}' {
            brace_depth = brace_depth.saturating_sub(1);
        }
        idx += ch.len_utf8();
    }
    parts.push(&input[seg_start..]);
    parts
}

pub(crate) fn parse_color_spec_rgba_opt(spec: &str) -> Option<u32> {
    let s = spec.trim();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            if let Ok(rgb) = u32::from_str_radix(hex, 16) {
                return Some((rgb << 8) | 0xFF);
            }
        } else if hex.len() == 8 {
            if let Ok(rgba) = u32::from_str_radix(hex, 16) {
                return Some(rgba);
            }
        } else if hex.len() == 3 {
            if let Ok(rgb12) = u32::from_str_radix(hex, 16) {
                let r = ((rgb12 >> 8) & 0xF) * 0x11;
                let g = ((rgb12 >> 4) & 0xF) * 0x11;
                let b = (rgb12 & 0xF) * 0x11;
                return Some((r << 24) | (g << 16) | (b << 8) | 0xFF);
            }
        }
        return None;
    }
    match s.to_ascii_lowercase().as_str() {
        "red" => Some(0xDC26_26FF),
        "blue" => Some(0x2563_EBFF),
        "green" => Some(0x16A3_4AFF),
        "orange" => Some(0xEA58_0CFF),
        "purple" | "violet" => Some(0x9333_EAFF),
        "teal" => Some(0x0D94_88FF),
        "cyan" | "aqua" => Some(0x0891_B2FF),
        "magenta" | "fuchsia" => Some(0xC026_D3FF),
        "yellow" | "gold" => Some(0xCA8A_04FF),
        "brown" | "maroon" => Some(0x7F1D_1DFF),
        "pink" => Some(0xDB27_77FF),
        "navy" => Some(0x1E3A_8AFF),
        "olive" => Some(0x4D7C_0FFF),
        "lime" => Some(0x65A3_0DFF),
        "white" => Some(0xFFFF_FFFF),
        "black" => Some(0x0000_00FF),
        "silver" => Some(0x94A3_B8FF),
        "gray" | "grey" => Some(0x6474_8BFF),
        _ => None,
    }
}

fn parse_color_spec_rgba(spec: &str) -> u32 {
    parse_color_spec_rgba_opt(spec).unwrap_or(0x0F17_2AFF)
}
