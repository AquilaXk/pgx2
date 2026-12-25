#![forbid(unsafe_code)]

//! Core document model types, message IDs, `ModelError`, and `PagesDocument`.

use crate::rich::{ParaDataEntry, RgbaColor};
use pgx2_container::{ContainerError, PagesPackage};
use pgx2_contracts::BudgetViolation;
use pgx2_drawable::DrawableError;
use pgx2_image::ImageError;
use pgx2_wire::{decode_reference, encode_reference, ObjectId, RawMessage, WireError};
use std::collections::BTreeMap;
use std::fmt;

/// Constant `MSG_STYLESHEET` (MSG STYLESHEET).
pub const MSG_STYLESHEET: u32 = 401;
/// Constant `MSG_STORAGE` (MSG STORAGE).
pub const MSG_STORAGE: u32 = 2001;
/// Constant `MSG_DRAWABLE_ATTACHMENT` (MSG DRAWABLE ATTACHMENT).
pub const MSG_DRAWABLE_ATTACHMENT: u32 = 2003;
/// Constant `MSG_FOOTNOTE_ATTACHMENT` (MSG FOOTNOTE ATTACHMENT).
pub const MSG_FOOTNOTE_ATTACHMENT: u32 = 2008;
/// Constant `MSG_COMMENT_STORAGE` (MSG COMMENT STORAGE).
pub const MSG_COMMENT_STORAGE: u32 = 2013;
/// Constant `MSG_SHAPE_INFO` (MSG SHAPE INFO).
pub const MSG_SHAPE_INFO: u32 = 2011;
/// Constant `MSG_CHAR_STYLE` (MSG CHAR STYLE).
pub const MSG_CHAR_STYLE: u32 = 2021;
/// Constant `MSG_PARA_STYLE` (MSG PARA STYLE).
pub const MSG_PARA_STYLE: u32 = 2022;
/// Constant `MSG_LIST_STYLE` (MSG LIST STYLE).
pub const MSG_LIST_STYLE: u32 = 2023;
/// Constant `MSG_COLUMN_STYLE` (MSG COLUMN STYLE).
pub const MSG_COLUMN_STYLE: u32 = 2024;
/// Constant `MSG_SHAPE_STYLE` (MSG SHAPE STYLE).
pub const MSG_SHAPE_STYLE: u32 = 2025;
/// Constant `MSG_HYPERLINK_FIELD` (MSG HYPERLINK FIELD).
pub const MSG_HYPERLINK_FIELD: u32 = 2032;
/// Constant `MSG_CHANGE` (MSG CHANGE).
pub const MSG_CHANGE: u32 = 2060;
/// Constant `MSG_IMAGE` (MSG IMAGE).
pub const MSG_IMAGE: u32 = 3005;
/// Constant `MSG_ANNOTATION_AUTHOR` (MSG ANNOTATION AUTHOR).
pub const MSG_ANNOTATION_AUTHOR: u32 = 212;
/// Constant `MSG_ANNOTATION_AUTHOR_LEGACY` (MSG ANNOTATION AUTHOR LEGACY).
pub const MSG_ANNOTATION_AUTHOR_LEGACY: u32 = 3055;
/// Constant `MSG_COMMENT` (MSG COMMENT).
pub const MSG_COMMENT: u32 = 3056;
/// Constant `MSG_TABLE_INFO` (MSG TABLE INFO).
pub const MSG_TABLE_INFO: u32 = 6000;
/// Constant `MSG_TABLE_MODEL` (MSG TABLE MODEL).
pub const MSG_TABLE_MODEL: u32 = 6001;
/// Constant `MSG_TABLE_TILE` (MSG TABLE TILE).
pub const MSG_TABLE_TILE: u32 = 6002;
/// Constant `MSG_TABLE_DATA_LIST` (MSG TABLE DATA LIST).
pub const MSG_TABLE_DATA_LIST: u32 = 6005;
/// Constant `MSG_TABLE_RICH_PAYLOAD` (MSG TABLE RICH PAYLOAD).
pub const MSG_TABLE_RICH_PAYLOAD: u32 = 6218;
/// Constant `MSG_TP_DOCUMENT` (MSG TP DOCUMENT).
pub const MSG_TP_DOCUMENT: u32 = 10_000;
/// Constant `MSG_FLOATING_DRAWABLES` (MSG FLOATING DRAWABLES).
pub const MSG_FLOATING_DRAWABLES: u32 = 10_010;
/// Constant `MSG_SECTION` (MSG SECTION).
pub const MSG_SECTION: u32 = 10_011;
/// Constant `MSG_TP_SETTINGS` (MSG TP SETTINGS).
pub const MSG_TP_SETTINGS: u32 = 10_012;
/// Constant `MSG_HEADER_FOOTER_FRAGMENT` (MSG HEADER FOOTER FRAGMENT).
pub const MSG_HEADER_FOOTER_FRAGMENT: u32 = 10_143;
/// Constant `MSG_PACKAGE_METADATA` (MSG PACKAGE METADATA).
pub const MSG_PACKAGE_METADATA: u32 = 11_006;

/// Constant `OBJECT_REPLACEMENT_CHAR` (OBJECT REPLACEMENT CHAR).
pub const OBJECT_REPLACEMENT_CHAR: char = '\u{FFFC}';

/// Enumerates `TextAlignment` variants for `doc_types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignment {
    Left = 0,
    Right = 1,
    Center = 2,
    Justified = 3,
    Natural = 4,
}

impl TextAlignment {
    /// Constructs `TextAlignment` via `from_u64`.
    pub fn from_u64(v: u64) -> Self {
        match v {
            1 => TextAlignment::Right,
            2 => TextAlignment::Center,
            3 => TextAlignment::Justified,
            4 => TextAlignment::Natural,
            _ => TextAlignment::Left,
        }
    }
}

/// Represents `PageSetup` (page setup) in `doc_types`.
#[derive(Debug, Clone, PartialEq)]
pub struct PageSetup {
    pub page_width_pt: f32,
    pub page_height_pt: f32,
    pub left_margin_pt: f32,
    pub right_margin_pt: f32,
    pub top_margin_pt: f32,
    pub bottom_margin_pt: f32,
    pub header_margin_pt: f32,
    pub footer_margin_pt: f32,
    pub paper_id: String,
    pub header_text: String,
    pub footer_text: String,
}

impl Default for PageSetup {
    fn default() -> Self {
        Self {
            page_width_pt: 595.28,
            page_height_pt: 841.89,
            left_margin_pt: 56.69,
            right_margin_pt: 56.69,
            top_margin_pt: 56.69,
            bottom_margin_pt: 56.69,
            header_margin_pt: 28.35,
            footer_margin_pt: 28.35,
            paper_id: "iso-a4".to_string(),
            header_text: String::new(),
            footer_text: String::new(),
        }
    }
}

/// Represents `StyleRun` (style run) in `doc_types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRun {
    pub utf16_index: u32,
    pub style_id: Option<ObjectId>,
}

/// Represents `ParagraphStyleSummary` (paragraph style summary) in `doc_types`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParagraphStyleSummary {
    pub id: ObjectId,
    pub name: String,
    pub identifier: String,
    pub parent: Option<ObjectId>,
    pub is_variation: bool,
    pub alignment: TextAlignment,
    pub keep_with_next: bool,
    pub page_break_before: bool,
    pub is_callout: bool,
    pub heading_level: Option<u8>,
    pub first_line_indent_pt: f32,
    pub left_indent_pt: f32,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub font_size_pt: f32,
    pub bold_heading: bool,
    pub italic: bool,
    pub font_family: String,
    pub text_color: Option<RgbaColor>,
    pub background_color: Option<RgbaColor>,
    pub line_spacing_multiple: Option<f32>,
    pub border_sides: u8,
    pub border_width_pt: f32,
    pub border_color: Option<RgbaColor>,
    pub border_offset_pt: f32,
}

/// Represents `ParagraphBreakPolicy` (paragraph break policy) in `doc_types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParagraphBreakPolicy {
    pub keep_lines_together: bool,
    pub widow_orphan_control: bool,
    pub widow_min_lines: u8,
    pub orphan_min_lines: u8,
}

impl Default for ParagraphBreakPolicy {
    fn default() -> Self {
        Self {
            keep_lines_together: false,
            widow_orphan_control: true,
            widow_min_lines: 2,
            orphan_min_lines: 2,
        }
    }
}

/// Represents `BodyStorageSnapshot` (body storage snapshot) in `doc_types`.
#[derive(Debug, Clone, Default)]
pub struct BodyStorageSnapshot {
    pub text: String,
    pub para_runs: Vec<StyleRun>,
    pub char_runs: Vec<StyleRun>,
    pub list_runs: Vec<StyleRun>,
    pub attachment_runs: Vec<StyleRun>,
    pub smartfield_runs: Vec<StyleRun>,
    pub column_runs: Vec<StyleRun>,
    pub footnote_runs: Vec<StyleRun>,
    pub section_runs: Vec<StyleRun>,
    pub insertion_runs: Vec<StyleRun>,
    pub deletion_runs: Vec<StyleRun>,
    pub comment_runs: Vec<StyleRun>,
    pub para_data: Vec<ParaDataEntry>,
    pub para_starts: Vec<ParaDataEntry>,
}

/// Enumerates `ModelError` variants for `doc_types`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    Container(ContainerError),
    Wire(WireError),
    Image(ImageError),
    Drawable(DrawableError),
    Budget(BudgetViolation),
    FormulaSyntax(String),
    EquationSyntax(String),
    NotPagesDocument,
    MissingBodyStorage,
    MissingStylesheet,
    MissingPackageMetadata,
    MissingFootnoteStorage(u32),
    CorruptTableGraph,
    InvalidUtf16RunBounds { run_index: u32, utf16_len: u32 },
    CyclicStyleInheritance(ObjectId),
}

impl From<ContainerError> for ModelError {
    fn from(e: ContainerError) -> Self {
        ModelError::Container(e)
    }
}

impl From<WireError> for ModelError {
    fn from(e: WireError) -> Self {
        ModelError::Wire(e)
    }
}

impl From<ImageError> for ModelError {
    fn from(e: ImageError) -> Self {
        ModelError::Image(e)
    }
}

impl From<DrawableError> for ModelError {
    fn from(e: DrawableError) -> Self {
        ModelError::Drawable(e)
    }
}

impl From<BudgetViolation> for ModelError {
    fn from(e: BudgetViolation) -> Self {
        ModelError::Budget(e)
    }
}

impl From<pgx2_calc::FormulaParseError> for ModelError {
    fn from(e: pgx2_calc::FormulaParseError) -> Self {
        match e {
            pgx2_calc::FormulaParseError::Budget(b) => ModelError::Budget(b),
            other => ModelError::FormulaSyntax(other.to_string()),
        }
    }
}

impl From<pgx2_equation::EquationError> for ModelError {
    fn from(e: pgx2_equation::EquationError) -> Self {
        match e {
            pgx2_equation::EquationError::Budget(b) => ModelError::Budget(b),
            other => ModelError::EquationSyntax(other.to_string()),
        }
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl std::error::Error for ModelError {}

/// Computes or performs `decode_object_attribute_table` in `doc_types`.
pub fn decode_object_attribute_table(bytes: &[u8]) -> Result<Vec<StyleRun>, WireError> {
    let tbl = RawMessage::decode(bytes)?;
    let mut runs = Vec::new();
    for entry_bytes in tbl.get_all_bytes(1) {
        let entry = RawMessage::decode(entry_bytes)?;
        let idx = entry.get_varint(1).ok_or(WireError::MissingRequiredField(
            "ObjectAttribute.character_index",
        ))? as u32;
        let target = match entry.get_bytes(2) {
            Some(ref_bytes) => Some(decode_reference(ref_bytes)?),
            None => None,
        };
        runs.push(StyleRun {
            utf16_index: idx,
            style_id: target,
        });
    }
    Ok(runs)
}

/// Computes or performs `encode_object_attribute_table` in `doc_types`.
pub fn encode_object_attribute_table(runs: &[StyleRun]) -> Vec<u8> {
    let mut entries = Vec::with_capacity(runs.len());
    for r in runs {
        let mut entry = RawMessage::default();
        entry.set_varint(1, r.utf16_index as u64);
        if let Some(id) = r.style_id {
            entry.set_bytes(2, encode_reference(id));
        }
        entries.push(entry.encode());
    }
    let mut tbl = RawMessage::default();
    tbl.replace_repeated_bytes(1, entries);
    tbl.encode()
}

/// Represents `AnnotationAuthorInfo` (annotation author info) in `doc_types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationAuthorInfo {
    pub id: ObjectId,
    pub name: String,
    pub color: RgbaColor,
}

pub(crate) type ObjectIndexCacheEntry = (u64, usize, BTreeMap<ObjectId, (String, usize)>);
pub(crate) type ParaBorderSpec = (u8, f32, Option<RgbaColor>, f32);

/// Represents `PagesDocument` (pages document) in `doc_types`.
pub struct PagesDocument {
    pub package: PagesPackage,
    pub body_storage_id: ObjectId,
    pub stylesheet_id: ObjectId,
    pub meta_generation: u64,
    pub(crate) object_index_cache: std::sync::RwLock<ObjectIndexCacheEntry>,
}
