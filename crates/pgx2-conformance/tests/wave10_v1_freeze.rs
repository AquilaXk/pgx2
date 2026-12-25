#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::WaveStatus;
use pgx2_conformance::{sample_pages_path, workspace_root, REAL_SAMPLE_CORPUS};
use pgx2_corpus::{
    audit_real_pages_differential, run_deterministic_fuzz_campaign, run_host_integration_audit,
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
    assert_eq!(audit.engine_version, "1.0.0");
    assert_eq!(audit.abi_version_hex, 0x0100_0000);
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
    assert_eq!(manifest.engine_version, "1.0.0");
    assert_eq!(manifest.abi_version_hex, 0x0100_0000);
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
    assert!(root_toml.contains("version = \"1.0.0\""));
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
                txt.contains("version = \"1.0.0\"") || txt.contains("version.workspace = true"),
                "{} not bumped to 1.0.0",
                toml_p.display()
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
    assert!(readme.contains("v1.0.0"));
}
