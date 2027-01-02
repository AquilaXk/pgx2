#![forbid(unsafe_code)]

//! Pure-Rust ISOBMFF/HEIF container inspection + preview extraction and
//! PDF embedded raster (`/XObject /Image`) + basic vector content-stream rendering.

use crate::exif::{apply_exif_orientation_rgba, parse_exif_tiff_block, ExifMetadata};
use crate::header::{probe_image_header, ExifOrientation, ImageError, ImageFormat};
use crate::icc::{apply_cicp_to_rgba, apply_icc_profile_to_rgba, MAX_ICC_PROFILE_BYTES};
use crate::jpeg::decode_jpeg;
use crate::png::decode_png;
use crate::zlib::zlib_decompress;
use crate::RasterImage;
use pgx2_contracts::SecurityBudget;

/// Outcome classification when decoding container/vector media formats (HEIC, PDF, or raster).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaDecodeStatus {
    /// Standard raster codec (`PNG`, `JPEG`, `TIFF`, `GIF`, `BMP`) decoded directly.
    NativeDecoded,
    /// Embedded raster thumbnail or preview item extracted from an HEIC/ISOBMFF container.
    EmbeddedPreviewExtracted,
    /// Embedded `/XObject /Subtype /Image` stream decoded directly from a PDF asset.
    PdfRasterStreamExtracted,
    /// Basic PDF vector path/rect content stream rasterized directly in pure Rust.
    PdfVectorRasterized,
    /// Structured diagnostic placeholder emitted when no pure-Rust decodable stream is present.
    StructuredFallbackPlaceholder,
}

/// Structured telemetry and fallback diagnostic for media decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MediaContainerDiagnostic {
    pub format: ImageFormat,
    pub status: MediaDecodeStatus,
    pub warning_code: Option<&'static str>,
    pub container_brand: Option<String>,
    pub codec_fourcc: Option<String>,
    pub embedded_item_count: usize,
    pub grid_dimensions: Option<(u8, u8)>,
    pub page_count: u32,
    pub detail: String,
}

impl MediaContainerDiagnostic {
    /// Returns `true` when the media could not be decoded natively without fallback or preview substitution.
    #[inline]
    pub const fn is_lossy_or_placeholder(&self) -> bool {
        !matches!(
            self.status,
            MediaDecodeStatus::NativeDecoded | MediaDecodeStatus::PdfRasterStreamExtracted
        )
    }
}

/// Parsed structural summary of an ISOBMFF/HEIF container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeifContainerInfo {
    pub major_brand: String,
    pub compatible_brands: Vec<String>,
    pub codec_fourcc: Option<String>,
    pub item_types: Vec<(u32, String)>,
    pub thumbnail_item_ids: Vec<u32>,
    pub grid_dimensions: Option<(u8, u8)>,
    pub item_extents: Vec<(u32, usize, usize)>,
    pub box_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeifColorInfo {
    Nclx {
        colour_primaries: u16,
        transfer_characteristics: u16,
        matrix_coefficients: u16,
        full_range: bool,
    },
    IccProfile {
        colour_type: String,
        byte_len: usize,
        profile_bytes: Vec<u8>,
    },
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeifItemProperty {
    Ispe { width: u32, height: u32 },
    Irot { angle_quarter_ccw: u8 },
    Imir { axis: u8 },
    Colr(HeifColorInfo),
    Pixi { channel_bits: Vec<u8> },
    AuxC { urn: String },
    HvcC,
    Av1C,
    Unknown(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeifItemExtent {
    pub item_id: u32,
    pub construction_method: u8,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHeifContainer {
    pub info: HeifContainerInfo,
    pub primary_item_id: Option<u32>,
    pub properties: Vec<HeifItemProperty>,
    pub item_property_map: Vec<(u32, Vec<u16>)>,
    pub exif_item_ids: Vec<u32>,
    pub aux_alpha_item_ids: Vec<u32>,
    pub idat_range: Option<(usize, usize)>,
    pub mdat_ranges: Vec<(usize, usize)>,
    pub raw_extents: Vec<HeifItemExtent>,
    pub budget_exceeded: bool,
}

pub(crate) fn combine_irot_imir_orientation(
    irot_quarter_ccw: Option<u8>,
    imir_axis: Option<u8>,
) -> ExifOrientation {
    let rot = irot_quarter_ccw.unwrap_or(0) & 0x03;
    match (rot, imir_axis.map(|a| a & 0x01)) {
        (0, None) => ExifOrientation::Normal,
        (0, Some(0)) => ExifOrientation::FlipVertical,
        (0, Some(_)) => ExifOrientation::FlipHorizontal,
        (1, None) => ExifOrientation::Rotate270Cw,
        (1, Some(0)) => ExifOrientation::Transpose,
        (1, Some(_)) => ExifOrientation::Transverse,
        (2, None) => ExifOrientation::Rotate180,
        (2, Some(0)) => ExifOrientation::FlipHorizontal,
        (2, Some(_)) => ExifOrientation::FlipVertical,
        (3, None) => ExifOrientation::Rotate90Cw,
        (3, Some(0)) => ExifOrientation::Transverse,
        (3, Some(_)) => ExifOrientation::Transpose,
        _ => ExifOrientation::Normal,
    }
}

impl ParsedHeifContainer {
    pub(crate) fn item_properties_for(&self, item_id: u32) -> Vec<&HeifItemProperty> {
        let mut out = Vec::new();
        for (id, indices) in &self.item_property_map {
            if *id == item_id {
                for &one_based in indices {
                    if let Some(idx) = one_based.checked_sub(1) {
                        if let Some(prop) = self.properties.get(idx as usize) {
                            out.push(prop);
                        }
                    }
                }
            }
        }
        out
    }

    pub(crate) fn primary_dimensions(&self) -> Option<(u32, u32)> {
        if let Some(pid) = self.primary_item_id {
            for prop in self.item_properties_for(pid) {
                if let HeifItemProperty::Ispe { width, height } = *prop {
                    if width > 0 && height > 0 {
                        return Some((width, height));
                    }
                }
            }
        }
        let mut best: Option<(u32, u32)> = None;
        for prop in &self.properties {
            if let HeifItemProperty::Ispe { width, height } = *prop {
                if width > 0 && height > 0 {
                    let area = (width as u64) * (height as u64);
                    let prev = best.map(|(pw, ph)| (pw as u64) * (ph as u64)).unwrap_or(0);
                    if area >= prev {
                        best = Some((width, height));
                    }
                }
            }
        }
        best
    }

    pub(crate) fn primary_irot_imir(&self) -> (Option<u8>, Option<u8>) {
        let mut irot = None;
        let mut imir = None;
        if let Some(pid) = self.primary_item_id {
            for prop in self.item_properties_for(pid) {
                match *prop {
                    HeifItemProperty::Irot { angle_quarter_ccw } => {
                        irot = Some(angle_quarter_ccw);
                    }
                    HeifItemProperty::Imir { axis } => {
                        imir = Some(axis);
                    }
                    _ => {}
                }
            }
        }
        if irot.is_none() && imir.is_none() {
            for prop in &self.properties {
                match *prop {
                    HeifItemProperty::Irot { angle_quarter_ccw } => {
                        irot = Some(angle_quarter_ccw);
                    }
                    HeifItemProperty::Imir { axis } => {
                        imir = Some(axis);
                    }
                    _ => {}
                }
            }
        }
        (irot, imir)
    }

    pub(crate) fn primary_color_info(&self) -> Option<&HeifColorInfo> {
        if let Some(pid) = self.primary_item_id {
            for prop in self.item_properties_for(pid) {
                if let HeifItemProperty::Colr(ref c) = *prop {
                    return Some(c);
                }
            }
        }
        for prop in &self.properties {
            if let HeifItemProperty::Colr(ref c) = *prop {
                return Some(c);
            }
        }
        None
    }

    pub(crate) fn primary_pixi_depths(&self) -> Option<&[u8]> {
        if let Some(pid) = self.primary_item_id {
            for prop in self.item_properties_for(pid) {
                if let HeifItemProperty::Pixi { ref channel_bits } = *prop {
                    if !channel_bits.is_empty() {
                        return Some(channel_bits.as_slice());
                    }
                }
            }
        }
        for prop in &self.properties {
            if let HeifItemProperty::Pixi { ref channel_bits } = *prop {
                if !channel_bits.is_empty() {
                    return Some(channel_bits.as_slice());
                }
            }
        }
        None
    }

    pub(crate) fn has_alpha_plane(&self) -> bool {
        if !self.aux_alpha_item_ids.is_empty() {
            return true;
        }
        for prop in &self.properties {
            match prop {
                HeifItemProperty::AuxC { urn } if urn.to_ascii_lowercase().contains("alpha") => {
                    return true;
                }
                HeifItemProperty::Pixi { channel_bits } if channel_bits.len() >= 4 => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    pub(crate) fn has_icc_profile(&self) -> bool {
        matches!(
            self.primary_color_info(),
            Some(HeifColorInfo::IccProfile { .. })
        ) || self
            .properties
            .iter()
            .any(|p| matches!(p, HeifItemProperty::Colr(HeifColorInfo::IccProfile { .. })))
    }

    pub(crate) fn read_item_bytes(
        &self,
        full_file: &[u8],
        item_id: u32,
        budget: &SecurityBudget,
    ) -> Result<Option<Vec<u8>>, ImageError> {
        let mut total = 0usize;
        let mut out = Vec::new();
        let mut found = false;
        for ext in &self.raw_extents {
            if ext.item_id != item_id || ext.length == 0 {
                continue;
            }
            let slice = match ext.construction_method {
                0 => {
                    let Some(end) = ext.offset.checked_add(ext.length) else {
                        return Err(ImageError::CorruptHeader("HEIF iloc extent overflow"));
                    };
                    if end > full_file.len() {
                        return Err(ImageError::UnexpectedEof("HEIF mdat extent out of bounds"));
                    }
                    &full_file[ext.offset..end]
                }
                1 => {
                    let Some((idat_start, idat_len)) = self.idat_range else {
                        return Err(ImageError::CorruptHeader(
                            "HEIF iloc references idat without idat box",
                        ));
                    };
                    let Some(rel_end) = ext.offset.checked_add(ext.length) else {
                        return Err(ImageError::CorruptHeader("HEIF idat extent overflow"));
                    };
                    if rel_end > idat_len {
                        return Err(ImageError::UnexpectedEof("HEIF idat extent out of bounds"));
                    }
                    let abs_start = idat_start + ext.offset;
                    &full_file[abs_start..abs_start + ext.length]
                }
                _ => continue,
            };
            total = total.saturating_add(slice.len());
            budget.check_entry_bytes(total)?;
            out.extend_from_slice(slice);
            found = true;
        }
        if found {
            Ok(Some(out))
        } else {
            Ok(None)
        }
    }

    pub(crate) fn extract_exif_metadata(
        &self,
        full_file: &[u8],
        budget: &SecurityBudget,
    ) -> Option<(u32, ExifMetadata)> {
        let mut exif_ids = self.exif_item_ids.clone();
        for (id, ty) in &self.info.item_types {
            if ty.eq_ignore_ascii_case("Exif") && !exif_ids.contains(id) {
                exif_ids.push(*id);
            }
        }
        for id in exif_ids {
            if let Ok(Some(payload)) = self.read_item_bytes(full_file, id, budget) {
                if payload.len() >= 12 {
                    let tiff_off =
                        u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]])
                            as usize;
                    if let Some(after_prefix) = payload.get(4..) {
                        let candidate = after_prefix.get(tiff_off..).unwrap_or(after_prefix);
                        let tiff_slice = if candidate.len() >= 6 && &candidate[..6] == b"Exif\0\0" {
                            &candidate[6..]
                        } else {
                            candidate
                        };
                        if let Some(meta) = parse_exif_tiff_block(tiff_slice) {
                            return Some((id, meta));
                        }
                    }
                }
            }
        }
        None
    }
}

pub(crate) fn parse_heif_container_full(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<ParsedHeifContainer, ImageError> {
    budget.validate()?;
    budget.check_entry_bytes(bytes.len())?;
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return Err(ImageError::CorruptHeader("HEIF missing ftyp box"));
    }
    let ftyp_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if ftyp_len < 16 || ftyp_len > bytes.len() {
        return Err(ImageError::CorruptHeader("HEIF invalid ftyp box length"));
    }
    let ftyp_end = ftyp_len.min(256);
    let major_brand = fourcc_to_string(&bytes[8..12]);
    let mut compatible_brands = Vec::new();
    let mut off = 16usize;
    while off + 4 <= ftyp_end {
        compatible_brands.push(fourcc_to_string(&bytes[off..off + 4]));
        off += 4;
    }

    let mut parsed = ParsedHeifContainer {
        info: HeifContainerInfo {
            major_brand,
            compatible_brands,
            codec_fourcc: None,
            item_types: Vec::new(),
            thumbnail_item_ids: Vec::new(),
            grid_dimensions: None,
            item_extents: Vec::new(),
            box_count: 0,
        },
        primary_item_id: None,
        properties: Vec::new(),
        item_property_map: Vec::new(),
        exif_item_ids: Vec::new(),
        aux_alpha_item_ids: Vec::new(),
        idat_range: None,
        mdat_ranges: Vec::new(),
        raw_extents: Vec::new(),
        budget_exceeded: false,
    };
    scan_heif_boxes(bytes, 0, bytes.len(), 0, &mut parsed);
    if parsed.budget_exceeded {
        return Err(ImageError::CorruptHeader(
            "HEIF ISOBMFF box count or nesting depth exceeded limit",
        ));
    }
    Ok(parsed)
}

/// Parses ISOBMFF boxes (`ftyp`, `meta`, `pitm`, `iinf`, `iloc`, `idat`, `iref`, `iprp`/`ipco`/`ipma`, `mdat`) within `SecurityBudget`.
pub fn inspect_heif_container(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<HeifContainerInfo, ImageError> {
    Ok(parse_heif_container_full(bytes, budget)?.info)
}

fn fourcc_to_string(tag: &[u8]) -> String {
    tag.iter()
        .map(|&b| {
            if (0x20..=0x7E).contains(&b) {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

fn scan_heif_boxes(
    full_file: &[u8],
    range_start: usize,
    range_end: usize,
    depth: usize,
    parsed: &mut ParsedHeifContainer,
) {
    if depth > 8 {
        parsed.budget_exceeded = true;
        return;
    }
    let slice = &full_file[range_start..range_end];
    let mut pos = 0usize;
    while pos + 8 <= slice.len() {
        if parsed.info.box_count >= 1024 {
            parsed.budget_exceeded = true;
            return;
        }
        parsed.info.box_count += 1;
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
        let body_abs_start = range_start + pos + hdr_len;
        let body_abs_end = range_start + box_end;
        let body = &full_file[body_abs_start..body_abs_end];
        match btype {
            b"meta" => {
                if body.len() > 4 {
                    scan_heif_boxes(
                        full_file,
                        body_abs_start + 4,
                        body_abs_end,
                        depth + 1,
                        parsed,
                    );
                }
            }
            b"iprp" => {
                scan_heif_boxes(full_file, body_abs_start, body_abs_end, depth + 1, parsed);
            }
            b"ipco" => {
                parse_ipco_box(body, parsed);
            }
            b"ipma" => {
                parse_ipma_box(body, parsed);
            }
            b"pitm" => {
                parse_pitm_box(body, parsed);
            }
            b"hvcC" => {
                parsed.info.codec_fourcc = Some("hvc1".to_string());
            }
            b"av1C" => {
                parsed.info.codec_fourcc = Some("av01".to_string());
            }
            b"ispe" | b"irot" | b"imir" | b"colr" | b"pixi" | b"auxC" => {
                let prop = parse_ipco_property_entry(btype, body, parsed);
                parsed.properties.push(prop);
            }
            b"iinf" => {
                parse_iinf_box(body, &mut parsed.info);
            }
            b"iloc" => {
                parse_iloc_box(full_file.len(), body, parsed);
            }
            b"idat" => {
                parsed.idat_range = Some((body_abs_start, body.len()));
            }
            b"mdat" => {
                parsed.mdat_ranges.push((body_abs_start, body.len()));
            }
            b"iref" => {
                parse_iref_box(body, parsed);
            }
            _ => {}
        }
        pos = box_end;
    }
}

fn parse_pitm_box(body: &[u8], parsed: &mut ParsedHeifContainer) {
    if body.len() < 6 {
        return;
    }
    let version = body[0];
    if version == 0 {
        parsed.primary_item_id = Some(u16::from_be_bytes([body[4], body[5]]) as u32);
    } else if body.len() >= 8 {
        parsed.primary_item_id = Some(u32::from_be_bytes([body[4], body[5], body[6], body[7]]));
    }
}

fn parse_ipco_box(body: &[u8], parsed: &mut ParsedHeifContainer) {
    let mut pos = 0usize;
    let mut count = 0usize;
    while pos + 8 <= body.len() && count < 256 {
        count += 1;
        parsed.info.box_count = parsed.info.box_count.saturating_add(1);
        let raw_size =
            u32::from_be_bytes([body[pos], body[pos + 1], body[pos + 2], body[pos + 3]]) as usize;
        let btype = &body[pos + 4..pos + 8];
        let (hdr_len, box_end) = if raw_size == 1 {
            if pos + 16 > body.len() {
                break;
            }
            let ext = u64::from_be_bytes([
                body[pos + 8],
                body[pos + 9],
                body[pos + 10],
                body[pos + 11],
                body[pos + 12],
                body[pos + 13],
                body[pos + 14],
                body[pos + 15],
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
            (16usize, end.min(body.len()))
        } else if raw_size == 0 {
            (8usize, body.len())
        } else if raw_size < 8 {
            break;
        } else {
            let Some(end) = pos.checked_add(raw_size) else {
                break;
            };
            (8usize, end.min(body.len()))
        };
        if box_end < pos + hdr_len {
            break;
        }
        let pbody = &body[pos + hdr_len..box_end];
        let prop = parse_ipco_property_entry(btype, pbody, parsed);
        parsed.properties.push(prop);
        pos = box_end;
    }
}

fn parse_ipco_property_entry(
    btype: &[u8],
    pbody: &[u8],
    parsed: &mut ParsedHeifContainer,
) -> HeifItemProperty {
    match btype {
        b"ispe" if pbody.len() >= 12 => {
            let width = u32::from_be_bytes([pbody[4], pbody[5], pbody[6], pbody[7]]);
            let height = u32::from_be_bytes([pbody[8], pbody[9], pbody[10], pbody[11]]);
            HeifItemProperty::Ispe { width, height }
        }
        b"irot" if !pbody.is_empty() => HeifItemProperty::Irot {
            angle_quarter_ccw: pbody[0] & 0x03,
        },
        b"imir" if !pbody.is_empty() => HeifItemProperty::Imir {
            axis: pbody[0] & 0x01,
        },
        b"colr" if pbody.len() >= 4 => {
            let ctype = &pbody[0..4];
            if ctype == b"nclx" && pbody.len() >= 11 {
                HeifItemProperty::Colr(HeifColorInfo::Nclx {
                    colour_primaries: u16::from_be_bytes([pbody[4], pbody[5]]),
                    transfer_characteristics: u16::from_be_bytes([pbody[6], pbody[7]]),
                    matrix_coefficients: u16::from_be_bytes([pbody[8], pbody[9]]),
                    full_range: (pbody[10] & 0x80) != 0,
                })
            } else if ctype == b"rICC" || ctype == b"prof" {
                let raw_prof = &pbody[4..];
                let profile_bytes = if raw_prof.len() <= MAX_ICC_PROFILE_BYTES {
                    raw_prof.to_vec()
                } else {
                    Vec::new()
                };
                HeifItemProperty::Colr(HeifColorInfo::IccProfile {
                    colour_type: fourcc_to_string(ctype),
                    byte_len: raw_prof.len(),
                    profile_bytes,
                })
            } else {
                HeifItemProperty::Colr(HeifColorInfo::Other(fourcc_to_string(ctype)))
            }
        }
        b"pixi" if pbody.len() >= 5 => {
            let nch = pbody[4] as usize;
            let avail = pbody.len().saturating_sub(5).min(nch).min(8);
            HeifItemProperty::Pixi {
                channel_bits: pbody[5..5 + avail].to_vec(),
            }
        }
        b"auxC" if pbody.len() > 4 => {
            let raw_urn = pbody[4..].split(|&b| b == 0).next().unwrap_or(&[]);
            let urn = String::from_utf8_lossy(raw_urn).into_owned();
            HeifItemProperty::AuxC { urn }
        }
        b"hvcC" => {
            parsed.info.codec_fourcc = Some("hvc1".to_string());
            HeifItemProperty::HvcC
        }
        b"av1C" => {
            parsed.info.codec_fourcc = Some("av01".to_string());
            HeifItemProperty::Av1C
        }
        _ => HeifItemProperty::Unknown(fourcc_to_string(btype)),
    }
}

fn parse_ipma_box(body: &[u8], parsed: &mut ParsedHeifContainer) {
    if body.len() < 8 {
        return;
    }
    let version = body[0];
    let flags_lo = body[3];
    let wide_prop_idx = (flags_lo & 0x01) != 0;
    let entry_count = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as usize;
    let mut pos = 8usize;
    for _ in 0..entry_count.min(256) {
        let item_id = if version < 1 {
            match read_be_uint(body, &mut pos, 2) {
                Some(v) => v as u32,
                None => break,
            }
        } else {
            match read_be_uint(body, &mut pos, 4) {
                Some(v) => v as u32,
                None => break,
            }
        };
        let Some(assoc_cnt) = read_be_uint(body, &mut pos, 1) else {
            break;
        };
        let mut indices = Vec::with_capacity((assoc_cnt as usize).min(64));
        for _ in 0..(assoc_cnt as usize).min(64) {
            if wide_prop_idx {
                let Some(v) = read_be_uint(body, &mut pos, 2) else {
                    return;
                };
                indices.push((v & 0x7FFF) as u16);
            } else {
                let Some(v) = read_be_uint(body, &mut pos, 1) else {
                    return;
                };
                indices.push((v & 0x7F) as u16);
            }
        }
        parsed.item_property_map.push((item_id, indices));
    }
}

fn parse_iinf_box(body: &[u8], info: &mut HeifContainerInfo) {
    if body.len() < 6 {
        return;
    }
    let version = body[0];
    let mut pos = if version == 0 { 6usize } else { 8usize };
    if pos > body.len() {
        return;
    }
    let mut count = 0usize;
    while pos + 8 <= body.len() && count < 256 {
        count += 1;
        let sz =
            u32::from_be_bytes([body[pos], body[pos + 1], body[pos + 2], body[pos + 3]]) as usize;
        if sz < 8 || pos + sz > body.len() {
            break;
        }
        if &body[pos + 4..pos + 8] == b"infe" {
            let ib = &body[pos + 8..pos + sz];
            if ib.len() >= 12 {
                let ver = ib[0];
                if ver == 2 && ib.len() >= 12 {
                    let item_id = u16::from_be_bytes([ib[4], ib[5]]) as u32;
                    let itype = fourcc_to_string(&ib[8..12]);
                    if (itype == "hvc1" || itype == "av01" || itype == "jpeg")
                        && info.codec_fourcc.is_none()
                    {
                        info.codec_fourcc = Some(itype.clone());
                    }
                    info.item_types.push((item_id, itype));
                } else if ver == 3 && ib.len() >= 14 {
                    let item_id = u32::from_be_bytes([ib[4], ib[5], ib[6], ib[7]]);
                    let itype = fourcc_to_string(&ib[10..14]);
                    if (itype == "hvc1" || itype == "av01" || itype == "jpeg")
                        && info.codec_fourcc.is_none()
                    {
                        info.codec_fourcc = Some(itype.clone());
                    }
                    info.item_types.push((item_id, itype));
                }
            }
        }
        pos += sz;
    }
}

fn read_be_uint(slice: &[u8], pos: &mut usize, nbytes: usize) -> Option<u64> {
    if nbytes == 0 {
        return Some(0);
    }
    if nbytes > 8 || *pos + nbytes > slice.len() {
        return None;
    }
    let mut v = 0u64;
    for &b in &slice[*pos..*pos + nbytes] {
        v = (v << 8) | (b as u64);
    }
    *pos += nbytes;
    Some(v)
}

fn parse_iloc_box(file_len: usize, body: &[u8], parsed: &mut ParsedHeifContainer) {
    if body.len() < 8 {
        return;
    }
    let version = body[0];
    let offset_size = (body[4] >> 4) as usize;
    let length_size = (body[4] & 0x0F) as usize;
    let base_offset_size = (body[5] >> 4) as usize;
    let index_size = if version == 1 || version == 2 {
        (body[5] & 0x0F) as usize
    } else {
        0usize
    };
    let mut pos = 6usize;
    let item_count = if version < 2 {
        match read_be_uint(body, &mut pos, 2) {
            Some(v) => v as usize,
            None => return,
        }
    } else {
        match read_be_uint(body, &mut pos, 4) {
            Some(v) => v as usize,
            None => return,
        }
    };

    for _ in 0..item_count.min(256) {
        let item_id = if version < 2 {
            match read_be_uint(body, &mut pos, 2) {
                Some(v) => v as u32,
                None => break,
            }
        } else {
            match read_be_uint(body, &mut pos, 4) {
                Some(v) => v as u32,
                None => break,
            }
        };
        let construction_method = if version == 1 || version == 2 {
            match read_be_uint(body, &mut pos, 2) {
                Some(v) => (v & 0x0F) as u8,
                None => break,
            }
        } else {
            0u8
        };
        if read_be_uint(body, &mut pos, 2).is_none() {
            break;
        }
        let Some(base_offset) = read_be_uint(body, &mut pos, base_offset_size) else {
            break;
        };
        let Some(extent_count) = read_be_uint(body, &mut pos, 2) else {
            break;
        };
        for _ in 0..(extent_count as usize).min(32) {
            if index_size > 0 && read_be_uint(body, &mut pos, index_size).is_none() {
                return;
            }
            let Some(ext_off) = read_be_uint(body, &mut pos, offset_size) else {
                return;
            };
            let Some(ext_len) = read_be_uint(body, &mut pos, length_size) else {
                return;
            };
            if ext_len == 0 {
                continue;
            }
            if let (Ok(start), Ok(len)) = (
                usize::try_from(base_offset.saturating_add(ext_off)),
                usize::try_from(ext_len),
            ) {
                if construction_method == 0 || construction_method == 1 {
                    parsed.raw_extents.push(HeifItemExtent {
                        item_id,
                        construction_method,
                        offset: start,
                        length: len,
                    });
                }
                if construction_method == 0 && start.checked_add(len).is_some_and(|e| e <= file_len)
                {
                    parsed.info.item_extents.push((item_id, start, len));
                }
            }
        }
    }
}

fn parse_iref_box(body: &[u8], parsed: &mut ParsedHeifContainer) {
    if body.len() < 4 {
        return;
    }
    let version = body[0];
    let id_bytes = if version == 0 { 2usize } else { 4usize };
    let mut pos = 4usize;
    let mut count = 0usize;
    while pos + 8 <= body.len() && count < 128 {
        count += 1;
        let sz =
            u32::from_be_bytes([body[pos], body[pos + 1], body[pos + 2], body[pos + 3]]) as usize;
        if sz < 8 || pos + sz > body.len() {
            break;
        }
        let rtype = &body[pos + 4..pos + 8];
        let rb = &body[pos + 8..pos + sz];
        let mut rpos = 0usize;
        if let Some(from_id) = read_be_uint(rb, &mut rpos, id_bytes) {
            let from_u32 = from_id as u32;
            if rtype == b"thmb" && !parsed.info.thumbnail_item_ids.contains(&from_u32) {
                parsed.info.thumbnail_item_ids.push(from_u32);
            } else if rtype == b"cdsc" && !parsed.exif_item_ids.contains(&from_u32) {
                parsed.exif_item_ids.push(from_u32);
            } else if rtype == b"auxl" && !parsed.aux_alpha_item_ids.contains(&from_u32) {
                parsed.aux_alpha_item_ids.push(from_u32);
            } else if rtype == b"dimg" {
                if let Some(ref_cnt) = read_be_uint(rb, &mut rpos, 2) {
                    if ref_cnt > 1 && parsed.info.grid_dimensions.is_none() {
                        let c = (ref_cnt as u8).min(64);
                        parsed.info.grid_dimensions = Some((c, 1));
                    }
                }
            }
        }
        pos += sz;
    }
}

fn populate_heif_text_metadata(
    img: &mut RasterImage,
    parsed: &ParsedHeifContainer,
    exif_id: Option<u32>,
) {
    if let Some(pid) = parsed.primary_item_id {
        img.text_metadata
            .insert("heif_primary_item_id".to_string(), pid.to_string());
    }
    let (irot, imir) = parsed.primary_irot_imir();
    if let Some(rot) = irot {
        img.text_metadata.insert(
            "heif_irot_degrees_ccw".to_string(),
            ((rot as u16) * 90).to_string(),
        );
    }
    if let Some(axis) = imir {
        img.text_metadata.insert(
            "heif_imir_axis".to_string(),
            if axis == 0 {
                "vertical".to_string()
            } else {
                "horizontal".to_string()
            },
        );
    }
    if let Some(colr) = parsed.primary_color_info() {
        let label = match colr {
            HeifColorInfo::Nclx {
                colour_primaries,
                transfer_characteristics,
                matrix_coefficients,
                full_range,
            } => format!(
                "nclx(cp={},tc={},mc={},full={})",
                colour_primaries, transfer_characteristics, matrix_coefficients, full_range
            ),
            HeifColorInfo::IccProfile {
                colour_type,
                byte_len,
                ..
            } => format!("{}({}B)", colour_type, byte_len),
            HeifColorInfo::Other(tag) => tag.clone(),
        };
        img.text_metadata
            .insert("heif_color_info".to_string(), label);
    }
    if let Some(depths) = parsed.primary_pixi_depths() {
        let s: Vec<String> = depths.iter().map(|d| d.to_string()).collect();
        img.text_metadata
            .insert("heif_pixi_bits".to_string(), s.join(","));
    }
    if let Some(eid) = exif_id {
        img.text_metadata
            .insert("heif_exif_item_id".to_string(), eid.to_string());
    }
    img.text_metadata.insert(
        "heif_codec_tradeoff".to_string(),
        "patent-encumbered HEVC/H.265 bitstream decoding omitted in zero-3P pure Rust; ISOBMFF container metadata and embedded raster previews are parsed natively".to_string(),
    );
}

/// Decodes an HEIC/ISOBMFF asset by extracting an embedded JPEG/PNG preview item when present,
/// or returning an honest structured diagnostic fallback with full container metadata.
pub(crate) fn decode_heic_with_diagnostics(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(RasterImage, MediaContainerDiagnostic), ImageError> {
    let hdr = probe_image_header(bytes, budget)?;
    let parsed = parse_heif_container_full(bytes, budget).ok();
    let exif_pair = parsed
        .as_ref()
        .and_then(|p| p.extract_exif_metadata(bytes, budget));

    if let Some(ref parsed_heif) = parsed {
        let hinfo = &parsed_heif.info;
        let mut candidate_ids: Vec<u32> = Vec::new();
        for &tid in &hinfo.thumbnail_item_ids {
            if !candidate_ids.contains(&tid) {
                candidate_ids.push(tid);
            }
        }
        for &(id, ref ty) in &hinfo.item_types {
            if (ty == "jpeg" || ty == "png ") && !candidate_ids.contains(&id) {
                candidate_ids.push(id);
            }
        }
        for ext in &parsed_heif.raw_extents {
            if !candidate_ids.contains(&ext.item_id)
                && !parsed_heif.exif_item_ids.contains(&ext.item_id)
            {
                candidate_ids.push(ext.item_id);
            }
        }

        for item_id in candidate_ids {
            let Ok(Some(item_bytes)) = parsed_heif.read_item_bytes(bytes, item_id, budget) else {
                continue;
            };
            let decoded = if item_bytes.len() >= 3
                && item_bytes[0] == 0xFF
                && item_bytes[1] == 0xD8
                && item_bytes[2] == 0xFF
            {
                decode_jpeg(&item_bytes, budget).ok()
            } else if item_bytes.len() >= 8 && item_bytes[..8] == crate::header::PNG_SIGNATURE {
                decode_png(&item_bytes, budget).ok()
            } else {
                None
            };
            if let Some(mut img) = decoded {
                let mut item_irot = None;
                let mut item_imir = None;
                let mut item_colr: Option<&HeifColorInfo> = None;
                for prop in parsed_heif.item_properties_for(item_id) {
                    match prop {
                        HeifItemProperty::Irot { angle_quarter_ccw } => {
                            item_irot = Some(*angle_quarter_ccw);
                        }
                        HeifItemProperty::Imir { axis } => {
                            item_imir = Some(*axis);
                        }
                        HeifItemProperty::Colr(c) => {
                            item_colr = Some(c);
                        }
                        _ => {}
                    }
                }
                if img.icc_profile.is_none() {
                    let effective_colr = item_colr.or_else(|| parsed_heif.primary_color_info());
                    match effective_colr {
                        Some(HeifColorInfo::IccProfile { profile_bytes, .. })
                            if !profile_bytes.is_empty() =>
                        {
                            apply_icc_profile_to_rgba(&mut img.rgba, profile_bytes, budget)?;
                            img.icc_profile = Some(profile_bytes.clone());
                        }
                        Some(HeifColorInfo::Nclx {
                            colour_primaries,
                            transfer_characteristics,
                            ..
                        }) if *colour_primaries <= 255 && *transfer_characteristics <= 255 => {
                            apply_cicp_to_rgba(
                                &mut img.rgba,
                                *colour_primaries as u8,
                                *transfer_characteristics as u8,
                            );
                        }
                        _ => {}
                    }
                }
                let eff_orient = if item_irot.is_some() || item_imir.is_some() {
                    combine_irot_imir_orientation(item_irot, item_imir)
                } else {
                    hdr.orientation
                };
                if eff_orient != ExifOrientation::Normal
                    && img.exif_orientation_applied == ExifOrientation::Normal
                {
                    let (rw, rh, rot) =
                        apply_exif_orientation_rgba(img.width, img.height, &img.rgba, eff_orient);
                    if let Ok(mut rotated) = RasterImage::new_rgba(rw, rh, rot) {
                        rotated.dpi = hdr.dpi;
                        rotated.exif_orientation_applied = eff_orient;
                        rotated.icc_profile = img.icc_profile.take();
                        img = rotated;
                    }
                }
                img.format = ImageFormat::Heic;
                img.dpi = hdr.dpi;
                img.text_metadata.insert(
                    "heif_source_dimensions".to_string(),
                    format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
                );
                img.text_metadata.insert(
                    "heif_preview_extracted".to_string(),
                    format!("{}x{}", img.width, img.height),
                );
                populate_heif_text_metadata(&mut img, parsed_heif, exif_pair.as_ref().map(|e| e.0));
                let diag = MediaContainerDiagnostic {
                    format: ImageFormat::Heic,
                    status: MediaDecodeStatus::EmbeddedPreviewExtracted,
                    warning_code: Some("PGX2-W704-HEIC-PREVIEW"),
                    container_brand: Some(hinfo.major_brand.clone()),
                    codec_fourcc: hinfo.codec_fourcc.clone(),
                    embedded_item_count: hinfo.item_types.len(),
                    grid_dimensions: hinfo.grid_dimensions,
                    page_count: 1,
                    detail: format!(
                        "Extracted {}x{} embedded raster preview from HEIF ({}, full {}x{}, items={})",
                        img.width,
                        img.height,
                        hinfo.major_brand,
                        hdr.oriented_width,
                        hdr.oriented_height,
                        hinfo.item_types.len()
                    ),
                };
                return Ok((img, diag));
            }
        }
    }

    let w = hdr.oriented_width.clamp(1, 512);
    let h = hdr.oriented_height.clamp(1, 512);
    let rgba = render_diagnostic_placeholder_rgba(w, h, [148, 163, 184, 255], [241, 245, 249, 255]);
    let mut img = RasterImage::new_rgba(w, h, rgba)?;
    img.format = ImageFormat::Heic;
    img.dpi = hdr.dpi;
    img.exif_orientation_applied = hdr.orientation;
    img.text_metadata.insert(
        "passthrough_dimensions".to_string(),
        format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
    );
    if let Some(ref parsed_heif) = parsed {
        populate_heif_text_metadata(&mut img, parsed_heif, exif_pair.as_ref().map(|e| e.0));
    }
    let brand = parsed.as_ref().map(|p| p.info.major_brand.clone());
    let codec = parsed.as_ref().and_then(|p| p.info.codec_fourcc.clone());
    let item_count = parsed
        .as_ref()
        .map(|p| p.info.item_types.len())
        .unwrap_or(0);
    let grid = parsed.as_ref().and_then(|p| p.info.grid_dimensions);
    let diag = MediaContainerDiagnostic {
        format: ImageFormat::Heic,
        status: MediaDecodeStatus::StructuredFallbackPlaceholder,
        warning_code: Some("PGX2-W704-HEIC-PASSTHROUGH"),
        container_brand: brand.clone(),
        codec_fourcc: codec.clone(),
        embedded_item_count: item_count,
        grid_dimensions: grid,
        page_count: 1,
        detail: format!(
            "HEIC/HEIF ({}, codec={}, {}x{}, orient={:?}, items={}) has no embedded raster preview; patent-encumbered HEVC bitstream decoding is omitted in clean-room pure Rust",
            brand.as_deref().unwrap_or("heic"),
            codec.as_deref().unwrap_or("hevc"),
            hdr.oriented_width,
            hdr.oriented_height,
            hdr.orientation,
            item_count
        ),
    };
    Ok((img, diag))
}

fn render_diagnostic_placeholder_rgba(
    w: u32,
    h: u32,
    border_rgba: [u8; 4],
    fill_rgba: [u8; 4],
) -> Vec<u8> {
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    let diag_rgba = [
        ((border_rgba[0] as u16 + fill_rgba[0] as u16 * 3) / 4) as u8,
        ((border_rgba[1] as u16 + fill_rgba[1] as u16 * 3) / 4) as u8,
        ((border_rgba[2] as u16 + fill_rgba[2] as u16 * 3) / 4) as u8,
        255,
    ];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
            let border = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            let on_diag = if w > 8 && h > 8 {
                let d1 =
                    ((x as i64) * (h as i64) - (y as i64) * (w as i64)).abs() <= (w.max(h) as i64);
                let d2 = (((w - 1 - x) as i64) * (h as i64) - (y as i64) * (w as i64)).abs()
                    <= (w.max(h) as i64);
                d1 || d2
            } else {
                false
            };
            let px = if border {
                border_rgba
            } else if on_diag {
                diag_rgba
            } else {
                fill_rgba
            };
            rgba[idx..idx + 4].copy_from_slice(&px);
        }
    }
    rgba
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_pdf_int_entry(dict: &[u8], key: &[u8]) -> Option<u32> {
    let pos = find_bytes(dict, key)?;
    let mut i = pos + key.len();
    while i < dict.len() && dict[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    while i < dict.len() && dict[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    std::str::from_utf8(&dict[start..i])
        .ok()?
        .parse::<u32>()
        .ok()
}

fn parse_pdf_box_f32(haystack: &[u8], key: &[u8]) -> Option<[f32; 4]> {
    let pos = find_bytes(haystack, key)?;
    let tail = &haystack[pos + key.len()..haystack.len().min(pos + key.len() + 160)];
    let lbr = tail.iter().position(|&b| b == b'[')?;
    let rbr = tail[lbr + 1..].iter().position(|&b| b == b']')?;
    let inner = std::str::from_utf8(&tail[lbr + 1..lbr + 1 + rbr]).ok()?;
    let nums: Vec<f32> = inner
        .split_ascii_whitespace()
        .filter_map(|t| t.parse::<f32>().ok())
        .collect();
    if nums.len() >= 4 && nums.iter().take(4).all(|v| v.is_finite()) {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

fn locate_stream_body(obj_slice: &[u8]) -> Option<(&[u8], &[u8])> {
    let s_pos = find_bytes(obj_slice, b"stream")?;
    let dict = &obj_slice[..s_pos];
    let mut data_start = s_pos + 6;
    if data_start < obj_slice.len() && obj_slice[data_start] == b'\r' {
        data_start += 1;
    }
    if data_start < obj_slice.len() && obj_slice[data_start] == b'\n' {
        data_start += 1;
    }
    let e_rel = find_bytes(&obj_slice[data_start..], b"endstream")?;
    let mut data_end = data_start + e_rel;
    while data_end > data_start
        && (obj_slice[data_end - 1] == b'\n' || obj_slice[data_end - 1] == b'\r')
    {
        data_end -= 1;
    }
    Some((dict, &obj_slice[data_start..data_end]))
}

fn try_decode_pdf_image_xobject(
    dict: &[u8],
    stream_data: &[u8],
    budget: &SecurityBudget,
) -> Option<RasterImage> {
    if find_bytes(dict, b"/Subtype").is_none() || find_bytes(dict, b"/Image").is_none() {
        return None;
    }
    let is_dct = find_bytes(dict, b"/DCTDecode").is_some();
    if is_dct {
        return decode_jpeg(stream_data, budget).ok();
    }
    let is_flate = find_bytes(dict, b"/FlateDecode").is_some();
    let has_other_filter = find_bytes(dict, b"/Filter").is_some() && !is_flate;
    if has_other_filter {
        return None;
    }
    let width = extract_pdf_int_entry(dict, b"/Width")?;
    let height = extract_pdf_int_entry(dict, b"/Height")?;
    budget.check_image_dimensions(width, height).ok()?;
    let bpc = extract_pdf_int_entry(dict, b"/BitsPerComponent").unwrap_or(8);
    if bpc != 8 {
        return None;
    }
    let channels: usize = if find_bytes(dict, b"/DeviceGray").is_some() {
        1
    } else if find_bytes(dict, b"/DeviceCMYK").is_some() {
        4
    } else {
        3
    };
    let expected_raw = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(channels)?;
    budget.check_entry_bytes(expected_raw).ok()?;

    let raw = if is_flate {
        zlib_decompress(stream_data, expected_raw, expected_raw.saturating_add(4096)).ok()?
    } else {
        stream_data.to_vec()
    };
    if raw.len() < expected_raw {
        return None;
    }
    let pixel_count = (width as usize) * (height as usize);
    let mut rgba = vec![255u8; pixel_count * 4];
    match channels {
        1 => {
            for i in 0..pixel_count {
                let g = raw[i];
                rgba[i * 4] = g;
                rgba[i * 4 + 1] = g;
                rgba[i * 4 + 2] = g;
            }
        }
        3 => {
            for i in 0..pixel_count {
                rgba[i * 4] = raw[i * 3];
                rgba[i * 4 + 1] = raw[i * 3 + 1];
                rgba[i * 4 + 2] = raw[i * 3 + 2];
            }
        }
        4 => {
            for i in 0..pixel_count {
                let c = (raw[i * 4] as f32) / 255.0;
                let m = (raw[i * 4 + 1] as f32) / 255.0;
                let y = (raw[i * 4 + 2] as f32) / 255.0;
                let k = (raw[i * 4 + 3] as f32) / 255.0;
                rgba[i * 4] = ((1.0 - c) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[i * 4 + 1] = ((1.0 - m) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[i * 4 + 2] = ((1.0 - y) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        _ => return None,
    }
    RasterImage::new_rgba(width, height, rgba).ok()
}

fn fill_rect_rgba(rgba: &mut [u8], dims: (u32, u32), rect: [i32; 4], col: [u8; 4]) {
    let (cw, ch) = dims;
    let [x0, y0, x1, y1] = rect;
    let min_x = x0.min(x1).clamp(0, cw as i32) as u32;
    let max_x = x0.max(x1).clamp(0, cw as i32) as u32;
    let min_y = y0.min(y1).clamp(0, ch as i32) as u32;
    let max_y = y0.max(y1).clamp(0, ch as i32) as u32;
    for y in min_y..max_y {
        let row = (y as usize) * (cw as usize) * 4;
        for x in min_x..max_x {
            let idx = row + (x as usize) * 4;
            rgba[idx..idx + 4].copy_from_slice(&col);
        }
    }
}

fn draw_line_rgba(rgba: &mut [u8], dims: (u32, u32), seg: [f32; 4], col: [u8; 4]) {
    let (cw, ch) = dims;
    let [x0, y0, x1, y1] = seg;
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as i32;
    let steps_clamped = steps.min(4096);
    for s in 0..=steps_clamped {
        let t = (s as f32) / (steps_clamped as f32);
        let px = (x0 + (x1 - x0) * t).round() as i32;
        let py = (y0 + (y1 - y0) * t).round() as i32;
        if px >= 0 && py >= 0 && (px as u32) < cw && (py as u32) < ch {
            let idx = ((py as usize) * (cw as usize) + (px as usize)) * 4;
            rgba[idx..idx + 4].copy_from_slice(&col);
        }
    }
}

fn try_rasterize_pdf_vector_stream(
    stream_text: &str,
    media_box: [f32; 4],
    out_w: u32,
    out_h: u32,
) -> Option<RasterImage> {
    let box_w = (media_box[2] - media_box[0]).abs().max(1.0);
    let box_h = (media_box[3] - media_box[1]).abs().max(1.0);
    let sx = (out_w as f32) / box_w;
    let sy = (out_h as f32) / box_h;

    let mut rgba = vec![255u8; (out_w as usize) * (out_h as usize) * 4];
    let mut nums: Vec<f32> = Vec::new();
    let mut fill_col: [u8; 4] = [30, 41, 59, 255];
    let mut stroke_col: [u8; 4] = [15, 23, 42, 255];
    let mut pending_rects: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut pending_lines: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut cur_pt: Option<(f32, f32)> = None;
    let mut drawn = 0usize;

    let map_pt = |px: f32, py: f32| -> (f32, f32) {
        let gx = (px - media_box[0]) * sx;
        let gy = (media_box[3] - py) * sy;
        (gx, gy)
    };

    for tok in stream_text.split_ascii_whitespace().take(16_384) {
        if let Ok(v) = tok.parse::<f32>() {
            if v.is_finite() {
                nums.push(v);
            }
            continue;
        }
        match tok {
            "rg" if nums.len() >= 3 => {
                let n = nums.len();
                fill_col = [
                    (nums[n - 3].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (nums[n - 2].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (nums[n - 1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    255,
                ];
            }
            "RG" if nums.len() >= 3 => {
                let n = nums.len();
                stroke_col = [
                    (nums[n - 3].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (nums[n - 2].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (nums[n - 1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    255,
                ];
            }
            "g" if !nums.is_empty() => {
                let v = (nums[nums.len() - 1].clamp(0.0, 1.0) * 255.0).round() as u8;
                fill_col = [v, v, v, 255];
            }
            "G" if !nums.is_empty() => {
                let v = (nums[nums.len() - 1].clamp(0.0, 1.0) * 255.0).round() as u8;
                stroke_col = [v, v, v, 255];
            }
            "re" if nums.len() >= 4 => {
                let n = nums.len();
                pending_rects.push((nums[n - 4], nums[n - 3], nums[n - 2], nums[n - 1]));
            }
            "m" if nums.len() >= 2 => {
                let n = nums.len();
                cur_pt = Some((nums[n - 2], nums[n - 1]));
            }
            "l" if nums.len() >= 2 => {
                let n = nums.len();
                let nx = nums[n - 2];
                let ny = nums[n - 1];
                if let Some((ox, oy)) = cur_pt {
                    pending_lines.push((ox, oy, nx, ny));
                }
                cur_pt = Some((nx, ny));
            }
            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                for &(rx, ry, rw, rh) in &pending_rects {
                    let (gx0, gy0) = map_pt(rx, ry);
                    let (gx1, gy1) = map_pt(rx + rw, ry + rh);
                    fill_rect_rgba(
                        &mut rgba,
                        (out_w, out_h),
                        [
                            gx0.round() as i32,
                            gy0.round() as i32,
                            gx1.round() as i32,
                            gy1.round() as i32,
                        ],
                        fill_col,
                    );
                    drawn += 1;
                }
                if matches!(tok, "B" | "B*" | "b" | "b*") {
                    for &(x0, y0, x1, y1) in &pending_lines {
                        let (gx0, gy0) = map_pt(x0, y0);
                        let (gx1, gy1) = map_pt(x1, y1);
                        draw_line_rgba(&mut rgba, (out_w, out_h), [gx0, gy0, gx1, gy1], stroke_col);
                        drawn += 1;
                    }
                }
                pending_rects.clear();
                pending_lines.clear();
            }
            "S" | "s" => {
                for &(rx, ry, rw, rh) in &pending_rects {
                    let (gx0, gy0) = map_pt(rx, ry);
                    let (gx1, gy1) = map_pt(rx + rw, ry + rh);
                    draw_line_rgba(&mut rgba, (out_w, out_h), [gx0, gy0, gx1, gy0], stroke_col);
                    draw_line_rgba(&mut rgba, (out_w, out_h), [gx1, gy0, gx1, gy1], stroke_col);
                    draw_line_rgba(&mut rgba, (out_w, out_h), [gx1, gy1, gx0, gy1], stroke_col);
                    draw_line_rgba(&mut rgba, (out_w, out_h), [gx0, gy1, gx0, gy0], stroke_col);
                    drawn += 1;
                }
                for &(x0, y0, x1, y1) in &pending_lines {
                    let (gx0, gy0) = map_pt(x0, y0);
                    let (gx1, gy1) = map_pt(x1, y1);
                    draw_line_rgba(&mut rgba, (out_w, out_h), [gx0, gy0, gx1, gy1], stroke_col);
                    drawn += 1;
                }
                pending_rects.clear();
                pending_lines.clear();
            }
            "n" => {
                pending_rects.clear();
                pending_lines.clear();
            }
            _ => {}
        }
        nums.clear();
    }

    if drawn == 0 {
        return None;
    }
    RasterImage::new_rgba(out_w, out_h, rgba).ok()
}

/// Decodes an embedded PDF asset by extracting `/XObject /Image` raster streams or rasterizing
/// basic vector content streams, falling back cleanly with explicit diagnostics when unsupported.
pub(crate) fn decode_pdf_with_diagnostics(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(RasterImage, MediaContainerDiagnostic), ImageError> {
    let hdr = probe_image_header(bytes, budget)?;
    let scan = &bytes[..bytes.len().min(budget.max_entry_bytes())];
    let media_box = parse_pdf_box_f32(scan, b"/CropBox")
        .or_else(|| parse_pdf_box_f32(scan, b"/MediaBox"))
        .unwrap_or([
            0.0,
            0.0,
            hdr.oriented_width as f32,
            hdr.oriented_height as f32,
        ]);

    let mut page_count = 0u32;
    let mut obj_count = 0usize;
    let mut pos = 0usize;
    let mut best_raster: Option<RasterImage> = None;
    let mut vector_streams: Vec<String> = Vec::new();
    let mut unsupported_filters: Vec<&'static str> = Vec::new();

    while pos < scan.len() && obj_count < budget.max_pdf_objects().min(2048) {
        let Some(rel_obj) = find_bytes(&scan[pos..], b" obj") else {
            break;
        };
        let obj_start = pos + rel_obj + 4;
        let Some(rel_end) = find_bytes(&scan[obj_start..], b"endobj") else {
            break;
        };
        let obj_slice = &scan[obj_start..obj_start + rel_end];
        pos = obj_start + rel_end + 6;
        obj_count += 1;

        if find_bytes(obj_slice, b"/Type /Page").is_some()
            && find_bytes(obj_slice, b"/Type /Pages").is_none()
        {
            page_count += 1;
        }
        if let Some((dict, stream_data)) = locate_stream_body(obj_slice) {
            if find_bytes(dict, b"/JPXDecode").is_some()
                && !unsupported_filters.contains(&"JPXDecode")
            {
                unsupported_filters.push("JPXDecode");
            }
            if find_bytes(dict, b"/JBIG2Decode").is_some()
                && !unsupported_filters.contains(&"JBIG2Decode")
            {
                unsupported_filters.push("JBIG2Decode");
            }
            if find_bytes(dict, b"/Subtype").is_some() && find_bytes(dict, b"/Image").is_some() {
                if let Some(img) = try_decode_pdf_image_xobject(dict, stream_data, budget) {
                    let area = (img.width as u64) * (img.height as u64);
                    let prev_area = best_raster
                        .as_ref()
                        .map(|b| (b.width as u64) * (b.height as u64))
                        .unwrap_or(0);
                    if area >= prev_area {
                        best_raster = Some(img);
                    }
                }
            } else if vector_streams.len() < 4 && stream_data.len() <= 262_144 {
                let raw_vec = if find_bytes(dict, b"/FlateDecode").is_some() {
                    zlib_decompress(stream_data, stream_data.len().saturating_mul(4), 512 * 1024)
                        .ok()
                } else if find_bytes(dict, b"/Filter").is_none() {
                    Some(stream_data.to_vec())
                } else {
                    None
                };
                if let Some(rv) = raw_vec {
                    if let Ok(st) = std::str::from_utf8(&rv) {
                        if st.contains(" re")
                            || st.contains("\nre")
                            || st.contains(" m")
                            || st.contains(" l")
                        {
                            vector_streams.push(st.to_string());
                        }
                    }
                }
            }
        }
    }

    let pages = page_count.max(1);
    if let Some(mut img) = best_raster {
        img.format = ImageFormat::PdfVector;
        img.dpi = hdr.dpi;
        img.text_metadata.insert(
            "pdf_mediabox_pt".to_string(),
            format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
        );
        let diag = MediaContainerDiagnostic {
            format: ImageFormat::PdfVector,
            status: MediaDecodeStatus::PdfRasterStreamExtracted,
            warning_code: None,
            container_brand: Some("pdf".to_string()),
            codec_fourcc: Some("xobj".to_string()),
            embedded_item_count: obj_count,
            grid_dimensions: None,
            page_count: pages,
            detail: format!(
                "Extracted embedded {}x{} raster XObject from PDF ({}x{}pt, pages={})",
                img.width, img.height, hdr.oriented_width, hdr.oriented_height, pages
            ),
        };
        return Ok((img, diag));
    }

    let out_w = hdr.oriented_width.clamp(1, 512);
    let out_h = hdr.oriented_height.clamp(1, 512);
    for vs in &vector_streams {
        if let Some(mut img) = try_rasterize_pdf_vector_stream(vs, media_box, out_w, out_h) {
            img.format = ImageFormat::PdfVector;
            img.dpi = hdr.dpi;
            img.text_metadata.insert(
                "pdf_mediabox_pt".to_string(),
                format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
            );
            let diag = MediaContainerDiagnostic {
                format: ImageFormat::PdfVector,
                status: MediaDecodeStatus::PdfVectorRasterized,
                warning_code: Some("PGX2-W705-PDF-VECTOR-SUBSET"),
                container_brand: Some("pdf".to_string()),
                codec_fourcc: Some("vec ".to_string()),
                embedded_item_count: obj_count,
                grid_dimensions: None,
                page_count: pages,
                detail: format!(
                    "Rasterized basic PDF vector content stream ({}x{}pt -> {}x{}px, pages={})",
                    hdr.oriented_width, hdr.oriented_height, out_w, out_h, pages
                ),
            };
            return Ok((img, diag));
        }
    }

    let rgba = render_diagnostic_placeholder_rgba(
        out_w,
        out_h,
        [100, 116, 139, 255],
        [248, 250, 252, 255],
    );
    let mut img = RasterImage::new_rgba(out_w, out_h, rgba)?;
    img.format = ImageFormat::PdfVector;
    img.dpi = hdr.dpi;
    img.text_metadata.insert(
        "passthrough_dimensions".to_string(),
        format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
    );
    let reason = if unsupported_filters.is_empty() {
        "no pure-Rust decodable raster XObject or basic path stream".to_string()
    } else {
        format!(
            "unsupported PDF filters: {}",
            unsupported_filters.join(", ")
        )
    };
    let diag = MediaContainerDiagnostic {
        format: ImageFormat::PdfVector,
        status: MediaDecodeStatus::StructuredFallbackPlaceholder,
        warning_code: Some("PGX2-W705-PDF-PASSTHROUGH"),
        container_brand: Some("pdf".to_string()),
        codec_fourcc: None,
        embedded_item_count: obj_count,
        grid_dimensions: None,
        page_count: pages,
        detail: format!(
            "PDF media {}x{}pt (pages={}) fell back to diagnostic placeholder ({})",
            hdr.oriented_width, hdr.oriented_height, pages, reason
        ),
    };
    Ok((img, diag))
}

#[cfg(test)]
mod media_container_coverage_tests {
    use super::*;
    use crate::jpeg::encode_jpeg_rgba;
    use crate::png::encode_png_rgba;
    use crate::zlib::zlib_compress;

    fn make_box(btype: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let len = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(body);
        out
    }

    fn make_full_box(btype: &[u8; 4], version: u8, flags: [u8; 3], body: &[u8]) -> Vec<u8> {
        let mut inner = Vec::with_capacity(4 + body.len());
        inner.push(version);
        inner.extend_from_slice(&flags);
        inner.extend_from_slice(body);
        make_box(btype, &inner)
    }

    #[test]
    fn heif_box_parser_covers_v3_infe_v2_iloc_dimg_av1c_extended_size_and_fallback() {
        let budget = SecurityBudget::strict_default();
        assert!(inspect_heif_container(b"short", &budget).is_err());

        let mut ftyp_body = Vec::new();
        ftyp_body.extend_from_slice(b"avif");
        ftyp_body.extend_from_slice(&0u32.to_be_bytes());
        ftyp_body.extend_from_slice(b"mif1");
        ftyp_body.extend_from_slice(&[0x01, 0x7F, b'A', b'B']);
        let ftyp = make_box(b"ftyp", &ftyp_body);

        let mut infe_v3_body = Vec::new();
        infe_v3_body.extend_from_slice(&10u32.to_be_bytes());
        infe_v3_body.extend_from_slice(&0u16.to_be_bytes());
        infe_v3_body.extend_from_slice(b"av01");
        let infe_v3 = make_full_box(b"infe", 3, [0, 0, 0], &infe_v3_body);

        let mut iinf_v1_body = Vec::new();
        iinf_v1_body.extend_from_slice(&1u32.to_be_bytes());
        iinf_v1_body.extend_from_slice(&infe_v3);
        let iinf = make_full_box(b"iinf", 1, [0, 0, 0], &iinf_v1_body);

        let mut dimg_body = Vec::new();
        dimg_body.extend_from_slice(&10u32.to_be_bytes());
        dimg_body.extend_from_slice(&4u16.to_be_bytes());
        dimg_body.extend_from_slice(&1u32.to_be_bytes());
        let dimg = make_box(b"dimg", &dimg_body);
        let iref = make_full_box(b"iref", 1, [0, 0, 0], &dimg);

        let av1c = make_box(b"av1C", &[0x81, 0x04, 0x0C, 0x00]);
        let mut ispe_body = Vec::new();
        ispe_body.extend_from_slice(&64u32.to_be_bytes());
        ispe_body.extend_from_slice(&48u32.to_be_bytes());
        let ispe = make_full_box(b"ispe", 0, [0, 0, 0], &ispe_body);
        let ipco = make_box(b"ipco", &[av1c, ispe].concat());
        let iprp = make_box(b"iprp", &ipco);

        let mut iloc_body = Vec::new();
        iloc_body.push(0x44);
        iloc_body.push(0x44);
        iloc_body.extend_from_slice(&1u32.to_be_bytes());
        iloc_body.extend_from_slice(&10u32.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u32.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u32.to_be_bytes());
        iloc_body.extend_from_slice(&0u32.to_be_bytes());
        iloc_body.extend_from_slice(&8u32.to_be_bytes());
        let iloc = make_full_box(b"iloc", 2, [0, 0, 0], &iloc_body);

        let meta = make_full_box(b"meta", 0, [0, 0, 0], &[iinf, iref, iprp, iloc].concat());

        let mut ext_box = Vec::new();
        ext_box.extend_from_slice(&1u32.to_be_bytes());
        ext_box.extend_from_slice(b"free");
        ext_box.extend_from_slice(&20u64.to_be_bytes());
        ext_box.extend_from_slice(&[0u8; 4]);

        let mut eof_box = Vec::new();
        eof_box.extend_from_slice(&0u32.to_be_bytes());
        eof_box.extend_from_slice(b"mdat");
        eof_box.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);

        let mut file = Vec::new();
        file.extend_from_slice(&ftyp);
        file.extend_from_slice(&meta);
        file.extend_from_slice(&ext_box);
        file.extend_from_slice(&eof_box);

        let info = inspect_heif_container(&file, &budget).unwrap();
        assert_eq!(info.major_brand, "avif");
        assert_eq!(info.codec_fourcc.as_deref(), Some("av01"));
        assert_eq!(info.grid_dimensions, Some((4, 1)));
        assert!(info.compatible_brands.iter().any(|b| b.contains('?')));

        let (img, diag) = decode_heic_with_diagnostics(&file, &budget).unwrap();
        assert_eq!(img.format, ImageFormat::Heic);
        assert_eq!(
            diag.status,
            MediaDecodeStatus::StructuredFallbackPlaceholder
        );
        assert!(diag.is_lossy_or_placeholder());
        assert_eq!(diag.warning_code, Some("PGX2-W704-HEIC-PASSTHROUGH"));
    }

    #[test]
    fn heif_extracts_embedded_png_and_jpeg_previews_via_iloc() {
        let budget = SecurityBudget::strict_default();
        let src_rgba = [200u8, 40, 80, 255].repeat(16);
        let png_bytes = encode_png_rgba(4, 4, &src_rgba, None).unwrap();
        let jpg_bytes = encode_jpeg_rgba(4, 4, &src_rgba, 85, None).unwrap();

        for (tag, payload) in [(b"png ", png_bytes), (b"jpeg", jpg_bytes)] {
            let mut ftyp_body = Vec::new();
            ftyp_body.extend_from_slice(b"heic");
            ftyp_body.extend_from_slice(&0u32.to_be_bytes());
            ftyp_body.extend_from_slice(b"mif1");
            let ftyp = make_box(b"ftyp", &ftyp_body);

            let mut infe_body = Vec::new();
            infe_body.extend_from_slice(&2u16.to_be_bytes());
            infe_body.extend_from_slice(&0u16.to_be_bytes());
            infe_body.extend_from_slice(tag);
            let infe = make_full_box(b"infe", 2, [0, 0, 0], &infe_body);
            let mut iinf_body = Vec::new();
            iinf_body.extend_from_slice(&1u16.to_be_bytes());
            iinf_body.extend_from_slice(&infe);
            let iinf = make_full_box(b"iinf", 0, [0, 0, 0], &iinf_body);

            let mut thmb_body = Vec::new();
            thmb_body.extend_from_slice(&2u16.to_be_bytes());
            thmb_body.extend_from_slice(&1u16.to_be_bytes());
            thmb_body.extend_from_slice(&1u16.to_be_bytes());
            let thmb = make_box(b"thmb", &thmb_body);
            let iref = make_full_box(b"iref", 0, [0, 0, 0], &thmb);

            let hvcc = make_box(b"hvcC", &[0x01, 0x02, 0x03]);
            let mut ispe_body = Vec::new();
            ispe_body.extend_from_slice(&32u32.to_be_bytes());
            ispe_body.extend_from_slice(&24u32.to_be_bytes());
            let ispe = make_full_box(b"ispe", 0, [0, 0, 0], &ispe_body);
            let iprp = make_box(b"iprp", &make_box(b"ipco", &[hvcc, ispe].concat()));

            let build_iloc = |offset: u32, len: u32| -> Vec<u8> {
                let mut b = Vec::new();
                b.push(0x44);
                b.push(0x00);
                b.extend_from_slice(&1u16.to_be_bytes());
                b.extend_from_slice(&2u16.to_be_bytes());
                b.extend_from_slice(&0u16.to_be_bytes());
                b.extend_from_slice(&1u16.to_be_bytes());
                b.extend_from_slice(&offset.to_be_bytes());
                b.extend_from_slice(&len.to_be_bytes());
                make_full_box(b"iloc", 0, [0, 0, 0], &b)
            };

            let dummy_meta = make_full_box(
                b"meta",
                0,
                [0, 0, 0],
                &[
                    iinf.clone(),
                    iref.clone(),
                    iprp.clone(),
                    build_iloc(0, payload.len() as u32),
                ]
                .concat(),
            );
            let payload_offset = (ftyp.len() + dummy_meta.len() + 8) as u32;
            let meta = make_full_box(
                b"meta",
                0,
                [0, 0, 0],
                &[
                    iinf,
                    iref,
                    iprp,
                    build_iloc(payload_offset, payload.len() as u32),
                ]
                .concat(),
            );
            let mdat = make_box(b"mdat", &payload);

            let mut heic = Vec::new();
            heic.extend_from_slice(&ftyp);
            heic.extend_from_slice(&meta);
            heic.extend_from_slice(&mdat);

            let (img, diag) = decode_heic_with_diagnostics(&heic, &budget).unwrap();
            assert_eq!(img.width, 4);
            assert_eq!(img.height, 4);
            assert_eq!(diag.status, MediaDecodeStatus::EmbeddedPreviewExtracted);
            assert_eq!(diag.warning_code, Some("PGX2-W704-HEIC-PREVIEW"));
        }
    }

    #[test]
    fn pdf_decodes_flate_gray_rgb_cmyk_dct_vectors_and_reports_unsupported_filters() {
        let budget = SecurityBudget::strict_default();

        let gray_z = zlib_compress(&[10u8, 80, 160, 240]);
        let rgb_z = zlib_compress(&[255u8, 0, 0, 0, 255, 0, 0, 0, 255, 128, 128, 128]);
        let cmyk_z = zlib_compress(&[
            0u8, 255, 255, 0, 255, 0, 255, 0, 255, 255, 0, 0, 0, 0, 0, 255,
        ]);
        let jpg = encode_jpeg_rgba(4, 4, &[40u8, 120, 200, 255].repeat(16), 85, None).unwrap();

        let make_img_pdf = |cs: &str, filter: &str, w: u32, h: u32, payload: &[u8]| -> Vec<u8> {
            let mut out = format!(
                "%PDF-1.7\n1 0 obj\n<< /Type /Page /MediaBox [0 0 100 100] >>\nendobj\n2 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {} {} /Length {} >>\nstream\n",
                w, h, cs, filter, payload.len()
            )
            .into_bytes();
            out.extend_from_slice(payload);
            out.extend_from_slice(b"\nendstream\nendobj\n%%EOF");
            out
        };

        for (cs, filter, w, h, payload) in [
            (
                "/DeviceGray",
                "/Filter /FlateDecode",
                2u32,
                2u32,
                gray_z.as_slice(),
            ),
            (
                "/DeviceRGB",
                "/Filter /FlateDecode",
                2u32,
                2u32,
                rgb_z.as_slice(),
            ),
            (
                "/DeviceCMYK",
                "/Filter /FlateDecode",
                2u32,
                2u32,
                cmyk_z.as_slice(),
            ),
            (
                "/DeviceRGB",
                "/Filter /DCTDecode",
                4u32,
                4u32,
                jpg.as_slice(),
            ),
        ] {
            let pdf = make_img_pdf(cs, filter, w, h, payload);
            let (img, diag) = decode_pdf_with_diagnostics(&pdf, &budget).unwrap();
            assert_eq!(img.width, w);
            assert_eq!(img.height, h);
            assert_eq!(diag.status, MediaDecodeStatus::PdfRasterStreamExtracted);
            assert!(!diag.is_lossy_or_placeholder());
        }

        let vec_ops = "0.1 0.2 0.8 rg 10 10 40 30 re f 0.9 0.1 0.1 RG 0.5 g 0.2 G 5 5 m 60 60 l 15 15 20 20 re B 0 0 10 10 re S 1 1 5 5 re n";
        let vec_z = zlib_compress(vec_ops.as_bytes());
        let mut vec_pdf = format!(
            "%PDF-1.7\n1 0 obj\n<< /Type /Page /CropBox [0 0 80 80] >>\nendobj\n2 0 obj\n<< /Filter /FlateDecode /Length {} >>\nstream\n",
            vec_z.len()
        )
        .into_bytes();
        vec_pdf.extend_from_slice(&vec_z);
        vec_pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF");
        let (vimg, vdiag) = decode_pdf_with_diagnostics(&vec_pdf, &budget).unwrap();
        assert_eq!(vdiag.status, MediaDecodeStatus::PdfVectorRasterized);
        assert!(vimg.rgba.iter().any(|&b| b != 255));

        let unsup_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Page /MediaBox [0 0 120 90] >>\nendobj\n2 0 obj\n<< /Type /XObject /Subtype /Image /Filter /JPXDecode /Length 4 >>\nstream\n1234\nendstream\nendobj\n3 0 obj\n<< /Type /XObject /Subtype /Image /Filter /JBIG2Decode /Length 4 >>\nstream\n5678\nendstream\nendobj\n%%EOF";
        let (_, udiag) = decode_pdf_with_diagnostics(unsup_pdf, &budget).unwrap();
        assert_eq!(
            udiag.status,
            MediaDecodeStatus::StructuredFallbackPlaceholder
        );
        assert!(udiag.detail.contains("JPXDecode"));
        assert!(udiag.detail.contains("JBIG2Decode"));
    }

    #[test]
    fn heif_full_isobmff_pitm_ipma_irot_imir_colr_pixi_auxc_iref_exif_and_idat() {
        let budget = SecurityBudget::strict_default();
        let make_box = |btype: &[u8; 4], body: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + body.len());
            out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
            out.extend_from_slice(btype);
            out.extend_from_slice(body);
            out
        };

        let ftyp = make_box(b"ftyp", b"heic\x00\x00\x00\x00mif1heic");
        let pitm = make_box(b"pitm", &[0, 0, 0, 0, 0, 2]);

        let mut ispe_thumb = vec![0u8; 12];
        ispe_thumb[4..8].copy_from_slice(&160u32.to_be_bytes());
        ispe_thumb[8..12].copy_from_slice(&120u32.to_be_bytes());
        let mut ispe_primary = vec![0u8; 12];
        ispe_primary[4..8].copy_from_slice(&1200u32.to_be_bytes());
        ispe_primary[8..12].copy_from_slice(&800u32.to_be_bytes());
        let irot = make_box(b"irot", &[3]);
        let imir = make_box(b"imir", &[1]);
        let colr_ricc = make_box(b"colr", b"rICC\x00\x01\x02\x03\x04\x05");
        let pixi = make_box(b"pixi", &[0, 0, 0, 0, 3, 10, 10, 10]);
        let auxc = make_box(
            b"auxC",
            b"\x00\x00\x00\x00urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\x00",
        );
        let hvcc = make_box(b"hvcC", &[1, 0, 0, 0]);
        let ipco = make_box(
            b"ipco",
            &[
                make_box(b"ispe", &ispe_thumb),
                make_box(b"ispe", &ispe_primary),
                irot,
                imir,
                colr_ricc,
                pixi,
                auxc,
                hvcc,
            ]
            .concat(),
        );
        let mut ipma_body = vec![0, 0, 0, 0];
        ipma_body.extend_from_slice(&1u32.to_be_bytes());
        ipma_body.extend_from_slice(&2u16.to_be_bytes());
        ipma_body.push(6);
        ipma_body.extend_from_slice(&[0x82, 0x83, 0x84, 0x05, 0x06, 0x08]);
        let ipma = make_box(b"ipma", &ipma_body);
        let iprp = make_box(b"iprp", &[ipco, ipma].concat());

        let infe_primary = make_box(b"infe", &[2, 0, 0, 0, 0, 2, 0, 0, b'h', b'v', b'c', b'1']);
        let infe_thumb = make_box(b"infe", &[2, 0, 0, 0, 0, 1, 0, 0, b'p', b'n', b'g', b' ']);
        let infe_exif = make_box(b"infe", &[2, 0, 0, 0, 0, 3, 0, 0, b'E', b'x', b'i', b'f']);
        let iinf = make_box(
            b"iinf",
            &[vec![0, 0, 0, 0, 0, 3], infe_primary, infe_thumb, infe_exif].concat(),
        );

        let thmb = make_box(b"thmb", &[0, 1, 0, 1, 0, 2]);
        let cdsc = make_box(b"cdsc", &[0, 3, 0, 1, 0, 2]);
        let iref = make_box(b"iref", &[vec![0, 0, 0, 0], thmb, cdsc].concat());

        let thumb_png = crate::png::encode_png_rgba(
            4,
            2,
            &[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 10, 20, 30, 255,
                40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
            ],
            None,
        )
        .unwrap();
        let exif_tiff = crate::exif::build_minimal_exif_tiff_orientation(
            ExifOrientation::Normal,
            crate::header::PhysicalDpi::sanitized(300.0, 300.0),
        );
        let mut exif_item = vec![0u8, 0, 0, 6];
        exif_item.extend_from_slice(b"Exif\0\0");
        exif_item.extend_from_slice(&exif_tiff);

        let mut idat_payload = Vec::new();
        idat_payload.extend_from_slice(&thumb_png);
        let exif_idat_off = idat_payload.len() as u32;
        idat_payload.extend_from_slice(&exif_item);
        let idat = make_box(b"idat", &idat_payload);

        let mut iloc_body = vec![1, 0, 0, 0, 0x44, 0x00, 0, 2];
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u32.to_be_bytes());
        iloc_body.extend_from_slice(&(thumb_png.len() as u32).to_be_bytes());

        iloc_body.extend_from_slice(&3u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&exif_idat_off.to_be_bytes());
        iloc_body.extend_from_slice(&(exif_item.len() as u32).to_be_bytes());
        let iloc = make_box(b"iloc", &iloc_body);

        let meta = make_box(
            b"meta",
            &[vec![0, 0, 0, 0], pitm, iinf, iprp, iref, iloc, idat].concat(),
        );
        let heic = [ftyp, meta].concat();

        let hdr = probe_image_header(&heic, &budget).unwrap();
        assert_eq!((hdr.width, hdr.height), (1200, 800));
        assert_eq!(hdr.orientation, ExifOrientation::Transpose);
        assert_eq!((hdr.oriented_width, hdr.oriented_height), (800, 1200));
        assert_eq!(hdr.bit_depth, 10);
        assert!(hdr.has_alpha);
        assert!(hdr.has_icc_profile);
        assert!((hdr.dpi.x_dpi - 300.0).abs() < 0.1);

        let (img, diag) = decode_heic_with_diagnostics(&heic, &budget).unwrap();
        assert_eq!(diag.status, MediaDecodeStatus::EmbeddedPreviewExtracted);
        assert_eq!(diag.warning_code, Some("PGX2-W704-HEIC-PREVIEW"));
        assert_eq!((img.width, img.height), (2, 4));
        assert_eq!(img.exif_orientation_applied, ExifOrientation::Transpose);
        assert_eq!(
            img.text_metadata
                .get("heif_primary_item_id")
                .map(String::as_str),
            Some("2")
        );
        assert_eq!(
            img.text_metadata
                .get("heif_irot_degrees_ccw")
                .map(String::as_str),
            Some("270")
        );
        assert_eq!(
            img.text_metadata.get("heif_imir_axis").map(String::as_str),
            Some("horizontal")
        );
        assert_eq!(
            img.text_metadata.get("heif_pixi_bits").map(String::as_str),
            Some("10,10,10")
        );
        assert_eq!(
            img.text_metadata
                .get("heif_exif_item_id")
                .map(String::as_str),
            Some("3")
        );
        assert!(img.text_metadata.contains_key("heif_codec_tradeoff"));
    }

    #[test]
    fn heif_enforces_security_budget_and_depth_limits_fail_closed() {
        let make_box = |btype: &[u8; 4], body: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + body.len());
            out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
            out.extend_from_slice(btype);
            out.extend_from_slice(body);
            out
        };

        let ftyp = make_box(b"ftyp", b"heic\x00\x00\x00\x00mif1heic");
        let mut nested = make_box(b"ispe", &[0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 16]);
        for _ in 0..10 {
            let mut m = vec![0u8; 4];
            m.extend_from_slice(&nested);
            nested = make_box(b"meta", &m);
        }
        let deep_heic = [ftyp.clone(), nested].concat();
        let budget = SecurityBudget::strict_default();
        assert!(inspect_heif_container(&deep_heic, &budget).is_err());

        let tiny_budget = SecurityBudget::strict_default().with_max_entry_bytes(32);
        let over_budget = [ftyp, vec![0u8; 64]].concat();
        assert!(matches!(
            inspect_heif_container(&over_budget, &tiny_budget),
            Err(ImageError::Budget(_))
        ));
    }
}
