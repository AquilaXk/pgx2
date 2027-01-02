#![forbid(unsafe_code)]

use crate::gsub::ShapingSlot;
use crate::otl_common::{
    class_of_inline, coverage_index_inline, GdefTable, GlyphClass, LookupFlags, OtlHeader,
};
use pgx2_contracts::SecurityBudget;
use pgx2_font::{be_i16_at, be_u16_at, be_u32_at, SfntTag};

const MAX_GPOS_NESTING: u8 = 6;
const MAX_GPOS_ACTIVE_LOOKUPS: usize = 512;
const MAX_GPOS_RULES_PER_SET: usize = 1_024;
const MAX_GPOS_SEQUENCE_RECORDS: usize = 128;
const MAX_GPOS_CONTEXT_GLYPHS: usize = 64;
const MAX_GPOS_SLOTS: usize = 16_384;
const MAX_GPOS_EXEC_STEPS: usize = 65_536;

/// Bounded execution state enforcing fail-closed `SecurityBudget` step and nesting limits.
struct GposExecState {
    remaining_steps: usize,
    max_depth: u8,
    mutated: bool,
}

impl GposExecState {
    #[inline]
    fn from_budget(budget: &SecurityBudget) -> Self {
        let remaining_steps = budget.max_formula_eval_steps().min(MAX_GPOS_EXEC_STEPS);
        let max_depth = budget.max_idref_hops().min(MAX_GPOS_NESTING as usize) as u8;
        Self {
            remaining_steps,
            max_depth,
            mutated: false,
        }
    }

    #[inline]
    fn consume_step(&mut self) -> Option<()> {
        if self.remaining_steps == 0 {
            return None;
        }
        self.remaining_steps -= 1;
        Some(())
    }

    #[inline]
    fn record_change(&mut self, before: GlyphPosAdjust, after: GlyphPosAdjust) {
        if before != after {
            self.mutated = true;
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GlyphPosAdjust {
    pub x_placement: i32,
    pub y_placement: i32,
    pub x_advance: i32,
    pub y_advance: i32,
}

impl GlyphPosAdjust {
    #[inline]
    pub fn add_assign(&mut self, rhs: Self) {
        self.x_placement = self.x_placement.saturating_add(rhs.x_placement);
        self.y_placement = self.y_placement.saturating_add(rhs.y_placement);
        self.x_advance = self.x_advance.saturating_add(rhs.x_advance);
        self.y_advance = self.y_advance.saturating_add(rhs.y_advance);
    }
}

#[inline]
fn value_record_byte_len(format: u16) -> usize {
    ((format & 0x00FF).count_ones() as usize) * 2
}

fn read_value_record(raw: &[u8], mut off: usize, format: u16) -> Option<GlyphPosAdjust> {
    if format == 0 {
        return Some(GlyphPosAdjust::default());
    }
    let needed = value_record_byte_len(format);
    if off.checked_add(needed)? > raw.len() {
        return None;
    }
    let mut adj = GlyphPosAdjust::default();
    if (format & 0x0001) != 0 {
        adj.x_placement = be_i16_at(raw, off)? as i32;
        off += 2;
    }
    if (format & 0x0002) != 0 {
        adj.y_placement = be_i16_at(raw, off)? as i32;
        off += 2;
    }
    if (format & 0x0004) != 0 {
        adj.x_advance = be_i16_at(raw, off)? as i32;
        off += 2;
    }
    if (format & 0x0008) != 0 {
        adj.y_advance = be_i16_at(raw, off)? as i32;
    }
    Some(adj)
}

#[inline]
fn read_anchor_xy(raw: &[u8], off: usize) -> Option<(i32, i32)> {
    let fmt = be_u16_at(raw, off)?;
    if !(1..=3).contains(&fmt) {
        return None;
    }
    let x = be_i16_at(raw, off + 2)? as i32;
    let y = be_i16_at(raw, off + 4)? as i32;
    Some((x, y))
}

/// Summary of which OpenType `GPOS` feature groups actually modified glyph positioning.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct GposApplyOutcome {
    pub any_applied: bool,
    pub kern_applied: bool,
    pub halt_applied: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn apply_gpos_table(
    gpos_raw: &[u8],
    gdef: Option<&GdefTable>,
    script_tag: SfntTag,
    lang_tag: Option<SfntTag>,
    active_features: &[SfntTag],
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
) {
    let budget = SecurityBudget::strict_default();
    let _ = apply_gpos_table_detailed(
        gpos_raw,
        gdef,
        script_tag,
        lang_tag,
        active_features,
        slots,
        base_advances,
        adjusts,
        &budget,
    );
}

/// Applies an OpenType `GPOS` table under explicit `SecurityBudget` fail-closed step/depth caps.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn apply_gpos_table_with_budget(
    gpos_raw: &[u8],
    gdef: Option<&GdefTable>,
    script_tag: SfntTag,
    lang_tag: Option<SfntTag>,
    active_features: &[SfntTag],
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    budget: &SecurityBudget,
) {
    let _ = apply_gpos_table_detailed(
        gpos_raw,
        gdef,
        script_tag,
        lang_tag,
        active_features,
        slots,
        base_advances,
        adjusts,
        budget,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_gpos_table_detailed(
    gpos_raw: &[u8],
    gdef: Option<&GdefTable>,
    script_tag: SfntTag,
    lang_tag: Option<SfntTag>,
    active_features: &[SfntTag],
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    budget: &SecurityBudget,
) -> GposApplyOutcome {
    let mut outcome = GposApplyOutcome::default();
    if slots.is_empty()
        || slots.len() > MAX_GPOS_SLOTS
        || active_features.is_empty()
        || adjusts.len() != slots.len()
        || base_advances.len() != slots.len()
    {
        return outcome;
    }
    let Some(header) = OtlHeader::parse(gpos_raw) else {
        return outcome;
    };
    let active_lookups =
        header.collect_active_lookups(gpos_raw, script_tag, lang_tag, active_features);
    let kern_tag = SfntTag::KERN;
    let halt_tag = SfntTag::from_bytes(*b"halt");
    let mut state = GposExecState::from_budget(budget);

    for &(lookup_idx, feat_tag) in active_lookups.iter().take(MAX_GPOS_ACTIVE_LOOKUPS) {
        if state.remaining_steps == 0 {
            break;
        }
        let Some(meta) = header.parse_lookup(gpos_raw, lookup_idx) else {
            continue;
        };
        let mut pos = 0usize;
        while pos < slots.len() {
            if state.remaining_steps == 0 {
                break;
            }
            if meta.flags.should_skip_glyph(gdef, slots[pos].gid) {
                pos += 1;
                continue;
            }
            state.mutated = false;
            if let Some(step) = apply_gpos_lookup_at(
                gpos_raw,
                &header,
                gdef,
                &meta.subtable_offsets,
                meta.lookup_type,
                meta.flags,
                slots,
                base_advances,
                adjusts,
                pos,
                0,
                &mut state,
            ) {
                if state.mutated {
                    outcome.any_applied = true;
                    if feat_tag == kern_tag {
                        outcome.kern_applied = true;
                    } else if feat_tag == halt_tag {
                        outcome.halt_applied = true;
                    }
                }
                pos = pos.saturating_add(step.max(1));
            } else {
                pos += 1;
            }
        }
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
fn apply_gpos_lookup_at(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    subtable_offsets: &[usize],
    lookup_type: u16,
    flags: LookupFlags,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    depth: u8,
    state: &mut GposExecState,
) -> Option<usize> {
    if depth > state.max_depth || pos >= slots.len() {
        return None;
    }
    state.consume_step()?;
    for &sub_off in subtable_offsets {
        let (eff_type, eff_off) = if lookup_type == 9 {
            let fmt = be_u16_at(raw, sub_off)?;
            if fmt != 1 {
                continue;
            }
            let ext_type = be_u16_at(raw, sub_off.checked_add(2)?)?;
            let ext_rel = be_u32_at(raw, sub_off.checked_add(4)?)? as usize;
            let abs = sub_off.checked_add(ext_rel)?;
            if ext_type == 9 || abs >= raw.len() {
                continue;
            }
            (ext_type, abs)
        } else {
            (lookup_type, sub_off)
        };

        let res = match eff_type {
            1 => try_single_pos(raw, eff_off, slots, adjusts, pos, state),
            2 => try_pair_pos(raw, eff_off, flags, gdef, slots, adjusts, pos, state),
            3 => try_cursive_pos(
                raw,
                eff_off,
                flags,
                gdef,
                slots,
                base_advances,
                adjusts,
                pos,
                state,
            ),
            4 => try_mark_to_base_pos(
                raw,
                eff_off,
                gdef,
                slots,
                base_advances,
                adjusts,
                pos,
                state,
            ),
            5 => try_mark_to_ligature_pos(
                raw,
                eff_off,
                gdef,
                slots,
                base_advances,
                adjusts,
                pos,
                state,
            ),
            6 => try_mark_to_mark_pos(
                raw,
                eff_off,
                gdef,
                slots,
                base_advances,
                adjusts,
                pos,
                state,
            ),
            7 => try_context_pos(
                raw,
                header,
                gdef,
                eff_off,
                flags,
                slots,
                base_advances,
                adjusts,
                pos,
                depth,
                state,
            ),
            8 => try_chaining_context_pos(
                raw,
                header,
                gdef,
                eff_off,
                flags,
                slots,
                base_advances,
                adjusts,
                pos,
                depth,
                state,
            ),
            _ => None,
        };
        if res.is_some() {
            return res;
        }
        if state.remaining_steps == 0 {
            return None;
        }
    }
    None
}

fn next_unskipped(
    slots: &[ShapingSlot],
    mut idx: usize,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
) -> Option<usize> {
    idx += 1;
    while idx < slots.len() {
        if !flags.should_skip_glyph(gdef, slots[idx].gid) {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn prev_unskipped(
    slots: &[ShapingSlot],
    mut idx: usize,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
) -> Option<usize> {
    while idx > 0 {
        idx -= 1;
        if !flags.should_skip_glyph(gdef, slots[idx].gid) {
            return Some(idx);
        }
    }
    None
}

fn try_single_pos(
    raw: &[u8],
    off: usize,
    slots: &[ShapingSlot],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    state: &mut GposExecState,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    let cov_rel = be_u16_at(raw, off.checked_add(2)?)? as usize;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
    let vf = be_u16_at(raw, off.checked_add(4)?)?;
    match fmt {
        1 => {
            let v = read_value_record(raw, off.checked_add(6)?, vf)?;
            let before = adjusts[pos];
            adjusts[pos].add_assign(v);
            state.record_change(before, adjusts[pos]);
            Some(1)
        }
        2 => {
            let cnt = be_u16_at(raw, off.checked_add(6)?)?;
            if cov_idx >= cnt {
                return None;
            }
            let stride = value_record_byte_len(vf);
            let rec_off = off
                .checked_add(8)?
                .checked_add((cov_idx as usize).checked_mul(stride)?)?;
            let v = read_value_record(raw, rec_off, vf)?;
            let before = adjusts[pos];
            adjusts[pos].add_assign(v);
            state.record_change(before, adjusts[pos]);
            Some(1)
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn try_pair_pos(
    raw: &[u8],
    off: usize,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    state: &mut GposExecState,
) -> Option<usize> {
    let second_pos = next_unskipped(slots, pos, flags, gdef)?;
    let fmt = be_u16_at(raw, off)?;
    let cov_rel = be_u16_at(raw, off.checked_add(2)?)? as usize;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
    let vf1 = be_u16_at(raw, off.checked_add(4)?)?;
    let vf2 = be_u16_at(raw, off.checked_add(6)?)?;
    let len1 = value_record_byte_len(vf1);
    let len2 = value_record_byte_len(vf2);
    let second_gid = slots[second_pos].gid;

    match fmt {
        1 => {
            let set_cnt = be_u16_at(raw, off.checked_add(8)?)?;
            if cov_idx >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(
                raw,
                off.checked_add(10)?.checked_add((cov_idx as usize) * 2)?,
            )? as usize;
            let set_off = off.checked_add(set_rel)?;
            let pair_cnt = be_u16_at(raw, set_off)? as usize;
            let rec_stride = 2 + len1 + len2;
            let base = set_off.checked_add(2)?;
            if base.checked_add(pair_cnt.checked_mul(rec_stride)?)? > raw.len() {
                return None;
            }

            let mut lo = 0usize;
            let mut hi = pair_cnt;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = base + mid * rec_stride;
                let g2 = be_u16_at(raw, p)?;
                if second_gid < g2 {
                    hi = mid;
                } else if second_gid > g2 {
                    lo = mid + 1;
                } else {
                    let v1 = read_value_record(raw, p + 2, vf1)?;
                    let v2 = read_value_record(raw, p + 2 + len1, vf2)?;
                    let b1 = adjusts[pos];
                    let b2 = adjusts[second_pos];
                    adjusts[pos].add_assign(v1);
                    adjusts[second_pos].add_assign(v2);
                    state.record_change(b1, adjusts[pos]);
                    state.record_change(b2, adjusts[second_pos]);
                    return Some(if vf2 != 0 { second_pos - pos + 1 } else { 1 });
                }
            }
            None
        }
        2 => {
            let cls1_rel = be_u16_at(raw, off.checked_add(8)?)? as usize;
            let cls2_rel = be_u16_at(raw, off.checked_add(10)?)? as usize;
            let c1_cnt = be_u16_at(raw, off.checked_add(12)?)? as usize;
            let c2_cnt = be_u16_at(raw, off.checked_add(14)?)? as usize;
            let c1 = class_of_inline(raw, off.checked_add(cls1_rel)?, slots[pos].gid) as usize;
            let c2 = class_of_inline(raw, off.checked_add(cls2_rel)?, second_gid) as usize;
            if c1 >= c1_cnt || c2 >= c2_cnt {
                return None;
            }
            let pair_stride = len1 + len2;
            let cell = off.checked_add(16)?.checked_add(
                (c1.checked_mul(c2_cnt)?.checked_add(c2)?).checked_mul(pair_stride)?,
            )?;
            let v1 = read_value_record(raw, cell, vf1)?;
            let v2 = read_value_record(raw, cell.checked_add(len1)?, vf2)?;
            let b1 = adjusts[pos];
            let b2 = adjusts[second_pos];
            adjusts[pos].add_assign(v1);
            adjusts[second_pos].add_assign(v2);
            state.record_change(b1, adjusts[pos]);
            state.record_change(b2, adjusts[second_pos]);
            Some(if vf2 != 0 { second_pos - pos + 1 } else { 1 })
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn try_cursive_pos(
    raw: &[u8],
    off: usize,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    state: &mut GposExecState,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    if fmt != 1 {
        return None;
    }
    let next_pos = next_unskipped(slots, pos, flags, gdef)?;
    let cov_off = off.checked_add(be_u16_at(raw, off.checked_add(2)?)? as usize)?;
    let c0 = coverage_index_inline(raw, cov_off, slots[pos].gid)? as usize;
    let c1 = coverage_index_inline(raw, cov_off, slots[next_pos].gid)? as usize;
    let cnt = be_u16_at(raw, off.checked_add(4)?)? as usize;
    if c0 >= cnt || c1 >= cnt {
        return None;
    }
    let exit_rel = be_u16_at(
        raw,
        off.checked_add(6)?.checked_add(c0 * 4)?.checked_add(2)?,
    )? as usize;
    let entry_rel = be_u16_at(raw, off.checked_add(6)?.checked_add(c1 * 4)?)? as usize;
    if exit_rel == 0 || entry_rel == 0 {
        return None;
    }
    let (exit_x, exit_y) = read_anchor_xy(raw, off.checked_add(exit_rel)?)?;
    let (entry_x, entry_y) = read_anchor_xy(raw, off.checked_add(entry_rel)?)?;

    let b0 = adjusts[pos];
    let b1 = adjusts[next_pos];
    if !flags.is_rtl() {
        let cur_adv = base_advances[pos] + adjusts[pos].x_advance;
        adjusts[pos].x_advance += exit_x - cur_adv;
        adjusts[next_pos].x_placement -= entry_x;
        adjusts[next_pos].x_advance -= entry_x;
    } else {
        let next_adv = base_advances[next_pos] + adjusts[next_pos].x_advance;
        adjusts[next_pos].x_advance += entry_x - next_adv;
        adjusts[pos].x_placement -= exit_x;
        adjusts[pos].x_advance -= exit_x;
    }
    adjusts[next_pos].y_placement = adjusts[pos].y_placement + exit_y - entry_y;
    state.record_change(b0, adjusts[pos]);
    state.record_change(b1, adjusts[next_pos]);
    Some(1)
}

fn read_mark_record(
    raw: &[u8],
    mark_array_off: usize,
    mark_cov_idx: u16,
) -> Option<(u16, i32, i32)> {
    let cnt = be_u16_at(raw, mark_array_off)?;
    if mark_cov_idx >= cnt {
        return None;
    }
    let rec = mark_array_off + 2 + (mark_cov_idx as usize) * 4;
    let mark_class = be_u16_at(raw, rec)?;
    let anchor_rel = be_u16_at(raw, rec + 2)? as usize;
    if anchor_rel == 0 {
        return None;
    }
    let (mx, my) = read_anchor_xy(raw, mark_array_off.checked_add(anchor_rel)?)?;
    Some((mark_class, mx, my))
}

fn span_advance_between(
    base_advances: &[i32],
    adjusts: &[GlyphPosAdjust],
    from_idx: usize,
    to_idx: usize,
) -> (i32, i32) {
    let mut dx = 0i32;
    let mut dy = 0i32;
    for k in from_idx..to_idx {
        dx = dx.saturating_add(base_advances[k].saturating_add(adjusts[k].x_advance));
        dy = dy.saturating_add(adjusts[k].y_advance);
    }
    (dx, dy)
}

#[allow(clippy::too_many_arguments)]
fn try_mark_to_base_pos(
    raw: &[u8],
    off: usize,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    state: &mut GposExecState,
) -> Option<usize> {
    if be_u16_at(raw, off)? != 1 || pos == 0 {
        return None;
    }
    let mark_cov = off.checked_add(be_u16_at(raw, off.checked_add(2)?)? as usize)?;
    let mark_idx = coverage_index_inline(raw, mark_cov, slots[pos].gid)?;

    let mut base_pos = pos;
    let found_base = loop {
        if base_pos == 0 {
            break None;
        }
        base_pos -= 1;
        let cls = gdef
            .map(|gd| gd.glyph_class(slots[base_pos].gid))
            .unwrap_or(GlyphClass::Unclassified);
        if cls != GlyphClass::Mark {
            break Some(base_pos);
        }
    }?;
    if slots[found_base].lig_id != 0
        && slots[found_base].lig_id != slots[pos].lig_id
        && gdef.map(|gd| gd.glyph_class(slots[found_base].gid)) == Some(GlyphClass::Ligature)
    {
        return None;
    }

    let base_cov = off.checked_add(be_u16_at(raw, off.checked_add(4)?)? as usize)?;
    let base_idx = coverage_index_inline(raw, base_cov, slots[found_base].gid)? as usize;
    let mark_class_cnt = be_u16_at(raw, off.checked_add(6)?)? as usize;
    let mark_array_off = off.checked_add(be_u16_at(raw, off.checked_add(8)?)? as usize)?;
    let base_array_off = off.checked_add(be_u16_at(raw, off.checked_add(10)?)? as usize)?;

    let (mark_cls, mx, my) = read_mark_record(raw, mark_array_off, mark_idx)?;
    if (mark_cls as usize) >= mark_class_cnt {
        return None;
    }
    let base_cnt = be_u16_at(raw, base_array_off)? as usize;
    if base_idx >= base_cnt {
        return None;
    }
    let anchor_slot = base_array_off.checked_add(2)?.checked_add(
        base_idx
            .checked_mul(mark_class_cnt)?
            .checked_add(mark_cls as usize)?
            .checked_mul(2)?,
    )?;
    let base_anchor_rel = be_u16_at(raw, anchor_slot)? as usize;
    if base_anchor_rel == 0 {
        return None;
    }
    let (bx, by) = read_anchor_xy(raw, base_array_off.checked_add(base_anchor_rel)?)?;
    let (span_dx, span_dy) = span_advance_between(base_advances, adjusts, found_base, pos);

    let before = adjusts[pos];
    adjusts[pos].x_placement = adjusts[found_base].x_placement + bx - mx - span_dx;
    adjusts[pos].y_placement = adjusts[found_base].y_placement + by - my - span_dy;
    state.record_change(before, adjusts[pos]);
    Some(1)
}

#[allow(clippy::too_many_arguments)]
fn try_mark_to_ligature_pos(
    raw: &[u8],
    off: usize,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    state: &mut GposExecState,
) -> Option<usize> {
    if be_u16_at(raw, off)? != 1 || pos == 0 {
        return None;
    }
    let mark_cov = off.checked_add(be_u16_at(raw, off.checked_add(2)?)? as usize)?;
    let mark_idx = coverage_index_inline(raw, mark_cov, slots[pos].gid)?;

    let mut lig_pos = pos;
    let found_lig = loop {
        if lig_pos == 0 {
            break None;
        }
        lig_pos -= 1;
        let cls = gdef
            .map(|gd| gd.glyph_class(slots[lig_pos].gid))
            .unwrap_or(GlyphClass::Unclassified);
        if cls != GlyphClass::Mark {
            break Some(lig_pos);
        }
    }?;

    let lig_cov = off.checked_add(be_u16_at(raw, off.checked_add(4)?)? as usize)?;
    let lig_idx = coverage_index_inline(raw, lig_cov, slots[found_lig].gid)? as usize;
    let mark_class_cnt = be_u16_at(raw, off.checked_add(6)?)? as usize;
    let mark_array_off = off.checked_add(be_u16_at(raw, off.checked_add(8)?)? as usize)?;
    let lig_array_off = off.checked_add(be_u16_at(raw, off.checked_add(10)?)? as usize)?;

    let (mark_cls, mx, my) = read_mark_record(raw, mark_array_off, mark_idx)?;
    if (mark_cls as usize) >= mark_class_cnt {
        return None;
    }
    let lig_cnt = be_u16_at(raw, lig_array_off)? as usize;
    if lig_idx >= lig_cnt {
        return None;
    }
    let attach_rel =
        be_u16_at(raw, lig_array_off.checked_add(2)?.checked_add(lig_idx * 2)?)? as usize;
    let attach_off = lig_array_off.checked_add(attach_rel)?;
    let comp_cnt = be_u16_at(raw, attach_off)? as usize;
    if comp_cnt == 0 {
        return None;
    }
    let comp_idx = (slots[pos].lig_comp as usize).min(comp_cnt - 1);
    let anchor_slot = attach_off.checked_add(2)?.checked_add(
        comp_idx
            .checked_mul(mark_class_cnt)?
            .checked_add(mark_cls as usize)?
            .checked_mul(2)?,
    )?;
    let lig_anchor_rel = be_u16_at(raw, anchor_slot)? as usize;
    if lig_anchor_rel == 0 {
        return None;
    }
    let (lx, ly) = read_anchor_xy(raw, attach_off.checked_add(lig_anchor_rel)?)?;
    let (span_dx, span_dy) = span_advance_between(base_advances, adjusts, found_lig, pos);

    let before = adjusts[pos];
    adjusts[pos].x_placement = adjusts[found_lig].x_placement + lx - mx - span_dx;
    adjusts[pos].y_placement = adjusts[found_lig].y_placement + ly - my - span_dy;
    state.record_change(before, adjusts[pos]);
    Some(1)
}

#[allow(clippy::too_many_arguments)]
fn try_mark_to_mark_pos(
    raw: &[u8],
    off: usize,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    state: &mut GposExecState,
) -> Option<usize> {
    if be_u16_at(raw, off)? != 1 || pos == 0 {
        return None;
    }
    let mark1_cov = off.checked_add(be_u16_at(raw, off.checked_add(2)?)? as usize)?;
    let mark1_idx = coverage_index_inline(raw, mark1_cov, slots[pos].gid)?;

    let prev_mark_pos = pos - 1;
    if let Some(gd) = gdef {
        if gd.glyph_class(slots[prev_mark_pos].gid) != GlyphClass::Mark {
            return None;
        }
    }
    if slots[prev_mark_pos].lig_id != slots[pos].lig_id
        || slots[prev_mark_pos].lig_comp != slots[pos].lig_comp
    {
        return None;
    }

    let mark2_cov = off.checked_add(be_u16_at(raw, off.checked_add(4)?)? as usize)?;
    let mark2_idx = coverage_index_inline(raw, mark2_cov, slots[prev_mark_pos].gid)? as usize;
    let mark_class_cnt = be_u16_at(raw, off.checked_add(6)?)? as usize;
    let mark1_array_off = off.checked_add(be_u16_at(raw, off.checked_add(8)?)? as usize)?;
    let mark2_array_off = off.checked_add(be_u16_at(raw, off.checked_add(10)?)? as usize)?;

    let (mark_cls, m1x, m1y) = read_mark_record(raw, mark1_array_off, mark1_idx)?;
    if (mark_cls as usize) >= mark_class_cnt {
        return None;
    }
    let m2_cnt = be_u16_at(raw, mark2_array_off)? as usize;
    if mark2_idx >= m2_cnt {
        return None;
    }
    let anchor_slot = mark2_array_off.checked_add(2)?.checked_add(
        mark2_idx
            .checked_mul(mark_class_cnt)?
            .checked_add(mark_cls as usize)?
            .checked_mul(2)?,
    )?;
    let m2_anchor_rel = be_u16_at(raw, anchor_slot)? as usize;
    if m2_anchor_rel == 0 {
        return None;
    }
    let (m2x, m2y) = read_anchor_xy(raw, mark2_array_off.checked_add(m2_anchor_rel)?)?;
    let (span_dx, span_dy) = span_advance_between(base_advances, adjusts, prev_mark_pos, pos);

    let before = adjusts[pos];
    adjusts[pos].x_placement = adjusts[prev_mark_pos].x_placement + m2x - m1x - span_dx;
    adjusts[pos].y_placement = adjusts[prev_mark_pos].y_placement + m2y - m1y - span_dy;
    state.record_change(before, adjusts[pos]);
    Some(1)
}

#[inline]
fn resolve_optional_class_def(
    raw: &[u8],
    base_off: usize,
    rel_field_off: usize,
) -> Option<Option<usize>> {
    let rel = be_u16_at(raw, rel_field_off)? as usize;
    if rel == 0 {
        Some(None)
    } else {
        let abs = base_off.checked_add(rel)?;
        if abs >= raw.len() {
            None
        } else {
            Some(Some(abs))
        }
    }
}

#[inline]
fn class_of_optional(raw: &[u8], class_def: Option<usize>, gid: u16) -> u16 {
    match class_def {
        Some(cls_off) => class_of_inline(raw, cls_off, gid),
        None => 0,
    }
}

/// Evaluates a GPOS Type 7 Format 1 (glyph IDs) or Format 2 (glyph classes) rule set.
#[allow(clippy::too_many_arguments)]
fn match_context_pos_rule_set(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    set_off: usize,
    class_def: Option<Option<usize>>,
    flags: LookupFlags,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    depth: u8,
    state: &mut GposExecState,
) -> Option<usize> {
    let rule_cnt = be_u16_at(raw, set_off)? as usize;
    if rule_cnt > MAX_GPOS_RULES_PER_SET
        || set_off
            .checked_add(2)?
            .checked_add(rule_cnt.checked_mul(2)?)?
            > raw.len()
    {
        return None;
    }
    for r in 0..rule_cnt {
        state.consume_step()?;
        let rule_rel = be_u16_at(raw, set_off.checked_add(2)?.checked_add(r * 2)?)? as usize;
        if rule_rel == 0 {
            continue;
        }
        let rule_off = set_off.checked_add(rule_rel)?;
        let glyph_cnt = be_u16_at(raw, rule_off)? as usize;
        let pos_cnt = be_u16_at(raw, rule_off.checked_add(2)?)? as usize;
        if glyph_cnt == 0
            || glyph_cnt > MAX_GPOS_CONTEXT_GLYPHS
            || pos_cnt > MAX_GPOS_SEQUENCE_RECORDS
        {
            continue;
        }
        let rec_off = rule_off
            .checked_add(4)?
            .checked_add((glyph_cnt - 1).checked_mul(2)?)?;
        if rec_off.checked_add(pos_cnt.checked_mul(4)?)? > raw.len() {
            continue;
        }
        let mut inputs = Vec::with_capacity(glyph_cnt);
        inputs.push(pos);
        let mut cur = pos;
        let mut matched = true;
        for c in 0..(glyph_cnt - 1) {
            let want = be_u16_at(raw, rule_off.checked_add(4)?.checked_add(c * 2)?)?;
            match next_unskipped(slots, cur, flags, gdef) {
                Some(nxt) => {
                    let got = match class_def {
                        Some(opt_cls) => class_of_optional(raw, opt_cls, slots[nxt].gid),
                        None => slots[nxt].gid,
                    };
                    if got != want {
                        matched = false;
                        break;
                    }
                    inputs.push(nxt);
                    cur = nxt;
                }
                None => {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            return execute_pos_lookups(
                raw,
                header,
                gdef,
                rec_off,
                pos_cnt,
                &inputs,
                slots,
                base_advances,
                adjusts,
                depth,
                state,
            );
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn try_context_pos(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    off: usize,
    flags: LookupFlags,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    depth: u8,
    state: &mut GposExecState,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    match fmt {
        1 => {
            let cov_rel = be_u16_at(raw, off.checked_add(2)?)? as usize;
            let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let set_cnt = be_u16_at(raw, off.checked_add(4)?)?;
            if cov_idx >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(
                raw,
                off.checked_add(6)?
                    .checked_add((cov_idx as usize).checked_mul(2)?)?,
            )? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            match_context_pos_rule_set(
                raw,
                header,
                gdef,
                set_off,
                None,
                flags,
                slots,
                base_advances,
                adjusts,
                pos,
                depth,
                state,
            )
        }
        2 => {
            let cov_rel = be_u16_at(raw, off.checked_add(2)?)? as usize;
            let _ = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let cls_off = resolve_optional_class_def(raw, off, off.checked_add(4)?)?;
            let first_cls = class_of_optional(raw, cls_off, slots[pos].gid);
            let set_cnt = be_u16_at(raw, off.checked_add(6)?)?;
            if first_cls >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(
                raw,
                off.checked_add(8)?
                    .checked_add((first_cls as usize).checked_mul(2)?)?,
            )? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            match_context_pos_rule_set(
                raw,
                header,
                gdef,
                set_off,
                Some(cls_off),
                flags,
                slots,
                base_advances,
                adjusts,
                pos,
                depth,
                state,
            )
        }
        3 => {
            let glyph_cnt = be_u16_at(raw, off.checked_add(2)?)? as usize;
            let pos_cnt = be_u16_at(raw, off.checked_add(4)?)? as usize;
            if glyph_cnt == 0
                || glyph_cnt > MAX_GPOS_CONTEXT_GLYPHS
                || pos_cnt > MAX_GPOS_SEQUENCE_RECORDS
            {
                return None;
            }
            let rec_off = off.checked_add(6)?.checked_add(glyph_cnt.checked_mul(2)?)?;
            if rec_off.checked_add(pos_cnt.checked_mul(4)?)? > raw.len() {
                return None;
            }
            let first_cov = off.checked_add(be_u16_at(raw, off.checked_add(6)?)? as usize)?;
            let _ = coverage_index_inline(raw, first_cov, slots[pos].gid)?;

            let mut inputs = Vec::with_capacity(glyph_cnt);
            inputs.push(pos);
            let mut cur = pos;
            for i in 1..glyph_cnt {
                let nxt = next_unskipped(slots, cur, flags, gdef)?;
                let cov = off.checked_add(
                    be_u16_at(raw, off.checked_add(6)?.checked_add(i * 2)?)? as usize,
                )?;
                let _ = coverage_index_inline(raw, cov, slots[nxt].gid)?;
                inputs.push(nxt);
                cur = nxt;
            }
            execute_pos_lookups(
                raw,
                header,
                gdef,
                rec_off,
                pos_cnt,
                &inputs,
                slots,
                base_advances,
                adjusts,
                depth,
                state,
            )
        }
        _ => None,
    }
}

/// Matches a single GPOS Type 8 Format 1 (glyph IDs) or Format 2 (glyph classes) rule.
#[allow(clippy::too_many_arguments)]
fn match_chain_pos_glyph_or_class_rule(
    raw: &[u8],
    rule_off: usize,
    class_defs: Option<(Option<usize>, Option<usize>, Option<usize>)>,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    pos: usize,
) -> Option<(usize, usize, Vec<usize>)> {
    let bt_cnt = be_u16_at(raw, rule_off)? as usize;
    if bt_cnt > MAX_GPOS_CONTEXT_GLYPHS {
        return None;
    }
    let in_pos = rule_off
        .checked_add(2)?
        .checked_add(bt_cnt.checked_mul(2)?)?;
    let in_cnt = be_u16_at(raw, in_pos)? as usize;
    if in_cnt == 0 || in_cnt > MAX_GPOS_CONTEXT_GLYPHS {
        return None;
    }
    let la_pos = in_pos
        .checked_add(2)?
        .checked_add((in_cnt - 1).checked_mul(2)?)?;
    let la_cnt = be_u16_at(raw, la_pos)? as usize;
    if la_cnt > MAX_GPOS_CONTEXT_GLYPHS {
        return None;
    }
    let pos_cnt_off = la_pos.checked_add(2)?.checked_add(la_cnt.checked_mul(2)?)?;
    let pos_cnt = be_u16_at(raw, pos_cnt_off)? as usize;
    if pos_cnt > MAX_GPOS_SEQUENCE_RECORDS {
        return None;
    }
    let rec_off = pos_cnt_off.checked_add(2)?;
    if rec_off.checked_add(pos_cnt.checked_mul(4)?)? > raw.len() {
        return None;
    }

    let mut back_cur = pos;
    for b in 0..bt_cnt {
        let prev = prev_unskipped(slots, back_cur, flags, gdef)?;
        let want = be_u16_at(raw, rule_off.checked_add(2)?.checked_add(b * 2)?)?;
        let got = match class_defs {
            Some((bt_cls, _, _)) => class_of_optional(raw, bt_cls, slots[prev].gid),
            None => slots[prev].gid,
        };
        if got != want {
            return None;
        }
        back_cur = prev;
    }

    let mut inputs = Vec::with_capacity(in_cnt);
    inputs.push(pos);
    let mut fwd_cur = pos;
    for i in 0..(in_cnt - 1) {
        let nxt = next_unskipped(slots, fwd_cur, flags, gdef)?;
        let want = be_u16_at(raw, in_pos.checked_add(2)?.checked_add(i * 2)?)?;
        let got = match class_defs {
            Some((_, in_cls, _)) => class_of_optional(raw, in_cls, slots[nxt].gid),
            None => slots[nxt].gid,
        };
        if got != want {
            return None;
        }
        inputs.push(nxt);
        fwd_cur = nxt;
    }

    for l in 0..la_cnt {
        let nxt = next_unskipped(slots, fwd_cur, flags, gdef)?;
        let want = be_u16_at(raw, la_pos.checked_add(2)?.checked_add(l * 2)?)?;
        let got = match class_defs {
            Some((_, _, la_cls)) => class_of_optional(raw, la_cls, slots[nxt].gid),
            None => slots[nxt].gid,
        };
        if got != want {
            return None;
        }
        fwd_cur = nxt;
    }

    Some((rec_off, pos_cnt, inputs))
}

#[allow(clippy::too_many_arguments)]
fn match_chain_pos_rule_set(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    set_off: usize,
    class_defs: Option<(Option<usize>, Option<usize>, Option<usize>)>,
    flags: LookupFlags,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    depth: u8,
    state: &mut GposExecState,
) -> Option<usize> {
    let rule_cnt = be_u16_at(raw, set_off)? as usize;
    if rule_cnt > MAX_GPOS_RULES_PER_SET
        || set_off
            .checked_add(2)?
            .checked_add(rule_cnt.checked_mul(2)?)?
            > raw.len()
    {
        return None;
    }
    for r in 0..rule_cnt {
        state.consume_step()?;
        let rule_rel = be_u16_at(raw, set_off.checked_add(2)?.checked_add(r * 2)?)? as usize;
        if rule_rel == 0 {
            continue;
        }
        let rule_off = set_off.checked_add(rule_rel)?;
        if let Some((rec_off, pos_cnt, inputs)) =
            match_chain_pos_glyph_or_class_rule(raw, rule_off, class_defs, flags, gdef, slots, pos)
        {
            return execute_pos_lookups(
                raw,
                header,
                gdef,
                rec_off,
                pos_cnt,
                &inputs,
                slots,
                base_advances,
                adjusts,
                depth,
                state,
            );
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn try_chaining_context_pos(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    off: usize,
    flags: LookupFlags,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
    depth: u8,
    state: &mut GposExecState,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    match fmt {
        1 => {
            let cov_rel = be_u16_at(raw, off.checked_add(2)?)? as usize;
            let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let set_cnt = be_u16_at(raw, off.checked_add(4)?)?;
            if cov_idx >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(
                raw,
                off.checked_add(6)?
                    .checked_add((cov_idx as usize).checked_mul(2)?)?,
            )? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            match_chain_pos_rule_set(
                raw,
                header,
                gdef,
                set_off,
                None,
                flags,
                slots,
                base_advances,
                adjusts,
                pos,
                depth,
                state,
            )
        }
        2 => {
            let cov_rel = be_u16_at(raw, off.checked_add(2)?)? as usize;
            let _ = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let bt_cls = resolve_optional_class_def(raw, off, off.checked_add(4)?)?;
            let in_cls = resolve_optional_class_def(raw, off, off.checked_add(6)?)?;
            let la_cls = resolve_optional_class_def(raw, off, off.checked_add(8)?)?;
            let first_cls = class_of_optional(raw, in_cls, slots[pos].gid);
            let set_cnt = be_u16_at(raw, off.checked_add(10)?)?;
            if first_cls >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(
                raw,
                off.checked_add(12)?
                    .checked_add((first_cls as usize).checked_mul(2)?)?,
            )? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            match_chain_pos_rule_set(
                raw,
                header,
                gdef,
                set_off,
                Some((bt_cls, in_cls, la_cls)),
                flags,
                slots,
                base_advances,
                adjusts,
                pos,
                depth,
                state,
            )
        }
        3 => {
            let bt_cnt = be_u16_at(raw, off.checked_add(2)?)? as usize;
            if bt_cnt > MAX_GPOS_CONTEXT_GLYPHS {
                return None;
            }
            let in_pos = off.checked_add(4)?.checked_add(bt_cnt.checked_mul(2)?)?;
            let in_cnt = be_u16_at(raw, in_pos)? as usize;
            if in_cnt == 0 || in_cnt > MAX_GPOS_CONTEXT_GLYPHS {
                return None;
            }
            let la_pos = in_pos.checked_add(2)?.checked_add(in_cnt.checked_mul(2)?)?;
            let la_cnt = be_u16_at(raw, la_pos)? as usize;
            if la_cnt > MAX_GPOS_CONTEXT_GLYPHS {
                return None;
            }
            let pos_cnt_off = la_pos.checked_add(2)?.checked_add(la_cnt.checked_mul(2)?)?;
            let pos_cnt = be_u16_at(raw, pos_cnt_off)? as usize;
            if pos_cnt > MAX_GPOS_SEQUENCE_RECORDS {
                return None;
            }
            let rec_off = pos_cnt_off.checked_add(2)?;
            if rec_off.checked_add(pos_cnt.checked_mul(4)?)? > raw.len() {
                return None;
            }

            let first_cov = off.checked_add(be_u16_at(raw, in_pos.checked_add(2)?)? as usize)?;
            let _ = coverage_index_inline(raw, first_cov, slots[pos].gid)?;

            let mut back_cur = pos;
            for b in 0..bt_cnt {
                let prev = prev_unskipped(slots, back_cur, flags, gdef)?;
                let cov = off.checked_add(
                    be_u16_at(raw, off.checked_add(4)?.checked_add(b * 2)?)? as usize,
                )?;
                let _ = coverage_index_inline(raw, cov, slots[prev].gid)?;
                back_cur = prev;
            }

            let mut inputs = Vec::with_capacity(in_cnt);
            inputs.push(pos);
            let mut fwd_cur = pos;
            for i in 1..in_cnt {
                let nxt = next_unskipped(slots, fwd_cur, flags, gdef)?;
                let cov = off
                    .checked_add(
                        be_u16_at(raw, in_pos.checked_add(2)?.checked_add(i * 2)?)? as usize
                    )?;
                let _ = coverage_index_inline(raw, cov, slots[nxt].gid)?;
                inputs.push(nxt);
                fwd_cur = nxt;
            }

            for l in 0..la_cnt {
                let nxt = next_unskipped(slots, fwd_cur, flags, gdef)?;
                let cov = off
                    .checked_add(
                        be_u16_at(raw, la_pos.checked_add(2)?.checked_add(l * 2)?)? as usize
                    )?;
                let _ = coverage_index_inline(raw, cov, slots[nxt].gid)?;
                fwd_cur = nxt;
            }

            execute_pos_lookups(
                raw,
                header,
                gdef,
                rec_off,
                pos_cnt,
                &inputs,
                slots,
                base_advances,
                adjusts,
                depth,
                state,
            )
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_pos_lookups(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    rec_off: usize,
    pos_cnt: usize,
    inputs: &[usize],
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    depth: u8,
    state: &mut GposExecState,
) -> Option<usize> {
    if pos_cnt > MAX_GPOS_SEQUENCE_RECORDS {
        return None;
    }
    for p in 0..pos_cnt {
        state.consume_step()?;
        let p_off = rec_off.checked_add(p.checked_mul(4)?)?;
        let seq_idx = be_u16_at(raw, p_off)? as usize;
        let nested_idx = be_u16_at(raw, p_off.checked_add(2)?)?;
        let Some(&target_pos) = inputs.get(seq_idx) else {
            continue;
        };
        let Some(meta) = header.parse_lookup(raw, nested_idx) else {
            continue;
        };
        let _ = apply_gpos_lookup_at(
            raw,
            header,
            gdef,
            &meta.subtable_offsets,
            meta.lookup_type,
            meta.flags,
            slots,
            base_advances,
            adjusts,
            target_pos,
            depth.saturating_add(1),
            state,
        );
    }
    Some(1)
}
