#![forbid(unsafe_code)]

//! Word-processing document paginator (`paginate_snapshot_cached`).

use crate::fast_relayout::emit_column_rules_if_needed;
use crate::keep_widow_solver::{
    solve_paragraph_line_split, BalancedColumnSolver, BreakChainBitset, ParagraphBreakFlags64,
    ParagraphMetricDescriptor, ParagraphSplitDecision,
};
use crate::paginator_attachments::{
    try_paginate_inline_attachment, AttachmentMaps, PaginatorFlowState,
};
use crate::paginator_objects::{
    attach_floating_page_objects, flush_page_scene, measure_footnotes_reserve_q26,
    paginate_vertical_writing_mode, typeset_equation_with_layout_metrics,
    wrap_directions_from_hints, PageMetricsSpec,
};
use crate::shaping_wrap::{
    apply_cjk_fallback_line_metrics, build_inline_segments_from_runs, compute_line_metrics,
    ensure_doc_metadata, fallback_para_style, measure_char_q26, measure_token_for_style_at_u16,
    pack_single_line_for_style, resolve_sections_for_snapshot, shape_paragraph_with_runs_ext,
    shape_single_line_for_style, tokenize_line_units,
};
use crate::wave4_orchestrator::{enhance_word_processing_scene, paginate_page_layout_mode};
use crate::*;
use pgx2_contracts::{Q26Pt, SecurityBudget};
use pgx2_font::{substitute_font_metrics, FontFace};
use pgx2_model::{
    BodyStorageSnapshot, DocumentMode, ExtendedParagraphStyle, FloatingShape, FootnoteEntry,
    InlineImage, LineSpacingMode, ListKind, ModelError, NumberAttachmentKind, NumberAttachmentSpan,
    PagesChart, PagesDocument, PagesEquation, PagesTable, ParagraphStyleSummary, SectionStartKind,
    ShapeAnchor, TabStopAlignment, TextAlignment, OBJECT_REPLACEMENT_CHAR, SECTION_BREAK_CHAR,
};
use pgx2_shaping::{justify_shaped_line_in_place, ShapingWordCache};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

fn is_rtl_script_char(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x0590..=0x05FF
            | 0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFF
    )
}

/// Expands line height and baseline offset when Arabic or Hebrew characters on a line
/// are missing from their effective segment font and trigger a taller fallback font.
#[allow(clippy::too_many_arguments)]
fn apply_rtl_fallback_line_metrics(
    display_text: &str,
    segments: &[InlineSegment],
    font_fp: FpPt,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    cfg: &LayoutConfig,
    line_h: &mut i32,
    baseline_off: &mut i32,
) {
    if matches!(
        ext_style.and_then(|e| e.line_spacing),
        Some(LineSpacingMode::ExactPt(_))
    ) {
        return;
    }
    if !display_text.chars().any(is_rtl_script_char) {
        return;
    }
    let Some(reg) = cfg.font_registry.as_ref() else {
        return;
    };
    let q_size = Q26Pt(font_fp.0);
    let mut best_union_lh = 0i32;
    let mut best_max_asc = 0i32;

    let mut check_run = |text: &str, fam: &str, bold: bool, italic: bool| {
        if !text.chars().any(is_rtl_script_char) {
            return;
        }
        let is_mono = fam.contains("Menlo") || fam.contains("Mono") || fam.contains("Courier");
        let Some((prim_id, prim_face)) = cfg.resolve_face_for_style(fam, bold, italic, is_mono)
        else {
            return;
        };
        if substitute_font_metrics(fam, prim_face, style.font_size_pt, is_mono).is_some() {
            return;
        }
        let Some(sample_ch) = text
            .chars()
            .find(|&c| is_rtl_script_char(c) && prim_face.glyph_id(c) == 0)
        else {
            return;
        };
        let Some((fb_id, _)) = reg.resolve_char_fallback(prim_id, sample_ch) else {
            return;
        };
        let Some(fb) = reg.face(fb_id) else {
            return;
        };
        let prim_asc = prim_face
            .design_units_to_q26(prim_face.typographic_ascender().max(0) as i32, q_size)
            .0;
        let prim_desc = prim_face
            .design_units_to_q26((-prim_face.typographic_descender()).max(0) as i32, q_size)
            .0;
        let prim_gap = prim_face
            .design_units_to_q26(prim_face.typographic_line_gap().max(0) as i32, q_size)
            .0;
        let fb_asc = fb
            .design_units_to_q26(fb.hhea.ascender.max(0) as i32, q_size)
            .0;
        let fb_desc = fb
            .design_units_to_q26((-fb.hhea.descender).max(0) as i32, q_size)
            .0;
        let fb_gap = fb
            .design_units_to_q26(fb.hhea.line_gap.max(0) as i32, q_size)
            .0;
        let fb_total = fb_asc + fb_desc + fb_gap;
        if fb_total <= prim_asc + prim_desc + prim_gap || fb_total <= *line_h {
            return;
        }
        let max_asc = prim_asc.max(fb_asc);
        let max_desc = prim_desc.max(fb_desc);
        let max_gap = prim_gap.max(fb_gap);
        let union_lh = max_asc + max_desc + max_gap;
        if union_lh > best_union_lh {
            best_union_lh = union_lh;
            best_max_asc = max_asc;
        }
    };

    if segments.is_empty() {
        check_run(
            display_text,
            &style.font_family,
            style.bold_heading,
            style.italic,
        );
    } else {
        for seg in segments {
            let fam = seg
                .font_family
                .as_deref()
                .filter(|f| !f.is_empty())
                .unwrap_or(&style.font_family);
            check_run(&seg.text, fam, seg.bold, seg.italic);
        }
    }

    if best_union_lh <= 0 {
        return;
    }
    let mut union_lh = best_union_lh;
    match ext_style.and_then(|e| e.line_spacing) {
        Some(LineSpacingMode::Multiple(mult)) if mult > 0.1 && mult < 10.0 => {
            union_lh = ((union_lh as f32) * mult).round() as i32;
        }
        Some(LineSpacingMode::AtLeastPt(pt)) => {
            union_lh = union_lh.max(FpPt::from_f32(pt.max(1.0)).0);
        }
        Some(LineSpacingMode::MaximumPt(pt)) => {
            union_lh = union_lh.min(FpPt::from_f32(pt.max(1.0)).0).max(font_fp.0);
        }
        Some(LineSpacingMode::BetweenPt(_)) => {}
        _ => {
            if let Some(mult) = style.line_spacing_multiple {
                if mult > 0.5 && mult < 5.0 {
                    union_lh = ((union_lh as f32) * mult).round() as i32;
                }
            }
        }
    }
    if union_lh > *line_h {
        *line_h = union_lh;
    }
    let target_bo = best_max_asc.min(*line_h - (font_fp.0 >> 3));
    if target_bo > *baseline_off {
        *baseline_off = target_bo;
    }
}

fn format_cjk_numeral(mut n: u32) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    if n == 0 {
        return DIGITS[0].to_string();
    }
    if n < 10 {
        return DIGITS[n as usize].to_string();
    }
    if n < 100 {
        let tens = n / 10;
        let ones = n % 10;
        let mut s = String::new();
        if tens > 1 {
            s.push(DIGITS[tens as usize]);
        }
        s.push('十');
        if ones > 0 {
            s.push(DIGITS[ones as usize]);
        }
        return s;
    }
    let mut rev = Vec::new();
    while n > 0 {
        rev.push(DIGITS[(n % 10) as usize]);
        n /= 10;
    }
    rev.into_iter().rev().collect()
}

fn format_hangul_syllable(n: u32) -> String {
    const SYLLABLES: [char; 14] = [
        '가', '나', '다', '라', '마', '바', '사', '아', '자', '차', '카', '타', '파', '하',
    ];
    SYLLABLES[(n.saturating_sub(1) as usize) % SYLLABLES.len()].to_string()
}

fn format_hangul_jamo(n: u32) -> String {
    const JAMO: [char; 14] = [
        'ㄱ', 'ㄴ', 'ㄷ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅅ', 'ㅇ', 'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ',
    ];
    JAMO[(n.saturating_sub(1) as usize) % JAMO.len()].to_string()
}

fn format_circled_numeral(n: u32) -> String {
    if (1..=20).contains(&n) {
        char::from_u32(0x2460 + (n - 1))
            .map(|c| c.to_string())
            .unwrap_or_else(|| format!("({})", n))
    } else if (21..=35).contains(&n) {
        char::from_u32(0x3251 + (n - 21))
            .map(|c| c.to_string())
            .unwrap_or_else(|| format!("({})", n))
    } else {
        format!("({})", n)
    }
}

fn format_arabic_indic(n: u32) -> String {
    n.to_string()
        .chars()
        .map(|c| {
            if c.is_ascii_digit() {
                char::from_u32(0x0660 + ((c as u32) - ('0' as u32))).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn format_hebrew_numeral(n: u32) -> String {
    const LETTERS: [char; 22] = [
        'א', 'ב', 'ג', 'ד', 'ה', 'ו', 'ז', 'ח', 'ט', 'י', 'כ', 'ל', 'מ', 'נ', 'ס', 'ע', 'פ', 'צ',
        'ק', 'ר', 'ש', 'ת',
    ];
    LETTERS[(n.saturating_sub(1) as usize) % LETTERS.len()].to_string()
}

fn title_case_unicode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start_of_word = true;
    for ch in s.chars() {
        if ch.is_alphabetic() {
            if start_of_word {
                for up in ch.to_uppercase() {
                    out.push(up);
                }
                start_of_word = false;
            } else {
                out.push(ch);
            }
        } else {
            out.push(ch);
            if ch.is_whitespace() || matches!(ch, '-' | '/' | '(' | '[' | '"' | '“' | '‘') {
                start_of_word = true;
            }
        }
    }
    out
}

fn build_page_metrics_spec(
    page_w_pt: f32,
    page_h_pt: f32,
    setup: &pgx2_model::PageSetup,
    is_legacy09: bool,
    has_header: bool,
    has_footer: bool,
) -> PageMetricsSpec {
    let page_w = FpPt::from_f32(page_w_pt);
    let page_h = FpPt::from_f32(page_h_pt);
    let left_m = FpPt::from_f32(setup.left_margin_pt);
    let right_m = FpPt::from_f32(setup.right_margin_pt);
    let mut top_m = FpPt::from_f32(setup.top_margin_pt);
    let mut bot_m = FpPt::from_f32(setup.bottom_margin_pt);
    let mut header_y = FpPt::from_f32(setup.header_margin_pt);
    let footer_y = FpPt(page_h.0 - FpPt::from_f32(setup.footer_margin_pt + 2.85).0);

    if is_legacy09 {
        if (has_header || setup.header_margin_pt >= 12.0)
            && setup.top_margin_pt <= setup.header_margin_pt + 12.0
        {
            header_y = FpPt(header_y.0 + FpPt::from_f32(9.1).0);
            top_m = FpPt(top_m.0.max(FpPt::from_f32(setup.header_margin_pt + 11.6).0));
        }
    } else {
        if has_header && setup.header_margin_pt >= 12.0 {
            header_y = FpPt(header_y.0 + FpPt::from_f32(9.1).0);
        }
        if has_header && setup.top_margin_pt <= setup.header_margin_pt + 12.0 {
            top_m = FpPt(top_m.0.max(FpPt::from_f32(setup.header_margin_pt + 11.6).0));
        } else if !has_header
            && setup.header_margin_pt >= 12.0
            && setup.top_margin_pt <= setup.header_margin_pt + 14.5
        {
            top_m = FpPt(
                top_m
                    .0
                    .max(FpPt::from_f32(setup.header_margin_pt + 14.89).0),
            );
        }
        if !has_footer
            && setup.footer_margin_pt >= 12.0
            && setup.bottom_margin_pt <= setup.footer_margin_pt + 14.5
        {
            bot_m = FpPt(bot_m.0.max(FpPt::from_f32(setup.footer_margin_pt + 14.0).0));
        }
    }

    let base_avail_w = (page_w.0 - left_m.0 - right_m.0).max(FpPt::SCALE * 40);
    let base_max_y_raw = (page_h.0 - bot_m.0).max(top_m.0 + FpPt::SCALE * 60);
    let base_max_y = if has_footer {
        base_max_y_raw
            .min(footer_y.0 - FpPt::from_f32(20.0).0)
            .max(top_m.0 + FpPt::SCALE * 60)
    } else {
        base_max_y_raw
    };
    let fn_bottom_y = if has_footer {
        base_max_y_raw
            .min(footer_y.0 - FpPt::from_f32(8.7).0)
            .max(top_m.0 + FpPt::SCALE * 60)
    } else {
        base_max_y_raw + FpPt::from_f32(2.4).0
    };
    PageMetricsSpec {
        page_w,
        page_h,
        left_m,
        right_m,
        top_m,
        bot_m,
        header_y,
        footer_y,
        base_avail_w,
        base_max_y,
        fn_bottom_y,
    }
}

fn attach_line_text_effects(
    line_u16_start: u32,
    segments: &[InlineSegment],
    para_style_id: ObjectId,
    char_runs: &[pgx2_model::StyleRun],
    extra_char_effects: &BTreeMap<ObjectId, InlineTextEffects>,
    out: &mut BTreeMap<(u32, usize), InlineTextEffects>,
) {
    if extra_char_effects.is_empty() {
        return;
    }
    let para_eff = extra_char_effects.get(&para_style_id);
    let mut seg_u16 = line_u16_start;
    for (seg_idx, seg) in segments.iter().enumerate() {
        let run_eff = char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= seg_u16)
            .and_then(|r| r.style_id)
            .and_then(|id| extra_char_effects.get(&id));
        if let Some(eff) = run_eff.or(para_eff) {
            let mut filtered = eff.clone();
            if !seg.underline {
                filtered.underline_kind = crate::scene_types::TextDecorationKind::Single;
                filtered.underline_color_hex = None;
                filtered.underline_width = None;
                filtered.underline_word_only = false;
            }
            if !seg.strikethrough {
                filtered.strikethrough_kind = crate::scene_types::TextDecorationKind::Single;
                filtered.strikethrough_color_hex = None;
                filtered.strikethrough_width = None;
                filtered.strikethrough_word_only = false;
            }
            if !filtered.is_empty() {
                out.insert((line_u16_start, seg_idx), filtered);
            }
        }
        seg_u16 = seg_u16.saturating_add(seg.text.encode_utf16().count() as u32);
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_line_rubies(
    l_text: &str,
    u_start: u32,
    u_end: u32,
    line_x_q26: i32,
    line_top_y_q26: i32,
    font_fp: FpPt,
    bold: bool,
    color_hex: &str,
    font_family: &str,
    ruby_runs: &[(u32, u32, String)],
    cfg: &LayoutConfig,
    out: &mut Vec<RubyAnnotationOverlay>,
) {
    if ruby_runs.is_empty() || l_text.is_empty() {
        return;
    }
    for (r_start, r_end, ruby_text) in ruby_runs {
        if *r_start >= u_start && *r_start < u_end && !ruby_text.is_empty() {
            let mut rem = r_start.saturating_sub(u_start);
            let mut prefix_w = 0i32;
            for ch in l_text.chars() {
                if rem == 0 {
                    break;
                }
                prefix_w = prefix_w.saturating_add(measure_char_q26(ch, font_fp, bold, cfg));
                rem = rem.saturating_sub(ch.len_utf16() as u32);
            }
            let ruby_fs = FpPt(((font_fp.0 * 50) / 100).max(FpPt::from_f32(5.0).0));
            out.push(RubyAnnotationOverlay {
                ruby_text: ruby_text.clone(),
                base_utf16_start: *r_start,
                base_utf16_end: *r_end,
                x: FpPt(line_x_q26.saturating_add(prefix_w)),
                baseline_y: FpPt(line_top_y_q26.saturating_add(ruby_fs.0 / 4)),
                font_size: ruby_fs,
                color_hex: color_hex.to_string(),
                font_family: font_family.to_string(),
            });
        }
    }
}

pub fn paginate_snapshot_cached(
    doc: &mut PagesDocument,
    snap: &BodyStorageSnapshot,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> Result<SceneGraph, ModelError> {
    let _ = ensure_doc_metadata(doc, cache)?;
    let body_drop_cap_runs = doc.body_drop_cap_runs().unwrap_or_default();
    let anchored_drawable_para_offsets = doc.anchored_drawable_para_offsets().unwrap_or_default();
    let meta = cache.doc_meta.take().ok_or(ModelError::NotPagesDocument)?;
    let mut active_drawable_scene = meta.drawable_scene.clone();
    let mut unplaced_anchored_drawables: std::collections::BTreeSet<ObjectId> =
        anchored_drawable_para_offsets.keys().copied().collect();
    let mut anchored_drawables_by_u16: BTreeMap<u32, Vec<(ObjectId, f32)>> = BTreeMap::new();
    for (&did, &(u16_pos, v_off)) in &anchored_drawable_para_offsets {
        anchored_drawables_by_u16
            .entry(u16_pos)
            .or_default()
            .push((did, v_off));
    }
    let setup = &meta.setup;
    let fallback_style = fallback_para_style();

    let has_header = !setup.header_text.is_empty()
        || meta.section_masters.iter().any(|m| {
            !m.odd_recto_header.is_empty()
                || !m.first_page_header.is_empty()
                || !m.even_verso_header.is_empty()
        });
    let has_footer = !setup.footer_text.is_empty()
        || meta.section_masters.iter().any(|m| {
            !m.odd_recto_footer.is_empty()
                || !m.first_page_footer.is_empty()
                || !m.even_verso_footer.is_empty()
        });
    let mut page_spec = build_page_metrics_spec(
        setup.page_width_pt,
        setup.page_height_pt,
        setup,
        meta.is_legacy09,
        has_header,
        has_footer,
    );
    let mut left_m = page_spec.left_m;
    let mut top_m = page_spec.top_m;
    if cfg.writing_mode.is_vertical() && cfg.active_shaping_face(false).is_some() {
        return Ok(paginate_vertical_writing_mode(
            snap, meta, cfg, cache, &page_spec,
        ));
    }

    let sections = resolve_sections_for_snapshot(snap, &meta.column_styles, &meta.section_objects);
    if let Some(&(sw, sh)) = sections
        .first()
        .and_then(|s| meta.section_page_dims.get(&s.section_id))
    {
        page_spec =
            build_page_metrics_spec(sw, sh, setup, meta.is_legacy09, has_header, has_footer);
        left_m = page_spec.left_m;
        top_m = page_spec.top_m;
    }

    if meta.document_mode == DocumentMode::PageLayout {
        let res = paginate_page_layout_mode(snap, &sections, &meta, cfg, &mut cache.word_cache);
        cache.doc_meta = Some(meta);
        return res;
    }

    let mut table_by_u16: BTreeMap<u32, &PagesTable> = BTreeMap::new();
    for t in &meta.tables {
        if t.ext.floating_pos_pt.is_none() {
            table_by_u16.insert(t.anchor_utf16, t);
        }
    }
    let mut image_by_u16: BTreeMap<u32, &InlineImage> = BTreeMap::new();
    for im in &meta.images {
        image_by_u16.insert(im.anchor_utf16, im);
    }
    let mut chart_by_u16: BTreeMap<u32, &PagesChart> = BTreeMap::new();
    for ch in &meta.charts {
        if let ShapeAnchor::TextAnchored { anchor_utf16, .. } = ch.anchor {
            chart_by_u16.insert(anchor_utf16, ch);
        }
    }
    let mut equation_by_u16: BTreeMap<u32, &PagesEquation> = BTreeMap::new();
    for eq in &meta.equations {
        if let ShapeAnchor::TextAnchored { anchor_utf16, .. } = eq.anchor {
            equation_by_u16.insert(anchor_utf16, eq);
        }
    }
    let mut footnote_by_u16: BTreeMap<u32, &FootnoteEntry> = BTreeMap::new();
    for fn_ent in &meta.footnotes {
        footnote_by_u16.insert(fn_ent.anchor_utf16, fn_ent);
    }
    let mut num_att_by_u16: BTreeMap<u32, &NumberAttachmentSpan> = BTreeMap::new();
    for na in &meta.number_attachments {
        num_att_by_u16.insert(na.utf16_index, na);
    }
    let mut anchored_shapes_by_u16: BTreeMap<u32, Vec<&FloatingShape>> = BTreeMap::new();
    for sh in &meta.floating_shapes {
        if let ShapeAnchor::TextAnchored { anchor_utf16, .. } = sh.anchor {
            anchored_shapes_by_u16
                .entry(anchor_utf16)
                .or_default()
                .push(sh);
        }
    }
    let mut inline_toc_heights: BTreeMap<u32, (ObjectId, i32, i32)> = BTreeMap::new();
    if meta
        .toc_definitions
        .iter()
        .any(|t| t.anchor_utf16 > 0 && t.canvas_page_index.is_none())
    {
        let style_vec: Vec<_> = meta.style_map.values().cloned().collect();
        let sec_starts: Vec<u32> = sections.iter().map(|s| s.utf16_start).collect();
        let cands = pgx2_model::harvest_toc_candidates(
            snap,
            &style_vec,
            &sec_starts,
            if meta.linked_threads.is_empty() {
                None
            } else {
                Some(&meta.linked_threads)
            },
            true,
        );
        for t in &meta.toc_definitions {
            if t.anchor_utf16 > 0 && t.canvas_page_index.is_none() {
                let est = crate::toc_paginator::TocFixedPointSolver::estimate_toc_total_height_q26(
                    t,
                    &meta.toc_definitions,
                    &cands,
                );
                let first_sb =
                    crate::toc_paginator::TocFixedPointSolver::first_entry_space_before_q26(
                        t,
                        &meta.toc_definitions,
                        &cands,
                    );
                inline_toc_heights.insert(t.anchor_utf16, (t.toc_id, est, first_sb));
            }
        }
    }

    let mut base_avail_w = page_spec.base_avail_w;
    let mut base_max_y = page_spec.base_max_y;

    let raw_paras: Vec<&str> = snap.text.split(['\n', '\r']).collect();
    let mut sec_est_heights: Vec<i32> = vec![0; sections.len()];
    let mut sec_est_prev_sa: Vec<i32> = vec![0; sections.len()];
    let mut sec_has_explicit_col_breaks: Vec<bool> = vec![false; sections.len()];
    let mut sec_para_descs: Vec<Vec<ParagraphMetricDescriptor>> = vec![Vec::new(); sections.len()];
    {
        let mut scan_u16 = 0u32;
        for &rp in &raw_paras {
            let plen = rp.encode_utf16().count() as u32;
            let s_idx = sections
                .iter()
                .enumerate()
                .rev()
                .find(|(_, s)| scan_u16 >= s.utf16_start)
                .map(|(i, _)| i)
                .unwrap_or(0);
            if rp.contains('\u{000C}') {
                sec_has_explicit_col_breaks[s_idx] = true;
            }
            let n_cols = sections[s_idx].columns.column_count();
            if n_cols > 1 && rp != "\u{0004}" {
                let cols_g = sections[s_idx]
                    .columns
                    .resolve_columns_q26(base_avail_w, FpPt::SCALE);
                let col_w = cols_g.first().map(|c| c.1).unwrap_or(base_avail_w);
                if rp.trim() == "\u{FFFC}" {
                    let lead = rp.chars().take_while(|c| c.is_whitespace()).count() as u32;
                    let att_off = scan_u16 + lead;
                    let mut att_h = 0i32;
                    if let Some(tbl) = table_by_u16.get(&att_off) {
                        let th: f32 = (0..tbl.rows)
                            .map(|r| {
                                tbl.ext
                                    .row_heights_pt
                                    .get(r as usize)
                                    .copied()
                                    .unwrap_or(tbl.default_row_height_pt)
                                    .max(8.0)
                            })
                            .sum::<f32>()
                            + 16.0;
                        att_h = FpPt::from_f32(th).0;
                    } else if let Some(im) = image_by_u16.get(&att_off) {
                        att_h = FpPt::from_f32(im.height_pt + 12.0).0;
                    } else if let Some(ch) = chart_by_u16.get(&att_off) {
                        att_h = FpPt::from_f32(ch.spec.height_pt + 12.0).0;
                    } else if equation_by_u16.contains_key(&att_off) {
                        att_h = FpPt::from_f32(52.0).0;
                    }
                    if att_h > 0 {
                        sec_est_heights[s_idx] += att_h;
                        sec_para_descs[s_idx].push(ParagraphMetricDescriptor {
                            flags: ParagraphBreakFlags64::pack(
                                false, true, false, false, false, false, false, true, 1, 1, 0, 0,
                                1, att_h,
                            ),
                            line_count: 1,
                            line_height_q26: att_h,
                            space_before_q26: 0,
                            space_after_q26: 0,
                            extra_box_padding_q26: 0,
                        });
                    }
                    scan_u16 += plen + 1;
                    continue;
                }
                let scan_lead_breaks = rp
                    .chars()
                    .take_while(|&c| c == '\u{0005}' || c == '\u{000C}' || c == SECTION_BREAK_CHAR)
                    .count() as u32;
                let st = snap
                    .para_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= scan_u16 + scan_lead_breaks && r.style_id.is_some())
                    .and_then(|r| r.style_id)
                    .and_then(|id| meta.style_map.get(&id))
                    .unwrap_or(&fallback_style);
                let font_fp = FpPt::from_f32(st.font_size_pt);
                let (lh, _) = compute_line_metrics(font_fp, st.bold_heading, cfg);
                let approx_w: i32 = rp
                    .chars()
                    .map(|c| measure_char_q26(c, font_fp, st.bold_heading, cfg))
                    .sum();
                let est_lines = ((approx_w.max(1) + col_w - 1) / col_w.max(64)).max(1);
                let sb = FpPt::from_f32(st.space_before_pt).0;
                let sa = FpPt::from_f32(st.space_after_pt).0;
                let eff_sb = if sec_est_heights[s_idx] > 0 {
                    sb.saturating_sub(sec_est_prev_sa[s_idx]).max(0)
                } else {
                    0
                };
                let body_h = est_lines.saturating_mul(lh);
                sec_est_heights[s_idx] = sec_est_heights[s_idx]
                    .saturating_add(body_h)
                    .saturating_add(eff_sb)
                    .saturating_add(sa);
                sec_est_prev_sa[s_idx] = sa;
                let bp = meta.break_policies.get(&st.id).copied().unwrap_or_default();
                sec_para_descs[s_idx].push(ParagraphMetricDescriptor {
                    flags: ParagraphBreakFlags64::from_style_and_policy(
                        st,
                        bp,
                        0,
                        est_lines as usize,
                        body_h,
                    ),
                    line_count: est_lines as usize,
                    line_height_q26: lh,
                    space_before_q26: eff_sb,
                    space_after_q26: sa,
                    extra_box_padding_q26: 0,
                });
            }
            scan_u16 += plen + 1;
        }
    }
    let sec_balanced_target_h: Vec<i32> = sections
        .iter()
        .enumerate()
        .map(|(s_idx, sec)| {
            let n_cols = sec.columns.column_count();
            if n_cols <= 1 || sec_has_explicit_col_breaks[s_idx] || sec_para_descs[s_idx].is_empty()
            {
                return 0;
            }
            let cap = (base_max_y - top_m.0).max(FpPt::SCALE * 48);
            let chains = BreakChainBitset::from_descriptors(&sec_para_descs[s_idx]);
            let plan = BalancedColumnSolver::solve(&sec_para_descs[s_idx], &chains, n_cols, cap);
            plan.target_column_height_q26
        })
        .collect();

    let mut pages: Vec<PageScene> = Vec::new();
    let mut block_metrics: Vec<BlockLayoutMetric> = Vec::new();
    let mut anchored_shape_pages: BTreeMap<ObjectId, usize> = BTreeMap::new();

    let mut cur_prims: Vec<PagePrimitive> = Vec::new();
    let mut cur_lines: Vec<PositionedLine> = Vec::new();
    let mut cur_hits: Vec<HitRect> = Vec::new();
    let mut cur_footnotes: Vec<FootnoteEntry> = Vec::new();
    let mut cur_text_effects: BTreeMap<(u32, usize), InlineTextEffects> = BTreeMap::new();
    let mut cur_rubies: Vec<RubyAnnotationOverlay> = Vec::new();
    let shape_wrap_dirs = wrap_directions_from_hints(&meta.shape_extended_hints);
    let build_active_wrap_grid =
        |page_i: usize,
         scene: &pgx2_drawable::DrawableSceneLayer,
         unplaced: &std::collections::BTreeSet<ObjectId>| {
            let mut grid = if unplaced.is_empty() {
                FloatingWrapBitGrid::from_page_shapes_and_drawables_with_policies(
                    page_i,
                    &meta.floating_shapes,
                    &shape_wrap_dirs,
                    scene,
                    &meta.alpha_images,
                    FpPt::SCALE,
                )
            } else {
                let mut filtered = scene.clone();
                filtered.nodes.retain(|n| !unplaced.contains(&n.id));
                FloatingWrapBitGrid::from_page_shapes_and_drawables_with_policies(
                    page_i,
                    &meta.floating_shapes,
                    &shape_wrap_dirs,
                    &filtered,
                    &meta.alpha_images,
                    FpPt::SCALE,
                )
            };
            for tbl in &meta.tables {
                if let Some((pidx, tx, ty)) = tbl.ext.floating_pos_pt {
                    if (pidx as usize) == page_i {
                        let tw: f32 = tbl.col_widths_pt.iter().copied().sum::<f32>().max(40.0);
                        let th: f32 = (0..tbl.rows)
                            .map(|r| {
                                tbl.ext
                                    .row_heights_pt
                                    .get(r as usize)
                                    .copied()
                                    .unwrap_or(tbl.default_row_height_pt)
                                    .max(8.0)
                            })
                            .sum::<f32>()
                            .max(16.0);
                        let margin = 12.0f32;
                        let x0 = FpPt::from_f32((tx - margin).max(0.0)).0;
                        let x1 = FpPt::from_f32(tx + tw + margin).0;
                        let y0 = FpPt::from_f32((ty - margin).max(0.0)).0;
                        let y1 = FpPt::from_f32(ty + th + margin).0;
                        grid.insert_obstacle(crate::wrap_bitgrid::WrapObstacle {
                            shape_id: tbl.table_info_id,
                            x_left_q26: x0,
                            x_right_q26: x1,
                            y_top_q26: y0,
                            y_bottom_q26: y1,
                            full_width_barrier: true,
                        });
                    }
                }
            }
            grid
        };
    let mut cur_wrap_grid =
        build_active_wrap_grid(0, &active_drawable_scene, &unplaced_anchored_drawables);

    let resolve_section_cols_and_top =
        |sec: &pgx2_model::PagesSection, spec: &PageMetricsSpec| -> (Vec<(i32, i32)>, i32) {
            let pad = sec
                .column_style_id
                .and_then(|cid| meta.column_style_paddings.get(&cid))
                .copied()
                .unwrap_or([0.0; 4]);
            let pad_l = FpPt::from_f32(pad[0]).0;
            let pad_r = FpPt::from_f32(pad[2]).0;
            let eff_w = (spec.base_avail_w - pad_l - pad_r).max(FpPt::SCALE * 40);
            let mut geom = sec.columns.resolve_columns_q26(eff_w, FpPt::SCALE);
            if pad_l > 0 {
                for (cx, _) in &mut geom {
                    *cx += pad_l;
                }
            }
            let sec_top = if pad[1] > 0.0 {
                spec.top_m.0 + FpPt::from_f32(pad[1]).0
            } else {
                spec.top_m.0
            };
            (geom, sec_top)
        };

    let mut active_sec_idx = 0usize;
    let (mut cols_geom, sec0_top) = resolve_section_cols_and_top(&sections[0], &page_spec);
    let mut cur_col = 0usize;
    let mut sec_band_top_y = sec0_top;
    let mut cur_y = sec0_top;
    let mut col_max_y = sec0_top;
    let mut sec_remaining_h = sec_est_heights[0];

    let measure_footnotes_reserve = |existing: &[FootnoteEntry],
                                     pending: &[FootnoteEntry],
                                     avail_w: i32,
                                     wc: &mut ShapingWordCache|
     -> i32 {
        measure_footnotes_reserve_q26(existing, pending, avail_w, &meta, cfg, wc)
    };
    let flush_page = |pages: &mut Vec<PageScene>,
                      prims: &mut Vec<PagePrimitive>,
                      lines: &mut Vec<PositionedLine>,
                      hits: &mut Vec<HitRect>,
                      page_fns: &mut Vec<FootnoteEntry>,
                      text_effects: &mut BTreeMap<(u32, usize), InlineTextEffects>,
                      rubies: &mut Vec<RubyAnnotationOverlay>,
                      wrap_grid: &mut FloatingWrapBitGrid,
                      wc: &mut ShapingWordCache,
                      spec: &PageMetricsSpec| {
        flush_page_scene(
            pages,
            prims,
            lines,
            hits,
            page_fns,
            text_effects,
            rubies,
            wrap_grid,
            wc,
            &meta,
            setup,
            cfg,
            spec,
        );
    };
    let mut u16_cursor = 0u32;
    let mut prev_space_after: i32 = 0;
    let mut list_state_by_style: BTreeMap<ObjectId, ([u32; 9], usize)> = BTreeMap::new();

    for (b_idx, &raw_para) in raw_paras.iter().enumerate() {
        let para_u16_len = raw_para.encode_utf16().count() as u32;
        let para_u16_end = u16_cursor + para_u16_len;

        let leading_sec_breaks = raw_para
            .chars()
            .take_while(|&c| c == SECTION_BREAK_CHAR)
            .count() as u32;
        let target_sec_idx = sections
            .iter()
            .enumerate()
            .rev()
            .find(|(_, s)| u16_cursor + leading_sec_breaks >= s.utf16_start)
            .map(|(i, _)| i)
            .unwrap_or(0);

        if target_sec_idx != active_sec_idx {
            col_max_y = col_max_y.max(cur_y);
            emit_column_rules_if_needed(
                &mut cur_prims,
                sections[active_sec_idx].show_column_rule,
                left_m.0,
                &cols_geom,
                sec_band_top_y,
                col_max_y,
            );
            active_sec_idx = target_sec_idx;
            let next_spec = if let Some(&(sw, sh)) = meta
                .section_page_dims
                .get(&sections[active_sec_idx].section_id)
            {
                build_page_metrics_spec(sw, sh, setup, meta.is_legacy09, has_header, has_footer)
            } else {
                build_page_metrics_spec(
                    setup.page_width_pt,
                    setup.page_height_pt,
                    setup,
                    meta.is_legacy09,
                    has_header,
                    has_footer,
                )
            };
            let dims_changed =
                next_spec.page_w != page_spec.page_w || next_spec.page_h != page_spec.page_h;
            let sec_start_kind = if dims_changed {
                SectionStartKind::NextPage
            } else {
                sections[active_sec_idx].start_kind
            };
            sec_remaining_h = sec_est_heights[active_sec_idx];
            cur_col = 0;
            prev_space_after = 0;

            match sec_start_kind {
                SectionStartKind::ContinuousSamePage => {
                    let (next_geom, next_sec_top) =
                        resolve_section_cols_and_top(&sections[active_sec_idx], &page_spec);
                    cols_geom = next_geom;
                    let next_top = if !cur_lines.is_empty() || !cur_prims.is_empty() {
                        col_max_y
                    } else {
                        next_sec_top
                    };
                    if next_top + FpPt::from_f32(28.0).0 > base_max_y {
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_text_effects,
                            &mut cur_rubies,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                            &page_spec,
                        );
                        sec_band_top_y = next_sec_top;
                    } else {
                        sec_band_top_y = next_top;
                    }
                    cur_y = sec_band_top_y;
                    col_max_y = sec_band_top_y;
                }
                SectionStartKind::NextPage
                | SectionStartKind::OddPage
                | SectionStartKind::EvenPage => {
                    if !cur_lines.is_empty() || !cur_prims.is_empty() {
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_text_effects,
                            &mut cur_rubies,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                            &page_spec,
                        );
                    }
                    page_spec = next_spec;
                    left_m = page_spec.left_m;
                    top_m = page_spec.top_m;
                    base_avail_w = page_spec.base_avail_w;
                    base_max_y = page_spec.base_max_y;
                    let (next_geom, next_sec_top) =
                        resolve_section_cols_and_top(&sections[active_sec_idx], &page_spec);
                    cols_geom = next_geom;
                    sec_band_top_y = next_sec_top;
                    cur_y = next_sec_top;
                    col_max_y = next_sec_top;
                }
            }
        }

        if raw_para == "\u{0004}" {
            let (col_rel_x, col_w) = cols_geom[cur_col];
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: FpPt(left_m.0 + col_rel_x),
                x_right: FpPt(left_m.0 + col_rel_x + col_w),
                y_top: FpPt(cur_y),
                y_bottom: FpPt(cur_y),
                fingerprint: 0x0004,
            });
            u16_cursor = para_u16_end + 1;
            continue;
        }

        if !unplaced_anchored_drawables.is_empty() {
            let mut shifted_pre = false;
            let mut pre_inline_group_h: i32 = 0;
            let standalone_pre = raw_para.trim_matches(|c: char| {
                c == ' ' || c == '\t' || c == '\u{0005}' || c == SECTION_BREAK_CHAR
            }) == "\u{FFFC}";
            let pre_para_style = snap
                .para_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= u16_cursor && r.style_id.is_some())
                .and_then(|r| r.style_id)
                .and_then(|id| meta.style_map.get(&id));
            let (pre_col_rx, pre_col_w) = cols_geom[cur_col];
            let pre_col_left_pt = FpPt(left_m.0 + pre_col_rx).to_f32();
            let pre_col_w_pt = FpPt(pre_col_w).to_f32();
            let mut scan = u16_cursor;
            for ch in raw_para.chars() {
                if ch == OBJECT_REPLACEMENT_CHAR || ch == '\u{000E}' {
                    if let Some(list) = anchored_drawables_by_u16.get(&scan) {
                        let para_y_pt = FpPt(cur_y).to_f32();
                        for &(did, v_off) in list {
                            if unplaced_anchored_drawables.remove(&did) {
                                if let Some(node) =
                                    active_drawable_scene.nodes.iter_mut().find(|n| n.id == did)
                                {
                                    let is_group = matches!(
                                        node.content,
                                        pgx2_drawable::DrawableContent::Group { .. }
                                    );
                                    let target_y = if standalone_pre && is_group {
                                        para_y_pt + 1.0
                                    } else {
                                        para_y_pt + v_off
                                    };
                                    let dy = target_y - node.transform.frame.min_y;
                                    let dx = if standalone_pre
                                        && is_group
                                        && node.transform.frame.min_x < pre_col_left_pt - 2.0
                                    {
                                        let gw = node.transform.frame.width();
                                        let target_x = match pre_para_style.map(|s| s.alignment) {
                                            Some(TextAlignment::Center) => {
                                                pre_col_left_pt
                                                    + ((pre_col_w_pt - gw) * 0.5).max(0.0)
                                            }
                                            Some(TextAlignment::Right) => {
                                                pre_col_left_pt + (pre_col_w_pt - gw).max(0.0)
                                            }
                                            _ => pre_col_left_pt,
                                        };
                                        target_x - node.transform.frame.min_x
                                    } else {
                                        0.0
                                    };
                                    fn shift_node_xy(
                                        n: &mut pgx2_drawable::DrawableNode,
                                        dx: f32,
                                        dy: f32,
                                        page_idx: u32,
                                    ) {
                                        n.transform.frame.min_x += dx;
                                        n.transform.frame.max_x += dx;
                                        n.transform.frame.min_y += dy;
                                        n.transform.frame.max_y += dy;
                                        n.page_index = page_idx;
                                        if let pgx2_drawable::DrawableContent::Group { children } =
                                            &mut n.content
                                        {
                                            for ch in children {
                                                shift_node_xy(ch, dx, dy, page_idx);
                                            }
                                        }
                                    }
                                    shift_node_xy(node, dx, dy, pages.len() as u32);
                                    shifted_pre = true;
                                    if standalone_pre && is_group {
                                        let gh = node.transform.frame.height().max(12.0);
                                        pre_inline_group_h =
                                            pre_inline_group_h.max(FpPt::from_f32(gh + 2.5).0);
                                    }
                                }
                            }
                        }
                    }
                }
                scan += ch.len_utf16() as u32;
            }
            if shifted_pre {
                cur_wrap_grid = build_active_wrap_grid(
                    pages.len(),
                    &active_drawable_scene,
                    &unplaced_anchored_drawables,
                );
            }
            if pre_inline_group_h > 0 && standalone_pre {
                let st_opt = snap
                    .para_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= u16_cursor && r.style_id.is_some())
                    .and_then(|r| r.style_id)
                    .and_then(|id| meta.style_map.get(&id));
                let sb = st_opt
                    .map(|s| FpPt::from_f32(s.space_before_pt).0)
                    .unwrap_or(0);
                let sa = st_opt
                    .map(|s| FpPt::from_f32(s.space_after_pt).0)
                    .unwrap_or(0);
                cur_y += sb + pre_inline_group_h + sa;
                col_max_y = col_max_y.max(cur_y);
                prev_space_after = sa;
                u16_cursor = para_u16_end + 1;
                continue;
            }
        }

        let trimmed_att = raw_para.trim_matches(|c: char| {
            c == ' ' || c == '\t' || c == '\u{0005}' || c == SECTION_BREAK_CHAR
        });
        if trimmed_att == "\u{FFFC}" {
            let mut para_style_by_u16 = BTreeMap::new();
            let att_off = u16_cursor
                + (raw_para
                    .chars()
                    .take_while(|&c| c != OBJECT_REPLACEMENT_CHAR)
                    .map(|c| c.len_utf16() as u32)
                    .sum::<u32>());
            if let Some(st) = snap
                .para_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= att_off && r.style_id.is_some())
                .and_then(|r| r.style_id)
                .and_then(|id| meta.style_map.get(&id))
            {
                para_style_by_u16.insert(att_off, st);
            }
            let mut inline_toc_by_u16 = BTreeMap::new();
            if let Some(&(tid, est_h, first_sb)) = inline_toc_heights.get(&att_off) {
                if let Some(tdef) = meta.toc_definitions.iter().find(|t| t.toc_id == tid) {
                    inline_toc_by_u16.insert(att_off, (tdef, est_h, first_sb));
                }
            }
            let maps = AttachmentMaps {
                table_by_u16: table_by_u16.clone(),
                image_by_u16: image_by_u16.clone(),
                chart_by_u16: chart_by_u16.clone(),
                equation_by_u16: equation_by_u16.clone(),
                anchored_shapes_by_u16: anchored_shapes_by_u16.clone(),
                para_style_by_u16,
                inline_toc_by_u16,
            };
            let mut st = PaginatorFlowState {
                pages: std::mem::take(&mut pages),
                block_metrics: std::mem::take(&mut block_metrics),
                anchored_shape_pages: std::mem::take(&mut anchored_shape_pages),
                cur_prims: std::mem::take(&mut cur_prims),
                cur_lines: std::mem::take(&mut cur_lines),
                cur_hits: std::mem::take(&mut cur_hits),
                cur_footnotes: std::mem::take(&mut cur_footnotes),
                cur_text_effects: std::mem::take(&mut cur_text_effects),
                cur_rubies: std::mem::take(&mut cur_rubies),
                cur_wrap_grid: std::mem::take(&mut cur_wrap_grid),
                cur_col,
                sec_band_top_y,
                cur_y,
                col_max_y,
                prev_space_after,
                u16_cursor,
            };
            let handled = try_paginate_inline_attachment(
                b_idx,
                raw_para,
                trimmed_att,
                para_u16_end,
                active_sec_idx,
                &sections,
                &cols_geom,
                &maps,
                &mut st,
                &meta,
                setup,
                cfg,
                cache,
                &page_spec,
            )?;
            pages = st.pages;
            block_metrics = st.block_metrics;
            anchored_shape_pages = st.anchored_shape_pages;
            cur_prims = st.cur_prims;
            cur_lines = st.cur_lines;
            cur_hits = st.cur_hits;
            cur_footnotes = st.cur_footnotes;
            cur_text_effects = st.cur_text_effects;
            cur_rubies = st.cur_rubies;
            cur_wrap_grid = st.cur_wrap_grid;
            cur_col = st.cur_col;
            sec_band_top_y = st.sec_band_top_y;
            cur_y = st.cur_y;
            col_max_y = st.col_max_y;
            u16_cursor = st.u16_cursor;
            if handled {
                prev_space_after = st.prev_space_after;
                continue;
            }
        }

        let leading_break_chars: Vec<char> = raw_para
            .chars()
            .take_while(|&c| c == '\u{0005}' || c == '\u{000C}' || c == SECTION_BREAK_CHAR)
            .collect();
        let leading_break_count = leading_break_chars.len();
        let leading_page_break_count = leading_break_chars
            .iter()
            .filter(|&&c| c == '\u{0005}')
            .count();
        let has_inline_page_break = leading_page_break_count > 0;
        let has_inline_col_break =
            !has_inline_page_break && leading_break_chars.contains(&'\u{000C}');
        let para_content_u16_base = u16_cursor + (leading_break_count as u32);
        let effective_raw_para = if leading_break_count > 0 {
            &raw_para[leading_break_count..]
        } else {
            raw_para
        };

        let base_para_style = snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= para_content_u16_base && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .and_then(|id| meta.style_map.get(&id))
            .unwrap_or(&fallback_style);
        let leading_cs = snap
            .char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= para_content_u16_base)
            .and_then(|r| r.style_id)
            .and_then(|id| meta.char_styles.get(&id));
        let single_uniform_char_run = !snap
            .char_runs
            .iter()
            .any(|r| r.utf16_index > para_content_u16_base && r.utf16_index < para_u16_end);
        let mut owned_effective_style = base_para_style.clone();
        if single_uniform_char_run {
            if let Some(cs) = leading_cs {
                if let Some(sz) = cs.font_size_pt {
                    if sz > 1.0 && (sz - owned_effective_style.font_size_pt).abs() > 0.25 {
                        owned_effective_style.font_size_pt = sz;
                    }
                }
                if let Some(fam) = &cs.font_family {
                    if !fam.is_empty() {
                        owned_effective_style.font_family = fam.clone();
                    }
                }
            }
        } else if para_u16_end > para_content_u16_base + 4 {
            let para_span = para_u16_end - para_content_u16_base;
            let mut fam_counts: BTreeMap<&str, u32> = BTreeMap::new();
            let start_idx = snap
                .char_runs
                .partition_point(|r| r.utf16_index <= para_content_u16_base)
                .saturating_sub(1);
            let mut cur_u = para_content_u16_base;
            let mut run_i = start_idx;
            while cur_u < para_u16_end && run_i < snap.char_runs.len() {
                let r = &snap.char_runs[run_i];
                let seg_start = cur_u.max(r.utf16_index);
                let seg_end = snap
                    .char_runs
                    .get(run_i + 1)
                    .map(|nr| nr.utf16_index.min(para_u16_end))
                    .unwrap_or(para_u16_end);
                if seg_end > seg_start {
                    if let Some(cs) = r.style_id.and_then(|id| meta.char_styles.get(&id)) {
                        if cs.font_size_pt.is_none() {
                            if let Some(fam) = cs.font_family.as_deref() {
                                if !fam.is_empty() && fam != owned_effective_style.font_family {
                                    *fam_counts.entry(fam).or_insert(0) += seg_end - seg_start;
                                }
                            }
                        }
                    }
                    cur_u = seg_end;
                }
                run_i += 1;
            }
            if let Some((&best_fam, &best_len)) = fam_counts.iter().max_by_key(|(_, &v)| v) {
                let is_script_run_fam = best_fam.contains("ArialUnicode")
                    || best_fam == "ArialMT"
                    || best_fam == "Arial-BoldMT";
                let thresh = if is_script_run_fam { 5 } else { 8 };
                if best_len.saturating_mul(10) >= para_span.saturating_mul(thresh) {
                    owned_effective_style.font_family = best_fam.to_string();
                }
            }
        }
        let active_style = &owned_effective_style;
        let ext_para = meta.extended_para_styles.get(&active_style.id);
        let drop_cap_spec = body_drop_cap_runs
            .get(&para_content_u16_base)
            .cloned()
            .or_else(|| meta.drop_cap_styles.get(&active_style.id).cloned())
            .or_else(|| {
                ext_para
                    .and_then(|e| e.drop_cap_lines)
                    .filter(|&n| n >= 2)
                    .map(|n| {
                        let mut dc = pgx2_model::DropCapStyleSummary::default();
                        dc.number_of_lines = Some(n);
                        dc
                    })
            })
            .filter(|dc| dc.number_of_lines.unwrap_or(0) >= 2);

        if has_inline_col_break && (!cur_lines.is_empty() || !cur_prims.is_empty()) {
            col_max_y = col_max_y.max(cur_y);
            if cur_col + 1 < cols_geom.len() {
                cur_col += 1;
                cur_y = sec_band_top_y;
                prev_space_after = 0;
            } else {
                emit_column_rules_if_needed(
                    &mut cur_prims,
                    sections[active_sec_idx].show_column_rule,
                    left_m.0,
                    &cols_geom,
                    sec_band_top_y,
                    col_max_y,
                );
                flush_page(
                    &mut pages,
                    &mut cur_prims,
                    &mut cur_lines,
                    &mut cur_hits,
                    &mut cur_footnotes,
                    &mut cur_text_effects,
                    &mut cur_rubies,
                    &mut cur_wrap_grid,
                    &mut cache.word_cache,
                    &page_spec,
                );
                cur_col = 0;
                sec_band_top_y = top_m.0;
                cur_y = top_m.0;
                col_max_y = top_m.0;
                prev_space_after = 0;
            }
        }

        let total_leading_page_breaks = if leading_page_break_count > 0 {
            leading_page_break_count.min(64)
        } else if active_style.page_break_before {
            1
        } else {
            0
        };
        for pb_idx in 0..total_leading_page_breaks {
            if pb_idx == 0 && cur_lines.is_empty() && cur_prims.is_empty() {
                continue;
            }
            if pages.len() >= 4096 {
                break;
            }
            col_max_y = col_max_y.max(cur_y);
            emit_column_rules_if_needed(
                &mut cur_prims,
                sections[active_sec_idx].show_column_rule,
                left_m.0,
                &cols_geom,
                sec_band_top_y,
                col_max_y,
            );
            flush_page(
                &mut pages,
                &mut cur_prims,
                &mut cur_lines,
                &mut cur_hits,
                &mut cur_footnotes,
                &mut cur_text_effects,
                &mut cur_rubies,
                &mut cur_wrap_grid,
                &mut cache.word_cache,
                &page_spec,
            );
            cur_col = 0;
            sec_band_top_y = top_m.0;
            cur_y = top_m.0;
            col_max_y = top_m.0;
            prev_space_after = 0;
        }

        if effective_raw_para.is_empty()
            && (has_inline_page_break
                || (has_inline_col_break && (cols_geom.len() <= 1 || b_idx + 1 >= raw_paras.len())))
        {
            u16_cursor = para_u16_end + 1;
            continue;
        }

        let active_list_run_id = snap
            .list_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= para_content_u16_base)
            .and_then(|r| r.style_id);
        let active_list_metrics =
            active_list_run_id.and_then(|id| meta.list_style_metrics.get(&id));
        let active_list_kind = active_list_metrics
            .map(|m| m.kind)
            .or_else(|| active_list_run_id.and_then(|id| meta.list_styles.get(&id).copied()))
            .unwrap_or(ListKind::None);

        let list_level = snap
            .para_data
            .iter()
            .rev()
            .find(|d| d.utf16_index <= para_content_u16_base)
            .map(|d| d.first)
            .unwrap_or(0);

        let lvl_idx = (list_level as usize).min(8);
        let list_style_key = active_list_run_id.unwrap_or(ObjectId(0));
        let active_list_level_spec =
            active_list_run_id.and_then(|id| meta.list_level_specs.get(&id));
        let list_marker = match active_list_kind {
            ListKind::None => None,
            ListKind::Bullet => {
                let entry = list_state_by_style
                    .entry(list_style_key)
                    .or_insert(([1u32; 9], 0usize));
                entry.1 = lvl_idx;
                let glyph = active_list_level_spec
                    .and_then(|(_, strs, _)| strs.get(lvl_idx).or_else(|| strs.last()))
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| "•".to_string());
                Some(glyph)
            }
            ListKind::Numbered => {
                let (list_counters, prev_list_level) = list_state_by_style
                    .entry(list_style_key)
                    .or_insert(([1u32; 9], 0usize));
                if lvl_idx > *prev_list_level {
                    for c in &mut list_counters[(*prev_list_level + 1)..=lvl_idx] {
                        *c = 1;
                    }
                }
                if let Some(restart) = snap
                    .para_starts
                    .iter()
                    .find(|s| s.utf16_index == para_content_u16_base)
                {
                    if restart.first > 0 {
                        list_counters[lvl_idx] = restart.first;
                    }
                }
                let num_fmt = active_list_level_spec
                    .and_then(|(nums, _, _)| {
                        nums.get(lvl_idx).copied().or_else(|| nums.last().copied())
                    })
                    .unwrap_or(0);
                let is_tiered = active_list_level_spec
                    .and_then(|(_, _, tiers)| tiers.get(lvl_idx).copied())
                    .unwrap_or(false);
                let fmt_single = |n: u32, code: u32| -> String {
                    let to_roman = |mut v: u32, upper: bool| -> String {
                        let vals = [
                            (1000, "M"),
                            (900, "CM"),
                            (500, "D"),
                            (400, "CD"),
                            (100, "C"),
                            (90, "XC"),
                            (50, "L"),
                            (40, "XL"),
                            (10, "X"),
                            (9, "IX"),
                            (5, "V"),
                            (4, "IV"),
                            (1, "I"),
                        ];
                        let mut s = String::new();
                        for (num, sym) in vals {
                            while v >= num {
                                s.push_str(sym);
                                v -= num;
                            }
                        }
                        if upper {
                            s
                        } else {
                            s.to_ascii_lowercase()
                        }
                    };
                    let to_alpha = |v: u32, upper: bool| -> String {
                        let idx = (v.saturating_sub(1) % 26) as u8;
                        let base = if upper { b'A' } else { b'a' };
                        ((base + idx) as char).to_string()
                    };
                    match code {
                        1 => format!("({})", n),
                        2 => format!("{})", n),
                        3 => format!("{}.", to_roman(n, true)),
                        4 => format!("({})", to_roman(n, true)),
                        5 => format!("{})", to_roman(n, true)),
                        6 => format!("{}.", to_roman(n, false)),
                        7 => format!("({})", to_roman(n, false)),
                        8 => format!("{})", to_roman(n, false)),
                        9 => format!("{}.", to_alpha(n, true)),
                        10 => format!("({})", to_alpha(n, true)),
                        11 => format!("{})", to_alpha(n, true)),
                        12 => format!("{}.", to_alpha(n, false)),
                        13 => format!("({})", to_alpha(n, false)),
                        14 => format!("{})", to_alpha(n, false)),
                        15 => format!("{}.", format_cjk_numeral(n)),
                        16 => format!("({})", format_cjk_numeral(n)),
                        17 => format!("{})", format_cjk_numeral(n)),
                        18 => format!("{}.", format_hangul_syllable(n)),
                        19 => format!("({})", format_hangul_syllable(n)),
                        20 => format!("{}.", format_hangul_jamo(n)),
                        21 => format_circled_numeral(n),
                        22 => format!("({})", format_hangul_jamo(n)),
                        23 => format!("{})", format_hangul_syllable(n)),
                        24 => format!("{}.", format_arabic_indic(n)),
                        25 => format!("({})", format_arabic_indic(n)),
                        26 => format!("{})", format_arabic_indic(n)),
                        27 => format!("{}.", format_hebrew_numeral(n)),
                        28 => format!("({})", format_hebrew_numeral(n)),
                        29 => format!("{})", format_hebrew_numeral(n)),
                        _ => format!("{}.", n),
                    }
                };
                let m = if is_tiered && lvl_idx > 0 {
                    let mut parts = Vec::with_capacity(lvl_idx + 1);
                    for &c in list_counters.iter().take(lvl_idx) {
                        parts.push(c.saturating_sub(1).max(1).to_string());
                    }
                    parts.push(list_counters[lvl_idx].to_string());
                    format!("{}.", parts.join("."))
                } else {
                    fmt_single(list_counters[lvl_idx], num_fmt)
                };
                list_counters[lvl_idx] += 1;
                *prev_list_level = lvl_idx;
                Some(m)
            }
        };

        let mut clean_para = String::with_capacity(effective_raw_para.len() + 4);
        let mut para_fns: Vec<FootnoteEntry> = Vec::new();
        let mut footnote_sup_ranges: Vec<(u32, u32)> = Vec::new();
        let mut para_inline_eqs: Vec<(u32, PagesEquation, pgx2_equation::TypesetEquation, bool)> =
            Vec::new();
        let mut clean_u16_cursor = para_content_u16_base;
        let mut local_u16 = para_content_u16_base;
        let mut trailing_page_break_count: usize = 0;
        let mut trailing_col_break = false;
        let mut shifted_any_drawable = false;
        let mut inline_drawable_block_h: i32 = 0;
        let standalone_obj_para = effective_raw_para.trim() == "\u{FFFC}";
        for ch in effective_raw_para.chars() {
            if ch == '\u{0005}' {
                trailing_page_break_count += 1;
                local_u16 += ch.len_utf16() as u32;
                continue;
            }
            if ch == '\u{000C}' {
                trailing_col_break = true;
                local_u16 += ch.len_utf16() as u32;
                continue;
            }
            if ch == SECTION_BREAK_CHAR {
                local_u16 += ch.len_utf16() as u32;
                continue;
            }
            if ch == OBJECT_REPLACEMENT_CHAR || ch == '\u{000E}' {
                if let Some(list) = anchored_drawables_by_u16.get(&local_u16) {
                    let para_y_pt = FpPt(cur_y).to_f32() + active_style.space_before_pt;
                    for &(did, v_off) in list {
                        if unplaced_anchored_drawables.remove(&did) {
                            if let Some(node) =
                                active_drawable_scene.nodes.iter_mut().find(|n| n.id == did)
                            {
                                let is_group = matches!(
                                    node.content,
                                    pgx2_drawable::DrawableContent::Group { .. }
                                );
                                let target_y = if standalone_obj_para && is_group {
                                    para_y_pt + 2.0
                                } else {
                                    para_y_pt + v_off
                                };
                                let dy = target_y - node.transform.frame.min_y;
                                fn shift_node_y_inline(
                                    n: &mut pgx2_drawable::DrawableNode,
                                    dy: f32,
                                    page_idx: u32,
                                ) {
                                    n.transform.frame.min_y += dy;
                                    n.transform.frame.max_y += dy;
                                    n.page_index = page_idx;
                                    if let pgx2_drawable::DrawableContent::Group { children } =
                                        &mut n.content
                                    {
                                        for ch in children {
                                            shift_node_y_inline(ch, dy, page_idx);
                                        }
                                    }
                                }
                                shift_node_y_inline(node, dy, pages.len() as u32);
                                shifted_any_drawable = true;
                                if standalone_obj_para && is_group {
                                    let gh = node.transform.frame.height().max(12.0);
                                    inline_drawable_block_h =
                                        inline_drawable_block_h.max(FpPt::from_f32(gh + 4.0).0);
                                }
                            }
                        }
                    }
                }
                if let Some(&fn_ent) = footnote_by_u16.get(&local_u16) {
                    let mark = format!("{}", fn_ent.number);
                    let m_len = mark.encode_utf16().count() as u32;
                    footnote_sup_ranges.push((clean_u16_cursor, clean_u16_cursor + m_len));
                    clean_u16_cursor += m_len;
                    clean_para.push_str(&mark);
                    para_fns.push(fn_ent.clone());
                } else if let Some(&na) = num_att_by_u16.get(&local_u16) {
                    let placeholder = match na.kind {
                        NumberAttachmentKind::PageNumber
                        | NumberAttachmentKind::SectionPageNumber => '\u{E001}',
                        NumberAttachmentKind::PageCount
                        | NumberAttachmentKind::SectionPageCount => '\u{E002}',
                        _ => '\u{E001}',
                    };
                    clean_para.push(placeholder);
                    clean_u16_cursor += 1;
                } else if let Some(&eq_item) = equation_by_u16.get(&local_u16) {
                    let tset = typeset_equation_with_layout_metrics(
                        eq_item,
                        cfg,
                        &SecurityBudget::strict_default(),
                    )?;
                    let eq_clean_pos = clean_u16_cursor;
                    let target_w_pt = if eq_item.width_pt > 4.0 {
                        eq_item.width_pt
                    } else {
                        tset.width_pt
                    };
                    let eq_font_fp = FpPt::from_f32(active_style.font_size_pt.max(6.0));
                    let fig_w =
                        measure_char_q26('\u{2007}', eq_font_fp, active_style.bold_heading, cfg)
                            .max(1);
                    let thin_w =
                        measure_char_q26('\u{2009}', eq_font_fp, active_style.bold_heading, cfg)
                            .max(1);
                    let target_q26 = FpPt::from_f32(target_w_pt).0.max(fig_w * 2);
                    let pad_figs = (target_q26 / fig_w).max(2) as usize;
                    let rem_q26 = (target_q26 - (pad_figs as i32) * fig_w).max(0);
                    let pad_thins = ((rem_q26 as f32 / thin_w as f32).round() as usize).min(2);
                    for _ in 0..pad_figs {
                        clean_para.push('\u{2007}');
                        clean_u16_cursor += 1;
                    }
                    for _ in 0..pad_thins {
                        clean_para.push('\u{2009}');
                        clean_u16_cursor += 1;
                    }
                    para_inline_eqs.push((eq_clean_pos, eq_item.clone(), tset, false));
                } else if let Some(sh_list) = anchored_shapes_by_u16.get(&local_u16) {
                    for &sh in sh_list {
                        anchored_shape_pages.insert(sh.shape_id, pages.len());
                        let side_policy = meta
                            .shape_extended_hints
                            .get(&sh.shape_id)
                            .map(|&(dir, _, _)| FloatingWrapBitGrid::side_policy_from_code(dir))
                            .unwrap_or(pgx2_drawable::WrapSidePolicy::BothSides);
                        cur_wrap_grid.insert_shape_with_side_policy(sh, side_policy, FpPt::SCALE);
                    }
                } else if let Some(sf_val) = meta.smart_field_values.get(&local_u16) {
                    if !sf_val.is_empty() {
                        clean_para.push_str(sf_val);
                        clean_u16_cursor += sf_val.encode_utf16().count() as u32;
                    }
                }
            } else if ch == '\u{00A0}' {
                clean_para.push('\u{00A0}');
                clean_u16_cursor += 1;
            } else {
                clean_para.push(ch);
                clean_u16_cursor += ch.len_utf16() as u32;
            }
            local_u16 += ch.len_utf16() as u32;
        }
        if shifted_any_drawable {
            cur_wrap_grid = build_active_wrap_grid(
                pages.len(),
                &active_drawable_scene,
                &unplaced_anchored_drawables,
            );
        }
        if inline_drawable_block_h > 0 && clean_para.trim().is_empty() {
            let sb = FpPt::from_f32(active_style.space_before_pt).0;
            let sa = FpPt::from_f32(active_style.space_after_pt).0;
            cur_y += sb + inline_drawable_block_h + sa;
            col_max_y = col_max_y.max(cur_y);
            prev_space_after = sa;
            u16_cursor = para_u16_end + 1;
            continue;
        }
        let mut small_caps_lower_u16: std::collections::BTreeSet<u32> =
            std::collections::BTreeSet::new();
        let para_caps = meta
            .extended_char_styles
            .get(&active_style.id)
            .map(|e| e.capitalization)
            .unwrap_or(pgx2_model::TextCapitalization::None);
        if matches!(
            para_caps,
            pgx2_model::TextCapitalization::AllCaps | pgx2_model::TextCapitalization::SmallCaps
        ) {
            if para_caps == pgx2_model::TextCapitalization::SmallCaps {
                let mut u_pos = para_content_u16_base;
                for ch in clean_para.chars() {
                    if ch.is_lowercase() {
                        let up_u16: u32 = ch.to_uppercase().map(|u| u.len_utf16() as u32).sum();
                        for off in 0..up_u16 {
                            small_caps_lower_u16.insert(u_pos + off);
                        }
                        u_pos += up_u16;
                    } else {
                        u_pos += ch.len_utf16() as u32;
                    }
                }
            }
            clean_para = clean_para.to_uppercase();
        } else if para_caps == pgx2_model::TextCapitalization::Title {
            clean_para = title_case_unicode(&clean_para);
        } else if !meta.extended_char_styles.is_empty() && !snap.char_runs.is_empty() {
            let mut has_cap_run = false;
            let mut out_caps = String::with_capacity(clean_para.len());
            let mut u_pos = para_content_u16_base;
            let mut out_u_pos = para_content_u16_base;
            let mut word_start = true;
            for ch in clean_para.chars() {
                let run_cap = snap
                    .char_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= u_pos)
                    .and_then(|r| r.style_id)
                    .and_then(|id| meta.extended_char_styles.get(&id))
                    .map(|e| e.capitalization)
                    .unwrap_or(pgx2_model::TextCapitalization::None);
                if matches!(
                    run_cap,
                    pgx2_model::TextCapitalization::AllCaps
                        | pgx2_model::TextCapitalization::SmallCaps
                ) && ch.is_lowercase()
                {
                    let up_s: String = ch.to_uppercase().collect();
                    let up_u16 = up_s.encode_utf16().count() as u32;
                    if run_cap == pgx2_model::TextCapitalization::SmallCaps {
                        for off in 0..up_u16 {
                            small_caps_lower_u16.insert(out_u_pos + off);
                        }
                    }
                    out_caps.push_str(&up_s);
                    out_u_pos += up_u16;
                    has_cap_run = true;
                } else if run_cap == pgx2_model::TextCapitalization::Title
                    && word_start
                    && ch.is_lowercase()
                {
                    let up_s: String = ch.to_uppercase().collect();
                    let up_u16 = up_s.encode_utf16().count() as u32;
                    out_caps.push_str(&up_s);
                    out_u_pos += up_u16;
                    has_cap_run = true;
                } else {
                    out_caps.push(ch);
                    out_u_pos += ch.len_utf16() as u32;
                }
                if ch.is_alphabetic() {
                    word_start = false;
                } else if ch.is_whitespace()
                    || matches!(ch, '-' | '/' | '(' | '[' | '"' | '“' | '‘')
                {
                    word_start = true;
                }
                u_pos += ch.len_utf16() as u32;
            }
            if has_cap_run {
                clean_para = out_caps;
            }
        }

        let list_indent = if active_list_kind != ListKind::None {
            if let Some(lm) = active_list_metrics {
                let (label_pt, text_pt) =
                    lm.indent_for_level(list_level, active_style.font_size_pt);
                FpPt::from_f32(label_pt + text_pt).0
            } else {
                FpPt::from_f32(14.0 + (list_level as f32) * 14.0).0
            }
        } else {
            0
        };
        let eff_para_bg = active_style
            .background_color
            .or_else(|| ext_para.and_then(|e| e.paragraph_fill_rgba))
            .filter(|c| c.a > 0 && !(c.r >= 252 && c.g >= 252 && c.b >= 252));
        let eff_border_sides = ext_para
            .and_then(|e| e.border_positions)
            .filter(|&b| b != 0)
            .map(|b| b as u8)
            .unwrap_or(active_style.border_sides);
        let is_styled_para_callout =
            eff_border_sides == 15 || (!active_style.is_callout && eff_para_bg.is_some());
        let eff_is_callout = active_style.is_callout || is_styled_para_callout;
        let callout_pad = if is_styled_para_callout {
            0
        } else if active_style.is_callout {
            FpPt::from_f32((14.0 - active_style.left_indent_pt).max(0.0)).0
        } else {
            0
        };
        let left_indent = FpPt::from_f32(active_style.left_indent_pt).0 + list_indent + callout_pad;
        let right_indent = ext_para
            .map(|e| FpPt::from_f32(e.right_indent_pt.max(0.0)).0)
            .unwrap_or(0);
        let first_line_extra_indent = if active_list_kind == ListKind::None
            && !eff_is_callout
            && (active_style.first_line_indent_pt - active_style.left_indent_pt).abs() > 0.05
        {
            let raw_delta =
                FpPt::from_f32(active_style.first_line_indent_pt - active_style.left_indent_pt).0;
            raw_delta.max(-left_indent)
        } else {
            0
        };

        let (_, cur_col_base_w) = cols_geom[cur_col];
        let base_para_avail_w =
            (cur_col_base_w - left_indent - right_indent - callout_pad).max(FpPt::SCALE * 32);
        let first_line_avail_w =
            (base_para_avail_w - first_line_extra_indent).max(FpPt::SCALE * 32);

        let (shaped_memo, fp) = shape_paragraph_with_runs_ext(
            &clean_para,
            para_content_u16_base,
            first_line_avail_w,
            base_para_avail_w,
            active_style,
            ext_para,
            &snap.char_runs,
            &meta.char_styles,
            &meta.extended_char_styles,
            cfg,
            cache,
        );

        let space_before = FpPt::from_f32(active_style.space_before_pt).0;
        let space_after = FpPt::from_f32(active_style.space_after_pt).0;
        let eff_space_before = if cur_y > sec_band_top_y {
            space_before.saturating_sub(prev_space_after).max(0)
        } else {
            0
        };
        cur_y = cur_y.saturating_add(eff_space_before);

        let para_est_h = (shaped_memo.lines.len() as i32)
            .saturating_mul(shaped_memo.line_h)
            .saturating_add(eff_space_before)
            .saturating_add(space_after);

        let n_cols = cols_geom.len();
        let explicit_col_breaks_in_sec = sec_has_explicit_col_breaks[active_sec_idx];
        let has_next_continuous = sections
            .get(active_sec_idx + 1)
            .is_some_and(|next| next.start_kind == SectionStartKind::ContinuousSamePage);
        let sec_total_est_h = sec_est_heights[active_sec_idx];
        let sec_bal_h = sec_balanced_target_h[active_sec_idx];
        let compute_col_limit =
            |c_idx: usize, rem_h: i32, band_top: i32, lim: i32, lh: i32| -> i32 {
                let fits_single_col = band_top.saturating_add(sec_total_est_h) <= lim;
                if n_cols <= 1
                    || c_idx + 1 >= n_cols
                    || explicit_col_breaks_in_sec
                    || (!has_next_continuous && !fits_single_col)
                {
                    lim
                } else if sec_bal_h > 0 && c_idx == 0 {
                    (band_top + sec_bal_h).min(lim)
                } else {
                    let cols_left = (n_cols - c_idx) as i32;
                    let target =
                        band_top + ((rem_h.max(lh) + cols_left - 1) / cols_left) + (lh / 2);
                    target.min(lim)
                }
            };

        let extra_fn_h = measure_footnotes_reserve(
            &cur_footnotes,
            &para_fns,
            base_avail_w,
            &mut cache.word_cache,
        );
        let cur_fn_h =
            measure_footnotes_reserve(&cur_footnotes, &[], base_avail_w, &mut cache.word_cache);
        let effective_max_y = base_max_y - extra_fn_h.max(cur_fn_h);
        let col_lim_pre = compute_col_limit(
            cur_col,
            sec_remaining_h,
            sec_band_top_y,
            effective_max_y,
            shaped_memo.line_h,
        );

        let break_policy = meta
            .break_policies
            .get(&active_style.id)
            .copied()
            .unwrap_or_default();

        if break_policy.keep_lines_together
            && !active_style.is_callout
            && shaped_memo.lines.len() > 1
        {
            let full_para_h = (shaped_memo.lines.len() as i32) * shaped_memo.line_h;
            let page_full_cap = (base_max_y - top_m.0).max(shaped_memo.line_h * 2);
            if cur_y > sec_band_top_y
                && full_para_h <= page_full_cap
                && cur_y + full_para_h > col_lim_pre
            {
                col_max_y = col_max_y.max(cur_y);
                if cur_col + 1 < n_cols {
                    cur_col += 1;
                    cur_y = sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_text_effects,
                        &mut cur_rubies,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                        &page_spec,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
            }
        }

        if active_style.keep_with_next && b_idx + 1 < raw_paras.len() {
            let mut chain_extra_h = shaped_memo.line_h * 2;
            let mut look_u16 = para_u16_end + 1;
            for &next_rp in raw_paras.iter().skip(b_idx + 1).take(4) {
                let next_st = snap
                    .para_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= look_u16 && r.style_id.is_some())
                    .and_then(|r| r.style_id)
                    .and_then(|id| meta.style_map.get(&id))
                    .unwrap_or(&fallback_style);
                let next_fp = FpPt::from_f32(next_st.font_size_pt);
                let (next_lh, _) = compute_line_metrics(next_fp, next_st.bold_heading, cfg);
                if next_st.keep_with_next {
                    chain_extra_h += next_lh
                        + FpPt::from_f32(next_st.space_before_pt + next_st.space_after_pt).0;
                    look_u16 += (next_rp.encode_utf16().count() as u32) + 1;
                } else {
                    let next_bp = meta
                        .break_policies
                        .get(&next_st.id)
                        .copied()
                        .unwrap_or_default();
                    let min_follow_lines = (next_bp.orphan_min_lines.max(1) as i32).min(3);
                    chain_extra_h = chain_extra_h.max(
                        FpPt::from_f32(next_st.space_before_pt).0 + next_lh * min_follow_lines,
                    );
                    break;
                }
            }
            let needed =
                (shaped_memo.lines.len() as i32) * shaped_memo.line_h + space_after + chain_extra_h;
            let page_has_items = !cur_lines.is_empty() || !cur_prims.is_empty();
            if (cur_y > sec_band_top_y || (cur_col + 1 >= n_cols && page_has_items))
                && cur_y + needed > col_lim_pre
            {
                col_max_y = col_max_y.max(cur_y);
                if cur_col + 1 < n_cols {
                    cur_col += 1;
                    cur_y = sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_text_effects,
                        &mut cur_rubies,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                        &page_spec,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
            }
        }

        let callout_box_pad_v = if is_styled_para_callout {
            FpPt::from_f32(1.5).0
        } else {
            FpPt::from_f32(3.0).0
        };
        if eff_is_callout {
            let between_total =
                (shaped_memo.lines.len().saturating_sub(1) as i32) * shaped_memo.between_pt_extra;
            let box_h = (shaped_memo.lines.len() as i32) * shaped_memo.line_h
                + between_total
                + callout_box_pad_v * 2;
            let col_lim_box = compute_col_limit(
                cur_col,
                sec_remaining_h,
                sec_band_top_y,
                effective_max_y,
                shaped_memo.line_h,
            );
            let page_has_items = !cur_lines.is_empty() || !cur_prims.is_empty();
            if (cur_y > sec_band_top_y || (cur_col + 1 >= n_cols && page_has_items))
                && cur_y + box_h + callout_box_pad_v > col_lim_box
            {
                col_max_y = col_max_y.max(cur_y);
                if cur_col + 1 < n_cols {
                    cur_col += 1;
                    cur_y = sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_text_effects,
                        &mut cur_rubies,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                        &page_spec,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
            }
            let (c_rx, c_w) = cols_geom[cur_col];
            if is_styled_para_callout {
                let bx = left_m.0 + c_rx + FpPt::from_f32(active_style.left_indent_pt).0;
                let bw = (c_w - FpPt::from_f32(active_style.left_indent_pt).0 - right_indent)
                    .max(FpPt::SCALE * 24);
                let by = cur_y - callout_box_pad_v;
                if let Some(bg) = eff_para_bg {
                    cur_prims.push(PagePrimitive::HorizontalRule {
                        x: FpPt(bx),
                        y: FpPt(by + box_h / 2),
                        width: FpPt(bw),
                        thickness: FpPt(box_h),
                        color_hex: bg.to_css_hex(),
                    });
                }
                let bcol = active_style
                    .border_color
                    .map(|c| c.to_css_hex())
                    .unwrap_or_else(|| "#94a3b8".to_string());
                let bthick = FpPt::from_f32(active_style.border_width_pt.max(0.5));
                if (eff_border_sides & 1) != 0 {
                    cur_prims.push(PagePrimitive::HorizontalRule {
                        x: FpPt(bx),
                        y: FpPt(by),
                        width: FpPt(bw),
                        thickness: bthick,
                        color_hex: bcol.clone(),
                    });
                }
                if (eff_border_sides & 2) != 0 {
                    cur_prims.push(PagePrimitive::HorizontalRule {
                        x: FpPt(bx),
                        y: FpPt(by + box_h),
                        width: FpPt(bw),
                        thickness: bthick,
                        color_hex: bcol.clone(),
                    });
                }
                if (eff_border_sides & 4) != 0 {
                    cur_prims.push(PagePrimitive::HorizontalRule {
                        x: FpPt(bx),
                        y: FpPt(by + box_h / 2),
                        width: FpPt(bthick.0.max(FpPt::from_f32(0.75).0)),
                        thickness: FpPt(box_h),
                        color_hex: bcol.clone(),
                    });
                }
                if (eff_border_sides & 8) != 0 {
                    let rw = bthick.0.max(FpPt::from_f32(0.5).0);
                    cur_prims.push(PagePrimitive::HorizontalRule {
                        x: FpPt(bx + bw - rw),
                        y: FpPt(by + box_h / 2),
                        width: FpPt(rw),
                        thickness: FpPt(box_h),
                        color_hex: bcol,
                    });
                }
            } else {
                cur_prims.push(PagePrimitive::CalloutBox {
                    x: FpPt(left_m.0 + c_rx),
                    y: FpPt(cur_y),
                    width: FpPt(c_w),
                    height: FpPt(box_h),
                });
                cur_y += callout_box_pad_v;
            }
        }

        let mut block_start_page = pages.len();
        let mut block_start_col = cur_col;
        let mut block_line_start = cur_lines.len();
        let mut block_lines_on_start_page = 0usize;
        let mut block_top_y = cur_y;
        let mut block_x_min = left_m.0 + cols_geom[cur_col].0;
        let mut block_x_max = block_x_min + cols_geom[cur_col].1;

        let is_bold = active_style.bold_heading;
        let font_fp = FpPt::from_f32(active_style.font_size_pt);
        let color_hex = active_style
            .text_color
            .map(|c| c.to_css_hex())
            .unwrap_or_else(|| "#000000".to_string());

        if !is_styled_para_callout
            && (active_style.border_sides & 1) != 0
            && !clean_para.trim().is_empty()
        {
            let (c_rx, c_w) = cols_geom[cur_col];
            let rule_gap = FpPt::from_f32(active_style.border_offset_pt.abs().clamp(4.0, 10.0)).0;
            let rule_y = (cur_y + FpPt::from_f32(2.5).0).max(top_m.0);
            let rule_col = active_style
                .border_color
                .map(|c| c.to_css_hex())
                .unwrap_or_else(|| "#6e6e6e".to_string());
            cur_prims.push(PagePrimitive::HorizontalRule {
                x: FpPt(left_m.0 + c_rx),
                y: FpPt(rule_y),
                width: FpPt(c_w),
                thickness: FpPt::from_f32(active_style.border_width_pt.max(0.5)),
                color_hex: rule_col,
            });
            cur_y += rule_gap;
        }

        let needs_dynamic_wrap = !cur_wrap_grid.is_empty()
            && (n_cols > 1
                || cur_wrap_grid.intersects_vertical_span(
                    cur_y,
                    ((shaped_memo.lines.len() as i32) + 4) * shaped_memo.line_h,
                ));

        let mut fns_attached = false;

        if let Some(dc) = drop_cap_spec.as_ref().filter(|_| {
            active_list_kind == ListKind::None
                && !active_style.is_callout
                && !clean_para.trim().is_empty()
                && para_inline_eqs.is_empty()
        }) {
            let dc_lines = dc.number_of_lines.unwrap_or(3).clamp(2, 12) as usize;
            let dc_chars = dc.number_of_characters.unwrap_or(1).clamp(1, 12) as usize;
            let split_byte = clean_para
                .char_indices()
                .nth(dc_chars)
                .map(|(idx, _)| idx)
                .unwrap_or(clean_para.len());
            let dc_text = &clean_para[..split_byte];
            let rest_text = clean_para[split_byte..].trim_start_matches(' ');
            let dc_u16_len = dc_text.encode_utf16().count() as u32;

            let mut body_lh = shaped_memo.line_h;
            let mut body_bo = shaped_memo.baseline_off;
            apply_cjk_fallback_line_metrics(
                &clean_para,
                font_fp,
                active_style,
                ext_para,
                cfg,
                &mut body_lh,
                &mut body_bo,
            );
            apply_rtl_fallback_line_metrics(
                &clean_para,
                &[],
                font_fp,
                active_style,
                ext_para,
                cfg,
                &mut body_lh,
                &mut body_bo,
            );
            let dc_span_h = (dc_lines as i32) * body_lh;
            let fn_res_dc = if !para_fns.is_empty() {
                measure_footnotes_reserve(
                    &cur_footnotes,
                    &para_fns,
                    base_avail_w,
                    &mut cache.word_cache,
                )
            } else {
                measure_footnotes_reserve(&cur_footnotes, &[], base_avail_w, &mut cache.word_cache)
            };
            let col_lim_dc = compute_col_limit(
                cur_col,
                sec_remaining_h,
                sec_band_top_y,
                base_max_y - fn_res_dc,
                body_lh,
            );
            if cur_y > sec_band_top_y && cur_y + dc_span_h > col_lim_dc {
                col_max_y = col_max_y.max(cur_y);
                if cur_col + 1 < n_cols {
                    cur_col += 1;
                    cur_y = sec_band_top_y;
                    block_start_col = cur_col;
                    block_top_y = cur_y;
                } else {
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_text_effects,
                        &mut cur_rubies,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                        &page_spec,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                    block_start_page = pages.len();
                    block_start_col = 0;
                    block_line_start = 0;
                    block_top_y = cur_y;
                }
            }
            if !para_fns.is_empty() {
                cur_footnotes.append(&mut para_fns);
            }

            let (col_rx, col_w) = cols_geom[cur_col];
            let base_x = left_m.0 + col_rx + left_indent;
            let full_avail_w =
                (col_w - left_indent - right_indent - callout_pad).max(FpPt::SCALE * 32);
            let dc_family = dc
                .font_family
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    leading_cs
                        .and_then(|cs| cs.font_family.as_deref())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or(&active_style.font_family);
            let dc_bold = dc
                .bold
                .unwrap_or_else(|| leading_cs.map(|cs| cs.bold).unwrap_or(is_bold))
                || dc_family.contains("Bold");
            let dc_italic = dc.italic.unwrap_or_else(|| {
                leading_cs
                    .map(|cs| cs.italic)
                    .unwrap_or(active_style.italic)
            });
            let dc_color_hex = dc
                .font_color_rgba
                .or_else(|| leading_cs.and_then(|cs| cs.color))
                .map(|c| c.to_css_hex())
                .unwrap_or_else(|| color_hex.clone());
            let dc_face_opt = cfg
                .resolve_face_for_style(dc_family, dc_bold, dc_italic, false)
                .map(|(_, f)| f);
            let dc_sub_opt = dc_face_opt.and_then(|f| {
                substitute_font_metrics(dc_family, f, active_style.font_size_pt * 3.0, false)
            });
            let cap_ratio = if dc_sub_opt.is_some() {
                if dc_family.contains("AppleSDGothic") {
                    0.760
                } else {
                    0.714
                }
            } else {
                dc_face_opt
                    .and_then(|f| {
                        let upem = f.units_per_em().max(1) as f32;
                        let cap_u = f.os2.as_ref().and_then(|o| o.cap_height).unwrap_or(0);
                        if cap_u > 0 {
                            Some(((cap_u as f32) / upem).clamp(0.62, 0.84))
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0.72)
            };
            let body_cap_h = ((font_fp.0 as f32) * cap_ratio).max((font_fp.0 as f32) * 0.68);
            let target_cap_h = (((dc_lines - 1) as f32) * (body_lh as f32)) + body_cap_h;
            let char_scale = dc.character_scale.unwrap_or(1.0).clamp(0.5, 2.0);
            let dc_font_q26 = ((target_cap_h / cap_ratio) * char_scale).round() as i32;
            let dc_font_fp = FpPt(dc_font_q26.max(font_fp.0));
            let dc_sub_scaled = dc_face_opt
                .and_then(|f| substitute_font_metrics(dc_family, f, dc_font_fp.to_f32(), false));
            let dc_adv_q26: i32 = dc_text
                .chars()
                .map(|ch| {
                    if let Some(f) = dc_face_opt {
                        let gid = f.glyph_id(ch);
                        if gid != 0 {
                            let raw = f.glyph_advance_q26(gid, Q26Pt(dc_font_fp.0));
                            if let Some(sub) = dc_sub_scaled {
                                return sub.scale_char_advance_q26(ch, raw, Q26Pt(dc_font_fp.0)).0;
                            }
                            return raw.0;
                        }
                    }
                    measure_char_q26(ch, dc_font_fp, dc_bold, cfg)
                })
                .sum();
            let opt_scale = dc_sub_scaled
                .map(|s| s.optical_scale_x1000 as i64)
                .unwrap_or(1000);
            let (dc_lsb_q26, dc_optical_w_q26, dc_x_center_q26) = if let Some(f) = dc_face_opt {
                let first_ch = dc_text.chars().next();
                if let Some(ch) = first_ch {
                    let gid = f.glyph_id(ch);
                    if gid != 0 {
                        let raw_adv = f.glyph_advance_q26(gid, Q26Pt(dc_font_fp.0));
                        let x_ctr = if (ch as u32) < 0x0250 {
                            dc_sub_scaled
                                .map(|sub| {
                                    let eff_adv = sub.scale_char_advance_q26(
                                        ch,
                                        raw_adv,
                                        Q26Pt(dc_font_fp.0),
                                    );
                                    sub.outline_x_offset_q26(raw_adv, eff_adv)
                                })
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        if let Ok(ol) = f.extract_design_outline(gid) {
                            if !ol.is_empty() && ol.max_x > ol.min_x && ol.max_y > ol.min_y {
                                let raw_lsb =
                                    f.design_units_to_q26(ol.min_x, Q26Pt(dc_font_fp.0)).0;
                                let lsb = ((raw_lsb as i64 * opt_scale + 500) / 1000) as i32;
                                let opt_w = if dc_chars == 1 {
                                    let raw_w = f
                                        .design_units_to_q26(
                                            ol.max_x - ol.min_x,
                                            Q26Pt(dc_font_fp.0),
                                        )
                                        .0;
                                    let scaled_w = ((raw_w as i64 * opt_scale + 500) / 1000) as i32;
                                    if dc_sub_scaled.is_some() {
                                        let adj_w = if dc_family.contains("AppleSDGothic") {
                                            (((scaled_w as i64) * 1035 + 500) / 1000) as i32
                                        } else {
                                            (((scaled_w as i64) * 980 + 500) / 1000) as i32
                                        };
                                        adj_w.min((dc_adv_q26 - lsb).max(FpPt::SCALE * 4))
                                    } else {
                                        scaled_w
                                    }
                                } else {
                                    (dc_adv_q26 - lsb).max(FpPt::SCALE * 4)
                                };
                                (lsb.max(0), opt_w.max(FpPt::SCALE * 4), x_ctr)
                            } else {
                                (0, dc_adv_q26, x_ctr)
                            }
                        } else {
                            (0, dc_adv_q26, x_ctr)
                        }
                    } else {
                        (0, dc_adv_q26, 0)
                    }
                } else {
                    (0, dc_adv_q26, 0)
                }
            } else {
                (0, dc_adv_q26, 0)
            };
            let dc_pad_q26 = FpPt::from_f32(dc.padding_pt.unwrap_or(4.5).max(1.5)).0;
            let dc_contour_clearance = ((dc_font_fp.0 as i64) * 5 + 50) / 100;
            let dc_wrap_w_q26 = dc_optical_w_q26 + (dc_contour_clearance as i32);
            let dc_indent_q26 = (dc_wrap_w_q26 + dc_pad_q26).min((full_avail_w * 55) / 100);
            let dc_top_y = cur_y;
            let dc_baseline = dc_top_y + ((dc_lines - 1) as i32) * body_lh + body_bo;
            let dc_line = PositionedLine {
                text: dc_text.to_string(),
                utf16_start: para_content_u16_base,
                utf16_end: para_content_u16_base + dc_u16_len,
                x: FpPt(base_x - dc_lsb_q26 - dc_x_center_q26),
                y: FpPt(dc_top_y),
                baseline_y: FpPt(dc_baseline),
                width: FpPt(dc_optical_w_q26),
                target_width: FpPt(dc_optical_w_q26),
                height: FpPt(dc_span_h),
                font_size: dc_font_fp,
                alignment: TextAlignment::Left,
                bold: dc_bold,
                italic: dc_italic,
                underline: false,
                color_hex: dc_color_hex.clone(),
                font_family: dc_family.to_string(),
                tracked_change_bar_hex: None,
                list_marker: None,
                segments: vec![InlineSegment {
                    text: dc_text.to_string(),
                    bold: dc_bold,
                    italic: dc_italic,
                    underline: false,
                    strikethrough: false,
                    superscript: false,
                    subscript: false,
                    monospace: false,
                    font_family: Some(dc_family.to_string()),
                    font_size_override: Some(dc_font_fp),
                    color_hex: dc_color_hex,
                    background_hex: None,
                }],
                shaped: None,
            };
            let dc_fill_opt = dc
                .shape_enabled
                .then(|| dc.background_fill_rgba.filter(|c| c.a > 0))
                .flatten();
            let dc_stroke_opt = dc
                .shape_enabled
                .then(|| dc.border_stroke_rgba.filter(|c| c.a > 0))
                .flatten();
            if dc_fill_opt.is_some() || dc_stroke_opt.is_some() {
                let bg_pad = FpPt::from_f32(2.0).0;
                cur_prims.push(PagePrimitive::FloatingShapeBox {
                    shape_id: dc.id,
                    x: FpPt(base_x - bg_pad),
                    y: FpPt(dc_top_y),
                    width: FpPt(dc_adv_q26 + bg_pad * 2),
                    height: FpPt(dc_span_h),
                    corner_radius: FpPt::from_f32(dc.corner_radius_pt.unwrap_or(0.0)),
                    fill_hex: dc_fill_opt.map(|c| c.to_css_hex()),
                    stroke_hex: dc_stroke_opt.map(|c| c.to_css_hex()),
                    stroke_width: FpPt::from_f32(
                        dc.border_stroke_width_pt
                            .unwrap_or(if dc_stroke_opt.is_some() { 1.0 } else { 0.0 }),
                    ),
                    has_shadow: false,
                    bezier_path: None,
                    tail_arrow: false,
                    lines: vec![dc_line],
                });
            } else {
                cur_lines.push(dc_line);
                if pages.len() == block_start_page {
                    block_lines_on_start_page += 1;
                }
            }
            cur_hits.push(HitRect {
                utf16_start: para_content_u16_base,
                utf16_end: para_content_u16_base + dc_u16_len,
                x: FpPt(base_x),
                y: FpPt(dc_top_y),
                width: FpPt(dc_adv_q26.max(FpPt::SCALE * 8)),
                height: FpPt(dc_span_h),
            });

            if !rest_text.is_empty() {
                let tokens = tokenize_line_units(rest_text, cfg.wrap_mode);
                let mut tok_idx = 0usize;
                let mut char_skip = 0usize;
                let mut dc_u16 = para_content_u16_base + dc_u16_len;
                let mut dc_line_idx = 0usize;
                let mut guard_dc = 0usize;
                while tok_idx < tokens.len() && guard_dc < 4096 {
                    guard_dc += 1;
                    let fn_res = measure_footnotes_reserve(
                        &cur_footnotes,
                        &[],
                        base_avail_w,
                        &mut cache.word_cache,
                    );
                    let col_lim_y = compute_col_limit(
                        cur_col,
                        sec_remaining_h,
                        sec_band_top_y,
                        base_max_y - fn_res,
                        body_lh,
                    );
                    if cur_y > sec_band_top_y && cur_y + body_lh > col_lim_y {
                        col_max_y = col_max_y.max(cur_y);
                        if cur_col + 1 < n_cols {
                            cur_col += 1;
                            cur_y = sec_band_top_y;
                        } else {
                            emit_column_rules_if_needed(
                                &mut cur_prims,
                                sections[active_sec_idx].show_column_rule,
                                left_m.0,
                                &cols_geom,
                                sec_band_top_y,
                                col_max_y,
                            );
                            flush_page(
                                &mut pages,
                                &mut cur_prims,
                                &mut cur_lines,
                                &mut cur_hits,
                                &mut cur_footnotes,
                                &mut cur_text_effects,
                                &mut cur_rubies,
                                &mut cur_wrap_grid,
                                &mut cache.word_cache,
                                &page_spec,
                            );
                            cur_col = 0;
                            sec_band_top_y = top_m.0;
                            cur_y = top_m.0;
                            col_max_y = top_m.0;
                            block_lines_on_start_page = 0;
                        }
                    }
                    let (c_rx, c_w) = cols_geom[cur_col];
                    let in_dc_band = pages.len() == block_start_page
                        && cur_col == block_start_col
                        && dc_line_idx < dc_lines;
                    let line_x0 =
                        left_m.0 + c_rx + left_indent + if in_dc_band { dc_indent_q26 } else { 0 };
                    let line_w_avail = (c_w
                        - left_indent
                        - right_indent
                        - callout_pad
                        - if in_dc_band { dc_indent_q26 } else { 0 })
                    .max(FpPt::SCALE * 32);
                    let (l_text, u_start, u_end, l_w) = pack_single_line_for_style(
                        &tokens,
                        &mut tok_idx,
                        &mut char_skip,
                        &mut dc_u16,
                        line_w_avail,
                        active_style,
                        &snap.char_runs,
                        &meta.char_styles,
                        cfg,
                    );
                    let is_last_line = tok_idx >= tokens.len() && char_skip == 0;
                    let ends_forced_break =
                        char_skip == 0 && tok_idx > 0 && tokens[tok_idx - 1] == "\u{2028}";
                    let line_align = if active_style.alignment == TextAlignment::Justified
                        && (is_last_line || ends_forced_break)
                    {
                        if ext_para.is_some_and(|e| e.writing_direction_rtl) {
                            TextAlignment::Right
                        } else {
                            TextAlignment::Left
                        }
                    } else {
                        active_style.alignment
                    };
                    let x = match line_align {
                        TextAlignment::Right => FpPt(line_x0 + (line_w_avail - l_w).max(0)),
                        TextAlignment::Center => FpPt(line_x0 + ((line_w_avail - l_w).max(0) / 2)),
                        _ => FpPt(line_x0),
                    };
                    let segments = build_inline_segments_from_runs(
                        &l_text,
                        u_start,
                        active_style,
                        &snap.char_runs,
                        &meta.char_styles,
                        &meta.hyperlinks,
                        &meta.comments,
                        cfg.show_comments,
                        &meta.tracked_changes,
                        &meta.tracked_change_color_hex,
                        &footnote_sup_ranges,
                    );
                    cur_lines.push(PositionedLine {
                        text: l_text,
                        utf16_start: u_start,
                        utf16_end: u_end,
                        x,
                        y: FpPt(cur_y),
                        baseline_y: FpPt(cur_y + body_bo),
                        width: FpPt(l_w),
                        target_width: FpPt(line_w_avail),
                        height: FpPt(body_lh),
                        font_size: font_fp,
                        alignment: line_align,
                        bold: is_bold,
                        italic: active_style.italic,
                        underline: false,
                        color_hex: color_hex.clone(),
                        font_family: active_style.font_family.clone(),
                        tracked_change_bar_hex: None,
                        list_marker: None,
                        segments,
                        shaped: None,
                    });
                    cur_hits.push(HitRect {
                        utf16_start: u_start,
                        utf16_end: u_end,
                        x,
                        y: FpPt(cur_y),
                        width: FpPt(l_w.max(FpPt::SCALE * 8)),
                        height: FpPt(body_lh),
                    });
                    if pages.len() == block_start_page {
                        block_lines_on_start_page += 1;
                    }
                    cur_y += body_lh;
                    col_max_y = col_max_y.max(cur_y);
                    sec_remaining_h = (sec_remaining_h - body_lh).max(0);
                    dc_line_idx += 1;
                }
            }
            if pages.len() == block_start_page && cur_col == block_start_col {
                cur_y = cur_y.max(dc_top_y + dc_span_h);
                col_max_y = col_max_y.max(cur_y);
            }
        } else if !needs_dynamic_wrap {
            let forced_break_u16s: Vec<u32> = if clean_para.contains('\u{2028}') {
                let mut acc = 0u32;
                let mut pos = Vec::new();
                for ch in clean_para.chars() {
                    if ch == '\u{2028}' {
                        pos.push(acc);
                    }
                    acc += ch.len_utf16() as u32;
                }
                pos
            } else {
                Vec::new()
            };
            for (l_idx, (l_text, u_start, u_end, l_w)) in shaped_memo.lines.iter().enumerate() {
                let fn_res = if !fns_attached && !para_fns.is_empty() {
                    measure_footnotes_reserve(
                        &cur_footnotes,
                        &para_fns,
                        base_avail_w,
                        &mut cache.word_cache,
                    )
                } else {
                    measure_footnotes_reserve(
                        &cur_footnotes,
                        &[],
                        base_avail_w,
                        &mut cache.word_cache,
                    )
                };
                let page_lim_y = base_max_y - fn_res;
                let (base_line_h, base_line_bo) = shaped_memo
                    .per_line_metrics
                    .get(l_idx)
                    .copied()
                    .unwrap_or((shaped_memo.line_h, shaped_memo.baseline_off));
                let col_lim_y = compute_col_limit(
                    cur_col,
                    sec_remaining_h,
                    sec_band_top_y,
                    page_lim_y,
                    base_line_h,
                );

                let lines_rem = shaped_memo.lines.len() - l_idx;
                let mut eff_bp = break_policy;
                if l_idx > 0 {
                    eff_bp.orphan_min_lines = 1;
                }
                let widow_min = if eff_bp.widow_orphan_control {
                    eff_bp.widow_min_lines.max(1) as usize
                } else {
                    1
                };
                let orphan_min = if break_policy.widow_orphan_control {
                    break_policy.orphan_min_lines.max(1) as usize
                } else {
                    1
                };
                let split_desc = ParagraphMetricDescriptor {
                    flags: ParagraphBreakFlags64::from_style_and_policy(
                        active_style,
                        eff_bp,
                        para_fns.len(),
                        lines_rem,
                        (lines_rem as i32).saturating_mul(base_line_h),
                    ),
                    line_count: lines_rem,
                    line_height_q26: base_line_h,
                    space_before_q26: 0,
                    space_after_q26: 0,
                    extra_box_padding_q26: 0,
                };
                let slot_avail = (col_lim_y - cur_y).max(0);
                let full_slot_cap = (page_lim_y - top_m.0).max(base_line_h * 2);
                let slot_is_fresh = cur_y <= sec_band_top_y;
                let should_check_split = !active_style.is_callout
                    && !slot_is_fresh
                    && (l_idx == 0 || (lines_rem <= widow_min && l_idx >= orphan_min));
                let split_decision = if should_check_split {
                    solve_paragraph_line_split(
                        &split_desc,
                        slot_avail,
                        full_slot_cap,
                        slot_is_fresh,
                        0,
                    )
                } else {
                    ParagraphSplitDecision::FitEntireParagraph
                };
                let widow_push = matches!(
                    split_decision,
                    ParagraphSplitDecision::AdvanceSlotBeforeParagraph
                );

                if widow_push || (cur_y > sec_band_top_y && cur_y + base_line_h > col_lim_y) {
                    col_max_y = col_max_y.max(cur_y);
                    if cur_col + 1 < n_cols {
                        cur_col += 1;
                        cur_y = sec_band_top_y;
                        if l_idx == 0 {
                            block_start_col = cur_col;
                            block_top_y = cur_y;
                            block_x_min = left_m.0 + cols_geom[cur_col].0;
                            block_x_max = block_x_min + cols_geom[cur_col].1;
                        }
                    } else {
                        emit_column_rules_if_needed(
                            &mut cur_prims,
                            sections[active_sec_idx].show_column_rule,
                            left_m.0,
                            &cols_geom,
                            sec_band_top_y,
                            col_max_y,
                        );
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_text_effects,
                            &mut cur_rubies,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                            &page_spec,
                        );
                        cur_col = 0;
                        sec_band_top_y = top_m.0;
                        cur_y = top_m.0;
                        col_max_y = top_m.0;
                        if l_idx == 0 {
                            block_start_page = pages.len();
                            block_start_col = 0;
                            block_line_start = 0;
                            block_top_y = cur_y;
                            block_x_min = left_m.0 + cols_geom[0].0;
                            block_x_max = block_x_min + cols_geom[0].1;
                        } else {
                            block_lines_on_start_page = 0;
                        }
                    }
                }

                if !fns_attached && !para_fns.is_empty() {
                    let mut fn_guard = 0u8;
                    while fn_guard < 8 {
                        fn_guard += 1;
                        let joint_fn_h = measure_footnotes_reserve(
                            &cur_footnotes,
                            &para_fns,
                            base_avail_w,
                            &mut cache.word_cache,
                        );
                        if cur_y > sec_band_top_y && cur_y + base_line_h > base_max_y - joint_fn_h {
                            emit_column_rules_if_needed(
                                &mut cur_prims,
                                sections[active_sec_idx].show_column_rule,
                                left_m.0,
                                &cols_geom,
                                sec_band_top_y,
                                col_max_y.max(cur_y),
                            );
                            flush_page(
                                &mut pages,
                                &mut cur_prims,
                                &mut cur_lines,
                                &mut cur_hits,
                                &mut cur_footnotes,
                                &mut cur_text_effects,
                                &mut cur_rubies,
                                &mut cur_wrap_grid,
                                &mut cache.word_cache,
                                &page_spec,
                            );
                            cur_col = 0;
                            sec_band_top_y = top_m.0;
                            cur_y = top_m.0;
                            col_max_y = top_m.0;
                            if l_idx == 0 {
                                block_start_page = pages.len();
                                block_start_col = 0;
                                block_line_start = 0;
                                block_top_y = cur_y;
                            }
                        } else {
                            break;
                        }
                    }
                    cur_footnotes.append(&mut para_fns);
                    fns_attached = true;
                }

                let (col_rx, col_w) = cols_geom[cur_col];
                let line_first_extra = if l_idx == 0 {
                    first_line_extra_indent
                } else {
                    0
                };
                let line_base_x = left_m.0 + col_rx + left_indent + line_first_extra;
                let line_avail_w =
                    (col_w - left_indent - right_indent - callout_pad - line_first_extra)
                        .max(FpPt::SCALE * 32);

                let is_last_line = l_idx + 1 == shaped_memo.lines.len();
                let ends_forced_break = !forced_break_u16s.is_empty() && {
                    let rel_end = u_end.saturating_sub(para_content_u16_base);
                    rel_end > 0 && forced_break_u16s.binary_search(&(rel_end - 1)).is_ok()
                };
                let line_align = if active_style.alignment == TextAlignment::Justified
                    && (is_last_line || ends_forced_break)
                {
                    if ext_para.is_some_and(|e| e.writing_direction_rtl) {
                        TextAlignment::Right
                    } else {
                        TextAlignment::Left
                    }
                } else {
                    active_style.alignment
                };

                let x = match line_align {
                    TextAlignment::Right => FpPt(line_base_x + (line_avail_w - *l_w).max(0)),
                    TextAlignment::Center => FpPt(line_base_x + ((line_avail_w - *l_w).max(0) / 2)),
                    _ => FpPt(line_base_x),
                };

                let mut segments = build_inline_segments_from_runs(
                    l_text,
                    *u_start,
                    active_style,
                    &snap.char_runs,
                    &meta.char_styles,
                    &meta.hyperlinks,
                    &meta.comments,
                    cfg.show_comments,
                    &meta.tracked_changes,
                    &meta.tracked_change_color_hex,
                    &footnote_sup_ranges,
                );
                if !small_caps_lower_u16.is_empty() {
                    let mut split_segs: Vec<InlineSegment> = Vec::with_capacity(segments.len() * 2);
                    let mut seg_u16 = *u_start;
                    for seg in segments {
                        let base_sz = seg
                            .font_size_override
                            .map(|f| f.to_f32())
                            .unwrap_or(active_style.font_size_pt);
                        let sc_sz = Some(FpPt::from_f32((base_sz * 0.78).max(4.0)));
                        let mut cur_txt = String::new();
                        let mut cur_sc = false;
                        for (ci, ch) in seg.text.chars().enumerate() {
                            let is_sc = small_caps_lower_u16.contains(&seg_u16);
                            if ci > 0 && is_sc != cur_sc && !cur_txt.is_empty() {
                                let mut piece = seg.clone();
                                piece.text = std::mem::take(&mut cur_txt);
                                if cur_sc {
                                    piece.font_size_override = sc_sz;
                                }
                                split_segs.push(piece);
                            }
                            cur_sc = is_sc;
                            cur_txt.push(ch);
                            seg_u16 += ch.len_utf16() as u32;
                        }
                        if !cur_txt.is_empty() {
                            let mut piece = seg;
                            piece.text = cur_txt;
                            if cur_sc {
                                piece.font_size_override = sc_sz;
                            }
                            split_segs.push(piece);
                        }
                    }
                    segments = split_segs;
                }
                let has_tc = meta
                    .tracked_changes
                    .iter()
                    .any(|t| *u_end > t.utf16_start && *u_start < t.utf16_end);
                let has_comment = cfg.show_comments
                    && meta.comments.iter().any(|c| {
                        c.scope == pgx2_model::CommentScope::Body
                            && *u_end > c.utf16_start
                            && *u_start < c.utf16_end
                    });
                let seg_has_rich_override = segments.len() > 1
                    || segments.iter().any(|s| {
                        s.strikethrough
                            || s.superscript
                            || s.subscript
                            || s.font_size_override.is_some()
                            || s.bold != is_bold
                            || s.italic != active_style.italic
                            || s.font_family.as_deref().unwrap_or("") != active_style.font_family
                    });

                let mut eff_line_h = base_line_h;
                let mut eff_baseline_off = base_line_bo;
                apply_cjk_fallback_line_metrics(
                    l_text,
                    font_fp,
                    active_style,
                    ext_para,
                    cfg,
                    &mut eff_line_h,
                    &mut eff_baseline_off,
                );
                apply_rtl_fallback_line_metrics(
                    l_text,
                    &segments,
                    font_fp,
                    active_style,
                    ext_para,
                    cfg,
                    &mut eff_line_h,
                    &mut eff_baseline_off,
                );
                if !is_last_line
                    && segments.iter().any(|s| {
                        s.font_family
                            .as_deref()
                            .is_some_and(|f| !f.is_empty() && f != active_style.font_family)
                    })
                {
                    let base_mono = active_style.font_family.contains("Courier")
                        || active_style.font_family.contains("Menlo")
                        || active_style.font_family.contains("Mono");
                    if let Some((_, base_face)) = cfg.resolve_face_for_style(
                        &active_style.font_family,
                        is_bold,
                        active_style.italic,
                        base_mono,
                    ) {
                        let base_q = Q26Pt(font_fp.0);
                        let base_desc_q = effective_font_descender_q26(
                            &active_style.font_family,
                            base_face,
                            active_style.font_size_pt,
                            base_q,
                            base_mono,
                        );
                        let base_desc_pt = (base_desc_q + FpPt::SCALE - 1) / FpPt::SCALE;
                        let mut max_extra_pt = 0i32;
                        for seg in &segments {
                            if let Some(fam) = seg
                                .font_family
                                .as_deref()
                                .filter(|f| !f.is_empty() && *f != active_style.font_family)
                            {
                                let seg_mono = fam.contains("Courier")
                                    || fam.contains("Menlo")
                                    || fam.contains("Mono");
                                if let Some((_, seg_face)) =
                                    cfg.resolve_face_for_style(fam, seg.bold, seg.italic, seg_mono)
                                {
                                    let seg_fp = seg.font_size_override.unwrap_or(font_fp);
                                    let seg_sz_pt = (seg_fp.0 as f32) / (FpPt::SCALE as f32);
                                    let seg_desc_q = effective_font_descender_q26(
                                        fam,
                                        seg_face,
                                        seg_sz_pt,
                                        Q26Pt(seg_fp.0),
                                        seg_mono,
                                    );
                                    let seg_desc_pt = (seg_desc_q + FpPt::SCALE - 1) / FpPt::SCALE;
                                    if seg_desc_pt > base_desc_pt {
                                        max_extra_pt = max_extra_pt.max(seg_desc_pt - base_desc_pt);
                                    }
                                }
                            }
                        }
                        if max_extra_pt > 0 {
                            eff_line_h += max_extra_pt * FpPt::SCALE;
                        }
                    }
                }

                for (eq_pos, _, tset, emitted) in &para_inline_eqs {
                    if !*emitted && *eq_pos >= *u_start && (*eq_pos < *u_end || is_last_line) {
                        let asc_fp = FpPt::from_f32(tset.ascent_pt).0;
                        let desc_fp = FpPt::from_f32(tset.descent_pt).0;
                        if asc_fp > eff_baseline_off {
                            let extra_top = asc_fp - eff_baseline_off;
                            eff_baseline_off += extra_top;
                            eff_line_h += extra_top;
                        }
                        if eff_baseline_off + desc_fp > eff_line_h {
                            eff_line_h = eff_baseline_off + desc_fp;
                        }
                    }
                }

                if l_text.contains('\t') {
                    let para_origin_x = left_m.0 + cols_geom[cur_col].0;
                    let col_right_x = para_origin_x + cols_geom[cur_col].1;
                    let default_tab_step_q26 = FpPt::from_f32(
                        ext_para
                            .map(|e| e.default_tab_stops_pt)
                            .filter(|v| v.is_finite() && *v > 4.0)
                            .unwrap_or(36.0),
                    )
                    .0;
                    let decimal_sep_char = '.';
                    let measure_segs_w = |segs: &[InlineSegment],
                                          fallback_txt: &str,
                                          wc: &mut ShapingWordCache|
                     -> i32 {
                        let mut acc = 0i32;
                        if segs.is_empty() {
                            return fallback_txt
                                .chars()
                                .map(|c| measure_char_q26(c, font_fp, is_bold, cfg))
                                .fold(0i32, |a, b| a.saturating_add(b));
                        }
                        for sg in segs {
                            let sfp = sg.font_size_override.unwrap_or(font_fp);
                            let mut st_tmp = active_style.clone();
                            st_tmp.bold_heading = sg.bold;
                            st_tmp.italic = sg.italic;
                            st_tmp.font_size_pt = (sfp.0 as f32) / (FpPt::SCALE as f32);
                            if let Some(ref f) = sg.font_family {
                                st_tmp.font_family = f.clone();
                            }
                            let sw =
                                shape_single_line_for_style(&sg.text, 0, sfp, &st_tmp, cfg, wc)
                                    .map(|sl| sl.total_advance.0)
                                    .unwrap_or_else(|| {
                                        sg.text
                                            .chars()
                                            .map(|c| measure_char_q26(c, sfp, sg.bold, cfg))
                                            .fold(0i32, |a, b| a.saturating_add(b))
                                    });
                            acc = acc.saturating_add(sw);
                        }
                        acc
                    };
                    let base_y = FpPt(cur_y + eff_baseline_off);
                    let mut tab_parts = l_text.split('\t');
                    let mut part_u16 = *u_start;
                    let mut pen_x = x.0;
                    if let Some(first_part) = tab_parts.next() {
                        let first_u16_end = part_u16 + (first_part.encode_utf16().count() as u32);
                        let first_segs = build_inline_segments_from_runs(
                            first_part,
                            part_u16,
                            active_style,
                            &snap.char_runs,
                            &meta.char_styles,
                            &meta.hyperlinks,
                            &meta.comments,
                            cfg.show_comments,
                            &meta.tracked_changes,
                            &meta.tracked_change_color_hex,
                            &footnote_sup_ranges,
                        );
                        attach_line_text_effects(
                            part_u16,
                            &first_segs,
                            active_style.id,
                            &snap.char_runs,
                            &meta.extra_char_effects,
                            &mut cur_text_effects,
                        );
                        let first_w =
                            measure_segs_w(&first_segs, first_part, &mut cache.word_cache);
                        cur_lines.push(PositionedLine {
                            text: first_part.to_string(),
                            utf16_start: part_u16,
                            utf16_end: first_u16_end,
                            x,
                            y: FpPt(cur_y),
                            baseline_y: base_y,
                            width: FpPt(first_w),
                            target_width: FpPt(line_avail_w),
                            height: FpPt(eff_line_h),
                            font_size: font_fp,
                            alignment: TextAlignment::Left,
                            bold: is_bold,
                            italic: active_style.italic,
                            underline: false,
                            color_hex: color_hex.clone(),
                            font_family: active_style.font_family.clone(),
                            tracked_change_bar_hex: None,
                            list_marker: if l_idx == 0 {
                                list_marker.clone()
                            } else {
                                None
                            },
                            segments: first_segs,
                            shaped: None,
                        });
                        pen_x = x.0 + first_w;
                        part_u16 = first_u16_end + 1;
                    }
                    let min_tab_gap = FpPt::from_f32(4.0).0;
                    for seg_txt in tab_parts {
                        let tab_u16 = part_u16.saturating_sub(1);
                        let seg_u16_end = part_u16 + (seg_txt.encode_utf16().count() as u32);
                        let seg_segs = build_inline_segments_from_runs(
                            seg_txt,
                            part_u16,
                            active_style,
                            &snap.char_runs,
                            &meta.char_styles,
                            &meta.hyperlinks,
                            &meta.comments,
                            cfg.show_comments,
                            &meta.tracked_changes,
                            &meta.tracked_change_color_hex,
                            &footnote_sup_ranges,
                        );
                        attach_line_text_effects(
                            part_u16,
                            &seg_segs,
                            active_style.id,
                            &snap.char_runs,
                            &meta.extra_char_effects,
                            &mut cur_text_effects,
                        );
                        let seg_w = measure_segs_w(&seg_segs, seg_txt, &mut cache.word_cache);
                        let rel_pen_x = (pen_x - para_origin_x).max(0);
                        let matched_stop = ext_para.and_then(|e| {
                            e.tabs
                                .iter()
                                .filter(|t| t.position_pt.is_finite() && t.position_pt > 0.0)
                                .filter(|t| FpPt::from_f32(t.position_pt).0 > rel_pen_x + 1)
                                .min_by(|a, b| {
                                    a.position_pt
                                        .partial_cmp(&b.position_pt)
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                })
                        });
                        let (stop_x, stop_align, leader_glyph_opt) = if let Some(ts) = matched_stop
                        {
                            (
                                (para_origin_x + FpPt::from_f32(ts.position_pt).0).min(col_right_x),
                                ts.alignment,
                                ts.leader.trim().chars().next(),
                            )
                        } else {
                            let next_mult = ((rel_pen_x / default_tab_step_q26) + 1)
                                .saturating_mul(default_tab_step_q26);
                            (
                                (para_origin_x + next_mult).min(col_right_x),
                                TabStopAlignment::Left,
                                None,
                            )
                        };
                        let seg_x = match stop_align {
                            TabStopAlignment::Left => stop_x.max(pen_x + min_tab_gap),
                            TabStopAlignment::Center => {
                                (stop_x - seg_w / 2).max(pen_x + min_tab_gap)
                            }
                            TabStopAlignment::Right => (stop_x - seg_w).max(pen_x + min_tab_gap),
                            TabStopAlignment::Decimal => {
                                let dec_pos = seg_txt
                                    .find(decimal_sep_char)
                                    .or_else(|| seg_txt.find('.'))
                                    .unwrap_or(seg_txt.len());
                                let prefix = &seg_txt[..dec_pos];
                                let prefix_segs = build_inline_segments_from_runs(
                                    prefix,
                                    part_u16,
                                    active_style,
                                    &snap.char_runs,
                                    &meta.char_styles,
                                    &meta.hyperlinks,
                                    &meta.comments,
                                    cfg.show_comments,
                                    &meta.tracked_changes,
                                    &meta.tracked_change_color_hex,
                                    &footnote_sup_ranges,
                                );
                                let prefix_w =
                                    measure_segs_w(&prefix_segs, prefix, &mut cache.word_cache);
                                (stop_x - prefix_w).max(pen_x + min_tab_gap)
                            }
                            _ => stop_x.max(pen_x + min_tab_gap),
                        };
                        let pad_l = FpPt::from_f32(1.5).0;
                        let pad_r = FpPt::from_f32(0.5).0;
                        let gap_w = seg_x - pen_x - pad_l - pad_r;
                        if let (Some(leader_glyph), true) =
                            (leader_glyph_opt, gap_w > FpPt::from_f32(4.0).0)
                        {
                            let tab_segs = build_inline_segments_from_runs(
                                "\t",
                                tab_u16,
                                active_style,
                                &snap.char_runs,
                                &meta.char_styles,
                                &meta.hyperlinks,
                                &meta.comments,
                                cfg.show_comments,
                                &meta.tracked_changes,
                                &meta.tracked_change_color_hex,
                                &footnote_sup_ranges,
                            );
                            let leader_fp = tab_segs
                                .first()
                                .and_then(|s| s.font_size_override)
                                .or_else(|| seg_segs.first().and_then(|s| s.font_size_override))
                                .unwrap_or(font_fp);
                            let leader_col = tab_segs
                                .first()
                                .map(|s| s.color_hex.clone())
                                .unwrap_or_else(|| color_hex.clone());
                            let mut leader_st = active_style.clone();
                            leader_st.bold_heading = false;
                            leader_st.italic = false;
                            leader_st.font_size_pt = leader_fp.to_f32();
                            let glyph_s = leader_glyph.to_string();
                            let dot_w = shape_single_line_for_style(
                                &glyph_s,
                                0,
                                leader_fp,
                                &leader_st,
                                cfg,
                                &mut cache.word_cache,
                            )
                            .map(|sl| sl.total_advance.0)
                            .filter(|&w| w > 0)
                            .unwrap_or_else(|| {
                                measure_char_q26(leader_glyph, leader_fp, false, cfg)
                            })
                            .max(FpPt::from_f32(1.8).0);
                            let n_dots = ((gap_w / dot_w).max(1) as usize).min(240);
                            let leader_str: String =
                                std::iter::repeat_n(leader_glyph, n_dots).collect();
                            let leader_w = (n_dots as i32).saturating_mul(dot_w);
                            let leader_x = (seg_x - pad_r - leader_w).max(pen_x + pad_l);
                            let mut l_seg = InlineSegment::plain(
                                leader_str.clone(),
                                false,
                                false,
                                false,
                                leader_col.clone(),
                            );
                            if leader_fp != font_fp {
                                l_seg.font_size_override = Some(leader_fp);
                            }
                            cur_lines.push(PositionedLine {
                                text: leader_str,
                                utf16_start: tab_u16,
                                utf16_end: part_u16,
                                x: FpPt(leader_x),
                                y: FpPt(cur_y),
                                baseline_y: base_y,
                                width: FpPt(leader_w),
                                target_width: FpPt(leader_w),
                                height: FpPt(eff_line_h),
                                font_size: leader_fp,
                                alignment: TextAlignment::Left,
                                bold: false,
                                italic: false,
                                underline: false,
                                color_hex: leader_col,
                                font_family: active_style.font_family.clone(),
                                tracked_change_bar_hex: None,
                                list_marker: None,
                                segments: vec![l_seg],
                                shaped: None,
                            });
                        }
                        let emitted_align = match stop_align {
                            TabStopAlignment::Right => TextAlignment::Right,
                            TabStopAlignment::Center => TextAlignment::Center,
                            _ => TextAlignment::Left,
                        };
                        cur_lines.push(PositionedLine {
                            text: seg_txt.to_string(),
                            utf16_start: part_u16,
                            utf16_end: seg_u16_end,
                            x: FpPt(seg_x),
                            y: FpPt(cur_y),
                            baseline_y: base_y,
                            width: FpPt(seg_w),
                            target_width: FpPt(seg_w),
                            height: FpPt(eff_line_h),
                            font_size: font_fp,
                            alignment: emitted_align,
                            bold: is_bold,
                            italic: active_style.italic,
                            underline: false,
                            color_hex: color_hex.clone(),
                            font_family: active_style.font_family.clone(),
                            tracked_change_bar_hex: None,
                            list_marker: None,
                            segments: seg_segs,
                            shaped: None,
                        });
                        pen_x = seg_x + seg_w;
                        part_u16 = seg_u16_end + 1;
                    }
                } else {
                    let line_tracking_em = snap
                        .char_runs
                        .partition_point(|r| r.utf16_index <= *u_start)
                        .checked_sub(1)
                        .and_then(|i| snap.char_runs.get(i))
                        .and_then(|r| r.style_id)
                        .and_then(|id| meta.extended_char_styles.get(&id))
                        .and_then(|e| e.tracking)
                        .filter(|t| t.is_finite() && t.abs() > 0.005)
                        .or_else(|| {
                            meta.extended_char_styles
                                .get(&active_style.id)
                                .and_then(|e| e.tracking)
                                .filter(|t| t.is_finite() && t.abs() > 0.005)
                        })
                        .map(|t| t.clamp(-2.0, 2.0))
                        .unwrap_or(0.0);
                    let mut line_bold_eff = is_bold;
                    let mut line_italic_eff = active_style.italic;
                    let mut line_fam_eff = active_style.font_family.clone();
                    let mut line_font_fp_eff = font_fp;
                    let mut line_w_eff = *l_w;
                    let tracked_shaped = if line_tracking_em.abs() > 0.005
                        && !l_text.trim().is_empty()
                        && !segments.is_empty()
                        && segments.iter().all(|s| {
                            !s.strikethrough
                                && !s.superscript
                                && !s.subscript
                                && s.background_hex.is_none()
                                && s.bold == segments[0].bold
                                && s.italic == segments[0].italic
                                && s.font_family == segments[0].font_family
                        }) {
                        let base_sz_pt = segments
                            .iter()
                            .filter(|s| !s.text.trim().is_empty())
                            .map(|s| {
                                s.font_size_override
                                    .map(|f| f.to_f32())
                                    .unwrap_or(active_style.font_size_pt)
                            })
                            .fold(0.0f32, f32::max);
                        let eff_sz_pt = if base_sz_pt > 1.0 {
                            base_sz_pt
                        } else {
                            active_style.font_size_pt
                        };
                        let mut st_trk = active_style.clone();
                        st_trk.bold_heading = segments[0].bold;
                        st_trk.italic = segments[0].italic;
                        st_trk.font_size_pt = eff_sz_pt;
                        if let Some(ref fam) = segments[0].font_family {
                            if !fam.is_empty() {
                                st_trk.font_family = fam.clone();
                            }
                        }
                        let eff_fp = FpPt::from_f32(eff_sz_pt);
                        if let Some(mut sl) = shape_single_line_for_style(
                            l_text,
                            *u_start,
                            eff_fp,
                            &st_trk,
                            cfg,
                            &mut cache.word_cache,
                        ) {
                            let track_q26 = ((eff_fp.0 as f32) * line_tracking_em).round() as i32;
                            let mut total_adv = 0i32;
                            let g_count = sl.glyphs.len();
                            for (gi, g) in sl.glyphs.iter_mut().enumerate() {
                                let is_sc = small_caps_lower_u16.contains(&g.cluster_utf16);
                                let scaled_adv = if is_sc {
                                    ((g.x_advance.0 as i64 * 78 + 50) / 100) as i32
                                } else {
                                    g.x_advance.0
                                };
                                let extra = if gi + 1 < g_count { track_q26 } else { 0 };
                                g.x_advance.0 = scaled_adv.saturating_add(extra).max(0);
                                total_adv = total_adv.saturating_add(g.x_advance.0);
                            }
                            sl.total_advance.0 = total_adv;
                            line_bold_eff = st_trk.bold_heading;
                            line_italic_eff = st_trk.italic;
                            line_fam_eff = st_trk.font_family;
                            line_font_fp_eff = eff_fp;
                            line_w_eff = total_adv;
                            Some(sl)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let mut final_shaped = if tracked_shaped.is_some() {
                        tracked_shaped
                    } else if seg_has_rich_override {
                        None
                    } else {
                        shaped_memo.shaped_lines.get(l_idx).cloned().flatten()
                    };
                    if line_align == TextAlignment::Justified && !is_last_line && !ends_forced_break
                    {
                        if let Some(ref mut sl) = final_shaped {
                            if line_avail_w > sl.total_advance.0 {
                                let _ = justify_shaped_line_in_place(
                                    l_text,
                                    *u_start,
                                    sl,
                                    Q26Pt(line_avail_w),
                                    false,
                                );
                                line_w_eff = sl.total_advance.0;
                            }
                        }
                    }
                    attach_line_text_effects(
                        *u_start,
                        &segments,
                        active_style.id,
                        &snap.char_runs,
                        &meta.extra_char_effects,
                        &mut cur_text_effects,
                    );
                    collect_line_rubies(
                        l_text,
                        *u_start,
                        *u_end,
                        x.0,
                        cur_y,
                        line_font_fp_eff,
                        line_bold_eff,
                        &color_hex,
                        &line_fam_eff,
                        &meta.ruby_runs,
                        cfg,
                        &mut cur_rubies,
                    );
                    cur_lines.push(PositionedLine {
                        text: l_text.clone(),
                        utf16_start: *u_start,
                        utf16_end: *u_end,
                        x,
                        y: FpPt(cur_y),
                        baseline_y: FpPt(cur_y + eff_baseline_off),
                        width: FpPt(line_w_eff),
                        target_width: FpPt(line_avail_w),
                        height: FpPt(eff_line_h),
                        font_size: line_font_fp_eff,
                        alignment: line_align,
                        bold: line_bold_eff,
                        italic: line_italic_eff,
                        underline: false,
                        color_hex: color_hex.clone(),
                        font_family: line_fam_eff,
                        tracked_change_bar_hex: if has_tc {
                            Some(meta.tracked_change_color_hex.clone())
                        } else if has_comment {
                            Some("#d97706".to_string())
                        } else if !is_styled_para_callout
                            && !active_style.is_callout
                            && (active_style.border_sides & 4) != 0
                            && !l_text.trim().is_empty()
                        {
                            Some(
                                active_style
                                    .border_color
                                    .map(|c| c.to_css_hex())
                                    .unwrap_or_else(|| "#333333".to_string()),
                            )
                        } else {
                            None
                        },
                        list_marker: if l_idx == 0 {
                            list_marker.clone()
                        } else {
                            None
                        },
                        segments,
                        shaped: final_shaped,
                    });
                }
                cur_hits.push(HitRect {
                    utf16_start: *u_start,
                    utf16_end: *u_end,
                    x,
                    y: FpPt(cur_y),
                    width: FpPt((*l_w).max(FpPt::SCALE * 8)),
                    height: FpPt(eff_line_h),
                });
                for (eq_pos, eq_item, tset, emitted) in &mut para_inline_eqs {
                    if !*emitted && *eq_pos >= *u_start && (*eq_pos < *u_end || is_last_line) {
                        *emitted = true;
                        let mut rem_u16 = eq_pos.saturating_sub(*u_start);
                        let mut prefix_w = 0i32;
                        for c_ch in l_text.chars() {
                            if rem_u16 == 0 {
                                break;
                            }
                            prefix_w += measure_char_q26(c_ch, font_fp, is_bold, cfg);
                            rem_u16 = rem_u16.saturating_sub(c_ch.len_utf16() as u32);
                        }
                        let ex = FpPt(x.0 + prefix_w);
                        let asc_fp = FpPt::from_f32(tset.ascent_pt);
                        let ey = FpPt((cur_y + eff_baseline_off) - asc_fp.0);
                        let esvg = pgx2_equation::render_equation_group_svg(tset, 0.0, 0.0, 96);
                        cur_prims.push(PagePrimitive::EquationBox {
                            equation_id: eq_item.equation_id,
                            x: ex,
                            y: ey,
                            width: FpPt::from_f32(tset.width_pt),
                            ascent: asc_fp,
                            descent: FpPt::from_f32(tset.descent_pt),
                            baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                            display_mode: eq_item.display_mode,
                            svg_group_pt: esvg,
                        });
                    }
                }
                if pages.len() == block_start_page {
                    block_lines_on_start_page += 1;
                    block_x_min = block_x_min.min(x.0);
                    block_x_max = block_x_max.max(x.0 + (*l_w).max(line_avail_w));
                }
                cur_y += eff_line_h;
                if !is_last_line && shaped_memo.between_pt_extra > 0 {
                    cur_y += shaped_memo.between_pt_extra;
                }
                col_max_y = col_max_y.max(cur_y);
                sec_remaining_h = (sec_remaining_h - eff_line_h).max(0);
            }
        } else {
            let tokens = tokenize_line_units(&clean_para, cfg.wrap_mode);
            let mut tok_idx = 0usize;
            let mut char_skip = 0usize;
            let mut dyn_u16 = u16_cursor;
            let mut dyn_line_idx = 0usize;
            let min_wrap_span_w = FpPt::from_f32(14.0).0;
            let min_single_span_w = FpPt::from_f32(42.0).0;
            let mut guard_iters = 0usize;

            while (tok_idx < tokens.len() || dyn_line_idx == 0) && guard_iters < 4096 {
                guard_iters += 1;
                let fn_res = if !fns_attached && !para_fns.is_empty() {
                    measure_footnotes_reserve(
                        &cur_footnotes,
                        &para_fns,
                        base_avail_w,
                        &mut cache.word_cache,
                    )
                } else {
                    measure_footnotes_reserve(
                        &cur_footnotes,
                        &[],
                        base_avail_w,
                        &mut cache.word_cache,
                    )
                };
                let page_lim_y = base_max_y - fn_res;
                let col_lim_y = compute_col_limit(
                    cur_col,
                    sec_remaining_h,
                    sec_band_top_y,
                    page_lim_y,
                    shaped_memo.line_h,
                );

                if cur_y > sec_band_top_y && cur_y + shaped_memo.line_h > col_lim_y {
                    col_max_y = col_max_y.max(cur_y);
                    if cur_col + 1 < n_cols {
                        cur_col += 1;
                        cur_y = sec_band_top_y;
                        if dyn_line_idx == 0 {
                            block_start_col = cur_col;
                            block_top_y = cur_y;
                        }
                    } else {
                        emit_column_rules_if_needed(
                            &mut cur_prims,
                            sections[active_sec_idx].show_column_rule,
                            left_m.0,
                            &cols_geom,
                            sec_band_top_y,
                            col_max_y,
                        );
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_text_effects,
                            &mut cur_rubies,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                            &page_spec,
                        );
                        cur_col = 0;
                        sec_band_top_y = top_m.0;
                        cur_y = top_m.0;
                        col_max_y = top_m.0;
                        if dyn_line_idx == 0 {
                            block_start_page = pages.len();
                            block_start_col = 0;
                            block_line_start = 0;
                            block_top_y = cur_y;
                        } else {
                            block_lines_on_start_page = 0;
                        }
                    }
                    continue;
                }

                let (col_rx, col_w) = cols_geom[cur_col];
                let dyn_first_extra = if dyn_line_idx == 0 {
                    first_line_extra_indent
                } else {
                    0
                };
                let col_text_x = left_m.0 + col_rx + left_indent + dyn_first_extra;
                let col_text_w =
                    (col_w - left_indent - right_indent - callout_pad - dyn_first_extra)
                        .max(FpPt::SCALE * 32);

                let (row_spans, row_span_count, is_unobstructed) = match cur_wrap_grid
                    .resolve_band_spans(
                        col_text_x,
                        col_text_w,
                        cur_y,
                        shaped_memo.line_h,
                        min_wrap_span_w,
                    ) {
                    crate::wrap_bitgrid::BandSpansPlacement::Unobstructed => {
                        let mut s = [(0i32, 0i32); 12];
                        s[0] = (col_text_x, col_text_w);
                        (s, 1usize, true)
                    }
                    crate::wrap_bitgrid::BandSpansPlacement::Spans { spans, count } => {
                        (spans, count, false)
                    }
                    crate::wrap_bitgrid::BandSpansPlacement::BlockedJump { next_y_q26 } => {
                        cur_y = next_y_q26;
                        if dyn_line_idx == 0 {
                            block_top_y = cur_y;
                        }
                        continue;
                    }
                };

                let mut row_line_h = shaped_memo.line_h;
                let mut placed_any_on_row = false;
                let mut finished_para = false;

                for &(band_x, band_w) in &row_spans[..row_span_count] {
                    if tok_idx >= tokens.len() && dyn_line_idx > 0 {
                        finished_para = true;
                        break;
                    }
                    if !clean_para.is_empty() && !is_unobstructed && char_skip == 0 {
                        let mut peek = tok_idx;
                        while peek < tokens.len() && tokens[peek] == " " {
                            peek += 1;
                        }
                        if peek < tokens.len() {
                            let next_w = measure_token_for_style_at_u16(
                                tokens[peek],
                                dyn_u16,
                                active_style,
                                &snap.char_runs,
                                &meta.char_styles,
                                cfg,
                            );
                            if next_w > band_w && (row_span_count > 1 || band_w < min_single_span_w)
                            {
                                continue;
                            }
                        }
                    }

                    let (l_text, u_start, u_end, mut l_w) = if clean_para.is_empty() {
                        tok_idx = tokens.len();
                        (String::new(), u16_cursor, u16_cursor, 0)
                    } else {
                        pack_single_line_for_style(
                            &tokens,
                            &mut tok_idx,
                            &mut char_skip,
                            &mut dyn_u16,
                            band_w,
                            active_style,
                            &snap.char_runs,
                            &meta.char_styles,
                            cfg,
                        )
                    };

                    let is_last_line = tok_idx >= tokens.len() && char_skip == 0;
                    let ends_forced_break =
                        char_skip == 0 && tok_idx > 0 && tokens[tok_idx - 1] == "\u{2028}";
                    let line_align = if active_style.alignment == TextAlignment::Justified
                        && (is_last_line || ends_forced_break)
                    {
                        if ext_para.is_some_and(|e| e.writing_direction_rtl) {
                            TextAlignment::Right
                        } else {
                            TextAlignment::Left
                        }
                    } else {
                        active_style.alignment
                    };
                    let mut dyn_shaped = shape_single_line_for_style(
                        &l_text,
                        u_start,
                        font_fp,
                        active_style,
                        cfg,
                        &mut cache.word_cache,
                    );
                    if let Some(ref mut sh) = dyn_shaped {
                        if line_align == TextAlignment::Justified
                            && !is_last_line
                            && !ends_forced_break
                            && band_w > sh.total_advance.0
                        {
                            let _ = justify_shaped_line_in_place(
                                &l_text,
                                u_start,
                                sh,
                                Q26Pt(band_w),
                                false,
                            );
                        }
                        l_w = sh.total_advance.0;
                    }

                    if !fns_attached && !para_fns.is_empty() {
                        cur_footnotes.append(&mut para_fns);
                        fns_attached = true;
                    }

                    let x = match line_align {
                        TextAlignment::Right => FpPt(band_x + (band_w - l_w).max(0)),
                        TextAlignment::Center => FpPt(band_x + ((band_w - l_w).max(0) / 2)),
                        _ => FpPt(band_x),
                    };

                    let segments = build_inline_segments_from_runs(
                        &l_text,
                        u_start,
                        active_style,
                        &snap.char_runs,
                        &meta.char_styles,
                        &meta.hyperlinks,
                        &meta.comments,
                        cfg.show_comments,
                        &meta.tracked_changes,
                        &meta.tracked_change_color_hex,
                        &footnote_sup_ranges,
                    );
                    attach_line_text_effects(
                        u_start,
                        &segments,
                        active_style.id,
                        &snap.char_runs,
                        &meta.extra_char_effects,
                        &mut cur_text_effects,
                    );
                    collect_line_rubies(
                        &l_text,
                        u_start,
                        u_end,
                        x.0,
                        cur_y,
                        font_fp,
                        is_bold,
                        &color_hex,
                        &active_style.font_family,
                        &meta.ruby_runs,
                        cfg,
                        &mut cur_rubies,
                    );
                    let has_tc = meta
                        .tracked_changes
                        .iter()
                        .any(|t| u_end > t.utf16_start && u_start < t.utf16_end);
                    let has_comment = cfg.show_comments
                        && meta.comments.iter().any(|c| {
                            c.scope == pgx2_model::CommentScope::Body
                                && u_end > c.utf16_start
                                && u_start < c.utf16_end
                        });
                    let seg_has_rich_override = segments.len() > 1
                        || segments.iter().any(|s| {
                            s.strikethrough
                                || s.superscript
                                || s.subscript
                                || s.font_size_override.is_some()
                                || s.bold != is_bold
                                || s.italic != active_style.italic
                        });

                    let mut dyn_line_h = shaped_memo.line_h;
                    let mut dyn_baseline_off = shaped_memo.baseline_off;
                    apply_cjk_fallback_line_metrics(
                        &l_text,
                        font_fp,
                        active_style,
                        ext_para,
                        cfg,
                        &mut dyn_line_h,
                        &mut dyn_baseline_off,
                    );
                    apply_rtl_fallback_line_metrics(
                        &l_text,
                        &segments,
                        font_fp,
                        active_style,
                        ext_para,
                        cfg,
                        &mut dyn_line_h,
                        &mut dyn_baseline_off,
                    );
                    row_line_h = row_line_h.max(dyn_line_h);
                    let has_left_border = !active_style.is_callout
                        && (active_style.border_sides & 4) != 0
                        && !l_text.trim().is_empty();
                    cur_lines.push(PositionedLine {
                        text: l_text,
                        utf16_start: u_start,
                        utf16_end: u_end,
                        x,
                        y: FpPt(cur_y),
                        baseline_y: FpPt(cur_y + dyn_baseline_off),
                        width: FpPt(l_w),
                        target_width: FpPt(band_w),
                        height: FpPt(dyn_line_h),
                        font_size: font_fp,
                        alignment: line_align,
                        bold: is_bold,
                        italic: active_style.italic,
                        underline: false,
                        color_hex: color_hex.clone(),
                        font_family: active_style.font_family.clone(),
                        tracked_change_bar_hex: if has_tc {
                            Some(meta.tracked_change_color_hex.clone())
                        } else if has_comment {
                            Some("#d97706".to_string())
                        } else if has_left_border {
                            Some(
                                active_style
                                    .border_color
                                    .map(|c| c.to_css_hex())
                                    .unwrap_or_else(|| "#333333".to_string()),
                            )
                        } else {
                            None
                        },
                        list_marker: if dyn_line_idx == 0 {
                            list_marker.clone()
                        } else {
                            None
                        },
                        segments,
                        shaped: if seg_has_rich_override {
                            None
                        } else {
                            dyn_shaped
                        },
                    });
                    cur_hits.push(HitRect {
                        utf16_start: u_start,
                        utf16_end: u_end,
                        x,
                        y: FpPt(cur_y),
                        width: FpPt(l_w.max(FpPt::SCALE * 8)),
                        height: FpPt(shaped_memo.line_h),
                    });
                    for (eq_pos, eq_item, tset, emitted) in &mut para_inline_eqs {
                        if !*emitted && *eq_pos >= u_start && (*eq_pos < u_end || is_last_line) {
                            *emitted = true;
                            let Some(last_ln) = cur_lines.last() else {
                                continue;
                            };
                            let line_s = &last_ln.text;
                            let mut rem_u16 = eq_pos.saturating_sub(u_start);
                            let mut prefix_w = 0i32;
                            for c_ch in line_s.chars() {
                                if rem_u16 == 0 {
                                    break;
                                }
                                prefix_w += measure_char_q26(c_ch, font_fp, is_bold, cfg);
                                rem_u16 = rem_u16.saturating_sub(c_ch.len_utf16() as u32);
                            }
                            let ex = FpPt(x.0 + prefix_w);
                            let asc_fp = FpPt::from_f32(tset.ascent_pt);
                            let ey = FpPt((cur_y + dyn_baseline_off) - asc_fp.0);
                            let esvg = pgx2_equation::render_equation_group_svg(tset, 0.0, 0.0, 96);
                            cur_prims.push(PagePrimitive::EquationBox {
                                equation_id: eq_item.equation_id,
                                x: ex,
                                y: ey,
                                width: FpPt::from_f32(tset.width_pt),
                                ascent: asc_fp,
                                descent: FpPt::from_f32(tset.descent_pt),
                                baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                                display_mode: eq_item.display_mode,
                                svg_group_pt: esvg,
                            });
                        }
                    }
                    if pages.len() == block_start_page {
                        block_lines_on_start_page += 1;
                        block_x_min = block_x_min.min(x.0);
                        block_x_max = block_x_max.max(x.0 + l_w.max(band_w));
                    }
                    dyn_line_idx += 1;
                    placed_any_on_row = true;
                    if is_last_line {
                        finished_para = true;
                        break;
                    }
                }

                if !placed_any_on_row {
                    cur_y += shaped_memo.line_h;
                    if dyn_line_idx == 0 {
                        block_top_y = cur_y;
                    }
                    continue;
                }
                cur_y += row_line_h;
                if !finished_para && shaped_memo.between_pt_extra > 0 {
                    cur_y += shaped_memo.between_pt_extra;
                }
                col_max_y = col_max_y.max(cur_y);
                sec_remaining_h = (sec_remaining_h - row_line_h).max(0);
                if finished_para {
                    break;
                }
            }
            let _ = para_est_h;
        }

        if active_style.is_callout {
            cur_y += callout_box_pad_v;
        }
        if !is_styled_para_callout
            && (active_style.border_sides & 2) != 0
            && !clean_para.trim().is_empty()
        {
            let (c_rx, c_w) = cols_geom[cur_col];
            let rule_col = active_style
                .border_color
                .map(|c| c.to_css_hex())
                .unwrap_or_else(|| "#6e6e6e".to_string());
            let rule_thick = FpPt::from_f32(active_style.border_width_pt.max(0.5));
            cur_prims.push(PagePrimitive::HorizontalRule {
                x: FpPt(left_m.0 + c_rx),
                y: FpPt(cur_y.saturating_sub(rule_thick.0 >> 1)),
                width: FpPt(c_w),
                thickness: rule_thick,
                color_hex: rule_col,
            });
        }
        let empty_before_cont_sec = clean_para.is_empty()
            && sections.iter().any(|s| {
                s.start_kind == SectionStartKind::ContinuousSamePage
                    && s.utf16_start == para_u16_end + 1
            });
        let eff_space_after = if empty_before_cont_sec {
            0
        } else {
            space_after
        };
        cur_y = cur_y.saturating_add(eff_space_after);
        col_max_y = col_max_y.max(cur_y);
        sec_remaining_h = sec_remaining_h
            .saturating_sub(eff_space_before.saturating_add(eff_space_after))
            .max(0);
        prev_space_after = eff_space_after;

        if trailing_col_break
            && trailing_page_break_count == 0
            && (!cur_lines.is_empty() || !cur_prims.is_empty())
        {
            col_max_y = col_max_y.max(cur_y);
            if cur_col + 1 < cols_geom.len() {
                cur_col += 1;
                cur_y = sec_band_top_y;
                prev_space_after = 0;
            } else {
                emit_column_rules_if_needed(
                    &mut cur_prims,
                    sections[active_sec_idx].show_column_rule,
                    left_m.0,
                    &cols_geom,
                    sec_band_top_y,
                    col_max_y,
                );
                flush_page(
                    &mut pages,
                    &mut cur_prims,
                    &mut cur_lines,
                    &mut cur_hits,
                    &mut cur_footnotes,
                    &mut cur_text_effects,
                    &mut cur_rubies,
                    &mut cur_wrap_grid,
                    &mut cache.word_cache,
                    &page_spec,
                );
                cur_col = 0;
                sec_band_top_y = top_m.0;
                cur_y = top_m.0;
                col_max_y = top_m.0;
            }
        }

        if trailing_page_break_count > 0 && (!cur_lines.is_empty() || !cur_prims.is_empty()) {
            let max_trailing = if b_idx + 1 < raw_paras.len() {
                trailing_page_break_count.min(64)
            } else {
                1
            };
            for _ in 0..max_trailing {
                if pages.len() >= 4096 {
                    break;
                }
                emit_column_rules_if_needed(
                    &mut cur_prims,
                    sections[active_sec_idx].show_column_rule,
                    left_m.0,
                    &cols_geom,
                    sec_band_top_y,
                    col_max_y,
                );
                flush_page(
                    &mut pages,
                    &mut cur_prims,
                    &mut cur_lines,
                    &mut cur_hits,
                    &mut cur_footnotes,
                    &mut cur_text_effects,
                    &mut cur_rubies,
                    &mut cur_wrap_grid,
                    &mut cache.word_cache,
                    &page_spec,
                );
                cur_col = 0;
                sec_band_top_y = top_m.0;
                cur_y = top_m.0;
                col_max_y = top_m.0;
                prev_space_after = 0;
            }
        }

        let line_cnt_same_page = if pages.len() == block_start_page {
            block_lines_on_start_page
        } else {
            0
        };
        block_metrics.push(BlockLayoutMetric {
            block_index: b_idx,
            utf16_min: u16_cursor,
            utf16_max: para_u16_end,
            page_index: block_start_page,
            section_index: active_sec_idx,
            column_index: block_start_col,
            line_start_idx: block_line_start,
            line_count: line_cnt_same_page,
            x_left: FpPt(block_x_min),
            x_right: FpPt(block_x_max),
            y_top: FpPt(block_top_y),
            y_bottom: FpPt(cur_y),
            fingerprint: fp,
        });
        u16_cursor = para_u16_end + 1;
    }

    if !cur_lines.is_empty() || !cur_prims.is_empty() || pages.is_empty() {
        col_max_y = col_max_y.max(cur_y);
        emit_column_rules_if_needed(
            &mut cur_prims,
            sections[active_sec_idx].show_column_rule,
            left_m.0,
            &cols_geom,
            sec_band_top_y,
            col_max_y,
        );
        flush_page(
            &mut pages,
            &mut cur_prims,
            &mut cur_lines,
            &mut cur_hits,
            &mut cur_footnotes,
            &mut cur_text_effects,
            &mut cur_rubies,
            &mut cur_wrap_grid,
            &mut cache.word_cache,
            &page_spec,
        );
    }

    if !meta.number_attachments.is_empty() {
        let total_pages_str = pages.len().max(1).to_string();
        for page in &mut pages {
            let page_num_str = page.page_number.to_string();
            for ln in &mut page.lines {
                if ln.text.contains('\u{E001}') || ln.text.contains('\u{E002}') {
                    ln.text = ln
                        .text
                        .replace('\u{E001}', &page_num_str)
                        .replace('\u{E002}', &total_pages_str);
                    for seg in &mut ln.segments {
                        if seg.text.contains('\u{E001}') || seg.text.contains('\u{E002}') {
                            seg.text = seg
                                .text
                                .replace('\u{E001}', &page_num_str)
                                .replace('\u{E002}', &total_pages_str);
                        }
                    }
                    ln.shaped = None;
                }
            }
        }
    }

    if !anchored_drawable_para_offsets.is_empty() {
        for p in &mut pages {
            p.drawable_scene = active_drawable_scene.clone();
        }
    }
    let floating_metrics = attach_floating_page_objects(
        &mut pages,
        &meta,
        setup,
        cfg,
        cache,
        &anchored_shape_pages,
        &page_spec,
    );
    let res = enhance_word_processing_scene(
        pages,
        block_metrics,
        floating_metrics,
        snap,
        &sections,
        &meta,
        cfg,
        &mut cache.word_cache,
    );
    cache.doc_meta = Some(meta);
    res
}

/// Computes the effective typographic descender in Q26 points for inline line-box expansion,
/// using canonical family descender metrics when `face` is a cross-platform substitute font.
fn effective_font_descender_q26(
    requested_family: &str,
    face: &FontFace,
    font_size_pt: f32,
    q_size: Q26Pt,
    is_mono: bool,
) -> i32 {
    if let Some(sub) = substitute_font_metrics(requested_family, face, font_size_pt, is_mono) {
        let lower = requested_family.to_ascii_lowercase();
        let desc_x1000 = if lower.is_empty()
            || lower.contains("sfns")
            || lower.contains("sfpro")
            || lower.contains("system")
        {
            if is_mono {
                236
            } else {
                213
            }
        } else if lower.contains("lucida") {
            211
        } else if lower.contains("helveticaneue") || lower.contains("helvetica neue") {
            213
        } else if lower.contains("helvetica") {
            230
        } else if lower.contains("arial") {
            212
        } else if lower.contains("menlo") || lower.contains("monaco") || lower.contains("consolas")
        {
            236
        } else if lower.contains("courier") {
            246
        } else if lower.contains("times") {
            216
        } else if lower.contains("georgia") {
            217
        } else if lower.contains("gothic") || lower.contains("noto") || lower.contains("malgun") {
            300
        } else {
            (sub.line_height_x1000 - sub.asc_ratio_x1000).clamp(150, 260)
        };
        return (((q_size.0 as i64) * (desc_x1000 as i64) + 500) / 1000) as i32;
    }
    face.design_units_to_q26((-(face.typographic_descender() as i32)).max(0), q_size)
        .0
}

#[cfg(test)]
mod adversarial_tracking_tests {
    use super::*;

    #[test]
    fn extreme_tracking_does_not_overflow_i32_advances() {
        let mut doc =
            PagesDocument::new_blank_korean_a4("TRACKED ADVERSARIAL LINE").expect("blank doc");
        let snap = doc.read_body_snapshot().expect("snapshot");
        let mut cache = LayoutMemoCache::default();
        let _ = ensure_doc_metadata(&mut doc, &mut cache).expect("meta");
        if let Some(meta) = cache.doc_meta.as_mut() {
            let style_ids: Vec<ObjectId> = meta.style_map.keys().copied().collect();
            for sid in style_ids {
                meta.extended_char_styles.entry(sid).or_default().tracking = Some(1.0e10_f32);
            }
        }
        let cfg = LayoutConfig::with_system_fonts();
        let scene = paginate_snapshot_cached(&mut doc, &snap, &cfg, &mut cache)
            .expect("paginate with extreme tracking");
        assert!(!scene.pages.is_empty());
        let p0 = &scene.pages[0];
        assert!(!p0.lines.is_empty());
        for ln in &p0.lines {
            if let Some(ref sl) = ln.shaped {
                assert!(sl.total_advance.0 >= 0 && sl.total_advance.0 < i32::MAX);
                for g in &sl.glyphs {
                    assert!(g.x_advance.0 >= 0 && g.x_advance.0 < i32::MAX);
                }
            }
        }
    }
}
