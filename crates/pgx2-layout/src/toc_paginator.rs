#![forbid(unsafe_code)]

use crate::frame_threader::LinkedThreadLayoutResult;
use crate::master_header_footer::ResolvedPageMasterInfo;
use crate::{BlockLayoutMetric, FpPt, HitRect, InlineSegment, LayoutConfig, PositionedLine};
use pgx2_contracts::Q26Pt;
use pgx2_model::{
    filter_candidates_for_toc, HeadingSourceOrigin, TextAlignment, TocCandidateHeading,
    TocDefinition, TocLeaderKind, TocNumberPosition, TocResolvedEntry,
};
use pgx2_wire::ObjectId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TocPageDigest64(pub u64);

impl TocPageDigest64 {
    pub fn compute(entries: &[TocResolvedEntry]) -> Self {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for e in entries {
            for &b in &e.toc_id.0.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01B3);
            }
            for &b in &(e.entry_index as u64).to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01B3);
            }
            for &b in &(e.target_page_index as u64).to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01B3);
            }
            for &b in e.formatted_page_label.as_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01B3);
            }
        }
        Self(h)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaidOutTocEntryLine {
    pub toc_id: ObjectId,
    pub entry_index: usize,
    pub heading_level: u8,
    pub anchor_id: String,
    pub target_page_index: usize,
    pub formatted_page_label: String,
    pub include_hyperlink: bool,
    pub title_line: PositionedLine,
    pub leader_kind: TocLeaderKind,
    pub leader_x0: FpPt,
    pub leader_x1: FpPt,
    pub leader_baseline_y: FpPt,
    pub leader_font_size: FpPt,
    pub leader_color_hex: String,
    pub number_line: Option<PositionedLine>,
    pub hit_rect: HitRect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaidOutTocPageSlice {
    pub toc_id: ObjectId,
    pub page_index: usize,
    pub x: FpPt,
    pub y: FpPt,
    pub width: FpPt,
    pub height: FpPt,
    pub heading_line: Option<PositionedLine>,
    pub entries: Vec<LaidOutTocEntryLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TocConvergenceReport {
    pub toc_count: usize,
    pub total_entries: usize,
    pub passes_executed: usize,
    pub max_passes_allowed: usize,
    pub converged: bool,
    pub early_exit_on_pass_one: bool,
    pub page_shifts_corrected: usize,
    pub toc_pages_spanned: usize,
    pub digest_fnv64: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocNavigationHit {
    pub toc_id: ObjectId,
    pub entry_index: usize,
    pub anchor_id: String,
    pub target_page_index: usize,
    pub formatted_page_label: String,
}

#[inline]
fn measure_char_toc_family_q26(
    ch: char,
    font_fp: FpPt,
    font_family: &str,
    bold: bool,
    cfg: &LayoutConfig,
) -> i32 {
    let q_size = Q26Pt(font_fp.0);
    let font_pt = font_fp.to_f32();
    if let Some((_, face)) = cfg.resolve_face_for_style(font_family, bold, false, false) {
        let gid = face.glyph_id(ch);
        if gid != 0 {
            let raw = face.glyph_advance_q26(gid, q_size);
            if let Some(sub) = pgx2_font::substitute_font_metrics(font_family, face, font_pt, false)
            {
                return sub.scale_char_advance_q26(ch, raw, q_size).0;
            }
            return raw.0;
        }
    }
    if ch == ' ' {
        (font_fp.0 * 31) / 100
    } else if (ch as u32) >= 0x3000 {
        font_fp.0
    } else {
        (font_fp.0 * 55) / 100
    }
}

#[inline]
fn measure_str_family_q26(
    s: &str,
    font_fp: FpPt,
    font_family: &str,
    bold: bool,
    cfg: &LayoutConfig,
) -> i32 {
    let mut acc = 0i32;
    for ch in s.chars() {
        acc = acc.saturating_add(measure_char_toc_family_q26(
            ch,
            font_fp,
            font_family,
            bold,
            cfg,
        ));
    }
    acc
}

fn clip_title_to_width_family(
    title: &str,
    max_width_q26: i32,
    font_fp: FpPt,
    font_family: &str,
    bold: bool,
    cfg: &LayoutConfig,
) -> (String, i32) {
    let full_w = measure_str_family_q26(title, font_fp, font_family, bold, cfg);
    if full_w <= max_width_q26 {
        return (title.to_string(), full_w);
    }
    let ellipsis_w = measure_char_toc_family_q26('…', font_fp, font_family, bold, cfg);
    let budget = (max_width_q26 - ellipsis_w).max(font_fp.0);
    let mut acc = 0i32;
    let mut out = String::new();
    for ch in title.chars() {
        let cw = measure_char_toc_family_q26(ch, font_fp, font_family, bold, cfg);
        if !out.is_empty() && acc + cw > budget {
            break;
        }
        out.push(ch);
        acc += cw;
    }
    out.push('…');
    (out, acc + ellipsis_w)
}

#[inline]
fn toc_entry_line_height_q26(font_fp: FpPt) -> i32 {
    (((font_fp.0 as i64) * 1212 + 500) / 1000).max(font_fp.0 as i64) as i32
}

pub struct TocFixedPointSolver;

impl TocFixedPointSolver {
    pub(crate) fn first_entry_space_before_q26(
        toc: &TocDefinition,
        all_tocs: &[TocDefinition],
        candidates: &[TocCandidateHeading],
    ) -> i32 {
        if toc.canvas_page_index.is_some() || !toc.title.trim().is_empty() {
            return 0;
        }
        let matched = filter_candidates_for_toc(toc, all_tocs, candidates);
        for cand in matched {
            if let Some(rule) = toc.rule_for_level(cand.heading_level) {
                return FpPt::from_f32(rule.space_before_pt.max(0.0)).0;
            }
        }
        0
    }

    pub fn estimate_toc_total_height_q26(
        toc: &TocDefinition,
        all_tocs: &[TocDefinition],
        candidates: &[TocCandidateHeading],
    ) -> i32 {
        if toc.canvas_page_index.is_some() {
            return 0;
        }
        let matched = filter_candidates_for_toc(toc, all_tocs, candidates);
        let mut total_h = 0i32;
        if !toc.title.trim().is_empty() {
            let tfp = FpPt::from_f32(toc.title_font_size_pt.max(10.0)).0;
            total_h += ((tfp * 102) >> 6) + FpPt::from_f32(8.0).0;
        }
        let mut first_ent = true;
        for cand in matched {
            if let Some(rule) = toc.rule_for_level(cand.heading_level) {
                let ffp = FpPt::from_f32(rule.font_size_pt.max(7.5));
                let lh = toc_entry_line_height_q26(ffp);
                let sb = if first_ent { 0.0 } else { rule.space_before_pt };
                first_ent = false;
                total_h += FpPt::from_f32(sb + rule.space_after_pt).0 + lh;
            }
        }
        total_h
    }

    pub fn estimate_toc_page_count(
        toc: &TocDefinition,
        all_tocs: &[TocDefinition],
        candidates: &[TocCandidateHeading],
        usable_page_height_q26: i32,
    ) -> usize {
        if toc.canvas_page_index.is_some() {
            return 0;
        }
        let h = Self::estimate_toc_total_height_q26(toc, all_tocs, candidates);
        if h <= 0 {
            return 0;
        }
        let cap = usable_page_height_q26.max(FpPt::SCALE * 80);
        ((h + cap - 1) / cap).max(1) as usize
    }

    pub fn resolve_entries_for_all_tocs(
        tocs: &[TocDefinition],
        candidates: &[TocCandidateHeading],
        block_metrics: &[BlockLayoutMetric],
        thread_layout: Option<&LinkedThreadLayoutResult>,
        master_infos: &[ResolvedPageMasterInfo],
        toc_inserted_pages_before_body: usize,
    ) -> Vec<TocResolvedEntry> {
        let mut resolved = Vec::new();

        for toc in tocs {
            let matched = filter_candidates_for_toc(toc, tocs, candidates);
            for (entry_idx, cand) in matched.into_iter().enumerate() {
                let Some(rule) = toc.rule_for_level(cand.heading_level) else {
                    continue;
                };
                let target_page_idx = match cand.origin {
                    HeadingSourceOrigin::BodyParagraph {
                        paragraph_index, ..
                    } => {
                        let base_p = block_metrics
                            .get(paragraph_index)
                            .map(|bm| bm.page_index)
                            .unwrap_or(0);
                        base_p + toc_inserted_pages_before_body
                    }
                    HeadingSourceOrigin::LinkedThread {
                        thread_id,
                        paragraph_index,
                        utf16_start,
                    } => {
                        thread_layout
                            .and_then(|tl| tl.summaries.get(&thread_id))
                            .and_then(|sum| {
                                sum.heading_page_locations
                                    .iter()
                                    .find(|&&(pi, u0, _)| {
                                        pi == paragraph_index || u0 == utf16_start
                                    })
                                    .map(|&(_, _, page_i)| page_i)
                            })
                            .unwrap_or(0)
                            + toc_inserted_pages_before_body
                    }
                };

                let formatted_label = master_infos
                    .get(target_page_idx)
                    .map(|mi| mi.display_page_label.clone())
                    .unwrap_or_else(|| (target_page_idx + 1).to_string());

                resolved.push(TocResolvedEntry {
                    toc_id: toc.toc_id,
                    entry_index: entry_idx,
                    heading_level: cand.heading_level,
                    display_title: cand.display_title(rule.auto_hierarchical_number),
                    anchor_id: cand.anchor_id.clone(),
                    target_page_index: target_page_idx,
                    formatted_page_label: formatted_label,
                    indent_pt: rule.indent_pt,
                    font_size_pt: rule.font_size_pt,
                    bold: rule.bold,
                    italic: rule.italic,
                    color: rule.color,
                    leader: rule.leader,
                    number_position: rule.number_position,
                    space_before_pt: rule.space_before_pt,
                    space_after_pt: rule.space_after_pt,
                });
            }
        }

        resolved
    }

    #[allow(clippy::too_many_arguments)]
    pub fn layout_toc_into_page_slices(
        toc: &TocDefinition,
        entries: &[TocResolvedEntry],
        start_page_index: usize,
        box_x: FpPt,
        box_y_top: FpPt,
        box_width: FpPt,
        box_y_limit: FpPt,
        next_page_y_top: FpPt,
        next_page_y_limit: FpPt,
        allow_multi_page_overflow: bool,
        cfg: &LayoutConfig,
    ) -> Vec<LaidOutTocPageSlice> {
        let empty = std::collections::BTreeMap::new();
        let empty_pn = std::collections::BTreeMap::new();
        Self::layout_toc_into_page_slices_with_overrides(
            toc,
            entries,
            start_page_index,
            box_x,
            box_y_top,
            box_width,
            box_y_limit,
            next_page_y_top,
            next_page_y_limit,
            allow_multi_page_overflow,
            &empty,
            &empty_pn,
            cfg,
        )
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub(crate) fn layout_toc_into_page_slices_with_overrides(
        toc: &TocDefinition,
        entries: &[TocResolvedEntry],
        start_page_index: usize,
        box_x: FpPt,
        box_y_top: FpPt,
        box_width: FpPt,
        box_y_limit: FpPt,
        next_page_y_top: FpPt,
        next_page_y_limit: FpPt,
        allow_multi_page_overflow: bool,
        level_overrides: &std::collections::BTreeMap<u8, (Option<String>, Option<f32>)>,
        page_num_styles: &std::collections::BTreeMap<
            u8,
            (Option<bool>, Option<bool>, Option<pgx2_model::RgbaColor>),
        >,
        cfg: &LayoutConfig,
    ) -> Vec<LaidOutTocPageSlice> {
        let my_entries: Vec<&TocResolvedEntry> =
            entries.iter().filter(|e| e.toc_id == toc.toc_id).collect();
        if my_entries.is_empty() && toc.title.trim().is_empty() {
            return Vec::new();
        }

        let mut slices: Vec<LaidOutTocPageSlice> = Vec::new();
        let mut cur_page = start_page_index;
        let mut cur_y = box_y_top.0;
        let mut cur_limit = box_y_limit.0;
        let mut cur_heading_line: Option<PositionedLine> = None;
        let mut cur_entries: Vec<LaidOutTocEntryLine> = Vec::new();
        let mut slice_top_y = cur_y;

        if !toc.title.trim().is_empty() {
            let tfp = FpPt::from_f32(toc.title_font_size_pt.max(10.0));
            let tlh = ((tfp.0 * 102) >> 6).max(tfp.0);
            let tbo = (tfp.0 * 84) / 100;
            let tw = measure_str_family_q26(toc.title.trim(), tfp, "HelveticaNeue", true, cfg);
            let seg = InlineSegment::plain(
                toc.title.trim().to_string(),
                true,
                false,
                false,
                "#000000".to_string(),
            );
            cur_heading_line = Some(PositionedLine {
                text: toc.title.trim().to_string(),
                utf16_start: toc.anchor_utf16,
                utf16_end: toc.anchor_utf16,
                x: box_x,
                y: FpPt(cur_y),
                baseline_y: FpPt(cur_y + tbo),
                width: FpPt(tw),
                target_width: box_width,
                height: FpPt(tlh),
                font_size: tfp,
                alignment: TextAlignment::Left,
                bold: true,
                italic: false,
                underline: false,
                color_hex: "#000000".to_string(),
                font_family: "HelveticaNeue".to_string(),
                tracked_change_bar_hex: None,
                list_marker: None,
                segments: vec![seg],
                shaped: None,
            });
            cur_y += tlh + FpPt::from_f32(8.0).0;
        }

        let box_right_edge = box_x.0 + box_width.0;

        for ent in my_entries {
            let ov = level_overrides.get(&ent.heading_level);
            let font_family = ov
                .and_then(|(ff, _)| ff.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or("HelveticaNeue");
            let right_edge = ov
                .and_then(|(_, rt)| *rt)
                .map(|rt_pt| (box_x.0 + FpPt::from_f32(rt_pt).0).min(box_right_edge))
                .unwrap_or(box_right_edge);
            let font_fp = FpPt::from_f32(ent.font_size_pt.max(7.5));
            let lh = toc_entry_line_height_q26(font_fp);
            let bo = (font_fp.0 * 835) / 1000;
            let sb = FpPt::from_f32(ent.space_before_pt.max(0.0)).0;
            let sa = FpPt::from_f32(ent.space_after_pt.max(0.0)).0;

            if (!cur_entries.is_empty() || cur_heading_line.is_some())
                && cur_y + sb + lh > cur_limit
            {
                if !allow_multi_page_overflow {
                    break;
                }
                slices.push(LaidOutTocPageSlice {
                    toc_id: toc.toc_id,
                    page_index: cur_page,
                    x: box_x,
                    y: FpPt(slice_top_y),
                    width: box_width,
                    height: FpPt((cur_y - slice_top_y).max(lh)),
                    heading_line: cur_heading_line.take(),
                    entries: std::mem::take(&mut cur_entries),
                });
                cur_page += 1;
                cur_y = next_page_y_top.0;
                slice_top_y = cur_y;
                cur_limit = next_page_y_limit.0;
            }

            if !cur_entries.is_empty() {
                cur_y += sb;
            }

            let indent_q26 = FpPt::from_f32(ent.indent_pt.max(0.0)).0;
            let row_x0 = (box_x.0 + indent_q26).min(right_edge - FpPt::SCALE * 40);
            let color_hex = ent.color.to_css_hex();

            let num_w = match ent.number_position {
                TocNumberPosition::Hidden => 0,
                TocNumberPosition::RightAlignedWithLeader | TocNumberPosition::InlineAfterTitle => {
                    measure_str_family_q26(
                        &ent.formatted_page_label,
                        font_fp,
                        font_family,
                        ent.bold,
                        cfg,
                    )
                }
            };

            let gap_pad = FpPt::from_f32(8.0).0;
            let max_title_w = match ent.number_position {
                TocNumberPosition::RightAlignedWithLeader => {
                    (right_edge - row_x0 - num_w - gap_pad * 3).max(FpPt::SCALE * 32)
                }
                TocNumberPosition::InlineAfterTitle => {
                    (right_edge - row_x0 - num_w - gap_pad).max(FpPt::SCALE * 32)
                }
                TocNumberPosition::Hidden => (right_edge - row_x0).max(FpPt::SCALE * 32),
            };

            let (clipped_title, title_w) = clip_title_to_width_family(
                &ent.display_title,
                max_title_w,
                font_fp,
                font_family,
                ent.bold,
                cfg,
            );

            let baseline_y = FpPt(cur_y + bo);
            let mut title_seg = InlineSegment::plain(
                clipped_title.clone(),
                ent.bold,
                ent.italic,
                false,
                color_hex.clone(),
            );
            title_seg.font_family = Some(font_family.to_string());
            let title_line = PositionedLine {
                text: clipped_title,
                utf16_start: toc.anchor_utf16,
                utf16_end: toc.anchor_utf16,
                x: FpPt(row_x0),
                y: FpPt(cur_y),
                baseline_y,
                width: FpPt(title_w),
                target_width: FpPt(max_title_w),
                height: FpPt(lh),
                font_size: font_fp,
                alignment: TextAlignment::Left,
                bold: ent.bold,
                italic: ent.italic,
                underline: false,
                color_hex: color_hex.clone(),
                font_family: font_family.to_string(),
                tracked_change_bar_hex: None,
                list_marker: None,
                segments: vec![title_seg],
                shaped: None,
            };

            let pn_ov = page_num_styles.get(&ent.heading_level);
            let pn_bold = pn_ov.and_then(|(b, _, _)| *b).unwrap_or(ent.bold);
            let pn_italic = pn_ov.and_then(|(_, it, _)| *it).unwrap_or(false);
            let pn_color_hex = pn_ov
                .and_then(|(_, _, c)| *c)
                .map(|c| c.to_css_hex())
                .unwrap_or_else(|| color_hex.clone());
            let (number_line, leader_x0, leader_x1, leader_kind) = match ent.number_position {
                TocNumberPosition::Hidden => (None, FpPt(0), FpPt(0), TocLeaderKind::None),
                TocNumberPosition::InlineAfterTitle => {
                    let nx = (row_x0 + title_w + gap_pad).min(right_edge - num_w);
                    let mut nseg = InlineSegment::plain(
                        ent.formatted_page_label.clone(),
                        pn_bold,
                        pn_italic,
                        false,
                        pn_color_hex.clone(),
                    );
                    nseg.font_family = Some(font_family.to_string());
                    let nl = PositionedLine {
                        text: ent.formatted_page_label.clone(),
                        utf16_start: toc.anchor_utf16,
                        utf16_end: toc.anchor_utf16,
                        x: FpPt(nx),
                        y: FpPt(cur_y),
                        baseline_y,
                        width: FpPt(num_w),
                        target_width: FpPt(num_w),
                        height: FpPt(lh),
                        font_size: font_fp,
                        alignment: TextAlignment::Left,
                        bold: pn_bold,
                        italic: pn_italic,
                        underline: false,
                        color_hex: pn_color_hex.clone(),
                        font_family: font_family.to_string(),
                        tracked_change_bar_hex: None,
                        list_marker: None,
                        segments: vec![nseg],
                        shaped: None,
                    };
                    (Some(nl), FpPt(0), FpPt(0), TocLeaderKind::None)
                }
                TocNumberPosition::RightAlignedWithLeader => {
                    let nx = (right_edge - num_w).max(row_x0 + title_w + gap_pad);
                    let lx0 = row_x0 + title_w + FpPt::from_f32(6.0).0;
                    let lx1 = (nx - FpPt::from_f32(6.0).0).max(lx0);
                    let mut nseg = InlineSegment::plain(
                        ent.formatted_page_label.clone(),
                        pn_bold,
                        pn_italic,
                        false,
                        pn_color_hex.clone(),
                    );
                    nseg.font_family = Some(font_family.to_string());
                    let nl = PositionedLine {
                        text: ent.formatted_page_label.clone(),
                        utf16_start: toc.anchor_utf16,
                        utf16_end: toc.anchor_utf16,
                        x: FpPt(nx),
                        y: FpPt(cur_y),
                        baseline_y,
                        width: FpPt(num_w),
                        target_width: FpPt(num_w),
                        height: FpPt(lh),
                        font_size: font_fp,
                        alignment: TextAlignment::Right,
                        bold: pn_bold,
                        italic: pn_italic,
                        underline: false,
                        color_hex: pn_color_hex.clone(),
                        font_family: font_family.to_string(),
                        tracked_change_bar_hex: None,
                        list_marker: None,
                        segments: vec![nseg],
                        shaped: None,
                    };
                    let lk = if lx1 > lx0 + FpPt::from_f32(8.0).0 {
                        ent.leader
                    } else {
                        TocLeaderKind::None
                    };
                    (Some(nl), FpPt(lx0), FpPt(lx1), lk)
                }
            };

            let hit_rect = HitRect {
                utf16_start: toc.anchor_utf16,
                utf16_end: toc.anchor_utf16,
                x: FpPt(row_x0),
                y: FpPt(cur_y),
                width: FpPt((right_edge - row_x0).max(FpPt::SCALE * 20)),
                height: FpPt(lh),
            };

            cur_entries.push(LaidOutTocEntryLine {
                toc_id: toc.toc_id,
                entry_index: ent.entry_index,
                heading_level: ent.heading_level,
                anchor_id: ent.anchor_id.clone(),
                target_page_index: ent.target_page_index,
                formatted_page_label: ent.formatted_page_label.clone(),
                include_hyperlink: toc.include_hyperlinks,
                title_line,
                leader_kind,
                leader_x0,
                leader_x1,
                leader_baseline_y: baseline_y,
                leader_font_size: font_fp,
                leader_color_hex: "#94a3b8".to_string(),
                number_line,
                hit_rect,
            });

            cur_y += lh + sa;
        }

        if cur_heading_line.is_some() || !cur_entries.is_empty() {
            slices.push(LaidOutTocPageSlice {
                toc_id: toc.toc_id,
                page_index: cur_page,
                x: box_x,
                y: FpPt(slice_top_y),
                width: box_width,
                height: FpPt((cur_y - slice_top_y).max(FpPt::SCALE * 14)),
                heading_line: cur_heading_line,
                entries: cur_entries,
            });
        }

        slices
    }

    pub fn count_page_number_diffs(prev: &[TocResolvedEntry], curr: &[TocResolvedEntry]) -> usize {
        if prev.len() != curr.len() {
            return prev.len().max(curr.len());
        }
        prev.iter()
            .zip(curr.iter())
            .filter(|(a, b)| {
                a.target_page_index != b.target_page_index
                    || a.formatted_page_label != b.formatted_page_label
            })
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_model::{RgbaColor, TocScope};

    #[test]
    fn multi_page_toc_slices_entries_and_computes_stable_digest() {
        let toc = TocDefinition::standard_document_toc(ObjectId(990), "목차", 0);
        assert_eq!(toc.scope, TocScope::WholeDocument);

        let entries: Vec<TocResolvedEntry> = (0..18)
            .map(|i| TocResolvedEntry {
                toc_id: ObjectId(990),
                entry_index: i,
                heading_level: if i % 3 == 0 { 1 } else { 2 },
                display_title: format!("제{}절 순수 Rust 조판 엔진 설계", i + 1),
                anchor_id: format!("pgx2-h-b{}", i),
                target_page_index: i / 2 + 2,
                formatted_page_label: (i / 2 + 3).to_string(),
                indent_pt: if i % 3 == 0 { 0.0 } else { 16.0 },
                font_size_pt: if i % 3 == 0 { 12.0 } else { 10.5 },
                bold: i % 3 == 0,
                italic: false,
                color: RgbaColor::BLACK,
                leader: TocLeaderKind::Dots,
                number_position: TocNumberPosition::RightAlignedWithLeader,
                space_before_pt: 4.0,
                space_after_pt: 3.0,
            })
            .collect();

        let d1 = TocPageDigest64::compute(&entries);
        let d2 = TocPageDigest64::compute(&entries);
        assert_eq!(d1, d2);

        let mut shifted = entries.clone();
        shifted[5].target_page_index += 1;
        shifted[5].formatted_page_label = "7".to_string();
        let d3 = TocPageDigest64::compute(&shifted);
        assert_ne!(d1, d3);
        assert_eq!(
            TocFixedPointSolver::count_page_number_diffs(&entries, &shifted),
            1
        );

        let slices = TocFixedPointSolver::layout_toc_into_page_slices(
            &toc,
            &entries,
            0,
            FpPt::from_f32(56.0),
            FpPt::from_f32(56.0),
            FpPt::from_f32(480.0),
            FpPt::from_f32(230.0),
            FpPt::from_f32(56.0),
            FpPt::from_f32(400.0),
            true,
            &LayoutConfig::default(),
        );
        assert!(slices.len() >= 2);
        assert!(slices[0].heading_line.is_some());
        assert!(slices[1].heading_line.is_none());
        assert!(slices[0].entries[0].leader_x1.0 > slices[0].entries[0].leader_x0.0);
    }
}
