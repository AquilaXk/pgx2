#![forbid(unsafe_code)]

use crate::value::{CalcError, CalcValue};
use std::f64::consts::PI;

/// Constant `MATH_FUNCTION_NAMES` (MATH FUNCTION NAMES).
pub const MATH_FUNCTION_NAMES: &[&str] = &[
    "SUM",
    "AVERAGE",
    "MIN",
    "MAX",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "PRODUCT",
    "SUMPRODUCT",
    "SUMSQ",
    "SUMX2MY2",
    "SUMX2PY2",
    "SUMXMY2",
    "ABS",
    "SIGN",
    "ROUND",
    "ROUNDUP",
    "ROUNDDOWN",
    "MROUND",
    "CEILING",
    "CEILING.MATH",
    "FLOOR",
    "FLOOR.MATH",
    "TRUNC",
    "INT",
    "MOD",
    "QUOTIENT",
    "POWER",
    "SQRT",
    "SQRTPI",
    "CBRT",
    "HYPOT",
    "EXP",
    "LN",
    "LOG",
    "LOG10",
    "LOG2",
    "FACT",
    "FACTDOUBLE",
    "GAMMA",
    "GAMMALN",
    "COMBIN",
    "COMBINA",
    "PERMUT",
    "PERMUTATIONA",
    "MULTINOMIAL",
    "SERIESSUM",
    "GCD",
    "LCM",
    "EVEN",
    "ODD",
    "PI",
    "TAU",
    "PHI",
    "DEGREES",
    "RADIANS",
    "SIN",
    "COS",
    "TAN",
    "ASIN",
    "ACOS",
    "ATAN",
    "ATAN2",
    "SINH",
    "COSH",
    "TANH",
    "ASINH",
    "ACOSH",
    "ATANH",
    "COT",
    "COTH",
    "CSC",
    "CSCH",
    "SEC",
    "SECH",
    "RAND",
    "RANDBETWEEN",
    "ROMAN",
    "ARABIC",
    "BASE",
    "DECIMAL",
    "SUBTOTAL",
];

/// Computes or performs `collect_numeric_args` in `fn_math`.
pub fn collect_numeric_args(
    args: &[CalcValue],
    direct_coerce: bool,
) -> Result<Vec<f64>, CalcError> {
    let mut nums = Vec::new();
    for arg in args {
        match arg {
            CalcValue::Error(e) => return Err(*e),
            CalcValue::Array(mat) => {
                let mut flat = Vec::with_capacity(mat.values.len());
                mat.flatten_scalars(&mut flat);
                for cell in flat {
                    match cell {
                        CalcValue::Error(e) => return Err(e),
                        CalcValue::Number(n) | CalcValue::DateSerial(n) => {
                            if n.is_nan() || n.is_infinite() {
                                return Err(CalcError::Num);
                            }
                            nums.push(n);
                        }
                        CalcValue::DurationSec(s) => nums.push(s / 86_400.0),
                        _ => {}
                    }
                }
            }
            CalcValue::Empty => {
                if direct_coerce {
                    nums.push(0.0);
                }
            }
            other => {
                nums.push(other.coerce_f64()?);
            }
        }
    }
    Ok(nums)
}

fn collect_paired_vectors(a: &CalcValue, b: &CalcValue) -> Result<(Vec<f64>, Vec<f64>), CalcError> {
    let to_vec = |v: &CalcValue| -> Result<Vec<f64>, CalcError> {
        match v {
            CalcValue::Error(e) => Err(*e),
            CalcValue::Array(m) => {
                let mut out = Vec::with_capacity(m.values.len());
                for item in &m.values {
                    if let CalcValue::Error(e) = item {
                        return Err(*e);
                    }
                    out.push(item.coerce_f64().unwrap_or(0.0));
                }
                Ok(out)
            }
            other => Ok(vec![other.coerce_f64()?]),
        }
    };
    let va = to_vec(a)?;
    let vb = to_vec(b)?;
    if va.len() != vb.len() {
        return Err(CalcError::Na);
    }
    Ok((va, vb))
}

/// Computes or performs `lanczos_ln_gamma` in `fn_math`.
pub fn lanczos_ln_gamma(z: f64) -> Result<f64, CalcError> {
    if z <= 0.0 || !z.is_finite() {
        return Err(CalcError::Num);
    }
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let x = z - 1.0;
    let mut sum = COEFFS[0];
    for (idx, &c) in COEFFS.iter().enumerate().skip(1) {
        sum += c / (x + (idx as f64));
    }
    let t = x + 7.5;
    let res = 0.5 * (2.0 * PI).ln() + (x + 0.5) * t.ln() - t + sum.ln();
    if res.is_finite() {
        Ok(res)
    } else {
        Err(CalcError::Num)
    }
}

fn factorial_f64(n: i64) -> Result<f64, CalcError> {
    if !(0..=170).contains(&n) {
        return Err(CalcError::Num);
    }
    let mut acc = 1.0f64;
    for k in 2..=(n as u64) {
        acc *= k as f64;
    }
    Ok(acc)
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn round_away_from_zero(val: f64, digits: i32) -> f64 {
    let factor = 10.0f64.powi(digits.clamp(-15, 15));
    if factor == 0.0 || !factor.is_finite() {
        return val;
    }
    let scaled = val * factor;
    let r = if scaled >= 0.0 {
        (scaled + 0.5 + 1e-12).floor()
    } else {
        -(((-scaled) + 0.5 + 1e-12).floor())
    };
    r / factor
}

fn round_up_away(val: f64, digits: i32) -> f64 {
    let factor = 10.0f64.powi(digits.clamp(-15, 15));
    let scaled = val * factor;
    let r = if scaled >= 0.0 {
        (scaled - 1e-12).ceil()
    } else {
        -(((-scaled) - 1e-12).ceil())
    };
    r / factor
}

fn round_down_toward_zero(val: f64, digits: i32) -> f64 {
    let factor = 10.0f64.powi(digits.clamp(-15, 15));
    let scaled = val * factor;
    let r = if scaled >= 0.0 {
        (scaled + 1e-12).floor()
    } else {
        -(((-scaled) + 1e-12).floor())
    };
    r / factor
}

fn int_to_roman(mut n: i64) -> Result<String, CalcError> {
    if !(0..=3999).contains(&n) {
        return Err(CalcError::Value);
    }
    if n == 0 {
        return Ok(String::new());
    }
    const TABLE: &[(i64, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    for &(v, sym) in TABLE {
        while n >= v {
            s.push_str(sym);
            n -= v;
        }
    }
    Ok(s)
}

fn roman_to_int(raw: &str) -> Result<i64, CalcError> {
    let t = raw.trim().to_ascii_uppercase();
    if t.is_empty() {
        return Ok(0);
    }
    let val_of = |b: u8| -> Option<i64> {
        match b {
            b'I' => Some(1),
            b'V' => Some(5),
            b'X' => Some(10),
            b'L' => Some(50),
            b'C' => Some(100),
            b'D' => Some(500),
            b'M' => Some(1000),
            _ => None,
        }
    };
    let bytes = t.as_bytes();
    let mut total = 0i64;
    for i in 0..bytes.len() {
        let cur = val_of(bytes[i]).ok_or(CalcError::Value)?;
        let next = if i + 1 < bytes.len() {
            val_of(bytes[i + 1]).ok_or(CalcError::Value)?
        } else {
            0
        };
        if cur < next {
            total -= cur;
        } else {
            total += cur;
        }
    }
    Ok(total)
}

/// Computes or performs `eval_math_function` in `fn_math`.
pub fn eval_math_function(name: &str, args: &[CalcValue], rng_seed: u64) -> Option<CalcValue> {
    let res: Result<CalcValue, CalcError> = (|| match name {
        "SUM" => {
            let nums = collect_numeric_args(args, true)?;
            Ok(CalcValue::number(nums.into_iter().sum::<f64>()))
        }
        "AVERAGE" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Err(CalcError::DivZero);
            }
            let s: f64 = nums.iter().sum();
            Ok(CalcValue::number(s / (nums.len() as f64)))
        }
        "MIN" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Ok(CalcValue::Number(0.0));
            }
            let m = nums.into_iter().fold(f64::INFINITY, f64::min);
            Ok(CalcValue::number(m))
        }
        "MAX" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Ok(CalcValue::Number(0.0));
            }
            let m = nums.into_iter().fold(f64::NEG_INFINITY, f64::max);
            Ok(CalcValue::number(m))
        }
        "COUNT" => {
            let mut cnt = 0usize;
            for a in args {
                match a {
                    CalcValue::Array(m) => {
                        let mut flat = Vec::new();
                        m.flatten_scalars(&mut flat);
                        for c in flat {
                            if matches!(
                                c,
                                CalcValue::Number(_)
                                    | CalcValue::DateSerial(_)
                                    | CalcValue::DurationSec(_)
                            ) {
                                cnt += 1;
                            }
                        }
                    }
                    CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_) => {
                        cnt += 1
                    }
                    CalcValue::Text(s) if crate::value::parse_numeric_string(s).is_some() => {
                        cnt += 1;
                    }
                    _ => {}
                }
            }
            Ok(CalcValue::Number(cnt as f64))
        }
        "COUNTA" => {
            let mut cnt = 0usize;
            for a in args {
                match a {
                    CalcValue::Array(m) => {
                        let mut flat = Vec::new();
                        m.flatten_scalars(&mut flat);
                        for c in flat {
                            if !matches!(c, CalcValue::Empty) {
                                cnt += 1;
                            }
                        }
                    }
                    CalcValue::Empty => {}
                    _ => cnt += 1,
                }
            }
            Ok(CalcValue::Number(cnt as f64))
        }
        "COUNTBLANK" => {
            let mut cnt = 0usize;
            for a in args {
                match a {
                    CalcValue::Array(m) => {
                        let mut flat = Vec::new();
                        m.flatten_scalars(&mut flat);
                        for c in flat {
                            if matches!(c, CalcValue::Empty)
                                || matches!(&c, CalcValue::Text(s) if s.is_empty())
                            {
                                cnt += 1;
                            }
                        }
                    }
                    CalcValue::Empty => cnt += 1,
                    CalcValue::Text(s) if s.is_empty() => cnt += 1,
                    _ => {}
                }
            }
            Ok(CalcValue::Number(cnt as f64))
        }
        "PRODUCT" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Ok(CalcValue::Number(0.0));
            }
            Ok(CalcValue::number(nums.into_iter().product::<f64>()))
        }
        "SUMPRODUCT" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let mut cols_vecs = Vec::with_capacity(args.len());
            let mut len_opt = None;
            for a in args {
                let v = match a {
                    CalcValue::Error(e) => return Err(*e),
                    CalcValue::Array(m) => {
                        let mut vec = Vec::with_capacity(m.values.len());
                        for el in &m.values {
                            if let CalcValue::Error(e) = el {
                                return Err(*e);
                            }
                            let n = match el {
                                CalcValue::Number(x) | CalcValue::DateSerial(x) => *x,
                                CalcValue::DurationSec(s) => s / 86_400.0,
                                _ => 0.0,
                            };
                            vec.push(n);
                        }
                        vec
                    }
                    other => vec![other.coerce_f64()?],
                };
                if let Some(exp) = len_opt {
                    if v.len() != exp {
                        return Err(CalcError::Value);
                    }
                } else {
                    len_opt = Some(v.len());
                }
                cols_vecs.push(v);
            }
            let n = len_opt.unwrap_or(0);
            let mut sum = 0.0f64;
            for idx in 0..n {
                let mut prod = 1.0f64;
                for v in &cols_vecs {
                    prod *= v[idx];
                }
                sum += prod;
            }
            Ok(CalcValue::number(sum))
        }
        "SUMSQ" => {
            let nums = collect_numeric_args(args, true)?;
            Ok(CalcValue::number(nums.into_iter().map(|x| x * x).sum()))
        }
        "SUMX2MY2" => {
            if args.len() != 2 {
                return Err(CalcError::Value);
            }
            let (va, vb) = collect_paired_vectors(&args[0], &args[1])?;
            let s: f64 = va.into_iter().zip(vb).map(|(x, y)| x * x - y * y).sum();
            Ok(CalcValue::number(s))
        }
        "SUMX2PY2" => {
            if args.len() != 2 {
                return Err(CalcError::Value);
            }
            let (va, vb) = collect_paired_vectors(&args[0], &args[1])?;
            let s: f64 = va.into_iter().zip(vb).map(|(x, y)| x * x + y * y).sum();
            Ok(CalcValue::number(s))
        }
        "SUMXMY2" => {
            if args.len() != 2 {
                return Err(CalcError::Value);
            }
            let (va, vb) = collect_paired_vectors(&args[0], &args[1])?;
            let s: f64 = va
                .into_iter()
                .zip(vb)
                .map(|(x, y)| {
                    let d = x - y;
                    d * d
                })
                .sum();
            Ok(CalcValue::number(s))
        }
        "ABS" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(x.abs()))
        }
        "SIGN" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let sg = if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            };
            Ok(CalcValue::Number(sg))
        }
        "ROUND" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let d = args
                .get(1)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0) as i32;
            Ok(CalcValue::number(round_away_from_zero(x, d)))
        }
        "ROUNDUP" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let d = args
                .get(1)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0) as i32;
            Ok(CalcValue::number(round_up_away(x, d)))
        }
        "ROUNDDOWN" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let d = args
                .get(1)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0) as i32;
            Ok(CalcValue::number(round_down_toward_zero(x, d)))
        }
        "MROUND" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let x = args[0].coerce_f64()?;
            let m = args[1].coerce_f64()?;
            if m == 0.0 {
                return Ok(CalcValue::Number(0.0));
            }
            if (x > 0.0 && m < 0.0) || (x < 0.0 && m > 0.0) {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(round_away_from_zero(x / m, 0) * m))
        }
        "CEILING" | "CEILING.MATH" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let sig = args.get(1).map(|v| v.coerce_f64()).transpose()?.unwrap_or(
                if x < 0.0 && name == "CEILING" {
                    -1.0
                } else {
                    1.0
                },
            );
            if sig == 0.0 {
                return Ok(CalcValue::Number(0.0));
            }
            let step = sig.abs();
            Ok(CalcValue::number((x / step).ceil() * step))
        }
        "FLOOR" | "FLOOR.MATH" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let sig = args
                .get(1)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0);
            if sig == 0.0 {
                return Err(CalcError::DivZero);
            }
            let step = sig.abs();
            Ok(CalcValue::number((x / step).floor() * step))
        }
        "TRUNC" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let d = args
                .get(1)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0) as i32;
            Ok(CalcValue::number(round_down_toward_zero(x, d)))
        }
        "INT" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(x.floor()))
        }
        "MOD" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let n = args[0].coerce_f64()?;
            let d = args[1].coerce_f64()?;
            if d == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(n - d * (n / d).floor()))
        }
        "QUOTIENT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let n = args[0].coerce_f64()?;
            let d = args[1].coerce_f64()?;
            if d == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number((n / d).trunc()))
        }
        "POWER" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let b = args[0].coerce_f64()?;
            let e = args[1].coerce_f64()?;
            Ok(CalcValue::number(b.powf(e)))
        }
        "SQRT" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x < 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.sqrt()))
        }
        "SQRTPI" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x < 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number((x * PI).sqrt()))
        }
        "CBRT" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(x.cbrt()))
        }
        "HYPOT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let a = args[0].coerce_f64()?;
            let b = args[1].coerce_f64()?;
            Ok(CalcValue::number(a.hypot(b)))
        }
        "EXP" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(x.exp()))
        }
        "LN" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.ln()))
        }
        "LOG" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let base = args
                .get(1)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(10.0);
            if x <= 0.0 || base <= 0.0 || (base - 1.0).abs() < 1e-15 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.log(base)))
        }
        "LOG10" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.log10()))
        }
        "LOG2" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.log2()))
        }
        "FACT" => {
            let n = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as i64;
            Ok(CalcValue::number(factorial_f64(n)?))
        }
        "FACTDOUBLE" => {
            let n = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as i64;
            if !(-1..=300).contains(&n) {
                return Err(CalcError::Num);
            }
            let mut acc = 1.0f64;
            let mut k = n;
            while k > 1 {
                acc *= k as f64;
                k -= 2;
            }
            Ok(CalcValue::number(acc))
        }
        "GAMMALN" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(lanczos_ln_gamma(x)?))
        }
        "GAMMA" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(lanczos_ln_gamma(x)?.exp()))
        }
        "COMBIN" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let n = args[0].coerce_f64()?.trunc() as i64;
            let k = args[1].coerce_f64()?.trunc() as i64;
            if n < 0 || k < 0 || k > n {
                return Err(CalcError::Num);
            }
            let kk = k.min(n - k) as u64;
            let mut acc = 1.0f64;
            for i in 1..=kk {
                acc = acc * (((n as u64) - kk + i) as f64) / (i as f64);
            }
            Ok(CalcValue::number(acc.round()))
        }
        "COMBINA" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let n = args[0].coerce_f64()?.trunc() as i64;
            let k = args[1].coerce_f64()?.trunc() as i64;
            if n < 0 || k < 0 || (n == 0 && k > 0) {
                return Err(CalcError::Num);
            }
            if k == 0 {
                return Ok(CalcValue::Number(1.0));
            }
            let top = n + k - 1;
            let kk = (k as u64).min((top - k) as u64);
            let mut acc = 1.0f64;
            for i in 1..=kk {
                acc = acc * (((top as u64) - kk + i) as f64) / (i as f64);
            }
            Ok(CalcValue::number(acc.round()))
        }
        "PERMUT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let n = args[0].coerce_f64()?.trunc() as i64;
            let k = args[1].coerce_f64()?.trunc() as i64;
            if n < 0 || k < 0 || k > n {
                return Err(CalcError::Num);
            }
            let mut acc = 1.0f64;
            for i in 0..(k as u64) {
                acc *= ((n as u64) - i) as f64;
            }
            Ok(CalcValue::number(acc))
        }
        "PERMUTATIONA" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let n = args[0].coerce_f64()?.trunc();
            let k = args[1].coerce_f64()?.trunc();
            if n < 0.0 || k < 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(n.powf(k)))
        }
        "MULTINOMIAL" => {
            let nums = collect_numeric_args(args, true)?;
            let mut sum = 0i64;
            let mut denom = 1.0f64;
            for v in nums {
                let iv = v.trunc() as i64;
                if iv < 0 {
                    return Err(CalcError::Num);
                }
                sum += iv;
                denom *= factorial_f64(iv)?;
            }
            Ok(CalcValue::number(factorial_f64(sum)? / denom))
        }
        "SERIESSUM" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let x = args[0].coerce_f64()?;
            let n = args[1].coerce_f64()?;
            let m = args[2].coerce_f64()?;
            let coeffs = collect_numeric_args(&args[3..], true)?;
            let mut sum = 0.0f64;
            for (idx, a) in coeffs.into_iter().enumerate() {
                sum += a * x.powf(n + (idx as f64) * m);
            }
            Ok(CalcValue::number(sum))
        }
        "GCD" => {
            let nums = collect_numeric_args(args, true)?;
            if nums.is_empty() {
                return Err(CalcError::Value);
            }
            let mut g = 0u64;
            for v in nums {
                if v < 0.0 {
                    return Err(CalcError::Num);
                }
                g = gcd_u64(g, v.trunc() as u64);
            }
            Ok(CalcValue::Number(g as f64))
        }
        "LCM" => {
            let nums = collect_numeric_args(args, true)?;
            if nums.is_empty() {
                return Err(CalcError::Value);
            }
            let mut l = 1u64;
            for v in nums {
                if v < 0.0 {
                    return Err(CalcError::Num);
                }
                let iv = v.trunc() as u64;
                if iv == 0 {
                    return Ok(CalcValue::Number(0.0));
                }
                let g = gcd_u64(l, iv);
                l = (l / g).saturating_mul(iv);
            }
            Ok(CalcValue::Number(l as f64))
        }
        "EVEN" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x == 0.0 {
                return Ok(CalcValue::Number(0.0));
            }
            let a = x.abs().ceil() as i64;
            let ev = if a % 2 == 0 { a } else { a + 1 };
            Ok(CalcValue::Number(if x < 0.0 { -ev } else { ev } as f64))
        }
        "ODD" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x == 0.0 {
                return Ok(CalcValue::Number(1.0));
            }
            let a = x.abs().ceil() as i64;
            let od = if a % 2 == 1 { a } else { a + 1 };
            Ok(CalcValue::Number(if x < 0.0 { -od } else { od } as f64))
        }
        "PI" => Ok(CalcValue::Number(PI)),
        "TAU" => Ok(CalcValue::Number(2.0 * PI)),
        "PHI" => Ok(CalcValue::Number((1.0 + 5.0_f64.sqrt()) * 0.5)),
        "DEGREES" => {
            let r = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(r * (180.0 / PI)))
        }
        "RADIANS" => {
            let d = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(d * (PI / 180.0)))
        }
        "SIN" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.sin(),
        )),
        "COS" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.cos(),
        )),
        "TAN" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.tan(),
        )),
        "ASIN" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if !(-1.0..=1.0).contains(&x) {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.asin()))
        }
        "ACOS" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if !(-1.0..=1.0).contains(&x) {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.acos()))
        }
        "ATAN" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.atan(),
        )),
        "ATAN2" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let x = args[0].coerce_f64()?;
            let y = args[1].coerce_f64()?;
            if x == 0.0 && y == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(y.atan2(x)))
        }
        "SINH" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.sinh(),
        )),
        "COSH" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.cosh(),
        )),
        "TANH" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.tanh(),
        )),
        "ASINH" => Ok(CalcValue::number(
            args.first().ok_or(CalcError::Value)?.coerce_f64()?.asinh(),
        )),
        "ACOSH" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x < 1.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.acosh()))
        }
        "ATANH" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x <= -1.0 || x >= 1.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(x.atanh()))
        }
        "COT" => {
            let t = args.first().ok_or(CalcError::Value)?.coerce_f64()?.tan();
            if t == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(1.0 / t))
        }
        "COTH" => {
            let t = args.first().ok_or(CalcError::Value)?.coerce_f64()?.tanh();
            if t == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(1.0 / t))
        }
        "CSC" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?.sin();
            if s == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(1.0 / s))
        }
        "CSCH" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_f64()?.sinh();
            if s == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(1.0 / s))
        }
        "SEC" => {
            let c = args.first().ok_or(CalcError::Value)?.coerce_f64()?.cos();
            if c == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(1.0 / c))
        }
        "SECH" => {
            let c = args.first().ok_or(CalcError::Value)?.coerce_f64()?.cosh();
            Ok(CalcValue::number(1.0 / c))
        }
        "RAND" => {
            let mut z = rng_seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            let u = ((z >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
            Ok(CalcValue::Number(u))
        }
        "RANDBETWEEN" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let lo = args[0].coerce_f64()?.ceil() as i64;
            let hi = args[1].coerce_f64()?.floor() as i64;
            if lo > hi {
                return Err(CalcError::Num);
            }
            let span = (hi - lo + 1) as u64;
            let mut z = rng_seed.wrapping_add(0xD1B5_4A32_D192_ED03);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z ^= z >> 31;
            let pick = lo + ((z % span.max(1)) as i64);
            Ok(CalcValue::Number(pick as f64))
        }
        "ROMAN" => {
            let n = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as i64;
            Ok(CalcValue::Text(int_to_roman(n)?))
        }
        "ARABIC" => {
            let s = args.first().ok_or(CalcError::Value)?.coerce_string()?;
            Ok(CalcValue::Number(roman_to_int(&s)? as f64))
        }
        "BASE" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut num = args[0].coerce_f64()?.trunc() as i64;
            let radix = args[1].coerce_f64()?.trunc() as u32;
            let min_len = args
                .get(2)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0) as usize;
            if num < 0 || !(2..=36).contains(&radix) || min_len > 255 {
                return Err(CalcError::Num);
            }
            const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
            let mut chars = Vec::new();
            if num == 0 {
                chars.push('0');
            } else {
                while num > 0 {
                    chars.push(DIGITS[(num as u32 % radix) as usize] as char);
                    num /= radix as i64;
                }
                chars.reverse();
            }
            let mut out: String = chars.into_iter().collect();
            if out.len() < min_len {
                let pad = "0".repeat(min_len - out.len());
                out = format!("{}{}", pad, out);
            }
            Ok(CalcValue::Text(out))
        }
        "DECIMAL" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let s = args[0].coerce_string()?;
            let radix = args[1].coerce_f64()?.trunc() as u32;
            if !(2..=36).contains(&radix) {
                return Err(CalcError::Num);
            }
            let val = i128::from_str_radix(s.trim(), radix).map_err(|_| CalcError::Num)?;
            Ok(CalcValue::number(val as f64))
        }
        "SUBTOTAL" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let code = (args[0].coerce_f64()?.trunc() as i32) % 100;
            let sub = &args[1..];
            match code {
                1 => eval_math_function("AVERAGE", sub, rng_seed).ok_or(CalcError::Value),
                2 => eval_math_function("COUNT", sub, rng_seed).ok_or(CalcError::Value),
                3 => eval_math_function("COUNTA", sub, rng_seed).ok_or(CalcError::Value),
                4 => eval_math_function("MAX", sub, rng_seed).ok_or(CalcError::Value),
                5 => eval_math_function("MIN", sub, rng_seed).ok_or(CalcError::Value),
                6 => eval_math_function("PRODUCT", sub, rng_seed).ok_or(CalcError::Value),
                9 => eval_math_function("SUM", sub, rng_seed).ok_or(CalcError::Value),
                7 | 8 | 10 | 11 => crate::fn_stats::eval_stats_function(
                    match code {
                        7 => "STDEV.S",
                        8 => "STDEV.P",
                        10 => "VAR.S",
                        _ => "VAR.P",
                    },
                    sub,
                )
                .ok_or(CalcError::Value),
                _ => Err(CalcError::Value),
            }
        }
        _ => Err(CalcError::Name),
    })();

    match res {
        Ok(v) => Some(v),
        Err(CalcError::Name) => None,
        Err(e) => Some(CalcValue::Error(e)),
    }
}
