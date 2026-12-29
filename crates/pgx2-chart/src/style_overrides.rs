#![forbid(unsafe_code)]

//! Additive chart styling overrides, reference lines, secondary-axis formatting, and styled layout plan.

use crate::geometry::{ChartLayoutPlan, LineAreaPrimitive};
use crate::model::{ChartAxisRole, ErrorBarSpec, MarkerSymbol};
use pgx2_contracts::fnv1a64_fingerprint;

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
        }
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
}

impl StyledChartLayoutPlan {
    /// Returns the resolved line primitives from the underlying base plan.
    pub fn lines_and_areas(&self) -> &[LineAreaPrimitive] {
        &self.base.lines_and_areas
    }
}
