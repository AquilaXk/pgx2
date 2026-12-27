#![forbid(unsafe_code)]

//! Unified PDF 1.7 table renderer consuming `TableCellVisualStyle` sidecars for
//! exact parity with `pgx2-raster` (fills, per-edge borders, merges, alignment, and wrapping).

use crate::content_stream::PdfContentStream;
use crate::font_cmap::PdfFontTable;
use crate::objects::{PdfDocumentBuilder, PdfError};
use crate::writer::PageResourceCollector;
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{ColorRgba8, FillRule, LineCap};
use pgx2_layout::{FpPt, RenderedTableRow, TableCellBorderEdge, TableCellVisualStyle};
use pgx2_model::CellAlign;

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

/// Resolved geometry for a non-covered (potentially merged) table cell.
struct ResolvedCellBox<'a> {
    row_idx: usize,
    col_idx: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    cell: &'a pgx2_layout::RenderedTableCell,
    visual: Option<&'a TableCellVisualStyle>,
}

/// Emits a `PagePrimitive::TableSlice` into `cs` using `TableCellVisualStyle` sidecars.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pdf_table_slice(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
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

    let mut col_pts = Vec::with_capacity(num_cols);
    let mut col_offsets = Vec::with_capacity(num_cols + 1);
    let mut cx_acc = 0.0f32;
    col_offsets.push(0.0);
    for ci in 0..num_cols {
        let cw = col_widths
            .get(ci)
            .map(|w| w.to_f32().max(4.0))
            .unwrap_or(96.0);
        col_pts.push(cw);
        cx_acc += cw;
        col_offsets.push(cx_acc);
    }

    let mut row_heights = Vec::with_capacity(rows.len());
    let mut row_offsets = Vec::with_capacity(rows.len() + 1);
    let mut ry_acc = 0.0f32;
    row_offsets.push(0.0);
    for r in rows {
        let rh = r.height.to_f32().max(4.0);
        row_heights.push(rh);
        ry_acc += rh;
        row_offsets.push(ry_acc);
    }

    let mut covered = vec![vec![false; num_cols]; rows.len()];
    let mut resolved_cells: Vec<ResolvedCellBox<'_>> = Vec::with_capacity(rows.len() * num_cols);

    for (ri, row) in rows.iter().enumerate() {
        for (ci, cell) in row.cells.iter().enumerate() {
            if ci >= num_cols || covered[ri][ci] {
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

            if row_span > 1 || col_span > 1 {
                for cov_row in covered.iter_mut().skip(ri).take(row_span) {
                    for cov_flag in cov_row.iter_mut().skip(ci).take(col_span) {
                        *cov_flag = true;
                    }
                }
                covered[ri][ci] = false;
            }

            let bx = tx + col_offsets[ci];
            let by = ty + row_offsets[ri];
            let bw = col_offsets[ci + col_span] - col_offsets[ci];
            let bh = row_offsets[ri + row_span] - row_offsets[ri];

            resolved_cells.push(ResolvedCellBox {
                row_idx: ri,
                col_idx: ci,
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

    for cb in &resolved_cells {
        emit_cell_borders(doc, cs, res, cb, budget)?;
    }

    for cb in &resolved_cells {
        let _ = (cb.row_idx, cb.col_idx);
        emit_cell_text(doc, cs, res, fonts, cb, budget)?;
    }

    Ok(())
}

/// Resolves the cell background color from `TableCellVisualStyle`, falling back to raster's palette.
fn resolve_cell_bg_color(
    cell: &pgx2_layout::RenderedTableCell,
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

/// Emits per-edge cell borders (top, right, bottom, left) from `TableCellVisualStyle` or default grid lines.
fn emit_cell_borders(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    cb: &ResolvedCellBox<'_>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let has_explicit_borders = cb
        .visual
        .is_some_and(|v| v.borders.iter().any(Option::is_some));

    if has_explicit_borders {
        if let Some(vis) = cb.visual {
            let edges = [
                (cb.x, cb.y, cb.x + cb.w, cb.y, true),
                (cb.x + cb.w, cb.y, cb.x + cb.w, cb.y + cb.h, false),
                (cb.x, cb.y + cb.h, cb.x + cb.w, cb.y + cb.h, true),
                (cb.x, cb.y, cb.x, cb.y + cb.h, false),
            ];
            for (idx, (x0, y0, x1, y1, is_horiz)) in edges.into_iter().enumerate() {
                if let Some(edge) = vis.borders[idx] {
                    emit_single_border_edge(doc, cs, res, edge, x0, y0, x1, y1, is_horiz, budget)?;
                }
            }
        }
        return Ok(());
    }

    let legacy = cb
        .visual
        .map(|v| v.legacy_style)
        .unwrap_or(cb.cell.legacy_style);
    let is_hdr = cb
        .visual
        .map(|v| v.is_header_row)
        .unwrap_or(cb.cell.is_header);
    let border_c = if legacy {
        ColorRgba8::rgb(0, 0, 0)
    } else if is_hdr && cb.cell.shaded {
        ColorRgba8::rgb(120, 124, 128)
    } else {
        ColorRgba8::rgb(203, 213, 225)
    };
    let border_w = if legacy { 1.0 } else { 0.75 };
    cs.save_state();
    cs.set_stroke_color(border_c);
    cs.set_line_width(border_w);
    cs.rect_topdown(cb.x, cb.y, cb.w, cb.h);
    cs.stroke();
    cs.restore_state();
    Ok(())
}

/// Emits one styled table border edge (solid, hairline, dashed, dotted, double, or none).
#[allow(clippy::too_many_arguments)]
fn emit_single_border_edge(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    edge: TableCellBorderEdge,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    is_horiz: bool,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let style_code = edge.style.code_char();
    if style_code == 'N' {
        return Ok(());
    }
    let col = rgba_u32_to_color(edge.rgba);
    if col.a == 0 {
        return Ok(());
    }
    let raw_w = edge.width.to_f32();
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
            cs.set_dash(&[sw.max(0.75), (sw * 2.2).max(2.0)]);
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

/// Emits wrapped, clipped, aligned cell text using `TableCellVisualStyle` metrics and fonts.
fn emit_cell_text(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    cb: &ResolvedCellBox<'_>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    if cb.cell.display.is_empty() {
        return Ok(());
    }

    let (font_family, fsz, bold, italic, fg, pad, align, v_align_code) = match cb.visual {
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
                vis.font_family.as_str(),
                vis.font_size_pt().clamp(4.0, 96.0),
                vis.bold || cb.cell.bold || cb.cell.is_header,
                vis.italic,
                fg_c,
                vis.padding_pt(),
                resolved_align,
                vis.v_align as u8,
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
            1u8,
        ),
    };
    if fg.a == 0 {
        return Ok(());
    }

    let pad_l = pad[0].max(1.0);
    let pad_t = pad[1].max(1.0);
    let pad_r = pad[2].max(1.0);
    let pad_b = pad[3].max(1.0);
    let avail_w = (cb.w - pad_l - pad_r).max(6.0);
    let wrapped = wrap_cell_text_pt(
        fonts,
        &cb.cell.display,
        font_family,
        fsz,
        bold,
        italic,
        avail_w,
    );
    if wrapped.is_empty() {
        return Ok(());
    }

    let line_step = (fsz * 1.18).max(6.0);
    let avail_h = (cb.h - pad_t - pad_b).max(line_step);
    let max_visible = (avail_h / line_step).floor().max(1.0) as usize;
    let vis_count = wrapped.len().min(max_visible);
    let block_h = (vis_count as f32) * line_step;

    let first_baseline = match v_align_code {
        0 => cb.y + pad_t + 0.82 * fsz,
        2 => cb.y + cb.h - pad_b - block_h + 0.82 * fsz,
        _ => cb.y + pad_t + 0.5 * (avail_h - block_h).max(0.0) + 0.82 * fsz,
    };

    cs.save_state();
    cs.rect_topdown(
        cb.x + 0.5,
        cb.y + 0.5,
        (cb.w - 1.0).max(1.0),
        (cb.h - 1.0).max(1.0),
    );
    cs.clip(FillRule::NonZero);
    if fg.a < 254 {
        if let Some(gs) = res.ensure_opacity_gs(doc, fg.a, budget)? {
            cs.set_ext_gstate(&gs);
        }
    }

    for (li, line_text) in wrapped.iter().take(vis_count).enumerate() {
        let est_w =
            fonts.measure_text_width_pt(line_text, font_family, fsz, bold, italic, false, 0.0);
        let tx_pos = match align {
            CellAlign::Right => (cb.x + cb.w - pad_r - est_w).max(cb.x + pad_l),
            CellAlign::Center => (cb.x + pad_l + 0.5 * (avail_w - est_w)).max(cb.x + pad_l),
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
            fg,
            0.0,
        );
    }

    cs.restore_state();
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
