#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2_conformance::{
    sample_pages_path, workspace_root, ENCRYPTED_REAL_CORPUS, EXTENDED_REAL_CORPUS,
    REAL_DIR_BUNDLE_FIXTURE, REAL_SAMPLE_CORPUS,
};
use pgx2_contracts::WaveStatus;
use pgx2_corpus::{
    audit_real_pages_differential, run_deterministic_fuzz_campaign, run_host_integration_audit,
    verify_iwa_structural_roundtrip_editor, verify_structural_ast_roundtrip_editor,
    ORDERED_PARAGRAPH_MIN_MATCH_PCT, SEMANTIC_TOKEN_MIN_MATCH_PCT,
};
use std::fs;

#[test]
fn suite_151_wave10_deterministic_512_adversarial_mutation_fuzz_zero_panics() {
    let seed_bytes = fs::read(sample_pages_path("kitchen-sink.pages")).unwrap();
    let report = run_deterministic_fuzz_campaign(0x5047_5832_0100_0000, 512, &seed_bytes);
    assert_eq!(report.total_cases, 512);
    assert_eq!(
        report.panic_count, 0,
        "fail-closed fuzzer detected unexpected panic"
    );
    assert!(report.fail_closed_rejections >= 400);
    for (op_idx, &count) in report.operator_counts.iter().enumerate() {
        assert!(
            count >= 35,
            "mutation operator {} under-sampled ({})",
            op_idx,
            count
        );
    }
}

#[test]
fn suite_152_wave10_all_six_real_pages_samples_differential_full_matrix() {
    for &(sample_name, expected_bytes) in REAL_SAMPLE_CORPUS {
        let raw = fs::read(sample_pages_path(sample_name)).unwrap();
        assert_eq!(raw.len(), expected_bytes);
        let rep = audit_real_pages_differential(sample_name, &raw).unwrap();
        assert!(rep.clean_iwa_components_preserved >= 2);
        assert!(
            rep.edit_undo_exact_match,
            "{} edit/undo mismatch",
            sample_name
        );
        assert!(
            rep.docx_roundtrip_ok,
            "{} docx roundtrip failed",
            sample_name
        );
        assert!(
            rep.html5_roundtrip_ok,
            "{} html5 roundtrip failed",
            sample_name
        );
        assert!(
            rep.epub3_roundtrip_ok,
            "{} epub3 roundtrip failed",
            sample_name
        );
        assert!(
            rep.pages09_roundtrip_ok,
            "{} pages09 roundtrip failed",
            sample_name
        );
        assert!(
            rep.pdf17_embedded_font_ok,
            "{} pdf17 font check failed",
            sample_name
        );
        assert!(rep.ffi_and_wasm_ok, "{} ffi/wasm check failed", sample_name);
    }
}

#[test]
fn suite_153_wave10_host_selective_integration_go_verdict() {
    let audit = run_host_integration_audit();
    assert_eq!(audit.engine_version, "2.1.0");
    assert_eq!(audit.abi_version_hex, 0x0200_0000);
    assert!(audit.all_11_waves_completed);
    assert!(audit.real_iwa_schema_verified);
    assert!(audit.ieee754_bid128_verified);
    assert!(audit.iwpv2_hmac_and_csprng_verified);
    assert!(audit.fail_closed_budget_verified);
    assert!(audit.c11_header_and_mask_presets_verified);
    assert!(audit.is_go_for_selective_integration());
}

#[test]
fn suite_154_wave10_v100_production_freeze_27_crates_mit_and_specs_audit() {
    let manifest = EngineCapabilityManifest::current();
    assert_eq!(manifest.engine_version, "2.1.0");
    assert_eq!(manifest.abi_version_hex, 0x0200_0000);
    assert_eq!(manifest.active_wave, 10);
    assert_eq!(manifest.total_waves, 10);
    assert!(manifest.zero_external_crates);
    assert!(manifest.forbid_unsafe_code);
    for (w, wave) in manifest.waves.iter().enumerate().take(11) {
        assert_eq!(
            wave.status,
            WaveStatus::Completed,
            "wave {} not marked Completed in v1.0.0",
            w
        );
    }
    for cmd in [
        "emit-c-header",
        "compile-wasm-cmds",
        "fuzz-corpus",
        "audit-host-readiness",
    ] {
        assert!(
            manifest.commands.iter().any(|c| c.name == cmd),
            "missing v1.0.0 command: {}",
            cmd
        );
    }

    let root = workspace_root();
    let root_toml = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(root_toml.contains(&format!("version = \"{}\"", manifest.engine_version)));
    assert!(root_toml.contains("license = \"MIT\""));
    let crates_dir = root.join("crates");
    let mut count = 0usize;
    for ent in fs::read_dir(&crates_dir).unwrap() {
        let ent = ent.unwrap();
        let toml_p = ent.path().join("Cargo.toml");
        if toml_p.exists() {
            count += 1;
            let txt = fs::read_to_string(&toml_p).unwrap();
            assert!(
                txt.contains(&format!("version = \"{}\"", manifest.engine_version))
                    || txt.contains("version.workspace = true"),
                "{} not bumped to {}",
                toml_p.display(),
                manifest.engine_version
            );
            assert!(
                txt.contains("license = \"MIT\"") || txt.contains("license.workspace = true"),
                "{} missing license = \"MIT\"",
                toml_p.display()
            );
        }
    }
    assert_eq!(count, 27);

    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    assert!(readme.contains("v2.1.0"));
}

#[test]
fn suite_155_expanded_real_corpus_differential_and_structural_roundtrip() {
    assert_eq!(EXTENDED_REAL_CORPUS.len(), 20);
    for &(sample_name, expected_bytes) in EXTENDED_REAL_CORPUS {
        let raw = fs::read(sample_pages_path(sample_name)).unwrap();
        assert_eq!(raw.len(), expected_bytes, "{} byte length", sample_name);
        let rep = audit_real_pages_differential(sample_name, &raw).unwrap();
        assert!(
            rep.structural_roundtrip_ok,
            "{} structural IWA roundtrip failed",
            sample_name
        );
        if !rep.structural_ast_roundtrip_ok {
            let mut diag_ed =
                Editor::open_bytes_with_budget(&raw, &SecurityBudget::strict_default()).unwrap();
            let diag = verify_structural_ast_roundtrip_editor(
                sample_name,
                &mut diag_ed,
                &SecurityBudget::strict_default(),
            )
            .unwrap();
            panic!(
                "{} ordered structural AST roundtrip failed: {:?}",
                sample_name, diag
            );
        }
        assert!(
            rep.edit_undo_exact_match,
            "{} edit/undo mismatch",
            sample_name
        );
        assert!(
            rep.docx_roundtrip_ok,
            "{} docx roundtrip below {}%/{}% (tok={}%, ord_para={}%)",
            sample_name,
            SEMANTIC_TOKEN_MIN_MATCH_PCT,
            ORDERED_PARAGRAPH_MIN_MATCH_PCT,
            rep.docx_token_match_pct,
            rep.docx_ordered_para_pct
        );
        assert!(
            rep.html5_roundtrip_ok,
            "{} html5 roundtrip below {}%/{}% (tok={}%, ord_para={}%)",
            sample_name,
            SEMANTIC_TOKEN_MIN_MATCH_PCT,
            ORDERED_PARAGRAPH_MIN_MATCH_PCT,
            rep.html5_token_match_pct,
            rep.html5_ordered_para_pct
        );
        assert!(
            rep.epub3_roundtrip_ok,
            "{} epub3 roundtrip below {}%/{}% (tok={}%, ord_para={}%)",
            sample_name,
            SEMANTIC_TOKEN_MIN_MATCH_PCT,
            ORDERED_PARAGRAPH_MIN_MATCH_PCT,
            rep.epub3_token_match_pct,
            rep.epub3_ordered_para_pct
        );
        assert!(
            rep.pages09_roundtrip_ok,
            "{} pages09 roundtrip below {}%/{}% (tok={}%, ord_para={}%)",
            sample_name,
            SEMANTIC_TOKEN_MIN_MATCH_PCT,
            ORDERED_PARAGRAPH_MIN_MATCH_PCT,
            rep.pages09_token_match_pct,
            rep.pages09_ordered_para_pct
        );
        assert!(
            rep.pdf17_embedded_font_ok,
            "{} pdf17 check failed",
            sample_name
        );
        assert!(rep.ffi_and_wasm_ok, "{} ffi/wasm check failed", sample_name);
        assert!(rep.page_count >= 1, "{} produced 0 pages", sample_name);
    }

    let dir_path = sample_pages_path(REAL_DIR_BUNDLE_FIXTURE);
    assert!(dir_path.is_dir(), "directory bundle fixture missing");
    let mut dir_ed = Editor::open_path(&dir_path).unwrap();
    let dir_rep = verify_iwa_structural_roundtrip_editor(
        REAL_DIR_BUNDLE_FIXTURE,
        &mut dir_ed,
        &SecurityBudget::strict_default(),
    )
    .unwrap();
    assert!(
        dir_rep.is_valid(),
        "directory bundle structural IWA roundtrip failed: {:?}",
        dir_rep
    );
    let dir_ast = verify_structural_ast_roundtrip_editor(
        REAL_DIR_BUNDLE_FIXTURE,
        &mut dir_ed,
        &SecurityBudget::strict_default(),
    )
    .unwrap();
    assert!(
        dir_ast.is_exact_match(),
        "directory bundle structural AST roundtrip failed: {:?}",
        dir_ast
    );
}

#[test]
fn suite_156_encrypted_and_malformed_corpus_fail_closed() {
    let budget = SecurityBudget::strict_default();
    for &(sample_name, expected_bytes) in ENCRYPTED_REAL_CORPUS {
        let raw = fs::read(sample_pages_path(sample_name)).unwrap();
        assert_eq!(raw.len(), expected_bytes, "{} byte length", sample_name);
        assert!(
            Editor::open_bytes_with_budget(&raw, &budget).is_err(),
            "{} must fail closed without password",
            sample_name
        );
        assert!(
            Editor::open_bytes_with_password(&raw, "definitely-wrong-password").is_err(),
            "{} must fail closed with wrong password",
            sample_name
        );
    }

    let malformed_cases: &[&[u8]] = &[
        b"",
        b"PK\x03\x04",
        b"not a zip archive at all",
        b"PK\x03\x04\x14\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x05\x00\x00\x00a.iwa",
    ];
    for case in malformed_cases {
        assert!(Editor::open_bytes_with_budget(case, &budget).is_err());
    }
}
