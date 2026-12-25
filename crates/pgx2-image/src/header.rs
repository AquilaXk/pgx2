#![forbid(unsafe_code)]

use crate::exif::{parse_exif_tiff_block, ExifMetadata};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::fmt;

/// Enumerates `ImageFormat` variants for `header`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Tiff,
    Gif,
    Bmp,
    Heic,
    PdfVector,
}

impl ImageFormat {
    /// Executes `mime_type` on `ImageFormat`.
    pub const fn mime_type(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Tiff => "image/tiff",
            ImageFormat::Gif => "image/gif",
            ImageFormat::Bmp => "image/bmp",
            ImageFormat::Heic => "image/heic",
            ImageFormat::PdfVector => "application/pdf",
        }
    }

    /// Executes `short_name` on `ImageFormat`.
    pub const fn short_name(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpeg",
            ImageFormat::Tiff => "tiff",
            ImageFormat::Gif => "gif",
            ImageFormat::Bmp => "bmp",
            ImageFormat::Heic => "heic",
            ImageFormat::PdfVector => "pdf",
        }
    }

    /// Returns whether `ImageFormat` satisfies `is_svg_native_embed`.
    pub const fn is_svg_native_embed(self) -> bool {
        matches!(
            self,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif
        )
    }

    /// Returns whether `ImageFormat` satisfies `is_passthrough_container`.
    pub const fn is_passthrough_container(self) -> bool {
        matches!(self, ImageFormat::Heic | ImageFormat::PdfVector)
    }
}

/// Enumerates `ColorModel` variants for `header`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorModel {
    Grayscale,
    GrayAlpha,
    Rgb,
    Rgba,
    IndexedPalette,
    YCbCr,
    Cmyk,
    Ycck,
}

impl ColorModel {
    /// Returns whether `ColorModel` satisfies `has_alpha`.
    pub const fn has_alpha(self) -> bool {
        matches!(self, ColorModel::GrayAlpha | ColorModel::Rgba)
    }

    /// Executes `channel_count` on `ColorModel`.
    pub const fn channel_count(self) -> u8 {
        match self {
            ColorModel::Grayscale | ColorModel::IndexedPalette => 1,
            ColorModel::GrayAlpha => 2,
            ColorModel::Rgb | ColorModel::YCbCr => 3,
            ColorModel::Rgba | ColorModel::Cmyk | ColorModel::Ycck => 4,
        }
    }
}

/// Enumerates `ExifOrientation` variants for `header`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExifOrientation {
    #[default]
    Normal = 1,
    FlipHorizontal = 2,
    Rotate180 = 3,
    FlipVertical = 4,
    Transpose = 5,
    Rotate90Cw = 6,
    Transverse = 7,
    Rotate270Cw = 8,
}

impl ExifOrientation {
    /// Constructs `ExifOrientation` via `from_u16`.
    pub const fn from_u16(v: u16) -> Self {
        match v {
            2 => ExifOrientation::FlipHorizontal,
            3 => ExifOrientation::Rotate180,
            4 => ExifOrientation::FlipVertical,
            5 => ExifOrientation::Transpose,
            6 => ExifOrientation::Rotate90Cw,
            7 => ExifOrientation::Transverse,
            8 => ExifOrientation::Rotate270Cw,
            _ => ExifOrientation::Normal,
        }
    }

    /// Executes `swaps_axes` on `ExifOrientation`.
    pub const fn swaps_axes(self) -> bool {
        matches!(
            self,
            ExifOrientation::Transpose
                | ExifOrientation::Rotate90Cw
                | ExifOrientation::Transverse
                | ExifOrientation::Rotate270Cw
        )
    }

    /// Executes `oriented_dimensions` on `ExifOrientation`.
    pub const fn oriented_dimensions(self, width: u32, height: u32) -> (u32, u32) {
        if self.swaps_axes() {
            (height, width)
        } else {
            (width, height)
        }
    }
}

/// Enumerates `ChromaSubsampling` variants for `header`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromaSubsampling {
    None444,
    Horiz422,
    Both420,
    Vert440,
    Custom(u8, u8),
}

/// Represents `PhysicalDpi` (physical dpi) in `header`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalDpi {
    pub x_dpi: f32,
    pub y_dpi: f32,
}

impl Default for PhysicalDpi {
    fn default() -> Self {
        Self {
            x_dpi: 72.0,
            y_dpi: 72.0,
        }
    }
}

impl PhysicalDpi {
    /// Executes `sanitized` on `PhysicalDpi`.
    pub fn sanitized(x_dpi: f32, y_dpi: f32) -> Self {
        let sx = if x_dpi.is_finite() && (1.0..=9600.0).contains(&x_dpi) {
            x_dpi
        } else {
            72.0
        };
        let sy = if y_dpi.is_finite() && (1.0..=9600.0).contains(&y_dpi) {
            y_dpi
        } else {
            sx
        };
        Self {
            x_dpi: sx,
            y_dpi: sy,
        }
    }
}

/// Represents `ImageHeader` (image header) in `header`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageHeader {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub oriented_width: u32,
    pub oriented_height: u32,
    pub bit_depth: u8,
    pub color_model: ColorModel,
    pub has_alpha: bool,
    pub is_progressive_or_interlaced: bool,
    pub frame_count: u32,
    pub orientation: ExifOrientation,
    pub dpi: PhysicalDpi,
    pub subsampling: Option<ChromaSubsampling>,
    pub restart_interval: Option<u16>,
    pub has_icc_profile: bool,
}

impl ImageHeader {
    /// Executes `natural_size_pt` on `ImageHeader`.
    pub fn natural_size_pt(&self) -> (f32, f32) {
        let dx = self.dpi.x_dpi.max(1.0);
        let dy = self.dpi.y_dpi.max(1.0);
        let w_pt = ((self.oriented_width as f32) * 72.0) / dx;
        let h_pt = ((self.oriented_height as f32) * 72.0) / dy;
        (w_pt, h_pt)
    }

    /// Executes `pixel_count` on `ImageHeader`.
    pub fn pixel_count(&self) -> u64 {
        (self.width as u64).saturating_mul(self.height as u64)
    }
}

/// Enumerates `ImageError` variants for `header`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    UnrecognizedSignature,
    UnexpectedEof(&'static str),
    CorruptHeader(&'static str),
    UnsupportedFeature(&'static str),
    ChecksumMismatch {
        context: &'static str,
        expected: u32,
        actual: u32,
    },
    EntropyDecodeFault(&'static str),
    InvalidDimensions {
        width: u32,
        height: u32,
    },
    Budget(BudgetViolation),
}

impl From<BudgetViolation> for ImageError {
    fn from(b: BudgetViolation) -> Self {
        ImageError::Budget(b)
    }
}

impl ImageError {
    /// Executes `code` on `ImageError`.
    pub const fn code(&self) -> &'static str {
        match self {
            ImageError::UnrecognizedSignature => "PGX2-E701",
            ImageError::UnexpectedEof(_) => "PGX2-E702",
            ImageError::CorruptHeader(_) => "PGX2-E703",
            ImageError::UnsupportedFeature(_) => "PGX2-E704",
            ImageError::ChecksumMismatch { .. } => "PGX2-E705",
            ImageError::EntropyDecodeFault(_) => "PGX2-E706",
            ImageError::InvalidDimensions { .. } => "PGX2-E707",
            ImageError::Budget(b) => b.code(),
        }
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::UnrecognizedSignature => {
                write!(f, "[{}] unrecognized image signature", self.code())
            }
            ImageError::UnexpectedEof(ctx) => {
                write!(f, "[{}] unexpected EOF in {}", self.code(), ctx)
            }
            ImageError::CorruptHeader(ctx) => {
                write!(f, "[{}] corrupt image header: {}", self.code(), ctx)
            }
            ImageError::UnsupportedFeature(ctx) => {
                write!(f, "[{}] unsupported image feature: {}", self.code(), ctx)
            }
            ImageError::ChecksumMismatch {
                context,
                expected,
                actual,
            } => write!(
                f,
                "[{}] {} checksum mismatch (expected 0x{:08X}, got 0x{:08X})",
                self.code(),
                context,
                expected,
                actual
            ),
            ImageError::EntropyDecodeFault(ctx) => {
                write!(f, "[{}] entropy decode fault: {}", self.code(), ctx)
            }
            ImageError::InvalidDimensions { width, height } => write!(
                f,
                "[{}] invalid image dimensions {}x{}",
                self.code(),
                width,
                height
            ),
            ImageError::Budget(b) => write!(f, "{}", b),
        }
    }
}

impl std::error::Error for ImageError {}

/// Constant `PNG_SIGNATURE` (PNG SIGNATURE).
pub const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Computes or performs `sniff_image_format` in `header`.
pub fn sniff_image_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() >= 8 && bytes[..8] == PNG_SIGNATURE {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 4
        && ((bytes[..4] == [b'I', b'I', 0x2A, 0x00]) || (bytes[..4] == [b'M', b'M', 0x00, 0x2A]))
    {
        return Some(ImageFormat::Tiff);
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.len() >= 2 && bytes[0] == b'B' && bytes[1] == b'M' {
        return Some(ImageFormat::Bmp);
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && is_heif_brand_box(bytes) {
        return Some(ImageFormat::Heic);
    }
    if bytes.len() >= 5 && &bytes[..5] == b"%PDF-" {
        return Some(ImageFormat::PdfVector);
    }
    None
}

fn is_heif_brand_box(bytes: &[u8]) -> bool {
    let ftyp_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = ftyp_len.clamp(12, bytes.len().min(128));
    let matches_heic = |tag: &[u8]| -> bool {
        matches!(
            tag,
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"heim" | b"heis"
        )
    };
    if matches_heic(&bytes[8..12]) {
        return true;
    }
    let mut off = 16usize;
    while off + 4 <= end {
        if matches_heic(&bytes[off..off + 4]) {
            return true;
        }
        off += 4;
    }
    false
}

/// Computes or performs `probe_image_header` in `header`.
pub fn probe_image_header(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<ImageHeader, ImageError> {
    budget.check_entry_bytes(bytes.len())?;
    match sniff_image_format(bytes).ok_or(ImageError::UnrecognizedSignature)? {
        ImageFormat::Png => probe_png_header(bytes, budget),
        ImageFormat::Jpeg => probe_jpeg_header(bytes, budget),
        ImageFormat::Tiff => probe_tiff_header(bytes, budget),
        ImageFormat::Gif => probe_gif_header(bytes, budget),
        ImageFormat::Bmp => probe_bmp_header(bytes, budget),
        ImageFormat::Heic => probe_heic_header(bytes, budget),
        ImageFormat::PdfVector => probe_pdf_vector_header(bytes, budget),
    }
}

fn probe_png_header(bytes: &[u8], budget: &SecurityBudget) -> Result<ImageHeader, ImageError> {
    if bytes.len() < 33 || bytes[..8] != PNG_SIGNATURE {
        return Err(ImageError::UnexpectedEof("PNG header"));
    }
    let first_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if &bytes[12..16] != b"IHDR" || first_len != 13 {
        return Err(ImageError::CorruptHeader("PNG missing 13-byte IHDR"));
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    budget.check_image_dimensions(width, height)?;

    let bit_depth = bytes[24];
    let color_type = bytes[25];
    let comp_method = bytes[26];
    let filter_method = bytes[27];
    let interlace = bytes[28];

    if comp_method != 0 || filter_method != 0 || interlace > 1 {
        return Err(ImageError::CorruptHeader(
            "PNG invalid compression/filter/interlace",
        ));
    }

    let valid_depth = match color_type {
        0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(bit_depth, 8 | 16),
        3 => matches!(bit_depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    if !valid_depth {
        return Err(ImageError::CorruptHeader(
            "PNG invalid bit_depth for color_type",
        ));
    }

    let color_model = match color_type {
        0 => ColorModel::Grayscale,
        2 => ColorModel::Rgb,
        3 => ColorModel::IndexedPalette,
        4 => ColorModel::GrayAlpha,
        6 => ColorModel::Rgba,
        _ => return Err(ImageError::CorruptHeader("PNG unknown color_type")),
    };

    let mut has_alpha = color_model.has_alpha();
    let mut dpi = PhysicalDpi::default();
    let mut orientation = ExifOrientation::Normal;
    let mut has_icc = false;
    let mut frame_count = 1u32;

    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let clen = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let ctype = [
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ];
        let data_start = pos + 8;
        let data_end = match data_start.checked_add(clen) {
            Some(e) if e + 4 <= bytes.len() => e,
            _ => break,
        };
        let chunk = &bytes[data_start..data_end];
        match &ctype {
            b"tRNS" => {
                has_alpha = true;
            }
            b"pHYs" if chunk.len() == 9 => {
                let ppu_x = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let ppu_y = u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                let unit = chunk[8];
                if unit == 1 && ppu_x > 0 && ppu_y > 0 {
                    dpi = PhysicalDpi::sanitized((ppu_x as f32) * 0.0254, (ppu_y as f32) * 0.0254);
                }
            }
            b"eXIF" => {
                if let Some(ex) = parse_exif_tiff_block(chunk) {
                    orientation = ex.orientation;
                    if let Some(edpi) = ex.dpi {
                        dpi = edpi;
                    }
                }
            }
            b"iCCP" => {
                has_icc = true;
            }
            b"acTL" if chunk.len() >= 4 => {
                let nf = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if nf > 0 {
                    frame_count = nf;
                }
            }
            b"IDAT" | b"IEND" => break,
            _ => {}
        }
        pos = data_end + 4;
    }

    let (oriented_width, oriented_height) = orientation.oriented_dimensions(width, height);
    Ok(ImageHeader {
        format: ImageFormat::Png,
        width,
        height,
        oriented_width,
        oriented_height,
        bit_depth,
        color_model,
        has_alpha,
        is_progressive_or_interlaced: interlace == 1,
        frame_count,
        orientation,
        dpi,
        subsampling: None,
        restart_interval: None,
        has_icc_profile: has_icc,
    })
}

fn probe_jpeg_header(bytes: &[u8], budget: &SecurityBudget) -> Result<ImageHeader, ImageError> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(ImageError::CorruptHeader("JPEG missing SOI"));
    }

    let mut pos = 2usize;
    let mut dpi = PhysicalDpi::default();
    let mut has_explicit_exif_dpi = false;
    let mut orientation = ExifOrientation::Normal;
    let mut restart_interval: Option<u16> = None;
    let mut has_icc = false;
    let mut adobe_transform: Option<u8> = None;
    let mut sof_found: Option<(u8, u32, u32, usize, Option<ChromaSubsampling>, bool)> = None;

    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;

        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if pos + 2 > bytes.len() {
            return Err(ImageError::UnexpectedEof("JPEG segment length"));
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            return Err(ImageError::UnexpectedEof("JPEG segment payload"));
        }
        let payload = &bytes[pos + 2..pos + seg_len];

        match marker {
            0xE0 if payload.len() >= 12 && &payload[..5] == b"JFIF\0" => {
                let units = payload[7];
                let xd = u16::from_be_bytes([payload[8], payload[9]]) as f32;
                let yd = u16::from_be_bytes([payload[10], payload[11]]) as f32;
                if !has_explicit_exif_dpi && xd > 0.0 && yd > 0.0 {
                    if units == 1 {
                        dpi = PhysicalDpi::sanitized(xd, yd);
                    } else if units == 2 {
                        dpi = PhysicalDpi::sanitized(xd * 2.54, yd * 2.54);
                    }
                }
            }
            0xE1 if payload.len() >= 6 && &payload[..6] == b"Exif\0\0" => {
                if let Some(ex) = parse_exif_tiff_block(&payload[6..]) {
                    orientation = ex.orientation;
                    if let Some(edpi) = ex.dpi {
                        dpi = edpi;
                        has_explicit_exif_dpi = true;
                    }
                }
            }
            0xE2 if payload.len() >= 14 && &payload[..12] == b"ICC_PROFILE\0" => {
                has_icc = true;
            }
            0xEE if payload.len() >= 12 && &payload[..5] == b"Adobe" => {
                adobe_transform = Some(payload[11]);
            }
            0xDD if payload.len() == 2 => {
                let ri = u16::from_be_bytes([payload[0], payload[1]]);
                if ri > 0 {
                    restart_interval = Some(ri);
                }
            }
            0xC0..=0xC2 => {
                if payload.len() < 6 {
                    return Err(ImageError::CorruptHeader("JPEG truncated SOF"));
                }
                let precision = payload[0];
                let height = u16::from_be_bytes([payload[1], payload[2]]) as u32;
                let width = u16::from_be_bytes([payload[3], payload[4]]) as u32;
                let ncomp = payload[5] as usize;
                budget.check_image_dimensions(width, height)?;
                if payload.len() < 6 + ncomp * 3 {
                    return Err(ImageError::CorruptHeader("JPEG SOF component table"));
                }
                if !matches!(ncomp, 1 | 3 | 4) {
                    return Err(ImageError::UnsupportedFeature("JPEG component count"));
                }
                let subsampling = if ncomp == 3 {
                    let s0 = payload[7];
                    let s1 = payload[10];
                    let s2 = payload[13];
                    let h0 = s0 >> 4;
                    let v0 = s0 & 0x0F;
                    if s1 == 0x11 && s2 == 0x11 {
                        Some(match (h0, v0) {
                            (1, 1) => ChromaSubsampling::None444,
                            (2, 1) => ChromaSubsampling::Horiz422,
                            (2, 2) => ChromaSubsampling::Both420,
                            (1, 2) => ChromaSubsampling::Vert440,
                            _ => ChromaSubsampling::Custom(h0, v0),
                        })
                    } else {
                        Some(ChromaSubsampling::Custom(h0, v0))
                    }
                } else {
                    None
                };
                sof_found = Some((precision, width, height, ncomp, subsampling, marker == 0xC2));
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err(ImageError::UnsupportedFeature(
                    "JPEG lossless or arithmetic coding",
                ));
            }
            _ => {}
        }
        pos += seg_len;
    }

    let (precision, width, height, ncomp, subsampling, is_prog) = sof_found.ok_or(
        ImageError::CorruptHeader("JPEG missing SOF0/SOF1/SOF2 frame"),
    )?;
    let color_model = match ncomp {
        1 => ColorModel::Grayscale,
        3 => match adobe_transform {
            Some(0) => ColorModel::Rgb,
            _ => ColorModel::YCbCr,
        },
        _ => match adobe_transform {
            Some(2) => ColorModel::Ycck,
            _ => ColorModel::Cmyk,
        },
    };
    let (oriented_width, oriented_height) = orientation.oriented_dimensions(width, height);
    Ok(ImageHeader {
        format: ImageFormat::Jpeg,
        width,
        height,
        oriented_width,
        oriented_height,
        bit_depth: precision,
        color_model,
        has_alpha: false,
        is_progressive_or_interlaced: is_prog,
        frame_count: 1,
        orientation,
        dpi,
        subsampling,
        restart_interval,
        has_icc_profile: has_icc,
    })
}

fn probe_tiff_header(bytes: &[u8], budget: &SecurityBudget) -> Result<ImageHeader, ImageError> {
    if bytes.len() < 8 {
        return Err(ImageError::UnexpectedEof("TIFF header"));
    }
    let le = match &bytes[..4] {
        [b'I', b'I', 0x2A, 0x00] => true,
        [b'M', b'M', 0x00, 0x2A] => false,
        _ => return Err(ImageError::CorruptHeader("TIFF endianness magic")),
    };
    let rd_u16 = |off: usize| -> Result<u16, ImageError> {
        if off + 2 > bytes.len() {
            return Err(ImageError::UnexpectedEof("TIFF u16"));
        }
        Ok(if le {
            u16::from_le_bytes([bytes[off], bytes[off + 1]])
        } else {
            u16::from_be_bytes([bytes[off], bytes[off + 1]])
        })
    };
    let rd_u32 = |off: usize| -> Result<u32, ImageError> {
        if off + 4 > bytes.len() {
            return Err(ImageError::UnexpectedEof("TIFF u32"));
        }
        let b = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
        Ok(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };

    let ifd_off = rd_u32(4)? as usize;
    if ifd_off + 2 > bytes.len() {
        return Err(ImageError::UnexpectedEof("TIFF IFD0"));
    }
    let entry_count = rd_u16(ifd_off)? as usize;
    if ifd_off + 2 + entry_count * 12 > bytes.len() {
        return Err(ImageError::UnexpectedEof("TIFF IFD entries"));
    }

    let mut width = 0u32;
    let mut height = 0u32;
    let mut bit_depth = 8u8;
    let mut photometric = 2u16;
    let mut samples_per_pixel = 1u16;
    let mut extra_samples = 0u16;
    let mut orientation = ExifOrientation::Normal;
    let mut x_res: Option<f32> = None;
    let mut y_res: Option<f32> = None;
    let mut res_unit = 2u16;
    let mut has_icc = false;

    let read_scalar = |etype: u16, count: u32, val_off: usize| -> Result<u32, ImageError> {
        if count == 0 {
            return Ok(0);
        }
        match etype {
            1 => Ok(bytes[val_off] as u32),
            3 => Ok(rd_u16(val_off)? as u32),
            4 => rd_u32(val_off),
            _ => Ok(0),
        }
    };

    for i in 0..entry_count {
        let e = ifd_off + 2 + i * 12;
        let tag = rd_u16(e)?;
        let etype = rd_u16(e + 2)?;
        let count = rd_u32(e + 4)?;
        let v_pos = e + 8;

        match tag {
            256 => width = read_scalar(etype, count, v_pos)?,
            257 => height = read_scalar(etype, count, v_pos)?,
            258 => {
                if etype == 3 && count <= 2 {
                    bit_depth = rd_u16(v_pos)? as u8;
                } else if etype == 3 {
                    let ext = rd_u32(v_pos)? as usize;
                    if ext + 2 <= bytes.len() {
                        bit_depth = rd_u16(ext)? as u8;
                    }
                }
            }
            262 => photometric = read_scalar(etype, count, v_pos)? as u16,
            274 => {
                orientation = ExifOrientation::from_u16(read_scalar(etype, count, v_pos)? as u16)
            }
            277 => samples_per_pixel = read_scalar(etype, count, v_pos)? as u16,
            282 | 283 if etype == 5 => {
                let roff = rd_u32(v_pos)? as usize;
                if roff + 8 <= bytes.len() {
                    let num = rd_u32(roff)?;
                    let den = rd_u32(roff + 4)?;
                    if den > 0 {
                        let v = (num as f32) / (den as f32);
                        if tag == 282 {
                            x_res = Some(v);
                        } else {
                            y_res = Some(v);
                        }
                    }
                }
            }
            296 => res_unit = read_scalar(etype, count, v_pos)? as u16,
            338 => extra_samples = read_scalar(etype, count, v_pos)? as u16,
            34675 => has_icc = true,
            _ => {}
        }
    }

    budget.check_image_dimensions(width, height)?;

    let (color_model, has_alpha) = match photometric {
        0 | 1 => {
            if samples_per_pixel >= 2 || extra_samples > 0 {
                (ColorModel::GrayAlpha, true)
            } else {
                (ColorModel::Grayscale, false)
            }
        }
        2 => {
            if samples_per_pixel >= 4 || extra_samples > 0 {
                (ColorModel::Rgba, true)
            } else {
                (ColorModel::Rgb, false)
            }
        }
        3 => (ColorModel::IndexedPalette, extra_samples > 0),
        5 => (ColorModel::Cmyk, samples_per_pixel > 4),
        _ => (ColorModel::Rgb, samples_per_pixel >= 4),
    };

    let dpi = match (x_res, y_res, res_unit) {
        (Some(xr), Some(yr), 3) => PhysicalDpi::sanitized(xr * 2.54, yr * 2.54),
        (Some(xr), Some(yr), _) => PhysicalDpi::sanitized(xr, yr),
        (Some(xr), None, 3) => PhysicalDpi::sanitized(xr * 2.54, xr * 2.54),
        (Some(xr), None, _) => PhysicalDpi::sanitized(xr, xr),
        _ => PhysicalDpi::default(),
    };

    let mut frame_count = 1u32;
    let next_ifd_pos = ifd_off + 2 + entry_count * 12;
    if next_ifd_pos + 4 <= bytes.len() {
        let mut next = rd_u32(next_ifd_pos)? as usize;
        let mut hops = 0usize;
        while next > 0 && next + 2 <= bytes.len() && hops < 64 {
            frame_count += 1;
            hops += 1;
            let cnt = rd_u16(next)? as usize;
            let tail = next + 2 + cnt * 12;
            if tail + 4 > bytes.len() {
                break;
            }
            next = rd_u32(tail)? as usize;
        }
    }

    let (oriented_width, oriented_height) = orientation.oriented_dimensions(width, height);
    Ok(ImageHeader {
        format: ImageFormat::Tiff,
        width,
        height,
        oriented_width,
        oriented_height,
        bit_depth: bit_depth.max(1),
        color_model,
        has_alpha,
        is_progressive_or_interlaced: false,
        frame_count,
        orientation,
        dpi,
        subsampling: None,
        restart_interval: None,
        has_icc_profile: has_icc,
    })
}

fn probe_gif_header(bytes: &[u8], budget: &SecurityBudget) -> Result<ImageHeader, ImageError> {
    if bytes.len() < 13 || (&bytes[..6] != b"GIF87a" && &bytes[..6] != b"GIF89a") {
        return Err(ImageError::CorruptHeader("GIF magic"));
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    budget.check_image_dimensions(width, height)?;

    let packed = bytes[10];
    let has_gct = (packed & 0x80) != 0;
    let gct_entries = if has_gct {
        1usize << ((packed & 0x07) + 1)
    } else {
        0
    };
    let mut pos = 13 + gct_entries * 3;
    let mut has_alpha = false;
    let mut interlaced = false;
    let mut frames = 0u32;

    while pos < bytes.len() {
        let introducer = bytes[pos];
        pos += 1;
        match introducer {
            0x3B => break,
            0x21 => {
                if pos >= bytes.len() {
                    break;
                }
                let ext_label = bytes[pos];
                pos += 1;
                if ext_label == 0xF9
                    && pos + 6 <= bytes.len()
                    && bytes[pos] == 4
                    && (bytes[pos + 1] & 0x01) != 0
                {
                    has_alpha = true;
                }
                while pos < bytes.len() {
                    let sub_len = bytes[pos] as usize;
                    pos += 1;
                    if sub_len == 0 {
                        break;
                    }
                    pos = pos.saturating_add(sub_len);
                }
            }
            0x2C => {
                if pos + 9 > bytes.len() {
                    break;
                }
                let l_packed = bytes[pos + 8];
                if frames == 0 && (l_packed & 0x40) != 0 {
                    interlaced = true;
                }
                frames += 1;
                let has_lct = (l_packed & 0x80) != 0;
                let lct_bytes = if has_lct {
                    (1usize << ((l_packed & 0x07) + 1)) * 3
                } else {
                    0
                };
                pos += 9 + lct_bytes;
                if pos >= bytes.len() {
                    break;
                }
                pos += 1;
                while pos < bytes.len() {
                    let sub_len = bytes[pos] as usize;
                    pos += 1;
                    if sub_len == 0 {
                        break;
                    }
                    pos = pos.saturating_add(sub_len);
                }
            }
            _ => break,
        }
    }

    let _ = ExifMetadata::default();
    Ok(ImageHeader {
        format: ImageFormat::Gif,
        width,
        height,
        oriented_width: width,
        oriented_height: height,
        bit_depth: 8,
        color_model: ColorModel::IndexedPalette,
        has_alpha,
        is_progressive_or_interlaced: interlaced,
        frame_count: frames.max(1),
        orientation: ExifOrientation::Normal,
        dpi: PhysicalDpi::default(),
        subsampling: None,
        restart_interval: None,
        has_icc_profile: false,
    })
}

fn probe_bmp_header(bytes: &[u8], budget: &SecurityBudget) -> Result<ImageHeader, ImageError> {
    if bytes.len() < 26 || &bytes[..2] != b"BM" {
        return Err(ImageError::CorruptHeader("BMP signature"));
    }
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]) as usize;
    let (width, height, bpp, ppm_x, ppm_y) = if dib_size == 12 {
        let w = u16::from_le_bytes([bytes[18], bytes[19]]) as u32;
        let h = u16::from_le_bytes([bytes[20], bytes[21]]) as u32;
        let b = u16::from_le_bytes([bytes[24], bytes[25]]) as u8;
        (w, h, b, 0i32, 0i32)
    } else if dib_size >= 40 && bytes.len() >= 54 {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
        if w <= 0 || h == 0 || h == i32::MIN {
            return Err(ImageError::InvalidDimensions {
                width: w.max(0) as u32,
                height: 0,
            });
        }
        let b = u16::from_le_bytes([bytes[28], bytes[29]]) as u8;
        let px = i32::from_le_bytes([bytes[38], bytes[39], bytes[40], bytes[41]]);
        let py = i32::from_le_bytes([bytes[42], bytes[43], bytes[44], bytes[45]]);
        (w as u32, h.unsigned_abs(), b, px, py)
    } else {
        return Err(ImageError::CorruptHeader("BMP unsupported DIB header size"));
    };

    budget.check_image_dimensions(width, height)?;
    let (color_model, has_alpha) = match bpp {
        1 | 4 | 8 => (ColorModel::IndexedPalette, false),
        16 | 24 => (ColorModel::Rgb, false),
        32 => (ColorModel::Rgba, true),
        _ => return Err(ImageError::UnsupportedFeature("BMP bit depth")),
    };
    let dpi = if ppm_x > 0 && ppm_y > 0 {
        PhysicalDpi::sanitized((ppm_x as f32) * 0.0254, (ppm_y as f32) * 0.0254)
    } else {
        PhysicalDpi::default()
    };

    Ok(ImageHeader {
        format: ImageFormat::Bmp,
        width,
        height,
        oriented_width: width,
        oriented_height: height,
        bit_depth: bpp.min(8),
        color_model,
        has_alpha,
        is_progressive_or_interlaced: false,
        frame_count: 1,
        orientation: ExifOrientation::Normal,
        dpi,
        subsampling: None,
        restart_interval: None,
        has_icc_profile: dib_size >= 124,
    })
}

fn scan_isobmff_properties(
    slice: &[u8],
    depth: usize,
    best_wh: &mut Option<(u32, u32)>,
    irot_angle: &mut u8,
    bit_depth: &mut u8,
    has_alpha: &mut bool,
) {
    if depth > 8 {
        return;
    }
    let mut pos = 0usize;
    let mut boxes = 0usize;
    while pos + 8 <= slice.len() && boxes < 512 {
        boxes += 1;
        let raw_size =
            u32::from_be_bytes([slice[pos], slice[pos + 1], slice[pos + 2], slice[pos + 3]])
                as usize;
        let btype = &slice[pos + 4..pos + 8];
        let (hdr_len, box_end) = if raw_size == 1 {
            if pos + 16 > slice.len() {
                break;
            }
            let ext = u64::from_be_bytes([
                slice[pos + 8],
                slice[pos + 9],
                slice[pos + 10],
                slice[pos + 11],
                slice[pos + 12],
                slice[pos + 13],
                slice[pos + 14],
                slice[pos + 15],
            ]);
            let Ok(ext_usz) = usize::try_from(ext) else {
                break;
            };
            if ext_usz < 16 {
                break;
            }
            let Some(end) = pos.checked_add(ext_usz) else {
                break;
            };
            (16usize, end.min(slice.len()))
        } else if raw_size == 0 {
            (8usize, slice.len())
        } else if raw_size < 8 {
            break;
        } else {
            let Some(end) = pos.checked_add(raw_size) else {
                break;
            };
            (8usize, end.min(slice.len()))
        };
        if box_end <= pos + hdr_len {
            pos = box_end.max(pos + 8);
            continue;
        }
        let body = &slice[pos + hdr_len..box_end];
        match btype {
            b"meta" => {
                if body.len() > 4 {
                    scan_isobmff_properties(
                        &body[4..],
                        depth + 1,
                        best_wh,
                        irot_angle,
                        bit_depth,
                        has_alpha,
                    );
                }
            }
            b"iprp" | b"ipco" | b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                scan_isobmff_properties(body, depth + 1, best_wh, irot_angle, bit_depth, has_alpha);
            }
            b"ispe" => {
                if body.len() >= 12 {
                    let w = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                    let h = u32::from_be_bytes([body[8], body[9], body[10], body[11]]);
                    if w > 0 && h > 0 {
                        let area = (w as u64) * (h as u64);
                        let prev = best_wh
                            .map(|(pw, ph)| (pw as u64) * (ph as u64))
                            .unwrap_or(0);
                        if area >= prev {
                            *best_wh = Some((w, h));
                        }
                    }
                }
            }
            b"irot" => {
                if !body.is_empty() {
                    *irot_angle = body[0] & 0x03;
                }
            }
            b"pixi" => {
                if body.len() >= 6 && body[4] > 0 {
                    *bit_depth = body[5].clamp(8, 16);
                    if body[4] >= 4 {
                        *has_alpha = true;
                    }
                }
            }
            b"auxC"
                if body.len() > 4
                    && body[4..]
                        .windows(5)
                        .any(|w| w.eq_ignore_ascii_case(b"alpha")) =>
            {
                *has_alpha = true;
            }
            _ => {}
        }
        pos = box_end;
    }
}

fn probe_heic_header(bytes: &[u8], budget: &SecurityBudget) -> Result<ImageHeader, ImageError> {
    if bytes.len() < 24 || &bytes[4..8] != b"ftyp" {
        return Err(ImageError::CorruptHeader("HEIC missing ftyp box"));
    }
    let mut best_wh: Option<(u32, u32)> = None;
    let mut irot_angle = 0u8;
    let mut bit_depth = 8u8;
    let mut has_alpha = false;
    scan_isobmff_properties(
        bytes,
        0,
        &mut best_wh,
        &mut irot_angle,
        &mut bit_depth,
        &mut has_alpha,
    );
    let (width, height) =
        best_wh.ok_or(ImageError::CorruptHeader("HEIC missing ispe dimensions"))?;
    budget.check_image_dimensions(width, height)?;
    let orientation = match irot_angle {
        1 => ExifOrientation::Rotate270Cw,
        2 => ExifOrientation::Rotate180,
        3 => ExifOrientation::Rotate90Cw,
        _ => ExifOrientation::Normal,
    };
    let (oriented_width, oriented_height) = orientation.oriented_dimensions(width, height);
    Ok(ImageHeader {
        format: ImageFormat::Heic,
        width,
        height,
        oriented_width,
        oriented_height,
        bit_depth,
        color_model: if has_alpha {
            ColorModel::Rgba
        } else {
            ColorModel::YCbCr
        },
        has_alpha,
        is_progressive_or_interlaced: false,
        frame_count: 1,
        orientation,
        dpi: PhysicalDpi::default(),
        subsampling: Some(ChromaSubsampling::Both420),
        restart_interval: None,
        has_icc_profile: false,
    })
}

fn parse_pdf_box_dimensions(haystack: &[u8], key: &[u8]) -> Option<(u32, u32)> {
    let pos = haystack.windows(key.len()).position(|w| w == key)?;
    let tail = &haystack[pos + key.len()..haystack.len().min(pos + key.len() + 160)];
    let lbr = tail.iter().position(|&b| b == b'[')?;
    let rbr = tail[lbr + 1..].iter().position(|&b| b == b']')?;
    let inner = std::str::from_utf8(&tail[lbr + 1..lbr + 1 + rbr]).ok()?;
    let nums: Vec<f32> = inner
        .split_ascii_whitespace()
        .filter_map(|t| t.parse::<f32>().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let w = (nums[2] - nums[0]).abs().round();
    let h = (nums[3] - nums[1]).abs().round();
    if !w.is_finite() || !h.is_finite() || w < 1.0 || h < 1.0 {
        return None;
    }
    Some((w as u32, h as u32))
}

fn probe_pdf_vector_header(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<ImageHeader, ImageError> {
    if bytes.len() < 16 || &bytes[..5] != b"%PDF-" {
        return Err(ImageError::CorruptHeader("PDF vector signature"));
    }
    let scan_window = &bytes[..bytes.len().min(262_144)];
    let (width, height) = parse_pdf_box_dimensions(scan_window, b"/CropBox")
        .or_else(|| parse_pdf_box_dimensions(scan_window, b"/MediaBox"))
        .ok_or(ImageError::CorruptHeader("PDF missing /MediaBox"))?;
    budget.check_image_dimensions(width, height)?;
    Ok(ImageHeader {
        format: ImageFormat::PdfVector,
        width,
        height,
        oriented_width: width,
        oriented_height: height,
        bit_depth: 8,
        color_model: ColorModel::Rgba,
        has_alpha: true,
        is_progressive_or_interlaced: false,
        frame_count: 1,
        orientation: ExifOrientation::Normal,
        dpi: PhysicalDpi::default(),
        subsampling: None,
        restart_interval: None,
        has_icc_profile: false,
    })
}
