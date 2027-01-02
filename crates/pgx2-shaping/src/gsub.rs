#![forbid(unsafe_code)]

use crate::otl_common::{
    class_of_inline, coverage_index_inline, GdefTable, GlyphClass, LookupFlags, OtlHeader,
};
use crate::unicode_props::ArabicPositionalForm;
use pgx2_font::{be_i16_at, be_u16_at, be_u32_at, SfntTag};

const MAX_GSUB_NESTING: u8 = 6;
const MAX_GLYPH_EXPANSION: usize = 8_192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapingSlot {
    pub gid: u16,
    pub cluster_utf16: u32,
    pub cluster_utf16_len: u16,
    pub arabic_form: ArabicPositionalForm,
    pub lig_id: u8,
    pub lig_comp: u8,
}

impl ShapingSlot {
    #[inline]
    pub const fn new(
        gid: u16,
        cluster_utf16: u32,
        cluster_utf16_len: u16,
        arabic_form: ArabicPositionalForm,
    ) -> Self {
        Self {
            gid,
            cluster_utf16,
            cluster_utf16_len,
            arabic_form,
            lig_id: 0,
            lig_comp: 0,
        }
    }
}

pub fn apply_gsub_table(
    gsub_raw: &[u8],
    gdef: Option<&GdefTable>,
    script_tag: SfntTag,
    lang_tag: Option<SfntTag>,
    active_features: &[SfntTag],
    slots: &mut Vec<ShapingSlot>,
) {
    let _ = apply_gsub_table_returning_active_count(
        gsub_raw,
        gdef,
        script_tag,
        lang_tag,
        active_features,
        slots,
    );
}

/// Applies active `GSUB` lookups and returns the number of active lookups matched for the
/// requested script/feature set so callers can detect scripts unsupported by the font's `GSUB`.
pub(crate) fn apply_gsub_table_returning_active_count(
    gsub_raw: &[u8],
    gdef: Option<&GdefTable>,
    script_tag: SfntTag,
    lang_tag: Option<SfntTag>,
    active_features: &[SfntTag],
    slots: &mut Vec<ShapingSlot>,
) -> usize {
    if slots.is_empty() || active_features.is_empty() {
        return 0;
    }
    let Some(header) = OtlHeader::parse(gsub_raw) else {
        return 0;
    };
    let active_lookups =
        header.collect_active_lookups(gsub_raw, script_tag, lang_tag, active_features);
    let active_count = active_lookups.len();
    let mut next_lig_id: u8 = 1;

    for (lookup_idx, feat_tag) in active_lookups {
        apply_gsub_lookup_pass(
            gsub_raw,
            &header,
            gdef,
            lookup_idx,
            Some(feat_tag),
            slots,
            &mut next_lig_id,
        );
    }
    active_count
}

fn slot_accepts_feature(slot: &ShapingSlot, feat_tag: Option<SfntTag>) -> bool {
    let Some(ft) = feat_tag else {
        return true;
    };
    let init = SfntTag::from_bytes(*b"init");
    let medi = SfntTag::from_bytes(*b"medi");
    let fina = SfntTag::from_bytes(*b"fina");
    let isol = SfntTag::from_bytes(*b"isol");
    if ft == init {
        slot.arabic_form == ArabicPositionalForm::Initial
    } else if ft == medi {
        slot.arabic_form == ArabicPositionalForm::Medial
    } else if ft == fina {
        slot.arabic_form == ArabicPositionalForm::Final
    } else if ft == isol {
        slot.arabic_form == ArabicPositionalForm::Isolated
    } else {
        true
    }
}

fn apply_gsub_lookup_pass(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    lookup_idx: u16,
    feat_tag: Option<SfntTag>,
    slots: &mut Vec<ShapingSlot>,
    next_lig_id: &mut u8,
) {
    let Some(meta) = header.parse_lookup(raw, lookup_idx) else {
        return;
    };
    if meta.lookup_type == 8 {
        let mut pos = slots.len();
        while pos > 0 {
            pos -= 1;
            if meta.flags.should_skip_glyph(gdef, slots[pos].gid)
                || !slot_accepts_feature(&slots[pos], feat_tag)
            {
                continue;
            }
            for &sub_off in &meta.subtable_offsets {
                if try_reverse_chaining_single(raw, sub_off, meta.flags, gdef, slots, pos) {
                    break;
                }
            }
        }
        return;
    }

    let mut pos = 0usize;
    let mut guard = 0usize;
    while pos < slots.len() && guard < MAX_GLYPH_EXPANSION {
        guard += 1;
        if meta.flags.should_skip_glyph(gdef, slots[pos].gid)
            || !slot_accepts_feature(&slots[pos], feat_tag)
        {
            pos += 1;
            continue;
        }
        if let Some(advance_slots) = apply_lookup_at_position(
            raw,
            header,
            gdef,
            &meta.subtable_offsets,
            meta.lookup_type,
            meta.flags,
            slots,
            pos,
            next_lig_id,
            0,
        ) {
            pos = pos.saturating_add(advance_slots.max(1));
        } else {
            pos += 1;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_lookup_at_position(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    subtable_offsets: &[usize],
    lookup_type: u16,
    flags: LookupFlags,
    slots: &mut Vec<ShapingSlot>,
    pos: usize,
    next_lig_id: &mut u8,
    depth: u8,
) -> Option<usize> {
    if depth > MAX_GSUB_NESTING || pos >= slots.len() {
        return None;
    }
    for &sub_off in subtable_offsets {
        let (eff_type, eff_off) = if lookup_type == 7 {
            let fmt = be_u16_at(raw, sub_off)?;
            if fmt != 1 {
                continue;
            }
            let ext_type = be_u16_at(raw, sub_off + 2)?;
            let ext_rel = be_u32_at(raw, sub_off + 4)? as usize;
            let abs = sub_off.checked_add(ext_rel)?;
            if ext_type == 7 || abs >= raw.len() {
                continue;
            }
            (ext_type, abs)
        } else {
            (lookup_type, sub_off)
        };

        let matched = match eff_type {
            1 => try_single_subst(raw, eff_off, slots, pos),
            2 => try_multiple_subst(raw, eff_off, slots, pos),
            3 => try_alternate_subst(raw, eff_off, slots, pos, 0),
            4 => try_ligature_subst(raw, eff_off, flags, gdef, slots, pos, next_lig_id),
            5 => try_context_subst(
                raw,
                header,
                gdef,
                eff_off,
                flags,
                slots,
                pos,
                next_lig_id,
                depth,
            ),
            6 => try_chaining_context_subst(
                raw,
                header,
                gdef,
                eff_off,
                flags,
                slots,
                pos,
                next_lig_id,
                depth,
            ),
            8 => try_reverse_chaining_single(raw, eff_off, flags, gdef, slots, pos).then_some(1),
            _ => None,
        };
        if matched.is_some() {
            return matched;
        }
    }
    None
}

fn try_single_subst(
    raw: &[u8],
    off: usize,
    slots: &mut [ShapingSlot],
    pos: usize,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    let cov_rel = be_u16_at(raw, off + 2)? as usize;
    let gid = slots[pos].gid;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, gid)?;
    match fmt {
        1 => {
            let delta = be_i16_at(raw, off + 4)?;
            slots[pos].gid = gid.wrapping_add(delta as u16);
            Some(1)
        }
        2 => {
            let cnt = be_u16_at(raw, off + 4)?;
            if cov_idx >= cnt {
                return None;
            }
            let dst = be_u16_at(raw, off + 6 + (cov_idx as usize) * 2)?;
            slots[pos].gid = dst;
            Some(1)
        }
        _ => None,
    }
}

fn try_multiple_subst(
    raw: &[u8],
    off: usize,
    slots: &mut Vec<ShapingSlot>,
    pos: usize,
) -> Option<usize> {
    if slots.len() >= MAX_GLYPH_EXPANSION {
        return None;
    }
    let fmt = be_u16_at(raw, off)?;
    if fmt != 1 {
        return None;
    }
    let cov_rel = be_u16_at(raw, off + 2)? as usize;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
    let seq_cnt = be_u16_at(raw, off + 4)?;
    if cov_idx >= seq_cnt {
        return None;
    }
    let seq_rel = be_u16_at(raw, off + 6 + (cov_idx as usize) * 2)? as usize;
    let seq_off = off.checked_add(seq_rel)?;
    let glyph_cnt = be_u16_at(raw, seq_off)? as usize;
    if glyph_cnt == 0 || glyph_cnt > 32 || seq_off + 2 + glyph_cnt * 2 > raw.len() {
        return None;
    }
    let orig = slots[pos];
    let mut repl = Vec::with_capacity(glyph_cnt);
    for i in 0..glyph_cnt {
        let g = be_u16_at(raw, seq_off + 2 + i * 2)?;
        repl.push(ShapingSlot { gid: g, ..orig });
    }
    slots.splice(pos..=pos, repl);
    Some(glyph_cnt)
}

fn try_alternate_subst(
    raw: &[u8],
    off: usize,
    slots: &mut [ShapingSlot],
    pos: usize,
    alt_index: usize,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    if fmt != 1 {
        return None;
    }
    let cov_rel = be_u16_at(raw, off + 2)? as usize;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
    let set_cnt = be_u16_at(raw, off + 4)?;
    if cov_idx >= set_cnt {
        return None;
    }
    let set_rel = be_u16_at(raw, off + 6 + (cov_idx as usize) * 2)? as usize;
    let set_off = off.checked_add(set_rel)?;
    let alt_cnt = be_u16_at(raw, set_off)? as usize;
    if alt_cnt == 0 {
        return None;
    }
    let chosen = alt_index.min(alt_cnt - 1);
    let dst = be_u16_at(raw, set_off + 2 + chosen * 2)?;
    slots[pos].gid = dst;
    Some(1)
}

fn next_unskipped_index(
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

fn prev_unskipped_index(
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

fn try_ligature_subst(
    raw: &[u8],
    off: usize,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
    slots: &mut Vec<ShapingSlot>,
    pos: usize,
    next_lig_id: &mut u8,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    if fmt != 1 {
        return None;
    }
    let cov_rel = be_u16_at(raw, off + 2)? as usize;
    let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
    let set_cnt = be_u16_at(raw, off + 4)?;
    if cov_idx >= set_cnt {
        return None;
    }
    let set_rel = be_u16_at(raw, off + 6 + (cov_idx as usize) * 2)? as usize;
    let set_off = off.checked_add(set_rel)?;
    let lig_cnt = be_u16_at(raw, set_off)? as usize;
    if set_off + 2 + lig_cnt.saturating_mul(2) > raw.len() {
        return None;
    }

    for l in 0..lig_cnt {
        let lig_rel = be_u16_at(raw, set_off + 2 + l * 2)? as usize;
        let lig_off = set_off.checked_add(lig_rel)?;
        let lig_glyph = be_u16_at(raw, lig_off)?;
        let comp_cnt = be_u16_at(raw, lig_off + 2)? as usize;
        if !(2..=16).contains(&comp_cnt) || lig_off + 4 + (comp_cnt - 1) * 2 > raw.len() {
            continue;
        }

        let mut matched_indices = Vec::with_capacity(comp_cnt);
        matched_indices.push(pos);
        let mut scan = pos;
        let mut ok = true;
        for c in 0..(comp_cnt - 1) {
            let want_gid = be_u16_at(raw, lig_off + 4 + c * 2)?;
            match next_unskipped_index(slots, scan, flags, gdef) {
                Some(nxt) if slots[nxt].gid == want_gid => {
                    matched_indices.push(nxt);
                    scan = nxt;
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }

        let lig_id = *next_lig_id;
        *next_lig_id = next_lig_id.wrapping_add(1).max(1);

        let &last_matched = matched_indices.last()?;
        let min_cluster = matched_indices
            .iter()
            .map(|&idx| slots[idx].cluster_utf16)
            .min()
            .unwrap_or(slots[pos].cluster_utf16);
        let max_end = matched_indices
            .iter()
            .map(|&idx| slots[idx].cluster_utf16 + (slots[idx].cluster_utf16_len as u32))
            .max()
            .unwrap_or(min_cluster + (slots[pos].cluster_utf16_len as u32));
        let span_u16 = (max_end.saturating_sub(min_cluster)).min(u16::MAX as u32) as u16;

        let mut surviving_marks: Vec<ShapingSlot> = Vec::new();
        for comp_ord in 0..matched_indices.len() {
            let seg_start = matched_indices[comp_ord] + 1;
            let seg_end = matched_indices
                .get(comp_ord + 1)
                .copied()
                .unwrap_or(last_matched + 1);
            for &slot in slots.iter().take(seg_end).skip(seg_start) {
                let mut m = slot;
                m.cluster_utf16 = min_cluster;
                m.cluster_utf16_len = span_u16;
                m.lig_id = lig_id;
                m.lig_comp = comp_ord as u8;
                surviving_marks.push(m);
            }
        }

        let fused = ShapingSlot {
            gid: lig_glyph,
            cluster_utf16: min_cluster,
            cluster_utf16_len: span_u16,
            arabic_form: slots[pos].arabic_form,
            lig_id,
            lig_comp: 0,
        };

        let mut replacement = Vec::with_capacity(1 + surviving_marks.len());
        replacement.push(fused);
        replacement.extend(surviving_marks);
        let adv = replacement.len();
        slots.splice(pos..=last_matched, replacement);

        let mut trailing = pos + adv;
        while trailing < slots.len() {
            let is_mark = gdef
                .map(|gd| gd.glyph_class(slots[trailing].gid) == GlyphClass::Mark)
                .unwrap_or(false);
            if is_mark && slots[trailing].lig_id == 0 {
                slots[trailing].lig_id = lig_id;
                slots[trailing].lig_comp = (comp_cnt - 1) as u8;
                slots[trailing].cluster_utf16 = min_cluster;
                slots[trailing].cluster_utf16_len = span_u16;
                trailing += 1;
            } else {
                break;
            }
        }

        return Some(adv);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn try_context_subst(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    off: usize,
    flags: LookupFlags,
    slots: &mut Vec<ShapingSlot>,
    pos: usize,
    next_lig_id: &mut u8,
    depth: u8,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    match fmt {
        1 => {
            let cov_rel = be_u16_at(raw, off + 2)? as usize;
            let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let set_cnt = be_u16_at(raw, off + 4)?;
            if cov_idx >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(raw, off + 6 + (cov_idx as usize) * 2)? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            let rule_cnt = be_u16_at(raw, set_off)? as usize;
            for r in 0..rule_cnt {
                let rule_rel = be_u16_at(raw, set_off + 2 + r * 2)? as usize;
                let rule_off = set_off.checked_add(rule_rel)?;
                let glyph_cnt = be_u16_at(raw, rule_off)? as usize;
                let subst_cnt = be_u16_at(raw, rule_off + 2)? as usize;
                if glyph_cnt == 0 {
                    continue;
                }
                let mut input_indices = Vec::with_capacity(glyph_cnt);
                input_indices.push(pos);
                let mut cur = pos;
                let mut ok = true;
                for c in 0..(glyph_cnt - 1) {
                    let want = be_u16_at(raw, rule_off + 4 + c * 2)?;
                    match next_unskipped_index(slots, cur, flags, gdef) {
                        Some(nxt) if slots[nxt].gid == want => {
                            input_indices.push(nxt);
                            cur = nxt;
                        }
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    let rec_off = rule_off + 4 + (glyph_cnt - 1) * 2;
                    return execute_sequence_lookups(
                        raw,
                        header,
                        gdef,
                        rec_off,
                        subst_cnt,
                        &input_indices,
                        slots,
                        next_lig_id,
                        depth,
                    );
                }
            }
            None
        }
        2 => {
            let cov_rel = be_u16_at(raw, off + 2)? as usize;
            let _ = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let cls_rel = be_u16_at(raw, off + 4)? as usize;
            let cls_off = off.checked_add(cls_rel)?;
            let first_cls = class_of_inline(raw, cls_off, slots[pos].gid);
            let set_cnt = be_u16_at(raw, off + 6)?;
            if first_cls >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(raw, off + 8 + (first_cls as usize) * 2)? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            let rule_cnt = be_u16_at(raw, set_off)? as usize;
            for r in 0..rule_cnt {
                let rule_rel = be_u16_at(raw, set_off + 2 + r * 2)? as usize;
                let rule_off = set_off.checked_add(rule_rel)?;
                let glyph_cnt = be_u16_at(raw, rule_off)? as usize;
                let subst_cnt = be_u16_at(raw, rule_off + 2)? as usize;
                if glyph_cnt == 0 {
                    continue;
                }
                let mut input_indices = Vec::with_capacity(glyph_cnt);
                input_indices.push(pos);
                let mut cur = pos;
                let mut ok = true;
                for c in 0..(glyph_cnt - 1) {
                    let want_cls = be_u16_at(raw, rule_off + 4 + c * 2)?;
                    match next_unskipped_index(slots, cur, flags, gdef) {
                        Some(nxt) if class_of_inline(raw, cls_off, slots[nxt].gid) == want_cls => {
                            input_indices.push(nxt);
                            cur = nxt;
                        }
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    let rec_off = rule_off + 4 + (glyph_cnt - 1) * 2;
                    return execute_sequence_lookups(
                        raw,
                        header,
                        gdef,
                        rec_off,
                        subst_cnt,
                        &input_indices,
                        slots,
                        next_lig_id,
                        depth,
                    );
                }
            }
            None
        }
        3 => {
            let glyph_cnt = be_u16_at(raw, off + 2)? as usize;
            let subst_cnt = be_u16_at(raw, off + 4)? as usize;
            if glyph_cnt == 0 || off + 6 + glyph_cnt * 2 + subst_cnt * 4 > raw.len() {
                return None;
            }
            let first_cov = off.checked_add(be_u16_at(raw, off + 6)? as usize)?;
            let _ = coverage_index_inline(raw, first_cov, slots[pos].gid)?;
            let mut input_indices = Vec::with_capacity(glyph_cnt);
            input_indices.push(pos);
            let mut cur = pos;
            for c in 1..glyph_cnt {
                let cov_off = off.checked_add(be_u16_at(raw, off + 6 + c * 2)? as usize)?;
                let nxt = next_unskipped_index(slots, cur, flags, gdef)?;
                let _ = coverage_index_inline(raw, cov_off, slots[nxt].gid)?;
                input_indices.push(nxt);
                cur = nxt;
            }
            let rec_off = off + 6 + glyph_cnt * 2;
            execute_sequence_lookups(
                raw,
                header,
                gdef,
                rec_off,
                subst_cnt,
                &input_indices,
                slots,
                next_lig_id,
                depth,
            )
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn try_chaining_context_subst(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    off: usize,
    flags: LookupFlags,
    slots: &mut Vec<ShapingSlot>,
    pos: usize,
    next_lig_id: &mut u8,
    depth: u8,
) -> Option<usize> {
    let fmt = be_u16_at(raw, off)?;
    match fmt {
        1 => {
            let cov_rel = be_u16_at(raw, off + 2)? as usize;
            let cov_idx = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let set_cnt = be_u16_at(raw, off + 4)?;
            if cov_idx >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(raw, off + 6 + (cov_idx as usize) * 2)? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            let rule_cnt = be_u16_at(raw, set_off)? as usize;
            for r in 0..rule_cnt {
                let rule_rel = be_u16_at(raw, set_off + 2 + r * 2)? as usize;
                let rule_off = set_off.checked_add(rule_rel)?;
                if let Some((rec_off, subst_cnt, inputs)) =
                    match_chain_glyph_or_class_rule(raw, rule_off, None, flags, gdef, slots, pos)
                {
                    return execute_sequence_lookups(
                        raw,
                        header,
                        gdef,
                        rec_off,
                        subst_cnt,
                        &inputs,
                        slots,
                        next_lig_id,
                        depth,
                    );
                }
            }
            None
        }
        2 => {
            let cov_rel = be_u16_at(raw, off + 2)? as usize;
            let _ = coverage_index_inline(raw, off.checked_add(cov_rel)?, slots[pos].gid)?;
            let bt_cls = off.checked_add(be_u16_at(raw, off + 4)? as usize)?;
            let in_cls = off.checked_add(be_u16_at(raw, off + 6)? as usize)?;
            let la_cls = off.checked_add(be_u16_at(raw, off + 8)? as usize)?;
            let first_cls = class_of_inline(raw, in_cls, slots[pos].gid);
            let set_cnt = be_u16_at(raw, off + 10)?;
            if first_cls >= set_cnt {
                return None;
            }
            let set_rel = be_u16_at(raw, off + 12 + (first_cls as usize) * 2)? as usize;
            if set_rel == 0 {
                return None;
            }
            let set_off = off.checked_add(set_rel)?;
            let rule_cnt = be_u16_at(raw, set_off)? as usize;
            for r in 0..rule_cnt {
                let rule_rel = be_u16_at(raw, set_off + 2 + r * 2)? as usize;
                let rule_off = set_off.checked_add(rule_rel)?;
                if let Some((rec_off, subst_cnt, inputs)) = match_chain_glyph_or_class_rule(
                    raw,
                    rule_off,
                    Some((bt_cls, in_cls, la_cls)),
                    flags,
                    gdef,
                    slots,
                    pos,
                ) {
                    return execute_sequence_lookups(
                        raw,
                        header,
                        gdef,
                        rec_off,
                        subst_cnt,
                        &inputs,
                        slots,
                        next_lig_id,
                        depth,
                    );
                }
            }
            None
        }
        3 => {
            let bt_cnt = be_u16_at(raw, off + 2)? as usize;
            let in_cnt_pos = off + 4 + bt_cnt * 2;
            let in_cnt = be_u16_at(raw, in_cnt_pos)? as usize;
            if in_cnt == 0 {
                return None;
            }
            let la_cnt_pos = in_cnt_pos + 2 + in_cnt * 2;
            let la_cnt = be_u16_at(raw, la_cnt_pos)? as usize;
            let subst_cnt_pos = la_cnt_pos + 2 + la_cnt * 2;
            let subst_cnt = be_u16_at(raw, subst_cnt_pos)? as usize;
            let rec_off = subst_cnt_pos + 2;
            if rec_off + subst_cnt.saturating_mul(4) > raw.len() {
                return None;
            }

            let first_in_cov = off.checked_add(be_u16_at(raw, in_cnt_pos + 2)? as usize)?;
            let _ = coverage_index_inline(raw, first_in_cov, slots[pos].gid)?;

            let mut back_cur = pos;
            for b in 0..bt_cnt {
                let prev = prev_unskipped_index(slots, back_cur, flags, gdef)?;
                let cov = off.checked_add(be_u16_at(raw, off + 4 + b * 2)? as usize)?;
                let _ = coverage_index_inline(raw, cov, slots[prev].gid)?;
                back_cur = prev;
            }

            let mut input_indices = Vec::with_capacity(in_cnt);
            input_indices.push(pos);
            let mut fwd_cur = pos;
            for i in 1..in_cnt {
                let nxt = next_unskipped_index(slots, fwd_cur, flags, gdef)?;
                let cov = off.checked_add(be_u16_at(raw, in_cnt_pos + 2 + i * 2)? as usize)?;
                let _ = coverage_index_inline(raw, cov, slots[nxt].gid)?;
                input_indices.push(nxt);
                fwd_cur = nxt;
            }

            for l in 0..la_cnt {
                let nxt = next_unskipped_index(slots, fwd_cur, flags, gdef)?;
                let cov = off.checked_add(be_u16_at(raw, la_cnt_pos + 2 + l * 2)? as usize)?;
                let _ = coverage_index_inline(raw, cov, slots[nxt].gid)?;
                fwd_cur = nxt;
            }

            execute_sequence_lookups(
                raw,
                header,
                gdef,
                rec_off,
                subst_cnt,
                &input_indices,
                slots,
                next_lig_id,
                depth,
            )
        }
        _ => None,
    }
}

fn match_chain_glyph_or_class_rule(
    raw: &[u8],
    rule_off: usize,
    class_defs: Option<(usize, usize, usize)>,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
    slots: &[ShapingSlot],
    pos: usize,
) -> Option<(usize, usize, Vec<usize>)> {
    let bt_cnt = be_u16_at(raw, rule_off)? as usize;
    let in_pos = rule_off + 2 + bt_cnt * 2;
    let in_cnt = be_u16_at(raw, in_pos)? as usize;
    if in_cnt == 0 {
        return None;
    }
    let la_pos = in_pos + 2 + (in_cnt - 1) * 2;
    let la_cnt = be_u16_at(raw, la_pos)? as usize;
    let subst_pos = la_pos + 2 + la_cnt * 2;
    let subst_cnt = be_u16_at(raw, subst_pos)? as usize;
    let rec_off = subst_pos + 2;
    if rec_off + subst_cnt.saturating_mul(4) > raw.len() {
        return None;
    }

    let mut back_cur = pos;
    for b in 0..bt_cnt {
        let prev = prev_unskipped_index(slots, back_cur, flags, gdef)?;
        let want = be_u16_at(raw, rule_off + 2 + b * 2)?;
        let got = match class_defs {
            Some((bt_cls, _, _)) => class_of_inline(raw, bt_cls, slots[prev].gid),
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
        let nxt = next_unskipped_index(slots, fwd_cur, flags, gdef)?;
        let want = be_u16_at(raw, in_pos + 2 + i * 2)?;
        let got = match class_defs {
            Some((_, in_cls, _)) => class_of_inline(raw, in_cls, slots[nxt].gid),
            None => slots[nxt].gid,
        };
        if got != want {
            return None;
        }
        inputs.push(nxt);
        fwd_cur = nxt;
    }

    for l in 0..la_cnt {
        let nxt = next_unskipped_index(slots, fwd_cur, flags, gdef)?;
        let want = be_u16_at(raw, la_pos + 2 + l * 2)?;
        let got = match class_defs {
            Some((_, _, la_cls)) => class_of_inline(raw, la_cls, slots[nxt].gid),
            None => slots[nxt].gid,
        };
        if got != want {
            return None;
        }
        fwd_cur = nxt;
    }

    Some((rec_off, subst_cnt, inputs))
}

#[allow(clippy::too_many_arguments)]
fn execute_sequence_lookups(
    raw: &[u8],
    header: &OtlHeader,
    gdef: Option<&GdefTable>,
    rec_off: usize,
    subst_cnt: usize,
    initial_inputs: &[usize],
    slots: &mut Vec<ShapingSlot>,
    next_lig_id: &mut u8,
    depth: u8,
) -> Option<usize> {
    let mut input_indices = initial_inputs.to_vec();
    for s in 0..subst_cnt {
        let seq_idx = be_u16_at(raw, rec_off + s * 4)? as usize;
        let nested_lookup_idx = be_u16_at(raw, rec_off + s * 4 + 2)?;
        let Some(&target_pos) = input_indices.get(seq_idx) else {
            continue;
        };
        if target_pos >= slots.len() {
            continue;
        }
        let Some(nested_meta) = header.parse_lookup(raw, nested_lookup_idx) else {
            continue;
        };
        let len_before = slots.len() as isize;
        let _ = apply_lookup_at_position(
            raw,
            header,
            gdef,
            &nested_meta.subtable_offsets,
            nested_meta.lookup_type,
            nested_meta.flags,
            slots,
            target_pos,
            next_lig_id,
            depth + 1,
        );
        let delta = (slots.len() as isize) - len_before;
        if delta != 0 {
            for idx_ref in input_indices.iter_mut().skip(seq_idx + 1) {
                *idx_ref = ((*idx_ref as isize) + delta).max(0) as usize;
            }
        }
    }
    let last_in = input_indices.last().copied().unwrap_or(initial_inputs[0]);
    Some(last_in.saturating_sub(initial_inputs[0]) + 1)
}

fn try_reverse_chaining_single(
    raw: &[u8],
    off: usize,
    flags: LookupFlags,
    gdef: Option<&GdefTable>,
    slots: &mut [ShapingSlot],
    pos: usize,
) -> bool {
    let Some(fmt) = be_u16_at(raw, off) else {
        return false;
    };
    if fmt != 1 {
        return false;
    }
    let Some(cov_rel) = be_u16_at(raw, off + 2) else {
        return false;
    };
    let Some(cov_idx) = coverage_index_inline(raw, off + (cov_rel as usize), slots[pos].gid) else {
        return false;
    };
    let Some(bt_cnt) = be_u16_at(raw, off + 4) else {
        return false;
    };
    let bt_cnt = bt_cnt as usize;
    let la_pos = off + 6 + bt_cnt * 2;
    let Some(la_cnt) = be_u16_at(raw, la_pos) else {
        return false;
    };
    let la_cnt = la_cnt as usize;
    let sub_pos = la_pos + 2 + la_cnt * 2;
    let Some(sub_cnt) = be_u16_at(raw, sub_pos) else {
        return false;
    };
    if cov_idx >= sub_cnt {
        return false;
    }

    let mut back_cur = pos;
    for b in 0..bt_cnt {
        let Some(prev) = prev_unskipped_index(slots, back_cur, flags, gdef) else {
            return false;
        };
        let Some(c_rel) = be_u16_at(raw, off + 6 + b * 2) else {
            return false;
        };
        if coverage_index_inline(raw, off + (c_rel as usize), slots[prev].gid).is_none() {
            return false;
        }
        back_cur = prev;
    }

    let mut fwd_cur = pos;
    for l in 0..la_cnt {
        let Some(nxt) = next_unskipped_index(slots, fwd_cur, flags, gdef) else {
            return false;
        };
        let Some(c_rel) = be_u16_at(raw, la_pos + 2 + l * 2) else {
            return false;
        };
        if coverage_index_inline(raw, off + (c_rel as usize), slots[nxt].gid).is_none() {
            return false;
        }
        fwd_cur = nxt;
    }

    if let Some(dst) = be_u16_at(raw, sub_pos + 2 + (cov_idx as usize) * 2) {
        slots[pos].gid = dst;
        true
    } else {
        false
    }
}
