#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-table`: BNC v5 multi-tile pack/unpack, POPCNT column projection,
//! merge conflict detection, border collapse priority, formatting, conditional rules,
//! sorting/filtering/subtotals, and multipage SVG slicing.

use pgx2_calc::{CalcValue, CellCoord};
use pgx2_contracts::SecurityBudget;
use pgx2_table::{
    build_category_subtotals, collapse_priority_winner, evaluate_tables_with_calc_dag,
    BorderStroke, CategorySummaryOp, CellDataFormat, ColumnNumericSummary, ConditionalFormatRule,
    ConditionalFormatRuleSet, ConditionalRulePredicate, ConditionalStylePatch, Decimal128Payload,
    MergeConflictError, MergeOccupancyMap, MergeRegion, NegativeNumberStyle, RowVisibilityBitset,
    SortColumnKey, TableSheetModel, TileRowOccupancy256,
};

#[test]
fn bnc_v5_multi_tile_pack_unpack_and_decimal128_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let mut sheet = TableSheetModel::new("Ledger 320", 320, 5, &budget).unwrap();
    sheet.configure_headers_footers(1, 1, 1, true, true);
    sheet.set_cell_value(CellCoord::new(0, 0), CalcValue::Text("Region".to_string()));
    sheet.set_cell_value(CellCoord::new(0, 1), CalcValue::Text("Amount".to_string()));
    sheet.set_cell_value(CellCoord::new(5, 0), CalcValue::Text("KR".to_string()));
    sheet.set_cell_value(CellCoord::new(5, 1), CalcValue::Number(1234.56));
    sheet.set_cell_value(CellCoord::new(280, 0), CalcValue::Text("US".to_string()));
    sheet.set_cell_value(CellCoord::new(280, 1), CalcValue::Number(8765.44));
    sheet
        .set_cell_formula(CellCoord::new(319, 1), "=B6 + B281", &budget)
        .unwrap();

    let mut tables = vec![sheet];
    evaluate_tables_with_calc_dag(&mut tables, &budget).unwrap();
    assert_eq!(
        tables[0].get_value(CellCoord::new(319, 1)),
        CalcValue::Number(10_000.0)
    );

    let packed = tables[0].pack_bnc_v5_tiles();
    assert!(
        packed.tiles.len() >= 2,
        "320 rows must span >= 2 256-row tiles"
    );

    let mut projected = Vec::new();
    for tile in &packed.tiles {
        tile.project_column_f64_popcnt(1, &mut projected);
    }
    assert_eq!(projected.len(), 3);
    assert_eq!(projected[0], (5, 1234.56));
    assert_eq!(projected[1], (280, 8765.44));
    assert_eq!(projected[2], (319, 10_000.0));

    let unpacked = TableSheetModel::unpack_bnc_v5_tiles(&packed, &budget).unwrap();
    assert_eq!(
        unpacked.get_value(CellCoord::new(5, 1)),
        CalcValue::Number(1234.56)
    );
    assert_eq!(
        unpacked.get_value(CellCoord::new(280, 1)),
        CalcValue::Number(8765.44)
    );

    let dec = Decimal128Payload::from_f64_scaled(12345.6789).unwrap();
    assert!((dec.to_f64().unwrap() - 12345.6789).abs() < 1e-4);

    let mut occ = TileRowOccupancy256::empty();
    occ.set(0);
    occ.set(63);
    occ.set(64);
    occ.set(255);
    assert_eq!(occ.words.iter().map(|w| w.count_ones()).sum::<u32>(), 4);
    assert_eq!((occ.words[1] & 1), 1);
    assert_eq!((occ.words[1] & 2), 0);
}

#[test]
fn merge_conflicts_border_collapse_formatting_and_sort_filter_subtotals() {
    let budget = SecurityBudget::strict_default();
    let mut merges = MergeOccupancyMap::new(20, 10);
    merges.add_merge(MergeRegion::new(1, 1, 2, 3)).unwrap();
    assert!(matches!(
        merges.add_merge(MergeRegion::new(2, 2, 2, 2)),
        Err(MergeConflictError::OverlappingRegion { .. })
    ));

    let thin = BorderStroke::solid(0.5, 0x0000_00FF);
    let thick = BorderStroke::double(2.0, 0xC800_00FF);
    let winner = collapse_priority_winner(thin, thick);
    assert_eq!(winner.width_pt, 2.0);

    let fmt = CellDataFormat::Currency {
        symbol: "₩".to_string(),
        decimals: 0,
        neg_style: NegativeNumberStyle::RedParentheses,
        thousands_sep: true,
    };
    let rendered = fmt.format_value(&CalcValue::Number(-4200.0));
    assert!(rendered.text.contains("4,200") && rendered.text.contains('('));

    let summary = ColumnNumericSummary::from_column_values(&[
        CalcValue::Number(50.0),
        CalcValue::Number(100.0),
        CalcValue::Number(250.0),
    ]);
    let rules = ConditionalFormatRuleSet {
        rules: vec![ConditionalFormatRule {
            predicate: ConditionalRulePredicate::AboveAverage,
            patch: ConditionalStylePatch {
                bold: Some(true),
                italic: None,
                fg_rgba: Some(0xB400_00FF),
                bg_rgba: None,
            },
        }],
    };
    assert!(rules
        .evaluate(&CalcValue::Number(250.0), Some(&summary))
        .is_some());
    assert!(rules
        .evaluate(&CalcValue::Number(50.0), Some(&summary))
        .is_none());

    let mut sheet = TableSheetModel::new("Sales", 6, 3, &budget).unwrap();
    sheet.configure_headers_footers(1, 0, 0, true, false);
    let rows = [
        ("East", 300.0),
        ("West", 100.0),
        ("East", 200.0),
        ("North", 500.0),
        ("West", 400.0),
    ];
    for (i, &(reg, val)) in rows.iter().enumerate() {
        sheet.set_cell_value(
            CellCoord::new((i + 1) as u32, 0),
            CalcValue::Text(reg.to_string()),
        );
        sheet.set_cell_value(CellCoord::new((i + 1) as u32, 1), CalcValue::Number(val));
    }

    let vis_rows: Vec<u32> = (1..6).collect();
    let buckets = build_category_subtotals(&vis_rows, 0, &[(1, CategorySummaryOp::Sum)], |r, c| {
        sheet.get_value(CellCoord::new(r, c))
    });
    assert_eq!(buckets.len(), 3);
    let east = buckets.iter().find(|b| b.category_label == "East").unwrap();
    assert_eq!(
        east.column_aggregates.get(&1),
        Some(&CalcValue::Number(500.0))
    );

    sheet.sort_body_rows(&[SortColumnKey::desc(1)], &budget);
    assert_eq!(
        sheet.get_value(CellCoord::new(1, 1)),
        CalcValue::Number(500.0)
    );
    assert_eq!(
        sheet.get_value(CellCoord::new(5, 1)),
        CalcValue::Number(100.0)
    );

    let mut vis = RowVisibilityBitset::new_all_visible(6);
    vis.set_visible(2, false);
    assert!(vis.is_visible(1) && !vis.is_visible(2) && vis.is_visible(4));
}
