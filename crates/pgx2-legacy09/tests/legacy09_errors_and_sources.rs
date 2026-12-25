#![forbid(unsafe_code)]

//! Integration tests for `pgx2-legacy09` error formatting (`Display`), stable error codes,
//! `std::error::Error::source` chains across `Legacy09Error`, `GzipError`, and `XmlParseError`,
//! and directory-based legacy `'09` package loading.

use pgx2_container::ContainerError;
use pgx2_contracts::SecurityBudget;
use pgx2_legacy09::{
    gunzip_bytes, open_pages09_dir, open_pages09_zip_bytes, parse_pages09_xml, GzipError,
    Legacy09Error, XmlArena, XmlParseError,
};
use pgx2_model::ModelError;
use std::error::Error;

fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let crc = pgx2_container::crc32_ieee(data);
        let len = data.len() as u32;

        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn gzip_and_xml_parse_error_sources_and_display() {
    let budget = SecurityBudget::strict_default();

    let magic_err = gunzip_bytes(b"not-a-gzip-stream-at-all", &budget).unwrap_err();
    assert_eq!(magic_err, GzipError::InvalidMagic);
    assert!(magic_err.source().is_none());
    assert!(magic_err.to_string().contains("magic"));

    let mut corrupt_deflate_gz = vec![0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0, 0, 0];
    corrupt_deflate_gz.push(0x06);
    corrupt_deflate_gz.extend_from_slice(&[0u8; 8]);
    let deflate_err = gunzip_bytes(&corrupt_deflate_gz, &budget).unwrap_err();
    assert!(matches!(deflate_err, GzipError::Deflate(_)));
    assert!(deflate_err.source().is_some());
    assert!(deflate_err.to_string().contains("deflate"));

    let eof_xml = XmlArena::parse("<sl:document><unclosed", &budget)
        .err()
        .expect("expected xml parse error");
    assert!(eof_xml.source().is_none());
    assert!(!eof_xml.to_string().is_empty());

    let mut shallow = SecurityBudget::strict_default();
    shallow = shallow.with_max_xml_depth(2);
    let budget_xml = XmlArena::parse("<a><b><c><d/></c></b></a>", &shallow)
        .err()
        .expect("expected xml budget error");
    assert!(matches!(budget_xml, XmlParseError::Budget(_)));
    assert!(budget_xml.source().is_some());
    assert!(budget_xml.to_string().contains("budget"));
}

#[test]
fn legacy09_error_display_codes_and_source_chains_for_all_variants() {
    let budget = SecurityBudget::strict_default();

    let zip_no_index = build_stored_zip(&[("other.txt", b"hello")]);
    let err_missing = open_pages09_zip_bytes(&zip_no_index, &budget).unwrap_err();
    assert_eq!(err_missing, Legacy09Error::MissingIndexXml);
    assert_eq!(err_missing.code(), "PGX2-L001");
    assert!(err_missing.to_string().contains("missing index.xml"));
    assert!(err_missing.source().is_none());

    let zip_bad_utf8 = build_stored_zip(&[("index.xml", &[0xFF, 0xFE, 0x80])]);
    let err_utf8 = open_pages09_zip_bytes(&zip_bad_utf8, &budget).unwrap_err();
    assert_eq!(err_utf8, Legacy09Error::InvalidUtf8Xml);
    assert_eq!(err_utf8.code(), "PGX2-L002");
    assert!(err_utf8.to_string().contains("invalid UTF-8"));
    assert!(err_utf8.source().is_none());

    let err_not_pages = parse_pages09_xml("<other:root/>", &budget).unwrap_err();
    assert_eq!(err_not_pages, Legacy09Error::NotPages09Document);
    assert_eq!(err_not_pages.code(), "PGX2-L003");
    assert!(err_not_pages.to_string().contains("not a legacy '09"));
    assert!(err_not_pages.source().is_none());

    let zip_bad_gz = build_stored_zip(&[("index.xml.gz", b"not-a-valid-gzip-stream")]);
    let err_gz = open_pages09_zip_bytes(&zip_bad_gz, &budget).unwrap_err();
    assert!(matches!(err_gz, Legacy09Error::Gzip(_)));
    assert_eq!(err_gz.code(), "PGX2-L004");
    assert!(err_gz.to_string().contains("gzip error"));
    assert!(err_gz.source().is_some());

    let err_xml = parse_pages09_xml("<sl:document><sf:p>", &budget).unwrap_err();
    assert!(matches!(err_xml, Legacy09Error::Xml(_)));
    assert_eq!(err_xml.code(), "PGX2-L005");
    assert!(err_xml.to_string().contains("XML parse error"));
    assert!(err_xml.source().is_some());

    let err_cont = open_pages09_zip_bytes(b"not a zip archive", &budget).unwrap_err();
    assert!(matches!(err_cont, Legacy09Error::Container(_)));
    assert_eq!(err_cont.code(), "PGX2-L006");
    assert!(err_cont.to_string().contains("container error"));
    assert!(err_cont.source().is_some());

    let err_model = Legacy09Error::Model(ModelError::NotPagesDocument);
    assert_eq!(err_model.code(), "PGX2-L007");
    assert!(err_model.to_string().contains("model error"));
    assert!(err_model.source().is_some());

    assert!(SecurityBudget::strict_default()
        .try_with_max_zip_entries(0)
        .is_err());
    let zip_two_entries = build_stored_zip(&[("a.txt", b"1"), ("b.txt", b"2")]);
    let tiny_budget = SecurityBudget::strict_default().with_max_zip_entries(1);
    let err_budget = open_pages09_zip_bytes(&zip_two_entries, &tiny_budget).unwrap_err();
    assert!(matches!(err_budget, Legacy09Error::Budget(_)));
    assert_eq!(err_budget.code(), "PGX2-L008");
    assert!(err_budget.to_string().contains("security budget violation"));
    assert!(err_budget.source().is_some());

    let err_io = Legacy09Error::Io("synthetic read failure".to_string());
    assert_eq!(err_io.code(), "PGX2-L009");
    assert!(err_io.to_string().contains("I/O error"));
    assert!(err_io.source().is_none());

    let err_cont_direct = Legacy09Error::Container(ContainerError::InvalidZipSignature);
    assert!(err_cont_direct.source().is_some());

    let empty_dir =
        std::env::temp_dir().join(format!("pgx2_legacy09_empty_dir_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty_dir);
    std::fs::create_dir_all(&empty_dir).expect("create empty dir");
    let err_dir = open_pages09_dir(&empty_dir, &budget).unwrap_err();
    assert_eq!(err_dir, Legacy09Error::MissingIndexXml);
    let _ = std::fs::remove_dir_all(&empty_dir);
}
