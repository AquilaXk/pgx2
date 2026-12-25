#![forbid(unsafe_code)]

use crate::header::ImageError;
use crate::RasterImage;

/// Enumerates `ResampleFilter` variants for `resample`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResampleFilter {
    Nearest,
    Bilinear,
    BoxArea,
    Lanczos2,
}

/// Enumerates `ImageScaleFit` variants for `resample`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImageScaleFit {
    StretchToFill,
    ScaleToFit,
    ScaleToFillCrop,
    OriginalSizeCentered,
}

/// Computes or performs `solve_fitted_rect_pt` in `resample`.
pub fn solve_fitted_rect_pt(
    src_w_px: u32,
    src_h_px: u32,
    box_x: f32,
    box_y: f32,
    box_w: f32,
    box_h: f32,
    mode: ImageScaleFit,
) -> (f32, f32, f32, f32) {
    if src_w_px == 0 || src_h_px == 0 || box_w <= 0.0 || box_h <= 0.0 {
        return (box_x, box_y, box_w.max(1.0), box_h.max(1.0));
    }
    let sw = src_w_px as f32;
    let sh = src_h_px as f32;
    match mode {
        ImageScaleFit::StretchToFill => (box_x, box_y, box_w, box_h),
        ImageScaleFit::ScaleToFit => {
            let scale = (box_w / sw).min(box_h / sh);
            let rw = sw * scale;
            let rh = sh * scale;
            (
                box_x + (box_w - rw) * 0.5,
                box_y + (box_h - rh) * 0.5,
                rw,
                rh,
            )
        }
        ImageScaleFit::ScaleToFillCrop => {
            let scale = (box_w / sw).max(box_h / sh);
            let rw = sw * scale;
            let rh = sh * scale;
            (
                box_x + (box_w - rw) * 0.5,
                box_y + (box_h - rh) * 0.5,
                rw,
                rh,
            )
        }
        ImageScaleFit::OriginalSizeCentered => (
            box_x + (box_w - sw) * 0.5,
            box_y + (box_h - sh) * 0.5,
            sw,
            sh,
        ),
    }
}

/// Computes or performs `crop_rgba_image` in `resample`.
pub fn crop_rgba_image(
    img: &RasterImage,
    x: u32,
    y: u32,
    crop_w: u32,
    crop_h: u32,
) -> Result<RasterImage, ImageError> {
    if crop_w == 0 || crop_h == 0 || x >= img.width || y >= img.height {
        return Err(ImageError::InvalidDimensions {
            width: crop_w,
            height: crop_h,
        });
    }
    let ew = crop_w.min(img.width - x) as usize;
    let eh = crop_h.min(img.height - y) as usize;
    let sw = img.width as usize;
    let mut dst = vec![0u8; ew * eh * 4];
    for ry in 0..eh {
        let s_off = ((y as usize + ry) * sw + (x as usize)) * 4;
        let d_off = ry * ew * 4;
        dst[d_off..d_off + ew * 4].copy_from_slice(&img.rgba[s_off..s_off + ew * 4]);
    }
    let mut out = img.clone();
    out.width = ew as u32;
    out.height = eh as u32;
    out.rgba = dst;
    Ok(out)
}

#[inline]
fn sinc_pi(x: f32) -> f32 {
    if x.abs() < 1e-6 {
        1.0
    } else {
        let px = x * std::f32::consts::PI;
        px.sin() / px
    }
}

#[inline]
fn lanczos2_weight(x: f32) -> f32 {
    let ax = x.abs();
    if ax >= 2.0 {
        0.0
    } else {
        sinc_pi(x) * sinc_pi(x * 0.5)
    }
}

/// Computes or performs `resample_rgba_image` in `resample`.
pub fn resample_rgba_image(
    img: &RasterImage,
    dst_w: u32,
    dst_h: u32,
    filter: ResampleFilter,
) -> Result<RasterImage, ImageError> {
    if dst_w == 0 || dst_h == 0 {
        return Err(ImageError::InvalidDimensions {
            width: dst_w,
            height: dst_h,
        });
    }
    if dst_w == img.width && dst_h == img.height {
        return Ok(img.clone());
    }

    let sw = img.width as usize;
    let sh = img.height as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let src = &img.rgba;
    let mut dst = vec![0u8; dw * dh * 4];

    match filter {
        ResampleFilter::Nearest => {
            for dy in 0..dh {
                let sy = ((dy * sh) / dh).min(sh - 1);
                for dx in 0..dw {
                    let sx = ((dx * sw) / dw).min(sw - 1);
                    let so = (sy * sw + sx) * 4;
                    let doff = (dy * dw + dx) * 4;
                    dst[doff..doff + 4].copy_from_slice(&src[so..so + 4]);
                }
            }
        }
        ResampleFilter::Bilinear => {
            let scale_x = (sw as f32) / (dw as f32);
            let scale_y = (sh as f32) / (dh as f32);
            for dy in 0..dh {
                let fy = ((dy as f32) + 0.5) * scale_y - 0.5;
                let y0 = (fy.floor() as isize).clamp(0, (sh - 1) as isize) as usize;
                let y1 = (y0 + 1).min(sh - 1);
                let wy = (fy - (fy.floor())).clamp(0.0, 1.0);
                for dx in 0..dw {
                    let fx = ((dx as f32) + 0.5) * scale_x - 0.5;
                    let x0 = (fx.floor() as isize).clamp(0, (sw - 1) as isize) as usize;
                    let x1 = (x0 + 1).min(sw - 1);
                    let wx = (fx - (fx.floor())).clamp(0.0, 1.0);

                    let p00 = (y0 * sw + x0) * 4;
                    let p10 = (y0 * sw + x1) * 4;
                    let p01 = (y1 * sw + x0) * 4;
                    let p11 = (y1 * sw + x1) * 4;
                    let doff = (dy * dw + dx) * 4;

                    for c in 0..4 {
                        let top = (src[p00 + c] as f32) * (1.0 - wx) + (src[p10 + c] as f32) * wx;
                        let bot = (src[p01 + c] as f32) * (1.0 - wx) + (src[p11 + c] as f32) * wx;
                        let v = top * (1.0 - wy) + bot * wy;
                        dst[doff + c] = v.round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        ResampleFilter::BoxArea => {
            for dy in 0..dh {
                let sy0 = (dy * sh) / dh;
                let sy1 = ((dy + 1) * sh).div_ceil(dh).max(sy0 + 1).min(sh);
                for dx in 0..dw {
                    let sx0 = (dx * sw) / dw;
                    let sx1 = ((dx + 1) * sw).div_ceil(dw).max(sx0 + 1).min(sw);
                    let mut acc = [0u64; 4];
                    let mut cnt = 0u64;
                    for sy in sy0..sy1 {
                        for sx in sx0..sx1 {
                            let so = (sy * sw + sx) * 4;
                            acc[0] += src[so] as u64;
                            acc[1] += src[so + 1] as u64;
                            acc[2] += src[so + 2] as u64;
                            acc[3] += src[so + 3] as u64;
                            cnt += 1;
                        }
                    }
                    let doff = (dy * dw + dx) * 4;
                    let c = cnt.max(1);
                    dst[doff] = ((acc[0] + c / 2) / c) as u8;
                    dst[doff + 1] = ((acc[1] + c / 2) / c) as u8;
                    dst[doff + 2] = ((acc[2] + c / 2) / c) as u8;
                    dst[doff + 3] = ((acc[3] + c / 2) / c) as u8;
                }
            }
        }
        ResampleFilter::Lanczos2 => {
            let mut horiz = vec![0.0f32; dw * sh * 4];
            let scale_x = (sw as f32) / (dw as f32);
            let support_x = scale_x.max(1.0);
            let radius_x = 2.0 * support_x;

            for dx in 0..dw {
                let center_x = ((dx as f32) + 0.5) * scale_x - 0.5;
                let left = ((center_x - radius_x).ceil() as isize).max(0) as usize;
                let right = ((center_x + radius_x).floor() as isize)
                    .min((sw - 1) as isize)
                    .max(0) as usize;
                let mut weights = Vec::with_capacity(right.saturating_sub(left) + 1);
                let mut w_sum = 0.0f32;
                for sx in left..=right {
                    let wt = lanczos2_weight(((sx as f32) - center_x) / support_x);
                    weights.push((sx, wt));
                    w_sum += wt;
                }
                let inv_w = if w_sum.abs() > 1e-6 { 1.0 / w_sum } else { 1.0 };

                for sy in 0..sh {
                    let mut acc = [0.0f32; 4];
                    for &(sx, wt) in &weights {
                        let so = (sy * sw + sx) * 4;
                        acc[0] += (src[so] as f32) * wt;
                        acc[1] += (src[so + 1] as f32) * wt;
                        acc[2] += (src[so + 2] as f32) * wt;
                        acc[3] += (src[so + 3] as f32) * wt;
                    }
                    let ho = (sy * dw + dx) * 4;
                    horiz[ho] = acc[0] * inv_w;
                    horiz[ho + 1] = acc[1] * inv_w;
                    horiz[ho + 2] = acc[2] * inv_w;
                    horiz[ho + 3] = acc[3] * inv_w;
                }
            }

            let scale_y = (sh as f32) / (dh as f32);
            let support_y = scale_y.max(1.0);
            let radius_y = 2.0 * support_y;

            for dy in 0..dh {
                let center_y = ((dy as f32) + 0.5) * scale_y - 0.5;
                let top = ((center_y - radius_y).ceil() as isize).max(0) as usize;
                let bot = ((center_y + radius_y).floor() as isize)
                    .min((sh - 1) as isize)
                    .max(0) as usize;
                let mut weights = Vec::with_capacity(bot.saturating_sub(top) + 1);
                let mut w_sum = 0.0f32;
                for sy in top..=bot {
                    let wt = lanczos2_weight(((sy as f32) - center_y) / support_y);
                    weights.push((sy, wt));
                    w_sum += wt;
                }
                let inv_w = if w_sum.abs() > 1e-6 { 1.0 / w_sum } else { 1.0 };

                for dx in 0..dw {
                    let mut acc = [0.0f32; 4];
                    for &(sy, wt) in &weights {
                        let ho = (sy * dw + dx) * 4;
                        acc[0] += horiz[ho] * wt;
                        acc[1] += horiz[ho + 1] * wt;
                        acc[2] += horiz[ho + 2] * wt;
                        acc[3] += horiz[ho + 3] * wt;
                    }
                    let doff = (dy * dw + dx) * 4;
                    dst[doff] = (acc[0] * inv_w).round().clamp(0.0, 255.0) as u8;
                    dst[doff + 1] = (acc[1] * inv_w).round().clamp(0.0, 255.0) as u8;
                    dst[doff + 2] = (acc[2] * inv_w).round().clamp(0.0, 255.0) as u8;
                    dst[doff + 3] = (acc[3] * inv_w).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    let mut out = img.clone();
    out.width = dst_w;
    out.height = dst_h;
    out.rgba = dst;
    Ok(out)
}
