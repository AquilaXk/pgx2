#![no_main]
#![forbid(unsafe_code)]

//! Coverage-guided libFuzzer target for opening untrusted `.pages` ZIP/IWA archives.

use libfuzzer_sys::fuzz_target;
use pgx2::{Dpi, Editor, SecurityBudget};

fuzz_target!(|data: &[u8]| {
    let budget = SecurityBudget::strict_default()
        .with_max_total_bytes(4 * 1024 * 1024)
        .with_max_entry_bytes(1024 * 1024)
        .with_max_zip_entries(128)
        .with_max_xml_nodes(8_192)
        .with_max_image_pixels(512 * 512);
    if let Ok(mut ed) = Editor::open_bytes_with_budget(data, &budget) {
        let _ = ed.layout(Dpi::Points72);
        let _ = ed.audit_iwa_object_coverage();
        let _ = ed.save_pages_bytes();
    }
});
