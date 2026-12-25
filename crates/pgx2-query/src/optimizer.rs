#![forbid(unsafe_code)]

//! Cost-based incremental layout, selective decryption, and query executor.

use crate::bloom_wand::{
    tokenize_multilingual_bm25, BlockMaxWandCorpusIndex, CorpusSearchHit, WandExecutionMetrics,
};
use crate::plan_types::*;
use pgx2_container::{read_zip_entries, PagesPackage};
use pgx2_contracts::SecurityBudget;
use pgx2_crypto::{
    decrypt_zip_entries_selective, inspect_encrypted_zip_entries, CryptoError, DecryptionStats,
};
use pgx2_drawable::ContourWrapBitGrid;
use pgx2_edit::EditorSession;
use pgx2_font::SfntTag;
use pgx2_image::{probe_image_header, sniff_image_format, ImageHeader};
use pgx2_layout::{
    paginate_snapshot_cached, try_fast_single_block_relayout_in_place, BlockLayoutMetric, Dpi,
    FloatingLayoutMetric, LayoutConfig, LayoutMemoCache, SceneGraph,
};
use pgx2_model::{ModelError, PagesDocument};
use pgx2_wire::{ColumnMask, DirtyBitSet};
use std::collections::BTreeMap;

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
        let t_plan = MonotonicStamp::now();
        self.stats.registered_font_faces = cfg
            .font_registry
            .as_ref()
            .map(|r| r.face_count())
            .unwrap_or_else(|| usize::from(cfg.shaping_face.is_some()));
        let logical = LogicalPlan::IncrementalRelayout { dpi };
        let plan = self.optimize(&session.doc, &session.dirty_paragraphs, &logical);
        let plan_time_us = t_plan.elapsed_micros();

        let t_exec = MonotonicStamp::now();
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
                    exec_time_us: t_exec.elapsed_micros(),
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
                        exec_time_us: t_exec.elapsed_micros(),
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
            exec_time_us: t_exec.elapsed_micros(),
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
