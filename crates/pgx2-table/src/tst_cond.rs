#![forbid(unsafe_code)]

//! Native `TST.ConditionalStyleSetArchive` (`DataStore.f12`) decoder and rule evaluator.

use crate::bnc_v5::Decimal128Payload;
use crate::format_cond::{
    ColumnNumericSummary, ConditionalFormatRule, ConditionalFormatRuleSet,
    ConditionalRulePredicate, ConditionalStylePatch, FormattedCellDisplay,
};
use crate::tst_wire_common::{
    decode_tsp_color_rgba, decode_wire_msg_bounded, NativeTableWireError,
};
use pgx2_calc::{apple_2001_seconds_to_serial_days, CalcValue, CmpOp, SECONDS_PER_DAY};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::{decode_reference, RawMessage};
use std::collections::BTreeMap;

const MAX_COND_RULES_PER_SET: usize = 256;
const MAX_COND_AST_NODES: usize = 64;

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
    /// Case-insensitive negated exact text match.
    #[doc(hidden)]
    TextIsNot(String),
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
    /// Referenced `TST.CellStyleArchive` object ID (`rule.f2`) when decoded from a native archive.
    #[doc(hidden)]
    pub cell_style_ref_id: Option<u64>,
    /// Referenced `TSWP.ParagraphStyleArchive` / `CharacterStyleArchive` object ID (`rule.f3`).
    #[doc(hidden)]
    pub text_style_ref_id: Option<u64>,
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

    /// Evaluates all rules under `SecurityBudget` bounds.
    #[doc(hidden)]
    pub fn evaluate_bounded(
        &self,
        val: &CalcValue,
        col_summary: Option<&ColumnNumericSummary>,
        budget: &SecurityBudget,
    ) -> Result<Option<NativeConditionalStyle>, BudgetViolation> {
        budget.validate()?;
        let limit = budget.max_table_cells().min(MAX_COND_RULES_PER_SET);
        if self.rules.len() > limit {
            return Err(BudgetViolation::TableCellBudgetExceeded {
                rows: self.rules.len() as u32,
                cols: 1,
                limit,
            });
        }
        Ok(self.evaluate(val, col_summary))
    }

    /// Applies the first matching rule to a [`FormattedCellDisplay`].
    pub fn apply_to_display(
        &self,
        val: &CalcValue,
        col_summary: Option<&ColumnNumericSummary>,
        display: &mut FormattedCellDisplay,
    ) {
        if let Some(st) = self.evaluate(val, col_summary) {
            apply_style_to_display(&st, display);
        }
    }

    /// Applies the first matching rule to a [`FormattedCellDisplay`] under `SecurityBudget` bounds.
    #[doc(hidden)]
    pub fn apply_to_display_bounded(
        &self,
        val: &CalcValue,
        col_summary: Option<&ColumnNumericSummary>,
        display: &mut FormattedCellDisplay,
        budget: &SecurityBudget,
    ) -> Result<(), BudgetViolation> {
        if let Some(st) = self.evaluate_bounded(val, col_summary, budget)? {
            apply_style_to_display(&st, display);
        }
        Ok(())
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
                NativeConditionalPredicate::TextDoesNotContain(s) => {
                    ConditionalRulePredicate::TextDoesNotContain(s.clone())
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
                NativeConditionalPredicate::TextIsNot(s) => {
                    ConditionalRulePredicate::TextNotEquals(s.clone())
                }
                NativeConditionalPredicate::IsBlank => ConditionalRulePredicate::IsBlank,
                NativeConditionalPredicate::IsNotBlank => ConditionalRulePredicate::IsNotBlank,
                NativeConditionalPredicate::AboveAverage => ConditionalRulePredicate::AboveAverage,
                NativeConditionalPredicate::BelowAverage => ConditionalRulePredicate::BelowAverage,
                NativeConditionalPredicate::TopN(n) => ConditionalRulePredicate::TopN(*n),
                NativeConditionalPredicate::BottomN(n) => ConditionalRulePredicate::BottomN(*n),
                NativeConditionalPredicate::IsError => ConditionalRulePredicate::IsError,
            };
            out.push(ConditionalFormatRule {
                predicate: pred,
                patch: r.style.to_style_patch(),
            });
        }
        ConditionalFormatRuleSet { rules: out }
    }
}

fn apply_style_to_display(st: &NativeConditionalStyle, display: &mut FormattedCellDisplay) {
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

fn is_tsp_reference_only(bytes: &[u8]) -> Option<u64> {
    let oid = decode_reference(bytes).ok()?;
    let msg = RawMessage::decode(bytes).ok()?;
    let has_only_ref_fields = msg.fields.iter().all(|f| matches!(f.field_number, 1 | 2))
        && msg.get_bytes(1).is_none()
        && msg.get_varint(2).is_none()
        && msg.get_varint(3).is_none();
    if has_only_ref_fields && oid.0 != 0 {
        Some(oid.0)
    } else {
        None
    }
}

fn decode_rule_styles<FCell, FText>(
    rm: &RawMessage,
    resolve_cell_style: &mut FCell,
    resolve_text_style: &mut FText,
) -> Result<NativeConditionalStyle, NativeTableWireError>
where
    FCell: FnMut(u64) -> Option<u32>,
    FText: FnMut(u64) -> Option<NativeConditionalStyle>,
{
    let mut style = NativeConditionalStyle::default();
    if let Some(cell_style_bytes) = rm.get_bytes(2) {
        if let Some(oid) = is_tsp_reference_only(cell_style_bytes) {
            style.cell_style_ref_id = Some(oid);
            if let Some(bg) = resolve_cell_style(oid) {
                style.bg_rgba = Some(bg);
            }
        } else {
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
    }
    if let Some(text_style_bytes) = rm.get_bytes(3) {
        if let Some(oid) = is_tsp_reference_only(text_style_bytes) {
            style.text_style_ref_id = Some(oid);
            if let Some(resolved) = resolve_text_style(oid) {
                if resolved.fg_rgba.is_some() {
                    style.fg_rgba = resolved.fg_rgba;
                }
                if resolved.bold.is_some() {
                    style.bold = resolved.bold;
                }
                if resolved.italic.is_some() {
                    style.italic = resolved.italic;
                }
                if resolved.underline.is_some() {
                    style.underline = resolved.underline;
                }
                if resolved.strikethrough.is_some() {
                    style.strikethrough = resolved.strikethrough;
                }
            }
        } else {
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
    }
    Ok(style)
}

#[derive(Debug, Clone)]
enum FormulaLiteral {
    Number(f64),
    Text(String),
    Bool(bool),
}

fn duration_unit_seconds(unit_code: u64) -> f64 {
    match unit_code {
        0 => 7.0 * SECONDS_PER_DAY,
        1 => SECONDS_PER_DAY,
        2 => 3_600.0,
        3 => 60.0,
        5 => 0.001,
        _ => 1.0,
    }
}

fn decode_ast_node_literal(nm: &RawMessage) -> Option<FormulaLiteral> {
    let op = nm.get_varint(1)? as u32;
    match op {
        17 | 3 => {
            if let (Some(lo), Some(hi)) = (nm.get_varint(42), nm.get_varint(43)) {
                let mut raw = [0u8; 16];
                raw[0..8].copy_from_slice(&lo.to_le_bytes());
                raw[8..16].copy_from_slice(&hi.to_le_bytes());
                if let Some(v) = Decimal128Payload(raw).to_f64() {
                    if v.is_finite() {
                        return Some(FormulaLiteral::Number(v));
                    }
                }
            }
            let v = nm.get_f64(4).or_else(|| nm.get_f64(3))?;
            v.is_finite().then_some(FormulaLiteral::Number(v))
        }
        18 | 4 => {
            let b = nm.get_bool(5).or_else(|| nm.get_bool(4))?;
            Some(FormulaLiteral::Bool(b))
        }
        19 | 5 => {
            let s = nm
                .get_str(6)
                .ok()
                .flatten()
                .or_else(|| nm.get_str(5).ok().flatten())?;
            Some(FormulaLiteral::Text(s.to_string()))
        }
        20 | 6 => {
            let epoch_sec = nm.get_f64(7).or_else(|| nm.get_f64(6))?;
            if !epoch_sec.is_finite() {
                return None;
            }
            Some(FormulaLiteral::Number(apple_2001_seconds_to_serial_days(
                epoch_sec,
            )))
        }
        21 | 7 => {
            let mag = nm.get_f64(20).or_else(|| nm.get_f64(7))?;
            if !mag.is_finite() {
                return None;
            }
            let unit_sec = duration_unit_seconds(nm.get_varint(21).unwrap_or(4));
            Some(FormulaLiteral::Number((mag * unit_sec) / SECONDS_PER_DAY))
        }
        _ => None,
    }
}

fn decode_native_formula_predicate(
    pm: &RawMessage,
    budget: &SecurityBudget,
) -> Result<NativeConditionalPredicate, NativeTableWireError> {
    let pred_type = pm
        .get_varint(2)
        .ok_or(NativeTableWireError::MalformedPayload(
            "ConditionalPredicate.type",
        ))? as u32;

    let mut indexed_lits: BTreeMap<usize, FormulaLiteral> = BTreeMap::new();
    let mut ordered_nums: Vec<f64> = Vec::new();
    let mut ordered_texts: Vec<String> = Vec::new();

    if let Some(formula_bytes) = pm.get_bytes(1) {
        let fm = decode_wire_msg_bounded(formula_bytes, budget)?;
        let ast_bytes = fm.get_bytes(1).unwrap_or(formula_bytes);
        let ast = decode_wire_msg_bounded(ast_bytes, budget)?;
        let node_blobs = ast.get_all_bytes(1);
        let max_nodes = budget.max_formula_ast_depth().min(MAX_COND_AST_NODES);
        if node_blobs.len() > max_nodes {
            return Err(NativeTableWireError::FormulaDepthExceeded {
                depth: node_blobs.len(),
                limit: max_nodes,
            });
        }
        for (idx, nb) in node_blobs.into_iter().enumerate() {
            let nm = RawMessage::decode(nb)?;
            if let Some(lit) = decode_ast_node_literal(&nm) {
                match &lit {
                    FormulaLiteral::Number(n) => ordered_nums.push(*n),
                    FormulaLiteral::Text(s) => ordered_texts.push(s.clone()),
                    FormulaLiteral::Bool(b) => {
                        ordered_nums.push(if *b { 1.0 } else { 0.0 });
                        ordered_texts.push(if *b { "TRUE" } else { "FALSE" }.to_string());
                    }
                }
                indexed_lits.insert(idx + 1, lit);
            }
        }
    }

    let param_num = |field_no: u32, fallback_idx: usize| -> f64 {
        if let Some(pidx) = pm.get_varint(field_no) {
            if let Some(FormulaLiteral::Number(v)) = indexed_lits.get(&(pidx as usize)) {
                return *v;
            }
        }
        ordered_nums.get(fallback_idx).copied().unwrap_or(0.0)
    };
    let param_text = |field_no: u32, fallback_idx: usize| -> String {
        if let Some(pidx) = pm.get_varint(field_no) {
            if let Some(FormulaLiteral::Text(s)) = indexed_lits.get(&(pidx as usize)) {
                return s.clone();
            }
        }
        ordered_texts.get(fallback_idx).cloned().unwrap_or_default()
    };

    let num1 = param_num(5, 0);
    let num2 = param_num(6, 1);
    let text1 = param_text(5, 0);
    let count_n = (num1.round() as i64).clamp(1, 10_000) as usize;

    let pred = match pred_type {
        1 | 37 | 40 | 60 => NativeConditionalPredicate::Equal(num1),
        2 | 41 | 61 => NativeConditionalPredicate::NotEqual(num1),
        3 | 21 | 42 | 62 => NativeConditionalPredicate::GreaterThan(num1),
        4 | 43 | 63 => NativeConditionalPredicate::GreaterThanOrEqual(num1),
        5 | 20 | 44 | 64 => NativeConditionalPredicate::LessThan(num1),
        6 | 45 | 65 => NativeConditionalPredicate::LessThanOrEqual(num1),
        7 | 22 | 46 | 66 => NativeConditionalPredicate::Between(num1.min(num2), num1.max(num2)),
        8 | 47 | 67 => NativeConditionalPredicate::NotBetween(num1.min(num2), num1.max(num2)),
        10 => NativeConditionalPredicate::TextIs(text1),
        11 => NativeConditionalPredicate::TextIsNot(text1),
        12 => NativeConditionalPredicate::TextStartsWith(text1),
        13 => NativeConditionalPredicate::TextEndsWith(text1),
        14 => NativeConditionalPredicate::TextContains(text1),
        15 => NativeConditionalPredicate::TextDoesNotContain(text1),
        50 => NativeConditionalPredicate::IsBlank,
        51 => NativeConditionalPredicate::IsNotBlank,
        70 => NativeConditionalPredicate::AboveAverage,
        71 => NativeConditionalPredicate::BelowAverage,
        72 => NativeConditionalPredicate::TopN(count_n),
        73 => NativeConditionalPredicate::BottomN(count_n),
        74 => NativeConditionalPredicate::IsError,
        _ => {
            return Err(NativeTableWireError::MalformedPayload(
                "ConditionalPredicate.unknown_type",
            ))
        }
    };
    Ok(pred)
}

/// Decodes a single `TST.ConditionalStyleSetArchive` message (supporting both native `f3`
/// `ConditionalStyleRule` with `f1` `FormulaPredicateArchive` / `f2`/`f3` style references and
/// legacy synthetic `f1` rules), resolving style archive references through callbacks.
#[doc(hidden)]
pub fn decode_conditional_style_set_f12_entry_with_resolver<FCell, FText>(
    bytes: &[u8],
    budget: &SecurityBudget,
    mut resolve_cell_style: FCell,
    mut resolve_text_style: FText,
) -> Result<NativeConditionalStyleSet, NativeTableWireError>
where
    FCell: FnMut(u64) -> Option<u32>,
    FText: FnMut(u64) -> Option<NativeConditionalStyle>,
{
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let native_rules = msg.get_all_bytes(3);
    let (raw_rules, is_native_schema) = if !native_rules.is_empty() {
        (native_rules, true)
    } else {
        (msg.get_all_bytes(1), false)
    };

    let max_rules = budget.max_table_cells().min(MAX_COND_RULES_PER_SET);
    if raw_rules.len() > max_rules {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: raw_rules.len() as u32,
                cols: 1,
                limit: max_rules,
            },
        ));
    }

    let mut rules = Vec::with_capacity(raw_rules.len());
    for rb in raw_rules {
        let rm = decode_wire_msg_bounded(rb, budget)?;
        let pred_bytes = rm
            .get_bytes(1)
            .ok_or(NativeTableWireError::MalformedPayload(
                "ConditionalStyleRule.predicate",
            ))?;
        let pm = decode_wire_msg_bounded(pred_bytes, budget)?;
        let pred = if is_native_schema || (pm.get_varint(2).is_some() && pm.get_varint(1).is_none())
        {
            decode_native_formula_predicate(&pm, budget)?
        } else {
            decode_synthetic_predicate(&pm)?
        };
        let style = decode_rule_styles(&rm, &mut resolve_cell_style, &mut resolve_text_style)?;
        rules.push(NativeConditionalRule {
            predicate: pred,
            style,
        });
    }

    Ok(NativeConditionalStyleSet { rules })
}

/// Decodes a single `TST.ConditionalStyleSetArchive` message.
pub fn decode_conditional_style_set_f12_entry(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<NativeConditionalStyleSet, NativeTableWireError> {
    decode_conditional_style_set_f12_entry_with_resolver(bytes, budget, |_| None, |_| None)
}

/// Decodes a `DataStore.f12` conditional style `TST.TableDataListArchive` into
/// `key -> NativeConditionalStyleSet`, resolving referenced `ConditionalStyleSetArchive` objects
/// and rule `f2`/`f3` style archive references through callbacks.
#[doc(hidden)]
pub fn decode_conditional_style_datalist_f12_with_resolver<FSet, FCell, FText>(
    bytes: &[u8],
    budget: &SecurityBudget,
    mut resolve_set_obj: FSet,
    mut resolve_cell_style: FCell,
    mut resolve_text_style: FText,
) -> Result<BTreeMap<u32, NativeConditionalStyleSet>, NativeTableWireError>
where
    FSet: FnMut(u64) -> Option<Vec<u8>>,
    FCell: FnMut(u64) -> Option<u32>,
    FText: FnMut(u64) -> Option<NativeConditionalStyle>,
{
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
            let set = if let Some(oid) = is_tsp_reference_only(cs_bytes) {
                if let Some(target_bytes) = resolve_set_obj(oid) {
                    decode_conditional_style_set_f12_entry_with_resolver(
                        &target_bytes,
                        budget,
                        &mut resolve_cell_style,
                        &mut resolve_text_style,
                    )?
                } else {
                    continue;
                }
            } else {
                decode_conditional_style_set_f12_entry_with_resolver(
                    cs_bytes,
                    budget,
                    &mut resolve_cell_style,
                    &mut resolve_text_style,
                )?
            };
            out.insert(key, set);
        }
    }
    Ok(out)
}

/// Decodes a `DataStore.f12` conditional style `TST.TableDataListArchive` into `key -> NativeConditionalStyleSet`.
pub fn decode_conditional_style_datalist_f12(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<BTreeMap<u32, NativeConditionalStyleSet>, NativeTableWireError> {
    decode_conditional_style_datalist_f12_with_resolver(bytes, budget, |_| None, |_| None, |_| None)
}

fn decode_synthetic_predicate(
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
        21 => NativeConditionalPredicate::TextIsNot(text1),
        _ => {
            return Err(NativeTableWireError::MalformedPayload(
                "ConditionalPredicate.unknown_type",
            ))
        }
    };
    Ok(pred)
}

fn non_empty_numeric(scalar: &CalcValue) -> Option<f64> {
    if matches!(scalar, CalcValue::Empty) {
        return None;
    }
    scalar.coerce_f64().ok().filter(|n| n.is_finite())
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
            non_empty_numeric(&scalar).is_some_and(|n| (n - *t).abs() < 1e-9)
        }
        NativeConditionalPredicate::NotEqual(t) => {
            non_empty_numeric(&scalar).is_some_and(|n| (n - *t).abs() >= 1e-9)
        }
        NativeConditionalPredicate::GreaterThan(t) => {
            non_empty_numeric(&scalar).is_some_and(|n| n > *t)
        }
        NativeConditionalPredicate::GreaterThanOrEqual(t) => {
            non_empty_numeric(&scalar).is_some_and(|n| n >= *t)
        }
        NativeConditionalPredicate::LessThan(t) => {
            non_empty_numeric(&scalar).is_some_and(|n| n < *t)
        }
        NativeConditionalPredicate::LessThanOrEqual(t) => {
            non_empty_numeric(&scalar).is_some_and(|n| n <= *t)
        }
        NativeConditionalPredicate::Between(lo, hi) => {
            non_empty_numeric(&scalar).is_some_and(|n| n >= *lo && n <= *hi)
        }
        NativeConditionalPredicate::NotBetween(lo, hi) => {
            non_empty_numeric(&scalar).is_some_and(|n| n < *lo || n > *hi)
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
        NativeConditionalPredicate::TextIsNot(target) => {
            !scalar.display_text().eq_ignore_ascii_case(target)
        }
        NativeConditionalPredicate::AboveAverage => {
            let Some(sum) = summary else {
                return false;
            };
            sum.count > 0 && non_empty_numeric(&scalar).is_some_and(|n| n > sum.mean)
        }
        NativeConditionalPredicate::BelowAverage => {
            let Some(sum) = summary else {
                return false;
            };
            sum.count > 0 && non_empty_numeric(&scalar).is_some_and(|n| n < sum.mean)
        }
        NativeConditionalPredicate::TopN(k) => {
            let Some(sum) = summary else {
                return false;
            };
            if sum.sorted_desc.is_empty() || *k == 0 {
                return false;
            }
            let thresh = sum.sorted_desc[(*k - 1).min(sum.sorted_desc.len() - 1)];
            non_empty_numeric(&scalar).is_some_and(|n| n >= thresh - 1e-12)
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
            non_empty_numeric(&scalar).is_some_and(|n| n <= thresh + 1e-12)
        }
    }
}
