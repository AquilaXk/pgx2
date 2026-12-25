#![forbid(unsafe_code)]

//! Cost-based incremental layout planner, Bloom256, and Block-Max WAND search engine.

pub mod bloom_wand;
pub mod cost_model;
mod optimizer;
mod plan_types;

pub use bloom_wand::{
    hash_token_pair, naive_linear_token_contains_all, tokenize_multilingual_bm25,
    BlockMaxWandCorpusIndex, Bloom256, CorpusDocEntry, CorpusSearchHit, WandExecutionMetrics,
    WandPostingBlock64, WandPostingList, WAND_BLOCK_DOCS,
};
pub use cost_model::{
    CorpusScanStrategy, CostBasedQueryPlanner, CostModel, OptimizationGoal, PlannedQueryStats,
    QueryPlan, QueryPredicate, StrategyCostEstimate,
};
pub use optimizer::QueryOptimizer;
pub use plan_types::{
    fuse_edit_intervals, set_host_clock_ns, BlockZoneMap, CatalogStats, EncryptedQueryError,
    ExplainAnalyzeReport, FloatingShapeZoneMap, LogicalPlan, PageDirtyMask256, PhysicalPlan,
    PhysicalScanStrategy, SPARSE_SCAN_SELECTIVITY_THRESHOLD,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;
    use pgx2_edit::{EditorSession, Utf16Offset};
    use pgx2_layout::{Dpi, LayoutConfig};
    use pgx2_model::{
        ColumnLayoutSpec, FloatingShape, PagesDocument, RgbaColor, ShapeAnchor, TextWrapMode,
        VerticalTextAlign,
    };
    use pgx2_wire::{ColumnMask, DirtyBitSet};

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
                bezier_path: None,
                tail_arrow: false,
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
