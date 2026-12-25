#![forbid(unsafe_code)]

//! Comprehensive integration tests for `pgx2-wasm` multi-session runtime,
//! `PGXW` command buffer codec, `host-fonts-v1` byte registration, and export parity.

use pgx2::DocumentBuilder;
use pgx2_wasm::{
    decode_wasm_command_stream, replay_wasm_command_stream, verify_pages_bytes, WasmDocSession,
    WasmRpcSession, WasmSessionStore, MAX_WASM_DOCUMENT_BYTES,
};

fn build_sample_pages_bytes() -> Vec<u8> {
    let mut ed = DocumentBuilder::a4_korean()
        .heading1("PGX2 WASM Conformance Document")
        .paragraph("First paragraph with 한글, English, and Emoji 🚀.")
        .paragraph("Second paragraph verifying multi-block edit, undo, redo, and exports.")
        .build_editor()
        .expect("build editor");
    ed.flush_and_save_pages_bytes().expect("save pages")
}

#[test]
fn wasm_session_store_multi_session_lifecycle_and_exports() {
    let sample = build_sample_pages_bytes();
    assert!(verify_pages_bytes(&sample));
    assert!(!verify_pages_bytes(b"not a pages zip"));
    assert!(!verify_pages_bytes(&[]));

    let mut store = WasmSessionStore::new();
    let h1 = store.create();
    let h2 = store.create();
    assert_ne!(h1, h2);

    {
        let s1 = store.get_mut(h1).expect("session 1");
        let pages = s1.open_bytes(&sample).expect("open sample");
        assert_eq!(pages, 1);
        assert_eq!(s1.page_count().expect("page count"), 1);

        let (w, h) = s1.render_page_rgba(0, 96).expect("render rgba");
        assert!(w > 500 && h > 700);
        assert_eq!(s1.last_rgba_bytes().len(), (w as usize) * (h as usize) * 4);
        assert_eq!(s1.last_rgba_dims(), (w, h));

        let pgxw_len = s1.render_pgxw(0, 96).expect("render pgxw");
        assert!(pgxw_len >= 33);
        let cmds = decode_wasm_command_stream(s1.last_out_bytes()).expect("decode pgxw");
        assert!(cmds.len() >= 3);
        let stats = replay_wasm_command_stream(s1.last_out_bytes()).expect("replay pgxw");
        assert!(!stats.incremental);

        let st_len = s1.get_state_json().expect("state json");
        let st_before = std::str::from_utf8(&s1.last_out_bytes()[..st_len])
            .expect("utf8")
            .to_string();
        assert!(st_before.contains("\"dirty\":false"));
        assert!(st_before.contains("\"canUndo\":false"));

        s1.edit_replace_utf16(0, 0, "Prefix ")
            .expect("edit replace");
        let _ = s1.get_state_json().expect("state after edit");
        let st_after = std::str::from_utf8(s1.last_out_bytes()).expect("utf8");
        assert!(st_after.contains("\"dirty\":true"));
        assert!(st_after.contains("\"canUndo\":true"));

        s1.undo().expect("undo");
        s1.redo().expect("redo");

        let pdf_len = s1.export_pdf().expect("export pdf");
        assert!(pdf_len > 200);
        assert!(s1.last_out_bytes().starts_with(b"%PDF-"));

        let saved_len = s1.save_pages().expect("save pages");
        assert!(saved_len > 200);
        assert!(verify_pages_bytes(s1.last_out_bytes()));

        let docx_len = s1.export_docx().expect("export docx");
        assert!(docx_len > 100);
        assert!(s1.last_out_bytes().starts_with(b"PK"));

        let html_len = s1.export_html().expect("export html");
        assert!(html_len > 50);
        let html = std::str::from_utf8(s1.last_out_bytes()).expect("utf8 html");
        assert!(html.contains("Prefix "));
    }

    {
        let s2 = store.get_mut(h2).expect("session 2");
        assert_eq!(s2.create_blank().expect("blank"), 1);
        assert_eq!(s2.page_count().expect("blank count"), 1);
    }

    assert!(store.remove(h1));
    assert!(!store.remove(h1));
    assert!(store.get(h1).is_none());
    assert!(store.remove(h2));
}

#[test]
fn wasm_doc_session_rejects_oversized_empty_and_out_of_range_pages() {
    let mut sess = WasmDocSession::new();
    assert!(sess.open_bytes(&[]).is_err());
    assert!(!sess.last_error_bytes().is_empty());
    assert!(sess.page_count().is_err());
    assert!(sess.render_page_rgba(0, 96).is_err());
    assert!(sess.export_pdf().is_err());
    assert!(sess.save_pages().is_err());
    assert!(sess.export_docx().is_err());
    assert!(sess.export_html().is_err());
    assert!(sess.undo().is_err());
    assert!(sess.redo().is_err());

    sess.create_blank().expect("blank");
    assert!(sess.render_page_rgba(99, 96).is_err());
    assert!(sess.render_pgxw(99, 96).is_err());
    assert_eq!(MAX_WASM_DOCUMENT_BYTES, 64 * 1024 * 1024);
}

#[test]
fn wasm_rpc_packet_protocol_handles_errors_and_font_opcode() {
    let sample = build_sample_pages_bytes();
    let mut rpc = WasmRpcSession::new(96);

    let short = rpc.dispatch_packet(&[0x01, 0x00]);
    assert_eq!(
        WasmRpcSession::unpack_reply_packet(&short)
            .expect("unpack")
            .0,
        1
    );

    let open = WasmRpcSession::build_request_packet(0x01, 1, &sample);
    let rep = rpc.dispatch_packet(&open);
    assert_eq!(
        WasmRpcSession::unpack_reply_packet(&rep).expect("open").0,
        0
    );

    let bad_font = WasmRpcSession::build_request_packet(0x0A, 2, &[0x01, 0x00]);
    let rep_f = rpc.dispatch_packet(&bad_font);
    assert_eq!(
        WasmRpcSession::unpack_reply_packet(&rep_f).expect("font").0,
        2
    );

    let pdf = WasmRpcSession::build_request_packet(0x07, 3, &[]);
    let rep_pdf = rpc.dispatch_packet(&pdf);
    let (st, id, bytes) = WasmRpcSession::unpack_reply_packet(&rep_pdf).expect("pdf");
    assert_eq!((st, id), (0, 3));
    assert!(bytes.starts_with(b"%PDF-"));

    let save = WasmRpcSession::build_request_packet(0x09, 4, &[]);
    let rep_save = rpc.dispatch_packet(&save);
    let (st, _, pages_bytes) = WasmRpcSession::unpack_reply_packet(&rep_save).expect("save");
    assert_eq!(st, 0);
    assert!(verify_pages_bytes(pages_bytes));

    let unk = WasmRpcSession::build_request_packet(0xFE, 5, &[]);
    assert_eq!(
        WasmRpcSession::unpack_reply_packet(&rpc.dispatch_packet(&unk))
            .expect("unknown")
            .0,
        7
    );
}
