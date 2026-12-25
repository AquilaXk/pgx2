# Changelog

All notable changes to `pgx2` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Security
- Enforced strict `isUsableParentOrigin` parent-origin validation on `web/studio.js` `pgx2-connect` handshakes (removed opaque-origin bypass).
- Added Trivy filesystem vulnerability/secret/misconfig scanning and pinned Semgrep SARIF SAST workflow (`.github/workflows/security.yml`, `trivy.yaml`, `.semgrepignore`).
- Made `scripts/visual_parity_apple_pages.py` fail-closed when any discovered fixture reports `NO_REFERENCE_ORACLE`.

### Changed
- Aligned `web/embed/host-fonts.ts` and `host-fonts.js` to the canonical `host-fonts-v1` wire schema (`{ schemaVersion: 1, reason: 'shell_fonts', requestId, op: 'list' | 'read', list, data }`) while preserving backward compatibility for legacy `faces`/`bytes` responses.
- Expanded `crates/pgx2-ffi` with a global `Send + Sync` arena registry and zero-`unsafe` `pub extern "C" fn` handle-table C-ABI entrypoints synchronized with generated `pgx2.h`.
- Replaced auto-generated boilerplate rustdoc comments across workspace crates with concise technical documentation on key public APIs.
- Added SonarCloud LCOV analysis to CI (`sonar-project.properties`, `.github/workflows/ci.yml`), CycloneDX 1.5 SBOM generation, and GitHub Release packaging in `.github/workflows/release.yml`.
- Removed npm registry publishing (`publish-npm` workflow job, `publishConfig`, `npm pack`/`pack:check`) while keeping the private local WebAssembly studio and embed bridge intact.
- Stabilized workspace `Cargo.toml` crates.io metadata, pinned internal crate versions, marked non-library internal/runtime crates `publish = false`, implemented `std::error::Error::source()` across wrapped error types, and added `#[non_exhaustive]` on extensible public enums and options.
- Standardized repository community and hygiene files (`CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `CHANGELOG.md`, `.editorconfig`, `.gitattributes`, `.github/PULL_REQUEST_TEMPLATE.md`).

## [1.0.0] - 2026-12-25

### Added
- Complete 27-crate zero-dependency pure-Rust IWA (`.pages`) archive engine (`ABI 0x0100_0000`, `#![forbid(unsafe_code)]`, `0` `unsafe` blocks, `0` production `.unwrap()`/`.expect()`/`todo!()`).
- Non-destructive Snappy framing codec with SWAR copy, schema-free Protocol Buffers v2 wire preservation, hardened ZIP/bundle I/O, `.iwpv2` authenticated encryption, and legacy `'09` XML bidirectional migration.
- OpenType/TTC/SFNT font loader (`COLR`/`CPAL`, `sbix`, variable fonts), `GSUB`/`GPOS`/BiDi text shaper, image codecs (PNG/JPEG/TIFF/GIF/BMP), 24 parametric shapes and 7 mask presets, dual-mode WP/PageLayout pagination, linked threads, and TOC fixed-point solver.
- IEEE 754-2008 `BID128` + BNC v5 table engine, `340+` formula calculation DAG, 14-kind vector charts, TeX/LaTeX/MathML 3 equation typesetter, `64x64` tile 4x4 POPCNT subpixel rasterizer, ISO 32000-1 PDF 1.7 exporter, OOXML `.docx`/HTML5/EPUB 3.3 interop, and cost-based `Bloom256` + Block-Max WAND query engine.
- Real `wasm32-unknown-unknown` `cdylib` (`pgx2-wasm`) with 33 exports, zero imports, `100.000%` `0-LSB` Native CLI == Browser WASM pixel parity, zero-copy Canvas2D + WebGPU WGSL renderer, `PGXW` incremental command stream, host office shell MessagePort RPC bridge, React/Vue/WebComponent adapters, and fail-closed `PROVENANCE.json` verification.
