#![forbid(unsafe_code)]

//! Native `TSCE.FormulaArchive` RPN AST decompiler (`DataStore.f6`), `6267` `TST.TableUIDMapArchive`,
//! and `6365`/`6366` `TST.HeaderNameMgrArchive` decoders.

use crate::bnc_v5::Decimal128Payload;
use crate::tst_wire_common::{
    col_index_to_letters, decode_wire_msg_bounded, NativeTableWireError, Uuid128,
};
use pgx2_calc::{
    apple_2001_seconds_to_serial_days, format_clean_f64, serial_days_to_ymdhms, CellCoord,
};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::{decode_zigzag_i64, RawMessage};
use std::collections::BTreeMap;

/// Native `TST.TableUIDMapArchive` message identifier.
pub const MSG_TST_TABLE_UID_MAP: u32 = 6267;
/// Native `TST.HeaderNameMgrTileArchive` message identifier.
pub const MSG_TST_HEADER_NAME_MGR_TILE: u32 = 6365;
/// Native `TST.HeaderNameMgrArchive` message identifier.
pub const MSG_TST_HEADER_NAME_MGR: u32 = 6366;

/// `TSCE` AST node opcode constants used in binary formula token streams.
pub mod tsce_ast_op {
    /// Binary `+` addition.
    pub const ADDITION: u32 = 1;
    /// Binary `-` subtraction.
    pub const SUBTRACTION: u32 = 2;
    /// Binary `*` multiplication.
    pub const MULTIPLICATION: u32 = 3;
    /// Binary `/` division.
    pub const DIVISION: u32 = 4;
    /// Binary `^` exponentiation.
    pub const POWER: u32 = 5;
    /// Binary `&` string concatenation.
    pub const CONCATENATION: u32 = 6;
    /// Binary `>` comparison.
    pub const GREATER_THAN: u32 = 7;
    /// Binary `>=` comparison.
    pub const GREATER_THAN_OR_EQUAL: u32 = 8;
    /// Binary `<` comparison.
    pub const LESS_THAN: u32 = 9;
    /// Binary `<=` comparison.
    pub const LESS_THAN_OR_EQUAL: u32 = 10;
    /// Binary `=` equality comparison.
    pub const EQUAL_TO: u32 = 11;
    /// Binary `<>` inequality comparison.
    pub const NOT_EQUAL_TO: u32 = 12;
    /// Unary `+` plus.
    pub const UNARY_PLUS: u32 = 13;
    /// Unary `-` negation.
    pub const UNARY_MINUS: u32 = 14;
    /// Postfix `%` percentage operator.
    pub const PERCENT: u32 = 15;
    /// Begin thunk marker (ignored during expression reconstruction).
    pub const BEGIN_THUNK: u32 = 16;
    /// End thunk marker (ignored during expression reconstruction).
    pub const END_THUNK: u32 = 17;
    /// Argument list container node.
    pub const LIST: u32 = 18;
    /// Explicit parenthesized sub-expression node.
    pub const PARENTHESIS: u32 = 19;
    /// Function call node (`f2 = func_id`, `f3 = num_args`, optional `f10 = custom_name`).
    pub const FUNCTION: u32 = 20;
    /// Numeric literal node (`f4 = f64` or `f19 = BID128`).
    pub const NUMBER: u32 = 21;
    /// Boolean literal node (`f5 = bool`).
    pub const BOOLEAN: u32 = 22;
    /// String literal node (`f6 = utf8`).
    pub const STRING: u32 = 23;
    /// Date literal node (`f7 = Mac 2001 epoch seconds`).
    pub const DATE: u32 = 24;
    /// Duration literal node (`f8 = seconds f64`).
    pub const DURATION: u32 = 25;
    /// Empty / omitted function argument.
    pub const EMPTY_ARG: u32 = 26;
    /// Array literal node (`f3 = rows`, `f9 = cols`).
    pub const ARRAY: u32 = 27;
    /// Cell reference node (classic coordinates or `6267` UID pair).
    pub const CELL_REF: u32 = 28;
    /// Range colon operator `A:B`.
    pub const COLON: u32 = 29;
    /// Range intersection operator (space).
    pub const INTERSECT: u32 = 30;
    /// Range union operator `,`.
    pub const UNION: u32 = 31;
    /// Named header reference resolved via `6366`/`6365`.
    pub const HEADER_NAME_REF: u32 = 32;
    /// Error literal node (`#REF!`, `#DIV/0!`, etc.).
    pub const ERROR: u32 = 33;
}

/// Bidirectional map between 128-bit row/column UUIDs and zero-based indices (`6267`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableUidMap {
    /// Row UUID -> zero-based row index.
    pub row_uid_to_index: BTreeMap<Uuid128, u32>,
    /// Column UUID -> zero-based column index.
    pub col_uid_to_index: BTreeMap<Uuid128, u32>,
    /// Row index -> Row UUID.
    pub index_to_row_uid: BTreeMap<u32, Uuid128>,
    /// Column index -> Column UUID.
    pub index_to_col_uid: BTreeMap<u32, Uuid128>,
}

impl TableUidMap {
    /// Inserts a row UID <-> index mapping.
    pub fn insert_row(&mut self, uid: Uuid128, row: u32) {
        self.row_uid_to_index.insert(uid, row);
        self.index_to_row_uid.insert(row, uid);
    }

    /// Inserts a column UID <-> index mapping.
    pub fn insert_col(&mut self, uid: Uuid128, col: u32) {
        self.col_uid_to_index.insert(uid, col);
        self.index_to_col_uid.insert(col, uid);
    }

    /// Resolves a row UUID to a zero-based row index.
    pub fn resolve_row(&self, uid: Uuid128) -> Option<u32> {
        self.row_uid_to_index.get(&uid).copied()
    }

    /// Resolves a column UUID to a zero-based column index.
    pub fn resolve_col(&self, uid: Uuid128) -> Option<u32> {
        self.col_uid_to_index.get(&uid).copied()
    }
}

/// Decodes a native `TST.TableUIDMapArchive` (`6267`) message into a [`TableUidMap`].
pub fn decode_table_uid_map_6267(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<TableUidMap, NativeTableWireError> {
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let max_entries = budget.max_table_cells();
    let mut map = TableUidMap::default();

    let row_entries = msg.get_all_bytes(1);
    let col_entries = msg.get_all_bytes(2);
    if row_entries.len().saturating_add(col_entries.len()) > max_entries {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: row_entries.len() as u32,
                cols: col_entries.len().max(1) as u32,
                limit: max_entries,
            },
        ));
    }

    for (default_idx, eb) in row_entries.into_iter().enumerate() {
        let em = RawMessage::decode(eb)?;
        if let Some(uid_b) = em.get_bytes(1) {
            let uid = Uuid128::decode_tsp_uuid(uid_b)?;
            let idx = em.get_varint(2).unwrap_or(default_idx as u64) as u32;
            map.insert_row(uid, idx);
        } else if let (Some(lo), Some(hi)) = (em.get_varint(1), em.get_varint(2)) {
            let idx = em.get_varint(3).unwrap_or(default_idx as u64) as u32;
            map.insert_row(Uuid128::new(hi, lo), idx);
        } else {
            return Err(NativeTableWireError::MalformedPayload(
                "TableUIDMap.row_entry",
            ));
        }
    }

    for (default_idx, eb) in col_entries.into_iter().enumerate() {
        let em = RawMessage::decode(eb)?;
        if let Some(uid_b) = em.get_bytes(1) {
            let uid = Uuid128::decode_tsp_uuid(uid_b)?;
            let idx = em.get_varint(2).unwrap_or(default_idx as u64) as u32;
            map.insert_col(uid, idx);
        } else if let (Some(lo), Some(hi)) = (em.get_varint(1), em.get_varint(2)) {
            let idx = em.get_varint(3).unwrap_or(default_idx as u64) as u32;
            map.insert_col(Uuid128::new(hi, lo), idx);
        } else {
            return Err(NativeTableWireError::MalformedPayload(
                "TableUIDMap.col_entry",
            ));
        }
    }

    Ok(map)
}

/// Decoded header-name lookup table from `6366` (`TST.HeaderNameMgrArchive`) and `6365` tiles.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HeaderNameLookup {
    /// Column index -> header label text.
    pub col_headers: BTreeMap<u32, String>,
    /// Row index -> header label text.
    pub row_headers: BTreeMap<u32, String>,
    /// Named identifier -> target coordinate `(row, col)` or single-axis coordinate.
    pub name_to_coord: BTreeMap<String, CellCoord>,
    /// Named identifier -> canonical formatted formula token (for example `"B2"` or `"B:B"`).
    pub name_to_ref: BTreeMap<String, String>,
}

impl HeaderNameLookup {
    /// Formats a cell coordinate using column/row header names when both exist, else returns `None`.
    pub fn format_header_ref(&self, row: u32, col: u32) -> Option<String> {
        let ch = self.col_headers.get(&col)?;
        let rh = self.row_headers.get(&row)?;
        if ch.is_empty() || rh.is_empty() {
            return None;
        }
        Some(format!(
            "{} {}",
            quote_header_if_needed(ch),
            quote_header_if_needed(rh)
        ))
    }

    /// Looks up a canonical reference string for a header name token.
    pub fn resolve_name(&self, name: &str) -> Option<&str> {
        self.name_to_ref.get(name).map(|s| s.as_str())
    }
}

fn quote_header_if_needed(name: &str) -> String {
    let needs_quote = name.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '+' | '-' | '*' | '/' | '^' | '&' | '=' | '<' | '>' | '(' | ')' | ',' | ':' | '\''
            )
    });
    if needs_quote {
        format!("'{}'", name.replace('\'', "''"))
    } else {
        name.to_string()
    }
}

/// Decodes `TST.HeaderNameMgrArchive` (`6366`) and its `TST.HeaderNameMgrTileArchive` (`6365`) tiles.
pub fn decode_header_name_mgr_6366(
    mgr_bytes: &[u8],
    tile_blobs: &[&[u8]],
    budget: &SecurityBudget,
) -> Result<HeaderNameLookup, NativeTableWireError> {
    let mgr = decode_wire_msg_bounded(mgr_bytes, budget)?;
    let max_entries = budget.max_table_cells();
    let mut out = HeaderNameLookup::default();
    let mut total_entries = 0usize;

    let mut parse_tile = |tile_msg: &RawMessage| -> Result<(), NativeTableWireError> {
        let entries = tile_msg.get_all_bytes(3);
        if entries.is_empty() {
            if let (Some(k), Some(v)) = (tile_msg.get_str(1)?, tile_msg.get_str(2)?) {
                total_entries += 1;
                if total_entries > max_entries {
                    return Err(NativeTableWireError::Budget(
                        BudgetViolation::TableCellBudgetExceeded {
                            rows: total_entries as u32,
                            cols: 1,
                            limit: max_entries,
                        },
                    ));
                }
                out.name_to_ref.insert(k.to_string(), v.to_string());
            }
            return Ok(());
        }
        for eb in entries {
            total_entries += 1;
            if total_entries > max_entries {
                return Err(NativeTableWireError::Budget(
                    BudgetViolation::TableCellBudgetExceeded {
                        rows: total_entries as u32,
                        cols: 1,
                        limit: max_entries,
                    },
                ));
            }
            let em = RawMessage::decode(eb)?;
            let name = em.get_str(1)?.unwrap_or("").to_string();
            if name.is_empty() {
                continue;
            }
            let axis_kind = em.get_varint(2).unwrap_or(0);
            let row = match em.get_varint(3) {
                Some(v) => Some(u32::try_from(v).map_err(|_| {
                    NativeTableWireError::MalformedPayload("TST.HeaderNameMgr.row_overflow")
                })?),
                None => None,
            };
            let col = match em.get_varint(4) {
                Some(v) => Some(u32::try_from(v).map_err(|_| {
                    NativeTableWireError::MalformedPayload("TST.HeaderNameMgr.col_overflow")
                })?),
                None => None,
            };
            if let Some(ref_str) = em.get_str(5)? {
                out.name_to_ref.insert(name.clone(), ref_str.to_string());
            }
            match axis_kind {
                1 => {
                    if let Some(c) = col {
                        out.col_headers.insert(c, name.clone());
                        out.name_to_ref
                            .entry(name)
                            .or_insert_with(|| format!("{0}:{0}", col_index_to_letters(c)));
                    }
                }
                2 => {
                    if let Some(r) = row {
                        let row_1based =
                            r.checked_add(1)
                                .ok_or(NativeTableWireError::MalformedPayload(
                                    "TST.HeaderNameMgr.row_overflow",
                                ))?;
                        out.row_headers.insert(r, name.clone());
                        out.name_to_ref
                            .entry(name)
                            .or_insert_with(|| format!("{0}:{0}", row_1based));
                    }
                }
                _ => {
                    if let (Some(r), Some(c)) = (row, col) {
                        let row_1based =
                            r.checked_add(1)
                                .ok_or(NativeTableWireError::MalformedPayload(
                                    "TST.HeaderNameMgr.row_overflow",
                                ))?;
                        out.name_to_coord.insert(name.clone(), CellCoord::new(r, c));
                        out.name_to_ref.entry(name).or_insert_with(|| {
                            format!("{}{}", col_index_to_letters(c), row_1based)
                        });
                    }
                }
            }
        }
        Ok(())
    };

    for inline_tile in mgr.get_all_bytes(2) {
        let tm = decode_wire_msg_bounded(inline_tile, budget)?;
        parse_tile(&tm)?;
    }
    for &tb in tile_blobs {
        let tm = decode_wire_msg_bounded(tb, budget)?;
        parse_tile(&tm)?;
    }

    Ok(out)
}

/// Resolution context passed into [`decompile_tsce_formula_archive`].
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct FormulaDecompileContext<'a> {
    /// Zero-based row of the cell owning this formula (used for relative coordinates).
    pub origin_row: u32,
    /// Zero-based column of the cell owning this formula (used for relative coordinates).
    pub origin_col: u32,
    /// Optional `6267` UID map for resolving modern UUID-addressed cell references.
    pub uid_map: Option<&'a TableUidMap>,
    /// Optional `6366`/`6365` header-name lookup table.
    pub header_names: Option<&'a HeaderNameLookup>,
    /// Optional external table names keyed by table `Uuid128` for cross-table references.
    pub table_names: BTreeMap<Uuid128, String>,
    /// When `true`, emit header names instead of A1 coordinates when available in `header_names`.
    pub prefer_header_names: bool,
}

impl<'a> FormulaDecompileContext<'a> {
    /// Constructs a context anchored at `(origin_row, origin_col)`.
    pub fn at(origin_row: u32, origin_col: u32) -> Self {
        Self {
            origin_row,
            origin_col,
            ..Self::default()
        }
    }

    /// Attaches a `6267` UID map.
    pub fn with_uid_map(mut self, uid_map: &'a TableUidMap) -> Self {
        self.uid_map = Some(uid_map);
        self
    }

    /// Attaches a `6366`/`6365` header-name lookup table.
    pub fn with_header_names(mut self, header_names: &'a HeaderNameLookup, prefer: bool) -> Self {
        self.header_names = Some(header_names);
        self.prefer_header_names = prefer;
        self
    }

    /// Registers a named peer table for cross-table reference formatting.
    pub fn with_table_name(mut self, table_uid: Uuid128, name: impl Into<String>) -> Self {
        self.table_names.insert(table_uid, name.into());
        self
    }
}

/// Maps standard `TSCE` numeric function indices to canonical uppercase spreadsheet function names.
pub const fn tsce_function_name(func_id: u32) -> Option<&'static str> {
    match func_id {
        1 => Some("SUM"),
        2 => Some("AVERAGE"),
        3 => Some("MIN"),
        4 => Some("MAX"),
        5 => Some("COUNT"),
        6 => Some("COUNTA"),
        7 => Some("COUNTBLANK"),
        8 => Some("IF"),
        9 => Some("AND"),
        10 => Some("OR"),
        11 => Some("NOT"),
        12 => Some("IFERROR"),
        13 => Some("IFNA"),
        14 => Some("IFS"),
        15 => Some("SWITCH"),
        16 => Some("ABS"),
        17 => Some("ROUND"),
        18 => Some("ROUNDUP"),
        19 => Some("ROUNDDOWN"),
        20 => Some("INT"),
        21 => Some("TRUNC"),
        22 => Some("MOD"),
        23 => Some("POWER"),
        24 => Some("SQRT"),
        25 => Some("EXP"),
        26 => Some("LN"),
        27 => Some("LOG"),
        28 => Some("LOG10"),
        29 => Some("PI"),
        30 => Some("SIN"),
        31 => Some("COS"),
        32 => Some("TAN"),
        33 => Some("SUMIF"),
        34 => Some("SUMIFS"),
        35 => Some("COUNTIF"),
        36 => Some("COUNTIFS"),
        37 => Some("AVERAGEIF"),
        38 => Some("AVERAGEIFS"),
        39 => Some("SUMPRODUCT"),
        40 => Some("SUBTOTAL"),
        41 => Some("VLOOKUP"),
        42 => Some("HLOOKUP"),
        43 => Some("XLOOKUP"),
        44 => Some("INDEX"),
        45 => Some("MATCH"),
        46 => Some("CHOOSE"),
        47 => Some("OFFSET"),
        48 => Some("INDIRECT"),
        49 => Some("ROW"),
        50 => Some("COLUMN"),
        51 => Some("ROWS"),
        52 => Some("COLUMNS"),
        53 => Some("CONCATENATE"),
        54 => Some("CONCAT"),
        55 => Some("LEFT"),
        56 => Some("RIGHT"),
        57 => Some("MID"),
        58 => Some("LEN"),
        59 => Some("TRIM"),
        60 => Some("LOWER"),
        61 => Some("UPPER"),
        62 => Some("PROPER"),
        63 => Some("SUBSTITUTE"),
        64 => Some("REPLACE"),
        65 => Some("FIND"),
        66 => Some("SEARCH"),
        67 => Some("TEXT"),
        68 => Some("VALUE"),
        69 => Some("DATE"),
        70 => Some("TIME"),
        71 => Some("YEAR"),
        72 => Some("MONTH"),
        73 => Some("DAY"),
        74 => Some("TODAY"),
        75 => Some("NOW"),
        76 => Some("WEEKDAY"),
        77 => Some("EDATE"),
        78 => Some("EOMONTH"),
        79 => Some("DATEDIF"),
        80 => Some("DURATION"),
        81 => Some("MEDIAN"),
        82 => Some("STDEV"),
        83 => Some("STDEVP"),
        84 => Some("VAR"),
        85 => Some("VARP"),
        86 => Some("LARGE"),
        87 => Some("SMALL"),
        88 => Some("RANK"),
        89 => Some("PERCENTILE"),
        90 => Some("PMT"),
        91 => Some("PV"),
        92 => Some("FV"),
        93 => Some("NPV"),
        94 => Some("IRR"),
        95 => Some("ISBLANK"),
        96 => Some("ISERROR"),
        97 => Some("ISNUMBER"),
        98 => Some("ISTEXT"),
        99 => Some("TRANSPOSE"),
        100 => Some("PRODUCT"),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct StackExpr {
    text: String,
    prec: u8,
    depth: usize,
}

impl StackExpr {
    fn atom(text: String) -> Self {
        Self {
            text,
            prec: 100,
            depth: 1,
        }
    }

    fn wrap_if_lower(&self, min_prec: u8) -> String {
        if self.prec < min_prec {
            format!("({})", self.text)
        } else {
            self.text.clone()
        }
    }
}

/// Decompiles a native `TSCE.FormulaArchive` binary RPN AST message into a canonical `=...` formula string.
pub fn decompile_tsce_formula_archive(
    bytes: &[u8],
    ctx: &FormulaDecompileContext<'_>,
    budget: &SecurityBudget,
) -> Result<String, NativeTableWireError> {
    let formula_msg = decode_wire_msg_bounded(bytes, budget)?;
    let node_array_bytes =
        formula_msg
            .get_bytes(1)
            .ok_or(NativeTableWireError::MalformedPayload(
                "TSCE.FormulaArchive.AST_node_array",
            ))?;
    let node_array = decode_wire_msg_bounded(node_array_bytes, budget)?;
    let raw_nodes = node_array.get_all_bytes(1);
    if raw_nodes.is_empty() {
        return Err(NativeTableWireError::MalformedPayload(
            "TSCE.ASTNodeArrayArchive.empty",
        ));
    }
    let max_steps = budget.max_formula_eval_steps();
    if raw_nodes.len() > max_steps {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::FormulaEvalStepsExceeded {
                actual: raw_nodes.len(),
                limit: max_steps,
            },
        ));
    }
    let max_depth = budget.max_formula_ast_depth();
    let mut stack: Vec<StackExpr> = Vec::with_capacity(raw_nodes.len().min(64));

    for node_bytes in raw_nodes {
        let node = RawMessage::decode(node_bytes)?;
        let op = node
            .get_varint(1)
            .ok_or(NativeTableWireError::MalformedPayload(
                "TSCE.ASTNodeArchive.node_type",
            ))? as u32;

        match op {
            tsce_ast_op::BEGIN_THUNK | tsce_ast_op::END_THUNK => {}
            tsce_ast_op::ADDITION
            | tsce_ast_op::SUBTRACTION
            | tsce_ast_op::MULTIPLICATION
            | tsce_ast_op::DIVISION
            | tsce_ast_op::POWER
            | tsce_ast_op::CONCATENATION
            | tsce_ast_op::GREATER_THAN
            | tsce_ast_op::GREATER_THAN_OR_EQUAL
            | tsce_ast_op::LESS_THAN
            | tsce_ast_op::LESS_THAN_OR_EQUAL
            | tsce_ast_op::EQUAL_TO
            | tsce_ast_op::NOT_EQUAL_TO => {
                let rhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let lhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let (sym, prec, right_strict) = match op {
                    tsce_ast_op::EQUAL_TO => ("=", 10u8, false),
                    tsce_ast_op::NOT_EQUAL_TO => ("<>", 10, false),
                    tsce_ast_op::LESS_THAN => ("<", 10, false),
                    tsce_ast_op::LESS_THAN_OR_EQUAL => ("<=", 10, false),
                    tsce_ast_op::GREATER_THAN => (">", 10, false),
                    tsce_ast_op::GREATER_THAN_OR_EQUAL => (">=", 10, false),
                    tsce_ast_op::CONCATENATION => ("&", 20, false),
                    tsce_ast_op::ADDITION => ("+", 30, false),
                    tsce_ast_op::SUBTRACTION => ("-", 30, true),
                    tsce_ast_op::MULTIPLICATION => ("*", 40, false),
                    tsce_ast_op::DIVISION => ("/", 40, true),
                    tsce_ast_op::POWER => ("^", 50, false),
                    _ => ("+", 30, false),
                };
                let left_min = if op == tsce_ast_op::POWER {
                    prec + 1
                } else {
                    prec
                };
                let right_min = if right_strict { prec + 1 } else { prec };
                let depth = lhs.depth.max(rhs.depth) + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                stack.push(StackExpr {
                    text: format!(
                        "{}{}{}",
                        lhs.wrap_if_lower(left_min),
                        sym,
                        rhs.wrap_if_lower(right_min)
                    ),
                    prec,
                    depth,
                });
            }
            tsce_ast_op::UNARY_PLUS | tsce_ast_op::UNARY_MINUS => {
                let operand = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let depth = operand.depth + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                let sym = if op == tsce_ast_op::UNARY_MINUS {
                    "-"
                } else {
                    "+"
                };
                stack.push(StackExpr {
                    text: format!("{}{}", sym, operand.wrap_if_lower(60)),
                    prec: 60,
                    depth,
                });
            }
            tsce_ast_op::PERCENT => {
                let operand = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let depth = operand.depth + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                stack.push(StackExpr {
                    text: format!("{}%", operand.wrap_if_lower(70)),
                    prec: 70,
                    depth,
                });
            }
            tsce_ast_op::PARENTHESIS => {
                let inner = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let depth = inner.depth + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                stack.push(StackExpr {
                    text: format!("({})", inner.text),
                    prec: 100,
                    depth,
                });
            }
            tsce_ast_op::LIST => {
                let count = usize::try_from(node.get_varint(3).unwrap_or(0))
                    .map_err(|_| NativeTableWireError::FormulaStackUnderflow)?;
                if count > stack.len() {
                    return Err(NativeTableWireError::FormulaStackUnderflow);
                }
                let start = stack.len() - count;
                let items: Vec<StackExpr> = stack.drain(start..).collect();
                let max_child = items.iter().map(|e| e.depth).max().unwrap_or(0);
                let depth = max_child + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                let joined: Vec<String> = items.into_iter().map(|e| e.text).collect();
                stack.push(StackExpr {
                    text: joined.join(", "),
                    prec: 5,
                    depth,
                });
            }
            tsce_ast_op::FUNCTION => {
                let func_id = node.get_varint(2).unwrap_or(0) as u32;
                let num_args = usize::try_from(node.get_varint(3).unwrap_or(0))
                    .map_err(|_| NativeTableWireError::FormulaStackUnderflow)?;
                if num_args > stack.len() {
                    return Err(NativeTableWireError::FormulaStackUnderflow);
                }
                let custom_name = node.get_str(10)?;
                let fn_name = if let Some(cn) = custom_name.filter(|s| !s.trim().is_empty()) {
                    cn.to_ascii_uppercase()
                } else if let Some(known) = tsce_function_name(func_id) {
                    known.to_string()
                } else {
                    format!("FN_{}", func_id)
                };
                let start = stack.len() - num_args;
                let args: Vec<StackExpr> = stack.drain(start..).collect();
                let max_child = args.iter().map(|e| e.depth).max().unwrap_or(0);
                let depth = max_child + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                let arg_texts: Vec<String> = args.into_iter().map(|a| a.text).collect();
                stack.push(StackExpr {
                    text: format!("{}({})", fn_name, arg_texts.join(", ")),
                    prec: 100,
                    depth,
                });
            }
            tsce_ast_op::NUMBER => {
                let num = if let Some(dec_bytes) = node.get_bytes(19) {
                    if dec_bytes.len() == 16 {
                        let mut arr = [0u8; 16];
                        arr.copy_from_slice(dec_bytes);
                        Decimal128Payload(arr)
                            .to_f64()
                            .ok_or(NativeTableWireError::MalformedPayload("TSCE.Decimal128"))?
                    } else {
                        return Err(NativeTableWireError::MalformedPayload("TSCE.Decimal128"));
                    }
                } else if let Some(v) = node.get_f64(4) {
                    if !v.is_finite() {
                        return Err(NativeTableWireError::MalformedPayload("TSCE.Number.NaN"));
                    }
                    v
                } else if let Some(v32) = node.get_f32(4) {
                    if !v32.is_finite() {
                        return Err(NativeTableWireError::MalformedPayload("TSCE.Number.NaN"));
                    }
                    v32 as f64
                } else if let Some(iv) = node.get_varint(4) {
                    decode_zigzag_i64(iv) as f64
                } else {
                    0.0
                };
                stack.push(StackExpr::atom(format_clean_f64(num)));
            }
            tsce_ast_op::BOOLEAN => {
                let b = node.get_bool(5).unwrap_or(false);
                stack.push(StackExpr::atom(
                    if b { "TRUE" } else { "FALSE" }.to_string(),
                ));
            }
            tsce_ast_op::STRING => {
                let s = node.get_str(6)?.unwrap_or("");
                let escaped = s.replace('"', "\"\"");
                stack.push(StackExpr::atom(format!("\"{}\"", escaped)));
            }
            tsce_ast_op::DATE => {
                let apple_sec = node.get_f64(7).unwrap_or(0.0);
                if !apple_sec.is_finite() {
                    return Err(NativeTableWireError::MalformedPayload("TSCE.Date.NaN"));
                }
                let serial = apple_2001_seconds_to_serial_days(apple_sec);
                let (y, m, d, _, _, _) = serial_days_to_ymdhms(serial);
                stack.push(StackExpr::atom(format!("DATE({}, {}, {})", y, m, d)));
            }
            tsce_ast_op::DURATION => {
                let sec = node.get_f64(8).unwrap_or(0.0);
                if !sec.is_finite() {
                    return Err(NativeTableWireError::MalformedPayload("TSCE.Duration.NaN"));
                }
                stack.push(StackExpr::atom(format!(
                    "DURATION(0, 0, 0, 0, {})",
                    format_clean_f64(sec)
                )));
            }
            tsce_ast_op::EMPTY_ARG => {
                stack.push(StackExpr::atom(String::new()));
            }
            tsce_ast_op::ARRAY => {
                let rows = usize::try_from(node.get_varint(3).unwrap_or(1))
                    .map_err(|_| NativeTableWireError::MalformedPayload("TSCE.Array.dims"))?;
                let cols = usize::try_from(node.get_varint(9).unwrap_or(1))
                    .map_err(|_| NativeTableWireError::MalformedPayload("TSCE.Array.dims"))?;
                let total = rows
                    .checked_mul(cols)
                    .ok_or(NativeTableWireError::MalformedPayload("TSCE.Array.dims"))?;
                if total == 0 || total > stack.len() {
                    return Err(NativeTableWireError::FormulaStackUnderflow);
                }
                let start = stack.len() - total;
                let elems: Vec<StackExpr> = stack.drain(start..).collect();
                let max_child = elems.iter().map(|e| e.depth).max().unwrap_or(0);
                let depth = max_child + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                let mut row_strs = Vec::with_capacity(rows);
                for r in 0..rows {
                    let mut col_strs = Vec::with_capacity(cols);
                    for c in 0..cols {
                        col_strs.push(elems[r * cols + c].text.clone());
                    }
                    row_strs.push(col_strs.join(","));
                }
                stack.push(StackExpr {
                    text: format!("{{{}}}", row_strs.join(";")),
                    prec: 100,
                    depth,
                });
            }
            tsce_ast_op::CELL_REF => {
                let formatted = format_cell_ref_node(&node, ctx)?;
                stack.push(StackExpr::atom(formatted));
            }
            tsce_ast_op::COLON => {
                let rhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let lhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let depth = lhs.depth.max(rhs.depth) + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                stack.push(StackExpr {
                    text: format!("{}:{}", lhs.text, rhs.text),
                    prec: 90,
                    depth,
                });
            }
            tsce_ast_op::INTERSECT => {
                let rhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let lhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let depth = lhs.depth.max(rhs.depth) + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                stack.push(StackExpr {
                    text: format!("{} {}", lhs.text, rhs.text),
                    prec: 85,
                    depth,
                });
            }
            tsce_ast_op::UNION => {
                let rhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let lhs = stack
                    .pop()
                    .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
                let depth = lhs.depth.max(rhs.depth) + 1;
                if depth > max_depth {
                    return Err(NativeTableWireError::FormulaDepthExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
                stack.push(StackExpr {
                    text: format!("({},{})", lhs.text, rhs.text),
                    prec: 80,
                    depth,
                });
            }
            tsce_ast_op::HEADER_NAME_REF => {
                let raw_name = node.get_str(6)?.unwrap_or("");
                if raw_name.is_empty() {
                    return Err(NativeTableWireError::MalformedPayload(
                        "TSCE.HeaderNameRef.empty",
                    ));
                }
                let resolved = ctx
                    .header_names
                    .and_then(|hn| hn.resolve_name(raw_name))
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| quote_header_if_needed(raw_name));
                stack.push(StackExpr::atom(resolved));
            }
            tsce_ast_op::ERROR => {
                let err_str = match node.get_str(6)? {
                    Some(s) if !s.is_empty() => s.to_string(),
                    _ => match node.get_varint(2).unwrap_or(0) {
                        1 => "#DIV/0!".to_string(),
                        2 => "#VALUE!".to_string(),
                        3 => "#REF!".to_string(),
                        4 => "#NAME?".to_string(),
                        5 => "#NUM!".to_string(),
                        6 => "#N/A".to_string(),
                        _ => "#ERROR!".to_string(),
                    },
                };
                stack.push(StackExpr::atom(err_str));
            }
            other => return Err(NativeTableWireError::UnsupportedAstToken(other)),
        }

        if stack.len() > max_depth {
            return Err(NativeTableWireError::FormulaDepthExceeded {
                depth: stack.len(),
                limit: max_depth,
            });
        }
    }

    if stack.len() != 1 {
        return Err(NativeTableWireError::MalformedPayload(
            "TSCE.FormulaArchive.stack_residual",
        ));
    }
    let root = stack
        .pop()
        .ok_or(NativeTableWireError::FormulaStackUnderflow)?;
    Ok(format!("={}", root.text))
}

fn format_cell_ref_node(
    node: &RawMessage,
    ctx: &FormulaDecompileContext<'_>,
) -> Result<String, NativeTableWireError> {
    let ref_bytes = node
        .get_bytes(11)
        .ok_or(NativeTableWireError::MalformedPayload(
            "TSCE.ASTNodeArchive.cell_ref",
        ))?;
    let rmsg = RawMessage::decode(ref_bytes)?;

    let table_prefix = if let Some(tuid_b) = rmsg.get_bytes(7) {
        let tuid = Uuid128::decode_tsp_uuid(tuid_b)?;
        if let Some(tname) = ctx.table_names.get(&tuid) {
            format!("{}::", quote_header_if_needed(tname))
        } else {
            String::new()
        }
    } else if let Some(tname) = rmsg.get_str(8)? {
        if !tname.is_empty() {
            format!("{}::", quote_header_if_needed(tname))
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let row_abs = rmsg.get_bool(3).unwrap_or(false);
    let col_abs = rmsg.get_bool(4).unwrap_or(false);

    let (row, col) = if let (Some(ruid_b), Some(cuid_b)) = (rmsg.get_bytes(5), rmsg.get_bytes(6)) {
        let ruid = Uuid128::decode_tsp_uuid(ruid_b)?;
        let cuid = Uuid128::decode_tsp_uuid(cuid_b)?;
        let uid_map = ctx.uid_map.ok_or(NativeTableWireError::UnresolvedUid {
            upper: ruid.upper,
            lower: ruid.lower,
        })?;
        let r = uid_map
            .resolve_row(ruid)
            .ok_or(NativeTableWireError::UnresolvedUid {
                upper: ruid.upper,
                lower: ruid.lower,
            })?;
        let c = uid_map
            .resolve_col(cuid)
            .ok_or(NativeTableWireError::UnresolvedUid {
                upper: cuid.upper,
                lower: cuid.lower,
            })?;
        (r, c)
    } else {
        let raw_row = rmsg.get_varint(1).unwrap_or(0);
        let raw_col = rmsg.get_varint(2).unwrap_or(0);
        let is_relative = rmsg.get_bool(9).unwrap_or(false);
        let r = if is_relative && !row_abs {
            let delta = decode_zigzag_i64(raw_row);
            let sum = (ctx.origin_row as i64).saturating_add(delta);
            if sum < 0 || sum > i64::from(u32::MAX) {
                return Err(NativeTableWireError::MalformedPayload(
                    "TSCE.CellRef.row_out_of_range",
                ));
            }
            sum as u32
        } else {
            u32::try_from(raw_row).map_err(|_| {
                NativeTableWireError::MalformedPayload("TSCE.CellRef.row_out_of_range")
            })?
        };
        let c = if is_relative && !col_abs {
            let delta = decode_zigzag_i64(raw_col);
            let sum = (ctx.origin_col as i64).saturating_add(delta);
            if sum < 0 || sum > i64::from(u32::MAX) {
                return Err(NativeTableWireError::MalformedPayload(
                    "TSCE.CellRef.col_out_of_range",
                ));
            }
            sum as u32
        } else {
            u32::try_from(raw_col).map_err(|_| {
                NativeTableWireError::MalformedPayload("TSCE.CellRef.col_out_of_range")
            })?
        };
        (r, c)
    };

    let row_1based = row
        .checked_add(1)
        .ok_or(NativeTableWireError::MalformedPayload(
            "TSCE.CellRef.row_overflow",
        ))?;

    if ctx.prefer_header_names && table_prefix.is_empty() {
        if let Some(hn) = ctx.header_names.and_then(|h| h.format_header_ref(row, col)) {
            return Ok(hn);
        }
    }

    let col_dollar = if col_abs { "$" } else { "" };
    let row_dollar = if row_abs { "$" } else { "" };
    Ok(format!(
        "{}{}{}{}{}",
        table_prefix,
        col_dollar,
        col_index_to_letters(col),
        row_dollar,
        row_1based
    ))
}

/// Decodes a `DataStore.f6` formula `TST.TableDataListArchive` into `key -> canonical formula string`.
pub fn decode_formula_datalist_f6(
    bytes: &[u8],
    ctx: &FormulaDecompileContext<'_>,
    budget: &SecurityBudget,
) -> Result<BTreeMap<u32, String>, NativeTableWireError> {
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
            .ok_or(NativeTableWireError::MalformedPayload("DataList.f6.key"))?
            as u32;
        if let Some(formula_bytes) = em.get_bytes(4).or_else(|| em.get_bytes(5)) {
            let decompiled = decompile_tsce_formula_archive(formula_bytes, ctx, budget)?;
            out.insert(key, decompiled);
        } else if let Some(raw_text) = em.get_str(3)? {
            out.insert(key, raw_text.to_string());
        }
    }
    Ok(out)
}
