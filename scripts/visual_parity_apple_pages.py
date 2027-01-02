#!/usr/bin/env python3
"""External multi-page visual parity verifier: compares live pgx2-raster PNG output
directly against reference viewer renders (all pages of QuickLook/Preview.pdf,
embedded preview.jpg / QuickLook/Thumbnail.jpg, or macOS qlmanage output).

Enforces:
- Absolute physical page-size assertions at one fixed global DPI (`--dpi 96`):
  compares both `pgx2-cli render-png` physical dimensions (`px * 72 / dpi`) and
  `pgx2-cli export-pdf` `pdfinfo` MediaBox/CropBox directly against independent
  archive physical page dimensions (`sl:slprint-info` / `TP.DocumentArchive`)
  within <= 2.0pt on both width and height (NEVER normalizes away size errors
  using pgx2 output height).
- ZERO bilinear resizing: exact pixel comparison within <= 2px rounding pad/crop.
- Expanded page-count gates: 100% exact page-count match across all multi-page
  `QuickLook/Preview.pdf` oracles PLUS explicit accounting and
  `Metadata/Properties.plist` (`isMultiPage`) consistency checks for single-image
  thumbnail fixtures.
- Platform-aware (`linux` / `macos`) per-document and per-page quality ratchets
  against committed `docs/visual-baseline.json`, plus a monotonic baseline guard
  on `--write-baseline` that refuses to drop fixtures or lower baselines unless
  `--allow-regression --reason "..."` is explicitly provided.
- Distinctness verification across header/footer/footnote/comment Tika variants.

Zero third-party Python dependencies (stdlib only).
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import math
import pathlib
import plistlib
import shutil
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile
import zlib
from typing import Any, Dict, List, Optional, Tuple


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
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", idat)
        + chunk(b"IEND", b"")
    )


def _unsnappy_raw(src: bytes) -> bytes:
    i = 0
    n = len(src)
    shift = 0
    while i < n:
        b = src[i]
        i += 1
        if not (b & 0x80):
            break
        shift += 7
    out = bytearray()
    while i < n:
        tag = src[i]
        i += 1
        t = tag & 3
        if t == 0:
            lit_len = tag >> 2
            if lit_len < 60:
                lit_len += 1
            else:
                nb = lit_len - 59
                lit_len = int.from_bytes(src[i : i + nb], "little") + 1
                i += nb
            out.extend(src[i : i + lit_len])
            i += lit_len
        else:
            if t == 1:
                copy_len = ((tag >> 2) & 7) + 4
                off = ((tag & 0xE0) << 3) | src[i]
                i += 1
            elif t == 2:
                copy_len = (tag >> 2) + 1
                off = int.from_bytes(src[i : i + 2], "little")
                i += 2
            else:
                copy_len = (tag >> 2) + 1
                off = int.from_bytes(src[i : i + 4], "little")
                i += 4
            for _ in range(copy_len):
                out.append(out[-off])
    return bytes(out)


def _read_iwa_stream(data: bytes) -> bytes:
    out = bytearray()
    i = 0
    while i + 4 <= len(data):
        ctype = data[i]
        clen = data[i + 1] | (data[i + 2] << 8) | (data[i + 3] << 16)
        i += 4
        chunk = data[i : i + clen]
        i += clen
        if ctype == 0:
            out.extend(_unsnappy_raw(chunk))
        elif ctype == 1:
            out.extend(chunk)
    return bytes(out)


def _parse_pb_fields(buf: bytes) -> List[Tuple[int, int, Any]]:
    i = 0
    n = len(buf)
    res: List[Tuple[int, int, Any]] = []
    while i < n:
        tag = 0
        shift = 0
        while i < n:
            b = buf[i]
            i += 1
            tag |= (b & 0x7F) << shift
            if not (b & 0x80):
                break
            shift += 7
        fn = tag >> 3
        wt = tag & 7
        if wt == 0:
            val = 0
            shift = 0
            while i < n:
                b = buf[i]
                i += 1
                val |= (b & 0x7F) << shift
                if not (b & 0x80):
                    break
                shift += 7
            res.append((fn, wt, val))
        elif wt == 1:
            res.append((fn, wt, buf[i : i + 8]))
            i += 8
        elif wt == 2:
            mlen = 0
            shift = 0
            while i < n:
                b = buf[i]
                i += 1
                mlen |= (b & 0x7F) << shift
                if not (b & 0x80):
                    break
                shift += 7
            res.append((fn, wt, buf[i : i + mlen]))
            i += mlen
        elif wt == 5:
            res.append((fn, wt, buf[i : i + 4]))
            i += 4
        else:
            break
    return res


def _read_archive_member(pages_path: pathlib.Path, rel_path: str) -> Optional[bytes]:
    if pages_path.is_dir():
        p = pages_path / rel_path
        return p.read_bytes() if p.is_file() else None
    if zipfile.is_zipfile(pages_path):
        target = rel_path.lower()
        with zipfile.ZipFile(pages_path) as zf:
            for name in zf.namelist():
                nl = name.lower()
                if nl == target or nl.endswith("/" + target):
                    return zf.read(name)
    return None


def read_archive_physical_page_size_pt(
    pages_path: pathlib.Path,
) -> Optional[Tuple[float, float, str]]:
    """Independently read physical page dimensions (width_pt, height_pt, source) from the archive."""
    xml_bytes = _read_archive_member(pages_path, "index.xml")
    if xml_bytes is None:
        gz_bytes = _read_archive_member(pages_path, "index.xml.gz")
        if gz_bytes is not None:
            xml_bytes = gzip.decompress(gz_bytes)
    if xml_bytes is not None:
        root = ET.fromstring(xml_bytes)
        width_pt: Optional[float] = None
        height_pt: Optional[float] = None
        for elem in root.iter():
            tag = elem.tag.split("}")[-1]
            if tag in ("slprint-info", "print-info", "document"):
                for k, v in elem.attrib.items():
                    if k.endswith("page-width") and width_pt is None:
                        width_pt = float(v)
                    elif k.endswith("page-height") and height_pt is None:
                        height_pt = float(v)
            if width_pt is not None and height_pt is not None:
                return (round(width_pt, 2), round(height_pt, 2), "index.xml:slprint-info")
        return None

    doc_iwa = _read_archive_member(pages_path, "Index/Document.iwa")
    if doc_iwa is not None:
        raw = _read_iwa_stream(doc_iwa)
        i = 0
        while i < len(raw):
            hl = 0
            shift = 0
            while i < len(raw):
                b = raw[i]
                i += 1
                hl |= (b & 0x7F) << shift
                if not (b & 0x80):
                    break
                shift += 7
            hdr = _parse_pb_fields(raw[i : i + hl])
            i += hl
            for fn, wt, val in hdr:
                if fn != 2 or wt != 2:
                    continue
                inf = _parse_pb_fields(val)
                tp = next((v for k, _, v in inf if k == 1), 0)
                ln = next((v for k, _, v in inf if k == 3), 0)
                payload = raw[i : i + ln]
                i += ln
                if tp == 10000:
                    fs = _parse_pb_fields(payload)
                    w = next(
                        (
                            struct.unpack("<f", v)[0]
                            for k, wtype, v in fs
                            if k == 30 and wtype == 5
                        ),
                        None,
                    )
                    h = next(
                        (
                            struct.unpack("<f", v)[0]
                            for k, wtype, v in fs
                            if k == 31 and wtype == 5
                        ),
                        None,
                    )
                    if w is not None and h is not None and w > 10.0 and h > 10.0:
                        return (round(w, 2), round(h, 2), "Index/Document.iwa:TP.DocumentArchive")
    return None


def read_plist_is_multipage(pages_path: pathlib.Path) -> Optional[bool]:
    """Read Metadata/Properties.plist `isMultiPage` when present in IWA archives."""
    plist_bytes = _read_archive_member(pages_path, "Metadata/Properties.plist")
    if not plist_bytes:
        return None
    try:
        data = plistlib.loads(plist_bytes)
        val = data.get("isMultiPage")
        if isinstance(val, bool):
            return val
    except Exception:
        return None
    return None


def align_exact_pad_crop(
    gw: int,
    gh: int,
    gen: bytearray,
    rw: int,
    rh: int,
    ref: bytearray,
    max_delta_px: int = 2,
) -> Tuple[int, int, bytearray, bytearray, int]:
    """Align two images strictly by <= max_delta_px edge pad/crop (ZERO resampling)."""
    dx = abs(gw - rw)
    dy = abs(gh - rh)
    max_d = max(dx, dy)
    if max_d > max_delta_px:
        raise ValueError(
            f"dimension mismatch exceeds {max_delta_px}px tolerance without resampling: "
            f"gen={gw}x{gh} vs ref={rw}x{rh}"
        )
    if gw == rw and gh == rh:
        return gw, gh, gen, ref, 0
    tw, th = rw, rh
    aligned = bytearray([255] * (tw * th * 3))
    copy_w = min(gw, tw)
    copy_h = min(gh, th)
    src_stride = gw * 3
    dst_stride = tw * 3
    row_bytes = copy_w * 3
    for y in range(copy_h):
        s_off = y * src_stride
        d_off = y * dst_stride
        aligned[d_off : d_off + row_bytes] = gen[s_off : s_off + row_bytes]
    return tw, th, aligned, ref, max_d


def compute_fixture_content_digest(pages_path: pathlib.Path) -> str:
    """Compute a deterministic content digest independent of zip vs directory bundle packaging."""
    h = hashlib.sha256()
    if pages_path.is_dir():
        for p in sorted(pages_path.rglob("*")):
            if p.is_file():
                rel = p.relative_to(pages_path).as_posix()
                h.update(rel.encode("utf-8"))
                h.update(b"\x00")
                h.update(hashlib.sha256(p.read_bytes()).digest())
    elif zipfile.is_zipfile(pages_path):
        with zipfile.ZipFile(pages_path) as zf:
            for name in sorted(zf.namelist()):
                if name.endswith("/"):
                    continue
                h.update(name.encode("utf-8"))
                h.update(b"\x00")
                h.update(hashlib.sha256(zf.read(name)).digest())
    else:
        h.update(pages_path.read_bytes())
    return h.hexdigest()[:16]


TILE_GRID_ROWS = 4
TILE_GRID_COLS = 4

_SRGB_TO_LIN: Tuple[float, ...] = tuple(
    (c / 255.0) / 12.92
    if (c / 255.0) <= 0.04045
    else (((c / 255.0) + 0.055) / 1.055) ** 2.4
    for c in range(256)
)
_XYZ_XR: Tuple[float, ...] = tuple(0.4124564 * v / 0.95047 for v in _SRGB_TO_LIN)
_XYZ_XG: Tuple[float, ...] = tuple(0.3575761 * v / 0.95047 for v in _SRGB_TO_LIN)
_XYZ_XB: Tuple[float, ...] = tuple(0.1804375 * v / 0.95047 for v in _SRGB_TO_LIN)
_XYZ_YR: Tuple[float, ...] = tuple(0.2126729 * v for v in _SRGB_TO_LIN)
_XYZ_YG: Tuple[float, ...] = tuple(0.7151522 * v for v in _SRGB_TO_LIN)
_XYZ_YB: Tuple[float, ...] = tuple(0.0721750 * v for v in _SRGB_TO_LIN)
_XYZ_ZR: Tuple[float, ...] = tuple(0.0193339 * v / 1.08883 for v in _SRGB_TO_LIN)
_XYZ_ZG: Tuple[float, ...] = tuple(0.1191920 * v / 1.08883 for v in _SRGB_TO_LIN)
_XYZ_ZB: Tuple[float, ...] = tuple(0.9503041 * v / 1.08883 for v in _SRGB_TO_LIN)
_LAB_EPSILON = 216.0 / 24389.0
_LAB_KAPPA_SCALE = 841.0 / 108.0
_LAB_OFFSET = 4.0 / 29.0
_ONE_THIRD = 1.0 / 3.0


def rgb_to_cielab_d65(r: int, g: int, b: int) -> Tuple[float, float, float]:
    """Convert 8-bit sRGB to CIE L*a*b* (D65 2-degree observer, IEC 61966-2-1)."""
    xr = _XYZ_XR[r] + _XYZ_XG[g] + _XYZ_XB[b]
    yr = _XYZ_YR[r] + _XYZ_YG[g] + _XYZ_YB[b]
    zr = _XYZ_ZR[r] + _XYZ_ZG[g] + _XYZ_ZB[b]
    fx = xr ** _ONE_THIRD if xr > _LAB_EPSILON else _LAB_KAPPA_SCALE * xr + _LAB_OFFSET
    fy = yr ** _ONE_THIRD if yr > _LAB_EPSILON else _LAB_KAPPA_SCALE * yr + _LAB_OFFSET
    fz = zr ** _ONE_THIRD if zr > _LAB_EPSILON else _LAB_KAPPA_SCALE * zr + _LAB_OFFSET
    return (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))


def is_pastel_foreground(r: int, g: int, b: int) -> bool:
    """Extended foreground mask capturing faint pastel fills (#F8F9FB, #F1F5F9) and gridlines."""
    hi = r if r >= g else g
    if b > hi:
        hi = b
    if hi < 252:
        return True
    lo = r if r <= g else g
    if b < lo:
        lo = b
    return (hi - lo) > 4


def compute_metrics(
    w: int, h: int, gen: bytearray, ref: bytearray
) -> Dict[str, Any]:
    n = w * h
    abs_sum = 0.0
    sq_sum = 0.0
    exact = 0
    within16 = 0
    fg_union = 0
    fg_inter = 0
    fg_exact = 0
    fg_within16 = 0
    fg_abs_sum = 0.0
    ref_ink = 0
    gen_ink = 0
    de_sum = 0.0
    fg_de_sum = 0.0
    pastel_fg_union = 0
    pastel_fg_inter = 0
    pastel_fg_within16 = 0
    pastel_fg_de_sum = 0.0
    pastel_ref_ink = 0
    pastel_gen_ink = 0
    tile_count = TILE_GRID_ROWS * TILE_GRID_COLS
    tile_px = [0] * tile_count
    tile_de_sum = [0.0] * tile_count
    tile_win_sum = [0.0] * tile_count
    tile_win_cnt = [0] * tile_count
    tx_by_x = [
        min(TILE_GRID_COLS - 1, (x * TILE_GRID_COLS) // max(1, w)) for x in range(w)
    ]
    ty_by_y = [
        min(TILE_GRID_ROWS - 1, (y * TILE_GRID_ROWS) // max(1, h)) for y in range(h)
    ]
    lab_cache: Dict[int, Tuple[float, float, float]] = {}
    xr_t, xg_t, xb_t = _XYZ_XR, _XYZ_XG, _XYZ_XB
    yr_t, yg_t, yb_t = _XYZ_YR, _XYZ_YG, _XYZ_YB
    zr_t, zg_t, zb_t = _XYZ_ZR, _XYZ_ZG, _XYZ_ZB
    eps = _LAB_EPSILON
    kscale = _LAB_KAPPA_SCALE
    loff = _LAB_OFFSET
    ot = _ONE_THIRD
    lg = [0.0] * n
    lr = [0.0] * n
    for y in range(h):
        ty_base = ty_by_y[y] * TILE_GRID_COLS
        row_i = y * w
        for x in range(w):
            i = row_i + x
            o = i * 3
            gr, gg, gb = gen[o], gen[o + 1], gen[o + 2]
            rr, rg, rb = ref[o], ref[o + 1], ref[o + 2]
            tid = ty_base + tx_by_x[x]
            tile_px[tid] += 1
            if gr == rr and gg == rg and gb == rb:
                exact += 1
                within16 += 1
                if gr == 255 and gg == 255 and gb == 255:
                    lg[i] = 255.0
                    lr[i] = 255.0
                    continue
                y_g = 0.299 * gr + 0.587 * gg + 0.114 * gb
                lg[i] = y_g
                lr[i] = y_g
                if y_g < 240.0:
                    ref_ink += 1
                    gen_ink += 1
                    fg_union += 1
                    fg_inter += 1
                    fg_exact += 1
                    fg_within16 += 1
                g_hi = gr if gr >= gg else gg
                if gb > g_hi:
                    g_hi = gb
                if g_hi < 252:
                    pgi = True
                else:
                    g_lo = gr if gr <= gg else gg
                    if gb < g_lo:
                        g_lo = gb
                    pgi = (g_hi - g_lo) > 4
                if pgi:
                    pastel_ref_ink += 1
                    pastel_gen_ink += 1
                    pastel_fg_union += 1
                    pastel_fg_inter += 1
                    pastel_fg_within16 += 1
                continue

            dr = abs(gr - rr)
            dg = abs(gg - rg)
            db = abs(gb - rb)
            md = dr if dr >= dg else dg
            if db > md:
                md = db
            mean_d = (dr + dg + db) / 3.0
            abs_sum += mean_d
            sq_sum += (dr * dr + dg * dg + db * db) / 3.0
            gk = (gr << 16) | (gg << 8) | gb
            glab = lab_cache.get(gk)
            if glab is None:
                xr = xr_t[gr] + xg_t[gg] + xb_t[gb]
                yr = yr_t[gr] + yg_t[gg] + yb_t[gb]
                zr = zr_t[gr] + zg_t[gg] + zb_t[gb]
                fx = xr ** ot if xr > eps else kscale * xr + loff
                fy = yr ** ot if yr > eps else kscale * yr + loff
                fz = zr ** ot if zr > eps else kscale * zr + loff
                glab = (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
                if len(lab_cache) < 8192:
                    lab_cache[gk] = glab
            rk = (rr << 16) | (rg << 8) | rb
            rlab = lab_cache.get(rk)
            if rlab is None:
                xr = xr_t[rr] + xg_t[rg] + xb_t[rb]
                yr = yr_t[rr] + yg_t[rg] + yb_t[rb]
                zr = zr_t[rr] + zg_t[rg] + zb_t[rb]
                fx = xr ** ot if xr > eps else kscale * xr + loff
                fy = yr ** ot if yr > eps else kscale * yr + loff
                fz = zr ** ot if zr > eps else kscale * zr + loff
                rlab = (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
                if len(lab_cache) < 8192:
                    lab_cache[rk] = rlab
            dl = glab[0] - rlab[0]
            da = glab[1] - rlab[1]
            db_lab = glab[2] - rlab[2]
            de = math.sqrt(dl * dl + da * da + db_lab * db_lab)
            de_sum += de
            tile_de_sum[tid] += de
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
                fg_de_sum += de
                if md <= 16:
                    fg_within16 += 1
            if gi and ri:
                fg_inter += 1

            g_hi = gr if gr >= gg else gg
            if gb > g_hi:
                g_hi = gb
            if g_hi < 252:
                pgi = True
            else:
                g_lo = gr if gr <= gg else gg
                if gb < g_lo:
                    g_lo = gb
                pgi = (g_hi - g_lo) > 4

            r_hi = rr if rr >= rg else rg
            if rb > r_hi:
                r_hi = rb
            if r_hi < 252:
                pri = True
            else:
                r_lo = rr if rr <= rg else rg
                if rb < r_lo:
                    r_lo = rb
                pri = (r_hi - r_lo) > 4

            if pri:
                pastel_ref_ink += 1
            if pgi:
                pastel_gen_ink += 1
            if pgi or pri:
                pastel_fg_union += 1
                pastel_fg_de_sum += de
                if md <= 16:
                    pastel_fg_within16 += 1
            if pgi and pri:
                pastel_fg_inter += 1

    c1 = (0.01 * 255.0) ** 2
    c2 = (0.03 * 255.0) ** 2
    win_sum = 0.0
    win_cnt = 0
    fg_win_sum = 0.0
    fg_win_cnt = 0
    for wy in range(0, h - 7, 8):
        wty = min(TILE_GRID_ROWS - 1, ((wy + 4) * TILE_GRID_ROWS) // max(1, h))
        wty_base = wty * TILE_GRID_COLS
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
            ssim = (
                1.0
                if den <= 1e-12
                else ((2.0 * mx * my + c1) * (2.0 * cov + c2)) / den
            )
            win_sum += ssim
            win_cnt += 1
            wtid = wty_base + min(
                TILE_GRID_COLS - 1, ((wx + 4) * TILE_GRID_COLS) // max(1, w)
            )
            tile_win_sum[wtid] += ssim
            tile_win_cnt[wtid] += 1
            if has_fg:
                fg_win_sum += ssim
                fg_win_cnt += 1

    worst_tile_ssim = 1.0
    worst_tile_ssim_rc = [0, 0]
    has_any_tile_win = False
    for tid in range(tile_count):
        cnt = tile_win_cnt[tid]
        if cnt > 0:
            t_ssim = tile_win_sum[tid] / cnt
            if not has_any_tile_win or t_ssim < worst_tile_ssim:
                has_any_tile_win = True
                worst_tile_ssim = t_ssim
                worst_tile_ssim_rc = [tid // TILE_GRID_COLS, tid % TILE_GRID_COLS]

    worst_tile_de = 0.0
    worst_tile_de_rc = [0, 0]
    for tid in range(tile_count):
        px = tile_px[tid]
        if px > 0:
            t_de = tile_de_sum[tid] / px
            if t_de > worst_tile_de:
                worst_tile_de = t_de
                worst_tile_de_rc = [tid // TILE_GRID_COLS, tid % TILE_GRID_COLS]

    return {
        "width": w,
        "height": h,
        "mae_rgb": round(abs_sum / max(1, n), 3),
        "rmse_rgb": round(math.sqrt(sq_sum / max(1, n)), 3),
        "exact_pct": round(exact * 100.0 / max(1, n), 3),
        "fg_exact_pct": round(fg_exact * 100.0 / max(1, fg_union), 3)
        if fg_union
        else 100.0,
        "within16_pct": round(within16 * 100.0 / max(1, n), 3),
        "fg_within16_pct": round(fg_within16 * 100.0 / max(1, fg_union), 3)
        if fg_union
        else 100.0,
        "fg_mae_rgb": round(fg_abs_sum / max(1, fg_union), 3) if fg_union else 0.0,
        "ink_iou": round(fg_inter / float(fg_union), 4) if fg_union else 1.0,
        "ref_ink_px": ref_ink,
        "gen_ink_px": gen_ink,
        "window_ssim_8x8": round(win_sum / max(1, win_cnt), 4),
        "fg_window_ssim_8x8": round(fg_win_sum / max(1, fg_win_cnt), 4)
        if fg_win_cnt
        else 1.0,
        "delta_e_76": round(de_sum / max(1, n), 3),
        "fg_delta_e": round(fg_de_sum / max(1, fg_union), 3) if fg_union else 0.0,
        "pastel_fg_iou": round(pastel_fg_inter / float(pastel_fg_union), 4)
        if pastel_fg_union
        else 1.0,
        "pastel_fg_w16": round(
            pastel_fg_within16 * 100.0 / max(1, pastel_fg_union), 3
        )
        if pastel_fg_union
        else 100.0,
        "pastel_fg_delta_e": round(
            pastel_fg_de_sum / max(1, pastel_fg_union), 3
        )
        if pastel_fg_union
        else 0.0,
        "pastel_ref_ink_px": pastel_ref_ink,
        "pastel_gen_ink_px": pastel_gen_ink,
        "worst_tile_ssim8": round(worst_tile_ssim, 4),
        "worst_tile_ssim8_rc": worst_tile_ssim_rc,
        "worst_tile_delta_e": round(worst_tile_de, 3),
        "worst_tile_delta_e_rc": worst_tile_de_rc,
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


def read_pdf_page_size_pt(pdf_path: pathlib.Path) -> Optional[Tuple[float, float]]:
    if not shutil.which("pdfinfo"):
        return None
    proc = subprocess.run(["pdfinfo", str(pdf_path)], capture_output=True, text=True)
    if proc.returncode != 0:
        return None
    for line in proc.stdout.splitlines():
        if line.startswith("Page size:"):
            parts = line.split(":", 1)[1].strip().split()
            if len(parts) >= 3 and parts[1] == "x":
                try:
                    return (float(parts[0]), float(parts[2]))
                except ValueError:
                    return None
    return None


SRGB_ICC_PROFILE_MACOS = "/System/Library/ColorSync/Profiles/sRGB Profile.icc"

COREGRAPHICS_PDF_RASTER_SWIFT = r"""
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
guard args.count >= 4 else {
    fputs("usage: cg_pdf_raster <input.pdf> <out-prefix> <dpi>\n", stderr)
    exit(2)
}
let pdfUrl = URL(fileURLWithPath: args[1])
let outPrefix = args[2]
guard let dpi = Double(args[3]), dpi > 0.0 else {
    fputs("invalid dpi\n", stderr)
    exit(2)
}
guard let doc = CGPDFDocument(pdfUrl as CFURL) else {
    fputs("failed to open PDF\n", stderr)
    exit(1)
}
guard let cs = CGColorSpace(name: CGColorSpace.sRGB) else {
    fputs("failed to create sRGB colorspace\n", stderr)
    exit(1)
}
let scale = dpi / 72.0
for pageNum in 1...doc.numberOfPages {
    guard let page = doc.page(at: pageNum) else { continue }
    let box = page.getBoxRect(.mediaBox)
    let w = max(1, Int((box.width * scale).rounded()))
    let h = max(1, Int((box.height * scale).rounded()))
    guard let ctx = CGContext(
        data: nil,
        width: w,
        height: h,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        fputs("failed to allocate CGContext\n", stderr)
        exit(1)
    }
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)
    ctx.setAllowsFontSmoothing(true)
    ctx.setShouldSmoothFonts(true)
    ctx.interpolationQuality = .high
    ctx.setFillColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
    ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
    ctx.scaleBy(x: CGFloat(w) / box.width, y: CGFloat(h) / box.height)
    ctx.translateBy(x: -box.origin.x, y: -box.origin.y)
    ctx.drawPDFPage(page)
    guard let img = ctx.makeImage() else {
        fputs("failed to materialize CGImage\n", stderr)
        exit(1)
    }
    let outPath = String(format: "%@-%03d.png", outPrefix, pageNum)
    let outUrl = URL(fileURLWithPath: outPath)
    guard let dest = CGImageDestinationCreateWithURL(
        outUrl as CFURL,
        UTType.png.identifier as CFString,
        1,
        nil
    ) else {
        fputs("failed to create PNG destination\n", stderr)
        exit(1)
    }
    CGImageDestinationAddImage(dest, img, nil)
    if !CGImageDestinationFinalize(dest) {
        fputs("failed to finalize PNG destination\n", stderr)
        exit(1)
    }
}
"""


def compile_coregraphics_pdf_rasterizer(tmpdir: pathlib.Path) -> pathlib.Path:
    """Compile the macOS CoreGraphics/Quartz PDF-to-PNG rasterizer helper once per run."""
    if sys.platform != "darwin":
        raise RuntimeError("--pdf-engine coregraphics requires macOS (Darwin)")
    swiftc = shutil.which("swiftc")
    if not swiftc:
        raise RuntimeError("--pdf-engine coregraphics requires macOS swiftc")
    src_path = tmpdir / "cg_pdf_raster.swift"
    bin_path = tmpdir / "cg_pdf_raster"
    src_path.write_text(COREGRAPHICS_PDF_RASTER_SWIFT, encoding="utf-8")
    res = subprocess.run(
        [swiftc, "-O", str(src_path), "-o", str(bin_path)],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0 or not bin_path.is_file():
        raise RuntimeError(f"failed to compile CoreGraphics PDF rasterizer: {res.stderr.strip()}")
    return bin_path


def normalize_png_to_srgb_inplace(png_path: pathlib.Path) -> None:
    """Convert an existing PNG (e.g. Display P3 qlmanage thumbnail) to sRGB when possible."""
    if shutil.which("sips") and pathlib.Path(SRGB_ICC_PROFILE_MACOS).is_file():
        subprocess.run(
            ["sips", "-m", SRGB_ICC_PROFILE_MACOS, str(png_path), "--out", str(png_path)],
            capture_output=True,
            text=True,
        )


def convert_jpg_to_png(
    jpg_path: pathlib.Path, out_png: pathlib.Path, srgb_convert: bool = False
) -> bool:
    """Convert embedded JPEG preview to PNG using available OS tools (sips/convert/ffmpeg/PIL)."""
    if shutil.which("sips"):
        cmd = ["sips"]
        if srgb_convert and pathlib.Path(SRGB_ICC_PROFILE_MACOS).is_file():
            cmd.extend(["-m", SRGB_ICC_PROFILE_MACOS])
        cmd.extend(["-s", "format", "png", str(jpg_path), "--out", str(out_png)])
        res = subprocess.run(cmd, capture_output=True, text=True)
        if res.returncode == 0 and out_png.is_file():
            return True
    if shutil.which("convert"):
        cmd = ["convert", str(jpg_path)]
        if srgb_convert:
            cmd.extend(["-colorspace", "sRGB"])
        cmd.append(str(out_png))
        res = subprocess.run(cmd, capture_output=True, text=True)
        if res.returncode == 0 and out_png.is_file():
            return True
    if shutil.which("ffmpeg"):
        res = subprocess.run(
            ["ffmpeg", "-y", "-loglevel", "error", "-i", str(jpg_path), str(out_png)],
            capture_output=True,
            text=True,
        )
        if res.returncode == 0 and out_png.is_file():
            return True
    try:
        from PIL import Image  # type: ignore

        with Image.open(jpg_path) as im:
            out_im = im
            if srgb_convert and im.info.get("icc_profile"):
                try:
                    import io
                    from PIL import ImageCms  # type: ignore

                    src_prof = ImageCms.ImageCmsProfile(io.BytesIO(im.info["icc_profile"]))
                    dst_prof = ImageCms.createProfile("sRGB")
                    out_im = ImageCms.profileToProfile(im, src_prof, dst_prof, outputMode="RGB")
                except Exception:
                    out_im = im.convert("RGB")
            else:
                out_im = im.convert("RGB")
            out_im.save(out_png, format="PNG")
        return out_png.is_file()
    except Exception:
        return False


def extract_reference_pages(
    pages_path: pathlib.Path,
    tmpdir: pathlib.Path,
    dpi: int,
    ref_phys_pt: Optional[Tuple[float, float, str]],
    use_qlmanage: bool = True,
    srgb_convert: bool = False,
    pdf_engine: str = "poppler",
    cg_pdf_bin: Optional[pathlib.Path] = None,
) -> Optional[Tuple[str, List[pathlib.Path], Optional[Tuple[float, float]]]]:
    """Extract reference viewer pages using independent archive physical dimensions ONLY."""
    pdf_path: Optional[pathlib.Path] = None
    jpg_path: Optional[pathlib.Path] = None
    jpg_kind = "preview.jpg"

    pdf_bytes = _read_archive_member(pages_path, "QuickLook/Preview.pdf")
    if pdf_bytes is not None:
        pdf_path = tmpdir / f"{pages_path.stem}_ref.pdf"
        pdf_path.write_bytes(pdf_bytes)
    else:
        preview_bytes = _read_archive_member(pages_path, "preview.jpg")
        if preview_bytes is not None:
            jpg_path = tmpdir / f"{pages_path.stem}_ref.jpg"
            jpg_path.write_bytes(preview_bytes)
            jpg_kind = "preview.jpg"

    if pdf_path is not None:
        pdf_pt = read_pdf_page_size_pt(pdf_path)
        prefix = tmpdir / f"{pages_path.stem}_pdf"
        if pdf_pt is not None and pdf_pt[1] >= 500.0:
            pdf_dpi = float(dpi)
        elif pdf_pt is not None and pdf_pt[1] > 1.0 and ref_phys_pt is not None:
            pdf_dpi = round(float(dpi) * (ref_phys_pt[1] / pdf_pt[1]), 4)
        else:
            pdf_dpi = float(dpi)

        if pdf_engine == "coregraphics":
            if cg_pdf_bin is None or not cg_pdf_bin.is_file():
                raise RuntimeError("CoreGraphics PDF rasterizer binary was not initialized")
            res = subprocess.run(
                [str(cg_pdf_bin), str(pdf_path), str(prefix), f"{pdf_dpi:.4f}"],
                capture_output=True,
                text=True,
            )
            if res.returncode == 0:
                cands = sorted(tmpdir.glob(f"{pages_path.stem}_pdf-*.png"))
                if cands:
                    return ("QuickLook/Preview.pdf", cands, pdf_pt)
            raise RuntimeError(
                f"CoreGraphics PDF rasterization failed for {pages_path.name}: {res.stderr.strip()}"
            )
        elif shutil.which("pdftoppm"):
            cmd = [
                "pdftoppm",
                "-png",
                "-r",
                f"{pdf_dpi:.4f}",
                str(pdf_path),
                str(prefix),
            ]
            res = subprocess.run(cmd, capture_output=True, text=True)
            if res.returncode == 0:
                cands = sorted(tmpdir.glob(f"{pages_path.stem}_pdf-*.png"))
                if cands:
                    return ("QuickLook/Preview.pdf", cands, pdf_pt)

    if jpg_path is not None:
        out_png = tmpdir / f"{pages_path.stem}_ref.png"
        if convert_jpg_to_png(jpg_path, out_png, srgb_convert=srgb_convert):
            return (jpg_kind, [out_png], None)

    if use_qlmanage and shutil.which("qlmanage"):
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
                if srgb_convert:
                    normalize_png_to_srgb_inplace(cands[0])
                return ("qlmanage", [cands[0]], None)

    thumb_bytes = _read_archive_member(pages_path, "QuickLook/Thumbnail.jpg")
    if thumb_bytes is not None:
        thumb_jpg = tmpdir / f"{pages_path.stem}_thumb.jpg"
        thumb_jpg.write_bytes(thumb_bytes)
        out_png = tmpdir / f"{pages_path.stem}_thumb.png"
        if convert_jpg_to_png(thumb_jpg, out_png, srgb_convert=srgb_convert):
            return ("QuickLook/Thumbnail.jpg", [out_png], None)

    return None


def detect_platform(requested: str) -> str:
    if requested != "auto":
        return requested
    return "macos" if sys.platform == "darwin" else "linux"


def load_baseline_profile(
    base_data: Dict[str, Any], platform: str
) -> Tuple[Optional[Dict[str, Any]], str]:
    platforms = base_data.get("platforms")
    if isinstance(platforms, dict):
        if platform in platforms:
            return platforms[platform], platform
        return None, platform
    if "fixtures" in base_data:
        return base_data, "legacy-v1"
    return None, platform


def enforce_monotonic_baseline_guard(
    existing_profile: Dict[str, Any],
    new_fixtures: Dict[str, Any],
    allow_regression: bool,
    reason: str,
) -> List[str]:
    """Return list of monotonic violations (dropped fixtures or lowered metrics)."""
    violations: List[str] = []
    old_fixtures: Dict[str, Any] = existing_profile.get("fixtures", {})
    for fname, old_doc in sorted(old_fixtures.items()):
        new_doc = new_fixtures.get(fname)
        if new_doc is None:
            violations.append(f"dropped existing fixture '{fname}'")
            continue
        for metric in ("window_ssim_8x8", "fg_window_ssim_8x8", "ink_iou"):
            old_v = float(old_doc[metric])
            new_v = float(new_doc[metric])
            if new_v < old_v - 1e-6:
                violations.append(
                    f"doc {fname} {metric} lowered: {new_v:.4f} < existing {old_v:.4f}"
                )
        new_pages = {pg["page"]: pg for pg in new_doc.get("pages", [])}
        for old_pg in old_doc.get("pages", []):
            pnum = old_pg["page"]
            new_pg = new_pages.get(pnum)
            if new_pg is None:
                violations.append(f"dropped page {pnum} from fixture '{fname}'")
                continue
            for metric in ("window_ssim_8x8", "fg_window_ssim_8x8", "ink_iou"):
                old_v = float(old_pg[metric])
                new_v = float(new_pg[metric])
                if new_v < old_v - 1e-6:
                    violations.append(
                        f"page {fname} p{pnum} {metric} lowered: {new_v:.4f} < existing {old_v:.4f}"
                    )
    if violations and allow_regression:
        if not reason.strip():
            return ["`--allow-regression` requires a non-empty `--reason \"...\"`"]
        print(
            f"MONOTONIC_GUARD_OVERRIDE ({len(violations)} lowered metric(s) explicitly approved): "
            f"reason={reason.strip()}"
        )
        for v in violations:
            print(f"  [APPROVED_TRADEOFF] {v}")
        return []
    return violations


def _paint_rect(
    buf: bytearray,
    w: int,
    h: int,
    x0: int,
    y0: int,
    x1: int,
    y1: int,
    rgb: Tuple[int, int, int],
) -> None:
    r, g, b = rgb
    for y in range(max(0, y0), min(h, y1)):
        row = y * w * 3
        for x in range(max(0, x0), min(w, x1)):
            o = row + x * 3
            buf[o] = r
            buf[o + 1] = g
            buf[o + 2] = b


def run_self_test() -> int:
    """Verify CIELAB Delta-E76, pastel foreground mask, worst-tile ROI, and baseline guard."""
    l_blk, a_blk, b_blk = rgb_to_cielab_d65(0, 0, 0)
    l_wht, a_wht, b_wht = rgb_to_cielab_d65(255, 255, 255)
    bw_de = math.sqrt(
        (l_wht - l_blk) ** 2 + (a_wht - a_blk) ** 2 + (b_wht - b_blk) ** 2
    )
    assert abs(bw_de - 100.0) < 0.05, f"expected black-white Delta-E ~100, got {bw_de}"

    w, h = 64, 64
    white_a = bytearray([255] * (w * h * 3))
    white_b = bytearray(white_a)
    _paint_rect(white_a, w, h, 8, 8, 24, 24, (30, 60, 120))
    _paint_rect(white_b, w, h, 8, 8, 24, 24, (30, 60, 120))
    m_same = compute_metrics(w, h, white_a, white_b)
    assert m_same["delta_e_76"] == 0.0, f"identical delta_e_76 != 0: {m_same}"
    assert m_same["fg_delta_e"] == 0.0, f"identical fg_delta_e != 0: {m_same}"
    assert m_same["pastel_fg_iou"] == 1.0, f"identical pastel_fg_iou != 1: {m_same}"
    assert m_same["pastel_fg_w16"] == 100.0, f"identical pastel_fg_w16 != 100: {m_same}"
    assert m_same["worst_tile_ssim8"] == 1.0, f"identical worst_tile_ssim8 != 1: {m_same}"
    assert m_same["worst_tile_delta_e"] == 0.0, f"identical worst_tile_delta_e != 0: {m_same}"

    red_eq = (222, 20, 36)
    grn_eq = (20, 126, 20)
    y_red = 0.299 * red_eq[0] + 0.587 * red_eq[1] + 0.114 * red_eq[2]
    y_grn = 0.299 * grn_eq[0] + 0.587 * grn_eq[1] + 0.114 * grn_eq[2]
    assert abs(y_red - y_grn) < 1e-9, f"expected exact equal Rec.601 luma: {y_red} vs {y_grn}"

    ref_iso = bytearray([255] * (w * h * 3))
    gen_iso = bytearray([255] * (w * h * 3))
    _paint_rect(ref_iso, w, h, 16, 16, 48, 48, red_eq)
    _paint_rect(gen_iso, w, h, 16, 16, 48, 48, grn_eq)
    m_iso = compute_metrics(w, h, gen_iso, ref_iso)
    assert m_iso["window_ssim_8x8"] == 1.0, f"equal-luma SSIM8 expected 1.0: {m_iso}"
    assert m_iso["fg_window_ssim_8x8"] == 1.0, f"equal-luma fgSSIM8 expected 1.0: {m_iso}"
    assert m_iso["ink_iou"] == 1.0, f"equal-luma InkIoU expected 1.0: {m_iso}"
    assert m_iso["fg_delta_e"] > 50.0, f"equal-luma fg_delta_e must exceed 50: {m_iso}"
    assert m_iso["delta_e_76"] > 12.0, f"equal-luma delta_e_76 too low: {m_iso}"
    assert m_iso["worst_tile_delta_e"] > 50.0, f"equal-luma worst_tile_delta_e too low: {m_iso}"

    assert not is_pastel_foreground(255, 255, 255)
    assert is_pastel_foreground(248, 249, 251)
    assert is_pastel_foreground(241, 245, 249)
    assert is_pastel_foreground(226, 232, 240)
    assert is_pastel_foreground(255, 253, 245)

    ref_pastel = bytearray([255] * (w * h * 3))
    gen_white = bytearray([255] * (w * h * 3))
    _paint_rect(ref_pastel, w, h, 4, 8, 60, 24, (248, 249, 251))
    _paint_rect(ref_pastel, w, h, 4, 32, 60, 48, (241, 245, 249))
    m_pastel_miss = compute_metrics(w, h, gen_white, ref_pastel)
    assert m_pastel_miss["ref_ink_px"] == 0, f"luma<240 should be blind to #F8F9FB/#F1F5F9: {m_pastel_miss}"
    assert m_pastel_miss["pastel_ref_ink_px"] == 56 * 32, f"unexpected pastel_ref_ink_px: {m_pastel_miss}"
    assert m_pastel_miss["pastel_gen_ink_px"] == 0, f"unexpected pastel_gen_ink_px: {m_pastel_miss}"
    assert m_pastel_miss["pastel_fg_iou"] == 0.0, f"missing pastel fills must yield pastel_fg_iou=0: {m_pastel_miss}"
    assert m_pastel_miss["pastel_fg_delta_e"] > 1.0, f"missing pastel fills must yield delta_e > 1: {m_pastel_miss}"

    gen_pastel_match = bytearray(ref_pastel)
    _paint_rect(ref_pastel, w, h, 4, 52, 60, 54, (226, 232, 240))
    _paint_rect(gen_pastel_match, w, h, 4, 52, 60, 54, (226, 232, 240))
    m_pastel_ok = compute_metrics(w, h, gen_pastel_match, ref_pastel)
    assert m_pastel_ok["pastel_fg_iou"] == 1.0, f"matching pastel fills should give IoU=1: {m_pastel_ok}"
    assert m_pastel_ok["pastel_fg_w16"] == 100.0, f"matching pastel fills should give w16=100: {m_pastel_ok}"

    tw, th = 128, 128
    ref_roi = bytearray([255] * (tw * th * 3))
    gen_roi = bytearray([255] * (tw * th * 3))
    _paint_rect(ref_roi, tw, th, 100, 100, 124, 124, (20, 20, 20))
    m_roi = compute_metrics(tw, th, gen_roi, ref_roi)
    assert m_roi["window_ssim_8x8"] > 0.94, f"localized defect expected high whole-page SSIM8: {m_roi}"
    assert m_roi["worst_tile_ssim8"] < 0.60, f"localized defect must drop worst_tile_ssim8: {m_roi}"
    assert m_roi["worst_tile_ssim8_rc"] == [3, 3], f"expected worst SSIM tile [3, 3], got {m_roi}"
    assert m_roi["worst_tile_delta_e_rc"] == [3, 3], f"expected worst Delta-E tile [3, 3], got {m_roi}"
    assert m_roi["worst_tile_delta_e"] > m_roi["delta_e_76"] * 10.0, (
        f"localized worst_tile_delta_e should amplify page mean by >10x: {m_roi}"
    )

    legacy_profile = {
        "fixtures": {
            "sample.pages": {
                "window_ssim_8x8": 0.95,
                "fg_window_ssim_8x8": 0.80,
                "ink_iou": 0.82,
                "pages": [
                    {
                        "page": 1,
                        "window_ssim_8x8": 0.95,
                        "fg_window_ssim_8x8": 0.80,
                        "ink_iou": 0.82,
                    }
                ],
            }
        }
    }
    upgraded_fixtures = {
        "sample.pages": {
            "window_ssim_8x8": 0.951,
            "fg_window_ssim_8x8": 0.802,
            "ink_iou": 0.825,
            "delta_e_76": 1.2,
            "fg_delta_e": 8.4,
            "pastel_fg_iou": 0.81,
            "pastel_fg_w16": 64.0,
            "worst_tile_ssim8": 0.88,
            "worst_tile_delta_e": 4.5,
            "pages": [
                {
                    "page": 1,
                    "window_ssim_8x8": 0.951,
                    "fg_window_ssim_8x8": 0.802,
                    "ink_iou": 0.825,
                    "delta_e_76": 1.2,
                    "fg_delta_e": 8.4,
                    "pastel_fg_iou": 0.81,
                    "pastel_fg_w16": 64.0,
                    "worst_tile_ssim8": 0.88,
                    "worst_tile_delta_e": 4.5,
                }
            ],
        }
    }
    assert not enforce_monotonic_baseline_guard(
        legacy_profile, upgraded_fixtures, False, ""
    )
    regressed_fixtures = {
        "sample.pages": {
            **upgraded_fixtures["sample.pages"],
            "ink_iou": 0.70,
        }
    }
    assert enforce_monotonic_baseline_guard(
        legacy_profile, regressed_fixtures, False, ""
    )

    print(
        f"VISUAL_PARITY_SELF_TEST_OK bw_dE={bw_de:.2f} "
        f"iso_luma=(SSIM8={m_iso['window_ssim_8x8']:.4f}, fgDE={m_iso['fg_delta_e']:.2f}) "
        f"pastel_miss=(luma_ink={m_pastel_miss['ref_ink_px']}, "
        f"pastel_ink={m_pastel_miss['pastel_ref_ink_px']}, pIoU={m_pastel_miss['pastel_fg_iou']:.4f}) "
        f"roi_4x4=(pageSSIM8={m_roi['window_ssim_8x8']:.4f}, "
        f"worstSSIM8={m_roi['worst_tile_ssim8']:.4f}@{m_roi['worst_tile_ssim8_rc']}, "
        f"worstDE={m_roi['worst_tile_delta_e']:.2f}@{m_roi['worst_tile_delta_e_rc']}) "
        f"baseline_compat=OK"
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(
        description="External multi-page reference viewer visual parity verifier"
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in parity metric self-tests (CIELAB Delta-E, pastel mask, 4x4 ROI) and exit",
    )
    parser.add_argument("--cli", default=None, help="Path to pgx2-cli binary")
    parser.add_argument("--fixtures", default=None, help="Directory of .pages fixtures")
    parser.add_argument(
        "--out-dir",
        default=None,
        help="Output directory for renders, triptychs, and JSON report",
    )
    parser.add_argument("--dpi", type=int, default=96, help="Global fixed render DPI (default: 96)")
    parser.add_argument(
        "--platform",
        choices=("auto", "linux", "macos"),
        default="auto",
        help="Platform baseline profile (default: auto)",
    )
    parser.add_argument(
        "--max-page-size-delta-pt",
        type=float,
        default=2.0,
        help="Max allowed absolute physical page width/height delta in points (default: 2.0pt)",
    )
    parser.add_argument("--min-ssim", type=float, default=0.0, help="Min mean 8x8 SSIM gate")
    parser.add_argument(
        "--min-fg-ssim", type=float, default=0.0, help="Min mean foreground 8x8 SSIM gate"
    )
    parser.add_argument("--min-ink-iou", type=float, default=0.0, help="Min mean InkIoU gate")
    parser.add_argument("--min-w16", type=float, default=0.0, help="Min mean within16_pct gate")
    parser.add_argument(
        "--min-fg-w16", type=float, default=0.0, help="Min mean fg_within16_pct gate"
    )
    parser.add_argument(
        "--min-doc-ssim",
        type=float,
        default=0.0,
        help="Per-document minimum floor for 8x8 SSIM",
    )
    parser.add_argument(
        "--min-doc-fg-ssim",
        type=float,
        default=0.0,
        help="Per-document minimum floor for foreground 8x8 SSIM",
    )
    parser.add_argument(
        "--min-doc-ink-iou",
        type=float,
        default=0.0,
        help="Per-document minimum floor for InkIoU",
    )
    parser.add_argument(
        "--min-page-ssim",
        type=float,
        default=0.0,
        help="Per-page minimum floor for 8x8 SSIM across all compared pages",
    )
    parser.add_argument(
        "--max-aspect-delta-pct",
        type=float,
        default=2.5,
        help="Maximum allowed aspect-ratio divergence between generated and oracle pages (percent)",
    )
    parser.add_argument(
        "--require-distinct-tika-variants",
        action="store_true",
        help="Fail if Tika header/footer/footnote/comment variants render identically",
    )
    parser.add_argument(
        "--max-dim-delta-px",
        type=int,
        default=2,
        help="Max allowed rounding pad/crop delta in pixels (ZERO resampling, default: 2)",
    )
    parser.add_argument(
        "--baseline",
        type=pathlib.Path,
        default=None,
        help="Committed docs/visual-baseline.json to enforce per-doc and per-page ratchets",
    )
    parser.add_argument(
        "--write-baseline",
        type=pathlib.Path,
        default=None,
        help="Write measured per-doc and per-page metrics to baseline JSON path (monotonic guarded)",
    )
    parser.add_argument(
        "--allow-regression",
        action="store_true",
        help="Explicitly allow lowering an existing baseline entry during --write-baseline (requires --reason)",
    )
    parser.add_argument(
        "--reason",
        type=str,
        default="",
        help="Audit reason required whenever --allow-regression is passed",
    )
    parser.add_argument(
        "--max-ssim-drop",
        type=float,
        default=0.015,
        help="Max allowed SSIM8 drop vs baseline per doc/page (default: 0.015)",
    )
    parser.add_argument(
        "--max-fg-ssim-drop",
        type=float,
        default=0.015,
        help="Max allowed fgSSIM8 drop vs baseline per doc/page (default: 0.015)",
    )
    parser.add_argument(
        "--max-ink-iou-drop",
        type=float,
        default=0.020,
        help="Max allowed InkIoU drop vs baseline per doc/page (default: 0.020)",
    )
    parser.add_argument(
        "--allow-page-count-mismatch",
        action="store_true",
        help="Disable hard 100%% multi-page oracle page-count match gate",
    )
    parser.add_argument(
        "--allow-missing-oracle",
        action="store_true",
        help="Allow fixtures lacking an embedded preview when qlmanage is unavailable (Linux)",
    )
    parser.add_argument(
        "--font-dir",
        type=pathlib.Path,
        default=None,
        help="Optional --font-dir passed through to pgx2-cli render-png",
    )
    parser.add_argument(
        "--no-system-fonts",
        action="store_true",
        help="Pass --no-system-fonts to pgx2-cli render-png (deterministic bundled-font Linux parity)",
    )
    parser.add_argument(
        "--no-qlmanage",
        action="store_true",
        help="Disable macOS qlmanage fallback to reproduce Linux headless oracle selection",
    )
    parser.add_argument(
        "--srgb-convert",
        action="store_true",
        help="Color-manage Display P3 / ICC-tagged preview.jpg and qlmanage oracles into sRGB",
    )
    parser.add_argument(
        "--pdf-engine",
        choices=("poppler", "coregraphics"),
        default="poppler",
        help="PDF rasterizer engine for QuickLook/Preview.pdf oracles (default: poppler)",
    )
    args = parser.parse_args()

    if args.self_test:
        return run_self_test()

    if not args.cli or not args.fixtures or not args.out_dir:
        parser.error("--cli, --fixtures, and --out-dir are required unless --self-test is passed")

    platform = detect_platform(args.platform)
    cli = pathlib.Path(args.cli)
    fixtures_dir = pathlib.Path(args.fixtures)
    out_dir = pathlib.Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    pages_files: List[pathlib.Path] = []
    for p in sorted(fixtures_dir.rglob("*.pages")):
        if "encrypted" in p.name.lower() or "pwd" in p.name.lower() or "synthetic" in p.parts:
            continue
        pages_files.append(p)

    results: List[Dict[str, Any]] = []
    all_page_entries: List[Dict[str, Any]] = []
    aspect_failures: List[str] = []
    dim_failures: List[str] = []
    page_size_failures: List[str] = []
    page_count_failures: List[str] = []
    uncompared_page_failures: List[str] = []
    single_image_plist_checked = 0
    single_image_plist_matches = 0
    physical_size_checked = 0
    physical_size_passed = 0
    seen_content_digests: Dict[str, str] = {}
    baseline_intentional_blanks: Dict[str, List[int]] = {}
    if args.baseline is not None and args.baseline.is_file():
        try:
            _braw = json.loads(args.baseline.read_text(encoding="utf-8"))
            _bprof, _ = load_baseline_profile(_braw, platform)
            if _bprof:
                for _bk, _bv in (_bprof.get("fixtures") or {}).items():
                    _ib = _bv.get("intentional_blank_pages")
                    if isinstance(_ib, list):
                        baseline_intentional_blanks[_bk] = [int(x) for x in _ib]
        except Exception:
            pass

    with tempfile.TemporaryDirectory(prefix="pgx2_vparity_") as tmp:
        tmpdir = pathlib.Path(tmp)
        cg_pdf_bin: Optional[pathlib.Path] = None
        if args.pdf_engine == "coregraphics":
            cg_pdf_bin = compile_coregraphics_pdf_rasterizer(tmpdir)
        for pf in pages_files:
            rel_path = pf.relative_to(fixtures_dir).as_posix()
            content_digest = compute_fixture_content_digest(pf)
            duplicate_of = seen_content_digests.get(content_digest)
            if duplicate_of is None:
                seen_content_digests[content_digest] = rel_path
            rel_name = rel_path.replace("/", "__")
            stem = rel_name.removesuffix(".pages")
            gen_dir = tmpdir / f"gen_{stem}"
            cmd = [
                str(cli),
                "render-png",
                str(pf),
                str(gen_dir),
                "--dpi",
                str(args.dpi),
                "--parallel",
            ]
            if args.font_dir is not None:
                cmd.extend(["--font-dir", str(args.font_dir)])
            if args.no_system_fonts:
                cmd.append("--no-system-fonts")
            proc = subprocess.run(cmd, capture_output=True, text=True)
            gen_pages = sorted(gen_dir.glob("page_*.png")) if gen_dir.is_dir() else []
            if proc.returncode != 0 or not gen_pages:
                results.append(
                    {
                        "fixture": rel_path,
                        "status": "RENDER_ERROR",
                        "stderr": proc.stderr.strip(),
                    }
                )
                continue

            gw0, gh0, _ = decode_png_rgb(gen_pages[0].read_bytes())
            gen_png_w_pt = round(gw0 * 72.0 / float(args.dpi), 2)
            gen_png_h_pt = round(gh0 * 72.0 / float(args.dpi), 2)

            ref_phys = read_archive_physical_page_size_pt(pf)
            plist_is_multipage = read_plist_is_multipage(pf)

            gen_pdf_path = tmpdir / f"gen_{stem}.pdf"
            pdf_proc = subprocess.run(
                [str(cli), "export-pdf", str(pf), str(gen_pdf_path)],
                capture_output=True,
                text=True,
            )
            gen_pdf_pt = (
                read_pdf_page_size_pt(gen_pdf_path)
                if pdf_proc.returncode == 0 and gen_pdf_path.is_file()
                else None
            )

            phys_ok = True
            phys_delta_w_pt = 0.0
            phys_delta_h_pt = 0.0
            if ref_phys is None:
                phys_ok = False
                page_size_failures.append(
                    f"{rel_path}: could not extract independent physical page size from archive"
                )
            else:
                physical_size_checked += 1
                ref_w_pt, ref_h_pt, ref_phys_src = ref_phys
                phys_delta_w_pt = round(abs(gen_png_w_pt - ref_w_pt), 2)
                phys_delta_h_pt = round(abs(gen_png_h_pt - ref_h_pt), 2)
                if (
                    phys_delta_w_pt > args.max_page_size_delta_pt
                    or phys_delta_h_pt > args.max_page_size_delta_pt
                ):
                    phys_ok = False
                    page_size_failures.append(
                        f"{rel_path}: fixed-DPI PNG physical size {gen_png_w_pt}x{gen_png_h_pt}pt "
                        f"differs from archive {ref_w_pt}x{ref_h_pt}pt ({ref_phys_src}) "
                        f"by ({phys_delta_w_pt}, {phys_delta_h_pt})pt > {args.max_page_size_delta_pt}pt"
                    )
                if gen_pdf_pt is None:
                    phys_ok = False
                    page_size_failures.append(
                        f"{rel_path}: pgx2-cli export-pdf or pdfinfo MediaBox check failed"
                    )
                else:
                    pdf_dw = round(abs(gen_pdf_pt[0] - ref_w_pt), 2)
                    pdf_dh = round(abs(gen_pdf_pt[1] - ref_h_pt), 2)
                    phys_delta_w_pt = max(phys_delta_w_pt, pdf_dw)
                    phys_delta_h_pt = max(phys_delta_h_pt, pdf_dh)
                    if (
                        pdf_dw > args.max_page_size_delta_pt
                        or pdf_dh > args.max_page_size_delta_pt
                    ):
                        phys_ok = False
                        page_size_failures.append(
                            f"{rel_path}: exported PDF MediaBox {gen_pdf_pt[0]:.2f}x{gen_pdf_pt[1]:.2f}pt "
                            f"differs from archive {ref_w_pt}x{ref_h_pt}pt ({ref_phys_src}) "
                            f"by ({pdf_dw}, {pdf_dh})pt > {args.max_page_size_delta_pt}pt"
                        )
                if phys_ok:
                    physical_size_passed += 1

            ref_info = extract_reference_pages(
                pf,
                tmpdir,
                args.dpi,
                ref_phys,
                use_qlmanage=not args.no_qlmanage,
                srgb_convert=args.srgb_convert,
                pdf_engine=args.pdf_engine,
                cg_pdf_bin=cg_pdf_bin,
            )
            if ref_info is None:
                results.append(
                    {
                        "fixture": rel_path,
                        "status": "NO_REFERENCE_ORACLE",
                        "gen_page_count": len(gen_pages),
                        "physical_page_size_ok": phys_ok,
                        "gen_png_pt": [gen_png_w_pt, gen_png_h_pt],
                        "gen_pdf_pt": list(gen_pdf_pt) if gen_pdf_pt else None,
                        "ref_archive_pt": [ref_phys[0], ref_phys[1]] if ref_phys else None,
                    }
                )
                continue

            oracle_kind, ref_pages, pdf_pt = ref_info
            oracle_multipage = oracle_kind == "QuickLook/Preview.pdf"

            if oracle_multipage and pdf_pt is not None and ref_phys is not None:
                if pdf_pt[1] >= 500.0:
                    if (
                        abs(gen_png_w_pt - pdf_pt[0]) > args.max_page_size_delta_pt
                        or abs(gen_png_h_pt - pdf_pt[1]) > args.max_page_size_delta_pt
                    ):
                        page_size_failures.append(
                            f"{rel_path}: full-scale Preview.pdf MediaBox {pdf_pt[0]}x{pdf_pt[1]}pt "
                            f"mismatch vs pgx2 {gen_png_w_pt}x{gen_png_h_pt}pt"
                        )
                else:
                    pdf_asp = pdf_pt[0] / max(1.0, pdf_pt[1])
                    arch_asp = ref_phys[0] / max(1.0, ref_phys[1])
                    asp_diff = abs(pdf_asp - arch_asp) / max(1e-6, arch_asp) * 100.0
                    if asp_diff > 0.75:
                        page_size_failures.append(
                            f"{rel_path}: scaled Preview.pdf aspect {pdf_pt[0]}x{pdf_pt[1]}pt "
                            f"diverges {asp_diff:.2f}% from archive {ref_phys[0]}x{ref_phys[1]}pt"
                        )

            render_dpi_used = float(args.dpi)
            if not oracle_multipage and ref_pages and ref_phys is not None:
                rw0, rh0, _ = decode_png_rgb(ref_pages[0].read_bytes())
                oracle_dpi = round(float(rh0) * 72.0 / ref_phys[1], 4)
                if abs(oracle_dpi - float(args.dpi)) > 0.05:
                    native_dir = tmpdir / f"gen_oracle_{stem}"
                    native_cmd = [
                        str(cli),
                        "render-png",
                        str(pf),
                        str(native_dir),
                        "--dpi",
                        f"{oracle_dpi:.4f}",
                        "--parallel",
                    ]
                    if args.font_dir is not None:
                        native_cmd.extend(["--font-dir", str(args.font_dir)])
                    if args.no_system_fonts:
                        native_cmd.append("--no-system-fonts")
                    nproc = subprocess.run(native_cmd, capture_output=True, text=True)
                    native_pages = (
                        sorted(native_dir.glob("page_*.png")) if native_dir.is_dir() else []
                    )
                    if nproc.returncode == 0 and len(native_pages) == len(gen_pages):
                        gen_pages = native_pages
                        render_dpi_used = oracle_dpi

            if oracle_multipage:
                if len(gen_pages) != len(ref_pages):
                    page_count_failures.append(
                        f"{rel_path}: gen_pages={len(gen_pages)} != ref_pages={len(ref_pages)} (oracle={oracle_kind})"
                    )
            elif plist_is_multipage is not None:
                single_image_plist_checked += 1
                plist_ok = (len(gen_pages) >= 2) if plist_is_multipage else (len(gen_pages) == 1)
                if plist_ok:
                    single_image_plist_matches += 1
                else:
                    page_count_failures.append(
                        f"{rel_path}: gen_pages={len(gen_pages)} conflicts with Properties.plist isMultiPage={plist_is_multipage}"
                    )

            compared_count = min(len(gen_pages), len(ref_pages))
            page_metrics_list: List[Dict[str, Any]] = []

            for pidx in range(compared_count):
                gp_bytes = gen_pages[pidx].read_bytes()
                rp_bytes = ref_pages[pidx].read_bytes()
                gw, gh, gen_rgb = decode_png_rgb(gp_bytes)
                rw, rh, ref_rgb = decode_png_rgb(rp_bytes)

                gen_aspect = gw / float(max(1, gh))
                if pdf_pt is not None:
                    ref_aspect = pdf_pt[0] / max(1.0, pdf_pt[1])
                else:
                    ref_aspect = rw / float(max(1, rh))
                aspect_delta_pct = abs(gen_aspect - ref_aspect) / max(1e-6, ref_aspect) * 100.0
                if aspect_delta_pct > args.max_aspect_delta_pct:
                    aspect_failures.append(
                        f"{rel_path} p{pidx+1}: aspect delta {aspect_delta_pct:.2f}% > {args.max_aspect_delta_pct:.2f}% "
                        f"(gen={gw}x{gh}, ref={rw}x{rh}, pdf_pt={pdf_pt})"
                    )

                try:
                    cmp_w, cmp_h, cmp_gen, cmp_ref, dim_delta = align_exact_pad_crop(
                        gw,
                        gh,
                        gen_rgb,
                        rw,
                        rh,
                        ref_rgb,
                        max_delta_px=args.max_dim_delta_px,
                    )
                except ValueError as exc:
                    dim_failures.append(f"{rel_path} p{pidx+1}: {exc}")
                    continue

                m = compute_metrics(cmp_w, cmp_h, cmp_gen, cmp_ref)
                page_sha = hashlib.sha256(gp_bytes).hexdigest()[:16]
                out_gen_name = (
                    f"{stem}_pgx2.png" if pidx == 0 else f"{stem}_p{pidx+1}_pgx2.png"
                )
                out_trip_name = (
                    f"{stem}_comparison.png"
                    if pidx == 0
                    else f"{stem}_p{pidx+1}_comparison.png"
                )
                (out_dir / out_gen_name).write_bytes(gp_bytes)
                (out_dir / out_trip_name).write_bytes(
                    make_triptych_png(cmp_w, cmp_h, cmp_ref, cmp_gen)
                )

                p_entry = {
                    "fixture": rel_path,
                    "page": pidx + 1,
                    "render_dpi": render_dpi_used,
                    "gen_dims": [gw, gh],
                    "ref_dims": [rw, rh],
                    "dim_delta_px": dim_delta,
                    "aspect_delta_pct": round(aspect_delta_pct, 3),
                    "resampled": False,
                    "gen_sha256_16": page_sha,
                    "gen_png": out_gen_name,
                    "comparison_png": out_trip_name,
                    **m,
                }
                page_metrics_list.append(p_entry)
                all_page_entries.append(p_entry)

            if not page_metrics_list:
                results.append(
                    {
                        "fixture": rel_path,
                        "status": "DIM_MISMATCH",
                        "oracle": oracle_kind,
                        "gen_page_count": len(gen_pages),
                        "ref_page_count": len(ref_pages),
                    }
                )
                continue

            p0 = page_metrics_list[0]
            p0_gw, p0_gh = p0["gen_dims"]
            uncompared_page_checks: List[Dict[str, Any]] = []
            for pidx in range(compared_count, len(gen_pages)):
                up_bytes = gen_pages[pidx].read_bytes()
                uw, uh, urgb = decode_png_rgb(up_bytes)
                u_n = uw * uh
                u_ink = 0
                u_luma_sum = 0.0
                for px_i in range(u_n):
                    po = px_i * 3
                    y_u = 0.299 * urgb[po] + 0.587 * urgb[po + 1] + 0.114 * urgb[po + 2]
                    u_luma_sum += y_u
                    if y_u < 240.0:
                        u_ink += 1
                u_mean_luma = u_luma_sum / float(max(1, u_n))
                u_w_pt = round(uw * 72.0 / float(render_dpi_used), 2)
                u_h_pt = round(uh * 72.0 / float(render_dpi_used), 2)
                dims_match_p1 = uw == p0_gw and uh == p0_gh
                phys_match_ref = True
                if ref_phys is not None:
                    if (
                        abs(u_w_pt - ref_phys[0]) > args.max_page_size_delta_pt
                        or abs(u_h_pt - ref_phys[1]) > args.max_page_size_delta_pt
                    ):
                        phys_match_ref = False
                u_finite = math.isfinite(u_mean_luma) and 0.0 <= u_mean_luma <= 255.0
                allowed_blanks = baseline_intentional_blanks.get(rel_path, ())
                u_non_blank = u_ink > 0 or ((pidx + 1) in allowed_blanks)
                u_ok = dims_match_p1 and phys_match_ref and u_finite and u_non_blank
                if not u_ok:
                    uncompared_page_failures.append(
                        f"{rel_path} p{pidx + 1}: uncompared page integrity failed "
                        f"(dims={uw}x{uh} vs p1={p0_gw}x{p0_gh}, pt={u_w_pt}x{u_h_pt}, "
                        f"ink_px={u_ink}, finite={u_finite})"
                    )
                uncompared_page_checks.append(
                    {
                        "page": pidx + 1,
                        "gen_dims": [uw, uh],
                        "matches_p1_dims": dims_match_p1,
                        "gen_pt": [u_w_pt, u_h_pt],
                        "ink_px": u_ink,
                        "mean_luma": round(u_mean_luma, 3),
                        "gen_sha256_16": hashlib.sha256(up_bytes).hexdigest()[:16],
                        "integrity_ok": u_ok,
                    }
                )
            doc_uncompared_verified = sum(1 for u in uncompared_page_checks if u["integrity_ok"])

            doc_mean_ssim = round(
                sum(p["window_ssim_8x8"] for p in page_metrics_list) / compared_count, 4
            )
            doc_min_ssim = min(p["window_ssim_8x8"] for p in page_metrics_list)
            doc_mean_fg_ssim = round(
                sum(p["fg_window_ssim_8x8"] for p in page_metrics_list) / compared_count, 4
            )
            doc_mean_w16 = round(
                sum(p["within16_pct"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_fg_w16 = round(
                sum(p["fg_within16_pct"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_exact = round(
                sum(p["exact_pct"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_fg_exact = round(
                sum(p["fg_exact_pct"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_mae = round(
                sum(p["mae_rgb"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_iou = round(
                sum(p["ink_iou"] for p in page_metrics_list) / compared_count, 4
            )
            doc_mean_de = round(
                sum(p["delta_e_76"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_fg_de = round(
                sum(p["fg_delta_e"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_pastel_iou = round(
                sum(p["pastel_fg_iou"] for p in page_metrics_list) / compared_count, 4
            )
            doc_mean_pastel_w16 = round(
                sum(p["pastel_fg_w16"] for p in page_metrics_list) / compared_count, 3
            )
            doc_mean_pastel_de = round(
                sum(p["pastel_fg_delta_e"] for p in page_metrics_list) / compared_count, 3
            )
            doc_worst_tile_ssim = min(
                p["worst_tile_ssim8"] for p in page_metrics_list
            )
            doc_worst_tile_de = max(
                p["worst_tile_delta_e"] for p in page_metrics_list
            )
            doc_exact_dim_pages = sum(
                1 for p in page_metrics_list if p["dim_delta_px"] == 0
            )
            doc_uncompared_pages = max(0, len(gen_pages) - len(page_metrics_list))
            total_gen_ink = sum(p["gen_ink_px"] for p in page_metrics_list)
            total_ref_ink = sum(p["ref_ink_px"] for p in page_metrics_list)

            entry = {
                "fixture": rel_path,
                "status": "OK",
                "duplicate_of": duplicate_of,
                "oracle": oracle_kind,
                "oracle_multipage": oracle_multipage,
                "page_count_verification_mode": (
                    "multipage_pdf_oracle"
                    if oracle_multipage
                    else "single_page_oracle_only"
                ),
                "plist_is_multipage": plist_is_multipage,
                "render_dpi": render_dpi_used,
                "physical_page_size_ok": phys_ok,
                "physical_size_delta_pt": [phys_delta_w_pt, phys_delta_h_pt],
                "gen_png_pt": [gen_png_w_pt, gen_png_h_pt],
                "gen_pdf_pt": [round(gen_pdf_pt[0], 2), round(gen_pdf_pt[1], 2)]
                if gen_pdf_pt
                else None,
                "ref_archive_pt": [ref_phys[0], ref_phys[1]] if ref_phys else None,
                "gen_page_count": len(gen_pages),
                "ref_page_count": len(ref_pages),
                "pages_compared": len(page_metrics_list),
                "uncompared_pages": doc_uncompared_pages,
                "uncompared_pages_verified": doc_uncompared_verified,
                "uncompared_page_checks": uncompared_page_checks,
                "page_count_match": (len(gen_pages) == len(ref_pages))
                if oracle_multipage
                else None,
                "exact_dim_pages": doc_exact_dim_pages,
                "max_dim_delta_px": max(p["dim_delta_px"] for p in page_metrics_list),
                "gen_png": p0["gen_png"],
                "comparison_png": p0["comparison_png"],
                "width": p0["width"],
                "height": p0["height"],
                "max_aspect_delta_pct": max(
                    p["aspect_delta_pct"] for p in page_metrics_list
                ),
                "mae_rgb": doc_mean_mae,
                "exact_pct": doc_mean_exact,
                "fg_exact_pct": doc_mean_fg_exact,
                "within16_pct": doc_mean_w16,
                "fg_within16_pct": doc_mean_fg_w16,
                "ink_iou": doc_mean_iou,
                "ref_ink_px": total_ref_ink,
                "gen_ink_px": total_gen_ink,
                "window_ssim_8x8": doc_mean_ssim,
                "min_page_ssim_8x8": doc_min_ssim,
                "fg_window_ssim_8x8": doc_mean_fg_ssim,
                "delta_e_76": doc_mean_de,
                "fg_delta_e": doc_mean_fg_de,
                "pastel_fg_iou": doc_mean_pastel_iou,
                "pastel_fg_w16": doc_mean_pastel_w16,
                "pastel_fg_delta_e": doc_mean_pastel_de,
                "worst_tile_ssim8": doc_worst_tile_ssim,
                "worst_tile_delta_e": doc_worst_tile_de,
                "doc_sha256_16": hashlib.sha256(
                    "|".join(p["gen_sha256_16"] for p in page_metrics_list).encode("utf-8")
                ).hexdigest()[:16],
                "pages": page_metrics_list,
            }
            results.append(entry)
            dup_tag = " [DUP]" if duplicate_of else ""
            print(
                f"{entry['fixture']:48s} oracle={oracle_kind:23s} "
                f"pages={compared_count}/{len(gen_pages)}/{len(ref_pages)} "
                f"dPx={entry['max_dim_delta_px']} physD=({phys_delta_w_pt:.2f},{phys_delta_h_pt:.2f})pt "
                f"exact={entry['exact_pct']:6.2f}% fgEx={entry['fg_exact_pct']:5.2f}% "
                f"SSIM8={entry['window_ssim_8x8']:.4f} (minP={entry['min_page_ssim_8x8']:.4f}) "
                f"fgSSIM8={entry['fg_window_ssim_8x8']:.4f} "
                f"w16={entry['within16_pct']:6.2f}% InkIoU={entry['ink_iou']:.4f} "
                f"dE={entry['delta_e_76']:.2f} fgDE={entry['fg_delta_e']:.2f} "
                f"pIoU={entry['pastel_fg_iou']:.4f} "
                f"wTile=({entry['worst_tile_ssim8']:.4f},{entry['worst_tile_delta_e']:.2f}){dup_tag}"
            )

    ok_items = [r for r in results if r.get("status") == "OK"]
    render_errors = [r for r in results if r.get("status") == "RENDER_ERROR"]
    no_reference_oracles = [r for r in results if r.get("status") == "NO_REFERENCE_ORACLE"]

    min_doc_ssim = min((r["window_ssim_8x8"] for r in ok_items), default=0.0)
    min_doc_fg_ssim = min((r["fg_window_ssim_8x8"] for r in ok_items), default=0.0)
    min_doc_ink_iou = min((r["ink_iou"] for r in ok_items), default=0.0)
    min_page_ssim = min((p["window_ssim_8x8"] for p in all_page_entries), default=0.0)
    worst_tile_ssim = min(
        (p["worst_tile_ssim8"] for p in all_page_entries), default=1.0
    )
    worst_tile_de = max(
        (p["worst_tile_delta_e"] for p in all_page_entries), default=0.0
    )

    multipage_items = [r for r in ok_items if r.get("oracle_multipage")]
    single_image_items = [r for r in ok_items if not r.get("oracle_multipage")]
    multipage_matches = sum(1 for r in multipage_items if r.get("page_count_match"))
    page_count_match_pct = round(
        (multipage_matches * 100.0) / max(1, len(multipage_items)), 2
    )
    total_pages_generated = sum(r["gen_page_count"] for r in ok_items)
    uncompared_pages = sum(r["uncompared_pages"] for r in ok_items)
    uncompared_pages_verified = sum(r["uncompared_pages_verified"] for r in ok_items)
    exact_dim_matches = sum(1 for p in all_page_entries if p["dim_delta_px"] == 0)
    exact_dim_match_pct = round(
        exact_dim_matches * 100.0 / max(1, len(all_page_entries)), 2
    )
    unique_items = [r for r in ok_items if r.get("duplicate_of") is None]
    duplicate_fixtures = [
        {"fixture": r["fixture"], "duplicate_of": r["duplicate_of"]}
        for r in ok_items
        if r.get("duplicate_of") is not None
    ]

    summary = {
        "platform": platform,
        "srgb_convert": args.srgb_convert,
        "pdf_engine": args.pdf_engine,
        "fixtures_discovered": len(pages_files),
        "fixtures_checked": len(ok_items),
        "unique_fixtures_checked": len(unique_items),
        "duplicate_fixtures": duplicate_fixtures,
        "total_pages_generated": total_pages_generated,
        "total_pages_compared": len(all_page_entries),
        "uncompared_pages": uncompared_pages,
        "uncompared_pages_verified": uncompared_pages_verified,
        "uncompared_page_failures": uncompared_page_failures,
        "exact_dim_matches": exact_dim_matches,
        "exact_dim_match_pct": exact_dim_match_pct,
        "physical_page_size_checked": physical_size_checked,
        "physical_page_size_passed": physical_size_passed,
        "max_page_size_delta_pt_limit": args.max_page_size_delta_pt,
        "multipage_oracles_checked": len(multipage_items),
        "multipage_page_count_matches": multipage_matches,
        "page_count_match_pct": page_count_match_pct,
        "single_image_thumbnail_fixtures": len(single_image_items),
        "single_image_plist_checked": single_image_plist_checked,
        "single_image_plist_matches": single_image_plist_matches,
        "render_errors": len(render_errors),
        "no_reference_oracles": len(no_reference_oracles),
        "page_size_failures": page_size_failures,
        "aspect_failures": aspect_failures,
        "dim_failures": dim_failures,
        "page_count_failures": page_count_failures,
        "dpi": args.dpi,
        "mean_exact_pct": round(
            sum(r["exact_pct"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "mean_fg_exact_pct": round(
            sum(r["fg_exact_pct"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "mean_window_ssim_8x8": round(
            sum(r["window_ssim_8x8"] for r in ok_items) / max(1, len(ok_items)), 4
        ),
        "mean_fg_window_ssim_8x8": round(
            sum(r["fg_window_ssim_8x8"] for r in ok_items) / max(1, len(ok_items)), 4
        ),
        "mean_within16_pct": round(
            sum(r["within16_pct"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "mean_fg_within16_pct": round(
            sum(r["fg_within16_pct"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "mean_mae_rgb": round(
            sum(r["mae_rgb"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "mean_ink_iou": round(
            sum(r["ink_iou"] for r in ok_items) / max(1, len(ok_items)), 4
        ),
        "mean_delta_e_76": round(
            sum(r["delta_e_76"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "mean_fg_delta_e": round(
            sum(r["fg_delta_e"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "mean_pastel_fg_iou": round(
            sum(r["pastel_fg_iou"] for r in ok_items) / max(1, len(ok_items)), 4
        ),
        "mean_pastel_fg_w16": round(
            sum(r["pastel_fg_w16"] for r in ok_items) / max(1, len(ok_items)), 3
        ),
        "unique_mean_exact_pct": round(
            sum(r["exact_pct"] for r in unique_items) / max(1, len(unique_items)), 3
        ),
        "unique_mean_fg_exact_pct": round(
            sum(r["fg_exact_pct"] for r in unique_items) / max(1, len(unique_items)), 3
        ),
        "unique_mean_window_ssim_8x8": round(
            sum(r["window_ssim_8x8"] for r in unique_items) / max(1, len(unique_items)),
            4,
        ),
        "unique_mean_fg_window_ssim_8x8": round(
            sum(r["fg_window_ssim_8x8"] for r in unique_items)
            / max(1, len(unique_items)),
            4,
        ),
        "unique_mean_within16_pct": round(
            sum(r["within16_pct"] for r in unique_items) / max(1, len(unique_items)), 3
        ),
        "unique_mean_fg_within16_pct": round(
            sum(r["fg_within16_pct"] for r in unique_items) / max(1, len(unique_items)),
            3,
        ),
        "unique_mean_mae_rgb": round(
            sum(r["mae_rgb"] for r in unique_items) / max(1, len(unique_items)), 3
        ),
        "unique_mean_ink_iou": round(
            sum(r["ink_iou"] for r in unique_items) / max(1, len(unique_items)), 4
        ),
        "unique_mean_delta_e_76": round(
            sum(r["delta_e_76"] for r in unique_items) / max(1, len(unique_items)), 3
        ),
        "unique_mean_fg_delta_e": round(
            sum(r["fg_delta_e"] for r in unique_items) / max(1, len(unique_items)), 3
        ),
        "unique_mean_pastel_fg_iou": round(
            sum(r["pastel_fg_iou"] for r in unique_items) / max(1, len(unique_items)), 4
        ),
        "unique_mean_pastel_fg_w16": round(
            sum(r["pastel_fg_w16"] for r in unique_items) / max(1, len(unique_items)), 3
        ),
        "min_doc_ssim_8x8": min_doc_ssim,
        "min_doc_fg_ssim_8x8": min_doc_fg_ssim,
        "min_doc_ink_iou": min_doc_ink_iou,
        "min_page_ssim_8x8": min_page_ssim,
        "worst_tile_ssim8": worst_tile_ssim,
        "worst_tile_delta_e": worst_tile_de,
        "results": results,
    }
    report_path = out_dir / "visual_parity_report.json"
    report_path.write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print(
        f"\nSUMMARY platform={platform} discovered={summary['fixtures_discovered']} "
        f"fixtures={summary['fixtures_checked']} (unique={summary['unique_fixtures_checked']}, dups={len(duplicate_fixtures)}) "
        f"pages_compared={summary['total_pages_compared']}/{total_pages_generated} "
        f"(uncompared={uncompared_pages}, integrity_ok={uncompared_pages_verified}/{uncompared_pages}) "
        f"exact_dims={exact_dim_matches}/{len(all_page_entries)} ({exact_dim_match_pct:.1f}%) "
        f"phys_size={physical_size_passed}/{physical_size_checked} (<= {args.max_page_size_delta_pt:.1f}pt) "
        f"pdf_multipage={multipage_matches}/{len(multipage_items)} ({page_count_match_pct:.1f}%) "
        f"single_image={len(single_image_items)} (plist_ok={single_image_plist_matches}/{single_image_plist_checked}) "
        f"render_errors={summary['render_errors']} "
        f"mean_exact={summary['mean_exact_pct']:.2f}% mean_fgEx={summary['mean_fg_exact_pct']:.2f}% "
        f"mean_SSIM8={summary['mean_window_ssim_8x8']:.4f} (uniq={summary['unique_mean_window_ssim_8x8']:.4f}) "
        f"mean_fgSSIM8={summary['mean_fg_window_ssim_8x8']:.4f} (uniq={summary['unique_mean_fg_window_ssim_8x8']:.4f}) "
        f"mean_w16={summary['mean_within16_pct']:.2f}% "
        f"mean_fg_w16={summary['mean_fg_within16_pct']:.2f}% "
        f"mean_MAE={summary['mean_mae_rgb']:.2f} "
        f"mean_InkIoU={summary['mean_ink_iou']:.4f} (uniq={summary['unique_mean_ink_iou']:.4f}) "
        f"mean_dE={summary['mean_delta_e_76']:.2f} mean_fgDE={summary['mean_fg_delta_e']:.2f} "
        f"mean_pIoU={summary['mean_pastel_fg_iou']:.4f} mean_pW16={summary['mean_pastel_fg_w16']:.2f}% "
        f"FLOORS(doc_SSIM={min_doc_ssim:.4f}, doc_fgSSIM={min_doc_fg_ssim:.4f}, "
        f"doc_InkIoU={min_doc_ink_iou:.4f}, page_SSIM={min_page_ssim:.4f}, "
        f"worst_tile_SSIM8={worst_tile_ssim:.4f}, worst_tile_dE={worst_tile_de:.2f})"
    )

    failed = False
    if args.write_baseline is not None:
        new_fixtures = {
            r["fixture"]: {
                "duplicate_of": r["duplicate_of"],
                "oracle": r["oracle"],
                "oracle_multipage": r["oracle_multipage"],
                "page_count_verification_mode": r["page_count_verification_mode"],
                "plist_is_multipage": r["plist_is_multipage"],
                "ref_archive_pt": r["ref_archive_pt"],
                "gen_page_count": r["gen_page_count"],
                "ref_page_count": r["ref_page_count"],
                "pages_compared": r["pages_compared"],
                "uncompared_pages": r["uncompared_pages"],
                "uncompared_pages_verified": r["uncompared_pages_verified"],
                "exact_dim_pages": r["exact_dim_pages"],
                "exact_pct": r["exact_pct"],
                "fg_exact_pct": r["fg_exact_pct"],
                "window_ssim_8x8": r["window_ssim_8x8"],
                "fg_window_ssim_8x8": r["fg_window_ssim_8x8"],
                "within16_pct": r["within16_pct"],
                "fg_within16_pct": r["fg_within16_pct"],
                "mae_rgb": r["mae_rgb"],
                "ink_iou": r["ink_iou"],
                "delta_e_76": r["delta_e_76"],
                "fg_delta_e": r["fg_delta_e"],
                "pastel_fg_iou": r["pastel_fg_iou"],
                "pastel_fg_w16": r["pastel_fg_w16"],
                "worst_tile_ssim8": r["worst_tile_ssim8"],
                "worst_tile_delta_e": r["worst_tile_delta_e"],
                "pages": [
                    {
                        "page": pg["page"],
                        "exact_pct": pg["exact_pct"],
                        "fg_exact_pct": pg["fg_exact_pct"],
                        "dim_delta_px": pg["dim_delta_px"],
                        "window_ssim_8x8": pg["window_ssim_8x8"],
                        "fg_window_ssim_8x8": pg["fg_window_ssim_8x8"],
                        "ink_iou": pg["ink_iou"],
                        "within16_pct": pg["within16_pct"],
                        "fg_within16_pct": pg["fg_within16_pct"],
                        "delta_e_76": pg["delta_e_76"],
                        "fg_delta_e": pg["fg_delta_e"],
                        "pastel_fg_iou": pg["pastel_fg_iou"],
                        "pastel_fg_w16": pg["pastel_fg_w16"],
                        "worst_tile_ssim8": pg["worst_tile_ssim8"],
                        "worst_tile_delta_e": pg["worst_tile_delta_e"],
                        "gen_dims": pg["gen_dims"],
                        "ref_dims": pg["ref_dims"],
                    }
                    for pg in r["pages"]
                ],
            }
            for r in ok_items
        }
        new_profile = {
            "summary": {
                "fixtures_checked": summary["fixtures_checked"],
                "unique_fixtures_checked": summary["unique_fixtures_checked"],
                "duplicate_fixtures": summary["duplicate_fixtures"],
                "total_pages_generated": summary["total_pages_generated"],
                "total_pages_compared": summary["total_pages_compared"],
                "uncompared_pages": summary["uncompared_pages"],
                "uncompared_pages_verified": summary["uncompared_pages_verified"],
                "exact_dim_matches": summary["exact_dim_matches"],
                "exact_dim_match_pct": summary["exact_dim_match_pct"],
                "physical_page_size_checked": summary["physical_page_size_checked"],
                "physical_page_size_passed": summary["physical_page_size_passed"],
                "multipage_oracles_checked": summary["multipage_oracles_checked"],
                "page_count_match_pct": summary["page_count_match_pct"],
                "single_image_thumbnail_fixtures": summary["single_image_thumbnail_fixtures"],
                "single_image_plist_checked": summary["single_image_plist_checked"],
                "single_image_plist_matches": summary["single_image_plist_matches"],
                "mean_exact_pct": summary["mean_exact_pct"],
                "mean_fg_exact_pct": summary["mean_fg_exact_pct"],
                "mean_window_ssim_8x8": summary["mean_window_ssim_8x8"],
                "mean_fg_window_ssim_8x8": summary["mean_fg_window_ssim_8x8"],
                "mean_within16_pct": summary["mean_within16_pct"],
                "mean_fg_within16_pct": summary["mean_fg_within16_pct"],
                "mean_mae_rgb": summary["mean_mae_rgb"],
                "mean_ink_iou": summary["mean_ink_iou"],
                "unique_mean_exact_pct": summary["unique_mean_exact_pct"],
                "unique_mean_fg_exact_pct": summary["unique_mean_fg_exact_pct"],
                "unique_mean_window_ssim_8x8": summary["unique_mean_window_ssim_8x8"],
                "unique_mean_fg_window_ssim_8x8": summary["unique_mean_fg_window_ssim_8x8"],
                "unique_mean_within16_pct": summary["unique_mean_within16_pct"],
                "unique_mean_fg_within16_pct": summary["unique_mean_fg_within16_pct"],
                "unique_mean_mae_rgb": summary["unique_mean_mae_rgb"],
                "unique_mean_ink_iou": summary["unique_mean_ink_iou"],
                "min_doc_ssim_8x8": summary["min_doc_ssim_8x8"],
                "min_doc_fg_ssim_8x8": summary["min_doc_fg_ssim_8x8"],
                "min_doc_ink_iou": summary["min_doc_ink_iou"],
                "min_page_ssim_8x8": summary["min_page_ssim_8x8"],
                "mean_delta_e_76": summary["mean_delta_e_76"],
                "mean_fg_delta_e": summary["mean_fg_delta_e"],
                "mean_pastel_fg_iou": summary["mean_pastel_fg_iou"],
                "mean_pastel_fg_w16": summary["mean_pastel_fg_w16"],
                "unique_mean_delta_e_76": summary["unique_mean_delta_e_76"],
                "unique_mean_fg_delta_e": summary["unique_mean_fg_delta_e"],
                "unique_mean_pastel_fg_iou": summary["unique_mean_pastel_fg_iou"],
                "unique_mean_pastel_fg_w16": summary["unique_mean_pastel_fg_w16"],
                "worst_tile_ssim8": summary["worst_tile_ssim8"],
                "worst_tile_delta_e": summary["worst_tile_delta_e"],
            },
            "fixtures": new_fixtures,
        }

        existing_platforms: Dict[str, Any] = {}
        if args.write_baseline.is_file():
            existing_raw = json.loads(args.write_baseline.read_text(encoding="utf-8"))
            if isinstance(existing_raw.get("platforms"), dict):
                existing_platforms = dict(existing_raw["platforms"])
            existing_prof, _ = load_baseline_profile(existing_raw, platform)
            if existing_prof is not None:
                mono_violations = enforce_monotonic_baseline_guard(
                    existing_prof, new_fixtures, args.allow_regression, args.reason
                )
                if mono_violations:
                    print(
                        f"FAIL: MONOTONIC_BASELINE_GUARD blocked --write-baseline ({args.write_baseline}) "
                        f"for platform='{platform}' ({len(mono_violations)} violation(s)):",
                        file=sys.stderr,
                    )
                    for mv in mono_violations:
                        print(f"  - {mv}", file=sys.stderr)
                    print(
                        'Pass `--allow-regression --reason "..."` ONLY for explicitly audited trade-offs.',
                        file=sys.stderr,
                    )
                    return 1

        existing_platforms[platform] = new_profile
        baseline_doc = {
            "schema_version": 2,
            "dpi": args.dpi,
            "zero_resampling": True,
            "max_dim_delta_px": args.max_dim_delta_px,
            "max_page_size_delta_pt": args.max_page_size_delta_pt,
            "platforms": existing_platforms,
        }
        args.write_baseline.parent.mkdir(parents=True, exist_ok=True)
        args.write_baseline.write_text(
            json.dumps(baseline_doc, indent=2, sort_keys=False) + "\n",
            encoding="utf-8",
        )
        print(f"WROTE_BASELINE {args.write_baseline} (platform={platform})")

    if render_errors:
        for err in render_errors:
            print(
                f"FAIL: RENDER_ERROR on {err['fixture']}: {err.get('stderr', '')}",
                file=sys.stderr,
            )
        failed = True
    if page_size_failures:
        for psf in page_size_failures:
            print(f"FAIL: PHYSICAL_PAGE_SIZE_MISMATCH: {psf}", file=sys.stderr)
        failed = True
    if dim_failures:
        for df in dim_failures:
            print(f"FAIL: EXACT_DIM_MISMATCH: {df}", file=sys.stderr)
        failed = True
    if page_count_failures and not args.allow_page_count_mismatch:
        for pf_err in page_count_failures:
            print(f"FAIL: PAGE_COUNT_MISMATCH: {pf_err}", file=sys.stderr)
        failed = True
    if uncompared_page_failures:
        for uf in uncompared_page_failures:
            print(f"FAIL: UNCOMPARED_PAGE_INTEGRITY: {uf}", file=sys.stderr)
        failed = True
    if aspect_failures:
        for af in aspect_failures:
            print(f"FAIL: ASPECT_RATIO_MISMATCH: {af}", file=sys.stderr)
        failed = True
    if no_reference_oracles and not args.allow_missing_oracle:
        for miss in no_reference_oracles:
            print(
                f"FAIL: NO_REFERENCE_ORACLE on {miss['fixture']}",
                file=sys.stderr,
            )
        failed = True
    if not ok_items:
        print("FAIL: zero fixtures successfully compared", file=sys.stderr)
        failed = True

    if args.min_ssim > 0.0 and summary["mean_window_ssim_8x8"] < args.min_ssim:
        print(
            f"FAIL: mean_window_ssim_8x8 {summary['mean_window_ssim_8x8']} < {args.min_ssim}",
            file=sys.stderr,
        )
        failed = True
    if args.min_fg_ssim > 0.0 and summary["mean_fg_window_ssim_8x8"] < args.min_fg_ssim:
        print(
            f"FAIL: mean_fg_window_ssim_8x8 {summary['mean_fg_window_ssim_8x8']} < {args.min_fg_ssim}",
            file=sys.stderr,
        )
        failed = True
    if args.min_ink_iou > 0.0 and summary["mean_ink_iou"] < args.min_ink_iou:
        print(
            f"FAIL: mean_ink_iou {summary['mean_ink_iou']} < {args.min_ink_iou}",
            file=sys.stderr,
        )
        failed = True
    if args.min_w16 > 0.0 and summary["mean_within16_pct"] < args.min_w16:
        print(
            f"FAIL: mean_within16_pct {summary['mean_within16_pct']} < {args.min_w16}",
            file=sys.stderr,
        )
        failed = True
    if args.min_fg_w16 > 0.0 and summary["mean_fg_within16_pct"] < args.min_fg_w16:
        print(
            f"FAIL: mean_fg_within16_pct {summary['mean_fg_within16_pct']} < {args.min_fg_w16}",
            file=sys.stderr,
        )
        failed = True

    for item in ok_items:
        if args.min_doc_ssim > 0.0 and item["window_ssim_8x8"] < args.min_doc_ssim:
            print(
                f"FAIL: doc floor SSIM8 on {item['fixture']}: {item['window_ssim_8x8']} < {args.min_doc_ssim}",
                file=sys.stderr,
            )
            failed = True
        if args.min_doc_fg_ssim > 0.0 and item["fg_window_ssim_8x8"] < args.min_doc_fg_ssim:
            print(
                f"FAIL: doc floor fgSSIM8 on {item['fixture']}: {item['fg_window_ssim_8x8']} < {args.min_doc_fg_ssim}",
                file=sys.stderr,
            )
            failed = True
        if args.min_doc_ink_iou > 0.0 and item["ink_iou"] < args.min_doc_ink_iou:
            print(
                f"FAIL: doc floor InkIoU on {item['fixture']}: {item['ink_iou']} < {args.min_doc_ink_iou}",
                file=sys.stderr,
            )
            failed = True
        for pg in item["pages"]:
            if args.min_page_ssim > 0.0 and pg["window_ssim_8x8"] < args.min_page_ssim:
                print(
                    f"FAIL: page floor SSIM8 on {item['fixture']} p{pg['page']}: "
                    f"{pg['window_ssim_8x8']} < {args.min_page_ssim}",
                    file=sys.stderr,
                )
                failed = True

    if args.baseline is not None:
        if not args.baseline.is_file():
            print(f"FAIL: baseline file not found: {args.baseline}", file=sys.stderr)
            failed = True
        else:
            base_data = json.loads(args.baseline.read_text(encoding="utf-8"))
            base_prof, prof_label = load_baseline_profile(base_data, platform)
            if base_prof is None:
                print(
                    f"FAIL: baseline profile '{platform}' not found in {args.baseline}",
                    file=sys.stderr,
                )
                failed = True
            else:
                base_fixtures: Dict[str, Any] = base_prof.get("fixtures", {})
                ok_by_name = {r["fixture"]: r for r in ok_items}
                for fname, bdoc in sorted(base_fixtures.items()):
                    cur_doc = ok_by_name.get(fname)
                    if cur_doc is None:
                        print(
                            f"FAIL: baseline ({prof_label}) fixture missing from run: {fname}",
                            file=sys.stderr,
                        )
                        failed = True
                        continue
                    if cur_doc["gen_page_count"] != bdoc["gen_page_count"]:
                        print(
                            f"FAIL: RATCHET page_count drift on {fname}: "
                            f"{cur_doc['gen_page_count']} != baseline {bdoc['gen_page_count']}",
                            file=sys.stderr,
                        )
                        failed = True
                    for metric, tol in [
                        ("window_ssim_8x8", args.max_ssim_drop),
                        ("fg_window_ssim_8x8", args.max_fg_ssim_drop),
                        ("ink_iou", args.max_ink_iou_drop),
                    ]:
                        floor = round(float(bdoc[metric]) - tol, 4)
                        if float(cur_doc[metric]) < floor:
                            print(
                                f"FAIL: RATCHET doc {metric} regression on {fname}: "
                                f"{cur_doc[metric]:.4f} < {floor:.4f} (baseline={bdoc[metric]:.4f}, tol={tol:.3f})",
                                file=sys.stderr,
                            )
                            failed = True
                    cur_pages = {pg["page"]: pg for pg in cur_doc["pages"]}
                    for bpg in bdoc.get("pages", []):
                        pnum = bpg["page"]
                        cpg = cur_pages.get(pnum)
                        if cpg is None:
                            print(
                                f"FAIL: RATCHET missing page {pnum} on {fname}",
                                file=sys.stderr,
                            )
                            failed = True
                            continue
                        for metric, tol in [
                            ("window_ssim_8x8", args.max_ssim_drop),
                            ("fg_window_ssim_8x8", args.max_fg_ssim_drop),
                            ("ink_iou", args.max_ink_iou_drop),
                        ]:
                            floor = round(float(bpg[metric]) - tol, 4)
                            if float(cpg[metric]) < floor:
                                print(
                                    f"FAIL: RATCHET page {fname} p{pnum} {metric} regression: "
                                    f"{cpg[metric]:.4f} < {floor:.4f} (baseline={bpg[metric]:.4f}, tol={tol:.3f})",
                                    file=sys.stderr,
                                )
                                failed = True

    if args.require_distinct_tika_variants:
        tika_variants = [
            r
            for r in ok_items
            if r["fixture"].startswith("apache_tika/testPagesHeadersFooters")
            or r["fixture"] == "apache_tika/testPagesComments.pages"
        ]
        seen_hashes: Dict[str, str] = {}
        for tv in tika_variants:
            h = tv["doc_sha256_16"]
            if h in seen_hashes:
                print(
                    f"FAIL: Tika variants rendered identically: {seen_hashes[h]} == {tv['fixture']} (sha={h})",
                    file=sys.stderr,
                )
                failed = True
            seen_hashes[h] = tv["fixture"]
        if len(tika_variants) < 6:
            print(
                f"FAIL: expected >= 6 Tika header/footer/comment variants, found {len(tika_variants)}",
                file=sys.stderr,
            )
            failed = True

    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
