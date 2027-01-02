#![forbid(unsafe_code)]

//! Table rasterization extensions: cell control vector widgets (`TST.CellSpecArchive`),
//! formula error red `!` badges, accounting currency split alignment, gradient/image cell fills,
//! table title rendering, and direct full `PagesTable` rendering.

use crate::paint_blend::{BlendMode, ImageBlitOptions, PaintShader, RasterCanvas, StrokeStylePx};
use crate::subpixel_edge::{IntRectPx, RasterError, RasterPath2D};
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    ColorRgba8, FillRule, GradientStop, ImageFillTechnique, LineCap, LineJoin, PointF32, RectF32,
};
use pgx2_image::RasterImage;
use pgx2_layout::{BncVertAlign, PageScene};
use pgx2_model::{CellAlign, CellValue, PagesTable};
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, TAU};

use super::primitives::resolve_inline_or_raw_image;
use super::text_render::{measure_text_run_styled_px, render_text_run_styled, snap_baseline_px};
use super::tiles::RasterConfig;

const FORMULA_ERROR_BADGE_RED: ColorRgba8 = ColorRgba8::rgb(211, 47, 47);

/// Raster-local descriptor for `TST.CellSpecArchive` interactive vector controls.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub enum RasterCellControlWidget {
    Checkbox { checked: bool },
    StarRating { rating: f32, max_stars: u8 },
    Slider { fraction: f32 },
    Stepper { label: String },
    PopUpMenu { label: String },
}

/// Raster-local descriptor for gradient/image cell fills (`CellFillSpec`).
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub enum RasterCellFill {
    Solid(ColorRgba8),
    LinearGradient {
        angle_deg: f32,
        stops: Vec<GradientStop>,
        opacity: f32,
    },
    RadialGradient {
        center_norm: PointF32,
        radius_scale: f32,
        stops: Vec<GradientStop>,
        opacity: f32,
    },
    ImageFill {
        asset_name: String,
        technique: ImageFillTechnique,
        tint: Option<ColorRgba8>,
        fill_size_pt: Option<(f32, f32)>,
    },
}

/// Detects a checkbox (`☑`/`☐`) or star-rating (`★`/`☆`) control token emitted by
/// `CellDataFormat::format_value` for vector widget rendering in table slices.
pub(crate) fn detect_control_widget_from_display(text: &str) -> Option<RasterCellControlWidget> {
    let t = text.trim();
    if t == "☑" {
        return Some(RasterCellControlWidget::Checkbox { checked: true });
    }
    if t == "☐" {
        return Some(RasterCellControlWidget::Checkbox { checked: false });
    }
    let count = t.chars().count();
    if (1..=5).contains(&count) && t.chars().all(|c| c == '★' || c == '☆') {
        let filled = t.chars().filter(|&c| c == '★').count();
        return Some(RasterCellControlWidget::StarRating {
            rating: filled as f32,
            max_stars: count as u8,
        });
    }
    None
}

#[inline]
pub(crate) fn rgba_u32_to_color(rgba: u32) -> ColorRgba8 {
    ColorRgba8::rgba(
        ((rgba >> 24) & 0xFF) as u8,
        ((rgba >> 16) & 0xFF) as u8,
        ((rgba >> 8) & 0xFF) as u8,
        (rgba & 0xFF) as u8,
    )
}

/// Returns `true` when `text` is a standard spreadsheet formula error token.
#[inline]
pub(crate) fn is_formula_error_display(text: &str) -> bool {
    let t = text.trim();
    matches!(
        t,
        "#DIV/0!"
            | "#REF!"
            | "#NAME?"
            | "#VALUE!"
            | "#N/A"
            | "#NUM!"
            | "#NULL!"
            | "#ERROR!"
            | "#SYNTAX!"
    )
}

/// Splits an accounting-formatted display string into `(currency_symbol, numeric_amount)` when
/// an explicit tab delimiter (`"\t"`) separates the left-aligned symbol from the right-aligned value.
#[inline]
pub(crate) fn split_accounting_tab(text: &str) -> Option<(&str, &str)> {
    let (sym, amt) = text.split_once('\t')?;
    let s = sym.trim();
    let a = amt.trim();
    if !s.is_empty() && !a.is_empty() {
        Some((s, a))
    } else {
        None
    }
}

/// Renders a crisp red triangular/circular `!` formula error badge inside a table cell.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_formula_error_badge(
    canvas: &mut RasterCanvas,
    cell_x: f32,
    cell_y: f32,
    cell_w: f32,
    cell_h: f32,
    badge_color: Option<ColorRgba8>,
    pt_px: f32,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if cell_w < 6.0 || cell_h < 6.0 {
        return Ok(());
    }
    let col = badge_color.unwrap_or(FORMULA_ERROR_BADGE_RED);
    let r = (cell_h * 0.28).clamp(4.0 * pt_px, 7.5 * pt_px);
    let cx = cell_x + cell_w - r - 2.5 * pt_px;
    let cy = cell_y + 0.5 * cell_h;
    if cx - r < cell_x {
        return Ok(());
    }

    let badge = RasterPath2D::circle_px(cx, cy, r);
    canvas.fill_path(
        &badge,
        FillRule::NonZero,
        &PaintShader::Solid(col),
        BlendMode::SrcOver,
        budget,
    )?;

    let stem_w = (r * 0.26).max(1.0);
    let stem = RasterPath2D::rounded_rect_px(
        cx - 0.5 * stem_w,
        cy - r * 0.55,
        stem_w,
        r * 0.68,
        stem_w * 0.4,
    );
    canvas.fill_path(
        &stem,
        FillRule::NonZero,
        &PaintShader::Solid(ColorRgba8::WHITE),
        BlendMode::SrcOver,
        budget,
    )?;
    let dot = RasterPath2D::circle_px(cx, cy + r * 0.42, (r * 0.16).max(0.8));
    canvas.fill_path(
        &dot,
        FillRule::NonZero,
        &PaintShader::Solid(ColorRgba8::WHITE),
        BlendMode::SrcOver,
        budget,
    )?;
    Ok(())
}

/// Renders an accounting-aligned currency cell with the currency symbol left-aligned and the
/// numeric value right-aligned inside the cell padding box.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_accounting_cell_parts(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    symbol: &str,
    amount: &str,
    cur_cx: f32,
    eff_cw: f32,
    pad_l: f32,
    right_inset: f32,
    baseline: f32,
    fsz: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    fg: ColorRgba8,
    q26_px: f32,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let _ = render_text_run_styled(
        canvas,
        page,
        symbol,
        cur_cx + pad_l,
        baseline,
        fsz,
        font_family,
        bold,
        italic,
        false,
        0.0,
        fg,
        cfg.force_procedural_glyphs,
        budget,
    )?;
    let amt_w = measure_text_run_styled_px(
        page,
        amount,
        0.0,
        fsz,
        font_family,
        bold,
        italic,
        false,
        0.0,
        q26_px,
        cfg.force_procedural_glyphs,
    );
    let amt_x = (cur_cx + eff_cw - right_inset - amt_w).max(cur_cx + pad_l + 6.0);
    let _ = render_text_run_styled(
        canvas,
        page,
        amount,
        amt_x,
        baseline,
        fsz,
        font_family,
        bold,
        italic,
        false,
        0.0,
        fg,
        cfg.force_procedural_glyphs,
        budget,
    )?;
    Ok(())
}

/// Renders a cell fill (solid, linear gradient, radial gradient, or image fill with fit mode & tint).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn render_raster_cell_fill(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    rect_px: RectF32,
    fill: &RasterCellFill,
    media_cache: &mut BTreeMap<String, RasterImage>,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if !rect_px.is_valid() || rect_px.width() < 0.5 || rect_px.height() < 0.5 {
        return Ok(());
    }
    let cell_path = RasterPath2D::rect_px(
        rect_px.min_x,
        rect_px.min_y,
        rect_px.width(),
        rect_px.height(),
    );
    match fill {
        RasterCellFill::Solid(c) => {
            if c.a > 0 {
                canvas.fill_path(
                    &cell_path,
                    FillRule::NonZero,
                    &PaintShader::Solid(*c),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }
        RasterCellFill::LinearGradient {
            angle_deg,
            stops,
            opacity,
        } => {
            let shader = PaintShader::linear_in_rect(rect_px, *angle_deg, stops, *opacity);
            canvas.fill_path(
                &cell_path,
                FillRule::NonZero,
                &shader,
                BlendMode::SrcOver,
                budget,
            )?;
        }
        RasterCellFill::RadialGradient {
            center_norm,
            radius_scale,
            stops,
            opacity,
        } => {
            let shader = PaintShader::radial_in_rect(
                rect_px,
                *center_norm,
                *center_norm,
                *radius_scale,
                stops,
                *opacity,
            );
            canvas.fill_path(
                &cell_path,
                FillRule::NonZero,
                &shader,
                BlendMode::SrcOver,
                budget,
            )?;
        }
        RasterCellFill::ImageFill {
            asset_name,
            technique,
            tint,
            fill_size_pt,
        } => {
            if let Some(img) = resolve_inline_or_raw_image(
                asset_name,
                None,
                &page.raw_media_assets,
                media_cache,
                budget,
            ) {
                let opts = ImageBlitOptions {
                    technique: *technique,
                    scale: 1.0,
                    fill_size_pt: *fill_size_pt,
                    tint: *tint,
                    blend_mode: BlendMode::SrcOver,
                };
                canvas.blit_rgba_image_full(img, rect_px, None, opts, 1.0, None, Some(budget))?;
            } else if let Some(t) = tint {
                if t.a > 0 {
                    canvas.fill_path(
                        &cell_path,
                        FillRule::NonZero,
                        &PaintShader::Solid(*t),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn build_star_5pt_px(cx: f32, cy: f32, outer_r: f32, inner_r: f32) -> RasterPath2D {
    let mut p = RasterPath2D::with_capacity(11);
    for i in 0..10 {
        let ang = -FRAC_PI_2 + (i as f32) * (TAU / 10.0);
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        let (sa, ca) = ang.sin_cos();
        let x = cx + ca * r;
        let y = cy + sa * r;
        if i == 0 {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    p.close();
    p
}

/// Renders a crisp vector control widget (`Checkbox`, `StarRating`, `Slider`, `Stepper`, `PopUpMenu`)
/// decoded from `TST.CellSpecArchive`.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn render_cell_control_widget(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    widget: &RasterCellControlWidget,
    rect_px: RectF32,
    pad_l: f32,
    pad_r: f32,
    fsz: f32,
    fg: ColorRgba8,
    pt_px: f32,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if !rect_px.is_valid() || rect_px.width() < 8.0 || rect_px.height() < 8.0 {
        return Ok(());
    }
    let accent = ColorRgba8::rgb(0, 122, 255);
    let border_col = ColorRgba8::rgb(148, 163, 184);
    let track_bg = ColorRgba8::rgb(226, 232, 240);

    match widget {
        RasterCellControlWidget::Checkbox { checked } => {
            let side = (rect_px.height() * 0.56).clamp(9.0 * pt_px, 14.0 * pt_px);
            let bx = rect_px.center().x - 0.5 * side;
            let by = rect_px.center().y - 0.5 * side;
            let box_p = RasterPath2D::rounded_rect_px(bx, by, side, side, 2.2 * pt_px);
            if *checked {
                canvas.fill_path(
                    &box_p,
                    FillRule::NonZero,
                    &PaintShader::Solid(accent),
                    BlendMode::SrcOver,
                    budget,
                )?;
                let mut check = RasterPath2D::with_capacity(3);
                check
                    .move_to(bx + side * 0.22, by + side * 0.54)
                    .line_to(bx + side * 0.43, by + side * 0.74)
                    .line_to(bx + side * 0.78, by + side * 0.28);
                let mut st = StrokeStylePx::solid((side * 0.16).max(1.2));
                st.cap = LineCap::Round;
                st.join = LineJoin::Round;
                canvas.stroke_path(
                    &check,
                    &st,
                    &PaintShader::Solid(ColorRgba8::WHITE),
                    BlendMode::SrcOver,
                    budget,
                )?;
            } else {
                canvas.fill_path(
                    &box_p,
                    FillRule::NonZero,
                    &PaintShader::Solid(ColorRgba8::WHITE),
                    BlendMode::SrcOver,
                    budget,
                )?;
                canvas.stroke_path(
                    &box_p,
                    &StrokeStylePx::solid((1.0 * pt_px).max(1.0)),
                    &PaintShader::Solid(border_col),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }
        RasterCellControlWidget::StarRating { rating, max_stars } => {
            let count = (*max_stars).clamp(1, 5) as usize;
            let avail_w = (rect_px.width() - pad_l - pad_r).max(10.0);
            let step = (avail_w / (count as f32)).min(rect_px.height() * 0.72);
            let outer_r = (step * 0.42).clamp(3.0, 9.0 * pt_px);
            let inner_r = outer_r * 0.44;
            let total_w = step * (count as f32);
            let start_x = rect_px.min_x + 0.5 * (rect_px.width() - total_w) + 0.5 * step;
            let cy = rect_px.center().y;
            let gold = ColorRgba8::rgb(245, 158, 11);
            let empty_fill = ColorRgba8::rgb(226, 232, 240);
            let filled_count = rating.round().clamp(0.0, count as f32) as usize;
            for i in 0..count {
                let cx = start_x + (i as f32) * step;
                let star = build_star_5pt_px(cx, cy, outer_r, inner_r);
                let col = if i < filled_count { gold } else { empty_fill };
                canvas.fill_path(
                    &star,
                    FillRule::NonZero,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }
        RasterCellControlWidget::Slider { fraction } => {
            let frac = fraction.clamp(0.0, 1.0);
            let track_x = rect_px.min_x + pad_l + 3.0 * pt_px;
            let track_w = (rect_px.width() - pad_l - pad_r - 6.0 * pt_px).max(8.0);
            let track_h = (3.0 * pt_px).max(2.0);
            let cy = rect_px.center().y;
            let track = RasterPath2D::rounded_rect_px(
                track_x,
                cy - 0.5 * track_h,
                track_w,
                track_h,
                0.5 * track_h,
            );
            canvas.fill_path(
                &track,
                FillRule::NonZero,
                &PaintShader::Solid(track_bg),
                BlendMode::SrcOver,
                budget,
            )?;
            let fill_w = (track_w * frac).max(0.0);
            if fill_w > 0.5 {
                let prog = RasterPath2D::rounded_rect_px(
                    track_x,
                    cy - 0.5 * track_h,
                    fill_w,
                    track_h,
                    0.5 * track_h,
                );
                canvas.fill_path(
                    &prog,
                    FillRule::NonZero,
                    &PaintShader::Solid(accent),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            let thumb_r = (4.5 * pt_px).min(rect_px.height() * 0.36).max(3.0);
            let thumb_x = track_x + track_w * frac;
            let thumb = RasterPath2D::circle_px(thumb_x, cy, thumb_r);
            canvas.fill_path(
                &thumb,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::WHITE),
                BlendMode::SrcOver,
                budget,
            )?;
            canvas.stroke_path(
                &thumb,
                &StrokeStylePx::solid((1.0 * pt_px).max(1.0)),
                &PaintShader::Solid(border_col),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        RasterCellControlWidget::Stepper { label } => {
            let pill_w = (12.0 * pt_px).min(rect_px.width() * 0.35).max(8.0);
            let pill_h = (rect_px.height() * 0.72).clamp(10.0, 18.0 * pt_px);
            let px0 = rect_px.max_x - pad_r - pill_w;
            let py0 = rect_px.center().y - 0.5 * pill_h;
            let pill = RasterPath2D::rounded_rect_px(px0, py0, pill_w, pill_h, 2.5 * pt_px);
            canvas.fill_path(
                &pill,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::rgb(248, 250, 252)),
                BlendMode::SrcOver,
                budget,
            )?;
            canvas.stroke_path(
                &pill,
                &StrokeStylePx::solid((0.8 * pt_px).max(0.8)),
                &PaintShader::Solid(border_col),
                BlendMode::SrcOver,
                budget,
            )?;
            let mid_y = py0 + 0.5 * pill_h;
            let mut div = RasterPath2D::with_capacity(2);
            div.move_to(px0, mid_y).line_to(px0 + pill_w, mid_y);
            canvas.stroke_path(
                &div,
                &StrokeStylePx::solid(0.75),
                &PaintShader::Solid(border_col),
                BlendMode::SrcOver,
                budget,
            )?;
            let cx = px0 + 0.5 * pill_w;
            let aw = pill_w * 0.24;
            let ah = pill_h * 0.14;
            let mut up = RasterPath2D::with_capacity(3);
            up.move_to(cx - aw, py0 + pill_h * 0.32)
                .line_to(cx, py0 + pill_h * 0.32 - ah)
                .line_to(cx + aw, py0 + pill_h * 0.32);
            let mut dn = RasterPath2D::with_capacity(3);
            dn.move_to(cx - aw, py0 + pill_h * 0.68)
                .line_to(cx, py0 + pill_h * 0.68 + ah)
                .line_to(cx + aw, py0 + pill_h * 0.68);
            let st = StrokeStylePx::solid((0.9 * pt_px).max(0.9));
            canvas.stroke_path(
                &up,
                &st,
                &PaintShader::Solid(ColorRgba8::SLATE_600),
                BlendMode::SrcOver,
                budget,
            )?;
            canvas.stroke_path(
                &dn,
                &st,
                &PaintShader::Solid(ColorRgba8::SLATE_600),
                BlendMode::SrcOver,
                budget,
            )?;
            if !label.trim().is_empty() {
                let baseline = snap_baseline_px(rect_px.center().y + 0.34 * fsz, fsz, pt_px);
                let _ = render_text_run_styled(
                    canvas,
                    page,
                    label,
                    rect_px.min_x + pad_l,
                    baseline,
                    fsz,
                    "HelveticaNeue",
                    false,
                    false,
                    false,
                    0.0,
                    fg,
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
            }
        }
        RasterCellControlWidget::PopUpMenu { label } => {
            let chev_w = (12.0 * pt_px).min(rect_px.width() * 0.32).max(8.0);
            let cx = rect_px.max_x - pad_r - 0.5 * chev_w;
            let cy = rect_px.center().y;
            let aw = chev_w * 0.28;
            let ah = aw * 0.72;
            let mut up = RasterPath2D::with_capacity(3);
            up.move_to(cx - aw, cy - ah * 0.5)
                .line_to(cx, cy - ah * 1.5)
                .line_to(cx + aw, cy - ah * 0.5);
            let mut dn = RasterPath2D::with_capacity(3);
            dn.move_to(cx - aw, cy + ah * 0.5)
                .line_to(cx, cy + ah * 1.5)
                .line_to(cx + aw, cy + ah * 0.5);
            let mut st = StrokeStylePx::solid((1.0 * pt_px).max(1.0));
            st.cap = LineCap::Round;
            st.join = LineJoin::Round;
            canvas.stroke_path(
                &up,
                &st,
                &PaintShader::Solid(ColorRgba8::SLATE_600),
                BlendMode::SrcOver,
                budget,
            )?;
            canvas.stroke_path(
                &dn,
                &st,
                &PaintShader::Solid(ColorRgba8::SLATE_600),
                BlendMode::SrcOver,
                budget,
            )?;
            if !label.trim().is_empty() {
                let baseline = snap_baseline_px(cy + 0.34 * fsz, fsz, pt_px);
                let _ = render_text_run_styled(
                    canvas,
                    page,
                    label,
                    rect_px.min_x + pad_l,
                    baseline,
                    fsz,
                    "HelveticaNeue",
                    false,
                    false,
                    false,
                    0.0,
                    fg,
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
            }
        }
    }
    Ok(())
}

/// Renders a table title bar (`TST.TableModelArchive` `f22`/`f30`/`f33`/`f37`) above a table,
/// returning the vertical height consumed in pixels (`0.0` when disabled or empty).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn render_table_title_bar(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    tbl: &PagesTable,
    x_px: f32,
    y_px: f32,
    table_w_px: f32,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<f32, RasterError> {
    if !tbl.ext.title_enabled || tbl.name.trim().is_empty() {
        return Ok(0.0);
    }
    let pt_px = canvas.pt_to_px();
    let q26_px = canvas.q26_to_px();
    let ts = tbl.ext.title_text_style.as_ref();
    let fsz_pt = ts
        .and_then(|s| s.font_size_pt)
        .filter(|s| s.is_finite() && *s > 4.0)
        .unwrap_or(11.0);
    let fsz_px = fsz_pt * pt_px;
    let h_pt = if tbl.ext.title_height_pt.is_finite() && tbl.ext.title_height_pt > 4.0 {
        tbl.ext.title_height_pt
    } else {
        (fsz_pt * 1.55).max(16.0)
    };
    let h_px = h_pt * pt_px;
    let family = ts
        .and_then(|s| s.font_family.as_deref())
        .filter(|f| !f.is_empty())
        .unwrap_or("HelveticaNeue");
    let bold = ts.and_then(|s| s.bold).unwrap_or(true);
    let italic = ts.and_then(|s| s.italic).unwrap_or(false);
    let fg = ts
        .and_then(|s| s.fg_rgba)
        .map(rgba_u32_to_color)
        .unwrap_or(ColorRgba8::SLATE_900);
    let align = ts.and_then(|s| s.align).unwrap_or(CellAlign::Auto);

    let clip = IntRectPx::new(
        x_px.floor() as i32,
        y_px.floor() as i32,
        (x_px + table_w_px).ceil() as i32,
        (y_px + h_px).ceil() as i32,
    );
    canvas.push_clip_rect(clip);
    if tbl.ext.title_border_enabled {
        let border = RasterPath2D::rect_px(x_px, y_px, table_w_px, h_px);
        canvas.stroke_path(
            &border,
            &StrokeStylePx::solid((0.75 * pt_px).max(0.75)),
            &PaintShader::Solid(ColorRgba8::rgb(148, 163, 184)),
            BlendMode::SrcOver,
            budget,
        )?;
    }
    let w_px = measure_text_run_styled_px(
        page,
        &tbl.name,
        0.0,
        fsz_px,
        family,
        bold,
        italic,
        false,
        0.0,
        q26_px,
        cfg.force_procedural_glyphs,
    );
    let tx = match align {
        CellAlign::Center => x_px + 0.5 * (table_w_px - w_px).max(0.0),
        CellAlign::Right => x_px + (table_w_px - w_px - 4.0 * pt_px).max(0.0),
        CellAlign::Auto => x_px + 2.0 * pt_px,
    };
    let baseline = snap_baseline_px(y_px + 0.5 * h_px + 0.34 * fsz_px, fsz_px, pt_px);
    let _ = render_text_run_styled(
        canvas,
        page,
        &tbl.name,
        tx,
        baseline,
        fsz_px,
        family,
        bold,
        italic,
        false,
        0.0,
        fg,
        cfg.force_procedural_glyphs,
        budget,
    )?;
    canvas.pop_clip_rect();
    Ok(h_px)
}

/// Renders a full [`PagesTable`] directly into a `RasterCanvas` with table title, conditional
/// styles (`override_fg_rgba`/bg/bold/italic), red `!` formula error badges, accounting split
/// alignment, vector `TST.CellSpecArchive` controls, cell padding, and per-cell clipping.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn render_pages_table_direct(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    tbl: &PagesTable,
    x_pt: f32,
    y_pt: f32,
    cell_fills: &BTreeMap<(u32, u32), RasterCellFill>,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    budget.validate()?;
    budget.check_table_cells(tbl.rows, tbl.cols)?;
    if tbl.rows == 0 || tbl.cols == 0 {
        return Ok(());
    }
    let pt_px = canvas.pt_to_px();
    let q26_px = canvas.q26_to_px();
    let tx = x_pt * pt_px;
    let mut ty = y_pt * pt_px;

    let col_px: Vec<f32> = (0..tbl.cols as usize)
        .map(|ci| tbl.col_widths_pt.get(ci).copied().unwrap_or(96.0).max(8.0) * pt_px)
        .collect();
    let table_w_px: f32 = col_px.iter().copied().sum();
    let title_h = render_table_title_bar(canvas, page, tbl, tx, ty, table_w_px, cfg, budget)?;
    ty += title_h;

    let mut col_x = Vec::with_capacity(col_px.len() + 1);
    let mut ax = tx;
    for &cw in &col_px {
        col_x.push(ax);
        ax += cw;
    }
    col_x.push(ax);

    let mut row_y = Vec::with_capacity(tbl.rows as usize + 1);
    let mut ay = ty;
    for r in 0..tbl.rows as usize {
        row_y.push(ay);
        let rh = tbl
            .ext
            .row_heights_pt
            .get(r)
            .copied()
            .unwrap_or(tbl.default_row_height_pt)
            .max(12.0)
            * pt_px;
        ay += rh;
    }
    row_y.push(ay);

    for r in 0..tbl.rows {
        for c in 0..tbl.cols {
            let vis = tbl.resolved_cell_visual(r, c);
            let disp = tbl.format_and_evaluate_cell(r, c, None, budget)?;
            let rs = (vis.row_span.max(1) as usize).min((tbl.rows - r) as usize);
            let cs = (vis.col_span.max(1) as usize).min((tbl.cols - c) as usize);
            let rx0 = col_x[c as usize];
            let ry0 = row_y[r as usize];
            let rw = col_x[c as usize + cs] - rx0;
            let rh = row_y[r as usize + rs] - ry0;
            let cell_rect = RectF32::from_xywh(rx0, ry0, rw, rh);
            let clip_rect = IntRectPx::new(
                rx0.floor() as i32,
                ry0.floor() as i32,
                (rx0 + rw).ceil() as i32,
                (ry0 + rh).ceil() as i32,
            );
            canvas.push_clip_rect(clip_rect);

            if let Some(custom_fill) = cell_fills.get(&(r, c)) {
                render_raster_cell_fill(canvas, page, cell_rect, custom_fill, media_cache, budget)?;
            } else if let Some(bg_u32) = disp.override_bg_rgba.or(vis.bg_rgba) {
                render_raster_cell_fill(
                    canvas,
                    page,
                    cell_rect,
                    &RasterCellFill::Solid(rgba_u32_to_color(bg_u32)),
                    media_cache,
                    budget,
                )?;
            }

            let border_p = RasterPath2D::rect_px(rx0, ry0, rw, rh);
            canvas.stroke_path(
                &border_p,
                &StrokeStylePx::solid((0.5 * pt_px).max(0.5)),
                &PaintShader::Solid(ColorRgba8::rgb(196, 196, 196)),
                BlendMode::SrcOver,
                budget,
            )?;

            let pad_l = vis.padding_pt[0] * pt_px;
            let pad_t = vis.padding_pt[1] * pt_px;
            let pad_r = vis.padding_pt[2] * pt_px;
            let pad_b = vis.padding_pt[3] * pt_px;
            let fsz = (vis.font_size_pt * pt_px).clamp(4.0, 128.0);
            let bold = disp.override_bold.unwrap_or(vis.bold);
            let italic = disp.override_italic.unwrap_or(vis.italic);
            let fg = disp
                .override_fg_rgba
                .or(vis.fg_rgba)
                .map(rgba_u32_to_color)
                .unwrap_or(ColorRgba8::BLACK);
            let fam = if vis.font_family.is_empty() {
                "HelveticaNeue"
            } else {
                vis.font_family.as_str()
            };

            let mut drew_widget = false;
            if let Some(ctrl) = &vis.cell_control {
                let raw_val = &tbl.get_cell(r, c).value;
                let num_val = match raw_val {
                    CellValue::Number(n) => *n,
                    CellValue::Bool(b) => {
                        if *b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    _ => disp.text.trim().parse::<f64>().unwrap_or(0.0),
                };
                let widget = match ctrl.interaction_type {
                    8 => Some(RasterCellControlWidget::Checkbox {
                        checked: matches!(raw_val, CellValue::Bool(true)) || num_val > 0.5,
                    }),
                    6 => Some(RasterCellControlWidget::StarRating {
                        rating: num_val as f32,
                        max_stars: 5,
                    }),
                    5 => Some(RasterCellControlWidget::Slider {
                        fraction: ctrl.normalized_fraction(num_val).unwrap_or(0.5),
                    }),
                    4 => Some(RasterCellControlWidget::Stepper {
                        label: disp.text.clone(),
                    }),
                    7 => Some(RasterCellControlWidget::PopUpMenu {
                        label: disp.text.clone(),
                    }),
                    _ => None,
                };
                if let Some(w) = widget {
                    render_cell_control_widget(
                        canvas, page, &w, cell_rect, pad_l, pad_r, fsz, fg, pt_px, cfg, budget,
                    )?;
                    drew_widget = true;
                }
            }

            if !drew_widget {
                let base_y = match vis.vert_align {
                    BncVertAlign::Top => ry0 + pad_t + 0.9 * fsz,
                    BncVertAlign::Bottom => (ry0 + rh - pad_b - 0.2 * fsz).max(ry0 + 0.9 * fsz),
                    BncVertAlign::Middle => ry0 + 0.5 * rh + 0.34 * fsz,
                };
                let baseline = snap_baseline_px(base_y, fsz, pt_px);
                if let Some((sym, amt)) = &disp.accounting_parts {
                    render_accounting_cell_parts(
                        canvas, page, sym, amt, rx0, rw, pad_l, pad_r, baseline, fsz, fam, bold,
                        italic, fg, q26_px, cfg, budget,
                    )?;
                } else if !disp.text.trim().is_empty() {
                    let tw = measure_text_run_styled_px(
                        page,
                        &disp.text,
                        0.0,
                        fsz,
                        fam,
                        bold,
                        italic,
                        false,
                        0.0,
                        q26_px,
                        cfg.force_procedural_glyphs,
                    );
                    let tx_pos = match vis.align {
                        CellAlign::Right => (rx0 + rw - pad_r - tw).max(rx0 + pad_l),
                        CellAlign::Center => (rx0 + 0.5 * (rw - tw)).max(rx0 + pad_l),
                        CellAlign::Auto => rx0 + pad_l,
                    };
                    let _ = render_text_run_styled(
                        canvas,
                        page,
                        &disp.text,
                        tx_pos,
                        baseline,
                        fsz,
                        fam,
                        bold,
                        italic,
                        false,
                        0.0,
                        fg,
                        cfg.force_procedural_glyphs,
                        budget,
                    )?;
                }
            }

            if vis.has_formula_error_badge || disp.is_formula_error {
                render_formula_error_badge(
                    canvas,
                    rx0,
                    ry0,
                    rw,
                    rh,
                    disp.error_badge_rgba.map(rgba_u32_to_color),
                    pt_px,
                    budget,
                )?;
            }

            canvas.pop_clip_rect();
        }
    }
    Ok(())
}
