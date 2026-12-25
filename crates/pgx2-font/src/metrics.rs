#![forbid(unsafe_code)]

use crate::sfnt::{be_i16_at, be_i32_at, be_u16_at, be_u32_at, FontError, SfntTag};
use pgx2_contracts::Q26Pt;

/// Represents `HeadTable` (head table) in `metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadTable {
    pub units_per_em: u16,
    pub x_min: i16,
    pub y_min: i16,
    pub x_max: i16,
    pub y_max: i16,
    pub mac_style: u16,
    pub lowest_rec_ppem: u16,
    pub index_to_loc_format: i16,
}

impl HeadTable {
    /// Executes `parse` on `HeadTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 54 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::HEAD,
                detail: "head table under 54 bytes",
            });
        }
        let magic = be_u32_at(raw, 12).unwrap_or(0);
        if magic != 0x5F0F_3CF5 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::HEAD,
                detail: "invalid head magicNumber (expected 0x5F0F3CF5)",
            });
        }
        let units_per_em = be_u16_at(raw, 18).unwrap_or(0);
        if !(16..=16384).contains(&units_per_em) {
            return Err(FontError::CorruptTable {
                tag: SfntTag::HEAD,
                detail: "unitsPerEm outside valid OpenType range 16..=16384",
            });
        }
        Ok(Self {
            units_per_em,
            x_min: be_i16_at(raw, 36).unwrap_or(0),
            y_min: be_i16_at(raw, 38).unwrap_or(0),
            x_max: be_i16_at(raw, 40).unwrap_or(0),
            y_max: be_i16_at(raw, 42).unwrap_or(0),
            mac_style: be_u16_at(raw, 44).unwrap_or(0),
            lowest_rec_ppem: be_u16_at(raw, 46).unwrap_or(8),
            index_to_loc_format: be_i16_at(raw, 50).unwrap_or(0),
        })
    }

    /// Returns whether `HeadTable` satisfies `is_mac_bold`.
    #[inline]
    pub const fn is_mac_bold(&self) -> bool {
        (self.mac_style & 0x0001) != 0
    }

    /// Returns whether `HeadTable` satisfies `is_mac_italic`.
    #[inline]
    pub const fn is_mac_italic(&self) -> bool {
        (self.mac_style & 0x0002) != 0
    }
}

/// Represents `HheaTable` (hhea table) in `metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HheaTable {
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub advance_width_max: u16,
    pub min_left_side_bearing: i16,
    pub min_right_side_bearing: i16,
    pub x_max_extent: i16,
    pub caret_slope_rise: i16,
    pub caret_slope_run: i16,
    pub caret_offset: i16,
    pub number_of_hmetrics: u16,
}

impl HheaTable {
    /// Executes `parse` on `HheaTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 36 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::HHEA,
                detail: "hhea table under 36 bytes",
            });
        }
        Ok(Self {
            ascender: be_i16_at(raw, 4).unwrap_or(800),
            descender: be_i16_at(raw, 6).unwrap_or(-200),
            line_gap: be_i16_at(raw, 8).unwrap_or(0),
            advance_width_max: be_u16_at(raw, 10).unwrap_or(1000),
            min_left_side_bearing: be_i16_at(raw, 12).unwrap_or(0),
            min_right_side_bearing: be_i16_at(raw, 14).unwrap_or(0),
            x_max_extent: be_i16_at(raw, 16).unwrap_or(1000),
            caret_slope_rise: be_i16_at(raw, 18).unwrap_or(1),
            caret_slope_run: be_i16_at(raw, 20).unwrap_or(0),
            caret_offset: be_i16_at(raw, 22).unwrap_or(0),
            number_of_hmetrics: be_u16_at(raw, 34).unwrap_or(1),
        })
    }
}

/// Represents `MaxpTable` (maxp table) in `metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaxpTable {
    pub version_raw: u32,
    pub num_glyphs: u16,
    pub max_points: u16,
    pub max_contours: u16,
    pub max_composite_points: u16,
    pub max_composite_contours: u16,
    pub max_component_depth: u16,
}

impl MaxpTable {
    /// Executes `parse` on `MaxpTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 6 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::MAXP,
                detail: "maxp table under 6 bytes",
            });
        }
        let version_raw = be_u32_at(raw, 0).unwrap_or(0x0000_5000);
        let num_glyphs = be_u16_at(raw, 4).unwrap_or(0);
        if num_glyphs == 0 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::MAXP,
                detail: "maxp.numGlyphs is zero",
            });
        }
        let (max_points, max_contours, max_composite_points, max_composite_contours, depth) =
            if version_raw >= 0x0001_0000 && raw.len() >= 32 {
                (
                    be_u16_at(raw, 6).unwrap_or(0),
                    be_u16_at(raw, 8).unwrap_or(0),
                    be_u16_at(raw, 10).unwrap_or(0),
                    be_u16_at(raw, 12).unwrap_or(0),
                    be_u16_at(raw, 30).unwrap_or(16),
                )
            } else {
                (0, 0, 0, 0, 16)
            };
        Ok(Self {
            version_raw,
            num_glyphs,
            max_points,
            max_contours,
            max_composite_points,
            max_composite_contours,
            max_component_depth: depth.max(1),
        })
    }
}

/// Represents `UnicodeRangeMask128` (unicode range mask 128) in `metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnicodeRangeMask128 {
    pub low_64: u64,
    pub high_64: u64,
}

impl UnicodeRangeMask128 {
    /// Constructs `UnicodeRangeMask128` via `from_os2_words`.
    pub const fn from_os2_words(r1: u32, r2: u32, r3: u32, r4: u32) -> Self {
        Self {
            low_64: (r1 as u64) | ((r2 as u64) << 32),
            high_64: (r3 as u64) | ((r4 as u64) << 32),
        }
    }

    /// Returns whether `UnicodeRangeMask128` satisfies `has_bit`.
    #[inline]
    pub const fn has_bit(self, bit: u32) -> bool {
        if bit < 64 {
            (self.low_64 & (1u64 << bit)) != 0
        } else if bit < 128 {
            (self.high_64 & (1u64 << (bit - 64))) != 0
        } else {
            false
        }
    }

    /// Executes `os2_bit_for_codepoint` on `UnicodeRangeMask128`.
    pub const fn os2_bit_for_codepoint(cp: u32) -> Option<u32> {
        match cp {
            0x0000..=0x007F => Some(0),
            0x0080..=0x00FF => Some(1),
            0x0100..=0x017F => Some(2),
            0x0180..=0x024F => Some(3),
            0x0250..=0x02AF => Some(4),
            0x02B0..=0x02FF => Some(5),
            0x0300..=0x036F => Some(6),
            0x0370..=0x03FF => Some(7),
            0x0400..=0x052F => Some(9),
            0x0530..=0x058F => Some(10),
            0x0590..=0x05FF => Some(11),
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF => Some(13),
            0x0900..=0x097F => Some(15),
            0x0980..=0x09FF => Some(16),
            0x0E00..=0x0E7F => Some(24),
            0x1100..=0x11FF | 0xA960..=0xA97F | 0xD7B0..=0xD7FF => Some(28),
            0x2000..=0x206F => Some(31),
            0x20A0..=0x20CF => Some(33),
            0x2190..=0x21FF => Some(37),
            0x2200..=0x22FF => Some(38),
            0x2460..=0x24FF => Some(41),
            0x2500..=0x257F => Some(42),
            0x25A0..=0x25FF => Some(44),
            0x3000..=0x303F => Some(48),
            0x3040..=0x309F => Some(49),
            0x30A0..=0x30FF => Some(50),
            0x3130..=0x318F => Some(52),
            0x3200..=0x32FF => Some(54),
            0x3300..=0x33FF => Some(55),
            0xAC00..=0xD7AF => Some(56),
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2CEAF => Some(59),
            0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Some(63),
            0xFE10..=0xFE1F | 0xFE30..=0xFE4F => Some(65),
            0xFF00..=0xFFEF => Some(68),
            0x1F300..=0x1FAFF => Some(57),
            _ => None,
        }
    }

    /// Executes `probably_supports_char` on `UnicodeRangeMask128`.
    #[inline]
    pub const fn probably_supports_char(self, ch: char) -> bool {
        if self.low_64 == 0 && self.high_64 == 0 {
            return true;
        }
        match Self::os2_bit_for_codepoint(ch as u32) {
            Some(bit) => self.has_bit(bit),
            None => true,
        }
    }
}

/// Represents `Os2Table` (os 2 table) in `metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Os2Table {
    pub version: u16,
    pub x_avg_char_width: i16,
    pub weight_class: u16,
    pub width_class: u16,
    pub fs_type: u16,
    pub subscript_x_size: i16,
    pub subscript_y_size: i16,
    pub subscript_x_offset: i16,
    pub subscript_y_offset: i16,
    pub superscript_x_size: i16,
    pub superscript_y_size: i16,
    pub superscript_x_offset: i16,
    pub superscript_y_offset: i16,
    pub strikeout_size: i16,
    pub strikeout_position: i16,
    pub family_class: i16,
    pub panose: [u8; 10],
    pub unicode_range: UnicodeRangeMask128,
    pub vendor_id: [u8; 4],
    pub fs_selection: u16,
    pub typo_ascender: i16,
    pub typo_descender: i16,
    pub typo_line_gap: i16,
    pub win_ascent: u16,
    pub win_descent: u16,
    pub x_height: Option<i16>,
    pub cap_height: Option<i16>,
}

impl Os2Table {
    /// Executes `parse` on `Os2Table`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 78 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::OS2,
                detail: "OS/2 table under 78 bytes",
            });
        }
        let version = be_u16_at(raw, 0).unwrap_or(0);
        let mut panose = [0u8; 10];
        panose.copy_from_slice(&raw[32..42]);
        let r1 = be_u32_at(raw, 42).unwrap_or(0);
        let r2 = be_u32_at(raw, 46).unwrap_or(0);
        let r3 = be_u32_at(raw, 50).unwrap_or(0);
        let r4 = be_u32_at(raw, 54).unwrap_or(0);
        let mut vendor_id = [b' '; 4];
        vendor_id.copy_from_slice(&raw[58..62]);

        let (x_height, cap_height) = if version >= 2 && raw.len() >= 96 {
            (be_i16_at(raw, 86), be_i16_at(raw, 88))
        } else {
            (None, None)
        };

        Ok(Self {
            version,
            x_avg_char_width: be_i16_at(raw, 2).unwrap_or(500),
            weight_class: be_u16_at(raw, 4).unwrap_or(400),
            width_class: be_u16_at(raw, 6).unwrap_or(5),
            fs_type: be_u16_at(raw, 8).unwrap_or(0),
            subscript_x_size: be_i16_at(raw, 10).unwrap_or(650),
            subscript_y_size: be_i16_at(raw, 12).unwrap_or(600),
            subscript_x_offset: be_i16_at(raw, 14).unwrap_or(0),
            subscript_y_offset: be_i16_at(raw, 16).unwrap_or(75),
            superscript_x_size: be_i16_at(raw, 18).unwrap_or(650),
            superscript_y_size: be_i16_at(raw, 20).unwrap_or(600),
            superscript_x_offset: be_i16_at(raw, 22).unwrap_or(0),
            superscript_y_offset: be_i16_at(raw, 24).unwrap_or(350),
            strikeout_size: be_i16_at(raw, 26).unwrap_or(50),
            strikeout_position: be_i16_at(raw, 28).unwrap_or(300),
            family_class: be_i16_at(raw, 30).unwrap_or(0),
            panose,
            unicode_range: UnicodeRangeMask128::from_os2_words(r1, r2, r3, r4),
            vendor_id,
            fs_selection: be_u16_at(raw, 62).unwrap_or(0),
            typo_ascender: be_i16_at(raw, 68).unwrap_or(800),
            typo_descender: be_i16_at(raw, 70).unwrap_or(-200),
            typo_line_gap: be_i16_at(raw, 72).unwrap_or(0),
            win_ascent: be_u16_at(raw, 74).unwrap_or(800),
            win_descent: be_u16_at(raw, 76).unwrap_or(200),
            x_height,
            cap_height,
        })
    }

    /// Returns whether `Os2Table` satisfies `is_italic`.
    #[inline]
    pub const fn is_italic(&self) -> bool {
        (self.fs_selection & 0x0001) != 0
    }

    /// Returns whether `Os2Table` satisfies `is_bold`.
    #[inline]
    pub const fn is_bold(&self) -> bool {
        (self.fs_selection & 0x0020) != 0 || self.weight_class >= 600
    }

    /// Executes `use_typo_metrics` on `Os2Table`.
    #[inline]
    pub const fn use_typo_metrics(&self) -> bool {
        (self.fs_selection & 0x0080) != 0
    }
}

/// Represents `PostTable` (post table) in `metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostTable {
    pub version_raw: u32,
    pub italic_angle_q16: i32,
    pub underline_position: i16,
    pub underline_thickness: i16,
    pub is_fixed_pitch: bool,
}

impl PostTable {
    /// Executes `parse` on `PostTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 32 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::POST,
                detail: "post table under 32 bytes",
            });
        }
        Ok(Self {
            version_raw: be_u32_at(raw, 0).unwrap_or(0x0003_0000),
            italic_angle_q16: be_i32_at(raw, 4).unwrap_or(0),
            underline_position: be_i16_at(raw, 8).unwrap_or(-100),
            underline_thickness: be_i16_at(raw, 10).unwrap_or(50),
            is_fixed_pitch: be_u32_at(raw, 12).unwrap_or(0) != 0,
        })
    }

    /// Executes `italic_angle_deg` on `PostTable`.
    #[inline]
    pub fn italic_angle_deg(&self) -> f32 {
        (self.italic_angle_q16 as f32) / 65536.0
    }
}

/// Represents `NameTable` (name table) in `metrics`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameTable {
    pub family: String,
    pub subfamily: String,
    pub full_name: String,
    pub postscript_name: String,
    pub typographic_family: Option<String>,
    pub typographic_subfamily: Option<String>,
}

impl NameTable {
    /// Executes `parse` on `NameTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 6 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::NAME,
                detail: "name table under 6 bytes",
            });
        }
        let count = be_u16_at(raw, 2).unwrap_or(0) as usize;
        let string_offset = be_u16_at(raw, 4).unwrap_or(0) as usize;
        let mut best_rank = [0u8; 24];
        let mut slots: [String; 24] = Default::default();

        for i in 0..count.min(512) {
            let r = 6 + i * 12;
            if r + 12 > raw.len() {
                break;
            }
            let platform_id = be_u16_at(raw, r).unwrap_or(0);
            let encoding_id = be_u16_at(raw, r + 2).unwrap_or(0);
            let language_id = be_u16_at(raw, r + 4).unwrap_or(0);
            let name_id = be_u16_at(raw, r + 6).unwrap_or(0) as usize;
            let len = be_u16_at(raw, r + 8).unwrap_or(0) as usize;
            let off = be_u16_at(raw, r + 10).unwrap_or(0) as usize;

            if name_id >= 24 {
                continue;
            }
            let start = match string_offset.checked_add(off) {
                Some(v) => v,
                None => continue,
            };
            let end = match start.checked_add(len) {
                Some(v) if v <= raw.len() => v,
                _ => continue,
            };
            let slice = &raw[start..end];
            let decoded = match decode_name_string(platform_id, encoding_id, slice) {
                Some(s) if !s.trim().is_empty() => s,
                _ => continue,
            };
            let rank = name_record_rank(platform_id, language_id);
            if rank >= best_rank[name_id] {
                best_rank[name_id] = rank;
                slots[name_id] = decoded;
            }
        }

        let family = if !slots[1].is_empty() {
            slots[1].clone()
        } else {
            slots[16].clone()
        };
        let subfamily = if !slots[2].is_empty() {
            slots[2].clone()
        } else if !slots[17].is_empty() {
            slots[17].clone()
        } else {
            "Regular".to_string()
        };
        let full_name = if !slots[4].is_empty() {
            slots[4].clone()
        } else if !family.is_empty() {
            format!("{} {}", family, subfamily)
        } else {
            slots[6].clone()
        };
        let postscript_name = if !slots[6].is_empty() {
            slots[6].clone()
        } else {
            family.replace(' ', "")
        };

        Ok(Self {
            family,
            subfamily,
            full_name,
            postscript_name,
            typographic_family: (!slots[16].is_empty()).then(|| slots[16].clone()),
            typographic_subfamily: (!slots[17].is_empty()).then(|| slots[17].clone()),
        })
    }

    /// Executes `effective_family` on `NameTable`.
    pub fn effective_family(&self) -> &str {
        self.typographic_family
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.family)
    }

    /// Executes `effective_subfamily` on `NameTable`.
    pub fn effective_subfamily(&self) -> &str {
        self.typographic_subfamily
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.subfamily)
    }
}

fn name_record_rank(platform_id: u16, language_id: u16) -> u8 {
    match (platform_id, language_id) {
        (3, 0x0409) => 50,
        (0, _) => 45,
        (3, 0x0412) => 42,
        (3, _) => 35,
        (1, 0) => 30,
        (1, _) => 20,
        _ => 10,
    }
}

fn decode_name_string(platform_id: u16, encoding_id: u16, raw: &[u8]) -> Option<String> {
    match platform_id {
        0 | 3 => {
            if !raw.len().is_multiple_of(2) {
                return None;
            }
            let u16s: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&u16s).ok()
        }
        1 if encoding_id == 0 => {
            let mut out = String::with_capacity(raw.len());
            for &b in raw {
                if b < 0x80 {
                    if b != 0 {
                        out.push(b as char);
                    }
                } else {
                    out.push(mac_roman_high_to_char(b));
                }
            }
            Some(out)
        }
        1 => std::str::from_utf8(raw).ok().map(|s| s.to_string()),
        _ => None,
    }
}

const fn mac_roman_high_to_char(b: u8) -> char {
    const HIGH: [char; 128] = [
        '\u{00C4}', '\u{00C5}', '\u{00C7}', '\u{00C9}', '\u{00D1}', '\u{00D6}', '\u{00DC}',
        '\u{00E1}', '\u{00E0}', '\u{00E2}', '\u{00E4}', '\u{00E3}', '\u{00E5}', '\u{00E7}',
        '\u{00E9}', '\u{00E8}', '\u{00EA}', '\u{00EB}', '\u{00ED}', '\u{00EC}', '\u{00EE}',
        '\u{00EF}', '\u{00F1}', '\u{00F3}', '\u{00F2}', '\u{00F4}', '\u{00F6}', '\u{00F5}',
        '\u{00FA}', '\u{00F9}', '\u{00FB}', '\u{00FC}', '\u{2020}', '\u{00B0}', '\u{00A2}',
        '\u{00A3}', '\u{00A7}', '\u{2022}', '\u{00B6}', '\u{00DF}', '\u{00AE}', '\u{00A9}',
        '\u{2122}', '\u{00B4}', '\u{00A8}', '\u{2260}', '\u{00C6}', '\u{00D8}', '\u{221E}',
        '\u{00B1}', '\u{2264}', '\u{2265}', '\u{00A5}', '\u{00B5}', '\u{2202}', '\u{2211}',
        '\u{220F}', '\u{03C0}', '\u{222B}', '\u{00AA}', '\u{00BA}', '\u{03A9}', '\u{00E6}',
        '\u{00F8}', '\u{00BF}', '\u{00A1}', '\u{00AC}', '\u{221A}', '\u{0192}', '\u{2248}',
        '\u{2206}', '\u{00AB}', '\u{00BB}', '\u{2026}', '\u{00A0}', '\u{00C0}', '\u{00C3}',
        '\u{00D5}', '\u{0152}', '\u{0153}', '\u{2013}', '\u{2014}', '\u{201C}', '\u{201D}',
        '\u{2018}', '\u{2019}', '\u{00F7}', '\u{25CA}', '\u{00FF}', '\u{0178}', '\u{2044}',
        '\u{20AC}', '\u{2039}', '\u{203A}', '\u{FB01}', '\u{FB02}', '\u{2021}', '\u{00B7}',
        '\u{201A}', '\u{201E}', '\u{2030}', '\u{00C2}', '\u{00CA}', '\u{00C1}', '\u{00CB}',
        '\u{00C8}', '\u{00CD}', '\u{00CE}', '\u{00CF}', '\u{00CC}', '\u{00D3}', '\u{00D4}',
        '\u{F8FF}', '\u{00D2}', '\u{00DA}', '\u{00DB}', '\u{00D9}', '\u{0131}', '\u{02C6}',
        '\u{02DC}', '\u{00AF}', '\u{02D8}', '\u{02D9}', '\u{02DA}', '\u{00B8}', '\u{02DD}',
        '\u{02DB}', '\u{02C7}',
    ];
    HIGH[(b - 0x80) as usize]
}

/// Represents `HmtxTable` (hmtx table) in `metrics`.
#[derive(Debug, Clone)]
pub struct HmtxTable {
    advances: Vec<u16>,
    lsbs: Vec<i16>,
    last_advance: u16,
}

impl HmtxTable {
    /// Executes `parse` on `HmtxTable`.
    pub fn parse(
        raw: &[u8],
        number_of_hmetrics: u16,
        num_glyphs: u16,
        default_upem: u16,
    ) -> Result<Self, FontError> {
        let nhm = (number_of_hmetrics as usize).max(1);
        let ng = (num_glyphs as usize).max(nhm);
        if raw.len() < 4 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::HMTX,
                detail: "hmtx table under 4 bytes",
            });
        }
        let avail_hm = nhm.min(raw.len() / 4).max(1);
        let mut advances = Vec::with_capacity(avail_hm);
        let mut lsbs = Vec::with_capacity(ng);

        for i in 0..avail_hm {
            let p = i * 4;
            advances.push(be_u16_at(raw, p).unwrap_or(default_upem));
            lsbs.push(be_i16_at(raw, p + 2).unwrap_or(0));
        }
        let last_advance = *advances.last().unwrap_or(&default_upem);
        let extra_base = avail_hm * 4;
        let extra_avail = (raw.len().saturating_sub(extra_base)) / 2;
        for i in 0..extra_avail.min(ng.saturating_sub(avail_hm)) {
            lsbs.push(be_i16_at(raw, extra_base + i * 2).unwrap_or(0));
        }
        Ok(Self {
            advances,
            lsbs,
            last_advance,
        })
    }

    /// Executes `advance_width` on `HmtxTable`.
    #[inline]
    pub fn advance_width(&self, gid: u16) -> u16 {
        self.advances
            .get(gid as usize)
            .copied()
            .unwrap_or(self.last_advance)
    }

    /// Executes `left_side_bearing` on `HmtxTable`.
    #[inline]
    pub fn left_side_bearing(&self, gid: u16) -> i16 {
        self.lsbs.get(gid as usize).copied().unwrap_or(0)
    }
}

/// Represents `VheaTable` (vhea table) in `metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VheaTable {
    pub vert_typo_ascender: i16,
    pub vert_typo_descender: i16,
    pub vert_typo_line_gap: i16,
    pub advance_height_max: u16,
    pub num_of_long_ver_metrics: u16,
}

impl VheaTable {
    /// Executes `parse` on `VheaTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 36 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::VHEA,
                detail: "vhea table under 36 bytes",
            });
        }
        Ok(Self {
            vert_typo_ascender: be_i16_at(raw, 4).unwrap_or(500),
            vert_typo_descender: be_i16_at(raw, 6).unwrap_or(-500),
            vert_typo_line_gap: be_i16_at(raw, 8).unwrap_or(0),
            advance_height_max: be_u16_at(raw, 10).unwrap_or(1000),
            num_of_long_ver_metrics: be_u16_at(raw, 34).unwrap_or(1),
        })
    }
}

/// Represents `VmtxTable` (vmtx table) in `metrics`.
#[derive(Debug, Clone)]
pub struct VmtxTable {
    advance_heights: Vec<u16>,
    tsbs: Vec<i16>,
    last_advance_height: u16,
}

impl VmtxTable {
    /// Executes `parse` on `VmtxTable`.
    pub fn parse(
        raw: &[u8],
        num_long_ver_metrics: u16,
        num_glyphs: u16,
        default_upem: u16,
    ) -> Result<Self, FontError> {
        if raw.len() < 4 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::VMTX,
                detail: "vmtx table under 4 bytes",
            });
        }
        let nvm = (num_long_ver_metrics as usize).min(raw.len() / 4).max(1);
        let ng = (num_glyphs as usize).max(nvm);
        let mut advance_heights = Vec::with_capacity(nvm);
        let mut tsbs = Vec::with_capacity(ng);
        for i in 0..nvm {
            let p = i * 4;
            advance_heights.push(be_u16_at(raw, p).unwrap_or(default_upem));
            tsbs.push(be_i16_at(raw, p + 2).unwrap_or(0));
        }
        let last_advance_height = *advance_heights.last().unwrap_or(&default_upem);
        let extra_base = nvm * 4;
        let extra_avail = (raw.len().saturating_sub(extra_base)) / 2;
        for i in 0..extra_avail.min(ng.saturating_sub(nvm)) {
            tsbs.push(be_i16_at(raw, extra_base + i * 2).unwrap_or(0));
        }
        Ok(Self {
            advance_heights,
            tsbs,
            last_advance_height,
        })
    }

    /// Executes `advance_height` on `VmtxTable`.
    #[inline]
    pub fn advance_height(&self, gid: u16) -> u16 {
        self.advance_heights
            .get(gid as usize)
            .copied()
            .unwrap_or(self.last_advance_height)
    }

    /// Executes `top_side_bearing` on `VmtxTable`.
    #[inline]
    pub fn top_side_bearing(&self, gid: u16) -> i16 {
        self.tsbs.get(gid as usize).copied().unwrap_or(0)
    }
}

/// Represents `VorgTable` (vorg table) in `metrics`.
#[derive(Debug, Clone)]
pub struct VorgTable {
    pub default_vert_origin_y: i16,
    metrics: Vec<(u16, i16)>,
}

impl VorgTable {
    /// Executes `parse` on `VorgTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 8 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::VORG,
                detail: "VORG table under 8 bytes",
            });
        }
        let default_vert_origin_y = be_i16_at(raw, 4).unwrap_or(880);
        let count = be_u16_at(raw, 6).unwrap_or(0) as usize;
        if 8 + count.saturating_mul(4) > raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::VORG,
                detail: "VORG metric records truncated",
            });
        }
        let mut metrics = Vec::with_capacity(count);
        for i in 0..count {
            let p = 8 + i * 4;
            let gid = be_u16_at(raw, p).unwrap_or(0);
            let y = be_i16_at(raw, p + 2).unwrap_or(default_vert_origin_y);
            metrics.push((gid, y));
        }
        metrics.sort_by_key(|m| m.0);
        Ok(Self {
            default_vert_origin_y,
            metrics,
        })
    }

    /// Executes `vert_origin_y` on `VorgTable`.
    #[inline]
    pub fn vert_origin_y(&self, gid: u16) -> i16 {
        match self.metrics.binary_search_by_key(&gid, |m| m.0) {
            Ok(idx) => self.metrics[idx].1,
            Err(_) => self.default_vert_origin_y,
        }
    }
}

/// Represents `TrakTrackEntry` (trak track entry) in `metrics`.
#[derive(Debug, Clone)]
pub struct TrakTrackEntry {
    pub track_fixed_q16: i32,
    pub per_size_values: Vec<i16>,
}

/// Represents `TrakTable` (trak table) in `metrics`.
#[derive(Debug, Clone)]
pub struct TrakTable {
    pub sizes_fixed_q16: Vec<i32>,
    pub tracks: Vec<TrakTrackEntry>,
}

impl TrakTable {
    /// Executes `parse` on `TrakTable`.
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 12 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::TRAK,
                detail: "trak table under 12 bytes",
            });
        }
        let horiz_off = be_u16_at(raw, 6).unwrap_or(0) as usize;
        if horiz_off == 0 || horiz_off + 8 > raw.len() {
            return Ok(Self {
                sizes_fixed_q16: Vec::new(),
                tracks: Vec::new(),
            });
        }
        let n_tracks = be_u16_at(raw, horiz_off).unwrap_or(0) as usize;
        let n_sizes = be_u16_at(raw, horiz_off + 2).unwrap_or(0) as usize;
        let size_table_off = be_u32_at(raw, horiz_off + 4).unwrap_or(0) as usize;

        if n_tracks == 0
            || n_sizes == 0
            || n_tracks > 32
            || n_sizes > 128
            || size_table_off + n_sizes * 4 > raw.len()
            || horiz_off + 8 + n_tracks * 8 > raw.len()
        {
            return Ok(Self {
                sizes_fixed_q16: Vec::new(),
                tracks: Vec::new(),
            });
        }

        let mut sizes_fixed_q16 = Vec::with_capacity(n_sizes);
        for s in 0..n_sizes {
            sizes_fixed_q16.push(be_i32_at(raw, size_table_off + s * 4).unwrap_or(0));
        }

        let mut tracks = Vec::with_capacity(n_tracks);
        for t in 0..n_tracks {
            let rec = horiz_off + 8 + t * 8;
            let track_q16 = be_i32_at(raw, rec).unwrap_or(0);
            let val_off = be_u16_at(raw, rec + 6).unwrap_or(0) as usize;
            if val_off + n_sizes * 2 <= raw.len() {
                let mut vals = Vec::with_capacity(n_sizes);
                for s in 0..n_sizes {
                    vals.push(be_i16_at(raw, val_off + s * 2).unwrap_or(0));
                }
                tracks.push(TrakTrackEntry {
                    track_fixed_q16: track_q16,
                    per_size_values: vals,
                });
            }
        }
        tracks.sort_by_key(|t| t.track_fixed_q16);
        Ok(Self {
            sizes_fixed_q16,
            tracks,
        })
    }

    /// Executes `tracking_units_for_size` on `TrakTable`.
    pub fn tracking_units_for_size(&self, font_size: Q26Pt, track_level_q16: i32) -> i16 {
        if self.sizes_fixed_q16.is_empty() || self.tracks.is_empty() {
            return 0;
        }
        let Some(best) = self
            .tracks
            .iter()
            .min_by_key(|t| (t.track_fixed_q16 as i64 - track_level_q16 as i64).abs())
        else {
            return 0;
        };
        let size_q16 = (font_size.0 as i64 * 1024).clamp(0, i32::MAX as i64) as i32;
        if size_q16 <= self.sizes_fixed_q16[0] {
            return best.per_size_values[0];
        }
        let last = self.sizes_fixed_q16.len() - 1;
        if size_q16 >= self.sizes_fixed_q16[last] {
            return best.per_size_values[last];
        }
        for i in 0..last {
            let s0 = self.sizes_fixed_q16[i];
            let s1 = self.sizes_fixed_q16[i + 1];
            if size_q16 >= s0 && size_q16 <= s1 {
                let span = (s1 - s0).max(1) as i64;
                let v0 = best.per_size_values[i] as i64;
                let v1 = best.per_size_values[i + 1] as i64;
                let num = (size_q16 - s0) as i64;
                let prod = (v1 - v0) * num;
                let interp = if prod >= 0 {
                    (prod + span / 2) / span
                } else {
                    (prod - span / 2) / span
                };
                return (v0 + interp) as i16;
            }
        }
        0
    }
}
