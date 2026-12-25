#![forbid(unsafe_code)]

const SHA256_INIT: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

const SHA256_K: [u32; 64] = [
    0x428A_2F98,
    0x7137_4491,
    0xB5C0_FBCF,
    0xE9B5_DBA5,
    0x3956_C25B,
    0x59F1_11F1,
    0x923F_82A4,
    0xAB1C_5ED5,
    0xD807_AA98,
    0x1283_5B01,
    0x2431_85BE,
    0x550C_7DC3,
    0x72BE_5D74,
    0x80DE_B1FE,
    0x9BDC_06A7,
    0xC19B_F174,
    0xE49B_69C1,
    0xEFBE_4786,
    0x0FC1_9DC6,
    0x240C_A1CC,
    0x2DE9_2C6F,
    0x4A74_84AA,
    0x5CB0_A9DC,
    0x76F9_88DA,
    0x983E_5152,
    0xA831_C66D,
    0xB003_27C8,
    0xBF59_7FC7,
    0xC6E0_0BF3,
    0xD5A7_9147,
    0x06CA_6351,
    0x1429_2967,
    0x27B7_0A85,
    0x2E1B_2138,
    0x4D2C_6DFC,
    0x5338_0D13,
    0x650A_7354,
    0x766A_0ABB,
    0x81C2_C92E,
    0x9272_2C85,
    0xA2BF_E8A1,
    0xA81A_664B,
    0xC24B_8B70,
    0xC76C_51A3,
    0xD192_E819,
    0xD699_0624,
    0xF40E_3585,
    0x106A_A070,
    0x19A4_C116,
    0x1E37_6C08,
    0x2748_774C,
    0x34B0_BCB5,
    0x391C_0CB3,
    0x4ED8_AA4A,
    0x5B9C_CA4F,
    0x682E_6FF3,
    0x748F_82EE,
    0x78A5_636F,
    0x84C8_7814,
    0x8CC7_0208,
    0x90BE_FFFA,
    0xA450_6CEB,
    0xBEF9_A3F7,
    0xC671_78F2,
];

/// Computes or performs `ct_eq_bytes` in `sha256`.
#[inline(always)]
pub fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    let mut i = 0usize;
    while i < a.len() {
        diff |= a[i] ^ b[i];
        i += 1;
    }
    diff == 0
}

/// Computes or performs `compress_sha256_words` in `sha256`.
#[inline(always)]
pub fn compress_sha256_words(state: &mut [u32; 8], w_in: &[u32; 16]) {
    let mut w = [0u32; 64];
    w[..16].copy_from_slice(w_in);
    let mut i = 16usize;
    while i < 64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
        i += 1;
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];
    let mut f = state[5];
    let mut g = state[6];
    let mut h = state[7];

    let mut r = 0usize;
    while r < 64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(SHA256_K[r])
            .wrapping_add(w[r]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
        r += 1;
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

#[inline(always)]
fn block_to_words(block: &[u8; 64]) -> [u32; 16] {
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
fn state_to_digest(state: &[u32; 8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut i = 0usize;
    while i < 8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&state[i].to_be_bytes());
        i += 1;
    }
    out
}

/// Represents `Sha256` (sha 256) in `sha256`.
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// Creates a new `Sha256` instance.
    pub const fn new() -> Self {
        Self {
            state: SHA256_INIT,
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    /// Constructs `Sha256` via `from_midstate`.
    pub const fn from_midstate(state: [u32; 8], prehashed_bytes: u64) -> Self {
        Self {
            state,
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: prehashed_bytes,
        }
    }

    /// Executes `update` on `Sha256`.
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
            let words = block_to_words(&self.buf);
            compress_sha256_words(&mut self.state, &words);
            self.buf_len = 0;
            data = &data[need..];
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            let words = block_to_words(&blk);
            compress_sha256_words(&mut self.state, &words);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    /// Executes `finalize_words` on `Sha256`.
    pub fn finalize_words(mut self) -> [u32; 8] {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            let mut i = self.buf_len;
            while i < 64 {
                self.buf[i] = 0;
                i += 1;
            }
            let words = block_to_words(&self.buf);
            compress_sha256_words(&mut self.state, &words);
            self.buf_len = 0;
        }
        let mut i = self.buf_len;
        while i < 56 {
            self.buf[i] = 0;
            i += 1;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let words = block_to_words(&self.buf);
        compress_sha256_words(&mut self.state, &words);
        self.state
    }

    /// Executes `finalize` on `Sha256`.
    pub fn finalize(self) -> [u8; 32] {
        let st = self.finalize_words();
        state_to_digest(&st)
    }
}

/// Computes or performs `sha256_digest` in `sha256`.
pub fn sha256_digest(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize()
}

/// Represents `Sha256MidstateHmac` (sha 256 midstate hmac) in `sha256`.
#[derive(Clone, Copy)]
pub struct Sha256MidstateHmac {
    inner_midstate: [u32; 8],
    outer_midstate: [u32; 8],
}

impl Sha256MidstateHmac {
    /// Creates a new `Sha256MidstateHmac` instance.
    pub fn new(key: &[u8]) -> Self {
        let mut key_block = [0u8; 64];
        if key.len() > 64 {
            let kd = sha256_digest(key);
            key_block[..32].copy_from_slice(&kd);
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

        let mut inner_midstate = SHA256_INIT;
        let iw = block_to_words(&ipad);
        compress_sha256_words(&mut inner_midstate, &iw);

        let mut outer_midstate = SHA256_INIT;
        let ow = block_to_words(&opad);
        compress_sha256_words(&mut outer_midstate, &ow);

        Self {
            inner_midstate,
            outer_midstate,
        }
    }

    /// Executes `mac_bytes` on `Sha256MidstateHmac`.
    #[inline]
    pub fn mac_bytes(&self, message: &[u8]) -> [u8; 32] {
        let words = self.mac_bytes_to_words(message);
        state_to_digest(&words)
    }

    /// Executes `mac_bytes_to_words` on `Sha256MidstateHmac`.
    #[inline]
    pub fn mac_bytes_to_words(&self, message: &[u8]) -> [u32; 8] {
        let mut inner = Sha256::from_midstate(self.inner_midstate, 64);
        inner.update(message);
        let dw = inner.finalize_words();
        self.finish_outer_from_words(&dw)
    }

    /// Executes `mac_32byte_words` on `Sha256MidstateHmac`.
    #[inline(always)]
    pub fn mac_32byte_words(&self, msg_words: &[u32; 8]) -> [u32; 8] {
        let mut block = [0u32; 16];
        block[..8].copy_from_slice(msg_words);
        block[8] = 0x8000_0000;
        block[15] = (64 + 32) * 8;
        let mut inner_st = self.inner_midstate;
        compress_sha256_words(&mut inner_st, &block);
        self.finish_outer_from_words(&inner_st)
    }

    #[inline(always)]
    fn finish_outer_from_words(&self, inner_digest: &[u32; 8]) -> [u32; 8] {
        let mut block = [0u32; 16];
        block[..8].copy_from_slice(inner_digest);
        block[8] = 0x8000_0000;
        block[15] = (64 + 32) * 8;
        let mut outer_st = self.outer_midstate;
        compress_sha256_words(&mut outer_st, &block);
        outer_st
    }
}

/// Computes or performs `hmac_sha256` in `sha256`.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    Sha256MidstateHmac::new(key).mac_bytes(message)
}

/// Computes or performs `pbkdf2_hmac_sha256_midstate` in `sha256`.
pub fn pbkdf2_hmac_sha256_midstate(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    let rounds = iterations.max(1);
    let prf = Sha256MidstateHmac::new(password);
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
            u = prf.mac_32byte_words(&u);
            let mut k = 0usize;
            while k < 8 {
                acc[k] ^= u[k];
                k += 1;
            }
            iter += 1;
        }
        let digest = state_to_digest(&acc);
        let take = (out.len() - written).min(32);
        out[written..written + take].copy_from_slice(&digest[..take]);
        written += take;
        block_idx = block_idx.wrapping_add(1);
    }
}
