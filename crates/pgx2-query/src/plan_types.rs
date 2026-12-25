#![forbid(unsafe_code)]

//! Query plan IR, zone maps, dirty masks, and cost report types.

use pgx2_edit::FusedReplaceInterval;
use pgx2_font::FontTableBitmask64;
use pgx2_layout::Dpi;
use pgx2_wire::{ColumnMask, ObjectId};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

static HOST_CLOCK_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Sets the host-supplied monotonic timestamp in nanoseconds (used on `wasm32` where `Instant::now()` panics).
pub fn set_host_clock_ns(ns: u64) {
    HOST_CLOCK_NS.store(ns, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MonotonicStamp {
    #[cfg(not(target_arch = "wasm32"))]
    instant: Instant,
    #[cfg(target_arch = "wasm32")]
    start_ns: u64,
}

impl MonotonicStamp {
    #[inline]
    pub(crate) fn now() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self {
                instant: Instant::now(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                start_ns: HOST_CLOCK_NS.load(std::sync::atomic::Ordering::Relaxed),
            }
        }
    }

    #[inline]
    pub(crate) fn elapsed_micros(self) -> u128 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.instant.elapsed().as_micros()
        }
        #[cfg(target_arch = "wasm32")]
        {
            let now_ns = HOST_CLOCK_NS.load(std::sync::atomic::Ordering::Relaxed);
            (now_ns.saturating_sub(self.start_ns) / 1_000) as u128
        }
    }
}

/// Constant `SPARSE_SCAN_SELECTIVITY_THRESHOLD` (SPARSE SCAN SELECTIVITY THRESHOLD).
pub const SPARSE_SCAN_SELECTIVITY_THRESHOLD: f64 = 0.22;

/// Represents `BlockZoneMap` (block zone map) in `plan_types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockZoneMap {
    pub block_index: usize,
    pub utf16_min: u32,
    pub utf16_max: u32,
    pub page_index: usize,
    pub section_index: usize,
    pub column_index: usize,
    pub x_left_px: i32,
    pub x_right_px: i32,
    pub y_top_px: i32,
    pub y_bottom_px: i32,
    pub fingerprint: u64,
}

/// Represents `FloatingShapeZoneMap` (floating shape zone map) in `plan_types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloatingShapeZoneMap {
    pub shape_id: ObjectId,
    pub page_index: usize,
    pub x_left_px: i32,
    pub x_right_px: i32,
    pub y_top_px: i32,
    pub y_bottom_px: i32,
    pub z_order: u32,
    pub wrap_active: bool,
}

/// Represents `CatalogStats` (catalog stats) in `plan_types`.
#[derive(Debug, Clone, Default)]
pub struct CatalogStats {
    pub total_components: usize,
    pub dirty_components: usize,
    pub total_blocks: usize,
    pub dirty_blocks: usize,
    pub total_pages: usize,
    pub total_floating_shapes: usize,
    pub total_iwa_compressed_bytes: usize,
    pub pruned_iwa_compressed_bytes: usize,
    pub pruned_encrypted_members: usize,
    pub pruned_ciphertext_bytes: usize,
    pub registered_font_faces: usize,
    pub shaping_word_cache_hits: usize,
    pub shaping_word_cache_misses: usize,
    pub embedded_media_assets: usize,
    pub pruned_media_entropy_bytes: usize,
    pub contour_wrap_obstacles: usize,
    pub contour_wrap_occupied_bands: u32,
    pub reused_page_digests: usize,
    pub toc_convergence_passes: usize,
    pub linked_thread_frames: usize,
    pub memoized_charts: usize,
    pub memoized_equations: usize,
    pub rasterized_page_caches: usize,
    pub last_pdf_dedup_streams_saved: usize,
    pub indexed_corpus_docs: usize,
    pub indexed_corpus_postings: usize,
}

/// Represents `PageDirtyMask256` (page dirty mask 256) in `plan_types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PageDirtyMask256 {
    pub words: [u64; 4],
    pub total_pages: usize,
    pub overflow_dirty_pages: usize,
}

impl PageDirtyMask256 {
    /// Executes `diff_digests` on `PageDirtyMask256`.
    pub fn diff_digests(prev: &[u64], curr: &[u64]) -> Self {
        let max_len = prev.len().max(curr.len());
        let mut words = [0u64; 4];
        let mut overflow = 0usize;
        for idx in 0..max_len {
            let same = match (prev.get(idx), curr.get(idx)) {
                (Some(&a), Some(&b)) => a == b,
                _ => false,
            };
            if !same {
                if idx < 256 {
                    words[idx >> 6] |= 1u64 << (idx & 63);
                } else {
                    overflow += 1;
                }
            }
        }
        Self {
            words,
            total_pages: curr.len(),
            overflow_dirty_pages: overflow,
        }
    }

    /// Executes `changed_page_count` on `PageDirtyMask256`.
    #[inline]
    pub fn changed_page_count(&self) -> usize {
        (self.words[0].count_ones()
            + self.words[1].count_ones()
            + self.words[2].count_ones()
            + self.words[3].count_ones()) as usize
            + self.overflow_dirty_pages
    }

    /// Executes `unchanged_prefix_pages` on `PageDirtyMask256`.
    #[inline]
    pub fn unchanged_prefix_pages(&self) -> usize {
        let mut prefix = 0usize;
        for w in &self.words {
            if *w == 0 {
                prefix += 64;
            } else {
                prefix += w.trailing_zeros() as usize;
                return prefix.min(self.total_pages);
            }
        }
        prefix.min(self.total_pages)
    }

    /// Returns whether `PageDirtyMask256` satisfies `is_page_dirty`.
    #[inline]
    pub fn is_page_dirty(&self, page_idx: usize) -> bool {
        if page_idx < 256 {
            ((self.words[page_idx >> 6] >> (page_idx & 63)) & 1) != 0
        } else {
            true
        }
    }

    /// Executes `iter_changed_pages` on `PageDirtyMask256`.
    pub fn iter_changed_pages(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.changed_page_count());
        for (wi, &word) in self.words.iter().enumerate() {
            let mut rem = word;
            while rem != 0 {
                let bit = rem.trailing_zeros() as usize;
                let idx = (wi << 6) + bit;
                if idx < self.total_pages {
                    out.push(idx);
                }
                rem &= rem - 1;
            }
        }
        out
    }
}

impl CatalogStats {
    /// Executes `dirty_selectivity` on `CatalogStats`.
    pub fn dirty_selectivity(&self) -> f64 {
        if self.total_blocks == 0 {
            1.0
        } else {
            (self.dirty_blocks as f64) / (self.total_blocks as f64)
        }
    }
}

/// Enumerates `LogicalPlan` variants for `plan_types`.
#[derive(Debug, Clone)]
pub enum LogicalPlan {
    ViewportRender {
        dpi: Dpi,
        y_min_px: i32,
        y_max_px: i32,
        projected_fields: ColumnMask,
    },
    SpatialRegionQuery {
        dpi: Dpi,
        page_index: usize,
        x_min_px: i32,
        y_min_px: i32,
        x_max_px: i32,
        y_max_px: i32,
        projected_fields: ColumnMask,
    },
    Utf16RangeQuery {
        utf16_start: u32,
        utf16_end: u32,
        projected_fields: ColumnMask,
    },
    IncrementalRelayout {
        dpi: Dpi,
    },
    FuseEditBatch {
        raw_edits: Vec<FusedReplaceInterval>,
    },
    EncryptedSelectiveOpen {
        include_tables: bool,
        include_media: bool,
    },
    TypographyShapingQuery {
        paragraph_count: usize,
        utf16_code_units: usize,
        font_table_mask: FontTableBitmask64,
        has_fallback_cascade: bool,
        vector_outline_mode: bool,
    },
    MediaAssetMetadataQuery {
        include_previews: bool,
        decode_visible_only: bool,
        visible_assets: Vec<String>,
    },
    ContourWrapLayoutQuery {
        page_index: usize,
        obstacle_count: usize,
        occupied_bands: u32,
        pre_sliced_chords: usize,
        line_queries: usize,
    },
    PageDigestPrefixReuseQuery {
        prev_digests: Vec<u64>,
        curr_digests: Vec<u64>,
        dpi: Dpi,
    },
    TocConvergencePlanQuery {
        toc_count: usize,
        candidate_headings: usize,
        estimated_toc_pages: usize,
        prev_toc_digest: Option<u64>,
        curr_toc_digest: u64,
    },
    TableDirtyRecalcQuery {
        total_cells: usize,
        formula_cells: usize,
        dirty_subgraph_cells: usize,
        has_cross_table_refs: bool,
    },
    TableBncColumnProjectionQuery {
        total_rows: usize,
        total_cols: usize,
        occupied_rows: usize,
        projected_cols: Vec<u32>,
        popcnt_slot_flags: u32,
    },
    ChartLayoutMemoQuery {
        series_count: usize,
        raw_data_points: usize,
        target_lttb_buckets: usize,
        prev_chart_digest: Option<u64>,
        curr_chart_digest: u64,
    },
    EquationTypesetMemoQuery {
        latex_bytes: usize,
        estimated_ast_nodes: usize,
        prev_eq_digest: Option<u64>,
        curr_eq_digest: u64,
    },
    RasterTileDirtyScanQuery {
        page_index: usize,
        total_tiles: usize,
        dirty_tiles: usize,
        dpi: u16,
    },
    PdfStreamDedupQuery {
        page_count: usize,
        candidate_xobjects: usize,
        unique_xobjects: usize,
        flate_compress: bool,
    },
    MultiDocBloomWandQuery {
        corpus_docs: usize,
        query_terms: usize,
        top_k: usize,
        blocks_skipped: usize,
        full_evals: usize,
    },
}

/// Enumerates `PhysicalScanStrategy` variants for `plan_types`.
#[derive(Debug, Clone, PartialEq)]
pub enum PhysicalScanStrategy {
    SparseDirtyBitsetScan {
        dirty_indices: Vec<usize>,
        estimated_cost: f64,
    },
    VectorizedSequentialScan {
        total_blocks: usize,
        estimated_cost: f64,
    },
    ZoneMapBinaryRangeScan {
        matched_blocks: Vec<usize>,
        pruned_blocks: usize,
        estimated_cost: f64,
    },
    SpatialGridPruningScan {
        page_index: usize,
        matched_blocks: Vec<usize>,
        pruned_blocks: usize,
        matched_floating_shapes: Vec<ObjectId>,
        pruned_floating_shapes: usize,
        estimated_cost: f64,
    },
    EncryptedSelectiveMemberScan {
        decrypted_members: usize,
        pruned_members: usize,
        pruned_ciphertext_bytes: usize,
        pbkdf2_iterations: u32,
        estimated_cost: f64,
    },
    FontTableBitmaskShapingScan {
        active_otl_tables: Vec<&'static str>,
        pruned_otl_tables: Vec<&'static str>,
        word_cache_slots: usize,
        estimated_cache_hit_ratio: f64,
        vector_outline_extraction: bool,
        estimated_cost: f64,
    },
    MediaHeaderLazyMetadataScan {
        header_probed_assets: usize,
        full_decoded_assets: usize,
        pruned_entropy_decode_bytes: usize,
        estimated_pixel_bytes_saved: u64,
        estimated_cost: f64,
    },
    ContourWrapBitGridPlan {
        page_index: usize,
        obstacle_count: usize,
        occupied_bands: u32,
        pre_sliced_chords: usize,
        unoccupied_band_fast_exits: u32,
        estimated_cost: f64,
    },
    PagePrefixDigestReuseScan {
        total_pages: usize,
        reused_prefix_pages: usize,
        reused_total_pages: usize,
        rerendered_pages: usize,
        dirty_mask_low64: u64,
        estimated_cost: f64,
    },
    TocDigestEarlyExitPlan {
        toc_count: usize,
        candidate_headings: usize,
        estimated_toc_pages: usize,
        passes_planned: usize,
        digest_matched_early_exit: bool,
        estimated_cost: f64,
    },
    TableDirtySubgraphEvalPlan {
        total_formula_cells: usize,
        dirty_subgraph_cells: usize,
        skipped_clean_cells: usize,
        use_incremental_bitset_dag: bool,
        estimated_cost: f64,
    },
    BncPopcntColumnProjectionScan {
        occupied_rows: usize,
        skipped_empty_rows: usize,
        projected_cols: usize,
        pruned_cols: usize,
        popcnt_direct_jumps: usize,
        estimated_cost: f64,
    },
    ChartLttbMemoPlan {
        raw_data_points: usize,
        decimated_points: usize,
        pruned_points: usize,
        digest_cache_hit: bool,
        bitgrid_label_slots: usize,
        estimated_cost: f64,
    },
    EquationTexBoxMemoPlan {
        latex_bytes: usize,
        estimated_ast_nodes: usize,
        atom_bitlut_lookups: usize,
        digest_cache_hit: bool,
        estimated_cost: f64,
    },
    RasterTileDirtyScanPlan {
        page_index: usize,
        total_tiles: usize,
        dirty_tiles: usize,
        clean_tiles_pruned: usize,
        dpi: u16,
        estimated_cost: f64,
    },
    PdfStreamDedupPlan {
        page_count: usize,
        candidate_xobjects: usize,
        unique_xobjects: usize,
        deduped_streams_saved: usize,
        flate_compress: bool,
        estimated_cost: f64,
    },
    Bloom256BlockMaxWandPlan {
        corpus_docs: usize,
        query_terms: usize,
        top_k: usize,
        blocks_skipped: usize,
        full_bm25_evals: usize,
        estimated_cost: f64,
    },
}

/// Represents `PhysicalPlan` (physical plan) in `plan_types`.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalPlan {
    pub applied_rules: Vec<&'static str>,
    pub pruned_components: Vec<String>,
    pub active_components: Vec<String>,
    pub active_iwa_bytes: usize,
    pub pruned_iwa_bytes: usize,
    pub column_mask: ColumnMask,
    pub scan_strategy: PhysicalScanStrategy,
    pub fused_intervals: Vec<FusedReplaceInterval>,
    pub use_memoized_delta_y_shift: bool,
    pub total_estimated_cost: f64,
}

/// Represents `ExplainAnalyzeReport` (explain analyze report) in `plan_types`.
#[derive(Debug, Clone)]
pub struct ExplainAnalyzeReport {
    pub plan: PhysicalPlan,
    pub plan_time_us: u128,
    pub exec_time_us: u128,
    pub actual_blocks_touched: usize,
    pub memo_hits_delta: usize,
    pub word_cache_hits_delta: usize,
    pub fast_in_place_patch: bool,
}

impl ExplainAnalyzeReport {
    /// Executes `format_tree` on `ExplainAnalyzeReport`.
    pub fn format_tree(&self, stats: &CatalogStats) -> String {
        let mut s = self.plan.explain(stats);
        s.push_str(&format!(
            "  [ANALYZE] plan_time={}us exec_time={}us actual_blocks_touched={} memo_hits_delta={} word_cache_hits_delta={} fast_in_place={} floating_shapes={} pruned_bytes={}B\n",
            self.plan_time_us,
            self.exec_time_us,
            self.actual_blocks_touched,
            self.memo_hits_delta,
            self.word_cache_hits_delta,
            self.fast_in_place_patch,
            stats.total_floating_shapes,
            self.plan.pruned_iwa_bytes
        ));
        s
    }
}

impl PhysicalPlan {
    /// Executes `explain` on `PhysicalPlan`.
    pub fn explain(&self, stats: &CatalogStats) -> String {
        let mut out = String::with_capacity(800);
        out.push_str(&format!(
            "PGX2 Cost-Based Query Plan (total_cost={:.2}, blocks={}, floating={}, dirty_sel={:.1}%)\n",
            self.total_estimated_cost,
            stats.total_blocks,
            stats.total_floating_shapes,
            stats.dirty_selectivity() * 100.0
        ));
        out.push_str(&format!(
            "  ├─ Applied Rewrites: [{}]\n",
            self.applied_rules.join(", ")
        ));
        out.push_str(&format!(
            "  ├─ Component Pruning: active={} ({}B), pruned={} ({}B) [{}]\n",
            self.active_components.len(),
            self.active_iwa_bytes,
            self.pruned_components.len(),
            self.pruned_iwa_bytes,
            self.pruned_components.join(", ")
        ));
        match &self.scan_strategy {
            PhysicalScanStrategy::SparseDirtyBitsetScan {
                dirty_indices,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: SparseDirtyBitsetScan (TZCNT bitset, dirty_rows={}, cost={:.2})\n",
                    dirty_indices.len(),
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::VectorizedSequentialScan {
                total_blocks,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: VectorizedSequentialScan (rows={}, cost={:.2})\n",
                    total_blocks, estimated_cost
                ));
            }
            PhysicalScanStrategy::ZoneMapBinaryRangeScan {
                matched_blocks,
                pruned_blocks,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: ZoneMapBinaryRangeScan (matched={}, pruned={}, cost={:.2})\n",
                    matched_blocks.len(),
                    pruned_blocks,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::SpatialGridPruningScan {
                page_index,
                matched_blocks,
                pruned_blocks,
                matched_floating_shapes,
                pruned_floating_shapes,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: SpatialGridPruningScan (page={}, matched_blocks={}, pruned_blocks={}, matched_shapes={}, pruned_shapes={}, cost={:.2})\n",
                    page_index,
                    matched_blocks.len(),
                    pruned_blocks,
                    matched_floating_shapes.len(),
                    pruned_floating_shapes,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::EncryptedSelectiveMemberScan {
                decrypted_members,
                pruned_members,
                pruned_ciphertext_bytes,
                pbkdf2_iterations,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: EncryptedSelectiveMemberScan (pbkdf2_iters={}, decrypted_members={}, pruned_members={}, pruned_cipher_bytes={}B, cost={:.2})\n",
                    pbkdf2_iterations,
                    decrypted_members,
                    pruned_members,
                    pruned_ciphertext_bytes,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::FontTableBitmaskShapingScan {
                active_otl_tables,
                pruned_otl_tables,
                word_cache_slots,
                estimated_cache_hit_ratio,
                vector_outline_extraction,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: FontTableBitmaskShapingScan (active_tables=[{}], pruned_tables=[{}], word_cache={}, est_hit={:.0}%, vector_paths={}, cost={:.2})\n",
                    active_otl_tables.join(","),
                    pruned_otl_tables.join(","),
                    word_cache_slots,
                    estimated_cache_hit_ratio * 100.0,
                    vector_outline_extraction,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::MediaHeaderLazyMetadataScan {
                header_probed_assets,
                full_decoded_assets,
                pruned_entropy_decode_bytes,
                estimated_pixel_bytes_saved,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: MediaHeaderLazyMetadataScan (probed={}, decoded={}, pruned_entropy={}B, saved_rgba={}B, cost={:.2})\n",
                    header_probed_assets,
                    full_decoded_assets,
                    pruned_entropy_decode_bytes,
                    estimated_pixel_bytes_saved,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::ContourWrapBitGridPlan {
                page_index,
                obstacle_count,
                occupied_bands,
                pre_sliced_chords,
                unoccupied_band_fast_exits,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: ContourWrapBitGridPlan (page={}, obstacles={}, occupied_bands={}/256, chords={}, fast_exits={}, cost={:.2})\n",
                    page_index,
                    obstacle_count,
                    occupied_bands,
                    pre_sliced_chords,
                    unoccupied_band_fast_exits,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::PagePrefixDigestReuseScan {
                total_pages,
                reused_prefix_pages,
                reused_total_pages,
                rerendered_pages,
                dirty_mask_low64,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: PagePrefixDigestReuseScan (pages={}, prefix_reuse={}, total_reuse={}, rerender={}, dirty_mask=0x{:016X}, cost={:.2})\n",
                    total_pages,
                    reused_prefix_pages,
                    reused_total_pages,
                    rerendered_pages,
                    dirty_mask_low64,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::TocDigestEarlyExitPlan {
                toc_count,
                candidate_headings,
                estimated_toc_pages,
                passes_planned,
                digest_matched_early_exit,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: TocDigestEarlyExitPlan (tocs={}, headings={}, toc_pages={}, passes={}, early_exit={}, cost={:.2})\n",
                    toc_count,
                    candidate_headings,
                    estimated_toc_pages,
                    passes_planned,
                    digest_matched_early_exit,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::TableDirtySubgraphEvalPlan {
                total_formula_cells,
                dirty_subgraph_cells,
                skipped_clean_cells,
                use_incremental_bitset_dag,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: TableDirtySubgraphEvalPlan (formulas={}, dirty_subgraph={}, skipped={}, incremental_dag={}, cost={:.2})\n",
                    total_formula_cells,
                    dirty_subgraph_cells,
                    skipped_clean_cells,
                    use_incremental_bitset_dag,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::BncPopcntColumnProjectionScan {
                occupied_rows,
                skipped_empty_rows,
                projected_cols,
                pruned_cols,
                popcnt_direct_jumps,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: BncPopcntColumnProjectionScan (occupied_rows={}, skipped_empty={}, proj_cols={}, pruned_cols={}, popcnt_jumps={}, cost={:.2})\n",
                    occupied_rows,
                    skipped_empty_rows,
                    projected_cols,
                    pruned_cols,
                    popcnt_direct_jumps,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::ChartLttbMemoPlan {
                raw_data_points,
                decimated_points,
                pruned_points,
                digest_cache_hit,
                bitgrid_label_slots,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: ChartLttbMemoPlan (raw_pts={}, decimated_pts={}, pruned_pts={}, digest_hit={}, bitgrid_slots={}, cost={:.2})\n",
                    raw_data_points,
                    decimated_points,
                    pruned_points,
                    digest_cache_hit,
                    bitgrid_label_slots,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::EquationTexBoxMemoPlan {
                latex_bytes,
                estimated_ast_nodes,
                atom_bitlut_lookups,
                digest_cache_hit,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: EquationTexBoxMemoPlan (latex_bytes={}, ast_nodes={}, bitlut_lookups={}, digest_hit={}, cost={:.2})\n",
                    latex_bytes,
                    estimated_ast_nodes,
                    atom_bitlut_lookups,
                    digest_cache_hit,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::RasterTileDirtyScanPlan {
                page_index,
                total_tiles,
                dirty_tiles,
                clean_tiles_pruned,
                dpi,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: RasterTileDirtyScanPlan (page={}, dirty_tiles={}/{}, pruned_tiles={}, dpi={}, cost={:.2})\n",
                    page_index,
                    dirty_tiles,
                    total_tiles,
                    clean_tiles_pruned,
                    dpi,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::PdfStreamDedupPlan {
                page_count,
                candidate_xobjects,
                unique_xobjects,
                deduped_streams_saved,
                flate_compress,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: PdfStreamDedupPlan (pages={}, xobjects={}/{}, dedup_saved={}, flate={}, cost={:.2})\n",
                    page_count,
                    unique_xobjects,
                    candidate_xobjects,
                    deduped_streams_saved,
                    flate_compress,
                    estimated_cost
                ));
            }
            PhysicalScanStrategy::Bloom256BlockMaxWandPlan {
                corpus_docs,
                query_terms,
                top_k,
                blocks_skipped,
                full_bm25_evals,
                estimated_cost,
            } => {
                out.push_str(&format!(
                    "  ├─ Scan Operator: Bloom256BlockMaxWandPlan (docs={}, terms={}, top_k={}, blocks_skipped={}, evals={}, cost={:.2})\n",
                    corpus_docs,
                    query_terms,
                    top_k,
                    blocks_skipped,
                    full_bm25_evals,
                    estimated_cost
                ));
            }
        }
        if !self.fused_intervals.is_empty() {
            out.push_str(&format!(
                "  ├─ Mutation Fusion: coalesced into {} disjoint UTF-16 interval(s)\n",
                self.fused_intervals.len()
            ));
        }
        out.push_str(&format!(
            "  └─ Layout Strategy: {}\n",
            if self.use_memoized_delta_y_shift {
                "LiveCoWSnapshot + MemoizedShaping + FastBlockPatch"
            } else {
                "FullFrameCascadePagination"
            }
        ));
        out
    }
}

/// Computes or performs `fuse_edit_intervals` in `plan_types`.
pub fn fuse_edit_intervals(mut edits: Vec<FusedReplaceInterval>) -> Vec<FusedReplaceInterval> {
    if edits.len() <= 1 {
        return edits;
    }
    edits.sort_by_key(|e| (e.start_utf16, e.end_utf16));
    let mut fused: Vec<FusedReplaceInterval> = Vec::with_capacity(edits.len());

    for item in edits {
        if let Some(prev) = fused.last_mut() {
            if item.start_utf16 <= prev.end_utf16 {
                prev.end_utf16 = prev.end_utf16.max(item.end_utf16);
                prev.replacement.push_str(&item.replacement);
                continue;
            }
        }
        fused.push(item);
    }
    fused
}
