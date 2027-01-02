#![forbid(unsafe_code)]

//! Extended drawable rasterization helpers: raw `ImageAdjustments`, native `LineEndArchive`
//! arrowheads, shape rich text (`TSWP`), drawable titles/captions, movie poster placeholders,
//! and tight world-space bounding boxes for isolated group opacity and reflections.

use crate::paint_blend::{BlendMode, PaintShader, RasterCanvas, StrokeStylePx};
use crate::subpixel_edge::{IntRectPx, RasterError, RasterPath2D};
use pgx2_contracts::{Affine2DQ26, SecurityBudget};
use pgx2_drawable::{
    ArrowheadKind, BezierPath, ColorRgba8, DrawableCaptionMeta, DrawableContent, DrawableFill,
    DrawableNode, DrawableStroke, ExtendedImageAdjustments, FillRule, LineCap, LineJoin,
    NativeLineEndSpec, PathVerb, PointF32, RectF32, ShapeRichText, ShapeRichTextRun,
    ShapeTextAlignment,
};
use pgx2_image::{apply_image_adjustments, ImageAdjustments, RasterImage};
use pgx2_layout::PageScene;
use std::collections::BTreeMap;

use super::primitives::draw_line_px;
use super::text_render::{
    measure_text_run_styled_px, render_text_run_styled, render_text_run_styled_rotated,
    snap_baseline_px,
};
use super::tiles::RasterConfig;

const MAX_ADJUSTMENT_CACHE_ENTRIES: usize = 64;
const MAX_SHAPE_RICH_PARAGRAPHS: usize = 256;
const MAX_SHAPE_RICH_LINES: usize = 512;

/// Computes a deterministic cache key hash for basic + extended image adjustments.
pub(crate) fn image_adjustments_cache_key(
    base_asset: &str,
    adj: &ImageAdjustments,
    ext: &ExtendedImageAdjustments,
) -> String {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    let mix_f32 = |acc: &mut u64, v: f32| {
        let bits = if v == 0.0 { 0u32 } else { v.to_bits() };
        for b in bits.to_le_bytes() {
            *acc ^= b as u64;
            *acc = acc.wrapping_mul(0x0100_0000_01B3);
        }
    };
    mix_f32(&mut h, adj.exposure_ev);
    mix_f32(&mut h, adj.contrast);
    mix_f32(&mut h, adj.saturation);
    mix_f32(&mut h, adj.brightness);
    mix_f32(&mut h, adj.temperature);
    mix_f32(&mut h, adj.tint);
    mix_f32(&mut h, adj.black_point);
    mix_f32(&mut h, adj.white_point);
    mix_f32(&mut h, adj.gamma);
    mix_f32(&mut h, adj.sharpen);
    mix_f32(&mut h, ext.highlights);
    mix_f32(&mut h, ext.shadows);
    mix_f32(&mut h, ext.denoise);
    h ^= u64::from(ext.enhance);
    h = h.wrapping_mul(0x0100_0000_01B3);
    format!("{}#adj:{:016x}", base_asset, h)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if span.abs() < 1.0e-6 {
        return 0.0;
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Applies raw basic `ImageAdjustments` plus extended `f4` highlights, `f5` shadows,
/// `f7` denoise, and `f13` auto-enhance to an unbaked image under `SecurityBudget`.
pub(crate) fn apply_raw_image_adjustments(
    img: &RasterImage,
    adj: &ImageAdjustments,
    ext: &ExtendedImageAdjustments,
    budget: &SecurityBudget,
) -> Result<RasterImage, RasterError> {
    budget.validate()?;
    budget.check_raster_framebuffer(img.width.max(1), img.height.max(1))?;

    let mut out_img = if !adj.is_identity() {
        apply_image_adjustments(img, adj)
    } else {
        img.clone()
    };
    if ext.is_identity() || out_img.rgba.is_empty() {
        return Ok(out_img);
    }

    if ext.enhance {
        let mut hist = [0u64; 256];
        let mut total = 0u64;
        for px in out_img.rgba.as_chunks::<4>().0 {
            if px[3] > 0 {
                let luma =
                    ((77u32 * (px[0] as u32) + 150u32 * (px[1] as u32) + 29u32 * (px[2] as u32))
                        >> 8)
                        .min(255) as usize;
                hist[luma] += 1;
                total += 1;
            }
        }
        if total > 16 {
            let lo_thresh = (total / 100).max(1);
            let hi_thresh = total.saturating_sub(lo_thresh);
            let mut acc = 0u64;
            let mut lo_bin = 0u8;
            let mut hi_bin = 255u8;
            for (bin, &cnt) in hist.iter().enumerate() {
                let prev = acc;
                acc += cnt;
                if prev < lo_thresh && acc >= lo_thresh {
                    lo_bin = bin as u8;
                }
                if prev < hi_thresh && acc >= hi_thresh {
                    hi_bin = bin as u8;
                    break;
                }
            }
            if hi_bin > lo_bin.saturating_add(8) {
                let lo_f = lo_bin as f32;
                let inv_span = 255.0 / ((hi_bin - lo_bin) as f32);
                for px in out_img.rgba.as_chunks_mut::<4>().0 {
                    if px[3] > 0 {
                        for ch in px.iter_mut().take(3) {
                            let stretched = ((*ch as f32) - lo_f) * inv_span;
                            *ch = stretched.round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
        }
    }

    let hi = ext.highlights.clamp(-1.0, 1.0);
    let sh = ext.shadows.clamp(-1.0, 1.0);
    if hi.abs() > 1.0e-4 || sh.abs() > 1.0e-4 {
        for px in out_img.rgba.as_chunks_mut::<4>().0 {
            if px[3] == 0 {
                continue;
            }
            let r = (px[0] as f32) / 255.0;
            let g = (px[1] as f32) / 255.0;
            let b = (px[2] as f32) / 255.0;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let hi_w = smoothstep(0.42, 0.98, luma);
            let sh_w = smoothstep(0.58, 0.02, luma);
            let delta = hi * 0.35 * hi_w + sh * 0.35 * sh_w;
            px[0] = ((r + delta).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[1] = ((g + delta).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[2] = ((b + delta).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    let denoise = ext.denoise.clamp(0.0, 1.0);
    let w = out_img.width as usize;
    let h = out_img.height as usize;
    if denoise > 1.0e-3 && w >= 3 && h >= 3 {
        let src = out_img.rgba.clone();
        let sigma_range = 18.0 + 46.0 * denoise;
        let inv_2sig2 = 1.0 / (2.0 * sigma_range * sigma_range);
        let blend = (denoise * 0.85).clamp(0.0, 0.85);
        for y in 1..(h - 1) {
            for x in 1..(w - 1) {
                let c_idx = (y * w + x) * 4;
                if src[c_idx + 3] == 0 {
                    continue;
                }
                let cr = src[c_idx] as f32;
                let cg = src[c_idx + 1] as f32;
                let cb = src[c_idx + 2] as f32;
                let mut sum_w = 1.0f32;
                let mut sum_r = cr;
                let mut sum_g = cg;
                let mut sum_b = cb;
                for dy in -1isize..=1 {
                    let ny = (y as isize + dy) as usize;
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = (x as isize + dx) as usize;
                        let n_idx = (ny * w + nx) * 4;
                        if src[n_idx + 3] == 0 {
                            continue;
                        }
                        let nr = src[n_idx] as f32;
                        let ng = src[n_idx + 1] as f32;
                        let nb = src[n_idx + 2] as f32;
                        let dr = nr - cr;
                        let dg = ng - cg;
                        let db = nb - cb;
                        let dist_sq = dr * dr + dg * dg + db * db;
                        let spatial = if dx == 0 || dy == 0 { 0.5 } else { 0.25 };
                        let w_val = spatial * (-dist_sq * inv_2sig2).exp();
                        sum_w += w_val;
                        sum_r += nr * w_val;
                        sum_g += ng * w_val;
                        sum_b += nb * w_val;
                    }
                }
                let fr = sum_r / sum_w;
                let fg = sum_g / sum_w;
                let fb = sum_b / sum_w;
                out_img.rgba[c_idx] = (cr + (fr - cr) * blend).round().clamp(0.0, 255.0) as u8;
                out_img.rgba[c_idx + 1] = (cg + (fg - cg) * blend).round().clamp(0.0, 255.0) as u8;
                out_img.rgba[c_idx + 2] = (cb + (fb - cb) * blend).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    Ok(out_img)
}

/// Inserts an adjusted image into `media_cache` with a bounded cache size and returns a reference.
pub(crate) fn cache_adjusted_image(
    cache: &mut BTreeMap<String, RasterImage>,
    key: String,
    img: RasterImage,
) -> Option<&RasterImage> {
    if cache.len() >= MAX_ADJUSTMENT_CACHE_ENTRIES && !cache.contains_key(&key) {
        if let Some(first_adj) = cache.keys().find(|k| k.contains("#adj:")).cloned() {
            cache.remove(&first_adj);
        }
    }
    cache.insert(key.clone(), img);
    cache.get(&key)
}

/// Extracts `(start_pt, start_dir_into_tip, end_pt, end_dir_into_tip)` for an open Bezier path
/// (straight lines, curves, and polylines). Returns `None` for closed or degenerate paths.
pub(crate) fn extract_open_bezier_endpoints(
    path: &BezierPath,
) -> Option<(PointF32, PointF32, PointF32, PointF32)> {
    if path.verbs.len() < 2 {
        return None;
    }
    if path.verbs.iter().any(|v| matches!(v, PathVerb::Close)) {
        return None;
    }
    let mut start_pt = None;
    let mut first_dir = None;
    let mut cur = PointF32::ZERO;
    let mut end_pt = None;
    let mut last_dir = None;

    for verb in &path.verbs {
        match *verb {
            PathVerb::MoveTo(p) => {
                if start_pt.is_none() {
                    start_pt = Some(p);
                }
                cur = p;
            }
            PathVerb::LineTo(p) => {
                let d = p.sub(cur).normalized();
                if d.length_sq() > 1.0e-4 {
                    if first_dir.is_none() {
                        first_dir = Some(d.scale(-1.0));
                    }
                    last_dir = Some(d);
                    end_pt = Some(p);
                }
                cur = p;
            }
            PathVerb::QuadTo { ctrl: c, to: p } => {
                let d0 = c.sub(cur).normalized();
                let d0_eff = if d0.length_sq() > 1.0e-4 {
                    d0
                } else {
                    p.sub(cur).normalized()
                };
                if first_dir.is_none() && d0_eff.length_sq() > 1.0e-4 {
                    first_dir = Some(d0_eff.scale(-1.0));
                }
                let d1 = p.sub(c).normalized();
                let d1_eff = if d1.length_sq() > 1.0e-4 {
                    d1
                } else {
                    p.sub(cur).normalized()
                };
                if d1_eff.length_sq() > 1.0e-4 {
                    last_dir = Some(d1_eff);
                    end_pt = Some(p);
                }
                cur = p;
            }
            PathVerb::CubicTo {
                ctrl1: c1,
                ctrl2: c2,
                to: p,
            } => {
                let d0 = {
                    let a = c1.sub(cur).normalized();
                    if a.length_sq() > 1.0e-4 {
                        a
                    } else {
                        let b = c2.sub(cur).normalized();
                        if b.length_sq() > 1.0e-4 {
                            b
                        } else {
                            p.sub(cur).normalized()
                        }
                    }
                };
                if first_dir.is_none() && d0.length_sq() > 1.0e-4 {
                    first_dir = Some(d0.scale(-1.0));
                }
                let d1 = {
                    let a = p.sub(c2).normalized();
                    if a.length_sq() > 1.0e-4 {
                        a
                    } else {
                        let b = p.sub(c1).normalized();
                        if b.length_sq() > 1.0e-4 {
                            b
                        } else {
                            p.sub(cur).normalized()
                        }
                    }
                };
                if d1.length_sq() > 1.0e-4 {
                    last_dir = Some(d1);
                    end_pt = Some(p);
                }
                cur = p;
            }
            PathVerb::Close => return None,
        }
    }
    let sp = start_pt?;
    let ep = end_pt?;
    if sp.dist_sq(ep) <= 1.0e-4 && path.verbs.len() > 2 {
        return None;
    }
    Some((sp, first_dir?, ep, last_dir?))
}

/// Renders one oriented arrowhead marker honoring `is_filled` (`OpenCircle`/`OpenSquare` stroked
/// with solid stroke instead of filled) and native `LineJoin`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_arrowhead_marker(
    canvas: &mut RasterCanvas,
    marker_path_pt: &BezierPath,
    filled: bool,
    line_join: LineJoin,
    stroke_width_px: f32,
    color: ColorRgba8,
    blend_mode: BlendMode,
    pt_px: f32,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if marker_path_pt.is_empty() || color.a == 0 {
        return Ok(());
    }
    let rmarker = RasterPath2D::from_bezier_path_px(marker_path_pt, pt_px, 0.0, 0.0);
    let shader = PaintShader::Solid(color);
    if filled {
        canvas.fill_path(&rmarker, FillRule::NonZero, &shader, blend_mode, budget)
    } else {
        let mut st = StrokeStylePx::solid(stroke_width_px.max(1.0));
        st.cap = LineCap::Round;
        st.join = line_join;
        canvas.stroke_path(&rmarker, &st, &shader, blend_mode, budget)
    }
}

/// Builds and renders start/end arrowheads for an open vector path (straight line, curve,
/// polyline, or native connector path), returning the trimmed stroke path when arrowheads trim
/// the shaft.
pub(crate) type LineEndMarker = (BezierPath, bool, LineJoin);
pub(crate) type PreparedLineEnds = (BezierPath, Vec<LineEndMarker>);

#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_and_render_open_line_ends(
    canvas: &mut RasterCanvas,
    world_bezier: &BezierPath,
    stroke: &DrawableStroke,
    start_le: Option<&NativeLineEndSpec>,
    end_le: Option<&NativeLineEndSpec>,
    stroke_color: ColorRgba8,
    blend_mode: BlendMode,
    pt_px: f32,
    budget: &SecurityBudget,
) -> Result<PreparedLineEnds, RasterError> {
    let has_start = start_le.is_some() || stroke.start_arrow != ArrowheadKind::None;
    let has_end = end_le.is_some() || stroke.end_arrow != ArrowheadKind::None;
    if !has_start && !has_end {
        return Ok((world_bezier.clone(), Vec::new()));
    }
    let Some((sp, sdir, ep, edir)) = extract_open_bezier_endpoints(world_bezier) else {
        return Ok((world_bezier.clone(), Vec::new()));
    };

    let mut markers: Vec<(BezierPath, bool, LineJoin)> = Vec::new();
    let mut trim_start = 0.0f32;
    let mut trim_end = 0.0f32;

    if let Some(le) = start_le {
        if let Some((mp, filled, trim)) =
            le.build_oriented_geometry(sp, sdir, stroke.width_pt, le.scale.max(stroke.arrow_scale))
        {
            markers.push((mp, filled, le.line_join));
            trim_start = trim;
        }
    } else if stroke.start_arrow != ArrowheadKind::None {
        if let Some((mp, filled, trim)) = stroke.start_arrow.build_oriented_geometry(
            sp,
            sdir,
            stroke.width_pt,
            stroke.arrow_scale,
        ) {
            markers.push((mp, filled, stroke.join));
            trim_start = trim;
        }
    }

    if let Some(le) = end_le {
        if let Some((mp, filled, trim)) =
            le.build_oriented_geometry(ep, edir, stroke.width_pt, le.scale.max(stroke.arrow_scale))
        {
            markers.push((mp, filled, le.line_join));
            trim_end = trim;
        }
    } else if stroke.end_arrow != ArrowheadKind::None {
        if let Some((mp, filled, trim)) =
            stroke
                .end_arrow
                .build_oriented_geometry(ep, edir, stroke.width_pt, stroke.arrow_scale)
        {
            markers.push((mp, filled, stroke.join));
            trim_end = trim;
        }
    }

    let trimmed = if trim_start > 1.0e-3 || trim_end > 1.0e-3 {
        let arc_tbl = world_bezier.arc_length_table(24);
        let total = arc_tbl.total_length_pt;
        if total > trim_start + trim_end + 1.0 {
            let mut out = BezierPath::with_capacity(28);
            let samples = 24usize;
            let s0 = trim_start;
            let s1 = total - trim_end;
            for i in 0..=samples {
                let d = s0 + (s1 - s0) * ((i as f32) / (samples as f32));
                let (pt, _) = arc_tbl.point_and_tangent_at_fraction((d / total).clamp(0.0, 1.0));
                if i == 0 {
                    out.move_to_pt(pt);
                } else {
                    out.line_to_pt(pt);
                }
            }
            out
        } else {
            world_bezier.clone()
        }
    } else {
        world_bezier.clone()
    };

    let _ = (canvas, stroke_color, blend_mode, pt_px, budget);
    Ok((trimmed, markers))
}

struct WrappedShapeRun {
    text: String,
    font_family: String,
    fsz_px: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    color: ColorRgba8,
    bg_color: Option<ColorRgba8>,
    baseline_shift_px: f32,
    width_px: f32,
}

struct WrappedShapeLine {
    runs: Vec<WrappedShapeRun>,
    width_px: f32,
    max_fsz_px: f32,
    line_h_px: f32,
    space_before_px: f32,
    space_after_px: f32,
    alignment: ShapeTextAlignment,
}

#[allow(clippy::too_many_arguments)]
fn measure_shape_run_px(
    page: &PageScene,
    text: &str,
    fsz_px: f32,
    family: &str,
    bold: bool,
    italic: bool,
    q26_px: f32,
    force_procedural: bool,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    measure_text_run_styled_px(
        page,
        text,
        0.0,
        fsz_px,
        family,
        bold,
        italic,
        false,
        0.0,
        q26_px,
        force_procedural,
    )
}

#[allow(clippy::too_many_arguments)]
fn wrap_shape_rich_paragraph(
    page: &PageScene,
    runs: &[ShapeRichTextRun],
    alignment: ShapeTextAlignment,
    space_before_px: f32,
    space_after_px: f32,
    line_spacing_mult: f32,
    max_w_px: f32,
    default_color: ColorRgba8,
    pt_px: f32,
    q26_px: f32,
    force_procedural: bool,
    out_lines: &mut Vec<WrappedShapeLine>,
) {
    let mult = if line_spacing_mult.is_finite() && line_spacing_mult > 0.2 {
        line_spacing_mult.clamp(0.7, 3.5)
    } else {
        1.0
    };
    let mut cur_runs: Vec<WrappedShapeRun> = Vec::new();
    let mut cur_w = 0.0f32;
    let mut first_line_in_para = true;

    let flush_line = |cur_runs: &mut Vec<WrappedShapeRun>,
                      cur_w: &mut f32,
                      first_line: &mut bool,
                      is_last: bool,
                      out: &mut Vec<WrappedShapeLine>| {
        if let Some(last_run) = cur_runs.last_mut() {
            let trimmed = last_run.text.trim_end();
            if trimmed.len() < last_run.text.len() {
                let new_w = measure_shape_run_px(
                    page,
                    trimmed,
                    last_run.fsz_px,
                    &last_run.font_family,
                    last_run.bold,
                    last_run.italic,
                    q26_px,
                    force_procedural,
                );
                *cur_w = (*cur_w - last_run.width_px + new_w).max(0.0);
                last_run.text = trimmed.to_string();
                last_run.width_px = new_w;
            }
        }
        cur_runs.retain(|r| !r.text.is_empty());
        if cur_runs.is_empty() {
            *cur_w = 0.0;
            return;
        }
        let max_fsz = cur_runs
            .iter()
            .map(|r| r.fsz_px)
            .fold(9.0 * pt_px, f32::max);
        let line_h = (max_fsz * 1.24 * mult).max(8.0);
        out.push(WrappedShapeLine {
            runs: std::mem::take(cur_runs),
            width_px: *cur_w,
            max_fsz_px: max_fsz,
            line_h_px: line_h,
            space_before_px: if *first_line { space_before_px } else { 0.0 },
            space_after_px: if is_last { space_after_px } else { 0.0 },
            alignment,
        });
        *cur_w = 0.0;
        *first_line = false;
    };

    for run in runs {
        if out_lines.len() >= MAX_SHAPE_RICH_LINES {
            break;
        }
        if run.text.is_empty() {
            continue;
        }
        let fsz_px = (run.font_size_pt.unwrap_or(11.0).clamp(4.0, 144.0)) * pt_px;
        let family = run
            .font_family
            .as_deref()
            .filter(|f| !f.is_empty())
            .unwrap_or("HelveticaNeue");
        let color = run.color.unwrap_or(default_color);
        let bshift_px = run.baseline_shift_pt * pt_px;

        let mut token_start = 0usize;
        let bytes = run.text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\n' || bytes[i] == b'\r' {
                if i > token_start {
                    let seg = &run.text[token_start..i];
                    let sw = measure_shape_run_px(
                        page,
                        seg,
                        fsz_px,
                        family,
                        run.bold,
                        run.italic,
                        q26_px,
                        force_procedural,
                    );
                    if !cur_runs.is_empty() && cur_w + sw > max_w_px {
                        flush_line(
                            &mut cur_runs,
                            &mut cur_w,
                            &mut first_line_in_para,
                            false,
                            out_lines,
                        );
                    }
                    cur_runs.push(WrappedShapeRun {
                        text: seg.to_string(),
                        font_family: family.to_string(),
                        fsz_px,
                        bold: run.bold,
                        italic: run.italic,
                        underline: run.underline,
                        strikethrough: run.strikethrough,
                        color,
                        bg_color: run.background_color,
                        baseline_shift_px: bshift_px,
                        width_px: sw,
                    });
                    cur_w += sw;
                }
                flush_line(
                    &mut cur_runs,
                    &mut cur_w,
                    &mut first_line_in_para,
                    false,
                    out_lines,
                );
                i += 1;
                token_start = i;
                continue;
            }
            if bytes[i] == b' ' || bytes[i] == b'\t' {
                let end = i + 1;
                let tok = &run.text[token_start..end];
                let tw = measure_shape_run_px(
                    page,
                    tok,
                    fsz_px,
                    family,
                    run.bold,
                    run.italic,
                    q26_px,
                    force_procedural,
                );
                if !cur_runs.is_empty() && cur_w + tw > max_w_px {
                    flush_line(
                        &mut cur_runs,
                        &mut cur_w,
                        &mut first_line_in_para,
                        false,
                        out_lines,
                    );
                }
                cur_runs.push(WrappedShapeRun {
                    text: tok.to_string(),
                    font_family: family.to_string(),
                    fsz_px,
                    bold: run.bold,
                    italic: run.italic,
                    underline: run.underline,
                    strikethrough: run.strikethrough,
                    color,
                    bg_color: run.background_color,
                    baseline_shift_px: bshift_px,
                    width_px: tw,
                });
                cur_w += tw;
                token_start = end;
            }
            i += 1;
        }
        if token_start < run.text.len() {
            let tok = &run.text[token_start..];
            let tw = measure_shape_run_px(
                page,
                tok,
                fsz_px,
                family,
                run.bold,
                run.italic,
                q26_px,
                force_procedural,
            );
            if !cur_runs.is_empty() && cur_w + tw > max_w_px {
                flush_line(
                    &mut cur_runs,
                    &mut cur_w,
                    &mut first_line_in_para,
                    false,
                    out_lines,
                );
            }
            if tw > max_w_px && cur_runs.is_empty() {
                let mut acc = String::new();
                let mut acc_w = 0.0f32;
                let mut ch_buf = [0u8; 4];
                for ch in tok.chars() {
                    let cs = ch.encode_utf8(&mut ch_buf);
                    let cw = measure_shape_run_px(
                        page,
                        cs,
                        fsz_px,
                        family,
                        run.bold,
                        run.italic,
                        q26_px,
                        force_procedural,
                    );
                    if !acc.is_empty()
                        && acc_w + cw > max_w_px
                        && out_lines.len() < MAX_SHAPE_RICH_LINES
                    {
                        cur_runs.push(WrappedShapeRun {
                            text: std::mem::take(&mut acc),
                            font_family: family.to_string(),
                            fsz_px,
                            bold: run.bold,
                            italic: run.italic,
                            underline: run.underline,
                            strikethrough: run.strikethrough,
                            color,
                            bg_color: run.background_color,
                            baseline_shift_px: bshift_px,
                            width_px: acc_w,
                        });
                        cur_w = acc_w;
                        flush_line(
                            &mut cur_runs,
                            &mut cur_w,
                            &mut first_line_in_para,
                            false,
                            out_lines,
                        );
                        acc_w = 0.0;
                    }
                    acc.push(ch);
                    acc_w += cw;
                }
                if !acc.is_empty() {
                    cur_runs.push(WrappedShapeRun {
                        text: acc,
                        font_family: family.to_string(),
                        fsz_px,
                        bold: run.bold,
                        italic: run.italic,
                        underline: run.underline,
                        strikethrough: run.strikethrough,
                        color,
                        bg_color: run.background_color,
                        baseline_shift_px: bshift_px,
                        width_px: acc_w,
                    });
                    cur_w += acc_w;
                }
            } else {
                cur_runs.push(WrappedShapeRun {
                    text: tok.to_string(),
                    font_family: family.to_string(),
                    fsz_px,
                    bold: run.bold,
                    italic: run.italic,
                    underline: run.underline,
                    strikethrough: run.strikethrough,
                    color,
                    bg_color: run.background_color,
                    baseline_shift_px: bshift_px,
                    width_px: tw,
                });
                cur_w += tw;
            }
        }
    }
    flush_line(
        &mut cur_runs,
        &mut cur_w,
        &mut first_line_in_para,
        true,
        out_lines,
    );
}

/// Renders `DrawableNode.ext.rich_text` (`TSWP.ShapeInfoArchive`) inside `tbox_pt` with per-run
/// font, size, weight, italic, color, background highlight, underline, strikethrough, baseline
/// shift, paragraph alignment, wrapping, and optional shape rotation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_shape_rich_text(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    rich: &ShapeRichText,
    tbox_pt: RectF32,
    parent_xf: Affine2DQ26,
    rot_opt: Option<(f32, f32, f32)>,
    default_color: ColorRgba8,
    eff_opacity: f32,
    vert_center: bool,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<bool, RasterError> {
    let has_text = rich
        .paragraphs
        .iter()
        .any(|p| p.runs.iter().any(|r| !r.text.trim().is_empty()));
    if !has_text {
        return Ok(false);
    }

    let pt_px = canvas.pt_to_px();
    let q26_px = canvas.q26_to_px();
    let max_w_px = (tbox_pt.width() * pt_px).max(16.0);
    let max_h_px = (tbox_pt.height() * pt_px).max(12.0);

    let mut lines: Vec<WrappedShapeLine> = Vec::new();
    let mut prev_align: Option<ShapeTextAlignment> = None;
    let mut prev_fsz_pt: Option<f32> = None;
    let mut prev_bold = false;
    for para in rich.paragraphs.iter().take(MAX_SHAPE_RICH_PARAGRAPHS) {
        if lines.len() >= MAX_SHAPE_RICH_LINES {
            break;
        }
        let unstyled_continuation = prev_align.is_some()
            && para.alignment == ShapeTextAlignment::Left
            && para
                .runs
                .iter()
                .all(|r| r.font_size_pt.is_none() && r.color.is_none() && !r.bold && !r.italic);
        let eff_align = if unstyled_continuation {
            prev_align.unwrap_or(para.alignment)
        } else {
            para.alignment
        };
        let eff_runs: Vec<ShapeRichTextRun> = if unstyled_continuation {
            para.runs
                .iter()
                .map(|r| {
                    let mut cloned = r.clone();
                    cloned.font_size_pt = prev_fsz_pt;
                    cloned.bold = prev_bold;
                    cloned
                })
                .collect()
        } else {
            para.runs.clone()
        };
        prev_align = Some(eff_align);
        if let Some(first_r) = eff_runs.first() {
            if first_r.font_size_pt.is_some() {
                prev_fsz_pt = first_r.font_size_pt;
            }
            prev_bold = first_r.bold;
        }
        wrap_shape_rich_paragraph(
            page,
            &eff_runs,
            eff_align,
            para.space_before_pt.max(0.0) * pt_px,
            para.space_after_pt.max(0.0) * pt_px,
            para.line_spacing_multiple,
            max_w_px,
            default_color,
            pt_px,
            q26_px,
            cfg.force_procedural_glyphs,
            &mut lines,
        );
    }
    if lines.is_empty() {
        return Ok(false);
    }
    if let Some(last) = lines.last_mut() {
        last.space_after_px = 0.0;
    }

    let origin_pt = parent_xf.transform_point(PointF32::new(tbox_pt.min_x, tbox_pt.min_y).to_q26());
    let box_x = origin_pt.x.to_pt_f32() * pt_px;
    let box_y = origin_pt.y.to_pt_f32() * pt_px;

    let total_h: f32 = lines
        .iter()
        .map(|l| l.space_before_px + l.line_h_px + l.space_after_px)
        .sum();
    let mut cur_y = if vert_center && total_h < max_h_px {
        box_y + 0.5 * (max_h_px - total_h)
    } else {
        box_y
    };

    for line in &lines {
        cur_y += line.space_before_px;
        let baseline = snap_baseline_px(cur_y + 0.94 * line.max_fsz_px, line.max_fsz_px, pt_px);
        let mut x_cursor = match line.alignment {
            ShapeTextAlignment::Center => box_x + 0.5 * (max_w_px - line.width_px).max(0.0),
            ShapeTextAlignment::Right => box_x + (max_w_px - line.width_px).max(0.0),
            ShapeTextAlignment::Left | ShapeTextAlignment::Justified => box_x,
        };

        for run in &line.runs {
            let run_y = baseline - run.baseline_shift_px;
            let eff_col = run.color.with_alpha(
                ((run.color.a as f32) * eff_opacity.clamp(0.0, 1.0))
                    .round()
                    .clamp(0.0, 255.0) as u8,
            );
            if let Some(bg) = run.bg_color {
                let bg_a = ((bg.a as f32) * eff_opacity.clamp(0.0, 1.0))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                if bg_a > 0 && run.width_px > 0.5 {
                    let mut bg_p = RasterPath2D::rect_px(
                        x_cursor,
                        run_y - 0.85 * run.fsz_px,
                        run.width_px,
                        run.fsz_px * 1.12,
                    );
                    if let Some((deg, cx, cy)) = rot_opt {
                        bg_p = bg_p.rotated_around_px(cx, cy, deg);
                    }
                    canvas.fill_path(
                        &bg_p,
                        FillRule::NonZero,
                        &PaintShader::Solid(bg.with_alpha(bg_a)),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                }
            }

            let adv_end = render_text_run_styled_rotated(
                canvas,
                page,
                &run.text,
                x_cursor,
                run_y,
                run.fsz_px,
                &run.font_family,
                run.bold,
                run.italic,
                false,
                eff_col,
                cfg.force_procedural_glyphs,
                rot_opt,
                budget,
            )?;

            if run.underline && adv_end > x_cursor + 0.5 {
                let uy = run_y + (run.fsz_px * 0.12).max(1.0);
                let mut ul = RasterPath2D::with_capacity(2);
                ul.move_to(x_cursor, uy).line_to(adv_end, uy);
                if let Some((deg, cx, cy)) = rot_opt {
                    ul = ul.rotated_around_px(cx, cy, deg);
                }
                canvas.stroke_path(
                    &ul,
                    &StrokeStylePx::solid((run.fsz_px * 0.07).max(0.75)),
                    &PaintShader::Solid(eff_col),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            if run.strikethrough && adv_end > x_cursor + 0.5 {
                let sy = run_y - run.fsz_px * 0.28;
                let mut st = RasterPath2D::with_capacity(2);
                st.move_to(x_cursor, sy).line_to(adv_end, sy);
                if let Some((deg, cx, cy)) = rot_opt {
                    st = st.rotated_around_px(cx, cy, deg);
                }
                canvas.stroke_path(
                    &st,
                    &StrokeStylePx::solid((run.fsz_px * 0.07).max(0.75)),
                    &PaintShader::Solid(eff_col),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            x_cursor = adv_end;
        }
        cur_y += line.line_h_px + line.space_after_px;
    }

    Ok(true)
}

/// Renders visible drawable title (above `world_aabb_pt`) and caption (below `world_aabb_pt`)
/// decoded from `TSD.DrawableArchive` `f10..f13`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_drawable_caption_meta(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    meta: &DrawableCaptionMeta,
    world_aabb_pt: RectF32,
    eff_opacity: f32,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if !world_aabb_pt.is_valid() {
        return Ok(());
    }
    let pt_px = canvas.pt_to_px();
    let q26_px = canvas.q26_to_px();
    let alpha_u8 = (eff_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    if alpha_u8 == 0 {
        return Ok(());
    }

    if !meta.title_hidden {
        let rendered_rich = if let Some(ref tr) = meta.title_rich {
            let title_box = RectF32::from_xywh(
                world_aabb_pt.min_x,
                (world_aabb_pt.min_y - 18.0).max(0.0),
                world_aabb_pt.width().max(40.0),
                16.0,
            );
            render_shape_rich_text(
                canvas,
                page,
                tr,
                title_box,
                Affine2DQ26::IDENTITY,
                None,
                ColorRgba8::SLATE_900,
                eff_opacity,
                false,
                cfg,
                budget,
            )?
        } else {
            false
        };
        if !rendered_rich {
            if let Some(title) = meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let fsz = 10.5 * pt_px;
                let w = measure_text_run_styled_px(
                    page,
                    title,
                    0.0,
                    fsz,
                    "HelveticaNeue",
                    true,
                    false,
                    false,
                    0.0,
                    q26_px,
                    cfg.force_procedural_glyphs,
                );
                let tx = world_aabb_pt.center().x * pt_px - 0.5 * w;
                let ty = (world_aabb_pt.min_y - 5.0) * pt_px;
                render_text_run_styled(
                    canvas,
                    page,
                    title,
                    tx.max(2.0),
                    snap_baseline_px(ty, fsz, pt_px),
                    fsz,
                    "HelveticaNeue",
                    true,
                    false,
                    false,
                    0.0,
                    ColorRgba8::SLATE_900.with_alpha(alpha_u8),
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
            }
        }
    }

    if !meta.caption_hidden {
        let rendered_rich = if let Some(ref cr) = meta.caption_rich {
            let cap_box = RectF32::from_xywh(
                world_aabb_pt.min_x,
                world_aabb_pt.max_y + 4.0,
                world_aabb_pt.width().max(40.0),
                18.0,
            );
            render_shape_rich_text(
                canvas,
                page,
                cr,
                cap_box,
                Affine2DQ26::IDENTITY,
                None,
                ColorRgba8::SLATE_600,
                eff_opacity,
                false,
                cfg,
                budget,
            )?
        } else {
            false
        };
        if !rendered_rich {
            if let Some(cap) = meta
                .caption
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let fsz = 9.5 * pt_px;
                let w = measure_text_run_styled_px(
                    page,
                    cap,
                    0.0,
                    fsz,
                    "HelveticaNeue",
                    false,
                    true,
                    false,
                    0.0,
                    q26_px,
                    cfg.force_procedural_glyphs,
                );
                let tx = world_aabb_pt.center().x * pt_px - 0.5 * w;
                let ty = (world_aabb_pt.max_y + 13.0) * pt_px;
                render_text_run_styled(
                    canvas,
                    page,
                    cap,
                    tx.max(2.0),
                    snap_baseline_px(ty, fsz, pt_px),
                    fsz,
                    "HelveticaNeue",
                    false,
                    true,
                    false,
                    0.0,
                    ColorRgba8::SLATE_600.with_alpha(alpha_u8),
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
            }
        }
    }
    Ok(())
}

/// Renders a dark slate video frame with a centered play triangle when a `TSD.MovieArchive`
/// poster image asset is absent.
pub(crate) fn render_movie_poster_placeholder(
    canvas: &mut RasterCanvas,
    clip_path: &RasterPath2D,
    fill_rule: FillRule,
    bounds_px: RectF32,
    eff_opacity: f32,
    blend_mode: BlendMode,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let bg_a = (eff_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    if bg_a == 0 {
        return Ok(());
    }
    canvas.fill_path(
        clip_path,
        fill_rule,
        &PaintShader::Solid(ColorRgba8::rgba(30, 41, 59, bg_a)),
        blend_mode,
        budget,
    )?;
    if bounds_px.is_valid() && bounds_px.width() >= 12.0 && bounds_px.height() >= 12.0 {
        let cx = bounds_px.center().x;
        let cy = bounds_px.center().y;
        let r = (bounds_px.width().min(bounds_px.height()) * 0.22).clamp(6.0, 32.0);
        let circle = RasterPath2D::circle_px(cx, cy, r);
        canvas.fill_path(
            &circle,
            FillRule::NonZero,
            &PaintShader::Solid(ColorRgba8::rgba(
                15,
                23,
                42,
                (bg_a as u32 * 180 / 255) as u8,
            )),
            blend_mode,
            budget,
        )?;
        let tri_r = r * 0.48;
        let mut tri = RasterPath2D::with_capacity(4);
        tri.move_to(cx - tri_r * 0.55, cy - tri_r * 0.85)
            .line_to(cx + tri_r * 0.95, cy)
            .line_to(cx - tri_r * 0.55, cy + tri_r * 0.85)
            .close();
        canvas.fill_path(
            &tri,
            FillRule::NonZero,
            &PaintShader::Solid(ColorRgba8::rgba(248, 250, 252, bg_a)),
            blend_mode,
            budget,
        )?;
        let _ = draw_line_px;
    }
    Ok(())
}

/// Computes a tight pixel bounding rectangle for a drawable subtree (including stroke width,
/// shadow spread, and reflection drop) to size temporary isolated group/reflection buffers.
pub(crate) fn compute_drawable_subtree_bounds_px(
    node: &DrawableNode,
    parent_xf: Affine2DQ26,
    pt_px: f32,
    depth: usize,
) -> RectF32 {
    if depth > 32 {
        return RectF32::EMPTY;
    }
    let world_xf = node.transform.to_world_affine_q26().compose(parent_xf);
    let mut acc = RectF32::EMPTY;

    match &node.content {
        DrawableContent::Group { children } => {
            for ch in children {
                acc = acc.union(compute_drawable_subtree_bounds_px(
                    ch,
                    world_xf,
                    pt_px,
                    depth + 1,
                ));
            }
            if !acc.is_valid() {
                let wr =
                    RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()));
                acc = RectF32::from_xywh(
                    wr.min_x * pt_px,
                    wr.min_y * pt_px,
                    wr.width() * pt_px,
                    wr.height() * pt_px,
                );
            }
        }
        DrawableContent::VectorShape { path_source, .. } => {
            let (lp, _) = path_source.resolve_local_path(node.transform.frame);
            let wb = lp.transformed_affine_q26(world_xf);
            let eb = wb.exact_bounds();
            let base = if eb.is_valid() {
                eb
            } else {
                RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()))
            };
            acc = RectF32::from_xywh(
                base.min_x * pt_px,
                base.min_y * pt_px,
                base.width() * pt_px,
                base.height() * pt_px,
            );
        }
        DrawableContent::RasterMedia(_) | DrawableContent::ConnectionLine { .. } => {
            let wr = RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()));
            acc = RectF32::from_xywh(
                wr.min_x * pt_px,
                wr.min_y * pt_px,
                wr.width() * pt_px,
                wr.height() * pt_px,
            );
        }
    }

    if !acc.is_valid() {
        return RectF32::EMPTY;
    }

    let mut pad = 2.0f32;
    if let Some(st) = &node.style.stroke {
        pad = pad.max(st.width_pt * pt_px * 1.5 + 4.0);
    }
    if let Some(sh) = &node.style.shadow {
        let blur_spread = (sh.blur_radius_pt * pt_px * 0.45).min(128.0) * 3.0;
        let off = sh.offset_pt.abs() * pt_px;
        pad = pad.max(off + blur_spread + 4.0);
    }
    let mut expanded = RectF32::from_xywh(
        acc.min_x - pad,
        acc.min_y - pad,
        acc.width() + 2.0 * pad,
        acc.height() + 2.0 * pad,
    );
    if let Some(refl) = &node.style.reflection {
        if refl.opacity > 0.01 && refl.fade_height_ratio > 0.02 {
            let extra_h =
                refl.gap_pt * pt_px + acc.height() * refl.fade_height_ratio.clamp(0.05, 1.0);
            expanded.max_y += extra_h;
        }
    }
    expanded
}

/// Converts a pixel `RectF32` to an integer `IntRectPx` intersected with `clip`.
pub(crate) fn rect_f32_to_int_clipped(rect: RectF32, clip: IntRectPx) -> IntRectPx {
    if !rect.is_valid() {
        return IntRectPx::new(0, 0, 0, 0);
    }
    IntRectPx::new(
        rect.min_x.floor() as i32,
        rect.min_y.floor() as i32,
        rect.max_x.ceil() as i32,
        rect.max_y.ceil() as i32,
    )
    .intersect(clip)
}

/// Resolves a linear or radial gradient shader for a drawable fill, honoring exact
/// `TransformGradientGeometry` endpoints when decoded from native `TSD.TransformGradientArchive`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_drawable_fill_shader(
    fill: &DrawableFill,
    transform_grad: Option<&pgx2_drawable::TransformGradientGeometry>,
    local_frame_pt: RectF32,
    world_xf: Affine2DQ26,
    rotation_deg: f32,
    bounds_px: RectF32,
    eff_opacity: f32,
    pt_px: f32,
) -> Option<PaintShader> {
    if let (Some(tg), DrawableFill::LinearGradient { stops, opacity, .. }) = (transform_grad, fill)
    {
        if !tg.is_radial && local_frame_pt.is_valid() {
            let p0_local = PointF32::new(
                local_frame_pt.min_x + tg.start_norm.x * local_frame_pt.width(),
                local_frame_pt.min_y + tg.start_norm.y * local_frame_pt.height(),
            );
            let p1_local = PointF32::new(
                local_frame_pt.min_x + tg.end_norm.x * local_frame_pt.width(),
                local_frame_pt.min_y + tg.end_norm.y * local_frame_pt.height(),
            );
            let p0_w = world_xf.transform_point(p0_local.to_q26());
            let p1_w = world_xf.transform_point(p1_local.to_q26());
            let x0 = p0_w.x.to_pt_f32() * pt_px;
            let y0 = p0_w.y.to_pt_f32() * pt_px;
            let x1 = p1_w.x.to_pt_f32() * pt_px;
            let y1 = p1_w.y.to_pt_f32() * pt_px;
            if (x1 - x0).hypot(y1 - y0) > 1.0e-3 {
                return Some(PaintShader::linear_from_points(
                    x0,
                    y0,
                    x1,
                    y1,
                    stops,
                    (*opacity) * eff_opacity.clamp(0.0, 1.0),
                ));
            }
        }
    }
    let rotated_fill = match fill {
        DrawableFill::LinearGradient {
            angle_deg,
            stops,
            opacity,
        } if rotation_deg.abs() > 1.0e-3 => Some(DrawableFill::LinearGradient {
            angle_deg: angle_deg + rotation_deg,
            stops: stops.clone(),
            opacity: *opacity,
        }),
        _ => None,
    };
    let fill_ref = rotated_fill.as_ref().unwrap_or(fill);
    PaintShader::from_drawable_fill(fill_ref, bounds_px, eff_opacity)
}
