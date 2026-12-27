#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-image`: PNG/JPEG/TIFF/GIF/BMP codecs, EXIF orientation,
//! resampling, alpha bitgrid vs naive scan, Base64 data URIs, and fail-closed corruption guards.

use pgx2_contracts::SecurityBudget;
use pgx2_image::{
    apply_exif_orientation_rgba, apply_image_adjustments, build_minimal_exif_tiff_orientation,
    compute_psnr_rgba_db, crop_rgba_image, decode_base64, decode_bmp, decode_gif,
    decode_gif_animation, decode_image, decode_jpeg, decode_png, decode_tiff, encode_base64,
    encode_bmp_rgba, encode_gif_rgba, encode_jpeg_rgba, encode_png_rgba, encode_tiff_rgba,
    format_data_uri, naive_alpha_row_bounds_rgba, parse_exif_tiff_block, pixel_fingerprint_fnv1a64,
    premultiply_alpha_in_place, probe_image_header, rdp_simplify_closed_polygon_q26,
    resample_rgba_image, sniff_image_format, unpremultiply_alpha_in_place, zlib_compress,
    zlib_decompress, ExifOrientation, ImageAdjustments, ImageError, ImageFormat, PhysicalDpi,
    RasterImage, ResampleFilter, TiffCompression,
};

fn synthetic_rgba_pattern(w: u32, h: u32) -> RasterImage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 255) / w.max(1)) as u8;
            let g = ((y * 255) / h.max(1)) as u8;
            let b = (((x + y) * 127) / (w + h).max(1)) as u8;
            let a = if x > 4 && x + 4 < w && y > 4 && y + 4 < h {
                255
            } else {
                0
            };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    RasterImage::new_rgba(w, h, rgba).unwrap()
}

#[test]
fn png_jpeg_tiff_gif_bmp_full_roundtrips_and_header_probes() {
    let budget = SecurityBudget::strict_default();
    let img = synthetic_rgba_pattern(64, 48);
    let dpi = PhysicalDpi::sanitized(144.0, 144.0);

    let png = encode_png_rgba(img.width, img.height, &img.rgba, Some(dpi)).unwrap();
    assert_eq!(sniff_image_format(&png), Some(ImageFormat::Png));
    let png_hdr = probe_image_header(&png, &budget).unwrap();
    assert_eq!((png_hdr.width, png_hdr.height), (64, 48));
    let dec_png = decode_png(&png, &budget).unwrap();
    assert_eq!(dec_png.rgba, img.rgba);

    let jpg = encode_jpeg_rgba(img.width, img.height, &img.rgba, 92, Some(dpi)).unwrap();
    assert_eq!(sniff_image_format(&jpg), Some(ImageFormat::Jpeg));
    let jpg_hdr = probe_image_header(&jpg, &budget).unwrap();
    assert_eq!((jpg_hdr.width, jpg_hdr.height), (64, 48));
    let dec_jpg = decode_jpeg(&jpg, &budget).unwrap();
    assert_eq!((dec_jpg.width, dec_jpg.height), (64, 48));
    assert!(compute_psnr_rgba_db(&img.rgba, &dec_jpg.rgba, false) > 20.0);

    for comp in [
        TiffCompression::Uncompressed,
        TiffCompression::PackBits,
        TiffCompression::Deflate,
    ] {
        let tiff = encode_tiff_rgba(img.width, img.height, &img.rgba, comp, Some(dpi)).unwrap();
        assert_eq!(sniff_image_format(&tiff), Some(ImageFormat::Tiff));
        let dec_tiff = decode_tiff(&tiff, &budget).unwrap();
        assert_eq!(dec_tiff.rgba, img.rgba);
    }

    let gif = encode_gif_rgba(img.width, img.height, &img.rgba).unwrap();
    assert_eq!(sniff_image_format(&gif), Some(ImageFormat::Gif));
    let dec_gif = decode_gif(&gif, &budget).unwrap();
    assert_eq!((dec_gif.width, dec_gif.height), (64, 48));
    let frames = decode_gif_animation(&gif, &budget).unwrap();
    assert_eq!(frames.len(), 1);

    let bmp = encode_bmp_rgba(img.width, img.height, &img.rgba, Some(dpi)).unwrap();
    assert_eq!(sniff_image_format(&bmp), Some(ImageFormat::Bmp));
    let dec_bmp = decode_bmp(&bmp, &budget).unwrap();
    assert_eq!(dec_bmp.rgba, img.rgba);
}

#[test]
fn alpha_bitgrid_matches_naive_scan_and_rdp_simplifies_contour() {
    let img = synthetic_rgba_pattern(96, 80);
    let grid = img.alpha_bitgrid(128);
    for y in 0..img.height {
        assert_eq!(
            grid.row_x_bounds(y),
            naive_alpha_row_bounds_rgba(img.width, img.height, &img.rgba, 128, y),
            "row {} alpha bounds diverged",
            y
        );
    }
    let poly: Vec<pgx2_contracts::PointQ26> = (0..32)
        .map(|i| {
            let ang = (i as f32) * std::f32::consts::TAU / 32.0;
            pgx2_contracts::PointQ26::from_pt_f32(
                100.0 + 40.0 * ang.cos(),
                100.0 + 40.0 * ang.sin(),
            )
        })
        .collect();
    let simplified =
        rdp_simplify_closed_polygon_q26(&poly, pgx2_contracts::Q26Pt::from_pt_f32(2.0).0);
    assert!(simplified.len() >= 4 && simplified.len() < poly.len());
}

#[test]
fn exif_orientations_resampling_crop_and_color_ops() {
    let img = synthetic_rgba_pattern(40, 24);
    let dpi = PhysicalDpi::sanitized(144.0, 144.0);

    for ori in [
        ExifOrientation::Normal,
        ExifOrientation::FlipHorizontal,
        ExifOrientation::Rotate180,
        ExifOrientation::FlipVertical,
        ExifOrientation::Transpose,
        ExifOrientation::Rotate90Cw,
        ExifOrientation::Transverse,
        ExifOrientation::Rotate270Cw,
    ] {
        let exif_blob = build_minimal_exif_tiff_orientation(ori, dpi);
        let parsed = parse_exif_tiff_block(&exif_blob).unwrap();
        assert_eq!(parsed.orientation, ori);
        let (ow, oh, out) = apply_exif_orientation_rgba(img.width, img.height, &img.rgba, ori);
        assert_eq!(out.len(), (ow * oh * 4) as usize);
        if matches!(
            ori,
            ExifOrientation::Rotate90Cw
                | ExifOrientation::Rotate270Cw
                | ExifOrientation::Transpose
                | ExifOrientation::Transverse
        ) {
            assert_eq!((ow, oh), (24, 40));
        } else {
            assert_eq!((ow, oh), (40, 24));
        }
    }

    for filter in [
        ResampleFilter::Nearest,
        ResampleFilter::Bilinear,
        ResampleFilter::Lanczos2,
    ] {
        let rs = resample_rgba_image(&img, 20, 12, filter).unwrap();
        assert_eq!((rs.width, rs.height), (20, 12));
    }

    let cropped = crop_rgba_image(&img, 4, 4, 16, 12).unwrap();
    assert_eq!((cropped.width, cropped.height), (16, 12));
    assert_eq!(cropped.pixel_rgba(0, 0), img.pixel_rgba(4, 4));

    let mut buf = img.rgba.clone();
    let fp_orig = pixel_fingerprint_fnv1a64(&img);
    premultiply_alpha_in_place(&mut buf);
    unpremultiply_alpha_in_place(&mut buf);
    let adj = apply_image_adjustments(
        &img,
        &ImageAdjustments {
            exposure_ev: 0.25,
            saturation: 1.15,
            contrast: 1.1,
            ..ImageAdjustments::default()
        },
    );
    assert_ne!(pixel_fingerprint_fnv1a64(&adj), fp_orig);

    let raw_data = b"pure-rust-pgx2-image-base64-zlib-test".repeat(32);
    let b64 = encode_base64(&raw_data);
    assert_eq!(decode_base64(&b64).unwrap(), raw_data);
    let uri = format_data_uri("image/png", &raw_data);
    assert!(uri.starts_with("data:image/png;base64,"));

    let zc = zlib_compress(&raw_data);
    assert_eq!(zlib_decompress(&zc, 65_536, 4096).unwrap(), raw_data);
}

#[test]
fn adversarial_corrupt_images_and_dimension_bombs_fail_closed() {
    let budget = SecurityBudget::strict_default();
    assert!(decode_image(b"", &budget).is_err());
    assert!(decode_image(b"not an image at all", &budget).is_err());
    assert!(decode_png(
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0],
        &budget
    )
    .is_err());
    assert!(decode_jpeg(&[0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x02], &budget).is_err());
    assert!(decode_tiff(b"II\x2A\x00\xFF\xFF\xFF\xFF", &budget).is_err());
    assert!(decode_gif(b"GIF89a\xFF\xFF\xFF\xFF\x00", &budget).is_err());
    assert!(decode_bmp(b"BM\x00\x00\x00\x00", &budget).is_err());
    assert!(RasterImage::new_rgba(0, 10, Vec::new()).is_err());
    assert!(RasterImage::new_rgba(10, 10, vec![0; 12]).is_err());

    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_image_pixels(100);
    let img = synthetic_rgba_pattern(32, 32);
    let png = img.to_png_bytes().unwrap();
    assert!(decode_png(&png, &tiny).is_err());
}

#[test]
fn tiff_rejects_excessive_samples_per_pixel_fail_closed() {
    let budget = SecurityBudget::strict_default();
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    let num_entries: u16 = 6;
    tiff.extend_from_slice(&num_entries.to_le_bytes());
    let push_entry = |buf: &mut Vec<u8>, tag: u16, etype: u16, count: u32, val: u32| {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&etype.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&val.to_le_bytes());
    };
    push_entry(&mut tiff, 256, 4, 1, 16);
    push_entry(&mut tiff, 257, 4, 1, 16);
    push_entry(&mut tiff, 258, 3, 1, 8);
    push_entry(&mut tiff, 273, 4, 1, 100);
    push_entry(&mut tiff, 277, 3, 1, 1000);
    push_entry(&mut tiff, 279, 4, 1, 16);
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.resize(128, 0);

    let err = decode_tiff(&tiff, &budget).unwrap_err();
    assert!(matches!(
        err,
        ImageError::UnsupportedFeature("TIFF samples_per_pixel")
    ));
}
