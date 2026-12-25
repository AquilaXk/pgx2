#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-table`: BNC v5 bit-packed tiles, BID128 decimals,
//! formatting & conditional rules, merge/border collapse, sorting/filtering, and page slicing.

use pgx2_calc::{ymd_to_serial_days, CalcValue, CellCoord, CmpOp};
use pgx2_contracts::SecurityBudget;
use pgx2_table::*;

#[test]
fn bid128_decimal_payload_converts_exact_scaled_values_and_roundtrips() {
    let d = Decimal128Payload::from_bid128_parts(false, 123_456, -2).unwrap();
    assert!((d.to_f64().unwrap() - 1234.56).abs() < 1e-9);
    let back = Decimal128Payload(d.0);
    assert_eq!(back, d);

    let zero = Decimal128Payload::from_bid128_parts(false, 0, 0).unwrap();
    assert_eq!(zero.to_f64(), Some(0.0));
    let neg = Decimal128Payload::from_bid128_parts(true, 995, -1).unwrap();
    assert!((neg.to_f64().unwrap() - (-99.5)).abs() < 1e-9);
    let scaled = Decimal128Payload::from_f64_scaled(42.25).unwrap();
    assert!((scaled.to_f64().unwrap() - 42.25).abs() < 1e-6);
}

#[test]
fn cell_data_format_renders_number_currency_percent_scientific_date_and_duration() {
    let num_fmt = CellDataFormat::Number {
        decimals: 2,
        thousands_sep: true,
        neg_style: NegativeNumberStyle::RedParentheses,
    };
    let disp_neg = num_fmt.format_value(&CalcValue::Number(-1234.5));
    assert_eq!(disp_neg.text, "(1,234.50)");
    assert_eq!(disp_neg.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));

    let cur_fmt = CellDataFormat::Currency {
        symbol: "$".to_string(),
        decimals: 2,
        thousands_sep: true,
        neg_style: NegativeNumberStyle::MinusSign,
    };
    assert_eq!(
        cur_fmt.format_value(&CalcValue::Number(42.5)).text,
        "$42.50"
    );

    let pct_fmt = CellDataFormat::Percentage {
        decimals: 1,
        thousands_sep: false,
    };
    assert_eq!(
        pct_fmt.format_value(&CalcValue::Number(0.256)).text,
        "25.6%"
    );

    let sci_fmt = CellDataFormat::Scientific { decimals: 2 };
    assert!(sci_fmt
        .format_value(&CalcValue::Number(12345.0))
        .text
        .contains('E'));

    let date_fmt = CellDataFormat::DateTime(DateDisplayPattern::IsoYmd);
    let serial = ymd_to_serial_days(2026, 12, 25);
    assert_eq!(
        date_fmt.format_value(&CalcValue::Number(serial)).text,
        "2026-12-25"
    );

    let dur_fmt = CellDataFormat::Duration(DurationDisplayUnit::HoursMinutesSeconds);
    assert!(!dur_fmt
        .format_value(&CalcValue::Number(5400.0))
        .text
        .is_empty());
}

#[test]
fn conditional_format_rules_evaluate_thresholds_ranges_and_text_matches() {
    let mut rules = ConditionalFormatRuleSet::default();
    rules.rules.push(ConditionalFormatRule {
        predicate: ConditionalRulePredicate::NumberCompare(CmpOp::Gt, 100.0),
        patch: ConditionalStylePatch {
            bold: Some(true),
            bg_rgba: Some(0xFF_DC_FC_E7),
            ..ConditionalStylePatch::default()
        },
    });
    rules.rules.push(ConditionalFormatRule {
        predicate: ConditionalRulePredicate::NumberBetween(50.0, 100.0),
        patch: ConditionalStylePatch {
            italic: Some(true),
            ..ConditionalStylePatch::default()
        },
    });
    rules.rules.push(ConditionalFormatRule {
        predicate: ConditionalRulePredicate::TextContains("ALERT".to_string()),
        patch: ConditionalStylePatch {
            fg_rgba: Some(COLOR_NEGATIVE_RED_RGBA),
            ..ConditionalStylePatch::default()
        },
    });

    let hi = rules.evaluate(&CalcValue::Number(150.0), None).unwrap();
    assert_eq!(hi.bold, Some(true));
    let mid = rules.evaluate(&CalcValue::Number(75.0), None).unwrap();
    assert_eq!(mid.italic, Some(true));
    let txt = rules
        .evaluate(&CalcValue::Text("SYSTEM ALERT!".to_string()), None)
        .unwrap();
    assert_eq!(txt.fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));
    assert!(rules.evaluate(&CalcValue::Number(10.0), None).is_none());
}

#[test]
fn merge_occupancy_map_detects_overlaps_and_border_collapse_picks_priority() {
    let mut merges = MergeOccupancyMap::new(10, 10);
    merges.add_merge(MergeRegion::new(1, 1, 2, 3)).unwrap();
    assert!(matches!(
        merges.role_of(CellCoord::new(1, 1)),
        MergeCellRole::Origin { .. }
    ));
    assert!(matches!(
        merges.role_of(CellCoord::new(2, 3)),
        MergeCellRole::CoveredBy { .. }
    ));
    assert_eq!(
        merges.role_of(CellCoord::new(0, 0)),
        MergeCellRole::Unmerged
    );
    assert!(merges.add_merge(MergeRegion::new(2, 2, 2, 2)).is_err());

    let thin = BorderStroke::solid(0.5, 0xFF_99_99_99);
    let thick = BorderStroke {
        width_pt: 2.0,
        style: BorderLineStyle::Double,
        rgba: 0xFF_00_00_00,
    };
    assert_eq!(collapse_priority_winner(thin, thick), thick);
}

#[test]
fn sort_filter_and_category_subtotals_operate_on_body_rows() {
    let budget = SecurityBudget::strict_default();
    let mut sheet = TableSheetModel::new("Sales", 6, 3, &budget).unwrap();
    sheet.configure_headers_footers(1, 0, 0, true, false);
    sheet.set_cell_value(CellCoord::new(0, 0), CalcValue::Text("Dept".to_string()));
    sheet.set_cell_value(CellCoord::new(0, 1), CalcValue::Text("Rev".to_string()));
    let rows = [
        ("Eng", 300.0),
        ("Ops", 100.0),
        ("Eng", 200.0),
        ("Ops", 400.0),
        ("Eng", 500.0),
    ];
    for (i, (dept, rev)) in rows.iter().enumerate() {
        let r = (i as u32) + 1;
        sheet.set_cell_value(CellCoord::new(r, 0), CalcValue::Text((*dept).to_string()));
        sheet.set_cell_value(CellCoord::new(r, 1), CalcValue::Number(*rev));
    }

    let perm = compute_body_row_sort_permutation(
        sheet.rows,
        sheet.header_rows,
        sheet.footer_rows,
        &[SortColumnKey {
            col: 1,
            ascending: true,
        }],
        |r, c| sheet.get_value(CellCoord::new(r, c)),
    );
    assert_eq!(perm.len(), 6);
    assert_eq!(perm[0], 0);
    assert_eq!(perm[1], 2);
    assert_eq!(perm[5], 5);

    let mut vis = RowVisibilityBitset::new_all_visible(6);
    assert!(vis.is_visible(3));
    vis.set_visible(3, false);
    assert!(!vis.is_visible(3));

    let body_rows = [1u32, 2, 4, 5];
    let buckets =
        build_category_subtotals(&body_rows, 0, &[(1, CategorySummaryOp::Sum)], |r, c| {
            sheet.get_value(CellCoord::new(r, c))
        });
    assert_eq!(buckets.len(), 2);
}

#[test]
fn table_page_slicing_repeats_headers_and_snaps_coordinates() {
    let budget = SecurityBudget::strict_default();
    let mut sheet = TableSheetModel::new("LongLedger", 40, 3, &budget).unwrap();
    sheet.configure_headers_footers(1, 0, 1, true, false);
    for r in 0..40u32 {
        sheet.set_cell_value(CellCoord::new(r, 0), CalcValue::Text(format!("R{}", r)));
        sheet.set_cell_value(CellCoord::new(r, 1), CalcValue::Number((r * 10) as f64));
    }
    let slices = sheet.slice_across_pages(180.0, 220.0, 480.0);
    assert!(slices.len() >= 2);
    assert!(slices[0].repeated_header_row_count >= 1);
    assert!(slices[1].repeated_header_row_count >= 1);

    let snapped = snap_pt_to_ppi(12.33, 96);
    assert!(snapped.is_finite());

    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_table_cells(10);
    assert!(TableSheetModel::new("TooBig", 5, 5, &tiny).is_err());
}
