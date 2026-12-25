#![forbid(unsafe_code)]

use crate::outline::GlyphOutline;
use crate::sfnt::{be_u16_at, be_u32_at, FontError, SfntTag};

/// Represents `BgraColorRecord` (bgra color record) in `colr_cpal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BgraColorRecord {
    pub b: u8,
    pub g: u8,
    pub r: u8,
    pub a: u8,
}

impl BgraColorRecord {
    /// Converts `BgraColorRecord` using `to_rgba`.
    #[inline]
    pub const fn to_rgba(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Converts `BgraColorRecord` using `to_css_hex`.
    pub fn to_css_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Executes `opacity_f32` on `BgraColorRecord`.
    #[inline]
    pub fn opacity_f32(self) -> f32 {
        (self.a as f32) / 255.0
    }
}

/// Represents `CpalTable` (cpal table) in `colr_cpal`.
#[derive(Debug, Clone)]
pub struct CpalTable {
    pub version: u16,
    pub num_palette_entries: u16,
    pub palettes: Vec<Vec<BgraColorRecord>>,
}

impl CpalTable {
    /// Executes `parse` on `CpalTable`.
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

    /// Executes `resolve_color` on `CpalTable`.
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

/// Represents `ColrLayerRecord` (colr layer record) in `colr_cpal`.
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

/// Represents `ColrTable` (colr table) in `colr_cpal`.
#[derive(Debug, Clone)]
pub struct ColrTable {
    pub version: u16,
    base_records: Vec<ColrBaseGlyphRecord>,
    layers: Vec<ColrLayerRecord>,
}

impl ColrTable {
    /// Executes `parse` on `ColrTable`.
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

    /// Executes `layers_for_glyph` on `ColrTable`.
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

    /// Executes `color_glyph_count` on `ColrTable`.
    pub fn color_glyph_count(&self) -> usize {
        self.base_records.len()
    }
}

/// Represents `ColoredOutlineLayer` (colored outline layer) in `colr_cpal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColoredOutlineLayer {
    pub layer_glyph_id: u16,
    pub rgba: [u8; 4],
    pub outline: GlyphOutline,
}

impl ColoredOutlineLayer {
    /// Converts `ColoredOutlineLayer` using `to_svg_path_element`.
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

/// Represents `SbixStrikeInfo` (sbix strike info) in `colr_cpal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SbixStrikeInfo {
    pub ppem: u16,
    pub ppi: u16,
    pub strike_offset: usize,
}

/// Represents `SbixGlyphBitmap` (sbix glyph bitmap) in `colr_cpal`.
#[derive(Debug, Clone)]
pub struct SbixGlyphBitmap<'a> {
    pub origin_offset_x: i16,
    pub origin_offset_y: i16,
    pub graphic_type: SfntTag,
    pub payload: &'a [u8],
}

/// Represents `SbixTable` (sbix table) in `colr_cpal`.
#[derive(Debug, Clone)]
pub struct SbixTable {
    pub flags: u16,
    pub strikes: Vec<SbixStrikeInfo>,
}

impl SbixTable {
    /// Executes `parse` on `SbixTable`.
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

    /// Executes `select_strike` on `SbixTable`.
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

    /// Executes `glyph_bitmap` on `SbixTable`.
    pub fn glyph_bitmap<'a>(
        &self,
        raw: &'a [u8],
        num_glyphs: u16,
        glyph_id: u16,
        target_ppem: u16,
    ) -> Option<SbixGlyphBitmap<'a>> {
        if glyph_id >= num_glyphs {
            return None;
        }
        let strike = self.select_strike(target_ppem)?;
        let table_len = (num_glyphs as usize + 1) * 4;
        if strike.strike_offset.checked_add(4 + table_len)? > raw.len() {
            return None;
        }
        let g0 = be_u32_at(raw, strike.strike_offset + 4 + (glyph_id as usize) * 4)? as usize;
        let g1 = be_u32_at(raw, strike.strike_offset + 4 + (glyph_id as usize + 1) * 4)? as usize;
        if g1 <= g0 + 8 {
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
                return self.glyph_bitmap(raw, num_glyphs, target_gid, target_ppem);
            }
        }
        Some(SbixGlyphBitmap {
            origin_offset_x: ox,
            origin_offset_y: oy,
            graphic_type: tag,
            payload: &slice[8..],
        })
    }
}
