#![forbid(unsafe_code)]

use pgx2_contracts::Q26Pt;

const HANGUL_SBASE: u32 = 0xAC00;
const HANGUL_LBASE: u32 = 0x1100;
const HANGUL_VBASE: u32 = 0x1161;
const HANGUL_TBASE: u32 = 0x11A7;
const HANGUL_LCOUNT: u32 = 19;
const HANGUL_VCOUNT: u32 = 21;
const HANGUL_TCOUNT: u32 = 28;
const HANGUL_NCOUNT: u32 = HANGUL_VCOUNT * HANGUL_TCOUNT;
const HANGUL_SCOUNT: u32 = HANGUL_LCOUNT * HANGUL_NCOUNT;

/// Represents `NormalizedTextMapping` (normalized text mapping) in `complex_scripts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTextMapping {
    pub normalized: String,
    pub char_to_source_utf16: Vec<(u32, u16)>,
}

/// Computes or performs `compose_hangul_nfd_preserving_utf16` in `complex_scripts`.
pub fn compose_hangul_nfd_preserving_utf16(input: &str, base_utf16: u32) -> NormalizedTextMapping {
    compose_nfd_with_filter_preserving_utf16(input, base_utf16, |_| true)
}

/// Computes or performs `compose_nfd_with_filter_preserving_utf16` in `complex_scripts`.
pub fn compose_nfd_with_filter_preserving_utf16<F>(
    input: &str,
    base_utf16: u32,
    allow_composed: F,
) -> NormalizedTextMapping
where
    F: Fn(char) -> bool,
{
    if input.is_empty() {
        return NormalizedTextMapping {
            normalized: String::new(),
            char_to_source_utf16: Vec::new(),
        };
    }
    let mut out_chars: Vec<char> = Vec::with_capacity(input.len());
    let mut spans: Vec<(u32, u16)> = Vec::with_capacity(input.len());
    let mut cur_u16 = base_utf16;

    for ch in input.chars() {
        let cu_len = ch.len_utf16() as u16;
        let cp = ch as u32;

        if let Some(&last_ch) = out_chars.last() {
            let last_cp = last_ch as u32;

            if (HANGUL_LBASE..HANGUL_LBASE + HANGUL_LCOUNT).contains(&last_cp)
                && (HANGUL_VBASE..HANGUL_VBASE + HANGUL_VCOUNT).contains(&cp)
            {
                let l_idx = last_cp - HANGUL_LBASE;
                let v_idx = cp - HANGUL_VBASE;
                let lv = HANGUL_SBASE + (l_idx * HANGUL_VCOUNT + v_idx) * HANGUL_TCOUNT;
                if let Some(composed) = char::from_u32(lv) {
                    if let (Some(oc), Some(last_span)) = (out_chars.last_mut(), spans.last_mut()) {
                        *oc = composed;
                        last_span.1 = last_span.1.saturating_add(cu_len);
                        cur_u16 += cu_len as u32;
                        continue;
                    }
                }
            }

            if (HANGUL_SBASE..HANGUL_SBASE + HANGUL_SCOUNT).contains(&last_cp)
                && (last_cp - HANGUL_SBASE).is_multiple_of(HANGUL_TCOUNT)
                && ((HANGUL_TBASE + 1)..(HANGUL_TBASE + HANGUL_TCOUNT)).contains(&cp)
            {
                let t_idx = cp - HANGUL_TBASE;
                if let Some(composed) = char::from_u32(last_cp + t_idx) {
                    if let (Some(oc), Some(last_span)) = (out_chars.last_mut(), spans.last_mut()) {
                        *oc = composed;
                        last_span.1 = last_span.1.saturating_add(cu_len);
                        cur_u16 += cu_len as u32;
                        continue;
                    }
                }
            }

            if let Some(composed_lat) = compose_canonical_latin_diacritic(last_ch, ch) {
                if allow_composed(composed_lat) {
                    if let (Some(oc), Some(last_span)) = (out_chars.last_mut(), spans.last_mut()) {
                        *oc = composed_lat;
                        last_span.1 = last_span.1.saturating_add(cu_len);
                        cur_u16 += cu_len as u32;
                        continue;
                    }
                }
            }
        }

        out_chars.push(ch);
        spans.push((cur_u16, cu_len));
        cur_u16 += cu_len as u32;
    }

    NormalizedTextMapping {
        normalized: out_chars.into_iter().collect(),
        char_to_source_utf16: spans,
    }
}

/// Computes or performs `decompose_hangul_syllable_nfd` in `complex_scripts`.
pub fn decompose_hangul_syllable_nfd(ch: char) -> [Option<char>; 3] {
    let cp = ch as u32;
    if !(HANGUL_SBASE..HANGUL_SBASE + HANGUL_SCOUNT).contains(&cp) {
        return [Some(ch), None, None];
    }
    let s_idx = cp - HANGUL_SBASE;
    let l = char::from_u32(HANGUL_LBASE + s_idx / HANGUL_NCOUNT);
    let v = char::from_u32(HANGUL_VBASE + (s_idx % HANGUL_NCOUNT) / HANGUL_TCOUNT);
    let t_rem = s_idx % HANGUL_TCOUNT;
    let t = if t_rem > 0 {
        char::from_u32(HANGUL_TBASE + t_rem)
    } else {
        None
    };
    [l, v, t]
}

const fn compose_canonical_latin_diacritic(base: char, mark: char) -> Option<char> {
    match (base, mark) {
        ('A', '\u{0300}') => Some('\u{00C0}'),
        ('A', '\u{0301}') => Some('\u{00C1}'),
        ('A', '\u{0302}') => Some('\u{00C2}'),
        ('A', '\u{0308}') => Some('\u{00C4}'),
        ('A', '\u{030A}') => Some('\u{00C5}'),
        ('C', '\u{0327}') => Some('\u{00C7}'),
        ('E', '\u{0300}') => Some('\u{00C8}'),
        ('E', '\u{0301}') => Some('\u{00C9}'),
        ('E', '\u{0302}') => Some('\u{00CA}'),
        ('E', '\u{0308}') => Some('\u{00CB}'),
        ('I', '\u{0301}') => Some('\u{00CD}'),
        ('N', '\u{0303}') => Some('\u{00D1}'),
        ('O', '\u{0301}') => Some('\u{00D3}'),
        ('O', '\u{0308}') => Some('\u{00D6}'),
        ('U', '\u{0301}') => Some('\u{00DA}'),
        ('U', '\u{0308}') => Some('\u{00DC}'),
        ('a', '\u{0300}') => Some('\u{00E0}'),
        ('a', '\u{0301}') => Some('\u{00E1}'),
        ('a', '\u{0302}') => Some('\u{00E2}'),
        ('a', '\u{0308}') => Some('\u{00E4}'),
        ('a', '\u{030A}') => Some('\u{00E5}'),
        ('c', '\u{0327}') => Some('\u{00E7}'),
        ('e', '\u{0300}') => Some('\u{00E8}'),
        ('e', '\u{0301}') => Some('\u{00E9}'),
        ('e', '\u{0302}') => Some('\u{00EA}'),
        ('e', '\u{0308}') => Some('\u{00EB}'),
        ('i', '\u{0301}') => Some('\u{00ED}'),
        ('n', '\u{0303}') => Some('\u{00F1}'),
        ('o', '\u{0301}') => Some('\u{00F3}'),
        ('o', '\u{0308}') => Some('\u{00F6}'),
        ('u', '\u{0301}') => Some('\u{00FA}'),
        ('u', '\u{0308}') => Some('\u{00FC}'),
        _ => None,
    }
}

/// Enumerates `YakumonoClass` variants for `complex_scripts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YakumonoClass {
    NotYakumono,
    FullwidthOpenBracket,
    FullwidthCloseBracket,
    FullwidthCommaStop,
    FullwidthMiddleDot,
}

impl YakumonoClass {
    /// Executes `classify` on `YakumonoClass`.
    pub const fn classify(ch: char) -> Self {
        match ch {
            '\u{3008}' | '\u{300A}' | '\u{300C}' | '\u{300E}' | '\u{3010}' | '\u{3014}'
            | '\u{FF08}' | '\u{FF3B}' | '\u{FF5B}' => Self::FullwidthOpenBracket,
            '\u{3009}' | '\u{300B}' | '\u{300D}' | '\u{300F}' | '\u{3011}' | '\u{3015}'
            | '\u{FF09}' | '\u{FF3D}' | '\u{FF5D}' => Self::FullwidthCloseBracket,
            '\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}' => Self::FullwidthCommaStop,
            '\u{30FB}' | '\u{FF1A}' | '\u{FF1B}' => Self::FullwidthMiddleDot,
            _ => Self::NotYakumono,
        }
    }
}

/// Represents `CjkOpticalSpacingConfig` (cjk optical spacing config) in `complex_scripts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CjkOpticalSpacingConfig {
    pub compress_adjacent_yakumono: bool,
    pub cjk_latin_autospace: bool,
}

impl Default for CjkOpticalSpacingConfig {
    fn default() -> Self {
        Self {
            compress_adjacent_yakumono: true,
            cjk_latin_autospace: false,
        }
    }
}

/// Computes or performs `compute_cjk_optical_spacings_q26` in `complex_scripts`.
pub fn compute_cjk_optical_spacings_q26(
    chars: &[char],
    font_size: Q26Pt,
    cfg: CjkOpticalSpacingConfig,
) -> Vec<(i32, i32)> {
    let n = chars.len();
    let mut out = vec![(0i32, 0i32); n];
    if n < 2 {
        return out;
    }
    let half_em = font_size.0 / 2;
    let quarter_em = font_size.0 / 4;
    let eighth_em = font_size.0 / 8;

    for i in 0..(n - 1) {
        let c0 = chars[i];
        let c1 = chars[i + 1];

        if cfg.compress_adjacent_yakumono {
            let y0 = YakumonoClass::classify(c0);
            let y1 = YakumonoClass::classify(c1);
            match (y0, y1) {
                (
                    YakumonoClass::FullwidthCloseBracket | YakumonoClass::FullwidthCommaStop,
                    YakumonoClass::FullwidthCloseBracket | YakumonoClass::FullwidthCommaStop,
                ) => {
                    out[i].1 -= half_em;
                }
                (
                    YakumonoClass::FullwidthCloseBracket | YakumonoClass::FullwidthCommaStop,
                    YakumonoClass::FullwidthOpenBracket,
                ) => {
                    out[i].1 -= half_em;
                }
                (YakumonoClass::FullwidthOpenBracket, YakumonoClass::FullwidthOpenBracket) => {
                    out[i].1 -= quarter_em;
                    out[i + 1].0 -= quarter_em;
                }
                _ => {}
            }
        }

        if cfg.cjk_latin_autospace {
            let cjk0 = is_cjk_ideograph_or_hangul(c0);
            let cjk1 = is_cjk_ideograph_or_hangul(c1);
            let alnum0 = c0.is_ascii_alphanumeric();
            let alnum1 = c1.is_ascii_alphanumeric();
            if (cjk0 && alnum1) || (alnum0 && cjk1) {
                out[i].1 += eighth_em;
            }
        }
    }
    out
}

#[inline]
const fn is_cjk_ideograph_or_hangul(ch: char) -> bool {
    let u = ch as u32;
    (u >= 0xAC00 && u <= 0xD7A3)
        || (u >= 0x3040 && u <= 0x30FF)
        || (u >= 0x3400 && u <= 0x9FFF)
        || (u >= 0xF900 && u <= 0xFAFF)
}
