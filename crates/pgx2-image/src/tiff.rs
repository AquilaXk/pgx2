#![forbid(unsafe_code)]

use crate::exif::apply_exif_orientation_rgba;
use crate::header::{ColorModel, ExifOrientation, ImageError, ImageFormat, PhysicalDpi};
use crate::zlib::{inflate_deflate, zlib_compress, zlib_decompress};
use crate::RasterImage;
use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiffCompression {
    Uncompressed,
    PackBits,
    Deflate,
}

fn decode_packbits(src: &[u8], expected_max: usize) -> Result<Vec<u8>, ImageError> {
    let mut out = Vec::with_capacity(expected_max.min(1024 * 1024));
    let mut i = 0usize;
    while i < src.len() && out.len() < expected_max {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let count = (n as usize) + 1;
            if i + count > src.len() {
                return Err(ImageError::UnexpectedEof("TIFF PackBits literal run"));
            }
            let take = count.min(expected_max - out.len());
            out.extend_from_slice(&src[i..i + take]);
            i += count;
        } else if n != -128 {
            let count = ((1i32 - (n as i32)) as usize).min(expected_max - out.len());
            if i >= src.len() {
                return Err(ImageError::UnexpectedEof("TIFF PackBits repeat byte"));
            }
            let val = src[i];
            i += 1;
            out.resize(out.len() + count, val);
        }
    }
    Ok(out)
}

fn encode_packbits_row(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0usize;
    while i < row.len() {
        let mut run = 1usize;
        while i + run < row.len() && run < 128 && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 3 {
            out.push((1i32 - (run as i32)) as i8 as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        let lit_start = i;
        i += 1;
        while i < row.len() && (i - lit_start) < 128 {
            if i + 2 < row.len() && row[i] == row[i + 1] && row[i] == row[i + 2] {
                break;
            }
            i += 1;
        }
        let lit_len = i - lit_start;
        out.push((lit_len - 1) as u8);
        out.extend_from_slice(&row[lit_start..lit_start + lit_len]);
    }
}

struct MsbBitReader<'a> {
    src: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u32,
}

impl<'a> MsbBitReader<'a> {
    fn new(src: &'a [u8]) -> Self {
        Self {
            src,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    fn read_bits(&mut self, n: u32) -> Option<u16> {
        while self.bits < n {
            if self.pos >= self.src.len() {
                return None;
            }
            self.buf = (self.buf << 8) | (self.src[self.pos] as u64);
            self.pos += 1;
            self.bits += 8;
        }
        self.bits -= n;
        let mask = (1u64 << n) - 1;
        Some(((self.buf >> self.bits) & mask) as u16)
    }
}

fn decode_tiff_lzw_msb(src: &[u8], max_out: usize) -> Result<Vec<u8>, ImageError> {
    const CLEAR_CODE: u16 = 256;
    const EOI_CODE: u16 = 257;

    let mut br = MsbBitReader::new(src);
    let mut out = Vec::with_capacity(max_out.min(512 * 1024));

    let mut prefix = vec![0u16; 4096];
    let mut suffix = vec![0u8; 4096];
    let mut length = vec![0u16; 4096];
    for c in 0..256usize {
        suffix[c] = c as u8;
        length[c] = 1;
    }

    let mut code_size = 9u32;
    let mut next_code = 258u16;
    let mut prev_code: Option<u16> = None;
    let mut scratch = Vec::with_capacity(4096);

    while out.len() < max_out {
        let code = match br.read_bits(code_size) {
            Some(c) => c,
            None => break,
        };
        if code == EOI_CODE {
            break;
        }
        if code == CLEAR_CODE {
            code_size = 9;
            next_code = 258;
            prev_code = None;
            continue;
        }

        scratch.clear();
        let first_byte: u8;

        if (code as usize) < (next_code as usize) {
            let mut cur = code;
            while cur >= 258 {
                scratch.push(suffix[cur as usize]);
                cur = prefix[cur as usize];
            }
            first_byte = cur as u8;
            scratch.push(first_byte);
            scratch.reverse();
        } else if code == next_code {
            let p = prev_code.ok_or(ImageError::EntropyDecodeFault(
                "TIFF LZW KwKwK without prev",
            ))?;
            let mut cur = p;
            while cur >= 258 {
                scratch.push(suffix[cur as usize]);
                cur = prefix[cur as usize];
            }
            first_byte = cur as u8;
            scratch.push(first_byte);
            scratch.reverse();
            scratch.push(first_byte);
        } else {
            return Err(ImageError::EntropyDecodeFault("TIFF LZW code > next_code"));
        }

        let take = scratch.len().min(max_out - out.len());
        out.extend_from_slice(&scratch[..take]);

        if let Some(p) = prev_code {
            if next_code < 4096 {
                let idx = next_code as usize;
                prefix[idx] = p;
                suffix[idx] = first_byte;
                length[idx] = length[p as usize].saturating_add(1);
                next_code += 1;

                let early_threshold = (1u16 << code_size) - 1;
                if next_code >= early_threshold && code_size < 12 {
                    code_size += 1;
                }
            }
        }
        prev_code = Some(code);
    }

    Ok(out)
}

fn decompress_tiff_chunk(
    compression: u16,
    raw: &[u8],
    expected_bytes: usize,
) -> Result<Vec<u8>, ImageError> {
    let limit = expected_bytes.saturating_add(4096);
    match compression {
        1 => Ok(raw.to_vec()),
        5 => decode_tiff_lzw_msb(raw, limit),
        8 | 32946 => {
            if raw.len() >= 2
                && (raw[0] & 0x0F) == 8
                && ((raw[0] as u16) << 8 | raw[1] as u16).is_multiple_of(31)
            {
                zlib_decompress(raw, expected_bytes, limit)
                    .or_else(|_| inflate_deflate(raw, expected_bytes, limit))
            } else {
                inflate_deflate(raw, expected_bytes, limit)
            }
        }
        32773 => decode_packbits(raw, limit),
        _ => Err(ImageError::UnsupportedFeature("TIFF compression scheme")),
    }
}

fn apply_horizontal_differencing_predictor(
    buf: &mut [u8],
    row_width_px: usize,
    rows: usize,
    samples_per_pixel: usize,
    bits_per_sample: u16,
    le: bool,
) {
    let spp = samples_per_pixel.max(1);
    if bits_per_sample == 8 {
        let row_bytes = row_width_px * spp;
        for r in 0..rows {
            let base = r * row_bytes;
            if base + row_bytes > buf.len() {
                break;
            }
            for i in spp..row_bytes {
                buf[base + i] = buf[base + i].wrapping_add(buf[base + i - spp]);
            }
        }
    } else if bits_per_sample == 16 {
        let row_bytes = row_width_px * spp * 2;
        let stride = spp * 2;
        for r in 0..rows {
            let base = r * row_bytes;
            if base + row_bytes > buf.len() {
                break;
            }
            let mut i = stride;
            while i + 1 < row_bytes {
                let prev = if le {
                    u16::from_le_bytes([buf[base + i - stride], buf[base + i - stride + 1]])
                } else {
                    u16::from_be_bytes([buf[base + i - stride], buf[base + i - stride + 1]])
                };
                let cur = if le {
                    u16::from_le_bytes([buf[base + i], buf[base + i + 1]])
                } else {
                    u16::from_be_bytes([buf[base + i], buf[base + i + 1]])
                };
                let sum = cur.wrapping_add(prev);
                let enc = if le {
                    sum.to_le_bytes()
                } else {
                    sum.to_be_bytes()
                };
                buf[base + i] = enc[0];
                buf[base + i + 1] = enc[1];
                i += 2;
            }
        }
    }
}

pub fn decode_tiff(bytes: &[u8], budget: &SecurityBudget) -> Result<RasterImage, ImageError> {
    budget.validate()?;
    budget.check_entry_bytes(bytes.len())?;
    if bytes.len() < 8 {
        return Err(ImageError::UnexpectedEof("TIFF header"));
    }
    let le = match &bytes[..4] {
        [b'I', b'I', 0x2A, 0x00] => true,
        [b'M', b'M', 0x00, 0x2A] => false,
        _ => {
            return Err(ImageError::CorruptHeader(
                "TIFF invalid byte-order signature",
            ))
        }
    };

    let rd_u16 = |off: usize| -> Result<u16, ImageError> {
        if off + 2 > bytes.len() {
            return Err(ImageError::UnexpectedEof("TIFF u16"));
        }
        Ok(if le {
            u16::from_le_bytes([bytes[off], bytes[off + 1]])
        } else {
            u16::from_be_bytes([bytes[off], bytes[off + 1]])
        })
    };
    let rd_u32 = |off: usize| -> Result<u32, ImageError> {
        if off + 4 > bytes.len() {
            return Err(ImageError::UnexpectedEof("TIFF u32"));
        }
        let b = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
        Ok(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };

    let read_u32_array = |etype: u16, count: u32, val_pos: usize| -> Result<Vec<u32>, ImageError> {
        let cnt = count as usize;
        let elem_sz = match etype {
            1 => 1usize,
            3 => 2usize,
            4 => 4usize,
            _ => return Ok(Vec::new()),
        };
        let total_sz = cnt.saturating_mul(elem_sz);
        let base = if total_sz <= 4 {
            val_pos
        } else {
            rd_u32(val_pos)? as usize
        };
        if base.saturating_add(total_sz) > bytes.len() {
            return Err(ImageError::UnexpectedEof("TIFF tag array"));
        }
        let mut arr = Vec::with_capacity(cnt);
        for k in 0..cnt {
            let p = base + k * elem_sz;
            let v = match etype {
                1 => bytes[p] as u32,
                3 => rd_u16(p)? as u32,
                _ => rd_u32(p)?,
            };
            arr.push(v);
        }
        Ok(arr)
    };

    let ifd_off = rd_u32(4)? as usize;
    if ifd_off + 2 > bytes.len() {
        return Err(ImageError::UnexpectedEof("TIFF IFD0"));
    }
    let entry_count = rd_u16(ifd_off)? as usize;
    if ifd_off + 2 + entry_count * 12 > bytes.len() {
        return Err(ImageError::UnexpectedEof("TIFF IFD0 entries"));
    }

    let mut width = 0u32;
    let mut height = 0u32;
    let mut bits_per_sample = 8u16;
    let mut compression = 1u16;
    let mut photometric = 2u16;
    let mut orientation = ExifOrientation::Normal;
    let mut samples_per_pixel = 1usize;
    let mut rows_per_strip = u32::MAX;
    let mut strip_offsets: Vec<u32> = Vec::new();
    let mut strip_byte_counts: Vec<u32> = Vec::new();
    let mut tile_w = 0u32;
    let mut tile_h = 0u32;
    let mut tile_offsets: Vec<u32> = Vec::new();
    let mut tile_byte_counts: Vec<u32> = Vec::new();
    let mut predictor = 1u16;
    let mut color_map: Vec<u16> = Vec::new();
    let mut planar_config = 1u16;
    let mut extra_samples = 0u16;
    let mut x_res: Option<f32> = None;
    let mut y_res: Option<f32> = None;
    let mut res_unit = 2u16;
    let mut icc_profile: Option<Vec<u8>> = None;
    let mut text_metadata: BTreeMap<String, String> = BTreeMap::new();

    for i in 0..entry_count {
        let e = ifd_off + 2 + i * 12;
        let tag = rd_u16(e)?;
        let etype = rd_u16(e + 2)?;
        let count = rd_u32(e + 4)?;
        let vp = e + 8;

        match tag {
            256 => width = *read_u32_array(etype, count, vp)?.first().unwrap_or(&0),
            257 => height = *read_u32_array(etype, count, vp)?.first().unwrap_or(&0),
            258 => {
                if let Some(&b0) = read_u32_array(etype, count, vp)?.first() {
                    bits_per_sample = b0 as u16;
                }
            }
            259 => compression = *read_u32_array(etype, count, vp)?.first().unwrap_or(&1) as u16,
            262 => photometric = *read_u32_array(etype, count, vp)?.first().unwrap_or(&2) as u16,
            270 | 305 if etype == 2 && count > 0 => {
                let slen = count as usize;
                let off = if slen <= 4 { vp } else { rd_u32(vp)? as usize };
                if off + slen <= bytes.len() {
                    let raw_s = bytes[off..off + slen]
                        .split(|&b| b == 0)
                        .next()
                        .unwrap_or(&[]);
                    if let Ok(s) = std::str::from_utf8(raw_s) {
                        let key = if tag == 270 {
                            "ImageDescription"
                        } else {
                            "Software"
                        };
                        text_metadata.insert(key.to_string(), s.trim().to_string());
                    }
                }
            }
            273 => strip_offsets = read_u32_array(etype, count, vp)?,
            274 => {
                let o = *read_u32_array(etype, count, vp)?.first().unwrap_or(&1) as u16;
                orientation = ExifOrientation::from_u16(o);
            }
            277 => {
                samples_per_pixel =
                    *read_u32_array(etype, count, vp)?.first().unwrap_or(&1) as usize;
            }
            278 => {
                rows_per_strip = *read_u32_array(etype, count, vp)?
                    .first()
                    .unwrap_or(&u32::MAX)
            }
            279 => strip_byte_counts = read_u32_array(etype, count, vp)?,
            282 | 283 if etype == 5 => {
                let roff = rd_u32(vp)? as usize;
                if roff + 8 <= bytes.len() {
                    let num = rd_u32(roff)?;
                    let den = rd_u32(roff + 4)?;
                    if den > 0 {
                        let v = (num as f32) / (den as f32);
                        if tag == 282 {
                            x_res = Some(v);
                        } else {
                            y_res = Some(v);
                        }
                    }
                }
            }
            284 => planar_config = *read_u32_array(etype, count, vp)?.first().unwrap_or(&1) as u16,
            296 => res_unit = *read_u32_array(etype, count, vp)?.first().unwrap_or(&2) as u16,
            317 => predictor = *read_u32_array(etype, count, vp)?.first().unwrap_or(&1) as u16,
            320 if etype == 3 => {
                color_map = read_u32_array(etype, count, vp)?
                    .into_iter()
                    .map(|v| v as u16)
                    .collect();
            }
            322 => tile_w = *read_u32_array(etype, count, vp)?.first().unwrap_or(&0),
            323 => tile_h = *read_u32_array(etype, count, vp)?.first().unwrap_or(&0),
            324 => tile_offsets = read_u32_array(etype, count, vp)?,
            325 => tile_byte_counts = read_u32_array(etype, count, vp)?,
            338 => extra_samples = *read_u32_array(etype, count, vp)?.first().unwrap_or(&0) as u16,
            34675 => {
                let len = count as usize;
                let off = if len <= 4 { vp } else { rd_u32(vp)? as usize };
                if off + len <= bytes.len() {
                    icc_profile = Some(bytes[off..off + len].to_vec());
                }
            }
            _ => {}
        }
    }

    budget.check_image_dimensions(width, height)?;
    if planar_config != 1 {
        return Err(ImageError::UnsupportedFeature(
            "TIFF separate planar configuration",
        ));
    }
    if !matches!(bits_per_sample, 1 | 4 | 8 | 16) {
        return Err(ImageError::UnsupportedFeature("TIFF bits_per_sample"));
    }
    if !(1..=8).contains(&samples_per_pixel) {
        return Err(ImageError::UnsupportedFeature("TIFF samples_per_pixel"));
    }

    let w = width as usize;
    let h = height as usize;
    let bits_per_px = samples_per_pixel
        .checked_mul(bits_per_sample as usize)
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    let full_row_bits = w
        .checked_mul(bits_per_px)
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    let full_row_bytes = full_row_bits.div_ceil(8);
    let raw_image_bytes = h
        .checked_mul(full_row_bytes)
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    budget.check_total_bytes(raw_image_bytes)?;
    let mut raw_image = vec![0u8; raw_image_bytes];

    if !tile_offsets.is_empty() && tile_w > 0 && tile_h > 0 {
        let tw = tile_w as usize;
        let th = tile_h as usize;
        let tile_row_bits = tw
            .checked_mul(bits_per_px)
            .ok_or(ImageError::InvalidDimensions {
                width: tile_w,
                height: tile_h,
            })?;
        let tile_row_bytes = tile_row_bits.div_ceil(8);
        let expected_tile =
            th.checked_mul(tile_row_bytes)
                .ok_or(ImageError::InvalidDimensions {
                    width: tile_w,
                    height: tile_h,
                })?;
        budget.check_total_bytes(expected_tile)?;
        let tiles_across = w.div_ceil(tw);
        for (t_idx, &toff_u32) in tile_offsets.iter().enumerate() {
            let toff = toff_u32 as usize;
            let tlen = tile_byte_counts
                .get(t_idx)
                .copied()
                .unwrap_or((bytes.len().saturating_sub(toff)) as u32)
                as usize;
            let tend = toff
                .checked_add(tlen)
                .ok_or(ImageError::UnexpectedEof("TIFF tile slice"))?;
            if tend > bytes.len() {
                return Err(ImageError::UnexpectedEof("TIFF tile slice"));
            }
            let expected = expected_tile;
            let mut tile_buf = decompress_tiff_chunk(compression, &bytes[toff..tend], expected)?;
            if predictor == 2 {
                apply_horizontal_differencing_predictor(
                    &mut tile_buf,
                    tw,
                    th,
                    samples_per_pixel,
                    bits_per_sample,
                    le,
                );
            }
            let tx0 = (t_idx % tiles_across) * tw;
            let ty0 = (t_idx / tiles_across) * th;
            let copy_px = tw.min(w.saturating_sub(tx0));
            let copy_bytes = (copy_px * bits_per_px).div_ceil(8);
            for ry in 0..th {
                if ty0 + ry >= h || (ry + 1) * tile_row_bytes > tile_buf.len() {
                    break;
                }
                let dst_off = (ty0 + ry) * full_row_bytes + (tx0 * bits_per_px) / 8;
                raw_image[dst_off..dst_off + copy_bytes].copy_from_slice(
                    &tile_buf[ry * tile_row_bytes..ry * tile_row_bytes + copy_bytes],
                );
            }
        }
    } else {
        if strip_offsets.is_empty() {
            return Err(ImageError::CorruptHeader("TIFF missing StripOffsets"));
        }
        let rps = (rows_per_strip.min(height).max(1)) as usize;
        let mut cur_row = 0usize;
        for (s_idx, &soff_u32) in strip_offsets.iter().enumerate() {
            if cur_row >= h {
                break;
            }
            let rows_here = rps.min(h - cur_row);
            let soff = soff_u32 as usize;
            let slen = strip_byte_counts
                .get(s_idx)
                .copied()
                .unwrap_or((bytes.len().saturating_sub(soff)) as u32)
                as usize;
            let send = soff
                .checked_add(slen)
                .ok_or(ImageError::UnexpectedEof("TIFF strip slice"))?;
            if send > bytes.len() {
                return Err(ImageError::UnexpectedEof("TIFF strip slice"));
            }
            let expected = rows_here
                .checked_mul(full_row_bytes)
                .ok_or(ImageError::InvalidDimensions { width, height })?;
            let mut strip_buf = decompress_tiff_chunk(compression, &bytes[soff..send], expected)?;
            if strip_buf.len() < expected {
                return Err(ImageError::UnexpectedEof("TIFF decompressed strip"));
            }
            if predictor == 2 {
                apply_horizontal_differencing_predictor(
                    &mut strip_buf,
                    w,
                    rows_here,
                    samples_per_pixel,
                    bits_per_sample,
                    le,
                );
            }
            let dst_start = cur_row * full_row_bytes;
            raw_image[dst_start..dst_start + expected].copy_from_slice(&strip_buf[..expected]);
            cur_row += rows_here;
        }
    }

    let mut rgba = vec![255u8; w * h * 4];
    let sample8 = |row: &[u8], idx: usize| -> u8 {
        match bits_per_sample {
            1 => {
                let b = (row[idx >> 3] >> (7 - (idx & 7))) & 1;
                if b != 0 {
                    255
                } else {
                    0
                }
            }
            4 => {
                let nib = if (idx & 1) == 0 {
                    (row[idx >> 1] >> 4) & 0x0F
                } else {
                    row[idx >> 1] & 0x0F
                };
                nib * 17
            }
            8 => row[idx],
            16 => {
                let u = if le {
                    u16::from_le_bytes([row[idx * 2], row[idx * 2 + 1]])
                } else {
                    u16::from_be_bytes([row[idx * 2], row[idx * 2 + 1]])
                };
                (u >> 8) as u8
            }
            _ => 0,
        }
    };

    for y in 0..h {
        let row = &raw_image[y * full_row_bytes..(y + 1) * full_row_bytes];
        for x in 0..w {
            let out_off = (y * w + x) * 4;
            let (mut r, mut g, mut b, a) = match photometric {
                0 | 1 => {
                    let raw_g = sample8(row, x * samples_per_pixel);
                    let g8 = if photometric == 0 { 255 - raw_g } else { raw_g };
                    let a8 = if samples_per_pixel >= 2 {
                        sample8(row, x * samples_per_pixel + 1)
                    } else {
                        255
                    };
                    (g8, g8, g8, a8)
                }
                2 => {
                    let base = x * samples_per_pixel;
                    let r8 = sample8(row, base);
                    let g8 = sample8(row, base + 1.min(samples_per_pixel - 1));
                    let b8 = sample8(row, base + 2.min(samples_per_pixel - 1));
                    let a8 = if samples_per_pixel >= 4 {
                        sample8(row, base + 3)
                    } else {
                        255
                    };
                    (r8, g8, b8, a8)
                }
                3 => {
                    let raw_idx = match bits_per_sample {
                        1 => ((row[x >> 3] >> (7 - (x & 7))) & 1) as usize,
                        4 => {
                            if (x & 1) == 0 {
                                ((row[x >> 1] >> 4) & 0x0F) as usize
                            } else {
                                (row[x >> 1] & 0x0F) as usize
                            }
                        }
                        _ => row[x] as usize,
                    };
                    let n_entries = color_map.len() / 3;
                    if n_entries == 0 || raw_idx >= n_entries {
                        return Err(ImageError::CorruptHeader(
                            "TIFF ColorMap index out of bounds",
                        ));
                    }
                    let r8 = (color_map[raw_idx] >> 8) as u8;
                    let g8 = (color_map[n_entries + raw_idx] >> 8) as u8;
                    let b8 = (color_map[2 * n_entries + raw_idx] >> 8) as u8;
                    (r8, g8, b8, 255)
                }
                5 => {
                    let base = x * samples_per_pixel;
                    let c = sample8(row, base) as u32;
                    let m = sample8(row, base + 1.min(samples_per_pixel - 1)) as u32;
                    let yv = sample8(row, base + 2.min(samples_per_pixel - 1)) as u32;
                    let k = if samples_per_pixel >= 4 {
                        sample8(row, base + 3) as u32
                    } else {
                        0
                    };
                    let r8 = (((255 - c) * (255 - k) + 127) / 255) as u8;
                    let g8 = (((255 - m) * (255 - k) + 127) / 255) as u8;
                    let b8 = (((255 - yv) * (255 - k) + 127) / 255) as u8;
                    let a8 = if samples_per_pixel >= 5 {
                        sample8(row, base + 4)
                    } else {
                        255
                    };
                    (r8, g8, b8, a8)
                }
                _ => {
                    return Err(ImageError::UnsupportedFeature(
                        "TIFF photometric interpretation",
                    ))
                }
            };

            if extra_samples == 1 && a > 0 && a < 255 {
                r = (((r as u32) * 255 + (a as u32) / 2) / (a as u32)).min(255) as u8;
                g = (((g as u32) * 255 + (a as u32) / 2) / (a as u32)).min(255) as u8;
                b = (((b as u32) * 255 + (a as u32) / 2) / (a as u32)).min(255) as u8;
            }
            rgba[out_off] = r;
            rgba[out_off + 1] = g;
            rgba[out_off + 2] = b;
            rgba[out_off + 3] = a;
        }
    }

    let dpi = match (x_res, y_res, res_unit) {
        (Some(xr), Some(yr), 3) => PhysicalDpi::sanitized(xr * 2.54, yr * 2.54),
        (Some(xr), Some(yr), _) => PhysicalDpi::sanitized(xr, yr),
        (Some(xr), None, 3) => PhysicalDpi::sanitized(xr * 2.54, xr * 2.54),
        (Some(xr), None, _) => PhysicalDpi::sanitized(xr, xr),
        _ => PhysicalDpi::default(),
    };

    let (final_w, final_h, final_rgba) =
        apply_exif_orientation_rgba(width, height, &rgba, orientation);
    budget.check_image_dimensions(final_w, final_h)?;
    let has_alpha = samples_per_pixel == 2 || samples_per_pixel >= 4 || extra_samples > 0;
    let color_model = match photometric {
        0 | 1 => {
            if has_alpha {
                ColorModel::GrayAlpha
            } else {
                ColorModel::Grayscale
            }
        }
        3 => ColorModel::IndexedPalette,
        5 => ColorModel::Cmyk,
        _ => {
            if has_alpha {
                ColorModel::Rgba
            } else {
                ColorModel::Rgb
            }
        }
    };

    Ok(RasterImage {
        format: ImageFormat::Tiff,
        width: final_w,
        height: final_h,
        rgba: final_rgba,
        original_color_model: color_model,
        original_bit_depth: bits_per_sample as u8,
        has_alpha,
        dpi,
        exif_orientation_applied: orientation,
        icc_profile,
        text_metadata,
    })
}

pub fn encode_tiff_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    compression: TiffCompression,
    dpi: Option<PhysicalDpi>,
) -> Result<Vec<u8>, ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::InvalidDimensions { width, height });
    }
    let w = width as usize;
    let h = height as usize;
    if rgba.len() < w * h * 4 {
        return Err(ImageError::UnexpectedEof("encode_tiff_rgba pixel slice"));
    }

    let (comp_tag, strip_data): (u16, Vec<u8>) = match compression {
        TiffCompression::Uncompressed => (1, rgba[..w * h * 4].to_vec()),
        TiffCompression::PackBits => {
            let mut pb = Vec::with_capacity(w * h * 4);
            let row_len = w * 4;
            for r in 0..h {
                encode_packbits_row(&rgba[r * row_len..(r + 1) * row_len], &mut pb);
            }
            (32773, pb)
        }
        TiffCompression::Deflate => (8, zlib_compress(&rgba[..w * h * 4])),
    };

    let entry_count = 13u16;
    let ifd_off = 8u32;
    let aux_off = ifd_off + 2 + (entry_count as u32) * 12 + 4;
    let bps_off = aux_off;
    let xres_off = bps_off + 8;
    let yres_off = xres_off + 8;
    let data_off = yres_off + 8;

    let mut out = Vec::with_capacity((data_off as usize) + strip_data.len());
    out.extend_from_slice(&[b'I', b'I', 0x2A, 0x00]);
    out.extend_from_slice(&ifd_off.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());

    let push_entry = |dst: &mut Vec<u8>, tag: u16, etype: u16, count: u32, val: u32| {
        dst.extend_from_slice(&tag.to_le_bytes());
        dst.extend_from_slice(&etype.to_le_bytes());
        dst.extend_from_slice(&count.to_le_bytes());
        if etype == 3 && count == 1 {
            dst.extend_from_slice(&(val as u16).to_le_bytes());
            dst.extend_from_slice(&0u16.to_le_bytes());
        } else {
            dst.extend_from_slice(&val.to_le_bytes());
        }
    };

    push_entry(&mut out, 256, 4, 1, width);
    push_entry(&mut out, 257, 4, 1, height);
    push_entry(&mut out, 258, 3, 4, bps_off);
    push_entry(&mut out, 259, 3, 1, comp_tag as u32);
    push_entry(&mut out, 262, 3, 1, 2);
    push_entry(&mut out, 273, 4, 1, data_off);
    push_entry(&mut out, 277, 3, 1, 4);
    push_entry(&mut out, 278, 4, 1, height);
    push_entry(&mut out, 279, 4, 1, strip_data.len() as u32);
    push_entry(&mut out, 282, 5, 1, xres_off);
    push_entry(&mut out, 283, 5, 1, yres_off);
    push_entry(&mut out, 296, 3, 1, 2);
    push_entry(&mut out, 338, 3, 1, 2);

    out.extend_from_slice(&0u32.to_le_bytes());

    for _ in 0..4 {
        out.extend_from_slice(&8u16.to_le_bytes());
    }
    let d = dpi.unwrap_or_default();
    let xn = (d.x_dpi.max(1.0) * 100.0).round() as u32;
    let yn = (d.y_dpi.max(1.0) * 100.0).round() as u32;
    out.extend_from_slice(&xn.to_le_bytes());
    out.extend_from_slice(&100u32.to_le_bytes());
    out.extend_from_slice(&yn.to_le_bytes());
    out.extend_from_slice(&100u32.to_le_bytes());

    out.extend_from_slice(&strip_data);
    Ok(out)
}
