#![forbid(unsafe_code)]

use crate::subpixel_edge::{
    accumulate_analytic_deltas, analytic_winding_to_alpha_u8, dilate_coverage_row_horizontal,
    rasterize_path_coverage_analytic, smooth_coverage_row_symmetric, IntRectPx, PixelCoverageMask,
    RasterError, RasterPath2D, RasterVerbPx,
};
use pgx2_contracts::{Affine2DQ26, SecurityBudget};
use pgx2_drawable::{
    ColorRgba8, DashPattern, DrawableFill, DrawableStroke, DropShadowSpec, ExtendedBlendMode,
    FillRule, GradientStop, ImageFillTechnique, LineCap, LineJoin, PointF32, RectF32,
    ReflectionSpec, ShadowDetails, ShadowKind,
};
use pgx2_image::{PhysicalDpi, RasterImage};
use std::f32::consts::{PI, TAU};

#[inline]
pub const fn div255_u32(v: u32) -> u8 {
    let t = v + 128;
    ((t + (t >> 8)) >> 8) as u8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    #[default]
    SrcOver,
    Src,
    Multiply,
    Screen,
    Darken,
    Lighten,
    Overlay,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    /// Converts a drawable [`ExtendedBlendMode`] into the rasterizer [`BlendMode`].
    #[inline]
    pub(crate) const fn from_extended(mode: ExtendedBlendMode) -> Self {
        match mode {
            ExtendedBlendMode::Normal => Self::SrcOver,
            ExtendedBlendMode::Multiply => Self::Multiply,
            ExtendedBlendMode::Screen => Self::Screen,
            ExtendedBlendMode::Overlay => Self::Overlay,
            ExtendedBlendMode::Darken => Self::Darken,
            ExtendedBlendMode::Lighten => Self::Lighten,
            ExtendedBlendMode::ColorDodge => Self::ColorDodge,
            ExtendedBlendMode::ColorBurn => Self::ColorBurn,
            ExtendedBlendMode::HardLight => Self::HardLight,
            ExtendedBlendMode::SoftLight => Self::SoftLight,
            ExtendedBlendMode::Difference => Self::Difference,
            ExtendedBlendMode::Exclusion => Self::Exclusion,
            ExtendedBlendMode::Hue => Self::Hue,
            ExtendedBlendMode::Saturation => Self::Saturation,
            ExtendedBlendMode::Color => Self::Color,
            ExtendedBlendMode::Luminosity => Self::Luminosity,
        }
    }

    #[inline]
    const fn to_extended(self) -> Option<ExtendedBlendMode> {
        match self {
            Self::SrcOver => Some(ExtendedBlendMode::Normal),
            Self::Src => None,
            Self::Multiply => Some(ExtendedBlendMode::Multiply),
            Self::Screen => Some(ExtendedBlendMode::Screen),
            Self::Overlay => Some(ExtendedBlendMode::Overlay),
            Self::Darken => Some(ExtendedBlendMode::Darken),
            Self::Lighten => Some(ExtendedBlendMode::Lighten),
            Self::ColorDodge => Some(ExtendedBlendMode::ColorDodge),
            Self::ColorBurn => Some(ExtendedBlendMode::ColorBurn),
            Self::HardLight => Some(ExtendedBlendMode::HardLight),
            Self::SoftLight => Some(ExtendedBlendMode::SoftLight),
            Self::Difference => Some(ExtendedBlendMode::Difference),
            Self::Exclusion => Some(ExtendedBlendMode::Exclusion),
            Self::Hue => Some(ExtendedBlendMode::Hue),
            Self::Saturation => Some(ExtendedBlendMode::Saturation),
            Self::Color => Some(ExtendedBlendMode::Color),
            Self::Luminosity => Some(ExtendedBlendMode::Luminosity),
        }
    }
}

#[derive(Debug, Clone)]
pub enum PaintShader {
    Solid(ColorRgba8),
    LinearGradient256 {
        x0: f32,
        y0: f32,
        dx: f32,
        dy: f32,
        inv_len_sq: f32,
        lut: Box<[[u8; 4]; 256]>,
    },
    RadialGradient256 {
        cx: f32,
        cy: f32,
        fx: f32,
        fy: f32,
        radius: f32,
        lut: Box<[[u8; 4]; 256]>,
    },
}

impl PaintShader {
    #[inline]
    pub fn solid(c: ColorRgba8) -> Self {
        Self::Solid(c)
    }

    pub fn build_gradient_lut(stops: &[GradientStop], opacity: f32) -> Box<[[u8; 4]; 256]> {
        let mut lut = Box::new([[0u8; 4]; 256]);
        let op = opacity.clamp(0.0, 1.0);
        if stops.is_empty() {
            let a = (255.0 * op).round() as u8;
            for entry in lut.iter_mut() {
                *entry = [224, 242, 254, a];
            }
            return lut;
        }
        let mut sorted = stops.to_vec();
        sorted.sort_by(|a, b| a.fraction.total_cmp(&b.fraction));
        if sorted.len() == 1 {
            let c = sorted[0].color;
            let a = ((c.a as f32) * op).round().clamp(0.0, 255.0) as u8;
            for entry in lut.iter_mut() {
                *entry = [c.r, c.g, c.b, a];
            }
            return lut;
        }

        for i in 0..256usize {
            let t = (i as f32) / 255.0;
            let color = if t <= sorted[0].fraction {
                sorted[0].color
            } else if t >= sorted[sorted.len() - 1].fraction {
                sorted[sorted.len() - 1].color
            } else {
                let mut seg = 0usize;
                for s_idx in 0..(sorted.len() - 1) {
                    if t >= sorted[s_idx].fraction && t <= sorted[s_idx + 1].fraction {
                        seg = s_idx;
                        break;
                    }
                }
                let s0 = sorted[seg];
                let s1 = sorted[seg + 1];
                let span = (s1.fraction - s0.fraction).max(1.0e-6);
                let mut local = ((t - s0.fraction) / span).clamp(0.0, 1.0);
                let infl = s0.inflection.clamp(0.05, 0.95);
                if (infl - 0.5).abs() > 0.01 && local > 0.0 && local < 1.0 {
                    let gamma = (-std::f32::consts::LN_2) / infl.ln();
                    local = local.powf(gamma.clamp(0.15, 6.5));
                }
                s0.color.lerp(s1.color, local)
            };
            let a = ((color.a as f32) * op).round().clamp(0.0, 255.0) as u8;
            lut[i] = [color.r, color.g, color.b, a];
        }
        lut
    }

    /// Builds a linear gradient shader directly from explicit start and end coordinates in pixels.
    pub(crate) fn linear_from_points(
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stops: &[GradientStop],
        opacity: f32,
    ) -> Self {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = (dx * dx + dy * dy).max(1.0e-6);
        Self::LinearGradient256 {
            x0,
            y0,
            dx,
            dy,
            inv_len_sq: 1.0 / len_sq,
            lut: Self::build_gradient_lut(stops, opacity),
        }
    }

    pub fn linear_in_rect(
        rect_px: RectF32,
        angle_deg: f32,
        stops: &[GradientStop],
        opacity: f32,
    ) -> Self {
        let rad = angle_deg.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let cx = 0.5 * (rect_px.min_x + rect_px.max_x);
        let cy = 0.5 * (rect_px.min_y + rect_px.max_y);
        let hw = 0.5 * rect_px.width().max(1.0);
        let hh = 0.5 * rect_px.height().max(1.0);
        let reach = hw * cos_a.abs() + hh * sin_a.abs();
        let x0 = cx - cos_a * reach;
        let y0 = cy - sin_a * reach;
        let x1 = cx + cos_a * reach;
        let y1 = cy + sin_a * reach;
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = (dx * dx + dy * dy).max(1.0e-6);
        Self::LinearGradient256 {
            x0,
            y0,
            dx,
            dy,
            inv_len_sq: 1.0 / len_sq,
            lut: Self::build_gradient_lut(stops, opacity),
        }
    }

    pub fn radial_in_rect(
        rect_px: RectF32,
        center_norm: PointF32,
        focal_norm: PointF32,
        radius_scale: f32,
        stops: &[GradientStop],
        opacity: f32,
    ) -> Self {
        let w = rect_px.width().max(1.0);
        let h = rect_px.height().max(1.0);
        let cx = rect_px.min_x + center_norm.x * w;
        let cy = rect_px.min_y + center_norm.y * h;
        let fx = rect_px.min_x + focal_norm.x * w;
        let fy = rect_px.min_y + focal_norm.y * h;
        let radius = (w.hypot(h) * radius_scale.max(0.05)).max(1.0);
        Self::RadialGradient256 {
            cx,
            cy,
            fx,
            fy,
            radius,
            lut: Self::build_gradient_lut(stops, opacity),
        }
    }

    pub fn from_drawable_fill(
        fill: &DrawableFill,
        rect_px: RectF32,
        extra_opacity: f32,
    ) -> Option<Self> {
        let op = extra_opacity.clamp(0.0, 1.0);
        match fill {
            DrawableFill::None => None,
            DrawableFill::Solid(c) => {
                let a = ((c.a as f32) * op).round().clamp(0.0, 255.0) as u8;
                Some(Self::Solid(c.with_alpha(a)))
            }
            DrawableFill::LinearGradient {
                angle_deg,
                stops,
                opacity,
            } => Some(Self::linear_in_rect(
                rect_px,
                *angle_deg,
                stops,
                (*opacity) * op,
            )),
            DrawableFill::RadialGradient {
                center_norm,
                focal_norm,
                radius_scale,
                stops,
                opacity,
            } => Some(Self::radial_in_rect(
                rect_px,
                *center_norm,
                *focal_norm,
                *radius_scale,
                stops,
                (*opacity) * op,
            )),
            DrawableFill::ImageFill { tint, .. } => {
                let c = tint.unwrap_or(ColorRgba8::rgb(241, 245, 249));
                let a = ((c.a as f32) * op).round().clamp(0.0, 255.0) as u8;
                Some(Self::Solid(c.with_alpha(a)))
            }
        }
    }

    #[inline]
    pub fn sample_rgba(&self, px_x: f32, px_y: f32) -> [u8; 4] {
        match self {
            Self::Solid(c) => [c.r, c.g, c.b, c.a],
            Self::LinearGradient256 {
                x0,
                y0,
                dx,
                dy,
                inv_len_sq,
                lut,
            } => {
                let t =
                    (((px_x - *x0) * (*dx) + (px_y - *y0) * (*dy)) * (*inv_len_sq)).clamp(0.0, 1.0);
                let idx = (t * 255.0 + 0.5) as usize;
                lut[idx.min(255)]
            }
            Self::RadialGradient256 {
                cx,
                cy,
                fx,
                fy,
                radius,
                lut,
            } => {
                let r = (*radius).max(1.0e-4);
                let mut fpx = *fx;
                let mut fpy = *fy;
                let mut dx = *cx - fpx;
                let mut dy = *cy - fpy;
                let dist_fc_sq = dx * dx + dy * dy;
                let t = if dist_fc_sq <= 1.0e-8 {
                    let px = px_x - *cx;
                    let py = px_y - *cy;
                    ((px * px + py * py).sqrt() / r).clamp(0.0, 1.0)
                } else {
                    let max_fc = r * 0.995;
                    if dist_fc_sq > max_fc * max_fc {
                        let dist_fc = dist_fc_sq.sqrt();
                        let scale = max_fc / dist_fc;
                        dx *= scale;
                        dy *= scale;
                        fpx = *cx - dx;
                        fpy = *cy - dy;
                    }
                    let px = px_x - fpx;
                    let py = px_y - fpy;
                    let neg_a = (r * r - (dx * dx + dy * dy)).max(1.0e-6);
                    let hb = -(px * dx + py * dy);
                    let c_q = px * px + py * py;
                    let disc = (hb * hb + neg_a * c_q).max(0.0);
                    ((hb + disc.sqrt()) / neg_a).clamp(0.0, 1.0)
                };
                let idx = (t * 255.0 + 0.5) as usize;
                lut[idx.min(255)]
            }
        }
    }
}

/// Static 256-entry forward C1 piecewise gamma LUT (gamma 1.80 with sRGB-style linear dark toe,
/// `a = 0.120`) mapping encoded sRGB bytes to 12-bit linear light.
const TEXT_GAMMA_FWD_LUT: [u16; 256] = [
    0, 8, 17, 25, 33, 41, 50, 58, 66, 74, 83, 91, 99, 108, 116, 124, 132, 141, 149, 157, 165, 174,
    182, 190, 198, 207, 215, 223, 232, 240, 248, 256, 265, 273, 281, 289, 298, 306, 314, 323, 331,
    339, 348, 357, 365, 374, 383, 392, 401, 411, 420, 429, 439, 449, 458, 468, 478, 488, 498, 508,
    518, 529, 539, 550, 560, 571, 582, 593, 604, 615, 626, 637, 649, 660, 672, 683, 695, 707, 718,
    730, 742, 755, 767, 779, 791, 804, 816, 829, 842, 855, 868, 881, 894, 907, 920, 933, 947, 960,
    974, 988, 1001, 1015, 1029, 1043, 1057, 1071, 1086, 1100, 1114, 1129, 1144, 1158, 1173, 1188,
    1203, 1218, 1233, 1248, 1263, 1279, 1294, 1310, 1325, 1341, 1357, 1372, 1388, 1404, 1420, 1437,
    1453, 1469, 1486, 1502, 1519, 1535, 1552, 1569, 1586, 1603, 1620, 1637, 1654, 1671, 1689, 1706,
    1724, 1741, 1759, 1777, 1795, 1813, 1831, 1849, 1867, 1885, 1903, 1922, 1940, 1959, 1977, 1996,
    2015, 2034, 2053, 2072, 2091, 2110, 2129, 2149, 2168, 2188, 2207, 2227, 2247, 2266, 2286, 2306,
    2326, 2346, 2367, 2387, 2407, 2428, 2448, 2469, 2489, 2510, 2531, 2552, 2573, 2594, 2615, 2636,
    2657, 2679, 2700, 2721, 2743, 2765, 2786, 2808, 2830, 2852, 2874, 2896, 2918, 2940, 2963, 2985,
    3008, 3030, 3053, 3075, 3098, 3121, 3144, 3167, 3190, 3213, 3236, 3260, 3283, 3306, 3330, 3354,
    3377, 3401, 3425, 3449, 3473, 3497, 3521, 3545, 3569, 3593, 3618, 3642, 3667, 3691, 3716, 3741,
    3766, 3791, 3815, 3841, 3866, 3891, 3916, 3941, 3967, 3992, 4018, 4044, 4069, 4095,
];

/// Builds the exact compile-time inverse LUT from the 256-entry forward gamma table.
const fn build_inv_gamma_lut(fwd: &[u16; 256]) -> [u8; 4096] {
    let mut inv = [0u8; 4096];
    let mut l = 1usize;
    let mut v = 0usize;
    while l < 4096 {
        while v < 255 {
            let cur = fwd[v] as usize;
            let next = fwd[v + 1] as usize;
            if cur == next {
                if l > cur {
                    v += 1;
                } else {
                    break;
                }
            } else {
                let mid = (cur + next + 1) >> 1;
                if l >= mid {
                    v += 1;
                } else {
                    break;
                }
            }
        }
        inv[l] = v as u8;
        l += 1;
    }
    inv
}

/// Compile-time inverse LUT mapping 12-bit linear light back to encoded 8-bit sRGB.
const TEXT_GAMMA_INV_LUT: [u8; 4096] = build_inv_gamma_lut(&TEXT_GAMMA_FWD_LUT);

/// Builds a compile-time 256-entry stem-darkening contrast LUT
/// (`a_eff = a * (1 + k) / (1 + k * a)` with `k = k_q8 / 256.0`),
/// paired with piecewise gamma 1.80 blending.
const fn build_stem_darken_lut(k_q8: u32) -> [u8; 256] {
    let mut lut = [0u8; 256];
    let mut i = 1u32;
    while i < 256 {
        let num = i * (256 + k_q8) * 255;
        let den = 256 * 255 + k_q8 * i;
        let v = (num + (den >> 1)) / den;
        lut[i as usize] = if v > 255 { 255 } else { v as u8 };
        i += 1;
    }
    lut
}

/// Static 256-entry stem-darkening contrast LUT (`k = 474 / 256 ≈ 1.85`).
const TEXT_STEM_DARKEN_LUT: [u8; 256] = build_stem_darken_lut(474);

/// Blends an antialiased foreground sample onto an RGBA8 pixel in gamma-calibrated linear light,
/// applying foreground-vs-background contrast-weighted stem darkening scaled by `stem_scale`.
#[inline]
pub(crate) fn blend_pixel_gamma_rgba8(
    dst: &mut [u8],
    src: [u8; 4],
    cov_alpha: u8,
    mode: BlendMode,
    stem_scale: u8,
) {
    if cov_alpha == 0 || src[3] == 0 {
        return;
    }
    if mode != BlendMode::SrcOver || dst[3] != 255 {
        blend_pixel_rgba8(dst, src, cov_alpha, mode);
        return;
    }
    let src_luma =
        (77u32 * (src[0] as u32) + 150u32 * (src[1] as u32) + 29u32 * (src[2] as u32)) >> 8;
    let dst_luma =
        (77u32 * (dst[0] as u32) + 150u32 * (dst[1] as u32) + 29u32 * (dst[2] as u32)) >> 8;
    let eff_cov = if stem_scale > 0 && dst_luma > src_luma && cov_alpha < 255 {
        let dark_cov = TEXT_STEM_DARKEN_LUT[cov_alpha as usize] as u32;
        let base_cov = cov_alpha as u32;
        let contrast = dst_luma - src_luma;
        let eff_contrast = ((contrast * (510 - contrast) + 127) / 255).min(255);
        let weight = (eff_contrast * (stem_scale as u32) + 127) / 255;
        let keep = 255 - weight;
        ((base_cov * keep + dark_cov * weight + 127) / 255).min(255) as u8
    } else {
        cov_alpha
    };
    let sa = div255_u32((src[3] as u32) * (eff_cov as u32));
    if sa == 0 {
        return;
    }
    if sa == 255 {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
        dst[3] = 255;
        return;
    }

    let sa_u = sa as u32;
    let inv_sa = 255 - sa_u;
    let sr_l = TEXT_GAMMA_FWD_LUT[src[0] as usize] as u32;
    let sg_l = TEXT_GAMMA_FWD_LUT[src[1] as usize] as u32;
    let sb_l = TEXT_GAMMA_FWD_LUT[src[2] as usize] as u32;
    let dr_l = TEXT_GAMMA_FWD_LUT[dst[0] as usize] as u32;
    let dg_l = TEXT_GAMMA_FWD_LUT[dst[1] as usize] as u32;
    let db_l = TEXT_GAMMA_FWD_LUT[dst[2] as usize] as u32;

    let out_r_l = ((sr_l * sa_u + dr_l * inv_sa + 127) / 255).min(4095) as usize;
    let out_g_l = ((sg_l * sa_u + dg_l * inv_sa + 127) / 255).min(4095) as usize;
    let out_b_l = ((sb_l * sa_u + db_l * inv_sa + 127) / 255).min(4095) as usize;

    dst[0] = TEXT_GAMMA_INV_LUT[out_r_l];
    dst[1] = TEXT_GAMMA_INV_LUT[out_g_l];
    dst[2] = TEXT_GAMMA_INV_LUT[out_b_l];
    dst[3] = 255;
}

#[inline]
pub fn blend_pixel_rgba8(dst: &mut [u8], src: [u8; 4], cov_alpha: u8, mode: BlendMode) {
    if cov_alpha == 0 || src[3] == 0 {
        return;
    }
    let sa = div255_u32((src[3] as u32) * (cov_alpha as u32));
    if sa == 0 {
        return;
    }
    if mode == BlendMode::Src {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
        dst[3] = sa;
        return;
    }
    if mode == BlendMode::SrcOver && sa == 255 {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
        dst[3] = 255;
        return;
    }

    let da = dst[3];
    if da == 0 {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
        dst[3] = sa;
        return;
    }

    if !matches!(
        mode,
        BlendMode::SrcOver
            | BlendMode::Src
            | BlendMode::Multiply
            | BlendMode::Screen
            | BlendMode::Darken
            | BlendMode::Lighten
    ) {
        if let Some(ext) = mode.to_extended() {
            let res = ext.blend_rgba8_pixel(
                [dst[0], dst[1], dst[2], dst[3]],
                [src[0], src[1], src[2], sa],
            );
            dst[0] = res[0];
            dst[1] = res[1];
            dst[2] = res[2];
            dst[3] = res[3];
            return;
        }
    }

    let sr_u = src[0] as u32;
    let sg_u = src[1] as u32;
    let sb_u = src[2] as u32;
    let dr_u = dst[0] as u32;
    let dg_u = dst[1] as u32;
    let db_u = dst[2] as u32;

    let (mr, mg, mb) = match mode {
        BlendMode::SrcOver | BlendMode::Src => (sr_u, sg_u, sb_u),
        BlendMode::Multiply => (
            div255_u32(sr_u * dr_u) as u32,
            div255_u32(sg_u * dg_u) as u32,
            div255_u32(sb_u * db_u) as u32,
        ),
        BlendMode::Screen => (
            255 - (div255_u32((255 - sr_u) * (255 - dr_u)) as u32),
            255 - (div255_u32((255 - sg_u) * (255 - dg_u)) as u32),
            255 - (div255_u32((255 - sb_u) * (255 - db_u)) as u32),
        ),
        BlendMode::Darken => (sr_u.min(dr_u), sg_u.min(dg_u), sb_u.min(db_u)),
        BlendMode::Lighten => (sr_u.max(dr_u), sg_u.max(dg_u), sb_u.max(db_u)),
        _ => (sr_u, sg_u, sb_u),
    };

    let sa_u = sa as u32;
    let da_u = da as u32;
    let inv_sa = 255 - sa_u;

    let out_a = sa_u + (div255_u32(da_u * inv_sa) as u32);
    if out_a == 0 {
        dst[0] = 0;
        dst[1] = 0;
        dst[2] = 0;
        dst[3] = 0;
        return;
    }

    let premul_r = mr * sa_u + (div255_u32(dr_u * da_u) as u32) * inv_sa;
    let premul_g = mg * sa_u + (div255_u32(dg_u * da_u) as u32) * inv_sa;
    let premul_b = mb * sa_u + (div255_u32(db_u * da_u) as u32) * inv_sa;

    let denom = out_a.max(1);
    let half = denom >> 1;
    dst[0] = ((premul_r + half) / denom).min(255) as u8;
    dst[1] = ((premul_g + half) / denom).min(255) as u8;
    dst[2] = ((premul_b + half) / denom).min(255) as u8;
    dst[3] = out_a.min(255) as u8;
}

#[derive(Debug, Clone)]
pub struct StrokeStylePx {
    pub width_px: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    pub dash_segments_px: Vec<f32>,
    pub(crate) dash_phase_px: f32,
}

impl StrokeStylePx {
    pub fn solid(width_px: f32) -> Self {
        Self {
            width_px: width_px.max(0.5),
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash_segments_px: Vec::new(),
            dash_phase_px: 0.0,
        }
    }

    pub fn from_drawable_stroke(st: &DrawableStroke, pt_to_px: f32) -> Self {
        Self::from_drawable_stroke_with_phase(st, 0.0, 0.0, pt_to_px)
    }

    /// Converts a [`DrawableStroke`] into pixel units while preserving dash phase, pattern
    /// offset distance, and zero/dot dash lengths for round/square dotted strokes.
    pub(crate) fn from_drawable_stroke_with_phase(
        st: &DrawableStroke,
        dash_phase_pt: f32,
        pattern_offset_pt: f32,
        pt_to_px: f32,
    ) -> Self {
        let width_px = (st.width_pt * pt_to_px).max(0.65);
        let dash_pt = st.dash.resolve_segments_pt(st.width_pt);
        let dash_segments_px = dash_pt
            .into_iter()
            .map(|d| {
                if d.is_finite() && d >= 0.0 {
                    d * pt_to_px
                } else {
                    0.0
                }
            })
            .collect();
        let combined_phase = if dash_phase_pt.is_finite() {
            dash_phase_pt
        } else {
            0.0
        } + if pattern_offset_pt.is_finite() {
            pattern_offset_pt
        } else {
            0.0
        };
        let _ = DashPattern::Solid;
        Self {
            width_px,
            cap: st.cap,
            join: st.join,
            miter_limit: st.miter_limit.max(1.0),
            dash_segments_px,
            dash_phase_px: combined_phase * pt_to_px,
        }
    }
}

pub fn expand_stroke_to_path_px(
    src: &RasterPath2D,
    style: &StrokeStylePx,
    budget: &SecurityBudget,
) -> Result<RasterPath2D, RasterError> {
    budget.validate()?;
    if src.is_empty() || style.width_px <= 1.0e-4 {
        return Ok(RasterPath2D::new());
    }

    let polylines = extract_subpath_polylines(src, 0.2, budget)?;
    let half_w = 0.5 * style.width_px.max(0.5);
    let mut out = RasterPath2D::with_capacity(polylines.len() * 16);

    for (pts, closed) in polylines {
        if pts.len() < 2 {
            continue;
        }
        if style.dash_segments_px.len() >= 2 {
            let dashed_runs = slice_polyline_by_dashes(
                &pts,
                closed,
                &style.dash_segments_px,
                style.dash_phase_px,
                style.cap,
                budget,
            )?;
            for run in dashed_runs {
                if run.len() >= 2 {
                    stroke_single_polyline(&run, false, half_w, style, &mut out);
                }
            }
        } else {
            stroke_single_polyline(&pts, closed, half_w, style, &mut out);
        }
    }
    Ok(out)
}

fn extract_subpath_polylines(
    path: &RasterPath2D,
    tol_px: f32,
    budget: &SecurityBudget,
) -> Result<Vec<(Vec<PointF32>, bool)>, RasterError> {
    let mut result: Vec<(Vec<PointF32>, bool)> = Vec::new();
    let mut cur_pts: Vec<PointF32> = Vec::new();
    let mut cur = PointF32::ZERO;
    let mut start = PointF32::ZERO;

    for &v in &path.verbs {
        match v {
            RasterVerbPx::MoveTo(x, y) => {
                if cur_pts.len() >= 2 {
                    result.push((std::mem::take(&mut cur_pts), false));
                } else {
                    cur_pts.clear();
                }
                cur = PointF32::new(x, y);
                start = cur;
                cur_pts.push(cur);
            }
            RasterVerbPx::LineTo(x, y) => {
                let p = PointF32::new(x, y);
                if cur_pts.is_empty() {
                    start = cur;
                    cur_pts.push(cur);
                }
                if cur_pts.last().is_none_or(|last| last.dist_sq(p) > 1.0e-6) {
                    budget.check_raster_path_segments(cur_pts.len() + 1)?;
                    cur_pts.push(p);
                }
                cur = p;
            }
            RasterVerbPx::QuadTo(cx, cy, x, y) => {
                if cur_pts.is_empty() {
                    start = cur;
                    cur_pts.push(cur);
                }
                let mut tmp = RasterPath2D::with_capacity(2);
                tmp.move_to(cur.x, cur.y).quad_to(cx, cy, x, y);
                let segs = tmp.flatten_segments_px(tol_px, false, budget)?;
                for &(_, _, sx1, sy1) in &segs {
                    let pt = PointF32::new(sx1, sy1);
                    if cur_pts.last().is_none_or(|last| last.dist_sq(pt) > 1.0e-6) {
                        cur_pts.push(pt);
                    }
                }
                cur = PointF32::new(x, y);
            }
            RasterVerbPx::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                if cur_pts.is_empty() {
                    start = cur;
                    cur_pts.push(cur);
                }
                let mut tmp = RasterPath2D::with_capacity(2);
                tmp.move_to(cur.x, cur.y).cubic_to(c1x, c1y, c2x, c2y, x, y);
                let segs = tmp.flatten_segments_px(tol_px, false, budget)?;
                for &(_, _, sx1, sy1) in &segs {
                    let pt = PointF32::new(sx1, sy1);
                    if cur_pts.last().is_none_or(|last| last.dist_sq(pt) > 1.0e-6) {
                        cur_pts.push(pt);
                    }
                }
                cur = PointF32::new(x, y);
            }
            RasterVerbPx::Close => {
                if cur_pts.len() >= 2 {
                    if let Some(last) = cur_pts.last() {
                        if last.dist_sq(start) <= 1.0e-5 && cur_pts.len() > 2 {
                            cur_pts.pop();
                        }
                    }
                    result.push((std::mem::take(&mut cur_pts), true));
                } else {
                    cur_pts.clear();
                }
                cur = start;
            }
        }
    }
    if cur_pts.len() >= 2 {
        result.push((cur_pts, false));
    }
    Ok(result)
}

fn slice_polyline_by_dashes(
    pts: &[PointF32],
    closed: bool,
    pattern: &[f32],
    phase_px: f32,
    cap: LineCap,
    budget: &SecurityBudget,
) -> Result<Vec<Vec<PointF32>>, RasterError> {
    let mut out: Vec<Vec<PointF32>> = Vec::new();
    if pts.len() < 2 || pattern.is_empty() {
        return Ok(out);
    }
    let clean_pat: Vec<f32> = pattern
        .iter()
        .copied()
        .map(|v| if v.is_finite() && v >= 0.0 { v } else { 0.0 })
        .collect();
    let cycle_len: f32 = clean_pat.iter().copied().sum();
    if cycle_len <= 1.0e-4 {
        let mut solid_pts = pts.to_vec();
        if closed && solid_pts.len() >= 2 {
            solid_pts.push(solid_pts[0]);
        }
        out.push(solid_pts);
        return Ok(out);
    }

    let seg_count = if closed { pts.len() } else { pts.len() - 1 };
    let mut pat_idx = 0usize;
    let mut draw_on = true;
    let mut rem_phase = if phase_px.is_finite() && phase_px.abs() > 1.0e-5 {
        phase_px.rem_euclid(cycle_len)
    } else {
        0.0
    };
    let mut pat_rem = clean_pat[0];
    let mut phase_guard = 0usize;
    while rem_phase > 1.0e-5 && phase_guard < clean_pat.len() * 4 + 4 {
        if rem_phase >= pat_rem {
            rem_phase -= pat_rem;
            pat_idx = (pat_idx + 1) % clean_pat.len();
            pat_rem = clean_pat[pat_idx];
            draw_on = !draw_on;
        } else {
            pat_rem -= rem_phase;
            rem_phase = 0.0;
        }
        phase_guard += 1;
    }

    let emit_dot_cap = matches!(cap, LineCap::Round | LineCap::Square);
    let max_runs = budget.max_raster_path_segments().max(256);
    let mut active_run: Vec<PointF32> = Vec::new();
    let mut dot_guard = 0usize;

    for s in 0..seg_count {
        let a = pts[s];
        let b = pts[(s + 1) % pts.len()];
        let seg_vec = b.sub(a);
        let seg_len = seg_vec.length();
        if seg_len <= 1.0e-5 {
            continue;
        }
        let dir = seg_vec.scale(1.0 / seg_len);
        let mut consumed = 0.0f32;
        if draw_on && active_run.is_empty() && pat_rem > 1.0e-3 {
            active_run.push(a);
        }
        while consumed < seg_len {
            let avail = seg_len - consumed;
            if pat_rem <= 1.0e-3 {
                if draw_on && emit_dot_cap {
                    let dot_pt = a.add(dir.scale(consumed));
                    let dot_end = dot_pt.add(dir.scale(0.01));
                    out.push(vec![dot_pt, dot_end]);
                    if out.len() > max_runs {
                        budget.check_raster_path_segments(out.len())?;
                    }
                }
                active_run.clear();
                pat_idx = (pat_idx + 1) % clean_pat.len();
                pat_rem = clean_pat[pat_idx];
                draw_on = !draw_on;
                dot_guard += 1;
                if dot_guard > max_runs.saturating_mul(2) {
                    budget.check_raster_path_segments(dot_guard)?;
                }
                if draw_on && pat_rem > 1.0e-3 && consumed < seg_len - 1.0e-5 {
                    active_run.push(a.add(dir.scale(consumed)));
                }
                continue;
            }
            if pat_rem <= avail + 1.0e-5 {
                let start_pos = consumed;
                consumed += pat_rem;
                let cut = a.add(dir.scale(consumed));
                if draw_on {
                    if active_run.is_empty() {
                        active_run.push(a.add(dir.scale(start_pos)));
                    }
                    active_run.push(cut);
                    if active_run.len() >= 2 {
                        out.push(std::mem::take(&mut active_run));
                        if out.len() > max_runs {
                            budget.check_raster_path_segments(out.len())?;
                        }
                    } else {
                        active_run.clear();
                    }
                }
                pat_idx = (pat_idx + 1) % clean_pat.len();
                pat_rem = clean_pat[pat_idx];
                draw_on = !draw_on;
                if draw_on && pat_rem > 1.0e-3 && consumed < seg_len - 1.0e-5 {
                    active_run.push(cut);
                }
            } else {
                pat_rem -= avail;
                if draw_on {
                    if active_run.is_empty() {
                        active_run.push(a.add(dir.scale(consumed)));
                    }
                    active_run.push(b);
                }
                break;
            }
        }
    }
    if draw_on && active_run.len() >= 2 {
        out.push(active_run);
    }
    Ok(out)
}

fn stroke_single_polyline(
    pts: &[PointF32],
    closed: bool,
    half_w: f32,
    style: &StrokeStylePx,
    out: &mut RasterPath2D,
) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let seg_count = if closed { n } else { n - 1 };
    let mut dirs = Vec::with_capacity(seg_count);
    let mut norms = Vec::with_capacity(seg_count);
    let mut lens = Vec::with_capacity(seg_count);

    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let raw = b.sub(a);
        let seg_len = raw.length();
        let dir = if seg_len > 1.0e-5 {
            raw.scale(1.0 / seg_len)
        } else {
            PointF32::new(1.0, 0.0)
        };
        dirs.push(dir);
        norms.push(PointF32::new(-dir.y, dir.x));
        lens.push(seg_len);
    }

    if closed {
        let mut outer = Vec::with_capacity(n * 3);
        let mut inner = Vec::with_capacity(n * 3);
        for i in 0..n {
            let prev = (i + n - 1) % n;
            let p = pts[i];
            append_join_vertices(
                p,
                dirs[prev],
                norms[prev],
                lens[prev],
                dirs[i],
                norms[i],
                lens[i],
                half_w,
                style.join,
                style.miter_limit,
                true,
                &mut outer,
            );
            append_join_vertices(
                p,
                dirs[i].scale(-1.0),
                norms[i].scale(-1.0),
                lens[i],
                dirs[prev].scale(-1.0),
                norms[prev].scale(-1.0),
                lens[prev],
                half_w,
                style.join,
                style.miter_limit,
                true,
                &mut inner,
            );
        }
        if outer.len() >= 3 {
            out.move_to(outer[0].x, outer[0].y);
            for pt in &outer[1..] {
                out.line_to(pt.x, pt.y);
            }
            out.close();
        }
        if inner.len() >= 3 {
            out.move_to(inner[inner.len() - 1].x, inner[inner.len() - 1].y);
            for pt in inner[..inner.len() - 1].iter().rev() {
                out.line_to(pt.x, pt.y);
            }
            out.close();
        }
        return;
    }

    let mut contour: Vec<PointF32> = Vec::with_capacity(n * 6 + 16);
    contour.push(pts[0].add(norms[0].scale(half_w)));
    for i in 1..(n - 1) {
        append_join_vertices(
            pts[i],
            dirs[i - 1],
            norms[i - 1],
            lens[i - 1],
            dirs[i],
            norms[i],
            lens[i],
            half_w,
            style.join,
            style.miter_limit,
            false,
            &mut contour,
        );
    }
    let last_seg = seg_count - 1;
    let end_pt = pts[n - 1];
    append_cap_vertices(
        end_pt,
        dirs[last_seg],
        norms[last_seg],
        half_w,
        style.cap,
        &mut contour,
    );
    for i in (1..(n - 1)).rev() {
        append_join_vertices(
            pts[i],
            dirs[i].scale(-1.0),
            norms[i].scale(-1.0),
            lens[i],
            dirs[i - 1].scale(-1.0),
            norms[i - 1].scale(-1.0),
            lens[i - 1],
            half_w,
            style.join,
            style.miter_limit,
            false,
            &mut contour,
        );
    }
    append_cap_vertices(
        pts[0],
        dirs[0].scale(-1.0),
        norms[0].scale(-1.0),
        half_w,
        style.cap,
        &mut contour,
    );

    if contour.len() >= 3 {
        out.move_to(contour[0].x, contour[0].y);
        for pt in &contour[1..] {
            out.line_to(pt.x, pt.y);
        }
        out.close();
    }
}

#[allow(clippy::too_many_arguments)]
fn append_join_vertices(
    vertex: PointF32,
    dir0: PointF32,
    n0: PointF32,
    len0: f32,
    dir1: PointF32,
    n1: PointF32,
    len1: f32,
    half_w: f32,
    join: LineJoin,
    miter_limit: f32,
    closed_contour: bool,
    out: &mut Vec<PointF32>,
) {
    let p0 = vertex.add(n0.scale(half_w));
    let p1 = vertex.add(n1.scale(half_w));
    let cross = dir0.cross(dir1);
    if cross.abs() <= 1.0e-4 && dir0.dot(dir1) > 0.0 {
        out.push(p1);
        return;
    }

    if cross > 1.0e-4 {
        let denom = 1.0 + n0.dot(n1);
        if denom > 1.0e-4 {
            let miter_scale = 2.0 / denom;
            let miter_len_ratio = miter_scale.sqrt();
            let shift_along_seg = half_w * (miter_scale - 1.0).max(0.0).sqrt();
            let min_seg = len0.min(len1);
            if miter_len_ratio <= miter_limit.min(4.0) && shift_along_seg <= min_seg * 0.95 {
                let offset = n0.add(n1).scale(0.5 * miter_scale * half_w);
                out.push(vertex.add(offset));
                return;
            }
        }
        out.push(p0);
        if !closed_contour {
            out.push(vertex);
        }
        out.push(p1);
        return;
    }

    match join {
        LineJoin::Bevel => {
            out.push(p0);
            out.push(p1);
        }
        LineJoin::Round => {
            let a0 = n0.y.atan2(n0.x);
            let mut da = n1.y.atan2(n1.x) - a0;
            while da > PI {
                da -= TAU;
            }
            while da < -PI {
                da += TAU;
            }
            let steps = ((da.abs() / 0.35).ceil() as usize).clamp(2, 12);
            for s in 0..=steps {
                let ang = a0 + da * ((s as f32) / (steps as f32));
                let (sa, ca) = ang.sin_cos();
                out.push(PointF32::new(
                    vertex.x + ca * half_w,
                    vertex.y + sa * half_w,
                ));
            }
        }
        LineJoin::Miter => {
            let sum_n = n0.add(n1);
            let denom = 1.0 + n0.dot(n1);
            if denom > 1.0e-4 {
                let miter_scale = 2.0 / denom;
                let miter_len_ratio = miter_scale.sqrt();
                if miter_len_ratio <= miter_limit {
                    let offset = sum_n.scale(0.5 * miter_scale * half_w);
                    out.push(vertex.add(offset));
                    return;
                }
            }
            out.push(p0);
            out.push(p1);
        }
    }
}

fn append_cap_vertices(
    tip: PointF32,
    fwd: PointF32,
    left_norm: PointF32,
    half_w: f32,
    cap: LineCap,
    out: &mut Vec<PointF32>,
) {
    let p_left = tip.add(left_norm.scale(half_w));
    let p_right = tip.sub(left_norm.scale(half_w));
    match cap {
        LineCap::Butt => {
            out.push(p_left);
            out.push(p_right);
        }
        LineCap::Square => {
            let ext = fwd.scale(half_w);
            out.push(p_left.add(ext));
            out.push(p_right.add(ext));
        }
        LineCap::Round => {
            let start_ang = left_norm.y.atan2(left_norm.x);
            let steps = 8usize;
            for s in 0..=steps {
                let ang = start_ang - PI * ((s as f32) / (steps as f32));
                let (sa, ca) = ang.sin_cos();
                out.push(PointF32::new(tip.x + ca * half_w, tip.y + sa * half_w));
            }
        }
    }
}

pub fn blur_coverage_mask_3pass(
    src: &PixelCoverageMask,
    radius_px: u32,
    clip_bounds: IntRectPx,
) -> PixelCoverageMask {
    if src.is_empty() || radius_px == 0 {
        return src.clone();
    }
    let r = radius_px.min(128) as i32;
    let pad = r * 3;
    let dst_box = src.bounds_px().expand(pad).intersect(clip_bounds);
    if dst_box.is_empty() {
        return PixelCoverageMask::empty();
    }
    let w = dst_box.width() as usize;
    let h = dst_box.height() as usize;
    let mut buf_a = vec![0u8; w * h];
    let mut buf_b = vec![0u8; w * h];

    for ly in 0..h {
        let cy = (dst_box.y0 + (ly as i32)) as u32;
        let row_off = ly * w;
        for lx in 0..w {
            let cx = (dst_box.x0 + (lx as i32)) as u32;
            buf_a[row_off + lx] = src.alpha_at_canvas(cx, cy);
        }
    }

    let kernel = (2 * r + 1) as u32;
    let w_i = w as i32;
    let h_i = h as i32;
    for _ in 0..3 {
        for y in 0..h {
            let row = y * w;
            let mut acc = 0u32;
            let init_end = r.min(w_i - 1);
            for k in 0..=init_end {
                acc += buf_a[row + (k as usize)] as u32;
            }
            for x in 0..w {
                buf_b[row + x] = ((acc + kernel / 2) / kernel) as u8;
                let left_x = (x as i32) - r;
                let right_x = (x as i32) + r + 1;
                if right_x >= 0 && right_x < w_i {
                    acc += buf_a[row + (right_x as usize)] as u32;
                }
                if left_x >= 0 && left_x < w_i {
                    acc -= buf_a[row + (left_x as usize)] as u32;
                }
            }
        }
        for x in 0..w {
            let mut acc = 0u32;
            let init_end = r.min(h_i - 1);
            for k in 0..=init_end {
                acc += buf_b[(k as usize) * w + x] as u32;
            }
            for y in 0..h {
                buf_a[y * w + x] = ((acc + kernel / 2) / kernel) as u8;
                let top_y = (y as i32) - r;
                let bot_y = (y as i32) + r + 1;
                if bot_y >= 0 && bot_y < h_i {
                    acc += buf_b[(bot_y as usize) * w + x] as u32;
                }
                if top_y >= 0 && top_y < h_i {
                    acc -= buf_b[(top_y as usize) * w + x] as u32;
                }
            }
        }
    }

    PixelCoverageMask {
        x0: dst_box.x0.max(0) as u32,
        y0: dst_box.y0.max(0) as u32,
        width: dst_box.width(),
        height: dst_box.height(),
        alphas: buf_a,
    }
}

#[derive(Debug, Clone)]
pub struct RasterCanvas {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    dpi_f32: f32,
    pub rgba: Vec<u8>,
    pub scissor: IntRectPx,
    clip_rect_stack: Vec<IntRectPx>,
    clip_stack: Vec<PixelCoverageMask>,
    scratch_segs: Vec<(f32, f32, f32, f32)>,
    scratch_deltas: Vec<i32>,
    scratch_cov_row: Vec<u8>,
    scratch_dilated_row: Vec<u8>,
    pub draw_calls: usize,
    pub subpixel_aa_pixels: u64,
}

impl RasterCanvas {
    pub fn new_rgba(
        width: u32,
        height: u32,
        dpi: u32,
        background: ColorRgba8,
        budget: &SecurityBudget,
    ) -> Result<Self, RasterError> {
        budget.validate()?;
        if dpi == 0 || dpi > 2400 {
            return Err(RasterError::InvalidDpi(dpi));
        }
        Self::new_rgba_exact_dpi(width, height, dpi as f32, background, budget)
    }

    pub fn new_rgba_exact_dpi(
        width: u32,
        height: u32,
        dpi_f32: f32,
        background: ColorRgba8,
        budget: &SecurityBudget,
    ) -> Result<Self, RasterError> {
        budget.validate()?;
        if !dpi_f32.is_finite() || !(1.0..=2400.0).contains(&dpi_f32) {
            return Err(RasterError::InvalidDpi(dpi_f32.round().max(0.0) as u32));
        }
        let dpi = (dpi_f32.round() as u32).clamp(1, 2400);
        budget.check_raster_framebuffer(width, height)?;
        let pixel_count = (width as usize) * (height as usize);
        let mut rgba = vec![0u8; pixel_count * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[0] = background.r;
            px[1] = background.g;
            px[2] = background.b;
            px[3] = background.a;
        }
        Ok(Self {
            width,
            height,
            dpi,
            dpi_f32,
            rgba,
            scissor: IntRectPx::new(0, 0, width as i32, height as i32),
            clip_rect_stack: Vec::new(),
            clip_stack: Vec::new(),
            scratch_segs: Vec::new(),
            scratch_deltas: Vec::new(),
            scratch_cov_row: Vec::new(),
            scratch_dilated_row: Vec::new(),
            draw_calls: 0,
            subpixel_aa_pixels: 0,
        })
    }

    #[inline]
    pub fn pt_to_px(&self) -> f32 {
        self.dpi_f32 / 72.0
    }

    #[inline]
    pub fn q26_to_px(&self) -> f32 {
        self.dpi_f32 / (72.0 * 64.0)
    }

    #[inline]
    pub(crate) fn dpi_f32(&self) -> f32 {
        self.dpi_f32
    }

    pub fn set_scissor(&mut self, rect: IntRectPx) {
        let full = IntRectPx::new(0, 0, self.width as i32, self.height as i32);
        self.scissor = rect.intersect(full);
    }

    pub fn reset_scissor(&mut self) {
        self.scissor = IntRectPx::new(0, 0, self.width as i32, self.height as i32);
    }

    /// Pushes an axis-aligned pixel clip rectangle intersected with the active scissor.
    pub(crate) fn push_clip_rect(&mut self, rect: IntRectPx) {
        self.clip_rect_stack.push(self.scissor);
        self.scissor = self.scissor.intersect(rect);
    }

    /// Restores the scissor rectangle saved by the matching [`Self::push_clip_rect`].
    pub(crate) fn pop_clip_rect(&mut self) {
        if let Some(prev) = self.clip_rect_stack.pop() {
            self.scissor = prev;
        }
    }

    /// Composites an offscreen RGBA8 canvas at `(dst_x, dst_y)` with group opacity and blend mode.
    pub(crate) fn composite_canvas_alpha(
        &mut self,
        src: &RasterCanvas,
        dst_x: i32,
        dst_y: i32,
        opacity: f32,
        mode: BlendMode,
    ) {
        let op_u8 = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        if op_u8 == 0 || self.scissor.is_empty() || src.width == 0 || src.height == 0 {
            return;
        }
        let src_rect = IntRectPx::new(
            dst_x,
            dst_y,
            dst_x.saturating_add(src.width as i32),
            dst_y.saturating_add(src.height as i32),
        )
        .intersect(self.scissor);
        if src_rect.is_empty() {
            return;
        }
        self.draw_calls += 1;
        let dst_w = self.width as usize;
        let src_w = src.width as usize;
        let active_clip = self.clip_stack.last();
        for cy_i in src_rect.y0..src_rect.y1 {
            let cy = cy_i as u32;
            let sy = (cy_i - dst_y) as usize;
            let dst_row = (cy as usize) * dst_w * 4;
            let src_row = sy * src_w * 4;
            for cx_i in src_rect.x0..src_rect.x1 {
                let cx = cx_i as u32;
                let sx = (cx_i - dst_x) as usize;
                let s_idx = src_row + sx * 4;
                let s_px = [
                    src.rgba[s_idx],
                    src.rgba[s_idx + 1],
                    src.rgba[s_idx + 2],
                    src.rgba[s_idx + 3],
                ];
                if s_px[3] == 0 {
                    continue;
                }
                let mut cov = op_u8;
                if let Some(clip) = active_clip {
                    let ca = clip.alpha_at_canvas(cx, cy);
                    if ca == 0 {
                        continue;
                    }
                    cov = div255_u32((cov as u32) * (ca as u32));
                    if cov == 0 {
                        continue;
                    }
                }
                let d_idx = dst_row + (cx as usize) * 4;
                blend_pixel_rgba8(&mut self.rgba[d_idx..d_idx + 4], s_px, cov, mode);
            }
        }
    }

    /// Blits a vertically mirrored, gamma-faded reflection of an offscreen rendered object
    /// directly beneath `bottom_y_px + gap_px`.
    pub(crate) fn composite_canvas_reflection(
        &mut self,
        src: &RasterCanvas,
        dst_x: i32,
        bottom_y_px: f32,
        refl: ReflectionSpec,
        eff_opacity: f32,
    ) {
        self.composite_canvas_reflection_region(
            src,
            dst_x,
            bottom_y_px,
            0.0,
            src.height as f32,
            refl,
            eff_opacity,
        );
    }

    /// Blits a vertically mirrored, gamma-faded reflection of the `[src_top_px, src_bot_px]`
    /// visual sub-band inside `src` directly beneath `bottom_y_px + gap_px`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn composite_canvas_reflection_region(
        &mut self,
        src: &RasterCanvas,
        dst_x: i32,
        bottom_y_px: f32,
        src_top_px: f32,
        src_bot_px: f32,
        refl: ReflectionSpec,
        eff_opacity: f32,
    ) {
        if refl.opacity <= 0.01
            || refl.fade_height_ratio <= 0.02
            || src.width == 0
            || src.height == 0
            || self.scissor.is_empty()
        {
            return;
        }
        let src_h_f = src.height as f32;
        let clamped_top = src_top_px.clamp(0.0, src_h_f);
        let clamped_bot = src_bot_px.clamp(clamped_top, src_h_f);
        let obj_h_px = (clamped_bot - clamped_top).max(1.0);
        let gap_px = refl.gap_pt * self.pt_to_px();
        let refl_h = (obj_h_px * refl.fade_height_ratio.clamp(0.05, 1.0)).max(1.0);
        let refl_y0 = bottom_y_px + gap_px;
        let refl_y1 = refl_y0 + refl_h;
        let rbox = IntRectPx::new(
            dst_x,
            refl_y0.floor() as i32,
            dst_x.saturating_add(src.width as i32),
            refl_y1.ceil() as i32,
        )
        .intersect(self.scissor);
        if rbox.is_empty() {
            return;
        }
        self.draw_calls += 1;
        let dst_w = self.width as usize;
        let src_w = src.width as usize;
        let active_clip = self.clip_stack.last();
        for cy_i in rbox.y0..rbox.y1 {
            let cy = cy_i as u32;
            let row_top = (cy as f32).max(refl_y0);
            let row_bot = ((cy as f32) + 1.0).min(refl_y1);
            let row_cov = (row_bot - row_top).clamp(0.0, 1.0);
            if row_cov <= 0.0 {
                continue;
            }
            let sample_y = 0.5 * (row_top + row_bot);
            let t_fade = ((sample_y - refl_y0) / refl_h).clamp(0.0, 1.0);
            let fade_curve = (1.0 - t_fade).powf(1.75);
            let fade_a = (fade_curve * row_cov * refl.opacity * eff_opacity * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            if fade_a == 0 {
                continue;
            }
            let mirror_y_f = (clamped_bot - (sample_y - refl_y0) - 0.5).clamp(0.0, src_h_f - 1.0);
            let mirror_y = mirror_y_f.round() as usize;
            let src_row = mirror_y * src_w * 4;
            let dst_row = (cy as usize) * dst_w * 4;
            for cx_i in rbox.x0..rbox.x1 {
                let cx = cx_i as u32;
                let sx = (cx_i - dst_x) as usize;
                let s_idx = src_row + sx * 4;
                let s_px = [
                    src.rgba[s_idx],
                    src.rgba[s_idx + 1],
                    src.rgba[s_idx + 2],
                    src.rgba[s_idx + 3],
                ];
                if s_px[3] == 0 {
                    continue;
                }
                let mut cov = fade_a;
                if let Some(clip) = active_clip {
                    let ca = clip.alpha_at_canvas(cx, cy);
                    if ca == 0 {
                        continue;
                    }
                    cov = div255_u32((cov as u32) * (ca as u32));
                    if cov == 0 {
                        continue;
                    }
                }
                let d_idx = dst_row + (cx as usize) * 4;
                blend_pixel_rgba8(
                    &mut self.rgba[d_idx..d_idx + 4],
                    s_px,
                    cov,
                    BlendMode::SrcOver,
                );
            }
        }
    }

    pub fn clear_scissor_region(&mut self, color: ColorRgba8) {
        if self.scissor.is_empty() {
            return;
        }
        let w = self.width as usize;
        for py in (self.scissor.y0 as usize)..(self.scissor.y1 as usize) {
            let row_off = py * w * 4;
            for px in (self.scissor.x0 as usize)..(self.scissor.x1 as usize) {
                let idx = row_off + px * 4;
                self.rgba[idx] = color.r;
                self.rgba[idx + 1] = color.g;
                self.rgba[idx + 2] = color.b;
                self.rgba[idx + 3] = color.a;
            }
        }
    }

    pub fn push_clip_path(
        &mut self,
        path: &RasterPath2D,
        fill_rule: FillRule,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        budget.validate()?;
        let mut mask = rasterize_path_coverage_analytic(path, fill_rule, self.scissor, budget)?;
        if let Some(parent) = self.clip_stack.last() {
            mask.intersect_with_clip(parent);
        }
        self.clip_stack.push(mask);
        Ok(())
    }

    pub fn pop_clip(&mut self) {
        let _ = self.clip_stack.pop();
    }

    pub fn composite_mask(
        &mut self,
        mask: &PixelCoverageMask,
        shader: &PaintShader,
        mode: BlendMode,
    ) {
        if mask.is_empty() || self.scissor.is_empty() {
            return;
        }
        let target = mask.bounds_px().intersect(self.scissor);
        if target.is_empty() {
            return;
        }
        self.draw_calls += 1;
        let canvas_w = self.width as usize;
        let mask_w = mask.width as usize;
        let active_clip = self.clip_stack.last();

        for cy_i in target.y0..target.y1 {
            let cy = cy_i as u32;
            let m_row = ((cy - mask.y0) as usize) * mask_w;
            let dst_row = (cy as usize) * canvas_w * 4;
            let fy = (cy as f32) + 0.5;
            for cx_i in target.x0..target.x1 {
                let cx = cx_i as u32;
                let mut cov = mask.alphas[m_row + ((cx - mask.x0) as usize)];
                if cov == 0 {
                    continue;
                }
                if let Some(clip) = active_clip {
                    let ca = clip.alpha_at_canvas(cx, cy);
                    if ca == 0 {
                        continue;
                    }
                    if ca < 255 {
                        cov = div255_u32((cov as u32) * (ca as u32));
                        if cov == 0 {
                            continue;
                        }
                    }
                }
                self.subpixel_aa_pixels += 1;
                let src_px = shader.sample_rgba((cx as f32) + 0.5, fy);
                let dst_idx = dst_row + (cx as usize) * 4;
                blend_pixel_rgba8(&mut self.rgba[dst_idx..dst_idx + 4], src_px, cov, mode);
            }
        }
    }

    pub fn fill_path(
        &mut self,
        path: &RasterPath2D,
        fill_rule: FillRule,
        shader: &PaintShader,
        mode: BlendMode,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        self.fill_path_analytic_internal(path, fill_rule, shader, mode, false, 0, 0.0, 0.0, budget)
    }

    /// Fills a glyph outline using 256-level analytic coverage, gamma-calibrated blending,
    /// and optional horizontal dilation for synthetic bold fallback.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fill_text_path(
        &mut self,
        path: &RasterPath2D,
        fill_rule: FillRule,
        shader: &PaintShader,
        mode: BlendMode,
        bold_dilate_px: f32,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        self.fill_path_analytic_internal(
            path,
            fill_rule,
            shader,
            mode,
            true,
            255,
            bold_dilate_px,
            0.0,
            budget,
        )
    }

    /// Fills a glyph outline with optical pixel-size-aware stem darkening and sub-10px symmetric
    /// horizontal pre-filtering to prevent undersampled low-DPI stems from thinning out without
    /// shifting glyph centroids.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fill_text_path_sized(
        &mut self,
        path: &RasterPath2D,
        fill_rule: FillRule,
        shader: &PaintShader,
        mode: BlendMode,
        bold_dilate_px: f32,
        font_size_px: f32,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        let stem_scale = if font_size_px < 7.5 {
            44u8
        } else if font_size_px < 9.5 {
            let t = ((font_size_px - 7.5) / 2.0).clamp(0.0, 1.0);
            (44.0 + 211.0 * t).round() as u8
        } else if font_size_px <= 14.5 {
            255u8
        } else if font_size_px <= 17.0 {
            let ratio = 14.5 / font_size_px;
            let curve = ratio * ratio;
            (155.0 + 100.0 * curve).round().clamp(155.0, 255.0) as u8
        } else {
            let t = ((font_size_px - 17.0) / 6.0).clamp(0.0, 1.0);
            (228.0 + 18.0 * t).round().clamp(228.0, 246.0) as u8
        };
        let smooth_radius_px = if bold_dilate_px <= 1.0e-4 && font_size_px < 9.8 {
            let dark_solid = match shader {
                PaintShader::Solid(c) => {
                    let luma =
                        (77u32 * (c.r as u32) + 150u32 * (c.g as u32) + 29u32 * (c.b as u32)) >> 8;
                    luma < 128
                }
                _ => false,
            };
            if dark_solid {
                let ramp = ((9.8 - font_size_px) / 2.0).clamp(0.0, 1.0);
                let low_dpi_att = if font_size_px < 7.5 { 0.76 } else { 1.0 };
                0.24 * ramp * low_dpi_att
            } else {
                0.0
            }
        } else {
            0.0
        };
        self.fill_path_analytic_internal(
            path,
            fill_rule,
            shader,
            mode,
            true,
            stem_scale,
            bold_dilate_px,
            smooth_radius_px,
            budget,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_path_analytic_internal(
        &mut self,
        path: &RasterPath2D,
        fill_rule: FillRule,
        shader: &PaintShader,
        mode: BlendMode,
        use_gamma: bool,
        stem_scale: u8,
        bold_dilate_px: f32,
        smooth_radius_px: f32,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        budget.validate()?;
        if path.is_empty() || self.scissor.is_empty() {
            return Ok(());
        }
        let mut segs = std::mem::take(&mut self.scratch_segs);
        let flatten_res = path.flatten_segments_into_px(0.125, true, budget, &mut segs);
        if let Err(err) = flatten_res {
            self.scratch_segs = segs;
            return Err(err);
        }
        if segs.is_empty() {
            self.scratch_segs = segs;
            return Ok(());
        }

        let dilate = bold_dilate_px.clamp(0.0, 3.0);
        let smooth_r = if dilate <= 1.0e-4 {
            smooth_radius_px.clamp(0.0, 0.5)
        } else {
            0.0
        };
        let raster_clip = if dilate > 1.0e-4 {
            let pad = (dilate.ceil() as i32) + 1;
            let full = IntRectPx::new(0, 0, self.width as i32, self.height as i32);
            IntRectPx::new(
                self.scissor.x0.saturating_sub(pad),
                self.scissor.y0,
                self.scissor.x1,
                self.scissor.y1,
            )
            .intersect(full)
        } else if smooth_r > 1.0e-4 {
            let full = IntRectPx::new(0, 0, self.width as i32, self.height as i32);
            IntRectPx::new(
                self.scissor.x0.saturating_sub(1),
                self.scissor.y0,
                self.scissor.x1.saturating_add(1),
                self.scissor.y1,
            )
            .intersect(full)
        } else {
            self.scissor
        };

        let mut deltas = std::mem::take(&mut self.scratch_deltas);
        let bbox_opt = accumulate_analytic_deltas(&segs, raster_clip, &mut deltas);
        self.scratch_segs = segs;
        let Some(bbox) = bbox_opt else {
            self.scratch_deltas = deltas;
            return Ok(());
        };

        let w_usize = bbox.width() as usize;
        let h_usize = bbox.height() as usize;
        let stride = w_usize + 1;
        let canvas_w = self.width as usize;
        let active_clip = self.clip_stack.last();
        self.draw_calls += 1;

        if smooth_r > 1.0e-4 {
            let ext_w = w_usize + 2;
            let mut cov_row = std::mem::take(&mut self.scratch_cov_row);
            let mut sm_row = std::mem::take(&mut self.scratch_dilated_row);
            cov_row.clear();
            cov_row.resize(ext_w, 0);
            sm_row.clear();
            sm_row.resize(ext_w, 0);

            for ly in 0..h_usize {
                let cy_i = bbox.y0 + (ly as i32);
                if cy_i < self.scissor.y0 || cy_i >= self.scissor.y1 {
                    continue;
                }
                let cy = cy_i as u32;
                let fy = (cy as f32) + 0.5;
                let delta_row = &deltas[ly * stride..ly * stride + w_usize];
                cov_row[0] = 0;
                let mut acc = 0i32;
                for lx in 0..w_usize {
                    acc += delta_row[lx];
                    cov_row[lx + 1] = if acc != 0 {
                        analytic_winding_to_alpha_u8(acc, fill_rule)
                    } else {
                        0
                    };
                }
                cov_row[w_usize + 1] = 0;
                smooth_coverage_row_symmetric(&cov_row, &mut sm_row, smooth_r);

                let dst_row = (cy as usize) * canvas_w * 4;
                for (ex, &raw_cov) in sm_row.iter().enumerate() {
                    if raw_cov == 0 {
                        continue;
                    }
                    let cx_i = bbox.x0 - 1 + (ex as i32);
                    if cx_i < self.scissor.x0 || cx_i >= self.scissor.x1 {
                        continue;
                    }
                    let cx = cx_i as u32;
                    let mut cov = raw_cov;
                    if let Some(clip) = active_clip {
                        let ca = clip.alpha_at_canvas(cx, cy);
                        if ca == 0 {
                            continue;
                        }
                        if ca < 255 {
                            cov = div255_u32((cov as u32) * (ca as u32));
                            if cov == 0 {
                                continue;
                            }
                        }
                    }
                    self.subpixel_aa_pixels += 1;
                    let src_px = shader.sample_rgba((cx as f32) + 0.5, fy);
                    let dst_idx = dst_row + (cx as usize) * 4;
                    if use_gamma {
                        blend_pixel_gamma_rgba8(
                            &mut self.rgba[dst_idx..dst_idx + 4],
                            src_px,
                            cov,
                            mode,
                            stem_scale,
                        );
                    } else {
                        blend_pixel_rgba8(&mut self.rgba[dst_idx..dst_idx + 4], src_px, cov, mode);
                    }
                }
            }
            self.scratch_cov_row = cov_row;
            self.scratch_dilated_row = sm_row;
            self.scratch_deltas = deltas;
            return Ok(());
        }

        if dilate > 1.0e-4 {
            let extra_r = (dilate.ceil() as usize) + 1;
            let ext_w = w_usize + extra_r;
            let mut cov_row = std::mem::take(&mut self.scratch_cov_row);
            let mut dil_row = std::mem::take(&mut self.scratch_dilated_row);
            cov_row.clear();
            cov_row.resize(ext_w, 0);
            dil_row.clear();
            dil_row.resize(ext_w, 0);

            for ly in 0..h_usize {
                let cy_i = bbox.y0 + (ly as i32);
                if cy_i < self.scissor.y0 || cy_i >= self.scissor.y1 {
                    continue;
                }
                let cy = cy_i as u32;
                let fy = (cy as f32) + 0.5;
                let delta_row = &deltas[ly * stride..ly * stride + w_usize];
                let mut acc = 0i32;
                for lx in 0..w_usize {
                    acc += delta_row[lx];
                    cov_row[lx] = if acc != 0 {
                        analytic_winding_to_alpha_u8(acc, fill_rule)
                    } else {
                        0
                    };
                }
                for slot in &mut cov_row[w_usize..ext_w] {
                    *slot = 0;
                }
                dilate_coverage_row_horizontal(&cov_row, &mut dil_row, dilate);

                let dst_row = (cy as usize) * canvas_w * 4;
                for (lx, &raw_cov) in dil_row.iter().enumerate() {
                    if raw_cov == 0 {
                        continue;
                    }
                    let cx_i = bbox.x0 + (lx as i32);
                    if cx_i < self.scissor.x0 || cx_i >= self.scissor.x1 {
                        continue;
                    }
                    let cx = cx_i as u32;
                    let mut cov = raw_cov;
                    if let Some(clip) = active_clip {
                        let ca = clip.alpha_at_canvas(cx, cy);
                        if ca == 0 {
                            continue;
                        }
                        if ca < 255 {
                            cov = div255_u32((cov as u32) * (ca as u32));
                            if cov == 0 {
                                continue;
                            }
                        }
                    }
                    self.subpixel_aa_pixels += 1;
                    let src_px = shader.sample_rgba((cx as f32) + 0.5, fy);
                    let dst_idx = dst_row + (cx as usize) * 4;
                    if use_gamma {
                        blend_pixel_gamma_rgba8(
                            &mut self.rgba[dst_idx..dst_idx + 4],
                            src_px,
                            cov,
                            mode,
                            stem_scale,
                        );
                    } else {
                        blend_pixel_rgba8(&mut self.rgba[dst_idx..dst_idx + 4], src_px, cov, mode);
                    }
                }
            }
            self.scratch_cov_row = cov_row;
            self.scratch_dilated_row = dil_row;
            self.scratch_deltas = deltas;
            return Ok(());
        }

        if let PaintShader::Solid(solid_col) = shader {
            let src_px = [solid_col.r, solid_col.g, solid_col.b, solid_col.a];
            if src_px[3] == 0 {
                self.scratch_deltas = deltas;
                return Ok(());
            }
            let fast_opaque =
                active_clip.is_none() && mode == BlendMode::SrcOver && src_px[3] == 255;
            for ly in 0..h_usize {
                let cy_i = bbox.y0 + (ly as i32);
                let cy = cy_i as u32;
                let dst_row = (cy as usize) * canvas_w * 4;
                let delta_row = &deltas[ly * stride..ly * stride + w_usize];
                let mut acc = 0i32;
                for (lx, &d) in delta_row.iter().enumerate() {
                    acc += d;
                    if acc == 0 {
                        continue;
                    }
                    let mut cov = analytic_winding_to_alpha_u8(acc, fill_rule);
                    if cov == 0 {
                        continue;
                    }
                    let cx = (bbox.x0 + (lx as i32)) as u32;
                    let dst_idx = dst_row + (cx as usize) * 4;
                    if fast_opaque {
                        self.subpixel_aa_pixels += 1;
                        if cov == 255 {
                            self.rgba[dst_idx] = src_px[0];
                            self.rgba[dst_idx + 1] = src_px[1];
                            self.rgba[dst_idx + 2] = src_px[2];
                            self.rgba[dst_idx + 3] = 255;
                        } else if use_gamma {
                            blend_pixel_gamma_rgba8(
                                &mut self.rgba[dst_idx..dst_idx + 4],
                                src_px,
                                cov,
                                mode,
                                stem_scale,
                            );
                        } else {
                            blend_pixel_rgba8(
                                &mut self.rgba[dst_idx..dst_idx + 4],
                                src_px,
                                cov,
                                mode,
                            );
                        }
                        continue;
                    }
                    if let Some(clip) = active_clip {
                        let ca = clip.alpha_at_canvas(cx, cy);
                        if ca == 0 {
                            continue;
                        }
                        if ca < 255 {
                            cov = div255_u32((cov as u32) * (ca as u32));
                            if cov == 0 {
                                continue;
                            }
                        }
                    }
                    self.subpixel_aa_pixels += 1;
                    if use_gamma {
                        blend_pixel_gamma_rgba8(
                            &mut self.rgba[dst_idx..dst_idx + 4],
                            src_px,
                            cov,
                            mode,
                            stem_scale,
                        );
                    } else {
                        blend_pixel_rgba8(&mut self.rgba[dst_idx..dst_idx + 4], src_px, cov, mode);
                    }
                }
            }
            self.scratch_deltas = deltas;
            return Ok(());
        }

        for ly in 0..h_usize {
            let cy_i = bbox.y0 + (ly as i32);
            let cy = cy_i as u32;
            let fy = (cy as f32) + 0.5;
            let dst_row = (cy as usize) * canvas_w * 4;
            let delta_row = &deltas[ly * stride..ly * stride + w_usize];
            let mut acc = 0i32;
            for (lx, &d) in delta_row.iter().enumerate() {
                acc += d;
                if acc == 0 {
                    continue;
                }
                let mut cov = analytic_winding_to_alpha_u8(acc, fill_rule);
                if cov == 0 {
                    continue;
                }
                let cx = (bbox.x0 + (lx as i32)) as u32;
                if let Some(clip) = active_clip {
                    let ca = clip.alpha_at_canvas(cx, cy);
                    if ca == 0 {
                        continue;
                    }
                    if ca < 255 {
                        cov = div255_u32((cov as u32) * (ca as u32));
                        if cov == 0 {
                            continue;
                        }
                    }
                }
                self.subpixel_aa_pixels += 1;
                let src_px = shader.sample_rgba((cx as f32) + 0.5, fy);
                let dst_idx = dst_row + (cx as usize) * 4;
                if use_gamma {
                    blend_pixel_gamma_rgba8(
                        &mut self.rgba[dst_idx..dst_idx + 4],
                        src_px,
                        cov,
                        mode,
                        stem_scale,
                    );
                } else {
                    blend_pixel_rgba8(&mut self.rgba[dst_idx..dst_idx + 4], src_px, cov, mode);
                }
            }
        }
        self.scratch_deltas = deltas;
        Ok(())
    }

    pub fn stroke_path(
        &mut self,
        path: &RasterPath2D,
        stroke: &StrokeStylePx,
        shader: &PaintShader,
        mode: BlendMode,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        budget.validate()?;
        if path.is_empty() || self.scissor.is_empty() {
            return Ok(());
        }
        let expanded = expand_stroke_to_path_px(path, stroke, budget)?;
        self.fill_path(&expanded, FillRule::NonZero, shader, mode, budget)
    }

    pub fn draw_drop_shadow(
        &mut self,
        path: &RasterPath2D,
        fill_rule: FillRule,
        shadow: &DropShadowSpec,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        self.draw_shadow_with_details(path, fill_rule, shadow, None, 1.0, budget)
    }

    /// Renders a `TSD` drop, contact, or curved shadow with DPI-scaled blur (`<= 128px`)
    /// bounded by [`SecurityBudget`] and scaled by `eff_opacity`.
    pub(crate) fn draw_shadow_with_details(
        &mut self,
        path: &RasterPath2D,
        fill_rule: FillRule,
        shadow: &DropShadowSpec,
        details: Option<&ShadowDetails>,
        eff_opacity: f32,
        budget: &SecurityBudget,
    ) -> Result<(), RasterError> {
        budget.validate()?;
        let eff_op = eff_opacity.clamp(0.0, 1.0);
        if path.is_empty() || self.scissor.is_empty() || shadow.opacity * eff_op <= 1.0e-3 {
            return Ok(());
        }
        let scale = self.pt_to_px();
        let kind = details.map(|d| d.kind).unwrap_or(ShadowKind::Drop);
        let raw_blur = shadow.blur_radius_pt * scale * 0.45;
        let blur_px = if raw_blur <= 0.05 {
            0u32
        } else {
            (raw_blur.round() as u32).clamp(1, 128)
        };
        let shadow_path = match kind {
            ShadowKind::Drop => {
                let (dx_pt, dy_pt) = shadow.dx_dy_pt();
                path.translated(dx_pt * scale, dy_pt * scale)
            }
            ShadowKind::Contact => {
                let bounds = path.control_bounds_px();
                if !bounds.is_valid() || bounds.width() < 1.0 || bounds.height() < 1.0 {
                    return Ok(());
                }
                let det = details.copied().unwrap_or_default();
                let persp = det.contact_perspective.clamp(0.0, 1.0);
                let rx = (bounds.width() * 0.5 * (1.0 - 0.15 * persp)).max(2.0);
                let ry =
                    (bounds.height() * 0.5 * det.contact_height.clamp(0.05, 0.65)).max(2.0 * scale);
                let cy = bounds.max_y + (shadow.offset_pt + det.contact_offset * 12.0) * scale;
                RasterPath2D::ellipse_px(bounds.center().x, cy, rx, ry)
            }
            ShadowKind::Curved => {
                let bounds = path.control_bounds_px();
                if !bounds.is_valid() || bounds.width() < 1.0 || bounds.height() < 1.0 {
                    return Ok(());
                }
                let det = details.copied().unwrap_or_default();
                let curve = det.curve.clamp(-1.0, 1.0);
                let off_y = shadow.offset_pt.max(2.0) * scale;
                let thickness = (bounds.height() * 0.14).clamp(4.0 * scale, 28.0 * scale);
                let inset_x = bounds.width() * 0.025;
                let x0 = bounds.min_x + inset_x;
                let x1 = bounds.max_x - inset_x;
                let xm = bounds.center().x;
                let top_y = bounds.max_y - thickness * 0.45 + off_y * 0.25;
                let dip = thickness * 0.85 * curve;
                let corner_y = bounds.max_y + off_y + dip.max(0.0);
                let mid_y = bounds.max_y + off_y + (-dip).max(0.0);
                let mut cp = RasterPath2D::with_capacity(6);
                cp.move_to(x0, top_y)
                    .line_to(x1, top_y)
                    .line_to(x1, corner_y)
                    .quad_to(xm, mid_y, x0, corner_y)
                    .close();
                cp
            }
        };
        let shadow_rule = if kind == ShadowKind::Drop {
            fill_rule
        } else {
            FillRule::NonZero
        };
        let expanded_clip = self.scissor.expand((blur_px as i32) * 3);
        let base_mask =
            rasterize_path_coverage_analytic(&shadow_path, shadow_rule, expanded_clip, budget)?;
        let blurred = if blur_px > 0 {
            let dst_box = base_mask
                .bounds_px()
                .expand((blur_px as i32) * 3)
                .intersect(self.scissor);
            if !dst_box.is_empty() {
                budget.check_raster_framebuffer(dst_box.width(), dst_box.height())?;
            }
            blur_coverage_mask_3pass(&base_mask, blur_px, self.scissor)
        } else {
            base_mask
        };
        let base_alpha = (shadow.color.a as f32) / 255.0;
        let eff_a = (base_alpha * shadow.opacity * eff_op * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
        if eff_a == 0 {
            return Ok(());
        }
        let col = shadow.color.with_alpha(eff_a);
        self.composite_mask(&blurred, &PaintShader::Solid(col), BlendMode::SrcOver);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_rgba_image(
        &mut self,
        img: &RasterImage,
        dst_rect_px: RectF32,
        crop_norm: Option<RectF32>,
        technique: ImageFillTechnique,
        opacity: f32,
        reflection: Option<ReflectionSpec>,
    ) {
        let opts = ImageBlitOptions {
            technique,
            ..ImageBlitOptions::default()
        };
        let _ =
            self.blit_rgba_image_full(img, dst_rect_px, crop_norm, opts, opacity, reflection, None);
    }

    /// Blits `img` into axis-aligned `dst_rect_px` supporting all `ImageFillTechnique` modes
    /// (`OriginalSize`, `Stretch`, `Tile`, `ScaleToFill` cover-crop, `ScaleToFit`), `scale`,
    /// `fill_size_pt`, `tint` overlay, `blend_mode`, and `SecurityBudget` tile-count bounds.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn blit_rgba_image_full(
        &mut self,
        img: &RasterImage,
        dst_rect_px: RectF32,
        crop_norm: Option<RectF32>,
        opts: ImageBlitOptions,
        opacity: f32,
        reflection: Option<ReflectionSpec>,
        budget: Option<&SecurityBudget>,
    ) -> Result<(), RasterError> {
        if let Some(b) = budget {
            b.validate()?;
        }
        if !dst_rect_px.is_valid()
            || dst_rect_px.width() < 0.5
            || dst_rect_px.height() < 0.5
            || img.width == 0
            || img.height == 0
            || self.scissor.is_empty()
        {
            return Ok(());
        }
        let cn = crop_norm.unwrap_or(RectF32::from_xywh(0.0, 0.0, 1.0, 1.0));
        let sx0 = (cn.min_x.clamp(0.0, 1.0)) * (img.width as f32);
        let sy0 = (cn.min_y.clamp(0.0, 1.0)) * (img.height as f32);
        let sw = (cn.width().clamp(0.01, 1.0) * (img.width as f32)).max(1.0);
        let sh = (cn.height().clamp(0.01, 1.0) * (img.height as f32)).max(1.0);
        let eff_scale = if opts.scale.is_finite() && opts.scale > 1.0e-3 {
            opts.scale.clamp(0.01, 64.0)
        } else {
            1.0
        };
        let pt_px = self.pt_to_px();
        let (nat_w_px, nat_h_px) = match opts.fill_size_pt {
            Some((fw_pt, fh_pt))
                if fw_pt.is_finite() && fh_pt.is_finite() && fw_pt > 0.1 && fh_pt > 0.1 =>
            {
                (
                    (fw_pt * pt_px * eff_scale).max(1.0),
                    (fh_pt * pt_px * eff_scale).max(1.0),
                )
            }
            _ => ((sw * eff_scale).max(1.0), (sh * eff_scale).max(1.0)),
        };

        let dst_box = IntRectPx::new(
            dst_rect_px.min_x.floor() as i32,
            dst_rect_px.min_y.floor() as i32,
            dst_rect_px.max_x.ceil() as i32,
            dst_rect_px.max_y.ceil() as i32,
        )
        .intersect(self.scissor);
        if dst_box.is_empty() {
            return Ok(());
        }

        let op_u8 = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        if op_u8 == 0 {
            return Ok(());
        }
        let canvas_w = self.width as usize;

        if opts.technique == ImageFillTechnique::Tile {
            let tw = nat_w_px.max(1.0);
            let th = nat_h_px.max(1.0);
            let tiles_x = (dst_rect_px.width() / tw).ceil().max(1.0) as u64;
            let tiles_y = (dst_rect_px.height() / th).ceil().max(1.0) as u64;
            let tile_count = tiles_x.saturating_mul(tiles_y);
            if let Some(b) = budget {
                let max_tiles = b.max_raster_path_segments().clamp(1, 16_384);
                if tile_count > (max_tiles as u64) {
                    b.check_raster_path_segments(tile_count.min(usize::MAX as u64) as usize)?;
                    return Err(RasterError::Budget(
                        pgx2_contracts::BudgetViolation::RasterFramebufferBudgetExceeded {
                            width: tiles_x.min(u32::MAX as u64) as u32,
                            height: tiles_y.min(u32::MAX as u64) as u32,
                            pixels: tile_count,
                            limit: max_tiles as u64,
                        },
                    ));
                }
            } else if tile_count > 16_384 {
                return Ok(());
            }
            self.draw_calls += 1;
            let active_clip = self.clip_stack.last();
            let use_area_box = tw < sw * 0.5 || th < sh * 0.5;
            let foot_u = sw / tw;
            let foot_v = sh / th;
            for cy_i in dst_box.y0..dst_box.y1 {
                let cy = cy_i as u32;
                let ly = ((cy as f32) + 0.5 - dst_rect_px.min_y).rem_euclid(th);
                let v = (ly / th).clamp(0.0, 1.0);
                let src_y = sy0 + v * (sh - 1.0);
                let box_sy0 = sy0 + (ly / th) * sh - 0.5 * foot_v;
                let box_sy1 = box_sy0 + foot_v;
                let dst_row = (cy as usize) * canvas_w * 4;
                for cx_i in dst_box.x0..dst_box.x1 {
                    let cx = cx_i as u32;
                    let mut cov = op_u8;
                    if let Some(clip) = active_clip {
                        let ca = clip.alpha_at_canvas(cx, cy);
                        if ca == 0 {
                            continue;
                        }
                        cov = div255_u32((cov as u32) * (ca as u32));
                    }
                    if cov == 0 {
                        continue;
                    }
                    let lx = ((cx as f32) + 0.5 - dst_rect_px.min_x).rem_euclid(tw);
                    let raw_tex = if use_area_box {
                        let box_sx0 = sx0 + (lx / tw) * sw - 0.5 * foot_u;
                        sample_area_box_rgba(img, box_sx0, box_sy0, box_sx0 + foot_u, box_sy1)
                    } else {
                        let u = (lx / tw).clamp(0.0, 1.0);
                        sample_bilinear_rgba(img, sx0 + u * (sw - 1.0), src_y)
                    };
                    let tex = apply_image_tint(raw_tex, opts.tint);
                    let dst_idx = dst_row + (cx as usize) * 4;
                    blend_pixel_rgba8(
                        &mut self.rgba[dst_idx..dst_idx + 4],
                        tex,
                        cov,
                        opts.blend_mode,
                    );
                }
            }
            return Ok(());
        }

        let fitted = compute_fitted_image_rect_scaled(
            dst_rect_px,
            sw,
            sh,
            nat_w_px,
            nat_h_px,
            opts.technique,
        );
        let fitted_box = IntRectPx::new(
            fitted.min_x.floor() as i32,
            fitted.min_y.floor() as i32,
            fitted.max_x.ceil() as i32,
            fitted.max_y.ceil() as i32,
        );
        let box_px = fitted_box.intersect(dst_box);
        if box_px.is_empty() {
            return Ok(());
        }

        self.draw_calls += 1;
        let active_clip = self.clip_stack.last();
        let fw = fitted.width().max(1.0);
        let fh = fitted.height().max(1.0);
        let use_area_box = fw < sw * 0.5 || fh < sh * 0.5;

        for cy_i in box_px.y0..box_px.y1 {
            let cy = cy_i as u32;
            let v = (((cy as f32) + 0.5 - fitted.min_y) / fh).clamp(0.0, 1.0);
            let src_y = sy0 + v * (sh - 1.0);
            let v0 = (((cy as f32) - fitted.min_y) / fh).clamp(0.0, 1.0);
            let v1 = ((((cy + 1) as f32) - fitted.min_y) / fh).clamp(0.0, 1.0);
            let box_sy0 = sy0 + v0 * sh;
            let box_sy1 = sy0 + v1 * sh;
            let dst_row = (cy as usize) * canvas_w * 4;

            for cx_i in box_px.x0..box_px.x1 {
                let cx = cx_i as u32;
                let mut cov = op_u8;
                if let Some(clip) = active_clip {
                    let ca = clip.alpha_at_canvas(cx, cy);
                    if ca == 0 {
                        continue;
                    }
                    cov = div255_u32((cov as u32) * (ca as u32));
                }
                if cov == 0 {
                    continue;
                }
                let raw_tex = if use_area_box {
                    let u0 = (((cx as f32) - fitted.min_x) / fw).clamp(0.0, 1.0);
                    let u1 = ((((cx + 1) as f32) - fitted.min_x) / fw).clamp(0.0, 1.0);
                    sample_area_box_rgba(img, sx0 + u0 * sw, box_sy0, sx0 + u1 * sw, box_sy1)
                } else {
                    let u = (((cx as f32) + 0.5 - fitted.min_x) / fw).clamp(0.0, 1.0);
                    let src_x = sx0 + u * (sw - 1.0);
                    sample_bilinear_rgba(img, src_x, src_y)
                };
                let tex = apply_image_tint(raw_tex, opts.tint);
                let dst_idx = dst_row + (cx as usize) * 4;
                blend_pixel_rgba8(
                    &mut self.rgba[dst_idx..dst_idx + 4],
                    tex,
                    cov,
                    opts.blend_mode,
                );
            }
        }

        if let Some(refl) = reflection {
            if refl.opacity > 0.01 && refl.fade_height_ratio > 0.02 {
                let gap_px = refl.gap_pt * self.pt_to_px();
                let vis_rect = RectF32::from_xywh(
                    box_px.x0 as f32,
                    box_px.y0 as f32,
                    box_px.width() as f32,
                    box_px.height() as f32,
                );
                let refl_h = (vis_rect.height() * refl.fade_height_ratio.clamp(0.05, 1.0)).max(2.0);
                let refl_rect = RectF32::from_xywh(
                    vis_rect.min_x,
                    vis_rect.max_y + gap_px,
                    vis_rect.width(),
                    refl_h,
                );
                let rbox = IntRectPx::new(
                    refl_rect.min_x.floor() as i32,
                    refl_rect.min_y.floor() as i32,
                    refl_rect.max_x.ceil() as i32,
                    refl_rect.max_y.ceil() as i32,
                )
                .intersect(self.scissor);
                for cy_i in rbox.y0..rbox.y1 {
                    let cy = cy_i as u32;
                    let row_top = (cy as f32).max(refl_rect.min_y);
                    let row_bot = ((cy as f32) + 1.0).min(refl_rect.max_y);
                    let row_cov = (row_bot - row_top).clamp(0.0, 1.0);
                    if row_cov <= 0.0 {
                        continue;
                    }
                    let sample_y = 0.5 * (row_top + row_bot);
                    let t_fade = ((sample_y - refl_rect.min_y) / refl_h).clamp(0.0, 1.0);
                    let fade_curve = (1.0 - t_fade).powf(1.75);
                    let fade_a = (fade_curve * row_cov * refl.opacity * opacity * 255.0)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    if fade_a == 0 {
                        continue;
                    }
                    let mirror_y_px = vis_rect.max_y - t_fade * refl_h;
                    let v_mirror = ((mirror_y_px - fitted.min_y) / fh).clamp(0.0, 1.0);
                    let src_y = sy0 + v_mirror * (sh - 1.0);
                    let t0 = (((cy as f32) - refl_rect.min_y) / refl_h).clamp(0.0, 1.0);
                    let t1 = ((((cy + 1) as f32) - refl_rect.min_y) / refl_h).clamp(0.0, 1.0);
                    let vm0 = ((vis_rect.max_y - t1 * refl_h - fitted.min_y) / fh).clamp(0.0, 1.0);
                    let vm1 = ((vis_rect.max_y - t0 * refl_h - fitted.min_y) / fh).clamp(0.0, 1.0);
                    let r_sy0 = sy0 + vm0 * sh;
                    let r_sy1 = sy0 + vm1 * sh;
                    let dst_row = (cy as usize) * canvas_w * 4;
                    for cx_i in rbox.x0..rbox.x1 {
                        let cx = cx_i as u32;
                        let raw_tex = if use_area_box {
                            let u0 = (((cx as f32) - fitted.min_x) / fw).clamp(0.0, 1.0);
                            let u1 = ((((cx + 1) as f32) - fitted.min_x) / fw).clamp(0.0, 1.0);
                            sample_area_box_rgba(img, sx0 + u0 * sw, r_sy0, sx0 + u1 * sw, r_sy1)
                        } else {
                            let u = (((cx as f32) + 0.5 - fitted.min_x) / fw).clamp(0.0, 1.0);
                            let src_x = sx0 + u * (sw - 1.0);
                            sample_bilinear_rgba(img, src_x, src_y)
                        };
                        let tex = apply_image_tint(raw_tex, opts.tint);
                        let dst_idx = dst_row + (cx as usize) * 4;
                        blend_pixel_rgba8(
                            &mut self.rgba[dst_idx..dst_idx + 4],
                            tex,
                            fade_a,
                            BlendMode::SrcOver,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// Affine-transformed image blit supporting all `ImageFillTechnique` modes (`Tile`,
    /// `ScaleToFill`, `OriginalSize`, `Stretch`, `ScaleToFit`), `scale`, `fill_size_pt`, `tint`,
    /// `blend_mode`, and rotated/flipped reflections bounded by [`SecurityBudget`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn blit_rgba_image_affine_full(
        &mut self,
        img: &RasterImage,
        local_frame_pt: RectF32,
        world_xf: Affine2DQ26,
        crop_norm: Option<RectF32>,
        opts: ImageBlitOptions,
        opacity: f32,
        reflection: Option<ReflectionSpec>,
        budget: Option<&SecurityBudget>,
    ) -> Result<(), RasterError> {
        if let Some(b) = budget {
            b.validate()?;
        }
        let pt_px = self.pt_to_px();
        if world_xf.b_q16 == 0 && world_xf.c_q16 == 0 && world_xf.a_q16 > 0 && world_xf.d_q16 > 0 {
            let world_rect_pt =
                RectF32::from_q26(world_xf.transformed_aabb(local_frame_pt.to_q26()));
            let dst_px = RectF32::from_xywh(
                world_rect_pt.min_x * pt_px,
                world_rect_pt.min_y * pt_px,
                world_rect_pt.width() * pt_px,
                world_rect_pt.height() * pt_px,
            );
            return self
                .blit_rgba_image_full(img, dst_px, crop_norm, opts, opacity, reflection, budget);
        }
        if !local_frame_pt.is_valid()
            || local_frame_pt.width() < 0.25
            || local_frame_pt.height() < 0.25
            || img.width == 0
            || img.height == 0
            || self.scissor.is_empty()
        {
            return Ok(());
        }

        let cn = crop_norm.unwrap_or(RectF32::from_xywh(0.0, 0.0, 1.0, 1.0));
        let sx0 = cn.min_x.clamp(0.0, 1.0) * (img.width as f32);
        let sy0 = cn.min_y.clamp(0.0, 1.0) * (img.height as f32);
        let sw = (cn.width().clamp(0.01, 1.0) * (img.width as f32)).max(1.0);
        let sh = (cn.height().clamp(0.01, 1.0) * (img.height as f32)).max(1.0);
        let eff_scale = if opts.scale.is_finite() && opts.scale > 1.0e-3 {
            opts.scale.clamp(0.01, 64.0)
        } else {
            1.0
        };
        let inv_pt_px = 1.0 / pt_px.max(1.0e-4);
        let (nat_w_pt, nat_h_pt) = match opts.fill_size_pt {
            Some((fw_pt, fh_pt))
                if fw_pt.is_finite() && fh_pt.is_finite() && fw_pt > 0.1 && fh_pt > 0.1 =>
            {
                ((fw_pt * eff_scale).max(0.5), (fh_pt * eff_scale).max(0.5))
            }
            _ => (
                (sw * eff_scale * inv_pt_px).max(0.5),
                (sh * eff_scale * inv_pt_px).max(0.5),
            ),
        };

        let is_tile = opts.technique == ImageFillTechnique::Tile;
        if is_tile {
            let tiles_x = (local_frame_pt.width() / nat_w_pt).ceil().max(1.0) as u64;
            let tiles_y = (local_frame_pt.height() / nat_h_pt).ceil().max(1.0) as u64;
            let tile_count = tiles_x.saturating_mul(tiles_y);
            if let Some(b) = budget {
                let max_tiles = b.max_raster_path_segments().clamp(1, 16_384);
                if tile_count > (max_tiles as u64) {
                    b.check_raster_path_segments(tile_count.min(usize::MAX as u64) as usize)?;
                    return Err(RasterError::Budget(
                        pgx2_contracts::BudgetViolation::RasterFramebufferBudgetExceeded {
                            width: tiles_x.min(u32::MAX as u64) as u32,
                            height: tiles_y.min(u32::MAX as u64) as u32,
                            pixels: tile_count,
                            limit: max_tiles as u64,
                        },
                    ));
                }
            } else if tile_count > 16_384 {
                return Ok(());
            }
        }

        let fitted_local = if is_tile {
            local_frame_pt
        } else {
            compute_fitted_image_rect_scaled(
                local_frame_pt,
                sw,
                sh,
                nat_w_pt,
                nat_h_pt,
                opts.technique,
            )
        };
        let fw = fitted_local.width();
        let fh = fitted_local.height();
        if fw <= 1.0e-3 || fh <= 1.0e-3 {
            return Ok(());
        }

        let a = (world_xf.a_q16 as f32) / 65_536.0;
        let b = (world_xf.b_q16 as f32) / 65_536.0;
        let c = (world_xf.c_q16 as f32) / 65_536.0;
        let d = (world_xf.d_q16 as f32) / 65_536.0;
        let det = a * d - b * c;
        if det.abs() < 1.0e-6 {
            return Ok(());
        }
        let inv_det = 1.0 / det;
        let tx = world_xf.tx.to_pt_f32();
        let ty = world_xf.ty.to_pt_f32();

        let world_aabb = RectF32::from_q26(world_xf.transformed_aabb(local_frame_pt.to_q26()));
        let box_px = IntRectPx::new(
            (world_aabb.min_x * pt_px).floor() as i32,
            (world_aabb.min_y * pt_px).floor() as i32,
            (world_aabb.max_x * pt_px).ceil() as i32,
            (world_aabb.max_y * pt_px).ceil() as i32,
        )
        .intersect(self.scissor);
        if box_px.is_empty() {
            return Ok(());
        }

        let op_u8 = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        if op_u8 == 0 {
            return Ok(());
        }

        let need_refl = reflection.is_some_and(|r| r.opacity > 0.01 && r.fade_height_ratio > 0.02);
        let mut refl_capture: Option<RasterCanvas> = if need_refl {
            let bw = box_px.width();
            let bh = box_px.height();
            if bw > 0 && bh > 0 {
                let default_budget = SecurityBudget::strict_default();
                let eff_budget = budget.unwrap_or(&default_budget);
                RasterCanvas::new_rgba_exact_dpi(
                    bw,
                    bh,
                    self.dpi_f32,
                    ColorRgba8::TRANSPARENT,
                    eff_budget,
                )
                .ok()
            } else {
                None
            }
        } else {
            None
        };

        self.draw_calls += 1;
        let active_clip = self.clip_stack.last();
        let canvas_w = self.width as usize;

        let (denom_u, denom_v) = if is_tile {
            (nat_w_pt, nat_h_pt)
        } else {
            (fw, fh)
        };
        let d_sx_dx = (d * inv_det * inv_pt_px / denom_u) * sw;
        let d_sy_dx = (-b * inv_det * inv_pt_px / denom_v) * sh;
        let d_sx_dy = (-c * inv_det * inv_pt_px / denom_u) * sw;
        let d_sy_dy = (a * inv_det * inv_pt_px / denom_v) * sh;
        let foot_x = d_sx_dx.abs() + d_sx_dy.abs();
        let foot_y = d_sy_dx.abs() + d_sy_dy.abs();
        let use_area_box = foot_x > 1.8 || foot_y > 1.8;

        for cy_i in box_px.y0..box_px.y1 {
            let cy = cy_i as u32;
            let wy = ((cy as f32) + 0.5) * inv_pt_px - ty;
            let dst_row = (cy as usize) * canvas_w * 4;
            for cx_i in box_px.x0..box_px.x1 {
                let cx = cx_i as u32;
                let mut cov = op_u8;
                if let Some(clip) = active_clip {
                    let ca = clip.alpha_at_canvas(cx, cy);
                    if ca == 0 {
                        continue;
                    }
                    cov = div255_u32((cov as u32) * (ca as u32));
                }
                if cov == 0 {
                    continue;
                }
                let wx = ((cx as f32) + 0.5) * inv_pt_px - tx;
                let lx = (d * wx - c * wy) * inv_det;
                let ly = (-b * wx + a * wy) * inv_det;
                if active_clip.is_none()
                    && (lx < local_frame_pt.min_x
                        || lx > local_frame_pt.max_x
                        || ly < local_frame_pt.min_y
                        || ly > local_frame_pt.max_y)
                {
                    continue;
                }
                let (uc, vc) = if is_tile {
                    let tu = (lx - local_frame_pt.min_x).rem_euclid(nat_w_pt) / nat_w_pt;
                    let tv = (ly - local_frame_pt.min_y).rem_euclid(nat_h_pt) / nat_h_pt;
                    (tu.clamp(0.0, 1.0), tv.clamp(0.0, 1.0))
                } else {
                    let u = (lx - fitted_local.min_x) / fw;
                    let v = (ly - fitted_local.min_y) / fh;
                    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                        continue;
                    }
                    (u, v)
                };
                let raw_tex = if use_area_box {
                    let scx = sx0 + uc * sw;
                    let scy = sy0 + vc * sh;
                    sample_area_box_rgba(
                        img,
                        scx - 0.5 * foot_x,
                        scy - 0.5 * foot_y,
                        scx + 0.5 * foot_x,
                        scy + 0.5 * foot_y,
                    )
                } else {
                    sample_bilinear_rgba(img, sx0 + uc * (sw - 1.0), sy0 + vc * (sh - 1.0))
                };
                let tex = apply_image_tint(raw_tex, opts.tint);
                let dst_idx = dst_row + (cx as usize) * 4;
                blend_pixel_rgba8(
                    &mut self.rgba[dst_idx..dst_idx + 4],
                    tex,
                    cov,
                    opts.blend_mode,
                );
                if let Some(rc) = refl_capture.as_mut() {
                    let rx = (cx_i - box_px.x0) as usize;
                    let ry = (cy_i - box_px.y0) as usize;
                    let r_idx = (ry * (rc.width as usize) + rx) * 4;
                    let ca = active_clip
                        .map(|cl| cl.alpha_at_canvas(cx, cy))
                        .unwrap_or(255);
                    let ra = div255_u32((tex[3] as u32) * (ca as u32));
                    rc.rgba[r_idx] = tex[0];
                    rc.rgba[r_idx + 1] = tex[1];
                    rc.rgba[r_idx + 2] = tex[2];
                    rc.rgba[r_idx + 3] = ra;
                }
            }
        }

        if let (Some(refl), Some(rc)) = (reflection, refl_capture) {
            self.composite_canvas_reflection(&rc, box_px.x0, box_px.y1 as f32, refl, opacity);
        }
        Ok(())
    }

    pub fn into_raster_image(self) -> Result<RasterImage, RasterError> {
        let mut img = RasterImage::new_rgba(self.width, self.height, self.rgba)?;
        img.dpi = PhysicalDpi::sanitized(self.dpi as f32, self.dpi as f32);
        Ok(img)
    }
}

/// Extended image blitting options for fit mode, explicit fill size, scale, tint, and blend mode.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ImageBlitOptions {
    pub technique: ImageFillTechnique,
    pub scale: f32,
    pub fill_size_pt: Option<(f32, f32)>,
    pub tint: Option<ColorRgba8>,
    pub blend_mode: BlendMode,
}

impl Default for ImageBlitOptions {
    fn default() -> Self {
        Self {
            technique: ImageFillTechnique::Stretch,
            scale: 1.0,
            fill_size_pt: None,
            tint: None,
            blend_mode: BlendMode::SrcOver,
        }
    }
}

#[inline]
fn apply_image_tint(tex: [u8; 4], tint: Option<ColorRgba8>) -> [u8; 4] {
    let Some(t) = tint else {
        return tex;
    };
    if t.a == 0 || tex[3] == 0 {
        return tex;
    }
    let ta = t.a as u32;
    let inv = 255 - ta;
    [
        div255_u32((tex[0] as u32) * inv + (t.r as u32) * ta),
        div255_u32((tex[1] as u32) * inv + (t.g as u32) * ta),
        div255_u32((tex[2] as u32) * inv + (t.b as u32) * ta),
        tex[3],
    ]
}

fn compute_fitted_image_rect_scaled(
    dst: RectF32,
    src_w: f32,
    src_h: f32,
    nat_w: f32,
    nat_h: f32,
    tech: ImageFillTechnique,
) -> RectF32 {
    let dw = dst.width().max(1.0);
    let dh = dst.height().max(1.0);
    match tech {
        ImageFillTechnique::Stretch | ImageFillTechnique::Tile => dst,
        ImageFillTechnique::ScaleToFit => {
            let scale = (dw / src_w.max(1.0)).min(dh / src_h.max(1.0));
            let fw = src_w * scale;
            let fh = src_h * scale;
            let ox = dst.min_x + 0.5 * (dw - fw);
            let oy = dst.min_y + 0.5 * (dh - fh);
            RectF32::from_xywh(ox, oy, fw, fh)
        }
        ImageFillTechnique::ScaleToFill => {
            let scale = (dw / src_w.max(1.0)).max(dh / src_h.max(1.0));
            let fw = src_w * scale;
            let fh = src_h * scale;
            let ox = dst.min_x + 0.5 * (dw - fw);
            let oy = dst.min_y + 0.5 * (dh - fh);
            RectF32::from_xywh(ox, oy, fw, fh)
        }
        ImageFillTechnique::OriginalSize => {
            let fw = nat_w.max(1.0);
            let fh = nat_h.max(1.0);
            let ox = dst.min_x + 0.5 * (dw - fw);
            let oy = dst.min_y + 0.5 * (dh - fh);
            RectF32::from_xywh(ox, oy, fw, fh)
        }
    }
}

/// Samples a straight-RGBA8 image using premultiplied-alpha bilinear interpolation so
/// transparent PNG edges never bleed dark or bright halo fringes.
#[inline]
fn sample_bilinear_rgba(img: &RasterImage, sx: f32, sy: f32) -> [u8; 4] {
    let x = sx.clamp(0.0, (img.width.saturating_sub(1)) as f32);
    let y = sy.clamp(0.0, (img.height.saturating_sub(1)) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(img.width.saturating_sub(1));
    let y1 = (y0 + 1).min(img.height.saturating_sub(1));
    let fx = x - (x0 as f32);
    let fy = y - (y0 as f32);

    let p00 = img.pixel_rgba(x0, y0);
    let p10 = img.pixel_rgba(x1, y0);
    let p01 = img.pixel_rgba(x0, y1);
    let p11 = img.pixel_rgba(x1, y1);

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let wa00 = w00 * (p00[3] as f32);
    let wa10 = w10 * (p10[3] as f32);
    let wa01 = w01 * (p01[3] as f32);
    let wa11 = w11 * (p11[3] as f32);

    let sum_a = wa00 + wa10 + wa01 + wa11;
    if sum_a <= 1.0e-5 {
        return [0, 0, 0, 0];
    }
    let inv_a = 1.0 / sum_a;
    let r = (wa00 * (p00[0] as f32)
        + wa10 * (p10[0] as f32)
        + wa01 * (p01[0] as f32)
        + wa11 * (p11[0] as f32))
        * inv_a;
    let g = (wa00 * (p00[1] as f32)
        + wa10 * (p10[1] as f32)
        + wa01 * (p01[1] as f32)
        + wa11 * (p11[1] as f32))
        * inv_a;
    let b = (wa00 * (p00[2] as f32)
        + wa10 * (p10[2] as f32)
        + wa01 * (p01[2] as f32)
        + wa11 * (p11[2] as f32))
        * inv_a;
    [
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
        sum_a.round().clamp(0.0, 255.0) as u8,
    ]
}

/// Integrates exact premultiplied-alpha box area over `[x0, x1] x [y0, y1]` for aliasing-free downsampling.
#[inline]
fn sample_area_box_rgba(img: &RasterImage, x0: f32, y0: f32, x1: f32, y1: f32) -> [u8; 4] {
    let max_x = img.width as f32;
    let max_y = img.height as f32;
    let rx0 = x0.clamp(0.0, max_x);
    let ry0 = y0.clamp(0.0, max_y);
    let rx1 = x1.clamp(rx0, max_x);
    let ry1 = y1.clamp(ry0, max_y);
    if rx1 <= rx0 + 1.0e-5 || ry1 <= ry0 + 1.0e-5 {
        return sample_bilinear_rgba(img, 0.5 * (rx0 + rx1), 0.5 * (ry0 + ry1));
    }

    let ix0 = (rx0.floor() as u32).min(img.width.saturating_sub(1));
    let iy0 = (ry0.floor() as u32).min(img.height.saturating_sub(1));
    let ix1 = (rx1.ceil() as u32).clamp(ix0 + 1, img.width);
    let iy1 = (ry1.ceil() as u32).clamp(iy0 + 1, img.height);
    let w_stride = img.width as usize;

    let mut sum_w = 0.0f32;
    let mut sum_a = 0.0f32;
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;

    for sy in iy0..iy1 {
        let fy0 = (sy as f32).max(ry0);
        let fy1 = ((sy + 1) as f32).min(ry1);
        let wy = fy1 - fy0;
        if wy <= 0.0 {
            continue;
        }
        let row_off = (sy as usize) * w_stride * 4;
        for sx in ix0..ix1 {
            let fx0 = (sx as f32).max(rx0);
            let fx1 = ((sx + 1) as f32).min(rx1);
            let w = wy * (fx1 - fx0);
            if w <= 0.0 {
                continue;
            }
            let idx = row_off + (sx as usize) * 4;
            let a = img.rgba[idx + 3] as f32;
            let wa = w * a;
            sum_w += w;
            sum_a += wa;
            sum_r += wa * (img.rgba[idx] as f32);
            sum_g += wa * (img.rgba[idx + 1] as f32);
            sum_b += wa * (img.rgba[idx + 2] as f32);
        }
    }

    if sum_w <= 1.0e-6 {
        return [0, 0, 0, 0];
    }
    let out_a = (sum_a / sum_w).round().clamp(0.0, 255.0) as u8;
    if sum_a <= 1.0e-5 {
        return [0, 0, 0, 0];
    }
    let inv_a = 1.0 / sum_a;
    [
        (sum_r * inv_a).round().clamp(0.0, 255.0) as u8,
        (sum_g * inv_a).round().clamp(0.0, 255.0) as u8,
        (sum_b * inv_a).round().clamp(0.0, 255.0) as u8,
        out_a,
    ]
}
