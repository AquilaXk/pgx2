#![no_main]
#![forbid(unsafe_code)]

//! Coverage-guided libFuzzer target for pure-Rust image codecs, HEIC/ISOBMFF, and PDF media parsing.

use libfuzzer_sys::fuzz_target;
use pgx2_contracts::SecurityBudget;

fuzz_target!(|data: &[u8]| {
    let budget = SecurityBudget::strict_default()
        .with_max_image_pixels(512 * 512)
        .with_max_image_dimension_px(1024)
        .with_max_entry_bytes(512 * 1024);
    let _ = pgx2_image::probe_image_header(data, &budget);
    let _ = pgx2_image::inspect_heif_container(data, &budget);
    let _ = pgx2_image::decode_image_with_diagnostics(data, &budget);
});
