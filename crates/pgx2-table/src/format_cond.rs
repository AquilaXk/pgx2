#![forbid(unsafe_code)]

use pgx2_calc::{
    format_clean_f64, format_duration_human, serial_days_to_ymdhms, CalcValue, CmpOp,
    SECONDS_PER_DAY,
};
use std::cmp::Ordering;

/// Constant `COLOR_NEGATIVE_RED_RGBA` (COLOR NEGATIVE RED RGBA).
pub const COLOR_NEGATIVE_RED_RGBA: u32 = 0xC628_28FF;

/// Enumerates `NegativeNumberStyle` variants for `format_cond`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NegativeNumberStyle {
    #[default]
    MinusSign,
    Parentheses,
    RedText,
    RedParentheses,
}

/// Enumerates `DateDisplayPattern` variants for `format_cond`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateDisplayPattern {
    #[default]
    IsoYmd,
    YmdSlash,
    KoreanYmd,
    UsMdy,
    IsoDateTime,
    TimeHms,
    TimeHm,
}

/// Enumerates `DurationDisplayUnit` variants for `format_cond`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DurationDisplayUnit {
    #[default]
    AutoCompact,
    WeeksDaysHours,
    HoursMinutesSeconds,
    MinutesSeconds,
}

/// Enumerates `CellDataFormat` variants for `format_cond`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CellDataFormat {
    #[default]
    Automatic,
    Number {
        decimals: u8,
        thousands_sep: bool,
        neg_style: NegativeNumberStyle,
    },
    Currency {
        symbol: String,
        decimals: u8,
        thousands_sep: bool,
        neg_style: NegativeNumberStyle,
    },
    Accounting {
        symbol: String,
        decimals: u8,
    },
    Percentage {
        decimals: u8,
        thousands_sep: bool,
    },
    Scientific {
        decimals: u8,
    },
    Fraction {
        max_denom: u32,
    },
    BaseSystem {
        radix: u8,
        min_digits: u8,
    },
    DateTime(DateDisplayPattern),
    Duration(DurationDisplayUnit),
    Checkbox,
    StarRating {
        max_stars: u8,
    },
    CustomPattern(String),
}

/// Represents `FormattedCellDisplay` (formatted cell display) in `format_cond`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormattedCellDisplay {
    pub text: String,
    pub override_fg_rgba: Option<u32>,
    pub override_bg_rgba: Option<u32>,
    pub override_bold: Option<bool>,
    pub override_italic: Option<bool>,
}

impl CellDataFormat {
    /// Executes `encode_spec_string` on `CellDataFormat`.
    pub fn encode_spec_string(&self) -> String {
        match self {
            CellDataFormat::Automatic => "AUTO".to_string(),
            CellDataFormat::Number {
                decimals,
                thousands_sep,
                neg_style,
            } => format!(
                "NUM:{}:{}:{}",
                decimals,
                if *thousands_sep { 1 } else { 0 },
                encode_neg_style(*neg_style)
            ),
            CellDataFormat::Currency {
                symbol,
                decimals,
                thousands_sep,
                neg_style,
            } => format!(
                "CUR:{}:{}:{}:{}",
                symbol,
                decimals,
                if *thousands_sep { 1 } else { 0 },
                encode_neg_style(*neg_style)
            ),
            CellDataFormat::Accounting { symbol, decimals } => {
                format!("ACCT:{}:{}", symbol, decimals)
            }
            CellDataFormat::Percentage {
                decimals,
                thousands_sep,
            } => format!("PCT:{}:{}", decimals, if *thousands_sep { 1 } else { 0 }),
            CellDataFormat::Scientific { decimals } => format!("SCI:{}", decimals),
            CellDataFormat::Fraction { max_denom } => format!("FRAC:{}", max_denom),
            CellDataFormat::BaseSystem { radix, min_digits } => {
                format!("BASE:{}:{}", radix, min_digits)
            }
            CellDataFormat::DateTime(pat) => format!("DT:{}", encode_date_pat(*pat)),
            CellDataFormat::Duration(unit) => format!("DUR:{}", encode_dur_unit(*unit)),
            CellDataFormat::Checkbox => "CHK".to_string(),
            CellDataFormat::StarRating { max_stars } => format!("STAR:{}", max_stars),
            CellDataFormat::CustomPattern(p) => format!("CUST:{}", p),
        }
    }

    /// Executes `decode_spec_string` on `CellDataFormat`.
    pub fn decode_spec_string(spec: &str) -> Self {
        let s = spec.trim();
        if s == "AUTO" || s.is_empty() {
            return CellDataFormat::Automatic;
        }
        if s == "CHK" {
            return CellDataFormat::Checkbox;
        }
        if let Some(rest) = s.strip_prefix("CUST:") {
            return CellDataFormat::CustomPattern(rest.to_string());
        }
        let parts: Vec<&str> = s.split(':').collect();
        match parts.first().copied().unwrap_or("") {
            "NUM" if parts.len() >= 4 => CellDataFormat::Number {
                decimals: parts[1].parse().unwrap_or(2),
                thousands_sep: parts[2] == "1",
                neg_style: decode_neg_style(parts[3]),
            },
            "CUR" if parts.len() >= 5 => CellDataFormat::Currency {
                symbol: parts[1].to_string(),
                decimals: parts[2].parse().unwrap_or(2),
                thousands_sep: parts[3] == "1",
                neg_style: decode_neg_style(parts[4]),
            },
            "ACCT" if parts.len() >= 3 => CellDataFormat::Accounting {
                symbol: parts[1].to_string(),
                decimals: parts[2].parse().unwrap_or(2),
            },
            "PCT" if parts.len() >= 3 => CellDataFormat::Percentage {
                decimals: parts[1].parse().unwrap_or(1),
                thousands_sep: parts[2] == "1",
            },
            "SCI" if parts.len() >= 2 => CellDataFormat::Scientific {
                decimals: parts[1].parse().unwrap_or(2),
            },
            "FRAC" if parts.len() >= 2 => CellDataFormat::Fraction {
                max_denom: parts[1].parse().unwrap_or(16),
            },
            "BASE" if parts.len() >= 3 => CellDataFormat::BaseSystem {
                radix: parts[1].parse().unwrap_or(16),
                min_digits: parts[2].parse().unwrap_or(1),
            },
            "DT" if parts.len() >= 2 => CellDataFormat::DateTime(decode_date_pat(parts[1])),
            "DUR" if parts.len() >= 2 => CellDataFormat::Duration(decode_dur_unit(parts[1])),
            "STAR" if parts.len() >= 2 => CellDataFormat::StarRating {
                max_stars: parts[1].parse().unwrap_or(5),
            },
            _ => CellDataFormat::Automatic,
        }
    }

    /// Executes `format_value` on `CellDataFormat`.
    pub fn format_value(&self, val: &CalcValue) -> FormattedCellDisplay {
        let scalar = val.scalar();
        if let CalcValue::Error(e) = scalar {
            return FormattedCellDisplay {
                text: e.code_str().to_string(),
                override_fg_rgba: Some(COLOR_NEGATIVE_RED_RGBA),
                ..FormattedCellDisplay::default()
            };
        }

        match self {
            CellDataFormat::Automatic => FormattedCellDisplay {
                text: scalar.display_text(),
                ..FormattedCellDisplay::default()
            },
            CellDataFormat::Checkbox => {
                let checked = scalar.coerce_bool().unwrap_or(false);
                FormattedCellDisplay {
                    text: if checked { "☑" } else { "☐" }.to_string(),
                    ..FormattedCellDisplay::default()
                }
            }
            CellDataFormat::StarRating { max_stars } => {
                let total = (*max_stars).clamp(1, 10) as usize;
                let filled = scalar
                    .coerce_f64()
                    .unwrap_or(0.0)
                    .round()
                    .clamp(0.0, total as f64) as usize;
                let mut stars = String::with_capacity(total * 3);
                for i in 0..total {
                    stars.push(if i < filled { '★' } else { '☆' });
                }
                FormattedCellDisplay {
                    text: stars,
                    ..FormattedCellDisplay::default()
                }
            }
            CellDataFormat::Number {
                decimals,
                thousands_sep,
                neg_style,
            } => match scalar.coerce_f64() {
                Ok(n) => format_numeric_core(n, "", *decimals, *thousands_sep, *neg_style, false),
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::Currency {
                symbol,
                decimals,
                thousands_sep,
                neg_style,
            } => match scalar.coerce_f64() {
                Ok(n) => {
                    format_numeric_core(n, symbol, *decimals, *thousands_sep, *neg_style, false)
                }
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::Accounting { symbol, decimals } => match scalar.coerce_f64() {
                Ok(n) => {
                    if n.abs() < 0.5 * 10.0f64.powi(-(*decimals as i32)) {
                        FormattedCellDisplay {
                            text: format!("{} -", symbol),
                            ..FormattedCellDisplay::default()
                        }
                    } else {
                        format_numeric_core(
                            n,
                            symbol,
                            *decimals,
                            true,
                            NegativeNumberStyle::Parentheses,
                            true,
                        )
                    }
                }
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::Percentage {
                decimals,
                thousands_sep,
            } => match scalar.coerce_f64() {
                Ok(n) => {
                    let mut disp = format_numeric_core(
                        n * 100.0,
                        "",
                        *decimals,
                        *thousands_sep,
                        NegativeNumberStyle::MinusSign,
                        false,
                    );
                    disp.text.push('%');
                    disp
                }
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::Scientific { decimals } => match scalar.coerce_f64() {
                Ok(n) => FormattedCellDisplay {
                    text: format_scientific_upper(n, *decimals as usize),
                    ..FormattedCellDisplay::default()
                },
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::Fraction { max_denom } => match scalar.coerce_f64() {
                Ok(n) => FormattedCellDisplay {
                    text: format_rational_fraction(n, (*max_denom).max(2)),
                    ..FormattedCellDisplay::default()
                },
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::BaseSystem { radix, min_digits } => match scalar.coerce_f64() {
                Ok(n) => FormattedCellDisplay {
                    text: format_radix_integer(n.trunc() as i64, *radix, *min_digits as usize),
                    ..FormattedCellDisplay::default()
                },
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::DateTime(pat) => match scalar.coerce_f64() {
                Ok(serial) => FormattedCellDisplay {
                    text: format_date_serial_pattern(serial, *pat),
                    ..FormattedCellDisplay::default()
                },
                Err(_) => FormattedCellDisplay {
                    text: scalar.display_text(),
                    ..FormattedCellDisplay::default()
                },
            },
            CellDataFormat::Duration(unit) => {
                let sec_opt = match scalar {
                    CalcValue::DurationSec(s) => Some(s),
                    _ => scalar.coerce_f64().ok().map(|d| d * SECONDS_PER_DAY),
                };
                match sec_opt {
                    Some(sec) => FormattedCellDisplay {
                        text: format_duration_unit(sec, *unit),
                        ..FormattedCellDisplay::default()
                    },
                    None => FormattedCellDisplay {
                        text: scalar.display_text(),
                        ..FormattedCellDisplay::default()
                    },
                }
            }
            CellDataFormat::CustomPattern(pat) => {
                let rendered = pgx2_calc::eval_text_date_function(
                    "TEXT",
                    &[scalar.clone(), CalcValue::Text(pat.clone())],
                    46_378.0,
                )
                .and_then(|v| v.coerce_string().ok())
                .unwrap_or_else(|| scalar.display_text());
                FormattedCellDisplay {
                    text: rendered,
                    ..FormattedCellDisplay::default()
                }
            }
        }
    }
}

fn encode_neg_style(s: NegativeNumberStyle) -> &'static str {
    match s {
        NegativeNumberStyle::MinusSign => "M",
        NegativeNumberStyle::Parentheses => "P",
        NegativeNumberStyle::RedText => "R",
        NegativeNumberStyle::RedParentheses => "RP",
    }
}

fn decode_neg_style(s: &str) -> NegativeNumberStyle {
    match s {
        "P" => NegativeNumberStyle::Parentheses,
        "R" => NegativeNumberStyle::RedText,
        "RP" => NegativeNumberStyle::RedParentheses,
        _ => NegativeNumberStyle::MinusSign,
    }
}

fn encode_date_pat(p: DateDisplayPattern) -> &'static str {
    match p {
        DateDisplayPattern::IsoYmd => "ISO",
        DateDisplayPattern::YmdSlash => "SLASH",
        DateDisplayPattern::KoreanYmd => "KR",
        DateDisplayPattern::UsMdy => "US",
        DateDisplayPattern::IsoDateTime => "ISODT",
        DateDisplayPattern::TimeHms => "HMS",
        DateDisplayPattern::TimeHm => "HM",
    }
}

fn decode_date_pat(s: &str) -> DateDisplayPattern {
    match s {
        "SLASH" => DateDisplayPattern::YmdSlash,
        "KR" => DateDisplayPattern::KoreanYmd,
        "US" => DateDisplayPattern::UsMdy,
        "ISODT" => DateDisplayPattern::IsoDateTime,
        "HMS" => DateDisplayPattern::TimeHms,
        "HM" => DateDisplayPattern::TimeHm,
        _ => DateDisplayPattern::IsoYmd,
    }
}

fn encode_dur_unit(u: DurationDisplayUnit) -> &'static str {
    match u {
        DurationDisplayUnit::AutoCompact => "AUTO",
        DurationDisplayUnit::WeeksDaysHours => "WDH",
        DurationDisplayUnit::HoursMinutesSeconds => "HMS",
        DurationDisplayUnit::MinutesSeconds => "MS",
    }
}

fn decode_dur_unit(s: &str) -> DurationDisplayUnit {
    match s {
        "WDH" => DurationDisplayUnit::WeeksDaysHours,
        "HMS" => DurationDisplayUnit::HoursMinutesSeconds,
        "MS" => DurationDisplayUnit::MinutesSeconds,
        _ => DurationDisplayUnit::AutoCompact,
    }
}

fn format_numeric_core(
    val: f64,
    symbol: &str,
    decimals: u8,
    thousands_sep: bool,
    neg_style: NegativeNumberStyle,
    accounting_space: bool,
) -> FormattedCellDisplay {
    let dec = decimals.min(12) as usize;
    let factor = 10.0f64.powi(dec as i32);
    let abs_rounded = ((val.abs() * factor) + 0.5 + 1e-12).floor() / factor;
    let is_neg = val < 0.0 && abs_rounded != 0.0;
    let raw = format!("{:.*}", dec, abs_rounded);
    let (int_part, frac_opt) = match raw.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (raw.as_str(), None),
    };

    let grouped = if thousands_sep && int_part.len() > 3 {
        let bytes = int_part.as_bytes();
        let mut s = String::with_capacity(int_part.len() + int_part.len() / 3);
        for (idx, &b) in bytes.iter().enumerate() {
            if idx > 0 && (bytes.len() - idx) % 3 == 0 {
                s.push(',');
            }
            s.push(b as char);
        }
        s
    } else {
        int_part.to_string()
    };

    let mut mag = grouped;
    if let Some(f) = frac_opt {
        if !f.is_empty() {
            mag.push('.');
            mag.push_str(f);
        }
    }

    let sp = if accounting_space && !symbol.is_empty() {
        " "
    } else {
        ""
    };
    let mut fg = None;
    let text = if !is_neg {
        format!("{}{}{}", symbol, sp, mag)
    } else {
        match neg_style {
            NegativeNumberStyle::MinusSign => format!("-{}{}{}", symbol, sp, mag),
            NegativeNumberStyle::Parentheses => {
                if accounting_space && !symbol.is_empty() {
                    format!("{} ({})", symbol, mag)
                } else {
                    format!("({}{})", symbol, mag)
                }
            }
            NegativeNumberStyle::RedText => {
                fg = Some(COLOR_NEGATIVE_RED_RGBA);
                format!("-{}{}{}", symbol, sp, mag)
            }
            NegativeNumberStyle::RedParentheses => {
                fg = Some(COLOR_NEGATIVE_RED_RGBA);
                format!("({}{})", symbol, mag)
            }
        }
    };

    FormattedCellDisplay {
        text,
        override_fg_rgba: fg,
        ..FormattedCellDisplay::default()
    }
}

fn format_scientific_upper(val: f64, decimals: usize) -> String {
    if val == 0.0 {
        if decimals == 0 {
            return "0E+00".to_string();
        }
        return format!("0.{}E+00", "0".repeat(decimals));
    }
    let exp = val.abs().log10().floor() as i32;
    let mant = val / 10.0f64.powi(exp);
    let sign_e = if exp >= 0 { '+' } else { '-' };
    format!("{:.* }E{}{:02}", decimals, mant, sign_e, exp.abs()).replace(' ', "")
}

fn format_rational_fraction(val: f64, max_denom: u32) -> String {
    let neg = val < 0.0;
    let av = val.abs();
    let whole = av.floor() as u64;
    let frac = av - (whole as f64);
    if frac < 1e-8 {
        return if neg && whole > 0 {
            format!("-{}", whole)
        } else {
            format!("{}", whole)
        };
    }

    let mut p0: u64 = 0;
    let mut q0: u64 = 1;
    let mut p1: u64 = 1;
    let mut q1: u64 = 0;
    let mut x = frac;
    let limit = max_denom as u64;

    for _ in 0..24 {
        let a = x.floor() as u64;
        let p2 = a.saturating_mul(p1).saturating_add(p0);
        let q2 = a.saturating_mul(q1).saturating_add(q0);
        if q2 > limit {
            let k = (limit.saturating_sub(q0)) / q1.max(1);
            let cand_p = k * p1 + p0;
            let cand_q = k * q1 + q0;
            let err1 = (frac - (p1 as f64) / (q1.max(1) as f64)).abs();
            let err2 = (frac - (cand_p as f64) / (cand_q.max(1) as f64)).abs();
            if cand_q > 0 && err2 < err1 {
                p1 = cand_p;
                q1 = cand_q;
            }
            break;
        }
        p0 = p1;
        q0 = q1;
        p1 = p2;
        q1 = q2;
        let rem = x - (a as f64);
        if rem.abs() < 1e-9 {
            break;
        }
        x = 1.0 / rem;
    }

    if p1 == 0 {
        return format!("{}{}", if neg && whole > 0 { "-" } else { "" }, whole);
    }
    if p1 == q1 {
        let w2 = whole + 1;
        return format!("{}{}", if neg { "-" } else { "" }, w2);
    }
    let sign = if neg { "-" } else { "" };
    if whole == 0 {
        format!("{}{}/{}", sign, p1, q1)
    } else {
        format!("{}{} {}/{}", sign, whole, p1, q1)
    }
}

fn format_radix_integer(val: i64, radix: u8, min_digits: usize) -> String {
    let r = (radix as u32).clamp(2, 36);
    let neg = val < 0;
    let mut u = val.unsigned_abs();
    const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut chars = Vec::new();
    if u == 0 {
        chars.push('0');
    } else {
        while u > 0 {
            chars.push(DIGITS[(u % (r as u64)) as usize] as char);
            u /= r as u64;
        }
        chars.reverse();
    }
    let mut s: String = chars.into_iter().collect();
    if s.len() < min_digits.min(64) {
        s = format!("{}{}", "0".repeat(min_digits - s.len()), s);
    }
    if neg {
        format!("-{}", s)
    } else {
        s
    }
}

fn format_date_serial_pattern(serial: f64, pat: DateDisplayPattern) -> String {
    let (y, m, d, hh, mm, ss) = serial_days_to_ymdhms(serial);
    match pat {
        DateDisplayPattern::IsoYmd => format!("{:04}-{:02}-{:02}", y, m, d),
        DateDisplayPattern::YmdSlash => format!("{:04}/{:02}/{:02}", y, m, d),
        DateDisplayPattern::KoreanYmd => format!("{}년 {}월 {}일", y, m, d),
        DateDisplayPattern::UsMdy => format!("{:02}/{:02}/{:04}", m, d, y),
        DateDisplayPattern::IsoDateTime => {
            format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, m, d, hh, mm, ss)
        }
        DateDisplayPattern::TimeHms => format!("{:02}:{:02}:{:02}", hh, mm, ss),
        DateDisplayPattern::TimeHm => format!("{:02}:{:02}", hh, mm),
    }
}

fn format_duration_unit(sec: f64, unit: DurationDisplayUnit) -> String {
    let neg = sec < 0.0;
    let total = sec.abs().round() as u64;
    let sign = if neg && total > 0 { "-" } else { "" };
    match unit {
        DurationDisplayUnit::AutoCompact => format_duration_human(sec),
        DurationDisplayUnit::WeeksDaysHours => {
            let weeks = total / (7 * 86_400);
            let days = (total % (7 * 86_400)) / 86_400;
            let hours = (total % 86_400) / 3600;
            format!("{}{}w {}d {}h", sign, weeks, days, hours)
        }
        DurationDisplayUnit::HoursMinutesSeconds => {
            let hours = total / 3600;
            let mins = (total % 3600) / 60;
            let secs = total % 60;
            format!("{}{:02}:{:02}:{:02}", sign, hours, mins, secs)
        }
        DurationDisplayUnit::MinutesSeconds => {
            let mins = total / 60;
            let secs = total % 60;
            format!("{}{}m {}s", sign, mins, secs)
        }
    }
}

/// Represents `ColumnNumericSummary` (column numeric summary) in `format_cond`.
#[derive(Debug, Clone, Default)]
pub struct ColumnNumericSummary {
    pub count: usize,
    pub mean: f64,
    pub sorted_desc: Vec<f64>,
}

impl ColumnNumericSummary {
    /// Constructs `ColumnNumericSummary` via `from_column_values`.
    pub fn from_column_values(vals: &[CalcValue]) -> Self {
        let mut nums = Vec::new();
        for v in vals {
            match v.scalar() {
                CalcValue::Number(n) | CalcValue::DateSerial(n) if n.is_finite() => nums.push(n),
                CalcValue::DurationSec(s) if s.is_finite() => nums.push(s / SECONDS_PER_DAY),
                _ => {}
            }
        }
        if nums.is_empty() {
            return Self::default();
        }
        let sum: f64 = nums.iter().sum();
        let mean = sum / (nums.len() as f64);
        nums.sort_by(|a, b| b.partial_cmp(a).unwrap_or(Ordering::Equal));
        Self {
            count: nums.len(),
            mean,
            sorted_desc: nums,
        }
    }
}

/// Enumerates `ConditionalRulePredicate` variants for `format_cond`.
#[derive(Debug, Clone, PartialEq)]
pub enum ConditionalRulePredicate {
    NumberBetween(f64, f64),
    NumberNotBetween(f64, f64),
    NumberCompare(CmpOp, f64),
    TextContains(String),
    TextStartsWith(String),
    TextEndsWith(String),
    TextEquals(String),
    AboveAverage,
    BelowAverage,
    TopN(usize),
    BottomN(usize),
    IsBlank,
    IsNotBlank,
    IsError,
}

/// Represents `ConditionalStylePatch` (conditional style patch) in `format_cond`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConditionalStylePatch {
    pub bg_rgba: Option<u32>,
    pub fg_rgba: Option<u32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

/// Represents `ConditionalFormatRule` (conditional format rule) in `format_cond`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionalFormatRule {
    pub predicate: ConditionalRulePredicate,
    pub patch: ConditionalStylePatch,
}

/// Represents `ConditionalFormatRuleSet` (conditional format rule set) in `format_cond`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConditionalFormatRuleSet {
    pub rules: Vec<ConditionalFormatRule>,
}

impl ConditionalFormatRuleSet {
    /// Executes `evaluate` on `ConditionalFormatRuleSet`.
    pub fn evaluate(
        &self,
        val: &CalcValue,
        col_summary: Option<&ColumnNumericSummary>,
    ) -> Option<ConditionalStylePatch> {
        for rule in &self.rules {
            if predicate_matches(&rule.predicate, val, col_summary) {
                return Some(rule.patch.clone());
            }
        }
        None
    }

    /// Executes `apply_to_display` on `ConditionalFormatRuleSet`.
    pub fn apply_to_display(
        &self,
        val: &CalcValue,
        col_summary: Option<&ColumnNumericSummary>,
        display: &mut FormattedCellDisplay,
    ) {
        if let Some(patch) = self.evaluate(val, col_summary) {
            if let Some(bg) = patch.bg_rgba {
                display.override_bg_rgba = Some(bg);
            }
            if let Some(fg) = patch.fg_rgba {
                display.override_fg_rgba = Some(fg);
            }
            if let Some(b) = patch.bold {
                display.override_bold = Some(b);
            }
            if let Some(it) = patch.italic {
                display.override_italic = Some(it);
            }
        }
    }

    /// Executes `encode_spec_string` on `ConditionalFormatRuleSet`.
    pub fn encode_spec_string(&self) -> String {
        let mut parts = Vec::with_capacity(self.rules.len());
        for r in &self.rules {
            let pred_s = match &r.predicate {
                ConditionalRulePredicate::NumberBetween(a, b) => {
                    format!("BTW:{}:{}", format_clean_f64(*a), format_clean_f64(*b))
                }
                ConditionalRulePredicate::NumberNotBetween(a, b) => {
                    format!("NBTW:{}:{}", format_clean_f64(*a), format_clean_f64(*b))
                }
                ConditionalRulePredicate::NumberCompare(op, t) => {
                    let op_s = match op {
                        CmpOp::Eq => "EQ",
                        CmpOp::Ne => "NE",
                        CmpOp::Lt => "LT",
                        CmpOp::Le => "LE",
                        CmpOp::Gt => "GT",
                        CmpOp::Ge => "GE",
                    };
                    format!("CMP:{}:{}", op_s, format_clean_f64(*t))
                }
                ConditionalRulePredicate::TextContains(s) => format!("TCONT:{}", s),
                ConditionalRulePredicate::TextStartsWith(s) => format!("TSTART:{}", s),
                ConditionalRulePredicate::TextEndsWith(s) => format!("TEND:{}", s),
                ConditionalRulePredicate::TextEquals(s) => format!("TEQ:{}", s),
                ConditionalRulePredicate::AboveAverage => "ABVAVG".to_string(),
                ConditionalRulePredicate::BelowAverage => "BLWAVG".to_string(),
                ConditionalRulePredicate::TopN(n) => format!("TOPN:{}", n),
                ConditionalRulePredicate::BottomN(n) => format!("BOTN:{}", n),
                ConditionalRulePredicate::IsBlank => "BLANK".to_string(),
                ConditionalRulePredicate::IsNotBlank => "NBLANK".to_string(),
                ConditionalRulePredicate::IsError => "ERR".to_string(),
            };
            let bg_s = r
                .patch
                .bg_rgba
                .map(|v| format!("{:08X}", v))
                .unwrap_or_default();
            let fg_s = r
                .patch
                .fg_rgba
                .map(|v| format!("{:08X}", v))
                .unwrap_or_default();
            let b_s = match r.patch.bold {
                Some(true) => "1",
                Some(false) => "0",
                None => "",
            };
            let i_s = match r.patch.italic {
                Some(true) => "1",
                Some(false) => "0",
                None => "",
            };
            parts.push(format!("{}|{}|{}|{}|{}", pred_s, bg_s, fg_s, b_s, i_s));
        }
        parts.join(";;")
    }

    /// Executes `decode_spec_string` on `ConditionalFormatRuleSet`.
    pub fn decode_spec_string(spec: &str) -> Self {
        let mut rules = Vec::new();
        for item in spec.split(";;") {
            let trimmed = item.trim();
            if trimmed.is_empty() {
                continue;
            }
            let segs: Vec<&str> = trimmed.split('|').collect();
            if segs.len() < 5 {
                continue;
            }
            let Some(predicate) = decode_cond_predicate(segs[0]) else {
                continue;
            };
            let bg_rgba = if segs[1].is_empty() {
                None
            } else {
                u32::from_str_radix(segs[1], 16).ok()
            };
            let fg_rgba = if segs[2].is_empty() {
                None
            } else {
                u32::from_str_radix(segs[2], 16).ok()
            };
            let bold = match segs[3] {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            let italic = match segs[4] {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            rules.push(ConditionalFormatRule {
                predicate,
                patch: ConditionalStylePatch {
                    bg_rgba,
                    fg_rgba,
                    bold,
                    italic,
                },
            });
        }
        Self { rules }
    }
}

fn decode_cond_predicate(raw: &str) -> Option<ConditionalRulePredicate> {
    if raw == "ABVAVG" {
        return Some(ConditionalRulePredicate::AboveAverage);
    }
    if raw == "BLWAVG" {
        return Some(ConditionalRulePredicate::BelowAverage);
    }
    if raw == "BLANK" {
        return Some(ConditionalRulePredicate::IsBlank);
    }
    if raw == "NBLANK" {
        return Some(ConditionalRulePredicate::IsNotBlank);
    }
    if raw == "ERR" {
        return Some(ConditionalRulePredicate::IsError);
    }
    if let Some(s) = raw.strip_prefix("TCONT:") {
        return Some(ConditionalRulePredicate::TextContains(s.to_string()));
    }
    if let Some(s) = raw.strip_prefix("TSTART:") {
        return Some(ConditionalRulePredicate::TextStartsWith(s.to_string()));
    }
    if let Some(s) = raw.strip_prefix("TEND:") {
        return Some(ConditionalRulePredicate::TextEndsWith(s.to_string()));
    }
    if let Some(s) = raw.strip_prefix("TEQ:") {
        return Some(ConditionalRulePredicate::TextEquals(s.to_string()));
    }
    let parts: Vec<&str> = raw.split(':').collect();
    match parts.first().copied()? {
        "BTW" if parts.len() >= 3 => Some(ConditionalRulePredicate::NumberBetween(
            parts[1].parse().ok()?,
            parts[2].parse().ok()?,
        )),
        "NBTW" if parts.len() >= 3 => Some(ConditionalRulePredicate::NumberNotBetween(
            parts[1].parse().ok()?,
            parts[2].parse().ok()?,
        )),
        "CMP" if parts.len() >= 3 => {
            let op = match parts[1] {
                "EQ" => CmpOp::Eq,
                "NE" => CmpOp::Ne,
                "LT" => CmpOp::Lt,
                "LE" => CmpOp::Le,
                "GT" => CmpOp::Gt,
                "GE" => CmpOp::Ge,
                _ => return None,
            };
            Some(ConditionalRulePredicate::NumberCompare(
                op,
                parts[2].parse().ok()?,
            ))
        }
        "TOPN" if parts.len() >= 2 => Some(ConditionalRulePredicate::TopN(parts[1].parse().ok()?)),
        "BOTN" if parts.len() >= 2 => {
            Some(ConditionalRulePredicate::BottomN(parts[1].parse().ok()?))
        }
        _ => None,
    }
}

fn predicate_matches(
    pred: &ConditionalRulePredicate,
    val: &CalcValue,
    col_summary: Option<&ColumnNumericSummary>,
) -> bool {
    let s = val.scalar();
    match pred {
        ConditionalRulePredicate::IsError => matches!(s, CalcValue::Error(_)),
        ConditionalRulePredicate::IsBlank => {
            matches!(s, CalcValue::Empty) || matches!(&s, CalcValue::Text(t) if t.is_empty())
        }
        ConditionalRulePredicate::IsNotBlank => {
            !(matches!(s, CalcValue::Empty) || matches!(&s, CalcValue::Text(t) if t.is_empty()))
        }
        ConditionalRulePredicate::NumberBetween(a, b) => {
            let lo = a.min(*b);
            let hi = a.max(*b);
            numeric_scalar_opt(&s).is_some_and(|n| n >= lo - 1e-11 && n <= hi + 1e-11)
        }
        ConditionalRulePredicate::NumberNotBetween(a, b) => {
            let lo = a.min(*b);
            let hi = a.max(*b);
            numeric_scalar_opt(&s).is_some_and(|n| n < lo - 1e-11 || n > hi + 1e-11)
        }
        ConditionalRulePredicate::NumberCompare(op, target) => {
            let Some(n) = numeric_scalar_opt(&s) else {
                return false;
            };
            let eq = (n - *target).abs() <= 1e-11 * n.abs().max(target.abs()).max(1.0);
            match op {
                CmpOp::Eq => eq,
                CmpOp::Ne => !eq,
                CmpOp::Lt => !eq && n < *target,
                CmpOp::Le => eq || n <= *target,
                CmpOp::Gt => !eq && n > *target,
                CmpOp::Ge => eq || n >= *target,
            }
        }
        ConditionalRulePredicate::TextContains(needle) => s
            .coerce_string()
            .map(|t| t.to_lowercase().contains(&needle.to_lowercase()))
            .unwrap_or(false),
        ConditionalRulePredicate::TextStartsWith(prefix) => s
            .coerce_string()
            .map(|t| t.to_lowercase().starts_with(&prefix.to_lowercase()))
            .unwrap_or(false),
        ConditionalRulePredicate::TextEndsWith(suffix) => s
            .coerce_string()
            .map(|t| t.to_lowercase().ends_with(&suffix.to_lowercase()))
            .unwrap_or(false),
        ConditionalRulePredicate::TextEquals(target) => s
            .coerce_string()
            .map(|t| t.eq_ignore_ascii_case(target))
            .unwrap_or(false),
        ConditionalRulePredicate::AboveAverage => match (numeric_scalar_opt(&s), col_summary) {
            (Some(n), Some(sum)) if sum.count > 0 => n > sum.mean + 1e-11,
            _ => false,
        },
        ConditionalRulePredicate::BelowAverage => match (numeric_scalar_opt(&s), col_summary) {
            (Some(n), Some(sum)) if sum.count > 0 => n < sum.mean - 1e-11,
            _ => false,
        },
        ConditionalRulePredicate::TopN(k) => match (numeric_scalar_opt(&s), col_summary) {
            (Some(n), Some(sum)) if *k > 0 && sum.count > 0 => {
                let idx = (*k - 1).min(sum.sorted_desc.len() - 1);
                n >= sum.sorted_desc[idx] - 1e-11
            }
            _ => false,
        },
        ConditionalRulePredicate::BottomN(k) => match (numeric_scalar_opt(&s), col_summary) {
            (Some(n), Some(sum)) if *k > 0 && sum.count > 0 => {
                let back = (*k).min(sum.sorted_desc.len());
                let thresh = sum.sorted_desc[sum.sorted_desc.len() - back];
                n <= thresh + 1e-11
            }
            _ => false,
        },
    }
}

fn numeric_scalar_opt(v: &CalcValue) -> Option<f64> {
    match v {
        CalcValue::Number(n) | CalcValue::DateSerial(n) if n.is_finite() => Some(*n),
        CalcValue::DurationSec(s) if s.is_finite() => Some(*s / SECONDS_PER_DAY),
        _ => None,
    }
}
