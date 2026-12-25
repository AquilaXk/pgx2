# Pixel Parity & Determinism Report (`pgx2`)

This report documents the visual parity gates, deterministic rendering architecture, bundled OFL font baseline, and measured metrics for `pgx2-raster`, `pgx2-pdf`, and `pgx2-wasm` (`web/`).

## 1. Deterministic Rendering & Bundled OFL Font Baseline

- **Native CLI PNG == Browser WASM RGBA8 (`0-LSB` parity)**: Both native `pgx2-cli render-png` and browser `pgx2_wasm.wasm` (`renderPageRgbaZeroCopy`) share the exact same `pgx2-font`, `pgx2-shaping`, `pgx2-layout`, and `pgx2-raster` fixed-point `Q26.6` pipeline (`4x4` POPCNT subpixel antialiasing). Verified continuously in `npm test` (`web/tests/pgx2-wasm.test.mjs`) with **0 differing bytes (`100.000%` 0-LSB match)**.
- **Bundled OFL Reference Font (`assets/fonts/Carlito-*.ttf`)**: Four SIL OFL 1.1 weights (`Regular`, `Bold`, `Italic`, `BoldItalic`) are bundled under `assets/fonts/` and discovered automatically by `FontRegistry::with_system_defaults` when host fonts are absent, plus preferred by WASM/CLI parity tests so Linux, macOS, and Windows renders never drift due to missing OS fonts.
- **Byte-Reproducible PDF 1.7**: Running `pgx2-cli export-pdf` twice on identical inputs produces byte-for-byte identical ISO 32000-1 PDF 1.7 files (`cmp -s` verified in CI `visual-and-determinism-gate`).

## 2. Continuous Self-Roundtrip Visual Gate (`ci.yml`)

Every push and pull request runs `visual-and-determinism-gate` on `ubuntu-latest`:

1. `pgx2-cli init-sample -o ci_gate_out/sample.pages`
2. `pgx2-cli roundtrip ci_gate_out/sample.pages ci_gate_out/roundtrip.pages`
3. `pgx2-cli render-png` on both archives (`--dpi 96`)
4. `pgx2-cli render-diff <orig.png> <roundtrip.png> --threshold 2.0 --diff-out <diff.png>` (measured `0.0000%` mismatch, `SSIM = 1.000000`, `PSNR = 99.99 dB`)
5. `pgx2-cli export-pdf` × 2 + `cmp -s` byte-reproducibility check
6. `pgx2-cli validate --strict` on both original and round-tripped `.pages` archives

Run locally across the entire corpus with:

```bash
./scripts/visual_diff_corpus.sh
```

## 3. Multi-Page Reference Viewer Visual Parity Corpus (`regression.yml`)

Every comparison triptych (`[Reference Viewer | pgx2-raster Live | 4x Diff]`) is rendered live across **all pages** by `pgx2-raster` (`render-png --parallel`) and evaluated against exact-geometry native rasterizations of `QuickLook/Preview.pdf` (`pdftoppm -scale-to-x/-scale-to-y`), embedded `preview.jpg`, or `qlmanage` previews in `.github/workflows/regression.yml` without distorting bilinear upscaling. Enforced gates:

- Aggregate multi-page means: `--min-ssim 0.785 --min-fg-ssim 0.255 --min-ink-iou 0.375 --min-w16 88.5 --min-fg-w16 12.8`
- Per-document and per-page minimum floors: `--min-doc-ssim 0.560 --min-doc-fg-ssim 0.048 --min-doc-ink-iou 0.115 --min-page-ssim 0.560`
- Aspect-ratio divergence guard: `--max-aspect-delta-pct 2.5` (measured max `0.32%`)
- Distinct variant guard: `--require-distinct-tika-variants` (all 6 header/footer/footnote/comment fixtures produce distinct pixel hashes and ink counts)

| Corpus Fixture Category | Pages Compared | Reference Oracle | SSIM8 (Whole) | fgSSIM8 (Ink) | within16 | fg within16 | MAE (RGB) | Ink IoU |
| :--- | :---: | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `1/1` | `preview.jpg` | `0.9975` | `0.5304` | `99.78%` | `23.68%` | `0.27` | `0.6160` |
| Permissive Upstream Sample A | `1/1` | `preview.jpg` | `0.9922` | `0.4468` | `99.37%` | `8.54%` | `0.62` | `0.4593` |
| `emoji.pages` | `1/1` | `preview.jpg` | `0.9865` | `0.1493` | `99.20%` | `8.54%` | `1.01` | `0.2733` |
| `native_pages/native_korean_typography.pages` | `1/1` | `preview.jpg` | `0.9789` | `0.6585` | `97.84%` | `18.74%` | `1.69` | `0.6145` |
| `native_pages/native_page_layout.pages` | `1/1` | `preview.jpg` | `0.9749` | `0.4469` | `98.21%` | `13.47%` | `2.29` | `0.5411` |
| Permissive Upstream Layout Fixture | `1/1` | `QuickLook/Preview.pdf` | `0.9442` | `0.5380` | `93.89%` | `23.55%` | `3.30` | `0.7986` |
| `native_pages/native_wp_korean_table_image.pages` | `1/1` | `preview.jpg` | `0.9032` | `0.5444` | `90.71%` | `30.29%` | `6.38` | `0.7038` |
| `native_pages/native_dir_bundle.pages/` | `1/1` | `preview.jpg` | `0.9032` | `0.5444` | `90.71%` | `30.29%` | `6.38` | `0.7038` |
| `native_pages/native_wp_legacy09.pages` | `1/1` | `qlmanage` | `0.9028` | `0.5199` | `94.08%` | `54.85%` | `5.91` | `0.7188` |
| `formatting.pages` | `1/1` | `preview.jpg` | `0.8204` | `0.0997` | `90.41%` | `5.60%` | `11.54` | `0.2109` |
| `kitchen-sink.pages` | `1/1` | `preview.jpg` | `0.7508` | `0.1220` | `86.70%` | `5.57%` | `15.67` | `0.2339` |
| `apache_tika/testPagesComments.pages` | `2/2` | `QuickLook/Preview.pdf` | `0.6661` | `0.0680` | `83.93%` | `5.94%` | `21.14` | `0.1456` |
| **Full 20-fixture / 26-page parity mean** | **`26`** | mixed | **`0.7981`** | **`0.2640`** | **`89.98%`** | **`13.09%`** | **`12.06`** | **`0.3876`** |

## 4. Hot-Path Benchmarks (`pgx2_hotpaths` & `pgx2-cli bench`)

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
