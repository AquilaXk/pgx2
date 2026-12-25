#![forbid(unsafe_code)]

//! Table-level parsing, bitmask, outline, kerning, and variable-font boundary tests for `pgx2-font`.

use pgx2_contracts::{PointQ26, Q26Pt, SecurityBudget};
use pgx2_font::*;

#[test]
fn sfnt_tag_and_table_bitmask64_track_standard_tables() {
    let mut mask = FontTableBitmask64(0);
    assert!(!mask.has(SfntTag::GSUB));
    mask.insert(SfntTag::GSUB);
    mask.insert(SfntTag::GPOS);
    mask.insert(SfntTag::GDEF);
    mask.insert(SfntTag::COLR);
    mask.insert(SfntTag::CPAL);
    assert!(mask.has(SfntTag::GSUB));
    assert!(mask.has(SfntTag::GPOS));
    assert!(mask.has(SfntTag::GDEF));
    assert!(mask.has(SfntTag::COLR));
    assert!(mask.has(SfntTag::CPAL));
    assert!(!mask.has(SfntTag::SBIX));
    assert_eq!(SfntTag::from_bytes(*b"head"), SfntTag::HEAD);
    assert_eq!(SfntTag::HEAD.to_bytes(), *b"head");
}

#[test]
fn unicode_range_mask128_tracks_latin_hangul_and_cjk_ranges() {
    let m = UnicodeRangeMask128::from_os2_words(1 << 0, (1 << 24) | (1 << 27), 0, 0);
    assert!(m.has_bit(0));
    assert!(m.has_bit(56));
    assert!(m.has_bit(59));
    assert!(!m.has_bit(120));
}

#[test]
fn design_glyph_outline_and_scaled_outline_svg_emission() {
    let mut design = DesignGlyphOutline::empty(1);
    design.commands = vec![
        DesignOutlineCmd::MoveTo(DesignPoint { x: 0, y: 0 }),
        DesignOutlineCmd::LineTo(DesignPoint { x: 500, y: 0 }),
        DesignOutlineCmd::QuadTo(
            DesignPoint { x: 600, y: 350 },
            DesignPoint { x: 500, y: 700 },
        ),
        DesignOutlineCmd::CubicTo(
            DesignPoint { x: 300, y: 750 },
            DesignPoint { x: 100, y: 750 },
            DesignPoint { x: 0, y: 700 },
        ),
        DesignOutlineCmd::Close,
    ];
    design.recompute_control_bounds();
    assert!(!design.is_empty());
    let scaled = design.scale_to_page_q26(
        1000,
        Q26Pt::from_pt_f32(12.0),
        PointQ26::new(Q26Pt::ZERO, Q26Pt::ZERO),
        0,
    );
    assert_eq!(scaled.commands.len(), 5);
    let d = scaled.to_svg_path_d(96);
    assert!(d.contains('M'));
    assert!(d.contains('L'));
    assert!(d.contains('Q'));
    assert!(d.contains('C'));
    assert!(d.contains('Z'));
    let polys = scaled.flatten_polyline(16);
    assert!(!polys.is_empty());
    let ink = scaled.tight_ink_bounds(16);
    assert!(ink.width().0 > 0);
}

#[test]
fn cmap_format12_parsing_resolves_bmp_and_astral_codepoints() {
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
    cmap.extend_from_slice(&0x0041u32.to_be_bytes());
    cmap.extend_from_slice(&0x005Au32.to_be_bytes());
    cmap.extend_from_slice(&10u32.to_be_bytes());
    cmap.extend_from_slice(&0x1F600u32.to_be_bytes());
    cmap.extend_from_slice(&0x1F605u32.to_be_bytes());
    cmap.extend_from_slice(&100u32.to_be_bytes());

    let gm = GlyphMap::parse(&cmap).unwrap();
    assert!(gm.has_format12());
    assert_eq!(gm.lookup('A'), 10);
    assert_eq!(gm.lookup('Z'), 35);
    assert_eq!(gm.lookup('😀'), 100);
    assert_eq!(gm.lookup('😄'), 104);
    assert_eq!(gm.lookup('a'), 0);
    assert_eq!(gm.lookup_unindexed_slow('A'), 10);
}

#[test]
fn loca_table_short_and_long_formats_decode_glyph_offsets() {
    let short_raw: [u8; 8] = [0, 0, 0, 10, 0, 25, 0, 40];
    let short = LocaTable::parse(&short_raw, 0, 3).unwrap();
    assert_eq!(short.glyph_range(0), Some((0, 20)));
    assert_eq!(short.glyph_range(1), Some((20, 50)));
    assert_eq!(short.glyph_range(2), Some((50, 80)));
    assert_eq!(short.glyph_range(3), None);

    let mut long_raw = Vec::new();
    for v in [0u32, 32, 96, 160] {
        long_raw.extend_from_slice(&v.to_be_bytes());
    }
    let long = LocaTable::parse(&long_raw, 1, 3).unwrap();
    assert_eq!(long.glyph_range(0), Some((0, 32)));
    assert_eq!(long.glyph_range(2), Some((96, 160)));
}

#[test]
fn kern_table_format0_binary_search_and_variable_table_fail_closed_parsing() {
    let mut kern = Vec::new();
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&1u16.to_be_bytes());
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&26u16.to_be_bytes());
    kern.extend_from_slice(&1u16.to_be_bytes());
    kern.extend_from_slice(&2u16.to_be_bytes());
    kern.extend_from_slice(&12u16.to_be_bytes());
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&0u16.to_be_bytes());
    kern.extend_from_slice(&1u16.to_be_bytes());
    kern.extend_from_slice(&2u16.to_be_bytes());
    kern.extend_from_slice(&(-50i16).to_be_bytes());
    kern.extend_from_slice(&3u16.to_be_bytes());
    kern.extend_from_slice(&4u16.to_be_bytes());
    kern.extend_from_slice(&(-120i16).to_be_bytes());

    let kt = KernTable::parse(&kern).unwrap();
    assert_eq!(kt.horizontal_kerning(1, 2), -50);
    assert_eq!(kt.horizontal_kerning(3, 4), -120);
    assert_eq!(kt.horizontal_kerning(2, 1), 0);

    assert!(FvarTable::parse(&[]).is_err());
    assert!(AvarTable::parse(&[]).is_err());
    assert!(HvarTable::parse(&[]).is_err());
    assert!(GvarTable::parse(&[]).is_err());
    assert!(ColrTable::parse(&[]).is_err());
    assert!(CpalTable::parse(&[]).is_err());
    assert!(SbixTable::parse(&[]).is_err());
    assert!(MorxTable::parse(&[], 3).is_ok());
    let _ = SecurityBudget::strict_default();
}

#[test]
fn system_font_registry_resolves_cjk_latin_and_symbol_scripts() {
    let reg = FontRegistry::shared_system_defaults();
    if reg.face(0).is_some() {
        for ch in ['A', 'z', '0', 'α', '→'] {
            assert!(
                reg.resolve_char_fallback(0, ch).is_some(),
                "expected fallback for {:?}",
                ch
            );
        }
        if cfg!(target_os = "macos") {
            for ch in ['한', '글', '日'] {
                assert!(
                    reg.resolve_char_fallback(0, ch).is_some(),
                    "expected fallback for {:?}",
                    ch
                );
            }
        }
    }
    assert_eq!(
        FallbackScriptGroup::classify_char('한'),
        FallbackScriptGroup::KoreanHangul
    );
    assert_eq!(
        FallbackScriptGroup::classify_char('A'),
        FallbackScriptGroup::Latin
    );
}
