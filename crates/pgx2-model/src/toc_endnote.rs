#![forbid(unsafe_code)]

use crate::linked_thread::LinkedTextThreadGraph;
use crate::page_master::PageNumberFormat;
use crate::rich::RgbaColor;
use crate::{BodyStorageSnapshot, ParagraphStyleSummary};
use pgx2_contracts::RectQ26;
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

/// Constant `MSG_TOC_INFO` (MSG TOC INFO).
pub const MSG_TOC_INFO: u32 = 2240;
/// Constant `MSG_TOC_ENTRY` (MSG TOC ENTRY).
pub const MSG_TOC_ENTRY: u32 = 2241;
/// Constant `MSG_TOC_INFO_LEGACY` (MSG TOC INFO LEGACY).
pub const MSG_TOC_INFO_LEGACY: u32 = 10_818;
/// Constant `MSG_ENDNOTE_CONFIG` (MSG ENDNOTE CONFIG).
pub const MSG_ENDNOTE_CONFIG: u32 = 10_012;
/// Constant `MSG_ENDNOTE_CONFIG_LEGACY` (MSG ENDNOTE CONFIG LEGACY).
pub const MSG_ENDNOTE_CONFIG_LEGACY: u32 = 10_820;

/// Enumerates `TocScope` variants for `toc_endnote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TocScope {
    WholeDocument = 0,
    CurrentSection = 1,
    ToNextToc = 2,
}

impl TocScope {
    /// Constructs `TocScope` via `from_u64`.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => TocScope::CurrentSection,
            2 => TocScope::ToNextToc,
            _ => TocScope::WholeDocument,
        }
    }
}

/// Enumerates `TocLeaderKind` variants for `toc_endnote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TocLeaderKind {
    None = 0,
    Dots = 1,
    MidDots = 2,
    Dashes = 3,
    SolidRule = 4,
}

impl TocLeaderKind {
    /// Constructs `TocLeaderKind` via `from_u64`.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            0 => TocLeaderKind::None,
            2 => TocLeaderKind::MidDots,
            3 => TocLeaderKind::Dashes,
            4 => TocLeaderKind::SolidRule,
            _ => TocLeaderKind::Dots,
        }
    }

    /// Executes `glyph_pattern` on `TocLeaderKind`.
    pub const fn glyph_pattern(self) -> &'static str {
        match self {
            TocLeaderKind::None => "",
            TocLeaderKind::Dots => ".",
            TocLeaderKind::MidDots => "·",
            TocLeaderKind::Dashes => "-",
            TocLeaderKind::SolidRule => "_",
        }
    }
}

/// Enumerates `TocNumberPosition` variants for `toc_endnote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TocNumberPosition {
    RightAlignedWithLeader = 0,
    InlineAfterTitle = 1,
    Hidden = 2,
}

impl TocNumberPosition {
    /// Constructs `TocNumberPosition` via `from_u64`.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => TocNumberPosition::InlineAfterTitle,
            2 => TocNumberPosition::Hidden,
            _ => TocNumberPosition::RightAlignedWithLeader,
        }
    }
}

/// Represents `TocLevelRule` (toc level rule) in `toc_endnote`.
#[derive(Debug, Clone, PartialEq)]
pub struct TocLevelRule {
    pub heading_level: u8,
    pub style_identifier_match: String,
    pub indent_pt: f32,
    pub font_size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: RgbaColor,
    pub leader: TocLeaderKind,
    pub number_position: TocNumberPosition,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub auto_hierarchical_number: bool,
}

impl TocLevelRule {
    /// Executes `default_for_level` on `TocLevelRule`.
    pub fn default_for_level(level: u8) -> Self {
        let lvl = level.clamp(1, 6);
        let indent_pt = ((lvl - 1) as f32) * 16.0;
        let (font_size_pt, bold, space_before_pt, space_after_pt) = match lvl {
            1 => (12.0, true, 6.0, 4.0),
            2 => (10.5, false, 2.5, 3.0),
            3 => (9.75, false, 1.5, 2.5),
            _ => (9.25, false, 1.0, 2.0),
        };
        Self {
            heading_level: lvl,
            style_identifier_match: format!("paragraph-style-heading-{}", lvl),
            indent_pt,
            font_size_pt,
            bold,
            italic: false,
            color: RgbaColor {
                r: 28,
                g: 34,
                b: 43,
                a: 255,
            },
            leader: TocLeaderKind::Dots,
            number_position: TocNumberPosition::RightAlignedWithLeader,
            space_before_pt,
            space_after_pt,
            auto_hierarchical_number: false,
        }
    }
}

/// Represents `TocDefinition` (toc definition) in `toc_endnote`.
#[derive(Debug, Clone, PartialEq)]
pub struct TocDefinition {
    pub toc_id: ObjectId,
    pub title: String,
    pub title_font_size_pt: f32,
    pub anchor_utf16: u32,
    pub section_index: usize,
    pub canvas_page_index: Option<u32>,
    pub canvas_rect_pt: Option<(f32, f32, f32, f32)>,
    pub scope: TocScope,
    pub max_heading_level: u8,
    pub include_linked_frame_headings: bool,
    pub include_hyperlinks: bool,
    pub level_rules: Vec<TocLevelRule>,
}

impl TocDefinition {
    /// Executes `standard_document_toc` on `TocDefinition`.
    pub fn standard_document_toc(toc_id: ObjectId, title: &str, anchor_utf16: u32) -> Self {
        Self {
            toc_id,
            title: title.to_string(),
            title_font_size_pt: 16.0,
            anchor_utf16,
            section_index: 0,
            canvas_page_index: None,
            canvas_rect_pt: None,
            scope: TocScope::WholeDocument,
            max_heading_level: 3,
            include_linked_frame_headings: true,
            include_hyperlinks: true,
            level_rules: vec![
                TocLevelRule::default_for_level(1),
                TocLevelRule::default_for_level(2),
                TocLevelRule::default_for_level(3),
            ],
        }
    }

    /// Executes `canvas_framed_toc` on `TocDefinition`.
    pub fn canvas_framed_toc(
        toc_id: ObjectId,
        title: &str,
        page_index: u32,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
    ) -> Self {
        let mut def = Self::standard_document_toc(toc_id, title, 0);
        def.canvas_page_index = Some(page_index);
        def.canvas_rect_pt = Some((x_pt, y_pt, width_pt.max(80.0), height_pt.max(60.0)));
        def
    }

    /// Executes `canvas_rect_q26` on `TocDefinition`.
    pub fn canvas_rect_q26(&self) -> Option<RectQ26> {
        self.canvas_rect_pt
            .map(|(x, y, w, h)| RectQ26::from_pt_xywh(x, y, w, h))
    }

    /// Executes `rule_for_level` on `TocDefinition`.
    pub fn rule_for_level(&self, level: u8) -> Option<&TocLevelRule> {
        if level == 0 || level > self.max_heading_level {
            return None;
        }
        self.level_rules.iter().find(|r| r.heading_level == level)
    }
}

/// Enumerates `HeadingSourceOrigin` variants for `toc_endnote`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadingSourceOrigin {
    BodyParagraph {
        paragraph_index: usize,
        utf16_start: u32,
    },
    LinkedThread {
        thread_id: u32,
        paragraph_index: usize,
        utf16_start: u32,
    },
}

/// Represents `TocCandidateHeading` (toc candidate heading) in `toc_endnote`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocCandidateHeading {
    pub heading_level: u8,
    pub section_index: usize,
    pub raw_title: String,
    pub hierarchical_prefix: String,
    pub anchor_id: String,
    pub origin: HeadingSourceOrigin,
}

impl TocCandidateHeading {
    /// Executes `display_title` on `TocCandidateHeading`.
    pub fn display_title(&self, include_auto_prefix: bool) -> String {
        if include_auto_prefix && !self.hierarchical_prefix.is_empty() {
            format!("{} {}", self.hierarchical_prefix, self.raw_title)
        } else {
            self.raw_title.clone()
        }
    }
}

/// Represents `TocResolvedEntry` (toc resolved entry) in `toc_endnote`.
#[derive(Debug, Clone, PartialEq)]
pub struct TocResolvedEntry {
    pub toc_id: ObjectId,
    pub entry_index: usize,
    pub heading_level: u8,
    pub display_title: String,
    pub anchor_id: String,
    pub target_page_index: usize,
    pub formatted_page_label: String,
    pub indent_pt: f32,
    pub font_size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: RgbaColor,
    pub leader: TocLeaderKind,
    pub number_position: TocNumberPosition,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
}

/// Computes or performs `infer_style_heading_level` in `toc_endnote`.
pub fn infer_style_heading_level(style: &ParagraphStyleSummary) -> Option<u8> {
    if let Some(hl) = style.heading_level {
        if (1..=6).contains(&hl) {
            return Some(hl);
        }
    }
    let ident = style.identifier.to_ascii_lowercase();
    let name = style.name.to_ascii_lowercase();
    for lvl in 1u8..=6u8 {
        let pat_ident = format!("heading-{}", lvl);
        let pat_name_en = format!("heading {}", lvl);
        let pat_name_ko = format!("제목 {}", lvl);
        let pat_name_ko_compact = format!("제목{}", lvl);
        if ident.contains(&pat_ident)
            || name == pat_name_en
            || name == pat_name_ko
            || name == pat_name_ko_compact
        {
            return Some(lvl);
        }
    }
    if name == "title" || name == "제목" {
        return Some(1);
    }
    if name == "subtitle" || name == "부제" {
        return Some(2);
    }
    None
}

/// Computes or performs `assign_hierarchical_prefixes` in `toc_endnote`.
pub fn assign_hierarchical_prefixes(candidates: &mut [TocCandidateHeading]) {
    let mut counters = [0u32; 6];
    for cand in candidates.iter_mut() {
        let idx = (cand.heading_level.clamp(1, 6) - 1) as usize;
        counters[idx] += 1;
        for slot in counters.iter_mut().skip(idx + 1) {
            *slot = 0;
        }
        let mut prefix = String::new();
        for c in counters.iter().take(idx + 1) {
            if !prefix.is_empty() {
                prefix.push('.');
            }
            let val = if *c == 0 { 1 } else { *c };
            prefix.push_str(&val.to_string());
        }
        prefix.push('.');
        cand.hierarchical_prefix = prefix;
    }
}

/// Computes or performs `harvest_toc_candidates` in `toc_endnote`.
pub fn harvest_toc_candidates(
    snap: &BodyStorageSnapshot,
    para_styles: &[ParagraphStyleSummary],
    section_utf16_starts: &[u32],
    linked_graph: Option<&LinkedTextThreadGraph>,
    include_linked_threads: bool,
) -> Vec<TocCandidateHeading> {
    let mut style_levels: BTreeMap<ObjectId, u8> = BTreeMap::new();
    for st in para_styles {
        if let Some(lvl) = infer_style_heading_level(st) {
            style_levels.insert(st.id, lvl);
        }
    }

    let mut out = Vec::new();
    let mut byte_start = 0usize;
    let mut u16_start = 0u32;
    let mut cur_u16 = 0u32;
    let mut p_idx = 0usize;

    let push_body_para =
        |p_idx: usize, u16_pos: u32, raw_slice: &str, out: &mut Vec<TocCandidateHeading>| {
            let cleaned: String = raw_slice
                .chars()
                .filter(|&c| c != '\u{FFFC}' && c != '\u{0004}' && c != '\u{000E}' && c >= ' ')
                .collect();
            let trimmed = cleaned.trim();
            if trimmed.is_empty() {
                return;
            }
            let style_id = snap
                .para_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= u16_pos && r.style_id.is_some())
                .and_then(|r| r.style_id);
            let Some(sid) = style_id else {
                return;
            };
            let Some(&lvl) = style_levels.get(&sid) else {
                return;
            };
            let sec_idx = section_utf16_starts
                .iter()
                .enumerate()
                .rev()
                .find(|(_, &st)| st <= u16_pos)
                .map(|(i, _)| i)
                .unwrap_or(0);
            out.push(TocCandidateHeading {
                heading_level: lvl,
                section_index: sec_idx,
                raw_title: trimmed.to_string(),
                hierarchical_prefix: String::new(),
                anchor_id: format!("pgx2-h-b{}-u{}", p_idx, u16_pos),
                origin: HeadingSourceOrigin::BodyParagraph {
                    paragraph_index: p_idx,
                    utf16_start: u16_pos,
                },
            });
        };

    for (b_idx, ch) in snap.text.char_indices() {
        if ch == '\n' {
            push_body_para(p_idx, u16_start, &snap.text[byte_start..b_idx], &mut out);
            p_idx += 1;
            cur_u16 += 1;
            u16_start = cur_u16;
            byte_start = b_idx + 1;
        } else {
            cur_u16 += ch.len_utf16() as u32;
        }
    }
    push_body_para(p_idx, u16_start, &snap.text[byte_start..], &mut out);

    if include_linked_threads {
        if let Some(graph) = linked_graph {
            for (&tid, story) in &graph.stories {
                let first_page = graph
                    .ordered_frames_for_thread(tid)
                    .first()
                    .map(|f| f.page_index as usize)
                    .unwrap_or(0);
                for pv in story.paragraphs() {
                    if let Some(lvl) = pv.style.heading_level {
                        let trimmed = pv.text.trim();
                        if !trimmed.is_empty() && (1..=6).contains(&lvl) {
                            out.push(TocCandidateHeading {
                                heading_level: lvl,
                                section_index: first_page,
                                raw_title: trimmed.to_string(),
                                hierarchical_prefix: String::new(),
                                anchor_id: format!("pgx2-h-t{}-p{}", tid, pv.paragraph_index),
                                origin: HeadingSourceOrigin::LinkedThread {
                                    thread_id: tid,
                                    paragraph_index: pv.paragraph_index,
                                    utf16_start: pv.utf16_start,
                                },
                            });
                        }
                    }
                }
            }
        }
    }

    assign_hierarchical_prefixes(&mut out);
    out
}

/// Computes or performs `filter_candidates_for_toc` in `toc_endnote`.
pub fn filter_candidates_for_toc<'a>(
    toc: &TocDefinition,
    all_tocs: &[TocDefinition],
    candidates: &'a [TocCandidateHeading],
) -> Vec<&'a TocCandidateHeading> {
    let next_toc_u16 = all_tocs
        .iter()
        .filter(|other| other.toc_id != toc.toc_id && other.anchor_utf16 > toc.anchor_utf16)
        .map(|other| other.anchor_utf16)
        .min();

    candidates
        .iter()
        .filter(|cand| {
            if toc.rule_for_level(cand.heading_level).is_none() {
                return false;
            }
            if !toc.include_linked_frame_headings
                && matches!(cand.origin, HeadingSourceOrigin::LinkedThread { .. })
            {
                return false;
            }
            match toc.scope {
                TocScope::WholeDocument => true,
                TocScope::CurrentSection => cand.section_index == toc.section_index,
                TocScope::ToNextToc => match cand.origin {
                    HeadingSourceOrigin::BodyParagraph { utf16_start, .. } => {
                        utf16_start >= toc.anchor_utf16
                            && next_toc_u16.map(|lim| utf16_start < lim).unwrap_or(true)
                    }
                    HeadingSourceOrigin::LinkedThread { .. } => toc.include_linked_frame_headings,
                },
            }
        })
        .collect()
}

/// Enumerates `FootnotePlacementKind` variants for `toc_endnote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FootnotePlacementKind {
    PageBottomFootnote = 0,
    SectionEndnote = 1,
    DocumentEndnote = 2,
}

impl FootnotePlacementKind {
    /// Constructs `FootnotePlacementKind` via `from_u64`.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => FootnotePlacementKind::SectionEndnote,
            2 => FootnotePlacementKind::DocumentEndnote,
            _ => FootnotePlacementKind::PageBottomFootnote,
        }
    }

    /// Executes `short_name` on `FootnotePlacementKind`.
    pub const fn short_name(self) -> &'static str {
        match self {
            FootnotePlacementKind::PageBottomFootnote => "page-footnote",
            FootnotePlacementKind::SectionEndnote => "section-endnote",
            FootnotePlacementKind::DocumentEndnote => "document-endnote",
        }
    }
}

/// Enumerates `FootnoteNumberingRestart` variants for `toc_endnote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FootnoteNumberingRestart {
    Continuous = 0,
    RestartEachPage = 1,
    RestartEachSection = 2,
}

impl FootnoteNumberingRestart {
    /// Constructs `FootnoteNumberingRestart` via `from_u64`.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => FootnoteNumberingRestart::RestartEachPage,
            2 => FootnoteNumberingRestart::RestartEachSection,
            _ => FootnoteNumberingRestart::Continuous,
        }
    }
}

/// Enumerates `FootnoteMarkFormat` variants for `toc_endnote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FootnoteMarkFormat {
    Arabic = 0,
    RomanLower = 1,
    RomanUpper = 2,
    AlphaLower = 3,
    TypographicSymbols = 4,
}

impl FootnoteMarkFormat {
    /// Constructs `FootnoteMarkFormat` via `from_u64`.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => FootnoteMarkFormat::RomanLower,
            2 => FootnoteMarkFormat::RomanUpper,
            3 => FootnoteMarkFormat::AlphaLower,
            4 => FootnoteMarkFormat::TypographicSymbols,
            _ => FootnoteMarkFormat::Arabic,
        }
    }

    /// Executes `format_mark` on `FootnoteMarkFormat`.
    pub fn format_mark(self, number: u32) -> String {
        let n = number.max(1);
        match self {
            FootnoteMarkFormat::Arabic => PageNumberFormat::Arabic.format_number(n),
            FootnoteMarkFormat::RomanLower => PageNumberFormat::RomanLower.format_number(n),
            FootnoteMarkFormat::RomanUpper => PageNumberFormat::RomanUpper.format_number(n),
            FootnoteMarkFormat::AlphaLower => PageNumberFormat::AlphaLower.format_number(n),
            FootnoteMarkFormat::TypographicSymbols => {
                const SYMBOLS: &[char] = &['*', '†', '‡', '§', '‖', '¶'];
                let idx = ((n - 1) as usize) % SYMBOLS.len();
                let repeats = ((n - 1) as usize) / SYMBOLS.len() + 1;
                std::iter::repeat_n(SYMBOLS[idx], repeats).collect()
            }
        }
    }
}

/// Represents `FootnoteLayoutPolicy` (footnote layout policy) in `toc_endnote`.
#[derive(Debug, Clone, PartialEq)]
pub struct FootnoteLayoutPolicy {
    pub config_id: ObjectId,
    pub placement: FootnotePlacementKind,
    pub numbering_restart: FootnoteNumberingRestart,
    pub mark_format: FootnoteMarkFormat,
    pub start_number: u32,
    pub max_page_height_ratio: f32,
    pub allow_cross_page_split: bool,
    pub separator_rule_width_pt: f32,
    pub continuation_rule_width_pt: f32,
    pub continuation_notice: String,
    pub endnote_heading: String,
    pub font_size_pt: f32,
    pub line_gap_pt: f32,
}

impl Default for FootnoteLayoutPolicy {
    fn default() -> Self {
        Self {
            config_id: ObjectId(7),
            placement: FootnotePlacementKind::PageBottomFootnote,
            numbering_restart: FootnoteNumberingRestart::Continuous,
            mark_format: FootnoteMarkFormat::Arabic,
            start_number: 1,
            max_page_height_ratio: 0.45,
            allow_cross_page_split: true,
            separator_rule_width_pt: 132.0,
            continuation_rule_width_pt: 420.0,
            continuation_notice: "(계속)".to_string(),
            endnote_heading: "미주".to_string(),
            font_size_pt: 9.0,
            line_gap_pt: 3.0,
        }
    }
}

impl FootnoteLayoutPolicy {
    /// Executes `section_endnotes` on `FootnoteLayoutPolicy`.
    pub fn section_endnotes(heading: &str) -> Self {
        Self {
            placement: FootnotePlacementKind::SectionEndnote,
            numbering_restart: FootnoteNumberingRestart::RestartEachSection,
            endnote_heading: heading.to_string(),
            ..Self::default()
        }
    }

    /// Executes `document_endnotes` on `FootnoteLayoutPolicy`.
    pub fn document_endnotes(heading: &str) -> Self {
        Self {
            placement: FootnotePlacementKind::DocumentEndnote,
            numbering_restart: FootnoteNumberingRestart::Continuous,
            endnote_heading: heading.to_string(),
            ..Self::default()
        }
    }
}

fn encode_toc_rule_msg(rule: &TocLevelRule) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, rule.heading_level as u64);
    if !rule.style_identifier_match.is_empty() {
        m.set_str(2, &rule.style_identifier_match);
    }
    m.set_f32(3, rule.indent_pt);
    m.set_f32(4, rule.font_size_pt);
    if rule.bold {
        m.set_bool(5, true);
    }
    if rule.italic {
        m.set_bool(6, true);
    }
    m.set_bytes(7, rule.color.to_tsp_color_bytes());
    m.set_varint(8, rule.leader as u64);
    m.set_varint(9, rule.number_position as u64);
    m.set_f32(10, rule.space_before_pt);
    m.set_f32(11, rule.space_after_pt);
    if rule.auto_hierarchical_number {
        m.set_bool(12, true);
    }
    m.encode()
}

fn decode_toc_rule_msg(bytes: &[u8]) -> Result<TocLevelRule, WireError> {
    let m = RawMessage::decode(bytes)?;
    let lvl = (m.get_varint(1).unwrap_or(1) as u8).clamp(1, 6);
    let def = TocLevelRule::default_for_level(lvl);
    Ok(TocLevelRule {
        heading_level: lvl,
        style_identifier_match: m
            .get_str(2)?
            .unwrap_or(&def.style_identifier_match)
            .to_string(),
        indent_pt: m.get_f32(3).unwrap_or(def.indent_pt),
        font_size_pt: m.get_f32(4).unwrap_or(def.font_size_pt),
        bold: m.get_bool(5).unwrap_or(def.bold),
        italic: m.get_bool(6).unwrap_or(false),
        color: m
            .get_bytes(7)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
            .unwrap_or(def.color),
        leader: TocLeaderKind::from_u64(m.get_varint(8).unwrap_or(1)),
        number_position: TocNumberPosition::from_u64(m.get_varint(9).unwrap_or(0)),
        space_before_pt: m.get_f32(10).unwrap_or(def.space_before_pt),
        space_after_pt: m.get_f32(11).unwrap_or(def.space_after_pt),
        auto_hierarchical_number: m.get_bool(12).unwrap_or(false),
    })
}

/// Computes or performs `encode_toc_definition_object` in `toc_endnote`.
pub fn encode_toc_definition_object(toc: &TocDefinition) -> ArchiveObject {
    let mut m = RawMessage::default();
    if !toc.title.is_empty() {
        m.set_str(1, &toc.title);
    }
    m.set_f32(2, toc.title_font_size_pt);
    m.set_varint(3, toc.anchor_utf16 as u64);
    m.set_varint(4, toc.section_index as u64);
    if let Some(pidx) = toc.canvas_page_index {
        m.set_varint(5, pidx as u64);
    }
    if let Some((x, y, w, h)) = toc.canvas_rect_pt {
        let mut rm = RawMessage::default();
        rm.set_f32(1, x);
        rm.set_f32(2, y);
        rm.set_f32(3, w);
        rm.set_f32(4, h);
        m.set_bytes(6, rm.encode());
    }
    m.set_varint(7, toc.scope as u64);
    m.set_varint(8, toc.max_heading_level as u64);
    m.set_bool(9, toc.include_linked_frame_headings);
    m.set_bool(10, toc.include_hyperlinks);
    let rules: Vec<Vec<u8>> = toc.level_rules.iter().map(encode_toc_rule_msg).collect();
    if !rules.is_empty() {
        m.replace_repeated_bytes(11, rules);
    }
    ArchiveObject::new_single(toc.toc_id, MSG_TOC_INFO, vec![1, 0, 5], m)
}

/// Computes or performs `decode_toc_definition_object` in `toc_endnote`.
pub fn decode_toc_definition_object(
    obj: &ArchiveObject,
) -> Result<Option<TocDefinition>, WireError> {
    if !matches!(obj.primary_type(), Some(MSG_TOC_INFO | MSG_TOC_INFO_LEGACY)) {
        return Ok(None);
    }
    let Some(m) = obj.primary_message() else {
        return Ok(None);
    };
    let canvas_rect_pt = match m.get_bytes(6) {
        Some(rb) => {
            let rm = RawMessage::decode(rb)?;
            Some((
                rm.get_f32(1).unwrap_or(56.0),
                rm.get_f32(2).unwrap_or(56.0),
                rm.get_f32(3).unwrap_or(480.0),
                rm.get_f32(4).unwrap_or(320.0),
            ))
        }
        None => None,
    };
    let mut level_rules = Vec::new();
    for rb in m.get_all_bytes(11) {
        level_rules.push(decode_toc_rule_msg(rb)?);
    }
    let max_heading_level = (m.get_varint(8).unwrap_or(3) as u8).clamp(1, 6);
    if level_rules.is_empty() {
        for lvl in 1..=max_heading_level {
            level_rules.push(TocLevelRule::default_for_level(lvl));
        }
    }
    let title = match m.get_str(1) {
        Ok(Some(s)) => s.to_string(),
        _ => String::new(),
    };
    Ok(Some(TocDefinition {
        toc_id: obj.id,
        title,
        title_font_size_pt: m.get_f32(2).unwrap_or(16.0),
        anchor_utf16: m.get_varint(3).unwrap_or(0) as u32,
        section_index: m.get_varint(4).unwrap_or(0) as usize,
        canvas_page_index: m.get_varint(5).map(|v| v as u32),
        canvas_rect_pt,
        scope: TocScope::from_u64(m.get_varint(7).unwrap_or(0)),
        max_heading_level,
        include_linked_frame_headings: m.get_bool(9).unwrap_or(true),
        include_hyperlinks: m.get_bool(10).unwrap_or(true),
        level_rules,
    }))
}

/// Computes or performs `write_footnote_policy_into_settings_msg` in `toc_endnote`.
pub fn write_footnote_policy_into_settings_msg(
    settings_msg: &mut RawMessage,
    policy: &FootnoteLayoutPolicy,
) {
    let apple_kind: u64 = match policy.placement {
        FootnotePlacementKind::PageBottomFootnote => 0,
        FootnotePlacementKind::DocumentEndnote => 1,
        FootnotePlacementKind::SectionEndnote => 2,
    };
    let apple_fmt: u64 = match policy.mark_format {
        FootnoteMarkFormat::Arabic => 0,
        FootnoteMarkFormat::RomanLower => 1,
        FootnoteMarkFormat::TypographicSymbols => 2,
        FootnoteMarkFormat::RomanUpper => 3,
        FootnoteMarkFormat::AlphaLower => 4,
    };
    settings_msg.set_varint(30, apple_kind);
    settings_msg.set_varint(31, apple_fmt);
    settings_msg.set_varint(32, policy.numbering_restart as u64);
    settings_msg.set_varint(33, policy.line_gap_pt.round().max(1.0) as u64);
    settings_msg.set_varint(34, policy.start_number.max(1) as u64);
    settings_msg.set_f32(35, policy.max_page_height_ratio);
    settings_msg.set_bool(36, policy.allow_cross_page_split);
    settings_msg.set_f32(37, policy.separator_rule_width_pt);
    settings_msg.set_f32(38, policy.continuation_rule_width_pt);
    if !policy.continuation_notice.is_empty() {
        settings_msg.set_str(39, &policy.continuation_notice);
    }
    if !policy.endnote_heading.is_empty() {
        settings_msg.set_str(40, &policy.endnote_heading);
    }
    settings_msg.set_f32(41, policy.font_size_pt);
    settings_msg.set_f32(42, policy.line_gap_pt);
}

/// Computes or performs `decode_footnote_policy_from_settings_msg` in `toc_endnote`.
pub fn decode_footnote_policy_from_settings_msg(
    id: ObjectId,
    m: &RawMessage,
) -> Result<FootnoteLayoutPolicy, WireError> {
    let def = FootnoteLayoutPolicy::default();
    let placement = match m.get_varint(30).unwrap_or(0) {
        1 => FootnotePlacementKind::DocumentEndnote,
        2 => FootnotePlacementKind::SectionEndnote,
        _ => FootnotePlacementKind::PageBottomFootnote,
    };
    let mark_format = match m.get_varint(31).unwrap_or(0) {
        1 => FootnoteMarkFormat::RomanLower,
        2 => FootnoteMarkFormat::TypographicSymbols,
        3 => FootnoteMarkFormat::RomanUpper,
        4 => FootnoteMarkFormat::AlphaLower,
        _ => FootnoteMarkFormat::Arabic,
    };
    let numbering_restart = FootnoteNumberingRestart::from_u64(m.get_varint(32).unwrap_or(0));
    let gap_pt = m
        .get_f32(42)
        .or_else(|| m.get_varint(33).map(|v| v as f32))
        .unwrap_or(def.line_gap_pt);
    Ok(FootnoteLayoutPolicy {
        config_id: id,
        placement,
        numbering_restart,
        mark_format,
        start_number: (m.get_varint(34).unwrap_or(1) as u32).max(1),
        max_page_height_ratio: m
            .get_f32(35)
            .unwrap_or(def.max_page_height_ratio)
            .clamp(0.15, 0.85),
        allow_cross_page_split: m.get_bool(36).unwrap_or(true),
        separator_rule_width_pt: m.get_f32(37).unwrap_or(def.separator_rule_width_pt),
        continuation_rule_width_pt: m.get_f32(38).unwrap_or(def.continuation_rule_width_pt),
        continuation_notice: m
            .get_str(39)?
            .unwrap_or(&def.continuation_notice)
            .to_string(),
        endnote_heading: m.get_str(40)?.unwrap_or(&def.endnote_heading).to_string(),
        font_size_pt: m.get_f32(41).unwrap_or(def.font_size_pt),
        line_gap_pt: gap_pt,
    })
}

/// Computes or performs `encode_footnote_policy_object` in `toc_endnote`.
pub fn encode_footnote_policy_object(policy: &FootnoteLayoutPolicy) -> ArchiveObject {
    let mut m = RawMessage::default();
    m.set_bool(1, true);
    write_footnote_policy_into_settings_msg(&mut m, policy);
    let cid = if policy.config_id.0 == 0 {
        ObjectId(7)
    } else {
        policy.config_id
    };
    let _ = encode_reference(cid);
    ArchiveObject::new_single(cid, MSG_ENDNOTE_CONFIG, vec![1, 0, 5], m)
}

/// Computes or performs `decode_footnote_policy_object` in `toc_endnote`.
pub fn decode_footnote_policy_object(
    obj: &ArchiveObject,
) -> Result<Option<FootnoteLayoutPolicy>, WireError> {
    let _ = decode_reference;
    if obj.primary_type() == Some(MSG_ENDNOTE_CONFIG) {
        let Some(m) = obj.primary_message() else {
            return Ok(None);
        };
        if m.get_varint(30).is_none()
            && m.get_varint(31).is_none()
            && m.get_varint(32).is_none()
            && m.get_f32(41).is_none()
        {
            return Ok(Some(FootnoteLayoutPolicy {
                config_id: obj.id,
                ..FootnoteLayoutPolicy::default()
            }));
        }
        return decode_footnote_policy_from_settings_msg(obj.id, m).map(Some);
    }
    if obj.primary_type() != Some(MSG_ENDNOTE_CONFIG_LEGACY) {
        return Ok(None);
    }
    let Some(m) = obj.primary_message() else {
        return Ok(None);
    };
    let def = FootnoteLayoutPolicy::default();
    Ok(Some(FootnoteLayoutPolicy {
        config_id: obj.id,
        placement: FootnotePlacementKind::from_u64(m.get_varint(1).unwrap_or(0)),
        numbering_restart: FootnoteNumberingRestart::from_u64(m.get_varint(2).unwrap_or(0)),
        mark_format: FootnoteMarkFormat::from_u64(m.get_varint(3).unwrap_or(0)),
        start_number: (m.get_varint(4).unwrap_or(1) as u32).max(1),
        max_page_height_ratio: m
            .get_f32(5)
            .unwrap_or(def.max_page_height_ratio)
            .clamp(0.15, 0.85),
        allow_cross_page_split: m.get_bool(6).unwrap_or(true),
        separator_rule_width_pt: m.get_f32(7).unwrap_or(def.separator_rule_width_pt),
        continuation_rule_width_pt: m.get_f32(8).unwrap_or(def.continuation_rule_width_pt),
        continuation_notice: m
            .get_str(9)?
            .unwrap_or(&def.continuation_notice)
            .to_string(),
        endnote_heading: m.get_str(10)?.unwrap_or(&def.endnote_heading).to_string(),
        font_size_pt: m.get_f32(11).unwrap_or(def.font_size_pt),
        line_gap_pt: m.get_f32(12).unwrap_or(def.line_gap_pt),
    }))
}
