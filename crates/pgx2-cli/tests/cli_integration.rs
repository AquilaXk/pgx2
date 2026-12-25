#![forbid(unsafe_code)]

//! End-to-end subprocess integration tests for the `pgx2-cli` binary across inspect,
//! render, PDF/DOCX/HTML/EPUB/Pages09 conversion, encryption, diff, query, and fail-closed errors.

use std::path::PathBuf;
use std::process::Command;

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_pgx2-cli")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn temp_dir_for(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pgx2_cli_test_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn cli_help_and_roadmap_succeed() {
    let h = Command::new(cli_bin()).arg("--help").output().unwrap();
    assert!(h.status.success());
    let out = String::from_utf8_lossy(&h.stdout);
    assert!(out.contains("pgx2-cli"));
    assert!(out.contains("verify-hygiene"));
    assert!(out.contains("init-sample"));
    assert!(out.contains("validate"));
    assert!(out.contains("render-diff"));

    let r = Command::new(cli_bin()).arg("roadmap").output().unwrap();
    assert!(r.status.success());
}

#[test]
fn cli_verify_hygiene_and_audit_host_readiness_pass_on_workspace() {
    let root = repo_root();
    let v = Command::new(cli_bin())
        .arg("verify-hygiene")
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        v.status.success(),
        "verify-hygiene failed: {}",
        String::from_utf8_lossy(&v.stderr)
    );
    let out = String::from_utf8_lossy(&v.stdout);
    assert!(out.contains("HYGIENE_OK"));
    assert!(out.contains("0 unsafe blocks"));

    let a = Command::new(cli_bin())
        .arg("audit-host-readiness")
        .output()
        .unwrap();
    assert!(a.status.success());
    assert!(String::from_utf8_lossy(&a.stdout).contains("go=true"));
}

#[test]
fn cli_init_sample_roundtrip_validate_render_diff_and_bench_json() {
    let dir = temp_dir_for("parity_gate");
    let sample = dir.join("sample.pages");
    let rt = dir.join("roundtrip.pages");
    let png_a = dir.join("a.png");
    let png_b = dir.join("b.png");
    let diff_png = dir.join("diff.png");

    let r_init = Command::new(cli_bin())
        .args(["init-sample", "-o", sample.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r_init.status.success(),
        "{}",
        String::from_utf8_lossy(&r_init.stderr)
    );
    assert!(String::from_utf8_lossy(&r_init.stdout).contains("INIT_SAMPLE_OK"));

    let r_val = Command::new(cli_bin())
        .args(["validate", sample.to_str().unwrap(), "--strict", "--json"])
        .output()
        .unwrap();
    assert!(
        r_val.status.success(),
        "{}",
        String::from_utf8_lossy(&r_val.stderr)
    );
    assert!(String::from_utf8_lossy(&r_val.stdout).contains("\"valid\":true"));

    let r_rt = Command::new(cli_bin())
        .args(["roundtrip", sample.to_str().unwrap(), rt.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r_rt.status.success(),
        "{}",
        String::from_utf8_lossy(&r_rt.stderr)
    );

    let r_pa = Command::new(cli_bin())
        .args([
            "render-png",
            sample.to_str().unwrap(),
            png_a.to_str().unwrap(),
            "--dpi",
            "72",
            "--no-system-fonts",
        ])
        .output()
        .unwrap();
    assert!(r_pa.status.success());
    let r_pb = Command::new(cli_bin())
        .args([
            "render-png",
            rt.to_str().unwrap(),
            png_b.to_str().unwrap(),
            "--dpi",
            "72",
            "--no-system-fonts",
        ])
        .output()
        .unwrap();
    assert!(r_pb.status.success());

    let r_diff = Command::new(cli_bin())
        .args([
            "render-diff",
            png_a.to_str().unwrap(),
            png_b.to_str().unwrap(),
            "--threshold",
            "2.0",
            "--diff-out",
            diff_png.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r_diff.status.success(),
        "{}",
        String::from_utf8_lossy(&r_diff.stderr)
    );
    let diff_out = String::from_utf8_lossy(&r_diff.stdout);
    assert!(diff_out.contains("\"passed\":true"));
    assert!(diff_out.contains("\"ssim_approx\":"));
    assert!(diff_png.is_file());

    let alt = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let png_alt = dir.join("alt.png");
    let r_alt = Command::new(cli_bin())
        .args([
            "render-png",
            alt.to_str().unwrap(),
            png_alt.to_str().unwrap(),
            "--dpi",
            "72",
            "--no-system-fonts",
        ])
        .output()
        .unwrap();
    assert!(r_alt.status.success());
    let r_fail = Command::new(cli_bin())
        .args([
            "render-diff",
            png_a.to_str().unwrap(),
            png_alt.to_str().unwrap(),
            "--threshold",
            "0.0",
        ])
        .output()
        .unwrap();
    assert_eq!(r_fail.status.code(), Some(2));

    let r_bench = Command::new(cli_bin())
        .args(["bench", "--json", "--iterations", "2"])
        .output()
        .unwrap();
    assert!(
        r_bench.status.success(),
        "{}",
        String::from_utf8_lossy(&r_bench.stderr)
    );
    let b_out = String::from_utf8_lossy(&r_bench.stdout);
    assert!(b_out.contains("\"png96dpi\":"));
    assert!(b_out.contains("\"pdf\":"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_inspect_and_inspect_layout_on_real_sample() {
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let r1 = Command::new(cli_bin())
        .args(["inspect", sample.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(r1.status.success());

    let r2 = Command::new(cli_bin())
        .args(["inspect-layout", sample.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(r2.status.success());
    assert!(String::from_utf8_lossy(&r2.stdout).contains("LAYOUT_INSPECTION"));
}

#[test]
fn cli_inspect_table_and_inspect_image_and_drawables() {
    let tbl_sample = repo_root().join("fixtures/samples/apache_tika/testPages.pages");
    let r1 = Command::new(cli_bin())
        .args(["inspect-table", tbl_sample.to_str().unwrap(), "--eval"])
        .output()
        .unwrap();
    assert!(r1.status.success());
    assert!(String::from_utf8_lossy(&r1.stdout).contains("TABLE_INSPECTION"));

    let img_sample =
        repo_root().join("fixtures/samples/native_pages/native_wp_korean_table_image.pages");
    let r2 = Command::new(cli_bin())
        .args(["inspect-image", img_sample.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(r2.status.success());

    let drw_sample = repo_root().join("fixtures/samples/apache_tika/testPagesLayout.pages");
    let r3 = Command::new(cli_bin())
        .args(["inspect-drawables", drw_sample.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(r3.status.success());
}

#[test]
fn cli_inspect_chart_and_render_equation() {
    let dir = temp_dir_for("eq");
    let out_svg = dir.join("eq.svg");
    let r = Command::new(cli_bin())
        .args([
            "render-equation",
            r"E = mc^2 + \frac{a}{b}",
            "--mathml",
            "--svg",
            out_svg.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(out_svg.is_file());
    let sample = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let rc = Command::new(cli_bin())
        .args(["inspect-chart", sample.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(rc.status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_render_png_single_and_parallel_modes() {
    let dir = temp_dir_for("render");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let single = dir.join("p1.png");
    let r1 = Command::new(cli_bin())
        .args([
            "render-png",
            sample.to_str().unwrap(),
            single.to_str().unwrap(),
            "--dpi",
            "72",
            "--no-system-fonts",
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );
    assert!(std::fs::read(&single)
        .unwrap()
        .starts_with(b"\x89PNG\r\n\x1a\n"));

    let multi = dir.join("pages");
    let r2 = Command::new(cli_bin())
        .args([
            "render-png",
            sample.to_str().unwrap(),
            multi.to_str().unwrap(),
            "--dpi",
            "72",
            "--parallel",
            "--no-system-fonts",
        ])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(multi.join("page_001.png").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_export_pdf_with_title_and_inspect_flag() {
    let dir = temp_dir_for("pdf");
    let sample = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let out_pdf = dir.join("out.pdf");
    let r = Command::new(cli_bin())
        .args([
            "export-pdf",
            sample.to_str().unwrap(),
            out_pdf.to_str().unwrap(),
            "--title",
            "CLI PDF Check",
            "--inspect",
        ])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(std::fs::read(&out_pdf).unwrap().starts_with(b"%PDF-1.7\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_export_and_import_docx_roundtrip() {
    let dir = temp_dir_for("docx");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let docx = dir.join("out.docx");
    let back = dir.join("back.pages");
    let r1 = Command::new(cli_bin())
        .args([
            "export-docx",
            sample.to_str().unwrap(),
            docx.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );
    assert!(std::fs::read(&docx).unwrap().starts_with(b"PK\x03\x04"));

    let r2 = Command::new(cli_bin())
        .args([
            "import-docx",
            docx.to_str().unwrap(),
            back.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(back.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_export_and_import_html_roundtrip() {
    let dir = temp_dir_for("html");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let html = dir.join("out.html");
    let back = dir.join("back.pages");
    let r1 = Command::new(cli_bin())
        .args([
            "export-html",
            sample.to_str().unwrap(),
            html.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );
    assert!(std::fs::read_to_string(&html).unwrap().contains("<html"));

    let r2 = Command::new(cli_bin())
        .args([
            "import-html",
            html.to_str().unwrap(),
            back.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(back.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_export_and_import_epub_roundtrip() {
    let dir = temp_dir_for("epub");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let epub = dir.join("out.epub");
    let back = dir.join("back.pages");
    let r1 = Command::new(cli_bin())
        .args([
            "export-epub",
            sample.to_str().unwrap(),
            epub.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );

    let r2 = Command::new(cli_bin())
        .args([
            "import-epub",
            epub.to_str().unwrap(),
            back.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(back.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_encrypt_and_decrypt_pages_roundtrip() {
    let dir = temp_dir_for("crypto");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let enc = dir.join("enc.pages");
    let dec = dir.join("dec.pages");
    let r1 = Command::new(cli_bin())
        .args([
            "encrypt",
            sample.to_str().unwrap(),
            enc.to_str().unwrap(),
            "SecretPass#99",
            "hint",
            "200",
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );

    let r2 = Command::new(cli_bin())
        .args([
            "decrypt",
            enc.to_str().unwrap(),
            dec.to_str().unwrap(),
            "SecretPass#99",
        ])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(dec.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_export_09_and_migrate_09_roundtrip() {
    let dir = temp_dir_for("legacy09");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let p09 = dir.join("out09.pages");
    let iwa = dir.join("migrated.pages");
    let r1 = Command::new(cli_bin())
        .args(["export-09", sample.to_str().unwrap(), p09.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );

    let r2 = Command::new(cli_bin())
        .args(["migrate-09", p09.to_str().unwrap(), iwa.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(iwa.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_diff_single_preview_and_two_documents() {
    let s1 = repo_root().join("fixtures/samples/sample-content.pages");
    let s2 = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let r1 = Command::new(cli_bin())
        .args(["diff", s1.to_str().unwrap(), "--dpi", "72"])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );

    let r2 = Command::new(cli_bin())
        .args(["diff", s1.to_str().unwrap(), s2.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
}

#[test]
fn cli_explain_query_and_query_corpus() {
    let samples_dir = repo_root().join("fixtures/samples");
    let r1 = Command::new(cli_bin())
        .args([
            "explain-query",
            samples_dir.to_str().unwrap(),
            "Heading",
            "--goal",
            "latency",
            "--top-k",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );

    let r2 = Command::new(cli_bin())
        .args([
            "query-corpus",
            samples_dir.to_str().unwrap(),
            "Heading",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
}

#[test]
fn cli_compile_wasm_cmds_and_emit_c_header() {
    let dir = temp_dir_for("wasm_c");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let pgxw = dir.join("frame.pgxw");
    let r1 = Command::new(cli_bin())
        .args([
            "compile-wasm-cmds",
            sample.to_str().unwrap(),
            pgxw.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );
    assert!(std::fs::read(&pgxw).unwrap().starts_with(b"PGXW"));

    let hdr = dir.join("pgx2.h");
    let r2 = Command::new(cli_bin())
        .args(["emit-c-header", hdr.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(std::fs::read_to_string(&hdr)
        .unwrap()
        .contains("PGX2_ABI_VERSION_HEX"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_fuzz_corpus_runs_deterministically_with_zero_panics() {
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let r = Command::new(cli_bin())
        .args(["fuzz-corpus", sample.to_str().unwrap(), "32"])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(String::from_utf8_lossy(&r.stdout).contains("panics=0"));
}

#[test]
fn cli_render_sample_and_render_showcase_write_outputs() {
    let dir = temp_dir_for("sample_showcase");
    let sample = repo_root().join("fixtures/samples/sample-content.pages");
    let sample_out = dir.join("sample_out");
    let r1 = Command::new(cli_bin())
        .args([
            "render-sample",
            sample.to_str().unwrap(),
            sample_out.to_str().unwrap(),
            "72",
        ])
        .output()
        .unwrap();
    assert!(
        r1.status.success(),
        "{}",
        String::from_utf8_lossy(&r1.stderr)
    );
    assert!(sample_out.join("sample-content.md").is_file());

    let sc_pages = dir.join("showcase.pages");
    let sc_canvas = dir.join("canvas.svg");
    let sc_p1 = dir.join("p1.svg");
    let sc_p2 = dir.join("p2.svg");
    let r2 = Command::new(cli_bin())
        .args([
            "render-showcase",
            sc_pages.to_str().unwrap(),
            sc_canvas.to_str().unwrap(),
            sc_p1.to_str().unwrap(),
            sc_p2.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "{}",
        String::from_utf8_lossy(&r2.stderr)
    );
    assert!(sc_pages.is_file());
    assert!(sc_canvas.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_missing_arguments_fail_closed_without_panic() {
    for sub in [
        "inspect",
        "render-png",
        "export-pdf",
        "diff",
        "encrypt",
        "decrypt",
    ] {
        let r = Command::new(cli_bin()).arg(sub).output().unwrap();
        assert!(
            !r.status.success(),
            "expected non-zero exit for missing args on {}",
            sub
        );
        let stderr = String::from_utf8_lossy(&r.stderr);
        assert!(
            !stderr.contains("panicked at"),
            "CLI must never panic on missing args ({}): {}",
            sub,
            stderr
        );
    }
}

#[test]
fn cli_unknown_command_and_missing_input_file_fail_closed() {
    let r1 = Command::new(cli_bin())
        .arg("nonexistent-subcmd")
        .output()
        .unwrap();
    assert_eq!(r1.status.code(), Some(2));

    let r2 = Command::new(cli_bin())
        .args(["inspect", "/nonexistent/path/does_not_exist.pages"])
        .output()
        .unwrap();
    assert!(!r2.status.success());
    assert!(!String::from_utf8_lossy(&r2.stderr).contains("panicked at"));
}
