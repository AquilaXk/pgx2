#![forbid(unsafe_code)]

//! Fixed-point coordinates, `LayoutConfig`, `PagePrimitive`, `PageScene`, and `SceneGraph`.

use crate::master_header_footer::{render_facing_spreads_svg, ResolvedPageMasterInfo};
use crate::pixel_grid::Dpi;
use crate::shaping_bridge::GlyphRenderMode;
use crate::svg_canvas::{render_single_page_svg, render_workspace_canvas_svg};
use crate::{
    LaidOutLinkedFrame, LaidOutTocPageSlice, LinkedThreadHitResult, LinkedThreadLayoutResult,
    OpenTypeMetrics, ThreadCaretLocation, TocConvergenceReport, TocNavigationHit,
};
use pgx2_contracts::{PointQ26, Q26Pt};
use pgx2_drawable::{DrawableHitResult, DrawableSceneLayer};
use pgx2_font::{FontFace, FontRegistry};
use pgx2_image::RasterImage;
use pgx2_model::{
    CellAlign, CharacterStyleSummary, ColumnStyleSummary, DocumentMode, FacingPagesSpec,
    FloatingShape, FootnoteEntry, FootnoteLayoutPolicy, HyperlinkSpan, InlineImage,
    LinkedTextThreadGraph, ListKind, PageSetup, PagesChart, PagesEquation, PagesTable,
    ParagraphBreakPolicy, ParagraphStyleSummary, SectionMasterSet, SectionStartKind, TextAlignment,
    TocDefinition, TocResolvedEntry, TrackedChangeSpan,
};
use pgx2_shaping::{OpenTypeFeatureSet, ShapedLine, ShapingWordCache, WritingMode};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Represents `FpPt` (fp pt) in `scene_types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FpPt(pub i32);

impl FpPt {
    /// Constant `SCALE` (SCALE).
    pub const SCALE: i32 = 64;

    /// Constructs `FpPt` via `from_f32`.
    #[inline]
    pub fn from_f32(pt: f32) -> Self {
        Self((pt * (Self::SCALE as f32)).round() as i32)
    }

    /// Converts `FpPt` using `to_f32`.
    #[inline]
    pub fn to_f32(self) -> f32 {
        (self.0 as f32) / (Self::SCALE as f32)
    }
}

/// Enumerates `KoreanWrapMode` variants for `scene_types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KoreanWrapMode {
    KeepAllWordBoundary,
    CjkCharacterBoundary,
}

/// Represents `LayoutConfig` (layout config) in `scene_types`.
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
    /// Executes `with_system_fonts` on `LayoutConfig`.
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

    /// Executes `active_shaping_face` on `LayoutConfig`.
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

    /// Executes `resolve_face_for_style` on `LayoutConfig`.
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

/// Represents `HitRect` (hit rect) in `scene_types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitRect {
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub x: FpPt,
    pub y: FpPt,
    pub width: FpPt,
    pub height: FpPt,
}

/// Represents `FloatingHitRect` (floating hit rect) in `scene_types`.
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

/// Enumerates `HitTarget` variants for `scene_types`.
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

/// Represents `InlineSegment` (inline segment) in `scene_types`.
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
    /// Executes `plain` on `InlineSegment`.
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

/// Represents `PositionedLine` (positioned line) in `scene_types`.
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

/// Represents `RenderedTableCell` (rendered table cell) in `scene_types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTableCell {
    pub display: String,
    pub align: CellAlign,
    pub bold: bool,
    pub shaded: bool,
    pub is_header: bool,
    pub legacy_style: bool,
}

/// Represents `RenderedTableRow` (rendered table row) in `scene_types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTableRow {
    pub height: FpPt,
    pub cells: Vec<RenderedTableCell>,
}

/// Enumerates `PagePrimitive` variants for `scene_types`.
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
        bezier_path: Option<String>,
        tail_arrow: bool,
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

/// Represents `PageScene` (page scene) in `scene_types`.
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

/// Represents `CachedDocMetadata` (cached doc metadata) in `scene_types`.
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

/// Represents `LayoutMemoCache` (layout memo cache) in `scene_types`.
#[derive(Debug, Clone, Default)]
pub struct LayoutMemoCache {
    pub(crate) entries: BTreeMap<u64, CachedShapedParagraph>,
    pub doc_meta: Option<CachedDocMetadata>,
    pub word_cache: ShapingWordCache,
    pub hits: usize,
    pub misses: usize,
    pub fast_patch_hits: usize,
}

/// Represents `CachedShapedParagraph` (cached shaped paragraph) in `scene_types`.
#[derive(Debug, Clone)]
pub struct CachedShapedParagraph {
    pub lines: Vec<(String, u32, u32, i32)>,
    pub shaped_lines: Vec<Option<ShapedLine>>,
    pub line_h: i32,
    pub baseline_off: i32,
}

/// Represents `BlockLayoutMetric` (block layout metric) in `scene_types`.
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

/// Represents `FloatingLayoutMetric` (floating layout metric) in `scene_types`.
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

/// Represents `SceneGraph` (scene graph) in `scene_types`.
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
    /// Executes `hit_test_target` on `SceneGraph`.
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

    /// Executes `hit_test_utf16` on `SceneGraph`.
    pub fn hit_test_utf16(&self, page_index: usize, x: FpPt, y: FpPt) -> Option<u32> {
        match self.hit_test_target(page_index, x, y)? {
            HitTarget::Body { utf16_offset } => Some(utf16_offset),
            HitTarget::FloatingShape { utf16_offset, .. } => Some(utf16_offset),
            HitTarget::LinkedFrame { utf16_offset, .. } => Some(utf16_offset),
            HitTarget::TocEntry { .. } => None,
        }
    }

    /// Executes `hit_test_glyph_utf16` on `SceneGraph`.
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

    /// Executes `hit_test_drawable` on `SceneGraph`.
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

    /// Executes `hit_test_linked_thread` on `SceneGraph`.
    pub fn hit_test_linked_thread(
        &self,
        graph: &LinkedTextThreadGraph,
        page_index: usize,
        x: FpPt,
        y: FpPt,
    ) -> Option<LinkedThreadHitResult> {
        self.thread_layout.hit_test_point(graph, page_index, x, y)
    }

    /// Executes `locate_thread_caret` on `SceneGraph`.
    pub fn locate_thread_caret(
        &self,
        thread_id: u32,
        utf16_offset: u32,
    ) -> Option<ThreadCaretLocation> {
        self.thread_layout.caret_for_utf16(thread_id, utf16_offset)
    }

    /// Executes `hit_test_toc_entry` on `SceneGraph`.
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

    /// Executes `render_page_svg` on `SceneGraph`.
    pub fn render_page_svg(&self, page_index: usize) -> Option<String> {
        self.render_page_svg_dpi(page_index, Dpi::Css96)
    }

    /// Executes `render_page_svg_dpi` on `SceneGraph`.
    pub fn render_page_svg_dpi(&self, page_index: usize, dpi: Dpi) -> Option<String> {
        let page = self.pages.get(page_index)?;
        Some(render_single_page_svg(page, dpi))
    }

    /// Executes `render_workspace_svg` on `SceneGraph`.
    pub fn render_workspace_svg(&self, dpi: Dpi) -> String {
        render_workspace_canvas_svg(self, dpi)
    }

    /// Executes `render_facing_spreads_svg` on `SceneGraph`.
    pub fn render_facing_spreads_svg(&self, dpi: Dpi) -> String {
        render_facing_spreads_svg(self, &self.facing_pages, dpi)
    }
}
