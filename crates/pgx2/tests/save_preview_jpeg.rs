#![forbid(unsafe_code)]

//! Tests for optional page-1 JPEG preview generation on save (`preview.jpg` and `QuickLook/Thumbnail.jpg`).

use pgx2::prelude::*;
use pgx2::DiagnosticStage;
use pgx2_image::{decode_jpeg, probe_image_header};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

static PREVIEW_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

#[test]
fn save_pages_bytes_with_preview_writes_bounded_decodable_jpegs() {
    let budget = SecurityBudget::strict_default();
    let mut editor = PagesBuilder::a4_korean()
        .heading1("Preview Generation Test")
        .paragraph("First-page rasterization encoded as baseline JPEG previews.")
        .build_editor()
        .expect("build editor");

    let opts = SavePreviewOptions::default()
        .with_render_dpi(72)
        .with_preview_max_edge(512)
        .with_thumbnail_max_edge(256)
        .with_jpeg_quality(80)
        .with_procedural_fallback(true);

    let zip_bytes = editor
        .save_pages_bytes_with_preview(&opts, &budget)
        .expect("save with preview");

    let thumb = Editor::extract_quicklook_thumbnail_bytes(&zip_bytes, &budget)
        .expect("extract thumbnail")
        .expect("QuickLook/Thumbnail.jpg must exist");
    let thumb_hdr = probe_image_header(&thumb, &budget).expect("probe thumbnail jpeg");
    assert_eq!(thumb_hdr.format, ImageFormat::Jpeg);
    assert!(thumb_hdr.oriented_width <= 256 && thumb_hdr.oriented_height <= 256);
    let decoded_thumb = decode_jpeg(&thumb, &budget).expect("decode thumbnail jpeg");
    assert_eq!(decoded_thumb.width, thumb_hdr.oriented_width);
    assert_eq!(decoded_thumb.height, thumb_hdr.oriented_height);

    let reopened = Editor::open_bytes_with_budget(&zip_bytes, &budget).expect("reopen archive");
    let preview = reopened
        .session()
        .doc
        .package
        .raw_assets
        .get("preview.jpg")
        .expect("preview.jpg must exist");
    let prev_hdr = probe_image_header(preview, &budget).expect("probe preview jpeg");
    assert_eq!(prev_hdr.format, ImageFormat::Jpeg);
    assert!(prev_hdr.oriented_width <= 512 && prev_hdr.oriented_height <= 512);
    assert!(prev_hdr.oriented_height >= thumb_hdr.oriented_height);
    let _ = decode_jpeg(preview, &budget).expect("decode preview jpeg");
}

#[test]
fn save_package_dir_with_preview_and_byte_cap_fail_closed() {
    let budget = SecurityBudget::strict_default();
    let mut editor = PagesBuilder::a4_korean()
        .heading1("Directory Preview Test")
        .paragraph("Bundle directory save with JPEG preview assets.")
        .build_editor()
        .expect("build editor");

    let tight_opts = SavePreviewOptions::default()
        .with_render_dpi(72)
        .with_procedural_fallback(true)
        .with_max_jpeg_bytes(64);
    let err = editor
        .refresh_preview_images(&tight_opts, &budget)
        .expect_err("must fail closed when JPEG exceeds max_jpeg_bytes");
    assert_eq!(err.stage, DiagnosticStage::Contracts);

    let seq = PREVIEW_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "pgx2_save_preview_dir_{}_{}",
        std::process::id(),
        seq
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let dst = root.join("with_preview.pages");

    let opts = SavePreviewOptions::default()
        .with_render_dpi(72)
        .with_preview_max_edge(400)
        .with_thumbnail_max_edge(200)
        .with_procedural_fallback(true);
    editor
        .save_package_dir_atomic_with_preview(&dst, &opts, &budget)
        .expect("save package dir with preview");
    assert!(dst.join("preview.jpg").is_file());
    assert!(dst.join("QuickLook/Thumbnail.jpg").is_file());

    let reopened = Editor::open_path(&dst).expect("reopen dir bundle with preview");
    assert!(reopened
        .session()
        .doc
        .package
        .quicklook_thumbnail()
        .is_some());
    let _ = fs::remove_dir_all(&root);
}
