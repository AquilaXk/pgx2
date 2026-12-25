## Summary

<!-- Describe what this change does and why. -->

## Verification Checklist

- [ ] `0` external Cargo dependencies (`Cargo.toml` / `Cargo.lock`) and `0` `unsafe` blocks (`#![forbid(unsafe_code)]`)
- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked`
- [ ] `cargo test --workspace --locked`
- [ ] `./target/release/pgx2-cli verify-cleanroom .`
- [ ] `npm run verify:provenance`, `npm test`, `node web/dev-server.mjs --check`, `npm run pack:check` (if `web/` or `pgx2-wasm` changed)
