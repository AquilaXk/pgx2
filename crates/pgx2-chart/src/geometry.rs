#![forbid(unsafe_code)]

use crate::model::{
    ChartAxisRole, ChartDigest64, ChartKind, ChartSeries, ChartSpec, ComboSeriesGlyph,
    CurveInterpolation, LegendPlacement, MarkerSymbol,
};
use crate::scale_ticks::{
    compute_axis_value_bounds, decimate_lttb_with_extrema_bitset, solve_log10_axis,
    solve_native_nstep_axis, solve_nice_linear_axis, solve_synchronized_dual_y_axes,
    ResolvedAxisScale,
};
use crate::stats_trend::{
    build_curve_svg_path, compute_error_bar_intervals_extended, format_trendline_badge,
    solve_series_trendline,
};
use crate::style_overrides::{
    ChartStrokeStyle, ChartStyleOverrides, ErrorBarDirection, ReferenceLinePrimitive,
    StyledChartLayoutPlan, TschNumberFormat,
};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartBoxF32 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl ChartBoxF32 {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.x < other.x + other.w
            && self.x + self.w > other.x
            && self.y < other.y + other.h
            && self.y + self.h > other.y
    }
}

fn nudge_candidates(ax: f32, ay: f32, w: f32, h: f32) -> [ChartBoxF32; 6] {
    [
        ChartBoxF32::new(ax - w * 0.5, ay - h - 4.0, w, h),
        ChartBoxF32::new(ax - w * 0.5, ay + 4.0, w, h),
        ChartBoxF32::new(ax + 5.0, ay - h * 0.5, w, h),
        ChartBoxF32::new(ax - w - 5.0, ay - h * 0.5, w, h),
        ChartBoxF32::new(ax - w * 0.5, ay - h - 12.0, w, h),
        ChartBoxF32::new(ax - w * 0.5, ay + 12.0, w, h),
    ]
}

#[derive(Debug, Clone)]
pub struct LabelOccupancyBitGrid {
    cell_size_pt: f32,
    cols: usize,
    rows: usize,
    words_per_row: usize,
    words: Vec<u64>,
}

impl LabelOccupancyBitGrid {
    pub fn new(width_pt: f32, height_pt: f32, cell_size_pt: f32) -> Self {
        let cell = cell_size_pt.max(1.0);
        let cols = ((width_pt.max(cell) / cell).ceil() as usize).clamp(1, 2048);
        let rows = ((height_pt.max(cell) / cell).ceil() as usize).clamp(1, 2048);
        let words_per_row = cols.div_ceil(64);
        Self {
            cell_size_pt: cell,
            cols,
            rows,
            words_per_row,
            words: vec![0u64; rows * words_per_row],
        }
    }

    fn span_to_grid(&self, rect: ChartBoxF32) -> Option<(usize, usize, usize, usize)> {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return None;
        }
        let x0 = (rect.x / self.cell_size_pt).floor() as isize;
        let y0 = (rect.y / self.cell_size_pt).floor() as isize;
        let x1 = ((rect.x + rect.w) / self.cell_size_pt).ceil() as isize;
        let y1 = ((rect.y + rect.h) / self.cell_size_pt).ceil() as isize;
        if x0 < 0 || y0 < 0 || (x1 as usize) > self.cols || (y1 as usize) > self.rows {
            return None;
        }
        let c0 = x0 as usize;
        let c1 = (x1 as usize).max(c0 + 1).min(self.cols);
        let r0 = y0 as usize;
        let r1 = (y1 as usize).max(r0 + 1).min(self.rows);
        Some((c0, c1, r0, r1))
    }

    pub fn is_rect_free(&self, rect: ChartBoxF32) -> bool {
        let Some((c0, c1, r0, r1)) = self.span_to_grid(rect) else {
            return false;
        };
        let w_start = c0 >> 6;
        let w_end = (c1 - 1) >> 6;
        for r in r0..r1 {
            let row_base = r * self.words_per_row;
            for wi in w_start..=w_end {
                let mask = word_bit_span_mask(wi, c0, c1);
                if (self.words[row_base + wi] & mask) != 0 {
                    return false;
                }
            }
        }
        true
    }

    pub fn mark_rect(&mut self, rect: ChartBoxF32) {
        let Some((c0, c1, r0, r1)) = self.span_to_grid(rect) else {
            return;
        };
        let w_start = c0 >> 6;
        let w_end = (c1 - 1) >> 6;
        for r in r0..r1 {
            let row_base = r * self.words_per_row;
            for wi in w_start..=w_end {
                let mask = word_bit_span_mask(wi, c0, c1);
                self.words[row_base + wi] |= mask;
            }
        }
    }

    pub fn try_place_nudged(
        &mut self,
        anchor_x: f32,
        anchor_y: f32,
        w: f32,
        h: f32,
    ) -> Option<ChartBoxF32> {
        for cand in nudge_candidates(anchor_x, anchor_y, w, h) {
            if self.is_rect_free(cand) {
                self.mark_rect(cand);
                return Some(cand);
            }
        }
        None
    }

    pub fn occupied_cell_count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }
}

#[inline]
fn word_bit_span_mask(word_idx: usize, c0: usize, c1: usize) -> u64 {
    let base = word_idx << 6;
    let lo = c0.saturating_sub(base).min(64);
    let hi = c1.saturating_sub(base).min(64);
    if lo >= hi {
        return 0;
    }
    let width = hi - lo;
    if width >= 64 {
        u64::MAX
    } else {
        ((1u64 << width) - 1) << lo
    }
}

pub fn naive_pairwise_place_labels(
    width_pt: f32,
    height_pt: f32,
    anchors: &[(f32, f32, f32, f32)],
) -> Vec<ChartBoxF32> {
    let mut placed: Vec<ChartBoxF32> = Vec::with_capacity(anchors.len());
    for &(ax, ay, w, h) in anchors {
        for cand in nudge_candidates(ax, ay, w, h) {
            if cand.x >= 0.0
                && cand.y >= 0.0
                && cand.x + cand.w <= width_pt
                && cand.y + cand.h <= height_pt
                && !placed.iter().any(|p| p.intersects(&cand))
            {
                placed.push(cand);
                break;
            }
        }
    }
    placed
}

#[derive(Debug, Clone)]
pub struct BarPrimitive {
    pub series_idx: usize,
    pub category_idx: usize,
    pub rect: ChartBoxF32,
    pub color_rgba: u32,
    pub value: f64,
}

#[derive(Debug, Clone)]
pub struct PointMarkerPrimitive {
    pub x: f32,
    pub y: f32,
    pub radius_pt: f32,
    pub symbol: MarkerSymbol,
    pub color_rgba: u32,
    pub fill_alpha: f32,
}

#[derive(Debug, Clone)]
pub struct LineAreaPrimitive {
    pub series_idx: usize,
    pub stroke_path_d: String,
    pub area_fill_path_d: Option<String>,
    pub color_rgba: u32,
    pub stroke_width_pt: f32,
    pub dashed: bool,
    pub markers: Vec<PointMarkerPrimitive>,
}

#[derive(Debug, Clone)]
pub struct PieWedgePrimitive {
    pub slice_idx: usize,
    pub label: String,
    pub value: f64,
    pub percentage: f64,
    pub path_d: String,
    pub color_rgba: u32,
    pub leader_start: (f32, f32),
    pub leader_elbow: (f32, f32),
}

#[derive(Debug, Clone)]
pub struct RadarWebPrimitive {
    pub center: (f32, f32),
    pub radius_pt: f32,
    pub ring_polygons: Vec<Vec<(f32, f32)>>,
    pub spokes: Vec<((f32, f32), String)>,
}

#[derive(Debug, Clone)]
pub struct ErrorWhiskerPrimitive {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub horizontal: bool,
    pub color_rgba: u32,
}

#[derive(Debug, Clone)]
pub struct PlacedTextLabel {
    pub box_rect: ChartBoxF32,
    pub text: String,
    pub color_rgba: u32,
    pub font_size_pt: f32,
    pub bold: bool,
}

#[derive(Debug, Clone)]
pub struct LegendItemPrimitive {
    pub swatch_rect: ChartBoxF32,
    pub label_pos: (f32, f32),
    pub text: String,
    pub color_rgba: u32,
}

#[derive(Debug, Clone)]
pub struct GridTickLine {
    pub pos_pt: f32,
    pub label: String,
    pub is_zero_axis: bool,
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ChartLayoutPlan {
    pub digest: ChartDigest64,
    pub kind: ChartKind,
    pub width_pt: f32,
    pub height_pt: f32,
    pub title: String,
    pub subtitle: String,
    pub plot_box: ChartBoxF32,
    pub primary_y_ticks: Vec<GridTickLine>,
    pub secondary_y_ticks: Vec<GridTickLine>,
    pub x_ticks: Vec<GridTickLine>,
    pub primary_y_title: String,
    pub secondary_y_title: String,
    pub x_axis_title: String,
    pub bars: Vec<BarPrimitive>,
    pub lines_and_areas: Vec<LineAreaPrimitive>,
    pub trendlines: Vec<(LineAreaPrimitive, String)>,
    pub pie_wedges: Vec<PieWedgePrimitive>,
    pub radar_web: Option<RadarWebPrimitive>,
    pub whiskers: Vec<ErrorWhiskerPrimitive>,
    pub data_labels: Vec<PlacedTextLabel>,
    pub legend_items: Vec<LegendItemPrimitive>,
    pub decimated_points_saved: usize,
    pub culls_avoided_by_nudge: usize,
}

fn is_native_tsch_overrides(overrides: Option<&ChartStyleOverrides>) -> bool {
    overrides
        .and_then(|ov| ov.border_stroke.as_ref())
        .is_some_and(|st| st.width_pt == 0.0 && st.color_rgba == 0)
}

fn init_chart_plan(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    digest: ChartDigest64,
    has_secondary: bool,
    extra_pad_bottom: f32,
) -> (ChartLayoutPlan, LabelOccupancyBitGrid, Option<ChartBoxF32>) {
    let w = spec.width_pt.max(120.0);
    let h = spec.height_pt.max(90.0);
    let is_native_tsch = is_native_tsch_overrides(overrides);
    let center_donut_title =
        spec.kind == ChartKind::Donut && overrides.is_some_and(|ov| ov.donut_place_title_at_center);
    let top_title_h = if !spec.title.is_empty() && !center_donut_title {
        if !spec.subtitle.is_empty() {
            36.0
        } else {
            24.0
        }
    } else {
        10.0
    };

    let leg_fs = overrides
        .and_then(|ov| ov.legend_font_size_pt)
        .unwrap_or(8.2);
    let leg_row_h = (leg_fs * 1.45).clamp(12.0, 18.0);
    let horiz_rows = if matches!(spec.legend, LegendPlacement::Top | LegendPlacement::Bottom) {
        estimate_horizontal_legend_rows(spec, overrides, w, leg_fs)
    } else {
        1
    };
    let extra_leg_h = if horiz_rows > 1 {
        ((horiz_rows - 1) as f32 * leg_row_h).min((h * 0.35).max(0.0))
    } else {
        0.0
    };

    let (leg_top, leg_bottom, leg_left, leg_right) = match spec.legend {
        LegendPlacement::Top => (20.0 + extra_leg_h, 0.0, 0.0, 0.0),
        LegendPlacement::Bottom => (0.0, 22.0 + extra_leg_h, 0.0, 0.0),
        LegendPlacement::Left => (0.0, 0.0, 82.0, 0.0),
        LegendPlacement::Right => (0.0, 0.0, 0.0, 88.0),
        LegendPlacement::Hidden => (0.0, 0.0, 0.0, 0.0),
    };

    let is_radial = spec.kind.is_circular() || spec.kind.is_polar_radar();
    let title_pad = |s: &str| if s.is_empty() { 0.0 } else { 14.0 };
    let plot_box = if is_native_tsch && spec.kind.is_circular() {
        let right_reserve = if spec.legend == LegendPlacement::Right {
            188.0
        } else {
            16.0
        };
        let left_reserve = if spec.legend == LegendPlacement::Left {
            88.0
        } else {
            0.0
        };
        let top_y = if center_donut_title { 16.0 } else { 38.2 } + leg_top;
        let diam = (h - top_y - 5.8 - leg_bottom)
            .min(w - right_reserve - left_reserve)
            .max(64.0);
        let px = if left_reserve > 0.0 {
            left_reserve
        } else {
            -0.3
        };
        ChartBoxF32::new(px, top_y, diam, diam)
    } else if is_native_tsch && !is_radial {
        let pad_left = 35.2 + leg_left + title_pad(&spec.primary_y_axis.title);
        let pad_right = if has_secondary {
            48.0 + leg_right + title_pad(&spec.secondary_y_axis.title)
        } else if matches!(
            spec.kind,
            ChartKind::Line | ChartKind::LineArea | ChartKind::AreaStacked
        ) {
            10.0 + leg_right
        } else {
            4.0 + leg_right
        };
        let pad_top = (top_title_h - 1.4f32).max(6.0) + leg_top;
        let default_pad_bottom =
            25.4 + leg_bottom + extra_pad_bottom + title_pad(&spec.x_axis.title);
        let pad_bottom = if spec.legend == LegendPlacement::Bottom
            && spec.x_axis.title.is_empty()
            && extra_pad_bottom <= 0.0
            && horiz_rows == 1
        {
            if let Some((_, ly, _, lh)) = overrides.and_then(|ov| ov.legend_geometry_pt) {
                if ly.is_finite() && lh.is_finite() && ly > 0.0 && lh > 0.0 {
                    let solved = 2.0 * (ly + lh) - (h - pad_top);
                    if solved.is_finite() {
                        solved.clamp(24.0, default_pad_bottom)
                    } else {
                        default_pad_bottom
                    }
                } else {
                    default_pad_bottom
                }
            } else {
                default_pad_bottom
            }
        } else {
            default_pad_bottom
        };
        ChartBoxF32::new(
            pad_left,
            pad_top,
            (w - pad_left - pad_right).max(48.0),
            (h - pad_top - pad_bottom).max(42.0),
        )
    } else {
        let pad_left = if is_radial {
            4.0 + leg_left
        } else {
            48.0 + leg_left + title_pad(&spec.primary_y_axis.title)
        };
        let pad_right = if is_radial {
            16.0 + leg_right
        } else if has_secondary {
            48.0 + leg_right + title_pad(&spec.secondary_y_axis.title)
        } else {
            18.0 + leg_right
        };
        let pad_top = top_title_h + leg_top + 6.0;
        let pad_bottom = if is_radial {
            14.0 + leg_bottom
        } else {
            28.0 + leg_bottom + extra_pad_bottom + title_pad(&spec.x_axis.title)
        };
        ChartBoxF32::new(
            pad_left,
            pad_top,
            (w - pad_left - pad_right).max(48.0),
            (h - pad_top - pad_bottom).max(42.0),
        )
    };
    let occ = LabelOccupancyBitGrid::new(w, h, 4.0);
    let (legend_items, legend_box) = build_legend_layout(spec, overrides, plot_box, top_title_h);
    let plan = ChartLayoutPlan {
        digest,
        kind: spec.kind,
        width_pt: w,
        height_pt: h,
        title: spec.title.clone(),
        subtitle: spec.subtitle.clone(),
        plot_box,
        primary_y_ticks: Vec::new(),
        secondary_y_ticks: Vec::new(),
        x_ticks: Vec::new(),
        primary_y_title: spec.primary_y_axis.title.clone(),
        secondary_y_title: spec.secondary_y_axis.title.clone(),
        x_axis_title: spec.x_axis.title.clone(),
        bars: Vec::new(),
        lines_and_areas: Vec::new(),
        trendlines: Vec::new(),
        pie_wedges: Vec::new(),
        radar_web: None,
        whiskers: Vec::new(),
        data_labels: Vec::new(),
        legend_items,
        decimated_points_saved: 0,
        culls_avoided_by_nudge: 0,
    };
    (plan, occ, legend_box)
}

fn category_count(spec: &ChartSpec, min_count: usize) -> usize {
    spec.categories
        .len()
        .max(
            spec.series
                .iter()
                .map(|s| s.values.len())
                .max()
                .unwrap_or(0),
        )
        .max(min_count)
}

fn push_axis_ticks(
    ticks: &mut Vec<GridTickLine>,
    scale: &ResolvedAxisScale,
    axis: &crate::model::AxisConfig,
    num_fmt: Option<&TschNumberFormat>,
    plot_box: ChartBoxF32,
    horizontal: bool,
) {
    for &tv in &scale.major_ticks {
        let n = scale.normalize(tv) as f32;
        let pos_pt = if horizontal {
            plot_box.x + n * plot_box.w
        } else {
            plot_box.y + (1.0 - n) * plot_box.h
        };
        let label = match num_fmt {
            Some(fmt)
                if fmt.is_scientific || fmt.negative_parens || fmt.show_thousands_separator =>
            {
                fmt.format_value(tv)
            }
            _ => axis.format_tick_value(tv),
        };
        ticks.push(GridTickLine {
            pos_pt,
            label,
            is_zero_axis: tv.abs() < 1e-9,
        });
    }
}

fn collect_minor_tick_positions(
    scale: &ResolvedAxisScale,
    plot_box: ChartBoxF32,
    horizontal: bool,
) -> Vec<f32> {
    scale
        .minor_ticks
        .iter()
        .map(|&tv| {
            let n = scale.normalize(tv) as f32;
            if horizontal {
                plot_box.x + n * plot_box.w
            } else {
                plot_box.y + (1.0 - n) * plot_box.h
            }
        })
        .collect()
}

fn stacked_bar_span(
    raw_v: f64,
    total: f64,
    normalized_100: bool,
    pos_acc: &mut f64,
    neg_acc: &mut f64,
) -> (f64, f64, f64) {
    let v = if normalized_100 {
        if total > 1e-12 {
            (raw_v / total) * 100.0
        } else {
            0.0
        }
    } else {
        raw_v
    };
    let (v0, v1) = if v >= 0.0 {
        let s = *pos_acc;
        *pos_acc += v;
        (s, *pos_acc)
    } else {
        let s = *neg_acc;
        *neg_acc += v;
        (*neg_acc, s)
    };
    (v, v0, v1)
}

pub fn solve_chart_layout(
    spec: &ChartSpec,
    budget: &SecurityBudget,
) -> Result<ChartLayoutPlan, BudgetViolation> {
    budget.validate()?;
    spec.validate_budget(budget)?;
    let has_secondary = spec
        .series
        .iter()
        .any(|s| s.axis_role == ChartAxisRole::SecondaryY);
    let (mut plan, mut occ, _) =
        init_chart_plan(spec, None, spec.compute_digest(), has_secondary, 0.0);

    if spec.series.is_empty() {
        return Ok(plan);
    }

    match spec.kind {
        ChartKind::Pie | ChartKind::Donut => {
            let _ = layout_pie_or_donut(spec, None, &mut plan, &mut occ);
        }
        ChartKind::Radar => {
            layout_radar(spec, None, &mut plan, &mut occ);
        }
        ChartKind::BarHorizontal | ChartKind::BarStacked => {
            let _ = layout_horizontal_bars_core(spec, None, false, &mut plan, &mut occ, None);
        }
        ChartKind::Scatter | ChartKind::Bubble => {
            let _ = layout_xy_scatter_or_bubble(spec, None, &mut plan, &mut occ);
        }
        _ => {
            let normalized_100 = spec.kind == ChartKind::ColumnPercentStacked;
            let _ = layout_cartesian_vertical_core(
                spec,
                None,
                has_secondary,
                normalized_100,
                &mut plan,
                &mut occ,
                None,
            );
        }
    }

    Ok(plan)
}

fn series_color(spec: &ChartSpec, idx: usize, ser: &ChartSeries) -> u32 {
    ser.color_override_rgba
        .unwrap_or_else(|| spec.palette.color_for_index(idx))
}

fn collect_legend_entries(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
) -> Vec<(String, u32)> {
    if spec.legend == LegendPlacement::Hidden || spec.series.is_empty() {
        return Vec::new();
    }
    if spec.kind.is_circular() {
        let vals = &spec.series[0].values;
        vals.iter()
            .enumerate()
            .map(|(i, _)| {
                let name = spec
                    .categories
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| format!("항목 {}", i + 1));
                let col = overrides
                    .and_then(|ov| ov.series_overrides.iter().find(|s| s.series_index == i))
                    .and_then(|s| s.fill_rgba)
                    .unwrap_or_else(|| spec.palette.color_for_index(i));
                (name, col)
            })
            .collect()
    } else {
        spec.series
            .iter()
            .enumerate()
            .map(|(i, s)| (s.name.clone(), series_color(spec, i, s)))
            .collect()
    }
}

fn measure_legend_item_width_pt(label: &str, leg_fs: f32, sw_sz: f32) -> f32 {
    let mut chars_w = 0.0f32;
    for ch in label.chars() {
        chars_w += if ch as u32 > 0x024F {
            leg_fs * 0.92
        } else {
            leg_fs * 0.51
        };
    }
    chars_w + sw_sz + 6.0
}

fn pack_legend_rows(widths: &[f32], max_row_w: f32, gap: f32) -> Vec<(usize, usize, f32)> {
    let mut rows = Vec::new();
    let mut start = 0usize;
    let mut cur_w = 0.0f32;
    for (i, &iw) in widths.iter().enumerate() {
        let add = if i == start { iw } else { gap + iw };
        if i > start && cur_w + add > max_row_w {
            rows.push((start, i, cur_w));
            start = i;
            cur_w = iw;
        } else {
            cur_w += add;
        }
    }
    if start < widths.len() {
        rows.push((start, widths.len(), cur_w));
    }
    rows
}

fn estimate_horizontal_legend_rows(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    chart_w: f32,
    leg_fs: f32,
) -> usize {
    let entries = collect_legend_entries(spec, overrides);
    if entries.is_empty() {
        return 1;
    }
    let sw_sz = (leg_fs * 0.96).clamp(8.0, 11.0);
    let gap = 10.0f32;
    let widths: Vec<f32> = entries
        .iter()
        .map(|(lbl, _)| measure_legend_item_width_pt(lbl, leg_fs, sw_sz))
        .collect();
    let max_row_w = (chart_w - 20.0).max(80.0);
    pack_legend_rows(&widths, max_row_w, gap).len().clamp(1, 8)
}

fn compute_legend_bounding_box(items: &[LegendItemPrimitive], leg_fs: f32) -> Option<ChartBoxF32> {
    if items.is_empty() {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for item in items {
        let text_w = measure_legend_item_width_pt(&item.text, leg_fs, 0.0);
        min_x = min_x.min(item.swatch_rect.x);
        min_y = min_y.min(item.swatch_rect.y);
        max_x = max_x.max(item.label_pos.0 + text_w);
        max_y = max_y
            .max(item.swatch_rect.y + item.swatch_rect.h)
            .max(item.label_pos.1 + 2.0);
    }
    if !min_x.is_finite() || !max_x.is_finite() {
        return None;
    }
    Some(ChartBoxF32::new(
        (min_x - 4.0).max(1.0),
        (min_y - 3.0).max(1.0),
        (max_x - min_x + 8.0).max(8.0),
        (max_y - min_y + 6.0).max(8.0),
    ))
}

fn build_legend_layout(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    plot_box: ChartBoxF32,
    top_title_h: f32,
) -> (Vec<LegendItemPrimitive>, Option<ChartBoxF32>) {
    let entries = collect_legend_entries(spec, overrides);
    if entries.is_empty() {
        return (Vec::new(), None);
    }

    let is_native_tsch = is_native_tsch_overrides(overrides);
    let leg_geom = overrides.and_then(|ov| ov.legend_geometry_pt);
    let leg_fs = overrides
        .and_then(|ov| ov.legend_font_size_pt)
        .unwrap_or(8.2);
    let row_h = (leg_fs * 1.45).clamp(12.0, 18.0);
    let mut out = Vec::with_capacity(entries.len());
    match spec.legend {
        LegendPlacement::Top | LegendPlacement::Bottom => {
            let sw_sz = if is_native_tsch {
                (leg_fs * 0.96).clamp(8.0, 11.0)
            } else {
                9.0
            };
            let gap = 10.0f32;
            let widths: Vec<f32> = entries
                .iter()
                .map(|(lbl, _)| measure_legend_item_width_pt(lbl, leg_fs, sw_sz))
                .collect();
            let max_row_w = (spec.width_pt - 20.0).max(80.0);
            let rows = pack_legend_rows(&widths, max_row_w, gap);
            let num_rows = rows.len();

            if num_rows > 1 {
                let total_h = (num_rows as f32) * row_h;
                let base_y = if spec.legend == LegendPlacement::Top {
                    top_title_h + 3.0
                } else {
                    (spec.height_pt - total_h - 3.0).max(plot_box.y + plot_box.h + 18.0)
                };
                for (ri, (r_start, r_end, row_w)) in rows.into_iter().enumerate() {
                    let y = (base_y + (ri as f32) * row_h)
                        .clamp(3.0, (spec.height_pt - sw_sz - 1.0).max(3.0));
                    let mut cur_x = ((spec.width_pt - row_w) * 0.5).max(8.0);
                    for idx in r_start..r_end {
                        let (ref label, col) = entries[idx];
                        out.push(LegendItemPrimitive {
                            swatch_rect: ChartBoxF32::new(cur_x, y, sw_sz, sw_sz),
                            label_pos: (cur_x + sw_sz + 4.0, y + sw_sz * 0.88),
                            text: label.clone(),
                            color_rgba: col,
                        });
                        cur_x += widths[idx] + gap;
                    }
                }
            } else if is_native_tsch {
                let total_w = rows.first().map(|r| r.2).unwrap_or(0.0);
                let (mut cur_x, y) = if let Some((lx, ly, _, _)) = leg_geom {
                    if lx.is_finite() && ly.is_finite() {
                        let gx = (plot_box.x + plot_box.w * 0.5 + lx + 7.5).max(8.0);
                        let gy = (plot_box.y + plot_box.h * 0.5 + ly + 1.2)
                            .clamp(4.0, (spec.height_pt - sw_sz - 1.0).max(4.0));
                        (gx, gy)
                    } else {
                        let gx = (plot_box.x + (plot_box.w - total_w) * 0.5).max(8.0);
                        let gy = if spec.legend == LegendPlacement::Top {
                            top_title_h + 4.0
                        } else {
                            spec.height_pt - 15.0
                        };
                        (gx, gy)
                    }
                } else {
                    let gx = (plot_box.x + (plot_box.w - total_w) * 0.5).max(8.0);
                    let gy = if spec.legend == LegendPlacement::Top {
                        top_title_h + 4.0
                    } else {
                        spec.height_pt - 15.0
                    };
                    (gx, gy)
                };
                for ((label, col), iw) in entries.into_iter().zip(widths) {
                    out.push(LegendItemPrimitive {
                        swatch_rect: ChartBoxF32::new(cur_x, y, sw_sz, sw_sz),
                        label_pos: (cur_x + sw_sz + 4.0, y + sw_sz * 0.88),
                        text: label,
                        color_rgba: col,
                    });
                    cur_x += iw + gap;
                }
            } else {
                let y = if spec.legend == LegendPlacement::Top {
                    top_title_h + 4.0
                } else {
                    spec.height_pt - 15.0
                };
                let step_x = (plot_box.w / (entries.len().max(1) as f32)).clamp(56.0, 120.0);
                let total_w = step_x * (entries.len() as f32);
                let start_x = (plot_box.x + (plot_box.w - total_w) * 0.5).max(12.0);
                for (i, (label, col)) in entries.into_iter().enumerate() {
                    let x = start_x + (i as f32) * step_x;
                    out.push(LegendItemPrimitive {
                        swatch_rect: ChartBoxF32::new(x, y, 9.0, 9.0),
                        label_pos: (x + 13.0, y + 8.0),
                        text: label,
                        color_rgba: col,
                    });
                }
            }
        }
        LegendPlacement::Left | LegendPlacement::Right => {
            if is_native_tsch && spec.kind.is_circular() && spec.legend == LegendPlacement::Right {
                let sw_sz = (leg_fs * 0.90).clamp(7.5, 10.0);
                let (x, start_y, row_step) = if let Some((lx, ly, _, lh)) = leg_geom {
                    let lo = plot_box.x + plot_box.w + 8.0;
                    let hi = (spec.width_pt - 40.0).max(lo);
                    let gx = if lx.is_finite() {
                        (plot_box.x + plot_box.w * 0.5 + lx + 5.8).clamp(lo, hi)
                    } else {
                        lo
                    };
                    let gy = if ly.is_finite() {
                        (plot_box.y + plot_box.h * 0.5 + ly + 1.0).max(4.0)
                    } else {
                        (plot_box.y + 4.0).max(4.0)
                    };
                    let rs = if !entries.is_empty() && lh.is_finite() && lh > 12.0 {
                        ((lh * 0.82) / (entries.len() as f32)).clamp(10.5, 13.8)
                    } else {
                        12.2
                    };
                    (gx, gy, rs)
                } else {
                    let gx = (plot_box.x + plot_box.w + 116.0).min(spec.width_pt - 56.0);
                    let rs = 13.0f32;
                    let total_h = (entries.len() as f32) * rs;
                    let gy = plot_box.y + (plot_box.h - total_h) * 0.5;
                    (gx, gy, rs)
                };
                for (i, (label, col)) in entries.into_iter().enumerate() {
                    let y = start_y + (i as f32) * row_step;
                    out.push(LegendItemPrimitive {
                        swatch_rect: ChartBoxF32::new(x, y, sw_sz, sw_sz),
                        label_pos: (x + sw_sz + 5.8, y + sw_sz * 0.90),
                        text: label,
                        color_rgba: col,
                    });
                }
            } else {
                let x = if spec.legend == LegendPlacement::Left {
                    8.0
                } else {
                    plot_box.x + plot_box.w + 14.0
                };
                let max_per_col = ((plot_box.h / 16.0).floor() as usize).max(1);
                for (i, (label, col)) in entries.into_iter().enumerate() {
                    let col_i = i / max_per_col;
                    let row_i = i % max_per_col;
                    let cx = x + (col_i as f32) * 72.0;
                    let y = plot_box.y + 6.0 + (row_i as f32) * 16.0;
                    out.push(LegendItemPrimitive {
                        swatch_rect: ChartBoxF32::new(cx, y, 9.0, 9.0),
                        label_pos: (cx + 13.0, y + 8.0),
                        text: label,
                        color_rgba: col,
                    });
                }
            }
        }
        LegendPlacement::Hidden => {}
    }
    let bbox = compute_legend_bounding_box(&out, leg_fs);
    (out, bbox)
}

fn format_series_value_label(
    overrides: Option<&ChartStyleOverrides>,
    series_idx: usize,
    v: f64,
    axis_cfg: &crate::model::AxisConfig,
) -> String {
    if let Some(fmt) = overrides
        .and_then(|ov| ov.series_override(series_idx))
        .and_then(|s| s.value_label_format.as_ref())
    {
        return fmt.format_value(v);
    }
    axis_cfg.format_tick_value(v)
}

fn compute_series_error_spans(
    overrides: Option<&ChartStyleOverrides>,
    series_idx: usize,
    ser: &ChartSeries,
) -> Vec<(f64, f64)> {
    let ov = overrides.and_then(|o| o.series_override(series_idx));
    let direction = ov
        .map(|s| s.error_bar_direction)
        .unwrap_or(ErrorBarDirection::Both);
    let custom_neg: &[f64] = ov.map(|s| s.custom_error_neg.as_slice()).unwrap_or(&[]);
    let custom_pos: &[f64] = ov.map(|s| s.custom_error_pos.as_slice()).unwrap_or(&[]);
    let std_error = ov.is_some_and(|s| s.error_bar_std_error);
    compute_error_bar_intervals_extended(
        &ser.values,
        ser.error_bars,
        direction,
        custom_neg,
        custom_pos,
        std_error,
    )
}

fn layout_pie_or_donut(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    plan: &mut ChartLayoutPlan,
    occ: &mut LabelOccupancyBitGrid,
) -> (Vec<bool>, Option<(f32, f32)>) {
    let ser = &spec.series[0];
    let pos_vals: Vec<f64> = ser
        .values
        .iter()
        .map(|&v| if v.is_finite() && v > 0.0 { v } else { 0.0 })
        .collect();
    let sum: f64 = pos_vals.iter().sum();
    if sum <= 1e-12 {
        return (Vec::new(), None);
    }

    let cx = plan.plot_box.x + plan.plot_box.w * 0.5;
    let cy = plan.plot_box.y + plan.plot_box.h * 0.5;
    let rad_ratio = if is_native_tsch_overrides(overrides) {
        0.495
    } else {
        0.46
    };
    let outer_r = (plan.plot_box.w.min(plan.plot_box.h) * rad_ratio).max(24.0);
    let inner_r = if spec.kind == ChartKind::Donut {
        outer_r * spec.donut_inner_ratio.clamp(0.2, 0.85)
    } else {
        0.0
    };
    let donut_center_title = if spec.kind == ChartKind::Donut
        && overrides.is_some_and(|ov| ov.donut_place_title_at_center)
        && !plan.title.is_empty()
    {
        Some((cx, cy))
    } else {
        None
    };

    let has_per_slice_explosion = overrides.is_some_and(|ov| {
        ov.series_overrides
            .iter()
            .any(|s| s.pie_wedge_explosion.is_some())
    });
    let start_rad = overrides
        .map(|ov| ov.pie_start_angle_rad)
        .filter(|a| a.is_finite())
        .unwrap_or(0.0) as f64;
    let mut angle = -PI * 0.5 - start_rad;
    let mut show_leaders = Vec::with_capacity(pos_vals.len());
    for (i, &v) in pos_vals.iter().enumerate() {
        if v <= 0.0 {
            continue;
        }
        let frac = v / sum;
        let sweep = (frac * 2.0 * PI).min(2.0 * PI - 1e-4);
        let mid = angle + sweep * 0.5;
        let slice_ov = overrides.and_then(|ov| ov.series_override(i));
        let explode_ratio = if has_per_slice_explosion {
            slice_ov.and_then(|s| s.pie_wedge_explosion).unwrap_or(0.0)
        } else {
            ser.explode_pie_ratio
        };
        let explode = outer_r * explode_ratio.clamp(0.0, 0.35);
        let ox = cx + (mid.cos() as f32) * explode;
        let oy = cy + (mid.sin() as f32) * explode;

        let x0 = ox + (angle.cos() as f32) * outer_r;
        let y0 = oy + (angle.sin() as f32) * outer_r;
        let end_a = angle + sweep;
        let x1 = ox + (end_a.cos() as f32) * outer_r;
        let y1 = oy + (end_a.sin() as f32) * outer_r;
        let large_arc = if sweep > PI { 1 } else { 0 };

        let path_d = if inner_r > 0.5 {
            let ix1 = ox + (end_a.cos() as f32) * inner_r;
            let iy1 = oy + (end_a.sin() as f32) * inner_r;
            let ix0 = ox + (angle.cos() as f32) * inner_r;
            let iy0 = oy + (angle.sin() as f32) * inner_r;
            format!(
                "M {:.2} {:.2} A {:.2} {:.2} 0 {} 1 {:.2} {:.2} L {:.2} {:.2} A {:.2} {:.2} 0 {} 0 {:.2} {:.2} Z",
                x0, y0, outer_r, outer_r, large_arc, x1, y1, ix1, iy1, inner_r, inner_r, large_arc, ix0, iy0
            )
        } else {
            format!(
                "M {:.2} {:.2} L {:.2} {:.2} A {:.2} {:.2} 0 {} 1 {:.2} {:.2} Z",
                ox, oy, x0, y0, outer_r, outer_r, large_arc, x1, y1
            )
        };

        let col = slice_ov
            .and_then(|s| s.fill_rgba)
            .unwrap_or_else(|| spec.palette.color_for_index(i));
        let show_slice_labels = slice_ov
            .and_then(|s| s.show_data_labels)
            .unwrap_or(ser.show_data_labels || spec.legend == LegendPlacement::Hidden);
        let show_callout = slice_ov.and_then(|s| s.show_callout_line).unwrap_or(true);
        let label_name = spec
            .categories
            .get(i)
            .cloned()
            .unwrap_or_else(|| format!("S{}", i + 1));
        let l_start = (
            ox + (mid.cos() as f32) * outer_r,
            oy + (mid.sin() as f32) * outer_r,
        );
        let l_elbow = (
            ox + (mid.cos() as f32) * (outer_r + 12.0),
            oy + (mid.sin() as f32) * (outer_r + 12.0),
        );
        plan.pie_wedges.push(PieWedgePrimitive {
            slice_idx: i,
            label: label_name.clone(),
            value: v,
            percentage: frac * 100.0,
            path_d,
            color_rgba: col,
            leader_start: l_start,
            leader_elbow: l_elbow,
        });
        show_leaders.push(show_slice_labels && show_callout);

        if show_slice_labels {
            let show_name = slice_ov.and_then(|s| s.show_pie_series_name);
            let show_val = slice_ov.and_then(|s| s.show_pie_value_label);
            let pie_fmt = slice_ov.and_then(|s| s.pie_label_format.as_ref());
            let badge_txt = if pie_fmt.is_some() || show_name.is_some() || show_val.is_some() {
                let want_name = show_name.unwrap_or(true);
                let want_val = show_val.unwrap_or(true);
                let val_str = if let Some(fmt) = pie_fmt {
                    if fmt.is_percentage {
                        fmt.format_pie_percentage(frac * 100.0)
                    } else {
                        fmt.format_value(v)
                    }
                } else {
                    format!("{:.1}%", frac * 100.0)
                };
                match (want_name, want_val) {
                    (true, true) => format!("{} {}", label_name, val_str),
                    (true, false) => label_name,
                    (false, true) => val_str,
                    (false, false) => String::new(),
                }
            } else {
                format!("{} {:.1}%", label_name, frac * 100.0)
            };
            if !badge_txt.is_empty() {
                let bw = ((badge_txt.chars().count() as f32) * 5.6 + 8.0).clamp(32.0, 128.0);
                if let Some(rect) = occ.try_place_nudged(l_elbow.0, l_elbow.1, bw, 13.0) {
                    plan.culls_avoided_by_nudge += 1;
                    plan.data_labels.push(PlacedTextLabel {
                        box_rect: rect,
                        text: badge_txt,
                        color_rgba: 0x1E29_3BFF,
                        font_size_pt: 8.5,
                        bold: false,
                    });
                }
            }
        }
        angle = end_a;
    }
    (show_leaders, donut_center_title)
}

fn layout_radar(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    plan: &mut ChartLayoutPlan,
    occ: &mut LabelOccupancyBitGrid,
) {
    let spokes_n = category_count(spec, 3);
    let (_, max_v) =
        compute_axis_value_bounds(ChartKind::Line, &spec.series, ChartAxisRole::PrimaryY);
    let scale = solve_nice_linear_axis(0.0, max_v.max(1.0), 5, true, &spec.primary_y_axis);

    let cx = plan.plot_box.x + plan.plot_box.w * 0.5;
    let cy = plan.plot_box.y + plan.plot_box.h * 0.5;
    let r_max = (plan.plot_box.w.min(plan.plot_box.h) * 0.40).max(24.0);
    let start_rad = overrides
        .map(|ov| ov.radar_start_angle_rad)
        .filter(|a| a.is_finite())
        .unwrap_or(0.0) as f64;

    let ring_count = (scale.major_ticks.len().saturating_sub(1)).clamp(3, 6);
    let mut rings = Vec::with_capacity(ring_count);
    for ri in 1..=ring_count {
        let rr = r_max * ((ri as f32) / (ring_count as f32));
        let mut poly = Vec::with_capacity(spokes_n);
        for k in 0..spokes_n {
            let theta = -PI * 0.5 - start_rad + (2.0 * PI * (k as f64)) / (spokes_n as f64);
            poly.push((
                cx + (theta.cos() as f32) * rr,
                cy + (theta.sin() as f32) * rr,
            ));
        }
        rings.push(poly);
    }

    let mut spokes = Vec::with_capacity(spokes_n);
    for k in 0..spokes_n {
        let theta = -PI * 0.5 - start_rad + (2.0 * PI * (k as f64)) / (spokes_n as f64);
        let tip = (
            cx + (theta.cos() as f32) * r_max,
            cy + (theta.sin() as f32) * r_max,
        );
        let lbl = spec
            .categories
            .get(k)
            .cloned()
            .unwrap_or_else(|| format!("축 {}", k + 1));
        spokes.push((tip, lbl));
    }
    plan.radar_web = Some(RadarWebPrimitive {
        center: (cx, cy),
        radius_pt: r_max,
        ring_polygons: rings,
        spokes,
    });

    for (si, ser) in spec.series.iter().enumerate() {
        let col = series_color(spec, si, ser);
        let mut pts = Vec::with_capacity(spokes_n + 1);
        let mut markers = Vec::with_capacity(spokes_n);
        for k in 0..spokes_n {
            let val = ser.values.get(k).copied().unwrap_or(0.0);
            let norm = scale.normalize(val) as f32;
            let theta = -PI * 0.5 - start_rad + (2.0 * PI * (k as f64)) / (spokes_n as f64);
            let px = cx + (theta.cos() as f32) * (r_max * norm);
            let py = cy + (theta.sin() as f32) * (r_max * norm);
            pts.push((px, py));
            markers.push(PointMarkerPrimitive {
                x: px,
                y: py,
                radius_pt: 3.0,
                symbol: ser.marker,
                color_rgba: col,
                fill_alpha: 1.0,
            });
            if ser.show_data_labels {
                let txt = format_series_value_label(overrides, si, val, &spec.primary_y_axis);
                if let Some(rect) = occ.try_place_nudged(px, py, 34.0, 12.0) {
                    plan.data_labels.push(PlacedTextLabel {
                        box_rect: rect,
                        text: txt,
                        color_rgba: col,
                        font_size_pt: 8.0,
                        bold: false,
                    });
                }
            }
        }
        if let Some(&first) = pts.first() {
            pts.push(first);
        }
        let stroke_d = build_curve_svg_path(&pts, CurveInterpolation::Linear);
        let fill_d = format!("{} Z", stroke_d);
        plan.lines_and_areas.push(LineAreaPrimitive {
            series_idx: si,
            stroke_path_d: stroke_d,
            area_fill_path_d: Some(fill_d),
            color_rgba: col,
            stroke_width_pt: 1.8,
            dashed: false,
            markers,
        });
    }
}

fn layout_horizontal_bars_core(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    normalized_100: bool,
    plan: &mut ChartLayoutPlan,
    occ: &mut LabelOccupancyBitGrid,
    mut whisker_strokes: Option<&mut Vec<Option<ChartStrokeStyle>>>,
) -> ResolvedAxisScale {
    let (lo, hi) = if normalized_100 && spec.kind == ChartKind::BarStacked {
        (0.0, 100.0)
    } else {
        compute_axis_value_bounds(spec.kind, &spec.series, ChartAxisRole::PrimaryY)
    };
    let x_scale = if spec.primary_y_axis.log10_scale {
        solve_log10_axis(lo, hi, &spec.primary_y_axis)
    } else {
        solve_nice_linear_axis(lo, hi, 6, true, &spec.primary_y_axis)
    };
    push_axis_ticks(
        &mut plan.x_ticks,
        &x_scale,
        &spec.primary_y_axis,
        overrides.and_then(|ov| ov.primary_y_number_format.as_ref()),
        plan.plot_box,
        true,
    );

    let n_cats = category_count(spec, 1);
    let slot_h = plan.plot_box.h / (n_cats as f32);
    for ci in 0..n_cats {
        let cy = plan.plot_box.y + ((ci as f32) + 0.5) * slot_h;
        let lbl = spec
            .categories
            .get(ci)
            .cloned()
            .unwrap_or_else(|| format!("{}", ci + 1));
        plan.primary_y_ticks.push(GridTickLine {
            pos_pt: cy,
            label: lbl,
            is_zero_axis: false,
        });
    }

    let base_x = plan.plot_box.x + (x_scale.baseline_norm() as f32) * plan.plot_box.w;
    let gap = spec.bar_gap_ratio.clamp(0.08, 0.55);
    let band_h = slot_h * (1.0 - gap);

    if spec.kind == ChartKind::BarStacked {
        for ci in 0..n_cats {
            let row_total: f64 = if normalized_100 {
                spec.series
                    .iter()
                    .map(|s| s.values.get(ci).copied().unwrap_or(0.0).abs())
                    .sum()
            } else {
                0.0
            };
            let mut pos_acc = 0.0f64;
            let mut neg_acc = 0.0f64;
            let y_top = plan.plot_box.y + (ci as f32) * slot_h + (slot_h - band_h) * 0.5;
            for (si, ser) in spec.series.iter().enumerate() {
                let (v, v0, v1) = stacked_bar_span(
                    ser.values.get(ci).copied().unwrap_or(0.0),
                    row_total,
                    normalized_100,
                    &mut pos_acc,
                    &mut neg_acc,
                );
                let x0 = plan.plot_box.x + (x_scale.normalize(v0) as f32) * plan.plot_box.w;
                let x1 = plan.plot_box.x + (x_scale.normalize(v1) as f32) * plan.plot_box.w;
                plan.bars.push(BarPrimitive {
                    series_idx: si,
                    category_idx: ci,
                    rect: ChartBoxF32::new(x0.min(x1), y_top, (x1 - x0).abs().max(0.5), band_h),
                    color_rgba: series_color(spec, si, ser),
                    value: v,
                });
            }
        }
    } else {
        let ns = spec.series.len().max(1);
        let sub_h = (band_h / (ns as f32)).max(2.0);
        let bar_h = (sub_h - 1.0).max(1.5);
        if let Some(ov_ref) = overrides {
            for (si, ser) in spec.series.iter().enumerate() {
                let col = series_color(spec, si, ser);
                let err_spans = compute_series_error_spans(Some(ov_ref), si, ser);
                let err_stroke = ov_ref
                    .series_override(si)
                    .and_then(|ov| ov.error_bar_stroke.clone());
                for ci in 0..n_cats {
                    let group_y = plan.plot_box.y + (ci as f32) * slot_h + (slot_h - band_h) * 0.5;
                    let v = ser.values.get(ci).copied().unwrap_or(0.0);
                    let vx = plan.plot_box.x + (x_scale.normalize(v) as f32) * plan.plot_box.w;
                    let y = group_y + (si as f32) * sub_h;
                    plan.bars.push(BarPrimitive {
                        series_idx: si,
                        category_idx: ci,
                        rect: ChartBoxF32::new(
                            base_x.min(vx),
                            y,
                            (vx - base_x).abs().max(0.5),
                            bar_h,
                        ),
                        color_rgba: col,
                        value: v,
                    });
                    if let Some(&(e_lo, e_hi)) = err_spans.get(ci) {
                        let x_lo =
                            plan.plot_box.x + (x_scale.normalize(e_lo) as f32) * plan.plot_box.w;
                        let x_hi =
                            plan.plot_box.x + (x_scale.normalize(e_hi) as f32) * plan.plot_box.w;
                        let mid_y = y + bar_h * 0.5;
                        plan.whiskers.push(ErrorWhiskerPrimitive {
                            x1: x_lo,
                            y1: mid_y,
                            x2: x_hi,
                            y2: mid_y,
                            horizontal: true,
                            color_rgba: err_stroke
                                .as_ref()
                                .map(|s| s.color_rgba)
                                .unwrap_or(0x3341_55FF),
                        });
                        if let Some(ws) = whisker_strokes.as_deref_mut() {
                            ws.push(err_stroke.clone());
                        }
                    }
                    if ser.show_data_labels {
                        let txt =
                            format_series_value_label(Some(ov_ref), si, v, &spec.primary_y_axis);
                        if let Some(rect) =
                            occ.try_place_nudged(vx + 16.0, y + sub_h * 0.5, 36.0, 12.0)
                        {
                            plan.data_labels.push(PlacedTextLabel {
                                box_rect: rect,
                                text: txt,
                                color_rgba: 0x1E29_3BFF,
                                font_size_pt: 8.0,
                                bold: false,
                            });
                        }
                    }
                }
            }
        } else {
            for ci in 0..n_cats {
                let group_y = plan.plot_box.y + (ci as f32) * slot_h + (slot_h - band_h) * 0.5;
                for (si, ser) in spec.series.iter().enumerate() {
                    let v = ser.values.get(ci).copied().unwrap_or(0.0);
                    let vx = plan.plot_box.x + (x_scale.normalize(v) as f32) * plan.plot_box.w;
                    let y = group_y + (si as f32) * sub_h;
                    plan.bars.push(BarPrimitive {
                        series_idx: si,
                        category_idx: ci,
                        rect: ChartBoxF32::new(
                            base_x.min(vx),
                            y,
                            (vx - base_x).abs().max(0.5),
                            bar_h,
                        ),
                        color_rgba: series_color(spec, si, ser),
                        value: v,
                    });
                    if ser.show_data_labels {
                        let txt = spec.primary_y_axis.format_tick_value(v);
                        if let Some(rect) =
                            occ.try_place_nudged(vx + 16.0, y + sub_h * 0.5, 36.0, 12.0)
                        {
                            plan.data_labels.push(PlacedTextLabel {
                                box_rect: rect,
                                text: txt,
                                color_rgba: 0x1E29_3BFF,
                                font_size_pt: 8.0,
                                bold: false,
                            });
                        }
                    }
                }
            }
        }
    }
    x_scale
}

fn layout_xy_scatter_or_bubble(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    plan: &mut ChartLayoutPlan,
    occ: &mut LabelOccupancyBitGrid,
) -> (ResolvedAxisScale, ResolvedAxisScale) {
    let mut x_lo = f64::INFINITY;
    let mut x_hi = f64::NEG_INFINITY;
    let mut y_lo = f64::INFINITY;
    let mut y_hi = f64::NEG_INFINITY;
    let mut max_bubble = 1.0f64;

    for ser in &spec.series {
        for (i, &yv) in ser.values.iter().enumerate() {
            let xv = ser.x_values.get(i).copied().unwrap_or(i as f64);
            if xv.is_finite() && yv.is_finite() {
                x_lo = x_lo.min(xv);
                x_hi = x_hi.max(xv);
                y_lo = y_lo.min(yv);
                y_hi = y_hi.max(yv);
            }
            if let Some(&bs) = ser.bubble_sizes.get(i) {
                if bs.is_finite() && bs > max_bubble {
                    max_bubble = bs;
                }
            }
        }
    }
    if !x_lo.is_finite() {
        x_lo = 0.0;
        x_hi = 10.0;
        y_lo = 0.0;
        y_hi = 10.0;
    }

    let x_scale = if spec.x_axis.log10_scale {
        solve_log10_axis(x_lo, x_hi, &spec.x_axis)
    } else {
        solve_nice_linear_axis(x_lo, x_hi, 6, false, &spec.x_axis)
    };
    let y_scale = if spec.primary_y_axis.log10_scale {
        solve_log10_axis(y_lo, y_hi, &spec.primary_y_axis)
    } else {
        solve_nice_linear_axis(y_lo, y_hi, 6, false, &spec.primary_y_axis)
    };

    push_axis_ticks(
        &mut plan.x_ticks,
        &x_scale,
        &spec.x_axis,
        None,
        plan.plot_box,
        true,
    );
    push_axis_ticks(
        &mut plan.primary_y_ticks,
        &y_scale,
        &spec.primary_y_axis,
        overrides.and_then(|ov| ov.primary_y_number_format.as_ref()),
        plan.plot_box,
        false,
    );

    for (si, ser) in spec.series.iter().enumerate() {
        let col = series_color(spec, si, ser);
        let raw_pairs: Vec<(f64, f64)> = ser
            .values
            .iter()
            .enumerate()
            .map(|(i, &yv)| (ser.x_values.get(i).copied().unwrap_or(i as f64), yv))
            .collect();
        let (decimated, _) =
            decimate_lttb_with_extrema_bitset(&raw_pairs, spec.max_lttb_points_per_series);
        plan.decimated_points_saved += raw_pairs.len().saturating_sub(decimated.len());

        let mut markers = Vec::with_capacity(decimated.len());
        for (pi, &(xv, yv)) in decimated.iter().enumerate() {
            let px = plan.plot_box.x + (x_scale.normalize(xv) as f32) * plan.plot_box.w;
            let py = plan.plot_box.y + (1.0 - (y_scale.normalize(yv) as f32)) * plan.plot_box.h;
            let rad = if spec.kind == ChartKind::Bubble {
                let b = ser.bubble_sizes.get(pi).copied().unwrap_or(10.0).max(0.1);
                (4.0 + ((b / max_bubble).sqrt() as f32) * 16.0).clamp(4.0, 22.0)
            } else {
                3.5
            };
            markers.push(PointMarkerPrimitive {
                x: px,
                y: py,
                radius_pt: rad,
                symbol: if ser.marker == MarkerSymbol::None {
                    MarkerSymbol::Circle
                } else {
                    ser.marker
                },
                color_rgba: col,
                fill_alpha: if spec.kind == ChartKind::Bubble {
                    0.58
                } else {
                    0.92
                },
            });
            if ser.show_data_labels {
                let txt = format_series_value_label(overrides, si, yv, &spec.primary_y_axis);
                if let Some(rect) = occ.try_place_nudged(px, py, 34.0, 12.0) {
                    plan.data_labels.push(PlacedTextLabel {
                        box_rect: rect,
                        text: txt,
                        color_rgba: col,
                        font_size_pt: 8.0,
                        bold: false,
                    });
                }
            }
        }
        plan.lines_and_areas.push(LineAreaPrimitive {
            series_idx: si,
            stroke_path_d: String::new(),
            area_fill_path_d: None,
            color_rgba: col,
            stroke_width_pt: 0.0,
            dashed: false,
            markers,
        });

        let xs_vec: Vec<f64> = raw_pairs.iter().map(|p| p.0).collect();
        let ys_vec: Vec<f64> = raw_pairs.iter().map(|p| p.1).collect();
        if let Some(tr) = solve_series_trendline(ser.trendline, &xs_vec, &ys_vec, 32) {
            let screen_pts: Vec<(f32, f32)> = tr
                .sampled_points
                .iter()
                .map(|&(tx, ty)| {
                    (
                        plan.plot_box.x + (x_scale.normalize(tx) as f32) * plan.plot_box.w,
                        plan.plot_box.y + (1.0 - (y_scale.normalize(ty) as f32)) * plan.plot_box.h,
                    )
                })
                .collect();
            let td = build_curve_svg_path(&screen_pts, CurveInterpolation::Linear);
            let sov = overrides.and_then(|ov| ov.series_override(si));
            let badge = format_trendline_badge(
                &tr,
                sov.and_then(|s| s.trendline_show_equation),
                sov.and_then(|s| s.trendline_show_r2),
                sov.and_then(|s| s.trendline_label.as_deref()),
            );
            plan.trendlines.push((
                LineAreaPrimitive {
                    series_idx: si,
                    stroke_path_d: td,
                    area_fill_path_d: None,
                    color_rgba: col,
                    stroke_width_pt: 1.4,
                    dashed: true,
                    markers: Vec::new(),
                },
                badge,
            ));
        }
    }
    (x_scale, y_scale)
}

#[allow(clippy::too_many_arguments)]
fn layout_cartesian_vertical_core(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    has_secondary: bool,
    normalized_100: bool,
    plan: &mut ChartLayoutPlan,
    occ: &mut LabelOccupancyBitGrid,
    whisker_strokes: Option<&mut Vec<Option<ChartStrokeStyle>>>,
) -> (ResolvedAxisScale, Option<ResolvedAxisScale>) {
    let (p_lo, p_hi) = if normalized_100
        && matches!(
            spec.kind,
            ChartKind::ColumnStacked | ChartKind::ColumnPercentStacked | ChartKind::AreaStacked
        ) {
        (0.0, 100.0)
    } else {
        compute_axis_value_bounds(spec.kind, &spec.series, ChartAxisRole::PrimaryY)
    };

    let is_native_tsch = is_native_tsch_overrides(overrides);
    let (p_scale, s_scale_opt) = if has_secondary {
        let (s_lo, s_hi) =
            compute_axis_value_bounds(ChartKind::Line, &spec.series, ChartAxisRole::SecondaryY);
        let (ps, ss) = solve_synchronized_dual_y_axes(
            p_lo,
            p_hi,
            &spec.primary_y_axis,
            s_lo,
            s_hi,
            &spec.secondary_y_axis,
            5,
        );
        (ps, Some(ss))
    } else if spec.primary_y_axis.log10_scale {
        (solve_log10_axis(p_lo, p_hi, &spec.primary_y_axis), None)
    } else if is_native_tsch {
        let steps = overrides
            .and_then(|ov| ov.primary_y_step_count)
            .unwrap_or(4);
        (
            solve_native_nstep_axis(p_lo, p_hi, steps, true, &spec.primary_y_axis),
            None,
        )
    } else {
        (
            solve_nice_linear_axis(p_lo, p_hi, 6, true, &spec.primary_y_axis),
            None,
        )
    };

    push_axis_ticks(
        &mut plan.primary_y_ticks,
        &p_scale,
        &spec.primary_y_axis,
        overrides.and_then(|ov| ov.primary_y_number_format.as_ref()),
        plan.plot_box,
        false,
    );
    if let Some(ref ss) = s_scale_opt {
        push_axis_ticks(
            &mut plan.secondary_y_ticks,
            ss,
            &spec.secondary_y_axis,
            overrides.and_then(|ov| ov.secondary_y_number_format.as_ref()),
            plan.plot_box,
            false,
        );
    }

    let plot_box = plan.plot_box;
    let n_cats = category_count(spec, 1);
    let slot_w = plot_box.w / (n_cats as f32);
    let edge_aligned_x = is_native_tsch
        && n_cats > 1
        && matches!(
            spec.kind,
            ChartKind::Line | ChartKind::LineArea | ChartKind::AreaStacked
        );
    let cat_x = |ci_f: f32| -> f32 {
        if edge_aligned_x {
            plot_box.x + ci_f * (plot_box.w / ((n_cats - 1) as f32))
        } else {
            plot_box.x + (ci_f + 0.5) * slot_w
        }
    };
    let tick_stride = (n_cats / 14).max(1);
    for ci in (0..n_cats).step_by(tick_stride) {
        let cx = cat_x(ci as f32);
        let lbl = spec
            .categories
            .get(ci)
            .cloned()
            .unwrap_or_else(|| format!("{}", ci + 1));
        plan.x_ticks.push(GridTickLine {
            pos_pt: cx,
            label: lbl,
            is_zero_axis: false,
        });
    }

    if matches!(
        spec.kind,
        ChartKind::ColumnStacked | ChartKind::ColumnPercentStacked
    ) {
        let gap = if is_native_tsch {
            spec.bar_gap_ratio.clamp(0.08, 0.70)
        } else {
            spec.bar_gap_ratio.clamp(0.10, 0.55)
        };
        let band_w = (slot_w * (1.0 - gap)).max(2.0);
        for ci in 0..n_cats {
            let x = plan.plot_box.x + (ci as f32) * slot_w + (slot_w - band_w) * 0.5;
            let col_total: f64 = spec
                .series
                .iter()
                .filter(|s| s.axis_role == ChartAxisRole::PrimaryY)
                .map(|s| s.values.get(ci).copied().unwrap_or(0.0).abs())
                .sum();
            let mut pos_acc = 0.0f64;
            let mut neg_acc = 0.0f64;
            for (si, ser) in spec.series.iter().enumerate() {
                if ser.axis_role != ChartAxisRole::PrimaryY {
                    continue;
                }
                let (v, v0, v1) = stacked_bar_span(
                    ser.values.get(ci).copied().unwrap_or(0.0),
                    col_total,
                    normalized_100,
                    &mut pos_acc,
                    &mut neg_acc,
                );
                let y0 = plan.plot_box.y + (1.0 - (p_scale.normalize(v0) as f32)) * plan.plot_box.h;
                let y1 = plan.plot_box.y + (1.0 - (p_scale.normalize(v1) as f32)) * plan.plot_box.h;
                plan.bars.push(BarPrimitive {
                    series_idx: si,
                    category_idx: ci,
                    rect: ChartBoxF32::new(x, y0.min(y1), band_w, (y0 - y1).abs().max(0.5)),
                    color_rgba: series_color(spec, si, ser),
                    value: v,
                });
            }
        }
        return (p_scale, s_scale_opt);
    }

    if spec.kind == ChartKind::AreaStacked {
        let mut totals = vec![0.0f64; n_cats];
        if normalized_100 {
            for (ci, slot) in totals.iter_mut().enumerate().take(n_cats) {
                *slot = spec
                    .series
                    .iter()
                    .map(|s| s.values.get(ci).copied().unwrap_or(0.0).max(0.0))
                    .sum();
            }
        }
        let mut cumulative = vec![0.0f64; n_cats];
        for (si, ser) in spec.series.iter().enumerate() {
            let col = series_color(spec, si, ser);
            let mut top_pts = Vec::with_capacity(n_cats);
            let mut bot_pts = Vec::with_capacity(n_cats);
            let mut markers = Vec::with_capacity(n_cats);
            for (ci, cum_slot) in cumulative.iter_mut().enumerate().take(n_cats) {
                let cx = cat_x(ci as f32);
                let raw_v = ser.values.get(ci).copied().unwrap_or(0.0).max(0.0);
                let delta = if normalized_100 {
                    let tot = totals[ci];
                    if tot > 1e-12 {
                        (raw_v / tot) * 100.0
                    } else {
                        0.0
                    }
                } else {
                    raw_v
                };
                let prev = *cum_slot;
                let curr = prev + delta;
                *cum_slot = curr;
                let y_bot =
                    plan.plot_box.y + (1.0 - (p_scale.normalize(prev) as f32)) * plan.plot_box.h;
                let y_top =
                    plan.plot_box.y + (1.0 - (p_scale.normalize(curr) as f32)) * plan.plot_box.h;
                top_pts.push((cx, y_top));
                bot_pts.push((cx, y_bot));
                if ser.marker != MarkerSymbol::None {
                    markers.push(PointMarkerPrimitive {
                        x: cx,
                        y: y_top,
                        radius_pt: 2.8,
                        symbol: ser.marker,
                        color_rgba: col,
                        fill_alpha: 1.0,
                    });
                }
            }
            let stroke_d = build_curve_svg_path(&top_pts, ser.curve);
            let mut fill_d = stroke_d.clone();
            for &(bx, by) in bot_pts.iter().rev() {
                fill_d.push_str(&format!(" L {:.2} {:.2}", bx, by));
            }
            fill_d.push_str(" Z");
            plan.lines_and_areas.push(LineAreaPrimitive {
                series_idx: si,
                stroke_path_d: stroke_d,
                area_fill_path_d: Some(fill_d),
                color_rgba: col,
                stroke_width_pt: if is_native_tsch { 0.0 } else { 1.8 },
                dashed: false,
                markers,
            });
        }
        return (p_scale, s_scale_opt);
    }

    let before_whiskers = plan.whiskers.len();
    let bar_series_indices: Vec<usize> = spec
        .series
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            spec.kind == ChartKind::ColumnClustered
                || (spec.kind == ChartKind::DualAxisCombo && s.combo_glyph == ComboSeriesGlyph::Bar)
        })
        .map(|(i, _)| i)
        .collect();

    if !bar_series_indices.is_empty() {
        let gap = if is_native_tsch {
            spec.bar_gap_ratio.clamp(0.08, 0.70)
        } else {
            spec.bar_gap_ratio.clamp(0.10, 0.55)
        };
        let band_w = (slot_w * (1.0 - gap)).max(3.0);
        let sub_w = (band_w / (bar_series_indices.len() as f32)).max(1.5);
        let inner_gap = if is_native_tsch { 0.0 } else { 1.0 };
        for (bi, &si) in bar_series_indices.iter().enumerate() {
            let ser = &spec.series[si];
            let scale: &ResolvedAxisScale = match (&ser.axis_role, s_scale_opt.as_ref()) {
                (ChartAxisRole::SecondaryY, Some(sc)) => sc,
                _ => &p_scale,
            };
            let base_y = plan.plot_box.y + (1.0 - (scale.baseline_norm() as f32)) * plan.plot_box.h;
            let col = series_color(spec, si, ser);
            let err_spans = compute_series_error_spans(overrides, si, ser);

            for ci in 0..n_cats {
                let v = ser.values.get(ci).copied().unwrap_or(0.0);
                let vy = plan.plot_box.y + (1.0 - (scale.normalize(v) as f32)) * plan.plot_box.h;
                let x = plan.plot_box.x
                    + (ci as f32) * slot_w
                    + (slot_w - band_w) * 0.5
                    + (bi as f32) * sub_w;
                let rect = ChartBoxF32::new(
                    x,
                    base_y.min(vy),
                    (sub_w - inner_gap).max(1.0),
                    (base_y - vy).abs().max(0.5),
                );
                occ.mark_rect(rect);
                plan.bars.push(BarPrimitive {
                    series_idx: si,
                    category_idx: ci,
                    rect,
                    color_rgba: col,
                    value: v,
                });

                if let Some(&(e_lo, e_hi)) = err_spans.get(ci) {
                    let y_lo =
                        plan.plot_box.y + (1.0 - (scale.normalize(e_lo) as f32)) * plan.plot_box.h;
                    let y_hi =
                        plan.plot_box.y + (1.0 - (scale.normalize(e_hi) as f32)) * plan.plot_box.h;
                    let mid_x = rect.x + rect.w * 0.5;
                    plan.whiskers.push(ErrorWhiskerPrimitive {
                        x1: mid_x,
                        y1: y_hi,
                        x2: mid_x,
                        y2: y_lo,
                        horizontal: false,
                        color_rgba: 0x3341_55FF,
                    });
                }

                if ser.show_data_labels {
                    let axis_cfg = if ser.axis_role == ChartAxisRole::SecondaryY {
                        &spec.secondary_y_axis
                    } else {
                        &spec.primary_y_axis
                    };
                    let txt = format_series_value_label(overrides, si, v, axis_cfg);
                    if let Some(lrect) = occ.try_place_nudged(rect.x + rect.w * 0.5, vy, 36.0, 12.0)
                    {
                        plan.culls_avoided_by_nudge += 1;
                        plan.data_labels.push(PlacedTextLabel {
                            box_rect: lrect,
                            text: txt,
                            color_rgba: 0x0F17_2AFF,
                            font_size_pt: 8.0,
                            bold: false,
                        });
                    }
                }
            }
        }
    }

    for (si, ser) in spec.series.iter().enumerate() {
        if bar_series_indices.contains(&si) {
            inject_trendline_for_category_series(
                spec,
                overrides,
                si,
                ser,
                slot_w,
                &p_scale,
                &s_scale_opt,
                plan,
            );
            continue;
        }
        let scale: &ResolvedAxisScale = match (&ser.axis_role, s_scale_opt.as_ref()) {
            (ChartAxisRole::SecondaryY, Some(sc)) => sc,
            _ => &p_scale,
        };
        let col = series_color(spec, si, ser);
        let raw_pairs: Vec<(f64, f64)> = ser
            .values
            .iter()
            .enumerate()
            .map(|(ci, &v)| (ci as f64, v))
            .collect();
        let (decimated, _) =
            decimate_lttb_with_extrema_bitset(&raw_pairs, spec.max_lttb_points_per_series);
        plan.decimated_points_saved += raw_pairs.len().saturating_sub(decimated.len());

        let mut pts = Vec::with_capacity(decimated.len());
        let mut markers = Vec::with_capacity(decimated.len());
        for &(ci_f, v) in &decimated {
            let cx = cat_x(ci_f as f32);
            let cy = plan.plot_box.y + (1.0 - (scale.normalize(v) as f32)) * plan.plot_box.h;
            pts.push((cx, cy));
            if ser.marker != MarkerSymbol::None && decimated.len() <= 128 {
                markers.push(PointMarkerPrimitive {
                    x: cx,
                    y: cy,
                    radius_pt: 3.2,
                    symbol: ser.marker,
                    color_rgba: col,
                    fill_alpha: 1.0,
                });
            }
            if ser.show_data_labels {
                let axis_cfg = if ser.axis_role == ChartAxisRole::SecondaryY {
                    &spec.secondary_y_axis
                } else {
                    &spec.primary_y_axis
                };
                let txt = format_series_value_label(overrides, si, v, axis_cfg);
                if let Some(lrect) = occ.try_place_nudged(cx, cy, 36.0, 12.0) {
                    plan.culls_avoided_by_nudge += 1;
                    plan.data_labels.push(PlacedTextLabel {
                        box_rect: lrect,
                        text: txt,
                        color_rgba: col,
                        font_size_pt: 8.0,
                        bold: true,
                    });
                }
            }
        }

        let stroke_d = build_curve_svg_path(&pts, ser.curve);
        let want_area = spec.kind == ChartKind::LineArea
            || (spec.kind == ChartKind::DualAxisCombo && ser.combo_glyph == ComboSeriesGlyph::Area);
        let area_d = if want_area && pts.len() >= 2 {
            let base_y = plan.plot_box.y + (1.0 - (scale.baseline_norm() as f32)) * plan.plot_box.h;
            let last_x = pts.last().map(|p| p.0).unwrap_or(0.0);
            let first_x = pts.first().map(|p| p.0).unwrap_or(0.0);
            Some(format!(
                "{} L {:.2} {:.2} L {:.2} {:.2} Z",
                stroke_d, last_x, base_y, first_x, base_y
            ))
        } else {
            None
        };

        plan.lines_and_areas.push(LineAreaPrimitive {
            series_idx: si,
            stroke_path_d: stroke_d,
            area_fill_path_d: area_d,
            color_rgba: col,
            stroke_width_pt: 2.1,
            dashed: false,
            markers,
        });

        let err_spans = compute_series_error_spans(overrides, si, ser);
        for (ci, &(e_lo, e_hi)) in err_spans.iter().enumerate() {
            let cx = cat_x(ci as f32);
            let y_lo = plan.plot_box.y + (1.0 - (scale.normalize(e_lo) as f32)) * plan.plot_box.h;
            let y_hi = plan.plot_box.y + (1.0 - (scale.normalize(e_hi) as f32)) * plan.plot_box.h;
            plan.whiskers.push(ErrorWhiskerPrimitive {
                x1: cx,
                y1: y_hi,
                x2: cx,
                y2: y_lo,
                horizontal: false,
                color_rgba: col,
            });
        }

        inject_trendline_for_category_series(
            spec,
            overrides,
            si,
            ser,
            slot_w,
            &p_scale,
            &s_scale_opt,
            plan,
        );
    }

    if let (Some(ov_ref), Some(ws)) = (overrides, whisker_strokes) {
        let mut ser_whisker_strokes: Vec<Option<ChartStrokeStyle>> = Vec::new();
        for (si, ser) in spec.series.iter().enumerate() {
            let count = compute_series_error_spans(Some(ov_ref), si, ser).len();
            let st = ov_ref
                .series_override(si)
                .and_then(|ov| ov.error_bar_stroke.clone());
            for _ in 0..count {
                ser_whisker_strokes.push(st.clone());
            }
        }
        let added = plan.whiskers.len().saturating_sub(before_whiskers);
        for idx in 0..added {
            let st = ser_whisker_strokes.get(idx).cloned().flatten();
            if let Some(ref s) = st {
                plan.whiskers[before_whiskers + idx].color_rgba = s.color_rgba;
            }
            ws.push(st);
        }
    }

    (p_scale, s_scale_opt)
}

#[allow(clippy::too_many_arguments)]
fn inject_trendline_for_category_series(
    spec: &ChartSpec,
    overrides: Option<&ChartStyleOverrides>,
    si: usize,
    ser: &ChartSeries,
    slot_w: f32,
    p_scale: &ResolvedAxisScale,
    s_scale_opt: &Option<ResolvedAxisScale>,
    plan: &mut ChartLayoutPlan,
) {
    let xs: Vec<f64> = (0..ser.values.len()).map(|i| (i + 1) as f64).collect();
    if let Some(tr) = solve_series_trendline(ser.trendline, &xs, &ser.values, 28) {
        let scale: &ResolvedAxisScale = match (&ser.axis_role, s_scale_opt.as_ref()) {
            (ChartAxisRole::SecondaryY, Some(sc)) => sc,
            _ => p_scale,
        };
        let screen_pts: Vec<(f32, f32)> = tr
            .sampled_points
            .iter()
            .map(|&(x1, y)| {
                let cx = plan.plot_box.x + (((x1 - 1.0) as f32) + 0.5) * slot_w;
                let cy = plan.plot_box.y + (1.0 - (scale.normalize(y) as f32)) * plan.plot_box.h;
                (cx, cy)
            })
            .collect();
        let td = build_curve_svg_path(&screen_pts, CurveInterpolation::Linear);
        let sov = overrides.and_then(|ov| ov.series_override(si));
        let badge = format_trendline_badge(
            &tr,
            sov.and_then(|s| s.trendline_show_equation),
            sov.and_then(|s| s.trendline_show_r2),
            sov.and_then(|s| s.trendline_label.as_deref()),
        );
        plan.trendlines.push((
            LineAreaPrimitive {
                series_idx: si,
                stroke_path_d: td,
                area_fill_path_d: None,
                color_rgba: series_color(spec, si, ser),
                stroke_width_pt: 1.35,
                dashed: true,
                markers: Vec::new(),
            },
            badge,
        ));
    }
}

/// Solves chart layout with additive [`ChartStyleOverrides`] (100%-stacked bar/column/area,
/// independent secondary right-axis formatting, reference lines, error bars, rotated tick labels,
/// and per-series custom strokes and marker sizes).
pub fn solve_chart_layout_with_overrides(
    spec: &ChartSpec,
    overrides: &ChartStyleOverrides,
    budget: &SecurityBudget,
) -> Result<StyledChartLayoutPlan, BudgetViolation> {
    budget.validate()?;
    spec.validate_budget(budget)?;

    let mut eff = spec.clone();
    let normalized_100_percent = overrides.percent_stacked_100
        && matches!(
            eff.kind,
            ChartKind::ColumnStacked
                | ChartKind::ColumnPercentStacked
                | ChartKind::BarStacked
                | ChartKind::AreaStacked
        )
        || eff.kind == ChartKind::ColumnPercentStacked;

    if normalized_100_percent && eff.primary_y_axis.value_suffix.is_empty() {
        eff.primary_y_axis.value_suffix = "%".to_string();
    }

    if let Some(ref sa) = overrides.secondary_axis {
        if let Some(ref title) = sa.title {
            eff.secondary_y_axis.title = title.clone();
        }
        if sa.min_override.is_some() {
            eff.secondary_y_axis.min_override = sa.min_override;
        }
        if sa.max_override.is_some() {
            eff.secondary_y_axis.max_override = sa.max_override;
        }
        if let Some(ref prefix) = sa.value_prefix {
            eff.secondary_y_axis.value_prefix = prefix.clone();
        }
        if let Some(ref suffix) = sa.value_suffix {
            eff.secondary_y_axis.value_suffix = suffix.clone();
        }
        if let Some(dec) = sa.decimals {
            eff.secondary_y_axis.decimals = dec;
        }
        if let Some(log) = sa.log10_scale {
            eff.secondary_y_axis.log10_scale = log;
        }
    }

    for (si, ser) in eff.series.iter_mut().enumerate() {
        if let Some(ov) = overrides.series_override(si) {
            if let Some(fill) = ov.fill_rgba {
                ser.color_override_rgba = Some(fill);
            }
            if let Some(mk) = ov.marker {
                ser.marker = mk;
            }
            if let Some(eb) = ov.error_bars {
                ser.error_bars = eb;
            }
            if let Some(dl) = ov.show_data_labels {
                ser.show_data_labels = dl;
            }
        }
    }

    let x_angle = if overrides.x_tick_label_angle_deg.is_finite() {
        overrides.x_tick_label_angle_deg.clamp(-90.0, 90.0)
    } else {
        0.0
    };
    let extra_pad_bottom = if x_angle.abs() > 0.5
        && !eff.kind.is_circular()
        && !eff.kind.is_polar_radar()
        && !matches!(eff.kind, ChartKind::BarHorizontal | ChartKind::BarStacked)
    {
        let max_chars = eff
            .categories
            .iter()
            .map(|c| c.chars().count())
            .max()
            .unwrap_or(4)
            .clamp(2, 24);
        let rad = (x_angle.abs() as f64).to_radians();
        (((max_chars as f64) * 4.8 * rad.sin()) as f32).clamp(8.0, 44.0)
    } else {
        0.0
    };

    let has_secondary = eff
        .series
        .iter()
        .any(|s| s.axis_role == ChartAxisRole::SecondaryY)
        || overrides.secondary_axis.is_some();
    let combined_digest = ChartDigest64(eff.compute_digest().0 ^ overrides.compute_digest());
    let (mut plan, mut occ, legend_box) = init_chart_plan(
        &eff,
        Some(overrides),
        combined_digest,
        has_secondary,
        extra_pad_bottom,
    );

    let mut reference_lines = Vec::new();
    let mut whisker_strokes: Vec<Option<ChartStrokeStyle>> = Vec::new();
    let mut primary_y_minor_ticks = Vec::new();
    let mut x_minor_ticks = Vec::new();
    let mut pie_show_leaders = Vec::new();
    let mut donut_center_title_pos = None;

    if !eff.series.is_empty() {
        match eff.kind {
            ChartKind::Pie | ChartKind::Donut => {
                let (leaders, center_title) =
                    layout_pie_or_donut(&eff, Some(overrides), &mut plan, &mut occ);
                pie_show_leaders = leaders;
                donut_center_title_pos = center_title;
            }
            ChartKind::Radar => {
                layout_radar(&eff, Some(overrides), &mut plan, &mut occ);
            }
            ChartKind::BarHorizontal | ChartKind::BarStacked => {
                let x_scale = layout_horizontal_bars_core(
                    &eff,
                    Some(overrides),
                    normalized_100_percent,
                    &mut plan,
                    &mut occ,
                    Some(&mut whisker_strokes),
                );
                x_minor_ticks = collect_minor_tick_positions(&x_scale, plan.plot_box, true);
                for rl in overrides.reference_lines.iter().take(64) {
                    if !rl.value.is_finite() {
                        continue;
                    }
                    let rx =
                        plan.plot_box.x + (x_scale.normalize(rl.value) as f32) * plan.plot_box.w;
                    let label = if rl.show_label {
                        rl.label.clone()
                    } else {
                        String::new()
                    };
                    reference_lines.push(ReferenceLinePrimitive {
                        x1: rx,
                        y1: plan.plot_box.y,
                        x2: rx,
                        y2: plan.plot_box.y + plan.plot_box.h,
                        label,
                        label_x: rx + 3.0,
                        label_y: plan.plot_box.y + 10.0,
                        stroke: rl.stroke.clone(),
                    });
                }
            }
            ChartKind::Scatter | ChartKind::Bubble => {
                let (x_scale, y_scale) = layout_xy_scatter_styled(
                    &eff,
                    overrides,
                    &mut plan,
                    &mut occ,
                    &mut whisker_strokes,
                );
                x_minor_ticks = collect_minor_tick_positions(&x_scale, plan.plot_box, true);
                primary_y_minor_ticks =
                    collect_minor_tick_positions(&y_scale, plan.plot_box, false);
                resolve_horizontal_reference_lines(
                    overrides,
                    &plan.plot_box,
                    &y_scale,
                    None,
                    &mut reference_lines,
                );
            }
            _ => {
                let (p_scale, s_scale_opt) = layout_cartesian_vertical_core(
                    &eff,
                    Some(overrides),
                    has_secondary,
                    normalized_100_percent,
                    &mut plan,
                    &mut occ,
                    Some(&mut whisker_strokes),
                );
                primary_y_minor_ticks =
                    collect_minor_tick_positions(&p_scale, plan.plot_box, false);
                resolve_horizontal_reference_lines(
                    overrides,
                    &plan.plot_box,
                    &p_scale,
                    s_scale_opt.as_ref(),
                    &mut reference_lines,
                );
            }
        }
    }

    for la in &mut plan.lines_and_areas {
        if let Some(ov) = overrides.series_override(la.series_idx) {
            if let Some(ref st) = ov.stroke {
                la.color_rgba = st.color_rgba;
                la.stroke_width_pt = st.width_pt;
                la.dashed = !st.dash_pattern.is_empty();
            }
            if let Some(ms) = ov.marker_size_pt {
                for mk in &mut la.markers {
                    mk.radius_pt = ms;
                }
            }
            if let Some(mcol) = ov.marker_fill_rgba {
                for mk in &mut la.markers {
                    mk.color_rgba = mcol;
                }
            }
        }
    }

    let line_strokes = plan
        .lines_and_areas
        .iter()
        .map(|la| {
            overrides
                .series_override(la.series_idx)
                .and_then(|ov| ov.stroke.clone())
        })
        .collect();
    let bar_strokes = plan
        .bars
        .iter()
        .map(|b| {
            overrides
                .series_override(b.series_idx)
                .and_then(|ov| ov.stroke.clone())
        })
        .collect();

    Ok(StyledChartLayoutPlan {
        base: plan,
        overrides: overrides.clone(),
        reference_lines,
        line_strokes,
        bar_strokes,
        whisker_strokes,
        x_tick_angle_deg: x_angle,
        normalized_100_percent,
        primary_y_minor_ticks,
        x_minor_ticks,
        legend_box,
        pie_show_leaders,
        donut_center_title_pos,
    })
}

fn resolve_horizontal_reference_lines(
    overrides: &ChartStyleOverrides,
    plot_box: &ChartBoxF32,
    p_scale: &ResolvedAxisScale,
    s_scale_opt: Option<&ResolvedAxisScale>,
    out: &mut Vec<ReferenceLinePrimitive>,
) {
    for rl in overrides.reference_lines.iter().take(64) {
        if !rl.value.is_finite() {
            continue;
        }
        let scale = match (rl.axis, s_scale_opt) {
            (ChartAxisRole::SecondaryY, Some(sc)) => sc,
            _ => p_scale,
        };
        let ny = scale.normalize(rl.value) as f32;
        let ry = plot_box.y + (1.0 - ny) * plot_box.h;
        let label = if rl.show_label {
            rl.label.clone()
        } else {
            String::new()
        };
        let label_x = match rl.axis {
            ChartAxisRole::PrimaryY => plot_box.x + 6.0,
            ChartAxisRole::SecondaryY => (plot_box.x + plot_box.w - 6.0).max(plot_box.x + 6.0),
        };
        out.push(ReferenceLinePrimitive {
            x1: plot_box.x,
            y1: ry,
            x2: plot_box.x + plot_box.w,
            y2: ry,
            label,
            label_x,
            label_y: (ry - 3.0).max(plot_box.y + 8.0),
            stroke: rl.stroke.clone(),
        });
    }
}

fn layout_xy_scatter_styled(
    spec: &ChartSpec,
    overrides: &ChartStyleOverrides,
    plan: &mut ChartLayoutPlan,
    occ: &mut LabelOccupancyBitGrid,
    whisker_strokes: &mut Vec<Option<ChartStrokeStyle>>,
) -> (ResolvedAxisScale, ResolvedAxisScale) {
    let (x_scale, y_scale) = layout_xy_scatter_or_bubble(spec, Some(overrides), plan, occ);
    for (si, ser) in spec.series.iter().enumerate() {
        let col = series_color(spec, si, ser);
        let sov = overrides.series_override(si);
        let err_stroke = sov.and_then(|ov| ov.error_bar_stroke.clone());
        let err_spans = compute_series_error_spans(Some(overrides), si, ser);
        for (i, &(e_lo, e_hi)) in err_spans.iter().enumerate() {
            let xv = ser.x_values.get(i).copied().unwrap_or(i as f64);
            let px = plan.plot_box.x + (x_scale.normalize(xv) as f32) * plan.plot_box.w;
            let y1 = plan.plot_box.y + (1.0 - (y_scale.normalize(e_hi) as f32)) * plan.plot_box.h;
            let y2 = plan.plot_box.y + (1.0 - (y_scale.normalize(e_lo) as f32)) * plan.plot_box.h;
            plan.whiskers.push(ErrorWhiskerPrimitive {
                x1: px,
                y1,
                x2: px,
                y2,
                horizontal: false,
                color_rgba: err_stroke.as_ref().map(|s| s.color_rgba).unwrap_or(col),
            });
            whisker_strokes.push(err_stroke.clone());
        }
        if let Some(x_eb) = sov.and_then(|ov| ov.x_error_bars) {
            let xs: Vec<f64> = (0..ser.values.len())
                .map(|i| ser.x_values.get(i).copied().unwrap_or(i as f64))
                .collect();
            let x_spans = compute_error_bar_intervals_extended(
                &xs,
                x_eb,
                ErrorBarDirection::Both,
                &[],
                &[],
                false,
            );
            for (i, &(x_lo, x_hi)) in x_spans.iter().enumerate() {
                let yv = ser.values.get(i).copied().unwrap_or(0.0);
                let py = plan.plot_box.y + (1.0 - (y_scale.normalize(yv) as f32)) * plan.plot_box.h;
                let x1 = plan.plot_box.x + (x_scale.normalize(x_lo) as f32) * plan.plot_box.w;
                let x2 = plan.plot_box.x + (x_scale.normalize(x_hi) as f32) * plan.plot_box.w;
                plan.whiskers.push(ErrorWhiskerPrimitive {
                    x1,
                    y1: py,
                    x2,
                    y2: py,
                    horizontal: true,
                    color_rgba: err_stroke.as_ref().map(|s| s.color_rgba).unwrap_or(col),
                });
                whisker_strokes.push(err_stroke.clone());
            }
        }
    }
    (x_scale, y_scale)
}
