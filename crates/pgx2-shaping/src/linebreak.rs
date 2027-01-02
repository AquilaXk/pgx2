#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BreakClass {
    BK = 0,
    CR = 1,
    LF = 2,
    SP = 3,
    ZW = 4,
    WJ = 5,
    GL = 6,
    OP = 7,
    CL = 8,
    CP = 9,
    QU = 10,
    NS = 11,
    EX = 12,
    SY = 13,
    IS = 14,
    PR = 15,
    PO = 16,
    NU = 17,
    AL = 18,
    HL = 19,
    ID = 20,
    IN = 21,
    HY = 22,
    BA = 23,
    BB = 24,
    B2 = 25,
    CM = 26,
    ZWJ = 27,
    H2 = 28,
    H3 = 29,
    JL = 30,
    JV = 31,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairBreakRule {
    Prohibited = 0,
    IndirectOnly = 1,
    DirectAllowed = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CjkLineWrapPolicy {
    KoreanKeepAllWord,
    CjkNormalKinsoku,
    CjkStrictKinsoku,
}

impl BreakClass {
    pub const fn classify(ch: char, policy: CjkLineWrapPolicy) -> Self {
        let u = ch as u32;
        match u {
            0x000D => Self::CR,
            0x000A => Self::LF,
            0x000B | 0x000C | 0x0085 | 0x2028 | 0x2029 => Self::BK,
            0x0020 => Self::SP,
            0x200B => Self::ZW,
            0x2060 | 0xFEFF => Self::WJ,
            0x00A0 | 0x202F => Self::GL,
            0x200D => Self::ZWJ,

            0x0028 | 0x005B | 0x007B => Self::OP,
            0x0029 | 0x005D => Self::CP,
            0x007D => Self::CL,

            0x2018 | 0x201C | 0x3008 | 0x300A | 0x300C | 0x300E | 0x3010 | 0x3014 | 0xFF08
            | 0xFF3B | 0xFF5B => Self::OP,

            0x2019
            | 0x201D
            | 0x3001
            | 0x3002
            | 0x3009
            | 0x300B
            | 0x300D
            | 0x300F
            | 0x3011
            | 0x3015
            | 0xFE10..=0xFE19
            | 0xFF09
            | 0xFF0C
            | 0xFF0E
            | 0xFF3D
            | 0xFF5D
            | 0xFF61
            | 0xFF64 => Self::CL,

            0x0022 | 0x0027 => Self::QU,
            0x0021 | 0x003F | 0xFF01 | 0xFF1F => Self::EX,
            0x002F => Self::SY,
            0x002C | 0x002E | 0x003A | 0x003B => Self::IS,
            0x002D => Self::HY,
            0x0009 | 0x00AD | 0x2010 | 0x2012..=0x2013 => Self::BA,
            0x2014 => Self::B2,
            0x2024..=0x2026 => Self::IN,

            0x0024 | 0x00A3..=0x00A5 | 0x20A9..=0x20CF | 0xFF04 | 0xFFE0..=0xFFE6 => Self::PR,
            0x0025 | 0x00B0 | 0x2030..=0x2033 | 0x2103 | 0xFF05 => Self::PO,
            0x0030..=0x0039 | 0x0660..=0x0669 | 0x06F0..=0x06F9 | 0xFF10..=0xFF19 => Self::NU,

            0x3005
            | 0x303B
            | 0x309D..=0x309E
            | 0x30FC..=0x30FE
            | 0xFE54..=0xFE57
            | 0xFF1A..=0xFF1B
            | 0xFF65 => Self::NS,

            0x3041 | 0x3043 | 0x3045 | 0x3047 | 0x3049 | 0x3063 | 0x3083 | 0x3085 | 0x3087
            | 0x308E | 0x30A1 | 0x30A3 | 0x30A5 | 0x30A7 | 0x30A9 | 0x30C3 | 0x30E3 | 0x30E5
            | 0x30E7 | 0x30EE => match policy {
                CjkLineWrapPolicy::CjkStrictKinsoku => Self::NS,
                _ => Self::ID,
            },

            0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0x3099..=0x309A
            | 0xFE00..=0xFE0F
            | 0xE0100..=0xE01EF => Self::CM,

            0x05D0..=0x05EA | 0xFB1D..=0xFB4F => Self::HL,

            0x1100..=0x115F | 0xA960..=0xA97C => Self::JL,
            0x1160..=0x11A7 | 0xD7B0..=0xD7FB => Self::JV,
            0xAC00..=0xD7A3 => match policy {
                CjkLineWrapPolicy::KoreanKeepAllWord => Self::AL,
                _ => {
                    if (u - 0xAC00).is_multiple_of(28) {
                        Self::H2
                    } else {
                        Self::H3
                    }
                }
            },
            0x3131..=0x318E => match policy {
                CjkLineWrapPolicy::KoreanKeepAllWord => Self::AL,
                _ => Self::ID,
            },

            0x2E80..=0x2FDF
            | 0x3040..=0x312F
            | 0x3200..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x2FA1F => Self::ID,

            _ => Self::AL,
        }
    }
}

const fn build_pair_matrix() -> [u64; 32] {
    let mut rows = [0u64; 32];
    let mut b = 0usize;
    while b < 32 {
        let mut row: u64 = 0;
        let mut a = 0usize;
        while a < 32 {
            let rule = compute_pair_rule(b as u8, a as u8) as u64;
            row |= rule << (a * 2);
            a += 1;
        }
        rows[b] = row;
        b += 1;
    }
    rows
}

const fn compute_pair_rule(before: u8, after: u8) -> PairBreakRule {
    if after == (BreakClass::SP as u8)
        || after == (BreakClass::BK as u8)
        || after == (BreakClass::CR as u8)
        || after == (BreakClass::LF as u8)
        || after == (BreakClass::ZW as u8)
        || after == (BreakClass::WJ as u8)
        || after == (BreakClass::CM as u8)
        || after == (BreakClass::ZWJ as u8)
    {
        return PairBreakRule::Prohibited;
    }
    if before == (BreakClass::ZW as u8) {
        return PairBreakRule::DirectAllowed;
    }
    if before == (BreakClass::WJ as u8)
        || before == (BreakClass::OP as u8)
        || before == (BreakClass::ZWJ as u8)
    {
        return PairBreakRule::Prohibited;
    }
    if before == (BreakClass::GL as u8) || after == (BreakClass::GL as u8) {
        return PairBreakRule::Prohibited;
    }
    if after == (BreakClass::CL as u8)
        || after == (BreakClass::CP as u8)
        || after == (BreakClass::EX as u8)
        || after == (BreakClass::IS as u8)
        || after == (BreakClass::SY as u8)
    {
        return PairBreakRule::Prohibited;
    }
    if before == (BreakClass::QU as u8) || after == (BreakClass::QU as u8) {
        return PairBreakRule::IndirectOnly;
    }
    if (before == (BreakClass::CL as u8) || before == (BreakClass::CP as u8))
        && after == (BreakClass::NS as u8)
    {
        return PairBreakRule::IndirectOnly;
    }
    if after == (BreakClass::NS as u8)
        || after == (BreakClass::HY as u8)
        || after == (BreakClass::BA as u8)
    {
        return PairBreakRule::IndirectOnly;
    }
    if before == (BreakClass::B2 as u8) && after == (BreakClass::B2 as u8) {
        return PairBreakRule::IndirectOnly;
    }
    if before == (BreakClass::BB as u8) {
        return PairBreakRule::IndirectOnly;
    }

    let before_al = before == (BreakClass::AL as u8) || before == (BreakClass::HL as u8);
    let after_al = after == (BreakClass::AL as u8) || after == (BreakClass::HL as u8);

    if before_al && after_al {
        return PairBreakRule::IndirectOnly;
    }
    if (before_al && after == (BreakClass::NU as u8))
        || (before == (BreakClass::NU as u8) && after_al)
        || (before == (BreakClass::NU as u8) && after == (BreakClass::NU as u8))
    {
        return PairBreakRule::IndirectOnly;
    }
    if (before == (BreakClass::IS as u8) || before == (BreakClass::SY as u8))
        && after == (BreakClass::NU as u8)
    {
        return PairBreakRule::IndirectOnly;
    }
    if before == (BreakClass::IS as u8) && after_al {
        return PairBreakRule::IndirectOnly;
    }
    if (before_al
        || before == (BreakClass::NU as u8)
        || before == (BreakClass::ID as u8)
        || before == (BreakClass::IN as u8)
        || before == (BreakClass::H2 as u8)
        || before == (BreakClass::H3 as u8))
        && after == (BreakClass::IN as u8)
    {
        return PairBreakRule::IndirectOnly;
    }
    if before == (BreakClass::PR as u8)
        && (after_al
            || after == (BreakClass::NU as u8)
            || after == (BreakClass::ID as u8)
            || after == (BreakClass::H2 as u8)
            || after == (BreakClass::H3 as u8)
            || after == (BreakClass::JL as u8))
    {
        return PairBreakRule::IndirectOnly;
    }
    if (before == (BreakClass::NU as u8)
        || before_al
        || before == (BreakClass::ID as u8)
        || before == (BreakClass::H2 as u8)
        || before == (BreakClass::H3 as u8))
        && after == (BreakClass::PO as u8)
    {
        return PairBreakRule::IndirectOnly;
    }
    if (before_al || before == (BreakClass::NU as u8)) && after == (BreakClass::OP as u8) {
        return PairBreakRule::IndirectOnly;
    }
    if before == (BreakClass::CP as u8) && (after_al || after == (BreakClass::NU as u8)) {
        return PairBreakRule::IndirectOnly;
    }

    if before == (BreakClass::JL as u8)
        && (after == (BreakClass::JL as u8)
            || after == (BreakClass::JV as u8)
            || after == (BreakClass::H2 as u8)
            || after == (BreakClass::H3 as u8))
    {
        return PairBreakRule::IndirectOnly;
    }
    if (before == (BreakClass::JV as u8) || before == (BreakClass::H2 as u8))
        && after == (BreakClass::JV as u8)
    {
        return PairBreakRule::IndirectOnly;
    }

    PairBreakRule::DirectAllowed
}

static PAIR_BREAK_MATRIX: [u64; 32] = build_pair_matrix();

#[inline]
pub fn query_pair_break(before: BreakClass, after: BreakClass) -> PairBreakRule {
    let row = PAIR_BREAK_MATRIX[before as usize];
    match (row >> ((after as usize) * 2)) & 0b11 {
        0 => PairBreakRule::Prohibited,
        1 => PairBreakRule::IndirectOnly,
        _ => PairBreakRule::DirectAllowed,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakKind {
    Prohibited,
    Allowed,
    Mandatory,
}

pub fn analyze_line_break_opportunities(text: &str, policy: CjkLineWrapPolicy) -> Vec<BreakKind> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return Vec::new();
    }
    let mut out = vec![BreakKind::Prohibited; n];
    let mut base_class = BreakClass::classify(chars[0], policy);
    if matches!(base_class, BreakClass::CM | BreakClass::ZWJ) {
        base_class = BreakClass::AL;
    }
    let mut saw_space = base_class == BreakClass::SP;

    for i in 0..(n - 1) {
        let cur_raw = BreakClass::classify(chars[i], policy);
        let next_raw = BreakClass::classify(chars[i + 1], policy);

        if cur_raw == BreakClass::BK || cur_raw == BreakClass::LF {
            out[i] = BreakKind::Mandatory;
            base_class = if matches!(next_raw, BreakClass::CM | BreakClass::ZWJ) {
                BreakClass::AL
            } else {
                next_raw
            };
            saw_space = next_raw == BreakClass::SP;
            continue;
        }
        if cur_raw == BreakClass::CR {
            if next_raw == BreakClass::LF {
                out[i] = BreakKind::Prohibited;
            } else {
                out[i] = BreakKind::Mandatory;
            }
            base_class = next_raw;
            saw_space = false;
            continue;
        }
        if matches!(
            next_raw,
            BreakClass::BK | BreakClass::CR | BreakClass::LF | BreakClass::SP | BreakClass::ZW
        ) {
            out[i] = BreakKind::Prohibited;
            if next_raw == BreakClass::SP {
                saw_space = true;
            } else if next_raw == BreakClass::ZW {
                base_class = BreakClass::ZW;
                saw_space = false;
            }
            continue;
        }
        if matches!(next_raw, BreakClass::CM | BreakClass::ZWJ) {
            out[i] = BreakKind::Prohibited;
            if next_raw == BreakClass::ZWJ {
                base_class = BreakClass::ZWJ;
            }
            continue;
        }
        if base_class == BreakClass::ZW {
            out[i] = BreakKind::Allowed;
            base_class = next_raw;
            saw_space = false;
            continue;
        }
        if base_class == BreakClass::SP {
            out[i] = BreakKind::Prohibited;
            base_class = next_raw;
            saw_space = false;
            continue;
        }

        let rule = query_pair_break(base_class, next_raw);
        out[i] = match rule {
            PairBreakRule::Prohibited => BreakKind::Prohibited,
            PairBreakRule::IndirectOnly => {
                if saw_space {
                    BreakKind::Allowed
                } else {
                    BreakKind::Prohibited
                }
            }
            PairBreakRule::DirectAllowed => BreakKind::Allowed,
        };

        base_class = next_raw;
        saw_space = false;
    }

    out[n - 1] = match BreakClass::classify(chars[n - 1], policy) {
        BreakClass::BK | BreakClass::CR | BreakClass::LF => BreakKind::Mandatory,
        _ => BreakKind::Allowed,
    };
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptimalBreakSegment {
    pub start_idx: usize,
    pub end_idx: usize,
    pub width_q26: i32,
}

pub fn solve_knuth_plass_breaks(
    char_advances_q26: &[i32],
    is_trailing_space: &[bool],
    opportunities: &[BreakKind],
    target_width_q26: i32,
) -> Vec<OptimalBreakSegment> {
    let n = char_advances_q26.len();
    if n == 0 {
        return Vec::new();
    }
    let mut prefix_w = Vec::with_capacity(n + 1);
    prefix_w.push(0i64);
    for &w in char_advances_q26 {
        let last = prefix_w.last().copied().unwrap_or(0);
        prefix_w.push(last + (w as i64));
    }

    let mut cand_ends: Vec<(usize, bool)> = Vec::new();
    for i in 0..n {
        match opportunities.get(i).copied().unwrap_or(BreakKind::Allowed) {
            BreakKind::Allowed => cand_ends.push((i + 1, false)),
            BreakKind::Mandatory => cand_ends.push((i + 1, true)),
            BreakKind::Prohibited => {}
        }
    }
    if cand_ends.last().map(|c| c.0) != Some(n) {
        cand_ends.push((n, false));
    }

    let m = cand_ends.len();
    let mut nodes = Vec::with_capacity(m + 1);
    nodes.push((0usize, false));
    nodes.extend_from_slice(&cand_ends);

    let total_nodes = nodes.len();
    let mut best_cost = vec![i64::MAX / 4; total_nodes];
    let mut parent = vec![0usize; total_nodes];
    best_cost[0] = 0;
    let target = (target_width_q26.max(64)) as i64;

    let trimmed_width = |s: usize, mut e: usize| -> i64 {
        while e > s && is_trailing_space.get(e - 1).copied().unwrap_or(false) {
            e -= 1;
        }
        prefix_w[e] - prefix_w[s]
    };

    for j in 1..total_nodes {
        let (end_idx, is_mand) = nodes[j];
        let is_final = j + 1 == total_nodes || is_mand;
        for i in (0..j).rev() {
            if i > 0 && nodes[i].1 && i + 1 < j {
                break;
            }
            let start_idx = nodes[i].0;
            let mut s_clean = start_idx;
            while s_clean < end_idx && is_trailing_space.get(s_clean).copied().unwrap_or(false) {
                s_clean += 1;
            }
            let w = trimmed_width(s_clean, end_idx);
            if w > target && s_clean < end_idx {
                if i + 1 == j {
                    let over = (w - target).min(1_000_000);
                    let penalty = 100_000_000 + over * over;
                    let cand = best_cost[i].saturating_add(penalty);
                    if cand < best_cost[j] {
                        best_cost[j] = cand;
                        parent[j] = i;
                    }
                }
                break;
            }
            let slack = (target - w).max(0);
            let line_cost = if is_final {
                (slack / 16) + 256
            } else {
                let norm = (slack * 128) / target.max(1);
                norm * norm * norm + 512
            };
            let cand = best_cost[i].saturating_add(line_cost);
            if cand < best_cost[j] {
                best_cost[j] = cand;
                parent[j] = i;
            }
            if nodes[i].1 {
                break;
            }
        }
    }

    let mut chain = Vec::new();
    let mut cur = total_nodes - 1;
    while cur > 0 {
        let prev = parent[cur];
        let mut s = nodes[prev].0;
        let e = nodes[cur].0;
        while s < e && is_trailing_space.get(s).copied().unwrap_or(false) {
            s += 1;
        }
        let w = trimmed_width(s, e) as i32;
        chain.push(OptimalBreakSegment {
            start_idx: s,
            end_idx: e,
            width_q26: w,
        });
        cur = prev;
    }
    chain.reverse();
    chain
}

/// Line-break segment produced with `U+00AD` soft-hyphen awareness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftHyphenBreakSegment {
    /// Inclusive start character index in the input character slice.
    pub start_idx: usize,
    /// Exclusive end character index in the input character slice.
    pub end_idx: usize,
    /// Measured line width in Q26.6 points, including the visible hyphen when `emits_hyphen` is true.
    pub width_q26: i32,
    /// Whether this segment ends on a `U+00AD` soft hyphen and must emit a visible `'-'`.
    pub emits_hyphen: bool,
}

/// Solves Knuth-Plass line breaks while treating interior `U+00AD` soft hyphens as zero-width
/// and accounting for `hyphen_width_q26` whenever a line actually breaks at a `U+00AD` opportunity.
pub fn solve_knuth_plass_breaks_with_soft_hyphens(
    chars: &[char],
    char_advances_q26: &[i32],
    is_trailing_space: &[bool],
    opportunities: &[BreakKind],
    target_width_q26: i32,
    hyphen_width_q26: i32,
) -> Vec<SoftHyphenBreakSegment> {
    let n = chars.len().min(char_advances_q26.len());
    if n == 0 {
        return Vec::new();
    }
    let hyphen_w = hyphen_width_q26.max(0) as i64;
    let mut prefix_w = Vec::with_capacity(n + 1);
    prefix_w.push(0i64);
    for i in 0..n {
        let last = prefix_w.last().copied().unwrap_or(0);
        let eff_adv = if chars[i] == '\u{00AD}' {
            0i64
        } else {
            char_advances_q26[i] as i64
        };
        prefix_w.push(last + eff_adv);
    }

    let mut cand_ends: Vec<(usize, bool)> = Vec::new();
    for i in 0..n {
        match opportunities.get(i).copied().unwrap_or(BreakKind::Allowed) {
            BreakKind::Allowed => cand_ends.push((i + 1, false)),
            BreakKind::Mandatory => cand_ends.push((i + 1, true)),
            BreakKind::Prohibited => {}
        }
    }
    if cand_ends.last().map(|c| c.0) != Some(n) {
        cand_ends.push((n, false));
    }

    let m = cand_ends.len();
    let mut nodes = Vec::with_capacity(m + 1);
    nodes.push((0usize, false));
    nodes.extend_from_slice(&cand_ends);

    let total_nodes = nodes.len();
    let mut best_cost = vec![i64::MAX / 4; total_nodes];
    let mut parent = vec![0usize; total_nodes];
    best_cost[0] = 0;
    let target = (target_width_q26.max(64)) as i64;

    let is_soft_hyphen_break =
        |s: usize, e: usize| -> bool { e > s && e < n && chars[e - 1] == '\u{00AD}' };

    let trimmed_width = |s: usize, mut e: usize| -> (i64, bool) {
        let emits_hyphen = is_soft_hyphen_break(s, e);
        if emits_hyphen {
            return (prefix_w[e] - prefix_w[s] + hyphen_w, true);
        }
        while e > s && is_trailing_space.get(e - 1).copied().unwrap_or(false) {
            e -= 1;
        }
        (prefix_w[e] - prefix_w[s], false)
    };

    for j in 1..total_nodes {
        let (end_idx, is_mand) = nodes[j];
        let is_final = j + 1 == total_nodes || is_mand;
        for i in (0..j).rev() {
            if i > 0 && nodes[i].1 && i + 1 < j {
                break;
            }
            let start_idx = nodes[i].0;
            let mut s_clean = start_idx;
            while s_clean < end_idx && is_trailing_space.get(s_clean).copied().unwrap_or(false) {
                s_clean += 1;
            }
            let (w, emits_hyphen) = trimmed_width(s_clean, end_idx);
            if w > target && s_clean < end_idx {
                if i + 1 == j {
                    let over = (w - target).min(1_000_000);
                    let penalty = 100_000_000 + over * over;
                    let cand = best_cost[i].saturating_add(penalty);
                    if cand < best_cost[j] {
                        best_cost[j] = cand;
                        parent[j] = i;
                    }
                }
                break;
            }
            let slack = (target - w).max(0);
            let hyphen_demerit = if emits_hyphen { 1024 } else { 0 };
            let line_cost = if is_final {
                (slack / 16) + 256 + hyphen_demerit
            } else {
                let norm = (slack * 128) / target.max(1);
                norm * norm * norm + 512 + hyphen_demerit
            };
            let cand = best_cost[i].saturating_add(line_cost);
            if cand < best_cost[j] {
                best_cost[j] = cand;
                parent[j] = i;
            }
            if nodes[i].1 {
                break;
            }
        }
    }

    let mut chain = Vec::new();
    let mut cur = total_nodes - 1;
    while cur > 0 {
        let prev = parent[cur];
        let mut s = nodes[prev].0;
        let e = nodes[cur].0;
        while s < e && is_trailing_space.get(s).copied().unwrap_or(false) {
            s += 1;
        }
        let (w, emits_hyphen) = trimmed_width(s, e);
        chain.push(SoftHyphenBreakSegment {
            start_idx: s,
            end_idx: e,
            width_q26: w as i32,
            emits_hyphen,
        });
        cur = prev;
    }
    chain.reverse();
    chain
}

/// Materializes the visible text for a `SoftHyphenBreakSegment`, stripping unbroken interior
/// `U+00AD` soft hyphens and appending a visible ASCII hyphen (`'-'`) when `seg.emits_hyphen` is true.
pub fn materialize_line_with_soft_hyphens(chars: &[char], seg: SoftHyphenBreakSegment) -> String {
    let start = seg.start_idx.min(chars.len());
    let end = seg.end_idx.min(chars.len());
    let mut out = String::with_capacity(end.saturating_sub(start) + usize::from(seg.emits_hyphen));
    for &ch in &chars[start..end] {
        if ch != '\u{00AD}' {
            out.push(ch);
        }
    }
    if seg.emits_hyphen {
        out.push('-');
    }
    out
}
