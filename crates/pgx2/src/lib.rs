#![forbid(unsafe_code)]

pub use pgx2_calc;
pub use pgx2_calc::{CalcValue, CellCoord, RecalcStats};
pub use pgx2_chart;
pub use pgx2_chart::{
    bind_and_render_chart_svg, decimate_lttb_with_extrema_bitset, naive_pairwise_place_labels,
    render_chart_group_svg, render_chart_standalone_svg, solve_chart_layout,
    solve_synchronized_dual_y_axes, AxisConfig, ChartAxisRole, ChartDigest64, ChartKind,
    ChartLayoutPlan, ChartPalette, ChartSeries, ChartSpec, ComboSeriesGlyph, CurveInterpolation,
    ErrorBarSpec, ExtremaKeepBitset, LabelOccupancyBitGrid, LegendPlacement, MarkerSymbol,
    SheetCellSpan, TrendlineKind,
};
pub use pgx2_equation;
pub use pgx2_equation::{
    compile_latex_equation, compile_mathml_equation, lookup_atom_spacing_mu_bitlut,
    math_node_to_mathml, naive_atom_spacing_mu, parse_latex_equation, parse_mathml_equation,
    render_equation_at_baseline_svg, render_equation_group_svg, render_equation_standalone_svg,
    typeset_math_node, AtomClass, CompiledEquationBundle, EquationDigest64, EquationError,
    MathNode, MathStyle, MathStyleLevel, TypesetEquation, TEX_ATOM_SPACING_BITLUT,
    TEX_SYMBOL_TABLE,
};
pub use pgx2_pdf;
pub use pgx2_pdf::{
    export_scene_to_pdf17, Pdf17InspectionReport, Pdf17Inspector, PdfContentStream,
    PdfDocumentBuilder, PdfError, PdfExportConfig, PdfExportStats, PdfFontTable,
};
pub use pgx2_raster;
pub use pgx2_raster::{
    blend_pixel_rgba8, blur_coverage_mask_3pass, compute_ssim_luma_rgba,
    compute_visual_parity_metrics, count_non_background_pixels,
    naive_point_in_poly_supersample_4x4, rasterize_path_coverage_4x4_popcnt,
    rasterize_segments_coverage_4x4_popcnt, render_page_scene_rgba,
    render_scene_pages_png_parallel, resize_rgba_bilinear, BlendMode, IncrementalPageFramebuffer,
    IntRectPx, PageRasterStats, PaintShader, PixelCoverageMask, RasterCanvas, RasterConfig,
    RasterError, RasterPath2D, StrokeStylePx, TileDirtyBitmask64, VisualParityMetrics,
};
pub use pgx2_table;
pub use pgx2_table::{
    BncHorizAlign, BncV5Cursor, BncVertAlign, CellBorderBox, CellDataFormat,
    ConditionalFormatRuleSet, MergeCellRole, MergeRegion, PackedTableBncArchive, TablePageSlice,
    TableSheetModel,
};

pub mod diagnostics;
pub mod interop_dx;

pub use diagnostics::{DiagnosticStage, Pgx2Diagnostic};
/// Ergonomic alias for structured actionable `pgx2` diagnostics with stage, code, and hint context.
pub type PgxError = Pgx2Diagnostic;
/// Ergonomic fluent builder alias for authoring Apple Pages documents.
pub type PagesBuilder = DocumentBuilder;

/// Fluent rendering options controlling DPI, font resolution, and raster output settings.
#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub dpi: u16,
    pub font_dir: Option<std::path::PathBuf>,
    pub use_system_fonts: bool,
    pub force_procedural_glyphs: bool,
    pub parallel_workers: usize,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            dpi: 96,
            font_dir: None,
            use_system_fonts: true,
            force_procedural_glyphs: false,
            parallel_workers: 4,
        }
    }
}

impl RenderOptions {
    pub fn with_dpi(mut self, dpi: u16) -> Self {
        self.dpi = dpi.max(36);
        self
    }

    pub fn with_font_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.font_dir = Some(dir.into());
        self
    }

    pub fn with_procedural_fallback(mut self, enabled: bool) -> Self {
        self.force_procedural_glyphs = enabled;
        self
    }

    pub fn to_raster_config(&self) -> RasterConfig {
        RasterConfig {
            dpi: self.dpi as u32,
            force_procedural_glyphs: self.force_procedural_glyphs,
            parallel_workers: self.parallel_workers.max(1),
            ..RasterConfig::default()
        }
    }
}
pub use interop_dx::{
    CancelToken, PagesWriteLoss, PagesWriteLossKind, PagesWriteReport, TabStopLeaderKind,
    TabStopSpec,
};
pub use pgx2_container::{classify_container_bytes, classify_container_path};
pub use pgx2_contracts::{
    Affine2DQ26, BudgetViolation, ContainerFormatKind, EngineCapabilityManifest, PgMicroPt,
    PointQ26, Q26Pt, RectQ26, SecurityBudget, SizeQ26, WaveDescriptor, WaveStatus, WorkCapsule,
};
pub use pgx2_crypto::{
    decrypt_zip_entries_all, decrypt_zip_entries_selective, encrypt_zip_entries_os_random,
    encrypt_zip_entries_seeded, inspect_encrypted_zip_entries, sha256_digest, CryptoError,
    DecryptionStats, EncryptedArchiveSummary, Iwpv2Verifier, IWPV2_DEFAULT_ITERATIONS,
};
pub use pgx2_drawable::{
    clip_polygon_to_rect_sutherland_hodgman, convex_hull_monotone_chain, naive_polygon_line_wrap,
    offset_closed_polygon_outward, offset_path_outward_polygons, path_contains_point,
    path_hits_stroke, polygon_area_abs_f32, polygon_centroid_f32, polygon_contains_point,
    polygon_signed_area_f32, preview_style_summary, render_standalone_drawable_svg,
    scanline_x_chords_for_polygons, segment_intersection, solve_connector_route,
    winding_number_polygon, ArcLengthSample, ArrowheadKind, BezierPath, ColorRgba8,
    ConnectorCurveKind, ConnectorEndpoint, ContourBandPlacement, ContourObstacle,
    ContourWrapBitGrid, CubicSegment, DashPattern, DrawableContent, DrawableError, DrawableFill,
    DrawableGraphicStyle, DrawableHitResult, DrawableHitZone, DrawableNode, DrawableSceneLayer,
    DrawableStroke, DrawableSvgEmitter, DrawableTransformSpec, DrawableWrapSpec, DropShadowSpec,
    FillRule, GradientStop, ImageFillTechnique, ImageMaskSpec, LineCap, LineJoin, MagnetAnchor,
    OffsetJoinStyle, PagesMaskPreset7, ParametricPresetSpec, PathArcLengthTable, PathVerb,
    PointF32, PresetShapeKind, RasterMediaSpec, RectF32, ReflectionSpec, RoutedConnectorGeometry,
    SubpathPolyline, VectorPathSource, WrapChordQ26, WrapFitMode, WrapSidePolicy,
    MSG_TSD_CONNECTION_LINE, MSG_TSD_GROUP, MSG_TSD_IMAGE, MSG_TSD_MASK, MSG_TSD_SHAPE,
};
pub use pgx2_edit::{
    BitRankUtfIndex, EditorSession, FusedReplaceInterval, ParagraphSpanIndex, Utf16Offset,
    Utf8Offset,
};
pub use pgx2_font::{
    assemble_sfnt_binary, AvarTable, BgraColorRecord, ColoredOutlineLayer, ColrLayerRecord,
    ColrTable, CpalTable, DesignGlyphOutline, DesignOutlineCmd, DesignPoint, FallbackScriptGroup,
    FontError, FontFace, FontRegistry, FontTableBitmask64, FvarTable, GlyphMap, GlyphOutline,
    GvarTable, HeadTable, HheaTable, HmtxTable, HvarTable, KernTable, MaxpTable, MorxTable,
    NameTable, NamedVariationInstance, Os2Table, OutlineCommand, PostTable, SbixTable,
    SfntDirectory, SfntFlavor, SfntTag, TrakTable, TtcDirectory, UnicodeRangeMask128, UvsLookup,
    VariationAxis, VheaTable, VmtxTable, VorgTable,
};
pub use pgx2_image::{
    adler32_fast, apply_exif_orientation_rgba, apply_image_adjustments,
    build_minimal_exif_tiff_orientation, compute_psnr_rgba_db, crc32_png, crc32_png_pair,
    crop_rgba_image, decode_base64, decode_bmp, decode_gif, decode_gif_animation, decode_image,
    decode_image_or_passthrough_placeholder, decode_jpeg, decode_png, decode_tiff,
    deflate_compress, encode_base64, encode_bmp_rgba, encode_gif_rgba, encode_jpeg_rgba,
    encode_png_rgba, encode_tiff_rgba, format_data_uri, inflate_deflate,
    naive_alpha_row_bounds_rgba, parse_exif_tiff_block, pixel_fingerprint_fnv1a64,
    premultiply_alpha_in_place, probe_image_header, raw_bytes_to_svg_data_uri_fast,
    rdp_simplify_closed_polygon_q26, resample_rgba_image, sniff_image_format, solve_fitted_rect_pt,
    unpremultiply_alpha_in_place, zlib_compress, zlib_decompress, AlphaMaskBitGrid,
    ChromaSubsampling, ColorModel, ExifMetadata, ExifOrientation, GifFrame, ImageAdjustments,
    ImageError, ImageFormat, ImageHeader, ImageScaleFit, PhysicalDpi, RasterImage, ResampleFilter,
    TiffCompression, PNG_SIGNATURE,
};
pub use pgx2_interop;
pub use pgx2_interop::{
    export_ir_to_docx, export_ir_to_epub3, export_ir_to_html5, export_pages_to_docx,
    export_pages_to_epub3, export_pages_to_html5, import_docx_to_pages, import_epub3_to_pages,
    import_html5_to_pages, omml_node_to_latex, verify_ocf_uncompressed_mimetype, DocxExportStats,
    DocxInspectionReport, DocxInspector, Epub3ExportStats, Epub3InspectionReport, Epub3Inspector,
    Html5ExportStats, InteropBlock, InteropDocumentIr, InteropError, InteropSpan, InteropTable,
    InteropTableCell,
};
pub use pgx2_layout::{
    compute_page_digests_fnv64, compute_single_page_digest_fnv64, render_facing_spreads_svg,
    solve_paragraph_line_split, BalancedColumnAssignment, BalancedColumnSolver, BandPlacement,
    BreakChainBitset, Dpi, EndnoteSectionBundle, FacingSpreadSlot, FloatingWrapBitGrid,
    FootnoteEndnotePaginator, FootnotePageSlice, FpPt, GlyphRenderMode, HitTarget, KoreanWrapMode,
    LaidOutLinkedFrame, LaidOutTocEntryLine, LaidOutTocPageSlice, LayoutConfig,
    LinkedFrameCapacityMask64, LinkedThreadFlowEngine, LinkedThreadHitResult,
    LinkedThreadLayoutResult, OpenTypeMetrics, PagePrimitive, PageScene, ParagraphBreakFlags64,
    ParagraphSplitDecision, ResolvedHeaderFooterBand, ResolvedPageMasterInfo,
    RichTablePaginatedPlan, SceneGraph, SpreadLayoutPlan, StampedMasterBackdrop,
    ThreadCaretLocation, ThreadLayoutSummary, TocConvergenceReport, TocFixedPointSolver,
    TocNavigationHit, TocPageDigest64, WrapObstacle,
};
pub use pgx2_legacy09::{
    export_iwa_to_pages09, gunzip_bytes, gzip_compress_bytes, migrate_pages09_to_iwa,
    open_pages09_dir, open_pages09_zip_bytes, parse_pages09_xml, write_pages09_xml,
    write_pages09_zip_bytes, Legacy09Error, Pages09Document,
};
pub use pgx2_model::{
    expand_smart_field_template, floating_shape_to_drawable_node, harvest_toc_candidates,
    parse_smart_field_template, AnnotationAuthorInfo, CanvasPageSpec, CellAlign, CellValue,
    CharacterStyleSummary, ColumnLayoutSpec, ColumnStyleSummary, CommentScope, CommentSpan,
    DocumentMode, EmbeddedMediaAsset, FacingPagesSpec, FloatingShape, FootnoteEntry,
    FootnoteLayoutPolicy, FootnoteMarkFormat, FootnoteNumberingRestart, FootnotePlacementKind,
    FrameColumnSpec, FrameInsetPadding, HeaderFooterSlotSpec, HeaderFooterTriad,
    HeadingSourceOrigin, HyperlinkSpan, InlineImage, LinkedTextFrame, LinkedTextThreadGraph,
    ListKind, MasterBackgroundWatermark, MasterBorderOrnament, MasterCapabilityMask64,
    PageNumberFormat, PageNumberStartMode, PageOrientation, PageParity, PageSetup, PagesChart,
    PagesDocument, PagesEquation, PagesSection, PagesTable, PaperPreset, ParaDataEntry,
    ParagraphBreakPolicy, RgbaColor, SectionMasterSet, SectionPageNumbering, SectionStartKind,
    ShapeAnchor, SmartFieldContext, SmartFieldToken, StyleRun, TableCell, TableRichCellStyle,
    TableRichMetadata, TextAlignment, TextWrapMode, ThreadColorTag, ThreadInlineLink,
    ThreadParagraphStyle, ThreadStoryStorage, TocCandidateHeading, TocDefinition, TocLeaderKind,
    TocLevelRule, TocNumberPosition, TocResolvedEntry, TocScope, TrackedChangeKind,
    TrackedChangeSpan, VerticalTextAlign,
};
pub use pgx2_query::{
    BlockMaxWandCorpusIndex, BlockZoneMap, Bloom256, CatalogStats, CorpusDocEntry,
    CorpusScanStrategy, CorpusSearchHit, CostBasedQueryPlanner, CostModel, EncryptedQueryError,
    ExplainAnalyzeReport, FloatingShapeZoneMap, LogicalPlan, OptimizationGoal, PageDirtyMask256,
    PhysicalPlan, PhysicalScanStrategy, PlannedQueryStats, QueryOptimizer, QueryPlan,
    QueryPredicate, StrategyCostEstimate, WandExecutionMetrics,
};
pub use pgx2_shaping::{
    analyze_line_break_opportunities, bidi_mirror_char, compose_hangul_nfd_preserving_utf16,
    compute_arabic_joining_forms, compute_cjk_optical_spacings_q26, decompose_hangul_syllable_nfd,
    find_word_hyphenation_points, justify_shaped_line_multi_priority, layout_vertical_paragraph,
    render_vertical_layout_svg, resolve_script_runs, segment_grapheme_clusters,
    solve_knuth_plass_breaks, ArabicJoiningType, ArabicPositionalForm, BidiClass, BidiParagraph,
    BreakClass, BreakKind, CjkLineWrapPolicy, CjkOpticalSpacingConfig, ClassDefTable,
    CoverageTable, GdefTable, GlyphClass, GlyphPosAdjust, GraphemeClusterSpan,
    HyphenBreakCandidate, JustificationPriority, JustifiedGlyphPosition, NormalizedTextMapping,
    OpenTypeFeatureSet, OptimalBreakSegment, ParagraphDirection, Script, ShapedGlyph, ShapedLine,
    ShapingWordCache, TextShaper, VerticalColumn, VerticalGlyphPlacement, VerticalLayoutParams,
    VerticalLayoutResult, VerticalOrientation, VisualBidiRun, WritingMode, YakumonoClass,
};
pub use pgx2_wire::{ColumnMask, ObjectId};

use pgx2_container::{read_zip_entries, write_stored_zip, ContainerError, PagesPackage};
use pgx2_model::{
    build_footnote_objects, build_hyperlink_object, build_inline_image_objects,
    encode_table_archive_objects, ModelError, OBJECT_REPLACEMENT_CHAR, SECTION_BREAK_CHAR,
};
use std::collections::BTreeMap;
use std::path::Path;

pub mod prelude {
    pub use crate::{
        AlphaMaskBitGrid, ArrowheadKind, BezierPath, CalcValue, CanvasPageSpec, CellAlign,
        CellBorderBox, CellCoord, CellDataFormat, CellValue, ChartAxisRole, ChartBuilder,
        ChartInspectionItem, ChartInspectionReport, ChartKind, ChartPalette, ChartSeries,
        ChartSpec, ColorRgba8, ColumnLayoutSpec, ComboSeriesGlyph, ConditionalFormatRuleSet,
        ConnectorCurveKind, ConnectorEndpoint, ContainerFormatKind, ContourWrapBitGrid,
        CurveInterpolation, DecryptionStats, DocumentBuilder, DocumentMode, Dpi, DrawableContent,
        DrawableFill, DrawableGraphicStyle, DrawableNode, DrawableSceneLayer, DrawableStroke,
        DrawableTransformSpec, DrawableWrapSpec, Editor, EmbeddedMediaAsset,
        EncryptedArchiveSummary, EngineCapabilityManifest, EquationInspectionItem,
        EquationInspectionReport, ErrorBarSpec, ExifOrientation, ExplainAnalyzeReport,
        FacingPagesSpec, FacingSpreadSlot, FillRule, FloatingBoxBuilder, FontFace, FontRegistry,
        FootnoteLayoutPolicy, FootnoteMarkFormat, FootnoteNumberingRestart, FootnotePlacementKind,
        FrameColumnSpec, FrameInsetPadding, GlyphRenderMode, HeaderFooterTriad, HitTarget,
        ImageAdjustments, ImageFormat, ImageHeader, ImageMaskSpec, ImageScaleFit, KoreanWrapMode,
        LayoutInspectionReport, LegendPlacement, LinkedTextFrame, LinkedTextThreadGraph,
        MagnetAnchor, MasterBackgroundWatermark, MasterBorderOrnament, MergeRegion,
        OpenTypeFeatureSet, PageDirtyMask256, PageNumberFormat, PageNumberStartMode,
        PageOrientation, PageParity, PagesChart, PagesEquation, PaperPreset, ParagraphBreakPolicy,
        ParagraphDirection, ParametricPresetSpec, Pgx2Diagnostic, PointF32, PresetShapeKind,
        RasterImage, RasterMediaSpec, RecalcStats, RectF32, ResampleFilter, RgbaColor,
        RichTablePaginatedPlan, SectionMasterSet, SectionPageNumbering, SectionStartKind,
        SecurityBudget, SfntTag, ShapeAnchor, ShapedLine, ShapingWordCache, SheetCellSpan, Span,
        SpreadLayoutPlan, TableBuilder, TableCell, TableInspectionItem, TableInspectionReport,
        TablePageSlice, TableRichMetadata, TableSheetModel, TextAlignment, TextShaper,
        TextWrapMode, ThreadColorTag, ThreadParagraphStyle, TiffCompression, TocConvergenceReport,
        TocDefinition, TocLeaderKind, TocScope, TrendlineKind, Utf16Offset, VectorPathSource,
        VerticalTextAlign, WrapFitMode, WrapSidePolicy, WritingMode,
    };
}

#[derive(Debug, Clone)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub url: Option<String>,
}

impl Span {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.to_string(),
            bold: false,
            italic: false,
            underline: false,
            url: None,
        }
    }

    pub fn bold(text: &str) -> Self {
        Self {
            bold: true,
            ..Self::plain(text)
        }
    }

    pub fn link(text: &str, url: &str) -> Self {
        Self {
            underline: true,
            url: Some(url.to_string()),
            ..Self::plain(text)
        }
    }
}

pub struct TableBuilder {
    name: String,
    cols: u32,
    col_widths_pt: Vec<f32>,
    row_height_pt: f32,
    header_rows: u32,
    repeat_header: bool,
    rows: Vec<Vec<TableCell>>,
    merges: Vec<(u32, u32, u16, u16)>,
    ext: TableRichMetadata,
}

impl TableBuilder {
    pub fn new(cols: u32) -> Self {
        Self {
            name: "표 1".to_string(),
            cols: cols.max(1),
            col_widths_pt: Vec::new(),
            row_height_pt: 24.0,
            header_rows: 0,
            repeat_header: true,
            rows: Vec::new(),
            merges: Vec::new(),
            ext: TableRichMetadata::default(),
        }
    }

    pub fn repeat_header(&mut self, repeat: bool) -> &mut Self {
        self.repeat_header = repeat;
        self
    }

    pub fn header_cols(&mut self, cols: u32) -> &mut Self {
        self.ext.header_cols = cols;
        self
    }

    pub fn footer_rows(&mut self, rows: u32) -> &mut Self {
        self.ext.footer_rows = rows;
        self
    }

    pub fn freeze_header_cols(&mut self, freeze: bool) -> &mut Self {
        self.ext.freeze_header_cols = freeze;
        self
    }

    pub fn formula(&mut self, row: u32, col: u32, formula: &str) -> &mut Self {
        let norm = if formula.trim_start().starts_with('=') {
            formula.trim().to_string()
        } else {
            format!("={}", formula.trim())
        };
        self.ext.formulas.insert((row, col), norm);
        self
    }

    pub fn format(&mut self, row: u32, col: u32, fmt: CellDataFormat) -> &mut Self {
        self.ext.formats.insert((row, col), fmt);
        self
    }

    pub fn conditional(
        &mut self,
        row: u32,
        col: u32,
        rules: ConditionalFormatRuleSet,
    ) -> &mut Self {
        self.ext.cond_rules.insert((row, col), rules);
        self
    }

    pub fn borders(&mut self, row: u32, col: u32, borders: CellBorderBox) -> &mut Self {
        self.ext.borders.insert((row, col), borders);
        self
    }

    pub fn merge(&mut self, row: u32, col: u32, row_span: u16, col_span: u16) -> &mut Self {
        self.merges
            .push((row, col, row_span.max(1), col_span.max(1)));
        self
    }

    pub fn name(&mut self, name: &str) -> &mut Self {
        self.name = name.to_string();
        self
    }

    pub fn column_widths_pt(&mut self, widths: &[f32]) -> &mut Self {
        self.col_widths_pt = widths.to_vec();
        self
    }

    pub fn row_height_pt(&mut self, h: f32) -> &mut Self {
        self.row_height_pt = h;
        self
    }

    pub fn header_row(&mut self, headers: &[(&str, CellAlign)]) -> &mut Self {
        let cells: Vec<TableCell> = headers
            .iter()
            .map(|(s, al)| TableCell::header(s, *al))
            .collect();
        self.rows.push(cells);
        self.header_rows += 1;
        self
    }

    pub fn row_cells(&mut self, cells: Vec<TableCell>) -> &mut Self {
        self.rows.push(cells);
        self
    }

    pub fn row_strings(&mut self, vals: &[&str]) -> &mut Self {
        let cells = vals.iter().map(|s| TableCell::text(s)).collect();
        self.rows.push(cells);
        self
    }
}

enum BoxParagraphSpec {
    Heading(String),
    Body(String),
}

enum BoxAnchorKind {
    Page(u32),
    TextAnchoredHere,
}

pub struct FloatingBoxBuilder {
    anchor_kind: BoxAnchorKind,
    x_pt: f32,
    y_pt: f32,
    width_pt: f32,
    height_pt: f32,
    corner_radius_pt: f32,
    padding_pt: [f32; 4],
    fill_color: Option<RgbaColor>,
    stroke_color: Option<RgbaColor>,
    stroke_width_pt: f32,
    has_shadow: bool,
    wrap_mode: TextWrapMode,
    vertical_align: VerticalTextAlign,
    internal_columns: ColumnLayoutSpec,
    z_order: u32,
    paragraphs: Vec<BoxParagraphSpec>,
}

impl Default for FloatingBoxBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl FloatingBoxBuilder {
    pub fn new() -> Self {
        Self {
            anchor_kind: BoxAnchorKind::Page(0),
            x_pt: 210.0,
            y_pt: 180.0,
            width_pt: 175.0,
            height_pt: 105.0,
            corner_radius_pt: 6.0,
            padding_pt: [11.0, 9.0, 11.0, 9.0],
            fill_color: Some(RgbaColor {
                r: 254,
                g: 252,
                b: 232,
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
            vertical_align: VerticalTextAlign::Top,
            internal_columns: ColumnLayoutSpec::single(),
            z_order: 1,
            paragraphs: Vec::new(),
        }
    }

    pub fn page(&mut self, page_index: u32) -> &mut Self {
        self.anchor_kind = BoxAnchorKind::Page(page_index);
        self
    }

    pub fn text_anchored_here(&mut self) -> &mut Self {
        self.anchor_kind = BoxAnchorKind::TextAnchoredHere;
        self
    }

    pub fn rect_pt(&mut self, x: f32, y: f32, width: f32, height: f32) -> &mut Self {
        self.x_pt = x;
        self.y_pt = y;
        self.width_pt = width.max(24.0);
        self.height_pt = height.max(18.0);
        self
    }

    pub fn corner_radius_pt(&mut self, r: f32) -> &mut Self {
        self.corner_radius_pt = r.max(0.0);
        self
    }

    pub fn padding_pt(&mut self, left: f32, top: f32, right: f32, bottom: f32) -> &mut Self {
        self.padding_pt = [left, top, right, bottom];
        self
    }

    pub fn fill_rgba(&mut self, r: u8, g: u8, b: u8, a: u8) -> &mut Self {
        self.fill_color = Some(RgbaColor { r, g, b, a });
        self
    }

    pub fn no_fill(&mut self) -> &mut Self {
        self.fill_color = None;
        self
    }

    pub fn stroke_rgba(&mut self, r: u8, g: u8, b: u8, a: u8, width_pt: f32) -> &mut Self {
        self.stroke_color = Some(RgbaColor { r, g, b, a });
        self.stroke_width_pt = width_pt.max(0.5);
        self
    }

    pub fn no_stroke(&mut self) -> &mut Self {
        self.stroke_color = None;
        self.stroke_width_pt = 0.0;
        self
    }

    pub fn shadow(&mut self, enabled: bool) -> &mut Self {
        self.has_shadow = enabled;
        self
    }

    pub fn wrap_around(&mut self, margin_pt: f32) -> &mut Self {
        self.wrap_mode = TextWrapMode::AroundBoundingBox { margin_pt };
        self
    }

    pub fn wrap_contour(&mut self, margin_pt: f32) -> &mut Self {
        self.wrap_mode = TextWrapMode::AroundContour { margin_pt };
        self
    }

    pub fn wrap_alpha(&mut self, margin_pt: f32, alpha_threshold: u8) -> &mut Self {
        self.wrap_mode = TextWrapMode::AroundAlphaChannel {
            margin_pt,
            alpha_threshold,
        };
        self
    }

    pub fn wrap_above_below(&mut self, margin_pt: f32) -> &mut Self {
        self.wrap_mode = TextWrapMode::AboveAndBelow { margin_pt };
        self
    }

    pub fn wrap_none_overlay(&mut self) -> &mut Self {
        self.wrap_mode = TextWrapMode::NoneOverlay;
        self
    }

    pub fn vertical_align(&mut self, align: VerticalTextAlign) -> &mut Self {
        self.vertical_align = align;
        self
    }

    pub fn internal_columns(&mut self, count: u32, gap_pt: f32) -> &mut Self {
        self.internal_columns = ColumnLayoutSpec::equal(count, gap_pt);
        self
    }

    pub fn z_order(&mut self, z: u32) -> &mut Self {
        self.z_order = z;
        self
    }

    pub fn heading(&mut self, text: &str) -> &mut Self {
        self.paragraphs
            .push(BoxParagraphSpec::Heading(text.to_string()));
        self
    }

    pub fn paragraph(&mut self, text: &str) -> &mut Self {
        self.paragraphs
            .push(BoxParagraphSpec::Body(text.to_string()));
        self
    }
}

enum StagedBlock {
    StyledParagraph {
        text: String,
        style_id: ObjectId,
        alignment: Option<TextAlignment>,
    },
    RichParagraph {
        spans: Vec<Span>,
        style_id: ObjectId,
    },
    ListItems {
        kind: ListKind,
        start_number: Option<u32>,
        level: u32,
        items: Vec<String>,
    },
    Callout {
        title: String,
        body: String,
    },
    Table(TableBuilder),
    Image {
        file_name: String,
        bytes: Vec<u8>,
        width_pt: f32,
        height_pt: f32,
    },
    FootnotedParagraph {
        prefix: String,
        note_text: String,
        suffix: String,
        alignment: TextAlignment,
    },
    SectionBreak {
        name: String,
        start_kind: SectionStartKind,
        columns: ColumnLayoutSpec,
        show_rule: bool,
    },
    FloatingTextBox(FloatingBoxBuilder),
    Drawable {
        node: DrawableNode,
        extra_media: Option<(String, Vec<u8>)>,
    },
    Chart(ChartBuilder),
    Equation {
        latex: String,
        font_size_pt: f32,
        display_mode: bool,
        color_rgba: u32,
    },
    InlineEquationParagraph {
        prefix: String,
        latex: String,
        suffix: String,
        font_size_pt: f32,
    },
}

pub struct ChartBuilder {
    pub spec: ChartSpec,
    floating_page: Option<(u32, f32, f32)>,
    z_order: u32,
}

impl ChartBuilder {
    pub fn new(title: &str, kind: ChartKind, width_pt: f32, height_pt: f32) -> Self {
        Self {
            spec: ChartSpec::new(title, kind, width_pt, height_pt),
            floating_page: None,
            z_order: 2,
        }
    }

    pub fn subtitle(&mut self, sub: &str) -> &mut Self {
        self.spec.subtitle = sub.to_string();
        self
    }

    pub fn palette(&mut self, palette: ChartPalette) -> &mut Self {
        self.spec.palette = palette;
        self
    }

    pub fn legend(&mut self, placement: LegendPlacement) -> &mut Self {
        self.spec.legend = placement;
        self
    }

    pub fn categories(&mut self, cats: &[&str]) -> &mut Self {
        self.spec.categories = cats.iter().map(|s| (*s).to_string()).collect();
        self
    }

    pub fn bind_categories(&mut self, qualified_a1: &str) -> &mut Self {
        self.spec.category_binding = SheetCellSpan::parse_qualified_a1(qualified_a1);
        self
    }

    pub fn primary_y_format(&mut self, prefix: &str, suffix: &str, decimals: u8) -> &mut Self {
        self.spec.primary_y_axis.value_prefix = prefix.to_string();
        self.spec.primary_y_axis.value_suffix = suffix.to_string();
        self.spec.primary_y_axis.decimals = decimals;
        self
    }

    pub fn secondary_y_format(&mut self, prefix: &str, suffix: &str, decimals: u8) -> &mut Self {
        self.spec.secondary_y_axis.value_prefix = prefix.to_string();
        self.spec.secondary_y_axis.value_suffix = suffix.to_string();
        self.spec.secondary_y_axis.decimals = decimals;
        self
    }

    pub fn add_series(&mut self, series: ChartSeries) -> &mut Self {
        self.spec.series.push(series);
        self
    }

    pub fn series_values(&mut self, name: &str, values: &[f64]) -> &mut Self {
        self.spec
            .series
            .push(ChartSeries::new(name, values.to_vec()));
        self
    }

    pub fn z_order(&mut self, z: u32) -> &mut Self {
        self.z_order = z;
        self
    }
}

pub struct DocumentBuilder {
    setup: PageSetup,
    layout_cfg: LayoutConfig,
    initial_columns: Option<(ColumnLayoutSpec, bool)>,
    blocks: Vec<StagedBlock>,
}

impl DocumentBuilder {
    pub fn a4_korean() -> Self {
        Self {
            setup: PageSetup::default(),
            layout_cfg: LayoutConfig::default(),
            initial_columns: None,
            blocks: Vec::new(),
        }
    }

    pub fn margins_pt(mut self, left: f32, right: f32, top: f32, bottom: f32) -> Self {
        self.setup.left_margin_pt = left;
        self.setup.right_margin_pt = right;
        self.setup.top_margin_pt = top;
        self.setup.bottom_margin_pt = bottom;
        self
    }

    pub fn header_footer(mut self, header: &str, footer: &str) -> Self {
        self.setup.header_text = header.to_string();
        self.setup.footer_text = footer.to_string();
        self
    }

    pub fn system_korean_fonts(mut self, regular_ttc: &Path, bold_ttc: &Path) -> Self {
        if let Ok(reg) = OpenTypeMetrics::load_path(regular_ttc, "KR") {
            self.layout_cfg.regular_font = Some(reg);
        }
        if let Ok(bld) = OpenTypeMetrics::load_path(bold_ttc, "KR") {
            self.layout_cfg.bold_font = Some(bld);
        }
        let budget = SecurityBudget::strict_default();
        if let Ok(sf) = FontFace::load_preferred_face(regular_ttc, "Regular", &budget) {
            self.layout_cfg.shaping_face = Some(sf);
        }
        if let Ok(bf) = FontFace::load_preferred_face(bold_ttc, "Bold", &budget) {
            self.layout_cfg.bold_shaping_face = Some(bf);
        }
        self
    }

    pub fn shaping_font(mut self, face: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(face);
        self
    }

    pub fn shaping_font_pair(mut self, regular: FontFace, bold: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(regular);
        self.layout_cfg.bold_shaping_face = Some(bold);
        self
    }

    pub fn system_font_registry(mut self) -> Self {
        let budget = SecurityBudget::strict_default();
        let reg = FontRegistry::with_system_defaults(&budget);
        if let Some(f0) = reg.face(0).cloned() {
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0);
            }
        }
        self.layout_cfg.font_registry = Some(reg);
        self
    }

    pub fn opentype_features(mut self, features: OpenTypeFeatureSet) -> Self {
        self.layout_cfg.opentype_features = features;
        self
    }

    pub fn writing_mode(mut self, mode: WritingMode) -> Self {
        self.layout_cfg.writing_mode = mode;
        if mode.is_vertical() {
            self.layout_cfg.opentype_features = OpenTypeFeatureSet::standard_vertical();
        }
        self
    }

    pub fn vector_glyph_outlines(mut self, enabled: bool) -> Self {
        self.layout_cfg.glyph_render_mode = if enabled {
            GlyphRenderMode::VectorOutlinePaths
        } else {
            GlyphRenderMode::NativeSvgText
        };
        self
    }

    pub fn knuth_plass_optimal_breaks(mut self, enabled: bool) -> Self {
        self.layout_cfg.use_knuth_plass = enabled;
        self
    }

    pub fn columns(mut self, count: u32, gap_pt: f32) -> Self {
        self.initial_columns = Some((ColumnLayoutSpec::equal(count, gap_pt), false));
        self
    }

    pub fn columns_with_rule(mut self, count: u32, gap_pt: f32, show_rule: bool) -> Self {
        self.initial_columns = Some((ColumnLayoutSpec::equal(count, gap_pt), show_rule));
        self
    }

    pub fn custom_columns(mut self, widths_pt: &[f32], gaps_pt: &[f32], show_rule: bool) -> Self {
        self.initial_columns = Some((
            ColumnLayoutSpec::NonEqual {
                widths_pt: widths_pt.to_vec(),
                gaps_pt: gaps_pt.to_vec(),
            },
            show_rule,
        ));
        self
    }

    pub fn section_break_columns(
        mut self,
        name: &str,
        start_kind: SectionStartKind,
        count: u32,
        gap_pt: f32,
        show_rule: bool,
    ) -> Self {
        self.blocks.push(StagedBlock::SectionBreak {
            name: name.to_string(),
            start_kind,
            columns: ColumnLayoutSpec::equal(count, gap_pt),
            show_rule,
        });
        self
    }

    pub fn section_break_custom_columns(
        mut self,
        name: &str,
        start_kind: SectionStartKind,
        widths_pt: &[f32],
        gaps_pt: &[f32],
        show_rule: bool,
    ) -> Self {
        self.blocks.push(StagedBlock::SectionBreak {
            name: name.to_string(),
            start_kind,
            columns: ColumnLayoutSpec::NonEqual {
                widths_pt: widths_pt.to_vec(),
                gaps_pt: gaps_pt.to_vec(),
            },
            show_rule,
        });
        self
    }

    pub fn floating_text_box<F>(mut self, f: F) -> Self
    where
        F: FnOnce(&mut FloatingBoxBuilder),
    {
        let mut fb = FloatingBoxBuilder::new();
        f(&mut fb);
        self.blocks.push(StagedBlock::FloatingTextBox(fb));
        self
    }

    pub fn drawable_node(mut self, node: DrawableNode) -> Self {
        self.blocks.push(StagedBlock::Drawable {
            node,
            extra_media: None,
        });
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn floating_preset_shape(
        mut self,
        page_index: u32,
        preset: ParametricPresetSpec,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
        rotation_deg: f32,
        style: DrawableGraphicStyle,
        wrap: DrawableWrapSpec,
        caption: &str,
    ) -> Self {
        let node = DrawableNode {
            id: ObjectId(0),
            page_index,
            z_order: (self.blocks.len() as u32) + 1,
            transform: DrawableTransformSpec::from_xywh(x_pt, y_pt, width_pt, height_pt)
                .with_rotation(rotation_deg),
            style,
            wrap,
            accessibility_description: preset.kind.canonical_name().to_string(),
            locked: false,
            content: DrawableContent::VectorShape {
                path_source: VectorPathSource::Preset(preset),
                text_caption: caption.to_string(),
            },
        };
        self.blocks.push(StagedBlock::Drawable {
            node,
            extra_media: None,
        });
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn floating_masked_image(
        mut self,
        page_index: u32,
        file_name: &str,
        bytes: Vec<u8>,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
        mask: Option<ImageMaskSpec>,
        wrap: DrawableWrapSpec,
    ) -> Self {
        let mut media = RasterMediaSpec::new(file_name, 0);
        media.mask = mask;
        let node = DrawableNode {
            id: ObjectId(0),
            page_index,
            z_order: (self.blocks.len() as u32) + 1,
            transform: DrawableTransformSpec::from_xywh(x_pt, y_pt, width_pt, height_pt),
            style: DrawableGraphicStyle::pages_image_frame(),
            wrap,
            accessibility_description: file_name.to_string(),
            locked: false,
            content: DrawableContent::RasterMedia(media),
        };
        self.blocks.push(StagedBlock::Drawable {
            node,
            extra_media: Some((file_name.to_string(), bytes)),
        });
        self
    }

    pub fn heading1(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(102),
            alignment: None,
        });
        self
    }

    pub fn heading2(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(103),
            alignment: None,
        });
        self
    }

    pub fn paragraph(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(101),
            alignment: None,
        });
        self
    }

    pub fn paragraph_justified(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(101),
            alignment: Some(TextAlignment::Justified),
        });
        self
    }

    pub fn rich_paragraph(mut self, spans: Vec<Span>) -> Self {
        self.blocks.push(StagedBlock::RichParagraph {
            spans,
            style_id: ObjectId(101),
        });
        self
    }

    pub fn bullet_list(mut self, items: &[&str]) -> Self {
        self.blocks.push(StagedBlock::ListItems {
            kind: ListKind::Bullet,
            start_number: None,
            level: 0,
            items: items.iter().map(|s| s.to_string()).collect(),
        });
        self
    }

    pub fn numbered_list(mut self, start_at: u32, items: &[&str]) -> Self {
        self.blocks.push(StagedBlock::ListItems {
            kind: ListKind::Numbered,
            start_number: Some(start_at),
            level: 0,
            items: items.iter().map(|s| s.to_string()).collect(),
        });
        self
    }

    pub fn callout(mut self, title: &str, body: &str) -> Self {
        self.blocks.push(StagedBlock::Callout {
            title: title.to_string(),
            body: body.to_string(),
        });
        self
    }

    pub fn table<F>(mut self, cols: u32, f: F) -> Self
    where
        F: FnOnce(&mut TableBuilder),
    {
        let mut tb = TableBuilder::new(cols);
        f(&mut tb);
        self.blocks.push(StagedBlock::Table(tb));
        self
    }

    pub fn chart<F>(
        mut self,
        title: &str,
        kind: ChartKind,
        width_pt: f32,
        height_pt: f32,
        f: F,
    ) -> Self
    where
        F: FnOnce(&mut ChartBuilder),
    {
        let mut cb = ChartBuilder::new(title, kind, width_pt, height_pt);
        f(&mut cb);
        self.blocks.push(StagedBlock::Chart(cb));
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn floating_chart<F>(
        mut self,
        page_index: u32,
        x_pt: f32,
        y_pt: f32,
        title: &str,
        kind: ChartKind,
        width_pt: f32,
        height_pt: f32,
        f: F,
    ) -> Self
    where
        F: FnOnce(&mut ChartBuilder),
    {
        let mut cb = ChartBuilder::new(title, kind, width_pt, height_pt);
        cb.floating_page = Some((page_index, x_pt, y_pt));
        f(&mut cb);
        self.blocks.push(StagedBlock::Chart(cb));
        self
    }

    pub fn display_equation(mut self, latex: &str, font_size_pt: f32) -> Self {
        self.blocks.push(StagedBlock::Equation {
            latex: latex.to_string(),
            font_size_pt,
            display_mode: true,
            color_rgba: 0x0F17_2AFF,
        });
        self
    }

    pub fn inline_equation(mut self, latex: &str, font_size_pt: f32) -> Self {
        self.blocks.push(StagedBlock::Equation {
            latex: latex.to_string(),
            font_size_pt,
            display_mode: false,
            color_rgba: 0x0F17_2AFF,
        });
        self
    }

    pub fn paragraph_with_inline_equation(
        mut self,
        prefix: &str,
        latex: &str,
        suffix: &str,
        font_size_pt: f32,
    ) -> Self {
        self.blocks.push(StagedBlock::InlineEquationParagraph {
            prefix: prefix.to_string(),
            latex: latex.to_string(),
            suffix: suffix.to_string(),
            font_size_pt,
        });
        self
    }

    pub fn inline_image(
        mut self,
        file_name: &str,
        bytes: Vec<u8>,
        width_pt: f32,
        height_pt: f32,
    ) -> Self {
        self.blocks.push(StagedBlock::Image {
            file_name: file_name.to_string(),
            bytes,
            width_pt,
            height_pt,
        });
        self
    }

    pub fn paragraph_with_footnote(
        mut self,
        prefix: &str,
        note_text: &str,
        suffix: &str,
        alignment: TextAlignment,
    ) -> Self {
        self.blocks.push(StagedBlock::FootnotedParagraph {
            prefix: prefix.to_string(),
            note_text: note_text.to_string(),
            suffix: suffix.to_string(),
            alignment,
        });
        self
    }

    pub fn build_editor(self) -> Result<Editor, Pgx2Diagnostic> {
        let mut doc = PagesDocument::new_with_setup("", self.setup)?;
        let mut snap = doc.read_body_snapshot()?;
        snap.text.clear();
        snap.para_runs.clear();

        if let Some((init_cols, show_rule)) = self.initial_columns {
            let cid = doc.create_column_style("InitialColumns", true, &init_cols, show_rule)?;
            snap.column_runs = vec![StyleRun {
                utf16_index: 0,
                style_id: Some(cid),
            }];
        }

        let box_heading_style_id = {
            let sid = doc.allocate_object_id()?;
            let sobj = pgx2_model::build_paragraph_style_full(
                sid,
                doc.stylesheet_id,
                "BoxHeading",
                "",
                Some(ObjectId(103)),
                true,
                TextAlignment::Left,
                false,
                false,
                false,
                0.0,
                0.0,
                0.0,
                3.0,
                10.5,
                true,
            );
            doc.upsert_stylesheet_style(sobj)?;
            sid
        };
        let box_body_style_id = {
            let sid = doc.allocate_object_id()?;
            let sobj = pgx2_model::build_paragraph_style_full(
                sid,
                doc.stylesheet_id,
                "BoxBody",
                "",
                Some(ObjectId(101)),
                true,
                TextAlignment::Left,
                false,
                false,
                false,
                0.0,
                0.0,
                0.0,
                3.0,
                9.5,
                false,
            );
            doc.upsert_stylesheet_style(sobj)?;
            sid
        };

        let mut u16_pos = 0u32;
        let mut first = true;
        let mut pending_section_start: Option<(ObjectId, ObjectId)> = None;

        let push_sep = |text: &mut String,
                        pos: &mut u32,
                        is_first: &mut bool,
                        sec_runs: &mut Vec<StyleRun>,
                        col_runs: &mut Vec<StyleRun>,
                        pending: &mut Option<(ObjectId, ObjectId)>| {
            if !*is_first {
                text.push('\n');
                *pos += 1;
            }
            *is_first = false;
            if let Some((sec_id, col_id)) = pending.take() {
                sec_runs.push(StyleRun {
                    utf16_index: *pos,
                    style_id: Some(sec_id),
                });
                col_runs.push(StyleRun {
                    utf16_index: *pos,
                    style_id: Some(col_id),
                });
            }
        };

        for blk in self.blocks {
            match blk {
                StagedBlock::SectionBreak {
                    name,
                    start_kind,
                    columns,
                    show_rule,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push(SECTION_BREAK_CHAR);
                    u16_pos += 1;
                    let sec_id = doc.create_section(&name, start_kind)?;
                    let cont = start_kind == SectionStartKind::ContinuousSamePage;
                    let col_id = doc.create_column_style(&name, cont, &columns, show_rule)?;
                    pending_section_start = Some((sec_id, col_id));
                }
                StagedBlock::FloatingTextBox(fb) => {
                    let shape_id = doc.allocate_object_id()?;
                    let storage_id = doc.allocate_object_id()?;
                    let style_id = doc.allocate_object_id()?;

                    let mut box_text = String::new();
                    let mut box_para_runs = Vec::new();
                    let mut box_u16 = 0u32;
                    for (idx, p) in fb.paragraphs.iter().enumerate() {
                        if idx > 0 {
                            box_text.push('\n');
                            box_u16 += 1;
                        }
                        match p {
                            BoxParagraphSpec::Heading(t) => {
                                box_para_runs.push(StyleRun {
                                    utf16_index: box_u16,
                                    style_id: Some(box_heading_style_id),
                                });
                                box_text.push_str(t);
                                box_u16 += t.encode_utf16().count() as u32;
                            }
                            BoxParagraphSpec::Body(t) => {
                                box_para_runs.push(StyleRun {
                                    utf16_index: box_u16,
                                    style_id: Some(box_body_style_id),
                                });
                                box_text.push_str(t);
                                box_u16 += t.encode_utf16().count() as u32;
                            }
                        }
                    }

                    let anchor = match fb.anchor_kind {
                        BoxAnchorKind::Page(p) => ShapeAnchor::PageFloating { page_index: p },
                        BoxAnchorKind::TextAnchoredHere => {
                            push_sep(
                                &mut snap.text,
                                &mut u16_pos,
                                &mut first,
                                &mut snap.section_runs,
                                &mut snap.column_runs,
                                &mut pending_section_start,
                            );
                            snap.para_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(ObjectId(101)),
                            });
                            snap.list_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                            let att_id = doc.allocate_object_id()?;
                            let anchor_u16 = u16_pos;
                            snap.attachment_runs.push(StyleRun {
                                utf16_index: anchor_u16,
                                style_id: Some(att_id),
                            });
                            snap.text.push(OBJECT_REPLACEMENT_CHAR);
                            u16_pos += 1;
                            ShapeAnchor::TextAnchored {
                                attachment_id: att_id,
                                anchor_utf16: anchor_u16,
                            }
                        }
                    };

                    let shape = FloatingShape {
                        shape_id,
                        style_id: Some(style_id),
                        storage_id,
                        anchor,
                        x_pt: fb.x_pt,
                        y_pt: fb.y_pt,
                        width_pt: fb.width_pt,
                        height_pt: fb.height_pt,
                        corner_radius_pt: fb.corner_radius_pt,
                        padding_pt: fb.padding_pt,
                        fill_color: fb.fill_color,
                        stroke_color: fb.stroke_color,
                        stroke_width_pt: fb.stroke_width_pt,
                        has_shadow: fb.has_shadow,
                        wrap_mode: fb.wrap_mode,
                        vertical_align: fb.vertical_align,
                        internal_columns: fb.internal_columns,
                        z_order: fb.z_order,
                        text: box_text,
                        para_runs: box_para_runs,
                        char_runs: Vec::new(),
                    };
                    doc.register_floating_shape(&shape)?;
                }
                StagedBlock::Drawable {
                    mut node,
                    extra_media,
                } => {
                    if node.id.0 == 0 {
                        node.id = doc.allocate_object_id()?;
                    }
                    if let Some((fname, raw)) = extra_media {
                        let did = doc.register_media_asset(&fname, raw)?;
                        if let DrawableContent::RasterMedia(ref mut rm) = node.content {
                            rm.data_id = did;
                        }
                    }
                    doc.upsert_drawable_node(node)?;
                }
                StagedBlock::StyledParagraph {
                    text,
                    style_id,
                    alignment,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    let sid = match alignment {
                        Some(al) => doc.synthesize_alignment_variation(style_id, al)?,
                        None => style_id,
                    };
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(sid),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push_str(&text);
                    u16_pos += text.encode_utf16().count() as u32;
                }
                StagedBlock::RichParagraph { spans, style_id } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(style_id),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    for sp in spans {
                        let sp_len = sp.text.encode_utf16().count() as u32;
                        if sp.bold || sp.italic || sp.underline {
                            let cid = doc.allocate_object_id()?;
                            let cobj = pgx2_model::build_character_style_object(
                                cid,
                                doc.stylesheet_id,
                                &CharacterStyleSummary {
                                    id: cid,
                                    bold: sp.bold,
                                    italic: sp.italic,
                                    underline: sp.underline,
                                    color: if sp.url.is_some() {
                                        Some(RgbaColor::ACCENT_BLUE)
                                    } else {
                                        None
                                    },
                                    ..CharacterStyleSummary::default()
                                },
                            );
                            doc.upsert_stylesheet_style(cobj)?;
                            snap.char_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(cid),
                            });
                        } else {
                            snap.char_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                        }
                        if let Some(url) = sp.url {
                            let lid = doc.allocate_object_id()?;
                            let lobj = build_hyperlink_object(lid, &url, sp_len);
                            doc.upsert_document_objects(vec![lobj])?;
                            if snap.smartfield_runs.is_empty() && u16_pos > 0 {
                                snap.smartfield_runs.push(StyleRun {
                                    utf16_index: 0,
                                    style_id: None,
                                });
                            }
                            snap.smartfield_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(lid),
                            });
                            snap.smartfield_runs.push(StyleRun {
                                utf16_index: u16_pos + sp_len,
                                style_id: None,
                            });
                        }
                        snap.text.push_str(&sp.text);
                        u16_pos += sp_len;
                    }
                    snap.char_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                }
                StagedBlock::ListItems {
                    kind,
                    start_number,
                    level,
                    items,
                } => {
                    let list_sid = match kind {
                        ListKind::Bullet => ObjectId(105),
                        ListKind::Numbered => ObjectId(106),
                        ListKind::None => ObjectId(105),
                    };
                    for (idx, item) in items.iter().enumerate() {
                        push_sep(
                            &mut snap.text,
                            &mut u16_pos,
                            &mut first,
                            &mut snap.section_runs,
                            &mut snap.column_runs,
                            &mut pending_section_start,
                        );
                        snap.para_runs.push(StyleRun {
                            utf16_index: u16_pos,
                            style_id: Some(ObjectId(101)),
                        });
                        snap.list_runs.push(StyleRun {
                            utf16_index: u16_pos,
                            style_id: Some(list_sid),
                        });
                        snap.para_data.push(ParaDataEntry {
                            utf16_index: u16_pos,
                            first: level,
                            second: 0,
                        });
                        if idx == 0 {
                            if let Some(st) = start_number {
                                snap.para_starts.push(ParaDataEntry {
                                    utf16_index: u16_pos,
                                    first: st,
                                    second: 0,
                                });
                            }
                        }
                        snap.text.push_str(item);
                        u16_pos += item.encode_utf16().count() as u32;
                    }
                }
                StagedBlock::Callout { title, body } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(104)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let combined = format!("[{}] {}", title, body);
                    snap.text.push_str(&combined);
                    u16_pos += combined.encode_utf16().count() as u32;
                }
                StagedBlock::Table(tb) => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let att_id = doc.allocate_object_id()?;
                    let info_id = doc.allocate_object_id()?;
                    let model_id = doc.allocate_object_id()?;
                    let tile_id = doc.allocate_object_id()?;
                    let str_id = doc.allocate_object_id()?;

                    let col_widths = if tb.col_widths_pt.is_empty() {
                        let avail = doc.page_setup()?.page_width_pt
                            - doc.page_setup()?.left_margin_pt
                            - doc.page_setup()?.right_margin_pt;
                        vec![avail / (tb.cols as f32); tb.cols as usize]
                    } else {
                        tb.col_widths_pt
                    };
                    let mut cells_map = BTreeMap::new();
                    for (ri, rvec) in tb.rows.iter().enumerate() {
                        for (ci, c) in rvec.iter().enumerate() {
                            cells_map.insert((ri as u32, ci as u32), c.clone());
                        }
                    }
                    let mut total_rows = tb.rows.len() as u32;
                    for &(mr, mc, rs, cs) in &tb.merges {
                        if mc < tb.cols {
                            total_rows = total_rows.max(mr.saturating_add(rs as u32));
                            let ent = cells_map.entry((mr, mc)).or_default();
                            ent.row_span = rs;
                            ent.col_span = cs;
                        }
                    }
                    for &(fr, fc) in tb.ext.formulas.keys() {
                        if fc < tb.cols {
                            total_rows = total_rows.max(fr.saturating_add(1));
                            cells_map.entry((fr, fc)).or_default();
                        }
                    }
                    let ptbl = PagesTable {
                        attachment_id: att_id,
                        table_info_id: info_id,
                        table_model_id: model_id,
                        tile_id,
                        string_table_id: str_id,
                        anchor_utf16: u16_pos,
                        name: tb.name,
                        rows: total_rows,
                        cols: tb.cols,
                        header_rows: tb.header_rows,
                        repeat_header_rows: tb.repeat_header,
                        col_widths_pt: col_widths,
                        default_row_height_pt: tb.row_height_pt,
                        cells: cells_map,
                        ext: tb.ext,
                    };
                    let objs = encode_table_archive_objects(&ptbl);
                    doc.upsert_document_objects(objs)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                StagedBlock::Image {
                    file_name,
                    bytes,
                    width_pt,
                    height_pt,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let data_id = doc.register_media_asset(&file_name, bytes)?;
                    let att_id = doc.allocate_object_id()?;
                    let img_id = doc.allocate_object_id()?;
                    let img = InlineImage {
                        attachment_id: att_id,
                        image_id: img_id,
                        data_id,
                        anchor_utf16: u16_pos,
                        file_name,
                        width_pt,
                        height_pt,
                    };
                    let (a_obj, i_obj) = build_inline_image_objects(&img);
                    doc.upsert_document_objects(vec![a_obj, i_obj])?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                StagedBlock::FootnotedParagraph {
                    prefix,
                    note_text,
                    suffix,
                    alignment,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    let sid = doc.synthesize_alignment_variation(ObjectId(101), alignment)?;
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(sid),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push_str(&prefix);
                    u16_pos += prefix.encode_utf16().count() as u32;

                    let fn_att = doc.allocate_object_id()?;
                    let fn_st = doc.allocate_object_id()?;
                    let (fa, fs) =
                        build_footnote_objects(fn_att, fn_st, doc.stylesheet_id, &note_text);
                    doc.upsert_document_objects(vec![fa, fs])?;
                    snap.footnote_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(fn_att),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;

                    snap.text.push_str(&suffix);
                    u16_pos += suffix.encode_utf16().count() as u32;
                }
                StagedBlock::Chart(cb) => {
                    let chart_id = doc.allocate_object_id()?;
                    let (anchor, x_pt, y_pt) = match cb.floating_page {
                        Some((pidx, fx, fy)) => {
                            (ShapeAnchor::PageFloating { page_index: pidx }, fx, fy)
                        }
                        None => {
                            push_sep(
                                &mut snap.text,
                                &mut u16_pos,
                                &mut first,
                                &mut snap.section_runs,
                                &mut snap.column_runs,
                                &mut pending_section_start,
                            );
                            snap.para_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(ObjectId(101)),
                            });
                            snap.list_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                            let att_id = doc.allocate_object_id()?;
                            let anchor_u16 = u16_pos;
                            snap.attachment_runs.push(StyleRun {
                                utf16_index: anchor_u16,
                                style_id: Some(att_id),
                            });
                            snap.text.push(OBJECT_REPLACEMENT_CHAR);
                            u16_pos += 1;
                            (
                                ShapeAnchor::TextAnchored {
                                    attachment_id: att_id,
                                    anchor_utf16: anchor_u16,
                                },
                                0.0,
                                0.0,
                            )
                        }
                    };
                    doc.upsert_chart(&PagesChart {
                        chart_id,
                        anchor,
                        x_pt,
                        y_pt,
                        z_order: cb.z_order,
                        spec: cb.spec,
                    })?;
                }
                StagedBlock::Equation {
                    latex,
                    font_size_pt,
                    display_mode,
                    color_rgba,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let att_id = doc.allocate_object_id()?;
                    let eq_id = doc.allocate_object_id()?;
                    let anchor = ShapeAnchor::TextAnchored {
                        attachment_id: att_id,
                        anchor_utf16: u16_pos,
                    };
                    let eq = PagesEquation::from_latex(
                        eq_id,
                        anchor,
                        &latex,
                        display_mode,
                        font_size_pt,
                        color_rgba,
                        &SecurityBudget::strict_default(),
                    )?;
                    doc.upsert_equation(&eq)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                StagedBlock::InlineEquationParagraph {
                    prefix,
                    latex,
                    suffix,
                    font_size_pt,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push_str(&prefix);
                    u16_pos += prefix.encode_utf16().count() as u32;

                    let att_id = doc.allocate_object_id()?;
                    let eq_id = doc.allocate_object_id()?;
                    let anchor = ShapeAnchor::TextAnchored {
                        attachment_id: att_id,
                        anchor_utf16: u16_pos,
                    };
                    let eq = PagesEquation::from_latex(
                        eq_id,
                        anchor,
                        &latex,
                        false,
                        font_size_pt,
                        0x0F17_2AFF,
                        &SecurityBudget::strict_default(),
                    )?;
                    doc.upsert_equation(&eq)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;

                    snap.text.push_str(&suffix);
                    u16_pos += suffix.encode_utf16().count() as u32;
                }
            }
        }

        if let Some((sec_id, col_id)) = pending_section_start.take() {
            snap.text.push('\n');
            u16_pos += 1;
            snap.section_runs.push(StyleRun {
                utf16_index: u16_pos,
                style_id: Some(sec_id),
            });
            snap.column_runs.push(StyleRun {
                utf16_index: u16_pos,
                style_id: Some(col_id),
            });
        }

        if snap.para_runs.is_empty() {
            snap.para_runs.push(StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(101)),
            });
        }
        doc.write_body_snapshot(&snap)?;
        Ok(Editor::from_session(
            EditorSession::new(doc),
            self.layout_cfg,
        ))
    }
}

pub struct BatchTx {
    staged: Vec<FusedReplaceInterval>,
}

impl BatchTx {
    pub fn replace(&mut self, start_u16: u32, end_u16: u32, text: &str) -> &mut Self {
        self.staged.push(FusedReplaceInterval {
            start_utf16: start_u16,
            end_utf16: end_u16,
            replacement: text.to_string(),
        });
        self
    }

    pub fn insert(&mut self, pos_u16: u32, text: &str) -> &mut Self {
        self.replace(pos_u16, pos_u16, text)
    }
}

pub struct Editor {
    pub session: EditorSession,
    pub optimizer: QueryOptimizer,
    pub layout_cfg: LayoutConfig,
}

impl Editor {
    pub fn from_session(session: EditorSession, layout_cfg: LayoutConfig) -> Self {
        Self {
            session,
            optimizer: QueryOptimizer::new(),
            layout_cfg,
        }
    }

    pub fn inspect_font_path(path: &Path, face_index: usize) -> Result<FontFace, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(FontFace::load_path(path, face_index, &budget)?)
    }

    pub fn inspect_bytes(
        bytes: &[u8],
    ) -> Result<(ContainerFormatKind, Option<EncryptedArchiveSummary>), Pgx2Diagnostic> {
        let kind = classify_container_bytes(bytes)?;
        let enc = if kind.is_encrypted() {
            let entries = read_zip_entries(bytes)?;
            inspect_encrypted_zip_entries(&entries)?
        } else {
            None
        };
        Ok((kind, enc))
    }

    pub fn inspect_path(
        path: &Path,
    ) -> Result<(ContainerFormatKind, Option<EncryptedArchiveSummary>), Pgx2Diagnostic> {
        if path.is_dir() {
            let kind = classify_container_path(path)?;
            return Ok((kind, None));
        }
        let bytes = std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        Self::inspect_bytes(&bytes)
    }

    pub fn open_bytes(bytes: &[u8]) -> Result<Self, Pgx2Diagnostic> {
        let doc = match PagesDocument::open_zip_bytes(bytes) {
            Ok(d) => d,
            Err(ModelError::Container(ContainerError::LegacyIwork09Unsupported)) => {
                let budget = SecurityBudget::strict_default();
                let doc09 = open_pages09_zip_bytes(bytes, &budget)?;
                migrate_pages09_to_iwa(&doc09)?
            }
            Err(e) => return Err(Pgx2Diagnostic::from(e)),
        };
        Ok(Self::from_session(
            EditorSession::new(doc),
            LayoutConfig::with_system_fonts(),
        ))
    }

    pub fn open_path(path: &Path) -> Result<Self, Pgx2Diagnostic> {
        let doc = match PagesDocument::open_path(path) {
            Ok(d) => d,
            Err(ModelError::Container(ContainerError::LegacyIwork09Unsupported)) => {
                let budget = SecurityBudget::strict_default();
                let doc09 = if path.is_dir() {
                    open_pages09_dir(path, &budget)?
                } else {
                    let bytes =
                        std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
                    open_pages09_zip_bytes(&bytes, &budget)?
                };
                migrate_pages09_to_iwa(&doc09)?
            }
            Err(e) => return Err(Pgx2Diagnostic::from(e)),
        };
        Ok(Self::from_session(
            EditorSession::new(doc),
            LayoutConfig::with_system_fonts(),
        ))
    }

    pub fn open_bytes_with_password(bytes: &[u8], password: &str) -> Result<Self, Pgx2Diagnostic> {
        let entries = read_zip_entries(bytes)?;
        let budget = SecurityBudget::strict_default();
        let (decrypted_entries, _) = decrypt_zip_entries_all(&entries, password, &budget)?;
        let pkg = PagesPackage::from_outer_entries(decrypted_entries)?;
        let doc = PagesDocument::from_package(pkg)?;
        Ok(Self::from_session(
            EditorSession::new(doc),
            LayoutConfig::with_system_fonts(),
        ))
    }

    pub fn open_path_with_password(path: &Path, password: &str) -> Result<Self, Pgx2Diagnostic> {
        let bytes = std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        Self::open_bytes_with_password(&bytes, password)
    }

    pub fn open_encrypted_projected(
        bytes: &[u8],
        password: &str,
        include_tables: bool,
        include_media: bool,
    ) -> Result<(Self, PhysicalPlan, DecryptionStats), Pgx2Diagnostic> {
        let mut opt = QueryOptimizer::new();
        let budget = SecurityBudget::strict_default();
        let (doc, plan, stats) =
            opt.open_encrypted_selective(bytes, password, &budget, include_tables, include_media)?;
        let ed = Self {
            session: EditorSession::new(doc),
            optimizer: opt,
            layout_cfg: LayoutConfig::default(),
        };
        Ok((ed, plan, stats))
    }

    pub fn with_korean_system_fonts(mut self, regular_ttc: &Path, bold_ttc: &Path) -> Self {
        if let Ok(r) = OpenTypeMetrics::load_path(regular_ttc, "KR") {
            self.layout_cfg.regular_font = Some(r);
        }
        if let Ok(b) = OpenTypeMetrics::load_path(bold_ttc, "KR") {
            self.layout_cfg.bold_font = Some(b);
        }
        let budget = SecurityBudget::strict_default();
        if let Ok(sf) = FontFace::load_preferred_face(regular_ttc, "Regular", &budget) {
            self.layout_cfg.shaping_face = Some(sf);
        }
        if let Ok(bf) = FontFace::load_preferred_face(bold_ttc, "Bold", &budget) {
            self.layout_cfg.bold_shaping_face = Some(bf);
        }
        self
    }

    pub fn with_shaping_font(mut self, face: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(face);
        self
    }

    pub fn with_shaping_font_pair(mut self, regular: FontFace, bold: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(regular);
        self.layout_cfg.bold_shaping_face = Some(bold);
        self
    }

    pub fn with_system_font_registry(mut self) -> Self {
        let reg = FontRegistry::shared_system_defaults();
        if let Some((rid, f0)) = reg.resolve_font_style("HelveticaNeue", false, false, false) {
            self.layout_cfg.primary_registry_face_id = rid;
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0.clone());
            }
        } else if let Some(f0) = reg.face(0).cloned() {
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0);
            }
        }
        if let Some((_, fb)) = reg.resolve_font_style("HelveticaNeue", true, false, false) {
            if self.layout_cfg.bold_shaping_face.is_none() {
                self.layout_cfg.bold_shaping_face = Some(fb.clone());
            }
        }
        self.layout_cfg.font_registry = Some((*reg).clone());
        self
    }

    pub fn with_font_dir(mut self, dir: &Path) -> Self {
        let budget = SecurityBudget::strict_default();
        let mut reg = self
            .layout_cfg
            .font_registry
            .take()
            .unwrap_or_else(|| (*FontRegistry::shared_system_defaults()).clone());
        let _ = reg.load_font_dir(dir, &budget);
        if let Some(f0) = reg.face(0).cloned() {
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0);
            }
        }
        self.layout_cfg.font_registry = Some(reg);
        self
    }

    pub fn with_font_bytes(mut self, bytes: Vec<u8>) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let mut reg = self
            .layout_cfg
            .font_registry
            .take()
            .unwrap_or_else(|| (*FontRegistry::shared_system_defaults()).clone());
        let ids = reg.register_font_collection_bytes(bytes, &budget)?;
        if let Some(&first_id) = ids.first() {
            if let Some(f) = reg.face(first_id).cloned() {
                self.layout_cfg.primary_registry_face_id = first_id;
                self.layout_cfg.shaping_face = Some(f);
            }
        }
        self.layout_cfg.font_registry = Some(reg);
        Ok(self)
    }

    pub fn without_system_fonts(mut self) -> Self {
        self.layout_cfg.shaping_face = None;
        self.layout_cfg.bold_shaping_face = None;
        self.layout_cfg.font_registry = None;
        self
    }

    pub fn with_vector_glyph_outlines(mut self, enabled: bool) -> Self {
        self.layout_cfg.glyph_render_mode = if enabled {
            GlyphRenderMode::VectorOutlinePaths
        } else {
            GlyphRenderMode::NativeSvgText
        };
        self
    }

    pub fn with_writing_mode(mut self, mode: WritingMode) -> Self {
        self.layout_cfg.writing_mode = mode;
        if mode.is_vertical() {
            self.layout_cfg.opentype_features = OpenTypeFeatureSet::standard_vertical();
        }
        self
    }

    pub fn with_knuth_plass(mut self, enabled: bool) -> Self {
        self.layout_cfg.use_knuth_plass = enabled;
        self
    }

    pub fn shape_text(&mut self, text: &str, font_size_pt: f32) -> Option<ShapedLine> {
        let q_size = Q26Pt::from_pt_f32(font_size_pt);
        if let Some(reg) = &self.layout_cfg.font_registry {
            return TextShaper::shape_line_with_registry(
                text,
                0,
                reg,
                self.layout_cfg.primary_registry_face_id,
                q_size,
                &self.layout_cfg.opentype_features,
                ParagraphDirection::Auto,
                &mut self.optimizer.memo_cache.word_cache,
            );
        }
        let face = self.layout_cfg.active_shaping_face(false)?;
        Some(TextShaper::shape_line_single_face(
            text,
            0,
            face,
            q_size,
            &self.layout_cfg.opentype_features,
            ParagraphDirection::Auto,
            &mut self.optimizer.memo_cache.word_cache,
        ))
    }

    pub fn explain_typography_shaping(&mut self) -> PhysicalPlan {
        let snap = self.session.snapshot();
        let para_count = snap.text.split('\n').count().max(1);
        let u16_len = snap.text.encode_utf16().count();
        let mask = self
            .layout_cfg
            .active_shaping_face(false)
            .map(|f| f.table_mask())
            .unwrap_or_default();
        let has_cascade = self
            .layout_cfg
            .font_registry
            .as_ref()
            .is_some_and(|r| r.face_count() > 1);
        let vec_mode = self.layout_cfg.glyph_render_mode == GlyphRenderMode::VectorOutlinePaths;
        self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::TypographyShapingQuery {
                paragraph_count: para_count,
                utf16_code_units: u16_len,
                font_table_mask: mask,
                has_fallback_cascade: has_cascade,
                vector_outline_mode: vec_mode,
            },
        )
    }

    pub fn batch<F>(&mut self, label: &str, f: F) -> Result<PhysicalPlan, Pgx2Diagnostic>
    where
        F: FnOnce(&mut BatchTx),
    {
        let mut tx = BatchTx { staged: Vec::new() };
        f(&mut tx);
        let plan = self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::FuseEditBatch {
                raw_edits: tx.staged,
            },
        );
        self.session
            .apply_fused_intervals(&plan.fused_intervals, label)?;
        Ok(plan)
    }

    pub fn layout(&mut self, dpi: Dpi) -> Result<(SceneGraph, PhysicalPlan), Pgx2Diagnostic> {
        let res =
            self.optimizer
                .execute_incremental_layout(&mut self.session, &self.layout_cfg, dpi)?;
        Ok(res)
    }

    pub fn explain_analyze_layout(
        &mut self,
        dpi: Dpi,
    ) -> Result<(SceneGraph, ExplainAnalyzeReport), Pgx2Diagnostic> {
        let res = self.optimizer.explain_analyze_incremental_layout(
            &mut self.session,
            &self.layout_cfg,
            dpi,
        )?;
        Ok(res)
    }

    pub fn explain_viewport(&mut self, dpi: Dpi, y_min_px: i32, y_max_px: i32) -> String {
        let plan = self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::ViewportRender {
                dpi,
                y_min_px,
                y_max_px,
                projected_fields: ColumnMask::from_fields(&[3, 5, 8, 9, 12, 16, 17]),
            },
        );
        plan.explain(&self.optimizer.stats)
    }

    pub fn explain_spatial_region(
        &mut self,
        dpi: Dpi,
        page_index: usize,
        x_min_px: i32,
        y_min_px: i32,
        x_max_px: i32,
        y_max_px: i32,
    ) -> PhysicalPlan {
        self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::SpatialRegionQuery {
                dpi,
                page_index,
                x_min_px,
                y_min_px,
                x_max_px,
                y_max_px,
                projected_fields: ColumnMask::from_fields(&[3, 5, 8, 9, 12, 16, 17]),
            },
        )
    }

    pub fn to_markdown(&mut self) -> Result<String, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        Ok(self.session.doc.to_markdown()?)
    }

    pub fn undo(&mut self) -> Result<Option<String>, Pgx2Diagnostic> {
        Ok(self.session.undo()?)
    }

    pub fn redo(&mut self) -> Result<Option<String>, Pgx2Diagnostic> {
        Ok(self.session.redo()?)
    }

    pub fn save_pages_bytes(&self) -> Result<Vec<u8>, Pgx2Diagnostic> {
        Ok(self.session.serialize_pages_bytes()?)
    }

    pub fn flush_and_save_pages_bytes(&mut self) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        Ok(self.session.doc.package.to_zip_bytes()?)
    }

    pub fn save_encrypted_pages_bytes(
        &mut self,
        password: &str,
        password_hint: Option<&str>,
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let entries = self.session.doc.package.to_zip_entries()?;
        let budget = SecurityBudget::strict_default();
        let enc_entries = encrypt_zip_entries_os_random(
            &entries,
            password,
            password_hint,
            IWPV2_DEFAULT_ITERATIONS,
            &budget,
        )?;
        Ok(write_stored_zip(&enc_entries)?)
    }

    pub fn save_encrypted_pages_bytes_with_options(
        &mut self,
        password: &str,
        password_hint: Option<&str>,
        iterations: u32,
        seed_entropy: &[u8; 32],
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let entries = self.session.doc.package.to_zip_entries()?;
        let budget = SecurityBudget::strict_default();
        let enc_entries = encrypt_zip_entries_seeded(
            &entries,
            password,
            password_hint,
            iterations,
            seed_entropy,
            &budget,
        )?;
        Ok(write_stored_zip(&enc_entries)?)
    }

    pub fn export_pages09_xml(&mut self) -> Result<String, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let doc09 = export_iwa_to_pages09(&mut self.session.doc)?;
        Ok(write_pages09_xml(&doc09))
    }

    pub fn export_pages09_zip_bytes(
        &mut self,
        compress_xml_gz: bool,
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let doc09 = export_iwa_to_pages09(&mut self.session.doc)?;
        Ok(write_pages09_zip_bytes(&doc09, compress_xml_gz)?)
    }

    pub fn inspect_image_bytes(bytes: &[u8]) -> Result<ImageHeader, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(probe_image_header(bytes, &budget)?)
    }

    pub fn inspect_image_path(path: &Path) -> Result<ImageHeader, Pgx2Diagnostic> {
        let bytes = std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        Self::inspect_image_bytes(&bytes)
    }

    pub fn inspect_document_media(
        &mut self,
        include_previews: bool,
    ) -> Result<Vec<EmbeddedMediaAsset>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        Ok(self
            .session
            .doc
            .probe_all_media_headers(include_previews, &budget)?)
    }

    pub fn inspect_drawables(&mut self) -> Result<DrawableSceneLayer, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let scene = self.session.doc.combined_drawable_scene()?;
        let budget = SecurityBudget::strict_default();
        scene.validate_budget(&budget)?;
        Ok(scene)
    }

    pub fn insert_drawable(&mut self, mut node: DrawableNode) -> Result<ObjectId, Pgx2Diagnostic> {
        if node.id.0 == 0 {
            node.id = self.session.doc.allocate_object_id()?;
        }
        let id = node.id;
        self.session.doc.upsert_drawable_node(node)?;
        Ok(id)
    }

    pub fn explain_media_lazy_scan(
        &mut self,
        include_previews: bool,
        visible_assets: Vec<String>,
    ) -> PhysicalPlan {
        self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::MediaAssetMetadataQuery {
                include_previews,
                decode_visible_only: true,
                visible_assets,
            },
        )
    }

    pub fn explain_contour_wrap_plan(
        &mut self,
        page_index: usize,
        line_queries: usize,
    ) -> Result<PhysicalPlan, Pgx2Diagnostic> {
        let scene = self.session.doc.combined_drawable_scene()?;
        let grid = scene.build_page_contour_wrap_grid(page_index as u32, &BTreeMap::new());
        Ok(self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::ContourWrapLayoutQuery {
                page_index,
                obstacle_count: grid.obstacle_count(),
                occupied_bands: grid.occupied_band_count(),
                pre_sliced_chords: grid.chord_entry_count(),
                line_queries,
            },
        ))
    }

    pub fn new_page_layout_a4(canvas_page_count: usize) -> Result<Self, Pgx2Diagnostic> {
        let doc = PagesDocument::new_page_layout_a4(canvas_page_count)?;
        Ok(Self::from_session(
            EditorSession::new(doc),
            LayoutConfig::default(),
        ))
    }

    pub fn document_mode(&mut self) -> Result<DocumentMode, Pgx2Diagnostic> {
        Ok(self.session.doc.document_mode()?)
    }

    pub fn set_document_mode(&mut self, mode: DocumentMode) -> Result<(), Pgx2Diagnostic> {
        self.session.doc.set_document_mode(mode)?;
        Ok(())
    }

    pub fn facing_pages(&mut self) -> Result<FacingPagesSpec, Pgx2Diagnostic> {
        Ok(self.session.doc.facing_pages_spec()?)
    }

    pub fn set_facing_pages(&mut self, spec: FacingPagesSpec) -> Result<(), Pgx2Diagnostic> {
        self.session.doc.set_facing_pages_spec(&spec)?;
        Ok(())
    }

    pub fn configure_section_master<F: FnOnce(&mut SectionMasterSet)>(
        &mut self,
        section_index: usize,
        configure: F,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        let sections = self.session.doc.sections()?;
        let sec_id = sections
            .get(section_index)
            .map(|s| s.section_id)
            .unwrap_or(ObjectId(4));
        let mut masters = self.session.doc.section_masters()?;
        let mut master = masters.remove(&sec_id).unwrap_or_else(|| SectionMasterSet {
            section_id: sec_id,
            ..SectionMasterSet::default()
        });
        master.section_id = sec_id;
        configure(&mut master);
        Ok(self.session.doc.upsert_section_master(&master)?)
    }

    pub fn set_three_slot_header_footer(
        &mut self,
        section_index: usize,
        header: (&str, &str, &str),
        footer: (&str, &str, &str),
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        self.configure_section_master(section_index, |m| {
            m.odd_recto_header =
                HeaderFooterTriad::from_three_strings(header.0, header.1, header.2);
            m.odd_recto_footer =
                HeaderFooterTriad::from_three_strings(footer.0, footer.1, footer.2);
        })
    }

    pub fn create_linked_text_thread(
        &mut self,
        color_tag: ThreadColorTag,
        story_text: &str,
        frame_specs: Vec<(u32, f32, f32, f32, f32)>,
    ) -> Result<u32, Pgx2Diagnostic> {
        let mut graph = self.session.doc.linked_thread_graph()?;
        if graph.archive_id.0 == 0 {
            graph.archive_id = self.session.doc.allocate_object_id()?;
        }
        let mut frames = Vec::with_capacity(frame_specs.len());
        for (ord, (page_idx, x, y, w, h)) in frame_specs.into_iter().enumerate() {
            let fid = self.session.doc.allocate_object_id()?;
            frames.push(LinkedTextFrame::new_box(
                fid, 0, ord as u32, color_tag, page_idx, x, y, w, h,
            ));
        }
        let st_id = self.session.doc.allocate_object_id()?;
        let tid = graph.create_thread(st_id, color_tag, story_text, frames);
        self.session.doc.set_linked_thread_graph(&graph)?;
        Ok(tid)
    }

    pub fn append_linked_frame(
        &mut self,
        thread_id: u32,
        page_index: u32,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        let mut graph = self.session.doc.linked_thread_graph()?;
        let fid = self.session.doc.allocate_object_id()?;
        let tag = graph
            .stories
            .get(&thread_id)
            .and_then(|_| {
                graph
                    .ordered_frames_for_thread(thread_id)
                    .first()
                    .map(|f| f.color_tag)
            })
            .unwrap_or(ThreadColorTag::Blue);
        let frame = LinkedTextFrame::new_box(
            fid, thread_id, 0, tag, page_index, x_pt, y_pt, width_pt, height_pt,
        );
        let _ = graph.append_frame_to_thread(thread_id, frame);
        self.session.doc.set_linked_thread_graph(&graph)?;
        Ok(fid)
    }

    pub fn insert_table_of_contents(
        &mut self,
        title: &str,
        scope: TocScope,
        canvas_box: Option<(u32, f32, f32, f32, f32)>,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        let tid = self.session.doc.allocate_object_id()?;
        let mut toc = match canvas_box {
            Some((page_idx, x, y, w, h)) => {
                TocDefinition::canvas_framed_toc(tid, title, page_idx, x, y, w, h)
            }
            None => TocDefinition::standard_document_toc(tid, title, 0),
        };
        toc.scope = scope;
        Ok(self.session.doc.upsert_toc_definition(&toc)?)
    }

    pub fn set_footnote_policy(
        &mut self,
        policy: FootnoteLayoutPolicy,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        Ok(self.session.doc.set_footnote_layout_policy(&policy)?)
    }

    pub fn set_paragraph_break_policy(
        &mut self,
        style_id: ObjectId,
        policy: ParagraphBreakPolicy,
    ) -> Result<bool, Pgx2Diagnostic> {
        Ok(self
            .session
            .doc
            .set_paragraph_break_policy(style_id, policy)?)
    }

    pub fn render_facing_spreads_svg(&mut self, dpi: Dpi) -> Result<String, Pgx2Diagnostic> {
        let (scene, _) = self.layout(dpi)?;
        Ok(scene.render_facing_spreads_svg(dpi))
    }

    pub fn incremental_page_svgs(
        &mut self,
        prev_page_svgs: &[String],
        prev_digests: &[u64],
        dpi: Dpi,
    ) -> Result<(Vec<String>, PageDirtyMask256, PhysicalPlan), Pgx2Diagnostic> {
        let (scene, _) = self.layout(dpi)?;
        let res = self.optimizer.execute_incremental_page_svgs(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            prev_page_svgs,
            prev_digests,
            &scene,
            dpi,
        );
        Ok(res)
    }

    pub fn inspect_layout(&mut self, dpi: Dpi) -> Result<LayoutInspectionReport, Pgx2Diagnostic> {
        let mode = self.session.doc.document_mode()?;
        let facing = self.session.doc.facing_pages_spec()?;
        let sections = self.session.doc.sections()?;
        let graph = self.session.doc.linked_thread_graph()?;
        let tocs = self.session.doc.toc_definitions()?;
        let fn_policy = self.session.doc.footnote_layout_policy()?;
        let footnotes = self.session.doc.footnotes()?;
        let (scene, _) = self.layout(dpi)?;
        let spread_plan = SpreadLayoutPlan::build(scene.pages.len(), &facing);
        let overflowing = scene
            .thread_layout
            .summaries
            .values()
            .filter(|s| s.is_overflowing)
            .count();

        Ok(LayoutInspectionReport {
            document_mode: mode,
            page_count: scene.pages.len(),
            section_count: sections.len(),
            facing_pages_enabled: facing.enabled,
            spread_count: spread_plan.slots.len(),
            linked_thread_count: graph.stories.len(),
            linked_frame_count: graph.frames.len(),
            overflowing_thread_count: overflowing,
            toc_count: tocs.len(),
            toc_entry_count: scene.toc_entries.len(),
            toc_passes_executed: scene.toc_report.passes_executed,
            toc_converged: scene.toc_report.converged,
            footnote_count: footnotes.len(),
            footnote_placement: fn_policy.placement,
            page_digests_fnv64: scene.page_digests_fnv64,
        })
    }

    pub fn evaluate_tables(&mut self) -> Result<(Vec<PagesTable>, RecalcStats), Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        Ok(self.session.doc.evaluate_all_tables(&budget)?)
    }

    pub fn inspect_tables(
        &mut self,
        evaluate: bool,
    ) -> Result<TableInspectionReport, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let (tables, recalc_stats) = if evaluate {
            self.session.doc.evaluate_all_tables(&budget)?
        } else {
            (self.session.doc.tables()?, RecalcStats::default())
        };
        let setup = self.session.doc.page_setup()?;
        let mut items = Vec::with_capacity(tables.len());
        for tbl in &tables {
            let plan = RichTablePaginatedPlan::build(tbl, &setup, 0.0, &budget)?;
            let packed = plan.sheet.pack_bnc_v5_tiles();
            let merge_count = tbl
                .cells
                .values()
                .filter(|c| c.row_span > 1 || c.col_span > 1)
                .count();
            items.push(TableInspectionItem {
                name: tbl.name.clone(),
                rows: tbl.rows,
                cols: tbl.cols,
                header_rows: tbl.header_rows,
                header_cols: tbl.ext.header_cols,
                footer_rows: tbl.ext.footer_rows,
                populated_cells: tbl.cells.len(),
                formula_cells: tbl.ext.formulas.len(),
                formatted_cells: tbl.ext.formats.len(),
                conditional_cells: tbl.ext.cond_rules.len(),
                merge_origins: merge_count,
                hidden_rows: tbl.ext.hidden_rows.len(),
                bnc_tile_count: packed.tiles.len(),
                page_slice_count: plan.slices.len(),
            });
        }
        Ok(TableInspectionReport {
            table_count: items.len(),
            builtin_function_count: pgx2_calc::builtin_function_count(),
            evaluated_formula_cells: recalc_stats.evaluated_cells,
            cycle_cells: recalc_stats.cycle_cells_detected,
            tables: items,
        })
    }

    pub fn render_rich_table_pages_svg(
        &mut self,
        dpi: Dpi,
        evaluate: bool,
    ) -> Result<Vec<(String, Vec<String>)>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let tables = if evaluate {
            self.session.doc.evaluate_all_tables(&budget)?.0
        } else {
            self.session.doc.tables()?
        };
        let setup = self.session.doc.page_setup()?;
        let mut out = Vec::with_capacity(tables.len());
        for tbl in &tables {
            let plan = RichTablePaginatedPlan::build(tbl, &setup, 0.0, &budget)?;
            out.push((tbl.name.clone(), plan.render_all_pages_svg(dpi)));
        }
        Ok(out)
    }

    pub fn evaluate_charts(&mut self) -> Result<(Vec<PagesChart>, RecalcStats), Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        Ok(self.session.doc.evaluate_all_charts(&budget)?)
    }

    pub fn inspect_charts(
        &mut self,
        evaluate: bool,
    ) -> Result<ChartInspectionReport, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let (charts, stats) = if evaluate {
            self.session.doc.evaluate_all_charts(&budget)?
        } else {
            (self.session.doc.charts()?, RecalcStats::default())
        };
        let mut items = Vec::with_capacity(charts.len());
        for ch in &charts {
            let (plan, _) = self.optimizer.execute_memoized_chart_layout(
                &self.session.doc,
                &self.session.dirty_paragraphs,
                &ch.spec,
                &budget,
            )?;
            let data_pts: usize = ch.spec.series.iter().map(|s| s.values.len()).sum();
            items.push(ChartInspectionItem {
                title: ch.spec.title.clone(),
                kind: ch.spec.kind,
                series_count: ch.spec.series.len(),
                category_count: ch.spec.categories.len(),
                total_data_points: data_pts,
                has_table_bindings: ch.spec.has_table_bindings(),
                primary_ticks: plan.primary_y_ticks.len(),
                secondary_ticks: plan.secondary_y_ticks.len(),
                trendline_count: plan.trendlines.len(),
                placed_label_count: plan.data_labels.len(),
                digest64: ch.spec.compute_digest().0,
            });
        }
        Ok(ChartInspectionReport {
            chart_count: items.len(),
            evaluated_formula_cells: stats.evaluated_cells,
            charts: items,
        })
    }

    pub fn render_charts_svg(
        &mut self,
        dpi: Dpi,
        evaluate: bool,
    ) -> Result<Vec<(String, String)>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let charts = if evaluate {
            self.session.doc.evaluate_all_charts(&budget)?.0
        } else {
            self.session.doc.charts()?
        };
        let mut out = Vec::with_capacity(charts.len());
        for ch in &charts {
            let (plan, _) = self.optimizer.execute_memoized_chart_layout(
                &self.session.doc,
                &self.session.dirty_paragraphs,
                &ch.spec,
                &budget,
            )?;
            let svg = render_chart_standalone_svg(&plan, dpi.ppi() as u32);
            out.push((ch.spec.title.clone(), svg));
        }
        Ok(out)
    }

    pub fn inspect_equations(&mut self) -> Result<EquationInspectionReport, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let eqs = self.session.doc.equations()?;
        let mut items = Vec::with_capacity(eqs.len());
        for eq in &eqs {
            items.push(EquationInspectionItem {
                latex_source: eq.latex_source.clone(),
                display_mode: eq.display_mode,
                font_size_pt: eq.font_size_pt,
                width_pt: eq.width_pt,
                ascent_pt: eq.ascent_pt,
                descent_pt: eq.descent_pt,
                baseline_shift_pt: eq.baseline_shift_pt,
                has_mathml: !eq.mathml.is_empty(),
            });
        }
        Ok(EquationInspectionReport {
            equation_count: items.len(),
            symbol_table_entries: TEX_SYMBOL_TABLE.len(),
            equations: items,
        })
    }

    pub fn render_equation_latex_svg(
        latex: &str,
        font_size_pt: f32,
        display_mode: bool,
        dpi: Dpi,
    ) -> Result<(CompiledEquationBundle, String), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let bundle =
            compile_latex_equation(latex, font_size_pt, display_mode, 0x0F17_2AFF, &budget)?;
        let svg = render_equation_standalone_svg(
            &bundle.typeset,
            Some(&bundle.latex_source),
            dpi.ppi() as u32,
        );
        Ok((bundle, svg))
    }

    pub fn render_page_rgba(
        &mut self,
        page_index: usize,
        dpi: Dpi,
    ) -> Result<(RasterImage, PageRasterStats), Pgx2Diagnostic> {
        let (scene, _) = self.layout(dpi)?;
        let page = scene
            .pages
            .get(page_index)
            .ok_or(RasterError::PageOutOfRange {
                requested: page_index,
                total: scene.pages.len(),
            })?;
        let cfg = RasterConfig {
            dpi: dpi.ppi().max(36) as u32,
            ..RasterConfig::default()
        };
        let budget = SecurityBudget::strict_default();
        Ok(render_page_scene_rgba(page, &cfg, &budget)?)
    }

    pub fn render_page_incremental_rgba(
        &mut self,
        page_index: usize,
        dpi: Dpi,
    ) -> Result<(RasterImage, PageRasterStats, PhysicalPlan), Pgx2Diagnostic> {
        let (scene, _) = self.layout(dpi)?;
        let page = scene
            .pages
            .get(page_index)
            .ok_or(RasterError::PageOutOfRange {
                requested: page_index,
                total: scene.pages.len(),
            })?;
        let cfg = RasterConfig {
            dpi: dpi.ppi().max(36) as u32,
            ..RasterConfig::default()
        };
        let budget = SecurityBudget::strict_default();
        Ok(self.optimizer.execute_incremental_page_raster(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            page,
            &cfg,
            &budget,
        )?)
    }

    pub fn render_page_png_bytes(
        &mut self,
        page_index: usize,
        dpi: Dpi,
    ) -> Result<(Vec<u8>, PageRasterStats), Pgx2Diagnostic> {
        let (img, stats) = self.render_page_rgba(page_index, dpi)?;
        let ppi = dpi.ppi().max(36) as f32;
        let png = encode_png_rgba(
            img.width,
            img.height,
            &img.rgba,
            Some(PhysicalDpi::sanitized(ppi, ppi)),
        )?;
        Ok((png, stats))
    }

    pub fn render_all_pages_png_parallel(
        &mut self,
        dpi: Dpi,
    ) -> Result<Vec<(Vec<u8>, PageRasterStats)>, Pgx2Diagnostic> {
        let (scene, _) = self.layout(dpi)?;
        let cfg = RasterConfig {
            dpi: dpi.ppi().max(36) as u32,
            ..RasterConfig::default()
        };
        let budget = SecurityBudget::strict_default();
        Ok(render_scene_pages_png_parallel(&scene, &cfg, &budget)?)
    }

    pub fn render_pages_png(
        &mut self,
        opts: &RenderOptions,
    ) -> Result<Vec<Vec<u8>>, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        if let Some(ref dir) = opts.font_dir {
            let mut reg = self.layout_cfg.font_registry.clone().unwrap_or_default();
            let _ = reg.load_font_dir(dir, &budget);
            self.layout_cfg.font_registry = Some(reg);
        } else if !opts.use_system_fonts {
            self.layout_cfg.font_registry = None;
            self.layout_cfg.shaping_face = None;
            self.layout_cfg.bold_shaping_face = None;
        }
        let dpi = match opts.dpi {
            0..=83 => Dpi::Points72,
            84..=119 => Dpi::Css96,
            120..=215 => Dpi::Retina144,
            _ => Dpi::Print300,
        };
        let (scene, _) = self.layout(dpi)?;
        let cfg = opts.to_raster_config();
        let rendered = render_scene_pages_png_parallel(&scene, &cfg, &budget)?;
        Ok(rendered.into_iter().map(|(png, _)| png).collect())
    }

    pub fn export_pdf_bytes(
        &mut self,
        title_override: Option<&str>,
    ) -> Result<(Vec<u8>, PdfExportStats, PhysicalPlan), Pgx2Diagnostic> {
        let (scene, _) = self.layout(Dpi::Points72)?;
        let links = self.session.doc.hyperlinks().unwrap_or_default();
        let mut cfg = PdfExportConfig::default();
        if let Some(title) = title_override {
            if !title.trim().is_empty() {
                cfg.title = title.trim().to_string();
            }
        }
        let budget = SecurityBudget::strict_default();
        Ok(self.optimizer.execute_pdf_export_with_dedup(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &scene,
            &links,
            &cfg,
            &budget,
        )?)
    }

    pub fn inspect_pdf_bytes(pdf_bytes: &[u8]) -> Result<Pdf17InspectionReport, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(Pdf17Inspector::inspect(pdf_bytes, &budget)?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableInspectionItem {
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub header_rows: u32,
    pub header_cols: u32,
    pub footer_rows: u32,
    pub populated_cells: usize,
    pub formula_cells: usize,
    pub formatted_cells: usize,
    pub conditional_cells: usize,
    pub merge_origins: usize,
    pub hidden_rows: usize,
    pub bnc_tile_count: usize,
    pub page_slice_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableInspectionReport {
    pub table_count: usize,
    pub builtin_function_count: usize,
    pub evaluated_formula_cells: usize,
    pub cycle_cells: usize,
    pub tables: Vec<TableInspectionItem>,
}

impl TableInspectionReport {
    pub fn format_summary(&self) -> String {
        format!(
            "tables={} builtin_fns={} evaluated_cells={} cycle_cells={}",
            self.table_count,
            self.builtin_function_count,
            self.evaluated_formula_cells,
            self.cycle_cells
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutInspectionReport {
    pub document_mode: DocumentMode,
    pub page_count: usize,
    pub section_count: usize,
    pub facing_pages_enabled: bool,
    pub spread_count: usize,
    pub linked_thread_count: usize,
    pub linked_frame_count: usize,
    pub overflowing_thread_count: usize,
    pub toc_count: usize,
    pub toc_entry_count: usize,
    pub toc_passes_executed: usize,
    pub toc_converged: bool,
    pub footnote_count: usize,
    pub footnote_placement: FootnotePlacementKind,
    pub page_digests_fnv64: Vec<u64>,
}

impl LayoutInspectionReport {
    pub fn format_summary(&self) -> String {
        format!(
            "mode={:?} pages={} sections={} facing={} spreads={} threads={} frames={} overflow_threads={} tocs={} toc_entries={} toc_passes={} toc_converged={} footnotes={} placement={:?}",
            self.document_mode,
            self.page_count,
            self.section_count,
            self.facing_pages_enabled,
            self.spread_count,
            self.linked_thread_count,
            self.linked_frame_count,
            self.overflowing_thread_count,
            self.toc_count,
            self.toc_entry_count,
            self.toc_passes_executed,
            self.toc_converged,
            self.footnote_count,
            self.footnote_placement
        )
    }
}

#[cfg(test)]
mod tests {
    use super::prelude::*;

    #[test]
    fn ergonomic_dx_builder_multicolumn_floating_box_and_roundtrip() {
        let mut editor = DocumentBuilder::a4_korean()
            .header_footer("pgx2 클린룸 문서 엔진", "{page} / {pages}")
            .heading1("1. DX 빌더 검증")
            .paragraph_justified("플루언트 빌더 API와 쿼리 옵티마이저 구간 병합을 테스트합니다.")
            .section_break_columns("2단 본문 섹션", SectionStartKind::ContinuousSamePage, 2, 18.0, true)
            .floating_text_box(|fb| {
                fb.page(0)
                    .rect_pt(210.0, 140.0, 175.0, 88.0)
                    .wrap_around(10.0)
                    .vertical_align(VerticalTextAlign::Middle)
                    .heading("부동 텍스트 상자")
                    .paragraph("다단 본문 중앙 여백 둘러싸기와 Z-order 히트 테스트를 검증합니다.");
            })
            .paragraph_justified("2단 섹션의 첫 번째 문단입니다. 부동 텍스트 상자와 만나면 줄 폭이 자동으로 조정됩니다.")
            .paragraph_justified("2단 섹션의 두 번째 문단입니다. 단 구분선과 열 균형 분할을 함께 검증합니다.")
            .paragraph_justified("2단 섹션의 세 번째 문단입니다. 우측 단으로 자연스럽게 흐름이 이어집니다.")
            .paragraph_justified("2단 섹션의 네 번째 문단입니다. 저장 후 다시 열었을 때도 동일하게 복원됩니다.")
            .section_break_columns("하단 요약 섹션", SectionStartKind::ContinuousSamePage, 1, 0.0, false)
            .bullet_list(&["비트 인덱스", "2D 공간 Zone-Map 프루닝"])
            .table(2, |t| {
                t.header_row(&[("모듈", CellAlign::Auto), ("지표", CellAlign::Right)])
                    .row_cells(vec![TableCell::text("CRC-32"), TableCell::number(20.4)]);
            })
            .build_editor()
            .unwrap();

        let (scene, _) = editor.layout(Dpi::Css96).unwrap();
        assert_eq!(scene.pages.len(), 1);
        assert_eq!(editor.session.doc.sections().unwrap().len(), 3);
        assert_eq!(editor.session.doc.floating_shapes().unwrap().len(), 1);

        let batch_plan = editor
            .batch("fuse_heading", |tx| {
                tx.replace(0, 1, "제1장").insert(1, " -");
            })
            .unwrap();
        assert_eq!(batch_plan.fused_intervals.len(), 1);

        let bytes = editor.save_pages_bytes().unwrap();
        let mut reopened = Editor::open_bytes(&bytes).unwrap();
        assert_eq!(reopened.session.doc.sections().unwrap().len(), 3);
        assert_eq!(reopened.session.doc.floating_shapes().unwrap().len(), 1);
        let (scene2, _) = reopened.layout(Dpi::Css96).unwrap();
        assert_eq!(scene2.pages.len(), 1);
    }

    #[test]
    fn ergonomic_dx_page_layout_linked_threads_facing_spreads_and_toc() {
        let mut editor = Editor::new_page_layout_a4(3).unwrap();
        editor
            .set_facing_pages(FacingPagesSpec::mirrored(68.0, 48.0, 12.0))
            .unwrap();
        editor
            .set_three_slot_header_footer(
                0,
                ("매거진 특집", "", "{page}/{pages}"),
                ("pgx2 엔진", "", "{section}"),
            )
            .unwrap();
        let tid = editor
            .create_linked_text_thread(
                ThreadColorTag::Orange,
                "제1부 조판 아키텍처\n캔버스 간 연결 텍스트 프레임 스트리밍을 검증합니다.",
                vec![(0, 60.0, 90.0, 220.0, 160.0), (2, 60.0, 90.0, 220.0, 220.0)],
            )
            .unwrap();
        let mut graph = editor.session.doc.linked_thread_graph().unwrap();
        let h1 = ThreadParagraphStyle {
            heading_level: Some(1),
            bold: true,
            ..ThreadParagraphStyle::default()
        };
        graph
            .stories
            .get_mut(&tid)
            .unwrap()
            .set_paragraph_style_at(0, h1);
        editor.session.doc.set_linked_thread_graph(&graph).unwrap();
        editor
            .insert_table_of_contents(
                "목차",
                TocScope::WholeDocument,
                Some((1, 60.0, 80.0, 460.0, 300.0)),
            )
            .unwrap();

        let report = editor.inspect_layout(Dpi::Css96).unwrap();
        assert_eq!(report.document_mode, DocumentMode::PageLayout);
        assert_eq!(report.page_count, 3);
        assert!(report.facing_pages_enabled);
        assert_eq!(report.spread_count, 2);
        assert_eq!(report.linked_thread_count, 1);
        assert_eq!(report.linked_frame_count, 2);
        assert_eq!(report.toc_entry_count, 1);
        assert!(report.toc_converged);

        let spread_svg = editor.render_facing_spreads_svg(Dpi::Css96).unwrap();
        assert!(spread_svg.contains("pgx2-page-1"));
        assert!(spread_svg.contains("#pgx2-page-1"));
    }

    #[test]
    fn ergonomic_dx_table_builder_formulas_formats_merges_and_multipage_svg() {
        let mut editor = DocumentBuilder::a4_korean()
            .heading1("재무 요약")
            .table(3, |t| {
                t.name("분기별 매출")
                    .header_row(&[
                        ("항목", CellAlign::Auto),
                        ("Q1", CellAlign::Right),
                        ("Q2", CellAlign::Right),
                    ])
                    .footer_rows(1)
                    .row_cells(vec![
                        TableCell::text("엔진 라이선스"),
                        TableCell::number(1200.0),
                        TableCell::number(1550.0),
                    ])
                    .row_cells(vec![
                        TableCell::text("클라우드 구독"),
                        TableCell::number(850.0),
                        TableCell::number(1100.0),
                    ])
                    .row_cells(vec![
                        TableCell::text("합계"),
                        TableCell::number(0.0),
                        TableCell::number(0.0),
                    ])
                    .formula(3, 1, "=SUM(B2:B3)")
                    .formula(3, 2, "=SUM(C2:C3)")
                    .format(
                        3,
                        1,
                        CellDataFormat::Currency {
                            symbol: "₩".to_string(),
                            decimals: 0,
                            thousands_sep: true,
                            neg_style: pgx2_table::NegativeNumberStyle::RedParentheses,
                        },
                    )
                    .format(
                        3,
                        2,
                        CellDataFormat::Currency {
                            symbol: "₩".to_string(),
                            decimals: 0,
                            thousands_sep: true,
                            neg_style: pgx2_table::NegativeNumberStyle::RedParentheses,
                        },
                    );
            })
            .build_editor()
            .unwrap();

        let report = editor.inspect_tables(true).unwrap();
        assert_eq!(report.table_count, 1);
        assert!(report.builtin_function_count >= 250);
        assert_eq!(report.evaluated_formula_cells, 2);
        assert_eq!(report.cycle_cells, 0);
        assert_eq!(report.tables[0].formula_cells, 2);

        let bytes = editor.flush_and_save_pages_bytes().unwrap();
        let mut reopened = Editor::open_bytes(&bytes).unwrap();
        let svgs = reopened
            .render_rich_table_pages_svg(Dpi::Css96, true)
            .unwrap();
        assert_eq!(svgs.len(), 1);
        assert!(svgs[0].1[0].contains("₩2,050"));
        assert!(svgs[0].1[0].contains("₩2,650"));
    }

    #[test]
    fn ergonomic_dx_chart_live_table_binding_and_equation_typesetting() {
        let mut editor = DocumentBuilder::a4_korean()
            .heading1("Wave 6 벡터 차트 및 수식 조판 검증")
            .table(3, |t| {
                t.name("매출원장")
                    .header_row(&[
                        ("분기", CellAlign::Center),
                        ("매출", CellAlign::Right),
                        ("이익률", CellAlign::Right),
                    ])
                    .row_cells(vec![
                        TableCell::text("Q1"),
                        TableCell::number(1000.0),
                        TableCell::number(0.0),
                    ])
                    .row_cells(vec![
                        TableCell::text("Q2"),
                        TableCell::number(1500.0),
                        TableCell::number(0.0),
                    ])
                    .row_cells(vec![
                        TableCell::text("Q3"),
                        TableCell::number(2100.0),
                        TableCell::number(0.0),
                    ])
                    .formula(1, 2, "=B2 * 0.02")
                    .formula(2, 2, "=B3 * 0.02")
                    .formula(3, 2, "=B4 * 0.02");
            })
            .chart(
                "분기 실적 및 이익률",
                ChartKind::DualAxisCombo,
                440.0,
                260.0,
                |c| {
                    c.bind_categories("'매출원장'::A2:A4")
                        .primary_y_format("₩", "", 0)
                        .secondary_y_format("", "%", 1)
                        .add_series(
                            ChartSeries::from_table_range("매출액", "'매출원장'::B2:B4")
                                .unwrap()
                                .with_data_labels(true)
                                .with_trendline(TrendlineKind::LinearOls),
                        )
                        .add_series(
                            ChartSeries::from_table_range("영업이익률", "'매출원장'::C2:C4")
                                .unwrap()
                                .on_secondary_axis(ComboSeriesGlyph::Line)
                                .with_smooth_curve(),
                        );
                },
            )
            .paragraph_with_inline_equation(
                "가우스 적분 항등식 ",
                r"\int_{0}^{\infty} e^{-x^2} dx = \frac{\sqrt{\pi}}{2}",
                " 과 아래 이차방정식 근의 공식을 검증합니다.",
                11.0,
            )
            .display_equation(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}", 14.0)
            .build_editor()
            .unwrap();

        let c_rep = editor.inspect_charts(true).unwrap();
        assert_eq!(c_rep.chart_count, 1);
        assert_eq!(c_rep.evaluated_formula_cells, 3);
        assert_eq!(c_rep.charts[0].total_data_points, 6);
        assert_eq!(c_rep.charts[0].trendline_count, 1);

        let e_rep = editor.inspect_equations().unwrap();
        assert_eq!(e_rep.equation_count, 2);
        assert!(e_rep.symbol_table_entries >= 170);

        let (scene, _) = editor.layout(Dpi::Css96).unwrap();
        let page_svg = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
        assert!(page_svg.contains("pgx2-chart"));
        assert!(page_svg.contains("pgx2-equation"));
    }

    #[test]
    fn wave7_raster_png_and_pdf17_export_roundtrip() {
        let mut editor = DocumentBuilder::a4_korean()
            .heading1("Wave 7 DX 서브픽셀 래스터라이저 및 네이티브 PDF 1.7 내보내기 통합 검증")
            .paragraph_with_inline_equation(
                "English 12345 Vector Engine ",
                r"E = mc^2 + \frac{a}{b}",
                " 수식 조판 통합.",
                12.0,
            )
            .display_equation(r"\sum_{k=1}^{n} k = \frac{n(n+1)}{2}", 14.0)
            .build_editor()
            .unwrap();

        let (png_bytes, rstats) = editor.render_page_png_bytes(0, Dpi::Css96).unwrap();
        assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(rstats.width_px > 700 && rstats.height_px > 1000);

        let batch = editor.render_all_pages_png_parallel(Dpi::Points72).unwrap();
        assert_eq!(batch.len(), 1);
        assert!(batch[0].0.starts_with(b"\x89PNG\r\n\x1a\n"));

        let (pdf_bytes, pstats, pplan) = editor
            .export_pdf_bytes(Some("Wave 7 Clean-Room PDF"))
            .unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));
        assert_eq!(pstats.page_count, 1);
        assert!(pplan
            .explain(&editor.optimizer.stats)
            .contains("PdfStreamDedupPlan"));

        let inspection = Editor::inspect_pdf_bytes(&pdf_bytes).unwrap();
        assert_eq!(inspection.page_count, 1);
        assert!(inspection.extracted_unicode_text.contains("서브픽셀"));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartInspectionItem {
    pub title: String,
    pub kind: ChartKind,
    pub series_count: usize,
    pub category_count: usize,
    pub total_data_points: usize,
    pub has_table_bindings: bool,
    pub primary_ticks: usize,
    pub secondary_ticks: usize,
    pub trendline_count: usize,
    pub placed_label_count: usize,
    pub digest64: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartInspectionReport {
    pub chart_count: usize,
    pub evaluated_formula_cells: usize,
    pub charts: Vec<ChartInspectionItem>,
}

impl ChartInspectionReport {
    pub fn format_summary(&self) -> String {
        format!(
            "charts={} evaluated_formula_cells={}",
            self.chart_count, self.evaluated_formula_cells
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EquationInspectionItem {
    pub latex_source: String,
    pub display_mode: bool,
    pub font_size_pt: f32,
    pub width_pt: f32,
    pub ascent_pt: f32,
    pub descent_pt: f32,
    pub baseline_shift_pt: f32,
    pub has_mathml: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EquationInspectionReport {
    pub equation_count: usize,
    pub symbol_table_entries: usize,
    pub equations: Vec<EquationInspectionItem>,
}

impl EquationInspectionReport {
    pub fn format_summary(&self) -> String {
        format!(
            "equations={} tex_symbols={}",
            self.equation_count, self.symbol_table_entries
        )
    }
}
