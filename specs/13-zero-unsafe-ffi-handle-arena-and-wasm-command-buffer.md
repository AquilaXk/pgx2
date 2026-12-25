# Spec 13: Zero-Unsafe Generational Handle Arena C-ABI FFI & `wasm32` Command Buffer (`v0.13.0`)

## 1. Scope & Engineering Invariants
Wave 9 introduces two target-neutral host embedding crates while strictly preserving `#![forbid(unsafe_code)]`, zero external third-party crates, zero `.proto` files, and `Send + Sync` thread safety across the entire workspace:

1. `pgx2-ffi`: A zero-`unsafe` generational `u64` handle arena (`32-bit slot_index | 32-bit generation`) exposing opaque integer handles across host boundaries (Rust, Swift, Kotlin/JVM, Python ctypes, and C11 via generated `pgx2.h` declarations) without raw pointer dereferencing, use-after-free, or ABA slot aliasing.
2. `pgx2-wasm`: A deterministic `wasm32-unknown-unknown` binary draw-command buffer (`PGXW` magic, little-endian framing, FNV-1a64 frame checksums) and packetized host RPC codec translating `PageScene` primitives and dirty `64x64` `TileDirtyBitmask64` increments into compact Canvas2D / WebGPU command streams.

## 2. Generational Handle Encoding (`pgx2-ffi`)
Every external handle is a 64-bit integer:
- Bits `0..32`: zero-based arena slot index (`u32`).
- Bits `32..64`: monotonically non-zero generation counter (`u32`, wrapping from `u32::MAX` to `1`).
- Handle `0` (`PGX2_NULL_HANDLE`) is permanently invalid.
- Releasing a handle increments its slot generation and pushes the slot index onto a bounded free-list. Subsequent lookups with a stale generation fail closed with `Pgx2StatusCode::StaleGeneration` (`2`).

## 3. Binary Command Buffer Framing (`pgx2-wasm`)
Each compiled page or incremental tile delta emits a self-contained binary stream:
- Header (`24 B`): `b"PGXW"`, `version: u16 = 1`, `flags: u16`, `page_index: u32`, `width_px: u32`, `height_px: u32`, `op_count: u32`.
- Opcode records: `BeginFrame (0x01)`, `SetScissorTile (0x02)`, `ClearRectRgba (0x03)`, `FillRectRgba (0x04)`, `StrokeLineRgba (0x05)`, `BeginPath (0x06)`, `MoveTo (0x07)`, `LineTo (0x08)`, `CubicTo (0x09)`, `ClosePath (0x0A)`, `FillPathRgba (0x0B)`, `StrokePathRgba (0x0C)`, `DrawTextRunUtf8 (0x0D)`, `BlitRgbaTile (0x0E)`, `EndFrameChecksum64 (0x7F)`.
