#![no_main]
#![forbid(unsafe_code)]

//! Coverage-guided libFuzzer target for DOCX, HTML5, and EPUB 3.3 importers.

use libfuzzer_sys::fuzz_target;
use pgx2_contracts::SecurityBudget;

fuzz_target!(|data: &[u8]| {
    let budget = SecurityBudget::strict_default()
        .with_max_total_bytes(2 * 1024 * 1024)
        .with_max_entry_bytes(512 * 1024)
        .with_max_xml_nodes(8_192);
    let _ = pgx2_interop::import_docx_to_pages(data, &budget);
    let _ = pgx2_interop::import_epub3_to_pages(data, &budget);
    if let Ok(html) = std::str::from_utf8(data) {
        let _ = pgx2_interop::import_html5_to_pages(html, &budget);
    }
});
