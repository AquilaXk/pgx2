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
    CellAlign, CharacterStyleSummary, ColumnStyleSummary, CommentSpan, DocumentMode,
    ExtendedCharacterStyle, ExtendedParagraphStyle, FacingPagesSpec, FloatingShape, FootnoteEntry,
    FootnoteLayoutPolicy, HyperlinkSpan, InlineImage, LinkedTextThreadGraph, ListKind,
    NumberAttachmentSpan, PageSetup, PagesChart, PagesEquation, PagesTable, ParagraphBreakPolicy,
    ParagraphStyleSummary, ResolvedTableCellVisual, SectionMasterSet, SectionStartKind,
    TextAlignment, TocDefinition, TocResolvedEntry, TrackedChangeSpan,
};
use pgx2_shaping::{OpenTypeFeatureSet, ShapedLine, ShapingWordCache, WritingMode};
use pgx2_table::{BncVertAlign, BorderLineStyle, BorderStroke, CellBorderBox};
use pgx2_wire::ObjectId;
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
#[non_exhaustive]
pub enum KoreanWrapMode {
    KeepAllWordBoundary,
    CjkCharacterBoundary,
}

#[derive(Debug, Clone)]
#[non_exhaustive]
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
    pub show_comments: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            wrap_mode: KoreanWrapMode::CjkCharacterBoundary,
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
            show_comments: false,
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
#[non_exhaustive]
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

/// Line decoration style for underline and strikethrough rendering.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextDecorationKind {
    #[default]
    Single,
    Double,
    Wavy,
}

/// Drop shadow parameters for inline text runs.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextShadowSpec {
    pub dx: FpPt,
    pub dy: FpPt,
    pub blur: FpPt,
    pub color_hex: String,
}

/// Rich inline typography effects attached via `PageScene::text_effects` sidecar.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineTextEffects {
    pub baseline_shift: FpPt,
    pub underline_kind: TextDecorationKind,
    pub underline_color_hex: Option<String>,
    pub underline_width: Option<FpPt>,
    pub underline_word_only: bool,
    pub strikethrough_kind: TextDecorationKind,
    pub strikethrough_color_hex: Option<String>,
    pub strikethrough_width: Option<FpPt>,
    pub strikethrough_word_only: bool,
    pub text_shadow: Option<TextShadowSpec>,
    pub outline_stroke_width: Option<FpPt>,
    pub outline_stroke_hex: Option<String>,
    pub gradient_start_hex: Option<String>,
    pub gradient_end_hex: Option<String>,
    pub gradient_angle_mdeg: i32,
    pub tracking_milli_em: i32,
}

impl Default for InlineTextEffects {
    fn default() -> Self {
        Self {
            baseline_shift: FpPt(0),
            underline_kind: TextDecorationKind::Single,
            underline_color_hex: None,
            underline_width: None,
            underline_word_only: false,
            strikethrough_kind: TextDecorationKind::Single,
            strikethrough_color_hex: None,
            strikethrough_width: None,
            strikethrough_word_only: false,
            text_shadow: None,
            outline_stroke_width: None,
            outline_stroke_hex: None,
            gradient_start_hex: None,
            gradient_end_hex: None,
            gradient_angle_mdeg: 0,
            tracking_milli_em: 0,
        }
    }
}

impl InlineTextEffects {
    /// Returns `true` when all extended inline effects are default/inactive.
    #[doc(hidden)]
    pub fn is_empty(&self) -> bool {
        self.baseline_shift.0 == 0
            && self.underline_kind == TextDecorationKind::Single
            && self.underline_color_hex.is_none()
            && self.underline_width.is_none()
            && !self.underline_word_only
            && self.strikethrough_kind == TextDecorationKind::Single
            && self.strikethrough_color_hex.is_none()
            && self.strikethrough_width.is_none()
            && !self.strikethrough_word_only
            && self.text_shadow.is_none()
            && self.outline_stroke_width.is_none()
            && self.gradient_start_hex.is_none()
            && self.tracking_milli_em == 0
    }
}

/// Positioned ruby annotation (`TSWP.RubyFieldArchive`) placed above a base text run.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RubyAnnotationOverlay {
    pub ruby_text: String,
    pub base_utf16_start: u32,
    pub base_utf16_end: u32,
    pub x: FpPt,
    pub baseline_y: FpPt,
    pub font_size: FpPt,
    pub color_hex: String,
    pub font_family: String,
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
    pub legacy_style: bool,
}

/// Quantized single-edge border descriptor for `TableCellVisualStyle`.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableCellBorderEdge {
    pub style: BorderLineStyle,
    pub width: FpPt,
    pub rgba: u32,
}

impl TableCellBorderEdge {
    /// Converts a `BorderStroke` into a fixed-point `TableCellBorderEdge`.
    #[doc(hidden)]
    pub fn from_stroke(s: BorderStroke) -> Self {
        Self {
            style: s.style,
            width: FpPt::from_f32(s.width_pt),
            rgba: s.rgba,
        }
    }

    /// Converts this edge back to a `BorderStroke`.
    #[doc(hidden)]
    pub fn to_stroke(self) -> BorderStroke {
        BorderStroke {
            style: self.style,
            width_pt: self.width.to_f32(),
            rgba: self.rgba,
        }
    }
}

/// Quantized local-space vector path verb for a table-cell inline image clip mask.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableCellMaskVerbQ26 {
    MoveTo(FpPt, FpPt),
    LineTo(FpPt, FpPt),
    CubicTo(FpPt, FpPt, FpPt, FpPt, FpPt, FpPt),
    Close,
}

/// Quantized inline image (and optional clip mask) anchored inside a table cell.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCellInlineImageLayout {
    pub asset_name: String,
    pub width: FpPt,
    pub height: FpPt,
    pub mask_verbs: Vec<TableCellMaskVerbQ26>,
}

/// Quantized styled text run inside a rich-text table cell paragraph.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCellRichRunLayout {
    pub text: String,
    pub font_family: Option<String>,
    pub font_size: Option<FpPt>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub fg_rgba: Option<u32>,
    pub capitalization: pgx2_model::TextCapitalization,
    pub tracking_milli_em: i32,
}

/// Quantized styled paragraph inside a rich-text table cell.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCellRichParagraphLayout {
    pub runs: Vec<TableCellRichRunLayout>,
    pub space_before: FpPt,
    pub space_after: FpPt,
    pub line_spacing_milli: u32,
    pub align: Option<CellAlign>,
}

/// Unified per-cell visual styling sidecar carried on `RenderedTableRow` for raster and PDF renderers.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCellVisualStyle {
    pub bg_fill_rgba: Option<u32>,
    pub fg_rgba: Option<u32>,
    pub font_family: String,
    pub font_size: FpPt,
    pub bold: bool,
    pub italic: bool,
    pub align: CellAlign,
    pub explicit_left: bool,
    pub v_align: BncVertAlign,
    pub borders: [Option<TableCellBorderEdge>; 4],
    pub row_span: u16,
    pub col_span: u16,
    pub padding: [FpPt; 4],
    pub is_header_row: bool,
    pub is_header_col: bool,
    pub is_footer_row: bool,
    pub legacy_style: bool,
    pub rich_paragraphs: Vec<TableCellRichParagraphLayout>,
    pub cell_image: Option<TableCellInlineImageLayout>,
}

impl TableCellVisualStyle {
    /// Converts a model-level `ResolvedTableCellVisual` into a layout-level sidecar entry.
    #[doc(hidden)]
    pub fn from_resolved(v: ResolvedTableCellVisual) -> Self {
        Self {
            bg_fill_rgba: v.bg_rgba,
            fg_rgba: v.fg_rgba,
            font_family: v.font_family,
            font_size: FpPt::from_f32(v.font_size_pt),
            bold: v.bold,
            italic: v.italic,
            align: v.align,
            explicit_left: v.explicit_left,
            v_align: v.vert_align,
            borders: [
                v.borders.top.map(TableCellBorderEdge::from_stroke),
                v.borders.right.map(TableCellBorderEdge::from_stroke),
                v.borders.bottom.map(TableCellBorderEdge::from_stroke),
                v.borders.left.map(TableCellBorderEdge::from_stroke),
            ],
            row_span: v.row_span,
            col_span: v.col_span,
            padding: [
                FpPt::from_f32(v.padding_pt[0]),
                FpPt::from_f32(v.padding_pt[1]),
                FpPt::from_f32(v.padding_pt[2]),
                FpPt::from_f32(v.padding_pt[3]),
            ],
            is_header_row: v.is_header_row,
            is_header_col: v.is_header_col,
            is_footer_row: v.is_footer_row,
            legacy_style: v.legacy_style,
            rich_paragraphs: v
                .rich_paragraphs
                .into_iter()
                .map(|p| TableCellRichParagraphLayout {
                    runs: p
                        .runs
                        .into_iter()
                        .map(|r| TableCellRichRunLayout {
                            text: r.text,
                            font_family: r.font_family,
                            font_size: r.font_size_pt.map(FpPt::from_f32),
                            bold: r.bold,
                            italic: r.italic,
                            fg_rgba: r.fg_rgba,
                            capitalization: r.capitalization,
                            tracking_milli_em: r
                                .tracking_em
                                .filter(|t| t.is_finite())
                                .map(|t| (t * 1000.0).round() as i32)
                                .unwrap_or(0),
                        })
                        .collect(),
                    space_before: FpPt::from_f32(p.space_before_pt),
                    space_after: FpPt::from_f32(p.space_after_pt),
                    line_spacing_milli: p
                        .line_spacing_mult
                        .filter(|m| m.is_finite() && *m > 0.2 && *m < 5.0)
                        .map(|m| (m * 1000.0).round() as u32)
                        .unwrap_or(1000),
                    align: p.align,
                })
                .collect(),
            cell_image: v.cell_image.map(|im| TableCellInlineImageLayout {
                asset_name: im.asset_name,
                width: FpPt::from_f32(im.width_pt),
                height: FpPt::from_f32(im.height_pt),
                mask_verbs: im
                    .mask_verbs
                    .into_iter()
                    .map(|mv| match mv {
                        pgx2_model::TableCellMaskVerb::MoveTo(x, y) => {
                            TableCellMaskVerbQ26::MoveTo(FpPt::from_f32(x), FpPt::from_f32(y))
                        }
                        pgx2_model::TableCellMaskVerb::LineTo(x, y) => {
                            TableCellMaskVerbQ26::LineTo(FpPt::from_f32(x), FpPt::from_f32(y))
                        }
                        pgx2_model::TableCellMaskVerb::CubicTo(x1, y1, x2, y2, x, y) => {
                            TableCellMaskVerbQ26::CubicTo(
                                FpPt::from_f32(x1),
                                FpPt::from_f32(y1),
                                FpPt::from_f32(x2),
                                FpPt::from_f32(y2),
                                FpPt::from_f32(x),
                                FpPt::from_f32(y),
                            )
                        }
                        pgx2_model::TableCellMaskVerb::Close => TableCellMaskVerbQ26::Close,
                        _ => TableCellMaskVerbQ26::Close,
                    })
                    .collect(),
            }),
        }
    }

    /// Returns the font size in points.
    #[doc(hidden)]
    pub fn font_size_pt(&self) -> f32 {
        self.font_size.to_f32()
    }

    /// Returns `[left, top, right, bottom]` cell padding in points.
    #[doc(hidden)]
    pub fn padding_pt(&self) -> [f32; 4] {
        [
            self.padding[0].to_f32(),
            self.padding[1].to_f32(),
            self.padding[2].to_f32(),
            self.padding[3].to_f32(),
        ]
    }

    /// Reconstructs the 4-edge `CellBorderBox`.
    #[doc(hidden)]
    pub fn border_box(&self) -> CellBorderBox {
        CellBorderBox::from_edges(
            self.borders[0].map(TableCellBorderEdge::to_stroke),
            self.borders[1].map(TableCellBorderEdge::to_stroke),
            self.borders[2].map(TableCellBorderEdge::to_stroke),
            self.borders[3].map(TableCellBorderEdge::to_stroke),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTableRow {
    pub height: FpPt,
    pub cells: Vec<RenderedTableCell>,
    /// Per-cell visual style sidecar aligned with `cells`.
    #[doc(hidden)]
    pub cell_visuals: Vec<TableCellVisualStyle>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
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
    /// Internal sidecar holding per-segment typography effects and ruby annotations.
    #[doc(hidden)]
    TextEffectsMetadata {
        effects: BTreeMap<(u32, usize), InlineTextEffects>,
        rubies: Vec<RubyAnnotationOverlay>,
    },
}

#[derive(Debug, Clone)]
#[non_exhaustive]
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

impl PageScene {
    /// Looks up the resolved `TableCellVisualStyle` sidecar for a `PagePrimitive::TableSlice` cell.
    #[doc(hidden)]
    pub fn table_cell_visual(
        &self,
        prim_index: usize,
        row_index: usize,
        col_index: usize,
    ) -> Option<&TableCellVisualStyle> {
        let PagePrimitive::TableSlice { rows, .. } = self.primitives.get(prim_index)? else {
            return None;
        };
        rows.get(row_index)?.cell_visuals.get(col_index)
    }

    /// Looks up extended inline typography effects for a positioned line segment.
    #[doc(hidden)]
    pub fn inline_text_effects(
        &self,
        line_utf16_start: u32,
        seg_index: usize,
    ) -> Option<&InlineTextEffects> {
        self.primitives.iter().rev().find_map(|p| match p {
            PagePrimitive::TextEffectsMetadata { effects, .. } => {
                effects.get(&(line_utf16_start, seg_index))
            }
            _ => None,
        })
    }

    /// Returns positioned ruby annotations on this page.
    #[doc(hidden)]
    pub fn ruby_annotations(&self) -> &[RubyAnnotationOverlay] {
        self.primitives
            .iter()
            .rev()
            .find_map(|p| match p {
                PagePrimitive::TextEffectsMetadata { rubies, .. } => Some(rubies.as_slice()),
                _ => None,
            })
            .unwrap_or(&[])
    }
}

#[derive(Debug, Clone)]
pub struct CachedDocMetadata {
    pub key: (ObjectId, u64),
    pub(crate) is_legacy09: bool,
    pub setup: PageSetup,
    pub document_mode: DocumentMode,
    pub facing_pages: FacingPagesSpec,
    pub section_masters: Vec<SectionMasterSet>,
    pub linked_threads: LinkedTextThreadGraph,
    pub toc_definitions: Vec<TocDefinition>,
    pub(crate) toc_level_overrides: BTreeMap<u8, (Option<String>, Option<f32>)>,
    #[allow(clippy::type_complexity)]
    pub(crate) toc_page_num_styles:
        BTreeMap<u8, (Option<bool>, Option<bool>, Option<pgx2_model::RgbaColor>)>,
    pub footnote_policy: FootnoteLayoutPolicy,
    pub break_policies: BTreeMap<ObjectId, ParagraphBreakPolicy>,
    pub style_map: BTreeMap<ObjectId, ParagraphStyleSummary>,
    pub char_styles: BTreeMap<ObjectId, CharacterStyleSummary>,
    #[doc(hidden)]
    pub extended_para_styles: BTreeMap<ObjectId, ExtendedParagraphStyle>,
    #[doc(hidden)]
    pub extended_char_styles: BTreeMap<ObjectId, ExtendedCharacterStyle>,
    pub(crate) drop_cap_styles: BTreeMap<ObjectId, pgx2_model::DropCapStyleSummary>,
    pub(crate) number_attachments: Vec<NumberAttachmentSpan>,
    pub list_styles: BTreeMap<ObjectId, ListKind>,
    pub(crate) list_style_metrics: BTreeMap<ObjectId, pgx2_model::ListStyleMetrics>,
    #[allow(clippy::type_complexity)]
    pub(crate) list_level_specs: BTreeMap<ObjectId, (Vec<u32>, Vec<String>, Vec<bool>)>,
    pub column_styles: BTreeMap<ObjectId, ColumnStyleSummary>,
    pub(crate) column_style_paddings: BTreeMap<ObjectId, [f32; 4]>,
    pub section_objects: BTreeMap<ObjectId, (String, SectionStartKind, bool)>,
    pub floating_shapes: Vec<FloatingShape>,
    pub drawable_scene: DrawableSceneLayer,
    pub alpha_images: BTreeMap<String, RasterImage>,
    pub inline_image_uris: BTreeMap<String, String>,
    pub raw_media_assets: Arc<BTreeMap<String, Vec<u8>>>,
    pub tables: Vec<PagesTable>,
    pub charts: Vec<PagesChart>,
    pub(crate) chart_overrides: BTreeMap<ObjectId, pgx2_chart::ChartStyleOverrides>,
    pub equations: Vec<PagesEquation>,
    pub images: Vec<InlineImage>,
    pub footnotes: Vec<FootnoteEntry>,
    pub(crate) footnote_para_style_ids: Vec<ObjectId>,
    pub hyperlinks: Vec<HyperlinkSpan>,
    pub comments: Vec<CommentSpan>,
    pub tracked_changes: Vec<TrackedChangeSpan>,
    pub tracked_change_color_hex: String,
    pub(crate) shape_extended_hints: BTreeMap<ObjectId, (u8, bool, bool)>,
    pub(crate) extra_char_effects: BTreeMap<ObjectId, InlineTextEffects>,
    pub(crate) ruby_runs: Vec<(u32, u32, String)>,
    pub(crate) smart_field_values: BTreeMap<u32, String>,
    pub(crate) section_page_dims: BTreeMap<ObjectId, (f32, f32)>,
}

#[derive(Debug, Clone, Default)]
pub struct LayoutMemoCache {
    pub(crate) entries: BTreeMap<u64, CachedShapedParagraph>,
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
    pub(crate) per_line_metrics: Vec<(i32, i32)>,
    pub(crate) between_pt_extra: i32,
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
#[non_exhaustive]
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
