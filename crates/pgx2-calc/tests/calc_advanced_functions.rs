#![forbid(unsafe_code)]

//! Advanced function coverage for `pgx2-calc`: financial cashflows, engineering bit/base ops,
//! statistical regression & multi-criteria aggregations, date arithmetic, and matrix algebra.

use pgx2_calc::*;

fn eval_single(formula: &str) -> CalcValue {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("S1", 10, 10).unwrap();
    wb.set_formula(s, CellCoord::new(0, 0), formula).unwrap();
    wb.recalc_all().unwrap();
    wb.get_value(s, CellCoord::new(0, 0))
}

fn assert_num_near(formula: &str, expected: f64, tol: f64) {
    match eval_single(formula) {
        CalcValue::Number(v) => assert!(
            (v - expected).abs() <= tol,
            "formula={} got={} expected={}",
            formula,
            v,
            expected
        ),
        other => panic!(
            "formula={} returned {:?}, expected {}",
            formula, other, expected
        ),
    }
}

#[test]
fn financial_pmt_nper_rate_sln_db_and_syd_match_standard_formulas() {
    assert_num_near("=PMT(0.05/12, 12, 1200)", -102.72898, 0.01);
    assert_num_near("=NPER(0.1, -100, 316.9865446)", 4.0, 0.01);
    assert_num_near("=RATE(10, 0, -1000, 1628.894626777442)", 0.05, 0.001);
    assert_num_near("=SLN(10000, 1000, 9)", 1000.0, 1e-6);
    assert_num_near("=SYD(10000, 1000, 9, 1)", 1800.0, 1e-6);
    assert_num_near("=DB(10000, 1000, 5, 1)", 3690.0, 5.0);
    assert_num_near("=DDB(10000, 1000, 5, 1)", 4000.0, 1e-4);
    assert_num_near("=EFFECT(0.12, 12)", 0.126825, 1e-4);
    assert_num_near("=NOMINAL(0.126825, 12)", 0.12, 1e-4);
}

#[test]
fn engineering_bitwise_and_radix_conversions_cover_all_bases() {
    assert_eq!(eval_single("=BIN2DEC(\"101010\")"), CalcValue::Number(42.0));
    assert_eq!(
        eval_single("=DEC2BIN(42)"),
        CalcValue::Text("101010".to_string())
    );
    assert_eq!(eval_single("=OCT2DEC(\"77\")"), CalcValue::Number(63.0));
    assert_eq!(
        eval_single("=DEC2OCT(63)"),
        CalcValue::Text("77".to_string())
    );
    assert_eq!(
        eval_single("=HEX2BIN(\"A\")"),
        CalcValue::Text("1010".to_string())
    );
    assert_eq!(
        eval_single("=BIN2HEX(\"11111111\")"),
        CalcValue::Text("FF".to_string())
    );
    assert_eq!(eval_single("=BITAND(13, 7)"), CalcValue::Number(5.0));
    assert_eq!(eval_single("=BITOR(12, 5)"), CalcValue::Number(13.0));
    assert_eq!(eval_single("=BITXOR(12, 5)"), CalcValue::Number(9.0));
    assert_eq!(eval_single("=BITLSHIFT(3, 4)"), CalcValue::Number(48.0));
    assert_eq!(eval_single("=BITRSHIFT(48, 4)"), CalcValue::Number(3.0));
    assert_eq!(eval_single("=DELTA(5, 5)"), CalcValue::Number(1.0));
    assert_eq!(eval_single("=DELTA(5, 4)"), CalcValue::Number(0.0));
    assert_eq!(eval_single("=GESTEP(5, 4)"), CalcValue::Number(1.0));
    assert_eq!(eval_single("=GESTEP(3, 4)"), CalcValue::Number(0.0));
}

#[test]
fn statistical_regression_variance_and_multi_criteria_aggregations() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Reg", 12, 6).unwrap();
    let data = [
        ("North", "Q1", 1.0, 3.0),
        ("North", "Q2", 2.0, 5.0),
        ("South", "Q1", 3.0, 7.0),
        ("South", "Q2", 4.0, 9.0),
        ("North", "Q1", 5.0, 11.0),
    ];
    for (i, (reg, q, x, y)) in data.iter().enumerate() {
        let r = i as u32;
        wb.set_value(s, CellCoord::new(r, 0), CalcValue::Text((*reg).to_string()));
        wb.set_value(s, CellCoord::new(r, 1), CalcValue::Text((*q).to_string()));
        wb.set_value(s, CellCoord::new(r, 2), CalcValue::Number(*x));
        wb.set_value(s, CellCoord::new(r, 3), CalcValue::Number(*y));
    }
    wb.set_formula(s, CellCoord::new(6, 0), "=SLOPE(D1:D5, C1:C5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(6, 1), "=INTERCEPT(D1:D5, C1:C5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(6, 2), "=CORREL(C1:C5, D1:D5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(6, 3), "=VAR.P(C1:C5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(6, 4), "=STDEV.P(C1:C5)")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(7, 0),
        "=SUMIFS(D1:D5, A1:A5, \"North\", B1:B5, \"Q1\")",
    )
    .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(7, 1),
        "=COUNTIFS(A1:A5, \"North\", B1:B5, \"Q1\")",
    )
    .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(7, 2),
        "=AVERAGEIF(A1:A5, \"South\", D1:D5)",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(7, 3), "=SUMPRODUCT(C1:C5, D1:D5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(7, 4), "=PERCENTILE(C1:C5, 0.5)")
        .unwrap();
    wb.recalc_all().unwrap();

    if let CalcValue::Number(v) = wb.get_value(s, CellCoord::new(6, 0)) {
        assert!((v - 2.0).abs() < 1e-6);
    } else {
        panic!("expected SLOPE=2");
    }
    if let CalcValue::Number(v) = wb.get_value(s, CellCoord::new(6, 1)) {
        assert!((v - 1.0).abs() < 1e-6);
    } else {
        panic!("expected INTERCEPT=1");
    }
    if let CalcValue::Number(v) = wb.get_value(s, CellCoord::new(6, 2)) {
        assert!((v - 1.0).abs() < 1e-6);
    } else {
        panic!("expected CORREL=1");
    }
    if let CalcValue::Number(v) = wb.get_value(s, CellCoord::new(6, 3)) {
        assert!((v - 2.0).abs() < 1e-6);
    } else {
        panic!("expected VAR.P=2");
    }
    if let CalcValue::Number(v) = wb.get_value(s, CellCoord::new(6, 4)) {
        assert!((v - 2.0f64.sqrt()).abs() < 1e-6);
    } else {
        panic!("expected STDEV.P=sqrt(2)");
    }
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 0)),
        CalcValue::Number(14.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 1)),
        CalcValue::Number(2.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 2)),
        CalcValue::Number(8.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 3)),
        CalcValue::Number(125.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 4)),
        CalcValue::Number(3.0)
    );
}

#[test]
fn text_search_replace_exact_rept_and_calendar_date_functions() {
    assert_eq!(
        eval_single("=FIND(\"Room\", \"CleanRoom\")"),
        CalcValue::Number(6.0)
    );
    assert_eq!(
        eval_single("=SEARCH(\"room\", \"CleanRoom\")"),
        CalcValue::Number(6.0)
    );
    assert_eq!(
        eval_single("=REPLACE(\"abcdef\", 2, 3, \"XY\")"),
        CalcValue::Text("aXYef".to_string())
    );
    assert_eq!(
        eval_single("=REPT(\"ab\", 3)"),
        CalcValue::Text("ababab".to_string())
    );
    assert_eq!(
        eval_single("=EXACT(\"ABC\", \"ABC\")"),
        CalcValue::Bool(true)
    );
    assert_eq!(
        eval_single("=EXACT(\"ABC\", \"abc\")"),
        CalcValue::Bool(false)
    );
    assert_eq!(eval_single("=CODE(\"A\")"), CalcValue::Number(65.0));
    assert_eq!(eval_single("=CHAR(65)"), CalcValue::Text("A".to_string()));
    assert_eq!(eval_single("=VALUE(\"123.5\")"), CalcValue::Number(123.5));
    assert_eq!(
        eval_single("=CONCAT(\"PG\", \"X\", \"2\")"),
        CalcValue::Text("PGX2".to_string())
    );
    assert_eq!(
        eval_single("=PROPER(\"clean room engine\")"),
        CalcValue::Text("Clean Room Engine".to_string())
    );
    assert_eq!(
        eval_single("=DAY(EOMONTH(DATE(2024, 2, 10), 0))"),
        CalcValue::Number(29.0)
    );
    assert_eq!(
        eval_single("=MONTH(EDATE(DATE(2026, 1, 15), 3))"),
        CalcValue::Number(4.0)
    );
    assert_eq!(
        eval_single("=DATEDIF(DATE(2026, 1, 1), DATE(2026, 1, 31), \"D\")"),
        CalcValue::Number(30.0)
    );
}

#[test]
fn logical_ifs_switch_coalescing_and_error_classification_functions() {
    assert_eq!(
        eval_single("=IFS(FALSE, 1, 2>1, 42, TRUE, 99)"),
        CalcValue::Number(42.0)
    );
    assert_eq!(
        eval_single("=SWITCH(\"B\", \"A\", 10, \"B\", 20, 0)"),
        CalcValue::Number(20.0)
    );
    assert_eq!(
        eval_single("=XOR(TRUE, FALSE, FALSE)"),
        CalcValue::Bool(true)
    );
    assert_eq!(eval_single("=XOR(TRUE, TRUE)"), CalcValue::Bool(false));
    assert_eq!(eval_single("=ISNUMBER(42)"), CalcValue::Bool(true));
    assert_eq!(eval_single("=ISTEXT(\"hi\")"), CalcValue::Bool(true));
    assert_eq!(eval_single("=ISLOGICAL(TRUE)"), CalcValue::Bool(true));
    assert_eq!(eval_single("=ISERROR(1/0)"), CalcValue::Bool(true));
    assert_eq!(eval_single("=ISBLANK(\"\")"), CalcValue::Bool(false));
    assert_eq!(
        eval_single("=IFNA(NA(), \"fallback\")"),
        CalcValue::Text("fallback".to_string())
    );
}

#[test]
fn matrix_transpose_determinant_and_criteria_predicate_evaluation() {
    assert_num_near("=INDEX(TRANSPOSE({1,2,3;4,5,6}), 3, 2)", 6.0, 1e-9);
    assert_num_near("=MDETERM({4,7;2,6})", 10.0, 1e-6);

    let pred_gt = CriteriaPredicate::compile(&CalcValue::Text(">10".to_string()));
    assert!(pred_gt.matches(&CalcValue::Number(15.0)));
    assert!(!pred_gt.matches(&CalcValue::Number(5.0)));

    let pred_wild = CriteriaPredicate::compile(&CalcValue::Text("pg*2".to_string()));
    assert!(pred_wild.matches(&CalcValue::Text("pgx2".to_string())));
    assert!(!pred_wild.matches(&CalcValue::Text("docx4".to_string())));
}
