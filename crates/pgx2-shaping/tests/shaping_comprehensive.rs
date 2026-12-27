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
        .map(|(i, &ch)| ShapedGlyph {
            face_id: 0,
            glyph_id: (ch as u16).max(1),
            cluster_utf16: i as u32,
            cluster_utf16_len: 1,
            x_advance: Q26Pt(if ch == ' ' { 256 } else { 448 }),
            y_advance: Q26Pt(0),
            x_offset: Q26Pt(0),
            y_offset: Q26Pt(0),
            bidi_level: 0,
            is_ligature: false,
            is_mark: false,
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
