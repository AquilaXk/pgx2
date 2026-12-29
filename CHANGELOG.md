# Changelog

All notable changes to `pgx2` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Expanded the real fixture corpus from 30 to **42 real documents** (`39` visual parity-eligible `.pages`, `2` encrypted fail-closed, `1` `.template`, `95` SHA-256 manifest entries) by adding 12 clean-room v14.5 showcase fixtures (`native_academic_paper_showcase`, `native_chart_suite_multitype`, `native_dtp_brochure_pagelayout`, `native_grouped_shapes_arrows_shadows`, `native_invoice_live_formulas_table`, `native_mixed_portrait_landscape_sections`, `native_modern_comments_tracked_changes`, `native_modern_footnotes_endnotes`, `native_modern_headers_footers_pagenum`, `native_multilingual_cjk_rtl_bidi`, `native_nested_lists_links_callouts`, `native_resume_cv_layout`) and restored **`100.00%` IWA object coverage (`20,769 / 20,769`)** by registering and decoding `2043` (`TSWP.PageNumberAttachmentArchive`), `6198` (`TST.TableEditorSelectionArchive`), and `10166` (`TP.ViewStateSelectionArchive`).

### Changed
- Completed R14–R15 showcase engine parity lifts across native `TP.SectionArchive` (`10011`) first/even/odd `10143` header/footer masters & page-number smartfields, `TSD.ShapeStylePropertiesArchive` opacity inheritance & rotated badge de-duplication, inline `3008` `TSD.GroupArchive` X/Y placement & centered captions, `TST` v5 currency (`type 10`) / percent (`format_key` / `f22` / `CalcValue::Empty`) formatting & floating table wrap obstacles, `ColumnStyle` `f11.f9` padding, 4-level custom bullet / tiered decimal / Roman / Alpha lists, right-aligned dot-leader tabs (`TabsArchive f25`), `AllCaps`/`SmallCaps` (`f13`), inline Arabic/Hebrew RTL BiDi shaping, and legacy `'09` vs modern IWA header-margin calibration:
  - Raised expanded **39-fixture macOS** parity from `0.9114 ->` **`SSIM8 0.9357`** (`uniq 0.9352`, `fgSSIM8 0.6881`, `InkIoU 0.7242`, `Whole w16 94.10%`, `FG w16 33.26%`, `MAE 4.68`, floors `0.7049 / 0.0761 / 0.1752`; `--srgb-convert`: `SSIM8 0.9356`, `W16 94.67%`, `FG w16 37.93%`; `--srgb-convert --pdf-engine coregraphics`: `SSIM8 0.9205`, `fgSSIM8 0.6326`, `InkIoU 0.6859`).
  - Raised expanded **38-fixture Linux bundled-OFL** parity from `0.9158 ->` **`SSIM8 0.9318`** (`uniq 0.9317`, `fgSSIM8 0.6559`, `InkIoU 0.6916`, `Whole w16 93.78%`, `FG w16 28.91%`, `MAE 5.02`, floors `0.7031 / 0.0866 / 0.1675`).
  - Lifted all 12 new v14.5 showcase fixtures on macOS (`native_modern_comments_tracked_changes` `0.8079 -> 0.9540`, `native_mixed_portrait_landscape_sections` `0.8850 -> 0.9404`, `native_grouped_shapes_arrows_shadows` `0.7898 -> 0.9073`, `native_modern_headers_footers_pagenum` `0.8113 -> 0.9000`, `native_nested_lists_links_callouts` `0.7642 -> 0.8957`, `native_invoice_live_formulas_table` `0.8866`, `native_chart_suite_multitype` `0.8555 -> 0.8748`, `native_dtp_brochure_pagelayout` `0.6838 -> 0.8746`, `native_modern_footnotes_endnotes` `0.7940 -> 0.8656`, `native_resume_cv_layout` `0.7390 -> 0.7754`, `native_multilingual_cjk_rtl_bidi` `0.6979 -> 0.7413`, `native_academic_paper_showcase` `0.6506 -> 0.7049`).
- Completed R11–R13 advanced native rendering parity and ceiling calibration across multi-column balancing, drop-cap optical glyph sizing & style inheritance, native TOC level styles & dot leaders, `TST.StrokeSidecarArchive` table borders, TeX/MathML display & inline equation layout (`U+2009` thin-space slot quantization and `space_after_pt` collapse), `TSCH` wire chart plot/legend geometry, rotated/masked image & `VectorShape` half-stroke contour wrap, and concave mid-contrast optical stem blending.
- Updated `docs/visual-baseline.json` (39 macOS + 38 Linux verified `RC=0`), tuned `.github/workflows/regression.yml` parity floors for the 39/38-fixture corpus, synced `docs/SAMPLES_CATALOG.md`, `README.md`, `docs/PIXEL_PARITY_REPORT.md`, `docs/QUALITY_QUEUE.md`, and `docs/FEATURE_SAMPLE_MATRIX.{md,json}` (`100.00%` IWA coverage across 42 real docs), and rebuilt `web/dist/pgx2_wasm.wasm` with synchronized `web/PROVENANCE.json` (`100.000%` `0-LSB` parity across `9/9` browser tests).

### Security
- Memoized `pgx2-legacy09` cell/paragraph/layout style parent resolution in `O(N)` (`BTreeMap<u32, ...>`), added early `break` after first resolved ref child, threaded caller `SecurityBudget` into `extract_prop_color` / `parse_para_style` / `parse_char_style`, rejected non-finite wrap margins & drawable stroke widths (`is_finite()`), capped unpacked list label types to 32 entries, and replaced unchecked arithmetic in `pgx2-layout` `apply_substitute_advances_and_kerning` with saturating/clamped operations alongside adversarial unit tests.
- Hardened `pgx2-chart` (`TSCH` wire geometry finite guards and `hi = (width - 40).max(lo)` clamp), `pgx2-model` (`TST.StrokeSidecarArchive` `(side_idx, lid)` deduplication, `MAX_SIDECAR_RUNS = 65_536` / `MAX_SIDECAR_CELLS = 262_144` caps, checked `u32::try_from`, and unified native `StrokePatternType = 2` empty stroke encoding/decoding), `pgx2-drawable` (non-finite contour path guards), `pgx2-layout` (`O(log n)` binary-search line-break and character-run lookups), and SHA-1 boundary vector test coverage.

## [1.1.3] - 2026-12-28

### Added
- Permissive static TTF font pack under `assets/fonts/` with family-aware routing and Hangul subset (`NotoSansKR-Subset`) for deterministic headless Linux and WASM rendering.
- GPOS pair kerning, macOS system weight selection, native `TSCH` chart and `TST`/`TSCE` binary table decoders with style overrides, ZIP64/Deflate/plist hardening, equation environments, rich editing operations, and compressed save/interop upgrades.
- Expanded the real fixture corpus from 23 to 30 documents (`27` parity-eligible fixtures) with 7 native v14.5 advanced fixtures (`native_advanced_chart`, `native_advanced_dropcap`, `native_advanced_equation`, `native_advanced_image_mask_rotate`, `native_advanced_merged_table`, `native_advanced_multicolumn`, `native_advanced_toc`), optional `--srgb-convert` and `--pdf-engine coregraphics` visual parity flags, and lifted rendering across charts, drop caps, MathML equations, masked/rotated images, merged tables, multi-column sections, and multi-level TOCs.
- Upgraded `pgx2-wasm` runtime and local WebAssembly studio to 1:1 editing parity with rebuilt `web/dist/pgx2_wasm.wasm` (`5,601,769` bytes) and synchronized `web/PROVENANCE.json` (`100.000%` `0-LSB` Native CLI == Browser WASM parity).
- Explicit fail-closed uncompared-page integrity gate in `scripts/visual_parity_apple_pages.py` verifying every generated page beyond single-page embedded previews for exact page-1 pixel dimension match, archive physical `pt` match (`<= 2.0pt`), non-blank finite ink content, and deterministic SHA-256 pixel digest.
- Standalone `scripts/compare_real_app_oracle.py` (`--self-test` verified) for 1:1 fixed-DPI (`FG Exact` / `fgSSIM8` / `InkIoU` / `SSIM8`) comparisons against desktop-app-exported PDF oracles with physical page-size verification and triptych diffs.

### Fixed
- Prevented read-only `evaluate_all_tables` and `evaluate_all_charts` passes in `pgx2-model` from overwriting formula-free `TST.TableModelArchive` objects via `upsert_table`, preserving original `TST.TableStyleArchive` dark 1pt grid borders and header row alignment, and loaded all table style dependency tags (`[3, 18, 19, 20, 21, 25]`) during lazy IWA table decoding.
- Propagated decoded dark 1pt `TST.TableStyleArchive` grid borders into `RenderedTableCell` classic grid styling in `pgx2-layout`, calibrated IWA inline table wrap-clearance and post-table spacing, and aligned default text-box padding to `4.0pt` — lifting the worst-case `testPages2013.pages` fixture `fgSSIM8` from `0.0783 -> 0.2020` (`+158%`) on macOS and `0.0865 -> 0.2037` (`+135%`) on Linux.
- Implemented UAX #14 LB29 (`IS × AL`) in `pgx2-shaping` so infix numeric/punctuation separators inside NBSP-joined tokens (such as `.pptx`, `.html`, `.eml`) never break mid-token.
- Added bounded dynamic optical cap-height scaling (`optical_scale_x1000`, `1000..=1065`) and `HelveticaNeue-Bold` display baseline calibration (`asc_ratio_x1000 = 1004`) to `SubstituteFontMetrics` in `pgx2-font`, alongside proportional Regular/Bold/Italic/BoldItalic bundled-font aliasing in `FontRegistry::load_font_dir` and Hangul procedural fallback advance calibration (`0.87 * em`) in `pgx2-raster`.
- Fixed 1D horizontal/vertical line shapes (`width <= 1.5pt` or `height <= 1.5pt`) in `pgx2-raster` to stroke open line paths instead of hollow 4px rectangles, lifting `native_page_layout.pages` `fgSSIM8` from `0.4688 -> 0.5386` on macOS and `0.3661 -> 0.4994` on Linux.

### Changed
- Upgraded `pgx2-raster` from 4x4 POPCNT coverage to 256-level analytic area-coverage antialiasing, gamma-correct optical stem blending, low-DPI (`<7.5px`) stem attenuation, border/decoration snapping, and damped integer baseline snapping (`alpha = 0.56`).
- Upgraded `pgx2-pdf` with improved TrueType font subsetting, vector tables, Type 3 shading gradients, and document outlines, plus CoW `FontRegistry` hot-path optimizations.
- Calibrated `LucidaGrande` integer natural line height, tight-header/footer offsets, CJK fallback line-gap caps, Linux OFL substitute metrics, and advanced native feature decoding/layout — recording 27-fixture macOS parity at `SSIM8 0.9428` (`fgSSIM8 0.7137`, `InkIoU 0.7341`, `Whole w16 94.36%`, `FG w16 36.52%`, `27/27` phys size, `17/17` uncompared integrity) and 26-fixture Linux bundled-font parity at `SSIM8 0.9279` (`fgSSIM8 0.6184`, `InkIoU 0.6546`, `Whole w16 93.56%`, `FG w16 28.18%`, `27/27` phys size, `17/17` uncompared integrity), including `native_advanced_merged_table` (`SSIM8 0.9524` / `InkIoU 0.9118`), `native_advanced_equation` (`0.9357` / `0.3904`), `native_advanced_chart` (`0.8988` / `0.4486`), `native_advanced_toc` (`0.8959` / `0.4344`), `native_advanced_dropcap` (`0.8754` / `0.4474`), `native_advanced_multicolumn` (`0.8123` / `0.2678`), and `native_advanced_image_mask_rotate` (`0.7111` / `0.3118`).
- Refreshed `docs/visual-baseline.json`, `docs/FEATURE_SAMPLE_MATRIX.md`, `docs/feature-sample-matrix.json` (`100.00%` IWA coverage across 30 real docs, `28/28` validated), `docs/PIXEL_PARITY_REPORT.md`, and `docs/QUALITY_QUEUE.md` (including the 3-way mixed-oracle physics ceiling and unified sRGB+CoreGraphics audit).
- Updated `.github/workflows/regression.yml` visual parity floors on both Linux CI and macOS CI and documented honest macOS desktop TCC/Automation constraints for non-interactive AppleEvents reopen, `compare_real_app_oracle.py` usage, and the `2.0.0` API surface consolidation roadmap (`2,653` public items across 22 published `1.1.x` crates on crates.io).

### Security
- Hardened untrusted ZIP/Snappy/wire/image/font decoders, enforced `SecurityBudget` bounds across parsers, and tightened WASM host entropy validation.

## [1.1.2] - 2026-12-26

### Fixed
- Split `CROSS_APT` into individual package arguments in `.github/workflows/release.yml` so Linux `aarch64` release builds install both `gcc-aarch64-linux-gnu` and `libc6-dev-arm64-cross`.

## [1.1.1] - 2026-12-26

### Fixed
- Restored SemVer 1.x literal compatibility on `PdfExportConfig` by exposing `export_scene_to_pdf17_with_bold_font` and `Editor::export_pdf_bytes_with_fonts` for separate bold TrueType `/FontFile2` subset injection.
- Updated `scripts/public_api_snapshot.py` to capture `--all-features` and refreshed `docs/api/public-api.snapshot.txt` and `docs/FEATURE_SAMPLE_MATRIX.md`.
- Installed `libc6-dev-arm64-cross` alongside `gcc-aarch64-linux-gnu` in `.github/workflows/release.yml` so Linux `aarch64` release builds locate `crti.o`.

## [1.1.0] - 2026-12-26

### Added
- Optional Cargo features (`crypto`, `legacy09`, `layout`, `query`, `calc`, `chart`, `equation`, `raster`, `pdf`, `interop`) on the root `pgx2` facade crate (all enabled in `default` for backward compatibility), plus `Editor::{from_session_headless, paginate, export_pdf_bytes_with_config}`.
- Atomic `.pages/` package-directory writer (`PagesPackage`/`Editor` `save_package_dir_atomic[_with_budget]`) with symlink/depth/traversal/case-collision validation and read-back rollback.
- Bounded page-1 JPEG preview generation on save (`SavePreviewOptions`, `Editor::{refresh_preview_images, save_pages_bytes_with_preview, save_package_dir_atomic_with_preview}`) writing `preview.jpg` and `QuickLook/Thumbnail.jpg`.
- `TST.CellStylePropertiesArchive` fill, vertical alignment, and four-edge `TSD.StrokeArchive` border decoding and round-trip encoding with bounded parent-style inheritance.
- Explicit `EntropySource`/`OsEntropy` and `*_with_entropy` encryption APIs in `pgx2-crypto`.

### Fixed
- Embedded a dedicated TrueType `/FontFile2` subset for bold CID font resource `F6` in `pgx2-pdf` (`PdfExportConfig::embedded_bold_truetype_font`, with synthetic bold fallback) instead of sharing the regular `F5` stream.
- Emitted standard `.iwpv2` `HMAC-SHA1(password, plaintext[16..])` tags on encrypted writes and failed closed on non-Unix/WASM targets when no strong caller entropy is supplied.
- Fixed Rust 1.93 strict Clippy lints across `pgx2-query`, `pgx2-raster`, `pgx2-cli`, and `pgx2-model`.

### Security
- Enforced `SecurityBudget::validate()?` unconditionally at all 141 public untrusted-input entrypoints across 19 crates plus zero-budget guards in `pgx2-snappy` and `pgx2-wire`, backed by `crates/pgx2-conformance/tests/budget_validation_fail_closed.rs` (`PGX2-B027`).
- Enforced strict `isUsableParentOrigin` parent-origin validation on `web/studio.js` `pgx2-connect` handshakes (removed opaque-origin bypass).
- Added Trivy filesystem vulnerability/secret/misconfig scanning and pinned Semgrep SARIF SAST workflow (`.github/workflows/security.yml`, `trivy.yaml`, `.semgrepignore`).
- Made `scripts/visual_parity_apple_pages.py` fail-closed when any discovered fixture reports `NO_REFERENCE_ORACLE`.

### Changed
- **Worst-Case Visual Parity, Absolute Physical Page-Size Gate & Monotonic Baseline Guard**: Fixed real layout, typography, IWA style decoding (`TSWP.ListStyleArchive` indents, `TST.TableModelArchive` header row styles from `DocumentStylesheet.iwa`), NBSP preservation, emoji line-height expansion, Legacy `'09` `page-start` empty-paragraph preservation, and `Helvetica`/`HelveticaNeue` leading calibration — lifting macOS 20-fixture / 26-page parity to `0.8753` SSIM8 (`+0.0312`), `0.4789` fgSSIM8 (`+0.1293`, `+37%` relative), `0.5792` Ink IoU (`+0.1113`), with `formatting.pages` fgSSIM8 `0.0772 -> 0.6370` and `kitchen-sink.pages` fgSSIM8 `0.1022 -> 0.5100`. Added absolute `<= 2.0pt` physical page-size assertions (PNG fixed-DPI + `export-pdf` `pdfinfo` MediaBox vs independent archive dimensions, stopping DPI normalization hiding), expanded page-count checks (`7/7` PDF multi-page + `11/11` `Properties.plist` `isMultiPage`), monotonic `--write-baseline` guard, dual-platform (`linux` / `macos`) profiles in `docs/visual-baseline.json`, enforced Linux bundled-font visual parity in `.github/workflows/regression.yml`, and committed `docs/QUALITY_QUEUE.md`.
- **Eliminated `bench` `ciMaxMs` Ceiling Loopholes (`<= 2.0x` True Platform Ratchet)**: Removed all inflated `ciMaxMs` overrides from `bench/baseline.json` and `scripts/check_bench_regression.py` (now rejected fail-closed), replacing them with calibrated `linux` and `macos` median baselines enforced strictly under `<= 2.0x` with at most a `500 us` noise floor for `< 1ms` stages only.
- **Deeper CI Reopen Gate & Self-Hosted Desktop `Pages.app` Workflow**: Upgraded `.github/workflows/regression.yml` reopen verification (both macOS and Linux) with `pgx2-cli diff`, `pgx2-cli render-diff --threshold 0.5` visual preview parity, and `reopen_edit_visual_parity` (testing untouched roundtrips AND post-edit saves for exact AST/text and `SSIM >= 0.9999` preview fidelity). Added dedicated manual workflow `.github/workflows/pages-reopen-macos.yml` (`workflow_dispatch`, self-hosted macOS desktop runner) for interactive `/Applications/Pages.app` AppleEvents verification.
- **1.0.0 Public API Freeze Lock & Non-Bypass SemVer Guard**: Formally locked the `1.0.x` API surface (`2,610` items / `98` facade exports, frozen baseline `8e058fc194b7ba99a7a4585d8fe5b576de860e9d` / `8e058fc`). Upgraded `scripts/run_semver_checks.sh` to reject `baseline == HEAD` same-commit bypasses and forbid advancing `docs/api/semver-baseline.txt` while workspace major version is `1` (requiring a `2.0.0` major bump with `### Breaking Changes` in `CHANGELOG.md`).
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
