# Spec 01: `.pages` Container Topologies & `.iwa` Snappy Framing

## 1. Container Signatures & Topologies
- **macOS Alias Placeholder**: Starts with `62 6F 6F 6B 00 00 00 00 6D 61 72 6B 00 00 00 00` (`book\\0\\0\\0\\0mark\\0\\0\\0\\0`). Reject immediately with download-required error.
- **Encrypted iWork (`.iwpv2`)**: ZIP archive containing `.iwpv2` (104-byte verifier: `u16` version `2`, `u16` format `1`, `u32` PBKDF2 iterations, 16B salt, 16B AES-CBC IV, 64B check block). Reject cleanly before IWA parsing.
- **Legacy iWork '09**: Contains `index.xml` or `index.xml.gz` with no `Index/Document.iwa` and no `Index.zip`.
- **Modern Topologies**:
  1. Single-file flat ZIP (`Index/*.iwa`, `Metadata/Properties.plist`, `Data/*`).
  2. Nested `Index.zip` container (`Index.zip` stored uncompressed without Zip64).
  3. Directory bundle (`<doc>.pages/Index/*.iwa`).

## 2. Non-Standard `.iwa` Snappy Chunk Stream
- Stream identifier (`sNaPpY`) and CRC-32C checksums are **absent**.
- Each chunk header is 4 bytes: `[0x00, len_lo, len_mid, len_hi]` where `compressed_len` is a 24-bit unsigned little-endian integer.
- Uncompressed stream is segmented into chunks of at most `65,536` bytes (`64 KiB`).
- Raw Snappy block format:
  - Preamble: base-128 LE varint declaring uncompressed block byte length.
  - Tag `[1:0] == 0b00` (Literal): `val = tag >> 2`. `0..=59` -> `len = val + 1`; `60..=63` -> `val - 59` LE bytes follow encoding `len - 1`.
  - Tag `[1:0] == 0b01` (Copy-1): `len = ((tag >> 2) & 0x7) + 4` (`4..=11`), 11-bit `offset = (((tag >> 5) as usize) << 8) | next_byte`.
  - Tag `[1:0] == 0b10` (Copy-2): `len = (tag >> 2) + 1` (`1..=64`), 16-bit LE `offset`.
  - Tag `[1:0] == 0b11` (Copy-4): `len = (tag >> 2) + 1` (`1..=64`), 32-bit LE `offset`.
  - Invariant: `offset == 0` and `offset > current_out_len` are illegal; `len > offset` is legal forward byte-wise RLE replication.
