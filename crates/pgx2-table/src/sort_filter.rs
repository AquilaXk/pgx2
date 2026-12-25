#![forbid(unsafe_code)]

use pgx2_calc::{CalcValue, CriteriaPredicate, SECONDS_PER_DAY};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Represents `RowVisibilityBitset` (row visibility bitset) in `sort_filter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowVisibilityBitset {
    rows: u32,
    words: Vec<u64>,
}

impl RowVisibilityBitset {
    /// Executes `new_all_visible` on `RowVisibilityBitset`.
    pub fn new_all_visible(rows: u32) -> Self {
        let word_count = (rows as usize).div_ceil(64);
        let mut words = vec![u64::MAX; word_count];
        let rem = (rows as usize) & 63;
        if rem != 0 {
            if let Some(last) = words.last_mut() {
                *last = (1u64 << rem) - 1;
            }
        }
        Self { rows, words }
    }

    /// Executes `rows` on `RowVisibilityBitset`.
    #[inline]
    pub fn rows(&self) -> u32 {
        self.rows
    }

    /// Updates `RowVisibilityBitset` via `set_visible`.
    #[inline]
    pub fn set_visible(&mut self, row: u32, visible: bool) {
        if row >= self.rows {
            return;
        }
        let w = (row as usize) >> 6;
        let b = (row as usize) & 63;
        if visible {
            self.words[w] |= 1u64 << b;
        } else {
            self.words[w] &= !(1u64 << b);
        }
    }

    /// Returns whether `RowVisibilityBitset` satisfies `is_visible`.
    #[inline]
    pub fn is_visible(&self, row: u32) -> bool {
        if row >= self.rows {
            return false;
        }
        let w = (row as usize) >> 6;
        let b = (row as usize) & 63;
        (self.words[w] & (1u64 << b)) != 0
    }

    /// Executes `visible_count` on `RowVisibilityBitset`.
    pub fn visible_count(&self) -> u32 {
        self.words.iter().map(|w| w.count_ones()).sum()
    }

    /// Executes `hidden_count` on `RowVisibilityBitset`.
    pub fn hidden_count(&self) -> u32 {
        self.rows.saturating_sub(self.visible_count())
    }

    /// Executes `collect_visible_in_range` on `RowVisibilityBitset`.
    pub fn collect_visible_in_range(&self, start_row: u32, end_row_excl: u32) -> Vec<u32> {
        let end = end_row_excl.min(self.rows);
        if start_row >= end {
            return Vec::new();
        }
        let mut out = Vec::with_capacity((end - start_row) as usize);
        let start_w = (start_row as usize) >> 6;
        let end_w = ((end as usize) - 1) >> 6;

        for wi in start_w..=end_w {
            let mut w = self.words[wi];
            if wi == start_w {
                let low_bit = (start_row as usize) & 63;
                w &= !((1u64 << low_bit) - 1);
            }
            if wi == end_w {
                let high_rem = (end as usize) & 63;
                if high_rem != 0 {
                    w &= (1u64 << high_rem) - 1;
                }
            }
            while w != 0 {
                let tz = w.trailing_zeros();
                out.push(((wi as u32) << 6) + tz);
                w &= w - 1;
            }
        }
        out
    }

    /// Executes `words_slice` on `RowVisibilityBitset`.
    pub fn words_slice(&self) -> &[u64] {
        &self.words
    }
}

/// Enumerates `FilterCombineMode` variants for `sort_filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterCombineMode {
    #[default]
    AllAnd,
    AnyOr,
}

/// Represents `TableFilterClause` (table filter clause) in `sort_filter`.
#[derive(Debug, Clone, PartialEq)]
pub struct TableFilterClause {
    pub col: u32,
    pub criteria: CalcValue,
}

/// Represents `TableFilterSpec` (table filter spec) in `sort_filter`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableFilterSpec {
    pub mode: FilterCombineMode,
    pub clauses: Vec<TableFilterClause>,
}

impl TableFilterSpec {
    /// Executes `evaluate_visibility` on `TableFilterSpec`.
    pub fn evaluate_visibility<F>(
        &self,
        total_rows: u32,
        header_rows: u32,
        footer_rows: u32,
        mut cell_getter: F,
    ) -> RowVisibilityBitset
    where
        F: FnMut(u32, u32) -> CalcValue,
    {
        let mut vis = RowVisibilityBitset::new_all_visible(total_rows);
        if self.clauses.is_empty() {
            return vis;
        }
        let compiled: Vec<(u32, CriteriaPredicate)> = self
            .clauses
            .iter()
            .map(|c| (c.col, CriteriaPredicate::compile(&c.criteria)))
            .collect();

        let body_start = header_rows.min(total_rows);
        let body_end = total_rows.saturating_sub(footer_rows).max(body_start);

        for r in body_start..body_end {
            let keep = match self.mode {
                FilterCombineMode::AllAnd => compiled
                    .iter()
                    .all(|(col, pred)| pred.matches(&cell_getter(r, *col))),
                FilterCombineMode::AnyOr => compiled
                    .iter()
                    .any(|(col, pred)| pred.matches(&cell_getter(r, *col))),
            };
            if !keep {
                vis.set_visible(r, false);
            }
        }
        vis
    }
}

/// Represents `SortColumnKey` (sort column key) in `sort_filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortColumnKey {
    pub col: u32,
    pub ascending: bool,
}

impl SortColumnKey {
    /// Executes `asc` on `SortColumnKey`.
    pub const fn asc(col: u32) -> Self {
        Self {
            col,
            ascending: true,
        }
    }

    /// Executes `desc` on `SortColumnKey`.
    pub const fn desc(col: u32) -> Self {
        Self {
            col,
            ascending: false,
        }
    }
}

/// Computes or performs `compute_body_row_sort_permutation` in `sort_filter`.
pub fn compute_body_row_sort_permutation<F>(
    total_rows: u32,
    header_rows: u32,
    footer_rows: u32,
    keys: &[SortColumnKey],
    mut cell_getter: F,
) -> Vec<u32>
where
    F: FnMut(u32, u32) -> CalcValue,
{
    let mut full_order: Vec<u32> = (0..total_rows).collect();
    if keys.is_empty() {
        return full_order;
    }
    let body_start = header_rows.min(total_rows) as usize;
    let body_end = total_rows.saturating_sub(footer_rows).max(header_rows) as usize;
    if body_start + 1 >= body_end {
        return full_order;
    }

    let body_len = body_end - body_start;
    let mut key_cache: Vec<Vec<CalcValue>> = Vec::with_capacity(body_len);
    for r in (body_start as u32)..(body_end as u32) {
        let mut row_keys = Vec::with_capacity(keys.len());
        for k in keys {
            row_keys.push(cell_getter(r, k.col).scalar());
        }
        key_cache.push(row_keys);
    }

    let mut rel_indices: Vec<usize> = (0..body_len).collect();
    rel_indices.sort_by(|&ia, &ib| {
        for (ki, key_spec) in keys.iter().enumerate() {
            let va = &key_cache[ia][ki];
            let vb = &key_cache[ib][ki];
            let a_empty = is_blank_for_sort(va);
            let b_empty = is_blank_for_sort(vb);
            if a_empty && b_empty {
                continue;
            }
            if a_empty {
                return Ordering::Greater;
            }
            if b_empty {
                return Ordering::Less;
            }
            let ord = va.spreadsheet_cmp(vb).unwrap_or(Ordering::Equal);
            if ord != Ordering::Equal {
                return if key_spec.ascending {
                    ord
                } else {
                    ord.reverse()
                };
            }
        }
        ia.cmp(&ib)
    });

    for (pos, rel) in rel_indices.into_iter().enumerate() {
        full_order[body_start + pos] = (body_start + rel) as u32;
    }
    full_order
}

#[inline]
fn is_blank_for_sort(v: &CalcValue) -> bool {
    matches!(v, CalcValue::Empty) || matches!(v, CalcValue::Text(s) if s.is_empty())
}

/// Enumerates `CategorySummaryOp` variants for `sort_filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategorySummaryOp {
    Sum,
    Average,
    Count,
    Min,
    Max,
}

/// Represents `CategoryBucketSummary` (category bucket summary) in `sort_filter`.
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryBucketSummary {
    pub category_label: String,
    pub member_rows: Vec<u32>,
    pub column_aggregates: BTreeMap<u32, CalcValue>,
}

/// Computes or performs `build_category_subtotals` in `sort_filter`.
pub fn build_category_subtotals<F>(
    visible_body_rows: &[u32],
    category_col: u32,
    summary_cols: &[(u32, CategorySummaryOp)],
    mut cell_getter: F,
) -> Vec<CategoryBucketSummary>
where
    F: FnMut(u32, u32) -> CalcValue,
{
    let mut bucket_order: Vec<String> = Vec::new();
    let mut buckets: BTreeMap<String, Vec<u32>> = BTreeMap::new();

    for &r in visible_body_rows {
        let cat_val = cell_getter(r, category_col);
        let label = {
            let txt = cat_val.display_text();
            if txt.trim().is_empty() {
                "(Uncategorized)".to_string()
            } else {
                txt
            }
        };
        if !buckets.contains_key(&label) {
            bucket_order.push(label.clone());
        }
        buckets.entry(label).or_default().push(r);
    }

    let mut out = Vec::with_capacity(bucket_order.len());
    for label in bucket_order {
        let rows = buckets.remove(&label).unwrap_or_default();
        let mut aggs = BTreeMap::new();
        for &(col, op) in summary_cols {
            let mut nums = Vec::new();
            let mut non_empty_cnt = 0usize;
            for &r in &rows {
                let cv = cell_getter(r, col).scalar();
                if !matches!(cv, CalcValue::Empty) {
                    non_empty_cnt += 1;
                }
                match cv {
                    CalcValue::Number(n) | CalcValue::DateSerial(n) if n.is_finite() => {
                        nums.push(n);
                    }
                    CalcValue::DurationSec(s) if s.is_finite() => {
                        nums.push(s / SECONDS_PER_DAY);
                    }
                    _ => {}
                }
            }
            let agg_val = match op {
                CategorySummaryOp::Count => CalcValue::Number(non_empty_cnt as f64),
                CategorySummaryOp::Sum => CalcValue::number(nums.into_iter().sum()),
                CategorySummaryOp::Average => {
                    if nums.is_empty() {
                        CalcValue::Number(0.0)
                    } else {
                        let s: f64 = nums.iter().sum();
                        CalcValue::number(s / (nums.len() as f64))
                    }
                }
                CategorySummaryOp::Min => {
                    if nums.is_empty() {
                        CalcValue::Number(0.0)
                    } else {
                        CalcValue::number(nums.into_iter().fold(f64::INFINITY, f64::min))
                    }
                }
                CategorySummaryOp::Max => {
                    if nums.is_empty() {
                        CalcValue::Number(0.0)
                    } else {
                        CalcValue::number(nums.into_iter().fold(f64::NEG_INFINITY, f64::max))
                    }
                }
            };
            aggs.insert(col, agg_val);
        }
        out.push(CategoryBucketSummary {
            category_label: label,
            member_rows: rows,
            column_aggregates: aggs,
        });
    }
    out
}
