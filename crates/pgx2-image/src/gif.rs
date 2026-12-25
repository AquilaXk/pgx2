#![forbid(unsafe_code)]

use crate::header::{ColorModel, ExifOrientation, ImageError, ImageFormat, PhysicalDpi};
use crate::RasterImage;
use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;

/// Represents `GifFrame` (gif frame) in `gif`.
#[derive(Debug, Clone, PartialEq)]
pub struct GifFrame {
    pub width: u32,
    pub height: u32,
    pub delay_centisecs: u16,
    pub rgba: Vec<u8>,
}

struct LsbSubBlockReader<'a> {
    src: &'a [u8],
    pos: usize,
    block_rem: usize,
    done: bool,
    buf: u64,
    bits: u32,
}

impl<'a> LsbSubBlockReader<'a> {
    fn new(src: &'a [u8], start: usize) -> Self {
        Self {
            src,
            pos: start,
            block_rem: 0,
            done: false,
            buf: 0,
            bits: 0,
        }
    }

    fn next_subblock_byte(&mut self) -> Option<u8> {
        if self.done {
            return None;
        }
        while self.block_rem == 0 {
            if self.pos >= self.src.len() {
                self.done = true;
                return None;
            }
            let sz = self.src[self.pos] as usize;
            self.pos += 1;
            if sz == 0 {
                self.done = true;
                return None;
            }
            self.block_rem = sz;
        }
        if self.pos >= self.src.len() {
            self.done = true;
            return None;
        }
        let b = self.src[self.pos];
        self.pos += 1;
        self.block_rem -= 1;
        Some(b)
    }

    fn read_bits(&mut self, n: u32) -> Option<u16> {
        while self.bits < n {
            let b = self.next_subblock_byte()?;
            self.buf |= (b as u64) << self.bits;
            self.bits += 8;
        }
        let val = (self.buf & ((1u64 << n) - 1)) as u16;
        self.buf >>= n;
        self.bits -= n;
        Some(val)
    }

    fn skip_to_terminator(&mut self) -> usize {
        if !self.done {
            self.pos = self.pos.saturating_add(self.block_rem);
            self.block_rem = 0;
            while self.pos < self.src.len() {
                let sz = self.src[self.pos] as usize;
                self.pos += 1;
                if sz == 0 {
                    break;
                }
                self.pos = self.pos.saturating_add(sz);
            }
        }
        self.pos.min(self.src.len())
    }
}

fn decode_gif_lzw(
    src: &[u8],
    pos: &mut usize,
    min_code_size: u8,
    expected_pixels: usize,
) -> Result<Vec<u8>, ImageError> {
    if !(2..=8).contains(&min_code_size) {
        return Err(ImageError::CorruptHeader("GIF invalid LZW min_code_size"));
    }
    let clear_code = 1u16 << min_code_size;
    let eoi_code = clear_code + 1;

    let mut br = LsbSubBlockReader::new(src, *pos);
    let mut out = Vec::with_capacity(expected_pixels.min(1_048_576));

    let mut prefix = [0u16; 4096];
    let mut suffix = [0u8; 4096];
    for (i, slot) in suffix.iter_mut().enumerate().take(clear_code as usize) {
        *slot = i as u8;
    }

    let mut code_size = (min_code_size as u32) + 1;
    let mut next_code = eoi_code + 1;
    let mut prev_code: Option<u16> = None;
    let mut scratch = Vec::with_capacity(4096);

    while out.len() < expected_pixels {
        let code = match br.read_bits(code_size) {
            Some(c) => c,
            None => break,
        };
        if code == eoi_code {
            break;
        }
        if code == clear_code {
            code_size = (min_code_size as u32) + 1;
            next_code = eoi_code + 1;
            prev_code = None;
            continue;
        }

        scratch.clear();
        let first_byte: u8;

        if code < clear_code {
            first_byte = code as u8;
            scratch.push(first_byte);
        } else if code < next_code {
            let mut cur = code;
            let mut guard = 0usize;
            while cur >= clear_code && guard < 4096 {
                scratch.push(suffix[cur as usize]);
                cur = prefix[cur as usize];
                guard += 1;
            }
            first_byte = cur as u8;
            scratch.push(first_byte);
            scratch.reverse();
        } else if code == next_code {
            let p =
                prev_code.ok_or(ImageError::EntropyDecodeFault("GIF LZW KwKwK without prev"))?;
            let mut cur = p;
            let mut guard = 0usize;
            while cur >= clear_code && guard < 4096 {
                scratch.push(suffix[cur as usize]);
                cur = prefix[cur as usize];
                guard += 1;
            }
            first_byte = cur as u8;
            scratch.push(first_byte);
            scratch.reverse();
            scratch.push(first_byte);
        } else {
            return Err(ImageError::EntropyDecodeFault("GIF LZW code out of range"));
        }

        let take = scratch.len().min(expected_pixels - out.len());
        out.extend_from_slice(&scratch[..take]);

        if let Some(p) = prev_code {
            if next_code < 4096 {
                prefix[next_code as usize] = p;
                suffix[next_code as usize] = first_byte;
                next_code += 1;
                if next_code == (1u16 << code_size) && code_size < 12 {
                    code_size += 1;
                }
            }
        }
        prev_code = Some(code);
    }

    *pos = br.skip_to_terminator();
    Ok(out)
}

/// Computes or performs `decode_gif_animation` in `gif`.
pub fn decode_gif_animation(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<Vec<GifFrame>, ImageError> {
    budget.check_entry_bytes(bytes.len())?;
    if bytes.len() < 13 || (&bytes[..6] != b"GIF87a" && &bytes[..6] != b"GIF89a") {
        return Err(ImageError::CorruptHeader("GIF invalid magic"));
    }
    let screen_w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let screen_h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    budget.check_image_dimensions(screen_w, screen_h)?;

    let sw = screen_w as usize;
    let sh = screen_h as usize;
    let canvas_bytes =
        sw.checked_mul(sh)
            .and_then(|n| n.checked_mul(4))
            .ok_or(ImageError::InvalidDimensions {
                width: screen_w,
                height: screen_h,
            })?;

    let packed = bytes[10];
    let has_gct = (packed & 0x80) != 0;
    let gct_len = if has_gct {
        1usize << ((packed & 0x07) + 1)
    } else {
        0
    };
    let mut pos = 13usize;
    let mut gct: Vec<[u8; 3]> = Vec::with_capacity(gct_len);
    if has_gct {
        if pos + gct_len * 3 > bytes.len() {
            return Err(ImageError::UnexpectedEof("GIF global color table"));
        }
        for c in bytes[pos..pos + gct_len * 3].as_chunks::<3>().0 {
            gct.push([c[0], c[1], c[2]]);
        }
        pos += gct_len * 3;
    }

    let mut canvas = vec![0u8; canvas_bytes];
    let mut frames: Vec<GifFrame> = Vec::new();
    let mut gce_disposal = 0u8;
    let mut gce_delay = 0u16;
    let mut gce_trans_idx: Option<u8> = None;

    while pos < bytes.len() {
        let intro = bytes[pos];
        pos += 1;
        match intro {
            0x3B => break,
            0x21 => {
                if pos >= bytes.len() {
                    break;
                }
                let ext = bytes[pos];
                pos += 1;
                if ext == 0xF9 && pos + 6 <= bytes.len() && bytes[pos] == 4 {
                    let g_packed = bytes[pos + 1];
                    gce_disposal = (g_packed >> 2) & 0x07;
                    gce_delay = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
                    let trans = bytes[pos + 4];
                    gce_trans_idx = if (g_packed & 0x01) != 0 {
                        Some(trans)
                    } else {
                        None
                    };
                }
                while pos < bytes.len() {
                    let sz = bytes[pos] as usize;
                    pos += 1;
                    if sz == 0 {
                        break;
                    }
                    pos = pos.saturating_add(sz);
                }
            }
            0x2C => {
                if pos + 9 > bytes.len() {
                    return Err(ImageError::UnexpectedEof("GIF image descriptor"));
                }
                let fx = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
                let fy = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
                let fw = u16::from_le_bytes([bytes[pos + 4], bytes[pos + 5]]) as usize;
                let fh = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]) as usize;
                let l_packed = bytes[pos + 8];
                pos += 9;

                if fw == 0
                    || fh == 0
                    || fx.checked_add(fw).is_none_or(|x| x > sw)
                    || fy.checked_add(fh).is_none_or(|y| y > sh)
                {
                    return Err(ImageError::CorruptHeader("GIF frame out of screen bounds"));
                }

                let has_lct = (l_packed & 0x80) != 0;
                let interlaced = (l_packed & 0x40) != 0;
                let mut lct = Vec::new();
                if has_lct {
                    let lct_len = 1usize << ((l_packed & 0x07) + 1);
                    if pos + lct_len * 3 > bytes.len() {
                        return Err(ImageError::UnexpectedEof("GIF local color table"));
                    }
                    for c in bytes[pos..pos + lct_len * 3].as_chunks::<3>().0 {
                        lct.push([c[0], c[1], c[2]]);
                    }
                    pos += lct_len * 3;
                }
                let active_pal = if has_lct { &lct } else { &gct };
                if active_pal.is_empty() {
                    return Err(ImageError::CorruptHeader("GIF missing color table"));
                }
                if pos >= bytes.len() {
                    return Err(ImageError::UnexpectedEof("GIF LZW min_code_size"));
                }
                let min_cs = bytes[pos];
                pos += 1;

                let indices = decode_gif_lzw(bytes, &mut pos, min_cs, fw * fh)?;
                let prev_backup = if gce_disposal == 3 {
                    Some(canvas.clone())
                } else {
                    None
                };

                if !interlaced {
                    for ry in 0..fh {
                        for rx in 0..fw {
                            let s_idx = ry * fw + rx;
                            if s_idx >= indices.len() {
                                break;
                            }
                            let cidx = indices[s_idx];
                            if Some(cidx) == gce_trans_idx {
                                continue;
                            }
                            if let Some(rgb) = active_pal.get(cidx as usize) {
                                let doff = ((fy + ry) * sw + (fx + rx)) * 4;
                                canvas[doff] = rgb[0];
                                canvas[doff + 1] = rgb[1];
                                canvas[doff + 2] = rgb[2];
                                canvas[doff + 3] = 255;
                            }
                        }
                    }
                } else {
                    const PASS_START: [usize; 4] = [0, 4, 2, 1];
                    const PASS_STEP: [usize; 4] = [8, 8, 4, 2];
                    let mut src_row = 0usize;
                    for p in 0..4 {
                        let mut ry = PASS_START[p];
                        while ry < fh {
                            for rx in 0..fw {
                                let s_idx = src_row * fw + rx;
                                if s_idx >= indices.len() {
                                    break;
                                }
                                let cidx = indices[s_idx];
                                if Some(cidx) == gce_trans_idx {
                                    continue;
                                }
                                if let Some(rgb) = active_pal.get(cidx as usize) {
                                    let doff = ((fy + ry) * sw + (fx + rx)) * 4;
                                    canvas[doff] = rgb[0];
                                    canvas[doff + 1] = rgb[1];
                                    canvas[doff + 2] = rgb[2];
                                    canvas[doff + 3] = 255;
                                }
                            }
                            src_row += 1;
                            ry += PASS_STEP[p];
                        }
                    }
                }

                frames.push(GifFrame {
                    width: screen_w,
                    height: screen_h,
                    delay_centisecs: gce_delay,
                    rgba: canvas.clone(),
                });

                match gce_disposal {
                    2 => {
                        for ry in 0..fh {
                            for rx in 0..fw {
                                let doff = ((fy + ry) * sw + (fx + rx)) * 4;
                                canvas[doff..doff + 4].fill(0);
                            }
                        }
                    }
                    3 => {
                        if let Some(prev) = prev_backup {
                            canvas = prev;
                        }
                    }
                    _ => {}
                }

                gce_disposal = 0;
                gce_delay = 0;
                gce_trans_idx = None;

                if frames.len() >= 512 {
                    break;
                }
            }
            _ => break,
        }
    }

    if frames.is_empty() {
        return Err(ImageError::CorruptHeader("GIF contained 0 image frames"));
    }
    Ok(frames)
}

/// Computes or performs `decode_gif` in `gif`.
pub fn decode_gif(bytes: &[u8], budget: &SecurityBudget) -> Result<RasterImage, ImageError> {
    let frames = decode_gif_animation(bytes, budget)?;
    let first = frames
        .into_iter()
        .next()
        .ok_or(ImageError::CorruptHeader("GIF contained 0 image frames"))?;
    let has_alpha = first.rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    Ok(RasterImage {
        format: ImageFormat::Gif,
        width: first.width,
        height: first.height,
        rgba: first.rgba,
        original_color_model: ColorModel::IndexedPalette,
        original_bit_depth: 8,
        has_alpha,
        dpi: PhysicalDpi::default(),
        exif_orientation_applied: ExifOrientation::Normal,
        icc_profile: None,
        text_metadata: BTreeMap::new(),
    })
}

struct GifSubBlockBitWriter {
    blocks: Vec<u8>,
    sub: Vec<u8>,
    buf: u64,
    bits: u32,
}

impl GifSubBlockBitWriter {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            sub: Vec::with_capacity(255),
            buf: 0,
            bits: 0,
        }
    }

    fn push_byte(&mut self, b: u8) {
        self.sub.push(b);
        if self.sub.len() == 255 {
            self.blocks.push(255);
            self.blocks.extend_from_slice(&self.sub);
            self.sub.clear();
        }
    }

    fn write_bits(&mut self, code: u16, n: u32) {
        self.buf |= ((code as u64) & ((1u64 << n) - 1)) << self.bits;
        self.bits += n;
        while self.bits >= 8 {
            let b = (self.buf & 0xFF) as u8;
            self.buf >>= 8;
            self.bits -= 8;
            self.push_byte(b);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.push_byte((self.buf & 0xFF) as u8);
        }
        if !self.sub.is_empty() {
            self.blocks.push(self.sub.len() as u8);
            self.blocks.extend_from_slice(&self.sub);
        }
        self.blocks.push(0);
        self.blocks
    }
}

/// Computes or performs `encode_gif_rgba` in `gif`.
pub fn encode_gif_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, ImageError> {
    if width == 0 || height == 0 || width > 65_535 || height > 65_535 {
        return Err(ImageError::InvalidDimensions { width, height });
    }
    let w = width as usize;
    let h = height as usize;
    let req_bytes = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    if rgba.len() < req_bytes {
        return Err(ImageError::UnexpectedEof("encode_gif_rgba pixel slice"));
    }

    let mut palette = [[0u8; 3]; 256];
    let mut idx = 0usize;
    for r in 0..6u8 {
        for g in 0..7u8 {
            for b in 0..6u8 {
                palette[idx] = [r * 51, (((g as u16) * 255) / 6) as u8, b * 51];
                idx += 1;
            }
        }
    }
    let trans_idx = 255u8;

    let mut has_transparent = false;
    let mut indices = Vec::with_capacity(w * h);
    for px in rgba[..req_bytes].as_chunks::<4>().0 {
        if px[3] < 128 {
            has_transparent = true;
            indices.push(trans_idx);
        } else {
            let ri = (((px[0] as u16) * 5 + 127) / 255) as u8;
            let gi = (((px[1] as u16) * 6 + 127) / 255) as u8;
            let bi = (((px[2] as u16) * 5 + 127) / 255) as u8;
            indices.push(ri * 42 + gi * 6 + bi);
        }
    }

    let mut out = Vec::with_capacity(780 + w * h / 2);
    out.extend_from_slice(b"GIF89a");
    out.extend_from_slice(&(width as u16).to_le_bytes());
    out.extend_from_slice(&(height as u16).to_le_bytes());
    out.push(0xF7);
    out.push(trans_idx);
    out.push(0);
    for rgb in &palette {
        out.extend_from_slice(rgb);
    }

    if has_transparent {
        out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x05, 0x00, 0x00, trans_idx, 0x00]);
    }

    out.push(0x2C);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(width as u16).to_le_bytes());
    out.extend_from_slice(&(height as u16).to_le_bytes());
    out.push(0x00);

    let min_cs = 8u8;
    out.push(min_cs);

    let clear_code = 256u16;
    let eoi_code = 257u16;
    let mut bw = GifSubBlockBitWriter::new();
    let mut code_size = 9u32;
    let mut next_code = 258u16;
    let mut dict: BTreeMap<(u16, u8), u16> = BTreeMap::new();

    bw.write_bits(clear_code, code_size);
    let mut prefix = indices[0] as u16;
    for &k in &indices[1..] {
        if let Some(&hit) = dict.get(&(prefix, k)) {
            prefix = hit;
        } else {
            bw.write_bits(prefix, code_size);
            if next_code < 4096 {
                dict.insert((prefix, k), next_code);
                if next_code == (1u16 << code_size) && code_size < 12 {
                    code_size += 1;
                }
                next_code += 1;
            } else {
                bw.write_bits(clear_code, code_size);
                dict.clear();
                code_size = 9;
                next_code = 258;
            }
            prefix = k as u16;
        }
    }
    bw.write_bits(prefix, code_size);
    bw.write_bits(eoi_code, code_size);

    out.extend_from_slice(&bw.finish());
    out.push(0x3B);
    Ok(out)
}
