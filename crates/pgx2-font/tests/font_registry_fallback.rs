#![forbid(unsafe_code)]

//! Cross-platform integration tests for `pgx2-font` bundled fallback font discovery,
//! `PGX2_FONT_DIR` loading, alias resolution across Regular/Bold/Italic/BoldItalic,
//! and `FontError::source` chaining.

use pgx2_contracts::SecurityBudget;
use pgx2_font::{FontError, FontRegistry};
use std::error::Error;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

struct EnvAndCwdGuard {
    prev_cwd: PathBuf,
    prev_font_dir: Option<String>,
}

impl EnvAndCwdGuard {
    fn capture() -> Self {
        Self {
            prev_cwd: std::env::current_dir().expect("capture cwd"),
            prev_font_dir: std::env::var("PGX2_FONT_DIR").ok(),
        }
    }
}

impl Drop for EnvAndCwdGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.prev_cwd);
        match &self.prev_font_dir {
            Some(v) => std::env::set_var("PGX2_FONT_DIR", v),
            None => std::env::remove_var("PGX2_FONT_DIR"),
        }
    }
}

#[test]
fn bundled_fallback_discovery_cwd_and_pgx2_font_dir_resolve_latin_styles() {
    let _guard = EnvAndCwdGuard::capture();
    let root = repo_root();
    let bundled_dir = root.join("assets").join("fonts");
    assert!(bundled_dir.is_dir(), "expected assets/fonts to exist");
    let budget = SecurityBudget::strict_default();

    std::env::remove_var("PGX2_FONT_DIR");
    std::env::set_current_dir(&root).expect("chdir repo root");
    let reg_from_root = FontRegistry::with_system_defaults(&budget);
    assert!(
        reg_from_root.face_count() >= 4,
        "expected >= 4 faces from system + bundled fonts, got {}",
        reg_from_root.face_count()
    );
    for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
        let (id, face) = reg_from_root
            .resolve_font_style("HelveticaNeue", bold, italic, false)
            .expect("resolve styled sans alias");
        assert!(face.glyph_id('A') != 0, "expected Latin 'A' glyph");
        assert!(reg_from_root.resolve_char_fallback(id, 'A').is_some());
    }

    let tmp_cwd = std::env::temp_dir();
    std::env::set_current_dir(&tmp_cwd).expect("chdir temp dir");
    let reg_from_tmp = FontRegistry::with_system_defaults(&budget);
    assert!(reg_from_tmp.face_count() >= 4);
    assert!(reg_from_tmp
        .resolve_font_style("Calibri", false, false, false)
        .is_some());

    std::env::set_var("PGX2_FONT_DIR", bundled_dir.as_os_str());
    let reg_from_env = FontRegistry::with_system_defaults(&budget);
    assert!(reg_from_env.face_count() >= 4);
    assert!(reg_from_env
        .resolve_font_style("Carlito", true, true, false)
        .is_some());

    let mut manual = FontRegistry::new();
    let loaded = manual.load_font_dir(&bundled_dir, &budget);
    assert_eq!(loaded, 4, "expected 4 bundled Carlito TTF faces");
    assert_eq!(
        manual.load_font_dir(&root.join("assets").join("nonexistent_fonts_dir"), &budget),
        0
    );
}

#[test]
fn font_error_source_chain_distinguishes_budget_and_parse_errors() {
    let budget_violation = SecurityBudget::strict_default()
        .check_xml_depth(999)
        .unwrap_err();
    let err_budget = FontError::from(budget_violation);
    assert!(err_budget.source().is_some());
    assert!(err_budget.to_string().contains("security budget exceeded"));

    let err_sig = FontError::InvalidSfntSignature(*b"NOPE");
    assert!(err_sig.source().is_none());
    assert!(err_sig.to_string().contains("invalid SFNT signature"));

    let err_empty = FontError::EmptyTtcCollection;
    assert!(err_empty.source().is_none());
    assert!(err_empty.to_string().contains("empty TrueType collection"));
}

#[test]
fn courier_aliases_prefer_native_courier_over_menlo_when_installed() {
    let budget = SecurityBudget::strict_default();
    let reg = FontRegistry::with_system_defaults(&budget);
    let (_, face) = reg
        .resolve_font_style("Courier", false, false, true)
        .expect("resolve Courier monospace face");
    assert!(face.glyph_id('A') != 0);
    if std::path::Path::new("/System/Library/Fonts/Courier.ttc").exists() {
        let ps = face.names.postscript_name.to_ascii_lowercase();
        let fam = face.names.effective_family().to_ascii_lowercase();
        assert!(
            ps.contains("courier") || fam.contains("courier"),
            "expected native Courier when Courier.ttc is installed, got ps='{}' fam='{}'",
            face.names.postscript_name,
            face.names.effective_family()
        );
    }
    let (_, bold_face) = reg
        .resolve_font_style("CourierNewPS-BoldMT", true, false, true)
        .expect("resolve Courier New bold face");
    assert!(bold_face.glyph_id('A') != 0);
}

#[test]
fn substitute_font_metrics_applies_bounded_optical_cap_height_scale_for_carlito() {
    let budget = SecurityBudget::strict_default();
    let root = repo_root();
    let mut reg = FontRegistry::new();
    let loaded = reg.load_font_dir(&root.join("assets").join("fonts"), &budget);
    assert_eq!(loaded, 4);

    let (_, bold_face) = reg
        .resolve_font_style("HelveticaNeue", true, false, false)
        .expect("resolve bundled Carlito Bold for HelveticaNeue-Bold");
    let sub_display = pgx2_font::substitute_font_metrics("HelveticaNeue", bold_face, 18.0, false)
        .expect("substitute metrics for Carlito Bold");
    assert!(
        sub_display.optical_scale_x1000 > 1000 && sub_display.optical_scale_x1000 <= 1102,
        "unexpected optical_scale_x1000: {}",
        sub_display.optical_scale_x1000
    );
    assert_eq!(sub_display.asc_ratio_x1000, 1060);

    let (_, reg_face) = reg
        .resolve_font_style("HelveticaNeue", false, false, false)
        .expect("resolve bundled Carlito Regular");
    let sub_body = pgx2_font::substitute_font_metrics("HelveticaNeue", reg_face, 12.0, false)
        .expect("substitute metrics for Carlito Regular");
    assert_eq!(sub_body.asc_ratio_x1000, 912);
    assert!(sub_body.optical_scale_x1000 > 1000 && sub_body.optical_scale_x1000 <= 1065);
    let sub_large = pgx2_font::substitute_font_metrics("HelveticaNeue", reg_face, 14.0, false)
        .expect("substitute metrics for Carlito Regular 14pt");
    assert_eq!(sub_large.asc_ratio_x1000, 952);
}
