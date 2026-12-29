#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::CancelToken;
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use pgx2_ffi::{
    emit_c11_header, FfiHandle, FfiHandleArena, Pgx2StatusCode, PGX2_ABI_VERSION_HEX,
    PGX2_NULL_HANDLE,
};
use pgx2_wasm::{
    compile_full_page_wasm_commands, decode_wasm_command_stream, replay_wasm_command_stream,
    WasmIncrementalViewport, WasmRpcSession, WasmStreamError, PGXW_MAGIC,
};
use std::fs;

#[test]
fn suite_146_wave9_ffi_generational_handle_aba_and_double_free_isolation() {
    let sample = fs::read(sample_pages_path("swifttext_Sample.pages")).unwrap();
    let budget = SecurityBudget::strict_default();
    let arena = FfiHandleArena::new(3);

    assert_eq!(
        arena.release_handle(FfiHandle(PGX2_NULL_HANDLE)),
        Pgx2StatusCode::NullOrInvalidHandle
    );

    let h1 = arena.open_document_bytes(&sample, &budget, None).unwrap();
    let h2 = arena.open_document_bytes(&sample, &budget, None).unwrap();
    let h3 = arena.open_document_bytes(&sample, &budget, None).unwrap();
    assert_eq!(
        arena.open_document_bytes(&sample, &budget, None),
        Err(Pgx2StatusCode::ArenaCapacityExceeded)
    );

    assert_eq!(arena.release_handle(h2), Pgx2StatusCode::Ok);
    assert_eq!(arena.release_handle(h2), Pgx2StatusCode::StaleGeneration);

    let h2_reused = arena.open_document_bytes(&sample, &budget, None).unwrap();
    assert_eq!(h2_reused.slot_index(), h2.slot_index());
    assert_ne!(h2_reused.generation(), h2.generation());
    assert_eq!(
        arena.snapshot_text_buffer(h2),
        Err(Pgx2StatusCode::StaleGeneration)
    );
    assert!(arena.contains_valid_handle(h2_reused));

    assert_eq!(arena.release_handle(h1), Pgx2StatusCode::Ok);
    assert_eq!(arena.release_handle(h3), Pgx2StatusCode::Ok);
    assert_eq!(arena.release_handle(h2_reused), Pgx2StatusCode::Ok);
    assert_eq!(arena.live_handle_count(), 0);
}

#[test]
fn suite_147_wave9_ffi_edit_undo_redo_and_all_export_buffers() {
    let mut ed = DocumentBuilder::a4_korean()
        .heading1("Wave 9 FFI 멀티 포맷 내보내기 검증")
        .paragraph("Zero-unsafe handle boundary export test.")
        .build_editor()
        .unwrap();
    let raw = ed.flush_and_save_pages_bytes().unwrap();

    let arena = FfiHandleArena::default();
    let budget = SecurityBudget::strict_default();
    let doc_h = arena.open_document_bytes(&raw, &budget, None).unwrap();

    assert_eq!(
        arena.replace_text_utf16(doc_h, 0, 0, "[선두삽입] "),
        Pgx2StatusCode::Ok
    );
    let snap1 = arena.snapshot_text_buffer(doc_h).unwrap();
    assert!(String::from_utf8(arena.read_byte_buffer(snap1).unwrap())
        .unwrap()
        .starts_with("[선두삽입] "));
    assert_eq!(arena.release_handle(snap1), Pgx2StatusCode::Ok);

    assert_eq!(arena.undo(doc_h), Pgx2StatusCode::Ok);
    assert_eq!(arena.redo(doc_h), Pgx2StatusCode::Ok);

    let pages_h = arena.save_pages_buffer(doc_h).unwrap();
    assert!(arena
        .read_byte_buffer(pages_h)
        .unwrap()
        .starts_with(b"PK\x03\x04"));
    let pdf_h = arena.export_pdf_buffer(doc_h, Some("FFI PDF")).unwrap();
    assert!(arena
        .read_byte_buffer(pdf_h)
        .unwrap()
        .starts_with(b"%PDF-1.7\n"));
    let docx_h = arena.export_docx_buffer(doc_h, Some("FFI DOCX")).unwrap();
    assert!(arena
        .read_byte_buffer(docx_h)
        .unwrap()
        .starts_with(b"PK\x03\x04"));
    let html_h = arena.export_html5_buffer(doc_h, Some("FFI HTML5")).unwrap();
    assert!(String::from_utf8(arena.read_byte_buffer(html_h).unwrap())
        .unwrap()
        .contains("<!DOCTYPE html>"));
    let epub_h = arena.export_epub3_buffer(doc_h, Some("FFI EPUB3")).unwrap();
    assert!(pgx2_interop::verify_ocf_uncompressed_mimetype(
        &arena.read_byte_buffer(epub_h).unwrap()
    ));
    let png_h = arena
        .render_page_png_buffer(doc_h, 0, Dpi::Points72)
        .unwrap();
    assert!(arena
        .read_byte_buffer(png_h)
        .unwrap()
        .starts_with(b"\x89PNG\r\n\x1a\n"));

    assert_eq!(
        arena.replace_text_utf16(png_h, 0, 0, "wrong_kind"),
        Pgx2StatusCode::WrongResourceKind
    );

    for h in [pages_h, pdf_h, docx_h, html_h, epub_h, png_h, doc_h] {
        assert_eq!(arena.release_handle(h), Pgx2StatusCode::Ok);
    }
    assert_eq!(arena.live_handle_count(), 0);
}

#[test]
fn suite_148_wave9_ffi_cancel_token_crypto_error_and_c11_header_contract() {
    let arena = FfiHandleArena::new(8);
    let budget = SecurityBudget::strict_default();
    let tok = CancelToken::new();
    tok.cancel();
    let sample = fs::read(sample_pages_path("emoji.pages")).unwrap();
    assert_eq!(
        arena.open_document_bytes(&sample, &budget, Some(&tok)),
        Err(Pgx2StatusCode::Cancelled)
    );
    assert!(arena.last_diagnostic_json().contains("PGX2-B099"));

    let mut ed = DocumentBuilder::a4_korean()
        .paragraph("FFI 암호화 문서")
        .build_editor()
        .unwrap();
    let enc = ed.save_encrypted_pages_bytes("FfiPass#1", None).unwrap();
    assert_eq!(
        arena.open_encrypted_document_bytes(&enc, "WrongPass"),
        Err(Pgx2StatusCode::CryptoIntegrityFault)
    );
    let enc_h = arena
        .open_encrypted_document_bytes(&enc, "FfiPass#1")
        .unwrap();
    assert_eq!(arena.release_handle(enc_h), Pgx2StatusCode::Ok);

    let hdr = emit_c11_header();
    assert!(hdr.contains("#ifndef PGX2_FFI_H"));
    assert!(hdr.contains(&format!("0x{:08X}U", PGX2_ABI_VERSION_HEX)));
    assert!(hdr.contains("pgx2_doc_open_bytes"));
    assert!(hdr.contains("pgx2_handle_release"));
}

#[test]
fn suite_149_wave9_wasm_full_and_incremental_64x64_tile_command_streams() {
    let mut builder = DocumentBuilder::a4_korean().heading1("Wave 9 WASM 증분 타일 스트림");
    for i in 0..24 {
        builder = builder.paragraph(&format!(
            "문단 {}: Canvas2D/WebGPU 바이너리 커맨드 인코딩.",
            i + 1
        ));
    }
    let mut ed = builder.build_editor().unwrap();
    let (scene1, _) = ed.layout(Dpi::Css96).unwrap();

    let full = compile_full_page_wasm_commands(&scene1.pages[0], 96);
    assert_eq!(&full.bytes[..4], &PGXW_MAGIC);
    let rep_full = replay_wasm_command_stream(&full.bytes).unwrap();
    assert!(!rep_full.incremental);
    assert!(rep_full.text_runs >= 12);

    let mut vp = WasmIncrementalViewport::new(96);
    let init_frame = vp.compile_next_frame(&scene1.pages[0]);
    assert_eq!(init_frame.dirty_tiles_encoded, init_frame.total_tiles);

    ed.session_mut()
        .replace_text_utf16(Utf16Offset(0), Utf16Offset(0), "수정!", "wasm_delta")
        .unwrap();
    let (scene2, _) = ed.layout(Dpi::Css96).unwrap();
    let delta_frame = vp.compile_next_frame(&scene2.pages[0]);
    assert!(delta_frame.dirty_tiles_encoded < delta_frame.total_tiles / 2);
    assert!(delta_frame.bytes.len() < init_frame.bytes.len() / 2);

    let rep_delta = replay_wasm_command_stream(&delta_frame.bytes).unwrap();
    assert!(rep_delta.incremental);
    assert_eq!(rep_delta.scissor_tiles, delta_frame.dirty_tiles_encoded);

    let mut bad = delta_frame.bytes.clone();
    let idx = bad.len() - 10;
    bad[idx] ^= 0x44;
    assert!(matches!(
        decode_wasm_command_stream(&bad),
        Err(WasmStreamError::ChecksumMismatch { .. })
    ));
}

#[test]
fn suite_150_wave9_wasm_binary_rpc_all_six_real_pages_samples() {
    for &(name, _) in REAL_SAMPLE_CORPUS {
        let raw = fs::read(sample_pages_path(name)).unwrap();
        let mut sess = WasmRpcSession::new(96);

        let open_pkt = WasmRpcSession::build_request_packet(0x01, 1, &raw);
        let open_rep = sess.dispatch_packet(&open_pkt);
        let (st, rid, meta_json) = WasmRpcSession::unpack_reply_packet(&open_rep).unwrap();
        assert_eq!((st, rid), (0, 1), "RPC open failed for {}", name);
        assert!(std::str::from_utf8(meta_json)
            .unwrap()
            .contains("\"engine_version\""));

        let cmd_pkt = WasmRpcSession::build_request_packet(0x05, 2, &0u32.to_le_bytes());
        let cmd_rep = sess.dispatch_packet(&cmd_pkt);
        let (st2, _, cmd_bytes) = WasmRpcSession::unpack_reply_packet(&cmd_rep).unwrap();
        assert_eq!(st2, 0);
        let stats = replay_wasm_command_stream(cmd_bytes).unwrap();
        assert!(stats.width_px > 400 && stats.height_px > 400);
    }
}
