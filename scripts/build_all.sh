#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "[1/5] Running Rust fmt, clippy, tests (all-targets + doc), and rustdoc..."
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --all-targets --locked
cargo test --workspace --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked

echo "[2/5] Building native release CLI (pgx2-cli) and running hygiene & readiness audits..."
cargo build --release --locked -p pgx2-cli
./target/release/pgx2-cli verify-hygiene .
./target/release/pgx2-cli audit-host-readiness

echo "[3/5] Running self-roundtrip visual & PDF determinism smoke gate..."
GATE_DIR="$(mktemp -d)"
trap 'rm -rf "$GATE_DIR"' EXIT
./target/release/pgx2-cli init-sample -o "$GATE_DIR/sample.pages"
./target/release/pgx2-cli roundtrip "$GATE_DIR/sample.pages" "$GATE_DIR/roundtrip.pages"
./target/release/pgx2-cli validate "$GATE_DIR/sample.pages" --strict
./target/release/pgx2-cli validate "$GATE_DIR/roundtrip.pages" --strict
./target/release/pgx2-cli render-png "$GATE_DIR/sample.pages" "$GATE_DIR/a.png" --dpi 96
./target/release/pgx2-cli render-png "$GATE_DIR/roundtrip.pages" "$GATE_DIR/b.png" --dpi 96
./target/release/pgx2-cli render-diff "$GATE_DIR/a.png" "$GATE_DIR/b.png" --threshold 2.0 --diff-out "$GATE_DIR/diff.png"
./target/release/pgx2-cli export-pdf "$GATE_DIR/sample.pages" "$GATE_DIR/out1.pdf"
./target/release/pgx2-cli export-pdf "$GATE_DIR/sample.pages" "$GATE_DIR/out2.pdf"
cmp -s "$GATE_DIR/out1.pdf" "$GATE_DIR/out2.pdf"

echo "[4/5] Building wasm32-unknown-unknown cdylib and verifying provenance..."
npm run build
npm run verify:provenance

echo "[5/5] Running Node.js WASM E2E (0-LSB parity), dev-server check, and npm pack dry-run..."
npm test
node web/dev-server.mjs --check
npm run pack:check

echo "ALL_BUILDS_AND_TESTS_PASSED"
