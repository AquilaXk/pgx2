#![forbid(unsafe_code)]

use crate::exif::{apply_exif_orientation_rgba, parse_exif_tiff_block};
use crate::header::{
    ColorModel, ExifOrientation, ImageError, ImageFormat, PhysicalDpi, PNG_SIGNATURE,
};
use crate::icc::{
    apply_cicp_to_rgba, apply_icc_profile_to_rgba, build_png_gama_chrm_to_srgb, PngChrm,
};
use crate::zlib::{crc32_png_pair, zlib_compress, zlib_decompress};
use crate::RasterImage;
use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;

const ADAM7_X_ORIGIN: [usize; 7] = [0, 4, 0, 2, 0, 1, 0];
const ADAM7_Y_ORIGIN: [usize; 7] = [0, 0, 4, 0, 2, 0, 1];
const ADAM7_X_STEP: [usize; 7] = [8, 8, 4, 4, 2, 2, 1];
const ADAM7_Y_STEP: [usize; 7] = [8, 8, 8, 4, 4, 2, 2];

#[inline]
fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let ia = a as i32;
    let ib = b as i32;
    let ic = c as i32;
    let p = ia + ib - ic;
    let pa = (p - ia).abs();
    let pb = (p - ib).abs();
    let pc = (p - ic).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn unfilter_scanline(
    filter_type: u8,
    raw: &[u8],
    prev: &[u8],
    dst: &mut [u8],
    bpp: usize,
) -> Result<(), ImageError> {
    let len = raw.len();
    match filter_type {
        0 => {
            dst.copy_from_slice(raw);
        }
        1 => {
            for i in 0..len {
                let left = if i >= bpp { dst[i - bpp] } else { 0 };
                dst[i] = raw[i].wrapping_add(left);
            }
        }
        2 => {
            for i in 0..len {
                dst[i] = raw[i].wrapping_add(prev[i]);
            }
        }
        3 => {
            for i in 0..len {
                let left = if i >= bpp { dst[i - bpp] as u16 } else { 0 };
                let up = prev[i] as u16;
                let avg = ((left + up) >> 1) as u8;
                dst[i] = raw[i].wrapping_add(avg);
            }
        }
        4 => {
            for i in 0..len {
                let left = if i >= bpp { dst[i - bpp] } else { 0 };
                let up = prev[i];
                let up_left = if i >= bpp { prev[i - bpp] } else { 0 };
                dst[i] = raw[i].wrapping_add(paeth_predictor(left, up, up_left));
            }
        }
        _ => {
            return Err(ImageError::EntropyDecodeFault(
                "PNG unknown row filter type",
            ))
        }
    }
    Ok(())
}

#[inline]
fn extract_subbyte_sample(row: &[u8], x: usize, bit_depth: u8) -> u8 {
    match bit_depth {
        1 => (row[x >> 3] >> (7 - (x & 7))) & 0x01,
        2 => (row[x >> 2] >> (6 - ((x & 3) << 1))) & 0x03,
        4 => {
            if (x & 1) == 0 {
                (row[x >> 1] >> 4) & 0x0F
            } else {
                row[x >> 1] & 0x0F
            }
        }
        _ => row[x],
    }
}

#[inline]
fn scale_subbyte_gray(v: u8, bit_depth: u8) -> u8 {
    match bit_depth {
        1 => {
            if v != 0 {
                255
            } else {
                0
            }
        }
        2 => v * 85,
        4 => v * 17,
        _ => v,
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_row_to_rgba(
    row: &[u8],
    pass_w: usize,
    color_type: u8,
    bit_depth: u8,
    palette: &[[u8; 3]],
    trns: &[u8],
    dst_rgba: &mut [u8],
    x_origin: usize,
    x_step: usize,
    full_w: usize,
    y_full: usize,
) -> Result<(), ImageError> {
    let transparent_gray: Option<u16> = if color_type == 0 && trns.len() >= 2 {
        Some(u16::from_be_bytes([trns[0], trns[1]]))
    } else {
        None
    };
    let transparent_rgb: Option<(u16, u16, u16)> = if color_type == 2 && trns.len() >= 6 {
        Some((
            u16::from_be_bytes([trns[0], trns[1]]),
            u16::from_be_bytes([trns[2], trns[3]]),
            u16::from_be_bytes([trns[4], trns[5]]),
        ))
    } else {
        None
    };

    for px in 0..pass_w {
        let fx = x_origin + px * x_step;
        if fx >= full_w {
            break;
        }
        let out_off = (y_full * full_w + fx) * 4;
        let (r, g, b, a) = match (color_type, bit_depth) {
            (0, 1 | 2 | 4) => {
                let raw_s = extract_subbyte_sample(row, px, bit_depth);
                let g8 = scale_subbyte_gray(raw_s, bit_depth);
                let alpha = if transparent_gray == Some(raw_s as u16) {
                    0
                } else {
                    255
                };
                (g8, g8, g8, alpha)
            }
            (0, 8) => {
                let g8 = row[px];
                let alpha = if transparent_gray == Some(g8 as u16) {
                    0
                } else {
                    255
                };
                (g8, g8, g8, alpha)
            }
            (0, 16) => {
                let s16 = u16::from_be_bytes([row[px * 2], row[px * 2 + 1]]);
                let g8 = (s16 >> 8) as u8;
                let alpha = if transparent_gray == Some(s16) {
                    0
                } else {
                    255
                };
                (g8, g8, g8, alpha)
            }
            (2, 8) => {
                let r8 = row[px * 3];
                let g8 = row[px * 3 + 1];
                let b8 = row[px * 3 + 2];
                let alpha = if transparent_rgb == Some((r8 as u16, g8 as u16, b8 as u16)) {
                    0
                } else {
                    255
                };
                (r8, g8, b8, alpha)
            }
            (2, 16) => {
                let base = px * 6;
                let r16 = u16::from_be_bytes([row[base], row[base + 1]]);
                let g16 = u16::from_be_bytes([row[base + 2], row[base + 3]]);
                let b16 = u16::from_be_bytes([row[base + 4], row[base + 5]]);
                let alpha = if transparent_rgb == Some((r16, g16, b16)) {
                    0
                } else {
                    255
                };
                ((r16 >> 8) as u8, (g16 >> 8) as u8, (b16 >> 8) as u8, alpha)
            }
            (3, 1 | 2 | 4 | 8) => {
                let idx = extract_subbyte_sample(row, px, bit_depth) as usize;
                let rgb = palette
                    .get(idx)
                    .ok_or(ImageError::CorruptHeader("PNG palette index out of bounds"))?;
                let alpha = trns.get(idx).copied().unwrap_or(255);
                (rgb[0], rgb[1], rgb[2], alpha)
            }
            (4, 8) => {
                let g8 = row[px * 2];
                let a8 = row[px * 2 + 1];
                (g8, g8, g8, a8)
            }
            (4, 16) => {
                let g8 = row[px * 4];
                let a8 = row[px * 4 + 2];
                (g8, g8, g8, a8)
            }
            (6, 8) => {
                let base = px * 4;
                (row[base], row[base + 1], row[base + 2], row[base + 3])
            }
            (6, 16) => {
                let base = px * 8;
                (row[base], row[base + 2], row[base + 4], row[base + 6])
            }
            _ => return Err(ImageError::UnsupportedFeature("PNG color/depth pair")),
        };
        dst_rgba[out_off] = r;
        dst_rgba[out_off + 1] = g;
        dst_rgba[out_off + 2] = b;
        dst_rgba[out_off + 3] = a;
    }
    Ok(())
}

pub fn decode_png(bytes: &[u8], budget: &SecurityBudget) -> Result<RasterImage, ImageError> {
    budget.validate()?;
    budget.check_entry_bytes(bytes.len())?;
    if bytes.len() < 33 || bytes[..8] != PNG_SIGNATURE {
        return Err(ImageError::CorruptHeader("PNG invalid 8-byte signature"));
    }

    let mut pos = 8usize;
    let mut seen_ihdr = false;
    let mut seen_iend = false;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut bit_depth = 8u8;
    let mut color_type = 6u8;
    let mut interlace = 0u8;

    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat_concat: Vec<u8> = Vec::new();
    let mut dpi = PhysicalDpi::default();
    let mut orientation = ExifOrientation::Normal;
    let mut icc_profile: Option<Vec<u8>> = None;
    let mut cicp: Option<(u8, u8, u8, u8)> = None;
    let mut has_srgb_chunk = false;
    let mut gama_scaled: Option<u32> = None;
    let mut chrm: Option<PngChrm> = None;
    let mut text_metadata: BTreeMap<String, String> = BTreeMap::new();

    while pos + 12 <= bytes.len() {
        let clen = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let tag = [
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(clen)
            .ok_or(ImageError::CorruptHeader("PNG chunk length overflow"))?;
        if data_end + 4 > bytes.len() {
            return Err(ImageError::UnexpectedEof("PNG chunk payload"));
        }
        let payload = &bytes[data_start..data_end];
        let expected_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        let actual_crc = crc32_png_pair(&tag, payload);
        if actual_crc != expected_crc {
            return Err(ImageError::ChecksumMismatch {
                context: "PNG chunk CRC-32",
                expected: expected_crc,
                actual: actual_crc,
            });
        }

        match &tag {
            b"IHDR" => {
                if seen_ihdr || clen != 13 {
                    return Err(ImageError::CorruptHeader("PNG duplicate or malformed IHDR"));
                }
                width = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
                height = u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]);
                budget.check_image_dimensions(width, height)?;
                bit_depth = payload[8];
                color_type = payload[9];
                if payload[10] != 0 || payload[11] != 0 || payload[12] > 1 {
                    return Err(ImageError::CorruptHeader("PNG IHDR invalid method flags"));
                }
                interlace = payload[12];
                seen_ihdr = true;
            }
            b"PLTE" => {
                if clen == 0 || !clen.is_multiple_of(3) || clen > 768 {
                    return Err(ImageError::CorruptHeader("PNG malformed PLTE"));
                }
                palette.clear();
                for rgb in payload.as_chunks::<3>().0 {
                    palette.push([rgb[0], rgb[1], rgb[2]]);
                }
            }
            b"tRNS" => {
                trns = payload.to_vec();
            }
            b"pHYs" if clen == 9 => {
                let px = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let py = u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]);
                if payload[8] == 1 && px > 0 && py > 0 {
                    dpi = PhysicalDpi::sanitized((px as f32) * 0.0254, (py as f32) * 0.0254);
                }
            }
            b"eXIf" => {
                if let Some(ex) = parse_exif_tiff_block(payload) {
                    orientation = ex.orientation;
                    if let Some(edpi) = ex.dpi {
                        dpi = edpi;
                    }
                }
            }
            b"cICP" if clen == 4 => {
                cicp = Some((payload[0], payload[1], payload[2], payload[3]));
            }
            b"sRGB" if clen == 1 => {
                has_srgb_chunk = true;
            }
            b"gAMA" if clen == 4 => {
                gama_scaled = Some(u32::from_be_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
            }
            b"cHRM" if clen == 32 => {
                chrm = PngChrm::from_chunk(payload);
            }
            b"iCCP" => {
                if let Some(nul) = payload.iter().position(|&b| b == 0) {
                    if nul + 2 < payload.len() && payload[nul + 1] == 0 {
                        if let Ok(prof) =
                            zlib_decompress(&payload[nul + 2..], 4096, budget.max_entry_bytes())
                        {
                            icc_profile = Some(prof);
                        }
                    }
                }
            }
            b"tEXt" => {
                if let Some(nul) = payload.iter().position(|&b| b == 0) {
                    if let (Ok(k), Ok(v)) = (
                        std::str::from_utf8(&payload[..nul]),
                        std::str::from_utf8(&payload[nul + 1..]),
                    ) {
                        text_metadata.insert(k.to_string(), v.to_string());
                    }
                }
            }
            b"zTXt" => {
                if let Some(nul) = payload.iter().position(|&b| b == 0) {
                    if nul + 2 <= payload.len() && payload[nul + 1] == 0 {
                        if let Ok(k) = std::str::from_utf8(&payload[..nul]) {
                            if let Ok(dec) = zlib_decompress(&payload[nul + 2..], 256, 1024 * 1024)
                            {
                                if let Ok(v) = String::from_utf8(dec) {
                                    text_metadata.insert(k.to_string(), v);
                                }
                            }
                        }
                    }
                }
            }
            b"IDAT" => {
                idat_concat.extend_from_slice(payload);
            }
            b"IEND" => {
                seen_iend = true;
                break;
            }
            _ => {}
        }

        pos = data_end + 4;
    }

    if !seen_ihdr || !seen_iend || idat_concat.is_empty() {
        return Err(ImageError::CorruptHeader("PNG missing IHDR, IDAT, or IEND"));
    }
    if color_type == 3 && palette.is_empty() {
        return Err(ImageError::CorruptHeader("PNG indexed color missing PLTE"));
    }

    let channels_per_px: usize = match color_type {
        0 | 3 => 1,
        4 => 2,
        2 => 3,
        6 => 4,
        _ => return Err(ImageError::CorruptHeader("PNG invalid color_type")),
    };
    let bits_per_pixel = channels_per_px * (bit_depth as usize);
    let bpp = bits_per_pixel.div_ceil(8).max(1);

    let w = width as usize;
    let h = height as usize;
    let expected_raw = if interlace == 0 {
        let row_bytes = (w * bits_per_pixel).div_ceil(8);
        h.saturating_mul(row_bytes + 1)
    } else {
        let mut sum = 0usize;
        for pass in 0..7 {
            let pw = (w + ADAM7_X_STEP[pass] - 1 - ADAM7_X_ORIGIN[pass]) / ADAM7_X_STEP[pass];
            let ph = (h + ADAM7_Y_STEP[pass] - 1 - ADAM7_Y_ORIGIN[pass]) / ADAM7_Y_STEP[pass];
            if w > ADAM7_X_ORIGIN[pass] && h > ADAM7_Y_ORIGIN[pass] && pw > 0 && ph > 0 {
                let rb = (pw * bits_per_pixel).div_ceil(8);
                sum = sum.saturating_add(ph * (rb + 1));
            }
        }
        sum
    };

    let max_out = expected_raw
        .saturating_add(4096)
        .min(budget.max_total_bytes());
    let inflated = zlib_decompress(&idat_concat, expected_raw, max_out)?;
    if inflated.len() < expected_raw {
        return Err(ImageError::UnexpectedEof("PNG decompressed scanlines"));
    }

    let mut rgba = vec![0u8; w * h * 4];
    let mut cursor = 0usize;

    if interlace == 0 {
        let row_bytes = (w * bits_per_pixel).div_ceil(8);
        let mut prev_row = vec![0u8; row_bytes];
        let mut cur_row = vec![0u8; row_bytes];
        for y in 0..h {
            let ftype = inflated[cursor];
            let raw_slice = &inflated[cursor + 1..cursor + 1 + row_bytes];
            cursor += 1 + row_bytes;
            unfilter_scanline(ftype, raw_slice, &prev_row, &mut cur_row, bpp)?;
            expand_row_to_rgba(
                &cur_row, w, color_type, bit_depth, &palette, &trns, &mut rgba, 0, 1, w, y,
            )?;
            std::mem::swap(&mut prev_row, &mut cur_row);
        }
    } else {
        for pass in 0..7 {
            if w <= ADAM7_X_ORIGIN[pass] || h <= ADAM7_Y_ORIGIN[pass] {
                continue;
            }
            let pw = (w - ADAM7_X_ORIGIN[pass]).div_ceil(ADAM7_X_STEP[pass]);
            let ph = (h - ADAM7_Y_ORIGIN[pass]).div_ceil(ADAM7_Y_STEP[pass]);
            if pw == 0 || ph == 0 {
                continue;
            }
            let row_bytes = (pw * bits_per_pixel).div_ceil(8);
            let mut prev_row = vec![0u8; row_bytes];
            let mut cur_row = vec![0u8; row_bytes];
            for py in 0..ph {
                if cursor + 1 + row_bytes > inflated.len() {
                    return Err(ImageError::UnexpectedEof("PNG Adam7 pass scanline"));
                }
                let ftype = inflated[cursor];
                let raw_slice = &inflated[cursor + 1..cursor + 1 + row_bytes];
                cursor += 1 + row_bytes;
                unfilter_scanline(ftype, raw_slice, &prev_row, &mut cur_row, bpp)?;
                let y_full = ADAM7_Y_ORIGIN[pass] + py * ADAM7_Y_STEP[pass];
                expand_row_to_rgba(
                    &cur_row,
                    pw,
                    color_type,
                    bit_depth,
                    &palette,
                    &trns,
                    &mut rgba,
                    ADAM7_X_ORIGIN[pass],
                    ADAM7_X_STEP[pass],
                    w,
                    y_full,
                )?;
                std::mem::swap(&mut prev_row, &mut cur_row);
            }
        }
    }

    if let Some((primaries, transfer, matrix_coeff, _full_range)) = cicp {
        if matrix_coeff == 0 {
            apply_cicp_to_rgba(&mut rgba, primaries, transfer);
        }
    } else if let Some(ref prof) = icc_profile {
        apply_icc_profile_to_rgba(&mut rgba, prof, budget)?;
    } else if !has_srgb_chunk {
        if let Some(xform) = build_png_gama_chrm_to_srgb(gama_scaled, chrm) {
            xform.apply_rgba_in_place(&mut rgba);
        }
    }

    let (final_w, final_h, final_rgba) =
        apply_exif_orientation_rgba(width, height, &rgba, orientation);
    let color_model = match color_type {
        0 => ColorModel::Grayscale,
        2 => ColorModel::Rgb,
        3 => ColorModel::IndexedPalette,
        4 => ColorModel::GrayAlpha,
        _ => ColorModel::Rgba,
    };
    let has_alpha = color_model.has_alpha() || !trns.is_empty();

    Ok(RasterImage {
        format: ImageFormat::Png,
        width: final_w,
        height: final_h,
        rgba: final_rgba,
        original_color_model: color_model,
        original_bit_depth: bit_depth,
        has_alpha,
        dpi,
        exif_orientation_applied: orientation,
        icc_profile,
        text_metadata,
    })
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let crc = crc32_png_pair(tag, payload);
    out.extend_from_slice(&crc.to_be_bytes());
}

#[inline]
fn filter_sad_score(buf: &[u8]) -> u64 {
    let mut sum = 0u64;
    for &b in buf {
        let signed = b as i8;
        sum += (signed as i32).unsigned_abs() as u64;
    }
    sum
}

pub fn encode_png_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    dpi: Option<PhysicalDpi>,
) -> Result<Vec<u8>, ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::InvalidDimensions { width, height });
    }
    let w = width as usize;
    let h = height as usize;
    let expected = w
        .checked_mul(h)
        .and_then(|px| px.checked_mul(4))
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    if rgba.len() < expected {
        return Err(ImageError::UnexpectedEof("encode_png_rgba pixel slice"));
    }

    let all_opaque = rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255);
    let (color_type, bpp): (u8, usize) = if all_opaque { (2, 3) } else { (6, 4) };
    let row_len = w * bpp;

    let mut filtered_stream = Vec::with_capacity(h * (row_len + 1));
    let mut prev_row = vec![0u8; row_len];
    let mut cur_row = vec![0u8; row_len];
    let mut candidates = [
        vec![0u8; row_len],
        vec![0u8; row_len],
        vec![0u8; row_len],
        vec![0u8; row_len],
        vec![0u8; row_len],
    ];

    for y in 0..h {
        let src_off = y * w * 4;
        if bpp == 4 {
            cur_row.copy_from_slice(&rgba[src_off..src_off + row_len]);
        } else {
            for x in 0..w {
                cur_row[x * 3] = rgba[src_off + x * 4];
                cur_row[x * 3 + 1] = rgba[src_off + x * 4 + 1];
                cur_row[x * 3 + 2] = rgba[src_off + x * 4 + 2];
            }
        }

        candidates[0].copy_from_slice(&cur_row);
        for i in 0..row_len {
            let left = if i >= bpp { cur_row[i - bpp] } else { 0 };
            let up = prev_row[i];
            let up_left = if i >= bpp { prev_row[i - bpp] } else { 0 };
            candidates[1][i] = cur_row[i].wrapping_sub(left);
            candidates[2][i] = cur_row[i].wrapping_sub(up);
            candidates[3][i] = cur_row[i].wrapping_sub((((left as u16) + (up as u16)) >> 1) as u8);
            candidates[4][i] = cur_row[i].wrapping_sub(paeth_predictor(left, up, up_left));
        }

        let mut best_f = 0usize;
        let mut best_score = filter_sad_score(&candidates[0]);
        for (f, cand) in candidates.iter().enumerate().skip(1) {
            let sc = filter_sad_score(cand);
            if sc < best_score {
                best_score = sc;
                best_f = f;
            }
        }

        filtered_stream.push(best_f as u8);
        filtered_stream.extend_from_slice(&candidates[best_f]);
        std::mem::swap(&mut prev_row, &mut cur_row);
    }

    let compressed = zlib_compress(&filtered_stream);
    let mut out = Vec::with_capacity(compressed.len() + 96);
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = color_type;
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;
    write_png_chunk(&mut out, b"IHDR", &ihdr);

    if let Some(d) = dpi {
        let ppu_x = ((d.x_dpi.max(1.0) / 0.0254).round() as u32).max(1);
        let ppu_y = ((d.y_dpi.max(1.0) / 0.0254).round() as u32).max(1);
        let mut phys = [0u8; 9];
        phys[0..4].copy_from_slice(&ppu_x.to_be_bytes());
        phys[4..8].copy_from_slice(&ppu_y.to_be_bytes());
        phys[8] = 1;
        write_png_chunk(&mut out, b"pHYs", &phys);
    }

    write_png_chunk(&mut out, b"IDAT", &compressed);
    write_png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}
