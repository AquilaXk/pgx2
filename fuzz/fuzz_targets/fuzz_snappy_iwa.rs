#![no_main]
#![forbid(unsafe_code)]

//! Coverage-guided libFuzzer target for IWA Snappy chunk framing and raw Snappy decompression.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = pgx2_snappy::decompress_iwa_chunks(data, 512 * 1024);
    let _ = pgx2_snappy::decompress_raw(data, 512 * 1024);
});
