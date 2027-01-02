#![forbid(unsafe_code)]

use crate::rich::RgbaColor;
use crate::{MSG_COLUMN_STYLE, MSG_SECTION};
use pgx2_contracts::SecurityBudget;
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::{BTreeMap, BTreeSet};

pub const SECTION_BREAK_CHAR: char = '\u{0004}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionStartKind {
    ContinuousSamePage = 0,
    NextPage = 1,
    OddPage = 2,
    EvenPage = 3,
}

impl SectionStartKind {
    pub fn from_u64(v: u64) -> Self {
        match v {
            0 => SectionStartKind::ContinuousSamePage,
            2 => SectionStartKind::OddPage,
            3 => SectionStartKind::EvenPage,
            _ => SectionStartKind::NextPage,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ColumnLayoutSpec {
    Equal {
        count: u32,
        gap_pt: f32,
    },
    NonEqual {
        widths_pt: Vec<f32>,
        gaps_pt: Vec<f32>,
    },
}

impl Default for ColumnLayoutSpec {
    fn default() -> Self {
        ColumnLayoutSpec::Equal {
            count: 1,
            gap_pt: 0.0,
        }
    }
}

impl ColumnLayoutSpec {
    pub fn single() -> Self {
        Self::default()
    }

    pub fn equal(count: u32, gap_pt: f32) -> Self {
        let c = count.clamp(1, 8);
        let g = if c > 1 { gap_pt.max(0.0) } else { 0.0 };
        ColumnLayoutSpec::Equal {
            count: c,
            gap_pt: g,
        }
    }

    pub fn column_count(&self) -> usize {
        match self {
            ColumnLayoutSpec::Equal { count, .. } => (*count as usize).max(1),
            ColumnLayoutSpec::NonEqual { widths_pt, .. } => widths_pt.len().max(1),
        }
    }

    pub fn resolve_columns_q26(&self, total_avail_q26: i32, scale_q26: i32) -> Vec<(i32, i32)> {
        match self {
            ColumnLayoutSpec::Equal { count, gap_pt } => {
                let n = (*count as usize).max(1);
                if n == 1 {
                    return vec![(0, total_avail_q26)];
                }
                let gap_q26 = if *gap_pt > 0.0 && *gap_pt < 1.0 {
                    ((*gap_pt) * (total_avail_q26 as f32)).round() as i32
                } else {
                    ((*gap_pt) * (scale_q26 as f32)).round() as i32
                };
                let total_gaps = gap_q26 * ((n as i32) - 1);
                let usable = (total_avail_q26 - total_gaps).max((n as i32) * scale_q26 * 24);
                let base_w = usable / (n as i32);
                let rem = usable - base_w * (n as i32);
                let mut out = Vec::with_capacity(n);
                let mut cur_x = 0i32;
                for i in 0..n {
                    let extra = if (i as i32) < rem { 1 } else { 0 };
                    let w = base_w + extra;
                    out.push((cur_x, w));
                    cur_x += w + gap_q26;
                }
                out
            }
            ColumnLayoutSpec::NonEqual { widths_pt, gaps_pt } => {
                if widths_pt.is_empty() {
                    return vec![(0, total_avail_q26)];
                }
                let n = widths_pt.len();
                let raw_w_sum: f32 = widths_pt.iter().copied().sum();
                let raw_g_sum: f32 = gaps_pt.iter().take(n.saturating_sub(1)).copied().sum();
                let total_raw_q26 = ((raw_w_sum + raw_g_sum) * (scale_q26 as f32)).round() as i32;
                let ratio =
                    if total_raw_q26 > 0 && (total_raw_q26 - total_avail_q26).abs() > scale_q26 {
                        (total_avail_q26 as f32) / (total_raw_q26 as f32)
                    } else {
                        1.0
                    };
                let mut out = Vec::with_capacity(n);
                let mut cur_x = 0i32;
                for (i, &w_pt) in widths_pt.iter().enumerate().take(n) {
                    let w_q26 =
                        ((w_pt * ratio * (scale_q26 as f32)).round() as i32).max(scale_q26 * 24);
                    out.push((cur_x, w_q26));
                    let g_pt = gaps_pt.get(i).copied().unwrap_or(18.0);
                    let g_q26 = (g_pt * ratio * (scale_q26 as f32)).round() as i32;
                    cur_x += w_q26 + g_q26;
                }
                if let Some(last) = out.last_mut() {
                    let end_diff = total_avail_q26 - (last.0 + last.1);
                    if end_diff.abs() <= scale_q26 * 2 && last.1 + end_diff >= scale_q26 * 24 {
                        last.1 += end_diff;
                    }
                }
                out
            }
        }
    }

    pub fn encode_columns_archive(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        match self {
            ColumnLayoutSpec::Equal { count, gap_pt } => {
                let mut eq = RawMessage::default();
                eq.set_varint(1, (*count).max(1) as u64);
                if *count > 1 {
                    eq.set_f32(2, *gap_pt);
                }
                msg.set_bytes(1, eq.encode());
            }
            ColumnLayoutSpec::NonEqual { widths_pt, gaps_pt } => {
                let mut neq = RawMessage::default();
                let first_w = widths_pt.first().copied().unwrap_or(200.0);
                neq.set_f32(1, first_w);
                let mut pairs = Vec::new();
                for (i, &w) in widths_pt.iter().enumerate().skip(1) {
                    let g = gaps_pt.get(i - 1).copied().unwrap_or(18.0);
                    let mut gw = RawMessage::default();
                    gw.set_f32(1, g);
                    gw.set_f32(2, w);
                    pairs.push(gw.encode());
                }
                if !pairs.is_empty() {
                    neq.replace_repeated_bytes(2, pairs);
                }
                msg.set_bytes(2, neq.encode());
            }
        }
        msg.encode()
    }

    pub fn decode_columns_archive(bytes: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(bytes)?;
        if let Some(neq_b) = msg.get_bytes(2) {
            let neq = RawMessage::decode(neq_b)?;
            let mut widths = vec![neq.get_f32(1).unwrap_or(200.0)];
            let mut gaps = Vec::new();
            for gw_b in neq.get_all_bytes(2) {
                let gw = RawMessage::decode(gw_b)?;
                gaps.push(gw.get_f32(1).unwrap_or(18.0));
                widths.push(gw.get_f32(2).unwrap_or(200.0));
            }
            return Ok(ColumnLayoutSpec::NonEqual {
                widths_pt: widths,
                gaps_pt: gaps,
            });
        }
        if let Some(eq_b) = msg.get_bytes(1) {
            let eq = RawMessage::decode(eq_b)?;
            let cnt = eq.get_varint(1).unwrap_or(1).max(1) as u32;
            let gap = eq.get_f32(2).unwrap_or(if cnt > 1 { 18.0 } else { 0.0 });
            return Ok(ColumnLayoutSpec::Equal {
                count: cnt,
                gap_pt: gap,
            });
        }
        Ok(ColumnLayoutSpec::default())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnStyleSummary {
    pub id: ObjectId,
    pub name: String,
    pub identifier: String,
    pub parent: Option<ObjectId>,
    pub continuous: bool,
    pub columns: ColumnLayoutSpec,
    pub show_column_rule: bool,
}

pub fn build_column_style_object(
    id: ObjectId,
    stylesheet_id: ObjectId,
    name: &str,
    identifier: &str,
    continuous: bool,
    columns: &ColumnLayoutSpec,
    show_column_rule: bool,
) -> ArchiveObject {
    let mut sup = RawMessage::default();
    if !name.is_empty() {
        sup.set_str(1, name);
    }
    if !identifier.is_empty() {
        sup.set_str(2, identifier);
    }
    sup.set_bytes(5, encode_reference(stylesheet_id));

    let mut props = RawMessage::default();
    props.set_bool(1, continuous);
    props.set_bytes(7, columns.encode_columns_archive());
    if show_column_rule {
        props.set_bool(13, true);
    }

    let mut msg = RawMessage::default();
    msg.set_bytes(1, sup.encode());
    msg.set_varint(10, 3);
    msg.set_bytes(11, props.encode());
    ArchiveObject::new_single(id, MSG_COLUMN_STYLE, vec![1, 0, 5], msg)
}

pub fn decode_column_styles_resolved(
    objs: &[&ArchiveObject],
) -> Result<BTreeMap<ObjectId, ColumnStyleSummary>, WireError> {
    let mut raw_cols: BTreeMap<ObjectId, Option<ColumnLayoutSpec>> = BTreeMap::new();
    let mut clear_cols: BTreeMap<ObjectId, bool> = BTreeMap::new();
    let mut raw_cont: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
    let mut raw_rule: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
    let mut map: BTreeMap<ObjectId, ColumnStyleSummary> = BTreeMap::new();

    for obj in objs
        .iter()
        .filter(|o| o.primary_type() == Some(MSG_COLUMN_STYLE))
    {
        if map.contains_key(&obj.id) {
            continue;
        }
        if let Some(msg) = obj.primary_message() {
            let sup = match msg.get_bytes(1) {
                Some(b) => RawMessage::decode(b)?,
                None => RawMessage::default(),
            };
            let props = match msg.get_bytes(11) {
                Some(b) => RawMessage::decode(b)?,
                None => RawMessage::default(),
            };
            let parent = match sup.get_bytes(3) {
                Some(b) => Some(decode_reference(b)?),
                None => None,
            };
            let cols_opt = match props.get_bytes(7) {
                Some(b) => Some(ColumnLayoutSpec::decode_columns_archive(b)?),
                None => None,
            };
            let cols_null = props.get_bool(6) == Some(true) && cols_opt.is_none();
            let cont_opt = props.get_bool(1);
            let rule_opt = props.get_bool(13);

            raw_cols.insert(obj.id, cols_opt.clone());
            clear_cols.insert(obj.id, cols_null);
            raw_cont.insert(obj.id, cont_opt);
            raw_rule.insert(obj.id, rule_opt);

            map.insert(
                obj.id,
                ColumnStyleSummary {
                    id: obj.id,
                    name: sup.get_str(1)?.unwrap_or("").to_string(),
                    identifier: sup.get_str(2)?.unwrap_or("").to_string(),
                    parent,
                    continuous: cont_opt.unwrap_or(true),
                    columns: cols_opt.unwrap_or_default(),
                    show_column_rule: rule_opt.unwrap_or(false),
                },
            );
        }
    }

    let max_hops = SecurityBudget::strict_default().max_idref_hops();
    let snapshot = map.clone();
    for (id, entry) in map.iter_mut() {
        let mut has_cols = raw_cols.get(id).and_then(|c| c.as_ref()).is_some()
            || *clear_cols.get(id).unwrap_or(&false);
        let mut has_cont = raw_cont.get(id).copied().flatten().is_some();
        let mut has_rule = raw_rule.get(id).copied().flatten().is_some();
        let mut cur = entry.parent;
        let mut hops = 0usize;
        let mut visited = BTreeSet::new();
        visited.insert(*id);
        while let Some(pid) = cur {
            if hops >= max_hops || !visited.insert(pid) {
                break;
            }
            if let Some(p) = snapshot.get(&pid) {
                if !has_cols {
                    if let Some(pc) = raw_cols.get(&pid).and_then(|c| c.as_ref()) {
                        entry.columns = pc.clone();
                        has_cols = true;
                    } else if *clear_cols.get(&pid).unwrap_or(&false) {
                        has_cols = true;
                    }
                }
                if !has_cont {
                    if let Some(pcont) = raw_cont.get(&pid).copied().flatten() {
                        entry.continuous = pcont;
                        has_cont = true;
                    }
                }
                if !has_rule {
                    if let Some(prule) = raw_rule.get(&pid).copied().flatten() {
                        entry.show_column_rule = prule;
                        has_rule = true;
                    }
                }
                if entry.name.is_empty() && !p.name.is_empty() {
                    entry.name = p.name.clone();
                }
                if entry.identifier.is_empty() && !p.identifier.is_empty() {
                    entry.identifier = p.identifier.clone();
                }
                cur = p.parent;
            } else {
                break;
            }
            hops += 1;
        }
    }

    Ok(map)
}

#[derive(Debug, Clone, PartialEq)]
pub struct PagesSection {
    pub section_id: ObjectId,
    pub column_style_id: Option<ObjectId>,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub name: String,
    pub start_kind: SectionStartKind,
    pub inherit_previous_header_footer: bool,
    pub columns: ColumnLayoutSpec,
    pub show_column_rule: bool,
    pub background_color: Option<RgbaColor>,
}

pub fn build_section_object(
    id: ObjectId,
    name: &str,
    start_kind: SectionStartKind,
    inherit_previous_header_footer: bool,
) -> ArchiveObject {
    let mut msg = RawMessage::default();
    msg.set_bool(17, inherit_previous_header_footer);
    let wire_start_kind = match start_kind {
        SectionStartKind::NextPage => 0,
        SectionStartKind::OddPage => 1,
        SectionStartKind::EvenPage => 2,
        SectionStartKind::ContinuousSamePage => 3,
    };
    msg.set_varint(20, wire_start_kind);
    msg.set_varint(21, 0);
    msg.set_varint(22, 1);
    msg.set_str(26, name);
    ArchiveObject::new_single(id, MSG_SECTION, vec![1, 0, 5], msg)
}

pub fn decode_section_object(
    obj: &ArchiveObject,
) -> Result<Option<(String, SectionStartKind, bool)>, WireError> {
    if obj.primary_type() != Some(MSG_SECTION) {
        return Ok(None);
    }
    let msg = match obj.primary_message() {
        Some(m) => m,
        None => return Ok(None),
    };
    let inherit_hf = msg.get_bool(17).unwrap_or(true);
    let start_kind = if let Some(v) = msg.get_varint(20) {
        match v {
            1 => SectionStartKind::OddPage,
            2 => SectionStartKind::EvenPage,
            3 => SectionStartKind::ContinuousSamePage,
            _ => SectionStartKind::NextPage,
        }
    } else if msg.get_varint(21).is_none() {
        match msg.get_varint(22) {
            Some(0) => SectionStartKind::ContinuousSamePage,
            Some(2) => SectionStartKind::OddPage,
            Some(3) => SectionStartKind::EvenPage,
            _ => SectionStartKind::NextPage,
        }
    } else {
        SectionStartKind::NextPage
    };
    let name = msg.get_str(26)?.unwrap_or("Section").to_string();
    Ok(Some((name, start_kind, inherit_hf)))
}

/// Decodes `TP.SectionArchive.f28` (`section_template_first_page_hides_header_footer`).
#[doc(hidden)]
pub fn decode_section_first_page_hides_header_footer(obj: &ArchiveObject) -> bool {
    if obj.primary_type() != Some(MSG_SECTION) {
        return false;
    }
    obj.primary_message()
        .and_then(|msg| msg.get_bool(28))
        .unwrap_or(false)
}

/// Decodes `TP.SectionArchive` page numbering settings (`f21` kind, `f22` 1-based start page).
#[doc(hidden)]
pub fn decode_section_numbering_fields(obj: &ArchiveObject) -> Option<(u64, u32)> {
    if obj.primary_type() != Some(MSG_SECTION) {
        return None;
    }
    let msg = obj.primary_message()?;
    let kind = msg.get_varint(21)?;
    let start = (msg.get_varint(22).unwrap_or(1) as u32).max(1);
    Some((kind, start))
}

fn decode_section_fill_bytes(fill_bytes: &[u8]) -> Option<RgbaColor> {
    if fill_bytes.is_empty() {
        return None;
    }
    if let Ok(fill_msg) = RawMessage::decode(fill_bytes) {
        if let Some(col_b) = fill_msg.get_bytes(1) {
            if let Ok(c) = RgbaColor::from_tsp_color_bytes(col_b) {
                return Some(c);
            }
        }
    }
    RgbaColor::from_tsp_color_bytes(fill_bytes).ok()
}

pub fn decode_section_background_color(obj: &ArchiveObject) -> Option<RgbaColor> {
    if obj.primary_type() != Some(MSG_SECTION) {
        return None;
    }
    let msg = obj.primary_message()?;
    if let Some(fill_bytes) = msg.get_bytes(30) {
        if let Some(c) = decode_section_fill_bytes(fill_bytes) {
            return Some(c);
        }
    }
    let legacy_fill_bytes = msg.get_bytes(28)?;
    decode_section_fill_bytes(legacy_fill_bytes)
}

pub fn set_section_object_background_color(obj: &mut ArchiveObject, color: Option<RgbaColor>) {
    if let Some(msg) = obj.primary_message_mut() {
        match color {
            Some(c) => {
                let mut fill_msg = RawMessage::default();
                fill_msg.set_bytes(1, c.to_tsp_color_bytes());
                msg.set_bytes(30, fill_msg.encode());
            }
            None => {
                msg.remove_field(30);
            }
        }
    }
}
