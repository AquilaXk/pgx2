# pgx2 Clean-Room Engineering Charter

1. **Specification-Only Implementation**: All code under `crates/` is authored strictly from written behavioral specifications in `specs/` without copying, pasting, or mechanically translating source lines from third-party repositories.
2. **Zero Vendored `.proto` Dumps**: Binary-extracted `.proto` files and `prost-build` generated bindings are prohibited. Wire serialization uses `pgx2-wire` over documented numeric tags and preserves unknown TLV fields verbatim.
3. **Synthetic & Licensed Fixtures Only**: Test vectors are synthetically constructed from wire specifications or created from scratch with documented provenance in `PROVENANCE.md`.
4. **Automated Structural Enforcement**: `cargo run -p pgx2-cli -- verify-cleanroom .` fails the build if any `.proto` file, unapproved dependency, or missing provenance record is detected.
