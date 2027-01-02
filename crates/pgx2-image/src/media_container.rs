#![forbid(unsafe_code)]

//! Pure-Rust ISOBMFF/HEIF container inspection + preview extraction and
//! PDF embedded raster (`/XObject /Image`) + basic vector content-stream rendering.

use crate::exif::{apply_exif_orientation_rgba, parse_exif_tiff_block, ExifMetadata};
use crate::header::{probe_image_header, ColorModel, ExifOrientation, ImageError, ImageFormat};
use crate::icc::{apply_cicp_to_rgba, apply_icc_profile_to_rgba, MAX_ICC_PROFILE_BYTES};
use crate::jpeg::decode_jpeg;
use crate::png::decode_png;
use crate::zlib::zlib_decompress;
use crate::RasterImage;
use pgx2_contracts::SecurityBudget;
use std::collections::{BTreeMap, BTreeSet};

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

#[inline]
fn is_pdf_whitespace(b: u8) -> bool {
    matches!(b, 0x00 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

#[inline]
fn is_pdf_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

#[inline]
fn is_pdf_boundary(b: u8) -> bool {
    is_pdf_whitespace(b) || is_pdf_delimiter(b)
}

fn skip_pdf_ws_and_comments(data: &[u8], pos: &mut usize) {
    while *pos < data.len() {
        let b = data[*pos];
        if is_pdf_whitespace(b) {
            *pos += 1;
        } else if b == b'%' {
            *pos += 1;
            while *pos < data.len() && data[*pos] != b'\n' && data[*pos] != b'\r' {
                *pos += 1;
            }
        } else {
            break;
        }
    }
}

fn read_pdf_token_end(data: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < data.len() && !is_pdf_boundary(data[i]) {
        i += 1;
    }
    i
}

fn read_pdf_value_span(data: &[u8], start: usize, depth: usize) -> Option<(usize, usize)> {
    if depth > 16 {
        return None;
    }
    let mut pos = start;
    skip_pdf_ws_and_comments(data, &mut pos);
    if pos >= data.len() {
        return None;
    }
    let val_start = pos;
    match data[pos] {
        b'<' if pos + 1 < data.len() && data[pos + 1] == b'<' => {
            pos += 2;
            let mut nesting = 1usize;
            while pos < data.len() && nesting > 0 {
                skip_pdf_ws_and_comments(data, &mut pos);
                if pos >= data.len() {
                    break;
                }
                if data[pos] == b'(' {
                    let (_, end) = read_pdf_value_span(data, pos, depth + 1)?;
                    pos = end;
                } else if data[pos] == b'<' && pos + 1 < data.len() && data[pos + 1] == b'<' {
                    nesting += 1;
                    pos += 2;
                } else if data[pos] == b'>' && pos + 1 < data.len() && data[pos + 1] == b'>' {
                    nesting -= 1;
                    pos += 2;
                } else {
                    pos += 1;
                }
            }
            if nesting == 0 {
                Some((val_start, pos))
            } else {
                None
            }
        }
        b'<' => {
            pos += 1;
            while pos < data.len() && data[pos] != b'>' {
                pos += 1;
            }
            if pos < data.len() {
                Some((val_start, pos + 1))
            } else {
                None
            }
        }
        b'(' => {
            pos += 1;
            let mut parens = 1usize;
            while pos < data.len() && parens > 0 {
                match data[pos] {
                    b'\\' => {
                        pos = (pos + 2).min(data.len());
                    }
                    b'(' => {
                        parens += 1;
                        pos += 1;
                    }
                    b')' => {
                        parens -= 1;
                        pos += 1;
                    }
                    _ => {
                        pos += 1;
                    }
                }
            }
            if parens == 0 {
                Some((val_start, pos))
            } else {
                None
            }
        }
        b'[' => {
            pos += 1;
            let mut brackets = 1usize;
            while pos < data.len() && brackets > 0 {
                skip_pdf_ws_and_comments(data, &mut pos);
                if pos >= data.len() {
                    break;
                }
                match data[pos] {
                    b'(' => {
                        let (_, end) = read_pdf_value_span(data, pos, depth + 1)?;
                        pos = end;
                    }
                    b'<' if pos + 1 < data.len() && data[pos + 1] == b'<' => {
                        let (_, end) = read_pdf_value_span(data, pos, depth + 1)?;
                        pos = end;
                    }
                    b'<' => {
                        let (_, end) = read_pdf_value_span(data, pos, depth + 1)?;
                        pos = end;
                    }
                    b'[' => {
                        brackets += 1;
                        pos += 1;
                    }
                    b']' => {
                        brackets -= 1;
                        pos += 1;
                    }
                    _ => {
                        pos += 1;
                    }
                }
            }
            if brackets == 0 {
                Some((val_start, pos))
            } else {
                None
            }
        }
        b'/' => {
            let end = read_pdf_token_end(data, pos + 1);
            Some((val_start, end))
        }
        _ => {
            let end1 = read_pdf_token_end(data, pos);
            if end1 == val_start {
                return None;
            }
            if data[val_start..end1].iter().all(|b| b.is_ascii_digit()) {
                let mut probe = end1;
                skip_pdf_ws_and_comments(data, &mut probe);
                let end2 = read_pdf_token_end(data, probe);
                if end2 > probe && data[probe..end2].iter().all(|b| b.is_ascii_digit()) {
                    let mut probe2 = end2;
                    skip_pdf_ws_and_comments(data, &mut probe2);
                    let end3 = read_pdf_token_end(data, probe2);
                    if end3 == probe2 + 1 && data[probe2] == b'R' {
                        return Some((val_start, end3));
                    }
                }
            }
            Some((val_start, end1))
        }
    }
}

fn find_outer_pdf_dict(slice: &[u8]) -> Option<&[u8]> {
    let mut pos = 0usize;
    skip_pdf_ws_and_comments(slice, &mut pos);
    let start = if pos + 1 < slice.len() && slice[pos] == b'<' && slice[pos + 1] == b'<' {
        pos
    } else {
        find_bytes(slice, b"<<")?
    };
    let (s, e) = read_pdf_value_span(slice, start, 0)?;
    if e >= s + 4 && &slice[s..s + 2] == b"<<" && &slice[e - 2..e] == b">>" {
        Some(&slice[s + 2..e - 2])
    } else {
        None
    }
}

fn parse_pdf_dict_entries(dict_slice: &[u8]) -> Vec<(&[u8], &[u8])> {
    let inner = find_outer_pdf_dict(dict_slice).unwrap_or(dict_slice);
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut count = 0usize;
    while pos < inner.len() && count < 1024 {
        skip_pdf_ws_and_comments(inner, &mut pos);
        if pos >= inner.len() {
            break;
        }
        if inner[pos] != b'/' {
            let Some((_, end)) = read_pdf_value_span(inner, pos, 0) else {
                pos += 1;
                continue;
            };
            pos = end.max(pos + 1);
            continue;
        }
        let key_start = pos;
        let key_end = read_pdf_token_end(inner, pos + 1);
        pos = key_end;
        let Some((val_start, val_end)) = read_pdf_value_span(inner, pos, 0) else {
            break;
        };
        out.push((&inner[key_start..key_end], &inner[val_start..val_end]));
        pos = val_end;
        count += 1;
    }
    out
}

fn extract_pdf_dict_value<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    for (k, v) in parse_pdf_dict_entries(dict) {
        if k == key {
            return Some(v);
        }
    }
    None
}

fn parse_pdf_indirect_ref(val: &[u8]) -> Option<u32> {
    let s = std::str::from_utf8(val).ok()?.trim();
    let mut parts = s.split_ascii_whitespace();
    let obj_num = parts.next()?.parse::<u32>().ok()?;
    let _gen_num = parts.next()?.parse::<u16>().ok()?;
    let r_tok = parts.next()?;
    if r_tok == "R" && parts.next().is_none() {
        Some(obj_num)
    } else {
        None
    }
}

fn parse_pdf_u32_direct(val: &[u8]) -> Option<u32> {
    std::str::from_utf8(val).ok()?.trim().parse::<u32>().ok()
}

fn parse_pdf_f32_direct(val: &[u8]) -> Option<f32> {
    let v = std::str::from_utf8(val).ok()?.trim().parse::<f32>().ok()?;
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

fn extract_pdf_int_entry(dict: &[u8], key: &[u8]) -> Option<u32> {
    if let Some(val) = extract_pdf_dict_value(dict, key) {
        if let Some(n) = parse_pdf_u32_direct(val) {
            return Some(n);
        }
    }
    let pos = find_bytes(dict, key)?;
    let after = pos + key.len();
    if after < dict.len() && !is_pdf_boundary(dict[after]) {
        return None;
    }
    let mut i = after;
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

fn parse_pdf_array_items(slice: &[u8]) -> Option<Vec<&[u8]>> {
    let mut pos = 0usize;
    skip_pdf_ws_and_comments(slice, &mut pos);
    if pos >= slice.len() || slice[pos] != b'[' {
        return None;
    }
    let (s, e) = read_pdf_value_span(slice, pos, 0)?;
    if e < s + 2 || slice[s] != b'[' || slice[e - 1] != b']' {
        return None;
    }
    let inner = &slice[s + 1..e - 1];
    let mut out = Vec::new();
    let mut cur = 0usize;
    while cur < inner.len() && out.len() < 1024 {
        skip_pdf_ws_and_comments(inner, &mut cur);
        if cur >= inner.len() {
            break;
        }
        let (is, ie) = read_pdf_value_span(inner, cur, 0)?;
        out.push(&inner[is..ie]);
        cur = ie;
    }
    Some(out)
}

fn parse_pdf_f32_array(slice: &[u8]) -> Option<Vec<f32>> {
    let items = parse_pdf_array_items(slice)?;
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        out.push(parse_pdf_f32_direct(it)?);
    }
    Some(out)
}

fn parse_pdf_i32_array(slice: &[u8]) -> Option<Vec<i32>> {
    let items = parse_pdf_array_items(slice)?;
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let v = std::str::from_utf8(it).ok()?.trim().parse::<i32>().ok()?;
        out.push(v);
    }
    Some(out)
}

fn parse_pdf_string_bytes(val: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0usize;
    skip_pdf_ws_and_comments(val, &mut pos);
    if pos >= val.len() {
        return None;
    }
    if val[pos] == b'<' && (pos + 1 >= val.len() || val[pos + 1] != b'<') {
        let start = pos + 1;
        let end = val[start..].iter().position(|&b| b == b'>')? + start;
        return decode_ascii_hex(&val[start..end], 1024 * 1024);
    }
    if val[pos] == b'(' {
        let mut out = Vec::new();
        pos += 1;
        let mut parens = 1usize;
        while pos < val.len() && parens > 0 {
            let b = val[pos];
            match b {
                b'\\' => {
                    pos += 1;
                    if pos >= val.len() {
                        break;
                    }
                    match val[pos] {
                        b'n' => {
                            out.push(b'\n');
                            pos += 1;
                        }
                        b'r' => {
                            out.push(b'\r');
                            pos += 1;
                        }
                        b't' => {
                            out.push(b'\t');
                            pos += 1;
                        }
                        b'b' => {
                            out.push(0x08);
                            pos += 1;
                        }
                        b'f' => {
                            out.push(0x0C);
                            pos += 1;
                        }
                        b'(' | b')' | b'\\' => {
                            out.push(val[pos]);
                            pos += 1;
                        }
                        b'\r' => {
                            pos += 1;
                            if pos < val.len() && val[pos] == b'\n' {
                                pos += 1;
                            }
                        }
                        b'\n' => {
                            pos += 1;
                        }
                        c if (b'0'..=b'7').contains(&c) => {
                            let mut oct = (c - b'0') as u32;
                            pos += 1;
                            for _ in 0..2 {
                                if pos < val.len() && (b'0'..=b'7').contains(&val[pos]) {
                                    oct = (oct << 3) | ((val[pos] - b'0') as u32);
                                    pos += 1;
                                } else {
                                    break;
                                }
                            }
                            out.push((oct & 0xFF) as u8);
                        }
                        other => {
                            out.push(other);
                            pos += 1;
                        }
                    }
                }
                b'(' => {
                    parens += 1;
                    out.push(b'(');
                    pos += 1;
                }
                b')' => {
                    parens -= 1;
                    if parens > 0 {
                        out.push(b')');
                    }
                    pos += 1;
                }
                _ => {
                    out.push(b);
                    pos += 1;
                }
            }
        }
        return Some(out);
    }
    None
}

fn decode_ascii_hex(data: &[u8], max_out: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut hi: Option<u8> = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        if is_pdf_whitespace(b) {
            continue;
        }
        let nib = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        if let Some(h) = hi.take() {
            if out.len() >= max_out {
                return None;
            }
            out.push((h << 4) | nib);
        } else {
            hi = Some(nib);
        }
    }
    if let Some(h) = hi {
        if out.len() >= max_out {
            return None;
        }
        out.push(h << 4);
    }
    Some(out)
}

fn decode_ascii85(data: &[u8], max_out: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut group = [0u32; 5];
    let mut count = 0usize;
    let mut i = 0usize;
    while i < data.len() {
        let b = data[i];
        i += 1;
        if is_pdf_whitespace(b) {
            continue;
        }
        if b == b'~' {
            break;
        }
        if b == b'z' && count == 0 {
            if out.len().saturating_add(4) > max_out {
                return None;
            }
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&b) {
            return None;
        }
        group[count] = (b - b'!') as u32;
        count += 1;
        if count == 5 {
            let val = group
                .iter()
                .try_fold(0u64, |acc, &d| acc.checked_mul(85)?.checked_add(d as u64))?;
            let word = u32::try_from(val).ok()?;
            if out.len().saturating_add(4) > max_out {
                return None;
            }
            out.extend_from_slice(&word.to_be_bytes());
            count = 0;
        }
    }
    if count >= 2 {
        for slot in group.iter_mut().skip(count) {
            *slot = 84;
        }
        let val = group
            .iter()
            .try_fold(0u64, |acc, &d| acc.checked_mul(85)?.checked_add(d as u64))?;
        let word = u32::try_from(val).ok()?;
        let bytes = word.to_be_bytes();
        let emit = count - 1;
        if out.len().saturating_add(emit) > max_out {
            return None;
        }
        out.extend_from_slice(&bytes[..emit]);
    }
    Some(out)
}

#[derive(Debug, Clone, Copy)]
struct PdfObjectEntry<'a> {
    body: &'a [u8],
    dict: Option<&'a [u8]>,
    stream: Option<&'a [u8]>,
}

struct PdfObjectTable<'a> {
    objects: BTreeMap<u32, PdfObjectEntry<'a>>,
    order: Vec<u32>,
}

impl<'a> PdfObjectTable<'a> {
    fn get(&self, obj_num: u32) -> Option<&PdfObjectEntry<'a>> {
        self.objects.get(&obj_num)
    }

    fn resolve_value(
        &self,
        mut val: &'a [u8],
        budget: &SecurityBudget,
    ) -> Result<&'a [u8], ImageError> {
        let mut hops = 0usize;
        let mut visited: Vec<u32> = Vec::new();
        while let Some(obj_num) = parse_pdf_indirect_ref(val) {
            hops += 1;
            budget.check_idref_hops(hops)?;
            if visited.contains(&obj_num) {
                if let Err(v) = budget.check_idref_hops(budget.max_idref_hops().saturating_add(1)) {
                    return Err(ImageError::Budget(v));
                }
            }
            visited.push(obj_num);
            let Some(entry) = self.objects.get(&obj_num) else {
                break;
            };
            val = entry.dict.unwrap_or(entry.body);
        }
        Ok(val)
    }

    fn resolve_stream_obj(
        &self,
        mut val: &'a [u8],
        budget: &SecurityBudget,
    ) -> Result<Option<(u32, PdfObjectEntry<'a>)>, ImageError> {
        let mut hops = 0usize;
        let mut visited: Vec<u32> = Vec::new();
        while let Some(obj_num) = parse_pdf_indirect_ref(val) {
            hops += 1;
            budget.check_idref_hops(hops)?;
            if visited.contains(&obj_num) {
                if let Err(v) = budget.check_idref_hops(budget.max_idref_hops().saturating_add(1)) {
                    return Err(ImageError::Budget(v));
                }
            }
            visited.push(obj_num);
            let Some(&entry) = self.objects.get(&obj_num) else {
                return Ok(None);
            };
            if entry.stream.is_some() {
                return Ok(Some((obj_num, entry)));
            }
            val = entry.body;
        }
        Ok(None)
    }

    fn resolve_u32(
        &self,
        val: &'a [u8],
        budget: &SecurityBudget,
    ) -> Result<Option<u32>, ImageError> {
        if let Some(n) = parse_pdf_u32_direct(val) {
            return Ok(Some(n));
        }
        let resolved = self.resolve_value(val, budget)?;
        Ok(parse_pdf_u32_direct(resolved))
    }
}

fn parse_obj_header_before(scan: &[u8], obj_kw_pos: usize) -> Option<u32> {
    let mut i = obj_kw_pos;
    if i == 0 || !is_pdf_whitespace(scan[i - 1]) {
        return None;
    }
    while i > 0 && is_pdf_whitespace(scan[i - 1]) {
        i -= 1;
    }
    let gen_end = i;
    while i > 0 && scan[i - 1].is_ascii_digit() {
        i -= 1;
    }
    if i == gen_end || i == 0 || !is_pdf_whitespace(scan[i - 1]) {
        return None;
    }
    while i > 0 && is_pdf_whitespace(scan[i - 1]) {
        i -= 1;
    }
    let num_end = i;
    while i > 0 && scan[i - 1].is_ascii_digit() {
        i -= 1;
    }
    if i == num_end {
        return None;
    }
    if i > 0 && !is_pdf_boundary(scan[i - 1]) {
        return None;
    }
    std::str::from_utf8(&scan[i..num_end])
        .ok()?
        .parse::<u32>()
        .ok()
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

fn parse_pdf_object_table<'a>(
    scan: &'a [u8],
    budget: &SecurityBudget,
) -> Result<PdfObjectTable<'a>, ImageError> {
    let mut objects: BTreeMap<u32, PdfObjectEntry<'a>> = BTreeMap::new();
    let mut order: Vec<u32> = Vec::new();
    let mut pos = 0usize;
    let mut obj_count = 0usize;

    while pos < scan.len() {
        let Some(rel_obj) = find_bytes(&scan[pos..], b" obj") else {
            break;
        };
        let obj_kw = pos + rel_obj + 1;
        let obj_start = obj_kw + 3;
        if obj_start < scan.len() && !is_pdf_boundary(scan[obj_start]) {
            pos = obj_start;
            continue;
        }
        let Some(obj_num) = parse_obj_header_before(scan, obj_kw) else {
            pos = obj_start;
            continue;
        };

        obj_count += 1;
        budget.check_pdf_objects(obj_count)?;

        let mut search_end_from = obj_start;
        let mut parsed_stream: Option<(&'a [u8], &'a [u8])> = None;

        if let Some(rel_dict_end) = find_bytes(&scan[obj_start..], b"stream") {
            let candidate_stream = obj_start + rel_dict_end;
            let pre_stream = &scan[obj_start..candidate_stream];
            if find_bytes(pre_stream, b"endobj").is_none()
                && (candidate_stream == obj_start || is_pdf_boundary(scan[candidate_stream - 1]))
            {
                let mut data_start = candidate_stream + 6;
                if data_start < scan.len() && scan[data_start] == b'\r' {
                    data_start += 1;
                }
                if data_start < scan.len() && scan[data_start] == b'\n' {
                    data_start += 1;
                }
                let length_hint = extract_pdf_int_entry(pre_stream, b"/Length").map(|v| v as usize);
                let hinted_end = length_hint.and_then(|len| {
                    let end = data_start.checked_add(len)?;
                    if end > scan.len() {
                        return None;
                    }
                    let mut es_pos = end;
                    while es_pos < scan.len() && (scan[es_pos] == b'\r' || scan[es_pos] == b'\n') {
                        es_pos += 1;
                    }
                    if scan.get(es_pos..es_pos + 9) == Some(b"endstream") {
                        Some((end, es_pos + 9))
                    } else {
                        None
                    }
                });
                if let Some((data_end, after_es)) = hinted_end {
                    parsed_stream = Some((pre_stream, &scan[data_start..data_end]));
                    search_end_from = after_es;
                } else if let Some(rel_es) = find_bytes(&scan[data_start..], b"endstream") {
                    let mut data_end = data_start + rel_es;
                    let after_es = data_end + 9;
                    while data_end > data_start
                        && (scan[data_end - 1] == b'\n' || scan[data_end - 1] == b'\r')
                    {
                        data_end -= 1;
                    }
                    parsed_stream = Some((pre_stream, &scan[data_start..data_end]));
                    search_end_from = after_es;
                }
            }
        }

        let Some(rel_end) = find_bytes(&scan[search_end_from..], b"endobj") else {
            break;
        };
        let obj_end = search_end_from + rel_end;
        let obj_slice = &scan[obj_start..obj_end];
        pos = obj_end + 6;

        let (dict, stream) = if let Some((d, s)) = parsed_stream {
            (Some(d), Some(s))
        } else if let Some((d, s)) = locate_stream_body(obj_slice) {
            (Some(d), Some(s))
        } else if find_outer_pdf_dict(obj_slice).is_some() {
            (Some(obj_slice), None)
        } else {
            (None, None)
        };

        if !objects.contains_key(&obj_num) {
            order.push(obj_num);
        }
        objects.insert(
            obj_num,
            PdfObjectEntry {
                body: obj_slice,
                dict,
                stream,
            },
        );
    }

    Ok(PdfObjectTable { objects, order })
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let p = (a as i32) + (b as i32) - (c as i32);
    let pa = (p - (a as i32)).abs();
    let pb = (p - (b as i32)).abs();
    let pc = (p - (c as i32)).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn unapply_pdf_predictor(
    raw: &[u8],
    predictor: u32,
    columns: usize,
    colors: usize,
    bpc: usize,
    budget: &SecurityBudget,
) -> Result<Vec<u8>, ImageError> {
    if predictor <= 1 || columns == 0 || colors == 0 || bpc == 0 {
        return Ok(raw.to_vec());
    }
    let row_bits = columns
        .checked_mul(colors)
        .and_then(|v| v.checked_mul(bpc))
        .ok_or(ImageError::CorruptHeader("PDF predictor row overflow"))?;
    let row_bytes = row_bits.div_ceil(8);
    if row_bytes == 0 {
        return Ok(raw.to_vec());
    }
    if predictor == 2 {
        let mut out = raw.to_vec();
        let rows = out.len() / row_bytes;
        if bpc == 8 {
            for r in 0..rows {
                let row = &mut out[r * row_bytes..(r + 1) * row_bytes];
                for i in colors..row_bytes {
                    row[i] = row[i].wrapping_add(row[i - colors]);
                }
            }
        } else if bpc == 16 {
            let step = colors * 2;
            for r in 0..rows {
                let row = &mut out[r * row_bytes..(r + 1) * row_bytes];
                let mut i = step;
                while i + 1 < row_bytes {
                    let prev = u16::from_be_bytes([row[i - step], row[i - step + 1]]);
                    let cur = u16::from_be_bytes([row[i], row[i + 1]]);
                    let sum = cur.wrapping_add(prev).to_be_bytes();
                    row[i] = sum[0];
                    row[i + 1] = sum[1];
                    i += 2;
                }
            }
        }
        return Ok(out);
    }
    if (10..=15).contains(&predictor) {
        let stride = row_bytes.checked_add(1).ok_or(ImageError::CorruptHeader(
            "PDF PNG predictor stride overflow",
        ))?;
        let rows = raw.len() / stride;
        let out_len = rows
            .checked_mul(row_bytes)
            .ok_or(ImageError::CorruptHeader(
                "PDF PNG predictor output overflow",
            ))?;
        budget.check_entry_bytes(out_len)?;
        let bpp = colors.saturating_mul(bpc).div_ceil(8).max(1);
        let mut out = vec![0u8; out_len];
        let mut prev_row = vec![0u8; row_bytes];
        for r in 0..rows {
            let src = &raw[r * stride..(r + 1) * stride];
            let ftype = src[0];
            let cur_src = &src[1..];
            let dst = &mut out[r * row_bytes..(r + 1) * row_bytes];
            for i in 0..row_bytes {
                let left = if i >= bpp { dst[i - bpp] } else { 0 };
                let up = prev_row[i];
                let up_left = if i >= bpp { prev_row[i - bpp] } else { 0 };
                let x = cur_src[i];
                dst[i] = match ftype {
                    0 => x,
                    1 => x.wrapping_add(left),
                    2 => x.wrapping_add(up),
                    3 => x.wrapping_add((((left as u16) + (up as u16)) / 2) as u8),
                    4 => x.wrapping_add(paeth_predictor(left, up, up_left)),
                    _ => x,
                };
            }
            prev_row.copy_from_slice(dst);
        }
        return Ok(out);
    }
    Ok(raw.to_vec())
}

fn collect_pdf_filter_names<'a>(
    dict: &'a [u8],
    table: &PdfObjectTable<'a>,
    budget: &SecurityBudget,
) -> Result<Vec<&'a [u8]>, ImageError> {
    let Some(raw_f) = extract_pdf_dict_value(dict, b"/Filter") else {
        return Ok(Vec::new());
    };
    let resolved = table.resolve_value(raw_f, budget)?;
    if let Some(items) = parse_pdf_array_items(resolved) {
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            let r = table.resolve_value(it, budget)?;
            out.push(r);
        }
        Ok(out)
    } else {
        Ok(vec![resolved])
    }
}

fn decode_pdf_stream_bytes(
    dict: &[u8],
    stream_data: &[u8],
    table: &PdfObjectTable<'_>,
    budget: &SecurityBudget,
    max_out: usize,
) -> Result<Option<Vec<u8>>, ImageError> {
    let capped_max = max_out.min(budget.max_entry_bytes());
    let filters = collect_pdf_filter_names(dict, table, budget)?;
    if filters.is_empty() {
        budget.check_entry_bytes(stream_data.len())?;
        return Ok(Some(stream_data.to_vec()));
    }
    let mut cur = stream_data.to_vec();
    for flt in &filters {
        match *flt {
            b"/FlateDecode" | b"/Fl" => {
                let hint = cur.len().saturating_mul(4).min(capped_max);
                let Ok(decompressed) = zlib_decompress(&cur, hint, capped_max) else {
                    return Ok(None);
                };
                budget.check_entry_bytes(decompressed.len())?;
                cur = decompressed;
                if let Some(raw_dp) = extract_pdf_dict_value(dict, b"/DecodeParms") {
                    let dp = table.resolve_value(raw_dp, budget)?;
                    let dp_dict = if let Some(items) = parse_pdf_array_items(dp) {
                        items.first().copied().unwrap_or(dp)
                    } else {
                        dp
                    };
                    let pred = extract_pdf_int_entry(dp_dict, b"/Predictor").unwrap_or(1);
                    if pred > 1 {
                        let cols = extract_pdf_int_entry(dp_dict, b"/Columns")
                            .or_else(|| extract_pdf_int_entry(dict, b"/Width"))
                            .unwrap_or(1) as usize;
                        let colors =
                            extract_pdf_int_entry(dp_dict, b"/Colors").unwrap_or(1) as usize;
                        let bpc = extract_pdf_int_entry(dp_dict, b"/BitsPerComponent")
                            .or_else(|| extract_pdf_int_entry(dict, b"/BitsPerComponent"))
                            .unwrap_or(8) as usize;
                        cur = unapply_pdf_predictor(&cur, pred, cols, colors, bpc, budget)?;
                    }
                }
            }
            b"/ASCIIHexDecode" | b"/AHx" => {
                let Some(decoded) = decode_ascii_hex(&cur, capped_max) else {
                    return Ok(None);
                };
                budget.check_entry_bytes(decoded.len())?;
                cur = decoded;
            }
            b"/ASCII85Decode" | b"/A85" => {
                let Some(decoded) = decode_ascii85(&cur, capped_max) else {
                    return Ok(None);
                };
                budget.check_entry_bytes(decoded.len())?;
                cur = decoded;
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(cur))
}

#[derive(Debug, Clone)]
enum PdfColorSpace {
    DeviceGray,
    DeviceRgb,
    DeviceCmyk,
    IccBased {
        channels: usize,
        profile_bytes: Vec<u8>,
    },
    Indexed {
        base: Box<PdfColorSpace>,
        hival: u16,
        lookup: Vec<u8>,
    },
}

impl PdfColorSpace {
    fn channels(&self) -> usize {
        match self {
            PdfColorSpace::DeviceGray | PdfColorSpace::Indexed { .. } => 1,
            PdfColorSpace::DeviceRgb => 3,
            PdfColorSpace::DeviceCmyk => 4,
            PdfColorSpace::IccBased { channels, .. } => *channels,
        }
    }

    fn icc_rgb_profile(&self) -> Option<&[u8]> {
        match self {
            PdfColorSpace::IccBased {
                channels: 3,
                profile_bytes,
            } if !profile_bytes.is_empty() => Some(profile_bytes.as_slice()),
            PdfColorSpace::Indexed { base, .. } => base.icc_rgb_profile(),
            _ => None,
        }
    }
}

fn parse_pdf_color_space_value(
    raw_cs: &[u8],
    table: &PdfObjectTable<'_>,
    budget: &SecurityBudget,
    depth: usize,
) -> Result<Option<PdfColorSpace>, ImageError> {
    if depth > 2 {
        return Ok(None);
    }
    let resolved = table.resolve_value(raw_cs, budget)?;
    let trimmed = resolved.trim_ascii();
    match trimmed {
        b"/DeviceGray" | b"/G" => return Ok(Some(PdfColorSpace::DeviceGray)),
        b"/DeviceRGB" | b"/RGB" => return Ok(Some(PdfColorSpace::DeviceRgb)),
        b"/DeviceCMYK" | b"/CMYK" => return Ok(Some(PdfColorSpace::DeviceCmyk)),
        _ => {}
    }
    let Some(items) = parse_pdf_array_items(trimmed) else {
        return Ok(None);
    };
    let Some(&head) = items.first() else {
        return Ok(None);
    };
    match head.trim_ascii() {
        b"/DeviceGray" | b"/G" | b"/CalGray" => Ok(Some(PdfColorSpace::DeviceGray)),
        b"/DeviceRGB" | b"/RGB" | b"/CalRGB" => Ok(Some(PdfColorSpace::DeviceRgb)),
        b"/DeviceCMYK" | b"/CMYK" => Ok(Some(PdfColorSpace::DeviceCmyk)),
        b"/ICCBased" => {
            let Some(&stream_ref) = items.get(1) else {
                return Ok(None);
            };
            let Some((_, entry)) = table.resolve_stream_obj(stream_ref, budget)? else {
                return Ok(None);
            };
            let icc_dict = entry.dict.unwrap_or(entry.body);
            let n = extract_pdf_int_entry(icc_dict, b"/N").unwrap_or(3) as usize;
            if !matches!(n, 1 | 3 | 4) {
                return Ok(None);
            }
            let profile_bytes = if let Some(sdata) = entry.stream {
                let max_icc = MAX_ICC_PROFILE_BYTES.min(budget.max_entry_bytes());
                decode_pdf_stream_bytes(icc_dict, sdata, table, budget, max_icc)?
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            Ok(Some(PdfColorSpace::IccBased {
                channels: n,
                profile_bytes,
            }))
        }
        b"/Indexed" | b"/I" => {
            if items.len() < 4 || depth >= 1 {
                return Ok(None);
            }
            let Some(base) = parse_pdf_color_space_value(items[1], table, budget, depth + 1)?
            else {
                return Ok(None);
            };
            let Some(hival_u32) = table.resolve_u32(items[2], budget)? else {
                return Ok(None);
            };
            if hival_u32 > 255 {
                return Ok(None);
            }
            let hival = hival_u32 as u16;
            let expected_lut = ((hival as usize) + 1) * base.channels();
            let lookup = if let Some((_, entry)) = table.resolve_stream_obj(items[3], budget)? {
                let ldict = entry.dict.unwrap_or(entry.body);
                let Some(sdata) = entry.stream else {
                    return Ok(None);
                };
                let max_lut = expected_lut.saturating_add(4096).max(65_536);
                let Some(bytes) = decode_pdf_stream_bytes(ldict, sdata, table, budget, max_lut)?
                else {
                    return Ok(None);
                };
                bytes
            } else {
                let r_lut = table.resolve_value(items[3], budget)?;
                let Some(bytes) = parse_pdf_string_bytes(r_lut) else {
                    return Ok(None);
                };
                bytes
            };
            if lookup.len() < expected_lut {
                return Ok(None);
            }
            Ok(Some(PdfColorSpace::Indexed {
                base: Box::new(base),
                hival,
                lookup,
            }))
        }
        _ => Ok(None),
    }
}

fn unpack_pdf_row_samples(
    row: &[u8],
    width: usize,
    channels: usize,
    bpc: u32,
    out: &mut Vec<u16>,
) -> bool {
    out.clear();
    let total = match width.checked_mul(channels) {
        Some(v) => v,
        None => return false,
    };
    out.reserve(total);
    match bpc {
        1 => {
            if row.len() < total.div_ceil(8) {
                return false;
            }
            for s in 0..total {
                let byte = row[s >> 3];
                let shift = 7 - (s & 7);
                out.push(((byte >> shift) & 1) as u16);
            }
            true
        }
        2 => {
            if row.len() < (total * 2).div_ceil(8) {
                return false;
            }
            for s in 0..total {
                let byte = row[s >> 2];
                let shift = 6 - 2 * (s & 3);
                out.push(((byte >> shift) & 3) as u16);
            }
            true
        }
        4 => {
            if row.len() < (total * 4).div_ceil(8) {
                return false;
            }
            for s in 0..total {
                let byte = row[s >> 1];
                let shift = if (s & 1) == 0 { 4 } else { 0 };
                out.push(((byte >> shift) & 0x0F) as u16);
            }
            true
        }
        8 => {
            if row.len() < total {
                return false;
            }
            for &b in &row[..total] {
                out.push(b as u16);
            }
            true
        }
        16 => {
            let needed = match total.checked_mul(2) {
                Some(v) => v,
                None => return false,
            };
            if row.len() < needed {
                return false;
            }
            for s in 0..total {
                let off = s * 2;
                out.push(u16::from_be_bytes([row[off], row[off + 1]]));
            }
            true
        }
        _ => false,
    }
}

#[inline]
fn cmyk_norm_to_rgb_u8(c: f32, m: f32, y: f32, k: f32) -> [u8; 3] {
    let c = c.clamp(0.0, 1.0);
    let m = m.clamp(0.0, 1.0);
    let y = y.clamp(0.0, 1.0);
    let k = k.clamp(0.0, 1.0);
    [
        ((1.0 - c) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((1.0 - m) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((1.0 - y) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn decode_pdf_gray_mask_plane(
    dict: &[u8],
    stream_data: &[u8],
    table: &PdfObjectTable<'_>,
    budget: &SecurityBudget,
    is_stencil_mask: bool,
) -> Result<Option<(u32, u32, Vec<u8>)>, ImageError> {
    let filters = collect_pdf_filter_names(dict, table, budget)?;
    let is_dct = filters.iter().any(|f| *f == b"/DCTDecode" || *f == b"/DCT");
    let decode_arr = extract_pdf_dict_value(dict, b"/Decode")
        .map(|v| table.resolve_value(v, budget))
        .transpose()?
        .and_then(parse_pdf_f32_array);

    if is_dct && filters.len() == 1 {
        let img = decode_jpeg(stream_data, budget)?;
        let pixel_count = (img.width as usize) * (img.height as usize);
        let mut plane = Vec::with_capacity(pixel_count);
        let (d0, d1) = decode_arr
            .as_ref()
            .filter(|a| a.len() >= 2)
            .map(|a| (a[0], a[1]))
            .unwrap_or((0.0, 1.0));
        for px in img.rgba.as_chunks::<4>().0 {
            let t = (px[0] as f32) / 255.0;
            let mapped = (d0 + t * (d1 - d0)).clamp(0.0, 1.0);
            let val = if is_stencil_mask {
                if mapped >= 0.5 {
                    0u8
                } else {
                    255u8
                }
            } else {
                (mapped * 255.0).round().clamp(0.0, 255.0) as u8
            };
            plane.push(val);
        }
        return Ok(Some((img.width, img.height, plane)));
    }

    let Some(width) = extract_pdf_dict_value(dict, b"/Width")
        .map(|v| table.resolve_u32(v, budget))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let Some(height) = extract_pdf_dict_value(dict, b"/Height")
        .map(|v| table.resolve_u32(v, budget))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    budget.check_image_dimensions(width, height)?;
    let default_bpc = if is_stencil_mask { 1 } else { 8 };
    let bpc = extract_pdf_dict_value(dict, b"/BitsPerComponent")
        .map(|v| table.resolve_u32(v, budget))
        .transpose()?
        .flatten()
        .unwrap_or(default_bpc);
    if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
        return Ok(None);
    }
    let row_bits = (width as usize)
        .checked_mul(bpc as usize)
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    let row_bytes = row_bits.div_ceil(8);
    let expected_raw = row_bytes
        .checked_mul(height as usize)
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    budget.check_entry_bytes(expected_raw)?;
    let Some(raw) = decode_pdf_stream_bytes(
        dict,
        stream_data,
        table,
        budget,
        expected_raw.saturating_add(4096),
    )?
    else {
        return Ok(None);
    };
    if raw.len() < expected_raw {
        return Ok(None);
    }
    let (d0, d1) = decode_arr
        .as_ref()
        .filter(|a| a.len() >= 2)
        .map(|a| (a[0], a[1]))
        .unwrap_or((0.0, 1.0));
    let max_sample = ((1u32 << bpc) - 1) as f32;
    let mut plane = Vec::with_capacity((width as usize) * (height as usize));
    let mut row_samples = Vec::with_capacity(width as usize);
    for y in 0..(height as usize) {
        let row = &raw[y * row_bytes..(y + 1) * row_bytes];
        if !unpack_pdf_row_samples(row, width as usize, 1, bpc, &mut row_samples) {
            return Ok(None);
        }
        for &s in &row_samples {
            let t = (s as f32) / max_sample;
            let mapped = (d0 + t * (d1 - d0)).clamp(0.0, 1.0);
            let alpha = if is_stencil_mask {
                if mapped >= 0.5 {
                    0u8
                } else {
                    255u8
                }
            } else {
                (mapped * 255.0).round().clamp(0.0, 255.0) as u8
            };
            plane.push(alpha);
        }
    }
    Ok(Some((width, height, plane)))
}

fn sample_mask_plane_bilinear(
    plane: &[u8],
    src_dims: (u32, u32),
    dst_pt: (u32, u32),
    dst_dims: (u32, u32),
    nearest: bool,
) -> u8 {
    let (mw, mh) = src_dims;
    let (x, y) = dst_pt;
    let (dst_w, dst_h) = dst_dims;
    if mw == dst_w && mh == dst_h {
        return plane[(y as usize) * (mw as usize) + (x as usize)];
    }
    if nearest {
        let mx = (((x as u64) * (mw as u64)) / (dst_w.max(1) as u64)).min((mw - 1) as u64) as usize;
        let my = (((y as u64) * (mh as u64)) / (dst_h.max(1) as u64)).min((mh - 1) as u64) as usize;
        return plane[my * (mw as usize) + mx];
    }
    let fx = (((x as f32) + 0.5) * (mw as f32) / (dst_w.max(1) as f32) - 0.5)
        .clamp(0.0, (mw - 1) as f32);
    let fy = (((y as f32) + 0.5) * (mh as f32) / (dst_h.max(1) as f32) - 0.5)
        .clamp(0.0, (mh - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min((mw - 1) as usize);
    let y1 = (y0 + 1).min((mh - 1) as usize);
    let tx = fx - (x0 as f32);
    let ty = fy - (y0 as f32);
    let mwu = mw as usize;
    let p00 = plane[y0 * mwu + x0] as f32;
    let p10 = plane[y0 * mwu + x1] as f32;
    let p01 = plane[y1 * mwu + x0] as f32;
    let p11 = plane[y1 * mwu + x1] as f32;
    let top = p00 + (p10 - p00) * tx;
    let bot = p01 + (p11 - p01) * tx;
    (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8
}

fn apply_pdf_image_masks(
    dict: &[u8],
    img: &mut RasterImage,
    table: &PdfObjectTable<'_>,
    budget: &SecurityBudget,
    raw_samples_opt: Option<(&[u16], usize)>,
) -> Result<(), ImageError> {
    let w = img.width;
    let h = img.height;

    if let Some(mask_val) = extract_pdf_dict_value(dict, b"/Mask") {
        let resolved_mask = table.resolve_value(mask_val, budget)?;
        if let Some(ranges) = parse_pdf_i32_array(resolved_mask) {
            if let Some((raw_samples, channels)) = raw_samples_opt {
                if ranges.len() >= channels * 2 {
                    let pixel_count = (w as usize) * (h as usize);
                    for i in 0..pixel_count {
                        let base = i * channels;
                        let mut matched = true;
                        for c in 0..channels {
                            let s = raw_samples[base + c] as i32;
                            if s < ranges[c * 2] || s > ranges[c * 2 + 1] {
                                matched = false;
                                break;
                            }
                        }
                        if matched {
                            img.rgba[i * 4 + 3] = 0;
                        }
                    }
                }
            } else if ranges.len() >= 6 {
                for px in img.rgba.as_chunks_mut::<4>().0 {
                    let r = px[0] as i32;
                    let g = px[1] as i32;
                    let b = px[2] as i32;
                    if r >= ranges[0]
                        && r <= ranges[1]
                        && g >= ranges[2]
                        && g <= ranges[3]
                        && b >= ranges[4]
                        && b <= ranges[5]
                    {
                        px[3] = 0;
                    }
                }
            }
        } else if let Some((_, mask_entry)) = table.resolve_stream_obj(mask_val, budget)? {
            let mdict = mask_entry.dict.unwrap_or(mask_entry.body);
            if let Some(mstream) = mask_entry.stream {
                if let Some((mw, mh, mplane)) =
                    decode_pdf_gray_mask_plane(mdict, mstream, table, budget, true)?
                {
                    for y in 0..h {
                        for x in 0..w {
                            let a =
                                sample_mask_plane_bilinear(&mplane, (mw, mh), (x, y), (w, h), true);
                            let idx = ((y as usize) * (w as usize) + (x as usize)) * 4 + 3;
                            img.rgba[idx] =
                                (((img.rgba[idx] as u16) * (a as u16) + 127) / 255) as u8;
                        }
                    }
                }
            }
        }
    }

    if let Some(smask_val) = extract_pdf_dict_value(dict, b"/SMask") {
        if smask_val.trim_ascii() != b"/None" {
            if let Some((_, sm_entry)) = table.resolve_stream_obj(smask_val, budget)? {
                let sdict = sm_entry.dict.unwrap_or(sm_entry.body);
                if let Some(sstream) = sm_entry.stream {
                    if let Some((sw, sh, splane)) =
                        decode_pdf_gray_mask_plane(sdict, sstream, table, budget, false)?
                    {
                        let matte = extract_pdf_dict_value(sdict, b"/Matte")
                            .map(|v| table.resolve_value(v, budget))
                            .transpose()?
                            .and_then(parse_pdf_f32_array);
                        for y in 0..h {
                            for x in 0..w {
                                let a = sample_mask_plane_bilinear(
                                    &splane,
                                    (sw, sh),
                                    (x, y),
                                    (w, h),
                                    false,
                                );
                                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                                if let Some(ref m) = matte {
                                    if a > 0 && a < 255 {
                                        let af = (a as f32) / 255.0;
                                        let m_rgb = if m.len() >= 3 {
                                            [m[0], m[1], m[2]]
                                        } else if !m.is_empty() {
                                            [m[0], m[0], m[0]]
                                        } else {
                                            [0.0, 0.0, 0.0]
                                        };
                                        for (c, &mc) in m_rgb.iter().enumerate() {
                                            let pre = (img.rgba[idx + c] as f32) / 255.0;
                                            let unm = mc + (pre - mc) / af;
                                            img.rgba[idx + c] =
                                                (unm * 255.0).round().clamp(0.0, 255.0) as u8;
                                        }
                                    }
                                }
                                img.rgba[idx + 3] =
                                    (((img.rgba[idx + 3] as u16) * (a as u16) + 127) / 255) as u8;
                            }
                        }
                    }
                }
            }
        }
    }

    img.has_alpha = img.rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    if img.has_alpha && img.original_color_model == ColorModel::Rgb {
        img.original_color_model = ColorModel::Rgba;
    }
    Ok(())
}

fn try_decode_pdf_image_xobject(
    dict: &[u8],
    stream_data: &[u8],
    table: &PdfObjectTable<'_>,
    budget: &SecurityBudget,
    apply_masks: bool,
) -> Result<Option<RasterImage>, ImageError> {
    let subtype = extract_pdf_dict_value(dict, b"/Subtype").map(|v| v.trim_ascii());
    if subtype != Some(b"/Image") {
        return Ok(None);
    }

    let is_image_mask = extract_pdf_dict_value(dict, b"/ImageMask")
        .map(|v| v.trim_ascii() == b"true")
        .unwrap_or(false);

    if is_image_mask {
        let Some((w, h, plane)) =
            decode_pdf_gray_mask_plane(dict, stream_data, table, budget, true)?
        else {
            return Ok(None);
        };
        let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for &a in &plane {
            rgba.extend_from_slice(&[0, 0, 0, a]);
        }
        let mut img = RasterImage::new_rgba(w, h, rgba)?;
        img.original_bit_depth = 1;
        img.original_color_model = ColorModel::GrayAlpha;
        return Ok(Some(img));
    }

    let color_space = if let Some(cs_val) = extract_pdf_dict_value(dict, b"/ColorSpace") {
        parse_pdf_color_space_value(cs_val, table, budget, 0)?.unwrap_or(PdfColorSpace::DeviceRgb)
    } else {
        PdfColorSpace::DeviceRgb
    };

    let filters = collect_pdf_filter_names(dict, table, budget)?;
    let is_dct = filters.iter().any(|f| *f == b"/DCTDecode" || *f == b"/DCT");
    if is_dct && filters.len() == 1 {
        let mut img = match decode_jpeg(stream_data, budget) {
            Ok(i) => i,
            Err(ImageError::Budget(b)) => return Err(ImageError::Budget(b)),
            Err(_) => return Ok(None),
        };
        if let Some(icc_prof) = color_space.icc_rgb_profile() {
            if img.icc_profile.is_none() {
                apply_icc_profile_to_rgba(&mut img.rgba, icc_prof, budget)?;
                img.icc_profile = Some(icc_prof.to_vec());
            }
        }
        if apply_masks {
            apply_pdf_image_masks(dict, &mut img, table, budget, None)?;
        }
        return Ok(Some(img));
    }

    let Some(width) = extract_pdf_dict_value(dict, b"/Width")
        .map(|v| table.resolve_u32(v, budget))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let Some(height) = extract_pdf_dict_value(dict, b"/Height")
        .map(|v| table.resolve_u32(v, budget))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    budget.check_image_dimensions(width, height)?;

    let bpc = extract_pdf_dict_value(dict, b"/BitsPerComponent")
        .map(|v| table.resolve_u32(v, budget))
        .transpose()?
        .flatten()
        .unwrap_or(8);
    if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
        return Ok(None);
    }

    let channels = color_space.channels();
    let row_bits = (width as usize)
        .checked_mul(channels)
        .and_then(|v| v.checked_mul(bpc as usize))
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    let row_bytes = row_bits.div_ceil(8);
    let expected_raw = row_bytes
        .checked_mul(height as usize)
        .ok_or(ImageError::InvalidDimensions { width, height })?;
    budget.check_entry_bytes(expected_raw)?;

    let Some(raw) = decode_pdf_stream_bytes(
        dict,
        stream_data,
        table,
        budget,
        expected_raw.saturating_add(4096),
    )?
    else {
        return Ok(None);
    };
    if raw.len() < expected_raw {
        return Ok(None);
    }

    let decode_arr = extract_pdf_dict_value(dict, b"/Decode")
        .and_then(|v| table.resolve_value(v, budget).ok())
        .and_then(parse_pdf_f32_array)
        .filter(|a| a.len() >= channels * 2);

    let pixel_count = (width as usize) * (height as usize);
    let max_sample = ((1u32 << bpc) - 1) as f32;
    let need_raw_samples = apply_masks && extract_pdf_dict_value(dict, b"/Mask").is_some();
    let mut all_raw_samples = if need_raw_samples {
        Vec::with_capacity(pixel_count * channels)
    } else {
        Vec::new()
    };

    let mut rgba = vec![255u8; pixel_count * 4];
    let mut row_samples = Vec::with_capacity((width as usize) * channels);

    for y in 0..(height as usize) {
        let row = &raw[y * row_bytes..(y + 1) * row_bytes];
        if !unpack_pdf_row_samples(row, width as usize, channels, bpc, &mut row_samples) {
            return Ok(None);
        }
        if need_raw_samples {
            all_raw_samples.extend_from_slice(&row_samples);
        }
        for x in 0..(width as usize) {
            let px_i = y * (width as usize) + x;
            let base = x * channels;
            let map_ch = |c: usize, default_max: f32| -> f32 {
                let t = (row_samples[base + c] as f32) / max_sample;
                if let Some(ref d) = decode_arr {
                    d[c * 2] + t * (d[c * 2 + 1] - d[c * 2])
                } else {
                    t * default_max
                }
            };
            let rgb = match &color_space {
                PdfColorSpace::DeviceGray | PdfColorSpace::IccBased { channels: 1, .. } => {
                    let g = (map_ch(0, 1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
                    [g, g, g]
                }
                PdfColorSpace::DeviceRgb | PdfColorSpace::IccBased { channels: 3, .. } => [
                    (map_ch(0, 1.0).clamp(0.0, 1.0) * 255.0).round() as u8,
                    (map_ch(1, 1.0).clamp(0.0, 1.0) * 255.0).round() as u8,
                    (map_ch(2, 1.0).clamp(0.0, 1.0) * 255.0).round() as u8,
                ],
                PdfColorSpace::DeviceCmyk | PdfColorSpace::IccBased { channels: 4, .. } => {
                    cmyk_norm_to_rgb_u8(
                        map_ch(0, 1.0),
                        map_ch(1, 1.0),
                        map_ch(2, 1.0),
                        map_ch(3, 1.0),
                    )
                }
                PdfColorSpace::Indexed {
                    base,
                    hival,
                    lookup,
                } => {
                    let idx_f = map_ch(0, max_sample);
                    let entry_idx = idx_f.round().clamp(0.0, *hival as f32) as usize;
                    let bch = base.channels();
                    let off = entry_idx * bch;
                    match base.as_ref() {
                        PdfColorSpace::DeviceGray | PdfColorSpace::IccBased { channels: 1, .. } => {
                            let g = lookup.get(off).copied().unwrap_or(0);
                            [g, g, g]
                        }
                        PdfColorSpace::DeviceRgb | PdfColorSpace::IccBased { channels: 3, .. } => [
                            lookup.get(off).copied().unwrap_or(0),
                            lookup.get(off + 1).copied().unwrap_or(0),
                            lookup.get(off + 2).copied().unwrap_or(0),
                        ],
                        PdfColorSpace::DeviceCmyk | PdfColorSpace::IccBased { channels: 4, .. } => {
                            cmyk_norm_to_rgb_u8(
                                (lookup.get(off).copied().unwrap_or(0) as f32) / 255.0,
                                (lookup.get(off + 1).copied().unwrap_or(0) as f32) / 255.0,
                                (lookup.get(off + 2).copied().unwrap_or(0) as f32) / 255.0,
                                (lookup.get(off + 3).copied().unwrap_or(0) as f32) / 255.0,
                            )
                        }
                        _ => [0, 0, 0],
                    }
                }
                PdfColorSpace::IccBased { .. } => [0, 0, 0],
            };
            rgba[px_i * 4] = rgb[0];
            rgba[px_i * 4 + 1] = rgb[1];
            rgba[px_i * 4 + 2] = rgb[2];
        }
    }

    let mut icc_out: Option<Vec<u8>> = None;
    if let Some(icc_prof) = color_space.icc_rgb_profile() {
        apply_icc_profile_to_rgba(&mut rgba, icc_prof, budget)?;
        icc_out = Some(icc_prof.to_vec());
    }

    let mut img = RasterImage::new_rgba(width, height, rgba)?;
    img.original_bit_depth = bpc as u8;
    img.original_color_model = match &color_space {
        PdfColorSpace::DeviceGray | PdfColorSpace::IccBased { channels: 1, .. } => {
            ColorModel::Grayscale
        }
        PdfColorSpace::DeviceRgb | PdfColorSpace::IccBased { channels: 3, .. } => ColorModel::Rgb,
        PdfColorSpace::DeviceCmyk | PdfColorSpace::IccBased { channels: 4, .. } => ColorModel::Cmyk,
        PdfColorSpace::Indexed { .. } => ColorModel::IndexedPalette,
        PdfColorSpace::IccBased { .. } => ColorModel::Rgb,
    };
    img.icc_profile = icc_out;

    if apply_masks {
        let raw_opt = if need_raw_samples {
            Some((all_raw_samples.as_slice(), channels))
        } else {
            None
        };
        apply_pdf_image_masks(dict, &mut img, table, budget, raw_opt)?;
    }

    Ok(Some(img))
}

#[derive(Debug, Clone, Copy)]
struct PdfAffine {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl PdfAffine {
    fn from_media_box(media_box: [f32; 4], out_w: u32, out_h: u32) -> Self {
        let box_w = (media_box[2] - media_box[0]).abs().max(1.0);
        let box_h = (media_box[3] - media_box[1]).abs().max(1.0);
        let sx = (out_w as f32) / box_w;
        let sy = (out_h as f32) / box_h;
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: -sy,
            e: -media_box[0] * sx,
            f: media_box[3] * sy,
        }
    }

    fn concat(self, outer: Self) -> Self {
        Self {
            a: outer.a * self.a + outer.c * self.b,
            b: outer.b * self.a + outer.d * self.b,
            c: outer.a * self.c + outer.c * self.d,
            d: outer.b * self.c + outer.d * self.d,
            e: outer.a * self.e + outer.c * self.f + outer.e,
            f: outer.b * self.e + outer.d * self.f + outer.f,
        }
    }

    #[inline]
    fn transform_pt(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    #[inline]
    fn approx_scale(self) -> f32 {
        let sx = (self.a * self.a + self.b * self.b).sqrt();
        let sy = (self.c * self.c + self.d * self.d).sqrt();
        0.5 * (sx + sy)
    }

    fn inverse(self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if !det.is_finite() || det.abs() < 1e-8 {
            return None;
        }
        let inv = 1.0 / det;
        Some(Self {
            a: self.d * inv,
            b: -self.b * inv,
            c: -self.c * inv,
            d: self.a * inv,
            e: (self.c * self.f - self.d * self.e) * inv,
            f: (self.b * self.e - self.a * self.f) * inv,
        })
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct PdfExtGState {
    fill_alpha: Option<f32>,
    stroke_alpha: Option<f32>,
    line_width: Option<f32>,
}

#[derive(Debug, Clone, Default)]
struct PdfResources {
    ext_gstates: BTreeMap<String, PdfExtGState>,
    xobjects: BTreeMap<String, u32>,
}

impl PdfResources {
    fn merge_from(&mut self, other: &Self) {
        for (k, v) in &other.ext_gstates {
            self.ext_gstates.entry(k.clone()).or_insert(*v);
        }
        for (k, v) in &other.xobjects {
            self.xobjects.entry(k.clone()).or_insert(*v);
        }
    }
}

fn push_unique_diag(list: &mut Vec<&'static str>, item: &'static str) {
    if !list.contains(&item) {
        list.push(item);
    }
}

fn parse_pdf_ext_gstate_dict(dict: &[u8]) -> PdfExtGState {
    let fill_alpha = extract_pdf_dict_value(dict, b"/ca")
        .and_then(parse_pdf_f32_direct)
        .map(|v| v.clamp(0.0, 1.0));
    let stroke_alpha = extract_pdf_dict_value(dict, b"/CA")
        .and_then(parse_pdf_f32_direct)
        .map(|v| v.clamp(0.0, 1.0));
    let line_width = extract_pdf_dict_value(dict, b"/LW")
        .and_then(parse_pdf_f32_direct)
        .filter(|&v| v > 0.0);
    PdfExtGState {
        fill_alpha,
        stroke_alpha,
        line_width,
    }
}

fn parse_pdf_resources(
    res_val: &[u8],
    table: &PdfObjectTable<'_>,
    budget: &SecurityBudget,
    unsupported: &mut Vec<&'static str>,
) -> Result<PdfResources, ImageError> {
    let mut out = PdfResources::default();
    let res_dict = table.resolve_value(res_val, budget)?;

    if let Some(gs_val) = extract_pdf_dict_value(res_dict, b"/ExtGState") {
        let gs_dict = table.resolve_value(gs_val, budget)?;
        for (k, v) in parse_pdf_dict_entries(gs_dict) {
            if let Ok(name) = std::str::from_utf8(k.strip_prefix(b"/").unwrap_or(k)) {
                let resolved_gs = table.resolve_value(v, budget)?;
                out.ext_gstates
                    .insert(name.to_string(), parse_pdf_ext_gstate_dict(resolved_gs));
            }
        }
    }

    if let Some(xobj_val) = extract_pdf_dict_value(res_dict, b"/XObject") {
        let xobj_dict = table.resolve_value(xobj_val, budget)?;
        for (k, v) in parse_pdf_dict_entries(xobj_dict) {
            if let Ok(name) = std::str::from_utf8(k.strip_prefix(b"/").unwrap_or(k)) {
                if let Some(obj_num) = parse_pdf_indirect_ref(v) {
                    out.xobjects.insert(name.to_string(), obj_num);
                }
            }
        }
    }

    if extract_pdf_dict_value(res_dict, b"/Shading").is_some()
        || extract_pdf_dict_value(res_dict, b"/Pattern").is_some()
    {
        push_unique_diag(unsupported, "Shading patterns");
    }

    if let Some(font_val) = extract_pdf_dict_value(res_dict, b"/Font") {
        let font_dict = table.resolve_value(font_val, budget)?;
        for (_, v) in parse_pdf_dict_entries(font_dict) {
            let fdict = table.resolve_value(v, budget)?;
            if extract_pdf_dict_value(fdict, b"/Subtype").map(|s| s.trim_ascii()) == Some(b"/Type3")
            {
                push_unique_diag(unsupported, "Type3 fonts");
            }
            if extract_pdf_dict_value(fdict, b"/FontDescriptor").is_some() {
                if let Some(fd_val) = extract_pdf_dict_value(fdict, b"/FontDescriptor") {
                    let fd = table.resolve_value(fd_val, budget)?;
                    if extract_pdf_dict_value(fd, b"/FontFile").is_some()
                        || extract_pdf_dict_value(fd, b"/FontFile2").is_some()
                        || extract_pdf_dict_value(fd, b"/FontFile3").is_some()
                    {
                        push_unique_diag(unsupported, "embedded fonts");
                    }
                }
            }
        }
    }

    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PdfFillRule {
    NonZero,
    EvenOdd,
}

#[derive(Debug, Clone)]
struct PdfSubpath {
    points: Vec<(f32, f32)>,
    closed: bool,
}

#[derive(Debug, Clone)]
struct PdfGraphicsState {
    ctm: PdfAffine,
    fill_rgb: [u8; 3],
    stroke_rgb: [u8; 3],
    fill_alpha: f32,
    stroke_alpha: f32,
    line_width: f32,
    clip_mask: Option<Vec<u8>>,
}

struct PdfVectorCanvas {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    drawn: usize,
    op_count: usize,
    segment_count: usize,
    max_ops: usize,
    max_form_depth: usize,
    max_gstate_depth: usize,
    unsupported_constructs: Vec<&'static str>,
}

impl PdfVectorCanvas {
    fn new(width: u32, height: u32, budget: &SecurityBudget) -> Result<Self, ImageError> {
        budget.check_image_dimensions(width, height)?;
        budget.check_raster_framebuffer(width, height)?;
        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or(ImageError::InvalidDimensions { width, height })?;
        let byte_len = pixel_count
            .checked_mul(4)
            .ok_or(ImageError::InvalidDimensions { width, height })?;
        budget.check_entry_bytes(byte_len)?;
        let max_ops = budget.max_raster_path_segments().min(65_536);
        let max_form_depth = budget
            .max_drawable_group_depth()
            .min(budget.max_idref_hops())
            .min(16);
        let max_gstate_depth = budget.max_drawable_group_depth().min(64);
        Ok(Self {
            width,
            height,
            rgba: vec![255u8; byte_len],
            drawn: 0,
            op_count: 0,
            segment_count: 0,
            max_ops,
            max_form_depth,
            max_gstate_depth,
            unsupported_constructs: Vec::new(),
        })
    }

    #[inline]
    fn record_op(&mut self, budget: &SecurityBudget) -> Result<(), ImageError> {
        self.op_count += 1;
        if self.op_count > self.max_ops {
            let over = self
                .op_count
                .max(budget.max_raster_path_segments().saturating_add(1));
            budget.check_raster_path_segments(over)?;
        }
        Ok(())
    }

    #[inline]
    fn record_segments(&mut self, count: usize, budget: &SecurityBudget) -> Result<(), ImageError> {
        self.segment_count = self.segment_count.saturating_add(count);
        budget.check_raster_path_segments(self.segment_count)?;
        Ok(())
    }

    #[inline]
    fn is_clipped_in(&self, clip_mask: Option<&[u8]>, x: u32, y: u32) -> bool {
        let Some(mask) = clip_mask else {
            return true;
        };
        let bit_idx = (y as usize) * (self.width as usize) + (x as usize);
        let byte_idx = bit_idx >> 3;
        if byte_idx >= mask.len() {
            return false;
        }
        ((mask[byte_idx] >> (bit_idx & 7)) & 1) != 0
    }

    #[inline]
    fn blend_pixel(&mut self, x: u32, y: u32, rgb: [u8; 3], alpha: f32, clip_mask: Option<&[u8]>) {
        if alpha <= 0.0 || !self.is_clipped_in(clip_mask, x, y) {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if a >= 0.998 {
            self.rgba[idx] = rgb[0];
            self.rgba[idx + 1] = rgb[1];
            self.rgba[idx + 2] = rgb[2];
            self.rgba[idx + 3] = 255;
            return;
        }
        let inv = 1.0 - a;
        self.rgba[idx] = ((rgb[0] as f32) * a + (self.rgba[idx] as f32) * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
        self.rgba[idx + 1] = ((rgb[1] as f32) * a + (self.rgba[idx + 1] as f32) * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
        self.rgba[idx + 2] = ((rgb[2] as f32) * a + (self.rgba[idx + 2] as f32) * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
        self.rgba[idx + 3] = 255;
    }

    fn build_edges(subpaths: &[PdfSubpath]) -> Vec<(f32, f32, f32, f32, i32)> {
        let mut edges = Vec::new();
        for sp in subpaths {
            if sp.points.len() < 2 {
                continue;
            }
            for i in 0..sp.points.len() {
                let p0 = sp.points[i];
                let p1 = if i + 1 < sp.points.len() {
                    sp.points[i + 1]
                } else {
                    sp.points[0]
                };
                if !p0.0.is_finite() || !p0.1.is_finite() || !p1.0.is_finite() || !p1.1.is_finite()
                {
                    continue;
                }
                if (p1.1 - p0.1).abs() < 1e-6 {
                    continue;
                }
                if p0.1 < p1.1 {
                    edges.push((p0.0, p0.1, p1.0, p1.1, 1));
                } else {
                    edges.push((p1.0, p1.1, p0.0, p0.1, -1));
                }
            }
        }
        edges
    }

    fn fill_subpaths(
        &mut self,
        subpaths: &[PdfSubpath],
        rule: PdfFillRule,
        rgb: [u8; 3],
        alpha: f32,
        clip_mask: Option<&[u8]>,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let edges = Self::build_edges(subpaths);
        if edges.is_empty() {
            return;
        }
        let mut min_y = self.height as f32;
        let mut max_y = 0.0f32;
        for &(_, y0, _, y1, _) in &edges {
            if y0 < min_y {
                min_y = y0;
            }
            if y1 > max_y {
                max_y = y1;
            }
        }
        let y_start = (min_y.floor() as i32).clamp(0, self.height as i32) as u32;
        let y_end = (max_y.ceil() as i32).clamp(0, self.height as i32) as u32;
        if y_start >= y_end {
            return;
        }

        let w = self.width as usize;
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        let mut row_cov = vec![0u8; w];
        const SUB_OFFSETS: [f32; 4] = [0.125, 0.375, 0.625, 0.875];

        for y in y_start..y_end {
            row_cov.fill(0);
            let mut any_hit = false;
            for &sub in &SUB_OFFSETS {
                let sy = (y as f32) + sub;
                crossings.clear();
                for &(x0, y0, x1, y1, dir) in &edges {
                    if sy >= y0 && sy < y1 {
                        let t = (sy - y0) / (y1 - y0);
                        crossings.push((x0 + (x1 - x0) * t, dir));
                    }
                }
                if crossings.len() < 2 {
                    continue;
                }
                crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut winding = 0i32;
                for pair in crossings.windows(2) {
                    let (xa, dir) = pair[0];
                    let xb = pair[1].0;
                    winding += dir;
                    let inside = match rule {
                        PdfFillRule::NonZero => winding != 0,
                        PdfFillRule::EvenOdd => (winding & 1) != 0,
                    };
                    if inside && xb > xa {
                        let x0 = (xa.floor() as i32).clamp(0, self.width as i32) as usize;
                        let x1 = (xb.ceil() as i32).clamp(0, self.width as i32) as usize;
                        for (xi, slot) in row_cov.iter_mut().enumerate().take(x1).skip(x0) {
                            let cx = (xi as f32) + 0.5;
                            if cx >= xa && cx <= xb {
                                *slot += 1;
                                any_hit = true;
                            }
                        }
                    }
                }
            }
            if any_hit {
                for (xi, &cov) in row_cov.iter().enumerate() {
                    if cov > 0 {
                        let eff = alpha * ((cov as f32) * 0.25);
                        self.blend_pixel(xi as u32, y, rgb, eff, clip_mask);
                    }
                }
                self.drawn += 1;
            }
        }
    }

    fn rasterize_clip_mask(&self, subpaths: &[PdfSubpath], rule: PdfFillRule) -> Vec<u8> {
        let total_bits = (self.width as usize) * (self.height as usize);
        let mut mask = vec![0u8; total_bits.div_ceil(8)];
        let edges = Self::build_edges(subpaths);
        if edges.is_empty() {
            return mask;
        }
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        for y in 0..self.height {
            let sy = (y as f32) + 0.5;
            crossings.clear();
            for &(x0, y0, x1, y1, dir) in &edges {
                if sy >= y0 && sy < y1 {
                    let t = (sy - y0) / (y1 - y0);
                    crossings.push((x0 + (x1 - x0) * t, dir));
                }
            }
            if crossings.len() < 2 {
                continue;
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0i32;
            for pair in crossings.windows(2) {
                let (xa, dir) = pair[0];
                let xb = pair[1].0;
                winding += dir;
                let inside = match rule {
                    PdfFillRule::NonZero => winding != 0,
                    PdfFillRule::EvenOdd => (winding & 1) != 0,
                };
                if inside && xb > xa {
                    let x0 = (xa.floor() as i32).clamp(0, self.width as i32) as u32;
                    let x1 = (xb.ceil() as i32).clamp(0, self.width as i32) as u32;
                    for x in x0..x1 {
                        let cx = (x as f32) + 0.5;
                        if cx >= xa && cx <= xb {
                            let bit_idx = (y as usize) * (self.width as usize) + (x as usize);
                            mask[bit_idx >> 3] |= 1u8 << (bit_idx & 7);
                        }
                    }
                }
            }
        }
        mask
    }

    fn stroke_subpaths(
        &mut self,
        subpaths: &[PdfSubpath],
        line_width_px: f32,
        rgb: [u8; 3],
        alpha: f32,
        clip_mask: Option<&[u8]>,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let mut segs: Vec<(f32, f32, f32, f32)> = Vec::new();
        let mut min_x = self.width as f32;
        let mut min_y = self.height as f32;
        let mut max_x = 0.0f32;
        let mut max_y = 0.0f32;

        for sp in subpaths {
            if sp.points.len() < 2 {
                continue;
            }
            for i in 0..sp.points.len() - 1 {
                let p0 = sp.points[i];
                let p1 = sp.points[i + 1];
                if p0.0.is_finite() && p0.1.is_finite() && p1.0.is_finite() && p1.1.is_finite() {
                    min_x = min_x.min(p0.0).min(p1.0);
                    min_y = min_y.min(p0.1).min(p1.1);
                    max_x = max_x.max(p0.0).max(p1.0);
                    max_y = max_y.max(p0.1).max(p1.1);
                    segs.push((p0.0, p0.1, p1.0, p1.1));
                }
            }
            if sp.closed && sp.points.len() >= 2 {
                let p0 = sp.points[sp.points.len() - 1];
                let p1 = sp.points[0];
                if p0.0.is_finite() && p0.1.is_finite() && p1.0.is_finite() && p1.1.is_finite() {
                    min_x = min_x.min(p0.0).min(p1.0);
                    min_y = min_y.min(p0.1).min(p1.1);
                    max_x = max_x.max(p0.0).max(p1.0);
                    max_y = max_y.max(p0.1).max(p1.1);
                    segs.push((p0.0, p0.1, p1.0, p1.1));
                }
            }
        }
        if segs.is_empty() {
            return;
        }

        let half_w = (line_width_px * 0.5).clamp(0.5, 64.0);
        let pad = half_w + 1.0;
        let bx0 = ((min_x - pad).floor() as i32).clamp(0, self.width as i32) as u32;
        let by0 = ((min_y - pad).floor() as i32).clamp(0, self.height as i32) as u32;
        let bx1 = ((max_x + pad).ceil() as i32).clamp(0, self.width as i32) as u32;
        let by1 = ((max_y + pad).ceil() as i32).clamp(0, self.height as i32) as u32;
        if bx0 >= bx1 || by0 >= by1 {
            return;
        }

        let bw = (bx1 - bx0) as usize;
        let bh = (by1 - by0) as usize;
        let mut cov_buf = vec![0u8; bw * bh];

        for &(x0, y0, x1, y1) in &segs {
            let sx0 = ((x0.min(x1) - pad).floor() as i32).clamp(bx0 as i32, bx1 as i32) as u32;
            let sy0 = ((y0.min(y1) - pad).floor() as i32).clamp(by0 as i32, by1 as i32) as u32;
            let sx1 = ((x0.max(x1) + pad).ceil() as i32).clamp(bx0 as i32, bx1 as i32) as u32;
            let sy1 = ((y0.max(y1) + pad).ceil() as i32).clamp(by0 as i32, by1 as i32) as u32;
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len_sq = dx * dx + dy * dy;

            for py in sy0..sy1 {
                let cy = (py as f32) + 0.5;
                let row_off = ((py - by0) as usize) * bw;
                for px in sx0..sx1 {
                    let cx = (px as f32) + 0.5;
                    let dist = if len_sq < 1e-6 {
                        ((cx - x0) * (cx - x0) + (cy - y0) * (cy - y0)).sqrt()
                    } else {
                        let t = (((cx - x0) * dx + (cy - y0) * dy) / len_sq).clamp(0.0, 1.0);
                        let nx = x0 + t * dx;
                        let ny = y0 + t * dy;
                        ((cx - nx) * (cx - nx) + (cy - ny) * (cy - ny)).sqrt()
                    };
                    if dist <= half_w + 0.5 {
                        let c = ((half_w + 0.5 - dist).clamp(0.0, 1.0) * 255.0).round() as u8;
                        let idx = row_off + ((px - bx0) as usize);
                        if c > cov_buf[idx] {
                            cov_buf[idx] = c;
                        }
                    }
                }
            }
        }

        let mut hit = false;
        for ly in 0..bh {
            let py = by0 + (ly as u32);
            let row_off = ly * bw;
            for lx in 0..bw {
                let c = cov_buf[row_off + lx];
                if c > 0 {
                    let eff = alpha * ((c as f32) / 255.0);
                    self.blend_pixel(bx0 + (lx as u32), py, rgb, eff, clip_mask);
                    hit = true;
                }
            }
        }
        if hit {
            self.drawn += 1;
        }
    }

    fn draw_image_xobject(
        &mut self,
        img: &RasterImage,
        ctm: PdfAffine,
        alpha: f32,
        clip_mask: Option<&[u8]>,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let Some(inv) = ctm.inverse() else {
            return;
        };
        let corners = [
            ctm.transform_pt(0.0, 0.0),
            ctm.transform_pt(1.0, 0.0),
            ctm.transform_pt(1.0, 1.0),
            ctm.transform_pt(0.0, 1.0),
        ];
        let mut min_x = self.width as f32;
        let mut min_y = self.height as f32;
        let mut max_x = 0.0f32;
        let mut max_y = 0.0f32;
        for &(cx, cy) in &corners {
            if !cx.is_finite() || !cy.is_finite() {
                return;
            }
            min_x = min_x.min(cx);
            min_y = min_y.min(cy);
            max_x = max_x.max(cx);
            max_y = max_y.max(cy);
        }
        let x0 = (min_x.floor() as i32).clamp(0, self.width as i32) as u32;
        let y0 = (min_y.floor() as i32).clamp(0, self.height as i32) as u32;
        let x1 = (max_x.ceil() as i32).clamp(0, self.width as i32) as u32;
        let y1 = (max_y.ceil() as i32).clamp(0, self.height as i32) as u32;
        for py in y0..y1 {
            for px in x0..x1 {
                let (u, v) = inv.transform_pt((px as f32) + 0.5, (py as f32) + 0.5);
                if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                    let sx = ((u * (img.width as f32)).floor() as u32).min(img.width - 1);
                    let sy = (((1.0 - v) * (img.height as f32)).floor() as u32).min(img.height - 1);
                    let spx = img.pixel_rgba(sx, sy);
                    let eff = alpha * ((spx[3] as f32) / 255.0);
                    self.blend_pixel(px, py, [spx[0], spx[1], spx[2]], eff, clip_mask);
                    self.drawn += 1;
                }
            }
        }
    }
}

fn flatten_cubic_bezier(
    pts: [(f32, f32); 4],
    depth: usize,
    out: &mut Vec<(f32, f32)>,
    canvas: &mut PdfVectorCanvas,
    budget: &SecurityBudget,
) -> Result<(), ImageError> {
    let [p0, p1, p2, p3] = pts;
    if !p0.0.is_finite()
        || !p0.1.is_finite()
        || !p1.0.is_finite()
        || !p1.1.is_finite()
        || !p2.0.is_finite()
        || !p2.1.is_finite()
        || !p3.0.is_finite()
        || !p3.1.is_finite()
    {
        return Ok(());
    }
    let dx = p3.0 - p0.0;
    let dy = p3.1 - p0.1;
    let len_sq = dx * dx + dy * dy;
    let flat = if depth >= 8 {
        true
    } else if len_sq < 1e-6 {
        let d1_sq = (p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2);
        let d2_sq = (p2.0 - p0.0).powi(2) + (p2.1 - p0.1).powi(2);
        d1_sq.max(d2_sq) <= 0.1225
    } else {
        let d1 = ((p1.0 - p0.0) * dy - (p1.1 - p0.1) * dx).abs();
        let d2 = ((p2.0 - p0.0) * dy - (p2.1 - p0.1) * dx).abs();
        (d1 + d2) * (d1 + d2) <= 0.1225 * len_sq
    };
    if flat {
        canvas.record_segments(1, budget)?;
        out.push(p3);
        return Ok(());
    }
    let m01 = (0.5 * (p0.0 + p1.0), 0.5 * (p0.1 + p1.1));
    let m12 = (0.5 * (p1.0 + p2.0), 0.5 * (p1.1 + p2.1));
    let m23 = (0.5 * (p2.0 + p3.0), 0.5 * (p2.1 + p3.1));
    let m012 = (0.5 * (m01.0 + m12.0), 0.5 * (m01.1 + m12.1));
    let m123 = (0.5 * (m12.0 + m23.0), 0.5 * (m12.1 + m23.1));
    let mid = (0.5 * (m012.0 + m123.0), 0.5 * (m012.1 + m123.1));
    flatten_cubic_bezier([p0, m01, m012, mid], depth + 1, out, canvas, budget)?;
    flatten_cubic_bezier([mid, m123, m23, p3], depth + 1, out, canvas, budget)
}

#[derive(Debug, Clone)]
enum PdfStreamToken {
    Number(f32),
    Name(String),
    LiteralOrArray,
    Operator(String),
}

fn tokenize_pdf_stream(
    data: &[u8],
    max_tokens: usize,
    budget: &SecurityBudget,
) -> Result<Vec<PdfStreamToken>, ImageError> {
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        skip_pdf_ws_and_comments(data, &mut pos);
        if pos >= data.len() {
            break;
        }
        if tokens.len() >= max_tokens {
            let over = tokens
                .len()
                .saturating_add(1)
                .max(budget.max_raster_path_segments().saturating_add(1));
            budget.check_raster_path_segments(over)?;
        }
        match data[pos] {
            b'(' | b'[' | b'<' => {
                if let Some((_, end)) = read_pdf_value_span(data, pos, 0) {
                    tokens.push(PdfStreamToken::LiteralOrArray);
                    pos = end;
                } else {
                    pos += 1;
                }
            }
            b'/' => {
                let end = read_pdf_token_end(data, pos + 1);
                if let Ok(name) = std::str::from_utf8(&data[pos + 1..end]) {
                    tokens.push(PdfStreamToken::Name(name.to_string()));
                }
                pos = end;
            }
            b']' | b')' | b'>' | b'{' | b'}' => {
                pos += 1;
            }
            _ => {
                let end = read_pdf_token_end(data, pos);
                if end == pos {
                    pos += 1;
                    continue;
                }
                if let Ok(s) = std::str::from_utf8(&data[pos..end]) {
                    if let Ok(v) = s.parse::<f32>() {
                        if v.is_finite() {
                            tokens.push(PdfStreamToken::Number(v));
                        }
                    } else {
                        tokens.push(PdfStreamToken::Operator(s.to_string()));
                    }
                }
                pos = end;
            }
        }
    }
    Ok(tokens)
}

fn intersect_clip_mask(existing: &mut Option<Vec<u8>>, new_mask: Vec<u8>) {
    if let Some(prev) = existing.as_mut() {
        for (dst, src) in prev.iter_mut().zip(new_mask.iter()) {
            *dst &= *src;
        }
    } else {
        *existing = Some(new_mask);
    }
}

struct PdfExecEnv<'a> {
    table: &'a PdfObjectTable<'a>,
    doc_resources: &'a PdfResources,
    budget: &'a SecurityBudget,
}

fn exec_pdf_do_xobject(
    xname: &str,
    env: &PdfExecEnv<'_>,
    resources: &PdfResources,
    state: &PdfGraphicsState,
    canvas: &mut PdfVectorCanvas,
    active_forms: &mut Vec<u32>,
    depth: usize,
) -> Result<(), ImageError> {
    let target_obj = resources
        .xobjects
        .get(xname)
        .or_else(|| env.doc_resources.xobjects.get(xname))
        .copied();
    let Some(obj_num) = target_obj else {
        return Ok(());
    };
    let Some(entry) = env.table.get(obj_num) else {
        return Ok(());
    };
    let xdict = entry.dict.unwrap_or(entry.body);
    let subtype = extract_pdf_dict_value(xdict, b"/Subtype").map(|v| v.trim_ascii());
    if subtype == Some(b"/Form") {
        if active_forms.contains(&obj_num) || depth >= canvas.max_form_depth {
            if let Err(v) = env
                .budget
                .check_idref_hops(env.budget.max_idref_hops().saturating_add(1))
            {
                return Err(ImageError::Budget(v));
            }
        }
        let Some(fstream) = entry.stream else {
            return Ok(());
        };
        let max_form_bytes = env.budget.max_entry_bytes().min(1024 * 1024);
        let Some(decoded_form) =
            decode_pdf_stream_bytes(xdict, fstream, env.table, env.budget, max_form_bytes)?
        else {
            return Ok(());
        };
        let mut form_state = state.clone();
        if let Some(mat_val) = extract_pdf_dict_value(xdict, b"/Matrix") {
            let rmat = env.table.resolve_value(mat_val, env.budget)?;
            if let Some(mv) = parse_pdf_f32_array(rmat) {
                if mv.len() >= 6 {
                    let fm = PdfAffine {
                        a: mv[0],
                        b: mv[1],
                        c: mv[2],
                        d: mv[3],
                        e: mv[4],
                        f: mv[5],
                    };
                    form_state.ctm = fm.concat(form_state.ctm);
                }
            }
        }
        if let Some(bbox_val) = extract_pdf_dict_value(xdict, b"/BBox") {
            let rbbox = env.table.resolve_value(bbox_val, env.budget)?;
            if let Some(bv) = parse_pdf_f32_array(rbbox) {
                if bv.len() >= 4 {
                    let bbox_sp = vec![PdfSubpath {
                        points: vec![
                            form_state.ctm.transform_pt(bv[0], bv[1]),
                            form_state.ctm.transform_pt(bv[2], bv[1]),
                            form_state.ctm.transform_pt(bv[2], bv[3]),
                            form_state.ctm.transform_pt(bv[0], bv[3]),
                        ],
                        closed: true,
                    }];
                    let bmask = canvas.rasterize_clip_mask(&bbox_sp, PdfFillRule::NonZero);
                    intersect_clip_mask(&mut form_state.clip_mask, bmask);
                }
            }
        }
        let child_res = if let Some(rv) = extract_pdf_dict_value(xdict, b"/Resources") {
            let mut cr = parse_pdf_resources(
                rv,
                env.table,
                env.budget,
                &mut canvas.unsupported_constructs,
            )?;
            cr.merge_from(resources);
            cr
        } else {
            resources.clone()
        };
        active_forms.push(obj_num);
        let exec_res = exec_pdf_content_stream(
            &decoded_form,
            env,
            &child_res,
            &mut form_state,
            canvas,
            active_forms,
            depth + 1,
        );
        active_forms.pop();
        exec_res?;
    } else if subtype == Some(b"/Image") {
        if let Some(istream) = entry.stream {
            if let Some(img) =
                try_decode_pdf_image_xobject(xdict, istream, env.table, env.budget, true)?
            {
                canvas.draw_image_xobject(
                    &img,
                    state.ctm,
                    state.fill_alpha,
                    state.clip_mask.as_deref(),
                );
            }
        }
    }
    Ok(())
}

fn exec_pdf_content_stream(
    stream_bytes: &[u8],
    env: &PdfExecEnv<'_>,
    resources: &PdfResources,
    state: &mut PdfGraphicsState,
    canvas: &mut PdfVectorCanvas,
    active_forms: &mut Vec<u32>,
    depth: usize,
) -> Result<(), ImageError> {
    let budget = env.budget;
    let token_cap = canvas.max_ops.saturating_mul(8).max(256);
    let tokens = tokenize_pdf_stream(stream_bytes, token_cap, budget)?;

    let mut stack: Vec<PdfGraphicsState> = Vec::new();
    let mut nums: Vec<f32> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut subpaths: Vec<PdfSubpath> = Vec::new();
    let mut cur_user_pt: Option<(f32, f32)> = None;
    let mut subpath_start_user: Option<(f32, f32)> = None;
    let mut pending_clip: Option<PdfFillRule> = None;

    for tok in tokens {
        match tok {
            PdfStreamToken::Number(v) => {
                if nums.len() < 64 {
                    nums.push(v);
                }
                continue;
            }
            PdfStreamToken::Name(n) => {
                if names.len() < 16 {
                    names.push(n);
                }
                continue;
            }
            PdfStreamToken::LiteralOrArray => {
                continue;
            }
            PdfStreamToken::Operator(op) => {
                canvas.record_op(budget)?;
                match op.as_str() {
                    "q" => {
                        if stack.len() >= canvas.max_gstate_depth {
                            budget.check_drawable_group_depth(
                                stack
                                    .len()
                                    .saturating_add(1)
                                    .max(budget.max_drawable_group_depth().saturating_add(1)),
                            )?;
                        }
                        stack.push(state.clone());
                    }
                    "Q" => {
                        if let Some(prev) = stack.pop() {
                            *state = prev;
                        }
                    }
                    "cm" if nums.len() >= 6 => {
                        let n = nums.len();
                        let m = PdfAffine {
                            a: nums[n - 6],
                            b: nums[n - 5],
                            c: nums[n - 4],
                            d: nums[n - 3],
                            e: nums[n - 2],
                            f: nums[n - 1],
                        };
                        state.ctm = m.concat(state.ctm);
                    }
                    "w" if !nums.is_empty() => {
                        let lw = nums[nums.len() - 1];
                        if lw.is_finite() && lw >= 0.0 {
                            state.line_width = lw;
                        }
                    }
                    "gs" if !names.is_empty() => {
                        let gs_name = &names[names.len() - 1];
                        if let Some(gs) = resources
                            .ext_gstates
                            .get(gs_name)
                            .or_else(|| env.doc_resources.ext_gstates.get(gs_name))
                        {
                            if let Some(fa) = gs.fill_alpha {
                                state.fill_alpha = fa;
                            }
                            if let Some(sa) = gs.stroke_alpha {
                                state.stroke_alpha = sa;
                            }
                            if let Some(lw) = gs.line_width {
                                state.line_width = lw;
                            }
                        }
                    }
                    "rg" if nums.len() >= 3 => {
                        let n = nums.len();
                        state.fill_rgb = [
                            (nums[n - 3].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (nums[n - 2].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (nums[n - 1].clamp(0.0, 1.0) * 255.0).round() as u8,
                        ];
                    }
                    "RG" if nums.len() >= 3 => {
                        let n = nums.len();
                        state.stroke_rgb = [
                            (nums[n - 3].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (nums[n - 2].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (nums[n - 1].clamp(0.0, 1.0) * 255.0).round() as u8,
                        ];
                    }
                    "g" if !nums.is_empty() => {
                        let v = (nums[nums.len() - 1].clamp(0.0, 1.0) * 255.0).round() as u8;
                        state.fill_rgb = [v, v, v];
                    }
                    "G" if !nums.is_empty() => {
                        let v = (nums[nums.len() - 1].clamp(0.0, 1.0) * 255.0).round() as u8;
                        state.stroke_rgb = [v, v, v];
                    }
                    "k" if nums.len() >= 4 => {
                        let n = nums.len();
                        state.fill_rgb =
                            cmyk_norm_to_rgb_u8(nums[n - 4], nums[n - 3], nums[n - 2], nums[n - 1]);
                    }
                    "K" if nums.len() >= 4 => {
                        let n = nums.len();
                        state.stroke_rgb =
                            cmyk_norm_to_rgb_u8(nums[n - 4], nums[n - 3], nums[n - 2], nums[n - 1]);
                    }
                    "sc" | "scn" => match nums.len() {
                        1 => {
                            let v = (nums[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                            state.fill_rgb = [v, v, v];
                        }
                        3 => {
                            state.fill_rgb = [
                                (nums[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                                (nums[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                                (nums[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                            ];
                        }
                        4 => {
                            state.fill_rgb =
                                cmyk_norm_to_rgb_u8(nums[0], nums[1], nums[2], nums[3]);
                        }
                        _ => {}
                    },
                    "SC" | "SCN" => match nums.len() {
                        1 => {
                            let v = (nums[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                            state.stroke_rgb = [v, v, v];
                        }
                        3 => {
                            state.stroke_rgb = [
                                (nums[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                                (nums[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                                (nums[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                            ];
                        }
                        4 => {
                            state.stroke_rgb =
                                cmyk_norm_to_rgb_u8(nums[0], nums[1], nums[2], nums[3]);
                        }
                        _ => {}
                    },
                    "m" if nums.len() >= 2 => {
                        let n = nums.len();
                        let ux = nums[n - 2];
                        let uy = nums[n - 1];
                        let pt = state.ctm.transform_pt(ux, uy);
                        subpaths.push(PdfSubpath {
                            points: vec![pt],
                            closed: false,
                        });
                        cur_user_pt = Some((ux, uy));
                        subpath_start_user = Some((ux, uy));
                    }
                    "l" if nums.len() >= 2 => {
                        let n = nums.len();
                        let ux = nums[n - 2];
                        let uy = nums[n - 1];
                        let pt = state.ctm.transform_pt(ux, uy);
                        canvas.record_segments(1, budget)?;
                        if let Some(sp) = subpaths.last_mut() {
                            sp.points.push(pt);
                        } else {
                            subpaths.push(PdfSubpath {
                                points: vec![pt],
                                closed: false,
                            });
                            subpath_start_user = Some((ux, uy));
                        }
                        cur_user_pt = Some((ux, uy));
                    }
                    "c" if nums.len() >= 6 => {
                        let n = nums.len();
                        if let Some((x0, y0)) = cur_user_pt {
                            let p0 = state.ctm.transform_pt(x0, y0);
                            let p1 = state.ctm.transform_pt(nums[n - 6], nums[n - 5]);
                            let p2 = state.ctm.transform_pt(nums[n - 4], nums[n - 3]);
                            let ux3 = nums[n - 2];
                            let uy3 = nums[n - 1];
                            let p3 = state.ctm.transform_pt(ux3, uy3);
                            if let Some(sp) = subpaths.last_mut() {
                                flatten_cubic_bezier(
                                    [p0, p1, p2, p3],
                                    0,
                                    &mut sp.points,
                                    canvas,
                                    budget,
                                )?;
                            }
                            cur_user_pt = Some((ux3, uy3));
                        }
                    }
                    "v" if nums.len() >= 4 => {
                        let n = nums.len();
                        if let Some((x0, y0)) = cur_user_pt {
                            let p0 = state.ctm.transform_pt(x0, y0);
                            let p2 = state.ctm.transform_pt(nums[n - 4], nums[n - 3]);
                            let ux3 = nums[n - 2];
                            let uy3 = nums[n - 1];
                            let p3 = state.ctm.transform_pt(ux3, uy3);
                            if let Some(sp) = subpaths.last_mut() {
                                flatten_cubic_bezier(
                                    [p0, p0, p2, p3],
                                    0,
                                    &mut sp.points,
                                    canvas,
                                    budget,
                                )?;
                            }
                            cur_user_pt = Some((ux3, uy3));
                        }
                    }
                    "y" if nums.len() >= 4 => {
                        let n = nums.len();
                        if let Some((x0, y0)) = cur_user_pt {
                            let p0 = state.ctm.transform_pt(x0, y0);
                            let p1 = state.ctm.transform_pt(nums[n - 4], nums[n - 3]);
                            let ux3 = nums[n - 2];
                            let uy3 = nums[n - 1];
                            let p3 = state.ctm.transform_pt(ux3, uy3);
                            if let Some(sp) = subpaths.last_mut() {
                                flatten_cubic_bezier(
                                    [p0, p1, p3, p3],
                                    0,
                                    &mut sp.points,
                                    canvas,
                                    budget,
                                )?;
                            }
                            cur_user_pt = Some((ux3, uy3));
                        }
                    }
                    "h" => {
                        if let Some(sp) = subpaths.last_mut() {
                            sp.closed = true;
                        }
                        if let Some(start) = subpath_start_user {
                            cur_user_pt = Some(start);
                        }
                    }
                    "re" if nums.len() >= 4 => {
                        let n = nums.len();
                        let rx = nums[n - 4];
                        let ry = nums[n - 3];
                        let rw = nums[n - 2];
                        let rh = nums[n - 1];
                        canvas.record_segments(4, budget)?;
                        subpaths.push(PdfSubpath {
                            points: vec![
                                state.ctm.transform_pt(rx, ry),
                                state.ctm.transform_pt(rx + rw, ry),
                                state.ctm.transform_pt(rx + rw, ry + rh),
                                state.ctm.transform_pt(rx, ry + rh),
                            ],
                            closed: true,
                        });
                        cur_user_pt = Some((rx, ry));
                        subpath_start_user = Some((rx, ry));
                    }
                    "W" => {
                        pending_clip = Some(PdfFillRule::NonZero);
                    }
                    "W*" => {
                        pending_clip = Some(PdfFillRule::EvenOdd);
                    }
                    "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "S" | "s" | "n" => {
                        let close_first = matches!(op.as_str(), "s" | "b" | "b*");
                        if close_first {
                            for sp in &mut subpaths {
                                sp.closed = true;
                            }
                        }
                        let do_fill =
                            matches!(op.as_str(), "f" | "F" | "f*" | "B" | "B*" | "b" | "b*");
                        let do_stroke = matches!(op.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*");
                        let fill_rule = if matches!(op.as_str(), "f*" | "B*" | "b*") {
                            PdfFillRule::EvenOdd
                        } else {
                            PdfFillRule::NonZero
                        };
                        if do_fill {
                            canvas.fill_subpaths(
                                &subpaths,
                                fill_rule,
                                state.fill_rgb,
                                state.fill_alpha,
                                state.clip_mask.as_deref(),
                            );
                        }
                        if do_stroke {
                            let lw_px = (state.line_width * state.ctm.approx_scale()).max(1.0);
                            canvas.stroke_subpaths(
                                &subpaths,
                                lw_px,
                                state.stroke_rgb,
                                state.stroke_alpha,
                                state.clip_mask.as_deref(),
                            );
                        }
                        if let Some(clip_rule) = pending_clip.take() {
                            let new_mask = canvas.rasterize_clip_mask(&subpaths, clip_rule);
                            intersect_clip_mask(&mut state.clip_mask, new_mask);
                        }
                        subpaths.clear();
                        cur_user_pt = None;
                        subpath_start_user = None;
                    }
                    "Do" if !names.is_empty() => {
                        let xname = &names[names.len() - 1];
                        exec_pdf_do_xobject(
                            xname,
                            env,
                            resources,
                            state,
                            canvas,
                            active_forms,
                            depth,
                        )?;
                    }
                    "sh" => {
                        push_unique_diag(&mut canvas.unsupported_constructs, "Shading patterns");
                    }
                    "Tj" | "TJ" | "'" | "\"" => {
                        push_unique_diag(&mut canvas.unsupported_constructs, "PDF text/fonts");
                    }
                    "d0" | "d1" => {
                        push_unique_diag(&mut canvas.unsupported_constructs, "Type3 fonts");
                    }
                    _ => {}
                }
                nums.clear();
                names.clear();
            }
        }
    }

    Ok(())
}

fn stream_looks_like_vector_ops(bytes: &[u8]) -> bool {
    let Ok(st) = std::str::from_utf8(bytes) else {
        return false;
    };
    st.split(|c: char| c.is_ascii_whitespace() || matches!(c, '[' | ']' | '(' | ')' | '<' | '>'))
        .take(4096)
        .any(|tok| {
            matches!(
                tok,
                "re" | "m" | "l" | "c" | "v" | "y" | "Do" | "sh" | "Tj" | "TJ"
            )
        })
}

/// Decodes an embedded PDF asset by extracting `/XObject /Image` raster streams (including
/// `/SMask`, `/Mask`, `/Decode`, 1/2/4/8/16-bit, `/Indexed`, and `/ICCBased`) or rasterizing
/// the bounded PDF vector content-stream subset, emitting explicit diagnostics for unsupported
/// full-PDF constructs.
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

    let table = parse_pdf_object_table(scan, budget)?;
    let obj_count = table.order.len();

    let mut page_count = 0u32;
    let mut unsupported_filters: Vec<&'static str> = Vec::new();
    let mut unsupported_constructs: Vec<&'static str> = Vec::new();
    let mut aux_mask_objs: BTreeSet<u32> = BTreeSet::new();
    let mut aux_data_objs: BTreeSet<u32> = BTreeSet::new();
    let mut doc_resources = PdfResources::default();
    let mut first_page_contents: Vec<u32> = Vec::new();
    let mut first_page_resources: Option<PdfResources> = None;

    for &obj_num in &table.order {
        let Some(entry) = table.get(obj_num) else {
            continue;
        };
        let dict = entry.dict.unwrap_or(entry.body);
        let obj_type = extract_pdf_dict_value(dict, b"/Type").map(|v| v.trim_ascii());
        let obj_subtype = extract_pdf_dict_value(dict, b"/Subtype").map(|v| v.trim_ascii());

        if obj_type == Some(b"/Page") {
            page_count += 1;
            if page_count == 1 {
                if let Some(cval) = extract_pdf_dict_value(dict, b"/Contents") {
                    if let Some((cid, _)) = table.resolve_stream_obj(cval, budget)? {
                        first_page_contents.push(cid);
                    } else {
                        let rc = table.resolve_value(cval, budget)?;
                        if let Some(items) = parse_pdf_array_items(rc) {
                            for it in items {
                                if let Some((cid, _)) = table.resolve_stream_obj(it, budget)? {
                                    first_page_contents.push(cid);
                                }
                            }
                        }
                    }
                }
                if let Some(rval) = extract_pdf_dict_value(dict, b"/Resources") {
                    let pres =
                        parse_pdf_resources(rval, &table, budget, &mut unsupported_constructs)?;
                    doc_resources.merge_from(&pres);
                    first_page_resources = Some(pres);
                }
            }
        } else if obj_type == Some(b"/Pages") {
            if let Some(rval) = extract_pdf_dict_value(dict, b"/Resources") {
                let pres = parse_pdf_resources(rval, &table, budget, &mut unsupported_constructs)?;
                doc_resources.merge_from(&pres);
            }
        }

        if obj_subtype == Some(b"/Type3") {
            push_unique_diag(&mut unsupported_constructs, "Type3 fonts");
        }
        if extract_pdf_dict_value(dict, b"/ShadingType").is_some()
            || extract_pdf_dict_value(dict, b"/PatternType").map(|v| v.trim_ascii()) == Some(b"2")
        {
            push_unique_diag(&mut unsupported_constructs, "Shading patterns");
        }
        if extract_pdf_dict_value(dict, b"/FontFile").is_some()
            || extract_pdf_dict_value(dict, b"/FontFile2").is_some()
            || extract_pdf_dict_value(dict, b"/FontFile3").is_some()
        {
            push_unique_diag(&mut unsupported_constructs, "embedded fonts");
        }

        if obj_subtype == Some(b"/Image") {
            if let Some(sm) = extract_pdf_dict_value(dict, b"/SMask") {
                if let Some(id) = parse_pdf_indirect_ref(sm) {
                    aux_mask_objs.insert(id);
                }
            }
            if let Some(mk) = extract_pdf_dict_value(dict, b"/Mask") {
                if let Some(id) = parse_pdf_indirect_ref(mk) {
                    aux_mask_objs.insert(id);
                }
            }
            if let Some(cs) = extract_pdf_dict_value(dict, b"/ColorSpace") {
                let rcs = table.resolve_value(cs, budget)?;
                if let Some(items) = parse_pdf_array_items(rcs) {
                    if let Some(&head) = items.first() {
                        if head.trim_ascii() == b"/ICCBased" {
                            if let Some(&sref) = items.get(1) {
                                if let Some(id) = parse_pdf_indirect_ref(sref) {
                                    aux_data_objs.insert(id);
                                }
                            }
                        } else if matches!(head.trim_ascii(), b"/Indexed" | b"/I") {
                            if let Some(&lref) = items.get(3) {
                                if let Some(id) = parse_pdf_indirect_ref(lref) {
                                    aux_data_objs.insert(id);
                                }
                            }
                            if let Some(&bref) = items.get(1) {
                                let rb = table.resolve_value(bref, budget)?;
                                if let Some(bitems) = parse_pdf_array_items(rb) {
                                    if bitems.first().map(|h| h.trim_ascii()) == Some(b"/ICCBased")
                                    {
                                        if let Some(&sref) = bitems.get(1) {
                                            if let Some(id) = parse_pdf_indirect_ref(sref) {
                                                aux_data_objs.insert(id);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if entry.stream.is_some() {
            let filters = collect_pdf_filter_names(dict, &table, budget)?;
            for f in filters {
                match f {
                    b"/JPXDecode" => push_unique_diag(&mut unsupported_filters, "JPXDecode"),
                    b"/JBIG2Decode" => push_unique_diag(&mut unsupported_filters, "JBIG2Decode"),
                    b"/CCITTFaxDecode" => {
                        push_unique_diag(&mut unsupported_filters, "CCITTFaxDecode")
                    }
                    _ => {}
                }
            }
        }
    }

    let mut best_raster: Option<RasterImage> = None;
    for &obj_num in &table.order {
        if aux_mask_objs.contains(&obj_num) {
            continue;
        }
        let Some(entry) = table.get(obj_num) else {
            continue;
        };
        let (Some(dict), Some(stream_data)) = (entry.dict, entry.stream) else {
            continue;
        };
        if extract_pdf_dict_value(dict, b"/Subtype").map(|v| v.trim_ascii()) != Some(b"/Image") {
            continue;
        }
        if let Some(img) = try_decode_pdf_image_xobject(dict, stream_data, &table, budget, true)? {
            let area = (img.width as u64) * (img.height as u64);
            let prev_area = best_raster
                .as_ref()
                .map(|b| (b.width as u64) * (b.height as u64))
                .unwrap_or(0);
            if area >= prev_area {
                best_raster = Some(img);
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
        let unsup_note = if unsupported_constructs.is_empty() {
            String::new()
        } else {
            let joined = unsupported_constructs.join(", ");
            img.text_metadata
                .insert("pdf_unsupported_constructs".to_string(), joined.clone());
            format!("; skipped unsupported PDF constructs: {}", joined)
        };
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
                "Extracted embedded {}x{} raster XObject from PDF ({}x{}pt, pages={}){}",
                img.width, img.height, hdr.oriented_width, hdr.oriented_height, pages, unsup_note
            ),
        };
        return Ok((img, diag));
    }

    let mut content_streams: Vec<Vec<u8>> = Vec::new();
    let max_vec_stream = budget.max_entry_bytes().min(512 * 1024);
    if !first_page_contents.is_empty() {
        let mut combined = Vec::new();
        for cid in &first_page_contents {
            if let Some(entry) = table.get(*cid) {
                if let Some(sdata) = entry.stream {
                    let sdict = entry.dict.unwrap_or(entry.body);
                    if let Some(decoded) =
                        decode_pdf_stream_bytes(sdict, sdata, &table, budget, max_vec_stream)?
                    {
                        if !combined.is_empty() {
                            combined.push(b'\n');
                        }
                        budget.check_entry_bytes(combined.len().saturating_add(decoded.len()))?;
                        combined.extend_from_slice(&decoded);
                    }
                }
            }
        }
        if !combined.is_empty() {
            content_streams.push(combined);
        }
    } else {
        for &obj_num in &table.order {
            if aux_mask_objs.contains(&obj_num) || aux_data_objs.contains(&obj_num) {
                continue;
            }
            if content_streams.len() >= 4 {
                break;
            }
            let Some(entry) = table.get(obj_num) else {
                continue;
            };
            let (Some(dict), Some(sdata)) = (entry.dict, entry.stream) else {
                continue;
            };
            let subtype = extract_pdf_dict_value(dict, b"/Subtype").map(|v| v.trim_ascii());
            if matches!(subtype, Some(b"/Image") | Some(b"/Form")) {
                continue;
            }
            if sdata.len() <= max_vec_stream {
                if let Some(decoded) =
                    decode_pdf_stream_bytes(dict, sdata, &table, budget, max_vec_stream)?
                {
                    if stream_looks_like_vector_ops(&decoded) {
                        content_streams.push(decoded);
                    }
                }
            }
        }
    }

    let out_w = hdr.oriented_width.clamp(1, 512);
    let out_h = hdr.oriented_height.clamp(1, 512);
    budget.check_raster_framebuffer(out_w, out_h)?;

    let active_res = first_page_resources.unwrap_or_else(|| doc_resources.clone());
    if !content_streams.is_empty() {
        let mut canvas = PdfVectorCanvas::new(out_w, out_h, budget)?;
        canvas.unsupported_constructs = unsupported_constructs.clone();
        let mut state = PdfGraphicsState {
            ctm: PdfAffine::from_media_box(media_box, out_w, out_h),
            fill_rgb: [30, 41, 59],
            stroke_rgb: [15, 23, 42],
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            line_width: 1.0,
            clip_mask: None,
        };
        let exec_env = PdfExecEnv {
            table: &table,
            doc_resources: &doc_resources,
            budget,
        };
        let mut active_forms = Vec::new();
        for stream in &content_streams {
            exec_pdf_content_stream(
                stream,
                &exec_env,
                &active_res,
                &mut state,
                &mut canvas,
                &mut active_forms,
                0,
            )?;
        }
        unsupported_constructs = canvas.unsupported_constructs;
        if canvas.drawn > 0 {
            let mut img = RasterImage::new_rgba(out_w, out_h, canvas.rgba)?;
            img.format = ImageFormat::PdfVector;
            img.dpi = hdr.dpi;
            img.text_metadata.insert(
                "pdf_mediabox_pt".to_string(),
                format!("{}x{}", hdr.oriented_width, hdr.oriented_height),
            );
            let unsup_note = if unsupported_constructs.is_empty() {
                String::new()
            } else {
                let joined = unsupported_constructs.join(", ");
                img.text_metadata
                    .insert("pdf_unsupported_constructs".to_string(), joined.clone());
                format!("; unsupported full-PDF constructs skipped: {}", joined)
            };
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
                    "Rasterized PDF vector subset content stream ({}x{}pt -> {}x{}px, ops={}, pages={}){}",
                    hdr.oriented_width,
                    hdr.oriented_height,
                    out_w,
                    out_h,
                    canvas.op_count,
                    pages,
                    unsup_note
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
    let mut reasons = Vec::new();
    if !unsupported_filters.is_empty() {
        reasons.push(format!(
            "unsupported PDF filters: {}",
            unsupported_filters.join(", ")
        ));
    }
    if !unsupported_constructs.is_empty() {
        let joined = unsupported_constructs.join(", ");
        img.text_metadata
            .insert("pdf_unsupported_constructs".to_string(), joined.clone());
        reasons.push(format!("unsupported full-PDF constructs: {}", joined));
    }
    let reason = if reasons.is_empty() {
        "no pure-Rust decodable raster XObject or basic path stream".to_string()
    } else {
        reasons.join("; ")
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
