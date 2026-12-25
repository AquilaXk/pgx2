#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-font`: SFNT directory & checksums, TTC probing,
//! cmap/hmtx/head/hhea/maxp/OS2/name/kern tables, outline scaling, subset assembly, and registry.

use pgx2_contracts::{PointQ26, Q26Pt, SecurityBudget};
use pgx2_font::*;
use std::sync::Arc;

fn build_synthetic_sfnt_with_kern() -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[36..38].copy_from_slice(&0i16.to_be_bytes());
    head[38..40].copy_from_slice(&(-200i16).to_be_bytes());
    head[40..42].copy_from_slice(&900i16.to_be_bytes());
    head[42..44].copy_from_slice(&800i16.to_be_bytes());
    head[50..52].copy_from_slice(&1i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[8..10].copy_from_slice(&100i16.to_be_bytes());
    hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&3u16.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&3u16.to_be_bytes());

    let mut hmtx = Vec::new();
    for &(adv, lsb) in &[(500u16, 0i16), (600u16, 30i16), (700u16, 20i16)] {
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
    cmap.extend_from_slice(&40u32.to_be_bytes());
    cmap.extend_from_slice(&0u32.to_be_bytes());
    cmap.extend_from_slice(&2u32.to_be_bytes());
    cmap.extend_from_slice(&65u32.to_be_bytes());
    cmap.extend_from_slice(&65u32.to_be_bytes());
    cmap.extend_from_slice(&1u32.to_be_bytes());
    cmap.extend_from_slice(&86u32.to_be_bytes());
    cmap.extend_from_slice(&86u32.to_be_bytes());
    cmap.extend_from_slice(&2u32.to_be_bytes());

    let mut glyf1 = Vec::new();
    glyf1.extend_from_slice(&1i16.to_be_bytes());
    glyf1.extend_from_slice(&30i16.to_be_bytes());
    glyf1.extend_from_slice(&0i16.to_be_bytes());
    glyf1.extend_from_slice(&570i16.to_be_bytes());
    glyf1.extend_from_slice(&700i16.to_be_bytes());
    glyf1.extend_from_slice(&2u16.to_be_bytes());
    glyf1.extend_from_slice(&0u16.to_be_bytes());
    glyf1.extend_from_slice(&[0x01, 0x01, 0x01]);
    for &dx in &[30i16, 270i16, 270i16] {
        glyf1.extend_from_slice(&dx.to_be_bytes());
    }
    for &dy in &[0i16, 700i16, -700i16] {
        glyf1.extend_from_slice(&dy.to_be_bytes());
    }
    while glyf1.len() % 4 != 0 {
        glyf1.push(0);
    }
    let glyf2 = glyf1.clone();
    let mut glyf = Vec::new();
    let off1 = 0u32;
    glyf.extend_from_slice(&glyf1);
    let off2 = glyf.len() as u32;
    glyf.extend_from_slice(&glyf2);
    let off3 = glyf.len() as u32;

    let mut loca = Vec::new();
    for o in [0u32, off1, off2, off3] {
        loca.extend_from_slice(&o.to_be_bytes());
    }

    let mut kern = Vec::new();
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&1u16.to_be_bytes());
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&20u16.to_be_bytes());
    kern.extend_from_slice(&1u16.to_be_bytes());
    kern.extend_from_slice(&1u16.to_be_bytes());
    kern.extend_from_slice(&6u16.to_be_bytes());
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&1u16.to_be_bytes());
    kern.extend_from_slice(&2u16.to_be_bytes());
    kern.extend_from_slice(&(-80i16).to_be_bytes());

    let tables = vec![
        (SfntTag::CMAP, cmap),
        (SfntTag::GLYF, glyf),
        (SfntTag::HEAD, head),
        (SfntTag::HHEA, hhea),
        (SfntTag::HMTX, hmtx),
        (SfntTag::KERN, kern),
        (SfntTag::LOCA, loca),
        (SfntTag::MAXP, maxp),
    ];
    assemble_sfnt_binary(tables, false)
}

#[test]
fn sfnt_assembly_parsing_and_table_bitmask_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let raw = build_synthetic_sfnt_with_kern();
    let dir = SfntDirectory::parse_at(&raw, 0, &budget).unwrap();
    assert_eq!(dir.flavor, SfntFlavor::TrueType);
    assert!(dir.table_mask.has(SfntTag::HEAD));
    assert!(dir.table_mask.has(SfntTag::CMAP));
    assert!(dir.table_mask.has(SfntTag::GLYF));
    assert!(dir.table_mask.has(SfntTag::KERN));
    assert!(!dir.table_mask.has(SfntTag::CFF));

    let head_bytes = dir.table_slice(&raw, SfntTag::HEAD).unwrap();
    assert!(compute_sfnt_table_checksum(head_bytes, true) != 0);
}

#[test]
fn synthetic_font_face_decodes_metrics_kerning_and_scaled_outlines() {
    let budget = SecurityBudget::strict_default();
    let raw = build_synthetic_sfnt_with_kern();
    let face = FontFace::from_arc(Arc::new(raw), 0, &budget).unwrap();
    assert_eq!(face.glyph_id('A'), 1);
    assert_eq!(face.glyph_id('V'), 2);
    assert_eq!(face.glyph_id('Z'), 0);

    let adv_a = face.glyph_advance_q26(1, Q26Pt::from_pt_f32(12.0));
    let adv_v = face.glyph_advance_q26(2, Q26Pt::from_pt_f32(12.0));
    assert!(adv_v.0 > adv_a.0);
    assert_eq!(face.pair_kerning_units(1, 2), -80);

    let outline = face
        .extract_scaled_outline(
            1,
            Q26Pt::from_pt_f32(14.0),
            PointQ26::new(Q26Pt::ZERO, Q26Pt::ZERO),
            false,
        )
        .unwrap();
    assert!(!outline.commands.is_empty());
    let d = outline.to_svg_path_d(96);
    assert!(d.contains('M'));
}

#[test]
fn binary_cursor_and_big_endian_readers_check_bounds_fail_closed() {
    let data = [0x12u8, 0x34, 0x56, 0x78, 0x9A, 0xBC];
    assert_eq!(be_u16_at(&data, 0), Some(0x1234));
    assert_eq!(be_u24_at(&data, 0), Some(0x123456));
    assert_eq!(be_u32_at(&data, 0), Some(0x1234_5678));
    assert_eq!(be_u32_at(&data, 4), None);
    assert_eq!(be_i16_at(&[0xFF, 0xFE], 0), Some(-2));
    assert_eq!(be_i32_at(&[0xFF, 0xFF, 0xFF, 0xFC], 0), Some(-4));

    let mut cur = BinaryCursor::new(&data);
    assert_eq!(cur.read_u16().unwrap(), 0x1234);
    assert_eq!(cur.read_u32().unwrap(), 0x5678_9ABC);
    assert!(cur.read_u16().is_none());
}

#[test]
fn canonical_font_key_normalizes_case_spaces_and_punctuation() {
    assert_eq!(canonical_font_key("Helvetica Neue"), "helveticaneue");
    assert_eq!(
        canonical_font_key("Apple-SD_Gothic Neo"),
        "applesdgothicneo"
    );
    assert_eq!(canonical_font_key("  Times New Roman  "), "timesnewroman");
}

#[test]
fn font_registry_injects_faces_and_resolves_families_and_fallback() {
    let budget = SecurityBudget::strict_default();
    let mut reg = FontRegistry::new();
    let raw = build_synthetic_sfnt_with_kern();
    let fid = reg.register_font_bytes(raw, 0, &budget).unwrap();
    assert!(reg.face(fid).is_some());
    assert!(reg.resolve_char_fallback(fid, 'A').is_some());

    let sys = FontRegistry::shared_system_defaults();
    if sys.face(0).is_some() {
        assert!(sys.resolve_char_fallback(0, 'A').is_some());
        if cfg!(target_os = "macos") {
            assert!(sys.resolve_char_fallback(0, '한').is_some());
        }
    }
}

#[test]
fn corrupt_sfnt_and_ttc_headers_fail_closed() {
    let budget = SecurityBudget::strict_default();
    assert!(SfntDirectory::parse_at(b"tiny", 0, &budget).is_err());
    assert!(SfntDirectory::parse_at(&[0u8; 64], 0, &budget).is_err());
    assert!(TtcDirectory::parse(b"not_ttc", &budget).is_err());
    assert!(FontFace::from_arc(Arc::new(b"bad font bytes".to_vec()), 0, &budget).is_err());
}
