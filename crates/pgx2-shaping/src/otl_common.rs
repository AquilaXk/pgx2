#![forbid(unsafe_code)]

use pgx2_font::{be_i16_at, be_u16_at, be_u32_at, SfntTag};

/// Represents `CoverageRange` (coverage range) in `otl_common`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverageRange {
    pub start_gid: u16,
    pub end_gid: u16,
    pub start_coverage_idx: u16,
}

#[derive(Debug, Clone)]
enum CoverageData {
    Format1(Vec<u16>),
    Format2(Vec<CoverageRange>),
}

/// Represents `CoverageTable` (coverage table) in `otl_common`.
#[derive(Debug, Clone)]
pub struct CoverageTable {
    bloom64: u64,
    data: CoverageData,
}

impl CoverageTable {
    /// Executes `parse` on `CoverageTable`.
    pub fn parse(raw: &[u8], off: usize) -> Option<Self> {
        let fmt = be_u16_at(raw, off)?;
        match fmt {
            1 => {
                let cnt = be_u16_at(raw, off + 2)? as usize;
                let end = off.checked_add(4 + cnt.checked_mul(2)?)?;
                if end > raw.len() {
                    return None;
                }
                let mut glyphs = Vec::with_capacity(cnt);
                let mut bloom64 = 0u64;
                for i in 0..cnt {
                    let g = be_u16_at(raw, off + 4 + i * 2)?;
                    bloom64 |= 1u64 << (g & 63);
                    glyphs.push(g);
                }
                Some(Self {
                    bloom64,
                    data: CoverageData::Format1(glyphs),
                })
            }
            2 => {
                let cnt = be_u16_at(raw, off + 2)? as usize;
                let end = off.checked_add(4 + cnt.checked_mul(6)?)?;
                if end > raw.len() {
                    return None;
                }
                let mut ranges = Vec::with_capacity(cnt);
                let mut bloom64 = 0u64;
                for i in 0..cnt {
                    let p = off + 4 + i * 6;
                    let s = be_u16_at(raw, p)?;
                    let e = be_u16_at(raw, p + 2)?;
                    let idx = be_u16_at(raw, p + 4)?;
                    if s <= e {
                        if (e - s) >= 63 {
                            bloom64 = u64::MAX;
                        } else {
                            let mut g = s;
                            while g <= e {
                                bloom64 |= 1u64 << (g & 63);
                                if g == u16::MAX {
                                    break;
                                }
                                g += 1;
                            }
                        }
                        ranges.push(CoverageRange {
                            start_gid: s,
                            end_gid: e,
                            start_coverage_idx: idx,
                        });
                    }
                }
                Some(Self {
                    bloom64,
                    data: CoverageData::Format2(ranges),
                })
            }
            _ => None,
        }
    }

    /// Executes `coverage_index` on `CoverageTable`.
    #[inline]
    pub fn coverage_index(&self, gid: u16) -> Option<u16> {
        if (self.bloom64 & (1u64 << (gid & 63))) == 0 {
            return None;
        }
        match &self.data {
            CoverageData::Format1(glyphs) => glyphs
                .binary_search(&gid)
                .ok()
                .map(|i| i.min(u16::MAX as usize) as u16),
            CoverageData::Format2(ranges) => {
                let idx = ranges
                    .binary_search_by(|r| {
                        if gid < r.start_gid {
                            std::cmp::Ordering::Greater
                        } else if gid > r.end_gid {
                            std::cmp::Ordering::Less
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .ok()?;
                let r = &ranges[idx];
                Some(r.start_coverage_idx.wrapping_add(gid - r.start_gid))
            }
        }
    }
}

/// Computes or performs `coverage_index_inline` in `otl_common`.
#[inline]
pub fn coverage_index_inline(raw: &[u8], off: usize, gid: u16) -> Option<u16> {
    let fmt = be_u16_at(raw, off)?;
    match fmt {
        1 => {
            let cnt = be_u16_at(raw, off + 2)? as usize;
            let base = off + 4;
            if base.checked_add(cnt.checked_mul(2)?)? > raw.len() {
                return None;
            }
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let g = be_u16_at(raw, base + mid * 2)?;
                if gid < g {
                    hi = mid;
                } else if gid > g {
                    lo = mid + 1;
                } else {
                    return Some(mid as u16);
                }
            }
            None
        }
        2 => {
            let cnt = be_u16_at(raw, off + 2)? as usize;
            let base = off + 4;
            if base.checked_add(cnt.checked_mul(6)?)? > raw.len() {
                return None;
            }
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = base + mid * 6;
                let s = be_u16_at(raw, p)?;
                let e = be_u16_at(raw, p + 2)?;
                if gid < s {
                    hi = mid;
                } else if gid > e {
                    lo = mid + 1;
                } else {
                    let start_cov = be_u16_at(raw, p + 4)?;
                    return Some(start_cov.wrapping_add(gid - s));
                }
            }
            None
        }
        _ => None,
    }
}

/// Represents `ClassRange` (class range) in `otl_common`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassRange {
    pub start_gid: u16,
    pub end_gid: u16,
    pub class_id: u16,
}

/// Enumerates `ClassDefTable` variants for `otl_common`.
#[derive(Debug, Clone)]
pub enum ClassDefTable {
    Empty,
    Format1 { start_gid: u16, classes: Vec<u16> },
    Format2 { ranges: Vec<ClassRange> },
}

impl ClassDefTable {
    /// Executes `parse` on `ClassDefTable`.
    pub fn parse(raw: &[u8], off: usize) -> Option<Self> {
        let fmt = be_u16_at(raw, off)?;
        match fmt {
            1 => {
                let start_gid = be_u16_at(raw, off + 2)?;
                let cnt = be_u16_at(raw, off + 4)? as usize;
                let end = off.checked_add(6 + cnt.checked_mul(2)?)?;
                if end > raw.len() {
                    return None;
                }
                let mut classes = Vec::with_capacity(cnt);
                for i in 0..cnt {
                    classes.push(be_u16_at(raw, off + 6 + i * 2)?);
                }
                Some(ClassDefTable::Format1 { start_gid, classes })
            }
            2 => {
                let cnt = be_u16_at(raw, off + 2)? as usize;
                let end = off.checked_add(4 + cnt.checked_mul(6)?)?;
                if end > raw.len() {
                    return None;
                }
                let mut ranges = Vec::with_capacity(cnt);
                for i in 0..cnt {
                    let p = off + 4 + i * 6;
                    let s = be_u16_at(raw, p)?;
                    let e = be_u16_at(raw, p + 2)?;
                    let c = be_u16_at(raw, p + 4)?;
                    if s <= e {
                        ranges.push(ClassRange {
                            start_gid: s,
                            end_gid: e,
                            class_id: c,
                        });
                    }
                }
                Some(ClassDefTable::Format2 { ranges })
            }
            _ => None,
        }
    }

    /// Executes `class_of` on `ClassDefTable`.
    #[inline]
    pub fn class_of(&self, gid: u16) -> u16 {
        match self {
            ClassDefTable::Empty => 0,
            ClassDefTable::Format1 { start_gid, classes } => {
                if gid < *start_gid {
                    0
                } else {
                    classes
                        .get((gid - *start_gid) as usize)
                        .copied()
                        .unwrap_or(0)
                }
            }
            ClassDefTable::Format2 { ranges } => ranges
                .binary_search_by(|r| {
                    if gid < r.start_gid {
                        std::cmp::Ordering::Greater
                    } else if gid > r.end_gid {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .ok()
                .map(|idx| ranges[idx].class_id)
                .unwrap_or(0),
        }
    }
}

/// Computes or performs `class_of_inline` in `otl_common`.
#[inline]
pub fn class_of_inline(raw: &[u8], off: usize, gid: u16) -> u16 {
    let Some(fmt) = be_u16_at(raw, off) else {
        return 0;
    };
    match fmt {
        1 => {
            let Some(start_gid) = be_u16_at(raw, off + 2) else {
                return 0;
            };
            let Some(cnt) = be_u16_at(raw, off + 4) else {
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
            let cnt = cnt as usize;
            let base = off + 4;
            if base
                .checked_add(cnt.saturating_mul(6))
                .is_none_or(|e| e > raw.len())
            {
                return 0;
            }
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = base + mid * 6;
                let s = be_u16_at(raw, p).unwrap_or(0);
                let e = be_u16_at(raw, p + 2).unwrap_or(0);
                if gid < s {
                    hi = mid;
                } else if gid > e {
                    lo = mid + 1;
                } else {
                    return be_u16_at(raw, p + 4).unwrap_or(0);
                }
            }
            0
        }
        _ => 0,
    }
}

/// Enumerates `GlyphClass` variants for `otl_common`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum GlyphClass {
    Unclassified = 0,
    Base = 1,
    Ligature = 2,
    Mark = 3,
    Component = 4,
}

/// Represents `GdefTable` (gdef table) in `otl_common`.
#[derive(Debug, Clone)]
pub struct GdefTable {
    glyph_classes: ClassDefTable,
    mark_attach_classes: ClassDefTable,
    mark_glyph_sets: Vec<CoverageTable>,
    lig_caret_raw: Vec<u8>,
    lig_caret_off: Option<usize>,
}

impl Default for GdefTable {
    fn default() -> Self {
        Self {
            glyph_classes: ClassDefTable::Empty,
            mark_attach_classes: ClassDefTable::Empty,
            mark_glyph_sets: Vec::new(),
            lig_caret_raw: Vec::new(),
            lig_caret_off: None,
        }
    }
}

impl GdefTable {
    /// Executes `parse` on `GdefTable`.
    pub fn parse(raw: &[u8]) -> Option<Self> {
        if raw.len() < 12 {
            return None;
        }
        let major = be_u16_at(raw, 0)?;
        let minor = be_u16_at(raw, 2)?;
        if major != 1 {
            return None;
        }
        let glyph_cls_off = be_u16_at(raw, 4)? as usize;
        let lig_caret_off = be_u16_at(raw, 8)? as usize;
        let mark_attach_off = be_u16_at(raw, 10)? as usize;

        let glyph_classes = if glyph_cls_off != 0 {
            ClassDefTable::parse(raw, glyph_cls_off).unwrap_or(ClassDefTable::Empty)
        } else {
            ClassDefTable::Empty
        };
        let mark_attach_classes = if mark_attach_off != 0 {
            ClassDefTable::parse(raw, mark_attach_off).unwrap_or(ClassDefTable::Empty)
        } else {
            ClassDefTable::Empty
        };

        let mut mark_glyph_sets = Vec::new();
        if minor >= 2 && raw.len() >= 14 {
            let mgs_off = be_u16_at(raw, 12).unwrap_or(0) as usize;
            if mgs_off != 0 && mgs_off + 4 <= raw.len() {
                let fmt = be_u16_at(raw, mgs_off).unwrap_or(0);
                let set_cnt = be_u16_at(raw, mgs_off + 2).unwrap_or(0) as usize;
                if fmt == 1 && mgs_off + 4 + set_cnt.saturating_mul(4) <= raw.len() {
                    for s in 0..set_cnt.min(64) {
                        let cov_rel = be_u32_at(raw, mgs_off + 4 + s * 4).unwrap_or(0) as usize;
                        if cov_rel != 0 {
                            if let Some(cov) = CoverageTable::parse(raw, mgs_off + cov_rel) {
                                mark_glyph_sets.push(cov);
                            }
                        }
                    }
                }
            }
        }

        Some(Self {
            glyph_classes,
            mark_attach_classes,
            mark_glyph_sets,
            lig_caret_raw: if lig_caret_off != 0 {
                raw.to_vec()
            } else {
                Vec::new()
            },
            lig_caret_off: (lig_caret_off != 0 && lig_caret_off < raw.len())
                .then_some(lig_caret_off),
        })
    }

    /// Executes `glyph_class` on `GdefTable`.
    #[inline]
    pub fn glyph_class(&self, gid: u16) -> GlyphClass {
        match self.glyph_classes.class_of(gid) {
            1 => GlyphClass::Base,
            2 => GlyphClass::Ligature,
            3 => GlyphClass::Mark,
            4 => GlyphClass::Component,
            _ => GlyphClass::Unclassified,
        }
    }

    /// Executes `mark_attach_class` on `GdefTable`.
    #[inline]
    pub fn mark_attach_class(&self, gid: u16) -> u16 {
        self.mark_attach_classes.class_of(gid)
    }

    /// Executes `mark_set_contains` on `GdefTable`.
    #[inline]
    pub fn mark_set_contains(&self, set_idx: u16, gid: u16) -> bool {
        self.mark_glyph_sets
            .get(set_idx as usize)
            .and_then(|c| c.coverage_index(gid))
            .is_some()
    }

    /// Executes `ligature_caret_coords` on `GdefTable`.
    pub fn ligature_caret_coords(&self, gid: u16) -> Vec<i16> {
        let Some(base) = self.lig_caret_off else {
            return Vec::new();
        };
        let raw = &self.lig_caret_raw;
        let Some(cov_rel) = be_u16_at(raw, base) else {
            return Vec::new();
        };
        let Some(cov_idx) = coverage_index_inline(raw, base + (cov_rel as usize), gid) else {
            return Vec::new();
        };
        let lig_cnt = be_u16_at(raw, base + 2).unwrap_or(0);
        if cov_idx >= lig_cnt {
            return Vec::new();
        }
        let Some(lig_glyph_rel) = be_u16_at(raw, base + 4 + (cov_idx as usize) * 2) else {
            return Vec::new();
        };
        let lg_off = base + (lig_glyph_rel as usize);
        let caret_cnt = be_u16_at(raw, lg_off).unwrap_or(0) as usize;
        let mut coords = Vec::with_capacity(caret_cnt.min(16));
        for i in 0..caret_cnt.min(16) {
            if let Some(cv_rel) = be_u16_at(raw, lg_off + 2 + i * 2) {
                let cv_off = lg_off + (cv_rel as usize);
                let fmt = be_u16_at(raw, cv_off).unwrap_or(0);
                if (fmt == 1 || fmt == 3) && cv_off + 4 <= raw.len() {
                    if let Some(coord) = be_i16_at(raw, cv_off + 2) {
                        coords.push(coord);
                    }
                }
            }
        }
        coords
    }
}

/// Represents `LookupFlags` (lookup flags) in `otl_common`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LookupFlags {
    pub raw: u16,
    pub mark_filtering_set: Option<u16>,
}

impl LookupFlags {
    /// Constant `RIGHT_TO_LEFT` (RIGHT TO LEFT).
    pub const RIGHT_TO_LEFT: u16 = 0x0001;
    /// Constant `IGNORE_BASE_GLYPHS` (IGNORE BASE GLYPHS).
    pub const IGNORE_BASE_GLYPHS: u16 = 0x0002;
    /// Constant `IGNORE_LIGATURES` (IGNORE LIGATURES).
    pub const IGNORE_LIGATURES: u16 = 0x0004;
    /// Constant `IGNORE_MARKS` (IGNORE MARKS).
    pub const IGNORE_MARKS: u16 = 0x0008;
    /// Constant `USE_MARK_FILTERING_SET` (USE MARK FILTERING SET).
    pub const USE_MARK_FILTERING_SET: u16 = 0x0010;

    /// Returns whether `LookupFlags` satisfies `is_rtl`.
    #[inline]
    pub const fn is_rtl(self) -> bool {
        (self.raw & Self::RIGHT_TO_LEFT) != 0
    }

    /// Executes `ignore_marks` on `LookupFlags`.
    #[inline]
    pub const fn ignore_marks(self) -> bool {
        (self.raw & Self::IGNORE_MARKS) != 0
    }

    /// Executes `should_skip_glyph` on `LookupFlags`.
    #[inline]
    pub fn should_skip_glyph(self, gdef: Option<&GdefTable>, gid: u16) -> bool {
        if (self.raw & 0xFF1E) == 0 {
            return false;
        }
        let Some(gd) = gdef else {
            return false;
        };
        let cls = gd.glyph_class(gid);
        if (self.raw & Self::IGNORE_BASE_GLYPHS) != 0 && cls == GlyphClass::Base {
            return true;
        }
        if (self.raw & Self::IGNORE_LIGATURES) != 0 && cls == GlyphClass::Ligature {
            return true;
        }
        if (self.raw & Self::IGNORE_MARKS) != 0 && cls == GlyphClass::Mark {
            return true;
        }
        if cls == GlyphClass::Mark {
            let mat = self.raw >> 8;
            if mat != 0 && gd.mark_attach_class(gid) != mat {
                return true;
            }
            if (self.raw & Self::USE_MARK_FILTERING_SET) != 0 {
                if let Some(set_idx) = self.mark_filtering_set {
                    if !gd.mark_set_contains(set_idx, gid) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Represents `LookupRecordMeta` (lookup record meta) in `otl_common`.
#[derive(Debug, Clone)]
pub struct LookupRecordMeta {
    pub lookup_type: u16,
    pub flags: LookupFlags,
    pub subtable_offsets: Vec<usize>,
}

/// Represents `OtlHeader` (otl header) in `otl_common`.
#[derive(Debug, Clone)]
pub struct OtlHeader {
    pub script_list_off: usize,
    pub feature_list_off: usize,
    pub lookup_list_off: usize,
}

impl OtlHeader {
    /// Executes `parse` on `OtlHeader`.
    pub fn parse(raw: &[u8]) -> Option<Self> {
        if raw.len() < 10 {
            return None;
        }
        let major = be_u16_at(raw, 0)?;
        if major != 1 {
            return None;
        }
        let script_list_off = be_u16_at(raw, 4)? as usize;
        let feature_list_off = be_u16_at(raw, 6)? as usize;
        let lookup_list_off = be_u16_at(raw, 8)? as usize;
        if script_list_off >= raw.len()
            || feature_list_off >= raw.len()
            || lookup_list_off >= raw.len()
        {
            return None;
        }
        Some(Self {
            script_list_off,
            feature_list_off,
            lookup_list_off,
        })
    }

    /// Executes `collect_active_lookups` on `OtlHeader`.
    pub fn collect_active_lookups(
        &self,
        raw: &[u8],
        script_tag: SfntTag,
        lang_tag: Option<SfntTag>,
        wanted_features: &[SfntTag],
    ) -> Vec<(u16, SfntTag)> {
        if wanted_features.is_empty() {
            return Vec::new();
        }
        let feature_indices = self.resolve_langsys_features(raw, script_tag, lang_tag);
        let feat_base = self.feature_list_off;
        let feat_cnt = be_u16_at(raw, feat_base).unwrap_or(0) as usize;
        if feat_base + 2 + feat_cnt.saturating_mul(6) > raw.len() {
            return Vec::new();
        }

        let mut lookup_pairs: Vec<(u16, SfntTag)> = Vec::new();
        for f_idx in feature_indices {
            let fi = f_idx as usize;
            if fi >= feat_cnt {
                continue;
            }
            let rec = feat_base + 2 + fi * 6;
            let f_tag = SfntTag(be_u32_at(raw, rec).unwrap_or(0));
            if !wanted_features.contains(&f_tag) {
                continue;
            }
            let f_rel = be_u16_at(raw, rec + 4).unwrap_or(0) as usize;
            let f_off = feat_base + f_rel;
            let l_cnt = be_u16_at(raw, f_off + 2).unwrap_or(0) as usize;
            if f_off + 4 + l_cnt.saturating_mul(2) > raw.len() {
                continue;
            }
            for k in 0..l_cnt {
                if let Some(l_idx) = be_u16_at(raw, f_off + 4 + k * 2) {
                    if !lookup_pairs.iter().any(|&(existing, _)| existing == l_idx) {
                        lookup_pairs.push((l_idx, f_tag));
                    }
                }
            }
        }
        lookup_pairs.sort_by_key(|p| p.0);
        lookup_pairs
    }

    /// Executes `list_feature_tags` on `OtlHeader`.
    pub fn list_feature_tags(&self, raw: &[u8]) -> Vec<SfntTag> {
        let feat_base = self.feature_list_off;
        let feat_cnt = be_u16_at(raw, feat_base).unwrap_or(0) as usize;
        if feat_base + 2 + feat_cnt.saturating_mul(6) > raw.len() {
            return Vec::new();
        }
        let mut tags = Vec::with_capacity(feat_cnt.min(128));
        for i in 0..feat_cnt.min(256) {
            let t = SfntTag(be_u32_at(raw, feat_base + 2 + i * 6).unwrap_or(0));
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        tags
    }

    fn resolve_langsys_features(
        &self,
        raw: &[u8],
        script_tag: SfntTag,
        lang_tag: Option<SfntTag>,
    ) -> Vec<u16> {
        let sb = self.script_list_off;
        let sc_cnt = be_u16_at(raw, sb).unwrap_or(0) as usize;
        if sb + 2 + sc_cnt.saturating_mul(6) > raw.len() || sc_cnt == 0 {
            return Vec::new();
        }

        let dflt = SfntTag::from_bytes(*b"DFLT");
        let latn = SfntTag::from_bytes(*b"latn");
        let mut chosen_script_rel: Option<usize> = None;

        for target in [script_tag, dflt, latn] {
            for i in 0..sc_cnt {
                let rec = sb + 2 + i * 6;
                if SfntTag(be_u32_at(raw, rec).unwrap_or(0)) == target {
                    chosen_script_rel = Some(be_u16_at(raw, rec + 4).unwrap_or(0) as usize);
                    break;
                }
            }
            if chosen_script_rel.is_some() {
                break;
            }
        }
        let script_rel =
            chosen_script_rel.unwrap_or_else(|| be_u16_at(raw, sb + 6).unwrap_or(0) as usize);
        let sc_off = sb + script_rel;
        if sc_off + 4 > raw.len() {
            return Vec::new();
        }
        let def_lang_rel = be_u16_at(raw, sc_off).unwrap_or(0) as usize;
        let lang_cnt = be_u16_at(raw, sc_off + 2).unwrap_or(0) as usize;

        let mut lang_off_opt: Option<usize> = None;
        if let Some(wanted_lang) = lang_tag {
            if sc_off + 4 + lang_cnt.saturating_mul(6) <= raw.len() {
                for i in 0..lang_cnt {
                    let rec = sc_off + 4 + i * 6;
                    if SfntTag(be_u32_at(raw, rec).unwrap_or(0)) == wanted_lang {
                        let rel = be_u16_at(raw, rec + 4).unwrap_or(0) as usize;
                        lang_off_opt = Some(sc_off + rel);
                        break;
                    }
                }
            }
        }
        if lang_off_opt.is_none() {
            if def_lang_rel != 0 {
                lang_off_opt = Some(sc_off + def_lang_rel);
            } else if lang_cnt > 0 && sc_off + 10 <= raw.len() {
                let rel = be_u16_at(raw, sc_off + 8).unwrap_or(0) as usize;
                lang_off_opt = Some(sc_off + rel);
            }
        }

        let Some(ls_off) = lang_off_opt else {
            return Vec::new();
        };
        if ls_off + 6 > raw.len() {
            return Vec::new();
        }
        let req_feat = be_u16_at(raw, ls_off + 2).unwrap_or(0xFFFF);
        let feat_idx_cnt = be_u16_at(raw, ls_off + 4).unwrap_or(0) as usize;
        if ls_off + 6 + feat_idx_cnt.saturating_mul(2) > raw.len() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(feat_idx_cnt + 1);
        if req_feat != 0xFFFF {
            out.push(req_feat);
        }
        for i in 0..feat_idx_cnt {
            if let Some(fi) = be_u16_at(raw, ls_off + 6 + i * 2) {
                out.push(fi);
            }
        }
        out
    }

    /// Executes `parse_lookup` on `OtlHeader`.
    pub fn parse_lookup(&self, raw: &[u8], lookup_index: u16) -> Option<LookupRecordMeta> {
        let lb = self.lookup_list_off;
        let cnt = be_u16_at(raw, lb)? as usize;
        if (lookup_index as usize) >= cnt {
            return None;
        }
        let l_rel = be_u16_at(raw, lb + 2 + (lookup_index as usize) * 2)? as usize;
        let l_off = lb.checked_add(l_rel)?;
        let lookup_type = be_u16_at(raw, l_off)?;
        let flag_raw = be_u16_at(raw, l_off + 2)?;
        let sub_cnt = be_u16_at(raw, l_off + 4)? as usize;
        if l_off.checked_add(6 + sub_cnt.checked_mul(2)?)? > raw.len() {
            return None;
        }
        let mut subtable_offsets = Vec::with_capacity(sub_cnt);
        for i in 0..sub_cnt {
            let s_rel = be_u16_at(raw, l_off + 6 + i * 2)? as usize;
            let s_off = l_off.checked_add(s_rel)?;
            if s_off < raw.len() {
                subtable_offsets.push(s_off);
            }
        }
        let mfs = if (flag_raw & LookupFlags::USE_MARK_FILTERING_SET) != 0 {
            be_u16_at(raw, l_off + 6 + sub_cnt * 2)
        } else {
            None
        };
        Some(LookupRecordMeta {
            lookup_type,
            flags: LookupFlags {
                raw: flag_raw,
                mark_filtering_set: mfs,
            },
            subtable_offsets,
        })
    }
}
