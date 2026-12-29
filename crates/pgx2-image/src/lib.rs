#![forbid(unsafe_code)]

//! Pure-Rust PNG, JPEG, GIF, TIFF, WebP, HEIC/ISOBMFF header probing and decoding.

mod alpha_mask;
mod base64_uri;
mod bmp;
mod color_ops;
mod exif;
mod gif;
mod header;
mod jpeg;
mod media_container;
mod png;
mod resample;
mod tiff;
mod zlib;

#[doc(hidden)]
pub use alpha_mask::{
    naive_alpha_row_bounds_rgba, rdp_simplify_closed_polygon_q26, AlphaMaskBitGrid,
};
#[doc(hidden)]
pub use base64_uri::{
    decode_base64, encode_base64, format_data_uri, raw_bytes_to_svg_data_uri_fast,
};
#[doc(hidden)]
pub use bmp::{decode_bmp, encode_bmp_rgba};
#[doc(hidden)]
pub use color_ops::{
    apply_image_adjustments, compute_psnr_rgba_db, pixel_fingerprint_fnv1a64,
    premultiply_alpha_in_place, unpremultiply_alpha_in_place, ImageAdjustments,
};
#[doc(hidden)]
pub use exif::{
    apply_exif_orientation_rgba, build_minimal_exif_tiff_orientation, parse_exif_tiff_block,
    ExifMetadata,
};
#[doc(hidden)]
pub use gif::{decode_gif, decode_gif_animation, encode_gif_rgba, GifFrame};
#[doc(hidden)]
pub use header::{probe_image_header, ImageError, ImageFormat, ImageHeader};
#[doc(hidden)]
pub use header::{
    sniff_image_format, ChromaSubsampling, ColorModel, ExifOrientation, PhysicalDpi, PNG_SIGNATURE,
};
#[doc(hidden)]
pub use jpeg::{decode_jpeg, encode_jpeg_rgba};
#[doc(hidden)]
pub use media_container::{inspect_heif_container, HeifContainerInfo};
#[doc(hidden)]
pub use media_container::{MediaContainerDiagnostic, MediaDecodeStatus};
#[doc(hidden)]
pub use png::decode_png;
#[doc(hidden)]
pub use png::encode_png_rgba;
#[doc(hidden)]
pub use resample::{
    crop_rgba_image, resample_rgba_image, solve_fitted_rect_pt, ImageScaleFit, ResampleFilter,
};
#[doc(hidden)]
pub use tiff::{decode_tiff, encode_tiff_rgba, TiffCompression};
#[doc(hidden)]
pub use zlib::{
    adler32_fast, crc32_png, crc32_png_pair, deflate_compress, inflate_deflate, zlib_compress,
    zlib_decompress,
};

use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;

mod facade_exports {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    #[non_exhaustive]
    pub struct RasterImage {
        pub format: ImageFormat,
        pub width: u32,
        pub height: u32,
        pub rgba: Vec<u8>,
        pub original_color_model: ColorModel,
        pub original_bit_depth: u8,
        pub has_alpha: bool,
        pub dpi: PhysicalDpi,
        pub exif_orientation_applied: ExifOrientation,
        pub icc_profile: Option<Vec<u8>>,
        pub text_metadata: BTreeMap<String, String>,
    }

    impl RasterImage {
        pub fn new_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, ImageError> {
            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|p| p.checked_mul(4))
                .ok_or(ImageError::InvalidDimensions { width, height })?;
            if width == 0 || height == 0 || rgba.len() != expected {
                return Err(ImageError::InvalidDimensions { width, height });
            }
            let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
            Ok(Self {
                format: ImageFormat::Png,
                width,
                height,
                rgba,
                original_color_model: if has_alpha {
                    ColorModel::Rgba
                } else {
                    ColorModel::Rgb
                },
                original_bit_depth: 8,
                has_alpha,
                dpi: PhysicalDpi::default(),
                exif_orientation_applied: ExifOrientation::Normal,
                icc_profile: None,
                text_metadata: BTreeMap::new(),
            })
        }

        #[inline]
        pub fn pixel_rgba(&self, x: u32, y: u32) -> [u8; 4] {
            let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
            [
                self.rgba[idx],
                self.rgba[idx + 1],
                self.rgba[idx + 2],
                self.rgba[idx + 3],
            ]
        }

        pub fn natural_size_pt(&self) -> (f32, f32) {
            let dx = self.dpi.x_dpi.max(1.0);
            let dy = self.dpi.y_dpi.max(1.0);
            (
                ((self.width as f32) * 72.0) / dx,
                ((self.height as f32) * 72.0) / dy,
            )
        }

        pub fn alpha_bitgrid(&self, threshold: u8) -> AlphaMaskBitGrid {
            AlphaMaskBitGrid::from_image(self, threshold)
        }

        pub fn to_png_bytes(&self) -> Result<Vec<u8>, ImageError> {
            encode_png_rgba(self.width, self.height, &self.rgba, Some(self.dpi))
        }

        pub fn to_jpeg_bytes(&self, quality: u8) -> Result<Vec<u8>, ImageError> {
            encode_jpeg_rgba(self.width, self.height, &self.rgba, quality, Some(self.dpi))
        }

        pub fn to_tiff_bytes(&self, compression: TiffCompression) -> Result<Vec<u8>, ImageError> {
            encode_tiff_rgba(
                self.width,
                self.height,
                &self.rgba,
                compression,
                Some(self.dpi),
            )
        }

        pub fn to_gif_bytes(&self) -> Result<Vec<u8>, ImageError> {
            encode_gif_rgba(self.width, self.height, &self.rgba)
        }

        pub fn to_svg_data_uri(&self) -> Result<String, ImageError> {
            let png = self.to_png_bytes()?;
            Ok(format_data_uri(ImageFormat::Png.mime_type(), &png))
        }
    }
}

#[doc(hidden)]
pub use facade_exports::RasterImage;

#[doc(hidden)]
pub fn decode_image(bytes: &[u8], budget: &SecurityBudget) -> Result<RasterImage, ImageError> {
    budget.validate()?;
    match sniff_image_format(bytes).ok_or(ImageError::UnrecognizedSignature)? {
        ImageFormat::Png => decode_png(bytes, budget),
        ImageFormat::Jpeg => decode_jpeg(bytes, budget),
        ImageFormat::Tiff => decode_tiff(bytes, budget),
        ImageFormat::Gif => decode_gif(bytes, budget),
        ImageFormat::Bmp => decode_bmp(bytes, budget),
        ImageFormat::Heic => Err(ImageError::UnsupportedFeature(
            "HEIC/HEVC bitstream requires passthrough or decode_image_or_passthrough_placeholder",
        )),
        ImageFormat::PdfVector => Err(ImageError::UnsupportedFeature(
            "PDF vector asset requires passthrough or decode_image_or_passthrough_placeholder",
        )),
    }
}

/// Decodes any supported raster image, or extracts an embedded preview/raster/vector stream
/// from HEIC/ISOBMFF and PDF assets with explicit structured diagnostics (never silent).
#[doc(hidden)]
pub fn decode_image_with_diagnostics(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(RasterImage, MediaContainerDiagnostic), ImageError> {
    budget.validate()?;
    let fmt = sniff_image_format(bytes).ok_or(ImageError::UnrecognizedSignature)?;
    match fmt {
        ImageFormat::Heic => media_container::decode_heic_with_diagnostics(bytes, budget),
        ImageFormat::PdfVector => media_container::decode_pdf_with_diagnostics(bytes, budget),
        other => {
            let img = decode_image(bytes, budget)?;
            let diag = MediaContainerDiagnostic {
                format: other,
                status: MediaDecodeStatus::NativeDecoded,
                warning_code: None,
                container_brand: None,
                codec_fourcc: None,
                embedded_item_count: 1,
                grid_dimensions: None,
                page_count: 1,
                detail: format!(
                    "Native pure-Rust {} decode ({}x{})",
                    other.short_name(),
                    img.width,
                    img.height
                ),
            };
            Ok((img, diag))
        }
    }
}

#[doc(hidden)]
pub fn decode_image_or_passthrough_placeholder(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(RasterImage, Option<&'static str>), ImageError> {
    budget.validate()?;
    let (img, diag) = decode_image_with_diagnostics(bytes, budget)?;
    Ok((img, diag.warning_code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::RectQ26;

    fn make_synthetic_cutout(w: u32, h: u32) -> RasterImage {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let cx = (w as f32) * 0.5;
        let cy = (h as f32) * 0.5;
        let r = (w.min(h) as f32) * 0.36;
        for y in 0..h {
            for x in 0..w {
                let dx = (x as f32) + 0.5 - cx;
                let dy = (y as f32) + 0.5 - cy;
                let idx = ((y * w + x) * 4) as usize;
                if dx * dx + dy * dy <= r * r {
                    rgba[idx] = ((x * 255) / w.max(1)) as u8;
                    rgba[idx + 1] = ((y * 255) / h.max(1)) as u8;
                    rgba[idx + 2] = 190;
                    rgba[idx + 3] = 255;
                }
            }
        }
        RasterImage::new_rgba(w, h, rgba).unwrap()
    }

    #[test]
    fn png_jpeg_tiff_gif_bmp_roundtrip_and_header_probes_match() {
        let budget = SecurityBudget::strict_default();
        let src = make_synthetic_cutout(48, 36);

        let png_bytes = src.to_png_bytes().unwrap();
        let png_hdr = probe_image_header(&png_bytes, &budget).unwrap();
        assert_eq!(png_hdr.format, ImageFormat::Png);
        assert_eq!((png_hdr.width, png_hdr.height), (48, 36));
        assert!(png_hdr.has_alpha);
        let png_dec = decode_image(&png_bytes, &budget).unwrap();
        assert_eq!(png_dec.rgba, src.rgba);

        let jpg_bytes = src.to_jpeg_bytes(92).unwrap();
        let jpg_hdr = probe_image_header(&jpg_bytes, &budget).unwrap();
        assert_eq!(jpg_hdr.format, ImageFormat::Jpeg);
        assert_eq!(jpg_hdr.restart_interval, Some(6));
        let jpg_dec = decode_image(&jpg_bytes, &budget).unwrap();
        assert_eq!((jpg_dec.width, jpg_dec.height), (48, 36));
        assert!(compute_psnr_rgba_db(&src.rgba, &jpg_dec.rgba, false) > 30.0);

        for comp in [
            TiffCompression::Uncompressed,
            TiffCompression::PackBits,
            TiffCompression::Deflate,
        ] {
            let tiff_bytes = src.to_tiff_bytes(comp).unwrap();
            let th = probe_image_header(&tiff_bytes, &budget).unwrap();
            assert_eq!(th.format, ImageFormat::Tiff);
            let td = decode_image(&tiff_bytes, &budget).unwrap();
            assert_eq!(td.rgba, src.rgba);
        }

        let gif_bytes = src.to_gif_bytes().unwrap();
        let gh = probe_image_header(&gif_bytes, &budget).unwrap();
        assert_eq!(gh.format, ImageFormat::Gif);
        assert!(gh.has_alpha);
        let gd = decode_image(&gif_bytes, &budget).unwrap();
        assert_eq!((gd.width, gd.height), (48, 36));
        assert_eq!(gd.pixel_rgba(0, 0)[3], 0);
        assert_eq!(gd.pixel_rgba(24, 18)[3], 255);

        let bmp_bytes = encode_bmp_rgba(src.width, src.height, &src.rgba, None).unwrap();
        let bd = decode_image(&bmp_bytes, &budget).unwrap();
        assert_eq!(bd.rgba, src.rgba);
    }

    #[test]
    fn alpha_mask_bitgrid_matches_naive_scan_dilates_and_extracts_polygon() {
        let img = make_synthetic_cutout(160, 120);
        let grid = img.alpha_bitgrid(128);
        assert!(grid.opaque_pixel_count() > 2000);

        for y in 0..120 {
            let fast = grid.row_x_bounds(y);
            let slow = naive_alpha_row_bounds_rgba(160, 120, &img.rgba, 128, y);
            assert_eq!(fast, slow, "row {} bounds mismatch", y);
        }

        let dilated = grid.dilate_box_radius(4);
        assert!(dilated.opaque_pixel_count() > grid.opaque_pixel_count());

        let poly =
            dilated.extract_wrap_polygon_q26(RectQ26::from_pt_xywh(100.0, 100.0, 160.0, 120.0), 96);
        assert!(
            poly.len() >= 8 && poly.len() <= 80,
            "poly len={}",
            poly.len()
        );
    }

    #[test]
    fn exif_8_way_orientation_and_lanczos2_resampler_preserve_invariants() {
        let mut rgba = vec![0u8; 4 * 2 * 4];
        rgba[0..4].copy_from_slice(&[255, 0, 0, 255]);
        rgba[28..32].copy_from_slice(&[0, 255, 0, 255]);

        let (rw, rh, rot90) = apply_exif_orientation_rgba(4, 2, &rgba, ExifOrientation::Rotate90Cw);
        assert_eq!((rw, rh), (2, 4));
        assert_eq!(&rot90[4..8], &[255, 0, 0, 255]);

        let exif_blob = build_minimal_exif_tiff_orientation(
            ExifOrientation::Rotate90Cw,
            PhysicalDpi::sanitized(144.0, 144.0),
        );
        let parsed = parse_exif_tiff_block(&exif_blob).unwrap();
        assert_eq!(parsed.orientation, ExifOrientation::Rotate90Cw);
        assert!((parsed.dpi.unwrap().x_dpi - 144.0).abs() < 0.1);

        let src = make_synthetic_cutout(64, 64);
        let down = resample_rgba_image(&src, 32, 32, ResampleFilter::Lanczos2).unwrap();
        assert_eq!((down.width, down.height), (32, 32));
        assert_eq!(down.pixel_rgba(16, 16)[3], 255);
    }

    fn make_isobmff_box(btype: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let sz = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(sz as usize);
        out.extend_from_slice(&sz.to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn heic_extracts_embedded_jpeg_preview_and_falls_back_with_diagnostics_without_preview() {
        let budget = SecurityBudget::strict_default();
        let preview_src = make_synthetic_cutout(32, 24);
        let preview_jpg = preview_src.to_jpeg_bytes(90).unwrap();

        let mut ispe_body = vec![0u8; 12];
        ispe_body[4..8].copy_from_slice(&400u32.to_be_bytes());
        ispe_body[8..12].copy_from_slice(&300u32.to_be_bytes());
        let ispe = make_isobmff_box(b"ispe", &ispe_body);
        let hvcc = make_isobmff_box(b"hvcC", &[1, 0, 0, 0]);
        let mut ipco_body = Vec::new();
        ipco_body.extend_from_slice(&ispe);
        ipco_body.extend_from_slice(&hvcc);
        let ipco = make_isobmff_box(b"ipco", &ipco_body);
        let iprp = make_isobmff_box(b"iprp", &ipco);

        let mut infe_body = vec![2, 0, 0, 0];
        infe_body.extend_from_slice(&2u16.to_be_bytes());
        infe_body.extend_from_slice(&0u16.to_be_bytes());
        infe_body.extend_from_slice(b"jpeg");
        let infe = make_isobmff_box(b"infe", &infe_body);
        let mut iinf_body = vec![0, 0, 0, 0];
        iinf_body.extend_from_slice(&1u16.to_be_bytes());
        iinf_body.extend_from_slice(&infe);
        let iinf = make_isobmff_box(b"iinf", &iinf_body);

        let ftyp = make_isobmff_box(b"ftyp", b"heic\x00\x00\x00\x00mif1heic");

        let mut iloc_placeholder = vec![0, 0, 0, 0, 0x44, 0x00, 0, 1];
        iloc_placeholder.extend_from_slice(&2u16.to_be_bytes());
        iloc_placeholder.extend_from_slice(&0u16.to_be_bytes());
        iloc_placeholder.extend_from_slice(&1u16.to_be_bytes());
        iloc_placeholder.extend_from_slice(&0u32.to_be_bytes());
        iloc_placeholder.extend_from_slice(&(preview_jpg.len() as u32).to_be_bytes());
        let iloc_sz = 8 + iloc_placeholder.len();

        let meta_body_len = 4 + iprp.len() + iinf.len() + iloc_sz;
        let mdat_payload_offset = (ftyp.len() + 8 + meta_body_len + 8) as u32;
        let off_pos = iloc_placeholder.len() - 8;
        iloc_placeholder[off_pos..off_pos + 4].copy_from_slice(&mdat_payload_offset.to_be_bytes());
        let iloc = make_isobmff_box(b"iloc", &iloc_placeholder);

        let mut meta_body = vec![0, 0, 0, 0];
        meta_body.extend_from_slice(&iprp);
        meta_body.extend_from_slice(&iinf);
        meta_body.extend_from_slice(&iloc);
        let meta = make_isobmff_box(b"meta", &meta_body);
        let mdat = make_isobmff_box(b"mdat", &preview_jpg);

        let mut heic_with_preview = Vec::new();
        heic_with_preview.extend_from_slice(&ftyp);
        heic_with_preview.extend_from_slice(&meta);
        heic_with_preview.extend_from_slice(&mdat);

        let (img, diag) = decode_image_with_diagnostics(&heic_with_preview, &budget).unwrap();
        assert_eq!(diag.status, MediaDecodeStatus::EmbeddedPreviewExtracted);
        assert_eq!(diag.warning_code, Some("PGX2-W704-HEIC-PREVIEW"));
        assert_eq!((img.width, img.height), (32, 24));
        assert_eq!(
            img.text_metadata
                .get("heif_source_dimensions")
                .map(String::as_str),
            Some("400x300")
        );

        let mut meta_no_preview = vec![0, 0, 0, 0];
        meta_no_preview.extend_from_slice(&iprp);
        let mut heic_raw = Vec::new();
        heic_raw.extend_from_slice(&ftyp);
        heic_raw.extend_from_slice(&make_isobmff_box(b"meta", &meta_no_preview));

        let (ph, pdiag) = decode_image_with_diagnostics(&heic_raw, &budget).unwrap();
        assert_eq!(
            pdiag.status,
            MediaDecodeStatus::StructuredFallbackPlaceholder
        );
        assert_eq!(pdiag.warning_code, Some("PGX2-W704-HEIC-PASSTHROUGH"));
        assert_eq!(pdiag.codec_fourcc.as_deref(), Some("hvc1"));
        assert_eq!((ph.width, ph.height), (400, 300));
    }

    #[test]
    fn pdf_extracts_embedded_raster_xobject_rasterizes_vectors_and_reports_unsupported_filters() {
        let budget = SecurityBudget::strict_default();

        let mut rgb_raw = vec![0u8; 16 * 12 * 3];
        for i in 0..(16 * 12) {
            rgb_raw[i * 3] = 220;
            rgb_raw[i * 3 + 1] = 40;
            rgb_raw[i * 3 + 2] = 60;
        }
        let zdata = zlib_compress(&rgb_raw);
        let mut pdf_img = Vec::new();
        pdf_img.extend_from_slice(
            b"%PDF-1.7\n1 0 obj\n<< /Type /Page /MediaBox [0 0 160 120] >>\nendobj\n2 0 obj\n<< /Type /XObject /Subtype /Image /Width 16 /Height 12 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Filter /FlateDecode /Length ",
        );
        pdf_img.extend_from_slice(zdata.len().to_string().as_bytes());
        pdf_img.extend_from_slice(b" >>\nstream\n");
        pdf_img.extend_from_slice(&zdata);
        pdf_img.extend_from_slice(b"\nendstream\nendobj\n%%EOF");

        let (img, diag) = decode_image_with_diagnostics(&pdf_img, &budget).unwrap();
        assert_eq!(diag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
        assert_eq!(diag.warning_code, None);
        assert_eq!((img.width, img.height), (16, 12));
        assert_eq!(img.pixel_rgba(8, 6), [220, 40, 60, 255]);

        let pdf_vec = b"%PDF-1.7\n1 0 obj\n<< /Type /Page /MediaBox [0 0 100 100] >>\nendobj\n2 0 obj\n<< /Length 36 >>\nstream\n0.1 0.5 0.9 rg\n10 10 80 80 re f\nendstream\nendobj\n%%EOF";
        let (vimg, vdiag) = decode_image_with_diagnostics(pdf_vec, &budget).unwrap();
        assert_eq!(vdiag.status, MediaDecodeStatus::PdfVectorRasterized);
        assert_eq!((vimg.width, vimg.height), (100, 100));
        assert_eq!(vimg.pixel_rgba(50, 50)[2], 230);

        let pdf_jpx = b"%PDF-1.7\n1 0 obj\n<< /Type /Page /MediaBox [0 0 200 120] >>\nendobj\n2 0 obj\n<< /Type /XObject /Subtype /Image /Width 20 /Height 20 /Filter /JPXDecode /Length 4 >>\nstream\n1234\nendstream\nendobj\n%%EOF";
        let (_, jdiag) = decode_image_with_diagnostics(pdf_jpx, &budget).unwrap();
        assert_eq!(
            jdiag.status,
            MediaDecodeStatus::StructuredFallbackPlaceholder
        );
        assert_eq!(jdiag.warning_code, Some("PGX2-W705-PDF-PASSTHROUGH"));
        assert!(jdiag.detail.contains("JPXDecode"));
    }
}
