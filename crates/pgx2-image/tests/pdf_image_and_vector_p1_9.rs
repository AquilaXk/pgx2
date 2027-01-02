#![forbid(unsafe_code)]

//! Integration and adversarial Fail-Closed tests for P1-9 embedded PDF-as-Image
//! `/XObject /Image` decoding (`/SMask`, `/Mask`, `/Decode`, 1/2/4/16-bit, `/Indexed`,
//! `/ICCBased`) and PDF vector content-stream subset interpretation (`c`/`v`/`y`,
//! `cm`/`q`/`Q`, `w`, `gs`, `W`/`W*`, `k`/`K`, `Do` Form recursion, Hold-4 diagnostics).

use pgx2_contracts::SecurityBudget;
use pgx2_image::{
    decode_image_with_diagnostics, encode_jpeg_rgba, zlib_compress, ColorModel, ImageError,
    ImageFormat, MediaDecodeStatus,
};

fn build_pdf(objects: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    for (num, body) in objects {
        out.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    out.extend_from_slice(b"%%EOF\n");
    out
}

fn stream_obj(dict_body: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict_body} /Length {} >>\nstream\n", payload.len()).into_bytes();
    out.extend_from_slice(payload);
    out.extend_from_slice(b"\nendstream");
    out
}

fn build_matrix_trc_icc(
    r_xyz: [f64; 3],
    g_xyz: [f64; 3],
    b_xyz: [f64; 3],
    wtpt: [f64; 3],
) -> Vec<u8> {
    fn enc_s15f16(v: f64) -> [u8; 4] {
        ((v * 65_536.0).round() as i32).to_be_bytes()
    }
    fn make_xyz(xyz: [f64; 3]) -> Vec<u8> {
        let mut v = Vec::with_capacity(20);
        v.extend_from_slice(b"XYZ ");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&enc_s15f16(xyz[0]));
        v.extend_from_slice(&enc_s15f16(xyz[1]));
        v.extend_from_slice(&enc_s15f16(xyz[2]));
        v
    }
    let mut trc = Vec::with_capacity(32);
    trc.extend_from_slice(b"para");
    trc.extend_from_slice(&0u32.to_be_bytes());
    trc.extend_from_slice(&3u16.to_be_bytes());
    trc.extend_from_slice(&0u16.to_be_bytes());
    trc.extend_from_slice(&enc_s15f16(2.4));
    trc.extend_from_slice(&enc_s15f16(1.0 / 1.055));
    trc.extend_from_slice(&enc_s15f16(0.055 / 1.055));
    trc.extend_from_slice(&enc_s15f16(1.0 / 12.92));
    trc.extend_from_slice(&enc_s15f16(0.040_45));

    let tags: [([u8; 4], Vec<u8>); 7] = [
        (*b"rXYZ", make_xyz(r_xyz)),
        (*b"gXYZ", make_xyz(g_xyz)),
        (*b"bXYZ", make_xyz(b_xyz)),
        (*b"wtpt", make_xyz(wtpt)),
        (*b"rTRC", trc.clone()),
        (*b"gTRC", trc.clone()),
        (*b"bTRC", trc),
    ];

    let mut out = vec![0u8; 128];
    out[8] = 4;
    out[9] = 0x30;
    out[12..16].copy_from_slice(b"mntr");
    out[16..20].copy_from_slice(b"RGB ");
    out[20..24].copy_from_slice(b"XYZ ");
    out[36..40].copy_from_slice(b"acsp");
    out[68..72].copy_from_slice(&enc_s15f16(0.964_202_88));
    out[72..76].copy_from_slice(&enc_s15f16(1.0));
    out[76..80].copy_from_slice(&enc_s15f16(0.824_905_40));
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());

    let mut cur_off = 132 + tags.len() * 12;
    let mut data_block = Vec::new();
    for (sig, payload) in &tags {
        out.extend_from_slice(sig);
        out.extend_from_slice(&(cur_off as u32).to_be_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        data_block.extend_from_slice(payload);
        let pad = (4 - (payload.len() % 4)) % 4;
        data_block.resize(data_block.len() + pad, 0);
        cur_off += payload.len() + pad;
    }
    out.extend_from_slice(&data_block);
    let total_len = out.len() as u32;
    out[0..4].copy_from_slice(&total_len.to_be_bytes());
    out
}

fn display_p3_icc() -> Vec<u8> {
    build_matrix_trc_icc(
        [0.515_12, 0.241_20, -0.001_05],
        [0.291_98, 0.692_25, 0.041_89],
        [0.157_10, 0.066_57, 0.784_07],
        [0.950_45, 1.0, 1.089_05],
    )
}

#[test]
fn pdf_image_smask_soft_alpha_and_matte_unpremultiply() {
    let budget = SecurityBudget::strict_default();
    let rgb = vec![200, 40, 20, 100, 200, 50, 20, 80, 240, 255, 255, 255];
    let smask = vec![255u8, 128, 64, 0];
    let pdf = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 100 100] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 3 0 R /Filter /FlateDecode",
                &zlib_compress(&rgb),
            ),
        ),
        (
            3,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode",
                &zlib_compress(&smask),
            ),
        ),
    ]);

    let (img, diag) = decode_image_with_diagnostics(&pdf, &budget).unwrap();
    assert_eq!(img.format, ImageFormat::PdfVector);
    assert_eq!(diag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
    assert_eq!((img.width, img.height), (2, 2));
    assert!(img.has_alpha);
    assert_eq!(img.pixel_rgba(0, 0), [200, 40, 20, 255]);
    assert_eq!(img.pixel_rgba(1, 0), [100, 200, 50, 128]);
    assert_eq!(img.pixel_rgba(0, 1), [20, 80, 240, 64]);
    assert_eq!(img.pixel_rgba(1, 1), [255, 255, 255, 0]);

    let jpg = encode_jpeg_rgba(4, 4, &[220u8, 40, 40, 255].repeat(16), 90, None).unwrap();
    let smask_2x2 = vec![255u8, 0, 128, 255];
    let pdf_jpg_smask = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 100 100] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace /DeviceRGB /Filter /DCTDecode /SMask 3 0 R",
                &jpg,
            ),
        ),
        (
            3,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
                &smask_2x2,
            ),
        ),
    ]);
    let (jimg, jdiag) = decode_image_with_diagnostics(&pdf_jpg_smask, &budget).unwrap();
    assert_eq!(jdiag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
    assert_eq!((jimg.width, jimg.height), (4, 4));
    assert!(jimg.has_alpha);
    assert_eq!(jimg.pixel_rgba(0, 0)[3], 255);
    assert_eq!(jimg.pixel_rgba(3, 0)[3], 0);
}

#[test]
fn pdf_image_color_key_mask_and_1bit_stencil_mask() {
    let budget = SecurityBudget::strict_default();
    let rgb = vec![255, 0, 255, 10, 200, 30, 250, 2, 252, 40, 50, 60];
    let pdf_colorkey = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 64 64] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Mask [248 255 0 5 248 255]",
                &rgb,
            ),
        ),
    ]);
    let (img, diag) = decode_image_with_diagnostics(&pdf_colorkey, &budget).unwrap();
    assert_eq!(diag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
    assert!(img.has_alpha);
    assert_eq!(img.pixel_rgba(0, 0)[3], 0);
    assert_eq!(img.pixel_rgba(1, 0), [10, 200, 30, 255]);
    assert_eq!(img.pixel_rgba(0, 1)[3], 0);
    assert_eq!(img.pixel_rgba(1, 1), [40, 50, 60, 255]);

    let stencil_bits = vec![0b0100_0000u8, 0b1000_0000u8];
    let pdf_stencil = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 64 64] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Mask 3 0 R",
                &rgb,
            ),
        ),
        (
            3,
            stream_obj(
                "/Type /XObject /Subtype /Image /ImageMask true /Width 2 /Height 2 /BitsPerComponent 1",
                &stencil_bits,
            ),
        ),
    ]);
    let (simg, sdiag) = decode_image_with_diagnostics(&pdf_stencil, &budget).unwrap();
    assert_eq!(sdiag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
    assert!(simg.has_alpha);
    assert_eq!(simg.pixel_rgba(0, 0)[3], 255);
    assert_eq!(simg.pixel_rgba(1, 0)[3], 0);
    assert_eq!(simg.pixel_rgba(0, 1)[3], 0);
    assert_eq!(simg.pixel_rgba(1, 1)[3], 255);
}

#[test]
fn pdf_image_bit_depths_1_2_4_16_and_decode_array_remapping() {
    let budget = SecurityBudget::strict_default();

    let gray_1bit = vec![0b1010_0000u8, 0b0100_0000u8];
    let pdf_1 = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 64 64] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 3 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 1",
                &gray_1bit,
            ),
        ),
    ]);
    let (i1, _) = decode_image_with_diagnostics(&pdf_1, &budget).unwrap();
    assert_eq!(i1.original_bit_depth, 1);
    assert_eq!(i1.pixel_rgba(0, 0), [255, 255, 255, 255]);
    assert_eq!(i1.pixel_rgba(1, 0), [0, 0, 0, 255]);
    assert_eq!(i1.pixel_rgba(2, 0), [255, 255, 255, 255]);
    assert_eq!(i1.pixel_rgba(0, 1), [0, 0, 0, 255]);
    assert_eq!(i1.pixel_rgba(1, 1), [255, 255, 255, 255]);

    let gray_2bit = vec![0b00_01_10_11u8];
    let pdf_2 = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 64 64] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 4 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 2 /Decode [1 0]",
                &gray_2bit,
            ),
        ),
    ]);
    let (i2, _) = decode_image_with_diagnostics(&pdf_2, &budget).unwrap();
    assert_eq!(i2.original_bit_depth, 2);
    assert_eq!(i2.pixel_rgba(0, 0)[0], 255);
    assert_eq!(i2.pixel_rgba(1, 0)[0], 170);
    assert_eq!(i2.pixel_rgba(2, 0)[0], 85);
    assert_eq!(i2.pixel_rgba(3, 0)[0], 0);

    let rgb_16bit: Vec<u8> = [65_535u16, 32_768, 0, 0, 65_535, 16_384]
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect();
    let pdf_16 = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 64 64] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 16 /Filter /FlateDecode",
                &zlib_compress(&rgb_16bit),
            ),
        ),
    ]);
    let (i16, _) = decode_image_with_diagnostics(&pdf_16, &budget).unwrap();
    assert_eq!(i16.original_bit_depth, 16);
    assert_eq!(i16.pixel_rgba(0, 0), [255, 128, 0, 255]);
    assert_eq!(i16.pixel_rgba(1, 0), [0, 255, 64, 255]);
}

#[test]
fn pdf_image_indexed_4bit_palette_and_iccbased_display_p3() {
    let budget = SecurityBudget::strict_default();

    let idx_4bit = vec![0x01u8, 0x20u8, 0x32u8, 0x10u8];
    let pdf_idx = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 64 64] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 3 /Height 2 /BitsPerComponent 4 /ColorSpace [/Indexed /DeviceRGB 3 <FF0000 00FF00 0000FF FFFF00>] /Mask [3 3]",
                &idx_4bit,
            ),
        ),
    ]);
    let (img, diag) = decode_image_with_diagnostics(&pdf_idx, &budget).unwrap();
    assert_eq!(diag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
    assert_eq!(img.original_bit_depth, 4);
    assert_eq!(img.original_color_model, ColorModel::IndexedPalette);
    assert_eq!(img.pixel_rgba(0, 0), [255, 0, 0, 255]);
    assert_eq!(img.pixel_rgba(1, 0), [0, 255, 0, 255]);
    assert_eq!(img.pixel_rgba(2, 0), [0, 0, 255, 255]);
    assert_eq!(img.pixel_rgba(0, 1), [255, 255, 0, 0]);
    assert_eq!(img.pixel_rgba(1, 1), [0, 0, 255, 255]);
    assert_eq!(img.pixel_rgba(2, 1), [0, 255, 0, 255]);

    let p3_icc = display_p3_icc();
    let p3_rgb = vec![180u8, 100, 50, 128, 128, 128];
    let pdf_icc = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 64 64] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 1 /BitsPerComponent 8 /ColorSpace [/ICCBased 3 0 R] /Filter /FlateDecode",
                &zlib_compress(&p3_rgb),
            ),
        ),
        (
            3,
            stream_obj("/N 3 /Alternate /DeviceRGB /Filter /FlateDecode", &zlib_compress(&p3_icc)),
        ),
    ]);
    let (icc_img, icc_diag) = decode_image_with_diagnostics(&pdf_icc, &budget).unwrap();
    assert_eq!(icc_diag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
    assert!(icc_img.icc_profile.is_some());
    let conv_px = icc_img.pixel_rgba(0, 0);
    assert_ne!(
        [conv_px[0], conv_px[1], conv_px[2]],
        [180, 100, 50],
        "Display P3 ICCBased PDF image should convert saturated color to sRGB"
    );
    let gray_px = icc_img.pixel_rgba(1, 0);
    assert!((gray_px[0] as i32 - 128).abs() <= 2);
    assert!((gray_px[1] as i32 - 128).abs() <= 2);
    assert!((gray_px[2] as i32 - 128).abs() <= 2);
}

#[test]
fn pdf_vector_bezier_ctm_clip_extgstate_alpha_cmyk_linewidth_and_form_do() {
    let budget = SecurityBudget::strict_default();

    let form_ops = b"0 1 1 0 k 0 0 30 30 re f";
    let page_ops = concat!(
        "q ",
        "10 10 60 60 re W n ",
        "1 0 0 1 10 10 cm ",
        "/GSHalf gs ",
        "1 0 0 rg ",
        "0 0 80 80 re f ",
        "Q ",
        "q ",
        "1 0 0 1 60 60 cm ",
        "/Fm1 Do ",
        "Q ",
        "q ",
        "6 w ",
        "1 0 0 0 K ",
        "10 90 m 30 115 70 115 90 90 c S ",
        "10 15 m 40 5 50 25 v 80 25 90 15 y S ",
        "Q"
    );

    let pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 120 120] /Contents 2 0 R /Resources << /ExtGState << /GSHalf 3 0 R >> /XObject << /Fm1 4 0 R >> >> >>".to_vec(),
        ),
        (2, stream_obj("/Filter /FlateDecode", &zlib_compress(page_ops.as_bytes()))),
        (3, b"<< /Type /ExtGState /ca 0.5 /CA 0.5 >>".to_vec()),
        (
            4,
            stream_obj(
                "/Type /XObject /Subtype /Form /BBox [0 0 25 25] /Matrix [1 0 0 1 5 5]",
                form_ops,
            ),
        ),
    ]);

    let (img, diag) = decode_image_with_diagnostics(&pdf, &budget).unwrap();
    assert_eq!(diag.status, MediaDecodeStatus::PdfVectorRasterized);
    assert_eq!(diag.warning_code, Some("PGX2-W705-PDF-VECTOR-SUBSET"));
    assert_eq!((img.width, img.height), (120, 120));

    let inside_clipped_alpha = img.pixel_rgba(35, 80);
    assert_eq!(inside_clipped_alpha[0], 255);
    assert!((inside_clipped_alpha[1] as i32 - 128).abs() <= 2);
    assert!((inside_clipped_alpha[2] as i32 - 128).abs() <= 2);

    let outside_clip = img.pixel_rgba(5, 80);
    assert_eq!(outside_clip, [255, 255, 255, 255]);

    let inside_form_cmyk_red = img.pixel_rgba(75, 45);
    assert_eq!(inside_form_cmyk_red, [255, 0, 0, 255]);

    let clipped_by_form_bbox = img.pixel_rgba(92, 45);
    assert_eq!(clipped_by_form_bbox, [255, 255, 255, 255]);

    let mut cyan_curve_pixels = 0usize;
    for y in 4..35u32 {
        for x in 10..95u32 {
            let p = img.pixel_rgba(x, y);
            if p[0] < 80 && p[1] > 180 && p[2] > 180 {
                cyan_curve_pixels += 1;
            }
        }
    }
    assert!(
        cyan_curve_pixels >= 120,
        "expected thick 6pt CMYK cyan cubic Bezier curve pixels, got {cyan_curve_pixels}"
    );
}

#[test]
fn pdf_vector_even_odd_clip_carves_inner_hole() {
    let budget = SecurityBudget::strict_default();
    let ops = "10 10 80 80 re 30 30 40 40 re W* n 0 0 1 rg 0 0 100 100 re f";
    let pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 100 100] /Contents 2 0 R >>".to_vec(),
        ),
        (2, stream_obj("", ops.as_bytes())),
    ]);
    let (img, diag) = decode_image_with_diagnostics(&pdf, &budget).unwrap();
    assert_eq!(diag.status, MediaDecodeStatus::PdfVectorRasterized);
    assert_eq!(img.pixel_rgba(20, 50), [0, 0, 255, 255]);
    assert_eq!(img.pixel_rgba(50, 50), [255, 255, 255, 255]);
    assert_eq!(img.pixel_rgba(5, 5), [255, 255, 255, 255]);
}

#[test]
fn pdf_emits_clean_diagnostics_for_hold4_unsupported_constructs() {
    let budget = SecurityBudget::strict_default();
    let ops = "0 0 1 rg 10 10 30 30 re f /Sh1 sh BT /F1 12 Tf (Hello) Tj ET";
    let pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 80 80] /Contents 2 0 R /Resources << /Shading << /Sh1 3 0 R >> /Font << /F1 4 0 R /F2 5 0 R >> >> >>".to_vec(),
        ),
        (2, stream_obj("", ops.as_bytes())),
        (3, b"<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 80 80] >>".to_vec()),
        (4, b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 10 10] >>".to_vec()),
        (5, b"<< /Type /Font /Subtype /TrueType /FontDescriptor 6 0 R >>".to_vec()),
        (6, b"<< /Type /FontDescriptor /FontFile2 7 0 R >>".to_vec()),
        (7, stream_obj("", b"fake-ttf")),
    ]);
    let (img, diag) = decode_image_with_diagnostics(&pdf, &budget).unwrap();
    assert_eq!(diag.status, MediaDecodeStatus::PdfVectorRasterized);
    let unsup = img
        .text_metadata
        .get("pdf_unsupported_constructs")
        .map(String::as_str)
        .unwrap_or("");
    assert!(
        unsup.contains("Type3 fonts"),
        "missing Type3 diagnostic: {unsup}"
    );
    assert!(
        unsup.contains("Shading patterns"),
        "missing Shading diagnostic: {unsup}"
    );
    assert!(
        unsup.contains("embedded fonts"),
        "missing embedded fonts diagnostic: {unsup}"
    );
    assert!(diag.detail.contains("Type3 fonts"));
    assert!(diag.detail.contains("Shading patterns"));
}

#[test]
fn pdf_adversarial_cyclic_form_and_op_bomb_and_framebuffer_fail_closed() {
    let budget = SecurityBudget::strict_default();

    let cyclic_pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 64 64] /Contents 2 0 R /Resources << /XObject << /FmA 3 0 R /FmB 4 0 R >> >> >>".to_vec(),
        ),
        (2, stream_obj("", b"/FmA Do")),
        (
            3,
            stream_obj(
                "/Type /XObject /Subtype /Form /BBox [0 0 64 64] /Resources << /XObject << /FmB 4 0 R >> >>",
                b"/FmB Do",
            ),
        ),
        (
            4,
            stream_obj(
                "/Type /XObject /Subtype /Form /BBox [0 0 64 64] /Resources << /XObject << /FmA 3 0 R >> >>",
                b"/FmA Do",
            ),
        ),
    ]);
    assert!(
        matches!(
            decode_image_with_diagnostics(&cyclic_pdf, &budget),
            Err(ImageError::Budget(_))
        ),
        "cyclic Form XObject recursion must fail-closed with Budget error"
    );

    let bomb_ops = "0 0 1 1 re f ".repeat(500);
    let op_bomb_pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 64 64] /Contents 2 0 R >>".to_vec(),
        ),
        (2, stream_obj("", bomb_ops.as_bytes())),
    ]);
    let tight_ops_budget = budget.with_max_raster_path_segments(64);
    assert!(
        matches!(
            decode_image_with_diagnostics(&op_bomb_pdf, &tight_ops_budget),
            Err(ImageError::Budget(_))
        ),
        "op-count / segment bomb must fail-closed with Budget error"
    );

    let q_bomb = "q ".repeat(100);
    let q_bomb_pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 64 64] /Contents 2 0 R >>".to_vec(),
        ),
        (2, stream_obj("", q_bomb.as_bytes())),
    ]);
    assert!(
        matches!(
            decode_image_with_diagnostics(&q_bomb_pdf, &budget),
            Err(ImageError::Budget(_))
        ),
        "excessive q graphics-state nesting must fail-closed with Budget error"
    );

    let tight_fb_budget = budget.with_max_raster_framebuffer_pixels(64);
    let simple_vec_pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 40 40] /Contents 2 0 R >>".to_vec(),
        ),
        (2, stream_obj("", b"0 0 10 10 re f")),
    ]);
    assert!(
        matches!(
            decode_image_with_diagnostics(&simple_vec_pdf, &tight_fb_budget),
            Err(ImageError::Budget(_))
        ),
        "vector framebuffer exceeding max_raster_framebuffer_pixels must fail-closed"
    );

    let tight_obj_budget = budget.with_max_pdf_objects(2);
    assert!(
        matches!(
            decode_image_with_diagnostics(&cyclic_pdf, &tight_obj_budget),
            Err(ImageError::Budget(_))
        ),
        "PDF exceeding max_pdf_objects must fail-closed"
    );
}

#[test]
fn pdf_image_matte_unpremultiply_inverted_stencil_png_predictor_and_indexed_stream_icc() {
    let budget = SecurityBudget::strict_default();

    let matted_rgb = vec![128u8, 128, 255];
    let smask_alpha = vec![128u8];
    let pdf_matte = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 32 32] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 3 0 R",
                &matted_rgb,
            ),
        ),
        (
            3,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Matte [1 1 1]",
                &smask_alpha,
            ),
        ),
    ]);
    let (mimg, _) = decode_image_with_diagnostics(&pdf_matte, &budget).unwrap();
    let px = mimg.pixel_rgba(0, 0);
    assert_eq!(px[3], 128);
    assert!(px[0] <= 2 && px[1] <= 2 && px[2] >= 253, "got {px:?}");

    let stencil_bits = vec![0b1000_0000u8];
    let pdf_inv_stencil = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 32 32] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Mask 3 0 R",
                &[10, 20, 30, 40, 50, 60],
            ),
        ),
        (
            3,
            stream_obj(
                "/Type /XObject /Subtype /Image /ImageMask true /Width 2 /Height 1 /BitsPerComponent 1 /Decode [1 0]",
                &stencil_bits,
            ),
        ),
    ]);
    let (simg, _) = decode_image_with_diagnostics(&pdf_inv_stencil, &budget).unwrap();
    assert_eq!(simg.pixel_rgba(0, 0)[3], 255);
    assert_eq!(simg.pixel_rgba(1, 0)[3], 0);

    let png_pred_rows = vec![1u8, 10, 20, 30, 5, 10, 15, 2u8, 1, 2, 3, 4, 5, 6];
    let pdf_pred = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 32 32] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 12 /Colors 3 /BitsPerComponent 8 /Columns 2 >>",
                &zlib_compress(&png_pred_rows),
            ),
        ),
    ]);
    let (pimg, _) = decode_image_with_diagnostics(&pdf_pred, &budget).unwrap();
    assert_eq!(pimg.pixel_rgba(0, 0), [10, 20, 30, 255]);
    assert_eq!(pimg.pixel_rgba(1, 0), [15, 30, 45, 255]);
    assert_eq!(pimg.pixel_rgba(0, 1), [11, 22, 33, 255]);
    assert_eq!(pimg.pixel_rgba(1, 1), [19, 35, 51, 255]);

    let p3_icc = display_p3_icc();
    let palette = vec![180u8, 100, 50, 128, 128, 128];
    let pdf_idx_icc = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 32 32] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 2 /Height 1 /BitsPerComponent 8 /ColorSpace [/Indexed [/ICCBased 3 0 R] 1 4 0 R] /Filter /ASCIIHexDecode",
                b"0001>",
            ),
        ),
        (
            3,
            stream_obj("/N 3 /Filter /FlateDecode", &zlib_compress(&p3_icc)),
        ),
        (4, stream_obj("/Filter /FlateDecode", &zlib_compress(&palette))),
    ]);
    let (iimg, _) = decode_image_with_diagnostics(&pdf_idx_icc, &budget).unwrap();
    assert!(iimg.icc_profile.is_some());
    assert_ne!(
        [
            iimg.pixel_rgba(0, 0)[0],
            iimg.pixel_rgba(0, 0)[1],
            iimg.pixel_rgba(0, 0)[2]
        ],
        [180, 100, 50]
    );
}

#[test]
fn pdf_nested_forms_hold4_placeholder_and_cyclic_colorspace_fail_closed() {
    let budget = SecurityBudget::strict_default();

    let nested_pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 80 80] /Contents [2 0 R] /Resources << /XObject << /Outer 3 0 R >> >> >>".to_vec(),
        ),
        (2, stream_obj("", b"q 1 0 0 1 10 10 cm /Outer Do Q")),
        (
            3,
            stream_obj(
                "/Type /XObject /Subtype /Form /BBox [0 0 60 60] /Resources << /XObject << /Inner 4 0 R >> /ExtGState << /G1 << /ca 0.5 >> >> >>",
                b"/G1 gs 1 0 0 1 10 10 cm /Inner Do",
            ),
        ),
        (
            4,
            stream_obj(
                "/Type /XObject /Subtype /Form /BBox [0 0 30 30]",
                b"0 1 0 rg 0 0 30 30 re f",
            ),
        ),
    ]);
    let (nimg, ndiag) = decode_image_with_diagnostics(&nested_pdf, &budget).unwrap();
    assert_eq!(ndiag.status, MediaDecodeStatus::PdfVectorRasterized);
    let inside_nested = nimg.pixel_rgba(35, 45);
    assert!((inside_nested[0] as i32 - 128).abs() <= 2);
    assert_eq!(inside_nested[1], 255);
    assert!((inside_nested[2] as i32 - 128).abs() <= 2);

    let hold4_only_pdf = build_pdf(&[
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 64 64] /Contents 2 0 R /Resources << /Shading << /S1 3 0 R >> /Font << /F1 4 0 R >> >> >>".to_vec(),
        ),
        (2, stream_obj("", b"/S1 sh")),
        (3, b"<< /ShadingType 2 /ColorSpace /DeviceRGB >>".to_vec()),
        (4, b"<< /Type /Font /Subtype /Type3 >>".to_vec()),
    ]);
    let (pimg, pdiag) = decode_image_with_diagnostics(&hold4_only_pdf, &budget).unwrap();
    assert_eq!(
        pdiag.status,
        MediaDecodeStatus::StructuredFallbackPlaceholder
    );
    assert_eq!(pdiag.warning_code, Some("PGX2-W705-PDF-PASSTHROUGH"));
    assert!(pdiag.detail.contains("Shading patterns"));
    assert!(pdiag.detail.contains("Type3 fonts"));
    assert!(pimg
        .text_metadata
        .contains_key("pdf_unsupported_constructs"));

    let cyclic_cs_pdf = build_pdf(&[
        (1, b"<< /Type /Page /MediaBox [0 0 32 32] >>".to_vec()),
        (
            2,
            stream_obj(
                "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace 3 0 R",
                &[0, 0, 0],
            ),
        ),
        (3, b"4 0 R".to_vec()),
        (4, b"3 0 R".to_vec()),
    ]);
    assert!(
        matches!(
            decode_image_with_diagnostics(&cyclic_cs_pdf, &budget),
            Err(ImageError::Budget(_))
        ),
        "cyclic indirect ColorSpace reference must fail-closed"
    );

    let mut deep_objs: Vec<(u32, Vec<u8>)> = vec![
        (
            1,
            b"<< /Type /Page /MediaBox [0 0 32 32] /Contents 2 0 R /Resources << /XObject << /F0 3 0 R >> >> >>".to_vec(),
        ),
        (2, stream_obj("", b"/F0 Do")),
    ];
    for depth_i in 0..20u32 {
        let obj_id = 3 + depth_i;
        let next_id = obj_id + 1;
        let dict = format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 32 32] /Resources << /XObject << /F{} {} 0 R >> >>",
            depth_i + 1,
            next_id
        );
        let body = format!("/F{} Do", depth_i + 1);
        deep_objs.push((obj_id, stream_obj(&dict, body.as_bytes())));
    }
    deep_objs.push((
        23,
        stream_obj(
            "/Type /XObject /Subtype /Form /BBox [0 0 32 32]",
            b"0 0 10 10 re f",
        ),
    ));
    let deep_form_pdf = build_pdf(&deep_objs);
    assert!(
        matches!(
            decode_image_with_diagnostics(&deep_form_pdf, &budget),
            Err(ImageError::Budget(_))
        ),
        "Form XObject recursion exceeding depth cap must fail-closed"
    );
}
