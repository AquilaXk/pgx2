# Spec 09: Full V5 BNC Table Engine (`pgx2-table`) & TSCalculationEngine 250+ Formula DAG (`pgx2-calc`)

## 1. Scope & Clean-Room Invariants (Wave 5 — `pgx2 v0.9.0`, ABI `0x0009_0000`)

Wave 5 upgrades `pgx2` from basic rectangular text/number tables to a complete production clean-room Apple Pages / Numbers (`TST` + `TSCE`) table and spreadsheet engine across two new pure-Rust crates (`pgx2-table` and `pgx2-calc`), zero external dependencies (`Zero-3P`), `#![forbid(unsafe_code)]`, zero `.proto` files, and zero source comments.

All 6 real `.pages` fixtures (`swifttext_Sample.pages`, `emoji.pages`, `formatting.pages`, `kitchen-sink.pages`, `sample-content.pages`, `iwaread_go-magnetar.pages`) must decode, recalculate, slice across pages, and render pixel-aligned SVGs at `72 / 96 / 144` PPI with zero regressions.

## 2. Security Budgets (`pgx2-contracts` `v0.9.0`)

- `PGX2-B015` (`FormulaAstDepthExceeded`): `max_formula_ast_depth = 128` (strict) / `256` (batch).
- `PGX2-B016` (`FormulaEvalStepsExceeded`): `max_formula_eval_steps = 250_000` (strict) / `1_000_000` (batch).
- `PGX2-B017` (`TableCellBudgetExceeded`): `max_table_cells = 262_144` (strict) / `1_048_576` (batch).

## 3. `pgx2-table` Architecture (Full V5 BNC Tile Codec, Merge/Border/Format/Sort/Filter & Multi-Page Slicer)

1. **`bnc_v5.rs` — POPCNT-Indexed V5 BNC Binary Cell Serializer & 256x256 Sparse Tile Codec**
   - 12-byte Apple V5 BNC cell header (`version = 5`, `cell_type`, `extras_u16`, `reserved_u32`, `flags_u32`) + flag-gated variable payload (`0x0001` 128-bit decimal, `0x0002` IEEE `f64`, `0x0004` Mac 2001 epoch seconds `f64`, `0x0008..0x8_0000` 4-byte `u32` DataList keys).
   - `O(1)` `POPCNT` prefix-rank field jump (`extract_u32_key_o1`, `record_byte_len_o1`) avoiding sequential field branches when projecting a single column/key out of raw tile rows.
   - `TileRowOccupancy256` (`[u64; 4]`): 256-column presence bitset built from the `255 * 2B` `0xFFFF` sentinel offset directory for `trailing_zeros()` sparse non-empty cell iteration.
   - Multi-tile table assembly (`256` rows per tile, `Index/Tables/Tile-*.iwa` + `DataList-*.iwa` string, formula, style, format, rich-text tables) compatible with both native Apple V5 BNC `.pages` archives and legacy `pgx2` V0..V4 tables.

2. **`format_cond.rs` — Apple iWork Number/Currency/Date/Duration/Control Formatter & Conditional Styling**
   - `CellDataFormat`: Automatic, Number (thousands separator, fixed decimals, negative parens/red), Currency (`KRW ₩`, `USD $`, `JPY ¥`, `EUR €`), Accounting, Percentage, Scientific, Fraction (continued-fraction rational approximation), Base (`2..=36`), DateTime (Mac 2001 epoch <-> proleptic Gregorian `YYYY-MM-DD`, `YYYY년 M월 D일`, `HH:MM:SS`), Duration (`w/d/h/m/s`), and Interactive Controls (`Checkbox`, `StarRating 0..=5`, `Slider`, `Stepper`, `PopUpMenu`).
   - `ConditionalFormatRuleSet`: numeric comparisons (`GreaterThan`, `LessThan`, `Between`, `EqualTo`), text predicates (`TextContains`, `TextStartsWith`, `TextEndsWith`), statistical rules (`AboveAverage`, `BelowAverage`, `TopN`, `DuplicateValues`), producing `CellVisualOverride` (fill color, text color, bold/italic).

3. **`merge_border.rs` — Bitset Merge-Region Grid & CSS/Pages Priority Border Conflict Resolver**
   - `MergeRegionGrid`: validates disjoint rectangular cell merges (`MergeRegion { top_row, left_col, row_span, col_span }`), tracks covered interior cells via 64-bit word bitsets, redirects coordinate lookups to anchor `(top_row, left_col)`, and updates spans under row/column insert/delete.
   - `BorderConflictResolver`: resolves shared horizontal and vertical grid edges between adjacent cells, header/footer dividers, and outer table frame (`Hidden` wins over all, then `stroke_width_q26`, then `Double > Solid > Dashed > Dotted`, then `Cell > HeaderDivider > TableOutline > Gridline`).

4. **`sort_filter.rs` — Multi-Key Sort, Bitset Row Filter & Category Subtotal Grouping**
   - `RowVisibilityBitset` (`Vec<u64>`): 1 bit per row; `FilterPredicateSet` evaluates column predicates into `RowVisibilityBitset` for `popcnt` visible count and `tzcnt` visible row iteration without copying cell storage.
   - `MultiColumnSorter`: stable multi-column sort preserving frozen header and footer rows, ordering `Number < Text (Korean/Unicode codepoint) < Bool < Empty`.
   - `CategoryGrouper`: groups rows by key column and synthesizes collapsible summary subtotal rows (`SUM`, `AVERAGE`, `COUNT`, `MIN`, `MAX`).

5. **`page_slicer.rs` — Multi-Page Table Slicer & Pixel-Grid SVG Renderer**
   - Slices tall tables across page/column height budgets while repeating frozen `header_rows` on every continuation page, attaching `footer_rows` on the final slice, and preventing mid-merge horizontal cuts (pushing an indivisible merged row band cleanly to the next page when smaller than full page height).
   - Emits crisp `0.5px`-aligned SVG vector tables (`render_rich_table_slice_svg`) including merged cell `<rect>`/`<clipPath>` spans, per-edge resolved border strokes, conditional-format fills, right-aligned tabular numbers, interactive checkboxes (`☑`/`☐`), and 5-star vector ratings (`★★★★★`).

## 4. `pgx2-calc` Architecture (`TSCalculationEngine` 250+ Formula Compiler, RPN VM & Bitset Dependency DAG)

1. **`address.rs` & `value.rs` — A1 / Header-Name Coordinates & IEEE/Matrix `CalcValue`**
   - `CellCoord`, `CellRef` (relative/absolute `$A$1`, optional table/sheet qualifier `Table 1::B2`), `RangeRef` (`A1:D20`, full-column `B:B`, full-row `3:3`), and `CalcValue` (`Empty`, `Number(f64)`, `Text(String)`, `Bool(bool)`, `DateSerial(f64)`, `DurationSec(f64)`, `Array(CalcMatrix)`, `Error(CalcError)` with `#DIV/0!`, `#VALUE!`, `#REF!`, `#NAME?`, `#NUM!`, `#N/A`, `#CYCLE!`).

2. **`lexer_parser.rs` & `bytecode.rs` — Formula Tokenizer, Pratt Parser & Stack RPN Bytecode VM**
   - Pratt operator-precedence parser enforcing `PGX2-B015` (`max_formula_ast_depth`), supporting unary `+/-`, postfix `%`, `^` (right-associative), `* /`, `+ -`, `&` string concat, `= <> < <= > >=`, array literals `{1,2;3,4}`, and variadic function calls `FN(arg1, arg2, ...)`.
   - Compiles AST once into compact flat `FormulaBytecode` (`Vec<RpnOp>`) + extracted `DependencyFootprint` (point refs + rectangular ranges) so repeated recalculations execute linearly in a stack VM with `PGX2-B016` step budgeting and zero AST recursion.

3. **`functions_*.rs` — 255 Built-In Apple iWork / Numbers / Excel-Compatible Functions**
   - `fn_math.rs` (64 functions): `SUM`, `AVERAGE`, `MIN`, `MAX`, `COUNT`, `COUNTA`, `COUNTBLANK`, `SUMPRODUCT`, `SUMSQ`, `SUMX2MY2`, `SUMX2PY2`, `SUMXMY2`, `ABS`, `SIGN`, `ROUND`, `ROUNDUP`, `ROUNDDOWN`, `MROUND`, `CEILING`, `FLOOR`, `TRUNC`, `INT`, `MOD`, `QUOTIENT`, `POWER`, `SQRT`, `SQRTPI`, `CBRT`, `HYPOT`, `EXP`, `LN`, `LOG`, `LOG10`, `LOG2`, `FACT`, `FACTDOUBLE`, `COMBIN`, `PERMUT`, `GCD`, `LCM`, `EVEN`, `ODD`, `PI`, `TAU`, `DEGREES`, `RADIANS`, `SIN`, `COS`, `TAN`, `ASIN`, `ACOS`, `ATAN`, `ATAN2`, `SINH`, `COSH`, `TANH`, `ASINH`, `ACOSH`, `ATANH`, `COT`, `CSC`, `SEC`, `RANDBETWEEN`, `ROMAN`, `ARABIC`, `BASE`, `DECIMAL`, `SUBTOTAL`, `PRODUCT`, `MULTINOMIAL`, `SERIESSUM`.
   - `fn_stats.rs` (52 functions): `MEDIAN`, `MODE`, `STDEV`, `STDEVP`, `STDEV.S`, `STDEV.P`, `VAR`, `VARP`, `VAR.S`, `VAR.P`, `AVEDEV`, `DEVSQ`, `GEOMEAN`, `HARMEAN`, `KURT`, `SKEW`, `LARGE`, `SMALL`, `PERCENTILE`, `PERCENTILE.INC`, `PERCENTILE.EXC`, `QUARTILE`, `QUARTILE.INC`, `RANK`, `PERCENTRANK`, `CORREL`, `COVAR`, `COVARIANCE.P`, `COVARIANCE.S`, `SLOPE`, `INTERCEPT`, `RSQ`, `STEYX`, `FORECAST`, `STANDARDIZE`, `FISHER`, `FISHERINV`, `NORMDIST`, `NORMSDIST`, `NORM.S.INV`, `POISSON`, `BINOMDIST`, `EXPON.DIST`, `CONFIDENCE`, `TRIMMEAN`, `COUNTIF`, `COUNTIFS`, `SUMIF`, `SUMIFS`, `AVERAGEIF`, `AVERAGEIFS`, `MAXIFS`, `MINIFS`.
   - `fn_logic_lookup.rs` (50 functions): `IF`, `IFS`, `IFERROR`, `IFNA`, `AND`, `OR`, `NOT`, `XOR`, `SWITCH`, `TRUE`, `FALSE`, `ISBLANK`, `ISERROR`, `ISERR`, `ISNA`, `ISNUMBER`, `ISTEXT`, `ISLOGICAL`, `ISNONTEXT`, `ISEVEN`, `ISODD`, `N`, `NA`, `TYPE`, `ERROR.TYPE`, `COALESCE`, `VLOOKUP`, `HLOOKUP`, `XLOOKUP`, `LOOKUP`, `INDEX`, `MATCH`, `XMATCH`, `CHOOSE`, `ROW`, `COLUMN`, `ROWS`, `COLUMNS`, `ADDRESS`, `TRANSPOSE`, `MMULT`, `MDETERM`, `MUNIT`, `UNIQUE`, `SORT`, `FILTER`, `TAKE`, `DROP`, `FLATTEN`, `SEQUENCE`.
   - `fn_text_date.rs` (56 functions): `LEN`, `LENB`, `LEFT`, `RIGHT`, `MID`, `TRIM`, `CLEAN`, `LOWER`, `UPPER`, `PROPER`, `CONCAT`, `CONCATENATE`, `TEXTJOIN`, `REPT`, `SUBSTITUTE`, `REPLACE`, `FIND`, `SEARCH`, `EXACT`, `VALUE`, `NUMBERVALUE`, `TEXT`, `FIXED`, `DOLLAR`, `WON`, `CHAR`, `CODE`, `UNICODE`, `UNICHAR`, `TEXTBEFORE`, `TEXTAFTER`, `TEXTSPLIT`, `REVERSE`, `PADLEFT`, `PADRIGHT`, `DATE`, `TIME`, `YEAR`, `MONTH`, `DAY`, `HOUR`, `MINUTE`, `SECOND`, `WEEKDAY`, `ISOWEEKNUM`, `EDATE`, `EOMONTH`, `DAYS`, `DAYS360`, `DATEDIF`, `NETWORKDAYS`, `WORKDAY`, `YEARFRAC`, `DURATION`, `DUR2HOURS`, `DUR2MINUTES`, `DUR2SECONDS`, `DUR2DAYS`, `DUR2WEEKS`, `STRIPDURATION`.
   - `fn_finance_eng.rs` (44 functions): `PMT`, `IPMT`, `PPMT`, `PV`, `FV`, `NPV`, `XNPV`, `IRR`, `MIRR`, `RATE`, `NPER`, `EFFECT`, `NOMINAL`, `SLN`, `SYD`, `DDB`, `DB`, `CUMIPMT`, `CUMPRINC`, `DOLLARDE`, `DOLLARFR`, `CAGR`, `ROI`, `PDURATION`, `RRI`, `BITAND`, `BITOR`, `BITXOR`, `BITLSHIFT`, `BITRSHIFT`, `BITNOT32`, `DEC2BIN`, `DEC2HEX`, `DEC2OCT`, `BIN2DEC`, `HEX2DEC`, `OCT2DEC`, `BIN2HEX`, `HEX2BIN`, `DELTA`, `GESTEP`, `ERF`, `ERFC`, `CONVERT`, `COMPLEX`, `IMREAL`, `IMAGINARY`, `IMABS`, `IMSUM`, `IMSUB`, `IMPRODUCT`, `IMDIV`, `IMCONJUGATE`.

4. **`dag_engine.rs` — 64-Bit Dirty Subgraph Bitset & Topological Incremental Workbook Engine**
   - `CalcWorkbook`: holds 1..N named `CalcSheetGrid` tables, compiled `FormulaBytecode` cache, reverse-dependency adjacency lists (`precedent -> dependents`), and `DirtyCellBitset` (`Vec<u64>`).
   - `recalc_dirty()`: propagates dirty bits along reverse edges via bitset queue, runs topological Kahn ordering on the dirty induced subgraph only, marks any remaining cycle participants `#CYCLE!`, and evaluates only dirty cells in `O(|dirty_subgraph|)`.

## 5. Optimizer, CLI & Conformance (`suite_85..suite_100`)

- `pgx2-query`: `TableDirtySubgraphEvalPlan` & `BncPopcntColumnProjectionScan` with `EXPLAIN` / `EXPLAIN ANALYZE`.
- `pgx2-cli`: `inspect-table <in.pages> [--eval]` + 3 Wave 5 7-run benchmarks (`BENCH_BNC_V5_POPCNT_SCAN`, `BENCH_CALC_DAG_INCREMENTAL_4096C`, `BENCH_TABLE_FILTER_BITSET_8192R`).
- `pgx2-conformance/src/wave5_table_calc.rs`: `suite_85..suite_100` (16 behavior suites across all 6 real `.pages` fixtures + V5 BNC roundtrip, 255+ function domains, cross-table refs, `#CYCLE!` safety, incremental dirty DAG recalc, merged/bordered/conditionally-formatted multi-page table slicing, sort/filter/category subtotals, and Pages `'09` formula/merge roundtrip).
