#![forbid(unsafe_code)]

use crate::outline::GlyphOutline;
use crate::sfnt::{be_u16_at, be_u32_at, FontError, SfntTag};
use pgx2_contracts::SecurityBudget;

const MAX_SBIX_DUPE_DEPTH: u8 = 4;
const MAX_CBLC_STRIKES: usize = 64;
const MAX_CBLC_INDEX_SUBTABLES: usize = 4_096;
const MAX_CBDT_PNG_BYTES: usize = 16 * 1024 * 1024;
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BgraColorRecord {
    pub b: u8,
    pub g: u8,
    pub r: u8,
    pub a: u8,
}

impl BgraColorRecord {
    #[inline]
    pub const fn to_rgba(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub fn to_css_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    #[inline]
    pub fn opacity_f32(self) -> f32 {
        (self.a as f32) / 255.0
    }
}

#[derive(Debug, Clone)]
pub struct CpalTable {
    pub version: u16,
    pub num_palette_entries: u16,
    pub palettes: Vec<Vec<BgraColorRecord>>,
}

impl CpalTable {
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 12 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CPAL,
                detail: "CPAL table under 12 bytes",
            });
        }
        let version = be_u16_at(raw, 0).unwrap_or(0);
        let num_palette_entries = be_u16_at(raw, 2).unwrap_or(0);
        let num_palettes = be_u16_at(raw, 4).unwrap_or(0) as usize;
        let num_color_records = be_u16_at(raw, 6).unwrap_or(0) as usize;
        let records_off = be_u32_at(raw, 8).unwrap_or(0) as usize;

        if num_palettes == 0
            || 12 + num_palettes.saturating_mul(2) > raw.len()
            || records_off.saturating_add(num_color_records.saturating_mul(4)) > raw.len()
        {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CPAL,
                detail: "CPAL palette indices or color records out of bounds",
            });
        }

        let mut all_records = Vec::with_capacity(num_color_records);
        for i in 0..num_color_records {
            let p = records_off + i * 4;
            all_records.push(BgraColorRecord {
                b: raw[p],
                g: raw[p + 1],
                r: raw[p + 2],
                a: raw[p + 3],
            });
        }

        let entries_per = num_palette_entries as usize;
        let mut palettes = Vec::with_capacity(num_palettes.min(64));
        for p_idx in 0..num_palettes.min(64) {
            let first = be_u16_at(raw, 12 + p_idx * 2).unwrap_or(0) as usize;
            if first.saturating_add(entries_per) <= all_records.len() {
                palettes.push(all_records[first..first + entries_per].to_vec());
            }
        }

        Ok(Self {
            version,
            num_palette_entries,
            palettes,
        })
    }

    pub fn resolve_color(
        &self,
        palette_index: usize,
        entry_index: u16,
        foreground_rgba: [u8; 4],
    ) -> [u8; 4] {
        if entry_index == 0xFFFF {
            return foreground_rgba;
        }
        self.palettes
            .get(palette_index)
            .or_else(|| self.palettes.first())
            .and_then(|pal| pal.get(entry_index as usize))
            .map(|c| c.to_rgba())
            .unwrap_or(foreground_rgba)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColrLayerRecord {
    pub layer_glyph_id: u16,
    pub palette_entry_index: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColrBaseGlyphRecord {
    glyph_id: u16,
    first_layer_index: u16,
    num_layers: u16,
}

#[derive(Debug, Clone)]
pub struct ColrTable {
    pub version: u16,
    base_records: Vec<ColrBaseGlyphRecord>,
    layers: Vec<ColrLayerRecord>,
}

impl ColrTable {
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 14 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::COLR,
                detail: "COLR table under 14 bytes",
            });
        }
        let version = be_u16_at(raw, 0).unwrap_or(0);
        let num_base = be_u16_at(raw, 2).unwrap_or(0) as usize;
        let base_off = be_u32_at(raw, 4).unwrap_or(0) as usize;
        let layer_off = be_u32_at(raw, 8).unwrap_or(0) as usize;
        let num_layers = be_u16_at(raw, 12).unwrap_or(0) as usize;

        if num_base > 0 && base_off.saturating_add(num_base.saturating_mul(6)) > raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::COLR,
                detail: "COLR BaseGlyphRecord array out of bounds",
            });
        }
        if num_layers > 0 && layer_off.saturating_add(num_layers.saturating_mul(4)) > raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::COLR,
                detail: "COLR LayerRecord array out of bounds",
            });
        }

        let mut base_records = Vec::with_capacity(num_base);
        for i in 0..num_base {
            let p = base_off + i * 6;
            base_records.push(ColrBaseGlyphRecord {
                glyph_id: be_u16_at(raw, p).unwrap_or(0),
                first_layer_index: be_u16_at(raw, p + 2).unwrap_or(0),
                num_layers: be_u16_at(raw, p + 4).unwrap_or(0),
            });
        }
        base_records.sort_by_key(|r| r.glyph_id);

        let mut layers = Vec::with_capacity(num_layers);
        for i in 0..num_layers {
            let p = layer_off + i * 4;
            layers.push(ColrLayerRecord {
                layer_glyph_id: be_u16_at(raw, p).unwrap_or(0),
                palette_entry_index: be_u16_at(raw, p + 2).unwrap_or(0xFFFF),
            });
        }

        Ok(Self {
            version,
            base_records,
            layers,
        })
    }

    pub fn layers_for_glyph(&self, glyph_id: u16) -> Option<&[ColrLayerRecord]> {
        let idx = self
            .base_records
            .binary_search_by_key(&glyph_id, |r| r.glyph_id)
            .ok()?;
        let rec = self.base_records[idx];
        let start = rec.first_layer_index as usize;
        let end = start.checked_add(rec.num_layers as usize)?;
        self.layers.get(start..end)
    }

    pub fn color_glyph_count(&self) -> usize {
        self.base_records.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColoredOutlineLayer {
    pub layer_glyph_id: u16,
    pub rgba: [u8; 4],
    pub outline: GlyphOutline,
}

impl ColoredOutlineLayer {
    pub fn to_svg_path_element(&self, dpi: u32) -> String {
        let d = self.outline.to_svg_path_d(dpi);
        if d.is_empty() {
            return String::new();
        }
        let hex = format!(
            "#{:02x}{:02x}{:02x}",
            self.rgba[0], self.rgba[1], self.rgba[2]
        );
        if self.rgba[3] == 255 {
            format!("<path d=\"{}\" fill=\"{}\"/>", d, hex)
        } else {
            format!(
                "<path d=\"{}\" fill=\"{}\" fill-opacity=\"{:.3}\"/>",
                d,
                hex,
                (self.rgba[3] as f32) / 255.0
            )
        }
    }
}

/// Graphic payload format encoded inside an `sbix` strike entry.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SbixGraphicFormat {
    Png,
    Jpeg,
    Tiff,
    Pdf,
    Mask,
    Other(SfntTag),
}

impl SbixGraphicFormat {
    /// Classifies a 4-byte `sbix` `graphicType` tag.
    #[inline]
    pub const fn from_tag(tag: SfntTag) -> Self {
        match tag {
            t if t.0 == SfntTag::from_bytes(*b"png ").0 => Self::Png,
            t if t.0 == SfntTag::from_bytes(*b"jpg ").0 => Self::Jpeg,
            t if t.0 == SfntTag::from_bytes(*b"tiff").0 => Self::Tiff,
            t if t.0 == SfntTag::from_bytes(*b"pdf ").0 => Self::Pdf,
            t if t.0 == SfntTag::from_bytes(*b"mask").0 => Self::Mask,
            other => Self::Other(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SbixStrikeInfo {
    pub ppem: u16,
    pub ppi: u16,
    pub strike_offset: usize,
}

#[derive(Debug, Clone)]
pub struct SbixGlyphBitmap<'a> {
    pub origin_offset_x: i16,
    pub origin_offset_y: i16,
    pub graphic_type: SfntTag,
    pub payload: &'a [u8],
}

impl SbixGlyphBitmap<'_> {
    /// Returns the classified graphic payload format (`png `, `jpg `, `tiff`, etc.).
    #[doc(hidden)]
    #[inline]
    pub const fn graphic_format(&self) -> SbixGraphicFormat {
        SbixGraphicFormat::from_tag(self.graphic_type)
    }
}

/// Full `sbix` strike metadata for a glyph, including strike `ppem`/`ppi`, origin offsets,
/// classified graphic format (`png `, `jpg `, `tiff`), and raw payload bytes.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct SbixStrikeGlyphMeta<'a> {
    pub ppem: u16,
    pub ppi: u16,
    pub origin_offset_x: i16,
    pub origin_offset_y: i16,
    pub graphic_type: SfntTag,
    pub format: SbixGraphicFormat,
    pub payload: &'a [u8],
}

#[derive(Debug, Clone)]
pub struct SbixTable {
    pub flags: u16,
    pub strikes: Vec<SbixStrikeInfo>,
}

impl SbixTable {
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 8 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::SBIX,
                detail: "sbix table under 8 bytes",
            });
        }
        let flags = be_u16_at(raw, 2).unwrap_or(0);
        let num_strikes = be_u32_at(raw, 4).unwrap_or(0) as usize;
        if 8 + num_strikes.saturating_mul(4) > raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::SBIX,
                detail: "sbix strike offset array out of bounds",
            });
        }
        let mut strikes = Vec::with_capacity(num_strikes.min(32));
        for i in 0..num_strikes.min(32) {
            let off = be_u32_at(raw, 8 + i * 4).unwrap_or(0) as usize;
            if off + 4 <= raw.len() {
                let ppem = be_u16_at(raw, off).unwrap_or(0);
                let ppi = be_u16_at(raw, off + 2).unwrap_or(72);
                strikes.push(SbixStrikeInfo {
                    ppem,
                    ppi,
                    strike_offset: off,
                });
            }
        }
        strikes.sort_by_key(|s| s.ppem);
        Ok(Self { flags, strikes })
    }

    pub fn select_strike(&self, target_ppem: u16) -> Option<SbixStrikeInfo> {
        if self.strikes.is_empty() {
            return None;
        }
        self.strikes
            .iter()
            .copied()
            .find(|s| s.ppem >= target_ppem)
            .or_else(|| self.strikes.last().copied())
    }

    pub fn glyph_bitmap<'a>(
        &self,
        raw: &'a [u8],
        num_glyphs: u16,
        glyph_id: u16,
        target_ppem: u16,
    ) -> Option<SbixGlyphBitmap<'a>> {
        let strike = self.select_strike(target_ppem)?;
        self.glyph_bitmap_in_strike(raw, num_glyphs, glyph_id, strike, 0)
    }

    /// Extracts full `sbix` strike metadata (`ppem`, `ppi`, `origin_offset_x`/`y`, `graphic_type`,
    /// classified `SbixGraphicFormat`, and payload) for `glyph_id`.
    #[doc(hidden)]
    pub fn glyph_strike_metadata<'a>(
        &self,
        raw: &'a [u8],
        num_glyphs: u16,
        glyph_id: u16,
        target_ppem: u16,
    ) -> Option<SbixStrikeGlyphMeta<'a>> {
        let strike = self.select_strike(target_ppem)?;
        let bmp = self.glyph_bitmap_in_strike(raw, num_glyphs, glyph_id, strike, 0)?;
        Some(SbixStrikeGlyphMeta {
            ppem: strike.ppem,
            ppi: strike.ppi,
            origin_offset_x: bmp.origin_offset_x,
            origin_offset_y: bmp.origin_offset_y,
            graphic_type: bmp.graphic_type,
            format: SbixGraphicFormat::from_tag(bmp.graphic_type),
            payload: bmp.payload,
        })
    }

    fn glyph_bitmap_in_strike<'a>(
        &self,
        raw: &'a [u8],
        num_glyphs: u16,
        glyph_id: u16,
        strike: SbixStrikeInfo,
        depth: u8,
    ) -> Option<SbixGlyphBitmap<'a>> {
        if glyph_id >= num_glyphs || depth > MAX_SBIX_DUPE_DEPTH {
            return None;
        }
        let table_len = (num_glyphs as usize + 1).checked_mul(4)?;
        if strike
            .strike_offset
            .checked_add(4)?
            .checked_add(table_len)?
            > raw.len()
        {
            return None;
        }
        let g0 = be_u32_at(raw, strike.strike_offset + 4 + (glyph_id as usize) * 4)? as usize;
        let g1 = be_u32_at(raw, strike.strike_offset + 4 + (glyph_id as usize + 1) * 4)? as usize;
        if g1 <= g0.saturating_add(8) {
            return None;
        }
        let start = strike.strike_offset.checked_add(g0)?;
        let end = strike.strike_offset.checked_add(g1)?;
        let slice = raw.get(start..end)?;
        let ox = i16::from_be_bytes([slice[0], slice[1]]);
        let oy = i16::from_be_bytes([slice[2], slice[3]]);
        let tag = SfntTag::from_bytes([slice[4], slice[5], slice[6], slice[7]]);
        if tag == SfntTag::from_bytes(*b"dupe") && slice.len() >= 10 {
            let target_gid = u16::from_be_bytes([slice[8], slice[9]]);
            if target_gid != glyph_id {
                return self.glyph_bitmap_in_strike(raw, num_glyphs, target_gid, strike, depth + 1);
            }
            return None;
        }
        Some(SbixGlyphBitmap {
            origin_offset_x: ox,
            origin_offset_y: oy,
            graphic_type: tag,
            payload: &slice[8..],
        })
    }
}

/// Summary metadata for a single `CBLC` bitmap strike.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CbdtStrikeInfo {
    pub ppem_x: u8,
    pub ppem_y: u8,
    pub bit_depth: u8,
    pub ascender: i8,
    pub descender: i8,
    pub start_glyph_id: u16,
    pub end_glyph_id: u16,
    index_subtable_array_off: usize,
    index_subtable_count: usize,
}

/// Extracted PNG bitmap glyph and metrics from OpenType `CBDT`/`CBLC` (formats 17, 18, 19).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct CbdtGlyphBitmap<'a> {
    pub ppem_x: u8,
    pub ppem_y: u8,
    pub width: u8,
    pub height: u8,
    pub bearing_x: i8,
    pub bearing_y: i8,
    pub advance: u8,
    pub image_format: u16,
    pub png_payload: &'a [u8],
}

/// Parsed OpenType `CBLC` strike directory paired with `CBDT` PNG bitmap extraction (formats 17/18/19).
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct CbdtCblcTable {
    pub strikes: Vec<CbdtStrikeInfo>,
}

impl CbdtCblcTable {
    /// Parses and validates `CBLC` strike records and `CBDT` header under `SecurityBudget`.
    pub fn parse(
        cblc_raw: &[u8],
        cbdt_raw: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        budget.check_total_bytes(cblc_raw.len().saturating_add(cbdt_raw.len()))?;
        if cblc_raw.len() < 8 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CBLC,
                detail: "CBLC table under 8 bytes",
            });
        }
        if cbdt_raw.len() < 4 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CBDT,
                detail: "CBDT table under 4 bytes",
            });
        }
        let cblc_major = be_u16_at(cblc_raw, 0).unwrap_or(0);
        let cblc_minor = be_u16_at(cblc_raw, 2).unwrap_or(0);
        if cblc_major != 3 && cblc_major != 2 {
            return Err(FontError::UnsupportedTableVersion {
                tag: SfntTag::CBLC,
                major: cblc_major,
                minor: cblc_minor,
            });
        }
        let cbdt_major = be_u16_at(cbdt_raw, 0).unwrap_or(0);
        let cbdt_minor = be_u16_at(cbdt_raw, 2).unwrap_or(0);
        if cbdt_major != 3 && cbdt_major != 2 {
            return Err(FontError::UnsupportedTableVersion {
                tag: SfntTag::CBDT,
                major: cbdt_major,
                minor: cbdt_minor,
            });
        }

        let num_sizes = be_u32_at(cblc_raw, 4).unwrap_or(0) as usize;
        if num_sizes > MAX_CBLC_STRIKES {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CBLC,
                detail: "CBLC numSizes exceeds safety cap",
            });
        }
        let sizes_end =
            8usize
                .checked_add(num_sizes.saturating_mul(48))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC BitmapSize array overflow",
                })?;
        if sizes_end > cblc_raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CBLC,
                detail: "CBLC BitmapSize array truncated",
            });
        }

        let mut strikes = Vec::with_capacity(num_sizes);
        for i in 0..num_sizes {
            let off = 8 + i * 48;
            let idx_arr_off = be_u32_at(cblc_raw, off).unwrap_or(0) as usize;
            let num_subtables = be_u32_at(cblc_raw, off + 8).unwrap_or(0) as usize;
            if num_subtables > MAX_CBLC_INDEX_SUBTABLES {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC numberOfIndexSubTables exceeds safety cap",
                });
            }
            let arr_end = idx_arr_off
                .checked_add(num_subtables.saturating_mul(8))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC IndexSubTableArray overflow",
                })?;
            if arr_end > cblc_raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC IndexSubTableArray out of bounds",
                });
            }
            let ascender = cblc_raw[off + 16] as i8;
            let descender = cblc_raw[off + 17] as i8;
            let start_glyph_id = be_u16_at(cblc_raw, off + 40).unwrap_or(0);
            let end_glyph_id = be_u16_at(cblc_raw, off + 42).unwrap_or(0);
            let ppem_x = cblc_raw[off + 44];
            let ppem_y = cblc_raw[off + 45];
            let bit_depth = cblc_raw[off + 46];
            strikes.push(CbdtStrikeInfo {
                ppem_x,
                ppem_y,
                bit_depth,
                ascender,
                descender,
                start_glyph_id,
                end_glyph_id,
                index_subtable_array_off: idx_arr_off,
                index_subtable_count: num_subtables,
            });
        }
        strikes.sort_by_key(|s| s.ppem_y);
        Ok(Self { strikes })
    }

    /// Selects the closest strike with `ppem_y >= target_ppem` (or the largest available strike).
    pub fn select_strike(&self, target_ppem: u16) -> Option<CbdtStrikeInfo> {
        if self.strikes.is_empty() {
            return None;
        }
        self.strikes
            .iter()
            .copied()
            .find(|s| (s.ppem_y as u16) >= target_ppem)
            .or_else(|| self.strikes.last().copied())
    }

    /// Extracts a PNG color bitmap glyph from `CBDT`/`CBLC` (formats 17, 18, or 19) under `SecurityBudget`.
    pub fn extract_png_glyph<'a>(
        &self,
        cblc_raw: &'a [u8],
        cbdt_raw: &'a [u8],
        glyph_id: u16,
        target_ppem: u16,
        budget: &SecurityBudget,
    ) -> Result<Option<CbdtGlyphBitmap<'a>>, FontError> {
        budget.validate()?;
        let Some(primary) = self.select_strike(target_ppem) else {
            return Ok(None);
        };
        if let Some(bmp) = extract_cbdt_from_strike(cblc_raw, cbdt_raw, primary, glyph_id, budget)?
        {
            return Ok(Some(bmp));
        }
        for &strike in self.strikes.iter().rev() {
            if strike.index_subtable_array_off == primary.index_subtable_array_off
                && strike.ppem_y == primary.ppem_y
            {
                continue;
            }
            if let Some(bmp) =
                extract_cbdt_from_strike(cblc_raw, cbdt_raw, strike, glyph_id, budget)?
            {
                return Ok(Some(bmp));
            }
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
struct ConstMetrics {
    height: u8,
    width: u8,
    bearing_x: i8,
    bearing_y: i8,
    advance: u8,
}

fn extract_cbdt_from_strike<'a>(
    cblc_raw: &'a [u8],
    cbdt_raw: &'a [u8],
    strike: CbdtStrikeInfo,
    glyph_id: u16,
    budget: &SecurityBudget,
) -> Result<Option<CbdtGlyphBitmap<'a>>, FontError> {
    if glyph_id < strike.start_glyph_id || glyph_id > strike.end_glyph_id {
        return Ok(None);
    }

    for i in 0..strike.index_subtable_count {
        let entry_off = strike.index_subtable_array_off + i * 8;
        let first_gid = be_u16_at(cblc_raw, entry_off).ok_or(FontError::CorruptTable {
            tag: SfntTag::CBLC,
            detail: "CBLC IndexSubTableArray entry truncated",
        })?;
        let last_gid = be_u16_at(cblc_raw, entry_off + 2).ok_or(FontError::CorruptTable {
            tag: SfntTag::CBLC,
            detail: "CBLC IndexSubTableArray lastGlyphIndex truncated",
        })?;
        if glyph_id < first_gid || glyph_id > last_gid {
            continue;
        }
        let add_off = be_u32_at(cblc_raw, entry_off + 4).ok_or(FontError::CorruptTable {
            tag: SfntTag::CBLC,
            detail: "CBLC IndexSubTableArray offset truncated",
        })? as usize;
        let sub_off = strike.index_subtable_array_off.checked_add(add_off).ok_or(
            FontError::CorruptTable {
                tag: SfntTag::CBLC,
                detail: "CBLC IndexSubTable offset overflow",
            },
        )?;
        if sub_off.checked_add(8).is_none_or(|e| e > cblc_raw.len()) {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CBLC,
                detail: "CBLC IndexSubHeader out of bounds",
            });
        }
        let index_format = be_u16_at(cblc_raw, sub_off).unwrap_or(0);
        let image_format = be_u16_at(cblc_raw, sub_off + 2).unwrap_or(0);
        let image_data_off = be_u32_at(cblc_raw, sub_off + 4).unwrap_or(0) as usize;

        if !matches!(image_format, 17..=19) {
            return Ok(None);
        }

        let Some((data_start, data_end, const_metrics)) = resolve_cblc_glyph_span(
            cblc_raw,
            sub_off,
            index_format,
            image_data_off,
            first_gid,
            last_gid,
            glyph_id,
        )?
        else {
            continue;
        };
        if data_end <= data_start {
            return Ok(None);
        }
        if data_end > cbdt_raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CBDT,
                detail: "CBDT glyph data range extends past table end",
            });
        }
        let slice = &cbdt_raw[data_start..data_end];
        let bmp = decode_cbdt_png_record(slice, image_format, strike, const_metrics, budget)?;
        return Ok(Some(bmp));
    }

    Ok(None)
}

fn resolve_cblc_glyph_span(
    cblc_raw: &[u8],
    sub_off: usize,
    index_format: u16,
    image_data_off: usize,
    first_gid: u16,
    last_gid: u16,
    glyph_id: u16,
) -> Result<Option<(usize, usize, Option<ConstMetrics>)>, FontError> {
    let body_off = sub_off + 8;
    let gid_idx = (glyph_id - first_gid) as usize;
    let range_len = (last_gid - first_gid) as usize + 1;
    match index_format {
        1 => {
            let need = (range_len + 1)
                .checked_mul(4)
                .and_then(|b| body_off.checked_add(b))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 1 sbitOffsets overflow",
                })?;
            if need > cblc_raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 1 sbitOffsets truncated",
                });
            }
            let r0 = be_u32_at(cblc_raw, body_off + gid_idx * 4).unwrap_or(0) as usize;
            let r1 = be_u32_at(cblc_raw, body_off + (gid_idx + 1) * 4).unwrap_or(0) as usize;
            if r1 < r0 {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 1 non-monotonic sbitOffsets",
                });
            }
            let s = image_data_off
                .checked_add(r0)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 1 start overflow",
                })?;
            let e = image_data_off
                .checked_add(r1)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 1 end overflow",
                })?;
            Ok(Some((s, e, None)))
        }
        2 => {
            if body_off.checked_add(12).is_none_or(|e| e > cblc_raw.len()) {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 2 header truncated",
                });
            }
            let image_size = be_u32_at(cblc_raw, body_off).unwrap_or(0) as usize;
            let cm = ConstMetrics {
                height: cblc_raw[body_off + 4],
                width: cblc_raw[body_off + 5],
                bearing_x: cblc_raw[body_off + 6] as i8,
                bearing_y: cblc_raw[body_off + 7] as i8,
                advance: cblc_raw[body_off + 8],
            };
            let s = gid_idx
                .checked_mul(image_size)
                .and_then(|o| image_data_off.checked_add(o))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 2 start overflow",
                })?;
            let e = s.checked_add(image_size).ok_or(FontError::CorruptTable {
                tag: SfntTag::CBLC,
                detail: "CBLC Format 2 end overflow",
            })?;
            Ok(Some((s, e, Some(cm))))
        }
        3 => {
            let need = (range_len + 1)
                .checked_mul(2)
                .and_then(|b| body_off.checked_add(b))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 3 sbitOffsets overflow",
                })?;
            if need > cblc_raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 3 sbitOffsets truncated",
                });
            }
            let r0 = be_u16_at(cblc_raw, body_off + gid_idx * 2).unwrap_or(0) as usize;
            let r1 = be_u16_at(cblc_raw, body_off + (gid_idx + 1) * 2).unwrap_or(0) as usize;
            if r1 < r0 {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 3 non-monotonic sbitOffsets",
                });
            }
            let s = image_data_off
                .checked_add(r0)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 3 start overflow",
                })?;
            let e = image_data_off
                .checked_add(r1)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 3 end overflow",
                })?;
            Ok(Some((s, e, None)))
        }
        4 => {
            let num_glyphs = be_u32_at(cblc_raw, body_off).ok_or(FontError::CorruptTable {
                tag: SfntTag::CBLC,
                detail: "CBLC Format 4 numGlyphs truncated",
            })? as usize;
            let pairs_off = body_off + 4;
            let need = (num_glyphs.saturating_add(1))
                .checked_mul(4)
                .and_then(|b| pairs_off.checked_add(b))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 4 array overflow",
                })?;
            if need > cblc_raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 4 array truncated",
                });
            }
            let mut lo = 0usize;
            let mut hi = num_glyphs;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let g = be_u16_at(cblc_raw, pairs_off + mid * 4).unwrap_or(0);
                match glyph_id.cmp(&g) {
                    std::cmp::Ordering::Less => hi = mid,
                    std::cmp::Ordering::Greater => lo = mid + 1,
                    std::cmp::Ordering::Equal => {
                        let r0 = be_u16_at(cblc_raw, pairs_off + mid * 4 + 2).unwrap_or(0) as usize;
                        let r1 = be_u16_at(cblc_raw, pairs_off + (mid + 1) * 4 + 2).unwrap_or(0)
                            as usize;
                        if r1 < r0 {
                            return Err(FontError::CorruptTable {
                                tag: SfntTag::CBLC,
                                detail: "CBLC Format 4 non-monotonic offsets",
                            });
                        }
                        let s = image_data_off
                            .checked_add(r0)
                            .ok_or(FontError::CorruptTable {
                                tag: SfntTag::CBLC,
                                detail: "CBLC Format 4 start overflow",
                            })?;
                        let e = image_data_off
                            .checked_add(r1)
                            .ok_or(FontError::CorruptTable {
                                tag: SfntTag::CBLC,
                                detail: "CBLC Format 4 end overflow",
                            })?;
                        return Ok(Some((s, e, None)));
                    }
                }
            }
            Ok(None)
        }
        5 => {
            if body_off.checked_add(16).is_none_or(|e| e > cblc_raw.len()) {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 5 header truncated",
                });
            }
            let image_size = be_u32_at(cblc_raw, body_off).unwrap_or(0) as usize;
            let cm = ConstMetrics {
                height: cblc_raw[body_off + 4],
                width: cblc_raw[body_off + 5],
                bearing_x: cblc_raw[body_off + 6] as i8,
                bearing_y: cblc_raw[body_off + 7] as i8,
                advance: cblc_raw[body_off + 8],
            };
            let num_glyphs = be_u32_at(cblc_raw, body_off + 12).unwrap_or(0) as usize;
            let gids_off = body_off + 16;
            let need = num_glyphs
                .checked_mul(2)
                .and_then(|b| gids_off.checked_add(b))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 5 glyphIdArray overflow",
                })?;
            if need > cblc_raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBLC,
                    detail: "CBLC Format 5 glyphIdArray truncated",
                });
            }
            let mut lo = 0usize;
            let mut hi = num_glyphs;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let g = be_u16_at(cblc_raw, gids_off + mid * 2).unwrap_or(0);
                match glyph_id.cmp(&g) {
                    std::cmp::Ordering::Less => hi = mid,
                    std::cmp::Ordering::Greater => lo = mid + 1,
                    std::cmp::Ordering::Equal => {
                        let s = mid
                            .checked_mul(image_size)
                            .and_then(|o| image_data_off.checked_add(o))
                            .ok_or(FontError::CorruptTable {
                                tag: SfntTag::CBLC,
                                detail: "CBLC Format 5 start overflow",
                            })?;
                        let e = s.checked_add(image_size).ok_or(FontError::CorruptTable {
                            tag: SfntTag::CBLC,
                            detail: "CBLC Format 5 end overflow",
                        })?;
                        return Ok(Some((s, e, Some(cm))));
                    }
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn decode_cbdt_png_record<'a>(
    slice: &'a [u8],
    image_format: u16,
    strike: CbdtStrikeInfo,
    const_metrics: Option<ConstMetrics>,
    budget: &SecurityBudget,
) -> Result<CbdtGlyphBitmap<'a>, FontError> {
    let (metrics, data_len_off) = match image_format {
        17 => {
            if slice.len() < 9 {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBDT,
                    detail: "CBDT Format 17 record truncated",
                });
            }
            (
                ConstMetrics {
                    height: slice[0],
                    width: slice[1],
                    bearing_x: slice[2] as i8,
                    bearing_y: slice[3] as i8,
                    advance: slice[4],
                },
                5usize,
            )
        }
        18 => {
            if slice.len() < 12 {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBDT,
                    detail: "CBDT Format 18 record truncated",
                });
            }
            (
                ConstMetrics {
                    height: slice[0],
                    width: slice[1],
                    bearing_x: slice[2] as i8,
                    bearing_y: slice[3] as i8,
                    advance: slice[4],
                },
                8usize,
            )
        }
        19 => {
            if slice.len() < 4 {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::CBDT,
                    detail: "CBDT Format 19 record truncated",
                });
            }
            let cm = const_metrics.unwrap_or(ConstMetrics {
                height: strike.ppem_y,
                width: strike.ppem_x,
                bearing_x: 0,
                bearing_y: strike.ascender,
                advance: strike.ppem_x,
            });
            (cm, 0usize)
        }
        _ => {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CBDT,
                detail: "unsupported CBDT bitmap imageFormat",
            });
        }
    };

    let data_len = be_u32_at(slice, data_len_off).ok_or(FontError::CorruptTable {
        tag: SfntTag::CBDT,
        detail: "CBDT PNG dataLen truncated",
    })? as usize;
    budget.check_entry_bytes(data_len)?;
    if data_len > MAX_CBDT_PNG_BYTES {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CBDT,
            detail: "CBDT PNG payload exceeds 16 MiB safety cap",
        });
    }
    if metrics.width > 0 && metrics.height > 0 {
        budget.check_image_dimensions(metrics.width as u32, metrics.height as u32)?;
    }
    let png_start = data_len_off + 4;
    let png_end = png_start
        .checked_add(data_len)
        .ok_or(FontError::CorruptTable {
            tag: SfntTag::CBDT,
            detail: "CBDT PNG payload offset overflow",
        })?;
    if png_end > slice.len() {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CBDT,
            detail: "CBDT PNG payload extends past glyph record",
        });
    }
    let png_payload = &slice[png_start..png_end];
    if png_payload.len() < PNG_MAGIC.len() || png_payload[..PNG_MAGIC.len()] != PNG_MAGIC {
        return Err(FontError::CorruptTable {
            tag: SfntTag::CBDT,
            detail: "CBDT PNG payload missing PNG signature",
        });
    }
    Ok(CbdtGlyphBitmap {
        ppem_x: strike.ppem_x,
        ppem_y: strike.ppem_y,
        width: metrics.width,
        height: metrics.height,
        bearing_x: metrics.bearing_x,
        bearing_y: metrics.bearing_y,
        advance: metrics.advance,
        image_format,
        png_payload,
    })
}
