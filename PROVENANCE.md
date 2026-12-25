# Engineering Provenance & Specification Boundary (`pgx2`)

## 1. Independent Implementation Boundary

`pgx2` is an independent pure-Rust IWA (`.pages`) archive document engine written from first principles (`#![forbid(unsafe_code)]`, zero `.proto` schema files, zero external crate dependencies).

- Permitted engineering study: reference source code, logic, algorithms, wire framing flow, record tag semantics, behavioral edge cases, and black-box test-suite scenarios for independent from-scratch re-implementation.
- Strictly prohibited: copying, direct translation, or mechanical porting of third-party source code or binary-dumped `.proto` schemas.
- Automated verification: `cargo run --release -p pgx2-cli -- verify-hygiene .` audits every file in the workspace for zero `.proto` files, `#![forbid(unsafe_code)]` on every `.rs` module, zero external codegen dependencies, and SHA-256 verification of all attributed black-box `.pages` fixtures.

## 2. Public Format Specifications Referenced (Zero Code Copied)

1. Public wire and archive format specifications:
   - Snappy framing format and block wire encoding
   - Protocol Buffers v2 wire format (varint, zigzag, fixed32/64, length-delimited TLV)
   - RFC 1951 DEFLATE and RFC 1952 GZIP compressed data formats
   - PKWARE ZIP archive format and OCF/EPUB 3.3 container rules
   - ISO/IEC 14496-22 OpenType / OFF (`TTC`, `head`, `hhea`, `hmtx`, `maxp`, `cmap` Format 4 & 12, `GSUB`, `GPOS`, `COLR`/`CPAL`, `sbix`, `fvar`/`avar`/`gvar`/`hvar`)
   - ISO 32000-1 PDF 1.7 document format and ECMA-376 OOXML WordprocessingML
   - IEEE 754-2008 `BID128` decimal floating-point arithmetic
2. Permissive upstream black-box corpus behavior:
   - Exercised UTF-16 emoji surrogate run indexing, paired comment/smartfield/tracked-change run boundaries, localized style resolution, multi-table/hyperlink cross-component object graphs, and footnote delete-boundary invariants strictly through black-box fixture testing.

## 3. Black-Box Sample Fixtures (`fixtures/samples/`)

See [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md), [`fixtures/samples/THIRD_PARTY_NOTICES.md`](fixtures/samples/THIRD_PARTY_NOTICES.md), and [`fixtures/samples/MANIFEST.sha256.tsv`](fixtures/samples/MANIFEST.sha256.tsv) for complete per-file byte sizes, SHA-256 digests, upstream commit references, and license attributions for the permissive upstream corpus.
