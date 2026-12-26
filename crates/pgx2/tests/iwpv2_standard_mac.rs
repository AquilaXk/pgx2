#![forbid(unsafe_code)]

//! `.iwpv2` writes must use the member MAC that real encrypted documents carry.
//!
//! Every encrypted member of the real Pages 14.5 fixture ends with
//! `HMAC-SHA1(password, plaintext)`, where the plaintext excludes the 16-byte nonce block.
//! These tests pin that construction on the fixture itself and on freshly written archives.

use pgx2_container::read_zip_entries;
use pgx2_contracts::SecurityBudget;
use pgx2_crypto::{
    aes128_cbc_decrypt_pkcs7, decrypt_zip_entries_all, encrypt_zip_entries_seeded,
    is_cleartext_passthrough_member, Iwpv2Verifier, Sha1MidstateHmac,
};

const FIXTURE: &str = "fixtures/samples/native_pages/native_encrypted_pwd.pages";
const PASSWORD: &str = "pgx2-fixture-pass";
const FRAME_STRIDE: usize = 16 + (16 + 65_536 + 16) + 20;

fn fixture_entries() -> Vec<(String, Vec<u8>)> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw = std::fs::read(root.join(FIXTURE)).expect("read encrypted fixture");
    read_zip_entries(&raw).expect("fixture zip entries")
}

fn is_encrypted_member(name: &str) -> bool {
    !(name == ".iwpv2" || name == ".iwph" || is_cleartext_passthrough_member(name))
}

fn member_key(entries: &[(String, Vec<u8>)]) -> [u8; 16] {
    let vbytes = &entries
        .iter()
        .find(|(n, _)| n == ".iwpv2")
        .expect("verifier")
        .1;
    let verifier = Iwpv2Verifier::from_bytes(vbytes).expect("verifier bytes");
    let budget = SecurityBudget::strict_default();
    verifier.verify_password(PASSWORD, &budget).expect("key").0
}

/// Asserts that every frame of `member` ends with `HMAC-SHA1(password, frame plaintext)`.
fn assert_standard_member_mac(key: &[u8; 16], name: &str, member: &[u8]) {
    let hmac = Sha1MidstateHmac::new(PASSWORD.as_bytes());
    for frame in member.chunks(FRAME_STRIDE) {
        let mac_at = frame.len() - 20;
        let iv: [u8; 16] = frame[..16].try_into().expect("iv");
        let plain = aes128_cbc_decrypt_pkcs7(key, &iv, &frame[16..mac_at]).expect("decrypt");
        assert!(plain.len() >= 16, "{name}: frame keeps its nonce block");
        assert_eq!(
            hmac.mac_bytes(&plain[16..]).as_slice(),
            &frame[mac_at..],
            "{name}: member MAC must be HMAC-SHA1(password, plaintext)"
        );
    }
}

#[test]
fn real_fixture_members_carry_the_password_keyed_plaintext_mac() {
    let entries = fixture_entries();
    let key = member_key(&entries);
    let mut checked = 0usize;
    for (name, data) in entries.iter().filter(|(n, _)| is_encrypted_member(n)) {
        assert_standard_member_mac(&key, name, data);
        checked += 1;
    }
    assert!(checked >= 8, "fixture has at least eight encrypted members");
}

#[test]
fn reencrypting_the_real_fixture_writes_the_standard_mac_and_round_trips() {
    let budget = SecurityBudget::strict_default();
    let entries = fixture_entries();
    let (plain_entries, _) =
        decrypt_zip_entries_all(&entries, PASSWORD, &budget).expect("decrypt fixture");
    let mut large = plain_entries.clone();
    large.push((
        "Index/Tables/Tile-1.iwa".to_string(),
        (0..150_000u32).map(|i| (i % 251) as u8).collect(),
    ));

    let rewritten = encrypt_zip_entries_seeded(
        &large,
        PASSWORD,
        Some("pgx2"),
        100_000,
        &[0x5Au8; 32],
        &budget,
    )
    .expect("re-encrypt");
    let key = member_key(&rewritten);
    let mut checked = 0usize;
    for (name, data) in rewritten.iter().filter(|(n, _)| is_encrypted_member(n)) {
        assert_standard_member_mac(&key, name, data);
        checked += 1;
    }
    assert_eq!(checked, large.len() - 2);

    let (round_trip, stats) =
        decrypt_zip_entries_all(&rewritten, PASSWORD, &budget).expect("decrypt rewritten");
    assert_eq!(stats.decrypted_members, checked);
    assert_eq!(round_trip, large);
}
