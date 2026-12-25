#![forbid(unsafe_code)]

use std::fmt;

/// Constant `MAX_CALC_COLS` (MAX CALC COLS).
pub const MAX_CALC_COLS: u32 = 16_384;
/// Constant `MAX_CALC_ROWS` (MAX CALC ROWS).
pub const MAX_CALC_ROWS: u32 = 1_048_576;

/// Represents `CellCoord` (cell coord) in `address`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CellCoord {
    pub row: u32,
    pub col: u32,
}

impl CellCoord {
    /// Creates a new `CellCoord` instance.
    #[inline]
    pub const fn new(row: u32, col: u32) -> Self {
        Self { row, col }
    }

    /// Executes `parse_a1` on `CellCoord`.
    pub fn parse_a1(s: &str) -> Option<Self> {
        let r = CellRef::parse(s)?;
        if r.table_name.is_some() {
            return None;
        }
        Some(r.coord)
    }

    /// Converts `CellCoord` using `to_a1`.
    pub fn to_a1(self) -> String {
        format!("{}{}", col_index_to_letters(self.col), self.row + 1)
    }
}

impl fmt::Display for CellCoord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", col_index_to_letters(self.col), self.row + 1)
    }
}

/// Computes or performs `col_index_to_letters` in `address`.
pub fn col_index_to_letters(mut col: u32) -> String {
    let mut buf = [0u8; 8];
    let mut pos = 8usize;
    loop {
        pos -= 1;
        buf[pos] = b'A' + ((col % 26) as u8);
        if col < 26 {
            break;
        }
        col = (col / 26) - 1;
    }
    std::str::from_utf8(&buf[pos..]).unwrap_or("A").to_string()
}

/// Computes or performs `col_letters_to_index` in `address`.
pub fn col_letters_to_index(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 4 {
        return None;
    }
    let mut acc: u32 = 0;
    for b in letters.bytes() {
        let upper = b.to_ascii_uppercase();
        if !upper.is_ascii_uppercase() {
            return None;
        }
        acc = acc
            .checked_mul(26)?
            .checked_add((upper - b'A') as u32 + 1)?;
    }
    let zero_based = acc.checked_sub(1)?;
    if zero_based >= MAX_CALC_COLS {
        return None;
    }
    Some(zero_based)
}

/// Represents `CellRef` (cell ref) in `address`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellRef {
    pub table_name: Option<String>,
    pub coord: CellCoord,
    pub abs_col: bool,
    pub abs_row: bool,
}

impl CellRef {
    /// Executes `relative` on `CellRef`.
    pub fn relative(row: u32, col: u32) -> Self {
        Self {
            table_name: None,
            coord: CellCoord::new(row, col),
            abs_col: false,
            abs_row: false,
        }
    }

    /// Executes `absolute` on `CellRef`.
    pub fn absolute(row: u32, col: u32) -> Self {
        Self {
            table_name: None,
            coord: CellCoord::new(row, col),
            abs_col: true,
            abs_row: true,
        }
    }

    /// Executes `with_table` on `CellRef`.
    pub fn with_table(mut self, table_name: &str) -> Self {
        self.table_name = Some(table_name.to_string());
        self
    }

    /// Executes `parse` on `CellRef`.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (table_name, cell_part) = split_optional_table_qualifier(trimmed);
        parse_bare_cell_ref(cell_part, table_name)
    }

    /// Executes `format_a1` on `CellRef`.
    pub fn format_a1(&self) -> String {
        let mut out = String::new();
        if let Some(tbl) = &self.table_name {
            if tbl
                .chars()
                .any(|c| c.is_whitespace() || c == ':' || c == '!')
            {
                out.push('\'');
                out.push_str(&tbl.replace('\'', "''"));
                out.push('\'');
            } else {
                out.push_str(tbl);
            }
            out.push_str("::");
        }
        if self.abs_col {
            out.push('$');
        }
        out.push_str(&col_index_to_letters(self.coord.col));
        if self.abs_row {
            out.push('$');
        }
        out.push_str(&(self.coord.row + 1).to_string());
        out
    }

    /// Executes `shifted` on `CellRef`.
    pub fn shifted(&self, delta_row: i32, delta_col: i32) -> Option<Self> {
        let nr = if self.abs_row {
            self.coord.row as i64
        } else {
            (self.coord.row as i64) + (delta_row as i64)
        };
        let nc = if self.abs_col {
            self.coord.col as i64
        } else {
            (self.coord.col as i64) + (delta_col as i64)
        };
        if nr < 0 || nc < 0 || nr >= (MAX_CALC_ROWS as i64) || nc >= (MAX_CALC_COLS as i64) {
            return None;
        }
        Some(Self {
            table_name: self.table_name.clone(),
            coord: CellCoord::new(nr as u32, nc as u32),
            abs_col: self.abs_col,
            abs_row: self.abs_row,
        })
    }

    /// Executes `rewrite_on_row_insert` on `CellRef`.
    pub fn rewrite_on_row_insert(&self, at_row: u32, count: u32) -> Self {
        let mut copy = self.clone();
        if copy.coord.row >= at_row {
            copy.coord.row = copy.coord.row.saturating_add(count).min(MAX_CALC_ROWS - 1);
        }
        copy
    }

    /// Executes `rewrite_on_row_delete` on `CellRef`.
    pub fn rewrite_on_row_delete(&self, at_row: u32, count: u32) -> Option<Self> {
        let del_end = at_row.saturating_add(count);
        if self.coord.row >= at_row && self.coord.row < del_end {
            return None;
        }
        let mut copy = self.clone();
        if copy.coord.row >= del_end {
            copy.coord.row -= count;
        }
        Some(copy)
    }

    /// Executes `rewrite_on_col_insert` on `CellRef`.
    pub fn rewrite_on_col_insert(&self, at_col: u32, count: u32) -> Self {
        let mut copy = self.clone();
        if copy.coord.col >= at_col {
            copy.coord.col = copy.coord.col.saturating_add(count).min(MAX_CALC_COLS - 1);
        }
        copy
    }

    /// Executes `rewrite_on_col_delete` on `CellRef`.
    pub fn rewrite_on_col_delete(&self, at_col: u32, count: u32) -> Option<Self> {
        let del_end = at_col.saturating_add(count);
        if self.coord.col >= at_col && self.coord.col < del_end {
            return None;
        }
        let mut copy = self.clone();
        if copy.coord.col >= del_end {
            copy.coord.col -= count;
        }
        Some(copy)
    }
}

/// Represents `RangeRef` (range ref) in `address`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RangeRef {
    pub table_name: Option<String>,
    pub start: CellCoord,
    pub end: CellCoord,
    pub abs_start_col: bool,
    pub abs_start_row: bool,
    pub abs_end_col: bool,
    pub abs_end_row: bool,
}

impl RangeRef {
    /// Executes `normalized` on `RangeRef`.
    pub fn normalized(
        table_name: Option<String>,
        a: CellCoord,
        b: CellCoord,
        abs_flags: (bool, bool, bool, bool),
    ) -> Self {
        let min_r = a.row.min(b.row);
        let max_r = a.row.max(b.row);
        let min_c = a.col.min(b.col);
        let max_c = a.col.max(b.col);
        Self {
            table_name,
            start: CellCoord::new(min_r, min_c),
            end: CellCoord::new(max_r, max_c),
            abs_start_col: abs_flags.0,
            abs_start_row: abs_flags.1,
            abs_end_col: abs_flags.2,
            abs_end_row: abs_flags.3,
        }
    }

    /// Constructs `RangeRef` via `from_coords`.
    pub fn from_coords(r0: u32, c0: u32, r1: u32, c1: u32) -> Self {
        Self::normalized(
            None,
            CellCoord::new(r0, c0),
            CellCoord::new(r1, c1),
            (false, false, false, false),
        )
    }

    /// Executes `parse` on `RangeRef`.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let (table_name, body) = split_optional_table_qualifier(trimmed);
        let colon_pos = body.find(':')?;
        let left = &body[..colon_pos];
        let right = &body[colon_pos + 1..];
        let r0 = parse_bare_cell_ref(left, None)?;
        let r1 = parse_bare_cell_ref(right, None)?;
        Some(Self::normalized(
            table_name,
            r0.coord,
            r1.coord,
            (r0.abs_col, r0.abs_row, r1.abs_col, r1.abs_row),
        ))
    }

    /// Executes `row_count` on `RangeRef`.
    #[inline]
    pub fn row_count(&self) -> u32 {
        self.end.row - self.start.row + 1
    }

    /// Executes `col_count` on `RangeRef`.
    #[inline]
    pub fn col_count(&self) -> u32 {
        self.end.col - self.start.col + 1
    }

    /// Executes `cell_count` on `RangeRef`.
    #[inline]
    pub fn cell_count(&self) -> usize {
        (self.row_count() as usize).saturating_mul(self.col_count() as usize)
    }

    /// Executes `contains` on `RangeRef`.
    #[inline]
    pub fn contains(&self, coord: CellCoord) -> bool {
        coord.row >= self.start.row
            && coord.row <= self.end.row
            && coord.col >= self.start.col
            && coord.col <= self.end.col
    }

    /// Executes `iter_coords` on `RangeRef`.
    pub fn iter_coords(&self) -> RangeCoordIter {
        RangeCoordIter {
            start_col: self.start.col,
            end_col: self.end.col,
            end_row: self.end.row,
            cur_row: self.start.row,
            cur_col: self.start.col,
            done: false,
        }
    }

    /// Executes `format_a1` on `RangeRef`.
    pub fn format_a1(&self) -> String {
        let left = CellRef {
            table_name: self.table_name.clone(),
            coord: self.start,
            abs_col: self.abs_start_col,
            abs_row: self.abs_start_row,
        };
        let right = CellRef {
            table_name: None,
            coord: self.end,
            abs_col: self.abs_end_col,
            abs_row: self.abs_end_row,
        };
        format!("{}:{}", left.format_a1(), right.format_a1())
    }
}

/// Represents `RangeCoordIter` (range coord iter) in `address`.
pub struct RangeCoordIter {
    start_col: u32,
    end_col: u32,
    end_row: u32,
    cur_row: u32,
    cur_col: u32,
    done: bool,
}

impl Iterator for RangeCoordIter {
    type Item = CellCoord;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let item = CellCoord::new(self.cur_row, self.cur_col);
        if self.cur_col < self.end_col {
            self.cur_col += 1;
        } else if self.cur_row < self.end_row {
            self.cur_row += 1;
            self.cur_col = self.start_col;
        } else {
            self.done = true;
        }
        Some(item)
    }
}

/// Enumerates `FullAxisRef` variants for `address`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FullAxisRef {
    Columns {
        table_name: Option<String>,
        start_col: u32,
        end_col: u32,
    },
    Rows {
        table_name: Option<String>,
        start_row: u32,
        end_row: u32,
    },
}

impl FullAxisRef {
    /// Converts `FullAxisRef` using `to_bounded_range`.
    pub fn to_bounded_range(&self, sheet_rows: u32, sheet_cols: u32) -> RangeRef {
        let max_r = sheet_rows.max(1) - 1;
        let max_c = sheet_cols.max(1) - 1;
        match self {
            FullAxisRef::Columns {
                table_name,
                start_col,
                end_col,
            } => RangeRef::normalized(
                table_name.clone(),
                CellCoord::new(0, (*start_col).min(max_c)),
                CellCoord::new(max_r, (*end_col).min(max_c)),
                (false, false, false, false),
            ),
            FullAxisRef::Rows {
                table_name,
                start_row,
                end_row,
            } => RangeRef::normalized(
                table_name.clone(),
                CellCoord::new((*start_row).min(max_r), 0),
                CellCoord::new((*end_row).min(max_r), max_c),
                (false, false, false, false),
            ),
        }
    }
}

/// Computes or performs `split_optional_table_qualifier` in `address`.
pub fn split_optional_table_qualifier(s: &str) -> (Option<String>, &str) {
    if let Some(rest) = s.strip_prefix('\'') {
        let bytes = rest.as_bytes();
        let mut i = 0usize;
        let mut name = String::new();
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    name.push('\'');
                    i += 2;
                    continue;
                }
                let after_quote = &rest[i + 1..];
                if let Some(rem) = after_quote.strip_prefix("::") {
                    return (Some(name), rem);
                }
                if let Some(rem) = after_quote.strip_prefix('!') {
                    return (Some(name), rem);
                }
                break;
            }
            let ch = rest[i..].chars().next().unwrap_or(' ');
            name.push(ch);
            i += ch.len_utf8();
        }
    }
    if let Some(pos) = s.rfind("::") {
        let tbl = s[..pos].trim();
        let rem = &s[pos + 2..];
        if !tbl.is_empty() {
            let clean = if let Some(pos2) = tbl.rfind("::") {
                tbl[pos2 + 2..].trim()
            } else {
                tbl
            };
            return (Some(clean.trim_matches('\'').to_string()), rem);
        }
    }
    if let Some(pos) = s.rfind('!') {
        let tbl = s[..pos].trim();
        let rem = &s[pos + 1..];
        if !tbl.is_empty() && !tbl.starts_with('#') {
            return (Some(tbl.trim_matches('\'').to_string()), rem);
        }
    }
    (None, s)
}

/// Computes or performs `parse_bare_cell_ref` in `address`.
pub fn parse_bare_cell_ref(s: &str, table_name: Option<String>) -> Option<CellRef> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = 0usize;
    let abs_col = if bytes.get(idx) == Some(&b'$') {
        idx += 1;
        true
    } else {
        false
    };
    let col_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
        idx += 1;
    }
    if idx == col_start {
        return None;
    }
    let col = col_letters_to_index(&s[col_start..idx])?;

    let abs_row = if bytes.get(idx) == Some(&b'$') {
        idx += 1;
        true
    } else {
        false
    };
    let row_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx == row_start || idx != bytes.len() {
        return None;
    }
    let row_1based: u32 = s[row_start..idx].parse().ok()?;
    if row_1based == 0 || row_1based > MAX_CALC_ROWS {
        return None;
    }

    Some(CellRef {
        table_name,
        coord: CellCoord::new(row_1based - 1, col),
        abs_col,
        abs_row,
    })
}

/// Computes or performs `parse_bare_axis_token` in `address`.
pub fn parse_bare_axis_token(s: &str) -> Option<(bool, u32)> {
    let trimmed = s.trim().trim_start_matches('$');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        let col = col_letters_to_index(trimmed)?;
        return Some((true, col));
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let row_1: u32 = trimmed.parse().ok()?;
        if (1..=MAX_CALC_ROWS).contains(&row_1) {
            return Some((false, row_1 - 1));
        }
    }
    None
}
