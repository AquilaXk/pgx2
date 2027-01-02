#![forbid(unsafe_code)]

//! Comprehensive tests for BiDi, Arabic joining, Hangul NFD/NFC, CJK optical spacing,
//! UAX #14/#29 segmentation, Knuth-Plass breaking, justification, hyphenation, and vertical layout.

use pgx2_contracts::{Q26Pt, SecurityBudget};
use pgx2_font::{FontRegistry, SfntTag};
use pgx2_shaping::*;

#[test]
fn bidi_mirror_covers_standard_bracket_pairs_and_non_brackets() {
    let pairs = [
        ('(', ')'),
        (')', '('),
        ('[', ']'),
        (']', '['),
        ('{', '}'),
        ('}', '{'),
        ('<', '>'),
        ('>', '<'),
        ('«', '»'),
        ('»', '«'),
    ];
    for (a, b) in pairs {
        assert_eq!(bidi_mirror_char(a), Some(b));
    }
    assert_eq!(bidi_mirror_char('A'), None);
    assert_eq!(bidi_mirror_char('한'), None);
    assert_eq!(bidi_mirror_char(' '), None);
}

#[test]
fn bidi_paragraph_respects_explicit_ltr_rtl_and_auto_base_directions() {
    let hebrew: Vec<char> = "שלום עולם 2026".chars().collect();
    let auto_rtl = BidiParagraph::analyze(&hebrew, ParagraphDirection::Auto);
    assert_eq!(auto_rtl.base_level, 1);

    let forced_ltr = BidiParagraph::analyze(&hebrew, ParagraphDirection::LeftToRight);
    assert_eq!(forced_ltr.base_level, 0);

    let latin: Vec<char> = "Pure Rust typography".chars().collect();
    let auto_ltr = BidiParagraph::analyze(&latin, ParagraphDirection::Auto);
    assert_eq!(auto_ltr.base_level, 0);

    let forced_rtl = BidiParagraph::analyze(&latin, ParagraphDirection::RightToLeft);
    assert_eq!(forced_rtl.base_level, 1);
}

#[test]
fn bidi_visual_runs_preserve_character_coverage_on_mixed_scripts() {
    let text = "Intro مرحبا (123) 한글 שלום end.";
    let chars: Vec<char> = text.chars().collect();
    let bidi = BidiParagraph::analyze(&chars, ParagraphDirection::Auto);
    let runs = bidi.visual_runs(0, chars.len());
    let total_chars: usize = runs.iter().map(|r| r.logical_end - r.logical_start).sum();
    assert_eq!(total_chars, chars.len());
    assert!(runs.iter().any(|r| r.is_rtl()));
    assert!(runs.iter().any(|r| !r.is_rtl()));
}

#[test]
fn bidi_empty_and_neutral_only_inputs_do_not_panic() {
    let empty: Vec<char> = Vec::new();
    let p0 = BidiParagraph::analyze(&empty, ParagraphDirection::Auto);
    assert!(p0.visual_runs(0, 0).is_empty());

    let digits: Vec<char> = "12345 - 67890".chars().collect();
    let p1 = BidiParagraph::analyze(&digits, ParagraphDirection::Auto);
    assert_eq!(p1.base_level, 0);
    assert_eq!(p1.visual_runs(0, digits.len()).len(), 1);
}

#[test]
fn arabic_joining_handles_dual_right_non_joining_and_transparent_marks() {
    let chars: Vec<char> = vec!['ب', '\u{064E}', 'ت', 'ر', 'ك'];
    let forms = compute_arabic_joining_forms(&chars);
    assert_eq!(forms.len(), 5);
    assert_eq!(forms[0], ArabicPositionalForm::Initial);
    assert_eq!(forms[2], ArabicPositionalForm::Medial);
    assert_eq!(forms[3], ArabicPositionalForm::Final);
    assert_eq!(forms[4], ArabicPositionalForm::Isolated);
}

#[test]
fn arabic_joining_isolated_single_and_empty() {
    assert!(compute_arabic_joining_forms(&[]).is_empty());
    assert_eq!(
        compute_arabic_joining_forms(&['م']),
        vec![ArabicPositionalForm::Isolated]
    );
    assert_eq!(
        compute_arabic_joining_forms(&['ا', 'ب']),
        vec![
            ArabicPositionalForm::Isolated,
            ArabicPositionalForm::Isolated
        ]
    );
}

#[test]
fn hangul_nfd_decomposition_and_composition_roundtrip_all_patterns() {
    let samples = ["가", "각", "한", "글", "힣", "뷁", "갂"];
    for s in samples {
        let ch = s.chars().next().unwrap();
        let parts = decompose_hangul_syllable_nfd(ch);
        assert!(parts[0].is_some() && parts[1].is_some());
        let mut nfd = String::new();
        for p in parts.into_iter().flatten() {
            nfd.push(p);
        }
        let mapped = compose_hangul_nfd_preserving_utf16(&nfd, 0);
        assert_eq!(mapped.normalized, s);
        assert_eq!(mapped.char_to_source_utf16.len(), 1);
    }
    assert_eq!(decompose_hangul_syllable_nfd('A'), [Some('A'), None, None]);
    assert_eq!(
        decompose_hangul_syllable_nfd('ㄱ'),
        [Some('ㄱ'), None, None]
    );
}

#[test]
fn hangul_nfd_composition_preserves_utf16_origins_across_surrogates() {
    let input = "😀\u{1112}\u{1161}\u{11AB}X\u{1100}\u{1161}";
    let mapped = compose_hangul_nfd_preserving_utf16(input, 0);
    assert_eq!(mapped.normalized, "😀한X가");
    assert_eq!(mapped.char_to_source_utf16[0], (0, 2));
    assert_eq!(mapped.char_to_source_utf16[1], (2, 3));
    assert_eq!(mapped.char_to_source_utf16[2], (5, 1));
    assert_eq!(mapped.char_to_source_utf16[3], (6, 2));
}

#[test]
fn compose_nfd_with_filter_honors_latin_diacritic_predicate() {
    let input = "e\u{0301}a\u{0301}";
    let keep_only_e = compose_nfd_with_filter_preserving_utf16(input, 0, |ch| ch == 'é');
    assert_eq!(keep_only_e.normalized, "éa\u{0301}");
}

#[test]
fn grapheme_clusters_segment_combining_crlf_emoji_and_flags() {
    let crlf = "a\r\nb";
    let g1 = segment_grapheme_clusters(crlf, 0);
    assert_eq!(g1.len(), 3);
    assert_eq!(g1[1].utf16_len, 2);

    let flags = "🇺🇸🇯🇵🇰🇷";
    let g2 = segment_grapheme_clusters(flags, 10);
    assert_eq!(g2.len(), 3);
    assert_eq!(g2[0].utf16_start, 10);
    assert_eq!(g2[1].utf16_start, 14);
    assert_eq!(g2[2].utf16_start, 18);
}

#[test]
fn resolve_script_runs_splits_latin_hangul_cjk_arabic_and_inherits_common() {
    let chars: Vec<char> = "Hello (123) 한글 漢字 العربية!".chars().collect();
    let scripts = resolve_script_runs(&chars);
    assert_eq!(scripts.len(), chars.len());
    assert!(scripts.contains(&Script::Latin));
    assert!(scripts.contains(&Script::Hangul));
    assert!(scripts.contains(&Script::Han));
    assert!(scripts.contains(&Script::Arabic));
}

#[test]
fn cjk_optical_spacing_inserts_autospace_and_compresses_yakumono() {
    let cfg = CjkOpticalSpacingConfig {
        compress_adjacent_yakumono: true,
        cjk_latin_autospace: true,
    };
    let font_size = Q26Pt::from_pt_f32(12.0);
    let chars: Vec<char> = "한글ABC。「테스트」".chars().collect();
    let spacings = compute_cjk_optical_spacings_q26(&chars, font_size, cfg);
    assert_eq!(spacings.len(), chars.len());
    assert!(
        spacings.iter().any(|&(l, r)| l != 0 || r != 0),
        "expected non-zero optical spacing or yakumono adjustment"
    );
}

#[test]
fn line_break_policies_differentiate_keep_all_vs_cjk_char_wrap() {
    let text = "한글단어줄바꿈테스트 문장입니다.";
    let keep = analyze_line_break_opportunities(text, CjkLineWrapPolicy::KoreanKeepAllWord);
    let char_wrap = analyze_line_break_opportunities(text, CjkLineWrapPolicy::CjkStrictKinsoku);
    let keep_allowed = keep.iter().filter(|&&k| k == BreakKind::Allowed).count();
    let char_allowed = char_wrap
        .iter()
        .filter(|&&k| k == BreakKind::Allowed)
        .count();
    assert!(char_allowed > keep_allowed);
}

#[test]
fn line_break_mandatory_newlines_and_pair_rules() {
    let text = "Line1\nLine2\r\nLine3";
    let brks = analyze_line_break_opportunities(text, CjkLineWrapPolicy::CjkStrictKinsoku);
    let mandatory = brks.iter().filter(|&&k| k == BreakKind::Mandatory).count();
    assert_eq!(mandatory, 2);
    let rule = query_pair_break(BreakClass::OP, BreakClass::AL);
    assert!(matches!(
        rule,
        PairBreakRule::Prohibited | PairBreakRule::IndirectOnly
    ));
}

#[test]
fn knuth_plass_balances_paragraph_raggedness_within_width() {
    let words = [
        "Typography",
        "requires",
        "balanced",
        "interword",
        "spacing",
        "across",
        "multi-line",
        "paragraphs",
        "for",
        "pleasant",
        "reading.",
    ];
    let text = words.join(" ");
    let chars: Vec<char> = text.chars().collect();
    let advances: Vec<i32> = chars
        .iter()
        .map(|&c| if c == ' ' { 256 } else { 448 })
        .collect();
    let trailing_sp: Vec<bool> = chars.iter().map(|&c| c == ' ').collect();
    let brks = analyze_line_break_opportunities(&text, CjkLineWrapPolicy::KoreanKeepAllWord);
    let segs = solve_knuth_plass_breaks(&advances, &trailing_sp, &brks, 12_000);
    assert!(segs.len() >= 2);
    assert_eq!(segs.first().unwrap().start_idx, 0);
    assert_eq!(segs.last().unwrap().end_idx, chars.len());
    for pair in segs.windows(2) {
        assert_eq!(pair[0].end_idx, pair[1].start_idx);
    }
}

#[test]
fn word_hyphenation_finds_valid_interior_splits_and_ignores_short_words() {
    assert!(find_word_hyphenation_points("cat", 0).is_empty());
    assert!(find_word_hyphenation_points("run", 0).is_empty());
    let pts = find_word_hyphenation_points("internationalization", 10);
    assert!(!pts.is_empty());
    for cand in &pts {
        assert!(cand.char_index > 0 && cand.char_index < "internationalization".len());
        assert_eq!(cand.utf16_offset, 10 + cand.char_index as u32);
    }
    let soft = find_word_hyphenation_points("inter\u{00AD}national", 0);
    assert_eq!(soft.len(), 1);
    assert!(soft[0].is_explicit_soft_hyphen);
}

#[test]
fn multi_priority_justification_distributes_positive_slack() {
    let text = "Pure Rust layout engine";
    let chars: Vec<char> = text.chars().collect();
    let glyphs: Vec<ShapedGlyph> = chars
        .iter()
        .enumerate()
        .map(|(i, &ch)| {
            ShapedGlyph::new(
                0,
                (ch as u16).max(1),
                i as u32,
                Q26Pt(if ch == ' ' { 256 } else { 448 }),
            )
        })
        .collect();
    let natural_w: i32 = glyphs.iter().map(|g| g.x_advance.0).sum();
    let target = Q26Pt(natural_w + 1920);
    let justified = justify_shaped_line_multi_priority(&chars, 0, &glyphs, target);
    assert_eq!(justified.len(), glyphs.len());
    let final_right =
        justified.last().unwrap().x_q26.0 + justified.last().unwrap().effective_advance_q26.0;
    assert_eq!(final_right, target.0);
}

#[test]
fn vertical_layout_flows_columns_and_emits_valid_svg() {
    let reg = FontRegistry::shared_system_defaults();
    let Some(face) = reg.face(0) else {
        return;
    };
    let params = VerticalLayoutParams {
        mode: WritingMode::VerticalRl,
        font_size: Q26Pt::from_pt_f32(14.0),
        start_x: Q26Pt::from_pt_f32(300.0),
        top_y: Q26Pt::from_pt_f32(40.0),
        max_column_height: Q26Pt::from_pt_f32(120.0),
        column_width: Q26Pt::from_pt_f32(18.0),
        column_gap: Q26Pt::from_pt_f32(6.0),
        enable_tate_chu_yoko_2digit: true,
    };
    let text = "세로쓰기 26년 순수 Rust 조판 테스트 문장입니다.「괄호」";
    let res = layout_vertical_paragraph(text, 0, face, None, &params);
    assert!(!res.columns.is_empty());
    let svg = render_vertical_layout_svg(&res, face, params.font_size, 96, false);
    assert!(!svg.is_empty());
}

#[test]
fn shaping_word_cache_tracks_hits_misses_and_clears() {
    let reg = FontRegistry::shared_system_defaults();
    let Some(face) = reg.face(0) else {
        return;
    };
    let mut cache = ShapingWordCache::new();
    let features = OpenTypeFeatureSet::standard_horizontal();
    let size = Q26Pt::from_pt_f32(12.0);
    let s1 = TextShaper::shape_line_single_face(
        "Repeated word shaping word test",
        0,
        face,
        size,
        &features,
        ParagraphDirection::Auto,
        &mut cache,
    );
    let misses_after_first = cache.misses;
    let s2 = TextShaper::shape_line_single_face(
        "Repeated word shaping word test",
        0,
        face,
        size,
        &features,
        ParagraphDirection::Auto,
        &mut cache,
    );
    assert_eq!(s1.total_advance, s2.total_advance);
    assert!(cache.hits > 0);
    assert_eq!(cache.misses, misses_after_first);
    cache.clear();
    assert_eq!(cache.hits, 0);
    assert_eq!(cache.misses, 0);
}

#[test]
fn text_shaper_produces_monotonic_advances_and_caret_hit_tests() {
    let reg = FontRegistry::shared_system_defaults();
    if reg.face(0).is_none() {
        return;
    }
    let mut cache = ShapingWordCache::new();
    let features = OpenTypeFeatureSet::standard_horizontal();
    let line = TextShaper::shape_line_with_registry(
        "Hello 한글 12345",
        0,
        &reg,
        0,
        Q26Pt::from_pt_f32(14.0),
        &features,
        ParagraphDirection::Auto,
        &mut cache,
    )
    .expect("shaped line");
    assert!(!line.glyphs.is_empty());
    assert!(line.total_advance.0 > 0);
    assert_eq!(line.base_bidi_level, 0);
    let x0 = line.caret_x_for_utf16(0);
    let x5 = line.caret_x_for_utf16(5);
    assert!(x5.0 > x0.0);
    assert_eq!(line.hit_test_utf16_at_x(Q26Pt(0)), 0);
    assert!(line.hit_test_utf16_at_x(x5) >= 4);
}

#[test]
fn coverage_and_classdef_parse_and_inline_queries_handle_bounds_safely() {
    let cov1_bytes: [u8; 12] = [0, 1, 0, 4, 0, 10, 0, 20, 0, 30, 0, 40];
    let cov1 = CoverageTable::parse(&cov1_bytes, 0).expect("format 1 coverage");
    assert_eq!(cov1.coverage_index(20), Some(1));
    assert_eq!(cov1.coverage_index(25), None);
    assert_eq!(coverage_index_inline(&cov1_bytes, 0, 30), Some(2));

    let cov2_bytes: [u8; 10] = [0, 2, 0, 1, 0, 50, 0, 60, 0, 0];
    let cov2 = CoverageTable::parse(&cov2_bytes, 0).expect("format 2 coverage");
    assert_eq!(cov2.coverage_index(55), Some(5));
    assert_eq!(cov2.coverage_index(61), None);

    assert!(CoverageTable::parse(&[], 0).is_none());
    assert_eq!(coverage_index_inline(&[], 0, 10), None);
    assert_eq!(class_of_inline(&[], 0, 10), 0);
}

#[test]
fn gdef_lookup_and_empty_gsub_gpos_tables_are_fail_closed() {
    let gdef = GdefTable::parse(&[]);
    assert!(gdef.is_none());
    let mut slots = vec![ShapingSlot::new(5, 0, 1, ArabicPositionalForm::Isolated)];
    let latn = SfntTag::from_bytes(*b"latn");
    let liga = SfntTag::from_bytes(*b"liga");
    apply_gsub_table(&[], None, latn, None, &[liga], &mut slots);
    assert_eq!(slots.len(), 1);
    let mut adj = vec![GlyphPosAdjust::default(); 1];
    apply_gpos_table(&[], None, latn, None, &[liga], &slots, &[500], &mut adj);
    assert_eq!(adj[0], GlyphPosAdjust::default());
}

#[test]
fn opentype_feature_sets_distinguish_horizontal_and_vertical_defaults() {
    let h = OpenTypeFeatureSet::standard_horizontal();
    let v = OpenTypeFeatureSet::standard_vertical();
    assert!(h.has_bit(OpenTypeFeatureSet::BIT_LIGA));
    assert!(h.has_bit(OpenTypeFeatureSet::BIT_KERN));
    assert!(v.has_bit(OpenTypeFeatureSet::BIT_VERT));
    assert!(!h.has_bit(OpenTypeFeatureSet::BIT_VERT));
    assert!(!h.gpos_tags().is_empty());
}

#[test]
fn writing_mode_predicates_match_horizontal_and_vertical_variants() {
    assert!(!WritingMode::HorizontalTb.is_vertical());
    assert!(WritingMode::VerticalRl.is_vertical());
    assert!(WritingMode::VerticalLr.is_vertical());
    let _ = SecurityBudget::strict_default();
}

#[test]
fn uax14_lb29_forbids_break_between_infix_numeric_separator_and_alphabetic() {
    assert_eq!(
        query_pair_break(BreakClass::IS, BreakClass::AL),
        PairBreakRule::IndirectOnly
    );
    let text = "formats:\u{00A0}.md,\u{00A0}.pptx,\u{00A0}.html,\u{00A0}.eml.";
    let chars: Vec<char> = text.chars().collect();
    let brks = analyze_line_break_opportunities(text, CjkLineWrapPolicy::KoreanKeepAllWord);
    assert_eq!(brks.len(), chars.len());
    for idx in 0..chars.len().saturating_sub(1) {
        if chars[idx] == '.' && chars[idx + 1].is_ascii_alphabetic() {
            assert_ne!(
                brks[idx],
                BreakKind::Allowed,
                "UAX #14 LB29 forbids breaking between '.' and '{}' at char {}",
                chars[idx + 1],
                idx
            );
        }
    }
}

fn build_shaper_test_font(
    gpos_opt: Option<Vec<u8>>,
    kern_pairs: &[(u16, u16, i16)],
) -> pgx2_font::FontFace {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[50..52].copy_from_slice(&1i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&6u16.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&6u16.to_be_bytes());

    let mut hmtx = Vec::new();
    for &(adv, lsb) in &[
        (500u16, 0i16),
        (600u16, 20i16),
        (600u16, 20i16),
        (280u16, 0i16),
        (280u16, 0i16),
        (0u16, 0i16),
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
    cmap.extend_from_slice(&76u32.to_be_bytes());
    cmap.extend_from_slice(&0u32.to_be_bytes());
    cmap.extend_from_slice(&5u32.to_be_bytes());
    for &(cp, gid) in &[
        (32u32, 3u32),
        (46u32, 4u32),
        (65u32, 1u32),
        (86u32, 2u32),
        (0x0301u32, 5u32),
    ] {
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&gid.to_be_bytes());
    }

    let mut tables = vec![
        (SfntTag::CMAP, cmap),
        (SfntTag::HEAD, head),
        (SfntTag::HHEA, hhea),
        (SfntTag::HMTX, hmtx),
        (SfntTag::MAXP, maxp),
    ];

    if !kern_pairs.is_empty() {
        let mut sorted = kern_pairs.to_vec();
        sorted.sort_by_key(|&(l, r, _)| ((l as u32) << 16) | (r as u32));
        let sub_len = (14 + sorted.len() * 6) as u16;
        let mut kern = Vec::new();
        kern.extend_from_slice(&0u16.to_be_bytes());
        kern.extend_from_slice(&1u16.to_be_bytes());
        kern.extend_from_slice(&0u16.to_be_bytes());
        kern.extend_from_slice(&sub_len.to_be_bytes());
        kern.extend_from_slice(&1u16.to_be_bytes());
        kern.extend_from_slice(&(sorted.len() as u16).to_be_bytes());
        kern.extend_from_slice(&6u16.to_be_bytes());
        kern.extend_from_slice(&0u16.to_be_bytes());
        kern.extend_from_slice(&0u16.to_be_bytes());
        for (l, r, v) in sorted {
            kern.extend_from_slice(&l.to_be_bytes());
            kern.extend_from_slice(&r.to_be_bytes());
            kern.extend_from_slice(&v.to_be_bytes());
        }
        tables.push((SfntTag::KERN, kern));
    }

    if let Some(gpos) = gpos_opt {
        tables.push((SfntTag::GPOS, gpos));
    }

    let budget = SecurityBudget::strict_default();
    pgx2_font::FontFace::from_vec(pgx2_font::assemble_sfnt_binary(tables, false), 0, &budget)
        .expect("build synthetic shaper test font")
}

#[test]
fn shaper_preserves_cross_space_kerning_and_word_cache_hits() {
    let face = build_shaper_test_font(None, &[(1, 3, -60), (3, 2, -55), (4, 3, -40)]);
    let fsz = Q26Pt::from_int_pt(20);
    let feats_on = OpenTypeFeatureSet::standard_horizontal();
    let mut feats_off = OpenTypeFeatureSet::standard_horizontal();
    feats_off.set_bit(OpenTypeFeatureSet::BIT_KERN, false);

    let mut cache_on = ShapingWordCache::new();
    let mut cache_off = ShapingWordCache::new();
    let line_on = TextShaper::shape_line_single_face(
        "A V A V",
        0,
        &face,
        fsz,
        &feats_on,
        ParagraphDirection::LeftToRight,
        &mut cache_on,
    );
    let line_off = TextShaper::shape_line_single_face(
        "A V A V",
        0,
        &face,
        fsz,
        &feats_off,
        ParagraphDirection::LeftToRight,
        &mut cache_off,
    );
    assert!(
        line_on.total_advance.0 < line_off.total_advance.0,
        "expected cross-space kerning to reduce advance: on={} vs off={}",
        line_on.total_advance.0,
        line_off.total_advance.0
    );
    assert!(
        line_on.word_cache_hits >= 2,
        "expected word cache hits to remain active across spaces, got {}",
        line_on.word_cache_hits
    );

    let mut cache_dot_on = ShapingWordCache::new();
    let mut cache_dot_off = ShapingWordCache::new();
    let dot_on = TextShaper::shape_line_single_face(
        "A. V",
        0,
        &face,
        fsz,
        &feats_on,
        ParagraphDirection::LeftToRight,
        &mut cache_dot_on,
    );
    let dot_off = TextShaper::shape_line_single_face(
        "A. V",
        0,
        &face,
        fsz,
        &feats_off,
        ParagraphDirection::LeftToRight,
        &mut cache_dot_off,
    );
    assert!(dot_on.total_advance.0 < dot_off.total_advance.0);
}

#[test]
fn non_kern_gpos_mark_lookup_does_not_suppress_legacy_kern_fallback() {
    let mut gpos = Vec::new();
    let script_list_off = 10u16;
    let script_list: [u8; 20] = [
        0, 1, b'D', b'F', b'L', b'T', 0, 8, 0, 4, 0, 0, 0, 0, 0xFF, 0xFF, 0, 1, 0, 0,
    ];
    let feature_list_off = script_list_off + script_list.len() as u16;
    let feature_list: [u8; 14] = [0, 1, b'm', b'a', b'r', b'k', 0, 8, 0, 0, 0, 1, 0, 0];
    let lookup_list_off = feature_list_off + feature_list.len() as u16;

    let mut single_pos = Vec::new();
    single_pos.extend_from_slice(&1u16.to_be_bytes());
    single_pos.extend_from_slice(&8u16.to_be_bytes());
    single_pos.extend_from_slice(&0x0002u16.to_be_bytes());
    single_pos.extend_from_slice(&120i16.to_be_bytes());
    single_pos.extend_from_slice(&1u16.to_be_bytes());
    single_pos.extend_from_slice(&1u16.to_be_bytes());
    single_pos.extend_from_slice(&5u16.to_be_bytes());

    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&0u16.to_be_bytes());
    gpos.extend_from_slice(&script_list_off.to_be_bytes());
    gpos.extend_from_slice(&feature_list_off.to_be_bytes());
    gpos.extend_from_slice(&lookup_list_off.to_be_bytes());
    gpos.extend_from_slice(&script_list);
    gpos.extend_from_slice(&feature_list);
    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&4u16.to_be_bytes());
    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&0u16.to_be_bytes());
    gpos.extend_from_slice(&1u16.to_be_bytes());
    gpos.extend_from_slice(&8u16.to_be_bytes());
    gpos.extend_from_slice(&single_pos);

    let face = build_shaper_test_font(Some(gpos), &[(1, 2, -100)]);
    let fsz = Q26Pt::from_int_pt(20);
    let feats_on = OpenTypeFeatureSet::standard_horizontal();
    let mut feats_no_kern = OpenTypeFeatureSet::standard_horizontal();
    feats_no_kern.set_bit(OpenTypeFeatureSet::BIT_KERN, false);

    let mut c1 = ShapingWordCache::new();
    let mut c2 = ShapingWordCache::new();
    let shaped_with_kern = TextShaper::shape_line_single_face(
        "AV\u{0301}",
        0,
        &face,
        fsz,
        &feats_on,
        ParagraphDirection::LeftToRight,
        &mut c1,
    );
    let shaped_without_kern = TextShaper::shape_line_single_face(
        "AV\u{0301}",
        0,
        &face,
        fsz,
        &feats_no_kern,
        ParagraphDirection::LeftToRight,
        &mut c2,
    );
    assert!(
        shaped_with_kern.glyphs.iter().any(|g| g.y_offset.0 != 0),
        "expected GPOS mark lookup to apply vertical placement"
    );
    assert!(
        shaped_with_kern.total_advance.0 < shaped_without_kern.total_advance.0,
        "expected legacy kern fallback to remain active alongside GPOS mark: with={} without={}",
        shaped_with_kern.total_advance.0,
        shaped_without_kern.total_advance.0
    );
}

fn push_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_i16(buf: &mut Vec<u8>, v: i16) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn build_single_lookup_otl(
    script: [u8; 4],
    feature: [u8; 4],
    lookups: &[(u16, u16, Vec<u8>)],
    feature_lookup_indices: &[u16],
) -> Vec<u8> {
    let mut script_list = Vec::new();
    push_u16(&mut script_list, 1);
    script_list.extend_from_slice(&script);
    push_u16(&mut script_list, 8);
    push_u16(&mut script_list, 4);
    push_u16(&mut script_list, 0);
    push_u16(&mut script_list, 0);
    push_u16(&mut script_list, 0xFFFF);
    push_u16(&mut script_list, 1);
    push_u16(&mut script_list, 0);

    let mut feature_list = Vec::new();
    push_u16(&mut feature_list, 1);
    feature_list.extend_from_slice(&feature);
    push_u16(&mut feature_list, 8);
    push_u16(&mut feature_list, 0);
    push_u16(&mut feature_list, feature_lookup_indices.len() as u16);
    for &li in feature_lookup_indices {
        push_u16(&mut feature_list, li);
    }

    let mut lookup_blobs: Vec<Vec<u8>> = Vec::with_capacity(lookups.len());
    for (ltype, lflags, subtable) in lookups {
        let mut lb = Vec::new();
        push_u16(&mut lb, *ltype);
        push_u16(&mut lb, *lflags);
        push_u16(&mut lb, 1);
        push_u16(&mut lb, 8);
        lb.extend_from_slice(subtable);
        lookup_blobs.push(lb);
    }

    let mut lookup_list = Vec::new();
    push_u16(&mut lookup_list, lookup_blobs.len() as u16);
    let mut cur_off = 2 + lookup_blobs.len() * 2;
    for lb in &lookup_blobs {
        push_u16(&mut lookup_list, cur_off as u16);
        cur_off += lb.len();
    }
    for lb in &lookup_blobs {
        lookup_list.extend_from_slice(lb);
    }

    let script_off = 10u16;
    let feat_off = script_off + script_list.len() as u16;
    let lookup_off = feat_off + feature_list.len() as u16;

    let mut otl = Vec::new();
    push_u16(&mut otl, 1);
    push_u16(&mut otl, 0);
    push_u16(&mut otl, script_off);
    push_u16(&mut otl, feat_off);
    push_u16(&mut otl, lookup_off);
    otl.extend_from_slice(&script_list);
    otl.extend_from_slice(&feature_list);
    otl.extend_from_slice(&lookup_list);
    otl
}

fn build_cov_fmt1(gids: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + gids.len() * 2);
    push_u16(&mut out, 1);
    push_u16(&mut out, gids.len() as u16);
    for &g in gids {
        push_u16(&mut out, g);
    }
    out
}

fn build_classdef_fmt1(start_gid: u16, classes: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + classes.len() * 2);
    push_u16(&mut out, 1);
    push_u16(&mut out, start_gid);
    push_u16(&mut out, classes.len() as u16);
    for &c in classes {
        push_u16(&mut out, c);
    }
    out
}

fn build_single_pos_x_advance(gid: u16, x_adv_delta: i16) -> Vec<u8> {
    let mut sub = Vec::new();
    push_u16(&mut sub, 1);
    push_u16(&mut sub, 8);
    push_u16(&mut sub, 0x0004);
    push_i16(&mut sub, x_adv_delta);
    sub.extend_from_slice(&build_cov_fmt1(&[gid]));
    sub
}

fn build_custom_cmap_font(
    cmap_entries: &[(u32, u32)],
    advances: &[u16],
    extra_tables: Vec<(SfntTag, Vec<u8>)>,
) -> pgx2_font::FontFace {
    let num_glyphs = advances.len() as u16;
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[50..52].copy_from_slice(&1i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut hmtx = Vec::with_capacity(advances.len() * 4);
    for &adv in advances {
        push_u16(&mut hmtx, adv);
        push_i16(&mut hmtx, 0);
    }

    let mut sorted_cmap = cmap_entries.to_vec();
    sorted_cmap.sort_by_key(|&(cp, _)| cp);
    let sub_len = (16 + sorted_cmap.len() * 12) as u32;
    let mut cmap = Vec::new();
    push_u16(&mut cmap, 0);
    push_u16(&mut cmap, 1);
    push_u16(&mut cmap, 3);
    push_u16(&mut cmap, 10);
    push_u32(&mut cmap, 12);
    push_u16(&mut cmap, 12);
    push_u16(&mut cmap, 0);
    push_u32(&mut cmap, sub_len);
    push_u32(&mut cmap, 0);
    push_u32(&mut cmap, sorted_cmap.len() as u32);
    for (cp, gid) in sorted_cmap {
        push_u32(&mut cmap, cp);
        push_u32(&mut cmap, cp);
        push_u32(&mut cmap, gid);
    }

    let mut tables = vec![
        (SfntTag::CMAP, cmap),
        (SfntTag::HEAD, head),
        (SfntTag::HHEA, hhea),
        (SfntTag::HMTX, hmtx),
        (SfntTag::MAXP, maxp),
    ];
    tables.extend(extra_tables);

    let budget = SecurityBudget::strict_default();
    pgx2_font::FontFace::from_vec(pgx2_font::assemble_sfnt_binary(tables, false), 0, &budget)
        .expect("build custom test font")
}

#[test]
fn gpos_type7_format1_and_format2_apply_contextual_positioning() {
    let single_l1 = build_single_pos_x_advance(1, -120);
    let mut ctx_fmt1 = Vec::new();
    let cov_off = 8u16;
    let cov = build_cov_fmt1(&[1]);
    let set_off = cov_off + cov.len() as u16;
    push_u16(&mut ctx_fmt1, 1);
    push_u16(&mut ctx_fmt1, cov_off);
    push_u16(&mut ctx_fmt1, 1);
    push_u16(&mut ctx_fmt1, set_off);
    ctx_fmt1.extend_from_slice(&cov);
    push_u16(&mut ctx_fmt1, 1);
    push_u16(&mut ctx_fmt1, 4);
    push_u16(&mut ctx_fmt1, 2);
    push_u16(&mut ctx_fmt1, 1);
    push_u16(&mut ctx_fmt1, 2);
    push_u16(&mut ctx_fmt1, 0);
    push_u16(&mut ctx_fmt1, 1);

    let gpos_f1 = build_single_lookup_otl(
        *b"DFLT",
        *b"kern",
        &[(7, 0, ctx_fmt1), (1, 0, single_l1.clone())],
        &[0],
    );

    let slots_match = vec![
        ShapingSlot::new(1, 0, 1, ArabicPositionalForm::None),
        ShapingSlot::new(2, 1, 1, ArabicPositionalForm::None),
    ];
    let mut adj_match = vec![GlyphPosAdjust::default(); 2];
    apply_gpos_table(
        &gpos_f1,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_match,
        &[600, 600],
        &mut adj_match,
    );
    assert_eq!(adj_match[0].x_advance, -120);
    assert_eq!(adj_match[1].x_advance, 0);

    let slots_miss = vec![
        ShapingSlot::new(1, 0, 1, ArabicPositionalForm::None),
        ShapingSlot::new(3, 1, 1, ArabicPositionalForm::None),
    ];
    let mut adj_miss = vec![GlyphPosAdjust::default(); 2];
    apply_gpos_table(
        &gpos_f1,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_miss,
        &[600, 600],
        &mut adj_miss,
    );
    assert_eq!(adj_miss[0].x_advance, 0);

    let mut ctx_fmt2 = Vec::new();
    let cov2 = build_cov_fmt1(&[1]);
    let cls2 = build_classdef_fmt1(1, &[1, 2]);
    let cov2_off = 12u16;
    let cls2_off = cov2_off + cov2.len() as u16;
    let set2_off = cls2_off + cls2.len() as u16;
    push_u16(&mut ctx_fmt2, 2);
    push_u16(&mut ctx_fmt2, cov2_off);
    push_u16(&mut ctx_fmt2, cls2_off);
    push_u16(&mut ctx_fmt2, 2);
    push_u16(&mut ctx_fmt2, 0);
    push_u16(&mut ctx_fmt2, set2_off);
    ctx_fmt2.extend_from_slice(&cov2);
    ctx_fmt2.extend_from_slice(&cls2);
    push_u16(&mut ctx_fmt2, 1);
    push_u16(&mut ctx_fmt2, 4);
    push_u16(&mut ctx_fmt2, 2);
    push_u16(&mut ctx_fmt2, 1);
    push_u16(&mut ctx_fmt2, 2);
    push_u16(&mut ctx_fmt2, 0);
    push_u16(&mut ctx_fmt2, 1);

    let gpos_f2 = build_single_lookup_otl(
        *b"DFLT",
        *b"kern",
        &[(7, 0, ctx_fmt2), (1, 0, single_l1)],
        &[0],
    );
    let mut adj_f2_match = vec![GlyphPosAdjust::default(); 2];
    apply_gpos_table(
        &gpos_f2,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_match,
        &[600, 600],
        &mut adj_f2_match,
    );
    assert_eq!(adj_f2_match[0].x_advance, -120);

    let mut adj_f2_miss = vec![GlyphPosAdjust::default(); 2];
    apply_gpos_table(
        &gpos_f2,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_miss,
        &[600, 600],
        &mut adj_f2_miss,
    );
    assert_eq!(adj_f2_miss[0].x_advance, 0);
}

#[test]
fn gpos_type8_format1_and_format2_apply_chaining_context_positioning() {
    let single_l1 = build_single_pos_x_advance(2, -85);

    let mut chain_f1 = Vec::new();
    let cov1 = build_cov_fmt1(&[2]);
    let cov1_off = 8u16;
    let set1_off = cov1_off + cov1.len() as u16;
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, cov1_off);
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, set1_off);
    chain_f1.extend_from_slice(&cov1);
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, 4);
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, 3);
    push_u16(&mut chain_f1, 1);
    push_u16(&mut chain_f1, 0);
    push_u16(&mut chain_f1, 1);

    let gpos_c1 = build_single_lookup_otl(
        *b"DFLT",
        *b"kern",
        &[(8, 0, chain_f1), (1, 0, single_l1.clone())],
        &[0],
    );

    let slots_ok = vec![
        ShapingSlot::new(1, 0, 1, ArabicPositionalForm::None),
        ShapingSlot::new(2, 1, 1, ArabicPositionalForm::None),
        ShapingSlot::new(3, 2, 1, ArabicPositionalForm::None),
    ];
    let mut adj_ok = vec![GlyphPosAdjust::default(); 3];
    apply_gpos_table(
        &gpos_c1,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_ok,
        &[500, 500, 500],
        &mut adj_ok,
    );
    assert_eq!(adj_ok[1].x_advance, -85);

    let slots_bad = vec![
        ShapingSlot::new(3, 0, 1, ArabicPositionalForm::None),
        ShapingSlot::new(2, 1, 1, ArabicPositionalForm::None),
        ShapingSlot::new(3, 2, 1, ArabicPositionalForm::None),
    ];
    let mut adj_bad = vec![GlyphPosAdjust::default(); 3];
    apply_gpos_table(
        &gpos_c1,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_bad,
        &[500, 500, 500],
        &mut adj_bad,
    );
    assert_eq!(adj_bad[1].x_advance, 0);

    let mut chain_f2 = Vec::new();
    let cov2 = build_cov_fmt1(&[2]);
    let bt_cls = build_classdef_fmt1(1, &[1]);
    let in_cls = build_classdef_fmt1(2, &[1]);
    let la_cls = build_classdef_fmt1(3, &[2]);
    let cov2_off = 16u16;
    let bt_off = cov2_off + cov2.len() as u16;
    let in_off = bt_off + bt_cls.len() as u16;
    let la_off = in_off + in_cls.len() as u16;
    let set2_off = la_off + la_cls.len() as u16;
    push_u16(&mut chain_f2, 2);
    push_u16(&mut chain_f2, cov2_off);
    push_u16(&mut chain_f2, bt_off);
    push_u16(&mut chain_f2, in_off);
    push_u16(&mut chain_f2, la_off);
    push_u16(&mut chain_f2, 2);
    push_u16(&mut chain_f2, 0);
    push_u16(&mut chain_f2, set2_off);
    chain_f2.extend_from_slice(&cov2);
    chain_f2.extend_from_slice(&bt_cls);
    chain_f2.extend_from_slice(&in_cls);
    chain_f2.extend_from_slice(&la_cls);
    push_u16(&mut chain_f2, 1);
    push_u16(&mut chain_f2, 4);
    push_u16(&mut chain_f2, 1);
    push_u16(&mut chain_f2, 1);
    push_u16(&mut chain_f2, 1);
    push_u16(&mut chain_f2, 1);
    push_u16(&mut chain_f2, 2);
    push_u16(&mut chain_f2, 1);
    push_u16(&mut chain_f2, 0);
    push_u16(&mut chain_f2, 1);

    let gpos_c2 = build_single_lookup_otl(
        *b"DFLT",
        *b"kern",
        &[(8, 0, chain_f2), (1, 0, single_l1)],
        &[0],
    );
    let mut adj_c2_ok = vec![GlyphPosAdjust::default(); 3];
    apply_gpos_table(
        &gpos_c2,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_ok,
        &[500, 500, 500],
        &mut adj_c2_ok,
    );
    assert_eq!(adj_c2_ok[1].x_advance, -85);

    let mut adj_c2_bad = vec![GlyphPosAdjust::default(); 3];
    apply_gpos_table(
        &gpos_c2,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots_bad,
        &[500, 500, 500],
        &mut adj_c2_bad,
    );
    assert_eq!(adj_c2_bad[1].x_advance, 0);
}

#[test]
fn gpos_cyclic_chaining_and_huge_glyph_streams_fail_closed_under_security_budget() {
    let mut cyclic = Vec::new();
    let cov = build_cov_fmt1(&[1]);
    let cov_off = 8u16;
    let set_off = cov_off + cov.len() as u16;
    push_u16(&mut cyclic, 1);
    push_u16(&mut cyclic, cov_off);
    push_u16(&mut cyclic, 1);
    push_u16(&mut cyclic, set_off);
    cyclic.extend_from_slice(&cov);
    push_u16(&mut cyclic, 1);
    push_u16(&mut cyclic, 4);
    push_u16(&mut cyclic, 0);
    push_u16(&mut cyclic, 1);
    push_u16(&mut cyclic, 0);
    push_u16(&mut cyclic, 4);
    for _ in 0..4 {
        push_u16(&mut cyclic, 0);
        push_u16(&mut cyclic, 0);
    }
    let gpos_cycle = build_single_lookup_otl(*b"DFLT", *b"kern", &[(8, 0, cyclic)], &[0]);

    let slots = vec![ShapingSlot::new(1, 0, 1, ArabicPositionalForm::None); 16];
    let mut adj = vec![GlyphPosAdjust::default(); 16];
    let tight = SecurityBudget::strict_default()
        .with_max_formula_eval_steps(32)
        .with_max_idref_hops(3);
    apply_gpos_table_with_budget(
        &gpos_cycle,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots,
        &[500; 16],
        &mut adj,
        &tight,
    );
    assert!(adj.iter().all(|a| *a == GlyphPosAdjust::default()));

    let huge_slots = vec![ShapingSlot::new(1, 0, 1, ArabicPositionalForm::None); 20_000];
    let huge_adv = vec![500; 20_000];
    let mut huge_adj = vec![GlyphPosAdjust::default(); 20_000];
    apply_gpos_table_with_budget(
        &gpos_cycle,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &huge_slots,
        &huge_adv,
        &mut huge_adj,
        &SecurityBudget::strict_default(),
    );
    assert!(huge_adj.iter().all(|a| *a == GlyphPosAdjust::default()));

    let truncated_f1 = build_single_lookup_otl(
        *b"DFLT",
        *b"kern",
        &[(
            7,
            0,
            vec![0, 1, 0, 8, 0, 1, 0, 14, 0, 1, 0, 1, 0, 1, 0xFF, 0xFF],
        )],
        &[0],
    );
    let mut adj_trunc = vec![GlyphPosAdjust::default(); 16];
    apply_gpos_table(
        &truncated_f1,
        None,
        SfntTag::from_bytes(*b"latn"),
        None,
        &[SfntTag::KERN],
        &slots,
        &[500; 16],
        &mut adj_trunc,
    );
    assert!(adj_trunc.iter().all(|a| *a == GlyphPosAdjust::default()));
}

#[test]
fn shaper_preserves_zwj_zwnj_through_gsub_and_suppresses_unconsumed_joiners_after_gpos() {
    let mut lig_sub = Vec::new();
    let cov = build_cov_fmt1(&[1]);
    let cov_off = 8u16;
    let set_off = cov_off + cov.len() as u16;
    push_u16(&mut lig_sub, 1);
    push_u16(&mut lig_sub, cov_off);
    push_u16(&mut lig_sub, 1);
    push_u16(&mut lig_sub, set_off);
    lig_sub.extend_from_slice(&cov);
    push_u16(&mut lig_sub, 2);
    push_u16(&mut lig_sub, 6);
    push_u16(&mut lig_sub, 14);
    push_u16(&mut lig_sub, 5);
    push_u16(&mut lig_sub, 3);
    push_u16(&mut lig_sub, 3);
    push_u16(&mut lig_sub, 2);
    push_u16(&mut lig_sub, 6);
    push_u16(&mut lig_sub, 2);
    push_u16(&mut lig_sub, 2);

    let gsub = build_single_lookup_otl(*b"DFLT", *b"liga", &[(4, 0, lig_sub)], &[0]);
    let face = build_custom_cmap_font(
        &[(0x0041, 1), (0x0042, 2), (0x200D, 3), (0x200C, 4)],
        &[500, 600, 600, 0, 0, 900, 850],
        vec![(SfntTag::GSUB, gsub)],
    );

    let mut cache = ShapingWordCache::new();
    let feats = OpenTypeFeatureSet::standard_horizontal();
    let fsz = Q26Pt::from_int_pt(16);

    let zwj_lig = TextShaper::shape_line_single_face(
        "A\u{200D}B",
        0,
        &face,
        fsz,
        &feats,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(
        zwj_lig.glyphs.len(),
        1,
        "ZWJ ligature A+ZWJ+B must fuse via GSUB"
    );
    assert_eq!(zwj_lig.glyphs[0].glyph_id, 5);
    assert!(zwj_lig.glyphs[0].is_ligature);
    assert_eq!(zwj_lig.glyphs[0].cluster_utf16_len, 3);

    let direct_lig = TextShaper::shape_line_single_face(
        "AB",
        0,
        &face,
        fsz,
        &feats,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(direct_lig.glyphs.len(), 1);
    assert_eq!(direct_lig.glyphs[0].glyph_id, 6);

    let zwnj_blocked = TextShaper::shape_line_single_face(
        "A\u{200C}B",
        0,
        &face,
        fsz,
        &feats,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(
        zwnj_blocked.glyphs.len(),
        2,
        "ZWNJ must block AB ligature during GSUB and be suppressed after GPOS"
    );
    assert_eq!(zwnj_blocked.glyphs[0].glyph_id, 1);
    assert_eq!(zwnj_blocked.glyphs[1].glyph_id, 2);

    let face_no_zwj_cmap =
        build_custom_cmap_font(&[(0x0041, 1), (0x0042, 2)], &[500, 600, 600], Vec::new());
    let unmapped_zwj = TextShaper::shape_line_single_face(
        "A\u{200D}B",
        0,
        &face_no_zwj_cmap,
        fsz,
        &feats,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(unmapped_zwj.glyphs.len(), 2);
    assert!(
        unmapped_zwj.glyphs.iter().all(|g| g.glyph_id != 0),
        "unconsumed ZWJ must never emit .notdef glyph"
    );
    assert_eq!(
        unmapped_zwj.total_advance,
        TextShaper::shape_line_single_face(
            "AB",
            0,
            &face_no_zwj_cmap,
            fsz,
            &feats,
            ParagraphDirection::LeftToRight,
            &mut cache,
        )
        .total_advance
    );
}

#[test]
fn morx_gate_runs_when_gsub_absent_and_contextual_features_enabled_without_liga() {
    let mut morx = Vec::new();
    push_u16(&mut morx, 2);
    push_u16(&mut morx, 0);
    push_u32(&mut morx, 1);
    push_u32(&mut morx, 1);
    push_u32(&mut morx, 60);
    push_u32(&mut morx, 1);
    push_u32(&mut morx, 1);
    push_u16(&mut morx, 0);
    push_u16(&mut morx, 0);
    push_u32(&mut morx, 1);
    push_u32(&mut morx, 0xFFFF_FFFF);
    push_u32(&mut morx, 32);
    push_u32(&mut morx, 0x0000_0004);
    push_u32(&mut morx, 1);
    push_u16(&mut morx, 6);
    push_u16(&mut morx, 4);
    push_u16(&mut morx, 1);
    push_u16(&mut morx, 4);
    push_u16(&mut morx, 0);
    push_u16(&mut morx, 0);
    push_u16(&mut morx, 1);
    push_u16(&mut morx, 2);
    push_u16(&mut morx, 0xFFFF);
    push_u16(&mut morx, 0);

    let face = build_custom_cmap_font(
        &[(0x0041, 1)],
        &[500, 600, 700],
        vec![(SfntTag::MORX, morx)],
    );
    let mut cache = ShapingWordCache::new();
    let fsz = Q26Pt::from_int_pt(16);

    let mut feats_no_liga = OpenTypeFeatureSet::standard_horizontal();
    feats_no_liga.set_bit(OpenTypeFeatureSet::BIT_LIGA, false);
    feats_no_liga.set_bit(OpenTypeFeatureSet::BIT_CLIG, false);
    let shaped_calt = TextShaper::shape_line_single_face(
        "A",
        0,
        &face,
        fsz,
        &feats_no_liga,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(
        shaped_calt.glyphs[0].glyph_id, 2,
        "morx must still run when GSUB is absent and calt/ccmp/rlig remain enabled"
    );

    let mut feats_none = OpenTypeFeatureSet::standard_horizontal();
    feats_none.mask_u64 = 0;
    let shaped_off = TextShaper::shape_line_single_face(
        "A",
        0,
        &face,
        fsz,
        &feats_none,
        ParagraphDirection::LeftToRight,
        &mut cache,
    );
    assert_eq!(shaped_off.glyphs[0].glyph_id, 1);
}

#[test]
fn soft_hyphen_u00ad_is_zero_width_unbroken_and_emits_hyphen_when_broken() {
    assert_eq!(
        BreakClass::classify('\u{00AD}', CjkLineWrapPolicy::KoreanKeepAllWord),
        BreakClass::BA
    );

    let word = "inter\u{00AD}national";
    let chars: Vec<char> = word.chars().collect();
    let brks = analyze_line_break_opportunities(word, CjkLineWrapPolicy::KoreanKeepAllWord);
    assert_eq!(brks[4], BreakKind::Prohibited);
    assert_eq!(brks[5], BreakKind::Allowed);

    let advs: Vec<i32> = chars
        .iter()
        .map(|&c| if c == '\u{00AD}' { 320 } else { 400 })
        .collect();
    let is_sp = vec![false; chars.len()];
    let hyphen_w = 240;

    let unbroken =
        solve_knuth_plass_breaks_with_soft_hyphens(&chars, &advs, &is_sp, &brks, 6_000, hyphen_w);
    assert_eq!(unbroken.len(), 1);
    assert!(!unbroken[0].emits_hyphen);
    assert_eq!(unbroken[0].width_q26, 13 * 400);
    assert_eq!(
        materialize_line_with_soft_hyphens(&chars, unbroken[0]),
        "international"
    );

    let broken =
        solve_knuth_plass_breaks_with_soft_hyphens(&chars, &advs, &is_sp, &brks, 3_500, hyphen_w);
    assert_eq!(broken.len(), 2);
    assert!(broken[0].emits_hyphen);
    assert_eq!(broken[0].width_q26, 5 * 400 + hyphen_w);
    assert_eq!(
        materialize_line_with_soft_hyphens(&chars, broken[0]),
        "inter-"
    );
    assert!(!broken[1].emits_hyphen);
    assert_eq!(broken[1].width_q26, 8 * 400);
    assert_eq!(
        materialize_line_with_soft_hyphens(&chars, broken[1]),
        "national"
    );

    let dejavu_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts")
        .join("DejaVuSans.ttf");
    if dejavu_path.exists() {
        let budget = SecurityBudget::strict_default();
        let face = pgx2_font::FontFace::load_path(&dejavu_path, 0, &budget)
            .expect("load bundled DejaVuSans");
        let mut cache = ShapingWordCache::new();
        let feats = OpenTypeFeatureSet::standard_horizontal();
        let fsz = Q26Pt::from_int_pt(14);
        let shaped_shy = TextShaper::shape_line_single_face(
            word,
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::LeftToRight,
            &mut cache,
        );
        let shaped_plain = TextShaper::shape_line_single_face(
            "international",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::LeftToRight,
            &mut cache,
        );
        assert_eq!(shaped_shy.total_advance, shaped_plain.total_advance);
        assert_eq!(shaped_shy.glyphs.len(), shaped_plain.glyphs.len());
    }
}

#[test]
fn multi_priority_justification_handles_cjk_trailing_spaces_u2028_and_letter_fallback() {
    let make_glyphs = |chars: &[char]| -> Vec<ShapedGlyph> {
        let mut u16_off = 0u32;
        chars
            .iter()
            .map(|&ch| {
                let g = ShapedGlyph::new(
                    0,
                    (ch as u16).max(1),
                    u16_off,
                    Q26Pt(if ch == ' ' { 256 } else { 512 }),
                );
                u16_off += ch.len_utf16() as u32;
                g
            })
            .collect()
    };

    let cjk_chars: Vec<char> = "日本語組版テスト".chars().collect();
    let cjk_glyphs = make_glyphs(&cjk_chars);
    let cjk_nat: i32 = cjk_glyphs.iter().map(|g| g.x_advance.0).sum();
    let cjk_target = Q26Pt(cjk_nat + 700);
    let cjk_pos = justify_shaped_line_multi_priority(&cjk_chars, 0, &cjk_glyphs, cjk_target);
    let cjk_right =
        cjk_pos.last().unwrap().x_q26.0 + cjk_pos.last().unwrap().effective_advance_q26.0;
    assert_eq!(cjk_right, cjk_target.0);
    assert!(cjk_pos[0].effective_advance_q26.0 > 512);

    let mixed_chars: Vec<char> = "한글ABC테스트".chars().collect();
    let mixed_glyphs = make_glyphs(&mixed_chars);
    let mixed_nat: i32 = mixed_glyphs.iter().map(|g| g.x_advance.0).sum();
    let mixed_target = Q26Pt(mixed_nat + 600);
    let mixed_pos =
        justify_shaped_line_multi_priority(&mixed_chars, 0, &mixed_glyphs, mixed_target);
    let mixed_right =
        mixed_pos.last().unwrap().x_q26.0 + mixed_pos.last().unwrap().effective_advance_q26.0;
    assert_eq!(mixed_right, mixed_target.0);
    assert!(mixed_pos[1].effective_advance_q26.0 > 512);
    assert!(mixed_pos[4].effective_advance_q26.0 > 512);

    let trail_chars: Vec<char> = "Pure Rust  ".chars().collect();
    let trail_glyphs = make_glyphs(&trail_chars);
    let visible_nat: i32 = trail_glyphs[..9].iter().map(|g| g.x_advance.0).sum();
    let trail_target = Q26Pt(visible_nat + 640);
    let trail_pos =
        justify_shaped_line_multi_priority(&trail_chars, 0, &trail_glyphs, trail_target);
    let last_vis_right = trail_pos[8].x_q26.0 + trail_pos[8].effective_advance_q26.0;
    assert_eq!(
        last_vis_right, trail_target.0,
        "last visible glyph must align flush to target width despite trailing spaces"
    );
    assert_eq!(trail_pos[9].effective_advance_q26.0, 256);
    assert_eq!(trail_pos[10].effective_advance_q26.0, 256);

    let hard_chars: Vec<char> = "Pure Rust\u{2028}".chars().collect();
    let hard_glyphs = make_glyphs(&hard_chars[..9]);
    let hard_pos =
        justify_shaped_line_multi_priority(&hard_chars, 0, &hard_glyphs, Q26Pt(visible_nat + 1000));
    assert_eq!(hard_pos[4].effective_advance_q26.0, 256);

    let word_chars: Vec<char> = "Supercalifragilistic".chars().collect();
    let word_glyphs = make_glyphs(&word_chars);
    let word_nat: i32 = word_glyphs.iter().map(|g| g.x_advance.0).sum();
    let word_target = Q26Pt(word_nat + 380);
    let word_pos = justify_shaped_line_multi_priority(&word_chars, 0, &word_glyphs, word_target);
    let word_right =
        word_pos.last().unwrap().x_q26.0 + word_pos.last().unwrap().effective_advance_q26.0;
    assert_eq!(word_right, word_target.0);

    let mut line = ShapedLine::default();
    line.glyphs = cjk_glyphs;
    line.total_advance = Q26Pt(cjk_nat);
    let suppressed =
        justify_shaped_line_in_place("日本語組版テスト", 0, &mut line, cjk_target, true);
    assert_eq!(line.total_advance.0, cjk_nat);
    assert_eq!(suppressed[0].effective_advance_q26.0, 512);

    let applied = justify_shaped_line_in_place("日本語組版テスト", 0, &mut line, cjk_target, false);
    assert_eq!(line.total_advance, cjk_target);
    assert_eq!(
        applied.last().unwrap().x_q26.0 + applied.last().unwrap().effective_advance_q26.0,
        cjk_target.0
    );
}

#[test]
fn arabic_contextual_shaping_on_dejavusans_and_fallback_preserves_ligatures_and_marks() {
    assert_eq!(
        ArabicJoiningType::classify('\u{06C1}'),
        ArabicJoiningType::DualJoining
    );
    assert_eq!(
        ArabicJoiningType::classify('\u{06CF}'),
        ArabicJoiningType::RightJoining
    );
    assert_eq!(
        ArabicJoiningType::classify('\u{06D5}'),
        ArabicJoiningType::RightJoining
    );
    assert_eq!(
        ArabicJoiningType::classify('\u{0674}'),
        ArabicJoiningType::NonJoining
    );
    assert_eq!(
        ArabicJoiningType::classify('\u{00AD}'),
        ArabicJoiningType::Transparent
    );

    let dejavu_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts")
        .join("DejaVuSans.ttf");
    if dejavu_path.exists() {
        let budget = SecurityBudget::strict_default();
        let face = pgx2_font::FontFace::load_path(&dejavu_path, 0, &budget)
            .expect("load bundled DejaVuSans");
        let mut cache = ShapingWordCache::new();
        let feats = OpenTypeFeatureSet::standard_horizontal();
        let fsz = Q26Pt::from_int_pt(16);

        let lam_alef_isol = TextShaper::shape_line_single_face(
            "لا",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert_eq!(lam_alef_isol.glyphs.len(), 1);
        assert_eq!(lam_alef_isol.glyphs[0].glyph_id, face.glyph_id('\u{FEFB}'));
        assert!(lam_alef_isol.glyphs[0].is_ligature);

        let beh_lam_alef = TextShaper::shape_line_single_face(
            "بلا",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert_eq!(beh_lam_alef.glyphs.len(), 2);
        assert_eq!(beh_lam_alef.glyphs[0].glyph_id, face.glyph_id('\u{FEFC}'));
        assert_ne!(beh_lam_alef.glyphs[1].glyph_id, face.glyph_id('ب'));

        let lam_fatha_alef = TextShaper::shape_line_single_face(
            "ل\u{064E}ا",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert_eq!(lam_fatha_alef.glyphs.len(), 2);
        assert_eq!(lam_fatha_alef.glyphs[0].glyph_id, face.glyph_id('\u{FEFB}'));
        assert!(lam_fatha_alef.glyphs[1].is_mark);
        assert_eq!(lam_fatha_alef.glyphs[1].x_advance, Q26Pt::ZERO);

        let diacritic_word = TextShaper::shape_line_single_face(
            "ب\u{064E}ت\u{0650}ر",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert_eq!(diacritic_word.glyphs.len(), 5);
        for g in &diacritic_word.glyphs {
            if g.is_mark {
                assert_eq!(g.x_advance, Q26Pt::ZERO);
            }
        }
        let plain_word = TextShaper::shape_line_single_face(
            "بتر",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert_eq!(
            diacritic_word.total_advance, plain_word.total_advance,
            "zero-width Arabic diacritics must preserve total base advance"
        );

        let zwj_init = TextShaper::shape_line_single_face(
            "ب\u{200D}",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert_eq!(zwj_init.glyphs.len(), 1);
        assert_ne!(
            zwj_init.glyphs[0].glyph_id,
            face.glyph_id('ب'),
            "trailing ZWJ must force Arabic initial form"
        );

        let zwnj_break = TextShaper::shape_line_single_face(
            "ل\u{200C}ا",
            0,
            &face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert_eq!(
            zwnj_break.glyphs.len(),
            2,
            "ZWNJ between lam and alef must prevent lam-alef ligature and be suppressed"
        );
        assert_eq!(zwnj_break.glyphs[0].glyph_id, face.glyph_id('ا'));
        assert_eq!(zwnj_break.glyphs[1].glyph_id, face.glyph_id('ل'));
    }

    let fallback_face = build_custom_cmap_font(
        &[
            (0x0627, 1),
            (0x0628, 2),
            (0x0644, 3),
            (0x064E, 4),
            (0xFE91, 10),
            (0xFEFC, 11),
            (0xFE96, 12),
            (0x062A, 5),
        ],
        &[
            500, 300, 600, 500, 250, 600, 500, 500, 500, 500, 550, 750, 580,
        ],
        Vec::new(),
    );
    let mut cache = ShapingWordCache::new();
    let feats = OpenTypeFeatureSet::standard_horizontal();
    let fsz = Q26Pt::from_int_pt(16);

    let fb_lig = TextShaper::shape_line_single_face(
        "بلا",
        0,
        &fallback_face,
        fsz,
        &feats,
        ParagraphDirection::Auto,
        &mut cache,
    );
    assert_eq!(fb_lig.glyphs.len(), 2);
    assert_eq!(fb_lig.glyphs[0].glyph_id, 11);
    assert!(fb_lig.glyphs[0].is_ligature);
    assert_eq!(fb_lig.glyphs[1].glyph_id, 10);

    let fb_mark = TextShaper::shape_line_single_face(
        "ب\u{064E}ت",
        0,
        &fallback_face,
        fsz,
        &feats,
        ParagraphDirection::Auto,
        &mut cache,
    );
    assert_eq!(fb_mark.glyphs.len(), 3);
    assert!(fb_mark
        .glyphs
        .iter()
        .any(|g| g.is_mark && g.x_advance == Q26Pt::ZERO));
    assert_eq!(
        fb_mark.total_advance,
        TextShaper::shape_line_single_face(
            "بت",
            0,
            &fallback_face,
            fsz,
            &feats,
            ParagraphDirection::Auto,
            &mut cache,
        )
        .total_advance
    );
}

#[test]
fn rtl_aat_kern_format1_applies_visual_order_advance_and_x_offset() {
    let geeza_path = std::path::Path::new("/System/Library/Fonts/GeezaPro.ttc");
    if !geeza_path.exists() {
        return;
    }
    let budget = SecurityBudget::strict_default();
    let face = pgx2_font::FontFace::load_preferred_face(geeza_path, "GeezaPro", &budget)
        .expect("load GeezaPro");
    let mut cache = ShapingWordCache::new();
    let fsz = Q26Pt::from_int_pt(11);
    let with_kern = OpenTypeFeatureSet::standard_horizontal();
    let mut no_kern = OpenTypeFeatureSet::standard_horizontal();
    no_kern.disable_tag(SfntTag::KERN);

    for word in ["والأرقام", "والتشكيل", "مرحبا"] {
        let shaped_kerned = TextShaper::shape_line_single_face(
            word,
            0,
            &face,
            fsz,
            &with_kern,
            ParagraphDirection::Auto,
            &mut cache,
        );
        let shaped_raw = TextShaper::shape_line_single_face(
            word,
            0,
            &face,
            fsz,
            &no_kern,
            ParagraphDirection::Auto,
            &mut cache,
        );
        assert!(
            shaped_kerned.total_advance.0 < shaped_raw.total_advance.0,
            "expected AAT Format 1 kern to tighten Arabic word {word:?}: kerned={} raw={}",
            shaped_kerned.total_advance.0,
            shaped_raw.total_advance.0
        );
        assert!(
            shaped_kerned.glyphs.iter().any(|g| g.x_offset.0 < 0),
            "expected RTL AAT kerned glyph in {word:?} to carry negative x_offset"
        );
    }
}
