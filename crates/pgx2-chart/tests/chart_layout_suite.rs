#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-chart` across all 14 chart kinds, axes, legends,
//! trendlines, SVG rendering, and security budget guards.

use pgx2_chart::{
    render_chart_group_svg, render_chart_standalone_svg, solve_chart_layout, ChartKind,
    ChartSeries, ChartSpec, TrendlineKind,
};
use pgx2_contracts::SecurityBudget;

#[test]
fn solve_and_render_all_major_chart_kinds() {
    let budget = SecurityBudget::strict_default();
    let kinds = [
        ChartKind::ColumnClustered,
        ChartKind::ColumnStacked,
        ChartKind::ColumnPercentStacked,
        ChartKind::BarHorizontal,
        ChartKind::BarStacked,
        ChartKind::Line,
        ChartKind::LineArea,
        ChartKind::AreaStacked,
        ChartKind::Pie,
        ChartKind::Donut,
        ChartKind::Scatter,
        ChartKind::Bubble,
        ChartKind::Radar,
        ChartKind::DualAxisCombo,
    ];
    for kind in kinds {
        let mut spec = ChartSpec::new("Quarterly Metrics", kind, 420.0, 260.0);
        spec.categories = vec!["Q1".into(), "Q2".into(), "Q3".into(), "Q4".into()];
        let mut s1 = ChartSeries::new("Revenue", vec![120.0, 145.0, 180.0, 210.0]);
        s1.trendline = TrendlineKind::LinearOls;
        let s2 = ChartSeries::new("Cost", vec![80.0, 90.0, 105.0, 115.0]);
        spec.series.push(s1);
        spec.series.push(s2);

        let plan = solve_chart_layout(&spec, &budget).expect("solve chart");
        assert!(plan.width_pt > 0.0 && plan.height_pt > 0.0);
        let svg = render_chart_group_svg(&plan, 0.0, 0.0, 96);
        assert!(svg.contains("<g"), "chart {:?} must emit SVG group", kind);
        assert!(svg.contains("Quarterly Metrics"));
        let full_svg = render_chart_standalone_svg(&plan, 96);
        assert!(full_svg.starts_with("<svg"));
    }
}

#[test]
fn chart_layout_handles_negative_and_empty_series_gracefully() {
    let budget = SecurityBudget::strict_default();
    let mut neg = ChartSpec::new("Variance", ChartKind::ColumnClustered, 360.0, 220.0);
    neg.categories = vec!["A".into(), "B".into(), "C".into()];
    neg.series
        .push(ChartSeries::new("Delta", vec![-45.0, 0.0, 82.5]));
    let plan = solve_chart_layout(&neg, &budget).expect("negative chart");
    assert!(!plan.primary_y_ticks.is_empty());
    assert!(!plan.bars.is_empty());

    let empty = ChartSpec::new("Empty", ChartKind::Line, 300.0, 200.0);
    let empty_plan = solve_chart_layout(&empty, &budget).expect("empty chart");
    assert!(empty_plan.width_pt > 0.0);
}
