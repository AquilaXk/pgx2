#![forbid(unsafe_code)]

//! 14-kind vector chart layout engine, LTTB downsampling, trendlines, and SVG emitter.

mod geometry;
mod model;
mod scale_ticks;
mod stats_trend;
mod style_overrides;
mod svg_emitter;
#[doc(hidden)]
pub mod tsch_wire;

#[doc(hidden)]
pub use geometry::{
    naive_pairwise_place_labels, solve_chart_layout_with_overrides, BarPrimitive, ChartBoxF32,
    ErrorWhiskerPrimitive, GridTickLine, LabelOccupancyBitGrid, LegendItemPrimitive,
    LineAreaPrimitive, PieWedgePrimitive, PlacedTextLabel, PointMarkerPrimitive, RadarWebPrimitive,
};
#[doc(hidden)]
pub use geometry::{solve_chart_layout, ChartLayoutPlan};
#[doc(hidden)]
pub use model::{
    AxisConfig, ChartAxisRole, ChartDigest64, ComboSeriesGlyph, CurveInterpolation, ErrorBarSpec,
    MarkerSymbol, SheetCellSpan, TrendlineKind,
};
#[doc(hidden)]
pub use model::{ChartKind, ChartPalette, ChartSeries, ChartSpec, LegendPlacement};
#[doc(hidden)]
pub use scale_ticks::{
    compute_axis_value_bounds, decimate_lttb_with_extrema_bitset, solve_log10_axis,
    solve_nice_linear_axis, solve_synchronized_dual_y_axes, ExtremaKeepBitset, ResolvedAxisScale,
};
#[doc(hidden)]
pub use stats_trend::{
    build_curve_svg_path, compute_error_bar_intervals, solve_series_trendline, ComputedTrendline,
};
#[doc(hidden)]
pub use style_overrides::{
    ChartReferenceLine, ChartStrokeStyle, ChartStyleOverrides, ReferenceLinePrimitive,
    SecondaryAxisOverride, SeriesStyleOverride, StyledChartLayoutPlan,
};
#[doc(hidden)]
pub use svg_emitter::render_chart_standalone_svg;
#[doc(hidden)]
pub use svg_emitter::{
    render_chart_group_svg, render_styled_chart_group_svg, render_styled_chart_standalone_svg,
    rgba_to_hex_and_alpha,
};

use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_table::TableSheetModel;

#[doc(hidden)]
pub fn bind_and_render_chart_svg(
    spec: &mut ChartSpec,
    sheets: &[TableSheetModel],
    ppi: u32,
    budget: &SecurityBudget,
) -> Result<(ChartLayoutPlan, String), BudgetViolation> {
    budget.validate()?;
    if !sheets.is_empty() && spec.has_table_bindings() {
        spec.bind_from_table_sheets(sheets, budget)?;
    }
    let plan = solve_chart_layout(spec, budget)?;
    let svg = render_chart_standalone_svg(&plan, ppi);
    Ok((plan, svg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_calc::{CalcValue, CellCoord};
    use pgx2_table::evaluate_tables_with_calc_dag;

    #[test]
    fn test_dual_axis_combo_synchronized_ticks_and_live_table_binding() {
        let budget = SecurityBudget::strict_default();
        let mut sheet = TableSheetModel::new("분기원장", 5, 3, &budget).unwrap();
        sheet.set_cell_value(CellCoord::new(0, 0), CalcValue::Text("분기".to_string()));
        sheet.set_cell_value(CellCoord::new(0, 1), CalcValue::Text("매출".to_string()));
        sheet.set_cell_value(CellCoord::new(0, 2), CalcValue::Text("마진율".to_string()));

        let rows = [
            ("Q1", 1200.0, 18.5),
            ("Q2", 1650.0, 21.0),
            ("Q3", 1900.0, 23.5),
            ("Q4", 2450.0, 26.0),
        ];
        for (i, (q, rev, margin)) in rows.iter().enumerate() {
            let r = (i as u32) + 1;
            sheet.set_cell_value(CellCoord::new(r, 0), CalcValue::Text((*q).to_string()));
            sheet.set_cell_value(CellCoord::new(r, 1), CalcValue::Number(*rev));
            sheet.set_cell_value(CellCoord::new(r, 2), CalcValue::Number(*margin));
        }
        let mut sheets = vec![sheet];
        evaluate_tables_with_calc_dag(&mut sheets, &budget).unwrap();

        let mut chart =
            ChartSpec::new("매출 및 영업이익률", ChartKind::DualAxisCombo, 480.0, 300.0);
        chart.category_binding = SheetCellSpan::parse_qualified_a1("'분기원장'::A2:A5");
        chart.primary_y_axis.value_prefix = "₩".to_string();
        chart.secondary_y_axis.value_suffix = "%".to_string();
        chart.secondary_y_axis.decimals = 1;

        let s_rev = ChartSeries::from_table_range("매출액", "'분기원장'::B2:B5")
            .unwrap()
            .with_data_labels(true)
            .with_trendline(TrendlineKind::LinearOls);
        let s_mgn = ChartSeries::from_table_range("이익률", "'분기원장'::C2:C5")
            .unwrap()
            .on_secondary_axis(ComboSeriesGlyph::Line)
            .with_smooth_curve()
            .with_data_labels(true);
        chart.series = vec![s_rev, s_mgn];

        let (plan, svg) = bind_and_render_chart_svg(&mut chart, &sheets, 96, &budget).unwrap();
        assert_eq!(plan.primary_y_ticks.len(), plan.secondary_y_ticks.len());
        assert_eq!(plan.bars.len(), 4);
        assert_eq!(plan.lines_and_areas.len(), 1);
        assert_eq!(plan.trendlines.len(), 1);
        assert!(svg.contains("매출 및 영업이익률"));
        assert!(svg.contains("pgx2-chart-bar"));
        assert!(svg.contains("pgx2-chart-line"));
        assert!(svg.contains("R²="));
    }

    #[test]
    fn test_lttb_extrema_bitset_preserves_spikes_and_bitgrid_prevents_overlap() {
        let mut pts = Vec::with_capacity(2000);
        for i in 0..2000usize {
            let x = i as f64;
            let mut y = ((i as f64) * 0.02).sin() * 10.0 + 50.0;
            if i == 777 {
                y = 250.0;
            }
            if i == 1333 {
                y = -120.0;
            }
            pts.push((x, y));
        }
        let (decimated, bitset) = decimate_lttb_with_extrema_bitset(&pts, 128);
        assert!(bitset.is_kept(777));
        assert!(bitset.is_kept(1333));
        assert!(decimated.iter().any(|p| (p.1 - 250.0).abs() < 1e-9));
        assert!(decimated.iter().any(|p| (p.1 - (-120.0)).abs() < 1e-9));
        assert!(decimated.len() <= 135);

        let mut grid = LabelOccupancyBitGrid::new(400.0, 300.0, 4.0);
        let mut placed = Vec::new();
        for k in 0..12usize {
            if let Some(r) = grid.try_place_nudged(180.0 + (k as f32) * 2.0, 140.0, 44.0, 14.0) {
                placed.push(r);
            }
        }
        assert!(placed.len() >= 2);
        for i in 0..placed.len() {
            for j in (i + 1)..placed.len() {
                assert!(!placed[i].intersects(&placed[j]));
            }
        }
    }

    #[test]
    fn test_donut_radar_stacked_scatter_bubble_and_budget_b018() {
        let budget = SecurityBudget::strict_default();
        for kind in [
            ChartKind::ColumnStacked,
            ChartKind::ColumnPercentStacked,
            ChartKind::BarHorizontal,
            ChartKind::BarStacked,
            ChartKind::AreaStacked,
            ChartKind::Pie,
            ChartKind::Donut,
            ChartKind::Radar,
            ChartKind::Scatter,
            ChartKind::Bubble,
        ] {
            let mut spec = ChartSpec::new("다목적 차트", kind, 420.0, 260.0);
            spec.categories = vec![
                "서울".to_string(),
                "부산".to_string(),
                "대전".to_string(),
                "광주".to_string(),
            ];
            let mut s1 = ChartSeries::new("시리즈 A", vec![45.0, 30.0, 65.0, 50.0]);
            s1.x_values = vec![10.0, 20.0, 35.0, 50.0];
            s1.bubble_sizes = vec![15.0, 40.0, 25.0, 60.0];
            s1.error_bars = ErrorBarSpec::Percentage(10.0);
            let mut s2 = ChartSeries::new("시리즈 B", vec![25.0, 40.0, 20.0, 35.0]);
            s2.x_values = vec![12.0, 24.0, 38.0, 52.0];
            s2.bubble_sizes = vec![20.0, 30.0, 50.0, 20.0];
            spec.series = vec![s1, s2];

            let plan = solve_chart_layout(&spec, &budget).unwrap();
            let svg = render_chart_standalone_svg(&plan, 144);
            assert!(svg.contains("data-dpi=\"144\""));
            assert!(svg.contains(kind.canonical_name()));
        }

        let mut tiny_budget = SecurityBudget::strict_default();
        tiny_budget = tiny_budget.with_max_chart_data_points(8);
        let mut big = ChartSpec::new("OverBudget", ChartKind::Line, 300.0, 200.0);
        big.series.push(ChartSeries::new("Big", vec![1.0; 16]));
        let err = solve_chart_layout(&big, &tiny_budget).unwrap_err();
        assert_eq!(err.code(), "PGX2-B018");
    }
}
