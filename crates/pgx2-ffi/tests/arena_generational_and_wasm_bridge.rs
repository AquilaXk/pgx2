#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-ffi`: zero-unsafe generational handle arena lifecycle,
//! ABA stale-generation rejection, wrong-kind rejection, capacity bounds, PNG/PDF export,
//! and C11 header generation invariants.

use pgx2::{Dpi, PagesDocument};
use pgx2_contracts::SecurityBudget;
use pgx2_ffi::{
    emit_c11_header, FfiHandle, FfiHandleArena, Pgx2StatusCode, PGX2_ABI_VERSION_HEX,
    PGX2_NULL_HANDLE,
};

#[test]
fn generational_handle_arena_enforces_aba_safety_capacity_and_kind_checks() {
    let budget = SecurityBudget::strict_default();
    let doc = PagesDocument::new_blank_korean_a4("FFI Zero-Unsafe Arena 테스트 2026").unwrap();
    let zip_bytes = doc.package.to_zip_bytes().unwrap();

    let arena = FfiHandleArena::new(3);
    let h1 = arena
        .open_document_bytes(&zip_bytes, &budget, None)
        .unwrap();
    assert!(!h1.is_null() && h1.generation() >= 1);

    let png_h = arena.render_page_png_buffer(h1, 0, Dpi::Points72).unwrap();
    let png_bytes = arena.read_byte_buffer(png_h).unwrap();
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    let wrong_kind = arena
        .render_page_png_buffer(png_h, 0, Dpi::Points72)
        .unwrap_err();
    assert_eq!(wrong_kind, Pgx2StatusCode::WrongResourceKind);

    let pdf_h = arena.export_pdf_buffer(h1, Some("FFI PDF")).unwrap();
    let pdf_bytes = arena.read_byte_buffer(pdf_h).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));

    let cap_err = arena
        .open_document_bytes(&zip_bytes, &budget, None)
        .unwrap_err();
    assert_eq!(cap_err, Pgx2StatusCode::ArenaCapacityExceeded);

    assert_eq!(arena.release_handle(png_h), Pgx2StatusCode::Ok);
    assert_eq!(arena.release_handle(png_h), Pgx2StatusCode::StaleGeneration);
    assert_eq!(
        arena.read_byte_buffer(png_h).unwrap_err(),
        Pgx2StatusCode::StaleGeneration
    );
    assert_eq!(
        arena.release_handle(FfiHandle(PGX2_NULL_HANDLE)),
        Pgx2StatusCode::NullOrInvalidHandle
    );

    let h2 = arena
        .open_document_bytes(&zip_bytes, &budget, None)
        .unwrap();
    assert_eq!(h2.slot_index(), png_h.slot_index());
    assert!(h2.generation() > png_h.generation());
    assert_eq!(
        arena.read_byte_buffer(png_h).unwrap_err(),
        Pgx2StatusCode::StaleGeneration
    );

    assert_eq!(arena.release_handle(pdf_h), Pgx2StatusCode::Ok);
    assert_eq!(arena.release_handle(h1), Pgx2StatusCode::Ok);
    assert_eq!(arena.release_handle(h2), Pgx2StatusCode::Ok);
}

#[test]
fn c11_header_contains_frozen_abi_version_and_required_symbols() {
    let hdr = emit_c11_header();
    assert_eq!(PGX2_ABI_VERSION_HEX, 0x0100_0000);
    assert!(hdr.contains("#ifndef PGX2_CLEANROOM_FFI_H"));
    assert!(hdr.contains("0x01000000"));
    assert!(hdr.contains("Pgx2Handle") || hdr.contains("pgx2_handle") || hdr.contains("uint64_t"));
}
