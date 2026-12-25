#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-snappy`: varint boundaries, raw/IWA chunk framing,
//! multi-chunk >64 KiB roundtrips, overlap copy backrefs, and fail-closed decompression bombs.

use pgx2_snappy::*;

#[test]
fn varint_u32_roundtrip_covers_all_byte_lengths_and_rejects_overflow() {
    for v in [
        0u32,
        1,
        127,
        128,
        16_383,
        16_384,
        2_097_151,
        2_097_152,
        u32::MAX,
    ] {
        let mut buf = Vec::new();
        write_varint_u32(v, &mut buf);
        let mut pos = 0;
        let dec = read_varint_u32(&buf, &mut pos).unwrap();
        assert_eq!(dec, v);
        assert_eq!(pos, buf.len());
    }
    let mut pos = 0;
    assert_eq!(
        read_varint_u32(&[0x80, 0x80, 0x80, 0x80, 0x10], &mut pos),
        Err(SnappyError::VarintOverflow)
    );
    let mut pos2 = 0;
    assert_eq!(
        read_varint_u32(&[0x80], &mut pos2),
        Err(SnappyError::UnexpectedEof)
    );
}

#[test]
fn raw_snappy_handles_empty_short_incompressible_rle_and_long_backrefs() {
    let rle = vec![b'A'; 4096];
    let period3: Vec<u8> = (0..6000).map(|i| b"XYZ"[i % 3]).collect();
    let incompressible: Vec<u8> = (0u32..4096)
        .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
        .collect();
    let long_match = [
        b"Apple Pages IWA clean-room snappy match ".repeat(40),
        vec![0x7E; 128],
    ]
    .concat();

    for payload in [
        b"".as_slice(),
        b"a".as_slice(),
        b"short literal".as_slice(),
        rle.as_slice(),
        period3.as_slice(),
        incompressible.as_slice(),
        long_match.as_slice(),
    ] {
        let comp = compress_raw(payload);
        assert_eq!(peek_raw_uncompressed_len(&comp).unwrap(), payload.len());
        let plain = decompress_raw(&comp, payload.len().max(64)).unwrap();
        assert_eq!(plain, payload);
    }
}

#[test]
fn iwa_chunk_stream_splits_large_payloads_and_inspects_stats() {
    let payload: Vec<u8> = (0..180_000usize)
        .map(|i| ((i / 17) ^ (i % 251)) as u8)
        .collect();
    let framed = compress_iwa_chunks(&payload);
    let stats = inspect_iwa_stream(&framed, DEFAULT_MAX_STREAM_BYTES).unwrap();
    assert!(stats.chunk_count >= 3);
    assert_eq!(stats.uncompressed_bytes, payload.len());
    assert_eq!(stats.compressed_bytes, framed.len());

    let restored = decompress_iwa_chunks(&framed, DEFAULT_MAX_STREAM_BYTES).unwrap();
    assert_eq!(restored, payload);
}

#[test]
fn snappy_rejects_decompression_bombs_invalid_offsets_and_bad_chunk_types() {
    let mut bomb = Vec::new();
    write_varint_u32(10_000_000, &mut bomb);
    assert!(matches!(
        decompress_raw(&bomb, 4096),
        Err(SnappyError::DecompressedLimitExceeded { .. })
    ));

    let bad_copy = [0x04u8, 0x05, 0x05];
    assert!(matches!(
        decompress_raw(&bad_copy, 64),
        Err(SnappyError::InvalidCopyOffset { .. })
    ));

    let bad_chunk_type = [0xFFu8, 0x01, 0x00, 0x00, 0x00];
    assert!(matches!(
        decompress_iwa_chunks(&bad_chunk_type, 1024),
        Err(SnappyError::InvalidIwaChunkType(0xFF))
    ));

    let truncated_chunk = [IWA_CHUNK_TYPE_COMPRESSED, 0x10, 0x00, 0x00, 0x01, 0x02];
    assert!(matches!(
        decompress_iwa_chunks(&truncated_chunk, 1024),
        Err(SnappyError::ChunkLengthOutOfBounds { .. })
    ));

    let mut out = Vec::new();
    let sample = compress_raw(b"reuse output buffer");
    decompress_raw_into(&sample, 1024, &mut out).unwrap();
    assert_eq!(out, b"reuse output buffer");
}
