# pgx2 Architecture & Engineering Specification

`pgx2` (`v1.0.0`, ABI `0x0100_0000`) is a 27-crate, zero-dependency, pure-Rust IWA (`.pages` / `.template`) document engine with a local `wasm32-unknown-unknown` browser studio and host embed bridge (`web/`).

## Core Architectural Invariants

1. **Specification-Driven Pure-Rust Implementation**: All 27 workspace crates under `crates/` are authored from scratch against Rust `std` alone (`0` third-party Cargo crates in `Cargo.toml` / `Cargo.lock`, MSRV `1.88`) and documented wire/format specifications in `specs/`.
2. **Schema-Free Wire Preservation**: Zero vendored `.proto` files and zero external codegen. `pgx2-wire` parses and serializes Protocol Buffers v2 TLV frames directly over numeric tags while preserving unknown fields verbatim (`ComponentSlot::Clean`, `ArchiveObject::untouched_frame`, `RawField::original_wire_bytes`).
3. **Memory & Fail-Closed Safety**: `#![forbid(unsafe_code)]` is enforced on every pure-Rust crate (with safe `Mutex`-staged `wasm_abi.rs` and `0` `unsafe` blocks workspace-wide), `0` production `.unwrap()`/`.expect()`/`todo!()`, and strict `SecurityBudget` bounds on ZIP entries, inflation ratios, Snappy output sizes, wire nesting depth, image dimensions, and transfer payloads (`64 MiB` WASM cap).
4. **Automated Structural Enforcement**: `pgx2-cli verify-hygiene .` enforces zero `.proto` files, zero external dependencies in `Cargo.lock`, `#![forbid(unsafe_code)]` across every `.rs` module, rustdoc comment hygiene, and SHA-256 verification of all corpus fixtures in `fixtures/samples/MANIFEST.sha256.tsv`.

## Layered Specification Index (`specs/`)

| Spec | Subsystem | Crates |
| :--- | :--- | :--- |
| [01-container-and-snappy.md](../specs/01-container-and-snappy.md) | Hardened ZIP/bundle container, CRC-32 Slice-by-4, Snappy framing (`0x00`) | `pgx2-container`, `pgx2-snappy` |
| [02-iwa-wire-and-object-graph.md](../specs/02-iwa-wire-and-object-graph.md) | Schema-free Protobuf v2 TLV wire codec, lossless object graph, UTF-8/16 editing | `pgx2-wire`, `pgx2-model`, `pgx2-edit` |
| [03-tables-query-and-pixel-layout.md](../specs/03-tables-query-and-pixel-layout.md) | Tables, BitRank UTF index, cost-based query planner, pixel-grid layout | `pgx2-layout`, `pgx2-query` |
| [04-floating-shapes-and-multicolumn.md](../specs/04-floating-shapes-and-multicolumn.md) | Multi-column sections, balanced column solver, floating wrap obstacles | `pgx2-model`, `pgx2-layout` |
| [05-contracts-crypto-and-legacy09.md](../specs/05-contracts-crypto-and-legacy09.md) | `SecurityBudget`, `Q26Pt`/`PgMicroPt`, `.iwpv2` AES-CBC/PBKDF2/HMAC, Pages '09 XML/gzip | `pgx2-contracts`, `pgx2-crypto`, `pgx2-legacy09` |
| [06-font-and-opentype-shaping.md](../specs/06-font-and-opentype-shaping.md) | TTF/TTC/OTF parser, variable fonts (`fvar`/`gvar`), `COLR`/`sbix` emoji, `GSUB`/`GPOS`/BiDi | `pgx2-font`, `pgx2-shaping` |
| [07-image-codecs-and-tsdrawables.md](../specs/07-image-codecs-and-tsdrawables.md) | PNG/JPEG/TIFF/GIF/BMP codecs, lazy header probe, 24 preset shapes, contour wrap | `pgx2-image`, `pgx2-drawable` |
| [08-dual-mode-pagination-masters-threads-and-toc.md](../specs/08-dual-mode-pagination-masters-threads-and-toc.md) | Word-processing & page-layout modes, facing spreads, linked threads, TOC, footnotes | `pgx2-layout`, `pgx2-model` |
| [09-tst-v5-bnc-tables-and-calc-engine.md](../specs/09-tst-v5-bnc-tables-and-calc-engine.md) | IEEE 754-2008 `BID128`, BNC v5 tables, 340+ formula dirty-DAG engine | `pgx2-table`, `pgx2-calc` |
| [10-tscharts-and-equationkit.md](../specs/10-tscharts-and-equationkit.md) | 14-kind 2D/dual-axis charts, LTTB decimation, TeX/LaTeX/MathML 3 equations | `pgx2-chart`, `pgx2-equation` |
| [11-subpixel-rasterizer-and-pdf17.md](../specs/11-subpixel-rasterizer-and-pdf17.md) | `64x64` dirty-tile 4x4 POPCNT subpixel rasterizer & ISO 32000-1 PDF 1.7 writer | `pgx2-raster`, `pgx2-pdf` |
| [12-docx-html5-epub3-interop-and-bloom256-wand.md](../specs/12-docx-html5-epub3-interop-and-bloom256-wand.md) | OOXML `.docx`/OMML, HTML5/MathML, EPUB 3.3 interop, `Bloom256` & Block-Max WAND | `pgx2-interop`, `pgx2-query` |
| [13-zero-unsafe-ffi-handle-arena-and-wasm-command-buffer.md](../specs/13-zero-unsafe-ffi-handle-arena-and-wasm-command-buffer.md) | Generational handle-table C-ABI (`pgx2.h`), `wasm32` `cdylib`, `PGXW` binary stream | `pgx2-ffi`, `pgx2-wasm` |
| [14-differential-torture-corpus-and-v1-production-freeze.md](../specs/14-differential-torture-corpus-and-v1-production-freeze.md) | Differential corpus verifier, structured mutation fuzzer, host-readiness audit | `pgx2-corpus`, `pgx2-conformance`, `pgx2-cli` |
