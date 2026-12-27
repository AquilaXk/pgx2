# Pixel Parity & Determinism Report (`pgx2`)

This report explicitly separates **Cross-Target Determinism** (native CLI vs browser WASM) from **Embedded Preview / QuickLook Visual Similarity** (rendered pages vs fixture preview oracles). Remaining worst-case rendering gaps and architecture trade-offs are tracked in [docs/QUALITY_QUEUE.md](QUALITY_QUEUE.md).

## 1. Cross-Target Determinism (`Native CLI <-> Browser WASM 0-LSB`)

- **Native CLI PNG == Browser WASM RGBA8 (`0-LSB` parity)**: Both native `pgx2-cli render-png` and browser `pgx2_wasm.wasm` (`renderPageRgbaZeroCopy`) execute the exact same `pgx2-font`, `pgx2-shaping`, `pgx2-layout`, and `pgx2-raster` fixed-point `Q26.6` pipeline (`4x4` POPCNT subpixel antialiasing). Verified continuously in `npm test` (`web/tests/pgx2-wasm.test.mjs`) with **0 differing bytes (`100.000%` 0-LSB match)**.
- **Bundled OFL Reference Font (`assets/fonts/Carlito-*.ttf`)**: Four SIL OFL 1.1 weights (`Regular`, `Bold`, `Italic`, `BoldItalic`) are bundled under `assets/fonts/` and paired with clean-room per-ASCII substitute metric calibration (`SubstituteFontMetrics` in `pgx2-font`) when standing in for unavailable document fonts on headless Linux CI (`--font-dir assets/fonts --no-system-fonts`) and WASM.
- **Byte-Reproducible PDF 1.7**: Running `pgx2-cli export-pdf` twice on identical inputs produces byte-for-byte identical ISO 32000-1 PDF 1.7 files (`cmp -s` verified in CI `visual-and-determinism-gate`).

## 2. Continuous Self-Roundtrip & Post-Edit Reopen Visual Gates (`ci.yml` & `regression.yml`)

Every push and pull request runs `visual-and-determinism-gate` (`ci.yml`, `ubuntu-latest`) and deep reopen verification (`regression.yml`, both `ubuntu-latest` and `macos-latest`):

1. `pgx2-cli init-sample` + real corpus `roundtrip` archives (`sample-content`, `native_korean_typography`, `native_wp_korean_table_image`, `kitchen-sink`)
2. `pgx2-cli validate --strict --json`, `pgx2-cli diff`, and **run-level structural AST diffing** (`pgx2-corpus::StyledRunAst`: run text, font family, font size, bold, italic, underline, strikethrough, color, superscript/subscript, hyperlink URL, and footnote markers)
3. `pgx2-cli render-png --dpi 96 --parallel` + `pgx2-cli render-diff --threshold 0.5` (measured `0.0000%` mismatch, `SSIM = 1.000000`)
4. `reopen_edit_visual_parity` (`pgx2-conformance`): applies live text edits (`replace_utf16`), saves `.pages` bytes, reopens under strict `SecurityBudget`, and verifies exact edited run-level AST/text preservation plus `SSIM >= 0.9999` (`0.00%` pixel diff) against the in-memory post-edit render
5. `pgx2-cli export-pdf` × 2 + `cmp -s` byte-reproducibility check

## 3. Embedded Preview / QuickLook Visual Similarity (`regression.yml`)

> **Oracle scope honesty**: All metrics below compare `pgx2` renders against fixture-embedded `preview.jpg`, `QuickLook/Preview.pdf`, `QuickLook/Thumbnail.jpg`, or macOS `qlmanage` thumbnails. **`0` automated live desktop-app renders run in cloud CI**; interactive desktop reopen verification (`.github/workflows/pages-reopen-macos.yml`) is opt-in on a self-hosted macOS runner (`workflow_dispatch` only, validated by `scripts/check_release_workflow.py`).

Every fixture is verified at one fixed global DPI (`--dpi 96`) against independent archive physical page dimensions (`sl:slprint-info` for Legacy `'09`, `TP.DocumentArchive` f32 fields 30/31 for IWA) before visual comparison:

- **Absolute physical page-size gate (`<= 2.0pt`)**: **`20/20`** fixtures pass on both fixed-DPI PNG (`px * 72 / 96`) and `pgx2-cli export-pdf` `pdfinfo` MediaBox/CropBox (measured max delta `0.36pt`; zero DPI normalization hiding).
- **Zero bilinear resizing & exact-dimension accounting**: exact fixed-DPI pixel alignment within `<= 2px` rounding pad/crop only, while explicitly reporting pre-pad/crop `0px`-delta exact dimension matches (`11/25` = `44.0%` on Linux, `12/26` = `46.15%` on macOS; A4 `595pt` rounds to `793px` at 96 DPI vs `794/795px` in `QuickLook/Preview.pdf`).
- **Strict `FG Exact` first vs relaxed similarity metrics**: reports foreground exact ink match `FG Exact` (`diff == 0` RGB on ink union `luma < 240`) first alongside `fgSSIM8`, `InkIoU`, `SSIM8`, `within16`, and whole-page `exact_pct`. Zero pages achieve 100% `0-LSB` identity against external reference previews (`mean_fg_exact_pct` is `4.58%` Linux bundled `Carlito` / `7.91%` macOS system fonts) due to 4×4 POPCNT antialiasing (17 discrete alpha levels), pure-Rust OpenType shaping vs OS CoreText, and sRGB compositing vs ColorSync.
- **Expanded page-count & duplicate-fixture accounting**: **`7/7` (`100.0%`)** exact multi-page match across all `QuickLook/Preview.pdf` oracles, PLUS **`11/11` (`100.0%`)** `Metadata/Properties.plist` (`isMultiPage`) consistency across single-image IWA thumbnail fixtures (`single_page_oracle_only`, explicitly reporting `15` uncompared pages out of `40` generated on Linux / `41` on macOS). Identical directory-bundle/zip pair (`native_dir_bundle.pages` == `native_wp_korean_table_image.pages`) is flagged as a duplicate and deduplicated `unique_mean_*` aggregates are reported alongside the full corpus.
- **Monotonic baseline guard & dual-platform ratchets (`docs/visual-baseline.json`)**: `--write-baseline` refuses to drop fixtures or lower any per-doc/per-page metric without explicit `--allow-regression --reason "..."`.
- **Distinct variant guard**: `--require-distinct-tika-variants` verifies all 6 header/footer/footnote/comment fixtures render distinctly.

### Platform Summary (Linux CI-Enforced First, Side-by-Side with macOS)

| Metric | Linux CI Enforced (`ubuntu-latest`, bundled `Carlito`) | macOS CI Enforced (`macos-latest`, OS system fonts) |
| :--- | :---: | :---: |
| Live Desktop-App Renders in Cloud CI | **`0`** (embedded preview / PDF / thumbnail oracles only) | **`0`** (embedded preview / PDF / `qlmanage` oracles; desktop app is opt-in self-hosted) |
| Fixtures / Unique Fixtures Compared | **`19` (`18` unique, `1` dup)** (`native_wp_legacy09` lacks embedded preview without `qlmanage`) | **`20` (`19` unique, `1` dup)** (`0` missing oracles) |
| Pages Compared / Generated (`Uncompared`) | **`25` / `40` (`15` uncompared)** | **`26` / `41` (`15` uncompared)** |
| Exact Dimension Match (`0px` delta, pre-pad/crop) | **`11/25` (`44.0%`)** | **`12/26` (`46.15%`)** |
| Physical Page Size (`<= 2.0pt`) | **`20/20` (`100.0%`)** | **`20/20` (`100.0%`)** |
| PDF Multi-Page Count Match | **`7/7` (`100.0%`)** | **`7/7` (`100.0%`)** |
| Single-Image `isMultiPage` Match (`single_page_oracle_only`) | **`11/11` (`100.0%`)** (`12` thumbnail fixtures) | **`11/11` (`100.0%`)** (`13` thumbnail fixtures) |
| Mean Strict 0-LSB **`FG Exact`** / `Whole Exact` (`diff == 0`) | **`4.58%`** / `87.63%` (unique: `3.88%` / `87.96%`) | **`7.91%`** / `86.40%` (unique: `7.34%` / `86.62%`) |
| Mean Foreground **`fgSSIM8`** | **`0.4000`** (unique: `0.3933`, gate `>= 0.380`) | **`0.5678`** (unique: `0.5646`, gate `>= 0.545`) |
| Mean **`Ink IoU`** | **`0.4946`** (unique: `0.4834`, gate `>= 0.475`) | **`0.6335`** (unique: `0.6265`, gate `>= 0.610`) |
| Mean Whole-Page **`SSIM8`** | **`0.8767`** (unique: `0.8755`, gate `>= 0.860`) | **`0.9027`** (unique: `0.9015`, gate `>= 0.890`) |
| Mean `fg within16` / `within16` | **`15.91%` / `92.72%`** (unique: `14.52%` / `92.73%`) | **`25.21%` / `93.23%`** (unique: `24.15%` / `93.23%`) |
| Mean `MAE (RGB)` | **`7.71`** (unique: `7.75`) | **`6.41`** (unique: `6.50`) |
| Per-Doc Floors (`SSIM8` / `fgSSIM8` / `InkIoU`) | **`0.6391` / `0.0750` / `0.2548`** (gates: `0.620`/`0.065`/`0.235`) | **`0.6330` / `0.0783` / `0.2654`** (gates: `0.620`/`0.070`/`0.250`) |

### Per-Fixture Breakdown (Linux CI Bundled-Font vs macOS System Fonts; `FG Exact` / `fgSSIM8` / `InkIoU` / `SSIM8`)

| Corpus Fixture | Pages | Phys Δ (`pt`) | Linux CI `FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` | macOS `FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` |
| :--- | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `1/4` | `0.22, 0.36` | `3.05%` / `0.0750` / `0.3416` / `0.9945` | `12.83%` / `0.4796` / `0.6130` / `0.9968` |
| `swifttext_Sample.pages` | `1/1` | `0.22, 0.36` | `0.91%` / `0.3241` / `0.4356` / `0.9906` | `3.02%` / `0.5296` / `0.6210` / `0.9935` |
| `emoji.pages` | `1/1` | `0.22, 0.36` | `6.52%` / `0.3894` / `0.4626` / `0.9908` | `9.96%` / `0.5358` / `0.6036` / `0.9929` |
| `native_pages/native_korean_typography.pages` | `1/1` | `0.22, 0.36` | `2.25%` / `0.0768` / `0.2778` / `0.9380` | `8.78%` / `0.7056` / `0.7128` / `0.9815` |
| `native_pages/native_page_layout.pages` | `1/1` | `0.22, 0.36` | `5.04%` / `0.3661` / `0.4548` / `0.9727` | `7.60%` / `0.4688` / `0.5369` / `0.9758` |
| `apache_tika/testPagesLayout.pages` | `1/1` | `0.00, 0.00` | `4.32%` / `0.6472` / `0.8763` / `0.9611` | `4.34%` / `0.6491` / `0.8758` / `0.9612` |
| `formatting.pages` | `1/2` | `0.22, 0.36` | `2.74%` / `0.5477` / `0.5792` / `0.9175` | `4.58%` / `0.6370` / `0.6691` / `0.9338` |
| `apache_tika/testPagesComments.pages` | `2/2` | `0.25, 0.25` | `4.03%` / `0.5207` / `0.5311` / `0.8728` | `8.15%` / `0.7299` / `0.6995` / `0.9293` |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `0.22, 0.36` | `17.17%` / `0.5189` / `0.6970` / `0.8974` | `18.72%` / `0.6295` / `0.7673` / `0.9252` |
| `native_pages/native_wp_korean_table_image.pages` *(dup of bundle)* | `1/1` | `0.22, 0.36` | `17.17%` / `0.5189` / `0.6970` / `0.8974` | `18.72%` / `0.6295` / `0.7673` / `0.9252` |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `2/2` | `0.25, 0.25` | `3.60%` / `0.4902` / `0.4997` / `0.8536` | `8.64%` / `0.7333` / `0.6849` / `0.9221` |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `2/2` | `0.25, 0.25` | `3.60%` / `0.4900` / `0.4997` / `0.8535` | `8.64%` / `0.7329` / `0.6849` / `0.9219` |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `2/2` | `0.25, 0.25` | `3.59%` / `0.4892` / `0.4990` / `0.8529` | `8.63%` / `0.7313` / `0.6839` / `0.9213` |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `0.22, 0.36` | *phys-size verified (no embedded preview)* | `14.05%` / `0.5826` / `0.7720` / `0.9152` |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `2/2` | `0.25, 0.25` | `4.02%` / `0.5043` / `0.5122` / `0.8549` | `7.91%` / `0.6988` / `0.6723` / `0.9123` |
| `kitchen-sink.pages` | `1/2` | `0.22, 0.36` | `1.30%` / `0.2916` / `0.4098` / `0.8277` | `2.82%` / `0.5100` / `0.5648` / `0.8806` |
| `apache_tika/testPages.pages` | `2/2` | `0.25, 0.25` | `4.47%` / `0.4320` / `0.4956` / `0.8235` | `7.13%` / `0.4786` / `0.5587` / `0.8310` |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `1/2` | `0.25, 0.25` | `0.00%` / `0.6098` / `0.6122` / `0.8377` | `0.00%` / `0.5978` / `0.6469` / `0.8303` |
| `iwaread_go-magnetar.pages` | `1/9` | `0.22, 0.36` | `2.99%` / `0.2207` / `0.2548` / `0.6810` | `3.41%` / `0.2184` / `0.2654` / `0.6703` |
| `apache_tika/testPages2013.pages` | `1/2` | `0.25, 0.25` | `0.18%` / `0.0865` / `0.2621` / `0.6391` | `0.26%` / `0.0783` / `0.2701` / `0.6330` |
| **Platform Mean (Zero Resize)** | **`25` / `26`** | **`<= 0.36pt`** | **`4.58%` / `0.4000` / `0.4946` / `0.8767`** | **`7.91%` / `0.5678` / `0.6335` / `0.9027`** |
| **Unique-Fixture Mean (Excl. 1 Dup)** | **`24` / `25`** | **`<= 0.36pt`** | **`3.88%` / `0.3933` / `0.4834` / `0.8755`** | **`7.34%` / `0.5646` / `0.6265` / `0.9015`** |

## 4. Hot-Path Benchmarks (`pgx2_hotpaths` & Platform-Aware `<= 2.0x` CLI Gate)

`scripts/check_bench_regression.py` enforces a true hard **`<= 2.0x`** ceiling against platform-calibrated (`linux` / `macos`) median baselines in `bench/baseline.json` (with at most a `500 us` noise floor for `< 1ms` stages only; `ciMax`/`ciMaxMs` override loopholes are rejected fail-closed).

| Subsystem Benchmark | Baseline | Optimized | Measured Speedup / Gain |
| :--- | :---: | :---: | :---: |
| 4x4 POPCNT Subpixel Rasterizer (`512p`) | `645,575.7 us` | `244.6 us` | **`2,639.48x`** |
| Lazy JPEG Header Probe (`18` real JPEGs) | `72,817 us` | `7 us` | **`10,402.4x`** |
| Table Merge Bitset Slicer (`512` rows, `48` merges) | `21,444.8 us` | `47.8 us` | **`448.71x`** |
| Calc Engine Dirty-DAG Recalc (`1,026` formulas) | `2,530.1 us` | `14.7 us` | **`172.02x`** |
| Keystroke CoW In-Place Fast-Patch (`180` paras) | `1,076 us` | `61 us` | **`17.64x`** |
| BNC v5 POPCNT Column Projection (`4,096` rows) | `1,855.4 us` | `144.9 us` | **`12.81x`** |
| Wire Bitmask Projection (`366 KB` payload) | `12 us` | `< 1 us` | **`12.00x`** |
| `BitRankUtfIndex` (`304 KB` UTF-8/16) | `282 us` (`7.30 MB`) | `95 us` (`114 KB`) | **`2.97x` speed, `64.0x` less RAM** |
| `Bloom256` Batch-64 Bitwise Filter (`64K` docs) | `46 us` | `14 us` | **`3.29x`** |
| Cost-Based Query Optimizer (`CostModel`) | `2 us` (full scan) | `1 us` (`BlockMaxWandTopK`) | **`2.00x`**, `38%` RAM reduction |
| FFI Generational Handle Arena Lookup | `748 us` | `167 us` | **`4.48x`** |
| Snappy SWAR Decompression (`128 KiB` / `304 KiB`) | — | `24.3 us` / `30 us` | **`~5.4-10.1 GB/s`** |
