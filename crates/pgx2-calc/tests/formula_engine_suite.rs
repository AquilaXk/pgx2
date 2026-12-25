#![forbid(unsafe_code)]

//! Comprehensive formula engine integration suite for `pgx2-calc`:
//! math/trig, statistics, lookup/logic, Korean/Unicode text, date/time serials,
//! financial/engineering functions, matrix algebra, dirty-DAG incremental recalc,
//! and cycle/budget fail-closed guards.

use pgx2_calc::{
    all_builtin_function_names, apple_2001_seconds_to_serial_days, builtin_function_count,
    col_index_to_letters, col_letters_to_index, parse_formula_ast,
    serial_days_to_apple_2001_seconds, serial_days_to_ymdhms, ymd_to_serial_days, CalcError,
    CalcValue, CalcWorkbook, CellCoord,
};
use pgx2_contracts::SecurityBudget;

fn assert_num_near(val: CalcValue, expected: f64, tol: f64, label: &str) {
    let n = val
        .coerce_f64()
        .unwrap_or_else(|e| panic!("{}: expected number {}, got {:?}", label, expected, e));
    assert!(
        (n - expected).abs() <= tol,
        "{}: got {}, expected {} (tol {})",
        label,
        n,
        expected,
        tol
    );
}

#[test]
fn coordinate_bijection_and_builtin_registry_completeness() {
    for col in [0u32, 1, 25, 26, 27, 51, 52, 701, 702, 1000] {
        let letters = col_index_to_letters(col);
        assert_eq!(col_letters_to_index(&letters), Some(col));
    }
    assert!(builtin_function_count() >= 340);
    assert_eq!(all_builtin_function_names().len(), builtin_function_count());
}

#[test]
fn math_trigonometry_and_matrix_algebra_suite() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Math", 30, 8).unwrap();
    let formulas = [
        (0, "=SUM(10, 20, 30, -5)", 55.0, 1e-9),
        (1, "=PRODUCT(2, 3, 4, 5)", 120.0, 1e-9),
        (2, "=POWER(2, 10)", 1024.0, 1e-9),
        (3, "=SQRT(256)", 16.0, 1e-9),
        (4, "=ABS(-42.5) + ROUND(3.14159, 2)", 45.64, 1e-9),
        (5, "=FLOOR(17, 5) + CEILING(17, 5)", 35.0, 1e-9),
        (6, "=MOD(29, 6) + QUOTIENT(29, 6)", 9.0, 1e-9),
        (7, "=GCD(48, 18) + LCM(12, 18)", 42.0, 1e-9),
        (8, "=FACT(6)", 720.0, 1e-9),
        (9, "=COMBIN(10, 3)", 120.0, 1e-9),
        (10, "=SIN(PI()/2) + COS(0) + TAN(0)", 2.0, 1e-9),
        (11, "=LN(EXP(3)) + LOG10(1000)", 6.0, 1e-9),
        (
            12,
            "=DEGREES(PI()) + RADIANS(180)",
            180.0 + std::f64::consts::PI,
            1e-6,
        ),
        (13, "=SUMPRODUCT({2,3,4}, {10,20,30})", 200.0, 1e-9),
        (14, "=MDETERM({4,7;2,6})", 10.0, 1e-9),
        (15, "=INDEX(MMULT({1,2;3,4}, {5,6;7,8}), 2, 2)", 50.0, 1e-9),
        (16, "=INDEX(TRANSPOSE({1,2,3;4,5,6}), 3, 2)", 6.0, 1e-9),
        (17, "=SUMSQ(3, 4)", 25.0, 1e-9),
        (18, "=SIGN(-99) + SIGN(0) + SIGN(42)", 0.0, 1e-9),
        (19, "=INT(7.9) + TRUNC(-7.9)", 0.0, 1e-9),
    ];
    for &(row, expr, _, _) in &formulas {
        wb.set_formula(s, CellCoord::new(row, 0), expr).unwrap();
    }
    wb.recalc_all().unwrap();
    for &(row, expr, expected, tol) in &formulas {
        assert_num_near(wb.get_value(s, CellCoord::new(row, 0)), expected, tol, expr);
    }
}

#[test]
fn statistics_conditional_aggregation_and_lookup_suite() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Stats", 25, 8).unwrap();
    let data = [
        ("Alpha", 10.0),
        ("Beta", 20.0),
        ("Alpha", 30.0),
        ("Gamma", 40.0),
        ("Beta", 50.0),
    ];
    for (r, &(cat, v)) in data.iter().enumerate() {
        wb.set_value(
            s,
            CellCoord::new(r as u32, 0),
            CalcValue::Text(cat.to_string()),
        );
        wb.set_value(s, CellCoord::new(r as u32, 1), CalcValue::Number(v));
    }

    let checks = [
        (0, "=AVERAGE(B1:B5)", 30.0, 1e-9),
        (1, "=MEDIAN(B1:B5)", 30.0, 1e-9),
        (2, "=MIN(B1:B5) + MAX(B1:B5)", 60.0, 1e-9),
        (3, "=COUNT(B1:B5)", 5.0, 1e-9),
        (4, "=COUNTA(A1:A5)", 5.0, 1e-9),
        (5, "=STDEV.P(B1:B5)", (200.0f64).sqrt(), 1e-6),
        (6, "=VAR.S(B1:B5)", 250.0, 1e-6),
        (7, "=PERCENTILE.INC(B1:B5, 0.5)", 30.0, 1e-6),
        (8, "=LARGE(B1:B5, 2) + SMALL(B1:B5, 2)", 60.0, 1e-9),
        (9, "=SUMIF(A1:A5, \"Alpha\", B1:B5)", 40.0, 1e-9),
        (10, "=COUNTIF(B1:B5, \">25\")", 3.0, 1e-9),
        (11, "=AVERAGEIF(A1:A5, \"Beta\", B1:B5)", 35.0, 1e-9),
        (12, "=VLOOKUP(\"Gamma\", A1:B5, 2, FALSE)", 40.0, 1e-9),
        (13, "=INDEX(B1:B5, MATCH(\"Gamma\", A1:A5, 0))", 40.0, 1e-9),
        (14, "=XLOOKUP(\"Beta\", A1:A5, B1:B5)", 20.0, 1e-9),
        (15, "=CHOOSE(3, 100, 200, 300, 400)", 300.0, 1e-9),
        (16, "=IFS(B1>50, 1, B2>=20, 2, TRUE, 3)", 2.0, 1e-9),
        (
            17,
            "=SWITCH(A4, \"Alpha\", 1, \"Gamma\", 99, 0)",
            99.0,
            1e-9,
        ),
    ];
    for &(row, expr, _, _) in &checks {
        wb.set_formula(s, CellCoord::new(row, 3), expr).unwrap();
    }
    wb.recalc_all().unwrap();
    for &(row, expr, expected, tol) in &checks {
        assert_num_near(wb.get_value(s, CellCoord::new(row, 3)), expected, tol, expr);
    }
}

#[test]
fn unicode_korean_text_date_and_financial_functions_suite() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("TextFin", 25, 6).unwrap();
    wb.set_value(
        s,
        CellCoord::new(0, 0),
        CalcValue::Text("클린룸 Pages 엔진 2026".to_string()),
    );
    wb.set_formula(s, CellCoord::new(0, 1), "=LEN(A1)").unwrap();
    wb.set_formula(s, CellCoord::new(1, 1), "=LEFT(A1, 3)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(2, 1), "=RIGHT(A1, 4)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(3, 1), "=MID(A1, 5, 5)")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(4, 1),
        "=SUBSTITUTE(A1, \"2026\", \"v1.0\")",
    )
    .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(5, 1),
        "=UPPER(\"hello\") & \"-\" & LOWER(\"WORLD\")",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(6, 1), "=TRIM(\"  spaced   text  \")")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(7, 1),
        "=TEXTJOIN(\", \", TRUE, \"KR\", \"\", \"US\", \"JP\")",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(8, 1), "=YEAR(DATE(2026, 12, 25))")
        .unwrap();
    wb.set_formula(s, CellCoord::new(9, 1), "=MONTH(DATE(2026, 12, 25))")
        .unwrap();
    wb.set_formula(s, CellCoord::new(10, 1), "=DAY(DATE(2026, 12, 25))")
        .unwrap();
    wb.set_formula(s, CellCoord::new(11, 1), "=FV(0.05, 10, 0, -1000)")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(12, 1),
        "=PV(0.05, 10, 0, -1628.894626777442)",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(13, 1), "=NPV(0.10, 110, 121, 133.1)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(14, 1), "=PMT(0.06/12, 12, -12000)")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(15, 1),
        "=HEX2DEC(\"FF\") + BIN2DEC(\"1010\")",
    )
    .unwrap();

    wb.recalc_all().unwrap();
    assert_num_near(wb.get_value(s, CellCoord::new(0, 1)), 17.0, 1e-9, "LEN");
    assert_eq!(
        wb.get_value(s, CellCoord::new(1, 1)),
        CalcValue::Text("클린룸".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(2, 1)),
        CalcValue::Text("2026".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(3, 1)),
        CalcValue::Text("Pages".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(4, 1)),
        CalcValue::Text("클린룸 Pages 엔진 v1.0".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 1)),
        CalcValue::Text("HELLO-world".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(6, 1)),
        CalcValue::Text("spaced text".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 1)),
        CalcValue::Text("KR, US, JP".to_string())
    );
    assert_num_near(wb.get_value(s, CellCoord::new(8, 1)), 2026.0, 1e-9, "YEAR");
    assert_num_near(wb.get_value(s, CellCoord::new(9, 1)), 12.0, 1e-9, "MONTH");
    assert_num_near(wb.get_value(s, CellCoord::new(10, 1)), 25.0, 1e-9, "DAY");
    assert_num_near(
        wb.get_value(s, CellCoord::new(11, 1)),
        1628.894626777442,
        1e-5,
        "FV",
    );
    assert_num_near(wb.get_value(s, CellCoord::new(12, 1)), 1000.0, 1e-4, "PV");
    assert_num_near(wb.get_value(s, CellCoord::new(13, 1)), 300.0, 1e-4, "NPV");
    assert_num_near(
        wb.get_value(s, CellCoord::new(14, 1)),
        1032.797156,
        1e-3,
        "PMT",
    );
    assert_num_near(
        wb.get_value(s, CellCoord::new(15, 1)),
        265.0,
        1e-9,
        "HEX2DEC+BIN2DEC",
    );

    let serial = ymd_to_serial_days(2026, 12, 25);
    let secs = serial_days_to_apple_2001_seconds(serial);
    let back = apple_2001_seconds_to_serial_days(secs);
    assert!((back - serial).abs() < 1e-9);
    let (y, m, d, _, _, _) = serial_days_to_ymdhms(back);
    assert_eq!((y, m, d), (2026, 12, 25));
}

#[test]
fn dirty_dag_incremental_recalc_and_cycle_detection() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Dag", 200, 4).unwrap();
    wb.set_value(s, CellCoord::new(0, 0), CalcValue::Number(10.0));
    wb.set_value(s, CellCoord::new(0, 2), CalcValue::Number(100.0));

    for r in 1..60u32 {
        wb.set_formula(s, CellCoord::new(r, 0), &format!("=A{} + 1", r))
            .unwrap();
    }
    for r in 1..60u32 {
        wb.set_formula(s, CellCoord::new(r, 2), &format!("=C{} + 2", r))
            .unwrap();
    }
    let full_stats = wb.recalc_all().unwrap();
    assert!(full_stats.evaluated_cells >= 118);
    assert_num_near(
        wb.get_value(s, CellCoord::new(59, 0)),
        69.0,
        1e-9,
        "chain A",
    );
    assert_num_near(
        wb.get_value(s, CellCoord::new(59, 2)),
        218.0,
        1e-9,
        "chain C",
    );

    wb.set_value(s, CellCoord::new(0, 0), CalcValue::Number(100.0));
    let dirty_stats = wb.recalc_dirty().unwrap();
    assert!(
        dirty_stats.evaluated_cells < full_stats.evaluated_cells,
        "dirty recalc ({}) must prune untouched chain C (full={})",
        dirty_stats.evaluated_cells,
        full_stats.evaluated_cells
    );
    assert_num_near(
        wb.get_value(s, CellCoord::new(59, 0)),
        159.0,
        1e-9,
        "updated chain A",
    );
    assert_num_near(
        wb.get_value(s, CellCoord::new(59, 2)),
        218.0,
        1e-9,
        "untouched chain C",
    );

    let mut cyc = CalcWorkbook::default();
    let cs = cyc.add_sheet("Cycle", 4, 4).unwrap();
    cyc.set_formula(cs, CellCoord::new(0, 0), "=A2 + 1")
        .unwrap();
    cyc.set_formula(cs, CellCoord::new(1, 0), "=A1 + 1")
        .unwrap();
    let _ = cyc.recalc_all();
    assert!(matches!(
        cyc.get_value(cs, CellCoord::new(0, 0)),
        CalcValue::Error(CalcError::Cycle)
    ));

    let budget = SecurityBudget::strict_default();
    let deep_parens = format!("={}{}{}", "(".repeat(400), "1", ")".repeat(400));
    assert!(parse_formula_ast(&deep_parens, &budget).is_err());
    assert!(parse_formula_ast("=1 + * 2", &budget).is_err());
}
