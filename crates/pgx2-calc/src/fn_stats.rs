#![forbid(unsafe_code)]

use crate::fn_math::{collect_numeric_args, lanczos_ln_gamma};
use crate::value::{CalcError, CalcValue, CriteriaPredicate};
use std::f64::consts::{PI, SQRT_2};

pub const STATS_FUNCTION_NAMES: &[&str] = &[
    "MEDIAN",
    "MODE",
    "MODE.SNGL",
    "STDEV",
    "STDEV.S",
    "STDEVP",
    "STDEV.P",
    "VAR",
    "VAR.S",
    "VARP",
    "VAR.P",
    "AVEDEV",
    "DEVSQ",
    "GEOMEAN",
    "HARMEAN",
    "KURT",
    "SKEW",
    "SKEW.P",
    "LARGE",
    "SMALL",
    "PERCENTILE",
    "PERCENTILE.INC",
    "PERCENTILE.EXC",
    "QUARTILE",
    "QUARTILE.INC",
    "QUARTILE.EXC",
    "RANK",
    "RANK.EQ",
    "RANK.AVG",
    "PERCENTRANK",
    "PERCENTRANK.INC",
    "CORREL",
    "PEARSON",
    "COVAR",
    "COVARIANCE.P",
    "COVARIANCE.S",
    "SLOPE",
    "INTERCEPT",
    "RSQ",
    "STEYX",
    "FORECAST",
    "FORECAST.LINEAR",
    "STANDARDIZE",
    "FISHER",
    "FISHERINV",
    "NORMDIST",
    "NORM.DIST",
    "NORMSDIST",
    "NORM.S.DIST",
    "NORMSINV",
    "NORM.S.INV",
    "NORMINV",
    "NORM.INV",
    "POISSON",
    "POISSON.DIST",
    "BINOMDIST",
    "BINOM.DIST",
    "EXPONDIST",
    "EXPON.DIST",
    "CONFIDENCE",
    "CONFIDENCE.NORM",
    "TRIMMEAN",
    "COUNTIF",
    "COUNTIFS",
    "SUMIF",
    "SUMIFS",
    "AVERAGEIF",
    "AVERAGEIFS",
    "MAXIFS",
    "MINIFS",
];

pub fn erf_approx(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * ax);
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let y = 1.0 - poly * (-ax * ax).exp();
    sign * y
}

pub fn norm_s_cdf(z: f64) -> f64 {
    0.5 * (1.0 + erf_approx(z / SQRT_2))
}

pub fn norm_s_pdf(z: f64) -> f64 {
    (-0.5 * z * z).exp() / (2.0 * PI).sqrt()
}

pub fn norm_s_inv_acklam(p: f64) -> Result<f64, CalcError> {
    if p <= 0.0 || p >= 1.0 || !p.is_finite() {
        return Err(CalcError::Num);
    }
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        Ok(
            (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
                / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0),
        )
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        Ok(
            (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
                / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0),
        )
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        Ok(
            -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
                / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0),
        )
    }
}

fn flatten_value_cells(v: &CalcValue) -> Result<Vec<CalcValue>, CalcError> {
    match v {
        CalcValue::Error(e) => Err(*e),
        CalcValue::Array(m) => {
            let mut out = Vec::with_capacity(m.values.len());
            m.flatten_scalars(&mut out);
            Ok(out)
        }
        other => Ok(vec![other.clone()]),
    }
}

fn extract_xy_numeric_pairs(
    y_arg: &CalcValue,
    x_arg: &CalcValue,
) -> Result<(Vec<f64>, Vec<f64>), CalcError> {
    let ys_raw = flatten_value_cells(y_arg)?;
    let xs_raw = flatten_value_cells(x_arg)?;
    if ys_raw.len() != xs_raw.len() {
        return Err(CalcError::Na);
    }
    let mut ys = Vec::with_capacity(ys_raw.len());
    let mut xs = Vec::with_capacity(xs_raw.len());
    for (yv, xv) in ys_raw.into_iter().zip(xs_raw) {
        if let CalcValue::Error(e) = yv {
            return Err(e);
        }
        if let CalcValue::Error(e) = xv {
            return Err(e);
        }
        if let (
            CalcValue::Number(yn) | CalcValue::DateSerial(yn),
            CalcValue::Number(xn) | CalcValue::DateSerial(xn),
        ) = (yv, xv)
        {
            ys.push(yn);
            xs.push(xn);
        }
    }
    Ok((ys, xs))
}

fn percentile_inc_sorted(sorted: &[f64], k: f64) -> Result<f64, CalcError> {
    if sorted.is_empty() || !(0.0..=1.0).contains(&k) {
        return Err(CalcError::Num);
    }
    if sorted.len() == 1 {
        return Ok(sorted[0]);
    }
    let pos = k * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    Ok(sorted[lo] + frac * (sorted[hi] - sorted[lo]))
}

fn percentile_exc_sorted(sorted: &[f64], k: f64) -> Result<f64, CalcError> {
    let n = sorted.len();
    if n == 0 {
        return Err(CalcError::Num);
    }
    let min_k = 1.0 / ((n + 1) as f64);
    let max_k = (n as f64) / ((n + 1) as f64);
    if k < min_k || k > max_k {
        return Err(CalcError::Num);
    }
    let pos = k * ((n + 1) as f64) - 1.0;
    let lo = pos.floor() as usize;
    let hi = (pos.ceil() as usize).min(n - 1);
    let frac = pos - (lo as f64);
    Ok(sorted[lo] + frac * (sorted[hi] - sorted[lo]))
}

fn eval_multi_criteria_indices(
    pairs: &[(CalcValue, CalcValue)],
) -> Result<(usize, Vec<usize>), CalcError> {
    if pairs.is_empty() {
        return Err(CalcError::Value);
    }
    let mut cols = Vec::with_capacity(pairs.len());
    let mut preds = Vec::with_capacity(pairs.len());
    let mut target_len = None;

    for (range_v, crit_v) in pairs {
        let cells = flatten_value_cells(range_v)?;
        if let Some(exp) = target_len {
            if cells.len() != exp {
                return Err(CalcError::Value);
            }
        } else {
            target_len = Some(cells.len());
        }
        cols.push(cells);
        preds.push(CriteriaPredicate::compile(crit_v));
    }

    let len = target_len.unwrap_or(0);
    let mut matched = Vec::new();
    for i in 0..len {
        if cols
            .iter()
            .zip(&preds)
            .all(|(col_cells, pred)| pred.matches(&col_cells[i]))
        {
            matched.push(i);
        }
    }
    Ok((len, matched))
}

pub fn eval_stats_function(name: &str, args: &[CalcValue]) -> Option<CalcValue> {
    let res: Result<CalcValue, CalcError> = (|| match name {
        "MEDIAN" => {
            let mut nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Err(CalcError::Num);
            }
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let mid = nums.len() / 2;
            let med = if nums.len() % 2 == 1 {
                nums[mid]
            } else {
                0.5 * (nums[mid - 1] + nums[mid])
            };
            Ok(CalcValue::number(med))
        }
        "MODE" | "MODE.SNGL" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Err(CalcError::Na);
            }
            let mut best_val = nums[0];
            let mut best_cnt = 1usize;
            for (i, &x) in nums.iter().enumerate() {
                let mut cnt = 1usize;
                for &y in nums.iter().skip(i + 1) {
                    if (x - y).abs() < 1e-12 {
                        cnt += 1;
                    }
                }
                if cnt > best_cnt {
                    best_cnt = cnt;
                    best_val = x;
                }
            }
            if best_cnt <= 1 {
                return Err(CalcError::Na);
            }
            Ok(CalcValue::number(best_val))
        }
        "VAR" | "VAR.S" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.len() < 2 {
                return Err(CalcError::DivZero);
            }
            let mean = nums.iter().sum::<f64>() / (nums.len() as f64);
            let ss: f64 = nums.iter().map(|&x| (x - mean) * (x - mean)).sum();
            Ok(CalcValue::number(ss / ((nums.len() - 1) as f64)))
        }
        "VARP" | "VAR.P" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Err(CalcError::DivZero);
            }
            let mean = nums.iter().sum::<f64>() / (nums.len() as f64);
            let ss: f64 = nums.iter().map(|&x| (x - mean) * (x - mean)).sum();
            Ok(CalcValue::number(ss / (nums.len() as f64)))
        }
        "STDEV" | "STDEV.S" => {
            let v = match eval_stats_function("VAR.S", args) {
                Some(CalcValue::Number(n)) => n,
                Some(CalcValue::Error(e)) => return Err(e),
                _ => return Err(CalcError::Value),
            };
            Ok(CalcValue::number(v.sqrt()))
        }
        "STDEVP" | "STDEV.P" => {
            let v = match eval_stats_function("VAR.P", args) {
                Some(CalcValue::Number(n)) => n,
                Some(CalcValue::Error(e)) => return Err(e),
                _ => return Err(CalcError::Value),
            };
            Ok(CalcValue::number(v.sqrt()))
        }
        "AVEDEV" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Err(CalcError::Num);
            }
            let mean = nums.iter().sum::<f64>() / (nums.len() as f64);
            let ad: f64 = nums.iter().map(|&x| (x - mean).abs()).sum();
            Ok(CalcValue::number(ad / (nums.len() as f64)))
        }
        "DEVSQ" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Ok(CalcValue::Number(0.0));
            }
            let mean = nums.iter().sum::<f64>() / (nums.len() as f64);
            let ss: f64 = nums.iter().map(|&x| (x - mean) * (x - mean)).sum();
            Ok(CalcValue::number(ss))
        }
        "GEOMEAN" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Err(CalcError::Num);
            }
            let mut sum_ln = 0.0f64;
            for &x in &nums {
                if x <= 0.0 {
                    return Err(CalcError::Num);
                }
                sum_ln += x.ln();
            }
            Ok(CalcValue::number((sum_ln / (nums.len() as f64)).exp()))
        }
        "HARMEAN" => {
            let nums = collect_numeric_args(args, false)?;
            if nums.is_empty() {
                return Err(CalcError::Num);
            }
            let mut sum_inv = 0.0f64;
            for &x in &nums {
                if x <= 0.0 {
                    return Err(CalcError::Num);
                }
                sum_inv += 1.0 / x;
            }
            Ok(CalcValue::number((nums.len() as f64) / sum_inv))
        }
        "SKEW" => {
            let nums = collect_numeric_args(args, false)?;
            let n = nums.len();
            if n < 3 {
                return Err(CalcError::DivZero);
            }
            let nf = n as f64;
            let mean = nums.iter().sum::<f64>() / nf;
            let var_s = nums.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / (nf - 1.0);
            let s = var_s.sqrt();
            if s == 0.0 {
                return Err(CalcError::DivZero);
            }
            let m3: f64 = nums.iter().map(|&x| ((x - mean) / s).powi(3)).sum();
            Ok(CalcValue::number((nf / ((nf - 1.0) * (nf - 2.0))) * m3))
        }
        "SKEW.P" => {
            let nums = collect_numeric_args(args, false)?;
            let n = nums.len();
            if n < 3 {
                return Err(CalcError::DivZero);
            }
            let nf = n as f64;
            let mean = nums.iter().sum::<f64>() / nf;
            let s = (nums.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / nf).sqrt();
            if s == 0.0 {
                return Err(CalcError::DivZero);
            }
            let m3: f64 = nums.iter().map(|&x| ((x - mean) / s).powi(3)).sum::<f64>() / nf;
            Ok(CalcValue::number(m3))
        }
        "KURT" => {
            let nums = collect_numeric_args(args, false)?;
            let n = nums.len();
            if n < 4 {
                return Err(CalcError::DivZero);
            }
            let nf = n as f64;
            let mean = nums.iter().sum::<f64>() / nf;
            let s = (nums.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / (nf - 1.0)).sqrt();
            if s == 0.0 {
                return Err(CalcError::DivZero);
            }
            let m4: f64 = nums.iter().map(|&x| ((x - mean) / s).powi(4)).sum();
            let c1 = (nf * (nf + 1.0)) / ((nf - 1.0) * (nf - 2.0) * (nf - 3.0));
            let c2 = (3.0 * (nf - 1.0).powi(2)) / ((nf - 2.0) * (nf - 3.0));
            Ok(CalcValue::number(c1 * m4 - c2))
        }
        "LARGE" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            let k = args[1].coerce_f64()?.trunc() as isize;
            if k < 1 || (k as usize) > nums.len() {
                return Err(CalcError::Num);
            }
            nums.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            Ok(CalcValue::number(nums[(k as usize) - 1]))
        }
        "SMALL" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            let k = args[1].coerce_f64()?.trunc() as isize;
            if k < 1 || (k as usize) > nums.len() {
                return Err(CalcError::Num);
            }
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            Ok(CalcValue::number(nums[(k as usize) - 1]))
        }
        "PERCENTILE" | "PERCENTILE.INC" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let k = args[1].coerce_f64()?;
            Ok(CalcValue::number(percentile_inc_sorted(&nums, k)?))
        }
        "PERCENTILE.EXC" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let k = args[1].coerce_f64()?;
            Ok(CalcValue::number(percentile_exc_sorted(&nums, k)?))
        }
        "QUARTILE" | "QUARTILE.INC" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let q = args[1].coerce_f64()?.trunc() as i32;
            if !(0..=4).contains(&q) {
                return Err(CalcError::Num);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            Ok(CalcValue::number(percentile_inc_sorted(
                &nums,
                (q as f64) * 0.25,
            )?))
        }
        "QUARTILE.EXC" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let q = args[1].coerce_f64()?.trunc() as i32;
            if !(1..=3).contains(&q) {
                return Err(CalcError::Num);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            Ok(CalcValue::number(percentile_exc_sorted(
                &nums,
                (q as f64) * 0.25,
            )?))
        }
        "RANK" | "RANK.EQ" | "RANK.AVG" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let target = args[0].coerce_f64()?;
            let nums = collect_numeric_args(&args[1..2], false)?;
            let ascending = args
                .get(2)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                != 0.0;
            let mut preceding = 0usize;
            let mut ties = 0usize;
            for &x in &nums {
                if (x - target).abs() < 1e-12 {
                    ties += 1;
                } else if (!ascending && x > target) || (ascending && x < target) {
                    preceding += 1;
                }
            }
            if ties == 0 {
                return Err(CalcError::Na);
            }
            if name == "RANK.AVG" {
                let avg_rank = (preceding as f64) + 1.0 + ((ties - 1) as f64) * 0.5;
                Ok(CalcValue::number(avg_rank))
            } else {
                Ok(CalcValue::Number((preceding + 1) as f64))
            }
        }
        "PERCENTRANK" | "PERCENTRANK.INC" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            if nums.is_empty() {
                return Err(CalcError::Num);
            }
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let x = args[1].coerce_f64()?;
            let sig = args
                .get(2)
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(3.0)
                .trunc() as i32;
            if sig < 1 || x < nums[0] || x > nums[nums.len() - 1] {
                return Err(CalcError::Na);
            }
            if nums.len() == 1 {
                return Ok(CalcValue::Number(1.0));
            }
            let mut rank_pos = 0.0f64;
            for i in 0..(nums.len() - 1) {
                if (x - nums[i]).abs() < 1e-12 {
                    rank_pos = i as f64;
                    break;
                }
                if x >= nums[i] && x <= nums[i + 1] {
                    let span = (nums[i + 1] - nums[i]).max(1e-15);
                    rank_pos = (i as f64) + (x - nums[i]) / span;
                    break;
                }
            }
            let pr = rank_pos / ((nums.len() - 1) as f64);
            let mult = 10.0f64.powi(sig.min(12));
            Ok(CalcValue::number((pr * mult).trunc() / mult))
        }
        "CORREL" | "PEARSON" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (ys, xs) = extract_xy_numeric_pairs(&args[0], &args[1])?;
            if ys.len() < 2 {
                return Err(CalcError::DivZero);
            }
            let n = ys.len() as f64;
            let mx = xs.iter().sum::<f64>() / n;
            let my = ys.iter().sum::<f64>() / n;
            let mut cov = 0.0;
            let mut vx = 0.0;
            let mut vy = 0.0;
            for (&y, &x) in ys.iter().zip(&xs) {
                let dx = x - mx;
                let dy = y - my;
                cov += dx * dy;
                vx += dx * dx;
                vy += dy * dy;
            }
            let denom = (vx * vy).sqrt();
            if denom == 0.0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(cov / denom))
        }
        "COVAR" | "COVARIANCE.P" | "COVARIANCE.S" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (ys, xs) = extract_xy_numeric_pairs(&args[0], &args[1])?;
            let min_n = if name == "COVARIANCE.S" { 2 } else { 1 };
            if ys.len() < min_n {
                return Err(CalcError::DivZero);
            }
            let n = ys.len() as f64;
            let mx = xs.iter().sum::<f64>() / n;
            let my = ys.iter().sum::<f64>() / n;
            let sum_prod: f64 = ys.iter().zip(&xs).map(|(&y, &x)| (x - mx) * (y - my)).sum();
            let denom = if name == "COVARIANCE.S" { n - 1.0 } else { n };
            Ok(CalcValue::number(sum_prod / denom))
        }
        "SLOPE" | "INTERCEPT" | "RSQ" | "STEYX" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (ys, xs) = extract_xy_numeric_pairs(&args[0], &args[1])?;
            if ys.len() < 2 {
                return Err(CalcError::DivZero);
            }
            let n = ys.len() as f64;
            let mx = xs.iter().sum::<f64>() / n;
            let my = ys.iter().sum::<f64>() / n;
            let mut sxx = 0.0;
            let mut syy = 0.0;
            let mut sxy = 0.0;
            for (&y, &x) in ys.iter().zip(&xs) {
                let dx = x - mx;
                let dy = y - my;
                sxx += dx * dx;
                syy += dy * dy;
                sxy += dx * dy;
            }
            if sxx == 0.0 {
                return Err(CalcError::DivZero);
            }
            let slope = sxy / sxx;
            let intercept = my - slope * mx;
            match name {
                "SLOPE" => Ok(CalcValue::number(slope)),
                "INTERCEPT" => Ok(CalcValue::number(intercept)),
                "RSQ" => {
                    if syy == 0.0 {
                        return Err(CalcError::DivZero);
                    }
                    let r = sxy / (sxx * syy).sqrt();
                    Ok(CalcValue::number(r * r))
                }
                _ => {
                    if ys.len() < 3 {
                        return Err(CalcError::DivZero);
                    }
                    let sse = (syy - (sxy * sxy) / sxx).max(0.0);
                    Ok(CalcValue::number((sse / (n - 2.0)).sqrt()))
                }
            }
        }
        "FORECAST" | "FORECAST.LINEAR" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let x_pred = args[0].coerce_f64()?;
            let slope = match eval_stats_function("SLOPE", &args[1..3]) {
                Some(CalcValue::Number(v)) => v,
                Some(CalcValue::Error(e)) => return Err(e),
                _ => return Err(CalcError::Value),
            };
            let intercept = match eval_stats_function("INTERCEPT", &args[1..3]) {
                Some(CalcValue::Number(v)) => v,
                Some(CalcValue::Error(e)) => return Err(e),
                _ => return Err(CalcError::Value),
            };
            Ok(CalcValue::number(intercept + slope * x_pred))
        }
        "STANDARDIZE" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let x = args[0].coerce_f64()?;
            let mean = args[1].coerce_f64()?;
            let sd = args[2].coerce_f64()?;
            if sd <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number((x - mean) / sd))
        }
        "FISHER" => {
            let x = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            if x <= -1.0 || x >= 1.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(0.5 * ((1.0 + x) / (1.0 - x)).ln()))
        }
        "FISHERINV" => {
            let y = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let e2y = (2.0 * y).exp();
            Ok(CalcValue::number((e2y - 1.0) / (e2y + 1.0)))
        }
        "NORMSDIST" | "NORM.S.DIST" => {
            let z = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            let cum = args
                .get(1)
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(true);
            Ok(CalcValue::number(if cum {
                norm_s_cdf(z)
            } else {
                norm_s_pdf(z)
            }))
        }
        "NORMDIST" | "NORM.DIST" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let x = args[0].coerce_f64()?;
            let mean = args[1].coerce_f64()?;
            let sd = args[2].coerce_f64()?;
            let cum = args[3].coerce_bool()?;
            if sd <= 0.0 {
                return Err(CalcError::Num);
            }
            let z = (x - mean) / sd;
            Ok(CalcValue::number(if cum {
                norm_s_cdf(z)
            } else {
                norm_s_pdf(z) / sd
            }))
        }
        "NORMSINV" | "NORM.S.INV" => {
            let p = args.first().ok_or(CalcError::Value)?.coerce_f64()?;
            Ok(CalcValue::number(norm_s_inv_acklam(p)?))
        }
        "NORMINV" | "NORM.INV" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let p = args[0].coerce_f64()?;
            let mean = args[1].coerce_f64()?;
            let sd = args[2].coerce_f64()?;
            if sd <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(mean + sd * norm_s_inv_acklam(p)?))
        }
        "POISSON" | "POISSON.DIST" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let k = args[0].coerce_f64()?.trunc() as i64;
            let mean = args[1].coerce_f64()?;
            let cum = args[2].coerce_bool()?;
            if k < 0 || mean < 0.0 {
                return Err(CalcError::Num);
            }
            if mean == 0.0 {
                return Ok(CalcValue::Number(if k == 0 || cum { 1.0 } else { 0.0 }));
            }
            let pmf = |i: i64| -> Result<f64, CalcError> {
                let ln_p = (i as f64) * mean.ln() - mean - lanczos_ln_gamma((i + 1) as f64)?;
                Ok(ln_p.exp())
            };
            if cum {
                let mut acc = 0.0;
                for i in 0..=k {
                    acc += pmf(i)?;
                }
                Ok(CalcValue::number(acc))
            } else {
                Ok(CalcValue::number(pmf(k)?))
            }
        }
        "BINOMDIST" | "BINOM.DIST" => {
            if args.len() < 4 {
                return Err(CalcError::Value);
            }
            let s = args[0].coerce_f64()?.trunc() as i64;
            let n = args[1].coerce_f64()?.trunc() as i64;
            let p = args[2].coerce_f64()?;
            let cum = args[3].coerce_bool()?;
            if s < 0 || n < 0 || s > n || !(0.0..=1.0).contains(&p) {
                return Err(CalcError::Num);
            }
            let pmf = |k: i64| -> Result<f64, CalcError> {
                if p == 0.0 {
                    return Ok(if k == 0 { 1.0 } else { 0.0 });
                }
                if p == 1.0 {
                    return Ok(if k == n { 1.0 } else { 0.0 });
                }
                let ln_c = lanczos_ln_gamma((n + 1) as f64)?
                    - lanczos_ln_gamma((k + 1) as f64)?
                    - lanczos_ln_gamma((n - k + 1) as f64)?;
                Ok((ln_c + (k as f64) * p.ln() + ((n - k) as f64) * (1.0 - p).ln()).exp())
            };
            if cum {
                let mut acc = 0.0;
                for k in 0..=s {
                    acc += pmf(k)?;
                }
                Ok(CalcValue::number(acc))
            } else {
                Ok(CalcValue::number(pmf(s)?))
            }
        }
        "EXPONDIST" | "EXPON.DIST" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let x = args[0].coerce_f64()?;
            let lambda = args[1].coerce_f64()?;
            let cum = args[2].coerce_bool()?;
            if x < 0.0 || lambda <= 0.0 {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(if cum {
                1.0 - (-lambda * x).exp()
            } else {
                lambda * (-lambda * x).exp()
            }))
        }
        "CONFIDENCE" | "CONFIDENCE.NORM" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let alpha = args[0].coerce_f64()?;
            let sd = args[1].coerce_f64()?;
            let size = args[2].coerce_f64()?.trunc();
            if alpha <= 0.0 || alpha >= 1.0 || sd <= 0.0 || size < 1.0 {
                return Err(CalcError::Num);
            }
            let z = norm_s_inv_acklam(1.0 - alpha * 0.5)?;
            Ok(CalcValue::number(z * sd / size.sqrt()))
        }
        "TRIMMEAN" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mut nums = collect_numeric_args(&args[..1], false)?;
            let pct = args[1].coerce_f64()?;
            if nums.is_empty() || !(0.0..1.0).contains(&pct) {
                return Err(CalcError::Num);
            }
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let cut_each = (((nums.len() as f64) * pct).floor() as usize) / 2;
            let slice = &nums[cut_each..(nums.len() - cut_each)];
            if slice.is_empty() {
                return Err(CalcError::Num);
            }
            Ok(CalcValue::number(
                slice.iter().sum::<f64>() / (slice.len() as f64),
            ))
        }
        "COUNTIF" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (_, matched) = eval_multi_criteria_indices(&[(args[0].clone(), args[1].clone())])?;
            Ok(CalcValue::Number(matched.len() as f64))
        }
        "COUNTIFS" => {
            if args.len() < 2 || !args.len().is_multiple_of(2) {
                return Err(CalcError::Value);
            }
            let mut pairs = Vec::with_capacity(args.len() / 2);
            for chunk in args.as_chunks::<2>().0 {
                pairs.push((chunk[0].clone(), chunk[1].clone()));
            }
            let (_, matched) = eval_multi_criteria_indices(&pairs)?;
            Ok(CalcValue::Number(matched.len() as f64))
        }
        "SUMIF" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (_, matched) = eval_multi_criteria_indices(&[(args[0].clone(), args[1].clone())])?;
            let sum_cells = flatten_value_cells(args.get(2).unwrap_or(&args[0]))?;
            let mut acc = 0.0f64;
            for idx in matched {
                match sum_cells.get(idx) {
                    Some(CalcValue::Number(n) | CalcValue::DateSerial(n)) => acc += *n,
                    Some(CalcValue::Error(e)) => return Err(*e),
                    _ => {}
                }
            }
            Ok(CalcValue::number(acc))
        }
        "SUMIFS" => {
            if args.len() < 3 || args.len().is_multiple_of(2) {
                return Err(CalcError::Value);
            }
            let sum_cells = flatten_value_cells(&args[0])?;
            let mut pairs = Vec::with_capacity((args.len() - 1) / 2);
            for chunk in args[1..].as_chunks::<2>().0 {
                pairs.push((chunk[0].clone(), chunk[1].clone()));
            }
            let (crit_len, matched) = eval_multi_criteria_indices(&pairs)?;
            if sum_cells.len() != crit_len {
                return Err(CalcError::Value);
            }
            let mut acc = 0.0f64;
            for idx in matched {
                match sum_cells.get(idx) {
                    Some(CalcValue::Number(n) | CalcValue::DateSerial(n)) => acc += *n,
                    Some(CalcValue::Error(e)) => return Err(*e),
                    _ => {}
                }
            }
            Ok(CalcValue::number(acc))
        }
        "AVERAGEIF" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let (_, matched) = eval_multi_criteria_indices(&[(args[0].clone(), args[1].clone())])?;
            let avg_cells = flatten_value_cells(args.get(2).unwrap_or(&args[0]))?;
            let mut acc = 0.0f64;
            let mut cnt = 0usize;
            for idx in matched {
                match avg_cells.get(idx) {
                    Some(CalcValue::Number(n) | CalcValue::DateSerial(n)) => {
                        acc += *n;
                        cnt += 1;
                    }
                    Some(CalcValue::Error(e)) => return Err(*e),
                    _ => {}
                }
            }
            if cnt == 0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(acc / (cnt as f64)))
        }
        "AVERAGEIFS" => {
            if args.len() < 3 || args.len().is_multiple_of(2) {
                return Err(CalcError::Value);
            }
            let avg_cells = flatten_value_cells(&args[0])?;
            let mut pairs = Vec::with_capacity((args.len() - 1) / 2);
            for chunk in args[1..].as_chunks::<2>().0 {
                pairs.push((chunk[0].clone(), chunk[1].clone()));
            }
            let (crit_len, matched) = eval_multi_criteria_indices(&pairs)?;
            if avg_cells.len() != crit_len {
                return Err(CalcError::Value);
            }
            let mut acc = 0.0f64;
            let mut cnt = 0usize;
            for idx in matched {
                match avg_cells.get(idx) {
                    Some(CalcValue::Number(n) | CalcValue::DateSerial(n)) => {
                        acc += *n;
                        cnt += 1;
                    }
                    Some(CalcValue::Error(e)) => return Err(*e),
                    _ => {}
                }
            }
            if cnt == 0 {
                return Err(CalcError::DivZero);
            }
            Ok(CalcValue::number(acc / (cnt as f64)))
        }
        "MAXIFS" | "MINIFS" => {
            if args.len() < 3 || args.len().is_multiple_of(2) {
                return Err(CalcError::Value);
            }
            let target_cells = flatten_value_cells(&args[0])?;
            let mut pairs = Vec::with_capacity((args.len() - 1) / 2);
            for chunk in args[1..].as_chunks::<2>().0 {
                pairs.push((chunk[0].clone(), chunk[1].clone()));
            }
            let (crit_len, matched) = eval_multi_criteria_indices(&pairs)?;
            if target_cells.len() != crit_len {
                return Err(CalcError::Value);
            }
            let is_max = name == "MAXIFS";
            let mut best: Option<f64> = None;
            for idx in matched {
                match target_cells.get(idx) {
                    Some(CalcValue::Number(n) | CalcValue::DateSerial(n)) => {
                        best = Some(match best {
                            Some(cur) => {
                                if is_max {
                                    cur.max(*n)
                                } else {
                                    cur.min(*n)
                                }
                            }
                            None => *n,
                        });
                    }
                    Some(CalcValue::Error(e)) => return Err(*e),
                    _ => {}
                }
            }
            Ok(CalcValue::number(best.unwrap_or(0.0)))
        }
        _ => Err(CalcError::Name),
    })();

    match res {
        Ok(v) => Some(v),
        Err(CalcError::Name) => None,
        Err(e) => Some(CalcValue::Error(e)),
    }
}
