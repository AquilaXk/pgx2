#!/usr/bin/env python3
"""Compare current `pgx2-cli bench --json` output against `bench/baseline.json`.

Uses Python 3 stdlib only. Fails closed on structural regressions (zero pages,
missing outputs, zero query hits), forbidden `ciMax`/`ciMaxMs` ceiling loopholes,
or latency regressions exceeding the true <= 2.0x platform-aware baseline ceiling
(with at most a 500us noise floor applied strictly to sub-1ms stages).
"""

from __future__ import annotations

import argparse
import json
import pathlib
import sys
from typing import Any

MAX_ALLOWED_FACTOR = 2.0
MAX_SUBMS_NOISE_FLOOR_US = 500.0
SUBMS_THRESHOLD_US = 1000.0


def detect_platform(requested: str) -> str:
    if requested != "auto":
        return requested
    if sys.platform == "darwin":
        return "macos"
    return "linux"


def check_stage(
    name: str,
    base_us: float,
    cur_us: float,
    max_factor: float,
    noise_floor_us: float,
) -> tuple[bool, str]:
    if base_us < SUBMS_THRESHOLD_US:
        allowed_us = max(base_us * max_factor, base_us + noise_floor_us)
    else:
        allowed_us = base_us * max_factor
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
        description="Check pgx2-cli bench --json output against committed platform baseline."
    )
    parser.add_argument("--baseline", type=pathlib.Path, required=True)
    parser.add_argument("--current", type=pathlib.Path, required=True)
    parser.add_argument("--max-regression-factor", type=float, default=2.0)
    parser.add_argument("--noise-floor-us", type=float, default=500.0)
    parser.add_argument(
        "--platform",
        choices=("auto", "linux", "macos"),
        default="auto",
        help="Platform baseline profile to enforce (default: auto)",
    )
    args = parser.parse_args()

    if args.max_regression_factor <= 0.0 or args.max_regression_factor > MAX_ALLOWED_FACTOR:
        sys.stderr.write(
            f"BENCH_REGRESSION_FAILED:\n  - max-regression-factor {args.max_regression_factor} "
            f"must be in (0.0, {MAX_ALLOWED_FACTOR}]\n"
        )
        return 1
    if args.noise_floor_us < 0.0 or args.noise_floor_us > MAX_SUBMS_NOISE_FLOOR_US:
        sys.stderr.write(
            f"BENCH_REGRESSION_FAILED:\n  - noise-floor-us {args.noise_floor_us} "
            f"exceeds sub-ms cap {MAX_SUBMS_NOISE_FLOOR_US}us\n"
        )
        return 1

    base: dict[str, Any] = json.loads(args.baseline.read_text(encoding="utf-8"))
    cur: dict[str, Any] = json.loads(args.current.read_text(encoding="utf-8"))

    if "ciMaxMs" in base or "ciMax" in base:
        sys.stderr.write(
            "BENCH_REGRESSION_FAILED:\n  - forbidden ciMax/ciMaxMs ceiling loophole present in baseline\n"
        )
        return 1

    platform = detect_platform(args.platform)
    platforms = base.get("platforms")
    if isinstance(platforms, dict):
        if platform not in platforms:
            sys.stderr.write(
                f"BENCH_REGRESSION_FAILED:\n  - platform profile '{platform}' missing from {args.baseline}\n"
            )
            return 1
        profile = platforms[platform]
        if "ciMaxMs" in profile or "ciMax" in profile:
            sys.stderr.write(
                f"BENCH_REGRESSION_FAILED:\n  - forbidden ciMax/ciMaxMs loophole in platform '{platform}'\n"
            )
            return 1
    else:
        profile = base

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
        ("parse", stage_us(profile["parse"]), stage_us(cur["parse"])),
        ("layout", stage_us(profile["layout"]), stage_us(cur["layout"])),
        ("query", stage_us(profile["query"]), stage_us(cur["query"])),
        (
            "export.png96dpi",
            stage_us(profile["export"]["png96dpi"]),
            stage_us(cur["export"]["png96dpi"]),
        ),
        (
            "export.pdf",
            stage_us(profile["export"]["pdf"]),
            stage_us(cur["export"]["pdf"]),
        ),
        (
            "export.docx",
            stage_us(profile["export"]["docx"]),
            stage_us(cur["export"]["docx"]),
        ),
        (
            "export.html5",
            stage_us(profile["export"]["html5"]),
            stage_us(cur["export"]["html5"]),
        ),
    ]

    print(
        f"Benchmark regression check (platform={platform}, max_factor={args.max_regression_factor}x, "
        f"subms_noise_floor={args.noise_floor_us:.0f}us):"
    )
    for name, b_us, c_us in stages:
        ok, line = check_stage(
            name, b_us, c_us, args.max_regression_factor, args.noise_floor_us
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
