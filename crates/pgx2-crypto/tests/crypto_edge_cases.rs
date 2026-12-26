#![forbid(unsafe_code)]

//! Cryptographic test vectors, key wrap, PBKDF2 midstate parity, and IWPV2 fail-closed tests.

use pgx2_contracts::SecurityBudget;
use pgx2_crypto::*;

#[test]
fn sha256_sha1_and_hmac_match_standard_rfc_test_vectors() {
    assert_eq!(
        encode_hex_lower(&sha256_digest(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        encode_hex_lower(&sha1_digest(b"abc")),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    let mac256 = hmac_sha256(b"key", b"The quick brown fox jumps over the lazy dog");
    assert_eq!(
        encode_hex_lower(&mac256),
        "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
    );

    let key = b"password";
    let salt = b"salt";
    let mut dk_naive = [0u8; 20];
    let mut dk_fast = [0u8; 20];
    pbkdf2_hmac_sha1_naive(key, salt, 64, &mut dk_naive);
    pbkdf2_hmac_sha1_midstate(key, salt, 64, &mut dk_fast);
    assert_eq!(dk_naive, dk_fast);

    let mut dk256 = [0u8; 32];
    pbkdf2_hmac_sha256_midstate(key, salt, 16, &mut dk256);
    assert!(ct_eq_bytes(&dk256, &dk256));
    assert!(!ct_eq_bytes(&dk256, &[0u8; 32]));
}

#[test]
fn aes128_and_aes256_cbc_and_rfc3394_key_wrap_roundtrip_and_tamper_reject() {
    let k128 = [0x2bu8; 16];
    let k256 = [0x60u8; 32];
    let iv = [0x01u8; 16];

    for plain in [
        b"".as_slice(),
        b"A".as_slice(),
        b"0123456789ABCDEF".as_slice(),
        b"Pure-Rust AES-CBC PKCS7 padding verification payload!".as_slice(),
    ] {
        let ct128 = aes128_cbc_encrypt_pkcs7(&k128, &iv, plain);
        let pt128 = aes128_cbc_decrypt_pkcs7(&k128, &iv, &ct128).unwrap();
        assert_eq!(pt128, plain);

        let ct256 = aes256_cbc_encrypt_pkcs7(&k256, &iv, plain);
        let pt256 = aes256_cbc_decrypt_pkcs7(&k256, &iv, &ct256).unwrap();
        assert_eq!(pt256, plain);
    }

    let mut tampered = aes128_cbc_encrypt_pkcs7(&k128, &iv, b"padding tamper check");
    let last = tampered.len() - 1;
    tampered[last] ^= 0xFF;
    assert!(aes128_cbc_decrypt_pkcs7(&k128, &iv, &tampered).is_err());

    let dek = [0x42u8; 32];
    let wrapped128 = aes128_key_wrap(&k128, &dek).unwrap();
    assert_eq!(aes128_key_unwrap(&k128, &wrapped128).unwrap(), dek);

    let wrapped256 = aes256_key_wrap(&k256, &dek).unwrap();
    assert_eq!(aes256_key_unwrap(&k256, &wrapped256).unwrap(), dek);

    let mut bad_wrap = wrapped256.clone();
    bad_wrap[0] ^= 0x01;
    assert!(aes256_key_unwrap(&k256, &bad_wrap).is_err());
}

#[test]
fn iwpv2_encrypt_inspect_selective_decrypt_and_wrong_password_reject() {
    let budget = SecurityBudget::strict_default();
    let entries = vec![
        (
            "Index/Document.iwa".to_string(),
            b"iwa-document-bytes".to_vec(),
        ),
        (
            "Index/Metadata.iwa".to_string(),
            b"iwa-metadata-bytes".to_vec(),
        ),
        ("preview.jpg".to_string(), b"jpeg-passthrough".to_vec()),
    ];
    assert!(is_cleartext_passthrough_member("Metadata/Properties.plist"));
    assert!(is_cleartext_passthrough_member(".iwpv2"));
    assert!(!is_cleartext_passthrough_member("Index/Document.iwa"));

    let seed = [0x5Au8; 32];
    let enc =
        encrypt_zip_entries_seeded(&entries, "secret-pass", Some("hint"), 512, &seed, &budget)
            .unwrap();
    let summary = inspect_encrypted_zip_entries(&enc).unwrap().unwrap();
    assert_eq!(summary.pbkdf2_iterations, 512);
    assert!(summary.encrypted_members.len() >= 2);
    assert_eq!(summary.password_hint.as_deref(), Some("hint"));

    let (all_plain, stats_all) = decrypt_zip_entries_all(&enc, "secret-pass", &budget).unwrap();
    assert!(stats_all.decrypted_members >= 2);
    assert!(all_plain
        .iter()
        .any(|(k, v)| k == "Index/Document.iwa" && v == b"iwa-document-bytes"));

    let (sel_plain, stats_sel) =
        decrypt_zip_entries_selective(&enc, "secret-pass", &budget, |name| {
            name == "Index/Document.iwa"
        })
        .unwrap();
    assert_eq!(stats_sel.decrypted_members, 1);
    assert!(sel_plain.iter().any(|(k, _)| k == "Index/Document.iwa"));

    let err = decrypt_zip_entries_all(&enc, "wrong-pass", &budget).unwrap_err();
    assert_eq!(err.code(), "PGX2-C002");

    let mut tight = SecurityBudget::strict_default();
    tight = tight.with_max_pbkdf2_iterations(100);
    let berr = decrypt_zip_entries_all(&enc, "secret-pass", &tight).unwrap_err();
    assert_eq!(berr.code(), "PGX2-C009");
}

#[test]
fn iwpv2_member_ciphertext_tamper_fails_hmac_verification_closed() {
    let key = [0x33u8; 16];
    let seed = [0x77u8; 32];
    let password = b"member-pass";
    let enc_member = encrypt_iwpv2_member_seeded(
        &key,
        password,
        b"authenticated plaintext payload",
        "Index/Document.iwa",
        &seed,
    );
    let ok = decrypt_iwpv2_member_with_password(&key, Some(password), &enc_member).unwrap();
    assert_eq!(ok, b"authenticated plaintext payload");

    let mut tampered = enc_member.clone();
    let idx = tampered.len() - 1;
    tampered[idx] ^= 0x80;
    let err = decrypt_iwpv2_member_with_password(&key, Some(password), &tampered).unwrap_err();
    assert_eq!(err.code(), "PGX2-C010");
}

#[test]
fn hex_codec_and_error_display_are_well_formed() {
    let raw = [0x00u8, 0x0F, 0xA5, 0xFF];
    let hex = encode_hex_lower(&raw);
    assert_eq!(hex, "000fa5ff");
    assert_eq!(decode_hex(&hex).unwrap(), raw);
    assert!(decode_hex("0").is_err());
    assert!(decode_hex("ZZ").is_err());
    assert_eq!(CryptoError::EmptyPassword.code(), "PGX2-C001");
    assert!(!CryptoError::MissingVerifier.to_string().is_empty());
}
