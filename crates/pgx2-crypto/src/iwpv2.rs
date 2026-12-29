#![forbid(unsafe_code)]

use crate::aes::{
    aes128_cbc_decrypt_pkcs7, aes128_cbc_decrypt_raw, aes128_cbc_encrypt_pkcs7,
    aes128_cbc_encrypt_raw,
};
use crate::sha1::{pbkdf2_hmac_sha1_midstate, Sha1MidstateHmac};
use crate::sha256::{ct_eq_bytes, hmac_sha256, sha256_digest};
use crate::CryptoError;
use pgx2_contracts::SecurityBudget;

pub const IWPV2_VERIFIER_LEN: usize = 104;
pub const IWPV2_DEFAULT_ITERATIONS: u32 = 100_000;
pub const IWPV2_CHUNK_PLAINTEXT_LEN: usize = 65_536;
pub const IWPV2_FULL_64K_FRAME_NONCE_LEN: usize = 16 + (16 + IWPV2_CHUNK_PLAINTEXT_LEN + 16) + 20;
pub const IWPV2_FULL_64K_FRAME_RAW_LEN: usize = 16 + (IWPV2_CHUNK_PLAINTEXT_LEN + 16) + 20;
pub const LEGACY09_DEFAULT_ITERATIONS: u32 = 4_000;
pub const LEGACY09_FIXED_SALT: &[u8; 8] = b"someSalt";

static WASM_ENTROPY_SEED: [std::sync::atomic::AtomicU64; 4] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
static WASM_ENTROPY_CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static WASM_ENTROPY_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Injects host-supplied 32-byte CSPRNG entropy (e.g. from `crypto.getRandomValues` on `wasm32`).
///
/// Until a seed is injected, [`fill_os_csprng`] fails closed on `wasm32`.
pub fn set_host_entropy_seed(seed: [u8; 32]) {
    use std::sync::atomic::Ordering;
    for (slot, chunk) in seed.as_chunks::<8>().0.iter().enumerate() {
        let word = u64::from_le_bytes(*chunk);
        WASM_ENTROPY_SEED[slot].store(word, Ordering::Relaxed);
    }
    WASM_ENTROPY_CTR.fetch_add(1, Ordering::Relaxed);
    WASM_ENTROPY_SEEDED.store(true, Ordering::Release);
}

/// Source of cryptographically strong random bytes for `.iwpv2` salts, IVs and nonces.
///
/// Encryption never falls back to time- or hash-seeded generators: a source that cannot
/// deliver strong entropy returns [`CryptoError::EntropyUnavailable`] and the write fails.
/// Closures of type `FnMut(&mut [u8]) -> Result<(), CryptoError>` implement this trait, so a
/// host can pass its own platform generator directly.
pub trait EntropySource {
    /// Fills all of `out` with strong random bytes or fails.
    fn fill_bytes(&mut self, out: &mut [u8]) -> Result<(), CryptoError>;
}

impl<F> EntropySource for F
where
    F: FnMut(&mut [u8]) -> Result<(), CryptoError>,
{
    fn fill_bytes(&mut self, out: &mut [u8]) -> Result<(), CryptoError> {
        self(out)
    }
}

/// Operating-system entropy backed by [`fill_os_csprng`].
///
/// Available on Unix (`/dev/urandom`) and on `wasm32` after [`set_host_entropy_seed`]; every
/// other target fails closed and needs a host-supplied [`EntropySource`].
#[derive(Debug, Clone, Copy, Default)]
pub struct OsEntropy;

impl EntropySource for OsEntropy {
    fn fill_bytes(&mut self, out: &mut [u8]) -> Result<(), CryptoError> {
        fill_os_csprng(out)
    }
}

pub fn fill_os_csprng(out: &mut [u8]) -> Result<(), CryptoError> {
    if out.is_empty() {
        return Ok(());
    }
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        use std::io::Read;
        let mut f = std::fs::File::open("/dev/urandom")
            .map_err(|_| CryptoError::EntropyUnavailable("failed to open /dev/urandom"))?;
        f.read_exact(out)
            .map_err(|_| CryptoError::EntropyUnavailable("short read from /dev/urandom"))?;
        Ok(())
    }
    #[cfg(target_arch = "wasm32")]
    {
        use std::sync::atomic::Ordering;
        if !WASM_ENTROPY_SEEDED.load(Ordering::Acquire) {
            return Err(CryptoError::EntropyUnavailable(
                "host entropy seed not injected; call set_host_entropy_seed",
            ));
        }
        let mut seed_pool = [0u8; 48];
        for (i, atom) in WASM_ENTROPY_SEED.iter().enumerate() {
            seed_pool[i * 8..(i + 1) * 8]
                .copy_from_slice(&atom.load(Ordering::Relaxed).to_le_bytes());
        }
        let ctr = WASM_ENTROPY_CTR.fetch_add(1, Ordering::Relaxed);
        seed_pool[32..40].copy_from_slice(&ctr.to_le_bytes());
        seed_pool[40..48].copy_from_slice(&(out.as_ptr() as usize as u64).to_le_bytes());
        let master = sha256_digest(&seed_pool);
        for (block_idx, chunk) in out.chunks_mut(32).enumerate() {
            let idx_bytes = (block_idx as u64).to_le_bytes();
            let block = hmac_sha256(&master, &idx_bytes);
            chunk.copy_from_slice(&block[..chunk.len()]);
        }
        Ok(())
    }
    #[cfg(all(not(unix), not(target_arch = "wasm32")))]
    {
        Err(CryptoError::EntropyUnavailable(
            "no std-only OS entropy source on this target; supply an EntropySource",
        ))
    }
}

/// Key of the MAC that pgx2 1.0 wrote; kept so archives it produced still open.
#[inline]
fn derive_legacy_mac_subkey(aes_key: &[u8; 16]) -> [u8; 32] {
    hmac_sha256(aes_key, b"pgx2.iwpv2.hmac_sha1.subkey.v2")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Iwpv2Verifier {
    pub version: u16,
    pub format: u16,
    pub iterations: u32,
    pub salt: [u8; 16],
    pub salt_len: usize,
    pub iv: [u8; 16],
    pub encrypted_check: [u8; 64],
}

impl Iwpv2Verifier {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() != IWPV2_VERIFIER_LEN {
            return Err(CryptoError::MalformedVerifier(
                "expected 104-byte .iwpv2 verifier",
            ));
        }
        let version = u16::from_le_bytes([bytes[0], bytes[1]]);
        let format = u16::from_le_bytes([bytes[2], bytes[3]]);
        let iterations = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if (version != 2 && version != 1) || format != 1 {
            return Err(CryptoError::UnsupportedVerifierVersion { version, format });
        }
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&bytes[8..24]);
        let salt_len = if version == 1 { 8 } else { 16 };
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&bytes[24..40]);
        let mut encrypted_check = [0u8; 64];
        encrypted_check.copy_from_slice(&bytes[40..104]);

        Ok(Self {
            version,
            format,
            iterations,
            salt,
            salt_len,
            iv,
            encrypted_check,
        })
    }

    pub fn to_bytes(&self) -> [u8; IWPV2_VERIFIER_LEN] {
        let mut out = [0u8; IWPV2_VERIFIER_LEN];
        out[0..2].copy_from_slice(&self.version.to_le_bytes());
        out[2..4].copy_from_slice(&self.format.to_le_bytes());
        out[4..8].copy_from_slice(&self.iterations.to_le_bytes());
        out[8..24].copy_from_slice(&self.salt);
        out[24..40].copy_from_slice(&self.iv);
        out[40..104].copy_from_slice(&self.encrypted_check);
        out
    }

    pub fn derive_key(
        &self,
        password: &str,
        budget: &SecurityBudget,
    ) -> Result<[u8; 16], CryptoError> {
        budget.validate().map_err(CryptoError::Budget)?;
        if password.is_empty() {
            return Err(CryptoError::EmptyPassword);
        }
        budget
            .check_pbkdf2_iterations(self.iterations)
            .map_err(CryptoError::Budget)?;
        let active_salt = if self.version == 1 {
            &self.salt[..self.salt_len.clamp(8, 16)]
        } else {
            &self.salt[..16]
        };
        let mut key = [0u8; 16];
        pbkdf2_hmac_sha1_midstate(password.as_bytes(), active_salt, self.iterations, &mut key);
        Ok(key)
    }

    pub fn verify_password(
        &self,
        password: &str,
        budget: &SecurityBudget,
    ) -> Result<([u8; 16], [u8; 32]), CryptoError> {
        budget.validate().map_err(CryptoError::Budget)?;
        let key = self.derive_key(password, budget)?;
        let plain = aes128_cbc_decrypt_raw(&key, &self.iv, &self.encrypted_check)
            .map_err(CryptoError::Cipher)?;
        let expected_hash = sha256_digest(&plain[0..32]);
        if !ct_eq_bytes(&expected_hash, &plain[32..64]) {
            return Err(CryptoError::InvalidPassword);
        }
        let mut secret_token = [0u8; 32];
        secret_token.copy_from_slice(&plain[0..32]);
        Ok((key, secret_token))
    }

    pub fn create_os_random(
        password: &str,
        iterations: u32,
        budget: &SecurityBudget,
    ) -> Result<(Self, [u8; 16]), CryptoError> {
        Self::create_with_entropy(password, iterations, &mut OsEntropy, budget)
    }

    /// Creates a fresh verifier whose salt, IV and check token come from `entropy`.
    pub fn create_with_entropy(
        password: &str,
        iterations: u32,
        entropy: &mut dyn EntropySource,
        budget: &SecurityBudget,
    ) -> Result<(Self, [u8; 16]), CryptoError> {
        budget.validate().map_err(CryptoError::Budget)?;
        if password.is_empty() {
            return Err(CryptoError::EmptyPassword);
        }
        budget
            .check_pbkdf2_iterations(iterations)
            .map_err(CryptoError::Budget)?;

        let mut salt = [0u8; 16];
        let mut iv = [0u8; 16];
        let mut check_token = [0u8; 32];
        entropy.fill_bytes(&mut salt)?;
        entropy.fill_bytes(&mut iv)?;
        entropy.fill_bytes(&mut check_token)?;

        let mut key = [0u8; 16];
        pbkdf2_hmac_sha1_midstate(password.as_bytes(), &salt, iterations, &mut key);

        let token_hash = sha256_digest(&check_token);
        let mut plain_check = [0u8; 64];
        plain_check[0..32].copy_from_slice(&check_token);
        plain_check[32..64].copy_from_slice(&token_hash);

        let ct_vec =
            aes128_cbc_encrypt_raw(&key, &iv, &plain_check).map_err(CryptoError::Cipher)?;
        let mut encrypted_check = [0u8; 64];
        encrypted_check.copy_from_slice(&ct_vec);

        Ok((
            Self {
                version: 2,
                format: 1,
                iterations,
                salt,
                salt_len: 16,
                iv,
                encrypted_check,
            },
            key,
        ))
    }

    pub fn create_seeded(
        password: &str,
        iterations: u32,
        seed_entropy: &[u8; 32],
        budget: &SecurityBudget,
    ) -> Result<(Self, [u8; 16]), CryptoError> {
        budget.validate().map_err(CryptoError::Budget)?;
        if password.is_empty() {
            return Err(CryptoError::EmptyPassword);
        }
        budget
            .check_pbkdf2_iterations(iterations)
            .map_err(CryptoError::Budget)?;

        let salt_full = hmac_sha256(seed_entropy, b"pgx2.iwpv2.salt");
        let iv_full = hmac_sha256(seed_entropy, b"pgx2.iwpv2.verifier.iv");
        let check_token = hmac_sha256(seed_entropy, b"pgx2.iwpv2.check.token");

        let mut salt = [0u8; 16];
        salt.copy_from_slice(&salt_full[..16]);
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&iv_full[..16]);

        let mut key = [0u8; 16];
        pbkdf2_hmac_sha1_midstate(password.as_bytes(), &salt, iterations, &mut key);

        let token_hash = sha256_digest(&check_token);
        let mut plain_check = [0u8; 64];
        plain_check[0..32].copy_from_slice(&check_token);
        plain_check[32..64].copy_from_slice(&token_hash);

        let ct_vec =
            aes128_cbc_encrypt_raw(&key, &iv, &plain_check).map_err(CryptoError::Cipher)?;
        let mut encrypted_check = [0u8; 64];
        encrypted_check.copy_from_slice(&ct_vec);

        Ok((
            Self {
                version: 2,
                format: 1,
                iterations,
                salt,
                salt_len: 16,
                iv,
                encrypted_check,
            },
            key,
        ))
    }

    pub fn to_hashcat_23300_line(&self) -> String {
        let hash_ver = if self.version == 1 { 2 } else { 1 };
        let active_salt = &self.salt[..self.salt_len];
        format!(
            "$iwork${}${}${}${}${}${}${}",
            hash_ver,
            self.version,
            self.format,
            self.iterations,
            encode_hex_lower(active_salt),
            encode_hex_lower(&self.iv),
            encode_hex_lower(&self.encrypted_check)
        )
    }

    pub fn from_hashcat_23300_line(line: &str) -> Result<Self, CryptoError> {
        let trimmed = line.trim();
        if !trimmed.starts_with("$iwork$") {
            return Err(CryptoError::MalformedVerifier("missing $iwork$ prefix"));
        }
        let parts: Vec<&str> = trimmed["$iwork$".len()..].split('$').collect();
        if parts.len() != 7 {
            return Err(CryptoError::MalformedVerifier("expected 7 $iwork$ fields"));
        }
        let _line_ver: u16 = parts[0]
            .parse()
            .map_err(|_| CryptoError::MalformedVerifier("invalid hash line version"))?;
        let version: u16 = parts[1]
            .parse()
            .map_err(|_| CryptoError::MalformedVerifier("invalid verifier version"))?;
        let format: u16 = parts[2]
            .parse()
            .map_err(|_| CryptoError::MalformedVerifier("invalid verifier format"))?;
        let iterations: u32 = parts[3]
            .parse()
            .map_err(|_| CryptoError::MalformedVerifier("invalid iterations"))?;
        if (version != 1 && version != 2) || format != 1 {
            return Err(CryptoError::UnsupportedVerifierVersion { version, format });
        }

        let salt_vec = decode_hex(parts[4])?;
        if salt_vec.len() < 8 || salt_vec.len() > 16 {
            return Err(CryptoError::MalformedVerifier("salt must be 8..=16 bytes"));
        }
        let mut salt = [0u8; 16];
        salt[..salt_vec.len()].copy_from_slice(&salt_vec);

        let iv_vec = decode_hex(parts[5])?;
        if iv_vec.len() != 16 {
            return Err(CryptoError::MalformedVerifier("IV must be 16 bytes"));
        }
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&iv_vec);

        let data_vec = decode_hex(parts[6])?;
        if data_vec.len() != 64 {
            return Err(CryptoError::MalformedVerifier(
                "check data must be 64 bytes",
            ));
        }
        let mut encrypted_check = [0u8; 64];
        encrypted_check.copy_from_slice(&data_vec);

        Ok(Self {
            version,
            format,
            iterations,
            salt,
            salt_len: salt_vec.len(),
            iv,
            encrypted_check,
        })
    }
}

#[inline]
pub fn is_cleartext_passthrough_member(path: &str) -> bool {
    path == ".iwpv2"
        || path.ends_with("/.iwpv2")
        || path == ".iwph"
        || path.ends_with("/.iwph")
        || path == "Metadata/Properties.plist"
        || path == "Metadata/DocumentIdentifier"
}

/// Verifies and decrypts one `IV || AES-CBC(nonce || plaintext) || MAC` frame.
///
/// The standard frame MAC is `HMAC-SHA1(password, plaintext)` and can only be checked after
/// decryption, so it needs `password_bytes`. Frames written by pgx2 1.0 carry a MAC over the
/// ciphertext under [`derive_legacy_mac_subkey`] and are accepted before decryption. Padding
/// and MAC failures on unauthenticated frames report the same integrity error.
fn verify_and_decrypt_single_envelope(
    key: &[u8; 16],
    legacy_mac_key: &[u8; 32],
    password_bytes: Option<&[u8]>,
    envelope: &[u8],
    has_nonce_prefix: bool,
) -> Result<Vec<u8>, CryptoError> {
    let min_len = 52;
    if envelope.len() < min_len {
        return Err(CryptoError::MalformedEncryptedMember(
            "encrypted member shorter than 52-byte envelope",
        ));
    }
    let cipher_end = envelope.len() - 20;
    let signed_prefix = &envelope[..cipher_end];
    let cipher_slice = &envelope[16..cipher_end];
    let provided_mac = &envelope[cipher_end..];
    if cipher_slice.is_empty() || !cipher_slice.len().is_multiple_of(16) {
        return Err(CryptoError::MalformedEncryptedMember(
            "encrypted member body is not 16-byte block aligned",
        ));
    }

    let legacy_mac = Sha1MidstateHmac::new(legacy_mac_key).mac_bytes(signed_prefix);
    let pre_decrypt_mac_ok = ct_eq_bytes(&legacy_mac, provided_mac);
    if !pre_decrypt_mac_ok && password_bytes.is_none() {
        return Err(CryptoError::IntegrityCheckFailed(
            "20-byte HMAC-SHA1 tag mismatch before AES-CBC decryption",
        ));
    }

    let mut iv = [0u8; 16];
    iv.copy_from_slice(&envelope[0..16]);
    let mut plain = aes128_cbc_decrypt_pkcs7(key, &iv, cipher_slice).map_err(|_| {
        if pre_decrypt_mac_ok {
            CryptoError::Cipher("invalid PKCS#7 padding")
        } else {
            CryptoError::IntegrityCheckFailed("20-byte HMAC-SHA1 tag mismatch on encrypted member")
        }
    })?;
    if has_nonce_prefix {
        if plain.len() < 16 {
            return Err(CryptoError::MalformedEncryptedMember(
                "decrypted member missing 16-byte nonce prefix",
            ));
        }
        plain.drain(0..16);
    }
    if !pre_decrypt_mac_ok {
        let pw = password_bytes.ok_or(CryptoError::IntegrityCheckFailed(
            "20-byte HMAC-SHA1 tag mismatch on encrypted member",
        ))?;
        let mac_plain = Sha1MidstateHmac::new(pw).mac_bytes(&plain);
        if !ct_eq_bytes(&mac_plain, provided_mac) {
            return Err(CryptoError::IntegrityCheckFailed(
                "20-byte HMAC-SHA1 tag mismatch against IWA plaintext MAC",
            ));
        }
    }
    Ok(plain)
}

/// Decrypts a member split into fixed-size frames when its first frame authenticates.
fn try_decrypt_chunked_frames(
    key: &[u8; 16],
    legacy_mac_key: &[u8; 32],
    password_bytes: Option<&[u8]>,
    member_bytes: &[u8],
    frame_stride: usize,
    has_nonce_prefix: bool,
) -> Option<Result<Vec<u8>, CryptoError>> {
    if member_bytes.len() <= frame_stride {
        return None;
    }
    let first = verify_and_decrypt_single_envelope(
        key,
        legacy_mac_key,
        password_bytes,
        &member_bytes[..frame_stride],
        has_nonce_prefix,
    )
    .ok()?;

    let mut out = Vec::with_capacity(member_bytes.len());
    out.extend_from_slice(&first);
    for frame in member_bytes[frame_stride..].chunks(frame_stride) {
        match verify_and_decrypt_single_envelope(
            key,
            legacy_mac_key,
            password_bytes,
            frame,
            has_nonce_prefix,
        ) {
            Ok(chunk_plain) => out.extend_from_slice(&chunk_plain),
            Err(e) => return Some(Err(e)),
        }
    }
    Some(Ok(out))
}

pub fn decrypt_iwpv2_member_with_password(
    key: &[u8; 16],
    password_bytes: Option<&[u8]>,
    member_bytes: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if member_bytes.len() < 52 {
        return Err(CryptoError::MalformedEncryptedMember(
            "encrypted member shorter than 52-byte envelope",
        ));
    }
    let legacy_mac_key = derive_legacy_mac_subkey(key);

    if let Some(res) = try_decrypt_chunked_frames(
        key,
        &legacy_mac_key,
        password_bytes,
        member_bytes,
        IWPV2_FULL_64K_FRAME_NONCE_LEN,
        true,
    ) {
        return res;
    }
    if let Some(res) = try_decrypt_chunked_frames(
        key,
        &legacy_mac_key,
        password_bytes,
        member_bytes,
        IWPV2_FULL_64K_FRAME_RAW_LEN,
        false,
    ) {
        return res;
    }

    verify_and_decrypt_single_envelope(key, &legacy_mac_key, password_bytes, member_bytes, true)
}

pub fn decrypt_iwpv2_member(key: &[u8; 16], member_bytes: &[u8]) -> Result<Vec<u8>, CryptoError> {
    decrypt_iwpv2_member_with_password(key, None, member_bytes)
}

/// Encrypts one frame as `IV || AES-CBC(nonce || chunk) || HMAC-SHA1(password, chunk)`.
fn encrypt_single_nonce_envelope(
    key: &[u8; 16],
    password: &[u8],
    iv: &[u8; 16],
    nonce: &[u8; 16],
    plaintext_chunk: &[u8],
) -> Vec<u8> {
    let mut body = Vec::with_capacity(16 + plaintext_chunk.len());
    body.extend_from_slice(nonce);
    body.extend_from_slice(plaintext_chunk);

    let ciphertext = aes128_cbc_encrypt_pkcs7(key, iv, &body);
    let mut frame = Vec::with_capacity(16 + ciphertext.len() + 20);
    frame.extend_from_slice(iv);
    frame.extend_from_slice(&ciphertext);
    let trailer = Sha1MidstateHmac::new(password).mac_bytes(plaintext_chunk);
    frame.extend_from_slice(&trailer);
    frame
}

/// Splits `plaintext` into 64 KiB frames; `next_iv_nonce(frame_index)` supplies each frame's
/// IV and nonce. An empty member still produces one frame.
fn encrypt_member_frames<F>(
    key: &[u8; 16],
    password: &[u8],
    plaintext: &[u8],
    mut next_iv_nonce: F,
) -> Result<Vec<u8>, CryptoError>
where
    F: FnMut(usize) -> Result<([u8; 16], [u8; 16]), CryptoError>,
{
    if plaintext.is_empty() {
        let (iv, nonce) = next_iv_nonce(0)?;
        return Ok(encrypt_single_nonce_envelope(
            key,
            password,
            &iv,
            &nonce,
            &[],
        ));
    }
    let mut out = Vec::with_capacity(plaintext.len() + 128);
    for (idx, chunk) in plaintext.chunks(IWPV2_CHUNK_PLAINTEXT_LEN).enumerate() {
        let (iv, nonce) = next_iv_nonce(idx)?;
        out.extend_from_slice(&encrypt_single_nonce_envelope(
            key, password, &iv, &nonce, chunk,
        ));
    }
    Ok(out)
}

/// Encrypts one member with IVs and nonces drawn from `entropy`.
pub fn encrypt_iwpv2_member_with_entropy(
    key: &[u8; 16],
    password: &[u8],
    plaintext: &[u8],
    entropy: &mut dyn EntropySource,
) -> Result<Vec<u8>, CryptoError> {
    encrypt_member_frames(key, password, plaintext, |_| {
        let mut iv = [0u8; 16];
        let mut nonce = [0u8; 16];
        entropy.fill_bytes(&mut iv)?;
        entropy.fill_bytes(&mut nonce)?;
        Ok((iv, nonce))
    })
}

pub fn encrypt_iwpv2_member_os_random(
    key: &[u8; 16],
    password: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    encrypt_iwpv2_member_with_entropy(key, password, plaintext, &mut OsEntropy)
}

pub fn encrypt_iwpv2_member_chunked_seeded(
    key: &[u8; 16],
    password: &[u8],
    plaintext: &[u8],
    member_name: &str,
    master_seed: &[u8; 32],
) -> Vec<u8> {
    let derive_pair = |chunk_idx: usize| -> Result<([u8; 16], [u8; 16]), CryptoError> {
        let label_iv = format!("iv:{}:{}", member_name, chunk_idx);
        let iv_d = hmac_sha256(master_seed, label_iv.as_bytes());
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&iv_d[..16]);

        let label_nonce = format!("nonce:{}:{}", member_name, chunk_idx);
        let nonce_d = hmac_sha256(master_seed, label_nonce.as_bytes());
        let mut nonce = [0u8; 16];
        nonce.copy_from_slice(&nonce_d[..16]);
        Ok((iv, nonce))
    };
    encrypt_member_frames(key, password, plaintext, derive_pair).unwrap_or_default()
}

pub fn encrypt_iwpv2_member_seeded(
    key: &[u8; 16],
    password: &[u8],
    plaintext: &[u8],
    member_name: &str,
    master_seed: &[u8; 32],
) -> Vec<u8> {
    encrypt_iwpv2_member_chunked_seeded(key, password, plaintext, member_name, master_seed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EncryptedArchiveSummary {
    pub verifier_version: u16,
    pub pbkdf2_iterations: u32,
    pub password_hint: Option<String>,
    pub encrypted_members: Vec<String>,
    pub cleartext_members: Vec<String>,
    pub total_encrypted_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct DecryptionStats {
    pub pbkdf2_iterations: u32,
    pub decrypted_members: usize,
    pub decrypted_plaintext_bytes: usize,
    pub pruned_encrypted_members: usize,
    pub pruned_ciphertext_bytes: usize,
    pub passthrough_cleartext_members: usize,
}

pub fn inspect_encrypted_zip_entries(
    entries: &[(String, Vec<u8>)],
) -> Result<Option<EncryptedArchiveSummary>, CryptoError> {
    let verifier_entry = entries
        .iter()
        .find(|(n, _)| n == ".iwpv2" || n.ends_with("/.iwpv2"));
    let (_, vbytes) = match verifier_entry {
        Some(pair) => pair,
        None => return Ok(None),
    };
    let verifier = Iwpv2Verifier::from_bytes(vbytes)?;
    let hint = entries
        .iter()
        .find(|(n, _)| n == ".iwph" || n.ends_with("/.iwph"))
        .and_then(|(_, b)| std::str::from_utf8(b).ok())
        .map(|s| s.trim_end_matches('\0').to_string());

    let mut encrypted_members = Vec::new();
    let mut cleartext_members = Vec::new();
    let mut total_encrypted_bytes = 0usize;

    for (name, data) in entries {
        if is_cleartext_passthrough_member(name) {
            cleartext_members.push(name.clone());
        } else {
            encrypted_members.push(name.clone());
            total_encrypted_bytes = total_encrypted_bytes.saturating_add(data.len());
        }
    }

    Ok(Some(EncryptedArchiveSummary {
        verifier_version: verifier.version,
        pbkdf2_iterations: verifier.iterations,
        password_hint: hint,
        encrypted_members,
        cleartext_members,
        total_encrypted_bytes,
    }))
}

/// Type alias `DecryptedZipEntriesResult` for `iwpv2`.
pub type DecryptedZipEntriesResult = (Vec<(String, Vec<u8>)>, DecryptionStats);

pub fn decrypt_zip_entries_selective<F>(
    entries: &[(String, Vec<u8>)],
    password: &str,
    budget: &SecurityBudget,
    mut should_decrypt_member: F,
) -> Result<DecryptedZipEntriesResult, CryptoError>
where
    F: FnMut(&str) -> bool,
{
    budget.validate().map_err(CryptoError::Budget)?;
    let (_, vbytes) = entries
        .iter()
        .find(|(n, _)| n == ".iwpv2" || n.ends_with("/.iwpv2"))
        .ok_or(CryptoError::MissingVerifier)?;
    let verifier = Iwpv2Verifier::from_bytes(vbytes)?;
    let (key, _) = verifier.verify_password(password, budget)?;

    let mut stats = DecryptionStats {
        pbkdf2_iterations: verifier.iterations,
        ..DecryptionStats::default()
    };
    let mut out = Vec::with_capacity(entries.len());
    let mut total_plain = 0usize;

    for (name, payload) in entries {
        if name == ".iwpv2"
            || name.ends_with("/.iwpv2")
            || name == ".iwph"
            || name.ends_with("/.iwph")
        {
            continue;
        }
        if is_cleartext_passthrough_member(name) {
            stats.passthrough_cleartext_members += 1;
            out.push((name.clone(), payload.clone()));
            continue;
        }
        if !should_decrypt_member(name) {
            stats.pruned_encrypted_members += 1;
            stats.pruned_ciphertext_bytes =
                stats.pruned_ciphertext_bytes.saturating_add(payload.len());
            continue;
        }
        let plain = decrypt_iwpv2_member_with_password(&key, Some(password.as_bytes()), payload)?;
        budget
            .check_entry_bytes(plain.len())
            .map_err(CryptoError::Budget)?;
        total_plain =
            total_plain
                .checked_add(plain.len())
                .ok_or(CryptoError::MalformedEncryptedMember(
                    "plaintext total overflow",
                ))?;
        budget
            .check_total_bytes(total_plain)
            .map_err(CryptoError::Budget)?;
        stats.decrypted_members += 1;
        stats.decrypted_plaintext_bytes = total_plain;
        out.push((name.clone(), plain));
    }

    Ok((out, stats))
}

pub fn decrypt_zip_entries_all(
    entries: &[(String, Vec<u8>)],
    password: &str,
    budget: &SecurityBudget,
) -> Result<DecryptedZipEntriesResult, CryptoError> {
    budget.validate().map_err(CryptoError::Budget)?;
    decrypt_zip_entries_selective(entries, password, budget, |_| true)
}

pub fn encrypt_zip_entries_os_random(
    entries: &[(String, Vec<u8>)],
    password: &str,
    password_hint: Option<&str>,
    iterations: u32,
    budget: &SecurityBudget,
) -> Result<Vec<(String, Vec<u8>)>, CryptoError> {
    encrypt_zip_entries_with_entropy(
        entries,
        password,
        password_hint,
        iterations,
        &mut OsEntropy,
        budget,
    )
}

/// Encrypts archive members with salts, IVs and nonces drawn from a caller-supplied source.
///
/// Fails closed with [`CryptoError::EntropyUnavailable`] when `entropy` cannot deliver bytes.
pub fn encrypt_zip_entries_with_entropy(
    entries: &[(String, Vec<u8>)],
    password: &str,
    password_hint: Option<&str>,
    iterations: u32,
    entropy: &mut dyn EntropySource,
    budget: &SecurityBudget,
) -> Result<Vec<(String, Vec<u8>)>, CryptoError> {
    budget.validate().map_err(CryptoError::Budget)?;
    let (verifier, key) =
        Iwpv2Verifier::create_with_entropy(password, iterations, entropy, budget)?;
    assemble_encrypted_entries(entries, &verifier, password_hint, |_, data| {
        encrypt_iwpv2_member_with_entropy(&key, password.as_bytes(), data, entropy)
    })
}

pub fn encrypt_zip_entries_seeded(
    entries: &[(String, Vec<u8>)],
    password: &str,
    password_hint: Option<&str>,
    iterations: u32,
    seed_entropy: &[u8; 32],
    budget: &SecurityBudget,
) -> Result<Vec<(String, Vec<u8>)>, CryptoError> {
    budget.validate().map_err(CryptoError::Budget)?;
    let (verifier, key) = Iwpv2Verifier::create_seeded(password, iterations, seed_entropy, budget)?;
    assemble_encrypted_entries(entries, &verifier, password_hint, |name, data| {
        Ok(encrypt_iwpv2_member_chunked_seeded(
            &key,
            password.as_bytes(),
            data,
            name,
            seed_entropy,
        ))
    })
}

/// Encrypts every non-passthrough member and appends the verifier and optional hint.
fn assemble_encrypted_entries<F>(
    entries: &[(String, Vec<u8>)],
    verifier: &Iwpv2Verifier,
    password_hint: Option<&str>,
    mut encrypt_member: F,
) -> Result<Vec<(String, Vec<u8>)>, CryptoError>
where
    F: FnMut(&str, &[u8]) -> Result<Vec<u8>, CryptoError>,
{
    let mut out = Vec::with_capacity(entries.len() + 2);
    for (name, data) in entries {
        if name == ".iwpv2"
            || name.ends_with("/.iwpv2")
            || name == ".iwph"
            || name.ends_with("/.iwph")
        {
            continue;
        }
        if is_cleartext_passthrough_member(name) {
            out.push((name.clone(), data.clone()));
        } else {
            out.push((name.clone(), encrypt_member(name, data)?));
        }
    }

    out.push((".iwpv2".to_string(), verifier.to_bytes().to_vec()));
    if let Some(hint) = password_hint {
        if !hint.is_empty() {
            out.push((".iwph".to_string(), hint.as_bytes().to_vec()));
        }
    }
    Ok(out)
}

pub fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0F) as usize] as char);
    }
    s
}

pub fn decode_hex(hex: &str) -> Result<Vec<u8>, CryptoError> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(CryptoError::InvalidHex("odd hex length"));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let nibble = |c: u8| -> Result<u8, CryptoError> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err(CryptoError::InvalidHex("non-hex digit")),
        }
    };
    let mut i = 0usize;
    while i < bytes.len() {
        let hi = nibble(bytes[i])?;
        let lo = nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}
