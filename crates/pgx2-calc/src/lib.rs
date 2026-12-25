#![forbid(unsafe_code)]

//! Spreadsheet formula parser, AST evaluator, dependency DAG, and 250+ built-in functions.

/// Submodule `address`.
pub mod address;
/// Submodule `bytecode`.
pub mod bytecode;
/// Submodule `dag_engine`.
pub mod dag_engine;
/// Submodule `fn_finance_eng`.
pub mod fn_finance_eng;
/// Submodule `fn_logic_lookup`.
pub mod fn_logic_lookup;
/// Submodule `fn_math`.
pub mod fn_math;
/// Submodule `fn_stats`.
pub mod fn_stats;
/// Submodule `fn_text_date`.
pub mod fn_text_date;
/// Submodule `lexer_parser`.
pub mod lexer_parser;
/// Submodule `value`.
pub mod value;

pub use address::{
    col_index_to_letters, col_letters_to_index, CellCoord, CellRef, FullAxisRef, RangeRef,
    MAX_CALC_COLS, MAX_CALC_ROWS,
};
pub use bytecode::{
    dispatch_builtin_function, BytecodeOp, CellResolver, CompiledFormula, DependencyFootprint,
};
pub use dag_engine::{
    CalcCellSlot, CalcTableSheet, CalcWorkbook, DirtyCellBitset, RecalcStats, WorkbookNodeId,
};
pub use fn_finance_eng::{eval_finance_eng_function, FINANCE_ENG_FUNCTION_NAMES};
pub use fn_logic_lookup::{eval_logic_lookup_function, LOGIC_LOOKUP_FUNCTION_NAMES};
pub use fn_math::{eval_math_function, MATH_FUNCTION_NAMES};
pub use fn_stats::{eval_stats_function, STATS_FUNCTION_NAMES};
pub use fn_text_date::{eval_text_date_function, TEXT_DATE_FUNCTION_NAMES};
pub use lexer_parser::{
    parse_formula_ast, tokenize_formula, BinaryOp, FormulaExpr, FormulaParseError, FormulaToken,
    UnaryOp,
};
pub use value::{
    apple_2001_seconds_to_serial_days, format_clean_f64, format_duration_human,
    parse_numeric_string, serial_days_to_apple_2001_seconds, serial_days_to_ymdhms,
    ymd_to_serial_days, ymdhms_to_serial_days, CalcError, CalcMatrix, CalcValue, CmpOp,
    CriteriaPredicate, APPLE_2001_TO_EXCEL_1900_DAYS, SECONDS_PER_DAY,
};

/// Computes or performs `all_builtin_function_names` in `pgx2-calc`.
pub fn all_builtin_function_names() -> Vec<&'static str> {
    let total = MATH_FUNCTION_NAMES.len()
        + STATS_FUNCTION_NAMES.len()
        + LOGIC_LOOKUP_FUNCTION_NAMES.len()
        + TEXT_DATE_FUNCTION_NAMES.len()
        + FINANCE_ENG_FUNCTION_NAMES.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(MATH_FUNCTION_NAMES);
    out.extend_from_slice(STATS_FUNCTION_NAMES);
    out.extend_from_slice(LOGIC_LOOKUP_FUNCTION_NAMES);
    out.extend_from_slice(TEXT_DATE_FUNCTION_NAMES);
    out.extend_from_slice(FINANCE_ENG_FUNCTION_NAMES);
    out
}

/// Computes or performs `builtin_function_count` in `pgx2-calc`.
pub fn builtin_function_count() -> usize {
    all_builtin_function_names().len()
}

/// Computes or performs `is_supported_builtin_function` in `pgx2-calc`.
pub fn is_supported_builtin_function(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    MATH_FUNCTION_NAMES.contains(&upper.as_str())
        || STATS_FUNCTION_NAMES.contains(&upper.as_str())
        || LOGIC_LOOKUP_FUNCTION_NAMES.contains(&upper.as_str())
        || TEXT_DATE_FUNCTION_NAMES.contains(&upper.as_str())
        || FINANCE_ENG_FUNCTION_NAMES.contains(&upper.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;
    use std::collections::BTreeSet;

    #[test]
    fn test_builtin_registry_exceeds_250_unique_functions() {
        let names = all_builtin_function_names();
        assert!(
            names.len() >= 340,
            "expected >= 340 functions, got {}",
            names.len()
        );
        let mut unique = BTreeSet::new();
        for &n in &names {
            assert!(unique.insert(n), "duplicate function registered: {}", n);
            assert!(is_supported_builtin_function(n));
        }
    }

    #[test]
    fn test_short_circuit_lookup_and_matrix_algebra() {
        let mut wb = CalcWorkbook::default();
        let s0 = wb.add_sheet("Table 1", 12, 8).unwrap();
        wb.set_value(s0, CellCoord::new(0, 0), CalcValue::Number(0.0));
        wb.set_formula(s0, CellCoord::new(0, 1), "=IF(A1<>0, 100/A1, 42)")
            .unwrap();
        wb.set_formula(s0, CellCoord::new(0, 2), "=IFERROR(1/A1, 99)")
            .unwrap();
        wb.set_formula(s0, CellCoord::new(1, 0), "=MDETERM({2,1;5,3})")
            .unwrap();
        wb.set_formula(
            s0,
            CellCoord::new(1, 1),
            "=INDEX(MMULT({2,1;5,3}, MINVERSE({2,1;5,3})), 1, 1)",
        )
        .unwrap();
        wb.set_formula(
            s0,
            CellCoord::new(2, 0),
            "=XLOOKUP(\"KR\", {\"US\",\"KR\",\"JP\"}, {10,20,30})",
        )
        .unwrap();

        wb.recalc_all().unwrap();
        assert_eq!(
            wb.get_value(s0, CellCoord::new(0, 1)),
            CalcValue::Number(42.0)
        );
        assert_eq!(
            wb.get_value(s0, CellCoord::new(0, 2)),
            CalcValue::Number(99.0)
        );
        let det = wb.get_value(s0, CellCoord::new(1, 0)).coerce_f64().unwrap();
        assert!((det - 1.0).abs() < 1e-9);
        let id11 = wb.get_value(s0, CellCoord::new(1, 1)).coerce_f64().unwrap();
        assert!((id11 - 1.0).abs() < 1e-9);
        assert_eq!(
            wb.get_value(s0, CellCoord::new(2, 0)),
            CalcValue::Number(20.0)
        );
    }

    #[test]
    fn test_cjk_text_dates_durations_and_financial_newton() {
        let mut wb = CalcWorkbook::default();
        let s0 = wb.add_sheet("재무표", 10, 6).unwrap();
        wb.set_formula(s0, CellCoord::new(0, 0), "=LEN(\"한글AB\")")
            .unwrap();
        wb.set_formula(s0, CellCoord::new(0, 1), "=LENB(\"한글AB\")")
            .unwrap();
        wb.set_formula(
            s0,
            CellCoord::new(1, 0),
            "=DUR2HOURS(DURATION(0, 1, 6, 30, 0))",
        )
        .unwrap();
        wb.set_formula(
            s0,
            CellCoord::new(2, 0),
            "=ROUND(PMT(0.06/12, 360, 300000), 2)",
        )
        .unwrap();
        wb.set_formula(
            s0,
            CellCoord::new(2, 1),
            "=ROUND(IRR({-1000, 300, 420, 680}), 6)",
        )
        .unwrap();
        wb.set_formula(s0, CellCoord::new(3, 0), "=IMPRODUCT(\"3+4i\", \"3-4i\")")
            .unwrap();
        wb.set_formula(s0, CellCoord::new(3, 1), "=CONVERT(100, \"C\", \"F\")")
            .unwrap();

        wb.recalc_all().unwrap();
        assert_eq!(
            wb.get_value(s0, CellCoord::new(0, 0)),
            CalcValue::Number(4.0)
        );
        assert_eq!(
            wb.get_value(s0, CellCoord::new(0, 1)),
            CalcValue::Number(6.0)
        );
        assert_eq!(
            wb.get_value(s0, CellCoord::new(1, 0)),
            CalcValue::Number(30.5)
        );
        assert_eq!(
            wb.get_value(s0, CellCoord::new(2, 0)),
            CalcValue::Number(-1798.65)
        );
        let irr = wb.get_value(s0, CellCoord::new(2, 1)).coerce_f64().unwrap();
        assert!((irr - 0.163406).abs() < 1e-5);
        assert_eq!(
            wb.get_value(s0, CellCoord::new(3, 0)),
            CalcValue::Text("25".to_string())
        );
        assert_eq!(
            wb.get_value(s0, CellCoord::new(3, 1)),
            CalcValue::Number(212.0)
        );
    }

    #[test]
    fn test_cross_table_incremental_dirty_dag_and_cycle_guard() {
        let mut wb = CalcWorkbook::default();
        let t0 = wb.add_sheet("원장 1", 8, 4).unwrap();
        let t1 = wb.add_sheet("요약 2", 8, 4).unwrap();

        wb.set_value(t0, CellCoord::new(0, 0), CalcValue::Number(10.0));
        wb.set_value(t0, CellCoord::new(1, 0), CalcValue::Number(25.0));
        wb.set_value(t0, CellCoord::new(2, 0), CalcValue::Number(100.0));

        wb.set_formula(t1, CellCoord::new(0, 0), "='원장 1'::A1 + '원장 1'::A2")
            .unwrap();
        wb.set_formula(t1, CellCoord::new(1, 0), "='원장 1'::A3 * 2")
            .unwrap();
        wb.set_formula(t1, CellCoord::new(2, 0), "=A1 * 10")
            .unwrap();

        let st_init = wb.recalc_all().unwrap();
        assert_eq!(st_init.evaluated_cells, 3);
        assert_eq!(
            wb.get_value(t1, CellCoord::new(0, 0)),
            CalcValue::Number(35.0)
        );
        assert_eq!(
            wb.get_value(t1, CellCoord::new(1, 0)),
            CalcValue::Number(200.0)
        );
        assert_eq!(
            wb.get_value(t1, CellCoord::new(2, 0)),
            CalcValue::Number(350.0)
        );

        wb.set_value(t0, CellCoord::new(0, 0), CalcValue::Number(15.0));
        let st_inc = wb.recalc_dirty().unwrap();
        assert_eq!(st_inc.evaluated_cells, 2);
        assert_eq!(st_inc.skipped_clean_formula_cells, 1);
        assert_eq!(
            wb.get_value(t1, CellCoord::new(2, 0)),
            CalcValue::Number(400.0)
        );

        wb.set_formula(t1, CellCoord::new(4, 0), "=B5 + 1").unwrap();
        wb.set_formula(t1, CellCoord::new(4, 1), "=A5 + 1").unwrap();
        let st_cyc = wb.recalc_dirty().unwrap();
        assert_eq!(st_cyc.cycle_cells_detected, 2);
        assert_eq!(
            wb.get_value(t1, CellCoord::new(4, 0)),
            CalcValue::Error(CalcError::Cycle)
        );
        assert_eq!(
            wb.get_value(t1, CellCoord::new(4, 1)),
            CalcValue::Error(CalcError::Cycle)
        );
    }

    #[test]
    fn test_dynamic_array_spill_and_security_budgets() {
        let mut wb = CalcWorkbook::default();
        let s0 = wb.add_sheet("Spill", 6, 6).unwrap();
        wb.set_formula(s0, CellCoord::new(0, 0), "=SEQUENCE(3, 2, 10, 5)")
            .unwrap();
        wb.recalc_all().unwrap();
        assert_eq!(
            wb.get_value(s0, CellCoord::new(0, 0)),
            CalcValue::Number(10.0)
        );
        assert_eq!(
            wb.get_value(s0, CellCoord::new(0, 1)),
            CalcValue::Number(15.0)
        );
        assert_eq!(
            wb.get_value(s0, CellCoord::new(2, 1)),
            CalcValue::Number(35.0)
        );

        let mut tiny_budget = SecurityBudget::strict_default();
        tiny_budget.max_formula_ast_depth = 3;
        let deep_err = parse_formula_ast("=((((1+2)+3)+4)+5)", &tiny_budget);
        assert!(matches!(deep_err, Err(FormulaParseError::Budget(_))));
    }
}
