#![forbid(unsafe_code)]

use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_model::PagesDocument;
use std::collections::BTreeMap;

/// Constant `WAND_BLOCK_DOCS` (WAND BLOCK DOCS).
pub const WAND_BLOCK_DOCS: usize = 64;
const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;

/// Represents `Bloom256` (bloom 256) in `bloom_wand`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bloom256 {
    pub words: [u64; 4],
}

impl Bloom256 {
    /// Executes `empty` on `Bloom256`.
    #[inline]
    pub const fn empty() -> Self {
        Self { words: [0; 4] }
    }

    /// Constructs `Bloom256` via `from_tokens`.
    #[inline]
    pub fn from_tokens<'a, I>(tokens: I) -> Self
    where
        I: IntoIterator<Item = &'a str>,
    {
        let mut sig = Self::empty();
        for tok in tokens {
            sig.insert_token(tok);
        }
        sig
    }

    /// Executes `insert_token` on `Bloom256`.
    #[inline]
    pub fn insert_token(&mut self, token: &str) {
        let (h1, h2) = hash_token_pair(token.as_bytes());
        self.insert_hash_pair(h1, h2);
    }

    /// Executes `insert_hash_pair` on `Bloom256`.
    #[inline]
    pub fn insert_hash_pair(&mut self, h1: u64, h2: u64) {
        let step = h2 | 1;
        let mut cur = h1;
        for _ in 0..4 {
            let bit = (cur & 255) as usize;
            self.words[bit >> 6] |= 1u64 << (bit & 63);
            cur = cur.wrapping_add(step);
        }
    }

    /// Executes `union_assign` on `Bloom256`.
    #[inline]
    pub fn union_assign(&mut self, other: &Self) {
        self.words[0] |= other.words[0];
        self.words[1] |= other.words[1];
        self.words[2] |= other.words[2];
        self.words[3] |= other.words[3];
    }

    /// Executes `contains_all_bits` on `Bloom256`.
    #[inline]
    pub fn contains_all_bits(&self, query_mask: &Self) -> bool {
        let m0 = (self.words[0] & query_mask.words[0]) ^ query_mask.words[0];
        let m1 = (self.words[1] & query_mask.words[1]) ^ query_mask.words[1];
        let m2 = (self.words[2] & query_mask.words[2]) ^ query_mask.words[2];
        let m3 = (self.words[3] & query_mask.words[3]) ^ query_mask.words[3];
        (m0 | m1 | m2 | m3) == 0
    }

    /// Evaluate up to 64 Bloom256 filters against `query_mask` into a `u64` candidate bitmask for TZCNT iteration.
    #[inline]
    pub fn filter_batch_mask64(sigs: &[Self], query_mask: &Self) -> u64 {
        let mut mask = 0u64;
        for (i, sig) in sigs.iter().take(64).enumerate() {
            if sig.contains_all_bits(query_mask) {
                mask |= 1u64 << i;
            }
        }
        mask
    }

    /// Executes `intersects_any_bits` on `Bloom256`.
    #[inline]
    pub fn intersects_any_bits(&self, query_mask: &Self) -> bool {
        ((self.words[0] & query_mask.words[0])
            | (self.words[1] & query_mask.words[1])
            | (self.words[2] & query_mask.words[2])
            | (self.words[3] & query_mask.words[3]))
            != 0
    }

    /// Executes `popcount` on `Bloom256`.
    #[inline]
    pub fn popcount(&self) -> u32 {
        self.words[0].count_ones()
            + self.words[1].count_ones()
            + self.words[2].count_ones()
            + self.words[3].count_ones()
    }

    /// Executes `estimated_fill_ratio` on `Bloom256`.
    #[inline]
    pub fn estimated_fill_ratio(&self) -> f64 {
        (self.popcount() as f64) / 256.0
    }
}

/// Computes or performs `hash_token_pair` in `bloom_wand`.
#[inline]
pub fn hash_token_pair(bytes: &[u8]) -> (u64, u64) {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    let mut z = h.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let h2 = z ^ (z >> 31);
    (h, h2)
}

/// Computes or performs `naive_linear_token_contains_all` in `bloom_wand`.
pub fn naive_linear_token_contains_all(doc_tokens: &[String], query_tokens: &[String]) -> bool {
    for qt in query_tokens {
        if !doc_tokens.iter().any(|dt| dt == qt) {
            return false;
        }
    }
    true
}

#[inline]
fn is_cjk_or_hangul(ch: char) -> bool {
    let u = ch as u32;
    (0xAC00..=0xD7A3).contains(&u)
        || (0x3131..=0x318E).contains(&u)
        || (0x1100..=0x11FF).contains(&u)
        || (0x4E00..=0x9FFF).contains(&u)
}

/// Computes or performs `tokenize_multilingual_bm25` in `bloom_wand`.
pub fn tokenize_multilingual_bm25(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur_word = String::new();
    let mut cur_cjk: Vec<char> = Vec::new();

    let flush_runs = |word: &mut String, cjk: &mut Vec<char>, dst: &mut Vec<String>| {
        if !word.is_empty() {
            dst.push(std::mem::take(word));
        }
        if !cjk.is_empty() {
            let full: String = cjk.iter().collect();
            dst.push(full);
            if cjk.len() >= 2 {
                for win in cjk.windows(2) {
                    let mut bg = String::with_capacity(6);
                    bg.push(win[0]);
                    bg.push(win[1]);
                    dst.push(bg);
                }
            }
            cjk.clear();
        }
    };

    for ch in text.chars() {
        if is_cjk_or_hangul(ch) {
            if !cur_word.is_empty() {
                out.push(std::mem::take(&mut cur_word));
            }
            cur_cjk.push(ch);
        } else if ch.is_alphanumeric() {
            if !cur_cjk.is_empty() {
                flush_runs(&mut cur_word, &mut cur_cjk, &mut out);
            }
            for lc in ch.to_lowercase() {
                cur_word.push(lc);
            }
        } else {
            flush_runs(&mut cur_word, &mut cur_cjk, &mut out);
        }
    }
    flush_runs(&mut cur_word, &mut cur_cjk, &mut out);
    out
}

/// Represents `CorpusDocEntry` (corpus doc entry) in `bloom_wand`.
#[derive(Debug, Clone)]
pub struct CorpusDocEntry {
    pub doc_id: u32,
    pub doc_key: String,
    pub title: String,
    pub snippet: String,
    pub token_len: u32,
    pub table_count: usize,
    pub equation_count: usize,
    pub bloom: Bloom256,
}

/// Represents `WandPostingBlock64` (wand posting block 64) in `bloom_wand`.
#[derive(Debug, Clone)]
pub struct WandPostingBlock64 {
    pub max_doc_id: u32,
    pub block_max_score: f64,
    pub doc_ids: Vec<u32>,
    pub term_freqs: Vec<u32>,
}

/// Represents `WandPostingList` (wand posting list) in `bloom_wand`.
#[derive(Debug, Clone)]
pub struct WandPostingList {
    pub term: String,
    pub doc_freq: u32,
    pub idf: f64,
    pub list_max_score: f64,
    pub blocks: Vec<WandPostingBlock64>,
}

/// Represents `CorpusSearchHit` (corpus search hit) in `bloom_wand`.
#[derive(Debug, Clone, PartialEq)]
pub struct CorpusSearchHit {
    pub doc_id: u32,
    pub doc_key: String,
    pub title: String,
    pub score_bm25: f64,
    pub matched_terms: usize,
    pub snippet: String,
}

/// Represents `WandExecutionMetrics` (wand execution metrics) in `bloom_wand`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WandExecutionMetrics {
    pub total_docs: usize,
    pub bloom_candidates_passed: usize,
    pub bloom_docs_pruned: usize,
    pub blocks_inspected: usize,
    pub blocks_skipped_by_upper_bound: usize,
    pub full_bm25_evaluations: usize,
}

/// Represents `BlockMaxWandCorpusIndex` (block max wand corpus index) in `bloom_wand`.
#[derive(Debug, Clone, Default)]
pub struct BlockMaxWandCorpusIndex {
    pub docs: Vec<CorpusDocEntry>,
    raw_postings: BTreeMap<String, Vec<(u32, u32)>>,
    pub lists: BTreeMap<String, WandPostingList>,
    pub total_postings: usize,
    pub avg_doc_len: f64,
    finalized: bool,
}

impl BlockMaxWandCorpusIndex {
    /// Creates a new `BlockMaxWandCorpusIndex` instance.
    pub fn new() -> Self {
        Self::default()
    }

    /// Executes `doc_count` on `BlockMaxWandCorpusIndex`.
    #[inline]
    pub fn doc_count(&self) -> usize {
        self.docs.len()
    }

    /// Executes `doc_entry` on `BlockMaxWandCorpusIndex`.
    #[inline]
    pub fn doc_entry(&self, doc_id: u32) -> Option<&CorpusDocEntry> {
        self.docs.get(doc_id as usize)
    }

    /// Executes `term_doc_freq` on `BlockMaxWandCorpusIndex`.
    pub fn term_doc_freq(&self, term: &str) -> usize {
        if let Some(pl) = self.lists.get(term) {
            return pl.doc_freq as usize;
        }
        self.raw_postings.get(term).map(|v| v.len()).unwrap_or(0)
    }

    /// Executes `index_pages_document` on `BlockMaxWandCorpusIndex`.
    pub fn index_pages_document(
        &mut self,
        doc_key: &str,
        doc: &mut PagesDocument,
        budget: &SecurityBudget,
    ) -> Result<u32, BudgetViolation> {
        let mut combined = String::new();
        let mut title = doc_key.to_string();

        if let Ok(snap) = doc.read_body_snapshot() {
            for line in snap.text.lines() {
                let clean = line.trim();
                if !clean.is_empty() && clean != "\u{FFFC}" {
                    if title == doc_key {
                        title = clean.chars().take(64).collect();
                    }
                    combined.push_str(clean);
                    combined.push('\n');
                }
            }
        }

        let mut table_count = 0usize;
        if let Ok(tables) = doc.tables() {
            table_count = tables.len();
            for tbl in &tables {
                if !tbl.name.is_empty() {
                    combined.push_str(&tbl.name);
                    combined.push(' ');
                }
                for cell in tbl.cells.values() {
                    let txt = cell.value.display_text();
                    if !txt.is_empty() {
                        combined.push_str(&txt);
                        combined.push(' ');
                    }
                }
            }
        }

        if let Ok(charts) = doc.charts() {
            for ch in &charts {
                if !ch.spec.title.is_empty() {
                    combined.push_str(&ch.spec.title);
                    combined.push(' ');
                }
                for cat in &ch.spec.categories {
                    combined.push_str(cat);
                    combined.push(' ');
                }
            }
        }

        let mut equation_count = 0usize;
        if let Ok(eqs) = doc.equations() {
            equation_count = eqs.len();
            for eq in &eqs {
                if !eq.latex_source.is_empty() {
                    combined.push_str(&eq.latex_source);
                    combined.push(' ');
                }
            }
        }

        if let Ok(fns) = doc.footnotes() {
            for f in &fns {
                combined.push_str(&f.text);
                combined.push(' ');
            }
        }

        if let Ok(shapes) = doc.floating_shapes() {
            for sh in &shapes {
                if !sh.text.trim().is_empty() {
                    combined.push_str(sh.text.trim());
                    combined.push(' ');
                }
            }
        }

        self.index_rich_record(
            doc_key,
            &title,
            &combined,
            table_count,
            equation_count,
            budget,
        )
    }

    /// Executes `index_text_document` on `BlockMaxWandCorpusIndex`.
    pub fn index_text_document(
        &mut self,
        doc_key: &str,
        title: &str,
        body: &str,
        budget: &SecurityBudget,
    ) -> Result<u32, BudgetViolation> {
        self.index_rich_record(doc_key, title, body, 0, 0, budget)
    }

    fn index_rich_record(
        &mut self,
        doc_key: &str,
        title: &str,
        body: &str,
        table_count: usize,
        equation_count: usize,
        budget: &SecurityBudget,
    ) -> Result<u32, BudgetViolation> {
        let doc_id = self.docs.len() as u32;
        let mut full_text = String::with_capacity(title.len() + 1 + body.len());
        full_text.push_str(title);
        full_text.push('\n');
        full_text.push_str(body);

        let tokens = tokenize_multilingual_bm25(&full_text);
        let token_len = (tokens.len() as u32).max(1);
        let mut bloom = Bloom256::empty();
        let mut tf_map: BTreeMap<String, u32> = BTreeMap::new();

        for tok in tokens {
            bloom.insert_token(&tok);
            *tf_map.entry(tok).or_insert(0) += 1;
        }

        let next_postings = self.total_postings.saturating_add(tf_map.len());
        budget.check_corpus_posting_entries(next_postings)?;
        self.total_postings = next_postings;

        for (term, tf) in tf_map {
            self.raw_postings
                .entry(term)
                .or_default()
                .push((doc_id, tf));
        }

        let snippet: String = body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or(title)
            .chars()
            .take(120)
            .collect();

        self.docs.push(CorpusDocEntry {
            doc_id,
            doc_key: doc_key.to_string(),
            title: title.to_string(),
            snippet,
            token_len,
            table_count,
            equation_count,
            bloom,
        });
        self.finalized = false;
        Ok(doc_id)
    }

    /// Executes `finalize_blocks` on `BlockMaxWandCorpusIndex`.
    pub fn finalize_blocks(&mut self) {
        if self.finalized {
            return;
        }
        let n_docs = self.docs.len();
        if n_docs == 0 {
            self.avg_doc_len = 1.0;
            self.lists.clear();
            self.finalized = true;
            return;
        }
        let sum_len: u64 = self.docs.iter().map(|d| d.token_len as u64).sum();
        self.avg_doc_len = ((sum_len as f64) / (n_docs as f64)).max(1.0);
        let avg_dl = self.avg_doc_len;
        let n_f64 = n_docs as f64;

        let mut built_lists = BTreeMap::new();
        for (term, postings) in &self.raw_postings {
            let df = postings.len() as u32;
            let df_f64 = df as f64;
            let idf = (1.0 + (n_f64 - df_f64 + 0.5) / (df_f64 + 0.5)).ln();

            let mut list_max = 0.0f64;
            let mut blocks = Vec::with_capacity(postings.len().div_ceil(WAND_BLOCK_DOCS));

            for chunk in postings.chunks(WAND_BLOCK_DOCS) {
                let mut b_max = 0.0f64;
                let mut doc_ids = Vec::with_capacity(chunk.len());
                let mut term_freqs = Vec::with_capacity(chunk.len());
                for &(did, tf) in chunk {
                    let dl = self.docs[did as usize].token_len as f64;
                    let s = bm25_term_score(idf, tf, dl, avg_dl);
                    if s > b_max {
                        b_max = s;
                    }
                    doc_ids.push(did);
                    term_freqs.push(tf);
                }
                if b_max > list_max {
                    list_max = b_max;
                }
                let max_doc_id = *doc_ids.last().unwrap_or(&0);
                blocks.push(WandPostingBlock64 {
                    max_doc_id,
                    block_max_score: b_max,
                    doc_ids,
                    term_freqs,
                });
            }

            built_lists.insert(
                term.clone(),
                WandPostingList {
                    term: term.clone(),
                    doc_freq: df,
                    idf,
                    list_max_score: list_max,
                    blocks,
                },
            );
        }

        self.lists = built_lists;
        self.finalized = true;
    }

    /// Executes `unique_term_count` on `BlockMaxWandCorpusIndex`.
    pub fn unique_term_count(&self) -> usize {
        self.raw_postings.len()
    }

    /// Executes `search_conjunctive_bloom256` on `BlockMaxWandCorpusIndex`.
    pub fn search_conjunctive_bloom256(
        &mut self,
        query: &str,
        top_k: usize,
    ) -> (Vec<CorpusSearchHit>, WandExecutionMetrics) {
        self.finalize_blocks();
        let q_terms = unique_query_terms(query);
        let mut metrics = WandExecutionMetrics {
            total_docs: self.docs.len(),
            ..WandExecutionMetrics::default()
        };
        if q_terms.is_empty() || top_k == 0 || self.docs.is_empty() {
            return (Vec::new(), metrics);
        }

        let q_mask = Bloom256::from_tokens(q_terms.iter().map(|s| s.as_str()));
        let mut scored: Vec<(u32, f64, usize)> = Vec::new();

        for doc in &self.docs {
            if !doc.bloom.contains_all_bits(&q_mask) {
                metrics.bloom_docs_pruned += 1;
                continue;
            }
            metrics.bloom_candidates_passed += 1;
            metrics.full_bm25_evaluations += 1;

            let mut total_score = 0.0f64;
            let mut matched = 0usize;
            for qt in &q_terms {
                if let Some(list) = self.lists.get(qt) {
                    if let Some(tf) = lookup_tf_in_blocks(&list.blocks, doc.doc_id) {
                        matched += 1;
                        total_score +=
                            bm25_term_score(list.idf, tf, doc.token_len as f64, self.avg_doc_len);
                    }
                }
            }
            if matched == q_terms.len() {
                scored.push((doc.doc_id, total_score, matched));
            }
        }

        sort_and_materialize_hits(&self.docs, scored, top_k, metrics)
    }

    /// Executes `naive_full_scan_bm25_topk` on `BlockMaxWandCorpusIndex`.
    pub fn naive_full_scan_bm25_topk(
        &mut self,
        query: &str,
        top_k: usize,
    ) -> (Vec<CorpusSearchHit>, WandExecutionMetrics) {
        self.finalize_blocks();
        let q_terms = unique_query_terms(query);
        let mut metrics = WandExecutionMetrics {
            total_docs: self.docs.len(),
            ..WandExecutionMetrics::default()
        };
        if q_terms.is_empty() || top_k == 0 || self.docs.is_empty() {
            return (Vec::new(), metrics);
        }

        let n_docs = self.docs.len();
        let mut doc_scores = vec![0.0f64; n_docs];
        let mut doc_matches = vec![0usize; n_docs];

        for qt in &q_terms {
            if let Some(list) = self.lists.get(qt) {
                for blk in &list.blocks {
                    metrics.blocks_inspected += 1;
                    for (&did, &tf) in blk.doc_ids.iter().zip(blk.term_freqs.iter()) {
                        let idx = did as usize;
                        doc_scores[idx] += bm25_term_score(
                            list.idf,
                            tf,
                            self.docs[idx].token_len as f64,
                            self.avg_doc_len,
                        );
                        doc_matches[idx] += 1;
                    }
                }
            }
        }

        let mut scored = Vec::new();
        for did in 0..n_docs {
            metrics.full_bm25_evaluations += 1;
            if doc_matches[did] > 0 {
                scored.push((did as u32, doc_scores[did], doc_matches[did]));
            }
        }

        sort_and_materialize_hits(&self.docs, scored, top_k, metrics)
    }

    /// Executes `search_block_max_wand_topk` on `BlockMaxWandCorpusIndex`.
    pub fn search_block_max_wand_topk(
        &mut self,
        query: &str,
        top_k: usize,
    ) -> (Vec<CorpusSearchHit>, WandExecutionMetrics) {
        self.finalize_blocks();
        let q_terms = unique_query_terms(query);
        let mut metrics = WandExecutionMetrics {
            total_docs: self.docs.len(),
            ..WandExecutionMetrics::default()
        };
        if q_terms.is_empty() || top_k == 0 || self.docs.is_empty() {
            return (Vec::new(), metrics);
        }

        let mut cursors: Vec<WandCursor<'_>> = Vec::new();
        let mut disjunctive_bloom = Bloom256::empty();
        for qt in &q_terms {
            disjunctive_bloom.insert_token(qt);
            if let Some(list) = self.lists.get(qt) {
                if !list.blocks.is_empty() {
                    cursors.push(WandCursor::new(list));
                }
            }
        }
        if cursors.is_empty() {
            return (Vec::new(), metrics);
        }

        let mut topk_buf: Vec<(u32, f64, usize)> = Vec::with_capacity(top_k + 1);
        let mut theta = 0.0f64;

        loop {
            cursors.sort_by_key(|c| c.current_doc_id());
            while let Some(last) = cursors.last() {
                if last.is_exhausted() {
                    cursors.pop();
                } else {
                    break;
                }
            }
            if cursors.is_empty() {
                break;
            }

            let mut upper_acc = 0.0f64;
            let mut pivot_idx = None;
            for (idx, cur) in cursors.iter().enumerate() {
                upper_acc += cur.list.list_max_score;
                if upper_acc > theta + 1.0e-12 {
                    pivot_idx = Some(idx);
                    break;
                }
            }
            let Some(p_idx) = pivot_idx else {
                break;
            };

            let pivot_doc = cursors[p_idx].current_doc_id();
            if pivot_doc == u32::MAX {
                break;
            }

            let mut block_upper = 0.0f64;
            for cur in &mut cursors[..=p_idx] {
                cur.shallow_advance_block_to(pivot_doc, &mut metrics);
                block_upper += cur.current_block_max_score();
            }

            if block_upper <= theta + 1.0e-12 {
                let mut next_doc = u32::MAX;
                for cur in &cursors[..=p_idx] {
                    let blk_next = cur.current_block_max_doc().saturating_add(1);
                    if blk_next < next_doc {
                        next_doc = blk_next;
                    }
                }
                let target = next_doc.max(pivot_doc.saturating_add(1));
                metrics.blocks_skipped_by_upper_bound += 1;
                cursors[0].advance_to_doc(target, &mut metrics);
                continue;
            }

            if cursors[0].current_doc_id() == pivot_doc {
                let doc_entry = &self.docs[pivot_doc as usize];
                if !doc_entry.bloom.intersects_any_bits(&disjunctive_bloom) {
                    metrics.bloom_docs_pruned += 1;
                } else {
                    metrics.bloom_candidates_passed += 1;
                    metrics.full_bm25_evaluations += 1;
                    let mut score = 0.0f64;
                    let mut matched = 0usize;
                    let dl = doc_entry.token_len as f64;
                    for cur in &mut cursors {
                        if cur.current_doc_id() == pivot_doc {
                            let tf = cur.current_tf();
                            score += bm25_term_score(cur.list.idf, tf, dl, self.avg_doc_len);
                            matched += 1;
                            cur.step_next(&mut metrics);
                        } else {
                            break;
                        }
                    }
                    insert_topk_candidate(&mut topk_buf, top_k, (pivot_doc, score, matched));
                    if topk_buf.len() >= top_k {
                        theta = topk_buf.last().map(|x| x.1).unwrap_or(0.0);
                    }
                    continue;
                }
                for cur in &mut cursors {
                    if cur.current_doc_id() == pivot_doc {
                        cur.step_next(&mut metrics);
                    } else {
                        break;
                    }
                }
            } else {
                cursors[0].advance_to_doc(pivot_doc, &mut metrics);
            }
        }

        sort_and_materialize_hits(&self.docs, topk_buf, top_k, metrics)
    }
}

struct WandCursor<'a> {
    list: &'a WandPostingList,
    block_idx: usize,
    in_block_idx: usize,
    shallow_block_idx: usize,
}

impl<'a> WandCursor<'a> {
    fn new(list: &'a WandPostingList) -> Self {
        Self {
            list,
            block_idx: 0,
            in_block_idx: 0,
            shallow_block_idx: 0,
        }
    }

    #[inline]
    fn is_exhausted(&self) -> bool {
        self.block_idx >= self.list.blocks.len()
    }

    #[inline]
    fn current_doc_id(&self) -> u32 {
        if self.block_idx >= self.list.blocks.len() {
            u32::MAX
        } else {
            self.list.blocks[self.block_idx].doc_ids[self.in_block_idx]
        }
    }

    #[inline]
    fn current_tf(&self) -> u32 {
        self.list.blocks[self.block_idx].term_freqs[self.in_block_idx]
    }

    #[inline]
    fn shallow_advance_block_to(&mut self, target_doc: u32, metrics: &mut WandExecutionMetrics) {
        if self.shallow_block_idx < self.block_idx {
            self.shallow_block_idx = self.block_idx;
        }
        while self.shallow_block_idx + 1 < self.list.blocks.len()
            && self.list.blocks[self.shallow_block_idx].max_doc_id < target_doc
        {
            self.shallow_block_idx += 1;
            metrics.blocks_inspected += 1;
        }
    }

    #[inline]
    fn current_block_max_score(&self) -> f64 {
        if self.shallow_block_idx < self.list.blocks.len() {
            self.list.blocks[self.shallow_block_idx].block_max_score
        } else {
            0.0
        }
    }

    #[inline]
    fn current_block_max_doc(&self) -> u32 {
        if self.shallow_block_idx < self.list.blocks.len() {
            self.list.blocks[self.shallow_block_idx].max_doc_id
        } else {
            u32::MAX
        }
    }

    #[inline]
    fn step_next(&mut self, metrics: &mut WandExecutionMetrics) {
        if self.block_idx >= self.list.blocks.len() {
            return;
        }
        self.in_block_idx += 1;
        if self.in_block_idx >= self.list.blocks[self.block_idx].doc_ids.len() {
            self.block_idx += 1;
            self.in_block_idx = 0;
            if self.block_idx < self.list.blocks.len() {
                metrics.blocks_inspected += 1;
            }
        }
        if self.shallow_block_idx < self.block_idx {
            self.shallow_block_idx = self.block_idx;
        }
    }

    fn advance_to_doc(&mut self, target_doc: u32, metrics: &mut WandExecutionMetrics) {
        while self.block_idx < self.list.blocks.len()
            && self.list.blocks[self.block_idx].max_doc_id < target_doc
        {
            self.block_idx += 1;
            self.in_block_idx = 0;
            metrics.blocks_skipped_by_upper_bound += 1;
        }
        if self.block_idx >= self.list.blocks.len() {
            self.shallow_block_idx = self.block_idx;
            return;
        }
        metrics.blocks_inspected += 1;
        let ids = &self.list.blocks[self.block_idx].doc_ids;
        let rel = ids[self.in_block_idx..].partition_point(|&d| d < target_doc);
        self.in_block_idx += rel;
        if self.in_block_idx >= ids.len() {
            self.block_idx += 1;
            self.in_block_idx = 0;
        }
        self.shallow_block_idx = self.block_idx;
    }
}

#[inline]
fn bm25_term_score(idf: f64, tf: u32, doc_len: f64, avg_dl: f64) -> f64 {
    let tf_f = tf as f64;
    let norm = tf_f * (BM25_K1 + 1.0)
        / (tf_f + BM25_K1 * (1.0 - BM25_B + BM25_B * (doc_len / avg_dl.max(1.0))));
    idf * norm
}

fn unique_query_terms(query: &str) -> Vec<String> {
    let raw = tokenize_multilingual_bm25(query);
    let mut uniq = Vec::with_capacity(raw.len());
    for t in raw {
        if !uniq.contains(&t) {
            uniq.push(t);
        }
    }
    uniq
}

fn lookup_tf_in_blocks(blocks: &[WandPostingBlock64], doc_id: u32) -> Option<u32> {
    let b_idx = blocks.partition_point(|b| b.max_doc_id < doc_id);
    let blk = blocks.get(b_idx)?;
    let pos = blk.doc_ids.binary_search(&doc_id).ok()?;
    Some(blk.term_freqs[pos])
}

fn cmp_candidates(a: &(u32, f64, usize), b: &(u32, f64, usize)) -> std::cmp::Ordering {
    b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0))
}

fn insert_topk_candidate(buf: &mut Vec<(u32, f64, usize)>, top_k: usize, cand: (u32, f64, usize)) {
    if buf.len() < top_k {
        buf.push(cand);
        buf.sort_by(cmp_candidates);
    } else if let Some(worst) = buf.last() {
        if cmp_candidates(&cand, worst) == std::cmp::Ordering::Less {
            buf.pop();
            buf.push(cand);
            buf.sort_by(cmp_candidates);
        }
    }
}

fn sort_and_materialize_hits(
    docs: &[CorpusDocEntry],
    mut scored: Vec<(u32, f64, usize)>,
    top_k: usize,
    metrics: WandExecutionMetrics,
) -> (Vec<CorpusSearchHit>, WandExecutionMetrics) {
    scored.sort_by(cmp_candidates);
    scored.truncate(top_k);
    let hits = scored
        .into_iter()
        .map(|(did, score, matched)| {
            let d = &docs[did as usize];
            CorpusSearchHit {
                doc_id: did,
                doc_key: d.doc_key.clone(),
                title: d.title.clone(),
                score_bm25: score,
                matched_terms: matched,
                snippet: d.snippet.clone(),
            }
        })
        .collect();
    (hits, metrics)
}
