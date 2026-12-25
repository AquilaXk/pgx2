# Spec 07: Pure-Rust Image Codecs (`pgx2-image`) & `TSDrawables` Vector / Contour-Wrap Engine (`pgx2-drawable`)

## 1. Scope & Clean-Room Provenance

This specification defines Wave 3 (`v0.7.0`, ABI `0x0007_0000`) of the `pgx2` headless Apple Pages engine. All codecs, data structures, and geometric algorithms are derived strictly from public specifications:
- W3C PNG Specification (ISO/IEC 15948), RFC 1950 (`zlib` + Adler-32), and RFC 1951 (`DEFLATE`).
- ITU-T T.81 / ISO/IEC 10918-1 (JPEG Baseline `SOF0`, Extended `SOF1`, Progressive `SOF2`, `DRI`/`RSTm` restart intervals), JFIF 1.02, and CIPA DC-008 EXIF 2.32 TIFF IFD orientation tags.
- Adobe TIFF Revision 6.0 (`II`/`MM` IFD, PackBits `32773`, LZW `5`, Zlib/Deflate `8`/`32946`, Predictor `317`).
- CompuServe GIF87a and GIF89a Specifications (Graphic Control Extension, variable-width LZW, 4-pass interlace, frame disposal).
- Public Apple `iWork Programming Guide` (`sf:image-media`, `sf:drawable-shape`, `sf:bezier-path`, `sf:point-path`, `sf:scalar-path`, `sf:callout2-path`, `sf:connection-line`, `sf:group`) and empirical header/archive observation of the 6 MIT-licensed `.pages` sample fixtures in `fixtures/samples/`.

Constraints:
- `#![forbid(unsafe_code)]` in every `.rs` file.
- Zero third-party crates (`Zero-3P`).
- Zero `.proto` schemas and zero comments (`//` or `/*`) in `.rs` files (`pgx2-cli verify-cleanroom .`).

## 2. Empirical Findings Across the 6 Real `.pages` Sample Fixtures

Direct binary inspection of all 6 real `.pages` archives (`emoji.pages`, `formatting.pages`, `iwaread_go-magnetar.pages`, `kitchen-sink.pages`, `sample-content.pages`, `swifttext_Sample.pages`) established:
1. Every archive contains 3 Apple CoreGraphics-encoded JPEG assets (`preview.jpg` at `724 x 1024`, `preview-web.jpg` at `159 x 225`, and `preview-micro.jpg` at `38 x 54`; 18 real JPEGs total).
2. All 18 real JPEGs use `SOF0` 8-bit 3-component `YCbCr` `4:2:0` (`Y = 2x2`, `Cb = 1x1`, `Cr = 1x1`), `APP0` (JFIF), `APP1` (EXIF/XMP), `APP2` (ICC profile), `APP13` (IPTC), four `DHT` tables, two `DQT` tables, and **`0xFFDD` (`DRI`) with `restart_interval = 46` MCUs** (one MCU row per `RST0..RST7` marker). Clean-room JPEG entropy decoding must reset DC predictors and byte-align on `0xFFD0..0xFFD7` while unstuffing `0xFF00`.
3. Embedded document media assets live under `Data/<filename>` and are indexed in `Index/Metadata.iwa` (`MSG_PACKAGE_METADATA = 11006`, field `#4` `TSP.DataInfo`: `#1` identifier, `#2` 20-byte digest, `#3` filename) and referenced by `TSD.ImageArchive` (`MSG_IMAGE = 3005`).

## 3. Low-Level Bit, SIMD-Style SWAR & Query Optimizer Designs

1. **O(1) Header-Only `ImageHeader` Probe & `MediaHeaderLazyMetadataScan`**:
   - `probe_image_header` extracts format, pixel width/height, bit depth, color model, alpha presence, physical DPI, and EXIF orientation (`1..8`) in `< 1 us` with zero pixel buffer allocation.
   - `pgx2-query` uses `MediaHeaderLazyMetadataScan` during pagination and metadata inspection to skip full entropy decompression (`IDCT`, `inflate`, `LZW`) for off-viewport or layout-only queries, enforcing `SecurityBudget` pixel count ceilings (`PGX2-B009`) before allocation.
2. **Fixed-Point `Q14` YCbCr Conversion & 32-Bit Integer Loeffler 2D IDCT/FDCT**:
   - JPEG `8 x 8` transform uses deterministic 1D row-then-column integer butterflies with pre-scaled dequantization multipliers and branchless `clamp_u8`, eliminating floating-point rounding drift across architectures.
3. **Word-Packed 64-Bit `AlphaMaskBitGrid` (`[u64]`)**:
   - Packs foreground opacity (`alpha >= threshold`) at 1 bit per pixel (`64` horizontal pixels per `u64` word).
   - Scanline left/right non-transparent bounds resolve via `trailing_zeros()` (`TZCNT`) and `leading_zeros()` (`LZCNT`), 2D morphological margin dilation executes via 64-bit word shifts/ORs, and Moore-Neighbor marching-squares + Ramer-Douglas-Peucker (`Q26.6`) extracts compact wrap polygons.
4. **256-Band Non-Convex `ContourWrapBitGrid`**:
   - Extends `[u64; 4]` 256-band vertical occupancy filtering (`or_summary == 0` 1-cycle fast exit) with pre-sliced horizontal `Q26.6` chord intervals `(x_left_q26, x_right_q26)` per band across arbitrary rotated polygons, flattened cubic Beziers, 24 parametric `TSD` preset shapes, and PNG alpha silhouettes.
   - Supports `WrapType` (`NoneOverlay`, `AroundBoundingBox`, `AroundContour`, `AroundAlphaChannel`, `AboveAndBelow`) and `WrapSide` (`BothSides`, `LeftOnly`, `RightOnly`, `LargestArea`).

## 4. `pgx2-image` Module Contracts

- `header.rs`: `ImageFormat`, `ColorModel`, `ExifOrientation`, `PhysicalDpi`, `ImageHeader`, `ImageError`, `probe_image_header`.
- `zlib.rs`: `adler32_fast`, RFC 1950 `zlib_decompress` / `zlib_compress`, 9-bit fast-LUT `DEFLATE` decoder and LZ77 + fixed/dynamic Huffman encoder.
- `png.rs`: Full W3C PNG decoder (color types `0, 2, 3, 4, 6`; depths `1, 2, 4, 8, 16`; `PLTE`/`tRNS`/`pHYs`/`eXIF`; Adam7 interlace; Paeth reconstruction) and adaptive-filter PNG encoder.
- `jpeg.rs`: ITU-T T.81 Baseline (`SOF0`), Extended (`SOF1`), and Progressive (`SOF2`) decoder (`DRI`/`RST0..7`, integer Loeffler IDCT, `4:4:4`/`4:2:2`/`4:2:0`/`4:4:0`/Grayscale/CMYK) and Baseline JPEG encoder.
- `tiff.rs`: `II`/`MM` TIFF 6.0 IFD reader & writer (Uncompressed, PackBits, MSB LZW, Deflate, Predictor `2`, strips & tiles).
- `gif.rs`: `GIF87a`/`GIF89a` LSB LZW decoder & encoder, multi-frame disposal compositor, transparency & 4-pass interlace.
- `exif.rs`: TIFF/EXIF IFD tag reader (Orientation, XResolution/YResolution, PixelXDimension/PixelYDimension) and lossless 8-way pixel orientation normalizer.
- `resample.rs`: Box, Bilinear, and integer Lanczos-2 resampler, sub-rect cropper, and aspect-fit calculator.
- `alpha_mask.rs`: 64-bit `AlphaMaskBitGrid`, word-parallel morphological dilation, marching-squares boundary tracer, and RDP `Q26.6` polygon simplifier.
- `base64_uri.rs`: Zero-allocation chunked Base64 codec and SVG `data:image/png;base64,...` / `data:image/jpeg;base64,...` URI builder.
- `lib.rs`: Unified `RasterImage`, `decode_image`, `encode_image`, and codec registry.

## 5. `pgx2-drawable` Module Contracts

- `bezier.rs`: `PathVerb`, `BezierPath`, `CubicSegment`, de Casteljau split, exact derivative-root AABB, arc-length parameterization, adaptive flatness polyline flattener, and SVG `d` parser/formatter.
- `path_ops.rs`: `FillRule` (`NonZero`, `EvenOdd`), winding/ray-crossing hit test, polyline miter/round/bevel outward offset (`margin_pt` expansion), convex hull, and boolean clip helpers.
- `presets.rs`: `PresetShapeKind` (24 Apple Pages parametric shapes including `Star`, `RegularPolygon`, `SpeechBubbleCallout`, `ArrowSingle`, `ArrowDouble`, `Heart`, `Cloud`, `Chevron`, `DonutRing`, `BannerRibbon`, `Cylinder`, `Shield`) -> `BezierPath`.
- `style.rs`: `GradientStop`, `DrawableFill` (solid, linear/radial gradient, image fill), `DashPattern`, `ArrowheadKind`, `DrawableStroke`, `DropShadowSpec`, `ReflectionSpec`, `DrawableGraphicStyle`.
- `contour_wrap.rs`: `WrapFitMode`, `WrapSidePolicy`, `WrapSpanQ26`, `ContourObstacle`, `ContourWrapBitGrid` (`[u64; 4]` band bitmask + per-band multi-chord interval subtraction).
- `connector.rs`: `MagnetAnchor`, `ConnectorCurveKind` (`Straight`, `OrthogonalManhattan`, `CurvedCubic`), auto-routed connection path solver with arrowhead tangents.
- `node.rs`: `ImageMaskSpec`, `DrawableContent` (`VectorShape`, `RasterMedia`, `Group`, `ConnectionLine`), `DrawableNode`, Z-ordered `DrawableSceneLayer`, and IWA (`2011`, `3002..3016`) / Pages `'09` wiredescriptors.
- `svg_emit.rs`: Deterministic pixel-snapped SVG `<defs>` (gradients, clip-paths, drop shadows, markers) and `<g>` / `<path>` / `<image>` renderer.
- `lib.rs`: Public `TSDrawables` facade and hit-testing engine.
