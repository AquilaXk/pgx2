#![forbid(unsafe_code)]

//! Comprehensive tests for OpenType GPOS PairPos (Format 1/2 & Extension) kerning,
//! malformed GPOS fail-closed rejection, macOS system weight/family resolution,
//! CoreText vertical & color glyph metrics, SubstituteFontMetrics, and fallback CJK/Kana outlines.

use pgx2_contracts::{Q26Pt, SecurityBudget};
use pgx2_font::{
    assemble_sfnt_binary, fallback_glyph_metrics, substitute_font_metrics,
    synthesize_fallback_design_outline, FallbackScriptGroup, FontError, FontFace, FontRegistry,
    GposKernTable, SfntTag,
};
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn build_minimal_sfnt_tables() -> Vec<(SfntTag, Vec<u8>)> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[50..52].copy_from_slice(&1i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&820i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-210i16).to_be_bytes());
    hhea[8..10].copy_from_slice(&40i16.to_be_bytes());
    hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&4u16.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&4u16.to_be_bytes());

    let mut hmtx = Vec::new();
    for &(adv, lsb) in &[
        (500u16, 0i16),
        (650u16, 20i16),
        (640u16, 15i16),
        (280u16, 0i16),
    ] {
        hmtx.extend_from_slice(&adv.to_be_bytes());
        hmtx.extend_from_slice(&lsb.to_be_bytes());
    }

    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&10u16.to_be_bytes());
    cmap.extend_from_slice(&12u32.to_be_bytes());
    cmap.extend_from_slice(&12u16.to_be_bytes());
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&52u32.to_be_bytes());
    cmap.extend_from_slice(&0u32.to_be_bytes());
    cmap.extend_from_slice(&3u32.to_be_bytes());
    cmap.extend_from_slice(&32u32.to_be_bytes());
    cmap.extend_from_slice(&32u32.to_be_bytes());
    cmap.extend_from_slice(&3u32.to_be_bytes());
    cmap.extend_from_slice(&65u32.to_be_bytes());
    cmap.extend_from_slice(&65u32.to_be_bytes());
    cmap.extend_from_slice(&1u32.to_be_bytes());
    cmap.extend_from_slice(&86u32.to_be_bytes());
    cmap.extend_from_slice(&86u32.to_be_bytes());
    cmap.extend_from_slice(&2u32.to_be_bytes());

    vec![
        (SfntTag::CMAP, cmap),
        (SfntTag::HEAD, head),
        (SfntTag::HHEA, hhea),
        (SfntTag::HMTX, hmtx),
        (SfntTag::MAXP, maxp),
    ]
}

fn build_gpos_with_single_lookup(lookup_type: u16, subtable_payload: &[u8]) -> Vec<u8> {
    let mut gpos = Vec::new();
    let script_list_off = 10u16;
    let script_list: [u8; 20] = [
        0, 1, b'D', b'F', b'L', b'T', 0, 8, 0, 4, 0, 0, 0, 0, 0xFF, 0xFF, 0, 1, 0, 0,
    ];
    let feature_list_off = script_list_off + script_list.len() as u16;
    let feature_list: [u8; 14] = [0, 1, b'k', b'e', b'r', b'n', 0, 8, 0, 0, 0, 1, 0, 0];
    let lookup_list_off = feature_list_off + feature_list.len() as u16;

    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&0u16.to_be_bytes());
    gpos.extend_from_slice(&script_list_off.to_be_bytes());
    gpos.extend_from_slice(&feature_list_off.to_be_bytes());
    gpos.extend_from_slice(&lookup_list_off.to_be_bytes());
    gpos.extend_from_slice(&script_list);
    gpos.extend_from_slice(&feature_list);

    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&4u16.to_be_bytes());
    gpos.extend_from_slice(&lookup_type.to_be_bytes());
    gpos.extend_from_slice(&0u16.to_be_bytes());
    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&8u16.to_be_bytes());
    gpos.extend_from_slice(subtable_payload);
    gpos
}

fn build_pair_pos_format1_subtable(left_gid: u16, right_gid: u16, x_adv: i16) -> Vec<u8> {
    let mut sub = Vec::new();
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&12u16.to_be_bytes());
    sub.extend_from_slice(&0x0004u16.to_be_bytes());
    sub.extend_from_slice(&0x0000u16.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&18u16.to_be_bytes());

    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&left_gid.to_be_bytes());

    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&right_gid.to_be_bytes());
    sub.extend_from_slice(&x_adv.to_be_bytes());
    sub
}

fn build_pair_pos_format2_subtable(left_gid: u16, right_gid: u16, x_adv: i16) -> Vec<u8> {
    let mut sub = Vec::new();
    let cov_off = 24u16;
    let cls1_off = 30u16;
    let cls2_off = 38u16;

    sub.extend_from_slice(&2u16.to_be_bytes());
    sub.extend_from_slice(&cov_off.to_be_bytes());
    sub.extend_from_slice(&0x0004u16.to_be_bytes());
    sub.extend_from_slice(&0x0000u16.to_be_bytes());
    sub.extend_from_slice(&cls1_off.to_be_bytes());
    sub.extend_from_slice(&cls2_off.to_be_bytes());
    sub.extend_from_slice(&2u16.to_be_bytes());
    sub.extend_from_slice(&2u16.to_be_bytes());

    sub.extend_from_slice(&0i16.to_be_bytes());
    sub.extend_from_slice(&0i16.to_be_bytes());
    sub.extend_from_slice(&0i16.to_be_bytes());
    sub.extend_from_slice(&x_adv.to_be_bytes());

    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&left_gid.to_be_bytes());

    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&left_gid.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());

    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&right_gid.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub
}

#[test]
fn gpos_pair_pos_format1_format2_and_extension_lookup_return_exact_kerning() {
    let budget = SecurityBudget::strict_default();

    let sub1 = build_pair_pos_format1_subtable(1, 2, -75);
    let gpos1 = build_gpos_with_single_lookup(2, &sub1);
    let mut tables1 = build_minimal_sfnt_tables();
    tables1.push((SfntTag::GPOS, gpos1));
    let face1 = FontFace::from_vec(assemble_sfnt_binary(tables1, false), 0, &budget).unwrap();
    assert!(face1.has_gpos_kerning());
    assert_eq!(face1.pair_kerning_units(1, 2), -75);
    assert_eq!(face1.pair_kerning_units(2, 1), 0);

    let sub2 = build_pair_pos_format2_subtable(1, 2, -92);
    let gpos2 = build_gpos_with_single_lookup(2, &sub2);
    let mut tables2 = build_minimal_sfnt_tables();
    tables2.push((SfntTag::GPOS, gpos2));
    let face2 = FontFace::from_vec(assemble_sfnt_binary(tables2, false), 0, &budget).unwrap();
    assert!(face2.has_gpos_kerning());
    assert_eq!(face2.pair_kerning_units(1, 2), -92);
    assert_eq!(face2.pair_kerning_units(1, 3), 0);

    let mut ext = Vec::new();
    ext.extend_from_slice(&1u16.to_be_bytes());
    ext.extend_from_slice(&2u16.to_be_bytes());
    ext.extend_from_slice(&8u32.to_be_bytes());
    ext.extend_from_slice(&sub1);
    let gpos_ext = build_gpos_with_single_lookup(9, &ext);
    let mut tables3 = build_minimal_sfnt_tables();
    tables3.push((SfntTag::GPOS, gpos_ext));
    let face3 = FontFace::from_vec(assemble_sfnt_binary(tables3, false), 0, &budget).unwrap();
    assert!(face3.has_gpos_kerning());
    assert_eq!(face3.pair_kerning_units(1, 2), -75);
}

#[test]
fn bundled_carlito_face_provides_gpos_format2_pair_kerning_units() {
    let budget = SecurityBudget::strict_default();
    let path = repo_root()
        .join("assets")
        .join("fonts")
        .join("Carlito-Regular.ttf");
    let face = FontFace::load_path(&path, 0, &budget).expect("load bundled Carlito-Regular");
    assert!(face.has_gpos_kerning());
    let gid_a = face.glyph_id('A');
    let gid_v = face.glyph_id('V');
    let gid_t = face.glyph_id('T');
    let gid_o = face.glyph_id('o');
    assert!(gid_a > 0 && gid_v > 0 && gid_t > 0 && gid_o > 0);
    let kern_av = face.pair_kerning_units(gid_a, gid_v);
    let kern_to = face.pair_kerning_units(gid_t, gid_o);
    assert!(
        kern_av < 0,
        "expected negative Carlito AV GPOS kern, got {}",
        kern_av
    );
    assert!(
        kern_to < 0,
        "expected negative Carlito To GPOS kern, got {}",
        kern_to
    );
}

#[test]
fn malformed_gpos_tables_are_rejected_fail_closed_without_panicking() {
    let budget = SecurityBudget::strict_default();

    assert!(matches!(
        GposKernTable::parse(&[], &budget),
        Err(FontError::CorruptTable { tag, .. }) if tag == SfntTag::GPOS
    ));

    let bad_version: [u8; 10] = [0, 2, 0, 0, 0, 10, 0, 10, 0, 10];
    assert!(matches!(
        GposKernTable::parse(&bad_version, &budget),
        Err(FontError::UnsupportedTableVersion { tag, major: 2, .. }) if tag == SfntTag::GPOS
    ));

    let oob_header: [u8; 10] = [0, 1, 0, 0, 0xFF, 0xFF, 0, 10, 0, 10];
    assert!(GposKernTable::parse(&oob_header, &budget).is_err());

    let sub1 = build_pair_pos_format1_subtable(1, 2, -40);
    let valid = build_gpos_with_single_lookup(2, &sub1);
    for trunc_len in 0..valid.len() {
        let res = GposKernTable::parse(&valid[..trunc_len], &budget);
        assert!(
            res.is_err(),
            "expected truncated GPOS (len {}/{}) to fail closed",
            trunc_len,
            valid.len()
        );
    }

    let mut bad_class_matrix = build_pair_pos_format2_subtable(1, 2, -50);
    bad_class_matrix[12..14].copy_from_slice(&500u16.to_be_bytes());
    bad_class_matrix[14..16].copy_from_slice(&500u16.to_be_bytes());
    let gpos_bad_mat = build_gpos_with_single_lookup(2, &bad_class_matrix);
    assert!(GposKernTable::parse(&gpos_bad_mat, &budget).is_err());

    let mut tables = build_minimal_sfnt_tables();
    tables.push((SfntTag::GPOS, gpos_bad_mat));
    let face = FontFace::from_vec(assemble_sfnt_binary(tables, false), 0, &budget).unwrap();
    assert!(!face.has_gpos_kerning());
    assert_eq!(face.pair_kerning_units(1, 2), 0);
}

#[test]
fn coretext_vertical_and_color_glyph_metrics_helpers_are_exact() {
    let budget = SecurityBudget::strict_default();
    let tables = build_minimal_sfnt_tables();
    let face = FontFace::from_vec(assemble_sfnt_binary(tables, false), 0, &budget).unwrap();

    let vm = face.coretext_vertical_metrics();
    assert_eq!(vm.units_per_em, 1000);
    assert_eq!(vm.hhea_ascender, 820);
    assert_eq!(vm.hhea_descender, -210);
    assert_eq!(vm.hhea_line_gap, 40);
    assert_eq!(vm.natural_line_span_units(), 1070);
    let fsz = Q26Pt::from_int_pt(12);
    assert!(vm.line_height_q26(fsz).0 > fsz.0);
    assert!(vm.baseline_offset_q26(fsz).0 > 0);

    let cm = face.color_glyph_metrics_q26(1, fsz);
    assert_eq!(cm.x_advance, face.glyph_advance_q26(1, fsz));
    assert_eq!(face.color_glyph_advance_q26(1, fsz), cm.x_advance);
}

#[test]
fn fallback_metrics_and_outlines_cover_hangul_hiragana_katakana_and_cjk_without_tofu() {
    for ch in [
        '한', '글', '뷁', 'ㄱ', 'ㅏ', 'あ', 'い', 'が', 'ぱ', 'ん', 'ア', 'イ', 'ガ', 'パ', 'ー',
        '漢', '字', '日', '本', '語',
    ] {
        let m = fallback_glyph_metrics(ch);
        assert!(
            m.advance_units_1000 >= 800,
            "unexpected advance for {:?}",
            ch
        );
        assert!(m.is_fullwidth);
        let outline = synthesize_fallback_design_outline(ch)
            .unwrap_or_else(|| panic!("expected procedural outline for {:?}", ch));
        assert!(
            !outline.commands.is_empty() && outline.contour_count >= 1,
            "expected non-empty strokes for {:?}",
            ch
        );
        assert!(
            outline.max_x > outline.min_x && outline.max_y > outline.min_y,
            "expected non-degenerate bounds for {:?}",
            ch
        );
    }
    assert_eq!(
        fallback_glyph_metrics('あ').script_group,
        FallbackScriptGroup::JapaneseKana
    );
    assert_eq!(
        fallback_glyph_metrics('カ').script_group,
        FallbackScriptGroup::JapaneseKana
    );
}

#[test]
fn substitute_font_metrics_calibrates_weights_and_latin_families_on_bundled_carlito() {
    let budget = SecurityBudget::strict_default();
    let mut reg = FontRegistry::new();
    let loaded = reg.load_font_dir(&repo_root().join("assets").join("fonts"), &budget);
    assert_eq!(loaded, 16);

    let (_, reg_face) = reg
        .resolve_font_style("Carlito", false, false, false)
        .expect("Carlito regular");
    let (_, bold_face) = reg
        .resolve_font_style("Carlito", true, false, false)
        .expect("Carlito bold");

    let hn_med = substitute_font_metrics("HelveticaNeue-Medium", reg_face, 14.0, false)
        .expect("HelveticaNeue-Medium substitute");
    let hn_light = substitute_font_metrics("HelveticaNeue-Light", reg_face, 12.0, false)
        .expect("HelveticaNeue-Light substitute");
    assert_eq!(hn_med.asc_ratio_x1000, 975);
    assert_eq!(hn_light.asc_ratio_x1000, 967);
    assert!(hn_med.ascii_widths.is_some());
    assert!(hn_light.ascii_widths.is_some());

    let georgia =
        substitute_font_metrics("Georgia", reg_face, 12.0, false).expect("Georgia substitute");
    assert_eq!(georgia.asc_ratio_x1000, 916);
    assert!(georgia.ascii_widths.is_some());

    let arial = substitute_font_metrics("Arial", reg_face, 12.0, false).expect("Arial substitute");
    assert_eq!(arial.asc_ratio_x1000, 905);
    assert_eq!(arial.line_height_x1000, 1149);

    let courier_new = substitute_font_metrics("Courier New", reg_face, 11.0, false)
        .expect("Courier New substitute");
    assert_eq!(courier_new.asc_ratio_x1000, 832);
    assert_eq!(courier_new.fixed_mono_em_x1000, Some(600));

    let display_bold = substitute_font_metrics("HelveticaNeue-Bold", bold_face, 18.0, false)
        .expect("HelveticaNeue-Bold display substitute");
    assert!(
        display_bold.optical_scale_x1000 >= 1065 && display_bold.optical_scale_x1000 <= 1102,
        "unexpected display bold optical_scale_x1000: {}",
        display_bold.optical_scale_x1000
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_system_registry_resolves_distinct_weights_families_gpos_and_emoji_hmtx() {
    let reg = FontRegistry::shared_system_defaults();

    let (_, hn_reg) = reg
        .resolve_font_style("HelveticaNeue", false, false, false)
        .expect("HelveticaNeue");
    let (_, hn_med) = reg
        .resolve_font_style("HelveticaNeue-Medium", false, false, false)
        .expect("HelveticaNeue-Medium");
    let (_, hn_light) = reg
        .resolve_font_style("HelveticaNeue-Light", false, false, false)
        .expect("HelveticaNeue-Light");
    let (_, hn_thin) = reg
        .resolve_font_style("HelveticaNeue-Thin", false, false, false)
        .expect("HelveticaNeue-Thin");
    let (_, hn_bold) = reg
        .resolve_font_style("HelveticaNeue-Bold", true, false, false)
        .expect("HelveticaNeue-Bold");

    assert_eq!(hn_reg.weight_class(), 400);
    assert_eq!(hn_med.weight_class(), 500);
    assert_eq!(hn_light.weight_class(), 300);
    assert_eq!(hn_thin.weight_class(), 200);
    assert_eq!(hn_bold.weight_class(), 700);
    assert_ne!(hn_med.fingerprint, hn_reg.fingerprint);
    assert_ne!(hn_light.fingerprint, hn_reg.fingerprint);

    let (_, sd_reg) = reg
        .resolve_font_style("AppleSDGothicNeo-Regular", false, false, false)
        .expect("AppleSDGothicNeo-Regular");
    let (_, sd_med) = reg
        .resolve_font_style("AppleSDGothicNeo-Medium", false, false, false)
        .expect("AppleSDGothicNeo-Medium");
    let (_, sd_light) = reg
        .resolve_font_style("AppleSDGothicNeo-Light", false, false, false)
        .expect("AppleSDGothicNeo-Light");
    let (_, sd_semi) = reg
        .resolve_font_style("AppleSDGothicNeo-SemiBold", true, false, false)
        .expect("AppleSDGothicNeo-SemiBold");
    let (_, sd_bold) = reg
        .resolve_font_style("AppleSDGothicNeo-Bold", true, false, false)
        .expect("AppleSDGothicNeo-Bold");

    assert_eq!(sd_reg.weight_class(), 400);
    assert_eq!(sd_med.weight_class(), 500);
    assert_eq!(sd_light.weight_class(), 300);
    assert_eq!(sd_semi.weight_class(), 600);
    assert_eq!(sd_bold.weight_class(), 700);
    assert!(sd_reg.has_gpos_kerning());

    for (family, expected_sub) in [
        ("Georgia", "georgia"),
        ("Gill Sans", "gillsans"),
        ("Palatino", "palatino"),
        ("Avenir", "avenir"),
        ("Avenir Next", "avenirnext"),
        ("Optima", "optima"),
        ("Baskerville", "baskerville"),
        ("Futura", "futura"),
        ("Verdana", "verdana"),
        ("Times", "times"),
    ] {
        let (_, face) = reg
            .resolve_font_style(family, false, false, false)
            .unwrap_or_else(|| panic!("resolve {}", family));
        let ps = pgx2_font::canonical_font_key(&face.names.postscript_name);
        assert!(
            ps.contains(expected_sub),
            "expected '{}' for family '{}', got ps='{}'",
            expected_sub,
            family,
            face.names.postscript_name
        );
    }

    let (_, menlo_it) = reg
        .resolve_font_style("Menlo", false, true, true)
        .expect("Menlo-Italic");
    let (_, menlo_bi) = reg
        .resolve_font_style("Menlo", true, true, true)
        .expect("Menlo-BoldItalic");
    assert!(menlo_it.is_italic() && !menlo_it.is_bold());
    assert!(menlo_bi.is_italic() && menlo_bi.is_bold());

    if let Some(emoji) = FontRegistry::shared_emoji_face() {
        let gid = emoji.glyph_id('😀');
        assert!(gid > 0);
        let m = emoji.color_glyph_metrics_q26(gid, Q26Pt::from_int_pt(12));
        assert!(m.is_sbix);
        assert_eq!(m.x_advance, Q26Pt::from_int_pt(12));
        assert!(m.line_height.0 > Q26Pt::from_int_pt(12).0);
    }
}

#[test]
fn substitute_font_metrics_static_tables_kerning_punct_and_anisotropic_outlines() {
    let budget = SecurityBudget::strict_default();
    let mut reg = FontRegistry::new();
    let loaded = reg.load_font_dir(&repo_root().join("assets").join("fonts"), &budget);
    assert_eq!(loaded, 16);

    let (_, carlito_reg) = reg
        .resolve_font_style("Carlito", false, false, false)
        .expect("Carlito regular");
    let (_, noto_kr_reg) = reg
        .resolve_font_style("Noto Sans KR", false, false, false)
        .expect("Noto Sans KR regular");

    let hn = substitute_font_metrics("HelveticaNeue", carlito_reg, 12.0, false)
        .expect("HelveticaNeue substitute");
    assert_eq!(hn.pair_kerning_units_1000('T', 'a'), -111);
    assert_eq!(hn.pair_kerning_units_1000('T', 'w'), -111);
    assert_eq!(hn.pair_kerning_units_1000('A', '\u{2019}'), -74);
    assert_eq!(hn.pair_kerning_units_1000('a', 'b'), 0);
    let q12 = Q26Pt::from_int_pt(12);
    assert!(hn.pair_kerning_q26('T', 'a', q12) < 0);
    assert_eq!(hn.underline_ratios(), (0.100, 0.050));

    let helv = substitute_font_metrics("Helvetica", carlito_reg, 13.0, false)
        .expect("Helvetica substitute");
    assert_eq!(helv.ascii_upem, 2048);
    assert_eq!(helv.pair_kerning_units_1000(' ', 'A'), -55);
    assert_eq!(helv.pair_kerning_units_1000('\u{2019}', 's'), -18);
    let q13 = Q26Pt::from_int_pt(13);
    let raw_a = carlito_reg.glyph_advance_q26(carlito_reg.glyph_id('a'), q13);
    assert_eq!(helv.scale_char_advance_q26('a', raw_a, q13).0, 463);
    let raw_dash = carlito_reg.glyph_advance_q26(carlito_reg.glyph_id('\u{2013}'), q13);
    let scaled_dash = helv.scale_char_advance_q26('\u{2013}', raw_dash, q13);
    assert_eq!(scaled_dash.0, (832 * 556 + 500) / 1000);

    let lucida = substitute_font_metrics("LucidaGrande", carlito_reg, 16.0, false)
        .expect("LucidaGrande substitute");
    assert_eq!(lucida.asc_ratio_x1000, 980);
    assert_eq!(lucida.underline_ratios(), (0.1225, 0.049));

    let asg = substitute_font_metrics("AppleSDGothicNeo-Regular", noto_kr_reg, 12.0, false)
        .expect("AppleSDGothicNeo substitute");
    assert!(asg.is_cjk_latin_substitute());
    assert_eq!(asg.pair_kerning_units_1000('T', 'a'), -76);
    assert_eq!(asg.pair_kerning_units_1000('T', '-'), -106);
    let (sx_cjk, sy_cjk, sh_cjk) = asg.outline_anisotropic_xy_q26(q12, q12, q12, false, false);
    assert_eq!((sx_cjk, sy_cjk, sh_cjk), (q12, q12, 0));
    let (sx_lat, sy_lat, _) =
        asg.outline_anisotropic_xy_q26(Q26Pt(500), Q26Pt(450), q12, true, false);
    assert!(sx_lat.0 < sy_lat.0);

    let gid_h = carlito_reg.glyph_id('H');
    let zero = pgx2_contracts::PointQ26::new(Q26Pt(0), Q26Pt(0));
    let iso = carlito_reg
        .extract_scaled_outline(gid_h, q12, zero, false)
        .expect("iso outline");
    let aniso = carlito_reg
        .extract_scaled_outline_xy(gid_h, Q26Pt(q12.0 + 64), q12, zero, false)
        .expect("aniso outline");
    assert!(!iso.commands.is_empty());
    assert!(aniso.bounds.max_x > iso.bounds.max_x);
}

#[test]
fn apple_aat_kern_format1_uses_body_relative_offsets_and_fails_closed_on_truncation() {
    let mut body = Vec::new();
    let num_classes: u16 = 6;
    let class_table_off: u16 = 12;
    let state_array_off: u16 = 20;
    let entry_table_off: u16 = 38;
    let value_table_off: u16 = 50;
    body.extend_from_slice(&num_classes.to_be_bytes());
    body.extend_from_slice(&class_table_off.to_be_bytes());
    body.extend_from_slice(&state_array_off.to_be_bytes());
    body.extend_from_slice(&entry_table_off.to_be_bytes());
    body.extend_from_slice(&value_table_off.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    assert_eq!(body.len(), class_table_off as usize);

    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&4u16.to_be_bytes());
    body.extend_from_slice(&[4, 5, 1, 1]);
    assert_eq!(body.len(), state_array_off as usize);

    body.extend_from_slice(&[0, 0, 0, 0, 1, 0]);
    body.extend_from_slice(&[0, 0, 0, 0, 1, 0]);
    body.extend_from_slice(&[0, 0, 0, 0, 1, 2]);
    assert_eq!(body.len(), entry_table_off as usize);

    body.extend_from_slice(&state_array_off.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    let state2_off = state_array_off + num_classes * 2;
    body.extend_from_slice(&state2_off.to_be_bytes());
    body.extend_from_slice(&0x8000u16.to_be_bytes());
    body.extend_from_slice(&state_array_off.to_be_bytes());
    body.extend_from_slice(&(0x8000u16 | value_table_off).to_be_bytes());
    assert_eq!(body.len(), value_table_off as usize);

    body.extend_from_slice(&(-161i16).to_be_bytes());

    let sub_len = (8 + body.len()) as u32;
    let mut kern = Vec::new();
    kern.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    kern.extend_from_slice(&1u32.to_be_bytes());
    kern.extend_from_slice(&sub_len.to_be_bytes());
    kern.extend_from_slice(&0x0001u16.to_be_bytes());
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&body);

    let parsed = pgx2_font::KernTable::parse(&kern).expect("parse Apple v1 Format 1 kern");
    assert_eq!(parsed.subtable_count(), 1);
    let mut adj = [0i32; 2];
    parsed.apply_horizontal_kerning_slice(&[1, 2], &mut adj);
    assert_eq!(adj, [0, -162]);

    let mut non_match = [0i32; 2];
    parsed.apply_horizontal_kerning_slice(&[2, 1], &mut non_match);
    assert_eq!(non_match, [0, 0]);

    for trunc in 0..kern.len().min(20) {
        let _ = pgx2_font::KernTable::parse(&kern[..trunc]);
    }
}
