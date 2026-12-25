#![forbid(unsafe_code)]

use crate::sha256::ct_eq_bytes;

const fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    let mut i = 0;
    while i < 8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1B;
        }
        b >>= 1;
        i += 1;
    }
    p
}

const fn gf_inv(a: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    let mut res = 1u8;
    let mut base = a;
    let mut exp = 254u8;
    while exp > 0 {
        if (exp & 1) != 0 {
            res = gf_mul(res, base);
        }
        base = gf_mul(base, base);
        exp >>= 1;
    }
    res
}

struct AesTables {
    sbox: [u8; 256],
    inv_sbox: [u8; 256],
    te0: [u32; 256],
    te1: [u32; 256],
    te2: [u32; 256],
    te3: [u32; 256],
    td0: [u32; 256],
    td1: [u32; 256],
    td2: [u32; 256],
    td3: [u32; 256],
    rcon: [u32; 11],
}

const fn build_aes_tables() -> AesTables {
    let mut sbox = [0u8; 256];
    let mut inv_sbox = [0u8; 256];
    let mut te0 = [0u32; 256];
    let mut te1 = [0u32; 256];
    let mut te2 = [0u32; 256];
    let mut te3 = [0u32; 256];
    let mut td0 = [0u32; 256];
    let mut td1 = [0u32; 256];
    let mut td2 = [0u32; 256];
    let mut td3 = [0u32; 256];

    let mut x = 0usize;
    while x < 256 {
        let inv = gf_inv(x as u8);
        let s = inv
            ^ inv.rotate_left(1)
            ^ inv.rotate_left(2)
            ^ inv.rotate_left(3)
            ^ inv.rotate_left(4)
            ^ 0x63;
        sbox[x] = s;
        inv_sbox[s as usize] = x as u8;
        x += 1;
    }

    let mut i = 0usize;
    while i < 256 {
        let s = sbox[i];
        let s2 = gf_mul(s, 2);
        let s3 = gf_mul(s, 3);
        let t = u32::from_be_bytes([s2, s, s, s3]);
        te0[i] = t;
        te1[i] = t.rotate_right(8);
        te2[i] = t.rotate_right(16);
        te3[i] = t.rotate_right(24);

        let is = inv_sbox[i];
        let i14 = gf_mul(is, 0x0E);
        let i9 = gf_mul(is, 0x09);
        let i13 = gf_mul(is, 0x0D);
        let i11 = gf_mul(is, 0x0B);
        let dt = u32::from_be_bytes([i14, i9, i13, i11]);
        td0[i] = dt;
        td1[i] = dt.rotate_right(8);
        td2[i] = dt.rotate_right(16);
        td3[i] = dt.rotate_right(24);
        i += 1;
    }

    let mut rcon = [0u32; 11];
    let mut rc = 1u8;
    let mut r = 1usize;
    while r <= 10 {
        rcon[r] = (rc as u32) << 24;
        rc = gf_mul(rc, 2);
        r += 1;
    }

    AesTables {
        sbox,
        inv_sbox,
        te0,
        te1,
        te2,
        te3,
        td0,
        td1,
        td2,
        td3,
        rcon,
    }
}

const AES: AesTables = build_aes_tables();

#[inline(always)]
fn sub_word(w: u32) -> u32 {
    let b = w.to_be_bytes();
    u32::from_be_bytes([
        AES.sbox[b[0] as usize],
        AES.sbox[b[1] as usize],
        AES.sbox[b[2] as usize],
        AES.sbox[b[3] as usize],
    ])
}

#[inline(always)]
fn inv_mix_column_word(w: u32) -> u32 {
    let b = w.to_be_bytes();
    AES.td0[AES.sbox[b[0] as usize] as usize]
        ^ AES.td1[AES.sbox[b[1] as usize] as usize]
        ^ AES.td2[AES.sbox[b[2] as usize] as usize]
        ^ AES.td3[AES.sbox[b[3] as usize] as usize]
}

#[inline(always)]
fn encrypt_rounds<const ROUNDS: usize>(rk: &[u32], block: &[u8; 16]) -> [u8; 16] {
    let mut s0 = u32::from_be_bytes([block[0], block[1], block[2], block[3]]) ^ rk[0];
    let mut s1 = u32::from_be_bytes([block[4], block[5], block[6], block[7]]) ^ rk[1];
    let mut s2 = u32::from_be_bytes([block[8], block[9], block[10], block[11]]) ^ rk[2];
    let mut s3 = u32::from_be_bytes([block[12], block[13], block[14], block[15]]) ^ rk[3];

    let mut r = 1usize;
    while r < ROUNDS {
        let k = r * 4;
        let t0 = AES.te0[((s0 >> 24) & 0xFF) as usize]
            ^ AES.te1[((s1 >> 16) & 0xFF) as usize]
            ^ AES.te2[((s2 >> 8) & 0xFF) as usize]
            ^ AES.te3[(s3 & 0xFF) as usize]
            ^ rk[k];
        let t1 = AES.te0[((s1 >> 24) & 0xFF) as usize]
            ^ AES.te1[((s2 >> 16) & 0xFF) as usize]
            ^ AES.te2[((s3 >> 8) & 0xFF) as usize]
            ^ AES.te3[(s0 & 0xFF) as usize]
            ^ rk[k + 1];
        let t2 = AES.te0[((s2 >> 24) & 0xFF) as usize]
            ^ AES.te1[((s3 >> 16) & 0xFF) as usize]
            ^ AES.te2[((s0 >> 8) & 0xFF) as usize]
            ^ AES.te3[(s1 & 0xFF) as usize]
            ^ rk[k + 2];
        let t3 = AES.te0[((s3 >> 24) & 0xFF) as usize]
            ^ AES.te1[((s0 >> 16) & 0xFF) as usize]
            ^ AES.te2[((s1 >> 8) & 0xFF) as usize]
            ^ AES.te3[(s2 & 0xFF) as usize]
            ^ rk[k + 3];
        s0 = t0;
        s1 = t1;
        s2 = t2;
        s3 = t3;
        r += 1;
    }

    let k = ROUNDS * 4;
    let f0 = u32::from_be_bytes([
        AES.sbox[((s0 >> 24) & 0xFF) as usize],
        AES.sbox[((s1 >> 16) & 0xFF) as usize],
        AES.sbox[((s2 >> 8) & 0xFF) as usize],
        AES.sbox[(s3 & 0xFF) as usize],
    ]) ^ rk[k];
    let f1 = u32::from_be_bytes([
        AES.sbox[((s1 >> 24) & 0xFF) as usize],
        AES.sbox[((s2 >> 16) & 0xFF) as usize],
        AES.sbox[((s3 >> 8) & 0xFF) as usize],
        AES.sbox[(s0 & 0xFF) as usize],
    ]) ^ rk[k + 1];
    let f2 = u32::from_be_bytes([
        AES.sbox[((s2 >> 24) & 0xFF) as usize],
        AES.sbox[((s3 >> 16) & 0xFF) as usize],
        AES.sbox[((s0 >> 8) & 0xFF) as usize],
        AES.sbox[(s1 & 0xFF) as usize],
    ]) ^ rk[k + 2];
    let f3 = u32::from_be_bytes([
        AES.sbox[((s3 >> 24) & 0xFF) as usize],
        AES.sbox[((s0 >> 16) & 0xFF) as usize],
        AES.sbox[((s1 >> 8) & 0xFF) as usize],
        AES.sbox[(s2 & 0xFF) as usize],
    ]) ^ rk[k + 3];

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&f0.to_be_bytes());
    out[4..8].copy_from_slice(&f1.to_be_bytes());
    out[8..12].copy_from_slice(&f2.to_be_bytes());
    out[12..16].copy_from_slice(&f3.to_be_bytes());
    out
}

#[inline(always)]
fn decrypt_rounds<const ROUNDS: usize>(dk: &[u32], block: &[u8; 16]) -> [u8; 16] {
    let mut s0 = u32::from_be_bytes([block[0], block[1], block[2], block[3]]) ^ dk[0];
    let mut s1 = u32::from_be_bytes([block[4], block[5], block[6], block[7]]) ^ dk[1];
    let mut s2 = u32::from_be_bytes([block[8], block[9], block[10], block[11]]) ^ dk[2];
    let mut s3 = u32::from_be_bytes([block[12], block[13], block[14], block[15]]) ^ dk[3];

    let mut r = 1usize;
    while r < ROUNDS {
        let k = r * 4;
        let t0 = AES.td0[((s0 >> 24) & 0xFF) as usize]
            ^ AES.td1[((s3 >> 16) & 0xFF) as usize]
            ^ AES.td2[((s2 >> 8) & 0xFF) as usize]
            ^ AES.td3[(s1 & 0xFF) as usize]
            ^ dk[k];
        let t1 = AES.td0[((s1 >> 24) & 0xFF) as usize]
            ^ AES.td1[((s0 >> 16) & 0xFF) as usize]
            ^ AES.td2[((s3 >> 8) & 0xFF) as usize]
            ^ AES.td3[(s2 & 0xFF) as usize]
            ^ dk[k + 1];
        let t2 = AES.td0[((s2 >> 24) & 0xFF) as usize]
            ^ AES.td1[((s1 >> 16) & 0xFF) as usize]
            ^ AES.td2[((s0 >> 8) & 0xFF) as usize]
            ^ AES.td3[(s3 & 0xFF) as usize]
            ^ dk[k + 2];
        let t3 = AES.td0[((s3 >> 24) & 0xFF) as usize]
            ^ AES.td1[((s2 >> 16) & 0xFF) as usize]
            ^ AES.td2[((s1 >> 8) & 0xFF) as usize]
            ^ AES.td3[(s0 & 0xFF) as usize]
            ^ dk[k + 3];
        s0 = t0;
        s1 = t1;
        s2 = t2;
        s3 = t3;
        r += 1;
    }

    let k = ROUNDS * 4;
    let f0 = u32::from_be_bytes([
        AES.inv_sbox[((s0 >> 24) & 0xFF) as usize],
        AES.inv_sbox[((s3 >> 16) & 0xFF) as usize],
        AES.inv_sbox[((s2 >> 8) & 0xFF) as usize],
        AES.inv_sbox[(s1 & 0xFF) as usize],
    ]) ^ dk[k];
    let f1 = u32::from_be_bytes([
        AES.inv_sbox[((s1 >> 24) & 0xFF) as usize],
        AES.inv_sbox[((s0 >> 16) & 0xFF) as usize],
        AES.inv_sbox[((s3 >> 8) & 0xFF) as usize],
        AES.inv_sbox[(s2 & 0xFF) as usize],
    ]) ^ dk[k + 1];
    let f2 = u32::from_be_bytes([
        AES.inv_sbox[((s2 >> 24) & 0xFF) as usize],
        AES.inv_sbox[((s1 >> 16) & 0xFF) as usize],
        AES.inv_sbox[((s0 >> 8) & 0xFF) as usize],
        AES.inv_sbox[(s3 & 0xFF) as usize],
    ]) ^ dk[k + 2];
    let f3 = u32::from_be_bytes([
        AES.inv_sbox[((s3 >> 24) & 0xFF) as usize],
        AES.inv_sbox[((s2 >> 16) & 0xFF) as usize],
        AES.inv_sbox[((s1 >> 8) & 0xFF) as usize],
        AES.inv_sbox[(s0 & 0xFF) as usize],
    ]) ^ dk[k + 3];

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&f0.to_be_bytes());
    out[4..8].copy_from_slice(&f1.to_be_bytes());
    out[8..12].copy_from_slice(&f2.to_be_bytes());
    out[12..16].copy_from_slice(&f3.to_be_bytes());
    out
}

/// Represents `Aes128` (aes 128) in `aes`.
#[derive(Clone, Copy)]
pub struct Aes128 {
    enc_rk: [u32; 44],
    dec_rk: [u32; 44],
}

impl Aes128 {
    /// Creates a new `Aes128` instance.
    pub fn new(key: &[u8; 16]) -> Self {
        let mut enc_rk = [0u32; 44];
        let mut i = 0usize;
        while i < 4 {
            let o = i * 4;
            enc_rk[i] = u32::from_be_bytes([key[o], key[o + 1], key[o + 2], key[o + 3]]);
            i += 1;
        }
        while i < 44 {
            let mut temp = enc_rk[i - 1];
            if i.is_multiple_of(4) {
                temp = sub_word(temp.rotate_left(8)) ^ AES.rcon[i / 4];
            }
            enc_rk[i] = enc_rk[i - 4] ^ temp;
            i += 1;
        }

        let mut dec_rk = [0u32; 44];
        let mut r = 0usize;
        while r <= 10 {
            let src = (10 - r) * 4;
            let dst = r * 4;
            if r == 0 || r == 10 {
                dec_rk[dst..dst + 4].copy_from_slice(&enc_rk[src..src + 4]);
            } else {
                dec_rk[dst] = inv_mix_column_word(enc_rk[src]);
                dec_rk[dst + 1] = inv_mix_column_word(enc_rk[src + 1]);
                dec_rk[dst + 2] = inv_mix_column_word(enc_rk[src + 2]);
                dec_rk[dst + 3] = inv_mix_column_word(enc_rk[src + 3]);
            }
            r += 1;
        }

        Self { enc_rk, dec_rk }
    }

    /// Executes `encrypt_block` on `Aes128`.
    #[inline]
    pub fn encrypt_block(&self, block: &[u8; 16]) -> [u8; 16] {
        encrypt_rounds::<10>(&self.enc_rk, block)
    }

    /// Executes `decrypt_block` on `Aes128`.
    #[inline]
    pub fn decrypt_block(&self, block: &[u8; 16]) -> [u8; 16] {
        decrypt_rounds::<10>(&self.dec_rk, block)
    }
}

/// Represents `Aes256` (aes 256) in `aes`.
#[derive(Clone, Copy)]
pub struct Aes256 {
    enc_rk: [u32; 60],
    dec_rk: [u32; 60],
}

impl Aes256 {
    /// Creates a new `Aes256` instance.
    pub fn new(key: &[u8; 32]) -> Self {
        let mut enc_rk = [0u32; 60];
        let mut i = 0usize;
        while i < 8 {
            let o = i * 4;
            enc_rk[i] = u32::from_be_bytes([key[o], key[o + 1], key[o + 2], key[o + 3]]);
            i += 1;
        }
        while i < 60 {
            let mut temp = enc_rk[i - 1];
            if i.is_multiple_of(8) {
                temp = sub_word(temp.rotate_left(8)) ^ AES.rcon[i / 8];
            } else if i % 8 == 4 {
                temp = sub_word(temp);
            }
            enc_rk[i] = enc_rk[i - 8] ^ temp;
            i += 1;
        }

        let mut dec_rk = [0u32; 60];
        let mut r = 0usize;
        while r <= 14 {
            let src = (14 - r) * 4;
            let dst = r * 4;
            if r == 0 || r == 14 {
                dec_rk[dst..dst + 4].copy_from_slice(&enc_rk[src..src + 4]);
            } else {
                dec_rk[dst] = inv_mix_column_word(enc_rk[src]);
                dec_rk[dst + 1] = inv_mix_column_word(enc_rk[src + 1]);
                dec_rk[dst + 2] = inv_mix_column_word(enc_rk[src + 2]);
                dec_rk[dst + 3] = inv_mix_column_word(enc_rk[src + 3]);
            }
            r += 1;
        }

        Self { enc_rk, dec_rk }
    }

    /// Executes `encrypt_block` on `Aes256`.
    #[inline]
    pub fn encrypt_block(&self, block: &[u8; 16]) -> [u8; 16] {
        encrypt_rounds::<14>(&self.enc_rk, block)
    }

    /// Executes `decrypt_block` on `Aes256`.
    #[inline]
    pub fn decrypt_block(&self, block: &[u8; 16]) -> [u8; 16] {
        decrypt_rounds::<14>(&self.dec_rk, block)
    }
}

/// Computes or performs `pkcs7_pad_16` in `aes`.
pub fn pkcs7_pad_16(data: &[u8]) -> Vec<u8> {
    let pad_len = 16 - (data.len() % 16);
    let mut out = Vec::with_capacity(data.len() + pad_len);
    out.extend_from_slice(data);
    out.resize(data.len() + pad_len, pad_len as u8);
    out
}

/// Computes or performs `pkcs7_unpad_16_in_place` in `aes`.
pub fn pkcs7_unpad_16_in_place(buf: &mut Vec<u8>) -> Result<(), &'static str> {
    if buf.is_empty() || !buf.len().is_multiple_of(16) {
        return Err("invalid CBC block alignment");
    }
    let pad = buf.last().copied().unwrap_or(0) as usize;
    if pad == 0 || pad > 16 || pad > buf.len() {
        return Err("invalid PKCS#7 padding length");
    }
    let start = buf.len() - pad;
    let mut diff = 0u8;
    let mut i = start;
    while i < buf.len() {
        diff |= buf[i] ^ (pad as u8);
        i += 1;
    }
    if diff != 0 {
        return Err("corrupt PKCS#7 padding bytes");
    }
    buf.truncate(start);
    Ok(())
}

/// Computes or performs `aes128_cbc_encrypt_raw` in `aes`.
pub fn aes128_cbc_encrypt_raw(
    key: &[u8; 16],
    iv: &[u8; 16],
    plaintext_blocks: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if !plaintext_blocks.len().is_multiple_of(16) {
        return Err("plaintext length is not a multiple of 16 bytes");
    }
    let cipher = Aes128::new(key);
    let mut out = Vec::with_capacity(plaintext_blocks.len());
    let mut prev = *iv;
    for chunk in plaintext_blocks.as_chunks::<16>().0 {
        let mut blk = [0u8; 16];
        let mut i = 0usize;
        while i < 16 {
            blk[i] = chunk[i] ^ prev[i];
            i += 1;
        }
        prev = cipher.encrypt_block(&blk);
        out.extend_from_slice(&prev);
    }
    Ok(out)
}

/// Computes or performs `aes128_cbc_decrypt_raw` in `aes`.
pub fn aes128_cbc_decrypt_raw(
    key: &[u8; 16],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if !ciphertext.len().is_multiple_of(16) {
        return Err("ciphertext length is not a multiple of 16 bytes");
    }
    let cipher = Aes128::new(key);
    let mut out = Vec::with_capacity(ciphertext.len());
    let mut prev = *iv;
    for chunk in ciphertext.as_chunks::<16>().0 {
        let mut cblk = [0u8; 16];
        cblk.copy_from_slice(chunk);
        let mut dec = cipher.decrypt_block(&cblk);
        let mut i = 0usize;
        while i < 16 {
            dec[i] ^= prev[i];
            i += 1;
        }
        prev = cblk;
        out.extend_from_slice(&dec);
    }
    Ok(out)
}

/// Computes or performs `aes128_cbc_encrypt_pkcs7` in `aes`.
pub fn aes128_cbc_encrypt_pkcs7(key: &[u8; 16], iv: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    let padded = pkcs7_pad_16(plaintext);
    let cipher = Aes128::new(key);
    let mut out = Vec::with_capacity(padded.len());
    let mut prev = *iv;
    for chunk in padded.as_chunks::<16>().0 {
        let mut blk = [0u8; 16];
        let mut i = 0usize;
        while i < 16 {
            blk[i] = chunk[i] ^ prev[i];
            i += 1;
        }
        prev = cipher.encrypt_block(&blk);
        out.extend_from_slice(&prev);
    }
    out
}

/// Computes or performs `aes128_cbc_decrypt_pkcs7` in `aes`.
pub fn aes128_cbc_decrypt_pkcs7(
    key: &[u8; 16],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if ciphertext.is_empty() {
        return Err("empty CBC ciphertext");
    }
    let mut plain = aes128_cbc_decrypt_raw(key, iv, ciphertext)?;
    pkcs7_unpad_16_in_place(&mut plain)?;
    Ok(plain)
}

/// Computes or performs `aes256_cbc_encrypt_pkcs7` in `aes`.
pub fn aes256_cbc_encrypt_pkcs7(key: &[u8; 32], iv: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    let padded = pkcs7_pad_16(plaintext);
    let cipher = Aes256::new(key);
    let mut out = Vec::with_capacity(padded.len());
    let mut prev = *iv;
    for chunk in padded.as_chunks::<16>().0 {
        let mut blk = [0u8; 16];
        let mut i = 0usize;
        while i < 16 {
            blk[i] = chunk[i] ^ prev[i];
            i += 1;
        }
        prev = cipher.encrypt_block(&blk);
        out.extend_from_slice(&prev);
    }
    out
}

/// Computes or performs `aes256_cbc_decrypt_pkcs7` in `aes`.
pub fn aes256_cbc_decrypt_pkcs7(
    key: &[u8; 32],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return Err("invalid AES-256-CBC ciphertext length");
    }
    let cipher = Aes256::new(key);
    let mut out = Vec::with_capacity(ciphertext.len());
    let mut prev = *iv;
    for chunk in ciphertext.as_chunks::<16>().0 {
        let mut cblk = [0u8; 16];
        cblk.copy_from_slice(chunk);
        let mut dec = cipher.decrypt_block(&cblk);
        let mut i = 0usize;
        while i < 16 {
            dec[i] ^= prev[i];
            i += 1;
        }
        prev = cblk;
        out.extend_from_slice(&dec);
    }
    pkcs7_unpad_16_in_place(&mut out)?;
    Ok(out)
}

/// Constant `RFC3394_DEFAULT_IV` (RFC3394 DEFAULT IV).
pub const RFC3394_DEFAULT_IV: [u8; 8] = [0xA6; 8];

fn rfc3394_wrap_with<F>(key_data: &[u8], mut encrypt_blk: F) -> Result<Vec<u8>, &'static str>
where
    F: FnMut(&[u8; 16]) -> [u8; 16],
{
    if key_data.len() < 16 || !key_data.len().is_multiple_of(8) {
        return Err("RFC 3394 key data must be >= 16 bytes and a multiple of 8 bytes");
    }
    let n = key_data.len() / 8;
    let mut a = RFC3394_DEFAULT_IV;
    let mut r = vec![[0u8; 8]; n];
    for (idx, chunk) in key_data.as_chunks::<8>().0.iter().enumerate() {
        r[idx].copy_from_slice(chunk);
    }

    for j in 0..6usize {
        for (i, r_blk) in r.iter_mut().enumerate().take(n) {
            let mut in_blk = [0u8; 16];
            in_blk[..8].copy_from_slice(&a);
            in_blk[8..].copy_from_slice(r_blk);
            let b = encrypt_blk(&in_blk);
            let t = ((n * j) + (i + 1)) as u64;
            let t_bytes = t.to_be_bytes();
            for k in 0..8 {
                a[k] = b[k] ^ t_bytes[k];
            }
            r_blk.copy_from_slice(&b[8..16]);
        }
    }

    let mut out = Vec::with_capacity((n + 1) * 8);
    out.extend_from_slice(&a);
    for blk in &r {
        out.extend_from_slice(blk);
    }
    Ok(out)
}

fn rfc3394_unwrap_with<F>(wrapped: &[u8], mut decrypt_blk: F) -> Result<Vec<u8>, &'static str>
where
    F: FnMut(&[u8; 16]) -> [u8; 16],
{
    if wrapped.len() < 24 || !wrapped.len().is_multiple_of(8) {
        return Err("RFC 3394 wrapped key must be >= 24 bytes and a multiple of 8 bytes");
    }
    let n = (wrapped.len() / 8) - 1;
    let mut a = [0u8; 8];
    a.copy_from_slice(&wrapped[..8]);
    let mut r = vec![[0u8; 8]; n];
    for (idx, chunk) in wrapped[8..].as_chunks::<8>().0.iter().enumerate() {
        r[idx].copy_from_slice(chunk);
    }

    for j in (0..6usize).rev() {
        for i in (0..n).rev() {
            let t = ((n * j) + (i + 1)) as u64;
            let t_bytes = t.to_be_bytes();
            let mut in_blk = [0u8; 16];
            for k in 0..8 {
                in_blk[k] = a[k] ^ t_bytes[k];
            }
            in_blk[8..].copy_from_slice(&r[i]);
            let b = decrypt_blk(&in_blk);
            a.copy_from_slice(&b[..8]);
            r[i].copy_from_slice(&b[8..16]);
        }
    }

    if !ct_eq_bytes(&a, &RFC3394_DEFAULT_IV) {
        return Err("RFC 3394 key unwrap integrity check failed");
    }

    let mut out = Vec::with_capacity(n * 8);
    for blk in &r {
        out.extend_from_slice(blk);
    }
    Ok(out)
}

/// Computes or performs `aes128_key_wrap` in `aes`.
pub fn aes128_key_wrap(kek: &[u8; 16], key_data: &[u8]) -> Result<Vec<u8>, &'static str> {
    let cipher = Aes128::new(kek);
    rfc3394_wrap_with(key_data, |b| cipher.encrypt_block(b))
}

/// Computes or performs `aes128_key_unwrap` in `aes`.
pub fn aes128_key_unwrap(kek: &[u8; 16], wrapped: &[u8]) -> Result<Vec<u8>, &'static str> {
    let cipher = Aes128::new(kek);
    rfc3394_unwrap_with(wrapped, |b| cipher.decrypt_block(b))
}

/// Computes or performs `aes256_key_wrap` in `aes`.
pub fn aes256_key_wrap(kek: &[u8; 32], key_data: &[u8]) -> Result<Vec<u8>, &'static str> {
    let cipher = Aes256::new(kek);
    rfc3394_wrap_with(key_data, |b| cipher.encrypt_block(b))
}

/// Computes or performs `aes256_key_unwrap` in `aes`.
pub fn aes256_key_unwrap(kek: &[u8; 32], wrapped: &[u8]) -> Result<Vec<u8>, &'static str> {
    let cipher = Aes256::new(kek);
    rfc3394_unwrap_with(wrapped, |b| cipher.decrypt_block(b))
}
