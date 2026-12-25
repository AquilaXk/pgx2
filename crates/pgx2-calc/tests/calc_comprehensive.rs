#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-calc`: A1 addressing, tokenizer/parser, AST budgets,
//! math/stats/logic/lookup/text/date/finance functions, incremental DAG recalculation, and cycles.

use pgx2_calc::*;
use pgx2_contracts::SecurityBudget;

#[test]
fn column_letter_and_index_conversion_roundtrips_wide_ranges() {
    for (idx, letters) in [
        (0u32, "A"),
        (25, "Z"),
        (26, "AA"),
        (27, "AB"),
        (51, "AZ"),
        (52, "BA"),
        (701, "ZZ"),
        (702, "AAA"),
    ] {
        assert_eq!(col_index_to_letters(idx), letters);
        assert_eq!(col_letters_to_index(letters), Some(idx));
    }
    assert_eq!(col_letters_to_index(""), None);
    assert_eq!(col_letters_to_index("123"), None);
}

#[test]
fn date_serial_and_apple_2001_epoch_conversions_roundtrip() {
    let d = ymd_to_serial_days(2026, 12, 25);
    let (y, m, day, hh, mm, ss) = serial_days_to_ymdhms(d);
    assert_eq!((y, m, day, hh, mm, ss), (2026, 12, 25, 0, 0, 0));

    let dt = ymdhms_to_serial_days(2026, 7, 4, 15, 30, 45);
    let (y2, m2, d2, h2, min2, s2) = serial_days_to_ymdhms(dt);
    assert_eq!((y2, m2, d2, h2, min2, s2), (2026, 7, 4, 15, 30, 45));

    let secs = serial_days_to_apple_2001_seconds(d);
    let back = apple_2001_seconds_to_serial_days(secs);
    assert!((back - d).abs() < 1e-6);
}

#[test]
fn numeric_parsing_and_formatting_handle_currency_percent_and_scientific() {
    assert_eq!(parse_numeric_string("42.5"), Some(42.5));
    assert_eq!(parse_numeric_string("1,234.50"), Some(1234.5));
    assert_eq!(parse_numeric_string("50%"), Some(0.5));
    assert_eq!(format_clean_f64(12.0), "12");
    assert_eq!(format_clean_f64(3.25), "3.25");
    assert!(!format_duration_human(3661.0).is_empty());
}

#[test]
fn formula_tokenizer_and_parser_respect_precedence_and_depth_budget() {
    let budget = SecurityBudget::strict_default();
    let toks = tokenize_formula("=1 + 2 * 3 ^ 2 - (4 / 2)").unwrap();
    assert!(toks.len() >= 10);
    let ast = parse_formula_ast("=1 + 2 * 3 ^ 2 - (4 / 2)", &budget).unwrap();
    assert!(matches!(ast, FormulaExpr::Binary { .. }));

    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_formula_ast_depth(4);
    let deep = format!("={}1{}", "(".repeat(12), ")".repeat(12));
    assert!(parse_formula_ast(&deep, &tiny).is_err());
}

#[test]
fn workbook_math_trigonometry_and_rounding_functions() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Math", 20, 4).unwrap();
    let formulas = [
        ("=ABS(-42.5)", 42.5),
        ("=SQRT(144)", 12.0),
        ("=POWER(2, 10)", 1024.0),
        ("=MOD(17, 5)", 2.0),
        ("=ROUND(7.65432, 2)", 7.65),
        ("=ROUNDUP(3.11, 1)", 3.2),
        ("=ROUNDDOWN(3.99, 1)", 3.9),
        ("=FLOOR(17, 5)", 15.0),
        ("=CEILING(17, 5)", 20.0),
        ("=GCD(48, 18)", 6.0),
        ("=LCM(12, 18)", 36.0),
        ("=FACT(5)", 120.0),
        ("=COMBIN(10, 3)", 120.0),
        ("=LOG10(1000)", 3.0),
        ("=LN(EXP(2))", 2.0),
        ("=SIN(PI()/2)", 1.0),
        ("=COS(0)", 1.0),
        ("=SIGN(-99)", -1.0),
    ];
    for (r, (f, _)) in formulas.iter().enumerate() {
        wb.set_formula(s, CellCoord::new(r as u32, 0), f).unwrap();
    }
    wb.recalc_all().unwrap();
    for (r, (f, expected)) in formulas.iter().enumerate() {
        match wb.get_value(s, CellCoord::new(r as u32, 0)) {
            CalcValue::Number(v) => {
                assert!(
                    (v - expected).abs() < 1e-6,
                    "formula={} got={} exp={}",
                    f,
                    v,
                    expected
                );
            }
            other => panic!("formula={} returned {:?}", f, other),
        }
    }
}

#[test]
fn workbook_statistical_aggregations_and_conditional_sums() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Stats", 20, 4).unwrap();
    let vals = [10.0, 20.0, 30.0, 40.0, 50.0];
    let cats = ["A", "B", "A", "B", "A"];
    for i in 0..5u32 {
        wb.set_value(
            s,
            CellCoord::new(i, 0),
            CalcValue::Text(cats[i as usize].to_string()),
        );
        wb.set_value(s, CellCoord::new(i, 1), CalcValue::Number(vals[i as usize]));
    }
    wb.set_formula(s, CellCoord::new(6, 0), "=SUM(B1:B5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(7, 0), "=AVERAGE(B1:B5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(8, 0), "=MEDIAN(B1:B5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(9, 0), "=MIN(B1:B5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(10, 0), "=MAX(B1:B5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(11, 0), "=COUNT(B1:B5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(12, 0), "=SUMIF(A1:A5, \"A\", B1:B5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(13, 0), "=COUNTIF(B1:B5, \">25\")")
        .unwrap();
    wb.set_formula(s, CellCoord::new(14, 0), "=LARGE(B1:B5, 2)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(15, 0), "=SMALL(B1:B5, 2)")
        .unwrap();
    wb.recalc_all().unwrap();

    assert_eq!(
        wb.get_value(s, CellCoord::new(6, 0)),
        CalcValue::Number(150.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 0)),
        CalcValue::Number(30.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(8, 0)),
        CalcValue::Number(30.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(9, 0)),
        CalcValue::Number(10.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(10, 0)),
        CalcValue::Number(50.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(11, 0)),
        CalcValue::Number(5.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(12, 0)),
        CalcValue::Number(90.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(13, 0)),
        CalcValue::Number(3.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(14, 0)),
        CalcValue::Number(40.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(15, 0)),
        CalcValue::Number(20.0)
    );
}

#[test]
fn workbook_text_and_date_functions_handle_unicode_and_calendar_math() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("TextDate", 20, 2).unwrap();
    wb.set_formula(s, CellCoord::new(0, 0), "=LEN(\"한글ABC\")")
        .unwrap();
    wb.set_formula(s, CellCoord::new(1, 0), "=LEFT(\"PureRustX\", 5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(2, 0), "=RIGHT(\"PureRustX\", 4)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(3, 0), "=MID(\"PureRustX\", 3, 3)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(4, 0), "=UPPER(\"pgx2\")")
        .unwrap();
    wb.set_formula(s, CellCoord::new(5, 0), "=LOWER(\"PGX2\")")
        .unwrap();
    wb.set_formula(s, CellCoord::new(6, 0), "=TRIM(\"  hello   world  \")")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(7, 0),
        "=SUBSTITUTE(\"a-b-c\", \"-\", \":\")",
    )
    .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(8, 0),
        "=TEXTJOIN(\", \", TRUE, \"A\", \"\", \"B\")",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(9, 0), "=YEAR(DATE(2026, 12, 25))")
        .unwrap();
    wb.set_formula(s, CellCoord::new(10, 0), "=MONTH(DATE(2026, 12, 25))")
        .unwrap();
    wb.set_formula(s, CellCoord::new(11, 0), "=DAY(DATE(2026, 12, 25))")
        .unwrap();
    wb.recalc_all().unwrap();

    assert_eq!(
        wb.get_value(s, CellCoord::new(0, 0)),
        CalcValue::Number(5.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(1, 0)),
        CalcValue::Text("PureR".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(2, 0)),
        CalcValue::Text("ustX".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(3, 0)),
        CalcValue::Text("reR".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(4, 0)),
        CalcValue::Text("PGX2".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 0)),
        CalcValue::Text("pgx2".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(6, 0)),
        CalcValue::Text("hello world".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 0)),
        CalcValue::Text("a:b:c".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(8, 0)),
        CalcValue::Text("A, B".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(9, 0)),
        CalcValue::Number(2026.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(10, 0)),
        CalcValue::Number(12.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(11, 0)),
        CalcValue::Number(25.0)
    );
}

#[test]
fn workbook_logic_lookup_and_financial_functions() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("LogicFin", 20, 4).unwrap();
    wb.set_value(s, CellCoord::new(0, 0), CalcValue::Text("KR".to_string()));
    wb.set_value(s, CellCoord::new(0, 1), CalcValue::Number(100.0));
    wb.set_value(s, CellCoord::new(1, 0), CalcValue::Text("US".to_string()));
    wb.set_value(s, CellCoord::new(1, 1), CalcValue::Number(200.0));
    wb.set_value(s, CellCoord::new(2, 0), CalcValue::Text("JP".to_string()));
    wb.set_value(s, CellCoord::new(2, 1), CalcValue::Number(300.0));

    wb.set_formula(s, CellCoord::new(4, 0), "=AND(TRUE, 1<2, 5=5)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(5, 0), "=OR(FALSE, 3>10, 2=2)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(6, 0), "=NOT(FALSE)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(7, 0), "=VLOOKUP(\"US\", A1:B3, 2, FALSE)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(8, 0), "=MATCH(\"JP\", A1:A3, 0)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(9, 0), "=INDEX(B1:B3, 3)")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(10, 0),
        "=CHOOSE(2, \"Red\", \"Green\", \"Blue\")",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(11, 0), "=FV(0.05, 10, 0, -1000)")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(12, 0),
        "=PV(0.05, 10, 0, -1628.894626777442)",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(13, 0), "=NPV(0.1, 110, 121)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(14, 0), "=DEC2HEX(255)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(15, 0), "=HEX2DEC(\"FF\")")
        .unwrap();
    wb.recalc_all().unwrap();

    assert_eq!(wb.get_value(s, CellCoord::new(4, 0)), CalcValue::Bool(true));
    assert_eq!(wb.get_value(s, CellCoord::new(5, 0)), CalcValue::Bool(true));
    assert_eq!(wb.get_value(s, CellCoord::new(6, 0)), CalcValue::Bool(true));
    assert_eq!(
        wb.get_value(s, CellCoord::new(7, 0)),
        CalcValue::Number(200.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(8, 0)),
        CalcValue::Number(3.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(9, 0)),
        CalcValue::Number(300.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(10, 0)),
        CalcValue::Text("Green".to_string())
    );
    if let CalcValue::Number(fv) = wb.get_value(s, CellCoord::new(11, 0)) {
        assert!((fv - 1628.8946).abs() < 0.01);
    } else {
        panic!("expected numeric FV");
    }
    if let CalcValue::Number(pv) = wb.get_value(s, CellCoord::new(12, 0)) {
        assert!((pv - 1000.0).abs() < 0.01);
    } else {
        panic!("expected numeric PV");
    }
    if let CalcValue::Number(npv) = wb.get_value(s, CellCoord::new(13, 0)) {
        assert!((npv - 200.0).abs() < 1e-4);
    } else {
        panic!("expected numeric NPV");
    }
    assert_eq!(
        wb.get_value(s, CellCoord::new(14, 0)),
        CalcValue::Text("FF".to_string())
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(15, 0)),
        CalcValue::Number(255.0)
    );
}

#[test]
fn workbook_incremental_dag_recalc_and_cycle_and_error_propagation() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Dag", 10, 4).unwrap();
    wb.set_value(s, CellCoord::new(0, 0), CalcValue::Number(5.0));
    wb.set_formula(s, CellCoord::new(0, 1), "=A1*2").unwrap();
    wb.set_formula(s, CellCoord::new(0, 2), "=B1+10").unwrap();
    wb.set_formula(s, CellCoord::new(1, 0), "=1/0").unwrap();
    wb.set_formula(s, CellCoord::new(1, 1), "=UNKNOWNFUNC(1)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(2, 0), "=B3+1").unwrap();
    wb.set_formula(s, CellCoord::new(2, 1), "=A3+1").unwrap();

    let stats1 = wb.recalc_all().unwrap();
    assert!(stats1.evaluated_cells >= 4);
    assert_eq!(
        wb.get_value(s, CellCoord::new(0, 2)),
        CalcValue::Number(20.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(1, 0)),
        CalcValue::Error(CalcError::DivZero)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(1, 1)),
        CalcValue::Error(CalcError::Name)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(2, 0)),
        CalcValue::Error(CalcError::Cycle)
    );

    wb.set_value(s, CellCoord::new(0, 0), CalcValue::Number(12.0));
    let stats2 = wb.recalc_dirty().unwrap();
    assert_eq!(
        wb.get_value(s, CellCoord::new(0, 2)),
        CalcValue::Number(34.0)
    );
    assert!(stats2.evaluated_cells <= 4);
}

#[test]
fn cross_sheet_references_evaluate_accurately() {
    let mut wb = CalcWorkbook::default();
    let s1 = wb.add_sheet("Inputs", 5, 5).unwrap();
    let s2 = wb.add_sheet("Summary", 5, 5).unwrap();
    wb.set_value(s1, CellCoord::new(0, 0), CalcValue::Number(150.0));
    wb.set_value(s1, CellCoord::new(1, 0), CalcValue::Number(250.0));
    wb.set_formula(s2, CellCoord::new(0, 0), "=SUM(Inputs::A1:A2)")
        .unwrap();
    wb.recalc_all().unwrap();
    assert_eq!(
        wb.get_value(s2, CellCoord::new(0, 0)),
        CalcValue::Number(400.0)
    );
}

#[test]
fn dirty_cell_bitset_tracks_mark_clear_and_iteration() {
    let mut bs = DirtyCellBitset::new(16, 8);
    assert!(bs.collect_dirty_linear_indices().is_empty());
    bs.mark_dirty(CellCoord::new(0, 5));
    bs.mark_dirty(CellCoord::new(8, 0));
    bs.mark_dirty(CellCoord::new(15, 7));
    assert!(bs.is_dirty(CellCoord::new(0, 5)));
    assert!(bs.is_dirty(CellCoord::new(8, 0)));
    assert!(bs.is_dirty(CellCoord::new(15, 7)));
    assert!(!bs.is_dirty(CellCoord::new(0, 6)));
    let collected = bs.collect_dirty_linear_indices();
    assert_eq!(collected, vec![5, 64, 127]);
    bs.clear_all();
    assert!(bs.collect_dirty_linear_indices().is_empty());
}
