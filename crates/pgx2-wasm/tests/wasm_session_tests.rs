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

#[test]
fn wasm_session_exact_dpi_hit_test_selection_ime_find_and_inspector_ops() {
    let mut sess = WasmDocSession::new();
    assert_eq!(sess.create_sample().expect("sample"), 2);

    let (w96, h96) = sess.render_page_rgba(0, 96).expect("render 96");
    let (w192, h192) = sess.render_page_rgba(0, 192).expect("render 192");
    assert!(
        (w192 as i32 - (w96 as i32) * 2).abs() <= 2,
        "192 DPI width {} should be ~2x 96 DPI width {}",
        w192,
        w96
    );
    assert!(
        (h192 as i32 - (h96 as i32) * 2).abs() <= 2,
        "192 DPI height {} should be ~2x 96 DPI height {}",
        h192,
        h96
    );

    let (wt, ht) = sess.render_page_rgba(0, 42).expect("thumbnail 42 dpi");
    assert!(wt < w96 && ht < h96);

    let layout_len = sess.get_pages_layout_json().expect("pages layout");
    let layout_json = std::str::from_utf8(&sess.last_out_bytes()[..layout_len]).expect("utf8");
    assert!(layout_json.contains("\"pageCount\":2"));
    assert!(layout_json.contains("\"spreadSlots\""));
    assert!(layout_json.contains("\"widthPt\""));

    let hit_len = sess.hit_test_json(0, 80.0, 90.0).expect("hit test");
    let hit_json = std::str::from_utf8(&sess.last_out_bytes()[..hit_len]).expect("utf8");
    assert!(hit_json.contains("\"utf16Offset\""));

    let sel_len = sess
        .get_selection_rects_json(0, 12, 192)
        .expect("selection rects");
    let sel_json = std::str::from_utf8(&sess.last_out_bytes()[..sel_len]).expect("utf8");
    assert!(sel_json.contains("\"rects\":[{"));

    let range_len = sess.read_utf16_range(0, 12).expect("read utf16");
    assert!(range_len > 0);

    let c1 = sess
        .set_ime_composition(true, 0, 0, "하")
        .expect("ime start");
    assert_eq!(c1, 1);
    let c2 = sess
        .set_ime_composition(false, 0, 1, "한글입력 ")
        .expect("ime commit");
    assert_eq!(c2, 5);
    let read_back = sess.read_utf16_range(0, 5).expect("read ime");
    assert_eq!(
        std::str::from_utf8(&sess.last_out_bytes()[..read_back]).expect("utf8"),
        "한글입력 "
    );

    let find_len = sess.find_text_json("한글입력", false).expect("find text");
    let find_json = std::str::from_utf8(&sess.last_out_bytes()[..find_len]).expect("utf8");
    assert!(
        find_json.contains("\"total\":1"),
        "expected 1 match, got: {}",
        find_json
    );

    sess.apply_character_style_json(
        r##"{"startUtf16":0,"endUtf16":2,"bold":true,"italic":true,"colorHex":"#0969da"}"##,
    )
    .expect("apply char style");
    sess.set_paragraph_style_json(r#"{"utf16Offset":0,"alignment":"center"}"#)
        .expect("set para alignment");
    sess.set_page_setup_json(
        r#"{"paperId":"na-letter","facingPages":true,"headerText":"H1","footerText":"F1"}"#,
    )
    .expect("set page setup");
    sess.mutate_table_cell_json(r#"{"tableIndex":0,"row":1,"col":0,"text":"UpdatedCell"}"#)
        .expect("mutate table cell");
    let fn_id = sess.insert_footnote(2, "Footnote note").expect("footnote");
    assert!(fn_id > 0);
    let lnk_id = sess
        .insert_hyperlink(0, 2, "https://example.org")
        .expect("hyperlink");
    assert!(lnk_id > 0);
    let toc_id = sess.insert_toc("Contents", 0).expect("toc");
    assert!(toc_id > 0);
    let _ = sess.resolve_tracked_changes(true).expect("resolve tracked");

    let meta_len = sess.get_document_metadata_json().expect("doc metadata");
    let meta_json = std::str::from_utf8(&sess.last_out_bytes()[..meta_len]).expect("utf8");
    assert!(meta_json.contains("\"paperId\":\"na-letter\""));
    assert!(meta_json.contains("\"facingPages\":true"));
    assert!(meta_json.contains("UpdatedCell"));

    let epub_len = sess.export_epub().expect("export epub");
    assert!(epub_len > 100);
    assert!(sess.last_out_bytes().starts_with(b"PK"));
    let epub_bytes = sess.last_out_bytes().to_vec();

    let md_len = sess.export_markdown().expect("export md");
    assert!(md_len > 10);

    let png_len = sess.export_png(0, 96).expect("export png");
    assert!(png_len > 100);
    assert!(sess.last_out_bytes().starts_with(b"\x89PNG\r\n\x1a\n"));

    let mut import_sess = WasmDocSession::new();
    assert!(import_sess.import_epub(&epub_bytes).expect("import epub") >= 1);
    assert!(
        import_sess
            .import_html("<html><body><h1>Imported</h1><p>Body text</p></body></html>")
            .expect("import html")
            >= 1
    );
    let docx_len = import_sess.export_docx().expect("export docx");
    let docx_bytes = import_sess.last_out_bytes()[..docx_len].to_vec();
    assert!(import_sess.import_docx(&docx_bytes).expect("import docx") >= 1);
}

#[test]
fn wasm_session_encrypted_iwpv2_inspect_save_and_open_roundtrip() {
    let mut sess = WasmDocSession::new();
    sess.create_blank().expect("blank");
    sess.edit_replace_utf16(0, 0, "Secret Encrypted Content")
        .expect("edit");

    let enc_len = sess
        .save_encrypted_pages("p@ssword-123", Some("hint-alpha"))
        .expect("save encrypted");
    let enc_bytes = sess.last_out_bytes()[..enc_len].to_vec();

    let insp = pgx2_wasm::inspect_bytes_json(&enc_bytes);
    assert!(insp.contains("\"encrypted\":true"), "inspect: {}", insp);
    assert!(
        insp.contains("\"passwordHint\":\"hint-alpha\""),
        "inspect: {}",
        insp
    );

    let mut reopen = WasmDocSession::new();
    assert!(reopen
        .open_bytes_with_password(&enc_bytes, "wrong-password")
        .is_err());
    assert_eq!(
        reopen
            .open_bytes_with_password(&enc_bytes, "p@ssword-123")
            .expect("open encrypted"),
        1
    );
    let n = reopen.read_utf16_range(0, 24).expect("read decrypted");
    assert_eq!(
        std::str::from_utf8(&reopen.last_out_bytes()[..n]).expect("utf8"),
        "Secret Encrypted Content"
    );
}

#[test]
fn wasm_session_non_ascii_hex_colors_and_large_copilot_json_do_not_panic_or_hang() {
    let mut sess = WasmDocSession::new();
    sess.create_blank().expect("blank");
    sess.edit_replace_utf16(0, 0, "Hello World").expect("edit");

    sess.apply_character_style_json(
        r##"{"startUtf16":0,"endUtf16":5,"bold":true,"colorHex":"#가나","backgroundHex":"#가나ab"}"##,
    )
    .expect("non-ASCII hex color should be ignored safely without panic");
    sess.set_page_setup_json(r##"{"sectionBackgroundHex":"#가나"}"##)
        .expect("non-ASCII sectionBackgroundHex should be ignored safely without panic");

    let big_text = "A".repeat(120_000);
    let big_payload = format!(
        r#"{{"edits":[{{"startUtf16":0,"endUtf16":5,"text":"{}"}}]}}"#,
        big_text
    );
    let out_len = sess
        .apply_copilot_edits(&big_payload)
        .expect("large copilot JSON should parse in linear time");
    assert!(out_len > 0);
}
