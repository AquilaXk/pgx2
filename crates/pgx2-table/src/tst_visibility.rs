#![forbid(unsafe_code)]

//! Native `6204` (`TST.HiddenStateFormulaOwnerArchive`) hidden row/column bitset decoder and
//! `6220` (`TST.TableFilterSetArchive`) filter visibility decoder and evaluator.

use crate::sort_filter::{FilterCombineMode, RowVisibilityBitset};
use crate::tst_formula::TableUidMap;
use crate::tst_wire_common::{decode_wire_msg_bounded, NativeTableWireError, Uuid128};
use pgx2_calc::CalcValue;
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::RawMessage;

/// Native `TST.HiddenStateFormulaOwnerArchive` message identifier.
pub const MSG_TST_HIDDEN_STATE_FORMULA_OWNER: u32 = 6204;
/// Native `TST.TableFilterSetArchive` message identifier.
pub const MSG_TST_TABLE_FILTER_SET: u32 = 6220;

const MAX_FILTER_RULES: usize = 512;

/// Decoded hidden-state bitsets for rows and columns (`6204`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedHiddenStates {
    /// Visible row bitset (`1` = visible, `0` = hidden by user or filter).
    pub row_visibility: RowVisibilityBitset,
    /// Visible column bitset (`1` = visible, `0` = hidden).
    pub col_visibility: RowVisibilityBitset,
    /// Zero-based indices of rows hidden manually by user action.
    pub user_hidden_rows: Vec<u32>,
    /// Zero-based indices of rows hidden by active filters or summary collapse.
    pub filter_hidden_rows: Vec<u32>,
    /// Zero-based indices of columns hidden manually.
    pub user_hidden_cols: Vec<u32>,
}

/// Decodes a native `TST.HiddenStatesOwnerArchive` (or nested `TST.HiddenStatesArchive`) wire
/// payload into row and column visibility bitsets bounded by `SecurityBudget`.
pub fn decode_hidden_states_owner_archive(
    bytes: &[u8],
    total_rows: u32,
    total_cols: u32,
    uid_map: Option<&TableUidMap>,
    budget: &SecurityBudget,
) -> Result<DecodedHiddenStates, NativeTableWireError> {
    budget.validate()?;
    budget.check_table_cells(total_rows.max(1), total_cols.max(1))?;
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let max_entries = budget.max_table_cells();

    let mut row_visibility = RowVisibilityBitset::new_all_visible(total_rows);
    let mut col_visibility = RowVisibilityBitset::new_all_visible(total_cols);
    let mut user_hidden_rows = Vec::new();
    let mut filter_hidden_rows = Vec::new();
    let mut user_hidden_cols = Vec::new();
    let mut processed = 0usize;

    let mut apply_dimension = |dim_bytes: &[u8],
                               is_col: bool|
     -> Result<(), NativeTableWireError> {
        let dim = decode_wire_msg_bounded(dim_bytes, budget)?;
        let mut mark = |idx: u32, flags: u64| -> Result<(), NativeTableWireError> {
            processed = processed.saturating_add(1);
            if processed > max_entries {
                return Err(NativeTableWireError::Budget(
                    BudgetViolation::TableCellBudgetExceeded {
                        rows: total_rows,
                        cols: total_cols,
                        limit: max_entries,
                    },
                ));
            }
            if flags == 0 {
                return Ok(());
            }
            if is_col {
                if idx < total_cols {
                    col_visibility.set_visible(idx, false);
                    user_hidden_cols.push(idx);
                }
            } else if idx < total_rows {
                row_visibility.set_visible(idx, false);
                if (flags & 0x02) != 0 {
                    filter_hidden_rows.push(idx);
                } else {
                    user_hidden_rows.push(idx);
                }
            }
            Ok(())
        };

        let extent_entries = dim.get_all_bytes(1);
        let parallel_flags = dim.decode_packed_varints(2).unwrap_or_default();
        if !extent_entries.is_empty() {
            if extent_entries.len() > max_entries {
                return Err(NativeTableWireError::Budget(
                    BudgetViolation::TableCellBudgetExceeded {
                        rows: total_rows,
                        cols: total_cols,
                        limit: max_entries,
                    },
                ));
            }
            for (ei, eb) in extent_entries.into_iter().enumerate() {
                let em = RawMessage::decode(eb)?;
                if let Some(uid_b) = em.get_bytes(1) {
                    if let Ok(uid) = Uuid128::decode_tsp_uuid(uid_b) {
                        let flags = em
                            .get_varint(2)
                            .or_else(|| em.get_varint(3))
                            .or_else(|| parallel_flags.get(ei).copied())
                            .unwrap_or(1);
                        if let Some(map) = uid_map {
                            let resolved = if is_col {
                                map.resolve_col(uid)
                            } else {
                                map.resolve_row(uid)
                            };
                            if let Some(idx) = resolved {
                                mark(idx, flags)?;
                            }
                        }
                        continue;
                    }
                }
                if let (Some(u_hi), Some(u_lo)) = (em.get_varint(1), em.get_varint(2)) {
                    if em.get_varint(3).is_none() && uid_map.is_some() {
                        let uid = Uuid128::new(u_hi, u_lo);
                        let flags = parallel_flags.get(ei).copied().unwrap_or(1);
                        if let Some(map) = uid_map {
                            let resolved = if is_col {
                                map.resolve_col(uid)
                            } else {
                                map.resolve_row(uid)
                            };
                            if let Some(idx) = resolved {
                                mark(idx, flags)?;
                                continue;
                            }
                        }
                    }
                }
                if let Some(raw_idx) = em.get_varint(1) {
                    let idx = u32::try_from(raw_idx).map_err(|_| {
                        NativeTableWireError::MalformedPayload("HiddenStateExtent.index_overflow")
                    })?;
                    let flags = em.get_varint(2).or_else(|| em.get_varint(3)).unwrap_or(1);
                    mark(idx, flags)?;
                }
            }
        } else {
            for r in dim.decode_packed_varints(2)? {
                let idx = u32::try_from(r).map_err(|_| {
                    NativeTableWireError::MalformedPayload("HiddenStateExtent.index_overflow")
                })?;
                mark(idx, 1)?;
            }
            for r in dim.decode_packed_varints(3)? {
                let idx = u32::try_from(r).map_err(|_| {
                    NativeTableWireError::MalformedPayload("HiddenStateExtent.index_overflow")
                })?;
                mark(idx, 2)?;
            }
        }
        Ok(())
    };

    let state_blobs = msg.get_all_bytes(2);
    if !state_blobs.is_empty() {
        if state_blobs.len() > max_entries {
            return Err(NativeTableWireError::Budget(
                BudgetViolation::TableCellBudgetExceeded {
                    rows: total_rows,
                    cols: total_cols,
                    limit: max_entries,
                },
            ));
        }
        let mut decoded_any_state = false;
        for sb in &state_blobs {
            if let Ok(sm) = RawMessage::decode(sb) {
                let col_dim = sm.get_bytes(2);
                let row_dim = sm.get_bytes(3);
                if col_dim.is_some() || row_dim.is_some() {
                    decoded_any_state = true;
                    if let Some(cd) = col_dim {
                        apply_dimension(cd, true)?;
                    }
                    if let Some(rd) = row_dim {
                        apply_dimension(rd, false)?;
                    }
                }
            }
        }
        if !decoded_any_state {
            if let Some(cd) = msg.get_bytes(2) {
                apply_dimension(cd, true)?;
            }
            if let Some(rd) = msg.get_bytes(3) {
                apply_dimension(rd, false)?;
            }
        }
    } else if let Some(rd) = msg.get_bytes(3) {
        apply_dimension(rd, false)?;
    }

    user_hidden_rows.sort_unstable();
    user_hidden_rows.dedup();
    filter_hidden_rows.sort_unstable();
    filter_hidden_rows.dedup();
    user_hidden_cols.sort_unstable();
    user_hidden_cols.dedup();

    Ok(DecodedHiddenStates {
        row_visibility,
        col_visibility,
        user_hidden_rows,
        filter_hidden_rows,
        user_hidden_cols,
    })
}

fn looks_like_hidden_states_owner_archive(msg: &RawMessage) -> bool {
    msg.get_bytes(1).is_some()
        && msg.get_bytes(5).is_none()
        && msg.get_bytes(6).is_none()
        && msg.get_all_bytes(7).is_empty()
}

/// Decodes `6204` (`TST.HiddenStateFormulaOwnerArchive` / hidden-state wire payload) into row
/// and column visibility bitsets bounded by `SecurityBudget`.
pub fn decode_hidden_state_6204(
    bytes: &[u8],
    total_rows: u32,
    total_cols: u32,
    uid_map: Option<&TableUidMap>,
    budget: &SecurityBudget,
) -> Result<DecodedHiddenStates, NativeTableWireError> {
    budget.validate()?;
    budget.check_table_cells(total_rows, total_cols)?;
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    if looks_like_hidden_states_owner_archive(&msg) {
        return decode_hidden_states_owner_archive(bytes, total_rows, total_cols, uid_map, budget);
    }
    let max_entries = budget.max_table_cells();

    let mut row_visibility = RowVisibilityBitset::new_all_visible(total_rows);
    let mut col_visibility = RowVisibilityBitset::new_all_visible(total_cols);
    let mut user_hidden_rows = Vec::new();
    let mut filter_hidden_rows = Vec::new();
    let mut user_hidden_cols = Vec::new();

    for r in msg.decode_packed_varints(2)? {
        if user_hidden_rows.len() >= max_entries {
            return Err(NativeTableWireError::Budget(
                BudgetViolation::TableCellBudgetExceeded {
                    rows: total_rows,
                    cols: total_cols,
                    limit: max_entries,
                },
            ));
        }
        let row_idx = r as u32;
        if row_idx < total_rows && row_visibility.is_visible(row_idx) {
            row_visibility.set_visible(row_idx, false);
            user_hidden_rows.push(row_idx);
        }
    }

    for r in msg.decode_packed_varints(3)? {
        if filter_hidden_rows.len() >= max_entries {
            return Err(NativeTableWireError::Budget(
                BudgetViolation::TableCellBudgetExceeded {
                    rows: total_rows,
                    cols: total_cols,
                    limit: max_entries,
                },
            ));
        }
        let row_idx = r as u32;
        if row_idx < total_rows {
            row_visibility.set_visible(row_idx, false);
            filter_hidden_rows.push(row_idx);
        }
    }

    for c in msg.decode_packed_varints(4)? {
        if user_hidden_cols.len() >= max_entries {
            return Err(NativeTableWireError::Budget(
                BudgetViolation::TableCellBudgetExceeded {
                    rows: total_rows,
                    cols: total_cols,
                    limit: max_entries,
                },
            ));
        }
        let col_idx = c as u32;
        if col_idx < total_cols && col_visibility.is_visible(col_idx) {
            col_visibility.set_visible(col_idx, false);
            user_hidden_cols.push(col_idx);
        }
    }

    if let Some(row_bits) = msg.get_bytes(5) {
        let max_bytes = (total_rows as usize).div_ceil(8);
        if row_bits.len() > max_bytes.saturating_add(64) {
            return Err(NativeTableWireError::MalformedPayload(
                "HiddenState.row_bitset_oversized",
            ));
        }
        for r in 0..total_rows {
            let byte_idx = (r as usize) >> 3;
            let bit_idx = (r as usize) & 7;
            if let Some(&b) = row_bits.get(byte_idx) {
                if (b & (1u8 << bit_idx)) != 0 {
                    row_visibility.set_visible(r, false);
                    user_hidden_rows.push(r);
                }
            }
        }
    }

    if let Some(col_bits) = msg.get_bytes(6) {
        let max_bytes = (total_cols as usize).div_ceil(8);
        if col_bits.len() > max_bytes.saturating_add(64) {
            return Err(NativeTableWireError::MalformedPayload(
                "HiddenState.col_bitset_oversized",
            ));
        }
        for c in 0..total_cols {
            let byte_idx = (c as usize) >> 3;
            let bit_idx = (c as usize) & 7;
            if let Some(&b) = col_bits.get(byte_idx) {
                if (b & (1u8 << bit_idx)) != 0 {
                    col_visibility.set_visible(c, false);
                    user_hidden_cols.push(c);
                }
            }
        }
    }

    let uid_entries = msg.get_all_bytes(7);
    if uid_entries.len() > max_entries {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: uid_entries.len() as u32,
                cols: 1,
                limit: max_entries,
            },
        ));
    }
    for eb in uid_entries {
        let em = RawMessage::decode(eb)?;
        let uid_b = em
            .get_bytes(1)
            .ok_or(NativeTableWireError::MalformedPayload("HiddenState.uid"))?;
        let uid = Uuid128::decode_tsp_uuid(uid_b)?;
        let is_col = em.get_bool(2).unwrap_or(false);
        let flags = em.get_varint(3).unwrap_or(1);
        if flags == 0 {
            continue;
        }
        let map = uid_map.ok_or(NativeTableWireError::UnresolvedUid {
            upper: uid.upper,
            lower: uid.lower,
        })?;
        if is_col {
            if let Some(c) = map.resolve_col(uid) {
                if c < total_cols {
                    col_visibility.set_visible(c, false);
                    user_hidden_cols.push(c);
                }
            }
        } else if let Some(r) = map.resolve_row(uid) {
            if r < total_rows {
                row_visibility.set_visible(r, false);
                if (flags & 0x02) != 0 {
                    filter_hidden_rows.push(r);
                } else {
                    user_hidden_rows.push(r);
                }
            }
        }
    }

    user_hidden_rows.sort_unstable();
    user_hidden_rows.dedup();
    filter_hidden_rows.sort_unstable();
    filter_hidden_rows.dedup();
    user_hidden_cols.sort_unstable();
    user_hidden_cols.dedup();

    Ok(DecodedHiddenStates {
        row_visibility,
        col_visibility,
        user_hidden_rows,
        filter_hidden_rows,
        user_hidden_cols,
    })
}

/// Filter rule predicate decoded from `TST.TableFilterSetArchive` (`6220`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum NativeFilterPredicate {
    /// Numeric equality.
    EqualNumber(f64),
    /// Numeric inequality.
    NotEqualNumber(f64),
    /// Numeric greater than.
    GreaterThan(f64),
    /// Numeric greater than or equal.
    GreaterThanOrEqual(f64),
    /// Numeric less than.
    LessThan(f64),
    /// Numeric less than or equal.
    LessThanOrEqual(f64),
    /// Numeric inclusive range.
    Between(f64, f64),
    /// Case-insensitive exact text match.
    TextEquals(String),
    /// Case-insensitive substring match.
    TextContains(String),
    /// Case-insensitive negated substring match.
    TextDoesNotContain(String),
    /// Case-insensitive prefix match.
    TextStartsWith(String),
    /// Case-insensitive suffix match.
    TextEndsWith(String),
    /// Cell is blank.
    IsBlank,
    /// Cell is not blank.
    IsNotBlank,
}

/// Single column filter rule inside `TST.TableFilterSetArchive` (`6220`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NativeFilterRule {
    /// Zero-based column index this rule inspects.
    pub col: u32,
    /// Matching predicate.
    pub predicate: NativeFilterPredicate,
    /// Whether the predicate result is inverted.
    pub negated: bool,
}

/// Decoded `6220` (`TST.TableFilterSetArchive`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DecodedTableFilterSet {
    /// Whether the filter set is active (`false` means all rows remain visible).
    pub is_enabled: bool,
    /// Rule combination mode (`AllAnd` or `AnyOr`).
    pub combine_mode: FilterCombineMode,
    /// Decoded filter rules.
    pub rules: Vec<NativeFilterRule>,
}

impl DecodedTableFilterSet {
    /// Evaluates active filter rules over body rows, always keeping header and footer rows visible.
    pub fn evaluate_row_visibility<F>(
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
        if !self.is_enabled || self.rules.is_empty() {
            return vis;
        }
        let body_start = header_rows.min(total_rows);
        let body_end = total_rows.saturating_sub(footer_rows).max(body_start);

        for r in body_start..body_end {
            let keep = match self.combine_mode {
                FilterCombineMode::AllAnd => self.rules.iter().all(|rule| {
                    let m = eval_filter_predicate(&rule.predicate, &cell_getter(r, rule.col));
                    if rule.negated {
                        !m
                    } else {
                        m
                    }
                }),
                FilterCombineMode::AnyOr => self.rules.iter().any(|rule| {
                    let m = eval_filter_predicate(&rule.predicate, &cell_getter(r, rule.col));
                    if rule.negated {
                        !m
                    } else {
                        m
                    }
                }),
            };
            if !keep {
                vis.set_visible(r, false);
            }
        }
        vis
    }
}

/// Decodes a native `TST.TableFilterSetArchive` (`6220`) wire payload.
pub fn decode_table_filter_set_6220(
    bytes: &[u8],
    uid_map: Option<&TableUidMap>,
    budget: &SecurityBudget,
) -> Result<DecodedTableFilterSet, NativeTableWireError> {
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let combine_mode = match msg.get_varint(1).unwrap_or(0) {
        1 => FilterCombineMode::AnyOr,
        _ => FilterCombineMode::AllAnd,
    };
    let is_enabled = msg.get_bool(2).unwrap_or(true);
    let raw_rules = msg.get_all_bytes(4);
    if raw_rules.len() > MAX_FILTER_RULES {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: raw_rules.len() as u32,
                cols: 1,
                limit: MAX_FILTER_RULES,
            },
        ));
    }

    let mut rules = Vec::with_capacity(raw_rules.len());
    for rb in raw_rules {
        let rm = RawMessage::decode(rb)?;
        let col = if let Some(cu_b) = rm.get_bytes(7) {
            let cuid = Uuid128::decode_tsp_uuid(cu_b)?;
            let map = uid_map.ok_or(NativeTableWireError::UnresolvedUid {
                upper: cuid.upper,
                lower: cuid.lower,
            })?;
            map.resolve_col(cuid)
                .ok_or(NativeTableWireError::UnresolvedUid {
                    upper: cuid.upper,
                    lower: cuid.lower,
                })?
        } else {
            rm.get_varint(1).unwrap_or(0) as u32
        };
        let pred_kind = rm
            .get_varint(2)
            .ok_or(NativeTableWireError::MalformedPayload(
                "FilterRule.predicate",
            ))? as u32;
        let num1 = rm.get_f64(3).filter(|v| v.is_finite()).unwrap_or(0.0);
        let num2 = rm.get_f64(4).filter(|v| v.is_finite()).unwrap_or(0.0);
        let text1 = rm.get_str(5)?.unwrap_or("").to_string();
        let negated = rm.get_bool(6).unwrap_or(false);

        let predicate = match pred_kind {
            1 => NativeFilterPredicate::EqualNumber(num1),
            2 => NativeFilterPredicate::NotEqualNumber(num1),
            3 => NativeFilterPredicate::GreaterThan(num1),
            4 => NativeFilterPredicate::GreaterThanOrEqual(num1),
            5 => NativeFilterPredicate::LessThan(num1),
            6 => NativeFilterPredicate::LessThanOrEqual(num1),
            7 => NativeFilterPredicate::Between(num1.min(num2), num1.max(num2)),
            8 => NativeFilterPredicate::TextEquals(text1),
            9 => NativeFilterPredicate::TextContains(text1),
            10 => NativeFilterPredicate::TextDoesNotContain(text1),
            11 => NativeFilterPredicate::TextStartsWith(text1),
            12 => NativeFilterPredicate::TextEndsWith(text1),
            13 => NativeFilterPredicate::IsBlank,
            14 => NativeFilterPredicate::IsNotBlank,
            _ => {
                return Err(NativeTableWireError::MalformedPayload(
                    "FilterRule.unknown_predicate",
                ))
            }
        };
        rules.push(NativeFilterRule {
            col,
            predicate,
            negated,
        });
    }

    Ok(DecodedTableFilterSet {
        is_enabled,
        combine_mode,
        rules,
    })
}

/// Combines two [`RowVisibilityBitset`] masks via logical AND (a row is visible iff visible in both).
pub fn combine_row_visibility(
    a: &RowVisibilityBitset,
    b: &RowVisibilityBitset,
) -> RowVisibilityBitset {
    let rows = a.rows().min(b.rows());
    let mut out = RowVisibilityBitset::new_all_visible(rows);
    for r in 0..rows {
        if !(a.is_visible(r) && b.is_visible(r)) {
            out.set_visible(r, false);
        }
    }
    out
}

fn eval_filter_predicate(pred: &NativeFilterPredicate, val: &CalcValue) -> bool {
    let scalar = val.scalar();
    match pred {
        NativeFilterPredicate::EqualNumber(t) => {
            scalar.coerce_f64().is_ok_and(|n| (n - *t).abs() < 1e-9)
        }
        NativeFilterPredicate::NotEqualNumber(t) => {
            scalar.coerce_f64().is_ok_and(|n| (n - *t).abs() >= 1e-9)
        }
        NativeFilterPredicate::GreaterThan(t) => scalar.coerce_f64().is_ok_and(|n| n > *t),
        NativeFilterPredicate::GreaterThanOrEqual(t) => scalar.coerce_f64().is_ok_and(|n| n >= *t),
        NativeFilterPredicate::LessThan(t) => scalar.coerce_f64().is_ok_and(|n| n < *t),
        NativeFilterPredicate::LessThanOrEqual(t) => scalar.coerce_f64().is_ok_and(|n| n <= *t),
        NativeFilterPredicate::Between(lo, hi) => {
            scalar.coerce_f64().is_ok_and(|n| n >= *lo && n <= *hi)
        }
        NativeFilterPredicate::TextEquals(t) => scalar.display_text().eq_ignore_ascii_case(t),
        NativeFilterPredicate::TextContains(sub) => scalar
            .display_text()
            .to_lowercase()
            .contains(&sub.to_lowercase()),
        NativeFilterPredicate::TextDoesNotContain(sub) => !scalar
            .display_text()
            .to_lowercase()
            .contains(&sub.to_lowercase()),
        NativeFilterPredicate::TextStartsWith(pfx) => scalar
            .display_text()
            .to_lowercase()
            .starts_with(&pfx.to_lowercase()),
        NativeFilterPredicate::TextEndsWith(sfx) => scalar
            .display_text()
            .to_lowercase()
            .ends_with(&sfx.to_lowercase()),
        NativeFilterPredicate::IsBlank => match scalar {
            CalcValue::Empty => true,
            CalcValue::Text(s) => s.trim().is_empty(),
            _ => false,
        },
        NativeFilterPredicate::IsNotBlank => match scalar {
            CalcValue::Empty => false,
            CalcValue::Text(s) => !s.trim().is_empty(),
            _ => true,
        },
    }
}
