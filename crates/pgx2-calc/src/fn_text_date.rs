#![forbid(unsafe_code)]

use crate::value::{
    civil_days_from_1970, days_in_month, format_clean_f64, is_leap_year, parse_numeric_string,
    serial_days_to_ymdhms, ymd_to_serial_days, ymdhms_to_serial_days, CalcError, CalcMatrix,
    CalcValue, SECONDS_PER_DAY,
};

/// Constant `TEXT_DATE_FUNCTION_NAMES` (TEXT DATE FUNCTION NAMES).
pub const TEXT_DATE_FUNCTION_NAMES: &[&str] = &[
    "CONCAT",
    "CONCATENATE",
    "TEXTJOIN",
    "JOIN",
    "LEFT",
    "LEFTB",
    "RIGHT",
    "RIGHTB",
    "MID",
    "MIDB",
    "LEN",
    "LENB",
    "LOWER",
    "UPPER",
    "PROPER",
    "TRIM",
    "CLEAN",
    "SUBSTITUTE",
    "REPLACE",
    "FIND",
    "SEARCH",
    "EXACT",
    "REPT",
    "VALUE",
    "NUMBERVALUE",
    "TEXT",
    "FIXED",
    "DOLLAR",
    "CHAR",
    "CODE",
    "UNICHAR",
    "UNICODE",
    "TEXTBEFORE",
    "TEXTAFTER",
    "TEXTSPLIT",
    "T",
    "VALUETOTEXT",
    "ENCODEURL",
    "DATE",
    "DATEVALUE",
    "TIME",
    "TIMEVALUE",
    "TODAY",
    "NOW",
    "YEAR",
    "MONTH",
    "DAY",
    "HOUR",
    "MINUTE",
    "SECOND",
    "WEEKDAY",
    "WEEKNUM",
    "ISOWEEKNUM",
    "EDATE",
    "EOMONTH",
    "DAYS",
    "DAYS360",
    "DATEDIF",
    "YEARFRAC",
    "NETWORKDAYS",
    "NETWORKDAYS.INTL",
    "WORKDAY",
    "WORKDAY.INTL",
    "DURATION",
    "DUR2DAYS",
    "DUR2HOURS",
    "DUR2MINUTES",
    "DUR2SECONDS",
    "DUR2WEEKS",
    "DUR2MILLISECONDS",
];

fn cjk_dbcs_width(ch: char) -> usize {
    let cp = ch as u32;
    let wide = (0x1100..=0x11FF).contains(&cp)
        || (0x2E80..=0x9FFF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE10..=0xFE6F).contains(&cp)
        || (0xFF01..=0xFF60).contains(&cp)
        || (0xFFE0..=0xFFE6).contains(&cp)
        || (0x20000..=0x2FA1F).contains(&cp);
    if wide {
        2
    } else {
        1
    }
}

fn slice_dbcs_bytes(s: &str, start_byte0: usize, byte_len: usize) -> String {
    if byte_len == 0 {
        return String::new();
    }
    let end_byte = start_byte0.saturating_add(byte_len);
    let mut cur = 0usize;
    let mut out = String::new();
    for ch in s.chars() {
        let w = cjk_dbcs_width(ch);
        let ch_start = cur;
        let ch_end = cur + w;
        cur = ch_end;
        if ch_end <= start_byte0 {
            continue;
        }
        if ch_start >= end_byte {
            break;
        }
        if ch_start >= start_byte0 && ch_end <= end_byte {
            out.push(ch);
        } else {
            out.push(' ');
        }
    }
    out
}

fn flatten_string_args(
    args: &[CalcValue],
    ignore_empty: bool,
    out: &mut Vec<String>,
) -> Result<(), CalcError> {
    for a in args {
        match a {
            CalcValue::Error(e) => return Err(*e),
            CalcValue::Array(m) => {
                let mut flat = Vec::with_capacity(m.values.len());
                m.flatten_scalars(&mut flat);
                for cell in flat {
                    if let CalcValue::Error(e) = cell {
                        return Err(e);
                    }
                    if ignore_empty && matches!(cell, CalcValue::Empty) {
                        continue;
                    }
                    let s = cell.coerce_string()?;
                    if ignore_empty && s.is_empty() {
                        continue;
                    }
                    out.push(s);
                }
            }
            CalcValue::Empty => {
                if !ignore_empty {
                    out.push(String::new());
                }
            }
            other => {
                let s = other.coerce_string()?;
                if !(ignore_empty && s.is_empty()) {
                    out.push(s);
                }
            }
        }
    }
    Ok(())
}

fn proper_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_alpha = false;
    for ch in s.chars() {
        if ch.is_alphabetic() {
            if !prev_alpha {
                for u in ch.to_uppercase() {
                    out.push(u);
                }
            } else {
                for l in ch.to_lowercase() {
                    out.push(l);
                }
            }
            prev_alpha = true;
        } else {
            out.push(ch);
            prev_alpha = false;
        }
    }
    out
}

fn spreadsheet_trim(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for ch in s.trim_matches(' ').chars() {
        if ch == ' ' {
            if !in_space {
                out.push(' ');
                in_space = true;
            }
        } else {
            out.push(ch);
            in_space = false;
        }
    }
    out
}

fn format_number_with_commas(val: f64, decimals: i32, use_commas: bool) -> String {
    let neg = val < 0.0;
    let abs_v = val.abs();
    let rounded = if decimals >= 0 {
        let f = 10.0f64.powi(decimals.min(12));
        ((abs_v * f) + 0.5 + 1e-12).floor() / f
    } else {
        let f = 10.0f64.powi((-decimals).min(12));
        ((abs_v / f) + 0.5 + 1e-12).floor() * f
    };
    let dec_places = decimals.max(0) as usize;
    let raw = format!("{:.*}", dec_places, rounded);
    let (int_part, frac_opt) = match raw.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (raw.as_str(), None),
    };

    let grouped = if use_commas && int_part.len() > 3 {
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

    let mut res = String::new();
    if neg && rounded != 0.0 {
        res.push('-');
    }
    res.push_str(&grouped);
    if let Some(f) = frac_opt {
        if !f.is_empty() {
            res.push('.');
            res.push_str(f);
        }
    }
    res
}

fn format_excel_text_pattern(v: &CalcValue, pat: &str) -> Result<String, CalcError> {
    let p = pat.trim();
    if p == "@" {
        return v.coerce_string();
    }
    let lower_p = p.to_ascii_lowercase();
    if lower_p.contains("yyyy")
        || lower_p.contains("yy")
        || lower_p.contains("dd")
        || lower_p.contains("hh")
    {
        let serial = v.coerce_f64()?;
        let (y, m, d, hh, mm, ss) = serial_days_to_ymdhms(serial);
        let mut out = p.to_string();
        out = replace_case_insensitive(&out, "yyyy", &format!("{:04}", y));
        out = replace_case_insensitive(&out, "yy", &format!("{:02}", y.rem_euclid(100)));
        out = replace_case_insensitive(&out, "dd", &format!("{:02}", d));
        out = replace_case_insensitive(&out, "hh", &format!("{:02}", hh));
        out = replace_case_insensitive(&out, "ss", &format!("{:02}", ss));
        out = replace_case_insensitive(&out, "mm", &format!("{:02}", m));
        if p.contains(":mm") || p.contains(":MM") {
            let mut time_fixed = p.to_string();
            time_fixed = replace_case_insensitive(&time_fixed, "yyyy", &format!("{:04}", y));
            time_fixed =
                replace_case_insensitive(&time_fixed, "yy", &format!("{:02}", y.rem_euclid(100)));
            time_fixed = replace_case_insensitive(&time_fixed, "dd", &format!("{:02}", d));
            time_fixed = replace_case_insensitive(&time_fixed, ":mm", &format!(":{:02}", mm));
            time_fixed = replace_case_insensitive(&time_fixed, "hh", &format!("{:02}", hh));
            time_fixed = replace_case_insensitive(&time_fixed, "ss", &format!("{:02}", ss));
            time_fixed = replace_case_insensitive(&time_fixed, "mm", &format!("{:02}", m));
            return Ok(time_fixed);
        }
        return Ok(out);
    }

    let mut num = v.coerce_f64()?;
    let is_pct = p.ends_with('%');
    if is_pct {
        num *= 100.0;
    }
    let currency_prefix = if p.starts_with('$') {
        "$"
    } else if p.starts_with('₩') {
        "₩"
    } else if p.starts_with('€') {
        "€"
    } else {
        ""
    };
    let use_commas = p.contains(',');
    let decimals = if let Some((_, rhs)) = p.split_once('.') {
        rhs.chars().take_while(|&c| c == '0' || c == '#').count() as i32
    } else {
        0
    };
    let int_zeros = p
        .split('.')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|&c| c == '0')
        .count();

    let mut formatted = format_number_with_commas(num.abs(), decimals, use_commas);
    if !use_commas && decimals == 0 && int_zeros > formatted.len() {
        let pad = "0".repeat(int_zeros - formatted.len());
        formatted = format!("{}{}", pad, formatted);
    }
    let sign = if num < 0.0 && formatted != "0" {
        "-"
    } else {
        ""
    };
    let suffix = if is_pct { "%" } else { "" };
    Ok(format!(
        "{}{}{}{}",
        sign, currency_prefix, formatted, suffix
    ))
}

fn replace_case_insensitive(hay: &str, needle_lower: &str, rep: &str) -> String {
    let mut out = String::with_capacity(hay.len());
    let lower = hay.to_ascii_lowercase();
    let mut i = 0usize;
    while i < hay.len() {
        if lower[i..].starts_with(needle_lower) {
            out.push_str(rep);
            i += needle_lower.len();
        } else {
            let ch = hay[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn parse_iso_or_slash_date(raw: &str) -> Option<f64> {
    let t = raw.trim();
    let date_part = t.split_whitespace().next()?;
    let sep = if date_part.contains('-') {
        '-'
    } else if date_part.contains('/') {
        '/'
    } else if date_part.contains('.') {
        '.'
    } else {
        return None;
    };
    let parts: Vec<&str> = date_part
        .split(sep)
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != 3 {
        return None;
    }
    let p0: i32 = parts[0].parse().ok()?;
    let p1: i32 = parts[1].parse().ok()?;
    let p2: i32 = parts[2].parse().ok()?;
    let (y, m, d) = if p0 >= 1000 {
        (p0, p1, p2)
    } else if p2 >= 1000 {
        if sep == '/' {
            (p2, p0, p1)
        } else {
            (p2, p1, p0)
        }
    } else {
        let yr = if p0 < 50 { 2000 + p0 } else { 1900 + p0 };
        (yr, p1, p2)
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(ymd_to_serial_days(y, m, d))
}

fn parse_time_fraction(raw: &str) -> Option<f64> {
    let mut t = raw.trim().to_ascii_uppercase();
    let is_pm = if let Some(r) = t.strip_suffix("PM") {
        t = r.trim().to_string();
        true
    } else {
        false
    };
    let is_am = if let Some(r) = t.strip_suffix("AM") {
        t = r.trim().to_string();
        true
    } else {
        false
    };
    let time_tok = t.split_whitespace().last()?;
    let parts: Vec<&str> = time_tok.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let mut hh: u32 = parts[0].parse().ok()?;
    let mm: u32 = parts[1].parse().ok()?;
    let ss: f64 = if parts.len() == 3 {
        parts[2].parse().ok()?
    } else {
        0.0
    };
    if mm >= 60 || ss >= 60.0 || hh > 24 {
        return None;
    }
    if is_pm && hh < 12 {
        hh += 12;
    } else if is_am && hh == 12 {
        hh = 0;
    }
    Some(((hh as f64) * 3600.0 + (mm as f64) * 60.0 + ss) / SECONDS_PER_DAY)
}

fn weekday_sun0_from_serial(serial: f64) -> u32 {
    let whole = serial.floor() as i64;
    let days_1970 = whole - 25_569;
    (days_1970 + 4).rem_euclid(7) as u32
}

fn shift_months_clamped(serial: f64, delta_months: i32, end_of_month: bool) -> f64 {
    let (y, m, d, _, _, _) = serial_days_to_ymdhms(serial);
    let total_m = (y * 12) + ((m as i32) - 1) + delta_months;
    let ny = total_m.div_euclid(12);
    let nm = (total_m.rem_euclid(12) + 1) as u32;
    let dim = days_in_month(ny, nm);
    let nd = if end_of_month { dim } else { d.min(dim) };
    ymd_to_serial_days(ny, nm as i32, nd as i32)
}

fn parse_weekend_mask(arg_opt: Option<&CalcValue>) -> Result<[bool; 7], CalcError> {
    let mut mask = [false; 7];
    let Some(v) = arg_opt.filter(|x| !matches!(x, CalcValue::Empty)) else {
        mask[5] = true;
        mask[6] = true;
        return Ok(mask);
    };
    match v.scalar() {
        CalcValue::Text(s) => {
            let trimmed = s.trim();
            if trimmed.len() == 7 && trimmed.bytes().all(|b| b == b'0' || b == b'1') {
                for (i, b) in trimmed.bytes().enumerate() {
                    mask[i] = b == b'1';
                }
                if mask.iter().all(|&w| w) {
                    return Err(CalcError::Value);
                }
                return Ok(mask);
            }
            let code: i32 = trimmed.parse().map_err(|_| CalcError::Value)?;
            weekend_code_to_mask(code)
        }
        other => {
            let code = other.coerce_f64()?.trunc() as i32;
            weekend_code_to_mask(code)
        }
    }
}

fn weekend_code_to_mask(code: i32) -> Result<[bool; 7], CalcError> {
    let mut m = [false; 7];
    match code {
        1 => {
            m[5] = true;
            m[6] = true;
        }
        2 => {
            m[6] = true;
            m[0] = true;
        }
        3 => {
            m[0] = true;
            m[1] = true;
        }
        4 => {
            m[1] = true;
            m[2] = true;
        }
        5 => {
            m[2] = true;
            m[3] = true;
        }
        6 => {
            m[3] = true;
            m[4] = true;
        }
        7 => {
            m[4] = true;
            m[5] = true;
        }
        11..=17 => {
            let idx = (code - 11) as usize;
            let mon0 = if idx == 0 { 6 } else { idx - 1 };
            m[mon0] = true;
        }
        _ => return Err(CalcError::Num),
    }
    Ok(m)
}

fn collect_holiday_days(arg_opt: Option<&CalcValue>) -> Result<Vec<i64>, CalcError> {
    let mut out = Vec::new();
    let Some(v) = arg_opt.filter(|x| !matches!(x, CalcValue::Empty)) else {
        return Ok(out);
    };
    let nums = crate::fn_math::collect_numeric_args(std::slice::from_ref(v), false)?;
    for n in nums {
        out.push(n.floor() as i64);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

fn is_business_day(day_serial: i64, weekend_mon0: &[bool; 7], holidays: &[i64]) -> bool {
    let days_1970 = day_serial - 25_569;
    let mon0 = (days_1970 + 3).rem_euclid(7) as usize;
    if weekend_mon0[mon0] {
        return false;
    }
    holidays.binary_search(&day_serial).is_err()
}

fn coerce_duration_seconds(v: &CalcValue) -> Result<f64, CalcError> {
    match v.scalar() {
        CalcValue::DurationSec(sec) => Ok(sec),
        CalcValue::Number(days) | CalcValue::DateSerial(days) => {
            if !days.is_finite() {
                return Err(CalcError::Num);
            }
            Ok(days * SECONDS_PER_DAY)
        }
        CalcValue::Empty => Ok(0.0),
        CalcValue::Error(e) => Err(e),
        other => Ok(other.coerce_f64()? * SECONDS_PER_DAY),
    }
}

/// Computes or performs `eval_text_date_function` in `fn_text_date`.
pub fn eval_text_date_function(
    name: &str,
    args: &[CalcValue],
    epoch_serial_now: f64,
) -> Option<CalcValue> {
    let res: Result<CalcValue, CalcError> = (|| match name {
        "CONCAT" | "CONCATENATE" => {
            let mut parts = Vec::new();
            flatten_string_args(args, false, &mut parts)?;
            Ok(CalcValue::Text(parts.concat()))
        }
        "TEXTJOIN" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let delim = args[0].coerce_string()?;
            let ignore_empty = if matches!(args[1], CalcValue::Empty) {
                true
            } else {
                args[1].coerce_bool()?
            };
            let mut parts = Vec::new();
            flatten_string_args(&args[2..], ignore_empty, &mut parts)?;
            Ok(CalcValue::Text(parts.join(&delim)))
        }
        "JOIN" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let delim = args[0].coerce_string()?;
            let mut parts = Vec::new();
            flatten_string_args(&args[1..], false, &mut parts)?;
            Ok(CalcValue::Text(parts.join(&delim)))
        }
        "LEFT" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let n = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            if n < 0 {
                return Err(CalcError::Value);
            }
            Ok(CalcValue::Text(s.chars().take(n as usize).collect()))
        }
        "LEFTB" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let n = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            if n < 0 {
                return Err(CalcError::Value);
            }
            Ok(CalcValue::Text(slice_dbcs_bytes(&s, 0, n as usize)))
        }
        "RIGHT" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let n = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            if n < 0 {
                return Err(CalcError::Value);
            }
            let chars: Vec<char> = s.chars().collect();
            let take = (n as usize).min(chars.len());
            Ok(CalcValue::Text(
                chars[chars.len() - take..].iter().collect(),
            ))
        }
        "RIGHTB" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let n = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            if n < 0 {
                return Err(CalcError::Value);
            }
            let total_b: usize = s.chars().map(cjk_dbcs_width).sum();
            let take = (n as usize).min(total_b);
            Ok(CalcValue::Text(slice_dbcs_bytes(&s, total_b - take, take)))
        }
        "MID" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let s = args[0].coerce_string()?;
            let start1 = args[1].coerce_f64()?.trunc() as isize;
            let count = args[2].coerce_f64()?.trunc() as isize;
            if start1 < 1 || count < 0 {
                return Err(CalcError::Value);
            }
            let res_str: String = s
                .chars()
                .skip((start1 as usize) - 1)
                .take(count as usize)
                .collect();
            Ok(CalcValue::Text(res_str))
        }
        "MIDB" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let s = args[0].coerce_string()?;
            let start1 = args[1].coerce_f64()?.trunc() as isize;
            let count = args[2].coerce_f64()?.trunc() as isize;
            if start1 < 1 || count < 0 {
                return Err(CalcError::Value);
            }
            Ok(CalcValue::Text(slice_dbcs_bytes(
                &s,
                (start1 as usize) - 1,
                count as usize,
            )))
        }
        "LEN" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Number(s.chars().count() as f64))
        }
        "LENB" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let b: usize = s.chars().map(cjk_dbcs_width).sum();
            Ok(CalcValue::Number(b as f64))
        }
        "LOWER" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Text(s.to_lowercase()))
        }
        "UPPER" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Text(s.to_uppercase()))
        }
        "PROPER" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Text(proper_case(&s)))
        }
        "TRIM" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Text(spreadsheet_trim(&s)))
        }
        "CLEAN" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let cleaned: String = s.chars().filter(|&c| (c as u32) >= 32).collect();
            Ok(CalcValue::Text(cleaned))
        }
        "SUBSTITUTE" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let text = args[0].coerce_string()?;
            let old_s = args[1].coerce_string()?;
            let new_s = args[2].coerce_string()?;
            if old_s.is_empty() {
                return Ok(CalcValue::Text(text));
            }
            if let Some(inst_arg) = args.get(3).filter(|v| !matches!(v, CalcValue::Empty)) {
                let target_inst = inst_arg.coerce_f64()?.trunc() as isize;
                if target_inst < 1 {
                    return Err(CalcError::Value);
                }
                let mut out = String::with_capacity(text.len());
                let mut rem = text.as_str();
                let mut seen = 0isize;
                while let Some(pos) = rem.find(&old_s) {
                    seen += 1;
                    out.push_str(&rem[..pos]);
                    if seen == target_inst {
                        out.push_str(&new_s);
                        out.push_str(&rem[pos + old_s.len()..]);
                        return Ok(CalcValue::Text(out));
                    } else {
                        out.push_str(&old_s);
                        rem = &rem[pos + old_s.len()..];
                    }
                }
                out.push_str(rem);
                Ok(CalcValue::Text(out))
            } else {
                Ok(CalcValue::Text(text.replace(&old_s, &new_s)))
            }
        }
        "REPLACE" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let old_chars: Vec<char> = args[0].coerce_string()?.chars().collect();
            let start1 = args[1].coerce_f64()?.trunc() as isize;
            let num_chars = args[2].coerce_f64()?.trunc() as isize;
            let new_s = args[3].coerce_string()?;
            if start1 < 1 || num_chars < 0 {
                return Err(CalcError::Value);
            }
            let s0 = ((start1 as usize) - 1).min(old_chars.len());
            let e0 = s0.saturating_add(num_chars as usize).min(old_chars.len());
            let mut out: String = old_chars[..s0].iter().collect();
            out.push_str(&new_s);
            out.extend(&old_chars[e0..]);
            Ok(CalcValue::Text(out))
        }
        "FIND" | "SEARCH" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let needle_raw = args[0].coerce_string()?;
            let hay_raw = args[1].coerce_string()?;
            let start1 = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            if start1 < 1 {
                return Err(CalcError::Value);
            }
            let hay_chars: Vec<char> = if name == "SEARCH" {
                hay_raw.to_lowercase().chars().collect()
            } else {
                hay_raw.chars().collect()
            };
            let needle_chars: Vec<char> = if name == "SEARCH" {
                needle_raw.to_lowercase().chars().collect()
            } else {
                needle_raw.chars().collect()
            };
            let s_idx = (start1 as usize) - 1;
            if s_idx > hay_chars.len() {
                return Err(CalcError::Value);
            }
            if needle_chars.is_empty() {
                return Ok(CalcValue::Number(start1 as f64));
            }
            let use_wild = name == "SEARCH"
                && needle_chars
                    .iter()
                    .any(|&c| c == '*' || c == '?' || c == '~');
            for pos in s_idx..=hay_chars.len() {
                if use_wild {
                    if wildcard_prefix_matches(&needle_chars, &hay_chars[pos..]) {
                        return Ok(CalcValue::Number((pos + 1) as f64));
                    }
                } else if pos + needle_chars.len() <= hay_chars.len()
                    && hay_chars[pos..pos + needle_chars.len()] == needle_chars[..]
                {
                    return Ok(CalcValue::Number((pos + 1) as f64));
                }
            }
            Err(CalcError::Value)
        }
        "EXACT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let a = args[0].coerce_string()?;
            let b = args[1].coerce_string()?;
            Ok(CalcValue::Bool(a == b))
        }
        "REPT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let s = args[0].coerce_string()?;
            let n = args[1].coerce_f64()?.trunc() as isize;
            if n < 0 {
                return Err(CalcError::Value);
            }
            let count = n as usize;
            if s.len().saturating_mul(count) > 65_536 {
                return Err(CalcError::Value);
            }
            Ok(CalcValue::Text(s.repeat(count)))
        }
        "VALUE" => {
            let v = args.first().ok_or(CalcError::Value)?;
            match v.scalar() {
                CalcValue::Number(n) | CalcValue::DateSerial(n) => Ok(CalcValue::number(n)),
                CalcValue::DurationSec(s) => Ok(CalcValue::number(s / SECONDS_PER_DAY)),
                CalcValue::Text(t) => {
                    if let Some(n) = parse_numeric_string(&t) {
                        return Ok(CalcValue::number(n));
                    }
                    if let Some(d) = parse_iso_or_slash_date(&t) {
                        return Ok(CalcValue::number(d));
                    }
                    if let Some(tm) = parse_time_fraction(&t) {
                        return Ok(CalcValue::number(tm));
                    }
                    Err(CalcError::Value)
                }
                CalcValue::Error(e) => Err(e),
                _ => Err(CalcError::Value),
            }
        }
        "NUMBERVALUE" => {
            let raw = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let dec_sep = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_string())
                .transpose()?
                .and_then(|s| s.chars().next())
                .unwrap_or('.');
            let grp_sep = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_string())
                .transpose()?
                .and_then(|s| s.chars().next())
                .unwrap_or(if dec_sep == ',' { '.' } else { ',' });
            if dec_sep == grp_sep {
                return Err(CalcError::Value);
            }
            let mut norm = String::with_capacity(raw.len());
            for ch in raw.chars() {
                if ch == grp_sep || ch.is_whitespace() {
                    continue;
                } else if ch == dec_sep {
                    norm.push('.');
                } else {
                    norm.push(ch);
                }
            }
            let n = parse_numeric_string(&norm).ok_or(CalcError::Value)?;
            Ok(CalcValue::number(n))
        }
        "TEXT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let pat = args[1].coerce_string()?;
            Ok(CalcValue::Text(format_excel_text_pattern(&args[0], &pat)?))
        }
        "FIXED" => {
            let val = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let decimals = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(2.0)
                .trunc() as i32;
            let no_commas = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(false);
            Ok(CalcValue::Text(format_number_with_commas(
                val, decimals, !no_commas,
            )))
        }
        "DOLLAR" => {
            let val = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let decimals = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(2.0)
                .trunc() as i32;
            let body = format_number_with_commas(val.abs(), decimals, true);
            if val < 0.0 && body != "0" && body != "0.00" {
                Ok(CalcValue::Text(format!("(${})", body)))
            } else {
                Ok(CalcValue::Text(format!("${}", body)))
            }
        }
        "CHAR" | "UNICHAR" => {
            let cp = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as i64;
            if cp <= 0 || cp > 0x10_FFFF {
                return Err(CalcError::Value);
            }
            if name == "CHAR" && cp > 255 {
                return Err(CalcError::Value);
            }
            let ch = char::from_u32(cp as u32).ok_or(CalcError::Value)?;
            Ok(CalcValue::Text(ch.to_string()))
        }
        "CODE" | "UNICODE" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let ch = s.chars().next().ok_or(CalcError::Value)?;
            Ok(CalcValue::Number((ch as u32) as f64))
        }
        "TEXTBEFORE" | "TEXTAFTER" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let text = args[0].coerce_string()?;
            let delim = args[1].coerce_string()?;
            let inst = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            let ignore_case = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc()
                != 0.0;
            if inst == 0 {
                return Err(CalcError::Value);
            }
            if delim.is_empty() {
                return Ok(CalcValue::Text(if name == "TEXTBEFORE" {
                    if inst > 0 {
                        String::new()
                    } else {
                        text
                    }
                } else if inst > 0 {
                    text
                } else {
                    String::new()
                }));
            }
            let matches = find_all_delim_spans(&text, &delim, ignore_case);
            if matches.is_empty() {
                if let Some(nf) = args.get(5).filter(|v| !matches!(v, CalcValue::Empty)) {
                    return Ok(nf.clone());
                }
                return Err(CalcError::Na);
            }
            let pick = if inst > 0 {
                let k = (inst as usize) - 1;
                matches.get(k).copied()
            } else {
                let back = (-inst) as usize;
                if back <= matches.len() {
                    Some(matches[matches.len() - back])
                } else {
                    None
                }
            };
            let Some((s_byte, e_byte)) = pick else {
                if let Some(nf) = args.get(5).filter(|v| !matches!(v, CalcValue::Empty)) {
                    return Ok(nf.clone());
                }
                return Err(CalcError::Na);
            };
            if name == "TEXTBEFORE" {
                Ok(CalcValue::Text(text[..s_byte].to_string()))
            } else {
                Ok(CalcValue::Text(text[e_byte..].to_string()))
            }
        }
        "TEXTSPLIT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let text = args[0].coerce_string()?;
            let col_delim = if matches!(args[1], CalcValue::Empty) {
                None
            } else {
                Some(args[1].coerce_string()?)
            };
            let row_delim = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_string())
                .transpose()?;
            let ignore_empty = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(false);

            let raw_rows: Vec<&str> = match &row_delim {
                Some(rd) if !rd.is_empty() => text
                    .split(rd.as_str())
                    .filter(|s| !(ignore_empty && s.is_empty()))
                    .collect(),
                _ => vec![text.as_str()],
            };
            let mut grid: Vec<Vec<CalcValue>> = Vec::with_capacity(raw_rows.len().max(1));
            let mut max_c = 1usize;
            for r_str in raw_rows {
                let cols: Vec<CalcValue> = match &col_delim {
                    Some(cd) if !cd.is_empty() => r_str
                        .split(cd.as_str())
                        .filter(|s| !(ignore_empty && s.is_empty()))
                        .map(|s| CalcValue::Text(s.to_string()))
                        .collect(),
                    _ => vec![CalcValue::Text(r_str.to_string())],
                };
                max_c = max_c.max(cols.len());
                grid.push(cols);
            }
            if grid.is_empty() {
                return Err(CalcError::Value);
            }
            let rc = grid.len();
            let mut flat = Vec::with_capacity(rc * max_c);
            for row in grid {
                for c in 0..max_c {
                    flat.push(
                        row.get(c)
                            .cloned()
                            .unwrap_or(CalcValue::Error(CalcError::Na)),
                    );
                }
            }
            if rc == 1 && max_c == 1 {
                Ok(flat.into_iter().next().unwrap_or(CalcValue::Empty))
            } else {
                Ok(CalcValue::Array(CalcMatrix::new(rc, max_c, flat)))
            }
        }
        "T" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            match v {
                CalcValue::Text(s) => Ok(CalcValue::Text(s)),
                CalcValue::Error(e) => Err(e),
                _ => Ok(CalcValue::Text(String::new())),
            }
        }
        "VALUETOTEXT" => {
            let v = args.first().ok_or(CalcError::Value)?;
            let strict = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc()
                != 0.0;
            match v.scalar() {
                CalcValue::Text(s) if strict => {
                    Ok(CalcValue::Text(format!("\"{}\"", s.replace('"', "\"\""))))
                }
                CalcValue::Error(e) => Ok(CalcValue::Text(e.code_str().to_string())),
                other => Ok(CalcValue::Text(other.coerce_string()?)),
            }
        }
        "ENCODEURL" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let mut out = String::with_capacity(s.len());
            for &b in s.as_bytes() {
                if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{:02X}", b));
                }
            }
            Ok(CalcValue::Text(out))
        }
        "DATE" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let mut y = args[0].coerce_f64()?.trunc() as i32;
            if (0..1900).contains(&y) {
                y += 1900;
            }
            let m = args[1].coerce_f64()?.trunc() as i32;
            let d = args[2].coerce_f64()?.trunc() as i32;
            Ok(CalcValue::DateSerial(ymd_to_serial_days(y, m, d)))
        }
        "DATEVALUE" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let d = parse_iso_or_slash_date(&s).ok_or(CalcError::Value)?;
            Ok(CalcValue::DateSerial(d))
        }
        "TIME" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let hh = args[0].coerce_f64()?.trunc();
            let mm = args[1].coerce_f64()?.trunc();
            let ss = args[2].coerce_f64()?.trunc();
            let total_sec = hh * 3600.0 + mm * 60.0 + ss;
            if total_sec < 0.0 {
                return Err(CalcError::Num);
            }
            let wrapped = total_sec.rem_euclid(SECONDS_PER_DAY);
            Ok(CalcValue::Number(wrapped / SECONDS_PER_DAY))
        }
        "TIMEVALUE" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let frac = parse_time_fraction(&s).ok_or(CalcError::Value)?;
            Ok(CalcValue::Number(frac))
        }
        "TODAY" => Ok(CalcValue::DateSerial(epoch_serial_now.floor())),
        "NOW" => Ok(CalcValue::DateSerial(epoch_serial_now)),
        "YEAR" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let (y, _, _, _, _, _) = serial_days_to_ymdhms(s);
            Ok(CalcValue::Number(y as f64))
        }
        "MONTH" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let (_, m, _, _, _, _) = serial_days_to_ymdhms(s);
            Ok(CalcValue::Number(m as f64))
        }
        "DAY" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let (_, _, d, _, _, _) = serial_days_to_ymdhms(s);
            Ok(CalcValue::Number(d as f64))
        }
        "HOUR" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let (_, _, _, hh, _, _) = serial_days_to_ymdhms(s);
            Ok(CalcValue::Number(hh as f64))
        }
        "MINUTE" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let (_, _, _, _, mm, _) = serial_days_to_ymdhms(s);
            Ok(CalcValue::Number(mm as f64))
        }
        "SECOND" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let (_, _, _, _, _, ss) = serial_days_to_ymdhms(s);
            Ok(CalcValue::Number(ss as f64))
        }
        "WEEKDAY" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let ret_type = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as i32;
            let sun0 = weekday_sun0_from_serial(s);
            let res_num = match ret_type {
                1 | 17 => sun0 + 1,
                2 | 11 => ((sun0 + 6) % 7) + 1,
                3 => (sun0 + 6) % 7,
                12..=16 => {
                    let offset = (ret_type - 10) as u32;
                    ((sun0 + 7 - offset) % 7) + 1
                }
                _ => return Err(CalcError::Num),
            };
            Ok(CalcValue::Number(res_num as f64))
        }
        "WEEKNUM" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let ret_type = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as i32;
            if ret_type == 21 {
                return Ok(CalcValue::Number(iso_week_number(s) as f64));
            }
            let (y, _, _, _, _, _) = serial_days_to_ymdhms(s);
            let jan1 = ymd_to_serial_days(y, 1, 1);
            let doy0 = (s.floor() - jan1).round() as i32;
            let jan1_sun0 = weekday_sun0_from_serial(jan1) as i32;
            let week_start_sun0 = match ret_type {
                1 => 0,
                2 | 11 => 1,
                12 => 2,
                13 => 3,
                14 => 4,
                15 => 5,
                16 => 6,
                17 => 0,
                _ => return Err(CalcError::Num),
            };
            let shift = (jan1_sun0 - week_start_sun0).rem_euclid(7);
            let wk = ((doy0 + shift) / 7) + 1;
            Ok(CalcValue::Number(wk as f64))
        }
        "ISOWEEKNUM" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::Number(iso_week_number(s) as f64))
        }
        "EDATE" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let s = args[0].coerce_f64()?;
            let dm = args[1].coerce_f64()?.trunc() as i32;
            Ok(CalcValue::DateSerial(shift_months_clamped(s, dm, false)))
        }
        "EOMONTH" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let s = args[0].coerce_f64()?;
            let dm = args[1].coerce_f64()?.trunc() as i32;
            Ok(CalcValue::DateSerial(shift_months_clamped(s, dm, true)))
        }
        "DAYS" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let end_d = args[0].coerce_f64()?.floor();
            let start_d = args[1].coerce_f64()?.floor();
            Ok(CalcValue::Number(end_d - start_d))
        }
        "DAYS360" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let s0 = args[0].coerce_f64()?;
            let s1 = args[1].coerce_f64()?;
            let eu = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(false);
            let (y1, m1, mut d1, _, _, _) = serial_days_to_ymdhms(s0);
            let (y2, m2, mut d2, _, _, _) = serial_days_to_ymdhms(s1);
            if eu {
                d1 = d1.min(30);
                d2 = d2.min(30);
            } else {
                let eom1 = days_in_month(y1, m1);
                if d1 == eom1 {
                    d1 = 30;
                }
                if d2 == 31 && d1 >= 30 {
                    d2 = 30;
                }
            }
            let diff =
                (y2 - y1) * 360 + ((m2 as i32) - (m1 as i32)) * 30 + ((d2 as i32) - (d1 as i32));
            Ok(CalcValue::Number(diff as f64))
        }
        "DATEDIF" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let s0 = args[0].coerce_f64()?.floor();
            let s1 = args[1].coerce_f64()?.floor();
            if s0 > s1 {
                return Err(CalcError::Num);
            }
            let unit = args[2].coerce_string()?.trim().to_ascii_uppercase();
            let (y1, m1, d1, _, _, _) = serial_days_to_ymdhms(s0);
            let (y2, m2, d2, _, _, _) = serial_days_to_ymdhms(s1);
            match unit.as_str() {
                "D" => Ok(CalcValue::Number(s1 - s0)),
                "M" => {
                    let mut m_diff = (y2 - y1) * 12 + ((m2 as i32) - (m1 as i32));
                    if d2 < d1 {
                        m_diff -= 1;
                    }
                    Ok(CalcValue::Number(m_diff.max(0) as f64))
                }
                "Y" => {
                    let mut y_diff = y2 - y1;
                    if (m2, d2) < (m1, d1) {
                        y_diff -= 1;
                    }
                    Ok(CalcValue::Number(y_diff.max(0) as f64))
                }
                "YM" => {
                    let mut m_diff = (y2 - y1) * 12 + ((m2 as i32) - (m1 as i32));
                    if d2 < d1 {
                        m_diff -= 1;
                    }
                    Ok(CalcValue::Number((m_diff.max(0) % 12) as f64))
                }
                "YD" => {
                    let cand = ymd_to_serial_days(y2, m1 as i32, d1 as i32);
                    let base = if cand > s1 {
                        ymd_to_serial_days(y2 - 1, m1 as i32, d1 as i32)
                    } else {
                        cand
                    };
                    Ok(CalcValue::Number(s1 - base))
                }
                "MD" => {
                    if d2 >= d1 {
                        Ok(CalcValue::Number((d2 - d1) as f64))
                    } else {
                        let prev_eom = shift_months_clamped(s1, -1, true);
                        let (_, _, dim_prev, _, _, _) = serial_days_to_ymdhms(prev_eom);
                        Ok(CalcValue::Number((dim_prev.saturating_sub(d1) + d2) as f64))
                    }
                }
                _ => Err(CalcError::Num),
            }
        }
        "YEARFRAC" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut s0 = args[0].coerce_f64()?.floor();
            let mut s1 = args[1].coerce_f64()?.floor();
            if s0 > s1 {
                std::mem::swap(&mut s0, &mut s1);
            }
            let basis = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc() as i32;
            let actual_days = s1 - s0;
            let frac = match basis {
                0 => {
                    let d360 = eval_text_date_function(
                        "DAYS360",
                        &[
                            CalcValue::Number(s0),
                            CalcValue::Number(s1),
                            CalcValue::Bool(false),
                        ],
                        epoch_serial_now,
                    )
                    .ok_or(CalcError::Value)?
                    .coerce_f64()?;
                    d360 / 360.0
                }
                1 => {
                    let (y1, _, _, _, _, _) = serial_days_to_ymdhms(s0);
                    let (y2, _, _, _, _, _) = serial_days_to_ymdhms(s1);
                    let mut denom = 0.0f64;
                    let yrs = (y2 - y1 + 1).max(1);
                    for y in y1..=y2 {
                        denom += if is_leap_year(y) { 366.0 } else { 365.0 };
                    }
                    actual_days / (denom / (yrs as f64))
                }
                2 => actual_days / 360.0,
                3 => actual_days / 365.0,
                4 => {
                    let d360 = eval_text_date_function(
                        "DAYS360",
                        &[
                            CalcValue::Number(s0),
                            CalcValue::Number(s1),
                            CalcValue::Bool(true),
                        ],
                        epoch_serial_now,
                    )
                    .ok_or(CalcError::Value)?
                    .coerce_f64()?;
                    d360 / 360.0
                }
                _ => return Err(CalcError::Num),
            };
            Ok(CalcValue::number(frac))
        }
        "NETWORKDAYS" | "NETWORKDAYS.INTL" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let d0 = args[0].coerce_f64()?.floor() as i64;
            let d1 = args[1].coerce_f64()?.floor() as i64;
            let (weekend, holidays) = if name == "NETWORKDAYS" {
                (
                    parse_weekend_mask(None)?,
                    collect_holiday_days(args.get(2))?,
                )
            } else {
                (
                    parse_weekend_mask(args.get(2))?,
                    collect_holiday_days(args.get(3))?,
                )
            };
            let sign = if d1 >= d0 { 1i64 } else { -1i64 };
            let lo = d0.min(d1);
            let hi = d0.max(d1);
            if hi - lo > 365_000 {
                return Err(CalcError::Num);
            }
            let mut cnt = 0i64;
            for day in lo..=hi {
                if is_business_day(day, &weekend, &holidays) {
                    cnt += 1;
                }
            }
            Ok(CalcValue::Number((cnt * sign) as f64))
        }
        "WORKDAY" | "WORKDAY.INTL" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut cur = args[0].coerce_f64()?.floor() as i64;
            let mut rem = args[1].coerce_f64()?.trunc() as i64;
            if rem.abs() > 365_000 {
                return Err(CalcError::Num);
            }
            let (weekend, holidays) = if name == "WORKDAY" {
                (
                    parse_weekend_mask(None)?,
                    collect_holiday_days(args.get(2))?,
                )
            } else {
                (
                    parse_weekend_mask(args.get(2))?,
                    collect_holiday_days(args.get(3))?,
                )
            };
            let step = if rem >= 0 { 1i64 } else { -1i64 };
            rem = rem.abs();
            while rem > 0 {
                cur += step;
                if is_business_day(cur, &weekend, &holidays) {
                    rem -= 1;
                }
            }
            Ok(CalcValue::DateSerial(cur as f64))
        }
        "DURATION" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let weeks = args[0].coerce_f64()?;
            let days = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let hours = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let mins = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let secs = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let ms = args
                .get(5)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let total_sec = weeks * 7.0 * SECONDS_PER_DAY
                + days * SECONDS_PER_DAY
                + hours * 3600.0
                + mins * 60.0
                + secs
                + ms / 1000.0;
            if !total_sec.is_finite() {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::DurationSec(total_sec))
        }
        "DUR2WEEKS" => {
            let sec = coerce_duration_seconds(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(sec / (7.0 * SECONDS_PER_DAY)))
        }
        "DUR2DAYS" => {
            let sec = coerce_duration_seconds(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(sec / SECONDS_PER_DAY))
        }
        "DUR2HOURS" => {
            let sec = coerce_duration_seconds(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(sec / 3600.0))
        }
        "DUR2MINUTES" => {
            let sec = coerce_duration_seconds(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(sec / 60.0))
        }
        "DUR2SECONDS" => {
            let sec = coerce_duration_seconds(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(sec))
        }
        "DUR2MILLISECONDS" => {
            let sec = coerce_duration_seconds(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(sec * 1000.0))
        }
        _ => Err(CalcError::Name),
    })();

    let _ = format_clean_f64(0.0);
    let _ = ymdhms_to_serial_days(2001, 1, 1, 0, 0, 0);
    let _ = civil_days_from_1970(1970, 1, 1);
    match res {
        Ok(v) => Some(v),
        Err(CalcError::Name) => None,
        Err(e) => Some(CalcValue::Error(e)),
    }
}

fn iso_week_number(serial: f64) -> u32 {
    let sun0 = weekday_sun0_from_serial(serial) as i32;
    let iso_dow = if sun0 == 0 { 7 } else { sun0 };
    let thursday_serial = serial.floor() + ((4 - iso_dow) as f64);
    let (th_year, _, _, _, _, _) = serial_days_to_ymdhms(thursday_serial);
    let jan1_th_year = ymd_to_serial_days(th_year, 1, 1);
    let ord0 = (thursday_serial - jan1_th_year).round() as i32;
    ((ord0 / 7) + 1).max(1) as u32
}

fn find_all_delim_spans(text: &str, delim: &str, ignore_case: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if delim.is_empty() {
        return out;
    }
    if !ignore_case {
        let mut start = 0usize;
        while let Some(pos) = text[start..].find(delim) {
            let s = start + pos;
            let e = s + delim.len();
            out.push((s, e));
            start = e;
        }
        return out;
    }
    let t_chars: Vec<(usize, char)> = text.char_indices().collect();
    let d_lower: Vec<char> = delim.to_lowercase().chars().collect();
    if d_lower.is_empty() {
        return out;
    }
    let mut ci = 0usize;
    while ci + d_lower.len() <= t_chars.len() {
        let mut ok = true;
        for (k, &dc) in d_lower.iter().enumerate() {
            let tc = t_chars[ci + k].1.to_lowercase().next().unwrap_or(' ');
            if tc != dc {
                ok = false;
                break;
            }
        }
        if ok {
            let s_byte = t_chars[ci].0;
            let e_byte = if ci + d_lower.len() < t_chars.len() {
                t_chars[ci + d_lower.len()].0
            } else {
                text.len()
            };
            out.push((s_byte, e_byte));
            ci += d_lower.len();
        } else {
            ci += 1;
        }
    }
    out
}

fn wildcard_prefix_matches(pat: &[char], text: &[char]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    loop {
        while pi < pat.len() && pat[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        }
        if pi == pat.len() {
            return true;
        }
        if ti == text.len() {
            return false;
        }
        if pat[pi] == '~' && pi + 1 < pat.len() {
            if pat[pi + 1] == text[ti] {
                pi += 2;
                ti += 1;
                continue;
            }
        } else if pat[pi] == '?' || pat[pi] == text[ti] {
            pi += 1;
            ti += 1;
            continue;
        }
        if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            if star_ti > text.len() {
                return false;
            }
            ti = star_ti;
        } else {
            return false;
        }
    }
}
