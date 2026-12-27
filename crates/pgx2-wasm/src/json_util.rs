#![forbid(unsafe_code)]

//! Minimal zero-dependency JSON parser and serializer helpers for `pgx2-wasm`.
//!
//! Enforces a fail-closed nesting depth cap (`MAX_JSON_DEPTH = 32`) on untrusted
//! JSON payloads crossing the WebAssembly C-ABI boundary.

use std::collections::BTreeMap;

/// Fail-closed maximum recursion depth for JSON payloads crossing WASM C-ABI.
pub(crate) const MAX_JSON_DEPTH: usize = 32;

/// Parsed JSON value tree produced by `parse_json`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    /// Returns this value as an object map if it is `JsonValue::Object`.
    pub(crate) fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            Self::Object(m) => Some(m),
            _ => None,
        }
    }

    /// Returns this value as an array slice if it is `JsonValue::Array`.
    pub(crate) fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }

    /// Returns this value as a string slice if it is `JsonValue::Str`.
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Returns this value as `f64` if it is `JsonValue::Number`.
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    /// Returns this value as `u32` if it is a non-negative finite number.
    pub(crate) fn as_u32(&self) -> Option<u32> {
        self.as_f64()
            .filter(|n| *n >= 0.0 && *n <= (u32::MAX as f64))
            .map(|n| n.trunc() as u32)
    }

    /// Returns this value as `usize` if it is a non-negative finite number.
    pub(crate) fn as_usize(&self) -> Option<usize> {
        self.as_f64()
            .filter(|n| *n >= 0.0 && *n <= (u32::MAX as f64))
            .map(|n| n.trunc() as usize)
    }

    /// Returns this value as `bool` if it is `JsonValue::Bool`.
    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

/// Escapes a UTF-8 string for safe embedding inside a JSON string literal.
pub(crate) fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Parses a JSON string into a `JsonValue` with a strict depth limit.
pub(crate) fn parse_json(raw: &str) -> Result<JsonValue, String> {
    let bytes = raw.as_bytes();
    let mut pos = 0usize;
    let val = parse_value(raw, &mut pos, 0)?;
    skip_ws(bytes, &mut pos);
    if pos != bytes.len() {
        return Err("trailing characters after JSON value".to_string());
    }
    Ok(val)
}

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\r' | b'\n') {
        *pos += 1;
    }
}

fn parse_value(raw: &str, pos: &mut usize, depth: usize) -> Result<JsonValue, String> {
    if depth > MAX_JSON_DEPTH {
        return Err("JSON nesting depth exceeds limit".to_string());
    }
    let bytes = raw.as_bytes();
    skip_ws(bytes, pos);
    if *pos >= bytes.len() {
        return Err("unexpected end of JSON input".to_string());
    }
    match bytes[*pos] {
        b'{' => parse_object(raw, pos, depth + 1),
        b'[' => parse_array(raw, pos, depth + 1),
        b'"' => parse_string(raw, pos).map(JsonValue::Str),
        b't' => {
            if bytes[*pos..].starts_with(b"true") {
                *pos += 4;
                Ok(JsonValue::Bool(true))
            } else {
                Err("invalid token starting with 't'".to_string())
            }
        }
        b'f' => {
            if bytes[*pos..].starts_with(b"false") {
                *pos += 5;
                Ok(JsonValue::Bool(false))
            } else {
                Err("invalid token starting with 'f'".to_string())
            }
        }
        b'n' => {
            if bytes[*pos..].starts_with(b"null") {
                *pos += 4;
                Ok(JsonValue::Null)
            } else {
                Err("invalid token starting with 'n'".to_string())
            }
        }
        b'-' | b'0'..=b'9' => parse_number(bytes, pos).map(JsonValue::Number),
        other => Err(format!("unexpected JSON byte 0x{:02x}", other)),
    }
}

fn parse_object(raw: &str, pos: &mut usize, depth: usize) -> Result<JsonValue, String> {
    let bytes = raw.as_bytes();
    *pos += 1;
    let mut map = BTreeMap::new();
    skip_ws(bytes, pos);
    if *pos < bytes.len() && bytes[*pos] == b'}' {
        *pos += 1;
        return Ok(JsonValue::Object(map));
    }
    loop {
        skip_ws(bytes, pos);
        if *pos >= bytes.len() {
            return Err("unterminated JSON object".to_string());
        }
        let key = parse_string(raw, pos)?;
        skip_ws(bytes, pos);
        if *pos >= bytes.len() || bytes[*pos] != b':' {
            return Err("expected ':' in JSON object".to_string());
        }
        *pos += 1;
        let val = parse_value(raw, pos, depth)?;
        map.insert(key, val);
        skip_ws(bytes, pos);
        if *pos >= bytes.len() {
            return Err("unterminated JSON object".to_string());
        }
        match bytes[*pos] {
            b',' => {
                *pos += 1;
            }
            b'}' => {
                *pos += 1;
                break;
            }
            _ => return Err("expected ',' or '}' in JSON object".to_string()),
        }
    }
    Ok(JsonValue::Object(map))
}

fn parse_array(raw: &str, pos: &mut usize, depth: usize) -> Result<JsonValue, String> {
    let bytes = raw.as_bytes();
    *pos += 1;
    let mut arr = Vec::new();
    skip_ws(bytes, pos);
    if *pos < bytes.len() && bytes[*pos] == b']' {
        *pos += 1;
        return Ok(JsonValue::Array(arr));
    }
    loop {
        let val = parse_value(raw, pos, depth)?;
        arr.push(val);
        skip_ws(bytes, pos);
        if *pos >= bytes.len() {
            return Err("unterminated JSON array".to_string());
        }
        match bytes[*pos] {
            b',' => {
                *pos += 1;
            }
            b']' => {
                *pos += 1;
                break;
            }
            _ => return Err("expected ',' or ']' in JSON array".to_string()),
        }
    }
    Ok(JsonValue::Array(arr))
}

fn parse_number(bytes: &[u8], pos: &mut usize) -> Result<f64, String> {
    let start = *pos;
    if *pos < bytes.len() && bytes[*pos] == b'-' {
        *pos += 1;
    }
    let digits_start = *pos;
    while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
        *pos += 1;
    }
    if *pos == digits_start {
        return Err("invalid JSON number".to_string());
    }
    if *pos < bytes.len() && bytes[*pos] == b'.' {
        *pos += 1;
        let frac_start = *pos;
        while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
            *pos += 1;
        }
        if *pos == frac_start {
            return Err("invalid JSON fractional number".to_string());
        }
    }
    if *pos < bytes.len() && matches!(bytes[*pos], b'e' | b'E') {
        *pos += 1;
        if *pos < bytes.len() && matches!(bytes[*pos], b'+' | b'-') {
            *pos += 1;
        }
        let exp_start = *pos;
        while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
            *pos += 1;
        }
        if *pos == exp_start {
            return Err("invalid JSON exponent".to_string());
        }
    }
    let s = std::str::from_utf8(&bytes[start..*pos]).map_err(|_| "invalid utf8 number")?;
    let val = s.parse::<f64>().map_err(|e| e.to_string())?;
    if !val.is_finite() {
        return Err("non-finite JSON number".to_string());
    }
    Ok(val)
}

fn parse_hex4(bytes: &[u8], pos: &mut usize) -> Result<u16, String> {
    if *pos + 4 > bytes.len() {
        return Err("truncated \\u escape".to_string());
    }
    let slice = &bytes[*pos..*pos + 4];
    if !slice.iter().all(u8::is_ascii_hexdigit) {
        return Err("invalid hex".to_string());
    }
    let hex = std::str::from_utf8(slice).map_err(|_| "invalid hex".to_string())?;
    let code = u16::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
    *pos += 4;
    Ok(code)
}

fn parse_string(raw: &str, pos: &mut usize) -> Result<String, String> {
    let bytes = raw.as_bytes();
    if *pos >= bytes.len() || bytes[*pos] != b'"' {
        return Err("expected '\"'".to_string());
    }
    *pos += 1;
    let mut out = String::new();
    let mut chunk_start = *pos;
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b == b'"' {
            if out.is_empty() {
                let s = raw[chunk_start..*pos].to_string();
                *pos += 1;
                return Ok(s);
            }
            out.push_str(&raw[chunk_start..*pos]);
            *pos += 1;
            return Ok(out);
        }
        if b == b'\\' {
            out.push_str(&raw[chunk_start..*pos]);
            *pos += 1;
            if *pos >= bytes.len() {
                return Err("unterminated escape".to_string());
            }
            let esc = bytes[*pos];
            *pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000C}'),
                b'u' => {
                    let code = parse_hex4(bytes, pos)?;
                    if (0xD800..=0xDBFF).contains(&code)
                        && *pos + 2 <= bytes.len()
                        && bytes[*pos] == b'\\'
                        && bytes[*pos + 1] == b'u'
                    {
                        *pos += 2;
                        let low = parse_hex4(bytes, pos)?;
                        if (0xDC00..=0xDFFF).contains(&low) {
                            let cp = 0x10000
                                + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                            }
                        }
                    } else if let Some(ch) = char::from_u32(u32::from(code)) {
                        out.push(ch);
                    }
                }
                _ => return Err("unknown escape sequence".to_string()),
            }
            chunk_start = *pos;
            continue;
        }
        *pos += 1;
    }
    Err("unterminated JSON string".to_string())
}

/// Parses a `#RRGGBB` or `#RRGGBBAA` hex color into an `RgbaColor`.
pub(crate) fn parse_hex_color(hex: &str) -> Option<pgx2::pgx2_model::RgbaColor> {
    let clean = hex.trim().trim_start_matches('#');
    if !clean.is_ascii() {
        return None;
    }
    if clean.len() == 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
        let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
        let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
        Some(pgx2::pgx2_model::RgbaColor { r, g, b, a: 255 })
    } else if clean.len() == 8 {
        let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
        let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
        let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
        let a = u8::from_str_radix(&clean[6..8], 16).ok()?;
        Some(pgx2::pgx2_model::RgbaColor { r, g, b, a })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_color_rejects_multibyte_utf8_without_panic() {
        assert_eq!(parse_hex_color("#가나"), None);
        assert_eq!(parse_hex_color("가나"), None);
        assert_eq!(parse_hex_color("#가나ab"), None);
        assert_eq!(
            parse_hex_color("#aabbcc").map(|c| (c.r, c.g, c.b, c.a)),
            Some((0xaa, 0xbb, 0xcc, 255))
        );
        assert_eq!(
            parse_hex_color("#11223344").map(|c| (c.r, c.g, c.b, c.a)),
            Some((0x11, 0x22, 0x33, 0x44))
        );
    }

    #[test]
    fn parse_json_large_string_is_linear_and_handles_utf8_escapes() {
        let chunk = "한글ABC\\n";
        let repeated = chunk.repeat(40_000);
        let payload = format!(r#"{{"text":"{}"}}"#, repeated);
        let parsed = parse_json(&payload).expect("large JSON string should parse cleanly");
        let text = parsed
            .as_object()
            .and_then(|m| m.get("text"))
            .and_then(JsonValue::as_str)
            .expect("text field");
        assert_eq!(text.len(), "한글ABC\n".len() * 40_000);
        assert!(text.starts_with("한글ABC\n"));
        assert!(text.ends_with("한글ABC\n"));
    }
}
