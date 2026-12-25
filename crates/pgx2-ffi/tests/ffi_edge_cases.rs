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
}
