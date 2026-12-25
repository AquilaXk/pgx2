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
- **Coverage & Benchmark Regression Gates**: `ci.yml` enforces an unconditional `coverage-floor` job (`>= 60%` workspace line coverage without requiring `SONAR_TOKEN`) and checks `pgx2-cli bench --json` against `bench/baseline.json` via `scripts/check_bench_regression.py`.
- **Excluded Fuzzing Package**: `fuzz/` is excluded from the root Cargo workspace (`exclude = ["fuzz"]`) so root `Cargo.lock` and all 27 crates keep `0` external crates while `security.yml` builds and smoke-runs all 6 `cargo-fuzz` libFuzzer targets.

## 6. Encapsulated Security Budgets, Public API Surface, and Media Diagnostics
- **`SecurityBudget` Encapsulation**: All 28 caps on `SecurityBudget` are private fields with `pub const fn` accessors and invariant-preserving `try_with_*` / `with_*` builders (`PGX2-B027` fail-closed on invalid bounds).
- **1.0 Public API Surface & SemVer**: Internal submodules across the 22 publishable crates are private (`mod`), low-level cross-crate plumbing is `#[doc(hidden)]`, and the frozen public API snapshot (`docs/api/public-api.snapshot.txt`) covers `2,610` items (`98` facade root exports on `pgx2`). Pre-publish SemVer checks run against `docs/api/semver-baseline.txt`.
- **HEIC / PDF Media Honesty**: Embedded HEIC/ISOBMFF preview thumbnails and PDF raster/vector streams are extracted in pure Rust without native OS codecs; streams requiring proprietary/OS codecs (such as HEVC/AV1 or JPX/JBIG2) never silently drop and emit structured `MediaContainerDiagnostic` and `PagesWriteLoss` diagnostics.
- **Corpus Accounting & Reopen Verification**: `fixtures/samples/MANIFEST.sha256.tsv` classifies every entry by `kind` (`real-doc`, `real-template`, `real-bundle-member`, `synthetic-doc`). Portable CI verifies write→reopen IWA/Snappy/wire/semantic integrity via `verify_iwa_structural_roundtrip` and `>= 90%` differential token preservation across all 21 unencrypted real documents; interactive desktop reference-viewer reopen verification is provided in `scripts/verify_pages_reopen_macos.sh`.

## 7. Independent Implementation & Reference Study Policy
- **Decision**: Studying public specifications alongside external reference source code, logic, algorithms, and format edge cases is permitted to design independent from-scratch Rust implementations. Copying, direct translation, or mechanical porting of external source code or binary-dumped `.proto` schemas remains strictly prohibited.
- **Rationale**: Enables accurate tracking of real-world IWA/format edge cases while keeping `pgx2` 100% original, zero-dependency, and schema-free.
