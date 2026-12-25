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
- **Coverage & Benchmark Regression Gates**: `ci.yml` enforces an unconditional `coverage-floor` job (`>= 60%` workspace line coverage without requiring `SONAR_TOKEN`) and checks warm-up + median-of-N `pgx2-cli bench --json` against `bench/baseline.json` via `scripts/check_bench_regression.py` (`<= 2.0x` max regression factor).
- **Excluded Fuzzing Package & Seeded Corpus**: `fuzz/` is excluded from the root Cargo workspace (`exclude = ["fuzz"]`) so root `Cargo.lock` and all 27 crates keep `0` external crates while `security.yml` replays minimized seed corpora under `fuzz/corpus/<target>/` on push/PR (`-max_total_time=5`) and runs scheduled 60-second extended fuzzing (`-max_total_time=60`).

## 6. Encapsulated Security Budgets, Public API Surface, and Media Diagnostics
- **`SecurityBudget` Encapsulation**: All 28 caps on `SecurityBudget` are private fields with `pub const fn` accessors and invariant-preserving `try_with_*` / `with_*` builders (`PGX2-B027` fail-closed on invalid bounds).
- **1.0 Public API Surface & SemVer Governance**: Internal submodules across the 22 publishable crates are private (`mod`), low-level cross-crate plumbing is `#[doc(hidden)]`, and the frozen public API snapshot (`docs/api/public-api.snapshot.txt`) tracks the exact facade and subcrate surface (`2,610` items / `98` facade root exports on `pgx2`). All 22 publishable crates are currently **pre-publish (unpublished on crates.io, HTTP 404)**; `scripts/run_semver_checks.sh` enforces `cargo-semver-checks` against `docs/api/semver-baseline.txt` (pinned to `8e058fc194b7ba99a7a4585d8fe5b576de860e9d` / `8e058fc`) and fails closed if `semver-baseline.txt` advances without a matching version/breaking-change record in `CHANGELOG.md`. Once published on crates.io, `run_semver_checks.sh` automatically switches to registry comparison via `cargo info --registry crates-io`.
- **HEIC / PDF Media Honesty (Zero-3P Trade-Off)**: Under the Zero-3P pure-Rust invariant, `pgx2-image` parses ISOBMFF/HEIF container boxes (`ftyp`, `meta`, `iinf`, `iloc`, `iprp`) in pure Rust to extract embedded JPEG/PNG preview thumbnails and dimensions when present, and parses PDF streams for raw/Flate/DCT images. Full HEVC/H.265 or AV1 hardware/video-codec decoding (and JPX/JBIG2) is intentionally out of scope for pure Rust without third-party/OS codecs; unextractable HEIC/AVIF/PDF media never silently disappears and always emits structured `MediaContainerDiagnostic` metadata and `PagesWriteLoss` diagnostics plus an honest bounded placeholder.
- **Visual Parity Ratchet & Zero-Resize Policy**: `scripts/visual_parity_apple_pages.py` renders generated PNGs and `QuickLook/Preview.pdf` / embedded preview oracles at identical fixed DPI with **zero bilinear resizing** (tolerating at most `<= 2px` rounding pad/crop), enforces `100%` page-count matching on multi-page oracles, and ratchets every fixture and page against committed `docs/visual-baseline.json` (`-0.015` SSIM / `-0.015` fgSSIM / `-0.020` InkIoU maximum regression).
- **Corpus Accounting & Honest Reopen Verification**: `fixtures/samples/MANIFEST.sha256.tsv` classifies every entry by `kind` (`real-doc`, `real-template`, `real-bundle-member`, `synthetic-doc`). Portable Linux and macOS CI (`regression.yml`) run fail-closed IWA/Snappy/wire/structural AST reopen verification (`verify_iwa_structural_roundtrip`, `verify_structural_ast_roundtrip`, `pgx2-cli validate --strict`, and macOS `qlmanage -t` QuickLook thumbnail probing on round-tripped archives). Interactive macOS desktop reference-viewer reopen verification (`scripts/verify_pages_reopen_macos.sh`) defaults to **fail-closed non-zero exit** when run in headless CI without GUI Automation permission (no silent `SKIP=0`); an explicit `--diagnostic-only` flag is available strictly for local informational diagnostics.

## 7. Independent Implementation & Reference Study Policy
- **Decision**: Studying public specifications alongside external reference source code, logic, algorithms, and format edge cases is permitted to design independent from-scratch Rust implementations. Copying, direct translation, or mechanical porting of external source code or binary-dumped `.proto` schemas remains strictly prohibited.
- **Rationale**: Enables accurate tracking of real-world IWA/format edge cases while keeping `pgx2` 100% original, zero-dependency, and schema-free.
