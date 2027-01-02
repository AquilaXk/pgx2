#![forbid(unsafe_code)]

use pgx2_calc::{
    apple_2001_seconds_to_serial_days, serial_days_to_apple_2001_seconds, CalcError, CalcValue,
};
use pgx2_wire::{RawMessage, WireError};
use std::collections::BTreeMap;

pub const BNC_V1_MAX_VERSION: u8 = 4;
pub const BNC_V5_MAGIC_VERSION: u8 = 5;
pub const BNC_V5_HEADER_BYTES: usize = 12;
pub const BNC_TILE_MAX_ROWS: usize = 256;
pub const BNC_TILE_OFFSET_SLOTS: usize = 255;
pub const BNC_TILE_OFFSET_BYTES: usize = BNC_TILE_OFFSET_SLOTS * 2;
pub const BNC_EMPTY_SLOT_SENTINEL: u16 = 0xFFFF;

pub const BID128_EXP_BIAS: i32 = 6176;
pub const BID128_MAX_BIASED_EXP: i32 = 12_287;
pub const BID128_MAX_SIGNIFICAND: u128 = 9_999_999_999_999_999_999_999_999_999_999_999u128;

/// Synthetic `pgx2` and native shared flag: 128-bit IEEE decimal payload.
pub const BNC_FLAG_DECIMAL128: u32 = 0x0001;
/// Synthetic `pgx2` and native shared flag: 64-bit IEEE float payload.
pub const BNC_FLAG_NUMBER_F64: u32 = 0x0002;
/// Synthetic `pgx2` and native shared flag: 64-bit date or duration float payload.
pub const BNC_FLAG_DATE_OR_DUR_F64: u32 = 0x0004;
/// Synthetic `pgx2` and native shared flag: string table key (`u32`).
pub const BNC_FLAG_STRING_KEY: u32 = 0x0008;
/// Synthetic `pgx2` and native shared flag: rich-text table key (`u32`).
pub const BNC_FLAG_RICH_TEXT_KEY: u32 = 0x0010;
/// Synthetic `pgx2` and native shared flag: cell style table key (`u32`).
pub const BNC_FLAG_STYLE_KEY: u32 = 0x0020;
/// Synthetic `pgx2` flag: formula table key (`u32`).
pub const BNC_FLAG_FORMULA_KEY: u32 = 0x0040;
/// Synthetic `pgx2` flag: format table key (`u32`).
pub const BNC_FLAG_FORMAT_KEY: u32 = 0x0080;
/// Synthetic `pgx2` flag: conditional rule table key (`u32`).
pub const BNC_FLAG_COND_RULE_KEY: u32 = 0x0100;
/// Synthetic `pgx2` flag: comment table key (`u32`).
pub const BNC_FLAG_COMMENT_KEY: u32 = 0x0200;
/// Synthetic `pgx2` flag: border spec table key (`u32`).
pub const BNC_FLAG_BORDER_KEY: u32 = 0x0400;
/// Synthetic `pgx2` flag: inline background RGBA (`u32`).
pub const BNC_FLAG_BG_RGBA: u32 = 0x0800;
/// Synthetic `pgx2` flag: inline foreground RGBA (`u32`).
pub const BNC_FLAG_FG_RGBA: u32 = 0x1000;

/// Native BNC v5 cell flag: text style table (`DataStore.f7`) key.
pub const BNC_NATIVE_FLAG_TEXT_STYLE: u32 = 0x0040;
/// Native BNC v5 cell flag: conditional style set (`DataStore.f12`) key.
pub const BNC_NATIVE_FLAG_COND_STYLE: u32 = 0x0080;
/// Native BNC v5 cell flag: applied conditional rule style key.
pub const BNC_NATIVE_FLAG_COND_RULE_STYLE: u32 = 0x0100;
/// Native BNC v5 cell flag: formula table (`DataStore.f6`) key.
pub const BNC_NATIVE_FLAG_FORMULA: u32 = 0x0200;
/// Native BNC v5 cell flag: control cell spec (`DataStore.f21`) key.
pub const BNC_NATIVE_FLAG_CONTROL: u32 = 0x0400;
/// Native BNC v5 cell flag: formula error table key.
pub const BNC_NATIVE_FLAG_FORMULA_ERROR: u32 = 0x0800;
/// Native BNC v5 cell flag: suggest / autocomplete key.
pub const BNC_NATIVE_FLAG_SUGGEST: u32 = 0x1000;
/// Native BNC v5 cell flag: number format key.
pub const BNC_NATIVE_FLAG_NUM_FORMAT: u32 = 0x2000;
/// Native BNC v5 cell flag: currency format key.
pub const BNC_NATIVE_FLAG_CURRENCY_FORMAT: u32 = 0x4000;
/// Native BNC v5 cell flag: date/time format key.
pub const BNC_NATIVE_FLAG_DATE_FORMAT: u32 = 0x8000;
/// Native BNC v5 cell flag: duration format key.
pub const BNC_NATIVE_FLAG_DURATION_FORMAT: u32 = 0x1_0000;
/// Native BNC v5 cell flag: text format key.
pub const BNC_NATIVE_FLAG_TEXT_FORMAT: u32 = 0x2_0000;
/// Native BNC v5 cell flag: boolean format key.
pub const BNC_NATIVE_FLAG_BOOL_FORMAT: u32 = 0x4_0000;
/// Native BNC v5 cell flag: comment storage key.
pub const BNC_NATIVE_FLAG_COMMENT: u32 = 0x8_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BncCellKind {
    Empty = 0,
    Number = 2,
    Text = 3,
    Date = 5,
    Bool = 6,
    Duration = 7,
    Error = 8,
    RichText = 9,
}

impl BncCellKind {
    #[inline]
    pub const fn from_byte(b: u8) -> Self {
        match b {
            0 => BncCellKind::Empty,
            1 | 3 => BncCellKind::Text,
            2 | 10 => BncCellKind::Number,
            4 | 5 => BncCellKind::Date,
            6 => BncCellKind::Bool,
            7 => BncCellKind::Duration,
            8 => BncCellKind::Error,
            9 => BncCellKind::RichText,
            _ => BncCellKind::Empty,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BncHorizAlign {
    #[default]
    Auto = 0,
    Left = 1,
    Center = 2,
    Right = 3,
}

impl BncHorizAlign {
    #[inline]
    pub const fn from_bits(bits: u16) -> Self {
        match bits & 0x03 {
            1 => BncHorizAlign::Left,
            2 => BncHorizAlign::Center,
            3 => BncHorizAlign::Right,
            _ => BncHorizAlign::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BncVertAlign {
    Top = 0,
    #[default]
    Middle = 1,
    Bottom = 2,
}

impl BncVertAlign {
    #[inline]
    pub const fn from_bits(bits: u16) -> Self {
        match bits & 0x03 {
            0 => BncVertAlign::Top,
            2 => BncVertAlign::Bottom,
            _ => BncVertAlign::Middle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BncControlWidget {
    #[default]
    None,
    Checkbox,
    StarRating {
        max_stars: u8,
    },
    Slider,
    PopUpMenu,
}

impl BncControlWidget {
    pub const fn pack_bits(self) -> u16 {
        match self {
            BncControlWidget::None => 0,
            BncControlWidget::Checkbox => 1,
            BncControlWidget::StarRating { max_stars } => {
                let clamped = if max_stars == 0 || max_stars > 5 {
                    5
                } else {
                    max_stars
                };
                2 | ((clamped as u16) << 3)
            }
            BncControlWidget::Slider => 3,
            BncControlWidget::PopUpMenu => 4,
        }
    }

    pub const fn unpack_bits(bits: u16) -> Self {
        match bits & 0x07 {
            1 => BncControlWidget::Checkbox,
            2 => {
                let stars = ((bits >> 3) & 0x07) as u8;
                BncControlWidget::StarRating {
                    max_stars: if stars == 0 { 5 } else { stars },
                }
            }
            3 => BncControlWidget::Slider,
            4 => BncControlWidget::PopUpMenu,
            _ => BncControlWidget::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal128Payload(pub [u8; 16]);

impl Decimal128Payload {
    pub fn from_bid128_parts(neg: bool, mut coeff: u128, mut exp10: i32) -> Option<Self> {
        while coeff > BID128_MAX_SIGNIFICAND {
            coeff = (coeff + 5) / 10;
            exp10 = exp10.checked_add(1)?;
        }
        let biased = exp10.checked_add(BID128_EXP_BIAS)?;
        if !(0..=BID128_MAX_BIASED_EXP).contains(&biased) {
            return None;
        }
        let sign_bit = if neg { 1u128 << 127 } else { 0u128 };
        let bits = if (coeff >> 113) == 0 {
            sign_bit | ((biased as u128) << 113) | (coeff & ((1u128 << 113) - 1))
        } else {
            if (coeff >> 114) != 0 {
                return None;
            }
            sign_bit
                | (0b11u128 << 125)
                | ((biased as u128) << 111)
                | (coeff & ((1u128 << 111) - 1))
        };
        Some(Self(bits.to_le_bytes()))
    }

    pub fn from_f64_scaled(val: f64) -> Option<Self> {
        if !val.is_finite() {
            return None;
        }
        let neg = val.is_sign_negative() && val != 0.0;
        let abs_v = val.abs();
        if abs_v == 0.0 {
            return Self::from_bid128_parts(false, 0, 0);
        }
        let sci = format!("{:.15e}", abs_v);
        let (mant_str, exp_str) = sci.split_once('e')?;
        let base_exp: i32 = exp_str.parse().ok()?;
        let mut digits = String::with_capacity(18);
        let mut frac_digits = 0i32;
        let mut seen_dot = false;
        for ch in mant_str.chars() {
            if ch == '.' {
                seen_dot = true;
            } else if ch.is_ascii_digit() {
                digits.push(ch);
                if seen_dot {
                    frac_digits += 1;
                }
            }
        }
        while digits.len() > 1 && digits.ends_with('0') {
            digits.pop();
            frac_digits -= 1;
        }
        let coeff: u128 = digits.parse().ok()?;
        let exp10 = base_exp.checked_sub(frac_digits)?;
        Self::from_bid128_parts(neg, coeff, exp10)
    }

    pub fn decode_bid128_parts(self) -> Option<(bool, u128, i32)> {
        let bits = u128::from_le_bytes(self.0);
        let neg = (bits >> 127) != 0;
        let comb_hi = ((bits >> 125) & 0x03) as u8;
        let (biased_exp, mut coeff) = if comb_hi != 0b11 {
            let exp_bits = ((bits >> 113) & 0x3FFF) as i32;
            let sig = bits & ((1u128 << 113) - 1);
            (exp_bits, sig)
        } else {
            let comb_lo = ((bits >> 123) & 0x03) as u8;
            if comb_lo == 0b11 {
                return None;
            }
            let exp_bits = ((bits >> 111) & 0x3FFF) as i32;
            let sig = (1u128 << 113) | (bits & ((1u128 << 111) - 1));
            (exp_bits, sig)
        };
        if coeff > BID128_MAX_SIGNIFICAND {
            coeff = 0;
        }
        let exp10 = biased_exp - BID128_EXP_BIAS;
        Some((neg, coeff, exp10))
    }

    pub fn to_f64(self) -> Option<f64> {
        let (neg, coeff, exp10) = self.decode_bid128_parts()?;
        if coeff == 0 {
            return Some(if neg { -0.0 } else { 0.0 });
        }
        let dec_str = if neg {
            format!("-{}e{}", coeff, exp10)
        } else {
            format!("{}e{}", coeff, exp10)
        };
        let parsed: f64 = dec_str.parse().ok()?;
        if parsed.is_finite() {
            Some(parsed)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TileRowOccupancy256 {
    pub words: [u64; 4],
}

impl TileRowOccupancy256 {
    #[inline]
    pub const fn empty() -> Self {
        Self { words: [0; 4] }
    }

    #[inline]
    pub fn set(&mut self, local_row: u8) {
        let w = (local_row >> 6) as usize;
        let b = local_row & 63;
        self.words[w] |= 1u64 << b;
    }

    #[inline]
    pub fn clear(&mut self, local_row: u8) {
        let w = (local_row >> 6) as usize;
        let b = local_row & 63;
        self.words[w] &= !(1u64 << b);
    }

    #[inline]
    pub fn test(&self, local_row: u8) -> bool {
        let w = (local_row >> 6) as usize;
        let b = local_row & 63;
        (self.words[w] & (1u64 << b)) != 0
    }

    #[inline]
    pub fn count_ones(&self) -> u32 {
        self.words[0].count_ones()
            + self.words[1].count_ones()
            + self.words[2].count_ones()
            + self.words[3].count_ones()
    }

    pub fn iter_occupied_rows(&self) -> TileOccupiedRowIter {
        TileOccupiedRowIter {
            words: self.words,
            word_idx: 0,
        }
    }
}

pub struct TileOccupiedRowIter {
    words: [u64; 4],
    word_idx: usize,
}

impl Iterator for TileOccupiedRowIter {
    type Item = u8;

    fn next(&mut self) -> Option<Self::Item> {
        while self.word_idx < 4 {
            let w = self.words[self.word_idx];
            if w != 0 {
                let tz = w.trailing_zeros() as u8;
                self.words[self.word_idx] = w & (w - 1);
                return Some(((self.word_idx as u8) << 6) + tz);
            }
            self.word_idx += 1;
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BncV5CellRecord {
    pub value: CalcValue,
    pub rich_text: Option<String>,
    pub formula_key: Option<u32>,
    pub format_key: Option<u32>,
    pub cond_rule_key: Option<u32>,
    pub cond_rule_style_key: Option<u32>,
    pub style_key: Option<u32>,
    pub text_style_key: Option<u32>,
    pub control_key: Option<u32>,
    pub formula_error_key: Option<u32>,
    pub suggest_key: Option<u32>,
    pub comment_key: Option<u32>,
    pub border_key: Option<u32>,
    pub bg_rgba: Option<u32>,
    pub fg_rgba: Option<u32>,
    pub horiz_align: BncHorizAlign,
    pub vert_align: BncVertAlign,
    pub bold: bool,
    pub italic: bool,
    pub shaded: bool,
    pub row_span: u16,
    pub col_span: u16,
    pub widget: BncControlWidget,
    pub decimal128: Option<Decimal128Payload>,
}

impl Default for BncV5CellRecord {
    fn default() -> Self {
        Self {
            value: CalcValue::Empty,
            rich_text: None,
            formula_key: None,
            format_key: None,
            cond_rule_key: None,
            cond_rule_style_key: None,
            style_key: None,
            text_style_key: None,
            control_key: None,
            formula_error_key: None,
            suggest_key: None,
            comment_key: None,
            border_key: None,
            bg_rgba: None,
            fg_rgba: None,
            horiz_align: BncHorizAlign::Auto,
            vert_align: BncVertAlign::Middle,
            bold: false,
            italic: false,
            shaded: false,
            row_span: 1,
            col_span: 1,
            widget: BncControlWidget::None,
            decimal128: None,
        }
    }
}

impl BncV5CellRecord {
    pub fn is_trivially_empty(&self) -> bool {
        matches!(self.value, CalcValue::Empty)
            && self.rich_text.is_none()
            && self.formula_key.is_none()
            && self.format_key.is_none()
            && self.cond_rule_key.is_none()
            && self.cond_rule_style_key.is_none()
            && self.style_key.is_none()
            && self.text_style_key.is_none()
            && self.control_key.is_none()
            && self.formula_error_key.is_none()
            && self.border_key.is_none()
            && self.bg_rgba.is_none()
            && self.fg_rgba.is_none()
            && !self.bold
            && !self.italic
            && !self.shaded
            && self.row_span <= 1
            && self.col_span <= 1
            && self.widget == BncControlWidget::None
    }

    pub fn from_number(n: f64) -> Self {
        Self {
            value: CalcValue::number(n),
            horiz_align: BncHorizAlign::Right,
            decimal128: Decimal128Payload::from_f64_scaled(n),
            ..Self::default()
        }
    }

    pub fn from_text(s: impl Into<String>) -> Self {
        Self {
            value: CalcValue::Text(s.into()),
            horiz_align: BncHorizAlign::Left,
            ..Self::default()
        }
    }
}

pub fn decode_bnc_v1_cell_record(
    buf: &[u8],
    pos: usize,
    cell_end: usize,
    is_header_row: bool,
    strings: &BTreeMap<u32, String>,
    rich_texts: &BTreeMap<u32, String>,
) -> Option<BncV5CellRecord> {
    let end = cell_end.min(buf.len());
    if pos + 12 > end {
        return None;
    }
    let slice = &buf[pos..end];
    let ver = slice[0];
    if !(1..=BNC_V1_MAX_VERSION).contains(&ver) {
        return None;
    }
    let cell_type = slice[1];
    let flags16 = u16::from_le_bytes([slice[2], slice[3]]);
    let flags32 = u32::from_le_bytes([slice[4], slice[5], slice[6], slice[7]]);
    let is_v34_layout = (ver == 3 || ver == 4) && flags16 == 0 && flags32 != 0 && slice.len() >= 16;
    let mut off = if is_v34_layout { 12usize } else { 8usize };

    let read_u32 = |cursor: &mut usize| -> Option<u32> {
        if *cursor + 4 > slice.len() {
            return None;
        }
        let v = u32::from_le_bytes([
            slice[*cursor],
            slice[*cursor + 1],
            slice[*cursor + 2],
            slice[*cursor + 3],
        ]);
        *cursor += 4;
        Some(v)
    };
    let read_f64 = |cursor: &mut usize| -> Option<f64> {
        if *cursor + 8 > slice.len() {
            return None;
        }
        let mut a = [0u8; 8];
        a.copy_from_slice(&slice[*cursor..*cursor + 8]);
        *cursor += 8;
        Some(f64::from_le_bytes(a))
    };

    let (style_key, text_style_key, format_key, formula_key, mut str_key, rich_key, num_f64) =
        if is_v34_layout {
            let sk = if (flags32 & 0x0001) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let ts = if (flags32 & 0x0002) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let fmk = if (flags32 & 0x0004) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let fk = if (flags32 & 0x0008) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let mut s_key = None;
            let mut r_key = None;
            let mut n_val = None;
            if (flags32 & 0x0010) != 0 {
                match cell_type {
                    2 | 5 | 6 | 7 => n_val = read_f64(&mut off),
                    9 => r_key = read_u32(&mut off),
                    _ => s_key = read_u32(&mut off),
                }
            }
            if (flags32 & 0x0020) != 0 && n_val.is_none() && matches!(cell_type, 2 | 5 | 6 | 7) {
                n_val = read_f64(&mut off);
            }
            if s_key.is_none() && r_key.is_none() && matches!(cell_type, 1 | 3 | 9) {
                let mut scan = slice.len();
                while scan >= 16 {
                    let k = u32::from_le_bytes([
                        slice[scan - 4],
                        slice[scan - 3],
                        slice[scan - 2],
                        slice[scan - 1],
                    ]);
                    if cell_type == 9 && rich_texts.contains_key(&k) {
                        r_key = Some(k);
                        break;
                    }
                    if strings.contains_key(&k) {
                        s_key = Some(k);
                        break;
                    }
                    scan -= 4;
                }
            }
            (sk, ts, fmk, fk, s_key, r_key, n_val)
        } else {
            let sk = if (flags16 & 0x0001) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let fmk = if (flags16 & 0x0002) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let fk = if (flags16 & 0x0004) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let s_key = if (flags16 & 0x0008) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let r_key = if (flags16 & 0x0080) != 0 {
                read_u32(&mut off)
            } else {
                None
            };
            let n_val = if (flags16 & 0x0010) != 0
                || (flags16 & 0x0020) != 0
                || (flags16 & 0x0040) != 0
                || (off + 8 <= slice.len() && matches!(cell_type, 2 | 5 | 6 | 7))
            {
                read_f64(&mut off)
            } else {
                None
            };
            (sk, None, fmk, fk, s_key, r_key, n_val)
        };
    if is_v34_layout && cell_type == 3 {
        if let Some(k) = str_key {
            if !strings.contains_key(&k) && slice.len() >= 16 {
                let tail_k = u32::from_le_bytes([
                    slice[slice.len() - 4],
                    slice[slice.len() - 3],
                    slice[slice.len() - 2],
                    slice[slice.len() - 1],
                ]);
                if strings.contains_key(&tail_k) {
                    str_key = Some(tail_k);
                }
            }
        }
    }
    let fallback_str_key =
        if str_key.is_none() && off + 4 <= slice.len() && matches!(cell_type, 1 | 3 | 9) {
            read_u32(&mut off)
        } else {
            None
        };

    let kind = BncCellKind::from_byte(cell_type);
    let mut rich_text_out = None;
    let value = match kind {
        BncCellKind::Empty => CalcValue::Empty,
        BncCellKind::Number => CalcValue::number(num_f64.unwrap_or(0.0)),
        BncCellKind::Text => {
            let k = str_key.or(fallback_str_key).unwrap_or(0);
            CalcValue::Text(strings.get(&k).cloned().unwrap_or_default())
        }
        BncCellKind::Date => {
            CalcValue::DateSerial(apple_2001_seconds_to_serial_days(num_f64.unwrap_or(0.0)))
        }
        BncCellKind::Bool => CalcValue::Bool(num_f64.unwrap_or(0.0) != 0.0),
        BncCellKind::Duration => CalcValue::DurationSec(num_f64.unwrap_or(0.0)),
        BncCellKind::Error => CalcValue::Error(CalcError::Value),
        BncCellKind::RichText => {
            let rk = rich_key.or(str_key).or(fallback_str_key).unwrap_or(0);
            let txt = rich_texts
                .get(&rk)
                .or_else(|| strings.get(&rk))
                .cloned()
                .unwrap_or_default();
            rich_text_out = Some(txt.clone());
            CalcValue::Text(txt)
        }
    };

    let horiz_align = if matches!(
        value,
        CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_)
    ) {
        BncHorizAlign::Right
    } else {
        BncHorizAlign::Auto
    };

    Some(BncV5CellRecord {
        value,
        rich_text: rich_text_out,
        formula_key,
        format_key,
        style_key,
        text_style_key,
        horiz_align,
        bold: is_header_row,
        shaded: is_header_row,
        ..BncV5CellRecord::default()
    })
}

#[derive(Debug, Clone, Copy)]
pub struct BncV5Cursor<'a> {
    buf: &'a [u8],
    base: usize,
    pub cell_kind: BncCellKind,
    pub meta_bits: u16,
    pub raw_row_span: u16,
    pub raw_col_span: u16,
    pub flags: u32,
}

impl<'a> BncV5Cursor<'a> {
    #[inline]
    pub fn open(buf: &'a [u8], pos: usize) -> Option<Self> {
        if pos
            .checked_add(BNC_V5_HEADER_BYTES)
            .map(|e| e > buf.len())
            .unwrap_or(true)
            || buf[pos] != BNC_V5_MAGIC_VERSION
        {
            return None;
        }
        let cell_kind = BncCellKind::from_byte(buf[pos + 1]);
        let meta_bits = u16::from_le_bytes([buf[pos + 2], buf[pos + 3]]);
        let raw_row_span = u16::from_le_bytes([buf[pos + 4], buf[pos + 5]]);
        let raw_col_span = u16::from_le_bytes([buf[pos + 6], buf[pos + 7]]);
        let flags = u32::from_le_bytes([buf[pos + 8], buf[pos + 9], buf[pos + 10], buf[pos + 11]]);
        Some(Self {
            buf,
            base: pos,
            cell_kind,
            meta_bits,
            raw_row_span,
            raw_col_span,
            flags,
        })
    }

    #[inline]
    pub const fn numeric_prefix_end(&self) -> usize {
        let d128 = ((self.flags & BNC_FLAG_DECIMAL128) as usize) * 16;
        let f64_a = (((self.flags >> 1) & 1) as usize) * 8;
        let f64_b = (((self.flags >> 2) & 1) as usize) * 8;
        self.base + BNC_V5_HEADER_BYTES + d128 + f64_a + f64_b
    }

    #[inline]
    pub fn read_decimal128(&self) -> Option<Decimal128Payload> {
        if (self.flags & BNC_FLAG_DECIMAL128) == 0 {
            return None;
        }
        let off = self.base + BNC_V5_HEADER_BYTES;
        if off + 16 > self.buf.len() {
            return None;
        }
        let mut raw = [0u8; 16];
        raw.copy_from_slice(&self.buf[off..off + 16]);
        Some(Decimal128Payload(raw))
    }

    #[inline]
    pub fn read_number_f64_branchless(&self) -> Option<f64> {
        if let Some(d128) = self.read_decimal128() {
            if let Some(v) = d128.to_f64() {
                return Some(v);
            }
        }
        if (self.flags & BNC_FLAG_NUMBER_F64) != 0 {
            let off = self.base
                + BNC_V5_HEADER_BYTES
                + (((self.flags & BNC_FLAG_DECIMAL128) as usize) * 16);
            if off + 8 <= self.buf.len() {
                let mut a = [0u8; 8];
                a.copy_from_slice(&self.buf[off..off + 8]);
                return Some(f64::from_le_bytes(a));
            }
        }
        if (self.flags & BNC_FLAG_DATE_OR_DUR_F64) != 0 {
            let off = self.base
                + BNC_V5_HEADER_BYTES
                + (((self.flags & BNC_FLAG_DECIMAL128) as usize) * 16)
                + ((((self.flags >> 1) & 1) as usize) * 8);
            if off + 8 <= self.buf.len() {
                let mut a = [0u8; 8];
                a.copy_from_slice(&self.buf[off..off + 8]);
                return Some(f64::from_le_bytes(a));
            }
        }
        None
    }

    #[inline]
    pub fn read_date_or_duration_f64(&self) -> Option<f64> {
        if (self.flags & BNC_FLAG_DATE_OR_DUR_F64) == 0 {
            return None;
        }
        let off = self.base
            + BNC_V5_HEADER_BYTES
            + (((self.flags & BNC_FLAG_DECIMAL128) as usize) * 16)
            + ((((self.flags >> 1) & 1) as usize) * 8);
        if off + 8 > self.buf.len() {
            return None;
        }
        let mut a = [0u8; 8];
        a.copy_from_slice(&self.buf[off..off + 8]);
        Some(f64::from_le_bytes(a))
    }

    #[inline]
    pub fn read_u32_slot_popcnt(&self, slot_flag: u32) -> Option<u32> {
        if slot_flag < BNC_FLAG_STRING_KEY
            || !slot_flag.is_power_of_two()
            || (self.flags & slot_flag) == 0
        {
            return None;
        }
        let slot_domain = self.flags >> 3;
        let target_bit = slot_flag >> 3;
        let preceding_mask = target_bit - 1;
        let preceding_slots = (slot_domain & preceding_mask).count_ones() as usize;
        let off = self
            .numeric_prefix_end()
            .checked_add(preceding_slots.checked_mul(4)?)?;
        if off.checked_add(4).is_none_or(|e| e > self.buf.len()) {
            return None;
        }
        Some(u32::from_le_bytes([
            self.buf[off],
            self.buf[off + 1],
            self.buf[off + 2],
            self.buf[off + 3],
        ]))
    }

    /// Returns the rich-text DataList key (`BNC_FLAG_RICH_TEXT_KEY`) for this BNC v5 cell when present.
    #[doc(hidden)]
    #[inline]
    pub fn rich_text_key(&self) -> Option<u32> {
        self.read_u32_slot_popcnt(BNC_FLAG_RICH_TEXT_KEY)
    }

    pub fn decode_record(
        &self,
        is_header_row: bool,
        strings: &BTreeMap<u32, String>,
        rich_texts: &BTreeMap<u32, String>,
    ) -> BncV5CellRecord {
        let pgx2_ext_marker = (self.meta_bits & 0x8000) != 0;
        let horiz_align = if pgx2_ext_marker {
            BncHorizAlign::from_bits(self.meta_bits)
        } else {
            BncHorizAlign::Auto
        };
        let vert_align = if pgx2_ext_marker {
            BncVertAlign::from_bits(self.meta_bits >> 2)
        } else {
            BncVertAlign::Middle
        };
        let bold = if pgx2_ext_marker {
            (self.meta_bits & (1 << 4)) != 0
        } else {
            is_header_row
        };
        let shaded = if pgx2_ext_marker {
            (self.meta_bits & (1 << 5)) != 0
        } else {
            is_header_row
        };
        let italic = if pgx2_ext_marker {
            (self.meta_bits & (1 << 6)) != 0
        } else {
            false
        };
        let widget = if pgx2_ext_marker {
            BncControlWidget::unpack_bits((self.meta_bits >> 7) & 0x3F)
        } else {
            BncControlWidget::None
        };

        let row_span = if pgx2_ext_marker && self.raw_row_span > 1 {
            self.raw_row_span
        } else {
            1
        };
        let col_span = if pgx2_ext_marker && self.raw_col_span > 1 {
            self.raw_col_span
        } else {
            1
        };

        let decimal128 = self.read_decimal128();
        let num_val = self.read_number_f64_branchless();
        let date_dur_val = self.read_date_or_duration_f64().or(num_val);
        let str_key = self.read_u32_slot_popcnt(BNC_FLAG_STRING_KEY);
        let rich_key = self.read_u32_slot_popcnt(BNC_FLAG_RICH_TEXT_KEY);
        let style_key = self.read_u32_slot_popcnt(BNC_FLAG_STYLE_KEY);
        let (
            text_style_key,
            formula_key,
            format_key,
            cond_rule_key,
            cond_rule_style_key,
            control_key,
            formula_error_key,
            suggest_key,
            comment_key,
            border_key,
            bg_rgba,
            fg_rgba,
        ) = if pgx2_ext_marker {
            (
                None,
                self.read_u32_slot_popcnt(BNC_FLAG_FORMULA_KEY),
                self.read_u32_slot_popcnt(BNC_FLAG_FORMAT_KEY),
                self.read_u32_slot_popcnt(BNC_FLAG_COND_RULE_KEY),
                None,
                None,
                None,
                None,
                self.read_u32_slot_popcnt(BNC_FLAG_COMMENT_KEY),
                self.read_u32_slot_popcnt(BNC_FLAG_BORDER_KEY),
                self.read_u32_slot_popcnt(BNC_FLAG_BG_RGBA),
                self.read_u32_slot_popcnt(BNC_FLAG_FG_RGBA),
            )
        } else {
            let raw_type = self.buf[self.base + 1];
            let native_fmt = match raw_type {
                10 => self
                    .read_u32_slot_popcnt(BNC_NATIVE_FLAG_CURRENCY_FORMAT)
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_NUM_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_TEXT_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_DATE_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_DURATION_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_BOOL_FORMAT)),
                4 | 5 => self
                    .read_u32_slot_popcnt(BNC_NATIVE_FLAG_DATE_FORMAT)
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_NUM_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_TEXT_FORMAT)),
                6 => self
                    .read_u32_slot_popcnt(BNC_NATIVE_FLAG_BOOL_FORMAT)
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_NUM_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_TEXT_FORMAT)),
                7 => self
                    .read_u32_slot_popcnt(BNC_NATIVE_FLAG_DURATION_FORMAT)
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_NUM_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_TEXT_FORMAT)),
                1 | 3 | 9 => self
                    .read_u32_slot_popcnt(BNC_NATIVE_FLAG_TEXT_FORMAT)
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_NUM_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_CURRENCY_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_DATE_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_DURATION_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_BOOL_FORMAT)),
                _ => self
                    .read_u32_slot_popcnt(BNC_NATIVE_FLAG_NUM_FORMAT)
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_CURRENCY_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_DATE_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_DURATION_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_TEXT_FORMAT))
                    .or_else(|| self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_BOOL_FORMAT)),
            };
            (
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_TEXT_STYLE),
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_FORMULA),
                native_fmt,
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_COND_STYLE),
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_COND_RULE_STYLE),
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_CONTROL),
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_FORMULA_ERROR),
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_SUGGEST),
                self.read_u32_slot_popcnt(BNC_NATIVE_FLAG_COMMENT),
                None,
                None,
                None,
            )
        };

        let mut rich_text_out = None;
        let value = match self.cell_kind {
            BncCellKind::Empty => CalcValue::Empty,
            BncCellKind::Number => CalcValue::number(num_val.unwrap_or(0.0)),
            BncCellKind::Text => {
                let k = str_key.unwrap_or(0);
                CalcValue::Text(strings.get(&k).cloned().unwrap_or_default())
            }
            BncCellKind::Date => {
                let apple_sec = date_dur_val.unwrap_or(0.0);
                CalcValue::DateSerial(apple_2001_seconds_to_serial_days(apple_sec))
            }
            BncCellKind::Bool => CalcValue::Bool(num_val.unwrap_or(0.0) != 0.0),
            BncCellKind::Duration => CalcValue::DurationSec(date_dur_val.unwrap_or(0.0)),
            BncCellKind::Error => {
                let code = (num_val.unwrap_or(3.0).round() as u8).clamp(1, 9);
                let err = match code {
                    1 => CalcError::Null,
                    2 => CalcError::DivZero,
                    3 => CalcError::Value,
                    4 => CalcError::Ref,
                    5 => CalcError::Name,
                    6 => CalcError::Num,
                    7 => CalcError::Na,
                    8 => CalcError::Cycle,
                    _ => CalcError::Budget,
                };
                CalcValue::Error(err)
            }
            BncCellKind::RichText => {
                let rk = rich_key.or(str_key).unwrap_or(0);
                let txt = rich_texts
                    .get(&rk)
                    .or_else(|| strings.get(&rk))
                    .cloned()
                    .unwrap_or_default();
                rich_text_out = Some(txt.clone());
                CalcValue::Text(txt)
            }
        };

        let resolved_horiz = if horiz_align == BncHorizAlign::Auto
            && matches!(
                value,
                CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_)
            ) {
            BncHorizAlign::Right
        } else {
            horiz_align
        };

        BncV5CellRecord {
            value,
            rich_text: rich_text_out,
            formula_key,
            format_key,
            cond_rule_key,
            cond_rule_style_key,
            style_key,
            text_style_key,
            control_key,
            formula_error_key,
            suggest_key,
            comment_key,
            border_key,
            bg_rgba,
            fg_rgba,
            horiz_align: resolved_horiz,
            vert_align,
            bold,
            italic,
            shaded,
            row_span,
            col_span,
            widget,
            decimal128,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct TableDataInterner {
    map: BTreeMap<String, u32>,
    entries: Vec<(u32, String)>,
}

impl TableDataInterner {
    pub fn intern(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.map.get(s) {
            return id;
        }
        let id = (self.entries.len() as u32) + 1;
        self.map.insert(s.to_string(), id);
        self.entries.push((id, s.to_string()));
        id
    }

    pub fn entries(&self) -> &[(u32, String)] {
        &self.entries
    }

    pub fn to_lookup_map(&self) -> BTreeMap<u32, String> {
        self.entries.iter().cloned().collect()
    }
}

pub fn encode_bnc_v5_cell(
    rec: &BncV5CellRecord,
    string_interner: &mut TableDataInterner,
    out_buf: &mut Vec<u8>,
) {
    let mut flags: u32 = 0;
    let mut d128_opt: Option<[u8; 16]> = None;
    let mut num_f64_opt: Option<f64> = None;
    let mut date_dur_opt: Option<f64> = None;
    let mut str_key_opt: Option<u32> = None;
    let mut rich_key_opt: Option<u32> = None;

    let kind = if rec.rich_text.is_some() {
        BncCellKind::RichText
    } else {
        match &rec.value {
            CalcValue::Empty => BncCellKind::Empty,
            CalcValue::Number(_) => BncCellKind::Number,
            CalcValue::Text(_) => BncCellKind::Text,
            CalcValue::Bool(_) => BncCellKind::Bool,
            CalcValue::DateSerial(_) => BncCellKind::Date,
            CalcValue::DurationSec(_) => BncCellKind::Duration,
            CalcValue::Error(_) => BncCellKind::Error,
            CalcValue::Array(m) => match m.top_left() {
                CalcValue::Number(_) => BncCellKind::Number,
                CalcValue::Text(_) => BncCellKind::Text,
                CalcValue::Bool(_) => BncCellKind::Bool,
                CalcValue::DateSerial(_) => BncCellKind::Date,
                CalcValue::DurationSec(_) => BncCellKind::Duration,
                CalcValue::Error(_) => BncCellKind::Error,
                _ => BncCellKind::Empty,
            },
            _ => BncCellKind::Empty,
        }
    };

    if let Some(d128) = rec.decimal128 {
        flags |= BNC_FLAG_DECIMAL128;
        d128_opt = Some(d128.0);
    }

    match &rec.value.scalar() {
        CalcValue::Empty => {}
        CalcValue::Number(n) => {
            if d128_opt.is_none() {
                if let Some(auto_bid) = Decimal128Payload::from_f64_scaled(*n) {
                    flags |= BNC_FLAG_DECIMAL128;
                    d128_opt = Some(auto_bid.0);
                }
            }
            flags |= BNC_FLAG_NUMBER_F64;
            num_f64_opt = Some(*n);
        }
        CalcValue::Bool(b) => {
            flags |= BNC_FLAG_NUMBER_F64;
            num_f64_opt = Some(if *b { 1.0 } else { 0.0 });
        }
        CalcValue::DateSerial(days) => {
            flags |= BNC_FLAG_DATE_OR_DUR_F64;
            date_dur_opt = Some(serial_days_to_apple_2001_seconds(*days));
        }
        CalcValue::DurationSec(sec) => {
            flags |= BNC_FLAG_DATE_OR_DUR_F64;
            date_dur_opt = Some(*sec);
        }
        CalcValue::Error(e) => {
            flags |= BNC_FLAG_NUMBER_F64;
            num_f64_opt = Some(e.excel_error_type() as f64);
        }
        CalcValue::Text(s) => {
            let k = string_interner.intern(s);
            if rec.rich_text.is_some() {
                flags |= BNC_FLAG_RICH_TEXT_KEY;
                rich_key_opt = Some(k);
            } else {
                flags |= BNC_FLAG_STRING_KEY;
                str_key_opt = Some(k);
            }
        }
        CalcValue::Array(_) => {}
        _ => {}
    }

    if rec.style_key.is_some() {
        flags |= BNC_FLAG_STYLE_KEY;
    }
    if rec.formula_key.is_some() {
        flags |= BNC_FLAG_FORMULA_KEY;
    }
    if rec.format_key.is_some() {
        flags |= BNC_FLAG_FORMAT_KEY;
    }
    if rec.cond_rule_key.is_some() {
        flags |= BNC_FLAG_COND_RULE_KEY;
    }
    if rec.comment_key.is_some() {
        flags |= BNC_FLAG_COMMENT_KEY;
    }
    if rec.border_key.is_some() {
        flags |= BNC_FLAG_BORDER_KEY;
    }
    if rec.bg_rgba.is_some() {
        flags |= BNC_FLAG_BG_RGBA;
    }
    if rec.fg_rgba.is_some() {
        flags |= BNC_FLAG_FG_RGBA;
    }

    let meta_bits: u16 = 0x8000
        | ((rec.horiz_align as u16) & 0x03)
        | (((rec.vert_align as u16) & 0x03) << 2)
        | (if rec.bold { 1 << 4 } else { 0 })
        | (if rec.shaded { 1 << 5 } else { 0 })
        | (if rec.italic { 1 << 6 } else { 0 })
        | ((rec.widget.pack_bits() & 0x3F) << 7);

    out_buf.push(BNC_V5_MAGIC_VERSION);
    out_buf.push(kind as u8);
    out_buf.extend_from_slice(&meta_bits.to_le_bytes());
    out_buf.extend_from_slice(&rec.row_span.max(1).to_le_bytes());
    out_buf.extend_from_slice(&rec.col_span.max(1).to_le_bytes());
    out_buf.extend_from_slice(&flags.to_le_bytes());

    if let Some(d128) = d128_opt {
        out_buf.extend_from_slice(&d128);
    }
    if let Some(n) = num_f64_opt {
        out_buf.extend_from_slice(&n.to_le_bytes());
    }
    if let Some(dt) = date_dur_opt {
        out_buf.extend_from_slice(&dt.to_le_bytes());
    }
    for k in [
        str_key_opt,
        rich_key_opt,
        rec.style_key,
        rec.formula_key,
        rec.format_key,
        rec.cond_rule_key,
        rec.comment_key,
        rec.border_key,
        rec.bg_rgba,
        rec.fg_rgba,
    ]
    .into_iter()
    .flatten()
    {
        out_buf.extend_from_slice(&k.to_le_bytes());
    }
}

/// Scales a raw `u16` `TST.TileRowInfo` offset into a byte offset inside `storage_buf`,
/// multiplying by 4 with checked arithmetic when `has_wide_offsets` (`f8`) is enabled and
/// rejecting out-of-bounds offsets fail-closed.
pub fn resolve_tile_row_byte_offset(
    raw_off: u16,
    has_wide_offsets: bool,
    buf_len: usize,
) -> Result<Option<usize>, WireError> {
    if raw_off == BNC_EMPTY_SLOT_SENTINEL {
        return Ok(None);
    }
    let byte_off = if has_wide_offsets {
        (raw_off as usize)
            .checked_mul(4)
            .ok_or(WireError::UnexpectedEof)?
    } else {
        raw_off as usize
    };
    if byte_off >= buf_len {
        return Err(WireError::UnexpectedEof);
    }
    Ok(Some(byte_off))
}

#[derive(Debug, Clone)]
pub struct BncEncodedRow {
    pub local_row: u8,
    pub populated_cells: u16,
    pub storage_buf: Vec<u8>,
    pub col_offsets: [u16; BNC_TILE_OFFSET_SLOTS],
    pub has_wide_offsets: bool,
}

impl BncEncodedRow {
    pub fn to_wire_row_bytes(&self) -> Vec<u8> {
        let mut offset_bytes = Vec::with_capacity(BNC_TILE_OFFSET_BYTES);
        for slot in self.col_offsets {
            offset_bytes.extend_from_slice(&slot.to_le_bytes());
        }
        let mut v1_buf = Vec::with_capacity((self.populated_cells as usize) * 12);
        let mut v1_offsets = Vec::with_capacity(BNC_TILE_OFFSET_BYTES);
        for slot in self.col_offsets {
            if slot == BNC_EMPTY_SLOT_SENTINEL {
                v1_offsets.extend_from_slice(&BNC_EMPTY_SLOT_SENTINEL.to_le_bytes());
            } else {
                let v1_off = (v1_buf.len().min(0xFFFE)) as u16;
                v1_offsets.extend_from_slice(&v1_off.to_le_bytes());
                v1_buf.extend_from_slice(&[4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            }
        }
        let mut msg = RawMessage::default();
        msg.set_varint(1, self.local_row as u64);
        msg.set_varint(2, self.populated_cells as u64);
        msg.set_bytes(3, v1_buf);
        msg.set_bytes(4, v1_offsets);
        msg.set_varint(5, BNC_V5_MAGIC_VERSION as u64);
        msg.set_bytes(6, self.storage_buf.clone());
        msg.set_bytes(7, offset_bytes);
        if self.has_wide_offsets {
            msg.set_bool(8, true);
        }
        msg.encode()
    }

    pub fn from_wire_row_bytes(raw: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(raw)?;
        let local_row = (msg.get_varint(1).unwrap_or(0) & 0xFF) as u8;
        let populated_cells = msg.get_varint(2).unwrap_or(0) as u16;
        let has_wide_offsets = msg.get_bool(8).unwrap_or(false);
        let (storage_buf, off_opt) = match (msg.get_bytes(6), msg.get_bytes(7)) {
            (Some(b6), Some(o7)) if !b6.is_empty() => (b6.to_vec(), Some(o7)),
            _ => (msg.get_bytes(3).unwrap_or(&[]).to_vec(), msg.get_bytes(4)),
        };
        let mut col_offsets = [BNC_EMPTY_SLOT_SENTINEL; BNC_TILE_OFFSET_SLOTS];
        if let Some(off_b) = off_opt {
            let slots = (off_b.len() / 2).min(BNC_TILE_OFFSET_SLOTS);
            for (c, slot) in col_offsets.iter_mut().enumerate().take(slots) {
                let raw_off = u16::from_le_bytes([off_b[c * 2], off_b[c * 2 + 1]]);
                let _ = resolve_tile_row_byte_offset(raw_off, has_wide_offsets, storage_buf.len())?;
                *slot = raw_off;
            }
        }
        Ok(Self {
            local_row,
            populated_cells,
            storage_buf,
            col_offsets,
            has_wide_offsets,
        })
    }

    #[inline]
    pub fn cursor_at_col(&self, col: usize) -> Option<BncV5Cursor<'_>> {
        if col >= BNC_TILE_OFFSET_SLOTS {
            return None;
        }
        let off = self.col_offsets[col];
        let byte_off =
            resolve_tile_row_byte_offset(off, self.has_wide_offsets, self.storage_buf.len())
                .ok()??;
        BncV5Cursor::open(&self.storage_buf, byte_off)
    }
}

#[derive(Debug, Clone)]
pub struct BncTile256 {
    pub tile_bucket: u32,
    pub row_occupancy: TileRowOccupancy256,
    pub rows: Vec<Option<BncEncodedRow>>,
}

impl BncTile256 {
    pub fn new(tile_bucket: u32) -> Self {
        Self {
            tile_bucket,
            row_occupancy: TileRowOccupancy256::empty(),
            rows: vec![None; BNC_TILE_MAX_ROWS],
        }
    }

    pub fn set_encoded_row(&mut self, row: BncEncodedRow) {
        let lr = row.local_row;
        if row.populated_cells > 0 {
            self.row_occupancy.set(lr);
            self.rows[lr as usize] = Some(row);
        } else {
            self.row_occupancy.clear(lr);
            self.rows[lr as usize] = None;
        }
    }

    pub fn encode_row_from_cells(
        &mut self,
        local_row: u8,
        cols: u32,
        row_cells: &BTreeMap<u32, BncV5CellRecord>,
        interner: &mut TableDataInterner,
    ) {
        let mut storage_buf = Vec::new();
        let mut col_offsets = [BNC_EMPTY_SLOT_SENTINEL; BNC_TILE_OFFSET_SLOTS];
        let mut populated = 0u16;
        let max_c = (cols as usize).min(BNC_TILE_OFFSET_SLOTS);

        for (c, off_slot) in col_offsets.iter_mut().enumerate().take(max_c) {
            let Some(rec) = row_cells.get(&(c as u32)) else {
                continue;
            };
            if rec.is_trivially_empty() {
                continue;
            }
            if storage_buf.len() >= (u16::MAX as usize) {
                break;
            }
            *off_slot = storage_buf.len() as u16;
            encode_bnc_v5_cell(rec, interner, &mut storage_buf);
            populated += 1;
        }

        self.set_encoded_row(BncEncodedRow {
            local_row,
            populated_cells: populated,
            storage_buf,
            col_offsets,
            has_wide_offsets: false,
        });
    }

    pub fn project_column_f64_popcnt(&self, col: usize, out: &mut Vec<(u32, f64)>) {
        if col >= BNC_TILE_OFFSET_SLOTS {
            return;
        }
        let base_row = self.tile_bucket * (BNC_TILE_MAX_ROWS as u32);
        for local_r in self.row_occupancy.iter_occupied_rows() {
            if let Some(enc_row) = &self.rows[local_r as usize] {
                if let Some(cur) = enc_row.cursor_at_col(col) {
                    if let Some(val) = cur.read_number_f64_branchless() {
                        out.push((base_row + (local_r as u32), val));
                    }
                }
            }
        }
    }

    pub fn project_column_u32_slot_popcnt(
        &self,
        col: usize,
        slot_flag: u32,
        out: &mut Vec<(u32, u32)>,
    ) {
        if col >= BNC_TILE_OFFSET_SLOTS {
            return;
        }
        let base_row = self.tile_bucket * (BNC_TILE_MAX_ROWS as u32);
        for local_r in self.row_occupancy.iter_occupied_rows() {
            if let Some(enc_row) = &self.rows[local_r as usize] {
                if let Some(cur) = enc_row.cursor_at_col(col) {
                    if let Some(k) = cur.read_u32_slot_popcnt(slot_flag) {
                        out.push((base_row + (local_r as u32), k));
                    }
                }
            }
        }
    }
}
