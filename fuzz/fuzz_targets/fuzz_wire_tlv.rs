#![no_main]
#![forbid(unsafe_code)]

//! Coverage-guided libFuzzer target for schema-free Protocol Buffers v2 wire decoding.

use libfuzzer_sys::fuzz_target;
use pgx2_wire::{decode_iwa_objects, validate_submessage_nesting, RawMessage, MAX_WIRE_NESTING_DEPTH};

fuzz_target!(|data: &[u8]| {
    let _ = validate_submessage_nesting(data, MAX_WIRE_NESTING_DEPTH);
    if let Ok(msg) = RawMessage::decode(data) {
        let reencoded = msg.encode();
        let _ = RawMessage::decode(&reencoded);
    }
    let _ = decode_iwa_objects(data);
});
