#![forbid(unsafe_code)]

pub mod bloom_wand;
pub mod cost_model;

pub use bloom_wand::{
    hash_token_pair, naive_linear_token_contains_all, tokenize_multilingual_bm25,
    BlockMaxWandCorpusIndex, Bloom256, CorpusDocEntry, CorpusSearchHit, WandExecutionMetrics,
    WandPostingBlock64, WandPostingList, WAND_BLOCK_DOCS,
};
pub use cost_model::{
    CorpusScanStrategy, CostBasedQueryPlanner, CostModel, OptimizationGoal, PlannedQueryStats,
    QueryPlan, QueryPredicate, StrategyCostEstimate,
};

use pgx2_container::{read_zip_entries, PagesPackage};
use pgx2_contracts::SecurityBudget;
use pgx2_crypto::{
    decrypt_zip_entries_selective, inspect_encrypted_zip_entries, CryptoError, DecryptionStats,
};
use pgx2_drawable::ContourWrapBitGrid;
use pgx2_edit::{EditorSession, FusedReplaceInterval};
use pgx2_font::{FontTableBitmask64, SfntTag};
use pgx2_image::{probe_image_header, sniff_image_format, ImageHeader};
use pgx2_layout::{
    paginate_snapshot_cached, try_fast_single_block_relayout_in_place, BlockLayoutMetric, Dpi,
    FloatingLayoutMetric, LayoutConfig, LayoutMemoCache, SceneGraph,
};
use pgx2_model::{ModelError, PagesDocument};
use pgx2_wire::{ColumnMask, DirtyBitSet, ObjectId};
use std::collections::BTreeMap;
use std::time::Instant;

pub const SPARSE_SCAN_SELECTIVITY_THRESHOLD: f64 = 0.22;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PageDirtyMask256 {
    pub words: [u64; 4],
    pub total_pages: usize,
    pub overflow_dirty_pages: usize,
}

impl PageDirtyMask256 {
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

    #[inline]
    pub fn changed_page_count(&self) -> usize {
        (self.words[0].count_ones()
            + self.words[1].count_ones()
            + self.words[2].count_ones()
            + self.words[3].count_ones()) as usize
            + self.overflow_dirty_pages
    }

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

    #[inline]
    pub fn is_page_dirty(&self, page_idx: usize) -> bool {
        if page_idx < 256 {
            ((self.words[page_idx >> 6] >> (page_idx & 63)) & 1) != 0
        } else {
            true
        }
    }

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
    pub fn dirty_selectivity(&self) -> f64 {
        if self.total_blocks == 0 {
            1.0
        } else {
            (self.dirty_blocks as f64) / (self.total_blocks as f64)
        }
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncryptedQueryError {
    Crypto(CryptoError),
    Model(ModelError),
}

pub struct QueryOptimizer {
    pub zones: Vec<BlockZoneMap>,
    pub floating_zones: Vec<FloatingShapeZoneMap>,
    pub stats: CatalogStats,
    pub memo_cache: LayoutMemoCache,
    pub chart_memo: BTreeMap<u64, pgx2_chart::ChartLayoutPlan>,
    pub equation_memo: BTreeMap<u64, pgx2_equation::CompiledEquationBundle>,
    pub page_raster_memo: BTreeMap<usize, pgx2_raster::IncrementalPageFramebuffer>,
    cached_scene: Option<SceneGraph>,
}

impl Default for QueryOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl QueryOptimizer {
    pub fn new() -> Self {
        Self {
            zones: Vec::new(),
            floating_zones: Vec::new(),
            stats: CatalogStats::default(),
            memo_cache: LayoutMemoCache::default(),
            chart_memo: BTreeMap::new(),
            equation_memo: BTreeMap::new(),
            page_raster_memo: BTreeMap::new(),
            cached_scene: None,
        }
    }

    pub fn open_encrypted_selective(
        &mut self,
        zip_bytes: &[u8],
        password: &str,
        budget: &SecurityBudget,
        include_tables: bool,
        include_media: bool,
    ) -> Result<(PagesDocument, PhysicalPlan, DecryptionStats), EncryptedQueryError> {
        let entries = read_zip_entries(zip_bytes)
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
                && (name.starts_with("Index/Tables/")
                    || name.starts_with("Index/CalculationEngine"))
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

        self.stats.pruned_encrypted_members = dec_stats.pruned_encrypted_members;
        self.stats.pruned_ciphertext_bytes = dec_stats.pruned_ciphertext_bytes;
        self.stats.pruned_iwa_compressed_bytes = pruned_bytes;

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

    pub fn refresh_catalog(&mut self, doc: &PagesDocument, dirty_bits: &DirtyBitSet) {
        let mut total_bytes = 0usize;
        let mut dirty_comp = 0usize;
        for slot in doc.package.iwa_components.values() {
            total_bytes += slot.compressed_len_hint();
            if slot.is_dirty() {
                dirty_comp += 1;
            }
        }
        self.stats.total_components = doc.package.iwa_components.len();
        self.stats.dirty_components = dirty_comp;
        self.stats.total_blocks = self.zones.len();
        self.stats.dirty_blocks = dirty_bits.count_ones();
        self.stats.total_floating_shapes = self.floating_zones.len();
        self.stats.total_iwa_compressed_bytes = total_bytes;
        self.stats.shaping_word_cache_hits = self.memo_cache.word_cache.hits;
        self.stats.shaping_word_cache_misses = self.memo_cache.word_cache.misses;
        self.stats.memoized_charts = self.chart_memo.len();
        self.stats.memoized_equations = self.equation_memo.len();
        self.stats.rasterized_page_caches = self.page_raster_memo.len();
    }

    fn update_zones_from_scene(&mut self, scene: &SceneGraph, dpi: Dpi) {
        let page_stride = scene
            .pages
            .first()
            .map(|p| dpi.pt_to_px_round(p.height) + 28)
            .unwrap_or(1151);
        self.zones = scene
            .block_metrics
            .iter()
            .map(|m: &BlockLayoutMetric| {
                let page_y_base = (m.page_index as i32) * page_stride;
                BlockZoneMap {
                    block_index: m.block_index,
                    utf16_min: m.utf16_min,
                    utf16_max: m.utf16_max,
                    page_index: m.page_index,
                    section_index: m.section_index,
                    column_index: m.column_index,
                    x_left_px: dpi.pt_to_px_round(m.x_left),
                    x_right_px: dpi.pt_to_px_round(m.x_right),
                    y_top_px: page_y_base + dpi.pt_to_px_round(m.y_top),
                    y_bottom_px: page_y_base + dpi.pt_to_px_round(m.y_bottom),
                    fingerprint: m.fingerprint,
                }
            })
            .collect();
        self.floating_zones = scene
            .floating_metrics
            .iter()
            .map(|fm: &FloatingLayoutMetric| FloatingShapeZoneMap {
                shape_id: fm.shape_id,
                page_index: fm.page_index,
                x_left_px: dpi.pt_to_px_round(fm.x_left),
                x_right_px: dpi.pt_to_px_round(fm.x_right),
                y_top_px: dpi.pt_to_px_round(fm.y_top),
                y_bottom_px: dpi.pt_to_px_round(fm.y_bottom),
                z_order: fm.z_order,
                wrap_active: fm.wrap_active,
            })
            .collect();
        self.stats.total_blocks = self.zones.len();
        self.stats.total_pages = scene.pages.len();
        self.stats.total_floating_shapes = self.floating_zones.len();
        self.stats.toc_convergence_passes = scene.toc_report.passes_executed;
        self.stats.linked_thread_frames = scene.thread_layout.frames.len();
    }

    pub fn optimize(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        logical: &LogicalPlan,
    ) -> PhysicalPlan {
        self.refresh_catalog(doc, dirty_bits);
        let mut rules = vec!["ComponentLocatorPruning"];
        let mut active = Vec::new();
        let mut pruned = Vec::new();
        let mut active_bytes = 0usize;
        let mut pruned_bytes = 0usize;

        for (name, slot) in &doc.package.iwa_components {
            let needed = name == "Index/Document.iwa"
                || name == "Index/DocumentStylesheet.iwa"
                || slot.is_dirty();
            let sz = slot.compressed_len_hint();
            if needed {
                active.push(name.clone());
                active_bytes += sz;
            } else {
                pruned.push(name.clone());
                pruned_bytes += sz;
            }
        }
        self.stats.pruned_iwa_compressed_bytes = pruned_bytes;

        match logical {
            LogicalPlan::ViewportRender {
                y_min_px,
                y_max_px,
                projected_fields,
                ..
            } => {
                rules.push("ColumnarProjectionPushdown");
                rules.push("ZoneMapPredicatePushdown");
                let mut matched = Vec::new();
                for z in &self.zones {
                    if z.y_bottom_px >= *y_min_px && z.y_top_px <= *y_max_px {
                        matched.push(z.block_index);
                    }
                }
                let pruned_cnt = self.zones.len().saturating_sub(matched.len());
                let scan_cost =
                    ((self.zones.len().max(1) as f64).log2()) + (matched.len() as f64) * 0.35;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: *projected_fields,
                    scan_strategy: PhysicalScanStrategy::ZoneMapBinaryRangeScan {
                        matched_blocks: matched,
                        pruned_blocks: pruned_cnt,
                        estimated_cost: scan_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: self.cached_scene.is_some(),
                    total_estimated_cost: scan_cost + 1.0,
                }
            }
            LogicalPlan::SpatialRegionQuery {
                dpi,
                page_index,
                x_min_px,
                y_min_px,
                x_max_px,
                y_max_px,
                projected_fields,
            } => {
                rules.push("ColumnarProjectionPushdown");
                rules.push("Spatial2DBoundingBoxPruning");
                rules.push("MultiColumnHorizontalFilter");
                let page_stride = self
                    .cached_scene
                    .as_ref()
                    .and_then(|s| s.pages.first())
                    .map(|p| dpi.pt_to_px_round(p.height) + 28)
                    .unwrap_or(1151);
                let global_y0 = (*page_index as i32) * page_stride + *y_min_px;
                let global_y1 = (*page_index as i32) * page_stride + *y_max_px;

                let mut matched_blocks = Vec::new();
                for z in &self.zones {
                    if z.page_index == *page_index
                        && z.x_right_px >= *x_min_px
                        && z.x_left_px <= *x_max_px
                        && z.y_bottom_px >= global_y0
                        && z.y_top_px <= global_y1
                    {
                        matched_blocks.push(z.block_index);
                    }
                }
                let pruned_blocks = self.zones.len().saturating_sub(matched_blocks.len());

                let mut matched_shapes = Vec::new();
                for fz in &self.floating_zones {
                    if fz.page_index == *page_index
                        && fz.x_right_px >= *x_min_px
                        && fz.x_left_px <= *x_max_px
                        && fz.y_bottom_px >= *y_min_px
                        && fz.y_top_px <= *y_max_px
                    {
                        matched_shapes.push(fz.shape_id);
                    }
                }
                let pruned_shapes = self
                    .floating_zones
                    .len()
                    .saturating_sub(matched_shapes.len());

                let scan_cost = ((self.zones.len().max(1) as f64).log2())
                    + (matched_blocks.len() as f64) * 0.25
                    + (matched_shapes.len() as f64) * 0.20;

                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: *projected_fields,
                    scan_strategy: PhysicalScanStrategy::SpatialGridPruningScan {
                        page_index: *page_index,
                        matched_blocks,
                        pruned_blocks,
                        matched_floating_shapes: matched_shapes,
                        pruned_floating_shapes: pruned_shapes,
                        estimated_cost: scan_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: self.cached_scene.is_some(),
                    total_estimated_cost: scan_cost,
                }
            }
            LogicalPlan::Utf16RangeQuery {
                utf16_start,
                utf16_end,
                projected_fields,
            } => {
                rules.push("ColumnarProjectionPushdown");
                rules.push("ZoneMapPredicatePushdown");
                let start_idx = match self
                    .zones
                    .binary_search_by(|z| z.utf16_max.cmp(utf16_start))
                {
                    Ok(i) => i,
                    Err(i) => i,
                };
                let mut matched = Vec::new();
                for z in self.zones.iter().skip(start_idx) {
                    if z.utf16_min > *utf16_end {
                        break;
                    }
                    matched.push(z.block_index);
                }
                let pruned_cnt = self.zones.len().saturating_sub(matched.len());
                let scan_cost =
                    ((self.zones.len().max(1) as f64).log2()) + (matched.len() as f64) * 0.25;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: *projected_fields,
                    scan_strategy: PhysicalScanStrategy::ZoneMapBinaryRangeScan {
                        matched_blocks: matched,
                        pruned_blocks: pruned_cnt,
                        estimated_cost: scan_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: true,
                    total_estimated_cost: scan_cost,
                }
            }
            LogicalPlan::IncrementalRelayout { .. } => {
                let total = self.stats.total_blocks.max(1);
                let dirty_vec: Vec<usize> = dirty_bits.iter_ones().map(|i| i as usize).collect();
                let cost_sparse = (dirty_vec.len() as f64) * 1.8 + ((total as f64) / 64.0) * 0.05;
                let cost_seq = (total as f64) * 0.42;

                let use_sparse = self.cached_scene.is_some()
                    && self.floating_zones.is_empty()
                    && self.stats.dirty_selectivity() <= SPARSE_SCAN_SELECTIVITY_THRESHOLD
                    && cost_sparse < cost_seq;

                let (scan_strategy, est) = if use_sparse {
                    rules.push("SparseBitsetIndexSelection");
                    rules.push("LiveCoWStorageBypass");
                    rules.push("MemoizedShapingReuse");
                    (
                        PhysicalScanStrategy::SparseDirtyBitsetScan {
                            dirty_indices: dirty_vec,
                            estimated_cost: cost_sparse,
                        },
                        cost_sparse,
                    )
                } else {
                    rules.push("VectorizedFullLayoutSelection");
                    (
                        PhysicalScanStrategy::VectorizedSequentialScan {
                            total_blocks: total,
                            estimated_cost: cost_seq,
                        },
                        cost_seq,
                    )
                };

                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[
                        1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 14, 16, 17,
                    ]),
                    scan_strategy,
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: use_sparse,
                    total_estimated_cost: est,
                }
            }
            LogicalPlan::FuseEditBatch { raw_edits } => {
                rules.push("MutationIntervalFusion");
                let fused = fuse_edit_intervals(raw_edits.clone());
                let cost = (fused.len() as f64) * 0.9;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[3, 5, 8, 12, 17]),
                    scan_strategy: PhysicalScanStrategy::SparseDirtyBitsetScan {
                        dirty_indices: Vec::new(),
                        estimated_cost: cost,
                    },
                    fused_intervals: fused,
                    use_memoized_delta_y_shift: true,
                    total_estimated_cost: cost,
                }
            }
            LogicalPlan::EncryptedSelectiveOpen {
                include_tables,
                include_media,
            } => {
                rules.push("EncryptedMemberPredicatePushdown");
                let mut enc_active = Vec::new();
                let mut enc_pruned = Vec::new();
                let mut ea_bytes = 0usize;
                let mut ep_bytes = 0usize;
                for (name, slot) in &doc.package.iwa_components {
                    let keep = name == "Index/Document.iwa"
                        || name == "Index/DocumentStylesheet.iwa"
                        || name == "Index/Metadata.iwa"
                        || (*include_tables
                            && (name.starts_with("Index/Tables/")
                                || name.starts_with("Index/CalculationEngine")));
                    if keep {
                        enc_active.push(name.clone());
                        ea_bytes += slot.compressed_len_hint();
                    } else {
                        enc_pruned.push(name.clone());
                        ep_bytes += slot.compressed_len_hint();
                    }
                }
                for (name, raw) in &doc.package.raw_assets {
                    if *include_media && name.starts_with("Data/") {
                        enc_active.push(name.clone());
                        ea_bytes += raw.len();
                    } else if name.starts_with("Data/") {
                        enc_pruned.push(name.clone());
                        ep_bytes += raw.len();
                    }
                }
                let cost = ((ea_bytes as f64) / 1024.0) * 0.12;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: enc_pruned.clone(),
                    active_components: enc_active.clone(),
                    active_iwa_bytes: ea_bytes,
                    pruned_iwa_bytes: ep_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 2, 3, 5, 8, 12, 17]),
                    scan_strategy: PhysicalScanStrategy::EncryptedSelectiveMemberScan {
                        decrypted_members: enc_active.len(),
                        pruned_members: enc_pruned.len(),
                        pruned_ciphertext_bytes: ep_bytes,
                        pbkdf2_iterations: 100_000,
                        estimated_cost: cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: false,
                    total_estimated_cost: cost,
                }
            }
            LogicalPlan::TypographyShapingQuery {
                paragraph_count,
                utf16_code_units,
                font_table_mask,
                has_fallback_cascade,
                vector_outline_mode,
            } => {
                rules.push("FontTableBitmask64Pruning");
                rules.push("CmapPageBitmap2048Filter");
                rules.push("WordShapingCache2048Reuse");
                if *has_fallback_cascade {
                    rules.push("UnicodeRange128CascadePruning");
                }

                let mut active_otl = Vec::new();
                let mut pruned_otl = Vec::new();
                for &(label, tag) in &[
                    ("GDEF", SfntTag::GDEF),
                    ("GSUB", SfntTag::GSUB),
                    ("GPOS", SfntTag::GPOS),
                    ("kern", SfntTag::KERN),
                    ("morx", SfntTag::MORX),
                    ("fvar", SfntTag::FVAR),
                    ("HVAR", SfntTag::HVAR),
                    ("COLR", SfntTag::COLR),
                    ("vhea", SfntTag::VHEA),
                ] {
                    if font_table_mask.has(tag) {
                        active_otl.push(label);
                    } else {
                        pruned_otl.push(label);
                    }
                }

                let observed_total =
                    self.memo_cache.word_cache.hits + self.memo_cache.word_cache.misses;
                let hit_ratio = if observed_total >= 4 {
                    (self.memo_cache.word_cache.hits as f64) / (observed_total as f64)
                } else if *utf16_code_units > 512 {
                    0.78
                } else {
                    0.45
                };

                let per_u16_base = 0.008 + (active_otl.len() as f64) * 0.004;
                let outline_factor = if *vector_outline_mode { 2.4 } else { 1.0 };
                let est_cost = (*paragraph_count as f64) * 0.15
                    + (*utf16_code_units as f64)
                        * per_u16_base
                        * (1.0 - hit_ratio * 0.82)
                        * outline_factor;

                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[3, 5, 6, 8, 12]),
                    scan_strategy: PhysicalScanStrategy::FontTableBitmaskShapingScan {
                        active_otl_tables: active_otl,
                        pruned_otl_tables: pruned_otl,
                        word_cache_slots: 2048,
                        estimated_cache_hit_ratio: hit_ratio,
                        vector_outline_extraction: *vector_outline_mode,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: self.cached_scene.is_some(),
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::MediaAssetMetadataQuery {
                include_previews,
                decode_visible_only,
                visible_assets,
            } => {
                rules.push("HeaderOnlyImageProbeO1");
                if *decode_visible_only {
                    rules.push("LazyViewportEntropyDecodePruning");
                }
                let budget = SecurityBudget::strict_default();
                let mut probed = 0usize;
                let mut decoded = 0usize;
                let mut pruned_entropy = 0usize;
                let mut saved_rgba = 0u64;
                let mut media_active = Vec::new();
                let mut media_pruned = Vec::new();
                for (key, raw) in &doc.package.raw_assets {
                    let is_prev = key.starts_with("preview") && key.ends_with(".jpg");
                    let is_data = key.starts_with("Data/");
                    if (!is_data && !(*include_previews && is_prev))
                        || sniff_image_format(raw).is_none()
                    {
                        continue;
                    }
                    probed += 1;
                    let base = key.strip_prefix("Data/").unwrap_or(key);
                    let is_vis = !*decode_visible_only
                        || visible_assets.iter().any(|v| v == key || v == base);
                    if is_vis {
                        decoded += 1;
                        media_active.push(key.clone());
                    } else {
                        pruned_entropy += raw.len();
                        media_pruned.push(key.clone());
                        if let Ok(ImageHeader { width, height, .. }) =
                            probe_image_header(raw, &budget)
                        {
                            saved_rgba += (width as u64) * (height as u64) * 4;
                        }
                    }
                }
                let est_cost = (probed as f64) * 0.04 + (decoded as f64) * 3.8;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: media_pruned,
                    active_components: media_active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes + pruned_entropy,
                    column_mask: ColumnMask::from_fields(&[1, 3, 4]),
                    scan_strategy: PhysicalScanStrategy::MediaHeaderLazyMetadataScan {
                        header_probed_assets: probed,
                        full_decoded_assets: decoded,
                        pruned_entropy_decode_bytes: pruned_entropy,
                        estimated_pixel_bytes_saved: saved_rgba,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: true,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::ContourWrapLayoutQuery {
                page_index,
                obstacle_count,
                occupied_bands,
                pre_sliced_chords,
                line_queries,
            } => {
                rules.push("ContourBand256BitmaskFilter");
                rules.push("PreSlicedPolygonChordArena");
                let occ = (*occupied_bands).min(ContourWrapBitGrid::MAX_BANDS as u32);
                let fast_exits = (ContourWrapBitGrid::MAX_BANDS as u32).saturating_sub(occ);
                let hit_ratio = (occ as f64) / (ContourWrapBitGrid::MAX_BANDS as f64);
                let avg_chords_per_occ = if occ == 0 {
                    0.0
                } else {
                    (*pre_sliced_chords as f64) / (occ as f64)
                };
                let est_cost = (*line_queries as f64)
                    * (0.015 + hit_ratio * avg_chords_per_occ * 0.08)
                    + (*obstacle_count as f64) * 0.35;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 3, 4, 15]),
                    scan_strategy: PhysicalScanStrategy::ContourWrapBitGridPlan {
                        page_index: *page_index,
                        obstacle_count: *obstacle_count,
                        occupied_bands: occ,
                        pre_sliced_chords: *pre_sliced_chords,
                        unoccupied_band_fast_exits: fast_exits,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: false,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::PageDigestPrefixReuseQuery {
                prev_digests,
                curr_digests,
                ..
            } => {
                rules.push("PageDigestFnv64DiffBitset");
                rules.push("PrefixSuffixPageSvgCacheReuse");
                let mask = PageDirtyMask256::diff_digests(prev_digests, curr_digests);
                let total = curr_digests.len();
                let rerendered = mask.changed_page_count().min(total);
                let reused_total = total.saturating_sub(rerendered);
                let reused_prefix = mask.unchanged_prefix_pages();
                self.stats.reused_page_digests = reused_total;
                let est_cost = (reused_total as f64) * 0.012 + (rerendered as f64) * 2.85;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 2, 3, 4, 30, 31, 38]),
                    scan_strategy: PhysicalScanStrategy::PagePrefixDigestReuseScan {
                        total_pages: total,
                        reused_prefix_pages: reused_prefix,
                        reused_total_pages: reused_total,
                        rerendered_pages: rerendered,
                        dirty_mask_low64: mask.words[0],
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: reused_total > 0,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::TocConvergencePlanQuery {
                toc_count,
                candidate_headings,
                estimated_toc_pages,
                prev_toc_digest,
                curr_toc_digest,
            } => {
                rules.push("TocPageDigest64FixedPointCheck");
                let early_exit =
                    *prev_toc_digest == Some(*curr_toc_digest) && *curr_toc_digest != 0;
                if early_exit {
                    rules.push("TocPassOneEarlyExit");
                } else {
                    rules.push("BoundedTocRippleConvergence");
                }
                let passes = if *toc_count == 0 {
                    0
                } else if early_exit {
                    1
                } else {
                    2
                };
                let est_cost = (*candidate_headings as f64) * 0.06
                    + (*estimated_toc_pages as f64) * (passes.max(1) as f64) * 1.4;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[3, 5, 17, 38]),
                    scan_strategy: PhysicalScanStrategy::TocDigestEarlyExitPlan {
                        toc_count: *toc_count,
                        candidate_headings: *candidate_headings,
                        estimated_toc_pages: *estimated_toc_pages,
                        passes_planned: passes,
                        digest_matched_early_exit: early_exit,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: early_exit,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::TableDirtyRecalcQuery {
                total_cells,
                formula_cells,
                dirty_subgraph_cells,
                has_cross_table_refs,
            } => {
                rules.push("DirtyCellBitsetSubgraphPrune");
                if *has_cross_table_refs {
                    rules.push("CrossTableTopologicalOrder");
                }
                let dirty_capped = (*dirty_subgraph_cells).min(*formula_cells);
                let skipped = formula_cells.saturating_sub(dirty_capped);
                let dirty_ratio = if *formula_cells == 0 {
                    0.0
                } else {
                    (dirty_capped as f64) / (*formula_cells as f64)
                };
                let use_inc = dirty_ratio < 0.60;
                let bitset_words = (*total_cells).max(64).div_ceil(64);
                let inc_cost = (bitset_words as f64) * 0.008 + (dirty_capped as f64) * 0.42;
                let full_cost = (*formula_cells as f64) * 0.40;
                let est_cost = if use_inc { inc_cost } else { full_cost };
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[4, 6, 7, 91]),
                    scan_strategy: PhysicalScanStrategy::TableDirtySubgraphEvalPlan {
                        total_formula_cells: *formula_cells,
                        dirty_subgraph_cells: dirty_capped,
                        skipped_clean_cells: if use_inc { skipped } else { 0 },
                        use_incremental_bitset_dag: use_inc,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: use_inc,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::TableBncColumnProjectionQuery {
                total_rows,
                total_cols,
                occupied_rows,
                projected_cols,
                popcnt_slot_flags,
            } => {
                rules.push("TileRowOccupancy256BitmaskPrune");
                rules.push("BncV5PopcntSlotOffsetJump");
                let occ = (*occupied_rows).min(*total_rows);
                let skipped_rows = total_rows.saturating_sub(occ);
                let p_cols = projected_cols.len().min(*total_cols);
                let pruned_cols = total_cols.saturating_sub(p_cols);
                let slot_bits = popcnt_slot_flags.count_ones().max(1) as usize;
                let direct_jumps = occ.saturating_mul(p_cols).saturating_mul(slot_bits);
                let tile_count = (*total_rows).max(1).div_ceil(256);
                let est_cost = (tile_count as f64) * 0.02 + (direct_jumps as f64) * 0.035;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[5, 6, 7]),
                    scan_strategy: PhysicalScanStrategy::BncPopcntColumnProjectionScan {
                        occupied_rows: occ,
                        skipped_empty_rows: skipped_rows,
                        projected_cols: p_cols,
                        pruned_cols,
                        popcnt_direct_jumps: direct_jumps,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: true,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::ChartLayoutMemoQuery {
                series_count,
                raw_data_points,
                target_lttb_buckets,
                prev_chart_digest,
                curr_chart_digest,
            } => {
                rules.push("ChartDigest64MemoLookup");
                let hit = *prev_chart_digest == Some(*curr_chart_digest) && *curr_chart_digest != 0;
                let per_series_cap = (*target_lttb_buckets).max(8);
                let max_kept = (*series_count).max(1).saturating_mul(per_series_cap);
                let decimated = (*raw_data_points).min(max_kept.max(1));
                let pruned_pts = raw_data_points.saturating_sub(decimated);
                if pruned_pts > 0 {
                    rules.push("LttbExtremaBitsetDecimation");
                }
                rules.push("LabelOccupancyBitGridCollisionO1");
                let bitgrid_slots = decimated.min(256);
                let est_cost = if hit {
                    0.015
                } else {
                    (*raw_data_points as f64) * 0.0025
                        + (decimated as f64) * 0.045
                        + (bitgrid_slots as f64) * 0.012
                };
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 2, 3, 4, 8, 9]),
                    scan_strategy: PhysicalScanStrategy::ChartLttbMemoPlan {
                        raw_data_points: *raw_data_points,
                        decimated_points: decimated,
                        pruned_points: pruned_pts,
                        digest_cache_hit: hit,
                        bitgrid_label_slots: bitgrid_slots,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: hit,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::EquationTypesetMemoQuery {
                latex_bytes,
                estimated_ast_nodes,
                prev_eq_digest,
                curr_eq_digest,
            } => {
                rules.push("EquationDigest64MemoLookup");
                rules.push("KnuthAtomSpacingBitLutO1");
                let hit = *prev_eq_digest == Some(*curr_eq_digest) && *curr_eq_digest != 0;
                let nodes = (*estimated_ast_nodes).max((*latex_bytes).div_ceil(2));
                let bitlut_lookups = nodes.saturating_sub(1);
                let est_cost = if hit {
                    0.008
                } else {
                    (*latex_bytes as f64) * 0.006 + (nodes as f64) * 0.032
                };
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 2, 3, 6, 7]),
                    scan_strategy: PhysicalScanStrategy::EquationTexBoxMemoPlan {
                        latex_bytes: *latex_bytes,
                        estimated_ast_nodes: nodes,
                        atom_bitlut_lookups: bitlut_lookups,
                        digest_cache_hit: hit,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: hit,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::RasterTileDirtyScanQuery {
                page_index,
                total_tiles,
                dirty_tiles,
                dpi,
            } => {
                rules.push("TileDirtyBitmask64TzcntPruning");
                rules.push("Subpixel4x4PopcntAnalyticAa");
                let total = (*total_tiles).max(1);
                let dirty = (*dirty_tiles).min(total);
                let pruned_tiles = total.saturating_sub(dirty);
                let dpi_scale = ((*dpi as f64) / 96.0).max(0.5);
                let est_cost = (dirty as f64) * 0.14 * dpi_scale + 0.01;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 2, 3, 4, 6, 7]),
                    scan_strategy: PhysicalScanStrategy::RasterTileDirtyScanPlan {
                        page_index: *page_index,
                        total_tiles: total,
                        dirty_tiles: dirty,
                        clean_tiles_pruned: pruned_tiles,
                        dpi: *dpi,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: pruned_tiles > 0,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::PdfStreamDedupQuery {
                page_count,
                candidate_xobjects,
                unique_xobjects,
                flate_compress,
            } => {
                rules.push("PdfFnv1a64StreamDeduplication");
                if *flate_compress {
                    rules.push("PdfFlateZlibStreamCompression");
                }
                let unique = (*unique_xobjects).min(*candidate_xobjects);
                let saved = candidate_xobjects.saturating_sub(unique);
                let est_cost = (*page_count as f64) * 0.42
                    + (unique as f64) * if *flate_compress { 0.35 } else { 0.18 }
                    + (saved as f64) * 0.005;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 2, 3, 4, 5, 6, 7]),
                    scan_strategy: PhysicalScanStrategy::PdfStreamDedupPlan {
                        page_count: *page_count,
                        candidate_xobjects: *candidate_xobjects,
                        unique_xobjects: unique,
                        deduped_streams_saved: saved,
                        flate_compress: *flate_compress,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: saved > 0,
                    total_estimated_cost: est_cost,
                }
            }
            LogicalPlan::MultiDocBloomWandQuery {
                corpus_docs,
                query_terms,
                top_k,
                blocks_skipped,
                full_evals,
            } => {
                rules.push("Bloom256FourWordBitmaskPrefilter");
                rules.push("BlockMaxWand64DynamicThresholdPruning");
                let est_cost = (*full_evals as f64) * 0.018
                    + (*query_terms as f64) * 0.012
                    + ((*corpus_docs).saturating_sub(*full_evals) as f64) * 0.0004;
                PhysicalPlan {
                    applied_rules: rules,
                    pruned_components: pruned,
                    active_components: active,
                    active_iwa_bytes: active_bytes,
                    pruned_iwa_bytes: pruned_bytes,
                    column_mask: ColumnMask::from_fields(&[1, 3, 4]),
                    scan_strategy: PhysicalScanStrategy::Bloom256BlockMaxWandPlan {
                        corpus_docs: *corpus_docs,
                        query_terms: *query_terms,
                        top_k: *top_k,
                        blocks_skipped: *blocks_skipped,
                        full_bm25_evals: *full_evals,
                        estimated_cost: est_cost,
                    },
                    fused_intervals: Vec::new(),
                    use_memoized_delta_y_shift: *blocks_skipped > 0 || *full_evals < *corpus_docs,
                    total_estimated_cost: est_cost,
                }
            }
        }
    }

    pub fn execute_corpus_wand_query(
        &mut self,
        anchor_doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        index: &mut BlockMaxWandCorpusIndex,
        query: &str,
        top_k: usize,
    ) -> (Vec<CorpusSearchHit>, WandExecutionMetrics, PhysicalPlan) {
        let (hits, metrics) = index.search_block_max_wand_topk(query, top_k);
        self.stats.indexed_corpus_docs = index.docs.len();
        self.stats.indexed_corpus_postings = index.total_postings;
        let q_terms = tokenize_multilingual_bm25(query).len().max(1);
        let plan = self.optimize(
            anchor_doc,
            dirty_bits,
            &LogicalPlan::MultiDocBloomWandQuery {
                corpus_docs: metrics.total_docs,
                query_terms: q_terms,
                top_k,
                blocks_skipped: metrics.blocks_skipped_by_upper_bound,
                full_evals: metrics.full_bm25_evaluations,
            },
        );
        (hits, metrics, plan)
    }

    pub fn execute_incremental_page_raster(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        page: &pgx2_layout::PageScene,
        cfg: &pgx2_raster::RasterConfig,
        budget: &SecurityBudget,
    ) -> Result<
        (
            pgx2_image::RasterImage,
            pgx2_raster::PageRasterStats,
            PhysicalPlan,
        ),
        pgx2_raster::RasterError,
    > {
        let page_idx = page.page_number.saturating_sub(1);
        let stats = if let Some(fb) = self.page_raster_memo.get_mut(&page_idx) {
            fb.update_page_incremental(page, cfg, budget)?
        } else {
            let (fb, init_stats) =
                pgx2_raster::IncrementalPageFramebuffer::new_for_page(page, cfg, budget)?;
            self.page_raster_memo.insert(page_idx, fb);
            init_stats
        };
        self.stats.rasterized_page_caches = self.page_raster_memo.len();
        let img = self
            .page_raster_memo
            .get(&page_idx)
            .ok_or(pgx2_raster::RasterError::PageOutOfRange {
                requested: page_idx,
                total: self.page_raster_memo.len(),
            })?
            .snapshot_image()?;
        let plan = self.optimize(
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

    pub fn execute_pdf_export_with_dedup(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        scene: &SceneGraph,
        hyperlinks: &[pgx2_model::HyperlinkSpan],
        cfg: &pgx2_pdf::PdfExportConfig,
        budget: &SecurityBudget,
    ) -> Result<(Vec<u8>, pgx2_pdf::PdfExportStats, PhysicalPlan), pgx2_pdf::PdfError> {
        let (pdf_bytes, stats) = pgx2_pdf::export_scene_to_pdf17(scene, hyperlinks, cfg, budget)?;
        self.stats.last_pdf_dedup_streams_saved = stats.deduped_stream_hits;
        let total_candidates = stats.indirect_objects + stats.deduped_stream_hits;
        let plan = self.optimize(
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

    pub fn execute_memoized_chart_layout(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        spec: &pgx2_chart::ChartSpec,
        budget: &SecurityBudget,
    ) -> Result<(pgx2_chart::ChartLayoutPlan, PhysicalPlan), pgx2_contracts::BudgetViolation> {
        let curr_digest = spec.compute_digest().0;
        let cached_opt = self.chart_memo.get(&curr_digest).cloned();
        let raw_pts: usize = spec.series.iter().map(|s| s.values.len()).sum();
        let plan = self.optimize(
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
        let solved = pgx2_chart::solve_chart_layout(spec, budget)?;
        self.chart_memo.insert(curr_digest, solved.clone());
        self.stats.memoized_charts = self.chart_memo.len();
        Ok((solved, plan))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn execute_memoized_equation_typeset(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        latex: &str,
        font_size_pt: f32,
        display_mode: bool,
        color_rgba: u32,
        budget: &SecurityBudget,
    ) -> Result<(pgx2_equation::CompiledEquationBundle, PhysicalPlan), pgx2_equation::EquationError>
    {
        let (clean_body, delim_disp) = pgx2_equation::strip_outer_math_delimiters(latex);
        let disp = delim_disp.unwrap_or(display_mode);
        let curr_digest =
            pgx2_equation::EquationDigest64::compute(clean_body, font_size_pt, disp, color_rgba).0;
        let cached_opt = self.equation_memo.get(&curr_digest).cloned();
        let plan = self.optimize(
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
        let compiled =
            pgx2_equation::compile_latex_equation(latex, font_size_pt, disp, color_rgba, budget)?;
        self.equation_memo.insert(curr_digest, compiled.clone());
        self.stats.memoized_equations = self.equation_memo.len();
        Ok((compiled, plan))
    }

    pub fn execute_incremental_workbook_recalc(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        workbook: &mut pgx2_calc::CalcWorkbook,
    ) -> Result<(pgx2_calc::RecalcStats, PhysicalPlan), pgx2_contracts::BudgetViolation> {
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
        let plan = self.optimize(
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

    pub fn execute_bnc_column_projection_f64(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        packed: &pgx2_table::PackedTableBncArchive,
        col: u32,
    ) -> (Vec<(u32, f64)>, PhysicalPlan) {
        let occ_rows: usize = packed
            .tiles
            .iter()
            .map(|t| t.row_occupancy.count_ones() as usize)
            .sum();
        let plan = self.optimize(
            doc,
            dirty_bits,
            &LogicalPlan::TableBncColumnProjectionQuery {
                total_rows: packed.rows as usize,
                total_cols: packed.cols as usize,
                occupied_rows: occ_rows,
                projected_cols: vec![col],
                popcnt_slot_flags: pgx2_table::BNC_FLAG_NUMBER_F64,
            },
        );
        let mut vals = Vec::with_capacity(occ_rows);
        for tile in &packed.tiles {
            tile.project_column_f64_popcnt(col as usize, &mut vals);
        }
        (vals, plan)
    }

    pub fn execute_incremental_page_svgs(
        &mut self,
        doc: &PagesDocument,
        dirty_bits: &DirtyBitSet,
        prev_page_svgs: &[String],
        prev_digests: &[u64],
        curr_scene: &SceneGraph,
        dpi: Dpi,
    ) -> (Vec<String>, PageDirtyMask256, PhysicalPlan) {
        let logical = LogicalPlan::PageDigestPrefixReuseQuery {
            prev_digests: prev_digests.to_vec(),
            curr_digests: curr_scene.page_digests_fnv64.clone(),
            dpi,
        };
        let plan = self.optimize(doc, dirty_bits, &logical);
        let mask = PageDirtyMask256::diff_digests(prev_digests, &curr_scene.page_digests_fnv64);
        let mut out = Vec::with_capacity(curr_scene.pages.len());
        for idx in 0..curr_scene.pages.len() {
            let can_reuse = !mask.is_page_dirty(idx) && idx < prev_page_svgs.len();
            if can_reuse {
                out.push(prev_page_svgs[idx].clone());
            } else {
                out.push(curr_scene.render_page_svg_dpi(idx, dpi).unwrap_or_default());
            }
        }
        (out, mask, plan)
    }

    pub fn execute_incremental_layout(
        &mut self,
        session: &mut EditorSession,
        cfg: &LayoutConfig,
        dpi: Dpi,
    ) -> Result<(SceneGraph, PhysicalPlan), ModelError> {
        let (scene, report) = self.explain_analyze_incremental_layout(session, cfg, dpi)?;
        Ok((scene, report.plan))
    }

    pub fn explain_analyze_incremental_layout(
        &mut self,
        session: &mut EditorSession,
        cfg: &LayoutConfig,
        dpi: Dpi,
    ) -> Result<(SceneGraph, ExplainAnalyzeReport), ModelError> {
        let t_plan = Instant::now();
        self.stats.registered_font_faces = cfg
            .font_registry
            .as_ref()
            .map(|r| r.face_count())
            .unwrap_or_else(|| usize::from(cfg.shaping_face.is_some()));
        let logical = LogicalPlan::IncrementalRelayout { dpi };
        let plan = self.optimize(&session.doc, &session.dirty_paragraphs, &logical);
        let plan_time_us = t_plan.elapsed().as_micros();

        let t_exec = Instant::now();
        let hits_before = self.memo_cache.hits;
        let word_hits_before = self.memo_cache.word_cache.hits;

        let current_meta_key = (session.doc.body_storage_id, session.doc.meta_generation);
        let meta_fresh = self
            .memo_cache
            .doc_meta
            .as_ref()
            .map(|m| m.key == current_meta_key)
            .unwrap_or(false);
        if let Some(existing) = &self.cached_scene {
            if session.dirty_paragraphs.count_ones() == 0 && meta_fresh {
                let report = ExplainAnalyzeReport {
                    plan,
                    plan_time_us,
                    exec_time_us: t_exec.elapsed().as_micros(),
                    actual_blocks_touched: 0,
                    memo_hits_delta: 0,
                    word_cache_hits_delta: 0,
                    fast_in_place_patch: true,
                };
                return Ok((existing.clone(), report));
            }
        }

        if plan.use_memoized_delta_y_shift && !cfg.writing_mode.is_vertical() {
            if let Some(mut scene_box) = self.cached_scene.take() {
                let patched_ok = {
                    let (doc_mut, live_snap, dirty_ref) = session.split_layout_parts();
                    try_fast_single_block_relayout_in_place(
                        doc_mut,
                        live_snap,
                        dirty_ref,
                        &mut scene_box,
                        cfg,
                        &mut self.memo_cache,
                    )?
                };
                if patched_ok {
                    let dirty_cnt = session.dirty_paragraphs.count_ones();
                    if let Some(dirty_idx) = session.dirty_paragraphs.iter_ones().next() {
                        let di = dirty_idx as usize;
                        if di < self.zones.len() && di < scene_box.block_metrics.len() {
                            self.zones[di].utf16_max = scene_box.block_metrics[di].utf16_max;
                            self.zones[di].fingerprint = scene_box.block_metrics[di].fingerprint;
                            for k in (di + 1)..self.zones.len().min(scene_box.block_metrics.len()) {
                                self.zones[k].utf16_min = scene_box.block_metrics[k].utf16_min;
                                self.zones[k].utf16_max = scene_box.block_metrics[k].utf16_max;
                            }
                        }
                    }
                    session.clear_dirty_paragraphs();
                    self.stats.shaping_word_cache_hits = self.memo_cache.word_cache.hits;
                    self.stats.shaping_word_cache_misses = self.memo_cache.word_cache.misses;
                    let ret = scene_box.clone();
                    self.cached_scene = Some(scene_box);
                    let report = ExplainAnalyzeReport {
                        plan,
                        plan_time_us,
                        exec_time_us: t_exec.elapsed().as_micros(),
                        actual_blocks_touched: dirty_cnt,
                        memo_hits_delta: self.memo_cache.hits.saturating_sub(hits_before),
                        word_cache_hits_delta: self
                            .memo_cache
                            .word_cache
                            .hits
                            .saturating_sub(word_hits_before),
                        fast_in_place_patch: true,
                    };
                    return Ok((ret, report));
                }
                self.cached_scene = Some(scene_box);
            }
        }

        let scene = {
            let (doc_mut, live_snap, _) = session.split_layout_parts();
            paginate_snapshot_cached(doc_mut, live_snap, cfg, &mut self.memo_cache)?
        };
        let total_touched = scene.block_metrics.len();
        self.update_zones_from_scene(&scene, dpi);
        self.stats.shaping_word_cache_hits = self.memo_cache.word_cache.hits;
        self.stats.shaping_word_cache_misses = self.memo_cache.word_cache.misses;
        session.clear_dirty_paragraphs();
        self.cached_scene = Some(scene.clone());

        let report = ExplainAnalyzeReport {
            plan,
            plan_time_us,
            exec_time_us: t_exec.elapsed().as_micros(),
            actual_blocks_touched: total_touched,
            memo_hits_delta: self.memo_cache.hits.saturating_sub(hits_before),
            word_cache_hits_delta: self
                .memo_cache
                .word_cache
                .hits
                .saturating_sub(word_hits_before),
            fast_in_place_patch: false,
        };
        Ok((scene, report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_edit::Utf16Offset;
    use pgx2_model::{
        ColumnLayoutSpec, FloatingShape, RgbaColor, ShapeAnchor, TextWrapMode, VerticalTextAlign,
    };

    #[test]
    fn query_optimizer_switches_sparse_vs_full_and_prunes_2d_spatial_zones() {
        let text = (0..100)
            .map(|i| {
                format!(
                    "문단 번호 {} 비용 기반 쿼리 옵티마이저 Zone-Map 인덱싱 테스트 문장입니다.",
                    i
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
        let mut session = EditorSession::new(doc);
        let mut opt = QueryOptimizer::new();
        let cfg = LayoutConfig::default();

        let (scene1, plan1) = opt
            .execute_incremental_layout(&mut session, &cfg, Dpi::Css96)
            .unwrap();
        assert!(matches!(
            plan1.scan_strategy,
            PhysicalScanStrategy::VectorizedSequentialScan { .. }
        ));
        assert!(scene1.pages.len() >= 3);

        session
            .replace_text_utf16(Utf16Offset(0), Utf16Offset(2), "갱신", "single_edit")
            .unwrap();
        let prev_hits = opt.memo_cache.hits;
        let (_, report2) = opt
            .explain_analyze_incremental_layout(&mut session, &cfg, Dpi::Css96)
            .unwrap();
        assert!(matches!(
            report2.plan.scan_strategy,
            PhysicalScanStrategy::SparseDirtyBitsetScan { .. }
        ));
        assert!(report2.fast_in_place_patch);
        assert_eq!(report2.actual_blocks_touched, 1);
        assert!(opt.memo_cache.hits >= prev_hits + 95);
        assert!(report2
            .plan
            .pruned_components
            .contains(&"Index/CalculationEngine.iwa".to_string()));

        let total_u16 = session.utf_index().total_utf16();
        session
            .set_column_layout_range(
                Utf16Offset(0),
                total_u16,
                ColumnLayoutSpec::equal(2, 18.0),
                true,
                true,
            )
            .unwrap();
        let sh_id = session.doc.allocate_object_id().unwrap();
        let st_id = session.doc.allocate_object_id().unwrap();
        let sty_id = session.doc.allocate_object_id().unwrap();
        session
            .insert_floating_shape(FloatingShape {
                shape_id: sh_id,
                style_id: Some(sty_id),
                storage_id: st_id,
                anchor: ShapeAnchor::PageFloating { page_index: 0 },
                x_pt: 420.0,
                y_pt: 90.0,
                width_pt: 110.0,
                height_pt: 70.0,
                corner_radius_pt: 4.0,
                padding_pt: [8.0, 6.0, 8.0, 6.0],
                fill_color: Some(RgbaColor {
                    r: 248,
                    g: 250,
                    b: 252,
                    a: 255,
                }),
                stroke_color: None,
                stroke_width_pt: 0.0,
                has_shadow: false,
                wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 8.0 },
                vertical_align: VerticalTextAlign::Top,
                internal_columns: ColumnLayoutSpec::single(),
                z_order: 0,
                text: "우측 상단 부동 상자".to_string(),
                para_runs: Vec::new(),
                char_runs: Vec::new(),
            })
            .unwrap();

        let _ = opt
            .execute_incremental_layout(&mut session, &cfg, Dpi::Css96)
            .unwrap();

        let left_col_plan = opt.optimize(
            &session.doc,
            &session.dirty_paragraphs,
            &LogicalPlan::SpatialRegionQuery {
                dpi: Dpi::Css96,
                page_index: 0,
                x_min_px: 60,
                y_min_px: 60,
                x_max_px: 340,
                y_max_px: 500,
                projected_fields: ColumnMask::from_fields(&[3, 5, 12]),
            },
        );
        if let PhysicalScanStrategy::SpatialGridPruningScan {
            matched_blocks,
            pruned_blocks,
            matched_floating_shapes,
            pruned_floating_shapes,
            ..
        } = left_col_plan.scan_strategy
        {
            assert!(!matched_blocks.is_empty());
            assert!(pruned_blocks > matched_blocks.len());
            assert!(matched_floating_shapes.is_empty());
            assert_eq!(pruned_floating_shapes, 1);
        } else {
            panic!("expected SpatialGridPruningScan");
        }
    }

    #[test]
    fn page_prefix_digest_reuse_and_toc_early_exit_plan_prune_unchanged_pages() {
        let text = (0..180)
            .map(|i| {
                format!(
                    "다중 페이지 다이제스트 재사용 테스트 {}번째 문단입니다. 변경되지 않은 앞뒤 페이지 SVG 캐시를 O(1) 비트마스크로 즉시 재사용합니다.",
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
        let mut session = EditorSession::new(doc);
        let mut opt = QueryOptimizer::new();
        let cfg = LayoutConfig::default();

        let (scene1, _) = opt
            .execute_incremental_layout(&mut session, &cfg, Dpi::Css96)
            .unwrap();
        assert!(scene1.pages.len() >= 4);
        let prev_svgs: Vec<String> = (0..scene1.pages.len())
            .map(|i| scene1.render_page_svg_dpi(i, Dpi::Css96).unwrap())
            .collect();
        let prev_digests = scene1.page_digests_fnv64.clone();

        let tail_u16 = session.utf_index().total_utf16();
        session
            .replace_text_utf16(
                Utf16Offset(tail_u16.0.saturating_sub(4)),
                tail_u16,
                "완료",
                "tail_edit",
            )
            .unwrap();
        let (scene2, _) = opt
            .execute_incremental_layout(&mut session, &cfg, Dpi::Css96)
            .unwrap();

        let (reused_svgs, mask, plan) = opt.execute_incremental_page_svgs(
            &session.doc,
            &session.dirty_paragraphs,
            &prev_svgs,
            &prev_digests,
            &scene2,
            Dpi::Css96,
        );
        assert_eq!(reused_svgs.len(), scene2.pages.len());
        assert_eq!(mask.changed_page_count(), 1);
        assert_eq!(mask.unchanged_prefix_pages(), scene2.pages.len() - 1);
        assert!(plan
            .explain(&opt.stats)
            .contains("PagePrefixDigestReuseScan"));

        let toc_plan = opt.optimize(
            &session.doc,
            &session.dirty_paragraphs,
            &LogicalPlan::TocConvergencePlanQuery {
                toc_count: 1,
                candidate_headings: 24,
                estimated_toc_pages: 2,
                prev_toc_digest: Some(0xABCD_1234_5678_90EF),
                curr_toc_digest: 0xABCD_1234_5678_90EF,
            },
        );
        assert!(matches!(
            toc_plan.scan_strategy,
            PhysicalScanStrategy::TocDigestEarlyExitPlan {
                passes_planned: 1,
                digest_matched_early_exit: true,
                ..
            }
        ));

        let tbl_plan = opt.optimize(
            &session.doc,
            &session.dirty_paragraphs,
            &LogicalPlan::TableDirtyRecalcQuery {
                total_cells: 4096,
                formula_cells: 512,
                dirty_subgraph_cells: 6,
                has_cross_table_refs: true,
            },
        );
        assert!(matches!(
            tbl_plan.scan_strategy,
            PhysicalScanStrategy::TableDirtySubgraphEvalPlan {
                skipped_clean_cells: 506,
                use_incremental_bitset_dag: true,
                ..
            }
        ));

        let bnc_plan = opt.optimize(
            &session.doc,
            &session.dirty_paragraphs,
            &LogicalPlan::TableBncColumnProjectionQuery {
                total_rows: 1024,
                total_cols: 12,
                occupied_rows: 180,
                projected_cols: vec![1, 3],
                popcnt_slot_flags: pgx2_table::BNC_FLAG_NUMBER_F64,
            },
        );
        assert!(matches!(
            bnc_plan.scan_strategy,
            PhysicalScanStrategy::BncPopcntColumnProjectionScan {
                occupied_rows: 180,
                skipped_empty_rows: 844,
                projected_cols: 2,
                pruned_cols: 10,
                ..
            }
        ));
    }

    #[test]
    fn chart_lttb_and_equation_tex_box_memo_plans_prune_redundant_solves() {
        let doc = PagesDocument::new_blank_korean_a4("차트 및 수식 메모이제이션 테스트").unwrap();
        let dirty = DirtyBitSet::with_capacity_bits(8);
        let budget = SecurityBudget::strict_default();
        let mut opt = QueryOptimizer::new();

        let mut spec =
            pgx2_chart::ChartSpec::new("시계열 센서", pgx2_chart::ChartKind::Line, 420.0, 260.0);
        spec.max_lttb_points_per_series = 64;
        spec.series.push(pgx2_chart::ChartSeries::new(
            "진폭",
            (0..500).map(|i| ((i as f64) * 0.05).sin() * 20.0).collect(),
        ));

        let (solved1, cplan1) = opt
            .execute_memoized_chart_layout(&doc, &dirty, &spec, &budget)
            .unwrap();
        assert!(matches!(
            cplan1.scan_strategy,
            PhysicalScanStrategy::ChartLttbMemoPlan {
                raw_data_points: 500,
                digest_cache_hit: false,
                ..
            }
        ));
        let (solved2, cplan2) = opt
            .execute_memoized_chart_layout(&doc, &dirty, &spec, &budget)
            .unwrap();
        assert_eq!(solved1.bars.len(), solved2.bars.len());
        assert!(matches!(
            cplan2.scan_strategy,
            PhysicalScanStrategy::ChartLttbMemoPlan {
                digest_cache_hit: true,
                ..
            }
        ));
        assert!(cplan2.total_estimated_cost < 0.05);

        let latex = r"\int_{0}^{\infty} e^{-x^2} \, dx = \frac{\sqrt{\pi}}{2}";
        let (eq1, eplan1) = opt
            .execute_memoized_equation_typeset(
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
            PhysicalScanStrategy::EquationTexBoxMemoPlan {
                digest_cache_hit: false,
                ..
            }
        ));
        let (eq2, eplan2) = opt
            .execute_memoized_equation_typeset(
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
            PhysicalScanStrategy::EquationTexBoxMemoPlan {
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
        let mut doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
        let dirty = DirtyBitSet::with_capacity_bits(16);
        let mut opt = QueryOptimizer::new();
        opt.refresh_catalog(&doc, &dirty);
        let budget = SecurityBudget::strict_default();

        let scene1 =
            pgx2_layout::paginate_document(&mut doc, &pgx2_layout::LayoutConfig::default())
                .unwrap();
        let rcfg = pgx2_raster::RasterConfig {
            dpi: 96,
            force_procedural_glyphs: true,
            ..pgx2_raster::RasterConfig::default()
        };
        let (img1, rstats1, rplan1) = opt
            .execute_incremental_page_raster(&doc, &dirty, &scene1.pages[0], &rcfg, &budget)
            .unwrap();
        assert_eq!(rstats1.dirty_tiles_rendered, rstats1.total_tiles);
        assert!(matches!(
            rplan1.scan_strategy,
            PhysicalScanStrategy::RasterTileDirtyScanPlan {
                clean_tiles_pruned: 0,
                ..
            }
        ));

        let mut snap = doc.read_body_snapshot().unwrap();
        snap.text = snap.text.replacen("1번 문단", "1번 수정", 1);
        doc.write_body_snapshot(&snap).unwrap();
        let scene2 =
            pgx2_layout::paginate_document(&mut doc, &pgx2_layout::LayoutConfig::default())
                .unwrap();
        let (img2, rstats2, rplan2) = opt
            .execute_incremental_page_raster(&doc, &dirty, &scene2.pages[0], &rcfg, &budget)
            .unwrap();
        assert_ne!(img1.rgba, img2.rgba);
        assert!(rstats2.dirty_tiles_rendered < rstats2.total_tiles / 2);
        assert!(rplan2.total_estimated_cost < rplan1.total_estimated_cost * 0.5);

        let pcfg = pgx2_pdf::PdfExportConfig::default();
        let (pdf_bytes, pstats, pplan) = opt
            .execute_pdf_export_with_dedup(&doc, &dirty, &scene2, &[], &pcfg, &budget)
            .unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));
        assert_eq!(pstats.page_count, scene2.pages.len());
        assert!(pplan.explain(&opt.stats).contains("PdfStreamDedupPlan"));
    }

    #[test]
    fn bloom256_and_block_max_wand_match_naive_bm25_and_prune_blocks() {
        let budget = SecurityBudget::strict_default();
        let mut index = BlockMaxWandCorpusIndex::new();
        for i in 0..320usize {
            let title = format!("Document {} Technical Spec", i);
            let body = if i % 53 == 0 {
                format!(
                    "한글 서브픽셀 래스터라이저 POPCNT 최적화 아키텍처 문서 {}. Vector engine BM25 BlockMax WAND target.",
                    i
                )
            } else if i % 7 == 0 {
                format!(
                    "일반 문서 조판 레이아웃 및 테이블 수식 계산 테스트 번호 {}.",
                    i
                )
            } else {
                format!(
                    "배경 노이즈 코퍼스 텍스트 항목 번호 {} standard filler paragraph content.",
                    i
                )
            };
            index
                .index_text_document(&format!("doc_{}.pages", i), &title, &body, &budget)
                .unwrap();
        }

        let query = "서브픽셀 래스터라이저 POPCNT";
        let (naive_hits, naive_m) = index.naive_full_scan_bm25_topk(query, 5);
        let (wand_hits, wand_m) = index.search_block_max_wand_topk(query, 5);
        assert_eq!(naive_hits.len(), 5);
        assert_eq!(naive_hits.len(), wand_hits.len());
        for (a, b) in naive_hits.iter().zip(wand_hits.iter()) {
            assert_eq!(a.doc_id, b.doc_id);
            assert!((a.score_bm25 - b.score_bm25).abs() < 1.0e-9);
        }
        assert!(wand_m.full_bm25_evaluations < naive_m.full_bm25_evaluations / 3);

        let (conj_hits, conj_m) = index.search_conjunctive_bloom256(query, 10);
        assert!(!conj_hits.is_empty());
        assert!(conj_m.bloom_docs_pruned > 280);

        let mut tiny = SecurityBudget::strict_default();
        tiny.max_corpus_posting_entries = 2;
        let mut idx2 = BlockMaxWandCorpusIndex::new();
        let err = idx2
            .index_text_document("x", "title one two", "three four five", &tiny)
            .unwrap_err();
        assert_eq!(err.code(), "PGX2-B026");
    }
}
