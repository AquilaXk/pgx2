#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-chart`: all 14 chart kinds, nice/log/dual axes,
//! LTTB extrema decimation, trendlines, error bars, label bitgrid collision avoidance, and SVG.

use pgx2_chart::*;
use pgx2_contracts::SecurityBudget;

fn sample_series(name: &str, vals: &[f64]) -> ChartSeries {
    ChartSeries::new(name, vals.to_vec())
}

#[test]
fn all_fourteen_chart_kinds_layout_and_render_valid_svg() {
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
        let mut spec = ChartSpec::new("Chart Test", kind, 420.0, 260.0);
        spec.categories = vec!["Q1".into(), "Q2".into(), "Q3".into(), "Q4".into()];
        let mut s1 = sample_series("Alpha", &[12.0, 24.0, 18.0, 32.0]);
        let mut s2 = sample_series("Beta", &[8.0, 14.0, 22.0, 19.0]);
        if matches!(kind, ChartKind::Scatter | ChartKind::Bubble) {
            s1.x_values = vec![1.0, 2.0, 3.0, 4.0];
            s2.x_values = vec![1.5, 2.5, 3.5, 4.5];
            s1.bubble_sizes = vec![4.0, 9.0, 16.0, 25.0];
            s2.bubble_sizes = vec![6.0, 12.0, 8.0, 20.0];
        }
        if matches!(kind, ChartKind::DualAxisCombo) {
            s2 = s2.on_secondary_axis(ComboSeriesGlyph::Line);
        }
        spec.series = vec![s1, s2];
        let plan = solve_chart_layout(&spec, &budget).unwrap();
        let svg = render_chart_standalone_svg(&plan, 96);
        assert!(svg.contains("<svg"), "kind={:?} missing svg", kind);
        assert!(svg.contains("</svg>"), "kind={:?} missing close svg", kind);
        let grp = render_chart_group_svg(&plan, 10.0, 20.0, 96);
        assert!(grp.contains("<g"), "kind={:?} missing group", kind);
    }
}

#[test]
fn nice_linear_log10_and_synchronized_dual_y_axes_produce_monotonic_ticks() {
    let cfg = AxisConfig::default();
    let lin = solve_nice_linear_axis(0.0, 87.3, 5, true, &cfg);
    assert!(lin.major_ticks.len() >= 3);
    for w in lin.major_ticks.windows(2) {
        assert!(w[1] > w[0]);
    }
    assert!(lin.min_val <= 0.0 && lin.max_val >= 87.3);

    let log = solve_log10_axis(1.0, 10_000.0, &cfg);
    assert!(log.major_ticks.len() >= 4);
    assert!(log.log10_mode);

    let (p, s) = solve_synchronized_dual_y_axes(0.0, 1200.0, &cfg, 0.0, 45.0, &cfg, 5);
    assert_eq!(p.major_ticks.len(), s.major_ticks.len());
}

#[test]
fn lttb_decimation_preserves_endpoints_and_global_extrema() {
    let mut pts = Vec::with_capacity(1000);
    for i in 0..1000usize {
        let x = i as f64;
        let mut y = (x * 0.05).sin() * 20.0;
        if i == 333 {
            y = 500.0;
        }
        if i == 666 {
            y = -400.0;
        }
        pts.push((x, y));
    }
    let (dec, kept) = decimate_lttb_with_extrema_bitset(&pts, 64);
    assert!(dec.len() <= 68);
    assert!(kept.is_kept(0));
    assert!(kept.is_kept(999));
    assert!(kept.is_kept(333));
    assert!(kept.is_kept(666));
}

#[test]
fn trendlines_cover_linear_polynomial_exponential_and_moving_average() {
    let xs = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let ys_lin = vec![3.0, 5.0, 7.0, 9.0, 11.0, 13.0];
    let lin = solve_series_trendline(TrendlineKind::LinearOls, &xs, &ys_lin, 16).unwrap();
    assert!(lin.r_squared.unwrap_or(0.0) > 0.999);
    assert!(!lin.sampled_points.is_empty());

    let ys_quad = vec![1.0, 4.0, 9.0, 16.0, 25.0, 36.0];
    let poly = solve_series_trendline(TrendlineKind::PolynomialDeg2, &xs, &ys_quad, 16).unwrap();
    assert!(poly.r_squared.unwrap_or(0.0) > 0.999);

    let exp = solve_series_trendline(
        TrendlineKind::Exponential,
        &xs,
        &[2.0, 4.0, 8.0, 16.0, 32.0, 64.0],
        16,
    )
    .unwrap();
    assert!(exp.r_squared.unwrap_or(0.0) > 0.99);

    let ma = solve_series_trendline(TrendlineKind::MovingAverage(3), &xs, &ys_lin, 16).unwrap();
    assert!(!ma.sampled_points.is_empty());
}

#[test]
fn error_bar_intervals_handle_fixed_percentage_and_stddev() {
    let vals = [10.0, 20.0, 30.0, 40.0];
    let fixed = compute_error_bar_intervals(&vals, ErrorBarSpec::FixedValue(2.5));
    assert_eq!(fixed.len(), 4);
    assert!((fixed[0].0 - 7.5).abs() < 1e-6 && (fixed[0].1 - 12.5).abs() < 1e-6);

    let pct = compute_error_bar_intervals(&vals, ErrorBarSpec::Percentage(10.0));
    assert!((pct[1].0 - 18.0).abs() < 1e-6 && (pct[1].1 - 22.0).abs() < 1e-6);

    let sd = compute_error_bar_intervals(&vals, ErrorBarSpec::StdDev(1.0));
    assert_eq!(sd.len(), 4);
    assert!(sd[0].1 > sd[0].0);
}

#[test]
fn curve_svg_path_supports_linear_step_and_smooth_interpolation() {
    let pts = [
        (0.0f32, 100.0f32),
        (50.0, 40.0),
        (100.0, 80.0),
        (150.0, 20.0),
    ];
    for interp in [
        CurveInterpolation::Linear,
        CurveInterpolation::MonotoneCubicHermite,
        CurveInterpolation::StepAfter,
    ] {
        let d = build_curve_svg_path(&pts, interp);
        assert!(d.starts_with('M'));
        assert!(d.len() > 10);
    }
}

#[test]
fn label_occupancy_bitgrid_prevents_overlapping_placements() {
    let mut grid = LabelOccupancyBitGrid::new(300.0, 200.0, 4.0);
    let b1 = ChartBoxF32 {
        x: 40.0,
        y: 40.0,
        w: 50.0,
        h: 14.0,
    };
    let b2 = ChartBoxF32 {
        x: 50.0,
        y: 44.0,
        w: 50.0,
        h: 14.0,
    };
    let b3 = ChartBoxF32 {
        x: 150.0,
        y: 120.0,
        w: 50.0,
        h: 14.0,
    };
    assert!(grid.is_rect_free(b1));
    grid.mark_rect(b1);
    assert!(!grid.is_rect_free(b2));
    assert!(grid.is_rect_free(b3));
    assert!(grid.occupied_cell_count() > 0);
}

#[test]
fn chart_digest_and_legend_placements_and_color_formatting() {
    let budget = SecurityBudget::strict_default();
    let mut spec = ChartSpec::new("Digest", ChartKind::Line, 400.0, 240.0);
    spec.categories = vec!["Jan".into(), "Feb".into(), "Mar".into()];
    spec.series = vec![sample_series("S1", &[1.0, 2.0, 3.0])];
    let d1 = spec.compute_digest();
    spec.series[0].values[2] = 9.0;
    let d2 = spec.compute_digest();
    assert_ne!(d1, d2);

    for lp in [
        LegendPlacement::Top,
        LegendPlacement::Bottom,
        LegendPlacement::Right,
        LegendPlacement::Hidden,
    ] {
        spec.legend = lp;
        let plan = solve_chart_layout(&spec, &budget).unwrap();
        assert!(plan.plot_box.w > 50.0 && plan.plot_box.h > 40.0);
    }
    let (hex, alpha) = rgba_to_hex_and_alpha(0x11_22_33_80);
    assert_eq!(hex, "#112233");
    assert!((alpha - (128.0 / 255.0)).abs() < 0.01);
}

#[test]
fn chart_layout_enforces_max_chart_data_points_budget_fail_closed() {
    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_chart_data_points(5);
    let mut spec = ChartSpec::new("TooBig", ChartKind::Line, 400.0, 240.0);
    spec.series = vec![sample_series("S1", &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0])];
    assert!(solve_chart_layout(&spec, &tiny).is_err());
}
