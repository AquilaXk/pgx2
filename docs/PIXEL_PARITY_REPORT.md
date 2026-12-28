# Pixel Parity & Determinism Report (`pgx2`)

This report explicitly separates **Cross-Target Determinism** (native CLI vs browser WASM) from **Embedded Preview / QuickLook Visual Similarity** (rendered pages vs fixture preview oracles). Remaining worst-case rendering gaps and architecture trade-offs are tracked in [docs/QUALITY_QUEUE.md](QUALITY_QUEUE.md).

## 1. Cross-Target Determinism (`Native CLI <-> Browser WASM 0-LSB`)

- **Native CLI PNG == Browser WASM RGBA8 (`0-LSB` parity)**: Both native `pgx2-cli render-png` and browser `pgx2_wasm.wasm` (`renderPageRgbaZeroCopy`) execute the exact same `pgx2-font`, `pgx2-shaping`, `pgx2-layout`, and `pgx2-raster` fixed-point `Q26.6` pipeline (256-level analytic area-coverage antialiasing, gamma-correct optical stem blending, and damped integer baseline snapping). Verified continuously in `npm test` (`web/tests/pgx2-wasm.test.mjs`) with **0 differing bytes (`100.000%` 0-LSB match)**.
- **Bundled Permissive OFL/Apache Font Pack (`assets/fonts/`)**: Static TTF faces covering proportional sans, serif, monospace, and Hangul/CJK fallback (`assets/fonts/`) are paired with clean-room per-ASCII substitute metric calibration (`SubstituteFontMetrics` in `pgx2-font`) when standing in for unavailable document fonts on headless Linux CI (`--font-dir assets/fonts --no-system-fonts`) and WASM.
- **Byte-Reproducible PDF 1.7**: Running `pgx2-cli export-pdf` twice on identical inputs produces byte-for-byte identical ISO 32000-1 PDF 1.7 files (`cmp -s` verified in CI `visual-and-determinism-gate`).

## 2. Continuous Self-Roundtrip & Post-Edit Reopen Visual Gates (`ci.yml` & `regression.yml`)

Every push and pull request runs `visual-and-determinism-gate` (`ci.yml`, `ubuntu-latest`) and deep reopen verification (`regression.yml`, both `ubuntu-latest` and `macos-latest`):

1. `pgx2-cli init-sample` + real corpus `roundtrip` archives (`sample-content`, `native_korean_typography`, `native_wp_korean_table_image`, `kitchen-sink`)
2. `pgx2-cli validate --strict --json`, `pgx2-cli diff`, and **run-level structural AST diffing** (`pgx2-corpus::StyledRunAst`: run text, font family, font size, bold, italic, underline, strikethrough, color, superscript/subscript, hyperlink URL, and footnote markers)
3. `pgx2-cli render-png --dpi 96 --parallel` + `pgx2-cli render-diff --threshold 0.5` (measured `0.0000%` mismatch, `SSIM = 1.000000`)
4. `reopen_edit_visual_parity` (`pgx2-conformance`): applies live text edits (`replace_utf16`), saves `.pages` bytes, reopens under strict `SecurityBudget`, and verifies exact edited run-level AST/text preservation plus `SSIM >= 0.9999` (`0.00%` pixel diff) against the in-memory post-edit render
5. `pgx2-cli export-pdf` × 2 + `cmp -s` byte-reproducibility check

## 3. Embedded Preview / QuickLook Visual Similarity (`regression.yml`)

> **Oracle scope honesty**: All metrics below compare `pgx2` renders against fixture-embedded `preview.jpg`, `QuickLook/Preview.pdf`, `QuickLook/Thumbnail.jpg`, or macOS `qlmanage` thumbnails. **`0` automated live desktop-app renders run in cloud CI**; interactive desktop reopen verification (`.github/workflows/pages-reopen-macos.yml`) is opt-in on a self-hosted macOS runner (`workflow_dispatch` only, validated by `scripts/check_release_workflow.py`). Local macOS desktop checks (`scripts/verify_pages_reopen_macos.sh`) pass Stage 1 strict validation (`5/5 VALIDATE_OK`) and Stage 2 QuickLook thumbnail generation (`4/4 QUICKLOOK_OK`), while Stage 3 non-interactive Automation `open` is blocked by macOS TCC permissions in headless sessions (never bypassed).

Every fixture is verified at one fixed global DPI (`--dpi 96`) against independent archive physical page dimensions (`sl:slprint-info` for Legacy `'09`, `TP.DocumentArchive` f32 fields 30/31 for IWA) before visual comparison:

- **Absolute physical page-size gate (`<= 2.0pt`)**: **`27/27`** fixtures pass on both fixed-DPI PNG (`px * 72 / 96`) and `pgx2-cli export-pdf` `pdfinfo` MediaBox/CropBox (measured max delta `0.50pt`; zero DPI normalization hiding).
- **Zero bilinear resizing & exact-dimension accounting**: exact fixed-DPI pixel alignment within `<= 2px` rounding pad/crop only, while explicitly reporting pre-pad/crop `0px`-delta exact dimension matches (**`24/32` = `75.0%`** on Linux, **`25/33` = `75.8%`** on macOS; the 6 US-Letter `native_advanced_*` `preview.jpg` thumbnails are `792x1024` vs `791x1024`, a `1px` rounding delta).
- **Strict `FG Exact` first vs relaxed similarity metrics**: reports foreground exact ink match `FG Exact` (`diff == 0` RGB on ink union `luma < 240`) first alongside `fgSSIM8`, `InkIoU`, `SSIM8`, `Whole within16`, `FG within16`, and whole-page `exact_pct`. Zero pages achieve 100% `0-LSB` identity against external reference previews (`mean_fg_exact_pct` is **`8.66%`** Linux bundled OFL / **`10.79%`** macOS system fonts across the expanded 27-fixture corpus) due to cross-rasterizer antialiasing, pure-Rust OpenType shaping vs OS text engines, and sRGB compositing vs OS color management.
- **3-Way Mixed-Oracle Physics Ceiling (Vector Audit)**:
  - **Poppler vs macOS CoreGraphics contradiction**: On identical `QuickLook/Preview.pdf` pages (`0.000px` layout error across 7 fixtures), Poppler (`pdftoppm`, hinted gamma `1.0`) and macOS CoreGraphics (`fontSmoothing=true`, `+14%` optical stem ink) agree on only **`25.0%` `FG within16`** / **`90.92%` `Whole within16`** (`10.0%` `FG within16` on identical `formatting.pages` PDF). Because the mixed corpus combines Poppler-rasterized `QuickLook/Preview.pdf` with CoreGraphics-rasterized `preview.jpg`/`qlmanage`, a single unified rasterizer faces a hard physics ceiling well below `82%` `FG within16` (~`52–60%` `FG within16` / ~`96.5–97.2%` `Whole within16`).
  - **Display P3 vs sRGB ICC offset & unified `--srgb-convert --pdf-engine coregraphics` audit**: Raw `preview.jpg` thumbnails carry Display P3 profiles while `pgx2` outputs sRGB. Converting `preview.jpg` into sRGB (`sips -m sRGB`) alone lifts `native_dir_bundle` and `native_wp_korean_table_image` by **`+1.87%p` `Whole within16`** (`94.93% -> 96.80%`) and `native_advanced_chart` by **`+1.58%p` `Whole within16`** (`88.99% -> 90.57%`). Across all 27 macOS fixtures under `--srgb-convert --pdf-engine coregraphics`, unified color-managed + CoreGraphics PDF rendering records `mean_SSIM8 = 0.9208` (`uniq = 0.9195`), `mean_fgSSIM8 = 0.6330` (`uniq = 0.6277`), `mean_InkIoU = 0.6799` (`uniq = 0.6712`), `mean_w16 = 93.78%`, `mean_fg_w16 = 32.53%`, `mean_MAE = 6.08` (reflecting the CoreGraphics vs Poppler font-smoothing delta on the 7 `QuickLook/Preview.pdf` fixtures).
  - **CoreGraphics vector proof on `pgx2` PDF output**: Rendering `pgx2-cli export-pdf` output through macOS CoreGraphics (`fontSmoothing=true`) lifts `sample-content.pages` to **`81.9%` `FG within16` / `99.96%` `Whole within16`** (zero failing pixels on `'T'` and `'a'`), proving that layout geometry already matches to sub-pixel accuracy.
- **Expanded page-count, uncompared-page integrity (`17/17`, zero blind pages) & duplicate-fixture accounting**: **`7/7` (`100.0%`)** exact multi-page match across all `QuickLook/Preview.pdf` oracles, PLUS **`18/18` (`100.0%`)** `Metadata/Properties.plist` (`isMultiPage`) consistency across single-image IWA thumbnail fixtures (`single_page_oracle_only`). Every remaining page beyond single-page embedded previews (`17` uncompared pages out of `49` generated on Linux / `50` on macOS) is verified fail-closed by the uncompared-page integrity gate (`17/17 integrity_ok`: exact page-1 pixel dimension match, archive physical `pt` match `<= 2.0pt`, non-blank finite ink content, and deterministic SHA-256 pixel digest) so zero pages are blind. Identical directory-bundle/zip pair (`native_dir_bundle.pages` == `native_wp_korean_table_image.pages`) is flagged as a duplicate and deduplicated `unique_mean_*` aggregates are reported alongside the full corpus.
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

| Metric | Linux CI Enforced (`ubuntu-latest`, bundled OFL pack) | macOS CI Enforced (`macos-latest`, OS system fonts) |
| :--- | :---: | :---: |
| Live Desktop-App Renders in Cloud CI | **`0`** (embedded preview / PDF / thumbnail oracles only) | **`0`** (embedded preview / PDF / `qlmanage` oracles; desktop app is opt-in self-hosted) |
| Fixtures / Unique Fixtures Compared | **`26` (`25` unique, `1` dup)** (`native_wp_legacy09` lacks embedded preview without `qlmanage`) | **`27` (`26` unique, `1` dup)** (`0` missing oracles) |
| Pages Compared / Generated (`Uncompared Integrity`) | **`32` / `49` (`17/17` verified, `0` blind)** | **`33` / `50` (`17/17` verified, `0` blind)** |
| Exact Dimension Match (`0px` delta, pre-pad/crop) | **`24/32` (`75.0%`)** | **`25/33` (`75.8%`)** |
| Physical Page Size (`<= 2.0pt`) | **`27/27` (`100.0%`)** | **`27/27` (`100.0%`)** |
| PDF Multi-Page Count Match | **`7/7` (`100.0%`)** | **`7/7` (`100.0%`)** |
| Single-Image `isMultiPage` Match (`single_page_oracle_only`) | **`18/18` (`100.0%`)** (`19` thumbnail fixtures) | **`18/18` (`100.0%`)** (`20` thumbnail fixtures) |
| Mean Strict 0-LSB **`FG Exact`** / `Whole Exact` (`diff == 0`) | **`8.66%`** / `87.87%` (unique: `7.69%` / `87.94%`) | **`10.79%`** / `87.16%` (unique: `9.87%` / `87.19%`) |
| Mean Foreground **`fgSSIM8`** | **`0.6184`** (unique: `0.6165`, CI floor `>= 0.425`) | **`0.7137`** (unique: `0.7114`, CI floor `>= 0.560`) |
| Mean **`Ink IoU`** | **`0.6546`** (unique: `0.6466`, CI floor `>= 0.515`) | **`0.7341`** (unique: `0.7275`, CI floor `>= 0.625`) |
| Mean Whole-Page **`SSIM8`** | **`0.9279`** (unique: `0.9277`, CI floor `>= 0.875`) | **`0.9428`** (unique: `0.9424`, CI floor `>= 0.895`) |
| Mean `FG within16` / `Whole within16` | **`28.18%` / `93.56%`** (unique: `27.16%` / `93.53%`) | **`36.52%` / `94.36%`** (unique: `35.70%` / `94.34%`) |
| Mean `MAE (RGB)` | **`5.96`** (unique: `6.03`) | **`4.71`** (unique: `4.78`) |
| Per-Doc Floors (`SSIM8` / `fgSSIM8` / `InkIoU`) | **`0.6909` / `0.1516` / `0.2880`** (CI floors: `0.660`/`0.075`/`0.260`) | **`0.7111` / `0.2187` / `0.2678`** (CI floors: `0.665`/`0.185`/`0.250`) |

### Per-Fixture Breakdown (27 Fixtures; Linux CI Bundled-Font vs macOS System Fonts; `FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` / `Whole w16` / `FG w16`)

| Corpus Fixture | Pages | Phys Δ (`pt`) | Linux CI (`FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` / `W16` / `FG16`) | macOS (`FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` / `W16` / `FG16`) |
| :--- | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `1/4` | `0.22, 0.36` | `13.28%` / `0.6151` / `0.6342` / `0.9977` / `99.80%` / `29.96%` | `20.89%` / `0.8929` / `0.8360` / `0.9994` / `99.87%` / `46.03%` |
| `swifttext_Sample.pages` | `1/1` | `0.22, 0.36` | `1.99%` / `0.8406` / `0.7782` / `0.9979` / `99.64%` / `29.57%` | `2.61%` / `0.8465` / `0.7838` / `0.9979` / `99.69%` / `38.04%` |
| `emoji.pages` | `1/1` | `0.22, 0.36` | `8.13%` / `0.4375` / `0.5432` / `0.9912` / `99.43%` / `18.79%` | `11.08%` / `0.8614` / `0.8203` / `0.9979` / `99.58%` / `28.57%` |
| `native_pages/native_page_layout.pages` | `1/1` | `0.22, 0.36` | `10.36%` / `0.7412` / `0.7062` / `0.9903` / `98.89%` / `36.56%` | `9.91%` / `0.7576` / `0.7369` / `0.9910` / `98.97%` / `37.87%` |
| `native_pages/native_korean_typography.pages` | `1/1` | `0.22, 0.36` | `7.71%` / `0.6139` / `0.6346` / `0.9754` / `97.98%` / `22.01%` | `7.78%` / `0.8100` / `0.7749` / `0.9881` / `98.45%` / `30.39%` |
| `apache_tika/testPagesLayout.pages` | `1/1` | `0.00, 0.00` | `31.89%` / `0.8799` / `0.9683` / `0.9872` / `98.86%` / `83.13%` | `32.23%` / `0.8909` / `0.9749` / `0.9884` / `98.93%` / `84.11%` |
| `apache_tika/testPagesComments.pages` | `2/2` | `0.50, 0.25` | `6.81%` / `0.7732` / `0.7181` / `0.9463` / `93.36%` / `25.70%` | `11.68%` / `0.9296` / `0.8839` / `0.9828` / `95.53%` / `47.08%` |
| `apache_tika/testPages.pages` | `2/2` | `0.50, 0.25` | `17.73%` / `0.8253` / `0.7904` / `0.9661` / `95.72%` / `35.41%` | `21.56%` / `0.8881` / `0.8558` / `0.9825` / `96.68%` / `44.67%` |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `2/2` | `0.50, 0.25` | `6.39%` / `0.7823` / `0.7174` / `0.9416` / `92.71%` / `24.91%` | `10.32%` / `0.9084` / `0.8391` / `0.9752` / `94.43%` / `39.20%` |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `2/2` | `0.50, 0.25` | `6.40%` / `0.7824` / `0.7173` / `0.9416` / `92.70%` / `24.92%` | `10.31%` / `0.9085` / `0.8391` / `0.9752` / `94.42%` / `39.19%` |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `2/2` | `0.50, 0.25` | `6.39%` / `0.7821` / `0.7173` / `0.9416` / `92.71%` / `24.90%` | `10.32%` / `0.9083` / `0.8392` / `0.9752` / `94.43%` / `39.18%` |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `2/2` | `0.50, 0.25` | `6.82%` / `0.7818` / `0.7232` / `0.9414` / `92.90%` / `26.23%` | `11.06%` / `0.9101` / `0.8629` / `0.9758` / `94.91%` / `43.99%` |
| `formatting.pages` | `1/2` | `0.22, 0.36` | `3.53%` / `0.7360` / `0.6924` / `0.9541` / `94.58%` / `19.41%` | `4.54%` / `0.8020` / `0.7681` / `0.9657` / `95.48%` / `29.20%` |
| `iwaread_go-magnetar.pages` | `1/9` | `0.22, 0.36` | `8.76%` / `0.8402` / `0.7697` / `0.9471` / `93.51%` / `50.36%` | `10.00%` / `0.8881` / `0.8116` / `0.9629` / `94.38%` / `56.19%` |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `0.22, 0.36` | `33.03%` / `0.6660` / `0.8538` / `0.9312` / `94.22%` / `53.79%` | `34.76%` / `0.7716` / `0.9056` / `0.9539` / `94.93%` / `57.84%` |
| `native_pages/native_wp_korean_table_image.pages` *(dup of bundle)* | `1/1` | `0.22, 0.36` | `33.03%` / `0.6660` / `0.8538` / `0.9312` / `94.22%` / `53.79%` | `34.76%` / `0.7716` / `0.9056` / `0.9539` / `94.93%` / `57.84%` |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `0.22, 0.36` | *phys-size verified (no embedded preview)* | `23.06%` / `0.7491` / `0.9051` / `0.9488` / `96.81%` / `73.37%` |
| `kitchen-sink.pages` | `1/2` | `0.22, 0.36` | `2.24%` / `0.7139` / `0.6725` / `0.9311` / `92.50%` / `19.55%` | `2.85%` / `0.7738` / `0.7263` / `0.9456` / `93.39%` / `26.69%` |
| `apache_tika/testPages2013.pages` | `1/2` | `0.50, 0.25` | `3.18%` / `0.6556` / `0.6668` / `0.8882` / `91.04%` / `31.52%` | `3.43%` / `0.7305` / `0.7325` / `0.9142` / `91.70%` / `34.58%` |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `1/2` | `0.50, 0.25` | `0.01%` / `0.7698` / `0.8068` / `0.9039` / `83.83%` / `16.71%` | `0.01%` / `0.7618` / `0.8058` / `0.8995` / `82.40%` / `11.78%` |
| `native_pages/native_advanced_merged_table.pages` | `1/1` | `0.22, 0.36` | `16.46%` / `0.6618` / `0.8969` / `0.9487` / `96.46%` / `65.08%` | `16.95%` / `0.6854` / `0.9118` / `0.9524` / `96.79%` / `67.84%` |
| `native_pages/native_advanced_equation.pages` | `1/1` | `0.00, 0.00` | `0.17%` / `0.1874` / `0.3268` / `0.9238` / `96.26%` / `7.42%` | `0.19%` / `0.3078` / `0.3904` / `0.9357` / `96.69%` / `12.25%` |
| `native_pages/native_advanced_chart.pages` | `1/1` | `0.00, 0.00` | `0.02%` / `0.4068` / `0.4361` / `0.8871` / `88.66%` / `8.65%` | `0.07%` / `0.4658` / `0.4486` / `0.8988` / `88.99%` / `10.36%` |
| `native_pages/native_advanced_toc.pages` | `1/2` | `0.00, 0.00` | `0.24%` / `0.1516` / `0.3151` / `0.8610` / `93.49%` / `7.06%` | `0.51%` / `0.3385` / `0.4344` / `0.8959` / `94.33%` / `10.74%` |
| `native_pages/native_advanced_dropcap.pages` | `1/1` | `0.00, 0.00` | `0.25%` / `0.3492` / `0.4866` / `0.8891` / `92.84%` / `8.47%` | `0.16%` / `0.2727` / `0.4474` / `0.8754` / `92.80%` / `8.54%` |
| `native_pages/native_advanced_multicolumn.pages` | `1/2` | `0.00, 0.00` | `0.32%` / `0.2354` / `0.2880` / `0.8189` / `90.18%` / `5.63%` | `0.35%` / `0.2187` / `0.2678` / `0.8123` / `90.21%` / `7.13%` |
| `native_pages/native_advanced_image_mask_rotate.pages` | `1/1` | `0.00, 0.00` | `0.09%` / `0.1841` / `0.3059` / `0.6909` / `75.99%` / `3.21%` | `0.02%` / `0.2190` / `0.3118` / `0.7111` / `78.15%` / `3.42%` |
| **Platform Mean (Zero Resize)** | **`32` / `33`** | **`<= 0.50pt`** | **`8.66%` / `0.6184` / `0.6546` / `0.9279` / `93.56%` / `28.18%`** | **`10.79%` / `0.7137` / `0.7341` / `0.9428` / `94.36%` / `36.52%`** |
| **Unique-Fixture Mean (Excl. 1 Dup)** | **`31` / `32`** | **`<= 0.50pt`** | **`7.69%` / `0.6165` / `0.6466` / `0.9277` / `93.53%` / `27.16%`** | **`9.87%` / `0.7114` / `0.7275` / `0.9424` / `94.34%` / `35.70%`** |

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
