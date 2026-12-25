#![forbid(unsafe_code)]

/// Computes or performs `read_u64_le` in `bit_swar`.
#[inline]
pub fn read_u64_le(slice: &[u8], offset: usize) -> u64 {
    let b = &slice[offset..offset + 8];
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Computes or performs `read_u32_le` in `bit_swar`.
#[inline]
pub fn read_u32_le(slice: &[u8], offset: usize) -> u32 {
    let b = &slice[offset..offset + 4];
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Computes or performs `hash4_14bit` in `bit_swar`.
#[inline]
pub fn hash4_14bit(val: u32) -> usize {
    ((val.wrapping_mul(0x1E35_A7BD)) >> 18) as usize
}

/// Computes or performs `fast_match_len_swar` in `bit_swar`.
#[inline]
pub fn fast_match_len_swar(buf: &[u8], mut a: usize, mut b: usize) -> usize {
    let start_b = b;
    let len = buf.len();
    while b + 8 <= len && a + 8 <= len {
        let va = read_u64_le(buf, a);
        let vb = read_u64_le(buf, b);
        let diff = va ^ vb;
        if diff != 0 {
            return (b - start_b) + ((diff.trailing_zeros() >> 3) as usize);
        }
        a += 8;
        b += 8;
    }
    while b < len && a < len && buf[a] == buf[b] {
        a += 1;
        b += 1;
    }
    b - start_b
}

/// Computes or performs `fast_copy_backref` in `bit_swar`.
#[inline]
pub fn fast_copy_backref(out: &mut Vec<u8>, offset: usize, mut copy_len: usize) {
    if offset == 1 && copy_len > 0 {
        let repeated = out[out.len() - 1];
        out.resize(out.len() + copy_len, repeated);
        return;
    }
    if offset == 2 && copy_len >= 8 {
        let b0 = out[out.len() - 2];
        let b1 = out[out.len() - 1];
        let pat = [b0, b1, b0, b1, b0, b1, b0, b1];
        while copy_len >= 8 {
            out.extend_from_slice(&pat);
            copy_len -= 8;
        }
    } else if offset == 4 && copy_len >= 8 {
        let base = out.len() - 4;
        let pat = [
            out[base],
            out[base + 1],
            out[base + 2],
            out[base + 3],
            out[base],
            out[base + 1],
            out[base + 2],
            out[base + 3],
        ];
        while copy_len >= 8 {
            out.extend_from_slice(&pat);
            copy_len -= 8;
        }
    } else if offset >= 8 && copy_len >= 8 {
        while copy_len >= 8 {
            let src_idx = out.len() - offset;
            let chunk = [
                out[src_idx],
                out[src_idx + 1],
                out[src_idx + 2],
                out[src_idx + 3],
                out[src_idx + 4],
                out[src_idx + 5],
                out[src_idx + 6],
                out[src_idx + 7],
            ];
            out.extend_from_slice(&chunk);
            copy_len -= 8;
        }
    }
    for _ in 0..copy_len {
        let byte = out[out.len() - offset];
        out.push(byte);
    }
}
