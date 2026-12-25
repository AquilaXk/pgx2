#![forbid(unsafe_code)]

//! Pure-Rust PNG, JPEG, GIF, TIFF, WebP, HEIC/ISOBMFF header probing and decoding.

/// Submodule `alpha_mask`.
pub mod alpha_mask;
/// Submodule `base64_uri`.
pub mod base64_uri;
/// Submodule `bmp`.
pub mod bmp;
/// Submodule `color_ops`.
pub mod color_ops;
/// Submodule `exif`.
pub mod exif;
/// Submodule `gif`.
pub mod gif;
/// Submodule `header`.
pub mod header;
/// Submodule `jpeg`.
pub mod jpeg;
/// Submodule `png`.
pub mod png;
/// Submodule `resample`.
pub mod resample;
/// Submodule `tiff`.
pub mod tiff;
/// Submodule `zlib`.
pub mod zlib;

pub use alpha_mask::{
    naive_alpha_row_bounds_rgba, rdp_simplify_closed_polygon_q26, AlphaMaskBitGrid,
};
pub use base64_uri::{
    decode_base64, encode_base64, format_data_uri, raw_bytes_to_svg_data_uri_fast,
};
pub use bmp::{decode_bmp, encode_bmp_rgba};
pub use color_ops::{
    apply_image_adjustments, compute_psnr_rgba_db, pixel_fingerprint_fnv1a64,
    premultiply_alpha_in_place, unpremultiply_alpha_in_place, ImageAdjustments,
};
pub use exif::{
    apply_exif_orientation_rgba, build_minimal_exif_tiff_orientation, parse_exif_tiff_block,
    ExifMetadata,
};
pub use gif::{decode_gif, decode_gif_animation, encode_gif_rgba, GifFrame};
pub use header::{
    probe_image_header, sniff_image_format, ChromaSubsampling, ColorModel, ExifOrientation,
    ImageError, ImageFormat, ImageHeader, PhysicalDpi, PNG_SIGNATURE,
};
pub use jpeg::{decode_jpeg, encode_jpeg_rgba};
pub use png::{decode_png, encode_png_rgba};
pub use resample::{
    crop_rgba_image, resample_rgba_image, solve_fitted_rect_pt, ImageScaleFit, ResampleFilter,
};
pub use tiff::{decode_tiff, encode_tiff_rgba, TiffCompression};
pub use zlib::{
    adler32_fast, crc32_png, crc32_png_pair, deflate_compress, inflate_deflate, zlib_compress,
    zlib_decompress,
};

use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;

/// Represents `RasterImage` (raster image) in `pgx2-image`.
#[derive(Debug, Clone, PartialEq)]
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
    /// Executes `new_rgba` on `RasterImage`.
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

    /// Executes `pixel_rgba` on `RasterImage`.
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

    /// Executes `natural_size_pt` on `RasterImage`.
    pub fn natural_size_pt(&self) -> (f32, f32) {
        let dx = self.dpi.x_dpi.max(1.0);
        let dy = self.dpi.y_dpi.max(1.0);
        (
            ((self.width as f32) * 72.0) / dx,
            ((self.height as f32) * 72.0) / dy,
        )
    }

    /// Executes `alpha_bitgrid` on `RasterImage`.
    pub fn alpha_bitgrid(&self, threshold: u8) -> AlphaMaskBitGrid {
        AlphaMaskBitGrid::from_image(self, threshold)
    }

    /// Converts `RasterImage` using `to_png_bytes`.
    pub fn to_png_bytes(&self) -> Result<Vec<u8>, ImageError> {
        encode_png_rgba(self.width, self.height, &self.rgba, Some(self.dpi))
    }

    /// Converts `RasterImage` using `to_jpeg_bytes`.
    pub fn to_jpeg_bytes(&self, quality: u8) -> Result<Vec<u8>, ImageError> {
        encode_jpeg_rgba(self.width, self.height, &self.rgba, quality, Some(self.dpi))
    }

    /// Converts `RasterImage` using `to_tiff_bytes`.
    pub fn to_tiff_bytes(&self, compression: TiffCompression) -> Result<Vec<u8>, ImageError> {
        encode_tiff_rgba(
            self.width,
            self.height,
            &self.rgba,
            compression,
            Some(self.dpi),
        )
    }

    /// Converts `RasterImage` using `to_gif_bytes`.
    pub fn to_gif_bytes(&self) -> Result<Vec<u8>, ImageError> {
        encode_gif_rgba(self.width, self.height, &self.rgba)
    }

    /// Converts `RasterImage` using `to_svg_data_uri`.
    pub fn to_svg_data_uri(&self) -> Result<String, ImageError> {
        let png = self.to_png_bytes()?;
        Ok(format_data_uri(ImageFormat::Png.mime_type(), &png))
    }
}

/// Computes or performs `decode_image` in `pgx2-image`.
pub fn decode_image(bytes: &[u8], budget: &SecurityBudget) -> Result<RasterImage, ImageError> {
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

/// Computes or performs `decode_image_or_passthrough_placeholder` in `pgx2-image`.
pub fn decode_image_or_passthrough_placeholder(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(RasterImage, Option<&'static str>), ImageError> {
    match sniff_image_format(bytes).ok_or(ImageError::UnrecognizedSignature)? {
        ImageFormat::Heic => {
            let hdr = probe_image_header(bytes, budget)?;
            let w = hdr.oriented_width.clamp(1, 512);
            let h = hdr.oriented_height.clamp(1, 512);
            let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
            for y in 0..h {
                for x in 0..w {
                    let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                    let border = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
                    if border {
                        rgba[idx..idx + 4].copy_from_slice(&[148, 163, 184, 255]);
                    } else {
                        rgba[idx..idx + 4].copy_from_slice(&[241, 245, 249, 255]);
                    }
                }
            }
            let mut img = RasterImage::new_rgba(w, h, rgba)?;
            img.format = ImageFormat::Heic;
            img.dpi = hdr.dpi;
            img.text_metadata.insert(
                "passthrough_dimensions".to_string(),
                format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
            );
            Ok((img, Some("PGX2-W704-HEIC-PASSTHROUGH")))
        }
        ImageFormat::PdfVector => {
            let hdr = probe_image_header(bytes, budget)?;
            let w = hdr.oriented_width.clamp(1, 512);
            let h = hdr.oriented_height.clamp(1, 512);
            let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
            for y in 0..h {
                for x in 0..w {
                    let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                    let border = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
                    if border {
                        rgba[idx..idx + 4].copy_from_slice(&[100, 116, 139, 255]);
                    } else {
                        rgba[idx..idx + 4].copy_from_slice(&[248, 250, 252, 255]);
                    }
                }
            }
            let mut img = RasterImage::new_rgba(w, h, rgba)?;
            img.format = ImageFormat::PdfVector;
            img.dpi = hdr.dpi;
            img.text_metadata.insert(
                "passthrough_dimensions".to_string(),
                format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
            );
            Ok((img, Some("PGX2-W705-PDF-PASSTHROUGH")))
        }
        _ => Ok((decode_image(bytes, budget)?, None)),
    }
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
}
