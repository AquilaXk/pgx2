#![forbid(unsafe_code)]

use crate::rich::RgbaColor;
use crate::{MSG_COLUMN_STYLE, MSG_SECTION};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

/// Constant `SECTION_BREAK_CHAR` (SECTION BREAK CHAR).
pub const SECTION_BREAK_CHAR: char = '\u{0004}';

/// Enumerates `SectionStartKind` variants for `section`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionStartKind {
    ContinuousSamePage = 0,
    NextPage = 1,
    OddPage = 2,
    EvenPage = 3,
}

impl SectionStartKind {
    /// Constructs `SectionStartKind` via `from_u64`.
    pub fn from_u64(v: u64) -> Self {
        match v {
            0 => SectionStartKind::ContinuousSamePage,
            2 => SectionStartKind::OddPage,
            3 => SectionStartKind::EvenPage,
            _ => SectionStartKind::NextPage,
        }
    }
}

/// Enumerates `ColumnLayoutSpec` variants for `section`.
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
    /// Executes `single` on `ColumnLayoutSpec`.
    pub fn single() -> Self {
        Self::default()
    }

    /// Executes `equal` on `ColumnLayoutSpec`.
    pub fn equal(count: u32, gap_pt: f32) -> Self {
        let c = count.clamp(1, 8);
        let g = if c > 1 { gap_pt.max(0.0) } else { 0.0 };
        ColumnLayoutSpec::Equal {
            count: c,
            gap_pt: g,
        }
    }

    /// Executes `column_count` on `ColumnLayoutSpec`.
    pub fn column_count(&self) -> usize {
        match self {
            ColumnLayoutSpec::Equal { count, .. } => (*count as usize).max(1),
            ColumnLayoutSpec::NonEqual { widths_pt, .. } => widths_pt.len().max(1),
        }
    }

    /// Executes `resolve_columns_q26` on `ColumnLayoutSpec`.
    pub fn resolve_columns_q26(&self, total_avail_q26: i32, scale_q26: i32) -> Vec<(i32, i32)> {
        match self {
            ColumnLayoutSpec::Equal { count, gap_pt } => {
                let n = (*count as usize).max(1);
                if n == 1 {
                    return vec![(0, total_avail_q26)];
                }
                let gap_q26 = ((*gap_pt) * (scale_q26 as f32)).round() as i32;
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

    /// Executes `encode_columns_archive` on `ColumnLayoutSpec`.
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

    /// Executes `decode_columns_archive` on `ColumnLayoutSpec`.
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

/// Represents `ColumnStyleSummary` (column style summary) in `section`.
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

/// Computes or performs `build_column_style_object` in `section`.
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

/// Computes or performs `decode_column_styles_resolved` in `section`.
pub fn decode_column_styles_resolved(
    objs: &[&ArchiveObject],
) -> Result<BTreeMap<ObjectId, ColumnStyleSummary>, WireError> {
    let mut raw_cols: BTreeMap<ObjectId, Option<ColumnLayoutSpec>> = BTreeMap::new();
    let mut raw_cont: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
    let mut map: BTreeMap<ObjectId, ColumnStyleSummary> = BTreeMap::new();

    for obj in objs
        .iter()
        .filter(|o| o.primary_type() == Some(MSG_COLUMN_STYLE))
    {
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
            let cont_opt = props.get_bool(1);
            let show_rule = props.get_bool(13).unwrap_or(false);

            raw_cols.insert(obj.id, cols_opt.clone());
            raw_cont.insert(obj.id, cont_opt);

            map.insert(
                obj.id,
                ColumnStyleSummary {
                    id: obj.id,
                    name: sup.get_str(1)?.unwrap_or("").to_string(),
                    identifier: sup.get_str(2)?.unwrap_or("").to_string(),
                    parent,
                    continuous: cont_opt.unwrap_or(true),
                    columns: cols_opt.unwrap_or_default(),
                    show_column_rule: show_rule,
                },
            );
        }
    }

    let snapshot = map.clone();
    for (id, entry) in map.iter_mut() {
        let mut cur = entry.parent;
        let mut hops = 0usize;
        while let Some(pid) = cur {
            if pid == *id || hops > snapshot.len() {
                break;
            }
            if let Some(p) = snapshot.get(&pid) {
                if raw_cols.get(id).cloned().flatten().is_none() {
                    if let Some(pc) = raw_cols.get(&pid).cloned().flatten() {
                        entry.columns = pc;
                    }
                }
                if raw_cont.get(id).copied().flatten().is_none() {
                    if let Some(pcont) = raw_cont.get(&pid).copied().flatten() {
                        entry.continuous = pcont;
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

/// Represents `PagesSection` (pages section) in `section`.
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

/// Computes or performs `build_section_object` in `section`.
pub fn build_section_object(
    id: ObjectId,
    name: &str,
    start_kind: SectionStartKind,
    inherit_previous_header_footer: bool,
) -> ArchiveObject {
    let mut msg = RawMessage::default();
    msg.set_bool(17, inherit_previous_header_footer);
    msg.set_varint(22, start_kind as u64);
    msg.set_str(26, name);
    ArchiveObject::new_single(id, MSG_SECTION, vec![1, 0, 5], msg)
}

/// Computes or performs `decode_section_object` in `section`.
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
    let start_kind = SectionStartKind::from_u64(msg.get_varint(22).unwrap_or(1));
    let name = msg.get_str(26)?.unwrap_or("Section").to_string();
    Ok(Some((name, start_kind, inherit_hf)))
}

/// Computes or performs `decode_section_background_color` in `section`.
pub fn decode_section_background_color(obj: &ArchiveObject) -> Option<RgbaColor> {
    if obj.primary_type() != Some(MSG_SECTION) {
        return None;
    }
    let msg = obj.primary_message()?;
    let fill_bytes = msg.get_bytes(28)?;
    let fill_msg = RawMessage::decode(fill_bytes).ok()?;
    if let Some(col_b) = fill_msg.get_bytes(1) {
        if let Ok(c) = RgbaColor::from_tsp_color_bytes(col_b) {
            return Some(c);
        }
    }
    RgbaColor::from_tsp_color_bytes(fill_bytes).ok()
}

/// Computes or performs `set_section_object_background_color` in `section`.
pub fn set_section_object_background_color(obj: &mut ArchiveObject, color: Option<RgbaColor>) {
    if let Some(msg) = obj.primary_message_mut() {
        match color {
            Some(c) => {
                let mut fill_msg = RawMessage::default();
                fill_msg.set_bytes(1, c.to_tsp_color_bytes());
                msg.set_bytes(28, fill_msg.encode());
            }
            None => {
                msg.remove_field(28);
            }
        }
    }
}
