#![forbid(unsafe_code)]

use crate::bit_rank::BitRankUtfIndex;
use crate::ops;
use pgx2_model::{
    build_character_style_object, build_footnote_objects, build_hyperlink_object,
    encode_table_archive_objects, BodyStorageSnapshot, CharacterStyleSummary, ColumnLayoutSpec,
    FloatingShape, ModelError, PagesDocument, PagesTable, ParaDataEntry, SectionStartKind,
    ShapeAnchor, StyleRun, TableCell, TextAlignment, MSG_CHANGE, OBJECT_REPLACEMENT_CHAR,
    SECTION_BREAK_CHAR,
};
use pgx2_wire::{ArchiveObject, DirtyBitSet, ObjectId, RawMessage};
use std::fmt;

/// Type alias `UtfIndex` for `pgx2-edit`.
pub type UtfIndex = BitRankUtfIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Utf8Offset(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Utf16Offset(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImeComposition {
    pub start: Utf16Offset,
    pub end: Utf16Offset,
}

impl ImeComposition {
    pub const fn new(start: Utf16Offset, end: Utf16Offset) -> Self {
        Self { start, end }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FusedReplaceInterval {
    pub start_utf16: u32,
    pub end_utf16: u32,
    pub replacement: String,
}

impl FusedReplaceInterval {
    pub fn new(start_utf16: u32, end_utf16: u32, replacement: impl Into<String>) -> Self {
        Self {
            start_utf16,
            end_utf16,
            replacement: replacement.into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParagraphSpanIndex {
    packed_spans: Vec<u64>,
}

impl ParagraphSpanIndex {
    pub fn build(text: &str) -> Self {
        let mut packed_spans = Vec::with_capacity(text.bytes().filter(|&b| b == b'\n').count() + 1);
        let mut cur_u16 = 0u32;
        for raw_para in text.split('\n') {
            let len_u16 = raw_para.encode_utf16().count() as u32;
            let word = (cur_u16 as u64) | ((len_u16 as u64) << 32);
            packed_spans.push(word);
            cur_u16 = cur_u16.saturating_add(len_u16).saturating_add(1);
        }
        if packed_spans.is_empty() {
            packed_spans.push(0);
        }
        Self { packed_spans }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.packed_spans.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.packed_spans.is_empty()
    }

    #[inline]
    pub fn unpack(&self, para_idx: usize) -> Option<(u32, u32)> {
        let w = *self.packed_spans.get(para_idx)?;
        let start = (w & 0xFFFF_FFFF) as u32;
        let len = (w >> 32) as u32;
        Some((start, len))
    }

    #[inline]
    pub fn paragraph_at_utf16(&self, pos_u16: u32) -> usize {
        match self
            .packed_spans
            .binary_search_by(|&w| ((w & 0xFFFF_FFFF) as u32).cmp(&pos_u16))
        {
            Ok(idx) => idx,
            Err(ins) => ins.saturating_sub(1),
        }
    }

    pub fn shift_single_paragraph_delta(&mut self, para_idx: usize, delta_u16: i64) {
        if para_idx >= self.packed_spans.len() {
            return;
        }
        let w = self.packed_spans[para_idx];
        let start = (w & 0xFFFF_FFFF) as u32;
        let old_len = (w >> 32) as i64;
        let new_len = (old_len + delta_u16).max(0) as u32;
        self.packed_spans[para_idx] = (start as u64) | ((new_len as u64) << 32);
        for item in self.packed_spans.iter_mut().skip(para_idx + 1) {
            let st = (*item & 0xFFFF_FFFF) as i64;
            let ln = (*item >> 32) as u32;
            let next_st = (st + delta_u16).max(0) as u32;
            *item = (next_st as u64) | ((ln as u64) << 32);
        }
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    Model(ModelError),
    InvalidUtf16Boundary(u32),
    InvalidUtf8Boundary(usize),
    InvertedRange { start: u32, end: u32 },
    ProtectedFootnoteInRange { anchor_utf16: u32 },
    TableIndexOutOfBounds(usize),
}

impl From<ModelError> for EditError {
    fn from(e: ModelError) -> Self {
        EditError::Model(e)
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => write!(f, "document model error: {}", e),
            Self::InvalidUtf16Boundary(off) => {
                write!(f, "UTF-16 offset {} splits a surrogate pair", off)
            }
            Self::InvalidUtf8Boundary(off) => {
                write!(f, "UTF-8 byte offset {} is not a char boundary", off)
            }
            Self::InvertedRange { start, end } => {
                write!(f, "inverted edit range [{}, {})", start, end)
            }
            Self::ProtectedFootnoteInRange { anchor_utf16 } => write!(
                f,
                "cannot implicitly delete protected footnote anchor at UTF-16 offset {}",
                anchor_utf16
            ),
            Self::TableIndexOutOfBounds(idx) => {
                write!(f, "table index {} out of bounds", idx)
            }
        }
    }
}

impl std::error::Error for EditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Model(e) => Some(e),
            _ => None,
        }
    }
}

fn shift_style_runs(
    runs: &[StyleRun],
    start: u32,
    end: u32,
    inserted_u16: u32,
    anchor_zero: bool,
) -> Vec<StyleRun> {
    if runs.is_empty() {
        return Vec::new();
    }
    let removed = end - start;
    let is_pure_insert = start == end;
    let mut shifted: Vec<StyleRun> = runs
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            let new_pos = if anchor_zero && idx == 0 && r.utf16_index == 0 {
                0
            } else if is_pure_insert {
                if r.utf16_index < start || (r.utf16_index == start && r.style_id.is_none()) {
                    r.utf16_index
                } else {
                    r.utf16_index + inserted_u16
                }
            } else if r.utf16_index <= start {
                r.utf16_index
            } else if r.utf16_index < end {
                start + inserted_u16
            } else {
                r.utf16_index - removed + inserted_u16
            };
            StyleRun {
                utf16_index: new_pos,
                style_id: r.style_id,
            }
        })
        .collect();
    let mut deduped: Vec<StyleRun> = Vec::with_capacity(shifted.len());
    for item in shifted.drain(..) {
        if let Some(last) = deduped.last_mut() {
            if last.utf16_index == item.utf16_index {
                *last = item;
                continue;
            }
        }
        deduped.push(item);
    }
    deduped
}

fn shift_para_data(
    entries: &[ParaDataEntry],
    start: u32,
    end: u32,
    inserted_u16: u32,
) -> Vec<ParaDataEntry> {
    if entries.is_empty() {
        return Vec::new();
    }
    let removed = end - start;
    let mut out: Vec<ParaDataEntry> = entries
        .iter()
        .map(|e| {
            let pos = if e.utf16_index <= start {
                e.utf16_index
            } else if e.utf16_index < end {
                start + inserted_u16
            } else {
                e.utf16_index - removed + inserted_u16
            };
            ParaDataEntry {
                utf16_index: pos,
                first: e.first,
                second: e.second,
            }
        })
        .collect();
    out.dedup_by(|a, b| a.utf16_index == b.utf16_index);
    out
}

pub(crate) fn shift_all_snapshot_tables(
    snap: &mut BodyStorageSnapshot,
    start: u32,
    end: u32,
    ins_u16: u32,
) {
    snap.para_runs = shift_style_runs(&snap.para_runs, start, end, ins_u16, true);
    if snap.para_runs.is_empty() {
        snap.para_runs.push(StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(101)),
        });
    } else {
        snap.para_runs[0].utf16_index = 0;
    }
    snap.char_runs = shift_style_runs(&snap.char_runs, start, end, ins_u16, false);
    snap.list_runs = shift_style_runs(&snap.list_runs, start, end, ins_u16, true);
    snap.attachment_runs = shift_style_runs(&snap.attachment_runs, start, end, ins_u16, false);
    snap.smartfield_runs = shift_style_runs(&snap.smartfield_runs, start, end, ins_u16, false);
    snap.column_runs = shift_style_runs(&snap.column_runs, start, end, ins_u16, true);
    snap.footnote_runs = shift_style_runs(&snap.footnote_runs, start, end, ins_u16, false);
    snap.section_runs = shift_style_runs(&snap.section_runs, start, end, ins_u16, true);
    snap.insertion_runs = shift_style_runs(&snap.insertion_runs, start, end, ins_u16, false);
    snap.deletion_runs = shift_style_runs(&snap.deletion_runs, start, end, ins_u16, false);
    snap.comment_runs = shift_style_runs(&snap.comment_runs, start, end, ins_u16, false);
    snap.para_data = shift_para_data(&snap.para_data, start, end, ins_u16);
    snap.para_starts = shift_para_data(&snap.para_starts, start, end, ins_u16);
}

#[derive(Debug, Clone)]
pub(crate) enum UndoAction {
    TextDelta {
        start_u16: u32,
        old_end_u16: u32,
        new_end_u16: u32,
        removed_text: String,
        inserted_text: String,
        prev_runs: Box<RunTablesBackup>,
        next_runs: Box<RunTablesBackup>,
    },
    TableCellDelta {
        table_idx: usize,
        row: u32,
        col: u32,
        old_cell: TableCell,
        new_cell: TableCell,
    },
    TableSnapshotDelta {
        old_table: Box<PagesTable>,
        new_table: Box<PagesTable>,
    },
    IwaObjectPatch {
        component: String,
        object_id: ObjectId,
        prev: Option<ArchiveObject>,
        next: Option<ArchiveObject>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct RunTablesBackup {
    para_runs: Vec<StyleRun>,
    char_runs: Vec<StyleRun>,
    list_runs: Vec<StyleRun>,
    attachment_runs: Vec<StyleRun>,
    smartfield_runs: Vec<StyleRun>,
    column_runs: Vec<StyleRun>,
    footnote_runs: Vec<StyleRun>,
    section_runs: Vec<StyleRun>,
    insertion_runs: Vec<StyleRun>,
    deletion_runs: Vec<StyleRun>,
    comment_runs: Vec<StyleRun>,
    para_data: Vec<ParaDataEntry>,
    para_starts: Vec<ParaDataEntry>,
}

impl RunTablesBackup {
    pub(crate) fn capture(s: &BodyStorageSnapshot) -> Box<Self> {
        Box::new(Self {
            para_runs: s.para_runs.clone(),
            char_runs: s.char_runs.clone(),
            list_runs: s.list_runs.clone(),
            attachment_runs: s.attachment_runs.clone(),
            smartfield_runs: s.smartfield_runs.clone(),
            column_runs: s.column_runs.clone(),
            footnote_runs: s.footnote_runs.clone(),
            section_runs: s.section_runs.clone(),
            insertion_runs: s.insertion_runs.clone(),
            deletion_runs: s.deletion_runs.clone(),
            comment_runs: s.comment_runs.clone(),
            para_data: s.para_data.clone(),
            para_starts: s.para_starts.clone(),
        })
    }

    fn apply_into(&self, s: &mut BodyStorageSnapshot) {
        s.para_runs = self.para_runs.clone();
        s.char_runs = self.char_runs.clone();
        s.list_runs = self.list_runs.clone();
        s.attachment_runs = self.attachment_runs.clone();
        s.smartfield_runs = self.smartfield_runs.clone();
        s.column_runs = self.column_runs.clone();
        s.footnote_runs = self.footnote_runs.clone();
        s.section_runs = self.section_runs.clone();
        s.insertion_runs = self.insertion_runs.clone();
        s.deletion_runs = self.deletion_runs.clone();
        s.comment_runs = self.comment_runs.clone();
        s.para_data = self.para_data.clone();
        s.para_starts = self.para_starts.clone();
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TransactionRecord {
    pub(crate) label: String,
    pub(crate) coalesce_able: bool,
    pub(crate) actions: Vec<UndoAction>,
}

pub const DEFAULT_MAX_UNDO_ENTRIES: usize = 256;

pub struct EditorSession {
    pub doc: PagesDocument,
    pub dirty_paragraphs: DirtyBitSet,
    pub ime_composing: Option<ImeComposition>,
    pub(crate) live_snap: BodyStorageSnapshot,
    pub(crate) snap_dirty_for_doc: bool,
    pub(crate) para_spans: ParagraphSpanIndex,
    pub(crate) utf_index: BitRankUtfIndex,
    pub(crate) undo_stack: Vec<TransactionRecord>,
    pub(crate) redo_stack: Vec<TransactionRecord>,
    pub(crate) max_undo_entries: usize,
    pub(crate) undo_group_depth: usize,
    pub(crate) active_undo_group: Option<TransactionRecord>,
    pub(crate) track_changes_enabled: bool,
}

impl EditorSession {
    pub fn new(doc: PagesDocument) -> Self {
        let live_snap = doc.read_body_snapshot().unwrap_or_default();
        let para_spans = ParagraphSpanIndex::build(&live_snap.text);
        let para_count = para_spans.len();
        let mut dirty_paragraphs = DirtyBitSet::with_capacity_bits(para_count.max(64));
        for i in 0..para_count {
            dirty_paragraphs.insert(i as u64);
        }
        let utf_index = BitRankUtfIndex::build(&live_snap.text);
        Self {
            doc,
            dirty_paragraphs,
            ime_composing: None,
            live_snap,
            snap_dirty_for_doc: false,
            para_spans,
            utf_index,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_undo_entries: DEFAULT_MAX_UNDO_ENTRIES,
            undo_group_depth: 0,
            active_undo_group: None,
            track_changes_enabled: false,
        }
    }

    pub fn set_max_undo_entries(&mut self, max_entries: usize) {
        self.max_undo_entries = max_entries.max(1);
        if self.undo_stack.len() > self.max_undo_entries {
            let drop_n = self.undo_stack.len() - self.max_undo_entries;
            self.undo_stack.drain(0..drop_n);
        }
    }

    pub fn with_max_undo_entries(mut self, max_entries: usize) -> Self {
        self.set_max_undo_entries(max_entries);
        self
    }

    pub fn max_undo_entries(&self) -> usize {
        self.max_undo_entries
    }

    pub(crate) fn push_undo_transaction(&mut self, record: TransactionRecord) {
        if self.undo_stack.len() >= self.max_undo_entries {
            let excess = self.undo_stack.len() + 1 - self.max_undo_entries;
            self.undo_stack.drain(0..excess);
        }
        self.undo_stack.push(record);
    }

    pub(crate) fn record_transaction(&mut self, record: TransactionRecord) {
        if record.actions.is_empty() {
            return;
        }
        self.redo_stack.clear();
        if self.undo_group_depth > 0 {
            if let Some(group) = self.active_undo_group.as_mut() {
                group.actions.extend(record.actions);
                return;
            }
        }
        self.push_undo_transaction(record);
    }

    pub(crate) fn mark_all_paragraphs_dirty(&mut self) {
        for p in 0..self.para_spans.len() {
            self.dirty_paragraphs.insert(p as u64);
        }
    }

    #[inline]
    pub fn snapshot(&self) -> &BodyStorageSnapshot {
        &self.live_snap
    }

    #[inline]
    pub fn split_layout_parts(
        &mut self,
    ) -> (&mut PagesDocument, &BodyStorageSnapshot, &DirtyBitSet) {
        (&mut self.doc, &self.live_snap, &self.dirty_paragraphs)
    }

    #[inline]
    pub fn paragraph_spans(&self) -> &ParagraphSpanIndex {
        &self.para_spans
    }

    pub fn flush_to_document(&mut self) -> Result<(), EditError> {
        if self.snap_dirty_for_doc {
            self.doc.write_body_snapshot(&self.live_snap)?;
            self.snap_dirty_for_doc = false;
        }
        Ok(())
    }

    pub fn serialize_pages_bytes(&self) -> Result<Vec<u8>, EditError> {
        if !self.snap_dirty_for_doc {
            return Ok(self.doc.package.to_zip_bytes().map_err(ModelError::from)?);
        }
        Ok(self
            .doc
            .serialize_with_body_snapshot_zip_bytes(&self.live_snap)?)
    }

    pub fn utf_index(&self) -> &BitRankUtfIndex {
        &self.utf_index
    }

    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn clear_dirty_paragraphs(&mut self) {
        self.dirty_paragraphs.clear();
    }

    pub(crate) fn rebuild_indices_and_mark_dirty(&mut self, edited_u16: u32, spans_newlines: bool) {
        self.utf_index = BitRankUtfIndex::build(&self.live_snap.text);
        let old_count = self.para_spans.len();
        self.para_spans = ParagraphSpanIndex::build(&self.live_snap.text);
        let p_idx = self.para_spans.paragraph_at_utf16(edited_u16);
        self.dirty_paragraphs.insert(p_idx as u64);
        if spans_newlines || self.para_spans.len() != old_count {
            let max_p = self.para_spans.len().max(old_count);
            for i in p_idx..max_p {
                self.dirty_paragraphs.insert(i as u64);
            }
        }
    }

    fn update_indices_single_line_delta(&mut self, edited_u16: u32, delta_u16: i64) {
        self.utf_index = BitRankUtfIndex::build(&self.live_snap.text);
        let p_idx = self.para_spans.paragraph_at_utf16(edited_u16);
        self.para_spans
            .shift_single_paragraph_delta(p_idx, delta_u16);
        self.dirty_paragraphs.insert(p_idx as u64);
    }

    pub fn replace_text_utf16(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        replacement: &str,
        label: &str,
    ) -> Result<(), EditError> {
        self.replace_text_internal(start, end, replacement, label, false, true)
    }

    pub fn type_char_coalesced(&mut self, pos: Utf16Offset, ch_str: &str) -> Result<(), EditError> {
        self.replace_text_internal(pos, pos, ch_str, "typing", true, true)
    }

    pub fn delete_footnote_at(&mut self, anchor: Utf16Offset) -> Result<(), EditError> {
        let next = Utf16Offset(anchor.0 + 1);
        let b_start = self.utf_index.to_utf8(anchor)?.0;
        let b_end = self.utf_index.to_utf8(next)?.0;
        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        let removed_text = self.live_snap.text[b_start..b_end].to_string();
        self.live_snap
            .footnote_runs
            .retain(|r| !(r.utf16_index == anchor.0 && r.style_id.is_some()));
        self.live_snap.text.replace_range(b_start..b_end, "");
        shift_all_snapshot_tables(&mut self.live_snap, anchor.0, next.0, 0);
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        self.rebuild_indices_and_mark_dirty(anchor.0, removed_text.contains('\n'));
        self.record_transaction(TransactionRecord {
            label: "delete_footnote".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TextDelta {
                start_u16: anchor.0,
                old_end_u16: next.0,
                new_end_u16: anchor.0,
                removed_text,
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            }],
        });
        Ok(())
    }

    fn replace_text_internal(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        replacement: &str,
        label: &str,
        coalesce: bool,
        guard_footnotes: bool,
    ) -> Result<(), EditError> {
        if start.0 > end.0 {
            return Err(EditError::InvertedRange {
                start: start.0,
                end: end.0,
            });
        }
        let b_start = self.utf_index.to_utf8(start)?.0;
        let b_end = self.utf_index.to_utf8(end)?.0;

        if guard_footnotes && start.0 < end.0 {
            if let Some(fn_run) =
                self.live_snap.footnote_runs.iter().find(|r| {
                    r.style_id.is_some() && r.utf16_index >= start.0 && r.utf16_index < end.0
                })
            {
                return Err(EditError::ProtectedFootnoteInRange {
                    anchor_utf16: fn_run.utf16_index,
                });
            }
        }

        let spans_nl =
            self.live_snap.text[b_start..b_end].contains('\n') || replacement.contains('\n');
        let ins_u16 = replacement.encode_utf16().count() as u32;
        let rem_u16 = end.0 - start.0;

        if self.track_changes_enabled && (rem_u16 > 0 || ins_u16 > 0) {
            return self.replace_text_tracked(start, end, b_end, replacement, label, spans_nl);
        }

        let can_merge_in_place = coalesce
            && self.undo_group_depth == 0
            && !spans_nl
            && start.0 == end.0
            && self
                .undo_stack
                .last()
                .and_then(|tx| {
                    if !tx.coalesce_able || tx.actions.len() != 1 {
                        return None;
                    }
                    match tx.actions.first()? {
                        UndoAction::TextDelta { new_end_u16, .. } => Some(*new_end_u16 == start.0),
                        _ => None,
                    }
                })
                .unwrap_or(false);

        if can_merge_in_place {
            self.live_snap
                .text
                .replace_range(b_start..b_end, replacement);
            shift_all_snapshot_tables(&mut self.live_snap, start.0, end.0, ins_u16);
            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            self.update_indices_single_line_delta(start.0, ins_u16 as i64);
            self.redo_stack.clear();
            if let Some(last_tx) = self.undo_stack.last_mut() {
                if let Some(UndoAction::TextDelta {
                    new_end_u16,
                    inserted_text,
                    next_runs: slot_next,
                    ..
                }) = last_tx.actions.first_mut()
                {
                    *new_end_u16 += ins_u16;
                    inserted_text.push_str(replacement);
                    *slot_next = next_runs;
                    return Ok(());
                }
            }
        }

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        let removed_text = self.live_snap.text[b_start..b_end].to_string();

        self.live_snap
            .text
            .replace_range(b_start..b_end, replacement);
        shift_all_snapshot_tables(&mut self.live_snap, start.0, end.0, ins_u16);

        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        if spans_nl {
            self.rebuild_indices_and_mark_dirty(start.0, true);
        } else {
            self.update_indices_single_line_delta(start.0, (ins_u16 as i64) - (rem_u16 as i64));
        }

        let action = UndoAction::TextDelta {
            start_u16: start.0,
            old_end_u16: end.0,
            new_end_u16: start.0 + ins_u16,
            removed_text,
            inserted_text: replacement.to_string(),
            prev_runs,
            next_runs,
        };

        self.redo_stack.clear();
        if coalesce && self.undo_group_depth == 0 {
            if let Some(last) = self.undo_stack.last_mut() {
                if last.coalesce_able && !replacement.contains('\n') && last.actions.len() < 128 {
                    last.actions.push(action);
                    return Ok(());
                }
            }
        }
        self.record_transaction(TransactionRecord {
            label: label.to_string(),
            coalesce_able: coalesce && self.undo_group_depth == 0,
            actions: vec![action],
        });
        Ok(())
    }

    fn replace_text_tracked(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        b_end: usize,
        replacement: &str,
        label: &str,
        spans_nl: bool,
    ) -> Result<(), EditError> {
        let mut actions = Vec::new();
        let rem_u16 = end.0 - start.0;
        let ins_u16 = replacement.encode_utf16().count() as u32;
        let prev_runs = RunTablesBackup::capture(&self.live_snap);

        if rem_u16 > 0 {
            let del_id = self.doc.allocate_object_id()?;
            let mut del_msg = RawMessage::default();
            del_msg.set_varint(1, 2);
            let del_obj = ArchiveObject::new_single(del_id, MSG_CHANGE, vec![1, 0, 5], del_msg);
            self.doc.upsert_document_objects(vec![del_obj.clone()])?;
            actions.push(UndoAction::IwaObjectPatch {
                component: "Index/Document.iwa".to_string(),
                object_id: del_id,
                prev: None,
                next: Some(del_obj),
            });
            let total_now = self.utf_index.total_utf16().0;
            splice_style_run(
                &mut self.live_snap.deletion_runs,
                start.0,
                end.0,
                Some(del_id),
                total_now,
            );
        }

        if ins_u16 > 0 {
            let ins_id = self.doc.allocate_object_id()?;
            let mut ins_msg = RawMessage::default();
            ins_msg.set_varint(1, 1);
            let ins_obj = ArchiveObject::new_single(ins_id, MSG_CHANGE, vec![1, 0, 5], ins_msg);
            self.doc.upsert_document_objects(vec![ins_obj.clone()])?;
            actions.push(UndoAction::IwaObjectPatch {
                component: "Index/Document.iwa".to_string(),
                object_id: ins_id,
                prev: None,
                next: Some(ins_obj),
            });
            self.live_snap.text.insert_str(b_end, replacement);
            shift_all_snapshot_tables(&mut self.live_snap, end.0, end.0, ins_u16);
            let new_total = self.utf_index.total_utf16().0 + ins_u16;
            splice_style_run(
                &mut self.live_snap.insertion_runs,
                end.0,
                end.0 + ins_u16,
                Some(ins_id),
                new_total,
            );
        }

        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        if ins_u16 > 0 {
            if spans_nl {
                self.rebuild_indices_and_mark_dirty(end.0, true);
            } else {
                self.update_indices_single_line_delta(end.0, ins_u16 as i64);
            }
        } else {
            let p_idx = self.para_spans.paragraph_at_utf16(start.0);
            self.dirty_paragraphs.insert(p_idx as u64);
        }

        actions.push(UndoAction::TextDelta {
            start_u16: end.0,
            old_end_u16: end.0,
            new_end_u16: end.0 + ins_u16,
            removed_text: String::new(),
            inserted_text: replacement.to_string(),
            prev_runs,
            next_runs,
        });

        self.record_transaction(TransactionRecord {
            label: format!("tracked_{}", label),
            coalesce_able: false,
            actions,
        });
        Ok(())
    }

    pub fn apply_fused_intervals(
        &mut self,
        intervals_asc: &[FusedReplaceInterval],
        label: &str,
    ) -> Result<(), EditError> {
        for iv in intervals_asc {
            if iv.start_utf16 > iv.end_utf16 {
                return Err(EditError::InvertedRange {
                    start: iv.start_utf16,
                    end: iv.end_utf16,
                });
            }
            let _ = self.utf_index.to_utf8(Utf16Offset(iv.start_utf16))?;
            let _ = self.utf_index.to_utf8(Utf16Offset(iv.end_utf16))?;
            if iv.start_utf16 < iv.end_utf16 {
                if let Some(fn_run) = self.live_snap.footnote_runs.iter().find(|r| {
                    r.style_id.is_some()
                        && r.utf16_index >= iv.start_utf16
                        && r.utf16_index < iv.end_utf16
                }) {
                    return Err(EditError::ProtectedFootnoteInRange {
                        anchor_utf16: fn_run.utf16_index,
                    });
                }
            }
        }

        let mut actions = Vec::with_capacity(intervals_asc.len());
        for iv in intervals_asc.iter().rev() {
            let b_start = self.utf_index.to_utf8(Utf16Offset(iv.start_utf16))?.0;
            let b_end = self.utf_index.to_utf8(Utf16Offset(iv.end_utf16))?.0;
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            let removed_text = self.live_snap.text[b_start..b_end].to_string();
            let spans_nl = removed_text.contains('\n') || iv.replacement.contains('\n');

            self.live_snap
                .text
                .replace_range(b_start..b_end, &iv.replacement);
            let ins_u16 = iv.replacement.encode_utf16().count() as u32;
            shift_all_snapshot_tables(&mut self.live_snap, iv.start_utf16, iv.end_utf16, ins_u16);

            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            self.rebuild_indices_and_mark_dirty(iv.start_utf16, spans_nl);

            actions.push(UndoAction::TextDelta {
                start_u16: iv.start_utf16,
                old_end_u16: iv.end_utf16,
                new_end_u16: iv.start_utf16 + ins_u16,
                removed_text,
                inserted_text: iv.replacement.clone(),
                prev_runs,
                next_runs,
            });
        }
        self.record_transaction(TransactionRecord {
            label: label.to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(())
    }

    pub fn set_paragraph_alignment(
        &mut self,
        paragraph_utf16_pos: Utf16Offset,
        alignment: TextAlignment,
    ) -> Result<ObjectId, EditError> {
        let byte_pos = self.utf_index.to_utf8(paragraph_utf16_pos)?.0;

        let para_start_byte = self.live_snap.text[..byte_pos]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let para_end_byte = self.live_snap.text[byte_pos..]
            .find('\n')
            .map(|i| byte_pos + i + 1)
            .unwrap_or(self.live_snap.text.len());
        let p_start_u16 = self.utf_index.to_utf16(Utf8Offset(para_start_byte))?.0;
        let p_end_u16 = self.utf_index.to_utf16(Utf8Offset(para_end_byte))?.0;

        let active_base = self
            .live_snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= p_start_u16 && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .unwrap_or(ObjectId(101));

        let variation_id = self
            .doc
            .synthesize_alignment_variation(active_base, alignment)?;

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        splice_style_run(
            &mut self.live_snap.para_runs,
            p_start_u16,
            p_end_u16,
            Some(variation_id),
            self.utf_index.total_utf16().0,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);

        self.snap_dirty_for_doc = true;
        let p_idx = self.para_spans.paragraph_at_utf16(p_start_u16);
        self.dirty_paragraphs.insert(p_idx as u64);

        self.record_transaction(TransactionRecord {
            label: "set_paragraph_alignment".to_string(),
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
        Ok(variation_id)
    }

    pub fn apply_character_style(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        mut spec: CharacterStyleSummary,
    ) -> Result<ObjectId, EditError> {
        if start.0 >= end.0 {
            return Err(EditError::InvertedRange {
                start: start.0,
                end: end.0,
            });
        }
        let _ = self.utf_index.to_utf8(start)?;
        let _ = self.utf_index.to_utf8(end)?;

        let cid = self.doc.allocate_object_id()?;
        spec.id = cid;
        let style_obj = build_character_style_object(cid, self.doc.stylesheet_id, &spec);
        self.doc.upsert_stylesheet_style(style_obj)?;

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        if self.live_snap.char_runs.is_empty() && start.0 > 0 {
            self.live_snap.char_runs.push(StyleRun {
                utf16_index: 0,
                style_id: None,
            });
        }
        splice_style_run(
            &mut self.live_snap.char_runs,
            start.0,
            end.0,
            Some(cid),
            self.utf_index.total_utf16().0,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        let p_start = self.para_spans.paragraph_at_utf16(start.0);
        let p_end = self.para_spans.paragraph_at_utf16(end.0);
        for p in p_start..=p_end {
            self.dirty_paragraphs.insert(p as u64);
        }

        self.record_transaction(TransactionRecord {
            label: "apply_character_style".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TextDelta {
                start_u16: start.0,
                old_end_u16: start.0,
                new_end_u16: start.0,
                removed_text: String::new(),
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            }],
        });
        Ok(cid)
    }

    pub fn insert_hyperlink(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        url: &str,
    ) -> Result<ObjectId, EditError> {
        if start.0 >= end.0 {
            return Err(EditError::InvertedRange {
                start: start.0,
                end: end.0,
            });
        }
        let _ = self.utf_index.to_utf8(start)?;
        let _ = self.utf_index.to_utf8(end)?;

        let link_id = self.doc.allocate_object_id()?;
        let link_obj = build_hyperlink_object(link_id, url, end.0 - start.0);
        self.doc.upsert_document_objects(vec![link_obj])?;

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        if self.live_snap.smartfield_runs.is_empty() && start.0 > 0 {
            self.live_snap.smartfield_runs.push(StyleRun {
                utf16_index: 0,
                style_id: None,
            });
        }
        splice_style_run(
            &mut self.live_snap.smartfield_runs,
            start.0,
            end.0,
            Some(link_id),
            self.utf_index.total_utf16().0,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        let p_idx = self.para_spans.paragraph_at_utf16(start.0);
        self.dirty_paragraphs.insert(p_idx as u64);

        self.record_transaction(TransactionRecord {
            label: "insert_hyperlink".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TextDelta {
                start_u16: start.0,
                old_end_u16: start.0,
                new_end_u16: start.0,
                removed_text: String::new(),
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            }],
        });
        Ok(link_id)
    }

    pub fn insert_footnote_at(
        &mut self,
        pos: Utf16Offset,
        note_text: &str,
    ) -> Result<ObjectId, EditError> {
        let b_pos = self.utf_index.to_utf8(pos)?.0;
        let fn_att = self.doc.allocate_object_id()?;
        let fn_st = self.doc.allocate_object_id()?;
        let (a_obj, s_obj) =
            build_footnote_objects(fn_att, fn_st, self.doc.stylesheet_id, note_text);
        self.doc.upsert_document_objects(vec![a_obj, s_obj])?;

        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        self.live_snap.text.insert(b_pos, OBJECT_REPLACEMENT_CHAR);
        shift_all_snapshot_tables(&mut self.live_snap, pos.0, pos.0, 1);
        let new_total = self.utf_index.total_utf16().0 + 1;
        splice_style_run(
            &mut self.live_snap.footnote_runs,
            pos.0,
            pos.0 + 1,
            Some(fn_att),
            new_total,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        self.update_indices_single_line_delta(pos.0, 1);

        self.record_transaction(TransactionRecord {
            label: "insert_footnote".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TextDelta {
                start_u16: pos.0,
                old_end_u16: pos.0,
                new_end_u16: pos.0 + 1,
                removed_text: String::new(),
                inserted_text: OBJECT_REPLACEMENT_CHAR.to_string(),
                prev_runs,
                next_runs,
            }],
        });
        self.flush_to_document()?;
        Ok(fn_att)
    }

    pub fn accept_all_tracked_changes(&mut self) -> Result<usize, EditError> {
        let mut del_spans: Vec<(u32, u32)> = Vec::new();
        let total_u16 = self.utf_index.total_utf16().0;
        for (idx, r) in self.live_snap.deletion_runs.iter().enumerate() {
            if r.style_id.is_some() {
                let end = self
                    .live_snap
                    .deletion_runs
                    .get(idx + 1)
                    .map(|n| n.utf16_index)
                    .unwrap_or(total_u16)
                    .min(total_u16);
                if end > r.utf16_index {
                    del_spans.push((r.utf16_index, end));
                }
            }
        }
        let ins_count = self
            .live_snap
            .insertion_runs
            .iter()
            .filter(|r| r.style_id.is_some())
            .count();
        let total_changes = del_spans.len() + ins_count;
        if total_changes == 0 {
            return Ok(0);
        }

        let mut actions = Vec::new();
        if !self.live_snap.insertion_runs.is_empty() {
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            self.live_snap.insertion_runs.clear();
            let next_runs = RunTablesBackup::capture(&self.live_snap);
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
        for &(s_u16, e_u16) in del_spans.iter().rev() {
            let b_start = self.utf_index.to_utf8(Utf16Offset(s_u16))?.0;
            let b_end = self.utf_index.to_utf8(Utf16Offset(e_u16))?.0;
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            let removed_text = self.live_snap.text[b_start..b_end].to_string();
            let spans_nl = removed_text.contains('\n');
            self.live_snap.text.replace_range(b_start..b_end, "");
            shift_all_snapshot_tables(&mut self.live_snap, s_u16, e_u16, 0);
            let next_runs = RunTablesBackup::capture(&self.live_snap);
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
        if !self.live_snap.deletion_runs.is_empty() {
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            self.live_snap.deletion_runs.clear();
            let next_runs = RunTablesBackup::capture(&self.live_snap);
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
        self.snap_dirty_for_doc = true;
        for p in 0..self.para_spans.len() {
            self.dirty_paragraphs.insert(p as u64);
        }
        self.record_transaction(TransactionRecord {
            label: "accept_all_tracked_changes".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(total_changes)
    }

    pub fn reject_all_tracked_changes(&mut self) -> Result<usize, EditError> {
        let mut ins_spans: Vec<(u32, u32)> = Vec::new();
        let total_u16 = self.utf_index.total_utf16().0;
        for (idx, r) in self.live_snap.insertion_runs.iter().enumerate() {
            if r.style_id.is_some() {
                let end = self
                    .live_snap
                    .insertion_runs
                    .get(idx + 1)
                    .map(|n| n.utf16_index)
                    .unwrap_or(total_u16)
                    .min(total_u16);
                if end > r.utf16_index {
                    ins_spans.push((r.utf16_index, end));
                }
            }
        }
        let del_count = self
            .live_snap
            .deletion_runs
            .iter()
            .filter(|r| r.style_id.is_some())
            .count();
        let total_changes = ins_spans.len() + del_count;
        if total_changes == 0 {
            return Ok(0);
        }

        let mut actions = Vec::new();
        if !self.live_snap.deletion_runs.is_empty() {
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            self.live_snap.deletion_runs.clear();
            let next_runs = RunTablesBackup::capture(&self.live_snap);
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
        for &(s_u16, e_u16) in ins_spans.iter().rev() {
            let b_start = self.utf_index.to_utf8(Utf16Offset(s_u16))?.0;
            let b_end = self.utf_index.to_utf8(Utf16Offset(e_u16))?.0;
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            let removed_text = self.live_snap.text[b_start..b_end].to_string();
            let spans_nl = removed_text.contains('\n');
            self.live_snap.text.replace_range(b_start..b_end, "");
            shift_all_snapshot_tables(&mut self.live_snap, s_u16, e_u16, 0);
            let next_runs = RunTablesBackup::capture(&self.live_snap);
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
        if !self.live_snap.insertion_runs.is_empty() {
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            self.live_snap.insertion_runs.clear();
            let next_runs = RunTablesBackup::capture(&self.live_snap);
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
        self.snap_dirty_for_doc = true;
        for p in 0..self.para_spans.len() {
            self.dirty_paragraphs.insert(p as u64);
        }
        self.record_transaction(TransactionRecord {
            label: "reject_all_tracked_changes".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(total_changes)
    }

    pub fn set_column_layout_range(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        columns: ColumnLayoutSpec,
        continuous: bool,
        show_column_rule: bool,
    ) -> Result<ObjectId, EditError> {
        if start.0 > end.0 {
            return Err(EditError::InvertedRange {
                start: start.0,
                end: end.0,
            });
        }
        let _ = self.utf_index.to_utf8(start)?;
        let _ = self.utf_index.to_utf8(end)?;
        let col_id = self.doc.create_column_style(
            "CustomColumns",
            continuous,
            &columns,
            show_column_rule,
        )?;
        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        if self.live_snap.column_runs.is_empty() && start.0 > 0 {
            self.live_snap.column_runs.push(StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(107)),
            });
        }
        splice_style_run(
            &mut self.live_snap.column_runs,
            start.0,
            end.0,
            Some(col_id),
            self.utf_index.total_utf16().0,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        for p in 0..self.para_spans.len() {
            self.dirty_paragraphs.insert(p as u64);
        }
        self.record_transaction(TransactionRecord {
            label: "set_column_layout_range".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TextDelta {
                start_u16: start.0,
                old_end_u16: start.0,
                new_end_u16: start.0,
                removed_text: String::new(),
                inserted_text: String::new(),
                prev_runs,
                next_runs,
            }],
        });
        Ok(col_id)
    }

    pub fn insert_section_break(
        &mut self,
        pos: Utf16Offset,
        name: &str,
        start_kind: SectionStartKind,
        columns: ColumnLayoutSpec,
        show_column_rule: bool,
    ) -> Result<(ObjectId, ObjectId), EditError> {
        let b_pos = self.utf_index.to_utf8(pos)?.0;
        let prev_runs = RunTablesBackup::capture(&self.live_snap);
        let brk = format!("{}\n", SECTION_BREAK_CHAR);
        let brk_u16 = brk.encode_utf16().count() as u32;
        self.live_snap.text.insert_str(b_pos, &brk);
        shift_all_snapshot_tables(&mut self.live_snap, pos.0, pos.0, brk_u16);
        self.rebuild_indices_and_mark_dirty(pos.0, true);

        let after_brk = pos.0 + brk_u16;
        let sec_id = self.doc.create_section(name, start_kind)?;
        let continuous = start_kind == SectionStartKind::ContinuousSamePage;
        let col_id = self
            .doc
            .create_column_style(name, continuous, &columns, show_column_rule)?;
        let total = self.utf_index.total_utf16().0;
        splice_style_run(
            &mut self.live_snap.section_runs,
            after_brk,
            total,
            Some(sec_id),
            total,
        );
        splice_style_run(
            &mut self.live_snap.column_runs,
            after_brk,
            total,
            Some(col_id),
            total,
        );
        let next_runs = RunTablesBackup::capture(&self.live_snap);
        self.snap_dirty_for_doc = true;
        self.mark_all_paragraphs_dirty();

        let mut actions = Vec::with_capacity(3);
        if let Some(sec_obj) = ops::capture_iwa_object(&mut self.doc, "Index/Document.iwa", sec_id)
        {
            actions.push(UndoAction::IwaObjectPatch {
                component: "Index/Document.iwa".to_string(),
                object_id: sec_id,
                prev: None,
                next: Some(sec_obj),
            });
        }
        if let Some(col_obj) =
            ops::capture_iwa_object(&mut self.doc, "Index/DocumentStylesheet.iwa", col_id)
        {
            actions.push(UndoAction::IwaObjectPatch {
                component: "Index/DocumentStylesheet.iwa".to_string(),
                object_id: col_id,
                prev: None,
                next: Some(col_obj),
            });
        }
        actions.push(UndoAction::TextDelta {
            start_u16: pos.0,
            old_end_u16: pos.0,
            new_end_u16: after_brk,
            removed_text: String::new(),
            inserted_text: brk,
            prev_runs,
            next_runs,
        });
        self.record_transaction(TransactionRecord {
            label: "insert_section_break".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok((sec_id, col_id))
    }

    pub fn insert_floating_shape(&mut self, shape: FloatingShape) -> Result<ObjectId, EditError> {
        let mut actions = Vec::new();
        let prev_doc_snapshot = ops::capture_component_objects(&mut self.doc, "Index/Document.iwa");
        let prev_ss_snapshot =
            ops::capture_component_objects(&mut self.doc, "Index/DocumentStylesheet.iwa");

        if let ShapeAnchor::TextAnchored {
            attachment_id,
            anchor_utf16,
        } = shape.anchor
        {
            let b_pos = self.utf_index.to_utf8(Utf16Offset(anchor_utf16))?.0;
            let prev_runs = RunTablesBackup::capture(&self.live_snap);
            let marker = OBJECT_REPLACEMENT_CHAR.to_string();
            self.live_snap.text.insert_str(b_pos, &marker);
            shift_all_snapshot_tables(&mut self.live_snap, anchor_utf16, anchor_utf16, 1);
            self.live_snap.attachment_runs.push(StyleRun {
                utf16_index: anchor_utf16,
                style_id: Some(attachment_id),
            });
            self.live_snap
                .attachment_runs
                .sort_by_key(|r| r.utf16_index);
            let next_runs = RunTablesBackup::capture(&self.live_snap);
            self.snap_dirty_for_doc = true;
            self.update_indices_single_line_delta(anchor_utf16, 1);
            actions.push(UndoAction::TextDelta {
                start_u16: anchor_utf16,
                old_end_u16: anchor_utf16,
                new_end_u16: anchor_utf16 + 1,
                removed_text: String::new(),
                inserted_text: marker,
                prev_runs,
                next_runs,
            });
        }

        self.doc.register_floating_shape(&shape)?;
        ops::push_component_diff_patches(
            "Index/Document.iwa",
            &prev_doc_snapshot,
            &ops::capture_component_objects(&mut self.doc, "Index/Document.iwa"),
            &mut actions,
        );
        ops::push_component_diff_patches(
            "Index/DocumentStylesheet.iwa",
            &prev_ss_snapshot,
            &ops::capture_component_objects(&mut self.doc, "Index/DocumentStylesheet.iwa"),
            &mut actions,
        );
        self.mark_all_paragraphs_dirty();
        self.flush_to_document()?;
        self.record_transaction(TransactionRecord {
            label: "insert_floating_shape".to_string(),
            coalesce_able: false,
            actions,
        });
        Ok(shape.shape_id)
    }

    pub fn mutate_table_cell(
        &mut self,
        table_idx: usize,
        row: u32,
        col: u32,
        new_cell: TableCell,
    ) -> Result<(), EditError> {
        self.flush_to_document()?;
        let mut tables = self.doc.tables()?;
        let tbl = tables
            .get_mut(table_idx)
            .ok_or(EditError::TableIndexOutOfBounds(table_idx))?;
        let old_cell = tbl.get_cell(row, col);
        tbl.set_cell(row, col, new_cell.clone());
        let objs = encode_table_archive_objects(tbl);
        let anchor = tbl.anchor_utf16;
        self.doc.upsert_document_objects(objs)?;

        let p_idx = self.para_spans.paragraph_at_utf16(anchor);
        self.dirty_paragraphs.insert(p_idx as u64);

        self.record_transaction(TransactionRecord {
            label: "mutate_table_cell".to_string(),
            coalesce_able: false,
            actions: vec![UndoAction::TableCellDelta {
                table_idx,
                row,
                col,
                old_cell,
                new_cell,
            }],
        });
        Ok(())
    }

    pub fn undo(&mut self) -> Result<Option<String>, EditError> {
        let record = match self.undo_stack.pop() {
            Some(r) => r,
            None => return Ok(None),
        };
        for act in record.actions.iter().rev() {
            match act {
                UndoAction::TextDelta {
                    start_u16,
                    new_end_u16,
                    removed_text,
                    inserted_text,
                    prev_runs,
                    ..
                } => {
                    let b_start = self.utf_index.to_utf8(Utf16Offset(*start_u16))?.0;
                    let b_end = self.utf_index.to_utf8(Utf16Offset(*new_end_u16))?.0;
                    let spans_nl = removed_text.contains('\n') || inserted_text.contains('\n');
                    self.live_snap
                        .text
                        .replace_range(b_start..b_end, removed_text);
                    prev_runs.apply_into(&mut self.live_snap);
                    self.snap_dirty_for_doc = true;
                    self.rebuild_indices_and_mark_dirty(*start_u16, spans_nl);
                }
                UndoAction::TableCellDelta {
                    table_idx,
                    row,
                    col,
                    old_cell,
                    ..
                } => {
                    self.flush_to_document()?;
                    let mut tables = self.doc.tables()?;
                    let tbl = tables
                        .get_mut(*table_idx)
                        .ok_or(EditError::TableIndexOutOfBounds(*table_idx))?;
                    tbl.set_cell(*row, *col, old_cell.clone());
                    let objs = encode_table_archive_objects(tbl);
                    self.doc.upsert_document_objects(objs)?;
                }
                UndoAction::TableSnapshotDelta { old_table, .. } => {
                    self.flush_to_document()?;
                    let objs = encode_table_archive_objects(old_table);
                    let anchor = old_table.anchor_utf16;
                    self.doc.upsert_document_objects(objs)?;
                    let p_idx = self.para_spans.paragraph_at_utf16(anchor);
                    self.dirty_paragraphs.insert(p_idx as u64);
                }
                UndoAction::IwaObjectPatch {
                    component,
                    object_id,
                    prev,
                    ..
                } => {
                    ops::apply_iwa_object_patch(
                        &mut self.doc,
                        component,
                        *object_id,
                        prev.as_ref(),
                    )?;
                    self.mark_all_paragraphs_dirty();
                }
            }
        }
        let label = record.label.clone();
        self.redo_stack.push(record);
        Ok(Some(label))
    }

    pub fn redo(&mut self) -> Result<Option<String>, EditError> {
        let record = match self.redo_stack.pop() {
            Some(r) => r,
            None => return Ok(None),
        };
        for act in &record.actions {
            match act {
                UndoAction::TextDelta {
                    start_u16,
                    old_end_u16,
                    removed_text,
                    inserted_text,
                    next_runs,
                    ..
                } => {
                    let b_start = self.utf_index.to_utf8(Utf16Offset(*start_u16))?.0;
                    let b_end = self.utf_index.to_utf8(Utf16Offset(*old_end_u16))?.0;
                    let spans_nl = removed_text.contains('\n') || inserted_text.contains('\n');
                    self.live_snap
                        .text
                        .replace_range(b_start..b_end, inserted_text);
                    next_runs.apply_into(&mut self.live_snap);
                    self.snap_dirty_for_doc = true;
                    self.rebuild_indices_and_mark_dirty(*start_u16, spans_nl);
                }
                UndoAction::TableCellDelta {
                    table_idx,
                    row,
                    col,
                    new_cell,
                    ..
                } => {
                    self.flush_to_document()?;
                    let mut tables = self.doc.tables()?;
                    let tbl = tables
                        .get_mut(*table_idx)
                        .ok_or(EditError::TableIndexOutOfBounds(*table_idx))?;
                    tbl.set_cell(*row, *col, new_cell.clone());
                    let objs = encode_table_archive_objects(tbl);
                    self.doc.upsert_document_objects(objs)?;
                }
                UndoAction::TableSnapshotDelta { new_table, .. } => {
                    self.flush_to_document()?;
                    let objs = encode_table_archive_objects(new_table);
                    let anchor = new_table.anchor_utf16;
                    self.doc.upsert_document_objects(objs)?;
                    let p_idx = self.para_spans.paragraph_at_utf16(anchor);
                    self.dirty_paragraphs.insert(p_idx as u64);
                }
                UndoAction::IwaObjectPatch {
                    component,
                    object_id,
                    next,
                    ..
                } => {
                    ops::apply_iwa_object_patch(
                        &mut self.doc,
                        component,
                        *object_id,
                        next.as_ref(),
                    )?;
                    self.mark_all_paragraphs_dirty();
                }
            }
        }
        let label = record.label.clone();
        self.push_undo_transaction(record);
        Ok(Some(label))
    }
}

pub fn splice_style_run(
    runs: &mut Vec<StyleRun>,
    start_u16: u32,
    end_u16: u32,
    new_style: Option<ObjectId>,
    total_u16: u32,
) {
    let mut style_after = None;
    for r in runs.iter() {
        if r.utf16_index <= end_u16 {
            style_after = r.style_id;
        }
    }
    let mut updated = Vec::with_capacity(runs.len() + 2);
    let mut inserted = false;

    for r in runs.iter() {
        if r.utf16_index < start_u16 {
            updated.push(r.clone());
        } else if r.utf16_index >= start_u16 && r.utf16_index < end_u16 {
            if !inserted {
                updated.push(StyleRun {
                    utf16_index: start_u16,
                    style_id: new_style,
                });
                inserted = true;
            }
        } else {
            if !inserted {
                updated.push(StyleRun {
                    utf16_index: start_u16,
                    style_id: new_style,
                });
                inserted = true;
            }
            updated.push(r.clone());
        }
    }
    if !inserted {
        updated.push(StyleRun {
            utf16_index: start_u16,
            style_id: new_style,
        });
    }
    if end_u16 < total_u16 && !updated.iter().any(|r| r.utf16_index == end_u16) {
        updated.push(StyleRun {
            utf16_index: end_u16,
            style_id: style_after,
        });
    }
    updated.sort_by_key(|r| r.utf16_index);
    updated.dedup_by_key(|r| r.utf16_index);
    *runs = updated;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_rank_popcnt_bijection_and_64x_memory_compactness() {
        let unit = "한글🦀테스트ABC123가나다라마바사!🚀\n";
        let big = unit.repeat(2000);
        let idx = BitRankUtfIndex::build(&big);
        assert!(idx.heap_bytes() * 40 < big.len() * 24);

        let mut u16_acc = 0u32;
        for (b_pos, ch) in big.char_indices() {
            assert_eq!(
                idx.to_utf16(Utf8Offset(b_pos)).unwrap(),
                Utf16Offset(u16_acc)
            );
            assert_eq!(
                idx.to_utf8(Utf16Offset(u16_acc)).unwrap(),
                Utf8Offset(b_pos)
            );
            if ch.len_utf16() == 2 {
                assert_eq!(
                    idx.to_utf8(Utf16Offset(u16_acc + 1)),
                    Err(EditError::InvalidUtf16Boundary(u16_acc + 1))
                );
            }
            u16_acc += ch.len_utf16() as u32;
        }
        assert_eq!(idx.total_utf16(), Utf16Offset(u16_acc));
    }

    #[test]
    fn delta_undo_redo_coalescing_and_dirty_component_isolation() {
        let doc = PagesDocument::new_blank_korean_a4("첫째 줄입니다.\n둘째 줄입니다.").unwrap();
        let mut session = EditorSession::new(doc);
        session.clear_dirty_paragraphs();

        session.type_char_coalesced(Utf16Offset(0), "가").unwrap();
        session.type_char_coalesced(Utf16Offset(1), "나").unwrap();
        assert_eq!(session.undo_depth(), 1);
        assert!(session.dirty_paragraphs.contains(0));
        assert!(!session.dirty_paragraphs.contains(1));

        session.undo().unwrap();
        assert_eq!(session.snapshot().text, "첫째 줄입니다.\n둘째 줄입니다.");
        session.redo().unwrap();
        assert_eq!(
            session.snapshot().text,
            "가나첫째 줄입니다.\n둘째 줄입니다."
        );
        session.flush_to_document().unwrap();
        assert_eq!(
            session.doc.read_body_snapshot().unwrap().text,
            "가나첫째 줄입니다.\n둘째 줄입니다."
        );
    }
}
