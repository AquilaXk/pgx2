#![forbid(unsafe_code)]

use crate::shaper::ShapedGlyph;
use pgx2_contracts::Q26Pt;

/// Represents `HyphenBreakCandidate` (hyphen break candidate) in `hyphen_justify`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HyphenBreakCandidate {
    pub char_index: usize,
    pub utf16_offset: u32,
    pub is_explicit_soft_hyphen: bool,
}

/// Computes or performs `find_word_hyphenation_points` in `hyphen_justify`.
pub fn find_word_hyphenation_points(word: &str, base_utf16: u32) -> Vec<HyphenBreakCandidate> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 5 {
        return Vec::new();
    }
    let mut u16_offs = Vec::with_capacity(chars.len() + 1);
    let mut cur = base_utf16;
    for &c in &chars {
        u16_offs.push(cur);
        cur += c.len_utf16() as u32;
    }
    u16_offs.push(cur);

    let mut out = Vec::new();
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '\u{00AD}' && idx >= 2 && idx + 2 < chars.len() {
            out.push(HyphenBreakCandidate {
                char_index: idx + 1,
                utf16_offset: u16_offs[idx + 1],
                is_explicit_soft_hyphen: true,
            });
        }
    }
    if !out.is_empty() {
        return out;
    }

    if !chars.iter().all(|c| c.is_ascii_alphabetic()) {
        return out;
    }
    let lower: String = chars.iter().map(|c| c.to_ascii_lowercase()).collect();
    let bytes = lower.as_bytes();
    let n = bytes.len();

    for &pref in &[
        "inter", "trans", "super", "under", "hyper", "micro", "multi", "over", "anti", "auto",
        "post", "pre", "sub", "non", "dis", "mis", "con", "pro",
    ] {
        let plen = pref.len();
        if plen >= 2 && n >= plen + 3 && lower.starts_with(pref) {
            out.push(HyphenBreakCandidate {
                char_index: plen,
                utf16_offset: u16_offs[plen],
                is_explicit_soft_hyphen: false,
            });
            break;
        }
    }

    for i in 2..(n.saturating_sub(3)) {
        let c0 = bytes[i - 1];
        let c1 = bytes[i];
        if !is_ascii_vowel(c0)
            && c0 == c1
            && !matches!(c0, b'l' | b's' | b'z')
            && bytes[..i].iter().any(|&b| is_ascii_vowel(b))
            && bytes[i..].iter().any(|&b| is_ascii_vowel(b))
            && !out.iter().any(|h| h.char_index == i)
        {
            out.push(HyphenBreakCandidate {
                char_index: i,
                utf16_offset: u16_offs[i],
                is_explicit_soft_hyphen: false,
            });
        }
    }

    for &suf in &[
        "ation", "ition", "ment", "ness", "able", "ible", "tion", "sion", "ture", "ling", "less",
        "ship", "ward", "ing", "ful",
    ] {
        let slen = suf.len();
        if slen >= 3 && n >= slen + 2 && lower.ends_with(suf) {
            let split = n - slen;
            if bytes[..split].iter().any(|&b| is_ascii_vowel(b))
                && !out.iter().any(|h| h.char_index == split)
            {
                out.push(HyphenBreakCandidate {
                    char_index: split,
                    utf16_offset: u16_offs[split],
                    is_explicit_soft_hyphen: false,
                });
            }
            break;
        }
    }

    out.sort_by_key(|c| c.char_index);
    out
}

#[inline]
const fn is_ascii_vowel(b: u8) -> bool {
    matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y')
}

/// Enumerates `JustificationPriority` variants for `hyphen_justify`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustificationPriority {
    InterWordSpace = 1,
    CjkScriptBoundary = 2,
    InterCjkIdeograph = 3,
    InterLetterFallback = 4,
}

/// Represents `JustifiedGlyphPosition` (justified glyph position) in `hyphen_justify`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JustifiedGlyphPosition {
    pub glyph_index: usize,
    pub x_q26: Q26Pt,
    pub effective_advance_q26: Q26Pt,
}

/// Computes or performs `justify_shaped_line_multi_priority` in `hyphen_justify`.
pub fn justify_shaped_line_multi_priority(
    text_chars: &[char],
    base_utf16: u32,
    glyphs: &[ShapedGlyph],
    target_width: Q26Pt,
) -> Vec<JustifiedGlyphPosition> {
    if glyphs.is_empty() {
        return Vec::new();
    }
    let natural_w: i32 = glyphs.iter().map(|g| g.x_advance.0).sum();
    let slack = target_width.0 - natural_w;

    if slack <= 0 {
        let mut pen = 0i32;
        return glyphs
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let pos = JustifiedGlyphPosition {
                    glyph_index: i,
                    x_q26: Q26Pt(pen + g.x_offset.0),
                    effective_advance_q26: g.x_advance,
                };
                pen += g.x_advance.0;
                pos
            })
            .collect();
    }

    let mut char_by_u16 = Vec::with_capacity(text_chars.len());
    let mut cu = base_utf16;
    for &c in text_chars {
        char_by_u16.push((cu, c));
        cu += c.len_utf16() as u32;
    }
    let lookup_char = |u16_off: u32| -> char {
        char_by_u16
            .binary_search_by_key(&u16_off, |p| p.0)
            .ok()
            .map(|i| char_by_u16[i].1)
            .unwrap_or('a')
    };

    let mut space_slots = Vec::new();
    let mut cjk_slots = Vec::new();
    let mut letter_slots = Vec::new();

    let last_base = glyphs
        .iter()
        .enumerate()
        .rev()
        .find(|(_, g)| !g.is_mark)
        .map(|(i, _)| i)
        .unwrap_or(0);

    for (i, g) in glyphs.iter().enumerate() {
        if g.is_mark || i >= last_base {
            continue;
        }
        let ch = lookup_char(g.cluster_utf16);
        if ch == ' ' || ch == '\u{3000}' {
            space_slots.push(i);
        } else if is_cjk_justifiable(ch) {
            cjk_slots.push(i);
        } else {
            letter_slots.push(i);
        }
    }

    let mut extra_per_glyph = vec![0i32; glyphs.len()];
    let max_space_stretch = (target_width.0 / 12).max(256);

    let mut rem_slack = slack;
    if !space_slots.is_empty() {
        let cap = (space_slots.len() as i32).saturating_mul(max_space_stretch);
        let alloc = rem_slack.min(cap);
        distribute_bresenham(alloc, &space_slots, &mut extra_per_glyph);
        rem_slack -= alloc;
    }
    if rem_slack > 0 && !cjk_slots.is_empty() {
        distribute_bresenham(rem_slack, &cjk_slots, &mut extra_per_glyph);
        rem_slack = 0;
    }
    if rem_slack > 0 && !space_slots.is_empty() {
        distribute_bresenham(rem_slack, &space_slots, &mut extra_per_glyph);
        rem_slack = 0;
    }
    if rem_slack > 0 && !letter_slots.is_empty() {
        distribute_bresenham(rem_slack, &letter_slots, &mut extra_per_glyph);
    }

    let mut pen = 0i32;
    glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let eff = g.x_advance.0 + extra_per_glyph[i];
            let pos = JustifiedGlyphPosition {
                glyph_index: i,
                x_q26: Q26Pt(pen + g.x_offset.0),
                effective_advance_q26: Q26Pt(eff),
            };
            pen += eff;
            pos
        })
        .collect()
}

fn distribute_bresenham(total: i32, slots: &[usize], extra: &mut [i32]) {
    if slots.is_empty() || total <= 0 {
        return;
    }
    let n = slots.len() as i32;
    let base = total / n;
    let rem = total % n;
    let mut err = 0i32;
    for &idx in slots {
        err += rem;
        let bump = if err >= n {
            err -= n;
            1
        } else {
            0
        };
        extra[idx] += base + bump;
    }
}

#[inline]
const fn is_cjk_justifiable(ch: char) -> bool {
    let u = ch as u32;
    (u >= 0xAC00 && u <= 0xD7A3)
        || (u >= 0x3040 && u <= 0x30FF)
        || (u >= 0x3400 && u <= 0x9FFF)
        || (u >= 0xF900 && u <= 0xFAFF)
}
