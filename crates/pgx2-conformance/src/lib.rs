#![forbid(unsafe_code)]

//! Integration conformance fixture path helpers for the `pgx2` workspace.

use std::path::{Path, PathBuf};

/// Returns the workspace root directory containing `fixtures/samples/`.
pub fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(|p| p.parent())
        .unwrap_or(manifest)
        .to_path_buf()
}

/// Resolves a fixture file inside `fixtures/samples/`.
pub fn sample_pages_path(file_name: &str) -> PathBuf {
    workspace_root()
        .join("fixtures")
        .join("samples")
        .join(file_name)
}

/// Core 6 permissive OSS `.pages` fixtures with pinned byte lengths.
pub const REAL_SAMPLE_CORPUS: &[(&str, usize)] = &[
    ("swifttext_Sample.pages", 97_957),
    ("emoji.pages", 99_073),
    ("formatting.pages", 201_411),
    ("kitchen-sink.pages", 242_514),
    ("sample-content.pages", 96_624),
    ("iwaread_go-magnetar.pages", 285_633),
];

/// Full 20 unencrypted real single-file `.pages` and `.template` fixtures with pinned byte lengths.
pub const EXTENDED_REAL_CORPUS: &[(&str, usize)] = &[
    ("swifttext_Sample.pages", 97_957),
    ("emoji.pages", 99_073),
    ("formatting.pages", 201_411),
    ("kitchen-sink.pages", 242_514),
    ("sample-content.pages", 96_624),
    ("iwaread_go-magnetar.pages", 285_633),
    ("apache_tika/testPages.pages", 134_152),
    ("apache_tika/testPages2013.pages", 237_567),
    ("apache_tika/testPagesComments.pages", 154_546),
    (
        "apache_tika/testPagesHeadersFootersAlphaLower.pages",
        168_501,
    ),
    (
        "apache_tika/testPagesHeadersFootersAlphaUpper.pages",
        168_995,
    ),
    (
        "apache_tika/testPagesHeadersFootersFootnotes.pages",
        177_328,
    ),
    (
        "apache_tika/testPagesHeadersFootersRomanLower.pages",
        103_923,
    ),
    (
        "apache_tika/testPagesHeadersFootersRomanUpper.pages",
        174_197,
    ),
    ("apache_tika/testPagesLayout.pages", 66_480),
    ("native_pages/native_custom.template", 99_434),
    ("native_pages/native_korean_typography.pages", 124_696),
    ("native_pages/native_page_layout.pages", 112_088),
    ("native_pages/native_wp_korean_table_image.pages", 161_943),
    ("native_pages/native_wp_legacy09.pages", 310_944),
];

/// Real unpacked macOS directory bundle `.pages` fixture path under `fixtures/samples/`.
pub const REAL_DIR_BUNDLE_FIXTURE: &str = "native_pages/native_dir_bundle.pages";

/// Real password-protected `.pages` fixtures with pinned byte lengths.
pub const ENCRYPTED_REAL_CORPUS: &[(&str, usize)] = &[
    ("apache_tika/testPagesPwdProtected.pages", 33_166),
    ("native_pages/native_encrypted_pwd.pages", 73_788),
];
