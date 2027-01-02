#![forbid(unsafe_code)]

use crate::{Dpi, FpPt, KoreanWrapMode};
use pgx2_contracts::{PointQ26, Q26Pt};
use pgx2_font::{fallback_glyph_metrics, FontFace, FontRegistry, SubstituteFontMetrics};
use pgx2_shaping::{
    analyze_line_break_opportunities, layout_vertical_paragraph,
    materialize_line_with_soft_hyphens, render_vertical_layout_svg, solve_knuth_plass_breaks,
    solve_knuth_plass_breaks_with_soft_hyphens, BreakKind, CjkLineWrapPolicy, OpenTypeFeatureSet,
    ParagraphDirection, ShapedLine, ShapingWordCache, TextShaper, VerticalLayoutParams,
    WritingMode,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum GlyphRenderMode {
    #[default]
    NativeSvgText,
    VectorOutlinePaths,
}

struct SubstituteAdvanceCtx<'a> {
    face: &'a FontFace,
    registry: Option<&'a FontRegistry>,
    primary_face_id: usize,
    sub: SubstituteFontMetrics,
    q_size: Q26Pt,
}

fn apply_substitute_advances_to_shaped_line(
    text: &str,
    base_u16: u32,
    shaped: &mut ShapedLine,
    ctx: SubstituteAdvanceCtx<'_>,
) {
    let SubstituteAdvanceCtx {
        face,
        registry: registry_opt,
        primary_face_id,
        sub,
        q_size,
    } = ctx;
    let mut u16_to_char: Vec<(u32, char)> = Vec::with_capacity(text.len());
    let mut cur = base_u16;
    for ch in text.chars() {
        u16_to_char.push((cur, ch));
        cur += ch.len_utf16() as u32;
    }
    let mut total = 0i32;
    for g in &mut shaped.glyphs {
        let old_adv = g.x_advance;
        let ch_opt = u16_to_char
            .binary_search_by_key(&g.cluster_utf16, |&(u, _)| u)
            .ok()
            .map(|idx| u16_to_char[idx].1);
        if g.face_id != primary_face_id {
            let fb_face_opt = registry_opt.and_then(|reg| reg.face(g.face_id));
            let is_noto_kr_fb = fb_face_opt.is_some_and(|fb| {
                fb.names.effective_family().contains("Noto Sans KR")
                    || fb.names.postscript_name.contains("NotoSansKR")
            });
            let is_dejavu_fb = fb_face_opt.is_some_and(|fb| {
                fb.names.effective_family().contains("DejaVu")
                    || fb.names.postscript_name.contains("DejaVu")
            });
            let new_adv = if is_noto_kr_fb {
                if let Some(ch) = ch_opt {
                    let code = ch as u32;
                    let target = if code == 0x30FB {
                        Some(((q_size.0 as i64) * 303 + 500) / 1000)
                    } else if (0x3040..=0x30FF).contains(&code)
                        || (0x4E00..=0x9FFF).contains(&code)
                        || (0x3400..=0x4DBF).contains(&code)
                    {
                        Some(((q_size.0 as i64) * 865 + 500) / 1000)
                    } else if (0xAC00..=0xD7A3).contains(&code) {
                        Some(((q_size.0 as i64) * 920 + 500) / 1000)
                    } else {
                        None
                    };
                    if let Some(t) = target {
                        let t_q26 = Q26Pt(t as i32);
                        g.x_offset = Q26Pt(g.x_offset.0 + (t_q26.0 - old_adv.0) / 2);
                        t_q26
                    } else {
                        old_adv
                    }
                } else {
                    old_adv
                }
            } else if is_dejavu_fb && !g.is_mark && old_adv.0 > 0 {
                if let Some(ch) = ch_opt {
                    let code = ch as u32;
                    let scale_pct = if (0x0600..=0x06FF).contains(&code)
                        || (0x0750..=0x077F).contains(&code)
                        || (0x08A0..=0x08FF).contains(&code)
                        || (0xFB50..=0xFDFF).contains(&code)
                        || (0xFE70..=0xFEFF).contains(&code)
                    {
                        Some(68i64)
                    } else if (0x0590..=0x05FF).contains(&code) {
                        Some(76i64)
                    } else {
                        None
                    };
                    if let Some(pct) = scale_pct {
                        let t_q26 = Q26Pt((((old_adv.0 as i64) * pct + 50) / 100).max(1) as i32);
                        g.x_offset = Q26Pt(g.x_offset.0 + (t_q26.0 - old_adv.0) / 2);
                        t_q26
                    } else {
                        old_adv
                    }
                } else {
                    old_adv
                }
            } else {
                old_adv
            };
            g.x_advance = new_adv;
            total += new_adv.0;
            continue;
        }
        let (base_adv, kern_delta) = if g.glyph_id != 0 {
            let unkerned = face.glyph_advance_q26(g.glyph_id, q_size);
            if unkerned.0 > 0 {
                let raw_kern = old_adv.0 - unkerned.0;
                let strong_neg_kern = if q_size.0 >= 15 * 64 && raw_kern < -(q_size.0 / 25) {
                    raw_kern
                } else {
                    0
                };
                (unkerned, strong_neg_kern)
            } else {
                (old_adv, 0)
            }
        } else {
            (old_adv, 0)
        };
        let scaled_base = match ch_opt {
            Some(ch) if g.cluster_utf16_len <= 1 => {
                sub.scale_char_advance_q26(ch, base_adv, q_size)
            }
            _ => sub.scale_advance_q26(base_adv, q_size),
        };
        let delta = sub.outline_x_offset_q26(base_adv, scaled_base);
        g.x_offset = Q26Pt(g.x_offset.0 + delta);
        let new_adv = Q26Pt((scaled_base.0 + kern_delta).max(0));
        g.x_advance = new_adv;
        total += new_adv.0;
    }
    shaped.total_advance = Q26Pt(total);
}

#[allow(clippy::too_many_arguments)]
pub fn shape_and_wrap_paragraph_opentype(
    display_text: &str,
    para_u16_base: u32,
    avail_width_q26: i32,
    font_size: FpPt,
    bold: bool,
    wrap_mode: KoreanWrapMode,
    use_knuth_plass: bool,
    face: &FontFace,
    registry_opt: Option<&FontRegistry>,
    primary_face_id: usize,
    features: &OpenTypeFeatureSet,
    word_cache: &mut ShapingWordCache,
) -> Vec<(String, u32, u32, i32, Option<ShapedLine>)> {
    shape_and_wrap_paragraph_opentype_calibrated(
        display_text,
        para_u16_base,
        avail_width_q26,
        font_size,
        bold,
        wrap_mode,
        use_knuth_plass,
        face,
        registry_opt,
        primary_face_id,
        features,
        word_cache,
        None,
        ParagraphDirection::Auto,
    )
}

/// Applies AAT `trak` table optical tracking (when present and `substitute` is inactive) plus
/// explicit character tracking in Q26 points to each non-mark glyph advance on a shaped line.
pub(crate) fn apply_tracking_to_shaped_line(
    shaped: &mut ShapedLine,
    face: &FontFace,
    q_size: Q26Pt,
    explicit_tracking_q26: i32,
    apply_font_trak: bool,
) {
    let trak_q26 = if apply_font_trak {
        face.trak
            .as_ref()
            .map(|t| {
                let u = t.tracking_units_for_size(q_size, 0) as i32;
                if u != 0 {
                    face.design_units_to_q26(u, q_size).0
                } else {
                    0
                }
            })
            .unwrap_or(0)
    } else {
        0
    };
    let delta_q26 = explicit_tracking_q26.saturating_add(trak_q26);
    if delta_q26 == 0 || shaped.glyphs.is_empty() {
        return;
    }
    let last_non_mark = shaped.glyphs.iter().rposition(|g| !g.is_mark);
    let mut total = 0i32;
    for (idx, g) in shaped.glyphs.iter_mut().enumerate() {
        if !g.is_mark && Some(idx) != last_non_mark {
            g.x_advance = Q26Pt(g.x_advance.0.saturating_add(delta_q26).max(0));
        }
        total = total.saturating_add(g.x_advance.0);
    }
    shaped.total_advance = Q26Pt(total);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_and_wrap_paragraph_opentype_calibrated(
    display_text: &str,
    para_u16_base: u32,
    avail_width_q26: i32,
    font_size: FpPt,
    bold: bool,
    wrap_mode: KoreanWrapMode,
    use_knuth_plass: bool,
    face: &FontFace,
    registry_opt: Option<&FontRegistry>,
    primary_face_id: usize,
    features: &OpenTypeFeatureSet,
    word_cache: &mut ShapingWordCache,
    substitute: Option<SubstituteFontMetrics>,
    para_dir: ParagraphDirection,
) -> Vec<(String, u32, u32, i32, Option<ShapedLine>)> {
    shape_and_wrap_paragraph_opentype_calibrated_ext(
        display_text,
        para_u16_base,
        avail_width_q26,
        avail_width_q26,
        font_size,
        bold,
        wrap_mode,
        use_knuth_plass,
        face,
        registry_opt,
        primary_face_id,
        features,
        word_cache,
        substitute,
        para_dir,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_and_wrap_paragraph_opentype_calibrated_ext(
    display_text: &str,
    para_u16_base: u32,
    first_line_avail_w_q26: i32,
    avail_width_q26: i32,
    font_size: FpPt,
    bold: bool,
    wrap_mode: KoreanWrapMode,
    use_knuth_plass: bool,
    face: &FontFace,
    registry_opt: Option<&FontRegistry>,
    primary_face_id: usize,
    features: &OpenTypeFeatureSet,
    word_cache: &mut ShapingWordCache,
    substitute: Option<SubstituteFontMetrics>,
    para_dir: ParagraphDirection,
    explicit_tracking_q26: i32,
) -> Vec<(String, u32, u32, i32, Option<ShapedLine>)> {
    let q_size = Q26Pt(font_size.0);
    if display_text.is_empty() {
        let _ = bold;
        return vec![(String::new(), para_u16_base, para_u16_base, 0, None)];
    }

    let policy = match wrap_mode {
        KoreanWrapMode::KeepAllWordBoundary => CjkLineWrapPolicy::KoreanKeepAllWord,
        KoreanWrapMode::CjkCharacterBoundary => CjkLineWrapPolicy::CjkStrictKinsoku,
    };
    let chars: Vec<char> = display_text.chars().collect();
    let opportunities = analyze_line_break_opportunities(display_text, policy);
    let has_soft_hyphen = display_text.contains('\u{00AD}');

    let mut char_u16_starts = Vec::with_capacity(chars.len() + 1);
    let mut char_byte_starts = Vec::with_capacity(chars.len() + 1);
    let mut cur_u16 = para_u16_base;
    for (b_off, ch) in display_text.char_indices() {
        char_byte_starts.push(b_off);
        char_u16_starts.push(cur_u16);
        cur_u16 += ch.len_utf16() as u32;
    }
    char_byte_starts.push(display_text.len());
    char_u16_starts.push(cur_u16);

    let sub_features;
    let eff_features: &OpenTypeFeatureSet = if substitute.is_some() {
        let mut f = features.clone();
        f.mask_u64 &= !((1u64 << OpenTypeFeatureSet::BIT_LIGA)
            | (1u64 << OpenTypeFeatureSet::BIT_CLIG)
            | (1u64 << OpenTypeFeatureSet::BIT_DLIG));
        sub_features = f;
        &sub_features
    } else {
        features
    };

    let mut full_shaped = if let Some(reg) = registry_opt {
        TextShaper::shape_line_with_registry(
            display_text,
            para_u16_base,
            reg,
            primary_face_id,
            q_size,
            eff_features,
            para_dir,
            word_cache,
        )
        .unwrap_or_else(|| {
            TextShaper::shape_line_single_face(
                display_text,
                para_u16_base,
                face,
                q_size,
                eff_features,
                para_dir,
                word_cache,
            )
        })
    } else {
        TextShaper::shape_line_single_face(
            display_text,
            para_u16_base,
            face,
            q_size,
            eff_features,
            para_dir,
            word_cache,
        )
    };
    if let Some(sub) = substitute {
        apply_substitute_advances_to_shaped_line(
            display_text,
            para_u16_base,
            &mut full_shaped,
            SubstituteAdvanceCtx {
                face,
                registry: registry_opt,
                primary_face_id,
                sub,
                q_size,
            },
        );
    }
    apply_tracking_to_shaped_line(
        &mut full_shaped,
        face,
        q_size,
        explicit_tracking_q26,
        substitute.is_none(),
    );

    let has_soft_break = display_text.contains('\u{2028}');
    if full_shaped.total_advance.0 <= first_line_avail_w_q26 && !has_soft_break {
        let out_txt = if has_soft_hyphen {
            materialize_line_with_soft_hyphens(
                &chars,
                pgx2_shaping::SoftHyphenBreakSegment {
                    start_idx: 0,
                    end_idx: chars.len(),
                    width_q26: full_shaped.total_advance.0,
                    emits_hyphen: false,
                },
            )
        } else {
            display_text.to_string()
        };
        return vec![(
            out_txt,
            para_u16_base,
            cur_u16,
            full_shaped.total_advance.0,
            Some(full_shaped),
        )];
    }

    let mut per_char_adv = vec![0i32; chars.len()];
    for g in &full_shaped.glyphs {
        if let Ok(c_idx) = char_u16_starts[..chars.len()].binary_search(&g.cluster_utf16) {
            let span_chars = count_chars_in_u16_span(&chars[c_idx..], g.cluster_utf16_len).max(1);
            let share = g.x_advance.0 / (span_chars as i32);
            let rem = g.x_advance.0 % (span_chars as i32);
            for k in 0..span_chars {
                if c_idx + k < per_char_adv.len() {
                    per_char_adv[c_idx + k] += share + if k == 0 { rem } else { 0 };
                }
            }
        }
    }
    for (i, &ch) in chars.iter().enumerate() {
        if per_char_adv[i] == 0 && !is_zero_width_char(ch) {
            let gid = face.glyph_id(ch);
            if gid != 0 {
                per_char_adv[i] = face.glyph_advance_q26(gid, q_size).0;
            } else {
                let fb = fallback_glyph_metrics(ch);
                per_char_adv[i] = if fb.is_fullwidth {
                    fb.advance_q26(q_size).0
                } else {
                    face.char_advance_q26(ch, q_size).0
                };
            }
        }
    }

    let hyphen_w_q26 = if has_soft_hyphen {
        let gid = face.glyph_id('-');
        if gid != 0 {
            face.glyph_advance_q26(gid, q_size).0.max(1)
        } else {
            (q_size.0 / 3).max(1)
        }
    } else {
        0
    };

    let uniform_width = first_line_avail_w_q26 == avail_width_q26;
    let line_specs: Vec<(usize, usize, bool)> =
        if use_knuth_plass && uniform_width && !has_soft_break {
            let is_sp: Vec<bool> = chars.iter().map(|&c| c == ' ').collect();
            if has_soft_hyphen {
                solve_knuth_plass_breaks_with_soft_hyphens(
                    &chars,
                    &per_char_adv,
                    &is_sp,
                    &opportunities,
                    avail_width_q26,
                    hyphen_w_q26,
                )
                .into_iter()
                .map(|seg| (seg.start_idx, seg.end_idx, seg.emits_hyphen))
                .collect()
            } else {
                solve_knuth_plass_breaks(&per_char_adv, &is_sp, &opportunities, avail_width_q26)
                    .into_iter()
                    .map(|seg| (seg.start_idx, seg.end_idx, false))
                    .collect()
            }
        } else {
            greedy_break_from_opportunities_ext(
                &chars,
                &per_char_adv,
                &opportunities,
                first_line_avail_w_q26,
                avail_width_q26,
                hyphen_w_q26,
            )
        };

    let mut lines = Vec::with_capacity(line_specs.len().max(1));
    for (c_start, c_end, broke_at_shy) in line_specs {
        let mut trim_end = c_end;
        while trim_end > c_start
            && (chars[trim_end - 1] == ' ' || chars[trim_end - 1] == '\u{2028}')
        {
            trim_end -= 1;
        }
        let sub_owned: String;
        let sub_str: &str = if has_soft_hyphen {
            sub_owned = materialize_line_with_soft_hyphens(
                &chars,
                pgx2_shaping::SoftHyphenBreakSegment {
                    start_idx: c_start,
                    end_idx: trim_end,
                    width_q26: 0,
                    emits_hyphen: broke_at_shy,
                },
            );
            sub_owned.as_str()
        } else {
            let b0 = char_byte_starts[c_start];
            let b1 = char_byte_starts[trim_end];
            &display_text[b0..b1]
        };
        let u0 = char_u16_starts[c_start];
        let u1 = char_u16_starts[c_end];

        let mut shaped_line = if let Some(reg) = registry_opt {
            TextShaper::shape_line_with_registry(
                sub_str,
                u0,
                reg,
                primary_face_id,
                q_size,
                eff_features,
                para_dir,
                word_cache,
            )
            .unwrap_or_else(|| {
                TextShaper::shape_line_single_face(
                    sub_str,
                    u0,
                    face,
                    q_size,
                    eff_features,
                    para_dir,
                    word_cache,
                )
            })
        } else {
            TextShaper::shape_line_single_face(
                sub_str,
                u0,
                face,
                q_size,
                eff_features,
                para_dir,
                word_cache,
            )
        };
        if let Some(sub) = substitute {
            apply_substitute_advances_to_shaped_line(
                sub_str,
                u0,
                &mut shaped_line,
                SubstituteAdvanceCtx {
                    face,
                    registry: registry_opt,
                    primary_face_id,
                    sub,
                    q_size,
                },
            );
        }
        apply_tracking_to_shaped_line(
            &mut shaped_line,
            face,
            q_size,
            explicit_tracking_q26,
            substitute.is_none(),
        );
        let w = shaped_line.total_advance.0;
        lines.push((sub_str.to_string(), u0, u1, w, Some(shaped_line)));
    }

    if lines.is_empty() {
        lines.push((String::new(), para_u16_base, para_u16_base, 0, None));
    }
    lines
}

fn count_chars_in_u16_span(slice: &[char], target_u16_len: u16) -> usize {
    let mut acc = 0u16;
    let mut cnt = 0usize;
    for &c in slice {
        let w = c.len_utf16() as u16;
        if acc + w > target_u16_len && cnt > 0 {
            break;
        }
        acc += w;
        cnt += 1;
        if acc >= target_u16_len {
            break;
        }
    }
    cnt
}

#[inline]
const fn is_zero_width_char(ch: char) -> bool {
    let u = ch as u32;
    u == 0x00AD
        || (u >= 0x0300 && u <= 0x036F)
        || (u >= 0x200B && u <= 0x200F)
        || u == 0x2028
        || u == 0xFEFF
}

#[allow(dead_code)]
pub(crate) fn greedy_break_from_opportunities(
    chars: &[char],
    advs: &[i32],
    opps: &[BreakKind],
    avail_w: i32,
) -> Vec<(usize, usize)> {
    greedy_break_from_opportunities_ext(chars, advs, opps, avail_w, avail_w, 0)
        .into_iter()
        .map(|(s, e, _)| (s, e))
        .collect()
}

/// Greedy UAX#14 line wrapper supporting distinct first-line width (hanging/first-line indents)
/// and `U+00AD` soft-hyphen breaking (emitting a trailing hyphen only at broken soft hyphens).
pub(crate) fn greedy_break_from_opportunities_ext(
    chars: &[char],
    advs: &[i32],
    opps: &[BreakKind],
    first_line_avail_w: i32,
    subsequent_avail_w: i32,
    hyphen_w: i32,
) -> Vec<(usize, usize, bool)> {
    let n = chars.len();
    let mut out = Vec::new();
    let mut line_start = 0usize;

    while line_start < n {
        while line_start < n && chars[line_start] == ' ' {
            line_start += 1;
        }
        if line_start >= n {
            break;
        }
        let line_avail_w = if out.is_empty() {
            first_line_avail_w
        } else {
            subsequent_avail_w
        };
        let mut cur_w = 0i32;
        let mut last_allowed: Option<(usize, bool)> = None;
        let mut idx = line_start;
        let mut broke = false;

        while idx < n {
            if chars[idx] == '\u{2028}' {
                out.push((line_start, idx + 1, false));
                line_start = idx + 1;
                broke = true;
                break;
            }
            let cw = advs[idx];
            if idx > line_start && cur_w + cw > line_avail_w && chars[idx] != ' ' {
                let (split_at, shy) = last_allowed.unwrap_or((idx, false));
                out.push((line_start, split_at, shy));
                line_start = split_at;
                broke = true;
                break;
            }
            cur_w += cw;
            let op = opps.get(idx).copied().unwrap_or(BreakKind::Allowed);
            if op == BreakKind::Mandatory {
                out.push((line_start, idx + 1, false));
                line_start = idx + 1;
                broke = true;
                break;
            }
            if op == BreakKind::Allowed {
                if chars[idx] == '\u{00AD}' {
                    if cur_w + hyphen_w <= line_avail_w {
                        last_allowed = Some((idx + 1, true));
                    }
                } else {
                    last_allowed = Some((idx + 1, false));
                }
            }
            idx += 1;
        }

        if !broke {
            out.push((line_start, n, false));
            break;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn emit_shaped_line_vector_svg(
    shaped: &ShapedLine,
    face: &FontFace,
    registry_opt: Option<&FontRegistry>,
    font_size: FpPt,
    x: FpPt,
    baseline_y: FpPt,
    dpi: Dpi,
    ox: i32,
    oy: i32,
    fill_hex: &str,
) -> String {
    let ppi = dpi.ppi();
    let ppi_u32 = ppi.max(1) as u32;
    let origin = PointQ26::new(
        Q26Pt(x.0 + ((ox * 72 * 64) / ppi)),
        Q26Pt(baseline_y.0 + ((oy * 72 * 64) / ppi)),
    );
    let q_size = Q26Pt(font_size.0);

    let mut out = String::with_capacity(shaped.glyphs.len() * 64);
    let mut pen_x = origin.x.0;
    let mut pen_y = origin.y.0;

    for g in &shaped.glyphs {
        let active_face = registry_opt.and_then(|r| r.face(g.face_id)).unwrap_or(face);
        let gx = Q26Pt(pen_x + g.x_offset.0);
        let gy = Q26Pt(pen_y - g.y_offset.0);
        if let Ok(Some(color_layers)) = active_face.extract_colored_outline_layers(
            g.glyph_id,
            0,
            [31, 35, 40, 255],
            q_size,
            PointQ26::new(gx, gy),
        ) {
            for layer in &color_layers {
                let el = layer.to_svg_path_element(ppi_u32);
                if !el.is_empty() {
                    out.push_str("  ");
                    out.push_str(&el);
                    out.push('\n');
                }
            }
        } else if let Ok(outline) =
            active_face.extract_scaled_outline(g.glyph_id, q_size, PointQ26::new(gx, gy), false)
        {
            let d = outline.to_svg_path_d(ppi_u32);
            if !d.is_empty() {
                out.push_str(&format!("  <path d=\"{}\" fill=\"{}\"/>\n", d, fill_hex));
            }
        }
        pen_x += g.x_advance.0;
        pen_y -= g.y_advance.0;
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn render_vertical_body_page_svg_fragment(
    text: &str,
    face: &FontFace,
    font_size: FpPt,
    page_width: FpPt,
    page_height: FpPt,
    left_margin: FpPt,
    right_margin: FpPt,
    top_margin: FpPt,
    bottom_margin: FpPt,
    mode: WritingMode,
    dpi: Dpi,
    ox: i32,
    oy: i32,
    render_mode: GlyphRenderMode,
) -> String {
    let ppi = dpi.ppi();
    let ppi_u32 = ppi.max(1) as u32;
    let dx_q26 = (ox * 72 * 64) / ppi;
    let dy_q26 = (oy * 72 * 64) / ppi;
    let q_size = Q26Pt(font_size.0);
    let col_w = Q26Pt((q_size.0 * 15) / 10);
    let col_gap = Q26Pt((q_size.0 * 7) / 10);
    let start_x = if mode == WritingMode::VerticalRl {
        Q26Pt(dx_q26 + page_width.0 - right_margin.0 - (col_w.0 / 2))
    } else {
        Q26Pt(dx_q26 + left_margin.0 + (col_w.0 / 2))
    };
    let max_h = Q26Pt((page_height.0 - top_margin.0 - bottom_margin.0).max(q_size.0 * 4));
    let vres = layout_vertical_paragraph(
        text,
        0,
        face,
        None,
        &VerticalLayoutParams {
            mode,
            font_size: q_size,
            start_x,
            top_y: Q26Pt(dy_q26 + top_margin.0),
            max_column_height: max_h,
            column_width: col_w,
            column_gap: col_gap,
            enable_tate_chu_yoko_2digit: true,
        },
    );
    render_vertical_layout_svg(
        &vres,
        face,
        q_size,
        ppi_u32,
        render_mode == GlyphRenderMode::VectorOutlinePaths,
    )
}
