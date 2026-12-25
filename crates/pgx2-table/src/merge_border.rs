#![forbid(unsafe_code)]

use pgx2_calc::CellCoord;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Represents `MergeRegion` (merge region) in `merge_border`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MergeRegion {
    pub start_row: u32,
    pub start_col: u32,
    pub row_span: u16,
    pub col_span: u16,
}

impl MergeRegion {
    /// Creates a new `MergeRegion` instance.
    pub const fn new(start_row: u32, start_col: u32, row_span: u16, col_span: u16) -> Self {
        Self {
            start_row,
            start_col,
            row_span: if row_span == 0 { 1 } else { row_span },
            col_span: if col_span == 0 { 1 } else { col_span },
        }
    }

    /// Executes `origin` on `MergeRegion`.
    #[inline]
    pub const fn origin(&self) -> CellCoord {
        CellCoord::new(self.start_row, self.start_col)
    }

    /// Executes `end_row_inclusive` on `MergeRegion`.
    #[inline]
    pub const fn end_row_inclusive(&self) -> u32 {
        self.start_row + (self.row_span as u32) - 1
    }

    /// Executes `end_col_inclusive` on `MergeRegion`.
    #[inline]
    pub const fn end_col_inclusive(&self) -> u32 {
        self.start_col + (self.col_span as u32) - 1
    }

    /// Returns whether `MergeRegion` satisfies `is_trivial`.
    #[inline]
    pub const fn is_trivial(&self) -> bool {
        self.row_span <= 1 && self.col_span <= 1
    }

    /// Executes `contains` on `MergeRegion`.
    #[inline]
    pub const fn contains(&self, coord: CellCoord) -> bool {
        coord.row >= self.start_row
            && coord.row <= self.end_row_inclusive()
            && coord.col >= self.start_col
            && coord.col <= self.end_col_inclusive()
    }
}

/// Enumerates `MergeCellRole` variants for `merge_border`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeCellRole {
    Unmerged,
    Origin { row_span: u16, col_span: u16 },
    CoveredBy { origin: CellCoord },
}

/// Enumerates `MergeConflictError` variants for `merge_border`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeConflictError {
    OutOfBounds {
        region: MergeRegion,
        sheet_rows: u32,
        sheet_cols: u32,
    },
    OverlappingRegion {
        requested: MergeRegion,
        conflict_at: CellCoord,
    },
}

impl std::fmt::Display for MergeConflictError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MergeConflictError::OutOfBounds {
                region,
                sheet_rows,
                sheet_cols,
            } => write!(
                f,
                "merge region {:?} exceeds sheet bounds {}x{}",
                region, sheet_rows, sheet_cols
            ),
            MergeConflictError::OverlappingRegion {
                requested,
                conflict_at,
            } => write!(
                f,
                "merge region {:?} overlaps existing merge at {:?}",
                requested, conflict_at
            ),
        }
    }
}

impl std::error::Error for MergeConflictError {}

/// Represents `MergeOccupancyMap` (merge occupancy map) in `merge_border`.
#[derive(Debug, Clone)]
pub struct MergeOccupancyMap {
    rows: u32,
    cols: u32,
    occupied_words: Vec<u64>,
    regions_by_origin: BTreeMap<CellCoord, MergeRegion>,
    covered_to_origin: BTreeMap<CellCoord, CellCoord>,
}

impl MergeOccupancyMap {
    /// Creates a new `MergeOccupancyMap` instance.
    pub fn new(rows: u32, cols: u32) -> Self {
        let total = (rows as usize).saturating_mul(cols as usize);
        Self {
            rows,
            cols,
            occupied_words: vec![0u64; total.div_ceil(64)],
            regions_by_origin: BTreeMap::new(),
            covered_to_origin: BTreeMap::new(),
        }
    }

    #[inline]
    fn bit_pos(&self, coord: CellCoord) -> Option<(usize, u64)> {
        if coord.row >= self.rows || coord.col >= self.cols {
            return None;
        }
        let lin = (coord.row as usize) * (self.cols as usize) + (coord.col as usize);
        Some((lin >> 6, 1u64 << (lin & 63)))
    }

    #[inline]
    fn is_occupied(&self, coord: CellCoord) -> bool {
        self.bit_pos(coord)
            .is_some_and(|(w, m)| (self.occupied_words[w] & m) != 0)
    }

    /// Executes `add_merge` on `MergeOccupancyMap`.
    pub fn add_merge(&mut self, region: MergeRegion) -> Result<(), MergeConflictError> {
        if region.is_trivial() {
            return Ok(());
        }
        if region.end_row_inclusive() >= self.rows || region.end_col_inclusive() >= self.cols {
            return Err(MergeConflictError::OutOfBounds {
                region,
                sheet_rows: self.rows,
                sheet_cols: self.cols,
            });
        }

        for r in region.start_row..=region.end_row_inclusive() {
            for c in region.start_col..=region.end_col_inclusive() {
                let pt = CellCoord::new(r, c);
                if self.is_occupied(pt) {
                    return Err(MergeConflictError::OverlappingRegion {
                        requested: region,
                        conflict_at: pt,
                    });
                }
            }
        }

        let origin = region.origin();
        for r in region.start_row..=region.end_row_inclusive() {
            for c in region.start_col..=region.end_col_inclusive() {
                let pt = CellCoord::new(r, c);
                if let Some((w, m)) = self.bit_pos(pt) {
                    self.occupied_words[w] |= m;
                }
                if pt != origin {
                    self.covered_to_origin.insert(pt, origin);
                }
            }
        }
        self.regions_by_origin.insert(origin, region);
        Ok(())
    }

    /// Executes `remove_merge_at` on `MergeOccupancyMap`.
    pub fn remove_merge_at(&mut self, coord: CellCoord) -> Option<MergeRegion> {
        let origin = if self.regions_by_origin.contains_key(&coord) {
            coord
        } else {
            *self.covered_to_origin.get(&coord)?
        };
        let region = self.regions_by_origin.remove(&origin)?;
        for r in region.start_row..=region.end_row_inclusive() {
            for c in region.start_col..=region.end_col_inclusive() {
                let pt = CellCoord::new(r, c);
                if let Some((w, m)) = self.bit_pos(pt) {
                    self.occupied_words[w] &= !m;
                }
                self.covered_to_origin.remove(&pt);
            }
        }
        Some(region)
    }

    /// Executes `role_of` on `MergeOccupancyMap`.
    pub fn role_of(&self, coord: CellCoord) -> MergeCellRole {
        if let Some(reg) = self.regions_by_origin.get(&coord) {
            return MergeCellRole::Origin {
                row_span: reg.row_span,
                col_span: reg.col_span,
            };
        }
        if let Some(&orig) = self.covered_to_origin.get(&coord) {
            return MergeCellRole::CoveredBy { origin: orig };
        }
        MergeCellRole::Unmerged
    }

    /// Executes `region_for_cell` on `MergeOccupancyMap`.
    pub fn region_for_cell(&self, coord: CellCoord) -> Option<MergeRegion> {
        match self.role_of(coord) {
            MergeCellRole::Unmerged => None,
            MergeCellRole::Origin { .. } => self.regions_by_origin.get(&coord).copied(),
            MergeCellRole::CoveredBy { origin } => self.regions_by_origin.get(&origin).copied(),
        }
    }

    /// Executes `regions` on `MergeOccupancyMap`.
    pub fn regions(&self) -> Vec<MergeRegion> {
        self.regions_by_origin.values().copied().collect()
    }

    /// Executes `earliest_origin_straddling_row_cut` on `MergeOccupancyMap`.
    pub fn earliest_origin_straddling_row_cut(&self, cut_before_row: u32) -> Option<u32> {
        let mut earliest: Option<u32> = None;
        for reg in self.regions_by_origin.values() {
            if reg.start_row < cut_before_row && reg.end_row_inclusive() >= cut_before_row {
                earliest = Some(match earliest {
                    Some(prev) => prev.min(reg.start_row),
                    None => reg.start_row,
                });
            }
        }
        earliest
    }

    /// Returns whether `MergeOccupancyMap` satisfies `has_interior_horizontal_edge`.
    pub fn has_interior_horizontal_edge(&self, top_row: u32, col: u32) -> bool {
        let top_cell = CellCoord::new(top_row, col);
        let bot_cell = CellCoord::new(top_row + 1, col);
        match (
            self.region_for_cell(top_cell),
            self.region_for_cell(bot_cell),
        ) {
            (Some(ra), Some(rb)) => ra == rb,
            _ => false,
        }
    }

    /// Returns whether `MergeOccupancyMap` satisfies `has_interior_vertical_edge`.
    pub fn has_interior_vertical_edge(&self, row: u32, left_col: u32) -> bool {
        let left_cell = CellCoord::new(row, left_col);
        let right_cell = CellCoord::new(row, left_col + 1);
        match (
            self.region_for_cell(left_cell),
            self.region_for_cell(right_cell),
        ) {
            (Some(ra), Some(rb)) => ra == rb,
            _ => false,
        }
    }
}

/// Enumerates `BorderLineStyle` variants for `merge_border`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum BorderLineStyle {
    #[default]
    None = 0,
    Hairline = 1,
    Dotted = 2,
    Dashed = 3,
    Solid = 4,
    Double = 5,
}

impl BorderLineStyle {
    /// Executes `code_char` on `BorderLineStyle`.
    pub const fn code_char(self) -> char {
        match self {
            BorderLineStyle::None => 'N',
            BorderLineStyle::Hairline => 'H',
            BorderLineStyle::Dotted => 'T',
            BorderLineStyle::Dashed => 'A',
            BorderLineStyle::Solid => 'S',
            BorderLineStyle::Double => 'D',
        }
    }

    /// Constructs `BorderLineStyle` via `from_code_char`.
    pub const fn from_code_char(c: char) -> Self {
        match c {
            'N' => BorderLineStyle::None,
            'H' => BorderLineStyle::Hairline,
            'T' => BorderLineStyle::Dotted,
            'A' => BorderLineStyle::Dashed,
            'S' => BorderLineStyle::Solid,
            'D' => BorderLineStyle::Double,
            _ => BorderLineStyle::Solid,
        }
    }
}

/// Represents `BorderStroke` (border stroke) in `merge_border`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderStroke {
    pub style: BorderLineStyle,
    pub width_pt: f32,
    pub rgba: u32,
}

impl BorderStroke {
    /// Executes `solid` on `BorderStroke`.
    pub const fn solid(width_pt: f32, rgba: u32) -> Self {
        Self {
            style: BorderLineStyle::Solid,
            width_pt,
            rgba,
        }
    }

    /// Executes `double` on `BorderStroke`.
    pub const fn double(width_pt: f32, rgba: u32) -> Self {
        Self {
            style: BorderLineStyle::Double,
            width_pt,
            rgba,
        }
    }

    /// Executes `dashed` on `BorderStroke`.
    pub const fn dashed(width_pt: f32, rgba: u32) -> Self {
        Self {
            style: BorderLineStyle::Dashed,
            width_pt,
            rgba,
        }
    }

    /// Executes `none` on `BorderStroke`.
    pub const fn none() -> Self {
        Self {
            style: BorderLineStyle::None,
            width_pt: 0.0,
            rgba: 0,
        }
    }

    /// Executes `default_gridline` on `BorderStroke`.
    pub fn default_gridline() -> Self {
        Self {
            style: BorderLineStyle::Solid,
            width_pt: 0.5,
            rgba: 0xCBD5_E1FF,
        }
    }

    /// Executes `header_bottom_rule` on `BorderStroke`.
    pub fn header_bottom_rule() -> Self {
        Self {
            style: BorderLineStyle::Solid,
            width_pt: 1.25,
            rgba: 0x3341_55FF,
        }
    }

    fn encode_token(self) -> String {
        format!(
            "{}:{:.2}:{:08X}",
            self.style.code_char(),
            self.width_pt,
            self.rgba
        )
    }

    fn decode_token(tok: &str) -> Option<Self> {
        if tok.is_empty() || tok == "_" {
            return None;
        }
        let parts: Vec<&str> = tok.split(':').collect();
        if parts.len() < 3 {
            return None;
        }
        let style = BorderLineStyle::from_code_char(parts[0].chars().next()?);
        let width_pt: f32 = parts[1].parse().ok()?;
        let rgba = u32::from_str_radix(parts[2], 16).ok()?;
        Some(Self {
            style,
            width_pt,
            rgba,
        })
    }
}

/// Represents `CellBorderBox` (cell border box) in `merge_border`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellBorderBox {
    pub top: Option<BorderStroke>,
    pub right: Option<BorderStroke>,
    pub bottom: Option<BorderStroke>,
    pub left: Option<BorderStroke>,
}

impl CellBorderBox {
    /// Executes `all` on `CellBorderBox`.
    pub const fn all(stroke: BorderStroke) -> Self {
        Self {
            top: Some(stroke),
            right: Some(stroke),
            bottom: Some(stroke),
            left: Some(stroke),
        }
    }

    /// Executes `encode_spec_string` on `CellBorderBox`.
    pub fn encode_spec_string(&self) -> String {
        let fmt_opt = |o: Option<BorderStroke>| -> String {
            o.map(|s| s.encode_token())
                .unwrap_or_else(|| "_".to_string())
        };
        format!(
            "{}|{}|{}|{}",
            fmt_opt(self.top),
            fmt_opt(self.right),
            fmt_opt(self.bottom),
            fmt_opt(self.left)
        )
    }

    /// Executes `decode_spec_string` on `CellBorderBox`.
    pub fn decode_spec_string(spec: &str) -> Self {
        let parts: Vec<&str> = spec.split('|').collect();
        if parts.len() < 4 {
            return Self::default();
        }
        Self {
            top: BorderStroke::decode_token(parts[0]),
            right: BorderStroke::decode_token(parts[1]),
            bottom: BorderStroke::decode_token(parts[2]),
            left: BorderStroke::decode_token(parts[3]),
        }
    }
}

/// Computes or performs `collapse_priority_winner` in `merge_border`.
pub fn collapse_priority_winner(a: BorderStroke, b: BorderStroke) -> BorderStroke {
    if a.style == BorderLineStyle::None {
        return b;
    }
    if b.style == BorderLineStyle::None {
        return a;
    }
    let w_diff = a.width_pt - b.width_pt;
    if w_diff.abs() > 1e-4 {
        return if w_diff > 0.0 { a } else { b };
    }
    match a.style.cmp(&b.style) {
        Ordering::Greater => return a,
        Ordering::Less => return b,
        Ordering::Equal => {}
    }
    let lum = |rgba: u32| -> u32 {
        let r = (rgba >> 24) & 0xFF;
        let g = (rgba >> 16) & 0xFF;
        let bl = (rgba >> 8) & 0xFF;
        r * 299 + g * 587 + bl * 114
    };
    if lum(a.rgba) <= lum(b.rgba) {
        a
    } else {
        b
    }
}

/// Represents `ResolvedLineSegment` (resolved line segment) in `merge_border`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedLineSegment {
    pub x1_pt: f32,
    pub y1_pt: f32,
    pub x2_pt: f32,
    pub y2_pt: f32,
    pub stroke: BorderStroke,
}

/// Computes or performs `resolve_grid_border_segments` in `merge_border`.
pub fn resolve_grid_border_segments(
    visible_rows: &[u32],
    visible_cols: &[u32],
    row_y_offsets_pt: &[f32],
    col_x_offsets_pt: &[f32],
    header_rows: u32,
    merges: &MergeOccupancyMap,
    cell_borders: &BTreeMap<CellCoord, CellBorderBox>,
) -> Vec<ResolvedLineSegment> {
    let nr = visible_rows.len();
    let nc = visible_cols.len();
    if nr == 0 || nc == 0 || row_y_offsets_pt.len() < nr + 1 || col_x_offsets_pt.len() < nc + 1 {
        return Vec::new();
    }

    let default_grid = BorderStroke::default_gridline();
    let hdr_rule = BorderStroke::header_bottom_rule();
    let mut out = Vec::with_capacity((nr + 1) * nc + nr * (nc + 1));

    for hr in 0..=nr {
        let y = row_y_offsets_pt[hr];
        for ci in 0..nc {
            let col = visible_cols[ci];
            if hr > 0 && hr < nr {
                let r_above = visible_rows[hr - 1];
                let r_below = visible_rows[hr];
                if r_below == r_above + 1 && merges.has_interior_horizontal_edge(r_above, col) {
                    continue;
                }
            }

            let above_opt = if hr > 0 {
                let r_above = visible_rows[hr - 1];
                cell_borders
                    .get(&CellCoord::new(r_above, col))
                    .and_then(|b| b.bottom)
            } else {
                None
            };
            let below_opt = if hr < nr {
                let r_below = visible_rows[hr];
                cell_borders
                    .get(&CellCoord::new(r_below, col))
                    .and_then(|b| b.top)
            } else {
                None
            };

            let fallback = if hr > 0 && visible_rows[hr - 1] + 1 == header_rows {
                hdr_rule
            } else {
                default_grid
            };

            let stroke = match (above_opt, below_opt) {
                (Some(a), Some(b)) => collapse_priority_winner(a, b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => fallback,
            };

            if stroke.style != BorderLineStyle::None && stroke.width_pt > 0.0 {
                out.push(ResolvedLineSegment {
                    x1_pt: col_x_offsets_pt[ci],
                    y1_pt: y,
                    x2_pt: col_x_offsets_pt[ci + 1],
                    y2_pt: y,
                    stroke,
                });
            }
        }
    }

    for ri in 0..nr {
        let row = visible_rows[ri];
        let y1 = row_y_offsets_pt[ri];
        let y2 = row_y_offsets_pt[ri + 1];
        for vc in 0..=nc {
            if vc > 0 && vc < nc {
                let c_left = visible_cols[vc - 1];
                let c_right = visible_cols[vc];
                if c_right == c_left + 1 && merges.has_interior_vertical_edge(row, c_left) {
                    continue;
                }
            }

            let left_opt = if vc > 0 {
                let c_left = visible_cols[vc - 1];
                cell_borders
                    .get(&CellCoord::new(row, c_left))
                    .and_then(|b| b.right)
            } else {
                None
            };
            let right_opt = if vc < nc {
                let c_right = visible_cols[vc];
                cell_borders
                    .get(&CellCoord::new(row, c_right))
                    .and_then(|b| b.left)
            } else {
                None
            };

            let stroke = match (left_opt, right_opt) {
                (Some(a), Some(b)) => collapse_priority_winner(a, b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => default_grid,
            };

            if stroke.style != BorderLineStyle::None && stroke.width_pt > 0.0 {
                let x = col_x_offsets_pt[vc];
                out.push(ResolvedLineSegment {
                    x1_pt: x,
                    y1_pt: y1,
                    x2_pt: x,
                    y2_pt: y2,
                    stroke,
                });
            }
        }
    }

    out
}
