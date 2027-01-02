#![forbid(unsafe_code)]

//! Additive chart styling overrides, reference lines, secondary-axis formatting, and styled layout plan.

use crate::geometry::{ChartBoxF32, ChartLayoutPlan, LineAreaPrimitive};
use crate::model::{ChartAxisRole, ErrorBarSpec, MarkerSymbol};
use pgx2_contracts::fnv1a64_fingerprint;

/// Single color stop inside a decoded chart linear gradient fill.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChartGradientStop {
    /// Stop position in `[0.0, 1.0]`.
    pub(crate) fraction: f32,
    /// Packed `0xRRGGBBAA` stop color.
    pub(crate) color_rgba: u32,
}

/// Multi-stop linear gradient fill decoded from `TSD.GradientArchive`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChartLinearGradient {
    /// Gradient angle in degrees (`90.0` = top-to-bottom).
    pub(crate) angle_deg: f32,
    /// Overall gradient opacity in `[0.0, 1.0]`.
    pub(crate) opacity: f32,
    /// Ordered color stops (at least two stops for a gradient).
    pub(crate) stops: Vec<ChartGradientStop>,
}

/// Decoded `TSK.FormatStructArchive` numeric formatting specification for axes and value labels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TschNumberFormat {
    /// Native `TSK` format type code (`256`=Number, `257`=Currency, `258`=Percent, `259`=Scientific).
    pub(crate) format_type: u32,
    /// Optional prefix string such as currency symbol (`"$"`, `"₩"`, `"€"`).
    pub(crate) prefix: String,
    /// Optional suffix string such as `"%"`.
    pub(crate) suffix: String,
    /// Explicit decimal places (`None` means automatic precision).
    pub(crate) decimals: Option<u8>,
    /// Whether to emit thousands grouping separators.
    pub(crate) show_thousands_separator: bool,
    /// Whether values represent percentages (`format_type == 258`).
    pub(crate) is_percentage: bool,
    /// Whether values should render in scientific notation (`format_type == 259`).
    pub(crate) is_scientific: bool,
    /// Whether negative values render wrapped in parentheses.
    pub(crate) negative_parens: bool,
}

impl TschNumberFormat {
    /// Formats a numeric axis or series value using this format specification.
    pub(crate) fn format_value(&self, v: f64) -> String {
        let clean = if !v.is_finite() || v.abs() < 1e-11 {
            0.0
        } else {
            v
        };
        let is_neg = clean < 0.0;
        let abs_v = clean.abs();
        let body = if self.is_scientific {
            let prec = self.decimals.unwrap_or(2) as usize;
            format!("{:.prec$e}", abs_v, prec = prec)
        } else {
            let raw = match self.decimals {
                Some(dec) => format!("{:.prec$}", abs_v, prec = dec as usize),
                None => {
                    if (abs_v - abs_v.round()).abs() < 1e-6 {
                        format!("{:.0}", abs_v.round())
                    } else {
                        let s = format!("{:.2}", abs_v);
                        s.trim_end_matches('0').trim_end_matches('.').to_string()
                    }
                }
            };
            if self.show_thousands_separator {
                insert_thousands_commas(&raw)
            } else {
                raw
            }
        };
        if is_neg && self.negative_parens {
            format!("({}{}{})", self.prefix, body, self.suffix)
        } else if is_neg {
            format!("-{}{}{}", self.prefix, body, self.suffix)
        } else {
            format!("{}{}{}", self.prefix, body, self.suffix)
        }
    }

    /// Formats a pie or donut percentage value (already scaled to `0.0..=100.0`).
    pub(crate) fn format_pie_percentage(&self, pct_0_100: f64) -> String {
        let clean = if !pct_0_100.is_finite() || pct_0_100.abs() < 1e-11 {
            0.0
        } else {
            pct_0_100
        };
        let raw = match self.decimals {
            Some(dec) => format!("{:.prec$}", clean, prec = dec as usize),
            None => format!("{:.1}", clean),
        };
        let grouped = if self.show_thousands_separator {
            insert_thousands_commas(&raw)
        } else {
            raw
        };
        let suffix = if self.suffix.is_empty() && self.is_percentage {
            "%"
        } else {
            self.suffix.as_str()
        };
        format!("{}{}{}", self.prefix, grouped, suffix)
    }
}

fn insert_thousands_commas(raw: &str) -> String {
    let (int_part, frac_part) = match raw.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (raw, None),
    };
    let bytes = int_part.as_bytes();
    if bytes.len() <= 3 {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len() + bytes.len() / 3 + 1);
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

/// Native axis tick mark placement relative to the axis line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum AxisTickMarkLocation {
    /// No tick marks.
    #[default]
    None,
    /// Tick marks extend inside the plot area.
    Inside,
    /// Tick marks extend outside the plot area.
    Outside,
    /// Tick marks straddle the axis line symmetrically.
    Centered,
}

impl AxisTickMarkLocation {
    /// Maps native `TSCH` tickmark location codes (`0`=None, `1`=Inside, `2`=Outside, `3`=Centered).
    pub(crate) const fn from_tsch_code(code: u64) -> Self {
        match code {
            1 => Self::Inside,
            2 => Self::Outside,
            3 => Self::Centered,
            _ => Self::None,
        }
    }
}

/// Native error bar whisker direction (`5029.f10`/`f11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ErrorBarDirection {
    /// Symmetric or full negative-to-positive whiskers.
    #[default]
    Both,
    /// Positive-only whisker (`v..=v+pos`).
    PositiveOnly,
    /// Negative-only whisker (`v-neg..=v`).
    NegativeOnly,
}

impl ErrorBarDirection {
    /// Maps native `TSCH` error bar setting code (`0`=Both, `1`=PositiveOnly, `2`=NegativeOnly).
    pub(crate) const fn from_tsch_code(code: u64) -> Self {
        match code {
            1 => Self::PositiveOnly,
            2 => Self::NegativeOnly,
            _ => Self::Both,
        }
    }
}

/// Stroke specification for chart borders, axes, gridlines, series, error bars, and reference lines.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ChartStrokeStyle {
    /// Packed `0xRRGGBBAA` stroke color.
    pub color_rgba: u32,
    /// Stroke width in points.
    pub width_pt: f32,
    /// Optional SVG dash pattern in points (empty means solid).
    pub dash_pattern: Vec<f32>,
    /// Multiplier opacity in `[0.0, 1.0]`.
    pub opacity: f32,
}

impl Default for ChartStrokeStyle {
    fn default() -> Self {
        Self {
            color_rgba: 0x3341_55FF,
            width_pt: 1.0,
            dash_pattern: Vec::new(),
            opacity: 1.0,
        }
    }
}

impl ChartStrokeStyle {
    /// Constructs a solid stroke with the given color and width.
    pub fn solid(color_rgba: u32, width_pt: f32) -> Self {
        Self {
            color_rgba,
            width_pt: width_pt.max(0.0),
            dash_pattern: Vec::new(),
            opacity: 1.0,
        }
    }

    /// Constructs a dashed stroke with the given color, width, and dash lengths.
    pub fn dashed(color_rgba: u32, width_pt: f32, dash_pattern: Vec<f32>) -> Self {
        Self {
            color_rgba,
            width_pt: width_pt.max(0.0),
            dash_pattern,
            opacity: 1.0,
        }
    }

    /// Sets stroke opacity clamped to `[0.0, 1.0]`.
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Formats the dash pattern for SVG `stroke-dasharray`, returning `None` for solid lines.
    pub fn svg_dasharray(&self) -> Option<String> {
        if self.dash_pattern.is_empty() {
            return None;
        }
        let mut parts = Vec::with_capacity(self.dash_pattern.len());
        for &d in &self.dash_pattern {
            if d.is_finite() && d > 0.0 {
                parts.push(format!("{:.2}", d));
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        }
    }
}

/// Per-series visual and statistical overrides (fill, stroke, markers, and error bars).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SeriesStyleOverride {
    /// Zero-based index of the target series in `ChartSpec::series`.
    pub series_index: usize,
    /// Optional fill color override (`0xRRGGBBAA`).
    pub fill_rgba: Option<u32>,
    /// Optional stroke style override for line, area boundary, bar outline, or radar polygon.
    pub stroke: Option<ChartStrokeStyle>,
    /// Optional marker symbol override.
    pub marker: Option<MarkerSymbol>,
    /// Optional marker radius in points.
    pub marker_size_pt: Option<f32>,
    /// Optional marker fill color override (`0xRRGGBBAA`).
    pub marker_fill_rgba: Option<u32>,
    /// Optional error bar specification overriding `ChartSeries::error_bars`.
    pub error_bars: Option<ErrorBarSpec>,
    /// Optional stroke style for error bar whiskers and caps.
    pub error_bar_stroke: Option<ChartStrokeStyle>,
    /// Optional data-label visibility override.
    pub show_data_labels: Option<bool>,
    /// Optional multi-stop linear gradient fill preserved from `TSD.GradientArchive`.
    pub(crate) fill_gradient: Option<ChartLinearGradient>,
    /// Optional per-slice pie or donut wedge explosion ratio in `[0.0, 0.35]`.
    pub(crate) pie_wedge_explosion: Option<f32>,
    /// Optional per-slice callout/leader line visibility (`5029.f45`).
    pub(crate) show_callout_line: Option<bool>,
    /// Optional pie/donut slice name label visibility (`5029.f31`/`f43`).
    pub(crate) show_pie_series_name: Option<bool>,
    /// Optional pie/donut wedge value/percentage visibility (`5029.f44`).
    pub(crate) show_pie_value_label: Option<bool>,
    /// Optional Cartesian value-label number format (`5029.f98`/`f21`).
    pub(crate) value_label_format: Option<TschNumberFormat>,
    /// Optional pie/donut wedge number format (`5029.f99`/`f22`/`f25`).
    pub(crate) pie_label_format: Option<TschNumberFormat>,
    /// Optional trendline equation visibility (`5029.f59`).
    pub(crate) trendline_show_equation: Option<bool>,
    /// Optional trendline R-squared visibility (`5029.f61`).
    pub(crate) trendline_show_r2: Option<bool>,
    /// Optional custom trendline label text (`5029.f54` when `f60` is enabled).
    pub(crate) trendline_label: Option<String>,
    /// Optional whisker direction (`Both`, `PositiveOnly`, `NegativeOnly`).
    pub(crate) error_bar_direction: ErrorBarDirection,
    /// Optional custom per-point negative error bar magnitudes (`5029.f2`).
    pub(crate) custom_error_neg: Vec<f64>,
    /// Optional custom per-point positive error bar magnitudes (`5029.f4`).
    pub(crate) custom_error_pos: Vec<f64>,
    /// Optional standard-error mode flag (`5029.f14 == 3`).
    pub(crate) error_bar_std_error: bool,
    /// Optional scatter/bubble horizontal X error bar specification (`5029.f28`).
    pub(crate) x_error_bars: Option<ErrorBarSpec>,
}

impl SeriesStyleOverride {
    /// Creates an empty override targeting `series_index`.
    pub fn for_series(series_index: usize) -> Self {
        Self {
            series_index,
            ..Self::default()
        }
    }

    /// Sets a custom fill color.
    pub fn with_fill(mut self, rgba: u32) -> Self {
        self.fill_rgba = Some(rgba);
        self
    }

    /// Sets a custom stroke style.
    pub fn with_stroke(mut self, stroke: ChartStrokeStyle) -> Self {
        self.stroke = Some(stroke);
        self
    }

    /// Sets a custom marker symbol and radius in points.
    pub fn with_marker(mut self, symbol: MarkerSymbol, size_pt: f32) -> Self {
        self.marker = Some(symbol);
        self.marker_size_pt = Some(size_pt.clamp(1.0, 24.0));
        self
    }

    /// Sets error bars and optional whisker stroke.
    pub fn with_error_bars(mut self, spec: ErrorBarSpec, stroke: Option<ChartStrokeStyle>) -> Self {
        self.error_bars = Some(spec);
        self.error_bar_stroke = stroke;
        self
    }
}

/// Reference line drawn across the plot area at a fixed axis value.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ChartReferenceLine {
    /// Data value along the target axis where the reference line is anchored.
    pub value: f64,
    /// Optional display label for the reference line.
    pub label: String,
    /// Stroke styling for the reference line.
    pub stroke: ChartStrokeStyle,
    /// Axis against which `value` is scaled.
    pub axis: ChartAxisRole,
    /// Whether to emit the reference-line label next to the line.
    pub show_label: bool,
}

impl ChartReferenceLine {
    /// Constructs a reference line on the specified value axis.
    pub fn new(value: f64, label: impl Into<String>, axis: ChartAxisRole) -> Self {
        Self {
            value,
            label: label.into(),
            stroke: ChartStrokeStyle::dashed(0xDC26_26FF, 1.2, vec![5.0, 3.0]),
            axis,
            show_label: true,
        }
    }

    /// Overrides the stroke style of this reference line.
    pub fn with_stroke(mut self, stroke: ChartStrokeStyle) -> Self {
        self.stroke = stroke;
        self
    }

    /// Controls whether the text label is emitted.
    pub fn with_show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }
}

/// Secondary right-axis override controls for dual-axis combo charts.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SecondaryAxisOverride {
    /// Optional axis title displayed along the right edge.
    pub title: Option<String>,
    /// Optional explicit minimum axis bound.
    pub min_override: Option<f64>,
    /// Optional explicit maximum axis bound.
    pub max_override: Option<f64>,
    /// Optional tick label prefix (for example `"$"` or `"₩"`).
    pub value_prefix: Option<String>,
    /// Optional tick label suffix (for example `"%"`).
    pub value_suffix: Option<String>,
    /// Optional decimal precision for tick and data labels.
    pub decimals: Option<u8>,
    /// Optional logarithmic base-10 scale flag.
    pub log10_scale: Option<bool>,
}

impl SecondaryAxisOverride {
    /// Constructs an empty secondary-axis override.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the secondary axis title.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets explicit min and max bounds.
    pub fn with_bounds(mut self, min_val: f64, max_val: f64) -> Self {
        self.min_override = Some(min_val);
        self.max_override = Some(max_val);
        self
    }

    /// Sets tick formatting prefix, suffix, and decimal digits.
    pub fn with_format(
        mut self,
        prefix: impl Into<String>,
        suffix: impl Into<String>,
        decimals: u8,
    ) -> Self {
        self.value_prefix = Some(prefix.into());
        self.value_suffix = Some(suffix.into());
        self.decimals = Some(decimals);
        self
    }
}

/// Additive chart-level style, axis, reference-line, and normalization overrides.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChartStyleOverrides {
    /// Optional outer chart background fill color (`0xRRGGBBAA`).
    pub background_fill_rgba: Option<u32>,
    /// Optional inner plot-area background fill color (`0xRRGGBBAA`).
    pub plot_background_fill_rgba: Option<u32>,
    /// Optional outer chart border stroke.
    pub border_stroke: Option<ChartStrokeStyle>,
    /// Optional custom font family stack used for titles, labels, and legend.
    pub font_family: Option<String>,
    /// Optional chart title font size in points.
    pub title_font_size_pt: Option<f32>,
    /// Optional chart subtitle font size in points.
    pub subtitle_font_size_pt: Option<f32>,
    /// Optional axis tick and axis title font size in points.
    pub axis_label_font_size_pt: Option<f32>,
    /// Optional legend label font size in points.
    pub legend_font_size_pt: Option<f32>,
    /// Optional title text color (`0xRRGGBBAA`).
    pub title_color_rgba: Option<u32>,
    /// Optional axis line stroke override.
    pub axis_stroke: Option<ChartStrokeStyle>,
    /// Optional major gridline stroke override.
    pub gridline_stroke: Option<ChartStrokeStyle>,
    /// Per-series visual and error-bar overrides.
    pub series_overrides: Vec<SeriesStyleOverride>,
    /// Reference lines anchored to primary or secondary value axes.
    pub reference_lines: Vec<ChartReferenceLine>,
    /// Rotation angle in degrees for X-axis tick labels (`[-90.0, 90.0]`).
    pub x_tick_label_angle_deg: f32,
    /// Optional secondary right-axis title, bounds, and formatting overrides.
    pub secondary_axis: Option<SecondaryAxisOverride>,
    /// When `true`, normalizes stacked column, horizontal bar, and area charts to 100%.
    pub percent_stacked_100: bool,
    /// Optional native `TSCH` legend geometry `(lx, ly, lw, lh)` relative to plot center in points.
    pub(crate) legend_geometry_pt: Option<(f32, f32, f32, f32)>,
    /// Optional legend background fill (`5024.f1`).
    pub(crate) legend_fill_rgba: Option<u32>,
    /// Optional legend border stroke (`5024.f5`/`f2`).
    pub(crate) legend_border_stroke: Option<ChartStrokeStyle>,
    /// Optional pie/donut start angle rotation in radians (`5023.f19`).
    pub(crate) pie_start_angle_rad: f32,
    /// When `true`, centers the chart title inside a donut hole (`5023.f28`).
    pub(crate) donut_place_title_at_center: bool,
    /// Optional radar chart start angle rotation in radians (`5023.f29`).
    pub(crate) radar_start_angle_rad: f32,
    /// Optional primary Y-axis major tick mark visibility (`5026.f30`).
    pub(crate) show_primary_y_major_ticks: Option<bool>,
    /// Primary Y-axis tick mark placement (`5026.f37`).
    pub(crate) primary_y_tick_location: AxisTickMarkLocation,
    /// Optional secondary Y-axis major tick mark visibility (`5026.f30` on value axis 1).
    pub(crate) show_secondary_y_major_ticks: Option<bool>,
    /// Secondary Y-axis tick mark placement (`5026.f37` on value axis 1).
    pub(crate) secondary_y_tick_location: AxisTickMarkLocation,
    /// Optional X-axis major tick mark visibility (`5026.f29`).
    pub(crate) show_x_major_ticks: Option<bool>,
    /// X-axis tick mark placement (`5026.f36`).
    pub(crate) x_tick_location: AxisTickMarkLocation,
    /// Optional X-axis major gridline visibility (`5026.f27`).
    pub(crate) show_x_major_grid: Option<bool>,
    /// Optional X-axis minor gridline visibility (`5026.f32`).
    pub(crate) show_x_minor_grid: Option<bool>,
    /// Optional minor gridline stroke override (`5026.f23`/`f22`).
    pub(crate) minor_gridline_stroke: Option<ChartStrokeStyle>,
    /// Optional primary Y-axis line visibility (`5026.f25`).
    pub(crate) show_primary_y_axis_line: Option<bool>,
    /// Optional X-axis line visibility (`5026.f24`).
    pub(crate) show_x_axis_line: Option<bool>,
    /// Optional primary Y-axis `TSK.FormatStructArchive` formatter (`5027.f2`).
    pub(crate) primary_y_number_format: Option<TschNumberFormat>,
    /// Optional secondary Y-axis `TSK.FormatStructArchive` formatter (`5027.f2` on value axis 1).
    pub(crate) secondary_y_number_format: Option<TschNumberFormat>,
    /// Optional primary Y-axis step count (`5027.f5`).
    pub(crate) primary_y_step_count: Option<usize>,
}

impl ChartStyleOverrides {
    /// Creates default (empty) overrides.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the outer chart background fill color (`0xRRGGBBAA`).
    pub fn with_background_fill(mut self, rgba: u32) -> Self {
        self.background_fill_rgba = Some(rgba);
        self
    }

    /// Sets the inner plot-area background fill color (`0xRRGGBBAA`).
    pub fn with_plot_background_fill(mut self, rgba: u32) -> Self {
        self.plot_background_fill_rgba = Some(rgba);
        self
    }

    /// Sets the outer chart border stroke.
    pub fn with_border_stroke(mut self, stroke: ChartStrokeStyle) -> Self {
        self.border_stroke = Some(stroke);
        self
    }

    /// Sets custom font family and optional title/axis font sizes in points.
    pub fn with_font(
        mut self,
        family: impl Into<String>,
        title_size_pt: Option<f32>,
        axis_size_pt: Option<f32>,
    ) -> Self {
        self.font_family = Some(family.into());
        self.title_font_size_pt = title_size_pt.map(|s| s.clamp(6.0, 48.0));
        self.axis_label_font_size_pt = axis_size_pt.map(|s| s.clamp(5.0, 28.0));
        self
    }

    /// Appends or replaces a per-series style override.
    pub fn with_series_override(mut self, ov: SeriesStyleOverride) -> Self {
        if let Some(existing) = self
            .series_overrides
            .iter_mut()
            .find(|s| s.series_index == ov.series_index)
        {
            *existing = ov;
        } else {
            self.series_overrides.push(ov);
        }
        self
    }

    /// Appends a reference line.
    pub fn with_reference_line(mut self, line: ChartReferenceLine) -> Self {
        self.reference_lines.push(line);
        self
    }

    /// Sets X-axis tick label rotation angle in degrees, clamped to `[-90.0, 90.0]`.
    pub fn with_x_tick_label_angle(mut self, angle_deg: f32) -> Self {
        self.x_tick_label_angle_deg = if angle_deg.is_finite() {
            angle_deg.clamp(-90.0, 90.0)
        } else {
            0.0
        };
        self
    }

    /// Sets secondary right-axis override configuration.
    pub fn with_secondary_axis(mut self, secondary: SecondaryAxisOverride) -> Self {
        self.secondary_axis = Some(secondary);
        self
    }

    /// Enables or disables 100%-stacked normalization for stacked bar/column/area charts.
    pub fn with_percent_stacked_100(mut self, enabled: bool) -> Self {
        self.percent_stacked_100 = enabled;
        self
    }

    /// Finds a per-series override for `series_idx`, if present.
    pub fn series_override(&self, series_idx: usize) -> Option<&SeriesStyleOverride> {
        self.series_overrides
            .iter()
            .find(|s| s.series_index == series_idx)
    }

    /// Computes a deterministic 64-bit fingerprint of all override fields.
    pub fn compute_digest(&self) -> u64 {
        let mut buf = Vec::with_capacity(256);
        if let Some(bg) = self.background_fill_rgba {
            buf.push(1);
            buf.extend_from_slice(&bg.to_le_bytes());
        }
        if let Some(pbg) = self.plot_background_fill_rgba {
            buf.push(2);
            buf.extend_from_slice(&pbg.to_le_bytes());
        }
        if let Some(ref bs) = self.border_stroke {
            buf.push(3);
            hash_stroke(bs, &mut buf);
        }
        if let Some(ref ff) = self.font_family {
            buf.push(4);
            buf.extend_from_slice(ff.as_bytes());
        }
        if let Some(sz) = self.title_font_size_pt {
            buf.push(5);
            buf.extend_from_slice(&sz.to_bits().to_le_bytes());
        }
        if let Some(sz) = self.axis_label_font_size_pt {
            buf.push(6);
            buf.extend_from_slice(&sz.to_bits().to_le_bytes());
        }
        buf.extend_from_slice(&self.x_tick_label_angle_deg.to_bits().to_le_bytes());
        buf.push(u8::from(self.percent_stacked_100));
        for rl in &self.reference_lines {
            buf.push(7);
            buf.extend_from_slice(&rl.value.to_bits().to_le_bytes());
            buf.extend_from_slice(rl.label.as_bytes());
            buf.push(rl.axis as u8);
            hash_stroke(&rl.stroke, &mut buf);
        }
        for so in &self.series_overrides {
            buf.push(8);
            buf.extend_from_slice(&(so.series_index as u64).to_le_bytes());
            if let Some(f) = so.fill_rgba {
                buf.extend_from_slice(&f.to_le_bytes());
            }
            if let Some(ref st) = so.stroke {
                hash_stroke(st, &mut buf);
            }
            if let Some(we) = so.pie_wedge_explosion {
                buf.push(11);
                buf.extend_from_slice(&we.to_bits().to_le_bytes());
            }
            if let Some(ref g) = so.fill_gradient {
                buf.push(12);
                buf.extend_from_slice(&g.angle_deg.to_bits().to_le_bytes());
                for stop in &g.stops {
                    buf.extend_from_slice(&stop.fraction.to_bits().to_le_bytes());
                    buf.extend_from_slice(&stop.color_rgba.to_le_bytes());
                }
            }
        }
        if let Some(lbg) = self.legend_fill_rgba {
            buf.push(13);
            buf.extend_from_slice(&lbg.to_le_bytes());
        }
        if let Some(ref lbs) = self.legend_border_stroke {
            buf.push(14);
            hash_stroke(lbs, &mut buf);
        }
        buf.extend_from_slice(&self.pie_start_angle_rad.to_bits().to_le_bytes());
        buf.push(u8::from(self.donut_place_title_at_center));
        buf.extend_from_slice(&self.radar_start_angle_rad.to_bits().to_le_bytes());
        if let Some(ref sa) = self.secondary_axis {
            buf.push(9);
            if let Some(ref t) = sa.title {
                buf.extend_from_slice(t.as_bytes());
            }
            if let Some(lo) = sa.min_override {
                buf.extend_from_slice(&lo.to_bits().to_le_bytes());
            }
            if let Some(hi) = sa.max_override {
                buf.extend_from_slice(&hi.to_bits().to_le_bytes());
            }
            if let Some(ref p) = sa.value_prefix {
                buf.extend_from_slice(p.as_bytes());
            }
            if let Some(ref s) = sa.value_suffix {
                buf.extend_from_slice(s.as_bytes());
            }
            if let Some(d) = sa.decimals {
                buf.push(d);
            }
        }
        fnv1a64_fingerprint(&buf)
    }
}

fn hash_stroke(st: &ChartStrokeStyle, buf: &mut Vec<u8>) {
    buf.extend_from_slice(&st.color_rgba.to_le_bytes());
    buf.extend_from_slice(&st.width_pt.to_bits().to_le_bytes());
    buf.extend_from_slice(&st.opacity.to_bits().to_le_bytes());
    for &d in &st.dash_pattern {
        buf.extend_from_slice(&d.to_bits().to_le_bytes());
    }
}

/// Resolved geometric primitive for a chart reference line.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceLinePrimitive {
    /// Start X coordinate in points.
    pub x1: f32,
    /// Start Y coordinate in points.
    pub y1: f32,
    /// End X coordinate in points.
    pub x2: f32,
    /// End Y coordinate in points.
    pub y2: f32,
    /// Label text (empty when hidden).
    pub label: String,
    /// Anchor X coordinate for the label in points.
    pub label_x: f32,
    /// Anchor Y coordinate for the label in points.
    pub label_y: f32,
    /// Resolved stroke style.
    pub stroke: ChartStrokeStyle,
}

/// Extended chart layout plan preserving the base [`ChartLayoutPlan`] plus resolved overrides.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct StyledChartLayoutPlan {
    /// Base geometric chart layout plan.
    pub base: ChartLayoutPlan,
    /// Effective style overrides applied during layout and SVG emission.
    pub overrides: ChartStyleOverrides,
    /// Resolved reference line primitives in plot coordinates.
    pub reference_lines: Vec<ReferenceLinePrimitive>,
    /// Optional per-line/area stroke overrides aligned with `base.lines_and_areas`.
    pub line_strokes: Vec<Option<ChartStrokeStyle>>,
    /// Optional per-bar outline strokes aligned with `base.bars`.
    pub bar_strokes: Vec<Option<ChartStrokeStyle>>,
    /// Optional per-whisker stroke overrides aligned with `base.whiskers`.
    pub whisker_strokes: Vec<Option<ChartStrokeStyle>>,
    /// Resolved X-axis tick label rotation angle in degrees.
    pub x_tick_angle_deg: f32,
    /// Whether 100%-stacked normalization was applied.
    pub normalized_100_percent: bool,
    /// Optional minor Y-axis gridline positions in points.
    pub(crate) primary_y_minor_ticks: Vec<f32>,
    /// Optional minor X-axis gridline positions in points.
    pub(crate) x_minor_ticks: Vec<f32>,
    /// Optional tight bounding box around all legend items for background/border rendering.
    pub(crate) legend_box: Option<ChartBoxF32>,
    /// Per-wedge leader/callout visibility aligned with `base.pie_wedges`.
    pub(crate) pie_show_leaders: Vec<bool>,
    /// Optional center coordinates for donut center-placed title (`5023.f28`).
    pub(crate) donut_center_title_pos: Option<(f32, f32)>,
}

impl StyledChartLayoutPlan {
    /// Returns the resolved line primitives from the underlying base plan.
    pub fn lines_and_areas(&self) -> &[LineAreaPrimitive] {
        &self.base.lines_and_areas
    }
}
