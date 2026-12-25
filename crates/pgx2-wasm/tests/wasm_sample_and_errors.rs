#![forbid(unsafe_code)]

//! Native integration tests for `pgx2-wasm` `WasmDocSession::create_sample` and
//! `WasmStreamError` binary stream decode failures and `Display` formatting.

use pgx2_wasm::{
    decode_wasm_command_stream, replay_wasm_command_stream, verify_pages_bytes, WasmDocSession,
    WasmOpCode, WasmRpcSession, WasmStreamError, PGXW_MAGIC, PGXW_STREAM_VERSION,
};

#[test]
fn wasm_doc_session_create_sample_renders_exports_and_resets_dirty_state() {
    let mut sess = WasmDocSession::new();
    let pages = sess.create_sample().expect("create_sample");
    assert!(pages >= 1);
    assert_eq!(sess.page_count().expect("page_count"), pages);
    assert_eq!(sess.caret_utf16(), 0);
    assert!(sess.last_error_bytes().is_empty());

    let state_len = sess.get_state_json().expect("state json");
    let state_json = std::str::from_utf8(&sess.last_out_bytes()[..state_len]).expect("utf8");
    assert!(state_json.contains("\"dirty\":false"));
    assert!(state_json.contains("\"canUndo\":false"));

    let (w, h) = sess.render_page_rgba(0, 72).expect("render rgba");
    assert!(w > 400 && h > 600);
    assert_eq!(
        sess.last_rgba_bytes().len(),
        (w as usize) * (h as usize) * 4
    );

    let pgxw_len = sess.render_pgxw(0, 96).expect("render pgxw");
    assert!(pgxw_len >= 33);
    let pgxw = sess.last_out_bytes().to_vec();
    let cmds = decode_wasm_command_stream(&pgxw).expect("decode pgxw");
    assert!(cmds.len() >= 3);
    let replay = replay_wasm_command_stream(&pgxw).expect("replay pgxw");
    assert!(replay.text_runs >= 1);

    let pdf_len = sess.export_pdf().expect("export pdf");
    assert!(pdf_len > 200);
    assert!(sess.last_out_bytes().starts_with(b"%PDF-1.7"));

    let saved_len = sess.save_pages().expect("save pages");
    assert!(saved_len > 200);
    assert!(verify_pages_bytes(sess.last_out_bytes()));

    sess.edit_replace_utf16(0, 0, "Edited ")
        .expect("edit sample");
    sess.set_caret_utf16(7);
    assert_eq!(sess.caret_utf16(), 7);
    let _ = sess.get_state_json().expect("dirty state");
    assert!(std::str::from_utf8(sess.last_out_bytes())
        .expect("utf8")
        .contains("\"dirty\":true"));

    let pages_again = sess.create_sample().expect("recreate sample");
    assert_eq!(pages_again, pages);
    assert_eq!(sess.caret_utf16(), 0);
    let _ = sess.get_state_json().expect("reset state");
    assert!(std::str::from_utf8(sess.last_out_bytes())
        .expect("utf8")
        .contains("\"dirty\":false"));
}

#[test]
fn wasm_stream_error_display_covers_all_variants_via_real_decode_faults() {
    let err_magic = decode_wasm_command_stream(b"NOPE012345678901234567890123456789").unwrap_err();
    assert_eq!(err_magic, WasmStreamError::InvalidMagic);
    assert!(err_magic.to_string().contains("magic bytes"));

    let mut bad_ver = vec![0u8; 34];
    bad_ver[0..4].copy_from_slice(&PGXW_MAGIC);
    bad_ver[4..6].copy_from_slice(&99u16.to_le_bytes());
    let err_ver = decode_wasm_command_stream(&bad_ver).unwrap_err();
    assert_eq!(err_ver, WasmStreamError::UnsupportedVersion(99));
    assert!(err_ver.to_string().contains("version 99"));

    let mut eof_buf = vec![0u8; 33];
    eof_buf[0..4].copy_from_slice(&PGXW_MAGIC);
    eof_buf[4..6].copy_from_slice(&PGXW_STREAM_VERSION.to_le_bytes());
    eof_buf[24] = WasmOpCode::BeginFrame as u8;
    let err_eof = decode_wasm_command_stream(&eof_buf).unwrap_err();
    assert_eq!(err_eof, WasmStreamError::UnexpectedEof);
    assert!(err_eof.to_string().contains("unexpected end"));

    let mut unk_op = vec![0u8; 34];
    unk_op[0..4].copy_from_slice(&PGXW_MAGIC);
    unk_op[4..6].copy_from_slice(&PGXW_STREAM_VERSION.to_le_bytes());
    unk_op[24] = 0xEE;
    let err_op = decode_wasm_command_stream(&unk_op).unwrap_err();
    assert_eq!(err_op, WasmStreamError::UnknownOpCode(0xEE));
    assert!(err_op.to_string().contains("0xEE"));

    let mut bad_utf8 = vec![0u8; 24];
    bad_utf8[0..4].copy_from_slice(&PGXW_MAGIC);
    bad_utf8[4..6].copy_from_slice(&PGXW_STREAM_VERSION.to_le_bytes());
    bad_utf8.push(WasmOpCode::DrawTextRunUtf8 as u8);
    bad_utf8.extend_from_slice(&0.0f32.to_le_bytes());
    bad_utf8.extend_from_slice(&0.0f32.to_le_bytes());
    bad_utf8.extend_from_slice(&12.0f32.to_le_bytes());
    bad_utf8.push(0);
    bad_utf8.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
    bad_utf8.extend_from_slice(&2u32.to_le_bytes());
    bad_utf8.extend_from_slice(&[0xFF, 0xFE]);
    let err_utf8 = decode_wasm_command_stream(&bad_utf8).unwrap_err();
    assert_eq!(err_utf8, WasmStreamError::Utf8Fault);
    assert!(err_utf8.to_string().contains("UTF-8"));

    let mut sess = WasmDocSession::new();
    sess.create_sample().expect("create sample");
    sess.render_pgxw(0, 72).expect("render pgxw");
    let mut bad_ck = sess.last_out_bytes().to_vec();
    let last = bad_ck.len() - 1;
    bad_ck[last] ^= 0xFF;
    let err_ck = decode_wasm_command_stream(&bad_ck).unwrap_err();
    assert!(matches!(err_ck, WasmStreamError::ChecksumMismatch { .. }));
    assert!(err_ck.to_string().contains("checksum mismatch"));

    let err_rpc = WasmRpcSession::unpack_reply_packet(&[0x01, 0x02]).unwrap_err();
    assert!(matches!(err_rpc, WasmStreamError::RpcProtocolFault(_)));
    assert!(err_rpc.to_string().contains("RPC protocol fault"));
}
