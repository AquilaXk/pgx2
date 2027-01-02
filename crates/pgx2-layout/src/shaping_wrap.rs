#![forbid(unsafe_code)]

//! Paragraph shaping, line wrapping, inline run segmentation, metadata caching, and floating box layout.

use crate::shaping_bridge::{
    apply_tracking_to_shaped_line, greedy_break_from_opportunities_ext,
    shape_and_wrap_paragraph_opentype_calibrated_ext,
};
use crate::*;
use pgx2_contracts::{Affine2DQ26, Q26Pt, SecurityBudget};
use pgx2_drawable::{
    ContourBandPlacement, ContourWrapBitGrid, DrawableContent, DrawableNode, RectF32, WrapFitMode,
};
use pgx2_font::{fallback_glyph_metrics, substitute_font_metrics};
use pgx2_image::{decode_image, raw_bytes_to_svg_data_uri_fast, RasterImage};
use pgx2_model::{
    decode_section_object, BodyStorageSnapshot, CellAlign, CellValue, CharacterStyleSummary,
    ColumnLayoutSpec, ColumnStyleSummary, CommentScope, CommentSpan, ExtendedCharacterStyle,
    ExtendedParagraphStyle, FloatingShape, HyperlinkSpan, LineSpacingMode, ModelError,
    PagesDocument, PagesSection, PagesTable, ParagraphStyleSummary, RgbaColor, SectionStartKind,
    ShapeAnchor, StyleRun, TextAlignment, TrackedChangeKind, TrackedChangeSpan, VerticalTextAlign,
    SECTION_BREAK_CHAR,
};
use pgx2_shaping::ShapingWordCache;
use pgx2_wire::{ObjectId, RawMessage};
use std::collections::BTreeMap;
use std::sync::Arc;

fn is_forbidden_line_start(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']' | '}' | '”' | '’' | '〉' | '》' | '」' | '』'
    )
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    let u = ch as u32;
    (0xAC00..=0xD7A3).contains(&u)
        || (0x1100..=0x11FF).contains(&u)
        || (0x3130..=0x318F).contains(&u)
        || (0x3040..=0x30FF).contains(&u)
        || (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || u >= 0x1F300
}

#[inline]
pub(crate) fn measure_char_q26(ch: char, font_size: FpPt, bold: bool, cfg: &LayoutConfig) -> i32 {
    if ch == '\u{0005}' || ch == '\u{2028}' || ch == SECTION_BREAK_CHAR {
        return 0;
    }
    if ch == '\u{2007}' {
        return (font_size.0 * 55) / 100;
    }
    if ch == '\u{2009}' {
        return (font_size.0 * 20) / 100;
    }
    let q_size = Q26Pt(font_size.0);
    if let Some(face) = cfg.active_shaping_face(bold) {
        let gid = face.glyph_id(ch);
        if gid != 0 {
            if face.sbix.is_some()
                && !face.table_mask().has_truetype_outlines()
                && !face.table_mask().has_cff_outlines()
            {
                return face.color_glyph_advance_q26(gid, q_size).0;
            }
            return face.glyph_advance_q26(gid, q_size).0;
        }
        if (ch as u32) >= 0x1F300 {
            return ((font_size.0 as i64 * 134) / 100) as i32;
        }
        let cp = ch as u32;
        if (0x0590..=0x06FF).contains(&cp)
            || (0x0750..=0x077F).contains(&cp)
            || (0x08A0..=0x08FF).contains(&cp)
        {
            if let Some(reg) = cfg.font_registry.as_ref() {
                if let Some((fb_id, fb_gid)) = reg.resolve_char_fallback(0, ch) {
                    if let Some(fb_face) = reg.face(fb_id) {
                        let adv = fb_face.glyph_advance_q26(fb_gid, q_size).0;
                        if adv > 0 {
                            let is_arabic = (0x0600..=0x06FF).contains(&cp)
                                || (0x0750..=0x077F).contains(&cp)
                                || (0x08A0..=0x08FF).contains(&cp);
                            if is_arabic
                                && (fb_face.names.family.contains("DejaVu")
                                    || fb_face.names.effective_family().contains("DejaVu"))
                            {
                                return ((adv as i64 * 64) / 100) as i32;
                            }
                            return adv;
                        }
                    }
                }
            }
        }
        let fb = fallback_glyph_metrics(ch);
        if fb.is_fullwidth {
            return fb.advance_q26(q_size).0;
        }
    }
    if bold {
        if let Some(bf) = &cfg.bold_font {
            return bf.advance_q26(ch, font_size);
        }
    }
    if let Some(rf) = &cfg.regular_font {
        return rf.advance_q26(ch, font_size);
    }
    if ch == ' ' || ch == '\u{00A0}' {
        (font_size.0 * 31) / 100
    } else if (ch as u32) >= 0x1F300 {
        ((font_size.0 as i64 * 134) / 100) as i32
    } else if is_cjk_or_fullwidth(ch) {
        fallback_glyph_metrics(ch).advance_q26(q_size).0
    } else {
        (font_size.0 * 55) / 100
    }
}

#[inline]
fn scale_q26_pct_capped(font_q26: i32, pct: i64, lh: i32, shift: u32) -> i32 {
    let scaled = ((font_q26 as i64) * pct / 100).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    scaled.min(lh.saturating_sub(font_q26 >> shift))
}

#[inline]
fn scale_q26_x64_clamped(font_q26: i32, mult_x64: i64) -> i32 {
    (((font_q26 as i64) * mult_x64) >> 6).clamp(FpPt::SCALE as i64, i32::MAX as i64) as i32
}

#[inline]
pub(crate) fn compute_line_metrics(font_size: FpPt, bold: bool, cfg: &LayoutConfig) -> (i32, i32) {
    if let Some(face) = cfg.active_shaping_face(bold) {
        let lh = if cfg.line_height_ratio_x64 == 78 {
            let lead_x64 = if face.names.family.contains("Lucida") {
                67
            } else if face.names.family.contains("Helvetica") || face.typographic_line_gap() > 0 {
                64
            } else {
                65
            };
            face.natural_line_height_q26(Q26Pt(font_size.0), lead_x64).0
        } else {
            (font_size.0 * cfg.line_height_ratio_x64) >> 6
        };
        let bo = face
            .baseline_offset_q26(Q26Pt(font_size.0))
            .0
            .min(lh - (font_size.0 >> 3));
        return (lh.max(font_size.0), bo.max((font_size.0 * 78) / 100));
    }
    let font_opt = if bold {
        cfg.bold_font.as_ref().or(cfg.regular_font.as_ref())
    } else {
        cfg.regular_font.as_ref()
    };
    if let Some(f) = font_opt {
        let lh = (font_size.0 * cfg.line_height_ratio_x64) >> 6;
        let bo = f
            .baseline_offset_q26(font_size)
            .min(lh - (font_size.0 >> 3));
        (lh.max(font_size.0), bo.max((font_size.0 * 78) / 100))
    } else {
        let lh = (font_size.0 * cfg.line_height_ratio_x64) >> 6;
        let bo = (font_size.0 * 82) / 100;
        (lh, bo)
    }
}

#[inline]
pub(crate) fn compute_line_metrics_for_style(
    font_size: FpPt,
    style: &ParagraphStyleSummary,
    cfg: &LayoutConfig,
) -> (i32, i32) {
    compute_line_metrics_for_style_ext(font_size, style, None, cfg)
}

#[inline]
pub(crate) fn compute_line_metrics_for_style_ext(
    font_size: FpPt,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    cfg: &LayoutConfig,
) -> (i32, i32) {
    let is_mono = style.font_family.contains("Menlo")
        || style.font_family.contains("Mono")
        || style.font_family.contains("Courier");
    let (mut lh, mut bo) = if let Some((_, face)) = cfg.resolve_face_for_style(
        &style.font_family,
        style.bold_heading,
        style.italic,
        is_mono,
    ) {
        if let Some(sub) =
            substitute_font_metrics(&style.font_family, face, style.font_size_pt, is_mono)
        {
            let is_helv_core =
                style.font_family == "Helvetica" || style.font_family.starts_with("Helvetica-");
            let is_true_ios_helv_sub = is_helv_core
                && style
                    .line_spacing_multiple
                    .is_some_and(|m| (m - 1.052).abs() < 0.0015);
            let is_modern_helv_105_sub = is_helv_core
                && style
                    .line_spacing_multiple
                    .is_some_and(|m| (m - 1.05).abs() < 0.0015);
            let is_ios_helv_sub = is_true_ios_helv_sub || is_modern_helv_105_sub;
            let is_helv_small_sub = is_helv_core && !is_ios_helv_sub && style.font_size_pt < 12.5;
            let is_hn_reg_display = !style.bold_heading
                && style.font_size_pt >= 19.5
                && (style.font_family == "HelveticaNeue" || style.font_family == "Helvetica Neue");
            let is_lucida_sub = style.font_family.contains("Lucida");
            let has_multi_spacing = matches!(
                ext_style.and_then(|e| e.line_spacing),
                Some(LineSpacingMode::Multiple(m)) if m > 1.08
            ) || style.line_spacing_multiple.is_some_and(|m| m > 1.08);
            let is_hn_small_multi_sub = !style.bold_heading
                && has_multi_spacing
                && style.font_size_pt <= 12.5
                && (style.font_family == "HelveticaNeue" || style.font_family == "Helvetica Neue");
            let is_hn_bold_mid_multi_sub = style.bold_heading
                && has_multi_spacing
                && style.font_size_pt > 12.5
                && style.font_size_pt < 19.5
                && (style.font_family.contains("HelveticaNeue")
                    || style.font_family.contains("Helvetica Neue"));
            let is_hn_bold_display_multi_sub = style.bold_heading
                && has_multi_spacing
                && style.font_size_pt >= 19.5
                && style.font_size_pt < 26.0
                && (style.font_family.contains("HelveticaNeue")
                    || style.font_family.contains("Helvetica Neue"));
            let is_cjk_multi_sub = has_multi_spacing
                && (style.font_family.contains("AppleSDGothic")
                    || face.names.postscript_name.contains("NotoSansKR"));
            let lh = if cfg.line_height_ratio_x64 == 78 {
                if is_true_ios_helv_sub && style.font_size_pt >= 12.5 {
                    scale_q26_x64_clamped(font_size.0, 79)
                } else if is_modern_helv_105_sub && style.font_size_pt >= 12.5 {
                    let mult_x64 = if style.font_size_pt >= 16.5 { 77 } else { 79 };
                    scale_q26_x64_clamped(font_size.0, mult_x64)
                } else if is_helv_small_sub || (is_ios_helv_sub && style.font_size_pt < 12.5) {
                    let snap_helv_int = (style.font_size_pt - style.font_size_pt.round()).abs()
                        < 0.05
                        || style.font_size_pt < 10.0;
                    let raw = scale_q26_x64_clamped(font_size.0, 77);
                    if snap_helv_int {
                        (raw.saturating_add(FpPt::SCALE >> 1) / FpPt::SCALE)
                            .saturating_mul(FpPt::SCALE)
                    } else {
                        raw
                    }
                } else if is_hn_reg_display || is_lucida_sub {
                    let raw = sub.line_height_q26(Q26Pt(font_size.0)).0;
                    ((raw + (FpPt::SCALE >> 1)) / FpPt::SCALE) * FpPt::SCALE
                } else if is_hn_bold_display_multi_sub && style.font_size_pt < 24.0 {
                    let raw = sub.line_height_q26(Q26Pt(font_size.0)).0;
                    (((raw as i64) * 1240 + 610) / 1221) as i32
                } else if is_hn_small_multi_sub {
                    let raw = sub.line_height_q26(Q26Pt(font_size.0)).0;
                    (((raw as i64) * 1086 + 550) / 1100) as i32
                } else if is_cjk_multi_sub {
                    let raw = sub.line_height_q26(Q26Pt(font_size.0)).0;
                    (((raw as i64) * 1200 + 610) / 1220) as i32
                } else {
                    sub.line_height_q26(Q26Pt(font_size.0)).0
                }
            } else {
                (font_size.0 * cfg.line_height_ratio_x64) >> 6
            };
            let is_helv_frac_small = is_helv_small_sub
                && style.font_size_pt < 10.8
                && (style.font_size_pt - style.font_size_pt.round()).abs() >= 0.05;
            let bo = if is_true_ios_helv_sub {
                scale_q26_pct_capped(font_size.0, 97, lh, 3)
            } else if is_modern_helv_105_sub {
                let pct = if style.font_size_pt < 12.5 {
                    94
                } else if style.font_size_pt < 16.5 {
                    97
                } else {
                    96
                };
                scale_q26_pct_capped(font_size.0, pct, lh, 3)
            } else if is_helv_frac_small {
                scale_q26_pct_capped(font_size.0, 98, lh, 3)
            } else if is_helv_small_sub {
                scale_q26_pct_capped(font_size.0, 88, lh, 3)
            } else if is_hn_reg_display {
                scale_q26_pct_capped(font_size.0, 99, lh, 3)
            } else if is_hn_bold_display_multi_sub {
                scale_q26_pct_capped(font_size.0, 102, lh, 3)
            } else if is_hn_bold_mid_multi_sub {
                scale_q26_pct_capped(font_size.0, 103, lh, 3)
            } else {
                sub.baseline_offset_q26(Q26Pt(font_size.0))
                    .0
                    .min(lh.saturating_sub(font_size.0 >> 3))
            };
            let min_bo =
                ((font_size.0 as i64) * 75 / 100).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            (lh.max(font_size.0), bo.max(min_bo))
        } else {
            let is_helv_core =
                style.font_family == "Helvetica" || style.font_family.starts_with("Helvetica-");
            let helv_no_gap = is_helv_core && face.typographic_line_gap() == 0;
            let is_hn_small = (style.font_family == "HelveticaNeue"
                || style.font_family == "Helvetica Neue")
                && !style.bold_heading
                && style.font_size_pt <= 12.5;
            let is_hn_bold_large = style.bold_heading
                && style.font_size_pt > 12.5
                && (style.font_family.contains("HelveticaNeue")
                    || style.font_family.contains("Helvetica Neue"));
            let is_hn_bold_display = style.bold_heading
                && style.font_size_pt >= 19.5
                && (style.font_family.contains("HelveticaNeue")
                    || style.font_family.contains("Helvetica Neue"));
            let is_hn_reg_display = !style.bold_heading
                && style.font_size_pt >= 19.5
                && (style.font_family == "HelveticaNeue" || style.font_family == "Helvetica Neue");
            let is_lucida =
                face.names.family.contains("Lucida") || style.font_family.contains("Lucida");
            let is_true_ios_helv = helv_no_gap
                && style
                    .line_spacing_multiple
                    .is_some_and(|m| (m - 1.052).abs() < 0.0015);
            let is_modern_helv_105 = helv_no_gap
                && style
                    .line_spacing_multiple
                    .is_some_and(|m| (m - 1.05).abs() < 0.0015);
            let lh = if cfg.line_height_ratio_x64 == 78 {
                if is_true_ios_helv && style.font_size_pt >= 12.5 {
                    scale_q26_x64_clamped(font_size.0, 79)
                } else if is_modern_helv_105 && style.font_size_pt >= 12.5 {
                    let mult_x64 = if style.font_size_pt >= 16.5 { 77 } else { 79 };
                    scale_q26_x64_clamped(font_size.0, mult_x64)
                } else {
                    let has_multi_spacing =
                        matches!(
                            ext_style.and_then(|e| e.line_spacing),
                            Some(LineSpacingMode::Multiple(m)) if m > 1.08
                        ) || style.line_spacing_multiple.is_some_and(|m| m > 1.08);
                    let is_hn_family = style.font_family == "HelveticaNeue"
                        || style.font_family == "Helvetica Neue"
                        || style.font_family.starts_with("HelveticaNeue-")
                        || style.font_family.starts_with("Helvetica Neue ");
                    let is_hn_small_multi = !style.bold_heading
                        && has_multi_spacing
                        && style.font_size_pt <= 12.5
                        && (style.font_family == "HelveticaNeue"
                            || style.font_family == "Helvetica Neue");
                    let is_cjk_multi = has_multi_spacing
                        && (face.names.family.contains("AppleSDGothic")
                            || style.font_family.contains("AppleSDGothic"));
                    let lead_x64 = if is_lucida {
                        67
                    } else if is_hn_family && style.font_size_pt <= 12.5 {
                        if is_hn_small_multi {
                            64
                        } else if style.bold_heading && has_multi_spacing {
                            59
                        } else if has_multi_spacing {
                            58
                        } else {
                            59
                        }
                    } else if helv_no_gap {
                        if style.font_size_pt >= 13.5 {
                            78
                        } else if style.font_size_pt < 12.5 {
                            77
                        } else {
                            75
                        }
                    } else if is_hn_bold_display {
                        65
                    } else if face.names.postscript_name == "ArialUnicodeMS" {
                        66
                    } else if face.names.family.contains("Helvetica")
                        || style.font_family.contains("Helvetica")
                        || is_cjk_multi
                        || face.typographic_line_gap() > 0
                    {
                        64
                    } else {
                        65
                    };
                    let raw_lh = if is_hn_small_multi {
                        let base_lh = face.natural_line_height_q26(Q26Pt(font_size.0), 64).0;
                        (((base_lh as i64) * 233 + 128) >> 8) as i32
                    } else if !is_lucida
                        && !is_hn_family
                        && !helv_no_gap
                        && !is_hn_bold_display
                        && !is_cjk_multi
                        && face.names.postscript_name != "ArialUnicodeMS"
                        && !face.names.family.contains("Helvetica")
                        && !style.font_family.contains("Helvetica")
                        && !face.names.family.contains("AppleSDGothic")
                        && !style.font_family.contains("AppleSDGothic")
                        && !face.names.family.contains("Arial")
                        && !style.font_family.contains("Arial")
                        && !face.names.family.contains("Times")
                        && !style.font_family.contains("Times")
                        && !face.names.family.contains("Georgia")
                        && !style.font_family.contains("Georgia")
                        && !face.names.family.contains("Menlo")
                        && !style.font_family.contains("Menlo")
                        && !face.names.family.contains("Courier")
                        && !style.font_family.contains("Courier")
                        && !face.names.family.contains("Gill")
                        && !style.font_family.contains("Gill")
                        && !face.names.family.contains("Avenir")
                        && !style.font_family.contains("Avenir")
                        && !face.names.family.contains("Optima")
                        && !style.font_family.contains("Optima")
                        && !face.names.family.contains("Baskerville")
                        && !style.font_family.contains("Baskerville")
                        && !face.names.family.contains("Palatino")
                        && !style.font_family.contains("Palatino")
                        && !face.names.family.contains("Futura")
                        && !style.font_family.contains("Futura")
                        && !face.names.family.contains("Verdana")
                        && !style.font_family.contains("Verdana")
                        && !face.names.family.contains("SF")
                        && !face.names.family.contains("System")
                        && !style.font_family.contains("SF")
                        && !style.font_family.is_empty()
                    {
                        let hm = face.hhea_vertical_metrics();
                        let hhea_span = (hm.effective_ascender as i32)
                            .saturating_sub(hm.effective_descender as i32)
                            .saturating_add(hm.effective_line_gap.max(0) as i32);
                        if hhea_span > 0 {
                            face.design_units_to_q26(hhea_span, Q26Pt(font_size.0)).0
                        } else {
                            face.natural_line_height_q26(Q26Pt(font_size.0), lead_x64).0
                        }
                    } else {
                        face.natural_line_height_q26(Q26Pt(font_size.0), lead_x64).0
                    };
                    let snap_helv_int = helv_no_gap
                        && style.font_size_pt < 12.5
                        && ((style.font_size_pt - style.font_size_pt.round()).abs() < 0.05
                            || style.font_size_pt < 10.0);
                    if is_hn_reg_display || is_lucida || snap_helv_int {
                        ((raw_lh + (FpPt::SCALE >> 1)) / FpPt::SCALE) * FpPt::SCALE
                    } else {
                        raw_lh
                    }
                }
            } else {
                (font_size.0 * cfg.line_height_ratio_x64) >> 6
            };
            let bo = if is_true_ios_helv {
                scale_q26_pct_capped(font_size.0, 97, lh, 3)
            } else if is_modern_helv_105 {
                let pct = if style.font_size_pt < 12.5 {
                    94
                } else if style.font_size_pt < 16.5 {
                    97
                } else {
                    96
                };
                scale_q26_pct_capped(font_size.0, pct, lh, 3)
            } else if helv_no_gap && style.font_size_pt >= 13.5 {
                scale_q26_pct_capped(font_size.0, 102, lh, 3)
            } else if helv_no_gap
                && style.font_size_pt < 10.8
                && (style.font_size_pt - style.font_size_pt.round()).abs() >= 0.05
            {
                scale_q26_pct_capped(font_size.0, 98, lh, 3)
            } else if helv_no_gap
                && (style.font_size_pt < 12.5 || (style.font_size_pt < 13.5 && style.bold_heading))
            {
                scale_q26_pct_capped(font_size.0, 88, lh, 3)
            } else if is_lucida {
                ((font_size.0 * 980) / 1000).min(lh - (font_size.0 >> 3))
            } else if is_hn_reg_display {
                ((font_size.0 * 99) / 100).min(lh - (font_size.0 >> 3))
            } else if is_hn_bold_display {
                ((font_size.0 * 102) / 100).min(lh - (font_size.0 >> 3))
            } else if is_hn_bold_large {
                ((font_size.0 * 103) / 100).min(lh - (font_size.0 >> 3))
            } else if is_hn_small {
                ((font_size.0 * 912) / 1000).min(lh - (font_size.0 >> 3))
            } else if face.names.family.contains("AppleSDGothic")
                || style.font_family.contains("AppleSDGothic")
            {
                let cjk_asc_pct = if style.font_size_pt >= 18.0 { 92 } else { 94 };
                face.baseline_offset_q26(Q26Pt(font_size.0))
                    .0
                    .max((font_size.0 * cjk_asc_pct) / 100)
                    .min(lh - (font_size.0 >> 3))
            } else if face.names.postscript_name == "ArialUnicodeMS" {
                ((font_size.0 * 92) / 100).min(lh - (font_size.0 >> 3))
            } else {
                face.baseline_offset_q26(Q26Pt(font_size.0))
                    .0
                    .min(lh - (font_size.0 >> 3))
            };
            let min_bo =
                ((font_size.0 as i64) * 78 / 100).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            (lh.max(font_size.0), bo.max(min_bo))
        }
    } else {
        compute_line_metrics(font_size, style.bold_heading, cfg)
    };
    let mut exact_mode = false;
    match ext_style.and_then(|e| e.line_spacing) {
        Some(LineSpacingMode::Multiple(mult)) => {
            if mult > 0.1 && mult < 10.0 {
                lh = ((lh as f32) * mult).round() as i32;
            }
        }
        Some(LineSpacingMode::ExactPt(pt)) => {
            lh = FpPt::from_f32(pt.max(1.0)).0;
            bo = bo.min(lh - (lh >> 3)).max((lh * 65) / 100);
            exact_mode = true;
        }
        Some(LineSpacingMode::AtLeastPt(pt)) => {
            lh = lh.max(FpPt::from_f32(pt.max(1.0)).0);
        }
        Some(LineSpacingMode::MaximumPt(pt)) => {
            lh = lh.min(FpPt::from_f32(pt.max(1.0)).0).max(font_size.0);
            bo = bo.min(lh - (lh >> 3)).max((lh * 65) / 100);
        }
        Some(LineSpacingMode::BetweenPt(_)) => {}
        None | Some(_) => {
            if let Some(mult) = style.line_spacing_multiple {
                let is_ios_marker = style.font_family == "Helvetica" && (mult - 1.052).abs() < 0.01;
                if !is_ios_marker && mult > 0.5 && mult < 5.0 {
                    lh = ((lh as f32) * mult).round() as i32;
                }
            }
        }
    }
    if !exact_mode && ext_style.is_some_and(|e| e.writing_direction_rtl) {
        if style.font_family == "ArialMT" {
            lh = (((lh as i64) * 95 + 50) / 100).clamp(FpPt::SCALE as i64, i32::MAX as i64) as i32;
            bo = bo.min(lh.saturating_sub(font_size.0 >> 3));
        } else if style.font_family == "Helvetica" || style.font_family.starts_with("Helvetica-") {
            lh = (((lh as i64) * 94 + 50) / 100).clamp(FpPt::SCALE as i64, i32::MAX as i64) as i32;
            bo = bo.min(lh.saturating_sub(font_size.0 >> 3));
        }
    }
    if exact_mode {
        (lh.max(FpPt::SCALE), bo)
    } else {
        (lh.max(font_size.0), bo)
    }
}

/// Expands line height and baseline offset when CJK/Hangul characters on a line trigger
/// fallback font line-box union (`max(asc) + max(|desc|) + max(gap)`).
pub(crate) fn apply_cjk_fallback_line_metrics(
    display_text: &str,
    font_fp: FpPt,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    cfg: &LayoutConfig,
    line_h: &mut i32,
    baseline_off: &mut i32,
) {
    if matches!(
        ext_style.and_then(|e| e.line_spacing),
        Some(LineSpacingMode::ExactPt(_))
    ) {
        return;
    }
    let has_cjk = display_text
        .chars()
        .any(|c| is_cjk_or_fullwidth(c) && (c as u32) < 0x1F300);
    if !has_cjk {
        return;
    }
    let is_mono = style.font_family.contains("Menlo")
        || style.font_family.contains("Mono")
        || style.font_family.contains("Courier");
    let primary_opt = cfg.resolve_face_for_style(
        &style.font_family,
        style.bold_heading,
        style.italic,
        is_mono,
    );
    let q_size = Q26Pt(font_fp.0);
    let missing_cjk_char = primary_opt.and_then(|(_, face)| {
        display_text
            .chars()
            .find(|&c| is_cjk_or_fullwidth(c) && (c as u32) < 0x1F300 && face.glyph_id(c) == 0)
    });
    let needs_fallback_union = primary_opt.is_none() || missing_cjk_char.is_some();
    if !needs_fallback_union {
        if let Some((_, face)) = primary_opt {
            let asc_q26 = face
                .design_units_to_q26(face.typographic_ascender().max(0) as i32, q_size)
                .0;
            let floor_ratio = if face.names.family.contains("AppleSDGothic")
                || style.font_family.contains("AppleSDGothic")
            {
                if style.font_size_pt >= 18.0 {
                    92
                } else {
                    94
                }
            } else {
                90
            };
            let target_bo = asc_q26.max((font_fp.0 * floor_ratio) / 100);
            *baseline_off = (*baseline_off)
                .max(target_bo)
                .min(*line_h - (font_fp.0 >> 3));
        }
        return;
    }
    let sample_cjk = missing_cjk_char.unwrap_or_else(|| {
        display_text
            .chars()
            .find(|&c| is_cjk_or_fullwidth(c) && (c as u32) < 0x1F300)
            .unwrap_or('\u{AC00}')
    });
    let (mut max_asc, mut max_desc, mut max_gap) = if let Some((_, face)) = primary_opt {
        let mut asc = face
            .design_units_to_q26(face.typographic_ascender().max(0) as i32, q_size)
            .0;
        if let Some(sub) =
            substitute_font_metrics(&style.font_family, face, style.font_size_pt, is_mono)
        {
            let target_asc = if style.bold_heading && style.font_size_pt > 12.5 {
                ((font_fp.0 as i64) * 975 + 500) / 1000
            } else {
                sub.baseline_offset_q26(q_size).0 as i64
            };
            asc = asc.max(target_asc as i32);
        }
        (
            asc,
            face.design_units_to_q26((-face.typographic_descender()).max(0) as i32, q_size)
                .0,
            face.design_units_to_q26(face.typographic_line_gap().max(0) as i32, q_size)
                .0,
        )
    } else {
        (
            (font_fp.0 * 92) / 100,
            (font_fp.0 * 22) / 100,
            (font_fp.0 * 3) / 100,
        )
    };
    let fb_face_opt = primary_opt.and_then(|(prim_id, _)| {
        cfg.font_registry
            .as_ref()
            .and_then(|reg| {
                reg.resolve_char_fallback(prim_id, sample_cjk)
                    .or_else(|| reg.resolve_char_fallback(prim_id, '\u{AC00}'))
            })
            .and_then(|(fb_id, _)| cfg.font_registry.as_ref().and_then(|r| r.face(fb_id)))
    });
    let Some(fb) = fb_face_opt else {
        return;
    };
    let primary_is_cjk = primary_opt.is_some_and(|(_, face)| {
        face.names.family.contains("AppleSDGothic")
            || style.font_family.contains("AppleSDGothic")
            || face.names.family.contains("Noto Sans KR")
            || face.names.postscript_name.contains("NotoSansKR")
    });
    let gap_cap = if primary_is_cjk {
        (font_fp.0 * 9) / 100
    } else {
        (font_fp.0 * 14) / 100
    };
    let prev_gap = max_gap;
    max_asc = max_asc.max(
        fb.design_units_to_q26(fb.typographic_ascender().max(0) as i32, q_size)
            .0,
    );
    max_desc = max_desc.max(
        fb.design_units_to_q26((-fb.typographic_descender()).max(0) as i32, q_size)
            .0,
    );
    let fb_gap = fb
        .design_units_to_q26(fb.typographic_line_gap().max(0) as i32, q_size)
        .0
        .min(gap_cap);
    max_gap = max_gap.max(fb_gap);
    let added_gap = (max_gap - prev_gap).max(0);
    let mut union_lh = max_asc + max_desc + max_gap;
    if !primary_is_cjk && (style.font_size_pt >= 13.5 || style.font_family == "ArialUnicodeMS") {
        let cjk_fallback_floor = ((font_fp.0 as i64 * 140) / 100) as i32;
        union_lh = union_lh.max(cjk_fallback_floor);
    }
    match ext_style.and_then(|e| e.line_spacing) {
        Some(LineSpacingMode::Multiple(mult)) if mult > 0.1 && mult < 10.0 => {
            union_lh = ((union_lh as f32) * mult).round() as i32;
        }
        Some(LineSpacingMode::AtLeastPt(pt)) => {
            union_lh = union_lh.max(FpPt::from_f32(pt.max(1.0)).0);
        }
        Some(LineSpacingMode::MaximumPt(pt)) => {
            union_lh = union_lh.min(FpPt::from_f32(pt.max(1.0)).0).max(font_fp.0);
        }
        Some(LineSpacingMode::BetweenPt(_)) => {}
        _ => {
            if let Some(mult) = style.line_spacing_multiple {
                if mult > 0.5 && mult < 5.0 {
                    union_lh = ((union_lh as f32) * mult).round() as i32;
                }
            }
        }
    }
    if union_lh > *line_h {
        *line_h = union_lh;
    }
    let extra_top = if primary_is_cjk {
        added_gap
    } else {
        (font_fp.0 * 6) / 100
    };
    let target_bo = (max_asc + extra_top).min(*line_h - (font_fp.0 >> 3));
    if target_bo > *baseline_off {
        *baseline_off = target_bo;
    }
}

pub(crate) fn tokenize_line_units(para: &str, mode: KoreanWrapMode) -> Vec<&str> {
    if para.is_empty() {
        return vec![""];
    }
    let mut units = Vec::new();
    let chars: Vec<(usize, char)> = para.char_indices().collect();
    let mut i = 0usize;

    while i < chars.len() {
        let start = chars[i].0;
        let ch = chars[i].1;
        if ch == ' ' || ch == '\u{2028}' {
            i += 1;
            let end = chars.get(i).map(|x| x.0).unwrap_or(para.len());
            units.push(&para[start..end]);
            continue;
        }
        match mode {
            KoreanWrapMode::KeepAllWordBoundary => {
                i += 1;
                while i < chars.len() && chars[i].1 != ' ' && chars[i].1 != '\u{2028}' {
                    i += 1;
                }
                let end = chars.get(i).map(|x| x.0).unwrap_or(para.len());
                units.push(&para[start..end]);
            }
            KoreanWrapMode::CjkCharacterBoundary => {
                if is_cjk_or_fullwidth(ch) {
                    i += 1;
                    while i < chars.len() && is_forbidden_line_start(chars[i].1) {
                        i += 1;
                    }
                } else {
                    i += 1;
                    while i < chars.len()
                        && chars[i].1 != ' '
                        && chars[i].1 != '\u{2028}'
                        && !is_cjk_or_fullwidth(chars[i].1)
                    {
                        if chars[i].1 == '-'
                            && chars[i - 1].1.is_alphanumeric()
                            && chars
                                .get(i + 1)
                                .is_some_and(|&(_, next)| next.is_alphanumeric())
                        {
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                }
                let end = chars.get(i).map(|x| x.0).unwrap_or(para.len());
                units.push(&para[start..end]);
            }
        }
    }
    units
}

pub(crate) fn shape_paragraph_memoized(
    display_text: &str,
    para_u16_base: u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> (CachedShapedParagraph, u64) {
    shape_paragraph_memoized_ext(
        display_text,
        para_u16_base,
        avail_width,
        style,
        None,
        cfg,
        cache,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_paragraph_memoized_ext(
    display_text: &str,
    para_u16_base: u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> (CachedShapedParagraph, u64) {
    shape_paragraph_memoized_full(
        display_text,
        para_u16_base,
        avail_width,
        avail_width,
        style,
        ext_style,
        0,
        cfg,
        cache,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_paragraph_memoized_full(
    display_text: &str,
    para_u16_base: u32,
    first_line_avail_w: i32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    explicit_tracking_q26: i32,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> (CachedShapedParagraph, u64) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in display_text.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &style.id.0.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in style.font_family.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &style.font_size_pt.to_bits().to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= (style.bold_heading as u64) | ((style.italic as u64) << 1);
    h = h.wrapping_mul(0x0100_0000_01b3);
    if let Some(ls) = style.line_spacing_multiple {
        h ^= ls.to_bits() as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    if let Some(mode) = ext_style.and_then(|e| e.line_spacing) {
        let (tag, bits) = match mode {
            LineSpacingMode::Multiple(v) => (1u64, v.to_bits() as u64),
            LineSpacingMode::ExactPt(v) => (2u64, v.to_bits() as u64),
            LineSpacingMode::AtLeastPt(v) => (3u64, v.to_bits() as u64),
            LineSpacingMode::MaximumPt(v) => (5u64, v.to_bits() as u64),
            LineSpacingMode::BetweenPt(v) => (4u64, v.to_bits() as u64),
            _ => (0u64, 0u64),
        };
        h ^= (tag << 32) | bits;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &first_line_avail_w.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &avail_width.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &explicit_tracking_q26.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= cfg.wrap_mode as u64;
    h = h.wrapping_mul(0x0100_0000_01b3);
    h ^= cfg.opentype_features.mask_u64;
    h = h.wrapping_mul(0x0100_0000_01b3);
    h ^= (cfg.use_knuth_plass as u64)
        | ((cfg.writing_mode as u64) << 2)
        | ((cfg.glyph_render_mode as u64) << 5);
    if let Some(sf) = cfg.active_shaping_face(style.bold_heading) {
        h ^= sf.fingerprint;
    }
    let fp = h.wrapping_mul(0x0100_0000_01b3);

    if let Some(hit) = cache.entries.get(&fp) {
        cache.hits += 1;
        let mut adjusted = hit.clone();
        if let Some(first) = adjusted.lines.first() {
            let delta = (para_u16_base as i64) - (first.1 as i64);
            if delta != 0 {
                for l in &mut adjusted.lines {
                    l.1 = ((l.1 as i64) + delta) as u32;
                    l.2 = ((l.2 as i64) + delta) as u32;
                }
                for sl in adjusted.shaped_lines.iter_mut().flatten() {
                    sl.shift_clusters_signed(delta);
                }
            }
        }
        return (adjusted, fp);
    }
    cache.misses += 1;

    let shaped = shape_paragraph_unmemoized_full(
        display_text,
        para_u16_base,
        first_line_avail_w,
        avail_width,
        style,
        ext_style,
        explicit_tracking_q26,
        cfg,
        &mut cache.word_cache,
    );
    cache.entries.insert(fp, shaped.clone());
    (shaped, fp)
}

#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_paragraph_with_runs(
    display_text: &str,
    para_u16_base: u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    char_runs: &[StyleRun],
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> (CachedShapedParagraph, u64) {
    shape_paragraph_with_runs_ext(
        display_text,
        para_u16_base,
        avail_width,
        avail_width,
        style,
        ext_style,
        char_runs,
        char_styles,
        &BTreeMap::new(),
        cfg,
        cache,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_paragraph_with_runs_ext(
    display_text: &str,
    para_u16_base: u32,
    first_line_avail_w: i32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    char_runs: &[StyleRun],
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    ext_char_styles: &BTreeMap<ObjectId, ExtendedCharacterStyle>,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> (CachedShapedParagraph, u64) {
    let para_u16_end = para_u16_base + (display_text.encode_utf16().count() as u32);
    let para_tracking_em = ext_char_styles
        .get(&style.id)
        .and_then(|e| e.tracking)
        .filter(|t| t.is_finite() && t.abs() > 0.005)
        .map(|t| t.clamp(-2.0, 2.0))
        .unwrap_or(0.0);
    let run_has_metric_override = |r: &StyleRun| -> bool {
        let cs_override = r
            .style_id
            .and_then(|id| char_styles.get(&id))
            .is_some_and(|cs| {
                cs.monospace
                    || cs
                        .font_family
                        .as_deref()
                        .is_some_and(|f| !f.is_empty() && f != style.font_family)
                    || cs
                        .font_size_pt
                        .is_some_and(|sz| (sz - style.font_size_pt).abs() > 0.25)
                    || cs.bold != style.bold_heading
                    || cs.bold_explicit.is_some_and(|b| b != style.bold_heading)
                    || cs.background_color.is_some()
            });
        let trk_override = r
            .style_id
            .and_then(|id| ext_char_styles.get(&id))
            .and_then(|ec| ec.tracking)
            .is_some_and(|t| t.is_finite() && (t - para_tracking_em).abs() > 0.005);
        cs_override || trk_override
    };
    let active_at_start = char_runs
        .iter()
        .rev()
        .find(|r| r.utf16_index <= para_u16_base)
        .is_some_and(run_has_metric_override);
    let has_metric_override = !display_text.is_empty()
        && !char_runs.is_empty()
        && (active_at_start
            || char_runs.iter().any(|r| {
                r.utf16_index > para_u16_base
                    && r.utf16_index < para_u16_end
                    && run_has_metric_override(r)
            }));
    let has_tab = display_text.contains('\t');
    let font_fp = FpPt::from_f32(style.font_size_pt);
    let para_tracking_q26 = ((font_fp.0 as f32) * para_tracking_em).round() as i32;
    if (!has_metric_override && !has_tab)
        || cfg.glyph_render_mode == GlyphRenderMode::VectorOutlinePaths
    {
        return shape_paragraph_memoized_full(
            display_text,
            para_u16_base,
            first_line_avail_w,
            avail_width,
            style,
            ext_style,
            para_tracking_q26,
            cfg,
            cache,
        );
    }

    let (mut line_h, mut baseline_off) =
        compute_line_metrics_for_style_ext(font_fp, style, ext_style, cfg);
    let between_pt_extra = match ext_style.and_then(|e| e.line_spacing) {
        Some(LineSpacingMode::BetweenPt(pt)) if pt > 0.0 => FpPt::from_f32(pt).0,
        _ => 0,
    };
    let is_exact_spacing = matches!(
        ext_style.and_then(|e| e.line_spacing),
        Some(LineSpacingMode::ExactPt(_))
    );
    let max_spacing_q26 = match ext_style.and_then(|e| e.line_spacing) {
        Some(LineSpacingMode::MaximumPt(pt)) if pt > 1.0 => Some(FpPt::from_f32(pt).0),
        _ => None,
    };
    if display_text.chars().any(|c| (c as u32) >= 0x1F300) {
        let emoji_h = ((font_fp.0 as f32) * 1.78).round() as i32;
        if emoji_h > line_h {
            baseline_off += ((emoji_h - line_h) * 53) / 100;
            line_h = emoji_h;
        }
    }
    let para_mono = style.font_family.contains("Menlo")
        || style.font_family.contains("Mono")
        || style.font_family.contains("Courier");
    let para_dir = if ext_style.is_some_and(|e| e.writing_direction_rtl) {
        pgx2_shaping::ParagraphDirection::RightToLeft
    } else {
        pgx2_shaping::ParagraphDirection::LeftToRight
    };

    let chars: Vec<char> = display_text.chars().collect();
    let mut char_u16_starts = Vec::with_capacity(chars.len() + 1);
    let mut char_byte_starts = Vec::with_capacity(chars.len() + 1);
    let mut per_char_adv = vec![0i32; chars.len()];
    let mut per_char_sz_pt = vec![style.font_size_pt; chars.len()];
    let mut per_char_is_sub_sup = vec![false; chars.len()];
    let mut cur_u16 = para_u16_base;
    let mut saw_visible_char = false;
    let mut all_visible_have_explicit_sz = true;
    let mut max_explicit_sz_pt = 0.0f32;

    struct RunStyleKey {
        fam: String,
        bold: bool,
        italic: bool,
        mono: bool,
        size_pt: f32,
        sub_sup: bool,
        tracking_em: f32,
    }

    let mut run_spans: Vec<(usize, usize, RunStyleKey)> = Vec::new();
    for (ci, (b_off, ch)) in display_text.char_indices().enumerate() {
        char_byte_starts.push(b_off);
        char_u16_starts.push(cur_u16);
        let run_style_id = char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= cur_u16)
            .and_then(|r| r.style_id);
        let cs = run_style_id.and_then(|id| char_styles.get(&id));
        let ecs = run_style_id.and_then(|id| ext_char_styles.get(&id));
        let seg_bold = match cs.and_then(|c| c.bold_explicit) {
            Some(b) => b,
            None => style.bold_heading || cs.is_some_and(|c| c.bold),
        };
        let seg_italic = match cs.and_then(|c| c.italic_explicit) {
            Some(it) => it,
            None => style.italic || cs.is_some_and(|c| c.italic),
        };
        let seg_mono = cs.map_or(para_mono, |c| c.monospace || para_mono);
        let seg_fam = cs
            .and_then(|c| c.font_family.as_deref())
            .filter(|f| !f.is_empty())
            .unwrap_or(&style.font_family);
        let explicit_sz = cs.and_then(|c| c.font_size_pt).filter(|&sz| sz > 1.0);
        let is_sub_sup = cs.is_some_and(|c| c.superscript || c.subscript);
        per_char_is_sub_sup[ci] = is_sub_sup;
        if !ch.is_whitespace() && ch != '\u{000E}' && ch != '\u{FFFC}' && !is_sub_sup {
            saw_visible_char = true;
            if let Some(esz) = explicit_sz {
                if esz > max_explicit_sz_pt {
                    max_explicit_sz_pt = esz;
                }
            } else {
                all_visible_have_explicit_sz = false;
            }
        }
        let seg_size_pt = explicit_sz.unwrap_or(style.font_size_pt);
        per_char_sz_pt[ci] = seg_size_pt;
        let seg_tracking_em = ecs
            .and_then(|e| e.tracking)
            .filter(|t| t.is_finite() && t.abs() > 0.005)
            .map(|t| t.clamp(-2.0, 2.0))
            .unwrap_or(para_tracking_em);

        let same_as_last = run_spans.last().is_some_and(|(_, _, k)| {
            k.fam == seg_fam
                && k.bold == seg_bold
                && k.italic == seg_italic
                && k.mono == seg_mono
                && (k.size_pt - seg_size_pt).abs() < 0.05
                && k.sub_sup == is_sub_sup
                && (k.tracking_em - seg_tracking_em).abs() < 0.002
        });
        if same_as_last && ch != '\t' && chars[ci.saturating_sub(1)] != '\t' {
            if let Some(last) = run_spans.last_mut() {
                last.1 = ci + 1;
            }
        } else {
            run_spans.push((
                ci,
                ci + 1,
                RunStyleKey {
                    fam: seg_fam.to_string(),
                    bold: seg_bold,
                    italic: seg_italic,
                    mono: seg_mono,
                    size_pt: seg_size_pt,
                    sub_sup: is_sub_sup,
                    tracking_em: seg_tracking_em,
                },
            ));
        }
        cur_u16 += ch.len_utf16() as u32;
    }
    char_byte_starts.push(display_text.len());
    char_u16_starts.push(cur_u16);

    let default_tab_q26 = ext_style
        .map(|e| FpPt::from_f32(e.default_tab_stops_pt.max(6.0)).0)
        .unwrap_or_else(|| FpPt::from_f32(36.0).0);

    for (r_start, r_end, rkey) in &run_spans {
        let seg_fp = if rkey.sub_sup {
            FpPt::from_f32(rkey.size_pt * 0.65)
        } else {
            FpPt::from_f32(rkey.size_pt)
        };
        let q_size = Q26Pt(seg_fp.0);
        if *r_end == *r_start + 1 && chars[*r_start] == '\t' {
            per_char_adv[*r_start] = 0;
            continue;
        }
        let b0 = char_byte_starts[*r_start];
        let b1 = char_byte_starts[*r_end];
        let run_text = &display_text[b0..b1];
        let run_u0 = char_u16_starts[*r_start];
        let track_q26 = ((seg_fp.0 as f32) * rkey.tracking_em).round() as i32;
        if let Some((face_id, face)) =
            cfg.resolve_face_for_style(&rkey.fam, rkey.bold, rkey.italic, rkey.mono)
        {
            let sub_opt = substitute_font_metrics(&rkey.fam, face, rkey.size_pt, rkey.mono);
            let mut shaped = if let Some(reg) = cfg.font_registry.as_ref() {
                pgx2_shaping::TextShaper::shape_line_with_registry(
                    run_text,
                    run_u0,
                    reg,
                    face_id,
                    q_size,
                    &cfg.opentype_features,
                    para_dir,
                    &mut cache.word_cache,
                )
                .unwrap_or_else(|| {
                    pgx2_shaping::TextShaper::shape_line_single_face(
                        run_text,
                        run_u0,
                        face,
                        q_size,
                        &cfg.opentype_features,
                        para_dir,
                        &mut cache.word_cache,
                    )
                })
            } else {
                pgx2_shaping::TextShaper::shape_line_single_face(
                    run_text,
                    run_u0,
                    face,
                    q_size,
                    &cfg.opentype_features,
                    para_dir,
                    &mut cache.word_cache,
                )
            };
            if let Some(sub) = sub_opt {
                apply_substitute_advances_and_kerning(
                    run_text,
                    run_u0,
                    &mut shaped,
                    face,
                    cfg.font_registry.as_ref(),
                    face_id,
                    sub,
                    q_size,
                );
            }
            apply_tracking_to_shaped_line(&mut shaped, face, q_size, track_q26, sub_opt.is_none());
            let slice_u16 = &char_u16_starts[*r_start..*r_end];
            for g in &shaped.glyphs {
                if let Ok(rel_idx) = slice_u16.binary_search(&g.cluster_utf16) {
                    let abs_idx = *r_start + rel_idx;
                    let mut rem_u16 = g.cluster_utf16_len as usize;
                    let mut span_chars = 0usize;
                    for &ch in &chars[abs_idx..*r_end] {
                        if rem_u16 == 0 {
                            break;
                        }
                        span_chars += 1;
                        rem_u16 = rem_u16.saturating_sub(ch.len_utf16());
                    }
                    let span_chars = span_chars.max(1);
                    let share = g.x_advance.0 / (span_chars as i32);
                    let rem = g.x_advance.0 % (span_chars as i32);
                    for k in 0..span_chars {
                        if abs_idx + k < *r_end {
                            per_char_adv[abs_idx + k] += share + if k == 0 { rem } else { 0 };
                        }
                    }
                }
            }
            for ci in *r_start..*r_end {
                let ch = chars[ci];
                if per_char_adv[ci] == 0
                    && !matches!(
                        ch,
                        '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2028}'
                    )
                {
                    let lookup_ch = if ch == '\u{00A0}' { ' ' } else { ch };
                    per_char_adv[ci] = measure_char_q26(lookup_ch, seg_fp, rkey.bold, cfg)
                        .saturating_add(track_q26)
                        .max(0);
                }
            }
        } else {
            for ci in *r_start..*r_end {
                let ch = chars[ci];
                let lookup_ch = if ch == '\u{00A0}' { ' ' } else { ch };
                let adv = if ch == '\u{00AD}' {
                    0
                } else {
                    measure_char_q26(lookup_ch, seg_fp, rkey.bold, cfg)
                        .saturating_add(track_q26)
                        .max(0)
                };
                per_char_adv[ci] = adv;
            }
        }
    }

    if display_text.contains('\t') {
        let mut pen_q26 = 0i32;
        let min_tab_adv = (font_fp.0 * 30) / 100;
        for ci in 0..chars.len() {
            if chars[ci] == '\u{2028}' {
                pen_q26 = 0;
                continue;
            }
            if chars[ci] != '\t' {
                pen_q26 = pen_q26.saturating_add(per_char_adv[ci]);
                continue;
            }
            let matched_stop = ext_style.and_then(|e| {
                e.tabs
                    .iter()
                    .filter(|t| t.position_pt.is_finite() && t.position_pt > 0.0)
                    .filter(|t| FpPt::from_f32(t.position_pt).0 > pen_q26 + 64)
                    .min_by(|a, b| {
                        a.position_pt
                            .partial_cmp(&b.position_pt)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
            });
            let (stop_pos, stop_align) = if let Some(ts) = matched_stop {
                (FpPt::from_f32(ts.position_pt).0, ts.alignment)
            } else {
                let next_mult = ((pen_q26 / default_tab_q26) + 1).saturating_mul(default_tab_q26);
                (next_mult, pgx2_model::TabStopAlignment::Left)
            };
            let mut seg_end = ci + 1;
            while seg_end < chars.len() && chars[seg_end] != '\t' && chars[seg_end] != '\u{2028}' {
                seg_end += 1;
            }
            let seg_w: i32 = per_char_adv[(ci + 1)..seg_end].iter().copied().sum();
            let tab_adv = match stop_align {
                pgx2_model::TabStopAlignment::Right => {
                    (stop_pos - pen_q26 - seg_w).max(min_tab_adv)
                }
                pgx2_model::TabStopAlignment::Center => {
                    (stop_pos - pen_q26 - (seg_w / 2)).max(min_tab_adv)
                }
                pgx2_model::TabStopAlignment::Decimal => {
                    let dec_idx = ((ci + 1)..seg_end)
                        .find(|&k| chars[k] == '.')
                        .unwrap_or(seg_end);
                    let pre_w: i32 = per_char_adv[(ci + 1)..dec_idx].iter().copied().sum();
                    (stop_pos - pen_q26 - pre_w).max(min_tab_adv)
                }
                _ => (stop_pos - pen_q26).max(min_tab_adv),
            };
            per_char_adv[ci] = tab_adv;
            pen_q26 = pen_q26.saturating_add(tab_adv);
        }
    }

    if saw_visible_char
        && all_visible_have_explicit_sz
        && max_explicit_sz_pt > 1.0
        && (max_explicit_sz_pt - style.font_size_pt).abs() > 0.05
    {
        let mut eff_style = style.clone();
        eff_style.font_size_pt = max_explicit_sz_pt;
        let eff_fp = FpPt::from_f32(max_explicit_sz_pt);
        let (nlh, nbo) = compute_line_metrics_for_style_ext(eff_fp, &eff_style, ext_style, cfg);
        line_h = nlh;
        baseline_off = nbo;
        if display_text.chars().any(|c| (c as u32) >= 0x1F300) {
            let emoji_h = ((eff_fp.0 as f32) * 1.78).round() as i32;
            if emoji_h > line_h {
                baseline_off += ((emoji_h - line_h) * 53) / 100;
                line_h = emoji_h;
            }
        }
    }

    let policy = match cfg.wrap_mode {
        KoreanWrapMode::KeepAllWordBoundary => pgx2_shaping::CjkLineWrapPolicy::KoreanKeepAllWord,
        KoreanWrapMode::CjkCharacterBoundary => pgx2_shaping::CjkLineWrapPolicy::CjkStrictKinsoku,
    };
    let opportunities = pgx2_shaping::analyze_line_break_opportunities(display_text, policy);
    let has_soft_break = display_text.contains('\u{2028}');
    let has_soft_hyphen = display_text.contains('\u{00AD}');
    let hyphen_w = if has_soft_hyphen {
        measure_char_q26('-', font_fp, style.bold_heading, cfg).max(1)
    } else {
        0
    };
    let total_w: i32 = per_char_adv.iter().copied().sum();
    let uniform_width = first_line_avail_w == avail_width;
    let ranges: Vec<(usize, usize, bool)> = if total_w <= first_line_avail_w && !has_soft_break {
        vec![(0usize, chars.len(), false)]
    } else if cfg.use_knuth_plass && uniform_width && !has_soft_break {
        let is_sp: Vec<bool> = chars.iter().map(|&c| c == ' ').collect();
        if has_soft_hyphen {
            pgx2_shaping::solve_knuth_plass_breaks_with_soft_hyphens(
                &chars,
                &per_char_adv,
                &is_sp,
                &opportunities,
                avail_width,
                hyphen_w,
            )
            .into_iter()
            .map(|seg| (seg.start_idx, seg.end_idx, seg.emits_hyphen))
            .collect()
        } else {
            pgx2_shaping::solve_knuth_plass_breaks(
                &per_char_adv,
                &is_sp,
                &opportunities,
                avail_width,
            )
            .into_iter()
            .map(|seg| (seg.start_idx, seg.end_idx, false))
            .collect()
        }
    } else {
        greedy_break_from_opportunities_ext(
            &chars,
            &per_char_adv,
            &opportunities,
            first_line_avail_w,
            avail_width,
            hyphen_w,
        )
    };

    let mut lines = Vec::with_capacity(ranges.len().max(1));
    let mut per_line_metrics = Vec::with_capacity(ranges.len().max(1));
    for (c_start, c_end, broke_at_shy) in ranges {
        let mut trim_end = c_end;
        while trim_end > c_start
            && (chars[trim_end - 1] == ' ' || chars[trim_end - 1] == '\u{2028}')
        {
            trim_end -= 1;
        }
        let line_str = if has_soft_hyphen {
            pgx2_shaping::materialize_line_with_soft_hyphens(
                &chars,
                pgx2_shaping::SoftHyphenBreakSegment {
                    start_idx: c_start,
                    end_idx: trim_end,
                    width_q26: 0,
                    emits_hyphen: broke_at_shy,
                },
            )
        } else {
            let b0 = char_byte_starts[c_start];
            let b1 = char_byte_starts[trim_end];
            display_text[b0..b1].to_string()
        };
        let u0 = char_u16_starts[c_start];
        let u1 = char_u16_starts[c_end];
        let mut w: i32 = per_char_adv[c_start..trim_end].iter().copied().sum();
        if broke_at_shy {
            w = w.saturating_add(hyphen_w);
        }
        let (mut l_lh, mut l_bo) = (line_h, baseline_off);
        if !is_exact_spacing {
            let mut max_line_sz_pt = style.font_size_pt;
            for ci in c_start..trim_end {
                if !chars[ci].is_whitespace()
                    && !per_char_is_sub_sup[ci]
                    && per_char_sz_pt[ci] > max_line_sz_pt
                {
                    max_line_sz_pt = per_char_sz_pt[ci];
                }
            }
            if max_line_sz_pt > style.font_size_pt + 0.5 && !all_visible_have_explicit_sz {
                let mut big_style = style.clone();
                big_style.font_size_pt = max_line_sz_pt;
                let big_fp = FpPt::from_f32(max_line_sz_pt);
                let (blh, bbo) =
                    compute_line_metrics_for_style_ext(big_fp, &big_style, ext_style, cfg);
                let max_asc = l_bo.max(bbo);
                let max_desc = (l_lh - l_bo).max(blh - bbo).max(0);
                l_bo = max_asc;
                l_lh = (max_asc + max_desc).max(blh);
                if let Some(max_q) = max_spacing_q26 {
                    l_lh = l_lh.min(max_q).max(font_fp.0);
                    l_bo = l_bo.min(l_lh - (l_lh >> 3)).max((l_lh * 65) / 100);
                }
            }
        }
        lines.push((line_str, u0, u1, w));
        per_line_metrics.push((l_lh, l_bo));
    }
    if lines.is_empty() {
        lines.push((String::new(), para_u16_base, para_u16_base, 0));
        per_line_metrics.push((line_h, baseline_off));
    }
    let shaped_lines = vec![None; lines.len()];
    let mut fp = 0xcbf2_9ce4_8422_2325u64;
    for &b in display_text.as_bytes() {
        fp ^= b as u64;
        fp = fp.wrapping_mul(0x0100_0000_01b3);
    }
    fp ^= (first_line_avail_w as u64) ^ ((avail_width as u64) << 1) ^ (style.id.0 << 2);
    (
        CachedShapedParagraph {
            lines,
            shaped_lines,
            line_h,
            baseline_off,
            per_line_metrics,
            between_pt_extra,
        },
        fp,
    )
}

pub(crate) fn shape_paragraph_unmemoized(
    display_text: &str,
    para_u16_base: u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> CachedShapedParagraph {
    shape_paragraph_unmemoized_full(
        display_text,
        para_u16_base,
        avail_width,
        avail_width,
        style,
        None,
        0,
        cfg,
        word_cache,
    )
}

pub(crate) fn shape_paragraph_unmemoized_ext(
    display_text: &str,
    para_u16_base: u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> CachedShapedParagraph {
    shape_paragraph_unmemoized_full(
        display_text,
        para_u16_base,
        avail_width,
        avail_width,
        style,
        ext_style,
        0,
        cfg,
        word_cache,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_paragraph_unmemoized_full(
    display_text: &str,
    para_u16_base: u32,
    first_line_avail_w: i32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    ext_style: Option<&ExtendedParagraphStyle>,
    explicit_tracking_q26: i32,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> CachedShapedParagraph {
    let font_fp = FpPt::from_f32(style.font_size_pt);
    let (mut line_h, mut baseline_off) =
        compute_line_metrics_for_style_ext(font_fp, style, ext_style, cfg);
    let between_pt_extra = match ext_style.and_then(|e| e.line_spacing) {
        Some(LineSpacingMode::BetweenPt(pt)) if pt > 0.0 => FpPt::from_f32(pt).0,
        _ => 0,
    };
    if display_text.chars().any(|c| (c as u32) >= 0x1F300) {
        let emoji_h = ((font_fp.0 as f32) * 1.78).round() as i32;
        if emoji_h > line_h {
            baseline_off += ((emoji_h - line_h) * 53) / 100;
            line_h = emoji_h;
        }
    }
    let is_mono = style.font_family.contains("Menlo")
        || style.font_family.contains("Mono")
        || style.font_family.contains("Courier");

    if let Some((face_id, face)) = cfg.resolve_face_for_style(
        &style.font_family,
        style.bold_heading,
        style.italic,
        is_mono,
    ) {
        let sub = substitute_font_metrics(&style.font_family, face, style.font_size_pt, is_mono);
        let q_size = Q26Pt(font_fp.0);
        let para_dir = if ext_style.is_some_and(|e| e.writing_direction_rtl) {
            pgx2_shaping::ParagraphDirection::RightToLeft
        } else {
            pgx2_shaping::ParagraphDirection::LeftToRight
        };
        if let Some(sub) = sub {
            let (lines, shaped_lines) = shape_and_wrap_substitute_paragraph(
                display_text,
                para_u16_base,
                first_line_avail_w,
                avail_width,
                q_size,
                cfg.wrap_mode,
                cfg.use_knuth_plass,
                face,
                cfg.font_registry.as_ref(),
                face_id,
                &cfg.opentype_features,
                word_cache,
                sub,
                para_dir,
                explicit_tracking_q26,
            );
            return CachedShapedParagraph {
                lines,
                shaped_lines,
                line_h,
                baseline_off,
                per_line_metrics: Vec::new(),
                between_pt_extra,
            };
        }
        let ot_lines = shape_and_wrap_paragraph_opentype_calibrated_ext(
            display_text,
            para_u16_base,
            first_line_avail_w,
            avail_width,
            font_fp,
            style.bold_heading,
            cfg.wrap_mode,
            cfg.use_knuth_plass,
            face,
            cfg.font_registry.as_ref(),
            face_id,
            &cfg.opentype_features,
            word_cache,
            None,
            para_dir,
            explicit_tracking_q26,
        );
        let mut lines = Vec::with_capacity(ot_lines.len());
        let mut shaped_lines = Vec::with_capacity(ot_lines.len());
        for (txt, u0, u1, w, sh) in ot_lines {
            lines.push((txt, u0, u1, w));
            shaped_lines.push(sh);
        }
        return CachedShapedParagraph {
            lines,
            shaped_lines,
            line_h,
            baseline_off,
            per_line_metrics: Vec::new(),
            between_pt_extra,
        };
    }

    let tokens = tokenize_line_units(display_text, cfg.wrap_mode);
    let mut lines = Vec::new();
    let mut cur_str = String::new();
    let mut cur_u16_start = para_u16_base;
    let mut cur_u16_len = 0u32;
    let mut cur_width = 0i32;

    for tok in tokens {
        if tok == "\u{2028}" {
            let trimmed = cur_str.trim_end_matches(' ').to_string();
            let trimmed_w: i32 = trimmed
                .chars()
                .map(|c| measure_char_q26(c, font_fp, style.bold_heading, cfg))
                .sum();
            let tok_u16 = tok.encode_utf16().count() as u32;
            lines.push((
                trimmed,
                cur_u16_start,
                cur_u16_start + cur_u16_len + tok_u16,
                trimmed_w,
            ));
            cur_u16_start += cur_u16_len + tok_u16;
            cur_str.clear();
            cur_u16_len = 0;
            cur_width = 0;
            continue;
        }
        let tok_w: i32 = tok
            .chars()
            .map(|c| measure_char_q26(c, font_fp, style.bold_heading, cfg))
            .sum();
        let tok_u16 = tok.encode_utf16().count() as u32;

        if !cur_str.is_empty() && cur_width + tok_w > avail_width && tok != " " {
            let trimmed = cur_str.trim_end_matches(' ').to_string();
            let trimmed_w: i32 = trimmed
                .chars()
                .map(|c| measure_char_q26(c, font_fp, style.bold_heading, cfg))
                .sum();
            lines.push((
                trimmed,
                cur_u16_start,
                cur_u16_start + cur_u16_len,
                trimmed_w,
            ));
            cur_u16_start += cur_u16_len;
            cur_str.clear();
            cur_u16_len = 0;
            cur_width = 0;
        }

        if cur_str.is_empty() && tok == " " {
            cur_u16_start += tok_u16;
            continue;
        }

        if tok_w > avail_width && cur_str.is_empty() {
            for ch in tok.chars() {
                let cw = measure_char_q26(ch, font_fp, style.bold_heading, cfg);
                let cu = ch.len_utf16() as u32;
                if !cur_str.is_empty()
                    && cur_width + cw > avail_width
                    && !is_forbidden_line_start(ch)
                {
                    lines.push((
                        cur_str.clone(),
                        cur_u16_start,
                        cur_u16_start + cur_u16_len,
                        cur_width,
                    ));
                    cur_u16_start += cur_u16_len;
                    cur_str.clear();
                    cur_u16_len = 0;
                    cur_width = 0;
                }
                cur_str.push(ch);
                cur_u16_len += cu;
                cur_width += cw;
            }
        } else {
            cur_str.push_str(tok);
            cur_u16_len += tok_u16;
            cur_width += tok_w;
        }
    }

    if !cur_str.is_empty() || lines.is_empty() {
        lines.push((
            cur_str,
            cur_u16_start,
            cur_u16_start + cur_u16_len,
            cur_width,
        ));
    }

    let shaped_lines = vec![None; lines.len()];
    CachedShapedParagraph {
        lines,
        shaped_lines,
        line_h,
        baseline_off,
        per_line_metrics: Vec::new(),
        between_pt_extra,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_substitute_advances_and_kerning(
    text: &str,
    base_u16: u32,
    shaped: &mut pgx2_shaping::ShapedLine,
    face: &pgx2_font::FontFace,
    registry_opt: Option<&pgx2_font::FontRegistry>,
    primary_face_id: usize,
    sub: pgx2_font::SubstituteFontMetrics,
    q_size: Q26Pt,
) {
    let mut u16_to_char: Vec<(u32, char)> = Vec::with_capacity(text.len());
    let mut cur = base_u16;
    for ch in text.chars() {
        u16_to_char.push((cur, ch));
        cur += ch.len_utf16() as u32;
    }
    let glyph_chars: Vec<Option<char>> = shaped
        .glyphs
        .iter()
        .map(|g| {
            u16_to_char
                .binary_search_by_key(&g.cluster_utf16, |&(u, _)| u)
                .ok()
                .map(|idx| u16_to_char[idx].1)
        })
        .collect();
    let glyph_len = shaped.glyphs.len();
    let mut total = 0i32;
    for i in 0..glyph_len {
        let g = &mut shaped.glyphs[i];
        let old_adv = g.x_advance;
        if g.face_id != primary_face_id {
            let is_noto_kr_fb = registry_opt
                .and_then(|reg| reg.face(g.face_id))
                .is_some_and(|fb| {
                    fb.names.effective_family().contains("Noto Sans KR")
                        || fb.names.postscript_name.contains("NotoSansKR")
                });
            let is_dejavu_fb = registry_opt
                .and_then(|reg| reg.face(g.face_id))
                .is_some_and(|fb| {
                    fb.names.effective_family().contains("DejaVu")
                        || fb.names.postscript_name.contains("DejaVu")
                });
            let new_adv = if is_noto_kr_fb {
                if let Some(ch) = glyph_chars[i] {
                    let code = ch as u32;
                    let target = if sub.is_cjk_latin_substitute() {
                        if code == 0x30FB {
                            Some(((q_size.0 as i64) * 303 + 500) / 1000)
                        } else if (0x3040..=0x30FF).contains(&code)
                            || (0x4E00..=0x9FFF).contains(&code)
                            || (0x3400..=0x4DBF).contains(&code)
                        {
                            Some(((q_size.0 as i64) * 865 + 500) / 1000)
                        } else {
                            None
                        }
                    } else if sub.ascii_upem == 2048
                        && ((0xAC00..=0xD7AF).contains(&code)
                            || (0x3000..=0x303F).contains(&code)
                            || (0xFF00..=0xFF60).contains(&code))
                    {
                        Some(q_size.0 as i64)
                    } else {
                        None
                    };
                    if let Some(t) = target {
                        let t_q26 = Q26Pt(t.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
                        g.x_offset = Q26Pt(
                            g.x_offset
                                .0
                                .saturating_add(t_q26.0.saturating_sub(old_adv.0) / 2),
                        );
                        t_q26
                    } else {
                        old_adv
                    }
                } else {
                    old_adv
                }
            } else if is_dejavu_fb && !g.is_mark && old_adv.0 > 0 {
                let scale_pct = glyph_chars[i].and_then(|ch| {
                    let c = ch as u32;
                    if (0x0600..=0x06FF).contains(&c)
                        || (0x0750..=0x077F).contains(&c)
                        || (0x08A0..=0x08FF).contains(&c)
                        || (0xFB50..=0xFDFF).contains(&c)
                        || (0xFE70..=0xFEFF).contains(&c)
                    {
                        Some(66i64)
                    } else if (0x0590..=0x05FF).contains(&c) {
                        Some(76i64)
                    } else {
                        None
                    }
                });
                if let Some(pct) = scale_pct {
                    let t_q26 = Q26Pt(
                        ((old_adv.0 as i64 * pct + 50) / 100).clamp(1, i32::MAX as i64) as i32,
                    );
                    g.x_offset = Q26Pt(
                        g.x_offset
                            .0
                            .saturating_add(t_q26.0.saturating_sub(old_adv.0) / 2),
                    );
                    t_q26
                } else {
                    old_adv
                }
            } else {
                old_adv
            };
            g.x_advance = new_adv;
            total = total.saturating_add(new_adv.0);
            continue;
        }
        if g.glyph_id != 0 {
            let base_adv = face.glyph_advance_q26(g.glyph_id, q_size);
            let scaled_base = match glyph_chars[i] {
                Some(ch) if g.cluster_utf16_len <= 1 => {
                    sub.scale_char_advance_q26(ch, base_adv, q_size)
                }
                _ => sub.scale_advance_q26(base_adv, q_size),
            };
            let delta = sub.outline_x_offset_q26(base_adv, scaled_base);
            g.x_offset = Q26Pt(g.x_offset.0.saturating_add(delta));
            let kern = if i + 1 < glyph_len {
                match (glyph_chars[i], glyph_chars[i + 1]) {
                    (Some(l), Some(r)) => sub.pair_kerning_q26(l, r, q_size),
                    _ => 0,
                }
            } else {
                0
            };
            g.x_advance = Q26Pt(scaled_base.0.saturating_add(kern).max(0));
        } else if let Some(ch) = glyph_chars[i] {
            let code = ch as u32;
            if code >= 0x1F300 {
                g.x_advance = Q26Pt(
                    ((q_size.0 as i64 * 134) / 100).clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                );
            } else {
                let fb = fallback_glyph_metrics(ch);
                if fb.is_fullwidth {
                    g.x_advance = fb.advance_q26(q_size);
                }
            }
        }
        total = total.saturating_add(g.x_advance.0);
    }
    shaped.total_advance = Q26Pt(total);
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn shape_and_wrap_substitute_paragraph(
    display_text: &str,
    para_u16_base: u32,
    first_line_avail_w_q26: i32,
    avail_width_q26: i32,
    q_size: Q26Pt,
    wrap_mode: KoreanWrapMode,
    use_knuth_plass: bool,
    face: &pgx2_font::FontFace,
    registry_opt: Option<&pgx2_font::FontRegistry>,
    primary_face_id: usize,
    features: &pgx2_shaping::OpenTypeFeatureSet,
    word_cache: &mut ShapingWordCache,
    sub: pgx2_font::SubstituteFontMetrics,
    para_dir: pgx2_shaping::ParagraphDirection,
    explicit_tracking_q26: i32,
) -> (
    Vec<(String, u32, u32, i32)>,
    Vec<Option<pgx2_shaping::ShapedLine>>,
) {
    if display_text.is_empty() {
        return (
            vec![(String::new(), para_u16_base, para_u16_base, 0)],
            vec![None],
        );
    }
    let policy = match wrap_mode {
        KoreanWrapMode::KeepAllWordBoundary => pgx2_shaping::CjkLineWrapPolicy::KoreanKeepAllWord,
        KoreanWrapMode::CjkCharacterBoundary => pgx2_shaping::CjkLineWrapPolicy::CjkStrictKinsoku,
    };
    let chars: Vec<char> = display_text.chars().collect();
    let opportunities = pgx2_shaping::analyze_line_break_opportunities(display_text, policy);
    let has_soft_hyphen = display_text.contains('\u{00AD}');
    let mut char_u16_starts = Vec::with_capacity(chars.len() + 1);
    let mut char_byte_starts = Vec::with_capacity(chars.len() + 1);
    let mut cur_u16 = para_u16_base;
    for (b_off, ch) in display_text.char_indices() {
        char_byte_starts.push(b_off);
        char_u16_starts.push(cur_u16);
        cur_u16 += ch.len_utf16() as u32;
    }
    char_byte_starts.push(display_text.len());
    char_u16_starts.push(cur_u16);

    let mut eff_features = features.clone();
    eff_features.mask_u64 &= !((1u64 << pgx2_shaping::OpenTypeFeatureSet::BIT_LIGA)
        | (1u64 << pgx2_shaping::OpenTypeFeatureSet::BIT_CLIG)
        | (1u64 << pgx2_shaping::OpenTypeFeatureSet::BIT_DLIG));

    let shape_span = |span: &str, base_u16: u32, wc: &mut ShapingWordCache| {
        let mut sl = if let Some(reg) = registry_opt {
            pgx2_shaping::TextShaper::shape_line_with_registry(
                span,
                base_u16,
                reg,
                primary_face_id,
                q_size,
                &eff_features,
                para_dir,
                wc,
            )
            .unwrap_or_else(|| {
                pgx2_shaping::TextShaper::shape_line_single_face(
                    span,
                    base_u16,
                    face,
                    q_size,
                    &eff_features,
                    para_dir,
                    wc,
                )
            })
        } else {
            pgx2_shaping::TextShaper::shape_line_single_face(
                span,
                base_u16,
                face,
                q_size,
                &eff_features,
                para_dir,
                wc,
            )
        };
        apply_substitute_advances_and_kerning(
            span,
            base_u16,
            &mut sl,
            face,
            registry_opt,
            primary_face_id,
            sub,
            q_size,
        );
        apply_tracking_to_shaped_line(&mut sl, face, q_size, explicit_tracking_q26, false);
        sl
    };

    let full_shaped = shape_span(display_text, para_u16_base, word_cache);
    let has_soft_break = display_text.contains('\u{2028}');
    if full_shaped.total_advance.0 <= first_line_avail_w_q26 && !has_soft_break {
        let adv = full_shaped.total_advance.0;
        let out_txt = if has_soft_hyphen {
            pgx2_shaping::materialize_line_with_soft_hyphens(
                &chars,
                pgx2_shaping::SoftHyphenBreakSegment {
                    start_idx: 0,
                    end_idx: chars.len(),
                    width_q26: adv,
                    emits_hyphen: false,
                },
            )
        } else {
            display_text.to_string()
        };
        return (
            vec![(out_txt, para_u16_base, cur_u16, adv)],
            vec![Some(full_shaped)],
        );
    }

    let mut per_char_adv = vec![0i32; chars.len()];
    for g in &full_shaped.glyphs {
        if let Ok(c_idx) = char_u16_starts[..chars.len()].binary_search(&g.cluster_utf16) {
            let mut rem_u16 = g.cluster_utf16_len as usize;
            let mut span_chars = 0usize;
            for &ch in &chars[c_idx..] {
                if rem_u16 == 0 {
                    break;
                }
                span_chars += 1;
                rem_u16 = rem_u16.saturating_sub(ch.len_utf16());
            }
            let span_chars = span_chars.max(1);
            let share = g.x_advance.0 / (span_chars as i32);
            let rem = g.x_advance.0 % (span_chars as i32);
            for k in 0..span_chars {
                if c_idx + k < per_char_adv.len() {
                    per_char_adv[c_idx + k] += share + if k == 0 { rem } else { 0 };
                }
            }
        }
    }
    for (i, &ch) in chars.iter().enumerate() {
        if per_char_adv[i] == 0
            && !matches!(
                ch,
                '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2028}'
            )
        {
            let gid = face.glyph_id(ch);
            if gid != 0 {
                let raw = face.glyph_advance_q26(gid, q_size);
                per_char_adv[i] = sub.scale_char_advance_q26(ch, raw, q_size).0;
            } else {
                let fb = fallback_glyph_metrics(ch);
                per_char_adv[i] = if fb.is_fullwidth {
                    fb.advance_q26(q_size).0
                } else {
                    face.char_advance_q26(ch, q_size).0
                };
            }
        }
    }

    let hyphen_w_q26 = if has_soft_hyphen {
        let gid = face.glyph_id('-');
        if gid != 0 {
            let raw = face.glyph_advance_q26(gid, q_size);
            sub.scale_char_advance_q26('-', raw, q_size).0.max(1)
        } else {
            (q_size.0 / 3).max(1)
        }
    } else {
        0
    };

    let uniform_width = first_line_avail_w_q26 == avail_width_q26;
    let line_specs: Vec<(usize, usize, bool)> =
        if use_knuth_plass && uniform_width && !has_soft_break {
            let is_sp: Vec<bool> = chars.iter().map(|&c| c == ' ').collect();
            if has_soft_hyphen {
                pgx2_shaping::solve_knuth_plass_breaks_with_soft_hyphens(
                    &chars,
                    &per_char_adv,
                    &is_sp,
                    &opportunities,
                    avail_width_q26,
                    hyphen_w_q26,
                )
                .into_iter()
                .map(|seg| (seg.start_idx, seg.end_idx, seg.emits_hyphen))
                .collect()
            } else {
                pgx2_shaping::solve_knuth_plass_breaks(
                    &per_char_adv,
                    &is_sp,
                    &opportunities,
                    avail_width_q26,
                )
                .into_iter()
                .map(|seg| (seg.start_idx, seg.end_idx, false))
                .collect()
            }
        } else {
            greedy_break_from_opportunities_ext(
                &chars,
                &per_char_adv,
                &opportunities,
                first_line_avail_w_q26,
                avail_width_q26,
                hyphen_w_q26,
            )
        };

    let mut lines = Vec::with_capacity(line_specs.len().max(1));
    let mut shaped_lines = Vec::with_capacity(line_specs.len().max(1));
    for (c_start, c_end, broke_at_shy) in line_specs {
        let mut trim_end = c_end;
        while trim_end > c_start
            && (chars[trim_end - 1] == ' ' || chars[trim_end - 1] == '\u{2028}')
        {
            trim_end -= 1;
        }
        let line_owned: String;
        let line_txt: &str = if has_soft_hyphen {
            line_owned = pgx2_shaping::materialize_line_with_soft_hyphens(
                &chars,
                pgx2_shaping::SoftHyphenBreakSegment {
                    start_idx: c_start,
                    end_idx: trim_end,
                    width_q26: 0,
                    emits_hyphen: broke_at_shy,
                },
            );
            line_owned.as_str()
        } else {
            let b0 = char_byte_starts[c_start];
            let b1 = char_byte_starts[trim_end];
            &display_text[b0..b1]
        };
        let u0 = char_u16_starts[c_start];
        let u1 = char_u16_starts[c_end];
        if line_txt.is_empty() {
            lines.push((String::new(), u0, u1, 0));
            shaped_lines.push(None);
        } else {
            let sl = shape_span(line_txt, u0, word_cache);
            let adv = sl.total_advance.0;
            lines.push((line_txt.to_string(), u0, u1, adv));
            shaped_lines.push(Some(sl));
        }
    }
    if lines.is_empty() {
        lines.push((String::new(), para_u16_base, para_u16_base, 0));
        shaped_lines.push(None);
    }
    (lines, shaped_lines)
}

#[allow(clippy::too_many_arguments)]
fn measure_char_for_style_at_u16(
    ch: char,
    u16_pos: u32,
    style: &ParagraphStyleSummary,
    char_runs: &[StyleRun],
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    cfg: &LayoutConfig,
    prev_face_fp: &mut u64,
    prev_gid: &mut u16,
    prev_ch: &mut Option<char>,
) -> i32 {
    let para_mono = style.font_family.contains("Menlo")
        || style.font_family.contains("Mono")
        || style.font_family.contains("Courier");
    let cs = {
        let idx = char_runs.partition_point(|r| r.utf16_index <= u16_pos);
        idx.checked_sub(1)
            .and_then(|i| char_runs[i].style_id)
            .and_then(|id| char_styles.get(&id))
    };
    let seg_bold = match cs.and_then(|c| c.bold_explicit) {
        Some(b) => b,
        None => style.bold_heading || cs.is_some_and(|c| c.bold),
    };
    let seg_italic = match cs.and_then(|c| c.italic_explicit) {
        Some(it) => it,
        None => style.italic || cs.is_some_and(|c| c.italic),
    };
    let seg_mono = cs.map_or(para_mono, |c| c.monospace || para_mono);
    let seg_fam = cs
        .and_then(|c| c.font_family.as_deref())
        .filter(|f| !f.is_empty())
        .unwrap_or(&style.font_family);
    let seg_size_pt = cs
        .and_then(|c| c.font_size_pt)
        .filter(|&sz| sz > 1.0)
        .unwrap_or(style.font_size_pt);
    let seg_fp = if cs.is_some_and(|c| c.superscript || c.subscript) {
        FpPt::from_f32(seg_size_pt * 0.65)
    } else {
        FpPt::from_f32(seg_size_pt)
    };
    let lookup_ch = if ch == '\u{00A0}' { ' ' } else { ch };
    if let Some((_, face)) = cfg.resolve_face_for_style(seg_fam, seg_bold, seg_italic, seg_mono) {
        let gid = face.glyph_id(lookup_ch);
        if gid != 0 {
            let raw_adv = face.glyph_advance_q26(gid, Q26Pt(seg_fp.0));
            let sub_opt = substitute_font_metrics(seg_fam, face, seg_size_pt, seg_mono);
            let kern_q26 = if let Some(sub) = sub_opt {
                prev_ch
                    .map(|pc| sub.pair_kerning_q26(pc, lookup_ch, Q26Pt(seg_fp.0)))
                    .unwrap_or(0)
            } else if *prev_gid != 0 && *prev_face_fp == face.fingerprint && lookup_ch != ' ' {
                let ku = face.pair_kerning_units(*prev_gid, gid);
                if ku != 0 {
                    face.design_units_to_q26(ku as i32, Q26Pt(seg_fp.0)).0
                } else {
                    0
                }
            } else {
                0
            };
            if lookup_ch == ' ' {
                *prev_gid = 0;
            } else {
                *prev_face_fp = face.fingerprint;
                *prev_gid = gid;
            }
            *prev_ch = Some(lookup_ch);
            return if let Some(sub) = sub_opt {
                (sub.scale_char_advance_q26(lookup_ch, raw_adv, Q26Pt(seg_fp.0))
                    .0
                    + kern_q26)
                    .max(0)
            } else {
                (raw_adv.0 + kern_q26).max(0)
            };
        }
    }
    *prev_gid = 0;
    *prev_ch = Some(lookup_ch);
    measure_char_q26(lookup_ch, seg_fp, seg_bold, cfg)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn measure_token_for_style_at_u16(
    tok: &str,
    u16_start: u32,
    style: &ParagraphStyleSummary,
    char_runs: &[StyleRun],
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    cfg: &LayoutConfig,
) -> i32 {
    let mut w = 0i32;
    let mut u = u16_start;
    let mut pfp = 0u64;
    let mut pg = 0u16;
    let mut pch = None;
    for ch in tok.chars() {
        w = w.saturating_add(measure_char_for_style_at_u16(
            ch,
            u,
            style,
            char_runs,
            char_styles,
            cfg,
            &mut pfp,
            &mut pg,
            &mut pch,
        ));
        u += ch.len_utf16() as u32;
    }
    w
}

/// Shapes a single dynamically wrapped line using the resolved style face and registry so
/// `ShapedGlyph.face_id` always indexes the actual face used to shape the line and substitute
/// font advance metrics are applied consistently with static paragraph shaping.
pub(crate) fn shape_single_line_for_style(
    text: &str,
    u16_start: u32,
    font_fp: FpPt,
    style: &ParagraphStyleSummary,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> Option<pgx2_shaping::ShapedLine> {
    let is_mono = style.font_family.contains("Menlo")
        || style.font_family.contains("Mono")
        || style.font_family.contains("Courier");
    let (face_id, face) = cfg.resolve_face_for_style(
        &style.font_family,
        style.bold_heading,
        style.italic,
        is_mono,
    )?;
    let q_size = Q26Pt(font_fp.0);
    let sub = substitute_font_metrics(&style.font_family, face, style.font_size_pt, is_mono);
    let sub_features;
    let eff_features = if sub.is_some() {
        let mut f = cfg.opentype_features.clone();
        f.mask_u64 &= !((1u64 << pgx2_shaping::OpenTypeFeatureSet::BIT_LIGA)
            | (1u64 << pgx2_shaping::OpenTypeFeatureSet::BIT_CLIG)
            | (1u64 << pgx2_shaping::OpenTypeFeatureSet::BIT_DLIG));
        sub_features = f;
        &sub_features
    } else {
        &cfg.opentype_features
    };
    let para_dir = if text.chars().next().is_some_and(|c| c.is_ascii_digit())
        && text.chars().any(|c| c.is_ascii_alphabetic())
    {
        pgx2_shaping::ParagraphDirection::LeftToRight
    } else {
        pgx2_shaping::ParagraphDirection::Auto
    };
    let mut shaped = if let Some(reg) = cfg.font_registry.as_ref() {
        pgx2_shaping::TextShaper::shape_line_with_registry(
            text,
            u16_start,
            reg,
            face_id,
            q_size,
            eff_features,
            para_dir,
            word_cache,
        )?
    } else {
        pgx2_shaping::TextShaper::shape_line_single_face(
            text,
            u16_start,
            face,
            q_size,
            eff_features,
            para_dir,
            word_cache,
        )
    };
    if let Some(sub) = sub {
        apply_substitute_advances_and_kerning(
            text,
            u16_start,
            &mut shaped,
            face,
            cfg.font_registry.as_ref(),
            face_id,
            sub,
            q_size,
        );
    }
    Some(shaped)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pack_single_line_for_style(
    tokens: &[&str],
    tok_idx: &mut usize,
    char_skip: &mut usize,
    cur_u16: &mut u32,
    avail_width: i32,
    style: &ParagraphStyleSummary,
    char_runs: &[StyleRun],
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    cfg: &LayoutConfig,
) -> (String, u32, u32, i32) {
    while *tok_idx < tokens.len() && *char_skip == 0 && tokens[*tok_idx] == " " {
        *cur_u16 += tokens[*tok_idx].encode_utf16().count() as u32;
        *tok_idx += 1;
    }
    if *tok_idx >= tokens.len() {
        return (String::new(), *cur_u16, *cur_u16, 0);
    }

    let line_u16_start = *cur_u16;
    let mut cur_str = String::new();
    let mut cur_u16_len = 0u32;
    let mut cur_w = 0i32;
    let mut prev_face_fp = 0u64;
    let mut prev_gid = 0u16;
    let mut prev_ch: Option<char> = None;

    let measure_slice = |s: &str, start_u16: u32| -> i32 {
        let mut w = 0i32;
        let mut u = start_u16;
        let mut pfp = 0u64;
        let mut pg = 0u16;
        let mut pch = None;
        for c in s.chars() {
            w = w.saturating_add(measure_char_for_style_at_u16(
                c,
                u,
                style,
                char_runs,
                char_styles,
                cfg,
                &mut pfp,
                &mut pg,
                &mut pch,
            ));
            u += c.len_utf16() as u32;
        }
        w
    };

    while *tok_idx < tokens.len() {
        let tok = tokens[*tok_idx];
        if *char_skip == 0 && tok == "\u{2028}" {
            let tok_u16 = tok.encode_utf16().count() as u32;
            *tok_idx += 1;
            let trimmed = cur_str.trim_end_matches(' ').to_string();
            let trimmed_w = measure_slice(&trimmed, line_u16_start);
            *cur_u16 += cur_u16_len + tok_u16;
            return (
                trimmed,
                line_u16_start,
                line_u16_start + cur_u16_len + tok_u16,
                trimmed_w,
            );
        }
        if *char_skip > 0 {
            let chars: Vec<char> = tok.chars().collect();
            while *char_skip < chars.len() {
                let ch = chars[*char_skip];
                let cw = measure_char_for_style_at_u16(
                    ch,
                    line_u16_start + cur_u16_len,
                    style,
                    char_runs,
                    char_styles,
                    cfg,
                    &mut prev_face_fp,
                    &mut prev_gid,
                    &mut prev_ch,
                );
                let cu = ch.len_utf16() as u32;
                if !cur_str.is_empty() && cur_w + cw > avail_width && !is_forbidden_line_start(ch) {
                    *cur_u16 += cur_u16_len;
                    return (cur_str, line_u16_start, line_u16_start + cur_u16_len, cur_w);
                }
                cur_str.push(ch);
                cur_u16_len += cu;
                cur_w += cw;
                *char_skip += 1;
            }
            *char_skip = 0;
            *tok_idx += 1;
            continue;
        }

        let mut tok_w = 0i32;
        let mut tu = line_u16_start + cur_u16_len;
        let mut pfp_try = prev_face_fp;
        let mut pg_try = prev_gid;
        let mut pch_try = prev_ch;
        for c in tok.chars() {
            tok_w = tok_w.saturating_add(measure_char_for_style_at_u16(
                c,
                tu,
                style,
                char_runs,
                char_styles,
                cfg,
                &mut pfp_try,
                &mut pg_try,
                &mut pch_try,
            ));
            tu += c.len_utf16() as u32;
        }
        let tok_u16 = tok.encode_utf16().count() as u32;

        if !cur_str.is_empty() && cur_w + tok_w > avail_width && tok != " " {
            break;
        }
        if cur_str.is_empty() && tok_w > avail_width {
            let chars: Vec<char> = tok.chars().collect();
            let mut idx_c = 0usize;
            while idx_c < chars.len() {
                let ch = chars[idx_c];
                let cw = measure_char_for_style_at_u16(
                    ch,
                    line_u16_start + cur_u16_len,
                    style,
                    char_runs,
                    char_styles,
                    cfg,
                    &mut prev_face_fp,
                    &mut prev_gid,
                    &mut prev_ch,
                );
                let cu = ch.len_utf16() as u32;
                if !cur_str.is_empty() && cur_w + cw > avail_width && !is_forbidden_line_start(ch) {
                    *char_skip = idx_c;
                    *cur_u16 += cur_u16_len;
                    return (cur_str, line_u16_start, line_u16_start + cur_u16_len, cur_w);
                }
                cur_str.push(ch);
                cur_u16_len += cu;
                cur_w += cw;
                idx_c += 1;
            }
            *tok_idx += 1;
            break;
        }

        cur_str.push_str(tok);
        cur_u16_len += tok_u16;
        cur_w += tok_w;
        prev_face_fp = pfp_try;
        prev_gid = pg_try;
        prev_ch = pch_try;
        *tok_idx += 1;
    }

    let trimmed = cur_str.trim_end_matches(' ').to_string();
    let trimmed_w = measure_slice(&trimmed, line_u16_start);
    *cur_u16 += cur_u16_len;
    (
        trimmed,
        line_u16_start,
        line_u16_start + cur_u16_len,
        trimmed_w,
    )
}

fn format_cell_value(v: &CellValue, _col_w_pt: f32) -> String {
    match v {
        CellValue::Empty => String::new(),
        CellValue::Text(s) => s.replace('\n', " "),
        CellValue::Number(n) => {
            if (n.fract()).abs() < 1e-9 {
                format!("{:.0}", n)
            } else {
                format!("{:.2}", n)
            }
        }
        CellValue::Bool(b) => if *b { "예" } else { "아니오" }.to_string(),
        _ => String::new(),
    }
}

fn is_effectively_white_rgba(rgba: u32) -> bool {
    let r = (rgba >> 24) & 0xFF;
    let g = (rgba >> 16) & 0xFF;
    let b = (rgba >> 8) & 0xFF;
    let a = rgba & 0xFF;
    a < 8 || (r >= 252 && g >= 252 && b >= 252)
}

fn estimate_wrapped_cell_lines(text: &str, max_w_pt: f32, fsz_pt: f32) -> usize {
    if text.is_empty() || max_w_pt <= 1.0 || fsz_pt <= 0.5 {
        return 1;
    }
    let char_w = |ch: char| -> f32 {
        match ch {
            'i' | 'l' | 'I' | 'j' | 't' | 'f' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' => {
                0.28 * fsz_pt
            }
            ' ' => 0.28 * fsz_pt,
            'm' | 'w' | 'M' | 'W' => 0.78 * fsz_pt,
            c if c.is_ascii_uppercase() => 0.64 * fsz_pt,
            c if c.is_ascii() => 0.52 * fsz_pt,
            _ => 0.96 * fsz_pt,
        }
    };
    let mut total_lines = 0usize;
    for raw_line in text.split(['\n', '\r']) {
        if raw_line.trim().is_empty() {
            total_lines += 1;
            continue;
        }
        let mut cur_w = 0.0f32;
        let mut line_count = 1usize;
        let sp_w = 0.28 * fsz_pt;
        for word in raw_line.split_whitespace() {
            let ww: f32 = word.chars().map(char_w).sum();
            if cur_w > 0.0 && cur_w + sp_w + ww > max_w_pt {
                line_count += 1;
                cur_w = ww;
            } else {
                cur_w = if cur_w > 0.0 { cur_w + sp_w + ww } else { ww };
            }
            if cur_w > max_w_pt && ww > max_w_pt {
                let extra = ((ww / max_w_pt).ceil() as usize).saturating_sub(1);
                line_count += extra;
                cur_w = ww % max_w_pt;
            }
        }
        total_lines += line_count;
    }
    total_lines.clamp(1, 32)
}

pub(crate) fn build_rendered_table_row(tbl: &PagesTable, r: u32, row_h: FpPt) -> RenderedTableRow {
    let is_hdr = r < tbl.header_rows;
    let mut cells = Vec::with_capacity(tbl.cols as usize);
    let mut cell_visuals = Vec::with_capacity(tbl.cols as usize);
    let mut eff_row_h_pt = row_h.to_f32();
    for c in 0..tbl.cols {
        let tc = tbl.get_cell(r, c);
        let mut vis = tbl.resolved_cell_visual(r, c);
        let span_cols =
            (vis.col_span.max(1) as usize).min((tbl.cols as usize).saturating_sub(c as usize));
        let cw: f32 = (0..span_cols)
            .map(|dc| {
                tbl.col_widths_pt
                    .get((c as usize) + dc)
                    .copied()
                    .unwrap_or(140.0)
            })
            .sum();
        let display = if let Some(fmt) = tbl.ext.formats.get(&(r, c)) {
            let cv = tbl
                .ext
                .typed_values
                .get(&(r, c))
                .cloned()
                .unwrap_or_else(|| tc.value.to_calc_value());
            let formatted = fmt.format_value(&cv);
            if let Some(ov_fg) = formatted.override_fg_rgba {
                vis.fg_rgba = Some(ov_fg);
            }
            formatted.text
        } else {
            format_cell_value(&tc.value, cw)
        };
        let has_dark_grid_border = tbl
            .ext
            .borders
            .get(&(r, c))
            .and_then(|b| b.top.or(b.bottom).or(b.left).or(b.right))
            .is_some_and(|st| {
                let red = (st.rgba >> 24) & 0xFF;
                let green = (st.rgba >> 16) & 0xFF;
                let blue = (st.rgba >> 8) & 0xFF;
                let alpha = st.rgba & 0xFF;
                st.width_pt >= 0.9 && alpha >= 200 && red <= 40 && green <= 40 && blue <= 40
            });
        let use_classic_grid = tbl.ext.legacy_style || has_dark_grid_border;
        let align = if vis.explicit_left {
            CellAlign::Auto
        } else if vis.align != CellAlign::Auto {
            vis.align
        } else if use_classic_grid && is_hdr {
            CellAlign::Center
        } else {
            CellAlign::Auto
        };
        let shaded = if is_hdr {
            if let Some(bg) = vis.bg_rgba {
                let red = ((bg >> 24) & 0xFF) as u16;
                let green = ((bg >> 16) & 0xFF) as u16;
                let blue = ((bg >> 8) & 0xFF) as u16;
                tc.shaded || ((red + green + blue) / 3 < 210)
            } else {
                tc.shaded
            }
        } else if tbl.ext.legacy_style || !tbl.ext.borders.is_empty() {
            vis.bg_rgba.is_some_and(|bg| !is_effectively_white_rgba(bg))
        } else {
            tc.shaded
                || vis.bg_rgba.is_some_and(|bg| !is_effectively_white_rgba(bg))
                || (r >= tbl.header_rows
                    && !vis.is_footer_row
                    && (r - tbl.header_rows) % 2 == 1
                    && tbl
                        .ext
                        .style_network
                        .as_ref()
                        .and_then(|n| n.table_style.as_ref())
                        .and_then(|ts| ts.alternating_rows_enabled)
                        .unwrap_or(tbl.ext.header_cols == 0 && tbl.ext.footer_rows == 0))
        };
        let bold_cell = tc.bold || vis.is_header_row || vis.is_footer_row;
        if !tbl.ext.legacy_style
            && vis.text_wrap
            && vis.row_span <= 1
            && vis.rich_paragraphs.is_empty()
            && !display.trim().is_empty()
        {
            let avail_w = (cw - vis.padding_pt[0] - vis.padding_pt[2]).max(12.0);
            let fsz = vis.font_size_pt.clamp(6.0, 72.0);
            let n_lines = estimate_wrapped_cell_lines(&display, avail_w, fsz);
            if n_lines >= 2 {
                let top_bw = vis
                    .borders
                    .top
                    .filter(|b| b.style != BorderLineStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(0.0);
                let bot_bw = vis
                    .borders
                    .bottom
                    .filter(|b| b.style != BorderLineStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(0.0);
                let needed_h = vis.padding_pt[1]
                    + vis.padding_pt[3]
                    + (n_lines as f32) * (fsz * 1.20)
                    + 0.5 * (top_bw + bot_bw);
                if needed_h > eff_row_h_pt {
                    eff_row_h_pt = needed_h;
                }
            }
        }
        cell_visuals.push(TableCellVisualStyle::from_resolved(vis));
        cells.push(RenderedTableCell {
            display,
            align,
            bold: bold_cell,
            shaded,
            is_header: is_hdr,
            legacy_style: use_classic_grid,
        });
    }
    RenderedTableRow {
        height: FpPt::from_f32(eff_row_h_pt),
        cells,
        cell_visuals,
    }
}

fn decode_character_style_extra_effects(
    obj: &pgx2_wire::ArchiveObject,
) -> Option<InlineTextEffects> {
    let msg = obj.primary_message()?;
    let pb = msg.get_bytes(11)?;
    let props = RawMessage::decode(pb).ok()?;
    let mut eff = InlineTextEffects::default();

    let has_ul = props.get_varint(11).is_some_and(|v| v != 0);
    if let Some(ul_code) = props.get_varint(11) {
        eff.underline_kind = match ul_code {
            2 | 4 => TextDecorationKind::Double,
            5 | 6 => TextDecorationKind::Wavy,
            _ => TextDecorationKind::Single,
        };
        if matches!(ul_code, 3 | 4) {
            eff.underline_word_only = true;
        }
    }
    if has_ul {
        if let Some(ul_w) = props.get_f32(30) {
            if ul_w.is_finite() && ul_w > 0.1 && ul_w < 24.0 {
                eff.underline_width = Some(FpPt::from_f32(ul_w));
            }
        }
        if let Some(uc_b) = props.get_bytes(29) {
            if !uc_b.is_empty() {
                if let Ok(c) = RgbaColor::from_tsp_color_bytes(uc_b) {
                    eff.underline_color_hex = Some(c.to_css_hex());
                }
            }
        }
    }
    if let Some(bs) = props.get_f32(14) {
        if bs.is_finite() && bs.abs() > 0.01 && bs.abs() <= 120.0 {
            eff.baseline_shift = FpPt::from_f32(bs);
        }
    }
    let has_st = props.get_varint(12).is_some_and(|v| v != 0);
    if let Some(st_code) = props.get_varint(12) {
        eff.strikethrough_kind = match st_code {
            2 => TextDecorationKind::Double,
            3 | 4 => TextDecorationKind::Wavy,
            _ => TextDecorationKind::Single,
        };
    }
    if has_st {
        if let Some(sc_b) = props.get_bytes(23) {
            if !sc_b.is_empty() {
                if let Ok(c) = RgbaColor::from_tsp_color_bytes(sc_b) {
                    eff.strikethrough_color_hex = Some(c.to_css_hex());
                }
            }
        }
        if let Some(st_w) = props.get_f32(21) {
            if st_w.is_finite() && st_w > 0.1 && st_w < 24.0 {
                eff.strikethrough_width = Some(FpPt::from_f32(st_w));
            }
        }
    }
    if let Some(sh_b) = props.get_bytes(31) {
        if !sh_b.is_empty() {
            if let Ok(sh) = RawMessage::decode(sh_b) {
                if sh.get_bool(6) == Some(true) {
                    let angle_deg = sh.get_f32(3).unwrap_or(315.0);
                    let offset = sh.get_f32(4).unwrap_or(2.0).clamp(0.0, 48.0);
                    let radius = sh.get_f32(5).unwrap_or(2.0).clamp(0.0, 48.0);
                    if offset > 0.01 || radius > 0.01 {
                        let rad = angle_deg.to_radians();
                        let dx = offset * rad.cos();
                        let dy = -offset * rad.sin();
                        let col_hex = sh
                            .get_bytes(1)
                            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
                            .map(|c| {
                                if c.a < 255 {
                                    format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
                                } else {
                                    c.to_css_hex()
                                }
                            })
                            .unwrap_or_else(|| "#00000066".to_string());
                        eff.text_shadow = Some(TextShadowSpec {
                            dx: FpPt::from_f32(dx),
                            dy: FpPt::from_f32(dy),
                            blur: FpPt::from_f32(radius),
                            color_hex: col_hex,
                        });
                    }
                }
            }
        }
    }
    if let Some(out_w) = props.get_f32(35) {
        if out_w.is_finite() && out_w > 0.05 && out_w < 24.0 {
            eff.outline_stroke_width = Some(FpPt::from_f32(out_w));
            let ocol = props
                .get_bytes(36)
                .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
                .map(|c| c.to_css_hex())
                .unwrap_or_else(|| "#000000".to_string());
            eff.outline_stroke_hex = Some(ocol);
        }
    }
    if let Some(fill_b) = props.get_bytes(46) {
        if let Ok(fill_msg) = RawMessage::decode(fill_b) {
            if let Some(grad_b) = fill_msg.get_bytes(2) {
                if let Ok(gm) = RawMessage::decode(grad_b) {
                    let mut stop_colors = Vec::new();
                    for sb in gm.get_all_bytes(2) {
                        if let Ok(sm) = RawMessage::decode(sb) {
                            if let Some(cb) = sm.get_bytes(1) {
                                if let Ok(c) = RgbaColor::from_tsp_color_bytes(cb) {
                                    stop_colors.push(c.to_css_hex());
                                }
                            }
                        }
                    }
                    if stop_colors.len() >= 2 {
                        eff.gradient_start_hex = Some(stop_colors[0].clone());
                        eff.gradient_end_hex = stop_colors.last().cloned();
                        let ang = gm.get_f32(4).unwrap_or(0.0);
                        eff.gradient_angle_mdeg = (ang * 1000.0).round() as i32;
                    }
                }
            }
        }
    }
    if eff.is_empty() {
        None
    } else {
        Some(eff)
    }
}

pub(crate) fn ensure_doc_metadata<'a>(
    doc: &mut PagesDocument,
    cache: &'a mut LayoutMemoCache,
) -> Result<&'a CachedDocMetadata, ModelError> {
    let key = (doc.body_storage_id, doc.meta_generation);
    let needs_load = match &cache.doc_meta {
        Some(m) => m.key != key,
        None => true,
    };
    if needs_load {
        let setup = doc.page_setup()?;
        let document_mode = doc.document_mode()?;
        let facing_pages = doc.facing_pages_spec()?;
        let section_masters = doc.resolved_section_masters()?;
        let linked_threads = doc.linked_thread_graph()?;
        let toc_definitions = doc.toc_definitions()?;
        let toc_level_overrides = doc.native_toc_level_overrides().unwrap_or_default();
        let toc_page_num_styles = doc.native_toc_page_number_styles().unwrap_or_default();
        let footnote_policy = doc.footnote_layout_policy()?;
        let break_policies = doc.paragraph_break_policies()?;
        let styles = doc.paragraph_styles()?;
        let char_styles = doc.character_styles()?;
        let extended_para_styles = doc.extended_paragraph_styles()?;
        let extended_char_styles = doc.extended_character_styles()?;
        let drop_cap_styles = doc.paragraph_drop_cap_styles()?;
        let number_attachments = doc.number_attachments()?;
        let list_style_metrics = doc.list_style_metrics()?;
        let list_level_specs = doc.list_style_level_specs().unwrap_or_default();
        let list_styles = list_style_metrics
            .iter()
            .map(|(&id, m)| (id, m.kind))
            .collect();
        let column_styles = doc.column_styles()?;
        let column_style_paddings = doc.column_style_paddings().unwrap_or_default();
        let floating_shapes = doc.floating_shapes()?;
        let drawable_scene = doc.drawable_scene()?;
        let budget_ce = SecurityBudget::strict_default();
        let (charts, _) = doc.evaluate_all_charts(&budget_ce)?;
        let chart_overrides = if charts.is_empty() {
            BTreeMap::new()
        } else {
            doc.charts_with_style_overrides()
                .map(|(_, ovs)| ovs)
                .unwrap_or_default()
        };
        let tables = doc.tables()?;
        let equations = doc.equations()?;
        let images = doc.inline_images()?;
        let footnotes = doc.footnotes()?;
        let footnote_para_style_ids = doc.footnote_para_style_ids().unwrap_or_default();
        let hyperlinks = doc.hyperlinks()?;
        let comments = doc.comments()?;
        let tracked_changes = doc.tracked_changes()?;
        let authors = doc.annotation_authors()?;
        let tracked_change_color_hex = authors
            .first()
            .filter(|a| (a.color.r as u16 + a.color.g as u16 + a.color.b as u16) > 120)
            .map(|a| {
                let (r, g, b) = if a.color.r > 220 && a.color.g > 200 && a.color.b < 140 {
                    (
                        ((a.color.r as u16 * 69) / 100) as u8,
                        ((a.color.g as u16 * 67) / 100) as u8,
                        ((a.color.b as u16 * 125) / 100).min(255) as u8,
                    )
                } else {
                    (
                        ((a.color.r as u16 * 78) / 100) as u8,
                        ((a.color.g as u16 * 78) / 100) as u8,
                        ((a.color.b as u16 * 78) / 100) as u8,
                    )
                };
                format!("#{:02x}{:02x}{:02x}", r, g, b)
            })
            .unwrap_or_else(|| "#b48b20".to_string());

        let budget = SecurityBudget::strict_default();
        let mut alpha_images = BTreeMap::new();
        fn collect_alpha_assets(
            nodes: &[DrawableNode],
            doc: &PagesDocument,
            budget: &SecurityBudget,
            out: &mut BTreeMap<String, RasterImage>,
        ) {
            for n in nodes {
                match &n.content {
                    DrawableContent::RasterMedia(media) => {
                        if matches!(n.wrap.fit_mode, WrapFitMode::AroundAlphaChannel { .. })
                            && !out.contains_key(&media.asset_name)
                        {
                            if let Some(raw) = doc.raw_media_bytes(&media.asset_name) {
                                if let Ok(dec) = decode_image(raw, budget) {
                                    out.insert(media.asset_name.clone(), dec);
                                }
                            }
                        }
                    }
                    DrawableContent::Group { children } => {
                        collect_alpha_assets(children, doc, budget, out);
                    }
                    _ => {}
                }
            }
        }
        collect_alpha_assets(&drawable_scene.nodes, doc, &budget, &mut alpha_images);

        let mut inline_image_uris = BTreeMap::new();
        for im in &images {
            if !inline_image_uris.contains_key(&im.file_name) {
                if let Some(raw) = doc.raw_media_bytes(&im.file_name) {
                    if let Some(uri) =
                        raw_bytes_to_svg_data_uri_fast(raw, &budget)
                            .ok()
                            .or_else(|| {
                                decode_image(raw, &budget)
                                    .ok()
                                    .and_then(|r| r.to_svg_data_uri().ok())
                            })
                    {
                        inline_image_uris.insert(im.file_name.clone(), uri);
                    }
                }
            }
        }

        let has_table_cell_images = tables.iter().any(|t| {
            t.ext
                .style_network
                .as_ref()
                .is_some_and(|n| !n.cell_images.is_empty())
        });
        let raw_media_assets =
            if drawable_scene.nodes.is_empty() && images.is_empty() && !has_table_cell_images {
                Arc::new(BTreeMap::new())
            } else {
                Arc::new(doc.package.raw_assets.clone())
            };

        let mut section_objects = BTreeMap::new();
        let mut section_page_dims = BTreeMap::new();
        let mut extra_char_effects = BTreeMap::new();
        let mut ruby_runs: Vec<(u32, u32, String)> = Vec::new();
        let mut smart_field_values: BTreeMap<u32, String> = BTreeMap::new();
        let shape_extended_hints = FloatingShape::decode_extended_wrap_and_frame_hints(doc);
        {
            let mut comp_keys: Vec<String> = doc.package.iwa_components.keys().cloned().collect();
            comp_keys.sort();
            for key_name in comp_keys {
                let Some(slot) = doc.package.iwa_components.get_mut(&key_name) else {
                    continue;
                };
                let Ok(objs) = slot.ensure_decoded() else {
                    continue;
                };
                for obj in objs {
                    match obj.primary_type() {
                        Some(10011) => {
                            if key_name == "Index/Document.iwa" {
                                if let Ok(Some(sec_tuple)) = decode_section_object(obj) {
                                    section_objects.insert(obj.id, sec_tuple);
                                }
                            }
                            if let Some(m) = obj.primary_message() {
                                let w = m.get_f32(14).or_else(|| {
                                    m.get_bytes(14)
                                        .and_then(|b| RawMessage::decode(b).ok())
                                        .and_then(|sz| sz.get_f32(1))
                                });
                                let h = m.get_f32(15).or_else(|| {
                                    m.get_bytes(14)
                                        .and_then(|b| RawMessage::decode(b).ok())
                                        .and_then(|sz| sz.get_f32(2))
                                });
                                let orient = m.get_varint(29).unwrap_or(0);
                                if let (Some(mut pw), Some(mut ph)) = (w, h) {
                                    if pw.is_finite()
                                        && ph.is_finite()
                                        && pw >= 72.0
                                        && ph >= 72.0
                                        && pw <= 4000.0
                                        && ph <= 4000.0
                                    {
                                        if orient == 1 && pw < ph {
                                            std::mem::swap(&mut pw, &mut ph);
                                        }
                                        section_page_dims.insert(obj.id, (pw, ph));
                                    }
                                }
                            }
                        }
                        Some(2021) => {
                            if let Some(eff) = decode_character_style_extra_effects(obj) {
                                if !eff.is_empty() {
                                    extra_char_effects.insert(obj.id, eff);
                                }
                            }
                        }
                        Some(2031) => {
                            if ruby_runs.len() < 4096 {
                                if let Some(m) = obj.primary_message() {
                                    if let Ok(Some(rtxt)) = m.get_str(2).or_else(|_| m.get_str(1)) {
                                        let trimmed = rtxt.trim();
                                        if !trimmed.is_empty() {
                                            let u0 = m.get_varint(10).unwrap_or(0) as u32;
                                            let u1 =
                                                m.get_varint(11).unwrap_or(u0 as u64 + 1) as u32;
                                            ruby_runs.push((
                                                u0,
                                                u1.max(u0 + 1),
                                                trimmed.to_string(),
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                        Some(2033 | 2034 | 2035 | 2037 | 2038 | 2039 | 2041)
                            if smart_field_values.len() < 4096 =>
                        {
                            if let Some(m) = obj.primary_message() {
                                let val_opt = m
                                    .get_str(2)
                                    .ok()
                                    .flatten()
                                    .or_else(|| m.get_str(3).ok().flatten())
                                    .or_else(|| m.get_str(4).ok().flatten())
                                    .or_else(|| m.get_str(1).ok().flatten());
                                if let Some(val) = val_opt {
                                    let trimmed = val.trim();
                                    if !trimmed.is_empty() {
                                        smart_field_values
                                            .insert(obj.id.0 as u32, trimmed.to_string());
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        for (&cid, ecs) in &extended_char_styles {
            let entry = extra_char_effects.entry(cid).or_default();
            if let Some(bs) = ecs.baseline_shift_pt {
                if bs.is_finite() && bs.abs() > 0.01 && entry.baseline_shift.0 == 0 {
                    entry.baseline_shift = FpPt::from_f32(bs.clamp(-120.0, 120.0));
                }
            }
            if let Some(uc) = ecs.underline_color {
                if entry.underline_color_hex.is_none() {
                    entry.underline_color_hex = Some(uc.to_css_hex());
                }
            }
            if let Some(sc) = ecs.strikethrough_color {
                if entry.strikethrough_color_hex.is_none() {
                    entry.strikethrough_color_hex = Some(sc.to_css_hex());
                }
            }
            if let Some(trk) = ecs.tracking {
                if trk.is_finite() && trk.abs() > 0.002 && entry.tracking_milli_em == 0 {
                    entry.tracking_milli_em = (trk.clamp(-2.0, 2.0) * 1000.0).round() as i32;
                }
            }
        }
        extra_char_effects.retain(|_, v| !v.is_empty());

        let is_legacy09 = doc.package.raw_assets.contains_key("index.xml")
            || !doc
                .package
                .iwa_components
                .contains_key("Index/DocumentMetadata.iwa");
        let mut style_map = BTreeMap::new();
        for s in styles {
            style_map.insert(s.id, s);
        }
        cache.doc_meta = Some(CachedDocMetadata {
            key,
            is_legacy09,
            setup,
            document_mode,
            facing_pages,
            section_masters,
            linked_threads,
            toc_definitions,
            toc_level_overrides,
            toc_page_num_styles,
            footnote_policy,
            break_policies,
            style_map,
            char_styles,
            extended_para_styles,
            extended_char_styles,
            drop_cap_styles,
            number_attachments,
            list_styles,
            list_style_metrics,
            list_level_specs,
            column_styles,
            column_style_paddings,
            section_objects,
            floating_shapes,
            drawable_scene,
            alpha_images,
            inline_image_uris,
            raw_media_assets,
            tables,
            charts,
            chart_overrides,
            equations,
            images,
            footnotes,
            footnote_para_style_ids,
            hyperlinks,
            comments,
            tracked_changes,
            tracked_change_color_hex,
            shape_extended_hints,
            extra_char_effects,
            ruby_runs,
            smart_field_values,
            section_page_dims,
        });
    }
    cache.doc_meta.as_ref().ok_or(ModelError::NotPagesDocument)
}

pub(crate) fn resolve_sections_for_snapshot(
    snap: &BodyStorageSnapshot,
    col_styles: &BTreeMap<ObjectId, ColumnStyleSummary>,
    sec_objs: &BTreeMap<ObjectId, (String, SectionStartKind, bool)>,
) -> Vec<PagesSection> {
    let total_u16 = snap.text.encode_utf16().count() as u32;
    let mut boundaries: Vec<u32> = vec![0];
    for r in &snap.section_runs {
        boundaries.push(r.utf16_index.min(total_u16));
    }
    for r in &snap.column_runs {
        boundaries.push(r.utf16_index.min(total_u16));
    }
    let mut cur_u16 = 0u32;
    let mut chars_it = snap.text.chars().peekable();
    while let Some(ch) = chars_it.next() {
        let w = ch.len_utf16() as u32;
        if ch == SECTION_BREAK_CHAR {
            let next_nl = if chars_it.peek() == Some(&'\n') { 1 } else { 0 };
            let bnd = (cur_u16 + w + next_nl).min(total_u16);
            boundaries.push(bnd);
        }
        cur_u16 += w;
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    let mut out = Vec::with_capacity(boundaries.len());
    for (i, &start_u16) in boundaries.iter().enumerate() {
        let end_u16 = boundaries.get(i + 1).copied().unwrap_or(total_u16);
        if i > 0 && start_u16 == end_u16 && start_u16 == total_u16 {
            continue;
        }
        let sec_id = snap
            .section_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= start_u16 && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .unwrap_or(ObjectId(4));
        let (name, mut start_kind, inherit_hf) =
            sec_objs.get(&sec_id).cloned().unwrap_or_else(|| {
                (
                    format!("Section {}", i + 1),
                    if i == 0 {
                        SectionStartKind::NextPage
                    } else {
                        SectionStartKind::ContinuousSamePage
                    },
                    true,
                )
            });
        let explicit_sec_change = i > 0
            && snap
                .section_runs
                .iter()
                .any(|r| r.utf16_index == start_u16 && r.style_id.is_some());
        let col_style_id = snap
            .column_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= start_u16 && r.style_id.is_some())
            .and_then(|r| r.style_id);
        let col_summary = col_style_id.and_then(|cid| col_styles.get(&cid));
        if i > 0 && !explicit_sec_change && col_summary.map(|c| c.continuous).unwrap_or(true) {
            start_kind = SectionStartKind::ContinuousSamePage;
        }
        let columns = col_summary
            .map(|c| c.columns.clone())
            .unwrap_or_else(ColumnLayoutSpec::single);
        let show_rule = col_summary.map(|c| c.show_column_rule).unwrap_or(false);

        out.push(PagesSection {
            section_id: sec_id,
            column_style_id: col_style_id,
            utf16_start: start_u16,
            utf16_end: end_u16,
            name,
            start_kind,
            inherit_previous_header_footer: inherit_hf,
            columns,
            show_column_rule: show_rule,
            background_color: None,
        });
    }
    if out.is_empty() {
        out.push(PagesSection {
            section_id: ObjectId(4),
            column_style_id: None,
            utf16_start: 0,
            utf16_end: total_u16,
            name: "Section 1".to_string(),
            start_kind: SectionStartKind::NextPage,
            inherit_previous_header_footer: true,
            columns: ColumnLayoutSpec::single(),
            show_column_rule: false,
            background_color: None,
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_inline_segments_from_runs(
    l_text: &str,
    u_start: u32,
    active_style: &ParagraphStyleSummary,
    char_runs: &[StyleRun],
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    hyperlinks: &[HyperlinkSpan],
    comments: &[CommentSpan],
    show_comments: bool,
    tracked_changes: &[TrackedChangeSpan],
    tracked_change_color: &str,
    footnote_sup_ranges: &[(u32, u32)],
) -> Vec<InlineSegment> {
    let para_color_hex = active_style
        .text_color
        .map(|c| c.to_css_hex())
        .unwrap_or_else(|| "#000000".to_string());
    let para_bg_hex = active_style
        .background_color
        .filter(|c| !(c.r >= 250 && c.g >= 250 && c.b >= 250))
        .map(|c| c.to_css_hex());
    let para_family = if active_style.font_family.is_empty() {
        None
    } else {
        Some(active_style.font_family.clone())
    };
    let para_mono = active_style.font_family.contains("Menlo")
        || active_style.font_family.contains("Mono")
        || active_style.font_family.contains("Courier");

    let active_comments = if show_comments { comments } else { &[] };
    if char_runs.is_empty()
        && hyperlinks.is_empty()
        && active_comments.is_empty()
        && tracked_changes.is_empty()
        && footnote_sup_ranges.is_empty()
    {
        return vec![InlineSegment {
            text: l_text.to_string(),
            bold: active_style.bold_heading,
            italic: active_style.italic,
            underline: false,
            strikethrough: false,
            superscript: false,
            subscript: false,
            monospace: para_mono,
            font_family: para_family,
            font_size_override: None,
            color_hex: para_color_hex,
            background_hex: para_bg_hex,
        }];
    }
    let mut segments: Vec<InlineSegment> = Vec::new();
    let mut char_u16 = u_start;
    for ch in l_text.chars() {
        let cs = char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= char_u16)
            .and_then(|r| r.style_id)
            .and_then(|id| char_styles.get(&id));
        let in_link = hyperlinks
            .iter()
            .any(|h| char_u16 >= h.utf16_start && char_u16 < h.utf16_end);
        let in_comment = active_comments.iter().any(|c| {
            c.scope == CommentScope::Body && char_u16 >= c.utf16_start && char_u16 < c.utf16_end
        });
        let tc = tracked_changes
            .iter()
            .find(|t| char_u16 >= t.utf16_start && char_u16 < t.utf16_end);
        let is_fn_sup = footnote_sup_ranges
            .iter()
            .any(|&(s0, s1)| char_u16 >= s0 && char_u16 < s1);

        let seg_bold = match cs.and_then(|c| c.bold_explicit) {
            Some(b) => b,
            None => active_style.bold_heading || cs.is_some_and(|c| c.bold),
        };
        let seg_italic = match cs.and_then(|c| c.italic_explicit) {
            Some(it) => it,
            None => active_style.italic || cs.is_some_and(|c| c.italic),
        };
        let is_tc_del = tc.is_some_and(|t| t.kind == TrackedChangeKind::Deletion);
        let seg_under = in_link || cs.is_some_and(|c| c.underline);
        let seg_strike = cs.is_some_and(|c| c.strikethru) || is_tc_del;
        let seg_sup = is_fn_sup || cs.is_some_and(|c| c.superscript);
        let seg_sub = !seg_sup && cs.is_some_and(|c| c.subscript);
        let seg_mono = cs.map_or(para_mono, |c| c.monospace || para_mono);
        let seg_family = cs
            .and_then(|c| c.font_family.clone())
            .or_else(|| para_family.clone());
        let seg_size_ov = cs.and_then(|c| c.font_size_pt).map(FpPt::from_f32);
        let seg_bg = cs
            .and_then(|c| c.background_color)
            .filter(|c| !(c.r >= 250 && c.g >= 250 && c.b >= 250))
            .map(|c| c.to_css_hex())
            .or_else(|| para_bg_hex.clone())
            .or_else(|| in_comment.then(|| "#fff7cc".to_string()));
        let seg_color = if tc.is_some() {
            tracked_change_color.to_string()
        } else if let Some(c) = cs.and_then(|x| x.color) {
            c.to_css_hex()
        } else if in_link && cs.is_none() {
            "#0969da".to_string()
        } else {
            para_color_hex.clone()
        };

        if let Some(last) = segments.last_mut() {
            if last.bold == seg_bold
                && last.italic == seg_italic
                && last.underline == seg_under
                && last.strikethrough == seg_strike
                && last.superscript == seg_sup
                && last.subscript == seg_sub
                && last.monospace == seg_mono
                && last.font_family == seg_family
                && last.font_size_override == seg_size_ov
                && last.color_hex == seg_color
                && last.background_hex == seg_bg
            {
                last.text.push(ch);
            } else {
                segments.push(InlineSegment {
                    text: ch.to_string(),
                    bold: seg_bold,
                    italic: seg_italic,
                    underline: seg_under,
                    strikethrough: seg_strike,
                    superscript: seg_sup,
                    subscript: seg_sub,
                    monospace: seg_mono,
                    font_family: seg_family,
                    font_size_override: seg_size_ov,
                    color_hex: seg_color,
                    background_hex: seg_bg,
                });
            }
        } else {
            segments.push(InlineSegment {
                text: ch.to_string(),
                bold: seg_bold,
                italic: seg_italic,
                underline: seg_under,
                strikethrough: seg_strike,
                superscript: seg_sup,
                subscript: seg_sub,
                monospace: seg_mono,
                font_family: seg_family,
                font_size_override: seg_size_ov,
                color_hex: seg_color,
                background_hex: seg_bg,
            });
        }
        char_u16 += ch.len_utf16() as u32;
    }
    segments
}

pub(crate) fn fallback_para_style() -> ParagraphStyleSummary {
    ParagraphStyleSummary {
        id: ObjectId(0),
        name: "Fallback".to_string(),
        identifier: String::new(),
        parent: None,
        is_variation: false,
        alignment: TextAlignment::Left,
        keep_with_next: false,
        page_break_before: false,
        is_callout: false,
        heading_level: None,
        first_line_indent_pt: 0.0,
        left_indent_pt: 0.0,
        space_before_pt: 0.0,
        space_after_pt: 0.0,
        font_size_pt: 11.0,
        bold_heading: false,
        italic: false,
        font_family: "HelveticaNeue".to_string(),
        text_color: None,
        background_color: None,
        line_spacing_multiple: None,
        border_sides: 0,
        border_width_pt: 0.5,
        border_color: None,
        border_offset_pt: 0.0,
    }
}

fn floating_box_default_para_style() -> ParagraphStyleSummary {
    ParagraphStyleSummary {
        font_size_pt: 10.0,
        space_after_pt: 4.0,
        ..fallback_para_style()
    }
}

pub(crate) fn layout_floating_shape_box(
    shape: &FloatingShape,
    meta: &CachedDocMetadata,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> (PagePrimitive, FloatingHitRect) {
    let bx = FpPt::from_f32(shape.x_pt);
    let by = FpPt::from_f32(shape.y_pt);
    let bw = FpPt::from_f32(shape.width_pt);
    let bh = FpPt::from_f32(shape.height_pt);

    let pad_l = FpPt::from_f32(shape.padding_pt[0]).0;
    let pad_t = FpPt::from_f32(shape.padding_pt[1]).0;
    let pad_r = FpPt::from_f32(shape.padding_pt[2]).0;
    let pad_b = FpPt::from_f32(shape.padding_pt[3]).0;

    let inner_x0 = bx.0 + pad_l;
    let inner_y0 = by.0 + pad_t;
    let inner_w = (bw.0 - pad_l - pad_r).max(FpPt::SCALE * 16);
    let inner_h = (bh.0 - pad_t - pad_b).max(FpPt::SCALE * 12);

    let cols = shape
        .internal_columns
        .resolve_columns_q26(inner_w, FpPt::SCALE);
    let default_box_style = floating_box_default_para_style();

    let mut raw_shaped: Vec<(ParagraphStyleSummary, CachedShapedParagraph)> = Vec::new();
    let mut u16_cur = 0u32;
    let mut total_est_h = 0i32;

    let is_circular_shape = shape
        .bezier_path
        .as_deref()
        .is_some_and(|p| p.bytes().filter(|&b| b == b'C').count() >= 3)
        && (shape.width_pt - shape.height_pt).abs() <= shape.width_pt.max(1.0) * 0.15;

    let col0_w = cols.first().map(|c| c.1).unwrap_or(inner_w);
    for raw_p in shape.text.split(['\n', '\r']) {
        let p_len = raw_p.encode_utf16().count() as u32;
        let mut st = shape
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= u16_cur && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .and_then(|id| meta.style_map.get(&id))
            .cloned()
            .unwrap_or_else(|| default_box_style.clone());
        let clean: String = raw_p
            .chars()
            .filter(|&c| c != '\u{0005}' && c != SECTION_BREAK_CHAR)
            .map(|c| if c == '\u{00A0}' { ' ' } else { c })
            .collect();
        let ext_st = meta.extended_para_styles.get(&st.id);
        let mut shaped = if is_circular_shape && !clean.trim().is_empty() {
            if st.alignment == TextAlignment::Left {
                st.alignment = TextAlignment::Center;
            }
            let font_fp = FpPt::from_f32(st.font_size_pt);
            let (line_h, baseline_off) =
                compute_line_metrics_for_style_ext(font_fp, &st, ext_st, cfg);
            let rx = (shape.width_pt * 0.5).max(8.0);
            let ry = (shape.height_pt * 0.5).max(8.0);
            let pad_h = shape.padding_pt[0].max(shape.padding_pt[2]).max(4.0);
            let top_inset_pt = (shape.height_pt * 0.095).max(shape.padding_pt[1]);
            let tokens = tokenize_line_units(&clean, cfg.wrap_mode);
            let is_mono = st.font_family.contains("Menlo")
                || st.font_family.contains("Mono")
                || st.font_family.contains("Courier");
            let face_opt = cfg
                .resolve_face_for_style(&st.font_family, st.bold_heading, st.italic, is_mono)
                .map(|(_, f)| f);
            let measure_str = |s: &str| -> i32 {
                if let Some(face) = face_opt {
                    let q_sz = Q26Pt(font_fp.0);
                    s.chars()
                        .map(|ch| {
                            let gid = face.glyph_id(ch);
                            if gid != 0 {
                                face.glyph_advance_q26(gid, q_sz).0
                            } else {
                                measure_char_q26(ch, font_fp, st.bold_heading, cfg)
                            }
                        })
                        .sum()
                } else {
                    s.chars()
                        .map(|ch| measure_char_q26(ch, font_fp, st.bold_heading, cfg))
                        .sum()
                }
            };
            let mut circ_lines = Vec::new();
            let mut cur_str = String::new();
            let mut cur_u0 = u16_cur;
            let mut cur_u16_len = 0u32;
            let mut cur_w = 0i32;
            let mut line_y_pt = top_inset_pt;
            let lh_pt = (line_h as f32) / (FpPt::SCALE as f32);
            let chord_q26_at = |y_pt: f32| -> i32 {
                let dy_norm = ((y_pt - ry) / ry).clamp(-0.98, 0.98);
                let chord_pt =
                    (2.0 * rx * (1.0 - dy_norm * dy_norm).max(0.0).sqrt() - 2.0 * pad_h).max(18.0);
                FpPt::from_f32(chord_pt).0
            };
            let mut avail_q26 = chord_q26_at(line_y_pt);
            for tok in tokens {
                let tok_u16 = tok.encode_utf16().count() as u32;
                let tok_w = measure_str(tok);
                if !cur_str.is_empty() && cur_w + tok_w > avail_q26 && tok != " " {
                    let trimmed = cur_str.trim_end_matches(' ').to_string();
                    let tw = measure_str(&trimmed);
                    circ_lines.push((trimmed, cur_u0, cur_u0 + cur_u16_len, tw));
                    cur_u0 += cur_u16_len;
                    cur_str.clear();
                    cur_u16_len = 0;
                    cur_w = 0;
                    line_y_pt += lh_pt;
                    avail_q26 = chord_q26_at(line_y_pt);
                }
                if cur_str.is_empty() && tok == " " {
                    cur_u0 += tok_u16;
                    continue;
                }
                cur_str.push_str(tok);
                cur_u16_len += tok_u16;
                cur_w += tok_w;
            }
            if !cur_str.trim().is_empty() {
                let trimmed = cur_str.trim_end_matches(' ').to_string();
                let tw = measure_str(&trimmed);
                circ_lines.push((trimmed, cur_u0, cur_u0 + cur_u16_len, tw));
            }
            if circ_lines.is_empty() {
                circ_lines.push((String::new(), u16_cur, u16_cur, 0));
            }
            let shaped_lines = vec![None; circ_lines.len()];
            CachedShapedParagraph {
                lines: circ_lines,
                shaped_lines,
                line_h,
                baseline_off,
                per_line_metrics: Vec::new(),
                between_pt_extra: 0,
            }
        } else {
            shape_paragraph_unmemoized_ext(&clean, u16_cur, col0_w, &st, ext_st, cfg, word_cache)
        };
        let box_font_fp = FpPt::from_f32(st.font_size_pt).0;
        if (st.font_family == "HelveticaNeue" || st.font_family == "Helvetica Neue")
            && !st.bold_heading
            && st.font_size_pt <= 12.5
        {
            shaped.baseline_off = (shaped.baseline_off + FpPt::from_f32(0.50).0)
                .min(shaped.line_h - (box_font_fp >> 3));
        } else if st.font_family == "Helvetica"
            && st.font_size_pt < 13.5
            && !st
                .line_spacing_multiple
                .is_some_and(|m| (m - 1.052).abs() < 0.01)
        {
            if !meta.is_legacy09 && shape.vertical_align != VerticalTextAlign::Middle {
                shaped.baseline_off = scale_q26_pct_capped(box_font_fp, 102, shaped.line_h, 4);
            } else {
                shaped.baseline_off = scale_q26_pct_capped(box_font_fp, 88, shaped.line_h, 3);
            }
        }
        total_est_h += (shaped.lines.len() as i32) * shaped.line_h
            + FpPt::from_f32(st.space_before_pt + st.space_after_pt).0;
        raw_shaped.push((st, shaped));
        u16_cur += p_len + 1;
    }

    let shape_hint = meta
        .shape_extended_hints
        .get(&shape.shape_id)
        .copied()
        .unwrap_or((2, false, false));
    let shrink_to_fit = shape_hint.1;
    let vertical_justify = shape_hint.2;

    if shrink_to_fit && total_est_h > inner_h && !raw_shaped.is_empty() && !is_circular_shape {
        let mut scale = ((inner_h as f32) / (total_est_h.max(1) as f32)).clamp(0.35, 0.95);
        for _ in 0..8 {
            let mut next_shaped = Vec::with_capacity(raw_shaped.len());
            let mut next_total_h = 0i32;
            let mut u16_c = 0u32;
            for raw_p in shape.text.split(['\n', '\r']) {
                let p_len = raw_p.encode_utf16().count() as u32;
                let mut st = shape
                    .para_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= u16_c && r.style_id.is_some())
                    .and_then(|r| r.style_id)
                    .and_then(|id| meta.style_map.get(&id))
                    .cloned()
                    .unwrap_or_else(|| default_box_style.clone());
                st.font_size_pt = (st.font_size_pt * scale).max(4.0);
                let clean: String = raw_p
                    .chars()
                    .filter(|&c| c != '\u{0005}' && c != SECTION_BREAK_CHAR)
                    .map(|c| if c == '\u{00A0}' { ' ' } else { c })
                    .collect();
                let ext_st = meta.extended_para_styles.get(&st.id);
                let sh = shape_paragraph_unmemoized_ext(
                    &clean, u16_c, col0_w, &st, ext_st, cfg, word_cache,
                );
                next_total_h += (sh.lines.len() as i32) * sh.line_h
                    + FpPt::from_f32((st.space_before_pt + st.space_after_pt) * scale).0;
                next_shaped.push((st, sh));
                u16_c += p_len + 1;
            }
            raw_shaped = next_shaped;
            total_est_h = next_total_h;
            if total_est_h <= inner_h || scale <= 0.35 {
                break;
            }
            scale = (scale * 0.88).max(0.35);
        }
    }

    let n_cols = cols.len().max(1);
    let per_col_budget = if n_cols > 1 {
        ((total_est_h + (n_cols as i32) - 1) / (n_cols as i32)).min(inner_h)
    } else {
        inner_h
    };

    let mut lines: Vec<PositionedLine> = Vec::new();
    let mut line_hits: Vec<HitRect> = Vec::new();
    let mut col_idx = 0usize;
    let mut cur_y = if is_circular_shape {
        by.0 + FpPt::from_f32((shape.height_pt * 0.105).max(shape.padding_pt[1])).0
    } else {
        inner_y0
    };
    let mut max_used_y = inner_y0;
    let max_clip_y = inner_y0 + inner_h;

    let mut prev_box_sa = 0i32;
    for (p_idx, (st, shaped)) in raw_shaped.iter().enumerate() {
        if p_idx > 0 && cur_y > inner_y0 {
            let sb = FpPt::from_f32(st.space_before_pt).0;
            cur_y = cur_y.saturating_add(sb.saturating_sub(prev_box_sa).max(0));
        }
        let font_fp = FpPt::from_f32(st.font_size_pt);
        let color_hex = st
            .text_color
            .map(|c| c.to_css_hex())
            .unwrap_or_else(|| "#000000".to_string());

        for (l_idx, (l_text, u_start, u_end, l_w)) in shaped.lines.iter().enumerate() {
            let col_lim = if col_idx + 1 < n_cols {
                inner_y0 + per_col_budget
            } else {
                max_clip_y
            };
            if cur_y > inner_y0 && cur_y + shaped.line_h > col_lim {
                if col_idx + 1 < n_cols {
                    max_used_y = max_used_y.max(cur_y);
                    col_idx += 1;
                    cur_y = inner_y0;
                } else {
                    break;
                }
            }
            if cur_y + shaped.line_h > max_clip_y {
                break;
            }
            let (col_off_x, col_w) = cols[col_idx];
            let base_x = inner_x0 + col_off_x;
            let is_last = l_idx + 1 == shaped.lines.len();
            let line_align = if st.alignment == TextAlignment::Justified && is_last {
                TextAlignment::Left
            } else {
                st.alignment
            };
            let x = match line_align {
                TextAlignment::Right => FpPt(base_x + (col_w - *l_w).max(0)),
                TextAlignment::Center => FpPt(base_x + ((col_w - *l_w).max(0) / 2)),
                _ => FpPt(base_x),
            };
            let segments = build_inline_segments_from_runs(
                l_text,
                *u_start,
                st,
                &shape.char_runs,
                &meta.char_styles,
                &[],
                &[],
                false,
                &[],
                &meta.tracked_change_color_hex,
                &[],
            );
            lines.push(PositionedLine {
                text: l_text.clone(),
                utf16_start: *u_start,
                utf16_end: *u_end,
                x,
                y: FpPt(cur_y),
                baseline_y: FpPt(cur_y + shaped.baseline_off),
                width: FpPt(*l_w),
                target_width: FpPt(col_w),
                height: FpPt(shaped.line_h),
                font_size: font_fp,
                alignment: line_align,
                bold: st.bold_heading,
                italic: st.italic,
                underline: false,
                color_hex: color_hex.clone(),
                font_family: st.font_family.clone(),
                tracked_change_bar_hex: None,
                list_marker: None,
                segments,
                shaped: shaped.shaped_lines.get(l_idx).cloned().flatten(),
            });
            line_hits.push(HitRect {
                utf16_start: *u_start,
                utf16_end: *u_end,
                x,
                y: FpPt(cur_y),
                width: FpPt((*l_w).max(FpPt::SCALE * 6)),
                height: FpPt(shaped.line_h),
            });
            cur_y += shaped.line_h;
            max_used_y = max_used_y.max(cur_y);
        }
        let sa = FpPt::from_f32(st.space_after_pt).0;
        cur_y = cur_y.saturating_add(sa);
        prev_box_sa = sa;
    }

    let used_h = (max_used_y - inner_y0).clamp(0, inner_h);
    if vertical_justify && lines.len() > 1 && used_h < inner_h {
        let extra = inner_h - used_h;
        let gaps = (lines.len() - 1) as i32;
        for (li, ln) in lines.iter_mut().enumerate() {
            let shift = (extra * (li as i32)) / gaps;
            ln.y = FpPt(ln.y.0 + shift);
            ln.baseline_y = FpPt(ln.baseline_y.0 + shift);
            if let Some(hr) = line_hits.get_mut(li) {
                hr.y = FpPt(hr.y.0 + shift);
            }
        }
    } else {
        let dy = match shape.vertical_align {
            VerticalTextAlign::Top => 0,
            VerticalTextAlign::Middle => {
                let trimmed_h = lines
                    .iter()
                    .rev()
                    .find(|l| !l.text.trim().is_empty())
                    .map(|l| (l.y.0 + l.height.0 - inner_y0).clamp(0, inner_h))
                    .unwrap_or(used_h);
                let all_display_lines = !lines.is_empty()
                    && lines
                        .iter()
                        .all(|l| l.font_size.0 >= FpPt::from_f32(13.5).0);
                let optical_nudge = if all_display_lines && lines.len() >= 2 {
                    0
                } else if lines.len() == 1 {
                    lines
                        .first()
                        .map(|l| (l.font_size.0 * 9) / 100)
                        .unwrap_or(0)
                } else {
                    lines
                        .iter()
                        .rev()
                        .find(|l| !l.text.trim().is_empty())
                        .map(|l| {
                            let desc = (l.y.0 + l.height.0 - l.baseline_y.0).max(0);
                            desc / 2 + (l.font_size.0 * 8) / 100
                        })
                        .unwrap_or(0)
                };
                ((inner_h - trimmed_h) / 2 + optical_nudge).min(inner_h.saturating_sub(trimmed_h))
            }
            VerticalTextAlign::Bottom => inner_h - used_h,
        };
        if dy > 0 {
            for ln in &mut lines {
                ln.y = FpPt(ln.y.0 + dy);
                ln.baseline_y = FpPt(ln.baseline_y.0 + dy);
            }
            for hr in &mut line_hits {
                hr.y = FpPt(hr.y.0 + dy);
            }
        }
    }

    if !is_circular_shape && !lines.is_empty() && n_cols == 1 {
        if let ShapeAnchor::PageFloating { page_index } = shape.anchor {
            let shape_rect =
                RectF32::from_xywh(shape.x_pt, shape.y_pt, shape.width_pt, shape.height_pt);
            let mut occluders = Vec::new();
            let frames = meta.drawable_scene.page_frame_lookup(page_index);
            let alpha_lookup = |name: &str, thresh: u8| {
                meta.alpha_images
                    .get(name)
                    .or_else(|| meta.alpha_images.get(&format!("Data/{}", name)))
                    .map(|im| im.alpha_bitgrid(thresh))
            };
            for node in meta.drawable_scene.page_nodes_sorted(page_index) {
                if node.id == shape.shape_id
                    || node.z_order <= shape.z_order
                    || node.wrap.fit_mode == WrapFitMode::NoneOverlay
                {
                    continue;
                }
                let node_aabb = RectF32::from_q26(
                    node.transform
                        .to_world_affine_q26()
                        .transformed_aabb(node.transform.frame.to_q26()),
                );
                let pad = node.wrap.margin_pt.max(0.0);
                let expanded = RectF32::from_xywh(
                    node_aabb.min_x - pad,
                    node_aabb.min_y - pad,
                    node_aabb.width() + 2.0 * pad,
                    node_aabb.height() + 2.0 * pad,
                );
                let overlaps = expanded.min_x < shape_rect.max_x
                    && expanded.max_x > shape_rect.min_x
                    && expanded.min_y < shape_rect.max_y
                    && expanded.max_y > shape_rect.min_y;
                if overlaps {
                    node.append_wrap_obstacles(
                        Affine2DQ26::IDENTITY,
                        &alpha_lookup,
                        &frames,
                        &mut occluders,
                    );
                }
            }
            if !occluders.is_empty() {
                let cgrid = ContourWrapBitGrid::build_from_obstacles(&occluders);
                if !cgrid.is_empty() {
                    let (col_off_x, col_w) = cols[0];
                    let base_x = inner_x0 + col_off_x;
                    let min_w = FpPt::SCALE * 12;
                    for (li, ln) in lines.iter_mut().enumerate() {
                        if let ContourBandPlacement::Available {
                            x_q26,
                            width_q26,
                            all_spans,
                            span_count,
                        } = cgrid.resolve_band(base_x, col_w, ln.y.0, ln.height.0, min_w)
                        {
                            let best_span = all_spans[..span_count]
                                .iter()
                                .copied()
                                .filter(|s| s.width_q26() >= ln.width.0)
                                .max_by_key(|s| s.width_q26());
                            let (sx, sw) = match best_span {
                                Some(s) => (s.x_left_q26, s.width_q26()),
                                None => (x_q26, width_q26),
                            };
                            let nx = match ln.alignment {
                                TextAlignment::Right => FpPt(sx + (sw - ln.width.0).max(0)),
                                TextAlignment::Center => FpPt(sx + ((sw - ln.width.0).max(0) / 2)),
                                _ => FpPt(sx),
                            };
                            ln.x = nx;
                            ln.target_width = FpPt(sw);
                            if let Some(hr) = line_hits.get_mut(li) {
                                hr.x = nx;
                            }
                        }
                    }
                }
            }
        }
    }

    let prim = PagePrimitive::FloatingShapeBox {
        shape_id: shape.shape_id,
        x: bx,
        y: by,
        width: bw,
        height: bh,
        corner_radius: FpPt::from_f32(shape.corner_radius_pt),
        fill_hex: shape.fill_color.map(|c| {
            if c.a < 255 {
                format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
            } else {
                c.to_css_hex()
            }
        }),
        stroke_hex: shape.stroke_color.map(|c| {
            if c.a < 255 {
                format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
            } else {
                c.to_css_hex()
            }
        }),
        stroke_width: FpPt::from_f32(shape.stroke_width_pt),
        has_shadow: shape.has_shadow,
        bezier_path: shape.bezier_path.clone(),
        tail_arrow: shape.tail_arrow,
        lines,
    };
    let fhit = FloatingHitRect {
        shape_id: shape.shape_id,
        x: bx,
        y: by,
        width: bw,
        height: bh,
        z_order: shape.z_order,
        line_hits,
    };
    (prim, fhit)
}

#[cfg(test)]
mod r15_security_tests {
    use super::*;
    use pgx2_font::FontFace;

    #[test]
    fn substitute_advances_saturate_under_extreme_font_size() {
        let font_bytes = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
        let face = FontFace::from_bytes(font_bytes, 0, &SecurityBudget::strict_default())
            .expect("bundled sans font");
        let sub =
            substitute_font_metrics("Helvetica", &face, 12.0, false).expect("helvetica substitute");
        let mut g0 = pgx2_shaping::ShapedGlyph::new(0, face.glyph_id('A'), 0, Q26Pt(i32::MAX / 2));
        g0.x_offset = Q26Pt(i32::MAX / 2);
        let g1 = pgx2_shaping::ShapedGlyph::new(0, face.glyph_id('V'), 1, Q26Pt(i32::MAX / 2));
        let mut shaped = pgx2_shaping::ShapedLine::default();
        shaped.glyphs = vec![g0, g1];
        shaped.total_advance = Q26Pt(0);
        let huge_q = Q26Pt(i32::MAX);
        apply_substitute_advances_and_kerning("AV", 0, &mut shaped, &face, None, 0, sub, huge_q);
        assert!(shaped.total_advance.0 >= 0);
    }

    #[test]
    fn missing_cjk_and_emoji_notdef_glyphs_receive_fullwidth_advances() {
        let font_bytes = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
        let face = FontFace::from_bytes(font_bytes, 0, &SecurityBudget::strict_default())
            .expect("bundled sans font");
        let sub = substitute_font_metrics("ArialUnicodeMS", &face, 10.0, false)
            .expect("arial unicode substitute");
        let q10 = Q26Pt(10 * 64);
        let g0 = pgx2_shaping::ShapedGlyph::new(0, 0, 0, Q26Pt(320));
        let mut g1 = pgx2_shaping::ShapedGlyph::new(0, 0, 1, Q26Pt(320));
        g1.cluster_utf16_len = 2;
        let mut shaped = pgx2_shaping::ShapedLine::default();
        shaped.glyphs = vec![g0, g1];
        shaped.total_advance = Q26Pt(640);
        apply_substitute_advances_and_kerning("漢🚀", 0, &mut shaped, &face, None, 0, sub, q10);
        assert_eq!(shaped.glyphs[0].x_advance, q10);
        assert!(shaped.glyphs[1].x_advance.0 > q10.0);
        assert_eq!(
            shaped.total_advance.0,
            shaped.glyphs[0].x_advance.0 + shaped.glyphs[1].x_advance.0
        );
    }

    #[test]
    fn modern_helvetica_105_separates_from_legacy_ios_1052_metrics() {
        let font_bytes = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
        let face = FontFace::from_bytes(font_bytes, 0, &SecurityBudget::strict_default())
            .expect("bundled sans font");
        let mut reg = pgx2_font::FontRegistry::new();
        let fid = reg.register_face(face);
        reg.add_alias("Helvetica", fid);
        let cfg = LayoutConfig {
            font_registry: Some(reg),
            ..LayoutConfig::default()
        };
        let mut s_105 = fallback_para_style();
        s_105.font_family = "Helvetica".to_string();
        s_105.font_size_pt = 17.0;
        s_105.line_spacing_multiple = Some(1.05);

        let mut s_1052 = s_105.clone();
        s_1052.line_spacing_multiple = Some(1.052);

        let (lh_105, bo_105) =
            compute_line_metrics_for_style_ext(FpPt::from_f32(17.0), &s_105, None, &cfg);
        let (lh_1052, bo_1052) =
            compute_line_metrics_for_style_ext(FpPt::from_f32(17.0), &s_1052, None, &cfg);
        assert!(
            lh_105 < lh_1052,
            "1.05 17pt lh must stay tighter than 1.052"
        );
        assert!(
            bo_105 < bo_1052,
            "1.05 17pt bo must stay tighter than 1.052"
        );
    }

    #[test]
    fn extreme_font_size_and_spacing_do_not_overflow_in_metrics_or_floating_box() {
        let font_bytes = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
        let face = FontFace::from_bytes(font_bytes, 0, &SecurityBudget::strict_default())
            .expect("bundled sans font");
        let mut reg = pgx2_font::FontRegistry::new();
        let fid = reg.register_face(face);
        reg.add_alias("Helvetica", fid);
        let cfg = LayoutConfig {
            font_registry: Some(reg),
            ..LayoutConfig::default()
        };
        let mut rtl_ext = ExtendedParagraphStyle::default();
        rtl_ext.writing_direction_rtl = true;
        for fsz in [f32::MAX, 1.0e9, -1000.0, f32::MIN] {
            for mult in [None, Some(1.05), Some(1.052)] {
                let mut st = fallback_para_style();
                st.font_family = "Helvetica".to_string();
                st.font_size_pt = fsz;
                st.line_spacing_multiple = mult;
                let (lh, _bo) = compute_line_metrics_for_style_ext(
                    FpPt::from_f32(fsz),
                    &st,
                    Some(&rtl_ext),
                    &cfg,
                );
                assert!(lh >= FpPt::SCALE || lh >= FpPt::from_f32(fsz).0);
            }
        }
        let capped_max = scale_q26_pct_capped(i32::MAX, 102, i32::MAX, 4);
        assert!(capped_max >= 0);
        let capped_min = scale_q26_pct_capped(i32::MIN, 94, FpPt::SCALE, 3);
        assert!(capped_min <= FpPt::SCALE);
        let clamped_lh = scale_q26_x64_clamped(i32::MAX, 79);
        assert_eq!(clamped_lh, i32::MAX);
    }

    #[test]
    fn wrapped_table_cell_auto_expands_row_height() {
        assert_eq!(estimate_wrapped_cell_lines("Short", 160.0, 10.0), 1);
        assert!(
            estimate_wrapped_cell_lines(
                "Approved budget line item with wrapping text",
                160.0,
                10.0
            ) >= 2
        );
        let mut tbl = PagesTable::new(
            pgx2_wire::ObjectId(9001),
            pgx2_wire::ObjectId(9002),
            pgx2_wire::ObjectId(9003),
            pgx2_wire::ObjectId(9004),
            pgx2_wire::ObjectId(9005),
            0,
            "WrapTable",
            2,
            2,
        );
        tbl.col_widths_pt = vec![80.0, 140.0];
        tbl.default_row_height_pt = 22.0;
        tbl.set_cell(
            1,
            1,
            pgx2_model::TableCell::text(
                "Approved budget line item with wrapping text that spans multiple lines",
            ),
        );
        let row = build_rendered_table_row(&tbl, 1, FpPt::from_f32(22.0));
        assert!(
            row.height.to_f32() > 30.0,
            "wrapped cell row should expand above 22pt, got {}",
            row.height.to_f32()
        );
    }

    #[test]
    fn wrapped_table_row_height_includes_border_half_widths_at_120_line_mult() {
        let mut tbl = PagesTable::new(
            pgx2_wire::ObjectId(9011),
            pgx2_wire::ObjectId(9012),
            pgx2_wire::ObjectId(9013),
            pgx2_wire::ObjectId(9014),
            pgx2_wire::ObjectId(9015),
            0,
            "CalibratedWrapTable",
            2,
            2,
        );
        tbl.col_widths_pt = vec![95.0, 170.0];
        tbl.default_row_height_pt = 22.0;
        tbl.set_cell(
            1,
            1,
            pgx2_model::TableCell::text("Approved budget line item with wrapping text"),
        );
        let mut bdr = pgx2_table::CellBorderBox::default();
        bdr.top = Some(pgx2_table::BorderStroke::solid(0.75, 0x0000_00FF));
        bdr.bottom = Some(pgx2_table::BorderStroke::solid(0.35, 0x0000_00FF));
        tbl.ext.borders.insert((1, 1), bdr);
        let row = build_rendered_table_row(&tbl, 1, FpPt::from_f32(22.0));
        let h_pt = row.height.to_f32();
        assert!(
            (h_pt - 32.55).abs() < 0.05,
            "expected calibrated 2-line row height ~32.55pt, got {}",
            h_pt
        );
    }

    #[test]
    fn floating_shape_text_wraps_around_higher_z_overlapping_drawable() {
        let mut doc = PagesDocument::new_blank_korean_a4("Shape wrap test").expect("blank doc");
        let mut cache = LayoutMemoCache::default();
        let mut meta = ensure_doc_metadata(&mut doc, &mut cache)
            .expect("empty doc meta")
            .clone();
        let mut centered = fallback_para_style();
        centered.id = ObjectId(7701);
        centered.font_size_pt = 12.0;
        centered.alignment = TextAlignment::Center;
        meta.style_map.insert(centered.id, centered.clone());

        let shape = FloatingShape {
            shape_id: ObjectId(7710),
            style_id: None,
            storage_id: ObjectId(7711),
            anchor: ShapeAnchor::PageFloating { page_index: 0 },
            x_pt: 70.0,
            y_pt: 120.0,
            width_pt: 170.0,
            height_pt: 95.0,
            corner_radius_pt: 0.0,
            padding_pt: [4.0, 4.0, 4.0, 4.0],
            fill_color: Some(RgbaColor {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            }),
            stroke_color: None,
            stroke_width_pt: 0.0,
            has_shadow: false,
            wrap_mode: pgx2_model::TextWrapMode::NoneOverlay,
            vertical_align: VerticalTextAlign::Middle,
            internal_columns: ColumnLayoutSpec::single(),
            z_order: 0,
            text: "Opaque Shape\rRich Text Body".to_string(),
            para_runs: vec![StyleRun {
                utf16_index: 0,
                style_id: Some(centered.id),
            }],
            char_runs: Vec::new(),
            bezier_path: None,
            tail_arrow: false,
        };

        let cfg = LayoutConfig::default();
        let mut wc = ShapingWordCache::default();
        let (unobstructed_prim, _) = layout_floating_shape_box(&shape, &meta, &cfg, &mut wc);
        let unobstructed_mid_pt = match unobstructed_prim {
            PagePrimitive::FloatingShapeBox { lines, .. } => {
                lines[0].x.to_f32() + 0.5 * lines[0].width.to_f32()
            }
            _ => panic!("expected FloatingShapeBox"),
        };
        assert!(
            (unobstructed_mid_pt - 155.0).abs() < 1.5,
            "unobstructed center should be ~155pt, got {}",
            unobstructed_mid_pt
        );

        let occluder = DrawableNode::new(
            ObjectId(7720),
            pgx2_drawable::DrawableTransformSpec::from_xywh(188.72, 142.78, 170.0, 95.0)
                .with_rotation(12.0),
            DrawableContent::VectorShape {
                path_source: pgx2_drawable::VectorPathSource::Preset(
                    pgx2_drawable::ParametricPresetSpec::for_kind(
                        pgx2_drawable::PresetShapeKind::Rectangle,
                    ),
                ),
                text_caption: String::new(),
            },
        )
        .with_page_and_z(0, 1)
        .with_wrap(pgx2_drawable::DrawableWrapSpec {
            fit_mode: WrapFitMode::AroundContour,
            side_policy: pgx2_drawable::WrapSidePolicy::BothSides,
            margin_pt: 12.0,
        });
        meta.drawable_scene.push_node(occluder);

        let (wrapped_prim, _) = layout_floating_shape_box(&shape, &meta, &cfg, &mut wc);
        let wrapped_mid_pt = match wrapped_prim {
            PagePrimitive::FloatingShapeBox { lines, .. } => {
                lines[0].x.to_f32() + 0.5 * lines[0].width.to_f32()
            }
            _ => panic!("expected FloatingShapeBox"),
        };
        assert!(
            wrapped_mid_pt < 130.0 && wrapped_mid_pt > 112.0,
            "higher-z wrapping drawable should shift centered text midpoint left (~121pt), got {}",
            wrapped_mid_pt
        );
    }
}
