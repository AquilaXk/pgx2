#![forbid(unsafe_code)]

//! Comprehensive integration tests for `pgx2-wasm` multi-session runtime,
//! `PGXW` command buffer codec, `host-fonts-v1` byte registration, and export parity.

use pgx2::DocumentBuilder;
use pgx2_wasm::{
    decode_wasm_command_stream, render_page_scene_rgba_exact_dpi, replay_wasm_command_stream,
    verify_pages_bytes, WasmDocSession, WasmRpcSession, WasmSessionError, WasmSessionStore,
    MAX_WASM_DOCUMENT_BYTES, MAX_WASM_EXACT_DPI, MIN_WASM_EXACT_DPI,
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

#[test]
fn wasm_session_ops_cover_error_branches_and_unopened_guards() {
    let mut sess = WasmDocSession::new();
    assert!(sess.get_pages_layout_json().is_err());
    assert!(sess.hit_test_json(0, 10.0, 10.0).is_err());
    assert!(sess.get_selection_rects_json(0, 5, 96).is_err());
    assert!(sess.read_utf16_range(0, 5).is_err());
    assert!(sess.type_coalesced_utf16(0, "x").is_err());
    assert!(sess.set_ime_composition(true, 0, 0, "가").is_err());
    assert!(sess.find_text_json("abc", true).is_err());
    assert!(sess.save_encrypted_pages("pw", None).is_err());
    assert!(sess.export_epub().is_err());
    assert!(sess.export_markdown().is_err());
    assert!(sess.export_png(0, 96).is_err());
    assert!(sess.get_document_metadata_json().is_err());
    assert!(sess.get_selection_style_json(0, 1).is_err());
    assert!(sess
        .apply_character_style_json(r#"{"startUtf16":0,"endUtf16":1,"bold":true}"#)
        .is_err());
    assert!(sess
        .set_paragraph_style_json(r#"{"utf16Offset":0,"alignment":"left"}"#)
        .is_err());
    assert!(sess.set_page_setup_json(r#"{"paperId":"iso-a4"}"#).is_err());
    assert!(sess
        .mutate_table_cell_json(r#"{"tableIndex":0,"row":0,"col":0,"text":"a"}"#)
        .is_err());
    assert!(sess.insert_footnote(0, "fn").is_err());
    assert!(sess.delete_footnote(0).is_err());
    assert!(sess.insert_hyperlink(0, 1, "https://example.org").is_err());
    assert!(sess.insert_toc("TOC", 0).is_err());
    assert!(sess.resolve_tracked_changes(true).is_err());

    assert!(sess.open_bytes_with_password(&[], "pw").is_err());
    assert!(sess.open_template_bytes(&[]).is_err());
    assert!(sess.import_docx(&[]).is_err());
    assert!(sess.import_html("").is_err());
    assert!(sess.import_epub(&[]).is_err());

    sess.create_blank().expect("blank");
    assert!(sess.hit_test_json(99, 10.0, 10.0).is_err());
    assert!(sess.apply_character_style_json("not-json").is_err());
    assert!(sess.apply_character_style_json("[]").is_err());
    assert!(sess
        .apply_character_style_json(r#"{"startUtf16":2,"endUtf16":2,"bold":true}"#)
        .is_err());
    assert!(sess.set_paragraph_style_json("not-json").is_err());
    assert!(sess.set_paragraph_style_json("[]").is_err());
    assert!(sess.set_page_setup_json("not-json").is_err());
    assert!(sess.set_page_setup_json("[]").is_err());
    assert!(sess.mutate_table_cell_json("not-json").is_err());
    assert!(sess.mutate_table_cell_json("[]").is_err());
    assert!(sess
        .mutate_table_cell_json(r#"{"tableIndex":5,"row":0,"col":0,"text":"x"}"#)
        .is_err());
    assert!(sess.delete_footnote(0).is_err());
    assert!(sess.insert_hyperlink(5, 2, "https://example.org").is_err());
}

#[test]
fn wasm_session_ops_rich_styles_page_setup_tables_ime_search_and_template() {
    let mut sess = WasmDocSession::new();
    let sample_bytes = build_sample_pages_bytes();
    assert!(
        sess.open_template_bytes(&sample_bytes)
            .expect("open template")
            >= 1
    );

    sess.create_sample().expect("sample");
    sess.type_coalesced_utf16(0, "Alpha ").expect("coalesced 1");
    sess.type_coalesced_utf16(6, "Beta ").expect("coalesced 2");

    let rev_len = sess.read_utf16_range(11, 0).expect("reversed read");
    assert_eq!(
        std::str::from_utf8(&sess.last_out_bytes()[..rev_len]).expect("utf8"),
        "Alpha Beta "
    );

    let sel_rev = sess
        .get_selection_rects_json(11, 0, 96)
        .expect("reversed selection rects");
    assert!(std::str::from_utf8(&sess.last_out_bytes()[..sel_rev])
        .expect("utf8")
        .contains("\"startUtf16\":0,\"endUtf16\":11"));
    let sel_empty = sess
        .get_selection_rects_json(3, 3, 96)
        .expect("empty selection rects");
    assert!(std::str::from_utf8(&sess.last_out_bytes()[..sel_empty])
        .expect("utf8")
        .contains("\"rects\":[]"));

    let _ = sess.set_ime_composition(true, 0, 0, "ㄱ").expect("ime 1");
    let _ = sess.set_ime_composition(true, 0, 0, "가").expect("ime 2");
    let end_ime = sess
        .set_ime_composition(false, 0, 0, "가나 ")
        .expect("ime commit");
    assert_eq!(end_ime, 3);

    let f_cs = sess
        .find_text_json("Alpha", true)
        .expect("find case sensitive");
    assert!(std::str::from_utf8(&sess.last_out_bytes()[..f_cs])
        .expect("utf8")
        .contains("\"total\":1"));
    let f_miss = sess.find_text_json("ALPHA", true).expect("find miss");
    assert!(std::str::from_utf8(&sess.last_out_bytes()[..f_miss])
        .expect("utf8")
        .contains("\"total\":0"));
    let f_ci = sess.find_text_json("ALPHA", false).expect("find ci");
    assert!(std::str::from_utf8(&sess.last_out_bytes()[..f_ci])
        .expect("utf8")
        .contains("\"total\":1"));
    let f_empty = sess.find_text_json("", false).expect("find empty");
    assert!(std::str::from_utf8(&sess.last_out_bytes()[..f_empty])
        .expect("utf8")
        .contains("\"total\":0"));

    sess.apply_character_style_json(
        r##"{"startUtf16":0,"endUtf16":8,"bold":true,"italic":true,"underline":true,"strikethru":true,"superscript":true,"subscript":false,"monospace":true,"fontSizePt":15.5,"fontFamily":"Georgia","colorHex":"#dc2626","backgroundHex":"#fef08a"}"##,
    )
    .expect("apply full char style");
    let st_len = sess
        .get_selection_style_json(2, 5)
        .expect("selection style");
    let st_json = std::str::from_utf8(&sess.last_out_bytes()[..st_len]).expect("utf8");
    assert!(st_json.contains("\"bold\":true"));
    assert!(st_json.contains("\"italic\":true"));
    assert!(st_json.contains("\"underline\":true"));
    assert!(st_json.contains("\"strikethru\":true"));
    assert!(st_json.contains("\"fontFamily\":\"Georgia\""));
    assert!(st_json.contains("\"fontSizePt\":15.5"));
    assert!(st_json.contains("#dc2626") || st_json.contains("#DC2626"));

    sess.set_paragraph_style_json(r#"{"utf16Offset":0,"alignment":"right"}"#)
        .expect("align right");
    sess.set_paragraph_style_json(r#"{"utf16Offset":0,"alignment":"justified"}"#)
        .expect("align justified");
    sess.set_paragraph_style_json(
        r#"{"utf16Offset":0,"alignment":"center","spaceBeforePt":12.0,"spaceAfterPt":8.0,"lineSpacing":1.5,"leftIndentPt":18.0,"firstLineIndentPt":12.0,"fontSizePt":14.0,"bold":true,"italic":false,"fontFamily":"Helvetica","columns":2,"columnGapPt":20.0,"showColumnRule":true}"#,
    )
    .expect("rich paragraph style + columns");
    let st2_len = sess
        .get_selection_style_json(0, 1)
        .expect("style after rich");
    let st2_json = std::str::from_utf8(&sess.last_out_bytes()[..st2_len]).expect("utf8");
    assert!(st2_json.contains("\"alignment\":\"center\""));
    assert!(st2_json.contains("\"spaceBeforePt\":12.0"));
    assert!(st2_json.contains("\"lineSpacing\":1.50"));

    for pid in ["iso-a4", "na-legal", "iso-a5", "na-letter"] {
        let payload = format!(r#"{{"paperId":"{pid}"}}"#);
        sess.set_page_setup_json(&payload).expect("paper id");
    }
    sess.set_page_setup_json(
        r##"{"pageWidthPt":600.0,"pageHeightPt":800.0,"landscape":true,"leftMarginPt":40.0,"rightMarginPt":40.0,"topMarginPt":50.0,"bottomMarginPt":50.0,"headerMarginPt":24.0,"footerMarginPt":24.0,"headerSlots":["L","C","R"],"footerSlots":["FL","FC","FR"],"facingPages":true,"documentMode":"page_layout_canvas","sectionBackgroundHex":"#f8fafc"}"##,
    )
    .expect("full page setup");
    let pl_len = sess.get_pages_layout_json().expect("pages layout facing");
    let pl_json = std::str::from_utf8(&sess.last_out_bytes()[..pl_len]).expect("utf8");
    assert!(pl_json.contains("\"documentMode\":\"page_layout_canvas\""));
    assert!(pl_json.contains("\"facingPages\":true"));
    assert!(pl_json.contains("\"solo_right\""));

    sess.set_page_setup_json(r#"{"landscape":false,"documentMode":"word_processing"}"#)
        .expect("restore portrait wp");

    sess.mutate_table_cell_json(
        r#"{"tableIndex":0,"row":1,"col":1,"number":123.5,"align":"right","bold":true,"shaded":true}"#,
    )
    .expect("table number cell");
    sess.mutate_table_cell_json(r#"{"tableIndex":0,"row":1,"col":2,"bool":true,"align":"center"}"#)
        .expect("table bool cell");
    sess.mutate_table_cell_json(r#"{"tableIndex":0,"row":1,"col":0,"text":""}"#)
        .expect("table empty text cell");
    sess.mutate_table_cell_json(r#"{"tableIndex":0,"row":1,"col":0}"#)
        .expect("table omitted value cell");

    let fn_id = sess
        .insert_footnote(4, "Removable footnote")
        .expect("insert fn");
    assert!(fn_id > 0);
    sess.delete_footnote(4).expect("delete fn");

    let _ = sess.insert_toc("Section TOC", 1).expect("toc scope 1");
    let _ = sess.insert_toc("Next TOC", 2).expect("toc scope 2");

    for (x, y) in [(0.0, 0.0), (10.0, 120.0), (500.0, 120.0), (300.0, 900.0)] {
        let hlen = sess.hit_test_json(0, x, y).expect("hit test");
        let hjson = std::str::from_utf8(&sess.last_out_bytes()[..hlen]).expect("utf8");
        assert!(hjson.contains("\"kind\""));
    }

    let _ = sess.resolve_tracked_changes(false).expect("reject tracked");
    let meta_len = sess.get_document_metadata_json().expect("meta");
    let meta_json = std::str::from_utf8(&sess.last_out_bytes()[..meta_len]).expect("utf8");
    assert!(meta_json.contains("\"paragraphStyles\""));
    assert!(meta_json.contains("\"tocEntries\""));
}

#[test]
fn wasm_session_ops_tracked_changes_comments_and_docx_import_metadata() {
    use pgx2_contracts::SecurityBudget;
    use pgx2_interop::{
        export_ir_with_extensions_to_docx, InteropBlock, InteropComment, InteropDocumentIr,
        InteropIrExtensions, InteropSpan, InteropSpanExt, InteropTrackedChange,
    };
    use pgx2_model::TextAlignment;

    let budget = SecurityBudget::strict_default();
    let mut ir = InteropDocumentIr {
        title: "Tracked Review".to_string(),
        ..InteropDocumentIr::default()
    };
    ir.blocks.push(InteropBlock::Paragraph {
        alignment: TextAlignment::Left,
        spans: vec![
            InteropSpan::plain("Keep "),
            InteropSpan::plain("added"),
            InteropSpan::plain(" "),
            InteropSpan::plain("removed"),
        ],
    });
    let mut ext = InteropIrExtensions::default();
    let mut cm = InteropComment::default();
    cm.id = 1;
    cm.author = "QA".to_string();
    cm.text = "Check revision".to_string();
    ext.comments.push(cm);
    let mut se_ins = InteropSpanExt::default();
    se_ins.comment_ids = vec![1];
    se_ins.tracked_change = Some(InteropTrackedChange::Insertion {
        author: "Alice".to_string(),
        date_iso: None,
    });
    ext.span_ext.insert((0, 1), se_ins);
    let mut se_del = InteropSpanExt::default();
    se_del.tracked_change = Some(InteropTrackedChange::Deletion {
        author: "Bob".to_string(),
        date_iso: None,
    });
    ext.span_ext.insert((0, 3), se_del);

    let (docx, _) = export_ir_with_extensions_to_docx(&ir, &ext, &budget).expect("export docx");

    let mut s_accept = WasmDocSession::new();
    assert!(s_accept.import_docx(&docx).expect("import docx") >= 1);
    let mlen = s_accept.get_document_metadata_json().expect("meta before");
    let mjson = std::str::from_utf8(&s_accept.last_out_bytes()[..mlen]).expect("utf8");
    assert!(mjson.contains("\"comments\":[{"));
    assert!(mjson.contains("\"trackedChanges\":[{"));
    let accepted = s_accept.resolve_tracked_changes(true).expect("accept all");
    assert!(accepted >= 1);

    let mut s_reject = WasmDocSession::new();
    assert!(s_reject.import_docx(&docx).expect("import docx 2") >= 1);
    let rejected = s_reject.resolve_tracked_changes(false).expect("reject all");
    assert!(rejected >= 1);
}

#[test]
fn wasm_exact_dpi_rendering_matches_fractional_retina_and_fails_closed_on_invalid_bounds() {
    let mut sess = WasmDocSession::new();
    assert!(matches!(
        sess.render_page_scene_rgba_exact_dpi(0, 96.0),
        Err(WasmSessionError::NoDocumentOpen)
    ));
    assert!(!sess.last_error_bytes().is_empty());

    assert_eq!(sess.create_sample().expect("sample"), 2);

    let (w96_int, h96_int) = sess.render_page_rgba(0, 96).expect("int 96 dpi");
    let int_rgba = sess.last_rgba_bytes().to_vec();
    let (w96_f, h96_f) = sess
        .render_page_scene_rgba_exact_dpi(0, 96.0)
        .expect("exact 96.0 dpi");
    assert_eq!((w96_f, h96_f), (w96_int, h96_int));
    assert_eq!(
        sess.last_rgba_bytes(),
        int_rgba.as_slice(),
        "exact 96.0 DPI must preserve 0-LSB identity with integer 96 DPI"
    );

    let frac_dpi = 87.574f32;
    let (wf, hf) = sess
        .render_page_scene_rgba_exact_dpi(0, frac_dpi)
        .expect("fractional 87.574 dpi");
    assert_eq!(
        sess.last_rgba_bytes().len(),
        (wf as usize) * (hf as usize) * 4
    );

    let retina_frac_dpi = 96.0f32 * 1.15f32 * 1.5f32;
    let (wr, hr) = sess
        .render_page_scene_rgba_exact_dpi(0, retina_frac_dpi)
        .expect("fractional retina dpi");
    let (w_int_floor, _) = sess
        .render_page_scene_rgba_exact_dpi(0, retina_frac_dpi.floor())
        .expect("floor retina dpi");
    assert!(
        wr > w_int_floor,
        "exact fractional Retina DPI {} width {} should exceed floored DPI width {}",
        retina_frac_dpi,
        wr,
        w_int_floor
    );
    assert!(hr > hf);

    let mut ed = DocumentBuilder::a4_korean()
        .paragraph("Exact DPI free-function check")
        .build_editor()
        .expect("editor");
    let (scene, _) = ed.layout(pgx2::Dpi::Css96).expect("layout");
    let page0 = &scene.pages[0];
    let (img, stats) = render_page_scene_rgba_exact_dpi(page0, 144.5).expect("free fn exact dpi");
    let expected_w = (((page0.width.0 as f32) * (144.5 / (72.0 * 64.0))).round() as u32).max(1);
    let expected_h = (((page0.height.0 as f32) * (144.5 / (72.0 * 64.0))).round() as u32).max(1);
    assert_eq!((img.width, img.height), (expected_w, expected_h));
    assert_eq!((stats.width_px, stats.height_px), (expected_w, expected_h));
    assert!(img.rgba.len() <= MAX_WASM_DOCUMENT_BYTES);

    assert_eq!(MIN_WASM_EXACT_DPI, 1.0);
    assert_eq!(MAX_WASM_EXACT_DPI, 600.0);

    for bad_dpi in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -96.0,
        0.5,
        600.1,
        10_000.0,
    ] {
        let err = sess
            .render_page_scene_rgba_exact_dpi(0, bad_dpi)
            .expect_err("invalid DPI must fail closed");
        assert!(
            matches!(err, WasmSessionError::InvalidDpi(_)),
            "expected InvalidDpi for {}, got {:?}",
            bad_dpi,
            err
        );
        assert!(!sess.last_error_bytes().is_empty());
        assert!(render_page_scene_rgba_exact_dpi(page0, bad_dpi).is_err());
    }

    assert!(matches!(
        sess.render_page_scene_rgba_exact_dpi(99, 96.0),
        Err(WasmSessionError::PageOutOfRange { .. })
    ));

    let cap_err = sess
        .render_page_scene_rgba_exact_dpi(0, 600.0)
        .expect_err("A4 at 600 DPI exceeds 64 MiB WASM transfer cap and must fail closed");
    assert!(
        cap_err.to_string().contains("transfer cap") || cap_err.to_string().contains("budget"),
        "unexpected cap error: {}",
        cap_err
    );
}
