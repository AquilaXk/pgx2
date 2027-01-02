#![forbid(unsafe_code)]

//! Unified PDF 1.7 table renderer consuming `TableCellVisualStyle` sidecars for
//! exact parity with `pgx2-raster`: fills, shared gridline border mediation, merges,
//! cell clip rects, inline `cell_image` with vector clip masks, multi-run `rich_paragraphs`,
//! `TST.CellSpecArchive` vector controls, formula error `!` badges, and table titles.

use crate::content_stream::PdfContentStream;
use crate::font_cmap::PdfFontTable;
use crate::objects::{PdfDocumentBuilder, PdfError};
use crate::writer::{resolve_pdf_media_image, PageResourceCollector};
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{ColorRgba8, FillRule, LineCap, LineJoin};
use pgx2_image::RasterImage;
use pgx2_layout::{
    BncVertAlign, BorderLineStyle, FpPt, PageScene, RenderedTableCell, RenderedTableRow,
    TableCellBorderEdge, TableCellInlineImageLayout, TableCellMaskVerbQ26,
    TableCellRichParagraphLayout, TableCellVisualStyle,
};
use pgx2_model::{CellAlign, TextCapitalization};
use std::collections::BTreeMap;

/// Converts a packed `0xRRGGBBAA` `u32` color into [`ColorRgba8`].
#[inline]
pub(crate) fn rgba_u32_to_color(rgba: u32) -> ColorRgba8 {
    ColorRgba8::rgba(
        ((rgba >> 24) & 0xFF) as u8,
        ((rgba >> 16) & 0xFF) as u8,
        ((rgba >> 8) & 0xFF) as u8,
        (rgba & 0xFF) as u8,
    )
}

/// Vector cell control widget variants corresponding to `TST.CellSpecArchive` (`DataStore.f21`).
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub(crate) enum PdfCellControlWidget {
    Checkbox { checked: bool },
    StarRating { filled: u32, max_stars: u32 },
    Slider { fraction: f32 },
    Stepper { label: String },
    PopUpMenu { label: String },
}

/// Mediated gridline border descriptor comparing adjacent cells consistently with `pgx2-raster`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolvedBorderEdge {
    style: BorderLineStyle,
    width_q26: i32,
    rgba: u32,
}

impl ResolvedBorderEdge {
    #[inline]
    fn from_table_edge(e: TableCellBorderEdge) -> Self {
        Self {
            style: e.style,
            width_q26: e.width.0,
            rgba: e.rgba,
        }
    }

    #[inline]
    fn is_visible(self) -> bool {
        self.style != BorderLineStyle::None && self.width_q26 > 0 && (self.rgba & 0xFF) > 0
    }

    #[inline]
    fn style_priority(self) -> u8 {
        match self.style {
            BorderLineStyle::None => 0,
            BorderLineStyle::Hairline => 1,
            BorderLineStyle::Dotted => 2,
            BorderLineStyle::Dashed => 3,
            BorderLineStyle::Solid => 4,
            BorderLineStyle::Double => 5,
        }
    }
}

/// Resolves a shared gridline between two adjacent cell border edges (stronger width/style wins).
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
            if (y.width_q26, y.style_priority()) > (x.width_q26, x.style_priority()) {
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
            width_q26: FpPt::from_f32(1.0).0,
            rgba: 0x0000_00FF,
        }
    } else if cell.is_header && cell.shaded {
        ResolvedBorderEdge {
            style: BorderLineStyle::Solid,
            width_q26: FpPt::from_f32(0.75).0,
            rgba: 0x787C_80FF,
        }
    } else {
        ResolvedBorderEdge {
            style: BorderLineStyle::Solid,
            width_q26: FpPt::from_f32(0.5).0,
            rgba: 0xCBD5_E1FF,
        }
    }
}

fn resolved_cell_border_edge(
    cell: &RenderedTableCell,
    vis: Option<&TableCellVisualStyle>,
    side_idx: usize,
) -> Option<ResolvedBorderEdge> {
    if let Some(v) = vis {
        if v.borders.iter().any(Option::is_some) {
            return v.borders[side_idx]
                .map(ResolvedBorderEdge::from_table_edge)
                .filter(|&e| e.is_visible());
        }
    }
    Some(default_table_border_edge(cell, vis))
}

/// Resolved geometry for a non-covered (potentially merged) table cell.
struct ResolvedCellBox<'a> {
    row_idx: usize,
    col_idx: usize,
    row_span: usize,
    col_span: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    cell: &'a RenderedTableCell,
    visual: Option<&'a TableCellVisualStyle>,
}

/// Emits a `PagePrimitive::TableSlice` into `cs` using `TableCellVisualStyle` sidecars,
/// shared gridline border mediation, cell clip rects, inline images, rich paragraphs,
/// cell controls, and formula error `!` badges.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_table_slice(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    media_cache: &mut BTreeMap<String, RasterImage>,
    page: &PageScene,
    x: FpPt,
    y: FpPt,
    col_widths: &[FpPt],
    rows: &[RenderedTableRow],
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    if rows.is_empty() {
        return Ok(());
    }
    let tx = x.to_f32();
    let ty = y.to_f32();
    let num_cols = col_widths
        .len()
        .max(rows.iter().map(|r| r.cells.len()).max().unwrap_or(0));
    if num_cols == 0 {
        return Ok(());
    }
    let rows_u32 = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    let cols_u32 = u32::try_from(num_cols).unwrap_or(u32::MAX);
    budget.check_table_cells(rows_u32, cols_u32)?;

    let mut col_offsets = Vec::with_capacity(num_cols + 1);
    let mut cx_acc = 0.0f32;
    col_offsets.push(0.0);
    for ci in 0..num_cols {
        let cw = col_widths
            .get(ci)
            .map(|w| w.to_f32().max(4.0))
            .unwrap_or(96.0);
        cx_acc += cw;
        col_offsets.push(cx_acc);
    }

    let mut row_offsets = Vec::with_capacity(rows.len() + 1);
    let mut ry_acc = 0.0f32;
    row_offsets.push(0.0);
    for r in rows {
        let rh = r.height.to_f32().max(4.0);
        ry_acc += rh;
        row_offsets.push(ry_acc);
    }

    let mut owner: Vec<Vec<Option<usize>>> = vec![vec![None; num_cols]; rows.len()];
    let mut resolved_cells: Vec<ResolvedCellBox<'_>> = Vec::with_capacity(rows.len() * num_cols);

    for (ri, row) in rows.iter().enumerate() {
        for (ci, cell) in row.cells.iter().enumerate() {
            if ci >= num_cols || owner[ri][ci].is_some() {
                continue;
            }
            let visual = row.cell_visuals.get(ci);
            let row_span = visual
                .map(|v| (v.row_span.max(1)) as usize)
                .unwrap_or(1)
                .min(rows.len() - ri);
            let col_span = visual
                .map(|v| (v.col_span.max(1)) as usize)
                .unwrap_or(1)
                .min(num_cols - ci);

            let span_idx = resolved_cells.len();
            for occ_row in owner.iter_mut().skip(ri).take(row_span) {
                for slot in occ_row.iter_mut().skip(ci).take(col_span) {
                    *slot = Some(span_idx);
                }
            }

            let bx = tx + col_offsets[ci];
            let by = ty + row_offsets[ri];
            let bw = col_offsets[ci + col_span] - col_offsets[ci];
            let bh = row_offsets[ri + row_span] - row_offsets[ri];

            resolved_cells.push(ResolvedCellBox {
                row_idx: ri,
                col_idx: ci,
                row_span,
                col_span,
                x: bx,
                y: by,
                w: bw,
                h: bh,
                cell,
                visual,
            });
        }
    }

    for cb in &resolved_cells {
        let bg = resolve_cell_bg_color(cb.cell, cb.visual);
        if bg.a > 0 {
            cs.save_state();
            if bg.a < 254 {
                if let Some(gs) = res.ensure_opacity_gs(doc, bg.a, budget)? {
                    cs.set_ext_gstate(&gs);
                }
            }
            cs.set_fill_color(bg);
            cs.rect_topdown(cb.x, cb.y, cb.w, cb.h);
            cs.fill(FillRule::NonZero);
            cs.restore_state();
        }
    }

    emit_mediated_table_borders(
        doc,
        cs,
        res,
        tx,
        ty,
        &col_offsets,
        &row_offsets,
        rows,
        &owner,
        &resolved_cells,
        budget,
    )?;

    for cb in &resolved_cells {
        let _ = (cb.row_idx, cb.col_idx, cb.row_span, cb.col_span);
        emit_cell_contents(doc, cs, res, fonts, media_cache, page, cb, budget)?;
    }

    Ok(())
}

/// Emits a table title banner above `(x, y)` spanning `width` points.
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub(crate) fn emit_pdf_table_title(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    x: f32,
    y_top: f32,
    width: f32,
    height: f32,
    title: &str,
    font_family: &str,
    font_size_pt: f32,
    fg_rgba: u32,
    bg_rgba: Option<u32>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let trimmed = title.trim();
    if trimmed.is_empty() || width <= 2.0 || height <= 2.0 {
        return Ok(());
    }
    let fsz = font_size_pt.clamp(6.0, 48.0);
    let fg = rgba_u32_to_color(fg_rgba);
    cs.save_state();
    cs.rect_topdown(x, y_top, width, height);
    cs.clip(FillRule::NonZero);
    if let Some(bg_u32) = bg_rgba {
        let bg = rgba_u32_to_color(bg_u32);
        if bg.a > 0 {
            if bg.a < 254 {
                if let Some(gs) = res.ensure_opacity_gs(doc, bg.a, budget)? {
                    cs.set_ext_gstate(&gs);
                }
            }
            cs.set_fill_color(bg);
            cs.rect_topdown(x, y_top, width, height);
            cs.fill(FillRule::NonZero);
        }
    }
    if fg.a > 0 {
        if fg.a < 254 {
            if let Some(gs) = res.ensure_opacity_gs(doc, fg.a, budget)? {
                cs.set_ext_gstate(&gs);
            }
        }
        let fam = if font_family.is_empty() {
            "HelveticaNeue"
        } else {
            font_family
        };
        let baseline = y_top + 0.5 * (height - fsz).max(0.0) + 0.82 * fsz;
        let _ = cs.draw_styled_text_run_topdown(
            fonts,
            trimmed,
            fam,
            x + 2.0,
            baseline,
            fsz,
            true,
            false,
            false,
            fg,
            0.0,
        );
    }
    cs.restore_state();
    Ok(())
}

/// Emits shared horizontal and vertical gridlines by mediating adjacent cell edges and coalescing
/// consecutive identical runs, preventing double-drawn interior seams and preserving merged outlines.
#[allow(clippy::too_many_arguments)]
fn emit_mediated_table_borders(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    tx: f32,
    ty: f32,
    col_offsets: &[f32],
    row_offsets: &[f32],
    rows: &[RenderedTableRow],
    owner: &[Vec<Option<usize>>],
    resolved_cells: &[ResolvedCellBox<'_>],
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let num_rows = rows.len();
    let num_cols = col_offsets.len().saturating_sub(1);

    let edge_for_owner = |cell_r: usize,
                          cell_c: usize,
                          span_opt: Option<usize>,
                          side_idx: usize|
     -> Option<ResolvedBorderEdge> {
        let idx = span_opt?;
        let cb = &resolved_cells[idx];
        if let Some(vis) = rows
            .get(cell_r)
            .and_then(|row| row.cell_visuals.get(cell_c))
        {
            if vis.borders.iter().any(Option::is_some) {
                if let Some(edge) = vis.borders[side_idx] {
                    let res_e = ResolvedBorderEdge::from_table_edge(edge);
                    return res_e.is_visible().then_some(res_e);
                }
                if (cell_r, cell_c) == (cb.row_idx, cb.col_idx) {
                    return None;
                }
            }
        }
        resolved_cell_border_edge(cb.cell, cb.visual, side_idx)
    };

    for r_line in 0..=num_rows {
        let y_pos = ty + row_offsets[r_line];
        let mut run_start: Option<usize> = None;
        let mut run_edge: Option<ResolvedBorderEdge> = None;
        for c in 0..num_cols {
            let above = if r_line > 0 {
                owner[r_line - 1][c]
            } else {
                None
            };
            let below = if r_line < num_rows {
                owner[r_line][c]
            } else {
                None
            };
            let winner = if above.is_some() && above == below {
                None
            } else {
                let top_e = if r_line < num_rows {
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
                    emit_resolved_border_edge(
                        doc,
                        cs,
                        res,
                        edge,
                        tx + col_offsets[c0],
                        y_pos,
                        tx + col_offsets[c],
                        y_pos,
                        true,
                        budget,
                    )?;
                }
                run_start = winner.map(|_| c);
                run_edge = winner;
            }
        }
        if let (Some(c0), Some(edge)) = (run_start, run_edge) {
            emit_resolved_border_edge(
                doc,
                cs,
                res,
                edge,
                tx + col_offsets[c0],
                y_pos,
                tx + col_offsets[num_cols],
                y_pos,
                true,
                budget,
            )?;
        }
    }

    for c_line in 0..=num_cols {
        let x_pos = tx + col_offsets[c_line];
        let mut run_start: Option<usize> = None;
        let mut run_edge: Option<ResolvedBorderEdge> = None;
        for r in 0..num_rows {
            let left = if c_line > 0 {
                owner[r][c_line - 1]
            } else {
                None
            };
            let right = if c_line < num_cols {
                owner[r][c_line]
            } else {
                None
            };
            let winner = if left.is_some() && left == right {
                None
            } else {
                let left_side = if c_line < num_cols {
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
                    emit_resolved_border_edge(
                        doc,
                        cs,
                        res,
                        edge,
                        x_pos,
                        ty + row_offsets[r0],
                        x_pos,
                        ty + row_offsets[r],
                        false,
                        budget,
                    )?;
                }
                run_start = winner.map(|_| r);
                run_edge = winner;
            }
        }
        if let (Some(r0), Some(edge)) = (run_start, run_edge) {
            emit_resolved_border_edge(
                doc,
                cs,
                res,
                edge,
                x_pos,
                ty + row_offsets[r0],
                x_pos,
                ty + row_offsets[num_rows],
                false,
                budget,
            )?;
        }
    }

    Ok(())
}

/// Resolves the cell background color from `TableCellVisualStyle`, falling back to raster's palette.
fn resolve_cell_bg_color(
    cell: &RenderedTableCell,
    visual: Option<&TableCellVisualStyle>,
) -> ColorRgba8 {
    if let Some(bg_u32) = visual.and_then(|v| v.bg_fill_rgba) {
        return rgba_u32_to_color(bg_u32);
    }
    let legacy = visual.map(|v| v.legacy_style).unwrap_or(cell.legacy_style);
    let is_hdr = visual.map(|v| v.is_header_row).unwrap_or(cell.is_header);
    if legacy {
        if is_hdr {
            ColorRgba8::rgb(188, 188, 188)
        } else {
            ColorRgba8::WHITE
        }
    } else if is_hdr {
        if cell.shaded {
            ColorRgba8::rgb(186, 188, 188)
        } else {
            ColorRgba8::rgb(235, 238, 242)
        }
    } else if cell.shaded {
        ColorRgba8::rgb(248, 249, 251)
    } else {
        ColorRgba8::WHITE
    }
}

/// Emits one styled table border edge (solid, hairline, dashed, dotted, double, or none).
#[allow(clippy::too_many_arguments)]
fn emit_resolved_border_edge(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    edge: ResolvedBorderEdge,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    is_horiz: bool,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    if !edge.is_visible() {
        return Ok(());
    }
    let col = rgba_u32_to_color(edge.rgba);
    let raw_w = FpPt(edge.width_q26).to_f32();
    let style_code = edge.style.code_char();
    let sw = match style_code {
        'H' => raw_w.clamp(0.25, 0.5),
        _ => raw_w.max(0.25),
    };

    cs.save_state();
    if col.a < 254 {
        if let Some(gs) = res.ensure_opacity_gs(doc, col.a, budget)? {
            cs.set_ext_gstate(&gs);
        }
    }
    cs.set_stroke_color(col);

    match style_code {
        'T' => {
            cs.set_line_width(sw);
            cs.set_line_cap(LineCap::Round);
            cs.set_dash(&[0.001, (sw * 2.2).max(2.0)]);
            cs.move_to(x0, y0);
            cs.line_to(x1, y1);
            cs.stroke();
        }
        'A' => {
            cs.set_line_width(sw);
            cs.set_dash(&[(sw * 4.0).max(3.5), (sw * 2.5).max(2.5)]);
            cs.move_to(x0, y0);
            cs.line_to(x1, y1);
            cs.stroke();
        }
        'D' => {
            let line_w = (sw * 0.4).max(0.45);
            let off = (sw * 0.45).max(0.8);
            cs.set_line_width(line_w);
            if is_horiz {
                cs.move_to(x0, y0 - off);
                cs.line_to(x1, y1 - off);
                cs.move_to(x0, y0 + off);
                cs.line_to(x1, y1 + off);
            } else {
                cs.move_to(x0 - off, y0);
                cs.line_to(x1 - off, y1);
                cs.move_to(x0 + off, y0);
                cs.line_to(x1 + off, y1);
            }
            cs.stroke();
        }
        _ => {
            cs.set_line_width(sw);
            cs.move_to(x0, y0);
            cs.line_to(x1, y1);
            cs.stroke();
        }
    }
    cs.restore_state();
    Ok(())
}

/// Detects whether a cell display string represents a formula evaluation error (`#DIV/0!`, etc.).
fn is_formula_error_display(text: &str) -> bool {
    let t = text.trim();
    matches!(
        t,
        "#DIV/0!" | "#VALUE!" | "#REF!" | "#NAME?" | "#N/A" | "#ERROR!" | "#NUM!" | "#NULL!"
    ) || (t.starts_with('#') && t.len() >= 4 && (t.ends_with('!') || t.ends_with('?')))
}

/// Detects checkbox or star-rating control widgets formatted into `cell.display`.
fn detect_cell_control_from_display(text: &str) -> Option<PdfCellControlWidget> {
    let t = text.trim();
    match t {
        "☑" => return Some(PdfCellControlWidget::Checkbox { checked: true }),
        "☐" => return Some(PdfCellControlWidget::Checkbox { checked: false }),
        _ => {}
    }
    let count = t.chars().count();
    if (1..=10).contains(&count) && t.chars().all(|c| c == '★' || c == '☆') {
        let filled = t.chars().filter(|&c| c == '★').count() as u32;
        return Some(PdfCellControlWidget::StarRating {
            filled,
            max_stars: count as u32,
        });
    }
    None
}

/// Emits a red `!` formula error badge triangle in the top-left corner of a cell.
pub(crate) fn emit_pdf_formula_error_badge(
    cs: &mut PdfContentStream,
    fonts: &mut PdfFontTable,
    cell_x: f32,
    cell_y: f32,
    cell_w: f32,
    cell_h: f32,
) {
    let badge_sz = cell_w.min(cell_h).clamp(6.0, 11.0);
    let bx = cell_x + 1.5;
    let by = cell_y + 1.5;
    let cx = bx + 0.5 * badge_sz;
    cs.save_state();
    cs.set_fill_color(ColorRgba8::rgb(220, 38, 38));
    cs.move_to(cx, by);
    cs.line_to(bx + badge_sz, by + badge_sz);
    cs.line_to(bx, by + badge_sz);
    cs.close_path();
    cs.fill(FillRule::NonZero);
    let fsz = (badge_sz * 0.72).max(4.5);
    let ew = fonts.measure_text_width_pt("!", "HelveticaNeue", fsz, true, false, false, 0.0);
    let _ = cs.draw_styled_text_run_topdown(
        fonts,
        "!",
        "HelveticaNeue",
        cx - 0.5 * ew,
        by + badge_sz - 1.2,
        fsz,
        true,
        false,
        false,
        ColorRgba8::WHITE,
        0.0,
    );
    cs.restore_state();
}

/// Emits a crisp vector representation of a `TST.CellSpecArchive` cell control widget inside
/// `(cell_x, cell_y, cell_w, cell_h)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_cell_control_widget(
    cs: &mut PdfContentStream,
    fonts: &mut PdfFontTable,
    widget: &PdfCellControlWidget,
    cell_x: f32,
    cell_y: f32,
    cell_w: f32,
    cell_h: f32,
    pad: [f32; 4],
    fg: ColorRgba8,
) {
    cs.save_state();
    match widget {
        PdfCellControlWidget::Checkbox { checked } => {
            let sz = (cell_h - pad[1] - pad[3]).clamp(7.0, 11.0);
            let bx = cell_x + 0.5 * (cell_w - sz);
            let by = cell_y + 0.5 * (cell_h - sz);
            if *checked {
                cs.set_fill_color(ColorRgba8::rgb(37, 99, 235));
                cs.rounded_rect_topdown(bx, by, sz, sz, 2.0);
                cs.fill(FillRule::NonZero);
                cs.set_stroke_color(ColorRgba8::WHITE);
                cs.set_line_width((sz * 0.16).max(1.1));
                cs.set_line_cap(LineCap::Round);
                cs.set_line_join(LineJoin::Round);
                cs.move_to(bx + sz * 0.22, by + sz * 0.53);
                cs.line_to(bx + sz * 0.43, by + sz * 0.74);
                cs.line_to(bx + sz * 0.78, by + sz * 0.28);
                cs.stroke();
            } else {
                cs.set_fill_color(ColorRgba8::WHITE);
                cs.rounded_rect_topdown(bx, by, sz, sz, 2.0);
                cs.fill(FillRule::NonZero);
                cs.set_stroke_color(ColorRgba8::rgb(148, 163, 184));
                cs.set_line_width(0.85);
                cs.rounded_rect_topdown(bx, by, sz, sz, 2.0);
                cs.stroke();
            }
        }
        PdfCellControlWidget::StarRating { filled, max_stars } => {
            let n = (*max_stars).clamp(1, 10) as usize;
            let avail_w = (cell_w - pad[0] - pad[2]).max(10.0);
            let r_outer = ((avail_w / (n as f32 * 2.3)).min((cell_h - 4.0) * 0.42)).clamp(2.5, 6.0);
            let r_inner = r_outer * 0.42;
            let step = r_outer * 2.25;
            let total_w = step * (n.saturating_sub(1) as f32) + r_outer * 2.0;
            let start_cx = cell_x + 0.5 * (cell_w - total_w) + r_outer;
            let cy = cell_y + 0.5 * cell_h;
            for i in 0..n {
                let cx = start_cx + (i as f32) * step;
                append_5point_star_path(cs, cx, cy, r_outer, r_inner);
                if (i as u32) < *filled {
                    cs.set_fill_color(ColorRgba8::rgb(245, 158, 11));
                    cs.fill(FillRule::NonZero);
                } else {
                    cs.set_stroke_color(ColorRgba8::rgb(203, 213, 225));
                    cs.set_line_width(0.7);
                    cs.stroke();
                }
            }
        }
        PdfCellControlWidget::Slider { fraction } => {
            let frac = fraction.clamp(0.0, 1.0);
            let track_x = cell_x + pad[0].max(4.0);
            let track_w = (cell_w - pad[0].max(4.0) - pad[2].max(4.0)).max(12.0);
            let track_h = 3.0f32;
            let cy = cell_y + 0.5 * cell_h;
            cs.set_fill_color(ColorRgba8::rgb(203, 213, 225));
            cs.rounded_rect_topdown(track_x, cy - 0.5 * track_h, track_w, track_h, 1.5);
            cs.fill(FillRule::NonZero);
            if frac > 0.01 {
                cs.set_fill_color(ColorRgba8::rgb(37, 99, 235));
                cs.rounded_rect_topdown(track_x, cy - 0.5 * track_h, track_w * frac, track_h, 1.5);
                cs.fill(FillRule::NonZero);
            }
            let thumb_r = 4.0f32.min(cell_h * 0.35).max(2.5);
            let thumb_x = track_x + track_w * frac;
            cs.set_fill_color(ColorRgba8::WHITE);
            cs.ellipse_topdown(thumb_x, cy, thumb_r, thumb_r);
            cs.fill(FillRule::NonZero);
            cs.set_stroke_color(ColorRgba8::rgb(100, 116, 139));
            cs.set_line_width(0.8);
            cs.ellipse_topdown(thumb_x, cy, thumb_r, thumb_r);
            cs.stroke();
        }
        PdfCellControlWidget::Stepper { label } => {
            let box_w = 11.0f32.min(cell_w * 0.3);
            let box_h = (cell_h - 4.0).clamp(8.0, 16.0);
            let bx = cell_x + cell_w - pad[2].max(2.0) - box_w;
            let by = cell_y + 0.5 * (cell_h - box_h);
            if !label.is_empty() {
                let _ = cs.draw_styled_text_run_topdown(
                    fonts,
                    label,
                    "HelveticaNeue",
                    cell_x + pad[0].max(3.0),
                    cell_y + 0.5 * cell_h + 3.2,
                    9.5,
                    false,
                    false,
                    false,
                    fg,
                    0.0,
                );
            }
            cs.set_fill_color(ColorRgba8::rgb(241, 245, 249));
            cs.rounded_rect_topdown(bx, by, box_w, box_h, 2.0);
            cs.fill(FillRule::NonZero);
            cs.set_stroke_color(ColorRgba8::rgb(148, 163, 184));
            cs.set_line_width(0.65);
            cs.rounded_rect_topdown(bx, by, box_w, box_h, 2.0);
            cs.stroke();
            let mx = bx + 0.5 * box_w;
            let mid_y = by + 0.5 * box_h;
            cs.move_to(bx, mid_y);
            cs.line_to(bx + box_w, mid_y);
            cs.stroke();
            cs.set_fill_color(ColorRgba8::rgb(71, 85, 105));
            cs.move_to(mx, by + 2.0);
            cs.line_to(mx + 2.5, mid_y - 1.5);
            cs.line_to(mx - 2.5, mid_y - 1.5);
            cs.close_path();
            cs.fill(FillRule::NonZero);
            cs.move_to(mx, by + box_h - 2.0);
            cs.line_to(mx + 2.5, mid_y + 1.5);
            cs.line_to(mx - 2.5, mid_y + 1.5);
            cs.close_path();
            cs.fill(FillRule::NonZero);
        }
        PdfCellControlWidget::PopUpMenu { label } => {
            if !label.is_empty() {
                let _ = cs.draw_styled_text_run_topdown(
                    fonts,
                    label,
                    "HelveticaNeue",
                    cell_x + pad[0].max(3.0),
                    cell_y + 0.5 * cell_h + 3.2,
                    9.5,
                    false,
                    false,
                    false,
                    fg,
                    0.0,
                );
            }
            let cx = cell_x + cell_w - pad[2].max(3.0) - 4.0;
            let cy = cell_y + 0.5 * cell_h;
            cs.set_fill_color(ColorRgba8::rgb(100, 116, 139));
            cs.move_to(cx, cy - 3.5);
            cs.line_to(cx + 2.6, cy - 0.8);
            cs.line_to(cx - 2.6, cy - 0.8);
            cs.close_path();
            cs.fill(FillRule::NonZero);
            cs.move_to(cx, cy + 3.5);
            cs.line_to(cx + 2.6, cy + 0.8);
            cs.line_to(cx - 2.6, cy + 0.8);
            cs.close_path();
            cs.fill(FillRule::NonZero);
        }
    }
    cs.restore_state();
}

fn append_5point_star_path(
    cs: &mut PdfContentStream,
    cx: f32,
    cy: f32,
    r_outer: f32,
    r_inner: f32,
) {
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { r_outer } else { r_inner };
        let px = cx + r * angle.cos();
        let py = cy + r * angle.sin();
        if i == 0 {
            cs.move_to(px, py);
        } else {
            cs.line_to(px, py);
        }
    }
    cs.close_path();
}

/// Emits all foreground contents of a single cell wrapped inside a strict cell clip rect:
/// inline `cell_image`, `TST.CellSpecArchive` controls, formula error `!` badge,
/// `rich_paragraphs`, or plain wrapped text.
#[allow(clippy::too_many_arguments)]
fn emit_cell_contents(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    media_cache: &mut BTreeMap<String, RasterImage>,
    page: &PageScene,
    cb: &ResolvedCellBox<'_>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let (font_family, fsz, bold, italic, fg, pad, align, v_align) = match cb.visual {
        Some(vis) => {
            let fg_c = vis
                .fg_rgba
                .map(rgba_u32_to_color)
                .unwrap_or(ColorRgba8::rgb(0, 0, 0));
            let resolved_align = if vis.explicit_left {
                CellAlign::Auto
            } else if vis.align != CellAlign::Auto {
                vis.align
            } else {
                cb.cell.align
            };
            (
                if vis.font_family.is_empty() {
                    "HelveticaNeue"
                } else {
                    vis.font_family.as_str()
                },
                vis.font_size_pt().clamp(4.0, 96.0),
                vis.bold || cb.cell.bold || cb.cell.is_header,
                vis.italic,
                fg_c,
                vis.padding_pt(),
                resolved_align,
                vis.v_align,
            )
        }
        None => (
            "HelveticaNeue",
            10.0f32,
            cb.cell.bold || cb.cell.is_header,
            false,
            ColorRgba8::rgb(0, 0, 0),
            [6.0, 4.0, 6.0, 4.0],
            cb.cell.align,
            BncVertAlign::Middle,
        ),
    };

    let has_img = cb.visual.and_then(|v| v.cell_image.as_ref()).is_some();
    let has_rich = cb.visual.is_some_and(|v| !v.rich_paragraphs.is_empty());
    let clean_display: String = cb
        .cell
        .display
        .chars()
        .filter(|&c| c != '\u{FFFC}')
        .collect();
    let has_text = !clean_display.trim().is_empty();

    if !has_img && !has_rich && !has_text {
        return Ok(());
    }

    cs.save_state();
    cs.rect_topdown(
        cb.x + 0.5,
        cb.y + 0.5,
        (cb.w - 1.0).max(1.0),
        (cb.h - 1.0).max(1.0),
    );
    cs.clip(FillRule::NonZero);

    if let Some(cell_img) = cb.visual.and_then(|v| v.cell_image.as_ref()) {
        emit_table_cell_image(
            doc,
            cs,
            res,
            media_cache,
            page,
            cell_img,
            cb,
            pad,
            align,
            v_align,
            budget,
        )?;
    }

    if let Some(rich_paras) = cb
        .visual
        .map(|v| v.rich_paragraphs.as_slice())
        .filter(|p| !p.is_empty())
    {
        emit_table_cell_rich_paragraphs(
            doc,
            cs,
            res,
            fonts,
            rich_paras,
            cb,
            pad,
            font_family,
            fsz,
            bold,
            italic,
            fg,
            align,
            v_align,
            budget,
        )?;
        cs.restore_state();
        return Ok(());
    }

    if has_text {
        if let Some(ctrl) = detect_cell_control_from_display(&clean_display) {
            emit_pdf_cell_control_widget(cs, fonts, &ctrl, cb.x, cb.y, cb.w, cb.h, pad, fg);
            cs.restore_state();
            return Ok(());
        }

        let is_err = is_formula_error_display(&clean_display);
        let eff_fg = if is_err && cb.visual.and_then(|v| v.fg_rgba).is_none() {
            ColorRgba8::rgb(220, 38, 38)
        } else {
            fg
        };

        if is_err {
            emit_pdf_formula_error_badge(cs, fonts, cb.x, cb.y, cb.w, cb.h);
        }

        if eff_fg.a > 0 {
            let pad_l = if is_err {
                pad[0].max(1.0).max(13.5)
            } else {
                pad[0].max(1.0)
            };
            let pad_t = pad[1].max(1.0);
            let pad_r = pad[2].max(1.0);
            let pad_b = pad[3].max(1.0);
            let avail_w = (cb.w - pad_l - pad_r).max(6.0);
            let wrapped = wrap_cell_text_pt(
                fonts,
                &clean_display,
                font_family,
                fsz,
                bold,
                italic,
                avail_w,
            );
            if !wrapped.is_empty() {
                let line_step = (fsz * 1.18).max(6.0);
                let avail_h = (cb.h - pad_t - pad_b).max(line_step);
                let max_visible = (avail_h / line_step).floor().max(1.0) as usize;
                let vis_count = wrapped.len().min(max_visible);
                let block_h = (vis_count as f32) * line_step;

                let first_baseline = match v_align {
                    BncVertAlign::Top => cb.y + pad_t + 0.82 * fsz,
                    BncVertAlign::Bottom => cb.y + cb.h - pad_b - block_h + 0.82 * fsz,
                    BncVertAlign::Middle => {
                        cb.y + pad_t + 0.5 * (avail_h - block_h).max(0.0) + 0.82 * fsz
                    }
                };

                if eff_fg.a < 254 {
                    if let Some(gs) = res.ensure_opacity_gs(doc, eff_fg.a, budget)? {
                        cs.set_ext_gstate(&gs);
                    }
                }

                for (li, line_text) in wrapped.iter().take(vis_count).enumerate() {
                    let est_w = fonts.measure_text_width_pt(
                        line_text,
                        font_family,
                        fsz,
                        bold,
                        italic,
                        false,
                        0.0,
                    );
                    let tx_pos = match align {
                        CellAlign::Right => (cb.x + cb.w - pad_r - est_w).max(cb.x + pad_l),
                        CellAlign::Center => {
                            (cb.x + pad_l + 0.5 * (avail_w - est_w)).max(cb.x + pad_l)
                        }
                        CellAlign::Auto => cb.x + pad_l,
                    };
                    let baseline = first_baseline + (li as f32) * line_step;
                    let _ = cs.draw_styled_text_run_topdown(
                        fonts,
                        line_text,
                        font_family,
                        tx_pos,
                        baseline,
                        fsz,
                        bold,
                        italic,
                        false,
                        eff_fg,
                        0.0,
                    );
                }
            }
        }
    }

    cs.restore_state();
    Ok(())
}

/// Emits an inline `TableCellInlineImageLayout` inside the clipped cell with optional vector mask.
#[allow(clippy::too_many_arguments)]
fn emit_table_cell_image(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    media_cache: &mut BTreeMap<String, RasterImage>,
    page: &PageScene,
    cell_img: &TableCellInlineImageLayout,
    cb: &ResolvedCellBox<'_>,
    pad: [f32; 4],
    align: CellAlign,
    v_align: BncVertAlign,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let Some(img) = resolve_pdf_media_image(
        &cell_img.asset_name,
        None,
        &page.raw_media_assets,
        media_cache,
        budget,
    ) else {
        return Ok(());
    };
    let im_name = res.register_raster_image(doc, img, budget)?;
    let pad_l = pad[0].max(1.0);
    let pad_t = pad[1].max(1.0);
    let pad_r = pad[2].max(1.0);
    let pad_b = pad[3].max(1.0);
    let avail_w = (cb.w - pad_l - pad_r).max(4.0);
    let avail_h = (cb.h - pad_t - pad_b).max(4.0);
    let raw_w = cell_img.width.to_f32().max(2.0);
    let raw_h = cell_img.height.to_f32().max(2.0);
    let scale = (avail_w / raw_w).min(avail_h / raw_h).min(1.0);
    let draw_w = raw_w * scale;
    let draw_h = raw_h * scale;

    let ix = match align {
        CellAlign::Right => (cb.x + cb.w - pad_r - draw_w).max(cb.x + pad_l),
        CellAlign::Center => cb.x + 0.5 * (cb.w - draw_w),
        CellAlign::Auto => cb.x + pad_l,
    };
    let iy = match v_align {
        BncVertAlign::Top => cb.y + pad_t,
        BncVertAlign::Bottom => (cb.y + cb.h - pad_b - draw_h).max(cb.y + pad_t),
        BncVertAlign::Middle => cb.y + 0.5 * (cb.h - draw_h),
    };

    if !cell_img.mask_verbs.is_empty() {
        cs.save_state();
        for verb in cell_img.mask_verbs.iter().take(1024) {
            match *verb {
                TableCellMaskVerbQ26::MoveTo(vx, vy) => {
                    cs.move_to(ix + vx.to_f32() * scale, iy + vy.to_f32() * scale);
                }
                TableCellMaskVerbQ26::LineTo(vx, vy) => {
                    cs.line_to(ix + vx.to_f32() * scale, iy + vy.to_f32() * scale);
                }
                TableCellMaskVerbQ26::CubicTo(x1, y1, x2, y2, vx, vy) => {
                    cs.cubic_to(
                        ix + x1.to_f32() * scale,
                        iy + y1.to_f32() * scale,
                        ix + x2.to_f32() * scale,
                        iy + y2.to_f32() * scale,
                        ix + vx.to_f32() * scale,
                        iy + vy.to_f32() * scale,
                    );
                }
                TableCellMaskVerbQ26::Close => cs.close_path(),
                _ => {}
            }
        }
        cs.clip(FillRule::NonZero);
        cs.draw_image_xobject(&im_name, ix, iy, draw_w, draw_h);
        cs.restore_state();
    } else {
        cs.draw_image_xobject(&im_name, ix, iy, draw_w, draw_h);
    }
    Ok(())
}

struct PdfRichChunk {
    text: String,
    font_family: String,
    fsz_pt: f32,
    bold: bool,
    italic: bool,
    fg: ColorRgba8,
    tracking_pt: f32,
}

fn transform_capitalization(text: &str, cap: TextCapitalization) -> String {
    match cap {
        TextCapitalization::AllCaps | TextCapitalization::SmallCaps => text.to_uppercase(),
        TextCapitalization::Title => {
            let mut out = String::with_capacity(text.len());
            let mut prev_sep = true;
            for ch in text.chars() {
                if ch.is_whitespace() || ch == '-' || ch == '/' {
                    out.push(ch);
                    prev_sep = true;
                } else if prev_sep {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                    prev_sep = false;
                } else {
                    out.push(ch);
                }
            }
            out
        }
        _ => text.to_string(),
    }
}

fn measure_pdf_rich_chunk(fonts: &PdfFontTable, chunk: &PdfRichChunk) -> f32 {
    let base_w = fonts.measure_text_width_pt(
        &chunk.text,
        &chunk.font_family,
        chunk.fsz_pt,
        chunk.bold,
        chunk.italic,
        false,
        0.0,
    );
    if chunk.tracking_pt.abs() > 1.0e-3 {
        let chars = chunk.text.chars().count();
        base_w + (chars.saturating_sub(1) as f32) * chunk.tracking_pt
    } else {
        base_w
    }
}

/// Emits rich multi-paragraph, multi-run cell text (`TableCellRichParagraphLayout`) inside
/// the already-clipped cell box, honoring per-run styles, capitalization, tracking, and wrapping.
#[allow(clippy::too_many_arguments)]
fn emit_table_cell_rich_paragraphs(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    rich_paragraphs: &[TableCellRichParagraphLayout],
    cb: &ResolvedCellBox<'_>,
    pad: [f32; 4],
    default_family: &str,
    default_fsz: f32,
    default_bold: bool,
    default_italic: bool,
    default_fg: ColorRgba8,
    eff_align: CellAlign,
    v_align: BncVertAlign,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    struct WrappedRichLine {
        chunks: Vec<PdfRichChunk>,
        max_fsz: f32,
        line_h: f32,
        width_pt: f32,
        space_before_pt: f32,
        space_after_pt: f32,
        align: CellAlign,
    }

    let pad_l = pad[0].max(1.0);
    let pad_t = pad[1].max(1.0);
    let pad_r = pad[2].max(1.0);
    let pad_b = pad[3].max(1.0);
    let max_w = (cb.w - pad_l - pad_r).max(6.0);
    let mut lines: Vec<WrappedRichLine> = Vec::new();

    for (p_idx, para) in rich_paragraphs.iter().enumerate() {
        let mult = ((para.line_spacing_milli as f32) / 1000.0).clamp(0.8, 3.0);
        let para_align = para.align.unwrap_or(eff_align);
        let sp_before = if p_idx == 0 {
            0.0
        } else {
            para.space_before.to_f32().max(0.0)
        };
        let sp_after = para.space_after.to_f32().max(0.0);

        let mut cur_chunks: Vec<PdfRichChunk> = Vec::new();
        let mut cur_w = 0.0f32;
        let mut cur_max_fsz = default_fsz.min(8.0);
        let mut para_line_idx = 0usize;

        let flush_line = |chunks: &mut Vec<PdfRichChunk>,
                          cw: &mut f32,
                          mfsz: &mut f32,
                          p_lidx: &mut usize,
                          is_last: bool,
                          out: &mut Vec<WrappedRichLine>| {
            if chunks.is_empty() {
                return;
            }
            let line_h = (*mfsz * 1.18 * mult).max(6.0);
            out.push(WrappedRichLine {
                chunks: std::mem::take(chunks),
                max_fsz: *mfsz,
                line_h,
                width_pt: *cw,
                space_before_pt: if *p_lidx == 0 { sp_before } else { 0.0 },
                space_after_pt: if is_last { sp_after } else { 0.0 },
                align: para_align,
            });
            *cw = 0.0;
            *mfsz = default_fsz.min(8.0);
            *p_lidx += 1;
        };

        for run in &para.runs {
            let r_fsz = run
                .font_size
                .map(|s| s.to_f32().clamp(4.0, 96.0))
                .unwrap_or(default_fsz);
            let r_fam = run
                .font_family
                .as_deref()
                .filter(|f| !f.is_empty())
                .unwrap_or(default_family);
            let r_bold = run.bold.unwrap_or(default_bold);
            let r_italic = run.italic.unwrap_or(default_italic);
            let r_fg = run.fg_rgba.map(rgba_u32_to_color).unwrap_or(default_fg);
            let r_eff_fsz = if run.capitalization == TextCapitalization::SmallCaps {
                (r_fsz * 0.82).max(4.0)
            } else {
                r_fsz
            };
            let tracking_pt = ((run.tracking_milli_em as f32) / 1000.0) * r_eff_fsz;
            let text_clean: String = run.text.chars().filter(|&c| c != '\u{FFFC}').collect();
            let text_xform = transform_capitalization(&text_clean, run.capitalization);

            for (sub_i, sub_line) in text_xform.split('\n').enumerate() {
                if sub_i > 0 {
                    flush_line(
                        &mut cur_chunks,
                        &mut cur_w,
                        &mut cur_max_fsz,
                        &mut para_line_idx,
                        false,
                        &mut lines,
                    );
                }
                for tok in split_wrap_tokens(sub_line) {
                    let chunk = PdfRichChunk {
                        text: tok,
                        font_family: r_fam.to_string(),
                        fsz_pt: r_eff_fsz,
                        bold: r_bold,
                        italic: r_italic,
                        fg: r_fg,
                        tracking_pt,
                    };
                    let tw = measure_pdf_rich_chunk(fonts, &chunk);
                    if !cur_chunks.is_empty() && cur_w + tw > max_w + 0.5 {
                        flush_line(
                            &mut cur_chunks,
                            &mut cur_w,
                            &mut cur_max_fsz,
                            &mut para_line_idx,
                            false,
                            &mut lines,
                        );
                        if chunk.text.trim().is_empty() {
                            continue;
                        }
                    }
                    cur_max_fsz = cur_max_fsz.max(chunk.fsz_pt);
                    cur_w += tw;
                    if let Some(last) = cur_chunks.last_mut() {
                        if last.font_family == chunk.font_family
                            && (last.fsz_pt - chunk.fsz_pt).abs() < 1.0e-3
                            && last.bold == chunk.bold
                            && last.italic == chunk.italic
                            && last.fg == chunk.fg
                            && (last.tracking_pt - chunk.tracking_pt).abs() < 1.0e-3
                        {
                            last.text.push_str(&chunk.text);
                            continue;
                        }
                    }
                    cur_chunks.push(chunk);
                }
            }
        }
        flush_line(
            &mut cur_chunks,
            &mut cur_w,
            &mut cur_max_fsz,
            &mut para_line_idx,
            true,
            &mut lines,
        );
    }

    if lines.is_empty() {
        return Ok(());
    }
    if let Some(last) = lines.last_mut() {
        last.space_after_pt = 0.0;
    }

    let total_h: f32 = lines
        .iter()
        .map(|l| l.space_before_pt + l.line_h + l.space_after_pt)
        .sum();
    let avail_h = (cb.h - pad_t - pad_b).max(6.0);
    let mut cur_y = match v_align {
        BncVertAlign::Top => cb.y + pad_t,
        BncVertAlign::Bottom => (cb.y + cb.h - pad_b - total_h).max(cb.y + pad_t),
        BncVertAlign::Middle => cb.y + pad_t + 0.5 * (avail_h - total_h).max(0.0),
    };

    for line in &lines {
        cur_y += line.space_before_pt;
        let baseline = cur_y + 0.82 * line.max_fsz;
        let mut pen_x = match line.align {
            CellAlign::Right => (cb.x + cb.w - pad_r - line.width_pt).max(cb.x + pad_l),
            CellAlign::Center => (cb.x + pad_l + 0.5 * (max_w - line.width_pt)).max(cb.x + pad_l),
            CellAlign::Auto => cb.x + pad_l,
        };
        for chunk in &line.chunks {
            if chunk.fg.a == 0 {
                pen_x += measure_pdf_rich_chunk(fonts, chunk);
                continue;
            }
            if chunk.fg.a < 254 {
                cs.save_state();
                if let Some(gs) = res.ensure_opacity_gs(doc, chunk.fg.a, budget)? {
                    cs.set_ext_gstate(&gs);
                }
            }
            pen_x = cs.draw_styled_text_run_with_tracking_topdown(
                fonts,
                &chunk.text,
                &chunk.font_family,
                pen_x,
                baseline,
                chunk.fsz_pt,
                chunk.bold,
                chunk.italic,
                false,
                chunk.fg,
                0.0,
                chunk.tracking_pt,
            );
            if chunk.fg.a < 254 {
                cs.restore_state();
            }
        }
        cur_y += line.line_h + line.space_after_pt;
    }

    Ok(())
}

/// Wraps table cell text across multiple lines within `max_width_pt` using measured font advances.
fn wrap_cell_text_pt(
    fonts: &PdfFontTable,
    text: &str,
    family: &str,
    fsz: f32,
    bold: bool,
    italic: bool,
    max_width_pt: f32,
) -> Vec<String> {
    let mut out = Vec::new();
    for raw_para in text.split('\n') {
        let trimmed = raw_para.trim_end_matches('\r');
        if trimmed.is_empty() {
            out.push(String::new());
            continue;
        }
        if fonts.measure_text_width_pt(trimmed, family, fsz, bold, italic, false, 0.0)
            <= max_width_pt
        {
            out.push(trimmed.to_string());
            continue;
        }
        let mut cur = String::new();
        for token in split_wrap_tokens(trimmed) {
            let candidate = if cur.is_empty() {
                token.trim_start().to_string()
            } else {
                format!("{}{}", cur, token)
            };
            if !cur.is_empty()
                && fonts.measure_text_width_pt(&candidate, family, fsz, bold, italic, false, 0.0)
                    > max_width_pt
            {
                out.push(cur.trim_end().to_string());
                cur.clear();
                let next_tok = token.trim_start();
                if fonts.measure_text_width_pt(next_tok, family, fsz, bold, italic, false, 0.0)
                    > max_width_pt
                {
                    push_char_wrapped(
                        fonts,
                        next_tok,
                        family,
                        fsz,
                        bold,
                        italic,
                        max_width_pt,
                        &mut cur,
                        &mut out,
                    );
                } else {
                    cur.push_str(next_tok);
                }
            } else if cur.is_empty()
                && fonts.measure_text_width_pt(&candidate, family, fsz, bold, italic, false, 0.0)
                    > max_width_pt
            {
                push_char_wrapped(
                    fonts,
                    &candidate,
                    family,
                    fsz,
                    bold,
                    italic,
                    max_width_pt,
                    &mut cur,
                    &mut out,
                );
            } else {
                cur = candidate;
            }
        }
        if !cur.is_empty() {
            out.push(cur.trim_end().to_string());
        }
    }
    out
}

/// Splits a paragraph into whitespace-separated tokens and individual CJK characters for wrapping.
fn split_wrap_tokens(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        let is_cjk = matches!(
            ch as u32,
            0x3000..=0x9FFF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
        );
        if ch.is_whitespace() || is_cjk {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push(ch.to_string());
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Character-breaks an overlong token that exceeds `max_width_pt` on its own.
#[allow(clippy::too_many_arguments)]
fn push_char_wrapped(
    fonts: &PdfFontTable,
    token: &str,
    family: &str,
    fsz: f32,
    bold: bool,
    italic: bool,
    max_width_pt: f32,
    cur: &mut String,
    out: &mut Vec<String>,
) {
    for ch in token.chars() {
        let mut cand = cur.clone();
        cand.push(ch);
        if !cur.is_empty()
            && fonts.measure_text_width_pt(&cand, family, fsz, bold, italic, false, 0.0)
                > max_width_pt
        {
            out.push(std::mem::take(cur));
        }
        cur.push(ch);
    }
}
