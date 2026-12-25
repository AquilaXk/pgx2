#![forbid(unsafe_code)]

use crate::bloom_wand::{
    tokenize_multilingual_bm25, BlockMaxWandCorpusIndex, Bloom256, CorpusSearchHit,
};

/// Optimization objective governing latency vs memory trade-offs in `CostModel`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OptimizationGoal {
    /// Favor lowest query wall-clock latency even when auxiliary index structures use more RAM.
    MinimizeLatency,
    /// Favor minimal working-set memory footprint over raw scan throughput.
    MinimizeMemory,
    /// Explicit weighted linear combination of normalized latency and memory cost.
    Balanced {
        latency_weight: f64,
        memory_weight: f64,
    },
}

impl Default for OptimizationGoal {
    fn default() -> Self {
        Self::Balanced {
            latency_weight: 0.75,
            memory_weight: 0.25,
        }
    }
}

/// Configurable cost model calibrating linear scan, Bloom256 prefiltering, and Block-Max WAND.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CostModel {
    pub goal: OptimizationGoal,
    pub cpu_linear_doc_us: f64,
    pub cpu_bloom_word_us: f64,
    pub cpu_wand_block_us: f64,
    pub cpu_bm25_eval_us: f64,
    pub mem_cost_per_kb: f64,
    pub linear_scan_crossover_docs: usize,
    pub bloom_selectivity_threshold: f64,
}

impl Default for CostModel {
    fn default() -> Self {
        Self {
            goal: OptimizationGoal::default(),
            cpu_linear_doc_us: 0.42,
            cpu_bloom_word_us: 0.012,
            cpu_wand_block_us: 0.18,
            cpu_bm25_eval_us: 0.35,
            mem_cost_per_kb: 0.08,
            linear_scan_crossover_docs: 32,
            bloom_selectivity_threshold: 0.35,
        }
    }
}

impl CostModel {
    /// Latency-first profile suitable for interactive document search.
    pub fn low_latency() -> Self {
        Self {
            goal: OptimizationGoal::MinimizeLatency,
            linear_scan_crossover_docs: 16,
            bloom_selectivity_threshold: 0.45,
            ..Self::default()
        }
    }

    /// Memory-constrained profile suitable for WASM and embedded environments.
    pub fn low_memory() -> Self {
        Self {
            goal: OptimizationGoal::MinimizeMemory,
            mem_cost_per_kb: 0.65,
            linear_scan_crossover_docs: 128,
            bloom_selectivity_threshold: 0.22,
            ..Self::default()
        }
    }

    /// Executes `combine_cost` on `CostModel`.
    #[inline]
    pub fn combine_cost(&self, latency_us: f64, memory_bytes: usize) -> f64 {
        let mem_cost = ((memory_bytes as f64) / 1024.0) * self.mem_cost_per_kb;
        match self.goal {
            OptimizationGoal::MinimizeLatency => latency_us + mem_cost * 0.05,
            OptimizationGoal::MinimizeMemory => latency_us * 0.25 + mem_cost * 2.0,
            OptimizationGoal::Balanced {
                latency_weight,
                memory_weight,
            } => latency_us * latency_weight + mem_cost * memory_weight,
        }
    }
}

/// Logical filter predicate subject to algebraic pushdown and selectivity ordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryPredicate {
    TermContains(String),
    TitlePrefix(String),
    MinTokenCount(usize),
    MaxTokenCount(usize),
    DocKeyContains(String),
    And(Vec<QueryPredicate>),
}

impl QueryPredicate {
    /// Flatten nested conjunctions and separate index-pushable term filters from residual filters.
    pub fn pushdown_split(&self) -> (Vec<String>, Vec<QueryPredicate>) {
        let mut pushed_terms = Vec::new();
        let mut residual = Vec::new();
        self.collect_parts(&mut pushed_terms, &mut residual);
        pushed_terms.sort();
        pushed_terms.dedup();
        (pushed_terms, residual)
    }

    fn collect_parts(&self, pushed_terms: &mut Vec<String>, residual: &mut Vec<QueryPredicate>) {
        match self {
            QueryPredicate::TermContains(t) => {
                for tok in tokenize_multilingual_bm25(t) {
                    pushed_terms.push(tok);
                }
            }
            QueryPredicate::And(children) => {
                for child in children {
                    child.collect_parts(pushed_terms, residual);
                }
            }
            other => residual.push(other.clone()),
        }
    }
}

/// Physical execution strategy selected by the cost-based corpus query planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorpusScanStrategy {
    LinearFullScan,
    Bloom256BatchPrefilter,
    BlockMaxWandTopK,
}

impl CorpusScanStrategy {
    /// Converts `CorpusScanStrategy` using `as_str`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LinearFullScan => "LinearFullScan",
            Self::Bloom256BatchPrefilter => "Bloom256BatchPrefilter",
            Self::BlockMaxWandTopK => "BlockMaxWandTopK",
        }
    }
}

/// Candidate strategy evaluation record for `EXPLAIN` transparency.
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyCostEstimate {
    pub strategy: CorpusScanStrategy,
    pub estimated_latency_us: f64,
    pub estimated_memory_bytes: usize,
    pub weighted_cost: f64,
}

/// Executable physical plan emitted by `CostBasedQueryPlanner`.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryPlan {
    pub raw_query: String,
    pub pushed_terms: Vec<String>,
    pub residual_predicates: Vec<QueryPredicate>,
    pub top_k: usize,
    pub conjunctive: bool,
    pub corpus_docs: usize,
    pub estimated_selectivity: f64,
    pub strategy: CorpusScanStrategy,
    pub chosen_cost: StrategyCostEstimate,
    pub alternatives: Vec<StrategyCostEstimate>,
    pub goal: OptimizationGoal,
}

impl QueryPlan {
    /// Format a structured human-readable `EXPLAIN` plan tree with cost trade-offs.
    pub fn explain(&self) -> String {
        let mut out = String::with_capacity(512);
        out.push_str(&format!(
            "EXPLAIN PGX2 QueryPlan (strategy={}, docs={}, top_k={}, selectivity={:.2}%)\n",
            self.strategy.as_str(),
            self.corpus_docs,
            self.top_k,
            self.estimated_selectivity * 100.0
        ));
        out.push_str(&format!("  |- Goal: {:?}\n", self.goal));
        out.push_str(&format!(
            "  |- Pushed-Down Index Terms ({}): [{}]\n",
            self.pushed_terms.len(),
            self.pushed_terms.join(", ")
        ));
        out.push_str(&format!(
            "  |- Residual Predicates ({}): {:?}\n",
            self.residual_predicates.len(),
            self.residual_predicates
        ));
        out.push_str(&format!(
            "  |- Chosen Cost: latency={:.2}us, working_mem={}B, weighted={:.3}\n",
            self.chosen_cost.estimated_latency_us,
            self.chosen_cost.estimated_memory_bytes,
            self.chosen_cost.weighted_cost
        ));
        out.push_str("  `- Candidate Comparison:\n");
        for alt in &self.alternatives {
            let mark = if alt.strategy == self.strategy {
                "*"
            } else {
                " "
            };
            out.push_str(&format!(
                "     {} {:24} latency={:8.2}us  mem={:8}B  score={:8.3}\n",
                mark,
                alt.strategy.as_str(),
                alt.estimated_latency_us,
                alt.estimated_memory_bytes,
                alt.weighted_cost
            ));
        }
        out
    }
}

/// Execution telemetry collected while running a `QueryPlan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlannedQueryStats {
    pub strategy_used: Option<CorpusScanStrategy>,
    pub docs_scanned: usize,
    pub bloom_candidates: usize,
    pub residual_filtered_out: usize,
    pub hits_returned: usize,
}

/// Cost-based planner choosing between linear scan, Bloom256 batch prefilter, and Block-Max WAND.
#[derive(Debug, Clone, Copy, Default)]
pub struct CostBasedQueryPlanner {
    pub cost_model: CostModel,
}

impl CostBasedQueryPlanner {
    /// Creates a new `CostBasedQueryPlanner` instance.
    pub fn new(cost_model: CostModel) -> Self {
        Self { cost_model }
    }

    /// Executes `plan` on `CostBasedQueryPlanner`.
    pub fn plan(
        &self,
        index: &BlockMaxWandCorpusIndex,
        query: &str,
        extra_predicate: Option<&QueryPredicate>,
        top_k: usize,
        conjunctive: bool,
    ) -> QueryPlan {
        let mut pushed_terms = tokenize_multilingual_bm25(query);
        let mut residual_predicates = Vec::new();
        if let Some(pred) = extra_predicate {
            let (p_terms, p_res) = pred.pushdown_split();
            pushed_terms.extend(p_terms);
            residual_predicates.extend(p_res);
        }
        pushed_terms.sort();
        pushed_terms.dedup();

        let corpus_docs = index.doc_count();
        let mut term_df_pairs: Vec<(String, usize)> = pushed_terms
            .iter()
            .map(|t| (t.clone(), index.term_doc_freq(t)))
            .collect();
        term_df_pairs.sort_by_key(|(_, df)| *df);
        let ordered_terms: Vec<String> = term_df_pairs.iter().map(|(t, _)| t.clone()).collect();

        let estimated_selectivity = if corpus_docs == 0 || term_df_pairs.is_empty() {
            1.0
        } else if conjunctive {
            let mut sel = 1.0f64;
            for &(_, df) in &term_df_pairs {
                sel *= ((df.max(1) as f64) / (corpus_docs as f64)).clamp(0.001, 1.0);
            }
            sel.clamp(0.0005, 1.0)
        } else {
            let min_df = term_df_pairs.first().map(|x| x.1).unwrap_or(corpus_docs);
            ((min_df.max(1) as f64) / (corpus_docs as f64)).clamp(0.001, 1.0)
        };

        let n = corpus_docs as f64;
        let term_cnt = ordered_terms.len().max(1) as f64;

        let lin_latency = n * self.cost_model.cpu_linear_doc_us * (0.5 + 0.5 * term_cnt);
        let lin_mem = top_k.max(1) * 64;
        let lin_est = StrategyCostEstimate {
            strategy: CorpusScanStrategy::LinearFullScan,
            estimated_latency_us: lin_latency,
            estimated_memory_bytes: lin_mem,
            weighted_cost: self.cost_model.combine_cost(lin_latency, lin_mem),
        };

        let bloom_latency = n * self.cost_model.cpu_bloom_word_us
            + (n * estimated_selectivity) * self.cost_model.cpu_bm25_eval_us;
        let bloom_mem = corpus_docs * 32 + top_k.max(1) * 64;
        let bloom_est = StrategyCostEstimate {
            strategy: CorpusScanStrategy::Bloom256BatchPrefilter,
            estimated_latency_us: bloom_latency,
            estimated_memory_bytes: bloom_mem,
            weighted_cost: self.cost_model.combine_cost(bloom_latency, bloom_mem),
        };

        let blocks = corpus_docs.div_ceil(64).max(1) as f64;
        let skip_frac = (1.0 - estimated_selectivity).clamp(0.0, 0.92);
        let wand_latency =
            blocks * term_cnt * self.cost_model.cpu_wand_block_us * (1.0 - 0.65 * skip_frac)
                + (n * estimated_selectivity).min((top_k.max(1) * 4) as f64)
                    * self.cost_model.cpu_bm25_eval_us;
        let wand_mem = (corpus_docs * 48) + ((blocks as usize) * 32 * ordered_terms.len().max(1));
        let wand_est = StrategyCostEstimate {
            strategy: CorpusScanStrategy::BlockMaxWandTopK,
            estimated_latency_us: wand_latency,
            estimated_memory_bytes: wand_mem,
            weighted_cost: self.cost_model.combine_cost(wand_latency, wand_mem),
        };

        let alternatives = vec![lin_est.clone(), bloom_est.clone(), wand_est.clone()];

        let chosen = if corpus_docs < self.cost_model.linear_scan_crossover_docs
            || ordered_terms.is_empty()
        {
            lin_est
        } else if conjunctive {
            if estimated_selectivity <= self.cost_model.bloom_selectivity_threshold
                && bloom_est.weighted_cost <= lin_est.weighted_cost
            {
                bloom_est
            } else if wand_est.weighted_cost < lin_est.weighted_cost {
                wand_est
            } else {
                lin_est
            }
        } else if wand_est.weighted_cost <= bloom_est.weighted_cost
            && wand_est.weighted_cost <= lin_est.weighted_cost
        {
            wand_est
        } else if bloom_est.weighted_cost <= lin_est.weighted_cost {
            bloom_est
        } else {
            lin_est
        };

        QueryPlan {
            raw_query: query.to_string(),
            pushed_terms: ordered_terms,
            residual_predicates,
            top_k: top_k.max(1),
            conjunctive,
            corpus_docs,
            estimated_selectivity,
            strategy: chosen.strategy,
            chosen_cost: chosen,
            alternatives,
            goal: self.cost_model.goal,
        }
    }

    /// Executes `execute` on `CostBasedQueryPlanner`.
    pub fn execute(
        &self,
        index: &mut BlockMaxWandCorpusIndex,
        plan: &QueryPlan,
    ) -> (Vec<CorpusSearchHit>, PlannedQueryStats) {
        let joined = plan.pushed_terms.join(" ");
        let raw_top_k = if plan.residual_predicates.is_empty() {
            plan.top_k
        } else {
            plan.top_k.saturating_mul(4).max(32)
        };
        let (mut hits, metrics) = match plan.strategy {
            CorpusScanStrategy::LinearFullScan => {
                if plan.conjunctive {
                    index.search_conjunctive_bloom256(&joined, raw_top_k)
                } else {
                    index.naive_full_scan_bm25_topk(&joined, raw_top_k)
                }
            }
            CorpusScanStrategy::Bloom256BatchPrefilter => {
                let q_mask = Bloom256::from_tokens(plan.pushed_terms.iter().map(|s| s.as_str()));
                let _ = q_mask.popcount();
                index.search_conjunctive_bloom256(&joined, raw_top_k)
            }
            CorpusScanStrategy::BlockMaxWandTopK => {
                index.search_block_max_wand_topk(&joined, raw_top_k)
            }
        };

        let before_res = hits.len();
        if !plan.residual_predicates.is_empty() {
            hits.retain(|h| {
                let Some(doc) = index.doc_entry(h.doc_id) else {
                    return false;
                };
                plan.residual_predicates.iter().all(|pred| match pred {
                    QueryPredicate::TitlePrefix(pfx) => doc
                        .title
                        .to_ascii_lowercase()
                        .starts_with(&pfx.to_ascii_lowercase()),
                    QueryPredicate::MinTokenCount(min_t) => (doc.token_len as usize) >= *min_t,
                    QueryPredicate::MaxTokenCount(max_t) => (doc.token_len as usize) <= *max_t,
                    QueryPredicate::DocKeyContains(sub) => doc.doc_key.contains(sub.as_str()),
                    QueryPredicate::TermContains(_) | QueryPredicate::And(_) => true,
                })
            });
        }
        let filtered_out = before_res.saturating_sub(hits.len());
        hits.truncate(plan.top_k);
        let stats = PlannedQueryStats {
            strategy_used: Some(plan.strategy),
            docs_scanned: metrics.total_docs,
            bloom_candidates: metrics.bloom_candidates_passed,
            residual_filtered_out: filtered_out,
            hits_returned: hits.len(),
        };
        (hits, stats)
    }
}
