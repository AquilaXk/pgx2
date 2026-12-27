#![forbid(unsafe_code)]

//! Native `TST.ConditionalStyleSetArchive` (`DataStore.f12`) decoder and rule evaluator.

use crate::format_cond::{
    ColumnNumericSummary, ConditionalFormatRule, ConditionalFormatRuleSet,
    ConditionalRulePredicate, ConditionalStylePatch, FormattedCellDisplay,
};
use crate::tst_wire_common::{
    decode_tsp_color_rgba, decode_wire_msg_bounded, NativeTableWireError,
};
use pgx2_calc::{CalcValue, CmpOp};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::RawMessage;
use std::collections::BTreeMap;

const MAX_COND_RULES_PER_SET: usize = 256;

/// Native conditional highlight predicate decoded from `TST.ConditionalStyleRule`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum NativeConditionalPredicate {
    /// Numeric equality (`val == target`).
    Equal(f64),
    /// Numeric inequality (`val != target`).
    NotEqual(f64),
    /// Strictly greater than (`val > target`).
    GreaterThan(f64),
    /// Greater than or equal (`val >= target`).
    GreaterThanOrEqual(f64),
    /// Strictly less than (`val < target`).
    LessThan(f64),
    /// Less than or equal (`val <= target`).
    LessThanOrEqual(f64),
    /// Inclusive numeric range (`lo <= val <= hi`).
    Between(f64, f64),
    /// Outside inclusive numeric range (`val < lo || val > hi`).
    NotBetween(f64, f64),
    /// Case-insensitive substring match.
    TextContains(String),
    /// Case-insensitive negated substring match.
    TextDoesNotContain(String),
    /// Case-insensitive prefix match.
    TextStartsWith(String),
    /// Case-insensitive suffix match.
    TextEndsWith(String),
    /// Case-insensitive exact text match.
    TextIs(String),
    /// Cell is empty or whitespace-only text.
    IsBlank,
    /// Cell is non-empty.
    IsNotBlank,
    /// Numeric value strictly exceeds column mean.
    AboveAverage,
    /// Numeric value strictly below column mean.
    BelowAverage,
    /// Value is in the top `n` column values.
    TopN(usize),
    /// Value is in the bottom `n` column values.
    BottomN(usize),
    /// Cell evaluates to a formula error.
    IsError,
}

/// Visual style patch emitted when a native conditional highlight rule triggers.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NativeConditionalStyle {
    /// Optional cell background fill (`0xRRGGBBAA`).
    pub bg_rgba: Option<u32>,
    /// Optional text foreground color (`0xRRGGBBAA`).
    pub fg_rgba: Option<u32>,
    /// Optional bold override.
    pub bold: Option<bool>,
    /// Optional italic override.
    pub italic: Option<bool>,
    /// Optional underline override.
    pub underline: Option<bool>,
    /// Optional strikethrough override.
    pub strikethrough: Option<bool>,
}

impl NativeConditionalStyle {
    /// Converts to the core [`ConditionalStylePatch`] used by `TableSheetModel`.
    pub fn to_style_patch(&self) -> ConditionalStylePatch {
        ConditionalStylePatch {
            bg_rgba: self.bg_rgba,
            fg_rgba: self.fg_rgba,
            bold: self.bold,
            italic: self.italic,
        }
    }
}

/// Single rule inside a decoded `TST.ConditionalStyleSetArchive`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NativeConditionalRule {
    /// Rule matching predicate.
    pub predicate: NativeConditionalPredicate,
    /// Style applied when `predicate` matches.
    pub style: NativeConditionalStyle,
}

/// Decoded `TST.ConditionalStyleSetArchive` containing prioritized highlight rules.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NativeConditionalStyleSet {
    /// Ordered conditional rules; the first matching rule wins.
    pub rules: Vec<NativeConditionalRule>,
}

impl NativeConditionalStyleSet {
    /// Evaluates all rules in priority order against `val` and optional `col_summary`.
    pub fn evaluate(
        &self,
        val: &CalcValue,
        col_summary: Option<&ColumnNumericSummary>,
    ) -> Option<NativeConditionalStyle> {
        for rule in &self.rules {
            if eval_native_predicate(&rule.predicate, val, col_summary) {
                return Some(rule.style.clone());
            }
        }
        None
    }

    /// Applies the first matching rule to a [`FormattedCellDisplay`].
    pub fn apply_to_display(
        &self,
        val: &CalcValue,
        col_summary: Option<&ColumnNumericSummary>,
        display: &mut FormattedCellDisplay,
    ) {
        if let Some(st) = self.evaluate(val, col_summary) {
            if let Some(bg) = st.bg_rgba {
                display.override_bg_rgba = Some(bg);
            }
            if let Some(fg) = st.fg_rgba {
                display.override_fg_rgba = Some(fg);
            }
            if let Some(b) = st.bold {
                display.override_bold = Some(b);
            }
            if let Some(it) = st.italic {
                display.override_italic = Some(it);
            }
        }
    }

    /// Converts representable rules into [`ConditionalFormatRuleSet`] for `TableSheetModel`.
    pub fn to_conditional_format_rule_set(&self) -> ConditionalFormatRuleSet {
        let mut out = Vec::with_capacity(self.rules.len());
        for r in &self.rules {
            let pred = match &r.predicate {
                NativeConditionalPredicate::Equal(t) => {
                    ConditionalRulePredicate::NumberCompare(CmpOp::Eq, *t)
                }
                NativeConditionalPredicate::NotEqual(t) => {
                    ConditionalRulePredicate::NumberCompare(CmpOp::Ne, *t)
                }
                NativeConditionalPredicate::GreaterThan(t) => {
                    ConditionalRulePredicate::NumberCompare(CmpOp::Gt, *t)
                }
                NativeConditionalPredicate::GreaterThanOrEqual(t) => {
                    ConditionalRulePredicate::NumberCompare(CmpOp::Ge, *t)
                }
                NativeConditionalPredicate::LessThan(t) => {
                    ConditionalRulePredicate::NumberCompare(CmpOp::Lt, *t)
                }
                NativeConditionalPredicate::LessThanOrEqual(t) => {
                    ConditionalRulePredicate::NumberCompare(CmpOp::Le, *t)
                }
                NativeConditionalPredicate::Between(a, b) => {
                    ConditionalRulePredicate::NumberBetween(*a, *b)
                }
                NativeConditionalPredicate::NotBetween(a, b) => {
                    ConditionalRulePredicate::NumberNotBetween(*a, *b)
                }
                NativeConditionalPredicate::TextContains(s) => {
                    ConditionalRulePredicate::TextContains(s.clone())
                }
                NativeConditionalPredicate::TextStartsWith(s) => {
                    ConditionalRulePredicate::TextStartsWith(s.clone())
                }
                NativeConditionalPredicate::TextEndsWith(s) => {
                    ConditionalRulePredicate::TextEndsWith(s.clone())
                }
                NativeConditionalPredicate::TextIs(s) => {
                    ConditionalRulePredicate::TextEquals(s.clone())
                }
                NativeConditionalPredicate::IsBlank => ConditionalRulePredicate::IsBlank,
                NativeConditionalPredicate::IsNotBlank => ConditionalRulePredicate::IsNotBlank,
                NativeConditionalPredicate::AboveAverage => ConditionalRulePredicate::AboveAverage,
                NativeConditionalPredicate::BelowAverage => ConditionalRulePredicate::BelowAverage,
                NativeConditionalPredicate::TopN(n) => ConditionalRulePredicate::TopN(*n),
                NativeConditionalPredicate::BottomN(n) => ConditionalRulePredicate::BottomN(*n),
                NativeConditionalPredicate::IsError => ConditionalRulePredicate::IsError,
                NativeConditionalPredicate::TextDoesNotContain(_) => continue,
            };
            out.push(ConditionalFormatRule {
                predicate: pred,
                patch: r.style.to_style_patch(),
            });
        }
        ConditionalFormatRuleSet { rules: out }
    }
}

/// Decodes a single `TST.ConditionalStyleSetArchive` message.
pub fn decode_conditional_style_set_f12_entry(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<NativeConditionalStyleSet, NativeTableWireError> {
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let raw_rules = msg.get_all_bytes(1);
    if raw_rules.len() > MAX_COND_RULES_PER_SET {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: raw_rules.len() as u32,
                cols: 1,
                limit: MAX_COND_RULES_PER_SET,
            },
        ));
    }

    let mut rules = Vec::with_capacity(raw_rules.len());
    for rb in raw_rules {
        let rm = RawMessage::decode(rb)?;
        let pred_bytes = rm
            .get_bytes(1)
            .ok_or(NativeTableWireError::MalformedPayload(
                "ConditionalStyleRule.predicate",
            ))?;
        let pm = RawMessage::decode(pred_bytes)?;
        let pred = decode_native_predicate(&pm)?;

        let mut style = NativeConditionalStyle::default();
        if let Some(cell_style_bytes) = rm.get_bytes(2) {
            let cs = RawMessage::decode(cell_style_bytes)?;
            if let Some(fill_b) = cs.get_bytes(1) {
                if let Ok(fm) = RawMessage::decode(fill_b) {
                    style.bg_rgba = fm
                        .get_bytes(1)
                        .and_then(decode_tsp_color_rgba)
                        .or_else(|| decode_tsp_color_rgba(fill_b));
                }
            } else if let Some(packed_bg) = cs.get_varint(2) {
                style.bg_rgba = Some(packed_bg as u32);
            }
        }
        if let Some(text_style_bytes) = rm.get_bytes(3) {
            let ts = RawMessage::decode(text_style_bytes)?;
            if let Some(fg_b) = ts.get_bytes(1) {
                style.fg_rgba = decode_tsp_color_rgba(fg_b);
            } else if let Some(packed_fg) = ts.get_varint(2) {
                style.fg_rgba = Some(packed_fg as u32);
            }
            style.bold = ts.get_bool(3);
            style.italic = ts.get_bool(4);
            style.underline = ts.get_bool(5);
            style.strikethrough = ts.get_bool(6);
        }

        rules.push(NativeConditionalRule {
            predicate: pred,
            style,
        });
    }

    Ok(NativeConditionalStyleSet { rules })
}

/// Decodes a `DataStore.f12` conditional style `TST.TableDataListArchive` into `key -> NativeConditionalStyleSet`.
pub fn decode_conditional_style_datalist_f12(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<BTreeMap<u32, NativeConditionalStyleSet>, NativeTableWireError> {
    let dl = decode_wire_msg_bounded(bytes, budget)?;
    let entries = dl.get_all_bytes(3);
    let max_entries = budget.max_table_cells();
    if entries.len() > max_entries {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: entries.len() as u32,
                cols: 1,
                limit: max_entries,
            },
        ));
    }
    let mut out = BTreeMap::new();
    for eb in entries {
        let em = RawMessage::decode(eb)?;
        let key = em
            .get_varint(1)
            .ok_or(NativeTableWireError::MalformedPayload("DataList.f12.key"))?
            as u32;
        if let Some(cs_bytes) = em.get_bytes(8).or_else(|| em.get_bytes(4)) {
            let set = decode_conditional_style_set_f12_entry(cs_bytes, budget)?;
            out.insert(key, set);
        }
    }
    Ok(out)
}

fn decode_native_predicate(
    pm: &RawMessage,
) -> Result<NativeConditionalPredicate, NativeTableWireError> {
    let kind = pm
        .get_varint(1)
        .ok_or(NativeTableWireError::MalformedPayload(
            "ConditionalPredicate.type",
        ))? as u32;
    let num1 = pm.get_f64(2).filter(|v| v.is_finite()).unwrap_or(0.0);
    let num2 = pm.get_f64(3).filter(|v| v.is_finite()).unwrap_or(0.0);
    let text1 = pm.get_str(4)?.unwrap_or("").to_string();
    let count_n = pm.get_varint(5).unwrap_or(1).clamp(1, 10_000) as usize;

    let pred = match kind {
        1 => NativeConditionalPredicate::Equal(num1),
        2 => NativeConditionalPredicate::NotEqual(num1),
        3 => NativeConditionalPredicate::GreaterThan(num1),
        4 => NativeConditionalPredicate::GreaterThanOrEqual(num1),
        5 => NativeConditionalPredicate::LessThan(num1),
        6 => NativeConditionalPredicate::LessThanOrEqual(num1),
        7 => NativeConditionalPredicate::Between(num1.min(num2), num1.max(num2)),
        8 => NativeConditionalPredicate::NotBetween(num1.min(num2), num1.max(num2)),
        9 => NativeConditionalPredicate::TextIs(text1),
        10 => NativeConditionalPredicate::TextContains(text1),
        11 => NativeConditionalPredicate::TextDoesNotContain(text1),
        12 => NativeConditionalPredicate::TextStartsWith(text1),
        13 => NativeConditionalPredicate::TextEndsWith(text1),
        14 => NativeConditionalPredicate::IsBlank,
        15 => NativeConditionalPredicate::IsNotBlank,
        16 => NativeConditionalPredicate::AboveAverage,
        17 => NativeConditionalPredicate::BelowAverage,
        18 => NativeConditionalPredicate::TopN(count_n),
        19 => NativeConditionalPredicate::BottomN(count_n),
        20 => NativeConditionalPredicate::IsError,
        _ => {
            return Err(NativeTableWireError::MalformedPayload(
                "ConditionalPredicate.unknown_type",
            ))
        }
    };
    Ok(pred)
}

fn eval_native_predicate(
    pred: &NativeConditionalPredicate,
    val: &CalcValue,
    summary: Option<&ColumnNumericSummary>,
) -> bool {
    let scalar = val.scalar();
    match pred {
        NativeConditionalPredicate::IsError => matches!(scalar, CalcValue::Error(_)),
        NativeConditionalPredicate::IsBlank => match scalar {
            CalcValue::Empty => true,
            CalcValue::Text(s) => s.trim().is_empty(),
            _ => false,
        },
        NativeConditionalPredicate::IsNotBlank => match scalar {
            CalcValue::Empty => false,
            CalcValue::Text(s) => !s.trim().is_empty(),
            _ => true,
        },
        NativeConditionalPredicate::Equal(t) => {
            scalar.coerce_f64().is_ok_and(|n| (n - *t).abs() < 1e-9)
        }
        NativeConditionalPredicate::NotEqual(t) => {
            scalar.coerce_f64().is_ok_and(|n| (n - *t).abs() >= 1e-9)
        }
        NativeConditionalPredicate::GreaterThan(t) => scalar.coerce_f64().is_ok_and(|n| n > *t),
        NativeConditionalPredicate::GreaterThanOrEqual(t) => {
            scalar.coerce_f64().is_ok_and(|n| n >= *t)
        }
        NativeConditionalPredicate::LessThan(t) => scalar.coerce_f64().is_ok_and(|n| n < *t),
        NativeConditionalPredicate::LessThanOrEqual(t) => {
            scalar.coerce_f64().is_ok_and(|n| n <= *t)
        }
        NativeConditionalPredicate::Between(lo, hi) => {
            scalar.coerce_f64().is_ok_and(|n| n >= *lo && n <= *hi)
        }
        NativeConditionalPredicate::NotBetween(lo, hi) => {
            scalar.coerce_f64().is_ok_and(|n| n < *lo || n > *hi)
        }
        NativeConditionalPredicate::TextContains(sub) => {
            let txt = scalar.display_text().to_lowercase();
            txt.contains(&sub.to_lowercase())
        }
        NativeConditionalPredicate::TextDoesNotContain(sub) => {
            let txt = scalar.display_text().to_lowercase();
            !txt.contains(&sub.to_lowercase())
        }
        NativeConditionalPredicate::TextStartsWith(pfx) => {
            let txt = scalar.display_text().to_lowercase();
            txt.starts_with(&pfx.to_lowercase())
        }
        NativeConditionalPredicate::TextEndsWith(sfx) => {
            let txt = scalar.display_text().to_lowercase();
            txt.ends_with(&sfx.to_lowercase())
        }
        NativeConditionalPredicate::TextIs(target) => {
            scalar.display_text().eq_ignore_ascii_case(target)
        }
        NativeConditionalPredicate::AboveAverage => {
            let Some(sum) = summary else {
                return false;
            };
            sum.count > 0 && scalar.coerce_f64().is_ok_and(|n| n > sum.mean)
        }
        NativeConditionalPredicate::BelowAverage => {
            let Some(sum) = summary else {
                return false;
            };
            sum.count > 0 && scalar.coerce_f64().is_ok_and(|n| n < sum.mean)
        }
        NativeConditionalPredicate::TopN(k) => {
            let Some(sum) = summary else {
                return false;
            };
            if sum.sorted_desc.is_empty() || *k == 0 {
                return false;
            }
            let thresh = sum.sorted_desc[(*k - 1).min(sum.sorted_desc.len() - 1)];
            scalar.coerce_f64().is_ok_and(|n| n >= thresh - 1e-12)
        }
        NativeConditionalPredicate::BottomN(k) => {
            let Some(sum) = summary else {
                return false;
            };
            if sum.sorted_desc.is_empty() || *k == 0 {
                return false;
            }
            let idx = sum.sorted_desc.len().saturating_sub(*k);
            let thresh = sum.sorted_desc[idx];
            scalar.coerce_f64().is_ok_and(|n| n <= thresh + 1e-12)
        }
    }
}
