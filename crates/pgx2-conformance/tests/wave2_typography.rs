#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::{
    analyze_line_break_opportunities, compose_hangul_nfd_preserving_utf16,
    find_word_hyphenation_points, justify_shaped_line_multi_priority, solve_knuth_plass_breaks,
    BidiParagraph, BreakKind, CjkLineWrapPolicy, DiagnosticStage, FpPt, OutlineCommand,
    PhysicalScanStrategy, PointQ26, Q26Pt, ShapedGlyph, TrakTable, UvsLookup,
};
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use pgx2_font::compute_sfnt_table_checksum;

fn push_be_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_be_i16(buf: &mut Vec<u8>, v: i16) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_be_u24(buf: &mut Vec<u8>, v: u32) {
    buf.push(((v >> 16) & 0xFF) as u8);
    buf.push(((v >> 8) & 0xFF) as u8);
    buf.push((v & 0xFF) as u8);
}

fn push_be_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_be_i32(buf: &mut Vec<u8>, v: i32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn build_minimal_sfnt_core_tables(
    num_glyphs: u16,
    advances: &[(u16, i16)],
    cmap_mappings: &[(u32, u32, u32)],
    extra_tables: Vec<(SfntTag, Vec<u8>)>,
    is_cff: bool,
) -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[36..38].copy_from_slice(&0i16.to_be_bytes());
    head[38..40].copy_from_slice(&(-220i16).to_be_bytes());
    head[40..42].copy_from_slice(&950i16.to_be_bytes());
    head[42..44].copy_from_slice(&820i16.to_be_bytes());
    head[50..52].copy_from_slice(&1i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&820i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-180i16).to_be_bytes());
    hhea[8..10].copy_from_slice(&60i16.to_be_bytes());
    hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&(advances.len() as u16).to_be_bytes());

    let mut maxp = vec![0u8; if is_cff { 6 } else { 32 }];
    let maxp_ver: u32 = if is_cff { 0x0000_5000 } else { 0x0001_0000 };
    maxp[0..4].copy_from_slice(&maxp_ver.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut hmtx = Vec::with_capacity(advances.len() * 4);
    for &(adv, lsb) in advances {
        push_be_u16(&mut hmtx, adv);
        push_be_i16(&mut hmtx, lsb);
    }

    let mut cmap = Vec::new();
    push_be_u16(&mut cmap, 0);
    push_be_u16(&mut cmap, 1);
    push_be_u16(&mut cmap, 3);
    push_be_u16(&mut cmap, 10);
    push_be_u32(&mut cmap, 12);
    push_be_u16(&mut cmap, 12);
    push_be_u16(&mut cmap, 0);
    push_be_u32(&mut cmap, (16 + cmap_mappings.len() * 12) as u32);
    push_be_u32(&mut cmap, 0);
    push_be_u32(&mut cmap, cmap_mappings.len() as u32);
    for &(s, e, g) in cmap_mappings {
        push_be_u32(&mut cmap, s);
        push_be_u32(&mut cmap, e);
        push_be_u32(&mut cmap, g);
    }

    let mut tables = vec![
        (SfntTag::HEAD, head),
        (SfntTag::HHEA, hhea),
        (SfntTag::MAXP, maxp),
        (SfntTag::HMTX, hmtx),
    ];
    if !extra_tables.iter().any(|(t, _)| *t == SfntTag::CMAP) {
        tables.push((SfntTag::CMAP, cmap));
    }
    if !is_cff && !extra_tables.iter().any(|(t, _)| *t == SfntTag::GLYF) {
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        push_be_u32(&mut loca, 0);
        for gid in 0..num_glyphs {
            if gid > 0 {
                push_be_i16(&mut glyf, 1);
                push_be_i16(&mut glyf, 30);
                push_be_i16(&mut glyf, 0);
                push_be_i16(&mut glyf, 530);
                push_be_i16(&mut glyf, 700);
                push_be_u16(&mut glyf, 2);
                push_be_u16(&mut glyf, 0);
                glyf.extend_from_slice(&[0x01, 0x01, 0x01]);
                push_be_i16(&mut glyf, 30);
                push_be_i16(&mut glyf, 250);
                push_be_i16(&mut glyf, 250);
                push_be_i16(&mut glyf, 0);
                push_be_i16(&mut glyf, 700);
                push_be_i16(&mut glyf, -700);
                while glyf.len() % 4 != 0 {
                    glyf.push(0);
                }
            }
            push_be_u32(&mut loca, glyf.len() as u32);
        }
        tables.push((SfntTag::GLYF, glyf));
        tables.push((SfntTag::LOCA, loca));
    }
    tables.extend(extra_tables);
    pgx2::assemble_sfnt_binary(tables, is_cff)
}

fn build_single_feature_otl_table(
    feature_tag: [u8; 4],
    lookups: Vec<(u16, u16, Vec<u8>)>,
) -> Vec<u8> {
    let mut script_list = Vec::new();
    push_be_u16(&mut script_list, 1);
    script_list.extend_from_slice(b"DFLT");
    push_be_u16(&mut script_list, 8);
    push_be_u16(&mut script_list, 4);
    push_be_u16(&mut script_list, 0);
    push_be_u16(&mut script_list, 0);
    push_be_u16(&mut script_list, 0xFFFF);
    push_be_u16(&mut script_list, 1);
    push_be_u16(&mut script_list, 0);

    let mut feature_list = Vec::new();
    push_be_u16(&mut feature_list, 1);
    feature_list.extend_from_slice(&feature_tag);
    push_be_u16(&mut feature_list, 8);
    push_be_u16(&mut feature_list, 0);
    push_be_u16(&mut feature_list, lookups.len() as u16);
    for i in 0..lookups.len() {
        push_be_u16(&mut feature_list, i as u16);
    }

    let mut lookup_list = Vec::new();
    push_be_u16(&mut lookup_list, lookups.len() as u16);
    let offsets_pos = lookup_list.len();
    lookup_list.resize(offsets_pos + lookups.len() * 2, 0);
    for (i, (l_type, l_flags, subtable)) in lookups.into_iter().enumerate() {
        let rel = lookup_list.len() as u16;
        lookup_list[offsets_pos + i * 2..offsets_pos + i * 2 + 2]
            .copy_from_slice(&rel.to_be_bytes());
        push_be_u16(&mut lookup_list, l_type);
        push_be_u16(&mut lookup_list, l_flags);
        push_be_u16(&mut lookup_list, 1);
        push_be_u16(&mut lookup_list, 8);
        lookup_list.extend_from_slice(&subtable);
    }

    let mut otl = Vec::new();
    push_be_u16(&mut otl, 1);
    push_be_u16(&mut otl, 0);
    let sc_off = 10u16;
    let ft_off = sc_off + (script_list.len() as u16);
    let lk_off = ft_off + (feature_list.len() as u16);
    push_be_u16(&mut otl, sc_off);
    push_be_u16(&mut otl, ft_off);
    push_be_u16(&mut otl, lk_off);
    otl.extend_from_slice(&script_list);
    otl.extend_from_slice(&feature_list);
    otl.extend_from_slice(&lookup_list);
    otl
}

#[test]
fn suite_38_sfnt_directory_table_bitmask64_checksums_and_diagnostics() {
    let sfnt = build_minimal_sfnt_core_tables(
        4,
        &[(500, 0), (600, 30), (640, 30), (700, 40)],
        &[(0x41, 0x43, 1)],
        Vec::new(),
        false,
    );
    assert_eq!(compute_sfnt_table_checksum(&sfnt, false), 0xB1B0_AFBA);

    let budget = SecurityBudget::strict_default();
    let face = FontFace::from_bytes(&sfnt, 0, &budget).unwrap();
    assert!(face.table_mask().has_truetype_outlines());
    assert!(!face.table_mask().has_cff_outlines());
    assert!(!face.table_mask().has_opentype_layout());
    for tag in [
        SfntTag::HEAD,
        SfntTag::HHEA,
        SfntTag::MAXP,
        SfntTag::HMTX,
        SfntTag::CMAP,
        SfntTag::GLYF,
    ] {
        assert_eq!(face.verify_table_checksum(tag), Some(true));
    }

    let bad_magic = FontFace::from_bytes(b"NOPE0123456789012345", 0, &budget).unwrap_err();
    let diag1 = Pgx2Diagnostic::from(bad_magic);
    assert_eq!(diag1.code, "PGX2-E601");
    assert_eq!(diag1.stage, DiagnosticStage::Font);

    let oob_face = FontFace::from_bytes(&sfnt, 3, &budget).unwrap_err();
    assert_eq!(Pgx2Diagnostic::from(oob_face).code, "PGX2-E602");
}

#[test]
fn suite_39_cmap_ascii_lut_bmp_page_bitmap_and_format14_uvs_selectors() {
    let mut fmt4 = Vec::new();
    push_be_u16(&mut fmt4, 4);
    push_be_u16(&mut fmt4, 32);
    push_be_u16(&mut fmt4, 0);
    push_be_u16(&mut fmt4, 4);
    push_be_u16(&mut fmt4, 4);
    push_be_u16(&mut fmt4, 1);
    push_be_u16(&mut fmt4, 0);
    push_be_u16(&mut fmt4, 0xAC01);
    push_be_u16(&mut fmt4, 0xFFFF);
    push_be_u16(&mut fmt4, 0);
    push_be_u16(&mut fmt4, 0xAC00);
    push_be_u16(&mut fmt4, 0xFFFF);
    push_be_i16(&mut fmt4, (2i32 - 0xAC00i32) as i16);
    push_be_i16(&mut fmt4, 1);
    push_be_u16(&mut fmt4, 0);
    push_be_u16(&mut fmt4, 0);

    let mut fmt12 = Vec::new();
    push_be_u16(&mut fmt12, 12);
    push_be_u16(&mut fmt12, 0);
    push_be_u32(&mut fmt12, 40);
    push_be_u32(&mut fmt12, 0);
    push_be_u32(&mut fmt12, 2);
    push_be_u32(&mut fmt12, 0x0041);
    push_be_u32(&mut fmt12, 0x0041);
    push_be_u32(&mut fmt12, 1);
    push_be_u32(&mut fmt12, 0x1F680);
    push_be_u32(&mut fmt12, 0x1F680);
    push_be_u32(&mut fmt12, 4);

    let mut fmt14 = Vec::new();
    push_be_u16(&mut fmt14, 14);
    push_be_u32(&mut fmt14, 38);
    push_be_u32(&mut fmt14, 1);
    push_be_u24(&mut fmt14, 0xFE0F);
    push_be_u32(&mut fmt14, 21);
    push_be_u32(&mut fmt14, 29);
    push_be_u32(&mut fmt14, 1);
    push_be_u24(&mut fmt14, 0x1F680);
    fmt14.push(0);
    push_be_u32(&mut fmt14, 1);
    push_be_u24(&mut fmt14, 0x0041);
    push_be_u16(&mut fmt14, 5);

    let mut cmap = Vec::new();
    push_be_u16(&mut cmap, 0);
    push_be_u16(&mut cmap, 3);
    let off4 = 28u32;
    let off12 = off4 + (fmt4.len() as u32);
    let off14 = off12 + (fmt12.len() as u32);
    push_be_u16(&mut cmap, 3);
    push_be_u16(&mut cmap, 1);
    push_be_u32(&mut cmap, off4);
    push_be_u16(&mut cmap, 3);
    push_be_u16(&mut cmap, 10);
    push_be_u32(&mut cmap, off12);
    push_be_u16(&mut cmap, 0);
    push_be_u16(&mut cmap, 5);
    push_be_u32(&mut cmap, off14);
    cmap.extend_from_slice(&fmt4);
    cmap.extend_from_slice(&fmt12);
    cmap.extend_from_slice(&fmt14);

    let sfnt = build_minimal_sfnt_core_tables(
        6,
        &[
            (500, 0),
            (600, 20),
            (920, 40),
            (920, 40),
            (1000, 0),
            (750, 10),
        ],
        &[],
        vec![(SfntTag::CMAP, cmap)],
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    assert_eq!(face.glyph_id('A'), 1);
    assert_eq!(face.glyph_id('가'), 2);
    assert_eq!(face.glyph_id('각'), 3);
    assert_eq!(face.glyph_id('🚀'), 4);
    assert_eq!(face.glyph_id('Ω'), 0);
    assert_eq!(
        face.glyph_id_with_variation('🚀', '\u{FE0F}'),
        UvsLookup::DefaultBaseGlyph
    );
    assert_eq!(
        face.glyph_id_with_variation('A', '\u{FE0F}'),
        UvsLookup::VariantGlyph(5)
    );
    assert_eq!(face.cmap.resolve_with_optional_vs('A', Some('\u{FE0F}')), 5);
}

#[test]
fn suite_40_truetype_compound_f2dot14_and_gvar_iup_outline_interpolation() {
    let mut glyf1 = Vec::new();
    push_be_i16(&mut glyf1, 1);
    push_be_i16(&mut glyf1, 0);
    push_be_i16(&mut glyf1, 0);
    push_be_i16(&mut glyf1, 600);
    push_be_i16(&mut glyf1, 700);
    push_be_u16(&mut glyf1, 2);
    push_be_u16(&mut glyf1, 0);
    glyf1.extend_from_slice(&[0x01, 0x01, 0x01]);
    for &dx in &[100i16, 200i16, 300i16] {
        push_be_i16(&mut glyf1, dx);
    }
    for &dy in &[0i16, 700i16, -700i16] {
        push_be_i16(&mut glyf1, dy);
    }
    while glyf1.len() % 4 != 0 {
        glyf1.push(0);
    }

    let mut glyf2 = Vec::new();
    push_be_i16(&mut glyf2, -1);
    push_be_i16(&mut glyf2, 0);
    push_be_i16(&mut glyf2, 0);
    push_be_i16(&mut glyf2, 900);
    push_be_i16(&mut glyf2, 700);
    push_be_u16(&mut glyf2, 0x000B);
    push_be_u16(&mut glyf2, 1);
    push_be_i16(&mut glyf2, 200);
    push_be_i16(&mut glyf2, 50);
    push_be_i16(&mut glyf2, 8_192);
    while glyf2.len() % 4 != 0 {
        glyf2.push(0);
    }

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    push_be_u32(&mut loca, 0);
    push_be_u32(&mut loca, 0);
    glyf.extend_from_slice(&glyf1);
    push_be_u32(&mut loca, glyf.len() as u32);
    glyf.extend_from_slice(&glyf2);
    push_be_u32(&mut loca, glyf.len() as u32);

    let mut fvar = Vec::new();
    push_be_u16(&mut fvar, 1);
    push_be_u16(&mut fvar, 0);
    push_be_u16(&mut fvar, 16);
    push_be_u16(&mut fvar, 2);
    push_be_u16(&mut fvar, 1);
    push_be_u16(&mut fvar, 20);
    push_be_u16(&mut fvar, 0);
    push_be_u16(&mut fvar, 24);
    fvar.extend_from_slice(b"wght");
    push_be_u32(&mut fvar, 100u32 << 16);
    push_be_u32(&mut fvar, 400u32 << 16);
    push_be_u32(&mut fvar, 900u32 << 16);
    push_be_u16(&mut fvar, 0);
    push_be_u16(&mut fvar, 256);

    let mut hvar = Vec::new();
    push_be_u16(&mut hvar, 1);
    push_be_u16(&mut hvar, 0);
    push_be_u32(&mut hvar, 20);
    push_be_u32(&mut hvar, 0);
    push_be_u32(&mut hvar, 0);
    push_be_u32(&mut hvar, 0);
    push_be_u16(&mut hvar, 1);
    push_be_u32(&mut hvar, 12);
    push_be_u16(&mut hvar, 1);
    push_be_u32(&mut hvar, 22);
    push_be_u16(&mut hvar, 1);
    push_be_u16(&mut hvar, 1);
    push_be_i16(&mut hvar, 0);
    push_be_i16(&mut hvar, 16_384);
    push_be_i16(&mut hvar, 16_384);
    push_be_u16(&mut hvar, 3);
    push_be_u16(&mut hvar, 1);
    push_be_u16(&mut hvar, 1);
    push_be_u16(&mut hvar, 0);
    push_be_i16(&mut hvar, 0);
    push_be_i16(&mut hvar, 140);
    push_be_i16(&mut hvar, 80);

    let mut g1_var = Vec::new();
    push_be_u16(&mut g1_var, 1);
    push_be_u16(&mut g1_var, 10);
    push_be_u16(&mut g1_var, 8);
    push_be_u16(&mut g1_var, 0xA000);
    push_be_i16(&mut g1_var, 16_384);
    g1_var.extend_from_slice(&[2, 1, 0, 2, 1, 0, 120, 0x81]);

    let mut gvar = Vec::new();
    push_be_u16(&mut gvar, 1);
    push_be_u16(&mut gvar, 0);
    push_be_u16(&mut gvar, 1);
    push_be_u16(&mut gvar, 0);
    push_be_u32(&mut gvar, 36);
    push_be_u16(&mut gvar, 3);
    push_be_u16(&mut gvar, 1);
    push_be_u32(&mut gvar, 36);
    push_be_u32(&mut gvar, 0);
    push_be_u32(&mut gvar, 0);
    push_be_u32(&mut gvar, g1_var.len() as u32);
    push_be_u32(&mut gvar, g1_var.len() as u32);
    gvar.extend_from_slice(&g1_var);

    let sfnt = build_minimal_sfnt_core_tables(
        3,
        &[(500, 0), (600, 0), (800, 0)],
        &[(0x41, 0x42, 1)],
        vec![
            (SfntTag::GLYF, glyf),
            (SfntTag::LOCA, loca),
            (SfntTag::FVAR, fvar),
            (SfntTag::HVAR, hvar),
            (SfntTag::GVAR, gvar),
        ],
        false,
    );
    let budget = SecurityBudget::strict_default();
    let base_face = FontFace::from_bytes(&sfnt, 0, &budget).unwrap();
    let bold_face = base_face.with_variation_coords(&[(SfntTag::from_bytes(*b"wght"), 900.0)]);

    assert_eq!(base_face.glyph_advance_units(1), 600);
    assert_eq!(bold_face.glyph_advance_units(1), 740);

    let d_base = base_face.extract_design_outline(1).unwrap();
    let d_bold = bold_face.extract_design_outline(1).unwrap();
    assert_eq!(d_base.max_x, 600);
    assert_eq!(d_bold.max_x, 720);

    let comp_out = base_face
        .extract_scaled_outline(2, Q26Pt::from_int_pt(12), PointQ26::default(), false)
        .unwrap();
    assert!(comp_out.is_compound);
    assert_eq!(comp_out.contour_count, 1);
}

#[test]
fn suite_41_cff_type2_charstring_vm_cubic_curves_subroutines_and_cid() {
    fn encode_cff_index(items: &[&[u8]]) -> Vec<u8> {
        let mut idx = Vec::new();
        push_be_u16(&mut idx, items.len() as u16);
        if items.is_empty() {
            return idx;
        }
        idx.push(2);
        let mut off = 1u16;
        push_be_u16(&mut idx, off);
        for it in items {
            off = off.saturating_add(it.len() as u16);
            push_be_u16(&mut idx, off);
        }
        for it in items {
            idx.extend_from_slice(it);
        }
        idx
    }

    const fn cff_int1(v: i32) -> u8 {
        (v + 139) as u8
    }

    let cs0: &[u8] = &[14];
    let subr0: &[u8] = &[cff_int1(80), 7, 11];
    let cs1: &[u8] = &[
        cff_int1(40),
        cff_int1(0),
        21,
        cff_int1(-107),
        10,
        cff_int1(40),
        cff_int1(80),
        cff_int1(40),
        cff_int1(-80),
        cff_int1(40),
        cff_int1(-80),
        8,
        14,
    ];
    let charstrings = encode_cff_index(&[cs0, cs1]);
    let local_subrs = encode_cff_index(&[subr0]);
    let mut priv_dict = vec![28, 0, 0, 19];
    let p_len = priv_dict.len() as u16;
    priv_dict[1..3].copy_from_slice(&p_len.to_be_bytes());

    let name_idx = encode_cff_index(&[b"TestCFF"]);
    let str_idx = encode_cff_index(&[]);
    let gsubr_idx = encode_cff_index(&[]);

    let hdr_prefix_len = 4 + name_idx.len();
    let top_dict_placeholder = vec![28, 0, 0, 17, 29, 0, 0, 0, 0, 29, 0, 0, 0, 0, 18];
    let top_idx_preview = encode_cff_index(&[&top_dict_placeholder]);
    let cs_offset = hdr_prefix_len + top_idx_preview.len() + str_idx.len() + gsubr_idx.len();
    let priv_offset = cs_offset + charstrings.len();

    let mut top_dict = Vec::new();
    top_dict.push(28);
    push_be_u16(&mut top_dict, cs_offset as u16);
    top_dict.push(17);
    top_dict.push(29);
    push_be_u32(&mut top_dict, priv_dict.len() as u32);
    top_dict.push(29);
    push_be_u32(&mut top_dict, priv_offset as u32);
    top_dict.push(18);
    let top_idx = encode_cff_index(&[&top_dict]);

    let mut cff = vec![1, 0, 4, 2];
    cff.extend_from_slice(&name_idx);
    cff.extend_from_slice(&top_idx);
    cff.extend_from_slice(&str_idx);
    cff.extend_from_slice(&gsubr_idx);
    assert_eq!(cff.len(), cs_offset);
    cff.extend_from_slice(&charstrings);
    assert_eq!(cff.len(), priv_offset);
    cff.extend_from_slice(&priv_dict);
    cff.extend_from_slice(&local_subrs);

    let sfnt = build_minimal_sfnt_core_tables(
        2,
        &[(500, 0), (620, 40)],
        &[(0x41, 0x41, 1)],
        vec![(SfntTag::CFF, cff)],
        true,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    assert!(face.table_mask().has_cff_outlines());
    let out = face
        .extract_scaled_outline(1, Q26Pt::from_int_pt(20), PointQ26::default(), false)
        .unwrap();
    assert_eq!(out.contour_count, 1);
    assert!(out
        .commands
        .iter()
        .any(|c| matches!(c, OutlineCommand::CubicTo(..))));
    assert!(out.to_svg_path_d(96).contains(" C"));
}

#[test]
fn suite_42_color_fonts_cpal_colr_v0_layered_svg_and_apple_sbix_dupe_strikes() {
    let mut cpal = Vec::new();
    push_be_u16(&mut cpal, 0);
    push_be_u16(&mut cpal, 2);
    push_be_u16(&mut cpal, 1);
    push_be_u16(&mut cpal, 2);
    push_be_u32(&mut cpal, 14);
    push_be_u16(&mut cpal, 0);
    cpal.extend_from_slice(&[0x20, 0x40, 0xE0, 0xFF]);
    cpal.extend_from_slice(&[0xF0, 0x80, 0x10, 0x80]);

    let mut colr = Vec::new();
    push_be_u16(&mut colr, 0);
    push_be_u16(&mut colr, 1);
    push_be_u32(&mut colr, 14);
    push_be_u32(&mut colr, 20);
    push_be_u16(&mut colr, 3);
    push_be_u16(&mut colr, 1);
    push_be_u16(&mut colr, 0);
    push_be_u16(&mut colr, 3);
    push_be_u16(&mut colr, 1);
    push_be_u16(&mut colr, 0);
    push_be_u16(&mut colr, 2);
    push_be_u16(&mut colr, 1);
    push_be_u16(&mut colr, 3);
    push_be_u16(&mut colr, 0xFFFF);

    let mut strike = Vec::new();
    push_be_u16(&mut strike, 64);
    push_be_u16(&mut strike, 144);
    let tbl_base = 4 + 5 * 4;
    let g1_data = [0, 0, 0, 0, b'p', b'n', b'g', b' ', 0x89, b'P', b'N', b'G'];
    let g2_data = [0, 0, 0, 0, b'd', b'u', b'p', b'e', 0, 1];
    push_be_u32(&mut strike, tbl_base as u32);
    push_be_u32(&mut strike, tbl_base as u32);
    push_be_u32(&mut strike, (tbl_base + g1_data.len()) as u32);
    push_be_u32(
        &mut strike,
        (tbl_base + g1_data.len() + g2_data.len()) as u32,
    );
    push_be_u32(
        &mut strike,
        (tbl_base + g1_data.len() + g2_data.len()) as u32,
    );
    strike.extend_from_slice(&g1_data);
    strike.extend_from_slice(&g2_data);

    let mut sbix = Vec::new();
    push_be_u16(&mut sbix, 1);
    push_be_u16(&mut sbix, 1);
    push_be_u32(&mut sbix, 1);
    push_be_u32(&mut sbix, 12);
    sbix.extend_from_slice(&strike);

    let sfnt = build_minimal_sfnt_core_tables(
        4,
        &[(500, 0), (800, 20), (800, 20), (800, 20)],
        &[(0x1F3A8, 0x1F3A8, 1)],
        vec![
            (SfntTag::CPAL, cpal),
            (SfntTag::COLR, colr),
            (SfntTag::SBIX, sbix),
        ],
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    assert!(face.table_mask().is_color_font());

    let layers = face
        .extract_colored_outline_layers(
            1,
            0,
            [10, 20, 30, 255],
            Q26Pt::from_int_pt(24),
            PointQ26::from_pt_f32(10.0, 30.0),
        )
        .unwrap()
        .expect("COLR v0 layers");
    assert_eq!(layers.len(), 3);
    assert_eq!(layers[0].rgba, [0xE0, 0x40, 0x20, 0xFF]);
    assert_eq!(layers[1].rgba, [0x10, 0x80, 0xF0, 0x80]);
    assert_eq!(layers[2].rgba, [10, 20, 30, 255]);
    assert!(layers[1].to_svg_path_element(96).contains("fill-opacity="));

    let sbix_raw = face.raw_table(SfntTag::SBIX).unwrap();
    let sb = face.sbix.as_ref().unwrap();
    let bm_dupe = sb
        .glyph_bitmap(sbix_raw, 4, 2, 48)
        .expect("sbix dupe bitmap");
    assert_eq!(bm_dupe.graphic_type, SfntTag::from_bytes(*b"png "));
    assert_eq!(bm_dupe.payload, &[0x89, b'P', b'N', b'G']);
}

#[test]
fn suite_43_apple_aat_dual_dialect_kern_trak_and_morx_noncontextual() {
    let mut ms_kern = Vec::new();
    push_be_u16(&mut ms_kern, 0);
    push_be_u16(&mut ms_kern, 1);
    push_be_u16(&mut ms_kern, 0);
    push_be_u16(&mut ms_kern, 20);
    push_be_u16(&mut ms_kern, 0x0001);
    push_be_u16(&mut ms_kern, 1);
    push_be_u16(&mut ms_kern, 6);
    push_be_u16(&mut ms_kern, 0);
    push_be_u16(&mut ms_kern, 0);
    push_be_u16(&mut ms_kern, 1);
    push_be_u16(&mut ms_kern, 2);
    push_be_i16(&mut ms_kern, -55);

    let mut morx = Vec::new();
    push_be_u16(&mut morx, 2);
    push_be_u16(&mut morx, 0);
    push_be_u32(&mut morx, 1);
    push_be_u32(&mut morx, 1);
    push_be_u32(&mut morx, 60);
    push_be_u32(&mut morx, 1);
    push_be_u32(&mut morx, 1);
    push_be_u16(&mut morx, 0);
    push_be_u16(&mut morx, 0);
    push_be_u32(&mut morx, 1);
    push_be_u32(&mut morx, 0xFFFF_FFFF);
    push_be_u32(&mut morx, 32);
    push_be_u32(&mut morx, 0x0000_0004);
    push_be_u32(&mut morx, 1);
    push_be_u16(&mut morx, 6);
    push_be_u16(&mut morx, 4);
    push_be_u16(&mut morx, 1);
    push_be_u16(&mut morx, 4);
    push_be_u16(&mut morx, 0);
    push_be_u16(&mut morx, 0);
    push_be_u16(&mut morx, 2);
    push_be_u16(&mut morx, 3);
    push_be_u16(&mut morx, 0xFFFF);
    push_be_u16(&mut morx, 0);

    let mut trak = Vec::new();
    push_be_u32(&mut trak, 0x0001_0000);
    push_be_u16(&mut trak, 0);
    push_be_u16(&mut trak, 12);
    push_be_u16(&mut trak, 0);
    push_be_u16(&mut trak, 0);
    push_be_u16(&mut trak, 1);
    push_be_u16(&mut trak, 2);
    push_be_u32(&mut trak, 28);
    push_be_i32(&mut trak, 0);
    push_be_u16(&mut trak, 256);
    push_be_u16(&mut trak, 36);
    push_be_i32(&mut trak, 12 << 16);
    push_be_i32(&mut trak, 24 << 16);
    push_be_i16(&mut trak, 10);
    push_be_i16(&mut trak, -20);

    let tk = TrakTable::parse(&trak).unwrap();
    assert_eq!(tk.tracking_units_for_size(Q26Pt::from_int_pt(12), 0), 10);
    assert_eq!(tk.tracking_units_for_size(Q26Pt::from_int_pt(18), 0), -5);
    assert_eq!(tk.tracking_units_for_size(Q26Pt::from_int_pt(24), 0), -20);

    let sfnt = build_minimal_sfnt_core_tables(
        4,
        &[(500, 0), (600, 20), (600, 20), (540, 20)],
        &[(0x41, 0x43, 1)],
        vec![
            (SfntTag::KERN, ms_kern),
            (SfntTag::MORX, morx),
            (SfntTag::TRAK, trak),
        ],
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    assert_eq!(face.pair_kerning_units(1, 2), -55);

    let mut cache = ShapingWordCache::new();
    let shaped = TextShaper::shape_line_single_face(
        "AB",
        0,
        &face,
        Q26Pt::from_int_pt(20),
        &OpenTypeFeatureSet::standard_horizontal(),
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(shaped.glyphs.len(), 2);
    assert_eq!(shaped.glyphs[1].glyph_id, 3);
}

#[test]
fn suite_44_opentype_gdef_bloom_coverage_and_gsub_types_1_2_4_7_8() {
    let mut gdef = Vec::new();
    push_be_u16(&mut gdef, 1);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 12);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 1);
    push_be_u16(&mut gdef, 1);
    push_be_u16(&mut gdef, 7);
    for &cls in &[1u16, 1, 3, 2, 1, 1, 1] {
        push_be_u16(&mut gdef, cls);
    }

    let mut sub_single = Vec::new();
    push_be_u16(&mut sub_single, 2);
    push_be_u16(&mut sub_single, 8);
    push_be_u16(&mut sub_single, 1);
    push_be_u16(&mut sub_single, 7);
    push_be_u16(&mut sub_single, 1);
    push_be_u16(&mut sub_single, 1);
    push_be_u16(&mut sub_single, 6);

    let mut ext_single = Vec::new();
    push_be_u16(&mut ext_single, 1);
    push_be_u16(&mut ext_single, 1);
    push_be_u32(&mut ext_single, 8);
    ext_single.extend_from_slice(&sub_single);

    let mut sub_mult = Vec::new();
    push_be_u16(&mut sub_mult, 1);
    push_be_u16(&mut sub_mult, 8);
    push_be_u16(&mut sub_mult, 1);
    push_be_u16(&mut sub_mult, 14);
    push_be_u16(&mut sub_mult, 1);
    push_be_u16(&mut sub_mult, 1);
    push_be_u16(&mut sub_mult, 5);
    push_be_u16(&mut sub_mult, 2);
    push_be_u16(&mut sub_mult, 1);
    push_be_u16(&mut sub_mult, 2);

    let mut sub_lig = Vec::new();
    push_be_u16(&mut sub_lig, 1);
    push_be_u16(&mut sub_lig, 8);
    push_be_u16(&mut sub_lig, 1);
    push_be_u16(&mut sub_lig, 14);
    push_be_u16(&mut sub_lig, 1);
    push_be_u16(&mut sub_lig, 1);
    push_be_u16(&mut sub_lig, 1);
    push_be_u16(&mut sub_lig, 1);
    push_be_u16(&mut sub_lig, 4);
    push_be_u16(&mut sub_lig, 4);
    push_be_u16(&mut sub_lig, 2);
    push_be_u16(&mut sub_lig, 2);

    let mut sub_rev = Vec::new();
    push_be_u16(&mut sub_rev, 1);
    push_be_u16(&mut sub_rev, 14);
    push_be_u16(&mut sub_rev, 0);
    push_be_u16(&mut sub_rev, 1);
    push_be_u16(&mut sub_rev, 20);
    push_be_u16(&mut sub_rev, 1);
    push_be_u16(&mut sub_rev, 8);
    push_be_u16(&mut sub_rev, 1);
    push_be_u16(&mut sub_rev, 1);
    push_be_u16(&mut sub_rev, 7);
    push_be_u16(&mut sub_rev, 1);
    push_be_u16(&mut sub_rev, 1);
    push_be_u16(&mut sub_rev, 4);

    let gsub = build_single_feature_otl_table(
        *b"liga",
        vec![
            (7, 0, ext_single),
            (2, 0, sub_mult),
            (4, 0x0008, sub_lig),
            (8, 0, sub_rev),
        ],
    );

    let sfnt = build_minimal_sfnt_core_tables(
        9,
        &[
            (500, 0),
            (500, 0),
            (500, 0),
            (0, 0),
            (880, 0),
            (600, 0),
            (500, 0),
            (500, 0),
            (520, 0),
        ],
        &[
            (0x66, 0x66, 1),
            (0x69, 0x69, 2),
            (0x0301, 0x0301, 3),
            (0x78, 0x78, 5),
            (0x7A, 0x7A, 6),
        ],
        vec![(SfntTag::GDEF, gdef), (SfntTag::GSUB, gsub)],
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    let mut cache = ShapingWordCache::new();
    let shaped = TextShaper::shape_line_single_face(
        "zf\u{0301}ix",
        0,
        &face,
        Q26Pt::from_int_pt(16),
        &OpenTypeFeatureSet::standard_horizontal(),
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    let gids: Vec<u16> = shaped.glyphs.iter().map(|g| g.glyph_id).collect();
    assert_eq!(gids, vec![8, 4, 3, 4]);
    assert!(shaped.glyphs[1].is_ligature);
    assert_eq!(shaped.glyphs[1].cluster_utf16, 1);
    assert_eq!(shaped.glyphs[1].cluster_utf16_len, 3);
    assert!(shaped.glyphs[2].is_mark);
}

#[test]
fn suite_45_opentype_gpos_pair_mark_to_base_mark_to_mark_and_extension() {
    let mut gdef = Vec::new();
    push_be_u16(&mut gdef, 1);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 12);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 0);
    push_be_u16(&mut gdef, 1);
    push_be_u16(&mut gdef, 1);
    push_be_u16(&mut gdef, 6);
    for &cls in &[1u16, 1, 3, 3, 1, 1] {
        push_be_u16(&mut gdef, cls);
    }

    let mut sub_pair = Vec::new();
    push_be_u16(&mut sub_pair, 1);
    push_be_u16(&mut sub_pair, 12);
    push_be_u16(&mut sub_pair, 0x0004);
    push_be_u16(&mut sub_pair, 0);
    push_be_u16(&mut sub_pair, 1);
    push_be_u16(&mut sub_pair, 18);
    push_be_u16(&mut sub_pair, 1);
    push_be_u16(&mut sub_pair, 1);
    push_be_u16(&mut sub_pair, 1);
    push_be_u16(&mut sub_pair, 1);
    push_be_u16(&mut sub_pair, 2);
    push_be_i16(&mut sub_pair, -100);

    let mut ext_pair = Vec::new();
    push_be_u16(&mut ext_pair, 1);
    push_be_u16(&mut ext_pair, 2);
    push_be_u32(&mut ext_pair, 8);
    ext_pair.extend_from_slice(&sub_pair);

    let mut sub_m2b = Vec::new();
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 12);
    push_be_u16(&mut sub_m2b, 18);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 24);
    push_be_u16(&mut sub_m2b, 36);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 3);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 0);
    push_be_u16(&mut sub_m2b, 6);
    push_be_u16(&mut sub_m2b, 1);
    push_be_i16(&mut sub_m2b, 0);
    push_be_i16(&mut sub_m2b, 500);
    push_be_u16(&mut sub_m2b, 1);
    push_be_u16(&mut sub_m2b, 4);
    push_be_u16(&mut sub_m2b, 1);
    push_be_i16(&mut sub_m2b, 300);
    push_be_i16(&mut sub_m2b, 700);

    let mut sub_m2m = Vec::new();
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 12);
    push_be_u16(&mut sub_m2m, 18);
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 24);
    push_be_u16(&mut sub_m2m, 36);
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 4);
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 3);
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 0);
    push_be_u16(&mut sub_m2m, 6);
    push_be_u16(&mut sub_m2m, 1);
    push_be_i16(&mut sub_m2m, 0);
    push_be_i16(&mut sub_m2m, 500);
    push_be_u16(&mut sub_m2m, 1);
    push_be_u16(&mut sub_m2m, 4);
    push_be_u16(&mut sub_m2m, 1);
    push_be_i16(&mut sub_m2m, 0);
    push_be_i16(&mut sub_m2m, 650);

    let gpos = build_single_feature_otl_table(
        *b"kern",
        vec![(9, 0x0008, ext_pair), (4, 0, sub_m2b), (6, 0, sub_m2m)],
    );

    let sfnt = build_minimal_sfnt_core_tables(
        5,
        &[(500, 0), (600, 0), (600, 0), (0, 0), (0, 0)],
        &[
            (0x41, 0x41, 1),
            (0x56, 0x56, 2),
            (0x0301, 0x0301, 3),
            (0x0308, 0x0308, 4),
        ],
        vec![(SfntTag::GDEF, gdef), (SfntTag::GPOS, gpos)],
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    let mut cache = ShapingWordCache::new();
    let shaped = TextShaper::shape_line_single_face(
        "A\u{0301}\u{0308}V",
        0,
        &face,
        Q26Pt::from_int_pt(10),
        &OpenTypeFeatureSet::standard_horizontal(),
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(shaped.glyphs.len(), 4);
    assert_eq!(shaped.glyphs[0].x_advance, Q26Pt::from_int_pt(5));
    assert!(shaped.glyphs[1].y_offset.0 > 0);
    assert!(shaped.glyphs[2].y_offset.0 > shaped.glyphs[1].y_offset.0);
}

#[test]
fn suite_46_unicode_uax29_hangul_nfd_to_nfc_utf16_preservation_and_yakumono() {
    let nfd = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}";
    let mapped = compose_hangul_nfd_preserving_utf16(nfd, 10);
    assert_eq!(mapped.normalized, "한글");
    assert_eq!(mapped.char_to_source_utf16, vec![(10, 3), (13, 3)]);

    let sfnt = build_minimal_sfnt_core_tables(
        6,
        &[
            (500, 0),
            (1000, 0),
            (1000, 0),
            (1000, 0),
            (1000, 0),
            (1000, 0),
        ],
        &[
            (0x3002, 0x3002, 5),
            (0x300C, 0x300C, 3),
            (0x300D, 0x300D, 4),
            (0xAE00, 0xAE00, 2),
            (0xD55C, 0xD55C, 1),
        ],
        Vec::new(),
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    let mut cache = ShapingWordCache::new();
    let feats_on = OpenTypeFeatureSet::standard_horizontal();
    let mut feats_no_halt = OpenTypeFeatureSet::standard_horizontal();
    feats_no_halt.set_bit(OpenTypeFeatureSet::BIT_HALT, false);

    let sh_nfd = TextShaper::shape_line_single_face(
        nfd,
        10,
        &face,
        Q26Pt::from_int_pt(12),
        &feats_on,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(sh_nfd.glyphs.len(), 2);
    assert_eq!(sh_nfd.glyphs[0].glyph_id, 1);
    assert_eq!(sh_nfd.glyphs[0].cluster_utf16, 10);
    assert_eq!(sh_nfd.glyphs[0].cluster_utf16_len, 3);
    assert_eq!(sh_nfd.glyphs[1].glyph_id, 2);
    assert_eq!(sh_nfd.glyphs[1].cluster_utf16, 13);
    assert_eq!(sh_nfd.glyphs[1].cluster_utf16_len, 3);

    let sh_yaku_comp = TextShaper::shape_line_single_face(
        "「한글」。",
        0,
        &face,
        Q26Pt::from_int_pt(12),
        &feats_on,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    let sh_yaku_raw = TextShaper::shape_line_single_face(
        "「한글」。",
        0,
        &face,
        Q26Pt::from_int_pt(12),
        &feats_no_halt,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert!(
        sh_yaku_comp.total_advance.0 < sh_yaku_raw.total_advance.0,
        "expected yakumono compression {} < {}",
        sh_yaku_comp.total_advance.0,
        sh_yaku_raw.total_advance.0
    );
}

#[test]
fn suite_47_uax9_bidi_isolates_arabic_contextual_joining_and_caret_hit_roundtrip() {
    let iso_text = "A \u{2067}سلام (12)\u{2069} B";
    let iso_chars: Vec<char> = iso_text.chars().collect();
    let bidi = BidiParagraph::analyze(&iso_chars, ParagraphDirection::LeftToRight);
    assert_eq!(bidi.base_level, 0);
    assert!(bidi.levels.iter().any(|&lv| (lv & 1) == 1));

    let mut init_sub = Vec::new();
    push_be_u16(&mut init_sub, 2);
    push_be_u16(&mut init_sub, 8);
    push_be_u16(&mut init_sub, 1);
    push_be_u16(&mut init_sub, 5);
    push_be_u16(&mut init_sub, 1);
    push_be_u16(&mut init_sub, 1);
    push_be_u16(&mut init_sub, 2);

    let gsub_init = build_single_feature_otl_table(*b"init", vec![(1, 0, init_sub)]);
    let sfnt = build_minimal_sfnt_core_tables(
        7,
        &[
            (500, 0),
            (500, 0),
            (600, 0),
            (600, 0),
            (400, 0),
            (550, 0),
            (400, 0),
        ],
        &[
            (0x0028, 0x0028, 4),
            (0x0029, 0x0029, 6),
            (0x0041, 0x0041, 1),
            (0x0628, 0x0628, 2),
            (0x062A, 0x062A, 3),
        ],
        vec![(SfntTag::GSUB, gsub_init)],
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    let mut cache = ShapingWordCache::new();
    let shaped = TextShaper::shape_line_single_face(
        "(بت)",
        0,
        &face,
        Q26Pt::from_int_pt(16),
        &OpenTypeFeatureSet::standard_horizontal(),
        ParagraphDirection::RightToLeft,
        &mut cache,
    );
    assert_eq!(shaped.base_bidi_level, 1);
    assert!(shaped.glyphs.iter().any(|g| g.glyph_id == 5));
    assert_eq!(shaped.glyphs.first().unwrap().glyph_id, 4);
    assert_eq!(shaped.glyphs.last().unwrap().glyph_id, 6);

    for u16_off in 0..=4 {
        let cx = shaped.caret_x_for_utf16(u16_off);
        assert!(cx.0 >= 0 && cx.0 <= shaped.total_advance.0);
    }
}

#[test]
fn suite_48_uax14_bitmatrix_knuth_plass_hyphenation_and_4priority_justification() {
    let kor = "한국어 어절 단위 줄바꿈과 「금칙처리」!";
    let keep_all = analyze_line_break_opportunities(kor, CjkLineWrapPolicy::KoreanKeepAllWord);
    assert_eq!(keep_all[0], BreakKind::Prohibited);
    assert_eq!(keep_all[1], BreakKind::Prohibited);
    assert_eq!(keep_all[3], BreakKind::Allowed);

    let hyphs = find_word_hyphenation_points("internationalization", 0);
    assert!(!hyphs.is_empty());
    assert!(hyphs.iter().any(|h| h.char_index == 5));

    let soft = find_word_hyphenation_points("clean\u{00AD}room", 0);
    assert_eq!(soft.len(), 1);
    assert!(soft[0].is_explicit_soft_hyphen);

    let text = "가 나 다";
    let chars: Vec<char> = text.chars().collect();
    let glyphs: Vec<ShapedGlyph> = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| ShapedGlyph {
            face_id: 0,
            glyph_id: (i as u16) + 1,
            cluster_utf16: i as u32,
            cluster_utf16_len: 1,
            x_advance: Q26Pt(if c == ' ' { 200 } else { 700 }),
            y_advance: Q26Pt::ZERO,
            x_offset: Q26Pt::ZERO,
            y_offset: Q26Pt::ZERO,
            bidi_level: 0,
            is_ligature: false,
            is_mark: false,
        })
        .collect();
    let target = Q26Pt(3000);
    let just = justify_shaped_line_multi_priority(&chars, 0, &glyphs, target);
    let total_eff: i32 = just.iter().map(|j| j.effective_advance_q26.0).sum();
    assert_eq!(total_eff, target.0);
    assert!(just[1].effective_advance_q26.0 > 200);

    let opps = vec![BreakKind::Allowed; 12];
    let advs = vec![400; 12];
    let sps = vec![false; 12];
    let kp = solve_knuth_plass_breaks(&advs, &sps, &opps, 1700);
    assert_eq!(kp.len(), 3);
}

#[test]
fn suite_49_cjk_vertical_writing_modes_vorg_tate_chu_yoko_and_page_svg() {
    let mut vhea = vec![0u8; 36];
    vhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    vhea[4..6].copy_from_slice(&500i16.to_be_bytes());
    vhea[6..8].copy_from_slice(&(-500i16).to_be_bytes());
    vhea[34..36].copy_from_slice(&6u16.to_be_bytes());

    let mut vmtx = Vec::new();
    for _ in 0..6 {
        push_be_u16(&mut vmtx, 1000);
        push_be_i16(&mut vmtx, 100);
    }
    let mut vorg = Vec::new();
    push_be_u16(&mut vorg, 1);
    push_be_u16(&mut vorg, 0);
    push_be_i16(&mut vorg, 880);
    push_be_u16(&mut vorg, 0);

    let sfnt = build_minimal_sfnt_core_tables(
        6,
        &[
            (500, 0),
            (1000, 0),
            (1000, 0),
            (550, 0),
            (550, 0),
            (1000, 0),
        ],
        &[
            (0x0032, 0x0032, 3),
            (0x0036, 0x0036, 4),
            (0x300C, 0x300C, 5),
            (0xAC00, 0xAC00, 1),
            (0xB098, 0xB098, 2),
        ],
        vec![
            (SfntTag::VHEA, vhea),
            (SfntTag::VMTX, vmtx),
            (SfntTag::VORG, vorg),
        ],
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();
    assert!(face.table_mask().has_vertical_metrics());
    assert_eq!(face.glyph_vert_origin_y_units(1), 880);

    let mut ed = DocumentBuilder::a4_korean()
        .shaping_font(face)
        .writing_mode(WritingMode::VerticalRl)
        .vector_glyph_outlines(true)
        .paragraph("가나「26」가나")
        .build_editor()
        .unwrap();

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    assert_eq!(scene.pages.len(), 1);
    let svg = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
    assert!(svg.contains("<path d=\"M"));
}

#[test]
fn suite_50_font_registry_postscript_aliases_and_unicode_range128_fallback_cascade() {
    let mut os2_lat = vec![0u8; 78];
    os2_lat[0..2].copy_from_slice(&4u16.to_be_bytes());
    os2_lat[4..6].copy_from_slice(&400u16.to_be_bytes());
    os2_lat[42..46].copy_from_slice(&1u32.to_be_bytes());

    let mut os2_kor = vec![0u8; 78];
    os2_kor[0..2].copy_from_slice(&4u16.to_be_bytes());
    os2_kor[4..6].copy_from_slice(&400u16.to_be_bytes());
    os2_kor[50..54].copy_from_slice(&(1u32 << (56 - 32)).to_be_bytes());

    let lat_sfnt = build_minimal_sfnt_core_tables(
        2,
        &[(500, 0), (600, 20)],
        &[(0x41, 0x41, 1)],
        vec![(SfntTag::OS2, os2_lat)],
        false,
    );
    let kor_sfnt = build_minimal_sfnt_core_tables(
        2,
        &[(500, 0), (940, 40)],
        &[(0xD55C, 0xD55C, 1)],
        vec![(SfntTag::OS2, os2_kor)],
        false,
    );

    let budget = SecurityBudget::strict_default();
    let f_lat = FontFace::from_bytes(&lat_sfnt, 0, &budget).unwrap();
    let f_kor = FontFace::from_bytes(&kor_sfnt, 0, &budget).unwrap();

    let mut reg = FontRegistry::new();
    let id_lat = reg.register_face(f_lat);
    let id_kor = reg.register_face(f_kor);
    reg.add_alias("HelveticaNeue", id_lat);
    reg.add_alias("AppleGothic", id_kor);

    assert_eq!(
        reg.resolve_pages_font("Helvetica-Neue", false).unwrap().0,
        id_lat
    );
    assert_eq!(
        reg.resolve_pages_font("AppleGothic", false).unwrap().0,
        id_kor
    );
    assert_eq!(reg.resolve_char_fallback(id_lat, '한'), Some((id_kor, 1)));

    let mut cache = ShapingWordCache::new();
    let mixed = TextShaper::shape_line_with_registry(
        "A한",
        0,
        &reg,
        id_lat,
        Q26Pt::from_int_pt(14),
        &OpenTypeFeatureSet::standard_horizontal(),
        ParagraphDirection::LeftToRight,
        &mut cache,
    )
    .unwrap();
    assert_eq!(mixed.glyphs.len(), 2);
    assert_eq!(mixed.glyphs[0].face_id, id_lat);
    assert_eq!(mixed.glyphs[1].face_id, id_kor);
}

#[test]
fn suite_51_query_optimizer_font_table_bitmask_shaping_scan_and_word_cache_reuse() {
    let sfnt = build_minimal_sfnt_core_tables(
        4,
        &[(500, 0), (600, 20), (600, 20), (920, 30)],
        &[(0x20, 0x20, 1), (0x41, 0x5A, 2), (0xAC00, 0xD7A3, 3)],
        Vec::new(),
        false,
    );
    let face = FontFace::from_bytes(&sfnt, 0, &SecurityBudget::strict_default()).unwrap();

    let mut ed = DocumentBuilder::a4_korean()
        .shaping_font(face)
        .knuth_plass_optimal_breaks(true)
        .paragraph("반복 어절 캐시 검증 반복 어절 캐시 검증 반복 어절 캐시 검증")
        .paragraph("두 번째 문단에서도 반복 어절 캐시 검증이 즉시 적중합니다")
        .build_editor()
        .unwrap();

    let (_, rep1) = ed.explain_analyze_layout(Dpi::Css96).unwrap();
    assert!(rep1.word_cache_hits_delta >= 4);

    let typo_plan = ed.explain_typography_shaping();
    assert!(typo_plan
        .applied_rules
        .contains(&"FontTableBitmask64Pruning"));
    assert!(typo_plan
        .applied_rules
        .contains(&"WordShapingCache2048Reuse"));
    if let PhysicalScanStrategy::FontTableBitmaskShapingScan {
        active_otl_tables,
        pruned_otl_tables,
        word_cache_slots,
        ..
    } = &typo_plan.scan_strategy
    {
        assert!(active_otl_tables.is_empty());
        assert!(pruned_otl_tables.contains(&"GSUB"));
        assert!(pruned_otl_tables.contains(&"GPOS"));
        assert_eq!(*word_cache_slots, 2048);
    } else {
        panic!("expected FontTableBitmaskShapingScan");
    }
    let explain_txt = typo_plan.explain(&ed.optimizer.stats);
    assert!(explain_txt.contains("FontTableBitmaskShapingScan"));
}

#[test]
fn suite_52_all_six_real_pages_samples_opentype_shaped_and_bezier_vector_outline_svg() {
    let budget = SecurityBudget::strict_default();
    let sys_reg = FontRegistry::with_system_defaults(&budget);
    let fallback_sfnt = build_minimal_sfnt_core_tables(
        4,
        &[(500, 0), (320, 0), (600, 20), (940, 30)],
        &[
            (0x0020, 0x0020, 1),
            (0x0021, 0x024F, 2),
            (0x2000, 0x1FAFF, 3),
        ],
        Vec::new(),
        false,
    );
    let fallback_face = FontFace::from_bytes(&fallback_sfnt, 0, &budget).unwrap();

    for &(name, _) in REAL_SAMPLE_CORPUS {
        let mut ed = Editor::open_path(&sample_pages_path(name)).unwrap();
        if sys_reg.face_count() > 0 {
            ed = ed.with_system_font_registry();
        } else {
            ed = ed.with_shaping_font(fallback_face.clone());
        }
        ed = ed.with_vector_glyph_outlines(true).with_knuth_plass(true);

        let (scene, report) = ed.explain_analyze_layout(Dpi::Css96).unwrap();
        assert!(!scene.pages.is_empty(), "{} produced 0 pages", name);
        assert!(report.actual_blocks_touched >= 1);

        let svg0 = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
        assert!(
            svg0.contains("<path d=\"M"),
            "{} vector outline SVG missing Bezier <path>",
            name
        );
        assert!(
            !svg0
                .chars()
                .any(|c| (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r'),
            "illegal XML 1.0 control char in {} vector SVG",
            name
        );

        let first_body_line = scene.pages[0]
            .lines
            .iter()
            .find(|ln| ln.shaped.is_some() && !ln.text.is_empty());
        if let Some(ln) = first_body_line {
            let hit_u16 = scene
                .hit_test_glyph_utf16(0, FpPt(ln.x.0 + 32), FpPt(ln.y.0 + 64))
                .expect("glyph hit test");
            assert!(hit_u16 >= ln.utf16_start && hit_u16 <= ln.utf16_end);
        }
    }
}
