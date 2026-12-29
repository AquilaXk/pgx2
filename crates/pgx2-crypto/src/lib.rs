#![forbid(unsafe_code)]

//! IWA `.iwpv2` AES-128-CBC/CTR + HMAC-SHA1/SHA256 + PBKDF2-HMAC-SHA1 encryption and decryption.
//!
//! ```
//! use pgx2_crypto::{encode_hex_lower, sha256_digest};
//!
//! let hex = encode_hex_lower(&sha256_digest(b"pgx2"));
//! assert_eq!(hex.len(), 64);
//! ```

mod aes;
mod iwpv2;
mod sha1;
mod sha256;

#[doc(hidden)]
pub use aes::{
    aes128_cbc_decrypt_pkcs7, aes128_cbc_decrypt_raw, aes128_cbc_encrypt_pkcs7,
    aes128_cbc_encrypt_raw, aes128_key_unwrap, aes128_key_wrap, aes256_cbc_decrypt_pkcs7,
    aes256_cbc_encrypt_pkcs7, aes256_key_unwrap, aes256_key_wrap, pkcs7_pad_16,
    pkcs7_unpad_16_in_place, Aes128, Aes256, RFC3394_DEFAULT_IV,
};
#[doc(hidden)]
pub use iwpv2::{
    decode_hex, decrypt_iwpv2_member, decrypt_iwpv2_member_with_password,
    decrypt_zip_entries_selective, encode_hex_lower, encrypt_iwpv2_member_chunked_seeded,
    encrypt_iwpv2_member_os_random, encrypt_iwpv2_member_seeded, encrypt_iwpv2_member_with_entropy,
    encrypt_zip_entries_seeded, fill_os_csprng, is_cleartext_passthrough_member,
    set_host_entropy_seed, Iwpv2Verifier, IWPV2_CHUNK_PLAINTEXT_LEN, IWPV2_VERIFIER_LEN,
    LEGACY09_DEFAULT_ITERATIONS, LEGACY09_FIXED_SALT,
};
#[doc(hidden)]
pub use iwpv2::{
    decrypt_zip_entries_all, encrypt_zip_entries_os_random, encrypt_zip_entries_with_entropy,
    inspect_encrypted_zip_entries, DecryptionStats, EncryptedArchiveSummary, EntropySource,
    OsEntropy, IWPV2_DEFAULT_ITERATIONS,
};
#[doc(hidden)]
pub use sha1::{
    hmac_sha1_naive, pbkdf2_hmac_sha1_midstate, pbkdf2_hmac_sha1_naive, sha1_digest, Sha1,
    Sha1MidstateHmac,
};
#[doc(hidden)]
pub use sha256::sha256_digest;
#[doc(hidden)]
pub use sha256::{
    ct_eq_bytes, hmac_sha256, pbkdf2_hmac_sha256_midstate, Sha256, Sha256MidstateHmac,
};

use pgx2_contracts::BudgetViolation;
use std::fmt;

mod facade_exports {
    use super::*;

    #[non_exhaustive]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum CryptoError {
        EmptyPassword,
        InvalidPassword,
        MissingVerifier,
        MalformedVerifier(&'static str),
        UnsupportedVerifierVersion { version: u16, format: u16 },
        MalformedEncryptedMember(&'static str),
        IntegrityCheckFailed(&'static str),
        EntropyUnavailable(&'static str),
        Cipher(&'static str),
        InvalidHex(&'static str),
        Budget(BudgetViolation),
    }

    impl CryptoError {
        pub const fn code(&self) -> &'static str {
            match self {
                CryptoError::EmptyPassword => "PGX2-C001",
                CryptoError::InvalidPassword => "PGX2-C002",
                CryptoError::MissingVerifier => "PGX2-C003",
                CryptoError::MalformedVerifier(_) => "PGX2-C004",
                CryptoError::UnsupportedVerifierVersion { .. } => "PGX2-C005",
                CryptoError::MalformedEncryptedMember(_) => "PGX2-C006",
                CryptoError::Cipher(_) => "PGX2-C007",
                CryptoError::InvalidHex(_) => "PGX2-C008",
                CryptoError::Budget(_) => "PGX2-C009",
                CryptoError::IntegrityCheckFailed(_) => "PGX2-C010",
                CryptoError::EntropyUnavailable(_) => "PGX2-C011",
            }
        }
    }

    impl fmt::Display for CryptoError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                CryptoError::EmptyPassword => {
                    write!(f, "[{}] password must not be empty", self.code())
                }
                CryptoError::InvalidPassword => {
                    write!(f, "[{}] .iwpv2 password verification failed", self.code())
                }
                CryptoError::MissingVerifier => {
                    write!(f, "[{}] missing .iwpv2 verifier entry", self.code())
                }
                CryptoError::MalformedVerifier(msg) => {
                    write!(f, "[{}] malformed .iwpv2 verifier: {}", self.code(), msg)
                }
                CryptoError::UnsupportedVerifierVersion { version, format } => {
                    write!(
                        f,
                        "[{}] unsupported .iwpv2 version={} format={}",
                        self.code(),
                        version,
                        format
                    )
                }
                CryptoError::MalformedEncryptedMember(msg) => {
                    write!(f, "[{}] malformed encrypted member: {}", self.code(), msg)
                }
                CryptoError::IntegrityCheckFailed(msg) => {
                    write!(
                        f,
                        "[{}] HMAC-SHA1 integrity verification failed: {}",
                        self.code(),
                        msg
                    )
                }
                CryptoError::EntropyUnavailable(msg) => {
                    write!(
                        f,
                        "[{}] OS CSPRNG entropy unavailable: {}",
                        self.code(),
                        msg
                    )
                }
                CryptoError::Cipher(msg) => write!(f, "[{}] cipher error: {}", self.code(), msg),
                CryptoError::InvalidHex(msg) => {
                    write!(f, "[{}] invalid hex: {}", self.code(), msg)
                }
                CryptoError::Budget(b) => write!(f, "[{}] {}", self.code(), b),
            }
        }
    }

    impl std::error::Error for CryptoError {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            match self {
                CryptoError::Budget(b) => Some(b),
                _ => None,
            }
        }
    }
}

#[doc(hidden)]
pub use facade_exports::CryptoError;

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;

    #[test]
    fn nist_fips180_sha1_and_sha256_test_vectors() {
        assert_eq!(
            encode_hex_lower(&sha1_digest(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            encode_hex_lower(&sha1_digest(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(
            encode_hex_lower(&sha256_digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            encode_hex_lower(&sha256_digest(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn rfc6070_pbkdf2_midstate_matches_naive_bit_for_bit() {
        let mut fast = [0u8; 25];
        let mut naive = [0u8; 25];
        pbkdf2_hmac_sha1_midstate(b"password", b"salt", 4096, &mut fast);
        pbkdf2_hmac_sha1_naive(b"password", b"salt", 4096, &mut naive);
        assert_eq!(fast, naive);
        assert_eq!(
            encode_hex_lower(&fast[..20]),
            "4b007901b765489abead49d926f721d065a429c1"
        );
    }

    #[test]
    fn nist_fips197_aes128_aes256_and_rfc3394_key_wrap_vectors() {
        let k128: [u8; 16] = decode_hex("000102030405060708090a0b0c0d0e0f")
            .unwrap()
            .try_into()
            .unwrap();
        let pt: [u8; 16] = decode_hex("00112233445566778899aabbccddeeff")
            .unwrap()
            .try_into()
            .unwrap();
        let aes128 = Aes128::new(&k128);
        let ct128 = aes128.encrypt_block(&pt);
        assert_eq!(encode_hex_lower(&ct128), "69c4e0d86a7b0430d8cdb78070b4c55a");
        assert_eq!(aes128.decrypt_block(&ct128), pt);

        let k256: [u8; 32] =
            decode_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
                .unwrap()
                .try_into()
                .unwrap();
        let aes256 = Aes256::new(&k256);
        let ct256 = aes256.encrypt_block(&pt);
        assert_eq!(encode_hex_lower(&ct256), "8ea2b7ca516745bfeafc49904b496089");
        assert_eq!(aes256.decrypt_block(&ct256), pt);

        let wrapped128 = aes128_key_wrap(&k128, &pt).unwrap();
        assert_eq!(
            encode_hex_lower(&wrapped128),
            "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"
        );
        assert_eq!(aes128_key_unwrap(&k128, &wrapped128).unwrap(), pt);

        let kd256 =
            decode_hex("00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f").unwrap();
        let wrapped256 = aes256_key_wrap(&k256, &kd256).unwrap();
        assert_eq!(
            encode_hex_lower(&wrapped256),
            "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21"
        );
        assert_eq!(aes256_key_unwrap(&k256, &wrapped256).unwrap(), kd256);
    }

    #[test]
    fn published_pages14_iwpv2_biscuit1987_vector_verifies_exact_key_and_hash() {
        let hash_line = "$iwork$1$2$1$100000$762bb8ba157d243841841407dc4d4efb$c7766893aad3789cb5710eb53f6c94da$26d4b3f994f589e25b582bbcc0c3d305e7e6d5b196aa73bf72b09bec9c66f47f7bd16850bdf575dc9988e45f747384644618fe12df5e43c115a864347d397563";
        let verifier = Iwpv2Verifier::from_hashcat_23300_line(hash_line).unwrap();
        assert_eq!(verifier.to_hashcat_23300_line(), hash_line);

        let raw_104 = verifier.to_bytes();
        let reparsed = Iwpv2Verifier::from_bytes(&raw_104).unwrap();
        assert_eq!(reparsed, verifier);

        let budget = SecurityBudget::strict_default();
        let (key, token) = reparsed.verify_password("Biscuit1987", &budget).unwrap();
        assert_eq!(encode_hex_lower(&key), "43a463e010f16bc9f19f37094793c37f");
        let check_digest = sha256_digest(&token);
        assert_eq!(
            encode_hex_lower(&check_digest[..16]),
            "8b3b774a2171834f30bc0e91cfa43750"
        );

        assert_eq!(
            reparsed
                .verify_password("Wrong-Fixture-Only", &budget)
                .unwrap_err(),
            CryptoError::InvalidPassword
        );
    }

    #[test]
    fn selective_full_chunked_64kib_tamper_mac_and_os_csprng_roundtrip() {
        let orig = vec![
            (
                "Index/Document.iwa".to_string(),
                vec![0x00, 0x05, 0x00, 0x00, 1, 2, 3, 4, 5],
            ),
            ("Index/Tables/Tile-901.iwa".to_string(), vec![0xAA; 150_000]),
            (
                "Data/photo.png".to_string(),
                vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            ),
            (
                "Metadata/Properties.plist".to_string(),
                b"bplist00".to_vec(),
            ),
            (
                "Metadata/DocumentIdentifier".to_string(),
                b"UUID-1234".to_vec(),
            ),
        ];
        let budget = SecurityBudget::strict_default();
        let enc_a = encrypt_zip_entries_os_random(
            &orig,
            "Pgx2PureRust#2026",
            Some("spec-hint"),
            1_200,
            &budget,
        )
        .unwrap();
        let enc_b = encrypt_zip_entries_os_random(
            &orig,
            "Pgx2PureRust#2026",
            Some("spec-hint"),
            1_200,
            &budget,
        )
        .unwrap();
        assert_ne!(
            enc_a[0].1, enc_b[0].1,
            "OS CSPRNG encryption of identical plaintext must use distinct salt/IV"
        );

        let summary = inspect_encrypted_zip_entries(&enc_a)
            .unwrap()
            .expect("encrypted summary");
        assert_eq!(summary.pbkdf2_iterations, 1_200);
        assert_eq!(summary.password_hint.as_deref(), Some("spec-hint"));
        assert_eq!(summary.encrypted_members.len(), 3);
        assert_eq!(summary.cleartext_members.len(), 4);

        let mut tampered = enc_a.clone();
        let last_idx = tampered[1].1.len() - 1;
        tampered[1].1[last_idx] ^= 0x01;
        assert!(matches!(
            decrypt_zip_entries_all(&tampered, "Pgx2PureRust#2026", &budget),
            Err(CryptoError::IntegrityCheckFailed(_))
        ));

        let mut body_tampered = enc_a.clone();
        body_tampered[0].1[20] ^= 0x80;
        assert!(matches!(
            decrypt_zip_entries_all(&body_tampered, "Pgx2PureRust#2026", &budget),
            Err(CryptoError::IntegrityCheckFailed(_))
        ));

        let (sel, sel_stats) =
            decrypt_zip_entries_selective(&enc_a, "Pgx2PureRust#2026", &budget, |name| {
                name == "Index/Document.iwa"
            })
            .unwrap();
        assert_eq!(sel_stats.decrypted_members, 1);
        assert_eq!(sel_stats.pruned_encrypted_members, 2);
        assert!(sel_stats.pruned_ciphertext_bytes > 150_000);
        assert!(sel
            .iter()
            .any(|(n, d)| n == "Index/Document.iwa" && d == &orig[0].1));

        let (all, all_stats) =
            decrypt_zip_entries_all(&enc_a, "Pgx2PureRust#2026", &budget).unwrap();
        assert_eq!(all_stats.decrypted_members, 3);
        assert_eq!(all_stats.pruned_encrypted_members, 0);
        assert_eq!(all, orig);
    }
}
