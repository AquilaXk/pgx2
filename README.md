<p align="center">
  <img src="assets/pgx2-logo.svg" width="80" alt="pgx2">
</p>

<h1 align="center">pgx2</h1>

<p align="center">
  Zero-dependency, pure-Rust IWA (<code>.pages</code>) document engine with a local WebAssembly browser studio.
</p>

<p align="center">
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml"><img alt="Security" src="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/releases"><img alt="Release" src="https://img.shields.io/github/v/release/AquilaXk/pgx2?include_prereleases&style=flat-square"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-MIT-blue?style=flat-square"></a>
  <a href="https://github.com/sponsors/AquilaXk"><img alt="GitHub Sponsors" src="https://img.shields.io/github/sponsors/AquilaXk?style=flat-square&logo=githubsponsors&label=Sponsors"></a>
</p>

<p align="center">
  <a href="#quick-start"><b>Quick start</b></a> ·
  <a href="#api--cli"><b>API &amp; CLI</b></a> ·
  <a href="#benchmarks--visual-parity"><b>Benchmarks</b></a> ·
  <a href="#architecture"><b>Architecture</b></a> ·
  <a href="#documentation"><b>Docs</b></a> ·
  <b>English</b> | <a href="README.ko.md">한국어</a>
</p>

`pgx2` (`v2.1.0`, SemVer-compatible with `v2.0.0`, ABI `0x0200_0000`) is a **27-crate**, 100% pure-Rust headless IWA (`.pages` / `.template`) document engine paired with a `wasm32-unknown-unknown` local browser studio and host embed bridge (`web/`). Every crate compiles against Rust `std` alone with zero external dependencies and zero `unsafe` blocks.

## Highlights

- **Zero external dependencies (`Zero-3P`).** `0` third-party crates in `Cargo.toml` and `Cargo.lock` across all 27 workspace crates (MSRV `1.88`) and `0` third-party JavaScript runtime dependencies in `web/`.
- **Memory and thread safety.** `0` `unsafe` blocks and `0` `unsafe fn` across all 27 crates (`#![forbid(unsafe_code)]` across 26 pure-Rust crates and safe `Mutex`-staged `wasm_abi.rs` with `#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]`), `0` `Rc`/`RefCell`, `0` production `.unwrap()`/`.expect()`/`todo!()`, and `27/27` `#[non_exhaustive]` `std::error::Error` types.
- **Schema-free wire preservation.** Zero `.proto` codegen. Protocol Buffers v2 wire preservation (`ComponentSlot::Clean`, `ArchiveObject::untouched_frame`, `RawField::original_wire_bytes`) keeps unknown and future IWA archive fields intact on round-trip save.
- **Headless layout, typography, and export.** TrueType/TTC/OpenType font loading (including `fvar`/`avar`/`gvar`/`hvar` variable fonts, `GSUB`/`GPOS`/BiDi shaping, `COLR`/`CPAL`/`sbix` color emoji, and bundled SIL OFL `Carlito` reference fonts), dual-mode word-processing and page-layout pagination, `64x64` tile 4x4 POPCNT subpixel rasterizer, deterministic PDF 1.7 with `/FontFile2` subsetting, plus OOXML `.docx`, HTML5/MathML, and EPUB 3.3 interop.
- **WebAssembly studio and host embed contract.** `web/` ships a `wasm32-unknown-unknown` `cdylib` (`34` function exports including `pgx2_create_sample`, `0` imports, `64 MiB` cap) with zero-copy Canvas2D, `WebGpuPageRenderer` (WGSL with Canvas2D fallback), `PGXW` binary command stream, React/Vue 3/Web Component adapters, `19/19` host shell `MessagePort` RPCs, and `host-fonts-v1`.
- **Fails closed on untrusted input.** `SecurityBudget` enforces strict caps on ZIP entry count, compression inflation ratio, Snappy decompressed size, wire nesting depth, image dimensions, and transfer payloads, and `budget.validate()?` is enforced unconditionally at every public untrusted-input entrypoint (`PGX2-B027`). `.iwpv2` decryption uses PBKDF2-HMAC-SHA1, AES-128-CBC, and constant-time HMAC-SHA1 verification.
- **Cross-target determinism vs embedded-preview visual similarity.** **Cross-target determinism**: `100.000%` `0-LSB` pixel identity between native CLI PNG and browser WASM RGBA8 (`0` differing bytes in `npm test`). **Embedded-preview / QuickLook visual similarity** (separate from cross-target determinism; `0` automated live desktop-app renders run in cloud CI): zero-resize fixed-DPI parity enforced on **Linux CI** (`9.05%` `FG Exact` / `0.7482` `fgSSIM8` / `0.7592` `Ink IoU` / `0.9551` `SSIM8` across `38` bundled-font fixtures / `44` compared pages) side-by-side with **macOS** (`10.21%` `FG Exact` / `0.7929` `fgSSIM8` / `0.8012` `Ink IoU` / `0.9615` `SSIM8` across `39` fixtures / `45` compared pages; `100.00%` IWA coverage across `42` real docs), with `39/39` absolute physical page-size verification (`<= 2.0pt`), `7/7` (`100.0%`) PDF multi-page count match + `30/30` `Properties.plist` consistency + `24/24` uncompared-page integrity verification (`0` blind pages), `scripts/compare_real_app_oracle.py` for 1:1 desktop-exported PDF checks, monotonic baseline guard (`docs/visual-baseline.json`), tracked [docs/QUALITY_QUEUE.md](docs/QUALITY_QUEUE.md), and bit-level speedups up to `10,402x` on lazy JPEG header probing and `2,639x` on 4x4 POPCNT subpixel rasterization.

## Supported Formats & Outputs

| Format / Output | Read | Write | Render | Notes / Standards |
| :--- | :---: | :---: | :---: | :--- |
| **IWA Archives** (`.pages`, `.template`) | Yes | Yes | Yes | Single-file ZIP & directory bundles; lossless Protocol Buffers v2 TLV wire & unknown-field preservation; Snappy (`0x00`) framing |
| **Encrypted `.pages`** (`.iwpv2`) | Yes | Yes | Yes | PBKDF2-HMAC-SHA1, AES-128-CBC, constant-time HMAC-SHA1 verification, selective decryption |
| **Legacy '09** (`.pages` XML/gzip) | Yes | Yes | Yes | `index.xml.gz` SWAR LZ77 gzip & `XmlArena` parser/writer + bidirectional IWA migration (`migrate-09` / `export-09`) |
| **PDF 1.7** (`.pdf`) | — | Yes | Yes | Byte-reproducible ISO 32000-1 export with `/FontFile2` TrueType subsetting, `/ToUnicode` CMap, links, outlines & `Pdf17Inspector` |
| **PNG / RGBA8 / SVG / `PGXW`** | PNG/JPEG/TIFF/GIF/BMP + HEIC preview / PDF raster+vector | Yes | Yes | `64x64` dirty-tile 4x4 POPCNT subpixel rasterizer, `render-diff` pixel/SSIM gate, `0-LSB` Native==WASM RGBA8, `PGXW` stream; HEVC/AV1 streams without OS codecs emit structured `MediaContainerDiagnostic` & `PagesWriteLoss` |
| **OOXML `.docx` & OMML** | Yes | Yes | — | Bidirectional WordprocessingML + OMML equations, tables (`gridSpan`/`vMerge`), styles, hyperlinks, footnotes |
| **HTML5 / MathML 3 & EPUB 3.3** | Yes | Yes | — | Standalone HTML5 + MathML 3 / SVG charts; W3C EPUB 3.3 OCF archive with uncompressed `mimetype` verification |
| **Markdown / JSON / Corpus Search** | — | Yes | — | Structured Markdown, metadata JSON, `Bloom256` + Block-Max WAND BM25 cost-based corpus search (`explain-query`) |

## Quick start

Requirements: Rust `1.88` or newer for native builds, and Node.js `24` or newer for the local WebAssembly studio.

### Rust CLI

```bash
git clone https://github.com/AquilaXk/pgx2.git
cd pgx2
cargo build --release --locked -p pgx2-cli

# Generate a rich synthetic sample, validate, round-trip, render, diff, and export PDF
./target/release/pgx2-cli init-sample -o /tmp/sample.pages
./target/release/pgx2-cli validate /tmp/sample.pages --strict --json
./target/release/pgx2-cli roundtrip /tmp/sample.pages /tmp/roundtrip.pages
./target/release/pgx2-cli render-png /tmp/sample.pages /tmp/a.png --dpi 96
./target/release/pgx2-cli render-png /tmp/roundtrip.pages /tmp/b.png --dpi 96
./target/release/pgx2-cli render-diff /tmp/a.png /tmp/b.png --threshold 2.0 --diff-out /tmp/diff.png
./target/release/pgx2-cli export-pdf /tmp/sample.pages /tmp/sample.pdf --inspect
```

### Rust library

Add `pgx2` to your `Cargo.toml`:

```toml
[dependencies]
pgx2 = "1.0"
```

```rust
use pgx2::prelude::*;

let mut editor = PagesBuilder::a4_korean()
    .heading1("Quarterly Architecture Report")
    .paragraph("Pure-Rust typography with 한글, English, and emoji 😀.")
    .build_editor()?;

let png_pages = editor.render_pages_png(&RenderOptions::default().with_dpi(96))?;
let (pdf_bytes, _, _) = editor.export_pdf_bytes(Some("Quarterly Report"))?;
```

Runnable examples under `crates/pgx2/examples/`:

```bash
cargo run --locked -p pgx2 --example quickstart_build_render
cargo run --locked -p pgx2 --example inspect_and_audit
cargo run --locked -p pgx2 --example table_formulas_and_pdf
cargo run --locked -p pgx2 --example interop_roundtrip
```

### Local browser studio

To launch the local CSP-safe browser studio (COOP/COEP headers, `default-src 'self'`, no external CDNs, no inline scripts):

```bash
npm run dev
```

## API & CLI

[`web/`](web/README.md) wraps `web/dist/pgx2_wasm.wasm` with typed ESM entrypoints, zero-copy RGBA8 frame views over `WebAssembly.Memory`, `PGXW` binary vector streams, `createSample()` synthetic document generation, framework adapters, and a host shell `MessagePort` bridge.

```ts
import {
  loadPgx2Wasm,
  WebGpuPageRenderer,
} from './web/src/index.js';

const mod = await loadPgx2Wasm();
const session = mod.createSample();

try {
  const frame = session.renderPageRgbaZeroCopy(0, 96);
  const renderer = new WebGpuPageRenderer(canvas);
  await renderer.init();
  renderer.present(frame);

  session.replaceUtf16(0, 0, 'Reviewed\n');
  const pdfBytes = session.exportPdf();
  const savedPages = session.exportPages();
} finally {
  session.free();
}
```

Local ESM entrypoints cover `web/src/index.js`, `web/src/renderer.js`, `web/embed/protocol.js`, `web/embed/host-fonts.js`, `web/src/adapters/react.js`, `web/src/adapters/vue.js`, `web/src/adapters/web-component.js`, and `web/dist/pgx2_wasm.wasm`.

<details>
<summary>CLI subcommand reference</summary>

| Command | Purpose |
| :--- | :--- |
| `init-sample [-o <out.pages>]` | Generate a rich multi-feature synthetic `.pages` document (headings, table/formulas, chart, equations, CJK/Latin) |
| `roundtrip <in.pages> <out.pages>` | Open and losslessly re-serialize a `.pages` archive |
| `validate <in.pages> [--strict] [--json]` | Validate container bounds, layout pagination, tables, charts, and equations |
| `inspect <in.pages>` | Inspect archive format, ZIP member count, and `.iwpv2` encryption metadata |
| `render-png <in.pages> <out> [--dpi N --parallel]` | Rasterize page 0 or all pages in parallel to PNG (`--font-dir`, `--font`, `--no-system-fonts`) |
| `render-diff <a.png> <b.png> [--threshold PCT --diff-out OUT]` | Pixel mismatch %, MAE, RMSE, PSNR, 8×8 SSIM JSON report + diff PNG (exits `2` if over threshold) |
| `export-pdf <in.pages> <out.pdf> [--title STR --inspect]` | Export deterministic ISO 32000-1 PDF 1.7 with `/FontFile2` subsetting |
| `diff <a.pages> [b.pages] [--dpi N]` | Compare render vs embedded `preview.jpg` or semantic diff two `.pages` archives |
| `export-docx` / `import-docx` / `export-html` / `import-html` / `export-epub` / `import-epub` | Bidirectional OOXML `.docx`, HTML5/MathML, and EPUB 3.3 converters |
| `encrypt` / `decrypt` / `migrate-09` / `export-09` | `.iwpv2` encryption/decryption and Legacy '09 XML bidirectional migration |
| `explain-query` / `query-corpus` | Cost-based query plan `EXPLAIN` and `Bloom256` + Block-Max WAND corpus search |
| `bench [--json] [--iterations N]` | Subsystem micro-benchmarks or machine-readable JSON benchmark summary |
| `verify-hygiene [dir]` / `audit-host-readiness` / `fuzz-corpus` | Zero-3P/safety/manifest audit, host shell readiness check, and deterministic mutation fuzzer |

</details>

## Benchmarks & Visual Parity

Full per-fixture parity tables, self-roundtrip visual gates, and hot-path benchmark details live in [docs/PIXEL_PARITY_REPORT.md](docs/PIXEL_PARITY_REPORT.md).

- **Cross-Target Determinism (`Native CLI PNG == Browser WASM RGBA8`, `0-LSB`)**: `100.000%` (`0` differing bytes) verified in `npm test` using bundled SIL OFL `assets/fonts/Carlito-Regular.ttf`.
- **Self-Roundtrip Visual & Benchmark Gates (`ci.yml`)**: `init-sample` → `roundtrip` → `render-png` → `render-diff --threshold 2.0` (`0.0000%` mismatch, `SSIM = 1.0000`) + `export-pdf` × 2 `cmp -s` byte reproducibility + platform-aware (`linux` / `macos`) warm-up/median benchmark regression ratchet strictly under `<= 2.0x` (`bench/baseline.json`, `<= 500 us` noise floor for `< 1ms` stages only, zero `ciMax` overrides).
- **Embedded Preview / QuickLook Visual Similarity (`regression.yml`, `0` Automated Live Desktop-App Renders in Cloud CI)**: Enforced with **absolute physical page-size verification (`39/39` within `<= 2.0pt` on PNG + `pdfinfo` MediaBox)**, **zero bilinear resizing** (`<= 2px` pad/crop), **`7/7` (`100.0%`)** PDF multi-page count match + **`30/30`** `Properties.plist` single-image `isMultiPage` checks + **`24/24` uncompared-page integrity checks (`0` blind pages)**, standalone `scripts/compare_real_app_oracle.py` (`--self-test` verified) for desktop-exported PDF comparisons, and monotonic per-doc/per-page ratchets (`docs/visual-baseline.json`, [docs/QUALITY_QUEUE.md](docs/QUALITY_QUEUE.md)):
  - **Linux CI (`ubuntu-latest`, bundled OFL font pack + substitute metrics, `38` fixtures / `44` compared + `24/24` integrity-checked pages)**: **`9.05%` `FG Exact`**, `0.7482` `fgSSIM8` (gate `>= 0.715`), `0.7592` `Ink IoU` (gate `>= 0.725`), `0.9551` `SSIM8` (gate `>= 0.940`), `30.67%` `fg within16` / `94.39%` `within16`, `3.83` `MAE` (per-doc floors: `SSIM8 0.8524`, `fgSSIM8 0.3640`, `InkIoU 0.4524`).
  - **macOS CI (`macos-latest`, OS system fonts, `39` fixtures / `45` compared + `24/24` integrity-checked pages)**: **`10.21%` `FG Exact`**, `0.7929` `fgSSIM8` (gate `>= 0.755`), `0.8012` `Ink IoU` (gate `>= 0.765`), `0.9615` `SSIM8` (gate `>= 0.945`), `35.62%` `fg within16` / `94.77%` `within16`, `3.32` `MAE` (per-doc floors: `SSIM8 0.8842`, `fgSSIM8 0.5703`, `InkIoU 0.6082`; `--srgb-convert`: `SSIM8 0.9616`, `W16 95.39%`, `FG w16 41.12%`; `--srgb-convert --pdf-engine coregraphics`: `SSIM8 0.9465`, `fgSSIM8 0.7378`, `InkIoU 0.7630`; all 6 Tika variants distinct).
- **Corpus, Run-Level AST Audit & Opt-In Desktop Reopen Boundary**: `fixtures/samples/MANIFEST.sha256.tsv` pins `95` files covering **`42` real documents** (`40` single-file `.pages`, `1` `.template`, `1` directory bundle with `44` members; `39` visual parity-eligible `.pages` + `2` encrypted fail-closed + `1` `.template`; `20,769/20,769` audited IWA objects = **`100.00%`** handled) plus `10` synthetic `.pages` fixtures. See [docs/SAMPLES_CATALOG.md](docs/SAMPLES_CATALOG.md) for the categorized catalog and [docs/FEATURE_SAMPLE_MATRIX.md](docs/FEATURE_SAMPLE_MATRIX.md) for per-document telemetry. Portable Linux and macOS CI enforce **run-level structural AST differential auditing** (`pgx2-corpus::StyledRunAst`: run text, font family/size, bold/italic/underline/strikethrough, color, super/subscript, hyperlink URL, footnote markers), strict write→reopen validation for both untouched roundtrips and post-edit saves (`reopen_edit_visual_parity` verifying exact edited AST/text + `SSIM >= 0.9999` preview fidelity, `pgx2-cli validate --strict`, `pgx2-cli diff`, `pgx2-cli render-diff --threshold 0.5`), and macOS QuickLook (`qlmanage -t`) thumbnails. Interactive macOS desktop reference-viewer reopen (`.github/workflows/pages-reopen-macos.yml` / `scripts/verify_pages_reopen_macos.sh`) targets an opt-in `[self-hosted, macOS, pages-app]` runner via manual `workflow_dispatch` only (`0` automated cloud CI runs; validated by `scripts/check_release_workflow.py`) and fails closed when macOS TCC/Automation blocks non-interactive AppleEvents.

<details>
<summary>Sample corpus breakdown (42 real documents + 10 synthetic fixtures)</summary>

| Category | Real Docs | Highlights |
| :--- | ---: | :--- |
| Modern v14.5 Showcase & Advanced Features | 12 | Drop caps, masked/rotated images, multicolumn, TOC, grouped shapes (`3008`), 3-section breaks, 4-level lists & callouts, resume/CV, upstream prose/emoji |
| PageLayout / DTP Mode | 2 | 2-page DTP brochure/newsletter (`15` drawables) & freeform canvas |
| Charts & Live-Formula Tables | 5 | Stacked column, line, area, donut, clustered bar & pie charts; live `SUM`/`AVERAGE`/`IF` invoice & merged tables |
| Equations & Technical Docs | 4 | Two-column academic preprint (`3005` equation + figure + table + footnote), EquationKit stress suite, 9-page Cyrillic spec |
| Multilingual, CJK & RTL BiDi | 3 | Korean, Japanese, Simplified Chinese, Arabic RTL, Hebrew RTL, emoji, and Latin mixed typography |
| Headers/Footers, Comments & Footnotes | 3 | Different first-page + even/odd headers (`{page} of {pages}`), multi-author comments & tracked changes, multi-page footnotes/endnotes |
| Legacy '09 XML Archives | 9 | Classic `'09` XML prose, comments, layout, and 5 header/footer/numbering variants |
| Encrypted `.iwpv2`, `.template` & Package Dir | 4 | Modern `.iwpv2` AES-128-CBC + Legacy `'09` encrypted (fail-closed), `.template`, and 44-member directory bundle |

Full per-fixture index: [docs/SAMPLES_CATALOG.md](docs/SAMPLES_CATALOG.md) · Deterministic coverage telemetry: [docs/FEATURE_SAMPLE_MATRIX.md](docs/FEATURE_SAMPLE_MATRIX.md).

</details>
- **HEIC / ISOBMFF Media Honesty (Zero-3P Trade-Off)**: `pgx2-image` natively parses ISOBMFF containers (`ftyp`, `meta`, `pitm`, `iinf`/`infe`, `iprp`/`ipco` [`ispe`, `irot`, `imir`, `colr`, `pixi`, `auxC`, `hvcC`, `av1C`], `ipma`, `iloc` [file-offset & `idat`], `idat`, `iref` [`thmb`, `cdsc`, `dimg`, `auxl`], `mdat`) under `SecurityBudget` to extract embedded JPEG/PNG previews, EXIF metadata, ICC flags, and accurate `irot`+`imir` dimensions/orientation; patent-encumbered HEVC/H.265 video bitstream decoding is intentionally omitted in clean-room pure Rust and emits structured `MediaContainerDiagnostic` and `PagesWriteLoss` diagnostics rather than silent drops.
- **`2.0.0` Consolidated Public API & SemVer Governance**: `v2.0.0` (ABI `0x0200_0000`) consolidates the documented public API surface from `2,653` items (`102` facade exports) down to **`1,444` curated items** (`-45.6%` reduction: `95` `pgx2` facade root exports / `437` items + `177` `pgx2-contracts` embedder items + `830` items for the `61` facade-re-exported embedder types across the `22`-crate publishable workspace graph, with `Editor` encapsulation, `#[non_exhaustive]` across `66` extensible structs and `22` enums, unified `PdfExportConfig` bold font embedding, and full migration guide in [docs/V2_API_MIGRATION_PLAN.md](docs/V2_API_MIGRATION_PLAN.md) and [CHANGELOG.md](CHANGELOG.md)), enforced by `scripts/run_semver_checks.sh` (`22/22`) and `scripts/public_api_snapshot.py --check`. Tag releases use decoupled fail-closed publishing (`scripts/check_release_workflow.py`) with HTTP 429 retry handling (`scripts/publish_crates.sh`). `security.yml` runs all `6` `cargo-fuzz` libFuzzer targets with expanded minimal real seeds under `fuzz/corpus/<target>/` and bounded RSS (`-rss_limit_mb=2048`, `5s` on push/PR, `60s` on weekly schedule), alongside an unconditional `coverage-floor` CI gate (`>= 60%` lines) and `docs/FEATURE_SAMPLE_MATRIX.md` drift checks.

<details>
<summary>Hot-path benchmark highlights (<code>cargo bench -p pgx2 --bench pgx2_hotpaths --locked</code>)</summary>

| Subsystem Benchmark | Baseline | Optimized | Measured Speedup / Gain |
| :--- | :---: | :---: | :---: |
| Lazy JPEG Header Probe (`18` real JPEGs) | `72,817 us` | `7 us` | **`10,402.4x`** |
| 4x4 POPCNT Subpixel Rasterizer (`512p`) | `645,575.7 us` | `244.6 us` | **`2,639.48x`** |
| Table Merge Bitset Slicer (`512` rows, `48` merges) | `21,444.8 us` | `47.8 us` | **`448.71x`** |
| Calc Engine Dirty-DAG Recalc (`1,026` formulas) | `2,530.1 us` | `14.7 us` | **`172.02x`** |
| Keystroke CoW In-Place Fast-Patch (`180` paras) | `1,076 us` | `61 us` | **`17.64x`** |
| BNC v5 POPCNT Column Projection (`4,096` rows) | `1,855.4 us` | `144.9 us` | **`12.81x`** |
| Wire Bitmask Projection (`366 KB` payload) | `12 us` | `< 1 us` | **`12.00x`** |
| `BitRankUtfIndex` (`304 KB` UTF-8/16) | `282 us` (`7.30 MB`) | `95 us` (`114 KB`) | **`2.97x` speed, `64.0x` less RAM** |
| FFI Generational Handle Arena Lookup | `748 us` | `167 us` | **`4.48x`** |
| Snappy SWAR Decompression (`128 KiB` / `304 KiB`) | — | `24.3 us` / `30 us` | **`~5.4-10.1 GB/s`** |

</details>

## Architecture

`pgx2` separates wire parsing, document editing, typography, layout, rasterization, and host bindings into 27 layered crates with strict acyclic dependencies and compile-time `#![forbid(unsafe_code)]`.

<details>
<summary>Repository layout</summary>

```text
pgx2/
├── assets/
│   ├── pgx2-logo.svg        # Project SVG logo
│   └── fonts/               # Bundled SIL OFL 1.1 Carlito reference fonts (cross-OS deterministic baseline)
├── crates/
│   ├── pgx2-contracts/      # SecurityBudget fail-closed caps, Q26Pt/PgMicroPt geometry, capability manifest
│   ├── pgx2-snappy/         # Snappy framing format (0x00) with SWAR backref copy
│   ├── pgx2-wire/           # Schema-free Protocol Buffers v2 wire preservation & projection
│   ├── pgx2-container/      # Hardened ZIP/bundle reader & writer
│   ├── pgx2-crypto/         # .iwpv2 PBKDF2-HMAC-SHA1, AES-128-CBC, constant-time HMAC-SHA1
│   ├── pgx2-legacy09/       # Legacy '09 XML/gzip document bridge
│   ├── pgx2-model/          # IWA archive document model & lossless slot storage
│   ├── pgx2-edit/           # BitRankUtfIndex, atomic Undo/Redo, tracked changes
│   ├── pgx2-font/           # TTF/TTC/OTF, COLR/CPAL, sbix emoji, fvar/avar/gvar/hvar variable fonts
│   ├── pgx2-shaping/        # GSUB/GPOS/BiDi text shaping
│   ├── pgx2-image/          # PNG, JPEG, TIFF, GIF, BMP decoding & lazy header probing
│   ├── pgx2-drawable/       # 24 geometry shapes & 7 mask presets
│   ├── pgx2-table/          # IEEE 754-2008 BID128 & BNC v5 tables
│   ├── pgx2-calc/           # 340+ formula engine & dirty-DAG recalculation
│   ├── pgx2-chart/          # 14-kind 2D and dual-axis chart rendering
│   ├── pgx2-equation/       # TeX/LaTeX/MathML equation typesetter
│   ├── pgx2-layout/         # Dual-mode word-processing and page-layout pagination
│   ├── pgx2-raster/         # 64x64 tile 4x4 POPCNT subpixel rasterizer (wasm32-safe)
│   ├── pgx2-pdf/            # PDF 1.7 exporter with /FontFile2 subsetting & inline emoji XObjects
│   ├── pgx2-query/          # CostBasedQueryPlanner, Bloom256, Block-Max WAND search
│   ├── pgx2-interop/        # OOXML .docx/OMML, HTML5/MathML, EPUB 3.3 converters
│   ├── pgx2-ffi/            # Zero-unsafe generational u64 handle-table C-ABI (pgx2.h)
│   ├── pgx2-wasm/           # wasm32-unknown-unknown cdylib & PGXW binary command stream
│   ├── pgx2-corpus/         # Verified black-box corpus runner
│   ├── pgx2/                # High-level facade crate & hot-path benchmark suite
│   ├── pgx2-cli/            # init-sample, validate, render-diff, inspect, render, pdf, verify-hygiene, bench CLI
│   └── pgx2-conformance/    # Differential conformance verifier & structured mutation fuzzer
├── bench/                   # Committed release benchmark baseline (`bench/baseline.json`)
├── docs/                    # Architecture spec, pixel parity report, feature matrix, API snapshot, and policy decisions
├── fixtures/samples/        # 95 SHA-256 verified manifest entries (42 real docs [40 .pages + 1 .template + 1 dir bundle/44 members] + 10 synthetic .pages)
├── fuzz/                    # Excluded `cargo-fuzz` crate with 6 libFuzzer targets (root Cargo.lock remains 0 external crates)
├── specs/                   # Pure-Rust wire & architecture specifications (01..14)
├── scripts/                 # build_all.sh, visual_diff_corpus.sh, visual_parity_apple_pages.py
├── web/                     # Local WASM studio, embed RPC, adapters, and PROVENANCE.json
└── .github/workflows/       # SHA-pinned CI, Security (Trivy + Semgrep), Regression, and Release
```

</details>

## Development

Run the full build, hygiene audit, visual parity gate, WASM build, and local studio verification end-to-end:

```bash
./scripts/build_all.sh
```

Or run individual checks:

```bash
# Formatting, strict Clippy, strict Rustdoc, all-target tests, and doctests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --all-targets --locked
cargo test --workspace --doc --locked

# Repository hygiene audit, host readiness audit, and self-roundtrip visual diff suite
cargo build --release --locked -p pgx2-cli
./target/release/pgx2-cli verify-hygiene .
./target/release/pgx2-cli audit-host-readiness
./scripts/visual_diff_corpus.sh

# Browser WASM build, provenance check, E2E + 0-LSB parity, and studio self-check
npm run build
npm run verify:provenance
npm test
node web/dev-server.mjs --check
```

## Documentation

- [docs/ARCHITECTURE_SPEC.md](docs/ARCHITECTURE_SPEC.md): engineering invariants and index of all 14 subsystem specifications in `specs/`.
- [docs/SAMPLES_CATALOG.md](docs/SAMPLES_CATALOG.md): categorized catalog of all 42 real documents (`39` visual + `2` encrypted + `1` `.template` + directory bundle) and 10 synthetic fixtures with CLI inspection commands.
- [docs/FEATURE_SAMPLE_MATRIX.md](docs/FEATURE_SAMPLE_MATRIX.md): per-document feature coverage and IWA object coverage telemetry across all 42 real corpus documents (`99.96%` across `20,769` audited objects).
- [docs/PIXEL_PARITY_REPORT.md](docs/PIXEL_PARITY_REPORT.md): dual-platform (Linux CI & macOS) visual parity metrics, `0-LSB` Native==WASM verification, bundled Carlito font baseline, and hot-path benchmarks.
- [docs/QUALITY_QUEUE.md](docs/QUALITY_QUEUE.md): tracked worst-case visual parity queue, root causes, and monotonic ratchet policy.
- [docs/policy-decisions.md](docs/policy-decisions.md): Zero-3P, memory-safety, bundled OFL font, and SHA-pinned supply-chain policies.
- [web/README.md](web/README.md): local WebAssembly studio, host shell `MessagePort` RPC, `host-fonts-v1`, and provenance verification.
- [PROVENANCE.md](PROVENANCE.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [CHANGELOG.md](CHANGELOG.md) · [SECURITY.md](SECURITY.md) · [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Feedback

Found a bug or rendering mismatch? [Open an issue](https://github.com/AquilaXk/pgx2/issues/new/choose). Questions, ideas, and integration notes go to [Discussions](https://github.com/AquilaXk/pgx2/discussions). If `pgx2` saves you time, a star helps others find it.

## Sponsor

`pgx2` is free and open source. Sponsorship supports ongoing engine development and CI maintenance: [github.com/sponsors/AquilaXk](https://github.com/sponsors/AquilaXk).

### Supporters

Your name here — [become a sponsor](https://github.com/AquilaXk).

## Security

Report a vulnerability privately as described in [SECURITY.md](SECURITY.md). Do not open a public issue.

## License

`pgx2` is distributed under the [MIT License](LICENSE).

- [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md): bundled SIL OFL 1.1 Carlito font notice, conformance fixture provenance, and runtime font discovery notes.
- [fixtures/samples/MANIFEST.sha256.tsv](fixtures/samples/MANIFEST.sha256.tsv): SHA-256 verification manifest for all corpus fixtures.
