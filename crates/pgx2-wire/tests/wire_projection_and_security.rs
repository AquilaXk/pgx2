#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-wire`: 1/2/10-byte varint & zigzag bijection,
//! schema-free unknown-field preservation, ColumnMask projection vs full decode,
//! DirtyBitSet, ArchiveObject IWA framing, and adversarial malformed wire fail-closed tests.

use pgx2_wire::{
    decode_projected_message, decode_zigzag_i64, encode_zigzag_i64, read_varint_u64,
    scan_archive_headers_only, write_varint_u64, ArchiveObject, ColumnMask, DirtyBitSet, ObjectId,
    RawMessage, WireError,
};

#[test]
fn varint_fast_paths_and_zigzag_bijection_across_extremes() {
    let u64_vals = [
        0u64,
        1,
        127,
        128,
        129,
        16_383,
        16_384,
        2_097_151,
        u32::MAX as u64,
        1u64 << 42,
        u64::MAX - 1,
        u64::MAX,
    ];
    for v in u64_vals {
        let mut buf = Vec::new();
        write_varint_u64(v, &mut buf);
        let mut pos = 0usize;
        assert_eq!(read_varint_u64(&buf, &mut pos).unwrap(), v);
        assert_eq!(pos, buf.len());
    }

    let i64_vals = [
        0i64,
        1,
        -1,
        2,
        -2,
        63,
        -64,
        127,
        -128,
        i32::MIN as i64,
        i32::MAX as i64,
        i64::MIN,
        i64::MAX,
    ];
    for n in i64_vals {
        let enc = encode_zigzag_i64(n);
        assert_eq!(decode_zigzag_i64(enc), n);
    }

    let mut pos = 0usize;
    let overflow = [0x80u8, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02];
    assert_eq!(
        read_varint_u64(&overflow, &mut pos).unwrap_err(),
        WireError::VarintOverflow
    );

    let mut pos2 = 0usize;
    assert_eq!(
        read_varint_u64(&[0x80, 0x80], &mut pos2).unwrap_err(),
        WireError::UnexpectedEof
    );
}

#[test]
fn schema_free_projection_matches_full_decode_and_preserves_unknown_fields() {
    let mut msg = RawMessage::default();
    msg.set_varint(1, 42);
    msg.set_f32(2, 12.5);
    msg.set_str(3, "한글과 English 원문");
    msg.set_bytes(10, vec![0xAA; 1024]);
    msg.set_bytes(25, vec![0xBB; 512]);
    msg.set_varint(44, 987_654_321);
    msg.set_bool(60, true);
    let wire = msg.encode();

    let full = RawMessage::decode(&wire).unwrap();
    assert_eq!(full.get_varint(1), Some(42));
    assert_eq!(full.get_f32(2), Some(12.5));
    assert_eq!(full.get_str(3), Ok(Some("한글과 English 원문")));
    assert_eq!(full.get_varint(44), Some(987_654_321));
    assert_eq!(full.get_bool(60), Some(true));
    assert_eq!(
        full.encode(),
        wire,
        "schema-free re-encode must preserve exact bytes"
    );

    let mask = ColumnMask::from_fields(&[1, 3, 44, 60]);
    let (proj, stats) = decode_projected_message(&wire, mask).unwrap();
    assert_eq!(proj.get_varint(1), full.get_varint(1));
    assert_eq!(proj.get_str(3), full.get_str(3));
    assert_eq!(proj.get_varint(44), full.get_varint(44));
    assert_eq!(proj.get_bool(60), full.get_bool(60));
    assert_eq!(proj.get_bytes(10), None);
    assert_eq!(proj.get_bytes(25), None);
    assert!(stats.skipped_bytes >= 1536);
}

#[test]
fn archive_object_iwa_roundtrip_header_scan_and_dirty_bitset() {
    let mut m1 = RawMessage::default();
    m1.set_str(3, "First Archive Object");
    let obj1 = ArchiveObject::new_single(ObjectId(1001), 2001, vec![1, 0, 5], m1);

    let mut m2 = RawMessage::default();
    m2.set_varint(1, 777);
    let obj2 = ArchiveObject::new_single(ObjectId(1002), 10010, vec![1, 0, 5], m2);

    let iwa = pgx2_wire::encode_iwa_objects(&[obj1.clone(), obj2.clone()]);
    let uncompressed =
        pgx2_snappy::decompress_iwa_chunks(&iwa, pgx2_snappy::DEFAULT_MAX_STREAM_BYTES).unwrap();
    let headers = scan_archive_headers_only(&uncompressed).unwrap();
    assert_eq!(headers.len(), 2);
    assert_eq!(headers[0].id, ObjectId(1001));
    assert_eq!(headers[1].id, ObjectId(1002));

    let decoded = pgx2_wire::decode_iwa_objects(&iwa).unwrap();
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].id, ObjectId(1001));
    assert_eq!(
        decoded[0].primary_message().unwrap().get_str(3),
        Ok(Some("First Archive Object"))
    );
    assert_eq!(
        decoded[1].primary_message().unwrap().get_varint(1),
        Some(777)
    );

    let mut bs = DirtyBitSet::default();
    assert!(!bs.contains(5));
    bs.insert(5);
    bs.insert(512);
    bs.insert(9_999_999);
    assert!(bs.contains(5));
    assert!(bs.contains(512));
    assert!(bs.contains(9_999_999));
    assert!(!bs.contains(513));
}

#[test]
fn adversarial_wire_payloads_fail_closed() {
    assert_eq!(
        RawMessage::decode(&[0x00, 0x01]).unwrap_err(),
        WireError::ZeroFieldNumber
    );
    assert!(matches!(
        RawMessage::decode(&[0x0E]),
        Err(WireError::InvalidWireType(6))
    ));
    assert!(matches!(
        RawMessage::decode(&[0x0F]),
        Err(WireError::InvalidWireType(7))
    ));
    assert!(matches!(
        RawMessage::decode(&[0x0C]),
        Err(WireError::UnmatchedGroupEnd(1))
    ));
    assert!(matches!(
        RawMessage::decode(&[0x0A, 0xFF, 0x01, 0x00]),
        Err(WireError::UnexpectedEof)
    ));
}
