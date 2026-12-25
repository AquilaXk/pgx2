#![forbid(unsafe_code)]

use crate::sfnt::{be_i16_at, be_u16_at, be_u24_at, be_u32_at, FontError, SfntTag};

/// Represents `CmapSegment4` (cmap segment 4) in `cmap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CmapSegment4 {
    pub start_code: u16,
    pub end_code: u16,
    pub id_delta: i16,
    pub id_range_offset: u16,
    pub range_word_pos: usize,
}

/// Represents `CmapGroup12` (cmap group 12) in `cmap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CmapGroup12 {
    pub start_code: u32,
    pub end_code: u32,
    pub start_glyph: u32,
}

/// Represents `UvsDefaultRange` (uvs default range) in `cmap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UvsDefaultRange {
    pub start_unicode: u32,
    pub additional_count: u8,
}

/// Represents `UvsNonDefaultMap` (uvs non default map) in `cmap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UvsNonDefaultMap {
    pub unicode_value: u32,
    pub glyph_id: u16,
}

/// Represents `UvsSelectorRecord` (uvs selector record) in `cmap`.
#[derive(Debug, Clone)]
pub struct UvsSelectorRecord {
    pub var_selector: u32,
    pub default_ranges: Vec<UvsDefaultRange>,
    pub non_default_maps: Vec<UvsNonDefaultMap>,
}

/// Enumerates `UvsLookup` variants for `cmap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UvsLookup {
    DefaultBaseGlyph,
    VariantGlyph(u16),
    Unmapped,
}

/// Represents `GlyphMap` (glyph map) in `cmap`.
#[derive(Debug, Clone)]
pub struct GlyphMap {
    ascii_lut: [u16; 256],
    bmp_page_mask: [u64; 32],
    fmt0_table: Option<[u8; 256]>,
    fmt4_segments: Vec<CmapSegment4>,
    fmt4_raw: Vec<u8>,
    fmt6_first: u16,
    fmt6_glyphs: Vec<u16>,
    fmt12_groups: Vec<CmapGroup12>,
    fmt13_groups: Vec<CmapGroup12>,
    uvs_selectors: Vec<UvsSelectorRecord>,
}

impl Default for GlyphMap {
    fn default() -> Self {
        Self {
            ascii_lut: [0u16; 256],
            bmp_page_mask: [0u64; 32],
            fmt0_table: None,
            fmt4_segments: Vec::new(),
            fmt4_raw: Vec::new(),
            fmt6_first: 0,
            fmt6_glyphs: Vec::new(),
            fmt12_groups: Vec::new(),
            fmt13_groups: Vec::new(),
            uvs_selectors: Vec::new(),
        }
    }
}

impl GlyphMap {
    /// Executes `parse` on `GlyphMap`.
    pub fn parse(cmap: &[u8]) -> Result<Self, FontError> {
        if cmap.len() < 4 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CMAP,
                detail: "cmap header under 4 bytes",
            });
        }
        let num_tables = be_u16_at(cmap, 2).unwrap_or(0) as usize;
        if 4 + num_tables * 8 > cmap.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CMAP,
                detail: "cmap encoding directory out of bounds",
            });
        }

        let mut best_fmt4_off: Option<(u8, usize)> = None;
        let mut best_fmt6_off: Option<(u8, usize)> = None;
        let mut best_fmt12_off: Option<(u8, usize)> = None;
        let mut best_fmt13_off: Option<usize> = None;
        let mut best_fmt0_off: Option<usize> = None;
        let mut best_fmt14_off: Option<usize> = None;

        for i in 0..num_tables {
            let rec = 4 + i * 8;
            let platform_id = be_u16_at(cmap, rec).unwrap_or(0);
            let encoding_id = be_u16_at(cmap, rec + 2).unwrap_or(0);
            let sub_off = be_u32_at(cmap, rec + 4).unwrap_or(0) as usize;
            let fmt = match be_u16_at(cmap, sub_off) {
                Some(f) => f,
                None => continue,
            };

            let rank = encoding_priority(platform_id, encoding_id);
            match fmt {
                0 => {
                    if best_fmt0_off.is_none() {
                        best_fmt0_off = Some(sub_off);
                    }
                }
                4 => {
                    if best_fmt4_off.is_none_or(|(r, _)| rank > r) {
                        best_fmt4_off = Some((rank, sub_off));
                    }
                }
                6 => {
                    if best_fmt6_off.is_none_or(|(r, _)| rank > r) {
                        best_fmt6_off = Some((rank, sub_off));
                    }
                }
                12 => {
                    if best_fmt12_off.is_none_or(|(r, _)| rank > r) {
                        best_fmt12_off = Some((rank, sub_off));
                    }
                }
                13 => {
                    if best_fmt13_off.is_none() {
                        best_fmt13_off = Some(sub_off);
                    }
                }
                14 if (best_fmt14_off.is_none() || (platform_id == 0 && encoding_id == 5)) => {
                    best_fmt14_off = Some(sub_off);
                }
                _ => {}
            }
        }

        let mut map = Self::default();

        if let Some((_, off)) = best_fmt12_off {
            map.fmt12_groups = parse_segmented_groups(cmap, off)?;
        }
        if let Some(off) = best_fmt13_off {
            map.fmt13_groups = parse_segmented_groups(cmap, off)?;
        }
        if let Some((_, off)) = best_fmt4_off {
            let (segs, raw) = parse_format4(cmap, off)?;
            map.fmt4_segments = segs;
            map.fmt4_raw = raw;
        }
        if let Some((_, off)) = best_fmt6_off {
            let (first, glyphs) = parse_format6(cmap, off)?;
            map.fmt6_first = first;
            map.fmt6_glyphs = glyphs;
        }
        if let Some(off) = best_fmt0_off {
            map.fmt0_table = parse_format0(cmap, off);
        }
        if let Some(off) = best_fmt14_off {
            map.uvs_selectors = parse_format14(cmap, off)?;
        }

        map.rebuild_fast_indices();
        Ok(map)
    }

    fn rebuild_fast_indices(&mut self) {
        self.bmp_page_mask = [0u64; 32];
        for g in &self.fmt12_groups {
            let s = g.start_code.min(0xFFFF);
            let e = g.end_code.min(0xFFFF);
            if s <= e && g.start_code <= 0xFFFF {
                mark_bmp_pages(&mut self.bmp_page_mask, s as u16, e as u16);
            }
        }
        for g in &self.fmt13_groups {
            let s = g.start_code.min(0xFFFF);
            let e = g.end_code.min(0xFFFF);
            if s <= e && g.start_code <= 0xFFFF {
                mark_bmp_pages(&mut self.bmp_page_mask, s as u16, e as u16);
            }
        }
        for seg in &self.fmt4_segments {
            mark_bmp_pages(&mut self.bmp_page_mask, seg.start_code, seg.end_code);
        }
        if !self.fmt6_glyphs.is_empty() {
            let end = self
                .fmt6_first
                .saturating_add((self.fmt6_glyphs.len() - 1) as u16);
            mark_bmp_pages(&mut self.bmp_page_mask, self.fmt6_first, end);
        }
        if self.fmt0_table.is_some() {
            mark_bmp_pages(&mut self.bmp_page_mask, 0, 255);
        }

        for cp in 0u32..256u32 {
            self.ascii_lut[cp as usize] = self.lookup_slow(cp);
        }
    }

    /// Executes `lookup` on `GlyphMap`.
    #[inline]
    pub fn lookup(&self, ch: char) -> u16 {
        self.lookup_codepoint(ch as u32)
    }

    /// Executes `lookup_unindexed_slow` on `GlyphMap`.
    #[inline]
    pub fn lookup_unindexed_slow(&self, ch: char) -> u16 {
        self.lookup_slow(ch as u32)
    }

    /// Executes `lookup_codepoint` on `GlyphMap`.
    #[inline]
    pub fn lookup_codepoint(&self, cp: u32) -> u16 {
        if cp < 256 {
            return self.ascii_lut[cp as usize];
        }
        if cp <= 0xFFFF {
            let page = (cp >> 5) as usize;
            let word = page >> 6;
            let bit = page & 63;
            if (self.bmp_page_mask[word] & (1u64 << bit)) == 0 {
                return 0;
            }
        }
        self.lookup_slow(cp)
    }

    fn lookup_slow(&self, cp: u32) -> u16 {
        if !self.fmt12_groups.is_empty() {
            if let Ok(idx) = self.fmt12_groups.binary_search_by(|g| {
                if cp < g.start_code {
                    std::cmp::Ordering::Greater
                } else if cp > g.end_code {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            }) {
                let g = &self.fmt12_groups[idx];
                let gid = g.start_glyph.wrapping_add(cp - g.start_code);
                if gid <= 0xFFFF {
                    return gid as u16;
                }
            }
        }

        if cp <= 0xFFFF {
            let cp16 = cp as u16;
            if !self.fmt4_segments.is_empty() {
                if let Ok(idx) = self.fmt4_segments.binary_search_by(|s| {
                    if cp16 < s.start_code {
                        std::cmp::Ordering::Greater
                    } else if cp16 > s.end_code {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Equal
                    }
                }) {
                    let seg = &self.fmt4_segments[idx];
                    if seg.id_range_offset == 0 {
                        return cp16.wrapping_add(seg.id_delta as u16);
                    }
                    let word_off = seg.range_word_pos
                        + (seg.id_range_offset as usize)
                        + ((cp16 - seg.start_code) as usize) * 2;
                    if let Some(raw_gid) = be_u16_at(&self.fmt4_raw, word_off) {
                        if raw_gid != 0 {
                            return raw_gid.wrapping_add(seg.id_delta as u16);
                        }
                    }
                }
            }

            if !self.fmt6_glyphs.is_empty() && cp16 >= self.fmt6_first {
                let rel = (cp16 - self.fmt6_first) as usize;
                if let Some(&gid) = self.fmt6_glyphs.get(rel) {
                    if gid != 0 {
                        return gid;
                    }
                }
            }

            if cp16 < 256 {
                if let Some(tbl) = &self.fmt0_table {
                    let gid = tbl[cp16 as usize] as u16;
                    if gid != 0 {
                        return gid;
                    }
                }
            }
        }

        if !self.fmt13_groups.is_empty() {
            if let Ok(idx) = self.fmt13_groups.binary_search_by(|g| {
                if cp < g.start_code {
                    std::cmp::Ordering::Greater
                } else if cp > g.end_code {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            }) {
                return (self.fmt13_groups[idx].start_glyph & 0xFFFF) as u16;
            }
        }

        0
    }

    /// Executes `lookup_variation` on `GlyphMap`.
    pub fn lookup_variation(&self, base: char, variation_selector: char) -> UvsLookup {
        let vs = variation_selector as u32;
        let base_cp = base as u32;
        let rec_idx = match self
            .uvs_selectors
            .binary_search_by_key(&vs, |r| r.var_selector)
        {
            Ok(i) => i,
            Err(_) => return UvsLookup::Unmapped,
        };
        let rec = &self.uvs_selectors[rec_idx];
        if let Ok(m_idx) = rec
            .non_default_maps
            .binary_search_by_key(&base_cp, |m| m.unicode_value)
        {
            return UvsLookup::VariantGlyph(rec.non_default_maps[m_idx].glyph_id);
        }
        if rec
            .default_ranges
            .binary_search_by(|r| {
                let end = r.start_unicode + (r.additional_count as u32);
                if base_cp < r.start_unicode {
                    std::cmp::Ordering::Greater
                } else if base_cp > end {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
        {
            return UvsLookup::DefaultBaseGlyph;
        }
        UvsLookup::Unmapped
    }

    /// Executes `resolve_with_optional_vs` on `GlyphMap`.
    #[inline]
    pub fn resolve_with_optional_vs(&self, base: char, vs: Option<char>) -> u16 {
        if let Some(sel) = vs {
            if let UvsLookup::VariantGlyph(gid) = self.lookup_variation(base, sel) {
                if gid != 0 {
                    return gid;
                }
            }
        }
        self.lookup(base)
    }

    /// Returns whether `GlyphMap` satisfies `has_format12`.
    pub fn has_format12(&self) -> bool {
        !self.fmt12_groups.is_empty()
    }

    /// Returns whether `GlyphMap` satisfies `has_format4`.
    pub fn has_format4(&self) -> bool {
        !self.fmt4_segments.is_empty()
    }

    /// Returns whether `GlyphMap` satisfies `has_uvs`.
    pub fn has_uvs(&self) -> bool {
        !self.uvs_selectors.is_empty()
    }

    /// Executes `mapped_bmp_page_count` on `GlyphMap`.
    pub fn mapped_bmp_page_count(&self) -> u32 {
        self.bmp_page_mask.iter().map(|w| w.count_ones()).sum()
    }
}

#[inline]
fn encoding_priority(platform_id: u16, encoding_id: u16) -> u8 {
    match (platform_id, encoding_id) {
        (0, 4) | (3, 10) => 50,
        (0, 3) | (0, 6) | (3, 1) => 40,
        (0, _) => 30,
        (3, 0) => 20,
        (1, 0) => 10,
        _ => 1,
    }
}

#[inline]
fn mark_bmp_pages(mask: &mut [u64; 32], start: u16, end: u16) {
    let p0 = (start >> 5) as usize;
    let p1 = (end >> 5) as usize;
    for p in p0..=p1.min(2047) {
        mask[p >> 6] |= 1u64 << (p & 63);
    }
}

fn parse_format0(cmap: &[u8], off: usize) -> Option<[u8; 256]> {
    let len = be_u16_at(cmap, off + 2)? as usize;
    if len < 262 || off.checked_add(262)? > cmap.len() {
        return None;
    }
    let mut arr = [0u8; 256];
    arr.copy_from_slice(&cmap[off + 6..off + 262]);
    Some(arr)
}

fn parse_format6(cmap: &[u8], off: usize) -> Result<(u16, Vec<u16>), FontError> {
    let first = be_u16_at(cmap, off + 6).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "truncated format 6 firstCode",
    })?;
    let count = be_u16_at(cmap, off + 8).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "truncated format 6 entryCount",
    })? as usize;
    let base = off + 10;
    let end = base.checked_add(count * 2).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "format 6 overflow",
    })?;
    if end > cmap.len() {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CMAP,
            detail: "format 6 glyph array out of bounds",
        });
    }
    let mut glyphs = Vec::with_capacity(count);
    for i in 0..count {
        glyphs.push(be_u16_at(cmap, base + i * 2).unwrap_or(0));
    }
    Ok((first, glyphs))
}

fn parse_format4(cmap: &[u8], off: usize) -> Result<(Vec<CmapSegment4>, Vec<u8>), FontError> {
    let sub_len = be_u16_at(cmap, off + 2).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "truncated format 4 length",
    })? as usize;
    let end = off.checked_add(sub_len).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "format 4 length overflow",
    })?;
    if sub_len < 16 || end > cmap.len() {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CMAP,
            detail: "format 4 subtable out of bounds",
        });
    }
    let sub = &cmap[off..end];
    let seg_count_x2 = be_u16_at(sub, 6).unwrap_or(0) as usize;
    if seg_count_x2 == 0 || !seg_count_x2.is_multiple_of(2) {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CMAP,
            detail: "invalid format 4 segCountX2",
        });
    }
    let seg_count = seg_count_x2 / 2;
    let end_base = 14usize;
    let start_base = end_base + seg_count_x2 + 2;
    let delta_base = start_base + seg_count_x2;
    let range_base = delta_base + seg_count_x2;
    if range_base + seg_count_x2 > sub.len() {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CMAP,
            detail: "format 4 segment arrays truncated",
        });
    }
    let mut segs = Vec::with_capacity(seg_count);
    for s in 0..seg_count {
        let end_code = be_u16_at(sub, end_base + s * 2).unwrap_or(0xFFFF);
        let start_code = be_u16_at(sub, start_base + s * 2).unwrap_or(0xFFFF);
        let id_delta = be_i16_at(sub, delta_base + s * 2).unwrap_or(0);
        let id_range_offset = be_u16_at(sub, range_base + s * 2).unwrap_or(0);
        if start_code <= end_code && !(start_code == 0xFFFF && end_code == 0xFFFF) {
            segs.push(CmapSegment4 {
                start_code,
                end_code,
                id_delta,
                id_range_offset,
                range_word_pos: range_base + s * 2,
            });
        }
    }
    segs.sort_by_key(|s| s.start_code);
    Ok((segs, sub.to_vec()))
}

fn parse_segmented_groups(cmap: &[u8], off: usize) -> Result<Vec<CmapGroup12>, FontError> {
    let sub_len = be_u32_at(cmap, off + 4).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "truncated format 12/13 length",
    })? as usize;
    let n_groups = be_u32_at(cmap, off + 12).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "truncated format 12/13 numGroups",
    })? as usize;
    let base = off + 16;
    let needed = base
        .checked_add(n_groups.saturating_mul(12))
        .ok_or(FontError::CorruptTable {
            tag: SfntTag::CMAP,
            detail: "format 12/13 group size overflow",
        })?;
    if sub_len < 16 || needed > cmap.len() {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CMAP,
            detail: "format 12/13 groups out of bounds",
        });
    }
    let mut groups = Vec::with_capacity(n_groups);
    for i in 0..n_groups {
        let g = base + i * 12;
        let start_code = be_u32_at(cmap, g).unwrap_or(0);
        let end_code = be_u32_at(cmap, g + 4).unwrap_or(0);
        let start_glyph = be_u32_at(cmap, g + 8).unwrap_or(0);
        if start_code <= end_code {
            groups.push(CmapGroup12 {
                start_code,
                end_code,
                start_glyph,
            });
        }
    }
    groups.sort_by_key(|g| g.start_code);
    Ok(groups)
}

fn parse_format14(cmap: &[u8], off: usize) -> Result<Vec<UvsSelectorRecord>, FontError> {
    let sub_len = be_u32_at(cmap, off + 2).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "truncated format 14 length",
    })? as usize;
    let n_records = be_u32_at(cmap, off + 6).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "truncated format 14 numVarSelectorRecords",
    })? as usize;
    let sub_end = off.checked_add(sub_len).ok_or(FontError::CorruptTable {
        tag: SfntTag::CMAP,
        detail: "format 14 length overflow",
    })?;
    if sub_end > cmap.len() || off + 10 + n_records.saturating_mul(11) > sub_end {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CMAP,
            detail: "format 14 selector records out of bounds",
        });
    }
    let mut out = Vec::with_capacity(n_records.min(1024));
    for i in 0..n_records.min(1024) {
        let r = off + 10 + i * 11;
        let var_selector = be_u24_at(cmap, r).unwrap_or(0);
        let def_off = be_u32_at(cmap, r + 3).unwrap_or(0) as usize;
        let non_def_off = be_u32_at(cmap, r + 7).unwrap_or(0) as usize;

        let mut default_ranges = Vec::new();
        if def_off != 0 && off + def_off + 4 <= sub_end {
            let dbase = off + def_off;
            let cnt = be_u32_at(cmap, dbase).unwrap_or(0) as usize;
            if dbase + 4 + cnt.saturating_mul(4) <= sub_end {
                default_ranges.reserve(cnt);
                for k in 0..cnt {
                    let p = dbase + 4 + k * 4;
                    default_ranges.push(UvsDefaultRange {
                        start_unicode: be_u24_at(cmap, p).unwrap_or(0),
                        additional_count: cmap[p + 3],
                    });
                }
                default_ranges.sort_by_key(|x| x.start_unicode);
            }
        }

        let mut non_default_maps = Vec::new();
        if non_def_off != 0 && off + non_def_off + 4 <= sub_end {
            let nbase = off + non_def_off;
            let cnt = be_u32_at(cmap, nbase).unwrap_or(0) as usize;
            if nbase + 4 + cnt.saturating_mul(5) <= sub_end {
                non_default_maps.reserve(cnt);
                for k in 0..cnt {
                    let p = nbase + 4 + k * 5;
                    non_default_maps.push(UvsNonDefaultMap {
                        unicode_value: be_u24_at(cmap, p).unwrap_or(0),
                        glyph_id: be_u16_at(cmap, p + 3).unwrap_or(0),
                    });
                }
                non_default_maps.sort_by_key(|x| x.unicode_value);
            }
        }

        out.push(UvsSelectorRecord {
            var_selector,
            default_ranges,
            non_default_maps,
        });
    }
    out.sort_by_key(|r| r.var_selector);
    Ok(out)
}
