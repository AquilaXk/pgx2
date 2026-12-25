#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::fmt;

/// Constant `SECONDS_PER_DAY` (SECONDS PER DAY).
pub const SECONDS_PER_DAY: f64 = 86_400.0;
/// Constant `APPLE_2001_TO_EXCEL_1900_DAYS` (APPLE 2001 TO EXCEL 1900 DAYS).
pub const APPLE_2001_TO_EXCEL_1900_DAYS: f64 = 36_892.0;

/// Enumerates `CalcError` variants for `value`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CalcError {
    Null,
    DivZero,
    Value,
    Ref,
    Name,
    Num,
    Na,
    Cycle,
    Budget,
}

impl CalcError {
    /// Executes `code_str` on `CalcError`.
    pub const fn code_str(self) -> &'static str {
        match self {
            CalcError::Null => "#NULL!",
            CalcError::DivZero => "#DIV/0!",
            CalcError::Value => "#VALUE!",
            CalcError::Ref => "#REF!",
            CalcError::Name => "#NAME?",
            CalcError::Num => "#NUM!",
            CalcError::Na => "#N/A",
            CalcError::Cycle => "#CYCLE!",
            CalcError::Budget => "#BUDGET!",
        }
    }

    /// Executes `excel_error_type` on `CalcError`.
    pub const fn excel_error_type(self) -> u8 {
        match self {
            CalcError::Null => 1,
            CalcError::DivZero => 2,
            CalcError::Value => 3,
            CalcError::Ref => 4,
            CalcError::Name => 5,
            CalcError::Num => 6,
            CalcError::Na => 7,
            CalcError::Cycle => 8,
            CalcError::Budget => 9,
        }
    }

    /// Executes `parse_literal` on `CalcError`.
    pub fn parse_literal(s: &str) -> Option<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "#NULL!" => Some(CalcError::Null),
            "#DIV/0!" => Some(CalcError::DivZero),
            "#VALUE!" => Some(CalcError::Value),
            "#REF!" => Some(CalcError::Ref),
            "#NAME?" => Some(CalcError::Name),
            "#NUM!" => Some(CalcError::Num),
            "#N/A" | "#NA" => Some(CalcError::Na),
            "#CYCLE!" | "#CIRC!" => Some(CalcError::Cycle),
            "#BUDGET!" => Some(CalcError::Budget),
            _ => None,
        }
    }
}

impl fmt::Display for CalcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code_str())
    }
}

impl std::error::Error for CalcError {}

/// Represents `CalcMatrix` (calc matrix) in `value`.
#[derive(Debug, Clone, PartialEq)]
pub struct CalcMatrix {
    pub rows: usize,
    pub cols: usize,
    pub values: Vec<CalcValue>,
}

impl CalcMatrix {
    /// Creates a new `CalcMatrix` instance.
    pub fn new(rows: usize, cols: usize, values: Vec<CalcValue>) -> Self {
        let r = rows.max(1);
        let c = cols.max(1);
        let expected = r * c;
        let mut padded = values;
        padded.resize(expected, CalcValue::Empty);
        Self {
            rows: r,
            cols: c,
            values: padded,
        }
    }

    /// Executes `single` on `CalcMatrix`.
    pub fn single(v: CalcValue) -> Self {
        Self {
            rows: 1,
            cols: 1,
            values: vec![v],
        }
    }

    /// Executes `get` on `CalcMatrix`.
    #[inline]
    pub fn get(&self, r: usize, c: usize) -> &CalcValue {
        if r < self.rows && c < self.cols {
            &self.values[r * self.cols + c]
        } else {
            &CalcValue::Empty
        }
    }

    /// Executes `top_left` on `CalcMatrix`.
    pub fn top_left(&self) -> CalcValue {
        self.values.first().cloned().unwrap_or(CalcValue::Empty)
    }

    /// Executes `flatten_scalars` on `CalcMatrix`.
    pub fn flatten_scalars(&self, out: &mut Vec<CalcValue>) {
        for v in &self.values {
            match v {
                CalcValue::Array(sub) => sub.flatten_scalars(out),
                other => out.push(other.clone()),
            }
        }
    }
}

/// Enumerates `CalcValue` variants for `value`.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum CalcValue {
    #[default]
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    DateSerial(f64),
    DurationSec(f64),
    Array(CalcMatrix),
    Error(CalcError),
}

impl CalcValue {
    /// Executes `number` on `CalcValue`.
    pub fn number(n: f64) -> Self {
        if n.is_nan() || n.is_infinite() {
            CalcValue::Error(CalcError::Num)
        } else if n == 0.0 {
            CalcValue::Number(0.0)
        } else {
            CalcValue::Number(n)
        }
    }

    /// Executes `scalar` on `CalcValue`.
    pub fn scalar(&self) -> CalcValue {
        match self {
            CalcValue::Array(m) => m.top_left().scalar(),
            other => other.clone(),
        }
    }

    /// Executes `check_error` on `CalcValue`.
    pub fn check_error(&self) -> Result<(), CalcError> {
        match self {
            CalcValue::Error(e) => Err(*e),
            CalcValue::Array(m) => {
                for v in &m.values {
                    v.check_error()?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Executes `coerce_f64` on `CalcValue`.
    pub fn coerce_f64(&self) -> Result<f64, CalcError> {
        match self.scalar() {
            CalcValue::Empty => Ok(0.0),
            CalcValue::Number(n) => {
                if n.is_nan() || n.is_infinite() {
                    Err(CalcError::Num)
                } else {
                    Ok(n)
                }
            }
            CalcValue::Bool(b) => Ok(if b { 1.0 } else { 0.0 }),
            CalcValue::DateSerial(days) => Ok(days),
            CalcValue::DurationSec(sec) => Ok(sec / SECONDS_PER_DAY),
            CalcValue::Text(s) => parse_numeric_string(&s).ok_or(CalcError::Value),
            CalcValue::Error(e) => Err(e),
            CalcValue::Array(_) => Err(CalcError::Value),
        }
    }

    /// Executes `coerce_bool` on `CalcValue`.
    pub fn coerce_bool(&self) -> Result<bool, CalcError> {
        match self.scalar() {
            CalcValue::Empty => Ok(false),
            CalcValue::Bool(b) => Ok(b),
            CalcValue::Number(n) => {
                if n.is_nan() {
                    Err(CalcError::Num)
                } else {
                    Ok(n != 0.0)
                }
            }
            CalcValue::DateSerial(d) => Ok(d != 0.0),
            CalcValue::DurationSec(s) => Ok(s != 0.0),
            CalcValue::Text(t) => {
                let u = t.trim().to_ascii_uppercase();
                if u == "TRUE" {
                    Ok(true)
                } else if u == "FALSE" {
                    Ok(false)
                } else {
                    Err(CalcError::Value)
                }
            }
            CalcValue::Error(e) => Err(e),
            CalcValue::Array(_) => Err(CalcError::Value),
        }
    }

    /// Executes `coerce_string` on `CalcValue`.
    pub fn coerce_string(&self) -> Result<String, CalcError> {
        match self.scalar() {
            CalcValue::Empty => Ok(String::new()),
            CalcValue::Text(s) => Ok(s),
            CalcValue::Bool(b) => Ok(if b { "TRUE" } else { "FALSE" }.to_string()),
            CalcValue::Number(n) => Ok(format_clean_f64(n)),
            CalcValue::DateSerial(days) => {
                let (y, m, d, hh, mm, ss) = serial_days_to_ymdhms(days);
                if hh == 0 && mm == 0 && ss == 0 {
                    Ok(format!("{:04}-{:02}-{:02}", y, m, d))
                } else {
                    Ok(format!(
                        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                        y, m, d, hh, mm, ss
                    ))
                }
            }
            CalcValue::DurationSec(sec) => Ok(format_duration_human(sec)),
            CalcValue::Error(e) => Err(e),
            CalcValue::Array(_) => Err(CalcError::Value),
        }
    }

    /// Executes `display_text` on `CalcValue`.
    pub fn display_text(&self) -> String {
        match self {
            CalcValue::Error(e) => e.code_str().to_string(),
            CalcValue::Array(m) => m.top_left().display_text(),
            other => other
                .coerce_string()
                .unwrap_or_else(|e| e.code_str().to_string()),
        }
    }

    /// Executes `spreadsheet_cmp` on `CalcValue`.
    pub fn spreadsheet_cmp(&self, other: &Self) -> Result<Ordering, CalcError> {
        let a = self.scalar();
        let b = other.scalar();
        if let CalcValue::Error(e) = a {
            return Err(e);
        }
        if let CalcValue::Error(e) = b {
            return Err(e);
        }
        match (&a, &b) {
            (CalcValue::Empty, CalcValue::Empty) => Ok(Ordering::Equal),
            (CalcValue::Empty, CalcValue::Number(n)) => {
                Ok(0.0f64.partial_cmp(n).unwrap_or(Ordering::Equal))
            }
            (CalcValue::Number(n), CalcValue::Empty) => {
                Ok(n.partial_cmp(&0.0f64).unwrap_or(Ordering::Equal))
            }
            (CalcValue::Empty, CalcValue::Text(s)) => Ok("".cmp(s.as_str())),
            (CalcValue::Text(s), CalcValue::Empty) => Ok(s.as_str().cmp("")),
            (CalcValue::Empty, CalcValue::Bool(v)) => Ok(false.cmp(v)),
            (CalcValue::Bool(v), CalcValue::Empty) => Ok(v.cmp(&false)),
            (
                CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_),
                CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_),
            ) => {
                let na = a.coerce_f64()?;
                let nb = b.coerce_f64()?;
                if (na - nb).abs() <= 1e-11 * na.abs().max(nb.abs()).max(1.0) {
                    Ok(Ordering::Equal)
                } else {
                    Ok(na.partial_cmp(&nb).unwrap_or(Ordering::Equal))
                }
            }
            (CalcValue::Text(sa), CalcValue::Text(sb)) => {
                Ok(sa.to_lowercase().cmp(&sb.to_lowercase()))
            }
            (CalcValue::Bool(ba), CalcValue::Bool(bb)) => Ok(ba.cmp(bb)),
            _ => {
                let rank = |v: &CalcValue| -> u8 {
                    match v {
                        CalcValue::Empty => 0,
                        CalcValue::Number(_)
                        | CalcValue::DateSerial(_)
                        | CalcValue::DurationSec(_) => 1,
                        CalcValue::Text(_) => 2,
                        CalcValue::Bool(_) => 3,
                        _ => 4,
                    }
                };
                Ok(rank(&a).cmp(&rank(&b)))
            }
        }
    }
}

/// Computes or performs `format_clean_f64` in `value`.
pub fn format_clean_f64(n: f64) -> String {
    if n == 0.0 {
        return "0".to_string();
    }
    if n.abs() < 1e15 && (n - n.round()).abs() < 1e-9 {
        return format!("{:.0}", n.round());
    }
    let s = format!("{:.10}", n);
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_string()
}

/// Computes or performs `parse_numeric_string` in `value`.
pub fn parse_numeric_string(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let mut neg = false;
    let mut inner = t;
    if inner.starts_with('(') && inner.ends_with(')') && inner.len() > 2 {
        neg = true;
        inner = inner[1..inner.len() - 1].trim();
    }
    if let Some(rest) = inner.strip_prefix('-') {
        neg = !neg;
        inner = rest.trim();
    } else if let Some(rest) = inner.strip_prefix('+') {
        inner = rest.trim();
    }
    for sym in ["₩", "$", "€", "¥", "£", "KRW", "USD"] {
        if let Some(rest) = inner.strip_prefix(sym) {
            inner = rest.trim();
        }
    }
    let is_pct = if let Some(rest) = inner.strip_suffix('%') {
        inner = rest.trim();
        true
    } else {
        false
    };
    let clean: String = inner.chars().filter(|&c| c != ',').collect();
    let mut val: f64 = clean.parse().ok()?;
    if !val.is_finite() {
        return None;
    }
    if neg {
        val = -val;
    }
    if is_pct {
        val /= 100.0;
    }
    Some(val)
}

/// Computes or performs `ymd_to_serial_days` in `value`.
pub fn ymd_to_serial_days(year: i32, month: i32, day: i32) -> f64 {
    let mut y = year;
    let mut m = month;
    if m <= 0 {
        let shift = ((-m) / 12) + 1;
        y -= shift;
        m += shift * 12;
    } else if m > 12 {
        let shift = (m - 1) / 12;
        y += shift;
        m -= shift * 12;
    }
    let days_1970 = civil_days_from_1970(y, m as u32, 1) + ((day - 1) as i64);
    (days_1970 + 25_569) as f64
}

/// Computes or performs `ymdhms_to_serial_days` in `value`.
pub fn ymdhms_to_serial_days(
    year: i32,
    month: i32,
    day: i32,
    hour: u32,
    minute: u32,
    second: u32,
) -> f64 {
    let base = ymd_to_serial_days(year, month, day);
    let frac =
        ((hour as f64) * 3600.0 + (minute as f64) * 60.0 + (second as f64)) / SECONDS_PER_DAY;
    base + frac
}

/// Computes or performs `serial_days_to_ymdhms` in `value`.
pub fn serial_days_to_ymdhms(serial: f64) -> (i32, u32, u32, u32, u32, u32) {
    let whole_days = serial.floor() as i64;
    let mut rem_sec = ((serial - (whole_days as f64)) * SECONDS_PER_DAY).round() as i64;
    let mut adj_days = whole_days;
    if rem_sec >= 86_400 {
        adj_days += 1;
        rem_sec -= 86_400;
    } else if rem_sec < 0 {
        adj_days -= 1;
        rem_sec += 86_400;
    }
    let days_1970 = adj_days - 25_569;
    let (y, m, d) = civil_from_days_1970(days_1970);
    let hh = (rem_sec / 3600) as u32;
    let mm = ((rem_sec % 3600) / 60) as u32;
    let ss = (rem_sec % 60) as u32;
    (y, m, d, hh, mm, ss)
}

/// Computes or performs `apple_2001_seconds_to_serial_days` in `value`.
pub fn apple_2001_seconds_to_serial_days(sec_since_2001: f64) -> f64 {
    APPLE_2001_TO_EXCEL_1900_DAYS + (sec_since_2001 / SECONDS_PER_DAY)
}

/// Computes or performs `serial_days_to_apple_2001_seconds` in `value`.
pub fn serial_days_to_apple_2001_seconds(serial_days: f64) -> f64 {
    (serial_days - APPLE_2001_TO_EXCEL_1900_DAYS) * SECONDS_PER_DAY
}

/// Computes or performs `civil_days_from_1970` in `value`.
pub fn civil_days_from_1970(y: i32, m: u32, d: u32) -> i64 {
    let yr = (y as i64) - if m <= 2 { 1 } else { 0 };
    let era = if yr >= 0 { yr } else { yr - 399 } / 400;
    let yoe = (yr - era * 400) as u64;
    let mp = if m > 2 {
        (m - 3) as u64
    } else {
        (m + 9) as u64
    };
    let doy = (153 * mp + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Computes or performs `civil_from_days_1970` in `value`.
pub fn civil_from_days_1970(z_1970: i64) -> (i32, u32, u32) {
    let z = z_1970 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 {
        (mp + 3) as u32
    } else {
        (mp - 9) as u32
    };
    let final_y = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (final_y, m, d)
}

/// Computes or performs `is_leap_year` in `value`.
pub fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

/// Computes or performs `days_in_month` in `value`.
pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Computes or performs `format_duration_human` in `value`.
pub fn format_duration_human(sec: f64) -> String {
    let neg = sec < 0.0;
    let total = sec.abs().round() as u64;
    let days = total / 86_400;
    let hours = (total % 86_400) / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{}d", days));
    }
    if hours > 0 || !parts.is_empty() {
        parts.push(format!("{}h", hours));
    }
    if mins > 0 || !parts.is_empty() {
        parts.push(format!("{}m", mins));
    }
    parts.push(format!("{}s", secs));
    if neg {
        format!("-{}", parts.join(" "))
    } else {
        parts.join(" ")
    }
}

/// Enumerates `CriteriaPredicate` variants for `value`.
#[derive(Debug, Clone)]
pub enum CriteriaPredicate {
    CompareNumber(CmpOp, f64),
    CompareText(CmpOp, String),
    CompareBool(CmpOp, bool),
    WildcardPattern(String),
    MatchEmpty(bool),
}

/// Enumerates `CmpOp` variants for `value`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CriteriaPredicate {
    /// Executes `compile` on `CriteriaPredicate`.
    pub fn compile(criteria: &CalcValue) -> Self {
        match criteria.scalar() {
            CalcValue::Empty => CriteriaPredicate::MatchEmpty(true),
            CalcValue::Number(n) | CalcValue::DateSerial(n) => {
                CriteriaPredicate::CompareNumber(CmpOp::Eq, n)
            }
            CalcValue::DurationSec(s) => {
                CriteriaPredicate::CompareNumber(CmpOp::Eq, s / SECONDS_PER_DAY)
            }
            CalcValue::Bool(b) => CriteriaPredicate::CompareBool(CmpOp::Eq, b),
            CalcValue::Error(_) => {
                CriteriaPredicate::CompareText(CmpOp::Eq, criteria.display_text())
            }
            CalcValue::Text(raw) => {
                let s = raw.trim();
                if s.is_empty() {
                    return CriteriaPredicate::MatchEmpty(true);
                }
                let (op, rest) = if let Some(r) = s.strip_prefix("<=") {
                    (Some(CmpOp::Le), r.trim())
                } else if let Some(r) = s.strip_prefix(">=") {
                    (Some(CmpOp::Ge), r.trim())
                } else if let Some(r) = s.strip_prefix("<>") {
                    (Some(CmpOp::Ne), r.trim())
                } else if let Some(r) = s.strip_prefix("!=") {
                    (Some(CmpOp::Ne), r.trim())
                } else if let Some(r) = s.strip_prefix('<') {
                    (Some(CmpOp::Lt), r.trim())
                } else if let Some(r) = s.strip_prefix('>') {
                    (Some(CmpOp::Gt), r.trim())
                } else if let Some(r) = s.strip_prefix('=') {
                    (Some(CmpOp::Eq), r.trim())
                } else {
                    (None, s)
                };

                if let Some(cmp) = op {
                    if rest.is_empty() {
                        return CriteriaPredicate::MatchEmpty(cmp == CmpOp::Eq);
                    }
                    if let Some(num) = parse_numeric_string(rest) {
                        return CriteriaPredicate::CompareNumber(cmp, num);
                    }
                    if rest.eq_ignore_ascii_case("TRUE") {
                        return CriteriaPredicate::CompareBool(cmp, true);
                    }
                    if rest.eq_ignore_ascii_case("FALSE") {
                        return CriteriaPredicate::CompareBool(cmp, false);
                    }
                    if cmp == CmpOp::Eq && (rest.contains('*') || rest.contains('?')) {
                        return CriteriaPredicate::WildcardPattern(rest.to_lowercase());
                    }
                    return CriteriaPredicate::CompareText(cmp, rest.to_lowercase());
                }

                if let Some(num) = parse_numeric_string(rest) {
                    return CriteriaPredicate::CompareNumber(CmpOp::Eq, num);
                }
                if rest.contains('*') || rest.contains('?') || rest.contains('~') {
                    return CriteriaPredicate::WildcardPattern(rest.to_lowercase());
                }
                CriteriaPredicate::CompareText(CmpOp::Eq, rest.to_lowercase())
            }
            CalcValue::Array(_) => CriteriaPredicate::MatchEmpty(false),
        }
    }

    /// Executes `matches` on `CriteriaPredicate`.
    pub fn matches(&self, candidate: &CalcValue) -> bool {
        let c = candidate.scalar();
        if matches!(c, CalcValue::Error(_)) {
            return false;
        }
        match self {
            CriteriaPredicate::MatchEmpty(want_empty) => {
                let is_emp = matches!(c, CalcValue::Empty)
                    || matches!(&c, CalcValue::Text(s) if s.is_empty());
                if *want_empty {
                    is_emp
                } else {
                    !is_emp
                }
            }
            CriteriaPredicate::CompareNumber(op, target) => {
                let val = match &c {
                    CalcValue::Number(n) | CalcValue::DateSerial(n) => *n,
                    CalcValue::DurationSec(s) => *s / SECONDS_PER_DAY,
                    CalcValue::Text(t) => match parse_numeric_string(t) {
                        Some(v) => v,
                        None => return *op == CmpOp::Ne,
                    },
                    _ => return *op == CmpOp::Ne,
                };
                eval_cmp_ord(
                    if (val - *target).abs() <= 1e-11 * val.abs().max(target.abs()).max(1.0) {
                        Ordering::Equal
                    } else {
                        val.partial_cmp(target).unwrap_or(Ordering::Equal)
                    },
                    *op,
                )
            }
            CriteriaPredicate::CompareBool(op, target) => match c {
                CalcValue::Bool(b) => eval_cmp_ord(b.cmp(target), *op),
                _ => *op == CmpOp::Ne,
            },
            CriteriaPredicate::CompareText(op, target) => {
                let s = match c.coerce_string() {
                    Ok(v) => v.to_lowercase(),
                    Err(_) => return false,
                };
                eval_cmp_ord(s.cmp(target), *op)
            }
            CriteriaPredicate::WildcardPattern(pat) => {
                let s = match c.coerce_string() {
                    Ok(v) => v.to_lowercase(),
                    Err(_) => return false,
                };
                wildcard_match_chars(
                    &pat.chars().collect::<Vec<_>>(),
                    &s.chars().collect::<Vec<_>>(),
                )
            }
        }
    }
}

#[inline]
fn eval_cmp_ord(ord: Ordering, op: CmpOp) -> bool {
    match op {
        CmpOp::Eq => ord == Ordering::Equal,
        CmpOp::Ne => ord != Ordering::Equal,
        CmpOp::Lt => ord == Ordering::Less,
        CmpOp::Le => ord != Ordering::Greater,
        CmpOp::Gt => ord == Ordering::Greater,
        CmpOp::Ge => ord != Ordering::Less,
    }
}

fn wildcard_match_chars(pat: &[char], text: &[char]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < text.len() {
        if pi < pat.len() && pat[pi] == '~' && pi + 1 < pat.len() {
            if pat[pi + 1] == text[ti] {
                pi += 2;
                ti += 1;
                continue;
            }
        } else if pi < pat.len() && (pat[pi] == '?' || pat[pi] == text[ti]) {
            pi += 1;
            ti += 1;
            continue;
        } else if pi < pat.len() && pat[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
            continue;
        }

        if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}
