#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PGX2_BIN="${PGX2_BIN:-$ROOT/target/release/pgx2-cli}"
CORPUS_DIR="${1:-$ROOT/fixtures/samples}"
OUT_DIR="${2:-/tmp/pgx2-visual-diff}"
DPI="${DPI:-96}"
THRESHOLD="${THRESHOLD:-2.0}"

if [[ ! -x "$PGX2_BIN" ]]; then
  echo "Release binary not found at $PGX2_BIN; building..."
  (cd "$ROOT" && cargo build --release --locked -p pgx2-cli)
fi

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/orig" "$OUT_DIR/rt" "$OUT_DIR/diff"

echo "=== pgx2 Self-Roundtrip Visual Pixel-Diff Suite ==="
echo "Binary   : $PGX2_BIN"
echo "Corpus   : $CORPUS_DIR"
echo "Output   : $OUT_DIR"
echo "DPI      : $DPI | Pass threshold: <= ${THRESHOLD}% mismatch"
echo ""

python3 - "$PGX2_BIN" "$CORPUS_DIR" "$OUT_DIR" "$DPI" "$THRESHOLD" <<'PYEOF'
import json
import os
import pathlib
import subprocess
import sys

pgx2_bin, corpus_dir, out_dir, dpi, threshold = sys.argv[1:6]
threshold_f = float(threshold)
corpus = pathlib.Path(corpus_dir)
out = pathlib.Path(out_dir)

fixtures = []
for p in sorted(corpus.rglob("*.pages")):
    if "encrypted" in p.name.lower() or "pwd" in p.name.lower():
        continue
    fixtures.append(p)

# Also include a freshly generated init-sample fixture
init_sample = out / "init_sample.pages"
subprocess.run([pgx2_bin, "init-sample", "-o", str(init_sample)], check=True, stdout=subprocess.DEVNULL)
fixtures.insert(0, init_sample)

passed = 0
failed = 0
print(f"{'Fixture':<52} {'Mismatch%':>10} {'SSIM':>8} {'MAE':>7} {'Status':>7}")
print("-" * 88)

for idx, src in enumerate(fixtures):
    label = "init-sample (generated)" if src == init_sample else src.relative_to(corpus).as_posix()
    rt_pages = out / "rt" / f"doc_{idx:03d}.pages"
    png_a = out / "orig" / f"doc_{idx:03d}.png"
    png_b = out / "rt" / f"doc_{idx:03d}.png"
    diff_png = out / "diff" / f"doc_{idx:03d}_diff.png"

    subprocess.run([pgx2_bin, "roundtrip", str(src), str(rt_pages)], check=True, stdout=subprocess.DEVNULL)
    subprocess.run([pgx2_bin, "render-png", str(src), str(png_a), "--dpi", str(dpi)], check=True, stdout=subprocess.DEVNULL)
    subprocess.run([pgx2_bin, "render-png", str(rt_pages), str(png_b), "--dpi", str(dpi)], check=True, stdout=subprocess.DEVNULL)
    proc = subprocess.run(
        [pgx2_bin, "render-diff", str(png_a), str(png_b), "--threshold", str(threshold_f), "--diff-out", str(diff_png)],
        capture_output=True,
        text=True,
    )
    data = json.loads(proc.stdout)
    rep = data["report"]
    ok = bool(data["passed"]) and proc.returncode == 0
    if ok:
        passed += 1
    else:
        failed += 1
    status = "PASS" if ok else "FAIL"
    print(f"{label:<52} {rep['mismatch_percent']:9.4f}% {rep['ssim_approx']:8.4f} {rep['mae']:7.3f} {status:>7}")

print("-" * 88)
print(f"SUMMARY: passed={passed} failed={failed} total={len(fixtures)} threshold<={threshold_f}%")
sys.exit(0 if failed == 0 else 1)
PYEOF
