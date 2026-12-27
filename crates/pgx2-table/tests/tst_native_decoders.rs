#![forbid(unsafe_code)]

//! Integration tests for native `TST` / `TSCE` / `TSK` binary decoders (`DataStore.f6/f11/f12/f13`,
//! `601`, `6204`, `6220`, `6267`, `6365`, `6366`) including adversarial malformed inputs.

use pgx2_calc::{ymd_to_serial_days, CalcValue, CellCoord};
use pgx2_contracts::SecurityBudget;
use pgx2_table::{
    combine_row_visibility, decode_conditional_style_datalist_f12,
    decode_conditional_style_set_f12_entry, decode_custom_format_list_601,
    decode_format_datalist_f11, decode_formula_datalist_f6, decode_header_name_mgr_6366,
    decode_hidden_state_6204, decode_merge_region_map_f13, decode_table_filter_set_6220,
    decode_table_uid_map_6267, decode_tsk_format_struct, decompile_tsce_formula_archive,
    tsce_ast_op, CellDataFormat, ColumnNumericSummary, Decimal128Payload, FilterCombineMode,
    FormulaDecompileContext, MergeCellRole, MergeConflictError, MergeRegion, NativeFormatKind,
    NativeTableWireError, Uuid128, COLOR_NEGATIVE_RED_RGBA,
};
use pgx2_wire::{encode_zigzag_i64, RawMessage};

fn encode_color(r: f32, g: f32, b: f32, a: f32) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, 1);
    m.set_f32(3, r);
    m.set_f32(4, g);
    m.set_f32(5, b);
    m.set_f32(6, a);
    m.encode()
}

fn ast_node_op(op: u32) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, op as u64);
    m.encode()
}

fn ast_node_num(val: f64) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, tsce_ast_op::NUMBER as u64);
    m.set_f64(4, val);
    m.encode()
}

fn ast_node_str(s: &str) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, tsce_ast_op::STRING as u64);
    m.set_str(6, s);
    m.encode()
}

fn ast_node_fn(func_id: u32, num_args: u32) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, tsce_ast_op::FUNCTION as u64);
    m.set_varint(2, func_id as u64);
    m.set_varint(3, num_args as u64);
    m.encode()
}

fn ast_node_cell_rc(row: u32, col: u32, row_abs: bool, col_abs: bool) -> Vec<u8> {
    let mut cref = RawMessage::default();
    cref.set_varint(1, row as u64);
    cref.set_varint(2, col as u64);
    cref.set_bool(3, row_abs);
    cref.set_bool(4, col_abs);
    let mut m = RawMessage::default();
    m.set_varint(1, tsce_ast_op::CELL_REF as u64);
    m.set_bytes(11, cref.encode());
    m.encode()
}

fn ast_node_cell_uid(
    row_uid: Uuid128,
    col_uid: Uuid128,
    table_uid: Option<Uuid128>,
    row_abs: bool,
    col_abs: bool,
) -> Vec<u8> {
    let mut cref = RawMessage::default();
    cref.set_bool(3, row_abs);
    cref.set_bool(4, col_abs);
    cref.set_bytes(5, row_uid.encode_tsp_uuid());
    cref.set_bytes(6, col_uid.encode_tsp_uuid());
    if let Some(tu) = table_uid {
        cref.set_bytes(7, tu.encode_tsp_uuid());
    }
    let mut m = RawMessage::default();
    m.set_varint(1, tsce_ast_op::CELL_REF as u64);
    m.set_bytes(11, cref.encode());
    m.encode()
}

fn wrap_formula(nodes: Vec<Vec<u8>>) -> Vec<u8> {
    let mut arr = RawMessage::default();
    arr.replace_repeated_bytes(1, nodes);
    let mut f = RawMessage::default();
    f.set_bytes(1, arr.encode());
    f.encode()
}

#[test]
fn test_tsce_formula_decompiler_sum_precedence_uid_map_and_header_names() {
    let budget = SecurityBudget::strict_default();

    let sum_bytes = wrap_formula(vec![
        ast_node_cell_rc(0, 0, false, false),
        ast_node_cell_rc(9, 0, false, false),
        ast_node_op(tsce_ast_op::COLON),
        ast_node_fn(1, 1),
    ]);
    let ctx = FormulaDecompileContext::at(10, 0);
    assert_eq!(
        decompile_tsce_formula_archive(&sum_bytes, &ctx, &budget).unwrap(),
        "=SUM(A1:A10)"
    );

    let prec_bytes = wrap_formula(vec![
        ast_node_cell_rc(0, 0, false, false),
        ast_node_cell_rc(0, 1, false, false),
        ast_node_op(tsce_ast_op::ADDITION),
        ast_node_cell_rc(0, 2, true, true),
        ast_node_op(tsce_ast_op::MULTIPLICATION),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&prec_bytes, &ctx, &budget).unwrap(),
        "=(A1+B1)*$C$1"
    );

    let sub_right_bytes = wrap_formula(vec![
        ast_node_num(10.0),
        ast_node_num(2.0),
        ast_node_num(3.0),
        ast_node_op(tsce_ast_op::ADDITION),
        ast_node_op(tsce_ast_op::SUBTRACTION),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&sub_right_bytes, &ctx, &budget).unwrap(),
        "=10-(2+3)"
    );

    let if_bytes = wrap_formula(vec![
        ast_node_cell_rc(1, 1, false, false),
        ast_node_num(100.0),
        ast_node_op(tsce_ast_op::GREATER_THAN_OR_EQUAL),
        ast_node_str("Say \"OK\""),
        ast_node_str("Low"),
        ast_node_fn(8, 3),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&if_bytes, &ctx, &budget).unwrap(),
        "=IF(B2>=100, \"Say \"\"OK\"\"\", \"Low\")"
    );

    let dec128 = Decimal128Payload::from_f64_scaled(42.5).unwrap();
    let mut dec_node = RawMessage::default();
    dec_node.set_varint(1, tsce_ast_op::NUMBER as u64);
    dec_node.set_bytes(19, dec128.0.to_vec());
    let pct_bytes = wrap_formula(vec![
        dec_node.encode(),
        ast_node_op(tsce_ast_op::PERCENT),
        ast_node_op(tsce_ast_op::UNARY_MINUS),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&pct_bytes, &ctx, &budget).unwrap(),
        "=-42.5%"
    );

    let r_uid_0 = Uuid128::new(0x1111, 0x0001);
    let r_uid_4 = Uuid128::new(0x1111, 0x0005);
    let c_uid_1 = Uuid128::new(0x2222, 0x0002);
    let t_uid = Uuid128::new(0x9999, 0x0001);

    let mut re0 = RawMessage::default();
    re0.set_bytes(1, r_uid_0.encode_tsp_uuid());
    re0.set_varint(2, 1);
    let mut re4 = RawMessage::default();
    re4.set_bytes(1, r_uid_4.encode_tsp_uuid());
    re4.set_varint(2, 4);
    let mut ce1 = RawMessage::default();
    ce1.set_bytes(1, c_uid_1.encode_tsp_uuid());
    ce1.set_varint(2, 1);
    let mut uid_msg = RawMessage::default();
    uid_msg.replace_repeated_bytes(1, vec![re0.encode(), re4.encode()]);
    uid_msg.replace_repeated_bytes(2, vec![ce1.encode()]);
    let uid_map = decode_table_uid_map_6267(&uid_msg.encode(), &budget).unwrap();
    assert_eq!(uid_map.resolve_row(r_uid_0), Some(1));
    assert_eq!(uid_map.resolve_col(c_uid_1), Some(1));

    let mut tile_entry_col = RawMessage::default();
    tile_entry_col.set_str(1, "매출원가");
    tile_entry_col.set_varint(2, 1);
    tile_entry_col.set_varint(4, 1);
    let mut tile_entry_row = RawMessage::default();
    tile_entry_row.set_str(1, "Q1");
    tile_entry_row.set_varint(2, 2);
    tile_entry_row.set_varint(3, 1);
    let mut tile = RawMessage::default();
    tile.replace_repeated_bytes(3, vec![tile_entry_col.encode(), tile_entry_row.encode()]);
    let mgr_bytes = RawMessage::default().encode();
    let tile_bytes = tile.encode();
    let hdr_lookup =
        decode_header_name_mgr_6366(&mgr_bytes, &[tile_bytes.as_slice()], &budget).unwrap();

    let ctx_uid = FormulaDecompileContext::at(5, 1)
        .with_uid_map(&uid_map)
        .with_table_name(t_uid, "FY 2026");
    let cross_table_formula = wrap_formula(vec![
        ast_node_cell_uid(r_uid_0, c_uid_1, Some(t_uid), false, false),
        ast_node_cell_uid(r_uid_4, c_uid_1, None, false, false),
        ast_node_op(tsce_ast_op::ADDITION),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&cross_table_formula, &ctx_uid, &budget).unwrap(),
        "='FY 2026'::B2+B5"
    );

    let ctx_hdr = FormulaDecompileContext::at(5, 1)
        .with_uid_map(&uid_map)
        .with_header_names(&hdr_lookup, true);
    let hdr_formula = wrap_formula(vec![ast_node_cell_uid(
        r_uid_0, c_uid_1, None, false, false,
    )]);
    assert_eq!(
        decompile_tsce_formula_archive(&hdr_formula, &ctx_hdr, &budget).unwrap(),
        "=매출원가 Q1"
    );

    let mut rel_cref = RawMessage::default();
    rel_cref.set_varint(1, encode_zigzag_i64(-2));
    rel_cref.set_varint(2, encode_zigzag_i64(1));
    rel_cref.set_bool(9, true);
    let mut rel_node = RawMessage::default();
    rel_node.set_varint(1, tsce_ast_op::CELL_REF as u64);
    rel_node.set_bytes(11, rel_cref.encode());
    let rel_formula = wrap_formula(vec![rel_node.encode()]);
    assert_eq!(
        decompile_tsce_formula_archive(&rel_formula, &FormulaDecompileContext::at(5, 1), &budget)
            .unwrap(),
        "=C4"
    );

    let mut dl_entry = RawMessage::default();
    dl_entry.set_varint(1, 7);
    dl_entry.set_bytes(4, sum_bytes);
    let mut dl = RawMessage::default();
    dl.replace_repeated_bytes(3, vec![dl_entry.encode()]);
    let decoded_dl = decode_formula_datalist_f6(&dl.encode(), &ctx, &budget).unwrap();
    assert_eq!(decoded_dl.get(&7).map(|s| s.as_str()), Some("=SUM(A1:A10)"));
}

#[test]
fn test_tsk_format_struct_and_601_custom_formats() {
    let budget = SecurityBudget::strict_default();

    let cf_uid = Uuid128::new(0xCAFE, 0x0001);
    let mut cond_neg = RawMessage::default();
    cond_neg.set_f64(1, 0.0);
    cond_neg.set_varint(2, 0);
    cond_neg.set_str(3, "($#,##0.00)");
    cond_neg.set_varint(4, COLOR_NEGATIVE_RED_RGBA as u64);

    let mut cf_entry = RawMessage::default();
    cf_entry.set_bytes(1, cf_uid.encode_tsp_uuid());
    cf_entry.set_varint(2, 42);
    cf_entry.set_str(3, "Custom USD");
    cf_entry.set_varint(4, 272);
    cf_entry.set_str(5, "$#,##0.00;($#,##0.00);\"-\"");
    cf_entry.replace_repeated_bytes(7, vec![cond_neg.encode()]);

    let dt_uid = Uuid128::new(0xCAFE, 0x0002);
    let mut cf_dt = RawMessage::default();
    cf_dt.set_bytes(1, dt_uid.encode_tsp_uuid());
    cf_dt.set_str(3, "Custom Date");
    cf_dt.set_varint(4, 273);
    cf_dt.set_str(5, "dd MMM yyyy h:mm a");

    let mut cf_list_msg = RawMessage::default();
    cf_list_msg.replace_repeated_bytes(2, vec![cf_entry.encode(), cf_dt.encode()]);
    let cf_list = decode_custom_format_list_601(&cf_list_msg.encode(), &budget).unwrap();
    assert_eq!(cf_list.by_uid.len(), 2);

    let mut cur_msg = RawMessage::default();
    cur_msg.set_varint(1, 258);
    cur_msg.set_varint(2, 0);
    cur_msg.set_str(3, "KRW");
    cur_msg.set_varint(4, 3);
    cur_msg.set_bool(5, true);
    let cur_spec = decode_tsk_format_struct(&cur_msg.encode(), Some(&cf_list), &budget).unwrap();
    assert_eq!(cur_spec.kind, NativeFormatKind::Currency);
    let disp_cur = cur_spec.format_value(&CalcValue::Number(-12500.0));
    assert_eq!(disp_cur.text, "(₩12,500)");
    assert_eq!(disp_cur.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));

    let mut cust_num_msg = RawMessage::default();
    cust_num_msg.set_varint(1, 272);
    cust_num_msg.set_bytes(14, cf_uid.encode_tsp_uuid());
    let cust_spec =
        decode_tsk_format_struct(&cust_num_msg.encode(), Some(&cf_list), &budget).unwrap();
    assert_eq!(
        cust_spec.format_value(&CalcValue::Number(1234.5)).text,
        "$1,234.50"
    );
    let neg_disp = cust_spec.format_value(&CalcValue::Number(-88.25));
    assert_eq!(neg_disp.text, "($88.25)");
    assert_eq!(neg_disp.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));
    assert_eq!(cust_spec.format_value(&CalcValue::Number(0.0)).text, "-");

    let mut cust_dt_msg = RawMessage::default();
    cust_dt_msg.set_varint(1, 273);
    cust_dt_msg.set_bytes(14, dt_uid.encode_tsp_uuid());
    let dt_spec = decode_tsk_format_struct(&cust_dt_msg.encode(), Some(&cf_list), &budget).unwrap();
    let serial = ymd_to_serial_days(2026, 12, 27) + (15.5 / 24.0);
    assert_eq!(
        dt_spec.format_value(&CalcValue::DateSerial(serial)).text,
        "27 Dec 2026 3:30 PM"
    );

    let mut pct_msg = RawMessage::default();
    pct_msg.set_varint(1, 259);
    pct_msg.set_varint(2, 1);
    let mut dl_e = RawMessage::default();
    dl_e.set_varint(1, 9);
    dl_e.set_bytes(6, pct_msg.encode());
    let mut dl = RawMessage::default();
    dl.replace_repeated_bytes(3, vec![dl_e.encode()]);
    let f11 = decode_format_datalist_f11(&dl.encode(), Some(&cf_list), &budget).unwrap();
    assert_eq!(
        f11.get(&9)
            .unwrap()
            .format_value(&CalcValue::Number(0.256))
            .text,
        "25.6%"
    );
    assert!(matches!(
        f11.get(&9).unwrap().to_cell_data_format(),
        CellDataFormat::Percentage { decimals: 1, .. }
    ));
}

#[test]
fn test_merge_region_map_f13_and_conflict_validation() {
    let budget = SecurityBudget::strict_default();

    let mut origin1 = RawMessage::default();
    origin1.set_varint(1, (1u64 << 16) | 2u64);
    let mut sz1 = RawMessage::default();
    sz1.set_varint(1, 3);
    sz1.set_varint(2, 2);
    let mut rng1 = RawMessage::default();
    rng1.set_bytes(1, origin1.encode());
    rng1.set_bytes(2, sz1.encode());

    let mut mm = RawMessage::default();
    mm.replace_repeated_bytes(1, vec![rng1.encode()]);
    let decoded = decode_merge_region_map_f13(&mm.encode(), 10, 10, None, &budget).unwrap();
    assert_eq!(decoded.regions, vec![MergeRegion::new(1, 2, 2, 3)]);
    assert_eq!(
        decoded.occupancy.role_of(CellCoord::new(2, 4)),
        MergeCellRole::CoveredBy {
            origin: CellCoord::new(1, 2)
        }
    );

    let mut rng_overlap = RawMessage::default();
    rng_overlap.set_varint(1, 2);
    rng_overlap.set_varint(2, 3);
    rng_overlap.set_varint(3, 2);
    rng_overlap.set_varint(4, 2);
    let mut mm_bad = RawMessage::default();
    mm_bad.replace_repeated_bytes(1, vec![rng1.encode(), rng_overlap.encode()]);
    let err = decode_merge_region_map_f13(&mm_bad.encode(), 10, 10, None, &budget).unwrap_err();
    assert!(matches!(
        err,
        NativeTableWireError::MergeConflict(MergeConflictError::OverlappingRegion { .. })
    ));

    let err_oob = decode_merge_region_map_f13(&mm.encode(), 2, 4, None, &budget).unwrap_err();
    assert!(matches!(
        err_oob,
        NativeTableWireError::MergeConflict(MergeConflictError::OutOfBounds { .. })
    ));
}

#[test]
fn test_conditional_style_set_f12_and_evaluator() {
    let budget = SecurityBudget::strict_default();

    let mut p1 = RawMessage::default();
    p1.set_varint(1, 3);
    p1.set_f64(2, 100.0);
    let mut cs1 = RawMessage::default();
    let mut fill1 = RawMessage::default();
    fill1.set_bytes(1, encode_color(0.86, 0.99, 0.91, 1.0));
    cs1.set_bytes(1, fill1.encode());
    let mut ts1 = RawMessage::default();
    ts1.set_bytes(1, encode_color(0.08, 0.50, 0.24, 1.0));
    ts1.set_bool(3, true);
    ts1.set_bool(5, true);
    let mut r1 = RawMessage::default();
    r1.set_bytes(1, p1.encode());
    r1.set_bytes(2, cs1.encode());
    r1.set_bytes(3, ts1.encode());

    let mut p2 = RawMessage::default();
    p2.set_varint(1, 10);
    p2.set_str(4, "urgent");
    let mut cs2 = RawMessage::default();
    cs2.set_varint(2, 0xFEE2_E2FF);
    let mut r2 = RawMessage::default();
    r2.set_bytes(1, p2.encode());
    r2.set_bytes(2, cs2.encode());

    let mut p3 = RawMessage::default();
    p3.set_varint(1, 14);
    let mut cs3 = RawMessage::default();
    cs3.set_varint(2, 0xF1F5_F9FF);
    let mut r3 = RawMessage::default();
    r3.set_bytes(1, p3.encode());
    r3.set_bytes(2, cs3.encode());

    let mut set_msg = RawMessage::default();
    set_msg.replace_repeated_bytes(1, vec![r1.encode(), r2.encode(), r3.encode()]);
    let set_bytes = set_msg.encode();

    let decoded = decode_conditional_style_set_f12_entry(&set_bytes, &budget).unwrap();
    assert_eq!(decoded.rules.len(), 3);

    let sum = ColumnNumericSummary::from_column_values(&[
        CalcValue::Number(50.0),
        CalcValue::Number(150.0),
    ]);
    let hit_num = decoded
        .evaluate(&CalcValue::Number(150.0), Some(&sum))
        .unwrap();
    assert_eq!(hit_num.bold, Some(true));
    assert_eq!(hit_num.underline, Some(true));
    assert!(hit_num.bg_rgba.is_some());

    let hit_txt = decoded
        .evaluate(&CalcValue::Text("URGENT review".to_string()), None)
        .unwrap();
    assert_eq!(hit_txt.bg_rgba, Some(0xFEE2_E2FF));

    let hit_blank = decoded.evaluate(&CalcValue::Empty, None).unwrap();
    assert_eq!(hit_blank.bg_rgba, Some(0xF1F5_F9FF));

    assert!(decoded.evaluate(&CalcValue::Number(50.0), None).is_none());
    assert_eq!(decoded.to_conditional_format_rule_set().rules.len(), 3);

    let mut dl_e = RawMessage::default();
    dl_e.set_varint(1, 3);
    dl_e.set_bytes(8, set_bytes);
    let mut dl = RawMessage::default();
    dl.replace_repeated_bytes(3, vec![dl_e.encode()]);
    let map = decode_conditional_style_datalist_f12(&dl.encode(), &budget).unwrap();
    assert!(map.contains_key(&3));
}

#[test]
fn test_hidden_state_6204_and_filter_visibility_6220() {
    let budget = SecurityBudget::strict_default();

    let mut hs = RawMessage::default();
    hs.set_packed_varints(2, &[2, 5]);
    hs.set_packed_varints(3, &[6]);
    hs.set_packed_varints(4, &[1]);
    hs.set_bytes(5, vec![0b0000_1000]);
    let hidden = decode_hidden_state_6204(&hs.encode(), 10, 4, None, &budget).unwrap();
    assert!(!hidden.row_visibility.is_visible(2));
    assert!(!hidden.row_visibility.is_visible(3));
    assert!(!hidden.row_visibility.is_visible(5));
    assert!(!hidden.row_visibility.is_visible(6));
    assert!(hidden.row_visibility.is_visible(0));
    assert!(!hidden.col_visibility.is_visible(1));
    assert!(hidden.col_visibility.is_visible(0));

    let mut rule1 = RawMessage::default();
    rule1.set_varint(1, 0);
    rule1.set_varint(2, 9);
    rule1.set_str(5, "서울");

    let mut rule2 = RawMessage::default();
    rule2.set_varint(1, 1);
    rule2.set_varint(2, 4);
    rule2.set_f64(3, 200.0);

    let mut fset = RawMessage::default();
    fset.set_varint(1, 0);
    fset.set_bool(2, true);
    fset.replace_repeated_bytes(4, vec![rule1.encode(), rule2.encode()]);
    let decoded_filter = decode_table_filter_set_6220(&fset.encode(), None, &budget).unwrap();
    assert_eq!(decoded_filter.combine_mode, FilterCombineMode::AllAnd);
    assert!(decoded_filter.is_enabled);

    let rows = [
        ("지역", 0.0),
        ("서울", 300.0),
        ("부산", 400.0),
        ("서울", 150.0),
        ("서울", 250.0),
        ("대전", 500.0),
        ("서울", 210.0),
        ("광주", 100.0),
        ("서울", 220.0),
        ("합계", 0.0),
    ];
    let filter_vis = decoded_filter.evaluate_row_visibility(10, 1, 1, |r, c| {
        if c == 0 {
            CalcValue::Text(rows[r as usize].0.to_string())
        } else {
            CalcValue::Number(rows[r as usize].1)
        }
    });
    assert!(filter_vis.is_visible(0));
    assert!(filter_vis.is_visible(1));
    assert!(!filter_vis.is_visible(2));
    assert!(!filter_vis.is_visible(3));
    assert!(filter_vis.is_visible(4));
    assert!(filter_vis.is_visible(9));

    let combined = combine_row_visibility(&hidden.row_visibility, &filter_vis);
    assert!(combined.is_visible(1));
    assert!(combined.is_visible(4));
    assert!(!combined.is_visible(6));
}

#[test]
fn test_adversarial_malformed_and_overbudget_tst_inputs() {
    let budget = SecurityBudget::strict_default();

    assert!(decompile_tsce_formula_archive(
        &[0x0A, 0xFF, 0xFF],
        &FormulaDecompileContext::default(),
        &budget
    )
    .is_err());

    let underflow = wrap_formula(vec![ast_node_op(tsce_ast_op::ADDITION)]);
    assert!(matches!(
        decompile_tsce_formula_archive(&underflow, &FormulaDecompileContext::default(), &budget),
        Err(NativeTableWireError::FormulaStackUnderflow)
    ));

    let bad_op = wrap_formula(vec![ast_node_op(999)]);
    assert!(matches!(
        decompile_tsce_formula_archive(&bad_op, &FormulaDecompileContext::default(), &budget),
        Err(NativeTableWireError::UnsupportedAstToken(999))
    ));

    let tiny_depth = SecurityBudget::strict_default().with_max_formula_ast_depth(3);
    let mut deep_nodes = vec![ast_node_num(1.0)];
    for _ in 0..8 {
        deep_nodes.push(ast_node_op(tsce_ast_op::UNARY_MINUS));
    }
    let deep_formula = wrap_formula(deep_nodes);
    assert!(matches!(
        decompile_tsce_formula_archive(
            &deep_formula,
            &FormulaDecompileContext::default(),
            &tiny_depth
        ),
        Err(NativeTableWireError::FormulaDepthExceeded { .. })
    ));

    let tiny_steps = SecurityBudget::strict_default().with_max_formula_eval_steps(3);
    assert!(matches!(
        decompile_tsce_formula_archive(
            &deep_formula,
            &FormulaDecompileContext::default(),
            &tiny_steps
        ),
        Err(NativeTableWireError::Budget(_))
    ));

    let tiny_bytes = SecurityBudget::strict_default().with_max_entry_bytes(4);
    assert!(matches!(
        decode_tsk_format_struct(&[0x08; 16], None, &tiny_bytes),
        Err(NativeTableWireError::Budget(_))
    ));

    let mut zero_span = RawMessage::default();
    zero_span.set_varint(1, 0);
    zero_span.set_varint(2, 0);
    zero_span.set_varint(3, 0);
    zero_span.set_varint(4, 2);
    let mut mm_zero = RawMessage::default();
    mm_zero.replace_repeated_bytes(1, vec![zero_span.encode()]);
    assert!(matches!(
        decode_merge_region_map_f13(&mm_zero.encode(), 5, 5, None, &budget),
        Err(NativeTableWireError::MalformedPayload(
            "MergeRange.zero_span"
        ))
    ));

    let mut oversized_bits = RawMessage::default();
    oversized_bits.set_bytes(5, vec![0xFF; 512]);
    assert!(matches!(
        decode_hidden_state_6204(&oversized_bits.encode(), 8, 4, None, &budget),
        Err(NativeTableWireError::MalformedPayload(
            "HiddenState.row_bitset_oversized"
        ))
    ));

    let mut bad_cond = RawMessage::default();
    let mut bad_pred = RawMessage::default();
    bad_pred.set_varint(1, 999);
    let mut bad_rule = RawMessage::default();
    bad_rule.set_bytes(1, bad_pred.encode());
    bad_cond.replace_repeated_bytes(1, vec![bad_rule.encode()]);
    assert!(matches!(
        decode_conditional_style_set_f12_entry(&bad_cond.encode(), &budget),
        Err(NativeTableWireError::MalformedPayload(
            "ConditionalPredicate.unknown_type"
        ))
    ));
}

#[test]
fn custom_text_format_caps_pattern_length_and_output_amplification() {
    let budget = SecurityBudget::strict_default();
    let long_pat = "@".repeat(512);

    let mut fmt_msg = RawMessage::default();
    fmt_msg.set_varint(1, 274);
    fmt_msg.set_str(15, &long_pat);
    assert!(matches!(
        decode_tsk_format_struct(&fmt_msg.encode(), None, &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TSK.FormatStruct.custom_pattern_too_long"
        ))
    ));

    let mut cf_entry = RawMessage::default();
    cf_entry.set_varint(2, 1);
    cf_entry.set_varint(4, 274);
    cf_entry.set_str(5, &long_pat);
    let mut cf_list = RawMessage::default();
    cf_list.replace_repeated_bytes(2, vec![cf_entry.encode()]);
    assert!(matches!(
        decode_custom_format_list_601(&cf_list.encode(), &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TSK.CustomFormat.pattern_too_long"
        ))
    ));

    let mut small_fmt = RawMessage::default();
    small_fmt.set_varint(1, 274);
    small_fmt.set_str(15, &"@".repeat(256));
    let spec = decode_tsk_format_struct(&small_fmt.encode(), None, &budget).unwrap();
    let big_cell = CalcValue::Text("X".repeat(16_384));
    let disp = spec.format_value(&big_cell);
    assert!(
        disp.text.len() <= 4_096,
        "output length {} exceeded cap",
        disp.text.len()
    );
}

#[test]
fn formula_and_header_wire_decoders_reject_u32_max_row_and_overflow_coords() {
    let budget = SecurityBudget::strict_default();

    let mut hdr_entry = RawMessage::default();
    hdr_entry.set_str(1, "MaxRow");
    hdr_entry.set_varint(2, 2);
    hdr_entry.set_varint(3, u64::from(u32::MAX));
    let mut tile = RawMessage::default();
    tile.replace_repeated_bytes(3, vec![hdr_entry.encode()]);
    let mut mgr = RawMessage::default();
    mgr.replace_repeated_bytes(2, vec![tile.encode()]);
    assert!(matches!(
        decode_header_name_mgr_6366(&mgr.encode(), &[], &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TST.HeaderNameMgr.row_overflow"
        ))
    ));

    let mut cell_hdr = RawMessage::default();
    cell_hdr.set_str(1, "MaxCell");
    cell_hdr.set_varint(2, 0);
    cell_hdr.set_varint(3, u64::from(u32::MAX));
    cell_hdr.set_varint(4, 0);
    let mut cell_tile = RawMessage::default();
    cell_tile.replace_repeated_bytes(3, vec![cell_hdr.encode()]);
    let mut cell_mgr = RawMessage::default();
    cell_mgr.replace_repeated_bytes(2, vec![cell_tile.encode()]);
    assert!(matches!(
        decode_header_name_mgr_6366(&cell_mgr.encode(), &[], &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TST.HeaderNameMgr.row_overflow"
        ))
    ));

    let mut abs_ref = RawMessage::default();
    abs_ref.set_varint(1, u64::from(u32::MAX));
    abs_ref.set_varint(2, 0);
    let mut ref_node = RawMessage::default();
    ref_node.set_varint(1, u64::from(tsce_ast_op::CELL_REF));
    ref_node.set_bytes(11, abs_ref.encode());
    let abs_formula = wrap_formula(vec![ref_node.encode()]);
    assert!(matches!(
        decompile_tsce_formula_archive(&abs_formula, &FormulaDecompileContext::default(), &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TSCE.CellRef.row_overflow"
        ))
    ));

    let mut rel_ref = RawMessage::default();
    rel_ref.set_varint(1, encode_zigzag_i64(10));
    rel_ref.set_varint(2, encode_zigzag_i64(0));
    rel_ref.set_bool(9, true);
    let mut rel_node = RawMessage::default();
    rel_node.set_varint(1, u64::from(tsce_ast_op::CELL_REF));
    rel_node.set_bytes(11, rel_ref.encode());
    let rel_formula = wrap_formula(vec![rel_node.encode()]);
    let mut ctx = FormulaDecompileContext::default();
    ctx.origin_row = u32::MAX;
    assert!(matches!(
        decompile_tsce_formula_archive(&rel_formula, &ctx, &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TSCE.CellRef.row_out_of_range"
        ))
    ));

    let mut huge_list = RawMessage::default();
    huge_list.set_varint(1, u64::from(tsce_ast_op::LIST));
    huge_list.set_varint(3, u64::from(u32::MAX) + 1);
    let list_formula = wrap_formula(vec![huge_list.encode()]);
    assert!(matches!(
        decompile_tsce_formula_archive(&list_formula, &FormulaDecompileContext::default(), &budget),
        Err(NativeTableWireError::FormulaStackUnderflow)
    ));
}
