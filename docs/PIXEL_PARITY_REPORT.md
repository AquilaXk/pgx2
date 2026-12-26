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
- **Zero bilinear resizing**: exact fixed-DPI pixel alignment within `<= 2px` rounding pad/crop only.
- **Expanded page-count gate**: **`7/7` (`100.0%`)** exact multi-page match across all `QuickLook/Preview.pdf` oracles, PLUS **`11/11` (`100.0%`)** `Metadata/Properties.plist` (`isMultiPage`) consistency across single-image IWA thumbnail fixtures (`12` single-image fixtures on Linux / `13` on macOS).
- **Monotonic baseline guard & dual-platform ratchets (`docs/visual-baseline.json`)**: `--write-baseline` refuses to drop fixtures or lower any per-doc/per-page metric without explicit `--allow-regression --reason "..."`.
- **Distinct variant guard**: `--require-distinct-tika-variants` verifies all 6 header/footer/footnote/comment fixtures render distinctly.

### Platform Summary (Linux CI-Enforced First, Side-by-Side with macOS)

| Metric | Linux CI Enforced (`ubuntu-latest`, bundled `Carlito`) | macOS CI Enforced (`macos-latest`, OS system fonts) |
| :--- | :---: | :---: |
| Fixtures / Pages Compared | **`19` / `25`** (`native_wp_legacy09` has no embedded preview without `qlmanage`) | **`20` / `26`** (`0` missing oracles) |
| Physical Page Size (`<= 2.0pt`) | **`20/20` (`100.0%`)** | **`20/20` (`100.0%`)** |
| PDF Multi-Page Count Match | **`7/7` (`100.0%`)** | **`7/7` (`100.0%`)** |
| Single-Image `isMultiPage` Match | **`11/11` (`100.0%`)** (`12` thumbnail fixtures) | **`11/11` (`100.0%`)** (`13` thumbnail fixtures) |
| Mean Whole-Page `SSIM8` | **`0.7801`** (gate `>= 0.765`) | **`0.8753`** (gate `>= 0.860`) |
| Mean Foreground `fgSSIM8` | **`0.1329`** (gate `>= 0.120`) | **`0.4789`** (gate `>= 0.455`) |
| Mean `within16` / `fg within16` | **`90.41%` / `10.69%`** | **`92.66%` / `22.86%`** |
| Mean `MAE (RGB)` | **`12.69`** | **`7.78`** |
| Mean `Ink IoU` | **`0.2669`** (gate `>= 0.250`) | **`0.5792`** (gate `>= 0.555`) |
| Per-Doc Floors (`SSIM8` / `fgSSIM8` / `InkIoU`) | **`0.5086` / `0.0212` / `0.0851`** | **`0.6328` / `0.0779` / `0.2654`** |

### Per-Fixture Breakdown (Linux CI Bundled-Font vs macOS System Fonts)

| Corpus Fixture | Pages | Phys Δ (`pt`) | Linux CI `SSIM8` / `fgSSIM8` / `InkIoU` | macOS `SSIM8` / `fgSSIM8` / `InkIoU` |
| :--- | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `1/4` | `0.22, 0.36` | `0.9936` / `0.0351` / `0.1932` | `0.9968` / `0.4796` / `0.6130` |
| `swifttext_Sample.pages` | `1/1` | `0.22, 0.36` | `0.9884` / `0.2121` / `0.3918` | `0.9935` / `0.5296` / `0.6210` |
| `emoji.pages` | `1/1` | `0.22, 0.36` | `0.9861` / `0.1257` / `0.3184` | `0.9929` / `0.5358` / `0.6036` |
| `native_pages/native_korean_typography.pages` | `1/1` | `0.22, 0.36` | `0.9332` / `0.0459` / `0.2541` | `0.9815` / `0.7056` / `0.7128` |
| `native_pages/native_page_layout.pages` | `1/1` | `0.22, 0.36` | `0.9569` / `0.0967` / `0.2480` | `0.9758` / `0.4688` / `0.5369` |
| `apache_tika/testPagesLayout.pages` | `1/1` | `0.00, 0.00` | `0.9616` / `0.6502` / `0.8762` | `0.9612` / `0.6491` / `0.8758` |
| `formatting.pages` | `1/2` | `0.22, 0.36` | `0.8069` / `0.0212` / `0.1315` | `0.9338` / `0.6370` / `0.6691` |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `0.22, 0.36` | `0.8782` / `0.4532` / `0.6493` | `0.9252` / `0.6295` / `0.7673` |
| `native_pages/native_wp_korean_table_image.pages` | `1/1` | `0.22, 0.36` | `0.8782` / `0.4532` / `0.6493` | `0.9252` / `0.6295` / `0.7673` |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `0.22, 0.36` | *phys-size verified (no embedded preview)* | `0.9152` / `0.5826` / `0.7720` |
| `kitchen-sink.pages` | `1/2` | `0.22, 0.36` | `0.7399` / `0.0449` / `0.1982` | `0.8806` / `0.5100` / `0.5648` |
| `apache_tika/testPagesComments.pages` | `2/2` | `0.25, 0.25` | `0.6708` / `0.0327` / `0.1036` | `0.8334` / `0.3851` / `0.4833` |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `2/2` | `0.25, 0.25` | `0.6287` / `0.0305` / `0.0852` | `0.8330` / `0.4278` / `0.5073` |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `2/2` | `0.25, 0.25` | `0.6286` / `0.0305` / `0.0852` | `0.8328` / `0.4274` / `0.5072` |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `2/2` | `0.25, 0.25` | `0.6280` / `0.0303` / `0.0851` | `0.8322` / `0.4266` / `0.5066` |
| `apache_tika/testPages.pages` | `2/2` | `0.25, 0.25` | `0.7682` / `0.0643` / `0.2173` | `0.8310` / `0.4785` / `0.5588` |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `2/2` | `0.25, 0.25` | `0.6278` / `0.0403` / `0.0872` | `0.8151` / `0.3807` / `0.4726` |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `1/2` | `0.25, 0.25` | `0.5086` / `0.0340` / `0.1590` | `0.7432` / `0.3994` / `0.5094` |
| `iwaread_go-magnetar.pages` | `1/9` | `0.22, 0.36` | `0.5969` / `0.0790` / `0.1256` | `0.6703` / `0.2184` / `0.2654` |
| `apache_tika/testPages2013.pages` | `1/2` | `0.25, 0.25` | `0.6404` / `0.0455` / `0.2128` | `0.6328` / `0.0779` / `0.2699` |
| **Platform Mean (Zero Resize)** | **`25` / `26`** | **`<= 0.36pt`** | **`0.7801` / `0.1329` / `0.2669`** | **`0.8753` / `0.4789` / `0.5792`** |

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
