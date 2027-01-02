#![forbid(unsafe_code)]

use crate::model::{AxisConfig, ChartAxisRole, ChartKind, ChartSeries};

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAxisScale {
    pub min_val: f64,
    pub max_val: f64,
    pub step: f64,
    pub log10_mode: bool,
    pub major_ticks: Vec<f64>,
    pub minor_ticks: Vec<f64>,
}

impl ResolvedAxisScale {
    pub fn normalize(&self, v: f64) -> f64 {
        if !v.is_finite() {
            return 0.0;
        }
        if self.log10_mode {
            let safe_min = self.min_val.max(1e-12).log10();
            let safe_max = self.max_val.max(self.min_val * 10.0).log10();
            let safe_v = v.max(1e-12).log10();
            let span = (safe_max - safe_min).max(1e-9);
            ((safe_v - safe_min) / span).clamp(0.0, 1.0)
        } else {
            let span = (self.max_val - self.min_val).max(1e-12);
            ((v - self.min_val) / span).clamp(0.0, 1.0)
        }
    }

    pub fn baseline_norm(&self) -> f64 {
        if self.log10_mode {
            0.0
        } else if self.min_val <= 0.0 && self.max_val >= 0.0 {
            self.normalize(0.0)
        } else if self.min_val > 0.0 {
            0.0
        } else {
            1.0
        }
    }
}

fn nice_num(range: f64, round: bool) -> f64 {
    if range <= 0.0 || !range.is_finite() {
        return 1.0;
    }
    let exponent = range.log10().floor();
    let base = 10.0f64.powf(exponent);
    let fraction = range / base;
    let nice_fraction = if round {
        if fraction < 1.5 {
            1.0
        } else if fraction < 3.0 {
            2.0
        } else if fraction < 7.0 {
            5.0
        } else {
            10.0
        }
    } else if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice_fraction * base
}

pub fn solve_nice_linear_axis(
    raw_min: f64,
    raw_max: f64,
    target_ticks: usize,
    force_zero_baseline: bool,
    cfg: &AxisConfig,
) -> ResolvedAxisScale {
    let mut lo = if raw_min.is_finite() { raw_min } else { 0.0 };
    let mut hi = if raw_max.is_finite() { raw_max } else { 10.0 };
    if force_zero_baseline {
        if lo > 0.0 {
            lo = 0.0;
        }
        if hi < 0.0 {
            hi = 0.0;
        }
    }
    if let Some(m) = cfg.min_override {
        lo = m;
    }
    if let Some(m) = cfg.max_override {
        hi = m;
    }
    if (hi - lo).abs() < 1e-9 {
        if hi == 0.0 {
            hi = 10.0;
        } else if hi > 0.0 {
            lo = 0.0;
            hi *= 1.2;
        } else {
            hi = 0.0;
            lo *= 1.2;
        }
    }
    if lo > hi {
        std::mem::swap(&mut lo, &mut hi);
    }

    let ticks = target_ticks.clamp(3, 12);
    let range = nice_num(hi - lo, false);
    let step = nice_num(range / ((ticks - 1) as f64), true).max(1e-9);
    let graph_min = if cfg.min_override.is_some() {
        lo
    } else {
        (lo / step).floor() * step
    };
    let graph_max = if cfg.max_override.is_some() {
        hi
    } else {
        (hi / step).ceil() * step
    };

    let mut major_ticks = Vec::new();
    let count = (((graph_max - graph_min) / step).round() as usize).clamp(1, 32);
    for i in 0..=count {
        let t = graph_min + (i as f64) * step;
        major_ticks.push(if t.abs() < step * 1e-9 { 0.0 } else { t });
    }

    let mut minor_ticks = Vec::new();
    if cfg.show_minor_grid && major_ticks.len() >= 2 {
        let half = step * 0.5;
        for i in 0..count {
            minor_ticks.push(graph_min + (i as f64) * step + half);
        }
    }

    ResolvedAxisScale {
        min_val: major_ticks.first().copied().unwrap_or(graph_min),
        max_val: major_ticks.last().copied().unwrap_or(graph_max),
        step,
        log10_mode: false,
        major_ticks,
        minor_ticks,
    }
}

#[cfg(test)]
pub(crate) fn solve_native_4step_axis(
    raw_min: f64,
    raw_max: f64,
    force_zero_baseline: bool,
    cfg: &AxisConfig,
) -> ResolvedAxisScale {
    solve_native_nstep_axis(raw_min, raw_max, 4, force_zero_baseline, cfg)
}

pub(crate) fn solve_native_nstep_axis(
    raw_min: f64,
    raw_max: f64,
    step_count: usize,
    force_zero_baseline: bool,
    cfg: &AxisConfig,
) -> ResolvedAxisScale {
    let mut lo = if raw_min.is_finite() { raw_min } else { 0.0 };
    let mut hi = if raw_max.is_finite() { raw_max } else { 10.0 };
    if force_zero_baseline {
        if lo > 0.0 {
            lo = 0.0;
        }
        if hi < 0.0 {
            hi = 0.0;
        }
    }
    if let Some(m) = cfg.min_override {
        lo = m;
    }
    if let Some(m) = cfg.max_override {
        hi = m;
    }
    if (hi - lo).abs() < 1e-9 {
        return solve_nice_linear_axis(raw_min, raw_max, 5, force_zero_baseline, cfg);
    }
    if lo > hi {
        std::mem::swap(&mut lo, &mut hi);
    }
    let intervals = step_count.clamp(2, 12);
    let span = hi - lo;
    if !span.is_finite() || span <= 1e-9 {
        return solve_nice_linear_axis(raw_min, raw_max, 5, force_zero_baseline, cfg);
    }
    let step = if lo == 0.0 && cfg.min_override.is_none() && cfg.max_override.is_none() && hi > 0.0
    {
        let order = 10.0f64.powf(hi.log10().floor());
        let norm = hi / order;
        let max_quantum = if norm <= 3.0 {
            0.2 * order
        } else if norm <= 6.0 {
            0.5 * order
        } else if norm <= 8.0 {
            1.0 * order
        } else {
            2.0 * order
        };
        let raw_nice_max = (hi / max_quantum).ceil() * max_quantum;
        let nice_max = if raw_nice_max.is_finite() {
            raw_nice_max.max(hi)
        } else {
            hi
        };
        (nice_max / (intervals as f64)).max(1e-9)
    } else if cfg.min_override.is_some() && cfg.max_override.is_some() {
        (span / (intervals as f64)).max(1e-9)
    } else {
        let raw_step = span / (intervals as f64);
        let exp = raw_step.log10().floor();
        let base = 10.0f64.powf(exp);
        let frac = raw_step / base;
        let nice_mult = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]
            .into_iter()
            .find(|&m| m >= frac - 1e-9)
            .unwrap_or(10.0);
        (nice_mult * base).max(1e-9)
    };
    if !step.is_finite() || step <= 0.0 {
        return solve_nice_linear_axis(raw_min, raw_max, 5, force_zero_baseline, cfg);
    }
    let graph_min = if cfg.min_override.is_some() {
        lo
    } else {
        (lo / step).floor() * step
    };
    let count = if cfg.min_override.is_some() && cfg.max_override.is_some() {
        intervals
    } else {
        (((hi - graph_min) / step).ceil() as usize).clamp(1, 16)
    };
    let mut major_ticks = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let t = graph_min + (i as f64) * step;
        major_ticks.push(if t.abs() < step * 1e-9 { 0.0 } else { t });
    }
    let mut minor_ticks = Vec::new();
    if cfg.show_minor_grid && major_ticks.len() >= 2 {
        let half = step * 0.5;
        for i in 0..count {
            minor_ticks.push(graph_min + (i as f64) * step + half);
        }
    }
    ResolvedAxisScale {
        min_val: major_ticks.first().copied().unwrap_or(graph_min),
        max_val: major_ticks
            .last()
            .copied()
            .unwrap_or(graph_min + (count as f64) * step),
        step,
        log10_mode: false,
        major_ticks,
        minor_ticks,
    }
}

pub fn solve_log10_axis(raw_min: f64, raw_max: f64, cfg: &AxisConfig) -> ResolvedAxisScale {
    let mut lo = if raw_min > 0.0 && raw_min.is_finite() {
        raw_min
    } else {
        1.0
    };
    let mut hi = if raw_max > lo && raw_max.is_finite() {
        raw_max
    } else {
        lo * 100.0
    };
    if let Some(m) = cfg.min_override {
        if m > 0.0 {
            lo = m;
        }
    }
    if let Some(m) = cfg.max_override {
        if m > lo {
            hi = m;
        }
    }
    let exp_min = lo.log10().floor() as i32;
    let exp_max = (hi.log10().ceil() as i32)
        .max(exp_min + 1)
        .min(exp_min + 12);
    let mut major_ticks = Vec::new();
    let mut minor_ticks = Vec::new();
    for e in exp_min..=exp_max {
        let decade = 10.0f64.powi(e);
        major_ticks.push(decade);
        if cfg.show_minor_grid && e < exp_max {
            for mult in [2.0, 5.0] {
                minor_ticks.push(decade * mult);
            }
        }
    }
    let min_val = 10.0f64.powi(exp_min);
    let max_val = 10.0f64.powi(exp_max);
    ResolvedAxisScale {
        min_val,
        max_val,
        step: 10.0,
        log10_mode: true,
        major_ticks,
        minor_ticks,
    }
}

pub fn solve_synchronized_dual_y_axes(
    primary_min: f64,
    primary_max: f64,
    primary_cfg: &AxisConfig,
    secondary_min: f64,
    secondary_max: f64,
    secondary_cfg: &AxisConfig,
    target_intervals: usize,
) -> (ResolvedAxisScale, ResolvedAxisScale) {
    let intervals = target_intervals.clamp(4, 8);
    let pri = if primary_cfg.log10_scale {
        solve_log10_axis(primary_min, primary_max, primary_cfg)
    } else {
        solve_fixed_interval_axis(primary_min, primary_max, intervals, primary_cfg)
    };
    let sec = if secondary_cfg.log10_scale {
        solve_log10_axis(secondary_min, secondary_max, secondary_cfg)
    } else {
        solve_fixed_interval_axis(secondary_min, secondary_max, intervals, secondary_cfg)
    };
    (pri, sec)
}

fn solve_fixed_interval_axis(
    raw_min: f64,
    raw_max: f64,
    intervals: usize,
    cfg: &AxisConfig,
) -> ResolvedAxisScale {
    let lo = cfg.min_override.unwrap_or_else(|| raw_min.min(0.0));
    let mut hi = cfg.max_override.unwrap_or_else(|| raw_max.max(0.0));
    if (hi - lo).abs() < 1e-9 {
        hi = lo + (intervals as f64) * 10.0;
    }
    let raw_step = (hi - lo) / (intervals as f64);
    let step = nice_num(raw_step, false).max(1e-9);
    let min_val = if cfg.min_override.is_some() {
        lo
    } else if lo < 0.0 {
        (lo / step).floor() * step
    } else {
        0.0
    };
    let max_val = min_val + (intervals as f64) * step;
    let mut major_ticks = Vec::with_capacity(intervals + 1);
    for i in 0..=intervals {
        let v = min_val + (i as f64) * step;
        major_ticks.push(if v.abs() < step * 1e-9 { 0.0 } else { v });
    }
    let mut minor_ticks = Vec::new();
    if cfg.show_minor_grid && major_ticks.len() >= 2 {
        let half = step * 0.5;
        for i in 0..intervals {
            minor_ticks.push(min_val + (i as f64) * step + half);
        }
    }
    ResolvedAxisScale {
        min_val,
        max_val,
        step,
        log10_mode: false,
        major_ticks,
        minor_ticks,
    }
}

pub fn compute_axis_value_bounds(
    kind: ChartKind,
    series: &[ChartSeries],
    role: ChartAxisRole,
) -> (f64, f64) {
    if matches!(kind, ChartKind::ColumnPercentStacked) && role == ChartAxisRole::PrimaryY {
        return (0.0, 100.0);
    }

    let matching: Vec<&ChartSeries> = series.iter().filter(|s| s.axis_role == role).collect();
    if matching.is_empty() {
        return (0.0, 100.0);
    }

    if matches!(
        kind,
        ChartKind::ColumnStacked | ChartKind::BarStacked | ChartKind::AreaStacked
    ) {
        let max_len = matching.iter().map(|s| s.values.len()).max().unwrap_or(0);
        let mut min_sum = 0.0f64;
        let mut max_sum = 0.0f64;
        for i in 0..max_len {
            let mut pos = 0.0f64;
            let mut neg = 0.0f64;
            for s in &matching {
                let v = s.values.get(i).copied().unwrap_or(0.0);
                if v.is_finite() {
                    if v >= 0.0 {
                        pos += v;
                    } else {
                        neg += v;
                    }
                }
            }
            min_sum = min_sum.min(neg);
            max_sum = max_sum.max(pos);
        }
        return (min_sum, max_sum.max(1.0));
    }

    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for s in matching {
        for &v in &s.values {
            if v.is_finite() {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        (0.0, 100.0)
    } else {
        (lo, hi)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtremaKeepBitset {
    len: usize,
    words: Vec<u64>,
}

impl ExtremaKeepBitset {
    pub fn from_y_series(points: &[(f64, f64)]) -> Self {
        let n = points.len();
        let mut words = vec![0u64; n.div_ceil(64)];
        if n == 0 {
            return Self { len: 0, words };
        }
        set_bit(&mut words, 0);
        set_bit(&mut words, n - 1);

        let mut global_min_idx = 0usize;
        let mut global_max_idx = 0usize;
        for (i, &(_, y)) in points.iter().enumerate() {
            if y < points[global_min_idx].1 {
                global_min_idx = i;
            }
            if y > points[global_max_idx].1 {
                global_max_idx = i;
            }
        }
        set_bit(&mut words, global_min_idx);
        set_bit(&mut words, global_max_idx);

        if n >= 3 {
            let mut sum = 0.0f64;
            let mut sq = 0.0f64;
            for &(_, y) in points {
                sum += y;
                sq += y * y;
            }
            let mean = sum / (n as f64);
            let var = ((sq / (n as f64)) - mean * mean).max(0.0);
            let spike_thresh = var.sqrt() * 2.5;
            if spike_thresh > 1e-9 {
                for i in 1..(n - 1) {
                    let prev = points[i - 1].1;
                    let curr = points[i].1;
                    let next = points[i + 1].1;
                    let is_peak = curr > prev && curr > next && (curr - mean).abs() >= spike_thresh;
                    let is_valley =
                        curr < prev && curr < next && (curr - mean).abs() >= spike_thresh;
                    if is_peak || is_valley {
                        set_bit(&mut words, i);
                    }
                }
            }
        }

        Self { len: n, words }
    }

    #[inline]
    pub fn is_kept(&self, idx: usize) -> bool {
        if idx >= self.len {
            return false;
        }
        (self.words[idx >> 6] & (1u64 << (idx & 63))) != 0
    }

    pub fn count_ones(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }
}

#[inline]
fn set_bit(words: &mut [u64], idx: usize) {
    words[idx >> 6] |= 1u64 << (idx & 63);
}

pub fn decimate_lttb_with_extrema_bitset(
    points: &[(f64, f64)],
    threshold: usize,
) -> (Vec<(f64, f64)>, ExtremaKeepBitset) {
    let keep = ExtremaKeepBitset::from_y_series(points);
    let n = points.len();
    let cap = threshold.max(3);
    if n <= cap {
        return (points.to_vec(), keep);
    }

    let mut selected_mask = vec![0u64; n.div_ceil(64)];
    for (wi, &kw) in keep.words.iter().enumerate() {
        selected_mask[wi] |= kw;
    }

    let every = ((n - 2) as f64) / ((cap - 2) as f64);
    let mut a = 0usize;
    for i in 0..(cap - 2) {
        let avg_range_start = ((((i + 1) as f64) * every).floor() as usize + 1).min(n - 1);
        let avg_range_end = ((((i + 2) as f64) * every).floor() as usize + 1).min(n);
        let avg_len = avg_range_end.saturating_sub(avg_range_start).max(1);

        let mut avg_x = 0.0f64;
        let mut avg_y = 0.0f64;
        for p in &points[avg_range_start..avg_range_end.max(avg_range_start + 1).min(n)] {
            avg_x += p.0;
            avg_y += p.1;
        }
        avg_x /= avg_len as f64;
        avg_y /= avg_len as f64;

        let range_offs = ((((i as f64) * every).floor() as usize) + 1).min(n - 2);
        let range_to = avg_range_start.max(range_offs + 1).min(n - 1);

        let (ax, ay) = points[a];
        let mut max_area = -1.0f64;
        let mut next_a = range_offs;
        for (idx, &(px, py)) in points.iter().enumerate().take(range_to).skip(range_offs) {
            let area = ((ax - avg_x) * (py - ay) - (ax - px) * (avg_y - ay)).abs() * 0.5;
            if area > max_area {
                max_area = area;
                next_a = idx;
            }
        }
        set_bit(&mut selected_mask, next_a);
        a = next_a;
    }

    let total_kept: usize = selected_mask.iter().map(|w| w.count_ones() as usize).sum();
    let mut out = Vec::with_capacity(total_kept);
    for (wi, &word_val) in selected_mask.iter().enumerate() {
        let mut w = word_val;
        while w != 0 {
            let bit = w.trailing_zeros() as usize;
            let idx = (wi << 6) + bit;
            if idx < n {
                out.push(points[idx]);
            }
            w &= w - 1;
        }
    }
    (out, keep)
}

#[cfg(test)]
mod adversarial_axis_tests {
    use super::*;

    #[test]
    fn solve_native_4step_axis_extreme_f64_stays_finite() {
        let cfg = AxisConfig::default();
        for hi in [1.7e308_f64, f64::MAX * 0.99, 1.0e307_f64] {
            let scale = solve_native_4step_axis(0.0, hi, true, &cfg);
            assert!(
                scale.min_val.is_finite(),
                "min_val must be finite for hi={hi}, got {}",
                scale.min_val
            );
            assert!(
                scale.max_val.is_finite(),
                "max_val must be finite for hi={hi}, got {}",
                scale.max_val
            );
            assert!(!scale.major_ticks.is_empty());
            for &t in &scale.major_ticks {
                assert!(t.is_finite(), "tick must be finite for hi={hi}, got {t}");
            }
        }
    }
}
