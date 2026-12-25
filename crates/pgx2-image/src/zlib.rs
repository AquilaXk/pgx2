#![forbid(unsafe_code)]

use crate::header::ImageError;

const ADLER_MOD: u32 = 65_521;
const ADLER_NMAX: usize = 5_552;

/// Computes or performs `adler32_fast` in `zlib`.
pub fn adler32_fast(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    let mut rem = data;

    while !rem.is_empty() {
        let chunk_len = rem.len().min(ADLER_NMAX);
        let (chunk, rest) = rem.split_at(chunk_len);
        rem = rest;

        let (chunks16, rem16) = chunk.as_chunks::<16>();
        for c in chunks16 {
            for &byte in c {
                a += byte as u32;
                b += a;
            }
        }
        for &byte in rem16 {
            a += byte as u32;
            b += a;
        }
        a %= ADLER_MOD;
        b %= ADLER_MOD;
    }

    (b << 16) | a
}

const fn build_crc32_slice4_tables() -> [[u32; 256]; 4] {
    let mut tables = [[0u32; 256]; 4];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        tables[0][i] = crc;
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

const CRC32_TABLES: [[u32; 256]; 4] = build_crc32_slice4_tables();

/// Computes or performs `crc32_png` in `zlib`.
pub fn crc32_png(data: &[u8]) -> u32 {
    crc32_png_update(0xFFFF_FFFF, data) ^ 0xFFFF_FFFF
}

/// Computes or performs `crc32_png_pair` in `zlib`.
pub fn crc32_png_pair(tag: &[u8; 4], payload: &[u8]) -> u32 {
    let c = crc32_png_update(0xFFFF_FFFF, tag);
    crc32_png_update(c, payload) ^ 0xFFFF_FFFF
}

#[inline]
fn crc32_png_update(mut crc: u32, data: &[u8]) -> u32 {
    let (chunks, rem) = data.as_chunks::<4>();
    for c in chunks {
        let word = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ crc;
        crc = CRC32_TABLES[3][(word & 0xFF) as usize]
            ^ CRC32_TABLES[2][((word >> 8) & 0xFF) as usize]
            ^ CRC32_TABLES[1][((word >> 16) & 0xFF) as usize]
            ^ CRC32_TABLES[0][((word >> 24) & 0xFF) as usize];
    }
    for &b in rem {
        crc = (crc >> 8) ^ CRC32_TABLES[0][((crc ^ (b as u32)) & 0xFF) as usize];
    }
    crc
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct BitReader64<'a> {
    src: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u32,
}

impl<'a> BitReader64<'a> {
    #[inline]
    fn new(src: &'a [u8]) -> Self {
        let mut r = Self {
            src,
            pos: 0,
            buf: 0,
            bits: 0,
        };
        r.refill();
        r
    }

    #[inline]
    fn refill(&mut self) {
        while self.bits <= 56 && self.pos < self.src.len() {
            self.buf |= (self.src[self.pos] as u64) << self.bits;
            self.pos += 1;
            self.bits += 8;
        }
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, ImageError> {
        if n == 0 {
            return Ok(0);
        }
        if self.bits < n {
            self.refill();
            if self.bits < n {
                return Err(ImageError::UnexpectedEof("DEFLATE bitstream"));
            }
        }
        let val = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.bits -= n;
        Ok(val)
    }

    #[inline]
    fn align_byte(&mut self) {
        let drop_bits = self.bits & 7;
        self.buf >>= drop_bits;
        self.bits -= drop_bits;
    }

    #[inline]
    fn consumed_bytes(&self) -> usize {
        self.pos.saturating_sub((self.bits / 8) as usize)
    }

    fn read_exact_bytes(&mut self, count: usize, dst: &mut Vec<u8>) -> Result<(), ImageError> {
        self.align_byte();
        let buffered = (self.bits / 8) as usize;
        let take_buf = count.min(buffered);
        for _ in 0..take_buf {
            dst.push((self.buf & 0xFF) as u8);
            self.buf >>= 8;
            self.bits -= 8;
        }
        let rem = count - take_buf;
        if self.pos + rem > self.src.len() {
            return Err(ImageError::UnexpectedEof("DEFLATE stored block"));
        }
        dst.extend_from_slice(&self.src[self.pos..self.pos + rem]);
        self.pos += rem;
        self.refill();
        Ok(())
    }
}

const FAST_BITS: u32 = 9;
const FAST_MASK: usize = (1 << FAST_BITS) - 1;

struct CanonicalHuffman {
    fast: [u32; 1 << FAST_BITS],
    counts: [u16; 16],
    first_code: [u32; 16],
    first_idx: [u16; 16],
    symbols: Vec<u16>,
    max_len: u32,
}

#[inline]
const fn reverse_low_bits_16(mut code: u32, len: u32) -> u32 {
    code = ((code & 0x5555) << 1) | ((code >> 1) & 0x5555);
    code = ((code & 0x3333) << 2) | ((code >> 2) & 0x3333);
    code = ((code & 0x0F0F) << 4) | ((code >> 4) & 0x0F0F);
    code = ((code & 0x00FF) << 8) | ((code >> 8) & 0x00FF);
    code >> (16 - len)
}

impl CanonicalHuffman {
    fn build(lengths: &[u8]) -> Result<Self, ImageError> {
        let mut counts = [0u16; 16];
        let mut max_len = 0u32;
        for &l in lengths {
            if l > 15 {
                return Err(ImageError::EntropyDecodeFault("Huffman length > 15"));
            }
            if l > 0 {
                counts[l as usize] += 1;
                if (l as u32) > max_len {
                    max_len = l as u32;
                }
            }
        }
        if max_len == 0 {
            return Ok(Self {
                fast: [0; 1 << FAST_BITS],
                counts,
                first_code: [0; 16],
                first_idx: [0; 16],
                symbols: Vec::new(),
                max_len: 0,
            });
        }

        let mut first_code = [0u32; 16];
        let mut first_idx = [0u16; 16];
        let mut code = 0u32;
        let mut idx_acc = 0u16;
        for bits in 1..=15 {
            code = (code + (counts[bits - 1] as u32)) << 1;
            if code + (counts[bits] as u32) > (1u32 << bits) {
                return Err(ImageError::EntropyDecodeFault(
                    "oversubscribed Huffman tree",
                ));
            }
            first_code[bits] = code;
            first_idx[bits] = idx_acc;
            idx_acc += counts[bits];
        }

        let mut offsets = first_idx;
        let mut symbols = vec![0u16; idx_acc as usize];
        let mut fast = [0u32; 1 << FAST_BITS];
        let mut next_code = first_code;

        for (sym, &l) in lengths.iter().enumerate() {
            let len = l as usize;
            if len == 0 {
                continue;
            }
            let pos = offsets[len] as usize;
            offsets[len] += 1;
            symbols[pos] = sym as u16;

            let c = next_code[len];
            next_code[len] += 1;
            if (len as u32) <= FAST_BITS {
                let rev = reverse_low_bits_16(c, len as u32) as usize;
                let packed = ((sym as u32) << 8) | (len as u32);
                let step = 1usize << len;
                let mut slot = rev;
                while slot < (1 << FAST_BITS) {
                    fast[slot] = packed;
                    slot += step;
                }
            }
        }

        Ok(Self {
            fast,
            counts,
            first_code,
            first_idx,
            symbols,
            max_len,
        })
    }

    #[inline]
    fn decode(&self, br: &mut BitReader64<'_>) -> Result<u16, ImageError> {
        if self.max_len == 0 {
            return Err(ImageError::EntropyDecodeFault("empty Huffman tree"));
        }
        if br.bits < 15 {
            br.refill();
        }
        let entry = self.fast[(br.buf as usize) & FAST_MASK];
        let len = entry & 0xFF;
        if len != 0 && br.bits >= len {
            br.buf >>= len;
            br.bits -= len;
            return Ok((entry >> 8) as u16);
        }

        let mut code = 0u32;
        for bits in 1..=self.max_len {
            let bit = br.read_bits(1)?;
            code = (code << 1) | bit;
            let cnt = self.counts[bits as usize] as u32;
            let first = self.first_code[bits as usize];
            if code >= first && code < first + cnt {
                let idx = (self.first_idx[bits as usize] as u32 + (code - first)) as usize;
                return Ok(self.symbols[idx]);
            }
        }
        Err(ImageError::EntropyDecodeFault("invalid Huffman codeword"))
    }
}

fn build_fixed_huffman() -> Result<(CanonicalHuffman, CanonicalHuffman), ImageError> {
    let mut lit = [0u8; 288];
    for l in &mut lit[0..=143] {
        *l = 8;
    }
    for l in &mut lit[144..=255] {
        *l = 9;
    }
    for l in &mut lit[256..=279] {
        *l = 7;
    }
    for l in &mut lit[280..=287] {
        *l = 8;
    }
    let dist = [5u8; 32];
    Ok((
        CanonicalHuffman::build(&lit)?,
        CanonicalHuffman::build(&dist)?,
    ))
}

fn build_dynamic_huffman(
    br: &mut BitReader64<'_>,
) -> Result<(CanonicalHuffman, CanonicalHuffman), ImageError> {
    let hlit = (br.read_bits(5)? as usize) + 257;
    let hdist = (br.read_bits(5)? as usize) + 1;
    let hclen = (br.read_bits(4)? as usize) + 4;
    if hlit > 286 || hdist > 32 {
        return Err(ImageError::EntropyDecodeFault("HLIT/HDIST out of range"));
    }

    let mut cl_lens = [0u8; 19];
    for i in 0..hclen {
        cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
    }
    let cl_tree = CanonicalHuffman::build(&cl_lens)?;

    let total = hlit + hdist;
    let mut lens = vec![0u8; total];
    let mut i = 0usize;
    while i < total {
        let sym = cl_tree.decode(br)?;
        match sym {
            0..=15 => {
                lens[i] = sym as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return Err(ImageError::EntropyDecodeFault("code 16 at index 0"));
                }
                let prev = lens[i - 1];
                let rep = (br.read_bits(2)? as usize) + 3;
                if i + rep > total {
                    return Err(ImageError::EntropyDecodeFault("code 16 overflow"));
                }
                for slot in &mut lens[i..i + rep] {
                    *slot = prev;
                }
                i += rep;
            }
            17 => {
                let rep = (br.read_bits(3)? as usize) + 3;
                if i + rep > total {
                    return Err(ImageError::EntropyDecodeFault("code 17 overflow"));
                }
                i += rep;
            }
            18 => {
                let rep = (br.read_bits(7)? as usize) + 11;
                if i + rep > total {
                    return Err(ImageError::EntropyDecodeFault("code 18 overflow"));
                }
                i += rep;
            }
            _ => return Err(ImageError::EntropyDecodeFault("unknown code-length symbol")),
        }
    }

    Ok((
        CanonicalHuffman::build(&lens[..hlit])?,
        CanonicalHuffman::build(&lens[hlit..])?,
    ))
}

#[inline]
fn copy_lz77_window(out: &mut Vec<u8>, dist: usize, length: usize) -> Result<(), ImageError> {
    if dist == 0 || dist > out.len() {
        return Err(ImageError::EntropyDecodeFault(
            "DEFLATE back-reference before start of buffer",
        ));
    }
    let start = out.len() - dist;
    if dist == 1 {
        let b = out[start];
        out.resize(out.len() + length, b);
        return Ok(());
    }
    if dist >= length {
        out.extend_from_within(start..start + length);
        return Ok(());
    }
    for step in 0..length {
        let b = out[start + step];
        out.push(b);
    }
    Ok(())
}

/// Computes or performs `inflate_deflate_with_consumed` in `zlib`.
pub fn inflate_deflate_with_consumed(
    compressed: &[u8],
    expected_hint: usize,
    max_output: usize,
) -> Result<(Vec<u8>, usize), ImageError> {
    let mut br = BitReader64::new(compressed);
    let mut out = Vec::with_capacity(expected_hint.min(max_output).min(8 * 1024 * 1024));

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)? as u8;

        match btype {
            0 => {
                br.align_byte();
                let len = br.read_bits(16)? as u16;
                let nlen = br.read_bits(16)? as u16;
                if len ^ nlen != 0xFFFF {
                    return Err(ImageError::EntropyDecodeFault(
                        "DEFLATE stored NLEN complement mismatch",
                    ));
                }
                let count = len as usize;
                if out.len().saturating_add(count) > max_output {
                    return Err(ImageError::EntropyDecodeFault(
                        "DEFLATE output exceeded limit",
                    ));
                }
                br.read_exact_bytes(count, &mut out)?;
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    build_fixed_huffman()?
                } else {
                    build_dynamic_huffman(&mut br)?
                };
                loop {
                    let sym = lit_tree.decode(&mut br)?;
                    if sym < 256 {
                        if out.len() >= max_output {
                            return Err(ImageError::EntropyDecodeFault(
                                "DEFLATE output exceeded limit",
                            ));
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let l_idx = (sym as usize) - 257;
                        if l_idx >= LEN_BASE.len() {
                            return Err(ImageError::EntropyDecodeFault("invalid length code"));
                        }
                        let extra_l = br.read_bits(LEN_EXTRA[l_idx] as u32)? as usize;
                        let length = (LEN_BASE[l_idx] as usize) + extra_l;

                        let d_sym = dist_tree.decode(&mut br)? as usize;
                        if d_sym >= DIST_BASE.len() {
                            return Err(ImageError::EntropyDecodeFault("invalid distance code"));
                        }
                        let extra_d = br.read_bits(DIST_EXTRA[d_sym] as u32)? as usize;
                        let dist = (DIST_BASE[d_sym] as usize) + extra_d;

                        if out.len().saturating_add(length) > max_output {
                            return Err(ImageError::EntropyDecodeFault(
                                "DEFLATE output exceeded limit",
                            ));
                        }
                        copy_lz77_window(&mut out, dist, length)?;
                    }
                }
            }
            _ => return Err(ImageError::EntropyDecodeFault("invalid DEFLATE BTYPE=3")),
        }

        if bfinal == 1 {
            break;
        }
    }

    br.align_byte();
    Ok((out, br.consumed_bytes()))
}

/// Computes or performs `inflate_deflate` in `zlib`.
pub fn inflate_deflate(
    compressed: &[u8],
    expected_hint: usize,
    max_output: usize,
) -> Result<Vec<u8>, ImageError> {
    Ok(inflate_deflate_with_consumed(compressed, expected_hint, max_output)?.0)
}

/// Computes or performs `zlib_decompress` in `zlib`.
pub fn zlib_decompress(
    zlib_stream: &[u8],
    expected_hint: usize,
    max_output: usize,
) -> Result<Vec<u8>, ImageError> {
    if zlib_stream.len() < 6 {
        return Err(ImageError::UnexpectedEof("zlib header"));
    }
    let cmf = zlib_stream[0];
    let flg = zlib_stream[1];
    if (cmf & 0x0F) != 8 || (cmf >> 4) > 7 {
        return Err(ImageError::CorruptHeader("zlib invalid CM/CINFO"));
    }
    if !(((cmf as u16) << 8) | (flg as u16)).is_multiple_of(31) {
        return Err(ImageError::CorruptHeader("zlib FCHECK parity failed"));
    }
    if (flg & 0x20) != 0 {
        return Err(ImageError::UnsupportedFeature("zlib preset FDICT"));
    }

    let deflate_slice = &zlib_stream[2..];
    let (plain, consumed) =
        inflate_deflate_with_consumed(deflate_slice, expected_hint, max_output)?;
    if consumed + 4 > deflate_slice.len() {
        return Err(ImageError::UnexpectedEof("zlib Adler-32 trailer"));
    }
    let expected_adler = u32::from_be_bytes([
        deflate_slice[consumed],
        deflate_slice[consumed + 1],
        deflate_slice[consumed + 2],
        deflate_slice[consumed + 3],
    ]);
    let actual_adler = adler32_fast(&plain);
    if actual_adler != expected_adler {
        return Err(ImageError::ChecksumMismatch {
            context: "zlib Adler-32",
            expected: expected_adler,
            actual: actual_adler,
        });
    }
    Ok(plain)
}

struct BitWriterLsb {
    out: Vec<u8>,
    buf: u64,
    bits: u32,
}

impl BitWriterLsb {
    fn with_capacity(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            buf: 0,
            bits: 0,
        }
    }

    #[inline]
    fn write_bits(&mut self, val: u32, n: u32) {
        if n == 0 {
            return;
        }
        self.buf |= ((val as u64) & ((1u64 << n) - 1)) << self.bits;
        self.bits += n;
        while self.bits >= 8 {
            self.out.push((self.buf & 0xFF) as u8);
            self.buf >>= 8;
            self.bits -= 8;
        }
    }

    #[inline]
    fn write_huffman_msb(&mut self, code: u32, len: u32) {
        let rev = reverse_low_bits_16(code, len);
        self.write_bits(rev, len);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push((self.buf & 0xFF) as u8);
        }
        self.out
    }
}

#[inline]
fn encode_fixed_lit_len(bw: &mut BitWriterLsb, sym: u16) {
    match sym {
        0..=143 => bw.write_huffman_msb(0x30 + (sym as u32), 8),
        144..=255 => bw.write_huffman_msb(0x190 + ((sym - 144) as u32), 9),
        256..=279 => bw.write_huffman_msb((sym - 256) as u32, 7),
        _ => bw.write_huffman_msb(0xC0 + ((sym - 280) as u32), 8),
    }
}

#[inline]
fn find_len_code(length: usize) -> (u16, u32, u8) {
    let mut idx = 0usize;
    for (i, &base) in LEN_BASE.iter().enumerate() {
        if (base as usize) <= length {
            idx = i;
        } else {
            break;
        }
    }
    if length == 258 {
        return (285, 0, 0);
    }
    let extra_val = (length - (LEN_BASE[idx] as usize)) as u32;
    ((257 + idx) as u16, extra_val, LEN_EXTRA[idx])
}

#[inline]
fn find_dist_code(dist: usize) -> (u32, u32, u8) {
    let mut idx = 0usize;
    for (i, &base) in DIST_BASE.iter().enumerate() {
        if (base as usize) <= dist {
            idx = i;
        } else {
            break;
        }
    }
    let extra_val = (dist - (DIST_BASE[idx] as usize)) as u32;
    (idx as u32, extra_val, DIST_EXTRA[idx])
}

#[inline]
fn hash4_lz(bytes: &[u8], pos: usize) -> usize {
    let v = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
    ((v.wrapping_mul(0x1E35_A7BD)) >> 19) as usize
}

/// Computes or performs `deflate_compress` in `zlib`.
pub fn deflate_compress(plain: &[u8]) -> Vec<u8> {
    let mut bw = BitWriterLsb::with_capacity(plain.len() / 2 + 64);
    bw.write_bits(1, 1);
    bw.write_bits(1, 2);

    if plain.len() < 8 {
        for &b in plain {
            encode_fixed_lit_len(&mut bw, b as u16);
        }
        encode_fixed_lit_len(&mut bw, 256);
        return bw.finish();
    }

    const HASH_SLOTS: usize = 1 << 13;
    let mut head = vec![usize::MAX; HASH_SLOTS];
    let mut prev = vec![usize::MAX; plain.len().min(65_536)];
    let win_mask = prev.len() - 1;

    let mut pos = 0usize;
    while pos < plain.len() {
        if pos + 4 <= plain.len() {
            let h = hash4_lz(plain, pos);
            let mut cand = head[h];
            prev[pos & win_mask] = cand;
            head[h] = pos;

            let mut best_len = 0usize;
            let mut best_dist = 0usize;
            let max_len = (plain.len() - pos).min(258);
            let mut chain = 0usize;

            while cand != usize::MAX && chain < 24 {
                let dist = pos - cand;
                if dist == 0 || dist > 32_768 {
                    break;
                }
                if plain[cand + best_len] == plain[pos + best_len]
                    && plain[cand..cand + 3] == plain[pos..pos + 3]
                {
                    let mut mlen = 3usize;
                    while mlen + 8 <= max_len {
                        let a = u64::from_le_bytes([
                            plain[cand + mlen],
                            plain[cand + mlen + 1],
                            plain[cand + mlen + 2],
                            plain[cand + mlen + 3],
                            plain[cand + mlen + 4],
                            plain[cand + mlen + 5],
                            plain[cand + mlen + 6],
                            plain[cand + mlen + 7],
                        ]);
                        let b = u64::from_le_bytes([
                            plain[pos + mlen],
                            plain[pos + mlen + 1],
                            plain[pos + mlen + 2],
                            plain[pos + mlen + 3],
                            plain[pos + mlen + 4],
                            plain[pos + mlen + 5],
                            plain[pos + mlen + 6],
                            plain[pos + mlen + 7],
                        ]);
                        let diff = a ^ b;
                        if diff == 0 {
                            mlen += 8;
                        } else {
                            mlen += (diff.trailing_zeros() / 8) as usize;
                            break;
                        }
                    }
                    while mlen < max_len && plain[cand + mlen] == plain[pos + mlen] {
                        mlen += 1;
                    }
                    if mlen >= 4 && mlen > best_len {
                        best_len = mlen;
                        best_dist = dist;
                        if best_len == max_len {
                            break;
                        }
                    }
                }
                let next_cand = prev[cand & win_mask];
                if next_cand >= cand {
                    break;
                }
                cand = next_cand;
                chain += 1;
            }

            if best_len >= 4 {
                let (lsym, lextra, lbits) = find_len_code(best_len);
                encode_fixed_lit_len(&mut bw, lsym);
                bw.write_bits(lextra, lbits as u32);

                let (dsym, dextra, dbits) = find_dist_code(best_dist);
                bw.write_huffman_msb(dsym, 5);
                bw.write_bits(dextra, dbits as u32);

                let advance_end = (pos + best_len).min(plain.len().saturating_sub(4));
                for step_pos in (pos + 1)..advance_end {
                    let sh = hash4_lz(plain, step_pos);
                    prev[step_pos & win_mask] = head[sh];
                    head[sh] = step_pos;
                }
                pos += best_len;
                continue;
            }
        }

        encode_fixed_lit_len(&mut bw, plain[pos] as u16);
        pos += 1;
    }

    encode_fixed_lit_len(&mut bw, 256);
    bw.finish()
}

/// Computes or performs `zlib_compress` in `zlib`.
pub fn zlib_compress(plain: &[u8]) -> Vec<u8> {
    let deflate = deflate_compress(plain);
    let adler = adler32_fast(plain);
    let mut out = Vec::with_capacity(deflate.len() + 6);
    out.push(0x78);
    out.push(0x9C);
    out.extend_from_slice(&deflate);
    out.extend_from_slice(&adler.to_be_bytes());
    out
}
