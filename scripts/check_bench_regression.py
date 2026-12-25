#!/usr/bin/env python3
"""Compare current `pgx2-cli bench --json` output against `bench/baseline.json`.

Uses Python 3 stdlib only. Fails closed on structural regressions (zero pages,
missing outputs, zero query hits) or latency regressions exceeding the
configured factor above a noise floor.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import sys
from typing import Any


def check_stage(
    name: str,
    base_us: float,
    cur_us: float,
    max_factor: float,
    noise_floor_us: float,
    ci_max_ms: float | None,
) -> tuple[bool, str]:
    allowed_us = max(base_us * max_factor, base_us + noise_floor_us)
    if ci_max_ms is not None:
        allowed_us = max(allowed_us, ci_max_ms * 1000.0)
    ratio = (cur_us / base_us) if base_us > 0 else 1.0
    ok = cur_us <= allowed_us
    status = "OK" if ok else "REGRESSION"
    return (
        ok,
        f"  [{status:10s}] {name:16s} baseline={base_us:9.1f}us current={cur_us:9.1f}us "
        f"ratio={ratio:5.2f}x limit={allowed_us:9.1f}us",
    )


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Check pgx2-cli bench --json output against committed baseline."
    )
    parser.add_argument("--baseline", type=pathlib.Path, required=True)
    parser.add_argument("--current", type=pathlib.Path, required=True)
    parser.add_argument("--max-regression-factor", type=float, default=2.0)
    parser.add_argument("--noise-floor-us", type=float, default=2000.0)
    parser.add_argument(
        "--strict-local",
        action="store_true",
        help="Ignore cross-runner ciMaxMs ceilings and enforce strict baseline factor.",
    )
    args = parser.parse_args()

    base: dict[str, Any] = json.loads(args.baseline.read_text(encoding="utf-8"))
    cur: dict[str, Any] = json.loads(args.current.read_text(encoding="utf-8"))
    ci_max_map: dict[str, float] = (
        {} if args.strict_local else dict(base.get("ciMaxMs", {}))
    )

    failures: list[str] = []

    if int(cur.get("pages", 0)) < 1:
        failures.append("bench produced 0 pages")
    if int(cur.get("fileBytes", 0)) < 1024:
        failures.append(f"unexpectedly small sample fileBytes={cur.get('fileBytes')}")
    if int(cur.get("query", {}).get("hits", 0)) < 1:
        failures.append("Block-Max WAND query produced 0 hits")
    for fmt in ("png96dpi", "pdf", "docx", "html5"):
        b = int(cur.get("export", {}).get(fmt, {}).get("bytes", 0))
        if b < 128:
            failures.append(f"export.{fmt}.bytes unexpectedly small ({b})")

    def stage_us(node: dict[str, Any]) -> float:
        if "medianUs" in node:
            return float(node["medianUs"])
        if "avgUs" in node:
            return float(node["avgUs"])
        return float(node["avgMs"]) * 1000.0

    stages = [
        ("parse", stage_us(base["parse"]), stage_us(cur["parse"])),
        ("layout", stage_us(base["layout"]), stage_us(cur["layout"])),
        ("query", stage_us(base["query"]), stage_us(cur["query"])),
        ("export.png96dpi", stage_us(base["export"]["png96dpi"]), stage_us(cur["export"]["png96dpi"])),
        ("export.pdf", stage_us(base["export"]["pdf"]), stage_us(cur["export"]["pdf"])),
        ("export.docx", stage_us(base["export"]["docx"]), stage_us(cur["export"]["docx"])),
        ("export.html5", stage_us(base["export"]["html5"]), stage_us(cur["export"]["html5"])),
    ]

    print(
        f"Benchmark regression check (max_factor={args.max_regression_factor}x, "
        f"noise_floor={args.noise_floor_us:.0f}us, strict_local={args.strict_local}):"
    )
    for name, b_us, c_us in stages:
        ci_cap = float(ci_max_map[name]) if name in ci_max_map else None
        ok, line = check_stage(
            name, b_us, c_us, args.max_regression_factor, args.noise_floor_us, ci_cap
        )
        print(line)
        if not ok:
            failures.append(f"{name} regressed ({c_us:.1f}us vs baseline {b_us:.1f}us)")

    if failures:
        sys.stderr.write("BENCH_REGRESSION_FAILED:\n")
        for f in failures:
            sys.stderr.write(f"  - {f}\n")
        return 1

    print("BENCH_REGRESSION_OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
