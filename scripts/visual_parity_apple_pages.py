#!/usr/bin/env python3
"""External visual parity verifier: compares live pgx2-raster PNG output directly
against reference viewer renders (embedded preview.jpg, QuickLook/Preview.pdf,
or macOS qlmanage output). Zero third-party Python dependencies (stdlib only).
"""

from __future__ import annotations

import argparse
import json
import math
import os
import pathlib
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib
from typing import Dict, List, Optional, Tuple


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def decode_png_rgb(data: bytes) -> Tuple[int, int, bytearray]:
    """Pure-Python stdlib PNG decoder returning (width, height, rgb_bytes)."""
    if len(data) < 8 or data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG file")
    pos = 8
    width = height = bit_depth = color_type = 0
    palette: List[Tuple[int, int, int]] = []
    idat_parts: List[bytes] = []
    while pos + 8 <= len(data):
        length, ctype = struct.unpack(">I4s", data[pos : pos + 8])
        pos += 8
        chunk = data[pos : pos + length]
        pos += length + 4
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(
                ">IIBBBBB", chunk
            )
            if comp != 0 or filt != 0 or interlace != 0 or bit_depth != 8:
                raise ValueError(
                    f"unsupported PNG IHDR: depth={bit_depth} type={color_type} interlace={interlace}"
                )
        elif ctype == b"PLTE":
            palette = [
                (chunk[i], chunk[i + 1], chunk[i + 2]) for i in range(0, len(chunk), 3)
            ]
        elif ctype == b"IDAT":
            idat_parts.append(chunk)
        elif ctype == b"IEND":
            break
    bpp_map = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}
    bpp = bpp_map.get(color_type)
    if bpp is None or width <= 0 or height <= 0:
        raise ValueError(f"unsupported PNG color_type={color_type}")
    raw = zlib.decompress(b"".join(idat_parts))
    stride = width * bpp
    recon = bytearray(height * stride)
    in_pos = 0
    for y in range(height):
        flt = raw[in_pos]
        in_pos += 1
        row_off = y * stride
        prev_off = (y - 1) * stride
        if flt == 0:
            recon[row_off : row_off + stride] = raw[in_pos : in_pos + stride]
        elif flt == 1:
            for x in range(stride):
                left = recon[row_off + x - bpp] if x >= bpp else 0
                recon[row_off + x] = (raw[in_pos + x] + left) & 0xFF
        elif flt == 2:
            for x in range(stride):
                up = recon[prev_off + x] if y > 0 else 0
                recon[row_off + x] = (raw[in_pos + x] + up) & 0xFF
        elif flt == 3:
            for x in range(stride):
                left = recon[row_off + x - bpp] if x >= bpp else 0
                up = recon[prev_off + x] if y > 0 else 0
                recon[row_off + x] = (raw[in_pos + x] + ((left + up) >> 1)) & 0xFF
        elif flt == 4:
            for x in range(stride):
                left = recon[row_off + x - bpp] if x >= bpp else 0
                up = recon[prev_off + x] if y > 0 else 0
                ul = recon[prev_off + x - bpp] if (y > 0 and x >= bpp) else 0
                recon[row_off + x] = (raw[in_pos + x] + _paeth(left, up, ul)) & 0xFF
        else:
            raise ValueError(f"unsupported PNG filter {flt}")
        in_pos += stride

    rgb = bytearray(width * height * 3)
    if color_type == 2:
        rgb[:] = recon
    elif color_type == 6:
        for i in range(width * height):
            s = i * 4
            a = recon[s + 3]
            if a == 255:
                rgb[i * 3] = recon[s]
                rgb[i * 3 + 1] = recon[s + 1]
                rgb[i * 3 + 2] = recon[s + 2]
            else:
                inv = 255 - a
                rgb[i * 3] = (recon[s] * a + 255 * inv) // 255
                rgb[i * 3 + 1] = (recon[s + 1] * a + 255 * inv) // 255
                rgb[i * 3 + 2] = (recon[s + 2] * a + 255 * inv) // 255
    elif color_type == 0:
        for i in range(width * height):
            v = recon[i]
            rgb[i * 3 : i * 3 + 3] = bytes((v, v, v))
    elif color_type == 4:
        for i in range(width * height):
            g, a = recon[i * 2], recon[i * 2 + 1]
            v = (g * a + 255 * (255 - a)) // 255
            rgb[i * 3 : i * 3 + 3] = bytes((v, v, v))
    elif color_type == 3:
        for i in range(width * height):
            r, g, b = palette[recon[i]]
            rgb[i * 3] = r
            rgb[i * 3 + 1] = g
            rgb[i * 3 + 2] = b
    return width, height, rgb


def encode_png_rgb(width: int, height: int, rgb: bytearray) -> bytes:
    """Pure-Python stdlib RGB PNG encoder."""
    def chunk(ctype: bytes, payload: bytes) -> bytes:
        return (
            struct.pack(">I", len(payload))
            + ctype
            + payload
            + struct.pack(">I", zlib.crc32(ctype + payload) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    raw = bytearray()
    stride = width * 3
    for y in range(height):
        raw.append(0)
        raw.extend(rgb[y * stride : (y + 1) * stride])
    idat = zlib.compress(bytes(raw), level=6)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


def resize_rgb_bilinear(
    sw: int, sh: int, src: bytearray, dw: int, dh: int
) -> bytearray:
    if sw == dw and sh == dh:
        return bytearray(src)
    dst = bytearray(dw * dh * 3)
    sx_scale = sw / float(dw)
    sy_scale = sh / float(dh)
    for y in range(dh):
        fy = (y + 0.5) * sy_scale - 0.5
        y0 = max(0, min(sh - 1, int(math.floor(fy))))
        y1 = min(sh - 1, y0 + 1)
        wy = max(0.0, min(1.0, fy - y0))
        iwy = 1.0 - wy
        r0 = y0 * sw * 3
        r1 = y1 * sw * 3
        out_row = y * dw * 3
        for x in range(dw):
            fx = (x + 0.5) * sx_scale - 0.5
            x0 = max(0, min(sw - 1, int(math.floor(fx))))
            x1 = min(sw - 1, x0 + 1)
            wx = max(0.0, min(1.0, fx - x0))
            iwx = 1.0 - wx
            p00 = r0 + x0 * 3
            p10 = r0 + x1 * 3
            p01 = r1 + x0 * 3
            p11 = r1 + x1 * 3
            o = out_row + x * 3
            for c in range(3):
                top = src[p00 + c] * iwx + src[p10 + c] * wx
                bot = src[p01 + c] * iwx + src[p11 + c] * wx
                dst[o + c] = int(round(top * iwy + bot * wy))
    return dst


def compute_metrics(
    w: int, h: int, gen: bytearray, ref: bytearray
) -> Dict[str, float]:
    n = w * h
    abs_sum = 0.0
    sq_sum = 0.0
    exact = 0
    within16 = 0
    fg_union = 0
    fg_inter = 0
    fg_within16 = 0
    fg_abs_sum = 0.0
    ref_ink = 0
    gen_ink = 0
    lg = [0.0] * n
    lr = [0.0] * n
    for i in range(n):
        o = i * 3
        gr, gg, gb = gen[o], gen[o + 1], gen[o + 2]
        rr, rg, rb = ref[o], ref[o + 1], ref[o + 2]
        dr = abs(gr - rr)
        dg = abs(gg - rg)
        db = abs(gb - rb)
        md = max(dr, dg, db)
        mean_d = (dr + dg + db) / 3.0
        abs_sum += mean_d
        sq_sum += (dr * dr + dg * dg + db * db) / 3.0
        if md == 0:
            exact += 1
        if md <= 16:
            within16 += 1
        y_g = 0.299 * gr + 0.587 * gg + 0.114 * gb
        y_r = 0.299 * rr + 0.587 * rg + 0.114 * rb
        lg[i] = y_g
        lr[i] = y_r
        gi = y_g < 240.0
        ri = y_r < 240.0
        if ri:
            ref_ink += 1
        if gi:
            gen_ink += 1
        if gi or ri:
            fg_union += 1
            fg_abs_sum += mean_d
            if md <= 16:
                fg_within16 += 1
        if gi and ri:
            fg_inter += 1

    c1 = (0.01 * 255.0) ** 2
    c2 = (0.03 * 255.0) ** 2
    win_sum = 0.0
    win_cnt = 0
    fg_win_sum = 0.0
    fg_win_cnt = 0
    for wy in range(0, h - 7, 8):
        for wx in range(0, w - 7, 8):
            sx = sy = 0.0
            has_fg = False
            for dy in range(8):
                base = (wy + dy) * w + wx
                for dx in range(8):
                    vx = lg[base + dx]
                    vy = lr[base + dx]
                    sx += vx
                    sy += vy
                    if vx < 240.0 or vy < 240.0:
                        has_fg = True
            mx = sx / 64.0
            my = sy / 64.0
            var_x = var_y = cov = 0.0
            for dy in range(8):
                base = (wy + dy) * w + wx
                for dx in range(8):
                    dxv = lg[base + dx] - mx
                    dyv = lr[base + dx] - my
                    var_x += dxv * dxv
                    var_y += dyv * dyv
                    cov += dxv * dyv
            var_x /= 63.0
            var_y /= 63.0
            cov /= 63.0
            den = (mx * mx + my * my + c1) * (var_x + var_y + c2)
            ssim = 1.0 if den <= 1e-12 else ((2.0 * mx * my + c1) * (2.0 * cov + c2)) / den
            win_sum += ssim
            win_cnt += 1
            if has_fg:
                fg_win_sum += ssim
                fg_win_cnt += 1

    return {
        "width": w,
        "height": h,
        "mae_rgb": round(abs_sum / max(1, n), 3),
        "rmse_rgb": round(math.sqrt(sq_sum / max(1, n)), 3),
        "exact_pct": round(exact * 100.0 / max(1, n), 3),
        "within16_pct": round(within16 * 100.0 / max(1, n), 3),
        "fg_within16_pct": round(fg_within16 * 100.0 / max(1, fg_union), 3) if fg_union else 100.0,
        "fg_mae_rgb": round(fg_abs_sum / max(1, fg_union), 3) if fg_union else 0.0,
        "ink_iou": round(fg_inter / float(fg_union), 4) if fg_union else 1.0,
        "ref_ink_px": ref_ink,
        "gen_ink_px": gen_ink,
        "window_ssim_8x8": round(win_sum / max(1, win_cnt), 4),
        "fg_window_ssim_8x8": round(fg_win_sum / max(1, fg_win_cnt), 4) if fg_win_cnt else 1.0,
    }


def make_triptych_png(
    w: int, h: int, ref: bytearray, gen: bytearray
) -> bytes:
    """Build [Reference Viewer | pgx2-raster Live | 4x Amplified Diff] PNG."""
    gap = 8
    out_w = w * 3 + gap * 2
    out = bytearray([220, 224, 230] * (out_w * h))
    for y in range(h):
        src_row = y * w * 3
        dst_row = y * out_w * 3
        out[dst_row : dst_row + w * 3] = ref[src_row : src_row + w * 3]
        g_off = dst_row + (w + gap) * 3
        out[g_off : g_off + w * 3] = gen[src_row : src_row + w * 3]
        d_off = dst_row + (w * 2 + gap * 2) * 3
        for x in range(w):
            s = src_row + x * 3
            dr = abs(gen[s] - ref[s])
            dg = abs(gen[s + 1] - ref[s + 1])
            db = abs(gen[s + 2] - ref[s + 2])
            d_o = d_off + x * 3
            out[d_o] = min(255, dr * 4)
            out[d_o + 1] = min(255, dg * 4)
            out[d_o + 2] = min(255, db * 4)
    return encode_png_rgb(out_w, h, out)


def extract_reference_png(pages_path: pathlib.Path, tmpdir: pathlib.Path, dpi: int) -> Optional[Tuple[str, pathlib.Path]]:
    """Extract reference viewer image from QuickLook/Preview.pdf, preview.jpg, or qlmanage."""
    pdf_path: Optional[pathlib.Path] = None
    jpg_path: Optional[pathlib.Path] = None
    if pages_path.is_dir():
        for cand in ["QuickLook/Preview.pdf", "preview.jpg", "QuickLook/Thumbnail.jpg"]:
            p = pages_path / cand
            if p.is_file():
                if p.suffix.lower() == ".pdf":
                    pdf_path = p
                else:
                    jpg_path = p
                break
    elif zipfile.is_zipfile(pages_path):
        with zipfile.ZipFile(pages_path) as zf:
            names = zf.namelist()
            for n in names:
                nl = n.lower()
                if nl.endswith("quicklook/preview.pdf"):
                    pdf_path = tmpdir / f"{pages_path.stem}_ref.pdf"
                    pdf_path.write_bytes(zf.read(n))
                    break
            if pdf_path is None:
                for n in names:
                    nl = n.lower()
                    if nl == "preview.jpg" or nl.endswith("/preview.jpg"):
                        jpg_path = tmpdir / f"{pages_path.stem}_ref.jpg"
                        jpg_path.write_bytes(zf.read(n))
                        break

    if pdf_path is not None and shutil.which("pdftoppm"):
        prefix = tmpdir / f"{pages_path.stem}_pdf"
        res = subprocess.run(
            ["pdftoppm", "-png", "-r", str(dpi), "-f", "1", "-l", "1", str(pdf_path), str(prefix)],
            capture_output=True,
            text=True,
        )
        if res.returncode == 0:
            cands = sorted(tmpdir.glob(f"{pages_path.stem}_pdf*.png"))
            if cands:
                return ("QuickLook/Preview.pdf", cands[0])

    if jpg_path is not None and shutil.which("sips"):
        out_png = tmpdir / f"{pages_path.stem}_ref.png"
        res = subprocess.run(
            ["sips", "-s", "format", "png", str(jpg_path), "--out", str(out_png)],
            capture_output=True,
            text=True,
        )
        if res.returncode == 0 and out_png.is_file():
            return ("preview.jpg", out_png)

    if shutil.which("qlmanage"):
        ql_dir = tmpdir / f"ql_{pages_path.stem}"
        ql_dir.mkdir(exist_ok=True)
        res = subprocess.run(
            ["qlmanage", "-t", "-s", "1200", "-o", str(ql_dir), str(pages_path)],
            capture_output=True,
            text=True,
        )
        if res.returncode == 0:
            cands = sorted(ql_dir.glob("*.png"))
            if cands:
                return ("qlmanage", cands[0])

    return None


def main() -> int:
    parser = argparse.ArgumentParser(description="External reference viewer visual parity verifier")
    parser.add_argument("--cli", required=True, help="Path to pgx2-cli binary")
    parser.add_argument("--fixtures", required=True, help="Directory of .pages fixtures")
    parser.add_argument("--out-dir", required=True, help="Output directory for renders, triptychs, and JSON report")
    parser.add_argument("--dpi", type=int, default=96, help="Render DPI (default: 96)")
    parser.add_argument("--min-ssim", type=float, default=0.0, help="Optional minimum mean 8x8 SSIM gate")
    parser.add_argument("--min-fg-ssim", type=float, default=0.0, help="Optional minimum mean foreground 8x8 SSIM gate")
    parser.add_argument("--min-ink-iou", type=float, default=0.0, help="Optional minimum mean InkIoU gate")
    parser.add_argument("--min-w16", type=float, default=0.0, help="Optional minimum mean within16_pct gate")
    parser.add_argument("--min-fg-w16", type=float, default=0.0, help="Optional minimum mean fg_within16_pct gate")
    parser.add_argument(
        "--allow-missing-oracle",
        action="store_true",
        help="Allow fixtures lacking a reference image instead of failing closed",
    )
    args = parser.parse_args()

    cli = pathlib.Path(args.cli)
    fixtures_dir = pathlib.Path(args.fixtures)
    out_dir = pathlib.Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    pages_files: List[pathlib.Path] = []
    for p in sorted(fixtures_dir.rglob("*.pages")):
        if "encrypted" in p.name.lower() or "pwd" in p.name.lower() or "synthetic" in p.parts:
            continue
        pages_files.append(p)

    results = []
    with tempfile.TemporaryDirectory(prefix="pgx2_vparity_") as tmp:
        tmpdir = pathlib.Path(tmp)
        for pf in pages_files:
            rel_name = pf.relative_to(fixtures_dir).as_posix().replace("/", "__")
            stem = rel_name.removesuffix(".pages")
            gen_png = out_dir / f"{stem}_pgx2.png"
            cmd = [str(cli), "render-png", str(pf), str(gen_png), "--dpi", str(args.dpi)]
            proc = subprocess.run(cmd, capture_output=True, text=True)
            if proc.returncode != 0 or not gen_png.is_file():
                results.append({
                    "fixture": pf.relative_to(fixtures_dir).as_posix(),
                    "status": "RENDER_ERROR",
                    "stderr": proc.stderr.strip(),
                })
                continue

            ref_info = extract_reference_png(pf, tmpdir, args.dpi)
            if ref_info is None:
                results.append({
                    "fixture": pf.relative_to(fixtures_dir).as_posix(),
                    "status": "NO_REFERENCE_ORACLE",
                })
                continue

            oracle_kind, ref_png = ref_info
            gw, gh, gen_rgb = decode_png_rgb(gen_png.read_bytes())
            rw, rh, ref_rgb = decode_png_rgb(ref_png.read_bytes())
            ref_aligned = resize_rgb_bilinear(rw, rh, ref_rgb, gw, gh)
            metrics = compute_metrics(gw, gh, gen_rgb, ref_aligned)
            trip_path = out_dir / f"{stem}_comparison.png"
            trip_path.write_bytes(make_triptych_png(gw, gh, ref_aligned, gen_rgb))
            entry = {
                "fixture": pf.relative_to(fixtures_dir).as_posix(),
                "status": "OK",
                "oracle": oracle_kind,
                "gen_png": gen_png.name,
                "comparison_png": trip_path.name,
                **metrics,
            }
            results.append(entry)
            print(
                f"{entry['fixture']:42s} oracle={oracle_kind:12s} "
                f"SSIM8={entry['window_ssim_8x8']:.4f} fgSSIM8={entry['fg_window_ssim_8x8']:.4f} "
                f"w16={entry['within16_pct']:6.2f}% fg_w16={entry['fg_within16_pct']:6.2f}% "
                f"MAE={entry['mae_rgb']:5.2f} InkIoU={entry['ink_iou']:.4f} "
                f"ink=({entry['gen_ink_px']}/{entry['ref_ink_px']})"
            )

    ok_items = [r for r in results if r.get("status") == "OK"]
    render_errors = [r for r in results if r.get("status") == "RENDER_ERROR"]
    no_reference_oracles = [r for r in results if r.get("status") == "NO_REFERENCE_ORACLE"]
    summary = {
        "fixtures_discovered": len(pages_files),
        "fixtures_checked": len(ok_items),
        "render_errors": len(render_errors),
        "no_reference_oracles": len(no_reference_oracles),
        "dpi": args.dpi,
        "mean_window_ssim_8x8": round(sum(r["window_ssim_8x8"] for r in ok_items) / max(1, len(ok_items)), 4),
        "mean_fg_window_ssim_8x8": round(sum(r["fg_window_ssim_8x8"] for r in ok_items) / max(1, len(ok_items)), 4),
        "mean_within16_pct": round(sum(r["within16_pct"] for r in ok_items) / max(1, len(ok_items)), 3),
        "mean_fg_within16_pct": round(sum(r["fg_within16_pct"] for r in ok_items) / max(1, len(ok_items)), 3),
        "mean_mae_rgb": round(sum(r["mae_rgb"] for r in ok_items) / max(1, len(ok_items)), 3),
        "mean_ink_iou": round(sum(r["ink_iou"] for r in ok_items) / max(1, len(ok_items)), 4),
        "results": results,
    }
    report_path = out_dir / "visual_parity_report.json"
    report_path.write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print(
        f"\nSUMMARY discovered={summary['fixtures_discovered']} fixtures={summary['fixtures_checked']} "
        f"render_errors={summary['render_errors']} no_reference_oracles={summary['no_reference_oracles']} "
        f"mean_SSIM8={summary['mean_window_ssim_8x8']:.4f} "
        f"mean_fgSSIM8={summary['mean_fg_window_ssim_8x8']:.4f} "
        f"mean_w16={summary['mean_within16_pct']:.2f}% "
        f"mean_fg_w16={summary['mean_fg_within16_pct']:.2f}% "
        f"mean_MAE={summary['mean_mae_rgb']:.2f} "
        f"mean_InkIoU={summary['mean_ink_iou']:.4f}"
    )
    failed = False
    if render_errors:
        for err in render_errors:
            print(
                f"FAIL: RENDER_ERROR on {err['fixture']}: {err.get('stderr', '')}",
                file=sys.stderr,
            )
        failed = True
    if no_reference_oracles and not args.allow_missing_oracle:
        for miss in no_reference_oracles:
            print(
                f"FAIL: NO_REFERENCE_ORACLE on {miss['fixture']} (no embedded preview or QuickLook oracle)",
                file=sys.stderr,
            )
        failed = True
    if not ok_items:
        print("FAIL: zero fixtures successfully compared", file=sys.stderr)
        failed = True
    if args.min_ssim > 0.0 and summary["mean_window_ssim_8x8"] < args.min_ssim:
        print(f"FAIL: mean_window_ssim_8x8 {summary['mean_window_ssim_8x8']} < {args.min_ssim}", file=sys.stderr)
        failed = True
    if args.min_fg_ssim > 0.0 and summary["mean_fg_window_ssim_8x8"] < args.min_fg_ssim:
        print(f"FAIL: mean_fg_window_ssim_8x8 {summary['mean_fg_window_ssim_8x8']} < {args.min_fg_ssim}", file=sys.stderr)
        failed = True
    if args.min_ink_iou > 0.0 and summary["mean_ink_iou"] < args.min_ink_iou:
        print(f"FAIL: mean_ink_iou {summary['mean_ink_iou']} < {args.min_ink_iou}", file=sys.stderr)
        failed = True
    if args.min_w16 > 0.0 and summary["mean_within16_pct"] < args.min_w16:
        print(f"FAIL: mean_within16_pct {summary['mean_within16_pct']} < {args.min_w16}", file=sys.stderr)
        failed = True
    if args.min_fg_w16 > 0.0 and summary["mean_fg_within16_pct"] < args.min_fg_w16:
        print(f"FAIL: mean_fg_within16_pct {summary['mean_fg_within16_pct']} < {args.min_fg_w16}", file=sys.stderr)
        failed = True
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
