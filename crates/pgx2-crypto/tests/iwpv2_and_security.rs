#![forbid(unsafe_code)]

//! Deep cryptographic test suite for `pgx2-crypto`: real `.iwpv2` envelopes,
//! multi-chunk 64 KiB encryption, PBKDF2 midstate parity, AES-128/256 & RFC 3394,
//! tamper detection, and fail-closed budget guards.

use pgx2_contracts::SecurityBudget;
use pgx2_crypto::{
    aes128_cbc_decrypt_pkcs7, aes128_cbc_encrypt_pkcs7, aes128_key_unwrap, aes128_key_wrap,
    aes256_cbc_decrypt_pkcs7, aes256_cbc_encrypt_pkcs7, aes256_key_unwrap, aes256_key_wrap,
    ct_eq_bytes, decode_hex, decrypt_iwpv2_member, decrypt_iwpv2_member_with_password,
    decrypt_zip_entries_all, decrypt_zip_entries_selective, encode_hex_lower,
    encrypt_iwpv2_member_chunked_seeded, encrypt_iwpv2_member_os_random,
    encrypt_zip_entries_os_random, encrypt_zip_entries_seeded, encrypt_zip_entries_with_entropy,
    fill_os_csprng, hmac_sha1_naive, hmac_sha256, inspect_encrypted_zip_entries,
    pbkdf2_hmac_sha1_midstate, pbkdf2_hmac_sha1_naive, pbkdf2_hmac_sha256_midstate, sha1_digest,
    sha256_digest, CryptoError, Iwpv2Verifier, Sha1MidstateHmac, IWPV2_CHUNK_PLAINTEXT_LEN,
    IWPV2_VERIFIER_LEN,
};

#[test]
fn pbkdf2_midstate_matches_naive_for_short_exact_and_long_passwords() {
    let passwords: &[&[u8]] = &[
        b"a",
        b"short-pw",
        &[b'K'; 64],
        &[b'L'; 65],
        &[b'M'; 137],
        "한글비밀번호2026!".as_bytes(),
    ];
    let salts: &[&[u8]] = &[b"someSalt", b"0123456789abcdef", b"s"];
    for &pw in passwords {
        for &salt in salts {
            for &iters in &[1u32, 2, 17, 256] {
                let mut fast = [0u8; 32];
                let mut naive = [0u8; 32];
                pbkdf2_hmac_sha1_midstate(pw, salt, iters, &mut fast);
                pbkdf2_hmac_sha1_naive(pw, salt, iters, &mut naive);
                assert_eq!(
                    fast,
                    naive,
                    "mismatch for pw_len={} salt_len={} iters={}",
                    pw.len(),
                    salt.len(),
                    iters
                );
            }
        }
    }

    let mut dk256 = [0u8; 32];
    pbkdf2_hmac_sha256_midstate(b"password", b"salt", 2, &mut dk256);
    assert_eq!(
        encode_hex_lower(&dk256),
        "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
    );
}

#[test]
fn hmac_sha1_midstate_matches_naive_across_lengths() {
    for klen in [0usize, 1, 16, 63, 64, 65, 100] {
        let key: Vec<u8> = (0..klen).map(|i| (i as u8).wrapping_mul(31)).collect();
        let engine = Sha1MidstateHmac::new(&key);
        for mlen in [0usize, 1, 55, 56, 64, 128, 300] {
            let msg: Vec<u8> = (0..mlen)
                .map(|i| (i as u8).wrapping_mul(17) ^ 0x5A)
                .collect();
            assert_eq!(engine.mac_bytes(&msg), hmac_sha1_naive(&key, &msg));
        }
    }
}

#[test]
fn aes_cbc_and_key_wrap_detect_padding_and_integrity_tampering() {
    let key128 = [0x42u8; 16];
    let key256 = [0x99u8; 32];
    let iv = [0x13u8; 16];

    for len in [0usize, 1, 15, 16, 17, 31, 32, 129] {
        let pt: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(7)).collect();
        let ct128 = aes128_cbc_encrypt_pkcs7(&key128, &iv, &pt);
        assert_eq!(aes128_cbc_decrypt_pkcs7(&key128, &iv, &ct128).unwrap(), pt);

        let mut bad_ct128 = ct128.clone();
        let last = bad_ct128.len() - 1;
        bad_ct128[last] ^= 0x01;
        assert!(aes128_cbc_decrypt_pkcs7(&key128, &iv, &bad_ct128).is_err());

        let ct256 = aes256_cbc_encrypt_pkcs7(&key256, &iv, &pt);
        assert_eq!(aes256_cbc_decrypt_pkcs7(&key256, &iv, &ct256).unwrap(), pt);

        let mut bad_ct256 = ct256.clone();
        let last2 = bad_ct256.len() - 1;
        bad_ct256[last2] ^= 0x01;
        assert!(aes256_cbc_decrypt_pkcs7(&key256, &iv, &bad_ct256).is_err());
    }

    let secret = [0xABu8; 24];
    let mut wrapped128 = aes128_key_wrap(&key128, &secret).unwrap();
    assert_eq!(aes128_key_unwrap(&key128, &wrapped128).unwrap(), secret);
    wrapped128[0] ^= 0x80;
    assert!(aes128_key_unwrap(&key128, &wrapped128).is_err());

    let mut wrapped256 = aes256_key_wrap(&key256, &secret).unwrap();
    assert_eq!(aes256_key_unwrap(&key256, &wrapped256).unwrap(), secret);
    wrapped256[7] ^= 0x01;
    assert!(aes256_key_unwrap(&key256, &wrapped256).is_err());
}

#[test]
fn iwpv2_apple_pages_plaintext_mac_format_verifies_and_rejects_tamper() {
    let password = b"Pages14.5-Secret!";
    let key = [0x5Au8; 16];
    let iv = [0xA5u8; 16];
    let nonce = [0x3Cu8; 16];
    let plaintext = "IWA (.pages) member payload with 한글 content!"
        .as_bytes()
        .to_vec();

    let mut body = Vec::with_capacity(16 + plaintext.len());
    body.extend_from_slice(&nonce);
    body.extend_from_slice(&plaintext);
    let ct = aes128_cbc_encrypt_pkcs7(&key, &iv, &body);
    let mac = Sha1MidstateHmac::new(password).mac_bytes(&plaintext);

    let mut envelope = Vec::with_capacity(16 + ct.len() + 20);
    envelope.extend_from_slice(&iv);
    envelope.extend_from_slice(&ct);
    envelope.extend_from_slice(&mac);

    let dec = decrypt_iwpv2_member_with_password(&key, Some(password), &envelope).unwrap();
    assert_eq!(dec, plaintext);

    assert!(matches!(
        decrypt_iwpv2_member(&key, &envelope),
        Err(CryptoError::IntegrityCheckFailed(_))
    ));
    assert!(matches!(
        decrypt_iwpv2_member_with_password(&key, Some(b"wrong-password"), &envelope),
        Err(CryptoError::IntegrityCheckFailed(_))
    ));

    let mut bad_tag = envelope.clone();
    let last = bad_tag.len() - 1;
    bad_tag[last] ^= 0x02;
    assert!(matches!(
        decrypt_iwpv2_member_with_password(&key, Some(password), &bad_tag),
        Err(CryptoError::IntegrityCheckFailed(_))
    ));

    let mut bad_ct = envelope.clone();
    bad_ct[36] ^= 0x10;
    assert!(matches!(
        decrypt_iwpv2_member_with_password(&key, Some(password), &bad_ct),
        Err(CryptoError::IntegrityCheckFailed(_))
    ));
}

#[test]
fn multi_chunk_64kib_boundaries_and_empty_member_roundtrip() {
    let key = [0x77u8; 16];
    let password = b"chunk-pass";
    let seed = sha256_digest(b"multi-chunk-test-seed");

    for &size in &[
        0usize,
        1,
        15,
        16,
        IWPV2_CHUNK_PLAINTEXT_LEN - 1,
        IWPV2_CHUNK_PLAINTEXT_LEN,
        IWPV2_CHUNK_PLAINTEXT_LEN + 1,
        IWPV2_CHUNK_PLAINTEXT_LEN * 2 + 37,
    ] {
        let plain: Vec<u8> = (0..size).map(|i| ((i * 131 + 17) & 0xFF) as u8).collect();
        let enc_det =
            encrypt_iwpv2_member_chunked_seeded(&key, password, &plain, "Index/Tile.iwa", &seed);
        let dec_det = decrypt_iwpv2_member_with_password(&key, Some(password), &enc_det).unwrap();
        assert_eq!(dec_det, plain, "seeded roundtrip failed at size={}", size);
        assert!(
            decrypt_iwpv2_member(&key, &enc_det).is_err(),
            "plaintext MAC cannot be checked without the password"
        );

        let enc_rand = encrypt_iwpv2_member_os_random(&key, password, &plain).unwrap();
        let dec_rand = decrypt_iwpv2_member_with_password(&key, Some(password), &enc_rand).unwrap();
        assert_eq!(dec_rand, plain, "csprng roundtrip failed at size={}", size);

        if enc_det.len() > 60 {
            let mut flipped = enc_det.clone();
            flipped[enc_det.len() / 2] ^= 0x40;
            assert!(decrypt_iwpv2_member_with_password(&key, Some(password), &flipped).is_err());
        }
    }
}

#[test]
fn legacy_ciphertext_mac_frames_written_by_pgx2_1_0_still_decrypt() {
    let key = [0x42u8; 16];
    let iv = [0x11u8; 16];
    let nonce = [0x22u8; 16];
    let plaintext = b"legacy frame body".to_vec();
    let mut body = nonce.to_vec();
    body.extend_from_slice(&plaintext);
    let mut frame = iv.to_vec();
    frame.extend_from_slice(&aes128_cbc_encrypt_pkcs7(&key, &iv, &body));
    let subkey = hmac_sha256(&key, b"pgx2.iwpv2.hmac_sha1.subkey.v2");
    let mac = Sha1MidstateHmac::new(&subkey).mac_bytes(&frame);
    frame.extend_from_slice(&mac);

    assert_eq!(decrypt_iwpv2_member(&key, &frame).unwrap(), plaintext);
    assert_eq!(
        decrypt_iwpv2_member_with_password(&key, Some(b"any"), &frame).unwrap(),
        plaintext
    );
    let mut tampered = frame.clone();
    tampered[20] ^= 0x01;
    assert!(matches!(
        decrypt_iwpv2_member(&key, &tampered),
        Err(CryptoError::IntegrityCheckFailed(_))
    ));
}

#[test]
fn encryption_fails_closed_when_the_entropy_source_fails() {
    let budget = SecurityBudget::strict_default();
    let entries = vec![("Index/Document.iwa".to_string(), vec![7u8; 64])];
    let mut dead =
        |_: &mut [u8]| -> Result<(), CryptoError> { Err(CryptoError::EntropyUnavailable("dead")) };
    assert!(matches!(
        encrypt_zip_entries_with_entropy(&entries, "pw", None, 100, &mut dead, &budget),
        Err(CryptoError::EntropyUnavailable("dead"))
    ));
    assert!(matches!(
        Iwpv2Verifier::create_with_entropy("pw", 100, &mut dead, &budget),
        Err(CryptoError::EntropyUnavailable("dead"))
    ));

    let mut calls = 0usize;
    let mut counter = |out: &mut [u8]| -> Result<(), CryptoError> {
        calls += 1;
        out.fill(calls as u8);
        Ok(())
    };
    let enc =
        encrypt_zip_entries_with_entropy(&entries, "pw", None, 100, &mut counter, &budget).unwrap();
    assert_eq!(
        calls, 5,
        "salt, verifier IV, check token, member IV, member nonce"
    );
    let (dec, _) = decrypt_zip_entries_all(&enc, "pw", &budget).unwrap();
    assert_eq!(dec, entries);
}

#[cfg(all(not(unix), not(target_arch = "wasm32")))]
#[test]
fn os_entropy_fails_closed_without_a_std_only_generator() {
    let mut buf = [0u8; 16];
    assert!(matches!(
        fill_os_csprng(&mut buf),
        Err(CryptoError::EntropyUnavailable(_))
    ));
}

#[test]
fn verifier_malformed_inputs_and_security_budget_fail_closed() {
    let budget = SecurityBudget::strict_default();
    assert_eq!(
        Iwpv2Verifier::create_os_random("", 1000, &budget).unwrap_err(),
        CryptoError::EmptyPassword
    );
    assert!(matches!(
        Iwpv2Verifier::from_bytes(&[0u8; 50]),
        Err(CryptoError::MalformedVerifier(_))
    ));

    let mut bad_ver = [0u8; IWPV2_VERIFIER_LEN];
    bad_ver[0..2].copy_from_slice(&99u16.to_le_bytes());
    bad_ver[2..4].copy_from_slice(&1u16.to_le_bytes());
    assert!(matches!(
        Iwpv2Verifier::from_bytes(&bad_ver),
        Err(CryptoError::UnsupportedVerifierVersion {
            version: 99,
            format: 1
        })
    ));

    let mut tight = SecurityBudget::strict_default();
    tight = tight.with_max_pbkdf2_iterations(500);
    assert!(matches!(
        Iwpv2Verifier::create_os_random("secret", 10_000, &tight),
        Err(CryptoError::Budget(_))
    ));

    assert!(matches!(
        decrypt_iwpv2_member(&[0u8; 16], &[0u8; 30]),
        Err(CryptoError::MalformedEncryptedMember(_))
    ));
    assert!(matches!(
        decrypt_iwpv2_member(&[0u8; 16], &[0u8; 53]),
        Err(CryptoError::MalformedEncryptedMember(_))
    ));

    let entries = vec![
        ("Index/Document.iwa".to_string(), vec![1u8; 4096]),
        ("Data/big.png".to_string(), vec![2u8; 8192]),
    ];
    let seed = sha256_digest(b"budget-test");
    let enc =
        encrypt_zip_entries_seeded(&entries, "pw", Some("hint"), 100, &seed, &budget).unwrap();
    let summary = inspect_encrypted_zip_entries(&enc).unwrap().unwrap();
    assert_eq!(summary.password_hint.as_deref(), Some("hint"));

    let mut small_entry_budget = SecurityBudget::strict_default();
    small_entry_budget = small_entry_budget.with_max_entry_bytes(2048);
    assert!(matches!(
        decrypt_zip_entries_all(&enc, "pw", &small_entry_budget),
        Err(CryptoError::Budget(_))
    ));

    let (pruned, stats) =
        decrypt_zip_entries_selective(&enc, "pw", &budget, |n| n == "Index/Document.iwa").unwrap();
    assert_eq!(stats.decrypted_members, 1);
    assert_eq!(stats.pruned_encrypted_members, 1);
    assert_eq!(pruned.len(), 1);

    let enc_os = encrypt_zip_entries_os_random(&entries, "pw", None, 100, &budget).unwrap();
    let (dec_os, _) = decrypt_zip_entries_all(&enc_os, "pw", &budget).unwrap();
    assert_eq!(dec_os, entries);

    let mut rnd1 = [0u8; 32];
    let mut rnd2 = [0u8; 32];
    fill_os_csprng(&mut rnd1).unwrap();
    fill_os_csprng(&mut rnd2).unwrap();
    assert!(!ct_eq_bytes(&rnd1, &rnd2));
    assert!(decode_hex("zz").is_err());
    assert!(decode_hex("abc").is_err());
    assert_eq!(sha1_digest(b"").len(), 20);
    assert_eq!(hmac_sha256(b"k", b"m").len(), 32);
}
