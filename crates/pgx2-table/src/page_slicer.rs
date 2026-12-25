#![forbid(unsafe_code)]

use crate::bnc_v5::{
    BncControlWidget, BncEncodedRow, BncHorizAlign, BncTile256, BncV5CellRecord, BncVertAlign,
    Decimal128Payload, TableDataInterner, BNC_TILE_MAX_ROWS,
};
use crate::format_cond::{
    CellDataFormat, ColumnNumericSummary, ConditionalFormatRuleSet, FormattedCellDisplay,
};
use crate::merge_border::{
    resolve_grid_border_segments, BorderLineStyle, CellBorderBox, MergeCellRole,
    MergeConflictError, MergeOccupancyMap, MergeRegion,
};
use crate::sort_filter::{
    compute_body_row_sort_permutation, RowVisibilityBitset, SortColumnKey, TableFilterSpec,
};
use pgx2_calc::{
    parse_formula_ast, CalcError, CalcValue, CalcWorkbook, CellCoord, FormulaParseError,
    RecalcStats,
};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::WireError;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Constant `MAX_HEADER_FOOTER_COUNT` (MAX HEADER FOOTER COUNT).
pub const MAX_HEADER_FOOTER_COUNT: u32 = 5;

/// Computes or performs `snap_pt_to_ppi` in `page_slicer`.
#[inline]
pub fn snap_pt_to_ppi(pt: f32, ppi: u32) -> f32 {
    let eff_ppi = ppi.max(72) as f32;
    let px = (pt * eff_ppi / 72.0).round();
    px * 72.0 / eff_ppi
}

/// Represents `PackedTableBncArchive` (packed table bnc archive) in `page_slicer`.
#[derive(Debug, Clone)]
pub struct PackedTableBncArchive {
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub header_rows: u32,
    pub header_cols: u32,
    pub footer_rows: u32,
    pub repeat_header_rows: bool,
    pub freeze_header_cols: bool,
    pub col_widths_pt: Vec<f32>,
    pub row_heights_pt: Vec<f32>,
    pub tiles: Vec<BncTile256>,
    pub string_entries: Vec<(u32, String)>,
    pub formula_entries: Vec<(u32, String)>,
    pub format_entries: Vec<(u32, String)>,
    pub cond_rule_entries: Vec<(u32, String)>,
    pub border_entries: Vec<(u32, String)>,
    pub visibility_words: Vec<u64>,
}

/// Represents `TablePageSlice` (table page slice) in `page_slicer`.
#[derive(Debug, Clone, PartialEq)]
pub struct TablePageSlice {
    pub vertical_slice_index: usize,
    pub horizontal_slice_index: usize,
    pub visible_rows: Vec<u32>,
    pub visible_cols: Vec<u32>,
    pub repeated_header_row_count: usize,
    pub footer_row_count: usize,
    pub total_width_pt: f32,
    pub total_height_pt: f32,
}

/// Represents `TableSheetModel` (table sheet model) in `page_slicer`.
#[derive(Debug, Clone)]
pub struct TableSheetModel {
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub header_rows: u32,
    pub header_cols: u32,
    pub footer_rows: u32,
    pub repeat_header_rows: bool,
    pub freeze_header_cols: bool,
    pub col_widths_pt: Vec<f32>,
    pub row_heights_pt: Vec<f32>,
    pub cells: BTreeMap<CellCoord, BncV5CellRecord>,
    pub formulas: BTreeMap<CellCoord, String>,
    pub formats: BTreeMap<CellCoord, CellDataFormat>,
    pub cond_rules: BTreeMap<CellCoord, ConditionalFormatRuleSet>,
    pub borders: BTreeMap<CellCoord, CellBorderBox>,
    pub merges: MergeOccupancyMap,
    pub visibility: RowVisibilityBitset,
}

impl TableSheetModel {
    /// Creates a new `TableSheetModel` instance.
    pub fn new(
        name: impl Into<String>,
        rows: u32,
        cols: u32,
        budget: &SecurityBudget,
    ) -> Result<Self, BudgetViolation> {
        budget.check_table_cells(rows, cols)?;
        let r = rows.max(1);
        let c = cols.max(1);
        Ok(Self {
            name: name.into(),
            rows: r,
            cols: c,
            header_rows: 0,
            header_cols: 0,
            footer_rows: 0,
            repeat_header_rows: true,
            freeze_header_cols: false,
            col_widths_pt: vec![110.0; c as usize],
            row_heights_pt: vec![22.0; r as usize],
            cells: BTreeMap::new(),
            formulas: BTreeMap::new(),
            formats: BTreeMap::new(),
            cond_rules: BTreeMap::new(),
            borders: BTreeMap::new(),
            merges: MergeOccupancyMap::new(r, c),
            visibility: RowVisibilityBitset::new_all_visible(r),
        })
    }

    /// Executes `configure_headers_footers` on `TableSheetModel`.
    pub fn configure_headers_footers(
        &mut self,
        header_rows: u32,
        header_cols: u32,
        footer_rows: u32,
        repeat_header_rows: bool,
        freeze_header_cols: bool,
    ) {
        self.header_rows = header_rows.min(MAX_HEADER_FOOTER_COUNT).min(self.rows);
        self.header_cols = header_cols.min(MAX_HEADER_FOOTER_COUNT).min(self.cols);
        let max_f = self.rows.saturating_sub(self.header_rows);
        self.footer_rows = footer_rows.min(MAX_HEADER_FOOTER_COUNT).min(max_f);
        self.repeat_header_rows = repeat_header_rows;
        self.freeze_header_cols = freeze_header_cols;
    }

    /// Reads `TableSheetModel` via `get_record`.
    pub fn get_record(&self, coord: CellCoord) -> BncV5CellRecord {
        self.cells.get(&coord).cloned().unwrap_or_default()
    }

    /// Reads `TableSheetModel` via `get_value`.
    pub fn get_value(&self, coord: CellCoord) -> CalcValue {
        self.cells
            .get(&coord)
            .map(|r| r.value.clone())
            .unwrap_or(CalcValue::Empty)
    }

    /// Updates `TableSheetModel` via `set_cell_value`.
    pub fn set_cell_value(&mut self, coord: CellCoord, val: CalcValue) {
        if coord.row >= self.rows || coord.col >= self.cols {
            return;
        }
        self.formulas.remove(&coord);
        let entry = self.cells.entry(coord).or_default();
        entry.decimal128 = match &val {
            CalcValue::Number(n) => Decimal128Payload::from_f64_scaled(*n),
            _ => None,
        };
        if entry.horiz_align == BncHorizAlign::Auto
            && matches!(
                val,
                CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_)
            )
        {
            entry.horiz_align = BncHorizAlign::Right;
        }
        entry.value = val;
    }

    /// Updates `TableSheetModel` via `set_cell_formula`.
    pub fn set_cell_formula(
        &mut self,
        coord: CellCoord,
        raw_formula: impl Into<String>,
        budget: &SecurityBudget,
    ) -> Result<(), FormulaParseError> {
        if coord.row >= self.rows || coord.col >= self.cols {
            return Ok(());
        }
        let s = raw_formula.into();
        let _ = parse_formula_ast(&s, budget)?;
        let normalized = if s.trim_start().starts_with('=') {
            s.trim().to_string()
        } else {
            format!("={}", s.trim())
        };
        self.formulas.insert(coord, normalized);
        self.cells.entry(coord).or_default();
        Ok(())
    }

    /// Updates `TableSheetModel` via `set_cell_format`.
    pub fn set_cell_format(&mut self, coord: CellCoord, fmt: CellDataFormat) {
        if coord.row >= self.rows || coord.col >= self.cols {
            return;
        }
        if fmt == CellDataFormat::Checkbox {
            self.cells.entry(coord).or_default().widget = BncControlWidget::Checkbox;
        } else if let CellDataFormat::StarRating { max_stars } = fmt {
            self.cells.entry(coord).or_default().widget =
                BncControlWidget::StarRating { max_stars };
        }
        self.formats.insert(coord, fmt);
    }

    /// Updates `TableSheetModel` via `set_cell_conditional`.
    pub fn set_cell_conditional(&mut self, coord: CellCoord, rules: ConditionalFormatRuleSet) {
        if coord.row < self.rows && coord.col < self.cols {
            self.cond_rules.insert(coord, rules);
        }
    }

    /// Updates `TableSheetModel` via `set_cell_borders`.
    pub fn set_cell_borders(&mut self, coord: CellCoord, b: CellBorderBox) {
        if coord.row < self.rows && coord.col < self.cols {
            self.borders.insert(coord, b);
        }
    }

    /// Updates `TableSheetModel` via `set_cell_style`.
    #[allow(clippy::too_many_arguments)]
    pub fn set_cell_style(
        &mut self,
        coord: CellCoord,
        horiz_align: BncHorizAlign,
        vert_align: BncVertAlign,
        bold: bool,
        italic: bool,
        bg_rgba: Option<u32>,
        fg_rgba: Option<u32>,
    ) {
        if coord.row >= self.rows || coord.col >= self.cols {
            return;
        }
        let rec = self.cells.entry(coord).or_default();
        rec.horiz_align = horiz_align;
        rec.vert_align = vert_align;
        rec.bold = bold;
        rec.italic = italic;
        rec.bg_rgba = bg_rgba;
        rec.fg_rgba = fg_rgba;
        rec.shaded = bg_rgba.is_some();
    }

    /// Executes `add_merge_region` on `TableSheetModel`.
    pub fn add_merge_region(&mut self, region: MergeRegion) -> Result<(), MergeConflictError> {
        self.merges.add_merge(region)?;
        let origin = region.origin();
        let rec = self.cells.entry(origin).or_default();
        rec.row_span = region.row_span;
        rec.col_span = region.col_span;
        Ok(())
    }

    /// Executes `apply_filter` on `TableSheetModel`.
    pub fn apply_filter(&mut self, spec: &TableFilterSpec) {
        let cells_ref = &self.cells;
        self.visibility =
            spec.evaluate_visibility(self.rows, self.header_rows, self.footer_rows, |r, c| {
                cells_ref
                    .get(&CellCoord::new(r, c))
                    .map(|rec| rec.value.clone())
                    .unwrap_or(CalcValue::Empty)
            });
    }

    /// Executes `clear_filter` on `TableSheetModel`.
    pub fn clear_filter(&mut self) {
        self.visibility = RowVisibilityBitset::new_all_visible(self.rows);
    }

    /// Executes `sort_body_rows` on `TableSheetModel`.
    pub fn sort_body_rows(&mut self, keys: &[SortColumnKey], budget: &SecurityBudget) {
        if keys.is_empty() {
            return;
        }
        let cells_ref = &self.cells;
        let perm = compute_body_row_sort_permutation(
            self.rows,
            self.header_rows,
            self.footer_rows,
            keys,
            |r, c| {
                cells_ref
                    .get(&CellCoord::new(r, c))
                    .map(|rec| rec.value.clone())
                    .unwrap_or(CalcValue::Empty)
            },
        );

        let mut old_to_new: Vec<u32> = vec![0; self.rows as usize];
        for (new_r, &old_r) in perm.iter().enumerate() {
            old_to_new[old_r as usize] = new_r as u32;
        }

        let mut next_cells = BTreeMap::new();
        for (&coord, rec) in &self.cells {
            let nr = old_to_new[coord.row as usize];
            let mut cloned = rec.clone();
            cloned.row_span = 1;
            cloned.col_span = 1;
            next_cells.insert(CellCoord::new(nr, coord.col), cloned);
        }
        self.cells = next_cells;

        let mut next_formulas = BTreeMap::new();
        for (&coord, f_str) in &self.formulas {
            let nr = old_to_new[coord.row as usize];
            let dr = (nr as i32) - (coord.row as i32);
            let rewritten = if dr != 0 {
                parse_formula_ast(f_str, budget)
                    .map(|ast| ast.shift_references(dr, 0).format_canonical())
                    .unwrap_or_else(|_| f_str.clone())
            } else {
                f_str.clone()
            };
            next_formulas.insert(CellCoord::new(nr, coord.col), rewritten);
        }
        self.formulas = next_formulas;

        let mut next_formats = BTreeMap::new();
        for (&coord, fmt) in &self.formats {
            next_formats.insert(
                CellCoord::new(old_to_new[coord.row as usize], coord.col),
                fmt.clone(),
            );
        }
        self.formats = next_formats;

        let mut next_conds = BTreeMap::new();
        for (&coord, cr) in &self.cond_rules {
            next_conds.insert(
                CellCoord::new(old_to_new[coord.row as usize], coord.col),
                cr.clone(),
            );
        }
        self.cond_rules = next_conds;

        let mut next_borders = BTreeMap::new();
        for (&coord, b) in &self.borders {
            next_borders.insert(
                CellCoord::new(old_to_new[coord.row as usize], coord.col),
                *b,
            );
        }
        self.borders = next_borders;

        let mut next_heights = vec![22.0f32; self.rows as usize];
        for (new_r, &old_r) in perm.iter().enumerate() {
            next_heights[new_r] = self
                .row_heights_pt
                .get(old_r as usize)
                .copied()
                .unwrap_or(22.0);
        }
        self.row_heights_pt = next_heights;
        self.merges = MergeOccupancyMap::new(self.rows, self.cols);
    }

    /// Executes `pack_bnc_v5_tiles` on `TableSheetModel`.
    pub fn pack_bnc_v5_tiles(&self) -> PackedTableBncArchive {
        let mut string_interner = TableDataInterner::default();
        let mut formula_interner = TableDataInterner::default();
        let mut format_interner = TableDataInterner::default();
        let mut cond_interner = TableDataInterner::default();
        let mut border_interner = TableDataInterner::default();

        let tile_count = (self.rows as usize).div_ceil(BNC_TILE_MAX_ROWS);
        let mut tiles = Vec::with_capacity(tile_count.max(1));

        for tb in 0..tile_count.max(1) {
            let mut tile = BncTile256::new(tb as u32);
            let row_base = (tb * BNC_TILE_MAX_ROWS) as u32;
            let row_end = ((tb + 1) * BNC_TILE_MAX_ROWS).min(self.rows as usize) as u32;

            for r in row_base..row_end {
                let local_r = (r - row_base) as u8;
                let mut row_map: BTreeMap<u32, BncV5CellRecord> = BTreeMap::new();

                for c in 0..self.cols {
                    let coord = CellCoord::new(r, c);
                    let mut rec = self.cells.get(&coord).cloned().unwrap_or_default();
                    if let MergeCellRole::Origin { row_span, col_span } = self.merges.role_of(coord)
                    {
                        rec.row_span = row_span;
                        rec.col_span = col_span;
                    }
                    if let Some(f_str) = self.formulas.get(&coord) {
                        rec.formula_key = Some(formula_interner.intern(f_str));
                    }
                    if let Some(fmt) = self.formats.get(&coord) {
                        if *fmt != CellDataFormat::Automatic {
                            rec.format_key =
                                Some(format_interner.intern(&fmt.encode_spec_string()));
                        }
                    }
                    if let Some(cr) = self.cond_rules.get(&coord) {
                        if !cr.rules.is_empty() {
                            rec.cond_rule_key =
                                Some(cond_interner.intern(&cr.encode_spec_string()));
                        }
                    }
                    if let Some(bd) = self.borders.get(&coord) {
                        rec.border_key = Some(border_interner.intern(&bd.encode_spec_string()));
                    }
                    if !rec.is_trivially_empty() {
                        row_map.insert(c, rec);
                    }
                }

                if !row_map.is_empty() {
                    tile.encode_row_from_cells(local_r, self.cols, &row_map, &mut string_interner);
                }
            }
            tiles.push(tile);
        }

        PackedTableBncArchive {
            name: self.name.clone(),
            rows: self.rows,
            cols: self.cols,
            header_rows: self.header_rows,
            header_cols: self.header_cols,
            footer_rows: self.footer_rows,
            repeat_header_rows: self.repeat_header_rows,
            freeze_header_cols: self.freeze_header_cols,
            col_widths_pt: self.col_widths_pt.clone(),
            row_heights_pt: self.row_heights_pt.clone(),
            tiles,
            string_entries: string_interner.entries().to_vec(),
            formula_entries: formula_interner.entries().to_vec(),
            format_entries: format_interner.entries().to_vec(),
            cond_rule_entries: cond_interner.entries().to_vec(),
            border_entries: border_interner.entries().to_vec(),
            visibility_words: self.visibility.words_slice().to_vec(),
        }
    }

    /// Executes `unpack_bnc_v5_tiles` on `TableSheetModel`.
    pub fn unpack_bnc_v5_tiles(
        packed: &PackedTableBncArchive,
        budget: &SecurityBudget,
    ) -> Result<Self, BudgetViolation> {
        let mut sheet = Self::new(&packed.name, packed.rows, packed.cols, budget)?;
        sheet.configure_headers_footers(
            packed.header_rows,
            packed.header_cols,
            packed.footer_rows,
            packed.repeat_header_rows,
            packed.freeze_header_cols,
        );
        if packed.col_widths_pt.len() == (sheet.cols as usize) {
            sheet.col_widths_pt = packed.col_widths_pt.clone();
        }
        if packed.row_heights_pt.len() == (sheet.rows as usize) {
            sheet.row_heights_pt = packed.row_heights_pt.clone();
        }

        let str_map: BTreeMap<u32, String> = packed.string_entries.iter().cloned().collect();
        let formula_map: BTreeMap<u32, String> = packed.formula_entries.iter().cloned().collect();
        let format_map: BTreeMap<u32, String> = packed.format_entries.iter().cloned().collect();
        let cond_map: BTreeMap<u32, String> = packed.cond_rule_entries.iter().cloned().collect();
        let border_map: BTreeMap<u32, String> = packed.border_entries.iter().cloned().collect();
        let empty_rich = BTreeMap::new();

        for tile in &packed.tiles {
            let base_r = tile.tile_bucket * (BNC_TILE_MAX_ROWS as u32);
            for local_r in tile.row_occupancy.iter_occupied_rows() {
                let r = base_r + (local_r as u32);
                if r >= sheet.rows {
                    continue;
                }
                let Some(enc_row) = &tile.rows[local_r as usize] else {
                    continue;
                };
                for c in 0..sheet.cols {
                    let Some(cur) = enc_row.cursor_at_col(c as usize) else {
                        continue;
                    };
                    let rec = cur.decode_record(r < sheet.header_rows, &str_map, &empty_rich);
                    let coord = CellCoord::new(r, c);
                    if rec.row_span > 1 || rec.col_span > 1 {
                        let _ = sheet.merges.add_merge(MergeRegion::new(
                            r,
                            c,
                            rec.row_span,
                            rec.col_span,
                        ));
                    }
                    if let Some(fk) = rec.formula_key {
                        if let Some(f_str) = formula_map.get(&fk) {
                            sheet.formulas.insert(coord, f_str.clone());
                        }
                    }
                    if let Some(fmk) = rec.format_key {
                        if let Some(spec) = format_map.get(&fmk) {
                            sheet
                                .formats
                                .insert(coord, CellDataFormat::decode_spec_string(spec));
                        }
                    }
                    if let Some(ck) = rec.cond_rule_key {
                        if let Some(spec) = cond_map.get(&ck) {
                            sheet
                                .cond_rules
                                .insert(coord, ConditionalFormatRuleSet::decode_spec_string(spec));
                        }
                    }
                    if let Some(bk) = rec.border_key {
                        if let Some(spec) = border_map.get(&bk) {
                            sheet
                                .borders
                                .insert(coord, CellBorderBox::decode_spec_string(spec));
                        }
                    }
                    sheet.cells.insert(coord, rec);
                }
            }
        }

        if !packed.visibility_words.is_empty() {
            for r in 0..sheet.rows {
                let w = (r as usize) >> 6;
                let b = (r as usize) & 63;
                if let Some(&word) = packed.visibility_words.get(w) {
                    sheet.visibility.set_visible(r, ((word >> b) & 1) != 0);
                }
            }
        }

        Ok(sheet)
    }

    /// Executes `decode_wire_tile_rows` on `TableSheetModel`.
    pub fn decode_wire_tile_rows(
        &mut self,
        row_base: u32,
        wire_rows: &[&[u8]],
        strings: &BTreeMap<u32, String>,
        rich_texts: &BTreeMap<u32, String>,
    ) -> Result<(), WireError> {
        for rb in wire_rows {
            let enc = BncEncodedRow::from_wire_row_bytes(rb)?;
            let r = row_base + (enc.local_row as u32);
            if r >= self.rows {
                continue;
            }
            for c in 0..self.cols {
                if let Some(cur) = enc.cursor_at_col(c as usize) {
                    let rec = cur.decode_record(r < self.header_rows, strings, rich_texts);
                    let coord = CellCoord::new(r, c);
                    if rec.row_span > 1 || rec.col_span > 1 {
                        let _ = self.merges.add_merge(MergeRegion::new(
                            r,
                            c,
                            rec.row_span,
                            rec.col_span,
                        ));
                    }
                    self.cells.insert(coord, rec);
                }
            }
        }
        Ok(())
    }

    /// Executes `row_height_pt` on `TableSheetModel`.
    #[inline]
    pub fn row_height_pt(&self, row: u32) -> f32 {
        self.row_heights_pt
            .get(row as usize)
            .copied()
            .unwrap_or(22.0)
            .max(12.0)
    }

    /// Executes `col_width_pt` on `TableSheetModel`.
    #[inline]
    pub fn col_width_pt(&self, col: u32) -> f32 {
        self.col_widths_pt
            .get(col as usize)
            .copied()
            .unwrap_or(110.0)
            .max(16.0)
    }

    /// Executes `slice_across_pages` on `TableSheetModel`.
    pub fn slice_across_pages(
        &self,
        first_page_avail_h_pt: f32,
        next_page_avail_h_pt: f32,
        max_page_w_pt: f32,
    ) -> Vec<TablePageSlice> {
        let hdr_rows: Vec<u32> = (0..self.header_rows).collect();
        let hdr_h: f32 = hdr_rows.iter().map(|&r| self.row_height_pt(r)).sum();

        let body_start = self.header_rows;
        let body_end = self.rows.saturating_sub(self.footer_rows).max(body_start);
        let vis_body_rows = self
            .visibility
            .collect_visible_in_range(body_start, body_end);

        let ftr_rows: Vec<u32> = (body_end..self.rows).collect();
        let ftr_h: f32 = ftr_rows.iter().map(|&r| self.row_height_pt(r)).sum();

        let horiz_col_bands = self.compute_horizontal_col_bands(max_page_w_pt.max(72.0));

        let mut vertical_row_chunks: Vec<(Vec<u32>, usize, usize)> = Vec::new();
        let mut cursor = 0usize;
        let mut v_idx = 0usize;

        while cursor < vis_body_rows.len() || (v_idx == 0 && vis_body_rows.is_empty()) {
            let include_hdr = v_idx == 0 || self.repeat_header_rows;
            let page_hdr_h = if include_hdr { hdr_h } else { 0.0 };
            let page_budget = if v_idx == 0 {
                first_page_avail_h_pt.max(page_hdr_h + 24.0)
            } else {
                next_page_avail_h_pt.max(page_hdr_h + 24.0)
            };
            let body_budget = (page_budget - page_hdr_h).max(self.row_height_pt(body_start));

            let chunk_start = cursor;
            let mut acc_h = 0.0f32;
            while cursor < vis_body_rows.len() {
                let rh = self.row_height_pt(vis_body_rows[cursor]);
                if cursor > chunk_start && acc_h + rh > body_budget + 0.05 {
                    break;
                }
                acc_h += rh;
                cursor += 1;
            }

            if cursor < vis_body_rows.len() && cursor > chunk_start + 1 {
                let cut_row = vis_body_rows[cursor];
                if let Some(merge_origin_r) =
                    self.merges.earliest_origin_straddling_row_cut(cut_row)
                {
                    if let Some(rel_pos) = vis_body_rows[chunk_start..cursor]
                        .iter()
                        .position(|&r| r >= merge_origin_r)
                    {
                        if rel_pos > 0 {
                            cursor = chunk_start + rel_pos;
                        }
                    }
                }
            }

            let mut slice_rows = Vec::new();
            let rep_hdr_cnt = if include_hdr {
                slice_rows.extend_from_slice(&hdr_rows);
                hdr_rows.len()
            } else {
                0
            };
            slice_rows.extend_from_slice(&vis_body_rows[chunk_start..cursor]);

            vertical_row_chunks.push((slice_rows, rep_hdr_cnt, 0));
            v_idx += 1;
            if vis_body_rows.is_empty() {
                break;
            }
        }

        if !ftr_rows.is_empty() {
            let can_append = if let Some((last_rows, _, _)) = vertical_row_chunks.last() {
                let used_h: f32 = last_rows.iter().map(|&r| self.row_height_pt(r)).sum();
                let cap = if vertical_row_chunks.len() == 1 {
                    first_page_avail_h_pt
                } else {
                    next_page_avail_h_pt
                };
                used_h + ftr_h <= cap.max(used_h) + 0.05 || last_rows.len() <= hdr_rows.len()
            } else {
                false
            };

            if can_append {
                if let Some((last_rows, _, f_cnt)) = vertical_row_chunks.last_mut() {
                    last_rows.extend_from_slice(&ftr_rows);
                    *f_cnt = ftr_rows.len();
                }
            } else {
                let mut f_slice = Vec::new();
                let rep_hdr_cnt = if self.repeat_header_rows {
                    f_slice.extend_from_slice(&hdr_rows);
                    hdr_rows.len()
                } else {
                    0
                };
                f_slice.extend_from_slice(&ftr_rows);
                vertical_row_chunks.push((f_slice, rep_hdr_cnt, ftr_rows.len()));
            }
        }

        let mut all_slices =
            Vec::with_capacity(vertical_row_chunks.len() * horiz_col_bands.len().max(1));
        for (vi, (v_rows, hdr_cnt, ftr_cnt)) in vertical_row_chunks.iter().enumerate() {
            let total_h: f32 = v_rows.iter().map(|&r| self.row_height_pt(r)).sum();
            for (hi, v_cols) in horiz_col_bands.iter().enumerate() {
                let total_w: f32 = v_cols.iter().map(|&c| self.col_width_pt(c)).sum();
                all_slices.push(TablePageSlice {
                    vertical_slice_index: vi,
                    horizontal_slice_index: hi,
                    visible_rows: v_rows.clone(),
                    visible_cols: v_cols.clone(),
                    repeated_header_row_count: *hdr_cnt,
                    footer_row_count: *ftr_cnt,
                    total_width_pt: total_w,
                    total_height_pt: total_h,
                });
            }
        }
        all_slices
    }

    fn compute_horizontal_col_bands(&self, max_w_pt: f32) -> Vec<Vec<u32>> {
        let frozen_cols: Vec<u32> = if self.freeze_header_cols {
            (0..self.header_cols).collect()
        } else {
            Vec::new()
        };
        let frozen_w: f32 = frozen_cols.iter().map(|&c| self.col_width_pt(c)).sum();
        let start_col = frozen_cols.len() as u32;
        if start_col >= self.cols {
            return vec![(0..self.cols).collect()];
        }

        let mut bands = Vec::new();
        let mut cur_c = start_col;
        while cur_c < self.cols {
            let mut band = frozen_cols.clone();
            let mut acc_w = frozen_w;
            let band_first = cur_c;
            while cur_c < self.cols {
                let cw = self.col_width_pt(cur_c);
                if cur_c > band_first && acc_w + cw > max_w_pt + 0.05 {
                    break;
                }
                band.push(cur_c);
                acc_w += cw;
                cur_c += 1;
            }
            bands.push(band);
        }
        if bands.is_empty() {
            bands.push((0..self.cols).collect());
        }
        bands
    }

    /// Executes `column_summaries` on `TableSheetModel`.
    pub fn column_summaries(&self) -> Vec<ColumnNumericSummary> {
        let body_start = self.header_rows;
        let body_end = self.rows.saturating_sub(self.footer_rows).max(body_start);
        let mut summaries = Vec::with_capacity(self.cols as usize);
        for c in 0..self.cols {
            let mut vals = Vec::new();
            for r in body_start..body_end {
                if self.visibility.is_visible(r) {
                    if let Some(rec) = self.cells.get(&CellCoord::new(r, c)) {
                        vals.push(rec.value.clone());
                    }
                }
            }
            summaries.push(ColumnNumericSummary::from_column_values(&vals));
        }
        summaries
    }

    /// Executes `formatted_display_at` on `TableSheetModel`.
    pub fn formatted_display_at(
        &self,
        coord: CellCoord,
        col_summaries: Option<&[ColumnNumericSummary]>,
    ) -> FormattedCellDisplay {
        let rec = self.get_record(coord);
        let fmt = self
            .formats
            .get(&coord)
            .cloned()
            .unwrap_or(match rec.widget {
                BncControlWidget::Checkbox => CellDataFormat::Checkbox,
                BncControlWidget::StarRating { max_stars } => {
                    CellDataFormat::StarRating { max_stars }
                }
                _ => CellDataFormat::Automatic,
            });
        let mut disp = fmt.format_value(&rec.value);
        if let Some(cr) = self.cond_rules.get(&coord) {
            let summary_opt = col_summaries.and_then(|s| s.get(coord.col as usize));
            cr.apply_to_display(&rec.value, summary_opt, &mut disp);
        }
        disp
    }

    /// Executes `render_slice_svg` on `TableSheetModel`.
    pub fn render_slice_svg(
        &self,
        slice: &TablePageSlice,
        origin_x_pt: f32,
        origin_y_pt: f32,
        ppi: u32,
    ) -> String {
        let nr = slice.visible_rows.len();
        let nc = slice.visible_cols.len();
        if nr == 0 || nc == 0 {
            return String::new();
        }

        let mut row_y = Vec::with_capacity(nr + 1);
        let mut acc_y = origin_y_pt;
        row_y.push(snap_pt_to_ppi(acc_y, ppi));
        for &r in &slice.visible_rows {
            acc_y += self.row_height_pt(r);
            row_y.push(snap_pt_to_ppi(acc_y, ppi));
        }

        let mut col_x = Vec::with_capacity(nc + 1);
        let mut acc_x = origin_x_pt;
        col_x.push(snap_pt_to_ppi(acc_x, ppi));
        for &c in &slice.visible_cols {
            acc_x += self.col_width_pt(c);
            col_x.push(snap_pt_to_ppi(acc_x, ppi));
        }

        let summaries = self.column_summaries();
        let mut svg = String::with_capacity(nr * nc * 160);
        let _ = writeln!(
            svg,
            "  <g class=\"pgx2-table-slice\" data-table=\"{}\" data-vslice=\"{}\" data-hslice=\"{}\">",
            escape_svg_attr(&self.name),
            slice.vertical_slice_index,
            slice.horizontal_slice_index
        );

        for (ri, &row) in slice.visible_rows.iter().enumerate() {
            for (ci, &col) in slice.visible_cols.iter().enumerate() {
                let coord = CellCoord::new(row, col);
                let (end_ri, end_ci, draw_coord) = match self.merges.role_of(coord) {
                    MergeCellRole::Unmerged => (ri, ci, coord),
                    MergeCellRole::Origin { row_span, col_span } => {
                        let max_r = row + (row_span as u32) - 1;
                        let max_c = col + (col_span as u32) - 1;
                        let eri = slice
                            .visible_rows
                            .iter()
                            .enumerate()
                            .skip(ri)
                            .take_while(|(_, &vr)| vr <= max_r)
                            .map(|(idx, _)| idx)
                            .last()
                            .unwrap_or(ri);
                        let eci = slice
                            .visible_cols
                            .iter()
                            .enumerate()
                            .skip(ci)
                            .take_while(|(_, &vc)| vc <= max_c)
                            .map(|(idx, _)| idx)
                            .last()
                            .unwrap_or(ci);
                        (eri, eci, coord)
                    }
                    MergeCellRole::CoveredBy { origin } => {
                        let origin_in_slice = slice.visible_rows[..=ri].contains(&origin.row)
                            && slice.visible_cols[..=ci].contains(&origin.col);
                        if origin_in_slice {
                            continue;
                        }
                        let reg = self
                            .merges
                            .region_for_cell(coord)
                            .unwrap_or(MergeRegion::new(row, col, 1, 1));
                        let is_first_vis_r = ri == 0 || slice.visible_rows[ri - 1] < reg.start_row;
                        let is_first_vis_c = ci == 0 || slice.visible_cols[ci - 1] < reg.start_col;
                        if !is_first_vis_r || !is_first_vis_c {
                            continue;
                        }
                        let eri = slice
                            .visible_rows
                            .iter()
                            .enumerate()
                            .skip(ri)
                            .take_while(|(_, &vr)| vr <= reg.end_row_inclusive())
                            .map(|(idx, _)| idx)
                            .last()
                            .unwrap_or(ri);
                        let eci = slice
                            .visible_cols
                            .iter()
                            .enumerate()
                            .skip(ci)
                            .take_while(|(_, &vc)| vc <= reg.end_col_inclusive())
                            .map(|(idx, _)| idx)
                            .last()
                            .unwrap_or(ci);
                        (eri, eci, origin)
                    }
                };

                let x = col_x[ci];
                let y = row_y[ri];
                let w = (col_x[end_ci + 1] - x).max(1.0);
                let h = (row_y[end_ri + 1] - y).max(1.0);

                let rec = self.get_record(draw_coord);
                let disp = self.formatted_display_at(draw_coord, Some(&summaries));

                let is_hdr = draw_coord.row < self.header_rows || draw_coord.col < self.header_cols;
                let is_ftr = draw_coord.row >= self.rows.saturating_sub(self.footer_rows)
                    && self.footer_rows > 0;

                let bg_opt = disp
                    .override_bg_rgba
                    .or(rec.bg_rgba)
                    .or(if is_hdr || rec.shaded {
                        Some(0xF1F5_F9FF)
                    } else if is_ftr {
                        Some(0xF8FA_FCFF)
                    } else {
                        Some(0xFFFF_FFFF)
                    });

                if let Some(bg) = bg_opt {
                    let _ = writeln!(
                        svg,
                        "    <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\"/>",
                        x,
                        y,
                        w,
                        h,
                        rgba_to_svg_hex(bg)
                    );
                }

                if !disp.text.is_empty() {
                    let bold = disp.override_bold.unwrap_or(rec.bold || is_hdr || is_ftr);
                    let italic = disp.override_italic.unwrap_or(rec.italic);
                    let fg = disp.override_fg_rgba.or(rec.fg_rgba).unwrap_or(0x0F17_2AFF);

                    let align = if rec.horiz_align == BncHorizAlign::Auto {
                        if matches!(
                            rec.value.scalar(),
                            CalcValue::Number(_)
                                | CalcValue::DateSerial(_)
                                | CalcValue::DurationSec(_)
                        ) {
                            BncHorizAlign::Right
                        } else {
                            BncHorizAlign::Left
                        }
                    } else {
                        rec.horiz_align
                    };

                    let (tx, anchor) = match align {
                        BncHorizAlign::Left | BncHorizAlign::Auto => (x + 5.0, "start"),
                        BncHorizAlign::Center => (x + w * 0.5, "middle"),
                        BncHorizAlign::Right => (x + w - 5.0, "end"),
                    };
                    let ty = match rec.vert_align {
                        BncVertAlign::Top => y + 13.0,
                        BncVertAlign::Middle => y + h * 0.5 + 3.8,
                        BncVertAlign::Bottom => y + h - 4.5,
                    };

                    let _ = writeln!(
                        svg,
                        "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"{}\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"10.0\" font-weight=\"{}\" font-style=\"{}\" fill=\"{}\">{}</text>",
                        snap_pt_to_ppi(tx, ppi),
                        snap_pt_to_ppi(ty, ppi),
                        anchor,
                        if bold { "600" } else { "400" },
                        if italic { "italic" } else { "normal" },
                        rgba_to_svg_hex(fg),
                        escape_svg_attr(&disp.text)
                    );
                }
            }
        }

        let border_segs = resolve_grid_border_segments(
            &slice.visible_rows,
            &slice.visible_cols,
            &row_y,
            &col_x,
            self.header_rows,
            &self.merges,
            &self.borders,
        );

        for seg in border_segs {
            let color = rgba_to_svg_hex(seg.stroke.rgba);
            let x1 = snap_pt_to_ppi(seg.x1_pt, ppi);
            let y1 = snap_pt_to_ppi(seg.y1_pt, ppi);
            let x2 = snap_pt_to_ppi(seg.x2_pt, ppi);
            let y2 = snap_pt_to_ppi(seg.y2_pt, ppi);
            match seg.stroke.style {
                BorderLineStyle::None => {}
                BorderLineStyle::Double => {
                    let is_horiz = (y1 - y2).abs() < 0.05;
                    let gap = (seg.stroke.width_pt * 0.45).max(0.75);
                    let sub_w = (seg.stroke.width_pt * 0.35).max(0.5);
                    if is_horiz {
                        let _ = writeln!(
                            svg,
                            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                            x1, y1 - gap, x2, y2 - gap, color, sub_w
                        );
                        let _ = writeln!(
                            svg,
                            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                            x1, y1 + gap, x2, y2 + gap, color, sub_w
                        );
                    } else {
                        let _ = writeln!(
                            svg,
                            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                            x1 - gap, y1, x2 - gap, y2, color, sub_w
                        );
                        let _ = writeln!(
                            svg,
                            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                            x1 + gap, y1, x2 + gap, y2, color, sub_w
                        );
                    }
                }
                BorderLineStyle::Dashed => {
                    let _ = writeln!(
                        svg,
                        "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-dasharray=\"4,2\"/>",
                        x1, y1, x2, y2, color, seg.stroke.width_pt
                    );
                }
                BorderLineStyle::Dotted => {
                    let _ = writeln!(
                        svg,
                        "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.5,1.5\"/>",
                        x1, y1, x2, y2, color, seg.stroke.width_pt
                    );
                }
                BorderLineStyle::Hairline | BorderLineStyle::Solid => {
                    let w = if seg.stroke.style == BorderLineStyle::Hairline {
                        seg.stroke.width_pt.min(0.4)
                    } else {
                        seg.stroke.width_pt
                    };
                    let _ = writeln!(
                        svg,
                        "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                        x1, y1, x2, y2, color, w
                    );
                }
            }
        }

        svg.push_str("  </g>\n");
        svg
    }
}

/// Computes or performs `evaluate_tables_with_calc_dag` in `page_slicer`.
pub fn evaluate_tables_with_calc_dag(
    tables: &mut [TableSheetModel],
    budget: &SecurityBudget,
) -> Result<RecalcStats, FormulaParseError> {
    let mut wb = CalcWorkbook::new(*budget);
    for tbl in tables.iter() {
        let idx = wb.add_sheet(&tbl.name, tbl.rows, tbl.cols)?;
        for (&coord, rec) in &tbl.cells {
            if !tbl.formulas.contains_key(&coord) && !matches!(rec.value, CalcValue::Empty) {
                wb.set_value(idx, coord, rec.value.clone());
            }
        }
        for (&coord, f_str) in &tbl.formulas {
            wb.set_formula(idx, coord, f_str)?;
        }
    }

    let stats = wb.recalc_all()?;
    for (t_idx, tbl) in tables.iter_mut().enumerate() {
        let Some(sh) = wb.sheets.get(t_idx) else {
            continue;
        };
        for r in 0..tbl.rows {
            for c in 0..tbl.cols {
                let coord = CellCoord::new(r, c);
                if let Some(slot) = sh.get_slot(coord) {
                    if tbl.formulas.contains_key(&coord) || slot.spilled_from.is_some() {
                        let rec = tbl.cells.entry(coord).or_default();
                        rec.value = slot.cached_value.scalar();
                        rec.decimal128 = match &rec.value {
                            CalcValue::Number(n) => Decimal128Payload::from_f64_scaled(*n),
                            _ => None,
                        };
                    }
                }
            }
        }
    }
    let _ = CalcError::Null;
    Ok(stats)
}

fn rgba_to_svg_hex(rgba: u32) -> String {
    format!("#{:06X}", (rgba >> 8) & 0xFF_FFFF)
}

fn escape_svg_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
