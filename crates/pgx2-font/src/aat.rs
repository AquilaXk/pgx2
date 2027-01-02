#![forbid(unsafe_code)]

use crate::sfnt::{be_i16_at, be_u16_at, be_u32_at, FontError, SfntTag};
use pgx2_contracts::SecurityBudget;

const MAX_AAT_SUBTABLES: usize = 64;
const MAX_AAT_CLASSES: usize = 4_096;
const MAX_AAT_STATE_STEPS: usize = 4_096;
const MAX_CONSECUTIVE_DONT_ADVANCE: usize = 16;
const MAX_KERN_STACK: usize = 8;
const MAX_MORX_CHAINS: usize = 16;
const MAX_MORX_OUTPUT_GLYPHS: usize = 8_192;
const MAX_KERX_FORMAT0_PAIRS: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KernPair {
    pub key: u32,
    pub value: i16,
}

#[derive(Debug, Clone)]
enum KernSubtable {
    Format0 {
        pairs: Vec<KernPair>,
    },
    Format1 {
        sub_raw: Vec<u8>,
        num_classes: usize,
        class_table_off: usize,
        state_array_off: usize,
        entry_table_off: usize,
        value_table_off: usize,
    },
    Format2 {
        sub_raw: Vec<u8>,
        left_table_off: usize,
        right_table_off: usize,
        array_off: usize,
    },
    Format3 {
        glyph_count: u16,
        kern_values: Vec<i16>,
        left_classes: Vec<u8>,
        right_classes: Vec<u8>,
        kern_indices: Vec<u8>,
        right_class_count: usize,
    },
}

impl KernSubtable {
    fn query(&self, left_gid: u16, right_gid: u16) -> Option<i16> {
        match self {
            KernSubtable::Format0 { pairs } => {
                let key = ((left_gid as u32) << 16) | (right_gid as u32);
                let idx = pairs.binary_search_by_key(&key, |p| p.key).ok()?;
                Some(pairs[idx].value)
            }
            KernSubtable::Format1 {
                sub_raw,
                num_classes,
                class_table_off,
                state_array_off,
                entry_table_off,
                value_table_off,
            } => {
                let pair = [left_gid, right_gid];
                let mut adj = [0i32; 2];
                apply_kern_format1_state_machine(
                    sub_raw,
                    *num_classes,
                    *class_table_off,
                    *state_array_off,
                    *entry_table_off,
                    *value_table_off,
                    &pair,
                    &mut adj,
                );
                let total = adj[0].saturating_add(adj[1]);
                if total != 0 {
                    Some(total.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
                } else {
                    None
                }
            }
            KernSubtable::Format2 {
                sub_raw,
                left_table_off,
                right_table_off,
                array_off,
            } => {
                let l_off = lookup_fmt2_class_offset(sub_raw, *left_table_off, left_gid)
                    .unwrap_or(*array_off);
                let r_off =
                    lookup_fmt2_class_offset(sub_raw, *right_table_off, right_gid).unwrap_or(0);
                let cell = l_off.checked_add(r_off)?;
                be_i16_at(sub_raw, cell)
            }
            KernSubtable::Format3 {
                glyph_count,
                kern_values,
                left_classes,
                right_classes,
                kern_indices,
                right_class_count,
            } => {
                if left_gid >= *glyph_count || right_gid >= *glyph_count {
                    return None;
                }
                let lc = *left_classes.get(left_gid as usize)? as usize;
                let rc = *right_classes.get(right_gid as usize)? as usize;
                let k_idx = *kern_indices.get(lc * (*right_class_count) + rc)? as usize;
                kern_values.get(k_idx).copied()
            }
        }
    }

    fn apply_slice(&self, gids: &[u16], adjustments: &mut [i32], is_override: bool) {
        if gids.len() < 2 || adjustments.len() < gids.len() {
            return;
        }
        match self {
            KernSubtable::Format1 {
                sub_raw,
                num_classes,
                class_table_off,
                state_array_off,
                entry_table_off,
                value_table_off,
            } => {
                let mut local = vec![0i32; gids.len()];
                apply_kern_format1_state_machine(
                    sub_raw,
                    *num_classes,
                    *class_table_off,
                    *state_array_off,
                    *entry_table_off,
                    *value_table_off,
                    gids,
                    &mut local,
                );
                for (dst, src) in adjustments.iter_mut().zip(local.iter()) {
                    if *src != 0 {
                        if is_override {
                            *dst = *src;
                        } else {
                            *dst = dst.saturating_add(*src);
                        }
                    }
                }
            }
            _ => {
                for i in 0..gids.len() - 1 {
                    if let Some(v) = self.query(gids[i], gids[i + 1]) {
                        if is_override {
                            adjustments[i] = v as i32;
                        } else {
                            adjustments[i] = adjustments[i].saturating_add(v as i32);
                        }
                    }
                }
            }
        }
    }
}

fn lookup_fmt2_class_offset(sub: &[u8], table_off: usize, gid: u16) -> Option<usize> {
    let first_glyph = be_u16_at(sub, table_off)?;
    let n_glyphs = be_u16_at(sub, table_off + 2)?;
    if gid < first_glyph || gid >= first_glyph.saturating_add(n_glyphs) {
        return None;
    }
    let idx = (gid - first_glyph) as usize;
    Some(be_u16_at(sub, table_off + 4 + idx * 2)? as usize)
}

#[allow(clippy::too_many_arguments)]
fn apply_kern_format1_state_machine(
    sub: &[u8],
    num_classes: usize,
    class_table_off: usize,
    state_array_off: usize,
    entry_table_off: usize,
    value_table_off: usize,
    gids: &[u16],
    adjustments: &mut [i32],
) {
    if num_classes < 4 || gids.is_empty() || adjustments.len() < gids.len() {
        return;
    }
    let first_glyph = be_u16_at(sub, class_table_off).unwrap_or(0);
    let n_glyphs = be_u16_at(sub, class_table_off + 2).unwrap_or(0);
    let mut state_row_off = state_array_off;
    let mut stack: Vec<usize> = Vec::with_capacity(MAX_KERN_STACK);
    let mut idx = 0usize;
    let max_steps = gids
        .len()
        .saturating_add(2)
        .saturating_mul(8)
        .min(MAX_AAT_STATE_STEPS);
    let mut steps = 0usize;
    let mut consecutive_no_adv = 0usize;

    while idx <= gids.len() && steps < max_steps {
        steps += 1;
        let is_eot = idx == gids.len();
        let class_id = if is_eot {
            0usize
        } else {
            let gid = gids[idx];
            if gid == 0xFFFF {
                2usize
            } else if gid >= first_glyph && gid < first_glyph.saturating_add(n_glyphs) {
                let c_pos = class_table_off + 4 + (gid - first_glyph) as usize;
                sub.get(c_pos).copied().unwrap_or(1) as usize
            } else {
                1usize
            }
        };
        if class_id >= num_classes {
            break;
        }
        let Some(state_cell) = state_row_off.checked_add(class_id) else {
            break;
        };
        let Some(&entry_idx) = sub.get(state_cell) else {
            break;
        };
        let Some(entry_pos) = entry_table_off.checked_add((entry_idx as usize) * 4) else {
            break;
        };
        let Some(next_state_off) = be_u16_at(sub, entry_pos).map(|v| v as usize) else {
            break;
        };
        let Some(flags) = be_u16_at(sub, entry_pos + 2) else {
            break;
        };

        if (flags & 0x8000) != 0 && !is_eot {
            if stack.len() >= MAX_KERN_STACK {
                stack.remove(0);
            }
            stack.push(idx);
        }

        let val_off = (flags & 0x3FFF) as usize;
        if val_off != 0 {
            let mut cur_val_off = if val_off >= value_table_off {
                val_off
            } else {
                value_table_off.saturating_add(val_off)
            };
            for _ in 0..MAX_KERN_STACK {
                let Some(raw_v) = be_i16_at(sub, cur_val_off) else {
                    break;
                };
                cur_val_off = cur_val_off.saturating_add(2);
                let is_last = (raw_v & 1) != 0;
                let kern_val = (raw_v & !1) as i32;
                if let Some(slot) = stack.pop() {
                    if slot < adjustments.len() {
                        adjustments[slot] = adjustments[slot].saturating_add(kern_val);
                    }
                } else {
                    break;
                }
                if is_last {
                    break;
                }
            }
        }

        if next_state_off < state_array_off || next_state_off >= sub.len() {
            break;
        }
        state_row_off = next_state_off;

        if is_eot {
            break;
        }
        if (flags & 0x4000) == 0 {
            idx += 1;
            consecutive_no_adv = 0;
        } else {
            consecutive_no_adv += 1;
            if consecutive_no_adv > MAX_CONSECUTIVE_DONT_ADVANCE {
                break;
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct KernTable {
    subtables: Vec<(bool, KernSubtable)>,
}

impl KernTable {
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 4 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::KERN,
                detail: "kern table under 4 bytes",
            });
        }
        let v16 = be_u16_at(raw, 0).unwrap_or(0);
        if v16 == 0 {
            Self::parse_microsoft_v0(raw)
        } else if be_u32_at(raw, 0) == Some(0x0001_0000) && raw.len() >= 8 {
            Self::parse_apple_v1(raw)
        } else {
            Ok(Self::default())
        }
    }

    /// Parses a `kern` table while enforcing `SecurityBudget` bounds.
    #[doc(hidden)]
    pub fn parse_with_budget(raw: &[u8], budget: &SecurityBudget) -> Result<Self, FontError> {
        budget.validate()?;
        budget.check_total_bytes(raw.len())?;
        Self::parse(raw)
    }

    fn parse_microsoft_v0(raw: &[u8]) -> Result<Self, FontError> {
        let n_tables = be_u16_at(raw, 2).unwrap_or(0) as usize;
        let mut pos = 4usize;
        let mut subtables = Vec::new();
        for _ in 0..n_tables.min(MAX_AAT_SUBTABLES) {
            if pos + 6 > raw.len() {
                break;
            }
            let mut length = be_u16_at(raw, pos + 2).unwrap_or(0) as usize;
            let coverage = be_u16_at(raw, pos + 4).unwrap_or(0);
            let format = (coverage >> 8) as u8;
            let horizontal = (coverage & 0x0001) != 0;
            let cross_stream = (coverage & 0x0004) != 0;
            let is_override = (coverage & 0x0008) != 0;

            if format == 0 && pos + 14 <= raw.len() {
                let n_pairs = be_u16_at(raw, pos + 6).unwrap_or(0) as usize;
                let expected = 14 + n_pairs * 6;
                if length < expected && pos + expected <= raw.len() {
                    length = expected;
                }
            }
            if length < 6 {
                break;
            }
            let end = pos.saturating_add(length).min(raw.len());
            if horizontal && !cross_stream {
                if let Some(st) = parse_kern_subtable_body(&raw[pos..end], 6, format) {
                    subtables.push((is_override, st));
                }
            }
            pos = end;
        }
        Ok(Self { subtables })
    }

    fn parse_apple_v1(raw: &[u8]) -> Result<Self, FontError> {
        let n_tables = be_u32_at(raw, 4).unwrap_or(0) as usize;
        let mut pos = 8usize;
        let mut subtables = Vec::new();
        for _ in 0..n_tables.min(MAX_AAT_SUBTABLES) {
            if pos + 8 > raw.len() {
                break;
            }
            let length = be_u32_at(raw, pos).unwrap_or(0) as usize;
            if length < 8 {
                break;
            }
            let coverage = be_u16_at(raw, pos + 4).unwrap_or(0);
            let vertical = (coverage & 0x8000) != 0;
            let cross_stream = (coverage & 0x4000) != 0;
            let variation = (coverage & 0x2000) != 0;
            let format = (coverage & 0x00FF) as u8;
            let end = pos.saturating_add(length).min(raw.len());

            if !vertical && !cross_stream && !variation {
                if let Some(st) = parse_kern_subtable_body(&raw[pos..end], 8, format) {
                    subtables.push((false, st));
                }
            }
            pos = end;
        }
        Ok(Self { subtables })
    }

    pub fn horizontal_kerning(&self, left_gid: u16, right_gid: u16) -> i16 {
        let mut total: i32 = 0;
        for (is_override, st) in &self.subtables {
            if let Some(v) = st.query(left_gid, right_gid) {
                if *is_override {
                    total = v as i32;
                } else {
                    total = total.saturating_add(v as i32);
                }
            }
        }
        total.clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }

    /// Applies all horizontal `kern` subtables (including Format 1 state-machine kerning) to a glyph sequence.
    #[doc(hidden)]
    pub fn apply_horizontal_kerning_slice(&self, gids: &[u16], adjustments: &mut [i32]) {
        for (is_override, st) in &self.subtables {
            st.apply_slice(gids, adjustments, *is_override);
        }
    }

    pub fn subtable_count(&self) -> usize {
        self.subtables.len()
    }
}

fn parse_kern_subtable_body(sub: &[u8], body_off: usize, format: u8) -> Option<KernSubtable> {
    match format {
        0 => {
            if body_off + 8 > sub.len() {
                return None;
            }
            let n_pairs = be_u16_at(sub, body_off)? as usize;
            let base = body_off + 8;
            let avail_pairs = ((sub.len().saturating_sub(base)) / 6).min(n_pairs);
            let mut pairs = Vec::with_capacity(avail_pairs);
            for i in 0..avail_pairs {
                let p = base + i * 6;
                let left = be_u16_at(sub, p)? as u32;
                let right = be_u16_at(sub, p + 2)? as u32;
                let value = be_i16_at(sub, p + 4)?;
                if value != 0 {
                    pairs.push(KernPair {
                        key: (left << 16) | right,
                        value,
                    });
                }
            }
            pairs.sort_by_key(|p| p.key);
            Some(KernSubtable::Format0 { pairs })
        }
        1 => {
            if body_off + 10 > sub.len() {
                return None;
            }
            let num_classes = be_u16_at(sub, body_off)? as usize;
            let class_table_off = be_u16_at(sub, body_off + 2)? as usize;
            let state_array_off = be_u16_at(sub, body_off + 4)? as usize;
            let entry_table_off = be_u16_at(sub, body_off + 6)? as usize;
            let value_table_off = be_u16_at(sub, body_off + 8)? as usize;
            if !(4..=MAX_AAT_CLASSES).contains(&num_classes)
                || class_table_off + 4 > sub.len()
                || state_array_off >= sub.len()
                || entry_table_off >= sub.len()
                || value_table_off > sub.len()
            {
                return None;
            }
            Some(KernSubtable::Format1 {
                sub_raw: sub.to_vec(),
                num_classes,
                class_table_off,
                state_array_off,
                entry_table_off,
                value_table_off,
            })
        }
        2 => {
            if body_off + 8 > sub.len() {
                return None;
            }
            let left_off = be_u16_at(sub, body_off + 2)? as usize;
            let right_off = be_u16_at(sub, body_off + 4)? as usize;
            let array_off = be_u16_at(sub, body_off + 6)? as usize;
            if left_off >= sub.len() || right_off >= sub.len() || array_off >= sub.len() {
                return None;
            }
            Some(KernSubtable::Format2 {
                sub_raw: sub.to_vec(),
                left_table_off: left_off,
                right_table_off: right_off,
                array_off,
            })
        }
        3 => {
            if body_off + 6 > sub.len() {
                return None;
            }
            let glyph_count = be_u16_at(sub, body_off)?;
            let kern_val_cnt = sub[body_off + 2] as usize;
            let left_cls_cnt = sub[body_off + 3] as usize;
            let right_cls_cnt = sub[body_off + 4] as usize;
            let gc = glyph_count as usize;

            let kv_base = body_off + 6;
            let lc_base = kv_base.checked_add(kern_val_cnt * 2)?;
            let rc_base = lc_base.checked_add(gc)?;
            let idx_base = rc_base.checked_add(gc)?;
            let idx_end = idx_base.checked_add(left_cls_cnt.checked_mul(right_cls_cnt)?)?;
            if idx_end > sub.len() {
                return None;
            }

            let mut kern_values = Vec::with_capacity(kern_val_cnt);
            for i in 0..kern_val_cnt {
                kern_values.push(be_i16_at(sub, kv_base + i * 2)?);
            }
            Some(KernSubtable::Format3 {
                glyph_count,
                kern_values,
                left_classes: sub[lc_base..rc_base].to_vec(),
                right_classes: sub[rc_base..idx_base].to_vec(),
                kern_indices: sub[idx_base..idx_end].to_vec(),
                right_class_count: right_cls_cnt,
            })
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
enum KerxSubtable {
    Format0 {
        backwards: bool,
        pairs: Vec<KernPair>,
    },
    Format1 {
        backwards: bool,
        body: Vec<u8>,
        num_classes: usize,
        class_table_off: usize,
        state_array_off: usize,
        entry_table_off: usize,
        value_table_off: usize,
    },
    Format2 {
        backwards: bool,
        body: Vec<u8>,
        left_class_off: usize,
        right_class_off: usize,
        array_off: usize,
    },
    Format6 {
        backwards: bool,
        body: Vec<u8>,
        values_are_long: bool,
        row_count: usize,
        col_count: usize,
        row_index_off: usize,
        col_index_off: usize,
        kern_array_off: usize,
        kern_vector_off: Option<usize>,
    },
}

/// Parsed AAT `kerx` extended kerning table supporting Formats 0, 1, 2, and 6.
#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct KerxTable {
    subtables: Vec<KerxSubtable>,
}

impl KerxTable {
    /// Parses an AAT `kerx` table bounded by `SecurityBudget`.
    pub fn parse(raw: &[u8], budget: &SecurityBudget) -> Result<Self, FontError> {
        budget.validate()?;
        budget.check_total_bytes(raw.len())?;
        if raw.len() < 8 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::KERX,
                detail: "kerx table under 8 bytes",
            });
        }
        let major = be_u16_at(raw, 0).unwrap_or(0);
        if !(2..=4).contains(&major) {
            return Err(FontError::UnsupportedTableVersion {
                tag: SfntTag::KERX,
                major,
                minor: be_u16_at(raw, 2).unwrap_or(0),
            });
        }
        let n_tables = be_u32_at(raw, 4).unwrap_or(0) as usize;
        if n_tables > MAX_AAT_SUBTABLES {
            return Err(FontError::CorruptTable {
                tag: SfntTag::KERX,
                detail: "kerx nTables exceeds safety cap",
            });
        }
        let mut pos = 8usize;
        let mut subtables = Vec::new();
        for _ in 0..n_tables {
            if pos.checked_add(12).is_none_or(|e| e > raw.len()) {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::KERX,
                    detail: "kerx subtable header truncated",
                });
            }
            let length = be_u32_at(raw, pos).unwrap_or(0) as usize;
            let coverage = be_u32_at(raw, pos + 4).unwrap_or(0);
            let tuple_count = be_u32_at(raw, pos + 8).unwrap_or(0);
            if length < 12 {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::KERX,
                    detail: "kerx subtable length under 12 bytes",
                });
            }
            let end = pos
                .checked_add(length)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::KERX,
                    detail: "kerx subtable length overflow",
                })?
                .min(raw.len());
            let vertical = (coverage & 0x8000_0000) != 0;
            let cross_stream = (coverage & 0x4000_0000) != 0;
            let variation = (coverage & 0x2000_0000) != 0;
            let backwards = (coverage & 0x1000_0000) != 0;
            let format = (coverage & 0x0000_00FF) as u8;

            if !vertical && !cross_stream && !variation {
                let body = &raw[pos + 12..end];
                if let Some(st) = parse_kerx_subtable_body(body, format, backwards, tuple_count) {
                    subtables.push(st);
                }
            }
            pos = end;
        }
        Ok(Self { subtables })
    }

    #[inline]
    pub fn subtable_count(&self) -> usize {
        self.subtables.len()
    }

    #[inline]
    pub fn has_subtables(&self) -> bool {
        !self.subtables.is_empty()
    }

    /// Queries horizontal pair kerning adjustment in design units for `(left_gid, right_gid)`.
    pub fn horizontal_kerning(&self, left_gid: u16, right_gid: u16) -> i16 {
        let mut total: i32 = 0;
        for st in &self.subtables {
            if let Some(v) = st.query_pair(left_gid, right_gid) {
                total = total.saturating_add(v as i32);
            }
        }
        total.clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }

    /// Applies all horizontal `kerx` subtables (including Format 1 contextual state tables) to a glyph slice.
    pub fn apply_horizontal_kerning_slice(&self, gids: &[u16], adjustments: &mut [i32]) {
        if gids.len() < 2 || adjustments.len() < gids.len() {
            return;
        }
        for st in &self.subtables {
            st.apply_slice(gids, adjustments);
        }
    }
}

fn parse_kerx_subtable_body(
    body: &[u8],
    format: u8,
    backwards: bool,
    tuple_count: u32,
) -> Option<KerxSubtable> {
    match format {
        0 => {
            if body.len() < 16 {
                return None;
            }
            let n_pairs = (be_u32_at(body, 0)? as usize).min(MAX_KERX_FORMAT0_PAIRS);
            let avail = ((body.len().saturating_sub(16)) / 6).min(n_pairs);
            let mut pairs = Vec::with_capacity(avail);
            for i in 0..avail {
                let p = 16 + i * 6;
                let left = be_u16_at(body, p)? as u32;
                let right = be_u16_at(body, p + 2)? as u32;
                let value = be_i16_at(body, p + 4)?;
                if value != 0 {
                    pairs.push(KernPair {
                        key: (left << 16) | right,
                        value,
                    });
                }
            }
            pairs.sort_by_key(|p| p.key);
            Some(KerxSubtable::Format0 { backwards, pairs })
        }
        1 => {
            if body.len() < 20 {
                return None;
            }
            let num_classes = be_u32_at(body, 0)? as usize;
            let class_table_off = be_u32_at(body, 4)? as usize;
            let state_array_off = be_u32_at(body, 8)? as usize;
            let entry_table_off = be_u32_at(body, 12)? as usize;
            let value_table_off = be_u32_at(body, 16)? as usize;
            if !(4..=MAX_AAT_CLASSES).contains(&num_classes)
                || class_table_off >= body.len()
                || state_array_off >= body.len()
                || entry_table_off >= body.len()
                || value_table_off > body.len()
            {
                return None;
            }
            Some(KerxSubtable::Format1 {
                backwards,
                body: body.to_vec(),
                num_classes,
                class_table_off,
                state_array_off,
                entry_table_off,
                value_table_off,
            })
        }
        2 => {
            if body.len() < 16 {
                return None;
            }
            let left_class_off = be_u32_at(body, 4)? as usize;
            let right_class_off = be_u32_at(body, 8)? as usize;
            let array_off = be_u32_at(body, 12)? as usize;
            if left_class_off >= body.len()
                || right_class_off >= body.len()
                || array_off >= body.len()
            {
                return None;
            }
            Some(KerxSubtable::Format2 {
                backwards,
                body: body.to_vec(),
                left_class_off,
                right_class_off,
                array_off,
            })
        }
        6 => {
            if body.len() < 24 {
                return None;
            }
            let flags = be_u32_at(body, 0)?;
            let row_count = be_u16_at(body, 4)? as usize;
            let col_count = be_u16_at(body, 6)? as usize;
            let row_index_off = be_u32_at(body, 8)? as usize;
            let col_index_off = be_u32_at(body, 12)? as usize;
            let kern_array_off = be_u32_at(body, 16)? as usize;
            let kern_vector_off = if tuple_count > 0 && body.len() >= 24 {
                let kv = be_u32_at(body, 20)? as usize;
                (kv < body.len()).then_some(kv)
            } else {
                None
            };
            if row_count == 0
                || col_count == 0
                || row_index_off >= body.len()
                || col_index_off >= body.len()
                || kern_array_off >= body.len()
            {
                return None;
            }
            Some(KerxSubtable::Format6 {
                backwards,
                body: body.to_vec(),
                values_are_long: (flags & 1) != 0,
                row_count,
                col_count,
                row_index_off,
                col_index_off,
                kern_array_off,
                kern_vector_off,
            })
        }
        _ => None,
    }
}

impl KerxSubtable {
    fn query_pair(&self, left_gid: u16, right_gid: u16) -> Option<i16> {
        match self {
            KerxSubtable::Format0 { pairs, .. } => {
                let key = ((left_gid as u32) << 16) | (right_gid as u32);
                let idx = pairs.binary_search_by_key(&key, |p| p.key).ok()?;
                Some(pairs[idx].value)
            }
            KerxSubtable::Format1 {
                backwards,
                body,
                num_classes,
                class_table_off,
                state_array_off,
                entry_table_off,
                value_table_off,
            } => {
                let pair = [left_gid, right_gid];
                let mut adj = [0i32; 2];
                apply_kerx_format1_state_machine(
                    body,
                    *num_classes,
                    *class_table_off,
                    *state_array_off,
                    *entry_table_off,
                    *value_table_off,
                    *backwards,
                    &pair,
                    &mut adj,
                );
                let total = adj[0].saturating_add(adj[1]);
                (total != 0).then_some(total.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
            }
            KerxSubtable::Format2 {
                body,
                left_class_off,
                right_class_off,
                array_off,
                ..
            } => {
                let l_off = aat_lookup_u16(body, *left_class_off, left_gid).unwrap_or(0) as usize;
                let r_off = aat_lookup_u16(body, *right_class_off, right_gid).unwrap_or(0) as usize;
                let cell = array_off.checked_add(l_off)?.checked_add(r_off)?;
                be_i16_at(body, cell)
            }
            KerxSubtable::Format6 {
                body,
                values_are_long,
                row_count,
                col_count,
                row_index_off,
                col_index_off,
                kern_array_off,
                kern_vector_off,
                ..
            } => {
                let max_cells = row_count.checked_mul(*col_count)?;
                let (row_val, col_val) = if *values_are_long {
                    let r = aat_lookup_u32(body, *row_index_off, left_gid).unwrap_or(0) as usize;
                    let c = aat_lookup_u32(body, *col_index_off, right_gid).unwrap_or(0) as usize;
                    (r, c)
                } else {
                    let r = aat_lookup_u16(body, *row_index_off, left_gid).unwrap_or(0) as usize;
                    let c = aat_lookup_u16(body, *col_index_off, right_gid).unwrap_or(0) as usize;
                    (r, c)
                };
                let cell_idx = row_val.checked_add(col_val)?;
                if cell_idx >= max_cells {
                    return None;
                }
                if let Some(kv_off) = kern_vector_off {
                    let vec_idx = if *values_are_long {
                        be_u32_at(body, kern_array_off.checked_add(cell_idx.checked_mul(4)?)?)?
                            as usize
                    } else {
                        be_u16_at(body, kern_array_off.checked_add(cell_idx.checked_mul(2)?)?)?
                            as usize
                    };
                    be_i16_at(body, kv_off.checked_add(vec_idx.checked_mul(2)?)?)
                } else if *values_are_long {
                    let raw_v =
                        be_u32_at(body, kern_array_off.checked_add(cell_idx.checked_mul(4)?)?)?
                            as i32;
                    Some(raw_v.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
                } else {
                    be_i16_at(body, kern_array_off.checked_add(cell_idx.checked_mul(2)?)?)
                }
            }
        }
    }

    fn apply_slice(&self, gids: &[u16], adjustments: &mut [i32]) {
        match self {
            KerxSubtable::Format1 {
                backwards,
                body,
                num_classes,
                class_table_off,
                state_array_off,
                entry_table_off,
                value_table_off,
            } => {
                apply_kerx_format1_state_machine(
                    body,
                    *num_classes,
                    *class_table_off,
                    *state_array_off,
                    *entry_table_off,
                    *value_table_off,
                    *backwards,
                    gids,
                    adjustments,
                );
            }
            KerxSubtable::Format0 { backwards, .. }
            | KerxSubtable::Format2 { backwards, .. }
            | KerxSubtable::Format6 { backwards, .. } => {
                if *backwards {
                    for i in (1..gids.len()).rev() {
                        if let Some(v) = self.query_pair(gids[i], gids[i - 1]) {
                            adjustments[i] = adjustments[i].saturating_add(v as i32);
                        }
                    }
                } else {
                    for i in 0..gids.len() - 1 {
                        if let Some(v) = self.query_pair(gids[i], gids[i + 1]) {
                            adjustments[i] = adjustments[i].saturating_add(v as i32);
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_kerx_format1_state_machine(
    body: &[u8],
    num_classes: usize,
    class_table_off: usize,
    state_array_off: usize,
    entry_table_off: usize,
    value_table_off: usize,
    backwards: bool,
    gids: &[u16],
    adjustments: &mut [i32],
) {
    if num_classes < 4 || gids.is_empty() || adjustments.len() < gids.len() {
        return;
    }
    let n = gids.len();
    let mut state: usize = 0;
    let mut stack: Vec<usize> = Vec::with_capacity(MAX_KERN_STACK);
    let mut pos = 0usize;
    let max_steps = n
        .saturating_add(2)
        .saturating_mul(8)
        .min(MAX_AAT_STATE_STEPS);
    let mut steps = 0usize;
    let mut consecutive_no_adv = 0usize;

    while pos <= n && steps < max_steps {
        steps += 1;
        let is_eot = pos == n;
        let glyph_idx = if is_eot {
            0
        } else if backwards {
            n - 1 - pos
        } else {
            pos
        };
        let class_id = if is_eot {
            0usize
        } else {
            let gid = gids[glyph_idx];
            if gid == 0xFFFF {
                2usize
            } else {
                aat_lookup_u16(body, class_table_off, gid)
                    .map(|c| c as usize)
                    .unwrap_or(1)
                    .min(num_classes - 1)
            }
        };

        let Some(state_cell) = state
            .checked_mul(num_classes)
            .and_then(|r| r.checked_add(class_id))
            .and_then(|i| i.checked_mul(2))
            .and_then(|o| state_array_off.checked_add(o))
        else {
            break;
        };
        let Some(entry_idx) = be_u16_at(body, state_cell).map(|e| e as usize) else {
            break;
        };
        let Some(entry_pos) = entry_table_off.checked_add(entry_idx.saturating_mul(6)) else {
            break;
        };
        if entry_pos.checked_add(6).is_none_or(|e| e > body.len()) {
            break;
        }
        let next_state = be_u16_at(body, entry_pos).unwrap_or(0) as usize;
        let flags = be_u16_at(body, entry_pos + 2).unwrap_or(0);
        let action_idx = be_u16_at(body, entry_pos + 4).unwrap_or(0xFFFF);

        if (flags & 0x8000) != 0 && !is_eot {
            if stack.len() >= MAX_KERN_STACK {
                stack.remove(0);
            }
            stack.push(glyph_idx);
        }

        if action_idx != 0xFFFF {
            let mut cur_idx = action_idx as usize;
            for _ in 0..MAX_KERN_STACK {
                let Some(val_pos) = value_table_off.checked_add(cur_idx.saturating_mul(2)) else {
                    break;
                };
                let Some(raw_u16) = be_u16_at(body, val_pos) else {
                    break;
                };
                if raw_u16 == 0xFFFF {
                    break;
                }
                let kern_val = (raw_u16 as i16) as i32;
                let Some(slot) = stack.pop() else {
                    break;
                };
                if slot < adjustments.len() {
                    adjustments[slot] = adjustments[slot].saturating_add(kern_val);
                }
                cur_idx = cur_idx.saturating_add(1);
            }
        }

        if (flags & 0x2000) != 0 {
            stack.clear();
        }

        state = next_state;
        if is_eot {
            break;
        }
        if (flags & 0x4000) == 0 {
            pos += 1;
            consecutive_no_adv = 0;
        } else {
            consecutive_no_adv += 1;
            if consecutive_no_adv > MAX_CONSECUTIVE_DONT_ADVANCE {
                break;
            }
        }
    }
}

#[derive(Debug, Clone)]
enum MorxSubtable {
    RearrangementState {
        descending: bool,
        raw: Vec<u8>,
        num_classes: usize,
        class_table_off: usize,
        state_array_off: usize,
        entry_table_off: usize,
    },
    ContextualState {
        descending: bool,
        raw: Vec<u8>,
        num_classes: usize,
        class_table_off: usize,
        state_array_off: usize,
        entry_table_off: usize,
        sub_tables_off: usize,
    },
    NonContextual {
        substitutions: Vec<(u16, u16)>,
    },
    LigatureState {
        descending: bool,
        raw: Vec<u8>,
        num_classes: usize,
        class_table_off: usize,
        state_array_off: usize,
        entry_table_off: usize,
        lig_action_off: usize,
        component_off: usize,
        ligature_off: usize,
    },
    InsertionState {
        descending: bool,
        raw: Vec<u8>,
        num_classes: usize,
        class_table_off: usize,
        state_array_off: usize,
        entry_table_off: usize,
        insertion_action_off: usize,
    },
}

#[derive(Debug, Clone, Default)]
pub struct MorxTable {
    subtables: Vec<MorxSubtable>,
}

impl MorxTable {
    pub fn parse(raw: &[u8], num_glyphs: u16) -> Result<Self, FontError> {
        Self::parse_inner(raw, num_glyphs)
    }

    /// Parses a `morx` table while enforcing `SecurityBudget` bounds.
    #[doc(hidden)]
    pub fn parse_with_budget(
        raw: &[u8],
        num_glyphs: u16,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        budget.check_total_bytes(raw.len())?;
        Self::parse_inner(raw, num_glyphs)
    }

    fn parse_inner(raw: &[u8], num_glyphs: u16) -> Result<Self, FontError> {
        if raw.len() < 12 {
            return Ok(Self::default());
        }
        let version = be_u16_at(raw, 0).unwrap_or(0);
        if version != 2 && version != 3 {
            return Ok(Self::default());
        }
        let n_chains = be_u32_at(raw, 4).unwrap_or(0) as usize;
        let mut chain_off = 8usize;
        let mut subtables = Vec::new();

        for _ in 0..n_chains.min(MAX_MORX_CHAINS) {
            if chain_off + 16 > raw.len() {
                break;
            }
            let default_flags = be_u32_at(raw, chain_off).unwrap_or(0);
            let chain_len = be_u32_at(raw, chain_off + 4).unwrap_or(0) as usize;
            let n_features = be_u32_at(raw, chain_off + 8).unwrap_or(0) as usize;
            let n_subtables = be_u32_at(raw, chain_off + 12).unwrap_or(0) as usize;
            if chain_len < 16 {
                break;
            }
            let chain_end = chain_off.saturating_add(chain_len).min(raw.len());
            let mut sub_off = match chain_off.checked_add(16 + n_features.saturating_mul(12)) {
                Some(o) if o <= chain_end => o,
                _ => break,
            };

            for _ in 0..n_subtables.min(MAX_AAT_SUBTABLES) {
                if sub_off + 12 > chain_end {
                    break;
                }
                let sub_len = be_u32_at(raw, sub_off).unwrap_or(0) as usize;
                if sub_len < 12 {
                    break;
                }
                let coverage = be_u32_at(raw, sub_off + 4).unwrap_or(0);
                let sub_feature_flags = be_u32_at(raw, sub_off + 8).unwrap_or(0);
                let sub_type = (coverage & 0x0000_00FF) as u8;
                let vertical_only = (coverage & 0x8000_0000) != 0 && (coverage & 0x2000_0000) == 0;
                let descending = (coverage & 0x4000_0000) != 0;
                let sub_end = sub_off.saturating_add(sub_len).min(chain_end);

                if !vertical_only && (sub_feature_flags & default_flags) != 0 {
                    let body = &raw[sub_off + 12..sub_end];
                    match sub_type {
                        0 => {
                            if let Some(st) = parse_morx_rearrangement_subtable(body, descending) {
                                subtables.push(st);
                            }
                        }
                        1 => {
                            if let Some(st) = parse_morx_contextual_subtable(body, descending) {
                                subtables.push(st);
                            }
                        }
                        2 => {
                            if let Some(lig) = parse_morx_ligature_subtable(body, descending) {
                                subtables.push(lig);
                            }
                        }
                        4 => {
                            if let Some(subs) = parse_aat_lookup_u16_pairs(body, 0, num_glyphs) {
                                if !subs.is_empty() {
                                    subtables.push(MorxSubtable::NonContextual {
                                        substitutions: subs,
                                    });
                                }
                            }
                        }
                        5 => {
                            if let Some(st) = parse_morx_insertion_subtable(body, descending) {
                                subtables.push(st);
                            }
                        }
                        _ => {}
                    }
                }
                sub_off = sub_end;
            }
            chain_off = chain_end;
        }

        Ok(Self { subtables })
    }

    pub fn subtable_count(&self) -> usize {
        self.subtables.len()
    }

    pub fn apply_default_substitutions(&self, glyphs: &mut Vec<(u16, u32, u16)>) {
        self.apply_default_substitutions_bounded(glyphs, MAX_AAT_STATE_STEPS);
    }

    /// Applies enabled `morx` subtables (Types 0, 1, 2, 4, 5) with an explicit per-pass transition step cap.
    #[doc(hidden)]
    pub fn apply_default_substitutions_bounded(
        &self,
        glyphs: &mut Vec<(u16, u32, u16)>,
        max_steps_cap: usize,
    ) {
        if self.subtables.is_empty() || glyphs.is_empty() || max_steps_cap == 0 {
            return;
        }
        let step_cap = max_steps_cap.min(MAX_AAT_STATE_STEPS);
        for st in &self.subtables {
            match st {
                MorxSubtable::RearrangementState {
                    descending,
                    raw,
                    num_classes,
                    class_table_off,
                    state_array_off,
                    entry_table_off,
                } => {
                    if *descending {
                        glyphs.reverse();
                    }
                    apply_morx_rearrangement_pass(
                        raw,
                        *num_classes,
                        *class_table_off,
                        *state_array_off,
                        *entry_table_off,
                        step_cap,
                        glyphs,
                    );
                    if *descending {
                        glyphs.reverse();
                    }
                }
                MorxSubtable::ContextualState {
                    descending,
                    raw,
                    num_classes,
                    class_table_off,
                    state_array_off,
                    entry_table_off,
                    sub_tables_off,
                } => {
                    if *descending {
                        glyphs.reverse();
                    }
                    apply_morx_contextual_pass(
                        raw,
                        *num_classes,
                        *class_table_off,
                        *state_array_off,
                        *entry_table_off,
                        *sub_tables_off,
                        step_cap,
                        glyphs,
                    );
                    if *descending {
                        glyphs.reverse();
                    }
                }
                MorxSubtable::NonContextual { substitutions } => {
                    for item in glyphs.iter_mut() {
                        if let Ok(idx) = substitutions.binary_search_by_key(&item.0, |p| p.0) {
                            item.0 = substitutions[idx].1;
                        }
                    }
                }
                MorxSubtable::LigatureState {
                    descending,
                    raw,
                    num_classes,
                    class_table_off,
                    state_array_off,
                    entry_table_off,
                    lig_action_off,
                    component_off,
                    ligature_off,
                } => {
                    if *descending {
                        glyphs.reverse();
                    }
                    apply_morx_ligature_pass(
                        raw,
                        *num_classes,
                        *class_table_off,
                        *state_array_off,
                        *entry_table_off,
                        *lig_action_off,
                        *component_off,
                        *ligature_off,
                        step_cap,
                        glyphs,
                    );
                    if *descending {
                        glyphs.reverse();
                    }
                }
                MorxSubtable::InsertionState {
                    descending,
                    raw,
                    num_classes,
                    class_table_off,
                    state_array_off,
                    entry_table_off,
                    insertion_action_off,
                } => {
                    if *descending {
                        glyphs.reverse();
                    }
                    apply_morx_insertion_pass(
                        raw,
                        *num_classes,
                        *class_table_off,
                        *state_array_off,
                        *entry_table_off,
                        *insertion_action_off,
                        step_cap,
                        glyphs,
                    );
                    if *descending {
                        glyphs.reverse();
                    }
                }
            }
        }
    }
}

fn parse_morx_rearrangement_subtable(body: &[u8], descending: bool) -> Option<MorxSubtable> {
    if body.len() < 16 {
        return None;
    }
    let num_classes = be_u32_at(body, 0)? as usize;
    let class_table_off = be_u32_at(body, 4)? as usize;
    let state_array_off = be_u32_at(body, 8)? as usize;
    let entry_table_off = be_u32_at(body, 12)? as usize;
    if !(4..=MAX_AAT_CLASSES).contains(&num_classes)
        || class_table_off >= body.len()
        || state_array_off >= body.len()
        || entry_table_off >= body.len()
    {
        return None;
    }
    Some(MorxSubtable::RearrangementState {
        descending,
        raw: body.to_vec(),
        num_classes,
        class_table_off,
        state_array_off,
        entry_table_off,
    })
}

fn parse_morx_contextual_subtable(body: &[u8], descending: bool) -> Option<MorxSubtable> {
    if body.len() < 20 {
        return None;
    }
    let num_classes = be_u32_at(body, 0)? as usize;
    let class_table_off = be_u32_at(body, 4)? as usize;
    let state_array_off = be_u32_at(body, 8)? as usize;
    let entry_table_off = be_u32_at(body, 12)? as usize;
    let sub_tables_off = be_u32_at(body, 16)? as usize;
    if !(4..=MAX_AAT_CLASSES).contains(&num_classes)
        || class_table_off >= body.len()
        || state_array_off >= body.len()
        || entry_table_off >= body.len()
        || sub_tables_off >= body.len()
    {
        return None;
    }
    Some(MorxSubtable::ContextualState {
        descending,
        raw: body.to_vec(),
        num_classes,
        class_table_off,
        state_array_off,
        entry_table_off,
        sub_tables_off,
    })
}

fn parse_morx_ligature_subtable(body: &[u8], descending: bool) -> Option<MorxSubtable> {
    if body.len() < 28 {
        return None;
    }
    let num_classes = be_u32_at(body, 0)? as usize;
    let class_table_off = be_u32_at(body, 4)? as usize;
    let state_array_off = be_u32_at(body, 8)? as usize;
    let entry_table_off = be_u32_at(body, 12)? as usize;
    let lig_action_off = be_u32_at(body, 16)? as usize;
    let component_off = be_u32_at(body, 20)? as usize;
    let ligature_off = be_u32_at(body, 24)? as usize;

    if !(4..=MAX_AAT_CLASSES).contains(&num_classes)
        || class_table_off >= body.len()
        || state_array_off >= body.len()
        || entry_table_off >= body.len()
        || lig_action_off >= body.len()
        || component_off >= body.len()
        || ligature_off >= body.len()
    {
        return None;
    }
    Some(MorxSubtable::LigatureState {
        descending,
        raw: body.to_vec(),
        num_classes,
        class_table_off,
        state_array_off,
        entry_table_off,
        lig_action_off,
        component_off,
        ligature_off,
    })
}

fn parse_morx_insertion_subtable(body: &[u8], descending: bool) -> Option<MorxSubtable> {
    if body.len() < 20 {
        return None;
    }
    let num_classes = be_u32_at(body, 0)? as usize;
    let class_table_off = be_u32_at(body, 4)? as usize;
    let state_array_off = be_u32_at(body, 8)? as usize;
    let entry_table_off = be_u32_at(body, 12)? as usize;
    let insertion_action_off = be_u32_at(body, 16)? as usize;
    if !(4..=MAX_AAT_CLASSES).contains(&num_classes)
        || class_table_off >= body.len()
        || state_array_off >= body.len()
        || entry_table_off >= body.len()
        || insertion_action_off >= body.len()
    {
        return None;
    }
    Some(MorxSubtable::InsertionState {
        descending,
        raw: body.to_vec(),
        num_classes,
        class_table_off,
        state_array_off,
        entry_table_off,
        insertion_action_off,
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_morx_rearrangement_pass(
    raw: &[u8],
    num_classes: usize,
    class_table_off: usize,
    state_array_off: usize,
    entry_table_off: usize,
    step_cap: usize,
    glyphs: &mut [(u16, u32, u16)],
) {
    let mut state: usize = 0;
    let mut mark_first: Option<usize> = None;
    let mut mark_last: Option<usize> = None;
    let mut idx = 0usize;
    let max_steps = glyphs
        .len()
        .saturating_add(2)
        .saturating_mul(8)
        .min(step_cap);
    let mut steps = 0usize;
    let mut consecutive_no_adv = 0usize;

    while idx <= glyphs.len() && steps < max_steps {
        steps += 1;
        let is_eot = idx == glyphs.len();
        let class_id = if is_eot {
            0usize
        } else {
            let gid = glyphs[idx].0;
            if gid == 0xFFFF {
                2usize
            } else {
                aat_lookup_u16(raw, class_table_off, gid)
                    .map(|c| c as usize)
                    .unwrap_or(1)
                    .min(num_classes - 1)
            }
        };

        let Some(state_cell) = state
            .checked_mul(num_classes)
            .and_then(|r| r.checked_add(class_id))
            .and_then(|i| i.checked_mul(2))
            .and_then(|o| state_array_off.checked_add(o))
        else {
            break;
        };
        let Some(entry_idx) = be_u16_at(raw, state_cell).map(|e| e as usize) else {
            break;
        };
        let Some(entry_pos) = entry_table_off.checked_add(entry_idx.saturating_mul(4)) else {
            break;
        };
        if entry_pos.checked_add(4).is_none_or(|e| e > raw.len()) {
            break;
        }
        let next_state = be_u16_at(raw, entry_pos).unwrap_or(0) as usize;
        let flags = be_u16_at(raw, entry_pos + 2).unwrap_or(0);

        if (flags & 0x8000) != 0 && !is_eot {
            mark_first = Some(idx);
        }
        if (flags & 0x2000) != 0 && !is_eot {
            mark_last = Some(idx);
        }

        let verb = (flags & 0x000F) as u8;
        if verb != 0 {
            if let (Some(f), Some(l)) = (mark_first, mark_last) {
                if f <= l && l < glyphs.len() {
                    apply_rearrangement_verb(&mut glyphs[f..=l], verb);
                }
            }
        }

        state = next_state;
        if is_eot {
            break;
        }
        if (flags & 0x4000) == 0 {
            idx += 1;
            consecutive_no_adv = 0;
        } else {
            consecutive_no_adv += 1;
            if consecutive_no_adv > MAX_CONSECUTIVE_DONT_ADVANCE {
                break;
            }
        }
    }
}

fn apply_rearrangement_verb(slice: &mut [(u16, u32, u16)], verb: u8) {
    let n = slice.len();
    match verb {
        1 if n >= 2 => {
            slice.rotate_left(1);
        }
        2 if n >= 2 => {
            slice.rotate_right(1);
        }
        3 if n >= 2 => {
            slice.swap(0, n - 1);
        }
        4 if n >= 3 => {
            slice.rotate_left(2);
        }
        5 if n >= 3 => {
            slice.swap(0, 1);
            slice.rotate_left(2);
        }
        6 if n >= 3 => {
            slice.rotate_right(2);
        }
        7 if n >= 3 => {
            slice.swap(n - 2, n - 1);
            slice.rotate_right(2);
        }
        8 if n >= 4 => {
            let a = slice[0];
            let c = slice[n - 2];
            let d = slice[n - 1];
            slice.copy_within(1..n - 2, 2);
            slice[0] = c;
            slice[1] = d;
            slice[n - 1] = a;
        }
        9 if n >= 4 => {
            let a = slice[0];
            let c = slice[n - 2];
            let d = slice[n - 1];
            slice.copy_within(1..n - 2, 2);
            slice[0] = d;
            slice[1] = c;
            slice[n - 1] = a;
        }
        10 if n >= 4 => {
            let a = slice[0];
            let b = slice[1];
            let d = slice[n - 1];
            slice.copy_within(2..n - 1, 1);
            slice[0] = d;
            slice[n - 2] = a;
            slice[n - 1] = b;
        }
        11 if n >= 4 => {
            let a = slice[0];
            let b = slice[1];
            let d = slice[n - 1];
            slice.copy_within(2..n - 1, 1);
            slice[0] = d;
            slice[n - 2] = b;
            slice[n - 1] = a;
        }
        12 if n >= 4 => {
            let a = slice[0];
            let b = slice[1];
            let c = slice[n - 2];
            let d = slice[n - 1];
            slice[0] = c;
            slice[1] = d;
            slice[n - 2] = a;
            slice[n - 1] = b;
        }
        13 if n >= 4 => {
            let a = slice[0];
            let b = slice[1];
            let c = slice[n - 2];
            let d = slice[n - 1];
            slice[0] = c;
            slice[1] = d;
            slice[n - 2] = b;
            slice[n - 1] = a;
        }
        14 if n >= 4 => {
            let a = slice[0];
            let b = slice[1];
            let c = slice[n - 2];
            let d = slice[n - 1];
            slice[0] = d;
            slice[1] = c;
            slice[n - 2] = a;
            slice[n - 1] = b;
        }
        15 if n >= 4 => {
            let a = slice[0];
            let b = slice[1];
            let c = slice[n - 2];
            let d = slice[n - 1];
            slice[0] = d;
            slice[1] = c;
            slice[n - 2] = b;
            slice[n - 1] = a;
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_morx_contextual_pass(
    raw: &[u8],
    num_classes: usize,
    class_table_off: usize,
    state_array_off: usize,
    entry_table_off: usize,
    sub_tables_off: usize,
    step_cap: usize,
    glyphs: &mut Vec<(u16, u32, u16)>,
) {
    let mut state: usize = 0;
    let mut mark_idx: Option<usize> = None;
    let mut idx = 0usize;
    let max_steps = glyphs
        .len()
        .saturating_add(2)
        .saturating_mul(8)
        .min(step_cap);
    let mut steps = 0usize;
    let mut consecutive_no_adv = 0usize;

    while idx <= glyphs.len() && steps < max_steps {
        steps += 1;
        let is_eot = idx == glyphs.len();
        let class_id = if is_eot {
            0usize
        } else {
            let gid = glyphs[idx].0;
            if gid == 0xFFFF {
                2usize
            } else {
                aat_lookup_u16(raw, class_table_off, gid)
                    .map(|c| c as usize)
                    .unwrap_or(1)
                    .min(num_classes - 1)
            }
        };

        let Some(state_cell) = state
            .checked_mul(num_classes)
            .and_then(|r| r.checked_add(class_id))
            .and_then(|i| i.checked_mul(2))
            .and_then(|o| state_array_off.checked_add(o))
        else {
            break;
        };
        let Some(entry_idx) = be_u16_at(raw, state_cell).map(|e| e as usize) else {
            break;
        };
        let Some(entry_pos) = entry_table_off.checked_add(entry_idx.saturating_mul(8)) else {
            break;
        };
        if entry_pos.checked_add(8).is_none_or(|e| e > raw.len()) {
            break;
        }
        let next_state = be_u16_at(raw, entry_pos).unwrap_or(0) as usize;
        let flags = be_u16_at(raw, entry_pos + 2).unwrap_or(0);
        let mark_subst_idx = be_u16_at(raw, entry_pos + 4).unwrap_or(0xFFFF);
        let curr_subst_idx = be_u16_at(raw, entry_pos + 6).unwrap_or(0xFFFF);

        if mark_subst_idx != 0xFFFF {
            if let Some(m) = mark_idx {
                if m < glyphs.len() && glyphs[m].0 != 0xFFFF {
                    if let Some(new_gid) = lookup_morx_contextual_subst(
                        raw,
                        sub_tables_off,
                        mark_subst_idx,
                        glyphs[m].0,
                    ) {
                        glyphs[m].0 = new_gid;
                    }
                }
            }
        }
        if curr_subst_idx != 0xFFFF && !is_eot && glyphs[idx].0 != 0xFFFF {
            if let Some(new_gid) =
                lookup_morx_contextual_subst(raw, sub_tables_off, curr_subst_idx, glyphs[idx].0)
            {
                glyphs[idx].0 = new_gid;
            }
        }
        if (flags & 0x8000) != 0 && !is_eot {
            mark_idx = Some(idx);
        }

        state = next_state;
        if is_eot {
            break;
        }
        if (flags & 0x4000) == 0 {
            idx += 1;
            consecutive_no_adv = 0;
        } else {
            consecutive_no_adv += 1;
            if consecutive_no_adv > MAX_CONSECUTIVE_DONT_ADVANCE {
                break;
            }
        }
    }

    glyphs.retain(|g| g.0 != 0xFFFF);
}

fn lookup_morx_contextual_subst(
    raw: &[u8],
    sub_tables_off: usize,
    table_idx: u16,
    gid: u16,
) -> Option<u16> {
    let off_pos = sub_tables_off.checked_add((table_idx as usize).checked_mul(4)?)?;
    let rel_off = be_u32_at(raw, off_pos)? as usize;
    let abs_off = sub_tables_off.checked_add(rel_off)?;
    aat_lookup_u16(raw, abs_off, gid)
}

#[allow(clippy::too_many_arguments)]
fn apply_morx_ligature_pass(
    raw: &[u8],
    num_classes: usize,
    class_table_off: usize,
    state_array_off: usize,
    entry_table_off: usize,
    lig_action_off: usize,
    component_off: usize,
    ligature_off: usize,
    step_cap: usize,
    glyphs: &mut Vec<(u16, u32, u16)>,
) {
    let mut state: usize = 0;
    let mut stack: Vec<usize> = Vec::with_capacity(16);
    let mut idx = 0usize;
    let max_steps = glyphs
        .len()
        .saturating_add(2)
        .saturating_mul(8)
        .min(step_cap);
    let mut steps = 0usize;
    let mut consecutive_no_adv = 0usize;

    while idx <= glyphs.len() && steps < max_steps {
        steps += 1;
        let is_eot = idx == glyphs.len();
        let class_id = if is_eot {
            0usize
        } else {
            let gid = glyphs[idx].0;
            if gid == 0xFFFF {
                idx += 1;
                continue;
            }
            aat_lookup_u16(raw, class_table_off, gid)
                .map(|c| c as usize)
                .unwrap_or(1)
                .min(num_classes - 1)
        };
        let Some(state_cell) = state
            .checked_mul(num_classes)
            .and_then(|r| r.checked_add(class_id))
            .and_then(|i| i.checked_mul(2))
            .and_then(|o| state_array_off.checked_add(o))
        else {
            break;
        };
        let entry_idx = match be_u16_at(raw, state_cell) {
            Some(e) => e as usize,
            None => break,
        };
        let Some(entry_pos) = entry_table_off.checked_add(entry_idx.saturating_mul(6)) else {
            break;
        };
        if entry_pos.checked_add(6).is_none_or(|e| e > raw.len()) {
            break;
        }
        let next_state = be_u16_at(raw, entry_pos).unwrap_or(0) as usize;
        let flags = be_u16_at(raw, entry_pos + 2).unwrap_or(0);
        let lig_action_idx = be_u16_at(raw, entry_pos + 4).unwrap_or(0) as usize;

        if (flags & 0x8000) != 0 && !is_eot {
            if stack.len() >= 16 {
                stack.remove(0);
            }
            stack.push(idx);
        }

        if (flags & 0x2000) != 0 {
            let mut comp_sum: i64 = 0;
            let mut consumed_indices: Vec<usize> = Vec::new();
            for action_cursor in (lig_action_idx..).take(16) {
                let Some(act_off) = lig_action_off.checked_add(action_cursor.saturating_mul(4))
                else {
                    break;
                };
                let action = match be_u32_at(raw, act_off) {
                    Some(a) => a,
                    None => break,
                };
                let is_last = (action & 0x8000_0000) != 0;
                let is_store = (action & 0x4000_0000) != 0;
                let raw_off = (action & 0x3FFF_FFFF) as i32;
                let signed_off = if (raw_off & 0x2000_0000) != 0 {
                    raw_off | !0x3FFF_FFFF
                } else {
                    raw_off
                };

                let Some(g_slot) = stack.pop() else {
                    break;
                };
                if g_slot >= glyphs.len() {
                    break;
                }
                let comp_idx = (glyphs[g_slot].0 as i64) + (signed_off as i64);
                if comp_idx >= 0 {
                    if let Some(c_pos) =
                        component_off.checked_add((comp_idx as usize).saturating_mul(2))
                    {
                        if let Some(cv) = be_u16_at(raw, c_pos) {
                            comp_sum += cv as i64;
                        }
                    }
                }
                consumed_indices.push(g_slot);

                if is_store || is_last {
                    if comp_sum >= 0 {
                        if let Some(lig_pos) =
                            ligature_off.checked_add((comp_sum as usize).saturating_mul(2))
                        {
                            if let Some(lig_gid) = be_u16_at(raw, lig_pos) {
                                if let Some(&head_slot) = consumed_indices.last() {
                                    let total_u16: u16 = consumed_indices
                                        .iter()
                                        .map(|&s| glyphs[s].2)
                                        .fold(0u16, |a, b| a.saturating_add(b));
                                    let min_cluster = consumed_indices
                                        .iter()
                                        .map(|&s| glyphs[s].1)
                                        .min()
                                        .unwrap_or(glyphs[head_slot].1);
                                    glyphs[head_slot] = (lig_gid, min_cluster, total_u16);
                                    for &del_slot in &consumed_indices {
                                        if del_slot != head_slot {
                                            glyphs[del_slot].0 = 0xFFFF;
                                        }
                                    }
                                    stack.push(head_slot);
                                }
                            }
                        }
                    }
                    consumed_indices.clear();
                    comp_sum = 0;
                }
                if is_last {
                    break;
                }
            }
        }

        state = next_state;
        if is_eot {
            break;
        }
        if (flags & 0x4000) == 0 {
            idx += 1;
            consecutive_no_adv = 0;
        } else {
            consecutive_no_adv += 1;
            if consecutive_no_adv > MAX_CONSECUTIVE_DONT_ADVANCE {
                break;
            }
        }
    }

    glyphs.retain(|g| g.0 != 0xFFFF);
}

#[allow(clippy::too_many_arguments)]
fn apply_morx_insertion_pass(
    raw: &[u8],
    num_classes: usize,
    class_table_off: usize,
    state_array_off: usize,
    entry_table_off: usize,
    insertion_action_off: usize,
    step_cap: usize,
    glyphs: &mut Vec<(u16, u32, u16)>,
) {
    let max_output = glyphs
        .len()
        .saturating_mul(4)
        .saturating_add(64)
        .min(MAX_MORX_OUTPUT_GLYPHS);
    let mut state: usize = 0;
    let mut mark_idx: Option<usize> = None;
    let mut idx = 0usize;
    let max_steps = glyphs
        .len()
        .saturating_add(2)
        .saturating_mul(8)
        .min(step_cap);
    let mut steps = 0usize;
    let mut consecutive_no_adv = 0usize;

    while idx <= glyphs.len() && steps < max_steps && glyphs.len() < max_output {
        steps += 1;
        let is_eot = idx == glyphs.len();
        let class_id = if is_eot {
            0usize
        } else {
            let gid = glyphs[idx].0;
            if gid == 0xFFFF {
                2usize
            } else {
                aat_lookup_u16(raw, class_table_off, gid)
                    .map(|c| c as usize)
                    .unwrap_or(1)
                    .min(num_classes - 1)
            }
        };

        let Some(state_cell) = state
            .checked_mul(num_classes)
            .and_then(|r| r.checked_add(class_id))
            .and_then(|i| i.checked_mul(2))
            .and_then(|o| state_array_off.checked_add(o))
        else {
            break;
        };
        let Some(entry_idx) = be_u16_at(raw, state_cell).map(|e| e as usize) else {
            break;
        };
        let Some(entry_pos) = entry_table_off.checked_add(entry_idx.saturating_mul(8)) else {
            break;
        };
        if entry_pos.checked_add(8).is_none_or(|e| e > raw.len()) {
            break;
        }
        let next_state = be_u16_at(raw, entry_pos).unwrap_or(0) as usize;
        let flags = be_u16_at(raw, entry_pos + 2).unwrap_or(0);
        let curr_insert_idx = be_u16_at(raw, entry_pos + 4).unwrap_or(0xFFFF);
        let mark_insert_idx = be_u16_at(raw, entry_pos + 6).unwrap_or(0xFFFF);

        let curr_count = ((flags >> 5) & 0x1F) as usize;
        let mark_count = (flags & 0x1F) as usize;
        let curr_before = (flags & 0x0800) != 0;
        let mark_before = (flags & 0x0400) != 0;

        if mark_insert_idx != 0xFFFF && mark_count > 0 {
            if let Some(m) = mark_idx {
                if m < glyphs.len() {
                    let cluster = glyphs[m].1;
                    let inserted = read_insertion_glyphs(
                        raw,
                        insertion_action_off,
                        mark_insert_idx as usize,
                        mark_count.min(max_output.saturating_sub(glyphs.len())),
                        cluster,
                    );
                    if !inserted.is_empty() {
                        let insert_pos = if mark_before { m } else { m + 1 };
                        let delta = inserted.len();
                        glyphs.splice(insert_pos..insert_pos, inserted);
                        if insert_pos <= idx {
                            idx = idx.saturating_add(delta);
                        }
                        if mark_before {
                            mark_idx = Some(m.saturating_add(delta));
                        }
                    }
                }
            }
        }

        if curr_insert_idx != 0xFFFF && curr_count > 0 && !is_eot && idx < glyphs.len() {
            let cluster = glyphs[idx].1;
            let inserted = read_insertion_glyphs(
                raw,
                insertion_action_off,
                curr_insert_idx as usize,
                curr_count.min(max_output.saturating_sub(glyphs.len())),
                cluster,
            );
            if !inserted.is_empty() {
                let insert_pos = if curr_before { idx } else { idx + 1 };
                let delta = inserted.len();
                glyphs.splice(insert_pos..insert_pos, inserted);
                if curr_before {
                    idx = idx.saturating_add(delta);
                }
            }
        }

        if (flags & 0x8000) != 0 && !is_eot && idx < glyphs.len() {
            mark_idx = Some(idx);
        }

        state = next_state;
        if is_eot {
            break;
        }
        if (flags & 0x4000) == 0 {
            idx += 1;
            consecutive_no_adv = 0;
        } else {
            consecutive_no_adv += 1;
            if consecutive_no_adv > MAX_CONSECUTIVE_DONT_ADVANCE {
                break;
            }
        }
    }
}

fn read_insertion_glyphs(
    raw: &[u8],
    insertion_action_off: usize,
    start_idx: usize,
    count: usize,
    cluster: u32,
) -> Vec<(u16, u32, u16)> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let Some(pos) =
            insertion_action_off.checked_add(start_idx.saturating_add(i).saturating_mul(2))
        else {
            break;
        };
        let Some(gid) = be_u16_at(raw, pos) else {
            break;
        };
        if gid != 0xFFFF {
            out.push((gid, cluster, 0));
        }
    }
    out
}

fn aat_lookup_u16(raw: &[u8], off: usize, gid: u16) -> Option<u16> {
    let format = be_u16_at(raw, off)?;
    match format {
        0 => be_u16_at(raw, off.checked_add(2)?.checked_add((gid as usize) * 2)?),
        2 => {
            let unit_size = be_u16_at(raw, off + 2)? as usize;
            let n_units = be_u16_at(raw, off + 4)? as usize;
            if unit_size < 6 {
                return None;
            }
            let base = off.checked_add(12)?;
            let mut lo = 0usize;
            let mut hi = n_units;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let p = base.checked_add(mid.checked_mul(unit_size)?)?;
                let last_g = be_u16_at(raw, p)?;
                let first_g = be_u16_at(raw, p + 2)?;
                if (last_g == 0xFFFF && first_g == 0xFFFF) || gid < first_g {
                    hi = mid;
                } else if gid > last_g {
                    lo = mid + 1;
                } else {
                    return be_u16_at(raw, p + 4);
                }
            }
            None
        }
        4 => {
            let unit_size = be_u16_at(raw, off + 2)? as usize;
            let n_units = be_u16_at(raw, off + 4)? as usize;
            if unit_size < 6 {
                return None;
            }
            let base = off.checked_add(12)?;
            for i in 0..n_units.min(16_384) {
                let p = base.checked_add(i.checked_mul(unit_size)?)?;
                let last_g = be_u16_at(raw, p)?;
                let first_g = be_u16_at(raw, p + 2)?;
                if first_g == 0xFFFF && last_g == 0xFFFF {
                    break;
                }
                if gid >= first_g && gid <= last_g {
                    let val_off = be_u16_at(raw, p + 4)? as usize;
                    return be_u16_at(
                        raw,
                        off.checked_add(val_off)?
                            .checked_add(((gid - first_g) as usize) * 2)?,
                    );
                }
            }
            None
        }
        6 => {
            let unit_size = be_u16_at(raw, off + 2)? as usize;
            let n_units = be_u16_at(raw, off + 4)? as usize;
            if unit_size < 4 {
                return None;
            }
            let base = off.checked_add(12)?;
            let mut lo = 0usize;
            let mut hi = n_units;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let p = base.checked_add(mid.checked_mul(unit_size)?)?;
                let g = be_u16_at(raw, p)?;
                if g == 0xFFFF || gid < g {
                    hi = mid;
                } else if gid > g {
                    lo = mid + 1;
                } else {
                    return be_u16_at(raw, p + 2);
                }
            }
            None
        }
        8 => {
            let first_g = be_u16_at(raw, off + 2)?;
            let count = be_u16_at(raw, off + 4)?;
            if gid < first_g || gid >= first_g.saturating_add(count) {
                return None;
            }
            be_u16_at(
                raw,
                off.checked_add(6)?
                    .checked_add(((gid - first_g) as usize) * 2)?,
            )
        }
        10 => {
            let value_size = be_u16_at(raw, off + 2)? as usize;
            let first_g = be_u16_at(raw, off + 4)?;
            let count = be_u16_at(raw, off + 6)?;
            if gid < first_g || gid >= first_g.saturating_add(count) {
                return None;
            }
            let idx = (gid - first_g) as usize;
            let pos = off
                .checked_add(8)?
                .checked_add(idx.checked_mul(value_size)?)?;
            match value_size {
                1 => raw.get(pos).map(|&b| b as u16),
                2 => be_u16_at(raw, pos),
                _ => None,
            }
        }
        _ => None,
    }
}

fn aat_lookup_u32(raw: &[u8], off: usize, gid: u16) -> Option<u32> {
    let format = be_u16_at(raw, off)?;
    match format {
        0 => be_u32_at(raw, off.checked_add(2)?.checked_add((gid as usize) * 4)?),
        2 => {
            let unit_size = be_u16_at(raw, off + 2)? as usize;
            let n_units = be_u16_at(raw, off + 4)? as usize;
            if unit_size < 8 {
                return None;
            }
            let base = off.checked_add(12)?;
            let mut lo = 0usize;
            let mut hi = n_units;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let p = base.checked_add(mid.checked_mul(unit_size)?)?;
                let last_g = be_u16_at(raw, p)?;
                let first_g = be_u16_at(raw, p + 2)?;
                if (last_g == 0xFFFF && first_g == 0xFFFF) || gid < first_g {
                    hi = mid;
                } else if gid > last_g {
                    lo = mid + 1;
                } else {
                    return be_u32_at(raw, p + 4);
                }
            }
            None
        }
        6 => {
            let unit_size = be_u16_at(raw, off + 2)? as usize;
            let n_units = be_u16_at(raw, off + 4)? as usize;
            if unit_size < 6 {
                return None;
            }
            let base = off.checked_add(12)?;
            let mut lo = 0usize;
            let mut hi = n_units;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let p = base.checked_add(mid.checked_mul(unit_size)?)?;
                let g = be_u16_at(raw, p)?;
                if g == 0xFFFF || gid < g {
                    hi = mid;
                } else if gid > g {
                    lo = mid + 1;
                } else {
                    return be_u32_at(raw, p + 2);
                }
            }
            None
        }
        8 => {
            let first_g = be_u16_at(raw, off + 2)?;
            let count = be_u16_at(raw, off + 4)?;
            if gid < first_g || gid >= first_g.saturating_add(count) {
                return None;
            }
            be_u32_at(
                raw,
                off.checked_add(6)?
                    .checked_add(((gid - first_g) as usize) * 4)?,
            )
        }
        10 => {
            let value_size = be_u16_at(raw, off + 2)? as usize;
            let first_g = be_u16_at(raw, off + 4)?;
            let count = be_u16_at(raw, off + 6)?;
            if gid < first_g || gid >= first_g.saturating_add(count) {
                return None;
            }
            let idx = (gid - first_g) as usize;
            let pos = off
                .checked_add(8)?
                .checked_add(idx.checked_mul(value_size)?)?;
            match value_size {
                1 => raw.get(pos).map(|&b| b as u32),
                2 => be_u16_at(raw, pos).map(|v| v as u32),
                4 => be_u32_at(raw, pos),
                _ => None,
            }
        }
        _ => None,
    }
}

fn parse_aat_lookup_u16_pairs(raw: &[u8], off: usize, num_glyphs: u16) -> Option<Vec<(u16, u16)>> {
    let format = be_u16_at(raw, off)?;
    let mut pairs = Vec::new();
    match format {
        0 => {
            let max_g = ((raw.len().saturating_sub(off + 2)) / 2).min(num_glyphs as usize);
            for g in 0..max_g {
                let dst = be_u16_at(raw, off + 2 + g * 2)?;
                if dst != (g as u16) && dst != 0xFFFF {
                    pairs.push((g as u16, dst));
                }
            }
        }
        2 | 4 | 6 | 8 | 10 => {
            for g in 0..num_glyphs {
                if let Some(dst) = aat_lookup_u16(raw, off, g) {
                    if dst != g && dst != 0xFFFF {
                        pairs.push((g, dst));
                    }
                }
            }
        }
        _ => return None,
    }
    pairs.sort_by_key(|p| p.0);
    pairs.dedup_by_key(|p| p.0);
    Some(pairs)
}
