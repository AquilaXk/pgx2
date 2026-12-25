# Clean-Room Specification 10: TSCharts 2D/Dual-Axis Vector Charts & EquationKit LaTeX/MathML Typesetter (Wave 6 / v0.10.0)

## 1. Scope & Clean-Room Provenance
Wave 6 (`pgx2 v0.10.0`, ABI `0x000A_0000`) adds two Zero-3P (`#![forbid(unsafe_code)]`, zero-comment, zero-`.proto`) production subsystems:
1. **`pgx2-chart`**: Clean-room 2D, stacked, percent-stacked, scatter/bubble, pie/donut, radar, and dual-axis combo vector chart engine modeled from public mathematics (Heckbert/Wilkinson nice-number axis ticks, Fritsch-Carlson monotone cubic Hermite interpolation, Sveinn Steinarsson Largest-Triangle-Three-Buckets decimation, OLS/polynomial/log-linear regression) and observable Apple Pages chart capabilities (live `CalcWorkbook` / `TableSheetModel` range binding, dual Y-axis synchronized gridlines, harmonic palettes, data labels, error bars, and pixel-grid snapped `72 / 96 / 144` PPI SVG emission).
2. **`pgx2-equation`**: Clean-room LaTeX & MathML 3 bidirectional equation engine modeled from Knuth TeX Appendix G mathematical typesetting rules (4 math styles `Display`, `Text`, `Script`, `ScriptScript` with cramped variants, math-axis `0.25 em` fraction/operator centering, 8x8 inter-atom `mu` spacing matrix packed into a `[u32; 8]` bit-LUT, radical clearance & vinculum overbars, stretchy delimiters, n-ary limits vs side scripts, and `matrix`/`pmatrix`/`bmatrix`/`vmatrix`/`cases`/`aligned` environments) plus Apple Pages EquationKit dual LaTeX + MathML archive storage and baseline-shifted inline paragraph embedding (`baseline_shift_pt`).

## 2. Wire & Legacy Pages '09 Storage Contracts
- Clean-room IWA message identifiers (strictly avoiding reserved native `10_000..10_099` and `6_000..6_299`):
  - `MSG_CHART_ARCHIVE = 10_821`: Stores chart UUID/title, `ChartKind`, frame geometry/anchor (`PageFloating` or `TextAnchored` via `MSG_DRAWABLE_ATTACHMENT = 2011`), palette/legend/axis config, literal series payloads, and live `TableRangeBinding` references (`table_name`, category range, series value ranges).
  - `MSG_EQUATION_ARCHIVE = 10_822`: Stores raw LaTeX source, canonical MathML 3 Presentation XML, display-vs-inline mode, base font size (`pt`), text color, cached `TypesetEquation` box metrics (`width_pt`, `ascent_pt`, `descent_pt`, `baseline_shift_pt`), and attachment/floating anchor metadata.
- Legacy Pages '09 (`index.xml`):
  - `<sf:chart-info>` and `<sf:equation>` elements roundtrip bidirectionally through `pgx2-legacy09`.

## 3. Bit-Level & Query-Optimizer Algorithms
1. **`LabelOccupancyBitGrid` (`pgx2-chart`)**: 2D spatial bit-grid over `[u64]` words (`4 pt` cell resolution) testing candidate data-label and pie-callout bounding boxes in `O(1)` register `AND` operations (`(word & mask) == 0`) to nudge or cull colliding labels deterministically without `O(N^2)` pairwise rectangle scans.
2. **`ExtremaKeepBitset` + LTTB Decimation (`pgx2-chart`)**: Bitset marking local min/max extrema combined with Largest-Triangle-Three-Buckets decimation for high-density (`> 512` point) line/area/scatter series so visual peaks/valleys survive downsampling verbatim.
3. **Bit-Packed 8x8 TeX Atom Spacing LUT (`pgx2-equation`)**: Packs Knuth's 8x8 `(LeftAtomClass, RightAtomClass) -> SpacingRule` table (`0 = none`, `1 = thin 3mu`, `2 = med 4mu (text/display only)`, `3 = thick 5mu (text/display only)`, `7 = invalid`) into 8 `u32` words (`4 bits` per pair), resolving inter-atom horizontal glue in a single shift-and-mask (`(ATOM_SPACE_LUT[left] >> (right * 4)) & 0xF`) with zero branches or hash lookups.
4. **64-Bit FNV-1a Memoization Digests (`ChartDigest64` & `EquationDigest64` in `pgx2-query`)**: Incremental layout and query plans skip chart data re-layout and equation TeX box typesetting whenever bound table values and LaTeX source digests match cached entries.

## 4. Security Budgets (`pgx2-contracts v0.10.0`)
- `PGX2-B018` (`ChartDataPointBudgetExceeded`): `max_chart_data_points = 65_536` (strict) / `262_144` (batch).
- `PGX2-B019` (`EquationAstDepthExceeded`): `max_equation_ast_depth = 96` (strict) / `192` (batch).
- `PGX2-B020` (`EquationNodeBudgetExceeded`): `max_equation_nodes = 8_192` (strict) / `32_768` (batch).
