#![forbid(unsafe_code)]

use crate::RasterImage;
use pgx2_contracts::fnv1a64_fingerprint;

/// Represents `ImageAdjustments` (image adjustments) in `color_ops`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageAdjustments {
    pub exposure_ev: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub temperature: f32,
    pub tint: f32,
    pub black_point: f32,
    pub white_point: f32,
    pub gamma: f32,
    pub sharpen: f32,
}

impl Default for ImageAdjustments {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            brightness: 0.0,
            temperature: 0.0,
            tint: 0.0,
            black_point: 0.0,
            white_point: 1.0,
            gamma: 1.0,
            sharpen: 0.0,
        }
    }
}

impl ImageAdjustments {
    /// Returns whether `ImageAdjustments` satisfies `is_identity`.
    pub fn is_identity(&self) -> bool {
        self.exposure_ev.abs() < 1e-4
            && self.contrast.abs() < 1e-4
            && self.saturation.abs() < 1e-4
            && self.brightness.abs() < 1e-4
            && self.temperature.abs() < 1e-4
            && self.tint.abs() < 1e-4
            && self.black_point.abs() < 1e-4
            && (self.white_point - 1.0).abs() < 1e-4
            && (self.gamma - 1.0).abs() < 1e-4
            && self.sharpen.abs() < 1e-4
    }
}

#[inline]
fn srgb_to_linear(u: u8) -> f32 {
    let v = (u as f32) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb(l: f32) -> u8 {
    let c = l.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Computes or performs `apply_image_adjustments` in `color_ops`.
pub fn apply_image_adjustments(img: &RasterImage, adj: &ImageAdjustments) -> RasterImage {
    if adj.is_identity() {
        return img.clone();
    }
    let w = img.width as usize;
    let h = img.height as usize;
    let mut out = img.rgba.clone();

    let exp_mul = (2.0f32).powf(adj.exposure_ev.clamp(-6.0, 6.0));
    let contrast_mul = (1.0 + adj.contrast.clamp(-1.0, 2.0)).max(0.0);
    let sat_mul = (1.0 + adj.saturation.clamp(-1.0, 2.0)).max(0.0);
    let bright_off = adj.brightness.clamp(-1.0, 1.0);
    let bp = adj.black_point.clamp(0.0, 0.98);
    let wp = adj.white_point.clamp(bp + 0.01, 1.0);
    let inv_span = 1.0 / (wp - bp);
    let inv_gamma = 1.0 / adj.gamma.clamp(0.1, 5.0);
    let temp = adj.temperature.clamp(-1.0, 1.0) * 0.14;
    let tint = adj.tint.clamp(-1.0, 1.0) * 0.10;

    for px in out.as_chunks_mut::<4>().0 {
        let mut r = srgb_to_linear(px[0]) * exp_mul + temp;
        let mut g = srgb_to_linear(px[1]) * exp_mul - tint;
        let mut b = srgb_to_linear(px[2]) * exp_mul - temp + tint * 0.5;

        r = ((r - bp) * inv_span).clamp(0.0, 1.0);
        g = ((g - bp) * inv_span).clamp(0.0, 1.0);
        b = ((b - bp) * inv_span).clamp(0.0, 1.0);

        if (inv_gamma - 1.0).abs() > 1e-4 {
            r = r.powf(inv_gamma);
            g = g.powf(inv_gamma);
            b = b.powf(inv_gamma);
        }

        r = (r - 0.5) * contrast_mul + 0.5 + bright_off;
        g = (g - 0.5) * contrast_mul + 0.5 + bright_off;
        b = (b - 0.5) * contrast_mul + 0.5 + bright_off;

        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = luma + (r - luma) * sat_mul;
        g = luma + (g - luma) * sat_mul;
        b = luma + (b - luma) * sat_mul;

        px[0] = linear_to_srgb(r);
        px[1] = linear_to_srgb(g);
        px[2] = linear_to_srgb(b);
    }

    if adj.sharpen > 1e-3 && w >= 3 && h >= 3 {
        let amount = adj.sharpen.clamp(0.0, 2.0);
        let src = out.clone();
        for y in 1..(h - 1) {
            for x in 1..(w - 1) {
                let c_idx = (y * w + x) * 4;
                let n_idx = ((y - 1) * w + x) * 4;
                let s_idx = ((y + 1) * w + x) * 4;
                let w_idx = (y * w + (x - 1)) * 4;
                let e_idx = (y * w + (x + 1)) * 4;
                for ch in 0..3 {
                    let center = src[c_idx + ch] as f32;
                    let lap = 4.0 * center
                        - (src[n_idx + ch] as f32)
                        - (src[s_idx + ch] as f32)
                        - (src[w_idx + ch] as f32)
                        - (src[e_idx + ch] as f32);
                    out[c_idx + ch] =
                        (center + amount * 0.35 * lap).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    let mut res = img.clone();
    res.rgba = out;
    res
}

/// Computes or performs `premultiply_alpha_in_place` in `color_ops`.
pub fn premultiply_alpha_in_place(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a < 255 {
            px[0] = (((px[0] as u32) * a + 127) / 255) as u8;
            px[1] = (((px[1] as u32) * a + 127) / 255) as u8;
            px[2] = (((px[2] as u32) * a + 127) / 255) as u8;
        }
    }
}

/// Computes or performs `unpremultiply_alpha_in_place` in `color_ops`.
pub fn unpremultiply_alpha_in_place(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            px[0] = (((px[0] as u32) * 255 + a / 2) / a).min(255) as u8;
            px[1] = (((px[1] as u32) * 255 + a / 2) / a).min(255) as u8;
            px[2] = (((px[2] as u32) * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

/// Computes or performs `compute_psnr_rgba_db` in `color_ops`.
pub fn compute_psnr_rgba_db(a: &[u8], b: &[u8], compare_alpha: bool) -> f64 {
    let n_px = (a.len().min(b.len())) / 4;
    if n_px == 0 {
        return 0.0;
    }
    let ch_cnt = if compare_alpha { 4usize } else { 3usize };
    let mut sq_err = 0u64;
    for i in 0..n_px {
        let base = i * 4;
        for c in 0..ch_cnt {
            let d = (a[base + c] as i64) - (b[base + c] as i64);
            sq_err += (d * d) as u64;
        }
    }
    if sq_err == 0 {
        return 99.0;
    }
    let mse = (sq_err as f64) / ((n_px * ch_cnt) as f64);
    10.0 * ((255.0 * 255.0) / mse).log10()
}

/// Computes or performs `pixel_fingerprint_fnv1a64` in `color_ops`.
pub fn pixel_fingerprint_fnv1a64(img: &RasterImage) -> u64 {
    let mut h = fnv1a64_fingerprint(&img.width.to_le_bytes());
    h ^= fnv1a64_fingerprint(&img.height.to_le_bytes());
    h.wrapping_mul(0x0100_0000_01B3) ^ fnv1a64_fingerprint(&img.rgba)
}
