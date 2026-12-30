# `pgx2` v2.0.0 Public API Consolidation & Migration Plan

> **Status: Implemented in `v2.0.0` (Option A)** — Documented public API surface reduced from `2,653` items (`102` facade root exports) to **`1,444` items** (**`-45.6%` reduction**, `95` curated `pgx2` facade root exports / `437` items + `177` `pgx2-contracts` shared embedder items + `830` items across the `61` facade-re-exported embedder types), all `50` `#[doc(hidden)]` re-export shims removed from `crates/pgx2/src/lib.rs`, `Editor` fields encapsulated behind accessors, `#[non_exhaustive]` applied to `66` extensible structs and `22` extensible enums, `PdfExportConfig` bold font unified, and ABI bumped to `0x0200_0000`.

This document records the executed `v2.0.0` public API consolidation for `pgx2` and the `1.x -> 2.0.0` migration guide. The `2.x` series now enforces strict SemVer compatibility against the frozen `2.0.0` baseline (`docs/api/public-api.snapshot.txt`, `docs/api/semver-baseline.txt`, `scripts/run_semver_checks.sh`).

## 1. Current `1.x` Public API Inventory

Verified via `python3 scripts/public_api_snapshot.py --check`:
- **Total tracked public items**: `2,653` across `22` publishable library crates (`5` non-publishable workspace members: `pgx2-cli`, `pgx2-conformance`, `pgx2-corpus`, `pgx2-ffi`, `pgx2-wasm`).
- **Facade (`pgx2`)**: `538` items (`102` root exports: `88` `pub use` + `14` direct items, plus `68` `prelude` re-exports and `382` own items/fields/methods), plus `50` `#[doc(hidden)]` re-export blocks in `crates/pgx2/src/lib.rs`.
- **Internal engine crates (`21` publishable crates)**: `2,115` public items.

| Layer | Crate | Items | `struct` | `enum` | `fn` | `field` | `variant` | `trait`/`type`/`const`/`mod`/`use` |
|---|---|---:|---:|---:|---:|---:|---:|---|
| Facade | `pgx2` | 538 | 21 | 4 | 223 | 101 | 30 | 2t, 1m, 156u |
| L0 Core/Wire | `pgx2-contracts` | 296 | 11 | 3 | 165 | 40 | 41 | 11c, 25u |
| L0 Core/Wire | `pgx2-wire` | 129 | 9 | 3 | 62 | 22 | 23 | 4c, 6u |
| L0 Core/Wire | `pgx2-container` | 82 | 1 | 4 | 38 | 3 | 26 | 6c, 4u |
| L0 Core/Wire | `pgx2-crypto` | 46 | 3 | 1 | 7 | 12 | 11 | 1tr, 1c, 10u |
| L0 Core/Wire | `pgx2-snappy` | 26 | 1 | 1 | 10 | 3 | 7 | 4c |
| L1 Engines | `pgx2-font` | 166 | 4 | 1 | 62 | 33 | 13 | 48c, 5u |
| L1 Engines | `pgx2-chart` | 122 | 3 | 3 | 26 | 55 | 27 | 8u |
| L1 Engines | `pgx2-drawable` | 112 | 5 | 2 | 54 | 20 | 14 | 10c, 7u |
| L1 Engines | `pgx2-shaping` | 108 | 4 | 3 | 20 | 19 | 23 | 32c, 7u |
| L1 Engines | `pgx2-table` | 93 | 4 | 1 | 35 | 33 | 13 | 7u |
| L1 Engines | `pgx2-image` | 90 | 3 | 3 | 22 | 35 | 20 | 7u |
| L1 Engines | `pgx2-calc` | 79 | 3 | 3 | 27 | 13 | 27 | 6u |
| L1 Engines | `pgx2-equation` | 43 | 3 | 2 | 4 | 15 | 15 | 4u |
| L2 Document | `pgx2-model` | 284 | 10 | 8 | 115 | 84 | 44 | 4c, 19u |
| L2 Document | `pgx2-layout` | 104 | 3 | 5 | 19 | 43 | 25 | 9u |
| L2 Document | `pgx2-edit` | 70 | 7 | 1 | 42 | 11 | 6 | 1t, 1c, 1u |
| L2 Document | `pgx2-query` | 68 | 5 | 1 | 20 | 33 | 3 | 6u |
| L2 Document | `pgx2-legacy09` | 56 | 1 | 1 | 10 | 30 | 9 | 5u |
| L2 Document | `pgx2-interop` | 50 | 3 | 1 | 6 | 22 | 8 | 10u |
| L2 Document | `pgx2-raster` | 46 | 3 | 1 | 4 | 26 | 5 | 7u |
| L2 Document | `pgx2-pdf` | 45 | 4 | 1 | 3 | 25 | 5 | 7u |

## 2. Consolidation Architecture Options

Because `scripts/publish_crates.sh` fails closed if any publishable crate depends on a `publish = false` crate, shrinking the `2,653`-item public surface cleanly follows one of two options:

### Option A (Recommended) — Preserve Parallel Crate Graph, Narrow Subcrate Surfaces
- Keep `pgx2` as the single documented embedder facade (`~95` curated root exports / `~420` items) alongside `pgx2-contracts` for shared error/budget/format types.
- Move internal engine items in the remaining `20` subcrates under `#[doc(hidden)] pub mod __internal` (or narrow non-facade helpers), and remove all `50` `#[doc(hidden)]` re-export shims from `crates/pgx2/src/lib.rs` (internal workspace tools `pgx2-cli`, `pgx2-corpus`, `pgx2-wasm` import directly from subcrates or a feature-gated `pgx2::advanced` module).
- **Result**: Reduces the documented public API snapshot from `2,653` to `~520–620` items (`-77%` to `-80%`) while preserving full Cargo parallel compilation across all layers and avoiding workspace reorganization churn.

### Option B — Crate Consolidation (`22` -> `6` Publishable Crates)
- Fold internal layers into six publishable crates:
  1. `pgx2-contracts` (`contracts` + `crypto` + `query`)
  2. `pgx2-core` (`snappy` + `wire` + `container` + `model` + `edit` + `drawable` + `image` + `table`)
  3. `pgx2-render` (`font` + `shaping` + `layout` + `raster` + `pdf`)
  4. `pgx2-rich` (`calc` + `chart` + `equation`)
  5. `pgx2-interop` (`interop` + `legacy09`)
  6. `pgx2` (curated top-level embedder facade)
- **Result**: Smallest crates.io package footprint (`6` crates), at higher refactoring cost and longer per-crate incremental rebuild times.

## 3. Facade (`pgx2`) Cleanup (`~102` -> `~95` Root Exports)

1. **Encapsulate `pgx2::Editor` fields**: Make `session`, `layout_cfg`, `optimizer`, and `exec_memo` (which currently leaks a `#[doc(hidden)]` `ExecutionMemoCache` type) private behind accessor methods (`session()`, `session_mut()`, `layout_config()`, `optimizer()`).
2. **Remove `50` `#[doc(hidden)]` re-export blocks** from `crates/pgx2/src/lib.rs`.
3. **Unify `PdfExportConfig` bold font embedding**: Fold bold TrueType font embedding directly into `PdfExportConfig` (`#[non_exhaustive]` + `with_embedded_bold_font(...)`) and retire the `1.1.x` additive shims (`export_scene_to_pdf17_with_bold_font`, `Editor::export_pdf_bytes_with_fonts`).
4. **Bump ABI version**: Advance `EngineCapabilityManifest::abi_version_hex` from `0x0100_0000` to `0x0200_0000` in `crates/pgx2-contracts/src/manifest.rs`.

## 4. `#[non_exhaustive]` Audit Across Extensible Structs and Enums

In `1.x`, `#[non_exhaustive]` is applied to `3` structs (`pgx2::{Pgx2Diagnostic, RenderOptions, SavePreviewOptions}`) and `23` enums (all `18` `*Error` enums plus `DiagnosticStage`, `PagesWriteLossKind`, `TabStopLeaderKind`, `MediaDecodeStatus`, `BudgetViolation`).

### 4.1 Structs to Mark `#[non_exhaustive]` in `v2.0.0`
- **`pgx2` (11 structs)**: `Editor` (plus private fields), `PagesWriteLoss`, `PagesWriteReport`, `TableInspectionItem`, `TableInspectionReport`, `LayoutInspectionReport`, `ChartInspectionItem`, `ChartInspectionReport`, `EquationInspectionItem`, `EquationInspectionReport`, `TabStopSpec`. *(Keep `Span` ergonomic; private-field builders `BatchTx`, `CancelToken`, `ChartBuilder`, `DocumentBuilder`, `FloatingBoxBuilder`, `TableBuilder` already prevent external struct literals.)*
- **`pgx2-contracts`**: `EngineCapabilityManifest`, `WaveDescriptor`, `CliCommandSpec`, `WorkCapsule`. *(Keep exhaustive math PODs: `Q26Pt`, `PgMicroPt`, `PointQ26`, `SizeQ26`, `RectQ26`, `Affine2DQ26`; `SecurityBudget` already encapsulates all 28 caps.)*
- **`pgx2-model`**: `PageSetup`, `BodyStorageSnapshot`, `PagesTable`, `PagesChart`, `PagesEquation`, `TableCell`, `IwaObjectCoverageReport`, `UnknownIwaTypeStat`. *(Keep `RgbaColor` exhaustive; `PagesDocument` already uses private fields.)*
- **`pgx2-layout`**: `LayoutConfig`, `PageScene`, `SceneGraph`.
- **`pgx2-raster`**: `RasterConfig`, `PageRasterStats`, `VisualParityMetrics`.
- **`pgx2-pdf`**: `PdfExportConfig`, `PdfExportStats`, `Pdf17InspectionReport`.
- **`pgx2-interop`**: `DocxExportStats`, `Epub3ExportStats`, `Html5ExportStats`.
- **`pgx2-crypto`**: `DecryptionStats`, `EncryptedArchiveSummary`.
- **`pgx2-image`**: `ImageHeader`, `MediaContainerDiagnostic`, `RasterImage`.
- **`pgx2-chart`**: `ChartSpec`, `ChartSeries`, `ChartLayoutPlan`.
- **`pgx2-equation`**: `CompiledEquationBundle`, `TypesetEquation`.
- **`pgx2-calc`**: `RecalcStats`. *(Keep `CellCoord` exhaustive.)*
- **`pgx2-query`**: `ExplainAnalyzeReport`, `PhysicalPlan`, `CorpusSearchHit`.
- **`pgx2-table`**: `TableSheetModel`, `TablePageSlice`, `CellBorderBox`, `MergeRegion`.
- **`pgx2-font`**: `GlyphOutline`. *(Keep `SfntTag` exhaustive; `FontFace` and `FontRegistry` already use private fields.)*
- **`pgx2-shaping`**: `OpenTypeFeatureSet`, `ShapedGlyph`, `ShapedLine`.
- **`pgx2-drawable`**: `DrawableNode`, `DrawableSceneLayer`. *(Keep `ColorRgba8`, `PointF32`, `RectF32` exhaustive.)*
- **`pgx2-container` / `pgx2-legacy09` / `pgx2-snappy` / `pgx2-wire` / `pgx2-edit`**: `PagesPackage`, `Pages09Document`, `SnappyStreamStats`, `ArchiveHeaderEntry`, `ProjectionStats`, `FusedReplaceInterval`, `ImeComposition`. *(Keep `ObjectId`, `Utf8Offset`, `Utf16Offset` exhaustive.)*

### 4.2 Enums to Mark `#[non_exhaustive]` in `v2.0.0` (`22` of `30` currently exhaustive)
- **`pgx2-contracts`**: `ContainerFormatKind`
- **`pgx2-model`**: `DocumentMode`, `FootnotePlacementKind`, `PaperPreset`, `CellValue`
- **`pgx2-image`**: `ImageFormat`
- **`pgx2-layout`**: `Dpi`, `GlyphRenderMode`, `HitTarget`, `KoreanWrapMode`, `PagePrimitive`
- **`pgx2-shaping`**: `Script`, `WritingMode`
- **`pgx2-chart`**: `ChartKind`, `ChartPalette`, `LegendPlacement`
- **`pgx2-calc`**: `CalcValue`
- **`pgx2-table`**: `CellDataFormat`
- **`pgx2-equation`**: `MathNode`
- **`pgx2-query`**: `OptimizationGoal`
- **`pgx2-container`**: `ComponentSlot`, `ContainerTopology`

*(Intentionally kept exhaustive — `8` closed mathematical/wire/axis enums: `PageOrientation`, `TextAlignment`, `CellAlign`, `ParagraphDirection`, `WireType`, `FieldValue`, `WaveStatus`, `PagesMaskPreset7`.)*

## 5. Breaking Changes Summary Table

| Area | `1.x` Surface | `2.0.0` Surface | Migration Path |
|---|---|---|---|
| Subcrate internals | `2,115` public items across `21` subcrates + `50` `#[doc(hidden)]` shims in `pgx2` | Curated `pgx2` facade (`~95` root exports); internals hidden under `#[doc(hidden)]` or consolidated | Import embedder types from `pgx2::*` / `pgx2::prelude::*` |
| `pgx2::Editor` fields | Public `session`, `layout_cfg`, `optimizer`, `exec_memo` | Private fields + accessor methods | Replace `ed.session` with `ed.session()` / `ed.session_mut()` |
| Extensible structs | All-public struct literals (`RasterConfig`, `PdfExportConfig`, `LayoutConfig`, `PageSetup`, `*Report`) | `#[non_exhaustive]` + fluent `with_*` builders | Replace struct literals with `T::default().with_*()` builder chains |
| Extensible enums | Exhaustive `match` on `22` enums (`ContainerFormatKind`, `ImageFormat`, `ChartKind`, `PaperPreset`, `PagePrimitive`, etc.) | `#[non_exhaustive]` | Add a wildcard `_ => ...` arm to `match` expressions |
| `PdfExportConfig` bold font | Separate `export_pdf_bytes_with_fonts` / `export_scene_to_pdf17_with_bold_font` helpers | Unified `PdfExportConfig::with_embedded_bold_font(...)` | Pass bold font through `PdfExportConfig` into `export_pdf_bytes_with_config` |
| ABI version | `abi_version_hex = 0x0100_0000` | `abi_version_hex = 0x0200_0000` | Update FFI/WASM host ABI version checks |

## 6. SemVer Governance Transition (`1.x` -> `2.0.0`)

1. Bump `Cargo.toml` `[workspace.package] version = "2.0.0"` and all `[workspace.dependencies]` pinned internal crate versions to `"2.0.0"`, then sync `Cargo.lock` (`0` external crates).
2. Update `crates/pgx2-contracts/src/manifest.rs` (`engine_version = "2.0.0"`, `abi_version_hex = 0x0200_0000`), `package.json`, `web/package.json`, and rebuild `web/dist/pgx2_wasm.wasm` + `web/PROVENANCE.json`.
3. Add a `## [2.0.0]` release entry to `CHANGELOG.md` containing a `### Breaking Changes` subsection and the `2.0.0` freeze baseline short commit SHA.
4. Advance `docs/api/semver-baseline.txt` from `8e058fc194b7ba99a7a4585d8fe5b576de860e9d` to the `2.0.0` freeze commit SHA and add the corresponding major-2 baseline lock in `scripts/run_semver_checks.sh`.
5. Regenerate `docs/api/public-api.snapshot.txt` via `python3 scripts/public_api_snapshot.py --update`.
6. Verify `scripts/run_semver_checks.sh`, `python3 scripts/public_api_snapshot.py --check`, `cargo test --workspace --locked`, and `./scripts/publish_crates.sh --dry-run` before publishing `v2.0.0` in topological order. Once `2.0.0` is live on crates.io, `2.x` returns to strict minor/patch SemVer enforcement.
