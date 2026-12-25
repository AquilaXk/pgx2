# Policy Decisions (`pgx2`)

This document records durable engineering, licensing, security, and CI policies governing the `pgx2` repository.

## 1. Zero Third-Party Dependencies (`Zero-3P`)
- **Decision**: All 27 crates in `Cargo.toml` and `Cargo.lock` depend exclusively on Rust `std` (`0` external crates). `web/` (`pgx2-web`) has `0` third-party JavaScript runtime dependencies and is kept private (`"private": true`, no npm registry publishing).
- **Enforcement**: `ci.yml` (`audit-and-lint`) and `pgx2-cli verify-hygiene .` fail closed if any external `source =` or `checksum =` entry appears in `Cargo.lock`.

## 2. Memory Safety (`#![forbid(unsafe_code)]`)
- **Decision**: Zero `unsafe` blocks, `unsafe fn`, `unsafe impl`, or `unsafe trait` anywhere in the workspace. Every pure-Rust crate declares `#![forbid(unsafe_code)]`; `pgx2-wasm` uses safe `Mutex<BTreeMap<usize, Vec<u8>>>` staging under `#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]`.
- **Error Handling**: Zero production `.unwrap()`, `.expect()`, `todo!()`, or `unimplemented!()`. All public error enums are `#[non_exhaustive]` and implement `std::error::Error`.

## 3. Schema-Free Wire Preservation
- **Decision**: Never vendor `.proto` dumps or generate protobuf bindings. Unknown IWA archive fields and untouched components are preserved verbatim during round-trip saves.

## 4. Bundled OFL Reference Fonts & Cross-Platform Determinism
- **Decision**: Bundle SIL OFL 1.1 `Carlito-{Regular,Bold,Italic,BoldItalic}.ttf` in `assets/fonts/` with full license attribution in `THIRD_PARTY_NOTICES.md` and `assets/fonts/OFL-Carlito.txt`.
- **Precedence**: `PGX2_FONT_DIR` (if explicitly set) → OS system fonts (macOS/Linux/Windows) → bundled `assets/fonts/` fallback. WASM/CLI `0-LSB` parity tests prefer bundled `Carlito-Regular.ttf` so CI renders identically across Linux, macOS, and Windows.

## 5. Supply-Chain & CI Hardening
- **Decision**: Pin every GitHub Actions `uses:` reference across all workflows to an immutable 40-character commit SHA. Pass all workflow expressions into `run:` blocks exclusively through `env:` variables.
- **Provenance Verification Order**: Verify committed `web/PROVENANCE.json` against committed `web/dist/pgx2_wasm.wasm` BEFORE rebuilding fresh WASM on CI runners so cross-OS compiler differences never mask provenance checks.
- **MSRV**: Rust `1.88` verified in `ci.yml` (`msrv-check`). Node.js `>= 24.0.0` for the local `web/` studio and WASM E2E suite.
