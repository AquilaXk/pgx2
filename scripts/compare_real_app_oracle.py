#!/usr/bin/env python3
"""Compare live pgx2-raster PNG renders 1:1 against desktop-app-exported PDF oracles.

Usage:
  # Single document pair
  python3 scripts/compare_real_app_oracle.py \\
    --cli ./target/release/pgx2-cli \\
    --pages path/to/doc.pages \\
    --oracle-pdf path/to/doc.pdf \\
    --out-dir target/real-app-oracle \\
    --dpi 96

  # Batch directory (matches <stem>.pages with <stem>.pdf in --oracle-dir)
  python3 scripts/compare_real_app_oracle.py \\
    --cli ./target/release/pgx2-cli \\
    --pages-dir fixtures/samples \\
    --oracle-dir path/to/desktop-exported-pdfs \\
    --out-dir target/real-app-oracle \\
    --dpi 96

  # Self-test (no desktop app or external binaries required)
  python3 scripts/compare_real_app_oracle.py --self-test

Protocol guarantees:
- Fixed global DPI (zero bilinear resampling; <= 2px rounding pad/crop only).
- Absolute physical page-size verification (<= 2.0pt vs archive & oracle PDF MediaBox).
- Exact multi-page count verification (fails closed on missing/extra pages).
- Foreground-first metrics: FG Exact (0-LSB), fgSSIM8, InkIoU, SSIM8, fg_within16, MAE.
- Zero third-party Python dependencies (stdlib only).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from visual_parity_apple_pages import (  # noqa: E402
    align_exact_pad_crop,
    compute_metrics,
    decode_png_rgb,
    encode_png_rgb,
    make_triptych_png,
    read_archive_physical_page_size_pt,
    read_pdf_page_size_pt,
)


def rasterize_oracle_pdf(
    pdf_path: pathlib.Path,
    out_dir: pathlib.Path,
    dpi: int,
    stem: str,
) -> List[pathlib.Path]:
    if not shutil.which("pdftoppm"):
        raise RuntimeError(
            "pdftoppm (poppler-utils) is required to rasterize desktop-exported PDF oracles"
        )
    prefix = out_dir / f"{stem}_oracle"
    res = subprocess.run(
        ["pdftoppm", "-png", "-r", str(dpi), str(pdf_path), str(prefix)],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        raise RuntimeError(f"pdftoppm failed on {pdf_path}: {res.stderr.strip()}")
    pages = sorted(out_dir.glob(f"{stem}_oracle-*.png"))
    if not pages:
        raise RuntimeError(f"pdftoppm produced zero pages for {pdf_path}")
    return pages


def compare_document_pair(
    cli: pathlib.Path,
    pages_path: pathlib.Path,
    oracle_pdf: pathlib.Path,
    out_dir: pathlib.Path,
    dpi: int,
    max_dim_delta_px: int,
    max_page_size_delta_pt: float,
    font_dir: Optional[pathlib.Path],
    no_system_fonts: bool,
) -> Tuple[Dict[str, Any], List[str]]:
    failures: List[str] = []
    stem = pages_path.stem
    with tempfile.TemporaryDirectory(prefix="pgx2_real_oracle_") as tmp:
        tmpdir = pathlib.Path(tmp)
        gen_dir = tmpdir / "gen"
        cmd = [
            str(cli),
            "render-png",
            str(pages_path),
            str(gen_dir),
            "--dpi",
            str(dpi),
            "--parallel",
        ]
        if font_dir is not None:
            cmd.extend(["--font-dir", str(font_dir)])
        if no_system_fonts:
            cmd.append("--no-system-fonts")
        proc = subprocess.run(cmd, capture_output=True, text=True)
        gen_pages = sorted(gen_dir.glob("page_*.png")) if gen_dir.is_dir() else []
        if proc.returncode != 0 or not gen_pages:
            return (
                {
                    "pages": str(pages_path),
                    "oracle_pdf": str(oracle_pdf),
                    "status": "RENDER_ERROR",
                    "stderr": proc.stderr.strip(),
                },
                [f"{pages_path.name}: pgx2-cli render-png failed: {proc.stderr.strip()}"],
            )

        ref_pages = rasterize_oracle_pdf(oracle_pdf, tmpdir, dpi, stem)
        ref_phys = read_archive_physical_page_size_pt(pages_path)
        oracle_pdf_pt = read_pdf_page_size_pt(oracle_pdf)

        gw0, gh0, _ = decode_png_rgb(gen_pages[0].read_bytes())
        gen_w_pt = round(gw0 * 72.0 / float(dpi), 2)
        gen_h_pt = round(gh0 * 72.0 / float(dpi), 2)

        if oracle_pdf_pt is not None:
            dw = abs(gen_w_pt - oracle_pdf_pt[0])
            dh = abs(gen_h_pt - oracle_pdf_pt[1])
            if dw > max_page_size_delta_pt or dh > max_page_size_delta_pt:
                failures.append(
                    f"{pages_path.name}: pgx2 {gen_w_pt}x{gen_h_pt}pt vs oracle PDF "
                    f"{oracle_pdf_pt[0]:.2f}x{oracle_pdf_pt[1]:.2f}pt exceeds {max_page_size_delta_pt}pt"
                )
        if ref_phys is not None:
            dw = abs(gen_w_pt - ref_phys[0])
            dh = abs(gen_h_pt - ref_phys[1])
            if dw > max_page_size_delta_pt or dh > max_page_size_delta_pt:
                failures.append(
                    f"{pages_path.name}: pgx2 {gen_w_pt}x{gen_h_pt}pt vs archive "
                    f"{ref_phys[0]}x{ref_phys[1]}pt exceeds {max_page_size_delta_pt}pt"
                )

        if len(gen_pages) != len(ref_pages):
            failures.append(
                f"{pages_path.name}: page count mismatch gen={len(gen_pages)} != oracle={len(ref_pages)}"
            )

        compared = min(len(gen_pages), len(ref_pages))
        page_entries: List[Dict[str, Any]] = []
        for idx in range(compared):
            gp_bytes = gen_pages[idx].read_bytes()
            rp_bytes = ref_pages[idx].read_bytes()
            gw, gh, gen_rgb = decode_png_rgb(gp_bytes)
            rw, rh, ref_rgb = decode_png_rgb(rp_bytes)
            try:
                cw, ch, cmp_gen, cmp_ref, dpx = align_exact_pad_crop(
                    gw, gh, gen_rgb, rw, rh, ref_rgb, max_delta_px=max_dim_delta_px
                )
            except ValueError as exc:
                failures.append(f"{pages_path.name} p{idx + 1}: {exc}")
                continue
            m = compute_metrics(cw, ch, cmp_gen, cmp_ref)
            trip_name = f"{stem}_p{idx + 1}_oracle_comparison.png"
            (out_dir / trip_name).write_bytes(make_triptych_png(cw, ch, cmp_ref, cmp_gen))
            page_entries.append(
                {
                    "page": idx + 1,
                    "gen_dims": [gw, gh],
                    "ref_dims": [rw, rh],
                    "dim_delta_px": dpx,
                    "gen_sha256_16": hashlib.sha256(gp_bytes).hexdigest()[:16],
                    "comparison_png": trip_name,
                    **m,
                }
            )

        if not page_entries:
            return (
                {
                    "pages": str(pages_path),
                    "oracle_pdf": str(oracle_pdf),
                    "status": "COMPARE_ERROR",
                    "gen_page_count": len(gen_pages),
                    "oracle_page_count": len(ref_pages),
                },
                failures or [f"{pages_path.name}: zero pages compared"],
            )

        n = len(page_entries)
        doc_entry = {
            "pages": str(pages_path),
            "oracle_pdf": str(oracle_pdf),
            "status": "OK",
            "dpi": dpi,
            "gen_page_count": len(gen_pages),
            "oracle_page_count": len(ref_pages),
            "pages_compared": n,
            "page_count_match": len(gen_pages) == len(ref_pages),
            "gen_png_pt": [gen_w_pt, gen_h_pt],
            "oracle_pdf_pt": [round(oracle_pdf_pt[0], 2), round(oracle_pdf_pt[1], 2)]
            if oracle_pdf_pt
            else None,
            "ref_archive_pt": [ref_phys[0], ref_phys[1]] if ref_phys else None,
            "fg_exact_pct": round(sum(p["fg_exact_pct"] for p in page_entries) / n, 3),
            "fg_window_ssim_8x8": round(
                sum(p["fg_window_ssim_8x8"] for p in page_entries) / n, 4
            ),
            "ink_iou": round(sum(p["ink_iou"] for p in page_entries) / n, 4),
            "window_ssim_8x8": round(sum(p["window_ssim_8x8"] for p in page_entries) / n, 4),
            "fg_within16_pct": round(sum(p["fg_within16_pct"] for p in page_entries) / n, 3),
            "within16_pct": round(sum(p["within16_pct"] for p in page_entries) / n, 3),
            "mae_rgb": round(sum(p["mae_rgb"] for p in page_entries) / n, 3),
            "pages_detail": page_entries,
        }
        return doc_entry, failures


def _make_synthetic_page(w: int, h: int, shift_x: int = 0) -> bytearray:
    rgb = bytearray([255] * (w * h * 3))
    for y in range(20, 44):
        for x in range(16 + shift_x, 96 + shift_x):
            if 0 <= x < w and 0 <= y < h:
                if (x - shift_x) % 8 < 5 and y % 6 < 4:
                    o = (y * w + x) * 3
                    rgb[o] = 20
                    rgb[o + 1] = 20
                    rgb[o + 2] = 20
    return rgb


def run_self_test() -> int:
    w, h = 128, 128
    ref_rgb = _make_synthetic_page(w, h, shift_x=0)
    gen_exact = bytearray(ref_rgb)
    gen_shifted = _make_synthetic_page(w, h, shift_x=2)

    png_bytes = encode_png_rgb(w, h, ref_rgb)
    dw, dh, dec_rgb = decode_png_rgb(png_bytes)
    assert (dw, dh) == (w, h), f"PNG roundtrip dim mismatch: {(dw, dh)}"
    assert dec_rgb == ref_rgb, "PNG roundtrip pixel mismatch"

    cw, ch, cg, cr, dpx = align_exact_pad_crop(w, h, gen_exact, w, h, ref_rgb, max_delta_px=2)
    assert dpx == 0 and (cw, ch) == (w, h)
    m_exact = compute_metrics(cw, ch, cg, cr)
    assert m_exact["fg_exact_pct"] == 100.0, f"expected 100% fg_exact, got {m_exact}"
    assert m_exact["fg_window_ssim_8x8"] == 1.0, f"expected 1.0 fgSSIM, got {m_exact}"
    assert m_exact["ink_iou"] == 1.0, f"expected 1.0 InkIoU, got {m_exact}"
    assert m_exact["window_ssim_8x8"] == 1.0, f"expected 1.0 SSIM, got {m_exact}"

    m_shift = compute_metrics(w, h, gen_shifted, ref_rgb)
    assert m_shift["fg_exact_pct"] < 80.0, f"shift should drop fg_exact: {m_shift}"
    assert m_shift["ink_iou"] < 0.9, f"shift should drop ink_iou: {m_shift}"
    assert m_shift["fg_window_ssim_8x8"] < 0.9, f"shift should drop fgSSIM: {m_shift}"

    trip_png = make_triptych_png(w, h, ref_rgb, gen_shifted)
    tw, th, _ = decode_png_rgb(trip_png)
    assert (tw, th) == (w * 3 + 16, h), f"unexpected triptych dims: {(tw, th)}"

    padded_ref = bytearray([255] * ((w + 1) * h * 3))
    cw2, ch2, _, _, dpx2 = align_exact_pad_crop(w, h, gen_exact, w + 1, h, padded_ref, max_delta_px=2)
    assert (cw2, ch2, dpx2) == (w + 1, h, 1)

    rejected = False
    try:
        align_exact_pad_crop(w, h, gen_exact, w + 12, h, bytearray([255] * ((w + 12) * h * 3)), max_delta_px=2)
    except ValueError:
        rejected = True
    assert rejected, "dimension mismatch > 2px must fail closed"

    print(
        f"COMPARE_REAL_APP_ORACLE_SELF_TEST_OK exact=(fgEx={m_exact['fg_exact_pct']:.1f}%, "
        f"fgSSIM8={m_exact['fg_window_ssim_8x8']:.4f}, InkIoU={m_exact['ink_iou']:.4f}) "
        f"shifted=(fgEx={m_shift['fg_exact_pct']:.1f}%, fgSSIM8={m_shift['fg_window_ssim_8x8']:.4f}, "
        f"InkIoU={m_shift['ink_iou']:.4f}) triptych={tw}x{th} dim_fail_closed=OK"
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Compare live pgx2-raster PNG renders 1:1 against desktop-exported PDF oracles."
    )
    parser.add_argument("--self-test", action="store_true", help="Run synthetic self-test and exit")
    parser.add_argument("--cli", type=pathlib.Path, default=None, help="Path to pgx2-cli binary")
    parser.add_argument("--pages", type=pathlib.Path, default=None, help="Single input .pages file")
    parser.add_argument(
        "--oracle-pdf", type=pathlib.Path, default=None, help="Desktop-exported oracle .pdf file"
    )
    parser.add_argument(
        "--pages-dir", type=pathlib.Path, default=None, help="Directory of .pages documents (batch)"
    )
    parser.add_argument(
        "--oracle-dir",
        type=pathlib.Path,
        default=None,
        help="Directory of desktop-exported .pdf oracles matching <stem>.pdf (batch)",
    )
    parser.add_argument(
        "--out-dir",
        type=pathlib.Path,
        default=pathlib.Path("target/real-app-oracle"),
        help="Output directory for JSON report and triptych PNGs",
    )
    parser.add_argument("--dpi", type=int, default=96, help="Fixed comparison DPI (default: 96)")
    parser.add_argument("--max-dim-delta-px", type=int, default=2)
    parser.add_argument("--max-page-size-delta-pt", type=float, default=2.0)
    parser.add_argument("--font-dir", type=pathlib.Path, default=None)
    parser.add_argument("--no-system-fonts", action="store_true")
    parser.add_argument("--min-fg-ssim", type=float, default=0.0)
    parser.add_argument("--min-ink-iou", type=float, default=0.0)
    parser.add_argument("--min-ssim", type=float, default=0.0)
    args = parser.parse_args()

    if args.self_test:
        return run_self_test()

    if args.cli is None or not args.cli.is_file():
        sys.stderr.write("ERROR: --cli <path-to-pgx2-cli> is required\n")
        return 2

    pairs: List[Tuple[pathlib.Path, pathlib.Path]] = []
    if args.pages is not None and args.oracle_pdf is not None:
        if not args.pages.exists():
            sys.stderr.write(f"ERROR: pages document not found: {args.pages}\n")
            return 2
        if not args.oracle_pdf.is_file():
            sys.stderr.write(f"ERROR: oracle PDF not found: {args.oracle_pdf}\n")
            return 2
        pairs.append((args.pages, args.oracle_pdf))
    elif args.pages_dir is not None and args.oracle_dir is not None:
        for pf in sorted(args.pages_dir.rglob("*.pages")):
            rel_pdf = args.oracle_dir / pf.relative_to(args.pages_dir).with_suffix(".pdf")
            flat_pdf = args.oracle_dir / f"{pf.stem}.pdf"
            pdf = rel_pdf if rel_pdf.is_file() else (flat_pdf if flat_pdf.is_file() else None)
            if pdf is not None:
                pairs.append((pf, pdf))
        if not pairs:
            sys.stderr.write(
                f"ERROR: no matching <stem>.pdf oracles found in {args.oracle_dir} for {args.pages_dir}\n"
            )
            return 1
    else:
        sys.stderr.write(
            "ERROR: supply either (--pages and --oracle-pdf) or (--pages-dir and --oracle-dir)\n"
        )
        return 2

    args.out_dir.mkdir(parents=True, exist_ok=True)
    results: List[Dict[str, Any]] = []
    all_failures: List[str] = []

    for pf, pdf in pairs:
        doc_entry, doc_fails = compare_document_pair(
            cli=args.cli,
            pages_path=pf,
            oracle_pdf=pdf,
            out_dir=args.out_dir,
            dpi=args.dpi,
            max_dim_delta_px=args.max_dim_delta_px,
            max_page_size_delta_pt=args.max_page_size_delta_pt,
            font_dir=args.font_dir,
            no_system_fonts=args.no_system_fonts,
        )
        results.append(doc_entry)
        all_failures.extend(doc_fails)
        if doc_entry["status"] == "OK":
            print(
                f"{pf.name:40s} pages={doc_entry['pages_compared']}/{doc_entry['gen_page_count']}/{doc_entry['oracle_page_count']} "
                f"FG_Ex={doc_entry['fg_exact_pct']:5.2f}% fgSSIM8={doc_entry['fg_window_ssim_8x8']:.4f} "
                f"InkIoU={doc_entry['ink_iou']:.4f} SSIM8={doc_entry['window_ssim_8x8']:.4f} "
                f"MAE={doc_entry['mae_rgb']:.2f}"
            )

    ok_docs = [r for r in results if r.get("status") == "OK"]
    n = max(1, len(ok_docs))
    summary = {
        "dpi": args.dpi,
        "pairs_checked": len(ok_docs),
        "mean_fg_exact_pct": round(sum(r["fg_exact_pct"] for r in ok_docs) / n, 3),
        "mean_fg_window_ssim_8x8": round(sum(r["fg_window_ssim_8x8"] for r in ok_docs) / n, 4),
        "mean_ink_iou": round(sum(r["ink_iou"] for r in ok_docs) / n, 4),
        "mean_window_ssim_8x8": round(sum(r["window_ssim_8x8"] for r in ok_docs) / n, 4),
        "failures": all_failures,
        "results": results,
    }
    report_path = args.out_dir / "real_app_oracle_report.json"
    report_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    if not ok_docs:
        all_failures.append("zero document pairs compared successfully")
    if args.min_fg_ssim > 0.0 and summary["mean_fg_window_ssim_8x8"] < args.min_fg_ssim:
        all_failures.append(
            f"mean_fg_window_ssim_8x8 {summary['mean_fg_window_ssim_8x8']} < {args.min_fg_ssim}"
        )
    if args.min_ink_iou > 0.0 and summary["mean_ink_iou"] < args.min_ink_iou:
        all_failures.append(f"mean_ink_iou {summary['mean_ink_iou']} < {args.min_ink_iou}")
    if args.min_ssim > 0.0 and summary["mean_window_ssim_8x8"] < args.min_ssim:
        all_failures.append(
            f"mean_window_ssim_8x8 {summary['mean_window_ssim_8x8']} < {args.min_ssim}"
        )

    if all_failures:
        for f in all_failures:
            sys.stderr.write(f"FAIL: {f}\n")
        return 1

    print(
        f"REAL_APP_ORACLE_OK pairs={len(ok_docs)} mean_FG_Ex={summary['mean_fg_exact_pct']:.2f}% "
        f"mean_fgSSIM8={summary['mean_fg_window_ssim_8x8']:.4f} "
        f"mean_InkIoU={summary['mean_ink_iou']:.4f} mean_SSIM8={summary['mean_window_ssim_8x8']:.4f}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
