#![forbid(unsafe_code)]

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeflateError {
    UnexpectedEof,
    InvalidBlockType(u8),
    StoredLenComplementMismatch,
    OversubscribedHuffmanTree,
    InvalidHuffmanSymbol,
    InvalidBackReference { dist: usize, out_len: usize },
    OutputLimitExceeded,
}

impl std::fmt::Display for DeflateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeflateError::UnexpectedEof => write!(f, "unexpected EOF in deflate stream"),
            DeflateError::InvalidBlockType(t) => write!(f, "invalid deflate block type {}", t),
            DeflateError::StoredLenComplementMismatch => {
                write!(f, "deflate stored block length complement mismatch")
            }
            DeflateError::OversubscribedHuffmanTree => {
                write!(f, "oversubscribed deflate Huffman tree")
            }
            DeflateError::InvalidHuffmanSymbol => write!(f, "invalid deflate Huffman symbol"),
            DeflateError::InvalidBackReference { dist, out_len } => {
                write!(
                    f,
                    "invalid deflate back-reference distance {} (output len {})",
                    dist, out_len
                )
            }
            DeflateError::OutputLimitExceeded => {
                write!(f, "deflate decompressed output limit exceeded")
            }
        }
    }
}

impl std::error::Error for DeflateError {}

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
    fn read_bits(&mut self, n: u32) -> Result<u32, DeflateError> {
        if n == 0 {
            return Ok(0);
        }
        if self.bits < n {
            self.refill();
            if self.bits < n {
                return Err(DeflateError::UnexpectedEof);
            }
        }
        let mask = (1u64 << n) - 1;
        let val = (self.buf & mask) as u32;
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

    fn read_exact_bytes(&mut self, count: usize, dst: &mut Vec<u8>) -> Result<(), DeflateError> {
        self.align_byte();
        let buffered_bytes = (self.bits / 8) as usize;
        let take_buf = count.min(buffered_bytes);
        for _ in 0..take_buf {
            dst.push((self.buf & 0xFF) as u8);
            self.buf >>= 8;
            self.bits -= 8;
        }
        let rem = count - take_buf;
        if self.pos + rem > self.src.len() {
            return Err(DeflateError::UnexpectedEof);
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
fn reverse_low_bits(mut code: u32, len: u32) -> u32 {
    code = ((code & 0x5555) << 1) | ((code >> 1) & 0x5555);
    code = ((code & 0x3333) << 2) | ((code >> 2) & 0x3333);
    code = ((code & 0x0F0F) << 4) | ((code >> 4) & 0x0F0F);
    code = ((code & 0x00FF) << 8) | ((code >> 8) & 0x00FF);
    code >> (16 - len)
}

impl CanonicalHuffman {
    fn build(lengths: &[u8]) -> Result<Self, DeflateError> {
        let mut counts = [0u16; 16];
        let mut max_len = 0u32;
        for &l in lengths {
            if l > 15 {
                return Err(DeflateError::OversubscribedHuffmanTree);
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
                return Err(DeflateError::OversubscribedHuffmanTree);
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
                let rev = reverse_low_bits(c, len as u32) as usize;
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
    fn decode(&self, br: &mut BitReader64<'_>) -> Result<u16, DeflateError> {
        if self.max_len == 0 {
            return Err(DeflateError::InvalidHuffmanSymbol);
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
        Err(DeflateError::InvalidHuffmanSymbol)
    }
}

fn build_fixed_trees() -> Result<(CanonicalHuffman, CanonicalHuffman), DeflateError> {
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

fn build_dynamic_trees(
    br: &mut BitReader64<'_>,
) -> Result<(CanonicalHuffman, CanonicalHuffman), DeflateError> {
    let hlit = (br.read_bits(5)? as usize) + 257;
    let hdist = (br.read_bits(5)? as usize) + 1;
    let hclen = (br.read_bits(4)? as usize) + 4;
    if hlit > 286 || hdist > 32 {
        return Err(DeflateError::InvalidHuffmanSymbol);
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
                    return Err(DeflateError::InvalidHuffmanSymbol);
                }
                let prev = lens[i - 1];
                let rep = (br.read_bits(2)? as usize) + 3;
                if i + rep > total {
                    return Err(DeflateError::OversubscribedHuffmanTree);
                }
                for slot in &mut lens[i..i + rep] {
                    *slot = prev;
                }
                i += rep;
            }
            17 => {
                let rep = (br.read_bits(3)? as usize) + 3;
                if i + rep > total {
                    return Err(DeflateError::OversubscribedHuffmanTree);
                }
                i += rep;
            }
            18 => {
                let rep = (br.read_bits(7)? as usize) + 11;
                if i + rep > total {
                    return Err(DeflateError::OversubscribedHuffmanTree);
                }
                i += rep;
            }
            _ => return Err(DeflateError::InvalidHuffmanSymbol),
        }
    }

    let lit_tree = CanonicalHuffman::build(&lens[..hlit])?;
    let dist_tree = CanonicalHuffman::build(&lens[hlit..])?;
    Ok((lit_tree, dist_tree))
}

fn copy_lz77_match(out: &mut Vec<u8>, dist: usize, length: usize) -> Result<(), DeflateError> {
    if dist == 0 || dist > out.len() {
        return Err(DeflateError::InvalidBackReference {
            dist,
            out_len: out.len(),
        });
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

pub fn inflate_raw_deflate(
    compressed: &[u8],
    expected_hint: usize,
    max_output: usize,
) -> Result<Vec<u8>, DeflateError> {
    let mut br = BitReader64::new(compressed);
    let mut out = Vec::with_capacity(expected_hint.min(max_output).min(4 * 1024 * 1024));

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)? as u8;

        match btype {
            0 => {
                br.align_byte();
                let len = br.read_bits(16)? as u16;
                let nlen = br.read_bits(16)? as u16;
                if len ^ nlen != 0xFFFF {
                    return Err(DeflateError::StoredLenComplementMismatch);
                }
                let count = len as usize;
                if out.len().saturating_add(count) > max_output {
                    return Err(DeflateError::OutputLimitExceeded);
                }
                br.read_exact_bytes(count, &mut out)?;
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    build_fixed_trees()?
                } else {
                    build_dynamic_trees(&mut br)?
                };
                loop {
                    let sym = lit_tree.decode(&mut br)?;
                    if sym < 256 {
                        if out.len() >= max_output {
                            return Err(DeflateError::OutputLimitExceeded);
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let l_idx = (sym as usize) - 257;
                        if l_idx >= LEN_BASE.len() {
                            return Err(DeflateError::InvalidHuffmanSymbol);
                        }
                        let extra_l = br.read_bits(LEN_EXTRA[l_idx] as u32)? as usize;
                        let length = (LEN_BASE[l_idx] as usize) + extra_l;

                        let d_sym = dist_tree.decode(&mut br)? as usize;
                        if d_sym >= DIST_BASE.len() {
                            return Err(DeflateError::InvalidHuffmanSymbol);
                        }
                        let extra_d = br.read_bits(DIST_EXTRA[d_sym] as u32)? as usize;
                        let dist = (DIST_BASE[d_sym] as usize) + extra_d;

                        if out.len().saturating_add(length) > max_output {
                            return Err(DeflateError::OutputLimitExceeded);
                        }
                        copy_lz77_match(&mut out, dist, length)?;
                    }
                }
            }
            other => return Err(DeflateError::InvalidBlockType(other)),
        }

        if bfinal == 1 {
            break;
        }
    }

    Ok(out)
}

struct BitWriter64 {
    out: Vec<u8>,
    buf: u64,
    bits: u32,
}

impl BitWriter64 {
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
        self.buf |= (val as u64) << self.bits;
        self.bits += n;
        while self.bits >= 8 {
            self.out.push((self.buf & 0xFF) as u8);
            self.buf >>= 8;
            self.bits -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push((self.buf & 0xFF) as u8);
        }
        self.out
    }
}

#[inline]
fn fixed_lit_code(sym: u16) -> (u32, u32) {
    let (code, len) = match sym {
        0..=143 => (0x30 + (sym as u32), 8),
        144..=255 => (0x190 + ((sym - 144) as u32), 9),
        256..=279 => ((sym - 256) as u32, 7),
        _ => (0xC0 + ((sym - 280) as u32), 8),
    };
    (reverse_low_bits(code, len), len)
}

#[inline]
fn encode_length_symbol(length: usize) -> (u16, u32, u32) {
    for idx in (0..LEN_BASE.len()).rev() {
        let base = LEN_BASE[idx] as usize;
        if length >= base {
            return (
                257 + (idx as u16),
                (length - base) as u32,
                LEN_EXTRA[idx] as u32,
            );
        }
    }
    (257, 0, 0)
}

#[inline]
fn encode_dist_symbol(dist: usize) -> (u32, u32, u32) {
    for idx in (0..DIST_BASE.len()).rev() {
        let base = DIST_BASE[idx] as usize;
        if dist >= base {
            return (
                reverse_low_bits(idx as u32, 5),
                (dist - base) as u32,
                DIST_EXTRA[idx] as u32,
            );
        }
    }
    (0, 0, 0)
}

fn deflate_stored_blocks(input: &[u8]) -> Vec<u8> {
    if input.is_empty() {
        return vec![0x01, 0x00, 0x00, 0xFF, 0xFF];
    }
    let chunks = input.len().div_ceil(65_535);
    let mut out = Vec::with_capacity(input.len().saturating_add(chunks * 5));
    let mut pos = 0usize;
    while pos < input.len() {
        let chunk_len = (input.len() - pos).min(65_535);
        let is_final = pos + chunk_len == input.len();
        out.push(if is_final { 0x01 } else { 0x00 });
        let len16 = chunk_len as u16;
        let nlen16 = !len16;
        out.extend_from_slice(&len16.to_le_bytes());
        out.extend_from_slice(&nlen16.to_le_bytes());
        out.extend_from_slice(&input[pos..pos + chunk_len]);
        pos += chunk_len;
    }
    out
}

#[inline]
fn hash3(b0: u8, b1: u8, b2: u8) -> usize {
    let v = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
    ((v.wrapping_mul(0x1E35_A7BD)) >> 20) as usize
}

/// Compresses `input` into a deterministic RFC 1951 raw DEFLATE stream using bounded-chain LZ77
/// and fixed Huffman coding, falling back to stored blocks when incompressible.
#[doc(hidden)]
pub fn deflate_raw_compress(input: &[u8]) -> Vec<u8> {
    if input.len() < 12 {
        return deflate_stored_blocks(input);
    }

    const HASH_SIZE: usize = 4096;
    const WINDOW_SIZE: usize = 32_768;
    const WINDOW_MASK: usize = WINDOW_SIZE - 1;
    const MAX_CHAIN: usize = 16;
    const MAX_MATCH: usize = 258;
    const NONE_POS: u32 = u32::MAX;

    let mut head = vec![NONE_POS; HASH_SIZE];
    let mut prev = vec![NONE_POS; WINDOW_SIZE];
    let mut bw = BitWriter64::with_capacity(input.len() / 2 + 16);

    bw.write_bits(1, 1);
    bw.write_bits(1, 2);

    let len = input.len();
    let mut pos = 0usize;
    let max_fixed_bytes = input.len().saturating_add(input.len().div_ceil(65_535) * 5);

    while pos < len {
        if bw.out.len() > max_fixed_bytes {
            return deflate_stored_blocks(input);
        }

        let mut best_len = 0usize;
        let mut best_dist = 0usize;

        if pos + 3 <= len {
            let h = hash3(input[pos], input[pos + 1], input[pos + 2]);
            let mut cand = head[h];
            prev[pos & WINDOW_MASK] = cand;
            head[h] = pos as u32;

            let max_l = (len - pos).min(MAX_MATCH);
            let mut steps = 0usize;
            while cand != NONE_POS && steps < MAX_CHAIN {
                let cpos = cand as usize;
                let dist = pos - cpos;
                if dist == 0 || dist > WINDOW_SIZE {
                    break;
                }
                if best_len < max_l
                    && input[cpos + best_len] == input[pos + best_len]
                    && input[cpos] == input[pos]
                    && input[cpos + 1] == input[pos + 1]
                    && input[cpos + 2] == input[pos + 2]
                {
                    let mut m = 3usize;
                    while m < max_l && input[cpos + m] == input[pos + m] {
                        m += 1;
                    }
                    if m > best_len {
                        best_len = m;
                        best_dist = dist;
                        if best_len == max_l {
                            break;
                        }
                    }
                }
                let next = prev[cpos & WINDOW_MASK];
                if next >= cand {
                    break;
                }
                cand = next;
                steps += 1;
            }
        }

        if best_len >= 3 {
            let (lsym, lextra, lbits) = encode_length_symbol(best_len);
            let (lc, lclen) = fixed_lit_code(lsym);
            bw.write_bits(lc, lclen);
            bw.write_bits(lextra, lbits);

            let (dc, dextra, dbits) = encode_dist_symbol(best_dist);
            bw.write_bits(dc, 5);
            bw.write_bits(dextra, dbits);

            let end_match = pos + best_len;
            let mut insert_p = pos + 1;
            while insert_p < end_match && insert_p + 3 <= len {
                let h = hash3(input[insert_p], input[insert_p + 1], input[insert_p + 2]);
                prev[insert_p & WINDOW_MASK] = head[h];
                head[h] = insert_p as u32;
                insert_p += 1;
            }
            pos = end_match;
        } else {
            let (lc, lclen) = fixed_lit_code(input[pos] as u16);
            bw.write_bits(lc, lclen);
            pos += 1;
        }
    }

    let (eob_code, eob_len) = fixed_lit_code(256);
    bw.write_bits(eob_code, eob_len);
    let compressed = bw.finish();

    if compressed.len() < max_fixed_bytes {
        compressed
    } else {
        deflate_stored_blocks(input)
    }
}
