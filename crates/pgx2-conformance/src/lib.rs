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
