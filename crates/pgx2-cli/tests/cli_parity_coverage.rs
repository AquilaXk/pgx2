#![forbid(unsafe_code)]

//! End-to-end integration tests for `pgx2-cli` parity commands (`init-sample`, `roundtrip`,
//! `validate`, `render-diff`, `bench --json`) covering option flags, encrypted packages,
//! dimension resizing, diff PNG highlighting, threshold enforcement, and fail-closed errors.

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
    let dir = std::env::temp_dir().join(format!("pgx2_cli_cov_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn cli_init_sample_output_modes_and_roundtrip_nested_dirs() {
    let dir = temp_dir_for("init_rt");

    let opt_out = dir.join("nested_opt").join("sample_opt.pages");
    let r_opt = Command::new(cli_bin())
        .args(["init-sample", "--output", opt_out.to_str().expect("utf8")])
        .output()
        .expect("spawn init-sample --output");
    assert!(
        r_opt.status.success(),
        "{}",
        String::from_utf8_lossy(&r_opt.stderr)
    );
    assert!(String::from_utf8_lossy(&r_opt.stdout).contains("INIT_SAMPLE_OK"));
    assert!(opt_out.is_file());

    let pos_out = dir.join("nested_pos").join("sample_pos.pages");
    let r_pos = Command::new(cli_bin())
        .args(["init-sample", pos_out.to_str().expect("utf8")])
        .output()
        .expect("spawn init-sample positional");
    assert!(
        r_pos.status.success(),
        "{}",
        String::from_utf8_lossy(&r_pos.stderr)
    );
    assert!(pos_out.is_file());

    let default_cwd = dir.join("default_cwd");
    std::fs::create_dir_all(&default_cwd).expect("mkdir default_cwd");
    let r_def = Command::new(cli_bin())
        .arg("init-sample")
        .current_dir(&default_cwd)
        .output()
        .expect("spawn init-sample default");
    assert!(
        r_def.status.success(),
        "{}",
        String::from_utf8_lossy(&r_def.stderr)
    );
    assert!(default_cwd.join("sample.pages").is_file());

    let r_dir_err = Command::new(cli_bin())
        .args(["init-sample", "-o", dir.to_str().expect("utf8")])
        .output()
        .expect("spawn init-sample on existing dir");
    assert!(!r_dir_err.status.success());
    assert!(String::from_utf8_lossy(&r_dir_err.stderr).contains("INIT_SAMPLE_FAILED"));

    let rt_out = dir.join("nested_rt").join("out.pages");
    let r_rt = Command::new(cli_bin())
        .args([
            "roundtrip",
            opt_out.to_str().expect("utf8"),
            rt_out.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn roundtrip");
    assert!(
        r_rt.status.success(),
        "{}",
        String::from_utf8_lossy(&r_rt.stderr)
    );
    assert!(String::from_utf8_lossy(&r_rt.stdout).contains("ROUNDTRIP_OK"));
    assert!(rt_out.is_file());

    let r_rt_missing = Command::new(cli_bin())
        .args([
            "roundtrip",
            dir.join("missing.pages").to_str().expect("utf8"),
            rt_out.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn roundtrip missing");
    assert!(!r_rt_missing.status.success());
    assert!(String::from_utf8_lossy(&r_rt_missing.stderr).contains("ROUNDTRIP_FAILED"));

    let r_rt_arg = Command::new(cli_bin())
        .args(["roundtrip", opt_out.to_str().expect("utf8")])
        .output()
        .expect("spawn roundtrip missing arg");
    assert!(!r_rt_arg.status.success());
    assert!(String::from_utf8_lossy(&r_rt_arg.stderr).contains("missing required argument"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_validate_plain_encrypted_and_error_paths() {
    let dir = temp_dir_for("validate");
    let sample = dir.join("sample.pages");
    let encrypted = dir.join("encrypted.pages");
    let corrupt = dir.join("corrupt.pages");

    let r_init = Command::new(cli_bin())
        .args(["init-sample", "-o", sample.to_str().expect("utf8")])
        .output()
        .expect("init-sample");
    assert!(r_init.status.success());

    let r_plain = Command::new(cli_bin())
        .args([
            "validate",
            sample.to_str().expect("utf8"),
            "--strict",
            "--ignored-flag",
        ])
        .output()
        .expect("validate plain");
    assert!(
        r_plain.status.success(),
        "{}",
        String::from_utf8_lossy(&r_plain.stderr)
    );
    let plain_out = String::from_utf8_lossy(&r_plain.stdout);
    assert!(plain_out.contains("VALIDATE_OK"));
    assert!(plain_out.contains("tables="));
    assert!(plain_out.contains("charts="));
    assert!(plain_out.contains("equations="));

    let r_enc = Command::new(cli_bin())
        .args([
            "encrypt",
            sample.to_str().expect("utf8"),
            encrypted.to_str().expect("utf8"),
            "Pgx2ValidatePass#1",
            "hint",
            "1000",
        ])
        .output()
        .expect("encrypt");
    assert!(
        r_enc.status.success(),
        "{}",
        String::from_utf8_lossy(&r_enc.stderr)
    );

    let r_enc_json = Command::new(cli_bin())
        .args(["validate", encrypted.to_str().expect("utf8"), "--json"])
        .output()
        .expect("validate encrypted json");
    assert!(
        r_enc_json.status.success(),
        "{}",
        String::from_utf8_lossy(&r_enc_json.stderr)
    );
    let enc_json = String::from_utf8_lossy(&r_enc_json.stdout);
    assert!(enc_json.contains("\"valid\":true"));
    assert!(enc_json.contains("\"encrypted\":true"));
    assert!(enc_json.contains("\"pbkdf2Iterations\":1000"));

    let r_enc_text = Command::new(cli_bin())
        .args(["validate", encrypted.to_str().expect("utf8")])
        .output()
        .expect("validate encrypted text");
    assert!(
        r_enc_text.status.success(),
        "{}",
        String::from_utf8_lossy(&r_enc_text.stderr)
    );
    let enc_text = String::from_utf8_lossy(&r_enc_text.stdout);
    assert!(enc_text.contains("VALIDATE_OK"));
    assert!(enc_text.contains("encrypted=true"));
    assert!(enc_text.contains("pbkdf2_iterations=1000"));

    std::fs::write(&corrupt, b"not a valid pages archive").expect("write corrupt");
    let r_corrupt = Command::new(cli_bin())
        .args(["validate", corrupt.to_str().expect("utf8")])
        .output()
        .expect("validate corrupt");
    assert!(!r_corrupt.status.success());
    assert!(String::from_utf8_lossy(&r_corrupt.stderr).contains("VALIDATE_FAILED"));

    let r_missing_arg = Command::new(cli_bin())
        .arg("validate")
        .output()
        .expect("validate missing arg");
    assert!(!r_missing_arg.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_render_diff_resize_highlight_threshold_and_error_paths() {
    let dir = temp_dir_for("render_diff");
    let sample = dir.join("sample.pages");
    let alt = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let png_72 = dir.join("sample_72.png");
    let png_96 = dir.join("sample_96.png");
    let png_alt = dir.join("alt_72.png");
    let diff_resize = dir.join("nested_diff").join("resize_diff.png");
    let diff_fail = dir.join("nested_fail").join("fail_diff.png");
    let bad_png = dir.join("bad.png");

    let r_init = Command::new(cli_bin())
        .args(["init-sample", "-o", sample.to_str().expect("utf8")])
        .output()
        .expect("init-sample");
    assert!(r_init.status.success());

    for (src, dst, dpi) in [
        (&sample, &png_72, "72"),
        (&sample, &png_96, "96"),
        (&alt, &png_alt, "72"),
    ] {
        let r = Command::new(cli_bin())
            .args([
                "render-png",
                src.to_str().expect("utf8"),
                dst.to_str().expect("utf8"),
                "--dpi",
                dpi,
                "--no-system-fonts",
            ])
            .output()
            .expect("render-png");
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    }

    let r_resize = Command::new(cli_bin())
        .args([
            "render-diff",
            png_72.to_str().expect("utf8"),
            png_96.to_str().expect("utf8"),
            "--diff-out",
            diff_resize.to_str().expect("utf8"),
            "--unknown-extra",
        ])
        .output()
        .expect("render-diff resized");
    assert!(
        r_resize.status.success(),
        "{}",
        String::from_utf8_lossy(&r_resize.stderr)
    );
    let resize_out = String::from_utf8_lossy(&r_resize.stdout);
    assert!(resize_out.contains("\"report\":{"));
    assert!(resize_out.contains("\"dimensions_matched\":false"));
    assert!(resize_out.contains("\"resampled\":true"));
    assert!(resize_out.contains("\"exact_mismatched_pixels\":"));
    assert!(resize_out.contains("\"exact_match_percent\":"));
    assert!(resize_out.contains("\"psnr\":"));
    assert!(String::from_utf8_lossy(&r_resize.stderr)
        .contains("WARNING: render-diff dimension mismatch"));
    assert!(diff_resize.is_file());
    assert!(std::fs::read(&diff_resize)
        .expect("read resize diff")
        .starts_with(b"\x89PNG\r\n\x1a\n"));

    let r_fail = Command::new(cli_bin())
        .args([
            "render-diff",
            png_72.to_str().expect("utf8"),
            png_alt.to_str().expect("utf8"),
            "--threshold",
            "0.0",
            "--diff-out",
            diff_fail.to_str().expect("utf8"),
        ])
        .output()
        .expect("render-diff exceed threshold");
    assert_eq!(r_fail.status.code(), Some(2));
    let fail_out = String::from_utf8_lossy(&r_fail.stdout);
    assert!(fail_out.contains("\"passed\":false"));
    assert!(diff_fail.is_file());
    assert!(std::fs::read(&diff_fail)
        .expect("read fail diff")
        .starts_with(b"\x89PNG\r\n\x1a\n"));

    std::fs::write(&bad_png, b"not a valid png file").expect("write bad png");
    let err_cases: &[(&PathBuf, &PathBuf, &str)] = &[
        (&dir.join("missing_a.png"), &png_72, "read "),
        (&png_72, &dir.join("missing_b.png"), "read "),
        (&bad_png, &png_72, "decode a.png"),
        (&png_72, &bad_png, "decode b.png"),
    ];
    for &(a, b, expected) in err_cases {
        let r = Command::new(cli_bin())
            .args([
                "render-diff",
                a.to_str().expect("utf8"),
                b.to_str().expect("utf8"),
            ])
            .output()
            .expect("render-diff error");
        assert!(!r.status.success());
        assert!(
            String::from_utf8_lossy(&r.stderr).contains(expected),
            "expected stderr containing '{}', got: {}",
            expected,
            String::from_utf8_lossy(&r.stderr)
        );
    }

    let r_missing_args = Command::new(cli_bin())
        .args(["render-diff", png_72.to_str().expect("utf8")])
        .output()
        .expect("render-diff missing arg");
    assert!(!r_missing_args.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_bench_json_with_explicit_input_file_and_missing_file_error() {
    let dir = temp_dir_for("bench_json");
    let sample = dir.join("sample.pages");
    let r_init = Command::new(cli_bin())
        .args(["init-sample", "-o", sample.to_str().expect("utf8")])
        .output()
        .expect("init-sample");
    assert!(r_init.status.success());

    let r_ok = Command::new(cli_bin())
        .args([
            "bench",
            "--json",
            sample.to_str().expect("utf8"),
            "--iterations",
            "1",
        ])
        .output()
        .expect("bench --json file");
    assert!(
        r_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&r_ok.stderr)
    );
    let out = String::from_utf8_lossy(&r_ok.stdout);
    assert!(out.contains("\"iterations\":1"));
    assert!(out.contains("\"docx\":"));
    assert!(out.contains("\"html5\":"));

    let r_err = Command::new(cli_bin())
        .args([
            "bench",
            "--json",
            dir.join("missing.pages").to_str().expect("utf8"),
            "--iterations",
            "1",
        ])
        .output()
        .expect("bench --json missing");
    assert!(!r_err.status.success());
    assert!(String::from_utf8_lossy(&r_err.stderr).contains("BENCH_JSON_FAILED"));

    let _ = std::fs::remove_dir_all(&dir);
}
