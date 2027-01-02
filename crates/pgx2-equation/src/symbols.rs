#![forbid(unsafe_code)]

use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtomClass {
    Ord = 0,
    Op = 1,
    Bin = 2,
    Rel = 3,
    Open = 4,
    Close = 5,
    Punct = 6,
    Inner = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathFontVariant {
    Italic,
    Roman,
    Bold,
    BoldItalic,
    BlackboardBold,
    Calligraphic,
    Fraktur,
    SansSerif,
    Monospace,
}

impl MathFontVariant {
    pub const fn mathml_attr(self) -> &'static str {
        match self {
            MathFontVariant::Italic => "italic",
            MathFontVariant::Roman => "normal",
            MathFontVariant::Bold => "bold",
            MathFontVariant::BoldItalic => "bold-italic",
            MathFontVariant::BlackboardBold => "double-struck",
            MathFontVariant::Calligraphic => "script",
            MathFontVariant::Fraktur => "fraktur",
            MathFontVariant::SansSerif => "sans-serif",
            MathFontVariant::Monospace => "monospace",
        }
    }

    pub fn from_mathml_attr(attr: &str) -> Option<Self> {
        match attr.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(MathFontVariant::Roman),
            "italic" => Some(MathFontVariant::Italic),
            "bold" => Some(MathFontVariant::Bold),
            "bold-italic" => Some(MathFontVariant::BoldItalic),
            "double-struck" => Some(MathFontVariant::BlackboardBold),
            "script" | "bold-script" => Some(MathFontVariant::Calligraphic),
            "fraktur" | "bold-fraktur" => Some(MathFontVariant::Fraktur),
            "sans-serif" | "bold-sans-serif" | "sans-serif-italic" | "sans-serif-bold-italic" => {
                Some(MathFontVariant::SansSerif)
            }
            "monospace" => Some(MathFontVariant::Monospace),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelimiterKind {
    DotNone,
    ParenL,
    ParenR,
    BracketL,
    BracketR,
    BraceL,
    BraceR,
    AngleL,
    AngleR,
    Pipe,
    DoublePipe,
    FloorL,
    FloorR,
    CeilL,
    CeilR,
    Slash,
    Backslash,
}

impl DelimiterKind {
    pub const fn unicode_glyph(self) -> &'static str {
        match self {
            DelimiterKind::DotNone => "",
            DelimiterKind::ParenL => "(",
            DelimiterKind::ParenR => ")",
            DelimiterKind::BracketL => "[",
            DelimiterKind::BracketR => "]",
            DelimiterKind::BraceL => "{",
            DelimiterKind::BraceR => "}",
            DelimiterKind::AngleL => "⟨",
            DelimiterKind::AngleR => "⟩",
            DelimiterKind::Pipe => "|",
            DelimiterKind::DoublePipe => "‖",
            DelimiterKind::FloorL => "⌊",
            DelimiterKind::FloorR => "⌋",
            DelimiterKind::CeilL => "⌈",
            DelimiterKind::CeilR => "⌉",
            DelimiterKind::Slash => "/",
            DelimiterKind::Backslash => "\\",
        }
    }

    pub fn from_latex_token(tok: &str) -> Option<Self> {
        match tok {
            "." => Some(DelimiterKind::DotNone),
            "(" => Some(DelimiterKind::ParenL),
            ")" => Some(DelimiterKind::ParenR),
            "[" | "\\lbrack" => Some(DelimiterKind::BracketL),
            "]" | "\\rbrack" => Some(DelimiterKind::BracketR),
            "{" | "\\{" | "\\lbrace" => Some(DelimiterKind::BraceL),
            "}" | "\\}" | "\\rbrace" => Some(DelimiterKind::BraceR),
            "⟨" | "\\langle" => Some(DelimiterKind::AngleL),
            "⟩" | "\\rangle" => Some(DelimiterKind::AngleR),
            "|" | "\\vert" | "\\mid" => Some(DelimiterKind::Pipe),
            "‖" | "\\|" | "\\Vert" => Some(DelimiterKind::DoublePipe),
            "⌊" | "\\lfloor" => Some(DelimiterKind::FloorL),
            "⌋" | "\\rfloor" => Some(DelimiterKind::FloorR),
            "⌈" | "\\lceil" => Some(DelimiterKind::CeilL),
            "⌉" | "\\rceil" => Some(DelimiterKind::CeilR),
            "/" => Some(DelimiterKind::Slash),
            "\\" | "\\backslash" => Some(DelimiterKind::Backslash),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccentKind {
    Hat,
    WideHat,
    Tilde,
    WideTilde,
    Bar,
    Overline,
    Underline,
    Vec,
    Dot,
    Ddot,
    Check,
    Acute,
    Grave,
    Breve,
    Overbrace,
    Underbrace,
    Boxed,
    Cancel,
    BackCancel,
    CrossCancel,
    Phantom,
    HPhantom,
    VPhantom,
}

impl AccentKind {
    pub const fn is_under(self) -> bool {
        matches!(self, AccentKind::Underline | AccentKind::Underbrace)
    }

    pub const fn mathml_glyph(self) -> &'static str {
        match self {
            AccentKind::Hat | AccentKind::WideHat => "^",
            AccentKind::Tilde | AccentKind::WideTilde => "~",
            AccentKind::Bar | AccentKind::Overline => "¯",
            AccentKind::Underline => "_",
            AccentKind::Vec => "→",
            AccentKind::Dot => "˙",
            AccentKind::Ddot => "¨",
            AccentKind::Check => "ˇ",
            AccentKind::Acute => "´",
            AccentKind::Grave => "`",
            AccentKind::Breve => "˘",
            AccentKind::Overbrace => "⏞",
            AccentKind::Underbrace => "⏟",
            AccentKind::Boxed => "□",
            AccentKind::Cancel => "╱",
            AccentKind::BackCancel => "╲",
            AccentKind::CrossCancel => "╳",
            AccentKind::Phantom | AccentKind::HPhantom | AccentKind::VPhantom => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedTexSymbol {
    pub latex: &'static str,
    pub unicode: &'static str,
    pub class: AtomClass,
    pub movable_limits: bool,
    pub upright: bool,
}

pub const TEX_SYMBOL_TABLE: &[ResolvedTexSymbol] = &[
    ResolvedTexSymbol {
        latex: "alpha",
        unicode: "α",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "beta",
        unicode: "β",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "gamma",
        unicode: "γ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "delta",
        unicode: "δ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "epsilon",
        unicode: "ϵ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "varepsilon",
        unicode: "ε",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "zeta",
        unicode: "ζ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "eta",
        unicode: "η",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "theta",
        unicode: "θ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "vartheta",
        unicode: "ϑ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "iota",
        unicode: "ι",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "kappa",
        unicode: "κ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "lambda",
        unicode: "λ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "mu",
        unicode: "μ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "nu",
        unicode: "ν",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "xi",
        unicode: "ξ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "pi",
        unicode: "π",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "varpi",
        unicode: "ϖ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "rho",
        unicode: "ρ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "varrho",
        unicode: "ϱ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "sigma",
        unicode: "σ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "varsigma",
        unicode: "ς",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "tau",
        unicode: "τ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "upsilon",
        unicode: "υ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "phi",
        unicode: "ϕ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "varphi",
        unicode: "φ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "chi",
        unicode: "χ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "psi",
        unicode: "ψ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "omega",
        unicode: "ω",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "Gamma",
        unicode: "Γ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Delta",
        unicode: "Δ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Theta",
        unicode: "Θ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Lambda",
        unicode: "Λ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Xi",
        unicode: "Ξ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Pi",
        unicode: "Π",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Sigma",
        unicode: "Σ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Upsilon",
        unicode: "Υ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Phi",
        unicode: "Φ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Psi",
        unicode: "Ψ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Omega",
        unicode: "Ω",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sum",
        unicode: "∑",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "prod",
        unicode: "∏",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "coprod",
        unicode: "∐",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "int",
        unicode: "∫",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "iint",
        unicode: "∬",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "iiint",
        unicode: "∭",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "oint",
        unicode: "∮",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bigcup",
        unicode: "⋃",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bigcap",
        unicode: "⋂",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bigoplus",
        unicode: "⨁",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bigotimes",
        unicode: "⨂",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bigsqcup",
        unicode: "⨆",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bigvee",
        unicode: "⋁",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bigwedge",
        unicode: "⋀",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "lim",
        unicode: "lim",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "limsup",
        unicode: "lim sup",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "liminf",
        unicode: "lim inf",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sup",
        unicode: "sup",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "inf",
        unicode: "inf",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "max",
        unicode: "max",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "min",
        unicode: "min",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "arg",
        unicode: "arg",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "det",
        unicode: "det",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "gcd",
        unicode: "gcd",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Pr",
        unicode: "Pr",
        class: AtomClass::Op,
        movable_limits: true,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "hom",
        unicode: "hom",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ker",
        unicode: "ker",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "dim",
        unicode: "dim",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "deg",
        unicode: "deg",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sin",
        unicode: "sin",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cos",
        unicode: "cos",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "tan",
        unicode: "tan",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cot",
        unicode: "cot",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sec",
        unicode: "sec",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "csc",
        unicode: "csc",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "arcsin",
        unicode: "arcsin",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "arccos",
        unicode: "arccos",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "arctan",
        unicode: "arctan",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sinh",
        unicode: "sinh",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cosh",
        unicode: "cosh",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "tanh",
        unicode: "tanh",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "coth",
        unicode: "coth",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ln",
        unicode: "ln",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "log",
        unicode: "log",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "lg",
        unicode: "lg",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "exp",
        unicode: "exp",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "erf",
        unicode: "erf",
        class: AtomClass::Op,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bmod",
        unicode: "mod",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "pm",
        unicode: "±",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "mp",
        unicode: "∓",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "times",
        unicode: "×",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "div",
        unicode: "÷",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cdot",
        unicode: "·",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ast",
        unicode: "∗",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "star",
        unicode: "⋆",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "circ",
        unicode: "∘",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "bullet",
        unicode: "•",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "oplus",
        unicode: "⊕",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ominus",
        unicode: "⊖",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "otimes",
        unicode: "⊗",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "oslash",
        unicode: "⊘",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "odot",
        unicode: "⊙",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cup",
        unicode: "∪",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cap",
        unicode: "∩",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sqcup",
        unicode: "⊔",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sqcap",
        unicode: "⊓",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "vee",
        unicode: "∨",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "lor",
        unicode: "∨",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "wedge",
        unicode: "∧",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "land",
        unicode: "∧",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "setminus",
        unicode: "∖",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "wr",
        unicode: "≀",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "le",
        unicode: "≤",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "leq",
        unicode: "≤",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "leqslant",
        unicode: "⩽",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ge",
        unicode: "≥",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "geq",
        unicode: "≥",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "geqslant",
        unicode: "⩾",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "neq",
        unicode: "≠",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ne",
        unicode: "≠",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "approx",
        unicode: "≈",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "equiv",
        unicode: "≡",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cong",
        unicode: "≅",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "sim",
        unicode: "∼",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "simeq",
        unicode: "≃",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "propto",
        unicode: "∝",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ll",
        unicode: "≪",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "gg",
        unicode: "≫",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "subset",
        unicode: "⊂",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "supset",
        unicode: "⊃",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "subseteq",
        unicode: "⊆",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "supseteq",
        unicode: "⊇",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "in",
        unicode: "∈",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "notin",
        unicode: "∉",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ni",
        unicode: "∋",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "vdash",
        unicode: "⊢",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "models",
        unicode: "⊨",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "perp",
        unicode: "⊥",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "parallel",
        unicode: "∥",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "mid",
        unicode: "∣",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "to",
        unicode: "→",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "rightarrow",
        unicode: "→",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "leftarrow",
        unicode: "←",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "leftrightarrow",
        unicode: "↔",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Rightarrow",
        unicode: "⇒",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Leftarrow",
        unicode: "⇐",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Leftrightarrow",
        unicode: "⇔",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "iff",
        unicode: "⟺",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "implies",
        unicode: "⟹",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "mapsto",
        unicode: "↦",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "longrightarrow",
        unicode: "⟶",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "longleftarrow",
        unicode: "⟵",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "uparrow",
        unicode: "↑",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "downarrow",
        unicode: "↓",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "hookrightarrow",
        unicode: "↪",
        class: AtomClass::Rel,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "infty",
        unicode: "∞",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "partial",
        unicode: "∂",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "nabla",
        unicode: "∇",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "forall",
        unicode: "∀",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "exists",
        unicode: "∃",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "nexists",
        unicode: "∄",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "emptyset",
        unicode: "∅",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "varnothing",
        unicode: "∅",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "neg",
        unicode: "¬",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "lnot",
        unicode: "¬",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "hbar",
        unicode: "ℏ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "ell",
        unicode: "ℓ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "Re",
        unicode: "ℜ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "Im",
        unicode: "ℑ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "aleph",
        unicode: "ℵ",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "wp",
        unicode: "℘",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: false,
    },
    ResolvedTexSymbol {
        latex: "angle",
        unicode: "∠",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "triangle",
        unicode: "△",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "prime",
        unicode: "′",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "dagger",
        unicode: "†",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ddagger",
        unicode: "‡",
        class: AtomClass::Bin,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "cdots",
        unicode: "⋯",
        class: AtomClass::Inner,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ldots",
        unicode: "…",
        class: AtomClass::Inner,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "dots",
        unicode: "…",
        class: AtomClass::Inner,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "vdots",
        unicode: "⋮",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "ddots",
        unicode: "⋱",
        class: AtomClass::Ord,
        movable_limits: false,
        upright: true,
    },
    ResolvedTexSymbol {
        latex: "colon",
        unicode: ":",
        class: AtomClass::Punct,
        movable_limits: false,
        upright: true,
    },
];

pub fn lookup_latex_symbol(cmd_no_slash: &str) -> Option<ResolvedTexSymbol> {
    TEX_SYMBOL_TABLE
        .iter()
        .copied()
        .find(|s| s.latex == cmd_no_slash)
}

pub fn classify_ascii_math_char(ch: char) -> (AtomClass, bool) {
    match ch {
        '+' | '-' | '*' => (AtomClass::Bin, true),
        '=' | '<' | '>' => (AtomClass::Rel, true),
        '(' | '[' => (AtomClass::Open, true),
        ')' | ']' | '?' | '!' => (AtomClass::Close, true),
        ',' | ';' => (AtomClass::Punct, true),
        'a'..='z' | 'A'..='Z' => (AtomClass::Ord, false),
        _ => (AtomClass::Ord, true),
    }
}

pub fn map_styled_unicode_string(s: &str, variant: MathFontVariant) -> String {
    if matches!(
        variant,
        MathFontVariant::Italic
            | MathFontVariant::Roman
            | MathFontVariant::Bold
            | MathFontVariant::BoldItalic
            | MathFontVariant::SansSerif
            | MathFontVariant::Monospace
    ) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() * 2);
    for ch in s.chars() {
        let mapped = match variant {
            MathFontVariant::BlackboardBold => match ch {
                'C' => 'ℂ',
                'H' => 'ℍ',
                'N' => 'ℕ',
                'P' => 'ℙ',
                'Q' => 'ℚ',
                'R' => 'ℝ',
                'Z' => 'ℤ',
                'A'..='Z' => char::from_u32(0x1D538 + ((ch as u32) - ('A' as u32))).unwrap_or(ch),
                'a'..='z' => char::from_u32(0x1D552 + ((ch as u32) - ('a' as u32))).unwrap_or(ch),
                '0'..='9' => char::from_u32(0x1D7D8 + ((ch as u32) - ('0' as u32))).unwrap_or(ch),
                _ => ch,
            },
            MathFontVariant::Calligraphic => match ch {
                'B' => 'ℬ',
                'E' => 'ℰ',
                'F' => 'ℱ',
                'H' => 'ℋ',
                'I' => 'ℐ',
                'L' => 'ℒ',
                'M' => 'ℳ',
                'R' => 'ℛ',
                'A'..='Z' => char::from_u32(0x1D49C + ((ch as u32) - ('A' as u32))).unwrap_or(ch),
                _ => ch,
            },
            MathFontVariant::Fraktur => match ch {
                'C' => 'ℭ',
                'H' => 'ℌ',
                'I' => 'ℑ',
                'R' => 'ℜ',
                'Z' => 'ℨ',
                'A'..='Z' => char::from_u32(0x1D504 + ((ch as u32) - ('A' as u32))).unwrap_or(ch),
                'a'..='z' => char::from_u32(0x1D51E + ((ch as u32) - ('a' as u32))).unwrap_or(ch),
                _ => ch,
            },
            _ => ch,
        };
        out.push(mapped);
    }
    out
}

pub fn build_stretchy_delimiter_svg_path(
    kind: DelimiterKind,
    x: f32,
    y_top: f32,
    width: f32,
    height: f32,
) -> Option<String> {
    let h = height.max(4.0);
    let w = width.max(2.0);
    let y_bot = y_top + h;
    let y_mid = y_top + h * 0.5;
    let mut d = String::with_capacity(128);
    match kind {
        DelimiterKind::DotNone => return None,
        DelimiterKind::ParenL => {
            let rx = x + w * 0.85;
            let cx = x + w * 0.08;
            let _ = write!(
                d,
                "M {:.2} {:.2} C {:.2} {:.2}, {:.2} {:.2}, {:.2} {:.2}",
                rx,
                y_top,
                cx,
                y_top + h * 0.22,
                cx,
                y_top + h * 0.78,
                rx,
                y_bot
            );
        }
        DelimiterKind::ParenR => {
            let lx = x + w * 0.15;
            let cx = x + w * 0.92;
            let _ = write!(
                d,
                "M {:.2} {:.2} C {:.2} {:.2}, {:.2} {:.2}, {:.2} {:.2}",
                lx,
                y_top,
                cx,
                y_top + h * 0.22,
                cx,
                y_top + h * 0.78,
                lx,
                y_bot
            );
        }
        DelimiterKind::BracketL => {
            let lx = x + w * 0.25;
            let rx = x + w * 0.85;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                rx, y_top, lx, y_top, lx, y_bot, rx, y_bot
            );
        }
        DelimiterKind::BracketR => {
            let lx = x + w * 0.15;
            let rx = x + w * 0.75;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                lx, y_top, rx, y_top, rx, y_bot, lx, y_bot
            );
        }
        DelimiterKind::BraceL => {
            let rx = x + w * 0.88;
            let mx = x + w * 0.48;
            let lx = x + w * 0.12;
            let c = (h * 0.10).min(w * 0.7);
            let _ = write!(
                d,
                "M {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2}",
                rx, y_top, mx, y_top, mx, y_top + c, mx, y_mid - c, mx, y_mid, lx, y_mid, mx, y_mid, mx, y_mid + c, mx, y_bot - c, mx, y_bot, rx, y_bot
            );
        }
        DelimiterKind::BraceR => {
            let lx = x + w * 0.12;
            let mx = x + w * 0.52;
            let rx = x + w * 0.88;
            let c = (h * 0.10).min(w * 0.7);
            let _ = write!(
                d,
                "M {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2}",
                lx, y_top, mx, y_top, mx, y_top + c, mx, y_mid - c, mx, y_mid, rx, y_mid, mx, y_mid, mx, y_mid + c, mx, y_bot - c, mx, y_bot, lx, y_bot
            );
        }
        DelimiterKind::AngleL => {
            let rx = x + w * 0.85;
            let lx = x + w * 0.18;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                rx, y_top, lx, y_mid, rx, y_bot
            );
        }
        DelimiterKind::AngleR => {
            let lx = x + w * 0.15;
            let rx = x + w * 0.82;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                lx, y_top, rx, y_mid, lx, y_bot
            );
        }
        DelimiterKind::Pipe => {
            let mx = x + w * 0.5;
            let _ = write!(d, "M {:.2} {:.2} L {:.2} {:.2}", mx, y_top, mx, y_bot);
        }
        DelimiterKind::DoublePipe => {
            let x1 = x + w * 0.32;
            let x2 = x + w * 0.68;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} M {:.2} {:.2} L {:.2} {:.2}",
                x1, y_top, x1, y_bot, x2, y_top, x2, y_bot
            );
        }
        DelimiterKind::FloorL => {
            let lx = x + w * 0.25;
            let rx = x + w * 0.85;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                lx, y_top, lx, y_bot, rx, y_bot
            );
        }
        DelimiterKind::FloorR => {
            let lx = x + w * 0.15;
            let rx = x + w * 0.75;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                rx, y_top, rx, y_bot, lx, y_bot
            );
        }
        DelimiterKind::CeilL => {
            let lx = x + w * 0.25;
            let rx = x + w * 0.85;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                rx, y_top, lx, y_top, lx, y_bot
            );
        }
        DelimiterKind::CeilR => {
            let lx = x + w * 0.15;
            let rx = x + w * 0.75;
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                lx, y_top, rx, y_top, rx, y_bot
            );
        }
        DelimiterKind::Slash => {
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2}",
                x + w * 0.15,
                y_bot,
                x + w * 0.85,
                y_top
            );
        }
        DelimiterKind::Backslash => {
            let _ = write!(
                d,
                "M {:.2} {:.2} L {:.2} {:.2}",
                x + w * 0.15,
                y_top,
                x + w * 0.85,
                y_bot
            );
        }
    }
    Some(d)
}

pub fn build_radical_sign_svg_path(
    x_hook: f32,
    y_top: f32,
    y_bot: f32,
    hook_width: f32,
    radicand_width: f32,
) -> String {
    let h = (y_bot - y_top).max(6.0);
    let x_tick = x_hook + hook_width * 0.18;
    let x_valley = x_hook + hook_width * 0.48;
    let x_apex = x_hook + hook_width;
    let x_end = x_apex + radicand_width;
    let y_hook_start = y_top + h * 0.58;
    let y_tick_top = y_top + h * 0.50;
    format!(
        "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
        x_hook, y_hook_start, x_tick, y_tick_top, x_valley, y_bot, x_apex, y_top, x_end, y_top
    )
}
