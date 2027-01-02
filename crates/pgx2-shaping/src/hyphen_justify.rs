#![forbid(unsafe_code)]

use crate::shaper::{ShapedGlyph, ShapedLine};
use pgx2_contracts::Q26Pt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HyphenBreakCandidate {
    pub char_index: usize,
    pub utf16_offset: u32,
    pub is_explicit_soft_hyphen: bool,
}

pub fn find_word_hyphenation_points(word: &str, base_utf16: u32) -> Vec<HyphenBreakCandidate> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 3 {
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
        if ch == '\u{00AD}' && idx >= 1 && idx + 1 < chars.len() {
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
    if chars.len() < 5 {
        return Vec::new();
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustificationPriority {
    InterWordSpace = 1,
    CjkScriptBoundary = 2,
    InterCjkIdeograph = 3,
    InterLetterFallback = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JustifiedGlyphPosition {
    pub glyph_index: usize,
    pub x_q26: Q26Pt,
    pub effective_advance_q26: Q26Pt,
}

#[inline]
const fn is_hard_line_break_char(ch: char) -> bool {
    matches!(ch, '\u{2028}' | '\u{2029}' | '\n' | '\r')
}

#[inline]
const fn is_trimmable_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\u{3000}')
}

fn natural_positions(glyphs: &[ShapedGlyph]) -> Vec<JustifiedGlyphPosition> {
    let mut pen = 0i32;
    glyphs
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
        .collect()
}

pub fn justify_shaped_line_multi_priority(
    text_chars: &[char],
    base_utf16: u32,
    glyphs: &[ShapedGlyph],
    target_width: Q26Pt,
) -> Vec<JustifiedGlyphPosition> {
    if glyphs.is_empty() {
        return Vec::new();
    }
    if text_chars.iter().any(|&c| is_hard_line_break_char(c)) {
        return natural_positions(glyphs);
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

    let first_visible_base = glyphs
        .iter()
        .enumerate()
        .find(|(_, g)| !g.is_mark && !is_trimmable_space(lookup_char(g.cluster_utf16)))
        .map(|(i, _)| i);
    let last_visible_base = glyphs
        .iter()
        .enumerate()
        .rev()
        .find(|(_, g)| !g.is_mark && !is_trimmable_space(lookup_char(g.cluster_utf16)))
        .map(|(i, _)| i);

    let (Some(first_visible), Some(last_visible)) = (first_visible_base, last_visible_base) else {
        return natural_positions(glyphs);
    };

    let mut visible_end = last_visible + 1;
    while visible_end < glyphs.len() && glyphs[visible_end].is_mark {
        visible_end += 1;
    }
    let visible_natural_w: i32 = glyphs[..visible_end].iter().map(|g| g.x_advance.0).sum();
    let slack = target_width.0 - visible_natural_w;

    if slack <= 0 || first_visible >= last_visible {
        return natural_positions(glyphs);
    }

    let mut space_slots = Vec::new();
    let mut cjk_boundary_slots = Vec::new();
    let mut cjk_slots = Vec::new();
    let mut letter_slots = Vec::new();

    for i in first_visible..last_visible {
        let g = &glyphs[i];
        if g.is_mark {
            continue;
        }
        let ch = lookup_char(g.cluster_utf16);
        let next_base_ch = glyphs[(i + 1)..=last_visible]
            .iter()
            .find(|ng| !ng.is_mark)
            .map(|ng| lookup_char(ng.cluster_utf16));

        if ch == ' ' || ch == '\u{3000}' {
            space_slots.push(i);
        } else if is_cjk_script_boundary(ch, next_base_ch) {
            cjk_boundary_slots.push(i);
        } else if is_cjk_justifiable(ch) || is_cjk_closing_punct(ch) {
            cjk_slots.push(i);
        } else {
            letter_slots.push(i);
        }
    }

    let mut extra_per_glyph = vec![0i32; glyphs.len()];
    let max_space_stretch = (target_width.0 / 12).max(256);
    let max_boundary_stretch = (target_width.0 / 24).max(128);

    let mut rem_slack = slack;
    if !space_slots.is_empty() {
        let cap = (space_slots.len() as i32).saturating_mul(max_space_stretch);
        let alloc = rem_slack.min(cap);
        distribute_bresenham(alloc, &space_slots, &mut extra_per_glyph);
        rem_slack -= alloc;
    }
    if rem_slack > 0 && !cjk_boundary_slots.is_empty() {
        let alloc = if cjk_slots.is_empty() && space_slots.is_empty() {
            rem_slack
        } else {
            let cap = (cjk_boundary_slots.len() as i32).saturating_mul(max_boundary_stretch);
            rem_slack.min(cap)
        };
        distribute_bresenham(alloc, &cjk_boundary_slots, &mut extra_per_glyph);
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

/// Applies multi-priority justification to a `ShapedLine` in place, suppressing justification
/// on the final line of a paragraph or any line containing a `U+2028`/newline hard break.
#[doc(hidden)]
pub fn justify_shaped_line_in_place(
    line_text: &str,
    base_utf16: u32,
    line: &mut ShapedLine,
    target_width: Q26Pt,
    is_last_line: bool,
) -> Vec<JustifiedGlyphPosition> {
    if line.glyphs.is_empty() {
        return Vec::new();
    }
    if is_last_line || line_text.chars().any(is_hard_line_break_char) {
        return natural_positions(&line.glyphs);
    }
    let chars: Vec<char> = line_text.chars().collect();
    let positions =
        justify_shaped_line_multi_priority(&chars, base_utf16, &line.glyphs, target_width);
    let mut total_adv = 0i32;
    for (glyph, pos) in line.glyphs.iter_mut().zip(positions.iter()) {
        glyph.x_advance = pos.effective_advance_q26;
        total_adv = total_adv.saturating_add(pos.effective_advance_q26.0);
    }
    line.total_advance = Q26Pt(total_adv);
    positions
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
const fn is_cjk_script_boundary(ch: char, next_ch: Option<char>) -> bool {
    let Some(nxt) = next_ch else {
        return false;
    };
    if is_trimmable_space(ch) || is_trimmable_space(nxt) {
        return false;
    }
    let c0 = is_cjk_justifiable(ch);
    let c1 = is_cjk_justifiable(nxt);
    (c0 && nxt.is_ascii_alphanumeric()) || (ch.is_ascii_alphanumeric() && c1)
}

#[inline]
const fn is_cjk_closing_punct(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3001
            | 0x3002
            | 0x3009
            | 0x300B
            | 0x300D
            | 0x300F
            | 0x3011
            | 0x3015
            | 0xFF09
            | 0xFF0C
            | 0xFF0E
    )
}

#[inline]
const fn is_cjk_justifiable(ch: char) -> bool {
    let u = ch as u32;
    (u >= 0xAC00 && u <= 0xD7A3)
        || (u >= 0x3040 && u <= 0x30FF)
        || (u >= 0x3400 && u <= 0x9FFF)
        || (u >= 0xF900 && u <= 0xFAFF)
        || (u >= 0x20000 && u <= 0x2FA1F)
}
