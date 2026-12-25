<h1 align="center">pgx2</h1>

<p align="center">
  Zero-dependency, pure-Rust clean-room IWA (<code>.pages</code>) document engine with a WebAssembly browser SDK.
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
  <a href="#npm--webassembly-sdk"><b>npm SDK</b></a> ·
  <a href="#architecture"><b>Architecture</b></a> ·
  <a href="#development"><b>Development</b></a> ·
  English | <a href="README.ko.md">한국어</a>
</p>

`pgx2` (`v1.0.0`, ABI `0x0100_0000`) is a **27-crate**, 100% pure-Rust headless IWA (`.pages` / `.template`) document engine paired with a `wasm32-unknown-unknown` browser SDK (`@aquilaxk/pgx2-wasm`). Every crate compiles against Rust `std` alone with zero external dependencies and zero `unsafe` blocks.

## Highlights

- **Zero external dependencies (`Zero-3P`).** `0` third-party crates in `Cargo.toml` and `Cargo.lock` across all 27 workspace crates (MSRV `1.88`) and `0` third-party runtime npm dependencies in `@aquilaxk/pgx2-wasm`.
- **Memory and thread safety.** `0` `unsafe` blocks and `0` `unsafe fn` across all 27 crates (`#![forbid(unsafe_code)]` across 26 pure-Rust crates and safe `Mutex`-staged `wasm_abi.rs` with `#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]`), `0` `Rc`/`RefCell`, `0` production `.unwrap()`/`.expect()`/`todo!()`, and `27/27` `#[non_exhaustive]` `std::error::Error` types.
- **Schema-free wire preservation.** Zero `.proto` codegen. Protocol Buffers v2 wire preservation (`ComponentSlot::Clean`, `ArchiveObject::untouched_frame`, `RawField::original_wire_bytes`) keeps unknown and future IWA archive fields intact on round-trip save.
- **Headless layout, typography, and export.** TrueType/TTC/OpenType font loading (including `fvar`/`avar`/`gvar`/`hvar` variable fonts, `GSUB`/`GPOS`/BiDi shaping, and `COLR`/`CPAL`/`sbix` color emoji), dual-mode word-processing and page-layout pagination, `64x64` tile 4x4 POPCNT subpixel rasterizer, PDF 1.7 with `/FontFile2` subsetting, plus OOXML `.docx`, HTML5/MathML, and EPUB 3.3 interop.
- **WebAssembly SDK and host embed contract.** `@aquilaxk/pgx2-wasm` ships a `wasm32-unknown-unknown` `cdylib` (`33` function exports, `0` imports, `64 MiB` cap) with zero-copy Canvas2D, `WebGpuPageRenderer` (WGSL with Canvas2D fallback), `PGXW` binary command stream, React/Vue 3/Web Component adapters, `19/19` host shell `MessagePort` RPCs, and `host-fonts-v1`.
- **Fails closed on untrusted input.** `SecurityBudget` enforces strict caps on ZIP entry count, compression inflation ratio, Snappy decompressed size, wire nesting depth, image dimensions, and transfer payloads. `.iwpv2` decryption uses PBKDF2-HMAC-SHA1, AES-128-CBC, and constant-time HMAC-SHA1 verification.
- **Verified pixel parity and hot-path speed.** `100.000%` `0-LSB` pixel parity between native CLI PNG and browser WASM RGBA8, `0.7805` mean whole-page SSIM8 across the 20-fixture reference preview corpus, and bit-level speedups up to `10,402x` on lazy JPEG header probing and `2,639x` on 4x4 POPCNT subpixel rasterization.

## Quick start

Requirements: Rust `1.88` or newer for native builds, and Node.js `24` or newer for the WebAssembly package and browser studio.

### Rust CLI

```bash
git clone https://github.com/AquilaXk/pgx2.git
cd pgx2
cargo build --release --locked -p pgx2-cli

# Inspect, render, export PDF, diff against embedded reference preview, decrypt, and explain queries
./target/release/pgx2-cli inspect fixtures/samples/formatting.pages
./target/release/pgx2-cli render fixtures/samples/formatting.pages /tmp/formatting_p1.png --dpi 96
./target/release/pgx2-cli pdf fixtures/samples/emoji.pages /tmp/emoji.pdf
./target/release/pgx2-cli diff fixtures/samples/sample-content.pages --dpi 96
./target/release/pgx2-cli decrypt fixtures/samples/native_pages/native_encrypted_pwd.pages /tmp/dec.pages pgx2-fixture-pass
./target/release/pgx2-cli explain-query fixtures/samples "footnote heading" --goal balanced
```

### Rust library

```rust
use pgx2::prelude::*;
use pgx2::{PagesBuilder, RenderOptions};

let mut editor = PagesBuilder::a4_korean()
    .heading1("Quarterly Architecture Report")
    .paragraph("Clean-room Rust typography with 한글, English, and emoji 😀.")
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

## npm & WebAssembly SDK

[`@aquilaxk/pgx2-wasm`](web/README.md) wraps `web/dist/pgx2_wasm.wasm` with typed ESM entrypoints, zero-copy RGBA8 frame views over `WebAssembly.Memory`, `PGXW` binary vector streams, framework adapters, and a host shell `MessagePort` bridge.

```ts
import {
  loadPgx2Wasm,
  WebGpuPageRenderer,
  Pgx2EmbedBridge,
} from '@aquilaxk/pgx2-wasm';

const mod = await loadPgx2Wasm();
const session = mod.createSession();

try {
  const { pageCount } = session.openBytes(pagesBytes);
  if (pageCount > 0) {
    const frame = session.renderPageRgbaZeroCopy(0, 96);
    const renderer = new WebGpuPageRenderer(canvas);
    await renderer.init();
    renderer.present(frame);
  }

  session.replaceUtf16(0, 0, 'Reviewed\n');
  const pdfBytes = session.exportPdf();
  const savedPages = session.exportPages();
} finally {
  session.free();
}
```

Subpath exports cover `@aquilaxk/pgx2-wasm/renderer`, `@aquilaxk/pgx2-wasm/embed/protocol`, `@aquilaxk/pgx2-wasm/embed/host-fonts`, `@aquilaxk/pgx2-wasm/adapters/react`, `@aquilaxk/pgx2-wasm/adapters/vue`, `@aquilaxk/pgx2-wasm/adapters/web-component`, and `@aquilaxk/pgx2-wasm/wasm`. See [web/README.md](web/README.md) for host embed RPC, `host-fonts-v1`, and provenance verification details.

## Architecture

`pgx2` separates wire parsing, document editing, typography, layout, rasterization, and host bindings into 27 layered crates with strict acyclic dependencies and compile-time `#![forbid(unsafe_code)]`.

<details>
<summary>Repository layout</summary>

```text
pgx2/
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
│   ├── pgx2-cli/            # Inspect, render, pdf, diff, decrypt, verify-cleanroom, bench CLI
│   └── pgx2-conformance/    # Differential conformance verifier & structured mutation fuzzer
├── web/                     # @aquilaxk/pgx2-wasm npm package, embed RPC, adapters, CSP-safe studio
├── fixtures/samples/        # 66 SHA-256 verified black-box .pages fixtures & manifest
├── specs/                   # Clean-room wire & architecture specifications
├── scripts/                 # Visual parity & regression harnesses
└── .github/workflows/       # CI, Security (Trivy + Semgrep), Regression, and Release (npm OIDC)
```

</details>

### Verified 27-crate metrics

| Metric | Live Verified Value |
| :--- | :--- |
| Workspace Crates | `27` (`0` external crates in `Cargo.lock`, max `src/` file `<2,000` LOC, `0` `>2,000` LOC monoliths) |
| Safety & API Hygiene | `0` `unsafe` blocks/fns, `0` prod `.unwrap()`/`.expect()`/`todo!()`, `0` `pub fn -> Result<_, String>`, `27/27` (`100%`) `#[non_exhaustive]` `std::error::Error` types, strict `RUSTDOCFLAGS="-D warnings"` passing |
| Automated Test Suite | `600` Rust tests (`599` unit/integration/conformance/property/fuzz + `1` doctest, `0` failed, `0` ignored) + `5` Node/WASM E2E tests (`0` failed, `0` skipped, including `100.000%` `0-LSB` native CLI PNG == browser WASM RGBA8 parity) |
| Browser WASM & npm Package | `@aquilaxk/pgx2-wasm@1.0.0` (`web/dist/pgx2_wasm.wasm`, `33` function exports, `0` imports, `0` host paths, `64 MiB` cap, `19/19` host shell RPCs + `host-fonts-v1`, WebGPU + zero-copy Canvas2D renderer, React/Vue/WebComponent adapters, `PROVENANCE.json` 24/24 SHA-256 verified, `dev-server.mjs --check` PASS) |
| Verified Real `.pages` Corpus | `66` SHA-256 verified manifest entries (`23` top-level `.pages` fixtures + `43` sibling files inside `native_dir_bundle.pages/`) |
| Clean-Room, Security & Rustdoc Gates | `pgx2-cli verify-cleanroom .` (`CLEANROOM_OK`), `pgx2-cli audit-host-readiness` (`HOST_INTEGRATION_AUDIT_OK`), `cargo clippy --workspace --all-targets --locked -- -D warnings` (PASS), `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked` (PASS), Trivy + Semgrep + SonarCloud CI |
| Fuzz & Property Testing | Zero-3P deterministic delta-debugging shrinker + `512`-iteration structured mutation fuzzer (`crates/pgx2/tests/proptest_and_fuzz.rs`): `0` panics |

<details>
<summary>Visual parity vs reference viewer &amp; hot-path benchmarks</summary>

Every comparison triptych (`[Reference Viewer | pgx2-raster Live | 4x Diff]`) is rendered live by `pgx2-raster` using locally installed TrueType/TTC/OpenType fonts and compared against embedded `preview.jpg`, `QuickLook/Preview.pdf`, or `qlmanage` renders in `.github/workflows/regression.yml` (enforced gates: `--min-ssim 0.775 --min-fg-ssim 0.260 --min-ink-iou 0.375 --min-w16 86.8 --min-fg-w16 12.8`):

| Corpus Fixture Category | Reference Oracle | SSIM8 (Whole) | fgSSIM8 (Ink) | within16 | fg within16 | MAE (RGB) | Ink IoU |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `preview.jpg` | `0.9975` | `0.5304` | `99.78%` | `23.68%` | `0.27` | `0.6160` |
| Permissive Upstream Sample A | `preview.jpg` | `0.9922` | `0.4468` | `99.37%` | `8.54%` | `0.62` | `0.4593` |
| `emoji.pages` | `preview.jpg` | `0.9865` | `0.1493` | `99.20%` | `8.54%` | `1.01` | `0.2733` |
| `native_pages/native_korean_typography.pages` | `preview.jpg` | `0.9789` | `0.6585` | `97.84%` | `18.74%` | `1.69` | `0.6145` |
| `native_pages/native_page_layout.pages` | `preview.jpg` | `0.9749` | `0.4469` | `98.21%` | `13.47%` | `2.29` | `0.5411` |
| Permissive Upstream Layout Fixture | `QuickLook/Preview.pdf` | `0.9442` | `0.5380` | `93.89%` | `23.55%` | `3.30` | `0.7986` |
| `native_pages/native_wp_korean_table_image.pages` | `preview.jpg` | `0.9032` | `0.5444` | `90.71%` | `30.29%` | `6.38` | `0.7038` |
| `native_pages/native_dir_bundle.pages/` | `preview.jpg` | `0.9032` | `0.5444` | `90.71%` | `30.29%` | `6.38` | `0.7038` |
| `native_pages/native_wp_legacy09.pages` | `qlmanage` | `0.9028` | `0.5199` | `94.08%` | `54.85%` | `5.91` | `0.7188` |
| `formatting.pages` | `preview.jpg` | `0.8204` | `0.0997` | `90.41%` | `5.60%` | `11.54` | `0.2109` |
| `kitchen-sink.pages` | `preview.jpg` | `0.7508` | `0.1220` | `86.70%` | `5.57%` | `15.67` | `0.2339` |
| **Full 20-fixture parity mean** | mixed | **`0.7805`** | **`0.2677`** | **`87.23%`** | **`13.25%`** | **`13.38`** | **`0.3854`** |

Pure-Rust zero-dependency benchmark harness (`cargo bench -p pgx2 --bench pgx2_hotpaths --locked` and `pgx2-cli bench`):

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

</details>

## Development

```bash
# Formatting, strict Clippy, strict Rustdoc, tests, and hot-path benchmarks
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --locked
cargo bench -p pgx2 --bench pgx2_hotpaths --locked

# Clean-room structural audit and host readiness audit
./target/release/pgx2-cli verify-cleanroom .
./target/release/pgx2-cli audit-host-readiness

# Browser WASM build, provenance check, E2E + 0-LSB parity, studio self-check, and tarball check
npm run build
npm run verify:provenance
npm test
node web/dev-server.mjs --check
npm run pack:check
```

- **Clean-room and provenance gates.** `pgx2-cli verify-cleanroom .` audits all workspace files for zero `.proto` files, zero `unsafe` blocks, zero external crates, and SHA-256 fixture integrity. `npm run verify:provenance` verifies `web/PROVENANCE.json` fail-closed with zero host paths. See [PROVENANCE.md](PROVENANCE.md) and [CONTRIBUTING.md](CONTRIBUTING.md).
- **Static analysis and security scanning.** Continuous CI runs SonarCloud (`sonar-project.properties` with LCOV coverage), Trivy filesystem vulnerability/secret/misconfiguration scans (`trivy.yaml`), and Semgrep SAST (`p/rust`, `p/javascript`, `p/typescript`, `p/security-audit`, `p/secrets`) in `.github/workflows/security.yml`.
- **Releases and npm Trusted Publishing.** Tagging `v*` triggers `.github/workflows/release.yml`, producing native binaries, WASM bundles, CycloneDX 1.5 SBOM, `SHA256SUMS.txt`, GitHub Release assets, and publishing `@aquilaxk/pgx2-wasm` to npm via OIDC Trusted Publishing with Sigstore provenance. See [CHANGELOG.md](CHANGELOG.md).

## Feedback

Found a bug or rendering mismatch? [Open an issue](https://github.com/AquilaXk/pgx2/issues/new). Questions, ideas, and integration notes go to [Discussions](https://github.com/AquilaXk/pgx2/discussions). If `pgx2` saves you time, a star helps others find it.

## Sponsor

`pgx2` is free and open source. Sponsorship supports ongoing clean-room engine work and CI maintenance: [github.com/sponsors/AquilaXk](https://github.com/sponsors/AquilaXk).

### Supporters

Your name here — [become a sponsor](https://github.com/sponsors/AquilaXk).

## Security

Report a vulnerability privately as described in [SECURITY.md](SECURITY.md). Do not open a public issue.

## License

`pgx2` is distributed under the [MIT License](LICENSE).

- [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md): black-box conformance fixture provenance, upstream license terms, and runtime font discovery notes.
- [fixtures/samples/MANIFEST.sha256.tsv](fixtures/samples/MANIFEST.sha256.tsv): SHA-256 verification manifest for all corpus fixtures.
