#![forbid(unsafe_code)]

//! TST v5 bit-packed table archive codec, merges, conditional formats, and BID128 decimal engine.

#[doc(hidden)]
pub mod bnc_v5;
mod format_cond;
mod merge_border;
mod page_slicer;
mod sort_filter;
#[doc(hidden)]
pub mod tst_cond;
#[doc(hidden)]
pub mod tst_control;
#[doc(hidden)]
pub mod tst_format;
#[doc(hidden)]
pub mod tst_formula;
#[doc(hidden)]
pub mod tst_merge;
#[doc(hidden)]
pub mod tst_visibility;
#[doc(hidden)]
pub mod tst_wire_common;

#[doc(hidden)]
pub use bnc_v5::{
    encode_bnc_v5_cell, resolve_tile_row_byte_offset, BncCellKind, BncControlWidget, BncEncodedRow,
    BncTile256, BncV5CellRecord, BncV5Cursor, Decimal128Payload, TableDataInterner,
    TileRowOccupancy256, BNC_EMPTY_SLOT_SENTINEL, BNC_FLAG_BG_RGBA, BNC_FLAG_BORDER_KEY,
    BNC_FLAG_COMMENT_KEY, BNC_FLAG_COND_RULE_KEY, BNC_FLAG_DATE_OR_DUR_F64, BNC_FLAG_DECIMAL128,
    BNC_FLAG_FG_RGBA, BNC_FLAG_FORMAT_KEY, BNC_FLAG_FORMULA_KEY, BNC_FLAG_NUMBER_F64,
    BNC_FLAG_RICH_TEXT_KEY, BNC_FLAG_STRING_KEY, BNC_FLAG_STYLE_KEY, BNC_NATIVE_FLAG_BOOL_FORMAT,
    BNC_NATIVE_FLAG_COMMENT, BNC_NATIVE_FLAG_COND_RULE_STYLE, BNC_NATIVE_FLAG_COND_STYLE,
    BNC_NATIVE_FLAG_CONTROL, BNC_NATIVE_FLAG_CURRENCY_FORMAT, BNC_NATIVE_FLAG_DATE_FORMAT,
    BNC_NATIVE_FLAG_DURATION_FORMAT, BNC_NATIVE_FLAG_FORMULA, BNC_NATIVE_FLAG_FORMULA_ERROR,
    BNC_NATIVE_FLAG_NUM_FORMAT, BNC_NATIVE_FLAG_SUGGEST, BNC_NATIVE_FLAG_TEXT_FORMAT,
    BNC_NATIVE_FLAG_TEXT_STYLE, BNC_TILE_MAX_ROWS, BNC_TILE_OFFSET_BYTES, BNC_TILE_OFFSET_SLOTS,
    BNC_V5_HEADER_BYTES, BNC_V5_MAGIC_VERSION,
};
#[doc(hidden)]
pub use bnc_v5::{BncHorizAlign, BncVertAlign};
#[doc(hidden)]
pub use format_cond::CellDataFormat;
#[doc(hidden)]
pub use format_cond::{
    format_accounting_with_neg_style, CellFillSpec, CellGradientStop, ColumnNumericSummary,
    ConditionalFormatRule, ConditionalFormatRuleSet, ConditionalRulePredicate,
    ConditionalStylePatch, DateDisplayPattern, DurationDisplayUnit, FormattedCellDisplay,
    NegativeNumberStyle, COLOR_FORMULA_ERROR_BADGE_RGBA, COLOR_NEGATIVE_RED_RGBA,
};
#[doc(hidden)]
pub use merge_border::{
    collapse_priority_winner, resolve_grid_border_segments, BorderLineStyle, BorderStroke,
    MergeCellRole, MergeConflictError, MergeOccupancyMap, ResolvedLineSegment,
};
#[doc(hidden)]
pub use merge_border::{CellBorderBox, MergeRegion};
#[doc(hidden)]
pub use page_slicer::{
    evaluate_tables_with_calc_dag, snap_pt_to_ppi, PackedTableBncArchive, MAX_HEADER_FOOTER_COUNT,
};
#[doc(hidden)]
pub use page_slicer::{TablePageSlice, TableSheetModel};
#[doc(hidden)]
pub use sort_filter::{
    build_category_subtotals, compute_body_row_sort_permutation, CategoryBucketSummary,
    CategorySummaryOp, FilterCombineMode, RowVisibilityBitset, SortColumnKey, TableFilterClause,
    TableFilterSpec,
};
#[doc(hidden)]
pub use tst_cond::{
    decode_conditional_style_datalist_f12, decode_conditional_style_datalist_f12_with_resolver,
    decode_conditional_style_set_f12_entry, decode_conditional_style_set_f12_entry_with_resolver,
    NativeConditionalPredicate, NativeConditionalRule, NativeConditionalStyle,
    NativeConditionalStyleSet,
};
#[doc(hidden)]
pub use tst_control::{
    decode_cell_spec_archive, decode_cell_spec_archive_with_resolver, decode_control_datalist_f21,
    decode_control_datalist_f21_with_resolver, decode_popup_menu_model_6206, CellControlKind,
    NativeCellControlSpec, PopUpMenuItem, PopUpMenuModel, CELL_SPEC_INTERACTION_CHECKBOX,
    CELL_SPEC_INTERACTION_POPUP_MENU, CELL_SPEC_INTERACTION_SLIDER,
    CELL_SPEC_INTERACTION_STAR_RATING, CELL_SPEC_INTERACTION_STEPPER, MSG_TST_POPUP_MENU_MODEL,
};
#[doc(hidden)]
pub use tst_format::{
    currency_code_to_symbol, decode_custom_format_list_601, decode_format_datalist_f11,
    decode_tsk_format_struct, CustomFormatCondition, CustomFormatDefinition, CustomFormatList,
    NativeFormatKind, NativeFormatSpec, MSG_TSK_CUSTOM_FORMAT_LIST,
};
#[doc(hidden)]
pub use tst_formula::{
    decode_formula_datalist_f6, decode_formula_datalist_f6_raw, decode_header_name_mgr_6366,
    decode_table_uid_map_6267, decompile_tsce_formula_archive,
    decompile_tsce_native_formula_archive, tsce_ast_op, tsce_function_name, tsce_native_ast_op,
    tsce_native_function_name, FormulaDecompileContext, HeaderNameLookup, TableUidMap,
    MSG_TST_HEADER_NAME_MGR, MSG_TST_HEADER_NAME_MGR_TILE, MSG_TST_TABLE_UID_MAP,
};
#[doc(hidden)]
pub use tst_merge::{decode_merge_region_map_f13, DecodedMergeRegionMap};
#[doc(hidden)]
pub use tst_visibility::{
    combine_row_visibility, decode_hidden_state_6204, decode_hidden_states_owner_archive,
    decode_table_filter_set_6220, DecodedHiddenStates, DecodedTableFilterSet,
    NativeFilterPredicate, NativeFilterRule, MSG_TST_HIDDEN_STATE_FORMULA_OWNER,
    MSG_TST_TABLE_FILTER_SET,
};
#[doc(hidden)]
pub use tst_wire_common::{
    col_index_to_letters, decode_tsp_color_rgba, NativeTableWireError, Uuid128,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_calc::{ymd_to_serial_days, CalcValue, CellCoord};
    use pgx2_contracts::SecurityBudget;

    #[test]
    fn test_bnc_v5_multi_tile_pack_unpack_and_popcnt_projection() {
        let budget = SecurityBudget::strict_default();
        let mut sheet = TableSheetModel::new("원장 300", 300, 6, &budget).unwrap();
        sheet.configure_headers_footers(1, 1, 1, true, true);
        sheet.set_cell_value(CellCoord::new(0, 0), CalcValue::Text("항목".to_string()));
        sheet.set_cell_value(CellCoord::new(0, 1), CalcValue::Text("금액".to_string()));
        sheet.set_cell_value(CellCoord::new(10, 1), CalcValue::Number(1250.5));
        sheet.set_cell_value(CellCoord::new(275, 1), CalcValue::Number(8750.25));
        sheet
            .set_cell_formula(CellCoord::new(299, 1), "=B11 + B276", &budget)
            .unwrap();
        sheet.set_cell_format(
            CellCoord::new(299, 1),
            CellDataFormat::Currency {
                symbol: "₩".to_string(),
                decimals: 2,
                thousands_sep: true,
                neg_style: NegativeNumberStyle::RedParentheses,
            },
        );
        sheet
            .add_merge_region(MergeRegion::new(5, 2, 2, 3))
            .unwrap();

        let mut sheets = vec![sheet];
        evaluate_tables_with_calc_dag(&mut sheets, &budget).unwrap();
        assert_eq!(
            sheets[0].get_value(CellCoord::new(299, 1)),
            CalcValue::Number(10000.75)
        );

        let packed = sheets[0].pack_bnc_v5_tiles();
        assert_eq!(packed.tiles.len(), 2);

        let mut projected = Vec::new();
        for tile in &packed.tiles {
            tile.project_column_f64_popcnt(1, &mut projected);
        }
        assert_eq!(projected.len(), 3);
        assert_eq!(projected[0], (10, 1250.5));
        assert_eq!(projected[1], (275, 8750.25));
        assert_eq!(projected[2], (299, 10000.75));

        let restored = TableSheetModel::unpack_bnc_v5_tiles(&packed, &budget).unwrap();
        assert_eq!(
            restored
                .formulas
                .get(&CellCoord::new(299, 1))
                .map(|s| s.as_str()),
            Some("=B11 + B276")
        );
        assert_eq!(
            restored.merges.role_of(CellCoord::new(5, 2)),
            MergeCellRole::Origin {
                row_span: 2,
                col_span: 3
            }
        );
        assert_eq!(
            restored
                .formatted_display_at(CellCoord::new(299, 1), None)
                .text,
            "₩10,000.75"
        );
    }

    #[test]
    fn test_formats_conditional_highlighting_and_fraction_approx() {
        let frac = CellDataFormat::Fraction { max_denom: 16 };
        assert_eq!(frac.format_value(&CalcValue::Number(3.25)).text, "3 1/4");

        let kr_dt = CellDataFormat::DateTime(DateDisplayPattern::KoreanYmd);
        let serial = ymd_to_serial_days(2026, 12, 23);
        assert_eq!(
            kr_dt.format_value(&CalcValue::DateSerial(serial)).text,
            "2026년 12월 23일"
        );

        let neg_cur = CellDataFormat::Currency {
            symbol: "$".to_string(),
            decimals: 2,
            thousands_sep: true,
            neg_style: NegativeNumberStyle::RedParentheses,
        };
        let disp = neg_cur.format_value(&CalcValue::Number(-4250.5));
        assert_eq!(disp.text, "($4,250.50)");
        assert_eq!(disp.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));

        let star = CellDataFormat::StarRating { max_stars: 5 };
        assert_eq!(star.format_value(&CalcValue::Number(4.0)).text, "★★★★☆");

        let summary = ColumnNumericSummary::from_column_values(&[
            CalcValue::Number(10.0),
            CalcValue::Number(20.0),
            CalcValue::Number(90.0),
        ]);
        let rules = ConditionalFormatRuleSet {
            rules: vec![ConditionalFormatRule {
                predicate: ConditionalRulePredicate::AboveAverage,
                patch: ConditionalStylePatch {
                    bg_rgba: Some(0xDCFCE7FF),
                    fg_rgba: None,
                    bold: Some(true),
                    italic: None,
                },
            }],
        };
        assert!(rules
            .evaluate(&CalcValue::Number(90.0), Some(&summary))
            .is_some());
        assert!(rules
            .evaluate(&CalcValue::Number(20.0), Some(&summary))
            .is_none());
    }

    #[test]
    fn test_merge_conflict_rejection_and_border_collapse_priority() {
        let mut merges = MergeOccupancyMap::new(10, 10);
        merges.add_merge(MergeRegion::new(1, 1, 3, 2)).unwrap();
        let err = merges.add_merge(MergeRegion::new(2, 2, 2, 2)).unwrap_err();
        assert!(matches!(err, MergeConflictError::OverlappingRegion { .. }));
        assert_eq!(merges.earliest_origin_straddling_row_cut(3), Some(1));
        assert_eq!(merges.earliest_origin_straddling_row_cut(4), None);

        let thin_solid = BorderStroke::solid(1.0, 0x94A3_B8FF);
        let thick_double = BorderStroke::double(2.0, 0x0F17_2AFF);
        assert_eq!(
            collapse_priority_winner(thin_solid, thick_double),
            thick_double
        );
    }

    #[test]
    fn test_filter_sort_subtotals_and_merge_atomic_multipage_svg_slicing() {
        let budget = SecurityBudget::strict_default();
        let mut sheet = TableSheetModel::new("분기 매출", 12, 4, &budget).unwrap();
        sheet.configure_headers_footers(1, 0, 1, true, false);
        sheet.set_cell_value(CellCoord::new(0, 0), CalcValue::Text("지역".to_string()));
        sheet.set_cell_value(CellCoord::new(0, 1), CalcValue::Text("매출".to_string()));

        let entries = [
            ("서울", 300.0),
            ("부산", 120.0),
            ("서울", 450.0),
            ("대전", 80.0),
            ("부산", 280.0),
            ("서울", 500.0),
            ("대전", 90.0),
            ("서울", 350.0),
            ("부산", 200.0),
            ("서울", 400.0),
        ];
        for (idx, (region, rev)) in entries.iter().enumerate() {
            let r = (idx as u32) + 1;
            sheet.set_cell_value(CellCoord::new(r, 0), CalcValue::Text((*region).to_string()));
            sheet.set_cell_value(CellCoord::new(r, 1), CalcValue::Number(*rev));
        }
        sheet.set_cell_value(CellCoord::new(11, 0), CalcValue::Text("합계".to_string()));
        sheet
            .set_cell_formula(CellCoord::new(11, 1), "=SUM(B2:B11)", &budget)
            .unwrap();

        let vis_rows: Vec<u32> = (1..11).collect();
        let subtotals =
            build_category_subtotals(&vis_rows, 0, &[(1, CategorySummaryOp::Sum)], |r, c| {
                sheet.get_value(CellCoord::new(r, c))
            });
        assert_eq!(subtotals.len(), 3);
        assert_eq!(
            subtotals[0].column_aggregates.get(&1),
            Some(&CalcValue::Number(2000.0))
        );

        sheet.sort_body_rows(&[SortColumnKey::desc(1)], &budget);
        assert_eq!(
            sheet.get_value(CellCoord::new(1, 1)),
            CalcValue::Number(500.0)
        );

        sheet
            .add_merge_region(MergeRegion::new(3, 0, 3, 1))
            .unwrap();

        let slices = sheet.slice_across_pages(110.0, 110.0, 500.0);
        assert!(slices.len() >= 3);
        for sl in &slices {
            assert_eq!(sl.visible_rows[0], 0);
            let contains_r3 = sl.visible_rows.contains(&3);
            let contains_r5 = sl.visible_rows.contains(&5);
            assert_eq!(contains_r3, contains_r5);
        }
        assert_eq!(slices.last().unwrap().footer_row_count, 1);

        let svg = sheet.render_slice_svg(&slices[0], 36.0, 48.0, 144);
        assert!(svg.contains("class=\"pgx2-table-slice\""));
        assert!(svg.contains("지역"));
    }
}
