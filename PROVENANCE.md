# Clean-Room Provenance & Reference Attribution (`pgx2 v0.3.0`)

## 1. Clean-Room Implementation Boundary

`pgx2` is an independent pure-Rust Apple `.pages` document editor engine written from first principles (`#![forbid(unsafe_code)]`, zero `.proto` schema files, zero external crate dependencies).

- Permitted clean-room study: high-level wire framing flow, record tag semantics, behavioral edge cases, and test-suite scenarios.
- Strictly prohibited (`부정행위`): copying, translating, or mechanically porting third-party source code or binary-dumped `.proto` schemas.
- Automated verification: `cargo run --release -p pgx2-cli -- verify-cleanroom .` audits every file in the workspace for zero `.proto` files, `#![forbid(unsafe_code)]` on every `.rs` module, zero external codegen dependencies, and presence of all 6 attributed MIT black-box `.pages` fixtures.

## 2. Behavioral References Studied (Zero Code Copied)

1. `Cocoanetics/SwiftText` (`Sources/SwiftTextPages` + `Tests/SwiftTextPagesTests`, MIT License) — `https://github.com/Cocoanetics/SwiftText`
   - Measured hand-written scale baseline: `6,975` Swift engine LOC + `2,913` Swift test LOC = `9,888` LOC across 24 test categories.
2. `LennartHennigs/pages2md` (`iwa_codec.py` + `tests/test_samples.py`, MIT License) — `https://github.com/LennartHennigs/pages2md`
   - Studied UTF-16 emoji surrogate run indexing, paired comment/smartfield/tracked-change run boundaries, localized style resolution, and footnote delete-boundary invariants.
3. `wmentor/iwaread` (`testdata/go-magnetar.pages`, MIT License) — `https://github.com/wmentor/iwaread`
   - Black-box multi-table and multi-hyperlink Apple Pages document exercising cross-component `CalculationEngine`, `Tile`, `DataList`, and `RichTextPayload` object graphs.
4. Public format specifications:
   - Google Snappy framing and block wire format (`https://github.com/google/snappy`)
   - Protocol Buffers v2 binary wire encoding (varint, zigzag, fixed32/64, length-delimited TLV)
   - RFC 1951 DEFLATE compressed data format specification
   - ISO/IEC 14496-22 OpenType / OFF (`TTC`, `head`, `hhea`, `hmtx`, `maxp`, `cmap` Format 4 & 12)

## 3. Black-Box Sample Fixtures (`fixtures/samples/`)

See `fixtures/samples/THIRD_PARTY_NOTICES.md` for per-file byte sizes, SHA-256 digests, upstream URLs, and MIT license notices for all 6 `.pages` sample documents (`swifttext_Sample.pages`, `emoji.pages`, `formatting.pages`, `kitchen-sink.pages`, `sample-content.pages`, `iwaread_go-magnetar.pages`).
