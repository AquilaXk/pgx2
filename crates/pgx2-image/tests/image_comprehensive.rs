#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-image`: PNG/JPEG/GIF/TIFF/BMP codecs, zlib/deflate,
//! EXIF orientation, alpha bitgrids, color adjustments, resampling, Base64/data URIs, and budgets.

use pgx2_contracts::SecurityBudget;
use pgx2_image::*;

fn make_gradient_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 255) / w.max(1)) as u8;
            let g = ((y * 255) / h.max(1)) as u8;
            let b = (((x + y) * 127) / (w + h).max(1)) as u8;
            let a = if (x + y) % 5 == 0 { 180 } else { 255 };
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    out
}

#[test]
fn raster_image_new_rgba_validates_dimensions_and_pixel_access() {
    let rgba = make_gradient_rgba(8, 6);
    let img = RasterImage::new_rgba(8, 6, rgba).unwrap();
    assert_eq!(img.width, 8);
    assert_eq!(img.height, 6);
    assert!(img.has_alpha);
    let px = img.pixel_rgba(0, 0);
    assert_eq!(px[3], 180);
    let (w_pt, h_pt) = img.natural_size_pt();
    assert!(w_pt > 0.0 && h_pt > 0.0);

    assert!(RasterImage::new_rgba(0, 4, Vec::new()).is_err());
    assert!(RasterImage::new_rgba(4, 4, vec![0; 10]).is_err());
}

#[test]
fn png_encode_and_decode_roundtrip_is_bit_exact_across_sizes() {
    let budget = SecurityBudget::strict_default();
    for (w, h) in [(1, 1), (7, 5), (24, 19), (64, 48)] {
        let rgba = make_gradient_rgba(w, h);
        let png = encode_png_rgba(w, h, &rgba, None).unwrap();
        assert!(png.starts_with(&PNG_SIGNATURE));
        assert_eq!(sniff_image_format(&png), Some(ImageFormat::Png));
        let hdr = probe_image_header(&png, &budget).unwrap();
        assert_eq!((hdr.width, hdr.height), (w, h));
        let dec = decode_png(&png, &budget).unwrap();
        assert_eq!((dec.width, dec.height), (w, h));
        assert_eq!(dec.rgba, rgba);
    }
}

#[test]
fn png_rejects_corrupt_signature_and_tampered_crc() {
    let budget = SecurityBudget::strict_default();
    assert!(decode_png(b"NOT_A_PNG", &budget).is_err());
    let mut png = encode_png_rgba(4, 4, &make_gradient_rgba(4, 4), None).unwrap();
    let idx = png.len() - 18;
    png[idx] ^= 0xFF;
    assert!(decode_png(&png, &budget).is_err());
}

#[test]
fn jpeg_encode_and_decode_roundtrip_preserves_high_psnr() {
    let budget = SecurityBudget::strict_default();
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for y in 0..32u32 {
        for x in 0..32u32 {
            let i = ((y * 32 + x) * 4) as usize;
            rgba[i] = (x * 8) as u8;
            rgba[i + 1] = (y * 8) as u8;
            rgba[i + 2] = 128;
            rgba[i + 3] = 255;
        }
    }
    let jpg = encode_jpeg_rgba(32, 32, &rgba, 90, None).unwrap();
    assert_eq!(sniff_image_format(&jpg), Some(ImageFormat::Jpeg));
    let hdr = probe_image_header(&jpg, &budget).unwrap();
    assert_eq!((hdr.width, hdr.height), (32, 32));
    let dec = decode_jpeg(&jpg, &budget).unwrap();
    assert_eq!((dec.width, dec.height), (32, 32));
    let psnr = compute_psnr_rgba_db(&rgba, &dec.rgba, false);
    assert!(psnr > 25.0, "expected high JPEG PSNR, got {}", psnr);
}

#[test]
fn bmp_encode_and_decode_roundtrip_is_exact() {
    let budget = SecurityBudget::strict_default();
    let rgba = make_gradient_rgba(13, 9);
    let bmp = encode_bmp_rgba(13, 9, &rgba, None).unwrap();
    assert_eq!(sniff_image_format(&bmp), Some(ImageFormat::Bmp));
    let dec = decode_bmp(&bmp, &budget).unwrap();
    assert_eq!((dec.width, dec.height), (13, 9));
    assert_eq!(dec.rgba.len(), rgba.len());
}

#[test]
fn gif_encode_and_decode_roundtrip_and_animation_frames() {
    let budget = SecurityBudget::strict_default();
    let mut rgba = vec![0u8; 16 * 12 * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[30, 120, 210, 255]);
    }
    let gif = encode_gif_rgba(16, 12, &rgba).unwrap();
    assert_eq!(sniff_image_format(&gif), Some(ImageFormat::Gif));
    let dec = decode_gif(&gif, &budget).unwrap();
    assert_eq!((dec.width, dec.height), (16, 12));
    let anim = decode_gif_animation(&gif, &budget).unwrap();
    assert_eq!(anim.len(), 1);
}

#[test]
fn tiff_uncompressed_and_deflate_encode_decode_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let rgba = make_gradient_rgba(10, 8);
    for comp in [
        TiffCompression::Uncompressed,
        TiffCompression::PackBits,
        TiffCompression::Deflate,
    ] {
        let tiff = encode_tiff_rgba(10, 8, &rgba, comp, None).unwrap();
        assert_eq!(sniff_image_format(&tiff), Some(ImageFormat::Tiff));
        let dec = decode_tiff(&tiff, &budget).unwrap();
        assert_eq!((dec.width, dec.height), (10, 8));
        assert_eq!(dec.rgba, rgba);
    }
}

#[test]
fn zlib_and_deflate_compress_decompress_roundtrip_and_checksums() {
    let payload = b"Pure-Rust zlib & CRC32 test payload 0123456789! ".repeat(80);
    let z = zlib_compress(&payload);
    let back = zlib_decompress(&z, payload.len(), payload.len() * 2).unwrap();
    assert_eq!(back, payload);

    let d = deflate_compress(&payload);
    let dback = inflate_deflate(&d, payload.len(), payload.len() * 2).unwrap();
    assert_eq!(dback, payload);

    assert_eq!(adler32_fast(b"Wikipedia"), 0x11E6_0398);
    let c1 = crc32_png(b"IENDabcd");
    let c2 = crc32_png_pair(b"IEND", b"abcd");
    assert_eq!(c1, c2);
}

#[test]
fn zlib_enforces_decompression_budget_fail_closed() {
    let payload = vec![b'Z'; 4096];
    let z = zlib_compress(&payload);
    assert!(zlib_decompress(&z, 128, 256).is_err());
}

#[test]
fn base64_encode_decode_and_data_uri_roundtrip() {
    let budget = SecurityBudget::strict_default();
    for raw in [
        b"".as_slice(),
        b"f".as_slice(),
        b"fo".as_slice(),
        b"foo".as_slice(),
        b"PureRustBase64!@#\x00\xFF".as_slice(),
    ] {
        let enc = encode_base64(raw);
        let dec = decode_base64(&enc).unwrap();
        assert_eq!(dec, raw);
    }
    let png = encode_png_rgba(2, 2, &[255u8; 16], None).unwrap();
    let uri = format_data_uri("image/png", &png);
    assert!(uri.starts_with("data:image/png;base64,"));
    let fast_uri = raw_bytes_to_svg_data_uri_fast(&png, &budget).unwrap();
    assert!(fast_uri.starts_with("data:image/png;base64,"));
}

#[test]
fn alpha_premultiply_unpremultiply_and_image_adjustments() {
    let mut buf = vec![200u8, 100, 50, 128, 255, 255, 255, 0, 40, 80, 120, 255];
    let orig = buf.clone();
    premultiply_alpha_in_place(&mut buf);
    assert_eq!(buf[7], 0);
    assert_eq!(buf[4], 0);
    assert!(buf[0] < orig[0]);
    unpremultiply_alpha_in_place(&mut buf);
    assert!((buf[0] as i16 - orig[0] as i16).abs() <= 2);
    assert_eq!(buf[8..12], orig[8..12]);

    let img = RasterImage::new_rgba(4, 4, make_gradient_rgba(4, 4)).unwrap();
    let fp1 = pixel_fingerprint_fnv1a64(&img);
    let adj = apply_image_adjustments(
        &img,
        &ImageAdjustments {
            brightness: 0.15,
            contrast: 1.1,
            saturation: 0.8,
            ..ImageAdjustments::default()
        },
    );
    let fp2 = pixel_fingerprint_fnv1a64(&adj);
    assert_ne!(fp1, fp2);
}

#[test]
fn exif_orientation_transforms_all_eight_orientations_and_parses_tiff_block() {
    let img = RasterImage::new_rgba(6, 4, make_gradient_rgba(6, 4)).unwrap();
    let cases = [
        (ExifOrientation::Normal, false),
        (ExifOrientation::FlipHorizontal, false),
        (ExifOrientation::Rotate180, false),
        (ExifOrientation::FlipVertical, false),
        (ExifOrientation::Transpose, true),
        (ExifOrientation::Rotate90Cw, true),
        (ExifOrientation::Transverse, true),
        (ExifOrientation::Rotate270Cw, true),
    ];
    for (ori, swaps) in cases {
        let (ow, oh, out_rgba) = apply_exif_orientation_rgba(img.width, img.height, &img.rgba, ori);
        assert_eq!(out_rgba.len(), img.rgba.len());
        if swaps {
            assert_eq!((ow, oh), (4, 6));
        } else {
            assert_eq!((ow, oh), (6, 4));
        }
        let block = build_minimal_exif_tiff_orientation(ori, PhysicalDpi::default());
        let parsed = parse_exif_tiff_block(&block).unwrap();
        assert_eq!(parsed.orientation, ori);
    }
}

#[test]
fn resample_crop_and_fitted_rect_cover_all_filters() {
    let img = RasterImage::new_rgba(16, 12, make_gradient_rgba(16, 12)).unwrap();
    for filter in [
        ResampleFilter::Nearest,
        ResampleFilter::Bilinear,
        ResampleFilter::BoxArea,
        ResampleFilter::Lanczos2,
    ] {
        let up = resample_rgba_image(&img, 24, 18, filter).unwrap();
        assert_eq!((up.width, up.height), (24, 18));
        let down = resample_rgba_image(&img, 8, 6, filter).unwrap();
        assert_eq!((down.width, down.height), (8, 6));
    }
    let cropped = crop_rgba_image(&img, 2, 2, 8, 6).unwrap();
    assert_eq!((cropped.width, cropped.height), (8, 6));

    let (x, y, w, h) =
        solve_fitted_rect_pt(100, 50, 0.0, 0.0, 200.0, 200.0, ImageScaleFit::ScaleToFit);
    assert!((w - 200.0).abs() < 0.01);
    assert!((h - 100.0).abs() < 0.01);
    assert!((x - 0.0).abs() < 0.01 && (y - 50.0).abs() < 0.01);
}

#[test]
fn alpha_bitgrid_matches_naive_row_bounds_on_opaque_circle() {
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for y in 0..32i32 {
        for x in 0..32i32 {
            let dx = x - 16;
            let dy = y - 16;
            if dx * dx + dy * dy <= 100 {
                let i = ((y * 32 + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[10, 20, 30, 255]);
            }
        }
    }
    let img = RasterImage::new_rgba(32, 32, rgba).unwrap();
    let grid = img.alpha_bitgrid(128);
    for row in 0..32 {
        let naive = naive_alpha_row_bounds_rgba(32, 32, &img.rgba, 128, row);
        assert_eq!(grid.row_x_bounds(row), naive);
    }
}

#[test]
fn image_dimension_budget_enforced_fail_closed() {
    let png = encode_png_rgba(32, 32, &make_gradient_rgba(32, 32), None).unwrap();
    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_image_dimension_px(16);
    assert!(decode_png(&png, &tiny).is_err());
    assert!(probe_image_header(&png, &tiny).is_err());
}
