#![forbid(unsafe_code)]

use crate::sfnt::{be_i16_at, be_u16_at, be_u32_at, FontError, SfntTag};

/// Represents `KernPair` (kern pair) in `aat`.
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

/// Represents `KernTable` (kern table) in `aat`.
#[derive(Debug, Clone, Default)]
pub struct KernTable {
    subtables: Vec<(bool, KernSubtable)>,
}

impl KernTable {
    /// Executes `parse` on `KernTable`.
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

    fn parse_microsoft_v0(raw: &[u8]) -> Result<Self, FontError> {
        let n_tables = be_u16_at(raw, 2).unwrap_or(0) as usize;
        let mut pos = 4usize;
        let mut subtables = Vec::new();
        for _ in 0..n_tables.min(32) {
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
            let end = (pos + length).min(raw.len());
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
        for _ in 0..n_tables.min(32) {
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
            let end = (pos + length).min(raw.len());

            if !vertical && !cross_stream && !variation {
                if let Some(st) = parse_kern_subtable_body(&raw[pos..end], 8, format) {
                    subtables.push((false, st));
                }
            }
            pos = end;
        }
        Ok(Self { subtables })
    }

    /// Executes `horizontal_kerning` on `KernTable`.
    pub fn horizontal_kerning(&self, left_gid: u16, right_gid: u16) -> i16 {
        let mut total: i32 = 0;
        for (is_override, st) in &self.subtables {
            if let Some(v) = st.query(left_gid, right_gid) {
                if *is_override {
                    total = v as i32;
                } else {
                    total += v as i32;
                }
            }
        }
        total.clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }

    /// Executes `subtable_count` on `KernTable`.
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
enum MorxSubtable {
    NonContextual {
        substitutions: Vec<(u16, u16)>,
    },
    LigatureState {
        raw: Vec<u8>,
        num_classes: usize,
        class_table_off: usize,
        state_array_off: usize,
        entry_table_off: usize,
        lig_action_off: usize,
        component_off: usize,
        ligature_off: usize,
    },
}

/// Represents `MorxTable` (morx table) in `aat`.
#[derive(Debug, Clone, Default)]
pub struct MorxTable {
    subtables: Vec<MorxSubtable>,
}

impl MorxTable {
    /// Executes `parse` on `MorxTable`.
    pub fn parse(raw: &[u8], num_glyphs: u16) -> Result<Self, FontError> {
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

        for _ in 0..n_chains.min(16) {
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
            let chain_end = (chain_off + chain_len).min(raw.len());
            let mut sub_off = match chain_off.checked_add(16 + n_features.saturating_mul(12)) {
                Some(o) if o <= chain_end => o,
                _ => break,
            };

            for _ in 0..n_subtables.min(64) {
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
                let vertical_only = (coverage & 0x8000_0000) != 0;
                let sub_end = (sub_off + sub_len).min(chain_end);

                if !vertical_only && (sub_feature_flags & default_flags) != 0 {
                    let body = &raw[sub_off + 12..sub_end];
                    match sub_type {
                        4 => {
                            if let Some(subs) = parse_aat_lookup_u16_pairs(body, 0, num_glyphs) {
                                if !subs.is_empty() {
                                    subtables.push(MorxSubtable::NonContextual {
                                        substitutions: subs,
                                    });
                                }
                            }
                        }
                        2 => {
                            if let Some(lig) = parse_morx_ligature_subtable(body) {
                                subtables.push(lig);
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

    /// Executes `subtable_count` on `MorxTable`.
    pub fn subtable_count(&self) -> usize {
        self.subtables.len()
    }

    /// Executes `apply_default_substitutions` on `MorxTable`.
    pub fn apply_default_substitutions(&self, glyphs: &mut Vec<(u16, u32, u16)>) {
        if self.subtables.is_empty() || glyphs.is_empty() {
            return;
        }
        for st in &self.subtables {
            match st {
                MorxSubtable::NonContextual { substitutions } => {
                    for item in glyphs.iter_mut() {
                        if let Ok(idx) = substitutions.binary_search_by_key(&item.0, |p| p.0) {
                            item.0 = substitutions[idx].1;
                        }
                    }
                }
                MorxSubtable::LigatureState {
                    raw,
                    num_classes,
                    class_table_off,
                    state_array_off,
                    entry_table_off,
                    lig_action_off,
                    component_off,
                    ligature_off,
                } => {
                    apply_morx_ligature_pass(
                        raw,
                        *num_classes,
                        *class_table_off,
                        *state_array_off,
                        *entry_table_off,
                        *lig_action_off,
                        *component_off,
                        *ligature_off,
                        glyphs,
                    );
                }
            }
        }
    }
}

fn parse_morx_ligature_subtable(body: &[u8]) -> Option<MorxSubtable> {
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

    if !(4..=4096).contains(&num_classes)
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
    glyphs: &mut Vec<(u16, u32, u16)>,
) {
    let mut state: usize = 0;
    let mut stack: Vec<usize> = Vec::with_capacity(16);
    let mut idx = 0usize;
    let mut steps = 0usize;

    while idx < glyphs.len() && steps < glyphs.len() * 4 + 16 {
        steps += 1;
        let gid = glyphs[idx].0;
        if gid == 0xFFFF {
            idx += 1;
            continue;
        }
        let class_id = aat_lookup_u16(raw, class_table_off, gid)
            .map(|c| c as usize)
            .unwrap_or(1)
            .min(num_classes - 1);
        let state_cell = state_array_off + (state * num_classes + class_id) * 2;
        let entry_idx = match be_u16_at(raw, state_cell) {
            Some(e) => e as usize,
            None => break,
        };
        let entry_pos = entry_table_off + entry_idx * 6;
        if entry_pos + 6 > raw.len() {
            break;
        }
        let next_state = be_u16_at(raw, entry_pos).unwrap_or(0) as usize;
        let flags = be_u16_at(raw, entry_pos + 2).unwrap_or(0);
        let lig_action_idx = be_u16_at(raw, entry_pos + 4).unwrap_or(0) as usize;

        if (flags & 0x8000) != 0 {
            if stack.len() >= 16 {
                stack.remove(0);
            }
            stack.push(idx);
        }

        if (flags & 0x2000) != 0 {
            let mut comp_sum: i64 = 0;
            let mut consumed_indices: Vec<usize> = Vec::new();
            for action_cursor in (lig_action_idx..).take(16) {
                let act_off = lig_action_off + action_cursor * 4;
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
                    let c_pos = component_off + (comp_idx as usize) * 2;
                    if let Some(cv) = be_u16_at(raw, c_pos) {
                        comp_sum += cv as i64;
                    }
                }
                consumed_indices.push(g_slot);

                if is_store || is_last {
                    if comp_sum >= 0 {
                        let lig_pos = ligature_off + (comp_sum as usize) * 2;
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
                    consumed_indices.clear();
                    comp_sum = 0;
                }
                if is_last {
                    break;
                }
            }
        }

        state = next_state;
        if (flags & 0x4000) == 0 {
            idx += 1;
        }
    }

    glyphs.retain(|g| g.0 != 0xFFFF);
}

fn aat_lookup_u16(raw: &[u8], off: usize, gid: u16) -> Option<u16> {
    let format = be_u16_at(raw, off)?;
    match format {
        0 => be_u16_at(raw, off + 2 + (gid as usize) * 2),
        2 => {
            let unit_size = be_u16_at(raw, off + 2)? as usize;
            let n_units = be_u16_at(raw, off + 4)? as usize;
            if unit_size < 6 {
                return None;
            }
            let base = off + 12;
            let mut lo = 0usize;
            let mut hi = n_units;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = base + mid * unit_size;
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
            let base = off + 12;
            for i in 0..n_units {
                let p = base + i * unit_size;
                let last_g = be_u16_at(raw, p)?;
                let first_g = be_u16_at(raw, p + 2)?;
                if first_g == 0xFFFF && last_g == 0xFFFF {
                    break;
                }
                if gid >= first_g && gid <= last_g {
                    let val_off = be_u16_at(raw, p + 4)? as usize;
                    return be_u16_at(raw, off + val_off + ((gid - first_g) as usize) * 2);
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
            let base = off + 12;
            let mut lo = 0usize;
            let mut hi = n_units;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = base + mid * unit_size;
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
            be_u16_at(raw, off + 6 + ((gid - first_g) as usize) * 2)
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
        2 | 4 | 6 | 8 => {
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
