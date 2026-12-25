#![forbid(unsafe_code)]

//! Comprehensive wire codec tests for `pgx2-wire`: ZigZag varints, fixed/length-delimited fields,
//! unknown-field preservation, projection `ColumnMask`, header scan, `DirtyBitSet`, and nesting limits.

use pgx2_snappy::decompress_iwa_chunks;
use pgx2_wire::*;

#[test]
fn zigzag_and_varint_roundtrip_cover_extremes_and_overflow_rejection() {
    for n in [
        0i64,
        -1,
        1,
        -2,
        2,
        -64,
        64,
        i32::MIN as i64,
        i32::MAX as i64,
        i64::MIN,
        i64::MAX,
    ] {
        let zz = encode_zigzag_i64(n);
        assert_eq!(decode_zigzag_i64(zz), n);
    }

    for v in [0u64, 1, 127, 128, 16383, 16384, u32::MAX as u64, u64::MAX] {
        let mut buf = Vec::new();
        write_varint_u64(v, &mut buf);
        let mut pos = 0;
        let dec = read_varint_u64(&buf, &mut pos).unwrap();
        assert_eq!(dec, v);
        assert_eq!(pos, buf.len());
    }

    let overflow_bytes = [0x80u8; 11];
    let mut pos = 0;
    assert_eq!(
        read_varint_u64(&overflow_bytes, &mut pos),
        Err(WireError::VarintOverflow)
    );
    let mut pos2 = 0;
    assert_eq!(
        read_varint_u64(&[0x80], &mut pos2),
        Err(WireError::UnexpectedEof)
    );
}

#[test]
fn raw_message_roundtrip_preserves_all_wire_types_and_unknown_fields() {
    let mut msg = RawMessage::default();
    msg.set_varint(1, 987_654_321);
    msg.set_bool(2, true);
    msg.set_f32(3, 12.75);
    msg.set_f64(4, -7.654321098765);
    msg.set_str(5, "한글 Protobuf Wire");
    msg.set_bytes(6, vec![0xDE, 0xAD, 0xBE, 0xEF]);
    msg.set_bytes(7, encode_reference(ObjectId(42_000)));
    msg.replace_repeated_bytes(
        8,
        vec![b"alpha".to_vec(), b"beta".to_vec(), b"gamma".to_vec()],
    );

    let encoded = msg.encode();
    let decoded = RawMessage::decode(&encoded).unwrap();
    assert_eq!(decoded.get_varint(1), Some(987_654_321));
    assert_eq!(decoded.get_bool(2), Some(true));
    assert!((decoded.get_f32(3).unwrap() - 12.75).abs() < 1e-6);
    assert!((decoded.get_f64(4).unwrap() - (-7.654321098765)).abs() < 1e-12);
    assert_eq!(decoded.get_str(5), Ok(Some("한글 Protobuf Wire")));
    assert_eq!(
        decoded.get_bytes(6),
        Some([0xDE, 0xAD, 0xBE, 0xEF].as_slice())
    );
    assert_eq!(
        decode_reference(decoded.get_bytes(7).unwrap()).unwrap(),
        ObjectId(42_000)
    );
    assert_eq!(decoded.get_all_bytes(8).len(), 3);

    let mut modified = decoded.clone();
    modified.remove_field(2);
    assert_eq!(modified.get_bool(2), None);
    assert_eq!(modified.get_str(5), Ok(Some("한글 Protobuf Wire")));
}

#[test]
fn column_mask_projection_skips_unwanted_fields_accurately() {
    let mut msg = RawMessage::default();
    msg.set_varint(1, 100);
    msg.set_str(3, "Projected Text");
    msg.set_bytes(5, vec![0xAA; 256]);
    msg.set_f64(12, 99.5);
    msg.set_str(40, "Excluded Tail");
    let raw = msg.encode();

    let mask = ColumnMask::from_fields(&[3, 12]);
    let (proj, stats) = decode_projected_message(&raw, mask).unwrap();
    assert_eq!(proj.get_str(3), Ok(Some("Projected Text")));
    assert_eq!(proj.get_f64(12), Some(99.5));
    assert_eq!(proj.get_varint(1), None);
    assert_eq!(proj.get_bytes(5), None);
    assert_eq!(proj.get_str(40), Ok(None));
    assert!(stats.skipped_fields >= 3);
    assert!(stats.matched_fields >= 2);
}

#[test]
fn archive_objects_iwa_encode_decode_and_header_only_scan() {
    let mut m1 = RawMessage::default();
    m1.set_str(3, "Body Storage Text");
    let obj1 = ArchiveObject::new_single(ObjectId(100), 2001, vec![1, 0, 0], m1);

    let mut m2 = RawMessage::default();
    m2.set_varint(1, 7);
    let obj2 = ArchiveObject::new_single(ObjectId(200), 2002, vec![1, 0, 0], m2);

    let iwa = encode_iwa_objects(&[obj1.clone(), obj2.clone()]);
    let decoded = decode_iwa_objects(&iwa).unwrap();
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].id, ObjectId(100));
    assert_eq!(decoded[0].primary_type(), Some(2001));
    assert_eq!(
        decoded[0].primary_message().unwrap().get_str(3),
        Ok(Some("Body Storage Text"))
    );
    assert_eq!(decoded[1].id, ObjectId(200));

    let raw_stream = decompress_iwa_chunks(&iwa, 64 * 1024).unwrap();
    let headers = scan_archive_headers_only(&raw_stream).unwrap();
    assert_eq!(headers.len(), 2);
    assert_eq!(headers[0].id, ObjectId(100));
    assert_eq!(headers[1].id, ObjectId(200));

    assert!(decode_iwa_objects_with_limit(&iwa, 8).is_err());
}

#[test]
fn wire_nesting_depth_and_malformed_tags_fail_closed() {
    let mut nested = vec![0x08u8, 0x01];
    for _ in 0..(MAX_WIRE_NESTING_DEPTH + 4) {
        let mut outer = RawMessage::default();
        outer.set_bytes(1, nested);
        nested = outer.encode();
    }
    assert!(matches!(
        validate_submessage_nesting(&nested, MAX_WIRE_NESTING_DEPTH),
        Err(WireError::SubmessageDepthExceeded)
    ));

    assert!(matches!(
        RawMessage::decode(&[0x00]),
        Err(WireError::ZeroFieldNumber)
    ));
    assert!(matches!(
        RawMessage::decode(&[0x0E]),
        Err(WireError::InvalidWireType(_))
    ));
}

#[test]
fn dirty_bitset_tracks_dense_and_sparse_object_ids() {
    let mut bs = DirtyBitSet::with_capacity_bits(1024);
    assert_eq!(bs.count_ones(), 0);
    bs.insert(1);
    bs.insert(512);
    bs.insert(MAX_DENSE_DIRTY_BITS + 42);
    assert!(bs.contains(1));
    assert!(bs.contains(512));
    assert!(bs.contains(MAX_DENSE_DIRTY_BITS + 42));
    assert!(!bs.contains(2));
    assert_eq!(bs.count_ones(), 3);
    bs.remove(512);
    assert!(!bs.contains(512));
    assert_eq!(bs.count_ones(), 2);
    bs.clear();
    assert_eq!(bs.count_ones(), 0);
}
