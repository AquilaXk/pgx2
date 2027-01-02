#![forbid(unsafe_code)]

use crate::model::{CurveInterpolation, ErrorBarSpec, TrendlineKind};
use crate::style_overrides::ErrorBarDirection;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedTrendline {
    pub kind: TrendlineKind,
    pub sampled_points: Vec<(f64, f64)>,
    pub r_squared: Option<f64>,
    pub formula_badge: String,
}

pub fn solve_series_trendline(
    kind: TrendlineKind,
    xs: &[f64],
    ys: &[f64],
    sample_steps: usize,
) -> Option<ComputedTrendline> {
    let n = xs.len().min(ys.len());
    if n < 2 || matches!(kind, TrendlineKind::None) {
        return None;
    }
    let mut pairs = Vec::with_capacity(n);
    for i in 0..n {
        if xs[i].is_finite() && ys[i].is_finite() {
            pairs.push((xs[i], ys[i]));
        }
    }
    if pairs.len() < 2 {
        return None;
    }

    let x_min = pairs
        .iter()
        .map(|p| p.0)
        .fold(f64::INFINITY, |a, b| a.min(b));
    let x_max = pairs
        .iter()
        .map(|p| p.0)
        .fold(f64::NEG_INFINITY, |a, b| a.max(b));
    let steps = sample_steps.clamp(8, 128);

    match kind {
        TrendlineKind::None => None,
        TrendlineKind::LinearOls => {
            let (slope, intercept, r2) = fit_ols_linear(&pairs)?;
            let pts = vec![
                (x_min, slope * x_min + intercept),
                (x_max, slope * x_max + intercept),
            ];
            let sign = if intercept >= 0.0 { "+" } else { "-" };
            let badge = format!(
                "y = {:.2}x {} {:.2} (R²={:.3})",
                slope,
                sign,
                intercept.abs(),
                r2
            );
            Some(ComputedTrendline {
                kind,
                sampled_points: pts,
                r_squared: Some(r2),
                formula_badge: badge,
            })
        }
        TrendlineKind::PolynomialDeg2 => {
            if pairs.len() < 3 {
                return solve_series_trendline(TrendlineKind::LinearOls, xs, ys, sample_steps);
            }
            let (c0, c1, c2, r2) = fit_poly_deg2(&pairs)?;
            let mut pts = Vec::with_capacity(steps + 1);
            for s in 0..=steps {
                let t = (s as f64) / (steps as f64);
                let x = x_min + t * (x_max - x_min);
                let y = c0 + c1 * x + c2 * x * x;
                pts.push((x, y));
            }
            let badge = format!("y = {:.3}x² + {:.2}x + {:.2} (R²={:.3})", c2, c1, c0, r2);
            Some(ComputedTrendline {
                kind,
                sampled_points: pts,
                r_squared: Some(r2),
                formula_badge: badge,
            })
        }
        TrendlineKind::Exponential => {
            let pos_pairs: Vec<(f64, f64)> = pairs
                .iter()
                .filter(|p| p.1 > 1e-12)
                .map(|p| (p.0, p.1.ln()))
                .collect();
            if pos_pairs.len() < 2 {
                return None;
            }
            let (b, ln_a, _) = fit_ols_linear(&pos_pairs)?;
            let a = ln_a.exp();
            let r2 = compute_r2(&pairs, |x| a * (b * x).exp());
            let mut pts = Vec::with_capacity(steps + 1);
            for s in 0..=steps {
                let t = (s as f64) / (steps as f64);
                let x = x_min + t * (x_max - x_min);
                pts.push((x, a * (b * x).exp()));
            }
            Some(ComputedTrendline {
                kind,
                sampled_points: pts,
                r_squared: Some(r2),
                formula_badge: format!("y = {:.2}e^({:.3}x) (R²={:.3})", a, b, r2),
            })
        }
        TrendlineKind::Logarithmic => {
            let log_pairs: Vec<(f64, f64)> = pairs
                .iter()
                .filter(|p| p.0 > 1e-12)
                .map(|p| (p.0.ln(), p.1))
                .collect();
            if log_pairs.len() < 2 {
                return None;
            }
            let (a, b, _) = fit_ols_linear(&log_pairs)?;
            let pos_orig: Vec<(f64, f64)> = pairs.into_iter().filter(|p| p.0 > 1e-12).collect();
            let r2 = compute_r2(&pos_orig, |x| a * x.ln() + b);
            let lo = x_min.max(1e-6);
            let hi = x_max.max(lo + 1e-3);
            let mut pts = Vec::with_capacity(steps + 1);
            for s in 0..=steps {
                let t = (s as f64) / (steps as f64);
                let x = lo + t * (hi - lo);
                pts.push((x, a * x.ln() + b));
            }
            Some(ComputedTrendline {
                kind,
                sampled_points: pts,
                r_squared: Some(r2),
                formula_badge: format!("y = {:.2}ln(x) + {:.2} (R²={:.3})", a, b, r2),
            })
        }
        TrendlineKind::Power => {
            let pow_pairs: Vec<(f64, f64)> = pairs
                .iter()
                .filter(|p| p.0 > 1e-12 && p.1 > 1e-12)
                .map(|p| (p.0.ln(), p.1.ln()))
                .collect();
            if pow_pairs.len() < 2 {
                return None;
            }
            let (b, ln_a, _) = fit_ols_linear(&pow_pairs)?;
            let a = ln_a.exp();
            let valid_orig: Vec<(f64, f64)> = pairs
                .into_iter()
                .filter(|p| p.0 > 1e-12 && p.1 > 1e-12)
                .collect();
            let r2 = compute_r2(&valid_orig, |x| a * x.powf(b));
            let lo = x_min.max(1e-6);
            let hi = x_max.max(lo + 1e-3);
            let mut pts = Vec::with_capacity(steps + 1);
            for s in 0..=steps {
                let t = (s as f64) / (steps as f64);
                let x = lo + t * (hi - lo);
                pts.push((x, a * x.powf(b)));
            }
            Some(ComputedTrendline {
                kind,
                sampled_points: pts,
                r_squared: Some(r2),
                formula_badge: format!("y = {:.2}x^{:.3} (R²={:.3})", a, b, r2),
            })
        }
        TrendlineKind::MovingAverage(window) => {
            let w = window.max(2).min(pairs.len());
            let mut pts = Vec::with_capacity(pairs.len().saturating_sub(w - 1));
            for i in (w - 1)..pairs.len() {
                let mut sum = 0.0f64;
                for &(_, py) in pairs.iter().take(i + 1).skip(i + 1 - w) {
                    sum += py;
                }
                pts.push((pairs[i].0, sum / (w as f64)));
            }
            Some(ComputedTrendline {
                kind,
                sampled_points: pts,
                r_squared: None,
                formula_badge: format!("MA({})", w),
            })
        }
    }
}

fn fit_ols_linear(pairs: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let n = pairs.len() as f64;
    if pairs.len() < 2 {
        return None;
    }
    let mean_x = pairs.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_y = pairs.iter().map(|p| p.1).sum::<f64>() / n;
    let mut s_xx = 0.0f64;
    let mut s_xy = 0.0f64;
    for &(x, y) in pairs {
        let dx = x - mean_x;
        let dy = y - mean_y;
        s_xx += dx * dx;
        s_xy += dx * dy;
    }
    if s_xx.abs() < 1e-15 {
        return None;
    }
    let slope = s_xy / s_xx;
    let intercept = mean_y - slope * mean_x;
    let r2 = compute_r2(pairs, |x| slope * x + intercept);
    Some((slope, intercept, r2))
}

fn fit_poly_deg2(pairs: &[(f64, f64)]) -> Option<(f64, f64, f64, f64)> {
    let mut sx = [0.0f64; 5];
    let mut sy = [0.0f64; 3];
    for &(x, y) in pairs {
        let x2 = x * x;
        let x3 = x2 * x;
        let x4 = x2 * x2;
        sx[0] += 1.0;
        sx[1] += x;
        sx[2] += x2;
        sx[3] += x3;
        sx[4] += x4;
        sy[0] += y;
        sy[1] += x * y;
        sy[2] += x2 * y;
    }
    let mut mat = [
        [sx[0], sx[1], sx[2], sy[0]],
        [sx[1], sx[2], sx[3], sy[1]],
        [sx[2], sx[3], sx[4], sy[2]],
    ];
    for col in 0..3 {
        let mut pivot = col;
        for row in (col + 1)..3 {
            if mat[row][col].abs() > mat[pivot][col].abs() {
                pivot = row;
            }
        }
        if mat[pivot][col].abs() < 1e-14 {
            return None;
        }
        mat.swap(col, pivot);
        let div = mat[col][col];
        for cell in mat[col].iter_mut().skip(col) {
            *cell /= div;
        }
        let piv_row = mat[col];
        for (row_idx, row) in mat.iter_mut().enumerate() {
            if row_idx != col {
                let factor = row[col];
                for (dst, &pv) in row.iter_mut().skip(col).zip(piv_row.iter().skip(col)) {
                    *dst -= factor * pv;
                }
            }
        }
    }
    let c0 = mat[0][3];
    let c1 = mat[1][3];
    let c2 = mat[2][3];
    let r2 = compute_r2(pairs, |x| c0 + c1 * x + c2 * x * x);
    Some((c0, c1, c2, r2))
}

fn compute_r2<F: Fn(f64) -> f64>(pairs: &[(f64, f64)], predict: F) -> f64 {
    if pairs.is_empty() {
        return 0.0;
    }
    let mean_y = pairs.iter().map(|p| p.1).sum::<f64>() / (pairs.len() as f64);
    let mut ss_tot = 0.0f64;
    let mut ss_res = 0.0f64;
    for &(x, y) in pairs {
        let yhat = predict(x);
        ss_tot += (y - mean_y) * (y - mean_y);
        ss_res += (y - yhat) * (y - yhat);
    }
    if ss_tot <= 1e-15 {
        1.0
    } else {
        (1.0 - (ss_res / ss_tot)).clamp(0.0, 1.0)
    }
}

pub fn compute_error_bar_intervals(values: &[f64], spec: ErrorBarSpec) -> Vec<(f64, f64)> {
    compute_error_bar_intervals_extended(values, spec, ErrorBarDirection::Both, &[], &[], false)
}

/// Computes error bar `(low, high)` intervals with support for custom asymmetric arrays,
/// standard error, and positive/negative-only whisker directions.
pub(crate) fn compute_error_bar_intervals_extended(
    values: &[f64],
    spec: ErrorBarSpec,
    direction: ErrorBarDirection,
    custom_neg: &[f64],
    custom_pos: &[f64],
    std_error: bool,
) -> Vec<(f64, f64)> {
    if values.is_empty() {
        return Vec::new();
    }
    let raw_pairs: Vec<(f64, f64)> = if !custom_neg.is_empty() || !custom_pos.is_empty() {
        values
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let neg = custom_neg
                    .get(i)
                    .copied()
                    .filter(|d| d.is_finite())
                    .unwrap_or(0.0)
                    .abs();
                let pos = custom_pos
                    .get(i)
                    .copied()
                    .filter(|d| d.is_finite())
                    .unwrap_or(0.0)
                    .abs();
                (v - neg, v + pos)
            })
            .collect()
    } else if std_error {
        let n = values.len() as f64;
        let mean = values.iter().sum::<f64>() / n;
        let var = values.iter().map(|&v| (v - mean) * (v - mean)).sum::<f64>() / (n - 1.0).max(1.0);
        let se = var.sqrt() / n.sqrt().max(1.0);
        values.iter().map(|&v| (v - se, v + se)).collect()
    } else {
        match spec {
            ErrorBarSpec::None => return Vec::new(),
            ErrorBarSpec::FixedValue(delta) => values
                .iter()
                .map(|&v| (v - delta.abs(), v + delta.abs()))
                .collect(),
            ErrorBarSpec::Percentage(pct) => {
                let ratio = pct.abs() / 100.0;
                values
                    .iter()
                    .map(|&v| {
                        let d = v.abs() * ratio;
                        (v - d, v + d)
                    })
                    .collect()
            }
            ErrorBarSpec::StdDev(mult) => {
                let n = values.len() as f64;
                let mean = values.iter().sum::<f64>() / n;
                let var = values.iter().map(|&v| (v - mean) * (v - mean)).sum::<f64>()
                    / (n - 1.0).max(1.0);
                let delta = var.sqrt() * mult.abs();
                values.iter().map(|&v| (v - delta, v + delta)).collect()
            }
        }
    };

    match direction {
        ErrorBarDirection::Both => raw_pairs,
        ErrorBarDirection::PositiveOnly => raw_pairs
            .into_iter()
            .zip(values.iter().copied())
            .map(|((_, hi), v)| (v, hi))
            .collect(),
        ErrorBarDirection::NegativeOnly => raw_pairs
            .into_iter()
            .zip(values.iter().copied())
            .map(|((lo, _), v)| (lo, v))
            .collect(),
    }
}

/// Formats a trendline display badge respecting optional equation, R-squared, and custom label toggles.
pub(crate) fn format_trendline_badge(
    tr: &ComputedTrendline,
    show_eq: Option<bool>,
    show_r2: Option<bool>,
    custom_label: Option<&str>,
) -> String {
    if show_eq.is_none() && show_r2.is_none() && custom_label.is_none() {
        return tr.formula_badge.clone();
    }
    let mut parts = Vec::new();
    if let Some(lbl) = custom_label {
        let trimmed = lbl.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_string());
        }
    }
    let want_eq = show_eq.unwrap_or(false);
    let want_r2 = show_r2.unwrap_or(false);
    if want_eq {
        let eq_only = tr
            .formula_badge
            .split(" (R²=")
            .next()
            .unwrap_or(&tr.formula_badge);
        if !eq_only.is_empty() {
            parts.push(eq_only.to_string());
        }
    }
    if want_r2 {
        if let Some(r2) = tr.r_squared {
            parts.push(format!("R²={:.3}", r2));
        }
    }
    parts.join(" ")
}

pub fn build_curve_svg_path(pts: &[(f32, f32)], mode: CurveInterpolation) -> String {
    if pts.is_empty() {
        return String::new();
    }
    let mut d = String::with_capacity(pts.len() * 24);
    let _ = write!(d, "M {:.2} {:.2}", pts[0].0, pts[0].1);
    if pts.len() == 1 {
        return d;
    }

    match mode {
        CurveInterpolation::Linear => {
            for &(x, y) in &pts[1..] {
                let _ = write!(d, " L {:.2} {:.2}", x, y);
            }
        }
        CurveInterpolation::StepAfter => {
            for i in 1..pts.len() {
                let _ = write!(
                    d,
                    " L {:.2} {:.2} L {:.2} {:.2}",
                    pts[i].0,
                    pts[i - 1].1,
                    pts[i].0,
                    pts[i].1
                );
            }
        }
        CurveInterpolation::MonotoneCubicHermite => {
            if pts.len() == 2 {
                let _ = write!(d, " L {:.2} {:.2}", pts[1].0, pts[1].1);
                return d;
            }
            let n = pts.len();
            let mut dx = vec![0.0f32; n - 1];
            let mut secants = vec![0.0f32; n - 1];
            for i in 0..(n - 1) {
                let h = (pts[i + 1].0 - pts[i].0).max(1e-4);
                dx[i] = h;
                secants[i] = (pts[i + 1].1 - pts[i].1) / h;
            }
            let mut tangents = vec![0.0f32; n];
            tangents[0] = secants[0];
            tangents[n - 1] = secants[n - 2];
            for i in 1..(n - 1) {
                if secants[i - 1] * secants[i] <= 0.0 {
                    tangents[i] = 0.0;
                } else {
                    tangents[i] = 0.5 * (secants[i - 1] + secants[i]);
                }
            }
            for i in 0..(n - 1) {
                if secants[i].abs() < 1e-6 {
                    tangents[i] = 0.0;
                    tangents[i + 1] = 0.0;
                } else {
                    let alpha = tangents[i] / secants[i];
                    let beta = tangents[i + 1] / secants[i];
                    let hypot = (alpha * alpha + beta * beta).sqrt();
                    if hypot > 3.0 {
                        let tau = 3.0 / hypot;
                        tangents[i] = tau * alpha * secants[i];
                        tangents[i + 1] = tau * beta * secants[i];
                    }
                }
            }
            for i in 0..(n - 1) {
                let h = dx[i] / 3.0;
                let c1x = pts[i].0 + h;
                let c1y = pts[i].1 + tangents[i] * h;
                let c2x = pts[i + 1].0 - h;
                let c2y = pts[i + 1].1 - tangents[i + 1] * h;
                let _ = write!(
                    d,
                    " C {:.2} {:.2}, {:.2} {:.2}, {:.2} {:.2}",
                    c1x,
                    c1y,
                    c2x,
                    c2y,
                    pts[i + 1].0,
                    pts[i + 1].1
                );
            }
        }
    }
    d
}
