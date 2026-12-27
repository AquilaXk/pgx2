#![forbid(unsafe_code)]

//! Additive undoable editing operations for [`EditorSession`].

use crate::{
    shift_all_snapshot_tables, splice_style_run, EditError, EditorSession, FusedReplaceInterval,
    RunTablesBackup, TransactionRecord, UndoAction, Utf16Offset, Utf8Offset,
};
use pgx2_model::{
    build_comment_objects, build_list_style_object, build_paragraph_style_rich,
    encode_table_archive_objects, paired_object_spans, ListKind, ModelError, PageSetup,
    PagesDocument, PagesTable, ParaDataEntry, StyleRun, TextAlignment, MSG_COMMENT,
    MSG_COMMENT_STORAGE, MSG_DRAWABLE_ATTACHMENT, MSG_FLOATING_DRAWABLES, MSG_SHAPE_INFO,
    MSG_TP_DOCUMENT,
};
use pgx2_wire::{decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage};
use std::collections::{BTreeMap, BTreeSet};

const MSG_TSD_SHAPE: u32 = 3004;
const MSG_TSD_IMAGE: u32 = 3005;
const MSG_TSD_GROUP: u32 = 3008;
const MSG_TSD_CONNECTION_LINE: u32 = 3009;
const MSG_TSD_CONNECTION_LINE_LEGACY: u32 = 3014;
const MSG_DRAWABLES_Z_ORDER: u32 = 10_015;
const COMMENT_RESOLVED_FIELD: u32 = 10;

/// Options controlling literal, case-insensitive, and whole-word search and replacement.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindReplaceOptions {
    /// Whether matching is case-sensitive (`true` by default).
    pub case_sensitive: bool,
    /// Whether matches must start and end on word boundaries (`false` by default).
    pub whole_word: bool,
    /// Optional cap on the number of matches replaced (`None` means replace all).
    pub max_replacements: Option<usize>,
}

impl Default for FindReplaceOptions {
    fn default() -> Self {
        Self {
            case_sensitive: true,
            whole_word: false,
            max_replacements: None,
        }
    }
}

impl FindReplaceOptions {
    /// Sets case sensitivity.
    pub fn with_case_sensitive(mut self, case_sensitive: bool) -> Self {
        self.case_sensitive = case_sensitive;
        self
    }

    /// Sets whole-word boundary matching.
    pub fn with_whole_word(mut self, whole_word: bool) -> Self {
        self.whole_word = whole_word;
        self
    }

    /// Caps the maximum number of replacements performed.
    pub fn with_max_replacements(mut self, max: Option<usize>) -> Self {
        self.max_replacements = max;
        self
    }
}

/// A UTF-16 span matching a find query inside body text.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    /// Inclusive UTF-16 start offset.
    pub start_utf16: u32,
    /// Exclusive UTF-16 end offset.
    pub end_utf16: u32,
    /// Matched text slice.
    pub matched_text: String,
}

/// Paragraph spacing and indentation overrides for [`EditorSession::set_paragraph_spacing_and_indents`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParagraphSpacingIndents {
    /// First-line indent in points.
    pub first_line_indent_pt: Option<f32>,
    /// Left paragraph indent in points.
    pub left_indent_pt: Option<f32>,
    /// Space before paragraph in points.
    pub space_before_pt: Option<f32>,
    /// Space after paragraph in points.
    pub space_after_pt: Option<f32>,
    /// Multiple line spacing factor (valid range `0.25..6.0`).
    pub line_spacing_multiple: Option<f32>,
}

impl ParagraphSpacingIndents {
    /// Sets the first-line indent in points.
    pub fn with_first_line_indent_pt(mut self, pt: f32) -> Self {
        self.first_line_indent_pt = Some(pt);
        self
    }

    /// Sets the left indent in points.
    pub fn with_left_indent_pt(mut self, pt: f32) -> Self {
        self.left_indent_pt = Some(pt);
        self
    }

    /// Sets space before the paragraph in points.
    pub fn with_space_before_pt(mut self, pt: f32) -> Self {
        self.space_before_pt = Some(pt);
        self
    }

    /// Sets space after the paragraph in points.
    pub fn with_space_after_pt(mut self, pt: f32) -> Self {
        self.space_after_pt = Some(pt);
        self
    }

    /// Sets multiple line spacing factor.
    pub fn with_line_spacing_multiple(mut self, multiple: f32) -> Self {
        self.line_spacing_multiple = Some(multiple);
        self
    }
}

pub(crate) fn capture_iwa_object(
    doc: &mut PagesDocument,
    component: &str,
    id: ObjectId,
) -> Option<ArchiveObject> {
    let slot = doc.package.iwa_components.get_mut(component)?;
    let objs = slot.ensure_decoded().ok()?;
    objs.iter().find(|o| o.id == id).cloned()
}

pub(crate) fn capture_component_objects(
    doc: &mut PagesDocument,
    component: &str,
) -> BTreeMap<ObjectId, ArchiveObject> {
    let mut out = BTreeMap::new();
    if let Some(slot) = doc.package.iwa_components.get_mut(component) {
        if let Ok(objs) = slot.ensure_decoded() {
            for obj in objs.iter() {
                out.insert(obj.id, obj.clone());
            }
        }
    }
    out
}

pub(crate) fn push_component_diff_patches(
    component: &str,
    before: &BTreeMap<ObjectId, ArchiveObject>,
    after: &BTreeMap<ObjectId, ArchiveObject>,
    actions: &mut Vec<UndoAction>,
) {
    let mut all_ids: BTreeSet<ObjectId> = BTreeSet::new();
    all_ids.extend(before.keys().copied());
    all_ids.extend(after.keys().copied());
    for id in all_ids {
        let prev = before.get(&id);
        let next = after.get(&id);
        let changed = match (prev, next) {
            (Some(a), Some(b)) => a.encode_frame() != b.encode_frame(),
            (None, None) => false,
            _ => true,
        };
        if changed {
            actions.push(UndoAction::IwaObjectPatch {
                component: component.to_string(),
                object_id: id,
                prev: prev.cloned(),
                next: next.cloned(),
            });
        }
    }
}

pub(crate) fn apply_iwa_object_patch(
    doc: &mut PagesDocument,
    component: &str,
    object_id: ObjectId,
    target: Option<&ArchiveObject>,
) -> Result<(), EditError> {
    doc.meta_generation = doc.meta_generation.wrapping_add(1);
    let slot = doc
        .package
        .iwa_components
        .get_mut(component)
        .ok_or(EditError::Model(ModelError::NotPagesDocument))?;
    let objs = slot.decode_mut().map_err(ModelError::from)?;
    match target {
        Some(obj) => {
            if let Some(existing) = objs.iter_mut().find(|o| o.id == object_id) {
                *existing = obj.clone();
            } else {
                objs.push(obj.clone());
            }
        }
        None => {
            objs.retain(|o| o.id != object_id);
        }
    }
    Ok(())
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn paragraph_bounds_u16(
    session: &EditorSession,
    pos: Utf16Offset,
) -> Result<(u32, u32), EditError> {
    let byte_pos = session.utf_index.to_utf8(pos)?.0;
    let para_start_byte = session.live_snap.text[..byte_pos]
        .rfind('\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let para_end_byte = session.live_snap.text[byte_pos..]
        .find('\n')
        .map(|i| byte_pos + i + 1)
        .unwrap_or(session.live_snap.text.len());
    let start_u16 = session.utf_index.to_utf16(Utf8Offset(para_start_byte))?.0;
    let end_u16 = session.utf_index.to_utf16(Utf8Offset(para_end_byte))?.0;
    Ok((start_u16, end_u16))
}

fn set_para_data_level(entries: &mut Vec<ParaDataEntry>, para_start_u16: u32, level: u32) {
    if let Some(existing) = entries.iter_mut().find(|e| e.utf16_index == para_start_u16) {
        existing.first = level;
        return;
    }
    entries.push(ParaDataEntry {
        utf16_index: para_start_u16,
        first: level,
        second: 0,
    });
    entries.sort_by_key(|e| e.utf16_index);
}

fn update_geometry_bytes(
    geom_bytes: Option<&[u8]>,
    x_pt: f32,
    y_pt: f32,
    width_pt: f32,
    height_pt: f32,
    rotation_deg: Option<f32>,
) -> Vec<u8> {
    let mut gm = geom_bytes
        .and_then(|b| RawMessage::decode(b).ok())
        .unwrap_or_default();
    let mut pt_msg = RawMessage::default();
    pt_msg.set_f32(1, x_pt);
    pt_msg.set_f32(2, y_pt);
    let mut sz_msg = RawMessage::default();
    sz_msg.set_f32(1, width_pt.max(1.0));
    sz_msg.set_f32(2, height_pt.max(1.0));
    gm.set_bytes(1, pt_msg.encode());
    gm.set_bytes(2, sz_msg.encode());
    if gm.get_varint(3).is_none() {
        gm.set_varint(3, 3);
    }
    if let Some(rot) = rotation_deg {
        gm.set_f32(4, rot);
    }
    gm.encode()
}

fn mutate_shape_info_drawable<F>(obj: &mut ArchiveObject, mut f: F) -> bool
where
    F: FnMut(&mut RawMessage),
{
    let Some(shape_info) = obj.primary_message_mut() else {
        return false;
    };
    let mut tsd_shape = shape_info
        .get_bytes(1)
        .and_then(|b| RawMessage::decode(b).ok())
        .unwrap_or_default();
    let mut styled_dr = tsd_shape
        .get_bytes(1)
        .and_then(|b| RawMessage::decode(b).ok())
        .unwrap_or_default();
    let mut dr = styled_dr
        .get_bytes(1)
        .and_then(|b| RawMessage::decode(b).ok())
        .unwrap_or_default();
    f(&mut dr);
    styled_dr.set_bytes(1, dr.encode());
    tsd_shape.set_bytes(1, styled_dr.encode());
    shape_info.set_bytes(1, tsd_shape.encode());
    true
}

fn mutate_tsd_drawable_envelope<F>(obj: &mut ArchiveObject, mut f: F) -> bool
where
    F: FnMut(&mut RawMessage),
{
    let Some(msg) = obj.primary_message_mut() else {
        return false;
    };
    let mut dr = msg
        .get_bytes(1)
        .and_then(|b| RawMessage::decode(b).ok())
        .unwrap_or_default();
    f(&mut dr);
    msg.set_bytes(1, dr.encode());
    true
}

fn is_tsd_drawable_type(tid: u32) -> bool {
    matches!(
        tid,
        MSG_TSD_SHAPE
            | MSG_TSD_IMAGE
            | MSG_TSD_GROUP
            | MSG_TSD_CONNECTION_LINE
            | MSG_TSD_CONNECTION_LINE_LEGACY
    )
}

fn remove_ref_from_floating_drawables(fd_obj: &mut ArchiveObject, target_id: ObjectId) -> bool {
    let Some(fd_m) = fd_obj.primary_message_mut() else {
        return false;
    };
    let mut changed = false;
    let mut new_groups = Vec::new();
    let mut all_refs = Vec::new();
    for gb in fd_m.get_all_bytes(1) {
        if let Ok(mut gm) = RawMessage::decode(gb) {
            let mut kept_refs = Vec::new();
            for rb in gm.get_all_bytes(2) {
                if let Ok(rid) = decode_reference(rb) {
                    if rid == target_id {
                        changed = true;
                        continue;
                    }
                    kept_refs.push(encode_reference(rid));
                    all_refs.push(rid);
                }
            }
            if !kept_refs.is_empty() {
                gm.replace_repeated_bytes(2, kept_refs);
                new_groups.push(gm.encode());
            }
        }
    }
    if changed {
        fd_m.replace_repeated_bytes(1, new_groups);
        fd_obj.set_object_references(all_refs);
    }
    changed
}

fn remove_ref_from_z_order_archive(z_obj: &mut ArchiveObject, target_id: ObjectId) -> bool {
    let Some(zm) = z_obj.primary_message_mut() else {
        return false;
    };
    let mut changed = false;
    let mut kept = Vec::new();
    let mut kept_ids = Vec::new();
    for rb in zm.get_all_bytes(1) {
        if let Ok(rid) = decode_reference(rb) {
            if rid == target_id {
                changed = true;
                continue;
            }
            kept.push(encode_reference(rid));
            kept_ids.push(rid);
        }
    }
    if changed {
        zm.replace_repeated_bytes(1, kept);
        z_obj.set_object_references(kept_ids);
    }
    changed
}

fn reorder_z_order_archive(z_obj: &mut ArchiveObject, target_id: ObjectId, z_order: u32) -> bool {
    let Some(zm) = z_obj.primary_message_mut() else {
        return false;
    };
    let mut ids = Vec::new();
    for rb in zm.get_all_bytes(1) {
        if let Ok(rid) = decode_reference(rb) {
            ids.push(rid);
        }
    }
    let Some(pos) = ids.iter().position(|&id| id == target_id) else {
        return false;
    };
    ids.remove(pos);
    let insert_idx = (z_order as usize).min(ids.len());
    ids.insert(insert_idx, target_id);
    let encoded: Vec<Vec<u8>> = ids.iter().map(|&id| encode_reference(id)).collect();
    zm.replace_repeated_bytes(1, encoded);
    z_obj.set_object_references(ids);
    true
}

impl EditorSession {
    /// Begins a compound undo transaction group. Nested calls are balanced by [`Self::end_undo_group`].
    #[doc(hidden)]
    pub fn begin_undo_group(&mut self, label: &str) {
        if self.undo_group_depth == 0 {
            self.active_undo_group = Some(TransactionRecord {
                label: label.to_string(),
                coalesce_able: false,
                actions: Vec::new(),
            });
        }
        self.undo_group_depth = self.undo_group_depth.saturating_add(1);
    }

    /// Ends the current compound undo transaction group and commits it when closing the outermost group.
    #[doc(hidden)]
    pub fn end_undo_group(&mut self) -> bool {
        if self.undo_group_depth == 0 {
            return false;
        }
        self.undo_group_depth -= 1;
        if self.undo_group_depth == 0 {
            if let Some(group) = self.active_undo_group.take() {
                if !group.actions.is_empty() {
                    self.redo_stack.clear();
                    self.push_undo_transaction(group);
                    return true;
                }
            }
        }
        false
    }

    /// Returns whether an undo group is currently open.
    #[doc(hidden)]
    pub fn is_in_undo_group(&self) -> bool {
        self.undo_group_depth > 0
    }

    /// Enables or disables tracked-changes recording for subsequent text edits.
    #[doc(hidden)]
    pub fn set_track_changes_enabled(&mut self, enabled: bool) {
        self.track_changes_enabled = enabled;
    }

    /// Returns whether tracked-changes recording is currently enabled.
    #[doc(hidden)]
    pub fn is_track_changes_enabled(&self) -> bool {
        self.track_changes_enabled
    }

    /// Finds all UTF-16 matches for `needle` in body text under `opts`.
    #[doc(hidden)]
    pub fn find_matches(&self, needle: &str, opts: &FindReplaceOptions) -> Vec<FindMatch> {
        if needle.is_empty() {
            return Vec::new();
        }
        let haystack = &self.live_snap.text;
        let chars: Vec<(usize, char)> = haystack.char_indices().collect();
        let needle_chars: Vec<char> = if opts.case_sensitive {
            needle.chars().collect()
        } else {
            needle.to_lowercase().chars().collect()
        };
        if needle_chars.is_empty() || needle_chars.len() > chars.len() {
            return Vec::new();
        }

        let mut out = Vec::new();
        let mut i = 0usize;
        while i < chars.len() {
            let mut matched = true;
            let mut h_idx = i;
            let mut n_idx = 0usize;
            while n_idx < needle_chars.len() {
                if h_idx >= chars.len() {
                    matched = false;
                    break;
                }
                let hch = chars[h_idx].1;
                if opts.case_sensitive {
                    if hch != needle_chars[n_idx] {
                        matched = false;
                        break;
                    }
                    n_idx += 1;
                    h_idx += 1;
                } else {
                    let mut ok = true;
                    for lch in hch.to_lowercase() {
                        if n_idx >= needle_chars.len() || lch != needle_chars[n_idx] {
                            ok = false;
                            break;
                        }
                        n_idx += 1;
                    }
                    if !ok {
                        matched = false;
                        break;
                    }
                    h_idx += 1;
                }
            }

            if matched {
                let before_ok = !opts.whole_word || i == 0 || !is_word_char(chars[i - 1].1);
                let after_ok =
                    !opts.whole_word || h_idx >= chars.len() || !is_word_char(chars[h_idx].1);
                if before_ok && after_ok {
                    let start_byte = chars[i].0;
                    let end_byte = if h_idx < chars.len() {
                        chars[h_idx].0
                    } else {
                        haystack.len()
                    };
                    if let (Ok(su), Ok(eu)) = (
                        self.utf_index.to_utf16(Utf8Offset(start_byte)),
                        self.utf_index.to_utf16(Utf8Offset(end_byte)),
                    ) {
                        out.push(FindMatch {
                            start_utf16: su.0,
                            end_utf16: eu.0,
                            matched_text: haystack[start_byte..end_byte].to_string(),
                        });
                        i = h_idx;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out
    }

    /// Finds and replaces occurrences of `needle` with `replacement` in a single undoable transaction.
    #[doc(hidden)]
    pub fn find_and_replace(
        &mut self,
        needle: &str,
        replacement: &str,
        opts: &FindReplaceOptions,
    ) -> Result<usize, EditError> {
        let mut matches = self.find_matches(needle, opts);
        if let Some(limit) = opts.max_replacements {
            matches.truncate(limit);
        }
        if matches.is_empty() {
            return Ok(0);
        }
        let intervals: Vec<FusedReplaceInterval> = matches
            .iter()
            .map(|m| FusedReplaceInterval {
                start_utf16: m.start_utf16,
                end_utf16: m.end_utf16,
                replacement: replacement.to_string(),
            })
            .collect();
        let count = intervals.len();
        self.apply_fused_intervals(&intervals, "find_and_replace")?;
        Ok(count)
    }

    /// Toggles bullet or numbered list formatting on the paragraph containing `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn toggle_list(
        &mut self,
        paragraph_utf16_pos: Utf16Offset,
        kind: ListKind,
    ) -> Result<ListKind, EditError> {
        let (p_start_u16, p_end_u16) = paragraph_bounds_u16(self, paragraph_utf16_pos)?;
        let list_styles = self.doc.list_styles()?;
        let active_kind = self
            .live_snap
            .list_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= p_start_u16)
            .and_then(|r| r.style_id)
            .and_then(|id| list_styles.get(&id).copied())
            .unwrap_or(ListKind::None);

        let target_kind = if active_kind == kind || kind == ListKind::None {
            ListKind::None
        } else {
            kind
        };

        let mut actions = Vec::new();
        let new_style_id = match target_kind {
            ListKind::None => None,
            ListKind::Bullet | ListKind::Numbered => {
                if let Some((&existing_id, _)) = list_styles.iter().find(|(_, &k)| k == target_kind)
                {
                    Some(existing_id)
                } else {
                    let lid = self.doc.allocate_object_id()?;
                    let lobj = build_list_style_object(lid, self.doc.stylesheet_id, target_kind);
                    self.doc.upsert_stylesheet_style(lobj.clone())?;
                    actions.push(UndoAction::IwaObjectPatch {
                        component: "Index/DocumentStylesheet.iwa".to_string(),
                        object_id: lid,
                        prev: None,
                        next: Some(lobj),
                    });
                    Some(lid)
                }
            }
        };

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        if self.live_snap.list_runs.is_empty() && p_start_u16 > 0 {
            self.live_snap.list_runs.push(StyleRun {
                utf16_index: 0,
                style_id: None,
            });
        }
        splice_style_run(
            &mut self.live_snap.list_runs,
            p_start_u16,
            p_end_u16,
            new_style_id,
            self.utf_index.total_utf16().0,
        );
        if target_kind == ListKind::None {
            set_para_data_level(&mut self.live_snap.para_data, p_start_u16, 0);
        }
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        let p_idx = self.para_spans.paragraph_at_utf16(p_start_u16);
        self.dirty_paragraphs.insert(p_idx as u64);

        actions.push(UndoAction::TextDelta {
            start_u16: p_start_u16,
            old_end_u16: p_start_u16,
            new_end_u16: p_start_u16,
            removed_text: String::new(),
            inserted_text: String::new(),
            prev_runs,
            next_runs,
        });
        self.record_transaction(TransactionRecord {
            label: "toggle_list".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(target_kind)
    }

    /// Increases list nesting level (up to level 8) for the paragraph containing `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn indent_list(&mut self, paragraph_utf16_pos: Utf16Offset) -> Result<u32, EditError> {
        let (p_start_u16, _) = paragraph_bounds_u16(self, paragraph_utf16_pos)?;
        let cur_level = self
            .live_snap
            .para_data
            .iter()
            .rev()
            .find(|d| d.utf16_index <= p_start_u16)
            .map(|d| d.first)
            .unwrap_or(0);
        let next_level = (cur_level + 1).min(8);
        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        set_para_data_level(&mut self.live_snap.para_data, p_start_u16, next_level);
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        let p_idx = self.para_spans.paragraph_at_utf16(p_start_u16);
        self.dirty_paragraphs.insert(p_idx as u64);
        self.record_transaction(TransactionRecord {
            label: "indent_list".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TextDelta {
                start_u16: p_start_u16,
                old_end_u16: p_start_u16,
                new_end_u16: p_start_u16,
                removed_text: String::new(),
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            }],
        });
        Ok(next_level)
    }

    /// Decreases list nesting level (down to level 0) for the paragraph containing `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn outdent_list(&mut self, paragraph_utf16_pos: Utf16Offset) -> Result<u32, EditError> {
        let (p_start_u16, _) = paragraph_bounds_u16(self, paragraph_utf16_pos)?;
        let cur_level = self
            .live_snap
            .para_data
            .iter()
            .rev()
            .find(|d| d.utf16_index <= p_start_u16)
            .map(|d| d.first)
            .unwrap_or(0);
        let next_level = cur_level.saturating_sub(1);
        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        set_para_data_level(&mut self.live_snap.para_data, p_start_u16, next_level);
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        let p_idx = self.para_spans.paragraph_at_utf16(p_start_u16);
        self.dirty_paragraphs.insert(p_idx as u64);
        self.record_transaction(TransactionRecord {
            label: "outdent_list".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TextDelta {
                start_u16: p_start_u16,
                old_end_u16: p_start_u16,
                new_end_u16: p_start_u16,
                removed_text: String::new(),
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            }],
        });
        Ok(next_level)
    }

    /// Applies paragraph spacing and indent overrides to the paragraph containing `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn set_paragraph_spacing_and_indents(
        &mut self,
        paragraph_utf16_pos: Utf16Offset,
        spec: &ParagraphSpacingIndents,
    ) -> Result<ObjectId, EditError> {
        let (p_start_u16, p_end_u16) = paragraph_bounds_u16(self, paragraph_utf16_pos)?;
        let active_base = self
            .live_snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= p_start_u16 && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .unwrap_or(ObjectId(101));

        let parent_style = self
            .doc
            .paragraph_styles()?
            .into_iter()
            .find(|s| s.id == active_base);

        let (
            alignment,
            keep_with_next,
            page_break_before,
            is_callout,
            first_indent,
            left_indent,
            space_before,
            space_after,
            font_size,
            bold,
            italic,
            font_family,
            text_color,
            line_spacing,
        ) = match parent_style {
            Some(p) => (
                p.alignment,
                p.keep_with_next,
                p.page_break_before,
                p.is_callout,
                spec.first_line_indent_pt.unwrap_or(p.first_line_indent_pt),
                spec.left_indent_pt.unwrap_or(p.left_indent_pt),
                spec.space_before_pt.unwrap_or(p.space_before_pt),
                spec.space_after_pt.unwrap_or(p.space_after_pt),
                p.font_size_pt,
                p.bold_heading,
                p.italic,
                if p.font_family.is_empty() {
                    None
                } else {
                    Some(p.font_family)
                },
                p.text_color,
                spec.line_spacing_multiple.or(p.line_spacing_multiple),
            ),
            None => (
                TextAlignment::Natural,
                false,
                false,
                false,
                spec.first_line_indent_pt.unwrap_or(0.0),
                spec.left_indent_pt.unwrap_or(0.0),
                spec.space_before_pt.unwrap_or(0.0),
                spec.space_after_pt.unwrap_or(6.0),
                11.0,
                false,
                false,
                None,
                None,
                spec.line_spacing_multiple,
            ),
        };

        let new_id = self.doc.allocate_object_id()?;
        let style_obj = build_paragraph_style_rich(
            new_id,
            self.doc.stylesheet_id,
            "Paragraph Spacing Variation",
            "",
            Some(active_base),
            true,
            alignment,
            keep_with_next,
            page_break_before,
            is_callout,
            first_indent,
            left_indent,
            space_before,
            space_after,
            font_size,
            bold,
            italic,
            font_family.as_deref(),
            text_color,
            line_spacing,
        );
        self.doc.upsert_stylesheet_style(style_obj.clone())?;

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        splice_style_run(
            &mut self.live_snap.para_runs,
            p_start_u16,
            p_end_u16,
            Some(new_id),
            self.utf_index.total_utf16().0,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        let p_idx = self.para_spans.paragraph_at_utf16(p_start_u16);
        self.dirty_paragraphs.insert(p_idx as u64);

        self.record_transaction(TransactionRecord {
            label: "set_paragraph_spacing_and_indents".to_string(),
            coalesce_able: false,
            actions: vec![
                UndoAction::IwaObjectPatch {
                    component: "Index/DocumentStylesheet.iwa".to_string(),
                    object_id: new_id,
                    prev: None,
                    next: Some(style_obj),
                },
                UndoAction::TextDelta {
                    start_u16: p_start_u16,
                    old_end_u16: p_start_u16,
                    new_end_u16: p_start_u16,
                    removed_text: String::new(),
                    inserted_text: String::new(),
                    prev_runs,
                    next_runs,
                },
            ],
        });
        Ok(new_id)
    }

    /// Attaches a comment to the UTF-16 range `[start, end)` and returns its highlight object ID.
    #[doc(hidden)]
    pub fn add_comment(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        author_name: Option<&str>,
        comment_text: &str,
    ) -> Result<ObjectId, EditError> {
        if start.0 >= end.0 {
            return Err(EditError::InvertedRange {
                start: start.0,
                end: end.0,
            });
        }
        let _ = self.utf_index.to_utf8(start)?;
        let _ = self.utf_index.to_utf8(end)?;

        let highlight_id = self.doc.allocate_object_id()?;
        let comment_id = self.doc.allocate_object_id()?;
        let author_id = if author_name.is_some_and(|a| !a.trim().is_empty()) {
            Some(self.doc.allocate_object_id()?)
        } else {
            None
        };
        let comment_objs = build_comment_objects(
            highlight_id,
            comment_id,
            author_id,
            author_name,
            comment_text,
        );
        let mut actions = Vec::with_capacity(comment_objs.len() + 1);
        for obj in &comment_objs {
            actions.push(UndoAction::IwaObjectPatch {
                component: "Index/Document.iwa".to_string(),
                object_id: obj.id,
                prev: None,
                next: Some(obj.clone()),
            });
        }
        self.doc.upsert_document_objects(comment_objs)?;

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        if self.live_snap.comment_runs.is_empty() && start.0 > 0 {
            self.live_snap.comment_runs.push(StyleRun {
                utf16_index: 0,
                style_id: None,
            });
        }
        splice_style_run(
            &mut self.live_snap.comment_runs,
            start.0,
            end.0,
            Some(highlight_id),
            self.utf_index.total_utf16().0,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        let p_idx = self.para_spans.paragraph_at_utf16(start.0);
        self.dirty_paragraphs.insert(p_idx as u64);

        actions.push(UndoAction::TextDelta {
            start_u16: start.0,
            old_end_u16: start.0,
            new_end_u16: start.0,
            removed_text: String::new(),
            inserted_text: String::new(),
            prev_runs,
            next_runs,
        });
        self.record_transaction(TransactionRecord {
            label: "add_comment".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(highlight_id)
    }

    /// Deletes a comment by its highlight (or comment) object ID.
    #[doc(hidden)]
    pub fn delete_comment(&mut self, highlight_id: ObjectId) -> Result<bool, EditError> {
        let has_run = self
            .live_snap
            .comment_runs
            .iter()
            .any(|r| r.style_id == Some(highlight_id));
        let prev_hl = capture_iwa_object(&mut self.doc, "Index/Document.iwa", highlight_id);
        if !has_run && prev_hl.is_none() {
            return Ok(false);
        }

        let mut actions = Vec::new();
        let linked_comment_id = prev_hl
            .as_ref()
            .and_then(|o| o.primary_message())
            .and_then(|m| m.get_bytes(1))
            .and_then(|b| decode_reference(b).ok());

        if let Some(hl_obj) = prev_hl {
            apply_iwa_object_patch(&mut self.doc, "Index/Document.iwa", highlight_id, None)?;
            actions.push(UndoAction::IwaObjectPatch {
                component: "Index/Document.iwa".to_string(),
                object_id: highlight_id,
                prev: Some(hl_obj),
                next: None,
            });
        }
        if let Some(cid) = linked_comment_id {
            if let Some(c_obj) = capture_iwa_object(&mut self.doc, "Index/Document.iwa", cid) {
                apply_iwa_object_patch(&mut self.doc, "Index/Document.iwa", cid, None)?;
                actions.push(UndoAction::IwaObjectPatch {
                    component: "Index/Document.iwa".to_string(),
                    object_id: cid,
                    prev: Some(c_obj),
                    next: None,
                });
            }
        }

        if has_run {
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            for run in &mut self.live_snap.comment_runs {
                if run.style_id == Some(highlight_id) {
                    run.style_id = None;
                }
            }
            self.live_snap
                .comment_runs
                .dedup_by(|a, b| a.style_id == b.style_id);
            if self
                .live_snap
                .comment_runs
                .iter()
                .all(|r| r.style_id.is_none())
            {
                self.live_snap.comment_runs.clear();
            }
            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            actions.push(UndoAction::TextDelta {
                start_u16: 0,
                old_end_u16: 0,
                new_end_u16: 0,
                removed_text: String::new(),
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            });
        }

        self.mark_all_paragraphs_dirty();
        self.record_transaction(TransactionRecord {
            label: "delete_comment".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(true)
    }

    /// Marks a comment as resolved or unresolved by highlight (or comment) object ID.
    #[doc(hidden)]
    pub fn resolve_comment(
        &mut self,
        highlight_id: ObjectId,
        resolved: bool,
    ) -> Result<bool, EditError> {
        let target_comment_id =
            match capture_iwa_object(&mut self.doc, "Index/Document.iwa", highlight_id) {
                Some(o) if o.primary_type() == Some(MSG_COMMENT_STORAGE) => o
                    .primary_message()
                    .and_then(|m| m.get_bytes(1))
                    .and_then(|b| decode_reference(b).ok())
                    .unwrap_or(highlight_id),
                Some(o) if o.primary_type() == Some(MSG_COMMENT) => highlight_id,
                _ => return Ok(false),
            };
        let Some(prev_obj) =
            capture_iwa_object(&mut self.doc, "Index/Document.iwa", target_comment_id)
        else {
            return Ok(false);
        };
        let mut next_obj = prev_obj.clone();
        if let Some(cm) = next_obj.primary_message_mut() {
            cm.set_bool(COMMENT_RESOLVED_FIELD, resolved);
        }
        apply_iwa_object_patch(
            &mut self.doc,
            "Index/Document.iwa",
            target_comment_id,
            Some(&next_obj),
        )?;
        self.record_transaction(TransactionRecord {
            label: "resolve_comment".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::IwaObjectPatch {
                component: "Index/Document.iwa".to_string(),
                object_id: target_comment_id,
                prev: Some(prev_obj),
                next: Some(next_obj),
            }],
        });
        Ok(true)
    }

    /// Returns whether the comment referenced by `highlight_id` is marked resolved.
    #[doc(hidden)]
    pub fn is_comment_resolved(&mut self, highlight_id: ObjectId) -> Result<bool, EditError> {
        let target_comment_id =
            match capture_iwa_object(&mut self.doc, "Index/Document.iwa", highlight_id) {
                Some(o) if o.primary_type() == Some(MSG_COMMENT_STORAGE) => o
                    .primary_message()
                    .and_then(|m| m.get_bytes(1))
                    .and_then(|b| decode_reference(b).ok())
                    .unwrap_or(highlight_id),
                Some(o) if o.primary_type() == Some(MSG_COMMENT) => highlight_id,
                _ => return Ok(false),
            };
        let resolved = capture_iwa_object(&mut self.doc, "Index/Document.iwa", target_comment_id)
            .and_then(|o| {
                o.primary_message()
                    .and_then(|m| m.get_bool(COMMENT_RESOLVED_FIELD))
            })
            .unwrap_or(false);
        Ok(resolved)
    }

    /// Accepts a single tracked insertion or deletion identified by `change_id`.
    #[doc(hidden)]
    pub fn accept_tracked_change_at(&mut self, change_id: ObjectId) -> Result<bool, EditError> {
        let total_u16 = self.utf_index.total_utf16().0;
        let ins_spans = paired_object_spans(&self.live_snap.insertion_runs, total_u16);
        if ins_spans.iter().any(|&(_, _, cid)| cid == change_id) {
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            for run in &mut self.live_snap.insertion_runs {
                if run.style_id == Some(change_id) {
                    run.style_id = None;
                }
            }
            self.live_snap
                .insertion_runs
                .dedup_by(|a, b| a.style_id == b.style_id);
            if self
                .live_snap
                .insertion_runs
                .iter()
                .all(|r| r.style_id.is_none())
            {
                self.live_snap.insertion_runs.clear();
            }
            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            self.mark_all_paragraphs_dirty();
            self.record_transaction(TransactionRecord {
                label: "accept_tracked_change".to_string(),
                coalesce_able: false,
                actions: vec![UndoAction::TextDelta {
                    start_u16: 0,
                    old_end_u16: 0,
                    new_end_u16: 0,
                    removed_text: String::new(),
                    inserted_text: String::new(),
                    prev_runs,
                    next_runs,
                }],
            });
            return Ok(true);
        }

        let del_spans: Vec<(u32, u32)> =
            paired_object_spans(&self.live_snap.deletion_runs, total_u16)
                .into_iter()
                .filter(|&(_, _, cid)| cid == change_id)
                .map(|(s, e, _)| (s, e))
                .collect();
        if del_spans.is_empty() {
            return Ok(false);
        }

        let mut actions = Vec::new();
        for &(s_u16, e_u16) in del_spans.iter().rev() {
            let b_start = self.utf_index.to_utf8(Utf16Offset(s_u16))?.0;
            let b_end = self.utf_index.to_utf8(Utf16Offset(e_u16))?.0;
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            let removed_text = self.live_snap.text[b_start..b_end].to_string();
            let spans_nl = removed_text.contains('\n');
            for run in &mut self.live_snap.deletion_runs {
                if run.style_id == Some(change_id) {
                    run.style_id = None;
                }
            }
            self.live_snap.text.replace_range(b_start..b_end, "");
            shift_all_snapshot_tables(&mut self.live_snap, s_u16, e_u16, 0);
            self.live_snap
                .deletion_runs
                .dedup_by(|a, b| a.style_id == b.style_id);
            if self
                .live_snap
                .deletion_runs
                .iter()
                .all(|r| r.style_id.is_none())
            {
                self.live_snap.deletion_runs.clear();
            }
            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            self.rebuild_indices_and_mark_dirty(s_u16, spans_nl);
            actions.push(UndoAction::TextDelta {
                start_u16: s_u16,
                old_end_u16: e_u16,
                new_end_u16: s_u16,
                removed_text,
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            });
        }
        self.record_transaction(TransactionRecord {
            label: "accept_tracked_change".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(true)
    }

    /// Rejects a single tracked insertion or deletion identified by `change_id`.
    #[doc(hidden)]
    pub fn reject_tracked_change_at(&mut self, change_id: ObjectId) -> Result<bool, EditError> {
        let total_u16 = self.utf_index.total_utf16().0;
        let del_spans = paired_object_spans(&self.live_snap.deletion_runs, total_u16);
        if del_spans.iter().any(|&(_, _, cid)| cid == change_id) {
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            for run in &mut self.live_snap.deletion_runs {
                if run.style_id == Some(change_id) {
                    run.style_id = None;
                }
            }
            self.live_snap
                .deletion_runs
                .dedup_by(|a, b| a.style_id == b.style_id);
            if self
                .live_snap
                .deletion_runs
                .iter()
                .all(|r| r.style_id.is_none())
            {
                self.live_snap.deletion_runs.clear();
            }
            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            self.mark_all_paragraphs_dirty();
            self.record_transaction(TransactionRecord {
                label: "reject_tracked_change".to_string(),
                coalesce_able: false,
                actions: vec![UndoAction::TextDelta {
                    start_u16: 0,
                    old_end_u16: 0,
                    new_end_u16: 0,
                    removed_text: String::new(),
                    inserted_text: String::new(),
                    prev_runs,
                    next_runs,
                }],
            });
            return Ok(true);
        }

        let ins_spans: Vec<(u32, u32)> =
            paired_object_spans(&self.live_snap.insertion_runs, total_u16)
                .into_iter()
                .filter(|&(_, _, cid)| cid == change_id)
                .map(|(s, e, _)| (s, e))
                .collect();
        if ins_spans.is_empty() {
            return Ok(false);
        }

        let mut actions = Vec::new();
        for &(s_u16, e_u16) in ins_spans.iter().rev() {
            let b_start = self.utf_index.to_utf8(Utf16Offset(s_u16))?.0;
            let b_end = self.utf_index.to_utf8(Utf16Offset(e_u16))?.0;
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            let removed_text = self.live_snap.text[b_start..b_end].to_string();
            let spans_nl = removed_text.contains('\n');
            for run in &mut self.live_snap.insertion_runs {
                if run.style_id == Some(change_id) {
                    run.style_id = None;
                }
            }
            self.live_snap.text.replace_range(b_start..b_end, "");
            shift_all_snapshot_tables(&mut self.live_snap, s_u16, e_u16, 0);
            self.live_snap
                .insertion_runs
                .dedup_by(|a, b| a.style_id == b.style_id);
            if self
                .live_snap
                .insertion_runs
                .iter()
                .all(|r| r.style_id.is_none())
            {
                self.live_snap.insertion_runs.clear();
            }
            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            self.rebuild_indices_and_mark_dirty(s_u16, spans_nl);
            actions.push(UndoAction::TextDelta {
                start_u16: s_u16,
                old_end_u16: e_u16,
                new_end_u16: s_u16,
                removed_text,
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            });
        }
        self.record_transaction(TransactionRecord {
            label: "reject_tracked_change".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(true)
    }

    /// Updates page dimensions, margins, paper ID, and header/footer text as an undoable edit.
    #[doc(hidden)]
    pub fn set_page_setup(&mut self, setup: PageSetup) -> Result<(), EditError> {
        self.flush_to_document()?;
        let before = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        {
            let doc_objs = self
                .doc
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(EditError::Model(ModelError::NotPagesDocument))?
                .decode_mut()
                .map_err(ModelError::from)?;
            let root = doc_objs
                .iter_mut()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                .ok_or(EditError::Model(ModelError::NotPagesDocument))?;
            let msg = root
                .primary_message_mut()
                .ok_or(EditError::Model(ModelError::NotPagesDocument))?;
            msg.set_f32(30, setup.page_width_pt.max(72.0));
            msg.set_f32(31, setup.page_height_pt.max(72.0));
            msg.set_f32(32, setup.left_margin_pt.max(0.0));
            msg.set_f32(33, setup.right_margin_pt.max(0.0));
            msg.set_f32(34, setup.top_margin_pt.max(0.0));
            msg.set_f32(35, setup.bottom_margin_pt.max(0.0));
            msg.set_f32(36, setup.header_margin_pt.max(0.0));
            msg.set_f32(37, setup.footer_margin_pt.max(0.0));
            if !setup.paper_id.is_empty() {
                msg.set_str(44, &setup.paper_id);
            }
        }
        self.doc.meta_generation = self.doc.meta_generation.wrapping_add(1);
        self.doc
            .set_header_footer(&setup.header_text, &setup.footer_text)?;
        let after = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        let mut actions = Vec::new();
        push_component_diff_patches("Index/Document.iwa", &before, &after, &mut actions);
        self.mark_all_paragraphs_dirty();
        self.record_transaction(TransactionRecord {
            label: "set_page_setup".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(())
    }

    /// Updates footnote text for `footnote_number` as an undoable edit.
    #[doc(hidden)]
    pub fn update_footnote_text(
        &mut self,
        footnote_number: u32,
        new_text: &str,
    ) -> Result<(), EditError> {
        self.flush_to_document()?;
        let before = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        self.doc.update_footnote_text(footnote_number, new_text)?;
        let after = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        let mut actions = Vec::new();
        push_component_diff_patches("Index/Document.iwa", &before, &after, &mut actions);
        self.mark_all_paragraphs_dirty();
        self.record_transaction(TransactionRecord {
            label: "update_footnote_text".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(())
    }

    fn mutate_table_snapshot<F>(
        &mut self,
        table_idx: usize,
        label: &str,
        mutate: F,
    ) -> Result<(), EditError>
    where
        F: FnOnce(&mut PagesTable) -> Result<(), EditError>,
    {
        self.flush_to_document()?;
        let mut tables = self.doc.tables()?;
        let tbl = tables
            .get_mut(table_idx)
            .ok_or(EditError::TableIndexOutOfBounds(table_idx))?;
        let old_table = Box::new(tbl.clone());
        mutate(tbl)?;
        let new_table = Box::new(tbl.clone());
        let objs = encode_table_archive_objects(&new_table);
        let anchor = new_table.anchor_utf16;
        self.doc.upsert_document_objects(objs)?;
        let p_idx = self.para_spans.paragraph_at_utf16(anchor);
        self.dirty_paragraphs.insert(p_idx as u64);
        self.record_transaction(TransactionRecord {
            label: label.to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TableSnapshotDelta {
                old_table,
                new_table,
            }],
        });
        Ok(())
    }

    /// Inserts a blank row at `at_row` (clamped to `0..=rows`) in table `table_idx`.
    #[doc(hidden)]
    pub fn table_insert_row(&mut self, table_idx: usize, at_row: u32) -> Result<(), EditError> {
        self.mutate_table_snapshot(table_idx, "table_insert_row", |tbl| {
            let pos = at_row.min(tbl.rows);
            let mut new_cells = BTreeMap::new();
            for ((r, c), mut cell) in std::mem::take(&mut tbl.cells) {
                if r < pos && r + (cell.row_span.max(1) as u32) > pos {
                    cell.row_span = cell.row_span.saturating_add(1);
                }
                let nr = if r >= pos { r + 1 } else { r };
                new_cells.insert((nr, c), cell);
            }
            tbl.cells = new_cells;
            tbl.ext.formulas = shift_map_rows_insert(&tbl.ext.formulas, pos);
            tbl.ext.formats = shift_map_rows_insert(&tbl.ext.formats, pos);
            tbl.ext.cond_rules = shift_map_rows_insert(&tbl.ext.cond_rules, pos);
            tbl.ext.borders = shift_map_rows_insert(&tbl.ext.borders, pos);
            tbl.ext.rich_styles = shift_map_rows_insert(&tbl.ext.rich_styles, pos);
            tbl.ext.typed_values = shift_map_rows_insert(&tbl.ext.typed_values, pos);
            tbl.ext.hidden_rows = tbl
                .ext
                .hidden_rows
                .iter()
                .map(|&r| if r >= pos { r + 1 } else { r })
                .collect();
            if !tbl.ext.row_heights_pt.is_empty() {
                let idx = (pos as usize).min(tbl.ext.row_heights_pt.len());
                tbl.ext
                    .row_heights_pt
                    .insert(idx, tbl.default_row_height_pt);
            }
            if pos < tbl.header_rows {
                tbl.header_rows += 1;
            }
            tbl.rows = tbl.rows.saturating_add(1);
            Ok(())
        })
    }

    /// Deletes row `row` from table `table_idx` (refuses to delete the final remaining row).
    #[doc(hidden)]
    pub fn table_delete_row(&mut self, table_idx: usize, row: u32) -> Result<(), EditError> {
        self.mutate_table_snapshot(table_idx, "table_delete_row", |tbl| {
            if row >= tbl.rows || tbl.rows <= 1 {
                return Err(EditError::TableIndexOutOfBounds(row as usize));
            }
            let mut new_cells = BTreeMap::new();
            for ((r, c), mut cell) in std::mem::take(&mut tbl.cells) {
                if r == row {
                    continue;
                }
                if r < row && r + (cell.row_span.max(1) as u32) > row {
                    cell.row_span = cell.row_span.saturating_sub(1).max(1);
                }
                let nr = if r > row { r - 1 } else { r };
                new_cells.insert((nr, c), cell);
            }
            tbl.cells = new_cells;
            tbl.ext.formulas = shift_map_rows_delete(&tbl.ext.formulas, row);
            tbl.ext.formats = shift_map_rows_delete(&tbl.ext.formats, row);
            tbl.ext.cond_rules = shift_map_rows_delete(&tbl.ext.cond_rules, row);
            tbl.ext.borders = shift_map_rows_delete(&tbl.ext.borders, row);
            tbl.ext.rich_styles = shift_map_rows_delete(&tbl.ext.rich_styles, row);
            tbl.ext.typed_values = shift_map_rows_delete(&tbl.ext.typed_values, row);
            tbl.ext.hidden_rows = tbl
                .ext
                .hidden_rows
                .iter()
                .filter(|&&r| r != row)
                .map(|&r| if r > row { r - 1 } else { r })
                .collect();
            if (row as usize) < tbl.ext.row_heights_pt.len() {
                tbl.ext.row_heights_pt.remove(row as usize);
            }
            if row < tbl.header_rows {
                tbl.header_rows = tbl.header_rows.saturating_sub(1);
            }
            tbl.rows -= 1;
            Ok(())
        })
    }

    /// Inserts a blank column at `at_col` (clamped to `0..=cols`) in table `table_idx`.
    #[doc(hidden)]
    pub fn table_insert_column(&mut self, table_idx: usize, at_col: u32) -> Result<(), EditError> {
        self.mutate_table_snapshot(table_idx, "table_insert_column", |tbl| {
            let pos = at_col.min(tbl.cols);
            let mut new_cells = BTreeMap::new();
            for ((r, c), mut cell) in std::mem::take(&mut tbl.cells) {
                if c < pos && c + (cell.col_span.max(1) as u32) > pos {
                    cell.col_span = cell.col_span.saturating_add(1);
                }
                let nc = if c >= pos { c + 1 } else { c };
                new_cells.insert((r, nc), cell);
            }
            tbl.cells = new_cells;
            tbl.ext.formulas = shift_map_cols_insert(&tbl.ext.formulas, pos);
            tbl.ext.formats = shift_map_cols_insert(&tbl.ext.formats, pos);
            tbl.ext.cond_rules = shift_map_cols_insert(&tbl.ext.cond_rules, pos);
            tbl.ext.borders = shift_map_cols_insert(&tbl.ext.borders, pos);
            tbl.ext.rich_styles = shift_map_cols_insert(&tbl.ext.rich_styles, pos);
            tbl.ext.typed_values = shift_map_cols_insert(&tbl.ext.typed_values, pos);
            let default_w = tbl.col_widths_pt.last().copied().unwrap_or(100.0);
            let idx = (pos as usize).min(tbl.col_widths_pt.len());
            tbl.col_widths_pt.insert(idx, default_w);
            tbl.cols = tbl.cols.saturating_add(1);
            Ok(())
        })
    }

    /// Deletes column `col` from table `table_idx` (refuses to delete the final remaining column).
    #[doc(hidden)]
    pub fn table_delete_column(&mut self, table_idx: usize, col: u32) -> Result<(), EditError> {
        self.mutate_table_snapshot(table_idx, "table_delete_column", |tbl| {
            if col >= tbl.cols || tbl.cols <= 1 {
                return Err(EditError::TableIndexOutOfBounds(col as usize));
            }
            let mut new_cells = BTreeMap::new();
            for ((r, c), mut cell) in std::mem::take(&mut tbl.cells) {
                if c == col {
                    continue;
                }
                if c < col && c + (cell.col_span.max(1) as u32) > col {
                    cell.col_span = cell.col_span.saturating_sub(1).max(1);
                }
                let nc = if c > col { c - 1 } else { c };
                new_cells.insert((r, nc), cell);
            }
            tbl.cells = new_cells;
            tbl.ext.formulas = shift_map_cols_delete(&tbl.ext.formulas, col);
            tbl.ext.formats = shift_map_cols_delete(&tbl.ext.formats, col);
            tbl.ext.cond_rules = shift_map_cols_delete(&tbl.ext.cond_rules, col);
            tbl.ext.borders = shift_map_cols_delete(&tbl.ext.borders, col);
            tbl.ext.rich_styles = shift_map_cols_delete(&tbl.ext.rich_styles, col);
            tbl.ext.typed_values = shift_map_cols_delete(&tbl.ext.typed_values, col);
            if (col as usize) < tbl.col_widths_pt.len() {
                tbl.col_widths_pt.remove(col as usize);
            }
            tbl.cols -= 1;
            Ok(())
        })
    }

    /// Merges a rectangular region `[start_row..start_row+row_span, start_col..start_col+col_span)` in table `table_idx`.
    #[doc(hidden)]
    pub fn table_merge_cells(
        &mut self,
        table_idx: usize,
        start_row: u32,
        start_col: u32,
        row_span: u16,
        col_span: u16,
    ) -> Result<(), EditError> {
        self.mutate_table_snapshot(table_idx, "table_merge_cells", |tbl| {
            let rs = row_span.max(1) as u32;
            let cs = col_span.max(1) as u32;
            if start_row.saturating_add(rs) > tbl.rows || start_col.saturating_add(cs) > tbl.cols {
                return Err(EditError::TableIndexOutOfBounds(start_row as usize));
            }
            for dr in 0..rs {
                for dc in 0..cs {
                    if dr != 0 || dc != 0 {
                        if let Some(covered) = tbl.cells.get_mut(&(start_row + dr, start_col + dc))
                        {
                            covered.row_span = 1;
                            covered.col_span = 1;
                        }
                    }
                }
            }
            tbl.set_merge_span(start_row, start_col, row_span.max(1), col_span.max(1));
            Ok(())
        })
    }

    /// Sets or clears a spreadsheet formula string on `(row, col)` of table `table_idx`.
    #[doc(hidden)]
    pub fn table_set_cell_formula(
        &mut self,
        table_idx: usize,
        row: u32,
        col: u32,
        formula: Option<&str>,
    ) -> Result<(), EditError> {
        self.mutate_table_snapshot(table_idx, "table_set_cell_formula", |tbl| {
            if row >= tbl.rows || col >= tbl.cols {
                return Err(EditError::TableIndexOutOfBounds(row as usize));
            }
            match formula.map(str::trim).filter(|s| !s.is_empty()) {
                Some(f) => tbl.set_formula(row, col, f),
                None => {
                    tbl.ext.formulas.remove(&(row, col));
                }
            }
            Ok(())
        })
    }

    /// Updates frame coordinates, dimensions, and optional rotation on a floating shape or drawable node.
    #[doc(hidden)]
    pub fn update_drawable_frame(
        &mut self,
        drawable_id: ObjectId,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
        rotation_deg: Option<f32>,
    ) -> Result<bool, EditError> {
        self.flush_to_document()?;
        let Some(prev_obj) = capture_iwa_object(&mut self.doc, "Index/Document.iwa", drawable_id)
        else {
            return Ok(false);
        };
        let mut next_obj = prev_obj.clone();
        let updated = match next_obj.primary_type() {
            Some(MSG_SHAPE_INFO) => mutate_shape_info_drawable(&mut next_obj, |dr| {
                let updated_geom = update_geometry_bytes(
                    dr.get_bytes(1),
                    x_pt,
                    y_pt,
                    width_pt,
                    height_pt,
                    rotation_deg,
                );
                dr.set_bytes(1, updated_geom);
            }),
            Some(tid) if is_tsd_drawable_type(tid) => {
                mutate_tsd_drawable_envelope(&mut next_obj, |dr| {
                    let updated_geom = update_geometry_bytes(
                        dr.get_bytes(1),
                        x_pt,
                        y_pt,
                        width_pt,
                        height_pt,
                        rotation_deg,
                    );
                    dr.set_bytes(1, updated_geom);
                })
            }
            _ => return Ok(false),
        };
        if !updated {
            return Ok(false);
        }
        apply_iwa_object_patch(
            &mut self.doc,
            "Index/Document.iwa",
            drawable_id,
            Some(&next_obj),
        )?;
        self.mark_all_paragraphs_dirty();
        self.record_transaction(TransactionRecord {
            label: "update_drawable_frame".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::IwaObjectPatch {
                component: "Index/Document.iwa".to_string(),
                object_id: drawable_id,
                prev: Some(prev_obj),
                next: Some(next_obj),
            }],
        });
        Ok(true)
    }

    /// Deletes a floating shape or drawable node and cleans up its page/z-order/anchor references.
    #[doc(hidden)]
    pub fn delete_drawable(&mut self, drawable_id: ObjectId) -> Result<bool, EditError> {
        self.flush_to_document()?;
        let before = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        let Some(target) = before.get(&drawable_id) else {
            return Ok(false);
        };
        let is_drawable = matches!(target.primary_type(), Some(MSG_SHAPE_INFO))
            || target.primary_type().is_some_and(is_tsd_drawable_type);
        if !is_drawable {
            return Ok(false);
        }

        let linked_att_ids: Vec<ObjectId> = before
            .values()
            .filter(|o| o.primary_type() == Some(MSG_DRAWABLE_ATTACHMENT))
            .filter(|o| {
                o.primary_message()
                    .and_then(|m| m.get_bytes(1))
                    .and_then(|b| decode_reference(b).ok())
                    == Some(drawable_id)
            })
            .map(|o| o.id)
            .collect();

        let mut actions = Vec::new();
        {
            let doc_objs = self
                .doc
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(EditError::Model(ModelError::NotPagesDocument))?
                .decode_mut()
                .map_err(ModelError::from)?;
            doc_objs.retain(|o| o.id != drawable_id && !linked_att_ids.contains(&o.id));
            for obj in doc_objs.iter_mut() {
                if obj.primary_type() == Some(MSG_FLOATING_DRAWABLES) {
                    let _ = remove_ref_from_floating_drawables(obj, drawable_id);
                } else if obj.primary_type() == Some(MSG_DRAWABLES_Z_ORDER) {
                    let _ = remove_ref_from_z_order_archive(obj, drawable_id);
                }
            }
        }
        self.doc.meta_generation = self.doc.meta_generation.wrapping_add(1);
        let after = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        push_component_diff_patches("Index/Document.iwa", &before, &after, &mut actions);

        if !linked_att_ids.is_empty() {
            let mut anchor_positions: Vec<u32> = self
                .live_snap
                .attachment_runs
                .iter()
                .filter(|r| r.style_id.is_some_and(|id| linked_att_ids.contains(&id)))
                .map(|r| r.utf16_index)
                .collect();
            anchor_positions.sort_unstable();
            anchor_positions.dedup();
            for pos in anchor_positions.into_iter().rev() {
                let next = pos + 1;
                if let (Ok(bs), Ok(be)) = (
                    self.utf_index.to_utf8(Utf16Offset(pos)),
                    self.utf_index.to_utf8(Utf16Offset(next)),
                ) {
                    let prev_runs = RunTablesBackup::capture(&self.live_snap);
                    let removed = self.live_snap.text[bs.0..be.0].to_string();
                    self.live_snap
                        .attachment_runs
                        .retain(|r| !r.style_id.is_some_and(|id| linked_att_ids.contains(&id)));
                    self.live_snap.text.replace_range(bs.0..be.0, "");
                    shift_all_snapshot_tables(&mut self.live_snap, pos, next, 0);
                    let next_runs = RunTablesBackup::capture(&self.live_snap);
                    self.snap_dirty_for_doc = true;
                    self.rebuild_indices_and_mark_dirty(pos, removed.contains('\n'));
                    actions.push(UndoAction::TextDelta {
                        start_u16: pos,
                        old_end_u16: next,
                        new_end_u16: pos,
                        removed_text: removed,
                        inserted_text: String::new(),
                        prev_runs,
                        next_runs,
                    });
                }
            }
        }

        self.mark_all_paragraphs_dirty();
        self.record_transaction(TransactionRecord {
            label: "delete_drawable".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(true)
    }

    /// Sets the Z-order of a floating shape or drawable node as an undoable edit.
    #[doc(hidden)]
    pub fn set_drawable_z_order(
        &mut self,
        drawable_id: ObjectId,
        z_order: u32,
    ) -> Result<bool, EditError> {
        self.flush_to_document()?;
        let before = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        if !before.contains_key(&drawable_id) {
            return Ok(false);
        }
        let mut updated = false;
        {
            let doc_objs = self
                .doc
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(EditError::Model(ModelError::NotPagesDocument))?
                .decode_mut()
                .map_err(ModelError::from)?;
            for obj in doc_objs.iter_mut() {
                if obj.id == drawable_id {
                    updated = match obj.primary_type() {
                        Some(MSG_SHAPE_INFO) => mutate_shape_info_drawable(obj, |dr| {
                            dr.set_varint(15, z_order as u64);
                        }),
                        Some(tid) if is_tsd_drawable_type(tid) => {
                            mutate_tsd_drawable_envelope(obj, |dr| {
                                dr.set_varint(15, z_order as u64);
                            })
                        }
                        _ => false,
                    };
                } else if obj.primary_type() == Some(MSG_DRAWABLES_Z_ORDER) {
                    let _ = reorder_z_order_archive(obj, drawable_id, z_order);
                }
            }
        }
        if !updated {
            return Ok(false);
        }
        self.doc.meta_generation = self.doc.meta_generation.wrapping_add(1);
        let after = capture_component_objects(&mut self.doc, "Index/Document.iwa");
        let mut actions = Vec::new();
        push_component_diff_patches("Index/Document.iwa", &before, &after, &mut actions);
        self.mark_all_paragraphs_dirty();
        self.record_transaction(TransactionRecord {
            label: "set_drawable_z_order".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(true)
    }
}

fn shift_map_rows_insert<V: Clone>(
    map: &BTreeMap<(u32, u32), V>,
    pos: u32,
) -> BTreeMap<(u32, u32), V> {
    map.iter()
        .map(|(&(r, c), v)| ((if r >= pos { r + 1 } else { r }, c), v.clone()))
        .collect()
}

fn shift_map_rows_delete<V: Clone>(
    map: &BTreeMap<(u32, u32), V>,
    row: u32,
) -> BTreeMap<(u32, u32), V> {
    map.iter()
        .filter(|(&(r, _), _)| r != row)
        .map(|(&(r, c), v)| ((if r > row { r - 1 } else { r }, c), v.clone()))
        .collect()
}

fn shift_map_cols_insert<V: Clone>(
    map: &BTreeMap<(u32, u32), V>,
    pos: u32,
) -> BTreeMap<(u32, u32), V> {
    map.iter()
        .map(|(&(r, c), v)| ((r, if c >= pos { c + 1 } else { c }), v.clone()))
        .collect()
}

fn shift_map_cols_delete<V: Clone>(
    map: &BTreeMap<(u32, u32), V>,
    col: u32,
) -> BTreeMap<(u32, u32), V> {
    map.iter()
        .filter(|(&(_, c), _)| c != col)
        .map(|(&(r, c), v)| ((r, if c > col { c - 1 } else { c }), v.clone()))
        .collect()
}
