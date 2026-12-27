#![forbid(unsafe_code)]

use crate::header::{ExifOrientation, PhysicalDpi};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExifMetadata {
    pub orientation: ExifOrientation,
    pub dpi: Option<PhysicalDpi>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub software: Option<String>,
    pub color_space_srgb: Option<bool>,
    pub pixel_x_dimension: Option<u32>,
    pub pixel_y_dimension: Option<u32>,
    pub has_gps_ifd: bool,
}

const MAX_EXIF_BLOCK_BYTES: usize = 16 * 1024 * 1024;
const MAX_EXIF_IFD_ENTRIES: usize = 512;

pub fn parse_exif_tiff_block(tiff: &[u8]) -> Option<ExifMetadata> {
    if tiff.len() < 8 || tiff.len() > MAX_EXIF_BLOCK_BYTES {
        return None;
    }
    let le = match &tiff[..4] {
        [b'I', b'I', 0x2A, 0x00] => true,
        [b'M', b'M', 0x00, 0x2A] => false,
        _ => return None,
    };
    let rd_u16 = |off: usize| -> Option<u16> {
        let end = off.checked_add(2)?;
        if end > tiff.len() {
            return None;
        }
        Some(if le {
            u16::from_le_bytes([tiff[off], tiff[off + 1]])
        } else {
            u16::from_be_bytes([tiff[off], tiff[off + 1]])
        })
    };
    let rd_u32 = |off: usize| -> Option<u32> {
        let end = off.checked_add(4)?;
        if end > tiff.len() {
            return None;
        }
        let b = [tiff[off], tiff[off + 1], tiff[off + 2], tiff[off + 3]];
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let read_ascii = |count: u32, val_pos: usize| -> Option<String> {
        let len = (count as usize).min(4096);
        if len == 0 {
            return None;
        }
        let slice = if len <= 4 {
            tiff.get(val_pos..val_pos.checked_add(len)?)?
        } else {
            let off = rd_u32(val_pos)? as usize;
            tiff.get(off..off.checked_add(len)?)?
        };
        let trimmed = slice.split(|&b| b == 0).next().unwrap_or(&[]);
        let s = std::str::from_utf8(trimmed).ok()?.trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };
    let read_int = |etype: u16, count: u32, val_pos: usize| -> Option<u32> {
        if count == 0 {
            return None;
        }
        match etype {
            1 => tiff.get(val_pos).map(|&b| b as u32),
            3 => rd_u16(val_pos).map(|v| v as u32),
            4 => rd_u32(val_pos),
            _ => None,
        }
    };
    let read_rational = |etype: u16, val_pos: usize| -> Option<f32> {
        if etype != 5 {
            return None;
        }
        let off = rd_u32(val_pos)? as usize;
        let num = rd_u32(off)?;
        let den = rd_u32(off.checked_add(4)?)?;
        if den == 0 {
            None
        } else {
            Some((num as f32) / (den as f32))
        }
    };

    let ifd0_off = rd_u32(4)? as usize;
    let count0 = rd_u16(ifd0_off)? as usize;
    if count0 > MAX_EXIF_IFD_ENTRIES {
        return None;
    }
    let ifd0_bytes = count0.checked_mul(12)?.checked_add(2)?;
    if ifd0_off.checked_add(ifd0_bytes)? > tiff.len() {
        return None;
    }

    let mut meta = ExifMetadata::default();
    let mut x_res: Option<f32> = None;
    let mut y_res: Option<f32> = None;
    let mut res_unit = 2u16;
    let mut exif_sub_ifd: Option<usize> = None;

    for i in 0..count0 {
        let e = ifd0_off + 2 + i * 12;
        let tag = rd_u16(e)?;
        let etype = rd_u16(e + 2)?;
        let cnt = rd_u32(e + 4)?;
        let vp = e + 8;

        match tag {
            0x010F => meta.camera_make = read_ascii(cnt, vp),
            0x0110 => meta.camera_model = read_ascii(cnt, vp),
            0x0112 => {
                if let Some(v) = read_int(etype, cnt, vp) {
                    meta.orientation = ExifOrientation::from_u16(v as u16);
                }
            }
            0x011A => x_res = read_rational(etype, vp),
            0x011B => y_res = read_rational(etype, vp),
            0x0128 => {
                if let Some(u) = read_int(etype, cnt, vp) {
                    res_unit = u as u16;
                }
            }
            0x0131 => meta.software = read_ascii(cnt, vp),
            0x8769 => {
                if let Some(off) = read_int(etype, cnt, vp) {
                    exif_sub_ifd = Some(off as usize);
                }
            }
            0x8825 => meta.has_gps_ifd = true,
            _ => {}
        }
    }

    if let (Some(xr), Some(yr)) = (x_res, y_res) {
        let factor = if res_unit == 3 { 2.54 } else { 1.0 };
        meta.dpi = Some(PhysicalDpi::sanitized(xr * factor, yr * factor));
    } else if let Some(xr) = x_res {
        let factor = if res_unit == 3 { 2.54 } else { 1.0 };
        meta.dpi = Some(PhysicalDpi::sanitized(xr * factor, xr * factor));
    }

    if let Some(sub_off) = exif_sub_ifd {
        if sub_off != ifd0_off {
            if let Some(sub_cnt_u16) = rd_u16(sub_off) {
                let sub_cnt = sub_cnt_u16 as usize;
                let sub_end = sub_cnt
                    .checked_mul(12)
                    .and_then(|n| n.checked_add(2))
                    .and_then(|n| sub_off.checked_add(n));
                if sub_cnt <= MAX_EXIF_IFD_ENTRIES && sub_end.is_some_and(|end| end <= tiff.len()) {
                    for i in 0..sub_cnt {
                        let e = sub_off + 2 + i * 12;
                        let tag = rd_u16(e)?;
                        let etype = rd_u16(e + 2)?;
                        let cnt = rd_u32(e + 4)?;
                        let vp = e + 8;
                        match tag {
                            0xA001 => {
                                if let Some(cs) = read_int(etype, cnt, vp) {
                                    meta.color_space_srgb = Some(cs == 1);
                                }
                            }
                            0xA002 => meta.pixel_x_dimension = read_int(etype, cnt, vp),
                            0xA003 => meta.pixel_y_dimension = read_int(etype, cnt, vp),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    Some(meta)
}

pub fn build_minimal_exif_tiff_orientation(
    orientation: ExifOrientation,
    dpi: PhysicalDpi,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&[b'I', b'I', 0x2A, 0x00]);
    out.extend_from_slice(&8u32.to_le_bytes());

    let entry_count = 4u16;
    out.extend_from_slice(&entry_count.to_le_bytes());

    let rat_base = 8u32 + 2 + (entry_count as u32) * 12 + 4;

    out.extend_from_slice(&0x0112u16.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(orientation as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    out.extend_from_slice(&0x011Au16.to_le_bytes());
    out.extend_from_slice(&5u16.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&rat_base.to_le_bytes());

    out.extend_from_slice(&0x011Bu16.to_le_bytes());
    out.extend_from_slice(&5u16.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(rat_base + 8).to_le_bytes());

    out.extend_from_slice(&0x0128u16.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    out.extend_from_slice(&0u32.to_le_bytes());

    let x_num = (dpi.x_dpi.max(1.0) * 100.0).round() as u32;
    let y_num = (dpi.y_dpi.max(1.0) * 100.0).round() as u32;
    out.extend_from_slice(&x_num.to_le_bytes());
    out.extend_from_slice(&100u32.to_le_bytes());
    out.extend_from_slice(&y_num.to_le_bytes());
    out.extend_from_slice(&100u32.to_le_bytes());
    out
}

pub fn apply_exif_orientation_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    orientation: ExifOrientation,
) -> (u32, u32, Vec<u8>) {
    let w = width as usize;
    let h = height as usize;
    let expected_src = w.checked_mul(h).and_then(|p| p.checked_mul(4));
    if orientation == ExifOrientation::Normal
        || w == 0
        || h == 0
        || expected_src.is_none_or(|need| rgba.len() < need)
    {
        return (width, height, rgba.to_vec());
    }

    let (dst_w, dst_h) = orientation.oriented_dimensions(width, height);
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let Some(dst_len) = dw.checked_mul(dh).and_then(|p| p.checked_mul(4)) else {
        return (width, height, rgba.to_vec());
    };
    let mut dst = vec![0u8; dst_len];

    for sy in 0..h {
        for sx in 0..w {
            let (dx, dy) = match orientation {
                ExifOrientation::Normal => (sx, sy),
                ExifOrientation::FlipHorizontal => (w - 1 - sx, sy),
                ExifOrientation::Rotate180 => (w - 1 - sx, h - 1 - sy),
                ExifOrientation::FlipVertical => (sx, h - 1 - sy),
                ExifOrientation::Transpose => (sy, sx),
                ExifOrientation::Rotate90Cw => (h - 1 - sy, sx),
                ExifOrientation::Transverse => (h - 1 - sy, w - 1 - sx),
                ExifOrientation::Rotate270Cw => (sy, w - 1 - sx),
            };
            let s_idx = (sy * w + sx) * 4;
            let d_idx = (dy * dw + dx) * 4;
            dst[d_idx..d_idx + 4].copy_from_slice(&rgba[s_idx..s_idx + 4]);
        }
    }

    (dst_w, dst_h, dst)
}
