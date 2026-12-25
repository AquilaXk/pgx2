## Summary

<!-- Describe what this change does and why. -->

## Related Issue

Fixes #<!-- issue number if applicable -->

## Verification Checklist

- [ ] `0` external Cargo dependencies (`Cargo.toml` / `Cargo.lock`) and `0` `unsafe` blocks (`#![forbid(unsafe_code)]`)
- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked`
- [ ] `cargo test --workspace --locked`
- [ ] `python3 scripts/public_api_snapshot.py --check`
- [ ] `./target/release/pgx2-cli verify-hygiene .`
- [ ] `npm run verify:provenance`, `npm test`, `node web/dev-server.mjs --check` (if `web/` or `pgx2-wasm` changed)
