#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-wasm`: `WasmDocSession`, `WasmSessionStore`,
//! Host office shell caret/paragraph/copilot RPCs, PGXW binary stream codec, and error handling.

use pgx2::pgx2_contracts::SecurityBudget;
use pgx2_wasm::*;

#[test]
fn wasm_doc_session_full_editing_undo_redo_and_multi_format_export() {
    let mut sess = WasmDocSession::new();
    let pages = sess.create_blank().unwrap();
    assert_eq!(pages, 1);
    assert_eq!(sess.page_count().unwrap(), 1);

    sess.edit_replace_utf16(0, 0, "First paragraph.\nSecond paragraph with 한글.")
        .unwrap();
    let state_len = sess.get_state_json().unwrap();
    assert!(state_len > 20);
    let state_str = std::str::from_utf8(sess.last_out_bytes()).unwrap();
    assert!(state_str.contains("\"pageCount\":1") || state_str.contains("\"pages\":1"));
    sess.read_paragraph_range_json(0, 5).unwrap();
    assert!(std::str::from_utf8(sess.last_out_bytes())
        .unwrap()
        .contains("First paragraph."));

    let pdf_len = sess.export_pdf().unwrap();
    assert!(pdf_len > 200);
    assert!(sess.last_out_bytes().starts_with(b"%PDF-1.7"));

    let docx_len = sess.export_docx().unwrap();
    assert!(docx_len > 200);
    assert!(sess.last_out_bytes().starts_with(b"PK\x03\x04"));

    let html_len = sess.export_html().unwrap();
    assert!(html_len > 100);
    assert!(std::str::from_utf8(sess.last_out_bytes())
        .unwrap()
        .contains("First paragraph."));

    let pages_len = sess.save_pages().unwrap();
    assert!(pages_len > 100);
    let saved_pages = sess.last_out_bytes().to_vec();
    assert!(verify_pages_bytes(&saved_pages));

    sess.undo().unwrap();
    sess.redo().unwrap();
    sess.read_paragraph_range_json(0, 5).unwrap();
    assert!(std::str::from_utf8(sess.last_out_bytes())
        .unwrap()
        .contains("Second paragraph"));

    let mut sess2 = WasmDocSession::new();
    assert_eq!(sess2.open_bytes(&saved_pages).unwrap(), 1);
    sess2.read_paragraph_range_json(0, 5).unwrap();
    assert!(std::str::from_utf8(sess2.last_out_bytes())
        .unwrap()
        .contains("한글"));
}

#[test]
fn wasm_session_render_rgba_and_pgxw_stream_replay_roundtrip() {
    let mut sess = WasmDocSession::new();
    sess.create_blank().unwrap();
    sess.edit_replace_utf16(0, 0, "Renderable WASM canvas line 12345")
        .unwrap();

    let (rw, rh) = sess.render_page_rgba(0, 72).unwrap();
    let (w, h) = sess.last_rgba_dims();
    assert_eq!((rw, rh), (w, h));
    assert!(w > 400 && h > 600);
    assert_eq!(
        sess.last_rgba_bytes().len(),
        (w as usize) * (h as usize) * 4
    );

    let pgxw_len = sess.render_pgxw(0, 96).unwrap();
    assert!(pgxw_len > 16);
    let pgxw = sess.last_out_bytes().to_vec();
    assert!(pgxw.starts_with(&PGXW_MAGIC));
    let decoded = decode_wasm_command_stream(&pgxw).unwrap();
    assert!(decoded.len() >= 2);
    let replayed = replay_wasm_command_stream(&pgxw).unwrap();
    assert!(replayed.op_count >= 2);
}

#[test]
fn wasm_session_caret_rect_paragraph_range_and_copilot_edits() {
    let mut sess = WasmDocSession::new();
    sess.create_blank().unwrap();
    sess.edit_replace_utf16(0, 0, "Alpha paragraph\nBeta paragraph\nGamma paragraph")
        .unwrap();

    sess.set_caret_utf16(0);
    assert_eq!(sess.caret_utf16(), 0);
    let c0 = sess.get_caret_rect(Some(0), 96).unwrap();
    sess.set_caret_utf16(10);
    let c10 = sess.get_caret_rect(Some(10), 96).unwrap();
    assert!(c10.x > c0.x);
    assert!(c0.height > 0.0);

    let cjson_len = sess.get_caret_rect_json(None, 96).unwrap();
    assert!(cjson_len > 10);
    let cjson = std::str::from_utf8(sess.last_out_bytes()).unwrap();
    assert!(cjson.contains("\"pageIndex\""));

    let range_len = sess.read_paragraph_range_json(0, 2).unwrap();
    assert!(range_len > 10);
    let rjson = std::str::from_utf8(sess.last_out_bytes()).unwrap();
    assert!(rjson.contains("Alpha paragraph"));
    assert!(rjson.contains("Beta paragraph"));

    let edits = r#"[{"startUtf16":0,"endUtf16":5,"text":"Omega"}]"#;
    let out_len = sess.apply_copilot_edits(edits).unwrap();
    assert!(out_len > 10);
    assert!(std::str::from_utf8(sess.last_out_bytes())
        .unwrap()
        .contains("\"applied\":1"));
    sess.read_paragraph_range_json(0, 5).unwrap();
    assert!(std::str::from_utf8(sess.last_out_bytes())
        .unwrap()
        .contains("Omega paragraph"));
}

#[test]
fn wasm_session_store_and_fail_closed_error_paths() {
    let mut store = WasmSessionStore::new();
    let id1 = store.create();
    let id2 = store.create();
    assert_ne!(id1, id2);
    assert!(store.get(id1).is_some());
    assert!(store.get_mut(id2).is_some());
    assert!(store.remove(id1));
    assert!(store.get(id1).is_none());
    assert!(!store.remove(id1));

    let mut empty = WasmDocSession::new();
    let err = empty.page_count().unwrap_err();
    assert!(!err.to_string().is_empty());
    assert!(empty.open_bytes(b"corrupt non-pages bytes").is_err());
    assert!(!verify_pages_bytes(b"corrupt"));
    assert!(decode_wasm_command_stream(b"BAD!").is_err());
    let _ = SecurityBudget::strict_default();
}

#[test]
fn wasm_session_rejects_oversized_input_and_invalid_page_index() {
    let mut sess = WasmDocSession::new();
    sess.create_blank().unwrap();
    assert!(sess.render_page_rgba(99, 96).is_err());
    assert!(sess.render_pgxw(99, 96).is_err());
    assert!(sess.apply_copilot_edits("not valid json").is_err());
    assert_eq!(PGXW_STREAM_VERSION, 1);
}
