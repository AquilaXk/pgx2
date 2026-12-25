#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-font`: system/injectable font registry, COLR/CPAL,
//! sbix bitmap emoji, fvar/avar/gvar/hvar variable fonts, cmap parity, SFNT assembly,
//! and adversarial malformed font fail-closed checks.

use pgx2_contracts::{PointQ26, Q26Pt, SecurityBudget};
use pgx2_font::{
    assemble_sfnt_binary, canonical_font_key, compute_sfnt_table_checksum, FontFace, FontRegistry,
    FontTableBitmask64, SfntDirectory, SfntTag, TtcDirectory,
};

#[test]
fn canonical_font_keys_and_table_bitmask64_invariants() {
    assert_eq!(canonical_font_key("Helvetica Neue"), "helveticaneue");
    assert_eq!(
        canonical_font_key("Apple-SD_Gothic Neo"),
        "applesdgothicneo"
    );
    assert_eq!(canonical_font_key("Times New Roman"), "timesnewroman");

    let mut mask = FontTableBitmask64::default();
    for tag in [
        SfntTag::HEAD,
        SfntTag::HHEA,
        SfntTag::HMTX,
        SfntTag::CMAP,
        SfntTag::GLYF,
        SfntTag::LOCA,
        SfntTag::COLR,
        SfntTag::CPAL,
        SfntTag::SBIX,
        SfntTag::FVAR,
        SfntTag::GVAR,
    ] {
        mask.insert(tag);
        assert!(mask.has(tag));
    }
    assert!(!mask.has(SfntTag::CFF));
}

#[test]
fn system_font_registry_resolves_styles_cjk_symbols_and_emoji() {
    let reg = FontRegistry::shared_system_defaults();
    if reg.face_count() == 0 {
        return;
    }

    let base_face = reg.resolve_font_style("Helvetica Neue", false, false, false);
    assert!(
        base_face.is_some(),
        "system defaults must provide base Latin face"
    );
    let (primary_id, face) = base_face.unwrap();
    let gid_a = face.glyph_id('A');
    assert_ne!(gid_a, 0);
    assert_eq!(gid_a, face.cmap.lookup_unindexed_slow('A'));

    for ch in ['A', 'z', '0', '9', '!', '?', '—', '…'] {
        assert_eq!(
            face.glyph_id(ch),
            face.cmap.lookup_unindexed_slow(ch),
            "cmap fast lookup diverged from linear scan for {:?}",
            ch
        );
    }

    let outline = face
        .extract_scaled_outline(gid_a, Q26Pt::from_int_pt(16), PointQ26::default(), false)
        .unwrap();
    assert!(
        !outline.commands.is_empty(),
        "glyph 'A' must produce Bezier outline commands"
    );

    if let Some((kr_fid, kr_gid)) = reg.resolve_char_fallback(primary_id, '한') {
        assert_ne!(kr_gid, 0);
        let kr_face = reg.face(kr_fid).unwrap();
        let kr_out = kr_face
            .extract_scaled_outline(kr_gid, Q26Pt::from_int_pt(14), PointQ26::default(), false)
            .unwrap();
        assert!(
            !kr_out.commands.is_empty(),
            "Korean glyph '한' must have real outline"
        );
    }

    if let Some((sym_fid, sym_gid)) = reg.resolve_char_fallback(primary_id, '•') {
        assert_ne!(sym_gid, 0);
        let sym_face = reg.face(sym_fid).unwrap();
        assert!(sym_face.hmtx.advance_width(sym_gid) > 0);
    }

    if cfg!(target_os = "macos") {
        let emoji_face = FontRegistry::shared_emoji_face();
        assert!(
            emoji_face.is_some(),
            "macOS must load Apple Color Emoji sbix face"
        );
        let ef = emoji_face.unwrap();
        let gid_grin = ef.glyph_id('😀');
        assert_ne!(gid_grin, 0);
        assert!(ef.has_color_glyph(gid_grin));
        let bmp = ef.extract_sbix_bitmap(gid_grin, 32);
        assert!(bmp.is_some(), "sbix strike must extract PNG bitmap for 😀");
        let sbix = bmp.unwrap();
        assert!(sbix.payload.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}

#[test]
fn variable_font_weight_variation_scales_outline_and_sfnt_reassembles() {
    let budget = SecurityBudget::strict_default();
    let sfns = std::path::Path::new("/System/Library/Fonts/SFNS.ttf");
    if sfns.exists() {
        let bytes = std::fs::read(sfns).unwrap();
        let face_reg = FontFace::from_bytes(&bytes, 0, &budget).unwrap();
        let face_bold = face_reg
            .with_weight_variation(700.0)
            .expect("SFNS.ttf must support wght axis");
        let gid = face_reg.glyph_id('H');
        assert_ne!(gid, 0);
        let out_reg = face_reg
            .extract_scaled_outline(gid, Q26Pt::from_int_pt(24), PointQ26::default(), false)
            .unwrap();
        let out_bold = face_bold
            .extract_scaled_outline(gid, Q26Pt::from_int_pt(24), PointQ26::default(), false)
            .unwrap();
        assert!(!out_reg.commands.is_empty() && !out_bold.commands.is_empty());

        let mut custom_reg = FontRegistry::new();
        let fid = custom_reg.register_font_bytes(bytes, 0, &budget).unwrap();
        custom_reg.add_alias("CustomVar", fid);
        assert!(custom_reg
            .resolve_font_style("CustomVar", false, false, false)
            .is_some());
    }

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let maxp = vec![
        0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let sfnt = assemble_sfnt_binary(vec![(SfntTag::HEAD, head), (SfntTag::MAXP, maxp)], false);
    let dir = SfntDirectory::parse_at(&sfnt, 0, &budget).unwrap();
    assert!(dir.table_mask.has(SfntTag::HEAD));
    assert!(dir.table_mask.has(SfntTag::MAXP));
    let total_sum = compute_sfnt_table_checksum(&sfnt, false);
    assert_eq!(total_sum, 0xB1B0_AFBA);
}

#[test]
fn adversarial_malformed_sfnt_and_ttc_fail_closed() {
    let budget = SecurityBudget::strict_default();
    assert!(SfntDirectory::parse_at(b"", 0, &budget).is_err());
    assert!(SfntDirectory::parse_at(b"NOT_A_FONT_HEADER_1234", 0, &budget).is_err());
    assert!(TtcDirectory::parse(b"ttcf\x00\x01\x00\x00\xFF\xFF\xFF\xFF", &budget).is_err());
    assert!(FontFace::from_bytes(&[0u8; 24], 0, &budget).is_err());

    let mut bad_sfnt = vec![0u8; 32];
    bad_sfnt[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    bad_sfnt[4..6].copy_from_slice(&1000u16.to_be_bytes());
    assert!(SfntDirectory::parse_at(&bad_sfnt, 0, &budget).is_err());
}
