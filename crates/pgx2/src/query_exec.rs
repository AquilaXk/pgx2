#![forbid(unsafe_code)]

//! Cross-domain execution helpers binding `QueryOptimizer` plans to crypto, raster, PDF,
//! chart, equation, and table engines inside the `pgx2` facade crate.

#[cfg(feature = "crypto")]
use crate::diagnostics::EncryptedQueryError;
#[cfg(feature = "calc")]
use pgx2_calc::{CalcWorkbook, RecalcStats};
#[cfg(feature = "chart")]
use pgx2_chart::{solve_chart_layout, ChartLayoutPlan, ChartSpec};
#[cfg(feature = "crypto")]
use pgx2_container::PagesPackage;
#[cfg(any(feature = "chart", feature = "calc"))]
use pgx2_contracts::BudgetViolation;
#[cfg(any(
    feature = "crypto",
    feature = "raster",
    feature = "pdf",
    feature = "chart",
    feature = "equation",
    feature = "calc",
))]
use pgx2_contracts::SecurityBudget;
#[cfg(feature = "crypto")]
use pgx2_crypto::{
    decrypt_zip_entries_selective, inspect_encrypted_zip_entries, CryptoError, DecryptionStats,
};
#[cfg(feature = "equation")]
use pgx2_equation::{
    compile_latex_equation, strip_outer_math_delimiters, CompiledEquationBundle, EquationDigest64,
    EquationError,
};
#[cfg(feature = "raster")]
use pgx2_image::RasterImage;
#[cfg(feature = "raster")]
use pgx2_layout::PageScene;
#[cfg(feature = "pdf")]
use pgx2_layout::SceneGraph;
#[cfg(feature = "pdf")]
use pgx2_model::HyperlinkSpan;
#[cfg(feature = "crypto")]
use pgx2_model::ModelError;
use pgx2_model::PagesDocument;
#[cfg(feature = "pdf")]
use pgx2_pdf::{export_scene_to_pdf17, PdfError, PdfExportConfig, PdfExportStats};
#[cfg(feature = "crypto")]
use pgx2_query::PhysicalScanStrategy;
use pgx2_query::{LogicalPlan, PhysicalPlan, QueryOptimizer};
#[cfg(feature = "raster")]
use pgx2_raster::{IncrementalPageFramebuffer, PageRasterStats, RasterConfig, RasterError};
use pgx2_table::{PackedTableBncArchive, BNC_FLAG_NUMBER_F64};
#[cfg(feature = "crypto")]
use pgx2_wire::ColumnMask;
use pgx2_wire::DirtyBitSet;
#[cfg(any(feature = "chart", feature = "equation", feature = "raster"))]
use std::collections::BTreeMap;

/// Facade-level memoization caches for chart layout, equation typesetting, and incremental page rasterization.
#[derive(Default)]
pub struct ExecutionMemoCache {
    /// Cached solved chart layouts keyed by 64-bit spec digest.
    #[cfg(feature = "chart")]
    pub chart_memo: BTreeMap<u64, ChartLayoutPlan>,
    /// Cached compiled equation bundles keyed by 64-bit formula digest.
    #[cfg(feature = "equation")]
    pub equation_memo: BTreeMap<u64, CompiledEquationBundle>,
    /// Cached per-page incremental raster framebuffers keyed by 0-based page index.
    #[cfg(feature = "raster")]
    pub page_raster_memo: BTreeMap<usize, IncrementalPageFramebuffer>,
}

impl ExecutionMemoCache {
    /// Creates an empty cross-domain memoization cache.
    pub fn new() -> Self {
        Self::default()
    }
}

/// Selectively decrypts only the archive members needed for the requested projection.
#[cfg(feature = "crypto")]
pub fn open_encrypted_selective(
    optimizer: &mut QueryOptimizer,
    zip_bytes: &[u8],
    password: &str,
    budget: &SecurityBudget,
    include_tables: bool,
    include_media: bool,
) -> Result<(PagesDocument, PhysicalPlan, DecryptionStats), EncryptedQueryError> {
    budget
        .validate()
        .map_err(|b| EncryptedQueryError::Model(ModelError::Budget(b)))?;
    let entries = pgx2_container::read_zip_entries_with_budget(zip_bytes, budget)
        .map_err(|e| EncryptedQueryError::Model(ModelError::Container(e)))?;
    let summary = inspect_encrypted_zip_entries(&entries)
        .map_err(EncryptedQueryError::Crypto)?
        .ok_or(EncryptedQueryError::Crypto(CryptoError::MissingVerifier))?;

    let mut active_components = Vec::new();
    let mut pruned_components = Vec::new();
    let mut active_bytes = 0usize;
    let mut pruned_bytes = 0usize;

    let should_keep = |name: &str| -> bool {
        if name == "Index/Document.iwa"
            || name == "Index/DocumentStylesheet.iwa"
            || name == "Index/Metadata.iwa"
            || name == "Index.zip"
        {
            return true;
        }
        if include_tables
            && (name.starts_with("Index/Tables/") || name.starts_with("Index/CalculationEngine"))
        {
            return true;
        }
        if include_media && name.starts_with("Data/") {
            return true;
        }
        false
    };

    for (name, data) in &entries {
        if name == ".iwpv2" || name == ".iwph" {
            continue;
        }
        if should_keep(name) {
            active_components.push(name.clone());
            active_bytes += data.len();
        } else {
            pruned_components.push(name.clone());
            pruned_bytes += data.len();
        }
    }

    let (decrypted_entries, dec_stats) =
        decrypt_zip_entries_selective(&entries, password, budget, should_keep)
            .map_err(EncryptedQueryError::Crypto)?;

    let pkg = PagesPackage::from_outer_entries(decrypted_entries)
        .map_err(|e| EncryptedQueryError::Model(ModelError::Container(e)))?;
    let doc = PagesDocument::from_package(pkg).map_err(EncryptedQueryError::Model)?;

    optimizer.stats.pruned_encrypted_members = dec_stats.pruned_encrypted_members;
    optimizer.stats.pruned_ciphertext_bytes = dec_stats.pruned_ciphertext_bytes;
    optimizer.stats.pruned_iwa_compressed_bytes = pruned_bytes;

    let pbkdf2_cost = (summary.pbkdf2_iterations as f64) * 0.0005;
    let aes_cost = ((active_bytes as f64) / 1024.0) * 0.12;
    let est_cost = pbkdf2_cost + aes_cost;

    let plan = PhysicalPlan {
        applied_rules: vec![
            "MidstatePbkdf2KeyDerivation",
            "EncryptedMemberPredicatePushdown",
            "AesCbcStreamPruning",
        ],
        pruned_components,
        active_components,
        active_iwa_bytes: active_bytes,
        pruned_iwa_bytes: pruned_bytes,
        column_mask: ColumnMask::from_fields(&[1, 2, 3, 5, 8, 12, 16, 17]),
        scan_strategy: PhysicalScanStrategy::EncryptedSelectiveMemberScan {
            decrypted_members: dec_stats.decrypted_members,
            pruned_members: dec_stats.pruned_encrypted_members,
            pruned_ciphertext_bytes: dec_stats.pruned_ciphertext_bytes,
            pbkdf2_iterations: dec_stats.pbkdf2_iterations,
            estimated_cost: est_cost,
        },
        fused_intervals: Vec::new(),
        use_memoized_delta_y_shift: false,
        total_estimated_cost: est_cost,
    };

    Ok((doc, plan, dec_stats))
}

/// Incrementally rasterizes dirty 64x64 tiles for a page using the facade framebuffer cache.
#[cfg(feature = "raster")]
pub fn execute_incremental_page_raster(
    optimizer: &mut QueryOptimizer,
    memo: &mut ExecutionMemoCache,
    doc: &PagesDocument,
    dirty_bits: &DirtyBitSet,
    page: &PageScene,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(RasterImage, PageRasterStats, PhysicalPlan), RasterError> {
    budget.validate()?;
    let page_idx = page.page_number.saturating_sub(1);
    let stats = if let Some(fb) = memo.page_raster_memo.get_mut(&page_idx) {
        fb.update_page_incremental(page, cfg, budget)?
    } else {
        let (fb, init_stats) = IncrementalPageFramebuffer::new_for_page(page, cfg, budget)?;
        memo.page_raster_memo.insert(page_idx, fb);
        init_stats
    };
    optimizer.stats.rasterized_page_caches = memo.page_raster_memo.len();
    let img = memo
        .page_raster_memo
        .get(&page_idx)
        .ok_or(RasterError::PageOutOfRange {
            requested: page_idx,
            total: memo.page_raster_memo.len(),
        })?
        .snapshot_image()?;
    let plan = optimizer.optimize(
        doc,
        dirty_bits,
        &LogicalPlan::RasterTileDirtyScanQuery {
            page_index: page_idx,
            total_tiles: stats.total_tiles,
            dirty_tiles: stats.dirty_tiles_rendered,
            dpi: cfg.dpi.min(u16::MAX as u32) as u16,
        },
    );
    Ok((img, stats, plan))
}

/// Exports a laid-out scene to PDF 1.7 with content-stream deduplication and query plan reporting.
#[cfg(feature = "pdf")]
pub fn execute_pdf_export_with_dedup(
    optimizer: &mut QueryOptimizer,
    doc: &PagesDocument,
    dirty_bits: &DirtyBitSet,
    scene: &SceneGraph,
    hyperlinks: &[HyperlinkSpan],
    cfg: &PdfExportConfig,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, PdfExportStats, PhysicalPlan), PdfError> {
    budget.validate()?;
    let (pdf_bytes, stats) = export_scene_to_pdf17(scene, hyperlinks, cfg, budget)?;
    optimizer.stats.last_pdf_dedup_streams_saved = stats.deduped_stream_hits;
    let total_candidates = stats.indirect_objects + stats.deduped_stream_hits;
    let plan = optimizer.optimize(
        doc,
        dirty_bits,
        &LogicalPlan::PdfStreamDedupQuery {
            page_count: stats.page_count,
            candidate_xobjects: total_candidates,
            unique_xobjects: stats.indirect_objects,
            flate_compress: cfg.compress_streams,
        },
    );
    Ok((pdf_bytes, stats, plan))
}

/// Solves a chart layout with 64-bit digest memoization and LTTB decimation cost planning.
#[cfg(feature = "chart")]
pub fn execute_memoized_chart_layout(
    optimizer: &mut QueryOptimizer,
    memo: &mut ExecutionMemoCache,
    doc: &PagesDocument,
    dirty_bits: &DirtyBitSet,
    spec: &ChartSpec,
    budget: &SecurityBudget,
) -> Result<(ChartLayoutPlan, PhysicalPlan), BudgetViolation> {
    budget.validate()?;
    let curr_digest = spec.compute_digest().0;
    let cached_opt = memo.chart_memo.get(&curr_digest).cloned();
    let raw_pts: usize = spec.series.iter().map(|s| s.values.len()).sum();
    let plan = optimizer.optimize(
        doc,
        dirty_bits,
        &LogicalPlan::ChartLayoutMemoQuery {
            series_count: spec.series.len(),
            raw_data_points: raw_pts,
            target_lttb_buckets: spec.max_lttb_points_per_series.max(64),
            prev_chart_digest: cached_opt.as_ref().map(|_| curr_digest),
            curr_chart_digest: curr_digest,
        },
    );
    if let Some(existing) = cached_opt {
        return Ok((existing, plan));
    }
    let solved = solve_chart_layout(spec, budget)?;
    memo.chart_memo.insert(curr_digest, solved.clone());
    optimizer.stats.memoized_charts = memo.chart_memo.len();
    Ok((solved, plan))
}

/// Compiles and typesets a LaTeX equation with 64-bit digest memoization.
#[cfg(feature = "equation")]
#[allow(clippy::too_many_arguments)]
pub fn execute_memoized_equation_typeset(
    optimizer: &mut QueryOptimizer,
    memo: &mut ExecutionMemoCache,
    doc: &PagesDocument,
    dirty_bits: &DirtyBitSet,
    latex: &str,
    font_size_pt: f32,
    display_mode: bool,
    color_rgba: u32,
    budget: &SecurityBudget,
) -> Result<(CompiledEquationBundle, PhysicalPlan), EquationError> {
    budget.validate()?;
    let (clean_body, delim_disp) = strip_outer_math_delimiters(latex);
    let disp = delim_disp.unwrap_or(display_mode);
    let curr_digest = EquationDigest64::compute(clean_body, font_size_pt, disp, color_rgba).0;
    let cached_opt = memo.equation_memo.get(&curr_digest).cloned();
    let plan = optimizer.optimize(
        doc,
        dirty_bits,
        &LogicalPlan::EquationTypesetMemoQuery {
            latex_bytes: clean_body.len(),
            estimated_ast_nodes: clean_body.len().div_ceil(2),
            prev_eq_digest: cached_opt.as_ref().map(|_| curr_digest),
            curr_eq_digest: curr_digest,
        },
    );
    if let Some(existing) = cached_opt {
        return Ok((existing, plan));
    }
    let compiled = compile_latex_equation(latex, font_size_pt, disp, color_rgba, budget)?;
    memo.equation_memo.insert(curr_digest, compiled.clone());
    optimizer.stats.memoized_equations = memo.equation_memo.len();
    Ok((compiled, plan))
}

/// Recalculates only dirty formula subgraphs in a workbook and emits the cost plan.
#[cfg(feature = "calc")]
pub fn execute_incremental_workbook_recalc(
    optimizer: &mut QueryOptimizer,
    doc: &PagesDocument,
    dirty_bits: &DirtyBitSet,
    workbook: &mut CalcWorkbook,
) -> Result<(RecalcStats, PhysicalPlan), BudgetViolation> {
    let total_cells: usize = workbook
        .sheets
        .iter()
        .map(|s| (s.rows as usize) * (s.cols as usize))
        .sum();
    let formula_cells: usize = workbook.sheets.iter().map(|s| s.formula_coords.len()).sum();
    let dirty_seed: usize = workbook
        .sheets
        .iter()
        .map(|s| s.dirty_bits.count_ones())
        .sum();
    let cross = workbook.sheets.len() > 1;
    let stats = workbook.recalc_dirty()?;
    let plan = optimizer.optimize(
        doc,
        dirty_bits,
        &LogicalPlan::TableDirtyRecalcQuery {
            total_cells,
            formula_cells,
            dirty_subgraph_cells: stats.evaluated_cells.max(dirty_seed),
            has_cross_table_refs: cross,
        },
    );
    Ok((stats, plan))
}

/// Projects numeric `f64` values from a single BNC v5 table column using POPCNT pruning.
pub fn execute_bnc_column_projection_f64(
    optimizer: &mut QueryOptimizer,
    doc: &PagesDocument,
    dirty_bits: &DirtyBitSet,
    packed: &PackedTableBncArchive,
    col: u32,
) -> (Vec<(u32, f64)>, PhysicalPlan) {
    let occ_rows: usize = packed
        .tiles
        .iter()
        .map(|t| t.row_occupancy.count_ones() as usize)
        .sum();
    let plan = optimizer.optimize(
        doc,
        dirty_bits,
        &LogicalPlan::TableBncColumnProjectionQuery {
            total_rows: packed.rows as usize,
            total_cols: packed.cols as usize,
            occupied_rows: occ_rows,
            projected_cols: vec![col],
            popcnt_slot_flags: BNC_FLAG_NUMBER_F64,
        },
    );
    let mut vals = Vec::with_capacity(occ_rows);
    for tile in &packed.tiles {
        tile.project_column_f64_popcnt(col as usize, &mut vals);
    }
    (vals, plan)
}
