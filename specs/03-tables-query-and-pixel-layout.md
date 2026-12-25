# Spec 03: TST V5 Bit-Packed Tables, Cost-Based Query Planner & Pixel-Grid OpenType Layout

## 1. TST V5 Table Object Graph (`6000` / `6001` / `6002` / `6005`)
- `TSWP.StorageArchive.#3` embeds `U+FFFC` at the table anchor UTF-16 offset; `#9 table_attachment` points to `TSWP.DrawableAttachmentArchive` (`2003`), whose `#1 drawable` references `TST.TableInfoArchive` (`6000`).
- `TST.TableInfoArchive` (`6000`): `#1 super` (`TSD.DrawableArchive`), `#2 table_model` (`TSP.Reference` -> `6001`).
- `TST.TableModelArchive` (`6001`):
  - `#1 table_id` (string UUID), `#4 base_data_store` (`TST.DataStore`), `#6 number_of_rows` (`u32`), `#7 number_of_columns` (`u32`), `#8 table_name` (string), `#9 number_of_header_rows` (`u32`), `#10 number_of_header_columns` (`u32`), `#11 number_of_footer_rows` (`u32`), `#12 repeating_header_rows_enabled` (`bool`), `#16 default_row_height` (`f64`), `#17 default_column_width` (`f64`).
- `TST.DataStore`: `#3 tiles` (`TileStorage` referencing `TST.Tile` `6002`), `#4 string_table` (`TSP.Reference` -> `TST.TableDataList` `6005`), `#14 storage_version_pre_bnc` (`4`).
- `TST.Tile` (`6002`): `#1 max_column` (`u32`), `#2 max_row` (`u32`), `#3 num_cells` (`u32`), `#4 num_rows` (`u32`), `#5 row_infos` (repeated `TST.TileRowInfo`), `#6 storage_version` (`5`).
- `TST.TileRowInfo`:
  - `#1 tile_row_index` (`u32`), `#2 cell_count` (`u32`), `#5 storage_version` (`5`), `#6 cell_storage_buffer` (packed V5 binary cell records), `#7 cell_offsets` (510-byte array of 255 little-endian `u16` byte offsets; `0xFFFF` marks an empty column slot).
  - Clean-room V5 cell record wire format inside `cell_storage_buffer`:
    - `+0`: `u8` packed flags (`bits[2:0]` cell kind: `0`=Empty, `1`=StringInternId, `2`=NumberF64, `3`=Bool; `bits[4:3]` horizontal alignment: `0`=Auto/Left, `1`=Center, `2`=Right; `bit[5]` has_span; `bit[6]` bold_emphasis; `bit[7]` shaded_bg).
    - `+1`: `u8` reserved / format flags.
    - `+2..+6` (optional if `has_span` bit 5 set): `u16` LE `row_span`, `u16` LE `col_span`.
    - Payload by kind: `StringInternId` -> `u32` LE key into `TST.TableDataList` (`6005`); `NumberF64` -> `f64` IEEE-754 LE (`8B`); `Bool` -> `u8` (`0` or `1`).

## 2. Low-Level Bit & Register Algorithms
- **CRC-32 Slice-by-4**: 4x256 `u32` lookup matrix processing 4 bytes per clock-pipelined iteration without inner bit branches.
- **Snappy 64-Bit SWAR Match Extension**: Compare 8 bytes at once via `(u64_a ^ u64_b).trailing_zeros() >> 3` on little-endian registers, paired with 16K `u32` L1-resident hash slots and adaptive literal skip-step `1 + ((pos - anchor) >> 5)`.
- **Columnar TLV Bitmask Projection**: `u128` field bitmask (`1u128 << field_no`) advances wire cursor past unselected tags without heap allocation.
- **Succinct 64-Bit Rank/Select `BitRankUtfIndex`**: 24-byte header per 64 UTF-8 bytes (`prefix_utf16: u32`, `prefix_chars: u32`, `lead_mask: u64`, `surrogate_mask: u64`) answering `to_utf16` in O(1) via hardware `POPCNT` (`u64::count_ones()`) and `to_utf8` in O(log(N/64)) + `TZCNT` (`u64::trailing_zeros()`).

## 3. Cost-Based Query Optimizer (`pgx2-query`)
- Maintains `CatalogStats` and per-block `BlockZoneMap` (`utf16_min..utf16_max`, `y_top_px..y_bottom_px`, `fingerprint_64`).
- Applies rule rewrites (`ComponentPruning`, `ColumnarProjectionPushdown`, `ZoneMapRangePruning`, `MutationIntervalFusion`) before cost-based selection between `SparseDirtyBitScan` (selectivity <= 0.22) vs `VectorizedFullScan` and `DeltaYShiftPagination` vs `CascadePageSplit`.

## 4. OpenType SFNT/TTC Metric Parser & Pixel-Grid Coordinates (`pgx2-layout`)
- Parses big-endian OpenType/TrueType `.ttf`/`.otf`/`.ttc` (`ttcf`, `name`, `head`, `hhea`, `OS/2`, `maxp`, `hmtx`, `cmap` Format 4 & 12) directly in safe Rust to compute exact glyph advance widths in `Q26.6` (`1/64 pt`).
- Maps `Q26.6` points to integer pixel grids at `72`, `96`, `144`, and `300` PPI, snapping `1px` borders/rules to `+0.5px` device centers and distributing justified word-space slack with Bresenham integer error diffusion (`0 px` cumulative line drift).
