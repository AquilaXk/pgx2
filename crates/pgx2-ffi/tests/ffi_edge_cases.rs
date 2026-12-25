#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-ffi`: generational handle packing/staleness,
//! arena capacity bounds, document/buffer lifecycle, exports, corpus indexing, and C11 header.

use pgx2::PagesDocument;
use pgx2_contracts::SecurityBudget;
use pgx2_ffi::*;

#[test]
fn ffi_handle_bit_packing_and_null_sentinels_are_exact() {
    assert!(FfiHandle(PGX2_NULL_HANDLE).is_null());
    assert!(FfiHandle::pack(5, 0).is_null());

    let h = FfiHandle::pack(42, 7);
    assert!(!h.is_null());
    assert_eq!(h.slot_index(), 42);
    assert_eq!(h.generation(), 7);
    assert_eq!(PGX2_ABI_VERSION_HEX, 0x0100_0000);
}

#[test]
fn ffi_arena_document_edit_undo_redo_exports_and_stale_handle_rejection() {
    let arena = FfiHandleArena::new(32);
    let doc = PagesDocument::new_blank_korean_a4("FFI initial body").unwrap();
    let bytes = doc.package.to_zip_bytes().unwrap();

    let h = arena
        .open_document_bytes(&bytes, &SecurityBudget::strict_default(), None)
        .unwrap();
    assert!(arena.contains_valid_handle(h));
    assert_eq!(arena.live_handle_count(), 1);

    assert_eq!(
        arena.replace_text_utf16(h, 4, 11, "updated"),
        Pgx2StatusCode::Ok
    );
    let txt_h = arena.snapshot_text_buffer(h).unwrap();
    let txt = String::from_utf8(arena.read_byte_buffer(txt_h).unwrap()).unwrap();
    assert!(txt.contains("FFI updated body"));

    assert_eq!(arena.undo(h), Pgx2StatusCode::Ok);
    assert_eq!(arena.redo(h), Pgx2StatusCode::Ok);

    let pdf_h = arena.export_pdf_buffer(h, None).unwrap();
    assert!(arena
        .read_byte_buffer(pdf_h)
        .unwrap()
        .starts_with(b"%PDF-1.7"));

    let docx_h = arena.export_docx_buffer(h, None).unwrap();
    assert!(arena
        .read_byte_buffer(docx_h)
        .unwrap()
        .starts_with(b"PK\x03\x04"));

    let html_h = arena.export_html5_buffer(h, None).unwrap();
    let html = String::from_utf8(arena.read_byte_buffer(html_h).unwrap()).unwrap();
    assert!(html.contains("FFI updated body"));

    let epub_h = arena.export_epub3_buffer(h, None).unwrap();
    assert!(arena
        .read_byte_buffer(epub_h)
        .unwrap()
        .starts_with(b"PK\x03\x04"));

    let png_h = arena
        .render_page_png_buffer(h, 0, pgx2::Dpi::Custom(72))
        .unwrap();
    assert!(arena
        .read_byte_buffer(png_h)
        .unwrap()
        .starts_with(&[0x89, 0x50, 0x4E, 0x47]));

    let saved_h = arena.save_pages_buffer(h).unwrap();
    assert!(arena
        .read_byte_buffer(saved_h)
        .unwrap()
        .starts_with(b"PK\x03\x04"));

    assert_eq!(
        arena.read_byte_buffer(h),
        Err(Pgx2StatusCode::WrongResourceKind)
    );
    assert_eq!(arena.release_handle(h), Pgx2StatusCode::Ok);
    assert!(!arena.contains_valid_handle(h));
    assert_eq!(arena.undo(h), Pgx2StatusCode::StaleGeneration);
    assert_eq!(
        arena.undo(FfiHandle(PGX2_NULL_HANDLE)),
        Pgx2StatusCode::NullOrInvalidHandle
    );
}

#[test]
fn ffi_arena_enforces_capacity_and_corpus_and_header_contracts() {
    let tiny = FfiHandleArena::new(2);
    let c1 = tiny.create_corpus_index().unwrap();
    let c2 = tiny.create_corpus_index().unwrap();
    assert_eq!(
        tiny.create_corpus_index(),
        Err(Pgx2StatusCode::ArenaCapacityExceeded)
    );
    assert_eq!(tiny.release_handle(c1), Pgx2StatusCode::Ok);
    assert_eq!(tiny.release_handle(c2), Pgx2StatusCode::Ok);

    assert!(tiny
        .open_document_bytes(b"bad", &SecurityBudget::strict_default(), None)
        .is_err());
    assert!(!tiny.last_diagnostic_json().is_empty());

    let table = [(1u64, 10u64), (2, 20), (3, 30)];
    assert_eq!(naive_linear_handle_scan(&table, 2), Some(20));
    assert_eq!(naive_linear_handle_scan(&table, 9), None);

    let header = emit_c11_header();
    assert!(header.contains("PGX2_ABI_VERSION"));
    assert!(header.contains("pgx2_handle_t"));
    assert!(header.contains("pgx2_doc_open_buffer"));
}

#[test]
fn extern_c_handle_table_roundtrip_without_unsafe() {
    assert_eq!(pgx2_abi_version(), PGX2_ABI_VERSION_HEX);
    let arena_id = pgx2_arena_create(16);
    assert_ne!(arena_id, PGX2_NULL_HANDLE);

    let doc = PagesDocument::new_blank_korean_a4("Extern-C zero-unsafe handle test").unwrap();
    let raw = doc.package.to_zip_bytes().unwrap();

    let in_buf = pgx2_buf_create(arena_id);
    assert_ne!(in_buf, PGX2_NULL_HANDLE);
    for chunk in raw.chunks(8) {
        let mut word_bytes = [0u8; 8];
        word_bytes[..chunk.len()].copy_from_slice(chunk);
        assert_eq!(
            pgx2_buf_push_u64(
                arena_id,
                in_buf,
                u64::from_le_bytes(word_bytes),
                chunk.len() as u32
            ),
            Pgx2StatusCode::Ok
        );
    }
    assert_eq!(pgx2_buf_len(arena_id, in_buf), raw.len());

    let doc_h = pgx2_doc_open_buffer(arena_id, in_buf);
    assert_ne!(doc_h, PGX2_NULL_HANDLE);
    assert_eq!(pgx2_arena_last_status(arena_id), Pgx2StatusCode::Ok);

    let edit_buf = pgx2_buf_create(arena_id);
    let prefix = b"[C-ABI] ";
    assert_eq!(
        pgx2_buf_push_u64(arena_id, edit_buf, u64::from_le_bytes(*prefix), 8),
        Pgx2StatusCode::Ok
    );
    assert_eq!(
        pgx2_doc_replace_utf16_buffer(arena_id, doc_h, 0, 0, edit_buf),
        Pgx2StatusCode::Ok
    );

    let snap_h = pgx2_doc_snapshot_text(arena_id, doc_h);
    let snap_len = pgx2_buf_len(arena_id, snap_h);
    let mut recovered = Vec::with_capacity(snap_len);
    let mut off = 0usize;
    while off < snap_len {
        let w = pgx2_buf_read_u64(arena_id, snap_h, off).to_le_bytes();
        let take = (snap_len - off).min(8);
        recovered.extend_from_slice(&w[..take]);
        off += take;
    }
    assert!(String::from_utf8(recovered)
        .unwrap()
        .starts_with("[C-ABI] "));

    assert_eq!(pgx2_doc_undo(arena_id, doc_h), Pgx2StatusCode::Ok);
    assert_eq!(pgx2_doc_redo(arena_id, doc_h), Pgx2StatusCode::Ok);

    let pdf_h = pgx2_doc_export_pdf(arena_id, doc_h);
    assert_ne!(pdf_h, PGX2_NULL_HANDLE);
    assert_eq!(
        &pgx2_buf_read_u64(arena_id, pdf_h, 0).to_le_bytes()[..5],
        b"%PDF-"
    );

    let png_h = pgx2_doc_render_png(arena_id, doc_h, 0, 72);
    assert_ne!(png_h, PGX2_NULL_HANDLE);
    assert_eq!(
        &pgx2_buf_read_u64(arena_id, png_h, 0).to_le_bytes()[..4],
        b"\x89PNG"
    );

    for h in [in_buf, edit_buf, snap_h, pdf_h, png_h, doc_h] {
        assert_eq!(pgx2_handle_release(arena_id, h), Pgx2StatusCode::Ok);
    }
    assert_eq!(pgx2_arena_live_count(arena_id), 0);
    assert_eq!(pgx2_arena_destroy(arena_id), Pgx2StatusCode::Ok);
    assert_eq!(
        pgx2_arena_destroy(arena_id),
        Pgx2StatusCode::NullOrInvalidHandle
    );
}
