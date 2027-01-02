#![forbid(unsafe_code)]

use crate::exif::{apply_exif_orientation_rgba, parse_exif_tiff_block};
use crate::header::{ColorModel, ExifOrientation, ImageError, ImageFormat, PhysicalDpi};
use crate::RasterImage;
use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const STD_LUMA_Q50: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

const STD_CHROMA_Q50: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

const STD_DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const STD_DC_LUMA_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const STD_DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const STD_DC_CHROMA_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

const STD_AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125];
const STD_AC_LUMA_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7,
    0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5,
    0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2,
    0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8,
    0xF9, 0xFA,
];

const STD_AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119];
const STD_AC_CHROMA_VALS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52, 0xF0,
    0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19, 0x1A, 0x26,
    0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5,
    0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3,
    0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA,
    0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8,
    0xF9, 0xFA,
];

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[derive(Clone)]
struct JpegHuffman {
    fast: [u16; 512],
    max_code: [i32; 17],
    val_offset: [i32; 17],
    values: Vec<u8>,
}

impl JpegHuffman {
    fn build(bits: &[u8; 16], values: &[u8]) -> Result<Self, ImageError> {
        let mut fast = [0u16; 512];
        let mut max_code = [-1i32; 17];
        let mut val_offset = [0i32; 17];

        let mut code = 0i32;
        let mut k = 0usize;
        for len in 1..=16usize {
            let cnt = bits[len - 1] as usize;
            if k + cnt > values.len() {
                return Err(ImageError::CorruptHeader("JPEG DHT symbol count mismatch"));
            }
            if cnt == 0 {
                max_code[len] = -1;
            } else {
                val_offset[len] = (k as i32) - code;
                for _ in 0..cnt {
                    if code >= (1 << len) {
                        return Err(ImageError::CorruptHeader("JPEG oversubscribed DHT"));
                    }
                    if len <= 9 {
                        let shift = 9 - len;
                        let base = (code as usize) << shift;
                        let span = 1usize << shift;
                        let packed = ((values[k] as u16) << 8) | (len as u16);
                        for s in 0..span {
                            fast[base + s] = packed;
                        }
                    }
                    code += 1;
                    k += 1;
                }
                max_code[len] = code - 1;
            }
            code <<= 1;
        }

        Ok(Self {
            fast,
            max_code,
            val_offset,
            values: values[..k].to_vec(),
        })
    }
}

struct JpegEntropyReader<'a> {
    src: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u32,
    pending_marker: Option<u8>,
}

impl<'a> JpegEntropyReader<'a> {
    fn new(src: &'a [u8], start_pos: usize) -> Self {
        Self {
            src,
            pos: start_pos,
            buf: 0,
            bits: 0,
            pending_marker: None,
        }
    }

    #[inline]
    fn refill(&mut self) {
        while self.bits <= 56 {
            if self.pending_marker.is_some() {
                self.buf = (self.buf << 8) | 0xFF;
                self.bits += 8;
                continue;
            }
            if self.pos >= self.src.len() {
                self.pending_marker = Some(0xD9);
                self.buf = (self.buf << 8) | 0xFF;
                self.bits += 8;
                continue;
            }
            let b = self.src[self.pos];
            self.pos += 1;
            if b == 0xFF {
                let mut next = if self.pos < self.src.len() {
                    let n = self.src[self.pos];
                    self.pos += 1;
                    n
                } else {
                    0xD9
                };
                while next == 0xFF && self.pos < self.src.len() {
                    next = self.src[self.pos];
                    self.pos += 1;
                }
                if next == 0x00 {
                    self.buf = (self.buf << 8) | 0xFF;
                    self.bits += 8;
                } else {
                    self.pending_marker = Some(next);
                    self.buf = (self.buf << 8) | 0xFF;
                    self.bits += 8;
                }
            } else {
                self.buf = (self.buf << 8) | (b as u64);
                self.bits += 8;
            }
        }
    }

    #[inline]
    fn peek_bits(&mut self, n: u32) -> u32 {
        if self.bits < n {
            self.refill();
        }
        ((self.buf >> (self.bits - n)) & ((1u64 << n) - 1)) as u32
    }

    #[inline]
    fn drop_bits(&mut self, n: u32) {
        self.bits -= n;
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek_bits(n);
        self.drop_bits(n);
        v
    }

    #[inline]
    fn receive_extend(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        let v = self.read_bits(n) as i32;
        let half = 1i32 << (n - 1);
        if v < half {
            v - ((1i32 << n) - 1)
        } else {
            v
        }
    }

    #[inline]
    fn decode_huffman(&mut self, tbl: &JpegHuffman) -> Result<u8, ImageError> {
        if self.bits < 16 {
            self.refill();
        }
        let idx9 = ((self.buf >> (self.bits - 9)) & 0x1FF) as usize;
        let entry = tbl.fast[idx9];
        if entry != 0 {
            let len = (entry & 0xFF) as u32;
            self.bits -= len;
            return Ok((entry >> 8) as u8);
        }
        let mut code = self.peek_bits(9) as i32;
        self.drop_bits(9);
        for len in 10..=16usize {
            code = (code << 1) | (self.read_bits(1) as i32);
            if code <= tbl.max_code[len] {
                let vi = (code + tbl.val_offset[len]) as usize;
                return tbl
                    .values
                    .get(vi)
                    .copied()
                    .ok_or(ImageError::EntropyDecodeFault("JPEG Huffman table index"));
            }
        }
        Err(ImageError::EntropyDecodeFault(
            "JPEG invalid Huffman codeword",
        ))
    }

    fn consume_restart_marker(&mut self) {
        self.buf = 0;
        self.bits = 0;
        if let Some(m) = self.pending_marker {
            if (0xD0..=0xD7).contains(&m) {
                self.pending_marker = None;
                return;
            }
            return;
        }
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            if b == 0xFF {
                while self.pos < self.src.len() && self.src[self.pos] == 0xFF {
                    self.pos += 1;
                }
                if self.pos < self.src.len() {
                    let m = self.src[self.pos];
                    self.pos += 1;
                    if (0xD0..=0xD7).contains(&m) {
                        return;
                    }
                    if m != 0x00 {
                        self.pending_marker = Some(m);
                        return;
                    }
                }
            }
        }
    }

    fn finish_scan_offset(&mut self) -> usize {
        if let Some(m) = self.pending_marker.take() {
            let mut back = self.pos;
            while back >= 2 {
                if self.src[back - 1] == m && self.src[back - 2] == 0xFF {
                    return back - 2;
                }
                back -= 1;
            }
        }
        self.pos
    }
}

fn idct_8x8_loeffler(coeffs: &[i32; 64], quant: &[u16; 64], out_pixels: &mut [u8; 64]) {
    const C0: i64 = 5793;
    const C1: i64 = 8035;
    const C2: i64 = 7568;
    const C3: i64 = 6811;
    const C5: i64 = 4551;
    const C6: i64 = 3135;
    const C7: i64 = 1598;

    let mut tmp = [0i64; 64];

    for row in 0..8 {
        let base = row * 8;
        let x0 = (coeffs[base] as i64) * (quant[base] as i64);
        let x1 = (coeffs[base + 1] as i64) * (quant[base + 1] as i64);
        let x2 = (coeffs[base + 2] as i64) * (quant[base + 2] as i64);
        let x3 = (coeffs[base + 3] as i64) * (quant[base + 3] as i64);
        let x4 = (coeffs[base + 4] as i64) * (quant[base + 4] as i64);
        let x5 = (coeffs[base + 5] as i64) * (quant[base + 5] as i64);
        let x6 = (coeffs[base + 6] as i64) * (quant[base + 6] as i64);
        let x7 = (coeffs[base + 7] as i64) * (quant[base + 7] as i64);

        if (x1 | x2 | x3 | x4 | x5 | x6 | x7) == 0 {
            let dc = (x0 * C0 + 1024) >> 11;
            for c in 0..8 {
                tmp[base + c] = dc;
            }
            continue;
        }

        let p_sum = (x0 + x4) * C0;
        let p_dif = (x0 - x4) * C0;
        let r_a = x2 * C2 + x6 * C6;
        let r_b = x2 * C6 - x6 * C2;

        let ev0 = p_sum + r_a;
        let ev3 = p_sum - r_a;
        let ev1 = p_dif + r_b;
        let ev2 = p_dif - r_b;

        let od0 = x1 * C1 + x3 * C3 + x5 * C5 + x7 * C7;
        let od1 = x1 * C3 - x3 * C7 - x5 * C1 - x7 * C5;
        let od2 = x1 * C5 - x3 * C1 + x5 * C7 + x7 * C3;
        let od3 = x1 * C7 - x3 * C5 + x5 * C3 - x7 * C1;

        tmp[base] = (ev0 + od0 + 1024) >> 11;
        tmp[base + 7] = (ev0 - od0 + 1024) >> 11;
        tmp[base + 1] = (ev1 + od1 + 1024) >> 11;
        tmp[base + 6] = (ev1 - od1 + 1024) >> 11;
        tmp[base + 2] = (ev2 + od2 + 1024) >> 11;
        tmp[base + 5] = (ev2 - od2 + 1024) >> 11;
        tmp[base + 3] = (ev3 + od3 + 1024) >> 11;
        tmp[base + 4] = (ev3 - od3 + 1024) >> 11;
    }

    for col in 0..8 {
        let x0 = tmp[col];
        let x1 = tmp[col + 8];
        let x2 = tmp[col + 16];
        let x3 = tmp[col + 24];
        let x4 = tmp[col + 32];
        let x5 = tmp[col + 40];
        let x6 = tmp[col + 48];
        let x7 = tmp[col + 56];

        let p_sum = (x0 + x4) * C0;
        let p_dif = (x0 - x4) * C0;
        let r_a = x2 * C2 + x6 * C6;
        let r_b = x2 * C6 - x6 * C2;

        let ev0 = p_sum + r_a;
        let ev3 = p_sum - r_a;
        let ev1 = p_dif + r_b;
        let ev2 = p_dif - r_b;

        let od0 = x1 * C1 + x3 * C3 + x5 * C5 + x7 * C7;
        let od1 = x1 * C3 - x3 * C7 - x5 * C1 - x7 * C5;
        let od2 = x1 * C5 - x3 * C1 + x5 * C7 + x7 * C3;
        let od3 = x1 * C7 - x3 * C5 + x5 * C3 - x7 * C1;

        const ROUND: i64 = 1 << 16;
        out_pixels[col] = clamp_u8((((ev0 + od0 + ROUND) >> 17) as i32) + 128);
        out_pixels[col + 56] = clamp_u8((((ev0 - od0 + ROUND) >> 17) as i32) + 128);
        out_pixels[col + 8] = clamp_u8((((ev1 + od1 + ROUND) >> 17) as i32) + 128);
        out_pixels[col + 48] = clamp_u8((((ev1 - od1 + ROUND) >> 17) as i32) + 128);
        out_pixels[col + 16] = clamp_u8((((ev2 + od2 + ROUND) >> 17) as i32) + 128);
        out_pixels[col + 40] = clamp_u8((((ev2 - od2 + ROUND) >> 17) as i32) + 128);
        out_pixels[col + 24] = clamp_u8((((ev3 + od3 + ROUND) >> 17) as i32) + 128);
        out_pixels[col + 32] = clamp_u8((((ev3 - od3 + ROUND) >> 17) as i32) + 128);
    }
}

#[derive(Clone)]
struct ComponentSpec {
    id: u8,
    h_samp: usize,
    v_samp: usize,
    quant_id: usize,
    blocks_x: usize,
    blocks_y: usize,
    stride_px: usize,
    height_px: usize,
    coeffs: Vec<[i32; 64]>,
    plane: Vec<u8>,
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn sample_plane_bilinear(
    plane: &[u8],
    stride: usize,
    plane_h: usize,
    x: usize,
    y: usize,
    h_samp: usize,
    v_samp: usize,
    max_h: usize,
    max_v: usize,
) -> i32 {
    if h_samp == max_h && v_samp == max_v {
        return plane[y.min(plane_h - 1) * stride + x.min(stride - 1)] as i32;
    }
    let num_x = (2 * x + 1) * h_samp;
    let den_x = 2 * max_h;
    let fx = if num_x <= h_samp {
        0isize
    } else {
        ((num_x - h_samp) / den_x) as isize
    };
    let rx = if num_x <= h_samp {
        0usize
    } else {
        (num_x - h_samp) % den_x
    };

    let num_y = (2 * y + 1) * v_samp;
    let den_y = 2 * max_v;
    let fy = if num_y <= v_samp {
        0isize
    } else {
        ((num_y - v_samp) / den_y) as isize
    };
    let ry = if num_y <= v_samp {
        0usize
    } else {
        (num_y - v_samp) % den_y
    };

    let x0 = (fx.max(0) as usize).min(stride - 1);
    let x1 = ((fx + 1).max(0) as usize).min(stride - 1);
    let y0 = (fy.max(0) as usize).min(plane_h - 1);
    let y1 = ((fy + 1).max(0) as usize).min(plane_h - 1);

    let p00 = plane[y0 * stride + x0] as usize;
    let p10 = plane[y0 * stride + x1] as usize;
    let p01 = plane[y1 * stride + x0] as usize;
    let p11 = plane[y1 * stride + x1] as usize;

    let wx1 = rx;
    let wx0 = den_x - rx;
    let wy1 = ry;
    let wy0 = den_y - ry;
    let total_w = den_x * den_y;

    let val = (p00 * wx0 + p10 * wx1) * wy0 + (p01 * wx0 + p11 * wx1) * wy1;
    ((val + total_w / 2) / total_w) as i32
}

#[inline]
fn ycbcr_to_rgb_q14(y: i32, cb: i32, cr: i32) -> (u8, u8, u8) {
    let cb_d = cb - 128;
    let cr_d = cr - 128;
    let r = y + ((22_970 * cr_d + 8192) >> 14);
    let g = y - ((5_638 * cb_d + 11_700 * cr_d + 8192) >> 14);
    let b = y + ((29_032 * cb_d + 8192) >> 14);
    (clamp_u8(r), clamp_u8(g), clamp_u8(b))
}

#[allow(clippy::too_many_arguments)]
fn decode_baseline_or_dc_first_scan(
    er: &mut JpegEntropyReader<'_>,
    comps: &mut [ComponentSpec],
    scan_comp_indices: &[usize],
    dc_tables: &[Option<JpegHuffman>; 4],
    ac_tables: &[Option<JpegHuffman>; 4],
    comp_dc_tid: &[usize],
    comp_ac_tid: &[usize],
    is_progressive: bool,
    al: u32,
    img_w: usize,
    img_h: usize,
    max_h: usize,
    max_v: usize,
    mcu_cols: usize,
    mcu_rows: usize,
    restart_interval: usize,
) -> Result<(), ImageError> {
    let mut dc_pred = [0i32; 4];
    let mut mcu_counter = 0usize;

    if scan_comp_indices.len() == 1 && is_progressive {
        let ci = scan_comp_indices[0];
        let dc_tbl = dc_tables[comp_dc_tid[0]]
            .as_ref()
            .ok_or(ImageError::CorruptHeader("JPEG missing DC DHT"))?;
        let valid_bx = (img_w * comps[ci].h_samp)
            .div_ceil(max_h * 8)
            .min(comps[ci].blocks_x);
        let valid_by = (img_h * comps[ci].v_samp)
            .div_ceil(max_v * 8)
            .min(comps[ci].blocks_y);
        let mut blk_seen = 0usize;
        for by in 0..valid_by {
            for bx in 0..valid_bx {
                if restart_interval > 0 && blk_seen > 0 && blk_seen.is_multiple_of(restart_interval)
                {
                    er.consume_restart_marker();
                    dc_pred = [0; 4];
                }
                let s = er.decode_huffman(dc_tbl)? as u32;
                if s > 15 {
                    return Err(ImageError::EntropyDecodeFault("JPEG DC category > 15"));
                }
                let diff = er.receive_extend(s);
                dc_pred[0] += diff;
                comps[ci].coeffs[by * comps[ci].blocks_x + bx][0] = dc_pred[0] << al;
                blk_seen += 1;
            }
        }
        return Ok(());
    }

    let total_mcus = if scan_comp_indices.len() == 1 {
        let ci = scan_comp_indices[0];
        comps[ci].blocks_x * comps[ci].blocks_y
    } else {
        mcu_cols * mcu_rows
    };

    if scan_comp_indices.len() == 1 && !is_progressive {
        let ci = scan_comp_indices[0];
        let dc_tbl = dc_tables[comp_dc_tid[0]]
            .as_ref()
            .ok_or(ImageError::CorruptHeader("JPEG missing DC DHT"))?;
        let ac_tbl = ac_tables[comp_ac_tid[0]]
            .as_ref()
            .ok_or(ImageError::CorruptHeader("JPEG missing AC DHT"))?;
        let valid_bx = (img_w * comps[ci].h_samp)
            .div_ceil(max_h * 8)
            .min(comps[ci].blocks_x);
        let valid_by = (img_h * comps[ci].v_samp)
            .div_ceil(max_v * 8)
            .min(comps[ci].blocks_y);
        for by in 0..valid_by {
            for bx in 0..valid_bx {
                if restart_interval > 0
                    && mcu_counter > 0
                    && mcu_counter.is_multiple_of(restart_interval)
                {
                    er.consume_restart_marker();
                    dc_pred = [0; 4];
                }
                let mut blk = [0i32; 64];
                let s = er.decode_huffman(dc_tbl)? as u32;
                if s > 15 {
                    return Err(ImageError::EntropyDecodeFault("JPEG DC category > 15"));
                }
                dc_pred[0] += er.receive_extend(s);
                blk[0] = dc_pred[0];

                let mut k = 1usize;
                while k < 64 {
                    let rs = er.decode_huffman(ac_tbl)?;
                    let r = (rs >> 4) as usize;
                    let sz = (rs & 0x0F) as u32;
                    if sz == 0 {
                        if r == 15 {
                            k += 16;
                            continue;
                        }
                        break;
                    }
                    k += r;
                    if k >= 64 {
                        break;
                    }
                    blk[ZIGZAG[k]] = er.receive_extend(sz);
                    k += 1;
                }
                comps[ci].coeffs[by * comps[ci].blocks_x + bx] = blk;
                mcu_counter += 1;
            }
        }
        return Ok(());
    }

    let _ = (max_h, max_v);
    for my in 0..mcu_rows {
        for mx in 0..mcu_cols {
            if restart_interval > 0
                && mcu_counter > 0
                && mcu_counter < total_mcus
                && mcu_counter.is_multiple_of(restart_interval)
            {
                er.consume_restart_marker();
                dc_pred = [0; 4];
            }

            for (slot, &ci) in scan_comp_indices.iter().enumerate() {
                let dc_tbl = dc_tables[comp_dc_tid[slot]]
                    .as_ref()
                    .ok_or(ImageError::CorruptHeader("JPEG missing DC DHT"))?;
                let hs = comps[ci].h_samp;
                let vs = comps[ci].v_samp;
                let bx_stride = comps[ci].blocks_x;

                for vy in 0..vs {
                    for hx in 0..hs {
                        let bx = mx * hs + hx;
                        let by = my * vs + vy;
                        let bidx = by * bx_stride + bx;

                        let s = er.decode_huffman(dc_tbl)? as u32;
                        if s > 15 {
                            return Err(ImageError::EntropyDecodeFault("JPEG DC category > 15"));
                        }
                        dc_pred[slot] += er.receive_extend(s);

                        if is_progressive {
                            comps[ci].coeffs[bidx][0] = dc_pred[slot] << al;
                        } else {
                            let ac_tbl = ac_tables[comp_ac_tid[slot]]
                                .as_ref()
                                .ok_or(ImageError::CorruptHeader("JPEG missing AC DHT"))?;
                            let mut blk = [0i32; 64];
                            blk[0] = dc_pred[slot];
                            let mut k = 1usize;
                            while k < 64 {
                                let rs = er.decode_huffman(ac_tbl)?;
                                let r = (rs >> 4) as usize;
                                let sz = (rs & 0x0F) as u32;
                                if sz == 0 {
                                    if r == 15 {
                                        k += 16;
                                        continue;
                                    }
                                    break;
                                }
                                k += r;
                                if k >= 64 {
                                    break;
                                }
                                blk[ZIGZAG[k]] = er.receive_extend(sz);
                                k += 1;
                            }
                            comps[ci].coeffs[bidx] = blk;
                        }
                    }
                }
            }
            mcu_counter += 1;
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn decode_progressive_refine_or_ac_scan(
    er: &mut JpegEntropyReader<'_>,
    comps: &mut [ComponentSpec],
    scan_comp_indices: &[usize],
    ac_tables: &[Option<JpegHuffman>; 4],
    comp_ac_tid: &[usize],
    ss: usize,
    se: usize,
    ah: u32,
    al: u32,
    mcu_cols: usize,
    mcu_rows: usize,
    img_w: usize,
    img_h: usize,
    max_h: usize,
    max_v: usize,
    restart_interval: usize,
) -> Result<(), ImageError> {
    let bit_val = 1i32 << al;

    if ss == 0 && se == 0 && ah != 0 {
        let mut mcu_counter = 0usize;
        if scan_comp_indices.len() == 1 {
            let ci = scan_comp_indices[0];
            let valid_bx = (img_w * comps[ci].h_samp)
                .div_ceil(max_h * 8)
                .min(comps[ci].blocks_x);
            let valid_by = (img_h * comps[ci].v_samp)
                .div_ceil(max_v * 8)
                .min(comps[ci].blocks_y);
            for by in 0..valid_by {
                for bx in 0..valid_bx {
                    if restart_interval > 0
                        && mcu_counter > 0
                        && mcu_counter.is_multiple_of(restart_interval)
                    {
                        er.consume_restart_marker();
                    }
                    if er.read_bits(1) != 0 {
                        comps[ci].coeffs[by * comps[ci].blocks_x + bx][0] |= bit_val;
                    }
                    mcu_counter += 1;
                }
            }
        } else {
            for my in 0..mcu_rows {
                for mx in 0..mcu_cols {
                    if restart_interval > 0
                        && mcu_counter > 0
                        && mcu_counter.is_multiple_of(restart_interval)
                    {
                        er.consume_restart_marker();
                    }
                    for &ci in scan_comp_indices {
                        for vy in 0..comps[ci].v_samp {
                            for hx in 0..comps[ci].h_samp {
                                let bidx = (my * comps[ci].v_samp + vy) * comps[ci].blocks_x
                                    + (mx * comps[ci].h_samp + hx);
                                if er.read_bits(1) != 0 {
                                    comps[ci].coeffs[bidx][0] |= bit_val;
                                }
                            }
                        }
                    }
                    mcu_counter += 1;
                }
            }
        }
        return Ok(());
    }

    if scan_comp_indices.len() != 1 || ss == 0 || se >= 64 || ss > se {
        return Err(ImageError::CorruptHeader(
            "JPEG invalid progressive AC spectral bounds",
        ));
    }
    let ci = scan_comp_indices[0];
    let ac_tbl = ac_tables[comp_ac_tid[0]]
        .as_ref()
        .ok_or(ImageError::CorruptHeader("JPEG missing progressive AC DHT"))?;

    let valid_bx = (img_w * comps[ci].h_samp)
        .div_ceil(max_h * 8)
        .min(comps[ci].blocks_x);
    let valid_by = (img_h * comps[ci].v_samp)
        .div_ceil(max_v * 8)
        .min(comps[ci].blocks_y);

    let mut eobrun = 0usize;
    let mut blk_counter = 0usize;

    if ah == 0 {
        for by in 0..valid_by {
            for bx in 0..valid_bx {
                if restart_interval > 0
                    && blk_counter > 0
                    && blk_counter.is_multiple_of(restart_interval)
                {
                    er.consume_restart_marker();
                    eobrun = 0;
                }
                blk_counter += 1;
                if eobrun > 0 {
                    eobrun -= 1;
                    continue;
                }
                let blk = &mut comps[ci].coeffs[by * comps[ci].blocks_x + bx];
                let mut k = ss;
                while k <= se {
                    let rs = er.decode_huffman(ac_tbl)?;
                    let r = (rs >> 4) as usize;
                    let s = (rs & 0x0F) as u32;
                    if s == 0 {
                        if r == 15 {
                            k += 16;
                            continue;
                        }
                        eobrun = 1usize << r;
                        if r > 0 {
                            eobrun += er.read_bits(r as u32) as usize;
                        }
                        eobrun -= 1;
                        break;
                    }
                    k += r;
                    if k > se {
                        break;
                    }
                    blk[ZIGZAG[k]] = er.receive_extend(s) << al;
                    k += 1;
                }
            }
        }
    } else {
        let p1 = bit_val;
        let m1 = -bit_val;
        for by in 0..valid_by {
            for bx in 0..valid_bx {
                if restart_interval > 0
                    && blk_counter > 0
                    && blk_counter.is_multiple_of(restart_interval)
                {
                    er.consume_restart_marker();
                    eobrun = 0;
                }
                blk_counter += 1;
                let blk = &mut comps[ci].coeffs[by * comps[ci].blocks_x + bx];
                let mut k = ss;

                if eobrun == 0 {
                    while k <= se {
                        let rs = er.decode_huffman(ac_tbl)?;
                        let mut r = (rs >> 4) as usize;
                        let s = (rs & 0x0F) as u32;
                        let mut new_coeff = 0i32;
                        if s == 0 {
                            if r < 15 {
                                eobrun = 1usize << r;
                                if r > 0 {
                                    eobrun += er.read_bits(r as u32) as usize;
                                }
                                break;
                            }
                        } else if s == 1 {
                            new_coeff = if er.read_bits(1) != 0 { p1 } else { m1 };
                        } else {
                            return Err(ImageError::EntropyDecodeFault(
                                "JPEG AC refine non-1 amplitude",
                            ));
                        }

                        while k <= se {
                            let z = ZIGZAG[k];
                            if blk[z] != 0 {
                                if er.read_bits(1) != 0 && (blk[z] & p1) == 0 {
                                    if blk[z] >= 0 {
                                        blk[z] += p1;
                                    } else {
                                        blk[z] += m1;
                                    }
                                }
                            } else {
                                if r == 0 {
                                    break;
                                }
                                r -= 1;
                            }
                            k += 1;
                        }
                        if new_coeff != 0 && k <= se {
                            blk[ZIGZAG[k]] = new_coeff;
                        }
                        k += 1;
                    }
                }

                if eobrun > 0 {
                    while k <= se {
                        let z = ZIGZAG[k];
                        if blk[z] != 0 && er.read_bits(1) != 0 && (blk[z] & p1) == 0 {
                            if blk[z] >= 0 {
                                blk[z] += p1;
                            } else {
                                blk[z] += m1;
                            }
                        }
                        k += 1;
                    }
                    eobrun -= 1;
                }
            }
        }
    }

    Ok(())
}

pub fn decode_jpeg(bytes: &[u8], budget: &SecurityBudget) -> Result<RasterImage, ImageError> {
    budget.validate()?;
    budget.check_entry_bytes(bytes.len())?;
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(ImageError::CorruptHeader("JPEG missing SOI"));
    }

    let mut quant_tables = [[1u16; 64]; 4];
    let mut dc_tables: [Option<JpegHuffman>; 4] = [None, None, None, None];
    let mut ac_tables: [Option<JpegHuffman>; 4] = [None, None, None, None];
    let mut restart_interval = 0usize;
    let mut dpi = PhysicalDpi::default();
    let mut has_exif_dpi = false;
    let mut orientation = ExifOrientation::Normal;
    let mut adobe_transform: Option<u8> = None;
    let mut icc_chunks: BTreeMap<u8, Vec<u8>> = BTreeMap::new();
    let mut text_metadata: BTreeMap<String, String> = BTreeMap::new();

    let mut img_w = 0usize;
    let mut img_h = 0usize;
    let mut is_progressive = false;
    let mut max_h = 1usize;
    let mut max_v = 1usize;
    let mut mcu_cols = 0usize;
    let mut mcu_rows = 0usize;
    let mut comps: Vec<ComponentSpec> = Vec::new();
    let mut scans_decoded = 0usize;

    let mut pos = 2usize;
    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;

        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if marker == 0xD9 {
            break;
        }

        if pos + 2 > bytes.len() {
            return Err(ImageError::UnexpectedEof("JPEG marker length"));
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            return Err(ImageError::UnexpectedEof("JPEG marker payload"));
        }
        let payload = &bytes[pos + 2..pos + seg_len];

        match marker {
            0xE0 if payload.len() >= 12 && &payload[..5] == b"JFIF\0" => {
                let units = payload[7];
                let xd = u16::from_be_bytes([payload[8], payload[9]]) as f32;
                let yd = u16::from_be_bytes([payload[10], payload[11]]) as f32;
                if !has_exif_dpi && xd > 0.0 && yd > 0.0 {
                    if units == 1 {
                        dpi = PhysicalDpi::sanitized(xd, yd);
                    } else if units == 2 {
                        dpi = PhysicalDpi::sanitized(xd * 2.54, yd * 2.54);
                    }
                }
            }
            0xE1 if payload.len() >= 6 && &payload[..6] == b"Exif\0\0" => {
                if let Some(ex) = parse_exif_tiff_block(&payload[6..]) {
                    orientation = ex.orientation;
                    if let Some(edpi) = ex.dpi {
                        dpi = edpi;
                        has_exif_dpi = true;
                    }
                    if let Some(sw) = ex.software {
                        text_metadata.insert("Software".to_string(), sw);
                    }
                }
            }
            0xE2 if payload.len() > 14 && &payload[..12] == b"ICC_PROFILE\0" => {
                let seq = payload[12];
                icc_chunks.insert(seq, payload[14..].to_vec());
            }
            0xEE if payload.len() >= 12 && &payload[..5] == b"Adobe" => {
                adobe_transform = Some(payload[11]);
            }
            0xFE => {
                if let Ok(comment) = std::str::from_utf8(payload) {
                    let trimmed = comment.trim();
                    if !trimmed.is_empty() {
                        text_metadata.insert("Comment".to_string(), trimmed.to_string());
                    }
                }
            }
            0xDD if payload.len() == 2 => {
                restart_interval = u16::from_be_bytes([payload[0], payload[1]]) as usize;
            }
            0xDB => {
                let mut qpos = 0usize;
                while qpos < payload.len() {
                    let pq_tq = payload[qpos];
                    qpos += 1;
                    let prec = pq_tq >> 4;
                    let tq = (pq_tq & 0x0F) as usize;
                    if tq >= 4 {
                        return Err(ImageError::CorruptHeader("JPEG DQT id >= 4"));
                    }
                    if prec == 0 {
                        if qpos + 64 > payload.len() {
                            return Err(ImageError::UnexpectedEof("JPEG 8-bit DQT"));
                        }
                        for i in 0..64 {
                            quant_tables[tq][ZIGZAG[i]] = payload[qpos + i] as u16;
                        }
                        qpos += 64;
                    } else if prec == 1 {
                        if qpos + 128 > payload.len() {
                            return Err(ImageError::UnexpectedEof("JPEG 16-bit DQT"));
                        }
                        for i in 0..64 {
                            quant_tables[tq][ZIGZAG[i]] = u16::from_be_bytes([
                                payload[qpos + i * 2],
                                payload[qpos + i * 2 + 1],
                            ]);
                        }
                        qpos += 128;
                    } else {
                        return Err(ImageError::CorruptHeader("JPEG DQT invalid precision"));
                    }
                }
            }
            0xC4 => {
                let mut hpos = 0usize;
                while hpos < payload.len() {
                    if hpos + 17 > payload.len() {
                        return Err(ImageError::UnexpectedEof("JPEG DHT header"));
                    }
                    let tc_th = payload[hpos];
                    let tc = tc_th >> 4;
                    let th = (tc_th & 0x0F) as usize;
                    if tc > 1 || th >= 4 {
                        return Err(ImageError::CorruptHeader("JPEG DHT class/id out of range"));
                    }
                    let mut bits = [0u8; 16];
                    bits.copy_from_slice(&payload[hpos + 1..hpos + 17]);
                    hpos += 17;
                    let total_vals: usize = bits.iter().map(|&b| b as usize).sum();
                    if hpos + total_vals > payload.len() {
                        return Err(ImageError::UnexpectedEof("JPEG DHT values"));
                    }
                    let htbl = JpegHuffman::build(&bits, &payload[hpos..hpos + total_vals])?;
                    hpos += total_vals;
                    if tc == 0 {
                        dc_tables[th] = Some(htbl);
                    } else {
                        ac_tables[th] = Some(htbl);
                    }
                }
            }
            0xC0..=0xC2 => {
                if payload.len() < 6 {
                    return Err(ImageError::CorruptHeader("JPEG truncated SOF"));
                }
                let precision = payload[0];
                if precision != 8 {
                    return Err(ImageError::UnsupportedFeature(
                        "JPEG non-8-bit sample precision",
                    ));
                }
                let h = u16::from_be_bytes([payload[1], payload[2]]) as u32;
                let w = u16::from_be_bytes([payload[3], payload[4]]) as u32;
                budget.check_image_dimensions(w, h)?;
                img_w = w as usize;
                img_h = h as usize;
                is_progressive = marker == 0xC2;

                let ncomp = payload[5] as usize;
                if !matches!(ncomp, 1 | 3 | 4) || payload.len() < 6 + ncomp * 3 {
                    return Err(ImageError::CorruptHeader("JPEG SOF component count"));
                }

                max_h = 1;
                max_v = 1;
                let mut raw_specs: Vec<(u8, usize, usize, usize)> = Vec::with_capacity(ncomp);
                let mut mcu_blocks_sum = 0usize;
                for c in 0..ncomp {
                    let cid = payload[6 + c * 3];
                    if raw_specs.iter().any(|(prev_id, _, _, _)| *prev_id == cid) {
                        return Err(ImageError::CorruptHeader("JPEG duplicate component id"));
                    }
                    let samp = payload[7 + c * 3];
                    let qid = payload[8 + c * 3] as usize;
                    let hs = (samp >> 4) as usize;
                    let vs = (samp & 0x0F) as usize;
                    if hs == 0 || hs > 4 || vs == 0 || vs > 4 || qid >= 4 {
                        return Err(ImageError::CorruptHeader(
                            "JPEG invalid sampling/quant factor",
                        ));
                    }
                    mcu_blocks_sum = mcu_blocks_sum.saturating_add(hs.saturating_mul(vs));
                    if mcu_blocks_sum > 16 {
                        return Err(ImageError::CorruptHeader(
                            "JPEG MCU block count exceeds limit",
                        ));
                    }
                    max_h = max_h.max(hs);
                    max_v = max_v.max(vs);
                    raw_specs.push((cid, hs, vs, qid));
                }

                mcu_cols = img_w.div_ceil(max_h * 8);
                mcu_rows = img_h.div_ceil(max_v * 8);
                comps.clear();
                for (cid, hs, vs, qid) in raw_specs {
                    let bx = mcu_cols
                        .checked_mul(hs)
                        .ok_or(ImageError::CorruptHeader("JPEG block width overflow"))?;
                    let by = mcu_rows
                        .checked_mul(vs)
                        .ok_or(ImageError::CorruptHeader("JPEG block height overflow"))?;
                    let total_blocks = bx
                        .checked_mul(by)
                        .ok_or(ImageError::CorruptHeader("JPEG block count overflow"))?;
                    comps.push(ComponentSpec {
                        id: cid,
                        h_samp: hs,
                        v_samp: vs,
                        quant_id: qid,
                        blocks_x: bx,
                        blocks_y: by,
                        stride_px: bx * 8,
                        height_px: by * 8,
                        coeffs: vec![[0i32; 64]; total_blocks],
                        plane: Vec::new(),
                    });
                }
            }
            0xDA => {
                if comps.is_empty() {
                    return Err(ImageError::CorruptHeader("JPEG SOS before SOF"));
                }
                if dc_tables.iter().all(|t| t.is_none()) {
                    dc_tables[0] = Some(JpegHuffman::build(&STD_DC_LUMA_BITS, &STD_DC_LUMA_VALS)?);
                    dc_tables[1] = Some(JpegHuffman::build(
                        &STD_DC_CHROMA_BITS,
                        &STD_DC_CHROMA_VALS,
                    )?);
                    ac_tables[0] = Some(JpegHuffman::build(&STD_AC_LUMA_BITS, &STD_AC_LUMA_VALS)?);
                    ac_tables[1] = Some(JpegHuffman::build(
                        &STD_AC_CHROMA_BITS,
                        &STD_AC_CHROMA_VALS,
                    )?);
                }

                if payload.is_empty() {
                    return Err(ImageError::CorruptHeader("JPEG empty SOS"));
                }
                let ns = payload[0] as usize;
                if ns == 0 || ns > 4 || payload.len() < 1 + ns * 2 + 3 {
                    return Err(ImageError::CorruptHeader("JPEG malformed SOS header"));
                }
                let mut scan_comp_indices = Vec::with_capacity(ns);
                let mut comp_dc_tid = Vec::with_capacity(ns);
                let mut comp_ac_tid = Vec::with_capacity(ns);
                for i in 0..ns {
                    let cs = payload[1 + i * 2];
                    let td_ta = payload[2 + i * 2];
                    let c_idx = comps
                        .iter()
                        .position(|c| c.id == cs)
                        .ok_or(ImageError::CorruptHeader("JPEG SOS unknown component id"))?;
                    let td = (td_ta >> 4) as usize;
                    let ta = (td_ta & 0x0F) as usize;
                    if td >= 4 || ta >= 4 {
                        return Err(ImageError::CorruptHeader(
                            "JPEG SOS invalid Huffman table id",
                        ));
                    }
                    if scan_comp_indices.contains(&c_idx) {
                        return Err(ImageError::CorruptHeader("JPEG SOS duplicate component id"));
                    }
                    scan_comp_indices.push(c_idx);
                    comp_dc_tid.push(td);
                    comp_ac_tid.push(ta);
                }
                let ss = payload[1 + ns * 2] as usize;
                let se = payload[2 + ns * 2] as usize;
                let ah_al = payload[3 + ns * 2];
                let ah = (ah_al >> 4) as u32;
                let al = (ah_al & 0x0F) as u32;

                let entropy_start = pos + seg_len;
                let mut er = JpegEntropyReader::new(bytes, entropy_start);

                if !is_progressive || (ss == 0 && se == 0 && ah == 0) {
                    decode_baseline_or_dc_first_scan(
                        &mut er,
                        &mut comps,
                        &scan_comp_indices,
                        &dc_tables,
                        &ac_tables,
                        &comp_dc_tid,
                        &comp_ac_tid,
                        is_progressive,
                        al,
                        img_w,
                        img_h,
                        max_h,
                        max_v,
                        mcu_cols,
                        mcu_rows,
                        restart_interval,
                    )?;
                } else {
                    decode_progressive_refine_or_ac_scan(
                        &mut er,
                        &mut comps,
                        &scan_comp_indices,
                        &ac_tables,
                        &comp_ac_tid,
                        ss,
                        se,
                        ah,
                        al,
                        mcu_cols,
                        mcu_rows,
                        img_w,
                        img_h,
                        max_h,
                        max_v,
                        restart_interval,
                    )?;
                }

                scans_decoded += 1;
                pos = er.finish_scan_offset();
                if !is_progressive {
                    break;
                }
                continue;
            }
            _ => {}
        }

        pos += seg_len;
    }

    if comps.is_empty() || scans_decoded == 0 {
        return Err(ImageError::CorruptHeader("JPEG decoded 0 scans"));
    }

    for comp in &mut comps {
        let qt = &quant_tables[comp.quant_id];
        comp.plane = vec![0u8; comp.stride_px * comp.height_px];
        let mut blk_px = [0u8; 64];
        for by in 0..comp.blocks_y {
            for bx in 0..comp.blocks_x {
                idct_8x8_loeffler(&comp.coeffs[by * comp.blocks_x + bx], qt, &mut blk_px);
                for r in 0..8 {
                    let dst_off = (by * 8 + r) * comp.stride_px + bx * 8;
                    comp.plane[dst_off..dst_off + 8].copy_from_slice(&blk_px[r * 8..r * 8 + 8]);
                }
            }
        }
        comp.coeffs.clear();
    }

    let mut rgba = vec![255u8; img_w * img_h * 4];
    let color_model = match comps.len() {
        1 => {
            let c0 = &comps[0];
            for y in 0..img_h {
                for x in 0..img_w {
                    let g = c0.plane[y * c0.stride_px + x];
                    let off = (y * img_w + x) * 4;
                    rgba[off] = g;
                    rgba[off + 1] = g;
                    rgba[off + 2] = g;
                    rgba[off + 3] = 255;
                }
            }
            ColorModel::Grayscale
        }
        3 => {
            let is_rgb = adobe_transform == Some(0)
                || (comps[0].id == b'R' && comps[1].id == b'G' && comps[2].id == b'B');
            let c0 = &comps[0];
            let c1 = &comps[1];
            let c2 = &comps[2];
            let c1_w = (img_w * c1.h_samp).div_ceil(max_h).max(1).min(c1.stride_px);
            let c1_h = (img_h * c1.v_samp).div_ceil(max_v).max(1).min(c1.height_px);
            let c2_w = (img_w * c2.h_samp).div_ceil(max_h).max(1).min(c2.stride_px);
            let c2_h = (img_h * c2.v_samp).div_ceil(max_v).max(1).min(c2.height_px);

            for y in 0..img_h {
                for x in 0..img_w {
                    let v0 = sample_plane_bilinear(
                        &c0.plane,
                        c0.stride_px,
                        c0.height_px,
                        x,
                        y,
                        c0.h_samp,
                        c0.v_samp,
                        max_h,
                        max_v,
                    );
                    let v1 = sample_plane_bilinear(
                        &c1.plane,
                        c1.stride_px,
                        c1_h,
                        x.min(c1_w * max_h),
                        y,
                        c1.h_samp,
                        c1.v_samp,
                        max_h,
                        max_v,
                    );
                    let v2 = sample_plane_bilinear(
                        &c2.plane,
                        c2.stride_px,
                        c2_h,
                        x.min(c2_w * max_h),
                        y,
                        c2.h_samp,
                        c2.v_samp,
                        max_h,
                        max_v,
                    );
                    let (r, g, b) = if is_rgb {
                        (v0 as u8, v1 as u8, v2 as u8)
                    } else {
                        ycbcr_to_rgb_q14(v0, v1, v2)
                    };
                    let off = (y * img_w + x) * 4;
                    rgba[off] = r;
                    rgba[off + 1] = g;
                    rgba[off + 2] = b;
                    rgba[off + 3] = 255;
                }
            }
            if is_rgb {
                ColorModel::Rgb
            } else {
                ColorModel::YCbCr
            }
        }
        4 => {
            let is_ycck = adobe_transform == Some(2);
            let c0 = &comps[0];
            let c1 = &comps[1];
            let c2 = &comps[2];
            let c3 = &comps[3];
            for y in 0..img_h {
                for x in 0..img_w {
                    let v0 = sample_plane_bilinear(
                        &c0.plane,
                        c0.stride_px,
                        c0.height_px,
                        x,
                        y,
                        c0.h_samp,
                        c0.v_samp,
                        max_h,
                        max_v,
                    );
                    let v1 = sample_plane_bilinear(
                        &c1.plane,
                        c1.stride_px,
                        c1.height_px,
                        x,
                        y,
                        c1.h_samp,
                        c1.v_samp,
                        max_h,
                        max_v,
                    );
                    let v2 = sample_plane_bilinear(
                        &c2.plane,
                        c2.stride_px,
                        c2.height_px,
                        x,
                        y,
                        c2.h_samp,
                        c2.v_samp,
                        max_h,
                        max_v,
                    );
                    let k = sample_plane_bilinear(
                        &c3.plane,
                        c3.stride_px,
                        c3.height_px,
                        x,
                        y,
                        c3.h_samp,
                        c3.v_samp,
                        max_h,
                        max_v,
                    );
                    let (r, g, b) = if is_ycck {
                        let (yr, yg, yb) = ycbcr_to_rgb_q14(v0, v1, v2);
                        let c_inv = 255 - (yr as i32);
                        let m_inv = 255 - (yg as i32);
                        let y_inv = 255 - (yb as i32);
                        (
                            clamp_u8((c_inv * k + 127) / 255),
                            clamp_u8((m_inv * k + 127) / 255),
                            clamp_u8((y_inv * k + 127) / 255),
                        )
                    } else {
                        (
                            clamp_u8((v0 * k + 127) / 255),
                            clamp_u8((v1 * k + 127) / 255),
                            clamp_u8((v2 * k + 127) / 255),
                        )
                    };
                    let off = (y * img_w + x) * 4;
                    rgba[off] = r;
                    rgba[off + 1] = g;
                    rgba[off + 2] = b;
                    rgba[off + 3] = 255;
                }
            }
            if is_ycck {
                ColorModel::Ycck
            } else {
                ColorModel::Cmyk
            }
        }
        _ => return Err(ImageError::UnsupportedFeature("JPEG component count")),
    };

    let icc_profile = if icc_chunks.is_empty() {
        None
    } else {
        let mut merged = Vec::new();
        for (_, chunk) in icc_chunks {
            let next_len = merged.len().saturating_add(chunk.len());
            budget.check_entry_bytes(next_len)?;
            merged.extend_from_slice(&chunk);
        }
        Some(merged)
    };

    if let Some(ref prof) = icc_profile {
        crate::icc::apply_icc_profile_to_rgba(&mut rgba, prof, budget)?;
    }

    let (final_w, final_h, final_rgba) =
        apply_exif_orientation_rgba(img_w as u32, img_h as u32, &rgba, orientation);
    budget.check_image_dimensions(final_w, final_h)?;

    Ok(RasterImage {
        format: ImageFormat::Jpeg,
        width: final_w,
        height: final_h,
        rgba: final_rgba,
        original_color_model: color_model,
        original_bit_depth: 8,
        has_alpha: false,
        dpi,
        exif_orientation_applied: orientation,
        icc_profile,
        text_metadata,
    })
}

struct JpegBitWriter {
    out: Vec<u8>,
    buf: u32,
    bits: u32,
}

impl JpegBitWriter {
    fn new(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            buf: 0,
            bits: 0,
        }
    }

    #[inline]
    fn write_bits(&mut self, code: u32, len: u32) {
        if len == 0 {
            return;
        }
        self.buf = (self.buf << len) | (code & ((1u32 << len) - 1));
        self.bits += len;
        while self.bits >= 8 {
            self.bits -= 8;
            let b = ((self.buf >> self.bits) & 0xFF) as u8;
            self.out.push(b);
            if b == 0xFF {
                self.out.push(0x00);
            }
        }
    }

    fn flush_pad_ones(&mut self) {
        if self.bits > 0 {
            let pad = 8 - self.bits;
            self.write_bits((1u32 << pad) - 1, pad);
        }
    }
}

fn build_huffman_encode_lut(bits: &[u8; 16], vals: &[u8]) -> [(u16, u8); 256] {
    let mut lut = [(0u16, 0u8); 256];
    let mut code = 0u16;
    let mut k = 0usize;
    for len in 1..=16u8 {
        for _ in 0..(bits[(len - 1) as usize] as usize) {
            let sym = vals[k] as usize;
            lut[sym] = (code, len);
            code += 1;
            k += 1;
        }
        code <<= 1;
    }
    lut
}

fn fdct_8x8_int(block: &[i32; 64], out: &mut [i32; 64]) {
    const C0: i64 = 5793;
    const C1: i64 = 8035;
    const C2: i64 = 7568;
    const C3: i64 = 6811;
    const C5: i64 = 4551;
    const C6: i64 = 3135;
    const C7: i64 = 1598;

    let mut tmp = [0i64; 64];
    for r in 0..8 {
        let base = r * 8;
        let s0 = (block[base] + block[base + 7]) as i64;
        let d0 = (block[base] - block[base + 7]) as i64;
        let s1 = (block[base + 1] + block[base + 6]) as i64;
        let d1 = (block[base + 1] - block[base + 6]) as i64;
        let s2 = (block[base + 2] + block[base + 5]) as i64;
        let d2 = (block[base + 2] - block[base + 5]) as i64;
        let s3 = (block[base + 3] + block[base + 4]) as i64;
        let d3 = (block[base + 3] - block[base + 4]) as i64;

        let e0 = s0 + s3;
        let e3 = s0 - s3;
        let e1 = s1 + s2;
        let e2 = s1 - s2;

        tmp[base] = ((e0 + e1) * C0 + 1024) >> 11;
        tmp[base + 4] = ((e0 - e1) * C0 + 1024) >> 11;
        tmp[base + 2] = (e3 * C2 + e2 * C6 + 1024) >> 11;
        tmp[base + 6] = (e3 * C6 - e2 * C2 + 1024) >> 11;

        tmp[base + 1] = (d0 * C1 + d1 * C3 + d2 * C5 + d3 * C7 + 1024) >> 11;
        tmp[base + 3] = (d0 * C3 - d1 * C7 - d2 * C1 - d3 * C5 + 1024) >> 11;
        tmp[base + 5] = (d0 * C5 - d1 * C1 + d2 * C7 + d3 * C3 + 1024) >> 11;
        tmp[base + 7] = (d0 * C7 - d1 * C5 + d2 * C3 - d3 * C1 + 1024) >> 11;
    }

    const ROUND: i64 = 1 << 16;
    for c in 0..8 {
        let s0 = tmp[c] + tmp[c + 56];
        let d0 = tmp[c] - tmp[c + 56];
        let s1 = tmp[c + 8] + tmp[c + 48];
        let d1 = tmp[c + 8] - tmp[c + 48];
        let s2 = tmp[c + 16] + tmp[c + 40];
        let d2 = tmp[c + 16] - tmp[c + 40];
        let s3 = tmp[c + 24] + tmp[c + 32];
        let d3 = tmp[c + 24] - tmp[c + 32];

        let e0 = s0 + s3;
        let e3 = s0 - s3;
        let e1 = s1 + s2;
        let e2 = s1 - s2;

        out[c] = (((e0 + e1) * C0 + ROUND) >> 17) as i32;
        out[c + 32] = (((e0 - e1) * C0 + ROUND) >> 17) as i32;
        out[c + 16] = ((e3 * C2 + e2 * C6 + ROUND) >> 17) as i32;
        out[c + 48] = ((e3 * C6 - e2 * C2 + ROUND) >> 17) as i32;

        out[c + 8] = ((d0 * C1 + d1 * C3 + d2 * C5 + d3 * C7 + ROUND) >> 17) as i32;
        out[c + 24] = ((d0 * C3 - d1 * C7 - d2 * C1 - d3 * C5 + ROUND) >> 17) as i32;
        out[c + 40] = ((d0 * C5 - d1 * C1 + d2 * C7 + d3 * C3 + ROUND) >> 17) as i32;
        out[c + 56] = ((d0 * C7 - d1 * C5 + d2 * C3 - d3 * C1 + ROUND) >> 17) as i32;
    }
}

#[inline]
fn magnitude_bits(v: i32) -> (u8, u32) {
    if v == 0 {
        return (0, 0);
    }
    let abs_v = v.unsigned_abs();
    let nbits = (32 - abs_v.leading_zeros()) as u8;
    let code = if v > 0 {
        abs_v
    } else {
        ((1u32 << nbits) - 1) - abs_v
    };
    (nbits, code)
}

fn encode_block_huffman(
    bw: &mut JpegBitWriter,
    fdct: &[i32; 64],
    qtable: &[u16; 64],
    prev_dc: &mut i32,
    dc_lut: &[(u16, u8); 256],
    ac_lut: &[(u16, u8); 256],
) {
    let mut zz = [0i32; 64];
    for k in 0..64 {
        let idx = ZIGZAG[k];
        let q = (qtable[idx] as i32).max(1);
        let c = fdct[idx];
        zz[k] = if c >= 0 {
            (c + q / 2) / q
        } else {
            (c - q / 2) / q
        };
    }

    let dc_diff = zz[0] - *prev_dc;
    *prev_dc = zz[0];
    let (dc_cat, dc_bits) = magnitude_bits(dc_diff);
    let (dc_code, dc_clen) = dc_lut[dc_cat as usize];
    bw.write_bits(dc_code as u32, dc_clen as u32);
    bw.write_bits(dc_bits, dc_cat as u32);

    let mut zero_run = 0usize;
    for &ac in &zz[1..] {
        if ac == 0 {
            zero_run += 1;
        } else {
            while zero_run >= 16 {
                let (z_code, z_len) = ac_lut[0xF0];
                bw.write_bits(z_code as u32, z_len as u32);
                zero_run -= 16;
            }
            let (cat, amp) = magnitude_bits(ac);
            let sym = ((zero_run as u8) << 4) | cat;
            let (hc, hl) = ac_lut[sym as usize];
            bw.write_bits(hc as u32, hl as u32);
            bw.write_bits(amp, cat as u32);
            zero_run = 0;
        }
    }
    if zero_run > 0 {
        let (eob_c, eob_l) = ac_lut[0x00];
        bw.write_bits(eob_c as u32, eob_l as u32);
    }
}

fn scale_quant_table(base: &[u16; 64], quality: u8) -> [u16; 64] {
    let q = (quality.clamp(1, 100)) as u32;
    let scale = if q < 50 { 5000 / q } else { 200 - q * 2 };
    let mut out = [1u16; 64];
    for i in 0..64 {
        let v = ((base[i] as u32) * scale + 50) / 100;
        out[i] = v.clamp(1, 255) as u16;
    }
    out
}

pub fn encode_jpeg_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    quality: u8,
    dpi: Option<PhysicalDpi>,
) -> Result<Vec<u8>, ImageError> {
    if width == 0 || height == 0 || width > 65_535 || height > 65_535 {
        return Err(ImageError::InvalidDimensions { width, height });
    }
    let w = width as usize;
    let h = height as usize;
    if rgba.len() < w * h * 4 {
        return Err(ImageError::UnexpectedEof("encode_jpeg_rgba pixel buffer"));
    }

    let q_luma = scale_quant_table(&STD_LUMA_Q50, quality);
    let q_chroma = scale_quant_table(&STD_CHROMA_Q50, quality);

    let dc_luma_lut = build_huffman_encode_lut(&STD_DC_LUMA_BITS, &STD_DC_LUMA_VALS);
    let dc_chroma_lut = build_huffman_encode_lut(&STD_DC_CHROMA_BITS, &STD_DC_CHROMA_VALS);
    let ac_luma_lut = build_huffman_encode_lut(&STD_AC_LUMA_BITS, &STD_AC_LUMA_VALS);
    let ac_chroma_lut = build_huffman_encode_lut(&STD_AC_CHROMA_BITS, &STD_AC_CHROMA_VALS);

    let mut out = Vec::with_capacity(w * h / 2 + 1024);
    out.extend_from_slice(&[0xFF, 0xD8]);

    let d = dpi.unwrap_or_default();
    let xd = (d.x_dpi.round() as u16).max(1);
    let yd = (d.y_dpi.round() as u16).max(1);
    out.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
    out.extend_from_slice(b"JFIF\0");
    out.extend_from_slice(&[0x01, 0x01, 0x01]);
    out.extend_from_slice(&xd.to_be_bytes());
    out.extend_from_slice(&yd.to_be_bytes());
    out.extend_from_slice(&[0x00, 0x00]);

    for (tid, qt) in [(0u8, &q_luma), (1u8, &q_chroma)] {
        out.extend_from_slice(&[0xFF, 0xDB, 0x00, 67, tid]);
        for k in 0..64 {
            out.push(qt[ZIGZAG[k]] as u8);
        }
    }

    out.extend_from_slice(&[0xFF, 0xC0, 0x00, 17, 8]);
    out.extend_from_slice(&(height as u16).to_be_bytes());
    out.extend_from_slice(&(width as u16).to_be_bytes());
    out.extend_from_slice(&[3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);

    let write_dht = |dst: &mut Vec<u8>, tc_th: u8, bits: &[u8; 16], vals: &[u8]| {
        let len = (2 + 1 + 16 + vals.len()) as u16;
        dst.extend_from_slice(&[0xFF, 0xC4]);
        dst.extend_from_slice(&len.to_be_bytes());
        dst.push(tc_th);
        dst.extend_from_slice(bits);
        dst.extend_from_slice(vals);
    };
    write_dht(&mut out, 0x00, &STD_DC_LUMA_BITS, &STD_DC_LUMA_VALS);
    write_dht(&mut out, 0x10, &STD_AC_LUMA_BITS, &STD_AC_LUMA_VALS);
    write_dht(&mut out, 0x01, &STD_DC_CHROMA_BITS, &STD_DC_CHROMA_VALS);
    write_dht(&mut out, 0x11, &STD_AC_CHROMA_BITS, &STD_AC_CHROMA_VALS);

    let mcu_cols = w.div_ceil(8);
    let mcu_rows = h.div_ceil(8);
    let ri = (mcu_cols as u16).max(1);
    out.extend_from_slice(&[0xFF, 0xDD, 0x00, 0x04]);
    out.extend_from_slice(&ri.to_be_bytes());

    out.extend_from_slice(&[0xFF, 0xDA, 0x00, 12, 3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);

    let mut bw = JpegBitWriter::new(w * h / 2 + 256);
    let mut prev_y = 0i32;
    let mut prev_cb = 0i32;
    let mut prev_cr = 0i32;
    let mut y_blk = [0i32; 64];
    let mut cb_blk = [0i32; 64];
    let mut cr_blk = [0i32; 64];
    let mut fdct_out = [0i32; 64];
    let mut mcu_idx = 0usize;
    let total_mcus = mcu_cols * mcu_rows;

    for by in 0..mcu_rows {
        for bx in 0..mcu_cols {
            if mcu_idx > 0 && mcu_idx < total_mcus && mcu_idx.is_multiple_of(ri as usize) {
                bw.flush_pad_ones();
                let rst_num = (((mcu_idx / (ri as usize)) - 1) & 7) as u8;
                bw.out.extend_from_slice(&[0xFF, 0xD0 + rst_num]);
                prev_y = 0;
                prev_cb = 0;
                prev_cr = 0;
            }

            for r in 0..8 {
                let py = (by * 8 + r).min(h - 1);
                for c in 0..8 {
                    let px = (bx * 8 + c).min(w - 1);
                    let off = (py * w + px) * 4;
                    let rr = rgba[off] as i32;
                    let gg = rgba[off + 1] as i32;
                    let bb = rgba[off + 2] as i32;
                    let yv = ((4899 * rr + 9617 * gg + 1868 * bb + 8192) >> 14) - 128;
                    let cbv = (-2764 * rr - 5428 * gg + 8192 * bb + 8192) >> 14;
                    let crv = (8192 * rr - 6860 * gg - 1332 * bb + 8192) >> 14;
                    y_blk[r * 8 + c] = yv.clamp(-128, 127);
                    cb_blk[r * 8 + c] = cbv.clamp(-128, 127);
                    cr_blk[r * 8 + c] = crv.clamp(-128, 127);
                }
            }

            fdct_8x8_int(&y_blk, &mut fdct_out);
            encode_block_huffman(
                &mut bw,
                &fdct_out,
                &q_luma,
                &mut prev_y,
                &dc_luma_lut,
                &ac_luma_lut,
            );

            fdct_8x8_int(&cb_blk, &mut fdct_out);
            encode_block_huffman(
                &mut bw,
                &fdct_out,
                &q_chroma,
                &mut prev_cb,
                &dc_chroma_lut,
                &ac_chroma_lut,
            );

            fdct_8x8_int(&cr_blk, &mut fdct_out);
            encode_block_huffman(
                &mut bw,
                &fdct_out,
                &q_chroma,
                &mut prev_cr,
                &dc_chroma_lut,
                &ac_chroma_lut,
            );

            mcu_idx += 1;
        }
    }

    bw.flush_pad_ones();
    out.extend_from_slice(&bw.out);
    out.extend_from_slice(&[0xFF, 0xD9]);
    Ok(out)
}
