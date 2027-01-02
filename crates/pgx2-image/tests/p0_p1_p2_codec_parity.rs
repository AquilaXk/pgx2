#![forbid(unsafe_code)]

//! Regression and parity tests for PNG `eXIf`, progressive JPEG non-MCU DC scans,
//! ICC v2/v4 Matrix-TRC / PNG `cICP`/`sRGB`/`gAMA`/`cHRM` / HEIF `colr` color conversion,
//! and TIFF planar / JPEG-in-TIFF / YCbCr / 16-bit rounding support.

use pgx2_contracts::SecurityBudget;
use pgx2_image::{
    apply_exif_orientation_rgba, build_minimal_exif_tiff_orientation, compute_psnr_rgba_db,
    crc32_png_pair, decode_image, decode_image_with_diagnostics, decode_jpeg, decode_png,
    decode_tiff, encode_jpeg_rgba, encode_png_rgba, probe_image_header, zlib_compress, ColorModel,
    ExifOrientation, ImageError, MediaDecodeStatus, PhysicalDpi, RasterImage,
};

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

fn srgb_icc() -> Vec<u8> {
    build_matrix_trc_icc(
        [0.436_07, 0.222_50, 0.013_93],
        [0.385_06, 0.716_87, 0.097_10],
        [0.143_07, 0.060_62, 0.714_17],
        [0.950_45, 1.0, 1.089_05],
    )
}

fn inject_png_chunks_after_ihdr(png: &[u8], extra_chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let ihdr_end = 8 + 4 + 4 + 13 + 4;
    let mut out = Vec::with_capacity(png.len() + 256);
    out.extend_from_slice(&png[..ihdr_end]);
    for &(tag, payload) in extra_chunks {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let crc = crc32_png_pair(tag, payload);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    out.extend_from_slice(&png[ihdr_end..]);
    out
}

fn inject_jpeg_app2_icc(jpeg: &[u8], icc: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(jpeg.len() + icc.len() + 32);
    out.extend_from_slice(&jpeg[..2]);
    let seg_len = (2 + 12 + 2 + icc.len()) as u16;
    out.extend_from_slice(&[0xFF, 0xE2]);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(b"ICC_PROFILE\0");
    out.push(1);
    out.push(1);
    out.extend_from_slice(icc);
    out.extend_from_slice(&jpeg[2..]);
    out
}

#[test]
fn png_exif_chunk_decodes_orientation_and_dpi() {
    let budget = SecurityBudget::strict_default();
    let w = 12u32;
    let h = 8u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            rgba[idx] = (x * 20) as u8;
            rgba[idx + 1] = (y * 30) as u8;
            rgba[idx + 2] = 180;
            rgba[idx + 3] = 255;
        }
    }
    let base_png = encode_png_rgba(w, h, &rgba, None).unwrap();
    let exif_blob = build_minimal_exif_tiff_orientation(
        ExifOrientation::Rotate90Cw,
        PhysicalDpi::sanitized(144.0, 144.0),
    );
    let png_with_exif = inject_png_chunks_after_ihdr(&base_png, &[(b"eXIf", &exif_blob)]);

    let hdr = probe_image_header(&png_with_exif, &budget).unwrap();
    assert_eq!(hdr.orientation, ExifOrientation::Rotate90Cw);
    assert_eq!((hdr.width, hdr.height), (12, 8));
    assert_eq!((hdr.oriented_width, hdr.oriented_height), (8, 12));
    assert!((hdr.dpi.x_dpi - 144.0).abs() < 0.1);

    let dec = decode_png(&png_with_exif, &budget).unwrap();
    let (exp_w, exp_h, exp_rgba) =
        apply_exif_orientation_rgba(w, h, &rgba, ExifOrientation::Rotate90Cw);
    assert_eq!((dec.width, dec.height), (exp_w, exp_h));
    assert_eq!(dec.exif_orientation_applied, ExifOrientation::Rotate90Cw);
    assert!((dec.dpi.x_dpi - 144.0).abs() < 0.1);
    assert_eq!(dec.rgba, exp_rgba);
}

fn build_progressive_non_mcu_dc_only_jpeg(
    width: u16,
    height: u16,
    y_h_samp: u8,
    y_v_samp: u8,
    y_block_values: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0xFF, 0xD8]);

    out.extend_from_slice(&[0xFF, 0xDB, 0x00, 67, 0x00]);
    out.extend_from_slice(&[1u8; 64]);

    let mut sof = Vec::new();
    sof.push(8);
    sof.extend_from_slice(&height.to_be_bytes());
    sof.extend_from_slice(&width.to_be_bytes());
    sof.push(3);
    sof.extend_from_slice(&[1, (y_h_samp << 4) | y_v_samp, 0]);
    sof.extend_from_slice(&[2, 0x11, 0]);
    sof.extend_from_slice(&[3, 0x11, 0]);
    out.extend_from_slice(&[0xFF, 0xC2]);
    out.extend_from_slice(&((sof.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&sof);

    let mut dht_dc = vec![0x00u8];
    let mut dc_bits = [0u8; 16];
    dc_bits[3] = 12;
    dht_dc.extend_from_slice(&dc_bits);
    for s in 0u8..12 {
        dht_dc.push(s);
    }
    out.extend_from_slice(&[0xFF, 0xC4]);
    out.extend_from_slice(&((dht_dc.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&dht_dc);

    let encode_dc_scan = |dst: &mut Vec<u8>, cid: u8, block_vals: &[u8]| {
        dst.extend_from_slice(&[0xFF, 0xDA, 0x00, 8, 1, cid, 0x00, 0, 0, 0]);
        let mut bit_buf = 0u32;
        let mut bit_cnt = 0u32;
        let push_bits = |val: u32, len: u32, dst: &mut Vec<u8>, buf: &mut u32, cnt: &mut u32| {
            if len == 0 {
                return;
            }
            *buf = (*buf << len) | (val & ((1u32 << len) - 1));
            *cnt += len;
            while *cnt >= 8 {
                let byte = ((*buf >> (*cnt - 8)) & 0xFF) as u8;
                dst.push(byte);
                if byte == 0xFF {
                    dst.push(0x00);
                }
                *cnt -= 8;
            }
        };
        let mut prev_dc = 0i32;
        for &v in block_vals {
            let dc = ((v as i32) - 128) * 8;
            let diff = dc - prev_dc;
            prev_dc = dc;
            let abs_d = diff.unsigned_abs();
            let cat = if abs_d == 0 {
                0u32
            } else {
                32 - abs_d.leading_zeros()
            };
            push_bits(cat, 4, dst, &mut bit_buf, &mut bit_cnt);
            if cat > 0 {
                let bits = if diff < 0 {
                    ((1i32 << cat) - 1 + diff) as u32
                } else {
                    diff as u32
                };
                push_bits(bits, cat, dst, &mut bit_buf, &mut bit_cnt);
            }
        }
        if bit_cnt > 0 {
            let pad = 8 - bit_cnt;
            push_bits((1u32 << pad) - 1, pad, dst, &mut bit_buf, &mut bit_cnt);
        }
    };

    let c_bx = (width as usize).div_ceil((y_h_samp as usize) * 8);
    let c_by = (height as usize).div_ceil((y_v_samp as usize) * 8);
    let neutral_chroma = vec![128u8; c_bx * c_by];

    encode_dc_scan(&mut out, 1, y_block_values);
    encode_dc_scan(&mut out, 2, &neutral_chroma);
    encode_dc_scan(&mut out, 3, &neutral_chroma);
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

#[test]
fn progressive_jpeg_420_and_422_non_mcu_aligned_dc_scans_decode_cleanly() {
    let budget = SecurityBudget::strict_default();

    let y_vals_420 = [40u8, 100, 160, 70, 130, 190, 90, 150, 220];
    let jpg_420 = build_progressive_non_mcu_dc_only_jpeg(20, 20, 2, 2, &y_vals_420);
    let dec_420 = decode_jpeg(&jpg_420, &budget).unwrap();
    assert_eq!((dec_420.width, dec_420.height), (20, 20));
    for by in 0..3u32 {
        for bx in 0..3u32 {
            let px = dec_420.pixel_rgba((bx * 8 + 2).min(19), (by * 8 + 2).min(19));
            let expected = y_vals_420[(by * 3 + bx) as usize];
            assert!(
                (px[0] as i32 - expected as i32).abs() <= 2,
                "4:2:0 block ({bx},{by}): got {:?}, expected luma {expected}",
                px
            );
        }
    }

    let y_vals_422 = [50u8, 120, 200, 80, 160, 230];
    let jpg_422 = build_progressive_non_mcu_dc_only_jpeg(20, 16, 2, 1, &y_vals_422);
    let dec_422 = decode_jpeg(&jpg_422, &budget).unwrap();
    assert_eq!((dec_422.width, dec_422.height), (20, 16));
    for by in 0..2u32 {
        for bx in 0..3u32 {
            let px = dec_422.pixel_rgba((bx * 8 + 2).min(19), by * 8 + 2);
            let expected = y_vals_422[(by * 3 + bx) as usize];
            assert!(
                (px[0] as i32 - expected as i32).abs() <= 2,
                "4:2:2 block ({bx},{by}): got {:?}, expected luma {expected}",
                px
            );
        }
    }
}

#[test]
fn icc_and_png_color_chunks_convert_display_p3_and_skip_noop_srgb() {
    let budget = SecurityBudget::strict_default();
    let rgba = vec![180u8, 100, 50, 210, 128, 128, 128, 255];
    let base_png = encode_png_rgba(2, 1, &rgba, None).unwrap();

    let p3_icc = display_p3_icc();
    let mut iccp_p3 = b"Display P3\0\0".to_vec();
    iccp_p3.extend_from_slice(&zlib_compress(&p3_icc));
    let png_p3_icc = inject_png_chunks_after_ihdr(&base_png, &[(b"iCCP", &iccp_p3)]);
    let dec_p3_icc = decode_png(&png_p3_icc, &budget).unwrap();
    assert_eq!(dec_p3_icc.icc_profile.as_deref(), Some(p3_icc.as_slice()));
    assert!(dec_p3_icc.pixel_rgba(0, 0)[0] > 180);
    assert!(dec_p3_icc.pixel_rgba(0, 0)[1] < 100);
    assert_eq!(dec_p3_icc.pixel_rgba(0, 0)[3], 210);

    let png_p3_cicp = inject_png_chunks_after_ihdr(&base_png, &[(b"cICP", &[12, 13, 0, 1])]);
    let dec_p3_cicp = decode_png(&png_p3_cicp, &budget).unwrap();
    let p3_cicp_px = dec_p3_cicp.pixel_rgba(0, 0);
    let p3_icc_px = dec_p3_icc.pixel_rgba(0, 0);
    for (ch, (&a, &b)) in p3_cicp_px.iter().zip(p3_icc_px.iter()).enumerate() {
        assert!(
            (a as i32 - b as i32).abs() <= 1,
            "cICP vs iCCP P3 mismatch ch={ch}"
        );
    }

    let srgb_prof = srgb_icc();
    let mut iccp_srgb = b"sRGB\0\0".to_vec();
    iccp_srgb.extend_from_slice(&zlib_compress(&srgb_prof));
    let png_srgb_icc = inject_png_chunks_after_ihdr(&base_png, &[(b"iCCP", &iccp_srgb)]);
    let dec_srgb = decode_png(&png_srgb_icc, &budget).unwrap();
    assert_eq!(dec_srgb.rgba, rgba);
    assert_eq!(dec_srgb.icc_profile.as_deref(), Some(srgb_prof.as_slice()));

    let png_srgb_overrides_gama = inject_png_chunks_after_ihdr(
        &base_png,
        &[(b"sRGB", &[0]), (b"gAMA", &100_000u32.to_be_bytes())],
    );
    let dec_srgb_override = decode_png(&png_srgb_overrides_gama, &budget).unwrap();
    assert_eq!(dec_srgb_override.rgba, rgba);

    let png_linear_gama =
        inject_png_chunks_after_ihdr(&base_png, &[(b"gAMA", &100_000u32.to_be_bytes())]);
    let dec_linear = decode_png(&png_linear_gama, &budget).unwrap();
    assert!(dec_linear.pixel_rgba(1, 0)[0] > 180);

    let mut chrm_p3 = Vec::with_capacity(32);
    for v in [
        31_270u32, 32_900, 68_000, 32_000, 26_500, 69_000, 15_000, 6_000,
    ] {
        chrm_p3.extend_from_slice(&v.to_be_bytes());
    }
    let png_chrm_p3 = inject_png_chunks_after_ihdr(
        &base_png,
        &[(b"gAMA", &45_455u32.to_be_bytes()), (b"cHRM", &chrm_p3)],
    );
    let dec_chrm_p3 = decode_png(&png_chrm_p3, &budget).unwrap();
    assert!(dec_chrm_p3.pixel_rgba(0, 0)[0] > 180);
    assert!(dec_chrm_p3.pixel_rgba(0, 0)[1] < 100);

    let solid_p3 = [180u8, 100, 50, 255].repeat(64);
    let base_jpg = encode_jpeg_rgba(8, 8, &solid_p3, 95, None).unwrap();
    let base_jpg_dec = decode_jpeg(&base_jpg, &budget).unwrap();
    let jpg_p3 = inject_jpeg_app2_icc(&base_jpg, &p3_icc);
    let dec_jpg_p3 = decode_jpeg(&jpg_p3, &budget).unwrap();
    assert_eq!(dec_jpg_p3.icc_profile.as_deref(), Some(p3_icc.as_slice()));
    assert!(
        dec_jpg_p3.pixel_rgba(4, 4)[0] > base_jpg_dec.pixel_rgba(4, 4)[0],
        "JPEG P3 ICC must widen R"
    );
}

#[test]
fn heif_colr_icc_and_nclx_convert_extracted_preview_to_srgb() {
    let budget = SecurityBudget::strict_default();
    let make_box = |btype: &[u8; 4], body: &[u8]| -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(body);
        out
    };

    let preview_rgba = [180u8, 100, 50, 255].repeat(4);
    let preview_png = encode_png_rgba(2, 2, &preview_rgba, None).unwrap();
    let p3_icc = display_p3_icc();

    let mut colr_body = b"rICC".to_vec();
    colr_body.extend_from_slice(&p3_icc);
    let mut ispe_body = vec![0u8; 12];
    ispe_body[4..8].copy_from_slice(&2u32.to_be_bytes());
    ispe_body[8..12].copy_from_slice(&2u32.to_be_bytes());

    let ipco = make_box(
        b"ipco",
        &[make_box(b"ispe", &ispe_body), make_box(b"colr", &colr_body)].concat(),
    );
    let iprp = make_box(b"iprp", &ipco);
    let infe = make_box(b"infe", &[2, 0, 0, 0, 0, 1, 0, 0, b'p', b'n', b'g', b' ']);
    let iinf = make_box(b"iinf", &[vec![0, 0, 0, 0, 0, 1], infe].concat());
    let idat = make_box(b"idat", &preview_png);
    let mut iloc_body = vec![1, 0, 0, 0, 0x44, 0x00, 0, 1];
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&0u16.to_be_bytes());
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&0u32.to_be_bytes());
    iloc_body.extend_from_slice(&(preview_png.len() as u32).to_be_bytes());
    let iloc = make_box(b"iloc", &iloc_body);
    let ftyp = make_box(b"ftyp", b"heic\x00\x00\x00\x00mif1heic");
    let meta = make_box(
        b"meta",
        &[
            vec![0, 0, 0, 0],
            iinf.clone(),
            iprp,
            iloc.clone(),
            idat.clone(),
        ]
        .concat(),
    );
    let heic = [ftyp, meta].concat();

    let (img, diag) = decode_image_with_diagnostics(&heic, &budget).unwrap();
    assert_eq!(diag.status, MediaDecodeStatus::EmbeddedPreviewExtracted);
    assert_eq!(img.icc_profile.as_deref(), Some(p3_icc.as_slice()));
    assert!(img.pixel_rgba(0, 0)[0] > 180);
    assert!(img.pixel_rgba(0, 0)[1] < 100);

    let nclx_body = [b'n', b'c', b'l', b'x', 0, 12, 0, 13, 0, 0, 0x80];
    let ipco_nclx = make_box(
        b"ipco",
        &[make_box(b"ispe", &ispe_body), make_box(b"colr", &nclx_body)].concat(),
    );
    let iprp_nclx = make_box(b"iprp", &ipco_nclx);
    let meta_nclx = make_box(
        b"meta",
        &[vec![0, 0, 0, 0], iinf, iprp_nclx, iloc, idat].concat(),
    );
    let heic_nclx = [
        make_box(b"ftyp", b"heic\x00\x00\x00\x00mif1heic"),
        meta_nclx,
    ]
    .concat();
    let (img_nclx, diag_nclx) = decode_image_with_diagnostics(&heic_nclx, &budget).unwrap();
    assert_eq!(
        diag_nclx.status,
        MediaDecodeStatus::EmbeddedPreviewExtracted
    );
    assert!(img_nclx.pixel_rgba(0, 0)[0] > 180);
    assert!(img_nclx.pixel_rgba(0, 0)[1] < 100);
}

fn build_custom_tiff(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut sorted: Vec<(u16, u16, u32, Vec<u8>)> = entries.to_vec();
    sorted.sort_by_key(|e| e.0);

    let mut out = Vec::new();
    out.extend_from_slice(&[b'I', b'I', 0x2A, 0x00]);
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&(sorted.len() as u16).to_le_bytes());

    let header_end = 8usize + 2 + sorted.len() * 12 + 4;
    let mut ext_data = Vec::new();

    for (tag, etype, count, raw_val) in &sorted {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&etype.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        if raw_val.len() <= 4 {
            let mut padded = [0u8; 4];
            padded[..raw_val.len()].copy_from_slice(raw_val);
            out.extend_from_slice(&padded);
        } else {
            let off = (header_end + ext_data.len()) as u32;
            out.extend_from_slice(&off.to_le_bytes());
            ext_data.extend_from_slice(raw_val);
            if ext_data.len() % 2 != 0 {
                ext_data.push(0);
            }
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&ext_data);
    out
}

#[test]
fn tiff_planar_config_2_ycbcr_jpeg_in_tiff_16bit_rounding_and_icc() {
    let budget = SecurityBudget::strict_default();

    let w = 4u32;
    let h = 2u32;
    let r_plane = vec![10u8, 20, 30, 40, 50, 60, 70, 80];
    let g_plane = vec![100u8, 110, 120, 130, 140, 150, 160, 170];
    let b_plane = vec![200u8, 210, 220, 230, 240, 245, 250, 255];

    let base_off = 8u32 + 2 + 10 * 12 + 4 + 6 + 12 + 12;
    let s0 = base_off;
    let s1 = s0 + r_plane.len() as u32;
    let s2 = s1 + g_plane.len() as u32;

    let mut planar_tiff = build_custom_tiff(&[
        (256, 4, 1, w.to_le_bytes().to_vec()),
        (257, 4, 1, h.to_le_bytes().to_vec()),
        (
            258,
            3,
            3,
            [8u16, 8, 8].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (259, 3, 1, 1u16.to_le_bytes().to_vec()),
        (262, 3, 1, 2u16.to_le_bytes().to_vec()),
        (
            273,
            4,
            3,
            [s0, s1, s2].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (277, 3, 1, 3u16.to_le_bytes().to_vec()),
        (278, 4, 1, h.to_le_bytes().to_vec()),
        (
            279,
            4,
            3,
            [8u32, 8, 8].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (284, 3, 1, 2u16.to_le_bytes().to_vec()),
    ]);
    assert_eq!(planar_tiff.len() as u32, base_off);
    planar_tiff.extend_from_slice(&r_plane);
    planar_tiff.extend_from_slice(&g_plane);
    planar_tiff.extend_from_slice(&b_plane);

    let dec_planar = decode_tiff(&planar_tiff, &budget).unwrap();
    assert_eq!((dec_planar.width, dec_planar.height), (4, 2));
    assert_eq!(dec_planar.pixel_rgba(0, 0), [10, 100, 200, 255]);
    assert_eq!(dec_planar.pixel_rgba(3, 1), [80, 170, 255, 255]);

    let ycbcr_pixels: Vec<u8> = vec![76, 85, 255, 150, 44, 21, 29, 255, 107, 255, 128, 128];
    let ycbcr_off = 8u32 + 2 + 9 * 12 + 4 + 6;
    let mut ycbcr_tiff = build_custom_tiff(&[
        (256, 4, 1, 4u32.to_le_bytes().to_vec()),
        (257, 4, 1, 1u32.to_le_bytes().to_vec()),
        (
            258,
            3,
            3,
            [8u16, 8, 8].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (259, 3, 1, 1u16.to_le_bytes().to_vec()),
        (262, 3, 1, 6u16.to_le_bytes().to_vec()),
        (273, 4, 1, ycbcr_off.to_le_bytes().to_vec()),
        (277, 3, 1, 3u16.to_le_bytes().to_vec()),
        (278, 4, 1, 1u32.to_le_bytes().to_vec()),
        (
            279,
            4,
            1,
            (ycbcr_pixels.len() as u32).to_le_bytes().to_vec(),
        ),
    ]);
    assert_eq!(ycbcr_tiff.len() as u32, ycbcr_off);
    ycbcr_tiff.extend_from_slice(&ycbcr_pixels);

    let ycbcr_hdr = probe_image_header(&ycbcr_tiff, &budget).unwrap();
    assert_eq!(ycbcr_hdr.color_model, ColorModel::YCbCr);
    let dec_ycbcr = decode_tiff(&ycbcr_tiff, &budget).unwrap();
    assert_eq!(dec_ycbcr.original_color_model, ColorModel::YCbCr);
    assert!(dec_ycbcr.pixel_rgba(0, 0)[0] >= 250 && dec_ycbcr.pixel_rgba(0, 0)[1] <= 5);
    assert!(dec_ycbcr.pixel_rgba(1, 0)[1] >= 250 && dec_ycbcr.pixel_rgba(1, 0)[0] <= 5);
    assert!(dec_ycbcr.pixel_rgba(2, 0)[2] >= 250 && dec_ycbcr.pixel_rgba(2, 0)[0] <= 5);
    assert_eq!(dec_ycbcr.pixel_rgba(3, 0), [255, 255, 255, 255]);

    let ycbcr_sub_block: Vec<u8> = vec![76, 76, 76, 76, 85, 255];
    let sub_off = 8u32 + 2 + 10 * 12 + 4 + 6;
    let mut ycbcr_sub_tiff = build_custom_tiff(&[
        (256, 4, 1, 2u32.to_le_bytes().to_vec()),
        (257, 4, 1, 2u32.to_le_bytes().to_vec()),
        (
            258,
            3,
            3,
            [8u16, 8, 8].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (259, 3, 1, 1u16.to_le_bytes().to_vec()),
        (262, 3, 1, 6u16.to_le_bytes().to_vec()),
        (273, 4, 1, sub_off.to_le_bytes().to_vec()),
        (277, 3, 1, 3u16.to_le_bytes().to_vec()),
        (278, 4, 1, 2u32.to_le_bytes().to_vec()),
        (
            279,
            4,
            1,
            (ycbcr_sub_block.len() as u32).to_le_bytes().to_vec(),
        ),
        (
            530,
            3,
            2,
            [2u16, 2].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
    ]);
    assert_eq!(ycbcr_sub_tiff.len() as u32, sub_off);
    ycbcr_sub_tiff.extend_from_slice(&ycbcr_sub_block);
    let dec_sub = decode_tiff(&ycbcr_sub_tiff, &budget).unwrap();
    assert!(dec_sub.pixel_rgba(1, 1)[0] >= 250 && dec_sub.pixel_rgba(1, 1)[1] <= 5);

    let mut src_rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u32 {
        for x in 0..16u32 {
            src_rgba.extend_from_slice(&[(x * 16) as u8, (y * 16) as u8, 120, 255]);
        }
    }
    let jpeg_strip = encode_jpeg_rgba(16, 16, &src_rgba, 95, None).unwrap();
    let p3_icc = display_p3_icc();
    let p3_padded = p3_icc.len() + (p3_icc.len() % 2);
    let jpeg_off = 8u32 + 2 + 10 * 12 + 4 + 6 + p3_padded as u32;
    let mut jpeg_tiff = build_custom_tiff(&[
        (256, 4, 1, 16u32.to_le_bytes().to_vec()),
        (257, 4, 1, 16u32.to_le_bytes().to_vec()),
        (
            258,
            3,
            3,
            [8u16, 8, 8].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (259, 3, 1, 7u16.to_le_bytes().to_vec()),
        (262, 3, 1, 6u16.to_le_bytes().to_vec()),
        (273, 4, 1, jpeg_off.to_le_bytes().to_vec()),
        (277, 3, 1, 3u16.to_le_bytes().to_vec()),
        (278, 4, 1, 16u32.to_le_bytes().to_vec()),
        (279, 4, 1, (jpeg_strip.len() as u32).to_le_bytes().to_vec()),
        (34675, 7, p3_icc.len() as u32, p3_icc.clone()),
    ]);
    assert_eq!(jpeg_tiff.len() as u32, jpeg_off);
    jpeg_tiff.extend_from_slice(&jpeg_strip);
    let dec_jtiff = decode_image(&jpeg_tiff, &budget).unwrap();
    assert_eq!((dec_jtiff.width, dec_jtiff.height), (16, 16));
    assert_eq!(dec_jtiff.icc_profile.as_deref(), Some(p3_icc.as_slice()));

    let jpeg_off_plain = 8u32 + 2 + 9 * 12 + 4 + 6;
    let mut jpeg_tiff_plain = build_custom_tiff(&[
        (256, 4, 1, 16u32.to_le_bytes().to_vec()),
        (257, 4, 1, 16u32.to_le_bytes().to_vec()),
        (
            258,
            3,
            3,
            [8u16, 8, 8].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (259, 3, 1, 7u16.to_le_bytes().to_vec()),
        (262, 3, 1, 6u16.to_le_bytes().to_vec()),
        (273, 4, 1, jpeg_off_plain.to_le_bytes().to_vec()),
        (277, 3, 1, 3u16.to_le_bytes().to_vec()),
        (278, 4, 1, 16u32.to_le_bytes().to_vec()),
        (279, 4, 1, (jpeg_strip.len() as u32).to_le_bytes().to_vec()),
    ]);
    assert_eq!(jpeg_tiff_plain.len() as u32, jpeg_off_plain);
    jpeg_tiff_plain.extend_from_slice(&jpeg_strip);
    let dec_plain = decode_tiff(&jpeg_tiff_plain, &budget).unwrap();
    assert!(compute_psnr_rgba_db(&src_rgba, &dec_plain.rgba, false) > 30.0);

    let vals16: [u16; 4] = [0x0000, 129, 32_767, 65_535];
    let raw16: Vec<u8> = vals16.iter().flat_map(|v| v.to_le_bytes()).collect();
    let off16 = 8u32 + 2 + 9 * 12 + 4;
    let mut tiff16 = build_custom_tiff(&[
        (256, 4, 1, 4u32.to_le_bytes().to_vec()),
        (257, 4, 1, 1u32.to_le_bytes().to_vec()),
        (258, 3, 1, 16u16.to_le_bytes().to_vec()),
        (259, 3, 1, 1u16.to_le_bytes().to_vec()),
        (262, 3, 1, 1u16.to_le_bytes().to_vec()),
        (273, 4, 1, off16.to_le_bytes().to_vec()),
        (277, 3, 1, 1u16.to_le_bytes().to_vec()),
        (278, 4, 1, 1u32.to_le_bytes().to_vec()),
        (279, 4, 1, (raw16.len() as u32).to_le_bytes().to_vec()),
    ]);
    assert_eq!(tiff16.len() as u32, off16);
    tiff16.extend_from_slice(&raw16);
    let dec16 = decode_tiff(&tiff16, &budget).unwrap();
    assert_eq!(dec16.pixel_rgba(0, 0)[0], 0);
    assert_eq!(
        dec16.pixel_rgba(1, 0)[0],
        1,
        "16-bit 129 must round to 1 rather than >> 8 = 0"
    );
    assert_eq!(dec16.pixel_rgba(2, 0)[0], 127);
    assert_eq!(dec16.pixel_rgba(3, 0)[0], 255);

    let tiny_budget = SecurityBudget::strict_default().with_max_entry_bytes(64);
    assert!(matches!(
        decode_tiff(&jpeg_tiff, &tiny_budget),
        Err(ImageError::Budget(_))
    ));

    let sof_pos = jpeg_strip
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .unwrap();
    let mut tables_seg = jpeg_strip[..sof_pos].to_vec();
    tables_seg.extend_from_slice(&[0xFF, 0xD9]);
    let mut abbrev_strip = vec![0xFF, 0xD8];
    abbrev_strip.extend_from_slice(&jpeg_strip[sof_pos..]);
    let tables_padded = tables_seg.len() + (tables_seg.len() % 2);
    let abbrev_off = 8u32 + 2 + 10 * 12 + 4 + 6 + tables_padded as u32;
    let mut abbrev_tiff = build_custom_tiff(&[
        (256, 4, 1, 16u32.to_le_bytes().to_vec()),
        (257, 4, 1, 16u32.to_le_bytes().to_vec()),
        (
            258,
            3,
            3,
            [8u16, 8, 8].iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        (259, 3, 1, 7u16.to_le_bytes().to_vec()),
        (262, 3, 1, 6u16.to_le_bytes().to_vec()),
        (273, 4, 1, abbrev_off.to_le_bytes().to_vec()),
        (277, 3, 1, 3u16.to_le_bytes().to_vec()),
        (278, 4, 1, 16u32.to_le_bytes().to_vec()),
        (
            279,
            4,
            1,
            (abbrev_strip.len() as u32).to_le_bytes().to_vec(),
        ),
        (347, 7, tables_seg.len() as u32, tables_seg.clone()),
    ]);
    assert_eq!(abbrev_tiff.len() as u32, abbrev_off);
    abbrev_tiff.extend_from_slice(&abbrev_strip);
    let dec_abbrev = decode_tiff(&abbrev_tiff, &budget).unwrap();
    assert!(compute_psnr_rgba_db(&src_rgba, &dec_abbrev.rgba, false) > 30.0);

    let _ = RasterImage::new_rgba(1, 1, vec![0, 0, 0, 255]).unwrap();
}
