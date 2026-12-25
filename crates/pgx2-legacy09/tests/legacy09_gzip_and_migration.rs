#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-legacy09`: SWAR DEFLATE/gzip compression & corruption rejection,
//! real legacy `'09` XML `.pages` fixtures from the permissive upstream corpus,
//! bidirectional Pages '09 <-> modern IWA migration, and XML security budget guards.

use pgx2_contracts::SecurityBudget;
use pgx2_legacy09::{
    export_iwa_to_pages09, gunzip_bytes, gzip_compress_bytes, migrate_pages09_to_iwa,
    open_pages09_zip_bytes, parse_pages09_xml, write_pages09_zip_bytes,
};
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn real_pages09_fixtures_parse_migrate_and_roundtrip_to_pages09() {
    let root = repo_root();
    let budget = SecurityBudget::strict_default();
    let fixtures = [
        "fixtures/samples/apache_tika/testPages.pages",
        "fixtures/samples/apache_tika/testPagesComments.pages",
        "fixtures/samples/apache_tika/testPagesHeadersFootersFootnotes.pages",
        "fixtures/samples/apache_tika/testPagesLayout.pages",
        "fixtures/samples/native_pages/native_wp_legacy09.pages",
    ];

    for rel in fixtures {
        let bytes = fs::read(root.join(rel)).unwrap_or_else(|e| panic!("read {}: {}", rel, e));
        let doc09 = open_pages09_zip_bytes(&bytes, &budget)
            .unwrap_or_else(|e| panic!("parse Pages '09 {}: {}", rel, e));
        assert!(doc09.print_info.page_width_pt > 100.0 && doc09.print_info.page_height_pt > 100.0);

        let mut iwa_doc = migrate_pages09_to_iwa(&doc09)
            .unwrap_or_else(|e| panic!("migrate {} to IWA: {}", rel, e));
        let iwa_text = iwa_doc
            .body_text_and_runs()
            .map(|t| t.0)
            .unwrap_or_default();

        let re_doc09 = export_iwa_to_pages09(&mut iwa_doc)
            .unwrap_or_else(|e| panic!("export {} back to Pages '09: {}", rel, e));
        let re_zip = write_pages09_zip_bytes(&re_doc09, true).unwrap();
        let reopened = open_pages09_zip_bytes(&re_zip, &budget).unwrap();
        let reopened_iwa = migrate_pages09_to_iwa(&reopened).unwrap();
        if !iwa_text.trim().is_empty() {
            assert!(!reopened_iwa
                .body_text_and_runs()
                .map(|t| t.0)
                .unwrap_or_default()
                .trim()
                .is_empty());
        }
    }
}

#[test]
fn gzip_crc_mismatch_bomb_and_xml_nesting_fail_closed() {
    let budget = SecurityBudget::strict_default();
    let payload = "Pages '09 pure-Rust gzip roundtrip payload 한글 테스트!"
        .as_bytes()
        .repeat(200);
    let gz = gzip_compress_bytes(&payload);
    assert_eq!(gunzip_bytes(&gz, &budget).unwrap(), payload);

    let mut bad_crc = gz.clone();
    let n = bad_crc.len();
    bad_crc[n - 6] ^= 0xFF;
    assert!(gunzip_bytes(&bad_crc, &budget).is_err());

    let mut bad_isize = gz.clone();
    bad_isize[n - 1] ^= 0x01;
    assert!(gunzip_bytes(&bad_isize, &budget).is_err());

    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_entry_bytes(512);
    assert!(gunzip_bytes(&gz, &tiny).is_err());

    assert!(gunzip_bytes(&[0x00, 0x00, 0x00], &budget).is_err());

    let mut shallow = SecurityBudget::strict_default();
    shallow = shallow.with_max_xml_depth(12);
    let deep_xml = format!(
        "<sl:document>{}x{}</sl:document>",
        "<sf:p>".repeat(40),
        "</sf:p>".repeat(40)
    );
    assert!(parse_pages09_xml(&deep_xml, &shallow).is_err());
}
