#![forbid(unsafe_code)]

use crate::sfnt::{be_i16_at, be_i32_at, be_u16_at, be_u32_at, FontError, SfntTag};

/// Represents `VariationAxis` (variation axis) in `varfont`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VariationAxis {
    pub tag: SfntTag,
    pub min_value: f32,
    pub default_value: f32,
    pub max_value: f32,
    pub flags: u16,
    pub axis_name_id: u16,
}

impl VariationAxis {
    /// Executes `normalize_f2dot14` on `VariationAxis`.
    pub fn normalize_f2dot14(&self, user_value: f32) -> i16 {
        if !user_value.is_finite() {
            return 0;
        }
        let clamped = user_value.clamp(self.min_value, self.max_value);
        let norm = if (clamped - self.default_value).abs() < 1e-6 {
            0.0
        } else if clamped < self.default_value {
            let span = (self.default_value - self.min_value).max(1e-6);
            (clamped - self.default_value) / span
        } else {
            let span = (self.max_value - self.default_value).max(1e-6);
            (clamped - self.default_value) / span
        };
        (norm.clamp(-1.0, 1.0) * 16384.0).round() as i16
    }
}

/// Represents `NamedVariationInstance` (named variation instance) in `varfont`.
#[derive(Debug, Clone)]
pub struct NamedVariationInstance {
    pub subfamily_name_id: u16,
    pub postscript_name_id: Option<u16>,
    pub coordinates: Vec<f32>,
}

/// Represents `FvarTable` (fvar table) in `varfont`.
#[derive(Debug, Clone)]
pub struct FvarTable {
    pub axes: Vec<VariationAxis>,
    pub instances: Vec<NamedVariationInstance>,
}

impl FvarTable {
    /// Executes `parse` on `FvarTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 16 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::FVAR,
                detail: "fvar table under 16 bytes",
            });
        }
        let axes_off = be_u16_at(raw, 4).unwrap_or(16) as usize;
        let axis_count = be_u16_at(raw, 8).unwrap_or(0) as usize;
        let axis_size = be_u16_at(raw, 10).unwrap_or(20) as usize;
        let inst_count = be_u16_at(raw, 12).unwrap_or(0) as usize;
        let inst_size = be_u16_at(raw, 14).unwrap_or(0) as usize;

        if axis_count == 0
            || axis_size < 20
            || axes_off + axis_count.saturating_mul(axis_size) > raw.len()
        {
            return Err(FontError::CorruptTable {
                tag: SfntTag::FVAR,
                detail: "fvar axis array invalid or truncated",
            });
        }

        let mut axes = Vec::with_capacity(axis_count);
        for i in 0..axis_count {
            let p = axes_off + i * axis_size;
            let tag = SfntTag(be_u32_at(raw, p).unwrap_or(0));
            let min_q16 = be_i32_at(raw, p + 4).unwrap_or(0);
            let def_q16 = be_i32_at(raw, p + 8).unwrap_or(0);
            let max_q16 = be_i32_at(raw, p + 12).unwrap_or(0);
            let flags = be_u16_at(raw, p + 16).unwrap_or(0);
            let name_id = be_u16_at(raw, p + 18).unwrap_or(0);
            axes.push(VariationAxis {
                tag,
                min_value: (min_q16 as f32) / 65536.0,
                default_value: (def_q16 as f32) / 65536.0,
                max_value: (max_q16 as f32) / 65536.0,
                flags,
                axis_name_id: name_id,
            });
        }

        let inst_base = axes_off + axis_count * axis_size;
        let min_inst_size = 4 + axis_count * 4;
        let mut instances = Vec::new();
        if inst_size >= min_inst_size
            && inst_base + inst_count.saturating_mul(inst_size) <= raw.len()
        {
            instances.reserve(inst_count.min(512));
            for i in 0..inst_count.min(512) {
                let p = inst_base + i * inst_size;
                let subfamily_name_id = be_u16_at(raw, p).unwrap_or(0);
                let mut coords = Vec::with_capacity(axis_count);
                for a in 0..axis_count {
                    let cq16 = be_i32_at(raw, p + 4 + a * 4).unwrap_or(0);
                    coords.push((cq16 as f32) / 65536.0);
                }
                let ps_id = if inst_size >= min_inst_size + 2 {
                    be_u16_at(raw, p + min_inst_size).filter(|&id| id != 0xFFFF && id != 0)
                } else {
                    None
                };
                instances.push(NamedVariationInstance {
                    subfamily_name_id,
                    postscript_name_id: ps_id,
                    coordinates: coords,
                });
            }
        }

        Ok(Self { axes, instances })
    }

    /// Executes `normalize_user_coords` on `FvarTable`.
    pub fn normalize_user_coords(
        &self,
        user_coords: &[(SfntTag, f32)],
        avar: Option<&AvarTable>,
    ) -> Vec<i16> {
        let mut out = Vec::with_capacity(self.axes.len());
        for (idx, axis) in self.axes.iter().enumerate() {
            let user_val = user_coords
                .iter()
                .find(|&&(t, _)| t == axis.tag)
                .map(|&(_, v)| v)
                .unwrap_or(axis.default_value);
            let mut norm = axis.normalize_f2dot14(user_val);
            if let Some(av) = avar {
                norm = av.map_axis_coord(idx, norm);
            }
            out.push(norm);
        }
        out
    }
}

/// Represents `AvarTable` (avar table) in `varfont`.
#[derive(Debug, Clone)]
pub struct AvarTable {
    segments: Vec<Vec<(i16, i16)>>,
}

impl AvarTable {
    /// Executes `parse` on `AvarTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 8 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::AVAR,
                detail: "avar table under 8 bytes",
            });
        }
        let axis_count = be_u16_at(raw, 6).unwrap_or(0) as usize;
        let mut pos = 8usize;
        let mut segments = Vec::with_capacity(axis_count);
        for _ in 0..axis_count {
            let pair_count = be_u16_at(raw, pos).ok_or(FontError::CorruptTable {
                tag: SfntTag::AVAR,
                detail: "truncated avar SegmentMaps",
            })? as usize;
            pos += 2;
            if pos + pair_count.saturating_mul(4) > raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::AVAR,
                    detail: "avar AxisValueMap array out of bounds",
                });
            }
            let mut pairs = Vec::with_capacity(pair_count);
            for k in 0..pair_count {
                let p = pos + k * 4;
                let from_c = be_i16_at(raw, p).unwrap_or(0);
                let to_c = be_i16_at(raw, p + 2).unwrap_or(0);
                pairs.push((from_c, to_c));
            }
            pos += pair_count * 4;
            segments.push(pairs);
        }
        Ok(Self { segments })
    }

    /// Executes `map_axis_coord` on `AvarTable`.
    pub fn map_axis_coord(&self, axis_index: usize, coord_q14: i16) -> i16 {
        let map = match self.segments.get(axis_index) {
            Some(m) if m.len() >= 2 => m,
            _ => return coord_q14,
        };
        if coord_q14 <= map[0].0 {
            return map[0].1;
        }
        let last = map.len() - 1;
        if coord_q14 >= map[last].0 {
            return map[last].1;
        }
        for i in 0..last {
            let (f0, t0) = map[i];
            let (f1, t1) = map[i + 1];
            if coord_q14 >= f0 && coord_q14 <= f1 {
                if f1 == f0 {
                    return t0;
                }
                let span = (f1 as i64) - (f0 as i64);
                let num = (coord_q14 as i64) - (f0 as i64);
                let mapped = (t0 as i64) + (((t1 as i64 - t0 as i64) * num + span / 2) / span);
                return mapped.clamp(-16384, 16384) as i16;
            }
        }
        coord_q14
    }
}

#[derive(Debug, Clone, Copy)]
struct RegionAxisCoords {
    start_q14: i16,
    peak_q14: i16,
    end_q14: i16,
}

impl RegionAxisCoords {
    #[inline]
    fn evaluate_scalar_q14(self, coord_q14: i16) -> i32 {
        if self.start_q14 > self.peak_q14 || self.peak_q14 > self.end_q14 {
            return 16_384;
        }
        if self.start_q14 < 0 && self.end_q14 > 0 && self.peak_q14 != 0 {
            return 16_384;
        }
        if self.peak_q14 == 0 || coord_q14 == self.peak_q14 {
            return 16_384;
        }
        if coord_q14 <= self.start_q14 || coord_q14 >= self.end_q14 {
            return 0;
        }
        if coord_q14 < self.peak_q14 {
            let num = ((coord_q14 as i64) - (self.start_q14 as i64)) << 14;
            let den = ((self.peak_q14 as i64) - (self.start_q14 as i64)).max(1);
            ((num + den / 2) / den) as i32
        } else {
            let num = ((self.end_q14 as i64) - (coord_q14 as i64)) << 14;
            let den = ((self.end_q14 as i64) - (self.peak_q14 as i64)).max(1);
            ((num + den / 2) / den) as i32
        }
    }
}

/// Represents `HvarTable` (hvar table) in `varfont`.
#[derive(Debug, Clone)]
pub struct HvarTable {
    raw: Vec<u8>,
    ivs_offset: usize,
    adv_map_offset: Option<usize>,
    lsb_map_offset: Option<usize>,
}

impl HvarTable {
    /// Executes `parse` on `HvarTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 20 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::HVAR,
                detail: "HVAR table under 20 bytes",
            });
        }
        let ivs_offset = be_u32_at(raw, 4).unwrap_or(0) as usize;
        if ivs_offset == 0 || ivs_offset + 8 > raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::HVAR,
                detail: "invalid HVAR itemVariationStoreOffset",
            });
        }
        let adv_off = be_u32_at(raw, 8).unwrap_or(0) as usize;
        let lsb_off = be_u32_at(raw, 12).unwrap_or(0) as usize;
        Ok(Self {
            raw: raw.to_vec(),
            ivs_offset,
            adv_map_offset: (adv_off != 0 && adv_off < raw.len()).then_some(adv_off),
            lsb_map_offset: (lsb_off != 0 && lsb_off < raw.len()).then_some(lsb_off),
        })
    }

    /// Executes `advance_width_delta` on `HvarTable`.
    pub fn advance_width_delta(&self, gid: u16, norm_coords_q14: &[i16]) -> i32 {
        if norm_coords_q14.is_empty() || norm_coords_q14.iter().all(|&c| c == 0) {
            return 0;
        }
        let (outer, inner) = match self.adv_map_offset {
            Some(map_off) => resolve_delta_set_index(&self.raw, map_off, gid).unwrap_or((0, gid)),
            None => (0, gid),
        };
        evaluate_ivs_delta(&self.raw, self.ivs_offset, outer, inner, norm_coords_q14).unwrap_or(0)
    }

    /// Executes `lsb_delta` on `HvarTable`.
    pub fn lsb_delta(&self, gid: u16, norm_coords_q14: &[i16]) -> i32 {
        let map_off = match self.lsb_map_offset {
            Some(o) => o,
            None => return 0,
        };
        if norm_coords_q14.is_empty() || norm_coords_q14.iter().all(|&c| c == 0) {
            return 0;
        }
        let (outer, inner) = match resolve_delta_set_index(&self.raw, map_off, gid) {
            Some(pair) => pair,
            None => return 0,
        };
        evaluate_ivs_delta(&self.raw, self.ivs_offset, outer, inner, norm_coords_q14).unwrap_or(0)
    }
}

fn resolve_delta_set_index(raw: &[u8], off: usize, gid: u16) -> Option<(u16, u16)> {
    let format = *raw.get(off)?;
    let entry_format = *raw.get(off + 1)?;
    let (map_count, data_off) = match format {
        0 => (be_u16_at(raw, off + 2)? as usize, off + 4),
        1 => (be_u32_at(raw, off + 2)? as usize, off + 6),
        _ => return None,
    };
    if map_count == 0 {
        return None;
    }
    let idx = (gid as usize).min(map_count - 1);
    let inner_bits = ((entry_format & 0x0F) + 1) as u32;
    let entry_size = (((entry_format >> 4) & 0x03) + 1) as usize;
    let p = data_off.checked_add(idx.checked_mul(entry_size)?)?;
    let s = raw.get(p..p + entry_size)?;
    let mut packed: u32 = 0;
    for &b in s {
        packed = (packed << 8) | (b as u32);
    }
    let inner_mask = (1u32 << inner_bits) - 1;
    let inner = (packed & inner_mask) as u16;
    let outer = (packed >> inner_bits) as u16;
    Some((outer, inner))
}

fn evaluate_ivs_delta(
    raw: &[u8],
    ivs_off: usize,
    outer_idx: u16,
    inner_idx: u16,
    norm_coords_q14: &[i16],
) -> Option<i32> {
    let fmt = be_u16_at(raw, ivs_off)?;
    if fmt != 1 {
        return None;
    }
    let reg_list_rel = be_u32_at(raw, ivs_off + 2)? as usize;
    let data_count = be_u16_at(raw, ivs_off + 6)? as usize;
    if (outer_idx as usize) >= data_count {
        return None;
    }
    let sub_rel = be_u32_at(raw, ivs_off + 8 + (outer_idx as usize) * 4)? as usize;
    if sub_rel == 0 {
        return Some(0);
    }
    let reg_base = ivs_off.checked_add(reg_list_rel)?;
    let axis_count = be_u16_at(raw, reg_base)? as usize;
    let total_regions = be_u16_at(raw, reg_base + 2)? as usize;

    let data_base = ivs_off.checked_add(sub_rel)?;
    let item_count = be_u16_at(raw, data_base)? as usize;
    if (inner_idx as usize) >= item_count {
        return Some(0);
    }
    let word_delta_raw = be_u16_at(raw, data_base + 2)?;
    let long_words = (word_delta_raw & 0x8000) != 0;
    let word_count = (word_delta_raw & 0x7FFF) as usize;
    let region_index_count = be_u16_at(raw, data_base + 4)? as usize;

    let reg_idx_base = data_base + 6;
    let deltas_base = reg_idx_base.checked_add(region_index_count * 2)?;
    let (long_sz, short_sz) = if long_words {
        (4usize, 2usize)
    } else {
        (2usize, 1usize)
    };
    let row_stride = word_count.checked_mul(long_sz)?.checked_add(
        region_index_count
            .saturating_sub(word_count)
            .checked_mul(short_sz)?,
    )?;
    let row_off = deltas_base.checked_add((inner_idx as usize).checked_mul(row_stride)?)?;
    if row_off.checked_add(row_stride)? > raw.len() {
        return None;
    }

    let mut acc_q14: i64 = 0;
    let mut cursor = row_off;
    for r_slot in 0..region_index_count {
        let delta: i32 = if r_slot < word_count {
            if long_words {
                let v = be_i32_at(raw, cursor)?;
                cursor += 4;
                v
            } else {
                let v = be_i16_at(raw, cursor)? as i32;
                cursor += 2;
                v
            }
        } else if long_words {
            let v = be_i16_at(raw, cursor)? as i32;
            cursor += 2;
            v
        } else {
            let v = (*raw.get(cursor)? as i8) as i32;
            cursor += 1;
            v
        };

        if delta == 0 {
            continue;
        }
        let reg_idx = be_u16_at(raw, reg_idx_base + r_slot * 2)? as usize;
        if reg_idx >= total_regions {
            continue;
        }
        let r_off = reg_base + 4 + reg_idx * axis_count * 6;
        if r_off + axis_count * 6 > raw.len() {
            continue;
        }
        let mut scalar_q14: i64 = 16_384;
        for a in 0..axis_count {
            let coord = norm_coords_q14.get(a).copied().unwrap_or(0);
            let ao = r_off + a * 6;
            let rc = RegionAxisCoords {
                start_q14: be_i16_at(raw, ao)?,
                peak_q14: be_i16_at(raw, ao + 2)?,
                end_q14: be_i16_at(raw, ao + 4)?,
            };
            if rc.peak_q14 == 0 {
                continue;
            }
            let s = rc.evaluate_scalar_q14(coord) as i64;
            if s == 0 {
                scalar_q14 = 0;
                break;
            }
            scalar_q14 = (scalar_q14 * s + 8_192) >> 14;
        }
        acc_q14 += (delta as i64) * scalar_q14;
    }

    let rounded = if acc_q14 >= 0 {
        (acc_q14 + 8_192) >> 14
    } else {
        (acc_q14 - 8_192) >> 14
    };
    Some(rounded.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
}
