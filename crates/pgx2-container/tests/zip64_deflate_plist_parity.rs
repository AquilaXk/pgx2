#![forbid(unsafe_code)]

//! Wave 2 parity and adversarial tests for `pgx2-container`:
//! `SecurityBudget`-bounded ZIP64 reader & writer, pure-Rust Deflate (method 8) write compression,
//! `Metadata/Properties.plist` XML sync, and fail-closed ZIP64 / zip-bomb / DTD rejections.

use pgx2_container::{
    deflate_raw_compress, inflate_raw_deflate, properties_plist_indicates_encrypted,
    read_zip_entries_with_budget, update_properties_plist_xml, write_deflated_zip_slices,
    write_zip_slices_with_options, ContainerError, DeflateError, PagesPackage,
    PropertiesPlistUpdates, ZipWriteOptions,
};
use pgx2_contracts::SecurityBudget;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn find_sig(haystack: &[u8], sig: &[u8; 4]) -> Option<usize> {
    haystack.windows(4).position(|w| w == sig)
}

#[test]
fn pure_rust_deflate_compress_roundtrips_and_shrinks_compressible_data() {
    let empty_c = deflate_raw_compress(b"");
    assert_eq!(inflate_raw_deflate(&empty_c, 0, 1024).unwrap(), b"");

    let one_c = deflate_raw_compress(b"X");
    assert_eq!(inflate_raw_deflate(&one_c, 1, 1024).unwrap(), b"X");

    let mut text = Vec::new();
    for i in 0..400 {
        text.extend_from_slice(
            format!("row-{i:04}: pure-rust-deflate-compression-test-payload\n").as_bytes(),
        );
    }
    let text_c = deflate_raw_compress(&text);
    assert!(
        text_c.len() * 3 < text.len(),
        "expected >3x compression, got {} vs {}",
        text_c.len(),
        text.len()
    );
    let text_dec = inflate_raw_deflate(&text_c, text.len(), text.len() + 64).unwrap();
    assert_eq!(text_dec, text);

    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut prng = vec![0u8; 70_000];
    for b in &mut prng {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *b = (state & 0xFF) as u8;
    }
    let prng_c = deflate_raw_compress(&prng);
    assert!(prng_c.len() <= prng.len() + 32);
    let prng_dec = inflate_raw_deflate(&prng_c, prng.len(), prng.len() + 64).unwrap();
    assert_eq!(prng_dec, prng);
}

#[test]
fn zip64_stored_and_deflated_archives_roundtrip_with_eocd64_and_extra_0001() {
    let budget = SecurityBudget::strict_default();
    let payload_a = "Hello ZIP64 world! ".repeat(200).into_bytes();
    let payload_b: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
    let payload_jpg = vec![0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0xFF, 0xD9];

    let entries: Vec<(&str, &[u8])> = vec![
        ("Index/Document.iwa", &payload_a),
        ("Data/table.bin", &payload_b),
        ("QuickLook/Thumbnail.jpg", &payload_jpg),
    ];

    for opts in [
        ZipWriteOptions::stored().with_force_zip64(true),
        ZipWriteOptions::deflated().with_force_zip64(true),
    ] {
        let z64 = write_zip_slices_with_options(&entries, opts).unwrap();
        assert!(find_sig(&z64, &[0x50, 0x4B, 0x06, 0x06]).is_some());
        assert!(find_sig(&z64, &[0x50, 0x4B, 0x06, 0x07]).is_some());
        assert!(find_sig(&z64, &[0x50, 0x4B, 0x05, 0x06]).is_some());

        let parsed = read_zip_entries_with_budget(&z64, &budget).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].0, "Index/Document.iwa");
        assert_eq!(parsed[0].1, payload_a);
        assert_eq!(parsed[1].0, "Data/table.bin");
        assert_eq!(parsed[1].1, payload_b);
        assert_eq!(parsed[2].0, "QuickLook/Thumbnail.jpg");
        assert_eq!(parsed[2].1, payload_jpg);

        let cd_pos = find_sig(&z64, &[0x50, 0x4B, 0x01, 0x02]).unwrap();
        let lfh_only = &z64[..cd_pos];
        let parsed_lfh = read_zip_entries_with_budget(lfh_only, &budget).unwrap();
        assert_eq!(parsed_lfh, parsed);
    }
}

#[test]
fn deflated_pages_package_shrinks_saved_archive_and_roundtrips_losslessly() {
    let p_zip = repo_root().join("fixtures/samples/kitchen-sink.pages");
    let orig_bytes = std::fs::read(&p_zip).unwrap();
    let pkg = PagesPackage::from_zip_bytes(&orig_bytes).unwrap();

    let stored = pkg.to_zip_bytes().unwrap();
    let compressed = pkg.to_compressed_zip_bytes().unwrap();
    assert!(
        compressed.len() < stored.len(),
        "expected compressed {} < stored {}",
        compressed.len(),
        stored.len()
    );

    let reopened = PagesPackage::from_zip_bytes(&compressed).unwrap();
    assert_eq!(reopened.iwa_components.len(), pkg.iwa_components.len());
    assert_eq!(reopened.raw_assets, pkg.raw_assets);
    for (k, slot) in &pkg.iwa_components {
        let reopened_slot = reopened.iwa_components.get(k).unwrap();
        assert_eq!(reopened_slot.to_iwa_bytes(), slot.to_iwa_bytes());
    }

    let z64_pkg = pkg
        .to_zip_bytes_with_options(None, ZipWriteOptions::deflated().with_force_zip64(true))
        .unwrap();
    let reopened_z64 = PagesPackage::from_zip_bytes(&z64_pkg).unwrap();
    assert_eq!(reopened_z64.iwa_components.len(), pkg.iwa_components.len());
}

#[test]
fn properties_plist_xml_sync_updates_preserves_keys_and_rejects_dtd_entities() {
    let budget = SecurityBudget::strict_default();

    let initial_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>customMeta</key>
	<string>keep-me</string>
	<key>pageCount</key>
	<integer>1</integer>
	<key>isMultiPage</key>
	<false/>
</dict>
</plist>"#;

    let mut updates = PropertiesPlistUpdates::with_page_count(7);
    updates.document_identifier = Some("DOC-123 & <v2>".to_string());
    updates.revision = Some("r42".to_string());
    updates.build_version_history = Some(vec!["14.2".to_string(), "14.3".to_string()]);
    updates
        .extra_strings
        .insert("generator".to_string(), "pgx2".to_string());

    let updated = update_properties_plist_xml(Some(initial_xml), &updates, &budget).unwrap();
    let xml_str = std::str::from_utf8(&updated).unwrap();
    assert!(xml_str.contains("<key>customMeta</key>\n\t<string>keep-me</string>"));
    assert!(xml_str.contains("<key>pageCount</key>\n\t<integer>7</integer>"));
    assert!(xml_str.contains("<key>isMultiPage</key>\n\t<true/>"));
    assert!(xml_str.contains("DOC-123 &amp; &lt;v2&gt;"));
    assert!(xml_str.contains("<key>buildVersionHistory</key>"));
    assert!(!properties_plist_indicates_encrypted(&updated));

    let mut pkg = PagesPackage::from_zip_bytes(
        &std::fs::read(repo_root().join("fixtures/samples/formatting.pages")).unwrap(),
    )
    .unwrap();
    pkg.sync_properties_plist(&PropertiesPlistUpdates::with_page_count(3), &budget)
        .unwrap();
    let plist_bytes = pkg.raw_assets.get("Metadata/Properties.plist").unwrap();
    let plist_str = std::str::from_utf8(plist_bytes).unwrap();
    assert!(plist_str.contains("<integer>3</integer>"));
    assert!(plist_str.contains("<key>isMultiPage</key>\n\t<true/>"));

    let dtd_bomb = b"<?xml version=\"1.0\"?><!DOCTYPE plist [<!ENTITY xxe \"boom\">]><plist><dict><key>a</key><string>&xxe;</string></dict></plist>";
    assert!(matches!(
        update_properties_plist_xml(Some(dtd_bomb), &PropertiesPlistUpdates::default(), &budget),
        Err(ContainerError::ZipLimitExceeded(_))
    ));
}

#[test]
fn adversarial_zip64_and_zip_bomb_inputs_fail_closed() {
    let budget = SecurityBudget::strict_default();

    let bomb_zeros = vec![0u8; 256 * 1024];
    let bomb_zip = write_deflated_zip_slices(&[("bomb.bin", &bomb_zeros)]).unwrap();
    assert!(matches!(
        read_zip_entries_with_budget(&bomb_zip, &budget),
        Err(ContainerError::ZipLimitExceeded(_))
    ));

    let base_z64 = write_zip_slices_with_options(
        &[("entry.txt", b"safe content payload")],
        ZipWriteOptions::stored().with_force_zip64(true),
    )
    .unwrap();

    let mut huge_count = base_z64.clone();
    let z64_off = find_sig(&huge_count, &[0x50, 0x4B, 0x06, 0x06]).unwrap();
    huge_count[z64_off + 24..z64_off + 32].copy_from_slice(&1_000_000_000u64.to_le_bytes());
    huge_count[z64_off + 32..z64_off + 40].copy_from_slice(&1_000_000_000u64.to_le_bytes());
    assert!(matches!(
        read_zip_entries_with_budget(&huge_count, &budget),
        Err(ContainerError::Budget(_))
    ));

    let mut huge_entry = base_z64.clone();
    let cd_off = find_sig(&huge_entry, &[0x50, 0x4B, 0x01, 0x02]).unwrap();
    let name_len = u16::from_le_bytes([huge_entry[cd_off + 28], huge_entry[cd_off + 29]]) as usize;
    let ex_start = cd_off + 46 + name_len;
    assert_eq!(
        &huge_entry[ex_start..ex_start + 2],
        &0x0001u16.to_le_bytes()
    );
    let ten_gib: u64 = 10 * 1024 * 1024 * 1024;
    huge_entry[ex_start + 4..ex_start + 12].copy_from_slice(&ten_gib.to_le_bytes());
    assert!(matches!(
        read_zip_entries_with_budget(&huge_entry, &budget),
        Err(ContainerError::Budget(_))
    ));

    let mut bad_locator_disks = base_z64.clone();
    let loc_off = find_sig(&bad_locator_disks, &[0x50, 0x4B, 0x06, 0x07]).unwrap();
    bad_locator_disks[loc_off + 16..loc_off + 20].copy_from_slice(&2u32.to_le_bytes());
    assert!(matches!(
        read_zip_entries_with_budget(&bad_locator_disks, &budget),
        Err(ContainerError::ZipLimitExceeded(_))
    ));

    let mut corrupt_z64_sig = base_z64.clone();
    corrupt_z64_sig[z64_off] = 0x00;
    assert!(matches!(
        read_zip_entries_with_budget(&corrupt_z64_sig, &budget),
        Err(ContainerError::InvalidZipSignature)
    ));

    let mut sentinel_no_loc =
        write_zip_slices_with_options(&[("a.txt", b"hello")], ZipWriteOptions::stored()).unwrap();
    let eocd_pos = find_sig(&sentinel_no_loc, &[0x50, 0x4B, 0x05, 0x06]).unwrap();
    sentinel_no_loc[eocd_pos + 10..eocd_pos + 12].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(matches!(
        read_zip_entries_with_budget(&sentinel_no_loc, &budget),
        Err(ContainerError::InvalidZipSignature)
    ));
}

#[test]
fn malformed_plist_repeated_unclosed_tags_fail_closed_linearly() {
    let budget = SecurityBudget::strict_default();
    let bomb = format!(
        "<?xml version=\"1.0\"?><plist><dict><key>k</key><a {0}</dict></plist>",
        "<a ".repeat(40_000)
    );
    let err = update_properties_plist_xml(
        Some(bomb.as_bytes()),
        &PropertiesPlistUpdates::default(),
        &budget,
    )
    .unwrap_err();
    assert!(matches!(err, ContainerError::InvalidZipSignature));
}

#[test]
fn lfh_fallback_counts_directory_entries_toward_max_zip_entries() {
    let budget = SecurityBudget::strict_default().with_max_zip_entries(3);
    let mut raw = Vec::new();
    for i in 0..5 {
        let name = format!("dir{}/", i);
        let nb = name.as_bytes();
        raw.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
        raw.extend_from_slice(&20u16.to_le_bytes());
        raw.extend_from_slice(&0u16.to_le_bytes());
        raw.extend_from_slice(&0u16.to_le_bytes());
        raw.extend_from_slice(&0u16.to_le_bytes());
        raw.extend_from_slice(&0u16.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        raw.extend_from_slice(&0u16.to_le_bytes());
        raw.extend_from_slice(nb);
    }
    let err = read_zip_entries_with_budget(&raw, &budget).unwrap_err();
    assert!(matches!(err, ContainerError::Budget(_)));
}

#[test]
fn deflated_zip_entry_lying_about_small_uncomp_size_stops_at_uncomp_size() {
    let budget = SecurityBudget::strict_default();
    let payload = vec![b'A'; 16_384];
    let mut zip =
        write_zip_slices_with_options(&[("bomb.txt", &payload)], ZipWriteOptions::deflated())
            .unwrap();
    let cd_off = find_sig(&zip, &[0x50, 0x4B, 0x01, 0x02]).unwrap();
    zip[22..26].copy_from_slice(&10u32.to_le_bytes());
    zip[cd_off + 24..cd_off + 28].copy_from_slice(&10u32.to_le_bytes());
    let err = read_zip_entries_with_budget(&zip, &budget).unwrap_err();
    assert!(matches!(
        err,
        ContainerError::DeflateCorrupt {
            detail: DeflateError::OutputLimitExceeded,
            ..
        }
    ));
}
