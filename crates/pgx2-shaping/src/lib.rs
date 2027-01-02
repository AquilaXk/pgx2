#![forbid(unsafe_code)]

//! OpenType GSUB/GPOS/BiDi/CJK shaping engine, vertical writing mode, and word shaping cache.

mod bidi;
mod complex_scripts;
mod gpos;
mod gsub;
mod hyphen_justify;
mod linebreak;
mod otl_common;
mod shaper;
mod unicode_props;
mod vertical;

#[doc(hidden)]
pub use bidi::ParagraphDirection;
#[doc(hidden)]
pub use bidi::{bidi_mirror_char, BidiClass, BidiParagraph, VisualBidiRun};
#[doc(hidden)]
pub use complex_scripts::{
    compose_hangul_nfd_preserving_utf16, compose_nfd_with_filter_preserving_utf16,
    compute_cjk_optical_spacings_q26, decompose_hangul_syllable_nfd, CjkOpticalSpacingConfig,
    NormalizedTextMapping, YakumonoClass,
};
#[doc(hidden)]
pub use gpos::{apply_gpos_table, apply_gpos_table_with_budget, GlyphPosAdjust};
#[doc(hidden)]
pub use gsub::{apply_gsub_table, ShapingSlot};
#[doc(hidden)]
pub use hyphen_justify::{
    find_word_hyphenation_points, justify_shaped_line_in_place, justify_shaped_line_multi_priority,
    HyphenBreakCandidate, JustificationPriority, JustifiedGlyphPosition,
};
#[doc(hidden)]
pub use linebreak::{
    analyze_line_break_opportunities, materialize_line_with_soft_hyphens, query_pair_break,
    solve_knuth_plass_breaks, solve_knuth_plass_breaks_with_soft_hyphens, BreakClass, BreakKind,
    CjkLineWrapPolicy, OptimalBreakSegment, PairBreakRule, SoftHyphenBreakSegment,
};
#[doc(hidden)]
pub use otl_common::{
    class_of_inline, coverage_index_inline, ClassDefTable, ClassRange, CoverageRange,
    CoverageTable, GdefTable, GlyphClass, LookupFlags, LookupRecordMeta, OtlHeader,
};
#[doc(hidden)]
pub use shaper::ShapingWordCache;
#[doc(hidden)]
pub use shaper::{OpenTypeFeatureSet, ShapedGlyph, ShapedLine, TextShaper};
#[doc(hidden)]
pub use unicode_props::Script;
#[doc(hidden)]
pub use unicode_props::{
    compute_arabic_joining_forms, resolve_script_runs, segment_grapheme_clusters,
    ArabicJoiningType, ArabicPositionalForm, GraphemeClusterSpan, GraphemeProp,
    VerticalOrientation,
};
pub use vertical::WritingMode;
#[doc(hidden)]
pub use vertical::{
    layout_vertical_paragraph, render_vertical_layout_svg, VerticalColumn, VerticalGlyphPlacement,
    VerticalLayoutParams, VerticalLayoutResult, VerticalPositionedGlyph,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::{Q26Pt, SecurityBudget};
    use pgx2_font::FontFace;
    use std::path::Path;

    #[test]
    fn uax29_grapheme_clusters_fuse_hangul_jamo_zwj_emoji_and_flags() {
        let s = "한\u{1100}\u{1161}\u{11A8}e\u{0301}🇰🇷👨\u{200D}💻";
        let clusters = segment_grapheme_clusters(s, 0);
        assert_eq!(clusters.len(), 5);
        assert_eq!(clusters[0].utf16_len, 1);
        assert_eq!(clusters[1].utf16_len, 3);
        assert_eq!(clusters[2].utf16_len, 2);
        assert_eq!(clusters[3].utf16_len, 4);
        assert_eq!(clusters[4].utf16_len, 5);
    }

    #[test]
    fn uax9_bidi_paired_brackets_and_mixed_korean_arabic_numbers_reorder_cleanly() {
        let text = "한글 (العربية 123) 테스트";
        let chars: Vec<char> = text.chars().collect();
        let bidi = BidiParagraph::analyze(&chars, ParagraphDirection::Auto);
        assert_eq!(bidi.base_level, 0);
        let vruns = bidi.visual_runs(0, chars.len());
        assert!(vruns.len() >= 3);
        assert!(vruns.iter().any(|r| r.is_rtl()));
        assert_eq!(bidi_mirror_char('('), Some(')'));

        let forms = compute_arabic_joining_forms(&['س', 'ل', 'ا', 'م']);
        assert_eq!(
            forms,
            vec![
                ArabicPositionalForm::Initial,
                ArabicPositionalForm::Medial,
                ArabicPositionalForm::Final,
                ArabicPositionalForm::Isolated,
            ]
        );
    }

    #[test]
    fn uax14_kinsoku_prohibits_line_start_closing_punctuation_and_solves_knuth_plass() {
        let sample = "순수 Rust 조판, 『세로쓰기』!";
        let brks = analyze_line_break_opportunities(sample, CjkLineWrapPolicy::CjkStrictKinsoku);
        let chars: Vec<char> = sample.chars().collect();
        for (idx, &ch) in chars.iter().enumerate().skip(1) {
            if matches!(ch, ',' | '』' | '!') {
                assert_eq!(
                    brks[idx - 1],
                    BreakKind::Prohibited,
                    "kinsoku violated before {:?}",
                    ch
                );
            }
            if ch == '『' {
                assert_eq!(
                    brks[idx],
                    BreakKind::Prohibited,
                    "kinsoku violated after opening bracket"
                );
            }
        }

        let advs: Vec<i32> = chars
            .iter()
            .map(|&c| if c == ' ' { 240 } else { 720 })
            .collect();
        let spaces: Vec<bool> = chars.iter().map(|&c| c == ' ').collect();
        let segs = solve_knuth_plass_breaks(&advs, &spaces, &brks, 5000);
        assert!(segs.len() >= 2);
        assert_eq!(segs.last().unwrap().end_idx, chars.len());
    }

    #[test]
    fn live_shaper_applies_bundled_carlito_kerning_and_word_cache() {
        let budget = SecurityBudget::strict_default();
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("fonts")
            .join("Carlito-Regular.ttf");
        if bundled.exists() {
            let face = FontFace::load_path(&bundled, 0, &budget).unwrap();
            let mut cache = ShapingWordCache::new();
            let feats = OpenTypeFeatureSet::standard_horizontal();
            let line = TextShaper::shape_line_single_face(
                "AVATAR AVATAR",
                0,
                &face,
                Q26Pt::from_int_pt(24),
                &feats,
                ParagraphDirection::LeftToRight,
                &mut cache,
            );
            assert!(
                line.word_cache_hits >= 1,
                "expected repeated word cache hit on bundled Carlito"
            );
            assert!(line.total_advance.0 > 0);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn live_shaper_applies_opentype_kerning_ligatures_word_cache_and_vertical_layout() {
        let budget = SecurityBudget::strict_default();

        let times_path = Path::new("/System/Library/Fonts/Supplemental/Times New Roman.ttf");
        if times_path.exists() {
            let face = FontFace::load_path(times_path, 0, &budget).unwrap();
            let mut cache = ShapingWordCache::new();
            let feats_on = OpenTypeFeatureSet::standard_horizontal();
            let mut feats_off = OpenTypeFeatureSet::standard_horizontal();
            feats_off.set_bit(OpenTypeFeatureSet::BIT_KERN, false);

            let line_kern = TextShaper::shape_line_single_face(
                "AVATAR AVATAR",
                0,
                &face,
                Q26Pt::from_int_pt(24),
                &feats_on,
                ParagraphDirection::LeftToRight,
                &mut cache,
            );
            assert!(
                line_kern.word_cache_hits >= 1,
                "expected repeated word cache hit"
            );

            let mut cache2 = ShapingWordCache::new();
            let line_unkern = TextShaper::shape_line_single_face(
                "AVATAR AVATAR",
                0,
                &face,
                Q26Pt::from_int_pt(24),
                &feats_off,
                ParagraphDirection::LeftToRight,
                &mut cache2,
            );
            assert!(
                line_kern.total_advance.0 < line_unkern.total_advance.0,
                "expected GPOS/kern AVATAR {} < unkerned {}",
                line_kern.total_advance.0,
                line_unkern.total_advance.0
            );
        }

        let helv_path = Path::new("/System/Library/Fonts/Helvetica.ttc");
        if helv_path.exists() {
            let helv = FontFace::load_preferred_face(helv_path, "Helvetica", &budget).unwrap();
            let mut cache = ShapingWordCache::new();
            let feats = OpenTypeFeatureSet::standard_horizontal();
            let shaped_fi = TextShaper::shape_line_single_face(
                "office",
                0,
                &helv,
                Q26Pt::from_int_pt(18),
                &feats,
                ParagraphDirection::LeftToRight,
                &mut cache,
            );
            assert!(
                shaped_fi.glyphs.len() <= 5,
                "expected AAT morx fi/ffi ligature in Helvetica 'office', got {} glyphs",
                shaped_fi.glyphs.len()
            );
        }

        let sd_path = Path::new("/System/Library/Fonts/AppleSDGothicNeo.ttc");
        if sd_path.exists() {
            let sd = FontFace::load_preferred_face(sd_path, "AppleSDGothicNeo-Regular", &budget)
                .unwrap();
            let vres = layout_vertical_paragraph(
                "세로쓰기 「25년」 조판",
                0,
                &sd,
                None,
                &VerticalLayoutParams {
                    mode: WritingMode::VerticalRl,
                    font_size: Q26Pt::from_int_pt(14),
                    start_x: Q26Pt::from_int_pt(500),
                    top_y: Q26Pt::from_int_pt(60),
                    max_column_height: Q26Pt::from_int_pt(90),
                    column_width: Q26Pt::from_int_pt(22),
                    column_gap: Q26Pt::from_int_pt(10),
                    enable_tate_chu_yoko_2digit: true,
                },
            );
            assert!(vres.columns.len() >= 2);
            assert!(vres.columns[1].center_x.0 < vres.columns[0].center_x.0);
            assert!(vres
                .columns
                .iter()
                .flat_map(|c| &c.glyphs)
                .any(|g| matches!(
                    g.placement,
                    VerticalGlyphPlacement::TateChuYoko { digits: 2 }
                )));
            let svg = render_vertical_layout_svg(&vres, &sd, Q26Pt::from_int_pt(14), 96, true);
            assert!(svg.contains("<path "));
        }
    }
}
