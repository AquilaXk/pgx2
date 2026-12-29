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
    assert_eq!(loaded, 16, "expected 16 bundled static TTF faces");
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
fn substitute_font_metrics_applies_bounded_optical_cap_height_scale_for_bundled_fonts() {
    let budget = SecurityBudget::strict_default();
    let root = repo_root();
    let mut reg = FontRegistry::new();
    let loaded = reg.load_font_dir(&root.join("assets").join("fonts"), &budget);
    assert_eq!(loaded, 16);

    let (_, bold_face) = reg
        .resolve_font_style("HelveticaNeue", true, false, false)
        .expect("resolve bundled LiberationSans Bold for HelveticaNeue-Bold");
    assert!(
        bold_face
            .names
            .postscript_name
            .to_ascii_lowercase()
            .contains("liberationsans"),
        "expected LiberationSans for HelveticaNeue-Bold, got {}",
        bold_face.names.postscript_name
    );
    let sub_display = pgx2_font::substitute_font_metrics("HelveticaNeue", bold_face, 18.0, false)
        .expect("substitute metrics for LiberationSans Bold");
    assert!(
        (920..=1102).contains(&sub_display.optical_scale_x1000),
        "unexpected optical_scale_x1000: {}",
        sub_display.optical_scale_x1000
    );
    assert_eq!(sub_display.asc_ratio_x1000, 1060);

    let (_, reg_face) = reg
        .resolve_font_style("HelveticaNeue", false, false, false)
        .expect("resolve bundled LiberationSans Regular");
    let sub_body = pgx2_font::substitute_font_metrics("HelveticaNeue", reg_face, 12.0, false)
        .expect("substitute metrics for LiberationSans Regular");
    assert_eq!(sub_body.asc_ratio_x1000, 912);
    assert!((920..=1065).contains(&sub_body.optical_scale_x1000));
    let sub_large = pgx2_font::substitute_font_metrics("HelveticaNeue", reg_face, 14.0, false)
        .expect("substitute metrics for LiberationSans Regular 14pt");
    assert_eq!(sub_large.asc_ratio_x1000, 952);

    let (_, carlito_bold) = reg
        .resolve_font_style("Carlito", true, false, false)
        .expect("resolve bundled Carlito Bold");
    let sub_carlito =
        pgx2_font::substitute_font_metrics("HelveticaNeue", carlito_bold, 18.0, false)
            .expect("substitute metrics for Carlito Bold");
    assert!(sub_carlito.optical_scale_x1000 > 1000 && sub_carlito.optical_scale_x1000 <= 1102);
}

#[test]
fn bundled_font_pack_routes_families_and_bold_cjk_fallback_precisely() {
    let budget = SecurityBudget::strict_default();
    let root = repo_root();
    let mut reg = FontRegistry::new();
    let loaded = reg.load_font_dir(&root.join("assets").join("fonts"), &budget);
    assert_eq!(loaded, 16);

    for id in 0..reg.face_count() {
        let face = reg.face(id).expect("face by id");
        assert!(
            face.loca.is_some(),
            "bundled face {} must have TrueType glyf/loca outlines",
            face.names.postscript_name
        );
        assert!(
            face.fvar.is_none(),
            "bundled face {} must be a static TTF without fvar",
            face.names.postscript_name
        );
    }

    let check_family = |query: &str,
                        bold: bool,
                        italic: bool,
                        mono: bool,
                        expected_substr: &str| {
        let (_, face) = reg
            .resolve_font_style(query, bold, italic, mono)
            .expect("resolve bundled font family");
        let ps = face.names.postscript_name.to_ascii_lowercase();
        let fam = face.names.effective_family().to_ascii_lowercase();
        assert!(
            ps.contains(expected_substr) || fam.contains(expected_substr),
            "query={query} (bold={bold}, italic={italic}, mono={mono}) expected '{expected_substr}', got ps='{ps}' fam='{fam}'"
        );
        assert_eq!(
            face.is_bold(),
            bold,
            "query={query} bold mismatch on ps='{ps}'"
        );
    };

    check_family("HelveticaNeue", false, false, false, "liberationsans");
    check_family("HelveticaNeue", true, false, false, "liberationsans");
    check_family("HelveticaNeue", false, true, false, "liberationsans");
    check_family("HelveticaNeue", true, true, false, "liberationsans");
    check_family("Helvetica", false, false, false, "liberationsans");
    check_family("Arial", true, false, false, "liberationsans");

    check_family("LucidaGrande", false, false, false, "dejavusans");
    check_family("LucidaGrande", true, false, false, "dejavusans");

    check_family("Courier", false, false, true, "liberationmono");
    check_family("CourierNewPSMT", true, false, true, "liberationmono");
    check_family("Menlo-Regular", false, false, true, "liberationmono");
    check_family("Menlo-Bold", true, false, true, "liberationmono");

    check_family("Times-Roman", false, false, false, "liberationserif");
    check_family("TimesNewRomanPSMT", true, false, false, "liberationserif");
    check_family("Georgia", false, false, false, "liberationserif");

    check_family("Calibri", false, false, false, "carlito");
    check_family("Calibri", true, true, false, "carlito");

    let (_, kr_reg) = reg
        .resolve_font_style("AppleSDGothicNeo-Regular", false, false, false)
        .expect("resolve Korean regular");
    assert!(kr_reg
        .names
        .postscript_name
        .to_ascii_lowercase()
        .contains("notosanskr"));
    assert!(!kr_reg.is_bold());
    assert_ne!(kr_reg.glyph_id('한'), 0);
    assert_ne!(kr_reg.glyph_id('あ'), 0);
    assert_ne!(kr_reg.glyph_id('漢'), 0);

    let (_, kr_bold) = reg
        .resolve_font_style("AppleSDGothicNeo-Bold", true, false, false)
        .expect("resolve Korean bold");
    assert!(kr_bold
        .names
        .postscript_name
        .to_ascii_lowercase()
        .contains("notosanskr"));
    assert!(kr_bold.is_bold());
    assert_ne!(kr_bold.glyph_id('한'), 0);

    let (hn_reg_id, _) = reg
        .resolve_font_style("HelveticaNeue", false, false, false)
        .expect("HelveticaNeue regular");
    let (fb_reg_id, fb_reg_gid) = reg
        .resolve_char_fallback(hn_reg_id, '한')
        .expect("fallback Hangul for regular primary");
    assert_ne!(fb_reg_gid, 0);
    assert!(
        !reg.face(fb_reg_id).expect("fallback reg face").is_bold(),
        "regular primary must prefer regular CJK fallback"
    );

    let (hn_bold_id, _) = reg
        .resolve_font_style("HelveticaNeue", true, false, false)
        .expect("HelveticaNeue bold");
    let (fb_bold_id, fb_bold_gid) = reg
        .resolve_char_fallback(hn_bold_id, '한')
        .expect("fallback Hangul for bold primary");
    assert_ne!(fb_bold_gid, 0);
    assert!(
        reg.face(fb_bold_id).expect("fallback bold face").is_bold(),
        "bold primary must prefer bold CJK fallback"
    );
}

#[test]
fn fallback_glyph_metrics_cover_all_script_groups_and_small_kana() {
    use pgx2_contracts::Q26Pt;
    use pgx2_font::{fallback_glyph_metrics, FallbackScriptGroup};

    let kr = fallback_glyph_metrics('한');
    assert_eq!(kr.script_group, FallbackScriptGroup::KoreanHangul);
    assert_eq!(kr.advance_units_1000, 868);
    assert_eq!(kr.ascender_units_1000, 880);
    assert_eq!(kr.descender_units_1000, -120);
    assert_eq!(kr.stroke_width_units_1000, 88);
    assert!(kr.is_fullwidth);
    let adv_12pt = kr.advance_q26(Q26Pt::from_pt_f32(12.0));
    assert!(adv_12pt.0 > 0);

    for ch in ['あ', 'ア', 'ー', 'が', 'パ'] {
        let m = fallback_glyph_metrics(ch);
        assert_eq!(m.script_group, FallbackScriptGroup::JapaneseKana);
        assert_eq!(m.advance_units_1000, 960, "normal kana {ch}");
        assert!(m.is_fullwidth);
    }
    for ch in [
        'ぁ', 'ぃ', 'ぅ', 'ぇ', 'ぉ', 'っ', 'ゃ', 'ゅ', 'ょ', 'ゎ', 'ァ', 'ィ', 'ゥ', 'ェ', 'ォ',
        'ッ', 'ャ', 'ュ', 'ョ', 'ヮ',
    ] {
        let m = fallback_glyph_metrics(ch);
        assert_eq!(m.script_group, FallbackScriptGroup::JapaneseKana);
        assert_eq!(m.advance_units_1000, 840, "small kana {ch}");
    }

    let cjk = fallback_glyph_metrics('漢');
    assert_eq!(cjk.script_group, FallbackScriptGroup::CjkIdeograph);
    assert_eq!(cjk.advance_units_1000, 1000);
    assert!(cjk.is_fullwidth);

    let emoji = fallback_glyph_metrics('🚀');
    assert_eq!(emoji.script_group, FallbackScriptGroup::SymbolsEmoji);
    assert_eq!(emoji.advance_units_1000, 1000);
    assert!(emoji.is_fullwidth);

    let sym = fallback_glyph_metrics('★');
    assert_eq!(sym.script_group, FallbackScriptGroup::SymbolsEmoji);
    assert_eq!(sym.advance_units_1000, 620);
    assert!(!sym.is_fullwidth);

    let fw_punct = fallback_glyph_metrics('！');
    assert_eq!(fw_punct.advance_units_1000, 860);
    assert!(fw_punct.is_fullwidth);

    let latin = fallback_glyph_metrics('A');
    assert_eq!(latin.advance_units_1000, 560);
    assert!(!latin.is_fullwidth);
}

#[test]
fn synthesize_fallback_design_outline_covers_hangul_kana_and_cjk_tables() {
    use pgx2_font::synthesize_fallback_design_outline;

    assert!(synthesize_fallback_design_outline('A').is_none());
    assert!(synthesize_fallback_design_outline('9').is_none());
    assert!(synthesize_fallback_design_outline('🚀').is_none());

    for cho in 0..19u32 {
        let ch = char::from_u32(0xAC00 + cho * 588).expect("valid hangul cho");
        let out = synthesize_fallback_design_outline(ch).expect("hangul cho outline");
        assert!(out.contour_count > 0 && !out.commands.is_empty());
        assert!(out.max_x > out.min_x && out.max_y > out.min_y);
    }
    for jung in 0..21u32 {
        let ch = char::from_u32(0xAC00 + jung * 28).expect("valid hangul jung");
        let out = synthesize_fallback_design_outline(ch).expect("hangul jung outline");
        assert!(out.contour_count > 0 && !out.commands.is_empty());
    }
    for jong in 0..28u32 {
        let ch = char::from_u32(0xAC00 + 8 * 28 + jong).expect("valid hangul jong");
        let out = synthesize_fallback_design_outline(ch).expect("hangul jong outline");
        assert!(out.contour_count > 0);
        let ch_mixed = char::from_u32(0xAC00 + 9 * 28 + jong).expect("valid hangul mixed");
        let out_m = synthesize_fallback_design_outline(ch_mixed).expect("hangul mixed outline");
        assert!(out_m.contour_count > 0);
    }

    for cp in 0x3131..=0x3163u32 {
        let ch = char::from_u32(cp).expect("jamo");
        let out = synthesize_fallback_design_outline(ch).expect("jamo outline");
        assert!(out.contour_count > 0, "jamo U+{cp:04X}");
    }

    for cp in (0x3041..=0x3096u32).chain(0x309D..=0x309Fu32) {
        let ch = char::from_u32(cp).expect("hiragana");
        let out = synthesize_fallback_design_outline(ch).expect("hiragana outline");
        assert!(out.contour_count > 0, "hiragana U+{cp:04X}");
    }
    let ka = synthesize_fallback_design_outline('か').expect("ka");
    let ga = synthesize_fallback_design_outline('が').expect("ga");
    assert_eq!(ga.contour_count, ka.contour_count + 2);
    let ha = synthesize_fallback_design_outline('は').expect("ha");
    let pa = synthesize_fallback_design_outline('ぱ').expect("pa");
    assert_eq!(pa.contour_count, ha.contour_count + 12);
    let su = synthesize_fallback_design_outline('す').expect("su");
    assert!(su.contour_count >= 16);

    for cp in (0x30A1..=0x30FAu32).chain(0x30FC..=0x30FFu32) {
        let ch = char::from_u32(cp).expect("katakana");
        let out = synthesize_fallback_design_outline(ch).expect("katakana outline");
        assert!(out.contour_count > 0, "katakana U+{cp:04X}");
    }
    let prolonged = synthesize_fallback_design_outline('ー').expect("prolonged mark");
    assert_eq!(prolonged.contour_count, 1);
    let u_kata = synthesize_fallback_design_outline('ウ').expect("u");
    let vu_kata = synthesize_fallback_design_outline('ヴ').expect("vu");
    assert_eq!(vu_kata.contour_count, u_kata.contour_count + 2);

    let explicit_cjk = [
        '一', '二', '三', '十', '人', '大', '小', '口', '日', '本', '中', '文', '漢', '字',
    ];
    for ch in explicit_cjk {
        let out = synthesize_fallback_design_outline(ch).expect("explicit cjk");
        assert!(out.contour_count > 0 && out.max_x > out.min_x);
    }
    assert_eq!(
        synthesize_fallback_design_outline('一')
            .expect("one")
            .contour_count,
        1
    );
    assert_eq!(
        synthesize_fallback_design_outline('漢')
            .expect("han")
            .contour_count,
        14
    );

    let mut seen_layouts = [false; 4];
    let mut seen_bit4 = false;
    let mut seen_bit8 = false;
    for cp in 0x4F00..0x4F60u32 {
        let ch = char::from_u32(cp).expect("cjk");
        let out = synthesize_fallback_design_outline(ch).expect("hashed cjk");
        assert!(out.contour_count >= 5);
        let h1 = (cp.wrapping_mul(2654435761)) >> 16;
        seen_layouts[(h1 & 3) as usize] = true;
        if (h1 & 4) != 0 {
            seen_bit4 = true;
        }
        if (h1 & 8) != 0 {
            seen_bit8 = true;
        }
    }
    assert!(seen_layouts.iter().all(|&b| b));
    assert!(seen_bit4 && seen_bit8);
}
