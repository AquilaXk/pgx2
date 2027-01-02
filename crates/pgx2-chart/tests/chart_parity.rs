#![forbid(unsafe_code)]

//! Integration tests for `pgx2-chart` style overrides, upgraded SVG rendering, and native
//! `TSCH.*` (`5002`, `5021`, `5022`, `5024`, `5026`, `5028`, `5030`) wire decoding.

use pgx2_chart::tsch_wire::{
    decode_axis_style_5026, decode_chart_archive_5021, decode_chart_grid_5002,
    decode_chart_style_5022, decode_legend_style_5024, decode_reference_line_style_5030,
    decode_series_style_5028, TschStyleObjectStore, TschWireError, MSG_TSCH_AXIS_STYLE,
    MSG_TSCH_CHART_GRID, MSG_TSCH_CHART_STYLE, MSG_TSCH_LEGEND_STYLE,
    MSG_TSCH_REFERENCE_LINE_STYLE, MSG_TSCH_SERIES_STYLE,
};
use pgx2_chart::{
    render_styled_chart_standalone_svg, solve_chart_layout_with_overrides, ChartAxisRole,
    ChartKind, ChartReferenceLine, ChartSeries, ChartSpec, ChartStrokeStyle, ChartStyleOverrides,
    ComboSeriesGlyph, ErrorBarSpec, LegendPlacement, MarkerSymbol, SecondaryAxisOverride,
    SeriesStyleOverride,
};
use pgx2_contracts::SecurityBudget;

fn write_varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push(((v as u8) & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn push_varint(out: &mut Vec<u8>, field: u32, v: u64) {
    write_varint((field as u64) << 3, out);
    write_varint(v, out);
}

fn push_f32(out: &mut Vec<u8>, field: u32, v: f32) {
    write_varint(((field as u64) << 3) | 5, out);
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_f64(out: &mut Vec<u8>, field: u32, v: f64) {
    write_varint(((field as u64) << 3) | 1, out);
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_bytes(out: &mut Vec<u8>, field: u32, payload: &[u8]) {
    write_varint(((field as u64) << 3) | 2, out);
    write_varint(payload.len() as u64, out);
    out.extend_from_slice(payload);
}

fn encode_ref(oid: u64) -> Vec<u8> {
    let mut buf = Vec::new();
    push_varint(&mut buf, 1, oid);
    buf
}

fn encode_tsp_color(r: f32, g: f32, b: f32, a: f32) -> Vec<u8> {
    let mut buf = Vec::new();
    push_varint(&mut buf, 1, 1);
    push_f32(&mut buf, 3, r);
    push_f32(&mut buf, 4, g);
    push_f32(&mut buf, 5, b);
    push_f32(&mut buf, 6, a);
    buf
}

fn encode_tsd_fill(r: f32, g: f32, b: f32, a: f32) -> Vec<u8> {
    let mut buf = Vec::new();
    push_bytes(&mut buf, 1, &encode_tsp_color(r, g, b, a));
    buf
}

fn encode_tsd_stroke(r: f32, g: f32, b: f32, width_pt: f32, dashes: &[f32]) -> Vec<u8> {
    let mut buf = Vec::new();
    push_bytes(&mut buf, 1, &encode_tsp_color(r, g, b, 1.0));
    push_f32(&mut buf, 2, width_pt);
    let mut pat = Vec::new();
    if dashes.is_empty() {
        push_varint(&mut pat, 1, 1);
    } else {
        push_varint(&mut pat, 1, 0);
        let mut raw = Vec::new();
        for &d in dashes {
            raw.extend_from_slice(&d.to_le_bytes());
        }
        push_bytes(&mut pat, 4, &raw);
    }
    push_bytes(&mut buf, 6, &pat);
    buf
}

fn encode_style_header(name: &str, ident: &str, parent_id: Option<u64>) -> Vec<u8> {
    let mut buf = Vec::new();
    push_bytes(&mut buf, 1, name.as_bytes());
    push_bytes(&mut buf, 2, ident.as_bytes());
    if let Some(pid) = parent_id {
        push_bytes(&mut buf, 3, &encode_ref(pid));
    }
    buf
}

#[test]
fn test_100_percent_stacked_column_bar_and_area_rendering() {
    let budget = SecurityBudget::strict_default();
    let overrides = ChartStyleOverrides::new()
        .with_percent_stacked_100(true)
        .with_background_fill(0xF8FA_FCFF)
        .with_plot_background_fill(0xFFFF_FFFF)
        .with_border_stroke(ChartStrokeStyle::dashed(0x4755_69FF, 1.25, vec![4.0, 2.0]))
        .with_font("Georgia, serif", Some(14.0), Some(9.0));

    for kind in [
        ChartKind::ColumnStacked,
        ChartKind::BarStacked,
        ChartKind::AreaStacked,
    ] {
        let mut spec = ChartSpec::new("Share Mix", kind, 460.0, 280.0);
        spec.categories = vec!["Q1".to_string(), "Q2".to_string(), "Q3".to_string()];
        spec.series = vec![
            ChartSeries::new("Alpha", vec![20.0, 50.0, 10.0]),
            ChartSeries::new("Beta", vec![80.0, 50.0, 30.0]),
        ];
        let styled = solve_chart_layout_with_overrides(&spec, &overrides, &budget).unwrap();
        assert!(styled.normalized_100_percent);
        let svg = render_styled_chart_standalone_svg(&styled, 96);
        assert!(svg.contains("data-percent-100=\"1\""));
        assert!(svg.contains("100%"));
        assert!(svg.contains("Georgia, serif"));
        assert!(svg.contains("pgx2-chart-plot-bg"));
        assert!(svg.contains("stroke-dasharray=\"4.00 2.00\""));
        if kind != ChartKind::AreaStacked {
            assert_eq!(styled.base.bars.len(), 6);
            let q3_sum: f64 = styled
                .base
                .bars
                .iter()
                .filter(|b| b.category_idx == 2)
                .map(|b| b.value)
                .sum();
            assert!((q3_sum - 100.0).abs() < 1e-6);
        } else {
            assert_eq!(styled.base.lines_and_areas.len(), 2);
        }
    }
}

#[test]
fn test_combo_dual_axis_reference_lines_error_bars_and_rotated_ticks() {
    let budget = SecurityBudget::strict_default();
    let mut spec = ChartSpec::new("Revenue vs Margin", ChartKind::DualAxisCombo, 500.0, 320.0);
    spec.categories = vec![
        "January 2026".to_string(),
        "February 2026".to_string(),
        "March 2026".to_string(),
        "April 2026".to_string(),
    ];
    spec.primary_y_axis.title = "Revenue".to_string();
    spec.primary_y_axis.value_prefix = "$".to_string();

    let s1 = ChartSeries::new("Revenue", vec![100.0, 140.0, 180.0, 220.0]);
    let s2 = ChartSeries::new("Margin", vec![12.5, 15.0, 18.2, 21.4])
        .on_secondary_axis(ComboSeriesGlyph::Line)
        .with_smooth_curve();
    spec.series = vec![s1, s2];

    let overrides = ChartStyleOverrides::new()
        .with_x_tick_label_angle(-45.0)
        .with_secondary_axis(
            SecondaryAxisOverride::new()
                .with_title("Operating Margin")
                .with_bounds(0.0, 30.0)
                .with_format("", "%", 1),
        )
        .with_series_override(
            SeriesStyleOverride::for_series(0)
                .with_fill(0x1D4E_D8FF)
                .with_stroke(ChartStrokeStyle::solid(0x1E3A_8AFF, 1.0))
                .with_error_bars(
                    ErrorBarSpec::FixedValue(15.0),
                    Some(ChartStrokeStyle::solid(0x0F17_2AFF, 1.2)),
                ),
        )
        .with_series_override(
            SeriesStyleOverride::for_series(1)
                .with_stroke(ChartStrokeStyle::dashed(0xEA58_0CFF, 2.4, vec![6.0, 3.0]))
                .with_marker(MarkerSymbol::Diamond, 4.5)
                .with_error_bars(ErrorBarSpec::StdDev(1.0), None),
        )
        .with_reference_line(
            ChartReferenceLine::new(150.0, "Revenue Target", ChartAxisRole::PrimaryY)
                .with_stroke(ChartStrokeStyle::dashed(0x16A3_4AFF, 1.5, vec![5.0, 3.0])),
        )
        .with_reference_line(
            ChartReferenceLine::new(20.0, "Margin Goal", ChartAxisRole::SecondaryY)
                .with_stroke(ChartStrokeStyle::dashed(0xDC26_26FF, 1.2, vec![3.0, 2.0])),
        );

    let styled = solve_chart_layout_with_overrides(&spec, &overrides, &budget).unwrap();
    assert_eq!(styled.reference_lines.len(), 2);
    assert_eq!(styled.base.whiskers.len(), 8);
    assert_eq!(styled.base.secondary_y_title, "Operating Margin");
    assert!(styled
        .base
        .secondary_y_ticks
        .iter()
        .any(|t| t.label.ends_with('%')));

    let svg = render_styled_chart_standalone_svg(&styled, 144);
    assert!(svg.contains("pgx2-chart-xtick-rotated"));
    assert!(svg.contains("transform=\"rotate(-45.0"));
    assert!(svg.contains("pgx2-chart-refline"));
    assert!(svg.contains("Revenue Target"));
    assert!(svg.contains("Margin Goal"));
    assert!(svg.contains("pgx2-chart-whisker"));
    assert!(svg.contains("pgx2-chart-whisker-cap"));
    assert!(svg.contains("pgx2-chart-secondary-tick"));
    assert!(svg.contains("Operating Margin"));
}

#[test]
fn test_horizontal_bar_and_scatter_error_bars_and_reflines() {
    let budget = SecurityBudget::strict_default();
    let mut hspec = ChartSpec::new("Horizontal", ChartKind::BarHorizontal, 420.0, 240.0);
    hspec.categories = vec!["North".to_string(), "South".to_string()];
    hspec.series = vec![ChartSeries::new("Units", vec![40.0, 75.0])];
    let hov = ChartStyleOverrides::new()
        .with_series_override(
            SeriesStyleOverride::for_series(0)
                .with_error_bars(ErrorBarSpec::Percentage(10.0), None),
        )
        .with_reference_line(ChartReferenceLine::new(
            60.0,
            "Quota",
            ChartAxisRole::PrimaryY,
        ));
    let hstyled = solve_chart_layout_with_overrides(&hspec, &hov, &budget).unwrap();
    assert_eq!(hstyled.base.whiskers.len(), 2);
    assert!(hstyled.base.whiskers.iter().all(|w| w.horizontal));
    assert_eq!(hstyled.reference_lines.len(), 1);
    let hsvg = render_styled_chart_standalone_svg(&hstyled, 96);
    assert!(hsvg.contains("Quota"));
    assert!(hsvg.contains("pgx2-chart-whisker-cap"));

    let mut sspec = ChartSpec::new("Scatter", ChartKind::Scatter, 420.0, 240.0);
    let mut ser = ChartSeries::new("Samples", vec![10.0, 25.0, 18.0]);
    ser.x_values = vec![1.0, 2.0, 3.0];
    sspec.series = vec![ser];
    let sov = ChartStyleOverrides::new().with_series_override(
        SeriesStyleOverride::for_series(0).with_error_bars(ErrorBarSpec::FixedValue(2.5), None),
    );
    let sstyled = solve_chart_layout_with_overrides(&sspec, &sov, &budget).unwrap();
    assert_eq!(sstyled.base.whiskers.len(), 3);
}

#[test]
fn test_native_tsch_wire_archive_and_style_inheritance_decoding() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut parent_chart_props = Vec::new();
    push_bytes(
        &mut parent_chart_props,
        1,
        &encode_tsd_fill(0.95, 0.96, 0.98, 1.0),
    );
    push_bytes(&mut parent_chart_props, 4, b"Avenir Next");
    push_f32(&mut parent_chart_props, 5, 13.0);
    let mut parent_chart_style = Vec::new();
    push_bytes(
        &mut parent_chart_style,
        1,
        &encode_style_header("Base Chart", "chart-base-chart", None),
    );
    push_bytes(&mut parent_chart_style, 10_000, &parent_chart_props);
    store.insert(100, MSG_TSCH_CHART_STYLE, parent_chart_style);

    let mut child_chart_props = Vec::new();
    push_bytes(
        &mut child_chart_props,
        2,
        &encode_tsd_stroke(0.2, 0.3, 0.4, 1.5, &[]),
    );
    let mut child_chart_style = Vec::new();
    push_bytes(
        &mut child_chart_style,
        1,
        &encode_style_header("Child Chart", "chart-1-chart", Some(100)),
    );
    push_bytes(&mut child_chart_style, 10_000, &child_chart_props);
    store.insert(101, MSG_TSCH_CHART_STYLE, child_chart_style.clone());
    assert!(decode_chart_style_5022(&child_chart_style, &budget)
        .unwrap()
        .border_stroke
        .is_some());

    let mut legend_props = Vec::new();
    push_f32(&mut legend_props, 4, 9.5);
    push_varint(&mut legend_props, 5, 2);
    let mut legend_style = Vec::new();
    push_bytes(
        &mut legend_style,
        1,
        &encode_style_header("Legend", "chart-1-legend", None),
    );
    push_bytes(&mut legend_style, 10_000, &legend_props);
    store.insert(102, MSG_TSCH_LEGEND_STYLE, legend_style.clone());
    assert_eq!(
        decode_legend_style_5024(&legend_style, &budget)
            .unwrap()
            .placement,
        Some(LegendPlacement::Right)
    );

    let mut cat_axis_props = Vec::new();
    push_varint(&mut cat_axis_props, 2, 1);
    push_f32(&mut cat_axis_props, 7, -30.0);
    let mut cat_axis_style = Vec::new();
    push_bytes(
        &mut cat_axis_style,
        1,
        &encode_style_header("CatAxis", "chart-1-categoryaxis_0", None),
    );
    push_bytes(&mut cat_axis_style, 10_000, &cat_axis_props);
    store.insert(103, MSG_TSCH_AXIS_STYLE, cat_axis_style.clone());
    assert_eq!(
        decode_axis_style_5026(&cat_axis_style, &budget)
            .unwrap()
            .tick_label_angle_deg,
        Some(-30.0)
    );

    let mut sec_axis_props = Vec::new();
    push_varint(&mut sec_axis_props, 1, 1);
    push_bytes(&mut sec_axis_props, 3, b"Rate");
    push_f64(&mut sec_axis_props, 8, 0.0);
    push_f64(&mut sec_axis_props, 9, 100.0);
    push_bytes(&mut sec_axis_props, 14, b"%");
    push_varint(&mut sec_axis_props, 15, 1);
    let mut sec_axis_style = Vec::new();
    push_bytes(
        &mut sec_axis_style,
        1,
        &encode_style_header("RightAxis", "chart-1-valueaxis_1", None),
    );
    push_bytes(&mut sec_axis_style, 10_000, &sec_axis_props);
    store.insert(104, MSG_TSCH_AXIS_STYLE, sec_axis_style);

    let mut ser_props = Vec::new();
    push_bytes(&mut ser_props, 1, &encode_tsd_fill(0.1, 0.5, 0.9, 1.0));
    push_bytes(
        &mut ser_props,
        2,
        &encode_tsd_stroke(0.05, 0.25, 0.7, 2.0, &[4.0, 2.0]),
    );
    push_varint(&mut ser_props, 3, 3);
    push_f32(&mut ser_props, 4, 4.0);
    push_varint(&mut ser_props, 5, 2);
    push_f64(&mut ser_props, 6, 5.0);
    let mut ser_style = Vec::new();
    push_bytes(
        &mut ser_style,
        1,
        &encode_style_header("Series 0", "chart-1-series_0", None),
    );
    push_bytes(&mut ser_style, 10_000, &ser_props);
    store.insert(105, MSG_TSCH_SERIES_STYLE, ser_style.clone());
    assert_eq!(
        decode_series_style_5028(&ser_style, &budget)
            .unwrap()
            .marker,
        Some(MarkerSymbol::Diamond)
    );

    let mut ref_props = Vec::new();
    push_f64(&mut ref_props, 1, 75.0);
    push_bytes(&mut ref_props, 2, b"Benchmark");
    push_bytes(
        &mut ref_props,
        3,
        &encode_tsd_stroke(0.85, 0.15, 0.15, 1.2, &[5.0, 3.0]),
    );
    push_varint(&mut ref_props, 4, 0);
    push_varint(&mut ref_props, 5, 1);
    let mut ref_style = Vec::new();
    push_bytes(
        &mut ref_style,
        1,
        &encode_style_header("RefLine", "chart-1-referenceLine_0", None),
    );
    push_bytes(&mut ref_style, 10_000, &ref_props);
    store.insert(106, MSG_TSCH_REFERENCE_LINE_STYLE, ref_style.clone());
    assert_eq!(
        decode_reference_line_style_5030(&ref_style, &budget)
            .unwrap()
            .label,
        "Benchmark"
    );

    let mut grid = Vec::new();
    push_bytes(&mut grid, 1, b"Q1");
    push_bytes(&mut grid, 1, b"Q2");
    push_bytes(&mut grid, 2, b"Sales");
    push_bytes(&mut grid, 2, b"Growth");
    for (a, b) in [(60.0, 12.0), (90.0, 18.5)] {
        let mut rmsg = Vec::new();
        let mut c1 = Vec::new();
        push_f64(&mut c1, 1, a);
        let mut c2 = Vec::new();
        push_f64(&mut c2, 1, b);
        push_bytes(&mut rmsg, 1, &c1);
        push_bytes(&mut rmsg, 1, &c2);
        push_bytes(&mut grid, 3, &rmsg);
    }
    assert_eq!(
        decode_chart_grid_5002(&grid, &budget)
            .unwrap()
            .series_values
            .len(),
        2
    );
    store.insert(200, MSG_TSCH_CHART_GRID, grid);

    let mut model = Vec::new();
    push_bytes(&mut model, 1, b"Native Combo");
    push_bytes(&mut model, 2, b"FY2026");
    push_bytes(&mut model, 4, &encode_ref(200));
    let mut sm0 = Vec::new();
    push_varint(&mut sm0, 1, 0);
    push_varint(&mut sm0, 2, 0);
    let mut sm1 = Vec::new();
    push_varint(&mut sm1, 1, 1);
    push_varint(&mut sm1, 2, 1);
    push_bytes(&mut model, 5, &sm0);
    push_bytes(&mut model, 5, &sm1);

    let mut pos = Vec::new();
    push_f32(&mut pos, 1, 36.0);
    push_f32(&mut pos, 2, 72.0);
    let mut sz = Vec::new();
    push_f32(&mut sz, 1, 480.0);
    push_f32(&mut sz, 2, 300.0);
    let mut geom = Vec::new();
    push_bytes(&mut geom, 1, &pos);
    push_bytes(&mut geom, 2, &sz);
    let mut drawable = Vec::new();
    push_bytes(&mut drawable, 1, &geom);

    let mut chart_archive = Vec::new();
    push_bytes(&mut chart_archive, 1, &drawable);
    push_varint(&mut chart_archive, 2, 15);
    push_bytes(&mut chart_archive, 3, &model);
    push_bytes(&mut chart_archive, 4, &encode_ref(101));
    push_bytes(&mut chart_archive, 5, &encode_ref(102));
    push_bytes(&mut chart_archive, 6, &encode_ref(103));
    push_bytes(&mut chart_archive, 6, &encode_ref(104));
    push_bytes(&mut chart_archive, 7, &encode_ref(105));
    push_bytes(&mut chart_archive, 8, &encode_ref(106));

    let decoded = decode_chart_archive_5021(&chart_archive, &store, &budget).unwrap();
    assert_eq!(decoded.spec.kind, ChartKind::DualAxisCombo);
    assert_eq!(decoded.spec.title, "Native Combo");
    assert_eq!(decoded.spec.legend, LegendPlacement::Right);
    assert_eq!(decoded.x_pt, 36.0);
    assert_eq!(decoded.y_pt, 72.0);
    assert_eq!(
        decoded.overrides.font_family.as_deref(),
        Some("Avenir Next")
    );
    assert!(decoded.overrides.background_fill_rgba.is_some());
    assert!(decoded.overrides.border_stroke.is_some());
    assert_eq!(decoded.overrides.x_tick_label_angle_deg, -30.0);
    assert_eq!(decoded.overrides.reference_lines.len(), 1);
    assert_eq!(decoded.spec.series.len(), 2);
    assert_eq!(decoded.spec.series[1].axis_role, ChartAxisRole::SecondaryY);
    assert_eq!(decoded.spec.series[1].combo_glyph, ComboSeriesGlyph::Line);

    let plan =
        solve_chart_layout_with_overrides(&decoded.spec, &decoded.overrides, &budget).unwrap();
    let svg = render_styled_chart_standalone_svg(&plan, 96);
    assert!(svg.contains("Native Combo"));
    assert!(svg.contains("Benchmark"));
    assert!(svg.contains("Avenir Next"));
}

#[test]
fn test_tsch_wire_rejects_malformed_cyclic_and_overbudget_inputs() {
    let budget = SecurityBudget::strict_default();

    assert!(matches!(
        decode_chart_style_5022(&[0x08, 0xFF, 0xFF], &budget),
        Err(TschWireError::UnexpectedEof)
    ));
    assert!(matches!(
        decode_chart_style_5022(&[0x00, 0x01], &budget),
        Err(TschWireError::ZeroFieldNumber)
    ));
    assert!(matches!(
        decode_chart_style_5022(&[0x0E], &budget),
        Err(TschWireError::InvalidWireType(6))
    ));

    let mut bad_utf8 = Vec::new();
    push_bytes(&mut bad_utf8, 1, &[0xFF, 0xFE, 0xFD]);
    assert!(matches!(
        decode_chart_grid_5002(&bad_utf8, &budget),
        Err(TschWireError::InvalidUtf8)
    ));

    let mut store = TschStyleObjectStore::new();
    let mut s_a = Vec::new();
    push_bytes(&mut s_a, 1, &encode_style_header("A", "a", Some(2)));
    let mut s_b = Vec::new();
    push_bytes(&mut s_b, 1, &encode_style_header("B", "b", Some(1)));
    store.insert(1, MSG_TSCH_CHART_STYLE, s_a);
    store.insert(2, MSG_TSCH_CHART_STYLE, s_b);
    let mut cyc_chart = Vec::new();
    push_bytes(&mut cyc_chart, 4, &encode_ref(1));
    assert!(matches!(
        decode_chart_archive_5021(&cyc_chart, &store, &budget),
        Err(TschWireError::StyleInheritanceCycle { .. })
    ));

    let tiny = SecurityBudget::strict_default().with_max_entry_bytes(8);
    assert!(matches!(
        decode_chart_style_5022(&[0x08; 32], &tiny),
        Err(TschWireError::Budget(_))
    ));

    let tiny_pts = SecurityBudget::strict_default().with_max_chart_data_points(2);
    let mut big_grid = Vec::new();
    for i in 0..5 {
        push_bytes(&mut big_grid, 1, format!("R{}", i).as_bytes());
    }
    assert!(matches!(
        decode_chart_grid_5002(&big_grid, &tiny_pts),
        Err(TschWireError::Budget(_))
    ));

    let ragged_budget = SecurityBudget::strict_default().with_max_chart_data_points(20);
    let mut cell_msg = Vec::new();
    push_f64(&mut cell_msg, 1, 1.0);
    let mut row0 = Vec::new();
    push_bytes(&mut row0, 1, &cell_msg);
    let mut row1 = Vec::new();
    for _ in 0..100 {
        push_bytes(&mut row1, 1, &cell_msg);
    }
    let mut ragged_grid = Vec::new();
    push_bytes(&mut ragged_grid, 3, &row0);
    push_bytes(&mut ragged_grid, 3, &row1);
    assert!(matches!(
        decode_chart_grid_5002(&ragged_grid, &ragged_budget),
        Err(TschWireError::Budget(_))
    ));
}

#[test]
fn test_modern_tsch_paragraph_styles_legend_geometry_and_greedy_pie_title() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut base_cp = Vec::new();
    push_f32(&mut base_cp, 3, 18.0);
    push_bytes(&mut base_cp, 5, b"Cambria");
    let mut base_ps = Vec::new();
    push_bytes(&mut base_ps, 1, &encode_style_header("Base", "p0", None));
    push_bytes(&mut base_ps, 11, &base_cp);
    store.insert(100, 2022, base_ps);

    let mut title_cp = Vec::new();
    push_f32(&mut title_cp, 3, 13.0);
    let mut title_ps = Vec::new();
    push_bytes(
        &mut title_ps,
        1,
        &encode_style_header("Title", "p1", Some(100)),
    );
    push_bytes(&mut title_ps, 11, &title_cp);
    store.insert(101, 2022, title_ps);

    let mut label_cp = Vec::new();
    push_f32(&mut label_cp, 3, 10.0);
    let mut label_ps = Vec::new();
    push_bytes(
        &mut label_ps,
        1,
        &encode_style_header("Label", "p2", Some(100)),
    );
    push_bytes(&mut label_ps, 11, &label_cp);
    store.insert(102, 2022, label_ps);

    let mut cs_props = Vec::new();
    push_varint(&mut cs_props, 20, 1);
    let mut cs_msg = Vec::new();
    push_bytes(&mut cs_msg, 1, &encode_style_header("CS", "cs", None));
    push_bytes(&mut cs_msg, 10_000, &cs_props);
    store.insert(200, MSG_TSCH_CHART_STYLE, cs_msg);

    let mut ls_props = Vec::new();
    push_varint(&mut ls_props, 2, 2);
    let mut ls_msg = Vec::new();
    push_bytes(&mut ls_msg, 1, &encode_style_header("LS", "ls", None));
    push_bytes(&mut ls_msg, 10_000, &ls_props);
    store.insert(201, MSG_TSCH_LEGEND_STYLE, ls_msg);

    let mut cns_props = Vec::new();
    push_bytes(&mut cns_props, 23, b"Pipeline CPU Share by Subsystem");
    let mut cns_msg = Vec::new();
    push_bytes(&mut cns_msg, 10_000, &cns_props);
    store.insert(202, 5023, cns_msg);

    let mut grid = Vec::new();
    push_bytes(&mut grid, 1, b"Share");
    for col in [b"Layout".as_slice(), b"Raster", b"Parser", b"PDF"] {
        push_bytes(&mut grid, 2, col);
    }
    let mut row = Vec::new();
    for v in [36.0, 29.0, 21.0, 14.0] {
        let mut cell = Vec::new();
        push_f64(&mut cell, 1, v);
        push_bytes(&mut row, 1, &cell);
    }
    push_bytes(&mut grid, 3, &row);

    let mut lpos = Vec::new();
    push_f32(&mut lpos, 1, 192.5);
    push_f32(&mut lpos, 2, -43.5);
    let mut lsz = Vec::new();
    push_f32(&mut lsz, 1, 48.0);
    push_f32(&mut lsz, 2, 60.0);
    let mut lgeom = Vec::new();
    push_bytes(&mut lgeom, 1, &lpos);
    push_bytes(&mut lgeom, 2, &lsz);

    let mut m10k = Vec::new();
    push_varint(&mut m10k, 1, 5);
    push_bytes(&mut m10k, 3, &lgeom);
    push_bytes(&mut m10k, 7, &grid);
    push_bytes(&mut m10k, 9, &encode_ref(200));
    push_bytes(&mut m10k, 10, &encode_ref(202));
    push_bytes(&mut m10k, 11, &encode_ref(201));
    push_bytes(&mut m10k, 20, &encode_ref(100));
    push_bytes(&mut m10k, 20, &encode_ref(101));
    push_bytes(&mut m10k, 20, &encode_ref(102));

    let mut sz = Vec::new();
    push_f32(&mut sz, 1, 163.4);
    push_f32(&mut sz, 2, 163.4);
    let mut geom = Vec::new();
    push_bytes(&mut geom, 2, &sz);
    let mut dr = Vec::new();
    push_bytes(&mut dr, 1, &geom);
    let mut chart = Vec::new();
    push_bytes(&mut chart, 1, &dr);
    push_bytes(&mut chart, 10_000, &m10k);

    let decoded = decode_chart_archive_5021(&chart, &store, &budget).unwrap();
    assert_eq!(decoded.overrides.font_family.as_deref(), Some("Cambria"));
    assert_eq!(decoded.overrides.title_font_size_pt, Some(13.0));
    assert_eq!(decoded.overrides.legend_font_size_pt, Some(10.0));
    let plan =
        solve_chart_layout_with_overrides(&decoded.spec, &decoded.overrides, &budget).unwrap();
    let svg = render_styled_chart_standalone_svg(&plan, 96);
    assert!(svg.contains(">Pipeline CPU Share by<"));
    assert!(svg.contains(">Subsystem<"));
    assert!(svg.contains("font-family=\"Cambria\""));
}

#[test]
fn test_tsch_wave2_chart_types_stroke_pattern_2d_fills_and_nonstyle_flags() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut parent_ser_10k = Vec::new();
    let mut grad_stop_col = Vec::new();
    push_varint(&mut grad_stop_col, 1, 3);
    push_f32(&mut grad_stop_col, 11, 0.5);
    push_f32(&mut grad_stop_col, 6, 1.0);
    let mut grad_stop = Vec::new();
    push_bytes(&mut grad_stop, 1, &grad_stop_col);
    push_f32(&mut grad_stop, 2, 0.0);
    let mut grad = Vec::new();
    push_varint(&mut grad, 1, 0);
    push_bytes(&mut grad, 2, &grad_stop);
    let mut grad_fill = Vec::new();
    push_bytes(&mut grad_fill, 2, &grad);
    push_bytes(&mut parent_ser_10k, 13, &grad_fill);
    let mut parent_ser = Vec::new();
    push_bytes(
        &mut parent_ser,
        1,
        &encode_style_header("BaseSer", "bs", None),
    );
    push_bytes(&mut parent_ser, 10_000, &parent_ser_10k);
    store.insert(300, MSG_TSCH_SERIES_STYLE, parent_ser);

    let mut child_ser = Vec::new();
    push_bytes(
        &mut child_ser,
        1,
        &encode_style_header("ChildSer", "cs", Some(300)),
    );
    push_bytes(&mut child_ser, 10_000, &[]);
    store.insert(301, MSG_TSCH_SERIES_STYLE, child_ser);

    let mut theme_ser_10k = Vec::new();
    push_bytes(&mut theme_ser_10k, 17, &encode_tsd_fill(0.2, 0.6, 0.8, 1.0));
    let mut theme_ser = Vec::new();
    push_bytes(&mut theme_ser, 10_000, &theme_ser_10k);
    store.insert(302, MSG_TSCH_SERIES_STYLE, theme_ser);

    let mut empty_pat = Vec::new();
    push_varint(&mut empty_pat, 1, 2);
    let mut empty_stroke = Vec::new();
    push_bytes(&mut empty_stroke, 1, &encode_tsp_color(0.0, 0.0, 0.0, 1.0));
    push_f32(&mut empty_stroke, 2, 1.0);
    push_bytes(&mut empty_stroke, 6, &empty_pat);
    let mut ax_style_10k = Vec::new();
    push_bytes(&mut ax_style_10k, 17, &empty_stroke);
    let mut ax_style = Vec::new();
    push_bytes(&mut ax_style, 10_000, &ax_style_10k);
    store.insert(303, MSG_TSCH_AXIS_STYLE, ax_style);

    let mut ax_ns_10k = Vec::new();
    push_varint(&mut ax_ns_10k, 14, 0);
    push_bytes(&mut ax_ns_10k, 16, b"Hidden Y Title");
    push_f64(&mut ax_ns_10k, 17, 200.0);
    push_f64(&mut ax_ns_10k, 18, 10.0);
    let mut ax_ns = Vec::new();
    push_bytes(&mut ax_ns, 10_000, &ax_ns_10k);
    store.insert(304, 5027, ax_ns);

    let mut cns_10k = Vec::new();
    push_varint(&mut cns_10k, 20, 0);
    push_varint(&mut cns_10k, 21, 0);
    push_bytes(&mut cns_10k, 23, b"Suppressed Title");
    push_f32(&mut cns_10k, 27, 0.55);
    let mut cns = Vec::new();
    push_bytes(&mut cns, 10_000, &cns_10k);
    store.insert(305, 5023, cns);

    let mut cs_10k = Vec::new();
    push_bytes(&mut cs_10k, 8, &encode_tsd_fill(0.95, 0.96, 0.98, 1.0));
    push_bytes(&mut cs_10k, 14, &encode_tsd_fill(1.0, 1.0, 1.0, 1.0));
    push_f32(&mut cs_10k, 17, 140.0);
    let mut cs = Vec::new();
    push_bytes(&mut cs, 10_000, &cs_10k);
    store.insert(306, MSG_TSCH_CHART_STYLE, cs);

    let mut grid = Vec::new();
    for rn in ["RowA", "RowB"] {
        push_bytes(&mut grid, 1, rn.as_bytes());
    }
    for cn in ["Col1", "Col2"] {
        push_bytes(&mut grid, 2, cn.as_bytes());
    }
    for vals in [[10.0, 20.0], [30.0, 40.0]] {
        let mut row = Vec::new();
        for v in vals {
            let mut cell = Vec::new();
            push_f64(&mut cell, 1, v);
            push_bytes(&mut row, 1, &cell);
        }
        push_bytes(&mut grid, 3, &row);
    }

    let mut ent0 = Vec::new();
    push_varint(&mut ent0, 1, 0);
    push_bytes(&mut ent0, 2, &encode_ref(301));
    let mut f18 = Vec::new();
    push_bytes(&mut f18, 2, &ent0);

    let build_chart = |chart_type: u64, dir: u64| {
        let mut m10k = Vec::new();
        push_varint(&mut m10k, 1, chart_type);
        push_varint(&mut m10k, 5, dir);
        push_bytes(&mut m10k, 7, &grid);
        push_bytes(&mut m10k, 9, &encode_ref(306));
        push_bytes(&mut m10k, 10, &encode_ref(305));
        push_bytes(&mut m10k, 13, &encode_ref(303));
        push_bytes(&mut m10k, 14, &encode_ref(304));
        push_bytes(&mut m10k, 17, &encode_ref(302));
        push_bytes(&mut m10k, 17, &encode_ref(302));
        push_bytes(&mut m10k, 18, &f18);
        let mut chart = Vec::new();
        push_bytes(&mut chart, 10_000, &m10k);
        chart
    };

    let col3d = decode_chart_archive_5021(&build_chart(12, 1), &store, &budget).unwrap();
    assert_eq!(col3d.spec.kind, ChartKind::ColumnClustered);
    assert_eq!(col3d.spec.categories, vec!["Col1", "Col2"]);
    assert_eq!(col3d.spec.series[0].name, "RowA");
    assert_eq!(col3d.spec.series[0].color_override_rgba, Some(0x8080_80FF));
    assert_eq!(col3d.spec.series[1].color_override_rgba, Some(0x3399_CCFF));
    assert_eq!(col3d.spec.legend, LegendPlacement::Hidden);
    assert!(col3d.spec.title.is_empty());
    assert!(col3d.spec.primary_y_axis.title.is_empty());
    assert_eq!(col3d.spec.primary_y_axis.min_override, Some(10.0));
    assert_eq!(col3d.spec.primary_y_axis.max_override, Some(200.0));
    assert!(!col3d.spec.primary_y_axis.show_major_grid);
    assert!(col3d.overrides.background_fill_rgba.is_some());
    assert!(col3d.overrides.plot_background_fill_rgba.is_some());

    let bubble = decode_chart_archive_5021(&build_chart(22, 2), &store, &budget).unwrap();
    assert_eq!(bubble.spec.kind, ChartKind::Bubble);
    let donut = decode_chart_archive_5021(&build_chart(25, 2), &store, &budget).unwrap();
    assert_eq!(donut.spec.kind, ChartKind::Donut);
    assert!((donut.spec.donut_inner_ratio - 0.55).abs() < 1e-4);
    let radar = decode_chart_archive_5021(&build_chart(27, 2), &store, &budget).unwrap();
    assert_eq!(radar.spec.kind, ChartKind::Radar);
}

#[test]
fn narrow_pie_chart_and_non_finite_legend_geometry_do_not_panic() {
    let budget = SecurityBudget::strict_default();
    let store = TschStyleObjectStore::default();

    let mut grid = Vec::new();
    for rn in ["Alpha", "Beta"] {
        push_bytes(&mut grid, 1, rn.as_bytes());
    }
    push_bytes(&mut grid, 2, b"Share");
    for v in [60.0, 40.0] {
        let mut cell = Vec::new();
        push_f64(&mut cell, 1, v);
        let mut row = Vec::new();
        push_bytes(&mut row, 1, &cell);
        push_bytes(&mut grid, 3, &row);
    }

    let mut pos = Vec::new();
    push_f32(&mut pos, 1, 0.0);
    push_f32(&mut pos, 2, 0.0);
    let mut sz = Vec::new();
    push_f32(&mut sz, 1, 60.0);
    push_f32(&mut sz, 2, 100.0);
    let mut geom = Vec::new();
    push_bytes(&mut geom, 1, &pos);
    push_bytes(&mut geom, 2, &sz);
    let mut drawable = Vec::new();
    push_bytes(&mut drawable, 1, &geom);

    let mut lpos = Vec::new();
    push_f32(&mut lpos, 1, 40.0);
    push_f32(&mut lpos, 2, 0.0);
    let mut lsz = Vec::new();
    push_f32(&mut lsz, 1, 30.0);
    push_f32(&mut lsz, 2, 40.0);
    let mut lgeom = Vec::new();
    push_bytes(&mut lgeom, 1, &lpos);
    push_bytes(&mut lgeom, 2, &lsz);

    let mut m10k = Vec::new();
    push_varint(&mut m10k, 1, 5);
    push_bytes(&mut m10k, 3, &lgeom);
    push_bytes(&mut m10k, 7, &grid);

    let mut narrow_chart = Vec::new();
    push_bytes(&mut narrow_chart, 1, &drawable);
    push_bytes(&mut narrow_chart, 10_000, &m10k);

    let decoded = decode_chart_archive_5021(&narrow_chart, &store, &budget).unwrap();
    assert_eq!(decoded.spec.kind, ChartKind::Pie);
    assert_eq!(decoded.spec.legend, LegendPlacement::Right);
    let plan =
        solve_chart_layout_with_overrides(&decoded.spec, &decoded.overrides, &budget).unwrap();
    let svg = render_styled_chart_standalone_svg(&plan, 96);
    assert!(!svg.contains("NaN") && !svg.contains("inf"));
    assert!(!plan.base.legend_items.is_empty());

    let mut inf_sz = Vec::new();
    push_f32(&mut inf_sz, 1, f32::INFINITY);
    push_f32(&mut inf_sz, 2, f32::NAN);
    let mut inf_geom = Vec::new();
    push_bytes(&mut inf_geom, 1, &pos);
    push_bytes(&mut inf_geom, 2, &inf_sz);
    let mut inf_drawable = Vec::new();
    push_bytes(&mut inf_drawable, 1, &inf_geom);

    let mut nan_lpos = Vec::new();
    push_f32(&mut nan_lpos, 1, f32::NAN);
    push_f32(&mut nan_lpos, 2, f32::INFINITY);
    let mut nan_lgeom = Vec::new();
    push_bytes(&mut nan_lgeom, 1, &nan_lpos);
    push_bytes(&mut nan_lgeom, 2, &lsz);

    let mut nan_m10k = Vec::new();
    push_varint(&mut nan_m10k, 1, 5);
    push_bytes(&mut nan_m10k, 3, &nan_lgeom);
    push_bytes(&mut nan_m10k, 7, &grid);

    let mut nan_chart = Vec::new();
    push_bytes(&mut nan_chart, 1, &inf_drawable);
    push_bytes(&mut nan_chart, 10_000, &nan_m10k);

    let nan_decoded = decode_chart_archive_5021(&nan_chart, &store, &budget).unwrap();
    assert!(nan_decoded.spec.width_pt.is_finite());
    assert!(nan_decoded.spec.height_pt.is_finite());
    let nan_plan =
        solve_chart_layout_with_overrides(&nan_decoded.spec, &nan_decoded.overrides, &budget)
            .unwrap();
    let nan_svg = render_styled_chart_standalone_svg(&nan_plan, 96);
    assert!(!nan_svg.contains("NaN") && !nan_svg.contains("inf"));
}

#[test]
fn series_nonstyle_5029_decodes_wedge_explosion_and_kind_specific_label_visibility() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut base_cp = Vec::new();
    push_f32(&mut base_cp, 3, 11.0);
    push_bytes(&mut base_cp, 5, b"HelveticaNeue");
    let mut base_ps = Vec::new();
    push_bytes(&mut base_ps, 1, &encode_style_header("Axis", "ax0", None));
    push_bytes(&mut base_ps, 11, &base_cp);
    store.insert(400, 2022, base_ps);

    let mut ax_10k = Vec::new();
    push_varint(&mut ax_10k, 39, 0);
    let mut ax = Vec::new();
    push_bytes(&mut ax, 10_000, &ax_10k);
    store.insert(401, MSG_TSCH_AXIS_STYLE, ax);

    let mut sns_pie_10k = Vec::new();
    push_varint(&mut sns_pie_10k, 31, 0);
    push_varint(&mut sns_pie_10k, 44, 1);
    push_f32(&mut sns_pie_10k, 63, 12.0);
    let mut sns_pie = Vec::new();
    push_bytes(&mut sns_pie, 10_000, &sns_pie_10k);
    store.insert(402, 5029, sns_pie);

    let mut sns_bar_10k = Vec::new();
    push_varint(&mut sns_bar_10k, 39, 0);
    push_f32(&mut sns_bar_10k, 63, f32::NAN);
    let mut sns_bar = Vec::new();
    push_bytes(&mut sns_bar, 10_000, &sns_bar_10k);
    store.insert(403, 5029, sns_bar);

    let mut grid = Vec::new();
    push_bytes(&mut grid, 1, b"A");
    push_bytes(&mut grid, 2, b"S1");
    let mut cell = Vec::new();
    push_f64(&mut cell, 1, 50.0);
    let mut row = Vec::new();
    push_bytes(&mut row, 1, &cell);
    push_bytes(&mut grid, 3, &row);

    let build = |ctype: u64, sns_id: u64| {
        let mut ent = Vec::new();
        push_varint(&mut ent, 1, 0);
        push_bytes(&mut ent, 2, &encode_ref(sns_id));
        let mut f19 = Vec::new();
        push_bytes(&mut f19, 2, &ent);
        let mut m10k = Vec::new();
        push_varint(&mut m10k, 1, ctype);
        push_bytes(&mut m10k, 7, &grid);
        push_bytes(&mut m10k, 13, &encode_ref(401));
        push_bytes(&mut m10k, 19, &f19);
        push_bytes(&mut m10k, 20, &encode_ref(400));
        let mut ch = Vec::new();
        push_bytes(&mut ch, 10_000, &m10k);
        ch
    };

    let pie = decode_chart_archive_5021(&build(5, 402), &store, &budget).unwrap();
    assert!((pie.spec.series[0].explode_pie_ratio - 0.12).abs() < 1e-4);
    assert_eq!(pie.overrides.axis_label_font_size_pt, Some(11.0));

    let bar = decode_chart_archive_5021(&build(1, 403), &store, &budget).unwrap();
    assert!(!bar.spec.series[0].show_data_labels);
    assert!((bar.spec.series[0].explode_pie_ratio).abs() < 1e-6);
}

#[test]
fn native_stacked_bar_gap_line_markers_edge_alignment_and_4step_fractional_ticks() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut cs_10k = Vec::new();
    push_f32(&mut cs_10k, 16, 0.0);
    push_f32(&mut cs_10k, 17, 120.0);
    let mut cs = Vec::new();
    push_bytes(&mut cs, 10_000, &cs_10k);
    store.insert(500, MSG_TSCH_CHART_STYLE, cs);

    let mut cns_10k = Vec::new();
    push_varint(&mut cns_10k, 20, 1);
    push_varint(&mut cns_10k, 21, 1);
    push_bytes(&mut cns_10k, 23, b"Workload");
    let mut cns = Vec::new();
    push_bytes(&mut cns, 10_000, &cns_10k);
    store.insert(501, 5023, cns);

    let mut ss_parent_10k = Vec::new();
    push_varint(&mut ss_parent_10k, 62, 1);
    let mut ss_parent = Vec::new();
    push_bytes(
        &mut ss_parent,
        1,
        &encode_style_header("Parent", "ser-p", None),
    );
    push_bytes(&mut ss_parent, 10_000, &ss_parent_10k);
    store.insert(502, MSG_TSCH_SERIES_STYLE, ss_parent);

    let mut ss_child_10k = Vec::new();
    push_bytes(
        &mut ss_child_10k,
        13,
        &encode_tsd_fill(0.86, 0.15, 0.15, 1.0),
    );
    push_bytes(
        &mut ss_child_10k,
        48,
        &encode_tsd_stroke(0.86, 0.15, 0.15, 2.0, &[]),
    );
    push_varint(&mut ss_child_10k, 62, 0);
    let mut ss_child = Vec::new();
    push_bytes(
        &mut ss_child,
        1,
        &encode_style_header("Child", "ser-c", Some(502)),
    );
    push_bytes(&mut ss_child, 10_000, &ss_child_10k);
    store.insert(503, MSG_TSCH_SERIES_STYLE, ss_child);

    let mut pos = Vec::new();
    push_f32(&mut pos, 1, 33.0);
    push_f32(&mut pos, 2, 38.0);
    let mut sz = Vec::new();
    push_f32(&mut sz, 1, 331.0);
    push_f32(&mut sz, 2, 94.0);
    let mut geom = Vec::new();
    push_bytes(&mut geom, 1, &pos);
    push_bytes(&mut geom, 2, &sz);
    let mut dr = Vec::new();
    push_bytes(&mut dr, 1, &geom);

    let mut lpos = Vec::new();
    push_f32(&mut lpos, 1, -100.0);
    push_f32(&mut lpos, 2, 71.0);
    let mut lsz = Vec::new();
    push_f32(&mut lsz, 1, 190.0);
    push_f32(&mut lsz, 2, 12.0);
    let mut lgeom = Vec::new();
    push_bytes(&mut lgeom, 1, &lpos);
    push_bytes(&mut lgeom, 2, &lsz);

    let mut stacked_grid = Vec::new();
    for rn in ["Q1", "Q2", "Q3", "Q4"] {
        push_bytes(&mut stacked_grid, 1, rn.as_bytes());
    }
    for cn in ["S1", "S2", "S3"] {
        push_bytes(&mut stacked_grid, 2, cn.as_bytes());
    }
    for row_vals in [
        [44.0, 26.0, 18.0],
        [58.0, 33.0, 21.0],
        [63.0, 41.0, 25.0],
        [79.0, 48.0, 29.0],
    ] {
        let mut row = Vec::new();
        for v in row_vals {
            let mut cell = Vec::new();
            push_f64(&mut cell, 1, v);
            push_bytes(&mut row, 1, &cell);
        }
        push_bytes(&mut stacked_grid, 3, &row);
    }

    let mut m10k_stacked = Vec::new();
    push_varint(&mut m10k_stacked, 1, 6);
    push_bytes(&mut m10k_stacked, 3, &lgeom);
    push_bytes(&mut m10k_stacked, 7, &stacked_grid);
    push_bytes(&mut m10k_stacked, 9, &encode_ref(500));
    push_bytes(&mut m10k_stacked, 10, &encode_ref(501));
    let mut ch_stacked = Vec::new();
    push_bytes(&mut ch_stacked, 1, &dr);
    push_bytes(&mut ch_stacked, 10_000, &m10k_stacked);

    let dec_stacked = decode_chart_archive_5021(&ch_stacked, &store, &budget).unwrap();
    assert_eq!(dec_stacked.spec.kind, ChartKind::ColumnStacked);
    assert!(
        dec_stacked.spec.bar_gap_ratio > 0.50,
        "stacked bar gap must use 1 bar per set, got {}",
        dec_stacked.spec.bar_gap_ratio
    );
    let plan_stacked =
        solve_chart_layout_with_overrides(&dec_stacked.spec, &dec_stacked.overrides, &budget)
            .unwrap();
    assert!(
        (plan_stacked.base.plot_box.h - 94.0).abs() < 0.5,
        "plot height should match body height 94pt, got {}",
        plan_stacked.base.plot_box.h
    );

    let mut line_grid = Vec::new();
    for rn in ["Jan", "Feb", "Mar", "Apr"] {
        push_bytes(&mut line_grid, 1, rn.as_bytes());
    }
    push_bytes(&mut line_grid, 2, b"Baseline");
    for v in [24.5, 21.8, 19.2, 16.4] {
        let mut cell = Vec::new();
        push_f64(&mut cell, 1, v);
        let mut row = Vec::new();
        push_bytes(&mut row, 1, &cell);
        push_bytes(&mut line_grid, 3, &row);
    }
    let mut ent0 = Vec::new();
    push_varint(&mut ent0, 1, 0);
    push_bytes(&mut ent0, 2, &encode_ref(503));
    let mut f18 = Vec::new();
    push_bytes(&mut f18, 2, &ent0);
    let mut m10k_line = Vec::new();
    push_varint(&mut m10k_line, 1, 3);
    push_bytes(&mut m10k_line, 3, &lgeom);
    push_bytes(&mut m10k_line, 7, &line_grid);
    push_bytes(&mut m10k_line, 10, &encode_ref(501));
    push_bytes(&mut m10k_line, 18, &f18);
    let mut ch_line = Vec::new();
    push_bytes(&mut ch_line, 1, &dr);
    push_bytes(&mut ch_line, 10_000, &m10k_line);

    let dec_line = decode_chart_archive_5021(&ch_line, &store, &budget).unwrap();
    assert_eq!(dec_line.spec.kind, ChartKind::Line);
    assert_eq!(dec_line.spec.series[0].marker, MarkerSymbol::None);
    let plan_line =
        solve_chart_layout_with_overrides(&dec_line.spec, &dec_line.overrides, &budget).unwrap();
    let y_labels: Vec<&str> = plan_line
        .base
        .primary_y_ticks
        .iter()
        .map(|t| t.label.as_str())
        .collect();
    assert_eq!(y_labels, vec!["0", "6.5", "13", "19.5", "26"]);
    assert!((plan_line.base.x_ticks[0].pos_pt - plan_line.base.plot_box.x).abs() < 0.05);
    assert!(
        (plan_line.base.x_ticks[3].pos_pt
            - (plan_line.base.plot_box.x + plan_line.base.plot_box.w))
            .abs()
            < 0.05
    );
    assert!(plan_line.base.lines_and_areas[0].markers.is_empty());
    let svg_line = render_styled_chart_standalone_svg(&plan_line, 96);
    assert!(svg_line.contains("<line"));
    assert!(!svg_line.contains("NaN") && !svg_line.contains("inf"));
}

fn encode_nsnumber_double(v: f64) -> Vec<u8> {
    let mut b = Vec::new();
    push_f64(&mut b, 1, v);
    b
}

fn encode_tsk_format(fmt_type: u64, decimals: u64, currency: &str, thousands: bool) -> Vec<u8> {
    let mut b = Vec::new();
    push_varint(&mut b, 1, fmt_type);
    push_varint(&mut b, 2, decimals);
    if !currency.is_empty() {
        push_bytes(&mut b, 3, currency.as_bytes());
    }
    push_varint(&mut b, 4, 0);
    push_varint(&mut b, 5, u64::from(thousands));
    b
}

fn encode_linear_gradient_fill(stops: &[(f32, f32, f32, f32, f32)], angle_deg: f32) -> Vec<u8> {
    let mut grad = Vec::new();
    push_varint(&mut grad, 1, 0);
    for &(frac, r, g, b, a) in stops {
        let mut st = Vec::new();
        push_bytes(&mut st, 1, &encode_tsp_color(r, g, b, a));
        push_f32(&mut st, 2, frac);
        push_bytes(&mut grad, 2, &st);
    }
    push_f32(&mut grad, 3, 1.0);
    push_f32(&mut grad, 5, angle_deg);
    let mut fill = Vec::new();
    push_bytes(&mut fill, 2, &grad);
    fill
}

fn encode_sparse_entry(idx: u64, oid: u64) -> Vec<u8> {
    let mut ent = Vec::new();
    push_varint(&mut ent, 1, idx);
    push_bytes(&mut ent, 2, &encode_ref(oid));
    ent
}

fn encode_drawable_size(w: f32, h: f32) -> Vec<u8> {
    let mut pos = Vec::new();
    push_f32(&mut pos, 1, 20.0);
    push_f32(&mut pos, 2, 30.0);
    let mut sz = Vec::new();
    push_f32(&mut sz, 1, w);
    push_f32(&mut sz, 2, h);
    let mut geom = Vec::new();
    push_bytes(&mut geom, 1, &pos);
    push_bytes(&mut geom, 2, &sz);
    let mut dr = Vec::new();
    push_bytes(&mut dr, 1, &geom);
    dr
}

fn encode_grid(rows: &[&str], cols: &[&str], data: &[&[f64]]) -> Vec<u8> {
    let mut grid = Vec::new();
    for rn in rows {
        push_bytes(&mut grid, 1, rn.as_bytes());
    }
    for cn in cols {
        push_bytes(&mut grid, 2, cn.as_bytes());
    }
    for row_vals in data {
        let mut row = Vec::new();
        for &v in *row_vals {
            let mut cell = Vec::new();
            push_f64(&mut cell, 1, v);
            push_bytes(&mut row, 1, &cell);
        }
        push_bytes(&mut grid, 3, &row);
    }
    grid
}

#[test]
fn p0_7_axis_minmax_submessage_mixed_two_axis_interactive_large_size_and_multirow_legend() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut pri_ax_ns_10k = Vec::new();
    push_varint(&mut pri_ax_ns_10k, 14, 1);
    push_bytes(&mut pri_ax_ns_10k, 16, b"Revenue");
    push_bytes(&mut pri_ax_ns_10k, 17, &encode_nsnumber_double(250.0));
    push_bytes(&mut pri_ax_ns_10k, 18, &encode_nsnumber_double(25.0));
    let mut pri_ax_ns = Vec::new();
    push_bytes(&mut pri_ax_ns, 10_000, &pri_ax_ns_10k);
    store.insert(601, 5027, pri_ax_ns);

    let mut sec_ax_ns_10k = Vec::new();
    push_varint(&mut sec_ax_ns_10k, 14, 1);
    push_bytes(&mut sec_ax_ns_10k, 16, b"Margin");
    push_bytes(&mut sec_ax_ns_10k, 17, &encode_nsnumber_double(40.0));
    push_bytes(&mut sec_ax_ns_10k, 18, &encode_nsnumber_double(0.0));
    push_bytes(&mut sec_ax_ns_10k, 2, &encode_tsk_format(258, 1, "", false));
    let mut sec_ax_ns = Vec::new();
    push_bytes(&mut sec_ax_ns, 10_000, &sec_ax_ns_10k);
    store.insert(602, 5027, sec_ax_ns);

    let mut sns0_10k = Vec::new();
    push_varint(&mut sns0_10k, 26, 0);
    push_varint(&mut sns0_10k, 64, 0);
    let mut sns0 = Vec::new();
    push_bytes(&mut sns0, 10_000, &sns0_10k);
    store.insert(603, 5029, sns0);

    let mut sns1_10k = Vec::new();
    push_varint(&mut sns1_10k, 26, 2);
    push_varint(&mut sns1_10k, 64, 1);
    let mut sns1 = Vec::new();
    push_bytes(&mut sns1, 10_000, &sns1_10k);
    store.insert(604, 5029, sns1);

    let mut sns2_10k = Vec::new();
    push_varint(&mut sns2_10k, 26, 1);
    push_varint(&mut sns2_10k, 64, 0);
    let mut sns2 = Vec::new();
    push_bytes(&mut sns2, 10_000, &sns2_10k);
    store.insert(605, 5029, sns2);

    let mut ls_10k = Vec::new();
    push_bytes(&mut ls_10k, 1, &encode_tsd_fill(0.96, 0.97, 0.99, 1.0));
    push_bytes(
        &mut ls_10k,
        5,
        &encode_tsd_stroke(0.25, 0.35, 0.45, 1.0, &[]),
    );
    let mut ls_msg = Vec::new();
    push_bytes(&mut ls_msg, 10_000, &ls_10k);
    store.insert(606, MSG_TSCH_LEGEND_STYLE, ls_msg);

    let grid = encode_grid(
        &["Q1", "Q2", "Q3"],
        &["Revenue Stream Alpha", "Operating Margin Beta"],
        &[&[100.0, 12.5], &[160.0, 18.0], &[210.0, 24.5]],
    );
    let mut f19 = Vec::new();
    push_bytes(&mut f19, 2, &encode_sparse_entry(0, 603));
    push_bytes(&mut f19, 2, &encode_sparse_entry(1, 604));

    let mut m10k_two = Vec::new();
    push_varint(&mut m10k_two, 1, 11);
    push_bytes(&mut m10k_two, 7, &grid);
    push_bytes(&mut m10k_two, 11, &encode_ref(606));
    push_bytes(&mut m10k_two, 14, &encode_ref(601));
    push_bytes(&mut m10k_two, 14, &encode_ref(602));
    push_bytes(&mut m10k_two, 19, &f19);

    let mut ch_two = Vec::new();
    push_bytes(&mut ch_two, 1, &encode_drawable_size(620.0, 440.0));
    push_bytes(&mut ch_two, 10_000, &m10k_two);

    let dec_two = decode_chart_archive_5021(&ch_two, &store, &budget).unwrap();
    assert_eq!(dec_two.spec.kind, ChartKind::DualAxisCombo);
    assert_eq!(dec_two.spec.primary_y_axis.min_override, Some(25.0));
    assert_eq!(dec_two.spec.primary_y_axis.max_override, Some(250.0));
    assert_eq!(dec_two.spec.secondary_y_axis.min_override, Some(0.0));
    assert_eq!(dec_two.spec.secondary_y_axis.max_override, Some(40.0));
    assert_eq!(dec_two.spec.secondary_y_axis.value_suffix, "%");
    assert_eq!(dec_two.spec.series[0].combo_glyph, ComboSeriesGlyph::Bar);
    assert_eq!(dec_two.spec.series[0].axis_role, ChartAxisRole::PrimaryY);
    assert_eq!(dec_two.spec.series[1].combo_glyph, ComboSeriesGlyph::Line);
    assert_eq!(dec_two.spec.series[1].axis_role, ChartAxisRole::SecondaryY);
    assert!(
        dec_two.spec.width_pt > 620.0 && dec_two.spec.height_pt > 440.0,
        "large chart geometry must not be clamped to 480x340, got {}x{}",
        dec_two.spec.width_pt,
        dec_two.spec.height_pt
    );

    let plan_two =
        solve_chart_layout_with_overrides(&dec_two.spec, &dec_two.overrides, &budget).unwrap();
    assert!(!plan_two.base.secondary_y_ticks.is_empty());
    assert_eq!(plan_two.base.bars.len(), 3);
    assert_eq!(plan_two.base.lines_and_areas.len(), 1);
    let svg_two = render_styled_chart_standalone_svg(&plan_two, 96);
    assert!(svg_two.contains("pgx2-chart-secondary-tick"));
    assert!(svg_two.contains("Margin"));
    assert!(svg_two.contains("pgx2-chart-legend-bg"));

    let grid_mix = encode_grid(
        &["Q1", "Q2", "Q3"],
        &["Bars", "Line", "Area"],
        &[
            &[50.0, 60.0, 40.0],
            &[70.0, 80.0, 55.0],
            &[90.0, 95.0, 75.0],
        ],
    );
    let mut f19_mix = Vec::new();
    push_bytes(&mut f19_mix, 2, &encode_sparse_entry(0, 603));
    push_bytes(&mut f19_mix, 2, &encode_sparse_entry(1, 604));
    push_bytes(&mut f19_mix, 2, &encode_sparse_entry(2, 605));
    let mut m10k_mix = Vec::new();
    push_varint(&mut m10k_mix, 1, 10);
    push_bytes(&mut m10k_mix, 7, &grid_mix);
    push_bytes(&mut m10k_mix, 19, &f19_mix);
    let mut ch_mix = Vec::new();
    push_bytes(&mut ch_mix, 10_000, &m10k_mix);
    let dec_mix = decode_chart_archive_5021(&ch_mix, &store, &budget).unwrap();
    assert!(dec_mix
        .spec
        .series
        .iter()
        .all(|s| s.axis_role == ChartAxisRole::PrimaryY));
    assert_eq!(dec_mix.spec.series[0].combo_glyph, ComboSeriesGlyph::Bar);
    assert_eq!(dec_mix.spec.series[1].combo_glyph, ComboSeriesGlyph::Line);
    assert_eq!(dec_mix.spec.series[2].combo_glyph, ComboSeriesGlyph::Area);
    let plan_mix =
        solve_chart_layout_with_overrides(&dec_mix.spec, &dec_mix.overrides, &budget).unwrap();
    assert!(plan_mix.base.secondary_y_ticks.is_empty());
    assert_eq!(plan_mix.base.bars.len(), 3);
    assert_eq!(plan_mix.base.lines_and_areas.len(), 2);

    for (code, expected_kind) in [
        (20u64, ChartKind::ColumnClustered),
        (21u64, ChartKind::BarHorizontal),
        (23u64, ChartKind::Scatter),
        (24u64, ChartKind::Bubble),
    ] {
        let mut m10k_int = Vec::new();
        push_varint(&mut m10k_int, 1, code);
        push_bytes(&mut m10k_int, 7, &grid);
        let mut ch_int = Vec::new();
        push_bytes(&mut ch_int, 10_000, &m10k_int);
        let dec_int = decode_chart_archive_5021(&ch_int, &store, &budget).unwrap();
        assert_eq!(dec_int.spec.kind, expected_kind);
        assert_eq!(dec_int.spec.categories.len(), 1);
        assert_eq!(dec_int.spec.series[0].values.len(), 1);
    }

    let mut multi_spec =
        ChartSpec::new("Multi-Row Legend", ChartKind::ColumnClustered, 260.0, 220.0);
    multi_spec.categories = vec!["Q1".into(), "Q2".into()];
    multi_spec.legend = LegendPlacement::Bottom;
    for i in 0..8 {
        multi_spec.series.push(ChartSeries::new(
            format!("Long Series Label {}", i + 1),
            vec![10.0 + i as f64, 20.0 + i as f64],
        ));
    }
    let multi_plan =
        solve_chart_layout_with_overrides(&multi_spec, &ChartStyleOverrides::new(), &budget)
            .unwrap();
    let mut distinct_y: Vec<i32> = multi_plan
        .base
        .legend_items
        .iter()
        .map(|it| it.swatch_rect.y.round() as i32)
        .collect();
    distinct_y.sort_unstable();
    distinct_y.dedup();
    assert!(
        distinct_y.len() >= 2,
        "expected multi-row legend wrapping, got y rows {:?}",
        distinct_y
    );
}

#[test]
fn p1_7_pie_donut_radar_angles_per_slice_explosion_center_title_and_formatted_callouts() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut cns_10k = Vec::new();
    push_f32(&mut cns_10k, 19, std::f32::consts::FRAC_PI_4);
    push_varint(&mut cns_10k, 20, 1);
    push_varint(&mut cns_10k, 21, 1);
    push_bytes(&mut cns_10k, 23, b"Core Mix");
    push_f32(&mut cns_10k, 27, 0.5);
    push_varint(&mut cns_10k, 28, 1);
    push_f32(&mut cns_10k, 29, std::f32::consts::FRAC_PI_4);
    let mut cns = Vec::new();
    push_bytes(&mut cns, 10_000, &cns_10k);
    store.insert(700, 5023, cns);

    let mut sns0_10k = Vec::new();
    push_varint(&mut sns0_10k, 31, 1);
    push_varint(&mut sns0_10k, 44, 1);
    push_varint(&mut sns0_10k, 45, 0);
    push_f32(&mut sns0_10k, 63, 0.0);
    push_bytes(&mut sns0_10k, 99, &encode_tsk_format(257, 2, "USD", true));
    let mut sns0 = Vec::new();
    push_bytes(&mut sns0, 10_000, &sns0_10k);
    store.insert(701, 5029, sns0);

    let mut sns1_10k = Vec::new();
    push_varint(&mut sns1_10k, 31, 0);
    push_varint(&mut sns1_10k, 44, 1);
    push_varint(&mut sns1_10k, 45, 1);
    push_f32(&mut sns1_10k, 63, 20.0);
    push_bytes(&mut sns1_10k, 99, &encode_tsk_format(258, 0, "", false));
    let mut sns1 = Vec::new();
    push_bytes(&mut sns1, 10_000, &sns1_10k);
    store.insert(702, 5029, sns1);

    let mut sns2_10k = Vec::new();
    push_varint(&mut sns2_10k, 31, 1);
    push_varint(&mut sns2_10k, 44, 1);
    push_varint(&mut sns2_10k, 45, 1);
    push_f32(&mut sns2_10k, 63, 0.0);
    let mut sns2 = Vec::new();
    push_bytes(&mut sns2, 10_000, &sns2_10k);
    store.insert(703, 5029, sns2);

    let grid = encode_grid(
        &["Total"],
        &["Compute", "Storage", "Network"],
        &[&[1200.0, 600.0, 200.0]],
    );
    let mut f19 = Vec::new();
    push_bytes(&mut f19, 2, &encode_sparse_entry(0, 701));
    push_bytes(&mut f19, 2, &encode_sparse_entry(1, 702));
    push_bytes(&mut f19, 2, &encode_sparse_entry(2, 703));

    let mut m10k_donut = Vec::new();
    push_varint(&mut m10k_donut, 1, 25);
    push_bytes(&mut m10k_donut, 7, &grid);
    push_bytes(&mut m10k_donut, 10, &encode_ref(700));
    push_bytes(&mut m10k_donut, 19, &f19);
    let mut ch_donut = Vec::new();
    push_bytes(&mut ch_donut, 1, &encode_drawable_size(240.0, 240.0));
    push_bytes(&mut ch_donut, 10_000, &m10k_donut);

    let dec = decode_chart_archive_5021(&ch_donut, &store, &budget).unwrap();
    let plan = solve_chart_layout_with_overrides(&dec.spec, &dec.overrides, &budget).unwrap();
    let svg = render_styled_chart_standalone_svg(&plan, 96);

    assert!(svg.contains("pgx2-chart-donut-center-title"));
    assert!(svg.contains("Core Mix"));
    assert!(
        plan.base
            .data_labels
            .iter()
            .any(|l| l.text.contains("$1,200.00")),
        "expected formatted currency wedge label, got {:?}",
        plan.base.data_labels
    );
    assert!(
        plan.base.data_labels.iter().any(|l| l.text == "30%"),
        "expected percentage-only wedge label with 0 decimals, got {:?}",
        plan.base.data_labels
    );
    let w0 = &plan.base.pie_wedges[0];
    let w1 = &plan.base.pie_wedges[1];
    let w2 = &plan.base.pie_wedges[2];
    let cx = plan.base.plot_box.x + plan.base.plot_box.w * 0.5;
    let cy = plan.base.plot_box.y + plan.base.plot_box.h * 0.5;
    let d0 = (w0.leader_start.0 - cx).hypot(w0.leader_start.1 - cy);
    let d1 = (w1.leader_start.0 - cx).hypot(w1.leader_start.1 - cy);
    let d2 = (w2.leader_start.0 - cx).hypot(w2.leader_start.1 - cy);
    assert!(
        d1 > d0 + 5.0 && (d0 - d2).abs() < 1.0,
        "only slice 1 should be exploded: d0={d0}, d1={d1}, d2={d2}"
    );
    let callout_count = svg.matches("pgx2-chart-callout").count();
    assert_eq!(callout_count, 2, "slice 0 callout was disabled via f45=0");

    let radar_grid = encode_grid(
        &["Speed", "Memory", "Latency", "Throughput"],
        &["Engine"],
        &[&[80.0], &[65.0], &[90.0], &[75.0]],
    );
    let mut m10k_radar = Vec::new();
    push_varint(&mut m10k_radar, 1, 27);
    push_bytes(&mut m10k_radar, 7, &radar_grid);
    push_bytes(&mut m10k_radar, 10, &encode_ref(700));
    let mut ch_radar = Vec::new();
    push_bytes(&mut ch_radar, 10_000, &m10k_radar);
    let dec_r = decode_chart_archive_5021(&ch_radar, &store, &budget).unwrap();
    let plan_r = solve_chart_layout_with_overrides(&dec_r.spec, &dec_r.overrides, &budget).unwrap();
    let spoke0 = plan_r.base.radar_web.as_ref().unwrap().spokes[0].0;
    let rcx = plan_r.base.radar_web.as_ref().unwrap().center.0;
    assert!(
        (spoke0.0 - rcx).abs() > 10.0,
        "radar start angle PI/4 should rotate spoke 0 away from 12 o'clock"
    );
}

#[test]
fn p1_7_smooth_curves_trendlines_error_bars_reflines_log10_ticks_and_gradients() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut ax_style_10k = Vec::new();
    push_varint(&mut ax_style_10k, 28, 1);
    push_varint(&mut ax_style_10k, 30, 1);
    push_varint(&mut ax_style_10k, 33, 1);
    push_varint(&mut ax_style_10k, 37, 2);
    let mut ax_style = Vec::new();
    push_bytes(&mut ax_style, 10_000, &ax_style_10k);
    store.insert(800, MSG_TSCH_AXIS_STYLE, ax_style);

    let mut ax_ns_10k = Vec::new();
    push_varint(&mut ax_ns_10k, 19, 1);
    push_bytes(&mut ax_ns_10k, 2, &encode_tsk_format(257, 1, "USD", true));
    let mut ax_ns = Vec::new();
    push_bytes(&mut ax_ns, 10_000, &ax_ns_10k);
    store.insert(801, 5027, ax_ns);

    let mut ser_style_10k = Vec::new();
    push_bytes(
        &mut ser_style_10k,
        13,
        &encode_linear_gradient_fill(
            &[(0.0, 0.15, 0.39, 0.92, 1.0), (1.0, 0.08, 0.72, 0.65, 1.0)],
            90.0,
        ),
    );
    let mut ser_style = Vec::new();
    push_bytes(&mut ser_style, 10_000, &ser_style_10k);
    store.insert(802, MSG_TSCH_SERIES_STYLE, ser_style);

    let mut custom_neg = Vec::new();
    let mut custom_pos = Vec::new();
    for v in [1.0, 5.0, 20.0, 100.0] {
        push_f64(&mut custom_neg, 1, v);
        push_f64(&mut custom_pos, 1, v * 1.5);
    }
    let mut sns0_10k = Vec::new();
    push_varint(&mut sns0_10k, 18, 2);
    push_varint(&mut sns0_10k, 37, 1);
    push_varint(&mut sns0_10k, 62, 0);
    push_varint(&mut sns0_10k, 59, 1);
    push_varint(&mut sns0_10k, 60, 1);
    push_varint(&mut sns0_10k, 61, 1);
    push_bytes(&mut sns0_10k, 54, b"Growth Fit");
    push_varint(&mut sns0_10k, 27, 1);
    push_varint(&mut sns0_10k, 14, 4);
    push_varint(&mut sns0_10k, 10, 0);
    push_bytes(&mut sns0_10k, 2, &custom_neg);
    push_bytes(&mut sns0_10k, 4, &custom_pos);
    let mut sns0 = Vec::new();
    push_bytes(&mut sns0, 10_000, &sns0_10k);
    store.insert(803, 5029, sns0);

    let mut rl_style_10k = Vec::new();
    push_bytes(
        &mut rl_style_10k,
        1,
        &encode_tsd_stroke(0.85, 0.12, 0.12, 1.4, &[4.0, 2.0]),
    );
    let mut rl_style = Vec::new();
    push_bytes(&mut rl_style, 10_000, &rl_style_10k);
    store.insert(810, MSG_TSCH_REFERENCE_LINE_STYLE, rl_style);

    let make_rl_ns = |rl_type: u64, custom: Option<f64>, label: &str| {
        let mut p = Vec::new();
        push_varint(&mut p, 1, rl_type);
        if let Some(cv) = custom {
            push_bytes(&mut p, 2, &encode_nsnumber_double(cv));
        }
        if !label.is_empty() {
            push_bytes(&mut p, 3, label.as_bytes());
        }
        push_varint(&mut p, 4, 1);
        push_varint(&mut p, 5, 1);
        let mut m = Vec::new();
        push_bytes(&mut m, 10_000, &p);
        m
    };
    store.insert(811, 5031, make_rl_ns(0, Some(33.0), "Target"));
    store.insert(812, 5031, make_rl_ns(1, None, ""));
    store.insert(813, 5031, make_rl_ns(2, None, ""));
    store.insert(814, 5031, make_rl_ns(3, None, ""));
    store.insert(815, 5031, make_rl_ns(4, None, ""));

    let mut rl_style_map = Vec::new();
    push_bytes(&mut rl_style_map, 2, &encode_sparse_entry(0, 810));
    let mut rl_ns_map = Vec::new();
    for (i, oid) in [811u64, 812, 813, 814, 815].into_iter().enumerate() {
        push_bytes(&mut rl_ns_map, 2, &encode_sparse_entry(i as u64, oid));
    }
    let mut f10005 = Vec::new();
    push_bytes(&mut f10005, 1, &rl_style_map);
    push_bytes(&mut f10005, 2, &rl_ns_map);
    push_bytes(&mut f10005, 3, &encode_ref(810));

    let grid = encode_grid(
        &["Y1", "Y2", "Y3", "Y4"],
        &["Scale"],
        &[&[10.0], &[100.0], &[1000.0], &[10000.0]],
    );
    let mut f18 = Vec::new();
    push_bytes(&mut f18, 2, &encode_sparse_entry(0, 802));
    let mut f19 = Vec::new();
    push_bytes(&mut f19, 2, &encode_sparse_entry(0, 803));

    let mut m10k = Vec::new();
    push_varint(&mut m10k, 1, 3);
    push_bytes(&mut m10k, 7, &grid);
    push_bytes(&mut m10k, 13, &encode_ref(800));
    push_bytes(&mut m10k, 14, &encode_ref(801));
    push_bytes(&mut m10k, 18, &f18);
    push_bytes(&mut m10k, 19, &f19);
    push_bytes(&mut m10k, 10_005, &f10005);

    let mut ch = Vec::new();
    push_bytes(&mut ch, 10_000, &m10k);
    let dec = decode_chart_archive_5021(&ch, &store, &budget).unwrap();
    assert!(dec.spec.primary_y_axis.log10_scale);
    assert!(dec.spec.primary_y_axis.show_minor_grid);
    assert_eq!(dec.overrides.reference_lines.len(), 5);
    assert!((dec.overrides.reference_lines[0].value - 33.0).abs() < 1e-6);
    assert!((dec.overrides.reference_lines[1].value - 2777.5).abs() < 1e-6);
    assert!((dec.overrides.reference_lines[2].value - 10000.0).abs() < 1e-6);
    assert!((dec.overrides.reference_lines[3].value - 10.0).abs() < 1e-6);
    assert!((dec.overrides.reference_lines[4].value - 550.0).abs() < 1e-6);

    let plan = solve_chart_layout_with_overrides(&dec.spec, &dec.overrides, &budget).unwrap();
    assert!(plan.base.lines_and_areas[0].stroke_path_d.contains(" C "));
    assert_eq!(plan.base.trendlines.len(), 1);
    assert!(plan.base.trendlines[0].1.contains("Growth Fit"));
    assert!(plan.base.trendlines[0].1.contains("R²="));
    assert_eq!(plan.base.whiskers.len(), 4);
    assert_eq!(plan.reference_lines.len(), 5);
    assert!(!plan.base.primary_y_ticks.is_empty());
    assert!(plan
        .base
        .primary_y_ticks
        .iter()
        .any(|t| t.label.contains("$1,000.0")));

    let svg = render_styled_chart_standalone_svg(&plan, 96);
    assert!(svg.contains("<defs>"));
    assert!(svg.contains("<linearGradient id=\"pgx2-chart-grad-0\""));
    assert!(svg.contains("pgx2-chart-minor-grid"));
    assert!(svg.contains("pgx2-chart-ytick"));
    assert!(svg.contains("pgx2-chart-refline"));
    assert!(svg.contains("Target"));

    let mut m10k_col = m10k.clone();
    m10k_col[1] = 1;
    let mut ch_col = Vec::new();
    push_bytes(&mut ch_col, 10_000, &m10k_col);
    let dec_col = decode_chart_archive_5021(&ch_col, &store, &budget).unwrap();
    let plan_col =
        solve_chart_layout_with_overrides(&dec_col.spec, &dec_col.overrides, &budget).unwrap();
    let svg_col = render_styled_chart_standalone_svg(&plan_col, 96);
    assert!(svg_col.contains("fill=\"#2663EB\""));
    assert!(svg_col.contains("style=\"fill:url(#pgx2-chart-grad-0)\""));
}

#[test]
fn p0_7_p1_7_security_budget_bounds_fail_closed_on_custom_errors_and_huge_dims() {
    let tiny = SecurityBudget::strict_default().with_max_chart_data_points(4);
    let mut store = TschStyleObjectStore::new();
    let mut huge_arr = Vec::new();
    for i in 0..16 {
        push_f64(&mut huge_arr, 1, i as f64);
    }
    let mut sns_10k = Vec::new();
    push_varint(&mut sns_10k, 27, 1);
    push_varint(&mut sns_10k, 14, 4);
    push_bytes(&mut sns_10k, 2, &huge_arr);
    let mut sns = Vec::new();
    push_bytes(&mut sns, 10_000, &sns_10k);
    store.insert(901, 5029, sns);

    let mut f19 = Vec::new();
    push_bytes(&mut f19, 2, &encode_sparse_entry(0, 901));
    let mut m10k = Vec::new();
    push_varint(&mut m10k, 1, 1);
    push_bytes(&mut m10k, 19, &f19);
    let mut ch = Vec::new();
    push_bytes(&mut ch, 10_000, &m10k);
    assert!(matches!(
        decode_chart_archive_5021(&ch, &store, &tiny),
        Err(TschWireError::Budget(_))
    ));

    let strict = SecurityBudget::strict_default();
    let mut huge_ch = Vec::new();
    push_bytes(&mut huge_ch, 1, &encode_drawable_size(1.0e9, 1.0e9));
    let mut m10k_ok = Vec::new();
    push_varint(&mut m10k_ok, 1, 1);
    push_bytes(&mut huge_ch, 10_000, &m10k_ok);
    let dec = decode_chart_archive_5021(&huge_ch, &store, &strict).unwrap();
    assert!(dec.spec.width_pt <= 4_096.0 && dec.spec.height_pt <= 4_096.0);
    assert!(dec.spec.width_pt.is_finite() && dec.spec.height_pt.is_finite());
}

fn encode_style_header_with_parent(parent_oid: u64) -> Vec<u8> {
    let mut hdr = Vec::new();
    push_bytes(&mut hdr, 3, &encode_ref(parent_oid));
    hdr
}

fn encode_para_style_2022(family: &str, font_size_pt: f32) -> Vec<u8> {
    let mut cp = Vec::new();
    push_f32(&mut cp, 3, font_size_pt);
    push_bytes(&mut cp, 5, family.as_bytes());
    let mut ps = Vec::new();
    push_bytes(&mut ps, 11, &cp);
    ps
}

fn parse_svg_line_attr(line: &str, attr: &str) -> Option<f32> {
    let needle = format!("{}=\"", attr);
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    rest[..end].parse::<f32>().ok()
}

#[test]
fn regression_5026_child_para_style_overrides_parent_and_tick_code_3_is_outside() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    store.insert(1001, 2022, encode_para_style_2022("FallbackSans", 32.0));
    store.insert(1002, 2022, encode_para_style_2022("Cambria", 10.0));
    store.insert(1003, 2022, encode_para_style_2022("FallbackSans", 24.0));
    store.insert(1004, 2022, encode_para_style_2022("Cambria", 12.0));

    let mut cs_10k = Vec::new();
    push_varint(&mut cs_10k, 20, 3);
    let mut cs = Vec::new();
    push_bytes(&mut cs, 10_000, &cs_10k);
    store.insert(1010, MSG_TSCH_CHART_STYLE, cs);

    let mut val_parent_10k = Vec::new();
    push_varint(&mut val_parent_10k, 7, 0);
    push_varint(&mut val_parent_10k, 8, 2);
    push_varint(&mut val_parent_10k, 28, 1);
    push_varint(&mut val_parent_10k, 30, 1);
    push_varint(&mut val_parent_10k, 37, 3);
    push_varint(&mut val_parent_10k, 39, 0);
    let mut val_parent = Vec::new();
    push_bytes(&mut val_parent, 10_000, &val_parent_10k);
    store.insert(1020, MSG_TSCH_AXIS_STYLE, val_parent);

    let mut val_child_10k = Vec::new();
    push_varint(&mut val_child_10k, 7, 1);
    push_varint(&mut val_child_10k, 28, 0);
    push_varint(&mut val_child_10k, 39, 1);
    let mut val_child = Vec::new();
    push_bytes(&mut val_child, 1, &encode_style_header_with_parent(1020));
    push_bytes(&mut val_child, 10_000, &val_child_10k);
    store.insert(1021, MSG_TSCH_AXIS_STYLE, val_child);

    let mut cat_parent_10k = Vec::new();
    push_varint(&mut cat_parent_10k, 6, 2);
    push_varint(&mut cat_parent_10k, 7, 0);
    push_varint(&mut cat_parent_10k, 29, 1);
    push_varint(&mut cat_parent_10k, 36, 2);
    push_varint(&mut cat_parent_10k, 39, 0);
    let mut cat_parent = Vec::new();
    push_bytes(&mut cat_parent, 10_000, &cat_parent_10k);
    store.insert(1022, MSG_TSCH_AXIS_STYLE, cat_parent);

    let mut cat_child_10k = Vec::new();
    push_varint(&mut cat_child_10k, 7, 1);
    push_varint(&mut cat_child_10k, 36, 3);
    push_varint(&mut cat_child_10k, 39, 1);
    let mut cat_child = Vec::new();
    push_bytes(&mut cat_child, 1, &encode_style_header_with_parent(1022));
    push_bytes(&mut cat_child, 10_000, &cat_child_10k);
    store.insert(1023, MSG_TSCH_AXIS_STYLE, cat_child);

    let grid = encode_grid(&["Q1", "Q2"], &["Throughput"], &[&[120.0], &[180.0]]);
    let mut m10k = Vec::new();
    push_varint(&mut m10k, 1, 1);
    push_bytes(&mut m10k, 7, &grid);
    push_bytes(&mut m10k, 9, &encode_ref(1010));
    push_bytes(&mut m10k, 13, &encode_ref(1021));
    push_bytes(&mut m10k, 15, &encode_ref(1023));
    for pid in [1001u64, 1002, 1003, 1004] {
        push_bytes(&mut m10k, 20, &encode_ref(pid));
    }
    let mut ch = Vec::new();
    push_bytes(&mut ch, 1, &encode_drawable_size(340.0, 120.0));
    push_bytes(&mut ch, 10_000, &m10k);

    let dec = decode_chart_archive_5021(&ch, &store, &budget).unwrap();
    assert_eq!(dec.overrides.font_family.as_deref(), Some("Cambria"));
    assert_eq!(dec.overrides.title_font_size_pt, Some(12.0));
    assert_eq!(dec.overrides.axis_label_font_size_pt, Some(10.0));

    let plan = solve_chart_layout_with_overrides(&dec.spec, &dec.overrides, &budget).unwrap();
    let svg = render_styled_chart_standalone_svg(&plan, 96);
    let px0 = plan.base.plot_box.x;
    let py1 = plan.base.plot_box.y + plan.base.plot_box.h;

    let ytick = svg
        .lines()
        .find(|l| l.contains("pgx2-chart-ytick"))
        .expect("expected Y-axis tick line");
    let yx1 = parse_svg_line_attr(ytick, "x1").unwrap();
    let yx2 = parse_svg_line_attr(ytick, "x2").unwrap();
    assert!(
        yx1 < yx2 && (yx2 - px0).abs() <= 1.0 && yx1 <= px0 - 2.5,
        "code 3 Y-tick must point strictly outside/left of axis: x1={yx1}, x2={yx2}, px0={px0}"
    );

    let xtick = svg
        .lines()
        .find(|l| l.contains("pgx2-chart-xtick"))
        .expect("expected X-axis tick line");
    let xy1 = parse_svg_line_attr(xtick, "y1").unwrap();
    let xy2 = parse_svg_line_attr(xtick, "y2").unwrap();
    assert!(
        xy1 > xy2 && (xy2 - py1).abs() <= 1.0 && xy1 >= py1 + 2.5,
        "code 3 X-tick must point strictly outside/below axis: y1={xy1}, y2={xy2}, py1={py1}"
    );
}

#[test]
fn regression_5022_f12_axis_stroke_and_f18_solid_clears_f17_gradient() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut cs_parent_10k = Vec::new();
    push_bytes(
        &mut cs_parent_10k,
        12,
        &encode_tsd_stroke(0.533, 0.533, 0.533, 1.0, &[]),
    );
    let mut cs_parent = Vec::new();
    push_bytes(&mut cs_parent, 10_000, &cs_parent_10k);
    store.insert(1100, MSG_TSCH_CHART_STYLE, cs_parent);

    let mut cs_child = Vec::new();
    push_bytes(&mut cs_child, 1, &encode_style_header_with_parent(1100));
    push_bytes(&mut cs_child, 10_000, &[]);
    store.insert(1101, MSG_TSCH_CHART_STYLE, cs_child);

    let mut cat_ax_10k = Vec::new();
    push_bytes(
        &mut cat_ax_10k,
        3,
        &encode_tsd_stroke(0.723, 0.723, 0.723, 1.0, &[]),
    );
    let mut cat_ax = Vec::new();
    push_bytes(&mut cat_ax, 10_000, &cat_ax_10k);
    store.insert(1102, MSG_TSCH_AXIS_STYLE, cat_ax);

    let mut theme_ser_10k = Vec::new();
    push_bytes(
        &mut theme_ser_10k,
        13,
        &encode_linear_gradient_fill(
            &[(0.0, 0.1, 0.2, 0.9, 1.0), (1.0, 0.2, 0.8, 0.4, 1.0)],
            90.0,
        ),
    );
    let mut theme_ser = Vec::new();
    push_bytes(&mut theme_ser, 10_000, &theme_ser_10k);
    store.insert(1103, MSG_TSCH_SERIES_STYLE, theme_ser);

    let mut override_ser_10k = Vec::new();
    push_bytes(
        &mut override_ser_10k,
        13,
        &encode_tsd_fill(0.145, 0.388, 0.922, 1.0),
    );
    let mut override_ser = Vec::new();
    push_bytes(&mut override_ser, 10_000, &override_ser_10k);
    store.insert(1104, MSG_TSCH_SERIES_STYLE, override_ser);

    let grid = encode_grid(&["Q1", "Q2"], &["SeriesA"], &[&[50.0], &[90.0]]);
    let mut f18 = Vec::new();
    push_bytes(&mut f18, 2, &encode_sparse_entry(0, 1104));
    let mut m10k = Vec::new();
    push_varint(&mut m10k, 1, 1);
    push_bytes(&mut m10k, 7, &grid);
    push_bytes(&mut m10k, 9, &encode_ref(1101));
    push_bytes(&mut m10k, 15, &encode_ref(1102));
    push_bytes(&mut m10k, 17, &encode_ref(1103));
    push_bytes(&mut m10k, 18, &f18);
    let mut ch = Vec::new();
    push_bytes(&mut ch, 1, &encode_drawable_size(320.0, 120.0));
    push_bytes(&mut ch, 10_000, &m10k);

    let dec = decode_chart_archive_5021(&ch, &store, &budget).unwrap();
    let ax_st = dec
        .overrides
        .axis_stroke
        .as_ref()
        .expect("expected 5022.f12 axis stroke");
    assert_eq!(ax_st.color_rgba, 0x8888_88FF);

    let plan = solve_chart_layout_with_overrides(&dec.spec, &dec.overrides, &budget).unwrap();
    let svg = render_styled_chart_standalone_svg(&plan, 96);
    assert!(svg.contains("stroke=\"#888888\""));
    assert!(
        !svg.contains("fill:url(#pgx2-chart-grad-0)"),
        "solid f18 series override must clear inherited f17 theme gradient"
    );
}

#[test]
fn regression_empty_fill_clears_pie_slice_and_stacked_area_opaque_no_markers() {
    let budget = SecurityBudget::strict_default();
    let mut store = TschStyleObjectStore::new();

    let mut parent_10k = Vec::new();
    push_bytes(&mut parent_10k, 17, &encode_tsd_fill(0.1, 0.5, 0.9, 1.0));
    push_bytes(&mut parent_10k, 11, &encode_tsd_fill(0.1, 0.5, 0.9, 1.0));
    push_varint(&mut parent_10k, 60, 1);
    let mut parent_ser = Vec::new();
    push_bytes(&mut parent_ser, 10_000, &parent_10k);
    store.insert(1200, MSG_TSCH_SERIES_STYLE, parent_ser);

    let mut empty_fill_10k = Vec::new();
    push_bytes(&mut empty_fill_10k, 17, &[]);
    let mut empty_fill_ser = Vec::new();
    push_bytes(
        &mut empty_fill_ser,
        1,
        &encode_style_header_with_parent(1200),
    );
    push_bytes(&mut empty_fill_ser, 10_000, &empty_fill_10k);
    store.insert(1201, MSG_TSCH_SERIES_STYLE, empty_fill_ser);

    let mut area_child_10k = Vec::new();
    push_bytes(
        &mut area_child_10k,
        11,
        &encode_tsd_fill(0.03, 0.57, 0.70, 1.0),
    );
    push_varint(&mut area_child_10k, 69, 0);
    let mut area_child_ser = Vec::new();
    push_bytes(
        &mut area_child_ser,
        1,
        &encode_style_header_with_parent(1200),
    );
    push_bytes(&mut area_child_ser, 10_000, &area_child_10k);
    store.insert(1202, MSG_TSCH_SERIES_STYLE, area_child_ser);

    let pie_grid = encode_grid(&["CPU"], &["Parser", "Layout"], &[&[40.0, 60.0]]);
    let mut f18_pie = Vec::new();
    push_bytes(&mut f18_pie, 2, &encode_sparse_entry(0, 1201));
    let mut m10k_pie = Vec::new();
    push_varint(&mut m10k_pie, 1, 5);
    push_bytes(&mut m10k_pie, 7, &pie_grid);
    push_bytes(&mut m10k_pie, 17, &encode_ref(1200));
    push_bytes(&mut m10k_pie, 18, &f18_pie);
    let mut ch_pie = Vec::new();
    push_bytes(&mut ch_pie, 1, &encode_drawable_size(260.0, 180.0));
    push_bytes(&mut ch_pie, 10_000, &m10k_pie);

    let dec_pie = decode_chart_archive_5021(&ch_pie, &store, &budget).unwrap();
    assert_eq!(
        dec_pie.spec.series[0].color_override_rgba,
        Some(0x0000_0000)
    );
    let plan_pie =
        solve_chart_layout_with_overrides(&dec_pie.spec, &dec_pie.overrides, &budget).unwrap();
    let svg_pie = render_styled_chart_standalone_svg(&plan_pie, 96);
    assert!(
        svg_pie.contains("fill-opacity=\"0.00\""),
        "empty TSD.FillArchive on pie slice 0 must render transparent"
    );

    let area_grid = encode_grid(
        &["W1", "W2", "W3"],
        &["Glyph"],
        &[&[10.0], &[15.0], &[18.0]],
    );
    let mut f18_area = Vec::new();
    push_bytes(&mut f18_area, 2, &encode_sparse_entry(0, 1202));
    let mut m10k_area = Vec::new();
    push_varint(&mut m10k_area, 1, 8);
    push_bytes(&mut m10k_area, 7, &area_grid);
    push_bytes(&mut m10k_area, 17, &encode_ref(1200));
    push_bytes(&mut m10k_area, 18, &f18_area);
    let mut ch_area = Vec::new();
    push_bytes(&mut ch_area, 1, &encode_drawable_size(320.0, 140.0));
    push_bytes(&mut ch_area, 10_000, &m10k_area);

    let dec_area = decode_chart_archive_5021(&ch_area, &store, &budget).unwrap();
    assert_eq!(dec_area.spec.series[0].marker, MarkerSymbol::None);
    let plan_area =
        solve_chart_layout_with_overrides(&dec_area.spec, &dec_area.overrides, &budget).unwrap();
    assert_eq!(plan_area.base.lines_and_areas[0].stroke_width_pt, 0.0);
    assert!(plan_area.base.lines_and_areas[0].markers.is_empty());
    let svg_area = render_styled_chart_standalone_svg(&plan_area, 96);
    assert!(
        svg_area.contains("class=\"pgx2-chart-area\"")
            && svg_area.contains("fill-opacity=\"1.00\""),
        "native stacked area chart must emit opaque fill"
    );
}
