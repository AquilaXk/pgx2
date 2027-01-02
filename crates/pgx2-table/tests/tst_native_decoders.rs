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
    cf_entry.set_varint(4, 270);
    cf_entry.set_str(5, "$#,##0.00;($#,##0.00);\"-\"");
    cf_entry.replace_repeated_bytes(7, vec![cond_neg.encode()]);

    let dt_uid = Uuid128::new(0xCAFE, 0x0002);
    let mut cf_dt = RawMessage::default();
    cf_dt.set_bytes(1, dt_uid.encode_tsp_uuid());
    cf_dt.set_str(3, "Custom Date");
    cf_dt.set_varint(4, 272);
    cf_dt.set_str(5, "dd MMM yyyy h:mm a");

    let mut cf_list_msg = RawMessage::default();
    cf_list_msg.replace_repeated_bytes(2, vec![cf_entry.encode(), cf_dt.encode()]);
    let cf_list = decode_custom_format_list_601(&cf_list_msg.encode(), &budget).unwrap();
    assert_eq!(cf_list.by_uid.len(), 2);

    let mut cur_msg = RawMessage::default();
    cur_msg.set_varint(1, 257);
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
    cust_num_msg.set_varint(1, 270);
    cust_num_msg.set_bytes(40, cf_uid.encode_tsp_uuid());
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
    cust_dt_msg.set_varint(1, 272);
    cust_dt_msg.set_bytes(40, dt_uid.encode_tsp_uuid());
    let dt_spec = decode_tsk_format_struct(&cust_dt_msg.encode(), Some(&cf_list), &budget).unwrap();
    let serial = ymd_to_serial_days(2026, 12, 27) + (15.5 / 24.0);
    assert_eq!(
        dt_spec.format_value(&CalcValue::DateSerial(serial)).text,
        "27 Dec 2026 3:30 PM"
    );

    let mut pct_msg = RawMessage::default();
    pct_msg.set_varint(1, 258);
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
    fmt_msg.set_varint(1, 271);
    fmt_msg.set_str(19, &long_pat);
    assert!(matches!(
        decode_tsk_format_struct(&fmt_msg.encode(), None, &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TSK.FormatStruct.custom_pattern_too_long"
        ))
    ));

    let mut cf_entry = RawMessage::default();
    cf_entry.set_varint(2, 1);
    cf_entry.set_varint(4, 271);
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
    small_fmt.set_varint(1, 271);
    small_fmt.set_str(19, &"@".repeat(256));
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

#[test]
fn tsce_formula_all_opcodes_functions_uid_variants_and_errors() {
    use pgx2_table::tsce_function_name;

    let budget = SecurityBudget::strict_default();
    let ctx = FormulaDecompileContext::at(2, 2);

    assert_eq!(tsce_function_name(0), None);
    assert_eq!(tsce_function_name(101), None);
    for id in 1..=100u32 {
        let name = tsce_function_name(id).expect("known TSCE function 1..=100");
        assert!(!name.is_empty());
    }

    let bin_cases = [
        (tsce_ast_op::EQUAL_TO, "=1=2"),
        (tsce_ast_op::NOT_EQUAL_TO, "=1<>2"),
        (tsce_ast_op::LESS_THAN, "=1<2"),
        (tsce_ast_op::LESS_THAN_OR_EQUAL, "=1<=2"),
        (tsce_ast_op::GREATER_THAN, "=1>2"),
        (tsce_ast_op::GREATER_THAN_OR_EQUAL, "=1>=2"),
        (tsce_ast_op::CONCATENATION, "=1&2"),
        (tsce_ast_op::ADDITION, "=1+2"),
        (tsce_ast_op::SUBTRACTION, "=1-2"),
        (tsce_ast_op::MULTIPLICATION, "=1*2"),
        (tsce_ast_op::DIVISION, "=1/2"),
        (tsce_ast_op::POWER, "=1^2"),
    ];
    for (op, expected) in bin_cases {
        let f = wrap_formula(vec![ast_node_num(1.0), ast_node_num(2.0), ast_node_op(op)]);
        assert_eq!(
            decompile_tsce_formula_archive(&f, &ctx, &budget).unwrap(),
            expected
        );
    }

    let power_left = wrap_formula(vec![
        ast_node_num(2.0),
        ast_node_num(3.0),
        ast_node_op(tsce_ast_op::POWER),
        ast_node_num(4.0),
        ast_node_op(tsce_ast_op::POWER),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&power_left, &ctx, &budget).unwrap(),
        "=(2^3)^4"
    );

    let unary_paren_thunk = wrap_formula(vec![
        ast_node_op(tsce_ast_op::BEGIN_THUNK),
        ast_node_num(5.0),
        ast_node_op(tsce_ast_op::UNARY_PLUS),
        ast_node_op(tsce_ast_op::PARENTHESIS),
        ast_node_op(tsce_ast_op::END_THUNK),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&unary_paren_thunk, &ctx, &budget).unwrap(),
        "=(+5)"
    );

    let mut list_node = RawMessage::default();
    list_node.set_varint(1, tsce_ast_op::LIST as u64);
    list_node.set_varint(3, 2);
    let list_f = wrap_formula(vec![
        ast_node_num(1.0),
        ast_node_num(2.0),
        list_node.encode(),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&list_f, &ctx, &budget).unwrap(),
        "=1, 2"
    );

    let mut custom_fn = RawMessage::default();
    custom_fn.set_varint(1, tsce_ast_op::FUNCTION as u64);
    custom_fn.set_varint(2, 999);
    custom_fn.set_varint(3, 1);
    custom_fn.set_str(10, "myfunc");
    let custom_fn_f = wrap_formula(vec![
        ast_node_op(tsce_ast_op::EMPTY_ARG),
        custom_fn.encode(),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&custom_fn_f, &ctx, &budget).unwrap(),
        "=MYFUNC()"
    );

    let unknown_fn_f = wrap_formula(vec![ast_node_fn(999, 0)]);
    assert_eq!(
        decompile_tsce_formula_archive(&unknown_fn_f, &ctx, &budget).unwrap(),
        "=FN_999()"
    );

    let mut n_f32 = RawMessage::default();
    n_f32.set_varint(1, tsce_ast_op::NUMBER as u64);
    n_f32.set_f32(4, 3.5);
    let mut n_var = RawMessage::default();
    n_var.set_varint(1, tsce_ast_op::NUMBER as u64);
    n_var.set_varint(4, encode_zigzag_i64(-7));
    let mut n_def = RawMessage::default();
    n_def.set_varint(1, tsce_ast_op::NUMBER as u64);
    let mut b_true = RawMessage::default();
    b_true.set_varint(1, tsce_ast_op::BOOLEAN as u64);
    b_true.set_bool(5, true);
    let mut b_false = RawMessage::default();
    b_false.set_varint(1, tsce_ast_op::BOOLEAN as u64);
    b_false.set_bool(5, false);
    let mut dt_node = RawMessage::default();
    dt_node.set_varint(1, tsce_ast_op::DATE as u64);
    dt_node.set_f64(7, 86400.0 * 365.0);
    let mut dur_node = RawMessage::default();
    dur_node.set_varint(1, tsce_ast_op::DURATION as u64);
    dur_node.set_f64(8, 90.0);

    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![n_f32.encode()]), &ctx, &budget).unwrap(),
        "=3.5"
    );
    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![n_var.encode()]), &ctx, &budget).unwrap(),
        "=-7"
    );
    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![n_def.encode()]), &ctx, &budget).unwrap(),
        "=0"
    );
    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![b_true.encode()]), &ctx, &budget)
            .unwrap(),
        "=TRUE"
    );
    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![b_false.encode()]), &ctx, &budget)
            .unwrap(),
        "=FALSE"
    );
    assert!(
        decompile_tsce_formula_archive(&wrap_formula(vec![dt_node.encode()]), &ctx, &budget)
            .unwrap()
            .starts_with("=DATE(")
    );
    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![dur_node.encode()]), &ctx, &budget)
            .unwrap(),
        "=DURATION(0, 0, 0, 0, 90)"
    );

    let mut arr_node = RawMessage::default();
    arr_node.set_varint(1, tsce_ast_op::ARRAY as u64);
    arr_node.set_varint(3, 2);
    arr_node.set_varint(9, 2);
    let arr_f = wrap_formula(vec![
        ast_node_num(1.0),
        ast_node_num(2.0),
        ast_node_num(3.0),
        ast_node_num(4.0),
        arr_node.encode(),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&arr_f, &ctx, &budget).unwrap(),
        "={1,2;3,4}"
    );

    let range_ops_f = wrap_formula(vec![
        ast_node_cell_rc(0, 0, false, false),
        ast_node_cell_rc(1, 1, false, false),
        ast_node_op(tsce_ast_op::INTERSECT),
        ast_node_cell_rc(2, 2, false, false),
        ast_node_op(tsce_ast_op::UNION),
    ]);
    assert_eq!(
        decompile_tsce_formula_archive(&range_ops_f, &ctx, &budget).unwrap(),
        "=(A1 B2,C3)"
    );

    let mut inline_tbl_cref = RawMessage::default();
    inline_tbl_cref.set_varint(1, 0);
    inline_tbl_cref.set_varint(2, 0);
    inline_tbl_cref.set_str(8, "Q1 Sales");
    let mut inline_tbl_node = RawMessage::default();
    inline_tbl_node.set_varint(1, tsce_ast_op::CELL_REF as u64);
    inline_tbl_node.set_bytes(11, inline_tbl_cref.encode());
    assert_eq!(
        decompile_tsce_formula_archive(
            &wrap_formula(vec![inline_tbl_node.encode()]),
            &ctx,
            &budget
        )
        .unwrap(),
        "='Q1 Sales'::A1"
    );

    let mut hdr_ref = RawMessage::default();
    hdr_ref.set_varint(1, tsce_ast_op::HEADER_NAME_REF as u64);
    hdr_ref.set_str(6, "Rev + Tax");
    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![hdr_ref.encode()]), &ctx, &budget)
            .unwrap(),
        "='Rev + Tax'"
    );

    let mut err_str = RawMessage::default();
    err_str.set_varint(1, tsce_ast_op::ERROR as u64);
    err_str.set_str(6, "#CUSTOM!");
    assert_eq!(
        decompile_tsce_formula_archive(&wrap_formula(vec![err_str.encode()]), &ctx, &budget)
            .unwrap(),
        "=#CUSTOM!"
    );
    for (code, expected) in [
        (1u64, "=#DIV/0!"),
        (2, "=#VALUE!"),
        (3, "=#REF!"),
        (4, "=#NAME?"),
        (5, "=#NUM!"),
        (6, "=#N/A"),
        (99, "=#ERROR!"),
    ] {
        let mut en = RawMessage::default();
        en.set_varint(1, tsce_ast_op::ERROR as u64);
        en.set_varint(2, code);
        assert_eq!(
            decompile_tsce_formula_archive(&wrap_formula(vec![en.encode()]), &ctx, &budget)
                .unwrap(),
            expected
        );
    }

    let mut bad_dec = RawMessage::default();
    bad_dec.set_varint(1, tsce_ast_op::NUMBER as u64);
    bad_dec.set_bytes(19, vec![1, 2, 3]);
    assert!(
        decompile_tsce_formula_archive(&wrap_formula(vec![bad_dec.encode()]), &ctx, &budget)
            .is_err()
    );

    let mut nan_num = RawMessage::default();
    nan_num.set_varint(1, tsce_ast_op::NUMBER as u64);
    nan_num.set_f64(4, f64::NAN);
    assert!(
        decompile_tsce_formula_archive(&wrap_formula(vec![nan_num.encode()]), &ctx, &budget)
            .is_err()
    );

    let mut nan_dt = RawMessage::default();
    nan_dt.set_varint(1, tsce_ast_op::DATE as u64);
    nan_dt.set_f64(7, f64::INFINITY);
    assert!(
        decompile_tsce_formula_archive(&wrap_formula(vec![nan_dt.encode()]), &ctx, &budget)
            .is_err()
    );

    let mut nan_dur = RawMessage::default();
    nan_dur.set_varint(1, tsce_ast_op::DURATION as u64);
    nan_dur.set_f64(8, f64::NAN);
    assert!(
        decompile_tsce_formula_archive(&wrap_formula(vec![nan_dur.encode()]), &ctx, &budget)
            .is_err()
    );

    let mut empty_hdr = RawMessage::default();
    empty_hdr.set_varint(1, tsce_ast_op::HEADER_NAME_REF as u64);
    assert!(
        decompile_tsce_formula_archive(&wrap_formula(vec![empty_hdr.encode()]), &ctx, &budget)
            .is_err()
    );

    let residual = wrap_formula(vec![ast_node_num(1.0), ast_node_num(2.0)]);
    assert!(decompile_tsce_formula_archive(&residual, &ctx, &budget).is_err());

    let uid_ref_no_map = wrap_formula(vec![ast_node_cell_uid(
        Uuid128::new(1, 2),
        Uuid128::new(3, 4),
        None,
        false,
        false,
    )]);
    assert!(matches!(
        decompile_tsce_formula_archive(&uid_ref_no_map, &ctx, &budget),
        Err(NativeTableWireError::UnresolvedUid { .. })
    ));

    let mut r_var = RawMessage::default();
    r_var.set_varint(1, 0xAAAA);
    r_var.set_varint(2, 0xBBBB);
    r_var.set_varint(3, 4);
    let mut c_var = RawMessage::default();
    c_var.set_varint(1, 0xCCCC);
    c_var.set_varint(2, 0xDDDD);
    c_var.set_varint(3, 2);
    let mut uid_msg = RawMessage::default();
    uid_msg.replace_repeated_bytes(1, vec![r_var.encode()]);
    uid_msg.replace_repeated_bytes(2, vec![c_var.encode()]);
    let uid_map = decode_table_uid_map_6267(&uid_msg.encode(), &budget).unwrap();
    assert_eq!(uid_map.resolve_row(Uuid128::new(0xBBBB, 0xAAAA)), Some(4));
    assert_eq!(uid_map.resolve_col(Uuid128::new(0xDDDD, 0xCCCC)), Some(2));

    let mut bad_uid_msg = RawMessage::default();
    bad_uid_msg.replace_repeated_bytes(1, vec![RawMessage::default().encode()]);
    assert!(decode_table_uid_map_6267(&bad_uid_msg.encode(), &budget).is_err());

    let mut kv_tile = RawMessage::default();
    kv_tile.set_str(1, "TotalSales");
    kv_tile.set_str(2, "B2:B10");
    let mut cell_entry = RawMessage::default();
    cell_entry.set_str(1, "Net");
    cell_entry.set_varint(2, 0);
    cell_entry.set_varint(3, 2);
    cell_entry.set_varint(4, 3);
    cell_entry.set_str(5, "D3");
    let mut tile2 = RawMessage::default();
    tile2.replace_repeated_bytes(3, vec![cell_entry.encode()]);
    let mut mgr = RawMessage::default();
    mgr.replace_repeated_bytes(2, vec![kv_tile.encode(), tile2.encode()]);
    let lookup = decode_header_name_mgr_6366(&mgr.encode(), &[], &budget).unwrap();
    assert_eq!(lookup.resolve_name("TotalSales"), Some("B2:B10"));
    assert_eq!(lookup.resolve_name("Net"), Some("D3"));
    assert_eq!(lookup.name_to_coord.get("Net"), Some(&CellCoord::new(2, 3)));

    let mut dl_raw = RawMessage::default();
    dl_raw.set_varint(1, 2);
    dl_raw.set_str(3, "=A1+1");
    let mut dl = RawMessage::default();
    dl.replace_repeated_bytes(3, vec![dl_raw.encode()]);
    let f6 = decode_formula_datalist_f6(&dl.encode(), &ctx, &budget).unwrap();
    assert_eq!(f6.get(&2).map(String::as_str), Some("=A1+1"));
}

#[test]
fn tsk_format_all_kinds_currencies_fractions_dates_durations_and_custom_conditions() {
    use pgx2_calc::CalcError;
    use pgx2_table::currency_code_to_symbol;

    let budget = SecurityBudget::strict_default();

    for (code, expected) in [
        (0u32, NativeFormatKind::Automatic),
        (1, NativeFormatKind::Number),
        (2, NativeFormatKind::Currency),
        (3, NativeFormatKind::Percentage),
        (4, NativeFormatKind::Scientific),
        (5, NativeFormatKind::DateTime),
        (6, NativeFormatKind::Duration),
        (7, NativeFormatKind::Text),
        (8, NativeFormatKind::Base),
        (9, NativeFormatKind::Fraction),
        (10, NativeFormatKind::Checkbox),
        (11, NativeFormatKind::StarRating),
        (12, NativeFormatKind::CustomNumber),
        (13, NativeFormatKind::CustomDateTime),
        (14, NativeFormatKind::CustomText),
        (999, NativeFormatKind::Automatic),
    ] {
        assert_eq!(NativeFormatKind::from_wire_code(code), expected);
    }

    for (code, sym) in [
        ("USD", "$"),
        ("KRW", "₩"),
        ("EUR", "€"),
        ("JPY", "¥"),
        ("CNY", "¥"),
        ("GBP", "£"),
        ("CHF", "CHF "),
        ("CAD", "CA$"),
        ("AUD", "A$"),
        ("", "$"),
        ("BRL", "BRL"),
    ] {
        assert_eq!(currency_code_to_symbol(code), sym);
    }

    let make_fmt = |kind: u64, cfg: &dyn Fn(&mut RawMessage)| {
        let mut m = RawMessage::default();
        m.set_varint(1, kind);
        cfg(&mut m);
        decode_tsk_format_struct(&m.encode(), None, &budget).unwrap()
    };

    for neg_style in 0..=3u64 {
        let spec = make_fmt(256, &|m| {
            m.set_varint(2, 2);
            m.set_varint(4, neg_style);
            m.set_bool(5, true);
        });
        assert!(!spec
            .format_value(&CalcValue::Number(-1234.5))
            .text
            .is_empty());
    }

    let acct = make_fmt(257, &|m| {
        m.set_str(3, "EUR");
        m.set_bool(6, true);
    });
    assert!(matches!(
        acct.to_cell_data_format(),
        CellDataFormat::Accounting { .. }
    ));
    assert!(acct
        .format_value(&CalcValue::Error(CalcError::DivZero))
        .override_fg_rgba
        .is_some());

    let sci = make_fmt(259, &|m| m.set_varint(2, 3));
    assert!(sci
        .format_value(&CalcValue::Number(12345.0))
        .text
        .contains('E'));

    let txt = make_fmt(260, &|_| {});
    assert_eq!(
        txt.format_value(&CalcValue::Text("raw".to_string())).text,
        "raw"
    );

    let base = make_fmt(269, &|m| {
        m.set_varint(8, 16);
        m.set_varint(9, 4);
    });
    assert_eq!(base.format_value(&CalcValue::Number(255.0)).text, "00FF");

    for acc in [1u64, 2, 3, 4, 5, 6, 7, 8, 9, 32, 0] {
        let frac = make_fmt(262, &|m| m.set_varint(11, acc));
        assert!(!frac.format_value(&CalcValue::Number(0.5)).text.is_empty());
    }

    let chk = make_fmt(263, &|_| {});
    assert!(!chk.format_value(&CalcValue::Bool(true)).text.is_empty());
    let star = make_fmt(267, &|_| {});
    assert!(!star.format_value(&CalcValue::Number(4.0)).text.is_empty());

    let serial = ymd_to_serial_days(2026, 7, 5) + (9.0 + 4.0 / 60.0 + 5.0 / 3600.0) / 24.0;
    for pat in [
        "yyyy년 M월 d일",
        "HH:mm:ss",
        "HH:mm",
        "yyyy-MM-dd HH:mm:ss",
        "MM/dd/yyyy",
        "yyyy/MM/dd",
        "yyyy-MM-dd",
        "'Date:' yy MMMM MMM MM M dd d HH H hh h mm m ss s a",
    ] {
        let dt = make_fmt(261, &|m| m.set_str(14, pat));
        let _ = dt.to_cell_data_format();
        assert!(!dt
            .format_value(&CalcValue::DateSerial(serial))
            .text
            .is_empty());
        assert_eq!(
            dt.format_value(&CalcValue::Text("not-a-date".to_string()))
                .text,
            "not-a-date"
        );
    }

    for (style, largest, smallest) in [(1u64, 8, 1), (0, 4, 2), (0, 16, 1), (0, 8, 1)] {
        let dur = make_fmt(268, &|m| {
            m.set_varint(7, style);
            m.set_varint(15, largest);
            m.set_varint(16, smallest);
        });
        assert!(!dur
            .format_value(&CalcValue::DurationSec(3661.0))
            .text
            .is_empty());
    }

    let mut conds = Vec::new();
    for (op, thresh, pat) in [
        (0u64, -10.0, "[Red]000.0#"),
        (1, 0.0, "[RED]\"ZERO\""),
        (4, 5.0, "0.0%"),
        (3, 100.0, "#,##0.##\" pts\""),
        (2, 50.0, "#,##0.0"),
        (5, 42.0, "0.00"),
    ] {
        let mut cm = RawMessage::default();
        cm.set_f64(1, thresh);
        cm.set_varint(2, op);
        cm.set_str(3, pat);
        cm.set_varint(4, COLOR_NEGATIVE_RED_RGBA as u64);
        conds.push(cm.encode());
    }
    let mut cf_entry = RawMessage::default();
    cf_entry.set_varint(2, 77);
    cf_entry.set_str(3, "MultiCond");
    cf_entry.set_varint(4, 270);
    cf_entry.set_str(5, "0.0");
    cf_entry.set_f64(6, 1.0);
    cf_entry.replace_repeated_bytes(7, conds);
    let mut cf_list_msg = RawMessage::default();
    cf_list_msg.replace_repeated_bytes(2, vec![cf_entry.encode()]);
    let cf_list = decode_custom_format_list_601(&cf_list_msg.encode(), &budget).unwrap();

    let mut ref_by_key = RawMessage::default();
    ref_by_key.set_varint(1, 270);
    ref_by_key.set_varint(18, 77);
    let key_spec = decode_tsk_format_struct(&ref_by_key.encode(), Some(&cf_list), &budget).unwrap();
    assert_eq!(
        key_spec.format_value(&CalcValue::Number(-12.5)).text,
        "-012.5"
    );
    assert_eq!(key_spec.format_value(&CalcValue::Number(0.0)).text, "ZERO");
    assert_eq!(
        key_spec.format_value(&CalcValue::Number(5.0)).text,
        "500.0%"
    );
    assert_eq!(
        key_spec.format_value(&CalcValue::Number(120.25)).text,
        "120.25 pts"
    );
    assert_eq!(key_spec.format_value(&CalcValue::Number(60.0)).text, "60.0");
    assert_eq!(
        key_spec.format_value(&CalcValue::Number(10.0)).text,
        "10.00"
    );
    assert_eq!(key_spec.format_value(&CalcValue::Number(42.0)).text, "42.0");

    let custom_txt_prefix = make_fmt(271, &|m| m.set_str(19, "ID-"));
    assert_eq!(
        custom_txt_prefix
            .format_value(&CalcValue::Text("42".to_string()))
            .text,
        "ID-42"
    );
    let custom_txt_at = make_fmt(271, &|m| m.set_str(19, "[@]"));
    assert_eq!(
        custom_txt_at
            .format_value(&CalcValue::Text("ok".to_string()))
            .text,
        "[ok]"
    );
    let custom_txt_empty = make_fmt(271, &|_| {});
    assert_eq!(
        custom_txt_empty
            .format_value(&CalcValue::Text("plain".to_string()))
            .text,
        "plain"
    );
}

#[test]
fn hidden_state_6204_uid_col_bitsets_and_filter_6220_all_predicates() {
    use pgx2_table::TableUidMap;

    let budget = SecurityBudget::strict_default();
    let r_uid_u = Uuid128::new(0x10, 1);
    let r_uid_f = Uuid128::new(0x10, 2);
    let c_uid = Uuid128::new(0x20, 1);
    let mut umap = TableUidMap::default();
    umap.insert_row(r_uid_u, 1);
    umap.insert_row(r_uid_f, 2);
    umap.insert_col(c_uid, 0);

    let mut e_ru = RawMessage::default();
    e_ru.set_bytes(1, r_uid_u.encode_tsp_uuid());
    e_ru.set_bool(2, false);
    e_ru.set_varint(3, 1);
    let mut e_rf = RawMessage::default();
    e_rf.set_bytes(1, r_uid_f.encode_tsp_uuid());
    e_rf.set_bool(2, false);
    e_rf.set_varint(3, 2);
    let mut e_c = RawMessage::default();
    e_c.set_bytes(1, c_uid.encode_tsp_uuid());
    e_c.set_bool(2, true);
    e_c.set_varint(3, 1);
    let mut e_zero = RawMessage::default();
    e_zero.set_bytes(1, r_uid_u.encode_tsp_uuid());
    e_zero.set_varint(3, 0);

    let mut hs = RawMessage::default();
    hs.set_bytes(6, vec![0b0000_0010]);
    hs.replace_repeated_bytes(
        7,
        vec![e_ru.encode(), e_rf.encode(), e_c.encode(), e_zero.encode()],
    );
    let hidden = decode_hidden_state_6204(&hs.encode(), 5, 4, Some(&umap), &budget).unwrap();
    assert!(!hidden.row_visibility.is_visible(1));
    assert!(!hidden.row_visibility.is_visible(2));
    assert!(!hidden.col_visibility.is_visible(0));
    assert!(!hidden.col_visibility.is_visible(1));
    assert!(hidden.user_hidden_rows.contains(&1));
    assert!(hidden.filter_hidden_rows.contains(&2));
    assert!(decode_hidden_state_6204(&hs.encode(), 5, 4, None, &budget).is_err());

    let mut big_col_bits = RawMessage::default();
    big_col_bits.set_bytes(6, vec![0xFF; 512]);
    assert!(decode_hidden_state_6204(&big_col_bits.encode(), 4, 4, None, &budget).is_err());

    let vals = [
        CalcValue::Number(10.0),
        CalcValue::Number(25.0),
        CalcValue::Text("Hello World".to_string()),
        CalcValue::Empty,
        CalcValue::Text("   ".to_string()),
    ];

    let eval_single = |pred: u64, n1: f64, n2: f64, txt: &str, negated: bool, use_uid: bool| {
        let mut r = RawMessage::default();
        if use_uid {
            r.set_bytes(7, c_uid.encode_tsp_uuid());
        } else {
            r.set_varint(1, 0);
        }
        r.set_varint(2, pred);
        r.set_f64(3, n1);
        r.set_f64(4, n2);
        r.set_str(5, txt);
        r.set_bool(6, negated);
        let mut fs = RawMessage::default();
        fs.set_varint(1, 1);
        fs.set_bool(2, true);
        fs.replace_repeated_bytes(4, vec![r.encode()]);
        let decoded = decode_table_filter_set_6220(&fs.encode(), Some(&umap), &budget).unwrap();
        assert_eq!(decoded.combine_mode, FilterCombineMode::AnyOr);
        decoded
            .evaluate_row_visibility(vals.len() as u32, 0, 0, |row, _| vals[row as usize].clone())
    };

    assert!(eval_single(1, 10.0, 0.0, "", false, true).is_visible(0));
    assert!(eval_single(2, 10.0, 0.0, "", false, false).is_visible(1));
    assert!(eval_single(3, 15.0, 0.0, "", false, false).is_visible(1));
    assert!(eval_single(4, 10.0, 0.0, "", false, false).is_visible(0));
    assert!(eval_single(5, 20.0, 0.0, "", false, false).is_visible(0));
    assert!(eval_single(6, 10.0, 0.0, "", false, false).is_visible(0));
    assert!(eval_single(7, 30.0, 20.0, "", false, false).is_visible(1));
    assert!(eval_single(8, 0.0, 0.0, "hello world", false, false).is_visible(2));
    assert!(eval_single(9, 0.0, 0.0, "world", false, false).is_visible(2));
    assert!(!eval_single(10, 0.0, 0.0, "world", false, false).is_visible(2));
    assert!(eval_single(11, 0.0, 0.0, "hello", false, false).is_visible(2));
    assert!(eval_single(12, 0.0, 0.0, "world", false, false).is_visible(2));
    let blank_vis = eval_single(13, 0.0, 0.0, "", false, false);
    assert!(blank_vis.is_visible(3) && blank_vis.is_visible(4) && !blank_vis.is_visible(0));
    let nonblank_vis = eval_single(14, 0.0, 0.0, "", false, false);
    assert!(
        nonblank_vis.is_visible(0) && nonblank_vis.is_visible(2) && !nonblank_vis.is_visible(3)
    );
    assert!(!eval_single(1, 10.0, 0.0, "", true, false).is_visible(0));

    let mut disabled = RawMessage::default();
    disabled.set_bool(2, false);
    let dis_set = decode_table_filter_set_6220(&disabled.encode(), None, &budget).unwrap();
    assert!(dis_set
        .evaluate_row_visibility(3, 0, 0, |_, _| CalcValue::Empty)
        .is_visible(1));

    let mut bad_pred = RawMessage::default();
    bad_pred.set_varint(2, 99);
    let mut bad_fs = RawMessage::default();
    bad_fs.replace_repeated_bytes(4, vec![bad_pred.encode()]);
    assert!(decode_table_filter_set_6220(&bad_fs.encode(), None, &budget).is_err());
}

#[test]
fn bnc_currency_type_10_and_empty_cell_formatting_are_clean() {
    use pgx2_table::{BncCellKind, CellDataFormat, NegativeNumberStyle};

    assert_eq!(BncCellKind::from_byte(10), BncCellKind::Number);

    let curr = CellDataFormat::Currency {
        symbol: "$".to_string(),
        decimals: 2,
        thousands_sep: true,
        neg_style: NegativeNumberStyle::MinusSign,
    };
    assert_eq!(curr.format_value(&CalcValue::Empty).text, "");
    assert_eq!(curr.format_value(&CalcValue::Number(145.0)).text, "$145.00");

    let pct = CellDataFormat::Percentage {
        decimals: 253,
        thousands_sep: false,
    };
    assert_eq!(pct.format_value(&CalcValue::Empty).text, "");
    assert_eq!(pct.format_value(&CalcValue::Number(0.085)).text, "8.5%");
    assert_eq!(pct.format_value(&CalcValue::Number(0.10)).text, "10%");
}

#[test]
fn p0_4_native_bnc_v5_flags_and_wide_offsets_with_fail_closed_bounds() {
    use pgx2_table::{
        resolve_tile_row_byte_offset, BncEncodedRow, BncV5Cursor, BNC_EMPTY_SLOT_SENTINEL,
        BNC_FLAG_DECIMAL128, BNC_FLAG_STYLE_KEY, BNC_NATIVE_FLAG_BOOL_FORMAT,
        BNC_NATIVE_FLAG_COMMENT, BNC_NATIVE_FLAG_COND_RULE_STYLE, BNC_NATIVE_FLAG_COND_STYLE,
        BNC_NATIVE_FLAG_CONTROL, BNC_NATIVE_FLAG_FORMULA, BNC_NATIVE_FLAG_FORMULA_ERROR,
        BNC_NATIVE_FLAG_SUGGEST, BNC_NATIVE_FLAG_TEXT_STYLE, BNC_V5_MAGIC_VERSION,
    };
    use std::collections::BTreeMap;

    let d128 = Decimal128Payload::from_f64_scaled(123.45).unwrap();
    let native_flags = BNC_FLAG_DECIMAL128
        | BNC_FLAG_STYLE_KEY
        | BNC_NATIVE_FLAG_TEXT_STYLE
        | BNC_NATIVE_FLAG_COND_STYLE
        | BNC_NATIVE_FLAG_COND_RULE_STYLE
        | BNC_NATIVE_FLAG_FORMULA
        | BNC_NATIVE_FLAG_CONTROL
        | BNC_NATIVE_FLAG_FORMULA_ERROR
        | BNC_NATIVE_FLAG_SUGGEST
        | BNC_NATIVE_FLAG_BOOL_FORMAT
        | BNC_NATIVE_FLAG_COMMENT;

    let mut cell_buf = Vec::new();
    cell_buf.push(BNC_V5_MAGIC_VERSION);
    cell_buf.push(6);
    cell_buf.extend_from_slice(&0u16.to_le_bytes());
    cell_buf.extend_from_slice(&0u16.to_le_bytes());
    cell_buf.extend_from_slice(&0u16.to_le_bytes());
    cell_buf.extend_from_slice(&native_flags.to_le_bytes());
    cell_buf.extend_from_slice(&d128.0);
    for key in [11u32, 22, 33, 44, 55, 66, 77, 88, 99, 111] {
        cell_buf.extend_from_slice(&key.to_le_bytes());
    }

    let cur = BncV5Cursor::open(&cell_buf, 0).unwrap();
    let rec = cur.decode_record(false, &BTreeMap::new(), &BTreeMap::new());
    assert_eq!(rec.style_key, Some(11));
    assert_eq!(rec.text_style_key, Some(22));
    assert_eq!(rec.cond_rule_key, Some(33));
    assert_eq!(rec.cond_rule_style_key, Some(44));
    assert_eq!(rec.formula_key, Some(55));
    assert_eq!(rec.control_key, Some(66));
    assert_eq!(rec.formula_error_key, Some(77));
    assert_eq!(rec.suggest_key, Some(88));
    assert_eq!(rec.format_key, Some(99));
    assert_eq!(rec.comment_key, Some(111));
    assert_eq!(rec.border_key, None);

    let mut wide_storage = vec![0u8; 256];
    wide_storage.extend_from_slice(&cell_buf);
    let mut wide_offsets = Vec::new();
    wide_offsets.extend_from_slice(&BNC_EMPTY_SLOT_SENTINEL.to_le_bytes());
    wide_offsets.extend_from_slice(&64u16.to_le_bytes());
    let mut row_msg = RawMessage::default();
    row_msg.set_varint(1, 3);
    row_msg.set_varint(2, 1);
    row_msg.set_bytes(6, wide_storage);
    row_msg.set_bytes(7, wide_offsets);
    row_msg.set_bool(8, true);

    let decoded_row = BncEncodedRow::from_wire_row_bytes(&row_msg.encode()).unwrap();
    assert!(decoded_row.has_wide_offsets);
    assert!(decoded_row.cursor_at_col(0).is_none());
    let c1 = decoded_row.cursor_at_col(1).unwrap();
    let r1 = c1.decode_record(false, &BTreeMap::new(), &BTreeMap::new());
    assert_eq!(r1.formula_key, Some(55));
    assert_eq!(r1.text_style_key, Some(22));

    assert!(resolve_tile_row_byte_offset(0xFFFE, true, 128).is_err());
    let mut oob_row = RawMessage::default();
    oob_row.set_varint(1, 0);
    oob_row.set_bytes(6, vec![5u8; 32]);
    oob_row.set_bytes(7, 100u16.to_le_bytes().to_vec());
    oob_row.set_bool(8, true);
    assert!(BncEncodedRow::from_wire_row_bytes(&oob_row.encode()).is_err());
}

#[test]
fn p0_4_tsk_format_wire_codes_native_custom_format_and_hidden_states_owner() {
    use pgx2_table::{decode_hidden_states_owner_archive, TableUidMap};

    let budget = SecurityBudget::strict_default();

    assert_eq!(
        NativeFormatKind::from_wire_code(262),
        NativeFormatKind::Fraction
    );
    assert_eq!(
        NativeFormatKind::from_wire_code(263),
        NativeFormatKind::Checkbox
    );
    assert_eq!(
        NativeFormatKind::from_wire_code(266),
        NativeFormatKind::PopUp
    );
    assert_eq!(
        NativeFormatKind::from_wire_code(270),
        NativeFormatKind::CustomNumber
    );
    assert_eq!(
        NativeFormatKind::from_wire_code(271),
        NativeFormatKind::CustomText
    );
    assert_eq!(
        NativeFormatKind::from_wire_code(272),
        NativeFormatKind::CustomDateTime
    );
    assert_eq!(
        NativeFormatKind::from_wire_code(273),
        NativeFormatKind::CustomDuration
    );
    assert_eq!(
        NativeFormatKind::from_wire_code(274),
        NativeFormatKind::CustomCurrency
    );

    let uid = Uuid128::new(0xABCD, 0x1234);
    let mut default_data = RawMessage::default();
    default_data.set_str(1, "#,##0.00");
    default_data.set_f64(2, 1.0);
    let mut cond_data = RawMessage::default();
    cond_data.set_str(1, "[Red](#,##0.00)");
    let mut cond_msg = RawMessage::default();
    cond_msg.set_varint(1, 3);
    cond_msg.set_f64(4, 0.0);
    cond_msg.set_bytes(3, cond_data.encode());
    let mut native_cf = RawMessage::default();
    native_cf.set_str(1, "Native Accounting");
    native_cf.set_varint(2, 270);
    native_cf.set_bytes(3, default_data.encode());
    native_cf.replace_repeated_bytes(4, vec![cond_msg.encode()]);
    native_cf.set_varint(5, 270);
    let mut list_msg = RawMessage::default();
    list_msg.replace_repeated_bytes(1, vec![uid.encode_tsp_uuid()]);
    list_msg.replace_repeated_bytes(2, vec![native_cf.encode()]);

    let cf_list = decode_custom_format_list_601(&list_msg.encode(), &budget).unwrap();
    let mut fstruct = RawMessage::default();
    fstruct.set_varint(1, 270);
    fstruct.set_bytes(40, uid.encode_tsp_uuid());
    let spec = decode_tsk_format_struct(&fstruct.encode(), Some(&cf_list), &budget).unwrap();
    assert_eq!(
        spec.format_value(&CalcValue::Number(1234.5)).text,
        "1,234.50"
    );
    let neg = spec.format_value(&CalcValue::Number(-42.5));
    assert_eq!(neg.text, "(42.50)");
    assert_eq!(neg.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));

    let mut frac_msg = RawMessage::default();
    frac_msg.set_varint(1, 262);
    frac_msg.set_varint(11, (-2i32) as u64);
    let frac_spec = decode_tsk_format_struct(&frac_msg.encode(), None, &budget).unwrap();
    assert_eq!(frac_spec.fraction_max_denom, 99);

    let mut dt_msg = RawMessage::default();
    dt_msg.set_varint(1, 261);
    dt_msg.set_bool(10, true);
    dt_msg.set_bool(12, true);
    dt_msg.set_bool(13, false);
    dt_msg.set_str(14, "HH:mm:ss");
    let dt_spec = decode_tsk_format_struct(&dt_msg.encode(), None, &budget).unwrap();
    assert!(dt_spec.base_use_minus_sign);
    assert!(dt_spec.suppress_date_format);
    assert!(!dt_spec.suppress_time_format);
    assert_eq!(dt_spec.date_time_pattern, "HH:mm:ss");

    let mut bad_cf_data = RawMessage::default();
    bad_cf_data.set_str(1, &"#".repeat(512));
    let mut bad_cf = RawMessage::default();
    bad_cf.set_str(1, "Oversized");
    bad_cf.set_varint(2, 270);
    bad_cf.set_bytes(3, bad_cf_data.encode());
    bad_cf.set_varint(5, 270);
    let mut bad_list = RawMessage::default();
    bad_list.replace_repeated_bytes(2, vec![bad_cf.encode()]);
    assert!(matches!(
        decode_custom_format_list_601(&bad_list.encode(), &budget),
        Err(NativeTableWireError::MalformedPayload(
            "TSK.CustomFormat.pattern_too_long"
        ))
    ));

    let r1_uid = Uuid128::new(0xAA, 1);
    let r3_uid = Uuid128::new(0xAA, 3);
    let c2_uid = Uuid128::new(0xBB, 2);
    let mut umap = TableUidMap::default();
    umap.insert_row(r1_uid, 1);
    umap.insert_row(r3_uid, 3);
    umap.insert_col(c2_uid, 2);

    let mut col_entry = RawMessage::default();
    col_entry.set_bytes(1, c2_uid.encode_tsp_uuid());
    col_entry.set_varint(2, 1);
    let mut col_dim = RawMessage::default();
    col_dim.replace_repeated_bytes(1, vec![col_entry.encode()]);

    let mut row_u = RawMessage::default();
    row_u.set_bytes(1, r1_uid.encode_tsp_uuid());
    row_u.set_varint(2, 1);
    let mut row_f = RawMessage::default();
    row_f.set_bytes(1, r3_uid.encode_tsp_uuid());
    row_f.set_varint(2, 2);
    let mut row_dim = RawMessage::default();
    row_dim.replace_repeated_bytes(1, vec![row_u.encode(), row_f.encode()]);

    let mut state = RawMessage::default();
    state.set_varint(1, 1);
    state.set_bytes(2, col_dim.encode());
    state.set_bytes(3, row_dim.encode());
    let mut owner = RawMessage::default();
    owner.set_bytes(1, Uuid128::new(0x1, 0x2).encode_tsp_uuid());
    owner.replace_repeated_bytes(2, vec![state.encode()]);

    let decoded =
        decode_hidden_states_owner_archive(&owner.encode(), 5, 4, Some(&umap), &budget).unwrap();
    assert!(decoded.row_visibility.is_visible(0));
    assert!(!decoded.row_visibility.is_visible(1));
    assert!(!decoded.row_visibility.is_visible(3));
    assert!(decoded.col_visibility.is_visible(0));
    assert!(!decoded.col_visibility.is_visible(2));
    assert_eq!(decoded.user_hidden_rows, vec![1]);
    assert_eq!(decoded.filter_hidden_rows, vec![3]);
    assert_eq!(decoded.user_hidden_cols, vec![2]);

    let mut native_empty_6204 = RawMessage::default();
    native_empty_6204.set_bytes(1, vec![0x10, 0x01, 0x18, 0x02]);
    native_empty_6204.set_varint(3, 0);
    let empty_hs =
        decode_hidden_state_6204(&native_empty_6204.encode(), 4, 3, None, &budget).unwrap();
    assert!(empty_hs.row_visibility.is_visible(0));
    assert!(empty_hs.user_hidden_rows.is_empty());
    assert!(empty_hs.filter_hidden_rows.is_empty());

    assert!(
        decode_hidden_states_owner_archive(&owner.encode(), 100_000, 100_000, None, &budget)
            .is_err()
    );
}

#[test]
fn p0_6_native_tsce_ast_colon_tract_bid128_and_function_ids() {
    use pgx2_table::{
        decompile_tsce_native_formula_archive, tsce_native_ast_op, tsce_native_function_name,
    };

    let budget = SecurityBudget::strict_default();
    assert_eq!(tsce_native_function_name(15), Some("AVERAGE"));
    assert_eq!(tsce_native_function_name(62), Some("IF"));
    assert_eq!(tsce_native_function_name(84), Some("MAX"));
    assert_eq!(tsce_native_function_name(88), Some("MIN"));
    assert_eq!(tsce_native_function_name(168), Some("SUM"));
    assert_eq!(tsce_native_function_name(192), Some("VLOOKUP"));

    let make_native_cell = |col_delta: i64, row_delta: i64| -> Vec<u8> {
        let mut cm = RawMessage::default();
        cm.set_varint(1, encode_zigzag_i64(col_delta));
        cm.set_bool(2, false);
        let mut rm = RawMessage::default();
        rm.set_varint(1, encode_zigzag_i64(row_delta));
        rm.set_bool(2, false);
        let mut nd = RawMessage::default();
        nd.set_varint(1, u64::from(tsce_native_ast_op::CELL_REF));
        nd.set_bytes(26, cm.encode());
        nd.set_bytes(27, rm.encode());
        nd.encode()
    };

    let make_bid128_node = |val: f64| -> Vec<u8> {
        let payload = Decimal128Payload::from_f64_scaled(val).unwrap();
        let bits = u128::from_le_bytes(payload.0);
        let mut nd = RawMessage::default();
        nd.set_varint(1, u64::from(tsce_native_ast_op::NUMBER));
        nd.set_f64(4, val);
        nd.set_varint(42, bits as u64);
        nd.set_varint(43, (bits >> 64) as u64);
        nd.encode()
    };

    let make_fn = |fid: u32, nargs: u32| -> Vec<u8> {
        let mut nd = RawMessage::default();
        nd.set_varint(1, u64::from(tsce_native_ast_op::FUNCTION));
        nd.set_varint(2, u64::from(fid));
        nd.set_varint(3, u64::from(nargs));
        nd.encode()
    };

    let if_formula = wrap_formula(vec![
        make_native_cell(-1, 0),
        make_bid128_node(2000.0),
        ast_node_op(tsce_native_ast_op::GREATER_THAN_OR_EQUAL),
        ast_node_op(tsce_native_ast_op::BEGIN_THUNK),
        make_bid128_node(0.1),
        ast_node_op(tsce_native_ast_op::END_THUNK),
        ast_node_op(tsce_native_ast_op::BEGIN_THUNK),
        make_bid128_node(0.05),
        ast_node_op(tsce_native_ast_op::END_THUNK),
        make_fn(62, 3),
    ]);
    assert_eq!(
        decompile_tsce_native_formula_archive(
            &if_formula,
            &FormulaDecompileContext::at(1, 4),
            &budget
        )
        .unwrap(),
        "=IF(D2>=2000, 0.1, 0.05)"
    );

    let mut paren = RawMessage::default();
    paren.set_varint(1, u64::from(tsce_native_ast_op::LIST_OR_PAREN));
    paren.set_varint(13, 1);
    let mul_formula = wrap_formula(vec![
        make_native_cell(-2, 0),
        make_bid128_node(1.0),
        make_native_cell(-1, 0),
        ast_node_op(tsce_native_ast_op::SUBTRACTION),
        paren.encode(),
        ast_node_op(tsce_native_ast_op::MULTIPLICATION),
    ]);
    assert_eq!(
        decompile_tsce_native_formula_archive(
            &mul_formula,
            &FormulaDecompileContext::at(1, 5),
            &budget
        )
        .unwrap(),
        "=D2*(1-E2)"
    );

    let mut rel_col = RawMessage::default();
    rel_col.set_varint(1, 0);
    let mut rel_row = RawMessage::default();
    rel_row.set_varint(1, (-4i32) as u64);
    rel_row.set_varint(2, (-1i32) as u64);
    let mut tract = RawMessage::default();
    tract.set_bytes(1, rel_col.encode());
    tract.set_bytes(2, rel_row.encode());
    let mut tract_node = RawMessage::default();
    tract_node.set_varint(1, u64::from(tsce_native_ast_op::AST_COLON_TRACT_NODE));
    tract_node.set_bytes(40, tract.encode());
    let t_uid = Uuid128::new(0x7777, 0x8888);
    let mut xtbl = RawMessage::default();
    xtbl.set_bytes(1, t_uid.encode_tsp_uuid());
    tract_node.set_bytes(28, xtbl.encode());

    let sum_formula = wrap_formula(vec![tract_node.encode(), make_fn(168, 1)]);
    let ctx = FormulaDecompileContext::at(5, 5).with_table_name(t_uid, "Invoice");
    assert_eq!(
        decompile_tsce_native_formula_archive(&sum_formula, &ctx, &budget).unwrap(),
        "=SUM(Invoice::F2:F5)"
    );

    let bad_op = wrap_formula(vec![ast_node_op(999)]);
    assert!(matches!(
        decompile_tsce_native_formula_archive(&bad_op, &ctx, &budget),
        Err(NativeTableWireError::UnsupportedAstToken(999))
    ));
}

#[test]
fn p1_6_native_conditional_style_set_f3_rules_refs_and_accounting_error_badge() {
    use pgx2_calc::CalcError;
    use pgx2_table::{
        decode_conditional_style_datalist_f12_with_resolver,
        decode_conditional_style_set_f12_entry_with_resolver, format_accounting_with_neg_style,
        NativeConditionalStyle, NegativeNumberStyle, COLOR_FORMULA_ERROR_BADGE_RGBA,
    };
    use pgx2_wire::{encode_reference, ObjectId};

    let budget = SecurityBudget::strict_default();

    let make_ast_num = |val: f64| -> Vec<u8> {
        let mut n = RawMessage::default();
        n.set_varint(1, 17);
        n.set_f64(4, val);
        n.encode()
    };
    let make_ast_str = |s: &str| -> Vec<u8> {
        let mut n = RawMessage::default();
        n.set_varint(1, 19);
        n.set_str(6, s);
        n.encode()
    };
    let make_formula = |nodes: Vec<Vec<u8>>| -> Vec<u8> {
        let mut arr = RawMessage::default();
        arr.replace_repeated_bytes(1, nodes);
        let mut fm = RawMessage::default();
        fm.set_bytes(1, arr.encode());
        fm.encode()
    };

    let mut pred_gt = RawMessage::default();
    pred_gt.set_bytes(1, make_formula(vec![make_ast_num(500.0)]));
    pred_gt.set_varint(2, 3);
    pred_gt.set_varint(5, 1);

    let mut rule1 = RawMessage::default();
    rule1.set_bytes(1, pred_gt.encode());
    rule1.set_bytes(2, encode_reference(ObjectId(9001)));
    rule1.set_bytes(3, encode_reference(ObjectId(9002)));

    let mut pred_btw = RawMessage::default();
    pred_btw.set_bytes(
        1,
        make_formula(vec![make_ast_num(10.0), make_ast_num(50.0)]),
    );
    pred_btw.set_varint(2, 7);
    pred_btw.set_varint(5, 1);
    pred_btw.set_varint(6, 2);
    let mut rule2 = RawMessage::default();
    rule2.set_bytes(1, pred_btw.encode());
    rule2.set_bytes(2, encode_reference(ObjectId(9003)));

    let mut pred_txt = RawMessage::default();
    pred_txt.set_bytes(1, make_formula(vec![make_ast_str("PAID")]));
    pred_txt.set_varint(2, 11);
    let mut rule3 = RawMessage::default();
    rule3.set_bytes(1, pred_txt.encode());
    rule3.set_bytes(3, encode_reference(ObjectId(9004)));

    let mut cond_set = RawMessage::default();
    cond_set.set_varint(1, 3);
    cond_set.replace_repeated_bytes(3, vec![rule1.encode(), rule2.encode(), rule3.encode()]);
    let set_bytes = cond_set.encode();

    let decoded = decode_conditional_style_set_f12_entry_with_resolver(
        &set_bytes,
        &budget,
        |oid| match oid {
            9001 => Some(0xDCFCE7FF),
            9003 => Some(0xFEF3C7FF),
            _ => None,
        },
        |oid| match oid {
            9002 => {
                let mut st = NativeConditionalStyle::default();
                st.fg_rgba = Some(0x1665_34FF);
                st.bold = Some(true);
                Some(st)
            }
            9004 => {
                let mut st = NativeConditionalStyle::default();
                st.fg_rgba = Some(0x991B_1BFF);
                st.italic = Some(true);
                Some(st)
            }
            _ => None,
        },
    )
    .unwrap();
    assert_eq!(decoded.rules.len(), 3);
    assert_eq!(decoded.rules[0].style.cell_style_ref_id, Some(9001));
    assert_eq!(decoded.rules[0].style.text_style_ref_id, Some(9002));

    let hit_gt = decoded
        .evaluate_bounded(&CalcValue::Number(750.0), None, &budget)
        .unwrap()
        .unwrap();
    assert_eq!(hit_gt.bg_rgba, Some(0xDCFCE7FF));
    assert_eq!(hit_gt.fg_rgba, Some(0x1665_34FF));
    assert_eq!(hit_gt.bold, Some(true));

    let hit_btw = decoded
        .evaluate_bounded(&CalcValue::Number(25.0), None, &budget)
        .unwrap()
        .unwrap();
    assert_eq!(hit_btw.bg_rgba, Some(0xFEF3C7FF));

    let rule_set = decoded.to_conditional_format_rule_set();
    assert_eq!(rule_set.rules.len(), 3);
    let mut disp = CellDataFormat::Currency {
        symbol: "$".to_string(),
        decimals: 2,
        thousands_sep: true,
        neg_style: NegativeNumberStyle::RedParentheses,
    }
    .format_value(&CalcValue::Number(-1250.5));
    assert_eq!(disp.text, "($1,250.50)");
    assert_eq!(disp.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));
    rule_set
        .apply_to_display_bounded(&CalcValue::Number(750.0), None, &mut disp, &budget)
        .unwrap();
    assert_eq!(disp.override_bg_rgba, Some(0xDCFCE7FF));
    assert_eq!(disp.override_fg_rgba, Some(0x1665_34FF));
    assert_eq!(disp.override_bold, Some(true));

    let mut dl_entry = RawMessage::default();
    dl_entry.set_varint(1, 7);
    dl_entry.set_bytes(8, encode_reference(ObjectId(8800)));
    let mut dl = RawMessage::default();
    dl.replace_repeated_bytes(3, vec![dl_entry.encode()]);
    let resolved_map = decode_conditional_style_datalist_f12_with_resolver(
        &dl.encode(),
        &budget,
        |oid| (oid == 8800).then(|| set_bytes.clone()),
        |oid| (oid == 9001).then_some(0xDCFCE7FF),
        |_| None,
    )
    .unwrap();
    assert_eq!(resolved_map.get(&7).unwrap().rules.len(), 3);

    let acct_neg =
        format_accounting_with_neg_style(-1250.5, "$", 2, NegativeNumberStyle::RedParentheses);
    assert_eq!(acct_neg.text, "$ (1,250.50)");
    assert_eq!(acct_neg.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));
    assert_eq!(
        acct_neg.accounting_parts,
        Some(("$".to_string(), "(1,250.50)".to_string()))
    );
    let acct_zero =
        format_accounting_with_neg_style(0.0, "₩", 0, NegativeNumberStyle::RedParentheses);
    assert_eq!(acct_zero.text, "₩ -");
    assert_eq!(
        acct_zero.accounting_parts,
        Some(("₩".to_string(), "-".to_string()))
    );

    let err_disp = CellDataFormat::Automatic.format_value(&CalcValue::Error(CalcError::DivZero));
    assert_eq!(err_disp.text, "#DIV/0!");
    assert!(err_disp.is_formula_error);
    assert_eq!(err_disp.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));
    assert_eq!(
        err_disp.error_badge_rgba,
        Some(COLOR_FORMULA_ERROR_BADGE_RGBA)
    );
    assert_eq!(err_disp.error_badge_glyph, Some('!'));

    let mut deep_nodes = Vec::new();
    for _ in 0..70 {
        deep_nodes.push(make_ast_num(1.0));
    }
    let mut bad_pred = RawMessage::default();
    bad_pred.set_bytes(1, make_formula(deep_nodes));
    bad_pred.set_varint(2, 3);
    let mut bad_rule = RawMessage::default();
    bad_rule.set_bytes(1, bad_pred.encode());
    let mut bad_set = RawMessage::default();
    bad_set.replace_repeated_bytes(3, vec![bad_rule.encode()]);
    assert!(matches!(
        decode_conditional_style_set_f12_entry(&bad_set.encode(), &budget),
        Err(NativeTableWireError::FormulaDepthExceeded { .. })
    ));
}

#[test]
fn p2_5_datastore_f21_cell_spec_controls_and_popup_6206_bounds() {
    use pgx2_table::{
        decode_cell_spec_archive, decode_control_datalist_f21_with_resolver,
        decode_popup_menu_model_6206, CellControlKind, PopUpMenuItem,
        CELL_SPEC_INTERACTION_CHECKBOX, CELL_SPEC_INTERACTION_POPUP_MENU,
        CELL_SPEC_INTERACTION_SLIDER, CELL_SPEC_INTERACTION_STAR_RATING,
        CELL_SPEC_INTERACTION_STEPPER,
    };
    use pgx2_wire::{encode_reference, ObjectId};

    let budget = SecurityBudget::strict_default();

    let make_popup_item_nil = || -> Vec<u8> {
        let mut m = RawMessage::default();
        m.set_varint(1, 0);
        m.encode()
    };
    let make_popup_item_str = |s: &str| -> Vec<u8> {
        let mut sv = RawMessage::default();
        sv.set_str(1, s);
        let mut m = RawMessage::default();
        m.set_varint(1, 4);
        m.set_bytes(5, sv.encode());
        m.encode()
    };
    let make_popup_item_num = |v: f64| -> Vec<u8> {
        let mut nv = RawMessage::default();
        nv.set_f64(1, v);
        let mut m = RawMessage::default();
        m.set_varint(1, 3);
        m.set_bytes(4, nv.encode());
        m.encode()
    };
    let make_popup_item_bool = |b: bool| -> Vec<u8> {
        let mut bv = RawMessage::default();
        bv.set_bool(1, b);
        let mut m = RawMessage::default();
        m.set_varint(1, 1);
        m.set_bytes(2, bv.encode());
        m.encode()
    };

    let mut popup_msg = RawMessage::default();
    popup_msg.replace_repeated_bytes(
        1,
        vec![
            make_popup_item_nil(),
            make_popup_item_str("High"),
            make_popup_item_str("Medium"),
            make_popup_item_num(42.0),
            make_popup_item_bool(true),
        ],
    );
    let popup_bytes = popup_msg.encode();

    let model = decode_popup_menu_model_6206(&popup_bytes, true, &budget).unwrap();
    assert_eq!(model.items.len(), 5);
    assert_eq!(model.items[0], PopUpMenuItem::Nil);
    assert_eq!(model.display_text_for_index(0), None);
    assert_eq!(model.display_text_for_index(1), Some("High".to_string()));
    assert_eq!(model.display_text_for_index(3), Some("42".to_string()));
    assert_eq!(model.display_text_for_index(4), Some("TRUE".to_string()));
    assert_eq!(model.non_nil_count(), 4);

    let mut stepper = RawMessage::default();
    stepper.set_varint(1, u64::from(CELL_SPEC_INTERACTION_STEPPER));
    stepper.set_f64(3, 0.0);
    stepper.set_f64(4, 20.0);
    stepper.set_f64(5, 2.0);

    let mut slider = RawMessage::default();
    slider.set_varint(1, u64::from(CELL_SPEC_INTERACTION_SLIDER));
    slider.set_f64(3, 10.0);
    slider.set_f64(4, 110.0);
    slider.set_f64(5, 5.0);

    let mut star = RawMessage::default();
    star.set_varint(1, u64::from(CELL_SPEC_INTERACTION_STAR_RATING));
    star.set_f64(4, 5.0);

    let mut popup_spec = RawMessage::default();
    popup_spec.set_varint(1, u64::from(CELL_SPEC_INTERACTION_POPUP_MENU));
    popup_spec.set_bytes(6, encode_reference(ObjectId(62061)));
    popup_spec.set_bool(7, true);

    let mut checkbox = RawMessage::default();
    checkbox.set_varint(1, u64::from(CELL_SPEC_INTERACTION_CHECKBOX));

    let make_dl_entry = |key: u64, spec_b: Vec<u8>| -> Vec<u8> {
        let mut e = RawMessage::default();
        e.set_varint(1, key);
        e.set_bytes(10, spec_b);
        e.encode()
    };
    let mut dl = RawMessage::default();
    dl.replace_repeated_bytes(
        3,
        vec![
            make_dl_entry(1, stepper.encode()),
            make_dl_entry(2, slider.encode()),
            make_dl_entry(3, star.encode()),
            make_dl_entry(4, popup_spec.encode()),
            make_dl_entry(5, checkbox.encode()),
        ],
    );

    let decoded = decode_control_datalist_f21_with_resolver(&dl.encode(), &budget, |oid| {
        (oid == 62061).then(|| popup_bytes.clone())
    })
    .unwrap();
    assert_eq!(decoded.len(), 5);
    assert_eq!(
        decoded[&1].kind,
        CellControlKind::Stepper {
            min: 0.0,
            max: 20.0,
            increment: 2.0
        }
    );
    assert_eq!(decoded[&2].normalized_fraction(60.0), Some(0.5));
    assert_eq!(decoded[&3].star_count(3.6), Some((4, 5)));
    assert_eq!(decoded[&4].popup_model_ref_id, Some(62061));
    assert_eq!(
        decoded[&4].popup_display_text(&CalcValue::Number(0.0)),
        None
    );
    assert_eq!(
        decoded[&4].popup_display_text(&CalcValue::Number(2.0)),
        Some("Medium".to_string())
    );
    assert_eq!(decoded[&5].kind, CellControlKind::Checkbox);

    let mut inverted = RawMessage::default();
    inverted.set_varint(1, u64::from(CELL_SPEC_INTERACTION_SLIDER));
    inverted.set_f64(3, 50.0);
    inverted.set_f64(4, 10.0);
    assert!(matches!(
        decode_cell_spec_archive(&inverted.encode(), &budget),
        Err(NativeTableWireError::MalformedPayload(
            "CellSpec.inverted_bounds"
        ))
    ));

    let mut bad_inc = RawMessage::default();
    bad_inc.set_varint(1, u64::from(CELL_SPEC_INTERACTION_STEPPER));
    bad_inc.set_f64(3, 0.0);
    bad_inc.set_f64(4, 10.0);
    bad_inc.set_f64(5, 0.0);
    assert!(matches!(
        decode_cell_spec_archive(&bad_inc.encode(), &budget),
        Err(NativeTableWireError::MalformedPayload(
            "CellSpec.invalid_increment"
        ))
    ));

    let mut nan_bound = RawMessage::default();
    nan_bound.set_varint(1, u64::from(CELL_SPEC_INTERACTION_SLIDER));
    nan_bound.set_f64(3, f64::NAN);
    assert!(matches!(
        decode_cell_spec_archive(&nan_bound.encode(), &budget),
        Err(NativeTableWireError::MalformedPayload(
            "CellSpec.non_finite_bound"
        ))
    ));

    let mut huge_popup = RawMessage::default();
    let too_many: Vec<Vec<u8>> = (0..1_030).map(|_| make_popup_item_nil()).collect();
    huge_popup.replace_repeated_bytes(1, too_many);
    assert!(matches!(
        decode_popup_menu_model_6206(&huge_popup.encode(), false, &budget),
        Err(NativeTableWireError::Budget(_))
    ));

    let mut huge_item_popup = RawMessage::default();
    huge_item_popup.replace_repeated_bytes(1, vec![make_popup_item_str(&"x".repeat(2_048))]);
    assert!(matches!(
        decode_popup_menu_model_6206(&huge_item_popup.encode(), false, &budget),
        Err(NativeTableWireError::MalformedPayload(
            "PopUpMenuModel.item_too_long"
        ))
    ));
}

#[test]
fn test_native_tsce_formula_decompiler_full_op_matrix() {
    use pgx2_table::{
        decompile_tsce_native_formula_archive, tsce_native_ast_op, tsce_native_function_name,
    };

    let budget = SecurityBudget::strict_default();
    let ctx = FormulaDecompileContext::at(3, 2);

    let make_op = |op: u32| -> Vec<u8> {
        let mut m = RawMessage::default();
        m.set_varint(1, op as u64);
        m.encode()
    };
    let make_num = |val: f64| -> Vec<u8> {
        let mut m = RawMessage::default();
        m.set_varint(1, tsce_native_ast_op::NUMBER as u64);
        m.set_f64(4, val);
        m.encode()
    };
    let make_bool = |val: bool| -> Vec<u8> {
        let mut m = RawMessage::default();
        m.set_varint(1, tsce_native_ast_op::BOOLEAN as u64);
        m.set_bool(5, val);
        m.encode()
    };
    let make_str = |s: &str| -> Vec<u8> {
        let mut m = RawMessage::default();
        m.set_varint(1, tsce_native_ast_op::STRING as u64);
        m.set_str(6, s);
        m.encode()
    };

    let arith = wrap_formula(vec![
        make_op(tsce_native_ast_op::BEGIN_THUNK),
        make_op(tsce_native_ast_op::PREPEND_WHITESPACE),
        make_num(10.0),
        make_num(2.0),
        make_op(tsce_native_ast_op::ADDITION),
        make_num(3.0),
        make_op(tsce_native_ast_op::SUBTRACTION),
        make_num(4.0),
        make_op(tsce_native_ast_op::MULTIPLICATION),
        make_num(2.0),
        make_op(tsce_native_ast_op::DIVISION),
        make_num(3.0),
        make_op(tsce_native_ast_op::POWER),
        make_op(tsce_native_ast_op::NEGATION),
        make_op(tsce_native_ast_op::UNARY_PLUS),
        make_op(tsce_native_ast_op::PERCENT),
        make_op(tsce_native_ast_op::APPEND_WHITESPACE),
        make_op(tsce_native_ast_op::END_THUNK),
    ]);
    let arith_str = decompile_tsce_native_formula_archive(&arith, &ctx, &budget).unwrap();
    assert!(
        arith_str.starts_with("=(+-") && arith_str.ends_with(")%"),
        "unexpected arith_str: {}",
        arith_str
    );

    for (op, expected) in [
        (tsce_native_ast_op::EQUAL_TO, "=1=2"),
        (tsce_native_ast_op::NOT_EQUAL_TO, "=1<>2"),
        (tsce_native_ast_op::LESS_THAN, "=1<2"),
        (tsce_native_ast_op::LESS_THAN_OR_EQUAL, "=1<=2"),
        (tsce_native_ast_op::GREATER_THAN, "=1>2"),
        (tsce_native_ast_op::GREATER_THAN_OR_EQUAL, "=1>=2"),
        (tsce_native_ast_op::CONCATENATION, "=1&2"),
        (tsce_native_ast_op::COLON, "=1:2"),
        (tsce_native_ast_op::INTERSECT, "=1 2"),
        (tsce_native_ast_op::UNION, "=(1,2)"),
    ] {
        let f = wrap_formula(vec![make_num(1.0), make_num(2.0), make_op(op)]);
        assert_eq!(
            decompile_tsce_native_formula_archive(&f, &ctx, &budget).unwrap(),
            expected
        );
    }

    let mut paren = RawMessage::default();
    paren.set_varint(1, tsce_native_ast_op::LIST_OR_PAREN as u64);
    paren.set_varint(13, 2);
    let paren_f = wrap_formula(vec![make_bool(true), make_str("hi"), paren.encode()]);
    assert_eq!(
        decompile_tsce_native_formula_archive(&paren_f, &ctx, &budget).unwrap(),
        "=(TRUE, \"hi\")"
    );

    let mut unk_fn = RawMessage::default();
    unk_fn.set_varint(1, tsce_native_ast_op::UNKNOWN_FUNCTION as u64);
    unk_fn.set_str(16, "my_custom");
    unk_fn.set_varint(17, 2);
    let unk_f = wrap_formula(vec![
        make_num(5.0),
        make_op(tsce_native_ast_op::EMPTY_ARG),
        unk_fn.encode(),
    ]);
    assert_eq!(
        decompile_tsce_native_formula_archive(&unk_f, &ctx, &budget).unwrap(),
        "=MY_CUSTOM(5, )"
    );

    let mut date_node = RawMessage::default();
    date_node.set_varint(1, tsce_native_ast_op::DATE as u64);
    date_node.set_f64(7, 0.0);
    let date_f = wrap_formula(vec![date_node.encode()]);
    assert_eq!(
        decompile_tsce_native_formula_archive(&date_f, &ctx, &budget).unwrap(),
        "=DATE(2001, 1, 1)"
    );

    for (unit, expected) in [
        (0u64, "=DURATION(0, 0, 0, 0, 604800)"),
        (1, "=DURATION(0, 0, 0, 0, 86400)"),
        (2, "=DURATION(0, 0, 0, 0, 3600)"),
        (3, "=DURATION(0, 0, 0, 0, 60)"),
        (4, "=DURATION(0, 0, 0, 0, 1)"),
        (5, "=DURATION(0, 0, 0, 0, 0.001)"),
    ] {
        let mut dur = RawMessage::default();
        dur.set_varint(1, tsce_native_ast_op::DURATION as u64);
        dur.set_f64(20, 1.0);
        dur.set_varint(21, unit);
        let dur_f = wrap_formula(vec![dur.encode()]);
        assert_eq!(
            decompile_tsce_native_formula_archive(&dur_f, &ctx, &budget).unwrap(),
            expected
        );
    }

    let mut arr = RawMessage::default();
    arr.set_varint(1, tsce_native_ast_op::ARRAY as u64);
    arr.set_varint(17, 2);
    arr.set_varint(18, 2);
    let arr_f = wrap_formula(vec![
        make_num(1.0),
        make_num(2.0),
        make_num(3.0),
        make_num(4.0),
        arr.encode(),
    ]);
    assert_eq!(
        decompile_tsce_native_formula_archive(&arr_f, &ctx, &budget).unwrap(),
        "={1,2;3,4}"
    );

    let ref_err_f = wrap_formula(vec![make_op(tsce_native_ast_op::REFERENCE_ERROR)]);
    assert_eq!(
        decompile_tsce_native_formula_archive(&ref_err_f, &ctx, &budget).unwrap(),
        "=#REF!"
    );

    assert!(tsce_native_function_name(1).is_some());
    assert!(tsce_native_function_name(999_999).is_none());

    let bad_op_f = wrap_formula(vec![make_op(999)]);
    assert!(matches!(
        decompile_tsce_native_formula_archive(&bad_op_f, &ctx, &budget),
        Err(NativeTableWireError::UnsupportedAstToken(999))
    ));
}

#[test]
fn test_scientific_format_handles_auto_decimals_253_sentinel() {
    let fmt = CellDataFormat::Scientific { decimals: 253 };
    assert_eq!(
        fmt.format_value(&CalcValue::Number(64_200.0)).text,
        "6.42E+04"
    );
    assert_eq!(fmt.format_value(&CalcValue::Number(1_000.0)).text, "1E+03");
    assert_eq!(fmt.format_value(&CalcValue::Number(0.0)).text, "0E+00");
    let fixed = CellDataFormat::Scientific { decimals: 2 };
    assert_eq!(
        fixed.format_value(&CalcValue::Number(64_200.0)).text,
        "6.42E+04"
    );
}
