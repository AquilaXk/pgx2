# `pgx2` Coverage-Guided Fuzzing (`cargo-fuzz`)

The `fuzz/` package is intentionally excluded from the root Cargo workspace (`exclude = ["fuzz"]`) so that the root `Cargo.lock` and all 27 workspace crates remain strictly **Zero-3P** (`0` external crates).

## Targets

- `fuzz_open_pages` — Untrusted `.pages` ZIP/IWA archives (`Editor::open_bytes_with_budget`, pagination, coverage audit, roundtrip save)
- `fuzz_snappy_iwa` — IWA Snappy (`0x00`) chunk framing and raw Snappy decompression
- `fuzz_wire_tlv` — Schema-free Protocol Buffers v2 wire decoding, nesting depth guard, and re-encoding
- `fuzz_legacy09_xml` — Legacy `'09` gzip/XML `.pages` archive parsing and `XmlArena` budgets
- `fuzz_image_media` — Pure-Rust PNG/JPEG/GIF/TIFF/BMP/HEIC/ISOBMFF/PDF media probing and decoding
- `fuzz_interop_import` — Untrusted OOXML `.docx`, HTML5, and EPUB 3.3 importers

## Seed Corpora & CI Schedule

Each target ships a minimized seed corpus under `fuzz/corpus/<target>/`:
- Push / PR (`security.yml`): replays all seeds + runs `-max_total_time=5` per target.
- Weekly schedule / `workflow_dispatch`: runs `-max_total_time=60` per target with the committed seed corpus.

## Running Locally

```bash
rustup toolchain install nightly
cargo install cargo-fuzz
cargo +nightly fuzz run fuzz_open_pages fuzz/corpus/fuzz_open_pages -- -max_total_time=60
```
