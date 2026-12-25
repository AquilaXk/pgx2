# Architecture Specification 11: Pure-Rust 4x4 Subpixel POPCNT Rasterizer, Parallel PNG & Native PDF 1.7 Writer (Wave 7 / v0.11.0)

## 1. Scope & Engineering Provenance
- **Zero-3P & Memory Safety**: `pgx2-raster` and `pgx2-pdf` are authored from public computer graphics literature ( Foley/van Dam scanline AET, De Casteljau Bezier subdivision, Porter-Duff 1984 premultiplied compositing), W3C PNG / RFC 1950-1951 (via `pgx2-image`), and ISO 32000-1:2008 (PDF 1.7 public specification). Zero external crates, `#![forbid(unsafe_code)]`, zero `.proto` files, zero comments in `.rs` files.
- **ABI & Manifest**: `pgx2 v0.11.0`, ABI `0x000B_0000`, `active_wave = 7`.

## 2. `pgx2-raster`: 4x4 Subpixel POPCNT Scanline Rasterizer & Parallel PNG Renderer
1. **4x4 Subpixel `u16` Bitmask Analytic Coverage (`subpixel_edge.rs`)**:
   - Each pixel row `y` is subdivided into 4 vertical sub-scanlines `4*y + s` (`s in 0..4`) with 4 horizontal subpixel sample offsets (`(2*k + 1) / 8` for `k in 0..4`), packing each pixel's `4x4 = 16` sample hits into a `u16` bitmask.
   - Sub-scanline interval fills update bitmasks across interior full pixels (`|= 0x000F << (s * 4)`) in word/run sweeps without per-sample point-in-polygon tests; final pixel alpha is computed in `O(1)` via hardware `POPCNT` (`((mask.count_ones() * 255 + 8) >> 4) as u8`).
   - Supports both `NonZero` and `EvenOdd` fill rules, De Casteljau adaptive quadratic/cubic flattening (`flatness <= 0.125 px`), and stroke expansion (butt/round/square caps, miter/bevel/round joins, dash patterns).
2. **`TileDirtyBitmask64` Incremental Framebuffer Caching**:
   - Partitions the page framebuffer into `64x64` pixel tiles tracked by `[u64]` dirty bitmasks (`TZCNT` iteration) so localized edits re-rasterize only touched tiles while preserving clean tile pixels.
3. **Porter-Duff `SrcOver`, Gradients, Clipping & Scene Rendering (`paint_blend.rs`, `glyph_scene.rs`)**:
   - Premultiplied RGBA8 compositing, 256-entry LUT linear & radial gradients, bilinear image resampling with vector mask clipping, TrueType/CFF Bezier glyph outline rasterization + procedural headless Unicode fallback glyphs (ASCII, Greek/Math, Korean Hangul syllable jamo synthesis), and `std::thread::scope` multi-page parallel PNG encoding.

## 3. `pgx2-pdf`: Native ISO 32000-1 PDF 1.7 Document Writer & Validator
1. **Object Graph & Cross-Reference Stream (`objects.rs`)**:
   - Binary header `%PDF-1.7\n%\xE2\xE3\xCF\xD3\n`, indirect object table, Flate-compressed streams (`/Filter /FlateDecode`), exact byte-offset `xref` table, `trailer`, `startxref`, and `%%EOF`, paired with a pure-Rust `Pdf17Inspector` parser/validator.
2. **Fonts, Unicode ToUnicode CMap & Deduped XObjects (`font_cmap.rs`, `content_stream.rs`)**:
   - Standard Base-14 Latin fonts (`/F1` Helvetica, `/F2` Helvetica-Bold, `/F3` Times-Italic) plus `/F4` Type0 `/Identity-H` CIDFontType2 with `/ToUnicode` CMap stream so Korean Hangul, CJK, and mathematical Unicode text remain searchable and copyable.
   - FNV-1a 64 content-addressed `/XObject` `/Image` (+ `/SMask` soft alpha) deduplication across pages.
3. **Interactive Links, Outlines & Full Scene Fidelity (`writer.rs`)**:
   - Top-down Pages points `(x, y)` mapped to bottom-up PDF user space `(x, H - y)`.
   - Renders text, tables, `TSDrawables`, `TSCharts` vector primitives, `EquationKit` fraction rules & Bezier delimiters, clickable TOC internal page destinations (`/Dest [page_ref /XYZ left top null]`), external `/URI` hyperlink annotations, and hierarchical `/Outlines` bookmarks.

## 4. Security Budgets (`PGX2-B021..PGX2-B023`)
- `PGX2-B021`: `RasterFramebufferBudgetExceeded` (`max_raster_framebuffer_pixels = 16_777_216` strict / `67_108_864` batch).
- `PGX2-B022`: `RasterPathSegmentsExceeded` (`max_raster_path_segments = 262_144` strict / `1_048_576` batch).
- `PGX2-B023`: `PdfObjectCountExceeded` (`max_pdf_objects = 65_536` strict / `262_144` batch).
