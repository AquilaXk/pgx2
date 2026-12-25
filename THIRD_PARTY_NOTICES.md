# Third-Party Notices

`pgx2` is a zero-dependency (`0` external Rust crates in `Cargo.toml` / `Cargo.lock`) pure-Rust workspace licensed under the MIT License (`LICENSE`).

## Runtime / Build Dependencies

- **Cargo crates**: None (`0` external dependencies; Rust `std` only).
- **Bundled Reference Fonts (`assets/fonts/Carlito-*.ttf`)**: Redistributed under the **SIL Open Font License 1.1** (`assets/fonts/OFL-Carlito.txt`). Carlito is a metric-compatible humanist sans-serif typeface (Google / Crosextra, Copyright 2013 Google Inc.) bundled so native CLI, CI, and WASM renders remain deterministic across Linux, macOS, and Windows without requiring host fonts.
- **System Fonts (Optional Runtime Discovery)**: When running on macOS, Linux, or Windows, `pgx2-font` also supports locally installed OS system fonts or caller-supplied fonts via `PGX2_FONT_DIR` / `FontRegistry::register_font_bytes`.

## Conformance Sample Fixtures

Unmodified black-box `.pages` test fixtures in `fixtures/samples/` include MIT-licensed upstream fixtures (`Cocoanetics/SwiftText`, `LennartHennigs/pages2md`, `wmentor/iwaread`), Apache-2.0-licensed upstream fixtures (`apache/tika@67c71c1e8724`), and original MIT-licensed Apple Pages 14.5 fixtures authored for `pgx2`.

See [`fixtures/samples/THIRD_PARTY_NOTICES.md`](fixtures/samples/THIRD_PARTY_NOTICES.md) and [`fixtures/samples/MANIFEST.sha256.tsv`](fixtures/samples/MANIFEST.sha256.tsv) for complete per-file attribution, upstream commit references, and SHA-256 verification digests.
