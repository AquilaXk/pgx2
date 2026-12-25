# Contributing to `pgx2`

Thank you for your interest in contributing to `pgx2`. This repository is built under strict clean-room, zero-dependency, and memory-safety engineering invariants.

## Core Invariants

Every pull request must preserve all of the following gates:

1. **Zero External Dependencies (`Zero-3P`)**: `0` external crates in `Cargo.toml` and `Cargo.lock` (Rust `std` only across all 27 workspace crates) and `0` third-party runtime dependencies in `web/package.json`.
2. **Memory Safety**: `#![forbid(unsafe_code)]` across all crates (with `#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]` on `pgx2-wasm` and `0` `unsafe` blocks or `unsafe fn`s anywhere in the workspace).
3. **Fail-Closed Error Handling**: `0` production `.unwrap()`, `.expect()`, `todo!()`, or `unimplemented!()` calls; `0` public functions returning `Result<_, String>`.
4. **Clean-Room Specification Boundary**: Never copy third-party source code or vendored `.proto` schemas. Author implementations strictly from `specs/` and public format standards.
5. **Comment Hygiene**: Use `//!` and `///` rustdoc comments for documentation in `.rs` files; do not add non-doc comments that fail `pgx2-cli verify-cleanroom .`.

## Local Verification Commands

Before opening a pull request, run:

```bash
# Formatting, strict Clippy, strict Rustdoc, and full workspace tests
cargo fmt --all -- --check
CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets --locked -- -D warnings
CARGO_BUILD_JOBS=2 RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
CARGO_BUILD_JOBS=2 cargo test --workspace --locked

# Clean-room structural audit and host readiness audit
cargo build --release -p pgx2-cli --locked
./target/release/pgx2-cli verify-cleanroom .
./target/release/pgx2-cli audit-host-readiness

# Browser WASM provenance, E2E suite, dev server self-check, and tarball check
npm run verify:provenance
npm test
node web/dev-server.mjs --check
npm run pack:check
```

If you modify `crates/pgx2-wasm` or any asset listed in `web/PROVENANCE.json`, rebuild deterministically with `npm run build` and verify `npm run verify:provenance` reports zero host paths.

## Code of Conduct

All contributors are expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
