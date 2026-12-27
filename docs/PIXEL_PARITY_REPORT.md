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

> **Oracle scope honesty**: All metrics below compare `pgx2` renders against fixture-embedded `preview.jpg`, `QuickLook/Preview.pdf`, `QuickLook/Thumbnail.jpg`, or macOS `qlmanage` thumbnails. **`0` automated live desktop-app renders run in cloud CI**; interactive desktop reopen verification (`.github/workflows/pages-reopen-macos.yml`) is opt-in on a self-hosted macOS runner (`workflow_dispatch` only, validated by `scripts/check_release_workflow.py`). Local macOS desktop checks (`scripts/verify_pages_reopen_macos.sh`) pass Stage 1 strict validation (`5/5 VALIDATE_OK`) and Stage 2 QuickLook thumbnail generation (`4/4 QUICKLOOK_OK`), while Stage 3 non-interactive AppleEvents `open` is blocked by macOS TCC/Automation permissions in headless sessions (never bypassed).

Every fixture is verified at one fixed global DPI (`--dpi 96`) against independent archive physical page dimensions (`sl:slprint-info` for Legacy `'09`, `TP.DocumentArchive` f32 fields 30/31 for IWA) before visual comparison:

- **Absolute physical page-size gate (`<= 2.0pt`)**: **`20/20`** fixtures pass on both fixed-DPI PNG (`px * 72 / 96`) and `pgx2-cli export-pdf` `pdfinfo` MediaBox/CropBox (measured max delta `0.36pt`; zero DPI normalization hiding).
- **Zero bilinear resizing & exact-dimension accounting**: exact fixed-DPI pixel alignment within `<= 2px` rounding pad/crop only, while explicitly reporting pre-pad/crop `0px`-delta exact dimension matches (`11/25` = `44.0%` on Linux, `12/26` = `46.15%` on macOS; A4 `595pt` rounds to `793px` at 96 DPI vs `794/795px` in `QuickLook/Preview.pdf`).
- **Strict `FG Exact` first vs relaxed similarity metrics**: reports foreground exact ink match `FG Exact` (`diff == 0` RGB on ink union `luma < 240`) first alongside `fgSSIM8`, `InkIoU`, `SSIM8`, `within16`, and whole-page `exact_pct`. Zero pages achieve 100% `0-LSB` identity against external reference previews (`mean_fg_exact_pct` is `5.53%` Linux bundled `Carlito` / `8.02%` macOS system fonts) due to 4×4 POPCNT antialiasing (17 discrete alpha levels), pure-Rust OpenType shaping vs OS text engines, and sRGB compositing vs OS color management.
- **Expanded page-count, uncompared-page integrity (`15/15`, zero blind pages) & duplicate-fixture accounting**: **`7/7` (`100.0%`)** exact multi-page match across all `QuickLook/Preview.pdf` oracles, PLUS **`11/11` (`100.0%`)** `Metadata/Properties.plist` (`isMultiPage`) consistency across single-image IWA thumbnail fixtures (`single_page_oracle_only`). Every remaining page beyond single-page embedded previews (`15` uncompared pages out of `40` generated on Linux / `41` on macOS) is verified fail-closed by the uncompared-page integrity gate (`15/15 integrity_ok`: exact page-1 pixel dimension match, archive physical `pt` match `<= 2.0pt`, non-blank finite ink content, and deterministic SHA-256 pixel digest) so zero pages are blind. Identical directory-bundle/zip pair (`native_dir_bundle.pages` == `native_wp_korean_table_image.pages`) is flagged as a duplicate and deduplicated `unique_mean_*` aggregates are reported alongside the full corpus.
- **Monotonic baseline guard & dual-platform ratchets (`docs/visual-baseline.json`)**: `--write-baseline` refuses to drop fixtures or lower any per-doc/per-page metric without explicit `--allow-regression --reason "..."`.
- **Distinct variant guard**: `--require-distinct-tika-variants` verifies all 6 header/footer/footnote/comment fixtures render distinctly.

### Desktop-Exported PDF Oracle Comparison Protocol (`scripts/compare_real_app_oracle.py`)

When QA or downstream users export reference PDFs from an interactive desktop viewer alongside `.pages` inputs, `scripts/compare_real_app_oracle.py` performs 1:1 fixed-DPI (`FG Exact` / `fgSSIM8` / `InkIoU` / `SSIM8`) comparisons with zero resampling, `<= 2.0pt` physical page-size verification, exact multi-page count enforcement, and `[Desktop Oracle | pgx2-raster | 4x Diff]` triptych output:

```bash
# Synthetic self-test (no external binaries or desktop app required)
python3 scripts/compare_real_app_oracle.py --self-test

# Single document or batch directory comparison against desktop-exported PDFs
python3 scripts/compare_real_app_oracle.py \
  --cli ./target/release/pgx2-cli \
  --pages-dir fixtures/samples \
  --oracle-dir path/to/desktop-exported-pdfs \
  --out-dir target/real-app-oracle \
  --dpi 96
```

### Platform Summary (Linux CI-Enforced First, Side-by-Side with macOS)

| Metric | Linux CI Enforced (`ubuntu-latest`, bundled `Carlito`) | macOS CI Enforced (`macos-latest`, OS system fonts) |
| :--- | :---: | :---: |
| Live Desktop-App Renders in Cloud CI | **`0`** (embedded preview / PDF / thumbnail oracles only) | **`0`** (embedded preview / PDF / `qlmanage` oracles; desktop app is opt-in self-hosted) |
| Fixtures / Unique Fixtures Compared | **`19` (`18` unique, `1` dup)** (`native_wp_legacy09` lacks embedded preview without `qlmanage`) | **`20` (`19` unique, `1` dup)** (`0` missing oracles) |
| Pages Compared / Generated (`Uncompared Integrity`) | **`25` / `40` (`15/15` verified, `0` blind)** | **`26` / `41` (`15/15` verified, `0` blind)** |
| Exact Dimension Match (`0px` delta, pre-pad/crop) | **`11/25` (`44.0%`)** | **`12/26` (`46.15%`)** |
| Physical Page Size (`<= 2.0pt`) | **`20/20` (`100.0%`)** | **`20/20` (`100.0%`)** |
| PDF Multi-Page Count Match | **`7/7` (`100.0%`)** | **`7/7` (`100.0%`)** |
| Single-Image `isMultiPage` Match (`single_page_oracle_only`) | **`11/11` (`100.0%`)** (`12` thumbnail fixtures) | **`11/11` (`100.0%`)** (`13` thumbnail fixtures) |
| Mean Strict 0-LSB **`FG Exact`** / `Whole Exact` (`diff == 0`) | **`5.53%`** / `87.79%` (unique: `4.87%` / `88.13%`) | **`8.02%`** / `86.58%` (unique: `7.46%` / `86.81%`) |
| Mean Foreground **`fgSSIM8`** | **`0.4459`** (unique: `0.4409`, gate `>= 0.425`) | **`0.5781`** (unique: `0.5754`, gate `>= 0.560`) |
| Mean **`Ink IoU`** | **`0.5379`** (unique: `0.5286`, gate `>= 0.515`) | **`0.6430`** (unique: `0.6364`, gate `>= 0.625`) |
| Mean Whole-Page **`SSIM8`** | **`0.8865`** (unique: `0.8857`, gate `>= 0.875`) | **`0.9068`** (unique: `0.9059`, gate `>= 0.895`) |
| Mean `fg within16` / `within16` | **`18.39%` / `92.86%`** (unique: `17.07%` / `92.87%`) | **`25.63%` / `93.35%`** (unique: `24.59%` / `93.35%`) |
| Mean `MAE (RGB)` | **`7.31`** (unique: `7.39`) | **`6.20`** (unique: `6.28`) |
| Per-Doc Floors (`SSIM8` / `fgSSIM8` / `InkIoU`) | **`0.6816` / `0.0807` / `0.2789`** (gates: `0.660`/`0.075`/`0.260`) | **`0.6837` / `0.2020` / `0.2881`** (gates: `0.665`/`0.185`/`0.270`) |

### Per-Fixture Breakdown (Linux CI Bundled-Font vs macOS System Fonts; `FG Exact` / `fgSSIM8` / `InkIoU` / `SSIM8`)

| Corpus Fixture | Pages | Phys Δ (`pt`) | Linux CI `FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` | macOS `FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` |
| :--- | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `1/4` | `0.22, 0.36` | `4.08%` / `0.0807` / `0.3663` / `0.9945` | `12.83%` / `0.4796` / `0.6130` / `0.9968` |
| `swifttext_Sample.pages` | `1/1` | `0.22, 0.36` | `1.71%` / `0.4019` / `0.5159` / `0.9917` | `3.02%` / `0.5296` / `0.6210` / `0.9935` |
| `emoji.pages` | `1/1` | `0.22, 0.36` | `8.20%` / `0.4348` / `0.4873` / `0.9914` | `9.96%` / `0.5358` / `0.6036` / `0.9929` |
| `native_pages/native_korean_typography.pages` | `1/1` | `0.22, 0.36` | `3.87%` / `0.1330` / `0.3574` / `0.9435` | `8.78%` / `0.7056` / `0.7128` / `0.9815` |
| `native_pages/native_page_layout.pages` | `1/1` | `0.22, 0.36` | `6.79%` / `0.4994` / `0.5601` / `0.9814` | `8.56%` / `0.5386` / `0.6052` / `0.9817` |
| `apache_tika/testPagesLayout.pages` | `1/1` | `0.00, 0.00` | `4.34%` / `0.6503` / `0.8771` / `0.9615` | `4.34%` / `0.6491` / `0.8758` / `0.9612` |
| `formatting.pages` | `1/2` | `0.22, 0.36` | `3.58%` / `0.5788` / `0.6151` / `0.9231` | `4.58%` / `0.6370` / `0.6691` / `0.9338` |
| `apache_tika/testPagesComments.pages` | `2/2` | `0.25, 0.25` | `5.32%` / `0.5620` / `0.5658` / `0.8865` | `8.15%` / `0.7299` / `0.6995` / `0.9293` |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `0.22, 0.36` | `17.33%` / `0.5363` / `0.7060` / `0.9011` | `18.72%` / `0.6295` / `0.7673` / `0.9252` |
| `native_pages/native_wp_korean_table_image.pages` *(dup of bundle)* | `1/1` | `0.22, 0.36` | `17.33%` / `0.5363` / `0.7060` / `0.9011` | `18.72%` / `0.6295` / `0.7673` / `0.9252` |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `2/2` | `0.25, 0.25` | `4.89%` / `0.5484` / `0.5490` / `0.8707` | `8.64%` / `0.7333` / `0.6849` / `0.9221` |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `2/2` | `0.25, 0.25` | `4.89%` / `0.5482` / `0.5490` / `0.8706` | `8.64%` / `0.7329` / `0.6849` / `0.9219` |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `2/2` | `0.25, 0.25` | `4.88%` / `0.5473` / `0.5482` / `0.8701` | `8.63%` / `0.7313` / `0.6839` / `0.9213` |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `0.22, 0.36` | *phys-size verified (no embedded preview)* | `14.05%` / `0.5826` / `0.7720` / `0.9152` |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `2/2` | `0.25, 0.25` | `5.28%` / `0.5514` / `0.5514` / `0.8698` | `7.91%` / `0.6988` / `0.6723` / `0.9123` |
| `kitchen-sink.pages` | `1/2` | `0.22, 0.36` | `1.85%` / `0.3565` / `0.4592` / `0.8430` | `2.82%` / `0.5100` / `0.5648` / `0.8806` |
| `apache_tika/testPages.pages` | `2/2` | `0.25, 0.25` | `6.04%` / `0.4676` / `0.5331` / `0.8269` | `7.13%` / `0.4784` / `0.5586` / `0.8309` |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `1/2` | `0.25, 0.25` | `0.01%` / `0.6129` / `0.6310` / `0.8367` | `0.00%` / `0.5978` / `0.6469` / `0.8303` |
| `apache_tika/testPages2013.pages` | `1/2` | `0.25, 0.25` | `0.83%` / `0.2037` / `0.3637` / `0.6986` | `0.89%` / `0.2020` / `0.3684` / `0.6973` |
| `iwaread_go-magnetar.pages` | `1/9` | `0.22, 0.36` | `3.81%` / `0.2232` / `0.2789` / `0.6816` | `4.03%` / `0.2306` / `0.2881` / `0.6837` |
| **Platform Mean (Zero Resize)** | **`25` / `26`** | **`<= 0.36pt`** | **`5.53%` / `0.4459` / `0.5379` / `0.8865`** | **`8.02%` / `0.5781` / `0.6430` / `0.9068`** |
| **Unique-Fixture Mean (Excl. 1 Dup)** | **`24` / `25`** | **`<= 0.36pt`** | **`4.87%` / `0.4409` / `0.5286` / `0.8857`** | **`7.46%` / `0.5754` / `0.6364` / `0.9059`** |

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
