#![forbid(unsafe_code)]

//! Comprehensive unit and adversarial Fail-Closed tests for Wave 2A `pgx2-font` features:
//! - P0-9: `gvar` pre-expansion raw-point deltas, compound deltas, 4 phantom points, script/locale fallback,
//!   bounded font dir scanning, and `hhea_vertical_metrics()`.
//! - P1-2: AAT `kerx` (Formats 0/1/2/6), `kern` Format 1, `morx` Types 0/1/5, cyclic state machine caps,
//!   and `GposKernTable` Script/LangSys/`LookupFlag`/`IgnoreMarks` filtering.
//! - P2-3: CFF non-1000-UPEM `FontMatrix`, TrueType composite point-matching/`USE_MY_METRICS`/`SCALED_COMPONENT_OFFSET`,
//!   `opsz` optical size axis, `sbix` offsets & `jpg `/`tiff` metadata, and `CBDT`/`CBLC` PNG extraction.

use pgx2_contracts::SecurityBudget;
use pgx2_font::{
    assemble_sfnt_binary, CbdtCblcTable, CffFontMeta, DesignOutlineCmd, DesignPoint, FontError,
    FontFace, FontRegistry, GposKernTable, GvarTable, KernTable, KerxTable, MorxTable,
    SbixGraphicFormat, SfntTag,
};
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn build_head(upem: u16, long_loca: bool) -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&upem.to_be_bytes());
    head[50..52].copy_from_slice(&(if long_loca { 1i16 } else { 0i16 }).to_be_bytes());
    head
}

fn build_hhea(asc: i16, desc: i16, gap: i16, num_hmetrics: u16) -> Vec<u8> {
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&asc.to_be_bytes());
    hhea[6..8].copy_from_slice(&desc.to_be_bytes());
    hhea[8..10].copy_from_slice(&gap.to_be_bytes());
    hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&num_hmetrics.to_be_bytes());
    hhea
}

fn build_maxp(num_glyphs: u16) -> Vec<u8> {
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());
    maxp
}

fn build_hmtx(metrics: &[(u16, i16)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(metrics.len() * 4);
    for &(adv, lsb) in metrics {
        out.extend_from_slice(&adv.to_be_bytes());
        out.extend_from_slice(&lsb.to_be_bytes());
    }
    out
}

fn build_cmap12(mappings: &[(u32, u32)]) -> Vec<u8> {
    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&10u16.to_be_bytes());
    cmap.extend_from_slice(&12u32.to_be_bytes());
    let sub_len = (16 + mappings.len() * 12) as u32;
    cmap.extend_from_slice(&12u16.to_be_bytes());
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&sub_len.to_be_bytes());
    cmap.extend_from_slice(&0u32.to_be_bytes());
    cmap.extend_from_slice(&(mappings.len() as u32).to_be_bytes());
    for &(cp, gid) in mappings {
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&gid.to_be_bytes());
    }
    cmap
}

fn build_name_table(family: &str, ps_name: &str) -> Vec<u8> {
    let entries: &[(u16, &str)] = &[(1, family), (2, "Regular"), (4, family), (6, ps_name)];
    let mut strs = Vec::new();
    let mut recs = Vec::new();
    for &(name_id, text) in entries {
        let off = strs.len() as u16;
        let utf16: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        let len = utf16.len() as u16;
        strs.extend_from_slice(&utf16);
        recs.push((name_id, len, off));
    }
    let string_off = (6 + recs.len() * 12) as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(recs.len() as u16).to_be_bytes());
    out.extend_from_slice(&string_off.to_be_bytes());
    for (nid, len, off) in recs {
        out.extend_from_slice(&3u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&0x0409u16.to_be_bytes());
        out.extend_from_slice(&nid.to_be_bytes());
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&off.to_be_bytes());
    }
    out.extend_from_slice(&strs);
    out
}

fn build_os2(
    use_typo: bool,
    typo_asc: i16,
    typo_desc: i16,
    typo_gap: i16,
    unicode_bits: &[u32],
) -> Vec<u8> {
    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&4u16.to_be_bytes());
    os2[4..6].copy_from_slice(&400u16.to_be_bytes());
    os2[6..8].copy_from_slice(&5u16.to_be_bytes());
    let mut words = [0u32; 4];
    for &bit in unicode_bits {
        if bit < 128 {
            words[(bit / 32) as usize] |= 1u32 << (bit % 32);
        }
    }
    for (i, w) in words.iter().enumerate() {
        os2[42 + i * 4..46 + i * 4].copy_from_slice(&w.to_be_bytes());
    }
    let fs_sel = if use_typo { 0x00C0u16 } else { 0x0040u16 };
    os2[62..64].copy_from_slice(&fs_sel.to_be_bytes());
    os2[68..70].copy_from_slice(&typo_asc.to_be_bytes());
    os2[70..72].copy_from_slice(&typo_desc.to_be_bytes());
    os2[72..74].copy_from_slice(&typo_gap.to_be_bytes());
    os2
}

fn build_simple_glyf(points: &[(i16, i16, bool)]) -> Vec<u8> {
    let n = points.len();
    let x_min = points.iter().map(|p| p.0).min().unwrap_or(0);
    let y_min = points.iter().map(|p| p.1).min().unwrap_or(0);
    let x_max = points.iter().map(|p| p.0).max().unwrap_or(0);
    let y_max = points.iter().map(|p| p.1).max().unwrap_or(0);
    let mut g = Vec::new();
    g.extend_from_slice(&1i16.to_be_bytes());
    g.extend_from_slice(&x_min.to_be_bytes());
    g.extend_from_slice(&y_min.to_be_bytes());
    g.extend_from_slice(&x_max.to_be_bytes());
    g.extend_from_slice(&y_max.to_be_bytes());
    g.extend_from_slice(&((n - 1) as u16).to_be_bytes());
    g.extend_from_slice(&0u16.to_be_bytes());
    for &(_, _, on) in points {
        g.push(if on { 0x01 } else { 0x00 });
    }
    let mut prev_x = 0i16;
    for &(x, _, _) in points {
        let dx = x - prev_x;
        g.extend_from_slice(&dx.to_be_bytes());
        prev_x = x;
    }
    let mut prev_y = 0i16;
    for &(_, y, _) in points {
        let dy = y - prev_y;
        g.extend_from_slice(&dy.to_be_bytes());
        prev_y = y;
    }
    while g.len() % 4 != 0 {
        g.push(0);
    }
    g
}

fn build_glyf_and_loca(glyphs: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>) {
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for g in glyphs {
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
        glyf.extend_from_slice(g);
    }
    loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
    (glyf, loca)
}

fn build_fvar(axes: &[(SfntTag, f32, f32, f32)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&16u16.to_be_bytes());
    out.extend_from_slice(&2u16.to_be_bytes());
    out.extend_from_slice(&(axes.len() as u16).to_be_bytes());
    out.extend_from_slice(&20u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&((4 + axes.len() * 4) as u16).to_be_bytes());
    for &(tag, mn, df, mx) in axes {
        out.extend_from_slice(&tag.to_bytes());
        out.extend_from_slice(&((mn * 65536.0) as i32).to_be_bytes());
        out.extend_from_slice(&((df * 65536.0) as i32).to_be_bytes());
        out.extend_from_slice(&((mx * 65536.0) as i32).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&256u16.to_be_bytes());
    }
    out
}

fn pack_gvar_deltas_i16(vals: &[i16]) -> Vec<u8> {
    assert!(!vals.is_empty() && vals.len() <= 64);
    let mut out = Vec::new();
    out.push(0x40 | ((vals.len() - 1) as u8));
    for &v in vals {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out
}

fn build_single_tuple_gvar_glyph_data(peak_q14: i16, dx: &[i16], dy: &[i16]) -> Vec<u8> {
    let mut ser = Vec::new();
    ser.push(0u8);
    ser.extend_from_slice(&pack_gvar_deltas_i16(dx));
    ser.extend_from_slice(&pack_gvar_deltas_i16(dy));
    let var_data_size = (ser.len() - 1) as u16;

    let mut out = Vec::new();
    out.extend_from_slice(&(0x8000u16 | 1u16).to_be_bytes());
    let serialized_off = 10u16;
    out.extend_from_slice(&serialized_off.to_be_bytes());
    out.extend_from_slice(&var_data_size.to_be_bytes());
    out.extend_from_slice(&0x8000u16.to_be_bytes());
    out.extend_from_slice(&peak_q14.to_be_bytes());
    out.extend_from_slice(&ser);
    while out.len() % 2 != 0 {
        out.push(0);
    }
    out
}

fn build_gvar_table(axis_count: u16, glyph_datas: &[Vec<u8>]) -> Vec<u8> {
    let glyph_count = glyph_datas.len() as u16;
    let offsets_bytes = (glyph_count as usize + 1) * 4;
    let data_base = (20 + offsets_bytes) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&axis_count.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&glyph_count.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&data_base.to_be_bytes());

    let mut blob = Vec::new();
    for gd in glyph_datas {
        out.extend_from_slice(&(blob.len() as u32).to_be_bytes());
        blob.extend_from_slice(gd);
    }
    out.extend_from_slice(&(blob.len() as u32).to_be_bytes());
    out.extend_from_slice(&blob);
    out
}

#[test]
fn gvar_pre_expansion_curved_glyph_compound_deltas_and_phantom_metrics_are_exact() {
    let budget = SecurityBudget::strict_default();

    let g1 = build_simple_glyf(&[
        (100, 0, true),
        (300, 0, false),
        (300, 400, false),
        (100, 400, true),
    ]);

    let mut g2 = Vec::new();
    g2.extend_from_slice(&(-1i16).to_be_bytes());
    g2.extend_from_slice(&100i16.to_be_bytes());
    g2.extend_from_slice(&0i16.to_be_bytes());
    g2.extend_from_slice(&500i16.to_be_bytes());
    g2.extend_from_slice(&400i16.to_be_bytes());
    g2.extend_from_slice(&0x0023u16.to_be_bytes());
    g2.extend_from_slice(&1u16.to_be_bytes());
    g2.extend_from_slice(&0i16.to_be_bytes());
    g2.extend_from_slice(&0i16.to_be_bytes());
    g2.extend_from_slice(&0x0003u16.to_be_bytes());
    g2.extend_from_slice(&1u16.to_be_bytes());
    g2.extend_from_slice(&200i16.to_be_bytes());
    g2.extend_from_slice(&0i16.to_be_bytes());
    while g2.len() % 4 != 0 {
        g2.push(0);
    }

    let mut g3_umm = Vec::new();
    g3_umm.extend_from_slice(&(-1i16).to_be_bytes());
    g3_umm.extend_from_slice(&100i16.to_be_bytes());
    g3_umm.extend_from_slice(&0i16.to_be_bytes());
    g3_umm.extend_from_slice(&300i16.to_be_bytes());
    g3_umm.extend_from_slice(&400i16.to_be_bytes());
    g3_umm.extend_from_slice(&(0x0003u16 | 0x0200u16).to_be_bytes());
    g3_umm.extend_from_slice(&1u16.to_be_bytes());
    g3_umm.extend_from_slice(&0i16.to_be_bytes());
    g3_umm.extend_from_slice(&0i16.to_be_bytes());
    while g3_umm.len() % 4 != 0 {
        g3_umm.push(0);
    }

    let (glyf, loca) = build_glyf_and_loca(&[Vec::new(), g1, g2, g3_umm]);
    let fvar = build_fvar(&[(SfntTag::from_bytes(*b"wght"), 400.0, 400.0, 900.0)]);

    let g1_gvar = build_single_tuple_gvar_glyph_data(
        16_384,
        &[10, 50, 70, 20, -10, 90, 0, 0],
        &[0, 20, 40, 10, 0, 0, 0, 0],
    );
    let g2_gvar =
        build_single_tuple_gvar_glyph_data(16_384, &[0, 40, 0, 140, 0, 0], &[0, 25, 0, 0, 0, 0]);
    let gvar = build_gvar_table(1, &[Vec::new(), g1_gvar, g2_gvar, Vec::new()]);

    let sfnt = assemble_sfnt_binary(
        vec![
            (SfntTag::CMAP, build_cmap12(&[(65, 1), (66, 2), (67, 3)])),
            (SfntTag::FVAR, fvar),
            (SfntTag::GLYF, glyf),
            (SfntTag::GVAR, gvar),
            (SfntTag::HEAD, build_head(1000, true)),
            (SfntTag::HHEA, build_hhea(800, -200, 0, 4)),
            (
                SfntTag::HMTX,
                build_hmtx(&[(500, 0), (500, 100), (700, 100), (950, 0)]),
            ),
            (SfntTag::LOCA, loca),
            (SfntTag::MAXP, build_maxp(4)),
        ],
        false,
    );

    let base_face = FontFace::from_vec(sfnt, 0, &budget).expect("parse synthetic varfont");
    let bold_face = base_face
        .with_weight_variation(900.0)
        .expect("apply wght=900");

    assert_eq!(base_face.glyph_advance_units(1), 500);
    assert_eq!(
        bold_face.glyph_advance_units(1),
        600,
        "phantom point delta (90 - (-10) = +100) must update advance when HVAR is absent"
    );
    assert_eq!(bold_face.glyph_lsb_units(1), 120);

    let out_bold = bold_face
        .extract_design_outline(1)
        .expect("decode varied curved glyph");
    assert_eq!(
        out_bold.commands,
        vec![
            DesignOutlineCmd::MoveTo(DesignPoint::new(120, 0)),
            DesignOutlineCmd::QuadTo(DesignPoint::new(360, 20), DesignPoint::new(370, 230)),
            DesignOutlineCmd::QuadTo(DesignPoint::new(380, 440), DesignPoint::new(130, 410)),
            DesignOutlineCmd::Close,
        ],
        "gvar deltas must apply to raw points BEFORE implied midpoint expansion"
    );

    assert_eq!(
        bold_face.glyph_advance_units(2),
        840,
        "compound glyph phantom delta (+140) must update advance when HVAR is absent"
    );
    let comp_out = bold_face
        .extract_design_outline(2)
        .expect("decode varied compound glyph");
    assert!(comp_out.is_compound);
    assert_eq!(comp_out.contour_count, 2);
    assert_eq!(comp_out.max_x, 380 + 240);
    assert_eq!(comp_out.max_y, 440 + 25);

    assert_eq!(
        bold_face.glyph_advance_units(3),
        600,
        "USE_MY_METRICS component must override composite advance with component 1 varied advance"
    );

    let tight_budget = SecurityBudget::strict_default().with_max_raster_path_segments(2);
    assert!(matches!(
        bold_face.extract_design_outline_with_budget(1, &tight_budget),
        Err(FontError::CorruptTable { tag, .. }) if tag == SfntTag::GLYF
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn sfns_curved_variable_glyphs_have_clean_uncorrupted_bounds() {
    let sfns = std::path::Path::new("/System/Library/Fonts/SFNS.ttf");
    if !sfns.exists() {
        return;
    }
    let budget = SecurityBudget::strict_default();
    let reg = FontFace::load_path(sfns, 0, &budget).expect("load SFNS.ttf");
    let light = reg.with_weight_variation(200.0).expect("SFNS wght=200");
    let black = reg.with_weight_variation(900.0).expect("SFNS wght=900");
    let opsz_display = reg
        .with_weight_and_optical_size(700.0, 36.0)
        .expect("SFNS wght+opsz");
    assert!(opsz_display.has_variation_axis(SfntTag::from_bytes(*b"opsz")));
    assert_ne!(
        opsz_display.normalized_coords_q14(),
        reg.normalized_coords_q14()
    );

    for ch in ['O', 'S', 'e', '8'] {
        let gid = reg.glyph_id(ch);
        assert_ne!(gid, 0);
        let o_reg = reg.extract_design_outline(gid).expect("reg outline");
        let o_light = light.extract_design_outline(gid).expect("light outline");
        let o_black = black.extract_design_outline(gid).expect("black outline");
        let upem = reg.units_per_em() as i32;
        for out in [&o_reg, &o_light, &o_black] {
            assert!(
                out.max_x - out.min_x > 0 && out.max_x - out.min_x < upem * 2,
                "corrupted width for '{}' in SFNS: min_x={} max_x={} upem={}",
                ch,
                out.min_x,
                out.max_x,
                upem
            );
            assert!(
                out.max_y - out.min_y > 0 && out.max_y - out.min_y < upem * 2,
                "corrupted height for '{}' in SFNS: min_y={} max_y={} upem={}",
                ch,
                out.min_y,
                out.max_y,
                upem
            );
        }
    }
}

#[test]
fn script_locale_fallback_hhea_metrics_and_bounded_dir_scan_work() {
    let budget = SecurityBudget::strict_default();

    let make_face =
        |family: &str, ps: &str, cps: &[u32], bits: &[u32], use_typo: bool| -> FontFace {
            let maps: Vec<(u32, u32)> = cps
                .iter()
                .enumerate()
                .map(|(i, &cp)| (cp, (i + 1) as u32))
                .collect();
            let num_g = (cps.len() + 1) as u16;
            let hmtx_entries: Vec<(u16, i16)> = (0..num_g).map(|_| (600, 20)).collect();
            let sfnt = assemble_sfnt_binary(
                vec![
                    (SfntTag::CMAP, build_cmap12(&maps)),
                    (SfntTag::HEAD, build_head(1000, true)),
                    (SfntTag::HHEA, build_hhea(900, -200, 0, num_g)),
                    (SfntTag::HMTX, build_hmtx(&hmtx_entries)),
                    (SfntTag::MAXP, build_maxp(num_g)),
                    (SfntTag::NAME, build_name_table(family, ps)),
                    (SfntTag::OS2, build_os2(use_typo, 750, -250, 100, bits)),
                ],
                false,
            );
            FontFace::from_vec(sfnt, 0, &budget).expect("parse synthetic fallback face")
        };

    let primary = make_face("PrimaryLatin", "PrimaryLatin", &[b'A' as u32], &[0], true);
    assert_eq!(primary.typographic_ascender(), 750);
    assert_eq!(primary.coretext_vertical_metrics().effective_ascender, 750);
    let hhea_vm = primary.hhea_vertical_metrics();
    assert!(!hhea_vm.use_typo_metrics);
    assert_eq!(hhea_vm.effective_ascender, 900);
    assert_eq!(hhea_vm.effective_descender, -200);
    assert_eq!(hhea_vm.effective_line_gap, 0);
    assert_eq!(hhea_vm.natural_line_span_units(), 1100);

    let generic_first = make_face(
        "GenericFallback",
        "GenericFallback",
        &[
            '한' as u32,
            'あ' as u32,
            '漢' as u32,
            'ب' as u32,
            'א' as u32,
        ],
        &[],
        false,
    );
    let kr_face = make_face(
        "AppleSDGothicNeo",
        "AppleSDGothicNeo-Regular",
        &['한' as u32, '漢' as u32],
        &[56, 59],
        false,
    );
    let jp_face = make_face(
        "HiraginoSans",
        "HiraginoSans-W3",
        &['あ' as u32, '漢' as u32],
        &[49, 59],
        false,
    );
    let ar_face = make_face("GeezaPro", "GeezaPro", &['ب' as u32], &[13], false);
    let he_face = make_face("ArialHebrew", "ArialHebrew", &['א' as u32], &[11], false);

    let mut reg = FontRegistry::new();
    assert!(!reg.allows_system_emoji());
    let id_primary = reg.register_face(primary);
    let _id_generic = reg.register_face(generic_first);
    let id_kr = reg.register_face(kr_face);
    let id_jp = reg.register_face(jp_face);
    let id_ar = reg.register_face(ar_face);
    let id_he = reg.register_face(he_face);

    assert_eq!(
        reg.resolve_char_fallback(id_primary, '한').map(|x| x.0),
        Some(id_kr)
    );
    assert_eq!(
        reg.resolve_char_fallback(id_primary, 'あ').map(|x| x.0),
        Some(id_jp)
    );
    assert_eq!(
        reg.resolve_char_fallback(id_primary, 'ب').map(|x| x.0),
        Some(id_ar)
    );
    assert_eq!(
        reg.resolve_char_fallback(id_primary, 'א').map(|x| x.0),
        Some(id_he)
    );
    assert_eq!(
        reg.resolve_char_fallback_for_locale(id_primary, '漢', Some("ja-JP"))
            .map(|x| x.0),
        Some(id_jp)
    );
    assert_eq!(
        reg.resolve_char_fallback_for_locale(id_primary, '漢', Some("ko-KR"))
            .map(|x| x.0),
        Some(id_kr)
    );

    let bundled = repo_root().join("assets").join("fonts");
    let mut bounded_reg = FontRegistry::new();
    let capped = bounded_reg.load_font_dir_bounded(&bundled, &budget, 2, 4 * 1024 * 1024);
    assert_eq!(capped, 2, "bounded dir scan must stop at max_files=2");
    let mut byte_capped_reg = FontRegistry::new();
    let zero_by_bytes = byte_capped_reg.load_font_dir_bounded(&bundled, &budget, 64, 16 * 1024);
    assert_eq!(
        zero_by_bytes, 0,
        "bounded dir scan must skip files larger than max_total_bytes"
    );
}

#[test]
fn aat_kern_fmt1_kerx_formats_0_1_2_6_and_morx_types_0_1_5_work_and_resist_cycles() {
    let budget = SecurityBudget::strict_default();

    let mut kern1 = Vec::new();
    kern1.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    kern1.extend_from_slice(&1u32.to_be_bytes());
    let mut sub = Vec::new();
    sub.extend_from_slice(&0u32.to_be_bytes());
    sub.extend_from_slice(&0x0001u16.to_be_bytes());
    sub.extend_from_slice(&0u16.to_be_bytes());
    let class_off = 18u16;
    let state_off = 24u16;
    let entry_off = 42u16;
    let val_off = 54u16;
    sub.extend_from_slice(&6u16.to_be_bytes());
    sub.extend_from_slice(&class_off.to_be_bytes());
    sub.extend_from_slice(&state_off.to_be_bytes());
    sub.extend_from_slice(&entry_off.to_be_bytes());
    sub.extend_from_slice(&val_off.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&2u16.to_be_bytes());
    sub.extend_from_slice(&[4u8, 5u8]);
    sub.extend_from_slice(&[0, 0, 0, 0, 1, 0]);
    sub.extend_from_slice(&[0, 0, 0, 0, 1, 0]);
    sub.extend_from_slice(&[0, 0, 0, 0, 1, 2]);
    sub.extend_from_slice(&state_off.to_be_bytes());
    sub.extend_from_slice(&0x0000u16.to_be_bytes());
    sub.extend_from_slice(&(state_off + 12).to_be_bytes());
    sub.extend_from_slice(&0x8000u16.to_be_bytes());
    sub.extend_from_slice(&state_off.to_be_bytes());
    sub.extend_from_slice(&val_off.to_be_bytes());
    let kern_val_end: i16 = (-60i16) | 1;
    sub.extend_from_slice(&kern_val_end.to_be_bytes());
    let sub_len = sub.len() as u32;
    sub[0..4].copy_from_slice(&sub_len.to_be_bytes());
    kern1.extend_from_slice(&sub);

    let kt = KernTable::parse_with_budget(&kern1, &budget).expect("parse kern Fmt 1");
    assert_eq!(kt.horizontal_kerning(1, 2), -60);
    let mut adjs = [0i32; 3];
    kt.apply_horizontal_kerning_slice(&[1, 2, 1], &mut adjs);
    assert_eq!(adjs, [-60, 0, 0]);

    let mut sub0_body = Vec::new();
    sub0_body.extend_from_slice(&1u32.to_be_bytes());
    sub0_body.extend_from_slice(&6u32.to_be_bytes());
    sub0_body.extend_from_slice(&0u32.to_be_bytes());
    sub0_body.extend_from_slice(&0u32.to_be_bytes());
    sub0_body.extend_from_slice(&10u16.to_be_bytes());
    sub0_body.extend_from_slice(&11u16.to_be_bytes());
    sub0_body.extend_from_slice(&(-35i16).to_be_bytes());

    let mut sub1_body = Vec::new();
    let k1_cls = 20u32;
    let k1_state = 30u32;
    let k1_entry = 66u32;
    let k1_val = 84u32;
    sub1_body.extend_from_slice(&6u32.to_be_bytes());
    sub1_body.extend_from_slice(&k1_cls.to_be_bytes());
    sub1_body.extend_from_slice(&k1_state.to_be_bytes());
    sub1_body.extend_from_slice(&k1_entry.to_be_bytes());
    sub1_body.extend_from_slice(&k1_val.to_be_bytes());
    sub1_body.extend_from_slice(&8u16.to_be_bytes());
    sub1_body.extend_from_slice(&20u16.to_be_bytes());
    sub1_body.extend_from_slice(&2u16.to_be_bytes());
    sub1_body.extend_from_slice(&4u16.to_be_bytes());
    sub1_body.extend_from_slice(&5u16.to_be_bytes());
    for v in [0u16, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 2] {
        sub1_body.extend_from_slice(&v.to_be_bytes());
    }
    for &(ns, fl, ai) in &[(0u16, 0u16, 0xFFFFu16), (2, 0x8000, 0xFFFF), (0, 0, 0)] {
        sub1_body.extend_from_slice(&ns.to_be_bytes());
        sub1_body.extend_from_slice(&fl.to_be_bytes());
        sub1_body.extend_from_slice(&ai.to_be_bytes());
    }
    sub1_body.extend_from_slice(&(-72i16).to_be_bytes());
    sub1_body.extend_from_slice(&0xFFFFu16.to_be_bytes());

    let mut sub2_body = Vec::new();
    let k2_left = 16u32;
    let k2_right = 24u32;
    let k2_arr = 32u32;
    sub2_body.extend_from_slice(&4u32.to_be_bytes());
    sub2_body.extend_from_slice(&k2_left.to_be_bytes());
    sub2_body.extend_from_slice(&k2_right.to_be_bytes());
    sub2_body.extend_from_slice(&k2_arr.to_be_bytes());
    sub2_body.extend_from_slice(&8u16.to_be_bytes());
    sub2_body.extend_from_slice(&30u16.to_be_bytes());
    sub2_body.extend_from_slice(&1u16.to_be_bytes());
    sub2_body.extend_from_slice(&4u16.to_be_bytes());
    sub2_body.extend_from_slice(&8u16.to_be_bytes());
    sub2_body.extend_from_slice(&31u16.to_be_bytes());
    sub2_body.extend_from_slice(&1u16.to_be_bytes());
    sub2_body.extend_from_slice(&2u16.to_be_bytes());
    for v in [0i16, 0, 0, -48] {
        sub2_body.extend_from_slice(&v.to_be_bytes());
    }

    let mut sub6_body = Vec::new();
    let k6_row = 24u32;
    let k6_col = 32u32;
    let k6_arr = 40u32;
    sub6_body.extend_from_slice(&0u32.to_be_bytes());
    sub6_body.extend_from_slice(&2u16.to_be_bytes());
    sub6_body.extend_from_slice(&2u16.to_be_bytes());
    sub6_body.extend_from_slice(&k6_row.to_be_bytes());
    sub6_body.extend_from_slice(&k6_col.to_be_bytes());
    sub6_body.extend_from_slice(&k6_arr.to_be_bytes());
    sub6_body.extend_from_slice(&0u32.to_be_bytes());
    sub6_body.extend_from_slice(&8u16.to_be_bytes());
    sub6_body.extend_from_slice(&40u16.to_be_bytes());
    sub6_body.extend_from_slice(&1u16.to_be_bytes());
    sub6_body.extend_from_slice(&2u16.to_be_bytes());
    sub6_body.extend_from_slice(&8u16.to_be_bytes());
    sub6_body.extend_from_slice(&41u16.to_be_bytes());
    sub6_body.extend_from_slice(&1u16.to_be_bytes());
    sub6_body.extend_from_slice(&1u16.to_be_bytes());
    for v in [0i16, 0, 0, -90] {
        sub6_body.extend_from_slice(&v.to_be_bytes());
    }

    let wrap_kerx = |subs: &[(u32, &[u8])]| -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&3u16.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&(subs.len() as u32).to_be_bytes());
        for &(cov, body) in subs {
            let mut pad = body.to_vec();
            while pad.len() % 4 != 0 {
                pad.push(0);
            }
            out.extend_from_slice(&((12 + pad.len()) as u32).to_be_bytes());
            out.extend_from_slice(&cov.to_be_bytes());
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(&pad);
        }
        out
    };

    let kerx_raw = wrap_kerx(&[
        (0u32, &sub0_body),
        (1u32, &sub1_body),
        (2u32, &sub2_body),
        (6u32, &sub6_body),
    ]);
    let kx = KerxTable::parse(&kerx_raw, &budget).expect("parse kerx Fmt 0/1/2/6");
    assert_eq!(kx.subtable_count(), 4);
    assert_eq!(kx.horizontal_kerning(10, 11), -35);
    assert_eq!(kx.horizontal_kerning(20, 21), -72);
    assert_eq!(kx.horizontal_kerning(30, 31), -48);
    assert_eq!(kx.horizontal_kerning(40, 41), -90);

    let mut cyc_k1 = sub1_body.clone();
    cyc_k1[k1_entry as usize + 8..k1_entry as usize + 10].copy_from_slice(&0xC000u16.to_be_bytes());
    let cyc_kerx = KerxTable::parse(&wrap_kerx(&[(1u32, &cyc_k1)]), &budget).expect("parse cyclic");
    let mut cyc_adj = [0i32; 2];
    cyc_kerx.apply_horizontal_kerning_slice(&[20, 21], &mut cyc_adj);

    let wrap_morx = |subs: &[(u32, &[u8])]| -> Vec<u8> {
        let mut chain_body = Vec::new();
        for &(cov, body) in subs {
            let mut pad = body.to_vec();
            while pad.len() % 4 != 0 {
                pad.push(0);
            }
            chain_body.extend_from_slice(&((12 + pad.len()) as u32).to_be_bytes());
            chain_body.extend_from_slice(&cov.to_be_bytes());
            chain_body.extend_from_slice(&1u32.to_be_bytes());
            chain_body.extend_from_slice(&pad);
        }
        let mut out = Vec::new();
        out.extend_from_slice(&2u16.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&((16 + chain_body.len()) as u32).to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&(subs.len() as u32).to_be_bytes());
        out.extend_from_slice(&chain_body);
        out
    };

    let mut m0 = Vec::new();
    m0.extend_from_slice(&6u32.to_be_bytes());
    m0.extend_from_slice(&16u32.to_be_bytes());
    m0.extend_from_slice(&26u32.to_be_bytes());
    m0.extend_from_slice(&62u32.to_be_bytes());
    m0.extend_from_slice(&8u16.to_be_bytes());
    m0.extend_from_slice(&1u16.to_be_bytes());
    m0.extend_from_slice(&2u16.to_be_bytes());
    m0.extend_from_slice(&4u16.to_be_bytes());
    m0.extend_from_slice(&5u16.to_be_bytes());
    for v in [0u16, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 2] {
        m0.extend_from_slice(&v.to_be_bytes());
    }
    for &(ns, fl) in &[(0u16, 0u16), (2, 0x8000), (0, 0x2001)] {
        m0.extend_from_slice(&ns.to_be_bytes());
        m0.extend_from_slice(&fl.to_be_bytes());
    }
    let morx0 = MorxTable::parse_with_budget(&wrap_morx(&[(0u32, &m0)]), 64, &budget)
        .expect("parse morx Type 0");
    let mut g0 = vec![(1, 0, 1), (2, 1, 1)];
    morx0.apply_default_substitutions(&mut g0);
    assert_eq!(g0, vec![(2, 1, 1), (1, 0, 1)]);

    let mut m1 = Vec::new();
    let m1_cls = 20u32;
    let m1_st = 30u32;
    let m1_ent = 66u32;
    let m1_sub = 90u32;
    m1.extend_from_slice(&6u32.to_be_bytes());
    m1.extend_from_slice(&m1_cls.to_be_bytes());
    m1.extend_from_slice(&m1_st.to_be_bytes());
    m1.extend_from_slice(&m1_ent.to_be_bytes());
    m1.extend_from_slice(&m1_sub.to_be_bytes());
    m1.extend_from_slice(&8u16.to_be_bytes());
    m1.extend_from_slice(&1u16.to_be_bytes());
    m1.extend_from_slice(&2u16.to_be_bytes());
    m1.extend_from_slice(&4u16.to_be_bytes());
    m1.extend_from_slice(&5u16.to_be_bytes());
    for v in [0u16, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 2] {
        m1.extend_from_slice(&v.to_be_bytes());
    }
    for &(ns, fl, mi, ci) in &[
        (0u16, 0u16, 0xFFFFu16, 0xFFFFu16),
        (2, 0x8000, 0xFFFF, 0xFFFF),
        (0, 0, 0, 1),
    ] {
        m1.extend_from_slice(&ns.to_be_bytes());
        m1.extend_from_slice(&fl.to_be_bytes());
        m1.extend_from_slice(&mi.to_be_bytes());
        m1.extend_from_slice(&ci.to_be_bytes());
    }
    m1.extend_from_slice(&8u32.to_be_bytes());
    m1.extend_from_slice(&16u32.to_be_bytes());
    m1.extend_from_slice(&8u16.to_be_bytes());
    m1.extend_from_slice(&1u16.to_be_bytes());
    m1.extend_from_slice(&1u16.to_be_bytes());
    m1.extend_from_slice(&10u16.to_be_bytes());
    m1.extend_from_slice(&8u16.to_be_bytes());
    m1.extend_from_slice(&2u16.to_be_bytes());
    m1.extend_from_slice(&1u16.to_be_bytes());
    m1.extend_from_slice(&20u16.to_be_bytes());

    let morx1 = MorxTable::parse_with_budget(&wrap_morx(&[(1u32, &m1)]), 64, &budget)
        .expect("parse morx Type 1");
    let mut g1 = vec![(1, 0, 1), (2, 1, 1)];
    morx1.apply_default_substitutions(&mut g1);
    assert_eq!(g1, vec![(10, 0, 1), (20, 1, 1)]);

    let mut m5 = Vec::new();
    let m5_cls = 20u32;
    let m5_st = 28u32;
    let m5_ent = 52u32;
    let m5_ins = 68u32;
    m5.extend_from_slice(&6u32.to_be_bytes());
    m5.extend_from_slice(&m5_cls.to_be_bytes());
    m5.extend_from_slice(&m5_st.to_be_bytes());
    m5.extend_from_slice(&m5_ent.to_be_bytes());
    m5.extend_from_slice(&m5_ins.to_be_bytes());
    m5.extend_from_slice(&8u16.to_be_bytes());
    m5.extend_from_slice(&1u16.to_be_bytes());
    m5.extend_from_slice(&1u16.to_be_bytes());
    m5.extend_from_slice(&4u16.to_be_bytes());
    for v in [0u16, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0] {
        m5.extend_from_slice(&v.to_be_bytes());
    }
    for &(ns, fl, ci, mi) in &[(0u16, 0u16, 0xFFFFu16, 0xFFFFu16), (0, 1 << 5, 0, 0xFFFF)] {
        m5.extend_from_slice(&ns.to_be_bytes());
        m5.extend_from_slice(&fl.to_be_bytes());
        m5.extend_from_slice(&ci.to_be_bytes());
        m5.extend_from_slice(&mi.to_be_bytes());
    }
    m5.extend_from_slice(&99u16.to_be_bytes());

    let morx5 = MorxTable::parse_with_budget(&wrap_morx(&[(5u32, &m5)]), 128, &budget)
        .expect("parse morx Type 5");
    let mut g5 = vec![(1, 0, 1), (3, 1, 1)];
    morx5.apply_default_substitutions(&mut g5);
    assert_eq!(g5, vec![(1, 0, 1), (99, 0, 0), (3, 1, 1)]);

    let mut cyc_m5 = m5.clone();
    cyc_m5[m5_ent as usize + 10..m5_ent as usize + 12]
        .copy_from_slice(&(0x4000u16 | (1u16 << 5)).to_be_bytes());
    let cyc_morx = MorxTable::parse_with_budget(&wrap_morx(&[(5u32, &cyc_m5)]), 128, &budget)
        .expect("parse cyclic morx Type 5");
    let mut cyc_buf = vec![(1, 0, 1)];
    cyc_morx.apply_default_substitutions_bounded(&mut cyc_buf, 64);
    assert!(
        cyc_buf.len() <= 68,
        "cyclic Type 5 must terminate fail-closed"
    );

    #[cfg(target_os = "macos")]
    {
        let ahb = std::path::Path::new("/System/Library/Fonts/ArialHB.ttc");
        if ahb.exists() {
            let face = FontFace::load_path(ahb, 0, &budget).expect("load ArialHB.ttc");
            assert!(face.kerx_table().is_some_and(|k| k.subtable_count() >= 1));
        }
        let gp = std::path::Path::new("/System/Library/Fonts/GeezaPro.ttc");
        if gp.exists() {
            let face = FontFace::load_path(gp, 0, &budget).expect("load GeezaPro.ttc");
            assert!(face.morx.as_ref().is_some_and(|m| m.subtable_count() >= 4));
        }
    }
}

#[test]
fn gpos_kern_table_filters_script_langsys_and_lookup_flag_ignore_marks() {
    let budget = SecurityBudget::strict_default();

    let build_pair_sub = |left: u16, right: u16, val: i16| -> Vec<u8> {
        let mut s = Vec::new();
        s.extend_from_slice(&1u16.to_be_bytes());
        s.extend_from_slice(&12u16.to_be_bytes());
        s.extend_from_slice(&0x0004u16.to_be_bytes());
        s.extend_from_slice(&0u16.to_be_bytes());
        s.extend_from_slice(&1u16.to_be_bytes());
        s.extend_from_slice(&18u16.to_be_bytes());
        s.extend_from_slice(&1u16.to_be_bytes());
        s.extend_from_slice(&1u16.to_be_bytes());
        s.extend_from_slice(&left.to_be_bytes());
        s.extend_from_slice(&1u16.to_be_bytes());
        s.extend_from_slice(&right.to_be_bytes());
        s.extend_from_slice(&val.to_be_bytes());
        s
    };

    let mut script_list = Vec::new();
    script_list.extend_from_slice(&2u16.to_be_bytes());
    script_list.extend_from_slice(b"arab");
    script_list.extend_from_slice(&14u16.to_be_bytes());
    script_list.extend_from_slice(b"latn");
    script_list.extend_from_slice(&40u16.to_be_bytes());
    script_list.extend_from_slice(&10u16.to_be_bytes());
    script_list.extend_from_slice(&1u16.to_be_bytes());
    script_list.extend_from_slice(b"URD ");
    script_list.extend_from_slice(&18u16.to_be_bytes());
    script_list.extend_from_slice(&0u16.to_be_bytes());
    script_list.extend_from_slice(&0xFFFFu16.to_be_bytes());
    script_list.extend_from_slice(&1u16.to_be_bytes());
    script_list.extend_from_slice(&1u16.to_be_bytes());
    script_list.extend_from_slice(&0u16.to_be_bytes());
    script_list.extend_from_slice(&0xFFFFu16.to_be_bytes());
    script_list.extend_from_slice(&1u16.to_be_bytes());
    script_list.extend_from_slice(&2u16.to_be_bytes());
    script_list.extend_from_slice(&4u16.to_be_bytes());
    script_list.extend_from_slice(&0u16.to_be_bytes());
    script_list.extend_from_slice(&0u16.to_be_bytes());
    script_list.extend_from_slice(&0xFFFFu16.to_be_bytes());
    script_list.extend_from_slice(&1u16.to_be_bytes());
    script_list.extend_from_slice(&0u16.to_be_bytes());

    let mut feature_list = Vec::new();
    feature_list.extend_from_slice(&3u16.to_be_bytes());
    for (i, off) in [20u16, 26u16, 32u16].iter().enumerate() {
        let _ = i;
        feature_list.extend_from_slice(b"kern");
        feature_list.extend_from_slice(&off.to_be_bytes());
    }
    for li in [0u16, 1u16, 2u16] {
        feature_list.extend_from_slice(&0u16.to_be_bytes());
        feature_list.extend_from_slice(&1u16.to_be_bytes());
        feature_list.extend_from_slice(&li.to_be_bytes());
    }

    let sub0 = build_pair_sub(1, 2, -80);
    let sub1 = build_pair_sub(1, 2, -30);
    let sub2 = build_pair_sub(1, 2, -120);

    let mut lookup_list = Vec::new();
    let l0_off = 8u16;
    let l1_off = l0_off + 8 + sub0.len() as u16;
    let l2_off = l1_off + 8 + sub1.len() as u16;
    lookup_list.extend_from_slice(&3u16.to_be_bytes());
    lookup_list.extend_from_slice(&l0_off.to_be_bytes());
    lookup_list.extend_from_slice(&l1_off.to_be_bytes());
    lookup_list.extend_from_slice(&l2_off.to_be_bytes());
    for (flag, sub) in [(0x0008u16, &sub0), (0x0000u16, &sub1), (0x0008u16, &sub2)] {
        lookup_list.extend_from_slice(&2u16.to_be_bytes());
        lookup_list.extend_from_slice(&flag.to_be_bytes());
        lookup_list.extend_from_slice(&1u16.to_be_bytes());
        lookup_list.extend_from_slice(&8u16.to_be_bytes());
        lookup_list.extend_from_slice(sub);
    }

    let sl_off = 10u16;
    let fl_off = sl_off + script_list.len() as u16;
    let ll_off = fl_off + feature_list.len() as u16;
    let mut gpos = Vec::new();
    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&0u16.to_be_bytes());
    gpos.extend_from_slice(&sl_off.to_be_bytes());
    gpos.extend_from_slice(&fl_off.to_be_bytes());
    gpos.extend_from_slice(&ll_off.to_be_bytes());
    gpos.extend_from_slice(&script_list);
    gpos.extend_from_slice(&feature_list);
    gpos.extend_from_slice(&lookup_list);

    let gk = GposKernTable::parse(&gpos, &budget).expect("parse multi-script GPOS");
    assert_eq!(gk.lookup_flags(), vec![0x0008, 0x0000, 0x0008]);

    let latn = SfntTag::from_bytes(*b"latn");
    let arab = SfntTag::from_bytes(*b"arab");
    let urd = SfntTag::from_bytes(*b"URD ");
    let cyrl = SfntTag::from_bytes(*b"cyrl");

    assert_eq!(
        gk.horizontal_kerning_for_script(&gpos, latn, None, 1, 2),
        -80
    );
    assert_eq!(
        gk.horizontal_kerning_for_script(&gpos, arab, None, 1, 2),
        -30
    );
    assert_eq!(
        gk.horizontal_kerning_for_script(&gpos, arab, Some(urd), 1, 2),
        -120
    );
    assert_eq!(gk.horizontal_kerning_for_script(&gpos, cyrl, None, 1, 2), 0);

    let gids = [1u16, 99u16, 2u16];
    let gdef_cls = |g: u16| if g == 99 { 3u16 } else { 1u16 };
    let mut adj_latn = [0i32; 3];
    gk.apply_kerning_to_glyph_slice(&gpos, latn, None, &gids, gdef_cls, &mut adj_latn);
    assert_eq!(
        adj_latn,
        [-80, 0, 0],
        "IGNORE_MARKS must skip intervening mark"
    );

    let mut adj_arab = [0i32; 3];
    gk.apply_kerning_to_glyph_slice(&gpos, arab, None, &gids, gdef_cls, &mut adj_arab);
    assert_eq!(
        adj_arab,
        [0, 0, 0],
        "LookupFlag=0 must not skip intervening mark"
    );
}

#[test]
fn cff_font_matrix_composite_point_matching_sbix_and_cbdt_work_with_fail_closed_guards() {
    let budget = SecurityBudget::strict_default();

    let encode_cff_index = |items: &[&[u8]]| -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(items.len() as u16).to_be_bytes());
        if items.is_empty() {
            return out;
        }
        out.push(2u8);
        let mut off = 1u16;
        out.extend_from_slice(&off.to_be_bytes());
        for it in items {
            off += it.len() as u16;
            out.extend_from_slice(&off.to_be_bytes());
        }
        for it in items {
            out.extend_from_slice(it);
        }
        out
    };

    let build_cff_with_matrix = |real_0005: bool| -> Vec<u8> {
        let mut cff = vec![1u8, 0, 4, 1];
        let name_idx = encode_cff_index(&[b"TestCFF"]);
        let str_idx = encode_cff_index(&[]);
        let gsubr_idx = encode_cff_index(&[]);
        let cs0: &[u8] = &[14];
        let cs1: &[u8] = &[28, 0, 200, 28, 0, 100, 21, 28, 1, 144, 6, 14];
        let cs_idx = encode_cff_index(&[cs0, cs1]);

        let mut top_dict = Vec::new();
        if real_0005 {
            top_dict.extend_from_slice(&[30, 0x0A, 0x00, 0x05, 0xFF]);
            top_dict.push(139);
            top_dict.push(139);
            top_dict.extend_from_slice(&[30, 0x0A, 0x00, 0x05, 0xFF]);
            top_dict.push(139);
            top_dict.push(139);
            top_dict.extend_from_slice(&[12, 7]);
        }
        let dummy_top_len = top_dict.len() + 6;
        let top_idx_len = 2 + 1 + 4 + dummy_top_len;
        let cs_off = (4 + name_idx.len() + top_idx_len + str_idx.len() + gsubr_idx.len()) as i32;
        top_dict.push(29);
        top_dict.extend_from_slice(&cs_off.to_be_bytes());
        top_dict.push(17);
        let top_idx = encode_cff_index(&[&top_dict]);

        cff.extend_from_slice(&name_idx);
        cff.extend_from_slice(&top_idx);
        cff.extend_from_slice(&str_idx);
        cff.extend_from_slice(&gsubr_idx);
        cff.extend_from_slice(&cs_idx);
        cff
    };

    let cff_raw = build_cff_with_matrix(true);
    let meta = CffFontMeta::parse(&cff_raw).expect("parse CFF with non-1000 FontMatrix");
    assert!((meta.font_matrix()[0] - 0.0005).abs() < 1e-9);
    let out_1000 = meta
        .decode_glyph_outline_for_upem(&cff_raw, 1, 1000)
        .expect("decode scaled CFF outline");
    assert_eq!(out_1000.min_x, 100);
    assert_eq!(out_1000.max_x, 300);
    assert_eq!(out_1000.min_y, 50);

    let g1 = build_simple_glyf(&[
        (0, 0, true),
        (100, 0, true),
        (100, 200, true),
        (0, 200, true),
    ]);
    let g2 = build_simple_glyf(&[(10, 20, true), (30, 20, true), (20, 60, true)]);

    let mut g3_point_match = Vec::new();
    g3_point_match.extend_from_slice(&(-1i16).to_be_bytes());
    g3_point_match.extend_from_slice(&0i16.to_be_bytes());
    g3_point_match.extend_from_slice(&0i16.to_be_bytes());
    g3_point_match.extend_from_slice(&200i16.to_be_bytes());
    g3_point_match.extend_from_slice(&300i16.to_be_bytes());
    g3_point_match.extend_from_slice(&(0x0023u16 | 0x0200u16).to_be_bytes());
    g3_point_match.extend_from_slice(&1u16.to_be_bytes());
    g3_point_match.extend_from_slice(&0i16.to_be_bytes());
    g3_point_match.extend_from_slice(&0i16.to_be_bytes());
    g3_point_match.extend_from_slice(&0x0000u16.to_be_bytes());
    g3_point_match.extend_from_slice(&2u16.to_be_bytes());
    g3_point_match.push(2u8);
    g3_point_match.push(0u8);
    while g3_point_match.len() % 4 != 0 {
        g3_point_match.push(0);
    }

    let mut g4_scaled_off = Vec::new();
    g4_scaled_off.extend_from_slice(&(-1i16).to_be_bytes());
    g4_scaled_off.extend_from_slice(&0i16.to_be_bytes());
    g4_scaled_off.extend_from_slice(&0i16.to_be_bytes());
    g4_scaled_off.extend_from_slice(&400i16.to_be_bytes());
    g4_scaled_off.extend_from_slice(&400i16.to_be_bytes());
    g4_scaled_off.extend_from_slice(&(0x0003u16 | 0x0008u16 | 0x0800u16).to_be_bytes());
    g4_scaled_off.extend_from_slice(&1u16.to_be_bytes());
    g4_scaled_off.extend_from_slice(&100i16.to_be_bytes());
    g4_scaled_off.extend_from_slice(&0i16.to_be_bytes());
    g4_scaled_off.extend_from_slice(&24_576i16.to_be_bytes());
    while g4_scaled_off.len() % 4 != 0 {
        g4_scaled_off.push(0);
    }

    let mut g5_recursive = Vec::new();
    g5_recursive.extend_from_slice(&(-1i16).to_be_bytes());
    g5_recursive.extend_from_slice(&[0u8; 8]);
    g5_recursive.extend_from_slice(&0x0003u16.to_be_bytes());
    g5_recursive.extend_from_slice(&5u16.to_be_bytes());
    g5_recursive.extend_from_slice(&0i16.to_be_bytes());
    g5_recursive.extend_from_slice(&0i16.to_be_bytes());
    while g5_recursive.len() % 4 != 0 {
        g5_recursive.push(0);
    }

    let (glyf, loca) = build_glyf_and_loca(&[
        Vec::new(),
        g1,
        g2,
        g3_point_match,
        g4_scaled_off,
        g5_recursive,
    ]);

    let mut sbix = Vec::new();
    sbix.extend_from_slice(&1u16.to_be_bytes());
    sbix.extend_from_slice(&1u16.to_be_bytes());
    sbix.extend_from_slice(&1u32.to_be_bytes());
    sbix.extend_from_slice(&12u32.to_be_bytes());
    sbix.extend_from_slice(&64u16.to_be_bytes());
    sbix.extend_from_slice(&72u16.to_be_bytes());
    let mut g_payloads: Vec<Vec<u8>> = vec![Vec::new(); 6];
    let mut jpg_rec = Vec::new();
    jpg_rec.extend_from_slice(&(-12i16).to_be_bytes());
    jpg_rec.extend_from_slice(&24i16.to_be_bytes());
    jpg_rec.extend_from_slice(b"jpg ");
    jpg_rec.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xD9]);
    g_payloads[1] = jpg_rec;
    let mut tiff_rec = Vec::new();
    tiff_rec.extend_from_slice(&5i16.to_be_bytes());
    tiff_rec.extend_from_slice(&(-7i16).to_be_bytes());
    tiff_rec.extend_from_slice(b"tiff");
    tiff_rec.extend_from_slice(b"II*\x00");
    g_payloads[2] = tiff_rec;
    let mut dupe_a = Vec::new();
    dupe_a.extend_from_slice(&0i16.to_be_bytes());
    dupe_a.extend_from_slice(&0i16.to_be_bytes());
    dupe_a.extend_from_slice(b"dupe");
    dupe_a.extend_from_slice(&4u16.to_be_bytes());
    g_payloads[3] = dupe_a;
    let mut dupe_b = Vec::new();
    dupe_b.extend_from_slice(&0i16.to_be_bytes());
    dupe_b.extend_from_slice(&0i16.to_be_bytes());
    dupe_b.extend_from_slice(b"dupe");
    dupe_b.extend_from_slice(&3u16.to_be_bytes());
    g_payloads[4] = dupe_b;

    let mut cur_off = 4u32 + (6 + 1) * 4;
    for rec in &g_payloads {
        sbix.extend_from_slice(&cur_off.to_be_bytes());
        cur_off += rec.len() as u32;
    }
    sbix.extend_from_slice(&cur_off.to_be_bytes());
    for rec in &g_payloads {
        sbix.extend_from_slice(rec);
    }

    let png_sig: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    let mut cbdt = Vec::new();
    cbdt.extend_from_slice(&3u16.to_be_bytes());
    cbdt.extend_from_slice(&0u16.to_be_bytes());
    let f17_off = cbdt.len() as u32;
    cbdt.extend_from_slice(&[64u8, 64, 2, 58, 68]);
    cbdt.extend_from_slice(&(png_sig.len() as u32).to_be_bytes());
    cbdt.extend_from_slice(png_sig);
    let f17_end = cbdt.len() as u32;

    let f18_off = cbdt.len() as u32;
    cbdt.extend_from_slice(&[48u8, 48, 1, 44, 50, 0, 0, 48]);
    cbdt.extend_from_slice(&(png_sig.len() as u32).to_be_bytes());
    cbdt.extend_from_slice(png_sig);
    let f18_end = cbdt.len() as u32;

    let f19_off = cbdt.len() as u32;
    cbdt.extend_from_slice(&(png_sig.len() as u32).to_be_bytes());
    cbdt.extend_from_slice(png_sig);
    let f19_size = cbdt.len() as u32 - f19_off;

    let mut cblc = Vec::new();
    cblc.extend_from_slice(&3u16.to_be_bytes());
    cblc.extend_from_slice(&0u16.to_be_bytes());
    cblc.extend_from_slice(&1u32.to_be_bytes());
    let idx_arr_off = 56u32;
    let mut bsize = vec![0u8; 48];
    bsize[0..4].copy_from_slice(&idx_arr_off.to_be_bytes());
    bsize[8..12].copy_from_slice(&3u32.to_be_bytes());
    bsize[16] = 60u8;
    bsize[17] = (-12i8) as u8;
    bsize[40..42].copy_from_slice(&1u16.to_be_bytes());
    bsize[42..44].copy_from_slice(&3u16.to_be_bytes());
    bsize[44] = 64;
    bsize[45] = 64;
    bsize[46] = 32;
    bsize[47] = 1;
    cblc.extend_from_slice(&bsize);

    let sub1_rel = 24u32;
    let sub2_rel = sub1_rel + 16;
    let sub3_rel = sub2_rel + 12;
    cblc.extend_from_slice(&1u16.to_be_bytes());
    cblc.extend_from_slice(&1u16.to_be_bytes());
    cblc.extend_from_slice(&sub1_rel.to_be_bytes());
    cblc.extend_from_slice(&2u16.to_be_bytes());
    cblc.extend_from_slice(&2u16.to_be_bytes());
    cblc.extend_from_slice(&sub2_rel.to_be_bytes());
    cblc.extend_from_slice(&3u16.to_be_bytes());
    cblc.extend_from_slice(&3u16.to_be_bytes());
    cblc.extend_from_slice(&sub3_rel.to_be_bytes());

    cblc.extend_from_slice(&1u16.to_be_bytes());
    cblc.extend_from_slice(&17u16.to_be_bytes());
    cblc.extend_from_slice(&f17_off.to_be_bytes());
    cblc.extend_from_slice(&0u32.to_be_bytes());
    cblc.extend_from_slice(&(f17_end - f17_off).to_be_bytes());

    cblc.extend_from_slice(&3u16.to_be_bytes());
    cblc.extend_from_slice(&18u16.to_be_bytes());
    cblc.extend_from_slice(&f18_off.to_be_bytes());
    cblc.extend_from_slice(&0u16.to_be_bytes());
    cblc.extend_from_slice(&((f18_end - f18_off) as u16).to_be_bytes());

    cblc.extend_from_slice(&2u16.to_be_bytes());
    cblc.extend_from_slice(&19u16.to_be_bytes());
    cblc.extend_from_slice(&f19_off.to_be_bytes());
    cblc.extend_from_slice(&f19_size.to_be_bytes());
    cblc.extend_from_slice(&[32u8, 32, 0, 30, 32, 0, 0, 32]);

    let sfnt = assemble_sfnt_binary(
        vec![
            (SfntTag::CBDT, cbdt.clone()),
            (SfntTag::CBLC, cblc.clone()),
            (
                SfntTag::CMAP,
                build_cmap12(&[(65, 1), (66, 2), (67, 3), (68, 4), (69, 5)]),
            ),
            (SfntTag::GLYF, glyf),
            (SfntTag::HEAD, build_head(1000, true)),
            (SfntTag::HHEA, build_hhea(800, -200, 0, 6)),
            (
                SfntTag::HMTX,
                build_hmtx(&[(500, 0), (620, 10), (300, 5), (1000, 0), (500, 0), (500, 0)]),
            ),
            (SfntTag::LOCA, loca),
            (SfntTag::MAXP, build_maxp(6)),
            (SfntTag::SBIX, sbix),
        ],
        false,
    );

    let face = FontFace::from_vec(sfnt, 0, &budget).expect("parse P2-3 edge-case font");

    let pm_out = face
        .extract_design_outline(3)
        .expect("point-matched compound");
    assert!(pm_out.is_compound);
    assert_eq!(pm_out.contour_count, 2);
    assert_eq!(
        pm_out.max_x, 120,
        "accent matched to (100,200) must reach x=120"
    );
    assert_eq!(
        pm_out.max_y, 240,
        "accent matched to (100,200) must reach y=240"
    );

    let sc_out = face
        .extract_design_outline(4)
        .expect("SCALED_COMPONENT_OFFSET compound");
    assert_eq!(sc_out.min_x, 150, "dx=100 * scale 1.5 must yield min_x=150");
    assert_eq!(sc_out.max_x, 300, "(100 + 100) * 1.5 = 300");

    assert!(matches!(
        face.extract_design_outline(5),
        Err(FontError::OutlineRecursionLimitExceeded(_))
    ));

    let jpg_meta = face
        .extract_sbix_strike_metadata(1, 64)
        .expect("sbix jpg metadata");
    assert_eq!(jpg_meta.origin_offset_x, -12);
    assert_eq!(jpg_meta.origin_offset_y, 24);
    assert_eq!(jpg_meta.format, SbixGraphicFormat::Jpeg);
    assert_eq!(jpg_meta.ppem, 64);

    let tiff_meta = face
        .extract_sbix_strike_metadata(2, 64)
        .expect("sbix tiff metadata");
    assert_eq!(tiff_meta.origin_offset_x, 5);
    assert_eq!(tiff_meta.origin_offset_y, -7);
    assert_eq!(tiff_meta.format, SbixGraphicFormat::Tiff);

    assert!(
        face.extract_sbix_strike_metadata(3, 64).is_none(),
        "cyclic sbix dupe reference must fail closed without stack overflow"
    );

    assert!(face.has_cbdt_bitmaps());
    assert!(face.has_color_glyph(1));
    let b17 = face
        .extract_cbdt_bitmap(1, 64, &budget)
        .expect("CBDT fmt 17")
        .expect("glyph 1 PNG");
    assert_eq!(b17.image_format, 17);
    assert_eq!(b17.width, 64);
    assert_eq!(b17.png_payload, png_sig);

    let b18 = face
        .extract_cbdt_bitmap(2, 64, &budget)
        .expect("CBDT fmt 18")
        .expect("glyph 2 PNG");
    assert_eq!(b18.image_format, 18);
    assert_eq!(b18.width, 48);

    let b19 = face
        .extract_cbdt_bitmap(3, 64, &budget)
        .expect("CBDT fmt 19")
        .expect("glyph 3 PNG");
    assert_eq!(b19.image_format, 19);
    assert_eq!(b19.width, 32);

    let mut huge_cbdt = cbdt.clone();
    huge_cbdt[f17_off as usize + 5..f17_off as usize + 9]
        .copy_from_slice(&(0x1000_0000u32).to_be_bytes());
    let cbdt_tbl = CbdtCblcTable::parse(&cblc, &huge_cbdt, &budget).expect("parse CBLC header");
    assert!(
        cbdt_tbl
            .extract_png_glyph(&cblc, &huge_cbdt, 1, 64, &budget)
            .is_err(),
        "huge CBDT strike dataLen must fail closed under SecurityBudget"
    );

    let mut bad_gvar = vec![0u8; 24];
    bad_gvar[0..2].copy_from_slice(&1u16.to_be_bytes());
    bad_gvar[4..6].copy_from_slice(&1u16.to_be_bytes());
    bad_gvar[6..8].copy_from_slice(&5000u16.to_be_bytes());
    bad_gvar[12..14].copy_from_slice(&1u16.to_be_bytes());
    assert!(GvarTable::parse(&bad_gvar).is_err());
}

#[test]
fn opsz_and_wght_variation_coords_normalize_together() {
    let budget = SecurityBudget::strict_default();
    let fvar = build_fvar(&[
        (SfntTag::from_bytes(*b"wght"), 100.0, 400.0, 900.0),
        (SfntTag::from_bytes(*b"opsz"), 8.0, 14.0, 72.0),
    ]);
    let sfnt = assemble_sfnt_binary(
        vec![
            (SfntTag::CMAP, build_cmap12(&[(65, 1)])),
            (SfntTag::FVAR, fvar),
            (SfntTag::HEAD, build_head(1000, true)),
            (SfntTag::HHEA, build_hhea(800, -200, 0, 2)),
            (SfntTag::HMTX, build_hmtx(&[(500, 0), (600, 10)])),
            (SfntTag::MAXP, build_maxp(2)),
        ],
        false,
    );
    let face = FontFace::from_vec(sfnt, 0, &budget).expect("parse wght+opsz font");
    let opsz_only = face.with_optical_size_variation(72.0).expect("opsz=72");
    assert_eq!(opsz_only.normalized_coords_q14(), &[0, 16_384]);

    let both = face
        .with_weight_and_optical_size(900.0, 8.0)
        .expect("wght=900 opsz=8");
    assert_eq!(both.normalized_coords_q14(), &[16_384, -16_384]);

    let mut reg = FontRegistry::new();
    let fid = reg.register_face(face);
    reg.add_alias("TestOptical", fid);
    let (_, sized) = reg
        .resolve_font_style_for_size("TestOptical", true, false, false, 72.0)
        .expect("resolve with optical size");
    assert_eq!(sized.normalized_coords_q14()[1], 16_384);
}
