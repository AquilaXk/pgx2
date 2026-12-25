#![forbid(unsafe_code)]

//! Edge-case codec, algebraic orientation, contour simplification, and color-op tests for `pgx2-image`.

use pgx2_contracts::{PointQ26, SecurityBudget};
use pgx2_image::*;

fn make_checkerboard(w: u32, h: u32) -> RasterImage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let dark = ((x / 2) + (y / 2)) % 2 == 0;
            if dark {
                rgba.extend_from_slice(&[32, 64, 128, 255]);
            } else {
                rgba.extend_from_slice(&[224, 240, 255, 255]);
            }
        }
    }
    RasterImage::new_rgba(w, h, rgba).unwrap()
}

#[test]
fn png_bmp_tiff_handle_prime_and_strip_dimensions_bit_accurately() {
    let budget = SecurityBudget::strict_default();
    for (w, h) in [(1, 1), (1, 37), (37, 1), (17, 23), (31, 19)] {
        let img = make_checkerboard(w, h);
        let png = img.to_png_bytes().unwrap();
        let dec_png = decode_png(&png, &budget).unwrap();
        assert_eq!(dec_png.rgba, img.rgba);

        let bmp = encode_bmp_rgba(w, h, &img.rgba, None).unwrap();
        let dec_bmp = decode_bmp(&bmp, &budget).unwrap();
        assert_eq!((dec_bmp.width, dec_bmp.height), (w, h));
        assert_eq!(dec_bmp.rgba, img.rgba);

        let tiff = img.to_tiff_bytes(TiffCompression::Deflate).unwrap();
        let dec_tiff = decode_tiff(&tiff, &budget).unwrap();
        assert_eq!(dec_tiff.rgba, img.rgba);
    }
}

#[test]
fn exif_orientation_group_invariants_return_to_identity() {
    let img = make_checkerboard(11, 7);
    let mut w = img.width;
    let mut h = img.height;
    let mut buf = img.rgba.clone();
    for _ in 0..4 {
        let (nw, nh, nbuf) = apply_exif_orientation_rgba(w, h, &buf, ExifOrientation::Rotate90Cw);
        w = nw;
        h = nh;
        buf = nbuf;
    }
    assert_eq!((w, h), (img.width, img.height));
    assert_eq!(buf, img.rgba);

    let (w1, h1, b1) = apply_exif_orientation_rgba(
        img.width,
        img.height,
        &img.rgba,
        ExifOrientation::FlipHorizontal,
    );
    let (w2, h2, b2) = apply_exif_orientation_rgba(w1, h1, &b1, ExifOrientation::FlipHorizontal);
    assert_eq!((w2, h2), (img.width, img.height));
    assert_eq!(b2, img.rgba);

    let (w3, h3, b3) =
        apply_exif_orientation_rgba(img.width, img.height, &img.rgba, ExifOrientation::Rotate180);
    let (w4, h4, b4) = apply_exif_orientation_rgba(w3, h3, &b3, ExifOrientation::Rotate180);
    assert_eq!((w4, h4), (img.width, img.height));
    assert_eq!(b4, img.rgba);
}

#[test]
fn alpha_bitgrid_dilation_contour_tracing_and_rdp_simplification() {
    let mut rgba = vec![0u8; 40 * 40 * 4];
    for y in 12..28 {
        for x in 10..30 {
            let i = (y * 40 + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[20, 120, 220, 255]);
        }
    }
    let img = RasterImage::new_rgba(40, 40, rgba).unwrap();
    let grid = img.alpha_bitgrid(128);
    assert_eq!(grid.opaque_pixel_count(), 16 * 20);
    assert!(grid.is_row_empty(0));
    assert!(!grid.is_row_empty(15));
    assert_eq!(grid.tight_opaque_bbox(), Some((10, 12, 20, 16)));
    assert_eq!(grid.row_opaque_spans(15), vec![(10, 30)]);
    assert_eq!(grid.band_x_bounds(12, 28), Some((10, 30)));

    let dilated = grid.dilate_box_radius(2);
    assert!(dilated.opaque_pixel_count() > grid.opaque_pixel_count());

    let contour = grid.trace_outer_contour_px();
    assert!(contour.len() >= 4);
    let poly_q26: Vec<PointQ26> = contour
        .iter()
        .map(|&(x, y)| PointQ26::from_pt_f32(x as f32, y as f32))
        .collect();
    let simplified = rdp_simplify_closed_polygon_q26(&poly_q26, 64);
    assert!(simplified.len() >= 4 && simplified.len() <= poly_q26.len());
}

#[test]
fn image_adjustments_identity_check_and_full_pipeline() {
    let img = make_checkerboard(12, 12);
    let id = ImageAdjustments::default();
    assert!(id.is_identity());
    let same = apply_image_adjustments(&img, &id);
    assert_eq!(same.rgba, img.rgba);

    let full = ImageAdjustments {
        exposure_ev: 0.4,
        contrast: 1.2,
        saturation: 1.3,
        brightness: 0.05,
        temperature: 0.2,
        tint: -0.1,
        black_point: 0.02,
        white_point: 0.98,
        gamma: 1.1,
        sharpen: 0.35,
    };
    assert!(!full.is_identity());
    let adjusted = apply_image_adjustments(&img, &full);
    assert_eq!((adjusted.width, adjusted.height), (12, 12));
    assert_ne!(adjusted.rgba, img.rgba);
}

#[test]
fn fitted_rect_modes_cover_stretch_fit_fill_and_original_centered() {
    let s = solve_fitted_rect_pt(
        200,
        100,
        10.0,
        20.0,
        100.0,
        100.0,
        ImageScaleFit::StretchToFill,
    );
    assert_eq!(s, (10.0, 20.0, 100.0, 100.0));

    let f = solve_fitted_rect_pt(
        200,
        100,
        0.0,
        0.0,
        100.0,
        100.0,
        ImageScaleFit::ScaleToFillCrop,
    );
    assert!((f.2 - 200.0).abs() < 0.05 && (f.3 - 100.0).abs() < 0.05);

    let o = solve_fitted_rect_pt(
        40,
        20,
        0.0,
        0.0,
        100.0,
        100.0,
        ImageScaleFit::OriginalSizeCentered,
    );
    assert!((o.2 - 40.0).abs() < 0.05 && (o.3 - 20.0).abs() < 0.05);
    assert!((o.0 - 30.0).abs() < 0.05 && (o.1 - 40.0).abs() < 0.05);
}

#[test]
fn crop_rejects_out_of_bounds_and_psnr_identical_is_infinite() {
    let img = make_checkerboard(8, 8);
    let clamped = crop_rgba_image(&img, 6, 6, 4, 4).unwrap();
    assert_eq!((clamped.width, clamped.height), (2, 2));
    assert!(crop_rgba_image(&img, 8, 0, 4, 4).is_err());
    assert!(crop_rgba_image(&img, 0, 0, 0, 4).is_err());
    let psnr = compute_psnr_rgba_db(&img.rgba, &img.rgba, true);
    assert!(psnr.is_infinite() || psnr > 90.0);
}

#[test]
fn sniff_image_format_recognizes_all_known_headers_and_rejects_noise() {
    assert_eq!(sniff_image_format(&PNG_SIGNATURE), Some(ImageFormat::Png));
    assert_eq!(
        sniff_image_format(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Some(ImageFormat::Jpeg)
    );
    assert_eq!(sniff_image_format(b"GIF89a......"), Some(ImageFormat::Gif));
    assert_eq!(
        sniff_image_format(b"II*\0........"),
        Some(ImageFormat::Tiff)
    );
    assert_eq!(
        sniff_image_format(b"MM\0*........"),
        Some(ImageFormat::Tiff)
    );
    assert_eq!(sniff_image_format(b"BM.........."), Some(ImageFormat::Bmp));
    assert_eq!(sniff_image_format(b"random garbage"), None);
}
