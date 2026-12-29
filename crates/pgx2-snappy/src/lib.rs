#![forbid(unsafe_code)]

//! IWA Snappy framing encoder/decoder with SWAR long-match acceleration and strict bounds.
//!
//! ```
//! use pgx2_snappy::{compress_iwa_chunks, decompress_iwa_chunks, DEFAULT_MAX_STREAM_BYTES};
//!
//! let payload = b"pure-Rust IWA snappy chunk roundtrip".repeat(32);
//! let framed = compress_iwa_chunks(&payload);
//! let restored = decompress_iwa_chunks(&framed, DEFAULT_MAX_STREAM_BYTES).expect("decompress");
//! assert_eq!(restored, payload);
//! ```

pub(crate) mod bit_swar;

use bit_swar::{fast_copy_backref, fast_match_len_swar, hash4_14bit, read_u32_le};
use std::fmt;

#[doc(hidden)]
pub const IWA_CHUNK_TYPE_COMPRESSED: u8 = 0x00;
#[doc(hidden)]
pub const IWA_MAX_UNCOMPRESSED_CHUNK: usize = 65_536;
#[doc(hidden)]
pub const IWA_MAX_STREAM_CHUNK_UNCOMPRESSED: usize = 4 * 1024 * 1024;
#[doc(hidden)]
pub const DEFAULT_MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
#[doc(hidden)]
pub struct SnappyStreamStats {
    pub chunk_count: u32,
    pub compressed_bytes: usize,
    pub uncompressed_bytes: usize,
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub enum SnappyError {
    UnexpectedEof,
    VarintOverflow,
    DecompressedLimitExceeded { declared: usize, limit: usize },
    InvalidCopyOffset { offset: usize, output_len: usize },
    LengthMismatch { expected: usize, actual: usize },
    InvalidIwaChunkType(u8),
    ChunkLengthOutOfBounds { declared: usize, remaining: usize },
}

impl fmt::Display for SnappyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "unexpected end of Snappy stream"),
            Self::VarintOverflow => write!(f, "Snappy varint length overflow"),
            Self::DecompressedLimitExceeded { declared, limit } => {
                write!(
                    f,
                    "Snappy decompressed length {} exceeds limit {}",
                    declared, limit
                )
            }
            Self::InvalidCopyOffset { offset, output_len } => {
                write!(
                    f,
                    "invalid Snappy copy offset {} for output length {}",
                    offset, output_len
                )
            }
            Self::LengthMismatch { expected, actual } => {
                write!(
                    f,
                    "Snappy decoded length mismatch: expected {}, got {}",
                    expected, actual
                )
            }
            Self::InvalidIwaChunkType(ty) => {
                write!(f, "unsupported IWA Snappy chunk type 0x{:02X}", ty)
            }
            Self::ChunkLengthOutOfBounds {
                declared,
                remaining,
            } => {
                write!(
                    f,
                    "Snappy chunk length {} exceeds {} remaining bytes",
                    declared, remaining
                )
            }
        }
    }
}

impl std::error::Error for SnappyError {}

#[inline]
#[doc(hidden)]
pub fn read_varint_u32(input: &[u8], pos: &mut usize) -> Result<u32, SnappyError> {
    if *pos < input.len() {
        let b0 = input[*pos];
        if (b0 & 0x80) == 0 {
            *pos += 1;
            return Ok(b0 as u32);
        }
    }
    let mut result: u32 = 0;
    let mut shift: u32 = 0;
    for i in 0..5 {
        if *pos >= input.len() {
            return Err(SnappyError::UnexpectedEof);
        }
        let byte = input[*pos];
        *pos += 1;
        if i == 4 && (byte & 0xF0) != 0 {
            return Err(SnappyError::VarintOverflow);
        }
        result |= ((byte & 0x7F) as u32) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err(SnappyError::VarintOverflow)
}

#[inline]
#[doc(hidden)]
pub fn write_varint_u32(mut val: u32, out: &mut Vec<u8>) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

#[doc(hidden)]
pub fn peek_raw_uncompressed_len(input: &[u8]) -> Result<usize, SnappyError> {
    let mut pos = 0;
    read_varint_u32(input, &mut pos).map(|v| v as usize)
}

#[doc(hidden)]
pub fn inspect_iwa_stream(
    input: &[u8],
    max_total_len: usize,
) -> Result<SnappyStreamStats, SnappyError> {
    if max_total_len == 0 {
        return Err(SnappyError::DecompressedLimitExceeded {
            declared: input.len(),
            limit: 0,
        });
    }
    let mut pos = 0usize;
    let mut stats = SnappyStreamStats {
        chunk_count: 0,
        compressed_bytes: input.len(),
        uncompressed_bytes: 0,
    };
    let per_chunk_cap = max_total_len.min(IWA_MAX_STREAM_CHUNK_UNCOMPRESSED);
    while pos < input.len() {
        if input.len() - pos < 4 {
            return Err(SnappyError::UnexpectedEof);
        }
        let chunk_type = input[pos];
        if chunk_type != IWA_CHUNK_TYPE_COMPRESSED {
            return Err(SnappyError::InvalidIwaChunkType(chunk_type));
        }
        let comp_len =
            u32::from_le_bytes([input[pos + 1], input[pos + 2], input[pos + 3], 0]) as usize;
        pos = pos.checked_add(4).ok_or(SnappyError::VarintOverflow)?;
        if comp_len > input.len() - pos {
            return Err(SnappyError::ChunkLengthOutOfBounds {
                declared: comp_len,
                remaining: input.len() - pos,
            });
        }
        let block_uncomp = peek_raw_uncompressed_len(&input[pos..pos + comp_len])?;
        if block_uncomp > per_chunk_cap {
            return Err(SnappyError::DecompressedLimitExceeded {
                declared: block_uncomp,
                limit: per_chunk_cap,
            });
        }
        let next_total = stats
            .uncompressed_bytes
            .checked_add(block_uncomp)
            .ok_or(SnappyError::VarintOverflow)?;
        if next_total > max_total_len {
            return Err(SnappyError::DecompressedLimitExceeded {
                declared: next_total,
                limit: max_total_len,
            });
        }
        stats.chunk_count = stats
            .chunk_count
            .checked_add(1)
            .ok_or(SnappyError::VarintOverflow)?;
        stats.uncompressed_bytes = next_total;
        pos = pos
            .checked_add(comp_len)
            .ok_or(SnappyError::VarintOverflow)?;
    }
    Ok(stats)
}

#[doc(hidden)]
pub fn decompress_raw_into(
    input: &[u8],
    max_len: usize,
    out: &mut Vec<u8>,
) -> Result<usize, SnappyError> {
    if max_len == 0 {
        return Err(SnappyError::DecompressedLimitExceeded {
            declared: input.len(),
            limit: 0,
        });
    }
    let mut pos = 0usize;
    let declared_len = read_varint_u32(input, &mut pos)? as usize;
    if declared_len > max_len {
        return Err(SnappyError::DecompressedLimitExceeded {
            declared: declared_len,
            limit: max_len,
        });
    }
    let base_len = out.len();
    let target_end = base_len
        .checked_add(declared_len)
        .ok_or(SnappyError::VarintOverflow)?;
    let progressive_reserve = declared_len
        .min(IWA_MAX_UNCOMPRESSED_CHUNK)
        .min(input.len().saturating_mul(8).max(256));
    out.reserve(progressive_reserve);

    while pos < input.len() {
        let tag = input[pos];
        pos += 1;
        match tag & 0x03 {
            0b00 => {
                let code = (tag >> 2) as usize;
                let lit_len = if code < 60 {
                    code + 1
                } else {
                    let extra = code - 59;
                    let next_pos = pos.checked_add(extra).ok_or(SnappyError::UnexpectedEof)?;
                    if next_pos > input.len() {
                        return Err(SnappyError::UnexpectedEof);
                    }
                    let mut len_minus_one: usize = 0;
                    for i in 0..extra {
                        len_minus_one |= (input[pos + i] as usize) << (8 * i);
                    }
                    pos = next_pos;
                    len_minus_one
                        .checked_add(1)
                        .ok_or(SnappyError::VarintOverflow)?
                };
                let end_in = pos.checked_add(lit_len).ok_or(SnappyError::UnexpectedEof)?;
                if end_in > input.len() {
                    return Err(SnappyError::UnexpectedEof);
                }
                let next_out = out
                    .len()
                    .checked_add(lit_len)
                    .ok_or(SnappyError::VarintOverflow)?;
                if next_out > target_end {
                    return Err(SnappyError::LengthMismatch {
                        expected: declared_len,
                        actual: (out.len() - base_len).saturating_add(lit_len),
                    });
                }
                out.extend_from_slice(&input[pos..end_in]);
                pos = end_in;
            }
            0b01 => {
                if pos >= input.len() {
                    return Err(SnappyError::UnexpectedEof);
                }
                let b1 = input[pos] as usize;
                pos += 1;
                let copy_len = (((tag >> 2) & 0x07) as usize) + 4;
                let offset = (((tag >> 5) as usize) << 8) | b1;
                let produced = out.len() - base_len;
                if offset == 0 || offset > produced {
                    return Err(SnappyError::InvalidCopyOffset {
                        offset,
                        output_len: produced,
                    });
                }
                let next_out = out
                    .len()
                    .checked_add(copy_len)
                    .ok_or(SnappyError::VarintOverflow)?;
                if next_out > target_end {
                    return Err(SnappyError::LengthMismatch {
                        expected: declared_len,
                        actual: produced.saturating_add(copy_len),
                    });
                }
                fast_copy_backref(out, offset, copy_len);
            }
            0b10 => {
                let end_in = pos.checked_add(2).ok_or(SnappyError::UnexpectedEof)?;
                if end_in > input.len() {
                    return Err(SnappyError::UnexpectedEof);
                }
                let offset = u16::from_le_bytes([input[pos], input[pos + 1]]) as usize;
                pos = end_in;
                let copy_len = ((tag >> 2) as usize) + 1;
                let produced = out.len() - base_len;
                if offset == 0 || offset > produced {
                    return Err(SnappyError::InvalidCopyOffset {
                        offset,
                        output_len: produced,
                    });
                }
                let next_out = out
                    .len()
                    .checked_add(copy_len)
                    .ok_or(SnappyError::VarintOverflow)?;
                if next_out > target_end {
                    return Err(SnappyError::LengthMismatch {
                        expected: declared_len,
                        actual: produced.saturating_add(copy_len),
                    });
                }
                fast_copy_backref(out, offset, copy_len);
            }
            0b11 => {
                let end_in = pos.checked_add(4).ok_or(SnappyError::UnexpectedEof)?;
                if end_in > input.len() {
                    return Err(SnappyError::UnexpectedEof);
                }
                let offset = u32::from_le_bytes([
                    input[pos],
                    input[pos + 1],
                    input[pos + 2],
                    input[pos + 3],
                ]) as usize;
                pos = end_in;
                let copy_len = ((tag >> 2) as usize) + 1;
                let produced = out.len() - base_len;
                if offset == 0 || offset > produced {
                    return Err(SnappyError::InvalidCopyOffset {
                        offset,
                        output_len: produced,
                    });
                }
                let next_out = out
                    .len()
                    .checked_add(copy_len)
                    .ok_or(SnappyError::VarintOverflow)?;
                if next_out > target_end {
                    return Err(SnappyError::LengthMismatch {
                        expected: declared_len,
                        actual: produced.saturating_add(copy_len),
                    });
                }
                fast_copy_backref(out, offset, copy_len);
            }
            _ => unreachable!(),
        }
    }

    let actual_block = out.len() - base_len;
    if actual_block != declared_len {
        return Err(SnappyError::LengthMismatch {
            expected: declared_len,
            actual: actual_block,
        });
    }
    Ok(actual_block)
}

#[doc(hidden)]
pub fn decompress_raw(input: &[u8], max_len: usize) -> Result<Vec<u8>, SnappyError> {
    let mut out = Vec::new();
    let _ = decompress_raw_into(input, max_len, &mut out)?;
    Ok(out)
}

#[inline]
fn emit_literal(lit: &[u8], out: &mut Vec<u8>) {
    if lit.is_empty() {
        return;
    }
    let n = lit.len() - 1;
    if n < 60 {
        out.push((n as u8) << 2);
    } else if n <= 0xFF {
        out.push(60 << 2);
        out.push(n as u8);
    } else if n <= 0xFFFF {
        out.push(61 << 2);
        out.extend_from_slice(&(n as u16).to_le_bytes());
    } else if n <= 0xFF_FFFF {
        out.push(62 << 2);
        let bytes = (n as u32).to_le_bytes();
        out.extend_from_slice(&bytes[..3]);
    } else {
        out.push(63 << 2);
        out.extend_from_slice(&(n as u32).to_le_bytes());
    }
    out.extend_from_slice(lit);
}

#[inline]
fn emit_copy(offset: usize, mut len: usize, out: &mut Vec<u8>) {
    while len >= 68 && offset <= 65_535 {
        out.push((63u8 << 2) | 0b10);
        out.extend_from_slice(&(offset as u16).to_le_bytes());
        len -= 64;
    }
    if len > 64 && offset <= 65_535 {
        out.push((59u8 << 2) | 0b10);
        out.extend_from_slice(&(offset as u16).to_le_bytes());
        len -= 60;
    }
    while len > 0 {
        if (4..=11).contains(&len) && offset <= 2047 {
            let len_bits = ((len - 4) as u8) << 2;
            let off_hi = (((offset >> 8) & 0x07) as u8) << 5;
            out.push(off_hi | len_bits | 0b01);
            out.push((offset & 0xFF) as u8);
            break;
        }
        let step = len.min(64);
        if offset <= 65_535 {
            out.push((((step - 1) as u8) << 2) | 0b10);
            out.extend_from_slice(&(offset as u16).to_le_bytes());
        } else {
            out.push((((step - 1) as u8) << 2) | 0b11);
            out.extend_from_slice(&(offset as u32).to_le_bytes());
        }
        len -= step;
    }
}

#[doc(hidden)]
pub fn compress_raw_into(input: &[u8], table: &mut [u32; 1 << 14], out: &mut Vec<u8>) {
    write_varint_u32(input.len() as u32, out);
    if input.len() < 16 {
        emit_literal(input, out);
        return;
    }

    table.fill(u32::MAX);
    let mut lit_start = 0usize;
    let mut pos = 0usize;
    let limit = input.len() - 4;

    while pos <= limit {
        let cur4 = read_u32_le(input, pos);
        let h = hash4_14bit(cur4);
        let cand_u32 = table[h];
        table[h] = pos as u32;

        if cand_u32 != u32::MAX {
            let cand = cand_u32 as usize;
            let offset = pos - cand;
            if offset > 0 && offset <= 65_535 && read_u32_le(input, cand) == cur4 {
                emit_literal(&input[lit_start..pos], out);
                let extra = fast_match_len_swar(input, cand + 4, pos + 4);
                let match_len = 4 + extra;
                emit_copy(offset, match_len, out);
                pos += match_len;
                lit_start = pos;
                if pos <= limit {
                    let prev_val = read_u32_le(input, pos - 1);
                    table[hash4_14bit(prev_val)] = (pos - 1) as u32;
                }
                continue;
            }
        }
        let skip = 1 + ((pos - lit_start) >> 5);
        pos += skip;
    }

    if lit_start < input.len() {
        emit_literal(&input[lit_start..], out);
    }
}

#[doc(hidden)]
pub fn compress_raw(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len().saturating_add(32));
    let mut table = Box::new([u32::MAX; 1 << 14]);
    compress_raw_into(input, &mut table, &mut out);
    out
}

#[doc(hidden)]
pub fn decompress_iwa_chunks(input: &[u8], max_total_len: usize) -> Result<Vec<u8>, SnappyError> {
    let stats = inspect_iwa_stream(input, max_total_len)?;
    let initial_cap = stats
        .uncompressed_bytes
        .min(IWA_MAX_UNCOMPRESSED_CHUNK)
        .min(input.len().saturating_mul(8).max(256));
    let mut out = Vec::with_capacity(initial_cap);
    let mut pos = 0usize;
    let per_chunk_cap = max_total_len.min(IWA_MAX_STREAM_CHUNK_UNCOMPRESSED);

    while pos < input.len() {
        let comp_len =
            u32::from_le_bytes([input[pos + 1], input[pos + 2], input[pos + 3], 0]) as usize;
        pos = pos.checked_add(4).ok_or(SnappyError::VarintOverflow)?;
        let end_pos = pos
            .checked_add(comp_len)
            .ok_or(SnappyError::VarintOverflow)?;
        let remaining_budget = max_total_len.saturating_sub(out.len()).min(per_chunk_cap);
        let _ = decompress_raw_into(&input[pos..end_pos], remaining_budget, &mut out)?;
        pos = end_pos;
    }

    Ok(out)
}

#[doc(hidden)]
pub fn compress_iwa_chunks(uncompressed: &[u8]) -> Vec<u8> {
    let mut table = Box::new([u32::MAX; 1 << 14]);
    if uncompressed.is_empty() {
        let mut block = Vec::with_capacity(8);
        compress_raw_into(&[], &mut table, &mut block);
        let len_bytes = (block.len() as u32).to_le_bytes();
        let mut out = vec![
            IWA_CHUNK_TYPE_COMPRESSED,
            len_bytes[0],
            len_bytes[1],
            len_bytes[2],
        ];
        out.extend_from_slice(&block);
        return out;
    }
    let mut out = Vec::with_capacity(uncompressed.len() / 2 + 64);
    let mut block_buf = Vec::with_capacity(IWA_MAX_UNCOMPRESSED_CHUNK + 64);
    for chunk in uncompressed.chunks(IWA_MAX_UNCOMPRESSED_CHUNK) {
        block_buf.clear();
        compress_raw_into(chunk, &mut table, &mut block_buf);
        let len_bytes = (block_buf.len() as u32).to_le_bytes();
        out.push(IWA_CHUNK_TYPE_COMPRESSED);
        out.extend_from_slice(&len_bytes[..3]);
        out.extend_from_slice(&block_buf);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_vectors_a_b_c_and_rle_fast_paths() {
        let a = [0x07, 0x08, 0x78, 0x61, 0x62, 0x01, 0x02];
        assert_eq!(decompress_raw(&a, 1024).unwrap(), b"xababab");

        let b = [0x08, 0x08, 0x61, 0x62, 0x63, 0x12, 0x03, 0x00];
        assert_eq!(decompress_raw(&b, 1024).unwrap(), b"abcabcab");

        let c = [0x07, 0x08, 0x61, 0x62, 0x63, 0x0f, 0x03, 0x00, 0x00, 0x00];
        assert_eq!(decompress_raw(&c, 1024).unwrap(), b"abcabca");

        let rle_zeros = vec![0xAAu8; 4096];
        let comp = compress_raw(&rle_zeros);
        assert!(comp.len() <= 205);
        assert_eq!(decompress_raw(&comp, 8192).unwrap(), rle_zeros);
    }

    #[test]
    fn rejects_invalid_offsets_and_standard_snappy_header() {
        let bad_offset = [0x05, 0x04, b'a', b'b', 0x01, 0x00];
        assert!(matches!(
            decompress_raw(&bad_offset, 1024),
            Err(SnappyError::InvalidCopyOffset { offset: 0, .. })
        ));

        let standard_framing = [0xFF, 0x06, 0x00, 0x00, b's', b'N', b'a', b'P', b'p', b'Y'];
        assert_eq!(
            decompress_iwa_chunks(&standard_framing, 1024),
            Err(SnappyError::InvalidIwaChunkType(0xFF))
        );
    }

    #[test]
    fn rejects_oversized_chunk_varint_without_preallocating_64mib() {
        let mut bomb = vec![IWA_CHUNK_TYPE_COMPRESSED, 0x05, 0x00, 0x00];
        write_varint_u32(60 * 1024 * 1024, &mut bomb);
        bomb.push(0);
        assert!(matches!(
            decompress_iwa_chunks(&bomb, DEFAULT_MAX_STREAM_BYTES),
            Err(SnappyError::DecompressedLimitExceeded { .. })
        ));
    }

    #[test]
    fn swar_multi_chunk_korean_roundtrip_and_stream_inspection() {
        let unit =
            "순수 Rust IWA (.pages) 문서 편집기 엔진 pgx2 SWAR 64비트 매칭 검증 문장입니다.\n";
        let payload = unit.repeat(2400).into_bytes();
        let framed = compress_iwa_chunks(&payload);
        let stats = inspect_iwa_stream(&framed, DEFAULT_MAX_STREAM_BYTES).unwrap();
        assert_eq!(stats.uncompressed_bytes, payload.len());
        assert!(stats.chunk_count >= 3);
        let restored = decompress_iwa_chunks(&framed, DEFAULT_MAX_STREAM_BYTES).unwrap();
        assert_eq!(restored, payload);
    }
}
