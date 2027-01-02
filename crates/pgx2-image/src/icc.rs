#![forbid(unsafe_code)]

//! Pure-Rust ICC v2/v4 Matrix-TRC and PNG `cICP`/`gAMA`/`cHRM` color-space conversion to sRGB.
//!
//! Parses RGB Matrix-TRC ICC profiles (`rXYZ`, `gXYZ`, `bXYZ`, `rTRC`, `gTRC`, `bTRC`, `wtpt`)
//! with Bradford chromatic adaptation under strict [`SecurityBudget`] limits, and converts
//! non-sRGB RGBA8 pixel buffers to sRGB in place while skipping no-op sRGB profiles with zero
//! per-pixel overhead.

use crate::header::ImageError;
use pgx2_contracts::SecurityBudget;
use std::sync::OnceLock;

/// Maximum ICC profile byte size parsed by the Matrix-TRC decoder.
pub(crate) const MAX_ICC_PROFILE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum number of tags permitted in an ICC tag table.
pub(crate) const MAX_ICC_TAG_COUNT: usize = 256;
/// Maximum number of entries permitted in an ICC `curv` 1D LUT tag.
pub(crate) const MAX_TRC_LUT_ENTRIES: usize = 65_536;

const D50_XYZ: [f64; 3] = [0.964_202_880_859_375, 1.0, 0.824_905_395_507_812_5];
const D65_XYZ: [f64; 3] = [0.950_455_927_051_671_6, 1.0, 1.089_057_750_759_878_4];

const BRADFORD_FWD: [[f64; 3]; 3] = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

const XYZ_D65_TO_SRGB: [[f64; 3]; 3] = [
    [
        3.240_969_941_904_521,
        -1.537_383_177_570_093_5,
        -0.498_610_760_293_003_3,
    ],
    [
        -0.969_243_636_280_879_8,
        1.875_967_501_507_720_6,
        0.041_555_057_407_175_61,
    ],
    [
        0.055_630_079_696_993_61,
        -0.203_976_958_888_976_57,
        1.056_971_514_242_878_6,
    ],
];

const LINEAR_TO_SRGB_LUT_LEN: usize = 8192;

static LINEAR_TO_SRGB_LUT: OnceLock<Vec<u8>> = OnceLock::new();

fn linear_to_srgb_lut() -> &'static [u8] {
    LINEAR_TO_SRGB_LUT
        .get_or_init(|| {
            let mut lut = Vec::with_capacity(LINEAR_TO_SRGB_LUT_LEN + 1);
            for i in 0..=LINEAR_TO_SRGB_LUT_LEN {
                let x = (i as f64) / (LINEAR_TO_SRGB_LUT_LEN as f64);
                let s = if x <= 0.003_130_8 {
                    x * 12.92
                } else {
                    1.055 * x.powf(1.0 / 2.4) - 0.055
                };
                lut.push((s * 255.0).round().clamp(0.0, 255.0) as u8);
            }
            lut
        })
        .as_slice()
}

#[inline]
fn srgb_u8_to_linear(v: u8) -> f64 {
    let x = (v as f64) / 255.0;
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_f32_to_srgb_u8(c: f32, lut: &[u8]) -> u8 {
    if !c.is_finite() || c <= 0.0 {
        return 0;
    }
    if c >= 1.0 {
        return 255;
    }
    if c <= 0.003_130_8 {
        return ((c * 12.92 * 255.0) + 0.5) as u8;
    }
    let idx = ((c * (LINEAR_TO_SRGB_LUT_LEN as f32)) + 0.5) as usize;
    lut[idx.min(LINEAR_TO_SRGB_LUT_LEN)]
}

/// Precomputed RGB-to-sRGB 1D-TRC + 3x3 linear matrix transform.
#[derive(Debug, Clone)]
pub(crate) struct RgbToSrgbTransform {
    r_lut: [f32; 256],
    g_lut: [f32; 256],
    b_lut: [f32; 256],
    matrix: [[f32; 3]; 3],
}

impl RgbToSrgbTransform {
    /// Builds a transform from linearizing channel LUTs and a linear RGB-to-linear-sRGB 3x3 matrix.
    /// Returns `None` when the combined transform is effectively an identity sRGB mapping.
    fn from_luts_and_matrix(
        r_lut: [f32; 256],
        g_lut: [f32; 256],
        b_lut: [f32; 256],
        matrix_f64: [[f64; 3]; 3],
    ) -> Option<Self> {
        let mut matrix = [[0.0f32; 3]; 3];
        for (dst_row, src_row) in matrix.iter_mut().zip(matrix_f64.iter()) {
            for (dst, &v) in dst_row.iter_mut().zip(src_row.iter()) {
                if !v.is_finite() {
                    return None;
                }
                *dst = v as f32;
            }
        }
        let candidate = Self {
            r_lut,
            g_lut,
            b_lut,
            matrix,
        };
        if candidate.is_identity_srgb() {
            None
        } else {
            Some(candidate)
        }
    }

    /// Returns `true` when the matrix is identity within tolerance and all three TRCs match sRGB.
    fn is_identity_srgb(&self) -> bool {
        for (r, row) in self.matrix.iter().enumerate() {
            for (c, &val) in row.iter().enumerate() {
                let expected = if r == c { 1.0f32 } else { 0.0f32 };
                if (val - expected).abs() > 0.004 {
                    return false;
                }
            }
        }
        for (i, ((&r, &g), &b)) in self
            .r_lut
            .iter()
            .zip(self.g_lut.iter())
            .zip(self.b_lut.iter())
            .enumerate()
        {
            let expected = srgb_u8_to_linear(i as u8) as f32;
            if (r - expected).abs() > 0.003
                || (g - expected).abs() > 0.003
                || (b - expected).abs() > 0.003
            {
                return false;
            }
        }
        true
    }

    /// Converts an RGBA8 pixel buffer in place from this color space to sRGB, preserving alpha.
    pub(crate) fn apply_rgba_in_place(&self, rgba: &mut [u8]) {
        let lut = linear_to_srgb_lut();
        let m00 = self.matrix[0][0];
        let m01 = self.matrix[0][1];
        let m02 = self.matrix[0][2];
        let m10 = self.matrix[1][0];
        let m11 = self.matrix[1][1];
        let m12 = self.matrix[1][2];
        let m20 = self.matrix[2][0];
        let m21 = self.matrix[2][1];
        let m22 = self.matrix[2][2];

        for px in rgba.as_chunks_mut::<4>().0 {
            let lr = self.r_lut[px[0] as usize];
            let lg = self.g_lut[px[1] as usize];
            let lb = self.b_lut[px[2] as usize];
            let sr = m00 * lr + m01 * lg + m02 * lb;
            let sg = m10 * lr + m11 * lg + m12 * lb;
            let sb = m20 * lr + m21 * lg + m22 * lb;
            px[0] = linear_f32_to_srgb_u8(sr, lut);
            px[1] = linear_f32_to_srgb_u8(sg, lut);
            px[2] = linear_f32_to_srgb_u8(sb, lut);
        }
    }
}

/// Chromaticity coordinates parsed from a PNG `cHRM` chunk (`100_000` fixed-point units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PngChrm {
    pub(crate) wx: f64,
    pub(crate) wy: f64,
    pub(crate) rx: f64,
    pub(crate) ry: f64,
    pub(crate) gx: f64,
    pub(crate) gy: f64,
    pub(crate) bx: f64,
    pub(crate) by: f64,
}

impl PngChrm {
    /// Parses a 32-byte PNG `cHRM` payload.
    pub(crate) fn from_chunk(payload: &[u8]) -> Option<Self> {
        if payload.len() != 32 {
            return None;
        }
        let rd = |off: usize| -> f64 {
            let v = u32::from_be_bytes([
                payload[off],
                payload[off + 1],
                payload[off + 2],
                payload[off + 3],
            ]);
            (v as f64) / 100_000.0
        };
        let chrm = Self {
            wx: rd(0),
            wy: rd(4),
            rx: rd(8),
            ry: rd(12),
            gx: rd(16),
            gy: rd(20),
            bx: rd(24),
            by: rd(28),
        };
        let all_valid = [
            chrm.wx, chrm.wy, chrm.rx, chrm.ry, chrm.gx, chrm.gy, chrm.bx, chrm.by,
        ]
        .iter()
        .all(|&v| v.is_finite() && v > 1e-4 && v < 1.0);
        if all_valid {
            Some(chrm)
        } else {
            None
        }
    }
}

fn mat3_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0f64; 3]; 3];
    for (out_row, a_row) in out.iter_mut().zip(a.iter()) {
        for (c, cell) in out_row.iter_mut().enumerate() {
            *cell = a_row[0] * b[0][c] + a_row[1] * b[1][c] + a_row[2] * b[2][c];
        }
    }
    out
}

fn mat3_vec(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn invert_3x3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = -(m[1][0] * m[2][2] - m[1][2] * m[2][0]);
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if !det.is_finite() || det.abs() < 1e-10 {
        return None;
    }
    let inv = 1.0 / det;
    let c10 = -(m[0][1] * m[2][2] - m[0][2] * m[2][1]);
    let c11 = m[0][0] * m[2][2] - m[0][2] * m[2][0];
    let c12 = -(m[0][0] * m[2][1] - m[0][1] * m[2][0]);
    let c20 = m[0][1] * m[1][2] - m[0][2] * m[1][1];
    let c21 = -(m[0][0] * m[1][2] - m[0][2] * m[1][0]);
    let c22 = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    Some([
        [c00 * inv, c10 * inv, c20 * inv],
        [c01 * inv, c11 * inv, c21 * inv],
        [c02 * inv, c12 * inv, c22 * inv],
    ])
}

/// Computes the 3x3 Bradford chromatic adaptation matrix from `src_white` XYZ to `dst_white` XYZ.
fn bradford_adaptation_matrix(src_white: [f64; 3], dst_white: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let inv_b = invert_3x3(BRADFORD_FWD)?;
    let src_cone = mat3_vec(BRADFORD_FWD, src_white);
    let dst_cone = mat3_vec(BRADFORD_FWD, dst_white);
    if src_cone.iter().any(|&v| !v.is_finite() || v.abs() < 1e-9) {
        return None;
    }
    let scale = [
        [dst_cone[0] / src_cone[0], 0.0, 0.0],
        [0.0, dst_cone[1] / src_cone[1], 0.0],
        [0.0, 0.0, dst_cone[2] / src_cone[2]],
    ];
    Some(mat3_mul(inv_b, mat3_mul(scale, BRADFORD_FWD)))
}

/// Computes linear RGB -> linear sRGB matrix from CIE xy primaries and white point.
fn rgb_to_srgb_matrix_from_chromaticities(chrm: PngChrm) -> Option<[[f64; 3]; 3]> {
    let pr = [chrm.rx / chrm.ry, 1.0, (1.0 - chrm.rx - chrm.ry) / chrm.ry];
    let pg = [chrm.gx / chrm.gy, 1.0, (1.0 - chrm.gx - chrm.gy) / chrm.gy];
    let pb = [chrm.bx / chrm.by, 1.0, (1.0 - chrm.bx - chrm.by) / chrm.by];
    let w = [chrm.wx / chrm.wy, 1.0, (1.0 - chrm.wx - chrm.wy) / chrm.wy];

    let prim_mat = [
        [pr[0], pg[0], pb[0]],
        [pr[1], pg[1], pb[1]],
        [pr[2], pg[2], pb[2]],
    ];
    let inv_prim = invert_3x3(prim_mat)?;
    let scales = mat3_vec(inv_prim, w);
    if scales.iter().any(|&s| !s.is_finite() || s <= 0.0) {
        return None;
    }
    let rgb_to_xyz = [
        [pr[0] * scales[0], pg[0] * scales[1], pb[0] * scales[2]],
        [pr[1] * scales[0], pg[1] * scales[1], pb[1] * scales[2]],
        [pr[2] * scales[0], pg[2] * scales[1], pb[2] * scales[2]],
    ];
    let adapt = bradford_adaptation_matrix(w, D65_XYZ)?;
    Some(mat3_mul(XYZ_D65_TO_SRGB, mat3_mul(adapt, rgb_to_xyz)))
}

fn build_srgb_input_lut() -> [f32; 256] {
    let mut lut = [0.0f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = srgb_u8_to_linear(i as u8) as f32;
    }
    lut
}

fn build_gamma_input_lut(gamma: f64) -> [f32; 256] {
    let mut lut = [0.0f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let x = (i as f64) / 255.0;
        *slot = x.powf(gamma).clamp(0.0, 1.0) as f32;
    }
    lut
}

fn read_s15_fixed16(bytes: &[u8], off: usize) -> Option<f64> {
    let slice = bytes.get(off..off + 4)?;
    let raw = i32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]);
    Some((raw as f64) / 65_536.0)
}

fn read_be_u32(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_be_u16(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn parse_xyz_tag(tag_bytes: &[u8]) -> Result<[f64; 3], ImageError> {
    if tag_bytes.len() < 20 || &tag_bytes[..4] != b"XYZ " {
        return Err(ImageError::CorruptHeader("ICC malformed XYZ tag"));
    }
    let x =
        read_s15_fixed16(tag_bytes, 8).ok_or(ImageError::CorruptHeader("ICC truncated XYZ X"))?;
    let y =
        read_s15_fixed16(tag_bytes, 12).ok_or(ImageError::CorruptHeader("ICC truncated XYZ Y"))?;
    let z =
        read_s15_fixed16(tag_bytes, 16).ok_or(ImageError::CorruptHeader("ICC truncated XYZ Z"))?;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return Err(ImageError::CorruptHeader("ICC non-finite XYZ value"));
    }
    Ok([x, y, z])
}

fn eval_para_curve(func_type: u16, p: &[f64; 7], x: f64) -> f64 {
    let g = p[0];
    let a = p[1];
    let b = p[2];
    let c = p[3];
    let d = p[4];
    let e = p[5];
    let f = p[6];
    let y = match func_type {
        0 => x.powf(g),
        1 => {
            if a.abs() < 1e-12 {
                0.0
            } else if x >= -b / a {
                (a * x + b).max(0.0).powf(g)
            } else {
                0.0
            }
        }
        2 => {
            if a.abs() < 1e-12 {
                c
            } else if x >= -b / a {
                (a * x + b).max(0.0).powf(g) + c
            } else {
                c
            }
        }
        3 => {
            if x >= d {
                (a * x + b).max(0.0).powf(g)
            } else {
                c * x
            }
        }
        4 => {
            if x >= d {
                (a * x + b).max(0.0).powf(g) + e
            } else {
                c * x + f
            }
        }
        _ => x,
    };
    if y.is_finite() {
        y.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn parse_trc_tag(tag_bytes: &[u8]) -> Result<[f32; 256], ImageError> {
    if tag_bytes.len() < 12 {
        return Err(ImageError::CorruptHeader("ICC truncated TRC tag"));
    }
    match &tag_bytes[..4] {
        b"curv" => {
            let count = read_be_u32(tag_bytes, 8)
                .ok_or(ImageError::CorruptHeader("ICC curv count"))?
                as usize;
            if count > MAX_TRC_LUT_ENTRIES {
                return Err(ImageError::CorruptHeader(
                    "ICC curv table exceeds entry limit",
                ));
            }
            let needed = count
                .checked_mul(2)
                .and_then(|n| n.checked_add(12))
                .ok_or(ImageError::CorruptHeader("ICC curv size overflow"))?;
            if needed > tag_bytes.len() {
                return Err(ImageError::UnexpectedEof("ICC curv table entries"));
            }
            if count == 0 {
                let mut lut = [0.0f32; 256];
                for (i, slot) in lut.iter_mut().enumerate() {
                    *slot = (i as f32) / 255.0;
                }
                return Ok(lut);
            }
            if count == 1 {
                let raw_g = read_be_u16(tag_bytes, 12)
                    .ok_or(ImageError::UnexpectedEof("ICC curv gamma"))?;
                let gamma = (raw_g as f64) / 256.0;
                return Ok(build_gamma_input_lut(gamma));
            }
            let mut lut = [0.0f32; 256];
            let last = (count - 1) as f64;
            for (i, slot) in lut.iter_mut().enumerate() {
                let pos = ((i as f64) / 255.0) * last;
                let idx0 = (pos.floor() as usize).min(count - 1);
                let idx1 = (idx0 + 1).min(count - 1);
                let frac = pos - (idx0 as f64);
                let v0 = read_be_u16(tag_bytes, 12 + idx0 * 2).unwrap_or(0) as f64 / 65_535.0;
                let v1 = read_be_u16(tag_bytes, 12 + idx1 * 2).unwrap_or(0) as f64 / 65_535.0;
                *slot = (v0 + (v1 - v0) * frac).clamp(0.0, 1.0) as f32;
            }
            Ok(lut)
        }
        b"para" => {
            let func_type = read_be_u16(tag_bytes, 8)
                .ok_or(ImageError::CorruptHeader("ICC para function type"))?;
            let param_count: usize = match func_type {
                0 => 1,
                1 => 3,
                2 => 4,
                3 => 5,
                4 => 7,
                _ => {
                    return Err(ImageError::UnsupportedFeature(
                        "ICC parametricCurveType function",
                    ));
                }
            };
            let needed = 12 + param_count * 4;
            if needed > tag_bytes.len() {
                return Err(ImageError::UnexpectedEof("ICC para parameters"));
            }
            let mut params = [0.0f64; 7];
            for (idx, p) in params.iter_mut().take(param_count).enumerate() {
                *p = read_s15_fixed16(tag_bytes, 12 + idx * 4)
                    .ok_or(ImageError::UnexpectedEof("ICC para parameter"))?;
            }
            let mut lut = [0.0f32; 256];
            for (i, slot) in lut.iter_mut().enumerate() {
                let x = (i as f64) / 255.0;
                *slot = eval_para_curve(func_type, &params, x) as f32;
            }
            Ok(lut)
        }
        _ => Err(ImageError::UnsupportedFeature("ICC TRC tag signature")),
    }
}

/// Parses an ICC v2/v4 RGB Matrix-TRC profile into an sRGB conversion transform under `budget`.
///
/// Returns:
/// - `Ok(Some(transform))` for valid non-sRGB RGB Matrix-TRC profiles (such as Display P3 or
///   wide-gamut RGB).
/// - `Ok(None)` for valid no-op sRGB profiles or valid non-Matrix-TRC profiles (e.g. CMYK, Lab,
///   or CLUT-only profiles).
/// - `Err(_)` fail-closed for truncated, malformed, oversized, or budget-exceeding profiles.
pub(crate) fn parse_icc_rgb_to_srgb(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<Option<RgbToSrgbTransform>, ImageError> {
    budget.validate()?;
    budget.check_entry_bytes(bytes.len())?;
    if bytes.len() > MAX_ICC_PROFILE_BYTES {
        return Err(ImageError::CorruptHeader(
            "ICC profile exceeds maximum byte limit",
        ));
    }
    if bytes.len() < 132 {
        return Err(ImageError::UnexpectedEof("ICC profile header"));
    }
    if &bytes[36..40] != b"acsp" {
        return Err(ImageError::CorruptHeader("ICC missing acsp signature"));
    }
    let declared_size =
        read_be_u32(bytes, 0).ok_or(ImageError::UnexpectedEof("ICC profile size"))? as usize;
    if declared_size < 132 || declared_size > bytes.len() {
        return Err(ImageError::UnexpectedEof("ICC profile truncated"));
    }
    let profile = &bytes[..declared_size];

    let data_cs = &profile[16..20];
    let pcs = &profile[20..24];
    let tag_count =
        read_be_u32(profile, 128).ok_or(ImageError::UnexpectedEof("ICC tag count"))? as usize;
    if tag_count > MAX_ICC_TAG_COUNT {
        return Err(ImageError::CorruptHeader(
            "ICC tag count exceeds maximum limit",
        ));
    }
    let table_end = tag_count
        .checked_mul(12)
        .and_then(|n| n.checked_add(132))
        .ok_or(ImageError::CorruptHeader("ICC tag table overflow"))?;
    if table_end > profile.len() {
        return Err(ImageError::UnexpectedEof("ICC tag table"));
    }

    if data_cs != b"RGB " || pcs != b"XYZ " {
        return Ok(None);
    }

    let mut r_xyz: Option<&[u8]> = None;
    let mut g_xyz: Option<&[u8]> = None;
    let mut b_xyz: Option<&[u8]> = None;
    let mut r_trc: Option<&[u8]> = None;
    let mut g_trc: Option<&[u8]> = None;
    let mut b_trc: Option<&[u8]> = None;
    let mut wtpt: Option<&[u8]> = None;
    let mut has_chad = false;

    for i in 0..tag_count {
        let off = 132 + i * 12;
        let sig = &profile[off..off + 4];
        let tag_off = read_be_u32(profile, off + 4)
            .ok_or(ImageError::UnexpectedEof("ICC tag offset"))? as usize;
        let tag_sz = read_be_u32(profile, off + 8)
            .ok_or(ImageError::UnexpectedEof("ICC tag size"))? as usize;
        let tag_end = tag_off
            .checked_add(tag_sz)
            .ok_or(ImageError::CorruptHeader("ICC tag range overflow"))?;
        if tag_off < 128 || tag_end > profile.len() {
            return Err(ImageError::UnexpectedEof("ICC tag payload out of bounds"));
        }
        let payload = &profile[tag_off..tag_end];
        match sig {
            b"rXYZ" => r_xyz = Some(payload),
            b"gXYZ" => g_xyz = Some(payload),
            b"bXYZ" => b_xyz = Some(payload),
            b"rTRC" => r_trc = Some(payload),
            b"gTRC" => g_trc = Some(payload),
            b"bTRC" => b_trc = Some(payload),
            b"wtpt" => wtpt = Some(payload),
            b"chad" => has_chad = true,
            _ => {}
        }
    }

    let (Some(r_xyz_b), Some(g_xyz_b), Some(b_xyz_b), Some(r_trc_b), Some(g_trc_b), Some(b_trc_b)) =
        (r_xyz, g_xyz, b_xyz, r_trc, g_trc, b_trc)
    else {
        return Ok(None);
    };

    let rx = parse_xyz_tag(r_xyz_b)?;
    let gx = parse_xyz_tag(g_xyz_b)?;
    let bx = parse_xyz_tag(b_xyz_b)?;
    let r_lut = parse_trc_tag(r_trc_b)?;
    let g_lut = parse_trc_tag(g_trc_b)?;
    let b_lut = parse_trc_tag(b_trc_b)?;

    let src_rgb_to_xyz = [
        [rx[0], gx[0], bx[0]],
        [rx[1], gx[1], bx[1]],
        [rx[2], gx[2], bx[2]],
    ];
    if invert_3x3(src_rgb_to_xyz).is_none() {
        return Err(ImageError::CorruptHeader("ICC singular RGB XYZ matrix"));
    }

    let white_sum = [
        rx[0] + gx[0] + bx[0],
        rx[1] + gx[1] + bx[1],
        rx[2] + gx[2] + bx[2],
    ];
    let dist_to_d50 = (white_sum[0] - D50_XYZ[0])
        .abs()
        .max((white_sum[1] - D50_XYZ[1]).abs())
        .max((white_sum[2] - D50_XYZ[2]).abs());

    let src_white = if has_chad || dist_to_d50 < 0.03 {
        D50_XYZ
    } else if let Some(wb) = wtpt {
        let wp = parse_xyz_tag(wb)?;
        let dist_to_wp = (white_sum[0] - wp[0])
            .abs()
            .max((white_sum[1] - wp[1]).abs())
            .max((white_sum[2] - wp[2]).abs());
        if wp[1] > 0.01 && dist_to_wp < dist_to_d50 {
            wp
        } else {
            D50_XYZ
        }
    } else {
        D50_XYZ
    };

    let adapt = bradford_adaptation_matrix(src_white, D65_XYZ).ok_or(ImageError::CorruptHeader(
        "ICC Bradford adaptation singular",
    ))?;
    let linear_to_srgb = mat3_mul(XYZ_D65_TO_SRGB, mat3_mul(adapt, src_rgb_to_xyz));

    Ok(RgbToSrgbTransform::from_luts_and_matrix(
        r_lut,
        g_lut,
        b_lut,
        linear_to_srgb,
    ))
}

/// Applies an embedded ICC Matrix-TRC profile to an RGBA8 buffer in place.
///
/// Propagates [`ImageError::Budget`] fail-closed while leaving pixels unchanged when the profile
/// is already sRGB, non-RGB/CLUT-only, or malformed auxiliary metadata.
pub(crate) fn apply_icc_profile_to_rgba(
    rgba: &mut [u8],
    profile_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(), ImageError> {
    match parse_icc_rgb_to_srgb(profile_bytes, budget) {
        Ok(Some(transform)) => {
            transform.apply_rgba_in_place(rgba);
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(ImageError::Budget(b)) => Err(ImageError::Budget(b)),
        Err(_) => Ok(()),
    }
}

fn cicp_primaries_chrm(colour_primaries: u8) -> Option<PngChrm> {
    match colour_primaries {
        1 => Some(PngChrm {
            wx: 0.3127,
            wy: 0.3290,
            rx: 0.640,
            ry: 0.330,
            gx: 0.300,
            gy: 0.600,
            bx: 0.150,
            by: 0.060,
        }),
        4 => Some(PngChrm {
            wx: 0.310,
            wy: 0.316,
            rx: 0.670,
            ry: 0.330,
            gx: 0.210,
            gy: 0.710,
            bx: 0.140,
            by: 0.080,
        }),
        5 => Some(PngChrm {
            wx: 0.3127,
            wy: 0.3290,
            rx: 0.640,
            ry: 0.330,
            gx: 0.290,
            gy: 0.600,
            bx: 0.150,
            by: 0.060,
        }),
        6 | 7 => Some(PngChrm {
            wx: 0.3127,
            wy: 0.3290,
            rx: 0.630,
            ry: 0.340,
            gx: 0.310,
            gy: 0.595,
            bx: 0.155,
            by: 0.070,
        }),
        9 => Some(PngChrm {
            wx: 0.3127,
            wy: 0.3290,
            rx: 0.708,
            ry: 0.292,
            gx: 0.170,
            gy: 0.797,
            bx: 0.131,
            by: 0.046,
        }),
        11 => Some(PngChrm {
            wx: 0.314,
            wy: 0.351,
            rx: 0.680,
            ry: 0.320,
            gx: 0.265,
            gy: 0.690,
            bx: 0.150,
            by: 0.060,
        }),
        12 => Some(PngChrm {
            wx: 0.3127,
            wy: 0.3290,
            rx: 0.680,
            ry: 0.320,
            gx: 0.265,
            gy: 0.690,
            bx: 0.150,
            by: 0.060,
        }),
        _ => None,
    }
}

fn cicp_transfer_lut(transfer_characteristics: u8) -> Option<[f32; 256]> {
    match transfer_characteristics {
        1 | 6 | 14 | 15 => {
            const BETA: f64 = 0.018_053_968_510_807;
            const ALPHA: f64 = 1.099_296_826_809_44;
            let mut lut = [0.0f32; 256];
            for (i, slot) in lut.iter_mut().enumerate() {
                let v = (i as f64) / 255.0;
                let lin = if v < 4.5 * BETA {
                    v / 4.5
                } else {
                    ((v + ALPHA - 1.0) / ALPHA).powf(1.0 / 0.45)
                };
                *slot = lin.clamp(0.0, 1.0) as f32;
            }
            Some(lut)
        }
        4 => Some(build_gamma_input_lut(2.2)),
        5 => Some(build_gamma_input_lut(2.8)),
        8 => {
            let mut lut = [0.0f32; 256];
            for (i, slot) in lut.iter_mut().enumerate() {
                *slot = (i as f32) / 255.0;
            }
            Some(lut)
        }
        13 => Some(build_srgb_input_lut()),
        _ => None,
    }
}

/// Builds an sRGB transform from ITU-T H.273 CICP primaries and transfer codes.
/// Returns `None` for standard sRGB (`primaries == 1, transfer == 13`) or unrecognized codes.
pub(crate) fn build_cicp_rgb_to_srgb(
    colour_primaries: u8,
    transfer_characteristics: u8,
) -> Option<RgbToSrgbTransform> {
    if colour_primaries == 1 && transfer_characteristics == 13 {
        return None;
    }
    let chrm = cicp_primaries_chrm(colour_primaries)?;
    let lut = cicp_transfer_lut(transfer_characteristics)?;
    let mat = rgb_to_srgb_matrix_from_chromaticities(chrm)?;
    RgbToSrgbTransform::from_luts_and_matrix(lut, lut, lut, mat)
}

/// Applies a CICP color-space conversion to an RGBA8 buffer in place when non-sRGB.
pub(crate) fn apply_cicp_to_rgba(
    rgba: &mut [u8],
    colour_primaries: u8,
    transfer_characteristics: u8,
) {
    if let Some(transform) = build_cicp_rgb_to_srgb(colour_primaries, transfer_characteristics) {
        transform.apply_rgba_in_place(rgba);
    }
}

/// Builds an sRGB transform from PNG `gAMA` (file gamma * 100_000) and/or `cHRM` chunks.
pub(crate) fn build_png_gama_chrm_to_srgb(
    gama_scaled: Option<u32>,
    chrm: Option<PngChrm>,
) -> Option<RgbToSrgbTransform> {
    if gama_scaled.is_none() && chrm.is_none() {
        return None;
    }
    let lut = match gama_scaled {
        Some(raw) if raw > 0 => {
            if (45_000..=46_000).contains(&raw) {
                build_srgb_input_lut()
            } else {
                let file_gamma = (raw as f64) / 100_000.0;
                let decode_gamma = 1.0 / file_gamma;
                if !(0.1..=10.0).contains(&decode_gamma) {
                    return None;
                }
                build_gamma_input_lut(decode_gamma)
            }
        }
        _ => build_srgb_input_lut(),
    };
    let matrix = match chrm {
        Some(c) => rgb_to_srgb_matrix_from_chromaticities(c)?,
        None => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    RgbToSrgbTransform::from_luts_and_matrix(lut, lut, lut, matrix)
}

#[cfg(test)]
pub(crate) fn build_test_matrix_trc_icc(
    r_xyz: [f64; 3],
    g_xyz: [f64; 3],
    b_xyz: [f64; 3],
    wtpt: [f64; 3],
    use_srgb_para: bool,
    gamma_u8f8: Option<u16>,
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
    let trc = if use_srgb_para {
        let mut v = Vec::with_capacity(32);
        v.extend_from_slice(b"para");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&3u16.to_be_bytes());
        v.extend_from_slice(&0u16.to_be_bytes());
        v.extend_from_slice(&enc_s15f16(2.4));
        v.extend_from_slice(&enc_s15f16(1.0 / 1.055));
        v.extend_from_slice(&enc_s15f16(0.055 / 1.055));
        v.extend_from_slice(&enc_s15f16(1.0 / 12.92));
        v.extend_from_slice(&enc_s15f16(0.040_45));
        v
    } else if let Some(g88) = gamma_u8f8 {
        let mut v = Vec::with_capacity(14);
        v.extend_from_slice(b"curv");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&1u32.to_be_bytes());
        v.extend_from_slice(&g88.to_be_bytes());
        v
    } else {
        let mut v = Vec::with_capacity(12);
        v.extend_from_slice(b"curv");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&0u32.to_be_bytes());
        v
    };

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
    out[68..72].copy_from_slice(&enc_s15f16(D50_XYZ[0]));
    out[72..76].copy_from_slice(&enc_s15f16(D50_XYZ[1]));
    out[76..80].copy_from_slice(&enc_s15f16(D50_XYZ[2]));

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

#[cfg(test)]
pub(crate) fn build_test_display_p3_icc() -> Vec<u8> {
    build_test_matrix_trc_icc(
        [0.515_12, 0.241_20, -0.001_05],
        [0.291_98, 0.692_25, 0.041_89],
        [0.157_10, 0.066_57, 0.784_07],
        [0.950_45, 1.0, 1.089_05],
        true,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_icc_profile_is_detected_as_noop() {
        let budget = SecurityBudget::strict_default();
        let srgb_icc = build_test_matrix_trc_icc(
            [0.436_07, 0.222_50, 0.013_93],
            [0.385_06, 0.716_87, 0.097_10],
            [0.143_07, 0.060_62, 0.714_17],
            [0.950_45, 1.0, 1.089_05],
            true,
            None,
        );
        let parsed = parse_icc_rgb_to_srgb(&srgb_icc, &budget).unwrap();
        assert!(parsed.is_none(), "sRGB profile should be skipped as no-op");
    }

    #[test]
    fn display_p3_icc_converts_saturated_channels_accurately() {
        let budget = SecurityBudget::strict_default();
        let p3_icc = build_test_display_p3_icc();
        let xform = parse_icc_rgb_to_srgb(&p3_icc, &budget)
            .unwrap()
            .expect("Display P3 must produce non-identity transform");

        let mut rgba = vec![
            180, 100, 50, 200, 255, 255, 255, 255, 0, 0, 0, 128, 128, 128, 128, 255,
        ];
        xform.apply_rgba_in_place(&mut rgba);

        assert!(
            rgba[0] > 180,
            "P3 warm red should expand in sRGB: got {}",
            rgba[0]
        );
        assert!(
            rgba[1] < 100,
            "P3 green crosstalk should reduce G: got {}",
            rgba[1]
        );
        assert_eq!(rgba[3], 200, "alpha must be preserved");
        assert_eq!(&rgba[4..8], &[255, 255, 255, 255], "white must stay white");
        assert_eq!(&rgba[8..12], &[0, 0, 0, 128], "black must stay black");
        assert!(
            (rgba[12] as i32 - 128).abs() <= 1
                && (rgba[13] as i32 - 128).abs() <= 1
                && (rgba[14] as i32 - 128).abs() <= 1,
            "neutral gray must stay neutral: {:?}",
            &rgba[12..16]
        );
    }

    #[test]
    fn wide_gamut_gamma22_icc_profile_converts_to_srgb() {
        let budget = SecurityBudget::strict_default();
        let adobe98_icc = build_test_matrix_trc_icc(
            [0.609_74, 0.311_11, 0.019_47],
            [0.205_28, 0.625_67, 0.060_87],
            [0.149_19, 0.063_22, 0.744_57],
            [0.950_45, 1.0, 1.089_05],
            false,
            Some(563),
        );
        let xform = parse_icc_rgb_to_srgb(&adobe98_icc, &budget)
            .unwrap()
            .expect("wide-gamut gamma 2.2 profile must produce transform");

        let mut rgba = vec![50, 200, 60, 255];
        xform.apply_rgba_in_place(&mut rgba);
        assert!(
            rgba[0] < 50,
            "wide-gamut green pulls red lower: {}",
            rgba[0]
        );
        assert!(rgba[1] >= 198, "wide-gamut green stays bright: {}", rgba[1]);
        assert_eq!(rgba[3], 255);
    }

    #[test]
    fn cicp_and_png_gama_chrm_conversions_match_expected_behavior() {
        assert!(build_cicp_rgb_to_srgb(1, 13).is_none());
        let p3 = build_cicp_rgb_to_srgb(12, 13).expect("CICP P3");
        let mut px = [180, 100, 50, 255];
        p3.apply_rgba_in_place(&mut px);
        assert!(px[0] > 180 && px[1] < 100 && px[3] == 255);

        let linear_xform = build_png_gama_chrm_to_srgb(Some(100_000), None).expect("linear gAMA");
        let mut gray = [128, 128, 128, 255];
        linear_xform.apply_rgba_in_place(&mut gray);
        assert!(gray[0] > 180, "linear 0.5 -> sRGB ~188, got {}", gray[0]);

        assert!(build_png_gama_chrm_to_srgb(Some(45_455), None).is_none());
    }

    #[test]
    fn malformed_truncated_and_bomb_icc_profiles_fail_closed() {
        let budget = SecurityBudget::strict_default();

        assert!(matches!(
            parse_icc_rgb_to_srgb(&[0u8; 32], &budget),
            Err(ImageError::UnexpectedEof(_))
        ));

        let mut bad_sig = vec![0u8; 160];
        bad_sig[0..4].copy_from_slice(&160u32.to_be_bytes());
        assert!(matches!(
            parse_icc_rgb_to_srgb(&bad_sig, &budget),
            Err(ImageError::CorruptHeader(_))
        ));

        let mut tag_bomb = vec![0u8; 256];
        tag_bomb[0..4].copy_from_slice(&256u32.to_be_bytes());
        tag_bomb[16..20].copy_from_slice(b"RGB ");
        tag_bomb[20..24].copy_from_slice(b"XYZ ");
        tag_bomb[36..40].copy_from_slice(b"acsp");
        tag_bomb[128..132].copy_from_slice(&100_000u32.to_be_bytes());
        assert!(matches!(
            parse_icc_rgb_to_srgb(&tag_bomb, &budget),
            Err(ImageError::CorruptHeader(_))
        ));

        let mut curv_bomb = build_test_display_p3_icc();
        let trc_pos = curv_bomb.windows(4).position(|w| w == b"para").unwrap();
        curv_bomb[trc_pos..trc_pos + 4].copy_from_slice(b"curv");
        curv_bomb[trc_pos + 8..trc_pos + 12].copy_from_slice(&1_000_000u32.to_be_bytes());
        assert!(matches!(
            parse_icc_rgb_to_srgb(&curv_bomb, &budget),
            Err(ImageError::CorruptHeader(_))
        ));

        let p3 = build_test_display_p3_icc();
        let tiny_budget = SecurityBudget::strict_default().with_max_entry_bytes(64);
        assert!(matches!(
            parse_icc_rgb_to_srgb(&p3, &tiny_budget),
            Err(ImageError::Budget(_))
        ));
    }
}
