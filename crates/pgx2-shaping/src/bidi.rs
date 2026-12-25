#![forbid(unsafe_code)]

/// Enumerates `ParagraphDirection` variants for `bidi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParagraphDirection {
    Auto,
    LeftToRight,
    RightToLeft,
}

/// Enumerates `BidiClass` variants for `bidi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BidiClass {
    L,
    R,
    AL,
    EN,
    ES,
    ET,
    AN,
    CS,
    NSM,
    BN,
    B,
    S,
    WS,
    ON,
    LRE,
    LRO,
    RLE,
    RLO,
    PDF,
    LRI,
    RLI,
    FSI,
    PDI,
}

impl BidiClass {
    /// Executes `classify` on `BidiClass`.
    pub const fn classify(ch: char) -> Self {
        let u = ch as u32;
        match u {
            0x200E => Self::L,
            0x200F => Self::R,
            0x061C => Self::AL,
            0x202A => Self::LRE,
            0x202B => Self::RLE,
            0x202C => Self::PDF,
            0x202D => Self::LRO,
            0x202E => Self::RLO,
            0x2066 => Self::LRI,
            0x2067 => Self::RLI,
            0x2068 => Self::FSI,
            0x2069 => Self::PDI,

            0x000A | 0x000D | 0x001C..=0x001E | 0x0085 | 0x2029 => Self::B,
            0x0009 | 0x000B | 0x001F => Self::S,
            0x000C | 0x0020 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x205F | 0x3000 => Self::WS,

            0x0000..=0x0008
            | 0x000E..=0x001B
            | 0x007F..=0x0084
            | 0x0086..=0x009F
            | 0x00AD
            | 0x200B..=0x200D
            | 0x2060..=0x2064
            | 0xFEFF => Self::BN,

            0x0030..=0x0039 | 0x00B2..=0x00B3 | 0x00B9 | 0x06F0..=0x06F9 | 0xFF10..=0xFF19 => {
                Self::EN
            }
            0x0660..=0x0669 | 0x066B..=0x066C => Self::AN,
            0x002B | 0x002D | 0x2212 => Self::ES,
            0x0023..=0x0025
            | 0x00A2..=0x00A5
            | 0x00B0..=0x00B1
            | 0x2030..=0x2034
            | 0x20A0..=0x20CF
            | 0xFE69..=0xFE6A
            | 0xFF03..=0xFF05
            | 0xFFE0..=0xFFE6 => Self::ET,
            0x002C | 0x002E..=0x002F | 0x003A | 0x00A0 | 0x2044 => Self::CS,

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
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF => Self::NSM,

            0x0590
            | 0x05BE
            | 0x05C0
            | 0x05C3
            | 0x05C6
            | 0x05D0..=0x05F4
            | 0x07C0..=0x07FA
            | 0x0800..=0x083E
            | 0xFB1D..=0xFB4F
            | 0x10800..=0x109FF => Self::R,

            0x0608
            | 0x060B
            | 0x060D
            | 0x061B
            | 0x061E..=0x064A
            | 0x066D..=0x066F
            | 0x0671..=0x06D5
            | 0x06E5..=0x06E6
            | 0x06EE..=0x06EF
            | 0x06FA..=0x0710
            | 0x0712..=0x072F
            | 0x074D..=0x07A5
            | 0x08A0..=0x08FE
            | 0xFB50..=0xFD3D
            | 0xFD50..=0xFDFC
            | 0xFE70..=0xFEFC => Self::AL,

            0x0021..=0x0022
            | 0x0026..=0x002A
            | 0x003B..=0x0040
            | 0x005B..=0x0060
            | 0x007B..=0x007E
            | 0x00A1
            | 0x00A6..=0x00AC
            | 0x00AE..=0x00AF
            | 0x00B4
            | 0x00B6..=0x00B8
            | 0x00BB..=0x00BF
            | 0x00D7
            | 0x00F7
            | 0x2010..=0x2027
            | 0x2035..=0x2043
            | 0x2045..=0x205E
            | 0x2190..=0x2BFF
            | 0x3001..=0x3020
            | 0x3030
            | 0xFD3E..=0xFD3F
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE68
            | 0xFF01..=0xFF02
            | 0xFF06..=0xFF0F
            | 0xFF1A..=0xFF20
            | 0xFF3B..=0xFF40
            | 0xFF5B..=0xFF65
            | 0x1F300..=0x1FAFF => Self::ON,

            _ => Self::L,
        }
    }

    /// Returns whether `BidiClass` satisfies `is_isolate_initiator`.
    #[inline]
    pub const fn is_isolate_initiator(self) -> bool {
        matches!(self, Self::LRI | Self::RLI | Self::FSI)
    }

    /// Returns whether `BidiClass` satisfies `is_removed_by_x9`.
    #[inline]
    pub const fn is_removed_by_x9(self) -> bool {
        matches!(
            self,
            Self::RLE | Self::LRE | Self::RLO | Self::LRO | Self::PDF | Self::BN
        )
    }

    /// Returns whether `BidiClass` satisfies `is_neutral_or_isolate`.
    #[inline]
    pub const fn is_neutral_or_isolate(self) -> bool {
        matches!(
            self,
            Self::B | Self::S | Self::WS | Self::ON | Self::FSI | Self::LRI | Self::RLI | Self::PDI
        )
    }
}

#[inline]
const fn type_for_level(level: u8) -> BidiClass {
    if (level & 1) == 0 {
        BidiClass::L
    } else {
        BidiClass::R
    }
}

#[derive(Clone, Copy)]
enum OverrideState {
    Neutral,
    Ltr,
    Rtl,
}

#[derive(Clone, Copy)]
struct StatusStackEntry {
    level: u8,
    override_state: OverrideState,
    isolate: bool,
}

const MAX_BIDI_DEPTH: u8 = 125;

/// Represents `BidiParagraph` (bidi paragraph) in `bidi`.
#[derive(Debug, Clone)]
pub struct BidiParagraph {
    pub base_level: u8,
    pub original_classes: Vec<BidiClass>,
    pub resolved_classes: Vec<BidiClass>,
    pub levels: Vec<u8>,
}

/// Represents `VisualBidiRun` (visual bidi run) in `bidi`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualBidiRun {
    pub logical_start: usize,
    pub logical_end: usize,
    pub level: u8,
}

impl VisualBidiRun {
    /// Returns whether `VisualBidiRun` satisfies `is_rtl`.
    #[inline]
    pub const fn is_rtl(&self) -> bool {
        (self.level & 1) == 1
    }
}

impl BidiParagraph {
    /// Executes `analyze` on `BidiParagraph`.
    pub fn analyze(chars: &[char], dir: ParagraphDirection) -> Self {
        let orig: Vec<BidiClass> = chars.iter().map(|&c| BidiClass::classify(c)).collect();
        let base_level = match dir {
            ParagraphDirection::LeftToRight => 0,
            ParagraphDirection::RightToLeft => 1,
            ParagraphDirection::Auto => detect_auto_paragraph_level(&orig, 0),
        };

        if chars.is_empty() {
            return Self {
                base_level,
                original_classes: orig,
                resolved_classes: Vec::new(),
                levels: Vec::new(),
            };
        }

        if base_level == 0
            && orig.iter().all(|&c| {
                matches!(
                    c,
                    BidiClass::L
                        | BidiClass::EN
                        | BidiClass::ES
                        | BidiClass::ET
                        | BidiClass::CS
                        | BidiClass::NSM
                        | BidiClass::WS
                        | BidiClass::ON
                        | BidiClass::S
                        | BidiClass::B
                )
            })
        {
            let n = chars.len();
            return Self {
                base_level: 0,
                resolved_classes: orig.clone(),
                original_classes: orig,
                levels: vec![0u8; n],
            };
        }

        let n = chars.len();
        let mut classes = orig.clone();
        let mut levels = vec![base_level; n];

        let mut stack: Vec<StatusStackEntry> = Vec::with_capacity(32);
        stack.push(StatusStackEntry {
            level: base_level,
            override_state: OverrideState::Neutral,
            isolate: false,
        });
        let mut overflow_isolate_count = 0u32;
        let mut overflow_embedding_count = 0u32;
        let mut valid_isolate_count = 0u32;

        for i in 0..n {
            let Some(&cur_top) = stack.last() else {
                break;
            };
            let c = orig[i];
            match c {
                BidiClass::RLE | BidiClass::LRE | BidiClass::RLO | BidiClass::LRO => {
                    let want_rtl = matches!(c, BidiClass::RLE | BidiClass::RLO);
                    let next_lvl = if want_rtl {
                        (cur_top.level + 1) | 1
                    } else {
                        (cur_top.level + 2) & !1
                    };
                    if next_lvl <= MAX_BIDI_DEPTH
                        && overflow_isolate_count == 0
                        && overflow_embedding_count == 0
                    {
                        let ov = match c {
                            BidiClass::LRO => OverrideState::Ltr,
                            BidiClass::RLO => OverrideState::Rtl,
                            _ => OverrideState::Neutral,
                        };
                        stack.push(StatusStackEntry {
                            level: next_lvl,
                            override_state: ov,
                            isolate: false,
                        });
                    } else if overflow_isolate_count == 0 {
                        overflow_embedding_count += 1;
                    }
                    levels[i] = cur_top.level;
                }
                BidiClass::RLI | BidiClass::LRI | BidiClass::FSI => {
                    levels[i] = cur_top.level;
                    match cur_top.override_state {
                        OverrideState::Ltr => classes[i] = BidiClass::L,
                        OverrideState::Rtl => classes[i] = BidiClass::R,
                        OverrideState::Neutral => {}
                    }
                    let want_rtl = match c {
                        BidiClass::RLI => true,
                        BidiClass::LRI => false,
                        BidiClass::FSI => detect_auto_paragraph_level(&orig[i + 1..], 1) == 1,
                        _ => false,
                    };
                    let next_lvl = if want_rtl {
                        (cur_top.level + 1) | 1
                    } else {
                        (cur_top.level + 2) & !1
                    };
                    if next_lvl <= MAX_BIDI_DEPTH
                        && overflow_isolate_count == 0
                        && overflow_embedding_count == 0
                    {
                        valid_isolate_count += 1;
                        stack.push(StatusStackEntry {
                            level: next_lvl,
                            override_state: OverrideState::Neutral,
                            isolate: true,
                        });
                    } else {
                        overflow_isolate_count += 1;
                    }
                }
                BidiClass::PDI => {
                    if overflow_isolate_count > 0 {
                        overflow_isolate_count -= 1;
                    } else if valid_isolate_count > 0 {
                        overflow_embedding_count = 0;
                        while stack.len() > 1 && stack.last().map(|s| !s.isolate).unwrap_or(false) {
                            stack.pop();
                        }
                        if stack.len() > 1 {
                            stack.pop();
                        }
                        valid_isolate_count -= 1;
                    }
                    let Some(&active) = stack.last() else {
                        break;
                    };
                    levels[i] = active.level;
                    match active.override_state {
                        OverrideState::Ltr => classes[i] = BidiClass::L,
                        OverrideState::Rtl => classes[i] = BidiClass::R,
                        OverrideState::Neutral => {}
                    }
                }
                BidiClass::PDF => {
                    if overflow_isolate_count == 0 {
                        if overflow_embedding_count > 0 {
                            overflow_embedding_count -= 1;
                        } else if stack.len() > 1
                            && stack.last().map(|s| !s.isolate).unwrap_or(false)
                        {
                            stack.pop();
                        }
                    }
                    levels[i] = stack.last().map(|s| s.level).unwrap_or(base_level);
                }
                BidiClass::B => {
                    levels[i] = base_level;
                }
                _ => {
                    levels[i] = cur_top.level;
                    match cur_top.override_state {
                        OverrideState::Ltr => classes[i] = BidiClass::L,
                        OverrideState::Rtl => classes[i] = BidiClass::R,
                        OverrideState::Neutral => {}
                    }
                }
            }
        }

        let sequences = build_isolate_run_sequences(&orig, &classes, &levels, base_level);
        for seq in &sequences {
            resolve_sequence_weak_neutral_implicit(
                chars,
                &seq.indices,
                seq.sos,
                seq.eos,
                seq.level,
                &mut classes,
                &mut levels,
            );
        }

        Self {
            base_level,
            original_classes: orig,
            resolved_classes: classes,
            levels,
        }
    }

    /// Executes `line_levels` on `BidiParagraph`.
    pub fn line_levels(&self, line_start: usize, line_end: usize) -> Vec<u8> {
        let end = line_end.min(self.levels.len());
        let start = line_start.min(end);
        let mut line_lvls = self.levels[start..end].to_vec();
        let orig_slice = &self.original_classes[start..end];

        for i in 0..line_lvls.len() {
            if matches!(orig_slice[i], BidiClass::S | BidiClass::B) {
                line_lvls[i] = self.base_level;
                let mut k = i;
                while k > 0 {
                    k -= 1;
                    if matches!(
                        orig_slice[k],
                        BidiClass::WS
                            | BidiClass::FSI
                            | BidiClass::LRI
                            | BidiClass::RLI
                            | BidiClass::PDI
                    ) || orig_slice[k].is_removed_by_x9()
                    {
                        line_lvls[k] = self.base_level;
                    } else {
                        break;
                    }
                }
            }
        }

        let mut t = line_lvls.len();
        while t > 0 {
            t -= 1;
            if matches!(
                orig_slice[t],
                BidiClass::WS | BidiClass::FSI | BidiClass::LRI | BidiClass::RLI | BidiClass::PDI
            ) || orig_slice[t].is_removed_by_x9()
            {
                line_lvls[t] = self.base_level;
            } else {
                break;
            }
        }
        line_lvls
    }

    /// Executes `visual_runs` on `BidiParagraph`.
    pub fn visual_runs(&self, line_start: usize, line_end: usize) -> Vec<VisualBidiRun> {
        let line_lvls = self.line_levels(line_start, line_end);
        if line_lvls.is_empty() {
            return Vec::new();
        }
        let mut logical_runs: Vec<VisualBidiRun> = Vec::new();
        let mut run_start = 0usize;
        let mut cur_lvl = line_lvls[0];
        for (i, &lvl) in line_lvls.iter().enumerate().skip(1) {
            if lvl != cur_lvl {
                logical_runs.push(VisualBidiRun {
                    logical_start: line_start + run_start,
                    logical_end: line_start + i,
                    level: cur_lvl,
                });
                run_start = i;
                cur_lvl = lvl;
            }
        }
        logical_runs.push(VisualBidiRun {
            logical_start: line_start + run_start,
            logical_end: line_start + line_lvls.len(),
            level: cur_lvl,
        });

        let max_level = logical_runs.iter().map(|r| r.level).max().unwrap_or(0);
        let min_odd = logical_runs
            .iter()
            .filter(|r| (r.level & 1) == 1)
            .map(|r| r.level)
            .min();

        if let Some(lowest_odd) = min_odd {
            let mut target = max_level;
            while target >= lowest_odd {
                let mut i = 0usize;
                while i < logical_runs.len() {
                    if logical_runs[i].level >= target {
                        let rev_start = i;
                        while i < logical_runs.len() && logical_runs[i].level >= target {
                            i += 1;
                        }
                        logical_runs[rev_start..i].reverse();
                    } else {
                        i += 1;
                    }
                }
                if target == 0 {
                    break;
                }
                target -= 1;
            }
        }

        logical_runs
    }
}

fn detect_auto_paragraph_level(classes: &[BidiClass], stop_on_unmatched_pdi: u32) -> u8 {
    let mut isolate_depth = 0u32;
    for &c in classes {
        if c.is_isolate_initiator() {
            isolate_depth += 1;
        } else if c == BidiClass::PDI {
            if isolate_depth > 0 {
                isolate_depth -= 1;
            } else if stop_on_unmatched_pdi > 0 {
                return 0;
            }
        } else if c == BidiClass::B && stop_on_unmatched_pdi > 0 {
            return 0;
        } else if isolate_depth == 0 {
            match c {
                BidiClass::L => return 0,
                BidiClass::R | BidiClass::AL => return 1,
                _ => {}
            }
        }
    }
    0
}

struct IsolateRunSequence {
    indices: Vec<usize>,
    level: u8,
    sos: BidiClass,
    eos: BidiClass,
}

fn build_isolate_run_sequences(
    orig: &[BidiClass],
    classes: &[BidiClass],
    levels: &[u8],
    base_level: u8,
) -> Vec<IsolateRunSequence> {
    let active_indices: Vec<usize> = (0..orig.len())
        .filter(|&i| !orig[i].is_removed_by_x9())
        .collect();
    if active_indices.is_empty() {
        return Vec::new();
    }

    let mut level_runs: Vec<(u8, Vec<usize>)> = Vec::new();
    for &idx in &active_indices {
        let lvl = levels[idx];
        if let Some((last_lvl, vec)) = level_runs.last_mut() {
            if *last_lvl == lvl {
                vec.push(idx);
                continue;
            }
        }
        level_runs.push((lvl, vec![idx]));
    }

    let mut consumed = vec![false; level_runs.len()];
    let mut out = Vec::with_capacity(level_runs.len());

    for r_idx in 0..level_runs.len() {
        if consumed[r_idx] {
            continue;
        }
        consumed[r_idx] = true;
        let seq_level = level_runs[r_idx].0;
        let mut combined = level_runs[r_idx].1.clone();
        let mut cur_run = r_idx;

        while let Some(&last_char_idx) = level_runs[cur_run].1.last() {
            if !classes[last_char_idx].is_isolate_initiator() {
                break;
            }
            let mut depth = 1u32;
            let mut found_next: Option<usize> = None;
            for cand in (cur_run + 1)..level_runs.len() {
                for &c_idx in &level_runs[cand].1 {
                    if classes[c_idx].is_isolate_initiator() {
                        depth += 1;
                    } else if classes[c_idx] == BidiClass::PDI {
                        depth -= 1;
                        if depth == 0 && level_runs[cand].0 == seq_level && !consumed[cand] {
                            found_next = Some(cand);
                        }
                        break;
                    }
                }
                if found_next.is_some() || depth == 0 {
                    break;
                }
            }
            if let Some(next_r) = found_next {
                consumed[next_r] = true;
                combined.extend_from_slice(&level_runs[next_r].1);
                cur_run = next_r;
            } else {
                break;
            }
        }

        let first_idx = combined[0];
        let prev_lvl = (0..first_idx)
            .rev()
            .find(|&p| !orig[p].is_removed_by_x9())
            .map(|p| levels[p])
            .unwrap_or(base_level);
        let sos = type_for_level(seq_level.max(prev_lvl));

        let Some(&last_idx) = combined.last() else {
            continue;
        };
        let next_lvl = if classes[last_idx].is_isolate_initiator() {
            base_level
        } else {
            ((last_idx + 1)..orig.len())
                .find(|&p| !orig[p].is_removed_by_x9())
                .map(|p| levels[p])
                .unwrap_or(base_level)
        };
        let eos = type_for_level(seq_level.max(next_lvl));

        out.push(IsolateRunSequence {
            indices: combined,
            level: seq_level,
            sos,
            eos,
        });
    }
    out
}

fn resolve_sequence_weak_neutral_implicit(
    chars: &[char],
    seq: &[usize],
    sos: BidiClass,
    eos: BidiClass,
    level: u8,
    classes: &mut [BidiClass],
    levels: &mut [u8],
) {
    let m = seq.len();
    if m == 0 {
        return;
    }

    let mut prev_non_nsm = sos;
    for &idx in seq {
        if classes[idx] == BidiClass::NSM {
            classes[idx] = if prev_non_nsm.is_isolate_initiator() || prev_non_nsm == BidiClass::PDI
            {
                BidiClass::ON
            } else {
                prev_non_nsm
            };
        } else {
            prev_non_nsm = classes[idx];
        }
    }

    let mut last_strong = sos;
    for &idx in seq {
        match classes[idx] {
            BidiClass::L | BidiClass::R | BidiClass::AL => last_strong = classes[idx],
            BidiClass::EN if last_strong == BidiClass::AL => classes[idx] = BidiClass::AN,
            _ => {}
        }
    }

    for &idx in seq {
        if classes[idx] == BidiClass::AL {
            classes[idx] = BidiClass::R;
        }
    }

    for k in 1..(m.saturating_sub(1)) {
        let cur = classes[seq[k]];
        let left = classes[seq[k - 1]];
        let right = classes[seq[k + 1]];
        if cur == BidiClass::ES && left == BidiClass::EN && right == BidiClass::EN {
            classes[seq[k]] = BidiClass::EN;
        } else if cur == BidiClass::CS {
            if left == BidiClass::EN && right == BidiClass::EN {
                classes[seq[k]] = BidiClass::EN;
            } else if left == BidiClass::AN && right == BidiClass::AN {
                classes[seq[k]] = BidiClass::AN;
            }
        }
    }

    let mut k = 0usize;
    while k < m {
        if classes[seq[k]] == BidiClass::ET {
            let run_start = k;
            while k < m && classes[seq[k]] == BidiClass::ET {
                k += 1;
            }
            let adj_en = (run_start > 0 && classes[seq[run_start - 1]] == BidiClass::EN)
                || (k < m && classes[seq[k]] == BidiClass::EN);
            if adj_en {
                for slot in run_start..k {
                    classes[seq[slot]] = BidiClass::EN;
                }
            }
        } else {
            k += 1;
        }
    }

    for &idx in seq {
        if matches!(classes[idx], BidiClass::ES | BidiClass::ET | BidiClass::CS) {
            classes[idx] = BidiClass::ON;
        }
    }

    last_strong = sos;
    for &idx in seq {
        match classes[idx] {
            BidiClass::L | BidiClass::R => last_strong = classes[idx],
            BidiClass::EN if last_strong == BidiClass::L => classes[idx] = BidiClass::L,
            _ => {}
        }
    }

    resolve_paired_brackets_n0(chars, seq, sos, level, classes);

    let norm_strong = |c: BidiClass| -> Option<BidiClass> {
        match c {
            BidiClass::L => Some(BidiClass::L),
            BidiClass::R | BidiClass::EN | BidiClass::AN => Some(BidiClass::R),
            _ => None,
        }
    };

    let embed_dir = type_for_level(level);
    let mut p = 0usize;
    while p < m {
        if classes[seq[p]].is_neutral_or_isolate() {
            let n_start = p;
            while p < m && classes[seq[p]].is_neutral_or_isolate() {
                p += 1;
            }
            let left_dir = if n_start == 0 {
                norm_strong(sos).unwrap_or(embed_dir)
            } else {
                norm_strong(classes[seq[n_start - 1]]).unwrap_or(embed_dir)
            };
            let right_dir = if p >= m {
                norm_strong(eos).unwrap_or(embed_dir)
            } else {
                norm_strong(classes[seq[p]]).unwrap_or(embed_dir)
            };
            let resolved_dir = if left_dir == right_dir {
                left_dir
            } else {
                embed_dir
            };
            for slot in n_start..p {
                classes[seq[slot]] = resolved_dir;
            }
        } else {
            p += 1;
        }
    }

    let is_odd = (level & 1) == 1;
    for &idx in seq {
        match (is_odd, classes[idx]) {
            (false, BidiClass::R) => levels[idx] = level + 1,
            (false, BidiClass::EN | BidiClass::AN) => levels[idx] = level + 2,
            (true, BidiClass::L | BidiClass::EN | BidiClass::AN) => levels[idx] = level + 1,
            _ => levels[idx] = level,
        }
    }
}

fn resolve_paired_brackets_n0(
    chars: &[char],
    seq: &[usize],
    sos: BidiClass,
    level: u8,
    classes: &mut [BidiClass],
) {
    let embed_dir = type_for_level(level);
    let opp_dir = if embed_dir == BidiClass::L {
        BidiClass::R
    } else {
        BidiClass::L
    };

    let mut stack: Vec<(usize, char)> = Vec::with_capacity(16);
    let mut pairs: Vec<(usize, usize)> = Vec::new();

    for (pos, &idx) in seq.iter().enumerate() {
        if classes[idx] != BidiClass::ON {
            continue;
        }
        let ch = chars[idx];
        if let Some(expected_close) = crate::unicode_props::matching_closing_bracket(ch) {
            if stack.len() >= 63 {
                break;
            }
            stack.push((pos, expected_close));
        } else if crate::unicode_props::is_closing_bracket(ch) {
            let mut match_slot = None;
            for s in (0..stack.len()).rev() {
                if stack[s].1 == ch {
                    match_slot = Some(s);
                    break;
                }
            }
            if let Some(s) = match_slot {
                let open_pos = stack[s].0;
                stack.truncate(s);
                pairs.push((open_pos, pos));
            }
        }
    }

    pairs.sort_by_key(|p| p.0);

    let strong_dir = |c: BidiClass| -> Option<BidiClass> {
        match c {
            BidiClass::L => Some(BidiClass::L),
            BidiClass::R | BidiClass::EN | BidiClass::AN => Some(BidiClass::R),
            _ => None,
        }
    };

    for &(open_pos, close_pos) in &pairs {
        let mut has_embed = false;
        let mut has_opp = false;
        for inner in (open_pos + 1)..close_pos {
            if let Some(d) = strong_dir(classes[seq[inner]]) {
                if d == embed_dir {
                    has_embed = true;
                    break;
                } else if d == opp_dir {
                    has_opp = true;
                }
            }
        }
        let chosen = if has_embed {
            Some(embed_dir)
        } else if has_opp {
            let before = (0..open_pos)
                .rev()
                .find_map(|k| strong_dir(classes[seq[k]]))
                .unwrap_or_else(|| strong_dir(sos).unwrap_or(embed_dir));
            Some(if before == opp_dir {
                opp_dir
            } else {
                embed_dir
            })
        } else {
            None
        };

        if let Some(dir) = chosen {
            classes[seq[open_pos]] = dir;
            classes[seq[close_pos]] = dir;
        }
    }
}

/// Computes or performs `bidi_mirror_char` in `bidi`.
pub const fn bidi_mirror_char(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        ')' => Some('('),
        '[' => Some(']'),
        ']' => Some('['),
        '{' => Some('}'),
        '}' => Some('{'),
        '<' => Some('>'),
        '>' => Some('<'),
        '\u{00AB}' => Some('\u{00BB}'),
        '\u{00BB}' => Some('\u{00AB}'),
        '\u{2039}' => Some('\u{203A}'),
        '\u{203A}' => Some('\u{2039}'),
        '\u{2045}' => Some('\u{2046}'),
        '\u{2046}' => Some('\u{2045}'),
        '\u{2264}' => Some('\u{2265}'),
        '\u{2265}' => Some('\u{2264}'),
        '\u{2329}' => Some('\u{232A}'),
        '\u{232A}' => Some('\u{2329}'),
        '\u{3008}' => Some('\u{3009}'),
        '\u{3009}' => Some('\u{3008}'),
        '\u{300A}' => Some('\u{300B}'),
        '\u{300B}' => Some('\u{300A}'),
        '\u{300C}' => Some('\u{300D}'),
        '\u{300D}' => Some('\u{300C}'),
        '\u{300E}' => Some('\u{300F}'),
        '\u{300F}' => Some('\u{300E}'),
        '\u{3010}' => Some('\u{3011}'),
        '\u{3011}' => Some('\u{3010}'),
        '\u{3014}' => Some('\u{3015}'),
        '\u{3015}' => Some('\u{3014}'),
        '\u{FF08}' => Some('\u{FF09}'),
        '\u{FF09}' => Some('\u{FF08}'),
        '\u{FF3B}' => Some('\u{FF3D}'),
        '\u{FF3D}' => Some('\u{FF3B}'),
        '\u{FF5B}' => Some('\u{FF5D}'),
        '\u{FF5D}' => Some('\u{FF5B}'),
        _ => None,
    }
}
