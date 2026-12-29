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

pub const MSG_TOC_INFO: u32 = 2240;
pub const MSG_TOC_ENTRY: u32 = 2241;
pub const MSG_TOC_INFO_LEGACY: u32 = 10_818;
/// Native `TSWP.TOCEntryStyleArchive` message identifier (`2026`).
#[doc(hidden)]
pub const MSG_TOC_ENTRY_STYLE: u32 = 2026;
/// Native `TSWP.TOCSettingsArchive` message identifier (`2051`).
#[doc(hidden)]
pub const MSG_TOC_SETTINGS: u32 = 2051;
pub const MSG_ENDNOTE_CONFIG: u32 = 10_012;
pub const MSG_ENDNOTE_CONFIG_LEGACY: u32 = 10_820;

const MAX_NATIVE_TOC_ENTRIES: usize = 256;
const MAX_NATIVE_TOC_STYLE_HOPS: usize = 16;

/// Decoded native `TSWP.TOCEntryStyleArchive` (`2026`) styling metadata.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NativeTocEntryStyle {
    pub id: ObjectId,
    pub name: String,
    pub identifier: String,
    pub parent: Option<ObjectId>,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f32>,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<RgbaColor>,
    pub indent_pt: Option<f32>,
    pub space_before_pt: Option<f32>,
    pub space_after_pt: Option<f32>,
    pub show_page_number: bool,
    pub leader: TocLeaderKind,
    pub right_tab_stop_pt: Option<f32>,
    pub page_number_style_id: Option<ObjectId>,
    pub page_number_bold: Option<bool>,
    pub page_number_italic: Option<bool>,
    pub page_number_color: Option<RgbaColor>,
}

/// Single style-mapping entry inside a native `TSWP.TOCSettingsArchive` (`2051`).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeTocSettingsEntry {
    pub paragraph_style_id: ObjectId,
    pub entry_style_id: Option<ObjectId>,
    pub show_in_toc: bool,
    pub show_page_number: bool,
}

/// Decoded native `TSWP.TOCSettingsArchive` (`2051`) configuration.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeTocSettings {
    pub id: ObjectId,
    pub display_name: String,
    pub scope: TocScope,
    pub entries: Vec<NativeTocSettingsEntry>,
}

/// Decodes a native `TSWP.TOCEntryStyleArchive` (`2026`) object with bounded parent inheritance.
#[doc(hidden)]
pub fn decode_toc_entry_style_2026(
    obj: &ArchiveObject,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<Option<NativeTocEntryStyle>, WireError> {
    if obj.primary_type() != Some(MSG_TOC_ENTRY_STYLE) {
        return Ok(None);
    }
    let Some(msg) = obj.primary_message() else {
        return Ok(None);
    };
    let mut name = String::new();
    let mut identifier = String::new();
    let mut parent = None;
    let mut font_family: Option<String> = None;
    let mut font_size_pt: Option<f32> = None;
    let mut bold = false;
    let mut italic = false;
    let mut color: Option<RgbaColor> = None;
    let mut indent_pt: Option<f32> = None;
    let mut space_before_pt: Option<f32> = None;
    let mut space_after_pt: Option<f32> = None;
    let mut show_page_number = true;
    let mut show_page_number_set = false;
    let mut leader = TocLeaderKind::Dots;
    let mut right_tab_stop_pt: Option<f32> = None;
    let mut page_number_style_id: Option<ObjectId> = None;

    let mut cur_msg_opt = Some(msg);
    let mut visited = Vec::with_capacity(MAX_NATIVE_TOC_STYLE_HOPS);
    visited.push(obj.id);
    for hop in 0..MAX_NATIVE_TOC_STYLE_HOPS {
        let Some(m) = cur_msg_opt else {
            break;
        };
        let para_msg = if let Some(pb) = m.get_bytes(1) {
            RawMessage::decode(pb).ok()
        } else {
            None
        };
        let style_src = para_msg.as_ref().unwrap_or(m);
        let mut next_parent: Option<ObjectId> = None;
        if let Some(sup_b) = style_src.get_bytes(1) {
            if let Ok(sup) = RawMessage::decode(sup_b) {
                if hop == 0 {
                    if let Ok(Some(n)) = sup.get_str(1) {
                        name = n.to_string();
                    }
                    if let Ok(Some(id_s)) = sup.get_str(2) {
                        identifier = id_s.to_string();
                    }
                }
                if let Some(pid) = sup.get_bytes(3).and_then(|b| decode_reference(b).ok()) {
                    if hop == 0 {
                        parent = Some(pid);
                    }
                    next_parent = Some(pid);
                }
            }
        }
        if let Some(cb) = style_src.get_bytes(11) {
            if let Ok(cm) = RawMessage::decode(cb) {
                if font_size_pt.is_none() {
                    font_size_pt = cm
                        .get_f32(3)
                        .filter(|v| v.is_finite() && *v > 1.0 && *v < 200.0);
                }
                if font_family.is_none() {
                    if let Ok(Some(fn_s)) = cm.get_str(5) {
                        if !fn_s.is_empty() {
                            font_family = Some(fn_s.to_string());
                            if fn_s.contains("Bold") {
                                bold = true;
                            }
                            if fn_s.contains("Italic") || fn_s.contains("Oblique") {
                                italic = true;
                            }
                        }
                    }
                }
                if !bold && cm.get_bool(1) == Some(true) {
                    bold = true;
                }
                if !italic && cm.get_bool(2) == Some(true) {
                    italic = true;
                }
                if color.is_none() {
                    color = cm
                        .get_bytes(7)
                        .filter(|b| !b.is_empty())
                        .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok());
                }
            }
        }
        if let Some(pb) = style_src.get_bytes(12) {
            if let Ok(pm) = RawMessage::decode(pb) {
                if indent_pt.is_none() {
                    indent_pt = pm
                        .get_f32(11)
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .or_else(|| pm.get_f32(7).filter(|v| v.is_finite() && *v >= 0.0));
                }
                if space_after_pt.is_none() {
                    space_after_pt = pm.get_f32(20).filter(|v| v.is_finite() && *v >= 0.0);
                }
                if space_before_pt.is_none() {
                    space_before_pt = pm.get_f32(21).filter(|v| v.is_finite() && *v >= 0.0);
                }
                if let Some(tabs_b) = pm.get_bytes(25).or_else(|| pm.get_bytes(22)) {
                    if let Ok(tm) = RawMessage::decode(tabs_b) {
                        let tab_entries = tm.get_all_bytes(1);
                        if !tab_entries.is_empty() {
                            let mut matched_leader = None;
                            for tb in tab_entries.into_iter().take(8) {
                                if let Ok(t) = RawMessage::decode(tb) {
                                    if right_tab_stop_pt.is_none() && t.get_varint(2) == Some(2) {
                                        if let Some(pos) = t
                                            .get_f32(1)
                                            .filter(|v| v.is_finite() && *v > 32.0 && *v < 2000.0)
                                        {
                                            right_tab_stop_pt = Some(pos);
                                        }
                                    }
                                    if let Ok(Some(ldr)) = t.get_str(3) {
                                        if ldr.contains('·') {
                                            matched_leader = Some(TocLeaderKind::MidDots);
                                        } else if ldr.contains('-') {
                                            matched_leader = Some(TocLeaderKind::Dashes);
                                        } else if ldr.contains('_') {
                                            matched_leader = Some(TocLeaderKind::SolidRule);
                                        } else if ldr.contains('.') {
                                            matched_leader = Some(TocLeaderKind::Dots);
                                        }
                                    }
                                }
                            }
                            leader = matched_leader.unwrap_or(TocLeaderKind::None);
                        }
                    }
                }
            }
        }
        if let Some(props_b) = m.get_bytes(2) {
            if let Ok(ep) = RawMessage::decode(props_b) {
                if page_number_style_id.is_none() {
                    page_number_style_id = ep.get_bytes(2).and_then(|b| decode_reference(b).ok());
                }
                if !show_page_number_set {
                    if let Some(spn) = ep.get_bool(3) {
                        show_page_number = spn;
                        show_page_number_set = true;
                    }
                }
            }
        } else if let Some(props_b) = m.get_bytes(11) {
            if let Ok(ep) = RawMessage::decode(props_b) {
                if page_number_style_id.is_none() {
                    page_number_style_id = ep.get_bytes(2).and_then(|b| decode_reference(b).ok());
                }
                if !show_page_number_set {
                    if let Some(spn) = ep.get_bool(3).or_else(|| ep.get_bool(2)) {
                        show_page_number = spn;
                        show_page_number_set = true;
                    }
                }
            }
        }
        match next_parent {
            Some(pid) if !visited.contains(&pid) => {
                visited.push(pid);
                cur_msg_opt = all_objs.get(&pid).and_then(|o| o.primary_message());
            }
            _ => break,
        }
    }

    let mut page_number_bold: Option<bool> = None;
    let mut page_number_italic: Option<bool> = None;
    let mut page_number_color: Option<RgbaColor> = None;
    if let Some(mut cur_pn_id) = page_number_style_id {
        let mut pn_visited = Vec::with_capacity(MAX_NATIVE_TOC_STYLE_HOPS);
        for _ in 0..MAX_NATIVE_TOC_STYLE_HOPS {
            if pn_visited.contains(&cur_pn_id) {
                break;
            }
            pn_visited.push(cur_pn_id);
            let Some(pn_msg) = all_objs.get(&cur_pn_id).and_then(|o| o.primary_message()) else {
                break;
            };
            if let Some(cb) = pn_msg.get_bytes(11) {
                if let Ok(cm) = RawMessage::decode(cb) {
                    if page_number_bold.is_none() {
                        page_number_bold = cm.get_bool(1);
                    }
                    if page_number_italic.is_none() {
                        page_number_italic = cm.get_bool(2);
                    }
                    if page_number_color.is_none() {
                        page_number_color = cm
                            .get_bytes(7)
                            .filter(|b| !b.is_empty())
                            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok());
                    }
                }
            }
            let next_pn = pn_msg
                .get_bytes(1)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|sup| sup.get_bytes(3).and_then(|b| decode_reference(b).ok()));
            match next_pn {
                Some(pid) => cur_pn_id = pid,
                None => break,
            }
        }
    }

    Ok(Some(NativeTocEntryStyle {
        id: obj.id,
        name,
        identifier,
        parent,
        font_family,
        font_size_pt,
        bold,
        italic,
        color,
        indent_pt,
        space_before_pt,
        space_after_pt,
        show_page_number,
        leader,
        right_tab_stop_pt,
        page_number_style_id,
        page_number_bold,
        page_number_italic,
        page_number_color,
    }))
}

/// Decodes a native `TSWP.TOCSettingsArchive` (`2051`) archive object.
#[doc(hidden)]
pub fn decode_toc_settings_2051(
    obj: &ArchiveObject,
) -> Result<Option<NativeTocSettings>, WireError> {
    if obj.primary_type() != Some(MSG_TOC_SETTINGS) {
        return Ok(None);
    }
    let Some(m) = obj.primary_message() else {
        return Ok(None);
    };
    let display_name = m.get_str(1)?.unwrap_or("").to_string();
    let scope = TocScope::from_u64(m.get_varint(2).unwrap_or(0));
    let mut entries = Vec::new();
    for eb in m.get_all_bytes(3).into_iter().take(MAX_NATIVE_TOC_ENTRIES) {
        let em = RawMessage::decode(eb)?;
        let Some(para_sid) = em.get_bytes(1).and_then(|b| decode_reference(b).ok()) else {
            continue;
        };
        let entry_style_id = em
            .get_bytes(4)
            .and_then(|b| decode_reference(b).ok())
            .or_else(|| em.get_bytes(2).and_then(|b| decode_reference(b).ok()));
        let show_in_toc = if em.get_bytes(2).is_some() {
            em.get_bool(3).unwrap_or(true)
        } else {
            em.get_bool(2).unwrap_or(true)
        };
        let show_page_number = if em.get_bytes(2).is_some() {
            true
        } else {
            em.get_bool(3).unwrap_or(true)
        };
        entries.push(NativeTocSettingsEntry {
            paragraph_style_id: para_sid,
            entry_style_id,
            show_in_toc,
            show_page_number,
        });
    }
    Ok(Some(NativeTocSettings {
        id: obj.id,
        display_name,
        scope,
        entries,
    }))
}

/// Builds a [`TocDefinition`] from decoded native `2051` settings, `2026` entry styles, and document paragraph styles.
#[doc(hidden)]
pub fn build_toc_definition_from_native_2051(
    settings: &NativeTocSettings,
    entry_styles: &BTreeMap<ObjectId, NativeTocEntryStyle>,
    para_styles: &[ParagraphStyleSummary],
) -> TocDefinition {
    let para_by_id: BTreeMap<ObjectId, &ParagraphStyleSummary> =
        para_styles.iter().map(|s| (s.id, s)).collect();
    let mut level_rules = Vec::new();
    let mut max_lvl = 1u8;
    for (idx, ent) in settings.entries.iter().enumerate() {
        if !ent.show_in_toc {
            continue;
        }
        let inferred_lvl = para_by_id
            .get(&ent.paragraph_style_id)
            .and_then(|ps| infer_style_heading_level(ps))
            .unwrap_or(idx.saturating_add(1).clamp(1, 6) as u8);
        max_lvl = max_lvl.max(inferred_lvl);
        let mut rule = TocLevelRule::default_for_level(inferred_lvl);
        if let Some(ps) = para_by_id.get(&ent.paragraph_style_id) {
            if !ps.identifier.is_empty() {
                rule.style_identifier_match = ps.identifier.clone();
            }
        }
        if let Some(es) = ent.entry_style_id.and_then(|eid| entry_styles.get(&eid)) {
            if let Some(ind) = es.indent_pt {
                rule.indent_pt = ind;
            }
            if let Some(sz) = es.font_size_pt {
                rule.font_size_pt = sz;
            }
            rule.bold = es.bold;
            rule.italic = es.italic;
            if let Some(col) = es.color {
                rule.color = col;
            }
            rule.leader = es.leader;
            if let Some(sb) = es.space_before_pt {
                rule.space_before_pt = sb;
            }
            if let Some(sa) = es.space_after_pt {
                rule.space_after_pt = sa;
            }
            if !es.show_page_number {
                rule.number_position = TocNumberPosition::Hidden;
            }
        }
        if !ent.show_page_number {
            rule.number_position = TocNumberPosition::Hidden;
        }
        if !level_rules
            .iter()
            .any(|r: &TocLevelRule| r.heading_level == rule.heading_level)
        {
            level_rules.push(rule);
        }
    }
    if level_rules.is_empty() {
        max_lvl = 3;
        for lvl in 1..=3u8 {
            level_rules.push(TocLevelRule::default_for_level(lvl));
        }
    }
    level_rules.sort_by_key(|r| r.heading_level);
    TocDefinition {
        toc_id: settings.id,
        title: if settings.display_name.is_empty() {
            "Table of Contents".to_string()
        } else {
            settings.display_name.clone()
        },
        title_font_size_pt: 16.0,
        anchor_utf16: 0,
        section_index: 0,
        canvas_page_index: None,
        canvas_rect_pt: None,
        scope: settings.scope,
        max_heading_level: max_lvl,
        include_linked_frame_headings: true,
        include_hyperlinks: true,
        level_rules,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TocScope {
    WholeDocument = 0,
    CurrentSection = 1,
    ToNextToc = 2,
}

impl TocScope {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => TocScope::CurrentSection,
            2 => TocScope::ToNextToc,
            _ => TocScope::WholeDocument,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TocLeaderKind {
    None = 0,
    Dots = 1,
    MidDots = 2,
    Dashes = 3,
    SolidRule = 4,
}

impl TocLeaderKind {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            0 => TocLeaderKind::None,
            2 => TocLeaderKind::MidDots,
            3 => TocLeaderKind::Dashes,
            4 => TocLeaderKind::SolidRule,
            _ => TocLeaderKind::Dots,
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TocNumberPosition {
    RightAlignedWithLeader = 0,
    InlineAfterTitle = 1,
    Hidden = 2,
}

impl TocNumberPosition {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => TocNumberPosition::InlineAfterTitle,
            2 => TocNumberPosition::Hidden,
            _ => TocNumberPosition::RightAlignedWithLeader,
        }
    }
}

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

    pub fn canvas_rect_q26(&self) -> Option<RectQ26> {
        self.canvas_rect_pt
            .map(|(x, y, w, h)| RectQ26::from_pt_xywh(x, y, w, h))
    }

    pub fn rule_for_level(&self, level: u8) -> Option<&TocLevelRule> {
        if level == 0 || level > self.max_heading_level {
            return None;
        }
        self.level_rules.iter().find(|r| r.heading_level == level)
    }
}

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
    pub fn display_title(&self, include_auto_prefix: bool) -> String {
        if include_auto_prefix && !self.hierarchical_prefix.is_empty() {
            format!("{} {}", self.hierarchical_prefix, self.raw_title)
        } else {
            self.raw_title.clone()
        }
    }
}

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
        let pat_ident_sp = format!("heading {}", lvl);
        let pat_name_en = format!("heading {}", lvl);
        let pat_name_ko = format!("제목 {}", lvl);
        let pat_name_ko_compact = format!("제목{}", lvl);
        if ident.contains(&pat_ident)
            || ident.contains(&pat_ident_sp)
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
            let leading_ctrl = raw_slice
                .chars()
                .take_while(|&c| c == '\u{0005}' || c == '\u{000C}' || c == '\u{0004}')
                .map(|c| c.len_utf16() as u32)
                .sum::<u32>();
            let style_u16 = u16_pos + leading_ctrl;
            let style_id = snap
                .para_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= style_u16 && r.style_id.is_some())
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
            if toc.anchor_utf16 > 0 {
                if let HeadingSourceOrigin::BodyParagraph { utf16_start, .. } = cand.origin {
                    if utf16_start < toc.anchor_utf16 {
                        return false;
                    }
                }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FootnotePlacementKind {
    PageBottomFootnote = 0,
    SectionEndnote = 1,
    DocumentEndnote = 2,
}

impl FootnotePlacementKind {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => FootnotePlacementKind::SectionEndnote,
            2 => FootnotePlacementKind::DocumentEndnote,
            _ => FootnotePlacementKind::PageBottomFootnote,
        }
    }

    pub const fn short_name(self) -> &'static str {
        match self {
            FootnotePlacementKind::PageBottomFootnote => "page-footnote",
            FootnotePlacementKind::SectionEndnote => "section-endnote",
            FootnotePlacementKind::DocumentEndnote => "document-endnote",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FootnoteNumberingRestart {
    Continuous = 0,
    RestartEachPage = 1,
    RestartEachSection = 2,
}

impl FootnoteNumberingRestart {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => FootnoteNumberingRestart::RestartEachPage,
            2 => FootnoteNumberingRestart::RestartEachSection,
            _ => FootnoteNumberingRestart::Continuous,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FootnoteMarkFormat {
    Arabic = 0,
    RomanLower = 1,
    RomanUpper = 2,
    AlphaLower = 3,
    TypographicSymbols = 4,
}

impl FootnoteMarkFormat {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => FootnoteMarkFormat::RomanLower,
            2 => FootnoteMarkFormat::RomanUpper,
            3 => FootnoteMarkFormat::AlphaLower,
            4 => FootnoteMarkFormat::TypographicSymbols,
            _ => FootnoteMarkFormat::Arabic,
        }
    }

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
    pub fn section_endnotes(heading: &str) -> Self {
        Self {
            placement: FootnotePlacementKind::SectionEndnote,
            numbering_restart: FootnoteNumberingRestart::RestartEachSection,
            endnote_heading: heading.to_string(),
            ..Self::default()
        }
    }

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

#[cfg(test)]
mod wave2_toc_tests {
    use super::*;
    use crate::MSG_CHAR_STYLE;

    #[test]
    fn toc_entry_style_2026_reads_f3_show_page_number_and_f2_page_number_style() {
        let mut pn_color = RawMessage::default();
        pn_color.set_varint(1, 1);
        pn_color.set_f32(3, 0.1);
        pn_color.set_f32(4, 0.2);
        pn_color.set_f32(5, 0.8);
        pn_color.set_f32(6, 1.0);
        let mut pn_cp = RawMessage::default();
        pn_cp.set_bool(1, true);
        pn_cp.set_bool(2, true);
        pn_cp.set_bytes(7, pn_color.encode());
        let mut pn_msg = RawMessage::default();
        pn_msg.set_bytes(11, pn_cp.encode());
        let pn_obj =
            ArchiveObject::new_single(ObjectId(801), MSG_CHAR_STYLE, vec![1, 0, 5], pn_msg);

        let mut toc_props = RawMessage::default();
        toc_props.set_bytes(2, encode_reference(ObjectId(801)));
        toc_props.set_bool(3, false);

        let mut toc_msg = RawMessage::default();
        toc_msg.set_bytes(2, toc_props.encode());
        let toc_obj =
            ArchiveObject::new_single(ObjectId(802), MSG_TOC_ENTRY_STYLE, vec![1, 0, 5], toc_msg);

        let mut all = BTreeMap::new();
        all.insert(pn_obj.id, &pn_obj);
        all.insert(toc_obj.id, &toc_obj);

        let decoded = decode_toc_entry_style_2026(&toc_obj, &all)
            .unwrap()
            .expect("decoded 2026");
        assert!(!decoded.show_page_number);
        assert_eq!(decoded.page_number_style_id, Some(ObjectId(801)));
        assert_eq!(decoded.page_number_bold, Some(true));
        assert_eq!(decoded.page_number_italic, Some(true));
        assert!(decoded.page_number_color.is_some());
    }
}
