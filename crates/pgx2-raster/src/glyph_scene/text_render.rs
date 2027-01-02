#![forbid(unsafe_code)]

//! Shaped OpenType/TrueType text run and inline decoration rasterization.

use crate::paint_blend::{BlendMode, PaintShader, RasterCanvas, StrokeStylePx};
use crate::subpixel_edge::{IntRectPx, RasterError, RasterPath2D};
use pgx2_contracts::{PointQ26, Q26Pt, SecurityBudget};
use pgx2_drawable::{
    ColorRgba8, FillRule, GradientStop, ImageFillTechnique, LineCap, LineJoin, RectF32,
};
use pgx2_font::{
    fallback_glyph_metrics, substitute_font_metrics, synthesize_fallback_design_outline, FontFace,
    FontRegistry, SbixGraphicFormat, SfntTag,
};
use pgx2_image::RasterImage;
use pgx2_layout::{InlineSegment, PageScene, PositionedLine, TextDecorationKind};
use pgx2_model::TextAlignment;
use pgx2_shaping::{
    apply_gsub_table, justify_shaped_line_in_place, ArabicPositionalForm, ShapingSlot,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::fallback_glyphs::synthesize_fallback_glyph_paths_px;
use super::primitives::draw_line_px;
use super::tiles::{decode_sbix_png_cached, parse_css_color, RasterConfig};

#[derive(Clone)]
struct DecodedColorBitmap {
    image: Arc<RasterImage>,
    origin_offset_x: f32,
    origin_offset_y: f32,
    strike_ppem: f32,
}

fn decode_color_bitmap_cached(
    face: &FontFace,
    gid: u16,
    target_ppem: u16,
    budget: &SecurityBudget,
) -> Option<DecodedColorBitmap> {
    type ColorBitmapCacheMap = HashMap<(u64, u16, u16), Option<DecodedColorBitmap>>;
    static CACHE: OnceLock<Mutex<ColorBitmapCacheMap>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (face.fingerprint, gid, target_ppem);
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(&key) {
            return hit.clone();
        }
    }
    let decoded =
        if let Some(meta) = face.extract_sbix_strike_metadata(gid, target_ppem) {
            match meta.format {
                SbixGraphicFormat::Png => decode_sbix_png_cached(face, gid, target_ppem, budget)
                    .map(|img| DecodedColorBitmap {
                        image: Arc::new(img),
                        origin_offset_x: meta.origin_offset_x as f32,
                        origin_offset_y: meta.origin_offset_y as f32,
                        strike_ppem: meta.ppem.max(1) as f32,
                    }),
                SbixGraphicFormat::Jpeg | SbixGraphicFormat::Tiff => {
                    pgx2_image::decode_image(meta.payload, budget)
                        .ok()
                        .map(|img| DecodedColorBitmap {
                            image: Arc::new(img),
                            origin_offset_x: meta.origin_offset_x as f32,
                            origin_offset_y: meta.origin_offset_y as f32,
                            strike_ppem: meta.ppem.max(1) as f32,
                        })
                }
                _ => None,
            }
        } else if let Ok(Some(cb)) = face.extract_cbdt_bitmap(gid, target_ppem, budget) {
            pgx2_image::decode_image(cb.png_payload, budget)
                .ok()
                .map(|img| DecodedColorBitmap {
                    image: Arc::new(img),
                    origin_offset_x: cb.bearing_x as f32,
                    origin_offset_y: ((cb.bearing_y as i32) - (cb.height as i32)) as f32,
                    strike_ppem: cb.ppem_y.max(cb.ppem_x).max(1) as f32,
                })
        } else {
            None
        };
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 1024 {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
}

#[inline]
fn is_roman_list_marker(marker: &str) -> bool {
    let core = marker.trim_matches(|c: char| matches!(c, '.' | ')' | '(' | ' '));
    !core.is_empty()
        && core.chars().all(|c| {
            matches!(
                c,
                'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M' | 'i' | 'v' | 'x' | 'l' | 'c' | 'd' | 'm'
            )
        })
}

#[inline]
fn is_cjk_justify_char(ch: char) -> bool {
    let u = ch as u32;
    (0x3040..=0x30FF).contains(&u)
        || (0x3400..=0x9FFF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
}

#[inline]
fn compute_color_bitmap_dest(
    base_x: f32,
    baseline_y_px: f32,
    adv_px: f32,
    em_box: f32,
    asc_ratio: f32,
    bmp: &DecodedColorBitmap,
) -> RectF32 {
    let x_off = 0.5 * (adv_px - em_box);
    let scale = em_box / bmp.strike_ppem.max(1.0);
    let dx = (bmp.origin_offset_x * scale).clamp(-em_box * 0.35, em_box * 0.35);
    let dy = (-bmp.origin_offset_y * scale).clamp(-em_box * 0.35, em_box * 0.35);
    RectF32::from_xywh(
        base_x + x_off + dx,
        baseline_y_px - em_box * asc_ratio + dy,
        em_box,
        em_box,
    )
}

/// Quantizes a text baseline toward integer pixel rows at display/print scales (`pt_px >= 0.85`
/// and `font_size_px >= 7.5px`), eliminating sub-pixel baseline blur while using a continuous
/// transition across the `0.5px` ambiguity zone to prevent full-pixel cliff discontinuities.
#[inline]
pub(crate) fn snap_baseline_px(raw_y: f32, font_size_px: f32, pt_px: f32) -> f32 {
    if pt_px < 0.85 || font_size_px < 7.5 {
        return raw_y;
    }
    let base = raw_y.floor();
    let frac = raw_y - base;
    let snapped_frac = if frac <= 0.35 {
        0.0
    } else if frac >= 0.65 {
        1.0
    } else {
        (frac - 0.35) / 0.30
    };
    base + frac + 0.85 * (snapped_frac - frac)
}

pub(super) fn render_positioned_line(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    line: &PositionedLine,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let q26_px = canvas.q26_to_px();
    let pt_px = canvas.pt_to_px();
    let lx = (line.x.0 as f32) * q26_px;
    let fsz_px = ((line.font_size.0 as f32) * q26_px).max(4.0);
    let baseline = snap_baseline_px((line.baseline_y.0 as f32) * q26_px, fsz_px, pt_px);

    let line_box = IntRectPx::new(
        (lx - 28.0 * pt_px).floor() as i32,
        ((line.y.0 as f32) * q26_px - 6.0).floor() as i32,
        (lx + ((line.width.0.max(line.target_width.0)) as f32) * q26_px + 12.0).ceil() as i32,
        (((line.y.0 + line.height.0) as f32) * q26_px + 8.0).ceil() as i32,
    );
    if line_box.intersect(canvas.scissor).is_empty() {
        return Ok(());
    }

    if let Some(bar_hex) = &line.tracked_change_bar_hex {
        let bar_x = ((page.left_margin.0 as f32) * q26_px - 12.0 * pt_px).max(4.0);
        let bar_y0 = (line.y.0 as f32) * q26_px;
        let bar_y1 = ((line.y.0 + line.height.0) as f32) * q26_px;
        let bar_col = parse_css_color(bar_hex, ColorRgba8::rgb(180, 140, 36));
        draw_line_px(
            canvas,
            bar_x,
            bar_y0,
            bar_x,
            bar_y1,
            1.8 * pt_px,
            bar_col,
            budget,
        )?;
    }

    if let Some(marker) = &line.list_marker {
        let indent_px = (lx - (page.left_margin.0 as f32) * q26_px).max(0.0);
        let marker_offset = if matches!(marker.as_str(), "•" | "◦" | "▪" | "–") {
            if fsz_px > 12.5 * pt_px && indent_px > 26.0 * pt_px {
                (indent_px * 0.69).clamp(11.0 * pt_px, 26.0 * pt_px)
            } else if indent_px >= 32.0 * pt_px {
                21.5 * pt_px
            } else if indent_px > 12.0 * pt_px {
                (fsz_px * 0.82).clamp(8.5 * pt_px, 12.0 * pt_px)
            } else {
                indent_px.clamp(8.5 * pt_px, 12.0 * pt_px)
            }
        } else {
            let measured_w = measure_text_run_styled_px(
                page,
                marker,
                0.0,
                fsz_px,
                &line.font_family,
                false,
                false,
                false,
                0.0,
                q26_px,
                cfg.force_procedural_glyphs,
            );
            if is_roman_list_marker(marker) && (indent_px >= 44.0 * pt_px || marker.len() >= 4) {
                (measured_w + 5.5 * pt_px).min(indent_px.max(measured_w + 5.5 * pt_px))
            } else {
                (measured_w + 5.5 * pt_px)
                    .max(indent_px.clamp(14.0 * pt_px, 22.0 * pt_px))
                    .min(indent_px.max(14.0 * pt_px))
            }
        };
        let mx = (lx - marker_offset).max(4.0);
        let marker_col = parse_css_color(&line.color_hex, ColorRgba8::rgb(0, 0, 0));
        let (marker_fsz, marker_base) = if marker == "▪" {
            (fsz_px * 0.55, baseline - fsz_px * 0.14)
        } else {
            (fsz_px, baseline)
        };
        render_text_run_styled(
            canvas,
            page,
            marker,
            mx,
            marker_base,
            marker_fsz,
            &line.font_family,
            false,
            false,
            false,
            0.0,
            marker_col,
            cfg.force_procedural_glyphs,
            budget,
        )?;
    }

    let line_has_inline_effects = (0..line.segments.len().max(1)).any(|si| {
        let Some(eff) = page.inline_text_effects(line.utf16_start, si) else {
            return false;
        };
        let seg_ul = line
            .segments
            .get(si)
            .map_or(line.underline, |s| s.underline);
        let seg_st = line.segments.get(si).is_some_and(|s| s.strikethrough);
        let custom_ul = seg_ul
            && (eff.underline_kind != TextDecorationKind::Single
                || eff.underline_color_hex.is_some()
                || eff.underline_width.is_some()
                || eff.underline_word_only);
        let custom_st = seg_st
            && (eff.strikethrough_kind != TextDecorationKind::Single
                || eff.strikethrough_color_hex.is_some()
                || eff.strikethrough_width.is_some()
                || eff.strikethrough_word_only);
        eff.baseline_shift.0 != 0
            || eff.text_shadow.is_some()
            || eff.outline_stroke_width.is_some()
            || (eff.gradient_start_hex.is_some() && eff.gradient_end_hex.is_some())
            || custom_ul
            || custom_st
    });

    if !cfg.force_procedural_glyphs && !line_has_inline_effects {
        let has_emoji_or_special = line.text.chars().any(|c| (c as u32) >= 0x2300 || c == '\t');
        let uniform_shaped_segs = line.shaped.is_some()
            && !line.segments.is_empty()
            && line.segments.iter().all(|s| {
                !s.strikethrough
                    && !s.superscript
                    && !s.subscript
                    && s.background_hex.is_none()
                    && s.bold == line.bold
                    && s.italic == line.italic
                    && s.font_family
                        .as_deref()
                        .is_none_or(|f| f.is_empty() || f == line.font_family)
            });
        let has_rich_seg = has_emoji_or_special
            || (!uniform_shaped_segs
                && (line.segments.len() > 1
                    || line.segments.iter().any(|s| {
                        s.strikethrough
                            || s.superscript
                            || s.subscript
                            || s.background_hex.is_some()
                            || s.font_size_override.is_some()
                    })));
        let face_opt = if line.bold {
            page.bold_shaping_face
                .as_ref()
                .or(page.shaping_face.as_ref())
        } else {
            page.shaping_face.as_ref()
        };
        if !has_rich_seg {
            if let (Some(shaped), Some(face)) = (&line.shaped, face_opt) {
                let justified_owned = if line.alignment == TextAlignment::Justified
                    && line.target_width.0 > shaped.total_advance.0
                {
                    let mut cloned = shaped.clone();
                    let _ = justify_shaped_line_in_place(
                        &line.text,
                        line.utf16_start,
                        &mut cloned,
                        Q26Pt(line.target_width.0),
                        false,
                    );
                    Some(cloned)
                } else {
                    None
                };
                let active_shaped = justified_owned.as_ref().unwrap_or(shaped);
                if render_shaped_line_from_font(
                    canvas,
                    active_shaped,
                    face,
                    page.font_registry.as_ref(),
                    line,
                    q26_px,
                    budget,
                )? {
                    if line.underline || line.segments.iter().any(|s| s.underline) {
                        let ul_hex = line
                            .segments
                            .first()
                            .map(|s| s.color_hex.as_str())
                            .unwrap_or(&line.color_hex);
                        let uc = parse_css_color(ul_hex, ColorRgba8::rgb(0, 0, 0));
                        let uw = ((active_shaped.total_advance.0.max(line.width.0) as f32)
                            * q26_px)
                            .max(2.0);
                        let ul_face = active_shaped
                            .glyphs
                            .first()
                            .and_then(|g| {
                                page.font_registry.as_ref().and_then(|r| r.face(g.face_id))
                            })
                            .unwrap_or(face);
                        let (ul_off, ul_th) = resolve_underline_metrics_px(
                            Some(ul_face),
                            &line.font_family,
                            fsz_px,
                            q26_px,
                            false,
                        );
                        draw_text_decoration_rule_px(
                            canvas,
                            lx,
                            lx + uw,
                            baseline + ul_off,
                            ul_th,
                            uc,
                            budget,
                        )?;
                    }
                    render_line_rubies(canvas, page, line, q26_px, pt_px, cfg, budget)?;
                    return Ok(());
                }
            }
        }
    }

    let (extra_space_px, extra_cjk_gap_px) =
        if line.alignment == TextAlignment::Justified && line.target_width.0 > line.width.0 {
            let slack_px = ((line.target_width.0 - line.width.0) as f32) * q26_px;
            let spaces = line.text.chars().filter(|&c| c == ' ').count();
            if spaces > 0 {
                (slack_px / (spaces as f32), 0.0)
            } else {
                let cjk_cnt = line
                    .text
                    .chars()
                    .filter(|&c| is_cjk_justify_char(c))
                    .count();
                if cjk_cnt >= 2 {
                    (0.0, (slack_px / ((cjk_cnt - 1) as f32)).min(fsz_px * 0.65))
                } else {
                    (0.0, 0.0)
                }
            }
        } else {
            (0.0, 0.0)
        };

    let fallback_seg: [InlineSegment; 1];
    let segs: &[InlineSegment] = if line.segments.is_empty() {
        fallback_seg = [InlineSegment::plain(
            line.text.clone(),
            line.bold,
            line.italic,
            line.underline,
            line.color_hex.clone(),
        )];
        &fallback_seg
    } else {
        &line.segments
    };

    let max_right_px = ((page.width.0 - page.right_margin.0) as f32) * q26_px;
    let avail_w_px = (max_right_px - lx).max(0.0);
    let mut est_total_w = 0.0f32;
    if extra_space_px > 0.0
        && (segs.len() > 1
            || segs
                .iter()
                .any(|s| s.monospace || s.background_hex.is_some()))
    {
        for seg in segs {
            let base_seg_fsz = seg
                .font_size_override
                .map(|fp| ((fp.0 as f32) * q26_px).max(4.0))
                .unwrap_or(fsz_px);
            let eff_fsz = if seg.superscript || seg.subscript {
                base_seg_fsz * 0.65
            } else {
                base_seg_fsz
            };
            let eff_family = seg.font_family.as_deref().unwrap_or(&line.font_family);
            est_total_w += measure_text_run_styled_px(
                page,
                &seg.text,
                lx + est_total_w,
                eff_fsz,
                eff_family,
                seg.bold,
                seg.italic,
                seg.monospace,
                extra_space_px,
                q26_px,
                cfg.force_procedural_glyphs,
            );
        }
    }
    let eff_extra_space_px = if avail_w_px > 24.0 && est_total_w > avail_w_px {
        0.0
    } else {
        extra_space_px
    };

    let line_force_ltr = line.alignment != TextAlignment::Right
        && line.text.chars().next().is_some_and(|c| c.is_ascii_digit())
        && line.text.chars().any(|c| c.is_ascii_alphabetic());

    let mut pen_x = lx;
    for (seg_idx, seg) in segs.iter().enumerate() {
        let seg_start_x = pen_x;
        let effects_opt = page.inline_text_effects(line.utf16_start, seg_idx);
        let col = parse_css_color(&seg.color_hex, ColorRgba8::rgb(0, 0, 0));
        let base_seg_fsz = seg
            .font_size_override
            .map(|fp| ((fp.0 as f32) * q26_px).max(4.0))
            .unwrap_or(fsz_px);
        let eff_family = seg.font_family.as_deref().unwrap_or(&line.font_family);
        let eff_bold = seg.bold;
        let eff_italic = seg.italic;
        let (eff_fsz, mut eff_baseline) = if seg.superscript || seg.subscript {
            let (scale, shift_ratio) = resolve_script_metrics_ratio(
                page,
                eff_family,
                eff_bold,
                eff_italic,
                seg.monospace,
                base_seg_fsz,
                q26_px,
                seg.superscript,
            );
            let sub_fsz = base_seg_fsz * scale;
            (
                sub_fsz,
                snap_baseline_px(baseline + base_seg_fsz * shift_ratio, sub_fsz, pt_px),
            )
        } else {
            (base_seg_fsz, baseline)
        };
        if let Some(eff) = effects_opt {
            if eff.baseline_shift.0 != 0 {
                eff_baseline -= (eff.baseline_shift.0 as f32) * q26_px;
            }
        }

        if let Some(bg_hex) = &seg.background_hex {
            let bg_col = parse_css_color(bg_hex, ColorRgba8::TRANSPARENT);
            if bg_col.a > 0 {
                let overhang_x = 0.25 * pt_px;
                let seg_w = measure_text_run_styled_px(
                    page,
                    &seg.text,
                    seg_start_x,
                    eff_fsz,
                    eff_family,
                    eff_bold,
                    eff_italic,
                    seg.monospace,
                    eff_extra_space_px,
                    q26_px,
                    cfg.force_procedural_glyphs,
                );
                if seg_w > 0.5 {
                    let is_light_hl = bg_col.r > 128 || bg_col.g > 128 || bg_col.b > 128;
                    let rect_y = eff_baseline - eff_fsz * if is_light_hl { 1.05 } else { 1.03 };
                    let rect_h = eff_fsz * if is_light_hl { 1.28 } else { 1.21 };
                    let bg_x = (seg_start_x - overhang_x).max(0.0);
                    let max_bg_w = if avail_w_px > 24.0 {
                        (max_right_px - bg_x).max(0.0)
                    } else {
                        seg_w + 2.0 * overhang_x
                    };
                    let bg_rect = RasterPath2D::rect_px(
                        bg_x,
                        rect_y,
                        (seg_w + 2.0 * overhang_x).min(max_bg_w),
                        rect_h,
                    );
                    canvas.fill_path(
                        &bg_rect,
                        FillRule::NonZero,
                        &PaintShader::Solid(bg_col),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                }
            }
        }

        let text_start_x = pen_x;
        if let Some(sh) = effects_opt.and_then(|e| e.text_shadow.as_ref()) {
            let sh_col = parse_css_color(&sh.color_hex, ColorRgba8::rgba(0, 0, 0, 96));
            if sh_col.a > 0 {
                let sdx = (sh.dx.0 as f32) * q26_px;
                let sdy = (sh.dy.0 as f32) * q26_px;
                let _ = render_text_run_styled_inner(
                    canvas,
                    page,
                    &seg.text,
                    pen_x + sdx,
                    eff_baseline + sdy,
                    eff_fsz,
                    eff_family,
                    eff_bold,
                    eff_italic,
                    seg.monospace,
                    eff_extra_space_px,
                    extra_cjk_gap_px,
                    sh_col,
                    None,
                    None,
                    cfg.force_procedural_glyphs,
                    None,
                    line_force_ltr,
                    budget,
                )?;
            }
        }
        let gradient_shader = effects_opt.and_then(|e| {
            let (Some(g0), Some(g1)) = (&e.gradient_start_hex, &e.gradient_end_hex) else {
                return None;
            };
            let c0 = parse_css_color(g0, col);
            let c1 = parse_css_color(g1, col);
            let est_w = measure_text_run_styled_px(
                page,
                &seg.text,
                pen_x,
                eff_fsz,
                eff_family,
                eff_bold,
                eff_italic,
                seg.monospace,
                eff_extra_space_px,
                q26_px,
                cfg.force_procedural_glyphs,
            )
            .max(eff_fsz);
            let rect = RectF32::from_xywh(pen_x, eff_baseline - eff_fsz, est_w, eff_fsz * 1.25);
            let stops = [GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)];
            Some(PaintShader::linear_in_rect(
                rect,
                (e.gradient_angle_mdeg as f32) / 1000.0,
                &stops,
                1.0,
            ))
        });
        let outline_stroke = effects_opt.and_then(|e| {
            let sw_fp = e.outline_stroke_width?;
            let sw_px = (sw_fp.0 as f32) * q26_px;
            if sw_px <= 0.05 {
                return None;
            }
            let sc = e
                .outline_stroke_hex
                .as_deref()
                .map(|h| parse_css_color(h, col))
                .unwrap_or(col);
            Some((sw_px, sc))
        });
        pen_x = render_text_run_styled_inner(
            canvas,
            page,
            &seg.text,
            pen_x,
            eff_baseline,
            eff_fsz,
            eff_family,
            eff_bold,
            eff_italic,
            seg.monospace,
            eff_extra_space_px,
            extra_cjk_gap_px,
            col,
            gradient_shader.as_ref(),
            outline_stroke,
            cfg.force_procedural_glyphs,
            None,
            line_force_ltr,
            budget,
        )?;
        let text_end_x = pen_x;

        if seg.underline || line.underline {
            let ul_face = resolve_char_face_and_gid(
                page,
                eff_family,
                eff_bold,
                eff_italic,
                seg.monospace,
                'x',
            )
            .map(|(f, _)| f);
            let (ul_off, default_ul_th) =
                resolve_underline_metrics_px(ul_face, eff_family, eff_fsz, q26_px, seg.monospace);
            let ul_col = effects_opt
                .and_then(|e| e.underline_color_hex.as_deref())
                .map(|h| parse_css_color(h, col))
                .unwrap_or(col);
            let ul_th = effects_opt
                .and_then(|e| e.underline_width)
                .map(|w| ((w.0 as f32) * q26_px).max(0.5))
                .unwrap_or(default_ul_th);
            let ul_kind = effects_opt
                .map(|e| e.underline_kind)
                .unwrap_or(TextDecorationKind::Single);
            let word_only = effects_opt.is_some_and(|e| e.underline_word_only);
            draw_styled_decoration_for_segment(
                canvas,
                page,
                &seg.text,
                text_start_x,
                text_end_x,
                eff_baseline + ul_off,
                ul_th,
                ul_col,
                ul_kind,
                word_only,
                eff_fsz,
                eff_family,
                eff_bold,
                eff_italic,
                seg.monospace,
                eff_extra_space_px,
                q26_px,
                cfg.force_procedural_glyphs,
                budget,
            )?;
        }
        if seg.strikethrough {
            let st_face = resolve_char_face_and_gid(
                page,
                eff_family,
                eff_bold,
                eff_italic,
                seg.monospace,
                'x',
            )
            .map(|(f, _)| f);
            let (st_off, default_st_th) =
                resolve_strikeout_metrics_px(st_face, eff_family, eff_fsz, q26_px, seg.monospace);
            let st_col = effects_opt
                .and_then(|e| e.strikethrough_color_hex.as_deref())
                .map(|h| parse_css_color(h, col))
                .unwrap_or(col);
            let st_th = effects_opt
                .and_then(|e| e.strikethrough_width)
                .map(|w| ((w.0 as f32) * q26_px).max(0.5))
                .unwrap_or(default_st_th);
            let st_kind = effects_opt
                .map(|e| e.strikethrough_kind)
                .unwrap_or(TextDecorationKind::Single);
            let word_only = effects_opt.is_some_and(|e| e.strikethrough_word_only);
            draw_styled_decoration_for_segment(
                canvas,
                page,
                &seg.text,
                text_start_x,
                text_end_x,
                eff_baseline - st_off,
                st_th,
                st_col,
                st_kind,
                word_only,
                eff_fsz,
                eff_family,
                eff_bold,
                eff_italic,
                seg.monospace,
                eff_extra_space_px,
                q26_px,
                cfg.force_procedural_glyphs,
                budget,
            )?;
        }
    }

    render_line_rubies(canvas, page, line, q26_px, pt_px, cfg, budget)?;

    Ok(())
}

fn render_shaped_line_from_font(
    canvas: &mut RasterCanvas,
    shaped: &pgx2_shaping::ShapedLine,
    face: &FontFace,
    registry_opt: Option<&FontRegistry>,
    line: &PositionedLine,
    q26_px: f32,
    budget: &SecurityBudget,
) -> Result<bool, RasterError> {
    let q_size = Q26Pt(line.font_size.0);
    let line_fsz_px = ((q_size.0 as f32) * q26_px).max(4.0);
    let baseline_px = snap_baseline_px(
        (line.baseline_y.0 as f32) * q26_px,
        line_fsz_px,
        canvas.pt_to_px(),
    );
    let mut pen_x_q26 = line.x.0;
    let mut pen_y_off_q26 = 0i32;
    let mut seg_ranges: Vec<(u32, u32, ColorRgba8, bool, Option<Q26Pt>)> =
        Vec::with_capacity(line.segments.len());
    let mut cur_u16 = line.utf16_start;
    for seg in &line.segments {
        let len_u16 = seg.text.encode_utf16().count() as u32;
        let c = parse_css_color(&seg.color_hex, ColorRgba8::rgb(31, 35, 40));
        seg_ranges.push((
            cur_u16,
            cur_u16 + len_u16,
            c,
            seg.italic || line.italic,
            seg.font_size_override.map(|f| Q26Pt(f.0)),
        ));
        cur_u16 += len_u16;
    }
    let mut u16_to_char: Vec<(u32, char)> = Vec::with_capacity(line.text.len());
    let mut char_u16 = line.utf16_start;
    for ch in line.text.chars() {
        u16_to_char.push((char_u16, ch));
        char_u16 += ch.len_utf16() as u32;
    }
    let default_col = parse_css_color(&line.color_hex, ColorRgba8::rgb(31, 35, 40));
    let mut rendered_any = false;

    for g in &shaped.glyphs {
        let active_face = registry_opt.and_then(|r| r.face(g.face_id)).unwrap_or(face);
        let gx = Q26Pt(pen_x_q26 + g.x_offset.0);
        let glyph_y_px = baseline_px + ((pen_y_off_q26 - g.y_offset.0) as f32) * q26_px;
        let glyph_ch_opt = u16_to_char
            .binary_search_by_key(&g.cluster_utf16, |&(u, _)| u)
            .ok()
            .map(|idx| u16_to_char[idx].1);
        let glyph_is_latin = glyph_ch_opt.is_none_or(|c| (c as u32) < 0x0250);
        let (col, italic, seg_q_size_opt) = seg_ranges
            .iter()
            .find(|&&(s0, s1, _, _, _)| g.cluster_utf16 >= s0 && g.cluster_utf16 < s1)
            .map(|&(_, _, c, it, sz)| (c, it, sz))
            .unwrap_or((default_col, line.italic, None));
        let glyph_q_size = seg_q_size_opt.unwrap_or(q_size);

        let origin = PointQ26::new(gx, Q26Pt(0));
        let mut drew_color = false;
        if let Ok(Some(layers)) = active_face.extract_colored_outline_layers(
            g.glyph_id,
            0,
            [col.r, col.g, col.b, col.a],
            q_size,
            origin,
        ) {
            for layer in layers {
                if !layer.outline.commands.is_empty() {
                    let gp = RasterPath2D::from_glyph_outline_px(
                        &layer.outline,
                        q26_px,
                        0.0,
                        glyph_y_px,
                    );
                    let lc = ColorRgba8::rgba(
                        layer.rgba[0],
                        layer.rgba[1],
                        layer.rgba[2],
                        layer.rgba[3],
                    );
                    canvas.fill_path(
                        &gp,
                        FillRule::NonZero,
                        &PaintShader::Solid(lc),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                    rendered_any = true;
                    drew_color = true;
                }
            }
        }
        if !drew_color {
            let fsz_px = ((q_size.0 as f32) * q26_px).max(4.0);
            let target_ppem = (fsz_px.ceil() as u16).clamp(16, 160);
            if let Some(bmp) =
                decode_color_bitmap_cached(active_face, g.glyph_id, target_ppem, budget)
            {
                let cm = active_face.color_glyph_metrics_q26(g.glyph_id, q_size);
                let adv_px = ((g.x_advance.0.max(cm.x_advance.0) as f32) * q26_px).max(fsz_px);
                let em_box = (fsz_px * 1.24).min(adv_px);
                let dst = compute_color_bitmap_dest(
                    (gx.0 as f32) * q26_px,
                    glyph_y_px,
                    adv_px,
                    em_box,
                    0.84,
                    &bmp,
                );
                canvas.blit_rgba_image(
                    &bmp.image,
                    dst,
                    None,
                    ImageFillTechnique::ScaleToFit,
                    1.0,
                    None,
                );
                rendered_any = true;
                drew_color = true;
            }
        }
        if !drew_color {
            let line_mono = line.font_family.contains("Menlo")
                || line.font_family.contains("Mono")
                || line.font_family.contains("Courier");
            let font_size_pt = (glyph_q_size.0 as f32) / 64.0;
            let sub_opt =
                substitute_font_metrics(&line.font_family, active_face, font_size_pt, line_mono);
            let (eff_q_size_x, eff_q_size_y, adj_origin) = if let Some(sub) = sub_opt {
                let raw_adv = active_face.glyph_advance_q26(g.glyph_id, glyph_q_size);
                let target_adv = glyph_ch_opt
                    .filter(|_| g.cluster_utf16_len <= 1)
                    .map(|ch| sub.scale_char_advance_q26(ch, raw_adv, glyph_q_size))
                    .unwrap_or_else(|| sub.scale_advance_q26(raw_adv, glyph_q_size));
                let old_shift = sub.outline_x_offset_q26(raw_adv, target_adv);
                let (sx, sy, new_shift) = sub.outline_anisotropic_xy_q26(
                    raw_adv,
                    target_adv,
                    glyph_q_size,
                    glyph_is_latin,
                    line.bold || active_face.is_bold(),
                );
                let corr_x = if sub.is_cjk_latin_substitute() && !glyph_is_latin {
                    0
                } else {
                    new_shift - old_shift
                };
                (
                    sx,
                    sy,
                    PointQ26::new(Q26Pt(origin.x.0.saturating_add(corr_x)), origin.y),
                )
            } else {
                (glyph_q_size, glyph_q_size, origin)
            };
            let fsz_px = ((eff_q_size_y.0 as f32) * q26_px).max(4.0);
            let synth_bold_px = if line.bold && !active_face.is_bold() {
                (fsz_px * 0.045).clamp(0.45, 2.0)
            } else {
                0.0
            };
            if let Ok(outline) = active_face.extract_scaled_outline_xy(
                g.glyph_id,
                eff_q_size_x,
                eff_q_size_y,
                adj_origin,
                italic,
            ) {
                if !outline.commands.is_empty() {
                    let gp = RasterPath2D::from_glyph_outline_px(&outline, q26_px, 0.0, glyph_y_px);
                    canvas.fill_text_path_sized(
                        &gp,
                        FillRule::NonZero,
                        &PaintShader::Solid(col),
                        BlendMode::SrcOver,
                        synth_bold_px,
                        fsz_px,
                        budget,
                    )?;
                    rendered_any = true;
                }
            }
        }
        pen_x_q26 += g.x_advance.0;
        pen_y_off_q26 -= g.y_advance.0;
    }

    Ok(rendered_any || line.text.trim().is_empty())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wrap_cell_text_measured_px(
    page: &PageScene,
    text: &str,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    max_width_px: f32,
    q26_px: f32,
    force_procedural: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    let space_w = measure_text_run_styled_px(
        page,
        " ",
        0.0,
        font_size_px,
        font_family,
        bold,
        italic,
        false,
        0.0,
        q26_px,
        force_procedural,
    )
    .max(font_size_px * 0.25);
    for para in text.split(['\n', '\r']) {
        let mut cur = String::new();
        let mut cur_w = 0.0f32;
        for word in para.split_whitespace() {
            let ww = measure_text_run_styled_px(
                page,
                word,
                0.0,
                font_size_px,
                font_family,
                bold,
                italic,
                false,
                0.0,
                q26_px,
                force_procedural,
            );
            let sp = if cur.is_empty() { 0.0 } else { space_w };
            if !cur.is_empty() && cur_w + sp + ww > max_width_px {
                lines.push(std::mem::take(&mut cur));
                cur_w = 0.0;
            }
            if cur.is_empty() && ww > max_width_px && word.chars().count() > 1 {
                let mut ch_buf = [0u8; 4];
                for ch in word.chars() {
                    let s = ch.encode_utf8(&mut ch_buf);
                    let cw = measure_text_run_styled_px(
                        page,
                        s,
                        0.0,
                        font_size_px,
                        font_family,
                        bold,
                        italic,
                        false,
                        0.0,
                        q26_px,
                        force_procedural,
                    );
                    if !cur.is_empty() && cur_w + cw > max_width_px {
                        lines.push(std::mem::take(&mut cur));
                        cur_w = 0.0;
                    }
                    cur.push(ch);
                    cur_w += cw;
                }
                continue;
            }
            if !cur.is_empty() {
                cur.push(' ');
                cur_w += sp;
            }
            cur.push_str(word);
            cur_w += ww;
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[allow(dead_code)]
pub(super) fn wrap_cell_text_px(text: &str, font_size_px: f32, max_width_px: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0f32;
    for word in text.split_whitespace() {
        let ww = estimate_text_width_px(word, font_size_px);
        let sp = if cur.is_empty() {
            0.0
        } else {
            font_size_px * 0.30
        };
        if !cur.is_empty() && cur_w + sp + ww > max_width_px {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0.0;
        }
        if !cur.is_empty() {
            cur.push(' ');
            cur_w += sp;
        }
        cur.push_str(word);
        cur_w += ww;
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

pub(super) fn resolve_char_face_and_gid<'a>(
    page: &'a PageScene,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    ch: char,
) -> Option<(&'a FontFace, u16)> {
    if let Some(reg) = &page.font_registry {
        if let Some((prim_id, prim_face)) =
            reg.resolve_font_style(font_family, bold, italic, monospace)
        {
            let gid = prim_face.glyph_id(ch);
            if gid != 0 {
                return Some((prim_face, gid));
            }
            if let Some((fb_id, fb_gid)) = reg.resolve_char_fallback(prim_id, ch) {
                if let Some(fb_face) = reg.face(fb_id) {
                    return Some((fb_face, fb_gid));
                }
            }
        }
    }
    let single = if bold {
        page.bold_shaping_face
            .as_ref()
            .or(page.shaping_face.as_ref())
    } else {
        page.shaping_face.as_ref()
    };
    if let Some(f) = single {
        let gid = f.glyph_id(ch);
        if gid != 0 {
            return Some((f, gid));
        }
    }
    let allow_system_emoji = page
        .font_registry
        .as_ref()
        .is_some_and(|reg| reg.allows_system_emoji());
    if allow_system_emoji && (ch as u32) >= 0x2300 {
        if let Some(eface) = FontRegistry::shared_emoji_face() {
            let gid = eface.glyph_id(ch);
            if gid != 0 {
                return Some((eface, gid));
            }
        }
    }
    None
}

/// Advances `pen_x` to the next 36pt (0.5 in) horizontal tab stop relative to `margin_left_px`.
#[inline]
fn next_tab_stop_px(pen_x: f32, margin_left_px: f32, pt_px: f32, font_size_px: f32) -> f32 {
    let tab_step_px = (36.0 * pt_px).max(font_size_px * 1.5);
    let rel = (pen_x - margin_left_px).max(0.0);
    let next_stop = (((rel / tab_step_px).floor() + 1.0) * tab_step_px) + margin_left_px;
    next_stop.max(pen_x + font_size_px * 0.30)
}

/// Computes horizontal advance in pixels for an `sbix` bitmap emoji glyph using `hmtx`.
#[inline]
fn sbix_emoji_advance_px(
    face: &FontFace,
    gid: u16,
    q_size: Q26Pt,
    q26_px: f32,
    font_size_px: f32,
) -> f32 {
    let raw_px = (face.color_glyph_advance_q26(gid, q_size).0 as f32) * q26_px;
    let min_emoji_adv = font_size_px * 1.34;
    if raw_px > min_emoji_adv && raw_px < font_size_px * 2.2 {
        raw_px
    } else {
        min_emoji_adv
    }
}

/// Attempts OpenType GSUB ligature/composition substitution on a ZWJ cluster for a given face.
fn resolve_zwj_cluster_gsub(face: &FontFace, cluster_chars: &[char]) -> Option<Vec<u16>> {
    let gsub_raw = face.raw_table(SfntTag::GSUB)?;
    let mut slots = Vec::with_capacity(cluster_chars.len());
    for (i, &c) in cluster_chars.iter().enumerate() {
        if c == '\u{FE0F}' || c == '\u{FE0E}' {
            continue;
        }
        let gid = face.glyph_id(c);
        if gid == 0 {
            return None;
        }
        slots.push(ShapingSlot::new(
            gid,
            i as u32,
            c.len_utf16() as u16,
            ArabicPositionalForm::Isolated,
        ));
    }
    if slots.len() < 2 {
        return None;
    }
    let orig_len = slots.len();
    let feats = [
        SfntTag::from_bytes(*b"ccmp"),
        SfntTag::from_bytes(*b"rlig"),
        SfntTag::from_bytes(*b"liga"),
    ];
    apply_gsub_table(
        gsub_raw,
        None,
        SfntTag::from_bytes(*b"DFLT"),
        None,
        &feats,
        &mut slots,
    );
    if slots.len() < orig_len {
        Some(slots.into_iter().map(|s| s.gid).collect())
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn measure_text_run_styled_px(
    page: &PageScene,
    text: &str,
    start_x_px: f32,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    extra_space_px: f32,
    q26_px: f32,
    force_procedural: bool,
) -> f32 {
    let q_size = Q26Pt(((font_size_px / q26_px).round() as i32).max(64));
    let font_size_pt = (q_size.0 as f32) / 64.0;
    let pt_px = q26_px * 64.0;
    let margin_left_px = (page.left_margin.0 as f32) * q26_px;
    let mut pen_x = start_x_px;
    let mut prev_face_fp: u64 = 0;
    let mut prev_gid: u16 = 0;
    let mut prev_ch: Option<char> = None;

    let chars: Vec<char> = text.chars().collect();
    for &ch in &chars {
        if ch == '\t' {
            pen_x = next_tab_stop_px(pen_x, margin_left_px, pt_px, font_size_px);
            prev_gid = 0;
            prev_ch = None;
            continue;
        }
        if ch == '\u{2007}' {
            pen_x += font_size_px * 0.55;
            prev_gid = 0;
            prev_ch = None;
            continue;
        }
        if ch == '\u{2009}' {
            pen_x += font_size_px * 0.20;
            prev_gid = 0;
            prev_ch = None;
            continue;
        }
        if (ch as u32) < 0x20 || ch == '\u{FE0F}' || ch == '\u{FE0E}' || ch == '\u{200D}' {
            continue;
        }
        if ch == ' ' || ch == '\u{00A0}' {
            if !force_procedural {
                if let Some((face, gid)) =
                    resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ' ')
                {
                    let raw_adv = face.glyph_advance_q26(gid, q_size);
                    let sub_opt =
                        substitute_font_metrics(font_family, face, font_size_pt, monospace);
                    if let (Some(sub), Some(pc)) = (sub_opt, prev_ch) {
                        let k = sub.pair_kerning_q26(pc, ' ', q_size);
                        if k != 0 {
                            pen_x += (k as f32) * q26_px;
                        }
                    }
                    let eff_adv = sub_opt
                        .map(|sub| sub.scale_char_advance_q26(' ', raw_adv, q_size))
                        .unwrap_or(raw_adv);
                    pen_x += (eff_adv.0 as f32) * q26_px + extra_space_px;
                    prev_gid = 0;
                    prev_ch = Some(' ');
                    continue;
                }
            }
            pen_x += font_size_px * 0.30 + extra_space_px;
            prev_gid = 0;
            prev_ch = Some(' ');
            continue;
        }
        if !force_procedural {
            if let Some((face, gid)) =
                resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ch)
            {
                let sub_opt = substitute_font_metrics(font_family, face, font_size_pt, monospace);
                if let Some(sub) = sub_opt {
                    if let Some(pc) = prev_ch {
                        let k = sub.pair_kerning_q26(pc, ch, q_size);
                        if k != 0 {
                            pen_x += (k as f32) * q26_px;
                        }
                    }
                } else if prev_gid != 0 && prev_face_fp == face.fingerprint {
                    let kern_units = face.pair_kerning_units(prev_gid, gid);
                    if kern_units != 0 {
                        pen_x +=
                            (face.design_units_to_q26(kern_units as i32, q_size).0 as f32) * q26_px;
                    }
                }
                let adv = if (face.sbix.is_some() || face.has_cbdt_bitmaps())
                    && !face.table_mask().has_truetype_outlines()
                    && !face.table_mask().has_cff_outlines()
                {
                    sbix_emoji_advance_px(face, gid, q_size, q26_px, font_size_px)
                } else {
                    let raw_adv = face.glyph_advance_q26(gid, q_size);
                    let eff_adv = sub_opt
                        .map(|sub| sub.scale_char_advance_q26(ch, raw_adv, q_size))
                        .unwrap_or(raw_adv);
                    (eff_adv.0 as f32) * q26_px
                };
                pen_x += adv;
                prev_face_fp = face.fingerprint;
                prev_gid = gid;
                prev_ch = Some(ch);
                continue;
            }
        }
        pen_x += char_advance_fallback_px(ch, font_size_px);
        prev_gid = 0;
        prev_ch = Some(ch);
    }
    pen_x - start_x_px
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_text_run_styled(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    text: &str,
    start_x_px: f32,
    baseline_y_px: f32,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    extra_space_px: f32,
    color: ColorRgba8,
    force_procedural: bool,
    budget: &SecurityBudget,
) -> Result<f32, RasterError> {
    render_text_run_styled_inner(
        canvas,
        page,
        text,
        start_x_px,
        baseline_y_px,
        font_size_px,
        font_family,
        bold,
        italic,
        monospace,
        extra_space_px,
        0.0,
        color,
        None,
        None,
        force_procedural,
        None,
        false,
        budget,
    )
}

/// Renders a styled text run rotated clockwise by `angle_deg` degrees around `(pivot_x_px, pivot_y_px)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_text_run_styled_rotated(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    text: &str,
    start_x_px: f32,
    baseline_y_px: f32,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    color: ColorRgba8,
    force_procedural: bool,
    rotation: Option<(f32, f32, f32)>,
    budget: &SecurityBudget,
) -> Result<f32, RasterError> {
    render_text_run_styled_inner(
        canvas,
        page,
        text,
        start_x_px,
        baseline_y_px,
        font_size_px,
        font_family,
        bold,
        italic,
        monospace,
        0.0,
        0.0,
        color,
        None,
        None,
        force_procedural,
        rotation,
        false,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_text_run_styled_inner(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    text: &str,
    start_x_px: f32,
    baseline_y_px: f32,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    extra_space_px: f32,
    extra_cjk_gap_px: f32,
    color: ColorRgba8,
    override_shader: Option<&PaintShader>,
    outline_stroke: Option<(f32, ColorRgba8)>,
    force_procedural: bool,
    rotation: Option<(f32, f32, f32)>,
    force_ltr: bool,
    budget: &SecurityBudget,
) -> Result<f32, RasterError> {
    let apply_rot = |p: RasterPath2D| -> RasterPath2D {
        if let Some((deg, cx, cy)) = rotation {
            p.rotated_around_px(cx, cy, deg)
        } else {
            p
        }
    };
    let q26_px = canvas.q26_to_px();
    let pt_px = canvas.pt_to_px();
    let mut pen_x = start_x_px;
    let margin_left_px = (page.left_margin.0 as f32) * q26_px;
    let q_size = Q26Pt(((font_size_px / q26_px).round() as i32).max(64));
    let font_size_pt = (q_size.0 as f32) / 64.0;
    let solid_shader = PaintShader::Solid(color);
    let shader: &PaintShader = override_shader.unwrap_or(&solid_shader);
    let target_ppem = (font_size_px.ceil() as u16).clamp(16, 160);
    let mut prev_face_fp: u64 = 0;
    let mut prev_gid: u16 = 0;
    let mut prev_ch: Option<char> = None;

    let chars: Vec<char> = text.chars().collect();
    if !force_procedural
        && rotation.is_none()
        && chars.iter().any(|&c| {
            let cp = c as u32;
            (0x0590..=0x06FF).contains(&cp)
                || (0x0750..=0x077F).contains(&cp)
                || (0x08A0..=0x08FF).contains(&cp)
        })
    {
        if let Some(reg) = page.font_registry.as_ref() {
            let primary_id = reg
                .resolve_font_style(font_family, bold, italic, monospace)
                .map(|(id, _)| id)
                .unwrap_or(0);
            let mut wc = pgx2_shaping::ShapingWordCache::default();
            let feats = pgx2_shaping::OpenTypeFeatureSet::default();
            let first_strong_ltr = chars.iter().find_map(|&c| {
                let cp = c as u32;
                if (0x0590..=0x06FF).contains(&cp)
                    || (0x0750..=0x077F).contains(&cp)
                    || (0x08A0..=0x08FF).contains(&cp)
                {
                    Some(false)
                } else if c.is_ascii_alphabetic() {
                    Some(true)
                } else {
                    None
                }
            });
            let starts_with_num_heading = chars.first().is_some_and(|c| c.is_ascii_digit())
                && chars.iter().any(|c| c.is_ascii_alphabetic());
            let has_ltr_dash_heading =
                text.contains('—') && chars.iter().any(|c| c.is_ascii_alphabetic());
            let ends_with_em_dash =
                text.trim_end().ends_with('—') || text.trim_end().ends_with('-');
            let dir = if force_ltr
                || starts_with_num_heading
                || has_ltr_dash_heading
                || ends_with_em_dash
                || first_strong_ltr == Some(true)
            {
                pgx2_shaping::ParagraphDirection::LeftToRight
            } else {
                pgx2_shaping::ParagraphDirection::Auto
            };
            if let Some(shaped) = pgx2_shaping::TextShaper::shape_line_with_registry(
                text, 0, reg, primary_id, q_size, &feats, dir, &mut wc,
            ) {
                let mut pen_q26 = (start_x_px / q26_px).round() as i32;
                let base_y_q26 = (baseline_y_px / q26_px).round() as i32;
                for g in &shaped.glyphs {
                    if let Some(face) = reg.face(g.face_id) {
                        if g.glyph_id != 0 {
                            let origin = PointQ26::new(
                                Q26Pt(pen_q26.saturating_add(g.x_offset.0)),
                                Q26Pt(base_y_q26.saturating_sub(g.y_offset.0)),
                            );
                            if let Ok(outline) =
                                face.extract_scaled_outline(g.glyph_id, q_size, origin, false)
                            {
                                if !outline.commands.is_empty() {
                                    let gp = RasterPath2D::from_glyph_outline_px(
                                        &outline, q26_px, 0.0, 0.0,
                                    );
                                    canvas.fill_text_path(
                                        &gp,
                                        FillRule::NonZero,
                                        shader,
                                        BlendMode::SrcOver,
                                        0.0,
                                        budget,
                                    )?;
                                }
                            }
                        }
                    }
                    pen_q26 = pen_q26.saturating_add(g.x_advance.0);
                }
                return Ok((pen_q26 as f32) * q26_px);
            }
        }
    }
    let mut idx = 0usize;
    while idx < chars.len() {
        let ch = chars[idx];
        if ch == '\t' {
            pen_x = next_tab_stop_px(pen_x, margin_left_px, pt_px, font_size_px);
            prev_gid = 0;
            prev_ch = None;
            idx += 1;
            continue;
        }
        if ch == '\u{2007}' {
            pen_x += font_size_px * 0.55;
            prev_gid = 0;
            prev_ch = None;
            idx += 1;
            continue;
        }
        if ch == '\u{2009}' {
            pen_x += font_size_px * 0.20;
            prev_gid = 0;
            prev_ch = None;
            idx += 1;
            continue;
        }
        if (ch as u32) < 0x20 || ch == '\u{FE0F}' || ch == '\u{FE0E}' {
            idx += 1;
            continue;
        }
        if ch == '\u{200D}' {
            idx += 1;
            continue;
        }
        if ch == ' ' || ch == '\u{00A0}' {
            if !force_procedural {
                if let Some((face, gid)) =
                    resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ' ')
                {
                    let raw_adv = face.glyph_advance_q26(gid, q_size);
                    let sub_opt =
                        substitute_font_metrics(font_family, face, font_size_pt, monospace);
                    if let (Some(sub), Some(pc)) = (sub_opt, prev_ch) {
                        let k = sub.pair_kerning_q26(pc, ' ', q_size);
                        if k != 0 {
                            pen_x += (k as f32) * q26_px;
                        }
                    }
                    let eff_adv = sub_opt
                        .map(|sub| sub.scale_char_advance_q26(' ', raw_adv, q_size))
                        .unwrap_or(raw_adv);
                    pen_x += (eff_adv.0 as f32) * q26_px + extra_space_px;
                    prev_gid = 0;
                    prev_ch = Some(' ');
                    idx += 1;
                    continue;
                }
            }
            pen_x += font_size_px * 0.30 + extra_space_px;
            prev_gid = 0;
            prev_ch = Some(' ');
            idx += 1;
            continue;
        }

        if !force_procedural && idx + 2 < chars.len() && chars[idx + 1] == '\u{200D}' {
            let mut end = idx + 1;
            while end + 1 < chars.len() && chars[end] == '\u{200D}' {
                end += 2;
                while end < chars.len() && (chars[end] == '\u{FE0F}' || chars[end] == '\u{FE0E}') {
                    end += 1;
                }
            }
            if let Some((face, _)) =
                resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ch)
            {
                if let Some(lig_gids) = resolve_zwj_cluster_gsub(face, &chars[idx..end]) {
                    let mut drew_lig = false;
                    for gid in lig_gids {
                        let adv_px = if (face.sbix.is_some() || face.has_cbdt_bitmaps())
                            && !face.table_mask().has_truetype_outlines()
                            && !face.table_mask().has_cff_outlines()
                        {
                            sbix_emoji_advance_px(face, gid, q_size, q26_px, font_size_px)
                        } else {
                            (face.glyph_advance_q26(gid, q_size).0 as f32) * q26_px
                        };
                        if let Some(bmp) =
                            decode_color_bitmap_cached(face, gid, target_ppem, budget)
                        {
                            let em_box = (font_size_px * 1.08).min(adv_px);
                            let asc_ratio = ((face.typographic_ascender() as f32)
                                / (face.head.units_per_em.max(1) as f32))
                                .clamp(0.78, 0.92);
                            let dst = compute_color_bitmap_dest(
                                pen_x,
                                baseline_y_px,
                                adv_px,
                                em_box,
                                asc_ratio,
                                &bmp,
                            );
                            canvas.blit_rgba_image(
                                &bmp.image,
                                dst,
                                None,
                                ImageFillTechnique::ScaleToFit,
                                1.0,
                                None,
                            );
                            pen_x += adv_px;
                            drew_lig = true;
                        } else {
                            let origin =
                                PointQ26::new(Q26Pt((pen_x / q26_px).round() as i32), Q26Pt(0));
                            if let Ok(Some(layers)) = face.extract_colored_outline_layers(
                                gid,
                                0,
                                [color.r, color.g, color.b, color.a],
                                q_size,
                                origin,
                            ) {
                                for layer in layers {
                                    if !layer.outline.commands.is_empty() {
                                        let gp = RasterPath2D::from_glyph_outline_px(
                                            &layer.outline,
                                            q26_px,
                                            0.0,
                                            baseline_y_px,
                                        );
                                        let lc = ColorRgba8::rgba(
                                            layer.rgba[0],
                                            layer.rgba[1],
                                            layer.rgba[2],
                                            layer.rgba[3],
                                        );
                                        canvas.fill_path(
                                            &gp,
                                            FillRule::NonZero,
                                            &PaintShader::Solid(lc),
                                            BlendMode::SrcOver,
                                            budget,
                                        )?;
                                        drew_lig = true;
                                    }
                                }
                                pen_x += adv_px;
                            }
                        }
                    }
                    if drew_lig {
                        prev_gid = 0;
                        idx = end;
                        continue;
                    }
                }
            }
        }

        let mut drawn_by_font = false;
        if !force_procedural {
            if let Some((face, gid)) =
                resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ch)
            {
                let raw_adv = face.glyph_advance_q26(gid, q_size);
                let sub_opt = substitute_font_metrics(font_family, face, font_size_pt, monospace);
                let eff_adv = sub_opt
                    .map(|sub| sub.scale_char_advance_q26(ch, raw_adv, q_size))
                    .unwrap_or(raw_adv);
                let (eff_q_size_x, eff_q_size_y, x_center_delta_q26) = if let Some(sub) = sub_opt {
                    sub.outline_anisotropic_xy_q26(
                        raw_adv,
                        eff_adv,
                        q_size,
                        (ch as u32) < 0x0250,
                        bold || face.is_bold(),
                    )
                } else {
                    (q_size, q_size, 0)
                };
                if let Some(sub) = sub_opt {
                    if let Some(pc) = prev_ch {
                        let k = sub.pair_kerning_q26(pc, ch, q_size);
                        if k != 0 {
                            pen_x += (k as f32) * q26_px;
                        }
                    }
                } else if prev_gid != 0 && prev_face_fp == face.fingerprint {
                    let kern_units = face.pair_kerning_units(prev_gid, gid);
                    if kern_units != 0 {
                        pen_x +=
                            (face.design_units_to_q26(kern_units as i32, q_size).0 as f32) * q26_px;
                    }
                }
                let origin = PointQ26::new(
                    Q26Pt((pen_x / q26_px).round() as i32 + x_center_delta_q26),
                    Q26Pt(0),
                );
                if let Ok(Some(layers)) = face.extract_colored_outline_layers(
                    gid,
                    0,
                    [color.r, color.g, color.b, color.a],
                    q_size,
                    origin,
                ) {
                    for layer in layers {
                        if !layer.outline.commands.is_empty() {
                            let gp = apply_rot(RasterPath2D::from_glyph_outline_px(
                                &layer.outline,
                                q26_px,
                                0.0,
                                baseline_y_px,
                            ));
                            let lc = ColorRgba8::rgba(
                                layer.rgba[0],
                                layer.rgba[1],
                                layer.rgba[2],
                                layer.rgba[3],
                            );
                            canvas.fill_path(
                                &gp,
                                FillRule::NonZero,
                                &PaintShader::Solid(lc),
                                BlendMode::SrcOver,
                                budget,
                            )?;
                            drawn_by_font = true;
                        }
                    }
                }
                if !drawn_by_font {
                    if let Some(bmp) = decode_color_bitmap_cached(face, gid, target_ppem, budget) {
                        let adv_px = sbix_emoji_advance_px(face, gid, q_size, q26_px, font_size_px);
                        let em_box = (font_size_px * 1.24).min(adv_px);
                        let dst = compute_color_bitmap_dest(
                            pen_x,
                            baseline_y_px,
                            adv_px,
                            em_box,
                            0.84,
                            &bmp,
                        );
                        canvas.blit_rgba_image(
                            &bmp.image,
                            dst,
                            None,
                            ImageFillTechnique::ScaleToFit,
                            1.0,
                            None,
                        );
                        pen_x += adv_px;
                        prev_face_fp = face.fingerprint;
                        prev_gid = gid;
                        idx += 1;
                        continue;
                    }
                }
                if !drawn_by_font {
                    let synth_bold_px = if bold && !face.is_bold() {
                        (font_size_px * 0.045).clamp(0.45, 2.0)
                    } else {
                        0.0
                    };
                    if let Ok(outline) = face.extract_scaled_outline_xy(
                        gid,
                        eff_q_size_x,
                        eff_q_size_y,
                        origin,
                        italic,
                    ) {
                        if !outline.commands.is_empty() {
                            let gp = apply_rot(RasterPath2D::from_glyph_outline_px(
                                &outline,
                                q26_px,
                                0.0,
                                baseline_y_px,
                            ));
                            canvas.fill_text_path_sized(
                                &gp,
                                FillRule::NonZero,
                                shader,
                                BlendMode::SrcOver,
                                synth_bold_px,
                                font_size_px,
                                budget,
                            )?;
                            if let Some((sw_px, stroke_col)) = outline_stroke {
                                let st = StrokeStylePx::solid(sw_px);
                                canvas.stroke_path(
                                    &gp,
                                    &st,
                                    &PaintShader::Solid(stroke_col),
                                    BlendMode::SrcOver,
                                    budget,
                                )?;
                            }
                            drawn_by_font = true;
                        }
                    }
                }
                pen_x += (eff_adv.0 as f32) * q26_px;
                if extra_cjk_gap_px > 0.0 && is_cjk_justify_char(ch) && idx + 1 < chars.len() {
                    pen_x += extra_cjk_gap_px;
                }
                prev_face_fp = face.fingerprint;
                prev_gid = gid;
                prev_ch = Some(ch);
                if drawn_by_font || ch.is_whitespace() {
                    idx += 1;
                    continue;
                }
            }
        }

        if !drawn_by_font {
            let adv = char_advance_fallback_px(ch, font_size_px);
            let mut drew_design_fallback = false;
            if let Some(design) = synthesize_fallback_design_outline(ch) {
                if !design.commands.is_empty() {
                    let origin = PointQ26::new(Q26Pt((pen_x / q26_px).round() as i32), Q26Pt(0));
                    let shear_q16 = if italic { 13_926 } else { 0 };
                    let scaled = design.scale_to_page_q26(1000, q_size, origin, shear_q16);
                    let gp = apply_rot(RasterPath2D::from_glyph_outline_px(
                        &scaled,
                        q26_px,
                        0.0,
                        baseline_y_px,
                    ));
                    let synth_bold_px = if bold {
                        (font_size_px * 0.045).clamp(0.45, 2.0)
                    } else {
                        0.0
                    };
                    canvas.fill_text_path_sized(
                        &gp,
                        FillRule::NonZero,
                        shader,
                        BlendMode::SrcOver,
                        synth_bold_px,
                        font_size_px,
                        budget,
                    )?;
                    drew_design_fallback = true;
                }
            }
            if !drew_design_fallback {
                let (stroke_path, fill_path) = synthesize_fallback_glyph_paths_px(
                    ch,
                    pen_x,
                    baseline_y_px,
                    adv,
                    font_size_px,
                    italic,
                );
                if !fill_path.is_empty() {
                    let fp = apply_rot(fill_path);
                    canvas.fill_text_path_sized(
                        &fp,
                        FillRule::NonZero,
                        shader,
                        BlendMode::SrcOver,
                        0.0,
                        font_size_px,
                        budget,
                    )?;
                }
                if !stroke_path.is_empty() {
                    let sp = apply_rot(stroke_path);
                    let base_sw = (font_size_px * if bold { 0.125 } else { 0.088 }).max(0.85);
                    let mut st = StrokeStylePx::solid(base_sw);
                    st.cap = LineCap::Round;
                    st.join = LineJoin::Round;
                    canvas.stroke_path(&sp, &st, shader, BlendMode::SrcOver, budget)?;
                }
            }
            pen_x += adv;
            if extra_cjk_gap_px > 0.0 && is_cjk_justify_char(ch) && idx + 1 < chars.len() {
                pen_x += extra_cjk_gap_px;
            }
            prev_gid = 0;
            prev_ch = Some(ch);
        }
        idx += 1;
    }

    Ok(pen_x)
}

/// Resolves font-metric underline center offset below the baseline and stroke thickness in pixels.
fn resolve_underline_metrics_px(
    face_opt: Option<&FontFace>,
    font_family: &str,
    font_size_px: f32,
    q26_px: f32,
    monospace: bool,
) -> (f32, f32) {
    let font_size_pt = (font_size_px / (q26_px * 64.0)).max(1.0);
    if let Some(face) = face_opt {
        if let Some(sub) = substitute_font_metrics(font_family, face, font_size_pt, monospace) {
            let (pos_ratio, thk_ratio) = sub.underline_ratios();
            let thk_px = (font_size_px * thk_ratio).max(0.5);
            let center_off = (font_size_px * pos_ratio).max(0.8);
            return (center_off, thk_px);
        }
        if let Some(post) = &face.post {
            let upem_u16 = face.units_per_em().max(1);
            let upem = upem_u16 as f32;
            let pos_ratio = (-(post.underline_position as f32) / upem).clamp(0.085, 0.16);
            let thk_ratio = ((post.underline_thickness.max(1) as f32) / upem).clamp(0.048, 0.12);
            let thk_px = (font_size_px * thk_ratio).max(0.5);
            let half_thk = if upem_u16 > 1000 { 0.5 * thk_px } else { 0.0 };
            let center_off = (font_size_px * pos_ratio + half_thk).max(0.8);
            return (center_off, thk_px);
        }
    }
    let thk_px = (font_size_px * 0.052).max(0.5);
    let center_off = (font_size_px * 0.114).max(0.8);
    (center_off, thk_px)
}

/// Resolves font-metric strikethrough center offset above the baseline and stroke thickness in pixels.
fn resolve_strikeout_metrics_px(
    face_opt: Option<&FontFace>,
    font_family: &str,
    font_size_px: f32,
    q26_px: f32,
    monospace: bool,
) -> (f32, f32) {
    let font_size_pt = (font_size_px / (q26_px * 64.0)).max(1.0);
    if let Some(face) = face_opt {
        if substitute_font_metrics(font_family, face, font_size_pt, monospace).is_none() {
            if let Some(os2) = &face.os2 {
                let upem = (face.units_per_em().max(1)) as f32;
                let pos_ratio = ((os2.strikeout_position as f32) / upem).clamp(0.18, 0.42);
                let thk_ratio = ((os2.strikeout_size.max(1) as f32) / upem).clamp(0.035, 0.12);
                let thk_px = (font_size_px * thk_ratio).max(0.5);
                let center_off = font_size_px * pos_ratio;
                return (center_off, thk_px);
            }
        }
    }
    let thk_px = (font_size_px * 0.050).max(0.5);
    let center_off = font_size_px * 0.255;
    (center_off, thk_px)
}

/// Draws a horizontal text decoration rule with pixel-boundary stroke adjustment for rules
/// `>= 0.75px` thick so 1px underlines remain crisp rather than splitting across two scanlines.
#[allow(clippy::too_many_arguments)]
fn draw_text_decoration_rule_px(
    canvas: &mut RasterCanvas,
    x0: f32,
    x1: f32,
    center_y: f32,
    thickness_px: f32,
    color: ColorRgba8,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let lx = x0.min(x1);
    let rw = (x1 - x0).abs();
    if rw <= 0.1 || color.a == 0 {
        return Ok(());
    }
    let th = thickness_px.max(0.5);
    let (top, height) = if th >= 0.75 {
        let y0 = (center_y - 0.5 * th).round();
        let mut y1 = (center_y + 0.5 * th).round();
        if y1 <= y0 {
            y1 = y0 + 1.0;
        }
        (y0, y1 - y0)
    } else {
        (center_y - 0.5 * th, th)
    };
    let rect = RasterPath2D::rect_px(lx, top, rw, height);
    canvas.fill_path(
        &rect,
        FillRule::NonZero,
        &PaintShader::Solid(color),
        BlendMode::SrcOver,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_script_metrics_ratio(
    page: &PageScene,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    font_size_px: f32,
    q26_px: f32,
    is_superscript: bool,
) -> (f32, f32) {
    let font_size_pt = (font_size_px / (q26_px * 64.0)).max(1.0);
    let is_core_helvetica = font_family == "Helvetica"
        || font_family.starts_with("Helvetica-")
        || font_family == "HelveticaNeue";
    if !is_core_helvetica {
        if let Some((face, _)) =
            resolve_char_face_and_gid(page, font_family, bold, italic, monospace, 'x')
        {
            if substitute_font_metrics(font_family, face, font_size_pt, monospace).is_none() {
                if let Some(os2) = &face.os2 {
                    let upem = face.units_per_em().max(1) as f32;
                    if is_superscript {
                        if os2.superscript_y_size > 0 && os2.superscript_y_offset > 0 {
                            let scale = ((os2.superscript_y_size as f32) / upem).clamp(0.58, 0.72);
                            let off = -((os2.superscript_y_offset as f32) / upem).clamp(0.28, 0.40);
                            return (scale, off);
                        }
                    } else if os2.subscript_y_size > 0 && os2.subscript_y_offset > 0 {
                        let scale = ((os2.subscript_y_size as f32) / upem).clamp(0.58, 0.72);
                        let off = ((os2.subscript_y_offset as f32) / upem).clamp(0.10, 0.24);
                        return (scale, off);
                    }
                }
            }
        }
    }
    if is_superscript {
        (0.65, -0.34)
    } else {
        (0.65, 0.16)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_decoration_kind_span_px(
    canvas: &mut RasterCanvas,
    x0: f32,
    x1: f32,
    center_y: f32,
    thickness_px: f32,
    color: ColorRgba8,
    kind: TextDecorationKind,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    match kind {
        TextDecorationKind::Double => {
            let th = (thickness_px * 0.78).max(0.5);
            let gap = (th * 1.9).max(1.4);
            draw_text_decoration_rule_px(canvas, x0, x1, center_y - 0.5 * gap, th, color, budget)?;
            draw_text_decoration_rule_px(canvas, x0, x1, center_y + 0.5 * gap, th, color, budget)
        }
        TextDecorationKind::Wavy => {
            let lx = x0.min(x1);
            let rx = x0.max(x1);
            if rx - lx <= 0.5 || color.a == 0 {
                return Ok(());
            }
            let th = thickness_px.max(0.6);
            let amp = (th * 1.25).clamp(1.0, 2.5);
            let step = (amp * 2.2).max(2.4);
            let mut path = RasterPath2D::new();
            let mut cx = lx;
            let mut up = true;
            path.move_to(cx, center_y);
            while cx < rx {
                let nx = (cx + step).min(rx);
                let mx = 0.5 * (cx + nx);
                let ny = if up { center_y - amp } else { center_y + amp };
                path.quad_to(mx, ny, nx, center_y);
                cx = nx;
                up = !up;
            }
            let st = StrokeStylePx::solid(th);
            canvas.stroke_path(
                &path,
                &st,
                &PaintShader::Solid(color),
                BlendMode::SrcOver,
                budget,
            )
        }
        _ => draw_text_decoration_rule_px(canvas, x0, x1, center_y, thickness_px, color, budget),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_styled_decoration_for_segment(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    seg_text: &str,
    x0: f32,
    x1: f32,
    center_y: f32,
    thickness_px: f32,
    color: ColorRgba8,
    kind: TextDecorationKind,
    word_only: bool,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    extra_space_px: f32,
    q26_px: f32,
    force_procedural: bool,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if !word_only || !seg_text.contains(char::is_whitespace) {
        return draw_decoration_kind_span_px(
            canvas,
            x0,
            x1,
            center_y,
            thickness_px,
            color,
            kind,
            budget,
        );
    }
    let mut cur_x = x0;
    let mut i = 0usize;
    let bytes = seg_text.as_bytes();
    while i < bytes.len() {
        let rest = &seg_text[i..];
        let mut chars = rest.char_indices();
        let Some((_, first_ch)) = chars.next() else {
            break;
        };
        let is_ws = first_ch.is_whitespace();
        let mut span_end = rest.len();
        for (bi, ch) in chars {
            if ch.is_whitespace() != is_ws {
                span_end = bi;
                break;
            }
        }
        let chunk = &rest[..span_end];
        let w = measure_text_run_styled_px(
            page,
            chunk,
            cur_x,
            font_size_px,
            font_family,
            bold,
            italic,
            monospace,
            extra_space_px,
            q26_px,
            force_procedural,
        );
        if !is_ws && w > 0.2 {
            draw_decoration_kind_span_px(
                canvas,
                cur_x,
                (cur_x + w).min(x1),
                center_y,
                thickness_px,
                color,
                kind,
                budget,
            )?;
        }
        cur_x += w;
        i += span_end;
    }
    Ok(())
}

fn render_line_rubies(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    line: &PositionedLine,
    q26_px: f32,
    pt_px: f32,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let rubies = page.ruby_annotations();
    if rubies.is_empty() {
        return Ok(());
    }
    for rb in rubies {
        if rb.base_utf16_start >= line.utf16_start && rb.base_utf16_start < line.utf16_end {
            let rx = (rb.x.0 as f32) * q26_px;
            let rfsz = ((rb.font_size.0 as f32) * q26_px).max(3.5);
            let rby = snap_baseline_px((rb.baseline_y.0 as f32) * q26_px, rfsz, pt_px);
            let rcol = parse_css_color(&rb.color_hex, ColorRgba8::rgb(0, 0, 0));
            let _ = render_text_run_styled(
                canvas,
                page,
                &rb.ruby_text,
                rx,
                rby,
                rfsz,
                &rb.font_family,
                false,
                false,
                false,
                0.0,
                rcol,
                cfg.force_procedural_glyphs,
                budget,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn render_plain_text_run(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    text: &str,
    x_px: f32,
    baseline_y_px: f32,
    font_size_px: f32,
    bold: bool,
    italic: bool,
    color: ColorRgba8,
    force_procedural: bool,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let snapped_y = snap_baseline_px(baseline_y_px, font_size_px, canvas.pt_to_px());
    let _ = render_text_run_styled(
        canvas,
        page,
        text,
        x_px,
        snapped_y,
        font_size_px,
        "HelveticaNeue",
        bold,
        italic,
        false,
        0.0,
        color,
        force_procedural,
        budget,
    )?;
    Ok(())
}

#[inline]
pub fn estimate_text_width_px(text: &str, font_size_px: f32) -> f32 {
    text.chars()
        .map(|c| char_advance_fallback_px(c, font_size_px))
        .sum()
}

#[inline]
fn char_advance_fallback_px(ch: char, font_size_px: f32) -> f32 {
    if ch == ' ' || ch == '\u{00A0}' {
        return font_size_px * 0.30;
    }
    if (ch as u32) >= 0x1F300 {
        return font_size_px * 1.34;
    }
    let m = fallback_glyph_metrics(ch);
    if m.is_fullwidth {
        font_size_px * ((m.advance_units_1000 as f32) / 1000.0)
    } else {
        font_size_px * 0.55
    }
}

#[cfg(test)]
mod narrow_cell_wrap_tests {
    use super::*;
    use pgx2_layout::{LayoutConfig, PageScene};
    use pgx2_model::PagesDocument;

    #[test]
    fn narrow_table_cell_wraps_long_word_character_by_character() {
        let mut doc = PagesDocument::new_blank_korean_a4("x").unwrap();
        let scene = pgx2_layout::paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        let page: &PageScene = &scene.pages[0];
        let lines = wrap_cell_text_measured_px(
            page,
            "ModelGraph",
            12.0,
            "Helvetica",
            false,
            false,
            10.0,
            1.0 / 64.0,
            true,
        );
        assert!(
            lines.len() >= 5,
            "long word in 10px narrow column must wrap character-by-character, got {:?}",
            lines
        );
        assert_eq!(lines.concat(), "ModelGraph");
    }
}
