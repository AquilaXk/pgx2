#![forbid(unsafe_code)]

use pgx2::pgx2_chart::{build_curve_svg_path, compute_error_bar_intervals, solve_series_trendline};
use pgx2::pgx2_equation::{lookup_latex_symbol, map_styled_unicode_string, MathFontVariant};
use pgx2::prelude::*;
use pgx2::{
    compile_latex_equation, compile_mathml_equation, decimate_lttb_with_extrema_bitset,
    export_iwa_to_pages09, lookup_atom_spacing_mu_bitlut, migrate_pages09_to_iwa,
    naive_atom_spacing_mu, naive_pairwise_place_labels, open_pages09_zip_bytes,
    parse_latex_equation, render_chart_standalone_svg, solve_chart_layout,
    solve_synchronized_dual_y_axes, write_pages09_xml, write_pages09_zip_bytes, AtomClass,
    AxisConfig, EquationError, LabelOccupancyBitGrid, MathStyle, MathStyleLevel, PagePrimitive,
    PhysicalScanStrategy, WaveStatus, TEX_SYMBOL_TABLE,
};
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use std::fs;

#[test]
fn suite_101_all_six_real_samples_wave6_chart_equation_inspection_and_injection() {
    let mut tested = 0usize;
    for &(name, expected_bytes) in REAL_SAMPLE_CORPUS {
        let path = sample_pages_path(name);
        let bytes = fs::read(&path).expect("read real sample");
        assert_eq!(bytes.len(), expected_bytes);

        let mut ed = Editor::open_bytes(&bytes).expect("open real sample");
        let c_rep = ed.inspect_charts(true).expect("inspect charts");
        let e_rep = ed.inspect_equations().expect("inspect equations");
        assert_eq!(c_rep.chart_count, c_rep.charts.len());
        assert!(e_rep.symbol_table_entries >= 170);

        if name == "iwaread_go-magnetar.pages" {
            let chart_id = ed.session.doc.allocate_object_id().unwrap();
            let mut spec = ChartSpec::new(
                "Magnetar Sample Metrics",
                ChartKind::ColumnClustered,
                420.0,
                240.0,
            );
            spec.categories = vec!["T1".to_string(), "T2".to_string(), "T3".to_string()];
            spec.series
                .push(ChartSeries::new("Cells", vec![28.0, 48.0, 12.0]).with_data_labels(true));
            ed.session
                .doc
                .upsert_chart(&PagesChart {
                    chart_id,
                    anchor: ShapeAnchor::PageFloating { page_index: 0 },
                    x_pt: 72.0,
                    y_pt: 420.0,
                    z_order: 5,
                    spec,
                })
                .unwrap();

            let eq_id = ed.session.doc.allocate_object_id().unwrap();
            let peq = PagesEquation::from_latex(
                eq_id,
                ShapeAnchor::PageFloating { page_index: 0 },
                r"B_{\text{mag}} = \frac{\mu_0 M}{4\pi r^3}",
                true,
                13.0,
                0x0F17_2AFF,
                &SecurityBudget::strict_default(),
            )
            .unwrap();
            ed.session.doc.upsert_equation(&peq).unwrap();

            let saved = ed.flush_and_save_pages_bytes().unwrap();
            let mut reopened = Editor::open_bytes(&saved).unwrap();
            assert_eq!(reopened.inspect_charts(true).unwrap().chart_count, 1);
            assert_eq!(reopened.inspect_equations().unwrap().equation_count, 1);
            let (scene, _) = reopened.layout(Dpi::Css96).unwrap();
            let svg0 = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
            assert!(svg0.contains("pgx2-chart"));
            assert!(svg0.contains("pgx2-equation"));
        }
        tested += 1;
    }
    assert_eq!(tested, 6);
}

#[test]
fn suite_102_all_fourteen_chart_kinds_layout_and_ppi_svg_parity() {
    let budget = SecurityBudget::strict_default();
    let all_kinds = [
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
    for kind in all_kinds {
        let mut spec = ChartSpec::new("전 차트 패밀리 검증", kind, 460.0, 280.0);
        spec.subtitle = format!("Kind={}", kind.canonical_name());
        spec.categories = vec![
            "서울".to_string(),
            "판교".to_string(),
            "대전".to_string(),
            "부산".to_string(),
        ];
        let mut s1 =
            ChartSeries::new("클라우드", vec![120.0, 185.0, 140.0, 210.0]).with_data_labels(true);
        s1.x_values = vec![10.0, 25.0, 40.0, 60.0];
        s1.bubble_sizes = vec![18.0, 42.0, 27.0, 64.0];

        let mut s2 = ChartSeries::new("성장률", vec![14.0, 22.5, 18.0, 29.0]);
        s2.x_values = vec![12.0, 28.0, 44.0, 62.0];
        s2.bubble_sizes = vec![24.0, 30.0, 48.0, 36.0];
        if kind == ChartKind::DualAxisCombo {
            s2 = s2
                .on_secondary_axis(ComboSeriesGlyph::Line)
                .with_smooth_curve();
        }
        spec.series = vec![s1, s2];

        let plan = solve_chart_layout(&spec, &budget).unwrap();
        for ppi in [72u32, 96, 144] {
            let svg = render_chart_standalone_svg(&plan, ppi);
            assert!(svg.contains(&format!("data-dpi=\"{}\"", ppi)));
            assert!(svg.contains(kind.canonical_name()));
        }
    }
}

#[test]
fn suite_103_live_table_formula_dag_to_chart_series_propagation() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("실시간 표-차트 수식 연동")
        .table(3, |t| {
            t.name("실적표")
                .header_row(&[
                    ("분기", CellAlign::Center),
                    ("원가", CellAlign::Right),
                    ("매출", CellAlign::Right),
                ])
                .row_cells(vec![
                    TableCell::text("1분기"),
                    TableCell::number(400.0),
                    TableCell::number(0.0),
                ])
                .row_cells(vec![
                    TableCell::text("2분기"),
                    TableCell::number(600.0),
                    TableCell::number(0.0),
                ])
                .row_cells(vec![
                    TableCell::text("3분기"),
                    TableCell::number(800.0),
                    TableCell::number(0.0),
                ])
                .formula(1, 2, "=B2 * 2.5")
                .formula(2, 2, "=B3 * 2.5")
                .formula(3, 2, "=B4 * 2.5");
        })
        .chart(
            "실적 추이",
            ChartKind::ColumnClustered,
            440.0,
            250.0,
            |c| {
                c.bind_categories("'실적표'::A2:A4")
                    .add_series(ChartSeries::from_table_range("원가", "'실적표'::B2:B4").unwrap())
                    .add_series(ChartSeries::from_table_range("매출", "'실적표'::C2:C4").unwrap());
            },
        )
        .build_editor()
        .unwrap();

    let (charts1, stats1) = editor.evaluate_charts().unwrap();
    assert_eq!(stats1.evaluated_cells, 3);
    assert_eq!(charts1[0].spec.categories, vec!["1분기", "2분기", "3분기"]);
    assert_eq!(
        charts1[0].spec.series[1].values,
        vec![1000.0, 1500.0, 2000.0]
    );

    let mut tables = editor.session.doc.tables().unwrap();
    tables[0].set_cell(1, 1, TableCell::number(1000.0));
    editor.session.doc.upsert_table(&tables[0]).unwrap();

    let (charts2, _) = editor.evaluate_charts().unwrap();
    assert_eq!(charts2[0].spec.series[1].values[0], 2500.0);
}

#[test]
fn suite_104_dual_axis_combo_synchronized_gridlines_and_axis_formatting() {
    let y1 = AxisConfig {
        value_prefix: "₩".to_string(),
        ..AxisConfig::default()
    };
    let y2 = AxisConfig {
        value_suffix: "%".to_string(),
        decimals: 1,
        ..AxisConfig::default()
    };

    let (ps, ss) = solve_synchronized_dual_y_axes(0.0, 4800.0, &y1, 0.0, 34.0, &y2, 5);
    assert_eq!(ps.major_ticks.len(), ss.major_ticks.len());
    assert!(ps.major_ticks.len() >= 4);

    let mut spec = ChartSpec::new("이중 축 동기화", ChartKind::DualAxisCombo, 480.0, 280.0);
    spec.primary_y_axis = y1;
    spec.secondary_y_axis = y2;
    spec.categories = vec![
        "Q1".to_string(),
        "Q2".to_string(),
        "Q3".to_string(),
        "Q4".to_string(),
    ];
    spec.series.push(ChartSeries::new(
        "매출",
        vec![1200.0, 2400.0, 3100.0, 4750.0],
    ));
    spec.series.push(
        ChartSeries::new("마진", vec![12.5, 19.0, 24.5, 33.0])
            .on_secondary_axis(ComboSeriesGlyph::Line),
    );
    let plan = solve_chart_layout(&spec, &SecurityBudget::strict_default()).unwrap();
    assert_eq!(plan.primary_y_ticks.len(), plan.secondary_y_ticks.len());
    for (t1, t2) in plan.primary_y_ticks.iter().zip(&plan.secondary_y_ticks) {
        assert!((t1.pos_pt - t2.pos_pt).abs() < 1e-3);
        assert!(t1.label.starts_with('₩'));
        assert!(t2.label.ends_with('%'));
    }
}

#[test]
fn suite_105_lttb_downsampling_with_extrema_keep_bitset_spike_preservation() {
    let mut raw = Vec::with_capacity(4096);
    for i in 0..4096usize {
        let mut y = ((i as f64) * 0.015).cos() * 25.0 + 100.0;
        if i == 1021 {
            y = 950.0;
        }
        if i == 3117 {
            y = -420.0;
        }
        raw.push((i as f64, y));
    }
    let (dec, keep) = decimate_lttb_with_extrema_bitset(&raw, 96);
    assert!(keep.is_kept(0));
    assert!(keep.is_kept(4095));
    assert!(keep.is_kept(1021));
    assert!(keep.is_kept(3117));
    assert!(dec.iter().any(|p| (p.1 - 950.0).abs() < 1e-9));
    assert!(dec.iter().any(|p| (p.1 - (-420.0)).abs() < 1e-9));
    assert!(dec.len() <= 104);
}

#[test]
fn suite_106_all_six_trendline_regressions_r2_badges_and_error_whiskers() {
    let xs = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let ys_lin: Vec<f64> = xs.iter().map(|&x| 3.5 * x + 12.0).collect();
    let tr_lin = solve_series_trendline(TrendlineKind::LinearOls, &xs, &ys_lin, 16).unwrap();
    assert!((tr_lin.r_squared.unwrap() - 1.0).abs() < 1e-9);
    assert!(tr_lin.formula_badge.contains("R²=1.000"));

    let ys_poly: Vec<f64> = xs.iter().map(|&x| 2.0 * x * x - 3.0 * x + 5.0).collect();
    let tr_poly = solve_series_trendline(TrendlineKind::PolynomialDeg2, &xs, &ys_poly, 16).unwrap();
    assert!(tr_poly.r_squared.unwrap() > 0.9999);

    let ys_exp: Vec<f64> = xs.iter().map(|&x| 4.0 * (0.35 * x).exp()).collect();
    let tr_exp = solve_series_trendline(TrendlineKind::Exponential, &xs, &ys_exp, 16).unwrap();
    assert!(tr_exp.r_squared.unwrap() > 0.999);

    let ys_log: Vec<f64> = xs.iter().map(|&x| 10.0 + 6.0 * x.ln()).collect();
    let tr_log = solve_series_trendline(TrendlineKind::Logarithmic, &xs, &ys_log, 16).unwrap();
    assert!(tr_log.r_squared.unwrap() > 0.999);

    let ys_pow: Vec<f64> = xs.iter().map(|&x| 2.5 * x.powf(1.6)).collect();
    let tr_pow = solve_series_trendline(TrendlineKind::Power, &xs, &ys_pow, 16).unwrap();
    assert!(tr_pow.r_squared.unwrap() > 0.999);

    let tr_ma = solve_series_trendline(TrendlineKind::MovingAverage(3), &xs, &ys_lin, 16).unwrap();
    assert_eq!(tr_ma.sampled_points.len(), 4);

    for eb in [
        ErrorBarSpec::FixedValue(5.0),
        ErrorBarSpec::Percentage(10.0),
        ErrorBarSpec::StdDev(1.0),
    ] {
        let spans = compute_error_bar_intervals(&ys_lin, eb);
        assert_eq!(spans.len(), ys_lin.len());
        assert!(spans[2].1 > spans[2].0);
    }
}

#[test]
fn suite_107_fritsch_carlson_monotone_cubic_spline_overshoot_prevention() {
    let pts = vec![
        (10.0f32, 100.0f32),
        (50.0, 100.0),
        (90.0, 100.0),
        (130.0, 20.0),
        (170.0, 20.0),
    ];
    let path_d = build_curve_svg_path(&pts, CurveInterpolation::MonotoneCubicHermite);
    assert!(path_d.contains(" C "));
    for token in path_d.split_whitespace() {
        if let Ok(val) = token.parse::<f32>() {
            assert!((9.9..=170.1).contains(&val));
        }
    }
}

#[test]
fn suite_108_label_occupancy_bitgrid_collision_free_nudging() {
    let mut anchors = Vec::new();
    for i in 0..40usize {
        anchors.push((
            120.0 + ((i % 5) as f32) * 8.0,
            100.0 + ((i / 5) as f32) * 14.0,
            36.0,
            12.0,
        ));
    }
    let naive = naive_pairwise_place_labels(400.0, 300.0, &anchors);
    let mut grid = LabelOccupancyBitGrid::new(400.0, 300.0, 4.0);
    let mut placed = Vec::new();
    for &(ax, ay, w, h) in &anchors {
        if let Some(r) = grid.try_place_nudged(ax, ay, w, h) {
            placed.push(r);
        }
    }
    assert!(!naive.is_empty() && !placed.is_empty());
    assert!(grid.occupied_cell_count() > 0);
    for i in 0..placed.len() {
        for j in (i + 1)..placed.len() {
            assert!(!placed[i].intersects(&placed[j]));
        }
    }
}

#[test]
fn suite_109_tex_symbol_table_170_plus_and_unicode_math_alphabets() {
    assert!(TEX_SYMBOL_TABLE.len() >= 170);
    for cmd in [
        "alpha",
        "beta",
        "gamma",
        "Omega",
        "int",
        "oint",
        "sum",
        "prod",
        "leq",
        "geq",
        "approx",
        "equiv",
        "Rightarrow",
        "mapsto",
        "infty",
        "partial",
        "nabla",
        "forall",
        "exists",
        "in",
        "subset",
        "cup",
        "cap",
        "otimes",
        "pm",
        "cdot",
        "times",
    ] {
        assert!(
            lookup_latex_symbol(cmd).is_some(),
            "missing TeX symbol \\{}",
            cmd
        );
    }
    let bb = map_styled_unicode_string("RNZQC", MathFontVariant::BlackboardBold);
    assert!(bb.contains('ℝ') && bb.contains('ℕ') && bb.contains('ℤ'));
    let cal = map_styled_unicode_string("FHL", MathFontVariant::Calligraphic);
    assert_ne!(cal, "FHL");
    assert_eq!(MathFontVariant::Bold.mathml_attr(), "bold");
}

#[test]
fn suite_110_knuth_8x8_atom_spacing_bitlut_exhaustive_256_state_equivalence() {
    let classes = [
        AtomClass::Ord,
        AtomClass::Op,
        AtomClass::Bin,
        AtomClass::Rel,
        AtomClass::Open,
        AtomClass::Close,
        AtomClass::Punct,
        AtomClass::Inner,
    ];
    let styles = [
        MathStyle::DISPLAY,
        MathStyle::TEXT,
        MathStyle {
            level: MathStyleLevel::Script,
            cramped: false,
        },
        MathStyle {
            level: MathStyleLevel::ScriptScript,
            cramped: true,
        },
    ];
    for &st in &styles {
        for &lc in &classes {
            for &rc in &classes {
                let fast = lookup_atom_spacing_mu_bitlut(lc, rc, st);
                let slow = naive_atom_spacing_mu(lc, rc, st);
                assert_eq!(fast, slow);
            }
        }
    }
    assert_eq!(
        lookup_atom_spacing_mu_bitlut(AtomClass::Ord, AtomClass::Rel, MathStyle::DISPLAY),
        5
    );
    assert_eq!(
        lookup_atom_spacing_mu_bitlut(
            AtomClass::Ord,
            AtomClass::Rel,
            MathStyle {
                level: MathStyleLevel::Script,
                cramped: false,
            }
        ),
        0
    );
}

#[test]
fn suite_111_fractions_radicals_stretchy_delimiters_matrices_and_cases() {
    let budget = SecurityBudget::strict_default();
    let tex = r"\left( \frac{\sqrt[3]{x^2 + 1}}{\displaystyle \sum_{k=1}^{n} k} \right) = \begin{bmatrix} \hat{a} & \vec{b} \\ \overline{c} & \text{한글수식} \end{bmatrix}";
    let bundle = compile_latex_equation(tex, 14.0, true, 0x0F17_2AFF, &budget).unwrap();
    assert!(bundle.typeset.width_pt > 80.0);
    assert!(bundle.typeset.ascent_pt > 12.0);
    assert!(bundle.typeset.descent_pt > 4.0);
    let (_, svg) = Editor::render_equation_latex_svg(tex, 14.0, true, Dpi::Retina144).unwrap();
    assert!(svg.contains("pgx2-eq-rule"));
    assert!(svg.contains("pgx2-eq-path"));
    assert!(svg.contains("한글수식"));
}

#[test]
fn suite_112_bidirectional_latex_and_w3c_mathml3_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let samples = [
        r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        r"\int_{0}^{\infty} e^{-x^2} dx = \frac{\sqrt{\pi}}{2}",
        r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
    ];
    for src in samples {
        let b1 = compile_latex_equation(src, 13.0, true, 0x0F17_2AFF, &budget).unwrap();
        assert!(b1.mathml.contains("http://www.w3.org/1998/Math/MathML"));
        assert!(b1.mathml.contains("application/x-tex"));

        let b2 = compile_mathml_equation(&b1.mathml, 13.0, 0x0F17_2AFF, &budget).unwrap();
        assert_eq!(b2.latex_source, b1.latex_source);
        assert!((b2.typeset.width_pt - b1.typeset.width_pt).abs() < 1.5);
    }

    let pure_mml = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\"><mfrac><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow><mn>2</mn></mfrac></math>";
    let b_pure = compile_mathml_equation(pure_mml, 12.0, 0x0F17_2AFF, &budget).unwrap();
    assert!(b_pure.typeset.width_pt > 10.0);
    assert!(b_pure.mathml.contains("<mfrac>"));
}

#[test]
fn suite_113_inline_and_display_equation_baseline_alignment_across_72_96_144_ppi() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("수식 베이스라인 정렬")
        .paragraph_with_inline_equation(
            "인라인 분수 ",
            r"\frac{a_1 + a_2}{b_1 + b_2}",
            " 는 본문 줄의 수학 축과 베이스라인에 정확히 맞춰집니다.",
            11.0,
        )
        .display_equation(
            r"\oint_{\partial \Omega} \mathbf{E} \cdot d\mathbf{l} = -\frac{d\Phi_B}{dt}",
            14.0,
        )
        .build_editor()
        .unwrap();

    let eqs = editor.session.doc.equations().unwrap();
    assert_eq!(eqs.len(), 2);
    assert!(!eqs[0].display_mode);
    assert!((eqs[0].baseline_shift_pt - (-eqs[0].descent_pt)).abs() < 1e-4);
    assert!(eqs[1].display_mode);

    for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144] {
        let (scene, _) = editor.layout(dpi).unwrap();
        let eq_prims = scene.pages[0]
            .primitives
            .iter()
            .filter(|p| matches!(p, PagePrimitive::EquationBox { .. }))
            .count();
        assert_eq!(eq_prims, 2);
        let svg = scene.render_page_svg_dpi(0, dpi).unwrap();
        assert!(svg.contains("class=\"pgx2-equation\""));
    }
}

#[test]
fn suite_114_pages09_xml_and_encrypted_iwpv2_chart_equation_roundtrip() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("Pages 09 및 iwpv2 암호화 왕복")
        .chart("연간 매출", ChartKind::Line, 420.0, 240.0, |c| {
            c.categories(&["2024", "2025", "2026"])
                .series_values("매출", &[120.0, 180.0, 260.0]);
        })
        .floating_chart(
            0,
            320.0,
            500.0,
            "비중",
            ChartKind::Donut,
            200.0,
            160.0,
            |c| {
                c.categories(&["코어", "클라우드"])
                    .series_values("비중", &[65.0, 35.0]);
            },
        )
        .display_equation(r"E = \sqrt{(mc^2)^2 + (pc)^2}", 13.0)
        .build_editor()
        .unwrap();

    let doc09 = export_iwa_to_pages09(&mut editor.session.doc).unwrap();
    let xml09 = write_pages09_xml(&doc09);
    assert!(xml09.contains("<sf:chart-info"));
    assert!(xml09.contains("<sf:equation"));
    let zip09 = write_pages09_zip_bytes(&doc09, true).unwrap();
    let parsed09 = open_pages09_zip_bytes(&zip09, &SecurityBudget::strict_default()).unwrap();
    let mut migrated = migrate_pages09_to_iwa(&parsed09).unwrap();
    assert_eq!(migrated.charts().unwrap().len(), 2);
    assert_eq!(migrated.equations().unwrap().len(), 1);

    let seed = [0x6Bu8; 32];
    let enc = editor
        .save_encrypted_pages_bytes_with_options("wave6-pw", Some("chart-eq"), 3000, &seed)
        .unwrap();
    let mut dec_ed = Editor::open_bytes_with_password(&enc, "wave6-pw").unwrap();
    assert_eq!(dec_ed.inspect_charts(false).unwrap().chart_count, 2);
    assert_eq!(dec_ed.inspect_equations().unwrap().equation_count, 1);
    let md = dec_ed.to_markdown().unwrap();
    assert!(md.contains("[Chart: 연간 매출"));
    assert!(md.contains("$$E = \\sqrt{(mc^2)^2 + (pc)^2}$$"));
}

#[test]
fn suite_115_security_budgets_b018_b019_b020_and_query_memo_plans() {
    let mut b18 = SecurityBudget::strict_default();
    b18 = b18.with_max_chart_data_points(12);
    let mut big_chart = ChartSpec::new("TooManyPoints", ChartKind::Scatter, 400.0, 240.0);
    big_chart.series.push(ChartSeries::new("S", vec![1.0; 20]));
    let e18 = solve_chart_layout(&big_chart, &b18).unwrap_err();
    assert_eq!(e18.code(), "PGX2-B018");

    let mut b19 = SecurityBudget::strict_default();
    b19 = b19.with_max_equation_ast_depth(4);
    let e19 = parse_latex_equation(r"\frac{\frac{\frac{\frac{1}{2}}{3}}{4}}{5}", &b19).unwrap_err();
    match e19 {
        EquationError::Budget(bv) => assert_eq!(bv.code(), "PGX2-B019"),
        other => panic!("expected PGX2-B019, got {:?}", other),
    }

    let mut b20 = SecurityBudget::strict_default();
    b20 = b20.with_max_equation_nodes(6);
    let e20 = parse_latex_equation("x_1 + x_2 + x_3 + x_4 + x_5 + x_6 + x_7", &b20).unwrap_err();
    match e20 {
        EquationError::Budget(bv) => assert_eq!(bv.code(), "PGX2-B020"),
        other => panic!("expected PGX2-B020, got {:?}", other),
    }

    let mut ed = DocumentBuilder::a4_korean()
        .paragraph("쿼리 메모이제이션 검증")
        .build_editor()
        .unwrap();
    let budget = SecurityBudget::strict_default();
    let mut cspec = ChartSpec::new("센서", ChartKind::Line, 400.0, 220.0);
    cspec.max_lttb_points_per_series = 64;
    cspec.series.push(ChartSeries::new("S1", vec![12.0; 300]));

    let (_, cp1) = pgx2::execute_memoized_chart_layout(
        &mut ed.optimizer,
        &mut ed.exec_memo,
        &ed.session.doc,
        &ed.session.dirty_paragraphs,
        &cspec,
        &budget,
    )
    .unwrap();
    assert!(matches!(
        cp1.scan_strategy,
        PhysicalScanStrategy::ChartLttbMemoPlan {
            digest_cache_hit: false,
            ..
        }
    ));
    let (_, cp2) = pgx2::execute_memoized_chart_layout(
        &mut ed.optimizer,
        &mut ed.exec_memo,
        &ed.session.doc,
        &ed.session.dirty_paragraphs,
        &cspec,
        &budget,
    )
    .unwrap();
    assert!(matches!(
        cp2.scan_strategy,
        PhysicalScanStrategy::ChartLttbMemoPlan {
            digest_cache_hit: true,
            ..
        }
    ));

    let (_, ep1) = pgx2::execute_memoized_equation_typeset(
        &mut ed.optimizer,
        &mut ed.exec_memo,
        &ed.session.doc,
        &ed.session.dirty_paragraphs,
        r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
        12.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(matches!(
        ep1.scan_strategy,
        PhysicalScanStrategy::EquationTexBoxMemoPlan {
            digest_cache_hit: false,
            ..
        }
    ));
    let (_, ep2) = pgx2::execute_memoized_equation_typeset(
        &mut ed.optimizer,
        &mut ed.exec_memo,
        &ed.session.doc,
        &ed.session.dirty_paragraphs,
        r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
        12.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(matches!(
        ep2.scan_strategy,
        PhysicalScanStrategy::EquationTexBoxMemoPlan {
            digest_cache_hit: true,
            ..
        }
    ));
}

#[test]
fn suite_116_wave6_capability_manifest_v0100_contract() {
    let manifest = EngineCapabilityManifest::current();
    assert_eq!(manifest.engine_version, env!("CARGO_PKG_VERSION"));
    assert!(manifest.abi_version_hex >= 0x000C_0000);
    assert!(manifest.active_wave >= 8);
    assert!(manifest.zero_external_crates);
    assert!(manifest.forbid_unsafe_code);
    assert!(manifest.commands.iter().any(|c| c.name == "inspect-chart"));
    assert!(manifest
        .commands
        .iter()
        .any(|c| c.name == "render-equation"));

    for wave in &manifest.waves[..=(manifest.active_wave as usize)] {
        assert_eq!(wave.status, WaveStatus::Completed);
    }
}
