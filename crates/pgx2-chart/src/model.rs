#![forbid(unsafe_code)]

use pgx2_calc::{col_letters_to_index, CalcValue, CellCoord};
use pgx2_contracts::{fnv1a64_fingerprint, BudgetViolation, SecurityBudget};
use pgx2_table::TableSheetModel;

/// Enumerates `ChartKind` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    ColumnClustered = 0,
    ColumnStacked = 1,
    ColumnPercentStacked = 2,
    BarHorizontal = 3,
    BarStacked = 4,
    Line = 5,
    LineArea = 6,
    AreaStacked = 7,
    Pie = 8,
    Donut = 9,
    Scatter = 10,
    Bubble = 11,
    Radar = 12,
    DualAxisCombo = 13,
}

impl ChartKind {
    /// Constructs `ChartKind` via `from_code`.
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => ChartKind::ColumnStacked,
            2 => ChartKind::ColumnPercentStacked,
            3 => ChartKind::BarHorizontal,
            4 => ChartKind::BarStacked,
            5 => ChartKind::Line,
            6 => ChartKind::LineArea,
            7 => ChartKind::AreaStacked,
            8 => ChartKind::Pie,
            9 => ChartKind::Donut,
            10 => ChartKind::Scatter,
            11 => ChartKind::Bubble,
            12 => ChartKind::Radar,
            13 => ChartKind::DualAxisCombo,
            _ => ChartKind::ColumnClustered,
        }
    }

    /// Executes `canonical_name` on `ChartKind`.
    pub const fn canonical_name(self) -> &'static str {
        match self {
            ChartKind::ColumnClustered => "column-clustered",
            ChartKind::ColumnStacked => "column-stacked",
            ChartKind::ColumnPercentStacked => "column-percent-stacked",
            ChartKind::BarHorizontal => "bar-horizontal",
            ChartKind::BarStacked => "bar-stacked",
            ChartKind::Line => "line",
            ChartKind::LineArea => "line-area",
            ChartKind::AreaStacked => "area-stacked",
            ChartKind::Pie => "pie",
            ChartKind::Donut => "donut",
            ChartKind::Scatter => "scatter",
            ChartKind::Bubble => "bubble",
            ChartKind::Radar => "radar",
            ChartKind::DualAxisCombo => "dual-axis-combo",
        }
    }

    /// Constructs `ChartKind` via `from_name`.
    pub fn from_name(name: &str) -> Self {
        match name.trim() {
            "column-stacked" => ChartKind::ColumnStacked,
            "column-percent-stacked" => ChartKind::ColumnPercentStacked,
            "bar-horizontal" => ChartKind::BarHorizontal,
            "bar-stacked" => ChartKind::BarStacked,
            "line" => ChartKind::Line,
            "line-area" => ChartKind::LineArea,
            "area-stacked" => ChartKind::AreaStacked,
            "pie" => ChartKind::Pie,
            "donut" => ChartKind::Donut,
            "scatter" => ChartKind::Scatter,
            "bubble" => ChartKind::Bubble,
            "radar" => ChartKind::Radar,
            "dual-axis-combo" => ChartKind::DualAxisCombo,
            _ => ChartKind::ColumnClustered,
        }
    }

    /// Returns whether `ChartKind` satisfies `is_circular`.
    pub const fn is_circular(self) -> bool {
        matches!(self, ChartKind::Pie | ChartKind::Donut)
    }

    /// Returns whether `ChartKind` satisfies `is_polar_radar`.
    pub const fn is_polar_radar(self) -> bool {
        matches!(self, ChartKind::Radar)
    }

    /// Returns whether `ChartKind` satisfies `is_xy_numeric`.
    pub const fn is_xy_numeric(self) -> bool {
        matches!(self, ChartKind::Scatter | ChartKind::Bubble)
    }
}

/// Enumerates `ChartAxisRole` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartAxisRole {
    PrimaryY = 0,
    SecondaryY = 1,
}

impl ChartAxisRole {
    /// Constructs `ChartAxisRole` via `from_code`.
    pub fn from_code(code: u32) -> Self {
        if code == 1 {
            ChartAxisRole::SecondaryY
        } else {
            ChartAxisRole::PrimaryY
        }
    }
}

/// Enumerates `ComboSeriesGlyph` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComboSeriesGlyph {
    Bar = 0,
    Line = 1,
    Area = 2,
}

impl ComboSeriesGlyph {
    /// Constructs `ComboSeriesGlyph` via `from_code`.
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => ComboSeriesGlyph::Line,
            2 => ComboSeriesGlyph::Area,
            _ => ComboSeriesGlyph::Bar,
        }
    }
}

/// Enumerates `MarkerSymbol` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerSymbol {
    None = 0,
    Circle = 1,
    Square = 2,
    Diamond = 3,
    TriangleUp = 4,
    Cross = 5,
}

impl MarkerSymbol {
    /// Constructs `MarkerSymbol` via `from_code`.
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => MarkerSymbol::Circle,
            2 => MarkerSymbol::Square,
            3 => MarkerSymbol::Diamond,
            4 => MarkerSymbol::TriangleUp,
            5 => MarkerSymbol::Cross,
            _ => MarkerSymbol::None,
        }
    }
}

/// Enumerates `CurveInterpolation` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveInterpolation {
    Linear = 0,
    MonotoneCubicHermite = 1,
    StepAfter = 2,
}

impl CurveInterpolation {
    /// Constructs `CurveInterpolation` via `from_code`.
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => CurveInterpolation::MonotoneCubicHermite,
            2 => CurveInterpolation::StepAfter,
            _ => CurveInterpolation::Linear,
        }
    }
}

/// Enumerates `TrendlineKind` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrendlineKind {
    None,
    LinearOls,
    PolynomialDeg2,
    Exponential,
    Logarithmic,
    Power,
    MovingAverage(usize),
}

impl TrendlineKind {
    /// Converts `TrendlineKind` using `to_wire_pair`.
    pub fn to_wire_pair(self) -> (u32, u32) {
        match self {
            TrendlineKind::None => (0, 0),
            TrendlineKind::LinearOls => (1, 0),
            TrendlineKind::PolynomialDeg2 => (2, 2),
            TrendlineKind::Exponential => (3, 0),
            TrendlineKind::Logarithmic => (4, 0),
            TrendlineKind::Power => (5, 0),
            TrendlineKind::MovingAverage(w) => (6, w.max(2) as u32),
        }
    }

    /// Constructs `TrendlineKind` via `from_wire_pair`.
    pub fn from_wire_pair(kind: u32, param: u32) -> Self {
        match kind {
            1 => TrendlineKind::LinearOls,
            2 => TrendlineKind::PolynomialDeg2,
            3 => TrendlineKind::Exponential,
            4 => TrendlineKind::Logarithmic,
            5 => TrendlineKind::Power,
            6 => TrendlineKind::MovingAverage((param as usize).max(2)),
            _ => TrendlineKind::None,
        }
    }
}

/// Enumerates `ErrorBarSpec` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ErrorBarSpec {
    None,
    FixedValue(f64),
    Percentage(f64),
    StdDev(f64),
}

impl ErrorBarSpec {
    /// Converts `ErrorBarSpec` using `to_wire_pair`.
    pub fn to_wire_pair(self) -> (u32, f64) {
        match self {
            ErrorBarSpec::None => (0, 0.0),
            ErrorBarSpec::FixedValue(v) => (1, v),
            ErrorBarSpec::Percentage(p) => (2, p),
            ErrorBarSpec::StdDev(k) => (3, k),
        }
    }

    /// Constructs `ErrorBarSpec` via `from_wire_pair`.
    pub fn from_wire_pair(kind: u32, val: f64) -> Self {
        match kind {
            1 => ErrorBarSpec::FixedValue(val.abs()),
            2 => ErrorBarSpec::Percentage(val.abs()),
            3 => ErrorBarSpec::StdDev(val.abs()),
            _ => ErrorBarSpec::None,
        }
    }
}

/// Enumerates `ChartPalette` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartPalette {
    PagesClassic = 0,
    Oceanic = 1,
    EditorialInk = 2,
    WarmTerracotta = 3,
    ForestEmerald = 4,
    MonochromePrint = 5,
    PastelStudio = 6,
    HighContrastAccessible = 7,
}

impl ChartPalette {
    /// Constructs `ChartPalette` via `from_code`.
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => ChartPalette::Oceanic,
            2 => ChartPalette::EditorialInk,
            3 => ChartPalette::WarmTerracotta,
            4 => ChartPalette::ForestEmerald,
            5 => ChartPalette::MonochromePrint,
            6 => ChartPalette::PastelStudio,
            7 => ChartPalette::HighContrastAccessible,
            _ => ChartPalette::PagesClassic,
        }
    }

    /// Executes `swatches_rgba` on `ChartPalette`.
    pub const fn swatches_rgba(self) -> [u32; 8] {
        match self {
            ChartPalette::PagesClassic => [
                0x2563_EBFF,
                0x16A3_4AFF,
                0xEA58_0CFF,
                0x9333_EAFF,
                0x0891_B2FF,
                0xDC26_26FF,
                0xCA8A_04FF,
                0x4F46_E5FF,
            ],
            ChartPalette::Oceanic => [
                0x0369_A1FF,
                0x0284_C7FF,
                0x0EA5_E9FF,
                0x0D94_88FF,
                0x14B8_A6FF,
                0x1D4E_D8FF,
                0x38BD_F8FF,
                0x1E3A_8AFF,
            ],
            ChartPalette::EditorialInk => [
                0x1E29_3BFF,
                0xB91C_1CFF,
                0x0F76_6EFF,
                0xB453_09FF,
                0x4338_CAFF,
                0x4755_69FF,
                0xBE18_5DFF,
                0x1580_3DFF,
            ],
            ChartPalette::WarmTerracotta => [
                0xC241_0CFF,
                0xD977_06FF,
                0xB91C_1CFF,
                0x9240_0EFF,
                0xEA58_0CFF,
                0xF59E_0BFF,
                0x7835_0FFF,
                0xDC26_26FF,
            ],
            ChartPalette::ForestEmerald => [
                0x1665_34FF,
                0x1580_3DFF,
                0x0D94_88FF,
                0x65A3_0DFF,
                0x0478_57FF,
                0x22C5_5EFF,
                0x115E_59FF,
                0x4D7C_0FFF,
            ],
            ChartPalette::MonochromePrint => [
                0x0F17_2AFF,
                0x3341_55FF,
                0x6474_8BFF,
                0x94A3_B8FF,
                0x1E29_3BFF,
                0x4755_69FF,
                0xCBD5_E1FF,
                0x0206_17FF,
            ],
            ChartPalette::PastelStudio => [
                0x60A5_FAFF,
                0x34D3_99FF,
                0xFB92_3CFF,
                0xC084_FCFF,
                0x38BD_F8FF,
                0xF871_71FF,
                0xFACC_15FF,
                0x818C_F8FF,
            ],
            ChartPalette::HighContrastAccessible => [
                0x005A_B5FF,
                0xDC32_20FF,
                0x009E_73FF,
                0xE69F_00FF,
                0xCC79_A7FF,
                0x56B4_E9FF,
                0xD55E_00FF,
                0x0000_00FF,
            ],
        }
    }

    /// Executes `color_for_index` on `ChartPalette`.
    pub const fn color_for_index(self, idx: usize) -> u32 {
        let s = self.swatches_rgba();
        s[idx & 7]
    }
}

/// Enumerates `LegendPlacement` variants for `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegendPlacement {
    Top = 0,
    Bottom = 1,
    Right = 2,
    Left = 3,
    Hidden = 4,
}

impl LegendPlacement {
    /// Constructs `LegendPlacement` via `from_code`.
    pub fn from_code(code: u32) -> Self {
        match code {
            0 => LegendPlacement::Top,
            2 => LegendPlacement::Right,
            3 => LegendPlacement::Left,
            4 => LegendPlacement::Hidden,
            _ => LegendPlacement::Bottom,
        }
    }
}

/// Represents `AxisConfig` (axis config) in `model`.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisConfig {
    pub title: String,
    pub min_override: Option<f64>,
    pub max_override: Option<f64>,
    pub log10_scale: bool,
    pub show_major_grid: bool,
    pub show_minor_grid: bool,
    pub value_prefix: String,
    pub value_suffix: String,
    pub decimals: u8,
}

impl Default for AxisConfig {
    fn default() -> Self {
        Self {
            title: String::new(),
            min_override: None,
            max_override: None,
            log10_scale: false,
            show_major_grid: true,
            show_minor_grid: false,
            value_prefix: String::new(),
            value_suffix: String::new(),
            decimals: 0,
        }
    }
}

impl AxisConfig {
    /// Executes `format_tick_value` on `AxisConfig`.
    pub fn format_tick_value(&self, v: f64) -> String {
        let clean = if v.abs() < 1e-11 { 0.0 } else { v };
        let num_str = if self.decimals == 0 && (clean - clean.round()).abs() < 1e-6 {
            format_grouped_i64(clean.round() as i64)
        } else {
            format!("{:.prec$}", clean, prec = self.decimals as usize)
        };
        format!("{}{}{}", self.value_prefix, num_str, self.value_suffix)
    }
}

fn format_grouped_i64(val: i64) -> String {
    let neg = val < 0;
    let digits = val.unsigned_abs().to_string();
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(bytes.len() + bytes.len() / 3 + 2);
    if neg {
        out.push('-');
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Represents `SheetCellSpan` (sheet cell span) in `model`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetCellSpan {
    pub table_name: String,
    pub start_row: u32,
    pub start_col: u32,
    pub end_row: u32,
    pub end_col: u32,
}

impl SheetCellSpan {
    /// Creates a new `SheetCellSpan` instance.
    pub fn new(
        table_name: impl Into<String>,
        start_row: u32,
        start_col: u32,
        end_row: u32,
        end_col: u32,
    ) -> Self {
        Self {
            table_name: table_name.into(),
            start_row: start_row.min(end_row),
            start_col: start_col.min(end_col),
            end_row: start_row.max(end_row),
            end_col: start_col.max(end_col),
        }
    }

    /// Executes `parse_qualified_a1` on `SheetCellSpan`.
    pub fn parse_qualified_a1(spec: &str) -> Option<Self> {
        let (tbl_part, range_part) = spec.split_once("::")?;
        let table_name = tbl_part.trim().trim_matches('\'').to_string();
        let (a, b) = match range_part.trim().split_once(':') {
            Some((lhs, rhs)) => (lhs.trim(), rhs.trim()),
            None => (range_part.trim(), range_part.trim()),
        };
        let (sr, sc) = parse_simple_a1_coord(a)?;
        let (er, ec) = parse_simple_a1_coord(b)?;
        Some(Self::new(table_name, sr, sc, er, ec))
    }

    /// Converts `SheetCellSpan` using `to_qualified_a1`.
    pub fn to_qualified_a1(&self) -> String {
        format!(
            "'{}'::{}:{}{}",
            self.table_name,
            format_a1_coord(self.start_row, self.start_col),
            col_letters(self.end_col),
            self.end_row + 1
        )
    }

    /// Executes `cell_coords` on `SheetCellSpan`.
    pub fn cell_coords(&self) -> Vec<CellCoord> {
        let mut out = Vec::new();
        for r in self.start_row..=self.end_row {
            for c in self.start_col..=self.end_col {
                out.push(CellCoord::new(r, c));
            }
        }
        out
    }
}

fn parse_simple_a1_coord(token: &str) -> Option<(u32, u32)> {
    let clean = token.trim().replace('$', "");
    let split_idx = clean.find(|ch: char| ch.is_ascii_digit())?;
    if split_idx == 0 {
        return None;
    }
    let col = col_letters_to_index(&clean[..split_idx])?;
    let row_1based: u32 = clean[split_idx..].parse().ok()?;
    if row_1based == 0 {
        return None;
    }
    Some((row_1based - 1, col))
}

fn col_letters(mut col: u32) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + ((col % 26) as u8)) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn format_a1_coord(row: u32, col: u32) -> String {
    format!("{}{}", col_letters(col), row + 1)
}

/// Represents `ChartSeries` (chart series) in `model`.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSeries {
    pub name: String,
    pub values: Vec<f64>,
    pub x_values: Vec<f64>,
    pub bubble_sizes: Vec<f64>,
    pub axis_role: ChartAxisRole,
    pub combo_glyph: ComboSeriesGlyph,
    pub color_override_rgba: Option<u32>,
    pub marker: MarkerSymbol,
    pub curve: CurveInterpolation,
    pub show_data_labels: bool,
    pub explode_pie_ratio: f32,
    pub trendline: TrendlineKind,
    pub error_bars: ErrorBarSpec,
    pub value_binding: Option<SheetCellSpan>,
    pub x_binding: Option<SheetCellSpan>,
    pub size_binding: Option<SheetCellSpan>,
}

impl ChartSeries {
    /// Creates a new `ChartSeries` instance.
    pub fn new(name: impl Into<String>, values: Vec<f64>) -> Self {
        Self {
            name: name.into(),
            values,
            x_values: Vec::new(),
            bubble_sizes: Vec::new(),
            axis_role: ChartAxisRole::PrimaryY,
            combo_glyph: ComboSeriesGlyph::Bar,
            color_override_rgba: None,
            marker: MarkerSymbol::Circle,
            curve: CurveInterpolation::Linear,
            show_data_labels: false,
            explode_pie_ratio: 0.0,
            trendline: TrendlineKind::None,
            error_bars: ErrorBarSpec::None,
            value_binding: None,
            x_binding: None,
            size_binding: None,
        }
    }

    /// Constructs `ChartSeries` via `from_table_range`.
    pub fn from_table_range(name: impl Into<String>, a1_range: &str) -> Option<Self> {
        let span = SheetCellSpan::parse_qualified_a1(a1_range)?;
        let mut s = Self::new(name, Vec::new());
        s.value_binding = Some(span);
        Some(s)
    }

    /// Executes `on_secondary_axis` on `ChartSeries`.
    pub fn on_secondary_axis(mut self, glyph: ComboSeriesGlyph) -> Self {
        self.axis_role = ChartAxisRole::SecondaryY;
        self.combo_glyph = glyph;
        self
    }

    /// Executes `with_trendline` on `ChartSeries`.
    pub fn with_trendline(mut self, kind: TrendlineKind) -> Self {
        self.trendline = kind;
        self
    }

    /// Executes `with_error_bars` on `ChartSeries`.
    pub fn with_error_bars(mut self, spec: ErrorBarSpec) -> Self {
        self.error_bars = spec;
        self
    }

    /// Executes `with_data_labels` on `ChartSeries`.
    pub fn with_data_labels(mut self, show: bool) -> Self {
        self.show_data_labels = show;
        self
    }

    /// Executes `with_smooth_curve` on `ChartSeries`.
    pub fn with_smooth_curve(mut self) -> Self {
        self.curve = CurveInterpolation::MonotoneCubicHermite;
        self
    }
}

/// Represents `ChartDigest64` (chart digest 64) in `model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChartDigest64(pub u64);

/// Represents `ChartSpec` (chart spec) in `model`.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSpec {
    pub title: String,
    pub subtitle: String,
    pub kind: ChartKind,
    pub width_pt: f32,
    pub height_pt: f32,
    pub palette: ChartPalette,
    pub legend: LegendPlacement,
    pub categories: Vec<String>,
    pub category_binding: Option<SheetCellSpan>,
    pub x_axis: AxisConfig,
    pub primary_y_axis: AxisConfig,
    pub secondary_y_axis: AxisConfig,
    pub donut_inner_ratio: f32,
    pub bar_gap_ratio: f32,
    pub max_lttb_points_per_series: usize,
    pub series: Vec<ChartSeries>,
}

impl Default for ChartSpec {
    fn default() -> Self {
        Self {
            title: String::new(),
            subtitle: String::new(),
            kind: ChartKind::ColumnClustered,
            width_pt: 440.0,
            height_pt: 270.0,
            palette: ChartPalette::PagesClassic,
            legend: LegendPlacement::Bottom,
            categories: Vec::new(),
            category_binding: None,
            x_axis: AxisConfig {
                show_major_grid: false,
                ..AxisConfig::default()
            },
            primary_y_axis: AxisConfig::default(),
            secondary_y_axis: AxisConfig {
                show_major_grid: false,
                ..AxisConfig::default()
            },
            donut_inner_ratio: 0.54,
            bar_gap_ratio: 0.26,
            max_lttb_points_per_series: 512,
            series: Vec::new(),
        }
    }
}

impl ChartSpec {
    /// Creates a new `ChartSpec` instance.
    pub fn new(title: impl Into<String>, kind: ChartKind, width_pt: f32, height_pt: f32) -> Self {
        Self {
            title: title.into(),
            kind,
            width_pt: width_pt.max(120.0),
            height_pt: height_pt.max(90.0),
            ..Self::default()
        }
    }

    /// Executes `total_data_points` on `ChartSpec`.
    pub fn total_data_points(&self) -> usize {
        self.series
            .iter()
            .map(|s| s.values.len().max(s.x_values.len()))
            .sum()
    }

    /// Executes `validate_budget` on `ChartSpec`.
    pub fn validate_budget(&self, budget: &SecurityBudget) -> Result<(), BudgetViolation> {
        budget.check_chart_data_points(self.total_data_points())
    }

    /// Returns whether `ChartSpec` satisfies `has_table_bindings`.
    pub fn has_table_bindings(&self) -> bool {
        self.category_binding.is_some()
            || self.series.iter().any(|s| {
                s.value_binding.is_some() || s.x_binding.is_some() || s.size_binding.is_some()
            })
    }

    /// Executes `bind_from_table_sheets` on `ChartSpec`.
    pub fn bind_from_table_sheets(
        &mut self,
        sheets: &[TableSheetModel],
        budget: &SecurityBudget,
    ) -> Result<usize, BudgetViolation> {
        let mut bound_cells = 0usize;
        if let Some(cat_span) = &self.category_binding {
            if let Some(sh) = find_sheet(sheets, &cat_span.table_name) {
                let coords = cat_span.cell_coords();
                budget.check_chart_data_points(bound_cells.saturating_add(coords.len()))?;
                let mut cats = Vec::with_capacity(coords.len());
                for coord in coords {
                    let disp = sh.formatted_display_at(coord, None);
                    cats.push(if disp.text.is_empty() {
                        sh.get_value(coord).display_text()
                    } else {
                        disp.text
                    });
                    bound_cells += 1;
                }
                self.categories = cats;
            }
        }

        for ser in &mut self.series {
            if let Some(v_span) = &ser.value_binding {
                if let Some(sh) = find_sheet(sheets, &v_span.table_name) {
                    let coords = v_span.cell_coords();
                    budget.check_chart_data_points(bound_cells.saturating_add(coords.len()))?;
                    ser.values = extract_numeric_span(sh, &coords);
                    bound_cells += coords.len();
                }
            }
            if let Some(x_span) = &ser.x_binding {
                if let Some(sh) = find_sheet(sheets, &x_span.table_name) {
                    let coords = x_span.cell_coords();
                    budget.check_chart_data_points(bound_cells.saturating_add(coords.len()))?;
                    ser.x_values = extract_numeric_span(sh, &coords);
                    bound_cells += coords.len();
                }
            }
            if let Some(sz_span) = &ser.size_binding {
                if let Some(sh) = find_sheet(sheets, &sz_span.table_name) {
                    let coords = sz_span.cell_coords();
                    budget.check_chart_data_points(bound_cells.saturating_add(coords.len()))?;
                    ser.bubble_sizes = extract_numeric_span(sh, &coords);
                    bound_cells += coords.len();
                }
            }
        }

        self.validate_budget(budget)?;
        Ok(bound_cells)
    }

    /// Executes `compute_digest` on `ChartSpec`.
    pub fn compute_digest(&self) -> ChartDigest64 {
        let mut buf = Vec::with_capacity(512);
        buf.extend_from_slice(self.title.as_bytes());
        buf.push(0x1F);
        buf.extend_from_slice(self.subtitle.as_bytes());
        buf.push(self.kind as u8);
        buf.push(self.palette as u8);
        buf.push(self.legend as u8);
        buf.extend_from_slice(&self.width_pt.to_bits().to_le_bytes());
        buf.extend_from_slice(&self.height_pt.to_bits().to_le_bytes());
        for c in &self.categories {
            buf.extend_from_slice(c.as_bytes());
            buf.push(0x1E);
        }
        for s in &self.series {
            buf.extend_from_slice(s.name.as_bytes());
            buf.push(s.axis_role as u8);
            buf.push(s.combo_glyph as u8);
            for &v in &s.values {
                let norm = if v == 0.0 { 0.0f64 } else { v };
                buf.extend_from_slice(&norm.to_bits().to_le_bytes());
            }
            for &xv in &s.x_values {
                let norm = if xv == 0.0 { 0.0f64 } else { xv };
                buf.extend_from_slice(&norm.to_bits().to_le_bytes());
            }
        }
        let h1 = fnv1a64_fingerprint(&buf);
        ChartDigest64(h1)
    }
}

fn find_sheet<'a>(sheets: &'a [TableSheetModel], name: &str) -> Option<&'a TableSheetModel> {
    let target = name.trim().trim_matches('\'');
    sheets
        .iter()
        .find(|s| s.name.trim().eq_ignore_ascii_case(target))
}

fn extract_numeric_span(sheet: &TableSheetModel, coords: &[CellCoord]) -> Vec<f64> {
    let mut out = Vec::with_capacity(coords.len());
    for &c in coords {
        let val = match sheet.get_value(c) {
            CalcValue::Number(n) if n.is_finite() => n,
            CalcValue::Bool(b) => {
                if b {
                    1.0
                } else {
                    0.0
                }
            }
            CalcValue::DateSerial(d) if d.is_finite() => d,
            CalcValue::DurationSec(s) if s.is_finite() => s,
            _ => 0.0,
        };
        out.push(val);
    }
    out
}
