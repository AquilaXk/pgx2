#![forbid(unsafe_code)]

//! Deep integration tests for `pgx2-query` cost-based optimizer, predicate pushdown,
//! Bloom256 branchless/batch-64 filtering, Block-Max WAND BM25 parity, and dirty bitmasks.

use pgx2_contracts::SecurityBudget;
use pgx2_query::{
    hash_token_pair, naive_linear_token_contains_all, tokenize_multilingual_bm25,
    BlockMaxWandCorpusIndex, Bloom256, CorpusScanStrategy, CostBasedQueryPlanner, CostModel,
    OptimizationGoal, PageDirtyMask256, QueryPredicate,
};

fn build_synthetic_multilingual_corpus(doc_count: usize) -> (BlockMaxWandCorpusIndex, Vec<String>) {
    let mut idx = BlockMaxWandCorpusIndex::new();
    let mut texts = Vec::with_capacity(doc_count);
    for i in 0..doc_count {
        let mut body = format!(
            "document_{i} quarterly report analysis architecture system layout raster engine "
        );
        if i % 7 == 0 {
            body.push_str("한글 유니코드 타이포그래피 렌더링 성능 측정 ");
        }
        if i % 13 == 0 {
            body.push_str("revenue margin forecast dividend ");
        }
        if i % 29 == 0 {
            body.push_str("rare_sentinel_token_alpha ");
        }
        if i % 41 == 0 {
            body.push_str("rare_sentinel_token_beta ");
        }
        if i % 5 == 0 {
            body.push_str("footnote citation heading paragraph ");
        }
        let title = if i % 11 == 0 {
            format!("Quarterly Brief #{i}")
        } else {
            format!("Internal Memo #{i}")
        };
        idx.index_text_document(
            &format!("doc-{i:04}.pages"),
            &title,
            &body,
            &SecurityBudget::strict_default(),
        )
        .unwrap();
        texts.push(body);
    }
    idx.finalize_blocks();
    (idx, texts)
}

#[test]
fn cost_model_selects_linear_below_crossover_and_indexed_above_crossover() {
    let (small_idx, _) = build_synthetic_multilingual_corpus(12);
    let planner_default = CostBasedQueryPlanner::new(CostModel::default());
    let small_plan = planner_default.plan(&small_idx, "revenue margin", None, 10, true);
    assert_eq!(small_plan.strategy, CorpusScanStrategy::LinearFullScan);
    let explain = small_plan.explain();
    assert!(explain.contains("LinearFullScan"));
    assert!(explain.contains("Candidate Comparison"));

    let (large_idx, _) = build_synthetic_multilingual_corpus(400);
    let planner_lat = CostBasedQueryPlanner::new(CostModel::low_latency());
    let large_conj = planner_lat.plan(
        &large_idx,
        "rare_sentinel_token_alpha revenue",
        None,
        10,
        true,
    );
    assert_ne!(large_conj.strategy, CorpusScanStrategy::LinearFullScan);
    assert!(large_conj.estimated_selectivity < 0.15);

    let large_disj = planner_lat.plan(&large_idx, "revenue footnote", None, 10, false);
    assert_eq!(large_disj.strategy, CorpusScanStrategy::BlockMaxWandTopK);

    let planner_mem = CostBasedQueryPlanner::new(CostModel::low_memory());
    let mem_small = planner_mem.plan(&small_idx, "revenue", None, 5, false);
    assert_eq!(mem_small.strategy, CorpusScanStrategy::LinearFullScan);

    let mut custom_mem = CostModel::low_memory();
    custom_mem.mem_cost_per_kb = 12.0;
    let planner_extreme_mem = CostBasedQueryPlanner::new(custom_mem);
    let extreme_plan = planner_extreme_mem.plan(&large_idx, "document_0", None, 5, false);
    assert!(extreme_plan.chosen_cost.weighted_cost > 0.0);
    assert_eq!(extreme_plan.alternatives.len(), 3);
}

#[test]
fn predicate_pushdown_and_residual_filters_match_exact_semantics() {
    let (mut idx, _) = build_synthetic_multilingual_corpus(240);
    let nested_pred = QueryPredicate::And(vec![
        QueryPredicate::TermContains("revenue".to_string()),
        QueryPredicate::And(vec![
            QueryPredicate::TitlePrefix("Quarterly".to_string()),
            QueryPredicate::MinTokenCount(10),
            QueryPredicate::MaxTokenCount(40),
            QueryPredicate::DocKeyContains(".pages".to_string()),
        ]),
    ]);
    let (pushed, residuals) = nested_pred.pushdown_split();
    assert_eq!(pushed, vec!["revenue".to_string()]);
    assert_eq!(residuals.len(), 4);

    let planner = CostBasedQueryPlanner::new(CostModel::low_latency());
    let plan = planner.plan(&idx, "footnote", Some(&nested_pred), 20, true);
    assert!(plan.pushed_terms.contains(&"revenue".to_string()));
    assert!(plan.pushed_terms.contains(&"footnote".to_string()));
    assert_eq!(plan.residual_predicates.len(), 4);

    let (hits, stats) = planner.execute(&mut idx, &plan);
    assert_eq!(stats.hits_returned, hits.len());
    for h in &hits {
        let entry = idx.doc_entry(h.doc_id).expect("valid doc entry");
        assert!(entry.title.starts_with("Quarterly"));
        assert!(entry.token_len >= 10 && entry.token_len <= 40);
        assert!(entry.doc_key.contains(".pages"));
    }

    let explain_txt = plan.explain();
    assert!(explain_txt.contains("Pushed-Down Index Terms"));
    assert!(explain_txt.contains("Residual Predicates"));
    assert!(explain_txt.contains("MinimizeLatency"));
}

#[test]
fn all_three_strategies_return_identical_top_k_as_naive_bm25_and_linear_scan() {
    let (mut idx, texts) = build_synthetic_multilingual_corpus(320);
    let queries = [
        "revenue margin",
        "한글 유니코드 렌더링",
        "rare_sentinel_token_alpha footnote",
        "quarterly architecture",
    ];

    for q in queries {
        let q_tokens = tokenize_multilingual_bm25(q);
        let naive_conj_count = texts
            .iter()
            .filter(|t| {
                let d_toks = tokenize_multilingual_bm25(t);
                naive_linear_token_contains_all(&d_toks, &q_tokens)
            })
            .count();
        let (bloom_hits, _) = idx.search_conjunctive_bloom256(q, 500);
        assert_eq!(
            bloom_hits.len(),
            naive_conj_count,
            "Bloom256 conjunctive hit count diverged for query '{}'",
            q
        );

        let (naive_topk, _) = idx.naive_full_scan_bm25_topk(q, 10);
        let (wand_topk, wand_metrics) = idx.search_block_max_wand_topk(q, 10);
        assert_eq!(naive_topk.len(), wand_topk.len());
        for (a, b) in naive_topk.iter().zip(wand_topk.iter()) {
            assert_eq!(a.doc_id, b.doc_id, "top-k doc_id mismatch for '{}'", q);
            assert!(
                (a.score_bm25 - b.score_bm25).abs() < 1e-4,
                "BM25 score mismatch: {} vs {}",
                a.score_bm25,
                b.score_bm25
            );
        }
        assert!(wand_metrics.total_docs == 320);

        let planner = CostBasedQueryPlanner::new(CostModel {
            goal: OptimizationGoal::Balanced {
                latency_weight: 0.7,
                memory_weight: 0.3,
            },
            ..CostModel::default()
        });
        let plan = planner.plan(&idx, q, None, 10, false);
        let (cbo_hits, _) = planner.execute(&mut idx, &plan);
        assert_eq!(cbo_hits.len(), naive_topk.len());
        for (a, b) in cbo_hits.iter().zip(naive_topk.iter()) {
            assert!(
                (a.score_bm25 - b.score_bm25).abs() < 1e-4,
                "CBO BM25 score diverged from naive top-k: {} vs {}",
                a.score_bm25,
                b.score_bm25
            );
        }
    }
}

#[test]
fn bloom256_branchless_and_batch_mask64_match_scalar_exactly() {
    let mut filters = Vec::with_capacity(192);
    for i in 0..192usize {
        let mut b = Bloom256::default();
        b.insert_token("common_token");
        if i % 3 == 0 {
            b.insert_token("alpha");
        }
        if i % 5 == 0 {
            b.insert_token("beta");
        }
        if i % 11 == 0 {
            b.insert_token("한글키워드");
        }
        filters.push(b);
    }

    let query_masks = [
        Bloom256::from_tokens(["alpha", "beta"].into_iter()),
        Bloom256::from_tokens(["common_token", "한글키워드"].into_iter()),
        Bloom256::from_tokens(["nonexistent_xyz"].into_iter()),
        Bloom256::default(),
    ];

    for qm in query_masks {
        for chunk in filters.chunks(64) {
            let batch_mask = Bloom256::filter_batch_mask64(chunk, &qm);
            let mut expected_mask = 0u64;
            for (bit, doc_b) in chunk.iter().enumerate() {
                let scalar = doc_b.contains_all_bits(&qm);
                let manual = (doc_b.words[0] & qm.words[0]) == qm.words[0]
                    && (doc_b.words[1] & qm.words[1]) == qm.words[1]
                    && (doc_b.words[2] & qm.words[2]) == qm.words[2]
                    && (doc_b.words[3] & qm.words[3]) == qm.words[3];
                assert_eq!(scalar, manual);
                if scalar {
                    expected_mask |= 1u64 << bit;
                }
            }
            assert_eq!(batch_mask, expected_mask);
        }
    }

    let (h1a, h2a) = hash_token_pair(b"typography");
    let (h1b, h2b) = hash_token_pair(b"typography");
    assert_eq!((h1a, h2a), (h1b, h2b));
    assert_ne!(
        hash_token_pair(b"typography"),
        hash_token_pair(b"rasterizer")
    );
}

#[test]
fn page_dirty_mask256_handles_exact_diffs_and_overflow_pages() {
    let mut prev = vec![0x1111u64; 300];
    let mut curr = prev.clone();
    curr[0] ^= 1;
    curr[63] ^= 1;
    curr[64] ^= 1;
    curr[255] ^= 1;
    curr[260] ^= 1;
    curr[299] ^= 1;

    let mask = PageDirtyMask256::diff_digests(&prev, &curr);
    assert_eq!(mask.total_pages, 300);
    assert_eq!(mask.overflow_dirty_pages, 2);
    assert_eq!(mask.words[0] & 1, 1);
    assert_eq!((mask.words[0] >> 63) & 1, 1);
    assert_eq!(mask.words[1] & 1, 1);
    assert_eq!((mask.words[3] >> 63) & 1, 1);

    prev.push(0x9999);
    let shrink_mask = PageDirtyMask256::diff_digests(&prev, &curr);
    assert_eq!(shrink_mask.overflow_dirty_pages, 3);
}
