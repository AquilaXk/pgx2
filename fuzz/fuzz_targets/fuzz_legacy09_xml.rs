#![no_main]
#![forbid(unsafe_code)]

//! Coverage-guided libFuzzer target for Legacy `'09` gzip, XML arena, and archive migration.

use libfuzzer_sys::fuzz_target;
use pgx2_contracts::SecurityBudget;

fuzz_target!(|data: &[u8]| {
    let budget = SecurityBudget::strict_default()
        .with_max_total_bytes(2 * 1024 * 1024)
        .with_max_entry_bytes(512 * 1024)
        .with_max_xml_nodes(8_192)
        .with_max_xml_depth(64);
    let _ = pgx2_legacy09::open_pages09_zip_bytes(data, &budget);
    if let Ok(xml) = std::str::from_utf8(data) {
        let _ = pgx2_legacy09::parse_pages09_xml(xml, &budget);
    }
});
