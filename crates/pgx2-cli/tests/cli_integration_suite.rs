#![forbid(unsafe_code)]

//! End-to-end subprocess integration tests for the `pgx2-cli` binary.

use std::path::{Path, PathBuf};
use std::process::Command;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_pgx2-cli")
}

#[test]
fn cli_help_and_inspect_real_sample() {
    let help = Command::new(cli_bin())
        .arg("--help")
        .output()
        .expect("run help");
    assert!(help.status.success());

    let sample = workspace_root().join("fixtures/samples/sample-content.pages");
    let inspect = Command::new(cli_bin())
        .arg("inspect")
        .arg(&sample)
        .output()
        .expect("run inspect");
    assert!(
        inspect.status.success(),
        "inspect failed: {}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let out = String::from_utf8_lossy(&inspect.stdout);
    assert!(out.contains("INSPECT"));
}

#[test]
fn cli_render_png_no_system_fonts_and_export_pdf() {
    let sample = workspace_root().join("fixtures/samples/sample-content.pages");
    let tmp = std::env::temp_dir().join(format!("pgx2_cli_test_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("mkdir");
    let png_out = tmp.join("page1.png");
    let pdf_out = tmp.join("doc.pdf");

    let r_png = Command::new(cli_bin())
        .args([
            "render-png",
            sample.to_str().expect("path"),
            png_out.to_str().expect("path"),
            "--dpi",
            "72",
            "--no-system-fonts",
        ])
        .output()
        .expect("run render-png");
    assert!(
        r_png.status.success(),
        "render-png failed: {}",
        String::from_utf8_lossy(&r_png.stderr)
    );
    let png_bytes = std::fs::read(&png_out).expect("read png");
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    let r_pdf = Command::new(cli_bin())
        .args([
            "export-pdf",
            sample.to_str().expect("path"),
            pdf_out.to_str().expect("path"),
        ])
        .output()
        .expect("run export-pdf");
    assert!(
        r_pdf.status.success(),
        "export-pdf failed: {}",
        String::from_utf8_lossy(&r_pdf.stderr)
    );
    let pdf_bytes = std::fs::read(&pdf_out).expect("read pdf");
    assert!(pdf_bytes.starts_with(b"%PDF-"));

    let _ = std::fs::remove_dir_all(&tmp);
}
