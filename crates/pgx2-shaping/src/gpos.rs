#![forbid(unsafe_code)]

use crate::gsub::ShapingSlot;
use crate::otl_common::{
    class_of_inline, coverage_index_inline, GdefTable, GlyphClass, LookupFlags, OtlHeader,
};
use pgx2_font::{be_i16_at, be_u16_at, be_u32_at, SfntTag};

const MAX_GPOS_NESTING: u8 = 6;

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
    let _ = apply_gpos_table_detailed(
        gpos_raw,
        gdef,
        script_tag,
        lang_tag,
        active_features,
        slots,
        base_advances,
        adjusts,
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
) -> GposApplyOutcome {
    let mut outcome = GposApplyOutcome::default();
    if slots.is_empty() || active_features.is_empty() || adjusts.len() != slots.len() {
        return outcome;
    }
    let Some(header) = OtlHeader::parse(gpos_raw) else {
        return outcome;
    };
    let active_lookups =
        header.collect_active_lookups(gpos_raw, script_tag, lang_tag, active_features);
    let kern_tag = SfntTag::KERN;
    let halt_tag = SfntTag::from_bytes(*b"halt");

    for (lookup_idx, feat_tag) in active_lookups {
        let Some(meta) = header.parse_lookup(gpos_raw, lookup_idx) else {
            continue;
        };
        let mut pos = 0usize;
        while pos < slots.len() {
            if meta.flags.should_skip_glyph(gdef, slots[pos].gid) {
                pos += 1;
                continue;
            }
            let before_cur = adjusts[pos];
            let next_pos = next_unskipped(slots, pos, meta.flags, gdef);
            let before_next = next_pos.map(|n| adjusts[n]);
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
            ) {
                let cur_changed = adjusts[pos] != before_cur;
                let next_changed =
                    next_pos.is_some_and(|n| before_next.is_some_and(|b| adjusts[n] != b));
                if cur_changed || next_changed {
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
) -> Option<usize> {
    if depth > MAX_GPOS_NESTING || pos >= slots.len() {
        return None;
    }
    for &sub_off in subtable_offsets {
        let (eff_type, eff_off) = if lookup_type == 9 {
            let fmt = be_u16_at(raw, sub_off)?;
            if fmt != 1 {
                continue;
            }
            let ext_type = be_u16_at(raw, sub_off + 2)?;
            let ext_rel = be_u32_at(raw, sub_off + 4)? as usize;
            let abs = sub_off.checked_add(ext_rel)?;
            if ext_type == 9 || abs >= raw.len() {
                continue;
            }
            (ext_type, abs)
        } else {
            (lookup_type, sub_off)
        };

        let res = match eff_type {
            1 => try_single_pos(raw, eff_off, slots, adjusts, pos),
            2 => try_pair_pos(raw, eff_off, flags, gdef, slots, adjusts, pos),
            3 => try_cursive_pos(
                raw,
                eff_off,
                flags,
                gdef,
                slots,
                base_advances,
                adjusts,
                pos,
            ),
            4 => try_mark_to_base_pos(raw, eff_off, gdef, slots, base_advances, adjusts, pos),
            5 => try_mark_to_ligature_pos(raw, eff_off, gdef, slots, base_advances, adjusts, pos),
            6 => try_mark_to_mark_pos(raw, eff_off, gdef, slots, base_advances, adjusts, pos),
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
            ),
            _ => None,
        };
        if res.is_some() {
            return res;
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
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    let cov_rel = be_u16_at(raw, off + 2)? as usize;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
    let vf = be_u16_at(raw, off + 4)?;
    match fmt {
        1 => {
            let v = read_value_record(raw, off + 6, vf)?;
            adjusts[pos].add_assign(v);
            Some(1)
        }
        2 => {
            let cnt = be_u16_at(raw, off + 6)?;
            if cov_idx >= cnt {
                return None;
            }
            let stride = value_record_byte_len(vf);
            let v = read_value_record(raw, off + 8 + (cov_idx as usize) * stride, vf)?;
            adjusts[pos].add_assign(v);
            Some(1)
        }
        _ => None,
    }
}

fn try_pair_pos(
    raw: &[u8],
    off: usize,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
) -> Option<usize> {
    let second_pos = next_unskipped(slots, pos, flags, gdef)?;
    let fmt = be_u16_at(raw, off)?;
    let cov_rel = be_u16_at(raw, off + 2)? as usize;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
    let vf1 = be_u16_at(raw, off + 4)?;
    let vf2 = be_u16_at(raw, off + 6)?;
    let len1 = value_record_byte_len(vf1);
    let len2 = value_record_byte_len(vf2);
    let second_gid = slots[second_pos].gid;

    match fmt {
        1 => {
            let set_cnt = be_u16_at(raw, off + 8)?;
            if cov_idx >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(raw, off + 10 + (cov_idx as usize) * 2)? as usize;
            let set_off = off.checked_add(set_rel)?;
            let pair_cnt = be_u16_at(raw, set_off)? as usize;
            let rec_stride = 2 + len1 + len2;
            let base = set_off + 2;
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
                    adjusts[pos].add_assign(v1);
                    adjusts[second_pos].add_assign(v2);
                    return Some(if vf2 != 0 { second_pos - pos + 1 } else { 1 });
                }
            }
            None
        }
        2 => {
            let cls1_rel = be_u16_at(raw, off + 8)? as usize;
            let cls2_rel = be_u16_at(raw, off + 10)? as usize;
            let c1_cnt = be_u16_at(raw, off + 12)? as usize;
            let c2_cnt = be_u16_at(raw, off + 14)? as usize;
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
            let v2 = read_value_record(raw, cell + len1, vf2)?;
            adjusts[pos].add_assign(v1);
            adjusts[second_pos].add_assign(v2);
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
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    if fmt != 1 {
        return None;
    }
    let next_pos = next_unskipped(slots, pos, flags, gdef)?;
    let cov_off = off.checked_add(be_u16_at(raw, off + 2)? as usize)?;
    let c0 = coverage_index_inline(raw, cov_off, slots[pos].gid)? as usize;
    let c1 = coverage_index_inline(raw, cov_off, slots[next_pos].gid)? as usize;
    let cnt = be_u16_at(raw, off + 4)? as usize;
    if c0 >= cnt || c1 >= cnt {
        return None;
    }
    let exit_rel = be_u16_at(raw, off + 6 + c0 * 4 + 2)? as usize;
    let entry_rel = be_u16_at(raw, off + 6 + c1 * 4)? as usize;
    if exit_rel == 0 || entry_rel == 0 {
        return None;
    }
    let (exit_x, exit_y) = read_anchor_xy(raw, off.checked_add(exit_rel)?)?;
    let (entry_x, entry_y) = read_anchor_xy(raw, off.checked_add(entry_rel)?)?;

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

fn try_mark_to_base_pos(
    raw: &[u8],
    off: usize,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
) -> Option<usize> {
    if be_u16_at(raw, off)? != 1 || pos == 0 {
        return None;
    }
    let mark_cov = off.checked_add(be_u16_at(raw, off + 2)? as usize)?;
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

    let base_cov = off.checked_add(be_u16_at(raw, off + 4)? as usize)?;
    let base_idx = coverage_index_inline(raw, base_cov, slots[found_base].gid)? as usize;
    let mark_class_cnt = be_u16_at(raw, off + 6)? as usize;
    let mark_array_off = off.checked_add(be_u16_at(raw, off + 8)? as usize)?;
    let base_array_off = off.checked_add(be_u16_at(raw, off + 10)? as usize)?;

    let (mark_cls, mx, my) = read_mark_record(raw, mark_array_off, mark_idx)?;
    if (mark_cls as usize) >= mark_class_cnt {
        return None;
    }
    let base_cnt = be_u16_at(raw, base_array_off)? as usize;
    if base_idx >= base_cnt {
        return None;
    }
    let anchor_slot = base_array_off + 2 + (base_idx * mark_class_cnt + (mark_cls as usize)) * 2;
    let base_anchor_rel = be_u16_at(raw, anchor_slot)? as usize;
    if base_anchor_rel == 0 {
        return None;
    }
    let (bx, by) = read_anchor_xy(raw, base_array_off.checked_add(base_anchor_rel)?)?;
    let (span_dx, span_dy) = span_advance_between(base_advances, adjusts, found_base, pos);

    adjusts[pos].x_placement = adjusts[found_base].x_placement + bx - mx - span_dx;
    adjusts[pos].y_placement = adjusts[found_base].y_placement + by - my - span_dy;
    Some(1)
}

fn try_mark_to_ligature_pos(
    raw: &[u8],
    off: usize,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
) -> Option<usize> {
    if be_u16_at(raw, off)? != 1 || pos == 0 {
        return None;
    }
    let mark_cov = off.checked_add(be_u16_at(raw, off + 2)? as usize)?;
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

    let lig_cov = off.checked_add(be_u16_at(raw, off + 4)? as usize)?;
    let lig_idx = coverage_index_inline(raw, lig_cov, slots[found_lig].gid)? as usize;
    let mark_class_cnt = be_u16_at(raw, off + 6)? as usize;
    let mark_array_off = off.checked_add(be_u16_at(raw, off + 8)? as usize)?;
    let lig_array_off = off.checked_add(be_u16_at(raw, off + 10)? as usize)?;

    let (mark_cls, mx, my) = read_mark_record(raw, mark_array_off, mark_idx)?;
    if (mark_cls as usize) >= mark_class_cnt {
        return None;
    }
    let lig_cnt = be_u16_at(raw, lig_array_off)? as usize;
    if lig_idx >= lig_cnt {
        return None;
    }
    let attach_rel = be_u16_at(raw, lig_array_off + 2 + lig_idx * 2)? as usize;
    let attach_off = lig_array_off.checked_add(attach_rel)?;
    let comp_cnt = be_u16_at(raw, attach_off)? as usize;
    if comp_cnt == 0 {
        return None;
    }
    let comp_idx = (slots[pos].lig_comp as usize).min(comp_cnt - 1);
    let anchor_slot = attach_off + 2 + (comp_idx * mark_class_cnt + (mark_cls as usize)) * 2;
    let lig_anchor_rel = be_u16_at(raw, anchor_slot)? as usize;
    if lig_anchor_rel == 0 {
        return None;
    }
    let (lx, ly) = read_anchor_xy(raw, attach_off.checked_add(lig_anchor_rel)?)?;
    let (span_dx, span_dy) = span_advance_between(base_advances, adjusts, found_lig, pos);

    adjusts[pos].x_placement = adjusts[found_lig].x_placement + lx - mx - span_dx;
    adjusts[pos].y_placement = adjusts[found_lig].y_placement + ly - my - span_dy;
    Some(1)
}

fn try_mark_to_mark_pos(
    raw: &[u8],
    off: usize,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    base_advances: &[i32],
    adjusts: &mut [GlyphPosAdjust],
    pos: usize,
) -> Option<usize> {
    if be_u16_at(raw, off)? != 1 || pos == 0 {
        return None;
    }
    let mark1_cov = off.checked_add(be_u16_at(raw, off + 2)? as usize)?;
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

    let mark2_cov = off.checked_add(be_u16_at(raw, off + 4)? as usize)?;
    let mark2_idx = coverage_index_inline(raw, mark2_cov, slots[prev_mark_pos].gid)? as usize;
    let mark_class_cnt = be_u16_at(raw, off + 6)? as usize;
    let mark1_array_off = off.checked_add(be_u16_at(raw, off + 8)? as usize)?;
    let mark2_array_off = off.checked_add(be_u16_at(raw, off + 10)? as usize)?;

    let (mark_cls, m1x, m1y) = read_mark_record(raw, mark1_array_off, mark1_idx)?;
    if (mark_cls as usize) >= mark_class_cnt {
        return None;
    }
    let m2_cnt = be_u16_at(raw, mark2_array_off)? as usize;
    if mark2_idx >= m2_cnt {
        return None;
    }
    let anchor_slot = mark2_array_off + 2 + (mark2_idx * mark_class_cnt + (mark_cls as usize)) * 2;
    let m2_anchor_rel = be_u16_at(raw, anchor_slot)? as usize;
    if m2_anchor_rel == 0 {
        return None;
    }
    let (m2x, m2y) = read_anchor_xy(raw, mark2_array_off.checked_add(m2_anchor_rel)?)?;
    let (span_dx, span_dy) = span_advance_between(base_advances, adjusts, prev_mark_pos, pos);

    adjusts[pos].x_placement = adjusts[prev_mark_pos].x_placement + m2x - m1x - span_dx;
    adjusts[pos].y_placement = adjusts[prev_mark_pos].y_placement + m2y - m1y - span_dy;
    Some(1)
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
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    if fmt != 3 {
        return None;
    }
    let glyph_cnt = be_u16_at(raw, off + 2)? as usize;
    let pos_cnt = be_u16_at(raw, off + 4)? as usize;
    if glyph_cnt == 0 || off + 6 + glyph_cnt * 2 + pos_cnt * 4 > raw.len() {
        return None;
    }
    let first_cov = off.checked_add(be_u16_at(raw, off + 6)? as usize)?;
    let _ = coverage_index_inline(raw, first_cov, slots[pos].gid)?;

    let mut inputs = Vec::with_capacity(glyph_cnt);
    inputs.push(pos);
    let mut cur = pos;
    for i in 1..glyph_cnt {
        let nxt = next_unskipped(slots, cur, flags, gdef)?;
        let cov = off.checked_add(be_u16_at(raw, off + 6 + i * 2)? as usize)?;
        let _ = coverage_index_inline(raw, cov, slots[nxt].gid)?;
        inputs.push(nxt);
        cur = nxt;
    }
    let rec_off = off + 6 + glyph_cnt * 2;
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
    )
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
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    if fmt != 3 {
        return None;
    }
    let bt_cnt = be_u16_at(raw, off + 2)? as usize;
    let in_pos = off + 4 + bt_cnt * 2;
    let in_cnt = be_u16_at(raw, in_pos)? as usize;
    if in_cnt == 0 {
        return None;
    }
    let la_pos = in_pos + 2 + in_cnt * 2;
    let la_cnt = be_u16_at(raw, la_pos)? as usize;
    let pos_cnt_off = la_pos + 2 + la_cnt * 2;
    let pos_cnt = be_u16_at(raw, pos_cnt_off)? as usize;
    let rec_off = pos_cnt_off + 2;
    if rec_off + pos_cnt.saturating_mul(4) > raw.len() {
        return None;
    }

    let first_cov = off.checked_add(be_u16_at(raw, in_pos + 2)? as usize)?;
    let _ = coverage_index_inline(raw, first_cov, slots[pos].gid)?;

    let mut back_cur = pos;
    for b in 0..bt_cnt {
        let prev = prev_unskipped(slots, back_cur, flags, gdef)?;
        let cov = off.checked_add(be_u16_at(raw, off + 4 + b * 2)? as usize)?;
        let _ = coverage_index_inline(raw, cov, slots[prev].gid)?;
        back_cur = prev;
    }

    let mut inputs = Vec::with_capacity(in_cnt);
    inputs.push(pos);
    let mut fwd_cur = pos;
    for i in 1..in_cnt {
        let nxt = next_unskipped(slots, fwd_cur, flags, gdef)?;
        let cov = off.checked_add(be_u16_at(raw, in_pos + 2 + i * 2)? as usize)?;
        let _ = coverage_index_inline(raw, cov, slots[nxt].gid)?;
        inputs.push(nxt);
        fwd_cur = nxt;
    }

    for l in 0..la_cnt {
        let nxt = next_unskipped(slots, fwd_cur, flags, gdef)?;
        let cov = off.checked_add(be_u16_at(raw, la_pos + 2 + l * 2)? as usize)?;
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
    )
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
) -> Option<usize> {
    for p in 0..pos_cnt {
        let seq_idx = be_u16_at(raw, rec_off + p * 4)? as usize;
        let nested_idx = be_u16_at(raw, rec_off + p * 4 + 2)?;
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
            depth + 1,
        );
    }
    Some(1)
}
