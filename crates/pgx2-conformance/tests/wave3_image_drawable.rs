#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::DiagnosticStage;
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use pgx2_container::read_zip_entries;
use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, RectQ26};
use pgx2_crypto::sha256_digest;
use pgx2_drawable::{
    clip_polygon_to_rect_sutherland_hodgman, convex_hull_monotone_chain, naive_polygon_line_wrap,
    offset_closed_polygon_outward, path_contains_point, render_standalone_drawable_svg,
    ContourBandPlacement, ContourObstacle, DashPattern, DropShadowSpec, LineCap, LineJoin,
    OffsetJoinStyle, ReflectionSpec,
};
use pgx2_drawable::{
    ArrowheadKind, BezierPath, ColorRgba8, ConnectorCurveKind, ConnectorEndpoint,
    ContourWrapBitGrid, DrawableContent, DrawableFill, DrawableGraphicStyle, DrawableNode,
    DrawableSceneLayer, DrawableStroke, DrawableTransformSpec, DrawableWrapSpec, FillRule,
    ImageMaskSpec, MagnetAnchor, ParametricPresetSpec, PointF32, PresetShapeKind, RectF32,
    VectorPathSource, WrapFitMode, WrapSidePolicy,
};
use pgx2_image::{
    adler32_fast, apply_exif_orientation_rgba, apply_image_adjustments,
    build_minimal_exif_tiff_orientation, compute_psnr_rgba_db, crc32_png, crop_rgba_image,
    decode_base64, decode_bmp, decode_gif, decode_image, decode_jpeg, decode_png, decode_tiff,
    encode_base64, encode_bmp_rgba, format_data_uri, naive_alpha_row_bounds_rgba,
    parse_exif_tiff_block, pixel_fingerprint_fnv1a64, premultiply_alpha_in_place,
    probe_image_header, raw_bytes_to_svg_data_uri_fast, resample_rgba_image, sniff_image_format,
    solve_fitted_rect_pt, unpremultiply_alpha_in_place, zlib_compress, zlib_decompress,
    ChromaSubsampling, ColorModel, PhysicalDpi,
};
use pgx2_image::{
    ExifOrientation, ImageAdjustments, ImageScaleFit, ResampleFilter, TiffCompression,
};
use pgx2_layout::KoreanWrapMode;
use pgx2_model::SectionStartKind;
use pgx2_query::PhysicalScanStrategy;
use std::collections::BTreeMap;
use std::fs;

fn synthetic_circle_rgba(w: u32, h: u32) -> RasterImage {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let cx = (w as f32) * 0.5;
    let cy = (h as f32) * 0.5;
    let rad = (w.min(h) as f32) * 0.38;
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32) + 0.5 - cx;
            let dy = (y as f32) + 0.5 - cy;
            let idx = ((y * w + x) * 4) as usize;
            if dx * dx + dy * dy <= rad * rad {
                rgba[idx] = ((x * 230) / w.max(1) + 20) as u8;
                rgba[idx + 1] = ((y * 200) / h.max(1) + 40) as u8;
                rgba[idx + 2] = 215;
                rgba[idx + 3] = 255;
            }
        }
    }
    RasterImage::new_rgba(w, h, rgba).unwrap()
}

fn synthetic_ring_rgba(w: u32, h: u32) -> RasterImage {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let cx = (w as f32) * 0.5;
    let cy = (h as f32) * 0.5;
    let r_outer = (w.min(h) as f32) * 0.42;
    let r_inner = (w.min(h) as f32) * 0.18;
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32) + 0.5 - cx;
            let dy = (y as f32) + 0.5 - cy;
            let d2 = dx * dx + dy * dy;
            if d2 <= r_outer * r_outer && d2 >= r_inner * r_inner {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = 28;
                rgba[idx + 1] = 118;
                rgba[idx + 2] = 224;
                rgba[idx + 3] = 255;
            }
        }
    }
    RasterImage::new_rgba(w, h, rgba).unwrap()
}

#[test]
fn suite_53_all_18_real_apple_jpegs_across_6_pages_samples_probe_and_idct_decode() {
    let budget = SecurityBudget::strict_default();
    let mut total_jpegs = 0usize;
    let mut total_pixels = 0u64;

    for &(name, _) in REAL_SAMPLE_CORPUS {
        let raw_zip = fs::read(sample_pages_path(name)).unwrap();
        let entries = read_zip_entries(&raw_zip).unwrap();
        let mut ed = Editor::open_bytes(&raw_zip).unwrap();
        let doc_media = ed.inspect_document_media(true).unwrap();
        assert_eq!(
            doc_media.len(),
            3,
            "{} expected 3 embedded Apple preview JPEGs",
            name
        );

        for (ename, ebytes) in entries {
            if !ename.ends_with(".jpg") {
                continue;
            }
            assert_eq!(sniff_image_format(&ebytes), Some(ImageFormat::Jpeg));
            let hdr = probe_image_header(&ebytes, &budget).unwrap();
            assert_eq!(hdr.format, ImageFormat::Jpeg);
            assert_eq!(hdr.color_model, ColorModel::YCbCr);
            assert_eq!(hdr.subsampling, Some(ChromaSubsampling::Both420));
            assert!(
                hdr.restart_interval.is_some(),
                "{} :: {} missing Apple CoreGraphics DRI marker",
                name,
                ename
            );

            if ename.ends_with("preview.jpg") {
                assert_eq!((hdr.width, hdr.height), (724, 1024));
                assert_eq!(hdr.restart_interval, Some(46));
            } else if ename.ends_with("preview-web.jpg") {
                assert_eq!((hdr.width, hdr.height), (159, 225));
            } else if ename.ends_with("preview-micro.jpg") {
                assert_eq!((hdr.width, hdr.height), (38, 54));
            }

            let raster = decode_jpeg(&ebytes, &budget).unwrap();
            assert_eq!((raster.width, raster.height), (hdr.width, hdr.height));
            assert_eq!(
                raster.rgba.len(),
                (hdr.width as usize) * (hdr.height as usize) * 4
            );
            assert_ne!(pixel_fingerprint_fnv1a64(&raster), 0);

            let uri = raw_bytes_to_svg_data_uri_fast(&ebytes, &budget).unwrap();
            assert!(uri.starts_with("data:image/jpeg;base64,"));

            total_jpegs += 1;
            total_pixels += (raster.width as u64) * (raster.height as u64);
        }
    }

    assert_eq!(total_jpegs, 18);
    assert_eq!(total_pixels, 4_675_218);
}

#[test]
fn suite_54_png_rgba_paeth_phys_dpi_zlib_adler32_and_crc_corruption_rejection() {
    let budget = SecurityBudget::strict_default();
    let payload = b"IWA (.pages) pure-Rust PNG zlib stream integrity check payload 1234567890!";
    let z = zlib_compress(payload);
    let unz = zlib_decompress(&z, payload.len(), 4096).unwrap();
    assert_eq!(unz, payload);
    assert_ne!(adler32_fast(payload), 0);
    assert_ne!(crc32_png(payload), 0);

    let b64 = encode_base64(payload);
    assert_eq!(decode_base64(&b64).unwrap(), payload);
    assert!(format_data_uri("image/png", payload).starts_with("data:image/png;base64,"));

    let mut img = synthetic_circle_rgba(64, 48);
    img.dpi = PhysicalDpi::sanitized(144.0, 144.0);

    let png_bytes = img.to_png_bytes().unwrap();
    let hdr = probe_image_header(&png_bytes, &budget).unwrap();
    assert_eq!(hdr.format, ImageFormat::Png);
    assert_eq!((hdr.width, hdr.height), (64, 48));
    assert!(hdr.has_alpha);
    assert!((hdr.dpi.x_dpi - 144.0).abs() < 1.0);

    let decoded = decode_png(&png_bytes, &budget).unwrap();
    assert_eq!(decoded.rgba, img.rgba);
    let (w_pt, h_pt) = decoded.natural_size_pt();
    assert!((w_pt - 32.0).abs() < 0.5 && (h_pt - 24.0).abs() < 0.5);

    let mut corrupted = png_bytes.clone();
    corrupted[24] ^= 0xFF;
    let diag = Pgx2Diagnostic::from(decode_png(&corrupted, &budget).unwrap_err());
    assert_eq!(diag.stage, DiagnosticStage::Image);
    assert!(diag.code.starts_with("PGX2-E7"));
}

#[test]
fn suite_55_jpeg_encoder_dri_restart_markers_and_high_psnr_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let mut rgba = vec![0u8; 96 * 64 * 4];
    for y in 0..64u32 {
        for x in 0..96u32 {
            let idx = ((y * 96 + x) * 4) as usize;
            rgba[idx] = ((x * 255) / 96) as u8;
            rgba[idx + 1] = ((y * 255) / 64) as u8;
            rgba[idx + 2] = 160;
            rgba[idx + 3] = 255;
        }
    }
    let src = RasterImage::new_rgba(96, 64, rgba).unwrap();
    let jpg = src.to_jpeg_bytes(94).unwrap();

    let hdr = probe_image_header(&jpg, &budget).unwrap();
    assert_eq!(hdr.format, ImageFormat::Jpeg);
    assert_eq!((hdr.width, hdr.height), (96, 64));
    assert!(hdr.restart_interval.is_some());

    let dec = decode_jpeg(&jpg, &budget).unwrap();
    let psnr = compute_psnr_rgba_db(&src.rgba, &dec.rgba, false);
    assert!(
        psnr > 34.0,
        "expected smooth gradient JPEG PSNR > 34 dB, got {}",
        psnr
    );
}

#[test]
fn suite_56_tiff_uncompressed_packbits_and_deflate_exact_rgba_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let src = synthetic_circle_rgba(53, 37);

    for comp in [
        TiffCompression::Uncompressed,
        TiffCompression::PackBits,
        TiffCompression::Deflate,
    ] {
        let tiff_bytes = src.to_tiff_bytes(comp).unwrap();
        let hdr = probe_image_header(&tiff_bytes, &budget).unwrap();
        assert_eq!(hdr.format, ImageFormat::Tiff);
        assert_eq!((hdr.width, hdr.height), (53, 37));
        let dec = decode_tiff(&tiff_bytes, &budget).unwrap();
        assert_eq!(dec.rgba, src.rgba, "TIFF {:?} pixel drift", comp);
    }
}

#[test]
fn suite_57_gif89a_transparent_cutout_and_bmp_32bit_roundtrip() {
    let budget = SecurityBudget::strict_default();
    let src = synthetic_circle_rgba(44, 44);

    let gif_bytes = src.to_gif_bytes().unwrap();
    let gh = probe_image_header(&gif_bytes, &budget).unwrap();
    assert_eq!(gh.format, ImageFormat::Gif);
    assert!(gh.has_alpha);
    let gd = decode_gif(&gif_bytes, &budget).unwrap();
    assert_eq!(gd.pixel_rgba(0, 0)[3], 0);
    assert_eq!(gd.pixel_rgba(22, 22)[3], 255);

    let bmp_bytes = encode_bmp_rgba(src.width, src.height, &src.rgba, Some(src.dpi)).unwrap();
    let bh = probe_image_header(&bmp_bytes, &budget).unwrap();
    assert_eq!(bh.format, ImageFormat::Bmp);
    let bd = decode_bmp(&bmp_bytes, &budget).unwrap();
    assert_eq!(bd.rgba, src.rgba);
}

#[test]
fn suite_58_exif_8_way_orientation_color_adjustments_and_lanczos2_resamplers() {
    let mut asym = vec![0u8; 6 * 4 * 4];
    asym[0..4].copy_from_slice(&[250, 10, 20, 255]);
    for orient in [
        ExifOrientation::Normal,
        ExifOrientation::FlipHorizontal,
        ExifOrientation::Rotate180,
        ExifOrientation::FlipVertical,
        ExifOrientation::Transpose,
        ExifOrientation::Rotate90Cw,
        ExifOrientation::Transverse,
        ExifOrientation::Rotate270Cw,
    ] {
        let (nw, nh, out) = apply_exif_orientation_rgba(6, 4, &asym, orient);
        assert_eq!(out.len(), (nw * nh * 4) as usize);
        let exif_raw =
            build_minimal_exif_tiff_orientation(orient, PhysicalDpi::sanitized(300.0, 300.0));
        let parsed = parse_exif_tiff_block(&exif_raw).unwrap();
        assert_eq!(parsed.orientation, orient);
    }

    let mut premul = vec![200u8, 100, 50, 128];
    premultiply_alpha_in_place(&mut premul);
    assert!(premul[0] <= 102);
    unpremultiply_alpha_in_place(&mut premul);
    assert!((premul[0] as i32 - 200).abs() <= 4);

    let src = synthetic_circle_rgba(80, 80);
    let adj = ImageAdjustments {
        exposure_ev: 0.15,
        contrast: 0.1,
        saturation: 1.1,
        ..ImageAdjustments::default()
    };
    let adjusted = apply_image_adjustments(&src, &adj);
    assert_ne!(adjusted.rgba, src.rgba);

    let cropped = crop_rgba_image(&src, 10, 10, 60, 60).unwrap();
    assert_eq!((cropped.width, cropped.height), (60, 60));

    let fitted = solve_fitted_rect_pt(160, 80, 0.0, 0.0, 100.0, 100.0, ImageScaleFit::ScaleToFit);
    assert!((fitted.2 - 100.0).abs() < 0.01 && (fitted.3 - 50.0).abs() < 0.01);

    for filter in [
        ResampleFilter::Nearest,
        ResampleFilter::Bilinear,
        ResampleFilter::Lanczos2,
    ] {
        let scaled = resample_rgba_image(&cropped, 30, 30, filter).unwrap();
        assert_eq!((scaled.width, scaled.height), (30, 30));
        assert_eq!(scaled.pixel_rgba(15, 15)[3], 255);
    }
}

#[test]
fn suite_59_security_budget_blocks_oversized_image_dimensions_before_allocation() {
    let mut strict = SecurityBudget::strict_default();
    strict = strict.with_max_image_dimension_px(128);

    let big = synthetic_circle_rgba(160, 96);
    let png_bytes = big.to_png_bytes().unwrap();

    let err = probe_image_header(&png_bytes, &strict).unwrap_err();
    let diag = Pgx2Diagnostic::from(err);
    assert_eq!(diag.code, "PGX2-B009");

    let mut pixel_cap = SecurityBudget::strict_default();
    pixel_cap = pixel_cap.with_max_image_pixels(4_096);
    let err_px = decode_image(&png_bytes, &pixel_cap).unwrap_err();
    assert_eq!(Pgx2Diagnostic::from(err_px).code, "PGX2-B010");
}

#[test]
fn suite_60_alpha_mask_bitgrid_64bit_tzcnt_lzcnt_dilation_and_rdp_polygon() {
    let img = synthetic_ring_rgba(192, 144);
    let grid = img.alpha_bitgrid(64);
    assert!(grid.opaque_pixel_count() > 5_000);

    for y in 0..144 {
        assert_eq!(
            grid.row_x_bounds(y),
            naive_alpha_row_bounds_rgba(192, 144, &img.rgba, 64, y)
        );
    }

    let dilated = grid.dilate_box_radius(5);
    assert!(dilated.opaque_pixel_count() > grid.opaque_pixel_count());

    let poly =
        dilated.extract_wrap_polygon_q26(RectQ26::from_pt_xywh(120.0, 140.0, 192.0, 144.0), 64);
    assert!(poly.len() >= 8 && poly.len() <= 64);
}

#[test]
fn suite_61_bezier_citardauq_exact_cubic_bounds_and_20_command_svg_d_roundtrip() {
    let d = "M 20 30 h 70 v 20 q 20 0 20 20 t -10 20 c 0 35 -35 55 -55 55 s -20 -10 -25 -20 a 20 20 0 0 1 0 -35 z";
    let path = BezierPath::parse_svg_d(d).unwrap();
    let b1 = path.exact_bounds();
    let serialized = path.to_svg_d(4);
    let reparsed = BezierPath::parse_svg_d(&serialized).unwrap();
    let b2 = reparsed.exact_bounds();

    assert!((b1.min_x - b2.min_x).abs() < 0.02);
    assert!((b1.max_x - b2.max_x).abs() < 0.02);
    assert!((b1.min_y - b2.min_y).abs() < 0.02);
    assert!((b1.max_y - b2.max_y).abs() < 0.02);

    let pts = vec![
        PointF32::new(10.0, 10.0),
        PointF32::new(90.0, 10.0),
        PointF32::new(50.0, 40.0),
        PointF32::new(90.0, 90.0),
        PointF32::new(10.0, 90.0),
    ];
    let hull = convex_hull_monotone_chain(&pts);
    assert_eq!(hull.len(), 4);
    let clipped =
        clip_polygon_to_rect_sutherland_hodgman(&hull, RectF32::from_xywh(0.0, 0.0, 50.0, 50.0));
    assert_eq!(clipped.len(), 4);
}

#[test]
fn suite_62_all_24_apple_pages_presets_donut_evenodd_and_minkowski_offset() {
    let frame = RectF32::from_xywh(50.0, 60.0, 180.0, 140.0);
    assert_eq!(PresetShapeKind::ALL_24.len(), 24);
    for kind in PresetShapeKind::ALL_24 {
        let spec = ParametricPresetSpec::for_kind(kind);
        let p = spec.build_bezier_path(frame);
        let b = p.exact_bounds();
        assert!(b.width() > 60.0 && b.height() > 50.0, "preset {:?}", kind);
    }

    let donut = ParametricPresetSpec::for_kind(PresetShapeKind::DonutRing).build_bezier_path(frame);
    assert!(!path_contains_point(
        &donut,
        PointF32::new(140.0, 130.0),
        FillRule::EvenOdd,
        0.25
    ));
    assert!(path_contains_point(
        &donut,
        PointF32::new(65.0, 130.0),
        FillRule::EvenOdd,
        0.25
    ));

    let sq = vec![
        PointF32::new(0.0, 0.0),
        PointF32::new(40.0, 0.0),
        PointF32::new(40.0, 40.0),
        PointF32::new(0.0, 40.0),
    ];
    for join in [
        OffsetJoinStyle::Miter { miter_limit: 4.0 },
        OffsetJoinStyle::Round,
        OffsetJoinStyle::Bevel,
    ] {
        let expanded = offset_closed_polygon_outward(&sq, 6.0, join);
        assert!(expanded.len() >= 4);
    }
}

#[test]
fn suite_63_nonconvex_diamond_contour_wrap_shapes_korean_lines_tighter_than_aabb() {
    let body =
        "다이아몬드 비사각형 윤곽선 텍스트 둘러싸기 정밀 검증을 위한 긴 한국어 본문 문단입니다. "
            .repeat(32);
    let mut ed = DocumentBuilder::a4_korean()
        .floating_preset_shape(
            0,
            ParametricPresetSpec::for_kind(PresetShapeKind::Diamond),
            300.0,
            70.0,
            220.0,
            180.0,
            0.0,
            DrawableGraphicStyle::pages_accent_blue_gradient(),
            DrawableWrapSpec::contour(8.0),
            "다이아몬드",
        )
        .paragraph_justified(&body)
        .build_editor()
        .unwrap();

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    let lines = &scene.pages[0].lines;
    let apex_line = lines
        .iter()
        .find(|l| {
            let y = l.y.to_f32();
            (74.0..=96.0).contains(&y)
        })
        .expect("line near diamond top apex");
    let mid_line = lines
        .iter()
        .find(|l| {
            let y = l.y.to_f32();
            (148.0..=172.0).contains(&y)
        })
        .expect("line near diamond widest equator");

    assert!(
        apex_line.width.to_f32() > mid_line.width.to_f32() + 30.0,
        "contour wrap should give wider text near diamond apex ({:.1}pt) than equator ({:.1}pt)",
        apex_line.width.to_f32(),
        mid_line.width.to_f32()
    );

    let frame = RectF32::from_xywh(300.0, 70.0, 220.0, 180.0);
    let path = ParametricPresetSpec::for_kind(PresetShapeKind::Diamond).build_bezier_path(frame);
    let obs = ContourObstacle::from_bezier_path(
        pgx2_wire::ObjectId(8101),
        &path,
        Affine2DQ26::IDENTITY,
        8.0,
        WrapFitMode::AroundContour,
        WrapSidePolicy::BothSides,
        FillRule::NonZero,
    );
    let grid = ContourWrapBitGrid::build_from_obstacles(std::slice::from_ref(&obs));
    let y_mid = Q26Pt::from_pt_f32(158.0).0;
    let fast = grid.resolve_band(54 * 64, 487 * 64, y_mid, 14 * 64, 36 * 64);
    let slow = naive_polygon_line_wrap(
        std::slice::from_ref(&obs),
        54 * 64,
        487 * 64,
        y_mid,
        14 * 64,
        36 * 64,
    );
    if let (
        ContourBandPlacement::Available { width_q26: wf, .. },
        ContourBandPlacement::Available { width_q26: ws, .. },
    ) = (fast, slow)
    {
        assert!((wf - ws).abs() <= 5 * 64);
    } else {
        panic!("expected Available contour band");
    }
}

#[test]
fn suite_64_transparent_png_alpha_channel_silhouette_wraps_body_text_and_embeds_data_uri() {
    let cutout = synthetic_circle_rgba(160, 160);
    let png_bytes = cutout.to_png_bytes().unwrap();
    let body =
        "투명 PNG 알파 채널 실루엣을 따라 본문 줄 길이가 곡선 형태로 줄바꿈되는지 검증합니다. "
            .repeat(30);

    let mut ed = DocumentBuilder::a4_korean()
        .floating_masked_image(
            0,
            "Data/circle-cutout.png",
            png_bytes,
            340.0,
            80.0,
            180.0,
            180.0,
            None,
            DrawableWrapSpec::alpha_channel(8.0, 64),
        )
        .paragraph_justified(&body)
        .build_editor()
        .unwrap();
    ed.layout_config_mut().wrap_mode = KoreanWrapMode::CjkCharacterBoundary;

    let (scene, _) = ed.layout(Dpi::Css96).unwrap();
    let lines = &scene.pages[0].lines;
    let top_chord = lines
        .iter()
        .find(|l| {
            let y = l.y.to_f32();
            (86.0..=102.0).contains(&y)
        })
        .expect("line near circle top");
    let center_chord = lines
        .iter()
        .find(|l| {
            let y = l.y.to_f32();
            (158.0..=182.0).contains(&y)
        })
        .expect("line near circle equator");

    assert!(
        center_chord.target_width.to_f32() > 284.0,
        "alpha cutout equator chord ({:.1}pt) must penetrate inside 278pt rectangular AABB",
        center_chord.target_width.to_f32()
    );
    assert!(
        top_chord.target_width.to_f32() > center_chord.target_width.to_f32() + 18.0,
        "alpha cutout wrap should allow wider target chord at circle top ({:.1}pt) than center ({:.1}pt)",
        top_chord.target_width.to_f32(),
        center_chord.target_width.to_f32()
    );
    assert!(
        top_chord.width.to_f32() > center_chord.width.to_f32() + 12.0,
        "alpha cutout wrap should pack wider glyphs at circle top ({:.1}pt) than center ({:.1}pt)",
        top_chord.width.to_f32(),
        center_chord.width.to_f32()
    );

    let svg = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
    assert!(svg.contains("data:image/png;base64,"));
}

#[test]
fn suite_65_manhattan_and_curved_connectors_route_with_gradients_shadows_and_reflections() {
    let budget = SecurityBudget::strict_default();
    let mut rich_style = DrawableGraphicStyle {
        fill: DrawableFill::two_stop_radial(ColorRgba8::WHITE, ColorRgba8::PAGES_BLUE),
        stroke: Some(DrawableStroke {
            color: ColorRgba8::rgba(30, 58, 138, 255),
            width_pt: 2.0,
            dash: DashPattern::Dashed,
            cap: LineCap::Round,
            join: LineJoin::Round,
            miter_limit: 4.0,
            start_arrow: ArrowheadKind::None,
            end_arrow: ArrowheadKind::None,
            arrow_scale: 1.0,
        }),
        shadow: Some(DropShadowSpec::default()),
        reflection: Some(ReflectionSpec::default()),
        opacity: 0.96,
        text_inset_ltrb_pt: [8.0; 4],
    };

    let mut scene = DrawableSceneLayer::new();
    scene.push_node(
        DrawableNode::new(
            pgx2_wire::ObjectId(8201),
            DrawableTransformSpec::from_xywh(60.0, 80.0, 110.0, 60.0),
            DrawableContent::VectorShape {
                path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(
                    8.0,
                )),
                text_caption: "A".to_string(),
            },
        )
        .with_page_and_z(0, 1)
        .with_style(rich_style.clone())
        .with_wrap(DrawableWrapSpec::none_overlay())
        .with_accessibility_description("Node A"),
    );
    rich_style.reflection = None;
    scene.push_node(
        DrawableNode::new(
            pgx2_wire::ObjectId(8202),
            DrawableTransformSpec::from_xywh(340.0, 220.0, 110.0, 60.0),
            DrawableContent::VectorShape {
                path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(
                    8.0,
                )),
                text_caption: "B".to_string(),
            },
        )
        .with_page_and_z(0, 2)
        .with_style(rich_style)
        .with_wrap(DrawableWrapSpec::none_overlay())
        .with_accessibility_description("Node B"),
    );
    scene.push_node(
        DrawableNode::new(
            pgx2_wire::ObjectId(8203),
            DrawableTransformSpec::from_xywh(170.0, 110.0, 170.0, 140.0),
            DrawableContent::ConnectionLine {
                start: ConnectorEndpoint::Attached {
                    target_id: pgx2_wire::ObjectId(8201),
                    magnet: MagnetAnchor::AutoNearest,
                },
                end: ConnectorEndpoint::Attached {
                    target_id: pgx2_wire::ObjectId(8202),
                    magnet: MagnetAnchor::AutoNearest,
                },
                curve: ConnectorCurveKind::OrthogonalManhattan {
                    corner_radius_pt: 8.0,
                    mid_offset_pt: 0.0,
                },
            },
        )
        .with_page_and_z(0, 3)
        .with_style(DrawableGraphicStyle::pages_connector_slate(
            ArrowheadKind::StealthBarb,
        ))
        .with_wrap(DrawableWrapSpec::none_overlay())
        .with_accessibility_description("Connector AB"),
    );

    let svg = render_standalone_drawable_svg(&scene, 0, 595.0, 842.0, 96, &budget, &|_| None);
    assert!(svg.contains("data-kind=\"connection-line\""));
    assert!(svg.contains("<radialGradient"));
    assert!(svg.contains("stroke-dasharray="));
}

#[test]
fn suite_66_hierarchical_group_nesting_budget_guard_and_scene_hit_test() {
    let mut leaf = DrawableNode::new(
        pgx2_wire::ObjectId(8300),
        DrawableTransformSpec::from_xywh(20.0, 20.0, 40.0, 40.0),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                PresetShapeKind::Ellipse,
            )),
            text_caption: String::new(),
        },
    )
    .with_page_and_z(0, 1)
    .with_style(DrawableGraphicStyle::pages_accent_blue_gradient())
    .with_wrap(DrawableWrapSpec::none_overlay())
    .with_accessibility_description("Leaf");
    let mut shallow_scene = DrawableSceneLayer::new();
    shallow_scene.push_node(leaf.clone());
    let hit = shallow_scene
        .hit_test_page_q26(0, PointQ26::from_pt_f32(40.0, 40.0))
        .expect("hit ellipse center");
    assert_eq!(hit.drawable_id, pgx2_wire::ObjectId(8300));

    for d in 1..=6u64 {
        leaf = DrawableNode::new(
            pgx2_wire::ObjectId(8300 + d),
            DrawableTransformSpec::from_xywh(0.0, 0.0, 100.0, 100.0),
            DrawableContent::Group {
                children: vec![leaf],
            },
        )
        .with_page_and_z(0, 1)
        .with_style(DrawableGraphicStyle::pages_image_frame())
        .with_wrap(DrawableWrapSpec::none_overlay())
        .with_accessibility_description("Group");
    }
    let mut deep_scene = DrawableSceneLayer::new();
    deep_scene.push_node(leaf);

    let mut shallow_budget = SecurityBudget::strict_default();
    shallow_budget = shallow_budget.with_max_drawable_group_depth(4);
    let err = deep_scene.validate_budget(&shallow_budget).unwrap_err();
    assert_eq!(Pgx2Diagnostic::from(err).code, "PGX2-B011");
}

#[test]
fn suite_67_query_optimizer_media_lazy_header_scan_and_contour_wrap_bitgrid_plan() {
    let mut ed = Editor::open_path(&sample_pages_path("kitchen-sink.pages")).unwrap();
    let mplan = ed.explain_media_lazy_scan(true, Vec::new());
    if let PhysicalScanStrategy::MediaHeaderLazyMetadataScan {
        header_probed_assets,
        full_decoded_assets,
        pruned_entropy_decode_bytes,
        ..
    } = mplan.scan_strategy
    {
        assert_eq!(header_probed_assets, 3);
        assert_eq!(full_decoded_assets, 0);
        assert!(pruned_entropy_decode_bytes > 150_000);
    } else {
        panic!("expected MediaHeaderLazyMetadataScan");
    }
    assert!(mplan
        .explain(&ed.optimizer().stats)
        .contains("MediaHeaderLazyMetadataScan"));

    ed.insert_drawable(
        DrawableNode::new(
            pgx2_wire::ObjectId(0),
            DrawableTransformSpec::from_xywh(200.0, 160.0, 140.0, 100.0),
            DrawableContent::VectorShape {
                path_source: VectorPathSource::Preset(ParametricPresetSpec::with_star(5, 0.45)),
                text_caption: String::new(),
            },
        )
        .with_page_and_z(0, 2)
        .with_style(DrawableGraphicStyle::pages_accent_blue_gradient())
        .with_wrap(DrawableWrapSpec::contour(8.0))
        .with_accessibility_description("Star"),
    )
    .unwrap();

    let cplan = ed.explain_contour_wrap_plan(0, 128).unwrap();
    if let PhysicalScanStrategy::ContourWrapBitGridPlan {
        obstacle_count,
        occupied_bands,
        pre_sliced_chords,
        ..
    } = cplan.scan_strategy
    {
        assert_eq!(obstacle_count, 1);
        assert!(occupied_bands >= 10);
        assert!(pre_sliced_chords >= 10);
    } else {
        panic!("expected ContourWrapBitGridPlan");
    }
    assert!(cplan
        .explain(&ed.optimizer().stats)
        .contains("ContourWrapBitGridPlan"));
}

#[test]
fn suite_68_wave3_full_roundtrip_modern_iwa_encrypted_iwpv2_pages09_and_multi_dpi_svg() {
    let badge = synthetic_circle_rgba(48, 48).to_png_bytes().unwrap();
    let inline_badge = synthetic_circle_rgba(32, 32).to_png_bytes().unwrap();
    let mut ed = DocumentBuilder::a4_korean()
        .heading1("Wave 3 통합 미디어 및 벡터 도형 왕복 검증")
        .section_break_columns("2단 본문", SectionStartKind::ContinuousSamePage, 2, 18.0, true)
        .floating_preset_shape(
            0,
            ParametricPresetSpec::with_star(5, 0.45),
            215.0,
            130.0,
            150.0,
            110.0,
            15.0,
            DrawableGraphicStyle::pages_accent_blue_gradient(),
            DrawableWrapSpec::contour(8.0),
            "5각 별 도형",
        )
        .floating_masked_image(
            0,
            "Data/avatar.png",
            badge,
            420.0,
            280.0,
            96.0,
            96.0,
            Some(ImageMaskSpec {
                crop_norm_rect: RectF32::from_xywh(0.0, 0.0, 1.0, 1.0),
                mask_shape: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                    PresetShapeKind::Ellipse,
                )),
            }),
            DrawableWrapSpec::alpha_channel(6.0, 64),
        )
        .inline_image("Data/inline-chart.png", inline_badge, 160.0, 60.0)
        .paragraph_justified(
            "별 모양 윤곽선 둘러싸기와 원형 벡터 클리핑 PNG 이미지, 인라인 이미지가 모두 포함된 2단 문서입니다. "
                .repeat(12)
                .as_str(),
        )
        .build_editor()
        .unwrap();

    let iwa_zip = ed.flush_and_save_pages_bytes().unwrap();
    let mut reopened = Editor::open_bytes(&iwa_zip).unwrap();
    assert_eq!(reopened.inspect_drawables().unwrap().nodes.len(), 2);
    assert!(reopened.inspect_document_media(false).unwrap().len() >= 2);

    for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144] {
        let (scene, _) = reopened.layout(dpi).unwrap();
        let svg = scene.render_page_svg_dpi(0, dpi).unwrap();
        assert!(svg.contains("data:image/png;base64,"));
        assert!(svg.contains("<clipPath"));
        assert!(svg.contains("<linearGradient"));
    }

    let seed = sha256_digest(b"wave3-encrypted-roundtrip");
    let enc_zip = reopened
        .save_encrypted_pages_bytes_with_options("Wave3#Pass", Some("w3"), 400, &seed)
        .unwrap();
    let mut dec_ed = Editor::open_bytes_with_password(&enc_zip, "Wave3#Pass").unwrap();
    assert_eq!(dec_ed.inspect_drawables().unwrap().nodes.len(), 2);

    let legacy09_zip = dec_ed.export_pages09_zip_bytes(true).unwrap();
    let mut from09 = Editor::open_bytes(&legacy09_zip).unwrap();
    let (s09, _) = from09.layout(Dpi::Css96).unwrap();
    assert!(!s09.pages.is_empty());

    let empty_map: BTreeMap<String, RasterImage> = BTreeMap::new();
    let grid = dec_ed
        .inspect_drawables()
        .unwrap()
        .build_page_contour_wrap_grid(0, &empty_map);
    assert!(grid.occupied_band_count() > 0);
}
