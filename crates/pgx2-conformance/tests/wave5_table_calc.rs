#![forbid(unsafe_code)]

use pgx2::pgx2_calc::{
    all_builtin_function_names, builtin_function_count, is_supported_builtin_function,
    parse_formula_ast, ymd_to_serial_days, CalcWorkbook, FormulaParseError,
};
use pgx2::pgx2_table::{
    build_category_subtotals, collapse_priority_winner, resolve_grid_border_segments, BorderStroke,
    CategorySummaryOp, ColumnNumericSummary, ConditionalFormatRule, ConditionalRulePredicate,
    ConditionalStylePatch, DateDisplayPattern, Decimal128Payload, DurationDisplayUnit,
    FilterCombineMode, MergeCellRole, MergeConflictError, MergeOccupancyMap, NegativeNumberStyle,
    SortColumnKey, TableFilterClause, TableFilterSpec, COLOR_NEGATIVE_RED_RGBA,
};
use pgx2::prelude::*;
use pgx2::{
    export_iwa_to_pages09, migrate_pages09_to_iwa, write_pages09_xml, LogicalPlan,
    PhysicalScanStrategy, WaveStatus,
};
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use std::collections::BTreeSet;
use std::fs;

#[test]
fn suite_85_all_six_real_samples_wave5_table_inspection_and_bnc_roundtrip() {
    let mut total_real_tables = 0usize;
    for &(name, expected_bytes) in REAL_SAMPLE_CORPUS {
        let path = sample_pages_path(name);
        let bytes = fs::read(&path).expect("read real sample");
        assert_eq!(bytes.len(), expected_bytes);

        let mut ed = Editor::open_bytes(&bytes).expect("open real sample");
        let report = ed.inspect_tables(true).expect("inspect tables");
        assert!(report.builtin_function_count >= 340);
        total_real_tables += report.table_count;

        for item in &report.tables {
            assert!(item.rows >= 1 && item.cols >= 1);
            assert!(item.bnc_tile_count >= 1);
            assert!(item.page_slice_count >= 1);
        }

        if report.table_count > 0 {
            for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144] {
                let svgs = ed
                    .render_rich_table_pages_svg(dpi, true)
                    .expect("render rich table svg");
                assert_eq!(svgs.len(), report.table_count);
                for (_, pages) in &svgs {
                    assert!(!pages.is_empty());
                    assert!(pages[0].contains("class=\"pgx2-table-slice\""));
                }
            }

            let saved = ed.flush_and_save_pages_bytes().expect("save sample bytes");
            let mut reopened = Editor::open_bytes(&saved).expect("reopen saved sample");
            let report2 = reopened.inspect_tables(true).expect("re-inspect tables");
            assert_eq!(report2.table_count, report.table_count);
            for (a, b) in report.tables.iter().zip(report2.tables.iter()) {
                assert_eq!(a.rows, b.rows);
                assert_eq!(a.cols, b.cols);
                assert_eq!(a.populated_cells, b.populated_cells);
            }
        }
    }
    assert!(total_real_tables >= 1);
}

#[test]
fn suite_86_builtin_function_registry_341_unique_across_five_domains() {
    let count = builtin_function_count();
    assert!(
        count >= 340,
        "expected >= 340 built-in functions, got {}",
        count
    );
    let names = all_builtin_function_names();
    assert_eq!(names.len(), count);
    let mut seen = BTreeSet::new();
    for &fn_name in &names {
        assert!(seen.insert(fn_name), "duplicate function name: {}", fn_name);
        assert!(is_supported_builtin_function(fn_name));
    }
    for must_have in [
        "SUM",
        "SUMIFS",
        "XLOOKUP",
        "VLOOKUP",
        "INDEX",
        "MATCH",
        "MMULT",
        "MINVERSE",
        "MDETERM",
        "STDEV.S",
        "CORREL",
        "SLOPE",
        "PERCENTILE.INC",
        "NORM.S.DIST",
        "PMT",
        "IRR",
        "NPV",
        "MIRR",
        "XNPV",
        "XIRR",
        "DURATION",
        "DUR2HOURS",
        "NETWORKDAYS",
        "LENB",
        "TEXTJOIN",
        "IMPRODUCT",
        "CONVERT",
        "DEC2HEX",
        "IMDIV",
        "SEQUENCE",
        "UNIQUE",
        "SORT",
        "FILTER",
    ] {
        assert!(
            is_supported_builtin_function(must_have),
            "missing required function {}",
            must_have
        );
    }
}

#[test]
fn suite_87_math_trig_and_matrix_linear_algebra_precision() {
    let mut wb = CalcWorkbook::default();
    let s0 = wb.add_sheet("MathMatrix", 12, 8).unwrap();
    wb.set_formula(s0, CellCoord::new(0, 0), "=SUMSQ(3, 4, 12)")
        .unwrap();
    wb.set_formula(s0, CellCoord::new(0, 1), "=GCD(84, 126, 210)")
        .unwrap();
    wb.set_formula(s0, CellCoord::new(0, 2), "=LCM(12, 15, 20)")
        .unwrap();
    wb.set_formula(s0, CellCoord::new(1, 0), "=COMBIN(10, 3)")
        .unwrap();
    wb.set_formula(s0, CellCoord::new(1, 1), "=MDETERM({4,7;2,6})")
        .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(1, 2),
        "=ROUND(INDEX(MMULT({4,7;2,6}, MINVERSE({4,7;2,6})), 2, 2), 8)",
    )
    .unwrap();
    wb.set_formula(s0, CellCoord::new(2, 0), "=SUMPRODUCT({2,3,4}, {10,20,30})")
        .unwrap();

    wb.recalc_all().unwrap();
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 0)),
        CalcValue::Number(169.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 1)),
        CalcValue::Number(42.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 2)),
        CalcValue::Number(60.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(1, 0)),
        CalcValue::Number(120.0)
    );
    let det = wb.get_value(s0, CellCoord::new(1, 1)).coerce_f64().unwrap();
    assert!((det - 10.0).abs() < 1e-9);
    assert_eq!(
        wb.get_value(s0, CellCoord::new(1, 2)),
        CalcValue::Number(1.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(2, 0)),
        CalcValue::Number(200.0)
    );
}

#[test]
fn suite_88_statistical_regression_distributions_and_multi_criteria_ifs() {
    let mut wb = CalcWorkbook::default();
    let s0 = wb.add_sheet("Stats", 12, 6).unwrap();
    let regions = ["KR", "KR", "US", "KR", "JP"];
    let tiers = ["Enterprise", "Pro", "Enterprise", "Enterprise", "Pro"];
    let amounts = [120.0, 80.0, 200.0, 180.0, 90.0];
    for i in 0..5usize {
        let r = i as u32;
        wb.set_value(
            s0,
            CellCoord::new(r, 0),
            CalcValue::Text(regions[i].to_string()),
        );
        wb.set_value(
            s0,
            CellCoord::new(r, 1),
            CalcValue::Text(tiers[i].to_string()),
        );
        wb.set_value(s0, CellCoord::new(r, 2), CalcValue::Number(amounts[i]));
    }
    wb.set_formula(
        s0,
        CellCoord::new(6, 0),
        "=SUMIFS(C1:C5, A1:A5, \"KR\", B1:B5, \"Enterprise\")",
    )
    .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(6, 1),
        "=COUNTIFS(A1:A5, \"KR\", C1:C5, \">=100\")",
    )
    .unwrap();
    wb.set_formula(s0, CellCoord::new(7, 0), "=MEDIAN(C1:C5)")
        .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(7, 1),
        "=ROUND(CORREL({1,2,3,4}, {2,4,6,8}), 6)",
    )
    .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(7, 2),
        "=ROUND(SLOPE({3,5,7,9}, {1,2,3,4}), 6)",
    )
    .unwrap();

    wb.recalc_all().unwrap();
    assert_eq!(
        wb.get_value(s0, CellCoord::new(6, 0)),
        CalcValue::Number(300.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(6, 1)),
        CalcValue::Number(2.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(7, 0)),
        CalcValue::Number(120.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(7, 1)),
        CalcValue::Number(1.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(7, 2)),
        CalcValue::Number(2.0)
    );
}

#[test]
fn suite_89_short_circuit_logic_xlookup_and_dynamic_array_spill() {
    let mut wb = CalcWorkbook::default();
    let s0 = wb.add_sheet("LookupSpill", 10, 8).unwrap();
    wb.set_value(s0, CellCoord::new(0, 0), CalcValue::Number(0.0));
    wb.set_formula(s0, CellCoord::new(0, 1), "=IF(A1=0, 777, 1/A1)")
        .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(0, 2),
        "=IFNA(XMATCH(\"ZZ\", {\"AA\",\"BB\"}), -1)",
    )
    .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(1, 0),
        "=XLOOKUP(\"PGX2\", {\"DOCX\",\"PGX2\",\"PDF\"}, {100,250,300})",
    )
    .unwrap();
    wb.set_formula(s0, CellCoord::new(3, 0), "=SEQUENCE(2, 3, 5, 10)")
        .unwrap();

    wb.recalc_all().unwrap();
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 1)),
        CalcValue::Number(777.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 2)),
        CalcValue::Number(-1.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(1, 0)),
        CalcValue::Number(250.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(3, 0)),
        CalcValue::Number(5.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(3, 2)),
        CalcValue::Number(25.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(4, 2)),
        CalcValue::Number(55.0)
    );
}

#[test]
fn suite_90_korean_dbcs_text_dates_durations_financial_and_engineering() {
    let mut wb = CalcWorkbook::default();
    let s0 = wb.add_sheet("TextFinEng", 10, 6).unwrap();
    wb.set_formula(s0, CellCoord::new(0, 0), "=LEN(\"서울Pages\")")
        .unwrap();
    wb.set_formula(s0, CellCoord::new(0, 1), "=LENB(\"서울Pages\")")
        .unwrap();
    wb.set_formula(s0, CellCoord::new(0, 2), "=LEFTB(\"대한민국\", 4)")
        .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(1, 0),
        "=NETWORKDAYS(DATE(2026, 12, 21), DATE(2026, 12, 25))",
    )
    .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(1, 1),
        "=DUR2MINUTES(DURATION(0, 0, 2, 15, 0))",
    )
    .unwrap();
    wb.set_formula(
        s0,
        CellCoord::new(2, 0),
        "=ROUND(FV(0.05, 10, -1000, 0), 2)",
    )
    .unwrap();
    wb.set_formula(s0, CellCoord::new(2, 1), "=DEC2HEX(255, 4)")
        .unwrap();
    wb.set_formula(s0, CellCoord::new(2, 2), "=IMABS(\"5+12i\")")
        .unwrap();

    wb.recalc_all().unwrap();
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 0)),
        CalcValue::Number(7.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 1)),
        CalcValue::Number(9.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(0, 2)),
        CalcValue::Text("대한".to_string())
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(1, 0)),
        CalcValue::Number(5.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(1, 1)),
        CalcValue::Number(135.0)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(2, 0)),
        CalcValue::Number(12577.89)
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(2, 1)),
        CalcValue::Text("00FF".to_string())
    );
    assert_eq!(
        wb.get_value(s0, CellCoord::new(2, 2)),
        CalcValue::Number(13.0)
    );
}

#[test]
fn suite_91_bnc_v5_multi_tile_popcnt_cursor_and_decimal128_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let mut sheet = TableSheetModel::new("MultiTile600", 600, 8, &budget).unwrap();
    sheet.configure_headers_footers(2, 1, 1, true, true);
    sheet.set_cell_value(CellCoord::new(0, 0), CalcValue::Text("코드".to_string()));
    sheet.set_cell_value(CellCoord::new(15, 3), CalcValue::Number(4096.25));
    sheet.set_cell_value(CellCoord::new(290, 3), CalcValue::Number(8192.5));
    sheet.set_cell_value(CellCoord::new(580, 3), CalcValue::Number(1024.75));
    sheet
        .set_cell_formula(CellCoord::new(599, 3), "=D16 + D291 + D581", &budget)
        .unwrap();

    let dec = Decimal128Payload::from_f64_scaled(12345.6789).unwrap();
    assert!((dec.to_f64().unwrap() - 12345.6789).abs() < 1e-8);

    let mut sheets = vec![sheet];
    pgx2::pgx2_table::evaluate_tables_with_calc_dag(&mut sheets, &budget).unwrap();
    let packed = sheets[0].pack_bnc_v5_tiles();
    assert_eq!(packed.tiles.len(), 3);

    let mut col3 = Vec::new();
    for tile in &packed.tiles {
        tile.project_column_f64_popcnt(3, &mut col3);
    }
    assert_eq!(
        col3,
        vec![(15, 4096.25), (290, 8192.5), (580, 1024.75), (599, 13313.5),]
    );

    let unpacked = TableSheetModel::unpack_bnc_v5_tiles(&packed, &budget).unwrap();
    assert_eq!(unpacked.rows, 600);
    assert_eq!(unpacked.header_rows, 2);
    assert_eq!(unpacked.header_cols, 1);
    assert_eq!(unpacked.footer_rows, 1);
    assert_eq!(
        unpacked.get_value(CellCoord::new(599, 3)),
        CalcValue::Number(13313.5)
    );
}

#[test]
fn suite_92_cross_table_document_roundtrip_and_cycle_isolation() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("교차 테이블 수식 DAG")
        .table(2, |t| {
            t.name("단가표")
                .header_row(&[("품목", CellAlign::Auto), ("단가", CellAlign::Right)])
                .row_cells(vec![TableCell::text("코어엔진"), TableCell::number(500.0)])
                .row_cells(vec![TableCell::text("클라우드"), TableCell::number(300.0)]);
        })
        .table(3, |t| {
            t.name("청구서")
                .header_row(&[
                    ("항목", CellAlign::Auto),
                    ("수량", CellAlign::Right),
                    ("합계", CellAlign::Right),
                ])
                .row_cells(vec![
                    TableCell::text("코어엔진"),
                    TableCell::number(4.0),
                    TableCell::number(0.0),
                ])
                .row_cells(vec![
                    TableCell::text("순환A"),
                    TableCell::number(0.0),
                    TableCell::number(0.0),
                ])
                .formula(1, 2, "='단가표'::B2 * B2")
                .formula(2, 1, "=C3 + 1")
                .formula(2, 2, "=B3 + 1");
        })
        .build_editor()
        .unwrap();

    let (tables, stats) = editor.evaluate_tables().unwrap();
    assert_eq!(tables.len(), 2);
    assert_eq!(stats.cycle_cells_detected, 2);
    assert_eq!(tables[1].get_cell(1, 2).value, CellValue::Number(2000.0));
    assert_eq!(
        tables[1].get_cell(2, 1).value,
        CellValue::Text("#CYCLE!".to_string())
    );

    let zip_bytes = editor.flush_and_save_pages_bytes().unwrap();
    let mut reopened = Editor::open_bytes(&zip_bytes).unwrap();
    let (rt_tables, rt_stats) = reopened.evaluate_tables().unwrap();
    assert_eq!(rt_stats.cycle_cells_detected, 2);
    assert_eq!(rt_tables[1].get_cell(1, 2).value, CellValue::Number(2000.0));
    assert_eq!(rt_tables[1].get_formula(1, 2), Some("='단가표'::B2 * B2"));
}

#[test]
fn suite_93_data_formats_korean_dates_fractions_widgets_and_conditionals() {
    let cur = CellDataFormat::Currency {
        symbol: "₩".to_string(),
        decimals: 0,
        thousands_sep: true,
        neg_style: NegativeNumberStyle::RedParentheses,
    };
    let neg_disp = cur.format_value(&CalcValue::Number(-128500.0));
    assert_eq!(neg_disp.text, "(₩128,500)");
    assert_eq!(neg_disp.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));

    let frac = CellDataFormat::Fraction { max_denom: 8 };
    assert_eq!(frac.format_value(&CalcValue::Number(2.375)).text, "2 3/8");

    let kr_date = CellDataFormat::DateTime(DateDisplayPattern::KoreanYmd);
    assert_eq!(
        kr_date
            .format_value(&CalcValue::DateSerial(ymd_to_serial_days(2026, 5, 19)))
            .text,
        "2026년 5월 19일"
    );

    let dur = CellDataFormat::Duration(DurationDisplayUnit::HoursMinutesSeconds);
    assert_eq!(
        dur.format_value(&CalcValue::DurationSec(3723.0)).text,
        "01:02:03"
    );

    let chk = CellDataFormat::Checkbox;
    assert_eq!(chk.format_value(&CalcValue::Bool(true)).text, "☑");
    let stars = CellDataFormat::StarRating { max_stars: 5 };
    assert_eq!(stars.format_value(&CalcValue::Number(3.0)).text, "★★★☆☆");

    let col_vals = [
        CalcValue::Number(10.0),
        CalcValue::Number(25.0),
        CalcValue::Number(40.0),
        CalcValue::Number(125.0),
    ];
    let summary = ColumnNumericSummary::from_column_values(&col_vals);
    let cond = ConditionalFormatRuleSet {
        rules: vec![ConditionalFormatRule {
            predicate: ConditionalRulePredicate::TopN(1),
            patch: ConditionalStylePatch {
                bg_rgba: Some(0xFEF0_8AFF),
                fg_rgba: Some(0x713F_12FF),
                bold: Some(true),
                italic: None,
            },
        }],
    };
    assert!(cond
        .evaluate(&CalcValue::Number(125.0), Some(&summary))
        .is_some());
    assert!(cond
        .evaluate(&CalcValue::Number(40.0), Some(&summary))
        .is_none());
}

#[test]
fn suite_94_merge_occupancy_bitset_and_collapsed_border_priority() {
    let mut map = MergeOccupancyMap::new(16, 8);
    map.add_merge(MergeRegion::new(2, 1, 4, 3)).unwrap();
    assert_eq!(
        map.role_of(CellCoord::new(2, 1)),
        MergeCellRole::Origin {
            row_span: 4,
            col_span: 3
        }
    );
    assert_eq!(
        map.role_of(CellCoord::new(4, 2)),
        MergeCellRole::CoveredBy {
            origin: CellCoord::new(2, 1)
        }
    );
    let overlap = map.add_merge(MergeRegion::new(5, 3, 2, 2));
    assert!(matches!(
        overlap,
        Err(MergeConflictError::OverlappingRegion { .. })
    ));
    assert_eq!(map.earliest_origin_straddling_row_cut(4), Some(2));
    assert_eq!(map.earliest_origin_straddling_row_cut(6), None);

    let light = BorderStroke::solid(0.75, 0xCBD5_E1FF);
    let heavy_double = BorderStroke::double(2.0, 0x0F17_2AFF);
    assert_eq!(collapse_priority_winner(light, heavy_double), heavy_double);

    let mut borders = std::collections::BTreeMap::new();
    borders.insert(
        CellCoord::new(0, 0),
        CellBorderBox {
            top: Some(light),
            right: Some(heavy_double),
            bottom: Some(light),
            left: Some(light),
        },
    );
    let col_x = vec![0.0, 100.0, 200.0];
    let row_y = vec![0.0, 24.0, 48.0];
    let segs = resolve_grid_border_segments(&[0, 1], &[0, 1], &row_y, &col_x, 1, &map, &borders);
    assert!(segs.iter().any(|s| s.stroke == heavy_double));
}

#[test]
fn suite_95_row_visibility_filter_multi_key_sort_and_category_subtotals() {
    let budget = SecurityBudget::strict_default();
    let mut sheet = TableSheetModel::new("영업실적", 8, 3, &budget).unwrap();
    sheet.configure_headers_footers(1, 0, 1, true, false);
    sheet.set_cell_value(CellCoord::new(0, 0), CalcValue::Text("부서".to_string()));
    sheet.set_cell_value(CellCoord::new(0, 1), CalcValue::Text("분기".to_string()));
    sheet.set_cell_value(CellCoord::new(0, 2), CalcValue::Text("매출".to_string()));

    let rows = [
        ("플랫폼", "Q1", 400.0),
        ("클라우드", "Q1", 250.0),
        ("플랫폼", "Q2", 620.0),
        ("보안", "Q1", 90.0),
        ("클라우드", "Q2", 510.0),
        ("플랫폼", "Q3", 480.0),
    ];
    for (idx, (dept, qtr, rev)) in rows.iter().enumerate() {
        let r = (idx as u32) + 1;
        sheet.set_cell_value(CellCoord::new(r, 0), CalcValue::Text((*dept).to_string()));
        sheet.set_cell_value(CellCoord::new(r, 1), CalcValue::Text((*qtr).to_string()));
        sheet.set_cell_value(CellCoord::new(r, 2), CalcValue::Number(*rev));
    }
    sheet.set_cell_value(CellCoord::new(7, 0), CalcValue::Text("총계".to_string()));

    sheet.sort_body_rows(&[SortColumnKey::desc(2)], &budget);
    assert_eq!(
        sheet.get_value(CellCoord::new(1, 2)),
        CalcValue::Number(620.0)
    );

    let filter = TableFilterSpec {
        mode: FilterCombineMode::AllAnd,
        clauses: vec![TableFilterClause {
            col: 2,
            criteria: CalcValue::Text(">=200".to_string()),
        }],
    };
    sheet.apply_filter(&filter);
    assert!(!sheet.visibility.is_visible(6));
    assert!(sheet.visibility.is_visible(0));
    assert!(sheet.visibility.is_visible(7));

    let active_body: Vec<u32> = (1..7).filter(|&r| sheet.visibility.is_visible(r)).collect();
    let cats = build_category_subtotals(
        &active_body,
        0,
        &[(2, CategorySummaryOp::Sum), (2, CategorySummaryOp::Count)],
        |r, c| sheet.get_value(CellCoord::new(r, c)),
    );
    assert_eq!(cats.len(), 2);
    let plat = cats.iter().find(|b| b.category_label == "플랫폼").unwrap();
    assert_eq!(
        plat.column_aggregates.get(&2),
        Some(&CalcValue::Number(3.0))
    );
}

#[test]
fn suite_96_multipage_header_repeat_footer_tail_merge_atomic_and_ppi_svg_parity() {
    let mut editor = DocumentBuilder::a4_korean()
        .table(3, |t| {
            t.name("다중 페이지 원장")
                .row_height_pt(28.0)
                .header_row(&[
                    ("번호", CellAlign::Center),
                    ("내역", CellAlign::Auto),
                    ("금액", CellAlign::Right),
                ])
                .footer_rows(1);
            for i in 1..=40u32 {
                t.row_cells(vec![
                    TableCell::number(i as f64),
                    TableCell::text(&format!("항목 {}", i)),
                    TableCell::number((i as f64) * 100.0),
                ]);
            }
            t.row_cells(vec![
                TableCell::text("합계"),
                TableCell::text(""),
                TableCell::number(0.0),
            ])
            .formula(41, 2, "=SUM(C2:C41)")
            .merge(23, 1, 3, 1);
        })
        .build_editor()
        .unwrap();

    let (tables, _) = editor.evaluate_tables().unwrap();
    let setup = editor.session.doc.page_setup().unwrap();
    let budget = SecurityBudget::strict_default();
    let plan = RichTablePaginatedPlan::build(&tables[0], &setup, 0.0, &budget).unwrap();
    assert!(plan.slices.len() >= 2);
    for (si, sl) in plan.slices.iter().enumerate() {
        assert_eq!(sl.visible_rows[0], 0);
        let has_23 = sl.visible_rows.contains(&23);
        let has_25 = sl.visible_rows.contains(&25);
        assert_eq!(has_23, has_25);
        if si + 1 < plan.slices.len() {
            assert_eq!(sl.footer_row_count, 0);
        } else {
            assert_eq!(sl.footer_row_count, 1);
        }
    }

    for (dpi, expected_w) in [
        (Dpi::Points72, "width=\"595\""),
        (Dpi::Css96, "width=\"794\""),
        (Dpi::Retina144, "width=\"1191\""),
    ] {
        let svgs = plan.render_all_pages_svg(dpi);
        assert_eq!(svgs.len(), plan.slices.len());
        assert!(svgs[0].contains(expected_w));
        assert!(svgs.last().unwrap().contains("82000"));
    }
}

#[test]
fn suite_97_security_budgets_b015_b016_b017_enforced() {
    let mut b15 = SecurityBudget::strict_default();
    b15 = b15.with_max_table_cells(100);
    let err15 = TableSheetModel::new("TooBig", 20, 10, &b15).unwrap_err();
    assert_eq!(err15.code(), "PGX2-B017");

    let mut b16 = SecurityBudget::strict_default();
    b16 = b16.with_max_formula_eval_steps(8);
    let mut wb = CalcWorkbook::new(b16);
    let s0 = wb.add_sheet("StepLimit", 16, 4).unwrap();
    for r in 0..12u32 {
        wb.set_formula(s0, CellCoord::new(r, 0), "=1+2+3+4+5")
            .unwrap();
    }
    let err16 = wb.recalc_all().unwrap_err();
    assert_eq!(err16.code(), "PGX2-B016");

    let mut b17 = SecurityBudget::strict_default();
    b17 = b17.with_max_formula_ast_depth(3);
    let err17 = parse_formula_ast("=((((10+20)+30)+40)+50)", &b17).unwrap_err();
    match err17 {
        FormulaParseError::Budget(bv) => {
            assert_eq!(bv.code(), "PGX2-B015");
        }
        other => panic!("expected PGX2-B017 budget violation, got {:?}", other),
    }
}

#[test]
fn suite_98_query_optimizer_dirty_dag_and_bnc_popcnt_projection_plans() {
    let mut editor = DocumentBuilder::a4_korean()
        .paragraph("쿼리 옵티마이저 테이블 실행 계획 검증")
        .build_editor()
        .unwrap();
    let budget = SecurityBudget::strict_default();

    let mut wb = CalcWorkbook::new(budget);
    let s0 = wb.add_sheet("Ledger", 200, 4).unwrap();
    for r in 0..150u32 {
        wb.set_value(s0, CellCoord::new(r, 0), CalcValue::Number(r as f64));
        wb.set_formula(s0, CellCoord::new(r, 1), &format!("=A{} * 2", r + 1))
            .unwrap();
    }
    wb.recalc_all().unwrap();
    wb.set_value(s0, CellCoord::new(3, 0), CalcValue::Number(99.0));

    let (stats, plan) = pgx2::execute_incremental_workbook_recalc(
        &mut editor.optimizer,
        &editor.session.doc,
        &editor.session.dirty_paragraphs,
        &mut wb,
    )
    .unwrap();
    assert_eq!(stats.evaluated_cells, 1);
    assert!(matches!(
        plan.scan_strategy,
        PhysicalScanStrategy::TableDirtySubgraphEvalPlan {
            use_incremental_bitset_dag: true,
            ..
        }
    ));
    assert!(plan
        .explain(&editor.optimizer.stats)
        .contains("TableDirtySubgraphEvalPlan"));

    let mut sheet = TableSheetModel::new("Sparse512", 512, 10, &budget).unwrap();
    for r in (0..512u32).step_by(16) {
        sheet.set_cell_value(CellCoord::new(r, 4), CalcValue::Number((r as f64) * 3.0));
    }
    let packed = sheet.pack_bnc_v5_tiles();
    let (proj, bnc_plan) = pgx2::execute_bnc_column_projection_f64(
        &mut editor.optimizer,
        &editor.session.doc,
        &editor.session.dirty_paragraphs,
        &packed,
        4,
    );
    assert_eq!(proj.len(), 32);
    assert!(matches!(
        bnc_plan.scan_strategy,
        PhysicalScanStrategy::BncPopcntColumnProjectionScan {
            occupied_rows: 32,
            projected_cols: 1,
            pruned_cols: 9,
            ..
        }
    ));
    let fallback_plan = editor.optimizer.optimize(
        &editor.session.doc,
        &editor.session.dirty_paragraphs,
        &LogicalPlan::TableDirtyRecalcQuery {
            total_cells: 64,
            formula_cells: 10,
            dirty_subgraph_cells: 9,
            has_cross_table_refs: false,
        },
    );
    assert!(matches!(
        fallback_plan.scan_strategy,
        PhysicalScanStrategy::TableDirtySubgraphEvalPlan {
            use_incremental_bitset_dag: false,
            ..
        }
    ));
}

#[test]
fn suite_99_legacy_pages09_and_encrypted_iwpv2_rich_table_roundtrip() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("암호화 및 레거시 호환성")
        .table(2, |t| {
            t.name("보안원장")
                .header_row(&[("항목", CellAlign::Auto), ("금액", CellAlign::Right)])
                .row_cells(vec![TableCell::text("매출"), TableCell::number(4500.0)])
                .row_cells(vec![TableCell::text("부가세"), TableCell::number(0.0)])
                .formula(2, 1, "=B2 * 0.1");
        })
        .build_editor()
        .unwrap();
    editor.evaluate_tables().unwrap();

    let doc09 = export_iwa_to_pages09(&mut editor.session.doc).unwrap();
    let xml09 = write_pages09_xml(&doc09);
    assert!(xml09.contains("4500"));
    let mut migrated = migrate_pages09_to_iwa(&doc09).unwrap();
    assert_eq!(migrated.tables().unwrap().len(), 1);

    let seed = [0x5Au8; 32];
    let enc_bytes = editor
        .save_encrypted_pages_bytes_with_options("wave5-secret", Some("table"), 4000, &seed)
        .unwrap();
    let mut dec_ed = Editor::open_bytes_with_password(&enc_bytes, "wave5-secret").unwrap();
    let (dec_tables, _) = dec_ed.evaluate_tables().unwrap();
    assert_eq!(dec_tables[0].get_cell(2, 1).value, CellValue::Number(450.0));
    assert_eq!(dec_tables[0].get_formula(2, 1), Some("=B2 * 0.1"));
}

#[test]
fn suite_100_wave5_capability_manifest_v090_contract() {
    let manifest = EngineCapabilityManifest::current();
    assert_eq!(manifest.engine_version, env!("CARGO_PKG_VERSION"));
    assert!(manifest.abi_version_hex >= 0x000C_0000);
    assert!(manifest.active_wave >= 8);
    assert!(manifest.zero_external_crates);
    assert!(manifest.forbid_unsafe_code);
    assert!(manifest.commands.iter().any(|c| c.name == "inspect-table"));

    for wave in &manifest.waves[..=(manifest.active_wave as usize)] {
        assert_eq!(wave.status, WaveStatus::Completed);
    }
}
