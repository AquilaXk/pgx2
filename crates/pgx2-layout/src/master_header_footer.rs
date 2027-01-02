#![forbid(unsafe_code)]

use crate::svg_canvas::emit_embedded_page_into_svg;
use crate::{Dpi, FpPt, InlineSegment, LayoutConfig, PageScene, PositionedLine, SceneGraph};
use pgx2_model::{
    expand_smart_field_template, FacingPagesSpec, HeaderFooterSlotSpec, HeaderFooterTriad,
    MasterBackgroundWatermark, MasterBorderOrnament, PageNumberStartMode, PageParity, PageSetup,
    PagesSection, RgbaColor, SectionMasterSet, SectionStartKind, SmartFieldContext, TextAlignment,
};

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedHeaderFooterBand {
    pub is_header: bool,
    pub baseline_y: FpPt,
    pub lines: Vec<PositionedLine>,
    pub rule_y: Option<FpPt>,
    pub rule_thickness: FpPt,
    pub rule_color_hex: String,
    pub summary_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StampedMasterBackdrop {
    pub fill_top_hex: Option<String>,
    pub fill_bottom_hex: Option<String>,
    pub watermark_text: Option<String>,
    pub watermark_font_size: FpPt,
    pub watermark_angle_deg: f32,
    pub watermark_color_hex: String,
    pub watermark_opacity: f32,
    pub border_ornament: MasterBorderOrnament,
    pub border_inset: FpPt,
    pub border_stroke: FpPt,
    pub border_color_hex: String,
}

impl Default for StampedMasterBackdrop {
    fn default() -> Self {
        Self {
            fill_top_hex: None,
            fill_bottom_hex: None,
            watermark_text: None,
            watermark_font_size: FpPt::from_f32(54.0),
            watermark_angle_deg: -35.0,
            watermark_color_hex: "#b4bcc6".to_string(),
            watermark_opacity: 0.18,
            border_ornament: MasterBorderOrnament::None,
            border_inset: FpPt::from_f32(20.0),
            border_stroke: FpPt::from_f32(0.75),
            border_color_hex: "#aab0b8".to_string(),
        }
    }
}

impl StampedMasterBackdrop {
    pub fn from_spec(spec: &MasterBackgroundWatermark) -> Self {
        let wm_opt = if spec.watermark_text.trim().is_empty() {
            None
        } else {
            Some(spec.watermark_text.trim().to_string())
        };
        Self {
            fill_top_hex: spec.fill_top_rgba.map(|c| c.to_css_hex()),
            fill_bottom_hex: spec.fill_bottom_rgba.map(|c| c.to_css_hex()),
            watermark_text: wm_opt,
            watermark_font_size: FpPt::from_f32(spec.watermark_font_size_pt.max(12.0)),
            watermark_angle_deg: spec.watermark_angle_deg,
            watermark_color_hex: RgbaColor {
                a: 255,
                ..spec.watermark_color
            }
            .to_css_hex(),
            watermark_opacity: ((spec.watermark_color.a as f32) / 255.0).clamp(0.03, 1.0),
            border_ornament: spec.border_ornament,
            border_inset: FpPt::from_f32(spec.border_inset_pt.max(4.0)),
            border_stroke: FpPt::from_f32(spec.border_stroke_pt.max(0.5)),
            border_color_hex: spec.border_color.to_css_hex(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fill_top_hex.is_none()
            && self.fill_bottom_hex.is_none()
            && self.watermark_text.is_none()
            && self.border_ornament == MasterBorderOrnament::None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPageMasterInfo {
    pub global_page_index: usize,
    pub section_index: usize,
    pub is_first_page_of_section: bool,
    pub is_blank_parity_page: bool,
    pub parity: PageParity,
    pub left_margin: FpPt,
    pub right_margin: FpPt,
    pub binding_gutter: FpPt,
    pub creep_adjustment: FpPt,
    pub logical_page_number: u32,
    pub display_page_label: String,
    pub section_page_number: u32,
    pub section_page_count: u32,
    pub chapter_title: String,
    pub header_band: Option<ResolvedHeaderFooterBand>,
    pub footer_band: Option<ResolvedHeaderFooterBand>,
    pub backdrop: StampedMasterBackdrop,
}

impl Default for ResolvedPageMasterInfo {
    fn default() -> Self {
        Self {
            global_page_index: 0,
            section_index: 0,
            is_first_page_of_section: true,
            is_blank_parity_page: false,
            parity: PageParity::RectoOdd,
            left_margin: FpPt::from_f32(56.69),
            right_margin: FpPt::from_f32(56.69),
            binding_gutter: FpPt(0),
            creep_adjustment: FpPt(0),
            logical_page_number: 1,
            display_page_label: "1".to_string(),
            section_page_number: 1,
            section_page_count: 1,
            chapter_title: String::new(),
            header_band: None,
            footer_band: None,
            backdrop: StampedMasterBackdrop::default(),
        }
    }
}

#[inline]
fn estimate_text_width_q26(text: &str, font_size: FpPt, bold: bool, cfg: &LayoutConfig) -> i32 {
    let mut sum = 0i32;
    for ch in text.chars() {
        let w = if let Some(face) = cfg.active_shaping_face(bold) {
            face.char_advance_q26(ch, pgx2_contracts::Q26Pt(font_size.0))
                .0
        } else if ch == ' ' {
            (font_size.0 * 31) / 100
        } else if (ch as u32) >= 0x3000 {
            font_size.0
        } else {
            (font_size.0 * 55) / 100
        };
        sum = sum.saturating_add(w);
    }
    sum
}

#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};

/// Computes the current UTC calendar date formatted as `YYYY-MM-DD` using Howard Hinnant's
/// civil-from-days algorithm without external dependencies.
fn current_utc_iso_date() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    #[cfg(target_arch = "wasm32")]
    let secs = 0i64;
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", year, m, d)
}

fn expand_extended_smart_tokens(template: &str, ctx: &SmartFieldContext) -> String {
    let mut s = expand_smart_field_template(template, ctx);
    if s.contains("{datetime}") {
        s = s.replace("{datetime}", &ctx.iso_date);
    }
    if s.contains("{filename}") {
        let fname = ctx
            .custom_properties
            .get("filename")
            .cloned()
            .unwrap_or_else(|| ctx.document_title.clone());
        s = s.replace("{filename}", &fname);
    }
    if s.contains("{bookmark:") || s.contains("{citation:") || s.contains("{merge:") {
        for (k, v) in &ctx.custom_properties {
            let b_tok = format!("{{bookmark:{}}}", k);
            if s.contains(&b_tok) {
                s = s.replace(&b_tok, v);
            }
            let c_tok = format!("{{citation:{}}}", k);
            if s.contains(&c_tok) {
                s = s.replace(&c_tok, v);
            }
            let m_tok = format!("{{merge:{}}}", k);
            if s.contains(&m_tok) {
                s = s.replace(&m_tok, v);
            }
        }
    }
    s
}

fn wrap_header_footer_slot_lines(
    text: &str,
    max_w_q26: i32,
    font_fp: FpPt,
    bold: bool,
    cfg: &LayoutConfig,
) -> Vec<(String, i32)> {
    let mut out = Vec::new();
    let max_w = max_w_q26.max(FpPt::SCALE * 36);
    for raw_line in text.split(['\n', '\u{2028}']) {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let full_w = estimate_text_width_q26(trimmed, font_fp, bold, cfg);
        if full_w <= max_w {
            out.push((trimmed.to_string(), full_w));
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0i32;
        for word in trimmed.split_whitespace() {
            let candidate = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{} {}", cur, word)
            };
            let cand_w = estimate_text_width_q26(&candidate, font_fp, bold, cfg);
            if !cur.is_empty() && cand_w > max_w {
                out.push((cur, cur_w));
                cur = word.to_string();
                cur_w = estimate_text_width_q26(&cur, font_fp, bold, cfg);
            } else {
                cur = candidate;
                cur_w = cand_w;
            }
        }
        if !cur.is_empty() {
            out.push((cur, cur_w));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn expand_triad_into_band(
    triad: &HeaderFooterTriad,
    is_header: bool,
    ctx: &SmartFieldContext,
    page_width: FpPt,
    left_margin: FpPt,
    right_margin: FpPt,
    band_baseline_y: FpPt,
    cfg: &LayoutConfig,
) -> Option<ResolvedHeaderFooterBand> {
    if triad.is_empty() {
        return None;
    }

    let content_left = left_margin.0;
    let content_right = (page_width.0 - right_margin.0).max(content_left + FpPt::SCALE * 40);
    let content_w = content_right - content_left;

    let mut lines = Vec::new();
    let mut summary_parts = Vec::new();

    let slots: [(TextAlignment, &HeaderFooterSlotSpec); 3] = [
        (TextAlignment::Left, &triad.left),
        (TextAlignment::Center, &triad.center),
        (TextAlignment::Right, &triad.right),
    ];
    let active_slot_count = slots.iter().filter(|(_, s)| !s.is_empty()).count().max(1);
    let slot_wrap_w = if active_slot_count == 1 {
        content_w
    } else if active_slot_count == 2 {
        (content_w * 55) / 100
    } else {
        (content_w * 42) / 100
    };

    let mut max_bottom_baseline = band_baseline_y.0;
    let mut min_top_y = band_baseline_y.0;

    for (align, slot) in slots {
        if slot.is_empty() {
            continue;
        }
        let expanded = expand_extended_smart_tokens(&slot.template, ctx);
        let trimmed = expanded.trim();
        if trimmed.is_empty() {
            continue;
        }
        summary_parts.push(trimmed.to_string());

        let font_fp = FpPt::from_f32(slot.font_size_pt.max(6.5));
        let line_h = ((font_fp.0 * 96) >> 6).max(font_fp.0);
        let ascent_off = (font_fp.0 * 84) / 100;
        let wrapped = wrap_header_footer_slot_lines(trimmed, slot_wrap_w, font_fp, slot.bold, cfg);
        let line_cnt = wrapped.len();
        let hex = slot.color.to_css_hex();
        let family = if slot.font_family.trim().is_empty() {
            "HelveticaNeue".to_string()
        } else {
            slot.font_family.clone()
        };

        for (li, (l_txt, text_w)) in wrapped.into_iter().enumerate() {
            let line_baseline_y = if is_header {
                band_baseline_y.0 + (li as i32) * line_h
            } else {
                band_baseline_y.0 - ((line_cnt.saturating_sub(1 + li)) as i32) * line_h
            };
            let top_y = line_baseline_y - ascent_off;
            max_bottom_baseline = max_bottom_baseline.max(line_baseline_y);
            min_top_y = min_top_y.min(top_y);

            let x = match align {
                TextAlignment::Left => FpPt(content_left),
                TextAlignment::Center => FpPt(content_left + ((content_w - text_w).max(0) / 2)),
                TextAlignment::Right => FpPt(content_left + (content_w - text_w).max(0)),
                _ => FpPt(content_left),
            };
            let mut seg =
                InlineSegment::plain(l_txt.clone(), slot.bold, slot.italic, false, hex.clone());
            seg.font_family = Some(family.clone());
            lines.push(PositionedLine {
                text: l_txt,
                utf16_start: 0,
                utf16_end: 0,
                x,
                y: FpPt(top_y),
                baseline_y: FpPt(line_baseline_y),
                width: FpPt(text_w),
                target_width: FpPt(content_w / 3),
                height: FpPt(line_h),
                font_size: font_fp,
                alignment: align,
                bold: slot.bold,
                italic: slot.italic,
                underline: false,
                color_hex: hex.clone(),
                font_family: family.clone(),
                tracked_change_bar_hex: None,
                list_marker: None,
                segments: vec![seg],
                shaped: None,
            });
        }
    }

    let max_slot_font_fp = lines
        .iter()
        .map(|l| l.font_size.0)
        .max()
        .unwrap_or_else(|| FpPt::from_f32(9.0).0);
    let pad_fp = FpPt::from_f32(triad.padding_to_body_pt.max(2.0)).0;
    let rule_y = if triad.rule_thickness_pt > 0.0 {
        Some(if is_header {
            FpPt(max_bottom_baseline + pad_fp.min(FpPt::from_f32(2.5).0))
        } else {
            FpPt(min_top_y.min(band_baseline_y.0 - max_slot_font_fp) - FpPt::from_f32(1.5).0)
        })
    } else {
        None
    };

    if lines.is_empty() && rule_y.is_none() {
        return None;
    }

    Some(ResolvedHeaderFooterBand {
        is_header,
        baseline_y: band_baseline_y,
        lines,
        rule_y,
        rule_thickness: FpPt::from_f32(triad.rule_thickness_pt.max(0.5)),
        rule_color_hex: triad.rule_color.to_css_hex(),
        summary_text: summary_parts.join(" | "),
    })
}

pub fn horizontal_margins_for_page(
    page_index: usize,
    setup: &PageSetup,
    facing: &FacingPagesSpec,
) -> (PageParity, FpPt, FpPt, FpPt, FpPt) {
    let resolved = facing.resolve_horizontal_margins_q26(
        page_index,
        setup.left_margin_pt,
        setup.right_margin_pt,
    );
    (
        resolved.parity,
        FpPt(resolved.left_margin_q26.0),
        FpPt(resolved.right_margin_q26.0),
        FpPt(resolved.binding_edge_q26.0),
        FpPt(resolved.creep_adjustment_q26.0),
    )
}

pub fn section_requires_blank_parity_page(
    current_page_count: usize,
    start_kind: SectionStartKind,
    facing: &FacingPagesSpec,
) -> bool {
    if current_page_count == 0 {
        return false;
    }
    facing.requires_parity_blank_before(current_page_count, start_kind)
}

#[allow(clippy::too_many_arguments)]
pub fn finalize_page_masters_on_pages(
    pages: &mut [PageScene],
    page_section_indices: &[usize],
    page_is_blank_parity: &[bool],
    page_chapter_titles: &[String],
    sections: &[PagesSection],
    masters: &[SectionMasterSet],
    setup: &PageSetup,
    facing: &FacingPagesSpec,
    document_title: &str,
    cfg: &LayoutConfig,
) -> Vec<ResolvedPageMasterInfo> {
    let total_pages = pages.len();
    if total_pages == 0 {
        return Vec::new();
    }

    let mut sec_page_counts = vec![0u32; sections.len().max(1)];
    for &s_idx in page_section_indices.iter().take(total_pages) {
        let clamped = s_idx.min(sec_page_counts.len() - 1);
        sec_page_counts[clamped] += 1;
    }

    let mut infos = Vec::with_capacity(total_pages);
    let mut prev_sec: Option<usize> = None;
    let mut running_logical_num = 1u32;
    let mut sec_local_num = 0u32;

    for (p_idx, page) in pages.iter_mut().enumerate() {
        let s_idx = page_section_indices
            .get(p_idx)
            .copied()
            .unwrap_or(0)
            .min(sections.len().saturating_sub(1));
        let master = masters
            .get(s_idx)
            .or_else(|| masters.last())
            .cloned()
            .unwrap_or_default();
        let is_blank = page_is_blank_parity.get(p_idx).copied().unwrap_or(false);
        let is_first_of_sec = prev_sec != Some(s_idx);

        if is_first_of_sec {
            sec_local_num = 1;
            match master.numbering.start_mode {
                PageNumberStartMode::RestartAt(n) => {
                    running_logical_num = n.max(1);
                }
                PageNumberStartMode::ContinueFromPrevious => {
                    if p_idx == 0 {
                        running_logical_num = 1;
                    }
                }
            }
        } else {
            sec_local_num += 1;
        }

        let this_logical = running_logical_num;
        if !is_blank || master.numbering.count_blank_parity_pages {
            running_logical_num += 1;
        }

        let (parity, left_m, right_m, gutter, creep) =
            horizontal_margins_for_page(p_idx, setup, facing);
        page.left_margin = left_m;
        page.right_margin = right_m;

        let display_label = master.numbering.format_display_label(this_logical);
        let sec_name = sections
            .get(s_idx)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| format!("Section {}", s_idx + 1));
        let chap = page_chapter_titles.get(p_idx).cloned().unwrap_or_default();

        let ctx = SmartFieldContext {
            display_page_label: display_label.clone(),
            raw_page_number: this_logical,
            total_pages: total_pages as u32,
            section_number: (s_idx + 1) as u32,
            section_page_number: sec_local_num,
            section_page_count: sec_page_counts.get(s_idx).copied().unwrap_or(1).max(1),
            document_title: document_title.to_string(),
            section_name: sec_name,
            chapter_title: chap.clone(),
            iso_date: current_utc_iso_date(),
            author_name: String::new(),
            custom_properties: Default::default(),
        };

        let (header_band, footer_band) = if is_blank {
            (None, None)
        } else {
            let (hdr_triad_opt, ftr_triad_opt) =
                master.select_header_footer_for_page(is_first_of_sec, parity, facing.enabled);
            let hb = hdr_triad_opt.and_then(|t| {
                expand_triad_into_band(
                    t,
                    true,
                    &ctx,
                    page.width,
                    left_m,
                    right_m,
                    page.header_y,
                    cfg,
                )
            });
            let fb = ftr_triad_opt.and_then(|t| {
                expand_triad_into_band(
                    t,
                    false,
                    &ctx,
                    page.width,
                    left_m,
                    right_m,
                    page.footer_y,
                    cfg,
                )
            });
            (hb, fb)
        };

        page.header_resolved = header_band
            .as_ref()
            .map(|b| b.summary_text.clone())
            .unwrap_or_default();
        page.footer_resolved = footer_band
            .as_ref()
            .map(|b| b.summary_text.clone())
            .unwrap_or_default();

        let mut backdrop = if is_blank {
            StampedMasterBackdrop::default()
        } else {
            StampedMasterBackdrop::from_spec(&master.background)
        };
        if backdrop.border_ornament == MasterBorderOrnament::AcademicHeaderFooterRules {
            if let Some(hb) = &mut page.header_resolved.is_empty().then_some(()) {
                let _ = hb;
            }
        }
        if let Some(wm) = &mut backdrop.watermark_text {
            *wm = expand_smart_field_template(wm, &ctx);
        }

        let info = ResolvedPageMasterInfo {
            global_page_index: p_idx,
            section_index: s_idx,
            is_first_page_of_section: is_first_of_sec,
            is_blank_parity_page: is_blank,
            parity,
            left_margin: left_m,
            right_margin: right_m,
            binding_gutter: gutter,
            creep_adjustment: creep,
            logical_page_number: this_logical,
            display_page_label: display_label,
            section_page_number: sec_local_num,
            section_page_count: sec_page_counts.get(s_idx).copied().unwrap_or(1).max(1),
            chapter_title: chap,
            header_band,
            footer_band,
            backdrop,
        };
        page.master_info = Some(info.clone());
        infos.push(info);
        prev_sec = Some(s_idx);
    }

    infos
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacingSpreadSlot {
    SoloRectoRight {
        page_index: usize,
    },
    FacingPair {
        verso_left_page: usize,
        recto_right_page: usize,
    },
    SoloVersoLeft {
        page_index: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpreadLayoutPlan {
    pub facing_enabled: bool,
    pub slots: Vec<FacingSpreadSlot>,
}

impl SpreadLayoutPlan {
    pub fn build(page_count: usize, facing: &FacingPagesSpec) -> Self {
        if page_count == 0 {
            return Self {
                facing_enabled: facing.enabled,
                slots: Vec::new(),
            };
        }
        if !facing.enabled {
            let slots = (0..page_count)
                .map(|page_index| FacingSpreadSlot::SoloRectoRight { page_index })
                .collect();
            return Self {
                facing_enabled: false,
                slots,
            };
        }

        let mut slots = Vec::new();
        let mut idx = 0usize;
        if facing.start_on_recto {
            slots.push(FacingSpreadSlot::SoloRectoRight { page_index: 0 });
            idx = 1;
        }
        while idx < page_count {
            if idx + 1 < page_count {
                slots.push(FacingSpreadSlot::FacingPair {
                    verso_left_page: idx,
                    recto_right_page: idx + 1,
                });
                idx += 2;
            } else {
                slots.push(FacingSpreadSlot::SoloVersoLeft { page_index: idx });
                idx += 1;
            }
        }
        Self {
            facing_enabled: true,
            slots,
        }
    }
}

pub fn render_facing_spreads_svg(scene: &SceneGraph, facing: &FacingPagesSpec, dpi: Dpi) -> String {
    if scene.pages.is_empty() {
        return "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"/>"
            .to_string();
    }
    let plan = SpreadLayoutPlan::build(scene.pages.len(), facing);
    let pad_x = 36i32;
    let pad_top = 36i32;
    let spread_gap_y = 32i32;

    let single_w = dpi.pt_to_px_round(scene.pages[0].width);
    let single_h = dpi.pt_to_px_round(scene.pages[0].height);
    let spread_w = if plan.facing_enabled {
        single_w * 2
    } else {
        single_w
    };
    let canvas_w = spread_w + pad_x * 2;
    let canvas_h = pad_top + (plan.slots.len() as i32) * (single_h + spread_gap_y);

    let mut svg = String::with_capacity(20480 * scene.pages.len());
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" shape-rendering=\"geometricPrecision\" text-rendering=\"geometricPrecision\">\n",
        canvas_w, canvas_h, canvas_w, canvas_h
    ));
    svg.push_str("  <defs>\n");
    svg.push_str("    <filter id=\"spread-shadow\" x=\"-3%\" y=\"-2%\" width=\"106%\" height=\"106%\">\n      <feDropShadow dx=\"0\" dy=\"3\" stdDeviation=\"5\" flood-color=\"#0f172a\" flood-opacity=\"0.14\"/>\n    </filter>\n");
    svg.push_str("    <filter id=\"float-shadow\" x=\"-8%\" y=\"-8%\" width=\"118%\" height=\"120%\">\n      <feDropShadow dx=\"0\" dy=\"3\" stdDeviation=\"4\" flood-color=\"#0f172a\" flood-opacity=\"0.14\"/>\n    </filter>\n");
    svg.push_str("    <linearGradient id=\"spine-crease\" x1=\"0%\" y1=\"0%\" x2=\"100%\" y2=\"0%\">\n      <stop offset=\"0%\" stop-color=\"#0f172a\" stop-opacity=\"0.00\"/>\n      <stop offset=\"50%\" stop-color=\"#0f172a\" stop-opacity=\"0.14\"/>\n      <stop offset=\"100%\" stop-color=\"#0f172a\" stop-opacity=\"0.00\"/>\n    </linearGradient>\n");
    svg.push_str("  </defs>\n");
    svg.push_str(&format!(
        "  <rect width=\"{}\" height=\"{}\" fill=\"#e4e9f0\"/>\n",
        canvas_w, canvas_h
    ));

    let mut cur_y = pad_top;
    for slot in &plan.slots {
        match *slot {
            FacingSpreadSlot::SoloRectoRight { page_index } => {
                let ox = if plan.facing_enabled {
                    pad_x + single_w
                } else {
                    pad_x
                };
                emit_embedded_page_into_svg(&mut svg, &scene.pages[page_index], dpi, ox, cur_y);
            }
            FacingSpreadSlot::SoloVersoLeft { page_index } => {
                emit_embedded_page_into_svg(&mut svg, &scene.pages[page_index], dpi, pad_x, cur_y);
            }
            FacingSpreadSlot::FacingPair {
                verso_left_page,
                recto_right_page,
            } => {
                let spine_x = pad_x + single_w;
                emit_embedded_page_into_svg(
                    &mut svg,
                    &scene.pages[verso_left_page],
                    dpi,
                    pad_x,
                    cur_y,
                );
                emit_embedded_page_into_svg(
                    &mut svg,
                    &scene.pages[recto_right_page],
                    dpi,
                    spine_x,
                    cur_y,
                );
                svg.push_str(&format!(
                    "  <rect x=\"{}\" y=\"{}\" width=\"16\" height=\"{}\" fill=\"url(#spine-crease)\"/>\n",
                    spine_x - 8,
                    cur_y,
                    single_h
                ));
                svg.push_str(&format!(
                    "  <line x1=\"{}.5\" y1=\"{}\" x2=\"{}.5\" y2=\"{}\" stroke=\"#94a3b8\" stroke-width=\"1\"/>\n",
                    spine_x,
                    cur_y,
                    spine_x,
                    cur_y + single_h
                ));
            }
        }
        cur_y += single_h + spread_gap_y;
    }

    svg.push_str("</svg>\n");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_layout_plan_pairs_cover_and_facing_verso_recto_pages() {
        let facing = FacingPagesSpec::mirrored(72.0, 48.0, 12.0);
        let plan = SpreadLayoutPlan::build(4, &facing);
        assert!(plan.facing_enabled);
        assert_eq!(plan.slots.len(), 3);
        assert_eq!(
            plan.slots[0],
            FacingSpreadSlot::SoloRectoRight { page_index: 0 }
        );
        assert_eq!(
            plan.slots[1],
            FacingSpreadSlot::FacingPair {
                verso_left_page: 1,
                recto_right_page: 2,
            }
        );
        assert_eq!(
            plan.slots[2],
            FacingSpreadSlot::SoloVersoLeft { page_index: 3 }
        );
    }

    #[test]
    fn triad_band_positions_left_center_and_right_smart_fields() {
        let mut triad =
            HeaderFooterTriad::from_three_strings("{title}", "{section_name}", "{page}/{pages}");
        triad.rule_thickness_pt = 0.75;
        let ctx = SmartFieldContext {
            document_title: "백서".to_string(),
            section_name: "1장".to_string(),
            display_page_label: "iii".to_string(),
            total_pages: 10,
            ..SmartFieldContext::default()
        };

        let band = expand_triad_into_band(
            &triad,
            true,
            &ctx,
            FpPt::from_f32(595.28),
            FpPt::from_f32(56.0),
            FpPt::from_f32(56.0),
            FpPt::from_f32(28.0),
            &LayoutConfig::default(),
        )
        .unwrap();

        assert_eq!(band.lines.len(), 3);
        assert_eq!(band.lines[0].text, "백서");
        assert_eq!(band.lines[1].text, "1장");
        assert_eq!(band.lines[2].text, "iii/10");
        assert!(band.lines[0].x.0 < band.lines[1].x.0);
        assert!(band.lines[1].x.0 < band.lines[2].x.0);
        assert!(band.rule_y.is_some());
    }
}
