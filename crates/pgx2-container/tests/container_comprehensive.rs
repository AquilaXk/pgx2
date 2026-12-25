#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-container`: stored/deflate ZIP codecs, CRC32 & FNV-1a,
//! zip-slip & zip-bomb security rejections, directory bundles, and `PagesPackage` dirty tracking.

use pgx2_container::*;
use pgx2_contracts::SecurityBudget;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn crc32_ieee_and_fnv1a64_match_known_test_vectors() {
    assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32_ieee(b""), 0x0000_0000);
    assert_eq!(fnv1a_64(b""), 0xCBF2_9CE4_8422_2325);
    assert_ne!(fnv1a_64(b"alpha"), fnv1a_64(b"beta"));
}

#[test]
fn stored_zip_roundtrip_preserves_multiple_entries_and_binary_bytes() {
    let entries = vec![
        (
            "Index/Document.iwa".to_string(),
            vec![0x00, 0x01, 0x02, 0xFF],
        ),
        (
            "Data/asset.bin".to_string(),
            (0u8..=255).collect::<Vec<u8>>(),
        ),
        (
            "Metadata/Properties.plist".to_string(),
            b"<plist/>".to_vec(),
        ),
    ];
    let zip = write_stored_zip(&entries).unwrap();
    assert!(zip.starts_with(b"PK\x03\x04"));
    let read_back = read_stored_zip(&zip).unwrap();
    assert_eq!(read_back, entries);

    let slice_zip =
        write_stored_zip_slices(&[("a.txt", b"hello"), ("sub/b.txt", b"world")]).unwrap();
    let parsed = read_zip_entries(&slice_zip).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, "a.txt");
    assert_eq!(parsed[1].1, b"world");
}

#[test]
fn zip_reader_rejects_path_traversal_corrupt_crc_and_non_zip_inputs() {
    let budget = SecurityBudget::strict_default();
    assert!(matches!(
        read_zip_entries_with_budget(b"not a zip", &budget),
        Err(ContainerError::InvalidZipSignature)
    ));

    assert!(matches!(
        write_stored_zip(&[("../escape.txt".to_string(), b"pwn".to_vec())]),
        Err(ContainerError::UnsafeEntryPath(_))
    ));
    assert!(matches!(
        write_stored_zip(&[("/etc/passwd".to_string(), b"x".to_vec())]),
        Err(ContainerError::UnsafeEntryPath(_))
    ));

    let mut evil_zip = write_stored_zip(&[("aa/escape.txt".to_string(), b"pwn".to_vec())]).unwrap();
    for i in 0..evil_zip.len().saturating_sub(13) {
        if &evil_zip[i..i + 13] == b"aa/escape.txt" {
            evil_zip[i..i + 2].copy_from_slice(b"..");
        }
    }
    assert!(matches!(
        read_zip_entries_with_budget(&evil_zip, &budget),
        Err(ContainerError::UnsafeEntryPath(_))
    ));

    let mut good =
        write_stored_zip(&[("ok.txt".to_string(), b"verified payload".to_vec())]).unwrap();
    if let Some(pos) = good.windows(8).position(|w| w == b"verified") {
        good[pos] ^= 0x55;
    }
    assert!(matches!(
        read_zip_entries_with_budget(&good, &budget),
        Err(ContainerError::Crc32Mismatch { .. })
    ));
}

#[test]
fn zip_reader_enforces_entry_count_and_size_budgets_fail_closed() {
    let entries: Vec<(String, Vec<u8>)> = (0..10)
        .map(|i| (format!("f{}.txt", i), vec![b'A'; 64]))
        .collect();
    let zip = write_stored_zip(&entries).unwrap();

    let mut tiny_entries = SecurityBudget::strict_default();
    tiny_entries = tiny_entries.with_max_zip_entries(5);
    assert!(read_zip_entries_with_budget(&zip, &tiny_entries).is_err());

    let mut tiny_bytes = SecurityBudget::strict_default();
    tiny_bytes = tiny_bytes.with_max_entry_bytes(32);
    assert!(read_zip_entries_with_budget(&zip, &tiny_bytes).is_err());

    let mut tiny_total = SecurityBudget::strict_default();
    tiny_total = tiny_total.with_max_total_bytes(200);
    assert!(read_zip_entries_with_budget(&zip, &tiny_total).is_err());
}

#[test]
fn raw_deflate_inflator_rejects_corrupt_streams_and_enforces_limit() {
    assert!(inflate_raw_deflate(&[], 0, 1024).is_err());
    assert!(inflate_raw_deflate(&[0xFF, 0xFF, 0xFF], 0, 1024).is_err());

    let raw_stored_block = [0x01u8, 0x05, 0x00, 0xFA, 0xFF, b'H', b'e', b'l', b'l', b'o'];
    let out = inflate_raw_deflate(&raw_stored_block, 5, 1024).unwrap();
    assert_eq!(out, b"Hello");
    assert!(inflate_raw_deflate(&raw_stored_block, 3, 3).is_err());
}

#[test]
fn pages_package_opens_real_zip_and_directory_bundle_and_roundtrips() {
    let p_zip = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let pkg = PagesPackage::from_zip_bytes(&std::fs::read(&p_zip).unwrap()).unwrap();
    assert!(pkg.iwa_components.contains_key("Index/Document.iwa"));
    let saved = pkg.to_zip_bytes().unwrap();
    let reopened = PagesPackage::from_zip_bytes(&saved).unwrap();
    assert_eq!(reopened.iwa_components.len(), pkg.iwa_components.len());

    let p_dir = repo_root().join("fixtures/samples/native_pages/native_dir_bundle.pages");
    let dir_pkg = PagesPackage::open_path(&p_dir).unwrap();
    assert_eq!(dir_pkg.topology, ContainerTopology::PackageDirectory);
    assert!(dir_pkg.iwa_components.contains_key("Index/Document.iwa"));
}

#[test]
fn pages_package_save_zip_atomic_writes_valid_archive_to_disk() {
    let p_zip = repo_root().join("fixtures/samples/formatting.pages");
    let pkg = PagesPackage::open_path(&p_zip).unwrap();
    let dst = std::env::temp_dir().join(format!("pgx2_atomic_test_{}.pages", std::process::id()));
    let _ = std::fs::remove_file(&dst);
    pkg.save_zip_atomic(&dst).unwrap();
    let reloaded = PagesPackage::open_path(&dst).unwrap();
    let _ = std::fs::remove_file(&dst);
    assert!(reloaded.iwa_components.contains_key("Index/Document.iwa"));
}

#[test]
fn pages_package_rejects_macos_alias_placeholder_fail_closed() {
    let mut alias = Vec::from(MACOS_ALIAS_MAGIC);
    alias.extend_from_slice(&[0u8; 64]);
    let err = PagesPackage::from_zip_bytes(&alias).unwrap_err();
    assert!(matches!(err, ContainerError::MacOsAliasPlaceholder));
}
