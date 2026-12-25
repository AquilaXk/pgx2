# Changelog

All notable changes to `pgx2` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Security
- Enforced strict `isUsableParentOrigin` parent-origin validation on `web/studio.js` `pgx2-connect` handshakes (removed opaque-origin bypass).
- Added Trivy filesystem vulnerability/secret/misconfig scanning and pinned Semgrep SARIF SAST workflow (`.github/workflows/security.yml`, `trivy.yaml`, `.semgrepignore`).
- Made `scripts/visual_parity_apple_pages.py` fail-closed when any discovered fixture reports `NO_REFERENCE_ORACLE`.

### Changed
- **Visual Parity & Zero-Resize Ratchet**: Removed bilinear resizing from `scripts/visual_parity_apple_pages.py` (exact fixed-DPI rendering with `<= 2px` pad/crop tolerance only), enforced `100%` multi-page oracle page-count matching, committed `docs/visual-baseline.json` per-doc/per-page regression ratchets, and calibrated IWA `TSWP.LineSpacingArchive` (field 13), `TSWP.RuleOffsetArchive` (field 17), `TSWP.ShapeStylePropertiesArchive` vertical alignment (field 2), Legacy `'09` character font styles, inline run wrapping, and CoreText font metrics.
- **Structural AST Differential Audit**: Upgraded `pgx2-corpus` differential verification beyond 90% token-bag checks to ordered structural AST snapshots covering paragraph sequences, heading levels, inline formatting counts, table dimensions and cell text, list items, headers/footers, footnotes, comments, and hyperlinks.
- **Fail-Closed Reopen Verification & Honest Media Diagnostics**: Made `scripts/verify_pages_reopen_macos.sh` fail closed (non-zero exit when interactive macOS `Pages.app` Automation is unavailable, with explicit `--diagnostic-only` mode for non-CI diagnostics) and wired portable IWA/QuickLook/structural reopen checks into `.github/workflows/regression.yml`. Documented pure-Rust ISOBMFF/HEIF preview extraction versus full HEVC decode under the Zero-3P invariant.
- **Tighter Benchmark Ratchet & Seeded Fuzzing**: Added warm-up and median-of-N timing to `pgx2-cli bench --json`, tightened `scripts/check_bench_regression.py` regression threshold to `<= 2.0x`, added minimized real seed corpora in `fuzz/corpus/<target>/`, and enabled scheduled 60-second extended libFuzzer runs in `.github/workflows/security.yml`.
- **SemVer 1.0.0 Pre-Publish Governance**: `pgx2` crates are currently **unpublished on crates.io (HTTP 404)**; `scripts/run_semver_checks.sh` checks all 22 publishable library crates against the pinned pre-publish git baseline `8e058fc194b7ba99a7a4585d8fe5b576de860e9d` (`8e058fc`, `docs/api/semver-baseline.txt`) and fails closed if `docs/api/semver-baseline.txt` advances without a matching SHA record in `CHANGELOG.md`.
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
