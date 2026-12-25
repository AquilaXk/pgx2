#![forbid(unsafe_code)]

use pgx2_font::SfntTag;

/// Enumerates `Script` variants for `unicode_props`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Script {
    Common,
    Inherited,
    Latin,
    Hangul,
    Han,
    Hiragana,
    Katakana,
    Bopomofo,
    Arabic,
    Hebrew,
    Cyrillic,
    Greek,
    Devanagari,
    Bengali,
    Thai,
    Georgian,
    Armenian,
}

impl Script {
    /// Converts `Script` using `to_opentype_tag`.
    pub const fn to_opentype_tag(self) -> SfntTag {
        match self {
            Script::Latin => SfntTag::from_bytes(*b"latn"),
            Script::Hangul => SfntTag::from_bytes(*b"hang"),
            Script::Han => SfntTag::from_bytes(*b"hani"),
            Script::Hiragana | Script::Katakana => SfntTag::from_bytes(*b"kana"),
            Script::Bopomofo => SfntTag::from_bytes(*b"bopo"),
            Script::Arabic => SfntTag::from_bytes(*b"arab"),
            Script::Hebrew => SfntTag::from_bytes(*b"hebr"),
            Script::Cyrillic => SfntTag::from_bytes(*b"cyrl"),
            Script::Greek => SfntTag::from_bytes(*b"grek"),
            Script::Devanagari => SfntTag::from_bytes(*b"deva"),
            Script::Bengali => SfntTag::from_bytes(*b"beng"),
            Script::Thai => SfntTag::from_bytes(*b"thai"),
            Script::Georgian => SfntTag::from_bytes(*b"geor"),
            Script::Armenian => SfntTag::from_bytes(*b"armn"),
            Script::Common | Script::Inherited => SfntTag::from_bytes(*b"DFLT"),
        }
    }

    /// Returns whether `Script` satisfies `is_cjk`.
    #[inline]
    pub const fn is_cjk(self) -> bool {
        matches!(
            self,
            Script::Hangul | Script::Han | Script::Hiragana | Script::Katakana | Script::Bopomofo
        )
    }

    /// Returns whether `Script` satisfies `is_complex_joining`.
    #[inline]
    pub const fn is_complex_joining(self) -> bool {
        matches!(self, Script::Arabic)
    }

    /// Executes `classify` on `Script`.
    pub const fn classify(ch: char) -> Self {
        let u = ch as u32;
        match u {
            0x0041..=0x005A
            | 0x0061..=0x007A
            | 0x00C0..=0x00D6
            | 0x00D8..=0x00F6
            | 0x00F8..=0x02AF
            | 0x1E00..=0x1EFF
            | 0x2C60..=0x2C7F
            | 0xA720..=0xA7FF
            | 0xFB00..=0xFB06
            | 0xFF21..=0xFF3A
            | 0xFF41..=0xFF5A => Script::Latin,

            0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF => Script::Inherited,

            0x0370..=0x03FF | 0x1F00..=0x1FFF => Script::Greek,
            0x0400..=0x052F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Script::Cyrillic,
            0x0530..=0x058F => Script::Armenian,
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Script::Hebrew,
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => Script::Arabic,
            0x0900..=0x097F | 0xA8E0..=0xA8FF => Script::Devanagari,
            0x0980..=0x09FF => Script::Bengali,
            0x0E00..=0x0E7F => Script::Thai,
            0x10A0..=0x10FF | 0x2D00..=0x2D2F => Script::Georgian,

            0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7AF
            | 0xD7B0..=0xD7FF
            | 0xFFA0..=0xFFDC => Script::Hangul,

            0x3040..=0x309F | 0x1B001..=0x1B11F => Script::Hiragana,
            0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9D => Script::Katakana,
            0x3100..=0x312F | 0x31A0..=0x31BF => Script::Bopomofo,

            0x2E80..=0x2FDF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2CEAF
            | 0x2F800..=0x2FA1F => Script::Han,

            _ => Script::Common,
        }
    }
}

/// Computes or performs `resolve_script_runs` in `unicode_props`.
pub fn resolve_script_runs(chars: &[char]) -> Vec<Script> {
    if chars.is_empty() {
        return Vec::new();
    }
    let mut resolved = Vec::with_capacity(chars.len());
    let mut bracket_stack: Vec<(char, Script)> = Vec::with_capacity(16);
    let mut last_real = Script::Common;

    for &ch in chars {
        let mut sc = Script::classify(ch);
        if sc == Script::Common {
            if let Some(close) = matching_closing_bracket(ch) {
                let inherited = if last_real != Script::Common {
                    last_real
                } else {
                    Script::Latin
                };
                if bracket_stack.len() < 32 {
                    bracket_stack.push((close, inherited));
                }
                sc = inherited;
            } else if is_closing_bracket(ch) {
                while let Some((expected, open_sc)) = bracket_stack.pop() {
                    if expected == ch {
                        sc = open_sc;
                        last_real = open_sc;
                        break;
                    }
                }
            }
        }
        if sc == Script::Inherited || sc == Script::Common {
            if last_real != Script::Common {
                sc = last_real;
            }
        } else {
            last_real = sc;
        }
        resolved.push(sc);
    }

    let mut forward_real = Script::Latin;
    for &sc in &resolved {
        if sc != Script::Common && sc != Script::Inherited {
            forward_real = sc;
            break;
        }
    }
    for sc in &mut resolved {
        if *sc == Script::Common || *sc == Script::Inherited {
            *sc = forward_real;
        } else {
            forward_real = *sc;
        }
    }
    resolved
}

/// Computes or performs `matching_closing_bracket` in `unicode_props`.
pub const fn matching_closing_bracket(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '<' => Some('>'),
        '\u{2018}' => Some('\u{2019}'),
        '\u{201C}' => Some('\u{201D}'),
        '\u{3008}' => Some('\u{3009}'),
        '\u{300A}' => Some('\u{300B}'),
        '\u{300C}' => Some('\u{300D}'),
        '\u{300E}' => Some('\u{300F}'),
        '\u{3010}' => Some('\u{3011}'),
        '\u{3014}' => Some('\u{3015}'),
        '\u{FF08}' => Some('\u{FF09}'),
        '\u{FF3B}' => Some('\u{FF3D}'),
        '\u{FF5B}' => Some('\u{FF5D}'),
        _ => None,
    }
}

/// Computes or performs `is_closing_bracket` in `unicode_props`.
pub const fn is_closing_bracket(ch: char) -> bool {
    matches!(
        ch,
        ')' | ']'
            | '}'
            | '>'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{3009}'
            | '\u{300B}'
            | '\u{300D}'
            | '\u{300F}'
            | '\u{3011}'
            | '\u{3015}'
            | '\u{FF09}'
            | '\u{FF3D}'
            | '\u{FF5D}'
    )
}

/// Enumerates `GraphemeProp` variants for `unicode_props`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphemeProp {
    Other,
    Cr,
    Lf,
    Control,
    Extend,
    Zwj,
    RegionalIndicator,
    Prepend,
    SpacingMark,
    HangulL,
    HangulV,
    HangulT,
    HangulLv,
    HangulLvt,
    ExtendedPictographic,
}

impl GraphemeProp {
    /// Executes `classify` on `GraphemeProp`.
    pub const fn classify(ch: char) -> Self {
        let u = ch as u32;
        match u {
            0x000D => Self::Cr,
            0x000A => Self::Lf,
            0x200D => Self::Zwj,
            0x200C => Self::Extend,
            0x0000..=0x001F
            | 0x007F..=0x009F
            | 0x00AD
            | 0x200B
            | 0x200E..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x206F
            | 0xFEFF => Self::Control,

            0x0600..=0x0605 | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 => Self::Prepend,

            0x1F1E6..=0x1F1FF => Self::RegionalIndicator,

            0x1100..=0x115F | 0xA960..=0xA97C => Self::HangulL,
            0x1160..=0x11A7 | 0xD7B0..=0xD7C6 => Self::HangulV,
            0x11A8..=0x11FF | 0xD7CB..=0xD7FB => Self::HangulT,
            0xAC00..=0xD7A3 => {
                if (u - 0xAC00).is_multiple_of(28) {
                    Self::HangulLv
                } else {
                    Self::HangulLvt
                }
            }

            0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0901..=0x0902
            | 0x093C
            | 0x0941..=0x0948
            | 0x094D
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0x302A..=0x302D
            | 0x3099..=0x309A
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0100..=0xE01EF => Self::Extend,

            0x0903 | 0x093E..=0x0940 | 0x0949..=0x094C | 0x0982..=0x0983 | 0x0E33 => {
                Self::SpacingMark
            }

            0x2600..=0x27BF | 0x1F300..=0x1F9FF | 0x1FA70..=0x1FAFF => Self::ExtendedPictographic,

            _ => Self::Other,
        }
    }
}

/// Represents `GraphemeClusterSpan` (grapheme cluster span) in `unicode_props`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphemeClusterSpan {
    pub byte_start: usize,
    pub byte_end: usize,
    pub utf16_start: u32,
    pub utf16_len: u16,
}

/// Computes or performs `segment_grapheme_clusters` in `unicode_props`.
pub fn segment_grapheme_clusters(text: &str, base_utf16: u32) -> Vec<GraphemeClusterSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut iter = text.char_indices().peekable();

    let (mut cluster_byte_start, first_ch) = match iter.next() {
        Some(x) => x,
        None => return out,
    };
    let mut cluster_u16_start = base_utf16;
    let mut cur_u16 = base_utf16 + (first_ch.len_utf16() as u32);
    let mut prev_prop = GraphemeProp::classify(first_ch);
    let mut ri_run_len: usize = if prev_prop == GraphemeProp::RegionalIndicator {
        1
    } else {
        0
    };
    let mut ext_pict_armed = prev_prop == GraphemeProp::ExtendedPictographic;

    for (byte_idx, ch) in iter {
        let next_prop = GraphemeProp::classify(ch);
        let should_break = should_break_grapheme(prev_prop, next_prop, ri_run_len, ext_pict_armed);

        if should_break {
            out.push(GraphemeClusterSpan {
                byte_start: cluster_byte_start,
                byte_end: byte_idx,
                utf16_start: cluster_u16_start,
                utf16_len: (cur_u16 - cluster_u16_start).min(u16::MAX as u32) as u16,
            });
            cluster_byte_start = byte_idx;
            cluster_u16_start = cur_u16;
            ri_run_len = if next_prop == GraphemeProp::RegionalIndicator {
                1
            } else {
                0
            };
            ext_pict_armed = next_prop == GraphemeProp::ExtendedPictographic;
        } else {
            if next_prop == GraphemeProp::RegionalIndicator {
                ri_run_len += 1;
            } else {
                ri_run_len = 0;
            }
            match next_prop {
                GraphemeProp::ExtendedPictographic => ext_pict_armed = true,
                GraphemeProp::Extend | GraphemeProp::Zwj => {}
                _ => ext_pict_armed = false,
            }
        }

        prev_prop = next_prop;
        cur_u16 += ch.len_utf16() as u32;
    }

    out.push(GraphemeClusterSpan {
        byte_start: cluster_byte_start,
        byte_end: text.len(),
        utf16_start: cluster_u16_start,
        utf16_len: (cur_u16 - cluster_u16_start).min(u16::MAX as u32) as u16,
    });
    out
}

#[inline]
fn should_break_grapheme(
    prev: GraphemeProp,
    next: GraphemeProp,
    ri_run_len: usize,
    ext_pict_armed: bool,
) -> bool {
    if prev == GraphemeProp::Cr && next == GraphemeProp::Lf {
        return false;
    }
    if matches!(
        prev,
        GraphemeProp::Control | GraphemeProp::Cr | GraphemeProp::Lf
    ) || matches!(
        next,
        GraphemeProp::Control | GraphemeProp::Cr | GraphemeProp::Lf
    ) {
        return true;
    }
    if prev == GraphemeProp::HangulL
        && matches!(
            next,
            GraphemeProp::HangulL
                | GraphemeProp::HangulV
                | GraphemeProp::HangulLv
                | GraphemeProp::HangulLvt
        )
    {
        return false;
    }
    if matches!(prev, GraphemeProp::HangulLv | GraphemeProp::HangulV)
        && matches!(next, GraphemeProp::HangulV | GraphemeProp::HangulT)
    {
        return false;
    }
    if matches!(prev, GraphemeProp::HangulLvt | GraphemeProp::HangulT)
        && next == GraphemeProp::HangulT
    {
        return false;
    }
    if matches!(
        next,
        GraphemeProp::Extend | GraphemeProp::Zwj | GraphemeProp::SpacingMark
    ) {
        return false;
    }
    if prev == GraphemeProp::Prepend {
        return false;
    }
    if prev == GraphemeProp::Zwj && next == GraphemeProp::ExtendedPictographic && ext_pict_armed {
        return false;
    }
    if prev == GraphemeProp::RegionalIndicator
        && next == GraphemeProp::RegionalIndicator
        && (ri_run_len % 2 == 1)
    {
        return false;
    }
    true
}

/// Enumerates `VerticalOrientation` variants for `unicode_props`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalOrientation {
    Upright,
    Rotated90Cw,
    TransformedUpright,
    TransformedOrRotated,
}

impl VerticalOrientation {
    /// Executes `classify` on `VerticalOrientation`.
    pub const fn classify(ch: char) -> Self {
        let u = ch as u32;
        if matches!(
            u,
            0x2014..=0x2015
                | 0x2025..=0x2026
                | 0x301C
                | 0xFF08..=0xFF09
                | 0xFF3B..=0xFF3D
                | 0xFF5B..=0xFF60
        ) {
            return Self::TransformedOrRotated;
        }
        if matches!(
            u,
            0x3001..=0x3002
                | 0x3008..=0x301B
                | 0x301D..=0x301F
                | 0x3041
                | 0x3043
                | 0x3045
                | 0x3047
                | 0x3049
                | 0x3063
                | 0x3083
                | 0x3085
                | 0x3087
                | 0x308E
                | 0x30A1
                | 0x30A3
                | 0x30A5
                | 0x30A7
                | 0x30A9
                | 0x30C3
                | 0x30E3
                | 0x30E5
                | 0x30E7
                | 0x30EE
                | 0x30FC
                | 0xFF01
                | 0xFF0C
                | 0xFF0E
                | 0xFF1A..=0xFF1B
                | 0xFF1F
        ) {
            return Self::TransformedUpright;
        }
        if matches!(
            u,
            0x1100..=0x11FF
                | 0x2E80..=0x31BF
                | 0x3200..=0x9FFF
                | 0xA960..=0xA97F
                | 0xAC00..=0xD7FF
                | 0xF900..=0xFAFF
                | 0xFE10..=0xFE1F
                | 0xFE30..=0xFE4F
                | 0xFF00..=0xFF60
                | 0x1F200..=0x1FAFF
                | 0x20000..=0x2FA1F
        ) {
            return Self::Upright;
        }
        Self::Rotated90Cw
    }

    /// Executes `prefers_upright` on `VerticalOrientation`.
    #[inline]
    pub const fn prefers_upright(self) -> bool {
        matches!(self, Self::Upright | Self::TransformedUpright)
    }
}

/// Enumerates `ArabicJoiningType` variants for `unicode_props`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArabicJoiningType {
    NonJoining,
    RightJoining,
    DualJoining,
    JoinCausing,
    Transparent,
}

/// Enumerates `ArabicPositionalForm` variants for `unicode_props`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArabicPositionalForm {
    None,
    Isolated,
    Initial,
    Medial,
    Final,
}

impl ArabicPositionalForm {
    /// Executes `feature_tag` on `ArabicPositionalForm`.
    pub const fn feature_tag(self) -> Option<SfntTag> {
        match self {
            Self::None => None,
            Self::Isolated => Some(SfntTag::from_bytes(*b"isol")),
            Self::Initial => Some(SfntTag::from_bytes(*b"init")),
            Self::Medial => Some(SfntTag::from_bytes(*b"medi")),
            Self::Final => Some(SfntTag::from_bytes(*b"fina")),
        }
    }
}

impl ArabicJoiningType {
    /// Executes `classify` on `ArabicJoiningType`.
    pub const fn classify(ch: char) -> Self {
        let u = ch as u32;
        match u {
            0x200D | 0x0640 => Self::JoinCausing,
            0x200C => Self::NonJoining,
            0x0300..=0x036F
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0xFE00..=0xFE0F => Self::Transparent,

            0x0622..=0x0625
            | 0x0627
            | 0x0629
            | 0x062F..=0x0632
            | 0x0648
            | 0x0671..=0x0677
            | 0x0688..=0x0699
            | 0x06C0..=0x06CB
            | 0x06CD
            | 0x06D2..=0x06D3 => Self::RightJoining,

            0x0626
            | 0x0628
            | 0x062A..=0x062E
            | 0x0633..=0x063F
            | 0x0641..=0x0647
            | 0x0649..=0x064A
            | 0x0678..=0x0687
            | 0x069A..=0x06BF
            | 0x06CC
            | 0x06CE..=0x06D1 => Self::DualJoining,

            _ => Self::NonJoining,
        }
    }

    /// Executes `joins_to_left` on `ArabicJoiningType`.
    #[inline]
    pub const fn joins_to_left(self) -> bool {
        matches!(self, Self::DualJoining | Self::JoinCausing)
    }

    /// Executes `joins_to_right` on `ArabicJoiningType`.
    #[inline]
    pub const fn joins_to_right(self) -> bool {
        matches!(
            self,
            Self::RightJoining | Self::DualJoining | Self::JoinCausing
        )
    }
}

/// Computes or performs `compute_arabic_joining_forms` in `unicode_props`.
pub fn compute_arabic_joining_forms(chars: &[char]) -> Vec<ArabicPositionalForm> {
    let n = chars.len();
    let types: Vec<ArabicJoiningType> = chars
        .iter()
        .map(|&c| ArabicJoiningType::classify(c))
        .collect();
    let mut forms = vec![ArabicPositionalForm::None; n];

    for i in 0..n {
        let jt = types[i];
        if !matches!(
            jt,
            ArabicJoiningType::RightJoining | ArabicJoiningType::DualJoining
        ) {
            continue;
        }
        let prev_joins = (0..i)
            .rev()
            .find(|&k| types[k] != ArabicJoiningType::Transparent)
            .is_some_and(|k| types[k].joins_to_left());

        let next_joins = if jt == ArabicJoiningType::DualJoining {
            ((i + 1)..n)
                .find(|&k| types[k] != ArabicJoiningType::Transparent)
                .is_some_and(|k| types[k].joins_to_right())
        } else {
            false
        };

        forms[i] = match (prev_joins, next_joins) {
            (false, false) => ArabicPositionalForm::Isolated,
            (false, true) => ArabicPositionalForm::Initial,
            (true, true) => ArabicPositionalForm::Medial,
            (true, false) => ArabicPositionalForm::Final,
        };
    }
    forms
}
