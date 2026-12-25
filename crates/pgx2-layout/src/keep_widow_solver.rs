#![forbid(unsafe_code)]

use crate::{FpPt, HitRect, InlineSegment, PositionedLine};
use pgx2_model::{
    FootnoteEntry, FootnoteLayoutPolicy, FootnoteNumberingRestart, FootnotePlacementKind,
    ParagraphBreakPolicy, ParagraphStyleSummary, TextAlignment,
};

/// Represents `ParagraphBreakFlags64` (paragraph break flags 64) in `keep_widow_solver`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ParagraphBreakFlags64(pub u64);

impl ParagraphBreakFlags64 {
    /// Constant `BIT_KEEP_WITH_NEXT` (BIT KEEP WITH NEXT).
    pub const BIT_KEEP_WITH_NEXT: u64 = 1 << 0;
    /// Constant `BIT_KEEP_LINES_TOGETHER` (BIT KEEP LINES TOGETHER).
    pub const BIT_KEEP_LINES_TOGETHER: u64 = 1 << 1;
    /// Constant `BIT_PAGE_BREAK_BEFORE` (BIT PAGE BREAK BEFORE).
    pub const BIT_PAGE_BREAK_BEFORE: u64 = 1 << 2;
    /// Constant `BIT_COLUMN_BREAK_BEFORE` (BIT COLUMN BREAK BEFORE).
    pub const BIT_COLUMN_BREAK_BEFORE: u64 = 1 << 3;
    /// Constant `BIT_WIDOW_ORPHAN_CONTROL` (BIT WIDOW ORPHAN CONTROL).
    pub const BIT_WIDOW_ORPHAN_CONTROL: u64 = 1 << 4;
    /// Constant `BIT_IS_HEADING` (BIT IS HEADING).
    pub const BIT_IS_HEADING: u64 = 1 << 5;
    /// Constant `BIT_IS_CALLOUT` (BIT IS CALLOUT).
    pub const BIT_IS_CALLOUT: u64 = 1 << 6;
    /// Constant `BIT_IS_ATOMIC_ATTACHMENT` (BIT IS ATOMIC ATTACHMENT).
    pub const BIT_IS_ATOMIC_ATTACHMENT: u64 = 1 << 7;

    /// Executes `pack` on `ParagraphBreakFlags64`.
    #[allow(clippy::too_many_arguments)]
    pub fn pack(
        keep_with_next: bool,
        keep_lines_together: bool,
        page_break_before: bool,
        column_break_before: bool,
        widow_orphan_control: bool,
        is_heading: bool,
        is_callout: bool,
        is_atomic_attachment: bool,
        widow_min_lines: u8,
        orphan_min_lines: u8,
        heading_level: u8,
        footnote_count: u8,
        line_count: usize,
        total_height_q26: i32,
    ) -> Self {
        let mut w = 0u64;
        if keep_with_next {
            w |= Self::BIT_KEEP_WITH_NEXT;
        }
        if keep_lines_together || is_callout || is_atomic_attachment {
            w |= Self::BIT_KEEP_LINES_TOGETHER;
        }
        if page_break_before {
            w |= Self::BIT_PAGE_BREAK_BEFORE;
        }
        if column_break_before {
            w |= Self::BIT_COLUMN_BREAK_BEFORE;
        }
        if widow_orphan_control {
            w |= Self::BIT_WIDOW_ORPHAN_CONTROL;
        }
        if is_heading {
            w |= Self::BIT_IS_HEADING;
        }
        if is_callout {
            w |= Self::BIT_IS_CALLOUT;
        }
        if is_atomic_attachment {
            w |= Self::BIT_IS_ATOMIC_ATTACHMENT;
        }

        let w_min = (widow_min_lines.clamp(1, 15) as u64) & 0xF;
        let o_min = (orphan_min_lines.clamp(1, 15) as u64) & 0xF;
        let h_lvl = (heading_level.min(15) as u64) & 0xF;
        let fn_cnt = footnote_count as u64;
        let l_cnt = (line_count.min(4095) as u64) & 0xFFF;
        let quarter_pt = ((total_height_q26.max(0) >> 4) as u64).min(0xFF_FFFF);

        w |= w_min << 8;
        w |= o_min << 12;
        w |= h_lvl << 16;
        w |= fn_cnt << 20;
        w |= l_cnt << 28;
        w |= quarter_pt << 40;
        Self(w)
    }

    /// Constructs `ParagraphBreakFlags64` via `from_style_and_policy`.
    pub fn from_style_and_policy(
        style: &ParagraphStyleSummary,
        policy: ParagraphBreakPolicy,
        footnote_count: usize,
        line_count: usize,
        total_height_q26: i32,
    ) -> Self {
        let is_heading = style.heading_level.is_some() || style.bold_heading;
        Self::pack(
            style.keep_with_next,
            policy.keep_lines_together || style.is_callout,
            style.page_break_before,
            false,
            policy.widow_orphan_control,
            is_heading,
            style.is_callout,
            false,
            policy.widow_min_lines,
            policy.orphan_min_lines,
            style.heading_level.unwrap_or(0),
            footnote_count.min(255) as u8,
            line_count,
            total_height_q26,
        )
    }

    /// Executes `keep_with_next` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn keep_with_next(self) -> bool {
        (self.0 & Self::BIT_KEEP_WITH_NEXT) != 0
    }

    /// Executes `keep_lines_together` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn keep_lines_together(self) -> bool {
        (self.0 & Self::BIT_KEEP_LINES_TOGETHER) != 0
    }

    /// Executes `page_break_before` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn page_break_before(self) -> bool {
        (self.0 & Self::BIT_PAGE_BREAK_BEFORE) != 0
    }

    /// Executes `column_break_before` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn column_break_before(self) -> bool {
        (self.0 & Self::BIT_COLUMN_BREAK_BEFORE) != 0
    }

    /// Executes `widow_orphan_control` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn widow_orphan_control(self) -> bool {
        (self.0 & Self::BIT_WIDOW_ORPHAN_CONTROL) != 0
    }

    /// Returns whether `ParagraphBreakFlags64` satisfies `is_heading`.
    #[inline]
    pub const fn is_heading(self) -> bool {
        (self.0 & Self::BIT_IS_HEADING) != 0
    }

    /// Returns whether `ParagraphBreakFlags64` satisfies `is_callout`.
    #[inline]
    pub const fn is_callout(self) -> bool {
        (self.0 & Self::BIT_IS_CALLOUT) != 0
    }

    /// Returns whether `ParagraphBreakFlags64` satisfies `is_atomic_attachment`.
    #[inline]
    pub const fn is_atomic_attachment(self) -> bool {
        (self.0 & Self::BIT_IS_ATOMIC_ATTACHMENT) != 0
    }

    /// Executes `widow_min_lines` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn widow_min_lines(self) -> usize {
        if !self.widow_orphan_control() {
            return 1;
        }
        let v = ((self.0 >> 8) & 0xF) as usize;
        if v == 0 {
            2
        } else {
            v
        }
    }

    /// Executes `orphan_min_lines` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn orphan_min_lines(self) -> usize {
        if !self.widow_orphan_control() {
            return 1;
        }
        let v = ((self.0 >> 12) & 0xF) as usize;
        if v == 0 {
            2
        } else {
            v
        }
    }

    /// Executes `heading_level` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn heading_level(self) -> u8 {
        ((self.0 >> 16) & 0xF) as u8
    }

    /// Executes `footnote_count` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn footnote_count(self) -> usize {
        ((self.0 >> 20) & 0xFF) as usize
    }

    /// Executes `line_count` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn line_count(self) -> usize {
        ((self.0 >> 28) & 0xFFF) as usize
    }

    /// Executes `approx_height_q26` on `ParagraphBreakFlags64`.
    #[inline]
    pub const fn approx_height_q26(self) -> i32 {
        (((self.0 >> 40) & 0xFF_FFFF) as i32) << 4
    }
}

/// Represents `ParagraphMetricDescriptor` (paragraph metric descriptor) in `keep_widow_solver`.
#[derive(Debug, Clone)]
pub struct ParagraphMetricDescriptor {
    pub flags: ParagraphBreakFlags64,
    pub line_count: usize,
    pub line_height_q26: i32,
    pub space_before_q26: i32,
    pub space_after_q26: i32,
    pub extra_box_padding_q26: i32,
}

impl ParagraphMetricDescriptor {
    /// Executes `body_lines_height_q26` on `ParagraphMetricDescriptor`.
    #[inline]
    pub fn body_lines_height_q26(&self) -> i32 {
        (self.line_count.max(1) as i32)
            .saturating_mul(self.line_height_q26)
            .saturating_add(self.extra_box_padding_q26)
    }

    /// Executes `full_outer_height_q26` on `ParagraphMetricDescriptor`.
    #[inline]
    pub fn full_outer_height_q26(&self, include_space_before: bool) -> i32 {
        let mut h = self
            .body_lines_height_q26()
            .saturating_add(self.space_after_q26);
        if include_space_before {
            h = h.saturating_add(self.space_before_q26);
        }
        h
    }

    /// Executes `minimum_entry_height_q26` on `ParagraphMetricDescriptor`.
    #[inline]
    pub fn minimum_entry_height_q26(&self, include_space_before: bool) -> i32 {
        let prefix = if include_space_before {
            self.space_before_q26
        } else {
            0
        };
        if self.flags.keep_lines_together() || self.line_count <= 1 {
            return prefix.saturating_add(self.body_lines_height_q26());
        }
        let orphan = self.flags.orphan_min_lines().min(self.line_count);
        prefix
            .saturating_add((orphan as i32).saturating_mul(self.line_height_q26))
            .saturating_add(self.extra_box_padding_q26)
    }
}

/// Represents `BreakChainBitset` (break chain bitset) in `keep_widow_solver`.
#[derive(Debug, Clone, Default)]
pub struct BreakChainBitset {
    pub count: usize,
    pub keep_next_words: Vec<u64>,
    pub keep_together_words: Vec<u64>,
    pub page_break_words: Vec<u64>,
    pub heading_words: Vec<u64>,
    pub footnote_words: Vec<u64>,
}

impl BreakChainBitset {
    /// Constructs `BreakChainBitset` via `from_descriptors`.
    pub fn from_descriptors(descs: &[ParagraphMetricDescriptor]) -> Self {
        let n = descs.len();
        let words = n.div_ceil(64);
        let mut out = Self {
            count: n,
            keep_next_words: vec![0u64; words],
            keep_together_words: vec![0u64; words],
            page_break_words: vec![0u64; words],
            heading_words: vec![0u64; words],
            footnote_words: vec![0u64; words],
        };
        for (i, d) in descs.iter().enumerate() {
            let w = i >> 6;
            let bit = 1u64 << (i & 63);
            if d.flags.keep_with_next() && i + 1 < n && !descs[i + 1].flags.page_break_before() {
                out.keep_next_words[w] |= bit;
            }
            if d.flags.keep_lines_together() {
                out.keep_together_words[w] |= bit;
            }
            if d.flags.page_break_before() {
                out.page_break_words[w] |= bit;
            }
            if d.flags.is_heading() {
                out.heading_words[w] |= bit;
            }
            if d.flags.footnote_count() > 0 {
                out.footnote_words[w] |= bit;
            }
        }
        out
    }

    /// Executes `keep_with_next_run_len` on `BreakChainBitset`.
    #[inline]
    pub fn keep_with_next_run_len(&self, start_idx: usize) -> usize {
        if start_idx >= self.count {
            return 0;
        }
        let mut run = 0usize;
        let mut cur = start_idx;
        while cur < self.count {
            let w = cur >> 6;
            let b = cur & 63;
            let shifted = self.keep_next_words[w] >> b;
            let ones = shifted.trailing_ones() as usize;
            run += ones;
            cur += ones;
            if b + ones < 64 {
                break;
            }
        }
        run
    }

    /// Executes `mandatory_lookahead_height_q26` on `BreakChainBitset`.
    pub fn mandatory_lookahead_height_q26(
        &self,
        descs: &[ParagraphMetricDescriptor],
        start_idx: usize,
        slot_is_fresh: bool,
        full_slot_capacity_q26: i32,
    ) -> i32 {
        if start_idx >= descs.len() {
            return 0;
        }
        let chain_links = self.keep_with_next_run_len(start_idx);
        if chain_links == 0 {
            return descs[start_idx].minimum_entry_height_q26(!slot_is_fresh);
        }

        let mut total = descs[start_idx].full_outer_height_q26(!slot_is_fresh);
        let end_idx = (start_idx + chain_links).min(descs.len() - 1);
        for (idx, item) in descs
            .iter()
            .enumerate()
            .take(end_idx + 1)
            .skip(start_idx + 1)
        {
            let needed = if idx == end_idx {
                item.minimum_entry_height_q26(true)
            } else {
                item.full_outer_height_q26(true)
            };
            if total.saturating_add(needed) > full_slot_capacity_q26 {
                return full_slot_capacity_q26
                    .min(total.max(descs[start_idx].minimum_entry_height_q26(!slot_is_fresh)));
            }
            total = total.saturating_add(needed);
        }
        total
    }

    /// Executes `count_headings` on `BreakChainBitset`.
    #[inline]
    pub fn count_headings(&self) -> u32 {
        self.heading_words.iter().map(|w| w.count_ones()).sum()
    }

    /// Executes `count_keep_chains` on `BreakChainBitset`.
    #[inline]
    pub fn count_keep_chains(&self) -> u32 {
        let mut transitions = 0u32;
        let mut prev_carry = 0u64;
        for &w in &self.keep_next_words {
            let starts = w & !((w << 1) | prev_carry);
            transitions += starts.count_ones();
            prev_carry = w >> 63;
        }
        transitions
    }
}

/// Enumerates `ParagraphSplitDecision` variants for `keep_widow_solver`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParagraphSplitDecision {
    FitEntireParagraph,
    SplitAfterLines { lines_in_current_slot: usize },
    AdvanceSlotBeforeParagraph,
}

/// Computes or performs `solve_paragraph_line_split` in `keep_widow_solver`.
pub fn solve_paragraph_line_split(
    desc: &ParagraphMetricDescriptor,
    avail_in_slot_q26: i32,
    full_slot_capacity_q26: i32,
    slot_is_fresh: bool,
    chain_lookahead_q26: i32,
) -> ParagraphSplitDecision {
    let n_lines = desc.line_count.max(1);
    let lh = desc.line_height_q26.max(64);
    let top_pad = if slot_is_fresh {
        0
    } else {
        desc.space_before_q26.max(0)
    };
    let full_body_h = top_pad
        .saturating_add((n_lines as i32).saturating_mul(lh))
        .saturating_add(desc.extra_box_padding_q26);

    if !slot_is_fresh
        && chain_lookahead_q26 > avail_in_slot_q26
        && chain_lookahead_q26 <= full_slot_capacity_q26
    {
        return ParagraphSplitDecision::AdvanceSlotBeforeParagraph;
    }

    if full_body_h <= avail_in_slot_q26 {
        return ParagraphSplitDecision::FitEntireParagraph;
    }

    if desc.flags.keep_lines_together() {
        if !slot_is_fresh && full_body_h <= full_slot_capacity_q26 {
            return ParagraphSplitDecision::AdvanceSlotBeforeParagraph;
        }
        if slot_is_fresh && n_lines <= 1 {
            return ParagraphSplitDecision::FitEntireParagraph;
        }
        if !slot_is_fresh {
            return ParagraphSplitDecision::AdvanceSlotBeforeParagraph;
        }
    }

    let usable_for_lines = avail_in_slot_q26
        .saturating_sub(top_pad)
        .saturating_sub(desc.extra_box_padding_q26 / 2);
    let max_fit_lines = (usable_for_lines / lh).max(0) as usize;

    if max_fit_lines == 0 {
        if slot_is_fresh {
            return if n_lines == 1 {
                ParagraphSplitDecision::FitEntireParagraph
            } else {
                ParagraphSplitDecision::SplitAfterLines {
                    lines_in_current_slot: 1,
                }
            };
        }
        return ParagraphSplitDecision::AdvanceSlotBeforeParagraph;
    }

    let orphan_min = desc.flags.orphan_min_lines();
    let widow_min = desc.flags.widow_min_lines();

    if n_lines < orphan_min + widow_min {
        if !slot_is_fresh && (n_lines as i32) * lh <= full_slot_capacity_q26 {
            return ParagraphSplitDecision::AdvanceSlotBeforeParagraph;
        }
        let emergency = max_fit_lines.clamp(1, n_lines.saturating_sub(1).max(1));
        return if emergency >= n_lines {
            ParagraphSplitDecision::FitEntireParagraph
        } else {
            ParagraphSplitDecision::SplitAfterLines {
                lines_in_current_slot: emergency,
            }
        };
    }

    if max_fit_lines < orphan_min {
        if !slot_is_fresh {
            return ParagraphSplitDecision::AdvanceSlotBeforeParagraph;
        }
        return ParagraphSplitDecision::SplitAfterLines {
            lines_in_current_slot: 1,
        };
    }

    let mut chosen = max_fit_lines.min(n_lines - 1);
    let rem_lines = n_lines - chosen;
    if rem_lines < widow_min {
        let adjusted = n_lines.saturating_sub(widow_min);
        if adjusted >= orphan_min {
            chosen = adjusted;
        } else if !slot_is_fresh {
            return ParagraphSplitDecision::AdvanceSlotBeforeParagraph;
        }
    }

    ParagraphSplitDecision::SplitAfterLines {
        lines_in_current_slot: chosen.max(1),
    }
}

/// Represents `BalancedColumnAssignment` (balanced column assignment) in `keep_widow_solver`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalancedColumnAssignment {
    pub target_column_height_q26: i32,
    pub binary_search_steps: u32,
    pub column_used_heights_q26: Vec<i32>,
    pub paragraph_start_columns: Vec<usize>,
}

/// Represents `BalancedColumnSolver` (balanced column solver) in `keep_widow_solver`.
pub struct BalancedColumnSolver;

impl BalancedColumnSolver {
    /// Executes `solve` on `BalancedColumnSolver`.
    pub fn solve(
        descs: &[ParagraphMetricDescriptor],
        chains: &BreakChainBitset,
        column_count: usize,
        max_column_capacity_q26: i32,
    ) -> BalancedColumnAssignment {
        let n_cols = column_count.max(1);
        let cap = max_column_capacity_q26.max(FpPt::SCALE * 24);
        if descs.is_empty() {
            return BalancedColumnAssignment {
                target_column_height_q26: 0,
                binary_search_steps: 0,
                column_used_heights_q26: vec![0; n_cols],
                paragraph_start_columns: Vec::new(),
            };
        }
        if n_cols == 1 {
            let sum_h: i32 = descs
                .iter()
                .enumerate()
                .map(|(i, d)| d.full_outer_height_q26(i > 0))
                .sum();
            return BalancedColumnAssignment {
                target_column_height_q26: sum_h.min(cap),
                binary_search_steps: 0,
                column_used_heights_q26: vec![sum_h.min(cap)],
                paragraph_start_columns: vec![0; descs.len()],
            };
        }

        let min_line_h = descs
            .iter()
            .map(|d| d.line_height_q26.max(64))
            .min()
            .unwrap_or(FpPt::SCALE * 12);
        let total_raw_h: i32 = descs
            .iter()
            .enumerate()
            .map(|(i, d)| d.full_outer_height_q26(i > 0))
            .sum();

        let mut lo = ((total_raw_h + (n_cols as i32) - 1) / (n_cols as i32))
            .max(min_line_h)
            .min(cap);
        let mut hi = cap;
        let mut steps = 0u32;
        let mut best_plan: Option<(Vec<i32>, Vec<usize>)> = None;

        while lo < hi && steps < 16 {
            steps += 1;
            let mid = lo + ((hi - lo) / 2);
            if let Some(plan) = Self::try_pack_within_height(descs, chains, n_cols, mid) {
                best_plan = Some(plan);
                hi = mid;
            } else {
                lo = mid + (min_line_h / 4).max(16);
            }
        }

        let final_target = hi.min(cap);
        let (used, starts) = best_plan
            .or_else(|| Self::try_pack_within_height(descs, chains, n_cols, final_target))
            .unwrap_or_else(|| Self::greedy_pack_clamped(descs, chains, n_cols, cap));

        BalancedColumnAssignment {
            target_column_height_q26: final_target,
            binary_search_steps: steps,
            column_used_heights_q26: used,
            paragraph_start_columns: starts,
        }
    }

    fn try_pack_within_height(
        descs: &[ParagraphMetricDescriptor],
        chains: &BreakChainBitset,
        n_cols: usize,
        limit_q26: i32,
    ) -> Option<(Vec<i32>, Vec<usize>)> {
        let mut used = vec![0i32; n_cols];
        let mut starts = Vec::with_capacity(descs.len());
        let mut col = 0usize;

        for (idx, desc) in descs.iter().enumerate() {
            if desc.flags.column_break_before() && used[col] > 0 {
                col += 1;
                if col >= n_cols {
                    return None;
                }
            }

            let mut placed_start_col = None;
            let mut rem_lines = desc.line_count.max(1);
            let mut first_chunk = true;

            while rem_lines > 0 {
                if col >= n_cols {
                    return None;
                }
                let fresh = used[col] == 0;
                let avail = limit_q26 - used[col];
                let mut sub_desc = desc.clone();
                sub_desc.line_count = rem_lines;
                if !first_chunk {
                    sub_desc.space_before_q26 = 0;
                }

                let lookahead = if first_chunk {
                    chains.mandatory_lookahead_height_q26(descs, idx, fresh, limit_q26)
                } else {
                    sub_desc.minimum_entry_height_q26(!fresh)
                };

                match solve_paragraph_line_split(&sub_desc, avail, limit_q26, fresh, lookahead) {
                    ParagraphSplitDecision::AdvanceSlotBeforeParagraph => {
                        if fresh {
                            return None;
                        }
                        col += 1;
                    }
                    ParagraphSplitDecision::FitEntireParagraph => {
                        if placed_start_col.is_none() {
                            placed_start_col = Some(col);
                        }
                        let add_h = sub_desc.full_outer_height_q26(!fresh);
                        if used[col] + (rem_lines as i32) * sub_desc.line_height_q26 > limit_q26
                            && !fresh
                        {
                            col += 1;
                            continue;
                        }
                        used[col] = (used[col] + add_h).min(limit_q26);
                        rem_lines = 0;
                    }
                    ParagraphSplitDecision::SplitAfterLines {
                        lines_in_current_slot,
                    } => {
                        if placed_start_col.is_none() {
                            placed_start_col = Some(col);
                        }
                        let top_pad = if fresh { 0 } else { sub_desc.space_before_q26 };
                        let chunk_h =
                            top_pad + (lines_in_current_slot as i32) * sub_desc.line_height_q26;
                        used[col] = (used[col] + chunk_h).min(limit_q26);
                        rem_lines = rem_lines.saturating_sub(lines_in_current_slot);
                        first_chunk = false;
                        if rem_lines > 0 {
                            col += 1;
                        }
                    }
                }
            }
            starts.push(placed_start_col.unwrap_or(col.min(n_cols - 1)));
        }

        Some((used, starts))
    }

    fn greedy_pack_clamped(
        descs: &[ParagraphMetricDescriptor],
        _chains: &BreakChainBitset,
        n_cols: usize,
        cap_q26: i32,
    ) -> (Vec<i32>, Vec<usize>) {
        let mut used = vec![0i32; n_cols];
        let mut starts = Vec::with_capacity(descs.len());
        let mut col = 0usize;
        for d in descs {
            let h = d.full_outer_height_q26(used[col] > 0);
            if used[col] > 0 && used[col] + h > cap_q26 && col + 1 < n_cols {
                col += 1;
            }
            starts.push(col);
            used[col] = used[col].saturating_add(h);
        }
        (used, starts)
    }
}

/// Represents `PreShapedFootnoteInput` (pre shaped footnote input) in `keep_widow_solver`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreShapedFootnoteInput {
    pub entry: FootnoteEntry,
    pub section_index: usize,
    pub anchor_page_index: usize,
    pub formatted_mark: String,
    pub wrapped_lines: Vec<(String, i32)>,
    pub line_height_q26: i32,
    pub baseline_offset_q26: i32,
}

/// Represents `FootnotePageSlice` (footnote page slice) in `keep_widow_solver`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnotePageSlice {
    pub page_index: usize,
    pub is_continuation: bool,
    pub separator_y_q26: i32,
    pub separator_width_q26: i32,
    pub total_height_q26: i32,
    pub lines: Vec<PositionedLine>,
    pub hit_rects: Vec<HitRect>,
}

/// Represents `EndnoteSectionBundle` (endnote section bundle) in `keep_widow_solver`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndnoteSectionBundle {
    pub section_index: usize,
    pub heading: String,
    pub lines: Vec<(u32, String, bool)>,
}

/// Represents `FootnoteEndnotePaginator` (footnote endnote paginator) in `keep_widow_solver`.
pub struct FootnoteEndnotePaginator;

impl FootnoteEndnotePaginator {
    /// Executes `assign_formatted_marks` on `FootnoteEndnotePaginator`.
    pub fn assign_formatted_marks(
        entries: &[(FootnoteEntry, usize, usize)],
        policy: &FootnoteLayoutPolicy,
    ) -> Vec<String> {
        let mut out = Vec::with_capacity(entries.len());
        let mut counter = policy.start_number.max(1);
        let mut prev_page: Option<usize> = None;
        let mut prev_sec: Option<usize> = None;

        for (_, sec_idx, page_idx) in entries {
            match policy.numbering_restart {
                FootnoteNumberingRestart::Continuous => {}
                FootnoteNumberingRestart::RestartEachPage => {
                    if prev_page != Some(*page_idx) {
                        counter = policy.start_number.max(1);
                    }
                }
                FootnoteNumberingRestart::RestartEachSection => {
                    if prev_sec != Some(*sec_idx) {
                        counter = policy.start_number.max(1);
                    }
                }
            }
            out.push(policy.mark_format.format_mark(counter));
            counter += 1;
            prev_page = Some(*page_idx);
            prev_sec = Some(*sec_idx);
        }
        out
    }

    /// Executes `paginate_page_bottom_footnotes` on `FootnoteEndnotePaginator`.
    pub fn paginate_page_bottom_footnotes(
        inputs: &[PreShapedFootnoteInput],
        policy: &FootnoteLayoutPolicy,
        total_body_pages: usize,
        left_margin_q26: i32,
        avail_width_q26: i32,
        top_margin_q26: i32,
        bottom_limit_y_q26: i32,
    ) -> Vec<FootnotePageSlice> {
        if inputs.is_empty() || policy.placement != FootnotePlacementKind::PageBottomFootnote {
            return Vec::new();
        }
        let body_span = (bottom_limit_y_q26 - top_margin_q26).max(FpPt::SCALE * 100);
        let max_fn_band_h =
            ((body_span as f32) * policy.max_page_height_ratio.clamp(0.15, 0.85)).round() as i32;
        let sep_pad_q26 = FpPt::from_f32(8.0).0;
        let gap_q26 = FpPt::from_f32(policy.line_gap_pt.max(0.0)).0;
        let font_fp = FpPt::from_f32(policy.font_size_pt.max(7.0));

        let max_page_seen = inputs
            .iter()
            .map(|x| x.anchor_page_index)
            .max()
            .unwrap_or(0)
            .max(total_body_pages.saturating_sub(1));

        let mut pending_queue: Vec<(u32, String, i32, i32, i32, bool)> = Vec::new();
        let mut by_anchor_page: Vec<Vec<&PreShapedFootnoteInput>> =
            vec![Vec::new(); max_page_seen + 1];
        for item in inputs {
            by_anchor_page[item.anchor_page_index].push(item);
        }

        let mut slices = Vec::new();
        let mut p_idx = 0usize;

        while p_idx < by_anchor_page.len() || !pending_queue.is_empty() {
            let had_carry = !pending_queue.is_empty();
            if p_idx < by_anchor_page.len() {
                for item in &by_anchor_page[p_idx] {
                    for (li, (txt, w)) in item.wrapped_lines.iter().enumerate() {
                        let extra_gap = if li + 1 == item.wrapped_lines.len() {
                            gap_q26
                        } else {
                            0
                        };
                        pending_queue.push((
                            item.entry.anchor_utf16,
                            txt.clone(),
                            *w,
                            item.line_height_q26 + extra_gap,
                            item.baseline_offset_q26,
                            false,
                        ));
                    }
                }
            }

            if pending_queue.is_empty() {
                p_idx += 1;
                continue;
            }

            let mut taken: Vec<(u32, String, i32, i32, i32, bool)> = Vec::new();
            let mut used_h = 0i32;

            if policy.allow_cross_page_split {
                while let Some(front) = pending_queue.first() {
                    if !taken.is_empty() && used_h + front.3 > max_fn_band_h {
                        break;
                    }
                    let popped = pending_queue.remove(0);
                    used_h += popped.3;
                    taken.push(popped);
                }
                if !pending_queue.is_empty() && !policy.continuation_notice.is_empty() {
                    pending_queue[0].5 = true;
                }
            } else {
                for item in pending_queue.drain(..) {
                    used_h += item.3;
                    taken.push(item);
                }
            }

            let sep_w = if had_carry {
                FpPt::from_f32(policy.continuation_rule_width_pt)
                    .0
                    .min(avail_width_q26)
            } else {
                FpPt::from_f32(policy.separator_rule_width_pt)
                    .0
                    .min(avail_width_q26)
            };
            let top_y = (bottom_limit_y_q26 - used_h).max(top_margin_q26 + sep_pad_q26);
            let sep_y = top_y - (sep_pad_q26 / 2);

            let mut lines = Vec::with_capacity(taken.len());
            let mut hit_rects = Vec::with_capacity(taken.len());
            let mut cur_y = top_y;

            for (anc_u16, mut txt, w, lh, bo, mark_cont) in taken {
                if mark_cont
                    && !policy.continuation_notice.is_empty()
                    && !txt.contains(&policy.continuation_notice)
                {
                    txt = format!("{} {}", policy.continuation_notice, txt);
                }
                let seg = InlineSegment::plain(
                    txt.clone(),
                    false,
                    mark_cont,
                    false,
                    "#000000".to_string(),
                );
                lines.push(PositionedLine {
                    text: txt,
                    utf16_start: anc_u16,
                    utf16_end: anc_u16 + 1,
                    x: FpPt(left_margin_q26),
                    y: FpPt(cur_y),
                    baseline_y: FpPt(cur_y + bo),
                    width: FpPt(w),
                    target_width: FpPt(avail_width_q26),
                    height: FpPt(lh),
                    font_size: font_fp,
                    alignment: TextAlignment::Left,
                    bold: false,
                    italic: mark_cont,
                    underline: false,
                    color_hex: "#000000".to_string(),
                    font_family: "HelveticaNeue".to_string(),
                    tracked_change_bar_hex: None,
                    list_marker: None,
                    segments: vec![seg],
                    shaped: None,
                });
                hit_rects.push(HitRect {
                    utf16_start: anc_u16,
                    utf16_end: anc_u16 + 1,
                    x: FpPt(left_margin_q26),
                    y: FpPt(cur_y),
                    width: FpPt(w.max(FpPt::SCALE * 8)),
                    height: FpPt(lh),
                });
                cur_y += lh;
            }

            slices.push(FootnotePageSlice {
                page_index: p_idx,
                is_continuation: had_carry,
                separator_y_q26: sep_y,
                separator_width_q26: sep_w,
                total_height_q26: used_h + sep_pad_q26,
                lines,
                hit_rects,
            });

            p_idx += 1;
            if p_idx > total_body_pages + 64 {
                break;
            }
        }

        slices
    }

    /// Executes `collect_endnote_bundles` on `FootnoteEndnotePaginator`.
    pub fn collect_endnote_bundles(
        entries: &[(FootnoteEntry, usize, usize)],
        policy: &FootnoteLayoutPolicy,
        section_count: usize,
    ) -> Vec<EndnoteSectionBundle> {
        if entries.is_empty() || policy.placement == FootnotePlacementKind::PageBottomFootnote {
            return Vec::new();
        }
        let marks = Self::assign_formatted_marks(entries, policy);

        match policy.placement {
            FootnotePlacementKind::SectionEndnote => {
                let mut bundles = Vec::new();
                for s_idx in 0..section_count.max(1) {
                    let mut lines = Vec::new();
                    for (idx, (entry, sec, _)) in entries.iter().enumerate() {
                        if *sec == s_idx {
                            lines.push((
                                entry.anchor_utf16,
                                format!("[{}] {}", marks[idx], entry.text),
                                false,
                            ));
                        }
                    }
                    if !lines.is_empty() {
                        bundles.push(EndnoteSectionBundle {
                            section_index: s_idx,
                            heading: policy.endnote_heading.clone(),
                            lines,
                        });
                    }
                }
                bundles
            }
            FootnotePlacementKind::DocumentEndnote => {
                let mut lines = Vec::with_capacity(entries.len());
                for (idx, (entry, _, _)) in entries.iter().enumerate() {
                    lines.push((
                        entry.anchor_utf16,
                        format!("[{}] {}", marks[idx], entry.text),
                        false,
                    ));
                }
                vec![EndnoteSectionBundle {
                    section_index: section_count.saturating_sub(1),
                    heading: policy.endnote_heading.clone(),
                    lines,
                }]
            }
            FootnotePlacementKind::PageBottomFootnote => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_model::FootnoteMarkFormat;
    use pgx2_wire::ObjectId;

    #[test]
    fn break_chain_bitset_resolves_keep_with_next_chains_in_register_ops() {
        let mk = |keep_next: bool, lines: usize| ParagraphMetricDescriptor {
            flags: ParagraphBreakFlags64::pack(
                keep_next,
                false,
                false,
                false,
                true,
                keep_next,
                false,
                false,
                2,
                2,
                1,
                0,
                lines,
                (lines as i32) * 1024,
            ),
            line_count: lines,
            line_height_q26: 1024,
            space_before_q26: 256,
            space_after_q26: 256,
            extra_box_padding_q26: 0,
        };

        let descs = vec![mk(true, 1), mk(true, 1), mk(false, 5), mk(false, 3)];
        let bitset = BreakChainBitset::from_descriptors(&descs);
        assert_eq!(bitset.keep_with_next_run_len(0), 2);
        assert_eq!(bitset.keep_with_next_run_len(1), 1);
        assert_eq!(bitset.keep_with_next_run_len(2), 0);
        assert_eq!(bitset.count_keep_chains(), 1);

        let lookahead = bitset.mandatory_lookahead_height_q26(&descs, 0, false, 20_000);
        assert!(lookahead >= 1024 * 4);
    }

    #[test]
    fn widow_and_orphan_solver_prevents_single_line_stranding() {
        let desc = ParagraphMetricDescriptor {
            flags: ParagraphBreakFlags64::pack(
                false, false, false, false, true, false, false, false, 2, 2, 0, 0, 5, 5000,
            ),
            line_count: 5,
            line_height_q26: 1000,
            space_before_q26: 0,
            space_after_q26: 200,
            extra_box_padding_q26: 0,
        };

        let d_orphan = solve_paragraph_line_split(&desc, 1400, 10_000, false, 2000);
        assert_eq!(d_orphan, ParagraphSplitDecision::AdvanceSlotBeforeParagraph);

        let d_widow = solve_paragraph_line_split(&desc, 4300, 10_000, false, 2000);
        assert_eq!(
            d_widow,
            ParagraphSplitDecision::SplitAfterLines {
                lines_in_current_slot: 3
            }
        );
    }

    #[test]
    fn balanced_column_solver_equalizes_three_column_heights() {
        let descs: Vec<ParagraphMetricDescriptor> = (0..6)
            .map(|_| ParagraphMetricDescriptor {
                flags: ParagraphBreakFlags64::pack(
                    false, true, false, false, true, false, false, false, 2, 2, 0, 0, 3, 3000,
                ),
                line_count: 3,
                line_height_q26: 1000,
                space_before_q26: 0,
                space_after_q26: 200,
                extra_box_padding_q26: 0,
            })
            .collect();
        let chains = BreakChainBitset::from_descriptors(&descs);
        let solved = BalancedColumnSolver::solve(&descs, &chains, 3, 25_000);
        assert_eq!(solved.column_used_heights_q26.len(), 3);
        let max_h = *solved.column_used_heights_q26.iter().max().unwrap();
        let min_h = *solved.column_used_heights_q26.iter().min().unwrap();
        assert!(max_h - min_h <= 1500);
    }

    #[test]
    fn oversized_footnote_splits_across_pages_with_continuation_rule() {
        let policy = FootnoteLayoutPolicy {
            max_page_height_ratio: 0.25,
            allow_cross_page_split: true,
            mark_format: FootnoteMarkFormat::TypographicSymbols,
            ..FootnoteLayoutPolicy::default()
        };

        let entry = FootnoteEntry {
            attachment_id: ObjectId(51),
            storage_id: ObjectId(52),
            anchor_utf16: 12,
            number: 1,
            text: "긴 법률 각주 본문".to_string(),
            raw_text: "긴 법률 각주 본문".to_string(),
        };
        let wrapped: Vec<(String, i32)> = (0..8)
            .map(|i| (format!("각주 줄 {}", i + 1), 12_000))
            .collect();
        let input = PreShapedFootnoteInput {
            entry,
            section_index: 0,
            anchor_page_index: 0,
            formatted_mark: "*".to_string(),
            wrapped_lines: wrapped,
            line_height_q26: 832,
            baseline_offset_q26: 640,
        };

        let slices = FootnoteEndnotePaginator::paginate_page_bottom_footnotes(
            &[input],
            &policy,
            1,
            3600,
            30_000,
            3600,
            16_000,
        );
        assert!(slices.len() >= 2);
        assert_eq!(slices[0].page_index, 0);
        assert!(!slices[0].is_continuation);
        assert_eq!(slices[1].page_index, 1);
        assert!(slices[1].is_continuation);
        assert!(slices[1].separator_width_q26 > slices[0].separator_width_q26);
    }
}
