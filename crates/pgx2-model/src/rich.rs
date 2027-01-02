#![forbid(unsafe_code)]

use crate::{
    ModelError, StyleRun, MSG_ANNOTATION_AUTHOR, MSG_ANNOTATION_AUTHOR_LEGACY, MSG_CHANGE,
    MSG_CHAR_STYLE, MSG_COMMENT, MSG_COMMENT_STORAGE, MSG_DRAWABLE_ATTACHMENT,
    MSG_FOOTNOTE_ATTACHMENT, MSG_HYPERLINK_FIELD, MSG_IMAGE, MSG_LIST_STYLE, MSG_STORAGE,
};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

pub fn slice_utf16_range(text: &str, start_u16: u32, end_u16: u32) -> String {
    if start_u16 >= end_u16 {
        return String::new();
    }
    let mut cur = 0u32;
    let mut out = String::new();
    for ch in text.chars() {
        let w = ch.len_utf16() as u32;
        if cur >= start_u16 && cur + w <= end_u16 {
            out.push(ch);
        }
        cur += w;
        if cur >= end_u16 {
            break;
        }
    }
    out
}

pub fn paired_object_spans(runs: &[StyleRun], total_utf16: u32) -> Vec<(u32, u32, ObjectId)> {
    let mut out = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        if let Some(id) = r.style_id {
            let next_u16 = runs
                .get(i + 1)
                .map(|nr| nr.utf16_index)
                .unwrap_or(total_utf16);
            if next_u16 >= r.utf16_index {
                out.push((r.utf16_index, next_u16, id));
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RgbaColor {
    pub const BLACK: Self = Self {
        r: 31,
        g: 35,
        b: 40,
        a: 255,
    };
    pub const MUTED: Self = Self {
        r: 87,
        g: 96,
        b: 106,
        a: 255,
    };
    pub const ACCENT_BLUE: Self = Self {
        r: 9,
        g: 105,
        b: 218,
        a: 255,
    };
    pub const CALLOUT_BG: Self = Self {
        r: 244,
        g: 247,
        b: 251,
        a: 255,
    };

    pub fn to_tsp_color_bytes(self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        msg.set_varint(1, 1);
        msg.set_f32(3, (self.r as f32) / 255.0);
        msg.set_f32(4, (self.g as f32) / 255.0);
        msg.set_f32(5, (self.b as f32) / 255.0);
        msg.set_f32(6, (self.a as f32) / 255.0);
        msg.set_varint(12, 1);
        msg.encode()
    }

    pub fn from_tsp_color_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(bytes)?;
        let model = msg.get_varint(1).unwrap_or(1);
        let sanitize = |f: f32| -> f32 {
            if f.is_finite() {
                f.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let conv = |f: f32| (sanitize(f) * 255.0).round() as u8;
        let a = conv(msg.get_f32(6).unwrap_or(1.0));
        if model == 3 {
            let w = conv(msg.get_f32(11).unwrap_or(0.0));
            return Ok(Self {
                r: w,
                g: w,
                b: w,
                a,
            });
        }
        if model == 2 {
            let c = sanitize(msg.get_f32(7).unwrap_or(0.0));
            let m = sanitize(msg.get_f32(8).unwrap_or(0.0));
            let y = sanitize(msg.get_f32(9).unwrap_or(0.0));
            let k = sanitize(msg.get_f32(10).unwrap_or(0.0));
            return Ok(Self {
                r: conv((1.0 - c) * (1.0 - k)),
                g: conv((1.0 - m) * (1.0 - k)),
                b: conv((1.0 - y) * (1.0 - k)),
                a,
            });
        }
        let rf = sanitize(msg.get_f32(3).unwrap_or(0.0));
        let gf = sanitize(msg.get_f32(4).unwrap_or(0.0));
        let bf = sanitize(msg.get_f32(5).unwrap_or(0.0));
        let (sr, sg, sb) = if msg.get_varint(12) == Some(2) {
            pgx2_contracts::display_p3_to_srgb(rf, gf, bf)
        } else {
            (rf, gf, bf)
        };
        Ok(Self {
            r: conv(sr),
            g: conv(sg),
            b: conv(sb),
            a,
        })
    }

    pub fn to_css_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CharacterStyleSummary {
    pub id: ObjectId,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethru: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub monospace: bool,
    pub font_size_pt: Option<f32>,
    pub font_family: Option<String>,
    pub color: Option<RgbaColor>,
    pub background_color: Option<RgbaColor>,
    pub bold_explicit: Option<bool>,
    pub italic_explicit: Option<bool>,
}

impl Default for CharacterStyleSummary {
    fn default() -> Self {
        Self {
            id: ObjectId(0),
            bold: false,
            italic: false,
            underline: false,
            strikethru: false,
            superscript: false,
            subscript: false,
            monospace: false,
            font_size_pt: None,
            font_family: None,
            color: None,
            background_color: None,
            bold_explicit: None,
            italic_explicit: None,
        }
    }
}

pub fn build_character_style_object(
    id: ObjectId,
    stylesheet_id: ObjectId,
    spec: &CharacterStyleSummary,
) -> ArchiveObject {
    let mut sup = RawMessage::default();
    sup.set_bool(4, true);
    sup.set_bytes(5, encode_reference(stylesheet_id));

    let mut props = RawMessage::default();
    if let Some(b) = spec.bold_explicit {
        props.set_bool(1, b);
    } else if spec.bold {
        props.set_bool(1, true);
    }
    if let Some(it) = spec.italic_explicit {
        props.set_bool(2, it);
    } else if spec.italic {
        props.set_bool(2, true);
    }
    if let Some(sz) = spec.font_size_pt {
        props.set_f32(3, sz);
    }
    if let Some(fam) = &spec.font_family {
        if !fam.is_empty() {
            props.set_str(5, fam);
        }
    } else if spec.monospace {
        props.set_str(5, "Menlo-Regular");
    }
    if let Some(c) = spec.color {
        props.set_bytes(7, c.to_tsp_color_bytes());
    }
    if spec.superscript {
        props.set_varint(10, 1);
    } else if spec.subscript {
        props.set_varint(10, 2);
    }
    if spec.underline {
        props.set_varint(11, 1);
    }
    if spec.strikethru {
        props.set_varint(12, 1);
    }
    if let Some(bg) = spec.background_color {
        props.set_bytes(26, bg.to_tsp_color_bytes());
    }

    let mut msg = RawMessage::default();
    msg.set_bytes(1, sup.encode());
    msg.set_varint(10, 1);
    msg.set_bytes(11, props.encode());
    ArchiveObject::new_single(id, MSG_CHAR_STYLE, vec![1, 0, 5], msg)
}

pub fn decode_character_style(
    obj: &ArchiveObject,
) -> Result<Option<CharacterStyleSummary>, WireError> {
    if obj.primary_type() != Some(MSG_CHAR_STYLE) {
        return Ok(None);
    }
    let msg = match obj.primary_message() {
        Some(m) => m,
        None => return Ok(None),
    };
    let props = match msg.get_bytes(11) {
        Some(b) => RawMessage::decode(b)?,
        None => RawMessage::default(),
    };
    let font_name = props.get_str(5)?.unwrap_or("");
    let color = match props.get_bytes(7) {
        Some(b) if !b.is_empty() => Some(RgbaColor::from_tsp_color_bytes(b)?),
        _ => None,
    };
    let background_color = match props.get_bytes(26) {
        Some(b) if !b.is_empty() => Some(RgbaColor::from_tsp_color_bytes(b)?),
        _ => None,
    };
    let bold_explicit = props.get_bool(1);
    let italic_explicit = props.get_bool(2);
    let sup_flag = props.get_varint(10).unwrap_or(0);
    Ok(Some(CharacterStyleSummary {
        id: obj.id,
        bold: bold_explicit.unwrap_or(false) || font_name.contains("Bold"),
        italic: italic_explicit.unwrap_or(false)
            || font_name.contains("Italic")
            || font_name.contains("Oblique"),
        underline: props.get_varint(11).unwrap_or(0) != 0,
        strikethru: props.get_varint(12).unwrap_or(0) != 0,
        superscript: sup_flag == 1,
        subscript: sup_flag == 2,
        monospace: font_name.contains("Mono")
            || font_name.contains("Menlo")
            || font_name.contains("Courier")
            || font_name.contains("Consolas"),
        font_size_pt: props.get_f32(3),
        font_family: if font_name.is_empty() {
            None
        } else {
            Some(font_name.to_string())
        },
        color,
        background_color,
        bold_explicit,
        italic_explicit,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    None = 0,
    Bullet = 1,
    Numbered = 2,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListStyleMetrics {
    pub kind: ListKind,
    pub label_indents_pt: Vec<f32>,
    pub text_indents_em: Vec<f32>,
}

impl ListStyleMetrics {
    pub fn indent_for_level(&self, level: u32, font_size_pt: f32) -> (f32, f32) {
        let idx = level as usize;
        let label_pt = self
            .label_indents_pt
            .get(idx)
            .copied()
            .or_else(|| {
                self.label_indents_pt
                    .last()
                    .copied()
                    .map(|last| last + ((idx + 1 - self.label_indents_pt.len()) as f32) * 14.0)
            })
            .unwrap_or((level as f32) * 14.0);
        let text_em = self
            .text_indents_em
            .get(idx)
            .copied()
            .or_else(|| self.text_indents_em.last().copied());
        let text_pt = match text_em {
            Some(em) if em > 0.05 && em < 8.0 => em * font_size_pt.max(6.0),
            _ => 14.0,
        };
        (label_pt.max(0.0), text_pt.max(6.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParaDataEntry {
    pub utf16_index: u32,
    pub first: u32,
    pub second: u32,
}

pub fn encode_para_data_table(entries: &[ParaDataEntry]) -> Vec<u8> {
    let mut items = Vec::with_capacity(entries.len());
    for e in entries {
        let mut m = RawMessage::default();
        m.set_varint(1, e.utf16_index as u64);
        m.set_varint(2, e.first as u64);
        m.set_varint(3, e.second as u64);
        items.push(m.encode());
    }
    let mut tbl = RawMessage::default();
    tbl.replace_repeated_bytes(1, items);
    tbl.encode()
}

pub fn decode_para_data_table(bytes: &[u8]) -> Result<Vec<ParaDataEntry>, WireError> {
    let tbl = RawMessage::decode(bytes)?;
    let mut out = Vec::new();
    for b in tbl.get_all_bytes(1) {
        let m = RawMessage::decode(b)?;
        out.push(ParaDataEntry {
            utf16_index: m.get_varint(1).unwrap_or(0) as u32,
            first: m.get_varint(2).unwrap_or(0) as u32,
            second: m.get_varint(3).unwrap_or(0) as u32,
        });
    }
    Ok(out)
}

pub fn build_list_style_object(
    id: ObjectId,
    stylesheet_id: ObjectId,
    kind: ListKind,
) -> ArchiveObject {
    let mut sup = RawMessage::default();
    let (name, ident, label_type, override_count, text_indent) = match kind {
        ListKind::Bullet => ("Bullet", "liststyle-bullet", 2u64, 7u64, 1.5f32),
        ListKind::Numbered => ("Numbered", "liststyle-numbered", 3u64, 6u64, 1.5f32),
        ListKind::None => ("None", "text-0-liststyle-None", 0u64, 0u64, 0.0f32),
    };
    sup.set_str(1, name);
    sup.set_str(2, ident);
    sup.set_bytes(5, encode_reference(stylesheet_id));

    let mut geom = RawMessage::default();
    geom.set_f32(1, 1.0);
    geom.set_f32(2, 0.0);
    geom.set_bool(3, true);
    let geom_bytes = geom.encode();

    let mut msg = RawMessage::default();
    msg.set_bytes(1, sup.encode());
    msg.set_varint(10, override_count);
    for _ in 0..9 {
        msg.fields.push(pgx2_wire::RawField::varint(11, label_type));
    }
    for _ in 0..9 {
        msg.fields
            .push(pgx2_wire::RawField::fixed32_f32(12, text_indent));
    }
    for level in 0..9 {
        msg.fields
            .push(pgx2_wire::RawField::fixed32_f32(13, (level as f32) * 36.0));
    }
    for _ in 0..9 {
        msg.fields
            .push(pgx2_wire::RawField::bytes(14, geom_bytes.clone()));
    }
    match kind {
        ListKind::Bullet => {
            for _ in 0..9 {
                msg.fields.push(pgx2_wire::RawField::bytes(
                    16,
                    "\u{2022}".as_bytes().to_vec(),
                ));
            }
            msg.set_varint(20, 1);
            msg.set_varint(22, 1);
        }
        ListKind::Numbered => {
            for _ in 0..9 {
                msg.fields.push(pgx2_wire::RawField::varint(15, 0));
            }
            for _ in 0..9 {
                msg.fields.push(pgx2_wire::RawField::varint(25, 0));
            }
        }
        ListKind::None => {}
    }
    let mut obj = ArchiveObject::new_single(id, MSG_LIST_STYLE, vec![1, 0, 5], msg);
    obj.set_object_references(vec![stylesheet_id]);
    obj
}

pub fn decode_list_style_kind(obj: &ArchiveObject) -> Result<Option<ListKind>, WireError> {
    if obj.primary_type() != Some(MSG_LIST_STYLE) {
        return Ok(None);
    }
    let msg = match obj.primary_message() {
        Some(m) => m,
        None => return Ok(None),
    };
    if let Some(sup_b) = msg.get_bytes(1) {
        let sup = RawMessage::decode(sup_b)?;
        let ident = sup.get_str(2)?.unwrap_or("").to_ascii_lowercase();
        let name = sup.get_str(1)?.unwrap_or("").to_ascii_lowercase();
        if ident.contains("none") || name == "none" || name == "ohne" {
            return Ok(Some(ListKind::None));
        }
        if ident.contains("number")
            || ident.contains("tiered")
            || ident.contains("harvard")
            || ident.contains("letter")
            || name.contains("number")
            || name.contains("nummer")
        {
            return Ok(Some(ListKind::Numbered));
        }
        if ident.contains("bullet")
            || ident.contains("image")
            || name.contains("bullet")
            || name.contains("aufzähl")
        {
            return Ok(Some(ListKind::Bullet));
        }
    }
    let has_number_field = msg.fields.iter().any(|f| {
        f.field_number == 15 && matches!(f.value, pgx2_wire::FieldValue::Varint(v) if v > 0)
    });
    if has_number_field {
        let v = msg.get_varint(15).unwrap_or(0);
        if v == 1 && msg.fields.iter().filter(|f| f.field_number == 15).count() == 1 {
            return Ok(Some(ListKind::Bullet));
        }
        return Ok(Some(ListKind::Numbered));
    }
    let has_bullet_strings = msg.fields.iter().any(|f| f.field_number == 16);
    if has_bullet_strings {
        return Ok(Some(ListKind::Bullet));
    }
    Ok(Some(ListKind::None))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyperlinkSpan {
    pub attachment_id: ObjectId,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub url: String,
}

pub fn build_hyperlink_object(id: ObjectId, url: &str, utf16_len: u32) -> ArchiveObject {
    let mut msg = RawMessage::default();
    msg.set_str(2, url);
    msg.set_varint(3, utf16_len as u64);
    ArchiveObject::new_single(id, MSG_HYPERLINK_FIELD, vec![1, 0, 5], msg)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnoteEntry {
    pub attachment_id: ObjectId,
    pub storage_id: ObjectId,
    pub anchor_utf16: u32,
    pub number: u32,
    pub text: String,
    pub raw_text: String,
}

pub fn strip_leading_footnote_mark(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix('\u{FFFC}') {
        rest.trim_start_matches([' ', '\u{00A0}', '\t']).to_string()
    } else {
        raw.to_string()
    }
}

pub fn build_footnote_objects(
    attachment_id: ObjectId,
    storage_id: ObjectId,
    stylesheet_id: ObjectId,
    text: &str,
) -> (ArchiveObject, ArchiveObject) {
    let default_para_data = encode_para_data_table(&[ParaDataEntry {
        utf16_index: 0,
        first: 0,
        second: 0,
    }]);
    let mut storage = RawMessage::default();
    storage.set_varint(1, 2);
    storage.set_bytes(2, encode_reference(stylesheet_id));
    storage.set_str(3, text);
    let mut storage_refs = vec![stylesheet_id];
    if stylesheet_id == ObjectId(100) {
        storage.set_bytes(
            5,
            crate::encode_object_attribute_table(&[StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(101)),
            }]),
        );
        storage.set_bytes(
            7,
            crate::encode_object_attribute_table(&[StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(108)),
            }]),
        );
        storage_refs.push(ObjectId(101));
        storage_refs.push(ObjectId(108));
    }
    storage.set_bytes(6, default_para_data.clone());
    storage.set_bool(10, true);
    storage.set_bytes(14, default_para_data.clone());
    storage.set_bytes(24, default_para_data);
    let mut storage_obj =
        ArchiveObject::new_single(storage_id, MSG_STORAGE, vec![1, 0, 5], storage);
    storage_obj.set_object_references(storage_refs);

    let mut attach = RawMessage::default();
    attach.set_bytes(1, Vec::new());
    attach.set_bytes(2, encode_reference(storage_id));
    let mut attach_obj = ArchiveObject::new_single(
        attachment_id,
        MSG_FOOTNOTE_ATTACHMENT,
        vec![1, 0, 5],
        attach,
    );
    attach_obj.set_object_references(vec![storage_id]);
    (attach_obj, storage_obj)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentScope {
    Body,
    Footnote { footnote_number: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentSpan {
    pub highlight_id: ObjectId,
    pub comment_id: ObjectId,
    pub scope: CommentScope,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub quoted_text: String,
    pub comment_text: String,
    pub author_name: Option<String>,
}

/// Builds IWA `MSG_COMMENT_STORAGE` and `MSG_COMMENT` (plus optional `MSG_ANNOTATION_AUTHOR`) objects.
pub fn build_comment_objects(
    highlight_id: ObjectId,
    comment_id: ObjectId,
    author_id: Option<ObjectId>,
    author_name: Option<&str>,
    comment_text: &str,
) -> Vec<ArchiveObject> {
    let mut out = Vec::with_capacity(3);
    let mut comment_msg = RawMessage::default();
    comment_msg.set_str(1, comment_text);
    let mut refs = Vec::new();
    if let (Some(aid), Some(aname)) = (author_id, author_name) {
        if !aname.trim().is_empty() {
            let mut am = RawMessage::default();
            am.set_str(1, aname.trim());
            out.push(ArchiveObject::new_single(
                aid,
                MSG_ANNOTATION_AUTHOR,
                vec![1, 0, 5],
                am,
            ));
            comment_msg.set_bytes(3, encode_reference(aid));
            refs.push(aid);
        }
    }
    let mut comment_obj =
        ArchiveObject::new_single(comment_id, MSG_COMMENT, vec![1, 0, 5], comment_msg);
    if !refs.is_empty() {
        comment_obj.set_object_references(refs);
    }

    let mut highlight_msg = RawMessage::default();
    highlight_msg.set_bytes(1, encode_reference(comment_id));
    let mut highlight_obj = ArchiveObject::new_single(
        highlight_id,
        MSG_COMMENT_STORAGE,
        vec![1, 0, 5],
        highlight_msg,
    );
    highlight_obj.set_object_references(vec![comment_id]);

    out.push(comment_obj);
    out.push(highlight_obj);
    out
}

pub fn decode_comments_for_runs(
    runs: &[StyleRun],
    source_text: &str,
    scope: CommentScope,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<Vec<CommentSpan>, WireError> {
    let total_u16 = source_text.encode_utf16().count() as u32;
    let mut out = Vec::new();
    for (start, end, hid) in paired_object_spans(runs, total_u16) {
        let h_obj = match all_objs.get(&hid) {
            Some(o) if o.primary_type() == Some(MSG_COMMENT_STORAGE) => *o,
            _ => continue,
        };
        let comment_id = match h_obj
            .primary_message()
            .and_then(|m| m.get_bytes(1))
            .and_then(|b| decode_reference(b).ok())
        {
            Some(cid) => cid,
            None => hid,
        };
        let mut comment_text = String::new();
        let mut author_name = None;
        if let Some(c_obj) = all_objs.get(&comment_id) {
            if c_obj.primary_type() == Some(MSG_COMMENT) {
                if let Some(cm) = c_obj.primary_message() {
                    comment_text = cm.get_str(1)?.unwrap_or("").to_string();
                    if let Some(aid) = cm.get_bytes(3).and_then(|b| decode_reference(b).ok()) {
                        if let Some(a_obj) = all_objs.get(&aid) {
                            if matches!(
                                a_obj.primary_type(),
                                Some(MSG_ANNOTATION_AUTHOR | MSG_ANNOTATION_AUTHOR_LEGACY)
                            ) || a_obj.primary_message().is_some()
                            {
                                author_name = a_obj
                                    .primary_message()
                                    .and_then(|am| am.get_str(1).ok().flatten())
                                    .map(|s| s.to_string());
                            }
                        }
                    }
                }
            }
        }
        out.push(CommentSpan {
            highlight_id: hid,
            comment_id,
            scope,
            utf16_start: start,
            utf16_end: end,
            quoted_text: slice_utf16_range(source_text, start, end),
            comment_text,
            author_name,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackedChangeKind {
    Insertion = 1,
    Deletion = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedChangeSpan {
    pub change_id: ObjectId,
    pub kind: TrackedChangeKind,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub text: String,
}

pub fn decode_tracked_changes(
    runs: &[StyleRun],
    source_text: &str,
    fallback_kind: TrackedChangeKind,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Vec<TrackedChangeSpan> {
    let total_u16 = source_text.encode_utf16().count() as u32;
    let mut out = Vec::new();
    for (start, end, cid) in paired_object_spans(runs, total_u16) {
        let kind = all_objs
            .get(&cid)
            .filter(|o| o.primary_type() == Some(MSG_CHANGE))
            .and_then(|o| o.primary_message())
            .and_then(|m| m.get_varint(1))
            .map(|k| {
                if k == 2 {
                    TrackedChangeKind::Deletion
                } else {
                    TrackedChangeKind::Insertion
                }
            })
            .unwrap_or(fallback_kind);
        out.push(TrackedChangeSpan {
            change_id: cid,
            kind,
            utf16_start: start,
            utf16_end: end,
            text: slice_utf16_range(source_text, start, end),
        });
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineImage {
    pub attachment_id: ObjectId,
    pub image_id: ObjectId,
    pub data_id: u64,
    pub anchor_utf16: u32,
    pub file_name: String,
    pub width_pt: f32,
    pub height_pt: f32,
}

pub fn build_inline_image_objects(img: &InlineImage) -> (ArchiveObject, ArchiveObject) {
    let mut size_msg = RawMessage::default();
    size_msg.set_f32(1, img.width_pt);
    size_msg.set_f32(2, img.height_pt);

    let mut data_ref = RawMessage::default();
    data_ref.set_varint(1, img.data_id);

    let mut drawable_super = RawMessage::default();
    drawable_super.set_varint(1, 1);

    let mut image_msg = RawMessage::default();
    image_msg.set_bytes(1, drawable_super.encode());
    image_msg.set_bytes(4, size_msg.clone().encode());
    image_msg.set_bytes(9, size_msg.encode());
    image_msg.set_bytes(11, data_ref.encode());
    let mut image_obj =
        ArchiveObject::new_single(img.image_id, MSG_IMAGE, vec![1, 0, 5], image_msg);
    image_obj.set_data_references(vec![img.data_id]);

    let mut attach_msg = RawMessage::default();
    attach_msg.set_bytes(1, encode_reference(img.image_id));
    let mut attach_obj = ArchiveObject::new_single(
        img.attachment_id,
        MSG_DRAWABLE_ATTACHMENT,
        vec![1, 0, 5],
        attach_msg,
    );
    attach_obj.set_object_references(vec![img.image_id]);
    (attach_obj, image_obj)
}

pub fn decode_inline_image(
    attachment_id: ObjectId,
    anchor_utf16: u32,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
    data_names: &BTreeMap<u64, String>,
) -> Result<Option<InlineImage>, ModelError> {
    let attach = match all_objs.get(&attachment_id) {
        Some(o) if o.primary_type() == Some(MSG_DRAWABLE_ATTACHMENT) => *o,
        _ => return Ok(None),
    };
    let drawable_id = match attach.primary_message().and_then(|m| m.get_bytes(1)) {
        Some(b) => decode_reference(b)?,
        None => return Ok(None),
    };
    let img_obj = match all_objs.get(&drawable_id) {
        Some(o) if o.primary_type() == Some(MSG_IMAGE) => *o,
        _ => return Ok(None),
    };
    let msg = img_obj
        .primary_message()
        .ok_or(ModelError::NotPagesDocument)?;
    if msg
        .get_bytes(crate::chart_equation::EXT_EQUATION_SOURCE)
        .is_some()
        || msg
            .get_bytes(crate::chart_equation::EXT_EQUATION_MATHML)
            .is_some()
    {
        return Ok(None);
    }
    let att_has_floating_pos = attach.primary_message().is_some_and(|am| {
        am.get_varint(2).is_some_and(|v| v > 0)
            || am.get_varint(4).is_some_and(|v| v > 0)
            || am.get_f32(3).is_some_and(|v| v.abs() > 0.5)
            || am.get_f32(5).is_some_and(|v| v.abs() > 0.5)
    });
    let img_has_floating_wrap_or_mask = msg.get_bytes(5).is_some()
        || msg.get_bytes(1).is_some_and(|dr_b| {
            RawMessage::decode(dr_b).ok().is_some_and(|dr| {
                dr.get_bytes(3)
                    .and_then(|wb| RawMessage::decode(wb).ok())
                    .and_then(|wm| wm.get_varint(1))
                    .is_some_and(|kind| kind == 1 || kind == 2 || kind == 3)
            })
        });
    if att_has_floating_pos && img_has_floating_wrap_or_mask {
        return Ok(None);
    }
    let (w, h) = match msg.get_bytes(4) {
        Some(b) => {
            let sm = RawMessage::decode(b)?;
            (
                sm.get_f32(1).unwrap_or(120.0),
                sm.get_f32(2).unwrap_or(60.0),
            )
        }
        None => (120.0, 60.0),
    };
    let data_id = match msg.get_bytes(11) {
        Some(b) => RawMessage::decode(b)?.get_varint(1).unwrap_or(0),
        None => 0,
    };
    let file_name = data_names
        .get(&data_id)
        .cloned()
        .unwrap_or_else(|| format!("image-{}.png", data_id));
    Ok(Some(InlineImage {
        attachment_id,
        image_id: drawable_id,
        data_id,
        anchor_utf16,
        file_name,
        width_pt: w,
        height_pt: h,
    }))
}
