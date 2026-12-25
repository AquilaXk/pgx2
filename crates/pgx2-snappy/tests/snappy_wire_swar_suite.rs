#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-snappy`: SWAR overlapping backref copies (1/2/4/8-byte periods),
//! multi-chunk IWA framing, incompressible streams, and adversarial fail-closed guards.

use pgx2_snappy::{
    compress_iwa_chunks, compress_raw, decompress_iwa_chunks, decompress_raw, inspect_iwa_stream,
    peek_raw_uncompressed_len, read_varint_u32, write_varint_u32, SnappyError,
    DEFAULT_MAX_STREAM_BYTES, IWA_MAX_UNCOMPRESSED_CHUNK,
};

#[test]
fn swar_backref_periods_1_2_3_4_8_and_large_payloads_roundtrip() {
    let patterns: Vec<Vec<u8>> = vec![
        vec![0xAA; 16_384],
        b"AB".repeat(8_192),
        b"XYZ".repeat(5_461),
        b"PGX2".repeat(4_096),
        b"12345678".repeat(2_048),
        b"CleanRoomApplePagesEngine2026!".repeat(4_000),
        Vec::new(),
        vec![42u8],
        (0..200_000usize)
            .map(|i| ((i.wrapping_mul(2654435761) >> 24) & 0xFF) as u8)
            .collect(),
    ];

    for (idx, payload) in patterns.iter().enumerate() {
        let raw_comp = compress_raw(payload);
        assert_eq!(peek_raw_uncompressed_len(&raw_comp).unwrap(), payload.len());
        let raw_dec = decompress_raw(&raw_comp, DEFAULT_MAX_STREAM_BYTES).unwrap();
        assert_eq!(&raw_dec, payload, "raw snappy mismatch on pattern {}", idx);

        let iwa_comp = compress_iwa_chunks(payload);
        let stats = inspect_iwa_stream(&iwa_comp, DEFAULT_MAX_STREAM_BYTES).unwrap();
        assert_eq!(stats.uncompressed_bytes, payload.len());
        assert_eq!(stats.compressed_bytes, iwa_comp.len());
        if payload.len() > IWA_MAX_UNCOMPRESSED_CHUNK {
            assert!(stats.chunk_count >= 2);
        }
        let iwa_dec = decompress_iwa_chunks(&iwa_comp, DEFAULT_MAX_STREAM_BYTES).unwrap();
        assert_eq!(&iwa_dec, payload, "IWA chunk mismatch on pattern {}", idx);
    }
}

#[test]
fn varint_boundary_and_overflow_checks() {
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
        let mut pos = 0usize;
        assert_eq!(read_varint_u32(&buf, &mut pos).unwrap(), v);
        assert_eq!(pos, buf.len());
    }

    let overflow_varint = [0x80u8, 0x80, 0x80, 0x80, 0x10];
    let mut pos = 0usize;
    assert_eq!(
        read_varint_u32(&overflow_varint, &mut pos).unwrap_err(),
        SnappyError::VarintOverflow
    );

    let truncated = [0x80u8, 0x80];
    let mut pos2 = 0usize;
    assert_eq!(
        read_varint_u32(&truncated, &mut pos2).unwrap_err(),
        SnappyError::UnexpectedEof
    );
}

#[test]
fn adversarial_snappy_bomb_and_corrupt_streams_fail_closed() {
    let bomb_raw = [0x80u8, 0x80, 0x80, 0x40];
    assert!(matches!(
        decompress_raw(&bomb_raw, 1024),
        Err(SnappyError::DecompressedLimitExceeded { .. })
    ));

    let bad_offset = [0x04u8, 0x00, b'A', 0x01, 0x05];
    assert!(matches!(
        decompress_raw(&bad_offset, 1024),
        Err(SnappyError::InvalidCopyOffset { .. })
    ));

    let zero_offset = [0x04u8, 0x00, b'A', 0x01, 0x00];
    assert!(matches!(
        decompress_raw(&zero_offset, 1024),
        Err(SnappyError::InvalidCopyOffset { .. })
    ));

    let bad_chunk_type = [0xFFu8, 0x01, 0x00, 0x00, 0x00];
    assert_eq!(
        decompress_iwa_chunks(&bad_chunk_type, 1024).unwrap_err(),
        SnappyError::InvalidIwaChunkType(0xFF)
    );

    let oob_chunk = [0x00u8, 0x50, 0x00, 0x00, 0x01, 0x02];
    assert!(matches!(
        decompress_iwa_chunks(&oob_chunk, 1024),
        Err(SnappyError::ChunkLengthOutOfBounds { .. })
    ));

    let huge = vec![b'Z'; 4096];
    let comp = compress_iwa_chunks(&huge);
    assert!(matches!(
        decompress_iwa_chunks(&comp, 1024),
        Err(SnappyError::DecompressedLimitExceeded { .. })
    ));
}
