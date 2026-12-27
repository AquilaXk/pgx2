#![forbid(unsafe_code)]

//! Wave 2 parity tests for `pgx2-calc`: full standard spreadsheet function pack, cross-table
//! reference resolution (`Table 2::A1`, `TableName::A1:B5`, repeated qualifiers, external hook),
//! strict error propagation, short-circuit `IF`/`IFS`, and fail-closed `SecurityBudget` bounds.

use pgx2_calc::{
    CalcError, CalcValue, CalcWorkbook, CellCoord, CellResolver, FormulaEvalContext,
    FormulaParseError,
};
use pgx2_contracts::SecurityBudget;

fn eval_one(formula: &str) -> CalcValue {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Table 1", 12, 8).unwrap();
    wb.set_formula(s, CellCoord::new(0, 0), formula).unwrap();
    wb.recalc_all().unwrap();
    wb.get_value(s, CellCoord::new(0, 0))
}

fn assert_approx(formula: &str, expected: f64, tol: f64) {
    match eval_one(formula) {
        CalcValue::Number(v) => assert!(
            (v - expected).abs() <= tol,
            "formula={formula}: got {v}, expected {expected} (tol {tol})"
        ),
        other => panic!("formula={formula}: got {other:?}, expected {expected}"),
    }
}

#[test]
fn conditional_aggregates_and_error_propagation() {
    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Sales", 10, 6).unwrap();
    let rows = [
        ("East", "Q1", 100.0),
        ("East", "Q2", 200.0),
        ("West", "Q1", 300.0),
        ("East", "Q1", 400.0),
    ];
    for (i, (region, q, val)) in rows.iter().enumerate() {
        let r = i as u32;
        wb.set_value(s, CellCoord::new(r, 0), CalcValue::Text((*region).into()));
        wb.set_value(s, CellCoord::new(r, 1), CalcValue::Text((*q).into()));
        wb.set_value(s, CellCoord::new(r, 2), CalcValue::Number(*val));
    }

    wb.set_formula(
        s,
        CellCoord::new(5, 0),
        "=SUMIFS(C1:C4, A1:A4, \"East\", B1:B4, \"Q1\")",
    )
    .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(5, 1),
        "=COUNTIFS(A1:A4, \"East\", B1:B4, \"Q1\")",
    )
    .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(5, 2),
        "=AVERAGEIFS(C1:C4, A1:A4, \"East\", B1:B4, \"Q1\")",
    )
    .unwrap();
    wb.set_formula(s, CellCoord::new(5, 3), "=SUMIFS(C1:C3, A1:A4, \"East\")")
        .unwrap();
    wb.set_formula(
        s,
        CellCoord::new(5, 4),
        "=AVERAGEIFS(C1:C4, A1:A4, \"North\")",
    )
    .unwrap();
    wb.recalc_all().unwrap();

    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 0)),
        CalcValue::Number(500.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 1)),
        CalcValue::Number(2.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 2)),
        CalcValue::Number(250.0)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 3)),
        CalcValue::Error(CalcError::Value)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 4)),
        CalcValue::Error(CalcError::DivZero)
    );

    wb.set_formula(s, CellCoord::new(3, 2), "=1/0").unwrap();
    wb.recalc_dirty().unwrap();
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 0)),
        CalcValue::Error(CalcError::DivZero)
    );
    assert_eq!(
        wb.get_value(s, CellCoord::new(5, 2)),
        CalcValue::Error(CalcError::DivZero)
    );
}

#[test]
fn logical_and_error_functions_short_circuit_and_propagate() {
    assert_eq!(eval_one("=IFERROR(1/0, 42)"), CalcValue::Number(42.0));
    assert_eq!(
        eval_one("=IFERROR(IF(1/0 > 0, 1, 2), 99)"),
        CalcValue::Number(99.0)
    );
    assert_eq!(
        eval_one("=IFERROR(IFS(1/0 > 0, 1, TRUE, 2), 77)"),
        CalcValue::Number(77.0)
    );
    assert_eq!(
        eval_one("=IFS(TRUE, 10, 1/0 = 1, 20)"),
        CalcValue::Number(10.0)
    );
    assert_eq!(
        eval_one("=IFS(FALSE, 1, FALSE, 2)"),
        CalcValue::Error(CalcError::Na)
    );
    assert_eq!(
        eval_one("=IFNA(NA(), \"missing\")"),
        CalcValue::Text("missing".to_string())
    );
    assert_eq!(
        eval_one("=IFNA(1/0, \"missing\")"),
        CalcValue::Error(CalcError::DivZero)
    );
    assert_eq!(
        eval_one("=SWITCH(2, 1, \"one\", 2, \"two\", \"other\")"),
        CalcValue::Text("two".to_string())
    );
    assert_eq!(eval_one("=AND(TRUE, 1, 2>1)"), CalcValue::Bool(true));
    assert_eq!(eval_one("=AND(TRUE, FALSE)"), CalcValue::Bool(false));
    assert_eq!(eval_one("=OR(FALSE, 0, TRUE)"), CalcValue::Bool(true));
    assert_eq!(eval_one("=NOT(FALSE)"), CalcValue::Bool(true));
    assert_eq!(eval_one("=ISNUMBER(42.5)"), CalcValue::Bool(true));
    assert_eq!(eval_one("=ISTEXT(\"abc\")"), CalcValue::Bool(true));
    assert_eq!(eval_one("=ISERROR(#REF!)"), CalcValue::Bool(true));
    assert_eq!(eval_one("=ISNA(#N/A)"), CalcValue::Bool(true));
    assert_eq!(eval_one("=ISNA(#VALUE!)"), CalcValue::Bool(false));

    let mut wb = CalcWorkbook::default();
    let s = wb.add_sheet("Flags", 4, 4).unwrap();
    wb.set_formula(s, CellCoord::new(0, 1), "=ISBLANK(A1)")
        .unwrap();
    wb.set_formula(s, CellCoord::new(0, 2), "=NO_SUCH_FN(1)")
        .unwrap();
    wb.recalc_all().unwrap();
    assert_eq!(wb.get_value(s, CellCoord::new(0, 1)), CalcValue::Bool(true));
    assert_eq!(
        wb.get_value(s, CellCoord::new(0, 2)),
        CalcValue::Error(CalcError::Name)
    );
}

#[test]
fn text_math_stats_date_and_financial_standard_pack() {
    assert_eq!(
        eval_one("=TEXT(1234.5, \"#,##0.00\")"),
        CalcValue::Text("1,234.50".to_string())
    );
    assert_eq!(eval_one("=VALUE(\"42.5\")"), CalcValue::Number(42.5));
    assert_eq!(
        eval_one("=SUBSTITUTE(\"a-b-c\", \"-\", \"_\")"),
        CalcValue::Text("a_b_c".to_string())
    );
    assert_eq!(
        eval_one("=REPLACE(\"hello\", 2, 3, \"a\")"),
        CalcValue::Text("hao".to_string())
    );
    assert_eq!(eval_one("=FIND(\"X\", \"abXcd\")"), CalcValue::Number(3.0));
    assert_eq!(
        eval_one("=SEARCH(\"x\", \"abXcd\")"),
        CalcValue::Number(3.0)
    );
    assert_eq!(
        eval_one("=TRIM(\"  hello   world  \")"),
        CalcValue::Text("hello world".to_string())
    );
    assert_eq!(
        eval_one("=UPPER(\"pgx2\")"),
        CalcValue::Text("PGX2".to_string())
    );
    assert_eq!(
        eval_one("=LOWER(\"PGX2\")"),
        CalcValue::Text("pgx2".to_string())
    );
    assert_eq!(
        eval_one("=PROPER(\"hello world\")"),
        CalcValue::Text("Hello World".to_string())
    );
    assert_eq!(
        eval_one("=REPT(\"hi\", 3)"),
        CalcValue::Text("hihihi".to_string())
    );
    assert_eq!(
        eval_one("=REPT(\"A\", 1000000)"),
        CalcValue::Error(CalcError::Value)
    );

    assert_approx("=ROUNDUP(4.56789, 2)", 4.57, 1e-9);
    assert_approx("=ROUNDDOWN(4.56789, 2)", 4.56, 1e-9);
    assert_approx("=MOD(17, 5)", 2.0, 1e-9);
    assert_approx("=POWER(2, 10)", 1024.0, 1e-9);
    assert_approx("=SQRT(81)", 9.0, 1e-9);
    assert_approx("=INT(-3.2)", -4.0, 1e-9);
    assert_approx("=SIGN(-42)", -1.0, 1e-9);
    assert_approx("=LOG(8, 2)", 3.0, 1e-9);
    assert_approx("=LOG10(1000)", 3.0, 1e-9);
    assert_approx("=LN(EXP(2.5))", 2.5, 1e-9);
    assert_approx("=LARGE({10,40,20,30}, 2)", 30.0, 1e-9);
    assert_approx("=SMALL({10,40,20,30}, 2)", 20.0, 1e-9);
    assert_approx("=RANK(30, {10,40,20,30})", 2.0, 1e-9);
    assert_approx("=MEDIAN({10,40,20,30})", 25.0, 1e-9);
    assert_approx("=STDEV({2,4,4,4,5,5,7,9})", 2.138089935, 1e-6);
    assert_approx("=STDEVP({2,4,4,4,5,5,7,9})", 2.0, 1e-9);
    assert_approx("=VAR({2,4,4,4,5,5,7,9})", 4.571428571, 1e-6);
    assert_approx("=PERCENTILE({10,20,30,40}, 0.75)", 32.5, 1e-9);

    assert_eq!(
        eval_one("=DAY(EOMONTH(DATE(2025, 2, 10), 0))"),
        CalcValue::Number(28.0)
    );
    assert_eq!(
        eval_one("=MONTH(EDATE(DATE(2025, 11, 15), 2))"),
        CalcValue::Number(1.0)
    );
    assert_eq!(
        eval_one("=DATEDIF(DATE(2024, 1, 1), DATE(2026, 1, 1), \"Y\")"),
        CalcValue::Number(2.0)
    );
    assert_eq!(
        eval_one("=WEEKDAY(DATE(2026, 1, 5), 2)"),
        CalcValue::Number(1.0)
    );
    assert_eq!(
        eval_one("=NETWORKDAYS(DATE(2026, 1, 5), DATE(2026, 1, 9))"),
        CalcValue::Number(5.0)
    );

    assert_approx("=PMT(0.06/12, 360, 300000)", -1798.651575, 1e-4);
    assert_approx("=FV(0.05, 10, 0, -1000)", 1628.894626, 1e-4);
    assert_approx("=PV(0.05, 10, 0, 1628.894626777442)", -1000.0, 1e-4);
    assert_approx("=NPV(0.1, 100, 100, 100)", 248.685199, 1e-4);
    assert_approx("=IRR({-1000, 300, 420, 680})", 0.1634056, 1e-5);
    assert_eq!(
        eval_one("=IRR({100, 200, 300})"),
        CalcValue::Error(CalcError::Num)
    );
}

struct ExternalMockTable;

impl CellResolver for ExternalMockTable {
    fn current_table_name(&self) -> &str {
        "External"
    }

    fn table_dimensions(&self, table_name: Option<&str>) -> Option<(u32, u32)> {
        if table_name.is_some_and(|n| n.eq_ignore_ascii_case("Remote Data")) {
            Some((4, 4))
        } else {
            None
        }
    }

    fn resolve_cell(&self, table_name: Option<&str>, coord: CellCoord) -> CalcValue {
        if table_name.is_some_and(|n| n.eq_ignore_ascii_case("Remote Data")) {
            CalcValue::Number(((coord.row + 1) * 10 + (coord.col + 1)) as f64)
        } else {
            CalcValue::Error(CalcError::Ref)
        }
    }
}

#[test]
fn cross_table_syntax_repeated_qualifiers_and_external_resolver_hook() {
    let mut wb = CalcWorkbook::default();
    let t1 = wb.add_sheet("Table 1", 6, 4).unwrap();
    let t2 = wb.add_sheet("Table 2", 6, 4).unwrap();

    wb.set_value(t2, CellCoord::new(0, 0), CalcValue::Number(10.0));
    wb.set_value(t2, CellCoord::new(1, 0), CalcValue::Number(20.0));
    wb.set_value(t2, CellCoord::new(0, 1), CalcValue::Number(30.0));
    wb.set_value(t2, CellCoord::new(1, 1), CalcValue::Number(40.0));

    wb.set_formula(t1, CellCoord::new(0, 0), "=Table 2::A1 + Table 2::B2")
        .unwrap();
    wb.set_formula(t1, CellCoord::new(0, 1), "=SUM(Table 2::A1:B2)")
        .unwrap();
    wb.set_formula(t1, CellCoord::new(0, 2), "=SUM(Table 2::A1:Table 2::B2)")
        .unwrap();
    wb.set_formula(t1, CellCoord::new(1, 0), "=MissingTable::A1")
        .unwrap();
    wb.recalc_all().unwrap();

    assert_eq!(
        wb.get_value(t1, CellCoord::new(0, 0)),
        CalcValue::Number(50.0)
    );
    assert_eq!(
        wb.get_value(t1, CellCoord::new(0, 1)),
        CalcValue::Number(100.0)
    );
    assert_eq!(
        wb.get_value(t1, CellCoord::new(0, 2)),
        CalcValue::Number(100.0)
    );
    assert_eq!(
        wb.get_value(t1, CellCoord::new(1, 0)),
        CalcValue::Error(CalcError::Ref)
    );

    let mismatch = wb.set_formula(t1, CellCoord::new(2, 0), "=SUM(Table 1::A1:Table 2::B2)");
    assert!(matches!(
        mismatch,
        Err(FormulaParseError::InvalidRangeEndpoint { .. })
    ));

    let ext = ExternalMockTable;
    let ctx = FormulaEvalContext::new(&wb, t1).with_external_resolver(&ext);
    let ext_sum = ctx
        .eval_formula("=SUM('Remote Data'::A1:B2)", CellCoord::new(0, 0))
        .unwrap();
    assert_eq!(ext_sum, CalcValue::Number(66.0));
    let missing_ref = ctx
        .eval_formula("=UnknownTable::A1", CellCoord::new(0, 0))
        .unwrap();
    assert_eq!(missing_ref, CalcValue::Error(CalcError::Ref));

    let tight = SecurityBudget::strict_default().with_max_formula_eval_steps(2);
    let wb_tight = CalcWorkbook::new(tight);
    let mut wb_t = wb_tight;
    let st = wb_t.add_sheet("T", 2, 2).unwrap();
    wb_t.set_formula(st, CellCoord::new(0, 0), "=1+2+3+4+5+6")
        .unwrap();
    assert!(wb_t.recalc_all().is_err());
}
