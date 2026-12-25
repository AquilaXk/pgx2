<p align="center">
  <img src="assets/pgx2-logo.svg" width="80" alt="pgx2">
</p>

<h1 align="center">pgx2</h1>

<p align="center">
  Zero-dependency, pure-Rust IWA (<code>.pages</code>) document engine with a WebAssembly browser SDK.
</p>

<p align="center">
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml"><img alt="Security" src="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/releases"><img alt="Release" src="https://img.shields.io/github/v/release/AquilaXk/pgx2?include_prereleases&style=flat-square"></a>
  <a href="https://www.npmjs.com/package/@aquilaxk/pgx2-wasm"><img alt="npm" src="https://img.shields.io/npm/v/%40aquilaxk%2Fpgx2-wasm?style=flat-square&logo=npm"></a>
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

`pgx2` (`v1.0.0`, ABI `0x0100_0000`) is a **27-crate**, 100% pure-Rust headless IWA (`.pages` / `.template`) document engine paired with a `wasm32-unknown-unknown` browser SDK (`@aquilaxk/pgx2-wasm`). Every crate compiles against Rust `std` alone with zero external dependencies and zero `unsafe` blocks.

## Highlights

- **Zero external dependencies (`Zero-3P`).** `0` third-party crates in `Cargo.toml` and `Cargo.lock` across all 27 workspace crates (MSRV `1.88`) and `0` third-party runtime npm dependencies in `@aquilaxk/pgx2-wasm`.
- **Memory and thread safety.** `0` `unsafe` blocks and `0` `unsafe fn` across all 27 crates (`#![forbid(unsafe_code)]` across 26 pure-Rust crates and safe `Mutex`-staged `wasm_abi.rs` with `#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]`), `0` `Rc`/`RefCell`, `0` production `.unwrap()`/`.expect()`/`todo!()`, and `27/27` `#[non_exhaustive]` `std::error::Error` types.
- **Schema-free wire preservation.** Zero `.proto` codegen. Protocol Buffers v2 wire preservation (`ComponentSlot::Clean`, `ArchiveObject::untouched_frame`, `RawField::original_wire_bytes`) keeps unknown and future IWA archive fields intact on round-trip save.
- **Headless layout, typography, and export.** TrueType/TTC/OpenType font loading (including `fvar`/`avar`/`gvar`/`hvar` variable fonts, `GSUB`/`GPOS`/BiDi shaping, `COLR`/`CPAL`/`sbix` color emoji, and bundled SIL OFL `Carlito` reference fonts), dual-mode word-processing and page-layout pagination, `64x64` tile 4x4 POPCNT subpixel rasterizer, deterministic PDF 1.7 with `/FontFile2` subsetting, plus OOXML `.docx`, HTML5/MathML, and EPUB 3.3 interop.
- **WebAssembly SDK and host embed contract.** `@aquilaxk/pgx2-wasm` ships a `wasm32-unknown-unknown` `cdylib` (`34` function exports including `pgx2_create_sample`, `0` imports, `64 MiB` cap) with zero-copy Canvas2D, `WebGpuPageRenderer` (WGSL with Canvas2D fallback), `PGXW` binary command stream, React/Vue 3/Web Component adapters, `19/19` host shell `MessagePort` RPCs, and `host-fonts-v1`.
- **Fails closed on untrusted input.** `SecurityBudget` enforces strict caps on ZIP entry count, compression inflation ratio, Snappy decompressed size, wire nesting depth, image dimensions, and transfer payloads. `.iwpv2` decryption uses PBKDF2-HMAC-SHA1, AES-128-CBC, and constant-time HMAC-SHA1 verification.
- **Verified pixel parity and hot-path speed.** `100.000%` `0-LSB` pixel parity between native CLI PNG and browser WASM RGBA8, `0.7805` mean whole-page SSIM8 across the 20-fixture reference preview corpus, and bit-level speedups up to `10,402x` on lazy JPEG header probing and `2,639x` on 4x4 POPCNT subpixel rasterization.

## Supported Formats & Outputs

| Format / Output | Read | Write | Render | Notes / Standards |
| :--- | :---: | :---: | :---: | :--- |
| **IWA Archives** (`.pages`, `.template`) | Yes | Yes | Yes | Single-file ZIP & directory bundles; lossless Protocol Buffers v2 TLV wire & unknown-field preservation; Snappy (`0x00`) framing |
| **Encrypted `.pages`** (`.iwpv2`) | Yes | Yes | Yes | PBKDF2-HMAC-SHA1, AES-128-CBC, constant-time HMAC-SHA1 verification, selective decryption |
| **Legacy '09** (`.pages` XML/gzip) | Yes | Yes | Yes | `index.xml.gz` SWAR LZ77 gzip & `XmlArena` parser/writer + bidirectional IWA migration (`migrate-09` / `export-09`) |
| **PDF 1.7** (`.pdf`) | — | Yes | Yes | Byte-reproducible ISO 32000-1 export with `/FontFile2` TrueType subsetting, `/ToUnicode` CMap, links, outlines & `Pdf17Inspector` |
| **PNG / RGBA8 / SVG / `PGXW`** | PNG/JPEG/TIFF/GIF/BMP | Yes | Yes | `64x64` dirty-tile 4x4 POPCNT subpixel rasterizer, `render-diff` pixel/SSIM gate, `0-LSB` Native==WASM RGBA8, `PGXW` GPU/Canvas2D stream |
| **OOXML `.docx` & OMML** | Yes | Yes | — | Bidirectional WordprocessingML + OMML equations, tables (`gridSpan`/`vMerge`), styles, hyperlinks, footnotes |
| **HTML5 / MathML 3 & EPUB 3.3** | Yes | Yes | — | Standalone HTML5 + MathML 3 / SVG charts; W3C EPUB 3.3 OCF archive with uncompressed `mimetype` verification |
| **Markdown / JSON / Corpus Search** | — | Yes | — | Structured Markdown, metadata JSON, `Bloom256` + Block-Max WAND BM25 cost-based corpus search (`explain-query`) |

## Quick start

Requirements: Rust `1.88` or newer for native builds, and Node.js `24` or newer for the WebAssembly package and browser studio.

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

```rust
use pgx2::prelude::*;
use pgx2::{PagesBuilder, RenderOptions};

let mut editor = PagesBuilder::a4_korean()
    .heading1("Quarterly Architecture Report")
    .paragraph("Pure-Rust typography with 한글, English, and emoji 😀.")
    .build_editor()?;

let png_pages = editor.render_pages_png(&RenderOptions::default().with_dpi(96))?;
let (pdf_bytes, _, _) = editor.export_pdf_bytes(Some("Quarterly Report"))?;
```

### npm package & browser studio

```bash
npm install @aquilaxk/pgx2-wasm
```

To launch the local CSP-safe browser studio (COOP/COEP headers, `default-src 'self'`, no external CDNs, no inline scripts):

```bash
npm run dev
```

## API & CLI

[`@aquilaxk/pgx2-wasm`](web/README.md) wraps `web/dist/pgx2_wasm.wasm` with typed ESM entrypoints, zero-copy RGBA8 frame views over `WebAssembly.Memory`, `PGXW` binary vector streams, `createSample()` synthetic document generation, framework adapters, and a host shell `MessagePort` bridge.

```ts
import {
  loadPgx2Wasm,
  WebGpuPageRenderer,
} from '@aquilaxk/pgx2-wasm';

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

Subpath exports cover `@aquilaxk/pgx2-wasm`, `@aquilaxk/pgx2-wasm/renderer`, `@aquilaxk/pgx2-wasm/embed/protocol`, `@aquilaxk/pgx2-wasm/embed/host-fonts`, `@aquilaxk/pgx2-wasm/adapters/react`, `@aquilaxk/pgx2-wasm/adapters/vue`, `@aquilaxk/pgx2-wasm/adapters/web-component`, and `@aquilaxk/pgx2-wasm/wasm`.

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

- **Native CLI PNG == Browser WASM RGBA8 (`0-LSB`)**: `100.000%` (`0` differing bytes) verified in `npm test` using bundled SIL OFL `assets/fonts/Carlito-Regular.ttf`.
- **Self-Roundtrip Visual Gate (`ci.yml`)**: `init-sample` → `roundtrip` → `render-png` → `render-diff --threshold 2.0` (`0.0000%` mismatch, `SSIM = 1.0000`) + `export-pdf` × 2 `cmp -s` byte reproducibility.
- **Reference Viewer Corpus (`regression.yml`)**: `0.7805` mean whole-page SSIM8, `0.2677` mean foreground SSIM8, `87.23%` within-16, and `0.3854` Ink IoU across the 20-fixture reference preview corpus (`sample-content.pages`: `0.9975` SSIM8).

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
├── docs/                    # Architecture spec, pixel parity report, and policy decisions
├── fixtures/samples/        # 76 SHA-256 verified manifest entries (33 .pages docs + 43 bundle members)
├── specs/                   # Pure-Rust wire & architecture specifications (01..14)
├── scripts/                 # build_all.sh, visual_diff_corpus.sh, visual_parity_apple_pages.py
├── web/                     # @aquilaxk/pgx2-wasm npm package, embed RPC, adapters, CSP-safe studio
└── .github/workflows/       # SHA-pinned CI, Security (Trivy + Semgrep), Regression, and Release (npm OIDC)
```

</details>

## Development

Run the full build, hygiene audit, visual parity gate, WASM build, and npm verification end-to-end:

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

# Browser WASM build, provenance check, E2E + 0-LSB parity, studio self-check, and tarball check
npm run build
npm run verify:provenance
npm test
node web/dev-server.mjs --check
npm run pack:check
```

## Documentation

- [docs/ARCHITECTURE_SPEC.md](docs/ARCHITECTURE_SPEC.md): engineering invariants and index of all 14 subsystem specifications in `specs/`.
- [docs/PIXEL_PARITY_REPORT.md](docs/PIXEL_PARITY_REPORT.md): visual parity metrics, `0-LSB` Native==WASM verification, bundled Carlito font baseline, and hot-path benchmarks.
- [docs/policy-decisions.md](docs/policy-decisions.md): Zero-3P, memory-safety, bundled OFL font, and SHA-pinned supply-chain policies.
- [web/README.md](web/README.md): `@aquilaxk/pgx2-wasm` API, host shell `MessagePort` RPC, `host-fonts-v1`, and provenance verification.
- [PROVENANCE.md](PROVENANCE.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [CHANGELOG.md](CHANGELOG.md) · [SECURITY.md](SECURITY.md) · [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Feedback

Found a bug or rendering mismatch? [Open an issue](https://github.com/AquilaXk/pgx2/issues/new/choose). Questions, ideas, and integration notes go to [Discussions](https://github.com/AquilaXk/pgx2/discussions). If `pgx2` saves you time, a star helps others find it.

## Sponsor

`pgx2` is free and open source. Sponsorship supports ongoing engine development and CI maintenance: [github.com/sponsors/AquilaXk](https://github.com/sponsors/AquilaXk).

### Supporters

Your name here — [become a sponsor](https://github.com/sponsors/AquilaXk).

## Security

Report a vulnerability privately as described in [SECURITY.md](SECURITY.md). Do not open a public issue.

## License

`pgx2` is distributed under the [MIT License](LICENSE).

- [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md): bundled SIL OFL 1.1 Carlito font notice, conformance fixture provenance, and runtime font discovery notes.
- [fixtures/samples/MANIFEST.sha256.tsv](fixtures/samples/MANIFEST.sha256.tsv): SHA-256 verification manifest for all corpus fixtures.
