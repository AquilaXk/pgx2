#![forbid(unsafe_code)]

//! Native `TSK.FormatStructArchive` (`DataStore.f11`) and `601` (`TSK.CustomFormatListArchive`)
//! decoder and reference-app compatible display formatter.

use crate::format_cond::{
    format_accounting_with_neg_style, CellDataFormat, DateDisplayPattern, DurationDisplayUnit,
    FormattedCellDisplay, NegativeNumberStyle, COLOR_FORMULA_ERROR_BADGE_RGBA,
    COLOR_NEGATIVE_RED_RGBA,
};
use crate::tst_wire_common::{decode_wire_msg_bounded, NativeTableWireError, Uuid128};
use pgx2_calc::{serial_days_to_ymdhms, CalcValue};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::RawMessage;
use std::collections::BTreeMap;

/// Native `TSK.CustomFormatListArchive` message identifier.
pub const MSG_TSK_CUSTOM_FORMAT_LIST: u32 = 601;

const MAX_CUSTOM_FORMATS: usize = 8_192;
const MAX_CUSTOM_FORMAT_PATTERN_BYTES: usize = 256;
const MAX_CUSTOM_FORMAT_OUTPUT_BYTES: usize = 4_096;

/// Native `TSK` format category decoded from `TSK.FormatStructArchive.f1`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NativeFormatKind {
    /// Automatic / general format.
    #[default]
    Automatic,
    /// Decimal number format.
    Number,
    /// Currency format.
    Currency,
    /// Percentage format.
    Percentage,
    /// Scientific notation format.
    Scientific,
    /// Date and/or time format.
    DateTime,
    /// Elapsed duration format.
    Duration,
    /// Explicit plain text format.
    Text,
    /// Positional numeral base format (`2..=36`).
    Base,
    /// Rational fraction format.
    Fraction,
    /// Boolean checkbox control.
    Checkbox,
    /// Pop-up menu control (`266`).
    PopUp,
    /// Star rating control (`0..=5`).
    StarRating,
    /// Custom numeric format (`601`, `270`).
    CustomNumber,
    /// Custom date/time format (`601`, `272`).
    CustomDateTime,
    /// Custom duration format (`601`, `273`).
    CustomDuration,
    /// Custom currency format (`601`, `274`).
    CustomCurrency,
    /// Custom text format (`601`, `271`).
    CustomText,
}

impl NativeFormatKind {
    /// Decodes a native `TSKFormatType` enum code (both `256+` IWA codes and compact `0..=15` codes).
    pub const fn from_wire_code(code: u32) -> Self {
        match code {
            0 | 276 => Self::Automatic,
            1 | 256 | 264 | 265 => Self::Number,
            2 | 257 => Self::Currency,
            3 | 258 => Self::Percentage,
            4 | 259 => Self::Scientific,
            7 | 260 => Self::Text,
            5 | 261 => Self::DateTime,
            9 | 262 => Self::Fraction,
            10 | 263 | 275 => Self::Checkbox,
            266 => Self::PopUp,
            11 | 267 => Self::StarRating,
            6 | 268 => Self::Duration,
            8 | 269 => Self::Base,
            12 | 270 => Self::CustomNumber,
            14 | 271 => Self::CustomText,
            13 | 272 => Self::CustomDateTime,
            273 => Self::CustomDuration,
            274 => Self::CustomCurrency,
            _ => Self::Automatic,
        }
    }
}

/// Conditional sub-branch inside a custom number format (`601`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CustomFormatCondition {
    /// Comparison threshold value.
    pub threshold: f64,
    /// Condition operator (`0`=`<`, `1`=`<=`, `2`=`>`, `3`=`>=`, `4`=`=`, `5`=`<>`).
    pub op_code: u32,
    /// Replacement format pattern string for matching values.
    pub pattern: String,
    /// Optional override text color (`0xRRGGBBAA`).
    pub fg_rgba: Option<u32>,
}

/// Decoded entry inside `TSK.CustomFormatListArchive` (`601`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CustomFormatDefinition {
    /// 128-bit UUID key for this custom format.
    pub uid: Uuid128,
    /// Optional compact numeric key.
    pub numeric_key: Option<u32>,
    /// User-visible format name.
    pub name: String,
    /// Format kind (`CustomNumber`, `CustomDateTime`, `CustomText`).
    pub kind: NativeFormatKind,
    /// Primary format pattern string (for example `"#,##0.00"` or `"yyyy-MM-dd"`).
    pub pattern: String,
    /// Optional scale factor (for example `100.0` for `%`, `0.001` for thousands).
    pub scale_factor: f64,
    /// Optional conditional format branches evaluated in order.
    pub conditions: Vec<CustomFormatCondition>,
}

/// Lookup table decoded from `TSK.CustomFormatListArchive` (`601`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CustomFormatList {
    /// Definitions keyed by 128-bit UUID.
    pub by_uid: BTreeMap<Uuid128, CustomFormatDefinition>,
    /// Definitions keyed by compact `u32` key.
    pub by_key: BTreeMap<u32, CustomFormatDefinition>,
}

impl CustomFormatList {
    /// Inserts a custom format definition into both UID and numeric-key maps.
    pub fn insert(&mut self, def: CustomFormatDefinition) {
        if !def.uid.is_zero() {
            self.by_uid.insert(def.uid, def.clone());
        }
        if let Some(k) = def.numeric_key {
            self.by_key.insert(k, def);
        }
    }

    /// Looks up a definition by UUID or fallback numeric key.
    pub fn lookup(
        &self,
        uid: Option<Uuid128>,
        key: Option<u32>,
    ) -> Option<&CustomFormatDefinition> {
        uid.and_then(|u| self.by_uid.get(&u))
            .or_else(|| key.and_then(|k| self.by_key.get(&k)))
    }
}

fn extract_custom_format_data_pattern(
    dm: &RawMessage,
    err_tag: &'static str,
) -> Result<(String, f64), NativeTableWireError> {
    let raw = dm
        .get_str(1)?
        .or(dm.get_str(19)?)
        .or(dm.get_str(14)?)
        .unwrap_or("");
    if raw.len() > MAX_CUSTOM_FORMAT_PATTERN_BYTES {
        return Err(NativeTableWireError::MalformedPayload(err_tag));
    }
    let scale = dm
        .get_f64(2)
        .or_else(|| dm.get_f64(20))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    Ok((raw.to_string(), scale))
}

fn map_native_custom_cond_op(native_code: u64) -> u32 {
    match native_code {
        0 => 4,
        1 => 2,
        2 => 3,
        3 => 0,
        4 => 1,
        5 => 5,
        _ => 0,
    }
}

fn decode_custom_format_archive_entry(
    em: &RawMessage,
    outer_uid: Option<&[u8]>,
    idx: usize,
) -> Result<CustomFormatDefinition, NativeTableWireError> {
    let is_native = em.get_varint(5).is_some()
        || !em.get_all_bytes(4).is_empty()
        || (em.get_varint(4).is_none()
            && em.get_bytes(3).is_some_and(|b| {
                RawMessage::decode(b).ok().is_some_and(|dm| {
                    dm.get_str(1).ok().flatten().is_some()
                        || dm.get_str(19).ok().flatten().is_some()
                        || dm.get_str(14).ok().flatten().is_some()
                })
            }));

    if is_native {
        let uid = if let Some(ub) = outer_uid {
            Uuid128::decode_tsp_uuid(ub)?
        } else {
            Uuid128::new(0, (idx as u64) + 1)
        };
        let name = em.get_str(1)?.unwrap_or("").to_string();
        let raw_type = em.get_varint(5).or_else(|| em.get_varint(2)).unwrap_or(270) as u32;
        let kind = NativeFormatKind::from_wire_code(raw_type);
        let (pattern, scale_factor) = if let Some(df_b) = em.get_bytes(3) {
            let dm = RawMessage::decode(df_b)?;
            extract_custom_format_data_pattern(&dm, "TSK.CustomFormat.pattern_too_long")?
        } else {
            (String::new(), 1.0)
        };

        let mut conditions = Vec::new();
        for cb in em.get_all_bytes(4) {
            if conditions.len() >= 16 {
                break;
            }
            let cm = RawMessage::decode(cb)?;
            let op_code = map_native_custom_cond_op(cm.get_varint(1).unwrap_or(0));
            let threshold = cm
                .get_f64(4)
                .or_else(|| cm.get_f64(2))
                .or_else(|| cm.get_f32(2).map(f64::from))
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let cpat = if let Some(cd_b) = cm.get_bytes(3) {
                let cdm = RawMessage::decode(cd_b)?;
                extract_custom_format_data_pattern(
                    &cdm,
                    "TSK.CustomFormatCondition.pattern_too_long",
                )?
                .0
            } else {
                String::new()
            };
            conditions.push(CustomFormatCondition {
                threshold,
                op_code,
                pattern: cpat,
                fg_rgba: None,
            });
        }

        return Ok(CustomFormatDefinition {
            uid,
            numeric_key: None,
            name,
            kind,
            pattern,
            scale_factor,
            conditions,
        });
    }

    let uid = if let Some(ub) = em.get_bytes(1) {
        Uuid128::decode_tsp_uuid(ub)?
    } else if let Some(ub) = outer_uid {
        Uuid128::decode_tsp_uuid(ub)?
    } else {
        Uuid128::new(0, (idx as u64) + 1)
    };
    let numeric_key = em.get_varint(2).map(|v| v as u32);
    let name = em.get_str(3)?.unwrap_or("").to_string();
    let kind = NativeFormatKind::from_wire_code(em.get_varint(4).unwrap_or(270) as u32);
    let pattern_raw = em.get_str(5)?.unwrap_or("");
    if pattern_raw.len() > MAX_CUSTOM_FORMAT_PATTERN_BYTES {
        return Err(NativeTableWireError::MalformedPayload(
            "TSK.CustomFormat.pattern_too_long",
        ));
    }
    let pattern = pattern_raw.to_string();
    let scale_factor = em
        .get_f64(6)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);

    let mut conditions = Vec::new();
    for cb in em.get_all_bytes(7) {
        if conditions.len() >= 16 {
            break;
        }
        let cm = RawMessage::decode(cb)?;
        let threshold = cm.get_f64(1).filter(|v| v.is_finite()).unwrap_or(0.0);
        let op_code = cm.get_varint(2).unwrap_or(0) as u32;
        let cpat_raw = cm.get_str(3)?.unwrap_or("");
        if cpat_raw.len() > MAX_CUSTOM_FORMAT_PATTERN_BYTES {
            return Err(NativeTableWireError::MalformedPayload(
                "TSK.CustomFormatCondition.pattern_too_long",
            ));
        }
        let cpat = cpat_raw.to_string();
        let fg_rgba = cm.get_varint(4).map(|v| v as u32);
        conditions.push(CustomFormatCondition {
            threshold,
            op_code,
            pattern: cpat,
            fg_rgba,
        });
    }

    Ok(CustomFormatDefinition {
        uid,
        numeric_key,
        name,
        kind,
        pattern,
        scale_factor,
        conditions,
    })
}

/// Decodes a native `TSK.CustomFormatListArchive` (`601`) wire message.
pub fn decode_custom_format_list_601(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<CustomFormatList, NativeTableWireError> {
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let raw_entries = msg.get_all_bytes(2);
    let max_entries = budget.max_table_cells().min(MAX_CUSTOM_FORMATS);
    if raw_entries.len() > max_entries {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: raw_entries.len() as u32,
                cols: 1,
                limit: max_entries,
            },
        ));
    }

    let uid_list = msg.get_all_bytes(1);
    let mut out = CustomFormatList::default();
    for (idx, eb) in raw_entries.into_iter().enumerate() {
        let em = RawMessage::decode(eb)?;
        let def = decode_custom_format_archive_entry(&em, uid_list.get(idx).copied(), idx)?;
        out.insert(def);
    }
    Ok(out)
}

/// Decoded native `TSK.FormatStructArchive` specification.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NativeFormatSpec {
    /// Decoded format category.
    pub kind: NativeFormatKind,
    /// Decimal digits (`0..=12`).
    pub decimals: u8,
    /// ISO currency code or symbol (for example `"USD"`, `"KRW"`, `"€"`).
    pub currency_code: String,
    /// Resolved currency symbol (for example `"$"`, `"₩"`, `"€"`).
    pub currency_symbol: String,
    /// Negative number presentation style.
    pub negative_style: NegativeNumberStyle,
    /// Whether thousands grouping commas are enabled.
    pub thousands_sep: bool,
    /// Whether accounting layout is enabled for currency.
    pub accounting_style: bool,
    /// Maximum denominator for fraction formatting.
    pub fraction_max_denom: u32,
    /// Numeral base (`2..=36`) for base formatting.
    pub base_radix: u8,
    /// Minimum digits for base formatting.
    pub base_min_digits: u8,
    /// Whether negative base numbers display a leading minus sign (`f10`).
    #[doc(hidden)]
    pub base_use_minus_sign: bool,
    /// Whether the date component is suppressed in date/time formatting (`f12`).
    #[doc(hidden)]
    pub suppress_date_format: bool,
    /// Whether the time component is suppressed in date/time formatting (`f13`).
    #[doc(hidden)]
    pub suppress_time_format: bool,
    /// Whether automatic duration units are enabled (`f17`).
    #[doc(hidden)]
    pub duration_use_automatic_units: bool,
    /// Raw date/time pattern string from `f14`.
    pub date_time_pattern: String,
    /// Resolved built-in date display pattern.
    pub date_preset: DateDisplayPattern,
    /// Resolved duration display unit.
    pub duration_unit: DurationDisplayUnit,
    /// Optional custom format definition resolved from `601`, `f40`/`f41`, or inline `f19`.
    pub custom_format: Option<CustomFormatDefinition>,
}

impl Default for NativeFormatSpec {
    fn default() -> Self {
        Self {
            kind: NativeFormatKind::Automatic,
            decimals: 2,
            currency_code: String::new(),
            currency_symbol: "$".to_string(),
            negative_style: NegativeNumberStyle::MinusSign,
            thousands_sep: false,
            accounting_style: false,
            fraction_max_denom: 16,
            base_radix: 10,
            base_min_digits: 1,
            base_use_minus_sign: false,
            suppress_date_format: false,
            suppress_time_format: false,
            duration_use_automatic_units: true,
            date_time_pattern: String::new(),
            date_preset: DateDisplayPattern::IsoYmd,
            duration_unit: DurationDisplayUnit::AutoCompact,
            custom_format: None,
        }
    }
}

impl NativeFormatSpec {
    /// Converts this native `TSK.FormatStructArchive` spec into a [`CellDataFormat`].
    pub fn to_cell_data_format(&self) -> CellDataFormat {
        match self.kind {
            NativeFormatKind::Automatic | NativeFormatKind::Text | NativeFormatKind::PopUp => {
                CellDataFormat::Automatic
            }
            NativeFormatKind::Number => CellDataFormat::Number {
                decimals: self.decimals,
                thousands_sep: self.thousands_sep,
                neg_style: self.negative_style,
            },
            NativeFormatKind::Currency => {
                if self.accounting_style {
                    CellDataFormat::Accounting {
                        symbol: self.currency_symbol.clone(),
                        decimals: self.decimals,
                    }
                } else {
                    CellDataFormat::Currency {
                        symbol: self.currency_symbol.clone(),
                        decimals: self.decimals,
                        thousands_sep: self.thousands_sep,
                        neg_style: self.negative_style,
                    }
                }
            }
            NativeFormatKind::Percentage => CellDataFormat::Percentage {
                decimals: self.decimals,
                thousands_sep: self.thousands_sep,
            },
            NativeFormatKind::Scientific => CellDataFormat::Scientific {
                decimals: self.decimals,
            },
            NativeFormatKind::Fraction => CellDataFormat::Fraction {
                max_denom: self.fraction_max_denom.max(2),
            },
            NativeFormatKind::Base => CellDataFormat::BaseSystem {
                radix: self.base_radix.clamp(2, 36),
                min_digits: self.base_min_digits.max(1),
            },
            NativeFormatKind::DateTime => {
                if !self.date_time_pattern.is_empty()
                    && !is_builtin_date_pattern(&self.date_time_pattern)
                {
                    CellDataFormat::CustomPattern(self.date_time_pattern.clone())
                } else {
                    CellDataFormat::DateTime(self.date_preset)
                }
            }
            NativeFormatKind::Duration => CellDataFormat::Duration(self.duration_unit),
            NativeFormatKind::Checkbox => CellDataFormat::Checkbox,
            NativeFormatKind::StarRating => CellDataFormat::StarRating { max_stars: 5 },
            NativeFormatKind::CustomNumber
            | NativeFormatKind::CustomCurrency
            | NativeFormatKind::CustomDateTime
            | NativeFormatKind::CustomText => {
                if let Some(ref cf) = self.custom_format {
                    CellDataFormat::CustomPattern(cf.pattern.clone())
                } else {
                    CellDataFormat::Automatic
                }
            }
            NativeFormatKind::CustomDuration => CellDataFormat::Duration(self.duration_unit),
        }
    }

    /// Formats a [`CalcValue`] according to this native `TSK` format specification.
    pub fn format_value(&self, val: &CalcValue) -> FormattedCellDisplay {
        let scalar = val.scalar();
        if let CalcValue::Error(e) = scalar {
            return FormattedCellDisplay {
                text: e.code_str().to_string(),
                override_fg_rgba: Some(COLOR_NEGATIVE_RED_RGBA),
                is_formula_error: true,
                error_badge_rgba: Some(COLOR_FORMULA_ERROR_BADGE_RGBA),
                error_badge_glyph: Some('!'),
                ..FormattedCellDisplay::default()
            };
        }
        match self.kind {
            NativeFormatKind::Currency if self.accounting_style => match scalar.coerce_f64() {
                Ok(n) => format_accounting_with_neg_style(
                    n,
                    &self.currency_symbol,
                    self.decimals,
                    self.negative_style,
                ),
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            NativeFormatKind::Text | NativeFormatKind::PopUp => FormattedCellDisplay {
                text: scalar.display_text(),
                ..FormattedCellDisplay::default()
            },
            NativeFormatKind::DateTime if !self.date_time_pattern.is_empty() => {
                match scalar.coerce_f64() {
                    Ok(serial) => FormattedCellDisplay {
                        text: format_custom_date_pattern(serial, &self.date_time_pattern),
                        ..FormattedCellDisplay::default()
                    },
                    Err(_) => FormattedCellDisplay {
                        text: scalar.display_text(),
                        ..FormattedCellDisplay::default()
                    },
                }
            }
            NativeFormatKind::CustomNumber | NativeFormatKind::CustomCurrency => {
                if let Some(ref cf) = self.custom_format {
                    if let Ok(n) = scalar.coerce_f64() {
                        return format_custom_number_def(n, cf);
                    }
                }
                self.to_cell_data_format().format_value(val)
            }
            NativeFormatKind::CustomDuration => self.to_cell_data_format().format_value(val),
            NativeFormatKind::CustomDateTime => {
                if let Some(ref cf) = self.custom_format {
                    if let Ok(serial) = scalar.coerce_f64() {
                        return FormattedCellDisplay {
                            text: format_custom_date_pattern(serial, &cf.pattern),
                            ..FormattedCellDisplay::default()
                        };
                    }
                }
                self.to_cell_data_format().format_value(val)
            }
            NativeFormatKind::CustomText => {
                if let Some(ref cf) = self.custom_format {
                    let raw = scalar.display_text();
                    let text = format_custom_text_bounded(&cf.pattern, &raw);
                    return FormattedCellDisplay {
                        text,
                        ..FormattedCellDisplay::default()
                    };
                }
                FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                }
            }
            _ => self.to_cell_data_format().format_value(val),
        }
    }
}

/// Maps ISO 4217 currency codes to canonical display symbols.
pub fn currency_code_to_symbol(code: &str) -> String {
    match code.trim().to_ascii_uppercase().as_str() {
        "USD" | "$" => "$".to_string(),
        "KRW" | "₩" => "₩".to_string(),
        "EUR" | "€" => "€".to_string(),
        "JPY" | "CNY" | "¥" => "¥".to_string(),
        "GBP" | "£" => "£".to_string(),
        "CHF" => "CHF ".to_string(),
        "CAD" => "CA$".to_string(),
        "AUD" => "A$".to_string(),
        "" => "$".to_string(),
        other => other.to_string(),
    }
}

fn decode_negative_style(code: u64) -> NegativeNumberStyle {
    match code {
        1 => NegativeNumberStyle::RedText,
        2 => NegativeNumberStyle::Parentheses,
        3 => NegativeNumberStyle::RedParentheses,
        _ => NegativeNumberStyle::MinusSign,
    }
}

fn decode_fraction_max_denom(accuracy: u64) -> u32 {
    let signed = accuracy as i32;
    match signed {
        -1 => 9,
        -2 => 99,
        -3 => 999,
        1 => 9,
        2 => 2,
        3 => 999,
        4 => 4,
        5 => 4,
        6 => 8,
        7 => 10,
        8 => 8,
        9 => 100,
        10 => 10,
        16 => 16,
        100 => 100,
        other if (2..=10_000).contains(&other) => other as u32,
        _ => 16,
    }
}

fn infer_date_preset(pattern: &str) -> DateDisplayPattern {
    let p = pattern.trim();
    if p.contains('년') || p.contains('월') {
        DateDisplayPattern::KoreanYmd
    } else if p.contains("HH:mm:ss") && !p.contains('y') {
        DateDisplayPattern::TimeHms
    } else if p.contains("HH:mm") && !p.contains('y') {
        DateDisplayPattern::TimeHm
    } else if p.contains("yyyy-MM-dd") && p.contains("HH:mm") {
        DateDisplayPattern::IsoDateTime
    } else if p.starts_with("MM/dd") || p.starts_with("M/d") {
        DateDisplayPattern::UsMdy
    } else if p.contains("yyyy/MM/dd") {
        DateDisplayPattern::YmdSlash
    } else {
        DateDisplayPattern::IsoYmd
    }
}

fn is_builtin_date_pattern(pattern: &str) -> bool {
    matches!(
        pattern.trim(),
        "yyyy-MM-dd"
            | "yyyy/MM/dd"
            | "yyyy년 M월 d일"
            | "MM/dd/yyyy"
            | "yyyy-MM-dd HH:mm:ss"
            | "HH:mm:ss"
            | "HH:mm"
    )
}

fn decode_duration_unit(style: u64, largest: u64, smallest: u64) -> DurationDisplayUnit {
    if style == 1 {
        DurationDisplayUnit::HoursMinutesSeconds
    } else if largest <= 4 && smallest <= 2 {
        DurationDisplayUnit::MinutesSeconds
    } else if largest >= 16 {
        DurationDisplayUnit::WeeksDaysHours
    } else {
        DurationDisplayUnit::AutoCompact
    }
}

/// Decodes a native `TSK.FormatStructArchive` message with optional `601` custom format lookup.
pub fn decode_tsk_format_struct(
    bytes: &[u8],
    custom_formats: Option<&CustomFormatList>,
    budget: &SecurityBudget,
) -> Result<NativeFormatSpec, NativeTableWireError> {
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let kind = NativeFormatKind::from_wire_code(msg.get_varint(1).unwrap_or(0) as u32);
    let raw_dec = msg.get_varint(2).unwrap_or(2);
    let decimals = if raw_dec == 253 {
        253u8
    } else {
        raw_dec.min(12) as u8
    };
    let currency_code = msg.get_str(3)?.unwrap_or("").to_string();
    let currency_symbol = currency_code_to_symbol(&currency_code);
    let negative_style = decode_negative_style(msg.get_varint(4).unwrap_or(0));
    let thousands_sep = msg.get_bool(5).unwrap_or(false);
    let accounting_style = msg.get_bool(6).unwrap_or(false);
    let dur_style = msg.get_varint(7).unwrap_or(0);
    let base_radix = msg.get_varint(8).unwrap_or(10).clamp(2, 36) as u8;
    let base_min_digits = msg.get_varint(9).unwrap_or(1).clamp(1, 64) as u8;
    let base_use_minus_sign = msg.get_bool(10).unwrap_or(false);
    let fraction_max_denom = decode_fraction_max_denom(msg.get_varint(11).unwrap_or(16));
    let suppress_date_format = msg.get_bool(12).unwrap_or(false);
    let suppress_time_format = msg.get_bool(13).unwrap_or(false);

    let is_custom_kind = matches!(
        kind,
        NativeFormatKind::CustomNumber
            | NativeFormatKind::CustomDateTime
            | NativeFormatKind::CustomDuration
            | NativeFormatKind::CustomCurrency
            | NativeFormatKind::CustomText
    );
    let mut legacy_f14_uid = None;
    let date_time_pattern = if is_custom_kind && msg.get_bytes(40).is_none() {
        if let Some(b14) = msg.get_bytes(14) {
            if let Ok(uid) = Uuid128::decode_tsp_uuid(b14) {
                legacy_f14_uid = Some(uid);
                String::new()
            } else {
                let raw = msg.get_str(14)?.unwrap_or("");
                if raw.len() > MAX_CUSTOM_FORMAT_PATTERN_BYTES {
                    return Err(NativeTableWireError::MalformedPayload(
                        "TSK.FormatStruct.date_pattern_too_long",
                    ));
                }
                raw.to_string()
            }
        } else {
            String::new()
        }
    } else {
        let raw = msg.get_str(14)?.or(msg.get_str(10)?).unwrap_or("");
        if raw.len() > MAX_CUSTOM_FORMAT_PATTERN_BYTES {
            return Err(NativeTableWireError::MalformedPayload(
                "TSK.FormatStruct.date_pattern_too_long",
            ));
        }
        raw.to_string()
    };
    let date_preset = if !date_time_pattern.is_empty() {
        infer_date_preset(&date_time_pattern)
    } else if suppress_date_format && !suppress_time_format {
        DateDisplayPattern::TimeHms
    } else {
        DateDisplayPattern::IsoYmd
    };

    let dur_largest = msg.get_varint(15).unwrap_or(8);
    let dur_smallest = msg.get_varint(16).unwrap_or(1);
    let duration_use_automatic_units = msg.get_bool(17).unwrap_or(true);
    let duration_unit = decode_duration_unit(dur_style, dur_largest, dur_smallest);

    let custom_uid = if let Some(ub) = msg.get_bytes(40) {
        Some(Uuid128::decode_tsp_uuid(ub)?)
    } else if let Some(ub) = msg.get_bytes(18) {
        Some(Uuid128::decode_tsp_uuid(ub)?)
    } else if let Some(ub) = msg.get_bytes(42) {
        Uuid128::decode_tsp_uuid(ub).ok()
    } else {
        legacy_f14_uid
    };
    let custom_key = msg
        .get_varint(18)
        .or_else(|| msg.get_varint(42))
        .or_else(|| msg.get_varint(16).filter(|_| is_custom_kind))
        .map(|v| v as u32);
    let inline_custom_archive = match msg.get_bytes(41) {
        Some(cf_b) => {
            let em = RawMessage::decode(cf_b)?;
            Some(decode_custom_format_archive_entry(&em, None, 0)?)
        }
        None => None,
    };
    let inline_custom_pattern = match msg.get_str(19)?.or(msg.get_str(15)?) {
        Some(s) if s.len() > MAX_CUSTOM_FORMAT_PATTERN_BYTES => {
            return Err(NativeTableWireError::MalformedPayload(
                "TSK.FormatStruct.custom_pattern_too_long",
            ));
        }
        Some(s) => Some(s.to_string()),
        None => None,
    };
    let inline_scale = msg
        .get_f64(20)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);

    let custom_format = custom_formats
        .and_then(|cf| cf.lookup(custom_uid, custom_key).cloned())
        .or(inline_custom_archive)
        .or_else(|| {
            inline_custom_pattern.map(|pat| CustomFormatDefinition {
                uid: custom_uid.unwrap_or_default(),
                numeric_key: custom_key,
                name: String::new(),
                kind,
                pattern: pat,
                scale_factor: inline_scale,
                conditions: Vec::new(),
            })
        });

    Ok(NativeFormatSpec {
        kind,
        decimals,
        currency_code,
        currency_symbol,
        negative_style,
        thousands_sep,
        accounting_style,
        fraction_max_denom,
        base_radix,
        base_min_digits,
        base_use_minus_sign,
        suppress_date_format,
        suppress_time_format,
        duration_use_automatic_units,
        date_time_pattern,
        date_preset,
        duration_unit,
        custom_format,
    })
}

/// Decodes a `DataStore.f11` format `TST.TableDataListArchive` into `key -> NativeFormatSpec`.
pub fn decode_format_datalist_f11(
    bytes: &[u8],
    custom_formats: Option<&CustomFormatList>,
    budget: &SecurityBudget,
) -> Result<BTreeMap<u32, NativeFormatSpec>, NativeTableWireError> {
    let dl = decode_wire_msg_bounded(bytes, budget)?;
    let entries = dl.get_all_bytes(3);
    let max_entries = budget.max_table_cells();
    if entries.len() > max_entries {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: entries.len() as u32,
                cols: 1,
                limit: max_entries,
            },
        ));
    }
    let mut out = BTreeMap::new();
    for eb in entries {
        let em = RawMessage::decode(eb)?;
        let key = em
            .get_varint(1)
            .ok_or(NativeTableWireError::MalformedPayload("DataList.f11.key"))?
            as u32;
        if let Some(fmt_bytes) = em.get_bytes(6).or_else(|| em.get_bytes(4)) {
            let spec = decode_tsk_format_struct(fmt_bytes, custom_formats, budget)?;
            out.insert(key, spec);
        }
    }
    Ok(out)
}

fn truncate_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn push_str_bounded(out: &mut String, s: &str, max_bytes: usize) {
    let remaining = max_bytes.saturating_sub(out.len());
    if remaining == 0 {
        return;
    }
    out.push_str(truncate_utf8_prefix(s, remaining));
}

fn format_custom_text_bounded(pattern: &str, raw: &str) -> String {
    let capped_pat = truncate_utf8_prefix(pattern, MAX_CUSTOM_FORMAT_PATTERN_BYTES);
    if capped_pat.is_empty() {
        return truncate_utf8_prefix(raw, MAX_CUSTOM_FORMAT_OUTPUT_BYTES).to_string();
    }
    let mut out = String::with_capacity(
        capped_pat
            .len()
            .saturating_add(raw.len())
            .min(MAX_CUSTOM_FORMAT_OUTPUT_BYTES),
    );
    if capped_pat.contains('@') {
        for ch in capped_pat.chars() {
            if out.len() >= MAX_CUSTOM_FORMAT_OUTPUT_BYTES {
                break;
            }
            if ch == '@' {
                push_str_bounded(&mut out, raw, MAX_CUSTOM_FORMAT_OUTPUT_BYTES);
            } else if out.len() + ch.len_utf8() <= MAX_CUSTOM_FORMAT_OUTPUT_BYTES {
                out.push(ch);
            } else {
                break;
            }
        }
    } else {
        push_str_bounded(&mut out, capped_pat, MAX_CUSTOM_FORMAT_OUTPUT_BYTES);
        push_str_bounded(&mut out, raw, MAX_CUSTOM_FORMAT_OUTPUT_BYTES);
    }
    out
}

fn format_custom_number_def(val: f64, def: &CustomFormatDefinition) -> FormattedCellDisplay {
    for cond in &def.conditions {
        let matched = match cond.op_code {
            0 => val < cond.threshold,
            1 => val <= cond.threshold,
            2 => val > cond.threshold,
            3 => val >= cond.threshold,
            4 => (val - cond.threshold).abs() < 1e-12,
            5 => (val - cond.threshold).abs() >= 1e-12,
            _ => false,
        };
        if matched {
            let mut disp = format_number_pattern(val * def.scale_factor, &cond.pattern);
            if cond.fg_rgba.is_some() {
                disp.override_fg_rgba = cond.fg_rgba;
            }
            return disp;
        }
    }
    format_number_pattern(val * def.scale_factor, &def.pattern)
}

fn format_number_pattern(val: f64, pattern: &str) -> FormattedCellDisplay {
    let sections: Vec<&str> = pattern.split(';').collect();
    let (chosen, neg_explicit) = if val < 0.0 && sections.len() >= 2 {
        (sections[1], true)
    } else if val == 0.0 && sections.len() >= 3 {
        (sections[2], false)
    } else {
        (sections.first().copied().unwrap_or("0"), false)
    };

    let mut pat = chosen.trim();
    let mut fg_override = None;
    if let Some(rest) = pat.strip_prefix("[Red]") {
        fg_override = Some(COLOR_NEGATIVE_RED_RGBA);
        pat = rest.trim();
    } else if let Some(rest) = pat.strip_prefix("[RED]") {
        fg_override = Some(COLOR_NEGATIVE_RED_RGBA);
        pat = rest.trim();
    }

    if !pat.contains('0') && !pat.contains('#') {
        return FormattedCellDisplay {
            text: pat.trim_matches('"').to_string(),
            override_fg_rgba: fg_override,
            ..FormattedCellDisplay::default()
        };
    }

    let is_pct = pat.contains('%');
    let work_val = if is_pct { val * 100.0 } else { val };
    let abs_val = work_val.abs();

    let first_num = pat.find(['0', '#']).unwrap_or(0);
    let last_num = pat.rfind(['0', '#']).unwrap_or(first_num);
    let prefix = pat[..first_num].replace('"', "");
    let num_pat = &pat[first_num..=last_num];
    let suffix = pat[(last_num + 1)..].replace('"', "");

    let thousands = num_pat.contains(',');
    let (int_pat, frac_pat) = match num_pat.split_once('.') {
        Some((i, f)) => (i, f),
        None => (num_pat, ""),
    };
    let decimals = frac_pat
        .chars()
        .filter(|&c| c == '0' || c == '#')
        .count()
        .min(12);
    let min_int_digits = int_pat.chars().filter(|&c| c == '0').count().clamp(1, 64);

    let factor = 10.0f64.powi(decimals as i32);
    let rounded = ((abs_val * factor) + 0.5 + 1e-12).floor() / factor;
    let raw = format!("{:.*}", decimals, rounded);
    let (raw_int, raw_frac) = match raw.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (raw.as_str(), None),
    };

    let padded_int = if raw_int.len() < min_int_digits {
        format!("{}{}", "0".repeat(min_int_digits - raw_int.len()), raw_int)
    } else {
        raw_int.to_string()
    };

    let grouped_int = if thousands && padded_int.len() > 3 {
        let bytes = padded_int.as_bytes();
        let mut s = String::with_capacity(padded_int.len() + padded_int.len() / 3);
        for (idx, &b) in bytes.iter().enumerate() {
            if idx > 0 && (bytes.len() - idx) % 3 == 0 {
                s.push(',');
            }
            s.push(b as char);
        }
        s
    } else {
        padded_int
    };

    let mut num_out = grouped_int;
    if let Some(rf) = raw_frac {
        let req_frac = frac_pat.chars().filter(|&c| c == '0').count();
        let mut trimmed = rf.to_string();
        while trimmed.len() > req_frac && trimmed.ends_with('0') {
            trimmed.pop();
        }
        if !trimmed.is_empty() {
            num_out.push('.');
            num_out.push_str(&trimmed);
        }
    }

    let neg_sign = if work_val < 0.0
        && !neg_explicit
        && rounded != 0.0
        && !(prefix.contains('(') && suffix.contains(')'))
        && !prefix.contains('-')
    {
        "-"
    } else {
        ""
    };
    FormattedCellDisplay {
        text: format!("{}{}{}{}", neg_sign, prefix, num_out, suffix),
        override_fg_rgba: fg_override,
        ..FormattedCellDisplay::default()
    }
}

fn format_custom_date_pattern(serial: f64, pattern: &str) -> String {
    let pattern = truncate_utf8_prefix(pattern, MAX_CUSTOM_FORMAT_PATTERN_BYTES);
    let (y, m, d, hh, mm, ss) = serial_days_to_ymdhms(serial);
    let h12 = match hh % 12 {
        0 => 12,
        v => v,
    };
    let ampm = if hh < 12 { "AM" } else { "PM" };
    let month_short = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(m.clamp(1, 12) - 1) as usize];
    let month_long = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ][(m.clamp(1, 12) - 1) as usize];

    let mut out = String::with_capacity(pattern.len() + 16);
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' {
            let quote = c;
            i += 1;
            while i < chars.len() && chars[i] != quote {
                out.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            continue;
        }
        let mut run = 1usize;
        while i + run < chars.len() && chars[i + run] == c {
            run += 1;
        }
        match (c, run) {
            ('y', 4..) => out.push_str(&format!("{:04}", y)),
            ('y', 2) => out.push_str(&format!("{:02}", y % 100)),
            ('M', 4..) => out.push_str(month_long),
            ('M', 3) => out.push_str(month_short),
            ('M', 2) => out.push_str(&format!("{:02}", m)),
            ('M', 1) => out.push_str(&format!("{}", m)),
            ('d', 2) => out.push_str(&format!("{:02}", d)),
            ('d', 1) => out.push_str(&format!("{}", d)),
            ('H', 2) => out.push_str(&format!("{:02}", hh)),
            ('H', 1) => out.push_str(&format!("{}", hh)),
            ('h', 2) => out.push_str(&format!("{:02}", h12)),
            ('h', 1) => out.push_str(&format!("{}", h12)),
            ('m', 2) => out.push_str(&format!("{:02}", mm)),
            ('m', 1) => out.push_str(&format!("{}", mm)),
            ('s', 2) => out.push_str(&format!("{:02}", ss)),
            ('s', 1) => out.push_str(&format!("{}", ss)),
            ('a', 1..) => out.push_str(ampm),
            _ => {
                for _ in 0..run {
                    out.push(c);
                }
            }
        }
        i += run;
    }
    out
}
