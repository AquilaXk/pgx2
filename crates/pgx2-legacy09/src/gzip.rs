#![forbid(unsafe_code)]

use pgx2_container::{crc32_ieee, inflate_raw_deflate, DeflateError};
use pgx2_contracts::SecurityBudget;

const HASH_BITS: usize = 14;
const HASH_SIZE: usize = 1 << HASH_BITS;
const WINDOW_SIZE: usize = 32_768;
const MIN_MATCH: usize = 4;
const MAX_MATCH: usize = 258;

struct BitWriter {
    out: Vec<u8>,
    bit_buf: u64,
    bit_count: u32,
}

impl BitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            bit_buf: 0,
            bit_count: 0,
        }
    }

    #[inline(always)]
    fn write_bits_lsb(&mut self, val: u32, nbits: u32) {
        if nbits == 0 {
            return;
        }
        let mask = if nbits == 32 {
            u32::MAX as u64
        } else {
            (1u64 << nbits) - 1
        };
        self.bit_buf |= ((val as u64) & mask) << self.bit_count;
        self.bit_count += nbits;
        while self.bit_count >= 8 {
            self.out.push((self.bit_buf & 0xFF) as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
        }
    }

    #[inline(always)]
    fn write_huffman_msb(&mut self, code: u16, len: u32) {
        let rev = code.reverse_bits() >> (16 - len);
        self.write_bits_lsb(rev as u32, len);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bit_count > 0 {
            self.out.push((self.bit_buf & 0xFF) as u8);
            self.bit_buf = 0;
            self.bit_count = 0;
        }
        self.out
    }
}

#[inline(always)]
fn emit_fixed_lit_len(bw: &mut BitWriter, sym: u16) {
    if sym <= 143 {
        bw.write_huffman_msb(0x30 + sym, 8);
    } else if sym <= 255 {
        bw.write_huffman_msb(0x190 + (sym - 144), 9);
    } else if sym <= 279 {
        bw.write_huffman_msb(sym - 256, 7);
    } else {
        bw.write_huffman_msb(0xC0 + (sym - 280), 8);
    }
}

#[inline(always)]
fn emit_fixed_length(bw: &mut BitWriter, len: usize) {
    const BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    if len == 258 {
        emit_fixed_lit_len(bw, 285);
        return;
    }
    let mut idx = 0usize;
    while idx + 1 < 28 && BASE[idx + 1] <= len {
        idx += 1;
    }
    emit_fixed_lit_len(bw, (257 + idx) as u16);
    let eb = EXTRA[idx];
    if eb > 0 {
        bw.write_bits_lsb((len - BASE[idx]) as u32, eb);
    }
}

#[inline(always)]
fn emit_fixed_distance(bw: &mut BitWriter, dist: usize) {
    const DBASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DEXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    let mut idx = 0usize;
    while idx + 1 < 30 && DBASE[idx + 1] <= dist {
        idx += 1;
    }
    bw.write_huffman_msb(idx as u16, 5);
    let eb = DEXTRA[idx];
    if eb > 0 {
        bw.write_bits_lsb((dist - DBASE[idx]) as u32, eb);
    }
}

#[inline(always)]
fn hash4(bytes: &[u8], pos: usize) -> usize {
    let v = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
    ((v.wrapping_mul(0x1E35_A7BD)) >> (32 - HASH_BITS)) as usize
}

#[inline(always)]
fn extend_match_swar(src: &[u8], a: usize, b: usize, max_len: usize) -> usize {
    let mut matched = 0usize;
    while matched + 8 <= max_len {
        let va = u64::from_le_bytes([
            src[a + matched],
            src[a + matched + 1],
            src[a + matched + 2],
            src[a + matched + 3],
            src[a + matched + 4],
            src[a + matched + 5],
            src[a + matched + 6],
            src[a + matched + 7],
        ]);
        let vb = u64::from_le_bytes([
            src[b + matched],
            src[b + matched + 1],
            src[b + matched + 2],
            src[b + matched + 3],
            src[b + matched + 4],
            src[b + matched + 5],
            src[b + matched + 6],
            src[b + matched + 7],
        ]);
        let diff = va ^ vb;
        if diff != 0 {
            return matched + ((diff.trailing_zeros() / 8) as usize);
        }
        matched += 8;
    }
    while matched < max_len && src[a + matched] == src[b + matched] {
        matched += 1;
    }
    matched
}

pub fn deflate_compress_fast(input: &[u8]) -> Vec<u8> {
    let mut bw = BitWriter::with_capacity((input.len() / 2).max(32));
    bw.write_bits_lsb(1, 1);
    bw.write_bits_lsb(0b01, 2);

    if input.len() < MIN_MATCH {
        for &b in input {
            emit_fixed_lit_len(&mut bw, b as u16);
        }
        emit_fixed_lit_len(&mut bw, 256);
        return bw.finish();
    }

    let mut head = vec![u32::MAX; HASH_SIZE];
    let mut prev = vec![u32::MAX; WINDOW_SIZE];
    let mut pos = 0usize;
    let end = input.len();

    while pos < end {
        if pos + MIN_MATCH <= end {
            let h = hash4(input, pos);
            let mut cand = head[h];
            head[h] = pos as u32;
            prev[pos & (WINDOW_SIZE - 1)] = cand;

            let mut best_len = 0usize;
            let mut best_dist = 0usize;
            let max_len = (end - pos).min(MAX_MATCH);
            let mut chain_steps = 0usize;

            while cand != u32::MAX && chain_steps < 16 {
                let cpos = cand as usize;
                let dist = pos - cpos;
                if dist == 0 || dist > WINDOW_SIZE {
                    break;
                }
                if input[cpos..cpos + 4] == input[pos..pos + 4] {
                    let mlen = 4 + extend_match_swar(input, cpos + 4, pos + 4, max_len - 4);
                    if mlen > best_len {
                        best_len = mlen;
                        best_dist = dist;
                        if best_len == max_len || best_len >= 64 {
                            break;
                        }
                    }
                }
                cand = prev[cpos & (WINDOW_SIZE - 1)];
                chain_steps += 1;
            }

            if best_len >= MIN_MATCH {
                emit_fixed_length(&mut bw, best_len);
                emit_fixed_distance(&mut bw, best_dist);
                let step_end = (pos + best_len).min(end);
                let mut k = pos + 1;
                while k < step_end && k + MIN_MATCH <= end {
                    let hk = hash4(input, k);
                    prev[k & (WINDOW_SIZE - 1)] = head[hk];
                    head[hk] = k as u32;
                    k += 1;
                }
                pos += best_len;
                continue;
            }
        }
        emit_fixed_lit_len(&mut bw, input[pos] as u16);
        pos += 1;
    }

    emit_fixed_lit_len(&mut bw, 256);
    bw.finish()
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GzipError {
    TooShort,
    InvalidMagic,
    UnsupportedMethod(u8),
    TruncatedHeader,
    HeaderCrcMismatch,
    Deflate(DeflateError),
    Crc32Mismatch { expected: u32, actual: u32 },
    SizeMismatch { expected: u32, actual: u32 },
    LimitExceeded,
}

impl std::fmt::Display for GzipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GzipError::TooShort => write!(f, "gzip buffer too short"),
            GzipError::InvalidMagic => write!(f, "invalid gzip magic bytes"),
            GzipError::UnsupportedMethod(m) => {
                write!(f, "unsupported gzip compression method {}", m)
            }
            GzipError::TruncatedHeader => write!(f, "truncated gzip header"),
            GzipError::HeaderCrcMismatch => write!(f, "gzip header CRC16 mismatch"),
            GzipError::Deflate(e) => write!(f, "gzip deflate error: {}", e),
            GzipError::Crc32Mismatch { expected, actual } => {
                write!(
                    f,
                    "gzip CRC32 mismatch: expected {:#010x}, got {:#010x}",
                    expected, actual
                )
            }
            GzipError::SizeMismatch { expected, actual } => {
                write!(
                    f,
                    "gzip ISIZE mismatch: expected {}, got {}",
                    expected, actual
                )
            }
            GzipError::LimitExceeded => write!(f, "gzip output budget exceeded"),
        }
    }
}

impl std::error::Error for GzipError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            GzipError::Deflate(e) => Some(e),
            _ => None,
        }
    }
}

pub fn gzip_compress_bytes(input: &[u8]) -> Vec<u8> {
    let deflated = deflate_compress_fast(input);
    let crc = crc32_ieee(input);
    let isize_u32 = input.len() as u32;

    let mut out = Vec::with_capacity(10 + deflated.len() + 8);
    out.extend_from_slice(&[0x1F, 0x8B, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03]);
    out.extend_from_slice(&deflated);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&isize_u32.to_le_bytes());
    out
}

pub fn gunzip_bytes(gz: &[u8], budget: &SecurityBudget) -> Result<Vec<u8>, GzipError> {
    if budget.validate().is_err() {
        return Err(GzipError::LimitExceeded);
    }
    if gz.len() < 18 {
        return Err(GzipError::TooShort);
    }
    if gz[0] != 0x1F || gz[1] != 0x8B {
        return Err(GzipError::InvalidMagic);
    }
    if gz[2] != 0x08 {
        return Err(GzipError::UnsupportedMethod(gz[2]));
    }
    let flg = gz[3];
    let mut pos = 10usize;

    if (flg & 0x04) != 0 {
        if pos + 2 > gz.len() - 8 {
            return Err(GzipError::TruncatedHeader);
        }
        let xlen = u16::from_le_bytes([gz[pos], gz[pos + 1]]) as usize;
        pos += 2;
        if pos + xlen > gz.len() - 8 {
            return Err(GzipError::TruncatedHeader);
        }
        pos += xlen;
    }
    if (flg & 0x08) != 0 {
        while pos < gz.len() - 8 && gz[pos] != 0 {
            pos += 1;
        }
        if pos >= gz.len() - 8 {
            return Err(GzipError::TruncatedHeader);
        }
        pos += 1;
    }
    if (flg & 0x10) != 0 {
        while pos < gz.len() - 8 && gz[pos] != 0 {
            pos += 1;
        }
        if pos >= gz.len() - 8 {
            return Err(GzipError::TruncatedHeader);
        }
        pos += 1;
    }
    if (flg & 0x02) != 0 {
        if pos + 2 > gz.len() - 8 {
            return Err(GzipError::TruncatedHeader);
        }
        let expected_hcrc = u16::from_le_bytes([gz[pos], gz[pos + 1]]);
        let actual_hcrc = (crc32_ieee(&gz[..pos]) & 0xFFFF) as u16;
        if expected_hcrc != actual_hcrc {
            return Err(GzipError::HeaderCrcMismatch);
        }
        pos += 2;
    }

    let trailer_pos = gz.len() - 8;
    let deflate_stream = &gz[pos..trailer_pos];
    let expected_crc = u32::from_le_bytes([
        gz[trailer_pos],
        gz[trailer_pos + 1],
        gz[trailer_pos + 2],
        gz[trailer_pos + 3],
    ]);
    let expected_isize = u32::from_le_bytes([
        gz[trailer_pos + 4],
        gz[trailer_pos + 5],
        gz[trailer_pos + 6],
        gz[trailer_pos + 7],
    ]);

    let hint = (expected_isize as usize).min(budget.max_entry_bytes());
    let plain = inflate_raw_deflate(deflate_stream, hint, budget.max_entry_bytes())
        .map_err(GzipError::Deflate)?;
    if plain.len() > budget.max_entry_bytes() {
        return Err(GzipError::LimitExceeded);
    }

    let actual_crc = crc32_ieee(&plain);
    if actual_crc != expected_crc {
        return Err(GzipError::Crc32Mismatch {
            expected: expected_crc,
            actual: actual_crc,
        });
    }
    if (plain.len() as u32) != expected_isize {
        return Err(GzipError::SizeMismatch {
            expected: expected_isize,
            actual: plain.len() as u32,
        });
    }
    Ok(plain)
}
