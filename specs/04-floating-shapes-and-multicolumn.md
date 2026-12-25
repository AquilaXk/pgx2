# Spec 04: Floating Drawable Shapes and Multi-Column Section Layout

## 1. Scope and Clean-Room Provenance

This specification documents the empirically observed wire layout of Apple Pages 14 and 15 archives across the 6 MIT-licensed sample fixtures (`swifttext_Sample.pages`, `emoji.pages`, `formatting.pages`, `kitchen-sink.pages`, `sample-content.pages`, `iwaread_go-magnetar.pages`) for multi-column sections and floating text boxes, together with the `pgx2` v0.4.0 bit-level wrap-collision and 2D spatial query algorithms. Zero `.proto` schemas or external source files were copied.

## 2. Multi-Column Section Wire Framing

### 2.1 `TSWP.StorageArchive` (`2001`) Run Tables

In real Pages body storage archives (`type = 2001`):

- Field `#10` is `in_document` (`varint = 1`), not a run table.
- Field `#12` (`table_column_style`) encodes an `ObjectAttributeTable` mapping UTF-16 character offsets to `TSWP.ColumnStyleArchive` (`type = 2024`) object references.
- Field `#17` (`table_section`) encodes an `ObjectAttributeTable` mapping UTF-16 character offsets to `TP.SectionArchive` (`type = 10011`) object references.
- Section break characters inside body storage text (`#3`) use `U+0004` (`SECTION_BREAK_CHAR`). When followed immediately by `\n`, the next section span begins at `offset + 2` in UTF-16 code units.

### 2.2 `TSWP.ColumnStyleArchive` (`2024`) and `TSWP.ColumnsArchive`

- `#1`: `TSS.StyleArchive` (`#1` name, `#2` identifier such as `"column-style-default"`, `#3` parent reference, `#4` `is_variation`, `#5` stylesheet reference).
- `#10`: `override_count` (`varint`).
- `#11`: `TSWP.ColumnStylePropertiesArchive`:
  - `#1`: `continuous` (`bool`, balanced column flow across same-page transitions).
  - `#7`: `TSWP.ColumnsArchive`:
    - `#1` (`EqualColumnsArchive`): `#1` `count` (`varint`, `1..8`), `#2` `gap` (`f32` points).
    - `#2` (`NonEqualColumnsArchive`): `#1` `first_width` (`f32` points), `#2` repeated `GapWidthArchive` (`#1` `gap` `f32`, `#2` `width` `f32`).
  - `#13`: `column_rule` (`bool`, inter-column vertical rule indicator).

### 2.3 `TP.SectionArchive` (`10011`)

- `#17`: `inherit_previous_header_footer` (`bool`).
- `#22`: `section_start_kind` (`0` = `ContinuousSamePage`, `1` = `NextPage`, `2` = `OddPage`, `3` = `EvenPage`).
- `#26`: `name` (UTF-8 string, e.g., `"Blank"`).

## 3. Floating Text Boxes (`Drawable Shape`) Wire Framing

### 3.1 `TP.DocumentArchive` (`10000`) and `TP.FloatingDrawablesArchive` (`10010`)

- `TP.DocumentArchive.#3` references `TP.FloatingDrawablesArchive` (`type = 10010`).
- `TP.FloatingDrawablesArchive.#1` contains repeated `PageGroupArchive` messages:
  - `#1`: `page_index` (`varint`, 0-based page number).
  - `#2`: repeated foreground drawable `TSP.Reference` entries (`TSWP.ShapeInfoArchive` `2011`).
  - `#3`: repeated background drawable `TSP.Reference` entries.
- Text-anchored floating text boxes appear in `body_storage.#9` (`table_attachment`) at a `U+FFFC` marker referencing `TSWP.DrawableAttachmentArchive` (`type = 2003`), whose `#1` references `TSWP.ShapeInfoArchive` (`2011`) with `#3` (`h_offset` `f32`) and `#5` (`v_offset` `f32`).

### 3.2 `TSWP.ShapeInfoArchive` (`2011`) and `TSWP.ShapeStyleArchive` (`2025`)

- `TSWP.ShapeInfoArchive.#1` (`TSD.ShapeArchive`):
  - `#1` (`TSD.StyledDrawableArchive`):
    - `#1` (`TSD.DrawableArchive`):
      - `#1` (`TSD.GeometryArchive`): `#1` position `TSP.Point` (`x`, `y` `f32`), `#2` size `TSP.Size` (`width`, `height` `f32`), `#3` flags (`varint`).
      - `#4` (`TSD.ExteriorTextWrapArchive`): `#1` `type` (`1` = `AroundBoundingBox`, `4` = `AboveAndBelow`, `5` = `NoneOverlay`), `#2` `direction`, `#4` `margin` (`f32` points).
    - `#2`: `TSP.Reference` to `TSWP.ShapeStyleArchive` (`2025`).
  - `#3` (`TSD.PathSourceArchive`): `#3` `corner_radius` (`f32` points).
- `TSWP.ShapeInfoArchive.#2`: `TSP.Reference` to `contained_storage` (`TSWP.StorageArchive` `2001`), which holds the text box's own UTF-8 paragraphs and style run tables.
- `TSWP.ShapeStyleArchive` (`2025`):
  - `#1.#11` (`TSD.ShapeStylePropertiesArchive`): `#1` fill `TSP.Color`, `#2` stroke (`#1` `TSP.Color`, `#2` `width` `f32`), `#3` opacity, `#4` shadow (`#6` `is_enabled` `bool`).
  - `#11` (`TSWP.ShapeStylePropertiesArchive`): `#1` `vertical_alignment` (`0` = `Top`, `1` = `Middle`, `2` = `Bottom`), `#4` internal `TSWP.ColumnsArchive`, `#6` `TSWP.PaddingArchive` (`left`, `top`, `right`, `bottom` `f32`).

## 4. `FloatingWrapBitGrid` and 2D Spatial Query Optimization

- **Stack-Allocated `[u64; 4]` Vertical Occupancy Mask (`FloatingWrapBitGrid`)**: Quantizes each page's `0..1024 pt` vertical range (`0..65536` in `Q26.6`) into `256` horizontal bands of `4 pt` (`1 << 8` Q26.6 units). Pages without wrap obstacles short-circuit in a single `or_summary == 0` register check. Line placement tests band occupancy via O(1) 64-bit word masking before computing exact `Q26.6` interval subtraction across active obstacles.
- **2D Spatial Zone-Map Pruning (`SpatialGridPruningScan`)**: Extends `BlockZoneMap` with `(page_index, section_index, column_index, x_left_px, x_right_px, y_top_px, y_bottom_px)` and adds `FloatingShapeZoneMap`. `LogicalPlan::SpatialRegionQuery` prunes non-overlapping columns, pages, and floating drawables in O(blocks + shapes) integer comparisons without decoding untouched `.iwa` components.
- **Pixel-Grid Z-Order Rendering and Hit-Testing**: `svg_canvas` emits inter-column rules (`+0.5px` crisp hairlines) and body lines first, then renders foreground `FloatingShapeBox` primitives (drop shadow, `+0.5px` border, padded internal `Q26.6` lines) above body text. `SceneGraph::hit_test_target` probes `floating_hit_rects` in reverse Z-order before body `hit_rects`.
