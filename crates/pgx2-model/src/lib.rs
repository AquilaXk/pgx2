#![forbid(unsafe_code)]

pub mod chart_equation;
pub mod linked_thread;
pub mod markdown;
pub mod media_drawable;
pub mod page_master;
pub mod rich;
pub mod section;
pub mod shape;
pub mod table;
pub mod toc_endnote;

pub use chart_equation::{
    decode_all_charts, decode_all_equations, encode_chart_archive_objects,
    encode_equation_archive_objects, PagesChart, PagesEquation, MSG_CHART_ARCHIVE,
    MSG_EQUATION_ARCHIVE,
};
pub use linked_thread::{
    decode_linked_thread_graph_object, encode_linked_thread_graph_object, CanvasPageSpec,
    FrameColumnSpec, FrameInsetPadding, LinkedTextFrame, LinkedTextThreadGraph, ThreadColorTag,
    ThreadInlineLink, ThreadParagraphStyle, ThreadStoryParagraphView, ThreadStoryStorage,
    MSG_CANVAS_PAGE_ARCHIVE, MSG_LINKED_THREAD_ARCHIVE,
};
pub use markdown::render_document_markdown;
pub use media_drawable::{floating_shape_to_drawable_node, EmbeddedMediaAsset};
pub use page_master::{
    decode_facing_pages_fields, decode_section_master_object, encode_facing_pages_fields,
    encode_section_master_object, expand_smart_field_template, expand_smart_field_tokens,
    parse_smart_field_template, resolve_section_master_chain, DocumentMode, FacingPagesSpec,
    HeaderFooterSlotSpec, HeaderFooterTriad, MasterBackgroundWatermark, MasterBorderOrnament,
    MasterCapabilityMask64, PageNumberFormat, PageNumberStartMode, PageOrientation, PageParity,
    PaperPreset, ResolvedHorizontalMarginsQ26, SectionMasterSet, SectionPageNumbering,
    SmartFieldContext, SmartFieldToken, MSG_PAGE_MASTER,
};
pub use rich::{
    build_character_style_object, build_footnote_objects, build_hyperlink_object,
    build_inline_image_objects, build_list_style_object, decode_character_style,
    decode_comments_for_runs, decode_inline_image, decode_list_style_kind, decode_para_data_table,
    decode_tracked_changes, encode_para_data_table, paired_object_spans, slice_utf16_range,
    strip_leading_footnote_mark, CharacterStyleSummary, CommentScope, CommentSpan, FootnoteEntry,
    HyperlinkSpan, InlineImage, ListKind, ParaDataEntry, RgbaColor, TrackedChangeKind,
    TrackedChangeSpan,
};
pub use section::{
    build_column_style_object, build_section_object, decode_column_styles_resolved,
    decode_section_background_color, decode_section_object, set_section_object_background_color,
    ColumnLayoutSpec, ColumnStyleSummary, PagesSection, SectionStartKind, SECTION_BREAK_CHAR,
};
pub use shape::{
    build_floating_drawables_archive, build_shape_style_object, decode_all_floating_shapes,
    encode_floating_shape_objects, FloatingShape, ShapeAnchor, TextWrapMode, VerticalTextAlign,
};
pub use table::{
    decode_table_from_info_object, decode_table_from_objects, encode_table_archive_objects,
    CellAlign, CellValue, PagesTable, TableCell, TableRichCellStyle, TableRichMetadata,
    TST_EMPTY_CELL_SENTINEL, TST_TILE_OFFSET_BYTES,
};
pub use toc_endnote::{
    assign_hierarchical_prefixes, decode_footnote_policy_object, decode_toc_definition_object,
    encode_footnote_policy_object, encode_toc_definition_object, filter_candidates_for_toc,
    harvest_toc_candidates, infer_style_heading_level, write_footnote_policy_into_settings_msg,
    FootnoteLayoutPolicy, FootnoteMarkFormat, FootnoteNumberingRestart, FootnotePlacementKind,
    HeadingSourceOrigin, TocCandidateHeading, TocDefinition, TocLeaderKind, TocLevelRule,
    TocNumberPosition, TocResolvedEntry, TocScope, MSG_ENDNOTE_CONFIG, MSG_ENDNOTE_CONFIG_LEGACY,
    MSG_TOC_ENTRY, MSG_TOC_INFO,
};

use pgx2_container::{fnv1a_64, ComponentSlot, ContainerError, ContainerTopology, PagesPackage};
use pgx2_contracts::BudgetViolation;
use pgx2_drawable::DrawableError;
use pgx2_image::ImageError;
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;
use std::fmt;

pub const MSG_STYLESHEET: u32 = 401;
pub const MSG_STORAGE: u32 = 2001;
pub const MSG_DRAWABLE_ATTACHMENT: u32 = 2003;
pub const MSG_FOOTNOTE_ATTACHMENT: u32 = 2008;
pub const MSG_COMMENT_STORAGE: u32 = 2013;
pub const MSG_SHAPE_INFO: u32 = 2011;
pub const MSG_CHAR_STYLE: u32 = 2021;
pub const MSG_PARA_STYLE: u32 = 2022;
pub const MSG_LIST_STYLE: u32 = 2023;
pub const MSG_COLUMN_STYLE: u32 = 2024;
pub const MSG_SHAPE_STYLE: u32 = 2025;
pub const MSG_HYPERLINK_FIELD: u32 = 2032;
pub const MSG_CHANGE: u32 = 2060;
pub const MSG_IMAGE: u32 = 3005;
pub const MSG_ANNOTATION_AUTHOR: u32 = 212;
pub const MSG_ANNOTATION_AUTHOR_LEGACY: u32 = 3055;
pub const MSG_COMMENT: u32 = 3056;
pub const MSG_TABLE_INFO: u32 = 6000;
pub const MSG_TABLE_MODEL: u32 = 6001;
pub const MSG_TABLE_TILE: u32 = 6002;
pub const MSG_TABLE_DATA_LIST: u32 = 6005;
pub const MSG_TABLE_RICH_PAYLOAD: u32 = 6218;
pub const MSG_TP_DOCUMENT: u32 = 10_000;
pub const MSG_FLOATING_DRAWABLES: u32 = 10_010;
pub const MSG_SECTION: u32 = 10_011;
pub const MSG_TP_SETTINGS: u32 = 10_012;
pub const MSG_HEADER_FOOTER_FRAGMENT: u32 = 10_143;
pub const MSG_PACKAGE_METADATA: u32 = 11_006;

pub const OBJECT_REPLACEMENT_CHAR: char = '\u{FFFC}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignment {
    Left = 0,
    Right = 1,
    Center = 2,
    Justified = 3,
    Natural = 4,
}

impl TextAlignment {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRun {
    pub utf16_index: u32,
    pub style_id: Option<ObjectId>,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationAuthorInfo {
    pub id: ObjectId,
    pub name: String,
    pub color: RgbaColor,
}

type ObjectIndexCacheEntry = (u64, usize, BTreeMap<ObjectId, (String, usize)>);
type ParaBorderSpec = (u8, f32, Option<RgbaColor>, f32);

pub struct PagesDocument {
    pub package: PagesPackage,
    pub body_storage_id: ObjectId,
    pub stylesheet_id: ObjectId,
    pub meta_generation: u64,
    object_index_cache: std::sync::RwLock<ObjectIndexCacheEntry>,
}

impl PagesDocument {
    pub fn open_zip_bytes(bytes: &[u8]) -> Result<Self, ModelError> {
        let package = PagesPackage::from_zip_bytes(bytes)?;
        Self::from_package(package)
    }

    pub fn open_zip_bytes_with_budget(
        bytes: &[u8],
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<Self, ModelError> {
        let package = PagesPackage::from_zip_bytes_with_budget(bytes, budget)?;
        Self::from_package(package)
    }

    pub fn open_path(path: &std::path::Path) -> Result<Self, ModelError> {
        let package = PagesPackage::open_path(path)?;
        Self::from_package(package)
    }

    pub fn from_package(mut package: PagesPackage) -> Result<Self, ModelError> {
        let (stylesheet_id, body_storage_id, needs_synth_body) = {
            let doc_slot = package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?;
            let doc_objs = doc_slot.ensure_decoded()?;

            let root = doc_objs
                .iter()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                .ok_or(ModelError::NotPagesDocument)?;
            let root_msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;

            if root_msg.get_bytes(15).is_none() {
                return Err(ModelError::NotPagesDocument);
            }

            let stylesheet_id =
                decode_reference(root_msg.get_bytes(2).ok_or(ModelError::MissingStylesheet)?)?;
            let settings_id_opt = root_msg.get_bytes(7).and_then(|b| decode_reference(b).ok());
            let has_body = settings_id_opt
                .and_then(|sid| {
                    doc_objs
                        .iter()
                        .find(|o| o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS))
                })
                .and_then(|so| so.primary_message())
                .and_then(|sm| sm.get_bool(1))
                .or_else(|| root_msg.get_bool(38))
                .unwrap_or(true);
            match root_msg.get_bytes(4) {
                Some(ref_b) => {
                    let bid = decode_reference(ref_b)?;
                    let exists = doc_objs
                        .iter()
                        .any(|o| o.id == bid && o.primary_type() == Some(MSG_STORAGE));
                    if !exists && !has_body {
                        (stylesheet_id, bid, true)
                    } else {
                        (stylesheet_id, bid, false)
                    }
                }
                None if !has_body => (stylesheet_id, ObjectId(200), true),
                None => return Err(ModelError::MissingBodyStorage),
            }
        };

        if needs_synth_body {
            if let Some(doc_slot) = package.iwa_components.get_mut("Index/Document.iwa") {
                let objs = doc_slot.decode_mut()?;
                let mut storage_msg = RawMessage::default();
                storage_msg.set_varint(1, 1);
                storage_msg.set_bytes(2, encode_reference(stylesheet_id));
                let storage_obj = ArchiveObject::new_single(
                    body_storage_id,
                    MSG_STORAGE,
                    vec![1, 0, 5],
                    storage_msg,
                );
                objs.push(storage_obj);
                if let Some(root) = objs
                    .iter_mut()
                    .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                {
                    if let Some(rm) = root.primary_message_mut() {
                        if rm.get_bytes(4).is_none() {
                            rm.set_bytes(4, encode_reference(body_storage_id));
                        }
                    }
                }
            }
        }

        let doc = Self {
            package,
            body_storage_id,
            stylesheet_id,
            meta_generation: 1,
            object_index_cache: std::sync::RwLock::new((0, 0, BTreeMap::new())),
        };
        let _ = doc.read_body_snapshot()?;
        Ok(doc)
    }

    pub fn new_blank_korean_a4(initial_text: &str) -> Result<Self, ModelError> {
        Self::new_with_setup(initial_text, PageSetup::default())
    }

    pub fn new_page_layout_a4(canvas_page_count: usize) -> Result<Self, ModelError> {
        let mut doc = Self::new_with_setup("", PageSetup::default())?;
        let count = canvas_page_count.max(1);
        let graph_id = doc.allocate_object_id()?;
        let mut graph = LinkedTextThreadGraph::new(graph_id);
        for idx in 0..count {
            graph
                .canvas_pages
                .push(CanvasPageSpec::standard(idx as u32, ObjectId(4)));
        }
        doc.set_linked_thread_graph(&graph)?;
        doc.set_document_mode(DocumentMode::PageLayout)?;
        Ok(doc)
    }

    pub fn new_with_setup(initial_text: &str, setup: PageSetup) -> Result<Self, ModelError> {
        let mut pkg = PagesPackage::new(ContainerTopology::FlatZip);

        let stylesheet_id = ObjectId(100);
        let body_para_style_id = ObjectId(101);
        let heading1_style_id = ObjectId(102);
        let heading2_style_id = ObjectId(103);
        let callout_style_id = ObjectId(104);
        let bullet_list_id = ObjectId(105);
        let numbered_list_id = ObjectId(106);
        let default_col_style_id = ObjectId(107);
        let floating_drawables_id = ObjectId(3);
        let default_section_id = ObjectId(4);
        let body_storage_id = ObjectId(200);
        let header_storage_id = ObjectId(201);
        let footer_storage_id = ObjectId(202);
        let doc_root_id = ObjectId(1);
        let metadata_id = ObjectId(2);

        let body_style = build_paragraph_style_full(
            body_para_style_id,
            stylesheet_id,
            "본문",
            "paragraph-style-default",
            None,
            false,
            TextAlignment::Left,
            false,
            false,
            false,
            0.0,
            0.0,
            0.0,
            6.0,
            11.0,
            false,
        );
        let h1_style = build_paragraph_style_full(
            heading1_style_id,
            stylesheet_id,
            "제목 1",
            "paragraph-style-heading-1",
            Some(body_para_style_id),
            false,
            TextAlignment::Left,
            true,
            false,
            false,
            0.0,
            0.0,
            14.0,
            8.0,
            18.0,
            true,
        );
        let h2_style = build_paragraph_style_full(
            heading2_style_id,
            stylesheet_id,
            "제목 2",
            "paragraph-style-heading-2",
            Some(body_para_style_id),
            false,
            TextAlignment::Left,
            true,
            false,
            false,
            0.0,
            0.0,
            10.0,
            5.0,
            13.5,
            true,
        );
        let callout_style = build_paragraph_style_full(
            callout_style_id,
            stylesheet_id,
            "콜아웃 박스",
            "paragraph-style-callout",
            Some(body_para_style_id),
            false,
            TextAlignment::Left,
            false,
            false,
            true,
            0.0,
            0.0,
            6.0,
            8.0,
            10.5,
            false,
        );
        let bullet_list = build_list_style_object(bullet_list_id, stylesheet_id, ListKind::Bullet);
        let numbered_list =
            build_list_style_object(numbered_list_id, stylesheet_id, ListKind::Numbered);
        let default_col_style = build_column_style_object(
            default_col_style_id,
            stylesheet_id,
            "None",
            "column-style-default",
            true,
            &ColumnLayoutSpec::single(),
            false,
        );

        let mut ss_msg = RawMessage::default();
        ss_msg.replace_repeated_bytes(
            1,
            vec![
                encode_reference(body_para_style_id),
                encode_reference(heading1_style_id),
                encode_reference(heading2_style_id),
                encode_reference(callout_style_id),
                encode_reference(bullet_list_id),
                encode_reference(numbered_list_id),
                encode_reference(default_col_style_id),
            ],
        );
        ss_msg.set_bool(3, false);

        let mut ident_entries = Vec::new();
        for (ident, oid) in &[
            ("paragraph-style-default", body_para_style_id),
            ("paragraph-style-heading-1", heading1_style_id),
            ("paragraph-style-heading-2", heading2_style_id),
            ("paragraph-style-callout", callout_style_id),
            ("liststyle-bullet", bullet_list_id),
            ("liststyle-numbered", numbered_list_id),
            ("column-style-default", default_col_style_id),
        ] {
            let mut e = RawMessage::default();
            e.set_str(1, ident);
            e.set_bytes(2, encode_reference(*oid));
            ident_entries.push(e.encode());
        }
        ss_msg.replace_repeated_bytes(4, ident_entries);

        let mut ss_obj =
            ArchiveObject::new_single(stylesheet_id, MSG_STYLESHEET, vec![1, 0, 5], ss_msg);
        ss_obj.set_object_references(vec![
            body_para_style_id,
            heading1_style_id,
            heading2_style_id,
            callout_style_id,
            bullet_list_id,
            numbered_list_id,
            default_col_style_id,
        ]);

        pkg.iwa_components.insert(
            "Index/DocumentStylesheet.iwa".to_string(),
            ComponentSlot::Decoded {
                original_bytes: Vec::new(),
                objects: vec![
                    ss_obj,
                    body_style,
                    h1_style,
                    h2_style,
                    callout_style,
                    bullet_list,
                    numbered_list,
                    default_col_style,
                ],
                dirty: true,
            },
        );

        let mut storage_msg = RawMessage::default();
        storage_msg.set_varint(1, 1);
        storage_msg.set_bytes(2, encode_reference(stylesheet_id));
        storage_msg.set_str(3, initial_text);
        let init_runs = vec![StyleRun {
            utf16_index: 0,
            style_id: Some(body_para_style_id),
        }];
        storage_msg.set_bytes(5, encode_object_attribute_table(&init_runs));
        storage_msg.set_bytes(
            12,
            encode_object_attribute_table(&[StyleRun {
                utf16_index: 0,
                style_id: Some(default_col_style_id),
            }]),
        );
        storage_msg.set_bytes(
            17,
            encode_object_attribute_table(&[StyleRun {
                utf16_index: 0,
                style_id: Some(default_section_id),
            }]),
        );
        let mut storage_obj =
            ArchiveObject::new_single(body_storage_id, MSG_STORAGE, vec![1, 0, 5], storage_msg);
        storage_obj.set_object_references(vec![
            stylesheet_id,
            body_para_style_id,
            default_col_style_id,
            default_section_id,
        ]);
        let floating_obj =
            build_floating_drawables_archive(floating_drawables_id, &BTreeMap::new());
        let settings_id = ObjectId(7);
        let hf_frag_id = ObjectId(143);
        let hdr_center_id = ObjectId(144);
        let hdr_right_id = ObjectId(145);
        let ftr_center_id = ObjectId(146);
        let ftr_right_id = ObjectId(147);

        let mut section_obj = build_section_object(
            default_section_id,
            "Section 1",
            SectionStartKind::NextPage,
            true,
        );
        if let Some(sec_msg) = section_obj.primary_message_mut() {
            let hf_ref = encode_reference(hf_frag_id);
            sec_msg.set_bytes(23, hf_ref.clone());
            sec_msg.set_bytes(24, hf_ref.clone());
            sec_msg.set_bytes(25, hf_ref);
        }
        section_obj.set_object_references(vec![hf_frag_id]);

        let make_hf_storage = |oid: ObjectId, txt: &str| -> ArchiveObject {
            let mut m = RawMessage::default();
            m.set_varint(1, 3);
            m.set_bytes(2, encode_reference(stylesheet_id));
            m.set_str(3, txt);
            ArchiveObject::new_single(oid, MSG_STORAGE, vec![1, 0, 5], m)
        };
        let hdr_obj = make_hf_storage(header_storage_id, &setup.header_text);
        let hdr_c_obj = make_hf_storage(hdr_center_id, "");
        let hdr_r_obj = make_hf_storage(hdr_right_id, "");
        let ftr_obj = make_hf_storage(footer_storage_id, &setup.footer_text);
        let ftr_c_obj = make_hf_storage(ftr_center_id, "");
        let ftr_r_obj = make_hf_storage(ftr_right_id, "");

        let mut hf_frag_msg = RawMessage::default();
        hf_frag_msg.replace_repeated_bytes(
            1,
            vec![
                encode_reference(header_storage_id),
                encode_reference(hdr_center_id),
                encode_reference(hdr_right_id),
            ],
        );
        hf_frag_msg.replace_repeated_bytes(
            2,
            vec![
                encode_reference(footer_storage_id),
                encode_reference(ftr_center_id),
                encode_reference(ftr_right_id),
            ],
        );
        let mut hf_frag_obj = ArchiveObject::new_single(
            hf_frag_id,
            MSG_HEADER_FOOTER_FRAGMENT,
            vec![1, 0, 5],
            hf_frag_msg,
        );
        hf_frag_obj.set_object_references(vec![
            header_storage_id,
            hdr_center_id,
            hdr_right_id,
            footer_storage_id,
            ftr_center_id,
            ftr_right_id,
        ]);

        let mut settings_msg = RawMessage::default();
        settings_msg.set_bool(1, true);
        settings_msg.set_bool(2, true);
        settings_msg.set_bool(3, true);
        settings_msg.set_bool(9, false);
        let settings_obj =
            ArchiveObject::new_single(settings_id, MSG_TP_SETTINGS, vec![1, 0, 5], settings_msg);

        let mut super_doc = RawMessage::default();
        super_doc.set_str(3, "ko-KR");
        let mut root_msg = RawMessage::default();
        root_msg.set_bytes(2, encode_reference(stylesheet_id));
        root_msg.set_bytes(3, encode_reference(floating_drawables_id));
        root_msg.set_bytes(4, encode_reference(body_storage_id));
        root_msg.set_bytes(7, encode_reference(settings_id));
        root_msg.set_bytes(15, super_doc.encode());
        root_msg.set_f32(30, setup.page_width_pt);
        root_msg.set_f32(31, setup.page_height_pt);
        root_msg.set_f32(32, setup.left_margin_pt);
        root_msg.set_f32(33, setup.right_margin_pt);
        root_msg.set_f32(34, setup.top_margin_pt);
        root_msg.set_f32(35, setup.bottom_margin_pt);
        root_msg.set_f32(36, setup.header_margin_pt);
        root_msg.set_f32(37, setup.footer_margin_pt);
        root_msg.set_f32(43, 1.0);
        root_msg.set_str(44, &setup.paper_id);

        let mut root_obj =
            ArchiveObject::new_single(doc_root_id, MSG_TP_DOCUMENT, vec![1, 0, 5], root_msg);
        root_obj.set_object_references(vec![
            stylesheet_id,
            floating_drawables_id,
            body_storage_id,
            settings_id,
        ]);

        pkg.iwa_components.insert(
            "Index/Document.iwa".to_string(),
            ComponentSlot::Decoded {
                original_bytes: Vec::new(),
                objects: vec![
                    root_obj,
                    settings_obj,
                    floating_obj,
                    section_obj,
                    hf_frag_obj,
                    storage_obj,
                    hdr_obj,
                    hdr_c_obj,
                    hdr_r_obj,
                    ftr_obj,
                    ftr_c_obj,
                    ftr_r_obj,
                ],
                dirty: true,
            },
        );

        let mut comp_doc = RawMessage::default();
        comp_doc.set_varint(1, 1);
        comp_doc.set_str(2, "Document");
        comp_doc.set_str(3, "Document");
        comp_doc.set_bool(5, true);

        let mut comp_ss = RawMessage::default();
        comp_ss.set_varint(1, 2);
        comp_ss.set_str(2, "DocumentStylesheet");
        comp_ss.set_str(3, "DocumentStylesheet");
        comp_ss.set_bool(5, true);

        let mut meta_msg = RawMessage::default();
        meta_msg.set_varint(1, 1000);
        meta_msg.replace_repeated_bytes(3, vec![comp_doc.encode(), comp_ss.encode()]);
        meta_msg.set_varint(7, 1);
        let meta_obj =
            ArchiveObject::new_single(metadata_id, MSG_PACKAGE_METADATA, vec![1, 0, 5], meta_msg);

        pkg.iwa_components.insert(
            "Index/Metadata.iwa".to_string(),
            ComponentSlot::Decoded {
                original_bytes: Vec::new(),
                objects: vec![meta_obj],
                dirty: true,
            },
        );
        let calc_stub =
            ArchiveObject::new_single(ObjectId(900), 4000, vec![1, 0, 5], RawMessage::default());
        pkg.iwa_components.insert(
            "Index/CalculationEngine.iwa".to_string(),
            ComponentSlot::Clean(pgx2_wire::encode_iwa_objects(&[calc_stub])),
        );

        pkg.raw_assets.insert(
            "Metadata/DocumentIdentifier".to_string(),
            b"PGX2-CLEANROOM-0000-0001".to_vec(),
        );

        Self::from_package(pkg)
    }

    fn ensure_tp_settings_id(&mut self) -> Result<ObjectId, ModelError> {
        let existing_sid = {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            let root = doc_objs
                .iter()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                .ok_or(ModelError::NotPagesDocument)?;
            let msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
            msg.get_bytes(7)
                .and_then(|b| decode_reference(b).ok())
                .filter(|sid| {
                    doc_objs
                        .iter()
                        .any(|o| o.id == *sid && o.primary_type() == Some(MSG_TP_SETTINGS))
                })
                .or_else(|| {
                    doc_objs
                        .iter()
                        .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
                        .map(|o| o.id)
                })
        };
        if let Some(sid) = existing_sid {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .decode_mut()?;
            if let Some(root) = doc_objs
                .iter_mut()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            {
                if let Some(rm) = root.primary_message_mut() {
                    if rm.get_bytes(7).is_none() {
                        rm.set_bytes(7, encode_reference(sid));
                    }
                }
            }
            return Ok(sid);
        }

        let new_sid = self.allocate_object_id()?;
        let mut sm = RawMessage::default();
        sm.set_bool(1, true);
        sm.set_bool(9, false);
        let s_obj = ArchiveObject::new_single(new_sid, MSG_TP_SETTINGS, vec![1, 0, 5], sm);
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        if let Some(root) = doc_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
        {
            if let Some(rm) = root.primary_message_mut() {
                rm.set_bytes(7, encode_reference(new_sid));
            }
        }
        doc_objs.push(s_obj);
        Ok(new_sid)
    }

    pub fn document_mode(&mut self) -> Result<DocumentMode, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        let sid_opt = msg.get_bytes(7).and_then(|b| decode_reference(b).ok());
        let has_body = sid_opt
            .and_then(|sid| {
                doc_objs
                    .iter()
                    .find(|o| o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .or_else(|| {
                doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .and_then(|so| so.primary_message())
            .and_then(|sm| sm.get_bool(1))
            .or_else(|| msg.get_bool(38))
            .unwrap_or(true);
        Ok(DocumentMode::from_has_body_flag(has_body))
    }

    pub fn set_document_mode(&mut self, mode: DocumentMode) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = self.ensure_tp_settings_id()?;
        {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .decode_mut()?;
            for o in doc_objs.iter_mut() {
                if o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS) {
                    if let Some(sm) = o.primary_message_mut() {
                        sm.set_bool(1, mode.has_body_flow());
                    }
                }
            }
        }
        if mode == DocumentMode::PageLayout {
            let mut graph = self.linked_thread_graph()?;
            if graph.canvas_pages.is_empty() {
                let max_page = graph.max_referenced_page_index().unwrap_or(0);
                for idx in 0..=max_page {
                    graph
                        .canvas_pages
                        .push(CanvasPageSpec::standard(idx, ObjectId(4)));
                }
                self.set_linked_thread_graph(&graph)?;
            }
        }
        Ok(())
    }

    pub fn facing_pages_spec(&mut self) -> Result<FacingPagesSpec, ModelError> {
        let setup = self.page_setup()?;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let root_msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        let sid_opt = root_msg.get_bytes(7).and_then(|b| decode_reference(b).ok());
        if let Some(settings_msg) = sid_opt
            .and_then(|sid| {
                doc_objs
                    .iter()
                    .find(|o| o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .or_else(|| {
                doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .and_then(|so| so.primary_message())
        {
            if settings_msg.get_bool(9).is_some() || settings_msg.get_bytes(85).is_some() {
                return Ok(decode_facing_pages_fields(
                    settings_msg,
                    setup.left_margin_pt,
                    setup.right_margin_pt,
                )?);
            }
        }
        Ok(decode_facing_pages_fields(
            root_msg,
            setup.left_margin_pt,
            setup.right_margin_pt,
        )?)
    }

    pub fn set_facing_pages_spec(&mut self, spec: &FacingPagesSpec) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = self.ensure_tp_settings_id()?;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        for o in doc_objs.iter_mut() {
            if o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS) {
                if let Some(sm) = o.primary_message_mut() {
                    encode_facing_pages_fields(sm, spec);
                }
            }
        }
        Ok(())
    }

    pub fn section_masters(&mut self) -> Result<BTreeMap<ObjectId, SectionMasterSet>, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut out = BTreeMap::new();
        for obj in doc_objs {
            if let Some(m) = decode_section_master_object(obj)? {
                out.insert(m.section_id, m);
            }
        }
        Ok(out)
    }

    pub fn resolved_section_masters(&mut self) -> Result<Vec<SectionMasterSet>, ModelError> {
        let setup = self.page_setup()?;
        let sections = self.sections()?;
        let explicit = self.section_masters()?;
        let sec_ids: Vec<ObjectId> = sections.iter().map(|s| s.section_id).collect();
        Ok(resolve_section_master_chain(
            &sec_ids,
            &explicit,
            &setup.header_text,
            &setup.footer_text,
        ))
    }

    pub fn upsert_section_master(
        &mut self,
        master: &SectionMasterSet,
    ) -> Result<ObjectId, ModelError> {
        let mut copy = master.clone();
        if copy.master_id.0 == 0 {
            copy.master_id = self.allocate_object_id()?;
        }
        let existing_id = {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            doc_objs
                .iter()
                .filter_map(|o| decode_section_master_object(o).ok().flatten())
                .find(|m| m.section_id == copy.section_id)
                .map(|m| m.master_id)
        };
        if let Some(eid) = existing_id {
            copy.master_id = eid;
        }
        let mid = copy.master_id;
        let obj = encode_section_master_object(&copy);
        self.upsert_document_objects(vec![obj])?;
        Ok(mid)
    }

    pub fn linked_thread_graph(&mut self) -> Result<LinkedTextThreadGraph, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        for obj in doc_objs {
            if let Some(g) = decode_linked_thread_graph_object(obj)? {
                return Ok(g);
            }
        }
        Ok(LinkedTextThreadGraph::new(ObjectId(0)))
    }

    pub fn set_linked_thread_graph(
        &mut self,
        graph: &LinkedTextThreadGraph,
    ) -> Result<ObjectId, ModelError> {
        let mut copy = graph.clone();
        if copy.archive_id.0 == 0 {
            let existing = {
                let doc_objs = self
                    .package
                    .iwa_components
                    .get_mut("Index/Document.iwa")
                    .ok_or(ModelError::NotPagesDocument)?
                    .ensure_decoded()?;
                doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_LINKED_THREAD_ARCHIVE))
                    .map(|o| o.id)
            };
            copy.archive_id = match existing {
                Some(id) => id,
                None => self.allocate_object_id()?,
            };
        }
        let aid = copy.archive_id;
        let obj = encode_linked_thread_graph_object(&copy);
        self.upsert_document_objects(vec![obj])?;
        Ok(aid)
    }

    pub fn toc_definitions(&mut self) -> Result<Vec<TocDefinition>, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut out = Vec::new();
        for obj in doc_objs {
            if let Some(t) = decode_toc_definition_object(obj)? {
                out.push(t);
            }
        }
        out.sort_by_key(|t| (t.anchor_utf16, t.toc_id.0));
        Ok(out)
    }

    pub fn upsert_toc_definition(&mut self, toc: &TocDefinition) -> Result<ObjectId, ModelError> {
        let mut copy = toc.clone();
        if copy.toc_id.0 == 0 {
            copy.toc_id = self.allocate_object_id()?;
        }
        let tid = copy.toc_id;
        let obj = encode_toc_definition_object(&copy);
        self.upsert_document_objects(vec![obj])?;
        Ok(tid)
    }

    pub fn harvest_toc_headings(&mut self) -> Result<Vec<TocCandidateHeading>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let styles = self.paragraph_styles()?;
        let sections = self.sections()?;
        let sec_starts: Vec<u32> = sections.iter().map(|s| s.utf16_start).collect();
        let graph = self.linked_thread_graph()?;
        let graph_opt = if graph.is_empty() { None } else { Some(&graph) };
        Ok(harvest_toc_candidates(
            &snap,
            &styles,
            &sec_starts,
            graph_opt,
            true,
        ))
    }

    pub fn footnote_layout_policy(&mut self) -> Result<FootnoteLayoutPolicy, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        for obj in doc_objs.iter() {
            if obj.primary_type() == Some(MSG_ENDNOTE_CONFIG_LEGACY) {
                if let Some(p) = decode_footnote_policy_object(obj)? {
                    return Ok(p);
                }
            }
        }
        for obj in doc_objs.iter() {
            if obj.primary_type() == Some(MSG_ENDNOTE_CONFIG) {
                if let Some(p) = decode_footnote_policy_object(obj)? {
                    return Ok(p);
                }
            }
        }
        Ok(FootnoteLayoutPolicy::default())
    }

    pub fn set_footnote_layout_policy(
        &mut self,
        policy: &FootnoteLayoutPolicy,
    ) -> Result<ObjectId, ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = self.ensure_tp_settings_id()?;
        let _ = encode_footnote_policy_object;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        for o in doc_objs.iter_mut() {
            if o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS) {
                if let Some(sm) = o.primary_message_mut() {
                    write_footnote_policy_into_settings_msg(sm, policy);
                }
            }
        }
        Ok(sid)
    }

    pub fn paragraph_break_policies(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, ParagraphBreakPolicy>, ModelError> {
        let mut out = BTreeMap::new();
        for comp in ["Index/DocumentStylesheet.iwa", "Index/Document.iwa"] {
            let Some(slot) = self.package.iwa_components.get_mut(comp) else {
                continue;
            };
            for obj in slot.ensure_decoded()? {
                if obj.primary_type() != Some(MSG_PARA_STYLE) {
                    continue;
                }
                let Some(msg) = obj.primary_message() else {
                    continue;
                };
                let props_msg = match msg.get_bytes(12) {
                    Some(b) => RawMessage::decode(b)?,
                    None => RawMessage::default(),
                };
                let keep_lines_together = props_msg.get_varint(9).unwrap_or(0) != 0;
                let widow_orphan_control = props_msg.get_varint(26).unwrap_or(1) != 0;
                let widow_min = (props_msg.get_varint(41).unwrap_or(2) as u8).clamp(1, 8);
                let orphan_min = (props_msg.get_varint(42).unwrap_or(2) as u8).clamp(1, 8);
                out.insert(
                    obj.id,
                    ParagraphBreakPolicy {
                        keep_lines_together,
                        widow_orphan_control,
                        widow_min_lines: if widow_orphan_control { widow_min } else { 1 },
                        orphan_min_lines: if widow_orphan_control { orphan_min } else { 1 },
                    },
                );
            }
        }
        Ok(out)
    }

    pub fn set_paragraph_break_policy(
        &mut self,
        style_id: ObjectId,
        policy: ParagraphBreakPolicy,
    ) -> Result<bool, ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        for comp in ["Index/DocumentStylesheet.iwa", "Index/Document.iwa"] {
            let Some(slot) = self.package.iwa_components.get_mut(comp) else {
                continue;
            };
            let objs = slot.decode_mut()?;
            if let Some(obj) = objs
                .iter_mut()
                .find(|o| o.id == style_id && o.primary_type() == Some(MSG_PARA_STYLE))
            {
                if let Some(msg) = obj.primary_message_mut() {
                    let mut props_msg = match msg.get_bytes(12) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    props_msg.set_bool(9, policy.keep_lines_together);
                    props_msg.set_bool(26, policy.widow_orphan_control);
                    props_msg.set_varint(41, policy.widow_min_lines.max(1) as u64);
                    props_msg.set_varint(42, policy.orphan_min_lines.max(1) as u64);
                    msg.set_bytes(12, props_msg.encode());
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn to_markdown(&mut self) -> Result<String, ModelError> {
        render_document_markdown(self)
    }

    fn ensure_component_for_object(&mut self, id: ObjectId) -> Result<(), ModelError> {
        if self.decoded_object_map().contains_key(&id) {
            return Ok(());
        }
        let tile_prefix = format!("Index/Tables/Tile-{}", id.0);
        let dl_prefix = format!("Index/Tables/DataList-{}", id.0);
        let matching_keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| {
                k.starts_with(&tile_prefix)
                    || k.starts_with(&dl_prefix)
                    || k.ends_with(&format!("-{}.iwa", id.0))
            })
            .cloned()
            .collect();
        for key in matching_keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                let _ = slot.ensure_decoded()?;
            }
        }
        if !self.decoded_object_map().contains_key(&id) {
            let table_keys: Vec<String> = self
                .package
                .iwa_components
                .keys()
                .filter(|k| k.starts_with("Index/Tables/"))
                .cloned()
                .collect();
            for key in table_keys {
                if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                    if !slot.is_decoded() {
                        let _ = slot.ensure_decoded()?;
                        if self.decoded_object_map().contains_key(&id) {
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn ensure_calculation_engine_decoded(&mut self) -> Result<(), ModelError> {
        let keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| k.starts_with("Index/CalculationEngine"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                let _ = slot.ensure_decoded()?;
            }
        }
        Ok(())
    }

    fn refresh_object_index_cache(&self) {
        let total_decoded_objs: usize = self
            .package
            .iwa_components
            .values()
            .map(|slot| match slot {
                ComponentSlot::Decoded { objects, .. } => objects.len(),
                ComponentSlot::Clean(_) => 0,
            })
            .sum();
        if let Ok(guard) = self.object_index_cache.read() {
            if guard.0 == self.meta_generation && guard.1 == total_decoded_objs {
                return;
            }
        }
        let mut loc_map = BTreeMap::new();
        for (comp_key, slot) in &self.package.iwa_components {
            if let ComponentSlot::Decoded { objects, .. } = slot {
                for (idx, o) in objects.iter().enumerate() {
                    loc_map.insert(o.id, (comp_key.clone(), idx));
                }
            }
        }
        if let Ok(mut wguard) = self.object_index_cache.write() {
            *wguard = (self.meta_generation, total_decoded_objs, loc_map);
        }
    }

    pub fn find_decoded_object(&self, id: ObjectId) -> Option<&ArchiveObject> {
        self.refresh_object_index_cache();
        if let Ok(guard) = self.object_index_cache.read() {
            if let Some((comp_key, idx)) = guard.2.get(&id) {
                if let Some(ComponentSlot::Decoded { objects, .. }) =
                    self.package.iwa_components.get(comp_key)
                {
                    if let Some(obj) = objects.get(*idx) {
                        if obj.id == id {
                            return Some(obj);
                        }
                    }
                }
            }
        }
        None
    }

    fn decoded_object_map(&self) -> BTreeMap<ObjectId, &ArchiveObject> {
        self.refresh_object_index_cache();
        let mut map = BTreeMap::new();
        if let Ok(guard) = self.object_index_cache.read() {
            for (&oid, (comp_key, idx)) in &guard.2 {
                if let Some(ComponentSlot::Decoded { objects, .. }) =
                    self.package.iwa_components.get(comp_key)
                {
                    if let Some(obj) = objects.get(*idx) {
                        map.insert(oid, obj);
                    }
                }
            }
            if !map.is_empty() {
                return map;
            }
        }
        for slot in self.package.iwa_components.values() {
            if let ComponentSlot::Decoded { objects, .. } = slot {
                for o in objects {
                    map.insert(o.id, o);
                }
            }
        }
        map
    }

    pub fn page_setup(&mut self) -> Result<PageSetup, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        let def = PageSetup::default();

        let read_storage_str = |oid: ObjectId| -> String {
            doc_objs
                .iter()
                .find(|o| o.id == oid && o.primary_type() == Some(MSG_STORAGE))
                .and_then(|o| o.primary_message())
                .map(|m| {
                    let mut s = String::new();
                    for ch in m.get_all_bytes(3) {
                        if let Ok(part) = std::str::from_utf8(ch) {
                            s.push_str(part);
                        }
                    }
                    s
                })
                .unwrap_or_default()
        };

        let mut header_text = String::new();
        let mut footer_text = String::new();

        let mut frag_ids = Vec::new();
        for sec_obj in doc_objs
            .iter()
            .filter(|o| o.primary_type() == Some(MSG_SECTION))
        {
            if let Some(sm) = sec_obj.primary_message() {
                for tag in [25u32, 23, 24] {
                    if let Some(fid) = sm.get_bytes(tag).and_then(|b| decode_reference(b).ok()) {
                        if !frag_ids.contains(&fid) {
                            frag_ids.push(fid);
                        }
                    }
                }
            }
        }
        if frag_ids.is_empty() {
            for o in doc_objs
                .iter()
                .filter(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
            {
                frag_ids.push(o.id);
            }
        }

        let join_triad_refs = |refs: Vec<&[u8]>| -> String {
            let mut parts: Vec<String> = Vec::new();
            for rb in refs {
                if let Ok(sid) = decode_reference(rb) {
                    parts.push(read_storage_str(sid));
                }
            }
            while parts.last().map(|s| s.is_empty()).unwrap_or(false) {
                parts.pop();
            }
            if parts.is_empty() {
                String::new()
            } else if parts.len() == 1 {
                parts.remove(0)
            } else {
                parts.join("\t")
            }
        };

        for fid in &frag_ids {
            if let Some(f_obj) = doc_objs
                .iter()
                .find(|o| o.id == *fid && o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
            {
                if let Some(fm) = f_obj.primary_message() {
                    if header_text.is_empty() {
                        let h = join_triad_refs(fm.get_all_bytes(1));
                        if !h.is_empty() {
                            header_text = h;
                        }
                    }
                    if footer_text.is_empty() {
                        let f = join_triad_refs(fm.get_all_bytes(2));
                        if !f.is_empty() {
                            footer_text = f;
                        }
                    }
                }
            }
        }

        if header_text.is_empty() {
            if let Some(hdr_id) = msg.get_bytes(80).and_then(|b| decode_reference(b).ok()) {
                header_text = read_storage_str(hdr_id);
            }
        }
        if footer_text.is_empty() {
            if let Some(ftr_id) = msg.get_bytes(81).and_then(|b| decode_reference(b).ok()) {
                footer_text = read_storage_str(ftr_id);
            }
        }

        Ok(PageSetup {
            page_width_pt: msg.get_f32(30).unwrap_or(def.page_width_pt),
            page_height_pt: msg.get_f32(31).unwrap_or(def.page_height_pt),
            left_margin_pt: msg.get_f32(32).unwrap_or(def.left_margin_pt),
            right_margin_pt: msg.get_f32(33).unwrap_or(def.right_margin_pt),
            top_margin_pt: msg.get_f32(34).unwrap_or(def.top_margin_pt),
            bottom_margin_pt: msg.get_f32(35).unwrap_or(def.bottom_margin_pt),
            header_margin_pt: msg.get_f32(36).unwrap_or(def.header_margin_pt),
            footer_margin_pt: msg.get_f32(37).unwrap_or(def.footer_margin_pt),
            paper_id: msg.get_str(44)?.unwrap_or(&def.paper_id).to_string(),
            header_text,
            footer_text,
        })
    }

    pub fn set_header_footer(&mut self, header: &str, footer: &str) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let split_triad = |s: &str| -> [String; 3] {
            let mut it = s.splitn(3, '\t');
            [
                it.next().unwrap_or("").to_string(),
                it.next().unwrap_or("").to_string(),
                it.next().unwrap_or("").to_string(),
            ]
        };
        let h_parts = split_triad(header);
        let f_parts = split_triad(footer);

        let needs_new_frag = {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            !doc_objs
                .iter()
                .any(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
        };

        if needs_new_frag {
            let frag_id = self.allocate_object_id()?;
            let h_ids = [
                self.allocate_object_id()?,
                self.allocate_object_id()?,
                self.allocate_object_id()?,
            ];
            let f_ids = [
                self.allocate_object_id()?,
                self.allocate_object_id()?,
                self.allocate_object_id()?,
            ];
            let ss_id = self.stylesheet_id;
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .decode_mut()?;
            for sec_obj in doc_objs
                .iter_mut()
                .filter(|o| o.primary_type() == Some(MSG_SECTION))
            {
                if let Some(sm) = sec_obj.primary_message_mut() {
                    let r = encode_reference(frag_id);
                    sm.set_bytes(23, r.clone());
                    sm.set_bytes(24, r.clone());
                    sm.set_bytes(25, r);
                }
            }
            for i in 0..3 {
                let mut hm = RawMessage::default();
                hm.set_varint(1, 3);
                hm.set_bytes(2, encode_reference(ss_id));
                hm.set_str(3, &h_parts[i]);
                doc_objs.push(ArchiveObject::new_single(
                    h_ids[i],
                    MSG_STORAGE,
                    vec![1, 0, 5],
                    hm,
                ));

                let mut fm = RawMessage::default();
                fm.set_varint(1, 3);
                fm.set_bytes(2, encode_reference(ss_id));
                fm.set_str(3, &f_parts[i]);
                doc_objs.push(ArchiveObject::new_single(
                    f_ids[i],
                    MSG_STORAGE,
                    vec![1, 0, 5],
                    fm,
                ));
            }
            let mut frag_m = RawMessage::default();
            frag_m
                .replace_repeated_bytes(1, h_ids.iter().map(|&id| encode_reference(id)).collect());
            frag_m
                .replace_repeated_bytes(2, f_ids.iter().map(|&id| encode_reference(id)).collect());
            let mut frag_obj = ArchiveObject::new_single(
                frag_id,
                MSG_HEADER_FOOTER_FRAGMENT,
                vec![1, 0, 5],
                frag_m,
            );
            frag_obj.set_object_references(vec![
                h_ids[0], h_ids[1], h_ids[2], f_ids[0], f_ids[1], f_ids[2],
            ]);
            doc_objs.push(frag_obj);
            return Ok(());
        }

        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;

        let mut hdr_targets: Vec<(ObjectId, String)> = Vec::new();
        let mut ftr_targets: Vec<(ObjectId, String)> = Vec::new();
        for f_obj in doc_objs
            .iter()
            .filter(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
        {
            if let Some(fm) = f_obj.primary_message() {
                for (idx, rb) in fm.get_all_bytes(1).into_iter().take(3).enumerate() {
                    if let Ok(sid) = decode_reference(rb) {
                        hdr_targets.push((sid, h_parts[idx].clone()));
                    }
                }
                for (idx, rb) in fm.get_all_bytes(2).into_iter().take(3).enumerate() {
                    if let Ok(sid) = decode_reference(rb) {
                        ftr_targets.push((sid, f_parts[idx].clone()));
                    }
                }
            }
        }
        let legacy_hdr_id = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .and_then(|r| r.primary_message())
            .and_then(|m| m.get_bytes(80))
            .and_then(|b| decode_reference(b).ok());
        let legacy_ftr_id = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .and_then(|r| r.primary_message())
            .and_then(|m| m.get_bytes(81))
            .and_then(|b| decode_reference(b).ok());

        for o in doc_objs.iter_mut() {
            if let Some((_, val)) = hdr_targets.iter().find(|(tid, _)| *tid == o.id) {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, val);
                }
            } else if Some(o.id) == legacy_hdr_id {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, header);
                }
            }
            if let Some((_, val)) = ftr_targets.iter().find(|(tid, _)| *tid == o.id) {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, val);
                }
            } else if Some(o.id) == legacy_ftr_id {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, footer);
                }
            }
        }
        Ok(())
    }

    pub fn read_body_snapshot(&self) -> Result<BodyStorageSnapshot, ModelError> {
        let doc_slot = self
            .package
            .iwa_components
            .get("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?;
        let owned_objs;
        let objs: &[ArchiveObject] = match doc_slot {
            ComponentSlot::Clean(raw) => {
                owned_objs = pgx2_wire::decode_iwa_objects(raw)?;
                &owned_objs
            }
            ComponentSlot::Decoded { objects, .. } => objects.as_slice(),
        };
        let storage = objs
            .iter()
            .find(|o| o.id == self.body_storage_id && o.primary_type() == Some(MSG_STORAGE))
            .ok_or(ModelError::MissingBodyStorage)?;
        let msg = storage
            .primary_message()
            .ok_or(ModelError::MissingBodyStorage)?;

        let mut text = String::new();
        for chunk in msg.get_all_bytes(3) {
            let s = std::str::from_utf8(chunk).map_err(|_| WireError::InvalidUtf8)?;
            text.push_str(s);
        }
        let utf16_len = text.encode_utf16().count() as u32;

        let decode_opt = |f: u32| -> Result<Vec<StyleRun>, WireError> {
            match msg.get_bytes(f) {
                Some(b) => decode_object_attribute_table(b),
                None => Ok(Vec::new()),
            }
        };

        let para_runs = decode_opt(5)?;
        let para_data = match msg.get_bytes(6) {
            Some(b) => decode_para_data_table(b)?,
            None => Vec::new(),
        };
        let list_runs = decode_opt(7)?;
        let char_runs = decode_opt(8)?;
        let attachment_runs = decode_opt(9)?;
        let smartfield_runs = decode_opt(11)?;
        let column_runs = decode_opt(12)?;
        let para_starts = match msg.get_bytes(14) {
            Some(b) => decode_para_data_table(b)?,
            None => Vec::new(),
        };
        let footnote_runs = decode_opt(16)?;
        let section_runs = decode_opt(17)?;
        let insertion_runs = decode_opt(21)?;
        let deletion_runs = decode_opt(22)?;
        let comment_runs = decode_opt(23)?;

        for r in para_runs
            .iter()
            .chain(char_runs.iter())
            .chain(list_runs.iter())
            .chain(attachment_runs.iter())
            .chain(smartfield_runs.iter())
            .chain(column_runs.iter())
            .chain(footnote_runs.iter())
            .chain(section_runs.iter())
            .chain(insertion_runs.iter())
            .chain(deletion_runs.iter())
            .chain(comment_runs.iter())
        {
            if r.utf16_index > utf16_len && utf16_len > 0 {
                return Err(ModelError::InvalidUtf16RunBounds {
                    run_index: r.utf16_index,
                    utf16_len,
                });
            }
        }

        Ok(BodyStorageSnapshot {
            text,
            para_runs,
            char_runs,
            list_runs,
            attachment_runs,
            smartfield_runs,
            column_runs,
            footnote_runs,
            section_runs,
            insertion_runs,
            deletion_runs,
            comment_runs,
            para_data,
            para_starts,
        })
    }

    pub fn write_body_snapshot(&mut self, snap: &BodyStorageSnapshot) -> Result<(), ModelError> {
        let utf16_len = snap.text.encode_utf16().count() as u32;
        for r in snap
            .para_runs
            .iter()
            .chain(snap.char_runs.iter())
            .chain(snap.list_runs.iter())
            .chain(snap.attachment_runs.iter())
            .chain(snap.smartfield_runs.iter())
            .chain(snap.column_runs.iter())
            .chain(snap.footnote_runs.iter())
            .chain(snap.section_runs.iter())
            .chain(snap.insertion_runs.iter())
            .chain(snap.deletion_runs.iter())
            .chain(snap.comment_runs.iter())
        {
            if r.utf16_index > utf16_len && utf16_len > 0 {
                return Err(ModelError::InvalidUtf16RunBounds {
                    run_index: r.utf16_index,
                    utf16_len,
                });
            }
        }
        let body_id = self.body_storage_id;
        let objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let storage = objs
            .iter_mut()
            .find(|o| o.id == body_id)
            .ok_or(ModelError::MissingBodyStorage)?;
        let msg = storage
            .primary_message_mut()
            .ok_or(ModelError::MissingBodyStorage)?;

        if snap.text.is_empty() {
            msg.remove_field(3);
        } else {
            msg.set_str(3, &snap.text);
        }
        msg.set_bytes(5, encode_object_attribute_table(&snap.para_runs));

        let set_or_clear_runs = |m: &mut RawMessage, field: u32, runs: &[StyleRun]| {
            if runs.is_empty() {
                m.remove_field(field);
            } else {
                m.set_bytes(field, encode_object_attribute_table(runs));
            }
        };
        set_or_clear_runs(msg, 7, &snap.list_runs);
        set_or_clear_runs(msg, 8, &snap.char_runs);
        set_or_clear_runs(msg, 9, &snap.attachment_runs);
        set_or_clear_runs(msg, 11, &snap.smartfield_runs);
        set_or_clear_runs(msg, 12, &snap.column_runs);
        set_or_clear_runs(msg, 16, &snap.footnote_runs);
        set_or_clear_runs(msg, 17, &snap.section_runs);
        set_or_clear_runs(msg, 21, &snap.insertion_runs);
        set_or_clear_runs(msg, 22, &snap.deletion_runs);
        set_or_clear_runs(msg, 23, &snap.comment_runs);

        if snap.para_data.is_empty() {
            msg.remove_field(6);
        } else {
            msg.set_bytes(6, encode_para_data_table(&snap.para_data));
        }
        if snap.para_starts.is_empty() {
            msg.remove_field(14);
        } else {
            msg.set_bytes(14, encode_para_data_table(&snap.para_starts));
        }
        Ok(())
    }

    pub fn body_text_and_runs(&self) -> Result<(String, Vec<StyleRun>, Vec<StyleRun>), ModelError> {
        let snap = self.read_body_snapshot()?;
        Ok((snap.text, snap.para_runs, snap.char_runs))
    }

    pub fn write_body_text_and_runs(
        &mut self,
        new_text: &str,
        para_runs: &[StyleRun],
        char_runs: &[StyleRun],
    ) -> Result<(), ModelError> {
        let mut snap = self.read_body_snapshot()?;
        snap.text = new_text.to_string();
        snap.para_runs = para_runs.to_vec();
        snap.char_runs = char_runs.to_vec();
        self.write_body_snapshot(&snap)
    }

    pub fn allocate_object_id(&mut self) -> Result<ObjectId, ModelError> {
        let meta_objs = self
            .package
            .iwa_components
            .get_mut("Index/Metadata.iwa")
            .ok_or(ModelError::MissingPackageMetadata)?
            .decode_mut()?;
        let meta = meta_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
            .ok_or(ModelError::MissingPackageMetadata)?;
        let msg = meta
            .primary_message_mut()
            .ok_or(ModelError::MissingPackageMetadata)?;
        let next = msg.get_varint(1).unwrap_or(1000) + 1;
        msg.set_varint(1, next);
        Ok(ObjectId(next))
    }

    pub fn register_media_asset(
        &mut self,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<u64, ModelError> {
        let digest_64 = fnv1a_64(&bytes);
        let mut digest20 = [0u8; 20];
        digest20[..8].copy_from_slice(&digest_64.to_le_bytes());
        digest20[8..16].copy_from_slice(&(bytes.len() as u64).to_le_bytes());

        let data_id = self.allocate_object_id()?.0;
        self.package
            .raw_assets
            .insert(format!("Data/{}", file_name), bytes);

        let meta_objs = self
            .package
            .iwa_components
            .get_mut("Index/Metadata.iwa")
            .ok_or(ModelError::MissingPackageMetadata)?
            .decode_mut()?;
        let meta = meta_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
            .ok_or(ModelError::MissingPackageMetadata)?;
        let msg = meta
            .primary_message_mut()
            .ok_or(ModelError::MissingPackageMetadata)?;

        let mut datas: Vec<Vec<u8>> = msg
            .get_all_bytes(4)
            .into_iter()
            .map(|b| b.to_vec())
            .collect();
        let mut info = RawMessage::default();
        info.set_varint(1, data_id);
        info.set_bytes(2, digest20.to_vec());
        info.set_str(3, file_name);
        datas.push(info.encode());
        msg.replace_repeated_bytes(4, datas);

        Ok(data_id)
    }

    pub fn media_data_names(&mut self) -> Result<BTreeMap<u64, String>, ModelError> {
        let mut map = BTreeMap::new();
        let meta_slot = match self.package.iwa_components.get_mut("Index/Metadata.iwa") {
            Some(s) => s,
            None => return Ok(map),
        };
        for obj in meta_slot.ensure_decoded()? {
            if obj.primary_type() == Some(MSG_PACKAGE_METADATA) {
                if let Some(msg) = obj.primary_message() {
                    for db in msg.get_all_bytes(4) {
                        let d = RawMessage::decode(db)?;
                        let id = d.get_varint(1).unwrap_or(0);
                        let preferred = d.get_str(4)?.unwrap_or("");
                        let fallback = d.get_str(3)?.unwrap_or("");
                        let name = if !preferred.is_empty() {
                            preferred.to_string()
                        } else {
                            fallback.to_string()
                        };
                        map.insert(id, name);
                    }
                }
            }
        }
        Ok(map)
    }

    pub fn upsert_document_objects(
        &mut self,
        new_objs: Vec<ArchiveObject>,
    ) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        for obj in new_objs {
            if let Some(pos) = doc_objs.iter().position(|x| x.id == obj.id) {
                doc_objs[pos] = obj;
            } else {
                doc_objs.push(obj);
            }
        }
        Ok(())
    }

    pub fn upsert_stylesheet_style(&mut self, style_obj: ArchiveObject) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = style_obj.id;
        let ss_id = self.stylesheet_id;
        let ss_objs = self
            .package
            .iwa_components
            .get_mut("Index/DocumentStylesheet.iwa")
            .ok_or(ModelError::MissingStylesheet)?
            .decode_mut()?;
        if let Some(ss_root) = ss_objs.iter_mut().find(|o| o.id == ss_id) {
            if let Some(msg) = ss_root.primary_message_mut() {
                let mut refs: Vec<Vec<u8>> = msg
                    .get_all_bytes(1)
                    .into_iter()
                    .map(|b| b.to_vec())
                    .collect();
                let encoded_ref = encode_reference(sid);
                if !refs.iter().any(|r| r == &encoded_ref) {
                    refs.push(encoded_ref);
                    msg.replace_repeated_bytes(1, refs);
                }
            }
        }
        if let Some(pos) = ss_objs.iter().position(|o| o.id == sid) {
            ss_objs[pos] = style_obj;
        } else {
            ss_objs.push(style_obj);
        }
        Ok(())
    }

    pub fn tables(&mut self) -> Result<Vec<PagesTable>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        self.ensure_calculation_engine_decoded()?;

        let mut floating_candidates: Vec<(u32, ObjectId)> = Vec::new();
        {
            let initial_map = self.decoded_object_map();
            let fd_id = initial_map
                .values()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                .and_then(|root| root.primary_message())
                .and_then(|rm| rm.get_bytes(3))
                .and_then(|b| decode_reference(b).ok());
            if let Some(fid) = fd_id {
                if let Some(fd_obj) = initial_map.get(&fid) {
                    if fd_obj.primary_type() == Some(MSG_FLOATING_DRAWABLES) {
                        if let Some(fd_msg) = fd_obj.primary_message() {
                            for grp_b in fd_msg.get_all_bytes(1) {
                                if let Ok(grp) = RawMessage::decode(grp_b) {
                                    let page_index = grp.get_varint(1).unwrap_or(0) as u32;
                                    for tag in [3u32, 2u32, 4u32] {
                                        for ref_b in grp.get_all_bytes(tag) {
                                            let mut added = false;
                                            if let Ok(sid) = decode_reference(ref_b) {
                                                if sid.0 > 0 {
                                                    floating_candidates.push((page_index, sid));
                                                    added = true;
                                                }
                                            }
                                            if !added {
                                                if let Ok(sub) = RawMessage::decode(ref_b) {
                                                    for sub_tag in [1u32, 2u32] {
                                                        for sb in sub.get_all_bytes(sub_tag) {
                                                            if let Ok(sid) = decode_reference(sb) {
                                                                if sid.0 > 0 {
                                                                    floating_candidates
                                                                        .push((page_index, sid));
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        for &(_, cand_id) in &floating_candidates {
            let _ = self.ensure_component_for_object(cand_id);
        }

        let has_inline_attachments = snap.attachment_runs.iter().any(|r| r.style_id.is_some());
        if !has_inline_attachments && floating_candidates.is_empty() {
            return Ok(Vec::new());
        }

        let collect_table_deps = |info: &ArchiveObject,
                                  obj_map: &BTreeMap<ObjectId, &ArchiveObject>,
                                  deps: &mut Vec<ObjectId>| {
            if info.primary_type() != Some(MSG_TABLE_INFO) {
                return;
            }
            if let Some(mid) = info
                .primary_message()
                .and_then(|m| m.get_bytes(2))
                .and_then(|b| decode_reference(b).ok())
            {
                deps.push(mid);
                if let Some(mobj) = obj_map.get(&mid) {
                    if let Some(ds_b) = mobj.primary_message().and_then(|m| m.get_bytes(4)) {
                        if let Ok(ds) = RawMessage::decode(ds_b) {
                            for dtag in [1u32, 2, 4, 5, 6, 11, 12, 16] {
                                if let Some(fb) = ds.get_bytes(dtag) {
                                    if let Ok(did) = decode_reference(fb) {
                                        deps.push(did);
                                    }
                                    if let Ok(sub) = RawMessage::decode(fb) {
                                        for rb in sub.get_all_bytes(2) {
                                            if let Ok(bid) = decode_reference(rb) {
                                                deps.push(bid);
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(rt_id) =
                                ds.get_bytes(17).and_then(|b| decode_reference(b).ok())
                            {
                                deps.push(rt_id);
                            }
                            if let Some(ts_b) = ds.get_bytes(3) {
                                if let Ok(ts) = RawMessage::decode(ts_b) {
                                    for te_b in ts.get_all_bytes(1) {
                                        if let Ok(te) = RawMessage::decode(te_b) {
                                            if let Some(tid) = te
                                                .get_bytes(2)
                                                .and_then(|b| decode_reference(b).ok())
                                            {
                                                deps.push(tid);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };

        let mut dependency_ids = Vec::new();
        {
            let initial_map = self.decoded_object_map();
            for run in &snap.attachment_runs {
                if let Some(att_id) = run.style_id {
                    if let Some(att) = initial_map.get(&att_id) {
                        if let Some(info_id) = att
                            .primary_message()
                            .and_then(|m| m.get_bytes(1))
                            .and_then(|b| decode_reference(b).ok())
                        {
                            if let Some(info) = initial_map.get(&info_id) {
                                collect_table_deps(info, &initial_map, &mut dependency_ids);
                            }
                        }
                    }
                }
            }
            for &(_, cand_id) in &floating_candidates {
                if let Some(info) = initial_map.get(&cand_id) {
                    collect_table_deps(info, &initial_map, &mut dependency_ids);
                }
            }
        }

        for dep in dependency_ids {
            let _ = self.ensure_component_for_object(dep);
        }

        let map = self.decoded_object_map();
        let mut out = Vec::new();
        let mut seen_info_ids = std::collections::BTreeSet::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                if let Some(tbl) = decode_table_from_objects(att_id, run.utf16_index, &map)? {
                    if seen_info_ids.insert(tbl.table_info_id) {
                        out.push(tbl);
                    }
                }
            }
        }
        for &(page_index, cand_id) in &floating_candidates {
            if seen_info_ids.contains(&cand_id) {
                continue;
            }
            if let Some(tbl) =
                decode_table_from_info_object(cand_id, cand_id, 0, Some(page_index), &map)?
            {
                if seen_info_ids.insert(tbl.table_info_id) {
                    out.push(tbl);
                }
            }
        }
        Ok(out)
    }

    pub fn register_floating_table(
        &mut self,
        table: &PagesTable,
        page_index: u32,
    ) -> Result<(), ModelError> {
        let mut copy = table.clone();
        if copy.ext.floating_pos_pt.is_none() {
            copy.ext.floating_pos_pt = Some((page_index, 72.0, 72.0));
        }
        let required_tiles = (copy.rows as usize).div_ceil(pgx2_table::BNC_TILE_MAX_ROWS);
        if required_tiles > 1 {
            while copy.ext.extra_tile_ids.len() < required_tiles - 1 {
                let extra_id = self.allocate_object_id()?;
                copy.ext.extra_tile_ids.push(extra_id);
            }
        }
        let objs = encode_table_archive_objects(&copy);
        self.upsert_document_objects(objs)?;

        let mut existing_fd_id = None;
        let mut by_page: BTreeMap<u32, Vec<ObjectId>> = BTreeMap::new();
        {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            if let Some(root) = doc_objs
                .iter()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            {
                if let Some(rm) = root.primary_message() {
                    existing_fd_id = rm.get_bytes(3).and_then(|b| decode_reference(b).ok());
                }
            }
            if let Some(fid) = existing_fd_id {
                if let Some(fd_obj) = doc_objs.iter().find(|o| o.id == fid) {
                    if let Some(fd_m) = fd_obj.primary_message() {
                        for gb in fd_m.get_all_bytes(1) {
                            let gm = RawMessage::decode(gb)?;
                            let pidx = gm.get_varint(1).unwrap_or(0) as u32;
                            let entry = by_page.entry(pidx).or_default();
                            for rb in gm.get_all_bytes(2) {
                                if let Ok(rid) = decode_reference(rb) {
                                    if !entry.contains(&rid) {
                                        entry.push(rid);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let fd_id = match existing_fd_id {
            Some(id) => id,
            None => {
                let alloc = self.allocate_object_id()?;
                let doc_objs = self
                    .package
                    .iwa_components
                    .get_mut("Index/Document.iwa")
                    .ok_or(ModelError::NotPagesDocument)?
                    .decode_mut()?;
                if let Some(root) = doc_objs
                    .iter_mut()
                    .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                {
                    if let Some(rm) = root.primary_message_mut() {
                        rm.set_bytes(3, encode_reference(alloc));
                    }
                }
                alloc
            }
        };
        let list = by_page.entry(page_index).or_default();
        if !list.contains(&copy.table_info_id) {
            list.push(copy.table_info_id);
        }
        let fd_obj = build_floating_drawables_archive(fd_id, &by_page);
        self.upsert_document_objects(vec![fd_obj])
    }

    pub fn table_sheet_models(
        &mut self,
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<Vec<pgx2_table::TableSheetModel>, ModelError> {
        let tables = self.tables()?;
        let mut out = Vec::with_capacity(tables.len());
        for t in &tables {
            out.push(t.to_sheet_model(budget)?);
        }
        Ok(out)
    }

    pub fn upsert_table(&mut self, table: &PagesTable) -> Result<(), ModelError> {
        let mut copy = table.clone();
        let required_tiles = (copy.rows as usize).div_ceil(pgx2_table::BNC_TILE_MAX_ROWS);
        if required_tiles > 1 {
            while copy.ext.extra_tile_ids.len() < required_tiles - 1 {
                let extra_id = self.allocate_object_id()?;
                copy.ext.extra_tile_ids.push(extra_id);
            }
        }
        let objs = encode_table_archive_objects(&copy);
        self.upsert_document_objects(objs)?;
        let mut snap = self.read_body_snapshot()?;
        let exists = snap
            .attachment_runs
            .iter()
            .any(|r| r.style_id == Some(copy.attachment_id));
        if !exists {
            let total_u16 = snap.text.encode_utf16().count() as u32;
            let anchor = copy.anchor_utf16.min(total_u16);
            snap.attachment_runs.push(StyleRun {
                utf16_index: anchor,
                style_id: Some(copy.attachment_id),
            });
            snap.attachment_runs.sort_by_key(|r| r.utf16_index);
            self.write_body_snapshot(&snap)?;
        }
        Ok(())
    }

    pub fn evaluate_all_tables(
        &mut self,
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<(Vec<PagesTable>, pgx2_calc::RecalcStats), ModelError> {
        let mut tables = self.tables()?;
        if tables.is_empty() {
            return Ok((tables, pgx2_calc::RecalcStats::default()));
        }
        let mut sheet_models = Vec::with_capacity(tables.len());
        for t in &tables {
            sheet_models.push(t.to_sheet_model(budget)?);
        }
        let stats = pgx2_table::evaluate_tables_with_calc_dag(&mut sheet_models, budget)?;
        for (tbl, sh) in tables.iter_mut().zip(&sheet_models) {
            tbl.sync_from_sheet_model(sh);
            self.upsert_table(tbl)?;
        }
        Ok((tables, stats))
    }

    pub fn charts(&mut self) -> Result<Vec<PagesChart>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut att_anchors = BTreeMap::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                att_anchors.insert(att_id, run.utf16_index);
            }
        }
        let map = self.decoded_object_map();
        decode_all_charts(&att_anchors, &map)
    }

    pub fn upsert_chart(&mut self, chart: &PagesChart) -> Result<(), ModelError> {
        let objs = encode_chart_archive_objects(chart);
        self.upsert_document_objects(objs)
    }

    pub fn evaluate_all_charts(
        &mut self,
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<(Vec<PagesChart>, pgx2_calc::RecalcStats), ModelError> {
        let (tables, stats) = self.evaluate_all_tables(budget)?;
        let mut charts = self.charts()?;
        if charts.is_empty() {
            return Ok((charts, stats));
        }
        let mut sheets = Vec::with_capacity(tables.len());
        for tbl in &tables {
            sheets.push(tbl.to_sheet_model(budget)?);
        }
        for ch in &mut charts {
            if ch.spec.has_table_bindings() {
                ch.spec.bind_from_table_sheets(&sheets, budget)?;
                self.upsert_chart(ch)?;
            }
        }
        Ok((charts, stats))
    }

    pub fn equations(&mut self) -> Result<Vec<PagesEquation>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut att_anchors = BTreeMap::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                att_anchors.insert(att_id, run.utf16_index);
            }
        }
        let map = self.decoded_object_map();
        decode_all_equations(&att_anchors, &map)
    }

    pub fn upsert_equation(&mut self, eq: &PagesEquation) -> Result<(), ModelError> {
        let objs = encode_equation_archive_objects(eq);
        self.upsert_document_objects(objs)
    }

    pub fn inline_images(&mut self) -> Result<Vec<InlineImage>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let data_names = self.media_data_names()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = Vec::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                if let Some(img) = decode_inline_image(att_id, run.utf16_index, &map, &data_names)?
                {
                    out.push(img);
                }
            }
        }
        Ok(out)
    }

    pub fn footnotes(&mut self) -> Result<Vec<FootnoteEntry>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = Vec::new();
        let mut num = 1u32;
        for run in &snap.footnote_runs {
            if let Some(att_id) = run.style_id {
                if let Some(att) = map.get(&att_id) {
                    if att.primary_type() == Some(MSG_FOOTNOTE_ATTACHMENT) {
                        let st_id_opt = att.primary_message().and_then(|m| {
                            m.get_bytes(2)
                                .filter(|b| !b.is_empty())
                                .and_then(|b| decode_reference(b).ok())
                                .or_else(|| {
                                    m.get_bytes(1)
                                        .filter(|b| !b.is_empty())
                                        .and_then(|b| decode_reference(b).ok())
                                })
                        });
                        if let Some(st_id) = st_id_opt {
                            if let Some(st_obj) = map.get(&st_id) {
                                let raw_text = st_obj
                                    .primary_message()
                                    .and_then(|m| m.get_str(3).ok().flatten())
                                    .unwrap_or("")
                                    .to_string();
                                let clean = strip_leading_footnote_mark(&raw_text);
                                out.push(FootnoteEntry {
                                    attachment_id: att_id,
                                    storage_id: st_id,
                                    anchor_utf16: run.utf16_index,
                                    number: num,
                                    text: clean,
                                    raw_text,
                                });
                                num += 1;
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn update_footnote_text(
        &mut self,
        footnote_number: u32,
        new_text: &str,
    ) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let fns = self.footnotes()?;
        let entry = fns
            .iter()
            .find(|f| f.number == footnote_number)
            .ok_or(ModelError::MissingFootnoteStorage(footnote_number))?;
        let preserve_mark = entry.raw_text.starts_with('\u{FFFC}');
        let storage_id = entry.storage_id;

        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let st = doc_objs
            .iter_mut()
            .find(|o| o.id == storage_id && o.primary_type() == Some(MSG_STORAGE))
            .ok_or(ModelError::MissingFootnoteStorage(footnote_number))?;
        let msg = st
            .primary_message_mut()
            .ok_or(ModelError::MissingFootnoteStorage(footnote_number))?;
        let updated = if preserve_mark && !new_text.starts_with('\u{FFFC}') {
            format!("\u{FFFC} {}", new_text)
        } else {
            new_text.to_string()
        };
        msg.set_str(3, &updated);
        Ok(())
    }

    pub fn hyperlinks(&mut self) -> Result<Vec<HyperlinkSpan>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let total_u16 = snap.text.encode_utf16().count() as u32;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = Vec::new();
        for (i, run) in snap.smartfield_runs.iter().enumerate() {
            if let Some(fid) = run.style_id {
                if let Some(fobj) = map.get(&fid) {
                    if fobj.primary_type() == Some(MSG_HYPERLINK_FIELD) {
                        if let Some(m) = fobj.primary_message() {
                            let url = m.get_str(2)?.unwrap_or("").to_string();
                            let next_run_end = snap
                                .smartfield_runs
                                .get(i + 1)
                                .filter(|nr| {
                                    nr.style_id.is_none() && nr.utf16_index > run.utf16_index
                                })
                                .map(|nr| nr.utf16_index);
                            let utf16_end = match next_run_end {
                                Some(end) => end,
                                None => {
                                    let len = m.get_varint(3).unwrap_or(1) as u32;
                                    (run.utf16_index + len).min(total_u16)
                                }
                            };
                            out.push(HyperlinkSpan {
                                attachment_id: fid,
                                utf16_start: run.utf16_index,
                                utf16_end,
                                url,
                            });
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn comments(&mut self) -> Result<Vec<CommentSpan>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let fns = self.footnotes()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let author_keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| k.starts_with("Index/AnnotationAuthorStorage"))
            .cloned()
            .collect();
        for ak in author_keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&ak) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let map = self.decoded_object_map();
        let mut out =
            decode_comments_for_runs(&snap.comment_runs, &snap.text, CommentScope::Body, &map)?;
        if let Some(body_obj) = map.get(&self.body_storage_id) {
            if let Some(bmsg) = body_obj.primary_message() {
                if let Some(att_b) = bmsg.get_bytes(25) {
                    if let Ok(tbl25) = RawMessage::decode(att_b) {
                        for eb in tbl25.get_all_bytes(1) {
                            if let Ok(ent) = RawMessage::decode(eb) {
                                let hid =
                                    match ent.get_bytes(2).and_then(|rb| decode_reference(rb).ok())
                                    {
                                        Some(id) => id,
                                        None => continue,
                                    };
                                if out.iter().any(|c| c.highlight_id == hid) {
                                    continue;
                                }
                                let (st, ln) = ent
                                    .get_bytes(1)
                                    .and_then(|rb| RawMessage::decode(rb).ok())
                                    .map(|rm| {
                                        (
                                            rm.get_varint(1).unwrap_or(0) as u32,
                                            rm.get_varint(2).unwrap_or(0) as u32,
                                        )
                                    })
                                    .unwrap_or_else(|| (ent.get_varint(1).unwrap_or(0) as u32, 0));
                                let pair = [
                                    StyleRun {
                                        utf16_index: st,
                                        style_id: Some(hid),
                                    },
                                    StyleRun {
                                        utf16_index: st + ln,
                                        style_id: None,
                                    },
                                ];
                                let mut extra = decode_comments_for_runs(
                                    &pair,
                                    &snap.text,
                                    CommentScope::Body,
                                    &map,
                                )?;
                                out.append(&mut extra);
                            }
                        }
                    }
                }
            }
        }

        for fn_ent in &fns {
            if let Some(st_obj) = map.get(&fn_ent.storage_id) {
                if let Some(st_msg) = st_obj.primary_message() {
                    if let Some(cb) = st_msg.get_bytes(23) {
                        let fn_runs = decode_object_attribute_table(cb)?;
                        let mut fn_comments = decode_comments_for_runs(
                            &fn_runs,
                            &fn_ent.raw_text,
                            CommentScope::Footnote {
                                footnote_number: fn_ent.number,
                            },
                            &map,
                        )?;
                        out.append(&mut fn_comments);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn tracked_changes(&mut self) -> Result<Vec<TrackedChangeSpan>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = decode_tracked_changes(
            &snap.insertion_runs,
            &snap.text,
            TrackedChangeKind::Insertion,
            &map,
        );
        out.extend(decode_tracked_changes(
            &snap.deletion_runs,
            &snap.text,
            TrackedChangeKind::Deletion,
            &map,
        ));
        out.sort_by_key(|c| c.utf16_start);
        Ok(out)
    }

    pub fn character_styles(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, CharacterStyleSummary>, ModelError> {
        let mut out = BTreeMap::new();
        for comp in ["Index/DocumentStylesheet.iwa", "Index/Document.iwa"] {
            if let Some(slot) = self.package.iwa_components.get_mut(comp) {
                for o in slot.ensure_decoded()? {
                    if let Some(cs) = decode_character_style(o)? {
                        out.insert(cs.id, cs);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn list_styles(&mut self) -> Result<BTreeMap<ObjectId, ListKind>, ModelError> {
        let mut raw_kind: BTreeMap<ObjectId, Option<ListKind>> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut all_ids: Vec<ObjectId> = Vec::new();
        for comp in ["Index/DocumentStylesheet.iwa", "Index/Document.iwa"] {
            if let Some(slot) = self.package.iwa_components.get_mut(comp) {
                for o in slot.ensure_decoded()? {
                    if o.primary_type() != Some(MSG_LIST_STYLE) {
                        continue;
                    }
                    all_ids.push(o.id);
                    if let Some(msg) = o.primary_message() {
                        if let Some(sup_b) = msg.get_bytes(1) {
                            if let Ok(sup) = RawMessage::decode(sup_b) {
                                if let Some(pb) = sup.get_bytes(3) {
                                    if let Ok(pid) = decode_reference(pb) {
                                        parents.insert(o.id, pid);
                                    }
                                }
                            }
                        }
                        let has_explicit_name = msg
                            .get_bytes(1)
                            .and_then(|b| RawMessage::decode(b).ok())
                            .map(|sup| {
                                !sup.get_str(1).ok().flatten().unwrap_or("").is_empty()
                                    || !sup.get_str(2).ok().flatten().unwrap_or("").is_empty()
                            })
                            .unwrap_or(false);
                        let has_explicit_num_or_bullet = msg.fields.iter().any(|f| {
                            (f.field_number == 15
                                && matches!(f.value, pgx2_wire::FieldValue::Varint(v) if v > 0))
                                || f.field_number == 16
                        });
                        if has_explicit_name || has_explicit_num_or_bullet {
                            if let Some(k) = decode_list_style_kind(o)? {
                                raw_kind.insert(o.id, Some(k));
                            }
                        } else {
                            raw_kind.entry(o.id).or_insert(None);
                        }
                    }
                }
            }
        }
        let mut out = BTreeMap::new();
        for id in all_ids {
            let mut resolved = raw_kind.get(&id).copied().flatten();
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            while resolved.is_none() && hops < 16 {
                let Some(pid) = cur else {
                    break;
                };
                if let Some(Some(pk)) = raw_kind.get(&pid) {
                    resolved = Some(*pk);
                    break;
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            out.insert(id, resolved.unwrap_or(ListKind::None));
        }
        Ok(out)
    }

    pub fn paragraph_styles(&mut self) -> Result<Vec<ParagraphStyleSummary>, ModelError> {
        let mut styles = Vec::new();
        let mut raw_font_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_bold_opt: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_italic_opt: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_family_opt: BTreeMap<ObjectId, Option<String>> = BTreeMap::new();
        let mut raw_color_opt: BTreeMap<ObjectId, Option<RgbaColor>> = BTreeMap::new();
        let mut raw_bg_opt: BTreeMap<ObjectId, Option<RgbaColor>> = BTreeMap::new();
        let mut raw_align_opt: BTreeMap<ObjectId, Option<TextAlignment>> = BTreeMap::new();
        let mut raw_before_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_after_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_left_indent_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_first_indent_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_linespace_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_border_opt: BTreeMap<ObjectId, Option<ParaBorderSpec>> = BTreeMap::new();

        for comp in ["Index/DocumentStylesheet.iwa", "Index/Document.iwa"] {
            let slot = match self.package.iwa_components.get_mut(comp) {
                Some(s) => s,
                None => continue,
            };
            let objs = slot.ensure_decoded()?;
            for obj in objs
                .iter()
                .filter(|o| o.primary_type() == Some(MSG_PARA_STYLE))
            {
                if styles
                    .iter()
                    .any(|s: &ParagraphStyleSummary| s.id == obj.id)
                {
                    continue;
                }
                if let Some(msg) = obj.primary_message() {
                    let super_msg = match msg.get_bytes(1) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    let props_msg = match msg.get_bytes(12) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    let char_msg = match msg.get_bytes(11) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    let parent = match super_msg.get_bytes(3) {
                        Some(b) => Some(decode_reference(b)?),
                        None => None,
                    };
                    let name = super_msg.get_str(1)?.unwrap_or("").to_string();
                    let identifier = super_msg.get_str(2)?.unwrap_or("").to_string();
                    let is_callout =
                        identifier.contains("callout") || props_msg.get_bytes(6).is_some();

                    let outline_raw = props_msg.get_varint(27);
                    let heading_level = match outline_raw {
                        Some(v) if v < 6 => Some((v as u8) + 1),
                        _ => None,
                    };

                    let font_opt = char_msg.get_f32(3);
                    let font_name = char_msg.get_str(5)?.unwrap_or("");
                    let family_opt = if font_name.is_empty() {
                        None
                    } else {
                        Some(font_name.to_string())
                    };
                    let bold_opt = char_msg.get_bool(1).or_else(|| {
                        if font_name.contains("Bold") {
                            Some(true)
                        } else {
                            None
                        }
                    });
                    let italic_opt = char_msg.get_bool(2).or_else(|| {
                        if font_name.contains("Italic") || font_name.contains("Oblique") {
                            Some(true)
                        } else {
                            None
                        }
                    });
                    let color_opt = match char_msg.get_bytes(7) {
                        Some(b) if !b.is_empty() => RgbaColor::from_tsp_color_bytes(b).ok(),
                        _ => None,
                    };
                    let bg_opt = match char_msg.get_bytes(26) {
                        Some(b) if !b.is_empty() => RgbaColor::from_tsp_color_bytes(b).ok(),
                        _ => None,
                    };
                    let align_opt = props_msg.get_varint(1).map(TextAlignment::from_u64);
                    let first_indent_opt = props_msg.get_f32(7);
                    let left_indent_opt = props_msg.get_f32(11);
                    let after_opt = props_msg.get_f32(20);
                    let before_opt = props_msg.get_f32(21);

                    let linespace_opt = props_msg
                        .get_bytes(17)
                        .and_then(|b| RawMessage::decode(b).ok())
                        .and_then(|ls| {
                            let mode = ls.get_varint(1).unwrap_or(0);
                            let amt = ls.get_f32(2).unwrap_or(0.0);
                            if mode == 0 && amt > 0.25 && amt < 6.0 {
                                Some(amt)
                            } else {
                                None
                            }
                        });

                    let border_sides_opt = props_msg.get_varint(15).map(|v| (v & 0x0F) as u8);
                    let border_offset = props_msg
                        .get_bytes(13)
                        .and_then(|b| RawMessage::decode(b).ok())
                        .and_then(|ro| ro.get_f32(2).or_else(|| ro.get_f32(1)))
                        .unwrap_or(0.0);
                    let (border_width_pt, border_color) = props_msg
                        .get_bytes(32)
                        .and_then(|b| RawMessage::decode(b).ok())
                        .map(|st| {
                            let col = st
                                .get_bytes(1)
                                .filter(|cb| !cb.is_empty())
                                .and_then(|cb| RgbaColor::from_tsp_color_bytes(cb).ok());
                            let w = st.get_f32(2).unwrap_or(0.5);
                            (w, col)
                        })
                        .unwrap_or((0.5, None));
                    let border_opt = border_sides_opt
                        .filter(|&sides| sides != 0)
                        .map(|sides| (sides, border_width_pt, border_color, border_offset));

                    raw_font_opt.insert(obj.id, font_opt);
                    raw_bold_opt.insert(obj.id, bold_opt);
                    raw_italic_opt.insert(obj.id, italic_opt);
                    raw_family_opt.insert(obj.id, family_opt.clone());
                    raw_color_opt.insert(obj.id, color_opt);
                    raw_bg_opt.insert(obj.id, bg_opt);
                    raw_align_opt.insert(obj.id, align_opt);
                    raw_before_opt.insert(obj.id, before_opt);
                    raw_after_opt.insert(obj.id, after_opt);
                    raw_left_indent_opt.insert(obj.id, left_indent_opt);
                    raw_first_indent_opt.insert(obj.id, first_indent_opt);
                    raw_linespace_opt.insert(obj.id, linespace_opt);
                    raw_border_opt.insert(obj.id, border_opt);

                    let (b_sides, b_w, b_col, b_off) = border_opt.unwrap_or((0, 0.5, None, 0.0));
                    styles.push(ParagraphStyleSummary {
                        id: obj.id,
                        name,
                        identifier,
                        parent,
                        is_variation: super_msg.get_varint(4).unwrap_or(0) != 0,
                        alignment: align_opt.unwrap_or(TextAlignment::Left),
                        keep_with_next: props_msg.get_varint(10).unwrap_or(0) != 0,
                        page_break_before: props_msg.get_varint(14).unwrap_or(0) != 0,
                        is_callout,
                        heading_level,
                        first_line_indent_pt: first_indent_opt.unwrap_or(0.0),
                        left_indent_pt: left_indent_opt.unwrap_or(0.0),
                        space_before_pt: before_opt.unwrap_or(0.0),
                        space_after_pt: after_opt.unwrap_or(0.0),
                        font_size_pt: font_opt.unwrap_or(11.0),
                        bold_heading: bold_opt.unwrap_or(false),
                        italic: italic_opt.unwrap_or(false),
                        font_family: family_opt.unwrap_or_default(),
                        text_color: color_opt,
                        background_color: bg_opt,
                        line_spacing_multiple: linespace_opt,
                        border_sides: b_sides,
                        border_width_pt: b_w,
                        border_color: b_col,
                        border_offset_pt: b_off,
                    });
                }
            }
        }

        let snapshot_styles = styles.clone();
        for s in &mut styles {
            let mut cur = s.parent;
            let mut hops = 0usize;
            let mut has_font = raw_font_opt.get(&s.id).copied().flatten().is_some();
            let mut has_bold = raw_bold_opt.get(&s.id).copied().flatten().is_some();
            let mut has_italic = raw_italic_opt.get(&s.id).copied().flatten().is_some();
            let mut has_family = raw_family_opt.get(&s.id).and_then(|x| x.as_ref()).is_some();
            let mut has_color = raw_color_opt.get(&s.id).copied().flatten().is_some();
            let mut has_bg = raw_bg_opt.get(&s.id).copied().flatten().is_some();
            let mut has_align = raw_align_opt.get(&s.id).copied().flatten().is_some();
            let mut has_before = raw_before_opt.get(&s.id).copied().flatten().is_some();
            let mut has_after = raw_after_opt.get(&s.id).copied().flatten().is_some();
            let mut has_left_ind = raw_left_indent_opt.get(&s.id).copied().flatten().is_some();
            let mut has_first_ind = raw_first_indent_opt.get(&s.id).copied().flatten().is_some();
            let mut has_ls = raw_linespace_opt.get(&s.id).copied().flatten().is_some();
            let mut has_border = raw_border_opt.get(&s.id).copied().flatten().is_some();

            while let Some(pid) = cur {
                if pid == s.id || hops > snapshot_styles.len() {
                    return Err(ModelError::CyclicStyleInheritance(s.id));
                }
                if let Some(p_style) = snapshot_styles.iter().find(|x| x.id == pid) {
                    if !has_font {
                        if let Some(pf) = raw_font_opt.get(&pid).copied().flatten() {
                            s.font_size_pt = pf;
                            has_font = true;
                        }
                    }
                    if !has_bold {
                        if let Some(pb) = raw_bold_opt.get(&pid).copied().flatten() {
                            s.bold_heading = pb;
                            has_bold = true;
                        }
                    }
                    if !has_italic {
                        if let Some(pi) = raw_italic_opt.get(&pid).copied().flatten() {
                            s.italic = pi;
                            has_italic = true;
                        }
                    }
                    if !has_family {
                        if let Some(pfam) = raw_family_opt.get(&pid).and_then(|x| x.as_ref()) {
                            s.font_family = pfam.clone();
                            has_family = true;
                        }
                    }
                    if !has_color {
                        if let Some(pc) = raw_color_opt.get(&pid).copied().flatten() {
                            s.text_color = Some(pc);
                            has_color = true;
                        }
                    }
                    if !has_bg {
                        if let Some(pbg) = raw_bg_opt.get(&pid).copied().flatten() {
                            s.background_color = Some(pbg);
                            has_bg = true;
                        }
                    }
                    if !has_align {
                        if let Some(pa) = raw_align_opt.get(&pid).copied().flatten() {
                            s.alignment = pa;
                            has_align = true;
                        }
                    }
                    if !has_before {
                        if let Some(pb) = raw_before_opt.get(&pid).copied().flatten() {
                            s.space_before_pt = pb;
                            has_before = true;
                        }
                    }
                    if !has_after {
                        if let Some(pa) = raw_after_opt.get(&pid).copied().flatten() {
                            s.space_after_pt = pa;
                            has_after = true;
                        }
                    }
                    if !has_left_ind {
                        if let Some(pl) = raw_left_indent_opt.get(&pid).copied().flatten() {
                            s.left_indent_pt = pl;
                            has_left_ind = true;
                        }
                    }
                    if !has_first_ind {
                        if let Some(pf) = raw_first_indent_opt.get(&pid).copied().flatten() {
                            s.first_line_indent_pt = pf;
                            has_first_ind = true;
                        }
                    }
                    if !has_ls {
                        if let Some(pls) = raw_linespace_opt.get(&pid).copied().flatten() {
                            s.line_spacing_multiple = Some(pls);
                            has_ls = true;
                        }
                    }
                    if !has_border {
                        if let Some((bs, bw, bc, bo)) = raw_border_opt.get(&pid).copied().flatten()
                        {
                            s.border_sides = bs;
                            s.border_width_pt = bw;
                            s.border_color = bc;
                            s.border_offset_pt = bo;
                            has_border = true;
                        }
                    }
                    if s.name.is_empty() && !p_style.name.is_empty() {
                        s.name = p_style.name.clone();
                    }
                    if s.identifier.is_empty() && !p_style.identifier.is_empty() {
                        s.identifier = p_style.identifier.clone();
                    }
                    if s.heading_level.is_none() {
                        s.heading_level = p_style.heading_level;
                    }
                    cur = p_style.parent;
                } else {
                    break;
                }
                hops += 1;
            }
        }

        Ok(styles)
    }

    pub fn column_styles(&mut self) -> Result<BTreeMap<ObjectId, ColumnStyleSummary>, ModelError> {
        for comp in ["Index/DocumentStylesheet.iwa", "Index/Document.iwa"] {
            if let Some(slot) = self.package.iwa_components.get_mut(comp) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let all_map = self.decoded_object_map();
        let vec_objs: Vec<&ArchiveObject> = all_map.values().copied().collect();
        Ok(decode_column_styles_resolved(&vec_objs)?)
    }

    pub fn sections(&mut self) -> Result<Vec<PagesSection>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let col_styles = self.column_styles()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let obj_map = self.decoded_object_map();
        let total_u16 = snap.text.encode_utf16().count() as u32;

        let mut boundaries: Vec<u32> = vec![0];
        for r in &snap.section_runs {
            boundaries.push(r.utf16_index.min(total_u16));
        }
        for r in &snap.column_runs {
            boundaries.push(r.utf16_index.min(total_u16));
        }
        let mut cur_u16 = 0u32;
        let mut chars_it = snap.text.chars().peekable();
        while let Some(ch) = chars_it.next() {
            let w = ch.len_utf16() as u32;
            if ch == SECTION_BREAK_CHAR {
                let next_nl = if chars_it.peek() == Some(&'\n') { 1 } else { 0 };
                let bnd = (cur_u16 + w + next_nl).min(total_u16);
                boundaries.push(bnd);
            }
            cur_u16 += w;
        }
        boundaries.sort_unstable();
        boundaries.dedup();

        let mut out = Vec::with_capacity(boundaries.len());
        for (i, &start_u16) in boundaries.iter().enumerate() {
            let end_u16 = boundaries.get(i + 1).copied().unwrap_or(total_u16);
            if i > 0 && start_u16 == end_u16 && start_u16 == total_u16 {
                continue;
            }
            let sec_id = snap
                .section_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= start_u16 && r.style_id.is_some())
                .and_then(|r| r.style_id)
                .unwrap_or(ObjectId(4));
            let (name, mut start_kind, inherit_hf) = obj_map
                .get(&sec_id)
                .and_then(|o| decode_section_object(o).ok().flatten())
                .unwrap_or_else(|| {
                    (
                        format!("Section {}", i + 1),
                        if i == 0 {
                            SectionStartKind::NextPage
                        } else {
                            SectionStartKind::ContinuousSamePage
                        },
                        true,
                    )
                });
            let explicit_sec_change = i > 0
                && snap
                    .section_runs
                    .iter()
                    .any(|r| r.utf16_index == start_u16 && r.style_id.is_some());
            let col_style_id = snap
                .column_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= start_u16 && r.style_id.is_some())
                .and_then(|r| r.style_id);
            let col_summary = col_style_id.and_then(|cid| col_styles.get(&cid));
            if i > 0 && !explicit_sec_change && col_summary.map(|c| c.continuous).unwrap_or(true) {
                start_kind = SectionStartKind::ContinuousSamePage;
            }
            let columns = col_summary
                .map(|c| c.columns.clone())
                .unwrap_or_else(ColumnLayoutSpec::single);
            let show_rule = col_summary.map(|c| c.show_column_rule).unwrap_or(false);

            let bg_col = obj_map
                .get(&sec_id)
                .and_then(|o| decode_section_background_color(o));
            out.push(PagesSection {
                section_id: sec_id,
                column_style_id: col_style_id,
                utf16_start: start_u16,
                utf16_end: end_u16,
                name,
                start_kind,
                inherit_previous_header_footer: inherit_hf,
                columns,
                show_column_rule: show_rule,
                background_color: bg_col,
            });
        }
        if out.is_empty() {
            out.push(PagesSection {
                section_id: ObjectId(4),
                column_style_id: None,
                utf16_start: 0,
                utf16_end: total_u16,
                name: "Section 1".to_string(),
                start_kind: SectionStartKind::NextPage,
                inherit_previous_header_footer: true,
                columns: ColumnLayoutSpec::single(),
                show_column_rule: false,
                background_color: None,
            });
        }
        Ok(out)
    }

    pub fn annotation_authors(&mut self) -> Result<Vec<AnnotationAuthorInfo>, ModelError> {
        let keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| k.starts_with("Index/AnnotationAuthor") || *k == "Index/Document.iwa")
            .cloned()
            .collect();
        for key in keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let mut out = Vec::new();
        for slot in self.package.iwa_components.values() {
            if let ComponentSlot::Decoded { objects, .. } = slot {
                for obj in objects {
                    if matches!(
                        obj.primary_type(),
                        Some(MSG_ANNOTATION_AUTHOR | MSG_ANNOTATION_AUTHOR_LEGACY)
                    ) {
                        if let Some(m) = obj.primary_message() {
                            let name = m.get_str(1)?.unwrap_or("Author").to_string();
                            let color = m
                                .get_bytes(2)
                                .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
                                .unwrap_or(RgbaColor {
                                    r: 251,
                                    g: 191,
                                    b: 36,
                                    a: 255,
                                });
                            out.push(AnnotationAuthorInfo {
                                id: obj.id,
                                name,
                                color,
                            });
                        }
                    }
                }
            }
        }
        out.sort_by_key(|a| a.id.0);
        out.dedup_by_key(|a| a.id);
        Ok(out)
    }

    pub fn set_section_background_color(
        &mut self,
        section_id: ObjectId,
        color: Option<RgbaColor>,
    ) -> Result<bool, ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let mut found = false;
        for o in doc_objs.iter_mut() {
            if o.id == section_id && o.primary_type() == Some(MSG_SECTION) {
                set_section_object_background_color(o, color);
                found = true;
            }
        }
        Ok(found)
    }

    pub fn serialize_with_body_snapshot_zip_bytes(
        &self,
        snap: &BodyStorageSnapshot,
    ) -> Result<Vec<u8>, ModelError> {
        let utf16_len = snap.text.encode_utf16().count() as u32;
        for r in snap
            .para_runs
            .iter()
            .chain(snap.char_runs.iter())
            .chain(snap.list_runs.iter())
            .chain(snap.attachment_runs.iter())
            .chain(snap.smartfield_runs.iter())
            .chain(snap.column_runs.iter())
            .chain(snap.footnote_runs.iter())
            .chain(snap.section_runs.iter())
            .chain(snap.insertion_runs.iter())
            .chain(snap.deletion_runs.iter())
            .chain(snap.comment_runs.iter())
        {
            if r.utf16_index > utf16_len && utf16_len > 0 {
                return Err(ModelError::InvalidUtf16RunBounds {
                    run_index: r.utf16_index,
                    utf16_len,
                });
            }
        }
        let doc_slot = self
            .package
            .iwa_components
            .get("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?;
        let mut doc_objs = match doc_slot {
            ComponentSlot::Decoded { objects, .. } => objects.clone(),
            ComponentSlot::Clean(raw) => pgx2_wire::decode_iwa_objects(raw)?,
        };
        let storage = doc_objs
            .iter_mut()
            .find(|o| o.id == self.body_storage_id)
            .ok_or(ModelError::MissingBodyStorage)?;
        let msg = storage
            .primary_message_mut()
            .ok_or(ModelError::MissingBodyStorage)?;
        if snap.text.is_empty() {
            msg.remove_field(3);
        } else {
            msg.set_str(3, &snap.text);
        }
        msg.set_bytes(5, encode_object_attribute_table(&snap.para_runs));
        let set_or_clear_runs = |m: &mut RawMessage, field: u32, runs: &[StyleRun]| {
            if runs.is_empty() {
                m.remove_field(field);
            } else {
                m.set_bytes(field, encode_object_attribute_table(runs));
            }
        };
        set_or_clear_runs(msg, 8, &snap.char_runs);
        set_or_clear_runs(msg, 9, &snap.attachment_runs);
        set_or_clear_runs(msg, 12, &snap.footnote_runs);
        set_or_clear_runs(msg, 13, &snap.section_runs);
        set_or_clear_runs(msg, 16, &snap.list_runs);
        set_or_clear_runs(msg, 17, &snap.column_runs);
        set_or_clear_runs(msg, 19, &snap.smartfield_runs);
        set_or_clear_runs(msg, 20, &snap.insertion_runs);
        set_or_clear_runs(msg, 21, &snap.deletion_runs);
        set_or_clear_runs(msg, 23, &snap.comment_runs);
        if snap.para_data.is_empty() {
            msg.remove_field(6);
        } else {
            msg.set_bytes(6, encode_para_data_table(&snap.para_data));
        }
        if snap.para_starts.is_empty() {
            msg.remove_field(14);
        } else {
            msg.set_bytes(14, encode_para_data_table(&snap.para_starts));
        }
        let doc_iwa_bytes = pgx2_wire::encode_iwa_objects(&doc_objs);
        Ok(self
            .package
            .to_zip_bytes_with_override(Some(("Index/Document.iwa", &doc_iwa_bytes)))?)
    }

    pub fn clone_with_body_snapshot(
        &self,
        snapshot: &BodyStorageSnapshot,
    ) -> Result<PagesPackage, ModelError> {
        let mut cloned_pkg = self.package.clone();
        let mut temp_doc = PagesDocument {
            package: cloned_pkg,
            body_storage_id: self.body_storage_id,
            stylesheet_id: self.stylesheet_id,
            meta_generation: self.meta_generation.wrapping_add(1),
            object_index_cache: std::sync::RwLock::new((0, 0, BTreeMap::new())),
        };
        temp_doc.write_body_snapshot(snapshot)?;
        cloned_pkg = temp_doc.package;
        Ok(cloned_pkg)
    }

    pub fn create_column_style(
        &mut self,
        name: &str,
        continuous: bool,
        columns: &ColumnLayoutSpec,
        show_column_rule: bool,
    ) -> Result<ObjectId, ModelError> {
        let id = self.allocate_object_id()?;
        let obj = build_column_style_object(
            id,
            self.stylesheet_id,
            name,
            "",
            continuous,
            columns,
            show_column_rule,
        );
        self.upsert_stylesheet_style(obj)?;
        Ok(id)
    }

    pub fn create_section(
        &mut self,
        name: &str,
        start_kind: SectionStartKind,
    ) -> Result<ObjectId, ModelError> {
        let id = self.allocate_object_id()?;
        let obj = build_section_object(id, name, start_kind, true);
        self.upsert_document_objects(vec![obj])?;
        Ok(id)
    }

    pub fn floating_shapes(&mut self) -> Result<Vec<FloatingShape>, ModelError> {
        let snap = self.read_body_snapshot()?;
        for comp in ["Index/Document.iwa", "Index/DocumentStylesheet.iwa"] {
            if let Some(slot) = self.package.iwa_components.get_mut(comp) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let all_map = self.decoded_object_map();
        let fd_id = all_map
            .values()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .and_then(|o| o.primary_message())
            .and_then(|m| m.get_bytes(3))
            .and_then(|b| decode_reference(b).ok());
        decode_all_floating_shapes(fd_id, &snap.attachment_runs, &all_map)
    }

    pub fn register_floating_shape(&mut self, shape: &FloatingShape) -> Result<(), ModelError> {
        let (doc_objs, style_opt) = encode_floating_shape_objects(shape, self.stylesheet_id);
        if let Some(st_obj) = style_opt {
            self.upsert_stylesheet_style(st_obj)?;
        }
        self.upsert_document_objects(doc_objs)?;

        if let ShapeAnchor::PageFloating { page_index } = shape.anchor {
            let mut existing_fd_id = None;
            let mut by_page: BTreeMap<u32, Vec<ObjectId>> = BTreeMap::new();
            {
                let doc_objs = self
                    .package
                    .iwa_components
                    .get_mut("Index/Document.iwa")
                    .ok_or(ModelError::NotPagesDocument)?
                    .ensure_decoded()?;
                if let Some(root) = doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                {
                    if let Some(rm) = root.primary_message() {
                        existing_fd_id = rm.get_bytes(3).and_then(|b| decode_reference(b).ok());
                    }
                }
                if let Some(fid) = existing_fd_id {
                    if let Some(fd_obj) = doc_objs.iter().find(|o| o.id == fid) {
                        if let Some(fd_m) = fd_obj.primary_message() {
                            for gb in fd_m.get_all_bytes(1) {
                                let gm = RawMessage::decode(gb)?;
                                let pidx = gm.get_varint(1).unwrap_or(0) as u32;
                                let entry = by_page.entry(pidx).or_default();
                                for rb in gm.get_all_bytes(2) {
                                    if let Ok(rid) = decode_reference(rb) {
                                        if !entry.contains(&rid) {
                                            entry.push(rid);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let fd_id = match existing_fd_id {
                Some(id) => id,
                None => {
                    let alloc = self.allocate_object_id()?;
                    let doc_objs = self
                        .package
                        .iwa_components
                        .get_mut("Index/Document.iwa")
                        .ok_or(ModelError::NotPagesDocument)?
                        .decode_mut()?;
                    if let Some(root) = doc_objs
                        .iter_mut()
                        .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                    {
                        if let Some(rm) = root.primary_message_mut() {
                            rm.set_bytes(3, encode_reference(alloc));
                        }
                    }
                    alloc
                }
            };
            let list = by_page.entry(page_index).or_default();
            if !list.contains(&shape.shape_id) {
                list.push(shape.shape_id);
            }
            let fd_obj = build_floating_drawables_archive(fd_id, &by_page);
            self.upsert_document_objects(vec![fd_obj])?;
        }
        Ok(())
    }

    pub fn update_floating_shape_text(
        &mut self,
        shape_id: ObjectId,
        new_text: &str,
    ) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let shapes = self.floating_shapes()?;
        let target = shapes
            .iter()
            .find(|s| s.shape_id == shape_id)
            .ok_or(ModelError::MissingBodyStorage)?;
        let st_id = target.storage_id;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let st = doc_objs
            .iter_mut()
            .find(|o| o.id == st_id && o.primary_type() == Some(MSG_STORAGE))
            .ok_or(ModelError::MissingBodyStorage)?;
        if let Some(m) = st.primary_message_mut() {
            m.set_str(3, new_text);
        }
        Ok(())
    }

    pub fn synthesize_alignment_variation(
        &mut self,
        parent_style_id: ObjectId,
        alignment: TextAlignment,
    ) -> Result<ObjectId, ModelError> {
        let existing = self.paragraph_styles()?.into_iter().find(|s| {
            s.is_variation
                && !s.is_callout
                && s.parent == Some(parent_style_id)
                && s.alignment == alignment
        });
        if let Some(hit) = existing {
            return Ok(hit.id);
        }

        let parent_info = self
            .paragraph_styles()?
            .into_iter()
            .find(|s| s.id == parent_style_id);
        let (keep_next, space_before, space_after, font_size, bold_h) = match parent_info {
            Some(p) => (
                p.keep_with_next,
                p.space_before_pt,
                p.space_after_pt,
                p.font_size_pt,
                p.bold_heading,
            ),
            None => (false, 0.0, 6.0, 11.0, false),
        };

        let new_id = self.allocate_object_id()?;
        let ss_id = self.stylesheet_id;
        let variation_obj = build_paragraph_style_full(
            new_id,
            ss_id,
            "본문 정렬 변형",
            "",
            Some(parent_style_id),
            true,
            alignment,
            keep_next,
            false,
            false,
            0.0,
            0.0,
            space_before,
            space_after,
            font_size,
            bold_h,
        );
        self.upsert_stylesheet_style(variation_obj)?;
        Ok(new_id)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_paragraph_style_full(
    id: ObjectId,
    stylesheet_id: ObjectId,
    name: &str,
    identifier: &str,
    parent: Option<ObjectId>,
    is_variation: bool,
    alignment: TextAlignment,
    keep_with_next: bool,
    page_break_before: bool,
    is_callout: bool,
    first_line_indent_pt: f32,
    left_indent_pt: f32,
    space_before_pt: f32,
    space_after_pt: f32,
    font_size_pt: f32,
    bold_heading: bool,
) -> ArchiveObject {
    let mut style_super = RawMessage::default();
    if !name.is_empty() {
        style_super.set_str(1, name);
    }
    if !identifier.is_empty() {
        style_super.set_str(2, identifier);
    }
    if let Some(pid) = parent {
        style_super.set_bytes(3, encode_reference(pid));
    }
    style_super.set_bool(4, is_variation);
    style_super.set_bytes(5, encode_reference(stylesheet_id));

    let mut char_props = RawMessage::default();
    if bold_heading {
        char_props.set_bool(1, true);
    }
    char_props.set_f32(3, font_size_pt);

    let mut para_props = RawMessage::default();
    para_props.set_varint(1, alignment as u64);
    if is_callout {
        para_props.set_bytes(6, RgbaColor::CALLOUT_BG.to_tsp_color_bytes());
    }
    if first_line_indent_pt != 0.0 {
        para_props.set_f32(7, first_line_indent_pt);
    }
    para_props.set_bool(10, keep_with_next);
    if left_indent_pt != 0.0 {
        para_props.set_f32(11, left_indent_pt);
    }
    if page_break_before {
        para_props.set_bool(14, true);
    }
    para_props.set_f32(20, space_after_pt);
    if space_before_pt != 0.0 {
        para_props.set_f32(21, space_before_pt);
    }
    para_props.set_bool(26, true);

    let mut para_style = RawMessage::default();
    para_style.set_bytes(1, style_super.encode());
    if is_variation {
        para_style.set_varint(10, 1);
    }
    para_style.set_bytes(11, char_props.encode());
    para_style.set_bytes(12, para_props.encode());

    ArchiveObject::new_single(id, MSG_PARA_STYLE, vec![1, 0, 5], para_style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tst_v5_bit_packed_table_and_rich_attachments_roundtrip() {
        let mut doc =
            PagesDocument::new_blank_korean_a4("표 앞 문단\n\u{FFFC}\n표 뒤 각주\u{FFFC} 문단")
                .unwrap();
        let att_id = doc.allocate_object_id().unwrap();
        let info_id = doc.allocate_object_id().unwrap();
        let model_id = doc.allocate_object_id().unwrap();
        let tile_id = doc.allocate_object_id().unwrap();
        let str_id = doc.allocate_object_id().unwrap();

        let mut tbl = PagesTable {
            attachment_id: att_id,
            table_info_id: info_id,
            table_model_id: info_id,
            tile_id,
            string_table_id: str_id,
            anchor_utf16: 7,
            name: "성능 비교표".to_string(),
            rows: 3,
            cols: 2,
            header_rows: 1,
            repeat_header_rows: true,
            col_widths_pt: vec![180.0, 120.0],
            default_row_height_pt: 24.0,
            cells: BTreeMap::new(),
            ext: TableRichMetadata::default(),
        };
        tbl.table_model_id = model_id;
        tbl.set_cell(0, 0, TableCell::header("항목", CellAlign::Auto));
        tbl.set_cell(0, 1, TableCell::header("수치", CellAlign::Right));
        tbl.set_cell(1, 0, TableCell::text("CRC-32 가속"));
        tbl.set_cell(1, 1, TableCell::number(18.5));
        tbl.set_cell(2, 0, TableCell::text("메모리 절감"));
        tbl.set_cell(2, 1, TableCell::number(64.0));

        let fn_att = doc.allocate_object_id().unwrap();
        let fn_st = doc.allocate_object_id().unwrap();
        let (fn_a_obj, fn_s_obj) = build_footnote_objects(
            fn_att,
            fn_st,
            doc.stylesheet_id,
            "1. 실측 릴리즈 벤치마크 기준",
        );

        let mut objs = encode_table_archive_objects(&tbl);
        objs.push(fn_a_obj);
        objs.push(fn_s_obj);
        doc.upsert_document_objects(objs).unwrap();

        let mut snap = doc.read_body_snapshot().unwrap();
        snap.attachment_runs.push(StyleRun {
            utf16_index: 7,
            style_id: Some(att_id),
        });
        snap.footnote_runs.push(StyleRun {
            utf16_index: 15,
            style_id: Some(fn_att),
        });
        doc.write_body_snapshot(&snap).unwrap();

        let saved = doc.package.to_zip_bytes().unwrap();
        let mut reopened = PagesDocument::open_zip_bytes(&saved).unwrap();
        let tables = reopened.tables().unwrap();
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].name, "성능 비교표");
        assert_eq!(
            tables[0].get_cell(1, 0).value,
            CellValue::Text("CRC-32 가속".to_string())
        );
        assert_eq!(tables[0].get_cell(1, 1).value, CellValue::Number(18.5));

        let fns = reopened.footnotes().unwrap();
        assert_eq!(fns.len(), 1);
        assert_eq!(fns[0].text, "1. 실측 릴리즈 벤치마크 기준");
    }

    #[test]
    fn page_layout_mode_masters_threads_and_toc_roundtrip_via_zip() {
        let mut doc = PagesDocument::new_page_layout_a4(3).unwrap();
        assert_eq!(doc.document_mode().unwrap(), DocumentMode::PageLayout);

        let facing = FacingPagesSpec::mirrored(70.0, 46.0, 10.0);
        doc.set_facing_pages_spec(&facing).unwrap();

        let master = SectionMasterSet {
            odd_recto_header: HeaderFooterTriad::from_three_strings(
                "매거진 특집",
                "",
                "{page}/{pages}",
            ),
            ..SectionMasterSet::default()
        };
        doc.upsert_section_master(&master).unwrap();

        let mut graph = doc.linked_thread_graph().unwrap();
        assert_eq!(graph.canvas_pages.len(), 3);
        let f0 = LinkedTextFrame::new_box(
            ObjectId(1501),
            0,
            0,
            ThreadColorTag::Purple,
            0,
            60.0,
            80.0,
            220.0,
            300.0,
        );
        let f1 = LinkedTextFrame::new_box(
            ObjectId(1502),
            0,
            1,
            ThreadColorTag::Purple,
            2,
            60.0,
            80.0,
            220.0,
            300.0,
        );
        let st_id = doc.allocate_object_id().unwrap();
        let tid = graph.create_thread(
            st_id,
            ThreadColorTag::Purple,
            "표지 리드 문단\n3페이지 본문으로 이어지는 기사",
            vec![f0, f1],
        );
        let h_style = ThreadParagraphStyle {
            heading_level: Some(1),
            bold: true,
            ..ThreadParagraphStyle::default()
        };
        graph
            .stories
            .get_mut(&tid)
            .unwrap()
            .set_paragraph_style_at(0, h_style);
        doc.set_linked_thread_graph(&graph).unwrap();

        let toc_id = doc.allocate_object_id().unwrap();
        let toc = TocDefinition::canvas_framed_toc(toc_id, "목차", 1, 60.0, 80.0, 460.0, 320.0);
        doc.upsert_toc_definition(&toc).unwrap();

        let zip = doc.package.to_zip_bytes().unwrap();
        let mut reopened = PagesDocument::open_zip_bytes(&zip).unwrap();
        assert_eq!(reopened.document_mode().unwrap(), DocumentMode::PageLayout);
        assert!(reopened.facing_pages_spec().unwrap().enabled);
        assert_eq!(reopened.linked_thread_graph().unwrap().frames.len(), 2);
        assert_eq!(reopened.toc_definitions().unwrap().len(), 1);
        let headings = reopened.harvest_toc_headings().unwrap();
        assert_eq!(headings.len(), 1);
        assert_eq!(headings[0].raw_title, "표지 리드 문단");
    }

    #[test]
    fn wave5_v5_bnc_formulas_formats_and_cross_table_dag_roundtrip() {
        let mut doc = PagesDocument::new_blank_korean_a4("표1\n\u{FFFC}\n표2\n\u{FFFC}\n").unwrap();
        let make_tbl =
            |d: &mut PagesDocument, anchor: u32, name: &str, rows: u32, cols: u32| -> PagesTable {
                let att = d.allocate_object_id().unwrap();
                let info = d.allocate_object_id().unwrap();
                let mdl = d.allocate_object_id().unwrap();
                let tile = d.allocate_object_id().unwrap();
                let st = d.allocate_object_id().unwrap();
                PagesTable {
                    attachment_id: att,
                    table_info_id: info,
                    table_model_id: mdl,
                    tile_id: tile,
                    string_table_id: st,
                    anchor_utf16: anchor,
                    name: name.to_string(),
                    rows,
                    cols,
                    header_rows: 1,
                    repeat_header_rows: true,
                    col_widths_pt: vec![140.0; cols as usize],
                    default_row_height_pt: 22.0,
                    cells: BTreeMap::new(),
                    ext: TableRichMetadata::default(),
                }
            };

        let mut t1 = make_tbl(&mut doc, 3, "원장", 4, 2);
        t1.set_cell(0, 0, TableCell::header("항목", CellAlign::Auto));
        t1.set_cell(0, 1, TableCell::header("매출", CellAlign::Right));
        t1.set_cell(1, 0, TableCell::text("클라우드"));
        t1.set_cell(1, 1, TableCell::number(1200.0));
        t1.set_cell(2, 0, TableCell::text("엔터프라이즈"));
        t1.set_cell(2, 1, TableCell::number(2800.0));
        t1.set_cell(3, 0, TableCell::text("소계"));
        t1.set_formula(3, 1, "=SUM(B2:B3)");
        t1.set_data_format(
            3,
            1,
            pgx2_table::CellDataFormat::Currency {
                symbol: "₩".to_string(),
                decimals: 0,
                thousands_sep: true,
                neg_style: pgx2_table::NegativeNumberStyle::MinusSign,
            },
        );

        let mut t2 = make_tbl(&mut doc, 8, "요약", 2, 2);
        t2.set_cell(0, 0, TableCell::header("지표", CellAlign::Auto));
        t2.set_cell(0, 1, TableCell::header("결과", CellAlign::Right));
        t2.set_cell(1, 0, TableCell::text("부가세 포함"));
        t2.set_formula(1, 1, "='원장'::B4 * 1.1");

        doc.upsert_table(&t1).unwrap();
        doc.upsert_table(&t2).unwrap();

        let budget = pgx2_contracts::SecurityBudget::strict_default();
        let (_, stats) = doc.evaluate_all_tables(&budget).unwrap();
        assert_eq!(stats.evaluated_cells, 2);

        let zip = doc.package.to_zip_bytes().unwrap();
        let mut reopened = PagesDocument::open_zip_bytes(&zip).unwrap();
        let loaded = reopened.tables().unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].get_cell(3, 1).value, CellValue::Number(4000.0));
        assert_eq!(loaded[0].get_formula(3, 1), Some("=SUM(B2:B3)"));
        assert_eq!(loaded[1].get_cell(1, 1).value, CellValue::Number(4400.0));
    }
}
