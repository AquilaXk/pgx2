#![forbid(unsafe_code)]

const fn build_slice4_tables() -> [[u32; 256]; 4] {
    let mut tables = [[0u32; 256]; 4];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            if (c & 1) != 0 {
                c = (c >> 1) ^ 0xEDB8_8320;
            } else {
                c >>= 1;
            }
            k += 1;
        }
        tables[0][i] = c;
        i += 1;
    }
    let mut t = 1usize;
    while t < 4 {
        let mut j = 0usize;
        while j < 256 {
            let prev = tables[t - 1][j];
            tables[t][j] = (prev >> 8) ^ tables[0][(prev & 0xFF) as usize];
            j += 1;
        }
        t += 1;
    }
    tables
}

const CRC32_SLICE4: [[u32; 256]; 4] = build_slice4_tables();

/// Computes or performs `crc32_ieee_fast` in `crc32_fast`.
#[inline]
pub fn crc32_ieee_fast(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    let (chunks, rem) = data.as_chunks::<4>();
    for chunk in chunks {
        let word = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) ^ crc;
        crc = CRC32_SLICE4[3][(word & 0xFF) as usize]
            ^ CRC32_SLICE4[2][((word >> 8) & 0xFF) as usize]
            ^ CRC32_SLICE4[1][((word >> 16) & 0xFF) as usize]
            ^ CRC32_SLICE4[0][((word >> 24) & 0xFF) as usize];
    }
    for &b in rem {
        crc = (crc >> 8) ^ CRC32_SLICE4[0][((crc ^ (b as u32)) & 0xFF) as usize];
    }
    !crc
}

/// Computes or performs `fnv1a_64` in `crc32_fast`.
#[inline]
pub fn fnv1a_64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}
