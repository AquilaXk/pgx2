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

- **Absolute physical page-size gate (`<= 2.0pt`)**: **`39/39`** fixtures pass on both fixed-DPI PNG (`px * 72 / 96`) and `pgx2-cli export-pdf` `pdfinfo` MediaBox/CropBox (measured max delta `0.50pt`; zero DPI normalization hiding).
- **Zero bilinear resizing & exact-dimension accounting**: exact fixed-DPI pixel alignment within `<= 2px` rounding pad/crop only, while explicitly reporting pre-pad/crop `0px`-delta exact dimension matches (**`26/44` = `59.1%`** on Linux, **`27/45` = `60.0%`** on macOS; the US-Letter v14.5 `preview.jpg` thumbnails are `792x1024` vs `791x1024`, a `1px` rounding delta).
- **Strict `FG Exact` first vs relaxed similarity metrics**: reports foreground exact ink match `FG Exact` (`diff == 0` RGB on ink union `luma < 240`) first alongside `fgSSIM8`, `InkIoU`, `SSIM8`, `Whole within16`, `FG within16`, and whole-page `exact_pct`. Zero pages achieve 100% `0-LSB` identity against external reference previews (`mean_fg_exact_pct` is **`8.88%`** Linux bundled OFL / **`9.96%`** macOS system fonts across the expanded 38/39-fixture corpus) due to cross-rasterizer antialiasing, pure-Rust OpenType shaping vs OS text engines, and sRGB compositing vs OS color management.
- **3-Way Mixed-Oracle Physics Ceiling (Vector Audit)**:
  - **Poppler vs macOS CoreGraphics contradiction**: On identical `QuickLook/Preview.pdf` pages (`0.000px` layout error across 7 fixtures), Poppler (`pdftoppm`, hinted gamma `1.0`) and macOS CoreGraphics (`fontSmoothing=true`, `+14%` optical stem ink) agree on only **`25.0%` `FG within16`** / **`90.92%` `Whole within16`** (`10.0%` `FG within16` on identical `formatting.pages` PDF). Because the mixed corpus combines Poppler-rasterized `QuickLook/Preview.pdf` with CoreGraphics-rasterized `preview.jpg`/`qlmanage`, a single unified rasterizer faces a hard physics ceiling well below `82%` `FG within16` (~`52–60%` `FG within16` / ~`96.5–97.2%` `Whole within16`).
  - **Display P3 vs sRGB ICC offset & unified `--srgb-convert` / `--pdf-engine coregraphics` audit**: Raw `preview.jpg` thumbnails carry Display P3 profiles while `pgx2` outputs sRGB. Across all **39 macOS fixtures** under `--srgb-convert` (Poppler PDF), color-managed parity records `mean_SSIM8 = 0.9515` (`uniq = 0.9514`), `mean_fgSSIM8 = 0.7390`, `mean_InkIoU = 0.7745`, **`mean_w16 = 95.22%`**, **`mean_fg_w16 = 40.02%`** (`+5.40%p` over raw `34.62%`), `mean_MAE = 3.70` (floors `0.8405 / 0.3173 / 0.4720`). Under `--srgb-convert --pdf-engine coregraphics`, unified color-managed + CoreGraphics PDF parity records `mean_SSIM8 = 0.9364` (`uniq = 0.9359`), `mean_fgSSIM8 = 0.6838` (`uniq = 0.6815`), `mean_InkIoU = 0.7360` (`uniq = 0.7315`), `mean_w16 = 94.60%`, `mean_fg_w16 = 35.52%`, `mean_MAE = 4.68` (floors `0.8405 / 0.3173 / 0.4720`).
  - **CoreGraphics vector proof on `pgx2` PDF output**: Rendering `pgx2-cli export-pdf` output through macOS CoreGraphics (`fontSmoothing=true`) lifts `sample-content.pages` to **`81.9%` `FG within16` / `99.96%` `Whole within16`** (zero failing pixels on `'T'` and `'a'`). Across 8 representative fixtures (`kitchen-sink`, `formatting`, `iwaread_go-magnetar`, `testPages2013`, `dropcap`, `chart`, `equation`, `image_mask_rotate`) against sRGB `preview.jpg`, `pgx2-raster` beats `pgx2 export-pdf + CoreGraphics` on `SSIM8` on all 8 (`0.9142–0.9793` vs `0.8674–0.9597`), while CoreGraphics PDF reaches `W16 97.55%` on `equation`, `96.57%` (`FG w16 69.49%`) on `chart`, `96.13%` (`FG w16 42.11%`) on `formatting`, and `95.71%` on `dropcap` — confirming sub-pixel layout geometry and the cross-rasterizer ceiling.
- **Expanded page-count, uncompared-page integrity (`24/24`, zero blind pages) & duplicate-fixture accounting**: **`7/7` (`100.0%`)** exact multi-page match across all `QuickLook/Preview.pdf` oracles, PLUS **`30/30` (`100.0%`)** `Metadata/Properties.plist` (`isMultiPage`) consistency across single-image IWA thumbnail fixtures (`single_page_oracle_only`). Every remaining page beyond single-page embedded previews (`24` uncompared pages out of `68` generated on Linux / `69` on macOS) is verified fail-closed by the uncompared-page integrity gate (`24/24 integrity_ok`: exact page-1 pixel dimension match, archive physical `pt` match `<= 2.0pt`, non-blank finite ink content, and deterministic SHA-256 pixel digest) so zero pages are blind. Identical directory-bundle/zip pair (`native_dir_bundle.pages` == `native_wp_korean_table_image.pages`) is flagged as a duplicate and deduplicated `unique_mean_*` aggregates are reported alongside the full corpus.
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
| Fixtures / Unique Fixtures Compared | **`38` (`37` unique, `1` dup)** (`native_wp_legacy09` lacks embedded preview without `qlmanage`) | **`39` (`38` unique, `1` dup)** (`0` missing oracles) |
| Pages Compared / Generated (`Uncompared Integrity`) | **`44` / `68` (`24/24` verified, `0` blind)** | **`45` / `69` (`24/24` verified, `0` blind)** |
| Exact Dimension Match (`0px` delta, pre-pad/crop) | **`26/44` (`59.1%`)** | **`27/45` (`60.0%`)** |
| Physical Page Size (`<= 2.0pt`) | **`39/39` (`100.0%`)** | **`39/39` (`100.0%`)** |
| PDF Multi-Page Count Match | **`7/7` (`100.0%`)** | **`7/7` (`100.0%`)** |
| Single-Image `isMultiPage` Match (`single_page_oracle_only`) | **`30/30` (`100.0%`)** (`31` thumbnail fixtures) | **`30/30` (`100.0%`)** (`32` thumbnail fixtures) |
| Mean Strict 0-LSB **`FG Exact`** / `Whole Exact` (`diff == 0`) | **`8.88%`** / `87.14%` (unique: `8.21%` / `87.19%`) | **`9.96%`** / `86.56%` (unique: `9.31%` / `86.59%`) |
| Mean Foreground **`fgSSIM8`** | **`0.7006`** (unique: `0.7010`, CI floor `>= 0.670`) | **`0.7389`** (unique: `0.7381`, CI floor `>= 0.705`) |
| Mean **`Ink IoU`** | **`0.7361`** (unique: `0.7325`, CI floor `>= 0.705`) | **`0.7743`** (unique: `0.7708`, CI floor `>= 0.740`) |
| Mean Whole-Page **`SSIM8`** | **`0.9455`** (unique: `0.9458`, CI floor `>= 0.930`) | **`0.9515`** (unique: `0.9514`, CI floor `>= 0.935`) |
| Mean `FG within16` / `Whole within16` | **`30.02%` / `94.23%`** (unique: `29.36%` / `94.23%`, CI floors `>= 27.0%` / `>= 93.0%`) | **`34.62%` / `94.61%`** (unique: `34.00%` / `94.60%`, CI floors `>= 31.0%` / `>= 93.5%`) |
| Mean `MAE (RGB)` | **`4.26`** (unique: `4.27`) | **`3.80`** (unique: `3.82`) |
| Per-Doc Floors (`SSIM8` / `fgSSIM8` / `InkIoU`) | **`0.8123` / `0.2231` / `0.3532`** (CI floors: `0.785`/`0.195`/`0.320`) | **`0.8405` / `0.3173` / `0.4717`** (CI floors: `0.815`/`0.285`/`0.435`) |

### Per-Fixture Breakdown (39 Fixtures; Linux CI Bundled-Font vs macOS System Fonts; `FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` / `Whole w16` / `FG w16`)

| Corpus Fixture | Pages | Phys Δ (`pt`) | Linux CI (`FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` / `W16` / `FG16`) | macOS (`FG Ex` / `fgSSIM8` / `InkIoU` / `SSIM8` / `W16` / `FG16`) |
| :--- | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `1/4` | `0.22, 0.36` | `21.11%` / `0.8581` / `0.8152` / `0.9992` / `99.88%` / `49.03%` | `20.80%` / `0.8896` / `0.8332` / `0.9994` / `99.87%` / `47.26%` |
| `emoji.pages` | `1/1` | `0.22, 0.36` | `8.39%` / `0.4561` / `0.5549` / `0.9915` / `99.46%` / `19.30%` | `11.43%` / `0.8715` / `0.8260` / `0.9981` / `99.58%` / `29.48%` |
| `swifttext_Sample.pages` | `1/1` | `0.22, 0.36` | `2.05%` / `0.8373` / `0.7825` / `0.9978` / `99.64%` / `29.65%` | `2.70%` / `0.8395` / `0.7848` / `0.9978` / `99.68%` / `37.30%` |
| `native_pages/native_page_layout.pages` | `1/1` | `0.22, 0.36` | `11.20%` / `0.7999` / `0.7627` / `0.9926` / `99.05%` / `41.31%` | `10.08%` / `0.7699` / `0.7458` / `0.9915` / `99.02%` / `39.99%` |
| `apache_tika/testPagesLayout.pages` | `1/1` | `0.00, 0.00` | `32.08%` / `0.8831` / `0.9708` / `0.9876` / `98.91%` / `83.79%` | `32.25%` / `0.8914` / `0.9752` / `0.9885` / `98.94%` / `84.20%` |
| `native_pages/native_korean_typography.pages` | `1/1` | `0.22, 0.36` | `7.80%` / `0.6314` / `0.6516` / `0.9768` / `98.06%` / `22.57%` | `7.81%` / `0.8068` / `0.7724` / `0.9879` / `98.46%` / `31.18%` |
| `apache_tika/testPages.pages` | `2/2` | `0.50, 0.25` | `18.61%` / `0.8373` / `0.8019` / `0.9707` / `96.05%` / `37.63%` | `22.22%` / `0.8931` / `0.8599` / `0.9842` / `96.87%` / `46.34%` |
| `apache_tika/testPagesComments.pages` | `2/2` | `0.50, 0.25` | `9.01%` / `0.8886` / `0.8288` / `0.9717` / `94.48%` / `35.49%` | `12.42%` / `0.9304` / `0.8891` / `0.9830` / `95.74%` / `49.30%` |
| `native_pages/native_advanced_dropcap.pages` | `1/1` | `0.00, 0.00` | `0.53%` / `0.7046` / `0.6999` / `0.9510` / `94.34%` / `15.87%` | `1.54%` / `0.8780` / `0.8371` / `0.9797` / `95.65%` / `29.89%` |
| `native_pages/native_advanced_toc.pages` | `1/2` | `0.00, 0.00` | `1.32%` / `0.7431` / `0.7155` / `0.9633` / `95.84%` / `20.31%` | `1.29%` / `0.8478` / `0.7868` / `0.9784` / `96.12%` / `22.45%` |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `2/2` | `0.50, 0.25` | `8.85%` / `0.8811` / `0.8222` / `0.9665` / `94.02%` / `34.91%` | `11.70%` / `0.9045` / `0.8637` / `0.9738` / `95.07%` / `45.69%` |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `2/2` | `0.50, 0.25` | `7.34%` / `0.8585` / `0.7884` / `0.9600` / `93.30%` / `28.65%` | `10.84%` / `0.8982` / `0.8397` / `0.9720` / `94.58%` / `40.71%` |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `2/2` | `0.50, 0.25` | `7.35%` / `0.8586` / `0.7883` / `0.9600` / `93.29%` / `28.65%` | `10.83%` / `0.8982` / `0.8397` / `0.9720` / `94.57%` / `40.71%` |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `2/2` | `0.50, 0.25` | `7.34%` / `0.8583` / `0.7884` / `0.9600` / `93.30%` / `28.64%` | `10.84%` / `0.8980` / `0.8398` / `0.9719` / `94.57%` / `40.70%` |
| `native_pages/native_advanced_equation.pages` | `1/1` | `0.00, 0.00` | `0.51%` / `0.6234` / `0.6330` / `0.9677` / `97.36%` / `19.06%` | `0.63%` / `0.6675` / `0.6736` / `0.9718` / `97.51%` / `22.13%` |
| `native_pages/native_advanced_chart.pages` | `1/1` | `0.00, 0.00` | `0.14%` / `0.7937` / `0.8985` / `0.9683` / `91.80%` / `19.63%` | `0.12%` / `0.8050` / `0.9051` / `0.9701` / `91.88%` / `20.15%` |
| `native_pages/native_advanced_multicolumn.pages` | `1/2` | `0.00, 0.00` | `1.38%` / `0.8429` / `0.7595` / `0.9676` / `94.04%` / `21.30%` | `1.16%` / `0.8536` / `0.7763` / `0.9699` / `94.18%` / `22.60%` |
| `iwaread_go-magnetar.pages` | `1/9` | `0.22, 0.36` | `9.46%` / `0.8666` / `0.7982` / `0.9559` / `94.09%` / `54.21%` | `10.11%` / `0.8994` / `0.8278` / `0.9666` / `94.66%` / `58.45%` |
| `formatting.pages` | `1/2` | `0.22, 0.36` | `4.22%` / `0.7906` / `0.7463` / `0.9637` / `95.22%` / `25.86%` | `4.60%` / `0.8025` / `0.7708` / `0.9658` / `95.51%` / `29.34%` |
| `native_pages/native_advanced_merged_table.pages` | `1/1` | `0.22, 0.36` | `16.75%` / `0.7668` / `0.9127` / `0.9647` / `96.89%` / `68.89%` | `17.08%` / `0.7728` / `0.9204` / `0.9656` / `97.05%` / `70.32%` |
| `native_pages/native_grouped_shapes_arrows_shadows.pages` | `1/1` | `0.00, 0.00` | `1.41%` / `0.7585` / `0.8866` / `0.9506` / `89.08%` / `23.43%` | `1.64%` / `0.7751` / `0.8958` / `0.9541` / `89.21%` / `24.15%` |
| `native_pages/native_modern_comments_tracked_changes.pages` | `1/1` | `0.00, 0.00` | `3.78%` / `0.6094` / `0.6859` / `0.9425` / `94.16%` / `12.82%` | `5.15%` / `0.6838` / `0.7431` / `0.9540` / `94.54%` / `16.87%` |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `0.22, 0.36` | `33.52%` / `0.6885` / `0.8707` / `0.9365` / `94.42%` / `54.71%` | `34.73%` / `0.7695` / `0.9077` / `0.9534` / `94.95%` / `58.05%` |
| `native_pages/native_wp_korean_table_image.pages` *(dup of bundle)* | `1/1` | `0.22, 0.36` | `33.52%` / `0.6885` / `0.8707` / `0.9365` / `94.42%` / `54.71%` | `34.73%` / `0.7695` / `0.9077` / `0.9534` / `94.95%` / `58.05%` |
| `native_pages/native_advanced_image_mask_rotate.pages` | `1/1` | `0.00, 0.00` | `0.61%` / `0.8497` / `0.8837` / `0.9600` / `87.86%` / `22.64%` | `0.52%` / `0.8231` / `0.8762` / `0.9529` / `87.77%` / `22.49%` |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `0.22, 0.36` | *phys-size verified (no embedded preview)* | `23.07%` / `0.7389` / `0.9013` / `0.9467` / `96.80%` / `73.35%` |
| `kitchen-sink.pages` | `1/2` | `0.22, 0.36` | `2.84%` / `0.7854` / `0.7340` / `0.9484` / `93.31%` / `25.25%` | `2.92%` / `0.7751` / `0.7313` / `0.9459` / `93.53%` / `27.86%` |
| `native_pages/native_mixed_portrait_landscape_sections.pages` | `1/3` | `0.00, 0.00` | `6.05%` / `0.4396` / `0.5485` / `0.9519` / `97.14%` / `17.57%` | `4.53%` / `0.3173` / `0.4902` / `0.9416` / `96.80%` / `12.94%` |
| `native_pages/native_nested_lists_links_callouts.pages` | `1/1` | `0.00, 0.00` | `4.11%` / `0.6300` / `0.6207` / `0.9324` / `93.80%` / `17.95%` | `4.59%` / `0.6267` / `0.6369` / `0.9313` / `93.81%` / `18.64%` |
| `native_pages/native_chart_suite_multitype.pages` | `1/2` | `0.00, 0.00` | `1.55%` / `0.4224` / `0.6053` / `0.9322` / `94.66%` / `6.82%` | `1.30%` / `0.3824` / `0.5875` / `0.9272` / `94.54%` / `5.74%` |
| `apache_tika/testPages2013.pages` | `1/2` | `0.50, 0.25` | `3.12%` / `0.7461` / `0.7281` / `0.9191` / `91.73%` / `33.43%` | `3.32%` / `0.7582` / `0.7425` / `0.9231` / `91.91%` / `35.43%` |
| `native_pages/native_resume_cv_layout.pages` | `1/1` | `0.00, 0.00` | `0.36%` / `0.6171` / `0.6439` / `0.9187` / `93.18%` / `14.39%` | `0.33%` / `0.5994` / `0.6442` / `0.9149` / `93.11%` / `15.03%` |
| `native_pages/native_modern_headers_footers_pagenum.pages` | `1/3` | `0.00, 0.00` | `3.25%` / `0.4967` / `0.5595` / `0.9234` / `95.09%` / `14.03%` | `2.36%` / `0.4217` / `0.5274` / `0.9112` / `94.69%` / `11.21%` |
| `native_pages/native_modern_footnotes_endnotes.pages` | `1/2` | `0.00, 0.00` | `2.65%` / `0.5157` / `0.5918` / `0.9128` / `93.73%` / `11.62%` | `1.92%` / `0.4619` / `0.5673` / `0.9031` / `93.32%` / `9.44%` |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `1/2` | `0.50, 0.25` | `0.01%` / `0.7648` / `0.8042` / `0.9018` / `83.61%` / `16.01%` | `0.00%` / `0.7576` / `0.8038` / `0.8978` / `82.33%` / `11.46%` |
| `native_pages/native_invoice_live_formulas_table.pages` | `1/1` | `0.22, 0.36` | `0.01%` / `0.4844` / `0.7181` / `0.8957` / `93.44%` / `34.19%` | `0.02%` / `0.4776` / `0.7267` / `0.8944` / `93.43%` / `34.12%` |
| `native_pages/native_multilingual_cjk_rtl_bidi.pages` | `1/1` | `0.00, 0.00` | `2.65%` / `0.2231` / `0.3532` / `0.8123` / `90.53%` / `9.54%` | `3.97%` / `0.5333` / `0.5739` / `0.8931` / `92.49%` / `17.80%` |
| `native_pages/native_dtp_brochure_pagelayout.pages` | `1/2` | `0.22, 0.36` | `60.57%` / `0.7100` / `0.8941` / `0.8790` / `91.36%` / `73.85%` | `60.60%` / `0.7127` / `0.8947` / `0.8803` / `91.42%` / `74.01%` |
| `native_pages/native_academic_paper_showcase.pages` | `1/1` | `0.00, 0.00` | `2.02%` / `0.4144` / `0.4548` / `0.8404` / `90.35%` / `13.19%` | `2.52%` / `0.4167` / `0.4717` / `0.8405` / `90.52%` / `15.30%` |
| **Platform Mean (Zero Resize)** | **`44` / `45`** | **`<= 0.50pt`** | **`8.88%` / `0.7006` / `0.7361` / `0.9455` / `94.23%` / `30.02%`** | **`9.96%` / `0.7389` / `0.7743` / `0.9515` / `94.61%` / `34.62%`** |
| **Unique-Fixture Mean (Excl. 1 Dup)** | **`43` / `44`** | **`<= 0.50pt`** | **`8.21%` / `0.7010` / `0.7325` / `0.9458` / `94.23%` / `29.36%`** | **`9.31%` / `0.7381` / `0.7708` / `0.9514` / `94.60%` / `34.00%`** |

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
