#![forbid(unsafe_code)]

//! Pure-Rust IWA (`.pages`) archive document engine facade.
//!
//! # Examples
//!
//! Build and serialize a `.pages` ZIP archive:
//!
//! ```
//! use pgx2::prelude::*;
//!
//! let mut editor = PagesBuilder::a4_korean()
//!     .heading1("Architecture Summary")
//!     .paragraph("Pure-Rust IWA (.pages) document engine.")
//!     .build_editor()
//!     .expect("build editor");
//! let bytes = editor.save_pages_bytes().expect("save .pages zip");
//! assert!(bytes.starts_with(b"PK\x03\x04"));
//! ```
//!
//! Render a page to PNG and export ISO 32000-1 PDF 1.7:
//!
//! ```
//! use pgx2::prelude::*;
//!
//! let mut editor = PagesBuilder::a4_korean()
//!     .heading1("Quarterly Brief")
//!     .paragraph("Deterministic typography with 한글, English, and math.")
//!     .build_editor()
//!     .expect("build editor");
//! let pngs = editor
//!     .render_pages_png(&RenderOptions::default().with_dpi(72).with_procedural_fallback(true))
//!     .expect("render png");
//! assert_eq!(pngs.len(), 1);
//! assert!(pngs[0].starts_with(b"\x89PNG\r\n\x1a\n"));
//! let (pdf, stats, _) = editor.export_pdf_bytes(Some("Brief")).expect("export pdf");
//! assert!(pdf.starts_with(b"%PDF-1.7\n"));
//! assert_eq!(stats.page_count, 1);
//! ```
//!
//! Evaluate table formulas and inspect equations:
//!
//! ```
//! use pgx2::prelude::*;
//!
//! let mut editor = DocumentBuilder::a4_korean()
//!     .heading1("Ledger")
//!     .table(2, |t| {
//!         t.name("Summary")
//!             .header_row(&[("Item", CellAlign::Auto), ("Amount", CellAlign::Right)])
//!             .row_cells(vec![TableCell::text("Core"), TableCell::number(400.0)])
//!             .row_cells(vec![TableCell::text("WASM"), TableCell::number(600.0)])
//!             .row_cells(vec![TableCell::text("Total"), TableCell::number(0.0)])
//!             .formula(3, 1, "=SUM(B2:B3)");
//!     })
//!     .display_equation(r"E = mc^2", 14.0)
//!     .build_editor()
//!     .expect("build editor");
//! let tbl = editor.inspect_tables(true).expect("inspect tables");
//! assert_eq!(tbl.evaluated_formula_cells, 1);
//! let eq = editor.inspect_equations().expect("inspect equations");
//! assert_eq!(eq.equation_count, 1);
//! ```
//!
//! Generate and round-trip the built-in rich synthetic sample document with fail-closed `SecurityBudget`:
//!
//! ```
//! use pgx2::{build_sample_pages_bytes, prelude::*};
//!
//! let bytes = build_sample_pages_bytes().expect("build sample bytes");
//! let reopened = Editor::open_bytes_with_budget(&bytes, &SecurityBudget::strict_default())
//!     .expect("reopen sample within budget");
//! assert!(!reopened.session.snapshot().text.is_empty());
//! ```

mod builder;
mod builder_build;
mod editor;
#[cfg(feature = "query")]
mod query_exec;
#[cfg(feature = "chart")]
pub use builder::ChartBuilder;
pub use builder::{FloatingBoxBuilder, Span, TableBuilder};
pub use builder_build::DocumentBuilder;
pub use editor::{BatchTx, Editor};
#[cfg(all(feature = "query", feature = "raster"))]
#[doc(hidden)]
pub use query_exec::execute_incremental_page_raster;
#[cfg(all(feature = "query", feature = "calc"))]
#[doc(hidden)]
pub use query_exec::execute_incremental_workbook_recalc;
#[cfg(all(feature = "query", feature = "chart"))]
#[doc(hidden)]
pub use query_exec::execute_memoized_chart_layout;
#[cfg(all(feature = "query", feature = "equation"))]
#[doc(hidden)]
pub use query_exec::execute_memoized_equation_typeset;
#[cfg(all(feature = "query", feature = "pdf"))]
#[doc(hidden)]
pub use query_exec::execute_pdf_export_with_dedup;
#[cfg(all(feature = "query", feature = "crypto"))]
#[doc(hidden)]
pub use query_exec::open_encrypted_selective;
#[cfg(feature = "query")]
#[doc(hidden)]
pub use query_exec::{execute_bnc_column_projection_f64, ExecutionMemoCache};

#[doc(hidden)]
pub use pgx2_container;
#[doc(hidden)]
pub use pgx2_contracts;
#[cfg(feature = "crypto")]
#[doc(hidden)]
pub use pgx2_crypto;
#[doc(hidden)]
pub use pgx2_drawable;
#[doc(hidden)]
pub use pgx2_edit;
#[cfg(feature = "layout")]
#[doc(hidden)]
pub use pgx2_font;
#[doc(hidden)]
pub use pgx2_image;
#[cfg(feature = "layout")]
#[doc(hidden)]
pub use pgx2_layout;
#[cfg(feature = "legacy09")]
#[doc(hidden)]
pub use pgx2_legacy09;
#[doc(hidden)]
pub use pgx2_model;
#[cfg(feature = "query")]
#[doc(hidden)]
pub use pgx2_query;
#[cfg(feature = "layout")]
#[doc(hidden)]
pub use pgx2_shaping;
#[doc(hidden)]
pub use pgx2_snappy;
#[doc(hidden)]
pub use pgx2_wire;

#[cfg(feature = "calc")]
#[doc(hidden)]
pub use pgx2_calc;
#[cfg(feature = "calc")]
pub use pgx2_calc::{CalcValue, CellCoord, RecalcStats};
#[cfg(feature = "chart")]
#[doc(hidden)]
pub use pgx2_chart;
#[cfg(feature = "chart")]
#[doc(hidden)]
pub use pgx2_chart::{
    bind_and_render_chart_svg, decimate_lttb_with_extrema_bitset, naive_pairwise_place_labels,
    render_chart_group_svg, render_chart_standalone_svg, solve_chart_layout,
    solve_synchronized_dual_y_axes, AxisConfig, ChartAxisRole, ChartDigest64, ChartLayoutPlan,
    ComboSeriesGlyph, CurveInterpolation, ErrorBarSpec, ExtremaKeepBitset, LabelOccupancyBitGrid,
    MarkerSymbol, SheetCellSpan, TrendlineKind,
};
#[cfg(feature = "chart")]
pub use pgx2_chart::{ChartKind, ChartPalette, ChartSeries, ChartSpec, LegendPlacement};
#[cfg(feature = "equation")]
#[doc(hidden)]
pub use pgx2_equation;
#[cfg(feature = "equation")]
#[doc(hidden)]
pub use pgx2_equation::{
    compile_latex_equation, compile_mathml_equation, lookup_atom_spacing_mu_bitlut,
    math_node_to_mathml, naive_atom_spacing_mu, parse_latex_equation, parse_mathml_equation,
    render_equation_at_baseline_svg, render_equation_group_svg, render_equation_standalone_svg,
    typeset_math_node, AtomClass, EquationDigest64, MathNode, MathStyle, MathStyleLevel,
    TEX_ATOM_SPACING_BITLUT, TEX_SYMBOL_TABLE,
};
#[cfg(feature = "equation")]
pub use pgx2_equation::{CompiledEquationBundle, EquationError, TypesetEquation};
#[cfg(feature = "pdf")]
#[doc(hidden)]
pub use pgx2_pdf;
#[cfg(feature = "pdf")]
#[doc(hidden)]
pub use pgx2_pdf::{
    export_scene_to_pdf17, Pdf17Inspector, PdfContentStream, PdfDocumentBuilder, PdfFontTable,
};
#[cfg(feature = "pdf")]
pub use pgx2_pdf::{Pdf17InspectionReport, PdfError, PdfExportConfig, PdfExportStats};
#[cfg(feature = "raster")]
#[doc(hidden)]
pub use pgx2_raster;
#[cfg(feature = "raster")]
#[doc(hidden)]
pub use pgx2_raster::{
    blend_pixel_rgba8, blur_coverage_mask_3pass, compute_ssim_luma_rgba,
    compute_visual_parity_metrics, count_non_background_pixels,
    naive_point_in_poly_supersample_4x4, rasterize_path_coverage_4x4_popcnt,
    rasterize_segments_coverage_4x4_popcnt, render_page_scene_rgba,
    render_scene_pages_png_parallel, resize_rgba_bilinear, BlendMode, IncrementalPageFramebuffer,
    IntRectPx, PageRasterStats, PaintShader, PixelCoverageMask, RasterCanvas, RasterPath2D,
    StrokeStylePx, TileDirtyBitmask64,
};
#[cfg(feature = "raster")]
pub use pgx2_raster::{RasterConfig, RasterError, VisualParityMetrics};
#[doc(hidden)]
pub use pgx2_table;
#[doc(hidden)]
pub use pgx2_table::{
    BncHorizAlign, BncV5Cursor, BncVertAlign, CellBorderBox, CellDataFormat,
    ConditionalFormatRuleSet, MergeCellRole, MergeRegion, PackedTableBncArchive, TablePageSlice,
    TableSheetModel,
};

mod diagnostics;
mod interop_dx;

#[cfg(feature = "crypto")]
pub use diagnostics::EncryptedQueryError;
pub use diagnostics::{DiagnosticStage, Pgx2Diagnostic};
/// Ergonomic alias for structured actionable `pgx2` diagnostics with stage, code, and hint context.
pub type PgxError = Pgx2Diagnostic;
/// Ergonomic fluent builder alias for authoring `.pages` documents.
pub type PagesBuilder = DocumentBuilder;

/// Fluent rendering options controlling DPI, font resolution, and raster output settings.
#[non_exhaustive]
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
    /// Sets the target rasterization resolution in dots per inch (clamped to `>= 36`).
    pub fn with_dpi(mut self, dpi: u16) -> Self {
        self.dpi = dpi.max(36);
        self
    }

    /// Overrides the directory scanned for TrueType/OpenType/TTC fonts.
    pub fn with_font_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.font_dir = Some(dir.into());
        self
    }

    /// Enables or disables discovery of host OS system fonts.
    pub fn with_system_fonts(mut self, enabled: bool) -> Self {
        self.use_system_fonts = enabled;
        self
    }

    /// Forces deterministic procedural glyph outlines instead of OS font files.
    pub fn with_procedural_fallback(mut self, enabled: bool) -> Self {
        self.force_procedural_glyphs = enabled;
        self
    }

    /// Sets the parallel worker thread count for multi-page rasterization (clamped to `>= 1`).
    pub fn with_parallel_workers(mut self, workers: usize) -> Self {
        self.parallel_workers = workers.max(1);
        self
    }

    /// Translates fluent options into a low-level `RasterConfig`.
    #[cfg(feature = "raster")]
    pub fn to_raster_config(&self) -> RasterConfig {
        RasterConfig {
            dpi: self.dpi as u32,
            force_procedural_glyphs: self.force_procedural_glyphs,
            parallel_workers: self.parallel_workers.max(1),
            ..RasterConfig::default()
        }
    }
}

/// Options controlling optional first-page JPEG preview generation when saving a `.pages` package.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePreviewOptions {
    /// Maximum width or height in pixels for `preview.jpg` (clamped to `64..=2048`).
    pub preview_max_edge_px: u32,
    /// Maximum width or height in pixels for `QuickLook/Thumbnail.jpg` (clamped to `64..=1024`).
    pub thumbnail_max_edge_px: u32,
    /// Baseline JPEG quality in `1..=100`.
    pub jpeg_quality: u8,
    /// Page-1 rasterization DPI before downscaling (clamped to `36..=300`).
    pub render_dpi: u16,
    /// Forces procedural glyph outlines instead of system fonts during preview rendering.
    pub force_procedural_glyphs: bool,
    /// Whether to write `preview.jpg` at the package root.
    pub write_preview: bool,
    /// Whether to write `QuickLook/Thumbnail.jpg`.
    pub write_quicklook_thumbnail: bool,
    /// Fail-closed byte ceiling per generated JPEG asset.
    pub max_jpeg_bytes: usize,
}

impl Default for SavePreviewOptions {
    fn default() -> Self {
        Self {
            preview_max_edge_px: 1024,
            thumbnail_max_edge_px: 512,
            jpeg_quality: 82,
            render_dpi: 96,
            force_procedural_glyphs: false,
            write_preview: true,
            write_quicklook_thumbnail: true,
            max_jpeg_bytes: 4 * 1024 * 1024,
        }
    }
}

impl SavePreviewOptions {
    /// Sets the maximum pixel edge of `preview.jpg` (clamped to `64..=2048`).
    pub fn with_preview_max_edge(mut self, px: u32) -> Self {
        self.preview_max_edge_px = px.clamp(64, 2048);
        self
    }

    /// Sets the maximum pixel edge of `QuickLook/Thumbnail.jpg` (clamped to `64..=1024`).
    pub fn with_thumbnail_max_edge(mut self, px: u32) -> Self {
        self.thumbnail_max_edge_px = px.clamp(64, 1024);
        self
    }

    /// Sets the baseline JPEG quality (`1..=100`).
    pub fn with_jpeg_quality(mut self, quality: u8) -> Self {
        self.jpeg_quality = quality.clamp(1, 100);
        self
    }

    /// Sets the rasterization DPI for page 1 (`36..=300`).
    pub fn with_render_dpi(mut self, dpi: u16) -> Self {
        self.render_dpi = dpi.clamp(36, 300);
        self
    }

    /// Enables or disables deterministic procedural glyph rendering.
    pub fn with_procedural_fallback(mut self, enabled: bool) -> Self {
        self.force_procedural_glyphs = enabled;
        self
    }

    /// Enables or disables writing `preview.jpg`.
    pub fn with_write_preview(mut self, enabled: bool) -> Self {
        self.write_preview = enabled;
        self
    }

    /// Enables or disables writing `QuickLook/Thumbnail.jpg`.
    pub fn with_write_quicklook_thumbnail(mut self, enabled: bool) -> Self {
        self.write_quicklook_thumbnail = enabled;
        self
    }

    /// Sets the maximum byte length allowed per generated JPEG asset.
    pub fn with_max_jpeg_bytes(mut self, max_bytes: usize) -> Self {
        self.max_jpeg_bytes = max_bytes;
        self
    }
}
pub use interop_dx::{
    CancelToken, PagesWriteLoss, PagesWriteLossKind, PagesWriteReport, TabStopLeaderKind,
    TabStopSpec,
};
pub use pgx2_container::{classify_container_bytes, classify_container_path};
#[doc(hidden)]
pub use pgx2_contracts::{Affine2DQ26, PgMicroPt, PointQ26, Q26Pt, RectQ26, SizeQ26, WorkCapsule};
pub use pgx2_contracts::{
    BudgetViolation, ContainerFormatKind, EngineCapabilityManifest, SecurityBudget, WaveDescriptor,
    WaveStatus,
};
#[cfg(feature = "crypto")]
#[doc(hidden)]
pub use pgx2_crypto::{
    decrypt_zip_entries_all, decrypt_zip_entries_selective, encrypt_zip_entries_os_random,
    encrypt_zip_entries_seeded, inspect_encrypted_zip_entries, sha256_digest, Iwpv2Verifier,
};
#[cfg(feature = "crypto")]
pub use pgx2_crypto::{
    encrypt_zip_entries_with_entropy, CryptoError, DecryptionStats, EncryptedArchiveSummary,
    EntropySource, OsEntropy, IWPV2_DEFAULT_ITERATIONS,
};
#[doc(hidden)]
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
#[doc(hidden)]
pub use pgx2_edit::{
    BitRankUtfIndex, FindMatch, FindReplaceOptions, FusedReplaceInterval, ParagraphSpacingIndents,
    ParagraphSpanIndex,
};
pub use pgx2_edit::{EditorSession, Utf16Offset, Utf8Offset};
#[cfg(feature = "layout")]
#[doc(hidden)]
pub use pgx2_font::{
    assemble_sfnt_binary, AvarTable, BgraColorRecord, ColoredOutlineLayer, ColrLayerRecord,
    ColrTable, CpalTable, DesignGlyphOutline, DesignOutlineCmd, DesignPoint, FallbackScriptGroup,
    FontTableBitmask64, FvarTable, GlyphMap, GlyphOutline, GvarTable, HeadTable, HheaTable,
    HmtxTable, HvarTable, KernTable, MaxpTable, MorxTable, NameTable, NamedVariationInstance,
    Os2Table, OutlineCommand, PostTable, SbixTable, SfntDirectory, SfntFlavor, SfntTag, TrakTable,
    TtcDirectory, UnicodeRangeMask128, UvsLookup, VariationAxis, VheaTable, VmtxTable, VorgTable,
};
#[cfg(feature = "layout")]
pub use pgx2_font::{FontError, FontFace, FontRegistry};
#[doc(hidden)]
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
    ImageScaleFit, PhysicalDpi, ResampleFilter, TiffCompression, PNG_SIGNATURE,
};
pub use pgx2_image::{
    ImageError, ImageFormat, ImageHeader, MediaContainerDiagnostic, MediaDecodeStatus, RasterImage,
};
#[cfg(feature = "interop")]
#[doc(hidden)]
pub use pgx2_interop;
#[cfg(feature = "interop")]
#[doc(hidden)]
pub use pgx2_interop::{
    export_ir_to_docx, export_ir_to_epub3, export_ir_to_epub3_with_options, export_ir_to_html5,
    export_ir_to_rtf, export_ir_with_extensions_to_docx, export_pages_to_docx,
    export_pages_to_epub3, export_pages_to_epub3_with_options, export_pages_to_html5,
    export_pages_to_rtf, extract_ir_with_extensions, import_docx_to_pages, import_epub3_to_pages,
    import_html5_to_pages, import_markdown_to_pages, import_rtf_to_pages,
    materialize_ir_with_extensions, omml_node_to_latex, parse_docx_into_ir_with_extensions,
    parse_markdown_into_ir, parse_rtf_into_ir, verify_ocf_uncompressed_mimetype,
    DocxInspectionReport, DocxInspector, Epub3InspectionReport, Epub3Inspector, EpubExportOptions,
    InteropBlock, InteropBlockExt, InteropBookmark, InteropBreakKind, InteropCapitalization,
    InteropCellExt, InteropCellVAlign, InteropComment, InteropDocumentIr, InteropFloatingTextbox,
    InteropIrExtensions, InteropSectionExt, InteropSpan, InteropSpanExt, InteropTable,
    InteropTableCell, InteropTrackedChange, RtfExportStats,
};
#[cfg(feature = "interop")]
pub use pgx2_interop::{DocxExportStats, Epub3ExportStats, Html5ExportStats, InteropError};
#[cfg(feature = "layout")]
#[doc(hidden)]
pub use pgx2_layout::{
    compute_page_digests_fnv64, compute_single_page_digest_fnv64, render_facing_spreads_svg,
    solve_paragraph_line_split, BalancedColumnAssignment, BalancedColumnSolver, BandPlacement,
    BreakChainBitset, EndnoteSectionBundle, FacingSpreadSlot, FloatingWrapBitGrid,
    FootnoteEndnotePaginator, FootnotePageSlice, FpPt, GlyphRenderMode, HitTarget, KoreanWrapMode,
    LaidOutLinkedFrame, LaidOutTocEntryLine, LaidOutTocPageSlice, LinkedFrameCapacityMask64,
    LinkedThreadFlowEngine, LinkedThreadHitResult, LinkedThreadLayoutResult, OpenTypeMetrics,
    PagePrimitive, ParagraphBreakFlags64, ParagraphSplitDecision, ResolvedHeaderFooterBand,
    ResolvedPageMasterInfo, RichTablePaginatedPlan, SpreadLayoutPlan, StampedMasterBackdrop,
    ThreadCaretLocation, ThreadLayoutSummary, TocConvergenceReport, TocFixedPointSolver,
    TocNavigationHit, TocPageDigest64, WrapObstacle,
};
#[cfg(feature = "layout")]
pub use pgx2_layout::{Dpi, LayoutConfig, PageScene, SceneGraph};
#[cfg(feature = "legacy09")]
pub use pgx2_legacy09::Legacy09Error;
#[cfg(feature = "legacy09")]
#[doc(hidden)]
pub use pgx2_legacy09::{
    export_iwa_to_pages09, gunzip_bytes, gzip_compress_bytes, migrate_pages09_to_iwa,
    open_pages09_dir, open_pages09_zip_bytes, parse_pages09_xml, write_pages09_xml,
    write_pages09_zip_bytes, Pages09Document,
};
#[doc(hidden)]
pub use pgx2_model::{
    expand_smart_field_template, floating_shape_to_drawable_node, harvest_toc_candidates,
    parse_smart_field_template, AnnotationAuthorInfo, CanvasPageSpec, CharacterStyleSummary,
    ColumnLayoutSpec, ColumnStyleSummary, CommentScope, CommentSpan, EmbeddedMediaAsset,
    FacingPagesSpec, FloatingShape, FootnoteEntry, FootnoteLayoutPolicy, FootnoteMarkFormat,
    FootnoteNumberingRestart, FrameColumnSpec, FrameInsetPadding, HeaderFooterSlotSpec,
    HeaderFooterTriad, HeadingSourceOrigin, HyperlinkSpan, InlineImage, LinkedTextFrame,
    LinkedTextThreadGraph, ListKind, MasterBackgroundWatermark, MasterBorderOrnament,
    MasterCapabilityMask64, PageNumberFormat, PageNumberStartMode, PageParity, PagesChart,
    PagesEquation, PagesSection, PagesTable, ParaDataEntry, ParagraphBreakPolicy, SectionMasterSet,
    SectionPageNumbering, SectionStartKind, ShapeAnchor, SmartFieldContext, SmartFieldToken,
    StyleRun, TableRichCellStyle, TableRichMetadata, TextWrapMode, ThreadColorTag,
    ThreadInlineLink, ThreadParagraphStyle, ThreadStoryStorage, TocCandidateHeading, TocDefinition,
    TocLeaderKind, TocLevelRule, TocNumberPosition, TocResolvedEntry, TocScope, TrackedChangeKind,
    TrackedChangeSpan, VerticalTextAlign,
};
pub use pgx2_model::{
    CellAlign, CellValue, DocumentMode, FootnotePlacementKind, IwaObjectCoverageReport,
    PageOrientation, PageSetup, PagesDocument, PaperPreset, RgbaColor, TableCell, TextAlignment,
    UnknownIwaTypeStat,
};
#[cfg(feature = "query")]
#[doc(hidden)]
pub use pgx2_query::{
    BlockMaxWandCorpusIndex, BlockZoneMap, Bloom256, CatalogStats, CorpusDocEntry,
    CorpusScanStrategy, CorpusSearchHit, CostBasedQueryPlanner, CostModel, FloatingShapeZoneMap,
    LogicalPlan, PageDirtyMask256, PhysicalScanStrategy, PlannedQueryStats, QueryPlan,
    QueryPredicate, StrategyCostEstimate, WandExecutionMetrics,
};
#[cfg(feature = "query")]
pub use pgx2_query::{ExplainAnalyzeReport, OptimizationGoal, PhysicalPlan, QueryOptimizer};
#[cfg(feature = "layout")]
pub use pgx2_shaping::WritingMode;
#[cfg(feature = "layout")]
#[doc(hidden)]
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
    VerticalLayoutResult, VerticalOrientation, VisualBidiRun, YakumonoClass,
};
#[doc(hidden)]
pub use pgx2_wire::{ColumnMask, ObjectId};

#[cfg(feature = "crypto")]
use pgx2_container::write_stored_zip;
use pgx2_container::ContainerError;
#[cfg(feature = "crypto")]
use pgx2_container::PagesPackage;
#[cfg(feature = "legacy09")]
use pgx2_model::ModelError;
use pgx2_model::{
    build_footnote_objects, build_hyperlink_object, build_inline_image_objects,
    encode_table_archive_objects, OBJECT_REPLACEMENT_CHAR, SECTION_BREAK_CHAR,
};
use std::collections::BTreeMap;
use std::path::Path;

/// Commonly used types and builders re-exported for ergonomic facade usage.
pub mod prelude {
    #[cfg(feature = "query")]
    pub use crate::ExplainAnalyzeReport;
    #[cfg(feature = "raster")]
    pub use crate::RasterConfig;
    #[cfg(feature = "calc")]
    pub use crate::{CalcValue, CellCoord, RecalcStats};
    pub use crate::{
        CancelToken, CellAlign, CellValue, ContainerFormatKind, DiagnosticStage, DocumentBuilder,
        DocumentMode, Editor, EngineCapabilityManifest, FloatingBoxBuilder, FootnotePlacementKind,
        ImageFormat, ImageHeader, IwaObjectCoverageReport, MediaContainerDiagnostic,
        MediaDecodeStatus, PageOrientation, PageSetup, PagesBuilder, PagesDocument, PagesWriteLoss,
        PagesWriteLossKind, PagesWriteReport, PaperPreset, Pgx2Diagnostic, PgxError, RasterImage,
        RenderOptions, RgbaColor, SavePreviewOptions, SecurityBudget, Span, TabStopLeaderKind,
        TabStopSpec, TableBuilder, TableCell, TableInspectionItem, TableInspectionReport,
        TextAlignment, UnknownIwaTypeStat, Utf16Offset,
    };
    #[cfg(feature = "chart")]
    pub use crate::{
        ChartBuilder, ChartInspectionItem, ChartInspectionReport, ChartKind, ChartPalette,
        ChartSeries, ChartSpec, LegendPlacement,
    };
    #[cfg(feature = "crypto")]
    pub use crate::{DecryptionStats, EncryptedArchiveSummary, EncryptedQueryError};
    #[cfg(feature = "layout")]
    pub use crate::{
        Dpi, FontFace, FontRegistry, LayoutConfig, LayoutInspectionReport, SceneGraph, WritingMode,
    };
    #[cfg(feature = "equation")]
    pub use crate::{EquationInspectionItem, EquationInspectionReport};
    #[cfg(feature = "pdf")]
    pub use crate::{PdfExportConfig, PdfExportStats};

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub use crate::PageDirtyMask256;
    #[doc(hidden)]
    pub use crate::{
        AlphaMaskBitGrid, ArrowheadKind, BezierPath, CanvasPageSpec, CellBorderBox, CellDataFormat,
        ColorRgba8, ColumnLayoutSpec, ConditionalFormatRuleSet, ConnectorCurveKind,
        ConnectorEndpoint, ContourWrapBitGrid, DrawableContent, DrawableFill, DrawableGraphicStyle,
        DrawableNode, DrawableSceneLayer, DrawableStroke, DrawableTransformSpec, DrawableWrapSpec,
        EmbeddedMediaAsset, ExifOrientation, FacingPagesSpec, FillRule, FootnoteLayoutPolicy,
        FootnoteMarkFormat, FootnoteNumberingRestart, FrameColumnSpec, FrameInsetPadding,
        HeaderFooterTriad, ImageAdjustments, ImageMaskSpec, ImageScaleFit, LinkedTextFrame,
        LinkedTextThreadGraph, MagnetAnchor, MasterBackgroundWatermark, MasterBorderOrnament,
        MergeRegion, PageNumberFormat, PageNumberStartMode, PageParity, PagesChart, PagesEquation,
        ParagraphBreakPolicy, ParametricPresetSpec, PointF32, PresetShapeKind, RasterMediaSpec,
        RectF32, ResampleFilter, SectionMasterSet, SectionPageNumbering, SectionStartKind,
        ShapeAnchor, TablePageSlice, TableRichMetadata, TableSheetModel, TextWrapMode,
        ThreadColorTag, ThreadParagraphStyle, TiffCompression, TocDefinition, TocLeaderKind,
        TocScope, VectorPathSource, VerticalTextAlign, WrapFitMode, WrapSidePolicy,
    };
    #[cfg(feature = "chart")]
    #[doc(hidden)]
    pub use crate::{
        ChartAxisRole, ComboSeriesGlyph, CurveInterpolation, ErrorBarSpec, SheetCellSpan,
        TrendlineKind,
    };
    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub use crate::{
        FacingSpreadSlot, GlyphRenderMode, HitTarget, KoreanWrapMode, OpenTypeFeatureSet,
        ParagraphDirection, RichTablePaginatedPlan, SfntTag, ShapedLine, ShapingWordCache,
        SpreadLayoutPlan, TextShaper, TocConvergenceReport,
    };
}

/// Per-table structural summary emitted by `Editor::inspect_tables`.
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

/// Aggregate table and formula-engine inspection summary for a document.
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

/// Summary of dual-mode pagination, spreads, linked threads, TOC, and footnotes.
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

/// Builds a rich multi-feature synthetic `.pages` document in memory containing headings,
/// multilingual paragraphs (English, Korean, emoji), a formula-backed table, a live-bound
/// dual-axis vector chart, inline and display LaTeX equations, a footnote, callout, and lists.
#[cfg(all(feature = "chart", feature = "equation"))]
pub fn build_sample_editor() -> Result<Editor, Pgx2Diagnostic> {
    let mut b = DocumentBuilder::a4_korean()
        .margins_pt(54.0, 54.0, 56.0, 56.0)
        .header_footer("pgx2 IWA (.pages) Sample Report", "Page {page} / {pages}")
        .heading1("pgx2 Quarterly Architecture & Typesetting Sample")
        .paragraph_with_footnote(
            "This synthetic sample exercises pure-Rust IWA (.pages) archive serialization, multilingual typography (한글, English, and emoji), formula-backed tables, vector charts, and TeX/MathML equation typesetting",
            "Generated deterministically by pgx2::build_sample_editor() with zero external dependencies.",
            " across native CLI and WebAssembly runtimes.",
            TextAlignment::Justified,
        )
        .callout(
            "Deterministic Engine Guarantees",
            "Zero external crates, #![forbid(unsafe_code)], schema-free Protocol Buffers v2 wire preservation, and 0-LSB Native-to-WASM pixel parity.",
        )
        .heading2("1. Financial Summary Table (Live Formula Recalculation)")
        .table(3, |t| {
            t.name("QuarterlyLedger")
                .column_widths_pt(&[180.0, 140.0, 140.0])
                .row_height_pt(22.0)
                .header_row(&[
                    ("Segment", CellAlign::Auto),
                    ("Q1 Revenue", CellAlign::Right),
                    ("Q2 Revenue", CellAlign::Right),
                ])
                .footer_rows(1)
                .row_cells(vec![
                    TableCell::text("Core Engine"),
                    TableCell::number(1250.0),
                    TableCell::number(1620.0),
                ])
                .row_cells(vec![
                    TableCell::text("WASM Runtime"),
                    TableCell::number(890.0),
                    TableCell::number(1180.0),
                ])
                .row_cells(vec![
                    TableCell::text("PDF & Interop"),
                    TableCell::number(640.0),
                    TableCell::number(910.0),
                ])
                .row_cells(vec![
                    TableCell::text("Total"),
                    TableCell::number(0.0),
                    TableCell::number(0.0),
                ])
                .formula(4, 1, "=SUM(B2:B4)")
                .formula(4, 2, "=SUM(C2:C4)")
                .format(
                    4,
                    1,
                    CellDataFormat::Currency {
                        symbol: "$".to_string(),
                        decimals: 0,
                        thousands_sep: true,
                        neg_style: pgx2_table::NegativeNumberStyle::RedParentheses,
                    },
                )
                .format(
                    4,
                    2,
                    CellDataFormat::Currency {
                        symbol: "$".to_string(),
                        decimals: 0,
                        thousands_sep: true,
                        neg_style: pgx2_table::NegativeNumberStyle::RedParentheses,
                    },
                );
        })
        .heading2("2. Bound Vector Chart & Mathematical Typesetting");

    if let Some(s1) = ChartSeries::from_table_range("Q1", "'QuarterlyLedger'::B2:B4") {
        if let Some(s2) = ChartSeries::from_table_range("Q2", "'QuarterlyLedger'::C2:C4") {
            b = b.chart(
                "Quarterly Segment Performance",
                ChartKind::DualAxisCombo,
                420.0,
                220.0,
                |c| {
                    c.bind_categories("'QuarterlyLedger'::A2:A4")
                        .primary_y_format("$", "", 0)
                        .add_series(s1.with_data_labels(true))
                        .add_series(s2.with_data_labels(true));
                },
            );
        }
    }

    b.paragraph_with_inline_equation(
        "The Gaussian integral identity ",
        r"\int_{0}^{\infty} e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
        " and the quadratic formula below are typeset using TeX Appendix G metrics.",
        11.0,
    )
    .display_equation(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}", 14.0)
    .heading2("3. Multilingual & Structured Lists")
    .paragraph("한글 조판(Kinsoku 줄바꿈), English kerning, and structured outline lists stay deterministic across platforms.")
    .numbered_list(
        1,
        &[
            "Parse & validate container bounds via SecurityBudget.",
            "Paginate text, tables, charts, and equations in fixed-point Q26.6.",
            "Rasterize 4x4 POPCNT subpixel RGBA8 frames or emit ISO 32000-1 PDF 1.7.",
        ],
    )
    .bullet_list(&[
        "Lossless IWA wire round-trip preservation",
        "Cross-format export to PDF 1.7, DOCX, HTML5, and EPUB 3.3",
    ])
    .build_editor()
}

/// Builds and serializes the default rich synthetic `.pages` sample archive bytes.
#[cfg(all(feature = "chart", feature = "equation"))]
pub fn build_sample_pages_bytes() -> Result<Vec<u8>, Pgx2Diagnostic> {
    let mut editor = build_sample_editor()?;
    editor.flush_and_save_pages_bytes()
}

#[cfg(feature = "chart")]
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

#[cfg(feature = "chart")]
#[derive(Debug, Clone, PartialEq)]
pub struct ChartInspectionReport {
    pub chart_count: usize,
    pub evaluated_formula_cells: usize,
    pub charts: Vec<ChartInspectionItem>,
}

#[cfg(feature = "chart")]
impl ChartInspectionReport {
    pub fn format_summary(&self) -> String {
        format!(
            "charts={} evaluated_formula_cells={}",
            self.chart_count, self.evaluated_formula_cells
        )
    }
}

#[cfg(feature = "equation")]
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

#[cfg(feature = "equation")]
#[derive(Debug, Clone, PartialEq)]
pub struct EquationInspectionReport {
    pub equation_count: usize,
    pub symbol_table_entries: usize,
    pub equations: Vec<EquationInspectionItem>,
}

#[cfg(feature = "equation")]
impl EquationInspectionReport {
    pub fn format_summary(&self) -> String {
        format!(
            "equations={} tex_symbols={}",
            self.equation_count, self.symbol_table_entries
        )
    }
}

#[cfg(all(
    feature = "crypto",
    feature = "legacy09",
    feature = "layout",
    feature = "query",
    feature = "calc",
    feature = "chart",
    feature = "equation",
    feature = "raster",
    feature = "pdf",
    feature = "interop"
))]
#[cfg(test)]
mod tests {
    use super::prelude::*;

    #[test]
    fn ergonomic_dx_builder_multicolumn_floating_box_and_roundtrip() {
        let mut editor = DocumentBuilder::a4_korean()
            .header_footer("pgx2 순수 Rust 문서 엔진", "{page} / {pages}")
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
            .export_pdf_bytes(Some("Wave 7 Pure-Rust PDF"))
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

    #[test]
    fn chart_lttb_and_equation_tex_box_memo_plans_prune_redundant_solves() {
        let doc =
            crate::PagesDocument::new_blank_korean_a4("차트 및 수식 메모이제이션 테스트").unwrap();
        let dirty = crate::pgx2_wire::DirtyBitSet::with_capacity_bits(8);
        let budget = SecurityBudget::strict_default();
        let mut opt = crate::QueryOptimizer::new();
        let mut memo = crate::ExecutionMemoCache::new();

        let mut spec = ChartSpec::new("시계열 센서", ChartKind::Line, 420.0, 260.0);
        spec.max_lttb_points_per_series = 64;
        spec.series.push(ChartSeries::new(
            "진폭",
            (0..500).map(|i| ((i as f64) * 0.05).sin() * 20.0).collect(),
        ));

        let (solved1, cplan1) =
            crate::execute_memoized_chart_layout(&mut opt, &mut memo, &doc, &dirty, &spec, &budget)
                .unwrap();
        assert!(matches!(
            cplan1.scan_strategy,
            crate::PhysicalScanStrategy::ChartLttbMemoPlan {
                raw_data_points: 500,
                digest_cache_hit: false,
                ..
            }
        ));
        let (solved2, cplan2) =
            crate::execute_memoized_chart_layout(&mut opt, &mut memo, &doc, &dirty, &spec, &budget)
                .unwrap();
        assert_eq!(solved1.bars.len(), solved2.bars.len());
        assert!(matches!(
            cplan2.scan_strategy,
            crate::PhysicalScanStrategy::ChartLttbMemoPlan {
                digest_cache_hit: true,
                ..
            }
        ));
        assert!(cplan2.total_estimated_cost < 0.05);

        let latex = r"\int_{0}^{\infty} e^{-x^2} \, dx = \frac{\sqrt{\pi}}{2}";
        let (eq1, eplan1) = crate::execute_memoized_equation_typeset(
            &mut opt,
            &mut memo,
            &doc,
            &dirty,
            latex,
            14.0,
            true,
            0x0F17_2AFF,
            &budget,
        )
        .unwrap();
        assert!(matches!(
            eplan1.scan_strategy,
            crate::PhysicalScanStrategy::EquationTexBoxMemoPlan {
                digest_cache_hit: false,
                ..
            }
        ));
        let (eq2, eplan2) = crate::execute_memoized_equation_typeset(
            &mut opt,
            &mut memo,
            &doc,
            &dirty,
            latex,
            14.0,
            true,
            0x0F17_2AFF,
            &budget,
        )
        .unwrap();
        assert_eq!(eq1.digest, eq2.digest);
        assert!(matches!(
            eplan2.scan_strategy,
            crate::PhysicalScanStrategy::EquationTexBoxMemoPlan {
                digest_cache_hit: true,
                ..
            }
        ));
        assert!(eplan2.total_estimated_cost < 0.02);
    }

    #[test]
    fn raster_tile_dirty_and_pdf_dedup_plans_prune_unchanged_tiles() {
        let text = (0..12)
            .map(|i| {
                format!(
                    "{}번 문단: 쿼리 옵티마이저 64x64 타일 비트마스크 증분 래스터라이저 검증.",
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut doc = crate::PagesDocument::new_blank_korean_a4(&text).unwrap();
        let dirty = crate::pgx2_wire::DirtyBitSet::with_capacity_bits(16);
        let mut opt = crate::QueryOptimizer::new();
        let mut memo = crate::ExecutionMemoCache::new();
        opt.refresh_catalog(&doc, &dirty);
        let budget = SecurityBudget::strict_default();

        let scene1 =
            crate::pgx2_layout::paginate_document(&mut doc, &crate::LayoutConfig::default())
                .unwrap();
        let rcfg = crate::RasterConfig {
            dpi: 96,
            force_procedural_glyphs: true,
            ..crate::RasterConfig::default()
        };
        let (img1, rstats1, rplan1) = crate::execute_incremental_page_raster(
            &mut opt,
            &mut memo,
            &doc,
            &dirty,
            &scene1.pages[0],
            &rcfg,
            &budget,
        )
        .unwrap();
        assert_eq!(rstats1.dirty_tiles_rendered, rstats1.total_tiles);
        assert!(matches!(
            rplan1.scan_strategy,
            crate::PhysicalScanStrategy::RasterTileDirtyScanPlan {
                clean_tiles_pruned: 0,
                ..
            }
        ));

        let mut snap = doc.read_body_snapshot().unwrap();
        snap.text = snap.text.replacen("1번 문단", "1번 수정", 1);
        doc.write_body_snapshot(&snap).unwrap();
        let scene2 =
            crate::pgx2_layout::paginate_document(&mut doc, &crate::LayoutConfig::default())
                .unwrap();
        let (img2, rstats2, rplan2) = crate::execute_incremental_page_raster(
            &mut opt,
            &mut memo,
            &doc,
            &dirty,
            &scene2.pages[0],
            &rcfg,
            &budget,
        )
        .unwrap();
        assert_ne!(img1.rgba, img2.rgba);
        assert!(rstats2.dirty_tiles_rendered < rstats2.total_tiles / 2);
        assert!(rplan2.total_estimated_cost < rplan1.total_estimated_cost * 0.5);

        let pcfg = crate::PdfExportConfig::default();
        let (pdf_bytes, pstats, pplan) = crate::execute_pdf_export_with_dedup(
            &mut opt,
            &doc,
            &dirty,
            &scene2,
            &[],
            &pcfg,
            &budget,
        )
        .unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));
        assert_eq!(pstats.page_count, scene2.pages.len());
        assert!(pplan.explain(&opt.stats).contains("PdfStreamDedupPlan"));
    }

    #[test]
    fn error_source_chains_and_human_display_are_preserved() {
        use std::error::Error;

        let budget_err = SecurityBudget::strict_default()
            .check_xml_depth(999)
            .unwrap_err();
        let snappy_err = crate::pgx2_snappy::SnappyError::InvalidIwaChunkType(0xFF);
        assert!(snappy_err.to_string().contains("0xFF"));

        let wire_err = crate::pgx2_wire::WireError::from(snappy_err);
        assert!(wire_err.source().is_some());
        assert!(wire_err.to_string().contains("Snappy"));

        let cont_err = crate::pgx2_container::ContainerError::from(wire_err);
        assert!(cont_err.source().is_some());
        assert!(cont_err.to_string().contains("wire error"));

        let model_err = crate::pgx2_model::ModelError::from(cont_err);
        assert!(model_err.source().is_some());
        assert!(model_err.to_string().contains("container error"));

        let edit_err = crate::pgx2_edit::EditError::Model(model_err.clone());
        assert!(edit_err.source().is_some());
        assert!(edit_err.to_string().contains("document model error"));

        let enc_err = crate::EncryptedQueryError::Model(model_err);
        assert!(enc_err.source().is_some());

        let interop_err = crate::InteropError::Budget(budget_err.clone());
        assert!(interop_err.source().is_some());

        let pdf_err = crate::PdfError::Budget(budget_err.clone());
        assert!(pdf_err.source().is_some());

        let raster_err = crate::RasterError::Budget(budget_err.clone());
        assert!(raster_err.source().is_some());

        let eq_err = crate::EquationError::Budget(budget_err.clone());
        assert!(eq_err.source().is_some());

        let calc_err = crate::pgx2_calc::FormulaParseError::Budget(budget_err.clone());
        assert!(calc_err.source().is_some());
        assert!(calc_err.to_string().contains("budget"));

        let crypto_err = crate::CryptoError::Budget(budget_err.clone());
        assert!(crypto_err.source().is_some());

        let font_err = crate::FontError::BudgetExceeded(budget_err.clone());
        assert!(font_err.source().is_some());

        let img_err = crate::ImageError::Budget(budget_err.clone());
        assert!(img_err.source().is_some());

        let l09_err = crate::Legacy09Error::Budget(budget_err);
        assert!(l09_err.source().is_some());
        assert!(l09_err.to_string().contains("security budget"));

        let opts = crate::RenderOptions::default()
            .with_dpi(144)
            .with_system_fonts(false)
            .with_procedural_fallback(true)
            .with_parallel_workers(2);
        assert_eq!(opts.dpi, 144);
        assert!(!opts.use_system_fonts);
        assert!(opts.force_procedural_glyphs);
        assert_eq!(opts.parallel_workers, 2);
    }
}
