#![forbid(unsafe_code)]

use crate::header::{ColorModel, ExifOrientation, ImageError, ImageFormat, PhysicalDpi};
use crate::RasterImage;
use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;

#[inline]
fn extract_masked_channel(val: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 255;
    }
    let shift = mask.trailing_zeros();
    let shifted = (val & mask) >> shift;
    let max_val = mask >> shift;
    if max_val == 0 {
        0
    } else if max_val == 255 {
        shifted as u8
    } else {
        (((shifted as u64) * 255 + (max_val as u64) / 2) / (max_val as u64)).min(255) as u8
    }
}

/// Computes or performs `decode_bmp` in `bmp`.
pub fn decode_bmp(bytes: &[u8], budget: &SecurityBudget) -> Result<RasterImage, ImageError> {
    budget.check_entry_bytes(bytes.len())?;
    if bytes.len() < 26 || &bytes[..2] != b"BM" {
        return Err(ImageError::CorruptHeader("BMP invalid signature"));
    }

    let pixel_offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]) as usize;
    if 14 + dib_size > bytes.len() || pixel_offset > bytes.len() {
        return Err(ImageError::UnexpectedEof("BMP DIB header"));
    }

    let (width, height, top_down, bpp, compression, clr_used, dpi, masks) = if dib_size == 12 {
        let w = u16::from_le_bytes([bytes[18], bytes[19]]) as u32;
        let h = u16::from_le_bytes([bytes[20], bytes[21]]) as u32;
        let b = u16::from_le_bytes([bytes[24], bytes[25]]);
        (
            w,
            h,
            false,
            b,
            0u32,
            0usize,
            PhysicalDpi::default(),
            (0x00FF_0000u32, 0x0000_FF00u32, 0x0000_00FFu32, 0u32),
        )
    } else if dib_size >= 40 && bytes.len() >= 54 {
        let raw_w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let raw_h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
        if raw_w <= 0 || raw_h == 0 || raw_h == i32::MIN {
            return Err(ImageError::InvalidDimensions {
                width: raw_w.max(0) as u32,
                height: 0,
            });
        }
        let b = u16::from_le_bytes([bytes[28], bytes[29]]);
        let comp = u32::from_le_bytes([bytes[30], bytes[31], bytes[32], bytes[33]]);
        let px = i32::from_le_bytes([bytes[38], bytes[39], bytes[40], bytes[41]]);
        let py = i32::from_le_bytes([bytes[42], bytes[43], bytes[44], bytes[45]]);
        let cu = u32::from_le_bytes([bytes[46], bytes[47], bytes[48], bytes[49]]) as usize;
        let pdpi = if px > 0 && py > 0 {
            PhysicalDpi::sanitized((px as f32) * 0.0254, (py as f32) * 0.0254)
        } else {
            PhysicalDpi::default()
        };

        let default_masks = if b == 16 {
            (0x7C00u32, 0x03E0u32, 0x001Fu32, 0u32)
        } else {
            (
                0x00FF_0000u32,
                0x0000_FF00u32,
                0x0000_00FFu32,
                0xFF00_0000u32,
            )
        };
        let resolved_masks = if (comp == 3 || comp == 6) && bytes.len() >= 66 {
            let m_base = if dib_size >= 52 { 54 } else { 14 + dib_size };
            if m_base + 12 <= bytes.len() {
                let rm = u32::from_le_bytes([
                    bytes[m_base],
                    bytes[m_base + 1],
                    bytes[m_base + 2],
                    bytes[m_base + 3],
                ]);
                let gm = u32::from_le_bytes([
                    bytes[m_base + 4],
                    bytes[m_base + 5],
                    bytes[m_base + 6],
                    bytes[m_base + 7],
                ]);
                let bm = u32::from_le_bytes([
                    bytes[m_base + 8],
                    bytes[m_base + 9],
                    bytes[m_base + 10],
                    bytes[m_base + 11],
                ]);
                let am = if (comp == 6 || dib_size >= 56) && m_base + 16 <= bytes.len() {
                    u32::from_le_bytes([
                        bytes[m_base + 12],
                        bytes[m_base + 13],
                        bytes[m_base + 14],
                        bytes[m_base + 15],
                    ])
                } else {
                    0
                };
                (rm, gm, bm, am)
            } else {
                default_masks
            }
        } else {
            default_masks
        };

        (
            raw_w as u32,
            raw_h.unsigned_abs(),
            raw_h < 0,
            b,
            comp,
            cu,
            pdpi,
            resolved_masks,
        )
    } else {
        return Err(ImageError::UnsupportedFeature("BMP DIB header variant"));
    };

    budget.check_image_dimensions(width, height)?;
    let w = width as usize;
    let h = height as usize;

    let mut palette: Vec<[u8; 4]> = Vec::new();
    if bpp <= 8 {
        let entry_bytes = if dib_size == 12 { 3usize } else { 4usize };
        let max_entries = 1usize << bpp;
        let pal_count = if clr_used > 0 {
            clr_used.min(max_entries)
        } else {
            max_entries
        };
        let pal_off = 14 + dib_size;
        if pal_off + pal_count * entry_bytes > bytes.len() {
            return Err(ImageError::UnexpectedEof("BMP color palette"));
        }
        for i in 0..pal_count {
            let p = pal_off + i * entry_bytes;
            palette.push([bytes[p + 2], bytes[p + 1], bytes[p], 255]);
        }
    }

    let mut rgba = vec![0u8; w * h * 4];
    let map_y = |row_idx: usize| -> usize {
        if top_down {
            row_idx
        } else {
            h - 1 - row_idx
        }
    };

    match compression {
        0 | 3 | 6 => {
            let row_stride = (w * (bpp as usize)).div_ceil(32) * 4;
            if pixel_offset + row_stride * h > bytes.len() {
                return Err(ImageError::UnexpectedEof("BMP uncompressed scanlines"));
            }
            let mut any_nonzero_alpha_32 = false;
            for sr in 0..h {
                let dy = map_y(sr);
                let row =
                    &bytes[pixel_offset + sr * row_stride..pixel_offset + (sr + 1) * row_stride];
                for x in 0..w {
                    let doff = (dy * w + x) * 4;
                    match bpp {
                        1 => {
                            let idx = ((row[x >> 3] >> (7 - (x & 7))) & 1) as usize;
                            let c = palette.get(idx).copied().unwrap_or([0, 0, 0, 255]);
                            rgba[doff..doff + 4].copy_from_slice(&c);
                        }
                        4 => {
                            let idx = if (x & 1) == 0 {
                                ((row[x >> 1] >> 4) & 0x0F) as usize
                            } else {
                                (row[x >> 1] & 0x0F) as usize
                            };
                            let c = palette.get(idx).copied().unwrap_or([0, 0, 0, 255]);
                            rgba[doff..doff + 4].copy_from_slice(&c);
                        }
                        8 => {
                            let idx = row[x] as usize;
                            let c = palette.get(idx).copied().unwrap_or([0, 0, 0, 255]);
                            rgba[doff..doff + 4].copy_from_slice(&c);
                        }
                        16 => {
                            let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) as u32;
                            rgba[doff] = extract_masked_channel(v, masks.0);
                            rgba[doff + 1] = extract_masked_channel(v, masks.1);
                            rgba[doff + 2] = extract_masked_channel(v, masks.2);
                            rgba[doff + 3] = if masks.3 != 0 {
                                extract_masked_channel(v, masks.3)
                            } else {
                                255
                            };
                        }
                        24 => {
                            let p = x * 3;
                            rgba[doff] = row[p + 2];
                            rgba[doff + 1] = row[p + 1];
                            rgba[doff + 2] = row[p];
                            rgba[doff + 3] = 255;
                        }
                        32 => {
                            let p = x * 4;
                            let v =
                                u32::from_le_bytes([row[p], row[p + 1], row[p + 2], row[p + 3]]);
                            rgba[doff] = extract_masked_channel(v, masks.0);
                            rgba[doff + 1] = extract_masked_channel(v, masks.1);
                            rgba[doff + 2] = extract_masked_channel(v, masks.2);
                            let a = if masks.3 != 0 {
                                extract_masked_channel(v, masks.3)
                            } else {
                                row[p + 3]
                            };
                            if a != 0 {
                                any_nonzero_alpha_32 = true;
                            }
                            rgba[doff + 3] = a;
                        }
                        _ => return Err(ImageError::UnsupportedFeature("BMP bits_per_pixel")),
                    }
                }
            }
            if bpp == 32 && compression == 0 && !any_nonzero_alpha_32 {
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
        }
        1 if bpp == 8 => {
            let mut pos = pixel_offset;
            let mut x = 0usize;
            let mut sr = 0usize;
            while pos + 1 < bytes.len() && sr < h {
                let c0 = bytes[pos];
                let c1 = bytes[pos + 1];
                pos += 2;
                if c0 > 0 {
                    let c = palette.get(c1 as usize).copied().unwrap_or([0, 0, 0, 255]);
                    let dy = map_y(sr);
                    for _ in 0..(c0 as usize) {
                        if x < w {
                            let doff = (dy * w + x) * 4;
                            rgba[doff..doff + 4].copy_from_slice(&c);
                            x += 1;
                        }
                    }
                } else {
                    match c1 {
                        0 => {
                            x = 0;
                            sr += 1;
                        }
                        1 => break,
                        2 => {
                            if pos + 2 > bytes.len() {
                                break;
                            }
                            x += bytes[pos] as usize;
                            sr += bytes[pos + 1] as usize;
                            pos += 2;
                        }
                        n => {
                            let cnt = n as usize;
                            if pos + cnt > bytes.len() {
                                break;
                            }
                            let dy = map_y(sr);
                            for k in 0..cnt {
                                if x < w {
                                    let idx = bytes[pos + k] as usize;
                                    let c = palette.get(idx).copied().unwrap_or([0, 0, 0, 255]);
                                    let doff = (dy * w + x) * 4;
                                    rgba[doff..doff + 4].copy_from_slice(&c);
                                    x += 1;
                                }
                            }
                            pos += (cnt + 1) & !1;
                        }
                    }
                }
            }
        }
        _ => return Err(ImageError::UnsupportedFeature("BMP compression method")),
    }

    let has_alpha = bpp == 32 && rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    let color_model = match bpp {
        1 | 4 | 8 => ColorModel::IndexedPalette,
        32 => ColorModel::Rgba,
        _ => ColorModel::Rgb,
    };

    Ok(RasterImage {
        format: ImageFormat::Bmp,
        width,
        height,
        rgba,
        original_color_model: color_model,
        original_bit_depth: (bpp as u8).min(8),
        has_alpha,
        dpi,
        exif_orientation_applied: ExifOrientation::Normal,
        icc_profile: None,
        text_metadata: BTreeMap::new(),
    })
}

/// Computes or performs `encode_bmp_rgba` in `bmp`.
pub fn encode_bmp_rgba(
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
    if rgba.len() < w * h * 4 {
        return Err(ImageError::UnexpectedEof("encode_bmp_rgba pixel slice"));
    }

    let header_size = 14u32 + 108u32;
    let pixel_bytes = (w * h * 4) as u32;
    let file_size = header_size + pixel_bytes;
    let d = dpi.unwrap_or_default();
    let ppm_x = (d.x_dpi / 0.0254).round() as i32;
    let ppm_y = (d.y_dpi / 0.0254).round() as i32;

    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());

    out.extend_from_slice(&108u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&pixel_bytes.to_le_bytes());
    out.extend_from_slice(&ppm_x.to_le_bytes());
    out.extend_from_slice(&ppm_y.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
    out.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
    out.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
    out.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
    out.extend_from_slice(b"sRGB");
    out.resize(header_size as usize, 0);

    for sr in 0..h {
        let sy = h - 1 - sr;
        let row = &rgba[sy * w * 4..(sy + 1) * w * 4];
        for px in row.as_chunks::<4>().0 {
            out.push(px[2]);
            out.push(px[1]);
            out.push(px[0]);
            out.push(px[3]);
        }
    }

    Ok(out)
}
