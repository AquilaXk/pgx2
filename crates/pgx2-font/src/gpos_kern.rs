#![forbid(unsafe_code)]

//! Cached, fail-closed OpenType `GPOS` `kern` PairPos (Format 1 & Format 2) kerning lookup.

use crate::sfnt::{be_i16_at, be_u16_at, be_u32_at, FontError, SfntTag};
use pgx2_contracts::SecurityBudget;

const MAX_GPOS_FEATURES: usize = 4096;
const MAX_GPOS_LOOKUPS: usize = 4096;
const MAX_KERN_LOOKUPS: usize = 64;
const MAX_SUBTABLES_PER_LOOKUP: usize = 64;
const MAX_TOTAL_SUBTABLES: usize = 128;

#[inline]
const fn gpos_err(detail: &'static str) -> FontError {
    FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail,
    }
}

#[inline]
fn read_u16(raw: &[u8], off: usize, detail: &'static str) -> Result<u16, FontError> {
    be_u16_at(raw, off).ok_or(gpos_err(detail))
}

#[inline]
fn read_u32(raw: &[u8], off: usize, detail: &'static str) -> Result<u32, FontError> {
    be_u32_at(raw, off).ok_or(gpos_err(detail))
}

#[inline]
fn checked_off(base: usize, rel: usize, detail: &'static str) -> Result<usize, FontError> {
    base.checked_add(rel).ok_or(gpos_err(detail))
}

#[inline]
fn check_array_bounds(
    raw: &[u8],
    base: usize,
    header_bytes: usize,
    count: usize,
    stride: usize,
    overflow_detail: &'static str,
    trunc_detail: &'static str,
) -> Result<usize, FontError> {
    let end = base
        .checked_add(header_bytes)
        .and_then(|v| v.checked_add(count.checked_mul(stride)?))
        .ok_or(gpos_err(overflow_detail))?;
    if end > raw.len() {
        return Err(gpos_err(trunc_detail));
    }
    Ok(end)
}

#[derive(Debug, Clone, Copy)]
enum GposPairFormat {
    Format1 {
        pair_set_count: u16,
    },
    Format2 {
        class_def1_off: usize,
        class_def2_off: usize,
        class1_count: usize,
        class2_count: usize,
    },
}

#[derive(Debug, Clone, Copy)]
struct GposPairSubtable {
    subtable_off: usize,
    coverage_off: usize,
    vf1: u16,
    vf2: u16,
    len1: usize,
    len2: usize,
    format: GposPairFormat,
}

#[derive(Debug, Clone)]
struct GposPairLookup {
    subtables: Vec<GposPairSubtable>,
}

/// Pre-validated OpenType `GPOS` horizontal `kern` PairPos lookup index.
///
/// Stores only validated offsets into the font's `GPOS` table so lookups execute in
/// O(log N) / O(1) with zero per-lookup heap allocations and strict bounds safety.
#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct GposKernTable {
    lookups: Vec<GposPairLookup>,
}

impl GposKernTable {
    /// Parses and validates all horizontal `kern` PairPos (Format 1 and Format 2,
    /// including LookupType 9 Extension Positioning) subtables in `gpos_raw`.
    ///
    /// Returns `Err(FontError::CorruptTable)` fail-closed if the `GPOS` header,
    /// feature list, lookup list, coverage, class definition, or pair arrays are
    /// truncated, overflow offsets, or exceed safety limits.
    pub fn parse(gpos_raw: &[u8], budget: &SecurityBudget) -> Result<Self, FontError> {
        budget.validate()?;
        if gpos_raw.len() < 10 {
            return Err(gpos_err("GPOS table under 10 bytes"));
        }
        let major = read_u16(gpos_raw, 0, "truncated GPOS major version")?;
        let minor = read_u16(gpos_raw, 2, "truncated GPOS minor version")?;
        if major != 1 || minor > 1 {
            return Err(FontError::UnsupportedTableVersion {
                tag: SfntTag::GPOS,
                major,
                minor,
            });
        }
        let script_list_off = read_u16(gpos_raw, 4, "truncated GPOS scriptListOffset")? as usize;
        let feature_list_off = read_u16(gpos_raw, 6, "truncated GPOS featureListOffset")? as usize;
        let lookup_list_off = read_u16(gpos_raw, 8, "truncated GPOS lookupListOffset")? as usize;
        if script_list_off >= gpos_raw.len()
            || feature_list_off >= gpos_raw.len()
            || lookup_list_off >= gpos_raw.len()
        {
            return Err(gpos_err("GPOS top-level list offset out of bounds"));
        }

        let kern_lookup_indices = collect_kern_lookup_indices(gpos_raw, feature_list_off)?;
        if kern_lookup_indices.is_empty() {
            return Ok(Self {
                lookups: Vec::new(),
            });
        }

        let lookup_cnt =
            read_u16(gpos_raw, lookup_list_off, "truncated GPOS LookupList count")? as usize;
        if lookup_cnt > MAX_GPOS_LOOKUPS {
            return Err(gpos_err("GPOS LookupList count exceeds safety cap"));
        }
        check_array_bounds(
            gpos_raw,
            lookup_list_off,
            2,
            lookup_cnt,
            2,
            "GPOS LookupList offset overflow",
            "GPOS LookupList truncated",
        )?;

        let mut lookups = Vec::with_capacity(kern_lookup_indices.len());
        let mut total_subtables = 0usize;

        for l_idx in kern_lookup_indices {
            if (l_idx as usize) >= lookup_cnt {
                return Err(gpos_err("GPOS kern lookup index out of range"));
            }
            let l_rel = read_u16(
                gpos_raw,
                lookup_list_off + 2 + (l_idx as usize) * 2,
                "truncated GPOS lookup offset",
            )? as usize;
            let l_off = checked_off(lookup_list_off, l_rel, "GPOS lookup offset overflow")?;
            let parsed_subs = parse_lookup_subtables(gpos_raw, l_off, &mut total_subtables)?;
            if !parsed_subs.is_empty() {
                lookups.push(GposPairLookup {
                    subtables: parsed_subs,
                });
            }
        }

        Ok(Self { lookups })
    }

    /// Returns `true` when at least one `GPOS` `kern` PairPos subtable is indexed.
    #[inline]
    pub fn has_subtables(&self) -> bool {
        !self.lookups.is_empty()
    }

    /// Returns total validated PairPos subtables indexed across `kern` lookups.
    #[inline]
    pub fn subtable_count(&self) -> usize {
        self.lookups.iter().map(|l| l.subtables.len()).sum()
    }

    /// Queries horizontal pair kerning adjustment in font design units for `(left_gid, right_gid)`.
    pub fn horizontal_kerning(&self, gpos_raw: &[u8], left_gid: u16, right_gid: u16) -> i16 {
        let mut total: i32 = 0;
        for lookup in &self.lookups {
            for sub in &lookup.subtables {
                if let Some(delta) = sub.query_pair(gpos_raw, left_gid, right_gid) {
                    total = total.saturating_add(delta);
                    break;
                }
            }
        }
        total.clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }
}

fn collect_kern_lookup_indices(
    gpos_raw: &[u8],
    feature_list_off: usize,
) -> Result<Vec<u16>, FontError> {
    let feat_cnt = read_u16(
        gpos_raw,
        feature_list_off,
        "truncated GPOS FeatureList count",
    )? as usize;
    if feat_cnt > MAX_GPOS_FEATURES {
        return Err(gpos_err("GPOS FeatureList count exceeds safety cap"));
    }
    check_array_bounds(
        gpos_raw,
        feature_list_off,
        2,
        feat_cnt,
        6,
        "GPOS FeatureList offset overflow",
        "GPOS FeatureList truncated",
    )?;

    let mut kern_lookup_indices: Vec<u16> = Vec::new();
    for i in 0..feat_cnt {
        let rec = feature_list_off + 2 + i * 6;
        let tag = SfntTag(read_u32(gpos_raw, rec, "truncated GPOS FeatureRecord tag")?);
        if tag != SfntTag::KERN {
            continue;
        }
        let rel = read_u16(gpos_raw, rec + 4, "truncated GPOS FeatureRecord offset")? as usize;
        let f_off = checked_off(feature_list_off, rel, "GPOS Feature table offset overflow")?;
        let l_cnt = read_u16(
            gpos_raw,
            f_off.saturating_add(2),
            "GPOS Feature table lookupCount out of bounds",
        )? as usize;
        check_array_bounds(
            gpos_raw,
            f_off,
            4,
            l_cnt,
            2,
            "GPOS Feature lookup list overflow",
            "GPOS Feature lookup indices truncated",
        )?;
        for k in 0..l_cnt {
            let idx = read_u16(
                gpos_raw,
                f_off + 4 + k * 2,
                "truncated GPOS Feature lookup index",
            )?;
            if !kern_lookup_indices.contains(&idx) {
                if kern_lookup_indices.len() >= MAX_KERN_LOOKUPS {
                    return Err(gpos_err("GPOS kern lookup count exceeds safety cap"));
                }
                kern_lookup_indices.push(idx);
            }
        }
    }
    kern_lookup_indices.sort_unstable();
    Ok(kern_lookup_indices)
}

fn parse_lookup_subtables(
    gpos_raw: &[u8],
    l_off: usize,
    total_subtables: &mut usize,
) -> Result<Vec<GposPairSubtable>, FontError> {
    let l_type = read_u16(gpos_raw, l_off, "truncated GPOS lookupType")?;
    let sub_cnt = read_u16(
        gpos_raw,
        l_off.saturating_add(4),
        "truncated GPOS subTableCount",
    )? as usize;
    if sub_cnt > MAX_SUBTABLES_PER_LOOKUP {
        return Err(gpos_err("GPOS lookup subtable count exceeds safety cap"));
    }
    check_array_bounds(
        gpos_raw,
        l_off,
        6,
        sub_cnt,
        2,
        "GPOS lookup subtable array overflow",
        "GPOS lookup subtable offsets truncated",
    )?;

    let mut parsed_subs = Vec::new();
    for s in 0..sub_cnt {
        let s_rel = read_u16(
            gpos_raw,
            l_off + 6 + s * 2,
            "truncated GPOS subtable offset",
        )? as usize;
        let s_off = checked_off(l_off, s_rel, "GPOS subtable offset overflow")?;
        if s_off >= gpos_raw.len() {
            return Err(gpos_err("GPOS subtable offset out of bounds"));
        }

        let (eff_type, eff_off) = if l_type == 9 {
            resolve_extension_subtable(gpos_raw, s_off)?
        } else {
            (l_type, s_off)
        };

        if eff_type != 2 {
            continue;
        }
        *total_subtables += 1;
        if *total_subtables > MAX_TOTAL_SUBTABLES {
            return Err(gpos_err("GPOS PairPos subtable total exceeds safety cap"));
        }
        parsed_subs.push(parse_pair_pos_subtable(gpos_raw, eff_off)?);
    }
    Ok(parsed_subs)
}

fn resolve_extension_subtable(gpos_raw: &[u8], s_off: usize) -> Result<(u16, usize), FontError> {
    let ext_fmt = read_u16(gpos_raw, s_off, "truncated GPOS ExtensionPos format")?;
    if ext_fmt != 1 {
        return Err(gpos_err("unsupported GPOS ExtensionPos format"));
    }
    let ext_type = read_u16(
        gpos_raw,
        s_off + 2,
        "truncated GPOS ExtensionPos lookupType",
    )?;
    let ext_rel = read_u32(gpos_raw, s_off + 4, "truncated GPOS ExtensionPos offset")? as usize;
    let abs = checked_off(s_off, ext_rel, "GPOS ExtensionPos offset overflow")?;
    if ext_type == 9 || abs >= gpos_raw.len() {
        return Err(gpos_err("invalid GPOS ExtensionPos target"));
    }
    Ok((ext_type, abs))
}

#[inline]
fn value_record_byte_len(format: u16) -> usize {
    ((format & 0x00FF).count_ones() as usize) * 2
}

#[inline]
fn read_value_record_x_advance(raw: &[u8], mut off: usize, format: u16) -> Option<i32> {
    if (format & 0x0004) == 0 {
        return Some(0);
    }
    if (format & 0x0001) != 0 {
        off = off.checked_add(2)?;
    }
    if (format & 0x0002) != 0 {
        off = off.checked_add(2)?;
    }
    Some(be_i16_at(raw, off)? as i32)
}

fn validate_coverage_table(raw: &[u8], off: usize) -> Result<(), FontError> {
    let fmt = read_u16(raw, off, "truncated GPOS Coverage format")?;
    let cnt = read_u16(raw, off.saturating_add(2), "truncated GPOS Coverage count")? as usize;
    let stride = match fmt {
        1 => 2usize,
        2 => 6usize,
        _ => return Err(gpos_err("unsupported GPOS Coverage format")),
    };
    check_array_bounds(
        raw,
        off,
        4,
        cnt,
        stride,
        "GPOS Coverage bounds overflow",
        "GPOS Coverage table truncated",
    )?;
    Ok(())
}

fn validate_class_def_table(raw: &[u8], off: usize) -> Result<(), FontError> {
    let fmt = read_u16(raw, off, "truncated GPOS ClassDef format")?;
    let (cnt_off, hdr, stride, cnt_err, ovf_err, trunc_err) = match fmt {
        1 => (
            4usize,
            6usize,
            2usize,
            "truncated GPOS ClassDef Format 1 count",
            "GPOS ClassDef Format 1 bounds overflow",
            "GPOS ClassDef Format 1 truncated",
        ),
        2 => (
            2usize,
            4usize,
            6usize,
            "truncated GPOS ClassDef Format 2 count",
            "GPOS ClassDef Format 2 bounds overflow",
            "GPOS ClassDef Format 2 truncated",
        ),
        _ => return Err(gpos_err("unsupported GPOS ClassDef format")),
    };
    let cnt = read_u16(raw, off.saturating_add(cnt_off), cnt_err)? as usize;
    check_array_bounds(raw, off, hdr, cnt, stride, ovf_err, trunc_err)?;
    Ok(())
}

fn parse_pair_pos_subtable(raw: &[u8], off: usize) -> Result<GposPairSubtable, FontError> {
    let fmt = read_u16(raw, off, "truncated GPOS PairPos format")?;
    let cov_rel = read_u16(
        raw,
        off.saturating_add(2),
        "truncated GPOS PairPos coverageOffset",
    )? as usize;
    let vf1 = read_u16(
        raw,
        off.saturating_add(4),
        "truncated GPOS PairPos valueFormat1",
    )?;
    let vf2 = read_u16(
        raw,
        off.saturating_add(6),
        "truncated GPOS PairPos valueFormat2",
    )?;
    let cov_off = checked_off(off, cov_rel, "GPOS PairPos coverage offset overflow")?;
    validate_coverage_table(raw, cov_off)?;
    let len1 = value_record_byte_len(vf1);
    let len2 = value_record_byte_len(vf2);

    let format = match fmt {
        1 => parse_pair_pos_format1(raw, off, len1, len2)?,
        2 => parse_pair_pos_format2(raw, off, len1, len2)?,
        _ => return Err(gpos_err("unsupported GPOS PairPos format")),
    };

    Ok(GposPairSubtable {
        subtable_off: off,
        coverage_off: cov_off,
        vf1,
        vf2,
        len1,
        len2,
        format,
    })
}

fn parse_pair_pos_format1(
    raw: &[u8],
    off: usize,
    len1: usize,
    len2: usize,
) -> Result<GposPairFormat, FontError> {
    let pair_set_count = read_u16(
        raw,
        off.saturating_add(8),
        "truncated GPOS PairPos Format 1 pairSetCount",
    )?;
    check_array_bounds(
        raw,
        off,
        10,
        pair_set_count as usize,
        2,
        "GPOS PairPos Format 1 pairSet array overflow",
        "GPOS PairPos Format 1 pairSet array truncated",
    )?;
    let rec_stride = 2usize
        .checked_add(len1)
        .and_then(|v| v.checked_add(len2))
        .ok_or(gpos_err("GPOS PairPos Format 1 record stride overflow"))?;
    for i in 0..(pair_set_count as usize) {
        let ps_rel = read_u16(raw, off + 10 + i * 2, "truncated GPOS PairSet offset")? as usize;
        let ps_off = checked_off(off, ps_rel, "GPOS PairSet offset overflow")?;
        let pair_cnt = read_u16(raw, ps_off, "truncated GPOS PairSet pairValueCount")? as usize;
        check_array_bounds(
            raw,
            ps_off,
            2,
            pair_cnt,
            rec_stride,
            "GPOS PairSet record array overflow",
            "GPOS PairSet record array truncated",
        )?;
    }
    Ok(GposPairFormat::Format1 { pair_set_count })
}

fn parse_pair_pos_format2(
    raw: &[u8],
    off: usize,
    len1: usize,
    len2: usize,
) -> Result<GposPairFormat, FontError> {
    let cls1_rel = read_u16(
        raw,
        off.saturating_add(8),
        "truncated GPOS PairPos Format 2 classDef1Offset",
    )? as usize;
    let cls2_rel = read_u16(
        raw,
        off.saturating_add(10),
        "truncated GPOS PairPos Format 2 classDef2Offset",
    )? as usize;
    let class1_count = read_u16(
        raw,
        off.saturating_add(12),
        "truncated GPOS PairPos Format 2 class1Count",
    )? as usize;
    let class2_count = read_u16(
        raw,
        off.saturating_add(14),
        "truncated GPOS PairPos Format 2 class2Count",
    )? as usize;
    let class_def1_off = checked_off(off, cls1_rel, "GPOS PairPos Format 2 classDef1 overflow")?;
    let class_def2_off = checked_off(off, cls2_rel, "GPOS PairPos Format 2 classDef2 overflow")?;
    validate_class_def_table(raw, class_def1_off)?;
    validate_class_def_table(raw, class_def2_off)?;

    let pair_stride = len1
        .checked_add(len2)
        .ok_or(gpos_err("GPOS PairPos Format 2 stride overflow"))?;
    let matrix_cells = class1_count
        .checked_mul(class2_count)
        .ok_or(gpos_err("GPOS PairPos Format 2 class matrix overflow"))?;
    check_array_bounds(
        raw,
        off,
        16,
        matrix_cells,
        pair_stride,
        "GPOS PairPos Format 2 matrix end overflow",
        "GPOS PairPos Format 2 class matrix truncated",
    )?;
    Ok(GposPairFormat::Format2 {
        class_def1_off,
        class_def2_off,
        class1_count,
        class2_count,
    })
}

impl GposPairSubtable {
    fn query_pair(&self, raw: &[u8], left_gid: u16, right_gid: u16) -> Option<i32> {
        let cov_idx = coverage_index(raw, self.coverage_off, left_gid)?;
        match self.format {
            GposPairFormat::Format1 { pair_set_count } => {
                if cov_idx >= pair_set_count {
                    return None;
                }
                let set_rel =
                    be_u16_at(raw, self.subtable_off + 10 + (cov_idx as usize) * 2)? as usize;
                let set_off = self.subtable_off.checked_add(set_rel)?;
                let pair_cnt = be_u16_at(raw, set_off)? as usize;
                let rec_stride = 2 + self.len1 + self.len2;
                let base = set_off + 2;
                let mid = bsearch_strided_u16(raw, base, pair_cnt, rec_stride, right_gid)?;
                let p = base + mid * rec_stride;
                let a1 = read_value_record_x_advance(raw, p + 2, self.vf1)?;
                let a2 = read_value_record_x_advance(raw, p + 2 + self.len1, self.vf2)?;
                Some(a1.saturating_add(a2))
            }
            GposPairFormat::Format2 {
                class_def1_off,
                class_def2_off,
                class1_count,
                class2_count,
            } => {
                let c1 = class_of(raw, class_def1_off, left_gid) as usize;
                let c2 = class_of(raw, class_def2_off, right_gid) as usize;
                if c1 >= class1_count || c2 >= class2_count {
                    return None;
                }
                let pair_stride = self.len1 + self.len2;
                let cell = self.subtable_off.checked_add(16)?.checked_add(
                    (c1.checked_mul(class2_count)?.checked_add(c2)?).checked_mul(pair_stride)?,
                )?;
                let a1 = read_value_record_x_advance(raw, cell, self.vf1)?;
                let a2 = read_value_record_x_advance(raw, cell + self.len1, self.vf2)?;
                Some(a1.saturating_add(a2))
            }
        }
    }
}

#[inline]
fn bsearch_strided_u16(
    raw: &[u8],
    base: usize,
    cnt: usize,
    stride: usize,
    target: u16,
) -> Option<usize> {
    if base.checked_add(cnt.checked_mul(stride)?)? > raw.len() {
        return None;
    }
    let mut lo = 0usize;
    let mut hi = cnt;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let g = be_u16_at(raw, base + mid * stride)?;
        match target.cmp(&g) {
            std::cmp::Ordering::Less => hi = mid,
            std::cmp::Ordering::Greater => lo = mid + 1,
            std::cmp::Ordering::Equal => return Some(mid),
        }
    }
    None
}

#[inline]
fn bsearch_u16_range_records(raw: &[u8], base: usize, cnt: usize, gid: u16) -> Option<(u16, u16)> {
    if base.checked_add(cnt.checked_mul(6)?)? > raw.len() {
        return None;
    }
    let mut lo = 0usize;
    let mut hi = cnt;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let p = base + mid * 6;
        let s = be_u16_at(raw, p)?;
        let e = be_u16_at(raw, p + 2)?;
        if gid < s {
            hi = mid;
        } else if gid > e {
            lo = mid + 1;
        } else {
            return Some((s, be_u16_at(raw, p + 4)?));
        }
    }
    None
}

#[inline]
fn coverage_index(raw: &[u8], off: usize, gid: u16) -> Option<u16> {
    let fmt = be_u16_at(raw, off)?;
    let cnt = be_u16_at(raw, off + 2)? as usize;
    let base = off + 4;
    match fmt {
        1 => bsearch_strided_u16(raw, base, cnt, 2, gid).map(|idx| idx as u16),
        2 => {
            let (start, start_cov) = bsearch_u16_range_records(raw, base, cnt, gid)?;
            Some(start_cov.wrapping_add(gid - start))
        }
        _ => None,
    }
}

#[inline]
fn class_of(raw: &[u8], off: usize, gid: u16) -> u16 {
    let Some(fmt) = be_u16_at(raw, off) else {
        return 0;
    };
    match fmt {
        1 => {
            let (Some(start_gid), Some(cnt)) = (be_u16_at(raw, off + 2), be_u16_at(raw, off + 4))
            else {
                return 0;
            };
            if gid < start_gid || (gid - start_gid) >= cnt {
                return 0;
            }
            be_u16_at(raw, off + 6 + ((gid - start_gid) as usize) * 2).unwrap_or(0)
        }
        2 => {
            let Some(cnt) = be_u16_at(raw, off + 2) else {
                return 0;
            };
            bsearch_u16_range_records(raw, off + 4, cnt as usize, gid)
                .map(|(_, cls)| cls)
                .unwrap_or(0)
        }
        _ => 0,
    }
}
