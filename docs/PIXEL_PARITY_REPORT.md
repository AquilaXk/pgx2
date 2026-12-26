# Pixel Parity & Determinism Report (`pgx2`)

This report documents the visual parity gates, absolute physical page-size assertions, deterministic rendering architecture, bundled OFL font baseline, and dual-platform measured metrics for `pgx2-raster`, `pgx2-pdf`, and `pgx2-wasm` (`web/`). Remaining worst-case rendering gaps are tracked in [docs/QUALITY_QUEUE.md](QUALITY_QUEUE.md).

## 1. Deterministic Rendering & Bundled OFL Font Baseline

- **Native CLI PNG == Browser WASM RGBA8 (`0-LSB` parity)**: Both native `pgx2-cli render-png` and browser `pgx2_wasm.wasm` (`renderPageRgbaZeroCopy`) share the exact same `pgx2-font`, `pgx2-shaping`, `pgx2-layout`, and `pgx2-raster` fixed-point `Q26.6` pipeline (`4x4` POPCNT subpixel antialiasing). Verified continuously in `npm test` (`web/tests/pgx2-wasm.test.mjs`) with **0 differing bytes (`100.000%` 0-LSB match)**.
- **Bundled OFL Reference Font (`assets/fonts/Carlito-*.ttf`)**: Four SIL OFL 1.1 weights (`Regular`, `Bold`, `Italic`, `BoldItalic`) are bundled under `assets/fonts/` and used deterministically by Linux CI (`--font-dir assets/fonts --no-system-fonts`) and WASM/CLI parity tests so CI renders identically across hosts.
- **Byte-Reproducible PDF 1.7**: Running `pgx2-cli export-pdf` twice on identical inputs produces byte-for-byte identical ISO 32000-1 PDF 1.7 files (`cmp -s` verified in CI `visual-and-determinism-gate`).

## 2. Continuous Self-Roundtrip & Post-Edit Reopen Visual Gates (`ci.yml` & `regression.yml`)

Every push and pull request runs `visual-and-determinism-gate` (`ci.yml`, `ubuntu-latest`) and deep reopen verification (`regression.yml`, both `ubuntu-latest` and `macos-latest`):

1. `pgx2-cli init-sample` + real corpus `roundtrip` archives (`sample-content`, `native_korean_typography`, `native_wp_korean_table_image`, `kitchen-sink`)
2. `pgx2-cli validate --strict --json` + `pgx2-cli diff` exact AST/text verification
3. `pgx2-cli render-png --dpi 96 --parallel` + `pgx2-cli render-diff --threshold 0.5` (measured `0.0000%` mismatch, `SSIM = 1.000000`)
4. `reopen_edit_visual_parity` (`pgx2-conformance`): applies live text edits (`replace_utf16`), saves `.pages` bytes, reopens under strict `SecurityBudget`, and verifies exact edited AST/text preservation plus `SSIM >= 0.9999` (`0.00%` pixel diff) against the in-memory post-edit render
5. `pgx2-cli export-pdf` × 2 + `cmp -s` byte-reproducibility check

## 3. Dual-Platform Multi-Page Reference Viewer Visual Parity (`regression.yml`)

Every fixture is verified at one fixed global DPI (`--dpi 96`) against independent archive physical page dimensions (`sl:slprint-info` for Legacy `'09`, `TP.DocumentArchive` f32 fields 30/31 for IWA) before visual comparison:

- **Absolute physical page-size gate (`<= 2.0pt`)**: **`20/20`** fixtures pass on both fixed-DPI PNG (`px * 72 / 96`) and `pgx2-cli export-pdf` `pdfinfo` MediaBox/CropBox (measured max delta `0.36pt`; zero DPI normalization hiding).
- **Zero bilinear resizing & exact-dimension accounting**: exact fixed-DPI pixel alignment within `<= 2px` rounding pad/crop only, while explicitly reporting pre-pad/crop `0px`-delta exact dimension matches (`12/26` = `46.15%` on macOS, `11/25` = `44.0%` on Linux; A4 `595pt` rounds to `793px` at 96 DPI vs `794/795px` in `QuickLook/Preview.pdf`).
- **Strict 0-LSB transparency vs relaxed metrics**: reports whole-page `exact_pct` (`diff == 0` RGB) and foreground `fg_exact_pct` (`diff == 0` on ink union `luma < 240`) alongside `SSIM8`, `fgSSIM8`, `within16`, and `InkIoU`. Zero pages achieve 100% `0-LSB` identity against external reference viewers (`mean_fg_exact_pct` is `7.18%` macOS / `2.63%` Linux bundled `Carlito`) due to 4×4 POPCNT antialiasing (17 discrete alpha levels), pure-Rust OpenType shaping vs OS CoreText, and sRGB compositing vs ColorSync.
- **Expanded page-count & duplicate-fixture accounting**: **`7/7` (`100.0%`)** exact multi-page match across all `QuickLook/Preview.pdf` oracles, PLUS **`11/11` (`100.0%`)** `Metadata/Properties.plist` (`isMultiPage`) consistency across single-image IWA thumbnail fixtures (`single_page_oracle_only`, explicitly reporting `15` uncompared pages out of `41` generated on macOS / `40` on Linux). Identical directory-bundle/zip pair (`native_dir_bundle.pages` == `native_wp_korean_table_image.pages`) is flagged as a duplicate and deduplicated `unique_mean_*` aggregates are reported alongside the full corpus.
- **Monotonic baseline guard & dual-platform ratchets (`docs/visual-baseline.json`)**: `--write-baseline` refuses to drop fixtures or lower any per-doc/per-page metric without explicit `--allow-regression --reason "..."`.
- **Distinct variant guard**: `--require-distinct-tika-variants` verifies all 6 header/footer/footnote/comment fixtures render distinctly.

### Platform Summary (Linux CI-Enforced First, Side-by-Side with macOS)

| Metric | Linux CI Enforced (`ubuntu-latest`, bundled `Carlito`) | macOS CI Enforced (`macos-latest`, OS system fonts) |
| :--- | :---: | :---: |
| Fixtures / Unique Fixtures Compared | **`19` (`18` unique, `1` dup)** (`native_wp_legacy09` lacks embedded preview without `qlmanage`) | **`20` (`19` unique, `1` dup)** (`0` missing oracles) |
| Pages Compared / Generated (`Uncompared`) | **`25` / `40` (`15` uncompared)** | **`26` / `41` (`15` uncompared)** |
| Exact Dimension Match (`0px` delta, pre-pad/crop) | **`11/25` (`44.0%`)** | **`12/26` (`46.15%`)** |
| Physical Page Size (`<= 2.0pt`) | **`20/20` (`100.0%`)** | **`20/20` (`100.0%`)** |
| PDF Multi-Page Count Match | **`7/7` (`100.0%`)** | **`7/7` (`100.0%`)** |
| Single-Image `isMultiPage` Match (`single_page_oracle_only`) | **`11/11` (`100.0%`)** (`12` thumbnail fixtures) | **`11/11` (`100.0%`)** (`13` thumbnail fixtures) |
| Mean Strict 0-LSB `exact` / `fg exact` (`diff == 0`) | **`85.83%` / `2.63%`** (unique: `86.08%` / `1.89%`) | **`86.05%` / `7.18%`** (unique: `86.25%` / `6.57%`) |
| Mean Whole-Page `SSIM8` | **`0.7800`** (unique: `0.7746`, gate `>= 0.765`) | **`0.8757`** (unique: `0.8731`, gate `>= 0.860`) |
| Mean Foreground `fgSSIM8` | **`0.1322`** (unique: `0.1144`, gate `>= 0.120`) | **`0.4801`** (unique: `0.4722`, gate `>= 0.455`) |
| Mean `within16` / `fg within16` | **`90.41%` / `10.70%`** (unique: `90.32%` / `9.12%`) | **`92.67%` / `22.92%`** (unique: `92.64%` / `21.74%`) |
| Mean `MAE (RGB)` | **`12.69`** (unique: `12.97`) | **`7.76`** (unique: `7.92`) |
| Mean `Ink IoU` | **`0.2651`** (unique: `0.2438`, gate `>= 0.250`) | **`0.5800`** (unique: `0.5701`, gate `>= 0.555`) |
| Per-Doc Floors (`SSIM8` / `fgSSIM8` / `InkIoU`) | **`0.5086` / `0.0212` / `0.0851`** | **`0.6330` / `0.0783` / `0.2654`** |

### Per-Fixture Breakdown (Linux CI Bundled-Font vs macOS System Fonts)

| Corpus Fixture | Pages | Phys Δ (`pt`) | Linux CI `SSIM8` / `fgSSIM8` / `InkIoU` | macOS `SSIM8` / `fgSSIM8` / `InkIoU` (`fgEx`) |
| :--- | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `1/4` | `0.22, 0.36` | `0.9936` / `0.0351` / `0.1932` | `0.9968` / `0.4796` / `0.6130` (`12.83%`) |
| `swifttext_Sample.pages` | `1/1` | `0.22, 0.36` | `0.9884` / `0.2121` / `0.3918` | `0.9935` / `0.5296` / `0.6210` (`3.02%`) |
| `emoji.pages` | `1/1` | `0.22, 0.36` | `0.9859` / `0.1129` / `0.2842` | `0.9929` / `0.5358` / `0.6036` (`9.96%`) |
| `native_pages/native_korean_typography.pages` | `1/1` | `0.22, 0.36` | `0.9332` / `0.0459` / `0.2541` | `0.9815` / `0.7056` / `0.7128` (`8.78%`) |
| `native_pages/native_page_layout.pages` | `1/1` | `0.22, 0.36` | `0.9569` / `0.0967` / `0.2480` | `0.9758` / `0.4688` / `0.5369` (`7.60%`) |
| `apache_tika/testPagesLayout.pages` | `1/1` | `0.00, 0.00` | `0.9616` / `0.6502` / `0.8762` | `0.9612` / `0.6491` / `0.8758` (`4.34%`) |
| `formatting.pages` | `1/2` | `0.22, 0.36` | `0.8069` / `0.0212` / `0.1315` | `0.9338` / `0.6370` / `0.6691` (`4.58%`) |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `0.22, 0.36` | `0.8782` / `0.4532` / `0.6493` | `0.9252` / `0.6295` / `0.7673` (`18.72%`) |
| `native_pages/native_wp_korean_table_image.pages` *(dup of bundle)* | `1/1` | `0.22, 0.36` | `0.8782` / `0.4532` / `0.6493` | `0.9252` / `0.6295` / `0.7673` (`18.72%`) |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `0.22, 0.36` | *phys-size verified (no embedded preview)* | `0.9152` / `0.5826` / `0.7720` (`14.05%`) |
| `kitchen-sink.pages` | `1/2` | `0.22, 0.36` | `0.7399` / `0.0449` / `0.1982` | `0.8806` / `0.5100` / `0.5648` (`2.82%`) |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `2/2` | `0.25, 0.25` | `0.6287` / `0.0305` / `0.0852` | `0.8345` / `0.4320` / `0.5102` (`5.81%`) |
| `apache_tika/testPagesComments.pages` | `2/2` | `0.25, 0.25` | `0.6708` / `0.0327` / `0.1036` | `0.8343` / `0.3880` / `0.4858` (`5.02%`) |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `2/2` | `0.25, 0.25` | `0.6286` / `0.0305` / `0.0852` | `0.8343` / `0.4318` / `0.5102` (`5.81%`) |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `2/2` | `0.25, 0.25` | `0.6280` / `0.0303` / `0.0851` | `0.8337` / `0.4309` / `0.5095` (`5.80%`) |
| `apache_tika/testPages.pages` | `2/2` | `0.25, 0.25` | `0.7682` / `0.0643` / `0.2173` | `0.8310` / `0.4786` / `0.5587` (`7.13%`) |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `2/2` | `0.25, 0.25` | `0.6278` / `0.0403` / `0.0872` | `0.8160` / `0.3835` / `0.4749` (`4.96%`) |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `1/2` | `0.25, 0.25` | `0.5086` / `0.0340` / `0.1590` | `0.7448` / `0.4026` / `0.5111` (`0.00%`) |
| `iwaread_go-magnetar.pages` | `1/9` | `0.22, 0.36` | `0.5969` / `0.0790` / `0.1256` | `0.6703` / `0.2184` / `0.2654` (`3.41%`) |
| `apache_tika/testPages2013.pages` | `1/2` | `0.25, 0.25` | `0.6404` / `0.0455` / `0.2128` | `0.6330` / `0.0783` / `0.2701` (`0.26%`) |
| **Platform Mean (Zero Resize)** | **`25` / `26`** | **`<= 0.36pt`** | **`0.7800` / `0.1322` / `0.2651`** | **`0.8757` / `0.4801` / `0.5800`** (`7.18%`) |
| **Unique-Fixture Mean (Excl. 1 Dup)** | **`24` / `25`** | **`<= 0.36pt`** | **`0.7746` / `0.1144` / `0.2438`** | **`0.8731` / `0.4722` / `0.5701`** (`6.57%`) |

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
