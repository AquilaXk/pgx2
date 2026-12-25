# Spec 06: Clean-Room Font Engine (`pgx2-font`) & OpenType / AAT Shaping (`pgx2-shaping`)

## 1. Scope & Clean-Room Provenance

This specification defines Wave 2 (`v0.6.0`) of the `pgx2` headless Apple Pages engine. All structures and algorithms are derived strictly from public ISO/IEC 14496-22 (OpenType 1.9), Adobe Technical Notes #5176 (CFF) and #5177 (Type 2 CharStrings), Apple TrueType / AAT Reference Manual (`kern`, `morx`, `trak`), and Unicode Technical Standards UAX #9 (Bidirectional Algorithm), UAX #14 (Line Breaking), UAX #24 (Script Property), UAX #29 (Text Segmentation), and UAX #50 (Vertical Text Layout), plus empirical header inspection of macOS system fonts (`/System/Library/Fonts`).

Constraints:
- `#![forbid(unsafe_code)]` across every module.
- Zero third-party crates (`Zero-3P`).
- Zero comments in `.rs` files (enforced by `pgx2-cli verify-cleanroom .`).

## 2. Empirical Font Dialect Requirements on Apple Platforms

Apple Pages documents reference four distinct SFNT dialects that `pgx2-font` and `pgx2-shaping` must handle transparently:

1. **CID-Keyed CFF OpenType + CJK Vertical (`AppleSDGothicNeo.ttc`, `Hiragino Sans GB.ttc`)**:
   - `OTTO` signature, `CFF ` v1.0 with `FDArray`, `FDSelect` (Formats 0 and 3), `Charsets` (Formats 0, 1, 2), Global/Local Subrs, and Type 2 CharStrings.
   - `GSUB` and `GPOS` (including Lookup Type 7/9 32-bit Extension subtables), plus `vhea`, `vmtx`, and `VORG` vertical origin metrics.
2. **TrueType + Apple AAT (`Helvetica.ttc`, `Menlo.ttc`, `GeezaPro.ttc`)**:
   - `0x00010000` signature, `loca` (short/long) + `glyf` (simple and compound contours).
   - No `GSUB`/`GPOS`; uses Apple v1.0 `kern` (`u32` version `0x00010000`, `u32` table count, `u32` subtable length) and Apple `morx` v2/v3 (Type 4 non-contextual glyph substitution and Type 2 ligature state tables).
3. **TrueType Variable Font (`SFNS.ttf`)**:
   - `fvar` variation axes (`wght`, `wdth`, `opsz`), `avar` piecewise linear segment maps, `HVAR` advance-width delta store (`DeltaSetIndexMap` + `ItemVariationStore`), and Apple `trak` optical tracking table.
4. **Hybrid TrueType + OpenType (`Arial.ttf`, `Times New Roman.ttf`)**:
   - `GDEF`, `GSUB`, `GPOS`, Microsoft v0 `kern` (`u16` version `0`), and `loca`/`glyf`.

## 3. Low-Level Bit & Cache Optimizations

1. **`FontTableBitmask64` (`u64`)**:
   - Encodes presence of 48 canonical SFNT/OpenType/AAT tables in a single 64-bit integer at directory load time so `QueryOptimizer` and `Shaper` prune absent subsystems (`GSUB`, `GPOS`, `GDEF`, `morx`, `kern`, `VORG`, `HVAR`, `CFF `, `glyf`) in 1 CPU cycle without hash lookups.
2. **`Cmap` Fast Path (`AsciiFastLut` + 2048-bit BMP Page Bitmap `[u64; 32]`)**:
   - ASCII (`U+0000..U+00FF`) resolves in `O(1)` via a flat `[u16; 256]` array; BMP codepoints test a 2048-bit page presence bitmap (`cp >> 5`) before binary-searching Format 4/12 segments; Format 14 UVS handles variation selectors (`FE00..FE0F`, `E0100..E01EF`).
3. **`CoverageBloom64` (`u64`)**:
   - Every parsed OpenType `Coverage` table precomputes a 64-bit glyph-ID residue mask (`1u64 << (gid & 63)`), rejecting non-participating glyphs before binary search across `GSUB`/`GPOS` subtables.
4. **Bit-Packed `32 x 32` UAX #14 + `Kinsoku` Pair Matrix (`[u64; 32]`)**:
   - Encodes all `32 x 32 = 1,024` line-break class pair transitions using 2 bits per pair (`00 = Prohibited`, `01 = IndirectAfterSpace`, `10 = DirectAllowed`), resolving break opportunities in a single shift-and-mask alongside Korean `KeepAll` and CJK `kinsoku` rules.
5. **`ShapingWordCache` (2048-Slot Direct-Mapped Fingerprint Table)**:
   - Caches shaped glyph runs keyed by 64-bit FNV-1a over `(font_fingerprint, font_size_q26, feature_mask_u64, direction_u8, script_tag, word_utf8)` to bypass repeated `GSUB`/`GPOS` traversal across prose paragraphs and incremental typing.

## 4. `pgx2-font` Module Contracts

- `sfnt.rs`: `SfntTag`, `FontTableBitmask64`, `BinaryCursor`, `SfntTableRecord`, `TtcDirectory`, `SfntFaceSlice`.
- `cmap.rs`: Formats 0, 4, 6, 12, 13, and 14 (UVS), `CmapSubtable`, `GlyphMap`.
- `metrics.rs`: `HeadTable`, `HheaTable`, `MaxpTable`, `Os2Table` (including 128-bit Unicode range mask), `PostTable`, `NameTable`, `HmtxTable`, `VheaTable`, `VmtxTable`, `VorgTable`, `TrakTable`.
- `outline.rs`: `OutlineCommand`, `GlyphOutline`, `OutlineMetrics`, Y-down `Q26Pt` transformer, and SVG `<path>` `d` attribute emitter.
- `truetype.rs`: `LocaFormat`, `GlyfDecoder` (simple flag-RLE + implicit quadratic midpoints + recursive `F2Dot14` 2x2 affine compound assembly).
- `cff.rs`: `CffFont` (INDEX, Top/Private DICT, Charsets 0/1/2, FDSelect 0/3, FDArray, Global/Local Subrs, Type 2 CharString stack VM).
- `varfont.rs`: `FvarTable`, `AvarTable`, `HvarTable`, normalized `F2Dot14` coordinate vector, and per-glyph advance delta evaluation.
- `aat.rs`: Dual v0/v1.0 `KernTable` (Formats 0 and 2) and `MorxTable` (Type 4 non-contextual substitution & Type 2 ligature substitution).
- `registry.rs`: `FontFace`, `FontStyleKey`, `FontRegistry` with Apple Pages PostScript/family alias resolution and 128-bit Unicode block fallback cascade.

## 5. `pgx2-shaping` Module Contracts

- `unicode_props.rs`: UAX #24 `ScriptTag`, UAX #29 `GraphemeClusterIter` (Hangul Jamo `L/V/T`, Emoji ZWJ, Regional Indicators), UAX #50 `VerticalOrientation`, Arabic joining state machine (`isol`/`init`/`medi`/`fina`).
- `bidi.rs`: UAX #9 `BidiParagraph` (`X1..X10` isolates, `W1..W7`, `N0` Paired Bracket Algorithm, `N1..N2`, `I1..I2`, `L1..L4` visual run ordering and mirrored glyphs).
- `linebreak.rs`: UAX #14 `BreakClass`, `[u64; 32]` pair matrix, Korean/CJK `kinsoku` prohibitions, greedy and Knuth-Plass optimal line-break solvers.
- `otl_common.rs`: `ScriptList`, `FeatureList`, `LookupHeader`, `CoverageTable` (`CoverageBloom64`), `ClassDefTable`, `GdefTable` (glyph classes, mark attachment classes, ligature carets).
- `gsub.rs`: `GsubTable` Lookup Types 1 (Single), 2 (Multiple), 3 (Alternate), 4 (Ligature), 5 (Contextual), 6 (Chaining Contextual), 7 (Extension), 8 (Reverse Chaining Single).
- `gpos.rs`: `GposTable` Lookup Types 1 (Single), 2 (Pair Format 1 & Class Format 2), 3 (Cursive), 4 (Mark-to-Base), 5 (Mark-to-Ligature), 6 (Mark-to-Mark), 7 (Contextual), 8 (Chaining Contextual), 9 (Extension).
- `vertical.rs`: CJK vertical layout (`WritingMode::HorizontalTb`, `VerticalRl`, `VerticalLr`), `vert`/`vrt2` substitution, `VORG`/`vmtx` positioning, and `tate-chu-yoko` horizontal-in-vertical clusters.
- `shaper.rs`: `OpenTypeFeatureMask`, `ShapedGlyph`, `ShapedCluster`, `ShapedRun`, `ShapingWordCache`, and `TextShaper`.
