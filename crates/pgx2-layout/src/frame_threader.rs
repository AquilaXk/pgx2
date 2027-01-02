#![forbid(unsafe_code)]

use crate::shaping_wrap::{compute_line_metrics, measure_char_q26};
use crate::wrap_bitgrid::{BandPlacement, FloatingWrapBitGrid};
use crate::{FpPt, HitRect, InlineSegment, KoreanWrapMode, LayoutConfig, PositionedLine};
use pgx2_contracts::{BudgetViolation, Q26Pt, SecurityBudget};
use pgx2_model::{
    LinkedTextThreadGraph, TextAlignment, ThreadColorTag, ThreadInlineLink,
    ThreadStoryParagraphView, VerticalTextAlign,
};
use pgx2_shaping::{
    justify_shaped_line_in_place, ParagraphDirection, ShapingWordCache, TextShaper,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LinkedFrameCapacityMask64 {
    pub occupied_mask: u64,
    pub saturated_mask: u64,
    pub total_frames_tracked: u32,
    pub overflowed: bool,
}

impl LinkedFrameCapacityMask64 {
    #[inline]
    pub fn record_frame(&mut self, order_idx: usize, has_lines: bool, is_saturated: bool) {
        self.total_frames_tracked = self.total_frames_tracked.max((order_idx + 1) as u32);
        if order_idx < 64 {
            let bit = 1u64 << order_idx;
            if has_lines {
                self.occupied_mask |= bit;
            }
            if is_saturated {
                self.saturated_mask |= bit;
            }
        }
    }

    #[inline]
    pub const fn occupied_frame_count(self) -> u32 {
        self.occupied_mask.count_ones()
    }

    #[inline]
    pub const fn saturated_frame_count(self) -> u32 {
        self.saturated_mask.count_ones()
    }

    #[inline]
    pub const fn first_unsaturated_frame(self) -> Option<usize> {
        let limit = if self.total_frames_tracked > 64 {
            64
        } else {
            self.total_frames_tracked
        };
        if limit == 0 {
            return None;
        }
        let idx = (!self.saturated_mask).trailing_zeros();
        if idx < limit {
            Some(idx as usize)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaidOutLinkedFrame {
    pub frame_id: ObjectId,
    pub thread_id: u32,
    pub order_in_thread: u32,
    pub page_index: usize,
    pub color_tag: ThreadColorTag,
    pub badge_hex: String,
    pub x: FpPt,
    pub y: FpPt,
    pub width: FpPt,
    pub height: FpPt,
    pub corner_radius: FpPt,
    pub fill_hex: Option<String>,
    pub stroke_hex: Option<String>,
    pub stroke_width: FpPt,
    pub column_rules: Vec<(FpPt, FpPt, FpPt)>,
    pub lines: Vec<PositionedLine>,
    pub line_hits: Vec<HitRect>,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub is_overflowing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedThreadHitResult {
    pub thread_id: u32,
    pub frame_id: ObjectId,
    pub order_in_thread: u32,
    pub page_index: usize,
    pub utf16_offset: u32,
    pub hyperlink_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadCaretLocation {
    pub thread_id: u32,
    pub frame_id: ObjectId,
    pub page_index: usize,
    pub x: FpPt,
    pub y_top: FpPt,
    pub height: FpPt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadLayoutSummary {
    pub thread_id: u32,
    pub color_tag: ThreadColorTag,
    pub total_frames: usize,
    pub occupied_frames: usize,
    pub total_lines: usize,
    pub consumed_utf16: u32,
    pub total_utf16: u32,
    pub is_overflowing: bool,
    pub capacity_mask: LinkedFrameCapacityMask64,
    pub heading_page_locations: Vec<(usize, u32, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct LinkedThreadLayoutResult {
    pub frames: Vec<LaidOutLinkedFrame>,
    pub summaries: BTreeMap<u32, ThreadLayoutSummary>,
}

impl LinkedThreadLayoutResult {
    pub fn frames_on_page(&self, page_index: usize) -> Vec<&LaidOutLinkedFrame> {
        self.frames
            .iter()
            .filter(|f| f.page_index == page_index)
            .collect()
    }

    pub fn hit_test_point(
        &self,
        graph: &LinkedTextThreadGraph,
        page_index: usize,
        x: FpPt,
        y: FpPt,
    ) -> Option<LinkedThreadHitResult> {
        for frame in self
            .frames
            .iter()
            .rev()
            .filter(|f| f.page_index == page_index)
        {
            if x.0 < frame.x.0
                || x.0 > frame.x.0 + frame.width.0
                || y.0 < frame.y.0
                || y.0 > frame.y.0 + frame.height.0
            {
                continue;
            }
            let mut resolved_u16 = frame.utf16_start;
            for (idx, hr) in frame.line_hits.iter().enumerate() {
                if x.0 >= hr.x.0
                    && x.0 <= hr.x.0 + hr.width.0
                    && y.0 >= hr.y.0
                    && y.0 <= hr.y.0 + hr.height.0
                {
                    if let Some(sh) = frame.lines.get(idx).and_then(|l| l.shaped.as_ref()) {
                        resolved_u16 = sh.hit_test_utf16_at_x(Q26Pt(x.0 - hr.x.0));
                    } else if hr.width.0 > 0 && hr.utf16_end > hr.utf16_start {
                        let span = (hr.utf16_end - hr.utf16_start) as i64;
                        let rel = (x.0 - hr.x.0).clamp(0, hr.width.0) as i64;
                        let step = ((rel * span + (hr.width.0 as i64 / 2)) / (hr.width.0 as i64))
                            .clamp(0, span) as u32;
                        resolved_u16 = hr.utf16_start + step;
                    } else {
                        resolved_u16 = hr.utf16_start;
                    }
                    break;
                }
            }
            let hyperlink_url = graph.stories.get(&frame.thread_id).and_then(|st| {
                st.hyperlinks
                    .iter()
                    .find(|l| resolved_u16 >= l.utf16_start && resolved_u16 < l.utf16_end)
                    .map(|l| l.url.clone())
            });
            return Some(LinkedThreadHitResult {
                thread_id: frame.thread_id,
                frame_id: frame.frame_id,
                order_in_thread: frame.order_in_thread,
                page_index,
                utf16_offset: resolved_u16,
                hyperlink_url,
            });
        }
        None
    }

    pub fn caret_for_utf16(
        &self,
        thread_id: u32,
        utf16_offset: u32,
    ) -> Option<ThreadCaretLocation> {
        let mut thread_frames: Vec<&LaidOutLinkedFrame> = self
            .frames
            .iter()
            .filter(|f| f.thread_id == thread_id)
            .collect();
        thread_frames.sort_by_key(|f| f.order_in_thread);

        for frame in &thread_frames {
            for (idx, hr) in frame.line_hits.iter().enumerate() {
                let owns_half_open = utf16_offset >= hr.utf16_start
                    && (utf16_offset < hr.utf16_end || hr.utf16_start == hr.utf16_end);
                if owns_half_open {
                    let span = (hr.utf16_end - hr.utf16_start).max(1);
                    let frac_x = if utf16_offset == hr.utf16_start {
                        0
                    } else {
                        let w = frame
                            .lines
                            .get(idx)
                            .map(|l| l.width.0)
                            .unwrap_or(hr.width.0);
                        (((utf16_offset - hr.utf16_start) as i64 * (w as i64)) / (span as i64))
                            as i32
                    };
                    return Some(ThreadCaretLocation {
                        thread_id,
                        frame_id: frame.frame_id,
                        page_index: frame.page_index,
                        x: FpPt(hr.x.0 + frac_x),
                        y_top: hr.y,
                        height: hr.height,
                    });
                }
            }
        }

        for frame in thread_frames.iter().rev() {
            for (idx, hr) in frame.line_hits.iter().enumerate().rev() {
                if utf16_offset == hr.utf16_end {
                    let w = frame
                        .lines
                        .get(idx)
                        .map(|l| l.width.0)
                        .unwrap_or(hr.width.0);
                    return Some(ThreadCaretLocation {
                        thread_id,
                        frame_id: frame.frame_id,
                        page_index: frame.page_index,
                        x: FpPt(hr.x.0 + w),
                        y_top: hr.y,
                        height: hr.height,
                    });
                }
            }
        }

        let first = thread_frames.first()?;
        Some(ThreadCaretLocation {
            thread_id,
            frame_id: first.frame_id,
            page_index: first.page_index,
            x: first.x,
            y_top: first.y,
            height: FpPt::from_f32(14.0),
        })
    }
}

struct SubColumnCursor {
    frame_vec_idx: usize,
    page_index: usize,
    x0: i32,
    width: i32,
    y0: i32,
    y_max: i32,
}

#[inline]
fn is_kinsoku_start_prohibited(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']' | '}' | '”' | '’' | '〉' | '》' | '」' | '』'
    )
}

#[inline]
fn measure_glyph_q26(ch: char, font_fp: FpPt, bold: bool, cfg: &LayoutConfig) -> i32 {
    measure_char_q26(ch, font_fp, bold, cfg)
}

fn is_cjk_or_fullwidth_thread(ch: char) -> bool {
    let u = ch as u32;
    (0xAC00..=0xD7A3).contains(&u)
        || (0x1100..=0x11FF).contains(&u)
        || (0x3130..=0x318F).contains(&u)
        || (0x3040..=0x30FF).contains(&u)
        || (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || u >= 0x1F300
}

fn tokenize_story_paragraph(text: &str, mode: KoreanWrapMode) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let start = chars[i].0;
        let ch = chars[i].1;
        if ch == ' ' || ch == '\u{2028}' {
            i += 1;
            let end = chars.get(i).map(|x| x.0).unwrap_or(text.len());
            out.push(&text[start..end]);
            continue;
        }
        match mode {
            KoreanWrapMode::KeepAllWordBoundary => {
                i += 1;
                while i < chars.len() && chars[i].1 != ' ' && chars[i].1 != '\u{2028}' {
                    i += 1;
                }
                let end = chars.get(i).map(|x| x.0).unwrap_or(text.len());
                out.push(&text[start..end]);
            }
            KoreanWrapMode::CjkCharacterBoundary => {
                if is_cjk_or_fullwidth_thread(ch) {
                    i += 1;
                    while i < chars.len() && is_kinsoku_start_prohibited(chars[i].1) {
                        i += 1;
                    }
                } else {
                    i += 1;
                    while i < chars.len()
                        && chars[i].1 != ' '
                        && chars[i].1 != '\u{2028}'
                        && !is_cjk_or_fullwidth_thread(chars[i].1)
                    {
                        i += 1;
                    }
                }
                let end = chars.get(i).map(|x| x.0).unwrap_or(text.len());
                out.push(&text[start..end]);
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn pack_one_thread_line(
    tokens: &[&str],
    tok_idx: &mut usize,
    char_skip: &mut usize,
    cur_u16: &mut u32,
    avail_w: i32,
    font_fp: FpPt,
    bold: bool,
    cfg: &LayoutConfig,
) -> (String, u32, u32, i32) {
    while *tok_idx < tokens.len() && *char_skip == 0 && tokens[*tok_idx] == " " {
        *cur_u16 += tokens[*tok_idx].encode_utf16().count() as u32;
        *tok_idx += 1;
    }
    if *tok_idx >= tokens.len() {
        return (String::new(), *cur_u16, *cur_u16, 0);
    }

    let line_u16_start = *cur_u16;
    let mut s = String::new();
    let mut u16_len = 0u32;
    let mut w = 0i32;

    while *tok_idx < tokens.len() {
        let tok = tokens[*tok_idx];
        if *char_skip > 0 {
            let chars: Vec<char> = tok.chars().collect();
            while *char_skip < chars.len() {
                let ch = chars[*char_skip];
                let cw = measure_glyph_q26(ch, font_fp, bold, cfg);
                let cu = ch.len_utf16() as u32;
                if !s.is_empty() && w + cw > avail_w && !is_kinsoku_start_prohibited(ch) {
                    *cur_u16 += u16_len;
                    return (s, line_u16_start, line_u16_start + u16_len, w);
                }
                s.push(ch);
                u16_len += cu;
                w += cw;
                *char_skip += 1;
            }
            *char_skip = 0;
            *tok_idx += 1;
            continue;
        }

        let tok_w: i32 = tok
            .chars()
            .map(|c| measure_glyph_q26(c, font_fp, bold, cfg))
            .sum();
        let tok_u16 = tok.encode_utf16().count() as u32;

        if !s.is_empty() && w + tok_w > avail_w && tok != " " {
            break;
        }
        if s.is_empty() && tok_w > avail_w {
            let chars: Vec<char> = tok.chars().collect();
            let mut ci = 0usize;
            while ci < chars.len() {
                let ch = chars[ci];
                let cw = measure_glyph_q26(ch, font_fp, bold, cfg);
                let cu = ch.len_utf16() as u32;
                if !s.is_empty() && w + cw > avail_w && !is_kinsoku_start_prohibited(ch) {
                    *char_skip = ci;
                    *cur_u16 += u16_len;
                    return (s, line_u16_start, line_u16_start + u16_len, w);
                }
                s.push(ch);
                u16_len += cu;
                w += cw;
                ci += 1;
            }
            *tok_idx += 1;
            break;
        }

        s.push_str(tok);
        u16_len += tok_u16;
        w += tok_w;
        *tok_idx += 1;
    }

    let trimmed = s.trim_end_matches(' ').to_string();
    let trimmed_w: i32 = trimmed
        .chars()
        .map(|c| measure_glyph_q26(c, font_fp, bold, cfg))
        .sum();
    *cur_u16 += u16_len;
    (trimmed, line_u16_start, line_u16_start + u16_len, trimmed_w)
}

fn build_thread_line_segments(
    line_text: &str,
    u_start: u32,
    bold: bool,
    italic: bool,
    base_hex: &str,
    links: &[ThreadInlineLink],
) -> Vec<InlineSegment> {
    if links.is_empty() {
        return vec![InlineSegment::plain(
            line_text.to_string(),
            bold,
            italic,
            false,
            base_hex.to_string(),
        )];
    }
    let mut out: Vec<InlineSegment> = Vec::new();
    let mut u_cur = u_start;
    for ch in line_text.chars() {
        let in_link = links
            .iter()
            .any(|l| u_cur >= l.utf16_start && u_cur < l.utf16_end);
        let col = if in_link { "#0969da" } else { base_hex };
        if let Some(last) = out.last_mut() {
            if last.underline == in_link && last.color_hex == col {
                last.text.push(ch);
            } else {
                out.push(InlineSegment::plain(
                    ch.to_string(),
                    bold,
                    italic,
                    in_link,
                    col.to_string(),
                ));
            }
        } else {
            out.push(InlineSegment::plain(
                ch.to_string(),
                bold,
                italic,
                in_link,
                col.to_string(),
            ));
        }
        u_cur += ch.len_utf16() as u32;
    }
    out
}

pub struct LinkedThreadFlowEngine;

impl LinkedThreadFlowEngine {
    pub fn flow_all_threads(
        graph: &LinkedTextThreadGraph,
        page_wrap_grids: &BTreeMap<usize, FloatingWrapBitGrid>,
        cfg: &LayoutConfig,
        word_cache: &mut ShapingWordCache,
        budget: &SecurityBudget,
    ) -> Result<LinkedThreadLayoutResult, BudgetViolation> {
        budget.validate()?;
        if graph.stories.is_empty() || graph.frames.is_empty() {
            return Ok(LinkedThreadLayoutResult::default());
        }
        graph.validate_budget(budget)?;

        let mut all_frames = Vec::with_capacity(graph.frames.len());
        let mut summaries = BTreeMap::new();

        for (&thread_id, story) in &graph.stories {
            let chain = graph.ordered_frames_for_thread(thread_id);
            if chain.is_empty() {
                continue;
            }

            let base_idx = all_frames.len();
            let mut subcols: Vec<SubColumnCursor> = Vec::new();
            let mut frame_vertical_aligns: Vec<(VerticalTextAlign, i32, i32)> =
                Vec::with_capacity(chain.len());

            for (local_f_idx, frame) in chain.iter().enumerate() {
                let f_vec_idx = base_idx + local_f_idx;
                let rects = frame.subcolumn_rects_q26();
                let inner = frame.inner_content_rect_q26();
                let mut col_rules = Vec::new();
                if frame.columns.show_column_rule && rects.len() > 1 {
                    for ci in 0..(rects.len() - 1) {
                        let mid_x = (rects[ci].max_x.0 + rects[ci + 1].min_x.0) / 2;
                        col_rules.push((FpPt(mid_x), FpPt(inner.min_y.0), FpPt(inner.max_y.0)));
                    }
                }
                for r in rects {
                    subcols.push(SubColumnCursor {
                        frame_vec_idx: f_vec_idx,
                        page_index: frame.page_index as usize,
                        x0: r.min_x.0,
                        width: r.width().0.max(FpPt::SCALE * 20),
                        y0: r.min_y.0,
                        y_max: r.max_y.0,
                    });
                }
                frame_vertical_aligns.push((
                    frame.vertical_align,
                    inner.min_y.0,
                    inner.height().0.max(FpPt::SCALE * 12),
                ));
                all_frames.push(LaidOutLinkedFrame {
                    frame_id: frame.frame_id,
                    thread_id,
                    order_in_thread: local_f_idx as u32,
                    page_index: frame.page_index as usize,
                    color_tag: frame.color_tag,
                    badge_hex: frame.color_tag.badge_rgba().to_css_hex(),
                    x: FpPt::from_f32(frame.x_pt),
                    y: FpPt::from_f32(frame.y_pt),
                    width: FpPt::from_f32(frame.width_pt),
                    height: FpPt::from_f32(frame.height_pt),
                    corner_radius: FpPt::from_f32(frame.corner_radius_pt),
                    fill_hex: frame.fill_rgba.map(|c| c.to_css_hex()),
                    stroke_hex: frame.stroke_rgba.map(|c| c.to_css_hex()),
                    stroke_width: FpPt::from_f32(frame.stroke_width_pt),
                    column_rules: col_rules,
                    lines: Vec::new(),
                    line_hits: Vec::new(),
                    utf16_start: 0,
                    utf16_end: 0,
                    is_overflowing: false,
                });
            }

            let paragraphs: Vec<ThreadStoryParagraphView<'_>> = story.paragraphs();
            let total_u16 = story.utf16_len();
            let mut consumed_u16 = 0u32;
            let mut slot_idx = 0usize;
            let mut cur_y = subcols.first().map(|s| s.y0).unwrap_or(0);
            let mut slot_has_content = false;
            let mut overflowed = false;
            let mut total_lines = 0usize;
            let mut heading_locations: Vec<(usize, u32, usize)> = Vec::new();
            let mut frame_saturated = vec![false; chain.len()];

            for (p_pos, pv) in paragraphs.iter().enumerate() {
                if slot_idx >= subcols.len() {
                    overflowed = true;
                    break;
                }

                let font_fp = FpPt::from_f32(pv.style.font_size_pt.max(6.5));
                let (default_lh, default_base) = compute_line_metrics(font_fp, pv.style.bold, cfg);
                let scaled_lh =
                    ((font_fp.0 as f32) * pv.style.line_height_mult.clamp(1.0, 3.0)).round() as i32;
                let line_h = scaled_lh.max(default_lh).max(font_fp.0);
                let baseline_off = default_base;
                let space_before = FpPt::from_f32(pv.style.space_before_pt.max(0.0)).0;
                let space_after = FpPt::from_f32(pv.style.space_after_pt.max(0.0)).0;
                let left_indent = FpPt::from_f32(pv.style.left_indent_pt.max(0.0)).0;
                let first_indent = FpPt::from_f32(pv.style.first_line_indent_pt.max(0.0)).0;
                let first_line_delta = if first_indent > 0 || left_indent > 0 {
                    first_indent - left_indent
                } else {
                    0
                };
                let color_hex = pv.style.color.to_css_hex();
                let resolved_family = cfg
                    .active_shaping_face(pv.style.bold)
                    .map(|f| f.names.family.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "HelveticaNeue".to_string());

                if slot_has_content {
                    cur_y += space_before;
                }

                if (pv.style.keep_with_next && p_pos + 1 < paragraphs.len())
                    || pv.style.keep_lines_together
                {
                    let est_chars = pv.text.chars().count().max(1) as i32;
                    let slot_w = subcols[slot_idx].width.max(FpPt::SCALE * 24);
                    let est_lines =
                        (((est_chars * ((font_fp.0 * 65) / 100)) + slot_w - 1) / slot_w).max(1);
                    let needed = if pv.style.keep_lines_together {
                        est_lines * line_h
                    } else {
                        line_h * 2 + space_after
                    };
                    if slot_has_content && cur_y + needed > subcols[slot_idx].y_max {
                        let old_local_f = subcols[slot_idx].frame_vec_idx - base_idx;
                        frame_saturated[old_local_f] = true;
                        slot_idx += 1;
                        if slot_idx >= subcols.len() {
                            overflowed = true;
                            break;
                        }
                        cur_y = subcols[slot_idx].y0;
                        slot_has_content = false;
                    }
                }

                let tokens = tokenize_story_paragraph(pv.text, cfg.wrap_mode);
                let mut tok_idx = 0usize;
                let mut char_skip = 0usize;
                let mut dyn_u16 = pv.utf16_start;
                let mut p_line_idx = 0usize;
                let mut recorded_heading = false;
                let mut safety = 0usize;

                while (tok_idx < tokens.len() || p_line_idx == 0) && safety < 4096 {
                    safety += 1;
                    if slot_idx >= subcols.len() {
                        overflowed = true;
                        break;
                    }

                    if cur_y + line_h > subcols[slot_idx].y_max {
                        let old_local_f = subcols[slot_idx].frame_vec_idx - base_idx;
                        frame_saturated[old_local_f] = true;
                        slot_idx += 1;
                        if slot_idx >= subcols.len() {
                            overflowed = true;
                            break;
                        }
                        cur_y = subcols[slot_idx].y0;
                        slot_has_content = false;
                        continue;
                    }

                    let slot = &subcols[slot_idx];
                    let eff_indent = if p_line_idx == 0 {
                        (left_indent + first_line_delta).max(0)
                    } else {
                        left_indent
                    };
                    let base_x = slot.x0 + eff_indent;
                    let base_w = (slot.width - eff_indent).max(FpPt::SCALE * 18);

                    let (band_x, band_w) = if let Some(grid) = page_wrap_grids.get(&slot.page_index)
                    {
                        if !grid.is_empty() {
                            match grid.resolve_band(
                                base_x,
                                base_w,
                                cur_y,
                                line_h,
                                FpPt::from_f32(36.0).0,
                            ) {
                                BandPlacement::Unobstructed => (base_x, base_w),
                                BandPlacement::Available { x_q26, width_q26 } => (x_q26, width_q26),
                                BandPlacement::BlockedJump { next_y_q26 } => {
                                    cur_y = next_y_q26;
                                    continue;
                                }
                            }
                        } else {
                            (base_x, base_w)
                        }
                    } else {
                        (base_x, base_w)
                    };

                    let (l_text, u_start, u_end, mut l_w) = if pv.text.is_empty() {
                        tok_idx = tokens.len();
                        (String::new(), pv.utf16_start, pv.utf16_end, 0)
                    } else {
                        pack_one_thread_line(
                            &tokens,
                            &mut tok_idx,
                            &mut char_skip,
                            &mut dyn_u16,
                            band_w,
                            font_fp,
                            pv.style.bold,
                            cfg,
                        )
                    };

                    let is_last = tok_idx >= tokens.len() && char_skip == 0;
                    let align = if pv.style.alignment == TextAlignment::Justified && is_last {
                        TextAlignment::Left
                    } else {
                        pv.style.alignment
                    };
                    let shaped = cfg.active_shaping_face(pv.style.bold).map(|face| {
                        let mut sh = TextShaper::shape_line_single_face(
                            &l_text,
                            u_start,
                            face,
                            Q26Pt(font_fp.0),
                            &cfg.opentype_features,
                            ParagraphDirection::Auto,
                            word_cache,
                        );
                        if align == TextAlignment::Justified
                            && !is_last
                            && band_w > sh.total_advance.0
                        {
                            let _ = justify_shaped_line_in_place(
                                &l_text,
                                u_start,
                                &mut sh,
                                Q26Pt(band_w),
                                false,
                            );
                        }
                        l_w = sh.total_advance.0;
                        sh
                    });
                    let x = match align {
                        TextAlignment::Right => FpPt(band_x + (band_w - l_w).max(0)),
                        TextAlignment::Center => FpPt(band_x + ((band_w - l_w).max(0) / 2)),
                        _ => FpPt(band_x),
                    };

                    let segments = build_thread_line_segments(
                        &l_text,
                        u_start,
                        pv.style.bold,
                        pv.style.italic,
                        &color_hex,
                        &story.hyperlinks,
                    );

                    let f_mut = &mut all_frames[slot.frame_vec_idx];
                    if f_mut.lines.is_empty() {
                        f_mut.utf16_start = u_start;
                    }
                    f_mut.utf16_end = u_end;
                    f_mut.lines.push(PositionedLine {
                        text: l_text,
                        utf16_start: u_start,
                        utf16_end: u_end,
                        x,
                        y: FpPt(cur_y),
                        baseline_y: FpPt(cur_y + baseline_off),
                        width: FpPt(l_w),
                        target_width: FpPt(band_w),
                        height: FpPt(line_h),
                        font_size: font_fp,
                        alignment: align,
                        bold: pv.style.bold,
                        italic: pv.style.italic,
                        underline: false,
                        color_hex: color_hex.clone(),
                        font_family: resolved_family.clone(),
                        tracked_change_bar_hex: None,
                        list_marker: None,
                        segments,
                        shaped,
                    });
                    f_mut.line_hits.push(HitRect {
                        utf16_start: u_start,
                        utf16_end: u_end,
                        x,
                        y: FpPt(cur_y),
                        width: FpPt(l_w.max(FpPt::SCALE * 8)),
                        height: FpPt(line_h),
                    });

                    if !recorded_heading && pv.style.heading_level.is_some() {
                        heading_locations.push((
                            pv.paragraph_index,
                            pv.utf16_start,
                            slot.page_index,
                        ));
                        recorded_heading = true;
                    }

                    consumed_u16 = u_end;
                    cur_y += line_h;
                    slot_has_content = true;
                    p_line_idx += 1;
                    total_lines += 1;

                    if is_last {
                        break;
                    }
                }

                if overflowed {
                    break;
                }
                cur_y += space_after;
                if p_pos + 1 < paragraphs.len() {
                    consumed_u16 = (consumed_u16 + 1).min(total_u16);
                } else {
                    consumed_u16 = total_u16;
                }
            }

            let mut cap_mask = LinkedFrameCapacityMask64 {
                occupied_mask: 0,
                saturated_mask: 0,
                total_frames_tracked: chain.len() as u32,
                overflowed,
            };

            let mut occupied_frames = 0usize;
            for local_f in 0..chain.len() {
                let f_mut = &mut all_frames[base_idx + local_f];
                let has_lines = !f_mut.lines.is_empty();
                if has_lines {
                    occupied_frames += 1;
                    let (v_align, inner_y0, inner_h) = frame_vertical_aligns[local_f];
                    if v_align != VerticalTextAlign::Top {
                        let max_line_bot = f_mut
                            .lines
                            .iter()
                            .map(|l| l.y.0 + l.height.0)
                            .max()
                            .unwrap_or(inner_y0);
                        let used_h = (max_line_bot - inner_y0).clamp(0, inner_h);
                        let dy = match v_align {
                            VerticalTextAlign::Top => 0,
                            VerticalTextAlign::Middle => (inner_h - used_h) / 2,
                            VerticalTextAlign::Bottom => inner_h - used_h,
                        };
                        if dy > 0 {
                            for ln in &mut f_mut.lines {
                                ln.y = FpPt(ln.y.0 + dy);
                                ln.baseline_y = FpPt(ln.baseline_y.0 + dy);
                            }
                            for hr in &mut f_mut.line_hits {
                                hr.y = FpPt(hr.y.0 + dy);
                            }
                        }
                    }
                }
                cap_mask.record_frame(local_f, has_lines, frame_saturated[local_f] || overflowed);
            }

            if overflowed {
                if let Some(last_f) = all_frames.get_mut(base_idx + chain.len() - 1) {
                    last_f.is_overflowing = true;
                }
            }

            let color_tag = chain[0].color_tag;
            summaries.insert(
                thread_id,
                ThreadLayoutSummary {
                    thread_id,
                    color_tag,
                    total_frames: chain.len(),
                    occupied_frames,
                    total_lines,
                    consumed_utf16: consumed_u16,
                    total_utf16: total_u16,
                    is_overflowing: overflowed,
                    capacity_mask: cap_mask,
                    heading_page_locations: heading_locations,
                },
            );
        }

        Ok(LinkedThreadLayoutResult {
            frames: all_frames,
            summaries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_model::{FrameColumnSpec, LinkedTextFrame, ThreadInlineLink};

    #[test]
    fn flows_story_across_three_multi_page_frames_and_detects_overflow_and_hits() {
        let mut graph = LinkedTextThreadGraph::new(ObjectId(900));
        let f0 = LinkedTextFrame::new_box(
            ObjectId(1001),
            0,
            0,
            ThreadColorTag::Blue,
            0,
            40.0,
            40.0,
            150.0,
            52.0,
        );
        let mut f1 = LinkedTextFrame::new_box(
            ObjectId(1002),
            0,
            1,
            ThreadColorTag::Blue,
            2,
            40.0,
            40.0,
            260.0,
            70.0,
        );
        f1.columns = FrameColumnSpec::equal(2, 12.0);
        f1.columns.show_column_rule = true;

        let story_text = (0..12)
            .map(|i| format!("연결 프레임 문장 {}번 항목입니다.", i + 1))
            .collect::<Vec<_>>()
            .join(" ");
        let tid = graph.create_thread(
            ObjectId(2001),
            ThreadColorTag::Blue,
            &story_text,
            vec![f0, f1],
        );
        graph
            .stories
            .get_mut(&tid)
            .unwrap()
            .hyperlinks
            .push(ThreadInlineLink {
                utf16_start: 0,
                utf16_end: 6,
                url: "https://example.org/pgx2".to_string(),
            });

        let mut wc = ShapingWordCache::default();
        let res = LinkedThreadFlowEngine::flow_all_threads(
            &graph,
            &BTreeMap::new(),
            &LayoutConfig::default(),
            &mut wc,
            &SecurityBudget::strict_default(),
        )
        .unwrap();

        assert_eq!(res.frames.len(), 2);
        assert!(!res.frames[0].lines.is_empty());
        assert!(!res.frames[1].lines.is_empty());
        assert_eq!(res.frames[1].page_index, 2);
        assert_eq!(res.frames[1].column_rules.len(), 1);

        let sum = res.summaries.get(&tid).unwrap();
        assert_eq!(sum.occupied_frames, 2);
        assert!(sum.is_overflowing);
        assert!(res.frames[1].is_overflowing);
        assert_eq!(sum.capacity_mask.occupied_frame_count(), 2);

        let first_hit = &res.frames[0].line_hits[0];
        let hit = res
            .hit_test_point(
                &graph,
                0,
                FpPt(first_hit.x.0 + 32),
                FpPt(first_hit.y.0 + 32),
            )
            .unwrap();
        assert_eq!(hit.thread_id, tid);
        assert_eq!(
            hit.hyperlink_url.as_deref(),
            Some("https://example.org/pgx2")
        );

        let second_u16 = res.frames[1].utf16_start;
        let caret = res.caret_for_utf16(tid, second_u16).unwrap();
        assert_eq!(caret.page_index, 2);
    }
}
