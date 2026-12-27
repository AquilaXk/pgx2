#![forbid(unsafe_code)]

//! End-to-end parity and adversarial tests for `pgx2-image`:
//! EXIF `0x0112` auto-orientation (JPEG APP1 LE/BE & TIFF IFDs, values 1..=8),
//! 4-component CMYK and Adobe YCCK JPEG color conversion to sRGB RGBA8,
//! HEIC/HEIF structured diagnostics, and fail-closed malformed-input rejection.

use pgx2_contracts::SecurityBudget;
use pgx2_image::{
    apply_exif_orientation_rgba, build_minimal_exif_tiff_orientation, decode_image,
    decode_image_with_diagnostics, encode_jpeg_rgba, parse_exif_tiff_block, probe_image_header,
    ColorModel, ExifOrientation, ImageError, ImageFormat, MediaDecodeStatus, PhysicalDpi,
};

fn build_big_endian_exif_orientation(orientation: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[b'M', b'M', 0x00, 0x2A]);
    out.extend_from_slice(&8u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0x0112u16.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&orientation.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out
}

fn inject_jpeg_app1_exif(jpeg: &[u8], exif_tiff: &[u8]) -> Vec<u8> {
    assert!(jpeg.len() >= 2 && jpeg[0] == 0xFF && jpeg[1] == 0xD8);
    let mut out = Vec::with_capacity(jpeg.len() + exif_tiff.len() + 12);
    out.extend_from_slice(&jpeg[..2]);
    let seg_len = (2 + 6 + exif_tiff.len()) as u16;
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(exif_tiff);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn make_asymmetric_quadrant_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let color = match (x < w / 2, y < h / 2) {
                (true, true) => [240, 20, 20, 255],
                (false, true) => [20, 220, 20, 255],
                (true, false) => [20, 40, 240, 255],
                (false, false) => [240, 220, 20, 255],
            };
            let idx = ((y * w + x) * 4) as usize;
            rgba[idx..idx + 4].copy_from_slice(&color);
        }
    }
    rgba
}

fn build_minimal_tiff_with_orientation(w: u32, h: u32, rgba: &[u8], orientation: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[b'I', b'I', 0x2A, 0x00]);
    out.extend_from_slice(&8u32.to_le_bytes());

    let entry_count = 9u16;
    out.extend_from_slice(&entry_count.to_le_bytes());
    let extra_base = 8u32 + 2 + (entry_count as u32) * 12 + 4;
    let bps_off = extra_base;
    let strip_off = bps_off + 8;

    let push_entry = |buf: &mut Vec<u8>, tag: u16, etype: u16, count: u32, val: u32| {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&etype.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&val.to_le_bytes());
    };

    push_entry(&mut out, 0x0100, 4, 1, w);
    push_entry(&mut out, 0x0101, 4, 1, h);
    push_entry(&mut out, 0x0102, 3, 4, bps_off);
    push_entry(&mut out, 0x0103, 3, 1, 1);
    push_entry(&mut out, 0x0106, 3, 1, 2);
    push_entry(&mut out, 0x0111, 4, 1, strip_off);
    push_entry(&mut out, 0x0112, 3, 1, orientation as u32);
    push_entry(&mut out, 0x0115, 3, 1, 4);
    push_entry(&mut out, 0x0117, 4, 1, rgba.len() as u32);
    out.extend_from_slice(&0u32.to_le_bytes());

    for _ in 0..4 {
        out.extend_from_slice(&8u16.to_le_bytes());
    }
    out.extend_from_slice(rgba);
    out
}

fn encode_constant_4comp_jpeg(
    w: u16,
    h: u16,
    c0: u8,
    c1: u8,
    c2: u8,
    c3: u8,
    adobe_transform: u8,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0xFF, 0xD8]);

    let mut app14 = Vec::new();
    app14.extend_from_slice(b"Adobe");
    app14.extend_from_slice(&100u16.to_be_bytes());
    app14.extend_from_slice(&0u16.to_be_bytes());
    app14.extend_from_slice(&0u16.to_be_bytes());
    app14.push(adobe_transform);
    out.extend_from_slice(&[0xFF, 0xEE]);
    out.extend_from_slice(&((app14.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&app14);

    out.extend_from_slice(&[0xFF, 0xDB, 0x00, 67, 0x00]);
    out.extend_from_slice(&[1u8; 64]);

    let mut sof = Vec::new();
    sof.push(8);
    sof.extend_from_slice(&h.to_be_bytes());
    sof.extend_from_slice(&w.to_be_bytes());
    sof.push(4);
    for cid in 1u8..=4 {
        sof.push(cid);
        sof.push(0x11);
        sof.push(0);
    }
    out.extend_from_slice(&[0xFF, 0xC0]);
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

    let mut dht_ac = vec![0x10u8];
    let mut ac_bits = [0u8; 16];
    ac_bits[0] = 1;
    dht_ac.extend_from_slice(&ac_bits);
    dht_ac.push(0x00);
    out.extend_from_slice(&[0xFF, 0xC4]);
    out.extend_from_slice(&((dht_ac.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&dht_ac);

    let mut sos = vec![4u8];
    for cid in 1u8..=4 {
        sos.push(cid);
        sos.push(0x00);
    }
    sos.extend_from_slice(&[0, 63, 0]);
    out.extend_from_slice(&[0xFF, 0xDA]);
    out.extend_from_slice(&((sos.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&sos);

    let mut bit_buf: u32 = 0;
    let mut bit_cnt: u32 = 0;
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

    let mcu_cols = (w as usize).div_ceil(8);
    let mcu_rows = (h as usize).div_ceil(8);
    let targets = [c0, c1, c2, c3];
    let mut prev_dc = [0i32; 4];

    for _ in 0..(mcu_cols * mcu_rows) {
        for ch in 0..4 {
            let dc = ((targets[ch] as i32) - 128) * 8;
            let diff = dc - prev_dc[ch];
            prev_dc[ch] = dc;
            let abs_d = diff.unsigned_abs();
            let cat = if abs_d == 0 {
                0u32
            } else {
                32 - abs_d.leading_zeros()
            };
            push_bits(cat, 4, &mut out, &mut bit_buf, &mut bit_cnt);
            if cat > 0 {
                let bits = if diff < 0 {
                    ((1i32 << cat) - 1 + diff) as u32
                } else {
                    diff as u32
                };
                push_bits(bits, cat, &mut out, &mut bit_buf, &mut bit_cnt);
            }
            push_bits(0, 1, &mut out, &mut bit_buf, &mut bit_cnt);
        }
    }

    if bit_cnt > 0 {
        let pad = 8 - bit_cnt;
        push_bits((1u32 << pad) - 1, pad, &mut out, &mut bit_buf, &mut bit_cnt);
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

#[test]
fn jpeg_and_tiff_auto_orient_all_eight_exif_orientations_le_and_be() {
    let budget = SecurityBudget::strict_default();
    let w = 32u32;
    let h = 16u32;
    let src_rgba = make_asymmetric_quadrant_rgba(w, h);
    let base_jpg = encode_jpeg_rgba(w, h, &src_rgba, 95, None).unwrap();
    let base_dec = decode_image(&base_jpg, &budget).unwrap();

    let all_orients = [
        ExifOrientation::Normal,
        ExifOrientation::FlipHorizontal,
        ExifOrientation::Rotate180,
        ExifOrientation::FlipVertical,
        ExifOrientation::Transpose,
        ExifOrientation::Rotate90Cw,
        ExifOrientation::Transverse,
        ExifOrientation::Rotate270Cw,
    ];

    for orient in all_orients {
        let (exp_w, exp_h, exp_rgba) =
            apply_exif_orientation_rgba(base_dec.width, base_dec.height, &base_dec.rgba, orient);

        let le_exif = build_minimal_exif_tiff_orientation(orient, PhysicalDpi::default());
        let jpg_le = inject_jpeg_app1_exif(&base_jpg, &le_exif);
        let hdr_le = probe_image_header(&jpg_le, &budget).unwrap();
        assert_eq!(hdr_le.orientation, orient);
        assert_eq!(
            (hdr_le.oriented_width, hdr_le.oriented_height),
            (exp_w, exp_h)
        );
        let dec_le = decode_image(&jpg_le, &budget).unwrap();
        assert_eq!((dec_le.width, dec_le.height), (exp_w, exp_h));
        assert_eq!(dec_le.exif_orientation_applied, orient);
        assert_eq!(dec_le.rgba, exp_rgba);

        let be_exif = build_big_endian_exif_orientation(orient as u16);
        let jpg_be = inject_jpeg_app1_exif(&base_jpg, &be_exif);
        let dec_be = decode_image(&jpg_be, &budget).unwrap();
        assert_eq!((dec_be.width, dec_be.height), (exp_w, exp_h));
        assert_eq!(dec_be.exif_orientation_applied, orient);
        assert_eq!(dec_be.rgba, exp_rgba);

        let tiff = build_minimal_tiff_with_orientation(w, h, &src_rgba, orient as u16);
        let (_, _, exp_tiff_rgba) = apply_exif_orientation_rgba(w, h, &src_rgba, orient);
        let dec_tiff = decode_image(&tiff, &budget).unwrap();
        assert_eq!((dec_tiff.width, dec_tiff.height), (exp_w, exp_h));
        assert_eq!(dec_tiff.exif_orientation_applied, orient);
        assert_eq!(dec_tiff.rgba, exp_tiff_rgba);
    }
}

#[test]
fn cmyk_and_adobe_ycck_jpegs_decode_to_accurate_srgb_rgba8() {
    let budget = SecurityBudget::strict_default();

    let cmyk_cases: &[([u8; 4], [u8; 3], &str)] = &[
        ([255, 255, 255, 255], [255, 255, 255], "white"),
        ([255, 255, 255, 0], [0, 0, 0], "black"),
        ([0, 255, 255, 255], [0, 255, 255], "cyan"),
        ([255, 0, 255, 255], [255, 0, 255], "magenta"),
        ([255, 255, 0, 255], [255, 255, 0], "yellow"),
        ([255, 0, 0, 255], [255, 0, 0], "red"),
    ];

    for &(cmyk_inv, exp_rgb, label) in cmyk_cases {
        let jpg =
            encode_constant_4comp_jpeg(8, 8, cmyk_inv[0], cmyk_inv[1], cmyk_inv[2], cmyk_inv[3], 0);
        let hdr = probe_image_header(&jpg, &budget).unwrap();
        assert_eq!(hdr.color_model, ColorModel::Cmyk, "header CMYK {label}");
        let img = decode_image(&jpg, &budget).unwrap();
        assert_eq!(img.original_color_model, ColorModel::Cmyk);
        let px = img.pixel_rgba(4, 4);
        for c in 0..3 {
            assert!(
                (px[c] as i32 - exp_rgb[c] as i32).abs() <= 4,
                "CMYK {label} ch={c}: got {} expected {}",
                px[c],
                exp_rgb[c]
            );
        }
        assert_eq!(px[3], 255);
    }

    let ycck_white = encode_constant_4comp_jpeg(8, 8, 0, 128, 128, 255, 2);
    let hdr_w = probe_image_header(&ycck_white, &budget).unwrap();
    assert_eq!(hdr_w.color_model, ColorModel::Ycck);
    let dec_w = decode_image(&ycck_white, &budget).unwrap();
    assert_eq!(dec_w.original_color_model, ColorModel::Ycck);
    let px_w = dec_w.pixel_rgba(4, 4);
    assert!(px_w[0] >= 250 && px_w[1] >= 250 && px_w[2] >= 250 && px_w[3] == 255);

    let ycck_black = encode_constant_4comp_jpeg(8, 8, 0, 128, 128, 0, 2);
    let dec_b = decode_image(&ycck_black, &budget).unwrap();
    assert_eq!(dec_b.pixel_rgba(4, 4), [0, 0, 0, 255]);

    let ycck_cyan = encode_constant_4comp_jpeg(8, 8, 76, 85, 255, 255, 2);
    let dec_c = decode_image(&ycck_cyan, &budget).unwrap();
    let px_c = dec_c.pixel_rgba(4, 4);
    assert!(px_c[0] <= 10 && px_c[1] >= 245 && px_c[2] >= 245);
}

#[test]
fn heic_and_mif1_emit_clean_structured_diagnostics_without_panic() {
    let budget = SecurityBudget::strict_default();
    let make_box = |btype: &[u8; 4], body: &[u8]| -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(body);
        out
    };

    for brand in [b"heic", b"mif1", b"msf1"] {
        let mut ftyp_body = Vec::new();
        ftyp_body.extend_from_slice(brand);
        ftyp_body.extend_from_slice(&0u32.to_be_bytes());
        ftyp_body.extend_from_slice(b"mif1heic");
        let ftyp = make_box(b"ftyp", &ftyp_body);

        let mut ispe_body = vec![0u8; 12];
        ispe_body[4..8].copy_from_slice(&128u32.to_be_bytes());
        ispe_body[8..12].copy_from_slice(&96u32.to_be_bytes());
        let ispe = make_box(b"ispe", &ispe_body);
        let hvcc = make_box(b"hvcC", &[1, 0, 0, 0]);
        let mut ipco_body = Vec::new();
        ipco_body.extend_from_slice(&ispe);
        ipco_body.extend_from_slice(&hvcc);
        let iprp = make_box(b"iprp", &make_box(b"ipco", &ipco_body));
        let mut meta_body = vec![0, 0, 0, 0];
        meta_body.extend_from_slice(&iprp);
        let meta = make_box(b"meta", &meta_body);

        let mut raw = Vec::new();
        raw.extend_from_slice(&ftyp);
        raw.extend_from_slice(&meta);

        let hdr = probe_image_header(&raw, &budget).unwrap();
        assert_eq!(hdr.format, ImageFormat::Heic);
        assert_eq!((hdr.width, hdr.height), (128, 96));
        assert!(matches!(
            decode_image(&raw, &budget),
            Err(ImageError::UnsupportedFeature(_))
        ));

        let (img, diag) = decode_image_with_diagnostics(&raw, &budget).unwrap();
        assert_eq!(diag.format, ImageFormat::Heic);
        assert_eq!(
            diag.status,
            MediaDecodeStatus::StructuredFallbackPlaceholder
        );
        assert!(diag.warning_code.is_some());
        assert_eq!((img.width, img.height), (128, 96));
    }

    let truncated_ftyp = b"\x00\x00\x00\x14ftypheic\x00\x00\x00\x00mif1";
    assert!(matches!(
        probe_image_header(truncated_ftyp, &budget),
        Err(ImageError::CorruptHeader(_))
    ));
}

#[test]
fn adversarial_malformed_exif_and_cmyk_jpegs_fail_closed() {
    let budget = SecurityBudget::strict_default();

    assert!(parse_exif_tiff_block(b"II\x2A\x00").is_none());
    assert!(parse_exif_tiff_block(b"II\x2A\x00\xFF\xFF\xFF\xFF").is_none());

    let mut huge_count_exif = vec![b'I', b'I', 0x2A, 0x00, 8, 0, 0, 0];
    huge_count_exif.extend_from_slice(&0xFFFFu16.to_le_bytes());
    huge_count_exif.resize(256, 0);
    assert!(parse_exif_tiff_block(&huge_count_exif).is_none());

    let mut self_loop_subifd = vec![b'I', b'I', 0x2A, 0x00, 8, 0, 0, 0];
    self_loop_subifd.extend_from_slice(&2u16.to_le_bytes());
    self_loop_subifd.extend_from_slice(&0x0112u16.to_le_bytes());
    self_loop_subifd.extend_from_slice(&3u16.to_le_bytes());
    self_loop_subifd.extend_from_slice(&1u32.to_le_bytes());
    self_loop_subifd.extend_from_slice(&99u16.to_le_bytes());
    self_loop_subifd.extend_from_slice(&0u16.to_le_bytes());
    self_loop_subifd.extend_from_slice(&0x8769u16.to_le_bytes());
    self_loop_subifd.extend_from_slice(&4u16.to_le_bytes());
    self_loop_subifd.extend_from_slice(&1u32.to_le_bytes());
    self_loop_subifd.extend_from_slice(&8u32.to_le_bytes());
    self_loop_subifd.extend_from_slice(&0u32.to_le_bytes());
    let parsed_loop = parse_exif_tiff_block(&self_loop_subifd).unwrap();
    assert_eq!(parsed_loop.orientation, ExifOrientation::Normal);

    let (ow, oh, obuf) =
        apply_exif_orientation_rgba(u32::MAX, u32::MAX, &[0u8; 4], ExifOrientation::Rotate90Cw);
    assert_eq!((ow, oh, obuf.len()), (u32::MAX, u32::MAX, 4));

    let dup_comp_jpg: Vec<u8> = vec![
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 20, 8, 0, 8, 0, 8, 4, 1, 0x11, 0, 1, 0x11, 0, 3, 0x11, 0, 4,
        0x11, 0, 0xFF, 0xD9,
    ];
    assert!(matches!(
        decode_image(&dup_comp_jpg, &budget),
        Err(ImageError::CorruptHeader(_))
    ));

    let five_comp_jpg: Vec<u8> = vec![
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 23, 8, 0, 8, 0, 8, 5, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4,
        0x11, 0, 5, 0x11, 0, 0xFF, 0xD9,
    ];
    assert!(matches!(
        decode_image(&five_comp_jpg, &budget),
        Err(ImageError::CorruptHeader(_))
    ));

    let mcu_bomb_jpg: Vec<u8> = vec![
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 20, 8, 0, 8, 0, 8, 4, 1, 0x44, 0, 2, 0x44, 0, 3, 0x44, 0, 4,
        0x44, 0, 0xFF, 0xD9,
    ];
    assert!(matches!(
        decode_image(&mcu_bomb_jpg, &budget),
        Err(ImageError::CorruptHeader(_))
    ));

    let cmyk_ok = encode_constant_4comp_jpeg(16, 16, 255, 255, 255, 255, 0);
    let tiny_budget = SecurityBudget::strict_default().with_max_image_pixels(64);
    assert!(matches!(
        decode_image(&cmyk_ok, &tiny_budget),
        Err(ImageError::Budget(_))
    ));
}
