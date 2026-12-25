#![forbid(unsafe_code)]

const SHA1_INIT: [u32; 5] = [
    0x6745_2301,
    0xEFCD_AB89,
    0x98BA_DCFE,
    0x1032_5476,
    0xC3D2_E1F0,
];

/// Computes or performs `compress_sha1_words` in `sha1`.
#[inline(always)]
pub fn compress_sha1_words(state: &mut [u32; 5], w_in: &[u32; 16]) {
    let mut w = [0u32; 80];
    w[..16].copy_from_slice(w_in);
    let mut t = 16usize;
    while t < 80 {
        w[t] = (w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16]).rotate_left(1);
        t += 1;
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];

    let mut i = 0usize;
    while i < 20 {
        let f = d ^ (b & (c ^ d));
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(0x5A82_7999)
            .wrapping_add(w[i]);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
        i += 1;
    }
    while i < 40 {
        let f = b ^ c ^ d;
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(0x6ED9_EBA1)
            .wrapping_add(w[i]);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
        i += 1;
    }
    while i < 60 {
        let f = (b & c) | (d & (b | c));
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(0x8F1B_BCDC)
            .wrapping_add(w[i]);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
        i += 1;
    }
    while i < 80 {
        let f = b ^ c ^ d;
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(0xCA62_C1D6)
            .wrapping_add(w[i]);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
        i += 1;
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}

#[inline(always)]
fn block_bytes_to_words(block: &[u8; 64]) -> [u32; 16] {
    let mut w = [0u32; 16];
    let mut i = 0usize;
    while i < 16 {
        let o = i * 4;
        w[i] = u32::from_be_bytes([block[o], block[o + 1], block[o + 2], block[o + 3]]);
        i += 1;
    }
    w
}

#[inline(always)]
fn state_to_digest(state: &[u32; 5]) -> [u8; 20] {
    let mut out = [0u8; 20];
    let mut i = 0usize;
    while i < 5 {
        out[i * 4..i * 4 + 4].copy_from_slice(&state[i].to_be_bytes());
        i += 1;
    }
    out
}

/// Represents `Sha1` (sha 1) in `sha1`.
#[derive(Clone)]
pub struct Sha1 {
    state: [u32; 5],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha1 {
    /// Creates a new `Sha1` instance.
    pub const fn new() -> Self {
        Self {
            state: SHA1_INIT,
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    /// Constructs `Sha1` via `from_midstate`.
    pub const fn from_midstate(state: [u32; 5], prehashed_bytes: u64) -> Self {
        Self {
            state,
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: prehashed_bytes,
        }
    }

    /// Executes `update` on `Sha1`.
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            if data.len() < need {
                self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
                self.buf_len += data.len();
                return;
            }
            self.buf[self.buf_len..64].copy_from_slice(&data[..need]);
            let words = block_bytes_to_words(&self.buf);
            compress_sha1_words(&mut self.state, &words);
            self.buf_len = 0;
            data = &data[need..];
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            let words = block_bytes_to_words(&blk);
            compress_sha1_words(&mut self.state, &words);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    /// Executes `finalize_words` on `Sha1`.
    pub fn finalize_words(mut self) -> [u32; 5] {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            let mut i = self.buf_len;
            while i < 64 {
                self.buf[i] = 0;
                i += 1;
            }
            let words = block_bytes_to_words(&self.buf);
            compress_sha1_words(&mut self.state, &words);
            self.buf_len = 0;
        }
        let mut i = self.buf_len;
        while i < 56 {
            self.buf[i] = 0;
            i += 1;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let words = block_bytes_to_words(&self.buf);
        compress_sha1_words(&mut self.state, &words);
        self.state
    }

    /// Executes `finalize` on `Sha1`.
    pub fn finalize(self) -> [u8; 20] {
        let st = self.finalize_words();
        state_to_digest(&st)
    }
}

/// Computes or performs `sha1_digest` in `sha1`.
pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(data);
    h.finalize()
}

/// Computes or performs `hmac_sha1_naive` in `sha1`.
pub fn hmac_sha1_naive(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let kd = sha1_digest(key);
        key_block[..20].copy_from_slice(&kd);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5Cu8; 64];
    let mut i = 0usize;
    while i < 64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
        i += 1;
    }

    let mut inner = Sha1::new();
    inner.update(&ipad);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha1::new();
    outer.update(&opad);
    outer.update(&inner_digest);
    outer.finalize()
}

/// Represents `Sha1MidstateHmac` (sha 1 midstate hmac) in `sha1`.
#[derive(Clone, Copy)]
pub struct Sha1MidstateHmac {
    inner_midstate: [u32; 5],
    outer_midstate: [u32; 5],
}

impl Sha1MidstateHmac {
    /// Creates a new `Sha1MidstateHmac` instance.
    pub fn new(key: &[u8]) -> Self {
        let mut key_block = [0u8; 64];
        if key.len() > 64 {
            let kd = sha1_digest(key);
            key_block[..20].copy_from_slice(&kd);
        } else {
            key_block[..key.len()].copy_from_slice(key);
        }

        let mut ipad = [0u8; 64];
        let mut opad = [0u8; 64];
        let mut i = 0usize;
        while i < 64 {
            ipad[i] = key_block[i] ^ 0x36;
            opad[i] = key_block[i] ^ 0x5C;
            i += 1;
        }

        let mut inner_midstate = SHA1_INIT;
        let iwords = block_bytes_to_words(&ipad);
        compress_sha1_words(&mut inner_midstate, &iwords);

        let mut outer_midstate = SHA1_INIT;
        let owords = block_bytes_to_words(&opad);
        compress_sha1_words(&mut outer_midstate, &owords);

        Self {
            inner_midstate,
            outer_midstate,
        }
    }

    /// Executes `mac_bytes` on `Sha1MidstateHmac`.
    #[inline]
    pub fn mac_bytes(&self, message: &[u8]) -> [u8; 20] {
        let inner_words = self.mac_bytes_to_words(message);
        state_to_digest(&inner_words)
    }

    /// Executes `mac_bytes_to_words` on `Sha1MidstateHmac`.
    #[inline]
    pub fn mac_bytes_to_words(&self, message: &[u8]) -> [u32; 5] {
        let mut inner = Sha1::from_midstate(self.inner_midstate, 64);
        inner.update(message);
        let digest_words = inner.finalize_words();
        self.finish_outer_from_words(&digest_words)
    }

    /// Executes `mac_20byte_words` on `Sha1MidstateHmac`.
    #[inline(always)]
    pub fn mac_20byte_words(&self, msg_words: &[u32; 5]) -> [u32; 5] {
        let mut block = [0u32; 16];
        block[0] = msg_words[0];
        block[1] = msg_words[1];
        block[2] = msg_words[2];
        block[3] = msg_words[3];
        block[4] = msg_words[4];
        block[5] = 0x8000_0000;
        block[15] = (64 + 20) * 8;

        let mut inner_st = self.inner_midstate;
        compress_sha1_words(&mut inner_st, &block);
        self.finish_outer_from_words(&inner_st)
    }

    #[inline(always)]
    fn finish_outer_from_words(&self, inner_digest: &[u32; 5]) -> [u32; 5] {
        let mut block = [0u32; 16];
        block[0] = inner_digest[0];
        block[1] = inner_digest[1];
        block[2] = inner_digest[2];
        block[3] = inner_digest[3];
        block[4] = inner_digest[4];
        block[5] = 0x8000_0000;
        block[15] = (64 + 20) * 8;

        let mut outer_st = self.outer_midstate;
        compress_sha1_words(&mut outer_st, &block);
        outer_st
    }
}

/// Computes or performs `pbkdf2_hmac_sha1_naive` in `sha1`.
pub fn pbkdf2_hmac_sha1_naive(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    let rounds = iterations.max(1);
    let mut salt_counter = Vec::with_capacity(salt.len() + 4);
    let mut block_idx = 1u32;
    let mut written = 0usize;

    while written < out.len() {
        salt_counter.clear();
        salt_counter.extend_from_slice(salt);
        salt_counter.extend_from_slice(&block_idx.to_be_bytes());

        let mut u = hmac_sha1_naive(password, &salt_counter);
        let mut t = u;
        let mut iter = 1u32;
        while iter < rounds {
            u = hmac_sha1_naive(password, &u);
            let mut k = 0usize;
            while k < 20 {
                t[k] ^= u[k];
                k += 1;
            }
            iter += 1;
        }
        let take = (out.len() - written).min(20);
        out[written..written + take].copy_from_slice(&t[..take]);
        written += take;
        block_idx = block_idx.wrapping_add(1);
    }
}

/// Computes or performs `pbkdf2_hmac_sha1_midstate` in `sha1`.
pub fn pbkdf2_hmac_sha1_midstate(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    let rounds = iterations.max(1);
    let prf = Sha1MidstateHmac::new(password);
    let mut salt_counter = Vec::with_capacity(salt.len() + 4);
    let mut block_idx = 1u32;
    let mut written = 0usize;

    while written < out.len() {
        salt_counter.clear();
        salt_counter.extend_from_slice(salt);
        salt_counter.extend_from_slice(&block_idx.to_be_bytes());

        let mut u = prf.mac_bytes_to_words(&salt_counter);
        let mut acc = u;
        let mut iter = 1u32;
        while iter < rounds {
            u = prf.mac_20byte_words(&u);
            acc[0] ^= u[0];
            acc[1] ^= u[1];
            acc[2] ^= u[2];
            acc[3] ^= u[3];
            acc[4] ^= u[4];
            iter += 1;
        }
        let block_bytes = state_to_digest(&acc);
        let take = (out.len() - written).min(20);
        out[written..written + take].copy_from_slice(&block_bytes[..take]);
        written += take;
        block_idx = block_idx.wrapping_add(1);
    }
}
