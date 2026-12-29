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
- **Strict `FG Exact` first vs relaxed similarity metrics**: reports foreground exact ink match `FG Exact` (`diff == 0` RGB on ink union `luma < 240`) first alongside `fgSSIM8`, `InkIoU`, `SSIM8`, `Whole within16`, `FG within16`, and whole-page `exact_pct`. Zero pages achieve 100% `0-LSB` identity against external reference previews (`mean_fg_exact_pct` is **`9.05%`** Linux bundled OFL / **`10.21%`** macOS system fonts across the expanded 38/39-fixture corpus) due to cross-rasterizer antialiasing, pure-Rust OpenType shaping vs OS text engines, and sRGB compositing vs OS color management.
- **3-Way Mixed-Oracle Physics Ceiling (Vector Audit)**:
  - **Poppler vs macOS CoreGraphics contradiction**: On identical `QuickLook/Preview.pdf` pages (`0.000px` layout error across 7 fixtures), Poppler (`pdftoppm`, hinted gamma `1.0`) and macOS CoreGraphics (`fontSmoothing=true`, `+14%` optical stem ink) agree on only **`25.0%` `FG within16`** / **`90.92%` `Whole within16`** (`10.0%` `FG within16` on identical `formatting.pages` PDF). Because the mixed corpus combines Poppler-rasterized `QuickLook/Preview.pdf` with CoreGraphics-rasterized `preview.jpg`/`qlmanage`, a single unified rasterizer faces a hard physics ceiling well below `82%` `FG within16` (~`52–60%` `FG within16` / ~`96.5–97.2%` `Whole within16`).
  - **Display P3 vs sRGB ICC offset & unified `--srgb-convert` / `--pdf-engine coregraphics` audit**: Raw `preview.jpg` thumbnails carry Display P3 profiles while `pgx2` outputs sRGB. Across all **39 macOS fixtures** under `--srgb-convert` (Poppler PDF), color-managed parity records `mean_SSIM8 = 0.9616` (`uniq = 0.9617`), `mean_fgSSIM8 = 0.7930`, `mean_InkIoU = 0.8014`, **`mean_w16 = 95.39%`**, **`mean_fg_w16 = 41.12%`** (`+5.50%p` over raw `35.62%`), `mean_MAE = 3.22` (floors `0.8843 / 0.5705 / 0.6085`). Under `--srgb-convert --pdf-engine coregraphics`, unified color-managed + CoreGraphics PDF parity records `mean_SSIM8 = 0.9465` (`uniq = 0.9463`), `mean_fgSSIM8 = 0.7378` (`uniq = 0.7368`), `mean_InkIoU = 0.7630` (`uniq = 0.7595`), `mean_w16 = 94.78%`, `mean_fg_w16 = 36.62%`, `mean_MAE = 4.20` (floors `0.8643 / 0.5325 / 0.5976`).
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
| Mean Strict 0-LSB **`FG Exact`** / `Whole Exact` (`diff == 0`) | **`9.05%`** / `87.20%` (unique: `8.40%` / `87.25%`) | **`10.21%`** / `86.63%` (unique: `9.57%` / `86.66%`) |
| Mean Foreground **`fgSSIM8`** | **`0.7482`** (unique: `0.7497`, CI floor `>= 0.715`) | **`0.7929`** (unique: `0.7934`, CI floor `>= 0.755`) |
| Mean **`Ink IoU`** | **`0.7592`** (unique: `0.7565`, CI floor `>= 0.725`) | **`0.8012`** (unique: `0.7988`, CI floor `>= 0.765`) |
| Mean Whole-Page **`SSIM8`** | **`0.9551`** (unique: `0.9556`, CI floor `>= 0.940`) | **`0.9615`** (unique: `0.9617`, CI floor `>= 0.945`) |
| Mean `FG within16` / `Whole within16` | **`30.67%` / `94.39%`** (unique: `30.04%` / `94.39%`, CI floors `>= 28.0%` / `>= 93.3%`) | **`35.62%` / `94.77%`** (unique: `35.05%` / `94.77%`, CI floors `>= 32.5%` / `>= 93.8%`) |
| Mean `MAE (RGB)` | **`3.83`** (unique: `3.82`) | **`3.32`** (unique: `3.34`) |
| Per-Doc Floors (`SSIM8` / `fgSSIM8` / `InkIoU`) | **`0.8524` / `0.3640` / `0.4524`** (CI floors: `0.825`/`0.330`/`0.420`) | **`0.8842` / `0.5703` / `0.6082`** (CI floors: `0.860`/`0.530`/`0.570`) |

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
| `native_pages/native_mixed_portrait_landscape_sections.pages` | `1/3` | `0.00, 0.00` | `7.18%` / `0.6961` / `0.6952` / `0.9740` / `97.56%` / `23.13%` | `7.85%` / `0.7023` / `0.7138` / `0.9745` / `97.57%` / `23.98%` |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `2/2` | `0.50, 0.25` | `8.85%` / `0.8811` / `0.8222` / `0.9665` / `94.02%` / `34.91%` | `11.70%` / `0.9045` / `0.8637` / `0.9738` / `95.07%` / `45.69%` |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `2/2` | `0.50, 0.25` | `7.34%` / `0.8585` / `0.7884` / `0.9600` / `93.30%` / `28.65%` | `10.84%` / `0.8982` / `0.8397` / `0.9720` / `94.58%` / `40.71%` |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `2/2` | `0.50, 0.25` | `7.35%` / `0.8586` / `0.7883` / `0.9600` / `93.29%` / `28.65%` | `10.83%` / `0.8982` / `0.8397` / `0.9720` / `94.57%` / `40.71%` |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `2/2` | `0.50, 0.25` | `7.34%` / `0.8583` / `0.7884` / `0.9600` / `93.30%` / `28.64%` | `10.84%` / `0.8980` / `0.8398` / `0.9719` / `94.57%` / `40.70%` |
| `native_pages/native_advanced_equation.pages` | `1/1` | `0.00, 0.00` | `0.51%` / `0.6234` / `0.6330` / `0.9677` / `97.36%` / `19.06%` | `0.63%` / `0.6675` / `0.6736` / `0.9718` / `97.51%` / `22.13%` |
| `native_pages/native_modern_headers_footers_pagenum.pages` | `1/3` | `0.00, 0.00` | `3.68%` / `0.7734` / `0.7087` / `0.9675` / `95.83%` / `19.84%` | `4.08%` / `0.7995` / `0.7498` / `0.9712` / `96.05%` / `24.02%` |
| `native_pages/native_advanced_chart.pages` | `1/1` | `0.00, 0.00` | `0.14%` / `0.7937` / `0.8985` / `0.9683` / `91.80%` / `19.63%` | `0.12%` / `0.8050` / `0.9051` / `0.9701` / `91.88%` / `20.15%` |
| `native_pages/native_advanced_multicolumn.pages` | `1/2` | `0.00, 0.00` | `1.38%` / `0.8429` / `0.7595` / `0.9676` / `94.04%` / `21.30%` | `1.16%` / `0.8536` / `0.7763` / `0.9699` / `94.18%` / `22.60%` |
| `native_pages/native_advanced_merged_table.pages` | `1/1` | `0.22, 0.36` | `16.71%` / `0.7722` / `0.9077` / `0.9655` / `96.67%` / `66.81%` | `17.02%` / `0.7841` / `0.9152` / `0.9673` / `96.82%` / `68.22%` |
| `iwaread_go-magnetar.pages` | `1/9` | `0.22, 0.36` | `9.46%` / `0.8666` / `0.7982` / `0.9559` / `94.09%` / `54.21%` | `10.11%` / `0.8994` / `0.8278` / `0.9666` / `94.66%` / `58.45%` |
| `formatting.pages` | `1/2` | `0.22, 0.36` | `4.22%` / `0.7906` / `0.7463` / `0.9637` / `95.22%` / `25.86%` | `4.60%` / `0.8025` / `0.7708` / `0.9658` / `95.51%` / `29.34%` |
| `native_pages/native_modern_footnotes_endnotes.pages` | `1/2` | `0.00, 0.00` | `2.95%` / `0.7692` / `0.7291` / `0.9596` / `94.48%` / `15.34%` | `3.28%` / `0.7942` / `0.7628` / `0.9640` / `94.64%` / `18.10%` |
| `native_pages/native_chart_suite_multitype.pages` | `1/2` | `0.00, 0.00` | `1.66%` / `0.6305` / `0.7392` / `0.9590` / `95.07%` / `6.93%` | `1.80%` / `0.6564` / `0.7540` / `0.9619` / `95.16%` / `7.98%` |
| `native_pages/native_grouped_shapes_arrows_shadows.pages` | `1/1` | `0.00, 0.00` | `1.64%` / `0.7785` / `0.8921` / `0.9550` / `89.19%` / `23.89%` | `1.61%` / `0.7768` / `0.8920` / `0.9546` / `89.19%` / `24.03%` |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `0.22, 0.36` | `33.28%` / `0.6917` / `0.8567` / `0.9372` / `94.30%` / `53.94%` | `34.48%` / `0.7729` / `0.8937` / `0.9541` / `94.81%` / `57.15%` |
| `native_pages/native_wp_korean_table_image.pages` *(dup of bundle)* | `1/1` | `0.22, 0.36` | `33.28%` / `0.6917` / `0.8567` / `0.9372` / `94.30%` / `53.94%` | `34.48%` / `0.7729` / `0.8937` / `0.9541` / `94.81%` / `57.15%` |
| `native_pages/native_modern_comments_tracked_changes.pages` | `1/1` | `0.00, 0.00` | `4.42%` / `0.6530` / `0.7148` / `0.9497` / `94.34%` / `14.43%` | `4.93%` / `0.6799` / `0.7432` / `0.9536` / `94.48%` / `16.42%` |
| `native_pages/native_advanced_image_mask_rotate.pages` | `1/1` | `0.00, 0.00` | `0.61%` / `0.8497` / `0.8837` / `0.9600` / `87.86%` / `22.64%` | `0.52%` / `0.8231` / `0.8762` / `0.9529` / `87.77%` / `22.49%` |
| `native_pages/native_dtp_brochure_pagelayout.pages` | `1/2` | `0.22, 0.36` | `62.74%` / `0.8713` / `0.9432` / `0.9470` / `92.79%` / `77.63%` | `62.78%` / `0.8770` / `0.9436` / `0.9493` / `92.91%` / `77.97%` |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `0.22, 0.36` | *phys-size verified (no embedded preview)* | `22.84%` / `0.7458` / `0.8879` / `0.9481` / `96.64%` / `72.15%` |
| `kitchen-sink.pages` | `1/2` | `0.22, 0.36` | `2.84%` / `0.7854` / `0.7340` / `0.9484` / `93.31%` / `25.25%` | `2.92%` / `0.7751` / `0.7313` / `0.9459` / `93.53%` / `27.86%` |
| `native_pages/native_invoice_live_formulas_table.pages` | `1/1` | `0.22, 0.36` | `0.03%` / `0.6800` / `0.7392` / `0.9370` / `93.55%` / `34.82%` | `0.04%` / `0.6943` / `0.7572` / `0.9398` / `93.71%` / `36.14%` |
| `native_pages/native_nested_lists_links_callouts.pages` | `1/1` | `0.00, 0.00` | `4.46%` / `0.6528` / `0.6124` / `0.9367` / `93.82%` / `17.92%` | `4.89%` / `0.6595` / `0.6347` / `0.9377` / `93.89%` / `19.07%` |
| `native_pages/native_resume_cv_layout.pages` | `1/1` | `0.00, 0.00` | `0.40%` / `0.6778` / `0.6475` / `0.9322` / `93.25%` / `15.40%` | `0.36%` / `0.6533` / `0.6484` / `0.9279` / `93.16%` / `15.45%` |
| `apache_tika/testPages2013.pages` | `1/2` | `0.50, 0.25` | `3.12%` / `0.7461` / `0.7281` / `0.9191` / `91.73%` / `33.43%` | `3.32%` / `0.7582` / `0.7425` / `0.9231` / `91.91%` / `35.43%` |
| `native_pages/native_multilingual_cjk_rtl_bidi.pages` | `1/1` | `0.00, 0.00` | `3.53%` / `0.3640` / `0.4524` / `0.8524` / `91.53%` / `12.71%` | `4.71%` / `0.6243` / `0.6499` / `0.9159` / `92.92%` / `19.06%` |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `1/2` | `0.50, 0.25` | `0.01%` / `0.7648` / `0.8042` / `0.9018` / `83.61%` / `16.01%` | `0.00%` / `0.7576` / `0.8038` / `0.8978` / `82.33%` / `11.46%` |
| `native_pages/native_academic_paper_showcase.pages` | `1/1` | `0.00, 0.00` | `2.68%` / `0.5705` / `0.5970` / `0.8841` / `91.34%` / `15.38%` | `2.92%` / `0.5703` / `0.6082` / `0.8842` / `91.43%` / `16.99%` |
| **Platform Mean (Zero Resize)** | **`44` / `45`** | **`<= 0.50pt`** | **`9.05%` / `0.7482` / `0.7592` / `0.9551` / `94.39%` / `30.67%`** | **`10.21%` / `0.7929` / `0.8012` / `0.9615` / `94.77%` / `35.62%`** |
| **Unique-Fixture Mean (Excl. 1 Dup)** | **`43` / `44`** | **`<= 0.50pt`** | **`8.40%` / `0.7497` / `0.7565` / `0.9556` / `94.39%` / `30.04%`** | **`9.57%` / `0.7934` / `0.7988` / `0.9617` / `94.77%` / `35.05%`** |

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
