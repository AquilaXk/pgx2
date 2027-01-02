#![forbid(unsafe_code)]

//! Pure-Rust SFNT/TrueType/OpenType/TTC font parser, outline decoder, `sbix` bitmap cache, and registry.

mod aat;
mod cff;
mod cmap;
mod colr_cpal;
mod fallback_metrics;
mod gpos_kern;
mod gvar_subset;
mod metrics;
mod outline;
mod registry;
mod sfnt;
mod truetype;
mod varfont;

#[doc(hidden)]
pub use aat::{KernPair, KernTable, KerxTable, MorxTable};
#[doc(hidden)]
pub use cff::{CffFontMeta, CffIndex};
#[doc(hidden)]
pub use cmap::{
    CmapGroup12, CmapSegment4, GlyphMap, UvsDefaultRange, UvsLookup, UvsNonDefaultMap,
    UvsSelectorRecord,
};
#[doc(hidden)]
pub use colr_cpal::{
    BgraColorRecord, CbdtCblcTable, CbdtGlyphBitmap, CbdtStrikeInfo, ColoredOutlineLayer,
    ColrLayerRecord, ColrTable, CpalTable, SbixGlyphBitmap, SbixGraphicFormat, SbixStrikeGlyphMeta,
    SbixStrikeInfo, SbixTable,
};
#[doc(hidden)]
pub use fallback_metrics::{
    fallback_glyph_metrics, synthesize_fallback_design_outline, FallbackGlyphMetrics,
};
#[doc(hidden)]
pub use gpos_kern::GposKernTable;
#[doc(hidden)]
pub use gvar_subset::{assemble_sfnt_binary, GvarTable};
#[doc(hidden)]
pub use metrics::{
    HeadTable, HheaTable, HmtxTable, MaxpTable, NameTable, Os2Table, PostTable, TrakTable,
    TrakTrackEntry, UnicodeRangeMask128, VheaTable, VmtxTable, VorgTable,
};
#[doc(hidden)]
pub use outline::GlyphOutline;
#[doc(hidden)]
pub use outline::{DesignGlyphOutline, DesignOutlineCmd, DesignPoint, OutlineCommand};
#[doc(hidden)]
pub use registry::{
    canonical_font_key, substitute_font_metrics, ColorGlyphMetricsQ26, CoreTextVerticalMetrics,
    FallbackScriptGroup, SubstituteFontMetrics,
};
pub use registry::{FontFace, FontRegistry};
pub use sfnt::FontError;
#[doc(hidden)]
pub use sfnt::SfntTag;
#[doc(hidden)]
pub use sfnt::{
    be_i16_at, be_i32_at, be_u16_at, be_u24_at, be_u32_at, compute_sfnt_table_checksum,
    BinaryCursor, FontTableBitmask64, SfntDirectory, SfntFlavor, SfntTableRecord, TtcDirectory,
};
#[doc(hidden)]
pub use truetype::{decode_truetype_glyph, LocaFormat, LocaTable};
#[doc(hidden)]
pub use varfont::{AvarTable, FvarTable, HvarTable, NamedVariationInstance, VariationAxis};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::{PointQ26, Q26Pt, SecurityBudget};

    fn build_synthetic_truetype_font() -> Vec<u8> {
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
        hhea[8..10].copy_from_slice(&90i16.to_be_bytes());
        hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
        hhea[34..36].copy_from_slice(&3u16.to_be_bytes());

        let mut maxp = vec![0u8; 32];
        maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&3u16.to_be_bytes());

        let mut hmtx = Vec::new();
        for &(adv, lsb) in &[(500u16, 0i16), (620u16, 40i16), (920u16, 50i16)] {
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
        cmap.extend_from_slice(&0xAC00u32.to_be_bytes());
        cmap.extend_from_slice(&0xAC00u32.to_be_bytes());
        cmap.extend_from_slice(&2u32.to_be_bytes());

        let mut glyf1 = Vec::new();
        glyf1.extend_from_slice(&1i16.to_be_bytes());
        glyf1.extend_from_slice(&40i16.to_be_bytes());
        glyf1.extend_from_slice(&0i16.to_be_bytes());
        glyf1.extend_from_slice(&580i16.to_be_bytes());
        glyf1.extend_from_slice(&700i16.to_be_bytes());
        glyf1.extend_from_slice(&2u16.to_be_bytes());
        glyf1.extend_from_slice(&0u16.to_be_bytes());
        glyf1.extend_from_slice(&[0x01, 0x01, 0x01]);
        for &dx in &[40i16, 270i16, 270i16] {
            glyf1.extend_from_slice(&dx.to_be_bytes());
        }
        for &dy in &[0i16, 700i16, -700i16] {
            glyf1.extend_from_slice(&dy.to_be_bytes());
        }
        while glyf1.len() % 4 != 0 {
            glyf1.push(0);
        }

        let mut glyf2 = Vec::new();
        glyf2.extend_from_slice(&(-1i16).to_be_bytes());
        glyf2.extend_from_slice(&40i16.to_be_bytes());
        glyf2.extend_from_slice(&0i16.to_be_bytes());
        glyf2.extend_from_slice(&880i16.to_be_bytes());
        glyf2.extend_from_slice(&700i16.to_be_bytes());
        glyf2.extend_from_slice(&0x0003u16.to_be_bytes());
        glyf2.extend_from_slice(&1u16.to_be_bytes());
        glyf2.extend_from_slice(&300i16.to_be_bytes());
        glyf2.extend_from_slice(&0i16.to_be_bytes());
        while glyf2.len() % 4 != 0 {
            glyf2.push(0);
        }

        let mut glyf = Vec::new();
        let off0 = 0u32;
        let off1 = 0u32;
        glyf.extend_from_slice(&glyf1);
        let off2 = glyf.len() as u32;
        glyf.extend_from_slice(&glyf2);
        let off3 = glyf.len() as u32;

        let mut loca = Vec::new();
        for o in [off0, off1, off2, off3] {
            loca.extend_from_slice(&o.to_be_bytes());
        }

        let mut kern = Vec::new();
        kern.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        kern.extend_from_slice(&1u32.to_be_bytes());
        kern.extend_from_slice(&22u32.to_be_bytes());
        kern.extend_from_slice(&0u16.to_be_bytes());
        kern.extend_from_slice(&0u16.to_be_bytes());
        kern.extend_from_slice(&1u16.to_be_bytes());
        kern.extend_from_slice(&6u16.to_be_bytes());
        kern.extend_from_slice(&0u16.to_be_bytes());
        kern.extend_from_slice(&0u16.to_be_bytes());
        kern.extend_from_slice(&1u16.to_be_bytes());
        kern.extend_from_slice(&1u16.to_be_bytes());
        kern.extend_from_slice(&(-45i16).to_be_bytes());

        let tables: Vec<(SfntTag, Vec<u8>)> = vec![
            (SfntTag::CMAP, cmap),
            (SfntTag::GLYF, glyf),
            (SfntTag::HEAD, head),
            (SfntTag::HHEA, hhea),
            (SfntTag::HMTX, hmtx),
            (SfntTag::KERN, kern),
            (SfntTag::LOCA, loca),
            (SfntTag::MAXP, maxp),
        ];

        let num_tables = tables.len() as u16;
        let mut out = Vec::new();
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&num_tables.to_be_bytes());
        out.extend_from_slice(&128u16.to_be_bytes());
        out.extend_from_slice(&3u16.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());

        let dir_end = 12 + (tables.len() * 16);
        out.resize(dir_end, 0);

        for (i, (tag, payload)) in tables.iter().enumerate() {
            while out.len() % 4 != 0 {
                out.push(0);
            }
            let off = out.len() as u32;
            let len = payload.len() as u32;
            let csum = compute_sfnt_table_checksum(payload, *tag == SfntTag::HEAD);
            out.extend_from_slice(payload);
            let rec = 12 + i * 16;
            out[rec..rec + 4].copy_from_slice(&tag.to_bytes());
            out[rec + 4..rec + 8].copy_from_slice(&csum.to_be_bytes());
            out[rec + 8..rec + 12].copy_from_slice(&off.to_be_bytes());
            out[rec + 12..rec + 16].copy_from_slice(&len.to_be_bytes());
        }
        out
    }

    #[test]
    fn synthetic_truetype_simple_compound_and_apple_kern_decode_cleanly() {
        let raw = build_synthetic_truetype_font();
        let budget = SecurityBudget::strict_default();
        let face = FontFace::from_vec(raw, 0, &budget).expect("parse synthetic font");
        assert!(face.table_mask().has_truetype_outlines());
        assert!(face.table_mask().has(SfntTag::KERN));
        assert_eq!(face.verify_table_checksum(SfntTag::HMTX), Some(true));

        let gid_a = face.glyph_id('A');
        let gid_ga = face.glyph_id('가');
        assert_eq!(gid_a, 1);
        assert_eq!(gid_ga, 2);
        assert_eq!(face.pair_kerning_units(gid_a, gid_a), -45);

        let out_a = face
            .extract_scaled_outline(gid_a, Q26Pt::from_int_pt(12), PointQ26::default(), false)
            .unwrap();
        assert_eq!(out_a.contour_count, 1);
        assert!(!out_a.is_compound);
        assert!(!out_a.to_svg_path_d(96).is_empty());

        let out_ga = face
            .extract_scaled_outline(gid_ga, Q26Pt::from_int_pt(12), PointQ26::default(), false)
            .unwrap();
        assert!(out_ga.is_compound);
        assert_eq!(out_ga.contour_count, 1);
        assert!(out_ga.bounds.min_x.0 > out_a.bounds.min_x.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parses_live_macos_cff_cid_truetype_aat_and_variable_fonts_when_present() {
        use std::path::Path;
        let budget = SecurityBudget::strict_default();

        let sd_path = Path::new("/System/Library/Fonts/AppleSDGothicNeo.ttc");
        if sd_path.exists() {
            let sd = FontFace::load_preferred_face(sd_path, "AppleSDGothicNeo-Regular", &budget)
                .expect("load AppleSDGothicNeo");
            assert_eq!(sd.flavor(), SfntFlavor::OpenTypeCff);
            assert!(sd.table_mask().has_cff_outlines());
            assert!(sd.table_mask().has_vertical_metrics());
            let gid_kor = sd.glyph_id('한');
            assert!(gid_kor > 0);
            assert!(sd.glyph_vertical_advance_units(gid_kor) > 0);
            assert!(sd.glyph_vert_origin_y_units(gid_kor) > 0);
            let kor_outline = sd
                .extract_scaled_outline(
                    gid_kor,
                    Q26Pt::from_int_pt(14),
                    PointQ26::from_pt_f32(20.0, 40.0),
                    false,
                )
                .expect("decode CID CFF Hangul outline");
            assert!(kor_outline.contour_count >= 2);
            assert!(kor_outline.bounds.width().0 > 0);
            assert!(kor_outline.to_svg_path_d(96).starts_with('M'));
        }

        let helv_path = Path::new("/System/Library/Fonts/Helvetica.ttc");
        if helv_path.exists() {
            let helv = FontFace::load_preferred_face(helv_path, "Helvetica", &budget)
                .expect("load Helvetica");
            assert!(helv.table_mask().has_truetype_outlines());
            assert!(helv.table_mask().has_aat_layout());
            let gid_a = helv.glyph_id('A');
            let gid_v = helv.glyph_id('V');
            assert!(gid_a > 0 && gid_v > 0);
            let kern_av = helv.pair_kerning_units(gid_a, gid_v);
            assert!(
                kern_av < 0,
                "expected negative AV kerning in Helvetica, got {}",
                kern_av
            );
            let out_a = helv
                .extract_scaled_outline(gid_a, Q26Pt::from_int_pt(16), PointQ26::default(), false)
                .expect("decode Helvetica A outline");
            assert!(out_a.contour_count >= 2);
        }

        let sf_path = Path::new("/System/Library/Fonts/SFNS.ttf");
        if sf_path.exists() {
            let sf_light = FontFace::load_path(sf_path, 0, &budget)
                .expect("load SFNS")
                .with_variation_coords(&[(SfntTag::from_bytes(*b"wght"), 200.0)]);
            let sf_black = FontFace::load_path(sf_path, 0, &budget)
                .expect("load SFNS")
                .with_variation_coords(&[(SfntTag::from_bytes(*b"wght"), 900.0)]);
            assert!(sf_light.table_mask().is_variable_font());
            let gid_h = sf_light.glyph_id('H');
            let adv_light = sf_light.glyph_advance_units(gid_h);
            let adv_black = sf_black.glyph_advance_units(gid_h);
            assert!(
                adv_black > adv_light,
                "expected HVAR heavy advance {} > light advance {}",
                adv_black,
                adv_light
            );
        }
    }
}
