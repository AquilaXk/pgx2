# Spec 08: Dual-Mode WP/PageLayout Pagination, Section Masters, Linked Frames & TOC (`Wave 4` / `v0.8.0`)

## 1. Scope & Clean-Room Invariants
- **Wave 4 Target**: `pgx2 v0.8.0` (`abi_version_hex = 0x0008_0000`, `active_wave = 4`), advancing cumulative pure-Rust workspace volume from `59,756` LOC (`Wave 3`) toward `~80,000+` LOC with zero external crates (`Zero-3P`), `#![forbid(unsafe_code)]`, zero `.proto` files, and zero comments in `.rs` files.
- **Architectural Problem**: Real Apple Pages 5-15 (`TP.DocumentArchive` `10000`) operates in two distinct layout regimes controlled by field `#38` (`has_body: bool`):
  1. **Word-Processing Mode (`has_body = true`)**: Primary `TSWP.StorageArchive` (`2001`) flows continuously across multi-column `TP.SectionArchive` (`10011`) pages while anchoring inline/floating `TSD` drawables, linked `TSWP.ShapeInfoArchive` (`2011`) text threads, automatic `TSWP.TOCInfoArchive` tables of contents, and page-bottom footnotes / section-end or document-end endnotes.
  2. **Page-Layout DTP Mode (`has_body = false`)**: Body text flow is absent; every page is an explicit canvas (`CanvasPageSpec`) inheriting background drawables and 3-slot `[Left | Center | Right]` headers/footers from a `SectionMasterSet` (`TP.PageMasterArchive` `10015`) while arbitrary multi-page stories stream across ordered chains of `LinkedTextFrame` boxes (`thread_id`, `order_in_thread`).

## 2. Core Data Shapes (`pgx2-model`)
1. **`page_master.rs` (`DocumentMode`, `FacingPagesSpec`, `SectionMasterSet`, `SmartFieldToken`)**:
   - `DocumentMode`: `WordProcessing` (`TP.DocumentArchive.#38 == true`, default when omitted in older archives that still carry `#4` `body_storage`) vs `PageLayout` (`#38 == false`).
   - `FacingPagesSpec`: `enabled` (`TP.DocumentArchive.#39`), `inner_margin_pt`, `outer_margin_pt`, `binding_gutter_pt`, `creep_per_sheet_pt`, `start_on_recto` (`OddPage` vs `EvenPage` blank-verso insertion).
   - `SectionPageNumbering`: `ContinueFromPrevious` vs `RestartAt(u32)`, formatted in `Arabic`, `RomanLower`, `RomanUpper`, `AlphaLower`, `AlphaUpper`, `KoreanGanada`, or `CjkIdeograph`.
   - `MasterHeaderFooterTriad`: 3 horizontal flex-tab cells (`left`, `center`, `right`) for `FirstPage`, `EvenVersoPage`, and `OddRectoPage` variants, controlled by `hide_on_first_page`, `match_previous_section`, and `different_left_right`, with inline `SmartFieldToken` (`PageNumber`, `TotalPages`, `SectionNumber`, `SectionPages`, `DocumentTitle`, `SectionTitle`, `IsoDate`).
   - `MasterBackgroundSpec`: solid/linear-gradient fill + watermark text/drawable stamps rendered underneath body and floating layers on every page governed by that section master.
2. **`linked_thread.rs` (`LinkedTextThreadGraph`, `LinkedTextFrame`, `ThreadStoryStorage`, `CanvasPageSpec`)**:
   - Models Apple Pages linked text boxes (`thread_id: u32`, `order_in_thread: u32`, color-coded thread tag `0..8`): multiple `LinkedTextFrame` boxes placed across arbitrary `(page_index, rect_pt)` coordinates share one `ThreadStoryStorage` (`UTF-8` text + paragraph styles + character styles + inline links).
   - Enforces `SecurityBudget` `PGX2-B012` (`max_linked_frame_hops = 512`) and cycle-free topological ordering (`order_in_thread` renormalization on frame insert, delete, split, or reorder).
   - Provides `CanvasPageSpec` list for `DocumentMode::PageLayout` so blank or master-backed DTP pages exist independently of body paragraphs.
3. **`toc_endnote.rs` (`TocSpec`, `TocEntryRecord`, `EndnoteSpec`, `FootnotePlacementKind`)**:
   - `TocScope`: `WholeDocument` vs `CurrentSection` vs `ToNextToc`, matching heading paragraph styles (`Heading 1..6` or custom style IDs) with configurable `TocLeaderKind` (`None`, `Dots`, `Dashes`, `Underline`), indent per level, number visibility, and internal `#page-N-anchor-M` SVG/PDF target anchors.
   - `FootnotePlacementKind`: `PageBottomFootnote` (with long-footnote cross-page split + continuation rule), `SectionEndnote` (flushed at each section boundary), and `DocumentEndnote` (flushed on dedicated endnote pages at document tail), with `Continuous`, `RestartPerPage`, and `RestartPerSection` numbering in `Arabic`, `RomanLower`, or `TypographicSymbols` (`*`, `†`, `‡`, `§`).

## 3. Low-Level Bit Optimizations & Solvers (`pgx2-layout` & `pgx2-query`)
1. **`ParagraphBreakConstraintMask` (`u64`-Packed Keep/Widow/Orphan Bitset in `keep_widow_solver.rs`)**:
   - Packs per-paragraph break flags (`keep_with_next`, `keep_lines_together`, `page_break_before`, `column_break_before`, `is_heading`, `has_footnotes`, `widow_min_2..4`, `orphan_min_2..4`) into a dense 64-bit register word + `u64` run-chain bitmask across 64-paragraph blocks so `keep_with_next` lookahead chains resolve via `(chain_mask >> idx).trailing_ones()` in `O(1)` register ops instead of backward heap backtracking.
   - Includes `O(log H)` fixed-point Q26.6 binary-search multi-column height balancer for continuous section breaks and final-page balanced columns, plus cross-page split solver for oversized footnotes.
2. **`LinkedFrameCapacityMask64` & Multi-Frame Stream Solver (`frame_threader.rs`)**:
   - Streams `ThreadStoryStorage` paragraphs and shaped glyph lines across an ordered chain of `LinkedTextFrame` boxes (`0..K`), supporting per-frame multi-column sub-slots (`internal_columns >= 1`), padding, interior wrap contours, external `ContourWrapBitGrid` obstacles, `u64` saturated-frame bitmasks (`popcnt` active frames, `tzcnt` first non-full frame for incremental typing), overflow port glyph (`[+]`) detection, and cross-frame UTF-16 caret/selection hit-testing.
3. **2-Pass `u64`-Digest Fixed-Point TOC Paginator (`toc_paginator.rs`)**:
   - Bounded by `PGX2-B013` (`max_toc_fixedpoint_passes = 4`). Computes a 64-bit FNV-1a digest of `(heading_block_idx, resolved_display_page_number)` pairs after Pass 1; when Pass-1 TOC line count equals the estimated TOC slot count (or Pass-2 digest matches Pass-1), terminates immediately in 1 or 2 passes without redundant 3rd/4th full-document pagination.
4. **Recto/Verso Spread & Master Resolver (`master_header_footer.rs`)**:
   - Resolves mirrored inner/outer margins + binding gutter + creep offset in `Q26Pt` (`1/64 pt`), auto-inserts blank verso parity pages when a section requires `OddRecto` start, expands 3-slot `[Left | Center | Right]` header/footer tokens into positioned `LayoutLine` runs at `72 / 96 / 144` PPI, and renders side-by-side two-up facing book spreads to SVG.
5. **Cost-Based Query Optimizer (`pgx2-query` Wave 4 Operators)**:
   - `PagePrefixDigestReuseScan`: maintains a 64-bit per-page content+geometry digest vector and 64-bit dirty-page bitmask so localized single-section or single-thread edits reuse untouched prefix pages and clean linked threads in `O(1)` bitmask scans.
   - `TocDigestEarlyExitPlan`: predicts TOC line-height footprint before body layout and records fixed-point pass count + saved pagination work in `EXPLAIN` / `EXPLAIN ANALYZE`.

## 4. Public DX, CLI & Conformance Verification (`suite_69..suite_84`)
- **`pgx2` Facade**: fluent builders for switching `DocumentMode::PageLayout`, configuring facing spreads, section masters, 3-slot headers/footers with `{page}/{pages}`, creating multi-page linked text frame threads, inserting automatic TOCs, configuring section/document endnotes, and rendering single-page or two-up facing-spread SVGs.
- **`pgx2-cli`**: new subcommand `inspect-layout <in.pages> [--spread]` plus 3 new 7-run interleaved benchmarks (`BENCH_LINKED_THREAD_FLOW`, `BENCH_TOC_FIXEDPOINT_CONVERGENCE`, `BENCH_PAGE_PREFIX_REUSE`).
- **Conformance (`suite_69..suite_84`)**: 16 behavior-level suites covering all 6 real `.pages` samples + dual-mode WP/PageLayout roundtrip, facing-page mirrored margins & recto parity blank pages, 3-slot first/even/odd master headers/footers & smart fields, multi-page linked text frame overflow/reflow/hit-testing, keep-with-next/widow/orphan DP & balanced columns, long-footnote cross-page splits & section/document endnotes, multi-page TOC ripple fixed-point convergence, Pages `'09` dual-mode bridge parity, and incremental `PagePrefixDigestReuseScan` equivalence.
