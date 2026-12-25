#![forbid(unsafe_code)]

use crate::fn_math::collect_numeric_args;
use crate::value::{format_clean_f64, CalcError, CalcValue};

/// Constant `FINANCE_ENG_FUNCTION_NAMES` (FINANCE ENG FUNCTION NAMES).
pub const FINANCE_ENG_FUNCTION_NAMES: &[&str] = &[
    "PMT",
    "IPMT",
    "PPMT",
    "PV",
    "FV",
    "NPER",
    "RATE",
    "NPV",
    "IRR",
    "MIRR",
    "XNPV",
    "XIRR",
    "EFFECT",
    "NOMINAL",
    "PDURATION",
    "RRI",
    "SLN",
    "SYD",
    "DB",
    "DDB",
    "CUMIPMT",
    "CUMPRINC",
    "FVSCHEDULE",
    "DOLLARDE",
    "DOLLARFR",
    "BITAND",
    "BITOR",
    "BITXOR",
    "BITLSHIFT",
    "BITRSHIFT",
    "DEC2BIN",
    "DEC2HEX",
    "DEC2OCT",
    "BIN2DEC",
    "BIN2HEX",
    "BIN2OCT",
    "HEX2DEC",
    "HEX2BIN",
    "HEX2OCT",
    "OCT2DEC",
    "OCT2BIN",
    "OCT2HEX",
    "DELTA",
    "GESTEP",
    "CONVERT",
    "COMPLEX",
    "IMREAL",
    "IMAGINARY",
    "IMABS",
    "IMARGUMENT",
    "IMCONJUGATE",
    "IMSUM",
    "IMSUB",
    "IMPRODUCT",
    "IMDIV",
    "IMPOWER",
    "IMSQRT",
    "IMEXP",
    "IMLN",
    "IMSIN",
    "IMCOS",
];

fn pmt_raw(rate: f64, nper: f64, pv: f64, fv: f64, pay_type: f64) -> Result<f64, CalcError> {
    if nper == 0.0 {
        return Err(CalcError::Num);
    }
    if rate.abs() < 1e-12 {
        return Ok(-(pv + fv) / nper);
    }
    let r1 = (1.0 + rate).powf(nper);
    let denom = (1.0 + rate * pay_type) * (r1 - 1.0);
    if denom.abs() < 1e-15 || !denom.is_finite() {
        return Err(CalcError::Num);
    }
    Ok(-rate * (pv * r1 + fv) / denom)
}

fn fv_raw(rate: f64, nper: f64, pmt: f64, pv: f64, pay_type: f64) -> f64 {
    if rate.abs() < 1e-12 {
        return -(pv + pmt * nper);
    }
    let r1 = (1.0 + rate).powf(nper);
    -pv * r1 - pmt * (1.0 + rate * pay_type) * (r1 - 1.0) / rate
}

fn pv_raw(rate: f64, nper: f64, pmt: f64, fv: f64, pay_type: f64) -> Result<f64, CalcError> {
    if rate.abs() < 1e-12 {
        return Ok(-(fv + pmt * nper));
    }
    let r1 = (1.0 + rate).powf(nper);
    if r1.abs() < 1e-15 || !r1.is_finite() {
        return Err(CalcError::Num);
    }
    Ok((-fv - pmt * (1.0 + rate * pay_type) * (r1 - 1.0) / rate) / r1)
}

fn ipmt_raw(
    rate: f64,
    per: f64,
    nper: f64,
    pv: f64,
    fv: f64,
    pay_type: f64,
) -> Result<f64, CalcError> {
    if per < 1.0 || per > nper + 1e-9 {
        return Err(CalcError::Num);
    }
    let pmt = pmt_raw(rate, nper, pv, fv, pay_type)?;
    if (per - 1.0).abs() < 1e-9 && pay_type != 0.0 {
        return Ok(0.0);
    }
    let balance = if pay_type != 0.0 {
        fv_raw(rate, per - 2.0, pmt, pv, 1.0) - pmt
    } else {
        fv_raw(rate, per - 1.0, pmt, pv, 0.0)
    };
    Ok(balance * rate)
}

fn solve_rate_newton(
    nper: f64,
    pmt: f64,
    pv: f64,
    fv: f64,
    pay_type: f64,
    guess: f64,
) -> Result<f64, CalcError> {
    if nper <= 0.0 {
        return Err(CalcError::Num);
    }
    let f = |r: f64| -> f64 {
        if r.abs() < 1e-10 {
            pv + pmt * nper + fv
        } else {
            let t = (1.0 + r).powf(nper);
            pv * t + pmt * (1.0 + r * pay_type) * (t - 1.0) / r + fv
        }
    };
    let mut r = if guess <= -0.9999 { 0.1 } else { guess };
    for _ in 0..80 {
        let y = f(r);
        if !y.is_finite() {
            break;
        }
        if y.abs() < 1e-10 {
            return Ok(r);
        }
        let h = 1e-7 * r.abs().max(1.0);
        let dy = (f(r + h) - f(r - h)) / (2.0 * h);
        if dy.abs() < 1e-15 || !dy.is_finite() {
            break;
        }
        let next = (r - y / dy).clamp(-0.999_999, 100.0);
        if (next - r).abs() < 1e-11 {
            return Ok(next);
        }
        r = next;
    }
    Err(CalcError::Num)
}

fn solve_irr_newton(flows: &[f64], guess: f64) -> Result<f64, CalcError> {
    if flows.len() < 2 {
        return Err(CalcError::Num);
    }
    let has_pos = flows.iter().any(|&v| v > 0.0);
    let has_neg = flows.iter().any(|&v| v < 0.0);
    if !has_pos || !has_neg {
        return Err(CalcError::Num);
    }
    let npv_fn = |r: f64| -> (f64, f64) {
        let base = 1.0 + r;
        let mut f_val = 0.0f64;
        let mut df_val = 0.0f64;
        let mut pow = 1.0f64;
        for (t, &cf) in flows.iter().enumerate() {
            f_val += cf / pow;
            if t > 0 {
                df_val -= (t as f64) * cf / (pow * base);
            }
            pow *= base;
        }
        (f_val, df_val)
    };

    let mut r = if guess <= -0.99 { 0.1 } else { guess };
    for _ in 0..100 {
        let (y, dy) = npv_fn(r);
        if !y.is_finite() {
            break;
        }
        if y.abs() < 1e-10 {
            return Ok(r);
        }
        if dy.abs() < 1e-15 || !dy.is_finite() {
            break;
        }
        let next = (r - y / dy).clamp(-0.9999, 100.0);
        if (next - r).abs() < 1e-11 {
            return Ok(next);
        }
        r = next;
    }

    let mut lo = -0.99f64;
    let mut hi = 10.0f64;
    let (mut y_lo, _) = npv_fn(lo);
    let (y_hi, _) = npv_fn(hi);
    if y_lo.is_finite() && y_hi.is_finite() && y_lo * y_hi <= 0.0 {
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            let (ym, _) = npv_fn(mid);
            if ym.abs() < 1e-10 || (hi - lo) < 1e-11 {
                return Ok(mid);
            }
            if y_lo * ym <= 0.0 {
                hi = mid;
            } else {
                lo = mid;
                y_lo = ym;
            }
        }
    }
    Err(CalcError::Num)
}

const BIT48_MAX: u64 = (1u64 << 48) - 1;

fn check_u48(v: &CalcValue) -> Result<u64, CalcError> {
    let n = v.coerce_f64()?;
    if n < 0.0 || n.fract().abs() > 1e-9 || n > (BIT48_MAX as f64) {
        return Err(CalcError::Num);
    }
    Ok(n.round() as u64)
}

fn signed_radix_encode(
    val: i64,
    bits: u32,
    radix: u32,
    places_opt: Option<i64>,
) -> Result<String, CalcError> {
    let min_v = -(1i64 << (bits - 1));
    let max_v = (1i64 << (bits - 1)) - 1;
    if val < min_v || val > max_v {
        return Err(CalcError::Num);
    }
    let unsigned: u64 = if val < 0 {
        ((1i64 << bits) + val) as u64
    } else {
        val as u64
    };
    let raw = match radix {
        2 => format!("{:b}", unsigned),
        8 => format!("{:o}", unsigned),
        16 => format!("{:X}", unsigned),
        _ => return Err(CalcError::Num),
    };
    if val < 0 {
        if let Some(p) = places_opt {
            if p < 1 {
                return Err(CalcError::Num);
            }
        }
        return Ok(raw);
    }
    if let Some(p) = places_opt {
        if p < (raw.len() as i64) || p > 10 {
            return Err(CalcError::Num);
        }
        let pad = "0".repeat((p as usize) - raw.len());
        Ok(format!("{}{}", pad, raw))
    } else {
        Ok(raw)
    }
}

fn signed_radix_decode(
    s: &str,
    max_digits: usize,
    radix: u32,
    total_bits: u32,
) -> Result<i64, CalcError> {
    let t = s.trim();
    if t.is_empty() || t.len() > max_digits {
        return Err(CalcError::Num);
    }
    let u = u64::from_str_radix(t, radix).map_err(|_| CalcError::Num)?;
    let sign_bit = 1u64 << (total_bits - 1);
    if (u & sign_bit) != 0 {
        Ok((u as i64) - (1i64 << total_bits))
    } else {
        Ok(u as i64)
    }
}

fn parse_complex_str(raw: &str) -> Result<(f64, f64, char), CalcError> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(CalcError::Num);
    }
    if let Ok(re) = t.parse::<f64>() {
        if re.is_finite() {
            return Ok((re, 0.0, 'i'));
        }
    }
    let last_ch = t.chars().last().ok_or(CalcError::Num)?;
    if last_ch != 'i' && last_ch != 'j' {
        return Err(CalcError::Num);
    }
    let body = &t[..t.len() - 1];
    if body.is_empty() || body == "+" {
        return Ok((0.0, 1.0, last_ch));
    }
    if body == "-" {
        return Ok((0.0, -1.0, last_ch));
    }

    let bytes = body.as_bytes();
    let mut split_idx: Option<usize> = None;
    for idx in (1..bytes.len()).rev() {
        let b = bytes[idx];
        if (b == b'+' || b == b'-') && bytes[idx - 1] != b'e' && bytes[idx - 1] != b'E' {
            split_idx = Some(idx);
            break;
        }
    }

    if let Some(sp) = split_idx {
        let re_s = body[..sp].trim();
        let im_s = body[sp..].trim();
        let re: f64 = re_s.parse().map_err(|_| CalcError::Num)?;
        let im: f64 = if im_s == "+" {
            1.0
        } else if im_s == "-" {
            -1.0
        } else {
            im_s.parse().map_err(|_| CalcError::Num)?
        };
        if !re.is_finite() || !im.is_finite() {
            return Err(CalcError::Num);
        }
        Ok((re, im, last_ch))
    } else {
        let im: f64 = body.trim().parse().map_err(|_| CalcError::Num)?;
        if !im.is_finite() {
            return Err(CalcError::Num);
        }
        Ok((0.0, im, last_ch))
    }
}

fn coerce_complex(v: &CalcValue) -> Result<(f64, f64, char), CalcError> {
    match v.scalar() {
        CalcValue::Number(n) => {
            if !n.is_finite() {
                return Err(CalcError::Num);
            }
            Ok((n, 0.0, 'i'))
        }
        CalcValue::Text(s) => parse_complex_str(&s),
        CalcValue::Error(e) => Err(e),
        other => Ok((other.coerce_f64()?, 0.0, 'i')),
    }
}

fn format_complex(re: f64, im: f64, suffix: char) -> Result<String, CalcError> {
    if !re.is_finite() || !im.is_finite() {
        return Err(CalcError::Num);
    }
    let clean_re = if re.abs() < 1e-12 { 0.0 } else { re };
    let clean_im = if im.abs() < 1e-12 { 0.0 } else { im };
    if clean_im == 0.0 {
        return Ok(format_clean_f64(clean_re));
    }
    let im_part = if (clean_im - 1.0).abs() < 1e-12 {
        format!("{}", suffix)
    } else if (clean_im + 1.0).abs() < 1e-12 {
        format!("-{}", suffix)
    } else {
        format!("{}{}", format_clean_f64(clean_im), suffix)
    };
    if clean_re == 0.0 {
        return Ok(im_part);
    }
    let re_s = format_clean_f64(clean_re);
    if clean_im > 0.0 {
        Ok(format!("{}+{}", re_s, im_part))
    } else {
        Ok(format!("{}{}", re_s, im_part))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UnitDomain {
    Length,
    Mass,
    Time,
    Temperature,
    Bytes,
    Energy,
    Power,
    Pressure,
    Speed,
    Volume,
    Area,
}

fn lookup_unit(u: &str) -> Option<(UnitDomain, f64)> {
    match u {
        "m" => Some((UnitDomain::Length, 1.0)),
        "km" => Some((UnitDomain::Length, 1000.0)),
        "cm" => Some((UnitDomain::Length, 0.01)),
        "mm" => Some((UnitDomain::Length, 0.001)),
        "um" => Some((UnitDomain::Length, 1e-6)),
        "nm" => Some((UnitDomain::Length, 1e-9)),
        "in" => Some((UnitDomain::Length, 0.0254)),
        "ft" => Some((UnitDomain::Length, 0.3048)),
        "yd" => Some((UnitDomain::Length, 0.9144)),
        "mi" => Some((UnitDomain::Length, 1609.344)),
        "Nmi" => Some((UnitDomain::Length, 1852.0)),
        "pt" | "Pica72" => Some((UnitDomain::Length, 0.0254 / 72.0)),
        "g" => Some((UnitDomain::Mass, 1.0)),
        "kg" => Some((UnitDomain::Mass, 1000.0)),
        "mg" => Some((UnitDomain::Mass, 0.001)),
        "lbm" => Some((UnitDomain::Mass, 453.592_37)),
        "ozm" => Some((UnitDomain::Mass, 28.349_523_125)),
        "ton" => Some((UnitDomain::Mass, 907_184.74)),
        "s" | "sec" => Some((UnitDomain::Time, 1.0)),
        "mn" | "min" => Some((UnitDomain::Time, 60.0)),
        "hr" => Some((UnitDomain::Time, 3600.0)),
        "day" | "d" => Some((UnitDomain::Time, 86_400.0)),
        "yr" => Some((UnitDomain::Time, 31_557_600.0)),
        "C" | "cel" => Some((UnitDomain::Temperature, 1.0)),
        "F" | "fah" => Some((UnitDomain::Temperature, 2.0)),
        "K" | "kel" => Some((UnitDomain::Temperature, 3.0)),
        "bit" => Some((UnitDomain::Bytes, 0.125)),
        "byte" => Some((UnitDomain::Bytes, 1.0)),
        "kbyte" | "KB" => Some((UnitDomain::Bytes, 1000.0)),
        "Kibyte" | "KiB" => Some((UnitDomain::Bytes, 1024.0)),
        "Mbyte" | "MB" => Some((UnitDomain::Bytes, 1_000_000.0)),
        "Mibyte" | "MiB" => Some((UnitDomain::Bytes, 1_048_576.0)),
        "Gbyte" | "GB" => Some((UnitDomain::Bytes, 1_000_000_000.0)),
        "Gibyte" | "GiB" => Some((UnitDomain::Bytes, 1_073_741_824.0)),
        "J" => Some((UnitDomain::Energy, 1.0)),
        "kJ" => Some((UnitDomain::Energy, 1000.0)),
        "cal" => Some((UnitDomain::Energy, 4.1868)),
        "Wh" => Some((UnitDomain::Energy, 3600.0)),
        "kWh" => Some((UnitDomain::Energy, 3_600_000.0)),
        "BTU" => Some((UnitDomain::Energy, 1_055.055_852_62)),
        "W" => Some((UnitDomain::Power, 1.0)),
        "kW" => Some((UnitDomain::Power, 1000.0)),
        "HP" | "hp" => Some((UnitDomain::Power, 745.699_872)),
        "Pa" => Some((UnitDomain::Pressure, 1.0)),
        "kPa" => Some((UnitDomain::Pressure, 1000.0)),
        "bar" => Some((UnitDomain::Pressure, 100_000.0)),
        "atm" => Some((UnitDomain::Pressure, 101_325.0)),
        "psi" => Some((UnitDomain::Pressure, 6_894.757_293_168)),
        "m/s" | "m/sec" => Some((UnitDomain::Speed, 1.0)),
        "km/h" | "km/hr" => Some((UnitDomain::Speed, 1.0 / 3.6)),
        "mph" => Some((UnitDomain::Speed, 0.447_04)),
        "kn" => Some((UnitDomain::Speed, 1852.0 / 3600.0)),
        "l" | "L" | "lt" => Some((UnitDomain::Volume, 1.0)),
        "ml" | "mL" => Some((UnitDomain::Volume, 0.001)),
        "m3" => Some((UnitDomain::Volume, 1000.0)),
        "gal" => Some((UnitDomain::Volume, 3.785_411_784)),
        "qt" => Some((UnitDomain::Volume, 0.946_352_946)),
        "cup" => Some((UnitDomain::Volume, 0.236_588_236_5)),
        "oz" => Some((UnitDomain::Volume, 0.029_573_529_562_5)),
        "m2" => Some((UnitDomain::Area, 1.0)),
        "km2" => Some((UnitDomain::Area, 1_000_000.0)),
        "cm2" => Some((UnitDomain::Area, 0.0001)),
        "ft2" => Some((UnitDomain::Area, 0.092_903_04)),
        "in2" => Some((UnitDomain::Area, 0.000_645_16)),
        "ha" => Some((UnitDomain::Area, 10_000.0)),
        "uk_acre" | "us_acre" | "acre" => Some((UnitDomain::Area, 4_046.856_422_4)),
        _ => None,
    }
}

/// Computes or performs `eval_finance_eng_function` in `fn_finance_eng`.
pub fn eval_finance_eng_function(name: &str, args: &[CalcValue]) -> Option<CalcValue> {
    let res: Result<CalcValue, CalcError> = (|| match name {
        "PMT" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let nper = args[1].coerce_f64()?;
            let pv = args[2].coerce_f64()?;
            let fv = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pay_type = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            Ok(CalcValue::number(pmt_raw(rate, nper, pv, fv, pay_type)?))
        }
        "IPMT" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let per = args[1].coerce_f64()?;
            let nper = args[2].coerce_f64()?;
            let pv = args[3].coerce_f64()?;
            let fv = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pay_type = args
                .get(5)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            Ok(CalcValue::number(ipmt_raw(
                rate, per, nper, pv, fv, pay_type,
            )?))
        }
        "PPMT" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let per = args[1].coerce_f64()?;
            let nper = args[2].coerce_f64()?;
            let pv = args[3].coerce_f64()?;
            let fv = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pay_type = args
                .get(5)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pmt = pmt_raw(rate, nper, pv, fv, pay_type)?;
            let ipmt = ipmt_raw(rate, per, nper, pv, fv, pay_type)?;
            Ok(CalcValue::number(pmt - ipmt))
        }
        "PV" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let nper = args[1].coerce_f64()?;
            let pmt = args[2].coerce_f64()?;
            let fv = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pay_type = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            Ok(CalcValue::number(pv_raw(rate, nper, pmt, fv, pay_type)?))
        }
        "FV" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let nper = args[1].coerce_f64()?;
            let pmt = args[2].coerce_f64()?;
            let pv = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pay_type = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            Ok(CalcValue::number(fv_raw(rate, nper, pmt, pv, pay_type)))
        }
        "NPER" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let pmt = args[1].coerce_f64()?;
            let pv = args[2].coerce_f64()?;
            let fv = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pay_type = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            if rate.abs() < 1e-12 {
                if pmt.abs() < 1e-15 {
                    return Err(CalcError::Num);
                }
                return Ok(CalcValue::number(-(pv + fv) / pmt));
            }
            let c = pmt * (1.0 + rate * pay_type) / rate;
            let num = c - fv;
            let den = pv + c;
            if den == 0.0 || (num / den) <= 0.0 || (1.0 + rate) <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number((num / den).ln() / (1.0 + rate).ln()))
        }
        "RATE" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let nper = args[0].coerce_f64()?;
            let pmt = args[1].coerce_f64()?;
            let pv = args[2].coerce_f64()?;
            let fv = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let pay_type = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            let guess = args
                .get(5)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.1);
            Ok(CalcValue::number(solve_rate_newton(
                nper, pmt, pv, fv, pay_type, guess,
            )?))
        }
        "NPV" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            if rate <= -1.0 {
                return Err(CalcError::DivZero);
            }
            let flows = collect_numeric_args(&args[1..], false)?;
            let base = 1.0 + rate;
            let mut pow = base;
            let mut acc = 0.0f64;
            for cf in flows {
                acc += cf / pow;
                pow *= base;
            }
            Ok(CalcValue::number(acc))
        }
        "IRR" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let flows = collect_numeric_args(std::slice::from_ref(&args[0]), false)?;
            let guess = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.1);
            Ok(CalcValue::number(solve_irr_newton(&flows, guess)?))
        }
        "MIRR" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let flows = collect_numeric_args(std::slice::from_ref(&args[0]), false)?;
            let fin_rate = args[1].coerce_f64()?;
            let reinv_rate = args[2].coerce_f64()?;
            let n = flows.len();
            if n < 2 || fin_rate <= -1.0 || reinv_rate <= -1.0 {
                return Err(CalcError::DivZero);
            }
            let mut pv_neg = 0.0f64;
            let mut fv_pos = 0.0f64;
            for (t, &cf) in flows.iter().enumerate() {
                if cf < 0.0 {
                    pv_neg += cf / (1.0 + fin_rate).powi(t as i32);
                } else if cf > 0.0 {
                    fv_pos += cf * (1.0 + reinv_rate).powi((n - 1 - t) as i32);
                }
            }
            if pv_neg == 0.0 || fv_pos == 0.0 {
                return Err(CalcError::DivZero);
            }
            let mirr = (-fv_pos / pv_neg).powf(1.0 / ((n - 1) as f64)) - 1.0;
            Ok(CalcValue::number(mirr))
        }
        "XNPV" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            if rate <= -1.0 {
                return Err(CalcError::Num);
            }
            let flows = collect_numeric_args(std::slice::from_ref(&args[1]), false)?;
            let dates = collect_numeric_args(std::slice::from_ref(&args[2]), false)?;
            if flows.is_empty() || flows.len() != dates.len() {
                return Err(CalcError::Num);
            }
            let d0 = dates[0];
            let mut acc = 0.0f64;
            for (&cf, &dt) in flows.iter().zip(&dates) {
                let yrs = (dt - d0) / 365.0;
                acc += cf / (1.0 + rate).powf(yrs);
            }
            Ok(CalcValue::number(acc))
        }
        "XIRR" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let flows = collect_numeric_args(std::slice::from_ref(&args[0]), false)?;
            let dates = collect_numeric_args(std::slice::from_ref(&args[1]), false)?;
            if flows.len() < 2
                || flows.len() != dates.len()
                || !flows.iter().any(|&v| v > 0.0)
                || !flows.iter().any(|&v| v < 0.0)
            {
                return Err(CalcError::Num);
            }
            let mut r = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.1);
            let d0 = dates[0];
            let f_xnpv = |rate: f64| -> (f64, f64) {
                let mut val = 0.0f64;
                let mut dval = 0.0f64;
                let b = 1.0 + rate;
                for (&cf, &dt) in flows.iter().zip(&dates) {
                    let t = (dt - d0) / 365.0;
                    let p = b.powf(t);
                    val += cf / p;
                    dval -= t * cf / (p * b);
                }
                (val, dval)
            };
            let mut converged = None;
            for _ in 0..100 {
                let (y, dy) = f_xnpv(r);
                if y.abs() < 1e-10 {
                    converged = Some(r);
                    break;
                }
                if dy.abs() < 1e-15 || !dy.is_finite() {
                    break;
                }
                let next = (r - y / dy).clamp(-0.9999, 100.0);
                if (next - r).abs() < 1e-11 {
                    converged = Some(next);
                    break;
                }
                r = next;
            }
            Ok(CalcValue::number(converged.ok_or(CalcError::Num)?))
        }
        "EFFECT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let nominal = args[0].coerce_f64()?;
            let npery = args[1].coerce_f64()?.trunc();
            if nominal <= 0.0 || npery < 1.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number((1.0 + nominal / npery).powf(npery) - 1.0))
        }
        "NOMINAL" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let eff = args[0].coerce_f64()?;
            let npery = args[1].coerce_f64()?.trunc();
            if eff <= 0.0 || npery < 1.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(
                npery * ((1.0 + eff).powf(1.0 / npery) - 1.0),
            ))
        }
        "PDURATION" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let pv = args[1].coerce_f64()?;
            let fv = args[2].coerce_f64()?;
            if rate <= 0.0 || pv <= 0.0 || fv <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number((fv.ln() - pv.ln()) / (1.0 + rate).ln()))
        }
        "RRI" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let nper = args[0].coerce_f64()?;
            let pv = args[1].coerce_f64()?;
            let fv = args[2].coerce_f64()?;
            if nper <= 0.0 || pv <= 0.0 || fv < 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number((fv / pv).powf(1.0 / nper) - 1.0))
        }
        "SLN" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let cost = args[0].coerce_f64()?;
            let salvage = args[1].coerce_f64()?;
            let life = args[2].coerce_f64()?;
            if life == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number((cost - salvage) / life))
        }
        "SYD" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let cost = args[0].coerce_f64()?;
            let salvage = args[1].coerce_f64()?;
            let life = args[2].coerce_f64()?;
            let per = args[3].coerce_f64()?;
            if life <= 0.0 || per <= 0.0 || per > life {
                return Err(CalcError::Num);
            }
            let ans = (cost - salvage) * (life - per + 1.0) * 2.0 / (life * (life + 1.0));
            Ok(CalcValue::number(ans))
        }
        "DB" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let cost = args[0].coerce_f64()?;
            let salvage = args[1].coerce_f64()?;
            let life = args[2].coerce_f64()?.trunc() as i32;
            let period = args[3].coerce_f64()?.trunc() as i32;
            let month = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(12.0)
                .trunc() as i32;
            if cost < 0.0 || salvage < 0.0 || life <= 0 || period < 1 || !(1..=12).contains(&month)
            {
                return Err(CalcError::Num);
            }
            let max_per = if month == 12 { life } else { life + 1 };
            if period > max_per {
                return Err(CalcError::Num);
            }
            if cost == 0.0 {
                return Ok(CalcValue::Number(0.0));
            }
            let raw_rate = 1.0 - (salvage / cost).powf(1.0 / (life as f64));
            let rate = (raw_rate * 1000.0).round() / 1000.0;
            let mut total_dep = cost * rate * (month as f64) / 12.0;
            if period == 1 {
                return Ok(CalcValue::number(total_dep));
            }
            let mut dep = total_dep;
            for p in 2..=period {
                if p == life + 1 {
                    dep = (cost - total_dep) * rate * ((12 - month) as f64) / 12.0;
                } else {
                    dep = (cost - total_dep) * rate;
                    total_dep += dep;
                }
            }
            Ok(CalcValue::number(dep))
        }
        "DDB" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let cost = args[0].coerce_f64()?;
            let salvage = args[1].coerce_f64()?;
            let life = args[2].coerce_f64()?;
            let period = args[3].coerce_f64()?;
            let factor = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(2.0);
            if cost < 0.0
                || salvage < 0.0
                || life <= 0.0
                || period <= 0.0
                || period > life
                || factor <= 0.0
            {
                return Err(CalcError::Num);
            }
            let p_int = period.trunc() as usize;
            let mut book = cost;
            let mut dep = 0.0f64;
            for _ in 1..=p_int {
                dep = (book * (factor / life)).min((book - salvage).max(0.0));
                book -= dep;
            }
            Ok(CalcValue::number(dep))
        }
        "CUMIPMT" | "CUMPRINC" => {
            if args.len() < 6 {
                return Err(CalcError::Value);
            }
            let rate = args[0].coerce_f64()?;
            let nper = args[1].coerce_f64()?;
            let pv = args[2].coerce_f64()?;
            let s_per = args[3].coerce_f64()?.ceil() as i32;
            let e_per = args[4].coerce_f64()?.floor() as i32;
            let pay_type = args[5].coerce_f64()?;
            if rate <= 0.0
                || nper <= 0.0
                || pv <= 0.0
                || s_per < 1
                || e_per < s_per
                || (e_per as f64) > nper
                || (pay_type != 0.0 && pay_type != 1.0)
            {
                return Err(CalcError::Num);
            }
            let pmt = pmt_raw(rate, nper, pv, 0.0, pay_type)?;
            let mut total = 0.0f64;
            for p in s_per..=e_per {
                let ip = ipmt_raw(rate, p as f64, nper, pv, 0.0, pay_type)?;
                if name == "CUMIPMT" {
                    total += ip;
                } else {
                    total += pmt - ip;
                }
            }
            Ok(CalcValue::number(total))
        }
        "FVSCHEDULE" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut principal = args[0].coerce_f64()?;
            let rates = collect_numeric_args(&args[1..], true)?;
            for r in rates {
                principal *= 1.0 + r;
            }
            Ok(CalcValue::number(principal))
        }
        "DOLLARDE" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let fd = args[0].coerce_f64()?;
            let frac = args[1].coerce_f64()?.trunc();
            if frac < 1.0 {
                return Err(CalcError::Num);
            }
            let sign = if fd < 0.0 { -1.0 } else { 1.0 };
            let afd = fd.abs();
            let int_p = afd.floor();
            let rem = afd - int_p;
            let digits = frac.log10().ceil().max(1.0);
            let scale = 10.0f64.powf(digits);
            Ok(CalcValue::number(sign * (int_p + (rem * scale) / frac)))
        }
        "DOLLARFR" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let dd = args[0].coerce_f64()?;
            let frac = args[1].coerce_f64()?.trunc();
            if frac < 1.0 {
                return Err(CalcError::Num);
            }
            let sign = if dd < 0.0 { -1.0 } else { 1.0 };
            let add = dd.abs();
            let int_p = add.floor();
            let rem = add - int_p;
            let digits = frac.log10().ceil().max(1.0);
            let scale = 10.0f64.powf(digits);
            Ok(CalcValue::number(sign * (int_p + (rem * frac) / scale)))
        }
        "BITAND" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let a = check_u48(&args[0])?;
            let b = check_u48(&args[1])?;
            Ok(CalcValue::Number((a & b) as f64))
        }
        "BITOR" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let a = check_u48(&args[0])?;
            let b = check_u48(&args[1])?;
            Ok(CalcValue::Number((a | b) as f64))
        }
        "BITXOR" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let a = check_u48(&args[0])?;
            let b = check_u48(&args[1])?;
            Ok(CalcValue::Number((a ^ b) as f64))
        }
        "BITLSHIFT" | "BITRSHIFT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let a = check_u48(&args[0])?;
            let mut sh = args[1].coerce_f64()?.trunc() as i32;
            if sh.abs() > 53 {
                return Err(CalcError::Num);
            }
            if name == "BITRSHIFT" {
                sh = -sh;
            }
            let res_u = if sh >= 0 {
                let s = sh as u32;
                if s >= 64 || (a << s) > BIT48_MAX {
                    return Err(CalcError::Num);
                }
                a << s
            } else {
                let s = (-sh) as u32;
                if s >= 64 {
                    0
                } else {
                    a >> s
                }
            };
            Ok(CalcValue::Number(res_u as f64))
        }
        "DEC2BIN" => {
            let v = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as i64;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(v, 10, 2, p)?))
        }
        "DEC2OCT" => {
            let v = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as i64;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(v, 30, 8, p)?))
        }
        "DEC2HEX" => {
            let v = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as i64;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(v, 40, 16, p)?))
        }
        "BIN2DEC" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Number(signed_radix_decode(&s, 10, 2, 10)? as f64))
        }
        "OCT2DEC" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Number(signed_radix_decode(&s, 10, 8, 30)? as f64))
        }
        "HEX2DEC" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Number(
                signed_radix_decode(&s, 10, 16, 40)? as f64
            ))
        }
        "BIN2HEX" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let d = signed_radix_decode(&s, 10, 2, 10)?;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(d, 40, 16, p)?))
        }
        "BIN2OCT" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let d = signed_radix_decode(&s, 10, 2, 10)?;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(d, 30, 8, p)?))
        }
        "HEX2BIN" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let d = signed_radix_decode(&s, 10, 16, 40)?;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(d, 10, 2, p)?))
        }
        "HEX2OCT" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let d = signed_radix_decode(&s, 10, 16, 40)?;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(d, 30, 8, p)?))
        }
        "OCT2BIN" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let d = signed_radix_decode(&s, 10, 8, 30)?;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(d, 10, 2, p)?))
        }
        "OCT2HEX" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            let d = signed_radix_decode(&s, 10, 8, 30)?;
            let p = args
                .get(1)
                .filter(|x| !matches!(x, CalcValue::Empty))
                .map(|x| x.coerce_f64().map(|f| f.trunc() as i64))
                .transpose()?;
            Ok(CalcValue::Text(signed_radix_encode(d, 40, 16, p)?))
        }
        "DELTA" => {
            let a = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let b = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            Ok(CalcValue::Number(if (a - b).abs() <= 1e-12 {
                1.0
            } else {
                0.0
            }))
        }
        "GESTEP" => {
            let a = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let step = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0);
            Ok(CalcValue::Number(if a >= step - 1e-12 { 1.0 } else { 0.0 }))
        }
        "CONVERT" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let val = args[0].coerce_f64()?;
            let from_u = args[1].coerce_string()?;
            let to_u = args[2].coerce_string()?;
            let (dom_a, f_a) = lookup_unit(from_u.trim()).ok_or(CalcError::Na)?;
            let (dom_b, f_b) = lookup_unit(to_u.trim()).ok_or(CalcError::Na)?;
            if dom_a != dom_b {
                return Err(CalcError::Na);
            }
            if dom_a == UnitDomain::Temperature {
                let celsius = match f_a as i32 {
                    1 => val,
                    2 => (val - 32.0) * (5.0 / 9.0),
                    _ => val - 273.15,
                };
                let out_t = match f_b as i32 {
                    1 => celsius,
                    2 => celsius * (9.0 / 5.0) + 32.0,
                    _ => celsius + 273.15,
                };
                Ok(CalcValue::number(out_t))
            } else {
                Ok(CalcValue::number(val * (f_a / f_b)))
            }
        }
        "COMPLEX" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let re = args[0].coerce_f64()?;
            let im = args[1].coerce_f64()?;
            let suf_s = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_string())
                .transpose()?
                .unwrap_or_else(|| "i".to_string());
            let suf = match suf_s.as_str() {
                "i" => 'i',
                "j" => 'j',
                _ => return Err(CalcError::Value),
            };
            Ok(CalcValue::Text(format_complex(re, im, suf)?))
        }
        "IMREAL" => {
            let (re, _, _) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(re))
        }
        "IMAGINARY" => {
            let (_, im, _) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(im))
        }
        "IMABS" => {
            let (re, im, _) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::number(re.hypot(im)))
        }
        "IMARGUMENT" => {
            let (re, im, _) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            if re == 0.0 && im == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(im.atan2(re)))
        }
        "IMCONJUGATE" => {
            let (re, im, suf) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::Text(format_complex(re, -im, suf)?))
        }
        "IMSUM" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            let mut suf = 'i';
            for a in args {
                let (r, i, s) = coerce_complex(a)?;
                re += r;
                im += i;
                if s == 'j' {
                    suf = 'j';
                }
            }
            Ok(CalcValue::Text(format_complex(re, im, suf)?))
        }
        "IMSUB" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (r1, i1, s1) = coerce_complex(&args[0])?;
            let (r2, i2, s2) = coerce_complex(&args[1])?;
            let suf = if s1 == 'j' || s2 == 'j' { 'j' } else { 'i' };
            Ok(CalcValue::Text(format_complex(r1 - r2, i1 - i2, suf)?))
        }
        "IMPRODUCT" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let mut re = 1.0f64;
            let mut im = 0.0f64;
            let mut suf = 'i';
            for a in args {
                let (r, i, s) = coerce_complex(a)?;
                let n_re = re * r - im * i;
                let n_im = re * i + im * r;
                re = n_re;
                im = n_im;
                if s == 'j' {
                    suf = 'j';
                }
            }
            Ok(CalcValue::Text(format_complex(re, im, suf)?))
        }
        "IMDIV" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (r1, i1, s1) = coerce_complex(&args[0])?;
            let (r2, i2, s2) = coerce_complex(&args[1])?;
            let denom = r2 * r2 + i2 * i2;
            if denom == 0.0 {
                return Err(CalcError::Num);
            }
            let suf = if s1 == 'j' || s2 == 'j' { 'j' } else { 'i' };
            let re = (r1 * r2 + i1 * i2) / denom;
            let im = (i1 * r2 - r1 * i2) / denom;
            Ok(CalcValue::Text(format_complex(re, im, suf)?))
        }
        "IMPOWER" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (re, im, suf) = coerce_complex(&args[0])?;
            let n = args[1].coerce_f64()?;
            let r = re.hypot(im);
            if r == 0.0 {
                if n <= 0.0 {
                    return Err(CalcError::Num);
                }
                return Ok(CalcValue::Text("0".to_string()));
            }
            let theta = im.atan2(re);
            let rn = r.powf(n);
            let n_theta = n * theta;
            Ok(CalcValue::Text(format_complex(
                rn * n_theta.cos(),
                rn * n_theta.sin(),
                suf,
            )?))
        }
        "IMSQRT" => {
            let (re, im, suf) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            let r = re.hypot(im);
            if r == 0.0 {
                return Ok(CalcValue::Text("0".to_string()));
            }
            let theta = im.atan2(re) * 0.5;
            let sr = r.sqrt();
            Ok(CalcValue::Text(format_complex(
                sr * theta.cos(),
                sr * theta.sin(),
                suf,
            )?))
        }
        "IMEXP" => {
            let (re, im, suf) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            let er = re.exp();
            Ok(CalcValue::Text(format_complex(
                er * im.cos(),
                er * im.sin(),
                suf,
            )?))
        }
        "IMLN" => {
            let (re, im, suf) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            let r = re.hypot(im);
            if r == 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::Text(format_complex(r.ln(), im.atan2(re), suf)?))
        }
        "IMSIN" => {
            let (re, im, suf) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::Text(format_complex(
                re.sin() * im.cosh(),
                re.cos() * im.sinh(),
                suf,
            )?))
        }
        "IMCOS" => {
            let (re, im, suf) = coerce_complex(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::Text(format_complex(
                re.cos() * im.cosh(),
                -re.sin() * im.sinh(),
                suf,
            )?))
        }
        _ => Err(CalcError::Name),
    })();

    match res {
        Ok(v) => Some(v),
        Err(CalcError::Name) => None,
        Err(e) => Some(CalcValue::Error(e)),
    }
}
