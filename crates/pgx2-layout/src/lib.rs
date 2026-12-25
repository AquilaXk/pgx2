#![forbid(unsafe_code)]

pub mod frame_threader;
pub mod keep_widow_solver;
pub mod master_header_footer;
pub mod opentype;
pub mod pixel_grid;
pub mod shaping_bridge;
pub mod svg_canvas;
pub mod table_paginator;
pub mod toc_paginator;
pub mod wave4_orchestrator;
pub mod wrap_bitgrid;

pub use table_paginator::RichTablePaginatedPlan;

pub use frame_threader::{
    LaidOutLinkedFrame, LinkedFrameCapacityMask64, LinkedThreadFlowEngine, LinkedThreadHitResult,
    LinkedThreadLayoutResult, ThreadCaretLocation, ThreadLayoutSummary,
};
pub use keep_widow_solver::{
    solve_paragraph_line_split, BalancedColumnAssignment, BalancedColumnSolver, BreakChainBitset,
    EndnoteSectionBundle, FootnoteEndnotePaginator, FootnotePageSlice, ParagraphBreakFlags64,
    ParagraphMetricDescriptor, ParagraphSplitDecision, PreShapedFootnoteInput,
};
pub use master_header_footer::{
    expand_triad_into_band, finalize_page_masters_on_pages, horizontal_margins_for_page,
    render_facing_spreads_svg, section_requires_blank_parity_page, FacingSpreadSlot,
    ResolvedHeaderFooterBand, ResolvedPageMasterInfo, SpreadLayoutPlan, StampedMasterBackdrop,
};
pub use opentype::OpenTypeMetrics;
pub use pixel_grid::{distribute_justify_glue_q26, Dpi};
pub use shaping_bridge::{
    emit_shaped_line_vector_svg, render_vertical_body_page_svg_fragment,
    shape_and_wrap_paragraph_opentype, GlyphRenderMode,
};
pub use svg_canvas::{
    emit_embedded_page_into_svg, render_single_page_svg, render_workspace_canvas_svg,
};
pub use toc_paginator::{
    LaidOutTocEntryLine, LaidOutTocPageSlice, TocConvergenceReport, TocFixedPointSolver,
    TocNavigationHit, TocPageDigest64,
};
pub use wave4_orchestrator::{
    compute_page_digests_fnv64, compute_single_page_digest_fnv64, enhance_word_processing_scene,
    paginate_page_layout_mode,
};
pub use wrap_bitgrid::{naive_resolve_band_scan, BandPlacement, FloatingWrapBitGrid, WrapObstacle};

use pgx2_container::fnv1a_64;
use pgx2_contracts::{PointQ26, Q26Pt, SecurityBudget};
use pgx2_drawable::{
    DrawableContent, DrawableHitResult, DrawableNode, DrawableSceneLayer, WrapFitMode,
};
use pgx2_font::{FontFace, FontRegistry};
use pgx2_image::{decode_image, raw_bytes_to_svg_data_uri_fast, RasterImage};
use pgx2_model::{
    decode_section_object, BodyStorageSnapshot, CellAlign, CellValue, CharacterStyleSummary,
    ColumnLayoutSpec, ColumnStyleSummary, DocumentMode, FacingPagesSpec, FloatingShape,
    FootnoteEntry, FootnoteLayoutPolicy, HyperlinkSpan, InlineImage, LinkedTextThreadGraph,
    ListKind, ModelError, PageSetup, PagesChart, PagesDocument, PagesEquation, PagesSection,
    PagesTable, ParagraphBreakPolicy, ParagraphStyleSummary, SectionMasterSet, SectionStartKind,
    ShapeAnchor, StyleRun, TextAlignment, TextWrapMode, TocDefinition, TocResolvedEntry,
    TrackedChangeKind, TrackedChangeSpan, VerticalTextAlign, OBJECT_REPLACEMENT_CHAR,
    SECTION_BREAK_CHAR,
};
use pgx2_shaping::{OpenTypeFeatureSet, ShapedLine, ShapingWordCache, WritingMode};
use pgx2_wire::{DirtyBitSet, ObjectId};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FpPt(pub i32);

impl FpPt {
    pub const SCALE: i32 = 64;

    #[inline]
    pub fn from_f32(pt: f32) -> Self {
        Self((pt * (Self::SCALE as f32)).round() as i32)
    }

    #[inline]
    pub fn to_f32(self) -> f32 {
        (self.0 as f32) / (Self::SCALE as f32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KoreanWrapMode {
    KeepAllWordBoundary,
    CjkCharacterBoundary,
}

#[derive(Debug, Clone)]
pub struct LayoutConfig {
    pub wrap_mode: KoreanWrapMode,
    pub line_height_ratio_x64: i32,
    pub regular_font: Option<OpenTypeMetrics>,
    pub bold_font: Option<OpenTypeMetrics>,
    pub shaping_face: Option<FontFace>,
    pub bold_shaping_face: Option<FontFace>,
    pub font_registry: Option<FontRegistry>,
    pub primary_registry_face_id: usize,
    pub opentype_features: OpenTypeFeatureSet,
    pub writing_mode: WritingMode,
    pub glyph_render_mode: GlyphRenderMode,
    pub use_knuth_plass: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            wrap_mode: KoreanWrapMode::KeepAllWordBoundary,
            line_height_ratio_x64: 78,
            regular_font: None,
            bold_font: None,
            shaping_face: None,
            bold_shaping_face: None,
            font_registry: None,
            primary_registry_face_id: 0,
            opentype_features: OpenTypeFeatureSet::standard_horizontal(),
            writing_mode: WritingMode::HorizontalTb,
            glyph_render_mode: GlyphRenderMode::NativeSvgText,
            use_knuth_plass: false,
        }
    }
}

impl LayoutConfig {
    pub fn with_system_fonts() -> Self {
        let mut cfg = Self::default();
        let reg = FontRegistry::shared_system_defaults();
        if let Some((reg_id, reg_face)) =
            reg.resolve_font_style("HelveticaNeue", false, false, false)
        {
            cfg.primary_registry_face_id = reg_id;
            cfg.shaping_face = Some(reg_face.clone());
        } else if let Some(f0) = reg.face(0).cloned() {
            cfg.shaping_face = Some(f0);
        }
        if let Some((_, bold_face)) = reg.resolve_font_style("HelveticaNeue", true, false, false) {
            cfg.bold_shaping_face = Some(bold_face.clone());
        }
        if reg.face_count() > 0 {
            cfg.font_registry = Some((*reg).clone());
        }
        cfg
    }

    pub fn active_shaping_face(&self, bold: bool) -> Option<&FontFace> {
        if bold {
            if let Some(bf) = &self.bold_shaping_face {
                return Some(bf);
            }
        }
        if let Some(sf) = &self.shaping_face {
            return Some(sf);
        }
        self.font_registry
            .as_ref()
            .and_then(|r| r.face(self.primary_registry_face_id))
    }

    pub fn resolve_face_for_style(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> Option<(usize, &FontFace)> {
        if let Some(reg) = &self.font_registry {
            if let Some(found) = reg.resolve_font_style(family, bold, italic, monospace) {
                return Some(found);
            }
        }
        self.active_shaping_face(bold)
            .map(|f| (self.primary_registry_face_id, f))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitRect {
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub x: FpPt,
    pub y: FpPt,
    pub width: FpPt,
    pub height: FpPt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloatingHitRect {
    pub shape_id: ObjectId,
    pub x: FpPt,
    pub y: FpPt,
    pub width: FpPt,
    pub height: FpPt,
    pub z_order: u32,
    pub line_hits: Vec<HitRect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Body {
        utf16_offset: u32,
    },
    FloatingShape {
        shape_id: ObjectId,
        utf16_offset: u32,
    },
    LinkedFrame {
        thread_id: u32,
        frame_id: ObjectId,
        utf16_offset: u32,
    },
    TocEntry {
        toc_id: ObjectId,
        entry_index: usize,
        target_page_index: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSegment {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub monospace: bool,
    pub font_family: Option<String>,
    pub font_size_override: Option<FpPt>,
    pub color_hex: String,
    pub background_hex: Option<String>,
}

impl InlineSegment {
    pub fn plain(
        text: String,
        bold: bool,
        italic: bool,
        underline: bool,
        color_hex: String,
    ) -> Self {
        Self {
            text,
            bold,
            italic,
            underline,
            strikethrough: false,
            superscript: false,
            subscript: false,
            monospace: false,
            font_family: None,
            font_size_override: None,
            color_hex,
            background_hex: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionedLine {
    pub text: String,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub x: FpPt,
    pub y: FpPt,
    pub baseline_y: FpPt,
    pub width: FpPt,
    pub target_width: FpPt,
    pub height: FpPt,
    pub font_size: FpPt,
    pub alignment: TextAlignment,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub color_hex: String,
    pub font_family: String,
    pub tracked_change_bar_hex: Option<String>,
    pub list_marker: Option<String>,
    pub segments: Vec<InlineSegment>,
    pub shaped: Option<ShapedLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTableCell {
    pub display: String,
    pub align: CellAlign,
    pub bold: bool,
    pub shaded: bool,
    pub is_header: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTableRow {
    pub height: FpPt,
    pub cells: Vec<RenderedTableCell>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PagePrimitive {
    CalloutBox {
        x: FpPt,
        y: FpPt,
        width: FpPt,
        height: FpPt,
    },
    ColumnRule {
        x: FpPt,
        y_top: FpPt,
        y_bottom: FpPt,
    },
    TableSlice {
        x: FpPt,
        y: FpPt,
        col_widths: Vec<FpPt>,
        rows: Vec<RenderedTableRow>,
    },
    ImageBox {
        x: FpPt,
        y: FpPt,
        width: FpPt,
        height: FpPt,
        label: String,
        data_uri: Option<String>,
    },
    FootnoteSeparator {
        x: FpPt,
        y: FpPt,
        width: FpPt,
    },
    HorizontalRule {
        x: FpPt,
        y: FpPt,
        width: FpPt,
        thickness: FpPt,
        color_hex: String,
    },
    FloatingShapeBox {
        shape_id: ObjectId,
        x: FpPt,
        y: FpPt,
        width: FpPt,
        height: FpPt,
        corner_radius: FpPt,
        fill_hex: Option<String>,
        stroke_hex: Option<String>,
        stroke_width: FpPt,
        has_shadow: bool,
        lines: Vec<PositionedLine>,
    },
    VerticalTextFlow {
        text: String,
        font_size: FpPt,
        top_margin: FpPt,
        bottom_margin: FpPt,
        mode: WritingMode,
    },
    LinkedTextFrameBox(LaidOutLinkedFrame),
    TocBlockSlice(LaidOutTocPageSlice),
    VectorChartBox {
        chart_id: ObjectId,
        x: FpPt,
        y: FpPt,
        width: FpPt,
        height: FpPt,
        digest_fnv64: u64,
        svg_group_pt: String,
    },
    EquationBox {
        equation_id: ObjectId,
        x: FpPt,
        y: FpPt,
        width: FpPt,
        ascent: FpPt,
        descent: FpPt,
        baseline_shift: FpPt,
        display_mode: bool,
        svg_group_pt: String,
    },
}

#[derive(Debug, Clone)]
pub struct PageScene {
    pub page_number: usize,
    pub width: FpPt,
    pub height: FpPt,
    pub left_margin: FpPt,
    pub right_margin: FpPt,
    pub header_y: FpPt,
    pub footer_y: FpPt,
    pub header_resolved: String,
    pub footer_resolved: String,
    pub primitives: Vec<PagePrimitive>,
    pub lines: Vec<PositionedLine>,
    pub hit_rects: Vec<HitRect>,
    pub floating_hit_rects: Vec<FloatingHitRect>,
    pub shaping_face: Option<FontFace>,
    pub bold_shaping_face: Option<FontFace>,
    pub font_registry: Option<FontRegistry>,
    pub glyph_render_mode: GlyphRenderMode,
    pub drawable_scene: DrawableSceneLayer,
    pub raw_media_assets: Arc<BTreeMap<String, Vec<u8>>>,
    pub master_info: Option<ResolvedPageMasterInfo>,
    pub canvas_background_hex: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CachedDocMetadata {
    pub key: (ObjectId, u64),
    pub setup: PageSetup,
    pub document_mode: DocumentMode,
    pub facing_pages: FacingPagesSpec,
    pub section_masters: Vec<SectionMasterSet>,
    pub linked_threads: LinkedTextThreadGraph,
    pub toc_definitions: Vec<TocDefinition>,
    pub footnote_policy: FootnoteLayoutPolicy,
    pub break_policies: BTreeMap<ObjectId, ParagraphBreakPolicy>,
    pub style_map: BTreeMap<ObjectId, ParagraphStyleSummary>,
    pub char_styles: BTreeMap<ObjectId, CharacterStyleSummary>,
    pub list_styles: BTreeMap<ObjectId, ListKind>,
    pub column_styles: BTreeMap<ObjectId, ColumnStyleSummary>,
    pub section_objects: BTreeMap<ObjectId, (String, SectionStartKind, bool)>,
    pub floating_shapes: Vec<FloatingShape>,
    pub drawable_scene: DrawableSceneLayer,
    pub alpha_images: BTreeMap<String, RasterImage>,
    pub inline_image_uris: BTreeMap<String, String>,
    pub raw_media_assets: Arc<BTreeMap<String, Vec<u8>>>,
    pub tables: Vec<PagesTable>,
    pub charts: Vec<PagesChart>,
    pub equations: Vec<PagesEquation>,
    pub images: Vec<InlineImage>,
    pub footnotes: Vec<FootnoteEntry>,
    pub hyperlinks: Vec<HyperlinkSpan>,
    pub tracked_changes: Vec<TrackedChangeSpan>,
    pub tracked_change_color_hex: String,
}

#[derive(Debug, Clone, Default)]
pub struct LayoutMemoCache {
    entries: BTreeMap<u64, CachedShapedParagraph>,
    pub doc_meta: Option<CachedDocMetadata>,
    pub word_cache: ShapingWordCache,
    pub hits: usize,
    pub misses: usize,
    pub fast_patch_hits: usize,
}

#[derive(Debug, Clone)]
pub struct CachedShapedParagraph {
    pub lines: Vec<(String, u32, u32, i32)>,
    pub shaped_lines: Vec<Option<ShapedLine>>,
    pub line_h: i32,
    pub baseline_off: i32,
}

#[derive(Debug, Clone)]
pub struct BlockLayoutMetric {
    pub block_index: usize,
    pub utf16_min: u32,
    pub utf16_max: u32,
    pub page_index: usize,
    pub section_index: usize,
    pub column_index: usize,
    pub line_start_idx: usize,
    pub line_count: usize,
    pub x_left: FpPt,
    pub x_right: FpPt,
    pub y_top: FpPt,
    pub y_bottom: FpPt,
    pub fingerprint: u64,
}

#[derive(Debug, Clone)]
pub struct FloatingLayoutMetric {
    pub shape_id: ObjectId,
    pub page_index: usize,
    pub x_left: FpPt,
    pub x_right: FpPt,
    pub y_top: FpPt,
    pub y_bottom: FpPt,
    pub z_order: u32,
    pub wrap_active: bool,
}

#[derive(Debug, Clone)]
pub struct SceneGraph {
    pub pages: Vec<PageScene>,
    pub block_metrics: Vec<BlockLayoutMetric>,
    pub floating_metrics: Vec<FloatingLayoutMetric>,
    pub document_mode: DocumentMode,
    pub facing_pages: FacingPagesSpec,
    pub thread_layout: LinkedThreadLayoutResult,
    pub toc_entries: Vec<TocResolvedEntry>,
    pub toc_report: TocConvergenceReport,
    pub page_digests_fnv64: Vec<u64>,
}

impl SceneGraph {
    pub fn hit_test_target(&self, page_index: usize, x: FpPt, y: FpPt) -> Option<HitTarget> {
        let page = self.pages.get(page_index)?;
        for fh in page.floating_hit_rects.iter().rev() {
            if x.0 >= fh.x.0
                && x.0 <= fh.x.0 + fh.width.0
                && y.0 >= fh.y.0
                && y.0 <= fh.y.0 + fh.height.0
            {
                for lh in &fh.line_hits {
                    if x.0 >= lh.x.0
                        && x.0 <= lh.x.0 + lh.width.0
                        && y.0 >= lh.y.0
                        && y.0 <= lh.y.0 + lh.height.0
                    {
                        return Some(HitTarget::FloatingShape {
                            shape_id: fh.shape_id,
                            utf16_offset: lh.utf16_start,
                        });
                    }
                }
                return Some(HitTarget::FloatingShape {
                    shape_id: fh.shape_id,
                    utf16_offset: 0,
                });
            }
        }
        for prim in page.primitives.iter().rev() {
            match prim {
                PagePrimitive::LinkedTextFrameBox(lf) => {
                    if x.0 >= lf.x.0
                        && x.0 <= lf.x.0 + lf.width.0
                        && y.0 >= lf.y.0
                        && y.0 <= lf.y.0 + lf.height.0
                    {
                        for lh in &lf.line_hits {
                            if x.0 >= lh.x.0
                                && x.0 <= lh.x.0 + lh.width.0
                                && y.0 >= lh.y.0
                                && y.0 <= lh.y.0 + lh.height.0
                            {
                                return Some(HitTarget::LinkedFrame {
                                    thread_id: lf.thread_id,
                                    frame_id: lf.frame_id,
                                    utf16_offset: lh.utf16_start,
                                });
                            }
                        }
                        return Some(HitTarget::LinkedFrame {
                            thread_id: lf.thread_id,
                            frame_id: lf.frame_id,
                            utf16_offset: lf.utf16_start,
                        });
                    }
                }
                PagePrimitive::TocBlockSlice(ts) => {
                    for ent in &ts.entries {
                        let hr = &ent.hit_rect;
                        if x.0 >= hr.x.0
                            && x.0 <= hr.x.0 + hr.width.0
                            && y.0 >= hr.y.0
                            && y.0 <= hr.y.0 + hr.height.0
                        {
                            return Some(HitTarget::TocEntry {
                                toc_id: ent.toc_id,
                                entry_index: ent.entry_index,
                                target_page_index: ent.target_page_index,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        for hr in &page.hit_rects {
            if x.0 >= hr.x.0
                && x.0 <= hr.x.0 + hr.width.0
                && y.0 >= hr.y.0
                && y.0 <= hr.y.0 + hr.height.0
            {
                return Some(HitTarget::Body {
                    utf16_offset: hr.utf16_start,
                });
            }
        }
        None
    }

    pub fn hit_test_utf16(&self, page_index: usize, x: FpPt, y: FpPt) -> Option<u32> {
        match self.hit_test_target(page_index, x, y)? {
            HitTarget::Body { utf16_offset } => Some(utf16_offset),
            HitTarget::FloatingShape { utf16_offset, .. } => Some(utf16_offset),
            HitTarget::LinkedFrame { utf16_offset, .. } => Some(utf16_offset),
            HitTarget::TocEntry { .. } => None,
        }
    }

    pub fn hit_test_glyph_utf16(&self, page_index: usize, x: FpPt, y: FpPt) -> Option<u32> {
        let page = self.pages.get(page_index)?;
        for (idx, hr) in page.hit_rects.iter().enumerate() {
            if x.0 >= hr.x.0
                && x.0 <= hr.x.0 + hr.width.0
                && y.0 >= hr.y.0
                && y.0 <= hr.y.0 + hr.height.0
            {
                if let Some(sh) = page.lines.get(idx).and_then(|ln| ln.shaped.as_ref()) {
                    return Some(sh.hit_test_utf16_at_x(Q26Pt(x.0 - hr.x.0)));
                }
                return Some(hr.utf16_start);
            }
        }
        self.hit_test_utf16(page_index, x, y)
    }

    pub fn hit_test_drawable(
        &self,
        page_index: usize,
        x: FpPt,
        y: FpPt,
    ) -> Option<DrawableHitResult> {
        let page = self.pages.get(page_index)?;
        page.drawable_scene
            .hit_test_page_q26(page_index as u32, PointQ26::new(Q26Pt(x.0), Q26Pt(y.0)))
    }

    pub fn hit_test_linked_thread(
        &self,
        graph: &LinkedTextThreadGraph,
        page_index: usize,
        x: FpPt,
        y: FpPt,
    ) -> Option<LinkedThreadHitResult> {
        self.thread_layout.hit_test_point(graph, page_index, x, y)
    }

    pub fn locate_thread_caret(
        &self,
        thread_id: u32,
        utf16_offset: u32,
    ) -> Option<ThreadCaretLocation> {
        self.thread_layout.caret_for_utf16(thread_id, utf16_offset)
    }

    pub fn hit_test_toc_entry(
        &self,
        page_index: usize,
        x: FpPt,
        y: FpPt,
    ) -> Option<TocNavigationHit> {
        let page = self.pages.get(page_index)?;
        for prim in page.primitives.iter().rev() {
            if let PagePrimitive::TocBlockSlice(ts) = prim {
                for ent in &ts.entries {
                    let hr = &ent.hit_rect;
                    if x.0 >= hr.x.0
                        && x.0 <= hr.x.0 + hr.width.0
                        && y.0 >= hr.y.0
                        && y.0 <= hr.y.0 + hr.height.0
                    {
                        return Some(TocNavigationHit {
                            toc_id: ent.toc_id,
                            entry_index: ent.entry_index,
                            anchor_id: ent.anchor_id.clone(),
                            target_page_index: ent.target_page_index,
                            formatted_page_label: ent.formatted_page_label.clone(),
                        });
                    }
                }
            }
        }
        None
    }

    pub fn render_page_svg(&self, page_index: usize) -> Option<String> {
        self.render_page_svg_dpi(page_index, Dpi::Css96)
    }

    pub fn render_page_svg_dpi(&self, page_index: usize, dpi: Dpi) -> Option<String> {
        let page = self.pages.get(page_index)?;
        Some(render_single_page_svg(page, dpi))
    }

    pub fn render_workspace_svg(&self, dpi: Dpi) -> String {
        render_workspace_canvas_svg(self, dpi)
    }

    pub fn render_facing_spreads_svg(&self, dpi: Dpi) -> String {
        render_facing_spreads_svg(self, &self.facing_pages, dpi)
    }
}

fn is_forbidden_line_start(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']' | '}' | '”' | '’' | '〉' | '》' | '」' | '』'
    )
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    let u = ch as u32;
    (0xAC00..=0xD7A3).contains(&u)
        || (0x1100..=0x11FF).contains(&u)
        || (0x3130..=0x318F).contains(&u)
        || (0x4E00..=0x9FFF).contains(&u)
        || u >= 0x1F300
}

#[inline]
fn measure_char_q26(ch: char, font_size: FpPt, bold: bool, cfg: &LayoutConfig) -> i32 {
    if ch == '\u{0005}' || ch == SECTION_BREAK_CHAR {
        return 0;
    }
    if let Some(face) = cfg.active_shaping_face(bold) {
        return face.char_advance_q26(ch, Q26Pt(font_size.0)).0;
    }
    if bold {
        if let Some(bf) = &cfg.bold_font {
            return bf.advance_q26(ch, font_size);
        }
    }
    if let Some(rf) = &cfg.regular_font {
        return rf.advance_q26(ch, font_size);
    }
    if ch == ' ' || ch == '\u{00A0}' {
        (font_size.0 * 31) / 100
    } else if is_cjk_or_fullwidth(ch) {
        font_size.0
    } else {
        (font_size.0 * 55) / 100
    }
}

#[inline]
fn compute_line_metrics(font_size: FpPt, bold: bool, cfg: &LayoutConfig) -> (i32, i32) {
    if let Some(face) = cfg.active_shaping_face(bold) {
        let lh = if cfg.line_height_ratio_x64 == 78 {
            face.natural_line_height_q26(Q26Pt(font_size.0), 62).0
        } else {
            (font_size.0 * cfg.line_height_ratio_x64) >> 6
        };
        let bo = face
            .baseline_offset_q26(Q26Pt(font_size.0))
            .0
            .min(lh - (font_size.0 >> 3));
        return (lh.max(font_size.0), bo.max((font_size.0 * 78) / 100));
    }
    let font_opt = if bold {
        cfg.bold_font.as_ref().or(cfg.regular_font.as_ref())
    } else {
        cfg.regular_font.as_ref()
    };
    if let Some(f) = font_opt {
        let lh = (font_size.0 * cfg.line_height_ratio_x64) >> 6;
        let bo = f
            .baseline_offset_q26(font_size)
            .min(lh - (font_size.0 >> 3));
        (lh.max(font_size.0), bo.max((font_size.0 * 78) / 100))
    } else {
        let lh = (font_size.0 * cfg.line_height_ratio_x64) >> 6;
        let bo = (font_size.0 * 82) / 100;
        (lh, bo)
    }
}

#[inline]
fn compute_line_metrics_for_style(
    font_size: FpPt,
    style: &ParagraphStyleSummary,
    cfg: &LayoutConfig,
) -> (i32, i32) {
    let (mut lh, bo) = compute_line_metrics(font_size, style.bold_heading, cfg);
    if let Some(mult) = style.line_spacing_multiple {
        if mult > 0.5 && mult < 5.0 {
            lh = ((lh as f32) * mult).round() as i32;
        }
    }
    (lh.max(font_size.0), bo)
}

fn tokenize_line_units(para: &str, mode: KoreanWrapMode) -> Vec<&str> {
    if para.is_empty() {
        return vec![""];
    }
    let mut units = Vec::new();
    let chars: Vec<(usize, char)> = para.char_indices().collect();
    let mut i = 0usize;

    while i < chars.len() {
        let start = chars[i].0;
        let ch = chars[i].1;
        if ch == ' ' {
            i += 1;
            let end = chars.get(i).map(|x| x.0).unwrap_or(para.len());
            units.push(&para[start..end]);
            continue;
        }
        match mode {
            KoreanWrapMode::KeepAllWordBoundary => {
                i += 1;
                while i < chars.len() && chars[i].1 != ' ' {
                    i += 1;
                }
                let end = chars.get(i).map(|x| x.0).unwrap_or(para.len());
                units.push(&para[start..end]);
            }
            KoreanWrapMode::CjkCharacterBoundary => {
                i += 1;
                while i < chars.len() && is_forbidden_line_start(chars[i].1) {
                    i += 1;
                }
                let end = chars.get(i).map(|x| x.0).unwrap_or(para.len());
                units.push(&para[start..end]);
            }
        }
    }
    units
}

fn shape_paragraph_memoized(
    display_text: &str,
    para_u16_base: u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> (CachedShapedParagraph, u64) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in display_text.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &style.id.0.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &avail_width.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= cfg.wrap_mode as u64;
    h = h.wrapping_mul(0x0100_0000_01b3);
    h ^= cfg.opentype_features.mask_u64;
    h = h.wrapping_mul(0x0100_0000_01b3);
    h ^= (cfg.use_knuth_plass as u64)
        | ((cfg.writing_mode as u64) << 2)
        | ((cfg.glyph_render_mode as u64) << 5);
    if let Some(sf) = cfg.active_shaping_face(style.bold_heading) {
        h ^= sf.fingerprint;
    }
    let fp = h.wrapping_mul(0x0100_0000_01b3);

    if let Some(hit) = cache.entries.get(&fp) {
        cache.hits += 1;
        let mut adjusted = hit.clone();
        if let Some(first) = adjusted.lines.first() {
            let delta = (para_u16_base as i64) - (first.1 as i64);
            if delta != 0 {
                for l in &mut adjusted.lines {
                    l.1 = ((l.1 as i64) + delta) as u32;
                    l.2 = ((l.2 as i64) + delta) as u32;
                }
                for sl in adjusted.shaped_lines.iter_mut().flatten() {
                    sl.shift_clusters_signed(delta);
                }
            }
        }
        return (adjusted, fp);
    }
    cache.misses += 1;

    let shaped = shape_paragraph_unmemoized(
        display_text,
        para_u16_base,
        avail_width,
        style,
        cfg,
        &mut cache.word_cache,
    );
    cache.entries.insert(fp, shaped.clone());
    (shaped, fp)
}

pub(crate) fn shape_paragraph_unmemoized(
    display_text: &str,
    para_u16_base: u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> CachedShapedParagraph {
    let font_fp = FpPt::from_f32(style.font_size_pt);
    let (mut line_h, mut baseline_off) = compute_line_metrics_for_style(font_fp, style, cfg);
    if display_text.chars().any(|c| (c as u32) >= 0x1F300) {
        let emoji_h = ((font_fp.0 as f32) * 1.48).round() as i32;
        if emoji_h > line_h {
            baseline_off += (emoji_h - line_h) / 2;
            line_h = emoji_h;
        }
    }
    let is_mono = style.font_family.contains("Menlo")
        || style.font_family.contains("Mono")
        || style.font_family.contains("Courier");

    if let Some((face_id, face)) = cfg.resolve_face_for_style(
        &style.font_family,
        style.bold_heading,
        style.italic,
        is_mono,
    ) {
        let ot_lines = shape_and_wrap_paragraph_opentype(
            display_text,
            para_u16_base,
            avail_width,
            font_fp,
            style.bold_heading,
            cfg.wrap_mode,
            cfg.use_knuth_plass,
            face,
            cfg.font_registry.as_ref(),
            face_id,
            &cfg.opentype_features,
            word_cache,
        );
        let mut lines = Vec::with_capacity(ot_lines.len());
        let mut shaped_lines = Vec::with_capacity(ot_lines.len());
        for (txt, u0, u1, w, sh) in ot_lines {
            lines.push((txt, u0, u1, w));
            shaped_lines.push(sh);
        }
        return CachedShapedParagraph {
            lines,
            shaped_lines,
            line_h,
            baseline_off,
        };
    }

    let tokens = tokenize_line_units(display_text, cfg.wrap_mode);
    let mut lines = Vec::new();
    let mut cur_str = String::new();
    let mut cur_u16_start = para_u16_base;
    let mut cur_u16_len = 0u32;
    let mut cur_width = 0i32;

    for tok in tokens {
        let tok_w: i32 = tok
            .chars()
            .map(|c| measure_char_q26(c, font_fp, style.bold_heading, cfg))
            .sum();
        let tok_u16 = tok.encode_utf16().count() as u32;

        if !cur_str.is_empty() && cur_width + tok_w > avail_width && tok != " " {
            let trimmed = cur_str.trim_end_matches(' ').to_string();
            let trimmed_w: i32 = trimmed
                .chars()
                .map(|c| measure_char_q26(c, font_fp, style.bold_heading, cfg))
                .sum();
            lines.push((
                trimmed,
                cur_u16_start,
                cur_u16_start + cur_u16_len,
                trimmed_w,
            ));
            cur_u16_start += cur_u16_len;
            cur_str.clear();
            cur_u16_len = 0;
            cur_width = 0;
        }

        if cur_str.is_empty() && tok == " " {
            cur_u16_start += tok_u16;
            continue;
        }

        if tok_w > avail_width && cur_str.is_empty() {
            for ch in tok.chars() {
                let cw = measure_char_q26(ch, font_fp, style.bold_heading, cfg);
                let cu = ch.len_utf16() as u32;
                if !cur_str.is_empty()
                    && cur_width + cw > avail_width
                    && !is_forbidden_line_start(ch)
                {
                    lines.push((
                        cur_str.clone(),
                        cur_u16_start,
                        cur_u16_start + cur_u16_len,
                        cur_width,
                    ));
                    cur_u16_start += cur_u16_len;
                    cur_str.clear();
                    cur_u16_len = 0;
                    cur_width = 0;
                }
                cur_str.push(ch);
                cur_u16_len += cu;
                cur_width += cw;
            }
        } else {
            cur_str.push_str(tok);
            cur_u16_len += tok_u16;
            cur_width += tok_w;
        }
    }

    if !cur_str.is_empty() || lines.is_empty() {
        lines.push((
            cur_str,
            cur_u16_start,
            cur_u16_start + cur_u16_len,
            cur_width,
        ));
    }

    let shaped_lines = vec![None; lines.len()];
    CachedShapedParagraph {
        lines,
        shaped_lines,
        line_h,
        baseline_off,
    }
}

#[allow(clippy::too_many_arguments)]
fn pack_single_line_from_tokens(
    tokens: &[&str],
    tok_idx: &mut usize,
    char_skip: &mut usize,
    cur_u16: &mut u32,
    avail_width: i32,
    font_fp: FpPt,
    bold: bool,
    cfg: &LayoutConfig,
) -> (String, u32, u32, i32) {
    while *tok_idx < tokens.len() && *char_skip == 0 && tokens[*tok_idx] == " " {
        *cur_u16 += tokens[*tok_idx].encode_utf16().count() as u32;
        *tok_idx += 1;
    }
    if *tok_idx >= tokens.len() {
        return (String::new(), *cur_u16, *cur_u16, 0);
    }

    let line_u16_start = *cur_u16;
    let mut cur_str = String::new();
    let mut cur_u16_len = 0u32;
    let mut cur_w = 0i32;

    while *tok_idx < tokens.len() {
        let tok = tokens[*tok_idx];
        if *char_skip > 0 {
            let chars: Vec<char> = tok.chars().collect();
            while *char_skip < chars.len() {
                let ch = chars[*char_skip];
                let cw = measure_char_q26(ch, font_fp, bold, cfg);
                let cu = ch.len_utf16() as u32;
                if !cur_str.is_empty() && cur_w + cw > avail_width && !is_forbidden_line_start(ch) {
                    *cur_u16 += cur_u16_len;
                    return (cur_str, line_u16_start, line_u16_start + cur_u16_len, cur_w);
                }
                cur_str.push(ch);
                cur_u16_len += cu;
                cur_w += cw;
                *char_skip += 1;
            }
            *char_skip = 0;
            *tok_idx += 1;
            continue;
        }

        let tok_w: i32 = tok
            .chars()
            .map(|c| measure_char_q26(c, font_fp, bold, cfg))
            .sum();
        let tok_u16 = tok.encode_utf16().count() as u32;

        if !cur_str.is_empty() && cur_w + tok_w > avail_width && tok != " " {
            break;
        }
        if cur_str.is_empty() && tok_w > avail_width {
            let chars: Vec<char> = tok.chars().collect();
            let mut idx_c = 0usize;
            while idx_c < chars.len() {
                let ch = chars[idx_c];
                let cw = measure_char_q26(ch, font_fp, bold, cfg);
                let cu = ch.len_utf16() as u32;
                if !cur_str.is_empty() && cur_w + cw > avail_width && !is_forbidden_line_start(ch) {
                    *char_skip = idx_c;
                    *cur_u16 += cur_u16_len;
                    return (cur_str, line_u16_start, line_u16_start + cur_u16_len, cur_w);
                }
                cur_str.push(ch);
                cur_u16_len += cu;
                cur_w += cw;
                idx_c += 1;
            }
            *tok_idx += 1;
            break;
        }

        cur_str.push_str(tok);
        cur_u16_len += tok_u16;
        cur_w += tok_w;
        *tok_idx += 1;
    }

    let trimmed = cur_str.trim_end_matches(' ').to_string();
    let trimmed_w: i32 = trimmed
        .chars()
        .map(|c| measure_char_q26(c, font_fp, bold, cfg))
        .sum();
    *cur_u16 += cur_u16_len;
    (
        trimmed,
        line_u16_start,
        line_u16_start + cur_u16_len,
        trimmed_w,
    )
}

fn format_cell_value(v: &CellValue, _col_w_pt: f32) -> String {
    match v {
        CellValue::Empty => String::new(),
        CellValue::Text(s) => s.replace('\n', " "),
        CellValue::Number(n) => {
            if (n.fract()).abs() < 1e-9 {
                format!("{:.0}", n)
            } else {
                format!("{:.2}", n)
            }
        }
        CellValue::Bool(b) => if *b { "예" } else { "아니오" }.to_string(),
    }
}

pub(crate) fn build_rendered_table_row(tbl: &PagesTable, r: u32, row_h: FpPt) -> RenderedTableRow {
    let is_hdr = r < tbl.header_rows;
    let mut cells = Vec::with_capacity(tbl.cols as usize);
    for c in 0..tbl.cols {
        let tc = tbl.get_cell(r, c);
        let cw = tbl.col_widths_pt.get(c as usize).copied().unwrap_or(140.0);
        let display = if let Some(fmt) = tbl.ext.formats.get(&(r, c)) {
            let cv = tbl
                .ext
                .typed_values
                .get(&(r, c))
                .cloned()
                .unwrap_or_else(|| tc.value.to_calc_value());
            fmt.format_value(&cv).text
        } else {
            format_cell_value(&tc.value, cw)
        };
        cells.push(RenderedTableCell {
            display,
            align: tc.align,
            bold: tc.bold || is_hdr,
            shaded: tc.shaded || (r >= tbl.header_rows && (r - tbl.header_rows) % 2 == 1),
            is_header: is_hdr,
        });
    }
    RenderedTableRow {
        height: row_h,
        cells,
    }
}

fn ensure_doc_metadata<'a>(
    doc: &mut PagesDocument,
    cache: &'a mut LayoutMemoCache,
) -> Result<&'a CachedDocMetadata, ModelError> {
    let key = (doc.body_storage_id, doc.meta_generation);
    let needs_load = match &cache.doc_meta {
        Some(m) => m.key != key,
        None => true,
    };
    if needs_load {
        let setup = doc.page_setup()?;
        let document_mode = doc.document_mode()?;
        let facing_pages = doc.facing_pages_spec()?;
        let section_masters = doc.resolved_section_masters()?;
        let linked_threads = doc.linked_thread_graph()?;
        let toc_definitions = doc.toc_definitions()?;
        let footnote_policy = doc.footnote_layout_policy()?;
        let break_policies = doc.paragraph_break_policies()?;
        let styles = doc.paragraph_styles()?;
        let char_styles = doc.character_styles()?;
        let list_styles = doc.list_styles()?;
        let column_styles = doc.column_styles()?;
        let floating_shapes = doc.floating_shapes()?;
        let drawable_scene = doc.drawable_scene()?;
        let budget_ce = SecurityBudget::strict_default();
        let (charts, _) = doc.evaluate_all_charts(&budget_ce)?;
        let tables = doc.tables()?;
        let equations = doc.equations()?;
        let images = doc.inline_images()?;
        let footnotes = doc.footnotes()?;
        let hyperlinks = doc.hyperlinks()?;
        let tracked_changes = doc.tracked_changes()?;
        let authors = doc.annotation_authors()?;
        let tracked_change_color_hex = authors
            .first()
            .filter(|a| (a.color.r as u16 + a.color.g as u16 + a.color.b as u16) > 120)
            .map(|a| {
                let r = ((a.color.r as u16 * 78) / 100) as u8;
                let g = ((a.color.g as u16 * 78) / 100) as u8;
                let b = ((a.color.b as u16 * 78) / 100) as u8;
                format!("#{:02x}{:02x}{:02x}", r, g, b)
            })
            .unwrap_or_else(|| "#b48b20".to_string());

        let budget = SecurityBudget::strict_default();
        let mut alpha_images = BTreeMap::new();
        fn collect_alpha_assets(
            nodes: &[DrawableNode],
            doc: &PagesDocument,
            budget: &SecurityBudget,
            out: &mut BTreeMap<String, RasterImage>,
        ) {
            for n in nodes {
                match &n.content {
                    DrawableContent::RasterMedia(media) => {
                        if matches!(n.wrap.fit_mode, WrapFitMode::AroundAlphaChannel { .. })
                            && !out.contains_key(&media.asset_name)
                        {
                            if let Some(raw) = doc.raw_media_bytes(&media.asset_name) {
                                if let Ok(dec) = decode_image(raw, budget) {
                                    out.insert(media.asset_name.clone(), dec);
                                }
                            }
                        }
                    }
                    DrawableContent::Group { children } => {
                        collect_alpha_assets(children, doc, budget, out);
                    }
                    _ => {}
                }
            }
        }
        collect_alpha_assets(&drawable_scene.nodes, doc, &budget, &mut alpha_images);

        let mut inline_image_uris = BTreeMap::new();
        for im in &images {
            if !inline_image_uris.contains_key(&im.file_name) {
                if let Some(raw) = doc.raw_media_bytes(&im.file_name) {
                    if let Some(uri) =
                        raw_bytes_to_svg_data_uri_fast(raw, &budget)
                            .ok()
                            .or_else(|| {
                                decode_image(raw, &budget)
                                    .ok()
                                    .and_then(|r| r.to_svg_data_uri().ok())
                            })
                    {
                        inline_image_uris.insert(im.file_name.clone(), uri);
                    }
                }
            }
        }

        let raw_media_assets = if drawable_scene.nodes.is_empty() && images.is_empty() {
            Arc::new(BTreeMap::new())
        } else {
            Arc::new(doc.package.raw_assets.clone())
        };

        let mut section_objects = BTreeMap::new();
        if let Some(slot) = doc.package.iwa_components.get_mut("Index/Document.iwa") {
            let objs = slot.ensure_decoded()?;
            for obj in objs {
                if let Ok(Some(sec_tuple)) = decode_section_object(obj) {
                    section_objects.insert(obj.id, sec_tuple);
                }
            }
        }

        let mut style_map = BTreeMap::new();
        for s in styles {
            style_map.insert(s.id, s);
        }
        cache.doc_meta = Some(CachedDocMetadata {
            key,
            setup,
            document_mode,
            facing_pages,
            section_masters,
            linked_threads,
            toc_definitions,
            footnote_policy,
            break_policies,
            style_map,
            char_styles,
            list_styles,
            column_styles,
            section_objects,
            floating_shapes,
            drawable_scene,
            alpha_images,
            inline_image_uris,
            raw_media_assets,
            tables,
            charts,
            equations,
            images,
            footnotes,
            hyperlinks,
            tracked_changes,
            tracked_change_color_hex,
        });
    }
    cache.doc_meta.as_ref().ok_or(ModelError::NotPagesDocument)
}

fn resolve_sections_for_snapshot(
    snap: &BodyStorageSnapshot,
    col_styles: &BTreeMap<ObjectId, ColumnStyleSummary>,
    sec_objs: &BTreeMap<ObjectId, (String, SectionStartKind, bool)>,
) -> Vec<PagesSection> {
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
        let (name, mut start_kind, inherit_hf) =
            sec_objs.get(&sec_id).cloned().unwrap_or_else(|| {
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
            background_color: None,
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
    out
}

#[allow(clippy::too_many_arguments)]
fn build_inline_segments_from_runs(
    l_text: &str,
    u_start: u32,
    active_style: &ParagraphStyleSummary,
    char_runs: &[StyleRun],
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    hyperlinks: &[HyperlinkSpan],
    tracked_changes: &[TrackedChangeSpan],
    tracked_change_color: &str,
    footnote_sup_ranges: &[(u32, u32)],
) -> Vec<InlineSegment> {
    let para_color_hex = active_style
        .text_color
        .map(|c| c.to_css_hex())
        .unwrap_or_else(|| "#000000".to_string());
    let para_bg_hex = active_style
        .background_color
        .filter(|c| !(c.r >= 250 && c.g >= 250 && c.b >= 250))
        .map(|c| c.to_css_hex());
    let para_family = if active_style.font_family.is_empty() {
        None
    } else {
        Some(active_style.font_family.clone())
    };
    let para_mono = active_style.font_family.contains("Menlo")
        || active_style.font_family.contains("Mono")
        || active_style.font_family.contains("Courier");

    if char_runs.is_empty()
        && hyperlinks.is_empty()
        && tracked_changes.is_empty()
        && footnote_sup_ranges.is_empty()
    {
        return vec![InlineSegment {
            text: l_text.to_string(),
            bold: active_style.bold_heading,
            italic: active_style.italic,
            underline: false,
            strikethrough: false,
            superscript: false,
            subscript: false,
            monospace: para_mono,
            font_family: para_family,
            font_size_override: None,
            color_hex: para_color_hex,
            background_hex: para_bg_hex,
        }];
    }
    let mut segments: Vec<InlineSegment> = Vec::new();
    let mut char_u16 = u_start;
    for ch in l_text.chars() {
        let cs = char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= char_u16)
            .and_then(|r| r.style_id)
            .and_then(|id| char_styles.get(&id));
        let in_link = hyperlinks
            .iter()
            .any(|h| char_u16 >= h.utf16_start && char_u16 < h.utf16_end);
        let tc = tracked_changes
            .iter()
            .find(|t| char_u16 >= t.utf16_start && char_u16 < t.utf16_end);
        let is_fn_sup = footnote_sup_ranges
            .iter()
            .any(|&(s0, s1)| char_u16 >= s0 && char_u16 < s1);

        let seg_bold = match cs.and_then(|c| c.bold_explicit) {
            Some(b) => b,
            None => active_style.bold_heading || cs.is_some_and(|c| c.bold),
        };
        let seg_italic = match cs.and_then(|c| c.italic_explicit) {
            Some(it) => it,
            None => active_style.italic || cs.is_some_and(|c| c.italic),
        };
        let seg_under = in_link || cs.is_some_and(|c| c.underline);
        let seg_strike = cs.is_some_and(|c| c.strikethru)
            || matches!(tc.map(|t| t.kind), Some(TrackedChangeKind::Deletion));
        let seg_sup = is_fn_sup || cs.is_some_and(|c| c.superscript);
        let seg_sub = !seg_sup && cs.is_some_and(|c| c.subscript);
        let seg_mono = cs.map_or(para_mono, |c| c.monospace || para_mono);
        let seg_family = cs
            .and_then(|c| c.font_family.clone())
            .or_else(|| para_family.clone());
        let seg_size_ov = cs.and_then(|c| c.font_size_pt).map(FpPt::from_f32);
        let seg_bg = cs
            .and_then(|c| c.background_color)
            .filter(|c| !(c.r >= 250 && c.g >= 250 && c.b >= 250))
            .map(|c| c.to_css_hex())
            .or_else(|| para_bg_hex.clone());
        let seg_color = if tc.is_some() {
            tracked_change_color.to_string()
        } else if in_link {
            "#0969da".to_string()
        } else if let Some(c) = cs.and_then(|x| x.color) {
            c.to_css_hex()
        } else {
            para_color_hex.clone()
        };

        if let Some(last) = segments.last_mut() {
            if last.bold == seg_bold
                && last.italic == seg_italic
                && last.underline == seg_under
                && last.strikethrough == seg_strike
                && last.superscript == seg_sup
                && last.subscript == seg_sub
                && last.monospace == seg_mono
                && last.font_family == seg_family
                && last.font_size_override == seg_size_ov
                && last.color_hex == seg_color
                && last.background_hex == seg_bg
            {
                last.text.push(ch);
            } else {
                segments.push(InlineSegment {
                    text: ch.to_string(),
                    bold: seg_bold,
                    italic: seg_italic,
                    underline: seg_under,
                    strikethrough: seg_strike,
                    superscript: seg_sup,
                    subscript: seg_sub,
                    monospace: seg_mono,
                    font_family: seg_family,
                    font_size_override: seg_size_ov,
                    color_hex: seg_color,
                    background_hex: seg_bg,
                });
            }
        } else {
            segments.push(InlineSegment {
                text: ch.to_string(),
                bold: seg_bold,
                italic: seg_italic,
                underline: seg_under,
                strikethrough: seg_strike,
                superscript: seg_sup,
                subscript: seg_sub,
                monospace: seg_mono,
                font_family: seg_family,
                font_size_override: seg_size_ov,
                color_hex: seg_color,
                background_hex: seg_bg,
            });
        }
        char_u16 += ch.len_utf16() as u32;
    }
    segments
}

pub(crate) fn fallback_para_style() -> ParagraphStyleSummary {
    ParagraphStyleSummary {
        id: ObjectId(0),
        name: "Fallback".to_string(),
        identifier: String::new(),
        parent: None,
        is_variation: false,
        alignment: TextAlignment::Left,
        keep_with_next: false,
        page_break_before: false,
        is_callout: false,
        heading_level: None,
        first_line_indent_pt: 0.0,
        left_indent_pt: 0.0,
        space_before_pt: 0.0,
        space_after_pt: 0.0,
        font_size_pt: 11.0,
        bold_heading: false,
        italic: false,
        font_family: "HelveticaNeue".to_string(),
        text_color: None,
        background_color: None,
        line_spacing_multiple: None,
        border_sides: 0,
        border_width_pt: 0.5,
        border_color: None,
        border_offset_pt: 0.0,
    }
}

fn floating_box_default_para_style() -> ParagraphStyleSummary {
    ParagraphStyleSummary {
        font_size_pt: 10.0,
        space_after_pt: 4.0,
        ..fallback_para_style()
    }
}

pub(crate) fn layout_floating_shape_box(
    shape: &FloatingShape,
    meta: &CachedDocMetadata,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> (PagePrimitive, FloatingHitRect) {
    let bx = FpPt::from_f32(shape.x_pt);
    let by = FpPt::from_f32(shape.y_pt);
    let bw = FpPt::from_f32(shape.width_pt);
    let bh = FpPt::from_f32(shape.height_pt);

    let pad_l = FpPt::from_f32(shape.padding_pt[0]).0;
    let pad_t = FpPt::from_f32(shape.padding_pt[1]).0;
    let pad_r = FpPt::from_f32(shape.padding_pt[2]).0;
    let pad_b = FpPt::from_f32(shape.padding_pt[3]).0;

    let inner_x0 = bx.0 + pad_l;
    let inner_y0 = by.0 + pad_t;
    let inner_w = (bw.0 - pad_l - pad_r).max(FpPt::SCALE * 16);
    let inner_h = (bh.0 - pad_t - pad_b).max(FpPt::SCALE * 12);

    let cols = shape
        .internal_columns
        .resolve_columns_q26(inner_w, FpPt::SCALE);
    let default_box_style = floating_box_default_para_style();

    let mut raw_shaped: Vec<(ParagraphStyleSummary, CachedShapedParagraph)> = Vec::new();
    let mut u16_cur = 0u32;
    let mut total_est_h = 0i32;

    let col0_w = cols.first().map(|c| c.1).unwrap_or(inner_w);
    for raw_p in shape.text.split(['\n', '\r']) {
        let p_len = raw_p.encode_utf16().count() as u32;
        let st = shape
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= u16_cur && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .and_then(|id| meta.style_map.get(&id))
            .cloned()
            .unwrap_or_else(|| default_box_style.clone());
        let clean: String = raw_p
            .chars()
            .filter(|&c| c != '\u{0005}' && c != SECTION_BREAK_CHAR)
            .map(|c| if c == '\u{00A0}' { ' ' } else { c })
            .collect();
        let shaped = shape_paragraph_unmemoized(&clean, u16_cur, col0_w, &st, cfg, word_cache);
        total_est_h += (shaped.lines.len() as i32) * shaped.line_h
            + FpPt::from_f32(st.space_before_pt + st.space_after_pt).0;
        raw_shaped.push((st, shaped));
        u16_cur += p_len + 1;
    }

    let n_cols = cols.len().max(1);
    let per_col_budget = if n_cols > 1 {
        ((total_est_h + (n_cols as i32) - 1) / (n_cols as i32)).min(inner_h)
    } else {
        inner_h
    };

    let mut lines: Vec<PositionedLine> = Vec::new();
    let mut line_hits: Vec<HitRect> = Vec::new();
    let mut col_idx = 0usize;
    let mut cur_y = inner_y0;
    let mut max_used_y = inner_y0;
    let max_clip_y = inner_y0 + inner_h;

    for (p_idx, (st, shaped)) in raw_shaped.iter().enumerate() {
        if p_idx > 0 && cur_y > inner_y0 {
            cur_y += FpPt::from_f32(st.space_before_pt).0;
        }
        let font_fp = FpPt::from_f32(st.font_size_pt);
        let color_hex = st
            .text_color
            .map(|c| c.to_css_hex())
            .unwrap_or_else(|| "#000000".to_string());

        for (l_idx, (l_text, u_start, u_end, l_w)) in shaped.lines.iter().enumerate() {
            let col_lim = if col_idx + 1 < n_cols {
                inner_y0 + per_col_budget
            } else {
                max_clip_y
            };
            if cur_y > inner_y0 && cur_y + shaped.line_h > col_lim {
                if col_idx + 1 < n_cols {
                    max_used_y = max_used_y.max(cur_y);
                    col_idx += 1;
                    cur_y = inner_y0;
                } else {
                    break;
                }
            }
            if cur_y + shaped.line_h > max_clip_y {
                break;
            }
            let (col_off_x, col_w) = cols[col_idx];
            let base_x = inner_x0 + col_off_x;
            let is_last = l_idx + 1 == shaped.lines.len();
            let line_align = if st.alignment == TextAlignment::Justified && is_last {
                TextAlignment::Left
            } else {
                st.alignment
            };
            let x = match line_align {
                TextAlignment::Right => FpPt(base_x + (col_w - *l_w).max(0)),
                TextAlignment::Center => FpPt(base_x + ((col_w - *l_w).max(0) / 2)),
                _ => FpPt(base_x),
            };
            let segments = build_inline_segments_from_runs(
                l_text,
                *u_start,
                st,
                &shape.char_runs,
                &meta.char_styles,
                &[],
                &[],
                &meta.tracked_change_color_hex,
                &[],
            );
            lines.push(PositionedLine {
                text: l_text.clone(),
                utf16_start: *u_start,
                utf16_end: *u_end,
                x,
                y: FpPt(cur_y),
                baseline_y: FpPt(cur_y + shaped.baseline_off),
                width: FpPt(*l_w),
                target_width: FpPt(col_w),
                height: FpPt(shaped.line_h),
                font_size: font_fp,
                alignment: line_align,
                bold: st.bold_heading,
                italic: st.italic,
                underline: false,
                color_hex: color_hex.clone(),
                font_family: st.font_family.clone(),
                tracked_change_bar_hex: None,
                list_marker: None,
                segments,
                shaped: shaped.shaped_lines.get(l_idx).cloned().flatten(),
            });
            line_hits.push(HitRect {
                utf16_start: *u_start,
                utf16_end: *u_end,
                x,
                y: FpPt(cur_y),
                width: FpPt((*l_w).max(FpPt::SCALE * 6)),
                height: FpPt(shaped.line_h),
            });
            cur_y += shaped.line_h;
            max_used_y = max_used_y.max(cur_y);
        }
        cur_y += FpPt::from_f32(st.space_after_pt).0;
    }

    let used_h = (max_used_y - inner_y0).clamp(0, inner_h);
    let dy = match shape.vertical_align {
        VerticalTextAlign::Top => 0,
        VerticalTextAlign::Middle => (inner_h - used_h) / 2,
        VerticalTextAlign::Bottom => inner_h - used_h,
    };
    if dy > 0 {
        for ln in &mut lines {
            ln.y = FpPt(ln.y.0 + dy);
            ln.baseline_y = FpPt(ln.baseline_y.0 + dy);
        }
        for hr in &mut line_hits {
            hr.y = FpPt(hr.y.0 + dy);
        }
    }

    let prim = PagePrimitive::FloatingShapeBox {
        shape_id: shape.shape_id,
        x: bx,
        y: by,
        width: bw,
        height: bh,
        corner_radius: FpPt::from_f32(shape.corner_radius_pt),
        fill_hex: shape.fill_color.map(|c| c.to_css_hex()),
        stroke_hex: shape.stroke_color.map(|c| c.to_css_hex()),
        stroke_width: FpPt::from_f32(shape.stroke_width_pt),
        has_shadow: shape.has_shadow,
        lines,
    };
    let fhit = FloatingHitRect {
        shape_id: shape.shape_id,
        x: bx,
        y: by,
        width: bw,
        height: bh,
        z_order: shape.z_order,
        line_hits,
    };
    (prim, fhit)
}

pub fn try_fast_single_block_relayout_in_place(
    doc: &mut PagesDocument,
    snap: &BodyStorageSnapshot,
    dirty_bits: &DirtyBitSet,
    scene: &mut SceneGraph,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> Result<bool, ModelError> {
    if cfg.writing_mode.is_vertical() || dirty_bits.count_ones() != 1 {
        return Ok(false);
    }
    let dirty_idx = dirty_bits.iter_ones().next().unwrap_or(0) as usize;
    let _ = ensure_doc_metadata(doc, cache)?;
    {
        let meta = cache
            .doc_meta
            .as_ref()
            .ok_or(ModelError::NotPagesDocument)?;
        if meta.document_mode != DocumentMode::WordProcessing
            || meta.facing_pages.enabled
            || !meta.linked_threads.is_empty()
            || !meta.toc_definitions.is_empty()
            || !meta.floating_shapes.is_empty()
        {
            return Ok(false);
        }
        if snap.column_runs.len() > 1 || snap.section_runs.len() > 1 {
            return Ok(false);
        }
        if let Some(cid) = snap.column_runs.first().and_then(|r| r.style_id) {
            if let Some(cs) = meta.column_styles.get(&cid) {
                if cs.columns.column_count() > 1 {
                    return Ok(false);
                }
            }
        }
    }

    let mut cur_u16 = 0u32;
    let mut target_para: Option<&str> = None;
    let mut total_paras = 0usize;
    let mut dirty_u16_base = 0u32;
    let mut dirty_u16_end = 0u32;

    for (idx, raw_p) in snap.text.split(['\n', '\r']).enumerate() {
        let len_u16 = raw_p.encode_utf16().count() as u32;
        if idx == dirty_idx {
            target_para = Some(raw_p);
            dirty_u16_base = cur_u16;
            dirty_u16_end = cur_u16 + len_u16;
        }
        cur_u16 += len_u16 + 1;
        total_paras = idx + 1;
    }
    if total_paras != scene.block_metrics.len() {
        return Ok(false);
    }
    let raw_para = match target_para {
        Some(p) => p,
        None => return Ok(false),
    };
    if raw_para.contains(OBJECT_REPLACEMENT_CHAR) || raw_para.contains(SECTION_BREAK_CHAR) {
        return Ok(false);
    }

    let (old_page_idx, old_line_start, old_line_cnt, old_u16_max) = match scene
        .block_metrics
        .get(dirty_idx)
    {
        Some(m) if m.line_count > 0 => (m.page_index, m.line_start_idx, m.line_count, m.utf16_max),
        _ => return Ok(false),
    };
    let page_lines_len = match scene.pages.get(old_page_idx) {
        Some(p) => p.lines.len(),
        None => return Ok(false),
    };
    if old_line_start + old_line_cnt > page_lines_len {
        return Ok(false);
    }

    let (active_style, left_m, left_indent, avail_w) = {
        let meta = cache
            .doc_meta
            .as_ref()
            .ok_or(ModelError::NotPagesDocument)?;
        let active_style = snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= dirty_u16_base && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .and_then(|id| meta.style_map.get(&id))
            .cloned()
            .unwrap_or_else(fallback_para_style);
        if active_style.is_callout || active_style.page_break_before {
            return Ok(false);
        }
        let active_list_kind = snap
            .list_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= dirty_u16_base)
            .and_then(|r| r.style_id)
            .and_then(|id| meta.list_styles.get(&id).copied())
            .unwrap_or(ListKind::None);
        if active_list_kind != ListKind::None {
            return Ok(false);
        }
        let page_w = FpPt::from_f32(meta.setup.page_width_pt);
        let left_m = FpPt::from_f32(meta.setup.left_margin_pt);
        let right_m = FpPt::from_f32(meta.setup.right_margin_pt);
        let base_avail_w = (page_w.0 - left_m.0 - right_m.0).max(FpPt::SCALE * 40);
        let left_indent = FpPt::from_f32(active_style.left_indent_pt).0;
        let avail_w = (base_avail_w - left_indent).max(FpPt::SCALE * 40);
        (active_style, left_m, left_indent, avail_w)
    };

    let clean_para: String = raw_para
        .chars()
        .filter(|&c| c != '\u{0005}' && c != SECTION_BREAK_CHAR)
        .map(|c| if c == '\u{00A0}' { ' ' } else { c })
        .collect();
    let (shaped, fp) = shape_paragraph_memoized(
        &clean_para,
        dirty_u16_base,
        avail_w,
        &active_style,
        cfg,
        cache,
    );

    if shaped.lines.len() != old_line_cnt {
        return Ok(false);
    }

    let u16_delta = (dirty_u16_end as i64) - (old_u16_max as i64);
    let page_mut = &mut scene.pages[old_page_idx];
    let font_fp = FpPt::from_f32(active_style.font_size_pt);
    let color_hex = active_style
        .text_color
        .map(|c| c.to_css_hex())
        .unwrap_or_else(|| "#000000".to_string());
    let meta = cache
        .doc_meta
        .as_ref()
        .ok_or(ModelError::NotPagesDocument)?;

    for (l_idx, (l_text, u_start, u_end, l_w)) in shaped.lines.iter().enumerate() {
        let slot_idx = old_line_start + l_idx;
        let old_y = page_mut.lines[slot_idx].y;
        let is_last_line = l_idx + 1 == shaped.lines.len();
        let line_align = if active_style.alignment == TextAlignment::Justified && is_last_line {
            TextAlignment::Left
        } else {
            active_style.alignment
        };
        let x = match line_align {
            TextAlignment::Right => FpPt(left_m.0 + left_indent + (avail_w - *l_w).max(0)),
            TextAlignment::Center => FpPt(left_m.0 + left_indent + ((avail_w - *l_w).max(0) / 2)),
            _ => FpPt(left_m.0 + left_indent),
        };
        let segments = build_inline_segments_from_runs(
            l_text,
            *u_start,
            &active_style,
            &snap.char_runs,
            &meta.char_styles,
            &meta.hyperlinks,
            &meta.tracked_changes,
            &meta.tracked_change_color_hex,
            &[],
        );
        let has_tc = meta
            .tracked_changes
            .iter()
            .any(|t| *u_end > t.utf16_start && *u_start < t.utf16_end);
        page_mut.lines[slot_idx] = PositionedLine {
            text: l_text.clone(),
            utf16_start: *u_start,
            utf16_end: *u_end,
            x,
            y: old_y,
            baseline_y: FpPt(old_y.0 + shaped.baseline_off),
            width: FpPt(*l_w),
            target_width: FpPt(avail_w),
            height: FpPt(shaped.line_h),
            font_size: font_fp,
            alignment: line_align,
            bold: active_style.bold_heading,
            italic: active_style.italic,
            underline: false,
            color_hex: color_hex.clone(),
            font_family: active_style.font_family.clone(),
            tracked_change_bar_hex: if has_tc {
                Some(meta.tracked_change_color_hex.clone())
            } else {
                None
            },
            list_marker: None,
            segments,
            shaped: shaped.shaped_lines.get(l_idx).cloned().flatten(),
        };
        if slot_idx < page_mut.hit_rects.len() {
            page_mut.hit_rects[slot_idx] = HitRect {
                utf16_start: *u_start,
                utf16_end: *u_end,
                x,
                y: old_y,
                width: FpPt((*l_w).max(FpPt::SCALE * 8)),
                height: FpPt(shaped.line_h),
            };
        }
    }

    scene.block_metrics[dirty_idx].utf16_max = dirty_u16_end;
    scene.block_metrics[dirty_idx].fingerprint = fp;

    if u16_delta != 0 {
        for bm in scene.block_metrics.iter_mut().skip(dirty_idx + 1) {
            bm.utf16_min = ((bm.utf16_min as i64) + u16_delta) as u32;
            bm.utf16_max = ((bm.utf16_max as i64) + u16_delta) as u32;
        }
    }

    if let Some(slot) = scene.page_digests_fnv64.get_mut(old_page_idx) {
        *slot = compute_single_page_digest_fnv64(&scene.pages[old_page_idx]);
    }

    cache.hits += total_paras.saturating_sub(1);
    cache.fast_patch_hits += 1;
    Ok(true)
}

pub fn paginate_document(
    doc: &mut PagesDocument,
    cfg: &LayoutConfig,
) -> Result<SceneGraph, ModelError> {
    let mut cache = LayoutMemoCache::default();
    paginate_document_cached(doc, cfg, &mut cache)
}

pub fn paginate_document_cached(
    doc: &mut PagesDocument,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> Result<SceneGraph, ModelError> {
    let snap = doc.read_body_snapshot()?;
    paginate_snapshot_cached(doc, &snap, cfg, cache)
}

fn emit_column_rules_if_needed(
    prims: &mut Vec<PagePrimitive>,
    show_rule: bool,
    left_m: i32,
    cols_geom: &[(i32, i32)],
    y_top: i32,
    y_bottom: i32,
) {
    if !show_rule || cols_geom.len() <= 1 || y_bottom <= y_top {
        return;
    }
    for i in 0..(cols_geom.len() - 1) {
        let c0_right = left_m + cols_geom[i].0 + cols_geom[i].1;
        let c1_left = left_m + cols_geom[i + 1].0;
        let mid_x = (c0_right + c1_left) / 2;
        prims.push(PagePrimitive::ColumnRule {
            x: FpPt(mid_x),
            y_top: FpPt(y_top),
            y_bottom: FpPt(y_bottom),
        });
    }
}

pub fn paginate_snapshot_cached(
    doc: &mut PagesDocument,
    snap: &BodyStorageSnapshot,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> Result<SceneGraph, ModelError> {
    let _ = ensure_doc_metadata(doc, cache)?;
    let meta = cache.doc_meta.take().ok_or(ModelError::NotPagesDocument)?;
    let setup = &meta.setup;
    let fallback_style = fallback_para_style();

    let page_w = FpPt::from_f32(setup.page_width_pt);
    let page_h = FpPt::from_f32(setup.page_height_pt);
    let left_m = FpPt::from_f32(setup.left_margin_pt);
    let right_m = FpPt::from_f32(setup.right_margin_pt);
    let top_m = FpPt::from_f32(setup.top_margin_pt);
    let bot_m = FpPt::from_f32(setup.bottom_margin_pt);
    let header_y = FpPt::from_f32(setup.header_margin_pt);
    let footer_y = FpPt(page_h.0 - FpPt::from_f32(setup.footer_margin_pt).0);

    if cfg.writing_mode.is_vertical() && cfg.active_shaping_face(false).is_some() {
        let clean_vertical: String = snap
            .text
            .chars()
            .filter(|&c| c != '\u{0005}' && c != SECTION_BREAK_CHAR && c != OBJECT_REPLACEMENT_CHAR)
            .collect();
        let total_u16 = snap.text.encode_utf16().count() as u32;
        let prim = PagePrimitive::VerticalTextFlow {
            text: clean_vertical,
            font_size: FpPt::from_f32(12.0),
            top_margin: top_m,
            bottom_margin: bot_m,
            mode: cfg.writing_mode,
        };
        let mut p = PageScene {
            page_number: 1,
            width: page_w,
            height: page_h,
            left_margin: left_m,
            right_margin: right_m,
            header_y,
            footer_y,
            header_resolved: setup
                .header_text
                .replace("{page}", "1")
                .replace("{pages}", "1"),
            footer_resolved: setup
                .footer_text
                .replace("{page}", "1")
                .replace("{pages}", "1"),
            primitives: vec![prim],
            lines: Vec::new(),
            hit_rects: Vec::new(),
            floating_hit_rects: Vec::new(),
            shaping_face: cfg.active_shaping_face(false).cloned(),
            bold_shaping_face: cfg.bold_shaping_face.clone(),
            font_registry: cfg.font_registry.clone(),
            glyph_render_mode: cfg.glyph_render_mode,
            drawable_scene: meta.drawable_scene.clone(),
            raw_media_assets: meta.raw_media_assets.clone(),
            master_info: None,
            canvas_background_hex: None,
        };
        p.hit_rects.push(HitRect {
            utf16_start: 0,
            utf16_end: total_u16,
            x: left_m,
            y: top_m,
            width: FpPt((page_w.0 - left_m.0 - right_m.0).max(64)),
            height: FpPt((page_h.0 - top_m.0 - bot_m.0).max(64)),
        });
        let doc_mode = meta.document_mode;
        let facing_spec = meta.facing_pages.clone();
        let digests = vec![compute_single_page_digest_fnv64(&p)];
        cache.doc_meta = Some(meta);
        return Ok(SceneGraph {
            pages: vec![p],
            block_metrics: vec![BlockLayoutMetric {
                block_index: 0,
                utf16_min: 0,
                utf16_max: total_u16,
                page_index: 0,
                section_index: 0,
                column_index: 0,
                line_start_idx: 0,
                line_count: 0,
                x_left: left_m,
                x_right: FpPt(page_w.0 - right_m.0),
                y_top: top_m,
                y_bottom: FpPt(page_h.0 - bot_m.0),
                fingerprint: 0x5645_5254,
            }],
            floating_metrics: Vec::new(),
            document_mode: doc_mode,
            facing_pages: facing_spec,
            thread_layout: LinkedThreadLayoutResult::default(),
            toc_entries: Vec::new(),
            toc_report: TocConvergenceReport::default(),
            page_digests_fnv64: digests,
        });
    }

    let sections = resolve_sections_for_snapshot(snap, &meta.column_styles, &meta.section_objects);

    if meta.document_mode == DocumentMode::PageLayout {
        let res = paginate_page_layout_mode(snap, &sections, &meta, cfg, &mut cache.word_cache);
        cache.doc_meta = Some(meta);
        return res;
    }

    let mut table_by_u16: BTreeMap<u32, &PagesTable> = BTreeMap::new();
    for t in &meta.tables {
        if t.ext.floating_pos_pt.is_none() {
            table_by_u16.insert(t.anchor_utf16, t);
        }
    }
    let mut image_by_u16: BTreeMap<u32, &InlineImage> = BTreeMap::new();
    for im in &meta.images {
        image_by_u16.insert(im.anchor_utf16, im);
    }
    let mut chart_by_u16: BTreeMap<u32, &PagesChart> = BTreeMap::new();
    for ch in &meta.charts {
        if let ShapeAnchor::TextAnchored { anchor_utf16, .. } = ch.anchor {
            chart_by_u16.insert(anchor_utf16, ch);
        }
    }
    let mut equation_by_u16: BTreeMap<u32, &PagesEquation> = BTreeMap::new();
    for eq in &meta.equations {
        if let ShapeAnchor::TextAnchored { anchor_utf16, .. } = eq.anchor {
            equation_by_u16.insert(anchor_utf16, eq);
        }
    }
    let mut footnote_by_u16: BTreeMap<u32, &FootnoteEntry> = BTreeMap::new();
    for fn_ent in &meta.footnotes {
        footnote_by_u16.insert(fn_ent.anchor_utf16, fn_ent);
    }
    let mut anchored_shapes_by_u16: BTreeMap<u32, Vec<&FloatingShape>> = BTreeMap::new();
    for sh in &meta.floating_shapes {
        if let ShapeAnchor::TextAnchored { anchor_utf16, .. } = sh.anchor {
            anchored_shapes_by_u16
                .entry(anchor_utf16)
                .or_default()
                .push(sh);
        }
    }

    let base_avail_w = (page_w.0 - left_m.0 - right_m.0).max(FpPt::SCALE * 40);
    let base_max_y = (page_h.0 - bot_m.0).max(top_m.0 + FpPt::SCALE * 60);

    let raw_paras: Vec<&str> = snap.text.split(['\n', '\r']).collect();
    let mut sec_est_heights: Vec<i32> = vec![0; sections.len()];
    {
        let mut scan_u16 = 0u32;
        for &rp in &raw_paras {
            let plen = rp.encode_utf16().count() as u32;
            let s_idx = sections
                .iter()
                .enumerate()
                .rev()
                .find(|(_, s)| scan_u16 >= s.utf16_start)
                .map(|(i, _)| i)
                .unwrap_or(0);
            let n_cols = sections[s_idx].columns.column_count();
            if n_cols > 1 && rp != "\u{0004}" {
                let cols_g = sections[s_idx]
                    .columns
                    .resolve_columns_q26(base_avail_w, FpPt::SCALE);
                let col_w = cols_g.first().map(|c| c.1).unwrap_or(base_avail_w);
                let st = snap
                    .para_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= scan_u16 && r.style_id.is_some())
                    .and_then(|r| r.style_id)
                    .and_then(|id| meta.style_map.get(&id))
                    .unwrap_or(&fallback_style);
                let font_fp = FpPt::from_f32(st.font_size_pt);
                let (lh, _) = compute_line_metrics(font_fp, st.bold_heading, cfg);
                let approx_w: i32 = rp
                    .chars()
                    .map(|c| measure_char_q26(c, font_fp, st.bold_heading, cfg))
                    .sum();
                let est_lines = ((approx_w.max(1) + col_w - 1) / col_w.max(64)).max(1);
                sec_est_heights[s_idx] +=
                    est_lines * lh + FpPt::from_f32(st.space_before_pt + st.space_after_pt).0;
            }
            scan_u16 += plen + 1;
        }
    }

    let mut pages: Vec<PageScene> = Vec::new();
    let mut block_metrics: Vec<BlockLayoutMetric> = Vec::new();
    let mut anchored_shape_pages: BTreeMap<ObjectId, usize> = BTreeMap::new();

    let mut cur_prims: Vec<PagePrimitive> = Vec::new();
    let mut cur_lines: Vec<PositionedLine> = Vec::new();
    let mut cur_hits: Vec<HitRect> = Vec::new();
    let mut cur_footnotes: Vec<FootnoteEntry> = Vec::new();
    let mut cur_wrap_grid = FloatingWrapBitGrid::from_page_shapes_and_drawables(
        0,
        &meta.floating_shapes,
        &meta.drawable_scene,
        &meta.alpha_images,
        FpPt::SCALE,
    );

    let mut active_sec_idx = 0usize;
    let mut cols_geom = sections[0]
        .columns
        .resolve_columns_q26(base_avail_w, FpPt::SCALE);
    let mut cur_col = 0usize;
    let mut sec_band_top_y = top_m.0;
    let mut cur_y = top_m.0;
    let mut col_max_y = top_m.0;
    let mut sec_remaining_h = sec_est_heights[0];

    let fn_font = FpPt::from_f32(9.0);
    let fn_line_h = FpPt::from_f32(12.5).0;
    let fn_sep_pad = FpPt::from_f32(12.0).0;
    let fn_measure_style = ParagraphStyleSummary {
        font_size_pt: 9.0,
        space_after_pt: 2.0,
        ..fallback_para_style()
    };

    let measure_footnotes_reserve = |existing: &[FootnoteEntry],
                                     pending: &[FootnoteEntry],
                                     word_cache: &mut ShapingWordCache|
     -> i32 {
        if existing.is_empty() && pending.is_empty() {
            return 0;
        }
        let mut total_lines = 0i32;
        for f in existing.iter().chain(pending.iter()) {
            let label = format!("{} {}", f.number, f.text);
            let sh = shape_paragraph_unmemoized(
                &label,
                f.anchor_utf16,
                base_avail_w,
                &fn_measure_style,
                cfg,
                word_cache,
            );
            total_lines += (sh.lines.len() as i32).max(1);
        }
        total_lines * fn_line_h + fn_sep_pad + FpPt::from_f32(4.0).0
    };

    let flush_page = |pages: &mut Vec<PageScene>,
                      prims: &mut Vec<PagePrimitive>,
                      lines: &mut Vec<PositionedLine>,
                      hits: &mut Vec<HitRect>,
                      page_fns: &mut Vec<FootnoteEntry>,
                      wrap_grid: &mut FloatingWrapBitGrid,
                      word_cache: &mut ShapingWordCache| {
        if !page_fns.is_empty() {
            let fn_style = ParagraphStyleSummary {
                font_size_pt: 9.0,
                space_after_pt: 2.0,
                ..fallback_para_style()
            };
            let mut shaped_fns = Vec::new();
            let mut total_fn_lines = 0i32;
            for f in page_fns.drain(..) {
                let num_str = format!("{}", f.number);
                let label = format!("{} {}", num_str, f.text);
                let sh = shape_paragraph_unmemoized(
                    &label,
                    f.anchor_utf16,
                    base_avail_w,
                    &fn_style,
                    cfg,
                    word_cache,
                );
                total_fn_lines += (sh.lines.len() as i32).max(1);
                shaped_fns.push((f.anchor_utf16, num_str, sh));
            }
            let fn_total_h = total_fn_lines.max(1) * fn_line_h;
            let sep_y = base_max_y - fn_total_h - (fn_sep_pad / 2);
            prims.push(PagePrimitive::FootnoteSeparator {
                x: left_m,
                y: FpPt(sep_y),
                width: FpPt(base_avail_w / 3),
            });
            let mut fy = base_max_y - fn_total_h + FpPt::from_f32(9.0).0;
            for (anc, num_str, sh) in shaped_fns {
                for (li, (lt, _, _, lw)) in sh.lines.into_iter().enumerate() {
                    let segs = if li == 0 && lt.starts_with(&num_str) {
                        let rest = lt[num_str.len()..].to_string();
                        let mut v = vec![InlineSegment {
                            text: num_str.clone(),
                            bold: false,
                            italic: false,
                            underline: false,
                            strikethrough: false,
                            superscript: true,
                            subscript: false,
                            monospace: false,
                            font_family: Some("HelveticaNeue".to_string()),
                            font_size_override: None,
                            color_hex: "#000000".to_string(),
                            background_hex: None,
                        }];
                        if !rest.is_empty() {
                            v.push(InlineSegment::plain(
                                rest,
                                false,
                                false,
                                false,
                                "#000000".to_string(),
                            ));
                        }
                        v
                    } else {
                        vec![InlineSegment::plain(
                            lt.clone(),
                            false,
                            false,
                            false,
                            "#000000".to_string(),
                        )]
                    };
                    lines.push(PositionedLine {
                        text: lt,
                        utf16_start: anc,
                        utf16_end: anc + 1,
                        x: left_m,
                        y: FpPt(fy - FpPt::from_f32(9.0).0),
                        baseline_y: FpPt(fy),
                        width: FpPt(lw),
                        target_width: FpPt(base_avail_w),
                        height: FpPt(fn_line_h),
                        font_size: fn_font,
                        alignment: TextAlignment::Left,
                        bold: false,
                        italic: false,
                        underline: false,
                        color_hex: "#000000".to_string(),
                        font_family: "HelveticaNeue".to_string(),
                        tracked_change_bar_hex: None,
                        list_marker: None,
                        segments: segs,
                        shaped: None,
                    });
                    fy += fn_line_h;
                }
            }
        }
        let next_p_idx = pages.len();
        let (_, eff_left_m, eff_right_m, _, _) =
            horizontal_margins_for_page(next_p_idx, setup, &meta.facing_pages);
        let dx_mirror = eff_left_m.0 - left_m.0;
        let mut page_prims = std::mem::take(prims);
        let mut page_lines = std::mem::take(lines);
        let mut page_hits = std::mem::take(hits);
        if dx_mirror != 0 {
            for ln in &mut page_lines {
                ln.x = FpPt(ln.x.0 + dx_mirror);
            }
            for hr in &mut page_hits {
                hr.x = FpPt(hr.x.0 + dx_mirror);
            }
            for pr in &mut page_prims {
                match pr {
                    PagePrimitive::CalloutBox { x, .. }
                    | PagePrimitive::ColumnRule { x, .. }
                    | PagePrimitive::TableSlice { x, .. }
                    | PagePrimitive::ImageBox { x, .. }
                    | PagePrimitive::FootnoteSeparator { x, .. }
                    | PagePrimitive::HorizontalRule { x, .. }
                    | PagePrimitive::VectorChartBox { x, .. }
                    | PagePrimitive::EquationBox { x, .. } => {
                        *x = FpPt(x.0 + dx_mirror);
                    }
                    _ => {}
                }
            }
        }
        pages.push(PageScene {
            page_number: next_p_idx + 1,
            width: page_w,
            height: page_h,
            left_margin: eff_left_m,
            right_margin: eff_right_m,
            header_y,
            footer_y,
            header_resolved: String::new(),
            footer_resolved: String::new(),
            primitives: page_prims,
            lines: page_lines,
            hit_rects: page_hits,
            floating_hit_rects: Vec::new(),
            shaping_face: cfg.active_shaping_face(false).cloned(),
            bold_shaping_face: cfg.bold_shaping_face.clone(),
            font_registry: cfg.font_registry.clone(),
            glyph_render_mode: cfg.glyph_render_mode,
            drawable_scene: meta.drawable_scene.clone(),
            raw_media_assets: meta.raw_media_assets.clone(),
            master_info: None,
            canvas_background_hex: None,
        });
        *wrap_grid = FloatingWrapBitGrid::from_page_shapes_and_drawables(
            pages.len(),
            &meta.floating_shapes,
            &meta.drawable_scene,
            &meta.alpha_images,
            FpPt::SCALE,
        );
    };

    let mut u16_cursor = 0u32;
    let mut list_counter = 1u32;

    for (b_idx, &raw_para) in raw_paras.iter().enumerate() {
        let para_u16_len = raw_para.encode_utf16().count() as u32;
        let para_u16_end = u16_cursor + para_u16_len;

        let target_sec_idx = sections
            .iter()
            .enumerate()
            .rev()
            .find(|(_, s)| u16_cursor >= s.utf16_start)
            .map(|(i, _)| i)
            .unwrap_or(0);

        if target_sec_idx != active_sec_idx {
            col_max_y = col_max_y.max(cur_y);
            emit_column_rules_if_needed(
                &mut cur_prims,
                sections[active_sec_idx].show_column_rule,
                left_m.0,
                &cols_geom,
                sec_band_top_y,
                col_max_y,
            );
            active_sec_idx = target_sec_idx;
            cols_geom = sections[active_sec_idx]
                .columns
                .resolve_columns_q26(base_avail_w, FpPt::SCALE);
            sec_remaining_h = sec_est_heights[active_sec_idx];
            cur_col = 0;

            match sections[active_sec_idx].start_kind {
                SectionStartKind::ContinuousSamePage => {
                    let next_top = if !cur_lines.is_empty() || !cur_prims.is_empty() {
                        col_max_y + FpPt::from_f32(8.0).0
                    } else {
                        top_m.0
                    };
                    if next_top + FpPt::from_f32(28.0).0 > base_max_y {
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                        );
                        sec_band_top_y = top_m.0;
                    } else {
                        sec_band_top_y = next_top;
                    }
                    cur_y = sec_band_top_y;
                    col_max_y = sec_band_top_y;
                }
                SectionStartKind::NextPage
                | SectionStartKind::OddPage
                | SectionStartKind::EvenPage => {
                    if !cur_lines.is_empty() || !cur_prims.is_empty() {
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                        );
                    }
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
            }
        }

        if raw_para == "\u{0004}" {
            let (col_rel_x, col_w) = cols_geom[cur_col];
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: FpPt(left_m.0 + col_rel_x),
                x_right: FpPt(left_m.0 + col_rel_x + col_w),
                y_top: FpPt(cur_y),
                y_bottom: FpPt(cur_y),
                fingerprint: 0x0004,
            });
            u16_cursor = para_u16_end + 1;
            continue;
        }

        let trimmed_att = raw_para.trim_matches(|c: char| {
            c == ' ' || c == '\t' || c == '\u{0005}' || c == SECTION_BREAK_CHAR
        });
        if trimmed_att == "\u{FFFC}" {
            let att_offset = u16_cursor
                + (raw_para
                    .chars()
                    .take_while(|&c| c != OBJECT_REPLACEMENT_CHAR)
                    .map(|c| c.len_utf16() as u32)
                    .sum::<u32>());

            if let Some(sh_list) = anchored_shapes_by_u16.get(&att_offset) {
                for &sh in sh_list {
                    anchored_shape_pages.insert(sh.shape_id, pages.len());
                    cur_wrap_grid.insert_shape(sh, FpPt::SCALE);
                }
                let (col_rel_x, col_w) = cols_geom[cur_col];
                block_metrics.push(BlockLayoutMetric {
                    block_index: b_idx,
                    utf16_min: u16_cursor,
                    utf16_max: para_u16_end,
                    page_index: pages.len(),
                    section_index: active_sec_idx,
                    column_index: cur_col,
                    line_start_idx: cur_lines.len(),
                    line_count: 0,
                    x_left: FpPt(left_m.0 + col_rel_x),
                    x_right: FpPt(left_m.0 + col_rel_x + col_w),
                    y_top: FpPt(cur_y),
                    y_bottom: FpPt(cur_y),
                    fingerprint: sh_list[0].shape_id.0,
                });
                u16_cursor = para_u16_end + 1;
                continue;
            }

            if let Some(tbl) = table_by_u16.get(&att_offset) {
                let (col_rel_x, col_w) = cols_geom[cur_col];
                let col_x = FpPt(left_m.0 + col_rel_x);
                let row_h = FpPt::from_f32(tbl.default_row_height_pt.max(20.0));
                let col_widths: Vec<FpPt> = tbl
                    .col_widths_pt
                    .iter()
                    .map(|&w| FpPt::from_f32(w))
                    .collect();
                let mut slice_rows: Vec<RenderedTableRow> = Vec::new();
                let mut slice_y = cur_y + FpPt::from_f32(4.0).0;
                cur_y = slice_y;
                let block_top = cur_y;

                for r in 0..tbl.rows {
                    let fn_reserve =
                        measure_footnotes_reserve(&cur_footnotes, &[], &mut cache.word_cache);
                    if (!cur_lines.is_empty() || !slice_rows.is_empty())
                        && cur_y + row_h.0 > base_max_y - fn_reserve
                    {
                        if !slice_rows.is_empty() {
                            cur_prims.push(PagePrimitive::TableSlice {
                                x: col_x,
                                y: FpPt(slice_y),
                                col_widths: col_widths.clone(),
                                rows: std::mem::take(&mut slice_rows),
                            });
                        }
                        col_max_y = col_max_y.max(cur_y);
                        emit_column_rules_if_needed(
                            &mut cur_prims,
                            sections[active_sec_idx].show_column_rule,
                            left_m.0,
                            &cols_geom,
                            sec_band_top_y,
                            col_max_y,
                        );
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                        );
                        cur_col = 0;
                        sec_band_top_y = top_m.0;
                        cur_y = top_m.0;
                        col_max_y = top_m.0;
                        slice_y = cur_y;
                        if tbl.repeat_header_rows && r >= tbl.header_rows {
                            for hr in 0..tbl.header_rows {
                                slice_rows.push(build_rendered_table_row(tbl, hr, row_h));
                                cur_y += row_h.0;
                            }
                        }
                    }
                    slice_rows.push(build_rendered_table_row(tbl, r, row_h));
                    cur_y += row_h.0;
                }
                if !slice_rows.is_empty() {
                    let cur_col_x = FpPt(left_m.0 + cols_geom[cur_col].0);
                    cur_prims.push(PagePrimitive::TableSlice {
                        x: cur_col_x,
                        y: FpPt(slice_y),
                        col_widths,
                        rows: slice_rows,
                    });
                }
                cur_y += FpPt::from_f32(8.0).0;
                col_max_y = col_max_y.max(cur_y);
                block_metrics.push(BlockLayoutMetric {
                    block_index: b_idx,
                    utf16_min: u16_cursor,
                    utf16_max: para_u16_end,
                    page_index: pages.len(),
                    section_index: active_sec_idx,
                    column_index: cur_col,
                    line_start_idx: cur_lines.len(),
                    line_count: 0,
                    x_left: col_x,
                    x_right: FpPt(col_x.0 + col_w),
                    y_top: FpPt(block_top),
                    y_bottom: FpPt(cur_y),
                    fingerprint: fnv1a_64(&tbl.table_model_id.0.to_le_bytes()),
                });
                u16_cursor = para_u16_end + 1;
                continue;
            }

            if let Some(img) = image_by_u16.get(&att_offset) {
                let (_, col_w) = cols_geom[cur_col];
                let ih = FpPt::from_f32(img.height_pt);
                let iw = FpPt::from_f32(img.width_pt).min(FpPt(col_w));
                let fn_reserve =
                    measure_footnotes_reserve(&cur_footnotes, &[], &mut cache.word_cache);
                if (!cur_lines.is_empty() || !cur_prims.is_empty())
                    && cur_y + ih.0 > base_max_y - fn_reserve
                {
                    col_max_y = col_max_y.max(cur_y);
                    if cur_col + 1 < cols_geom.len() {
                        cur_col += 1;
                        cur_y = sec_band_top_y;
                    } else {
                        emit_column_rules_if_needed(
                            &mut cur_prims,
                            sections[active_sec_idx].show_column_rule,
                            left_m.0,
                            &cols_geom,
                            sec_band_top_y,
                            col_max_y,
                        );
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                        );
                        cur_col = 0;
                        sec_band_top_y = top_m.0;
                        cur_y = top_m.0;
                        col_max_y = top_m.0;
                    }
                }
                let active_col_x = FpPt(left_m.0 + cols_geom[cur_col].0);
                let iy = cur_y + FpPt::from_f32(4.0).0;
                cur_prims.push(PagePrimitive::ImageBox {
                    x: active_col_x,
                    y: FpPt(iy),
                    width: iw,
                    height: ih,
                    label: img.file_name.clone(),
                    data_uri: meta.inline_image_uris.get(&img.file_name).cloned(),
                });
                cur_y = iy + ih.0 + FpPt::from_f32(8.0).0;
                col_max_y = col_max_y.max(cur_y);
                block_metrics.push(BlockLayoutMetric {
                    block_index: b_idx,
                    utf16_min: u16_cursor,
                    utf16_max: para_u16_end,
                    page_index: pages.len(),
                    section_index: active_sec_idx,
                    column_index: cur_col,
                    line_start_idx: cur_lines.len(),
                    line_count: 0,
                    x_left: active_col_x,
                    x_right: FpPt(active_col_x.0 + iw.0),
                    y_top: FpPt(iy),
                    y_bottom: FpPt(cur_y),
                    fingerprint: img.data_id,
                });
                u16_cursor = para_u16_end + 1;
                continue;
            }

            if let Some(ch_item) = chart_by_u16.get(&att_offset) {
                let (_, col_w) = cols_geom[cur_col];
                let ch_h = FpPt::from_f32(ch_item.spec.height_pt);
                let ch_w = FpPt::from_f32(ch_item.spec.width_pt).min(FpPt(col_w));
                let fn_reserve =
                    measure_footnotes_reserve(&cur_footnotes, &[], &mut cache.word_cache);
                if (!cur_lines.is_empty() || !cur_prims.is_empty())
                    && cur_y + ch_h.0 > base_max_y - fn_reserve
                {
                    col_max_y = col_max_y.max(cur_y);
                    if cur_col + 1 < cols_geom.len() {
                        cur_col += 1;
                        cur_y = sec_band_top_y;
                    } else {
                        emit_column_rules_if_needed(
                            &mut cur_prims,
                            sections[active_sec_idx].show_column_rule,
                            left_m.0,
                            &cols_geom,
                            sec_band_top_y,
                            col_max_y,
                        );
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                        );
                        cur_col = 0;
                        sec_band_top_y = top_m.0;
                        cur_y = top_m.0;
                        col_max_y = top_m.0;
                    }
                }
                let active_col_x = FpPt(left_m.0 + cols_geom[cur_col].0);
                let cy = cur_y + FpPt::from_f32(4.0).0;
                let budget_c = SecurityBudget::strict_default();
                let cplan = pgx2_chart::solve_chart_layout(&ch_item.spec, &budget_c)?;
                let csvg = pgx2_chart::render_chart_group_svg(&cplan, 0.0, 0.0, 96);
                cur_prims.push(PagePrimitive::VectorChartBox {
                    chart_id: ch_item.chart_id,
                    x: active_col_x,
                    y: FpPt(cy),
                    width: ch_w,
                    height: ch_h,
                    digest_fnv64: cplan.digest.0,
                    svg_group_pt: csvg,
                });
                cur_y = cy + ch_h.0 + FpPt::from_f32(8.0).0;
                col_max_y = col_max_y.max(cur_y);
                block_metrics.push(BlockLayoutMetric {
                    block_index: b_idx,
                    utf16_min: u16_cursor,
                    utf16_max: para_u16_end,
                    page_index: pages.len(),
                    section_index: active_sec_idx,
                    column_index: cur_col,
                    line_start_idx: cur_lines.len(),
                    line_count: 0,
                    x_left: active_col_x,
                    x_right: FpPt(active_col_x.0 + ch_w.0),
                    y_top: FpPt(cy),
                    y_bottom: FpPt(cur_y),
                    fingerprint: cplan.digest.0,
                });
                u16_cursor = para_u16_end + 1;
                continue;
            }

            if let Some(eq_item) = equation_by_u16.get(&att_offset) {
                let (col_rel_x, col_w) = cols_geom[cur_col];
                let budget_e = SecurityBudget::strict_default();
                let tset = eq_item.typeset(&budget_e)?;
                let ew = FpPt::from_f32(tset.width_pt);
                let eh = FpPt::from_f32(tset.total_height_pt);
                if (!cur_lines.is_empty() || !cur_prims.is_empty()) && cur_y + eh.0 > base_max_y {
                    col_max_y = col_max_y.max(cur_y);
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
                let base_col_x = left_m.0 + col_rel_x;
                let ex = if eq_item.display_mode {
                    FpPt(base_col_x + ((col_w - ew.0).max(0) / 2))
                } else {
                    FpPt(base_col_x)
                };
                let ey = cur_y + FpPt::from_f32(3.0).0;
                let esvg = pgx2_equation::render_equation_group_svg(&tset, 0.0, 0.0, 96);
                cur_prims.push(PagePrimitive::EquationBox {
                    equation_id: eq_item.equation_id,
                    x: ex,
                    y: FpPt(ey),
                    width: ew,
                    ascent: FpPt::from_f32(tset.ascent_pt),
                    descent: FpPt::from_f32(tset.descent_pt),
                    baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                    display_mode: eq_item.display_mode,
                    svg_group_pt: esvg,
                });
                cur_y = ey + eh.0 + FpPt::from_f32(6.0).0;
                col_max_y = col_max_y.max(cur_y);
                block_metrics.push(BlockLayoutMetric {
                    block_index: b_idx,
                    utf16_min: u16_cursor,
                    utf16_max: para_u16_end,
                    page_index: pages.len(),
                    section_index: active_sec_idx,
                    column_index: cur_col,
                    line_start_idx: cur_lines.len(),
                    line_count: 0,
                    x_left: ex,
                    x_right: FpPt(ex.0 + ew.0),
                    y_top: FpPt(ey),
                    y_bottom: FpPt(cur_y),
                    fingerprint: eq_item.equation_id.0,
                });
                u16_cursor = para_u16_end + 1;
                continue;
            }
        }

        let leading_page_breaks = raw_para
            .chars()
            .take_while(|&c| c == '\u{0005}' || c == '\u{000C}')
            .count();
        let has_inline_page_break = leading_page_breaks > 0;
        let para_content_u16_base = u16_cursor + (leading_page_breaks as u32);
        let effective_raw_para = if leading_page_breaks > 0 {
            &raw_para[leading_page_breaks..]
        } else {
            raw_para
        };

        let base_para_style = snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= para_content_u16_base && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .and_then(|id| meta.style_map.get(&id))
            .unwrap_or(&fallback_style);
        let leading_cs = snap
            .char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= para_content_u16_base)
            .and_then(|r| r.style_id)
            .and_then(|id| meta.char_styles.get(&id));
        let mut owned_effective_style = base_para_style.clone();
        if let Some(cs) = leading_cs {
            if let Some(sz) = cs.font_size_pt {
                if sz > 1.0 && (sz - owned_effective_style.font_size_pt).abs() > 0.25 {
                    owned_effective_style.font_size_pt = sz;
                }
            }
            if let Some(fam) = &cs.font_family {
                if !fam.is_empty() {
                    owned_effective_style.font_family = fam.clone();
                }
            }
        }
        let active_style = &owned_effective_style;

        if (active_style.page_break_before || has_inline_page_break)
            && (!cur_lines.is_empty() || !cur_prims.is_empty())
        {
            col_max_y = col_max_y.max(cur_y);
            emit_column_rules_if_needed(
                &mut cur_prims,
                sections[active_sec_idx].show_column_rule,
                left_m.0,
                &cols_geom,
                sec_band_top_y,
                col_max_y,
            );
            flush_page(
                &mut pages,
                &mut cur_prims,
                &mut cur_lines,
                &mut cur_hits,
                &mut cur_footnotes,
                &mut cur_wrap_grid,
                &mut cache.word_cache,
            );
            cur_col = 0;
            sec_band_top_y = top_m.0;
            cur_y = top_m.0;
            col_max_y = top_m.0;
        }

        if effective_raw_para.is_empty() && has_inline_page_break {
            u16_cursor = para_u16_end + 1;
            continue;
        }

        let active_list_kind = snap
            .list_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= para_content_u16_base)
            .and_then(|r| r.style_id)
            .and_then(|id| meta.list_styles.get(&id).copied())
            .unwrap_or(ListKind::None);

        let list_level = snap
            .para_data
            .iter()
            .rev()
            .find(|d| d.utf16_index <= para_content_u16_base)
            .map(|d| d.first)
            .unwrap_or(0);

        if let Some(restart) = snap
            .para_starts
            .iter()
            .find(|s| s.utf16_index == para_content_u16_base)
        {
            if restart.first > 0 {
                list_counter = restart.first;
            }
        }

        let list_marker = match active_list_kind {
            ListKind::None => {
                list_counter = 1;
                None
            }
            ListKind::Bullet => Some("•".to_string()),
            ListKind::Numbered => {
                let m = format!("{}.", list_counter);
                list_counter += 1;
                Some(m)
            }
        };

        let mut clean_para = String::with_capacity(effective_raw_para.len() + 4);
        let mut para_fns: Vec<FootnoteEntry> = Vec::new();
        let mut footnote_sup_ranges: Vec<(u32, u32)> = Vec::new();
        let mut para_inline_eqs: Vec<(u32, PagesEquation, pgx2_equation::TypesetEquation, bool)> =
            Vec::new();
        let mut clean_u16_cursor = para_content_u16_base;
        let mut local_u16 = para_content_u16_base;
        let mut trailing_page_break = false;
        for ch in effective_raw_para.chars() {
            if ch == '\u{0005}' || ch == '\u{000C}' {
                trailing_page_break = true;
                local_u16 += ch.len_utf16() as u32;
                continue;
            }
            if ch == SECTION_BREAK_CHAR {
                local_u16 += ch.len_utf16() as u32;
                continue;
            }
            if ch == OBJECT_REPLACEMENT_CHAR || ch == '\u{000E}' {
                if let Some(&fn_ent) = footnote_by_u16.get(&local_u16) {
                    let mark = format!("{}", fn_ent.number);
                    let m_len = mark.encode_utf16().count() as u32;
                    footnote_sup_ranges.push((clean_u16_cursor, clean_u16_cursor + m_len));
                    clean_u16_cursor += m_len;
                    clean_para.push_str(&mark);
                    para_fns.push(fn_ent.clone());
                } else if let Some(&eq_item) = equation_by_u16.get(&local_u16) {
                    let tset = eq_item.typeset(&SecurityBudget::strict_default())?;
                    let eq_clean_pos = clean_u16_cursor;
                    let pad_chars = ((tset.width_pt / (active_style.font_size_pt.max(6.0) * 0.55))
                        .ceil() as usize)
                        .max(2);
                    for _ in 0..pad_chars {
                        clean_para.push('\u{2007}');
                        clean_u16_cursor += 1;
                    }
                    para_inline_eqs.push((eq_clean_pos, eq_item.clone(), tset, false));
                } else if let Some(sh_list) = anchored_shapes_by_u16.get(&local_u16) {
                    for &sh in sh_list {
                        anchored_shape_pages.insert(sh.shape_id, pages.len());
                        cur_wrap_grid.insert_shape(sh, FpPt::SCALE);
                    }
                }
            } else if ch == '\u{00A0}' {
                clean_para.push(' ');
                clean_u16_cursor += 1;
            } else {
                clean_para.push(ch);
                clean_u16_cursor += ch.len_utf16() as u32;
            }
            local_u16 += ch.len_utf16() as u32;
        }

        let list_indent = if active_list_kind != ListKind::None {
            FpPt::from_f32(14.0 + (list_level as f32) * 14.0).0
        } else {
            0
        };
        let callout_pad = if active_style.is_callout {
            FpPt::from_f32(14.0).0
        } else {
            0
        };
        let left_indent = FpPt::from_f32(active_style.left_indent_pt).0 + list_indent + callout_pad;

        let (_, cur_col_base_w) = cols_geom[cur_col];
        let base_para_avail_w = (cur_col_base_w - left_indent - callout_pad).max(FpPt::SCALE * 32);

        let (shaped_memo, fp) = shape_paragraph_memoized(
            &clean_para,
            para_content_u16_base,
            base_para_avail_w,
            active_style,
            cfg,
            cache,
        );

        let space_before = FpPt::from_f32(active_style.space_before_pt).0;
        let space_after = FpPt::from_f32(active_style.space_after_pt).0;
        if cur_y > sec_band_top_y {
            cur_y += space_before;
        }

        let para_est_h =
            (shaped_memo.lines.len() as i32) * shaped_memo.line_h + space_before + space_after;

        let n_cols = cols_geom.len();
        let compute_col_limit =
            |c_idx: usize, rem_h: i32, band_top: i32, lim: i32, lh: i32| -> i32 {
                if n_cols <= 1 || c_idx + 1 >= n_cols {
                    lim
                } else {
                    let cols_left = (n_cols - c_idx) as i32;
                    let target =
                        band_top + ((rem_h.max(lh) + cols_left - 1) / cols_left) + (lh / 2);
                    target.min(lim)
                }
            };

        let extra_fn_h =
            measure_footnotes_reserve(&cur_footnotes, &para_fns, &mut cache.word_cache);
        let cur_fn_h = measure_footnotes_reserve(&cur_footnotes, &[], &mut cache.word_cache);
        let effective_max_y = base_max_y - extra_fn_h.max(cur_fn_h);
        let col_lim_pre = compute_col_limit(
            cur_col,
            sec_remaining_h,
            sec_band_top_y,
            effective_max_y,
            shaped_memo.line_h,
        );

        let break_policy = meta
            .break_policies
            .get(&active_style.id)
            .copied()
            .unwrap_or_default();

        if break_policy.keep_lines_together
            && !active_style.is_callout
            && shaped_memo.lines.len() > 1
        {
            let full_para_h = (shaped_memo.lines.len() as i32) * shaped_memo.line_h;
            let page_full_cap = (base_max_y - top_m.0).max(shaped_memo.line_h * 2);
            if cur_y > sec_band_top_y
                && full_para_h <= page_full_cap
                && cur_y + full_para_h > col_lim_pre
            {
                col_max_y = col_max_y.max(cur_y);
                if cur_col + 1 < n_cols {
                    cur_col += 1;
                    cur_y = sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
            }
        }

        if active_style.keep_with_next && b_idx + 1 < raw_paras.len() {
            let mut chain_extra_h = shaped_memo.line_h * 2;
            let mut look_u16 = para_u16_end + 1;
            for &next_rp in raw_paras.iter().skip(b_idx + 1).take(4) {
                let next_st = snap
                    .para_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= look_u16 && r.style_id.is_some())
                    .and_then(|r| r.style_id)
                    .and_then(|id| meta.style_map.get(&id))
                    .unwrap_or(&fallback_style);
                let next_fp = FpPt::from_f32(next_st.font_size_pt);
                let (next_lh, _) = compute_line_metrics(next_fp, next_st.bold_heading, cfg);
                if next_st.keep_with_next {
                    chain_extra_h += next_lh
                        + FpPt::from_f32(next_st.space_before_pt + next_st.space_after_pt).0;
                    look_u16 += (next_rp.encode_utf16().count() as u32) + 1;
                } else {
                    let next_bp = meta
                        .break_policies
                        .get(&next_st.id)
                        .copied()
                        .unwrap_or_default();
                    let min_follow_lines = (next_bp.orphan_min_lines.max(1) as i32).min(3);
                    chain_extra_h = chain_extra_h.max(
                        FpPt::from_f32(next_st.space_before_pt).0 + next_lh * min_follow_lines,
                    );
                    break;
                }
            }
            let needed =
                (shaped_memo.lines.len() as i32) * shaped_memo.line_h + space_after + chain_extra_h;
            let page_has_items = !cur_lines.is_empty() || !cur_prims.is_empty();
            if (cur_y > sec_band_top_y || (cur_col + 1 >= n_cols && page_has_items))
                && cur_y + needed > col_lim_pre
            {
                col_max_y = col_max_y.max(cur_y);
                if cur_col + 1 < n_cols {
                    cur_col += 1;
                    cur_y = sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
            }
        }

        let callout_box_pad_v = FpPt::from_f32(10.0).0;
        if active_style.is_callout {
            let box_h =
                (shaped_memo.lines.len() as i32) * shaped_memo.line_h + callout_box_pad_v * 2;
            let col_lim_box = compute_col_limit(
                cur_col,
                sec_remaining_h,
                sec_band_top_y,
                effective_max_y,
                shaped_memo.line_h,
            );
            let page_has_items = !cur_lines.is_empty() || !cur_prims.is_empty();
            if (cur_y > sec_band_top_y || (cur_col + 1 >= n_cols && page_has_items))
                && cur_y + box_h + callout_box_pad_v > col_lim_box
            {
                col_max_y = col_max_y.max(cur_y);
                if cur_col + 1 < n_cols {
                    cur_col += 1;
                    cur_y = sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        &mut cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        &cols_geom,
                        sec_band_top_y,
                        col_max_y,
                    );
                    flush_page(
                        &mut pages,
                        &mut cur_prims,
                        &mut cur_lines,
                        &mut cur_hits,
                        &mut cur_footnotes,
                        &mut cur_wrap_grid,
                        &mut cache.word_cache,
                    );
                    cur_col = 0;
                    sec_band_top_y = top_m.0;
                    cur_y = top_m.0;
                    col_max_y = top_m.0;
                }
            }
            let (c_rx, c_w) = cols_geom[cur_col];
            cur_prims.push(PagePrimitive::CalloutBox {
                x: FpPt(left_m.0 + c_rx),
                y: FpPt(cur_y),
                width: FpPt(c_w),
                height: FpPt(box_h),
            });
            cur_y += callout_box_pad_v;
        }

        let mut block_start_page = pages.len();
        let mut block_start_col = cur_col;
        let mut block_line_start = cur_lines.len();
        let mut block_lines_on_start_page = 0usize;
        let mut block_top_y = cur_y;
        let mut block_x_min = left_m.0 + cols_geom[cur_col].0;
        let mut block_x_max = block_x_min + cols_geom[cur_col].1;

        let is_bold = active_style.bold_heading;
        let font_fp = FpPt::from_f32(active_style.font_size_pt);
        let color_hex = active_style
            .text_color
            .map(|c| c.to_css_hex())
            .unwrap_or_else(|| "#000000".to_string());

        if (active_style.border_sides & 1) != 0 && !clean_para.trim().is_empty() {
            let (c_rx, c_w) = cols_geom[cur_col];
            let rule_gap = FpPt::from_f32(active_style.border_offset_pt.max(3.0)).0;
            let rule_y = (cur_y - rule_gap).max(top_m.0);
            let rule_col = active_style
                .border_color
                .map(|c| c.to_css_hex())
                .unwrap_or_else(|| "#6e6e6e".to_string());
            cur_prims.push(PagePrimitive::HorizontalRule {
                x: FpPt(left_m.0 + c_rx),
                y: FpPt(rule_y),
                width: FpPt(c_w),
                thickness: FpPt::from_f32(active_style.border_width_pt.max(0.5)),
                color_hex: rule_col,
            });
            cur_y += FpPt::from_f32(2.0).0;
        }

        let needs_dynamic_wrap = !cur_wrap_grid.is_empty()
            && (n_cols > 1
                || cur_wrap_grid.intersects_vertical_span(
                    cur_y,
                    ((shaped_memo.lines.len() as i32) + 4) * shaped_memo.line_h,
                ));

        let mut fns_attached = false;

        if !needs_dynamic_wrap {
            for (l_idx, (l_text, u_start, u_end, l_w)) in shaped_memo.lines.iter().enumerate() {
                let fn_res = if !fns_attached && !para_fns.is_empty() {
                    measure_footnotes_reserve(&cur_footnotes, &para_fns, &mut cache.word_cache)
                } else {
                    measure_footnotes_reserve(&cur_footnotes, &[], &mut cache.word_cache)
                };
                let page_lim_y = base_max_y - fn_res;
                let col_lim_y = compute_col_limit(
                    cur_col,
                    sec_remaining_h,
                    sec_band_top_y,
                    page_lim_y,
                    shaped_memo.line_h,
                );

                let orphan_min = if break_policy.widow_orphan_control {
                    break_policy.orphan_min_lines.max(1) as usize
                } else {
                    1
                };
                let widow_min = if break_policy.widow_orphan_control {
                    break_policy.widow_min_lines.max(1) as usize
                } else {
                    1
                };
                let lines_rem = shaped_memo.lines.len() - l_idx;
                let orphan_push = !active_style.is_callout
                    && l_idx == 0
                    && orphan_min > 1
                    && shaped_memo.lines.len() >= orphan_min
                    && cur_y > sec_band_top_y
                    && cur_y + shaped_memo.line_h * (orphan_min as i32) > col_lim_y;
                let widow_tail_push = !active_style.is_callout
                    && l_idx > 0
                    && widow_min > 1
                    && lines_rem == widow_min
                    && l_idx >= orphan_min
                    && cur_y > sec_band_top_y
                    && cur_y + shaped_memo.line_h * (widow_min as i32) > col_lim_y;
                let widow_push = orphan_push || widow_tail_push;

                if widow_push || (cur_y > sec_band_top_y && cur_y + shaped_memo.line_h > col_lim_y)
                {
                    col_max_y = col_max_y.max(cur_y);
                    if cur_col + 1 < n_cols {
                        cur_col += 1;
                        cur_y = sec_band_top_y;
                        if l_idx == 0 {
                            block_start_col = cur_col;
                            block_top_y = cur_y;
                            block_x_min = left_m.0 + cols_geom[cur_col].0;
                            block_x_max = block_x_min + cols_geom[cur_col].1;
                        }
                    } else {
                        emit_column_rules_if_needed(
                            &mut cur_prims,
                            sections[active_sec_idx].show_column_rule,
                            left_m.0,
                            &cols_geom,
                            sec_band_top_y,
                            col_max_y,
                        );
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                        );
                        cur_col = 0;
                        sec_band_top_y = top_m.0;
                        cur_y = top_m.0;
                        col_max_y = top_m.0;
                        if l_idx == 0 {
                            block_start_page = pages.len();
                            block_start_col = 0;
                            block_line_start = 0;
                            block_top_y = cur_y;
                            block_x_min = left_m.0 + cols_geom[0].0;
                            block_x_max = block_x_min + cols_geom[0].1;
                        } else {
                            block_lines_on_start_page = 0;
                        }
                    }
                }

                if !fns_attached && !para_fns.is_empty() {
                    cur_footnotes.append(&mut para_fns);
                    fns_attached = true;
                }

                let (col_rx, col_w) = cols_geom[cur_col];
                let line_base_x = left_m.0 + col_rx + left_indent;
                let line_avail_w = (col_w - left_indent - callout_pad).max(FpPt::SCALE * 32);

                let is_last_line = l_idx + 1 == shaped_memo.lines.len();
                let line_align =
                    if active_style.alignment == TextAlignment::Justified && is_last_line {
                        TextAlignment::Left
                    } else {
                        active_style.alignment
                    };

                let x = match line_align {
                    TextAlignment::Right => FpPt(line_base_x + (line_avail_w - *l_w).max(0)),
                    TextAlignment::Center => FpPt(line_base_x + ((line_avail_w - *l_w).max(0) / 2)),
                    _ => FpPt(line_base_x),
                };

                let segments = build_inline_segments_from_runs(
                    l_text,
                    *u_start,
                    active_style,
                    &snap.char_runs,
                    &meta.char_styles,
                    &meta.hyperlinks,
                    &meta.tracked_changes,
                    &meta.tracked_change_color_hex,
                    &footnote_sup_ranges,
                );
                let has_tc = meta
                    .tracked_changes
                    .iter()
                    .any(|t| *u_end > t.utf16_start && *u_start < t.utf16_end);
                let seg_has_rich_override = segments.len() > 1
                    || segments.iter().any(|s| {
                        s.strikethrough
                            || s.superscript
                            || s.subscript
                            || s.background_hex.is_some()
                            || s.font_size_override.is_some()
                            || s.bold != is_bold
                            || s.italic != active_style.italic
                            || s.font_family.as_deref().unwrap_or("") != active_style.font_family
                    });

                cur_lines.push(PositionedLine {
                    text: l_text.clone(),
                    utf16_start: *u_start,
                    utf16_end: *u_end,
                    x,
                    y: FpPt(cur_y),
                    baseline_y: FpPt(cur_y + shaped_memo.baseline_off),
                    width: FpPt(*l_w),
                    target_width: FpPt(line_avail_w),
                    height: FpPt(shaped_memo.line_h),
                    font_size: font_fp,
                    alignment: line_align,
                    bold: is_bold,
                    italic: active_style.italic,
                    underline: false,
                    color_hex: color_hex.clone(),
                    font_family: active_style.font_family.clone(),
                    tracked_change_bar_hex: if has_tc {
                        Some(meta.tracked_change_color_hex.clone())
                    } else {
                        None
                    },
                    list_marker: if l_idx == 0 {
                        list_marker.clone()
                    } else {
                        None
                    },
                    segments,
                    shaped: if seg_has_rich_override {
                        None
                    } else {
                        shaped_memo.shaped_lines.get(l_idx).cloned().flatten()
                    },
                });
                cur_hits.push(HitRect {
                    utf16_start: *u_start,
                    utf16_end: *u_end,
                    x,
                    y: FpPt(cur_y),
                    width: FpPt((*l_w).max(FpPt::SCALE * 8)),
                    height: FpPt(shaped_memo.line_h),
                });
                for (eq_pos, eq_item, tset, emitted) in &mut para_inline_eqs {
                    if !*emitted && *eq_pos >= *u_start && (*eq_pos < *u_end || is_last_line) {
                        *emitted = true;
                        let mut rem_u16 = eq_pos.saturating_sub(*u_start);
                        let mut prefix_w = 0i32;
                        for c_ch in l_text.chars() {
                            if rem_u16 == 0 {
                                break;
                            }
                            prefix_w += measure_char_q26(c_ch, font_fp, is_bold, cfg);
                            rem_u16 = rem_u16.saturating_sub(c_ch.len_utf16() as u32);
                        }
                        let ex = FpPt(x.0 + prefix_w);
                        let asc_fp = FpPt::from_f32(tset.ascent_pt);
                        let ey = FpPt((cur_y + shaped_memo.baseline_off) - asc_fp.0);
                        let esvg = pgx2_equation::render_equation_group_svg(tset, 0.0, 0.0, 96);
                        cur_prims.push(PagePrimitive::EquationBox {
                            equation_id: eq_item.equation_id,
                            x: ex,
                            y: ey,
                            width: FpPt::from_f32(tset.width_pt),
                            ascent: asc_fp,
                            descent: FpPt::from_f32(tset.descent_pt),
                            baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                            display_mode: eq_item.display_mode,
                            svg_group_pt: esvg,
                        });
                    }
                }
                if pages.len() == block_start_page {
                    block_lines_on_start_page += 1;
                    block_x_min = block_x_min.min(x.0);
                    block_x_max = block_x_max.max(x.0 + (*l_w).max(line_avail_w));
                }
                cur_y += shaped_memo.line_h;
                col_max_y = col_max_y.max(cur_y);
                sec_remaining_h = (sec_remaining_h - shaped_memo.line_h).max(0);
            }
        } else {
            let tokens = tokenize_line_units(&clean_para, cfg.wrap_mode);
            let mut tok_idx = 0usize;
            let mut char_skip = 0usize;
            let mut dyn_u16 = u16_cursor;
            let mut dyn_line_idx = 0usize;
            let min_wrap_line_w = FpPt::from_f32(48.0).0;
            let mut guard_iters = 0usize;

            while (tok_idx < tokens.len() || dyn_line_idx == 0) && guard_iters < 4096 {
                guard_iters += 1;
                let fn_res = if !fns_attached && !para_fns.is_empty() {
                    measure_footnotes_reserve(&cur_footnotes, &para_fns, &mut cache.word_cache)
                } else {
                    measure_footnotes_reserve(&cur_footnotes, &[], &mut cache.word_cache)
                };
                let page_lim_y = base_max_y - fn_res;
                let col_lim_y = compute_col_limit(
                    cur_col,
                    sec_remaining_h,
                    sec_band_top_y,
                    page_lim_y,
                    shaped_memo.line_h,
                );

                if cur_y > sec_band_top_y && cur_y + shaped_memo.line_h > col_lim_y {
                    col_max_y = col_max_y.max(cur_y);
                    if cur_col + 1 < n_cols {
                        cur_col += 1;
                        cur_y = sec_band_top_y;
                        if dyn_line_idx == 0 {
                            block_start_col = cur_col;
                            block_top_y = cur_y;
                        }
                    } else {
                        emit_column_rules_if_needed(
                            &mut cur_prims,
                            sections[active_sec_idx].show_column_rule,
                            left_m.0,
                            &cols_geom,
                            sec_band_top_y,
                            col_max_y,
                        );
                        flush_page(
                            &mut pages,
                            &mut cur_prims,
                            &mut cur_lines,
                            &mut cur_hits,
                            &mut cur_footnotes,
                            &mut cur_wrap_grid,
                            &mut cache.word_cache,
                        );
                        cur_col = 0;
                        sec_band_top_y = top_m.0;
                        cur_y = top_m.0;
                        col_max_y = top_m.0;
                        if dyn_line_idx == 0 {
                            block_start_page = pages.len();
                            block_start_col = 0;
                            block_line_start = 0;
                            block_top_y = cur_y;
                        } else {
                            block_lines_on_start_page = 0;
                        }
                    }
                    continue;
                }

                let (col_rx, col_w) = cols_geom[cur_col];
                let col_text_x = left_m.0 + col_rx + left_indent;
                let col_text_w = (col_w - left_indent - callout_pad).max(FpPt::SCALE * 32);

                let (band_x, band_w) = match cur_wrap_grid.resolve_band(
                    col_text_x,
                    col_text_w,
                    cur_y,
                    shaped_memo.line_h,
                    min_wrap_line_w,
                ) {
                    BandPlacement::Unobstructed => (col_text_x, col_text_w),
                    BandPlacement::Available { x_q26, width_q26 } => (x_q26, width_q26),
                    BandPlacement::BlockedJump { next_y_q26 } => {
                        cur_y = next_y_q26;
                        if dyn_line_idx == 0 {
                            block_top_y = cur_y;
                        }
                        continue;
                    }
                };

                let (l_text, u_start, u_end, mut l_w) = if clean_para.is_empty() {
                    tok_idx = tokens.len();
                    (String::new(), u16_cursor, u16_cursor, 0)
                } else {
                    pack_single_line_from_tokens(
                        &tokens,
                        &mut tok_idx,
                        &mut char_skip,
                        &mut dyn_u16,
                        band_w,
                        font_fp,
                        is_bold,
                        cfg,
                    )
                };

                let dyn_shaped = cfg.active_shaping_face(is_bold).map(|face| {
                    let sh = pgx2_shaping::TextShaper::shape_line_single_face(
                        &l_text,
                        u_start,
                        face,
                        Q26Pt(font_fp.0),
                        &cfg.opentype_features,
                        pgx2_shaping::ParagraphDirection::Auto,
                        &mut cache.word_cache,
                    );
                    l_w = sh.total_advance.0;
                    sh
                });

                if !fns_attached && !para_fns.is_empty() {
                    cur_footnotes.append(&mut para_fns);
                    fns_attached = true;
                }

                let is_last_line = tok_idx >= tokens.len() && char_skip == 0;
                let line_align =
                    if active_style.alignment == TextAlignment::Justified && is_last_line {
                        TextAlignment::Left
                    } else {
                        active_style.alignment
                    };
                let x = match line_align {
                    TextAlignment::Right => FpPt(band_x + (band_w - l_w).max(0)),
                    TextAlignment::Center => FpPt(band_x + ((band_w - l_w).max(0) / 2)),
                    _ => FpPt(band_x),
                };

                let segments = build_inline_segments_from_runs(
                    &l_text,
                    u_start,
                    active_style,
                    &snap.char_runs,
                    &meta.char_styles,
                    &meta.hyperlinks,
                    &meta.tracked_changes,
                    &meta.tracked_change_color_hex,
                    &footnote_sup_ranges,
                );
                let has_tc = meta
                    .tracked_changes
                    .iter()
                    .any(|t| u_end > t.utf16_start && u_start < t.utf16_end);
                let seg_has_rich_override = segments.len() > 1
                    || segments.iter().any(|s| {
                        s.strikethrough
                            || s.superscript
                            || s.subscript
                            || s.background_hex.is_some()
                            || s.font_size_override.is_some()
                            || s.bold != is_bold
                            || s.italic != active_style.italic
                    });

                cur_lines.push(PositionedLine {
                    text: l_text,
                    utf16_start: u_start,
                    utf16_end: u_end,
                    x,
                    y: FpPt(cur_y),
                    baseline_y: FpPt(cur_y + shaped_memo.baseline_off),
                    width: FpPt(l_w),
                    target_width: FpPt(band_w),
                    height: FpPt(shaped_memo.line_h),
                    font_size: font_fp,
                    alignment: line_align,
                    bold: is_bold,
                    italic: active_style.italic,
                    underline: false,
                    color_hex: color_hex.clone(),
                    font_family: active_style.font_family.clone(),
                    tracked_change_bar_hex: if has_tc {
                        Some(meta.tracked_change_color_hex.clone())
                    } else {
                        None
                    },
                    list_marker: if dyn_line_idx == 0 {
                        list_marker.clone()
                    } else {
                        None
                    },
                    segments,
                    shaped: if seg_has_rich_override {
                        None
                    } else {
                        dyn_shaped
                    },
                });
                cur_hits.push(HitRect {
                    utf16_start: u_start,
                    utf16_end: u_end,
                    x,
                    y: FpPt(cur_y),
                    width: FpPt(l_w.max(FpPt::SCALE * 8)),
                    height: FpPt(shaped_memo.line_h),
                });
                for (eq_pos, eq_item, tset, emitted) in &mut para_inline_eqs {
                    if !*emitted && *eq_pos >= u_start && (*eq_pos < u_end || is_last_line) {
                        *emitted = true;
                        let Some(last_ln) = cur_lines.last() else {
                            continue;
                        };
                        let line_s = &last_ln.text;
                        let mut rem_u16 = eq_pos.saturating_sub(u_start);
                        let mut prefix_w = 0i32;
                        for c_ch in line_s.chars() {
                            if rem_u16 == 0 {
                                break;
                            }
                            prefix_w += measure_char_q26(c_ch, font_fp, is_bold, cfg);
                            rem_u16 = rem_u16.saturating_sub(c_ch.len_utf16() as u32);
                        }
                        let ex = FpPt(x.0 + prefix_w);
                        let asc_fp = FpPt::from_f32(tset.ascent_pt);
                        let ey = FpPt((cur_y + shaped_memo.baseline_off) - asc_fp.0);
                        let esvg = pgx2_equation::render_equation_group_svg(tset, 0.0, 0.0, 96);
                        cur_prims.push(PagePrimitive::EquationBox {
                            equation_id: eq_item.equation_id,
                            x: ex,
                            y: ey,
                            width: FpPt::from_f32(tset.width_pt),
                            ascent: asc_fp,
                            descent: FpPt::from_f32(tset.descent_pt),
                            baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                            display_mode: eq_item.display_mode,
                            svg_group_pt: esvg,
                        });
                    }
                }
                if pages.len() == block_start_page {
                    block_lines_on_start_page += 1;
                    block_x_min = block_x_min.min(x.0);
                    block_x_max = block_x_max.max(x.0 + l_w.max(band_w));
                }
                cur_y += shaped_memo.line_h;
                col_max_y = col_max_y.max(cur_y);
                sec_remaining_h = (sec_remaining_h - shaped_memo.line_h).max(0);
                dyn_line_idx += 1;

                if is_last_line {
                    break;
                }
            }
            let _ = para_est_h;
        }

        if active_style.is_callout {
            cur_y += callout_box_pad_v;
        }
        if (active_style.border_sides & 2) != 0 && !clean_para.trim().is_empty() {
            let (c_rx, c_w) = cols_geom[cur_col];
            let rule_col = active_style
                .border_color
                .map(|c| c.to_css_hex())
                .unwrap_or_else(|| "#6e6e6e".to_string());
            cur_prims.push(PagePrimitive::HorizontalRule {
                x: FpPt(left_m.0 + c_rx),
                y: FpPt(cur_y + FpPt::from_f32(2.0).0),
                width: FpPt(c_w),
                thickness: FpPt::from_f32(active_style.border_width_pt.max(0.5)),
                color_hex: rule_col,
            });
        }
        cur_y += space_after;
        col_max_y = col_max_y.max(cur_y);
        sec_remaining_h = (sec_remaining_h - (space_before + space_after)).max(0);

        if trailing_page_break && (!cur_lines.is_empty() || !cur_prims.is_empty()) {
            emit_column_rules_if_needed(
                &mut cur_prims,
                sections[active_sec_idx].show_column_rule,
                left_m.0,
                &cols_geom,
                sec_band_top_y,
                col_max_y,
            );
            flush_page(
                &mut pages,
                &mut cur_prims,
                &mut cur_lines,
                &mut cur_hits,
                &mut cur_footnotes,
                &mut cur_wrap_grid,
                &mut cache.word_cache,
            );
            cur_col = 0;
            sec_band_top_y = top_m.0;
            cur_y = top_m.0;
            col_max_y = top_m.0;
        }

        let line_cnt_same_page = if pages.len() == block_start_page {
            block_lines_on_start_page
        } else {
            0
        };
        block_metrics.push(BlockLayoutMetric {
            block_index: b_idx,
            utf16_min: u16_cursor,
            utf16_max: para_u16_end,
            page_index: block_start_page,
            section_index: active_sec_idx,
            column_index: block_start_col,
            line_start_idx: block_line_start,
            line_count: line_cnt_same_page,
            x_left: FpPt(block_x_min),
            x_right: FpPt(block_x_max),
            y_top: FpPt(block_top_y),
            y_bottom: FpPt(cur_y),
            fingerprint: fp,
        });
        u16_cursor = para_u16_end + 1;
    }

    if !cur_lines.is_empty() || !cur_prims.is_empty() || pages.is_empty() {
        col_max_y = col_max_y.max(cur_y);
        emit_column_rules_if_needed(
            &mut cur_prims,
            sections[active_sec_idx].show_column_rule,
            left_m.0,
            &cols_geom,
            sec_band_top_y,
            col_max_y,
        );
        flush_page(
            &mut pages,
            &mut cur_prims,
            &mut cur_lines,
            &mut cur_hits,
            &mut cur_footnotes,
            &mut cur_wrap_grid,
            &mut cache.word_cache,
        );
    }

    let mut shapes_sorted: Vec<&FloatingShape> = meta.floating_shapes.iter().collect();
    shapes_sorted.sort_by_key(|s| s.z_order);

    let mut floating_metrics = Vec::with_capacity(shapes_sorted.len());
    for sh in shapes_sorted {
        let target_page = match sh.anchor {
            ShapeAnchor::PageFloating { page_index } => page_index as usize,
            ShapeAnchor::TextAnchored { .. } => {
                anchored_shape_pages.get(&sh.shape_id).copied().unwrap_or(0)
            }
        };
        while pages.len() <= target_page {
            let pad_idx = pages.len();
            let (_, eff_l, eff_r, _, _) =
                horizontal_margins_for_page(pad_idx, setup, &meta.facing_pages);
            pages.push(PageScene {
                page_number: pad_idx + 1,
                width: page_w,
                height: page_h,
                left_margin: eff_l,
                right_margin: eff_r,
                header_y,
                footer_y,
                header_resolved: String::new(),
                footer_resolved: String::new(),
                primitives: Vec::new(),
                lines: Vec::new(),
                hit_rects: Vec::new(),
                floating_hit_rects: Vec::new(),
                shaping_face: cfg.active_shaping_face(false).cloned(),
                bold_shaping_face: cfg.bold_shaping_face.clone(),
                font_registry: cfg.font_registry.clone(),
                glyph_render_mode: cfg.glyph_render_mode,
                drawable_scene: meta.drawable_scene.clone(),
                raw_media_assets: meta.raw_media_assets.clone(),
                master_info: None,
                canvas_background_hex: None,
            });
        }
        let (fprim, fhit) = layout_floating_shape_box(sh, &meta, cfg, &mut cache.word_cache);
        floating_metrics.push(FloatingLayoutMetric {
            shape_id: sh.shape_id,
            page_index: target_page,
            x_left: fhit.x,
            x_right: FpPt(fhit.x.0 + fhit.width.0),
            y_top: fhit.y,
            y_bottom: FpPt(fhit.y.0 + fhit.height.0),
            z_order: sh.z_order,
            wrap_active: sh.wrap_mode != TextWrapMode::NoneOverlay,
        });
        pages[target_page].primitives.push(fprim);
        pages[target_page].floating_hit_rects.push(fhit);
    }

    for dnode in &meta.drawable_scene.nodes {
        let target_page = dnode.page_index as usize;
        while pages.len() <= target_page {
            let pad_idx = pages.len();
            let (_, eff_l, eff_r, _, _) =
                horizontal_margins_for_page(pad_idx, setup, &meta.facing_pages);
            pages.push(PageScene {
                page_number: pad_idx + 1,
                width: page_w,
                height: page_h,
                left_margin: eff_l,
                right_margin: eff_r,
                header_y,
                footer_y,
                header_resolved: String::new(),
                footer_resolved: String::new(),
                primitives: Vec::new(),
                lines: Vec::new(),
                hit_rects: Vec::new(),
                floating_hit_rects: Vec::new(),
                shaping_face: cfg.active_shaping_face(false).cloned(),
                bold_shaping_face: cfg.bold_shaping_face.clone(),
                font_registry: cfg.font_registry.clone(),
                glyph_render_mode: cfg.glyph_render_mode,
                drawable_scene: meta.drawable_scene.clone(),
                raw_media_assets: meta.raw_media_assets.clone(),
                master_info: None,
                canvas_background_hex: None,
            });
        }
        let aabb = dnode.transform.world_aabb_q26();
        floating_metrics.push(FloatingLayoutMetric {
            shape_id: dnode.id,
            page_index: target_page,
            x_left: FpPt(aabb.min_x.0),
            x_right: FpPt(aabb.max_x.0),
            y_top: FpPt(aabb.min_y.0),
            y_bottom: FpPt(aabb.max_y.0),
            z_order: dnode.z_order,
            wrap_active: dnode.wrap.fit_mode != WrapFitMode::NoneOverlay,
        });
    }

    for tbl in &meta.tables {
        if let Some((page_index, x_pt, y_pt)) = tbl.ext.floating_pos_pt {
            let tp = (page_index as usize).min(pages.len().saturating_sub(1));
            let col_widths: Vec<FpPt> = tbl
                .col_widths_pt
                .iter()
                .map(|&w| FpPt::from_f32(w))
                .collect();
            let mut rows_out = Vec::with_capacity(tbl.rows as usize);
            for r in 0..tbl.rows {
                let rh_pt = tbl
                    .ext
                    .row_heights_pt
                    .get(r as usize)
                    .copied()
                    .unwrap_or(tbl.default_row_height_pt)
                    .max(18.0);
                rows_out.push(build_rendered_table_row(tbl, r, FpPt::from_f32(rh_pt)));
            }
            if !rows_out.is_empty() {
                pages[tp].primitives.push(PagePrimitive::TableSlice {
                    x: FpPt::from_f32(x_pt),
                    y: FpPt::from_f32(y_pt),
                    col_widths,
                    rows: rows_out,
                });
            }
        }
    }

    let budget_flt = SecurityBudget::strict_default();
    for ch_item in &meta.charts {
        if let ShapeAnchor::PageFloating { page_index } = ch_item.anchor {
            let tp = (page_index as usize).min(pages.len().saturating_sub(1));
            if let Ok(cplan) = pgx2_chart::solve_chart_layout(&ch_item.spec, &budget_flt) {
                let csvg = pgx2_chart::render_chart_group_svg(&cplan, 0.0, 0.0, 96);
                pages[tp].primitives.push(PagePrimitive::VectorChartBox {
                    chart_id: ch_item.chart_id,
                    x: FpPt::from_f32(ch_item.x_pt),
                    y: FpPt::from_f32(ch_item.y_pt),
                    width: FpPt::from_f32(ch_item.spec.width_pt),
                    height: FpPt::from_f32(ch_item.spec.height_pt),
                    digest_fnv64: cplan.digest.0,
                    svg_group_pt: csvg,
                });
            }
        }
    }
    for eq_item in &meta.equations {
        if let ShapeAnchor::PageFloating { page_index } = eq_item.anchor {
            let tp = (page_index as usize).min(pages.len().saturating_sub(1));
            if let Ok(tset) = eq_item.typeset(&budget_flt) {
                let esvg = pgx2_equation::render_equation_group_svg(&tset, 0.0, 0.0, 96);
                pages[tp].primitives.push(PagePrimitive::EquationBox {
                    equation_id: eq_item.equation_id,
                    x: FpPt::from_f32(eq_item.x_pt),
                    y: FpPt::from_f32(eq_item.y_pt),
                    width: FpPt::from_f32(tset.width_pt),
                    ascent: FpPt::from_f32(tset.ascent_pt),
                    descent: FpPt::from_f32(tset.descent_pt),
                    baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                    display_mode: eq_item.display_mode,
                    svg_group_pt: esvg,
                });
            }
        }
    }

    let res = enhance_word_processing_scene(
        pages,
        block_metrics,
        floating_metrics,
        snap,
        &sections,
        &meta,
        cfg,
        &mut cache.word_cache,
    );
    cache.doc_meta = Some(meta);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_model::RgbaColor;
    use std::path::Path;

    #[test]
    fn parses_live_noto_sans_cjk_ttc_and_measures_hangul_advances() {
        let p = Path::new("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc");
        if p.exists() {
            let ot = OpenTypeMetrics::load_path(p, "KR").expect("parse NotoSansCJK TTC");
            assert!(ot.units_per_em >= 1000);
            let adv_kor = ot.advance_q26('가', FpPt::from_f32(12.0));
            let adv_cap_a = ot.advance_q26('A', FpPt::from_f32(12.0));
            let adv_lat_i = ot.advance_q26('i', FpPt::from_f32(12.0));
            assert_eq!(adv_kor, 707);
            assert_eq!(adv_cap_a, 467);
            assert_eq!(adv_lat_i, 211);
        }
    }

    #[test]
    fn multi_column_and_floating_wrap_bitgrid_narrow_lines_and_hit_test_zorder() {
        let body = (0..12)
            .map(|i| {
                format!(
                    "{}번 다단 본문 문단입니다. 부동 텍스트 상자 주변으로 줄바꿈 폭이 자동으로 좁아지고 다단 구분선이 정밀하게 배치됩니다.",
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut doc = PagesDocument::new_blank_korean_a4(&body).unwrap();
        let col_id = doc
            .create_column_style("TwoCol", true, &ColumnLayoutSpec::equal(2, 18.0), true)
            .unwrap();
        let mut snap = doc.read_body_snapshot().unwrap();
        snap.column_runs = vec![StyleRun {
            utf16_index: 0,
            style_id: Some(col_id),
        }];
        doc.write_body_snapshot(&snap).unwrap();

        let sh_id = doc.allocate_object_id().unwrap();
        let st_id = doc.allocate_object_id().unwrap();
        let sty_id = doc.allocate_object_id().unwrap();
        let shape = FloatingShape {
            shape_id: sh_id,
            style_id: Some(sty_id),
            storage_id: st_id,
            anchor: ShapeAnchor::PageFloating { page_index: 0 },
            x_pt: 210.0,
            y_pt: 110.0,
            width_pt: 170.0,
            height_pt: 90.0,
            corner_radius_pt: 6.0,
            padding_pt: [10.0, 8.0, 10.0, 8.0],
            fill_color: Some(RgbaColor {
                r: 254,
                g: 249,
                b: 195,
                a: 255,
            }),
            stroke_color: Some(RgbaColor {
                r: 30,
                g: 58,
                b: 95,
                a: 255,
            }),
            stroke_width_pt: 1.0,
            has_shadow: true,
            wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 10.0 },
            vertical_align: VerticalTextAlign::Middle,
            internal_columns: ColumnLayoutSpec::single(),
            z_order: 1,
            text: "부동 발췌 상자\n2단 본문 중앙 여백 둘러싸기 검증".to_string(),
            para_runs: Vec::new(),
            char_runs: Vec::new(),
        };
        doc.register_floating_shape(&shape).unwrap();

        let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        assert!(!scene.pages.is_empty());
        assert!(scene.block_metrics.iter().any(|b| b.column_index == 0));
        assert!(scene.block_metrics.iter().any(|b| b.column_index == 1));
        assert!(scene.pages[0]
            .primitives
            .iter()
            .any(|p| matches!(p, PagePrimitive::ColumnRule { .. })));
        assert!(scene.pages[0]
            .primitives
            .iter()
            .any(|p| matches!(p, PagePrimitive::FloatingShapeBox { .. })));

        let narrowed = scene.pages[0].lines.iter().any(|l| {
            l.y.to_f32() >= 100.0 && l.y.to_f32() <= 200.0 && l.target_width.to_f32() < 200.0
        });
        assert!(narrowed);

        for ln in &scene.pages[0].lines {
            let ly0 = ln.y.to_f32();
            let ly1 = (ln.y.0 + ln.height.0) as f32 / 64.0;
            if ly1 > 100.5 && ly0 < 209.5 {
                let lx0 = ln.x.to_f32();
                let lx1 = (ln.x.0 + ln.width.0) as f32 / 64.0;
                assert!(
                    lx1 <= 200.5 || lx0 >= 389.5,
                    "2-col line overlapped center floating box: x={}..{} y={}..{}",
                    lx0,
                    lx1,
                    ly0,
                    ly1
                );
            }
        }
        let hit = scene
            .hit_test_target(0, FpPt::from_f32(250.0), FpPt::from_f32(150.0))
            .expect("hit floating box");
        assert!(matches!(hit, HitTarget::FloatingShape { shape_id, .. } if shape_id == sh_id));
    }
}
