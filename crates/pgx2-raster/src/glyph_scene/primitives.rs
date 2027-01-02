#![forbid(unsafe_code)]

//! Page primitive, table, drawable, shape, and Bezier path rasterization.

use crate::paint_blend::{BlendMode, ImageBlitOptions, PaintShader, RasterCanvas, StrokeStylePx};
use crate::subpixel_edge::{IntRectPx, RasterError, RasterPath2D};
use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, SecurityBudget};
use pgx2_drawable::{
    parse_svg_subset, solve_connector_route_with_line_ends, ArrowheadKind, BezierPath, ColorRgba8,
    DrawableContent, DrawableFill, DrawableGraphicStyle, DrawableNode, DrawableStroke,
    DrawableTransformSpec, DropShadowSpec, ExtendedBlendMode, FillRule, GradientStop,
    ImageFillTechnique, LineCap, LineJoin, RectF32,
};
use pgx2_image::{decode_base64, RasterImage};
use pgx2_layout::{
    BncVertAlign, BorderLineStyle, PagePrimitive, PageScene, RenderedTableCell, RenderedTableRow,
    TableCellBorderEdge, TableCellInlineImageLayout, TableCellMaskVerbQ26,
    TableCellRichParagraphLayout, TableCellVisualStyle,
};
use pgx2_model::{CellAlign, MasterBorderOrnament, TextCapitalization, TocLeaderKind};
use pgx2_shaping::{layout_vertical_paragraph, VerticalLayoutParams};
use std::collections::BTreeMap;

use super::drawable_ext::{
    apply_raw_image_adjustments, build_drawable_fill_shader, cache_adjusted_image,
    compute_drawable_subtree_bounds_px, image_adjustments_cache_key,
    prepare_and_render_open_line_ends, rect_f32_to_int_clipped, render_arrowhead_marker,
    render_drawable_caption_meta, render_movie_poster_placeholder, render_shape_rich_text,
};
use super::svg_parity::rasterize_svg_group_fragment;
use super::table_widgets::{
    detect_control_widget_from_display, is_formula_error_display, render_accounting_cell_parts,
    render_cell_control_widget, render_formula_error_badge, split_accounting_tab,
};
use super::text_render::{
    estimate_text_width_px, measure_text_run_styled_px, render_plain_text_run,
    render_positioned_line, render_text_run_styled, snap_baseline_px, wrap_cell_text_measured_px,
};
use super::tiles::{parse_css_color, RasterConfig, SpatialPageTileBuckets};

pub fn render_page_into_canvas(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    budget.validate()?;
    let mut media_cache: BTreeMap<String, RasterImage> = BTreeMap::new();
    render_page_filtered_into_canvas(
        canvas,
        page,
        None,
        None,
        None,
        &mut media_cache,
        cfg,
        budget,
    )
}

pub(super) fn render_page_tile_bucket_into_canvas(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    buckets: &SpatialPageTileBuckets,
    tile_idx: usize,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let under = buckets
        .under_prim_buckets
        .get(tile_idx)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let lines = buckets
        .line_buckets
        .get(tile_idx)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let over = buckets
        .over_prim_buckets
        .get(tile_idx)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    render_page_filtered_into_canvas(
        canvas,
        page,
        Some(under),
        Some(lines),
        Some(over),
        media_cache,
        cfg,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_page_filtered_into_canvas(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    under_indices: Option<&[usize]>,
    line_indices: Option<&[usize]>,
    over_indices: Option<&[usize]>,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let q26_px = canvas.q26_to_px();
    let pt_px = canvas.pt_to_px();
    let pw_px = canvas.width as f32;
    let ph_px = canvas.height as f32;
    let left_px = (page.left_margin.0 as f32) * q26_px;
    let right_px = pw_px - (page.right_margin.0 as f32) * q26_px;

    if let Some(mi) = &page.master_info {
        if let (Some(top_h), Some(bot_h)) =
            (&mi.backdrop.fill_top_hex, &mi.backdrop.fill_bottom_hex)
        {
            let c0 = parse_css_color(top_h, cfg.paper_background);
            let c1 = parse_css_color(bot_h, cfg.paper_background);
            if c0 != c1 {
                let page_rect = RectF32::from_xywh(0.0, 0.0, pw_px, ph_px);
                let stops = [GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)];
                let shader = PaintShader::linear_in_rect(page_rect, 90.0, &stops, 1.0);
                let bg_path = RasterPath2D::rect_px(0.0, 0.0, pw_px, ph_px);
                canvas.fill_path(
                    &bg_path,
                    FillRule::NonZero,
                    &shader,
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }

        if !mi.backdrop.is_empty() {
            render_master_ornaments(canvas, page, &mi.backdrop, budget)?;
        }

        if let Some(hb) = &mi.header_band {
            for hl in &hb.lines {
                render_positioned_line(canvas, page, hl, cfg, budget)?;
            }
            if let Some(ry) = hb.rule_y {
                let y = (ry.0 as f32) * q26_px;
                let sw = ((hb.rule_thickness.0 as f32) * q26_px).max(0.8);
                let col = parse_css_color(&hb.rule_color_hex, ColorRgba8::rgb(203, 213, 225));
                draw_line_px(canvas, left_px, y, right_px, y, sw, col, budget)?;
            }
        }
    } else if !page.header_resolved.is_empty() {
        let hy = (page.header_y.0 as f32) * q26_px;
        render_plain_text_run(
            canvas,
            page,
            &page.header_resolved,
            left_px,
            hy,
            9.0 * pt_px,
            false,
            false,
            ColorRgba8::rgb(101, 109, 118),
            cfg.force_procedural_glyphs,
            budget,
        )?;
        draw_line_px(
            canvas,
            left_px,
            hy + 6.0 * pt_px,
            right_px,
            hy + 6.0 * pt_px,
            1.0,
            ColorRgba8::rgb(216, 222, 228),
            budget,
        )?;
    }

    let all_prims: Vec<usize>;
    let under_list: &[usize] = match under_indices {
        Some(s) => s,
        None => {
            all_prims = (0..page.primitives.len()).collect();
            &all_prims
        }
    };
    for &p_i in under_list {
        let prim = &page.primitives[p_i];
        match prim {
            PagePrimitive::CalloutBox {
                x,
                y,
                width,
                height,
            } => {
                let bx = (x.0 as f32) * q26_px;
                let by = (y.0 as f32) * q26_px;
                let bw = (width.0 as f32) * q26_px;
                let bh = (height.0 as f32) * q26_px;
                let box_p = RasterPath2D::rounded_rect_px(bx, by, bw, bh, 4.0 * pt_px);
                canvas.fill_path(
                    &box_p,
                    FillRule::NonZero,
                    &PaintShader::Solid(ColorRgba8::rgb(244, 247, 251)),
                    BlendMode::SrcOver,
                    budget,
                )?;
                canvas.stroke_path(
                    &box_p,
                    &StrokeStylePx::solid(1.0 * pt_px),
                    &PaintShader::Solid(ColorRgba8::rgb(216, 226, 239)),
                    BlendMode::SrcOver,
                    budget,
                )?;
                let bar = RasterPath2D::rounded_rect_px(bx, by, (4.0 * pt_px).max(3.0), bh, 2.0);
                canvas.fill_path(
                    &bar,
                    FillRule::NonZero,
                    &PaintShader::Solid(ColorRgba8::rgb(30, 58, 95)),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            PagePrimitive::ColumnRule { x, y_top, y_bottom } => {
                let rx = (x.0 as f32) * q26_px;
                let ry1 = (y_top.0 as f32) * q26_px;
                let ry2 = (y_bottom.0 as f32) * q26_px;
                if ry2 > ry1 {
                    draw_line_px(
                        canvas,
                        rx,
                        ry1,
                        rx,
                        ry2,
                        1.0 * pt_px,
                        ColorRgba8::rgb(203, 213, 225),
                        budget,
                    )?;
                }
            }
            PagePrimitive::TableSlice {
                x,
                y,
                col_widths,
                rows,
            } => {
                render_table_slice(
                    canvas,
                    page,
                    *x,
                    *y,
                    col_widths,
                    rows,
                    cfg,
                    media_cache,
                    budget,
                )?;
            }
            PagePrimitive::ImageBox {
                x,
                y,
                width,
                height,
                label,
                data_uri,
            } => {
                let ix = (x.0 as f32) * q26_px;
                let iy = (y.0 as f32) * q26_px;
                let iw = ((width.0 as f32) * q26_px).max(2.0);
                let ih = ((height.0 as f32) * q26_px).max(2.0);
                let dst = RectF32::from_xywh(ix, iy, iw, ih);
                let decoded_opt = resolve_inline_or_raw_image(
                    label,
                    data_uri.as_deref(),
                    &page.raw_media_assets,
                    media_cache,
                    budget,
                );
                if let Some(img) = decoded_opt {
                    canvas.blit_rgba_image(img, dst, None, ImageFillTechnique::Stretch, 1.0, None);
                } else {
                    let p = RasterPath2D::rounded_rect_px(ix, iy, iw, ih, 4.0 * pt_px);
                    canvas.fill_path(
                        &p,
                        FillRule::NonZero,
                        &PaintShader::Solid(ColorRgba8::rgb(238, 242, 247)),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                    canvas.stroke_path(
                        &p,
                        &StrokeStylePx::solid(1.0 * pt_px),
                        &PaintShader::Solid(ColorRgba8::rgb(148, 163, 184)),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                }
            }
            PagePrimitive::FootnoteSeparator { x, y, width } => {
                let sx = (x.0 as f32) * q26_px;
                let sy = (y.0 as f32) * q26_px;
                let sw = (width.0 as f32) * q26_px;
                draw_line_px(
                    canvas,
                    sx,
                    sy,
                    sx + sw,
                    sy,
                    0.75 * pt_px,
                    ColorRgba8::rgb(130, 130, 130),
                    budget,
                )?;
            }
            PagePrimitive::HorizontalRule {
                x,
                y,
                width,
                thickness,
                color_hex,
            } => {
                let sx = (x.0 as f32) * q26_px;
                let sy = (y.0 as f32) * q26_px;
                let sw = (width.0 as f32) * q26_px;
                let st = ((thickness.0 as f32) * q26_px).max(0.75);
                let col = parse_css_color(color_hex, ColorRgba8::rgb(110, 110, 110));
                draw_line_px(canvas, sx, sy, sx + sw, sy, st, col, budget)?;
            }
            PagePrimitive::VerticalTextFlow {
                text,
                font_size,
                top_margin,
                bottom_margin,
                mode,
            } => {
                if let Some(face) = &page.shaping_face {
                    let q_size = Q26Pt(font_size.0);
                    let col_w = Q26Pt((q_size.0 * 15) / 10);
                    let col_gap = Q26Pt((q_size.0 * 7) / 10);
                    let start_x = if *mode == pgx2_shaping::WritingMode::VerticalRl {
                        Q26Pt(page.width.0 - page.right_margin.0 - (col_w.0 / 2))
                    } else {
                        Q26Pt(page.left_margin.0 + (col_w.0 / 2))
                    };
                    let max_h =
                        Q26Pt((page.height.0 - top_margin.0 - bottom_margin.0).max(q_size.0 * 4));
                    let vres = layout_vertical_paragraph(
                        text,
                        0,
                        face,
                        None,
                        &VerticalLayoutParams {
                            mode: *mode,
                            font_size: q_size,
                            start_x,
                            top_y: Q26Pt(top_margin.0),
                            max_column_height: max_h,
                            column_width: col_w,
                            column_gap: col_gap,
                            enable_tate_chu_yoko_2digit: true,
                        },
                    );
                    let shader = PaintShader::Solid(ColorRgba8::rgb(31, 35, 40));
                    for col in &vres.columns {
                        for vg in &col.glyphs {
                            let half_adv = face.glyph_advance_q26(vg.glyph_id, q_size).0 / 2;
                            if let Ok(outline) = face.extract_scaled_outline(
                                vg.glyph_id,
                                q_size,
                                PointQ26::new(Q26Pt(vg.center_x.0 - half_adv), vg.baseline_y),
                                false,
                            ) {
                                let gp =
                                    RasterPath2D::from_glyph_outline_px(&outline, q26_px, 0.0, 0.0);
                                canvas.fill_text_path(
                                    &gp,
                                    FillRule::NonZero,
                                    &shader,
                                    BlendMode::SrcOver,
                                    0.0,
                                    budget,
                                )?;
                            }
                        }
                    }
                }
            }
            PagePrimitive::TocBlockSlice(toc_slice) => {
                if let Some(hl) = &toc_slice.heading_line {
                    render_positioned_line(canvas, page, hl, cfg, budget)?;
                }
                for ent in &toc_slice.entries {
                    render_positioned_line(canvas, page, &ent.title_line, cfg, budget)?;
                    render_toc_leader(
                        canvas,
                        ent.leader_kind,
                        (ent.leader_x0.0 as f32) * q26_px,
                        (ent.leader_x1.0 as f32) * q26_px,
                        (ent.leader_baseline_y.0 as f32) * q26_px,
                        (ent.leader_font_size.0 as f32) * q26_px,
                        parse_css_color(&ent.leader_color_hex, ColorRgba8::rgb(148, 163, 184)),
                        budget,
                    )?;
                    if let Some(nl) = &ent.number_line {
                        render_positioned_line(canvas, page, nl, cfg, budget)?;
                    }
                }
            }
            PagePrimitive::VectorChartBox {
                x, y, svg_group_pt, ..
            }
            | PagePrimitive::EquationBox {
                x, y, svg_group_pt, ..
            } => {
                let ox_px = (x.0 as f32) * q26_px;
                let oy_px = (y.0 as f32) * q26_px;
                rasterize_svg_group_fragment(
                    canvas,
                    page,
                    svg_group_pt,
                    ox_px,
                    oy_px,
                    pt_px,
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
            }
            PagePrimitive::FloatingShapeBox { .. } | PagePrimitive::LinkedTextFrameBox(_) => {}
            _ => {}
        }
    }

    match line_indices {
        Some(l_idxs) => {
            for &li in l_idxs {
                render_positioned_line(canvas, page, &page.lines[li], cfg, budget)?;
            }
        }
        None => {
            for line in &page.lines {
                render_positioned_line(canvas, page, line, cfg, budget)?;
            }
        }
    }

    let all_over: Vec<usize>;
    let over_list: &[usize] = match over_indices {
        Some(s) => s,
        None => {
            all_over = (0..page.primitives.len()).collect();
            &all_over
        }
    };
    for &o_i in over_list {
        let prim = &page.primitives[o_i];
        match prim {
            PagePrimitive::FloatingShapeBox {
                x,
                y,
                width,
                height,
                corner_radius,
                fill_hex,
                stroke_hex,
                stroke_width,
                has_shadow,
                bezier_path,
                tail_arrow,
                lines,
                ..
            } => {
                let fx = (x.0 as f32) * q26_px;
                let fy = (y.0 as f32) * q26_px;
                let raw_fw = (width.0 as f32) * q26_px;
                let raw_fh = (height.0 as f32) * q26_px;
                let fw = raw_fw.max(4.0);
                let fh = raw_fh.max(4.0);
                let rx = ((corner_radius.0 as f32) * q26_px).max(0.0);
                let parsed_custom = bezier_path
                    .as_deref()
                    .and_then(|bp| parse_pages_bezier_to_raster_path(bp, fx, fy, pt_px));
                let is_horiz_rule = parsed_custom.is_none()
                    && lines.is_empty()
                    && height.0 <= pgx2_layout::FpPt::from_f32(1.5).0
                    && width.0 > pgx2_layout::FpPt::from_f32(4.0).0;
                let is_vert_rule = parsed_custom.is_none()
                    && lines.is_empty()
                    && width.0 <= pgx2_layout::FpPt::from_f32(1.5).0
                    && height.0 > pgx2_layout::FpPt::from_f32(4.0).0;
                let (shape_path, is_open_path, tail_seg) = match parsed_custom {
                    Some((p, open, seg)) => (p, open, seg),
                    None if is_horiz_rule => {
                        let cy = fy + raw_fh * 0.5;
                        let mut lp = RasterPath2D::new();
                        lp.move_to(fx, cy).line_to(fx + raw_fw, cy);
                        (lp, true, Some((fx, cy, fx + raw_fw, cy)))
                    }
                    None if is_vert_rule => {
                        let cx = fx + raw_fw * 0.5;
                        let mut lp = RasterPath2D::new();
                        lp.move_to(cx, fy).line_to(cx, fy + raw_fh);
                        (lp, true, Some((cx, fy, cx, fy + raw_fh)))
                    }
                    None => (
                        RasterPath2D::rounded_rect_px(fx, fy, fw, fh, rx),
                        false,
                        None,
                    ),
                };

                let shape_style = build_floating_shape_graphic_style(
                    fill_hex.as_deref(),
                    stroke_hex.as_deref(),
                    ((stroke_width.0 as f32) / (pgx2_layout::FpPt::SCALE as f32)).max(0.0),
                    *has_shadow,
                );
                let bounds_px = shape_path.control_bounds_px();

                if !is_open_path {
                    if let Some(sh) = &shape_style.shadow {
                        canvas.draw_shadow_with_details(
                            &shape_path,
                            FillRule::NonZero,
                            sh,
                            None,
                            shape_style.opacity,
                            budget,
                        )?;
                    }
                    if let Some(shader) = PaintShader::from_drawable_fill(
                        &shape_style.fill,
                        bounds_px,
                        shape_style.opacity,
                    ) {
                        canvas.fill_path(
                            &shape_path,
                            FillRule::NonZero,
                            &shader,
                            BlendMode::SrcOver,
                            budget,
                        )?;
                    }
                }
                if let Some(st) = &shape_style.stroke {
                    let sc = st.color;
                    let sw = (st.width_pt * pt_px).max(1.0);
                    if sc.a > 0 && sw > 0.0 {
                        let head_len = (9.0 * pt_px).max(sw * 4.2);
                        let mut stroke_target = shape_path.clone();
                        if *tail_arrow && is_open_path {
                            if let Some((x0, y0, x1, y1)) = tail_seg {
                                let dx = x0 - x1;
                                let dy = y0 - y1;
                                let len = (dx * dx + dy * dy).sqrt();
                                if len > head_len * 0.75 {
                                    let ux = dx / len;
                                    let uy = dy / len;
                                    let trim = head_len * 0.60;
                                    if let Some(crate::subpixel_edge::RasterVerbPx::MoveTo(
                                        mx,
                                        my,
                                    )) = stroke_target.verbs.first_mut()
                                    {
                                        if (*mx - x0).abs() <= 0.5 && (*my - y0).abs() <= 0.5 {
                                            *mx -= ux * trim;
                                            *my -= uy * trim;
                                        }
                                    }
                                }
                            }
                        }
                        let mut s_px = StrokeStylePx::from_drawable_stroke(st, pt_px);
                        s_px.width_px = sw;
                        canvas.stroke_path(
                            &stroke_target,
                            &s_px,
                            &PaintShader::Solid(sc),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                        if *tail_arrow {
                            if let Some((x0, y0, x1, y1)) = tail_seg {
                                let dx = x0 - x1;
                                let dy = y0 - y1;
                                let len = (dx * dx + dy * dy).sqrt();
                                if len > 1e-3 {
                                    let ux = dx / len;
                                    let uy = dy / len;
                                    let px = -uy;
                                    let py = ux;
                                    let head_half_w = head_len * 0.44;
                                    let base_x = x0 - ux * head_len;
                                    let base_y = y0 - uy * head_len;
                                    let mut arrow = RasterPath2D::new();
                                    arrow.move_to(x0, y0);
                                    arrow.line_to(
                                        base_x + px * head_half_w,
                                        base_y + py * head_half_w,
                                    );
                                    arrow.line_to(
                                        base_x - px * head_half_w,
                                        base_y - py * head_half_w,
                                    );
                                    arrow.close();
                                    canvas.fill_path(
                                        &arrow,
                                        FillRule::NonZero,
                                        &PaintShader::Solid(sc),
                                        BlendMode::SrcOver,
                                        budget,
                                    )?;
                                }
                            }
                        }
                    }
                }
                for fline in lines {
                    render_positioned_line(canvas, page, fline, cfg, budget)?;
                }
            }
            PagePrimitive::LinkedTextFrameBox(lf) => {
                let fx = (lf.x.0 as f32) * q26_px;
                let fy = (lf.y.0 as f32) * q26_px;
                let fw = ((lf.width.0 as f32) * q26_px).max(4.0);
                let fh = ((lf.height.0 as f32) * q26_px).max(4.0);
                let rx = ((lf.corner_radius.0 as f32) * q26_px).max(0.0);
                let fpath = RasterPath2D::rounded_rect_px(fx, fy, fw, fh, rx);

                if let Some(fh_str) = &lf.fill_hex {
                    let c = parse_css_color(fh_str, ColorRgba8::TRANSPARENT);
                    if c.a > 0 {
                        canvas.fill_path(
                            &fpath,
                            FillRule::NonZero,
                            &PaintShader::Solid(c),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                    }
                }
                if let Some(sh_str) = &lf.stroke_hex {
                    let sc = parse_css_color(sh_str, ColorRgba8::TRANSPARENT);
                    let sw = ((lf.stroke_width.0 as f32) * q26_px).max(0.85);
                    if sc.a > 0 {
                        canvas.stroke_path(
                            &fpath,
                            &StrokeStylePx::solid(sw),
                            &PaintShader::Solid(sc),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                    }
                }
                for &(cx, cy1, cy2) in &lf.column_rules {
                    let rx_col = (cx.0 as f32) * q26_px;
                    let ry1 = (cy1.0 as f32) * q26_px;
                    let ry2 = (cy2.0 as f32) * q26_px;
                    if ry2 > ry1 {
                        draw_line_px(
                            canvas,
                            rx_col,
                            ry1,
                            rx_col,
                            ry2,
                            1.0 * pt_px,
                            ColorRgba8::rgb(203, 213, 225),
                            budget,
                        )?;
                    }
                }
                for fline in &lf.lines {
                    render_positioned_line(canvas, page, fline, cfg, budget)?;
                }
                let badge_c = parse_css_color(&lf.badge_hex, ColorRgba8::PAGES_BLUE);
                let badge = RasterPath2D::circle_px(fx + 10.0 * pt_px, fy, 5.0 * pt_px);
                canvas.fill_path(
                    &badge,
                    FillRule::NonZero,
                    &PaintShader::Solid(badge_c),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            _ => {}
        }
    }

    if !page.drawable_scene.nodes.is_empty() {
        let p_idx = page.page_number.saturating_sub(1) as u32;
        let frames = page.drawable_scene.page_frame_lookup(p_idx);
        for dnode in page.drawable_scene.page_nodes_sorted(p_idx) {
            render_drawable_node(
                canvas,
                page,
                dnode,
                Affine2DQ26::IDENTITY,
                1.0,
                &frames,
                media_cache,
                cfg,
                budget,
                0,
            )?;
        }
    }

    if let Some(mi) = &page.master_info {
        if let Some(fb) = &mi.footer_band {
            if let Some(ry) = fb.rule_y {
                let y = (ry.0 as f32) * q26_px;
                let sw = ((fb.rule_thickness.0 as f32) * q26_px).max(0.8);
                let col = parse_css_color(&fb.rule_color_hex, ColorRgba8::rgb(203, 213, 225));
                draw_line_px(canvas, left_px, y, right_px, y, sw, col, budget)?;
            }
            for fl in &fb.lines {
                render_positioned_line(canvas, page, fl, cfg, budget)?;
            }
        }
    } else if !page.footer_resolved.is_empty() {
        let fy = (page.footer_y.0 as f32) * q26_px;
        draw_line_px(
            canvas,
            left_px,
            fy - 14.0 * pt_px,
            right_px,
            fy - 14.0 * pt_px,
            1.0,
            ColorRgba8::rgb(216, 222, 228),
            budget,
        )?;
        let fsz = 9.0 * pt_px;
        let est = measure_text_run_styled_px(
            page,
            &page.footer_resolved,
            0.0,
            fsz,
            "HelveticaNeue",
            false,
            false,
            false,
            0.0,
            q26_px,
            cfg.force_procedural_glyphs,
        );
        render_plain_text_run(
            canvas,
            page,
            &page.footer_resolved,
            (right_px - est).max(left_px),
            fy,
            fsz,
            false,
            false,
            ColorRgba8::rgb(101, 109, 118),
            cfg.force_procedural_glyphs,
            budget,
        )?;
    }

    Ok(())
}

fn build_floating_shape_graphic_style(
    fill_hex: Option<&str>,
    stroke_hex: Option<&str>,
    stroke_width_pt: f32,
    has_shadow: bool,
) -> DrawableGraphicStyle {
    let fill = fill_hex
        .map(|h| parse_css_color(h, ColorRgba8::TRANSPARENT))
        .filter(|c| c.a > 0)
        .map(DrawableFill::Solid)
        .unwrap_or(DrawableFill::None);
    let stroke = stroke_hex
        .map(|h| parse_css_color(h, ColorRgba8::TRANSPARENT))
        .filter(|c| c.a > 0)
        .map(|c| DrawableStroke::solid(c, stroke_width_pt.max(0.5)));
    let shadow = has_shadow.then_some(DropShadowSpec {
        color: ColorRgba8::rgba(15, 23, 42, 72),
        angle_deg: 280.0,
        offset_pt: 3.0,
        blur_radius_pt: 5.0,
        opacity: 0.20,
    });
    DrawableGraphicStyle {
        fill,
        stroke,
        opacity: 1.0,
        shadow,
        reflection: None,
        text_inset_ltrb_pt: [0.0; 4],
    }
}

#[allow(clippy::too_many_arguments)]
fn render_vector_shape_core(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    node: &DrawableNode,
    path_source: &pgx2_drawable::VectorPathSource,
    text_caption: &str,
    parent_xf: Affine2DQ26,
    world_xf: Affine2DQ26,
    eff_opacity: f32,
    blend_mode: BlendMode,
    include_shadow: bool,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let pt_px = canvas.pt_to_px();
    let (local_path, fill_rule) = path_source.resolve_local_path(node.transform.frame);
    let world_bezier = local_path.transformed_affine_q26(world_xf);
    let rpath = RasterPath2D::from_bezier_path_px(&world_bezier, pt_px, 0.0, 0.0);
    let bounds_px = rpath.control_bounds_px();

    let (stroke_bezier_opt, line_end_markers) = if let Some(st) = &node.style.stroke {
        let col = st.color.with_alpha(
            ((st.color.a as f32) * eff_opacity)
                .round()
                .clamp(0.0, 255.0) as u8,
        );
        let (trimmed, markers) = prepare_and_render_open_line_ends(
            canvas,
            &world_bezier,
            st,
            node.ext.start_line_end.as_ref(),
            node.ext.end_line_end.as_ref(),
            col,
            blend_mode,
            pt_px,
            budget,
        )?;
        (Some((trimmed, st, col)), markers)
    } else {
        (None, Vec::new())
    };

    if include_shadow {
        if let Some(sh) = &node.style.shadow {
            let has_fill = !matches!(node.style.fill, DrawableFill::None);
            if has_fill {
                canvas.draw_shadow_with_details(
                    &rpath,
                    fill_rule,
                    sh,
                    node.ext.shadow_details.as_ref(),
                    eff_opacity,
                    budget,
                )?;
            }
            if let Some((ref trimmed_bz, st, _)) = stroke_bezier_opt {
                let s_px = StrokeStylePx::from_drawable_stroke_with_phase(
                    st,
                    node.ext.dash_phase_pt,
                    node.ext.stroke_pattern_offset_distance_pt,
                    pt_px,
                );
                let stroke_rpath = RasterPath2D::from_bezier_path_px(trimmed_bz, pt_px, 0.0, 0.0);
                let expanded =
                    crate::paint_blend::expand_stroke_to_path_px(&stroke_rpath, &s_px, budget)?;
                if !expanded.is_empty() {
                    canvas.draw_shadow_with_details(
                        &expanded,
                        FillRule::NonZero,
                        sh,
                        node.ext.shadow_details.as_ref(),
                        eff_opacity,
                        budget,
                    )?;
                }
            }
        }
    }

    if let DrawableFill::ImageFill {
        asset_name,
        technique,
        tint,
        scale,
    } = &node.style.fill
    {
        if let Some(img) = resolve_inline_or_raw_image(
            asset_name,
            None,
            &page.raw_media_assets,
            media_cache,
            budget,
        ) {
            let opts = ImageBlitOptions {
                technique: *technique,
                scale: *scale,
                fill_size_pt: node.ext.image_fill_extra.and_then(|e| e.fill_size_pt),
                tint: *tint,
                blend_mode,
            };
            canvas.push_clip_path(&rpath, fill_rule, budget)?;
            canvas.blit_rgba_image_affine_full(
                img,
                node.transform.frame,
                world_xf,
                None,
                opts,
                eff_opacity,
                None,
                Some(budget),
            )?;
            canvas.pop_clip();
        } else if let Some(fallback_col) =
            tint.or_else(|| node.ext.image_fill_extra.and_then(|e| e.reference_color))
        {
            let a = ((fallback_col.a as f32) * eff_opacity)
                .round()
                .clamp(0.0, 255.0) as u8;
            if a > 0 {
                canvas.fill_path(
                    &rpath,
                    fill_rule,
                    &PaintShader::Solid(fallback_col.with_alpha(a)),
                    blend_mode,
                    budget,
                )?;
            }
        }
    } else if let Some(shader) = build_drawable_fill_shader(
        &node.style.fill,
        node.ext.transform_gradient.as_ref(),
        node.transform.frame,
        world_xf,
        node.transform.rotation_deg,
        bounds_px,
        eff_opacity,
        pt_px,
    ) {
        canvas.fill_path(&rpath, fill_rule, &shader, blend_mode, budget)?;
    }

    if let Some((ref trimmed_bz, st, col)) = stroke_bezier_opt {
        let s_px = StrokeStylePx::from_drawable_stroke_with_phase(
            st,
            node.ext.dash_phase_pt,
            node.ext.stroke_pattern_offset_distance_pt,
            pt_px,
        );
        let stroke_rpath = RasterPath2D::from_bezier_path_px(trimmed_bz, pt_px, 0.0, 0.0);
        canvas.stroke_path(
            &stroke_rpath,
            &s_px,
            &PaintShader::Solid(col),
            blend_mode,
            budget,
        )?;
        for (marker_path, filled, ljoin) in &line_end_markers {
            render_arrowhead_marker(
                canvas,
                marker_path,
                *filled,
                *ljoin,
                s_px.width_px,
                col,
                blend_mode,
                pt_px,
                budget,
            )?;
        }
    }

    let tbox = path_source.interior_text_box(node.transform.frame, node.style.text_inset_ltrb_pt);
    let center_pt = world_xf.transform_point(tbox.center().to_q26());
    let rot_pivot_pt = parent_xf.transform_point(node.transform.frame.center().to_q26());
    let rot_opt = if node.transform.rotation_deg.abs() > 1.0e-3 {
        Some((
            node.transform.rotation_deg,
            rot_pivot_pt.x.to_pt_f32() * pt_px,
            rot_pivot_pt.y.to_pt_f32() * pt_px,
        ))
    } else {
        None
    };

    let is_dark_bg = match &node.style.fill {
        DrawableFill::Solid(c) => {
            let luma =
                (299u32 * (c.r as u32) + 587u32 * (c.g as u32) + 114u32 * (c.b as u32)) / 1000;
            luma < 162
        }
        DrawableFill::LinearGradient { stops, .. } | DrawableFill::RadialGradient { stops, .. } => {
            stops.first().is_some_and(|s| {
                let luma = (299u32 * (s.color.r as u32)
                    + 587u32 * (s.color.g as u32)
                    + 114u32 * (s.color.b as u32))
                    / 1000;
                luma < 162
            })
        }
        DrawableFill::None => {
            let sx = (center_pt.x.to_pt_f32() * pt_px).round() as i32;
            let sy = (center_pt.y.to_pt_f32() * pt_px).round() as i32;
            if sx >= 0 && sy >= 0 && (sx as u32) < canvas.width && (sy as u32) < canvas.height {
                let idx = ((sy as usize) * (canvas.width as usize) + (sx as usize)) * 4;
                if idx + 2 < canvas.rgba.len() {
                    let r = canvas.rgba[idx] as u32;
                    let g = canvas.rgba[idx + 1] as u32;
                    let b = canvas.rgba[idx + 2] as u32;
                    let luma = (299 * r + 587 * g + 114 * b) / 1000;
                    luma < 162
                } else {
                    node.transform.rotation_deg.abs() > 0.1
                }
            } else {
                node.transform.rotation_deg.abs() > 0.1
            }
        }
        _ => false,
    };
    let primary_col = if is_dark_bg {
        ColorRgba8::WHITE
    } else {
        ColorRgba8::SLATE_900
    };
    let secondary_col = if is_dark_bg {
        ColorRgba8::rgb(226, 232, 240)
    } else {
        ColorRgba8::SLATE_900
    };

    let text_shadow_offset = if include_shadow
        && matches!(node.style.fill, DrawableFill::None)
        && node.style.stroke.is_none()
    {
        node.style.shadow.as_ref().map(|sh| {
            let (dx_pt, dy_pt) = sh.dx_dy_pt();
            let a = (((sh.color.a as f32) / 255.0) * sh.opacity * eff_opacity * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            (dx_pt, dy_pt, sh.color.with_alpha(a))
        })
    } else {
        None
    };

    let rendered_rich = if let Some(ref rich) = node.ext.rich_text {
        let is_transparent_overlay = node.style.fill == DrawableFill::None
            && node.style.stroke.is_none()
            && (rich.paragraphs.len() > 1 || node.transform.frame.width() > 170.0);
        let vert_center = !is_transparent_overlay;
        if let Some((sdx, sdy, scol)) = text_shadow_offset {
            if scol.a > 0 {
                let shifted_box = RectF32::from_xywh(
                    tbox.min_x + sdx,
                    tbox.min_y + sdy,
                    tbox.width(),
                    tbox.height(),
                );
                let mut shadow_rich = rich.clone();
                for p in &mut shadow_rich.paragraphs {
                    for r in &mut p.runs {
                        r.color = Some(scol);
                        r.background_color = None;
                    }
                }
                let _ = render_shape_rich_text(
                    canvas,
                    page,
                    &shadow_rich,
                    shifted_box,
                    parent_xf,
                    rot_opt,
                    scol,
                    1.0,
                    vert_center,
                    cfg,
                    budget,
                )?;
            }
        }
        render_shape_rich_text(
            canvas,
            page,
            rich,
            tbox,
            parent_xf,
            rot_opt,
            primary_col,
            eff_opacity,
            vert_center,
            cfg,
            budget,
        )?
    } else {
        false
    };

    if !rendered_rich && !text_caption.is_empty() {
        let raw_lines: Vec<&str> = text_caption.split(['\n', '\r']).collect();
        let is_transparent_overlay = node.style.fill == DrawableFill::None
            && node.style.stroke.is_none()
            && (raw_lines.len() > 1 || node.transform.frame.width() > 170.0);
        if is_transparent_overlay {
            let base_fsz = 12.0 * pt_px;
            let origin_pt = parent_xf
                .transform_point(pgx2_drawable::PointF32::new(tbox.min_x, tbox.min_y).to_q26());
            let start_x = origin_pt.x.to_pt_f32() * pt_px;
            let mut cur_y = origin_pt.y.to_pt_f32() * pt_px + base_fsz * 0.96;
            for (li, line_txt) in raw_lines.iter().enumerate() {
                let fsz = if li == 0 { base_fsz } else { 9.0 * pt_px };
                let bold_ln = li == 0;
                let col = if li == 0 { primary_col } else { secondary_col };
                if let Some((sdx, sdy, scol)) = text_shadow_offset {
                    if scol.a > 0 {
                        super::text_render::render_text_run_styled_rotated(
                            canvas,
                            page,
                            line_txt,
                            start_x + sdx * pt_px,
                            cur_y + sdy * pt_px,
                            fsz,
                            "HelveticaNeue",
                            bold_ln,
                            false,
                            false,
                            scol,
                            cfg.force_procedural_glyphs,
                            rot_opt,
                            budget,
                        )?;
                    }
                }
                super::text_render::render_text_run_styled_rotated(
                    canvas,
                    page,
                    line_txt,
                    start_x,
                    cur_y,
                    fsz,
                    "HelveticaNeue",
                    bold_ln,
                    false,
                    false,
                    col,
                    cfg.force_procedural_glyphs,
                    rot_opt,
                    budget,
                )?;
                cur_y += fsz * 1.15 + 6.0 * pt_px;
            }
        } else {
            let base_fsz = 9.0 * pt_px;
            let max_w_px = if tbox.width().is_finite() {
                (tbox.width() * pt_px).max(24.0)
            } else {
                24.0
            };
            let mut wrapped_lines: Vec<String> = Vec::new();
            for raw_ln in &raw_lines {
                if wrapped_lines.len() >= 16 {
                    break;
                }
                let mut cur = String::new();
                for word in raw_ln.split_whitespace().take(64) {
                    let cand = if cur.is_empty() {
                        word.to_string()
                    } else {
                        format!("{cur} {word}")
                    };
                    let cw = measure_text_run_styled_px(
                        page,
                        &cand,
                        0.0,
                        base_fsz,
                        "HelveticaNeue",
                        true,
                        false,
                        false,
                        0.0,
                        canvas.q26_to_px(),
                        cfg.force_procedural_glyphs,
                    );
                    if !cur.is_empty() && cw > max_w_px && wrapped_lines.len() < 15 {
                        wrapped_lines.push(cur);
                        cur = word.to_string();
                    } else {
                        cur = cand;
                    }
                }
                wrapped_lines.push(cur);
            }
            let line_count = wrapped_lines.len().max(1);
            let line_step = base_fsz * 1.24;
            let start_y = center_pt.y.to_pt_f32() * pt_px
                - 0.5 * ((line_count as f32) - 1.0) * line_step
                + 0.34 * base_fsz;
            for (li, line_txt) in wrapped_lines.iter().enumerate() {
                let fsz = base_fsz;
                let bold_ln = true;
                let est = measure_text_run_styled_px(
                    page,
                    line_txt,
                    0.0,
                    fsz,
                    "HelveticaNeue",
                    bold_ln,
                    false,
                    false,
                    0.0,
                    canvas.q26_to_px(),
                    cfg.force_procedural_glyphs,
                );
                let cx = center_pt.x.to_pt_f32() * pt_px - 0.5 * est;
                let cy = start_y + (li as f32) * line_step;
                if let Some((sdx, sdy, scol)) = text_shadow_offset {
                    if scol.a > 0 {
                        super::text_render::render_text_run_styled_rotated(
                            canvas,
                            page,
                            line_txt,
                            cx + sdx * pt_px,
                            cy + sdy * pt_px,
                            fsz,
                            "HelveticaNeue",
                            bold_ln,
                            false,
                            false,
                            scol,
                            cfg.force_procedural_glyphs,
                            rot_opt,
                            budget,
                        )?;
                    }
                }
                super::text_render::render_text_run_styled_rotated(
                    canvas,
                    page,
                    line_txt,
                    cx,
                    cy,
                    fsz,
                    "HelveticaNeue",
                    bold_ln,
                    false,
                    false,
                    primary_col,
                    cfg.force_procedural_glyphs,
                    rot_opt,
                    budget,
                )?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_drawable_node(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    node: &DrawableNode,
    parent_xf: Affine2DQ26,
    inherited_opacity: f32,
    frames: &BTreeMap<pgx2_wire::ObjectId, RectF32>,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
    group_depth: usize,
) -> Result<(), RasterError> {
    budget.check_drawable_group_depth(group_depth)?;
    let pt_px = canvas.pt_to_px();
    let world_xf = node.transform.to_world_affine_q26().compose(parent_xf);
    let eff_opacity = (node.style.opacity * inherited_opacity).clamp(0.0, 1.0);
    if eff_opacity <= 1.0e-3 {
        return Ok(());
    }
    let blend_mode = BlendMode::from_extended(node.ext.blend_mode);

    match &node.content {
        DrawableContent::Group { children } => {
            let next_depth = group_depth.saturating_add(1);
            budget.check_drawable_group_depth(next_depth)?;
            let needs_isolation = (eff_opacity < 0.999 && children.len() > 1)
                || node.ext.blend_mode != ExtendedBlendMode::Normal;
            if needs_isolation {
                let raw_bounds = compute_drawable_subtree_bounds_px(node, parent_xf, pt_px, 0);
                let bbox = rect_f32_to_int_clipped(raw_bounds, canvas.scissor);
                if !bbox.is_empty() {
                    let bw = bbox.width();
                    let bh = bbox.height();
                    let mut group_canvas = RasterCanvas::new_rgba_exact_dpi(
                        bw,
                        bh,
                        canvas.dpi_f32(),
                        ColorRgba8::TRANSPARENT,
                        budget,
                    )?;
                    let inv_pt = 1.0 / pt_px.max(1.0e-4);
                    let ox_pt = -(bbox.x0 as f32) * inv_pt;
                    let oy_pt = -(bbox.y0 as f32) * inv_pt;
                    let shift_xf = Affine2DQ26::translate(
                        Q26Pt::from_pt_f32(ox_pt),
                        Q26Pt::from_pt_f32(oy_pt),
                    );
                    let shifted_world_xf = world_xf.compose(shift_xf);
                    let shifted_frames: BTreeMap<pgx2_wire::ObjectId, RectF32> = frames
                        .iter()
                        .map(|(&id, r)| {
                            (
                                id,
                                RectF32::from_xywh(
                                    r.min_x + ox_pt,
                                    r.min_y + oy_pt,
                                    r.width(),
                                    r.height(),
                                ),
                            )
                        })
                        .collect();
                    for child in children {
                        render_drawable_node(
                            &mut group_canvas,
                            page,
                            child,
                            shifted_world_xf,
                            1.0,
                            &shifted_frames,
                            media_cache,
                            cfg,
                            budget,
                            next_depth,
                        )?;
                    }
                    canvas.composite_canvas_alpha(
                        &group_canvas,
                        bbox.x0,
                        bbox.y0,
                        eff_opacity,
                        blend_mode,
                    );
                }
            } else {
                for child in children {
                    render_drawable_node(
                        canvas,
                        page,
                        child,
                        world_xf,
                        eff_opacity,
                        frames,
                        media_cache,
                        cfg,
                        budget,
                        next_depth,
                    )?;
                }
            }
            if let Some(ref cm) = node.ext.caption_meta {
                let world_aabb =
                    RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()));
                render_drawable_caption_meta(
                    canvas,
                    page,
                    cm,
                    world_aabb,
                    eff_opacity,
                    cfg,
                    budget,
                )?;
            }
        }
        DrawableContent::VectorShape {
            path_source,
            text_caption,
        } => {
            let has_reflection = node
                .style
                .reflection
                .is_some_and(|r| r.opacity > 0.01 && r.fade_height_ratio > 0.02);
            if has_reflection {
                if let Some(sh) = &node.style.shadow {
                    let (local_path, fill_rule) =
                        path_source.resolve_local_path(node.transform.frame);
                    let world_bezier = local_path.transformed_affine_q26(world_xf);
                    let rpath = RasterPath2D::from_bezier_path_px(&world_bezier, pt_px, 0.0, 0.0);
                    if !matches!(node.style.fill, DrawableFill::None) {
                        canvas.draw_shadow_with_details(
                            &rpath,
                            fill_rule,
                            sh,
                            node.ext.shadow_details.as_ref(),
                            eff_opacity,
                            budget,
                        )?;
                    }
                }
                let (local_path, _) = path_source.resolve_local_path(node.transform.frame);
                let wb = local_path.transformed_affine_q26(world_xf);
                let eb = wb.exact_bounds();
                let base_pt = if eb.is_valid() {
                    eb
                } else {
                    RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()))
                };
                let stroke_pad = node
                    .style
                    .stroke
                    .as_ref()
                    .map(|s| s.width_pt * pt_px * 1.2 + 2.0)
                    .unwrap_or(2.0);
                let raw_px = RectF32::from_xywh(
                    base_pt.min_x * pt_px - stroke_pad,
                    base_pt.min_y * pt_px - stroke_pad,
                    base_pt.width() * pt_px + 2.0 * stroke_pad,
                    base_pt.height() * pt_px + 2.0 * stroke_pad,
                );
                let full_bounds = IntRectPx::new(0, 0, canvas.width as i32, canvas.height as i32);
                let bbox = rect_f32_to_int_clipped(raw_px, full_bounds);
                if !bbox.is_empty() {
                    let mut tmp = RasterCanvas::new_rgba_exact_dpi(
                        bbox.width(),
                        bbox.height(),
                        canvas.dpi_f32(),
                        ColorRgba8::TRANSPARENT,
                        budget,
                    )?;
                    let inv_pt = 1.0 / pt_px.max(1.0e-4);
                    let shift = Affine2DQ26::translate(
                        Q26Pt::from_pt_f32(-(bbox.x0 as f32) * inv_pt),
                        Q26Pt::from_pt_f32(-(bbox.y0 as f32) * inv_pt),
                    );
                    render_vector_shape_core(
                        &mut tmp,
                        page,
                        node,
                        path_source,
                        text_caption,
                        parent_xf.compose(shift),
                        world_xf.compose(shift),
                        1.0,
                        BlendMode::SrcOver,
                        false,
                        media_cache,
                        cfg,
                        budget,
                    )?;
                    canvas.composite_canvas_alpha(&tmp, bbox.x0, bbox.y0, eff_opacity, blend_mode);
                    if let Some(refl) = node.style.reflection {
                        let half_stroke_px = node
                            .style
                            .stroke
                            .as_ref()
                            .map(|s| 0.5 * s.width_pt * pt_px)
                            .unwrap_or(0.0);
                        let obj_top_px = base_pt.min_y * pt_px - half_stroke_px;
                        let obj_bot_px = base_pt.max_y * pt_px + half_stroke_px;
                        canvas.composite_canvas_reflection_region(
                            &tmp,
                            bbox.x0,
                            obj_bot_px,
                            obj_top_px - (bbox.y0 as f32),
                            obj_bot_px - (bbox.y0 as f32),
                            refl,
                            eff_opacity,
                        );
                    }
                }
            } else {
                render_vector_shape_core(
                    canvas,
                    page,
                    node,
                    path_source,
                    text_caption,
                    parent_xf,
                    world_xf,
                    eff_opacity,
                    blend_mode,
                    true,
                    media_cache,
                    cfg,
                    budget,
                )?;
            }
            if let Some(ref cm) = node.ext.caption_meta {
                let world_aabb =
                    RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()));
                render_drawable_caption_meta(
                    canvas,
                    page,
                    cm,
                    world_aabb,
                    eff_opacity,
                    cfg,
                    budget,
                )?;
            }
        }
        DrawableContent::RasterMedia(media) => {
            let (clip_path, fill_rule, crop_opt) = if let Some(mask) = &media.mask {
                let f = node.transform.frame;
                let c = mask.crop_norm_rect;
                let mask_frame = RectF32::from_xywh(
                    f.min_x + c.min_x * f.width(),
                    f.min_y + c.min_y * f.height(),
                    (c.width() * f.width()).max(1.0),
                    (c.height() * f.height()).max(1.0),
                );
                let (mp, fr) = mask.mask_shape.resolve_local_path(mask_frame);
                let mask_xf = if let Some(mt) = media.mask_transform() {
                    let local_mt = DrawableTransformSpec {
                        frame: mask_frame,
                        rotation_deg: mt.rotation_deg,
                        flip_x: mt.flip_x,
                        flip_y: mt.flip_y,
                    };
                    local_mt.to_world_affine_q26().compose(world_xf)
                } else {
                    world_xf
                };
                let wp = mp.transformed_affine_q26(mask_xf);
                (
                    RasterPath2D::from_bezier_path_px(&wp, pt_px, 0.0, 0.0),
                    fr,
                    None,
                )
            } else {
                let wp = BezierPath::rect(node.transform.frame).transformed_affine_q26(world_xf);
                (
                    RasterPath2D::from_bezier_path_px(&wp, pt_px, 0.0, 0.0),
                    FillRule::NonZero,
                    None,
                )
            };

            let ia_clip_path = media.instant_alpha_path().map(|ia| {
                let fitted = ia.fit_into_rect(node.transform.frame);
                let wp = fitted.transformed_affine_q26(world_xf);
                RasterPath2D::from_bezier_path_px(&wp, pt_px, 0.0, 0.0)
            });

            if let Some(sh) = &node.style.shadow {
                let shadow_target = ia_clip_path.as_ref().unwrap_or(&clip_path);
                let shadow_rule = if ia_clip_path.is_some() {
                    FillRule::EvenOdd
                } else {
                    fill_rule
                };
                canvas.draw_shadow_with_details(
                    shadow_target,
                    shadow_rule,
                    sh,
                    node.ext.shadow_details.as_ref(),
                    eff_opacity,
                    budget,
                )?;
            }

            let inline_svg_doc = media.inline_svg().cloned().or_else(|| {
                let svg_name = media.svg_asset_name()?;
                let raw = page
                    .raw_media_assets
                    .get(svg_name)
                    .or_else(|| page.raw_media_assets.get(&format!("Data/{}", svg_name)))?;
                parse_svg_subset(raw, budget).ok()
            });

            if let Some(ref svg_doc) = inline_svg_doc {
                canvas.push_clip_path(&clip_path, fill_rule, budget)?;
                if let Some(ref ia_p) = ia_clip_path {
                    canvas.push_clip_path(ia_p, FillRule::EvenOdd, budget)?;
                }
                let vec_nodes = svg_doc.to_drawable_nodes(
                    node.id,
                    node.transform.frame,
                    node.page_index,
                    node.z_order,
                );
                for vnode in &vec_nodes {
                    let mut child = vnode.clone();
                    child.ext.blend_mode = node.ext.blend_mode;
                    render_drawable_node(
                        canvas,
                        page,
                        &child,
                        world_xf,
                        eff_opacity,
                        frames,
                        media_cache,
                        cfg,
                        budget,
                        group_depth.saturating_add(1),
                    )?;
                }
                if ia_clip_path.is_some() {
                    canvas.pop_clip();
                }
                canvas.pop_clip();
            } else {
                let needs_raw_adj = !media.uses_prebaked_adjustments
                    && (!media.adjustments.is_identity()
                        || !media.extra_adjustments().is_identity());
                let resolved_key = if needs_raw_adj {
                    Some(image_adjustments_cache_key(
                        &media.asset_name,
                        &media.adjustments,
                        &media.extra_adjustments(),
                    ))
                } else {
                    None
                };

                let base_present = if let Some(ref adj_key) = resolved_key {
                    if !media_cache.contains_key(adj_key) {
                        let base_cloned = resolve_inline_or_raw_image(
                            &media.asset_name,
                            None,
                            &page.raw_media_assets,
                            media_cache,
                            budget,
                        )
                        .cloned();
                        if let Some(base_img) = base_cloned {
                            let adjusted = apply_raw_image_adjustments(
                                &base_img,
                                &media.adjustments,
                                &media.extra_adjustments(),
                                budget,
                            )?;
                            let _ = cache_adjusted_image(media_cache, adj_key.clone(), adjusted);
                        }
                    }
                    media_cache.contains_key(adj_key)
                } else {
                    resolve_inline_or_raw_image(
                        &media.asset_name,
                        None,
                        &page.raw_media_assets,
                        media_cache,
                        budget,
                    )
                    .is_some()
                };

                let img_opt = if let Some(ref adj_key) = resolved_key {
                    media_cache.get(adj_key)
                } else if base_present {
                    media_cache.get(&media.asset_name)
                } else {
                    None
                };

                if let Some(img) = img_opt {
                    canvas.push_clip_path(&clip_path, fill_rule, budget)?;
                    if let Some(ref ia_p) = ia_clip_path {
                        canvas.push_clip_path(ia_p, FillRule::EvenOdd, budget)?;
                    }
                    let technique = if media.mask.is_some() {
                        ImageFillTechnique::Stretch
                    } else {
                        match media.scale_fit {
                            pgx2_image::ImageScaleFit::StretchToFill => ImageFillTechnique::Stretch,
                            pgx2_image::ImageScaleFit::ScaleToFit => ImageFillTechnique::ScaleToFit,
                            pgx2_image::ImageScaleFit::OriginalSizeCentered => {
                                ImageFillTechnique::OriginalSize
                            }
                            pgx2_image::ImageScaleFit::ScaleToFillCrop => {
                                ImageFillTechnique::ScaleToFill
                            }
                        }
                    };
                    let opts = ImageBlitOptions {
                        technique,
                        scale: 1.0,
                        fill_size_pt: None,
                        tint: None,
                        blend_mode,
                    };
                    canvas.blit_rgba_image_affine_full(
                        img,
                        node.transform.frame,
                        world_xf,
                        crop_opt,
                        opts,
                        eff_opacity,
                        node.style.reflection,
                        Some(budget),
                    )?;
                    if ia_clip_path.is_some() {
                        canvas.pop_clip();
                    }
                    canvas.pop_clip();
                } else if media.is_movie_poster {
                    let bounds_px = clip_path.control_bounds_px();
                    render_movie_poster_placeholder(
                        canvas,
                        &clip_path,
                        fill_rule,
                        bounds_px,
                        eff_opacity,
                        blend_mode,
                        budget,
                    )?;
                } else {
                    canvas.fill_path(
                        &clip_path,
                        fill_rule,
                        &PaintShader::Solid(ColorRgba8::rgb(226, 232, 240)),
                        blend_mode,
                        budget,
                    )?;
                }
            }

            if let Some(st) = &node.style.stroke {
                let s_px = StrokeStylePx::from_drawable_stroke_with_phase(
                    st,
                    node.ext.dash_phase_pt,
                    node.ext.stroke_pattern_offset_distance_pt,
                    pt_px,
                );
                let col = st.color.with_alpha(
                    ((st.color.a as f32) * eff_opacity)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
                canvas.stroke_path(
                    &clip_path,
                    &s_px,
                    &PaintShader::Solid(col),
                    blend_mode,
                    budget,
                )?;
            }
            if let Some(ref cm) = node.ext.caption_meta {
                let world_aabb =
                    RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()));
                render_drawable_caption_meta(
                    canvas,
                    page,
                    cm,
                    world_aabb,
                    eff_opacity,
                    cfg,
                    budget,
                )?;
            }
        }
        DrawableContent::ConnectionLine { start, end, curve } => {
            let st = node
                .style
                .stroke
                .clone()
                .unwrap_or_else(|| DrawableStroke::solid(ColorRgba8::SLATE_600, 1.5));
            let col = st.color.with_alpha(
                ((st.color.a as f32) * eff_opacity)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            );
            let s_px = StrokeStylePx::from_drawable_stroke_with_phase(
                &st,
                node.ext.dash_phase_pt,
                node.ext.stroke_pattern_offset_distance_pt,
                pt_px,
            );
            let shader = PaintShader::Solid(col);

            if let Some(ref native_path) = node.ext.native_connector_path {
                if !native_path.is_empty() {
                    let world_bz = native_path.transformed_affine_q26(world_xf);
                    let (trimmed, markers) = prepare_and_render_open_line_ends(
                        canvas,
                        &world_bz,
                        &st,
                        node.ext.start_line_end.as_ref(),
                        node.ext.end_line_end.as_ref(),
                        col,
                        blend_mode,
                        pt_px,
                        budget,
                    )?;
                    let rline = RasterPath2D::from_bezier_path_px(&trimmed, pt_px, 0.0, 0.0);
                    if let Some(sh) = &node.style.shadow {
                        let expanded =
                            crate::paint_blend::expand_stroke_to_path_px(&rline, &s_px, budget)?;
                        canvas.draw_shadow_with_details(
                            &expanded,
                            FillRule::NonZero,
                            sh,
                            node.ext.shadow_details.as_ref(),
                            eff_opacity,
                            budget,
                        )?;
                    }
                    canvas.stroke_path(&rline, &s_px, &shader, blend_mode, budget)?;
                    for (marker_path, filled, ljoin) in &markers {
                        render_arrowhead_marker(
                            canvas,
                            marker_path,
                            *filled,
                            *ljoin,
                            s_px.width_px,
                            col,
                            blend_mode,
                            pt_px,
                            budget,
                        )?;
                    }
                    return Ok(());
                }
            }

            let routed = solve_connector_route_with_line_ends(
                *start,
                *end,
                *curve,
                node.style.stroke.as_ref(),
                node.ext.start_line_end.as_ref(),
                node.ext.end_line_end.as_ref(),
                frames,
            );
            let world_line = routed.stroke_path.transformed_affine_q26(parent_xf);
            let rline = RasterPath2D::from_bezier_path_px(&world_line, pt_px, 0.0, 0.0);
            if let Some(sh) = &node.style.shadow {
                let expanded = crate::paint_blend::expand_stroke_to_path_px(&rline, &s_px, budget)?;
                canvas.draw_shadow_with_details(
                    &expanded,
                    FillRule::NonZero,
                    sh,
                    node.ext.shadow_details.as_ref(),
                    eff_opacity,
                    budget,
                )?;
            }
            canvas.stroke_path(&rline, &s_px, &shader, blend_mode, budget)?;

            let start_join = node
                .ext
                .start_line_end
                .as_ref()
                .map(|le| le.line_join)
                .unwrap_or(st.join);
            let end_join = node
                .ext
                .end_line_end
                .as_ref()
                .map(|le| le.line_join)
                .unwrap_or(st.join);
            for (marker_opt, ljoin) in [
                (&routed.start_marker, start_join),
                (&routed.end_marker, end_join),
            ] {
                if let Some((arrow_path, filled)) = marker_opt {
                    let wa = arrow_path.transformed_affine_q26(parent_xf);
                    render_arrowhead_marker(
                        canvas,
                        &wa,
                        *filled,
                        ljoin,
                        s_px.width_px,
                        col,
                        blend_mode,
                        pt_px,
                        budget,
                    )?;
                }
            }
            let _ = ArrowheadKind::None;
        }
    }
    Ok(())
}

pub(super) fn resolve_inline_or_raw_image<'a>(
    asset_name: &str,
    data_uri: Option<&str>,
    raw_assets: &BTreeMap<String, Vec<u8>>,
    cache: &'a mut BTreeMap<String, RasterImage>,
    budget: &SecurityBudget,
) -> Option<&'a RasterImage> {
    let key = if !asset_name.is_empty() {
        asset_name.to_string()
    } else {
        data_uri.unwrap_or("").chars().take(64).collect()
    };
    if !cache.contains_key(&key) {
        let mut decoded: Option<RasterImage> = None;
        if let Some(raw) = raw_assets
            .get(asset_name)
            .or_else(|| raw_assets.get(&format!("Data/{}", asset_name)))
        {
            decoded = pgx2_image::decode_image_or_passthrough_placeholder(raw, budget)
                .ok()
                .map(|(img, _)| img);
        }
        if decoded.is_none() {
            if let Some(uri) = data_uri {
                if let Some(comma) = uri.find(',') {
                    if let Ok(bytes) = decode_base64(&uri[comma + 1..]) {
                        decoded =
                            pgx2_image::decode_image_or_passthrough_placeholder(&bytes, budget)
                                .ok()
                                .map(|(img, _)| img);
                    }
                }
            }
        }
        if let Some(img) = decoded {
            cache.insert(key.clone(), img);
        }
    }
    cache.get(&key)
}

fn render_master_ornaments(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    backdrop: &pgx2_layout::StampedMasterBackdrop,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let q26_px = canvas.q26_to_px();
    let pw = canvas.width as f32;
    let ph = canvas.height as f32;
    let inset = ((backdrop.border_inset.0 as f32) * q26_px).max(4.0);
    let sw = ((backdrop.border_stroke.0 as f32) * q26_px).max(0.8);
    let col = parse_css_color(&backdrop.border_color_hex, ColorRgba8::SLATE_600);

    match backdrop.border_ornament {
        MasterBorderOrnament::None => {}
        MasterBorderOrnament::SingleHairline => {
            let r = RasterPath2D::rect_px(
                inset,
                inset,
                (pw - 2.0 * inset).max(8.0),
                (ph - 2.0 * inset).max(8.0),
            );
            canvas.stroke_path(
                &r,
                &StrokeStylePx::solid(sw),
                &PaintShader::Solid(col),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        MasterBorderOrnament::DoubleFrame => {
            let r1 = RasterPath2D::rect_px(
                inset,
                inset,
                (pw - 2.0 * inset).max(8.0),
                (ph - 2.0 * inset).max(8.0),
            );
            let in2 = inset + 4.0 * canvas.pt_to_px();
            let r2 = RasterPath2D::rect_px(
                in2,
                in2,
                (pw - 2.0 * in2).max(4.0),
                (ph - 2.0 * in2).max(4.0),
            );
            canvas.stroke_path(
                &r1,
                &StrokeStylePx::solid(sw),
                &PaintShader::Solid(col),
                BlendMode::SrcOver,
                budget,
            )?;
            canvas.stroke_path(
                &r2,
                &StrokeStylePx::solid(0.85),
                &PaintShader::Solid(col),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        MasterBorderOrnament::CornerCropMarks => {
            let arm = 12.0 * canvas.pt_to_px();
            let x0 = inset;
            let y0 = inset;
            let x1 = pw - inset;
            let y1 = ph - inset;
            for (cx, cy, dx, dy) in [
                (x0, y0, arm, arm),
                (x1, y0, -arm, arm),
                (x0, y1, arm, -arm),
                (x1, y1, -arm, -arm),
            ] {
                draw_line_px(canvas, cx, cy, cx + dx, cy, 1.0, col, budget)?;
                draw_line_px(canvas, cx, cy, cx, cy + dy, 1.0, col, budget)?;
            }
        }
        MasterBorderOrnament::AcademicHeaderFooterRules => {
            let lx = (page.left_margin.0 as f32) * q26_px;
            let rx = pw - (page.right_margin.0 as f32) * q26_px;
            let hy = (page.header_y.0 as f32) * q26_px + 8.0 * canvas.pt_to_px();
            let fy = (page.footer_y.0 as f32) * q26_px - 14.0 * canvas.pt_to_px();
            draw_line_px(canvas, lx, hy, rx, hy, 1.0, col, budget)?;
            draw_line_px(canvas, lx, fy, rx, fy, 1.0, col, budget)?;
        }
    }

    if let Some(wm) = &backdrop.watermark_text {
        let fsz = (backdrop.watermark_font_size.0 as f32) * q26_px;
        let est = estimate_text_width_px(wm, fsz);
        let mut wc = parse_css_color(
            &backdrop.watermark_color_hex,
            ColorRgba8::rgb(148, 163, 184),
        );
        wc.a = (backdrop.watermark_opacity.clamp(0.02, 1.0) * 255.0).round() as u8;
        render_plain_text_run(
            canvas,
            page,
            wm,
            0.5 * (pw - est),
            0.5 * (ph + 0.6 * fsz),
            fsz,
            true,
            false,
            wc,
            false,
            budget,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_toc_leader(
    canvas: &mut RasterCanvas,
    kind: TocLeaderKind,
    x0: f32,
    x1: f32,
    baseline_y: f32,
    font_px: f32,
    color: ColorRgba8,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if kind == TocLeaderKind::None || x1 <= x0 + 6.0 {
        return Ok(());
    }
    let pt_px = canvas.pt_to_px();
    let mut p = RasterPath2D::with_capacity(2);
    match kind {
        TocLeaderKind::SolidRule => {
            let y = baseline_y - 2.0 * pt_px;
            p.move_to(x0, y).line_to(x1, y);
            canvas.stroke_path(
                &p,
                &StrokeStylePx::solid(1.0 * pt_px),
                &PaintShader::Solid(color),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        TocLeaderKind::Dashes => {
            let y = baseline_y - 3.0 * pt_px;
            p.move_to(x0, y).line_to(x1, y);
            let mut st = StrokeStylePx::solid(1.0 * pt_px);
            st.dash_segments_px = vec![4.0 * pt_px, 3.0 * pt_px];
            canvas.stroke_path(
                &p,
                &st,
                &PaintShader::Solid(color),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        TocLeaderKind::Dots | TocLeaderKind::MidDots => {
            let y = if kind == TocLeaderKind::MidDots {
                baseline_y - 0.28 * font_px
            } else {
                baseline_y - 1.2 * pt_px
            };
            p.move_to(x0, y).line_to(x1, y);
            let mut st = StrokeStylePx::solid(1.25 * pt_px);
            st.cap = LineCap::Round;
            st.dash_segments_px = vec![0.5, 4.4 * pt_px];
            canvas.stroke_path(
                &p,
                &st,
                &PaintShader::Solid(color),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        TocLeaderKind::None => {}
    }
    Ok(())
}

#[inline]
fn color_from_rgba_u32(rgba: u32) -> ColorRgba8 {
    ColorRgba8::rgba(
        ((rgba >> 24) & 0xFF) as u8,
        ((rgba >> 16) & 0xFF) as u8,
        ((rgba >> 8) & 0xFF) as u8,
        (rgba & 0xFF) as u8,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolvedBorderEdge {
    style: BorderLineStyle,
    width_q26: i32,
    rgba: u32,
}

impl ResolvedBorderEdge {
    #[inline]
    fn from_table_edge(edge: TableCellBorderEdge) -> Self {
        Self {
            style: edge.style,
            width_q26: edge.width.0,
            rgba: edge.rgba,
        }
    }

    #[inline]
    fn is_visible(self) -> bool {
        self.style != BorderLineStyle::None && self.width_q26 > 0 && (self.rgba & 0xFF) > 0
    }
}

/// Resolves a shared gridline edge from two adjacent cells; when `TST.StrokeSidecarArchive`
/// already mirrored the highest-order stroke to both sides they agree directly, and any
/// remaining synthetic/region mismatch falls back to deterministic width/style ordering.
#[inline]
fn resolve_shared_grid_border_edge(
    a: Option<ResolvedBorderEdge>,
    b: Option<ResolvedBorderEdge>,
) -> Option<ResolvedBorderEdge> {
    let va = a.filter(|&e| e.is_visible());
    let vb = b.filter(|&e| e.is_visible());
    match (va, vb) {
        (None, None) => None,
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (Some(x), Some(y)) if x == y => Some(x),
        (Some(x), Some(y)) => {
            if (y.width_q26, y.style) > (x.width_q26, x.style) {
                Some(y)
            } else {
                Some(x)
            }
        }
    }
}

fn default_table_border_edge(
    cell: &RenderedTableCell,
    vis: Option<&TableCellVisualStyle>,
) -> ResolvedBorderEdge {
    let legacy = vis.map(|v| v.legacy_style).unwrap_or(cell.legacy_style);
    if legacy {
        ResolvedBorderEdge {
            style: BorderLineStyle::Solid,
            width_q26: pgx2_layout::FpPt::from_f32(1.0).0,
            rgba: 0x0000_00FF,
        }
    } else if cell.is_header && cell.shaded {
        ResolvedBorderEdge {
            style: BorderLineStyle::Solid,
            width_q26: pgx2_layout::FpPt::from_f32(0.75).0,
            rgba: 0x787C_80FF,
        }
    } else {
        ResolvedBorderEdge {
            style: BorderLineStyle::Solid,
            width_q26: pgx2_layout::FpPt::from_f32(0.5).0,
            rgba: 0xC4C4_C4FF,
        }
    }
}

fn resolved_cell_border_edge(
    cell: &RenderedTableCell,
    vis: Option<&TableCellVisualStyle>,
    side_idx: usize,
) -> Option<ResolvedBorderEdge> {
    if let Some(v) = vis {
        let has_any = v.borders.iter().any(Option::is_some);
        if has_any {
            return v.borders[side_idx]
                .map(ResolvedBorderEdge::from_table_edge)
                .filter(|&e| e.is_visible());
        }
    }
    Some(default_table_border_edge(cell, vis))
}

#[allow(clippy::too_many_arguments)]
fn draw_table_border_edge(
    canvas: &mut RasterCanvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    edge: ResolvedBorderEdge,
    q26_px: f32,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if !edge.is_visible() {
        return Ok(());
    }
    let col = color_from_rgba_u32(edge.rgba);
    let w_px = ((edge.width_q26 as f32) * q26_px).max(0.30);
    match edge.style {
        BorderLineStyle::None => Ok(()),
        BorderLineStyle::Solid | BorderLineStyle::Hairline => {
            let eff_w = if w_px.is_finite() { w_px.max(0.0) } else { 0.0 };
            if (y1 - y0).abs() <= 1.0e-4 {
                let lx = x0.min(x1);
                let rx = x0.max(x1);
                let (rx0, ry0, rw, rh) = if eff_w >= 0.95 {
                    if eff_w < 1.28 {
                        let thick = eff_w.round().max(1.0);
                        let top = (y0 - 0.5 * thick).round();
                        let sx0 = (lx - 0.5 * thick).round();
                        let sx1 = (rx + 0.5 * thick).round();
                        (sx0, top, (sx1 - sx0).max(1.0), thick)
                    } else {
                        let top = (y0 - 0.5 * eff_w).round();
                        let bot = (y0 + 0.5 * eff_w).round().max(top + 1.0);
                        let sx0 = (lx - 0.5 * eff_w).round();
                        let sx1 = (rx + 0.5 * eff_w).round().max(sx0 + 1.0);
                        (sx0, top, sx1 - sx0, bot - top)
                    }
                } else {
                    (lx, y0 - 0.5 * eff_w, (rx - lx).max(0.5), eff_w)
                };
                let rect = RasterPath2D::rect_px(rx0, ry0, rw, rh);
                canvas.fill_path(
                    &rect,
                    FillRule::NonZero,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )
            } else if (x1 - x0).abs() <= 1.0e-4 {
                let ty = y0.min(y1);
                let by = y0.max(y1);
                let (rx0, ry0, rw, rh) = if eff_w >= 0.95 {
                    if eff_w < 1.28 {
                        let thick = eff_w.round().max(1.0);
                        let left = (x0 - 0.5 * thick).round();
                        let sy0 = (ty - 0.5 * thick).round();
                        let sy1 = (by + 0.5 * thick).round();
                        (left, sy0, thick, (sy1 - sy0).max(1.0))
                    } else {
                        let left = (x0 - 0.5 * eff_w).round();
                        let right = (x0 + 0.5 * eff_w).round().max(left + 1.0);
                        let sy0 = (ty - 0.5 * eff_w).round();
                        let sy1 = (by + 0.5 * eff_w).round().max(sy0 + 1.0);
                        (left, sy0, right - left, sy1 - sy0)
                    }
                } else {
                    (x0 - 0.5 * eff_w, ty, eff_w, (by - ty).max(0.5))
                };
                let rect = RasterPath2D::rect_px(rx0, ry0, rw, rh);
                canvas.fill_path(
                    &rect,
                    FillRule::NonZero,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )
            } else {
                let mut p = RasterPath2D::with_capacity(2);
                p.move_to(x0, y0).line_to(x1, y1);
                canvas.stroke_path(
                    &p,
                    &StrokeStylePx::solid(eff_w),
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )
            }
        }
        BorderLineStyle::Dashed | BorderLineStyle::Dotted => {
            let mut p = RasterPath2D::with_capacity(2);
            p.move_to(x0, y0).line_to(x1, y1);
            let mut st = StrokeStylePx::solid(w_px);
            if edge.style == BorderLineStyle::Dotted {
                st.cap = LineCap::Round;
                st.join = LineJoin::Round;
                st.dash_segments_px = vec![(w_px * 0.5).max(0.5), (w_px * 2.0).max(1.5)];
            } else {
                st.cap = LineCap::Butt;
                st.join = LineJoin::Miter;
                st.dash_segments_px = vec![(w_px * 4.0).max(3.0), (w_px * 2.5).max(2.0)];
            }
            canvas.stroke_path(
                &p,
                &st,
                &PaintShader::Solid(col),
                BlendMode::SrcOver,
                budget,
            )
        }
        BorderLineStyle::Double => {
            let sub_w = (w_px / 3.0).max(0.5);
            let off = sub_w.max(1.0);
            if (y1 - y0).abs() <= 1.0e-4 {
                let lx = x0.min(x1);
                let rw = (x0.max(x1) - lx).max(0.5);
                let (thick, y_top, y_bot) = if sub_w >= 0.95 {
                    let t = sub_w.round().max(1.0);
                    let yt = (y0 - off - 0.5 * t).round();
                    let yb = (y0 + off - 0.5 * t).round().max(yt + t + 1.0);
                    (t, yt, yb)
                } else {
                    (sub_w, y0 - off - 0.5 * sub_w, y0 + off - 0.5 * sub_w)
                };
                let r_top = RasterPath2D::rect_px(lx, y_top, rw, thick);
                canvas.fill_path(
                    &r_top,
                    FillRule::NonZero,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )?;
                let r_bot = RasterPath2D::rect_px(lx, y_bot, rw, thick);
                canvas.fill_path(
                    &r_bot,
                    FillRule::NonZero,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )
            } else if (x1 - x0).abs() <= 1.0e-4 {
                let ty = y0.min(y1);
                let rh = (y0.max(y1) - ty).max(0.5);
                let (thick, x_left, x_right) = if sub_w >= 0.95 {
                    let t = sub_w.round().max(1.0);
                    let xl = (x0 - off - 0.5 * t).round();
                    let xr = (x0 + off - 0.5 * t).round().max(xl + t + 1.0);
                    (t, xl, xr)
                } else {
                    (sub_w, x0 - off - 0.5 * sub_w, x0 + off - 0.5 * sub_w)
                };
                let r_left = RasterPath2D::rect_px(x_left, ty, thick, rh);
                canvas.fill_path(
                    &r_left,
                    FillRule::NonZero,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )?;
                let r_right = RasterPath2D::rect_px(x_right, ty, thick, rh);
                canvas.fill_path(
                    &r_right,
                    FillRule::NonZero,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )
            } else if (y1 - y0).abs() <= (x1 - x0).abs() {
                draw_line_px(canvas, x0, y0 - off, x1, y1 - off, sub_w, col, budget)?;
                draw_line_px(canvas, x0, y0 + off, x1, y1 + off, sub_w, col, budget)
            } else {
                draw_line_px(canvas, x0 - off, y0, x1 - off, y1, sub_w, col, budget)?;
                draw_line_px(canvas, x0 + off, y0, x1 + off, y1, sub_w, col, budget)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_table_cell_image(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    cell_img: &TableCellInlineImageLayout,
    cur_cx: f32,
    cur_ry: f32,
    eff_cw: f32,
    eff_rh: f32,
    pad_l: f32,
    pad_t: f32,
    pad_r: f32,
    pad_b: f32,
    eff_align: CellAlign,
    v_align: BncVertAlign,
    q26_px: f32,
    media_cache: &mut BTreeMap<String, RasterImage>,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let Some(img) = resolve_inline_or_raw_image(
        &cell_img.asset_name,
        None,
        &page.raw_media_assets,
        media_cache,
        budget,
    ) else {
        return Ok(());
    };
    let avail_w = (eff_cw - pad_l - pad_r).max(4.0);
    let avail_h = (eff_rh - pad_t - pad_b).max(4.0);
    let raw_w = ((cell_img.width.0 as f32) * q26_px).max(2.0);
    let raw_h = ((cell_img.height.0 as f32) * q26_px).max(2.0);
    let scale = (avail_w / raw_w).min(avail_h / raw_h).min(1.0);
    let draw_w = raw_w * scale;
    let draw_h = raw_h * scale;
    let ix = match eff_align {
        CellAlign::Right => (cur_cx + eff_cw - pad_r - draw_w).max(cur_cx + pad_l),
        CellAlign::Center => cur_cx + 0.5 * (eff_cw - draw_w),
        CellAlign::Auto => cur_cx + pad_l,
    };
    let iy = match v_align {
        BncVertAlign::Top => cur_ry + pad_t,
        BncVertAlign::Bottom => (cur_ry + eff_rh - pad_b - draw_h).max(cur_ry + pad_t),
        BncVertAlign::Middle => cur_ry + 0.5 * (eff_rh - draw_h),
    };
    let dst = RectF32::from_xywh(ix, iy, draw_w, draw_h);
    if !cell_img.mask_verbs.is_empty() {
        let mut clip_path = RasterPath2D::with_capacity(cell_img.mask_verbs.len().min(1024));
        for verb in cell_img.mask_verbs.iter().take(1024) {
            match *verb {
                TableCellMaskVerbQ26::MoveTo(vx, vy) => {
                    clip_path.move_to(
                        ix + (vx.0 as f32) * q26_px * scale,
                        iy + (vy.0 as f32) * q26_px * scale,
                    );
                }
                TableCellMaskVerbQ26::LineTo(vx, vy) => {
                    clip_path.line_to(
                        ix + (vx.0 as f32) * q26_px * scale,
                        iy + (vy.0 as f32) * q26_px * scale,
                    );
                }
                TableCellMaskVerbQ26::CubicTo(x1, y1, x2, y2, vx, vy) => {
                    clip_path.cubic_to(
                        ix + (x1.0 as f32) * q26_px * scale,
                        iy + (y1.0 as f32) * q26_px * scale,
                        ix + (x2.0 as f32) * q26_px * scale,
                        iy + (y2.0 as f32) * q26_px * scale,
                        ix + (vx.0 as f32) * q26_px * scale,
                        iy + (vy.0 as f32) * q26_px * scale,
                    );
                }
                TableCellMaskVerbQ26::Close => {
                    clip_path.close();
                }
                _ => {}
            }
        }
        canvas.push_clip_path(&clip_path, FillRule::NonZero, budget)?;
        canvas.blit_rgba_image(img, dst, None, ImageFillTechnique::Stretch, 1.0, None);
        canvas.pop_clip();
    } else {
        canvas.blit_rgba_image(img, dst, None, ImageFillTechnique::ScaleToFit, 1.0, None);
    }
    Ok(())
}

struct StyledRichChunk {
    text: String,
    font_family: String,
    fsz_px: f32,
    bold: bool,
    italic: bool,
    fg: ColorRgba8,
    tracking_px: f32,
}

#[allow(clippy::too_many_arguments)]
fn measure_styled_chunk_px(
    page: &PageScene,
    chunk: &StyledRichChunk,
    q26_px: f32,
    force_procedural: bool,
) -> f32 {
    if chunk.text.is_empty() {
        return 0.0;
    }
    let base = measure_text_run_styled_px(
        page,
        &chunk.text,
        0.0,
        chunk.fsz_px,
        &chunk.font_family,
        chunk.bold,
        chunk.italic,
        false,
        0.0,
        q26_px,
        force_procedural,
    );
    if chunk.tracking_px.abs() > 0.01 {
        let count = chunk.text.chars().count();
        base + chunk.tracking_px * (count.saturating_sub(1) as f32)
    } else {
        base
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_rich_run_chunks(
    text: &str,
    font_family: &str,
    fsz_px: f32,
    bold: bool,
    italic: bool,
    fg: ColorRgba8,
    cap: TextCapitalization,
    tracking_milli_em: i32,
) -> Vec<StyledRichChunk> {
    let tracking_px = ((tracking_milli_em as f32) / 1000.0) * fsz_px;
    match cap {
        TextCapitalization::AllCaps => vec![StyledRichChunk {
            text: text.to_uppercase(),
            font_family: font_family.to_string(),
            fsz_px,
            bold,
            italic,
            fg,
            tracking_px,
        }],
        TextCapitalization::SmallCaps => {
            let mut out: Vec<StyledRichChunk> = Vec::new();
            let small_fsz = (fsz_px * 0.78).max(4.0);
            for ch in text.chars() {
                let is_lower = ch.is_lowercase();
                let ch_fsz = if is_lower { small_fsz } else { fsz_px };
                let up = if is_lower {
                    ch.to_uppercase().to_string()
                } else {
                    ch.to_string()
                };
                if let Some(last) = out.last_mut() {
                    if (last.fsz_px - ch_fsz).abs() < 0.05 {
                        last.text.push_str(&up);
                        continue;
                    }
                }
                out.push(StyledRichChunk {
                    text: up,
                    font_family: font_family.to_string(),
                    fsz_px: ch_fsz,
                    bold,
                    italic,
                    fg,
                    tracking_px,
                });
            }
            out
        }
        _ => vec![StyledRichChunk {
            text: text.to_string(),
            font_family: font_family.to_string(),
            fsz_px,
            bold,
            italic,
            fg,
            tracking_px,
        }],
    }
}

#[allow(clippy::too_many_arguments)]
fn render_table_cell_rich_paragraphs(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    rich_paragraphs: &[TableCellRichParagraphLayout],
    cur_cx: f32,
    cur_ry: f32,
    eff_cw: f32,
    eff_rh: f32,
    pad_l: f32,
    pad_t: f32,
    pad_r: f32,
    pad_b: f32,
    default_fsz: f32,
    default_family: &str,
    default_bold: bool,
    default_italic: bool,
    default_fg: ColorRgba8,
    eff_align: CellAlign,
    v_align: BncVertAlign,
    q26_px: f32,
    pt_px: f32,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    struct WrappedRichLine {
        chunks: Vec<StyledRichChunk>,
        max_fsz: f32,
        line_h: f32,
        width_px: f32,
        space_before_px: f32,
        space_after_px: f32,
        align: CellAlign,
    }

    let max_w = (eff_cw - pad_l - pad_r).max(8.0);
    let mut lines: Vec<WrappedRichLine> = Vec::new();

    for (p_idx, para) in rich_paragraphs.iter().enumerate() {
        let mut raw_chunks: Vec<StyledRichChunk> = Vec::new();
        for run in &para.runs {
            let r_fsz = run
                .font_size
                .map(|s| ((s.0 as f32) * q26_px).clamp(4.0, 128.0))
                .unwrap_or(default_fsz);
            let r_fam = run
                .font_family
                .as_deref()
                .filter(|f| !f.is_empty())
                .unwrap_or(default_family);
            let r_bold = run.bold.unwrap_or(default_bold);
            let r_italic = run.italic.unwrap_or(default_italic);
            let r_fg = run.fg_rgba.map(color_from_rgba_u32).unwrap_or(default_fg);
            raw_chunks.extend(expand_rich_run_chunks(
                &run.text,
                r_fam,
                r_fsz,
                r_bold,
                r_italic,
                r_fg,
                run.capitalization,
                run.tracking_milli_em,
            ));
        }
        if raw_chunks.is_empty() {
            continue;
        }
        let mult = ((para.line_spacing_milli as f32) / 1000.0).clamp(0.8, 3.0);
        let para_align = para.align.unwrap_or(eff_align);
        let sp_before = if p_idx == 0 {
            0.0
        } else {
            (para.space_before.0 as f32) * q26_px
        };
        let sp_after = (para.space_after.0 as f32) * q26_px;

        let total_w: f32 = raw_chunks
            .iter()
            .map(|c| measure_styled_chunk_px(page, c, q26_px, cfg.force_procedural_glyphs))
            .sum();
        if total_w <= max_w + 1.5 {
            let max_fsz = raw_chunks
                .iter()
                .map(|c| c.fsz_px)
                .fold(default_fsz.min(8.0), f32::max);
            let line_h = (max_fsz * 1.15 * mult).max(8.0);
            lines.push(WrappedRichLine {
                chunks: raw_chunks,
                max_fsz,
                line_h,
                width_px: total_w,
                space_before_px: sp_before,
                space_after_px: sp_after,
                align: para_align,
            });
        } else if para.runs.len() == 1 {
            let r = &para.runs[0];
            let r_fsz = r
                .font_size
                .map(|s| ((s.0 as f32) * q26_px).clamp(4.0, 128.0))
                .unwrap_or(default_fsz);
            let r_fam = r
                .font_family
                .as_deref()
                .filter(|f| !f.is_empty())
                .unwrap_or(default_family);
            let r_bold = r.bold.unwrap_or(default_bold);
            let r_italic = r.italic.unwrap_or(default_italic);
            let r_fg = r.fg_rgba.map(color_from_rgba_u32).unwrap_or(default_fg);
            let wrapped = wrap_cell_text_measured_px(
                page,
                &r.text,
                r_fsz,
                r_fam,
                r_bold,
                r_italic,
                max_w,
                q26_px,
                cfg.force_procedural_glyphs,
            );
            let w_len = wrapped.len();
            let line_h = (r_fsz * 1.15 * mult).max(8.0);
            for (wi, wline) in wrapped.into_iter().enumerate() {
                let wchunks = expand_rich_run_chunks(
                    &wline,
                    r_fam,
                    r_fsz,
                    r_bold,
                    r_italic,
                    r_fg,
                    r.capitalization,
                    r.tracking_milli_em,
                );
                let lw: f32 = wchunks
                    .iter()
                    .map(|c| measure_styled_chunk_px(page, c, q26_px, cfg.force_procedural_glyphs))
                    .sum();
                lines.push(WrappedRichLine {
                    chunks: wchunks,
                    max_fsz: r_fsz,
                    line_h,
                    width_px: lw,
                    space_before_px: if wi == 0 { sp_before } else { 0.0 },
                    space_after_px: if wi + 1 == w_len { sp_after } else { 0.0 },
                    align: para_align,
                });
            }
        } else {
            let mut cur_chunks: Vec<StyledRichChunk> = Vec::new();
            let mut cur_w = 0.0f32;
            let mut para_lines: Vec<WrappedRichLine> = Vec::new();

            let push_multi_line =
                |cur_chunks: &mut Vec<StyledRichChunk>,
                 cur_w: &mut f32,
                 para_lines: &mut Vec<WrappedRichLine>| {
                    if cur_chunks.is_empty() {
                        return;
                    }
                    let max_fsz = cur_chunks
                        .iter()
                        .map(|c| c.fsz_px)
                        .fold(default_fsz.min(8.0), f32::max);
                    let line_h = (max_fsz * 1.15 * mult).max(8.0);
                    para_lines.push(WrappedRichLine {
                        chunks: std::mem::take(cur_chunks),
                        max_fsz,
                        line_h,
                        width_px: *cur_w,
                        space_before_px: 0.0,
                        space_after_px: 0.0,
                        align: para_align,
                    });
                    *cur_w = 0.0;
                };

            for chunk in raw_chunks {
                let mut token_start = 0usize;
                let bytes = chunk.text.as_bytes();
                let mut ti = 0usize;
                let mut tokens: Vec<&str> = Vec::new();
                while ti < bytes.len() {
                    if bytes[ti] == b' ' || bytes[ti] == b'\t' {
                        tokens.push(&chunk.text[token_start..=ti]);
                        token_start = ti + 1;
                    }
                    ti += 1;
                }
                if token_start < chunk.text.len() {
                    tokens.push(&chunk.text[token_start..]);
                }
                for tok in tokens {
                    if tok.is_empty() {
                        continue;
                    }
                    let tok_chunk = StyledRichChunk {
                        text: tok.to_string(),
                        font_family: chunk.font_family.clone(),
                        fsz_px: chunk.fsz_px,
                        bold: chunk.bold,
                        italic: chunk.italic,
                        fg: chunk.fg,
                        tracking_px: chunk.tracking_px,
                    };
                    let tw = measure_styled_chunk_px(
                        page,
                        &tok_chunk,
                        q26_px,
                        cfg.force_procedural_glyphs,
                    );
                    if !cur_chunks.is_empty() && cur_w + tw > max_w {
                        push_multi_line(&mut cur_chunks, &mut cur_w, &mut para_lines);
                    }
                    if tw > max_w && cur_chunks.is_empty() {
                        let mut acc = String::new();
                        let mut acc_w = 0.0f32;
                        for ch in tok.chars() {
                            let one = StyledRichChunk {
                                text: ch.to_string(),
                                font_family: chunk.font_family.clone(),
                                fsz_px: chunk.fsz_px,
                                bold: chunk.bold,
                                italic: chunk.italic,
                                fg: chunk.fg,
                                tracking_px: chunk.tracking_px,
                            };
                            let cw = measure_styled_chunk_px(
                                page,
                                &one,
                                q26_px,
                                cfg.force_procedural_glyphs,
                            );
                            if !acc.is_empty() && acc_w + cw > max_w {
                                cur_chunks.push(StyledRichChunk {
                                    text: std::mem::take(&mut acc),
                                    font_family: chunk.font_family.clone(),
                                    fsz_px: chunk.fsz_px,
                                    bold: chunk.bold,
                                    italic: chunk.italic,
                                    fg: chunk.fg,
                                    tracking_px: chunk.tracking_px,
                                });
                                cur_w = acc_w;
                                push_multi_line(&mut cur_chunks, &mut cur_w, &mut para_lines);
                                acc_w = 0.0;
                            }
                            acc.push(ch);
                            acc_w += cw;
                        }
                        if !acc.is_empty() {
                            cur_chunks.push(StyledRichChunk {
                                text: acc,
                                font_family: chunk.font_family.clone(),
                                fsz_px: chunk.fsz_px,
                                bold: chunk.bold,
                                italic: chunk.italic,
                                fg: chunk.fg,
                                tracking_px: chunk.tracking_px,
                            });
                            cur_w += acc_w;
                        }
                    } else {
                        cur_chunks.push(tok_chunk);
                        cur_w += tw;
                    }
                }
            }
            push_multi_line(&mut cur_chunks, &mut cur_w, &mut para_lines);
            if let Some(first) = para_lines.first_mut() {
                first.space_before_px = sp_before;
            }
            if let Some(last) = para_lines.last_mut() {
                last.space_after_px = sp_after;
            }
            lines.extend(para_lines);
        }
    }
    if lines.is_empty() {
        return Ok(());
    }
    if let Some(last) = lines.last_mut() {
        last.space_after_px = 0.0;
    }
    let total_h: f32 = lines
        .iter()
        .map(|l| l.space_before_px + l.line_h + l.space_after_px)
        .sum();
    let mut cur_y = match v_align {
        BncVertAlign::Top => cur_ry + pad_t,
        BncVertAlign::Bottom => (cur_ry + eff_rh - pad_b - total_h).max(cur_ry + pad_t),
        BncVertAlign::Middle => cur_ry + 0.5 * (eff_rh - total_h),
    };
    let right_inset = pad_r + 0.75 * pt_px;
    for line in &lines {
        cur_y += line.space_before_px;
        let baseline = snap_baseline_px(cur_y + 0.90 * line.max_fsz, line.max_fsz, pt_px);
        let mut x_cursor = match line.align {
            CellAlign::Right => (cur_cx + eff_cw - right_inset - line.width_px).max(cur_cx + 3.0),
            CellAlign::Center => (cur_cx + 0.5 * (eff_cw - line.width_px)).max(cur_cx + 3.0),
            CellAlign::Auto => cur_cx + pad_l,
        };
        for chunk in &line.chunks {
            if chunk.tracking_px.abs() > 0.01 {
                let mut buf = [0u8; 4];
                for ch in chunk.text.chars() {
                    let s = ch.encode_utf8(&mut buf);
                    let adv = render_text_run_styled(
                        canvas,
                        page,
                        s,
                        x_cursor,
                        baseline,
                        chunk.fsz_px,
                        &chunk.font_family,
                        chunk.bold,
                        chunk.italic,
                        false,
                        0.0,
                        chunk.fg,
                        cfg.force_procedural_glyphs,
                        budget,
                    )?;
                    x_cursor = adv + chunk.tracking_px;
                }
            } else {
                let adv = render_text_run_styled(
                    canvas,
                    page,
                    &chunk.text,
                    x_cursor,
                    baseline,
                    chunk.fsz_px,
                    &chunk.font_family,
                    chunk.bold,
                    chunk.italic,
                    false,
                    0.0,
                    chunk.fg,
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
                x_cursor = adv;
            }
        }
        cur_y += line.line_h + line.space_after_px;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_table_slice(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    x: pgx2_layout::FpPt,
    y: pgx2_layout::FpPt,
    col_widths: &[pgx2_layout::FpPt],
    rows: &[RenderedTableRow],
    cfg: &RasterConfig,
    media_cache: &mut BTreeMap<String, RasterImage>,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if rows.is_empty() {
        return Ok(());
    }
    let q26_px = canvas.q26_to_px();
    let pt_px = canvas.pt_to_px();
    let tx = (x.0 as f32) * q26_px;
    let ty = (y.0 as f32) * q26_px;
    let col_count = col_widths
        .len()
        .max(rows.iter().map(|r| r.cells.len()).max().unwrap_or(0));
    if col_count == 0 {
        return Ok(());
    }
    let col_px: Vec<f32> = (0..col_count)
        .map(|ci| {
            col_widths
                .get(ci)
                .map(|w| (w.0 as f32) * q26_px)
                .unwrap_or(96.0)
        })
        .collect();
    let mut col_x_px = Vec::with_capacity(col_count + 1);
    let mut acc_x = tx;
    for &cw in &col_px {
        col_x_px.push(acc_x);
        acc_x += cw;
    }
    col_x_px.push(acc_x);

    let row_px: Vec<f32> = rows.iter().map(|r| (r.height.0 as f32) * q26_px).collect();
    let mut row_y_px = Vec::with_capacity(rows.len() + 1);
    let mut acc_y = ty;
    for &rh in &row_px {
        row_y_px.push(acc_y);
        acc_y += rh;
    }
    row_y_px.push(acc_y);

    let rows_u32 = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    let cols_u32 = u32::try_from(col_count).unwrap_or(u32::MAX);
    budget.check_table_cells(rows_u32, cols_u32)?;
    let mut owner: Vec<Vec<Option<usize>>> = vec![vec![None; col_count]; rows.len()];
    let mut cell_spans: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (ri, r) in rows.iter().enumerate() {
        for ci in 0..r.cells.len().min(col_count) {
            if owner[ri][ci].is_some() {
                continue;
            }
            let vis = r.cell_visuals.get(ci);
            let rs = vis
                .map(|v| v.row_span.max(1) as usize)
                .unwrap_or(1)
                .min(rows.len() - ri);
            let cs = vis
                .map(|v| v.col_span.max(1) as usize)
                .unwrap_or(1)
                .min(col_count - ci);
            let span_idx = cell_spans.len();
            for occ_r in owner.iter_mut().skip(ri).take(rs) {
                for slot in occ_r.iter_mut().skip(ci).take(cs) {
                    *slot = Some(span_idx);
                }
            }
            cell_spans.push((ri, ci, rs, cs));
        }
    }

    for &(ri, ci, rs, cs) in &cell_spans {
        let cell = &rows[ri].cells[ci];
        let vis = rows[ri].cell_visuals.get(ci);
        let cur_cx = col_x_px[ci];
        let cur_ry = row_y_px[ri];
        let eff_cw = col_x_px[ci + cs] - cur_cx;
        let eff_rh = row_y_px[ri + rs] - cur_ry;

        let bg_c = if let Some(rgba) = vis.and_then(|v| v.bg_fill_rgba) {
            color_from_rgba_u32(rgba)
        } else if cell.legacy_style {
            if cell.is_header || vis.is_some_and(|v| v.is_header_col) {
                ColorRgba8::rgb(176, 179, 178)
            } else {
                ColorRgba8::WHITE
            }
        } else if cell.is_header || vis.is_some_and(|v| v.is_header_col && !v.is_footer_row) {
            if cell.shaded {
                ColorRgba8::rgb(186, 188, 188)
            } else {
                ColorRgba8::rgb(235, 238, 242)
            }
        } else if cell.shaded {
            ColorRgba8::rgb(248, 249, 251)
        } else {
            ColorRgba8::WHITE
        };
        if bg_c.a > 0 {
            let cell_rect = RasterPath2D::rect_px(cur_cx, cur_ry, eff_cw, eff_rh);
            canvas.fill_path(
                &cell_rect,
                FillRule::NonZero,
                &PaintShader::Solid(bg_c),
                BlendMode::SrcOver,
                budget,
            )?;
        }
    }

    let edge_for_owner = |cell_r: usize,
                          cell_c: usize,
                          span_opt: Option<usize>,
                          side_idx: usize|
     -> Option<ResolvedBorderEdge> {
        let idx = span_opt?;
        let (ori_r, ori_c, _, _) = cell_spans[idx];
        if let Some(vis) = rows
            .get(cell_r)
            .and_then(|row| row.cell_visuals.get(cell_c))
        {
            if vis.borders.iter().any(Option::is_some) {
                if let Some(edge) = vis.borders[side_idx] {
                    let res = ResolvedBorderEdge::from_table_edge(edge);
                    return res.is_visible().then_some(res);
                }
                if (cell_r, cell_c) == (ori_r, ori_c) {
                    return None;
                }
            }
        }
        let cell = rows.get(ori_r)?.cells.get(ori_c)?;
        let vis = rows[ori_r].cell_visuals.get(ori_c);
        resolved_cell_border_edge(cell, vis, side_idx)
    };

    for r_line in 0..=rows.len() {
        let y_pos = row_y_px[r_line];
        let mut run_start: Option<usize> = None;
        let mut run_edge: Option<ResolvedBorderEdge> = None;
        for c in 0..col_count {
            let above = if r_line > 0 {
                owner[r_line - 1][c]
            } else {
                None
            };
            let below = if r_line < rows.len() {
                owner[r_line][c]
            } else {
                None
            };
            let winner = if above.is_some() && above == below {
                None
            } else {
                let top_e = if r_line < rows.len() {
                    edge_for_owner(r_line, c, below, 0)
                } else {
                    None
                };
                let bot_e = if r_line > 0 {
                    edge_for_owner(r_line - 1, c, above, 2)
                } else {
                    None
                };
                resolve_shared_grid_border_edge(top_e, bot_e)
            };
            if winner != run_edge {
                if let (Some(c0), Some(edge)) = (run_start, run_edge) {
                    draw_table_border_edge(
                        canvas,
                        col_x_px[c0],
                        y_pos,
                        col_x_px[c],
                        y_pos,
                        edge,
                        q26_px,
                        budget,
                    )?;
                }
                run_start = winner.map(|_| c);
                run_edge = winner;
            }
        }
        if let (Some(c0), Some(edge)) = (run_start, run_edge) {
            draw_table_border_edge(
                canvas,
                col_x_px[c0],
                y_pos,
                col_x_px[col_count],
                y_pos,
                edge,
                q26_px,
                budget,
            )?;
        }
    }

    for c_line in 0..=col_count {
        let x_pos = col_x_px[c_line];
        let mut run_start: Option<usize> = None;
        let mut run_edge: Option<ResolvedBorderEdge> = None;
        for r in 0..rows.len() {
            let left = if c_line > 0 {
                owner[r][c_line - 1]
            } else {
                None
            };
            let right = if c_line < col_count {
                owner[r][c_line]
            } else {
                None
            };
            let winner = if left.is_some() && left == right {
                None
            } else {
                let left_side = if c_line < col_count {
                    edge_for_owner(r, c_line, right, 3)
                } else {
                    None
                };
                let right_side = if c_line > 0 {
                    edge_for_owner(r, c_line - 1, left, 1)
                } else {
                    None
                };
                resolve_shared_grid_border_edge(left_side, right_side)
            };
            if winner != run_edge {
                if let (Some(r0), Some(edge)) = (run_start, run_edge) {
                    draw_table_border_edge(
                        canvas,
                        x_pos,
                        row_y_px[r0],
                        x_pos,
                        row_y_px[r],
                        edge,
                        q26_px,
                        budget,
                    )?;
                }
                run_start = winner.map(|_| r);
                run_edge = winner;
            }
        }
        if let (Some(r0), Some(edge)) = (run_start, run_edge) {
            draw_table_border_edge(
                canvas,
                x_pos,
                row_y_px[r0],
                x_pos,
                row_y_px[rows.len()],
                edge,
                q26_px,
                budget,
            )?;
        }
    }

    for &(ri, ci, rs, cs) in &cell_spans {
        let cell = &rows[ri].cells[ci];
        let vis = rows[ri].cell_visuals.get(ci);
        let cur_cx = col_x_px[ci];
        let cur_ry = row_y_px[ri];
        let eff_cw = col_x_px[ci + cs] - cur_cx;
        let eff_rh = row_y_px[ri + rs] - cur_ry;

        let (pad_l, pad_t, pad_r, pad_b) = vis
            .map(|v| {
                (
                    (v.padding[0].0 as f32) * q26_px,
                    (v.padding[1].0 as f32) * q26_px,
                    (v.padding[2].0 as f32) * q26_px,
                    (v.padding[3].0 as f32) * q26_px,
                )
            })
            .unwrap_or((6.0 * pt_px, 4.0 * pt_px, 6.0 * pt_px, 4.0 * pt_px));
        let v_align = vis.map(|v| v.v_align).unwrap_or(BncVertAlign::Middle);
        let eff_align = if vis.is_some_and(|v| v.explicit_left) {
            CellAlign::Auto
        } else {
            cell.align
        };

        let cell_clip = IntRectPx::new(
            cur_cx.floor() as i32,
            cur_ry.floor() as i32,
            (cur_cx + eff_cw).ceil() as i32,
            (cur_ry + eff_rh).ceil() as i32,
        );
        canvas.push_clip_rect(cell_clip);
        let cell_res: Result<(), RasterError> = (|| {
            if let Some(cell_img) = vis.and_then(|v| v.cell_image.as_ref()) {
                render_table_cell_image(
                    canvas,
                    page,
                    cell_img,
                    cur_cx,
                    cur_ry,
                    eff_cw,
                    eff_rh,
                    pad_l,
                    pad_t,
                    pad_r,
                    pad_b,
                    eff_align,
                    v_align,
                    q26_px,
                    media_cache,
                    budget,
                )?;
            }

            let clean_display: String = cell.display.chars().filter(|&c| c != '\u{FFFC}').collect();
            if clean_display.trim().is_empty() {
                return Ok(());
            }

            let fsz = vis
                .map(|v| ((v.font_size.0 as f32) * q26_px).clamp(4.0, 128.0))
                .unwrap_or(10.0 * pt_px);
            let font_family = vis
                .map(|v| v.font_family.as_str())
                .filter(|f| !f.is_empty())
                .unwrap_or("HelveticaNeue");
            let bold = vis.map(|v| v.bold).unwrap_or(cell.bold || cell.is_header);
            let italic = vis.is_some_and(|v| v.italic);
            let fg = vis
                .and_then(|v| v.fg_rgba)
                .map(color_from_rgba_u32)
                .unwrap_or_else(|| ColorRgba8::rgb(0, 0, 0));

            if let Some(rich_paras) = vis.map(|v| &v.rich_paragraphs).filter(|p| !p.is_empty()) {
                render_table_cell_rich_paragraphs(
                    canvas,
                    page,
                    rich_paras,
                    cur_cx,
                    cur_ry,
                    eff_cw,
                    eff_rh,
                    pad_l,
                    pad_t,
                    pad_r,
                    pad_b,
                    fsz,
                    font_family,
                    bold,
                    italic,
                    fg,
                    eff_align,
                    v_align,
                    q26_px,
                    pt_px,
                    cfg,
                    budget,
                )?;
                if is_formula_error_display(&clean_display) {
                    render_formula_error_badge(
                        canvas, cur_cx, cur_ry, eff_cw, eff_rh, None, pt_px, budget,
                    )?;
                }
                return Ok(());
            }

            if let Some(widget) = detect_control_widget_from_display(&clean_display) {
                render_cell_control_widget(
                    canvas,
                    page,
                    &widget,
                    RectF32::from_xywh(cur_cx, cur_ry, eff_cw, eff_rh),
                    pad_l,
                    pad_r,
                    fsz,
                    fg,
                    pt_px,
                    cfg,
                    budget,
                )?;
                return Ok(());
            }

            if let Some((sym, amt)) = split_accounting_tab(&clean_display) {
                let line_step = (fsz * 1.15).max(8.0);
                let first_base = match v_align {
                    BncVertAlign::Top => cur_ry + pad_t + 1.01 * fsz,
                    BncVertAlign::Bottom => {
                        (cur_ry + eff_rh - pad_b - line_step + 0.88 * fsz).max(cur_ry + 0.88 * fsz)
                    }
                    BncVertAlign::Middle => cur_ry + 0.5 * (eff_rh - line_step) + 0.91 * fsz,
                };
                let right_inset = if cell.legacy_style {
                    pad_r
                } else {
                    pad_r + 0.75 * pt_px
                };
                render_accounting_cell_parts(
                    canvas,
                    page,
                    sym,
                    amt,
                    cur_cx,
                    eff_cw,
                    pad_l,
                    right_inset,
                    snap_baseline_px(first_base, fsz, pt_px),
                    fsz,
                    font_family,
                    bold,
                    italic,
                    fg,
                    q26_px,
                    cfg,
                    budget,
                )?;
                return Ok(());
            }

            let max_w = (eff_cw - pad_l - pad_r).max(8.0);
            let cell_lines = wrap_cell_text_measured_px(
                page,
                &clean_display,
                fsz,
                font_family,
                bold,
                italic,
                max_w,
                q26_px,
                cfg.force_procedural_glyphs,
            );
            let line_step = (fsz * 1.15).max(8.0);
            let avail_h = (eff_rh - pad_t.min(2.0) - pad_b.min(2.0)).max(line_step);
            let max_visible = (avail_h / line_step).floor().max(1.0) as usize;
            let vis_count = cell_lines.len().min(max_visible);
            let block_h = (vis_count as f32) * line_step;
            let first_base = match v_align {
                BncVertAlign::Top => cur_ry + pad_t + 1.01 * fsz,
                BncVertAlign::Bottom => {
                    (cur_ry + eff_rh - pad_b - block_h + 0.88 * fsz).max(cur_ry + 0.88 * fsz)
                }
                BncVertAlign::Middle => {
                    let base_k = if cell.legacy_style
                        || font_family.contains("AppleSDGothic")
                        || font_family == "HelveticaNeue"
                    {
                        0.91
                    } else {
                        1.02
                    };
                    cur_ry + 0.5 * (eff_rh - block_h) + base_k * fsz
                }
            };

            for (li, ctext) in cell_lines.iter().take(vis_count).enumerate() {
                let line_w = measure_text_run_styled_px(
                    page,
                    ctext,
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
                let right_inset = if cell.legacy_style {
                    pad_r
                } else {
                    pad_r + 0.75 * pt_px
                };
                let tx_pos = match eff_align {
                    CellAlign::Right => (cur_cx + eff_cw - right_inset - line_w).max(cur_cx + 3.0),
                    CellAlign::Center => (cur_cx + 0.5 * (eff_cw - line_w)).max(cur_cx + 3.0),
                    CellAlign::Auto => cur_cx + pad_l,
                };
                let cell_baseline =
                    snap_baseline_px(first_base + (li as f32) * line_step, fsz, pt_px);
                let _ = render_text_run_styled(
                    canvas,
                    page,
                    ctext,
                    tx_pos,
                    cell_baseline,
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
            }
            if is_formula_error_display(&clean_display) {
                render_formula_error_badge(
                    canvas, cur_cx, cur_ry, eff_cw, eff_rh, None, pt_px, budget,
                )?;
            }
            Ok(())
        })();
        canvas.pop_clip_rect();
        cell_res?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_line_px(
    canvas: &mut RasterCanvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width_px: f32,
    color: ColorRgba8,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let mut p = RasterPath2D::with_capacity(2);
    p.move_to(x0, y0).line_to(x1, y1);
    canvas.stroke_path(
        &p,
        &StrokeStylePx::solid(width_px.max(0.75)),
        &PaintShader::Solid(color),
        BlendMode::SrcOver,
        budget,
    )
}

type ParsedBezierPath = (RasterPath2D, bool, Option<(f32, f32, f32, f32)>);

/// Tokenizes an SVG/IWA Bezier path string into command letters and numeric strings.
fn tokenize_pages_bezier(d: &str) -> Vec<&str> {
    let bytes = d.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            out.push(&d[i..i + 1]);
            i += 1;
            continue;
        }
        let start = i;
        if b == b'+' || b == b'-' {
            i += 1;
        }
        let mut seen_dot = false;
        let mut seen_exp = false;
        while i < bytes.len() {
            let c = bytes[i];
            if c.is_ascii_digit() {
                i += 1;
            } else if c == b'.' && !seen_dot && !seen_exp {
                seen_dot = true;
                i += 1;
            } else if (c == b'e' || c == b'E') && !seen_exp {
                seen_exp = true;
                i += 1;
                if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if i > start {
            out.push(&d[start..i]);
        } else {
            i += 1;
        }
    }
    out
}

/// Parses an IWA / SVG-style Bezier path (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `Q/q`, `Z/z`) in local
/// shape point coordinates into a `RasterPath2D`, returning `(path, is_open, first_segment)`.
pub(crate) fn parse_pages_bezier_to_raster_path(
    d: &str,
    fx: f32,
    fy: f32,
    pt_px: f32,
) -> Option<ParsedBezierPath> {
    let tokens = tokenize_pages_bezier(d);
    if tokens.is_empty() {
        return None;
    }
    let mut path = RasterPath2D::new();
    let mut i = 0usize;
    let mut cmd = "";
    let mut cur_x = fx;
    let mut cur_y = fy;
    let mut sub_start_x = fx;
    let mut sub_start_y = fy;
    let mut has_started = false;
    let mut has_close = false;
    let mut segment_count = 0usize;
    let mut first_seg: Option<(f32, f32, f32, f32)> = None;

    while i < tokens.len() {
        let tok = tokens[i];
        if matches!(
            tok,
            "M" | "m" | "L" | "l" | "H" | "h" | "V" | "v" | "C" | "c" | "Q" | "q" | "Z" | "z"
        ) {
            cmd = tok;
            i += 1;
            if cmd == "Z" || cmd == "z" {
                path.close();
                cur_x = sub_start_x;
                cur_y = sub_start_y;
                has_close = true;
            }
            continue;
        }
        match cmd {
            "M" | "m" => {
                let x = tokens.get(i)?.parse::<f32>().ok()?;
                let y = tokens.get(i + 1)?.parse::<f32>().ok()?;
                i += 2;
                let (px, py) = if cmd == "m" && has_started {
                    (cur_x + x * pt_px, cur_y + y * pt_px)
                } else {
                    (fx + x * pt_px, fy + y * pt_px)
                };
                path.move_to(px, py);
                cur_x = px;
                cur_y = py;
                sub_start_x = px;
                sub_start_y = py;
                has_started = true;
                cmd = if cmd == "m" { "l" } else { "L" };
            }
            "L" | "l" => {
                let x = tokens.get(i)?.parse::<f32>().ok()?;
                let y = tokens.get(i + 1)?.parse::<f32>().ok()?;
                i += 2;
                let (px, py) = if cmd == "l" {
                    (cur_x + x * pt_px, cur_y + y * pt_px)
                } else {
                    (fx + x * pt_px, fy + y * pt_px)
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, px, py));
                }
                path.line_to(px, py);
                cur_x = px;
                cur_y = py;
                segment_count += 1;
            }
            "H" | "h" => {
                let x = tokens.get(i)?.parse::<f32>().ok()?;
                i += 1;
                let px = if cmd == "h" {
                    cur_x + x * pt_px
                } else {
                    fx + x * pt_px
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, px, cur_y));
                }
                path.line_to(px, cur_y);
                cur_x = px;
                segment_count += 1;
            }
            "V" | "v" => {
                let y = tokens.get(i)?.parse::<f32>().ok()?;
                i += 1;
                let py = if cmd == "v" {
                    cur_y + y * pt_px
                } else {
                    fy + y * pt_px
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, cur_x, py));
                }
                path.line_to(cur_x, py);
                cur_y = py;
                segment_count += 1;
            }
            "Q" | "q" => {
                let cx = tokens.get(i)?.parse::<f32>().ok()?;
                let cy = tokens.get(i + 1)?.parse::<f32>().ok()?;
                let x = tokens.get(i + 2)?.parse::<f32>().ok()?;
                let y = tokens.get(i + 3)?.parse::<f32>().ok()?;
                i += 4;
                let (pcx, pcy, px, py) = if cmd == "q" {
                    (
                        cur_x + cx * pt_px,
                        cur_y + cy * pt_px,
                        cur_x + x * pt_px,
                        cur_y + y * pt_px,
                    )
                } else {
                    (
                        fx + cx * pt_px,
                        fy + cy * pt_px,
                        fx + x * pt_px,
                        fy + y * pt_px,
                    )
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, pcx, pcy));
                }
                path.quad_to(pcx, pcy, px, py);
                cur_x = px;
                cur_y = py;
                segment_count += 1;
            }
            "C" | "c" => {
                let x1 = tokens.get(i)?.parse::<f32>().ok()?;
                let y1 = tokens.get(i + 1)?.parse::<f32>().ok()?;
                let x2 = tokens.get(i + 2)?.parse::<f32>().ok()?;
                let y2 = tokens.get(i + 3)?.parse::<f32>().ok()?;
                let x3 = tokens.get(i + 4)?.parse::<f32>().ok()?;
                let y3 = tokens.get(i + 5)?.parse::<f32>().ok()?;
                i += 6;
                let (px1, py1, px2, py2, px3, py3) = if cmd == "c" {
                    (
                        cur_x + x1 * pt_px,
                        cur_y + y1 * pt_px,
                        cur_x + x2 * pt_px,
                        cur_y + y2 * pt_px,
                        cur_x + x3 * pt_px,
                        cur_y + y3 * pt_px,
                    )
                } else {
                    (
                        fx + x1 * pt_px,
                        fy + y1 * pt_px,
                        fx + x2 * pt_px,
                        fy + y2 * pt_px,
                        fx + x3 * pt_px,
                        fy + y3 * pt_px,
                    )
                };
                if first_seg.is_none() {
                    first_seg = Some((cur_x, cur_y, px1, py1));
                }
                path.cubic_to(px1, py1, px2, py2, px3, py3);
                cur_x = px3;
                cur_y = py3;
                segment_count += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    if segment_count == 0 {
        return None;
    }
    let close_tol = 0.5 * pt_px.max(1.0);
    let geom_closed = segment_count >= 2
        && (cur_x - sub_start_x).abs() <= close_tol
        && (cur_y - sub_start_y).abs() <= close_tol;
    let is_open = !has_close && !geom_closed;
    if !has_close && geom_closed {
        path.close();
    }
    Some((path, is_open, first_seg))
}

#[cfg(test)]
mod table_border_render_tests {
    use super::*;
    use pgx2_layout::FpPt;
    use pgx2_model::{BorderStroke, CellBorderBox, PagesTable};

    #[test]
    fn merged_outer_edges_from_non_origin_cells_and_dashed_double_strokes_render() {
        let mut tbl = PagesTable::new(
            pgx2_wire::ObjectId(1),
            pgx2_wire::ObjectId(2),
            pgx2_wire::ObjectId(3),
            pgx2_wire::ObjectId(4),
            pgx2_wire::ObjectId(5),
            0,
            "MergedBorders",
            2,
            2,
        );
        tbl.set_merge_span(0, 0, 2, 2);
        let none = BorderStroke::none();
        let red_double = BorderStroke::double(3.0, 0xFF00_00FF);
        let blue_dashed = BorderStroke::dashed(2.0, 0x0000_FFFF);
        tbl.set_cell_borders(0, 0, CellBorderBox::all(none));
        tbl.set_cell_borders(
            0,
            1,
            CellBorderBox::from_edges(Some(none), Some(red_double), Some(none), Some(none)),
        );
        tbl.set_cell_borders(
            1,
            0,
            CellBorderBox::from_edges(Some(none), Some(none), Some(blue_dashed), Some(none)),
        );
        tbl.set_cell_borders(
            1,
            1,
            CellBorderBox::from_edges(Some(none), Some(red_double), Some(blue_dashed), Some(none)),
        );

        let cell = RenderedTableCell {
            display: String::new(),
            align: CellAlign::Auto,
            bold: false,
            shaded: false,
            is_header: false,
            legacy_style: false,
        };
        let rows = vec![
            RenderedTableRow {
                height: FpPt::from_f32(30.0),
                cells: vec![cell.clone(), cell.clone()],
                cell_visuals: vec![
                    TableCellVisualStyle::from_resolved(tbl.resolved_cell_visual(0, 0)),
                    TableCellVisualStyle::from_resolved(tbl.resolved_cell_visual(0, 1)),
                ],
            },
            RenderedTableRow {
                height: FpPt::from_f32(30.0),
                cells: vec![cell.clone(), cell],
                cell_visuals: vec![
                    TableCellVisualStyle::from_resolved(tbl.resolved_cell_visual(1, 0)),
                    TableCellVisualStyle::from_resolved(tbl.resolved_cell_visual(1, 1)),
                ],
            },
        ];

        let budget = SecurityBudget::strict_default();
        let mut canvas = RasterCanvas::new_rgba(160, 120, 72, ColorRgba8::WHITE, &budget).unwrap();
        let mut doc = pgx2_model::PagesDocument::new_blank_korean_a4(" ").unwrap();
        let scene = pgx2_layout::paginate_document(&mut doc, &pgx2_layout::LayoutConfig::default())
            .unwrap();
        let page = &scene.pages[0];
        let col_widths = vec![FpPt::from_f32(50.0), FpPt::from_f32(50.0)];
        let cfg = RasterConfig::default();
        let mut media_cache = BTreeMap::new();
        render_table_slice(
            &mut canvas,
            page,
            FpPt::from_f32(10.0),
            FpPt::from_f32(10.0),
            &col_widths,
            &rows,
            &cfg,
            &mut media_cache,
            &budget,
        )
        .unwrap();

        let mut red_pixels = 0usize;
        let mut blue_pixels = 0usize;
        for chunk in canvas.rgba.as_chunks::<4>().0 {
            if chunk[0] > 200 && chunk[1] < 50 && chunk[2] < 50 {
                red_pixels += 1;
            }
            if chunk[2] > 200 && chunk[0] < 50 && chunk[1] < 50 {
                blue_pixels += 1;
            }
        }
        assert!(
            red_pixels > 20,
            "merged right outer edge from non-origin cells must render red double stroke"
        );
        assert!(
            blue_pixels > 10,
            "merged bottom outer edge from non-origin cells must render blue dashed stroke"
        );
    }
}
