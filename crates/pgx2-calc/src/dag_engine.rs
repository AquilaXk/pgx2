#![forbid(unsafe_code)]

use crate::address::{CellCoord, RangeRef};
use crate::bytecode::{CellResolver, CompiledFormula};
use crate::lexer_parser::{parse_formula_ast, FormulaParseError};
use crate::value::{CalcError, CalcValue};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyCellBitset {
    rows: u32,
    cols: u32,
    words: Vec<u64>,
}

impl DirtyCellBitset {
    pub fn new(rows: u32, cols: u32) -> Self {
        let total = (rows as usize).saturating_mul(cols as usize);
        let word_len = total.div_ceil(64);
        Self {
            rows,
            cols,
            words: vec![0u64; word_len],
        }
    }

    #[inline]
    pub fn linear_index(&self, coord: CellCoord) -> Option<usize> {
        if coord.row >= self.rows || coord.col >= self.cols {
            return None;
        }
        Some((coord.row as usize) * (self.cols as usize) + (coord.col as usize))
    }

    #[inline]
    pub fn coord_from_linear(&self, idx: usize) -> CellCoord {
        let c = self.cols.max(1) as usize;
        CellCoord::new((idx / c) as u32, (idx % c) as u32)
    }

    #[inline]
    pub fn mark_linear(&mut self, idx: usize) {
        let w = idx >> 6;
        let b = idx & 63;
        if let Some(slot) = self.words.get_mut(w) {
            *slot |= 1u64 << b;
        }
    }

    #[inline]
    pub fn mark_dirty(&mut self, coord: CellCoord) {
        if let Some(idx) = self.linear_index(coord) {
            self.mark_linear(idx);
        }
    }

    #[inline]
    pub fn clear_linear(&mut self, idx: usize) {
        let w = idx >> 6;
        let b = idx & 63;
        if let Some(slot) = self.words.get_mut(w) {
            *slot &= !(1u64 << b);
        }
    }

    #[inline]
    pub fn clear(&mut self, coord: CellCoord) {
        if let Some(idx) = self.linear_index(coord) {
            self.clear_linear(idx);
        }
    }

    pub fn clear_all(&mut self) {
        self.words.fill(0);
    }

    #[inline]
    pub fn is_dirty_linear(&self, idx: usize) -> bool {
        let w = idx >> 6;
        let b = idx & 63;
        self.words
            .get(w)
            .is_some_and(|word| (*word & (1u64 << b)) != 0)
    }

    #[inline]
    pub fn is_dirty(&self, coord: CellCoord) -> bool {
        self.linear_index(coord)
            .is_some_and(|idx| self.is_dirty_linear(idx))
    }

    pub fn count_ones(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn collect_dirty_linear_indices(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.count_ones());
        for (wi, &word_val) in self.words.iter().enumerate() {
            let mut w = word_val;
            while w != 0 {
                let tz = w.trailing_zeros() as usize;
                out.push((wi << 6) + tz);
                w &= w - 1;
            }
        }
        out
    }

    pub fn words_slice(&self) -> &[u64] {
        &self.words
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkbookNodeId {
    pub table_idx: u16,
    pub row: u32,
    pub col: u32,
}

impl WorkbookNodeId {
    #[inline]
    pub const fn new(table_idx: u16, coord: CellCoord) -> Self {
        Self {
            table_idx,
            row: coord.row,
            col: coord.col,
        }
    }

    #[inline]
    pub const fn coord(self) -> CellCoord {
        CellCoord::new(self.row, self.col)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CalcCellSlot {
    pub raw_input: CalcValue,
    pub formula_text: Option<String>,
    pub compiled: Option<CompiledFormula>,
    pub cached_value: CalcValue,
    pub spilled_from: Option<CellCoord>,
    pub generation: u64,
}

impl CalcCellSlot {
    #[inline]
    pub fn is_user_occupied(&self) -> bool {
        self.formula_text.is_some() || !matches!(self.raw_input, CalcValue::Empty)
    }
}

#[derive(Debug, Clone)]
pub struct CalcTableSheet {
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub cells: Vec<CalcCellSlot>,
    pub dirty_bits: DirtyCellBitset,
    pub formula_coords: BTreeSet<CellCoord>,
}

impl CalcTableSheet {
    pub fn new(
        name: impl Into<String>,
        rows: u32,
        cols: u32,
        budget: &SecurityBudget,
    ) -> Result<Self, BudgetViolation> {
        budget.validate()?;
        budget.check_table_cells(rows, cols)?;
        let total = (rows as usize).saturating_mul(cols as usize);
        Ok(Self {
            name: name.into(),
            rows,
            cols,
            cells: vec![CalcCellSlot::default(); total],
            dirty_bits: DirtyCellBitset::new(rows, cols),
            formula_coords: BTreeSet::new(),
        })
    }

    #[inline]
    pub fn linear_index(&self, coord: CellCoord) -> Option<usize> {
        if coord.row >= self.rows || coord.col >= self.cols {
            return None;
        }
        Some((coord.row as usize) * (self.cols as usize) + (coord.col as usize))
    }

    pub fn get_slot(&self, coord: CellCoord) -> Option<&CalcCellSlot> {
        let idx = self.linear_index(coord)?;
        self.cells.get(idx)
    }

    pub fn get_value(&self, coord: CellCoord) -> CalcValue {
        match self.get_slot(coord) {
            Some(slot) => slot.cached_value.scalar(),
            None => CalcValue::Error(CalcError::Ref),
        }
    }

    pub fn get_raw_or_array_value(&self, coord: CellCoord) -> &CalcValue {
        match self.get_slot(coord) {
            Some(slot) => &slot.cached_value,
            None => &CalcValue::Empty,
        }
    }

    pub fn get_formula(&self, coord: CellCoord) -> Option<&str> {
        self.get_slot(coord)?.formula_text.as_deref()
    }

    pub fn set_literal_value(&mut self, coord: CellCoord, val: CalcValue, gen_id: u64) -> bool {
        let Some(idx) = self.linear_index(coord) else {
            return false;
        };
        let had_formula = self.cells[idx].formula_text.is_some();
        if had_formula {
            self.formula_coords.remove(&coord);
            self.clear_spill_children_of(coord);
        }
        self.cells[idx] = CalcCellSlot {
            raw_input: val.clone(),
            formula_text: None,
            compiled: None,
            cached_value: val,
            spilled_from: None,
            generation: gen_id,
        };
        self.dirty_bits.mark_linear(idx);
        had_formula
    }

    pub fn set_compiled_formula(
        &mut self,
        coord: CellCoord,
        raw_formula: String,
        compiled: CompiledFormula,
        gen_id: u64,
    ) -> bool {
        let Some(idx) = self.linear_index(coord) else {
            return false;
        };
        self.clear_spill_children_of(coord);
        let normalized = if raw_formula.trim_start().starts_with('=') {
            raw_formula.trim().to_string()
        } else {
            format!("={}", raw_formula.trim())
        };
        self.cells[idx].raw_input = CalcValue::Empty;
        self.cells[idx].formula_text = Some(normalized);
        self.cells[idx].compiled = Some(compiled);
        self.cells[idx].spilled_from = None;
        self.cells[idx].generation = gen_id;
        self.formula_coords.insert(coord);
        self.dirty_bits.mark_linear(idx);
        true
    }

    pub fn clear_spill_children_of(&mut self, anchor: CellCoord) -> Vec<CellCoord> {
        let mut cleared = Vec::new();
        for r in anchor.row..self.rows {
            for c in anchor.col..self.cols {
                let pt = CellCoord::new(r, c);
                if pt == anchor {
                    continue;
                }
                if let Some(idx) = self.linear_index(pt) {
                    if self.cells[idx].spilled_from == Some(anchor) {
                        self.cells[idx].spilled_from = None;
                        self.cells[idx].cached_value = self.cells[idx].raw_input.clone();
                        cleared.push(pt);
                    }
                }
            }
        }
        cleared
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecalcStats {
    pub evaluated_cells: usize,
    pub skipped_clean_formula_cells: usize,
    pub total_formula_cells: usize,
    pub cycle_cells_detected: usize,
    pub bytecode_steps_executed: usize,
    pub generation: u64,
}

#[derive(Debug, Clone)]
pub struct CalcWorkbook {
    pub sheets: Vec<CalcTableSheet>,
    pub budget: SecurityBudget,
    pub epoch_serial_now: f64,
    pub generation: u64,
    forward_precedents: BTreeMap<WorkbookNodeId, Vec<WorkbookNodeId>>,
    reverse_dependents: BTreeMap<WorkbookNodeId, Vec<WorkbookNodeId>>,
    volatile_nodes: Vec<WorkbookNodeId>,
    graph_dirty: bool,
}

impl Default for CalcWorkbook {
    fn default() -> Self {
        Self::new(SecurityBudget::strict_default())
    }
}

impl CalcWorkbook {
    pub fn new(budget: SecurityBudget) -> Self {
        Self {
            sheets: Vec::new(),
            budget,
            epoch_serial_now: 46_378.0,
            generation: 1,
            forward_precedents: BTreeMap::new(),
            reverse_dependents: BTreeMap::new(),
            volatile_nodes: Vec::new(),
            graph_dirty: false,
        }
    }

    pub fn add_sheet(
        &mut self,
        name: impl Into<String>,
        rows: u32,
        cols: u32,
    ) -> Result<usize, BudgetViolation> {
        let sheet = CalcTableSheet::new(name, rows, cols, &self.budget)?;
        let idx = self.sheets.len();
        self.sheets.push(sheet);
        self.graph_dirty = true;
        Ok(idx)
    }

    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        let clean = name.trim().trim_matches('\'');
        self.sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(clean))
    }

    pub fn set_value(&mut self, table_idx: usize, coord: CellCoord, val: CalcValue) {
        self.generation += 1;
        let gen_id = self.generation;
        if let Some(sheet) = self.sheets.get_mut(table_idx) {
            let removed_formula = sheet.set_literal_value(coord, val, gen_id);
            if removed_formula {
                self.graph_dirty = true;
            }
        }
        self.propagate_dirty_from(WorkbookNodeId::new(table_idx as u16, coord));
    }

    pub fn set_formula(
        &mut self,
        table_idx: usize,
        coord: CellCoord,
        raw_formula: &str,
    ) -> Result<(), FormulaParseError> {
        let compiled = CompiledFormula::compile_str(raw_formula, &self.budget)?;
        self.generation += 1;
        let gen_id = self.generation;
        if let Some(sheet) = self.sheets.get_mut(table_idx) {
            sheet.set_compiled_formula(coord, raw_formula.to_string(), compiled, gen_id);
        }
        self.graph_dirty = true;
        Ok(())
    }

    pub fn fill_formula_range(
        &mut self,
        table_idx: usize,
        src_coord: CellCoord,
        dst_range: RangeRef,
    ) -> Result<usize, FormulaParseError> {
        let raw = match self
            .sheets
            .get(table_idx)
            .and_then(|s| s.get_formula(src_coord))
        {
            Some(f) => f.to_string(),
            None => return Ok(0),
        };
        let base_ast = parse_formula_ast(&raw, &self.budget)?;
        let mut count = 0usize;
        for dst in dst_range.iter_coords() {
            if dst == src_coord {
                continue;
            }
            let dr = (dst.row as i32) - (src_coord.row as i32);
            let dc = (dst.col as i32) - (src_coord.col as i32);
            let shifted = base_ast.shift_references(dr, dc);
            let canon = shifted.format_canonical();
            let compiled = CompiledFormula::compile_ast(&shifted);
            self.generation += 1;
            let gen_id = self.generation;
            if let Some(sheet) = self.sheets.get_mut(table_idx) {
                if sheet.set_compiled_formula(dst, canon, compiled, gen_id) {
                    count += 1;
                }
            }
        }
        self.graph_dirty = true;
        Ok(count)
    }

    pub fn get_value(&self, table_idx: usize, coord: CellCoord) -> CalcValue {
        self.sheets
            .get(table_idx)
            .map(|s| s.get_value(coord))
            .unwrap_or(CalcValue::Error(CalcError::Ref))
    }

    pub fn rebuild_dependency_dag(&mut self) {
        self.forward_precedents.clear();
        self.reverse_dependents.clear();
        self.volatile_nodes.clear();

        let sheet_metas: Vec<(String, u32, u32)> = self
            .sheets
            .iter()
            .map(|s| (s.name.clone(), s.rows, s.cols))
            .collect();

        for (t_idx, sheet) in self.sheets.iter().enumerate() {
            let cur_tbl_name = &sheet.name;
            for &coord in &sheet.formula_coords {
                let node = WorkbookNodeId::new(t_idx as u16, coord);
                let Some(slot) = sheet.get_slot(coord) else {
                    continue;
                };
                let Some(compiled) = &slot.compiled else {
                    continue;
                };
                if compiled.footprint.is_volatile {
                    self.volatile_nodes.push(node);
                }

                let mut precs = Vec::new();
                for (target_idx, (target_name, t_rows, t_cols)) in sheet_metas.iter().enumerate() {
                    let coords = compiled.footprint.referenced_coords_on_table(
                        cur_tbl_name,
                        target_name,
                        *t_rows,
                        *t_cols,
                    );
                    for pc in coords {
                        let p_node = WorkbookNodeId::new(target_idx as u16, pc);
                        precs.push(p_node);
                        self.reverse_dependents
                            .entry(p_node)
                            .or_default()
                            .push(node);
                    }
                }
                precs.sort_unstable();
                precs.dedup();
                self.forward_precedents.insert(node, precs);
            }
        }

        for deps in self.reverse_dependents.values_mut() {
            deps.sort_unstable();
            deps.dedup();
        }
        self.graph_dirty = false;
    }

    fn propagate_dirty_from(&mut self, root: WorkbookNodeId) {
        if self.graph_dirty {
            self.rebuild_dependency_dag();
        }
        let mut queue = VecDeque::new();
        queue.push_back(root);
        while let Some(cur) = queue.pop_front() {
            if let Some(deps) = self.reverse_dependents.get(&cur).cloned() {
                for dep in deps {
                    if let Some(sh) = self.sheets.get_mut(dep.table_idx as usize) {
                        if !sh.dirty_bits.is_dirty(dep.coord()) {
                            sh.dirty_bits.mark_dirty(dep.coord());
                            queue.push_back(dep);
                        }
                    }
                }
            }
        }
    }

    pub fn recalc_all(&mut self) -> Result<RecalcStats, BudgetViolation> {
        for sh in &mut self.sheets {
            for &coord in &sh.formula_coords {
                sh.dirty_bits.mark_dirty(coord);
            }
        }
        self.recalc_dirty()
    }

    pub fn recalc_dirty(&mut self) -> Result<RecalcStats, BudgetViolation> {
        if self.graph_dirty {
            self.rebuild_dependency_dag();
        }

        for &vnode in &self.volatile_nodes {
            if let Some(sh) = self.sheets.get_mut(vnode.table_idx as usize) {
                sh.dirty_bits.mark_dirty(vnode.coord());
            }
        }

        let mut bfs_seeds = VecDeque::new();
        for (t_idx, sh) in self.sheets.iter().enumerate() {
            for lin in sh.dirty_bits.collect_dirty_linear_indices() {
                let c = sh.dirty_bits.coord_from_linear(lin);
                bfs_seeds.push_back(WorkbookNodeId::new(t_idx as u16, c));
            }
        }

        while let Some(cur) = bfs_seeds.pop_front() {
            if let Some(deps) = self.reverse_dependents.get(&cur).cloned() {
                for dep in deps {
                    if let Some(sh) = self.sheets.get_mut(dep.table_idx as usize) {
                        if !sh.dirty_bits.is_dirty(dep.coord()) {
                            sh.dirty_bits.mark_dirty(dep.coord());
                            bfs_seeds.push_back(dep);
                        }
                    }
                }
            }
        }

        let mut total_formulas = 0usize;
        let mut dirty_formula_set = BTreeSet::new();
        for (t_idx, sh) in self.sheets.iter().enumerate() {
            total_formulas += sh.formula_coords.len();
            for &coord in &sh.formula_coords {
                if sh.dirty_bits.is_dirty(coord) {
                    dirty_formula_set.insert(WorkbookNodeId::new(t_idx as u16, coord));
                }
            }
        }

        if dirty_formula_set.is_empty() {
            for sh in &mut self.sheets {
                sh.dirty_bits.clear_all();
            }
            return Ok(RecalcStats {
                evaluated_cells: 0,
                skipped_clean_formula_cells: total_formulas,
                total_formula_cells: total_formulas,
                cycle_cells_detected: 0,
                bytecode_steps_executed: 0,
                generation: self.generation,
            });
        }

        let mut color: BTreeMap<WorkbookNodeId, u8> = BTreeMap::new();
        let mut in_cycle: BTreeSet<WorkbookNodeId> = BTreeSet::new();
        let mut topo_order: Vec<WorkbookNodeId> = Vec::with_capacity(dirty_formula_set.len());

        for &start_node in &dirty_formula_set {
            if !color.contains_key(&start_node) {
                dfs_topo_and_cycles(
                    start_node,
                    &dirty_formula_set,
                    &self.forward_precedents,
                    &mut color,
                    &mut in_cycle,
                    &mut topo_order,
                );
            }
        }

        self.generation += 1;
        let eval_gen = self.generation;
        let mut step_counter = 0usize;
        let mut evaluated_cells = 0usize;

        for &cnode in &in_cycle {
            if let Some(sh) = self.sheets.get_mut(cnode.table_idx as usize) {
                sh.clear_spill_children_of(cnode.coord());
                if let Some(idx) = sh.linear_index(cnode.coord()) {
                    sh.cells[idx].cached_value = CalcValue::Error(CalcError::Cycle);
                    sh.cells[idx].generation = eval_gen;
                }
            }
        }

        for node in topo_order {
            if in_cycle.contains(&node) {
                continue;
            }
            let t_idx = node.table_idx as usize;
            let coord = node.coord();
            let compiled_opt = self
                .sheets
                .get(t_idx)
                .and_then(|s| s.get_slot(coord))
                .and_then(|sl| sl.compiled.clone());

            let Some(compiled) = compiled_opt else {
                continue;
            };

            let depends_on_cycle = self
                .forward_precedents
                .get(&node)
                .map(|precs| precs.iter().any(|p| in_cycle.contains(p)))
                .unwrap_or(false);

            let result_val = if depends_on_cycle {
                CalcValue::Error(CalcError::Cycle)
            } else {
                let resolver = WorkbookResolver {
                    workbook: self,
                    current_table_idx: t_idx,
                };
                compiled.execute_checked(coord, &resolver, &mut step_counter, &self.budget)?
            };

            evaluated_cells += 1;
            self.commit_evaluated_value(t_idx, coord, result_val, eval_gen);
        }

        for sh in &mut self.sheets {
            sh.dirty_bits.clear_all();
        }

        let skipped = total_formulas.saturating_sub(evaluated_cells + in_cycle.len());
        Ok(RecalcStats {
            evaluated_cells,
            skipped_clean_formula_cells: skipped,
            total_formula_cells: total_formulas,
            cycle_cells_detected: in_cycle.len(),
            bytecode_steps_executed: step_counter,
            generation: eval_gen,
        })
    }

    fn commit_evaluated_value(
        &mut self,
        table_idx: usize,
        anchor: CellCoord,
        val: CalcValue,
        eval_gen: u64,
    ) {
        let mut newly_dirtied_spills = Vec::new();
        if let Some(sh) = self.sheets.get_mut(table_idx) {
            let old_spills = sh.clear_spill_children_of(anchor);
            newly_dirtied_spills.extend(old_spills);

            match &val {
                CalcValue::Array(mat) if mat.rows > 1 || mat.cols > 1 => {
                    let end_r = anchor.row.saturating_add((mat.rows as u32) - 1);
                    let end_c = anchor.col.saturating_add((mat.cols as u32) - 1);
                    let mut blocked = end_r >= sh.rows || end_c >= sh.cols;
                    if !blocked {
                        for dr in 0..(mat.rows as u32) {
                            for dc in 0..(mat.cols as u32) {
                                if dr == 0 && dc == 0 {
                                    continue;
                                }
                                let pt = CellCoord::new(anchor.row + dr, anchor.col + dc);
                                if let Some(sl) = sh.get_slot(pt) {
                                    if sl.is_user_occupied()
                                        || (sl.spilled_from.is_some()
                                            && sl.spilled_from != Some(anchor))
                                    {
                                        blocked = true;
                                        break;
                                    }
                                }
                            }
                            if blocked {
                                break;
                            }
                        }
                    }

                    if blocked {
                        if let Some(idx) = sh.linear_index(anchor) {
                            sh.cells[idx].cached_value = CalcValue::Error(CalcError::Value);
                            sh.cells[idx].generation = eval_gen;
                        }
                    } else {
                        if let Some(idx) = sh.linear_index(anchor) {
                            sh.cells[idx].cached_value = val.clone();
                            sh.cells[idx].generation = eval_gen;
                        }
                        for dr in 0..(mat.rows as u32) {
                            for dc in 0..(mat.cols as u32) {
                                if dr == 0 && dc == 0 {
                                    continue;
                                }
                                let pt = CellCoord::new(anchor.row + dr, anchor.col + dc);
                                if let Some(idx) = sh.linear_index(pt) {
                                    sh.cells[idx].cached_value =
                                        mat.get(dr as usize, dc as usize).clone();
                                    sh.cells[idx].spilled_from = Some(anchor);
                                    sh.cells[idx].generation = eval_gen;
                                    newly_dirtied_spills.push(pt);
                                }
                            }
                        }
                    }
                }
                _ => {
                    if let Some(idx) = sh.linear_index(anchor) {
                        sh.cells[idx].cached_value = val;
                        sh.cells[idx].generation = eval_gen;
                    }
                }
            }
        }
        let _ = newly_dirtied_spills;
    }
}

fn dfs_topo_and_cycles(
    node: WorkbookNodeId,
    dirty_set: &BTreeSet<WorkbookNodeId>,
    forward: &BTreeMap<WorkbookNodeId, Vec<WorkbookNodeId>>,
    color: &mut BTreeMap<WorkbookNodeId, u8>,
    in_cycle: &mut BTreeSet<WorkbookNodeId>,
    topo_order: &mut Vec<WorkbookNodeId>,
) {
    color.insert(node, 1);
    if let Some(precs) = forward.get(&node) {
        for &p in precs {
            if p == node {
                in_cycle.insert(node);
                continue;
            }
            if !dirty_set.contains(&p) && !forward.contains_key(&p) {
                continue;
            }
            match color.get(&p).copied().unwrap_or(0) {
                0 => {
                    if dirty_set.contains(&p) {
                        dfs_topo_and_cycles(p, dirty_set, forward, color, in_cycle, topo_order);
                        if in_cycle.contains(&p) {
                            in_cycle.insert(node);
                        }
                    }
                }
                1 => {
                    in_cycle.insert(p);
                    in_cycle.insert(node);
                }
                _ => {
                    if in_cycle.contains(&p) {
                        in_cycle.insert(node);
                    }
                }
            }
        }
    }
    color.insert(node, 2);
    topo_order.push(node);
}

struct WorkbookResolver<'a> {
    workbook: &'a CalcWorkbook,
    current_table_idx: usize,
}

impl<'a> WorkbookResolver<'a> {
    fn resolve_table_index(&self, table_name: Option<&str>) -> Option<usize> {
        match table_name {
            None => Some(self.current_table_idx),
            Some(name) => self.workbook.sheet_index(name),
        }
    }
}

impl<'a> CellResolver for WorkbookResolver<'a> {
    fn current_table_name(&self) -> &str {
        self.workbook
            .sheets
            .get(self.current_table_idx)
            .map(|s| s.name.as_str())
            .unwrap_or("")
    }

    fn table_dimensions(&self, table_name: Option<&str>) -> Option<(u32, u32)> {
        let idx = self.resolve_table_index(table_name)?;
        let sh = self.workbook.sheets.get(idx)?;
        Some((sh.rows, sh.cols))
    }

    fn resolve_cell(&self, table_name: Option<&str>, coord: CellCoord) -> CalcValue {
        let Some(idx) = self.resolve_table_index(table_name) else {
            return CalcValue::Error(CalcError::Ref);
        };
        let Some(sh) = self.workbook.sheets.get(idx) else {
            return CalcValue::Error(CalcError::Ref);
        };
        match sh.get_slot(coord) {
            Some(sl) => sl.cached_value.scalar(),
            None => CalcValue::Error(CalcError::Ref),
        }
    }

    fn epoch_serial_now(&self) -> f64 {
        self.workbook.epoch_serial_now
    }
}

/// Additive cross-table formula evaluation context supporting workbook sheets and an optional
/// external table fallback resolver without altering `1.x` frozen types.
#[doc(hidden)]
pub struct FormulaEvalContext<'a> {
    workbook: &'a CalcWorkbook,
    current_table_idx: usize,
    external_resolver: Option<&'a dyn CellResolver>,
}

impl<'a> FormulaEvalContext<'a> {
    /// Creates a formula evaluation context bound to `current_table_idx` in `workbook`.
    pub fn new(workbook: &'a CalcWorkbook, current_table_idx: usize) -> Self {
        Self {
            workbook,
            current_table_idx,
            external_resolver: None,
        }
    }

    /// Attaches a fallback `CellResolver` consulted when a cross-table reference names a table
    /// absent from the local workbook.
    pub fn with_external_resolver(mut self, resolver: &'a dyn CellResolver) -> Self {
        self.external_resolver = Some(resolver);
        self
    }

    /// Compiles and evaluates `formula` at `caller` under the workbook's `SecurityBudget`.
    pub fn eval_formula(
        &self,
        formula: &str,
        caller: CellCoord,
    ) -> Result<CalcValue, FormulaParseError> {
        let compiled = CompiledFormula::compile_str(formula, &self.workbook.budget)?;
        let mut steps = 0usize;
        Ok(compiled.execute(caller, self, &mut steps, &self.workbook.budget))
    }
}

impl<'a> CellResolver for FormulaEvalContext<'a> {
    fn current_table_name(&self) -> &str {
        self.workbook
            .sheets
            .get(self.current_table_idx)
            .map(|s| s.name.as_str())
            .unwrap_or("")
    }

    fn table_dimensions(&self, table_name: Option<&str>) -> Option<(u32, u32)> {
        let local_idx = match table_name {
            None => Some(self.current_table_idx),
            Some(name) => self.workbook.sheet_index(name),
        };
        if let Some(idx) = local_idx {
            if let Some(sh) = self.workbook.sheets.get(idx) {
                return Some((sh.rows, sh.cols));
            }
        }
        self.external_resolver
            .and_then(|ext| ext.table_dimensions(table_name))
    }

    fn resolve_cell(&self, table_name: Option<&str>, coord: CellCoord) -> CalcValue {
        let local_idx = match table_name {
            None => Some(self.current_table_idx),
            Some(name) => self.workbook.sheet_index(name),
        };
        if let Some(idx) = local_idx {
            if let Some(sh) = self.workbook.sheets.get(idx) {
                return match sh.get_slot(coord) {
                    Some(sl) => sl.cached_value.scalar(),
                    None => CalcValue::Error(CalcError::Ref),
                };
            }
        }
        if let Some(ext) = self.external_resolver {
            return ext.resolve_cell(table_name, coord);
        }
        CalcValue::Error(CalcError::Ref)
    }

    fn epoch_serial_now(&self) -> f64 {
        self.workbook.epoch_serial_now
    }
}
