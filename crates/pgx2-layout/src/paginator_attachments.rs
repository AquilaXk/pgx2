#![forbid(unsafe_code)]

//! Inline object-replacement (`\u{FFFC}`) attachment pagination (tables, images, charts, equations).

use crate::fast_relayout::emit_column_rules_if_needed;
use crate::paginator_objects::{
    flush_page_scene, layout_and_render_chart_svg, measure_footnotes_reserve_q26,
    typeset_equation_with_layout_metrics, PageMetricsSpec, VisibleTableProjection,
};
use crate::*;
use pgx2_container::fnv1a_64;
use pgx2_contracts::SecurityBudget;
use pgx2_model::{
    FloatingShape, FootnoteEntry, InlineImage, ModelError, PageSetup, PagesChart, PagesEquation,
    PagesSection, PagesTable, OBJECT_REPLACEMENT_CHAR,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

pub(crate) struct AttachmentMaps<'a> {
    pub(crate) table_by_u16: BTreeMap<u32, &'a PagesTable>,
    pub(crate) image_by_u16: BTreeMap<u32, &'a InlineImage>,
    pub(crate) chart_by_u16: BTreeMap<u32, &'a PagesChart>,
    pub(crate) equation_by_u16: BTreeMap<u32, &'a PagesEquation>,
    pub(crate) anchored_shapes_by_u16: BTreeMap<u32, Vec<&'a FloatingShape>>,
    pub(crate) para_style_by_u16: BTreeMap<u32, &'a pgx2_model::ParagraphStyleSummary>,
    pub(crate) inline_toc_by_u16: BTreeMap<u32, (&'a pgx2_model::TocDefinition, i32, i32)>,
}

pub(crate) struct PaginatorFlowState {
    pub(crate) pages: Vec<PageScene>,
    pub(crate) block_metrics: Vec<BlockLayoutMetric>,
    pub(crate) anchored_shape_pages: BTreeMap<ObjectId, usize>,
    pub(crate) cur_prims: Vec<PagePrimitive>,
    pub(crate) cur_lines: Vec<PositionedLine>,
    pub(crate) cur_hits: Vec<HitRect>,
    pub(crate) cur_footnotes: Vec<FootnoteEntry>,
    pub(crate) cur_text_effects: BTreeMap<(u32, usize), InlineTextEffects>,
    pub(crate) cur_rubies: Vec<RubyAnnotationOverlay>,
    pub(crate) cur_wrap_grid: FloatingWrapBitGrid,
    pub(crate) cur_col: usize,
    pub(crate) sec_band_top_y: i32,
    pub(crate) cur_y: i32,
    pub(crate) col_max_y: i32,
    pub(crate) prev_space_after: i32,
    pub(crate) u16_cursor: u32,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn try_paginate_inline_attachment(
    b_idx: usize,
    raw_para: &str,
    trimmed_att: &str,
    para_u16_end: u32,
    active_sec_idx: usize,
    sections: &[PagesSection],
    cols_geom: &[(i32, i32)],
    maps: &AttachmentMaps<'_>,
    st: &mut PaginatorFlowState,
    meta: &CachedDocMetadata,
    setup: &PageSetup,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
    spec: &PageMetricsSpec,
) -> Result<bool, ModelError> {
    let left_m = spec.left_m;
    let top_m = spec.top_m;
    let base_avail_w = spec.base_avail_w;
    let base_max_y = spec.base_max_y;
    let pages = &mut st.pages;
    let block_metrics = &mut st.block_metrics;
    let anchored_shape_pages = &mut st.anchored_shape_pages;
    let cur_prims = &mut st.cur_prims;
    let cur_lines = &mut st.cur_lines;
    let cur_hits = &mut st.cur_hits;
    let cur_footnotes = &mut st.cur_footnotes;
    let cur_text_effects = &mut st.cur_text_effects;
    let cur_rubies = &mut st.cur_rubies;
    let cur_wrap_grid = &mut st.cur_wrap_grid;
    let cur_col = &mut st.cur_col;
    let sec_band_top_y = &mut st.sec_band_top_y;
    let cur_y = &mut st.cur_y;
    let col_max_y = &mut st.col_max_y;
    let u16_cursor = &mut st.u16_cursor;
    let table_by_u16 = &maps.table_by_u16;
    let image_by_u16 = &maps.image_by_u16;
    let chart_by_u16 = &maps.chart_by_u16;
    let equation_by_u16 = &maps.equation_by_u16;
    let anchored_shapes_by_u16 = &maps.anchored_shapes_by_u16;
    let measure_footnotes_reserve = |existing: &[FootnoteEntry],
                                     pending: &[FootnoteEntry],
                                     wc: &mut pgx2_shaping::ShapingWordCache|
     -> i32 {
        measure_footnotes_reserve_q26(existing, pending, base_avail_w, meta, cfg, wc)
    };
    let flush_page = |pages: &mut Vec<PageScene>,
                      prims: &mut Vec<PagePrimitive>,
                      lines: &mut Vec<PositionedLine>,
                      hits: &mut Vec<HitRect>,
                      fns: &mut Vec<FootnoteEntry>,
                      effects: &mut BTreeMap<(u32, usize), InlineTextEffects>,
                      rubies: &mut Vec<RubyAnnotationOverlay>,
                      wg: &mut FloatingWrapBitGrid,
                      wc: &mut pgx2_shaping::ShapingWordCache| {
        flush_page_scene(
            pages, prims, lines, hits, fns, effects, rubies, wg, wc, meta, setup, cfg, spec,
        );
    };
    if trimmed_att == "\u{FFFC}" {
        let att_offset = *u16_cursor
            + (raw_para
                .chars()
                .take_while(|&c| c != OBJECT_REPLACEMENT_CHAR)
                .map(|c| c.len_utf16() as u32)
                .sum::<u32>());

        if let Some(&(toc_def, est_h, first_sb)) = maps.inline_toc_by_u16.get(&att_offset) {
            let (col_rel_x, col_w) = cols_geom[*cur_col];
            if *cur_y > *sec_band_top_y && first_sb > 0 {
                *cur_y += (first_sb - st.prev_space_after).max(0);
            }
            let block_top = *cur_y;
            let reserved_h = est_h.max(FpPt::SCALE * 24);
            *cur_y += reserved_h;
            *col_max_y = (*col_max_y).max(*cur_y);
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: *u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: *cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: FpPt(left_m.0 + col_rel_x),
                x_right: FpPt(left_m.0 + col_rel_x + col_w),
                y_top: FpPt(block_top),
                y_bottom: FpPt(*cur_y),
                fingerprint: 0x70C0_0000_0000_0000 ^ toc_def.toc_id.0,
            });
            st.prev_space_after = 0;
            *u16_cursor = para_u16_end + 1;
            return Ok(true);
        }

        if let Some(sh_list) = anchored_shapes_by_u16.get(&att_offset) {
            for &sh in sh_list {
                anchored_shape_pages.insert(sh.shape_id, pages.len());
                let side_policy = meta
                    .shape_extended_hints
                    .get(&sh.shape_id)
                    .map(|&(dir, _, _)| FloatingWrapBitGrid::side_policy_from_code(dir))
                    .unwrap_or(pgx2_drawable::WrapSidePolicy::BothSides);
                cur_wrap_grid.insert_shape_with_side_policy(sh, side_policy, FpPt::SCALE);
            }
            let (col_rel_x, col_w) = cols_geom[*cur_col];
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: *u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: *cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: FpPt(left_m.0 + col_rel_x),
                x_right: FpPt(left_m.0 + col_rel_x + col_w),
                y_top: FpPt(*cur_y),
                y_bottom: FpPt(*cur_y),
                fingerprint: sh_list[0].shape_id.0,
            });
            st.prev_space_after = 0;
            *u16_cursor = para_u16_end + 1;
            return Ok(true);
        }

        if let Some(tbl) = table_by_u16.get(&att_offset) {
            let (col_rel_x, col_w) = cols_geom[*cur_col];
            let col_x = FpPt(left_m.0 + col_rel_x);
            let proj = VisibleTableProjection::from_table(tbl);
            if proj.is_empty() {
                block_metrics.push(BlockLayoutMetric {
                    block_index: b_idx,
                    utf16_min: *u16_cursor,
                    utf16_max: para_u16_end,
                    page_index: pages.len(),
                    section_index: active_sec_idx,
                    column_index: *cur_col,
                    line_start_idx: cur_lines.len(),
                    line_count: 0,
                    x_left: col_x,
                    x_right: FpPt(col_x.0 + col_w),
                    y_top: FpPt(*cur_y),
                    y_bottom: FpPt(*cur_y),
                    fingerprint: fnv1a_64(&tbl.table_model_id.0.to_le_bytes()),
                });
                st.prev_space_after = 0;
                *u16_cursor = para_u16_end + 1;
                return Ok(true);
            }
            let row_height_for = |r: u32| -> FpPt {
                let rh_pt = tbl
                    .ext
                    .row_heights_pt
                    .get(r as usize)
                    .copied()
                    .unwrap_or(tbl.default_row_height_pt)
                    .max(8.0);
                FpPt::from_f32(rh_pt)
            };
            let col_widths = proj.col_widths.clone();
            let raw_table_w: i32 = col_widths.iter().map(|w| w.0).sum();
            let stroke_inset_x = if raw_table_w > 0
                && raw_table_w < col_w
                && (col_w - raw_table_w) <= FpPt::SCALE * 2
            {
                (col_w - raw_table_w) / 2
            } else {
                0
            };
            let table_x = FpPt(col_x.0 + stroke_inset_x);
            let table_w_q26: i32 = raw_table_w.max(col_w);
            let table_h_q26: i32 = proj.visible_rows.iter().map(|&r| row_height_for(r).0).sum();
            let base_table_y =
                if tbl.ext.legacy_style || (cur_lines.is_empty() && cur_prims.is_empty()) {
                    *cur_y
                } else if cols_geom.len() > 1 {
                    *cur_y + FpPt::from_f32(4.0).0
                } else {
                    *cur_y + FpPt::from_f32(4.8).0
                };
            let raw_cleared_y = cur_wrap_grid.clear_y_below_obstacles(
                table_x.0,
                table_w_q26,
                base_table_y,
                table_h_q26,
            );
            let cleared_y = if raw_cleared_y > base_table_y {
                let extra = if tbl.ext.legacy_style { 2.5 } else { 3.5 };
                raw_cleared_y + FpPt::from_f32(extra).0
            } else {
                raw_cleared_y
            };
            let mut slice_rows: Vec<RenderedTableRow> = Vec::new();
            let mut slice_y = cleared_y;
            *cur_y = slice_y;
            let block_top = *cur_y;

            let full_body_h = (base_max_y - top_m.0).max(FpPt::SCALE * 40);

            for (vis_pos, &r) in proj.visible_rows.iter().enumerate() {
                let row_h = row_height_for(r);
                let span_group_h = proj.max_visible_span_h(tbl, vis_pos, &row_height_for);
                let check_h = if span_group_h <= full_body_h {
                    span_group_h
                } else {
                    row_h.0
                };
                let fn_reserve =
                    measure_footnotes_reserve(cur_footnotes, &[], &mut cache.word_cache);
                if (!cur_lines.is_empty() || !slice_rows.is_empty())
                    && *cur_y + check_h > base_max_y - fn_reserve
                {
                    if !slice_rows.is_empty() {
                        cur_prims.push(PagePrimitive::TableSlice {
                            x: table_x,
                            y: FpPt(slice_y),
                            col_widths: col_widths.clone(),
                            rows: std::mem::take(&mut slice_rows),
                        });
                    }
                    *col_max_y = (*col_max_y).max(*cur_y);
                    emit_column_rules_if_needed(
                        cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        cols_geom,
                        *sec_band_top_y,
                        *col_max_y,
                    );
                    flush_page(
                        pages,
                        cur_prims,
                        cur_lines,
                        cur_hits,
                        cur_footnotes,
                        cur_text_effects,
                        cur_rubies,
                        cur_wrap_grid,
                        &mut cache.word_cache,
                    );
                    *cur_col = 0;
                    *sec_band_top_y = top_m.0;
                    *cur_y = top_m.0;
                    *col_max_y = top_m.0;
                    slice_y = *cur_y;
                    if tbl.repeat_header_rows && r >= tbl.header_rows {
                        for &hr in &proj.visible_rows {
                            if hr >= tbl.header_rows {
                                break;
                            }
                            let h_rh = row_height_for(hr);
                            slice_rows.push(proj.build_projected_row(tbl, hr, h_rh));
                            *cur_y += h_rh.0;
                        }
                    }
                }
                slice_rows.push(proj.build_projected_row(tbl, r, row_h));
                *cur_y += row_h.0;
            }
            if !slice_rows.is_empty() {
                let cur_col_x = FpPt(left_m.0 + cols_geom[*cur_col].0 + stroke_inset_x);
                cur_prims.push(PagePrimitive::TableSlice {
                    x: cur_col_x,
                    y: FpPt(slice_y),
                    col_widths,
                    rows: slice_rows,
                });
            }
            let tbl_para_sa = maps
                .para_style_by_u16
                .get(&att_offset)
                .map(|s| s.space_after_pt.max(0.0))
                .unwrap_or(0.0);
            let post_table_gap = if tbl.ext.legacy_style {
                1.5
            } else if raw_cleared_y > base_table_y {
                2.5
            } else if cols_geom.len() > 1 {
                tbl_para_sa.max(7.6)
            } else if block_top == top_m.0 {
                2.65
            } else {
                3.0
            };
            *cur_y = cur_y.saturating_add(FpPt::from_f32(post_table_gap).0);
            st.prev_space_after = 0;
            *col_max_y = (*col_max_y).max(*cur_y);
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: *u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: *cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: col_x,
                x_right: FpPt(col_x.0 + col_w),
                y_top: FpPt(block_top),
                y_bottom: FpPt(*cur_y),
                fingerprint: fnv1a_64(&tbl.table_model_id.0.to_le_bytes()),
            });
            st.prev_space_after = 0;
            *u16_cursor = para_u16_end + 1;
            return Ok(true);
        }

        if let Some(eq_item) = equation_by_u16.get(&att_offset) {
            let (col_rel_x, col_w) = cols_geom[*cur_col];
            let budget_e = SecurityBudget::strict_default();
            let tset = typeset_equation_with_layout_metrics(eq_item, cfg, &budget_e)?;
            let ew = FpPt::from_f32(tset.width_pt);
            let box_h_pt = tset
                .total_height_pt
                .max(eq_item.ascent_pt + eq_item.descent_pt);
            let eh = FpPt::from_f32(box_h_pt);
            if (!cur_lines.is_empty() || !cur_prims.is_empty()) && *cur_y + eh.0 > base_max_y {
                *col_max_y = (*col_max_y).max(*cur_y);
                emit_column_rules_if_needed(
                    cur_prims,
                    sections[active_sec_idx].show_column_rule,
                    left_m.0,
                    cols_geom,
                    *sec_band_top_y,
                    *col_max_y,
                );
                flush_page(
                    pages,
                    cur_prims,
                    cur_lines,
                    cur_hits,
                    cur_footnotes,
                    cur_text_effects,
                    cur_rubies,
                    cur_wrap_grid,
                    &mut cache.word_cache,
                );
                *cur_col = 0;
                *sec_band_top_y = top_m.0;
                *cur_y = top_m.0;
                *col_max_y = top_m.0;
            }
            let base_col_x = left_m.0 + col_rel_x;
            let para_st = maps.para_style_by_u16.get(&att_offset).copied();
            let is_centered = eq_item.display_mode
                || para_st.is_some_and(|s| s.alignment == pgx2_model::TextAlignment::Center);
            let is_right = para_st.is_some_and(|s| s.alignment == pgx2_model::TextAlignment::Right);
            let ex = if is_centered {
                FpPt(base_col_x + ((col_w - ew.0).max(0) / 2))
            } else if is_right {
                FpPt(base_col_x + (col_w - ew.0).max(0))
            } else {
                FpPt(base_col_x)
            };
            let eq_sa_pt = para_st.map_or(0.0f32, |s| s.space_after_pt.max(0.0));
            let eq_sa_q26 = FpPt::from_f32(eq_sa_pt).0;
            let is_tall_frac = eq_item.display_mode
                && (eq_item.ascent_pt + eq_item.descent_pt) > 30.0
                && eq_item.descent_pt > 14.0;
            let ey = *cur_y + FpPt::from_f32(if is_tall_frac { 0.0 } else { 3.5 }).0;
            let esvg = pgx2_equation::render_equation_group_svg(&tset, 0.0, 0.0, 96);
            cur_prims.push(PagePrimitive::EquationBox {
                equation_id: eq_item.equation_id,
                x: ex,
                y: FpPt(ey),
                width: ew,
                ascent: FpPt::from_f32(tset.ascent_pt),
                descent: FpPt::from_f32(tset.descent_pt),
                baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                display_mode: is_centered,
                svg_group_pt: esvg,
            });
            let eq_post_pt = if is_tall_frac { 4.6 } else { 5.1 };
            *cur_y = ey + eh.0 + FpPt::from_f32(eq_post_pt).0 + eq_sa_q26;
            st.prev_space_after = eq_sa_q26;
            *col_max_y = (*col_max_y).max(*cur_y);
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: *u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: *cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: ex,
                x_right: FpPt(ex.0 + ew.0),
                y_top: FpPt(ey),
                y_bottom: FpPt(*cur_y),
                fingerprint: eq_item.equation_id.0,
            });
            *u16_cursor = para_u16_end + 1;
            return Ok(true);
        }

        if let Some(img) = image_by_u16.get(&att_offset) {
            let (_, col_w) = cols_geom[*cur_col];
            let ih = FpPt::from_f32(img.height_pt);
            let iw = FpPt::from_f32(img.width_pt).min(FpPt(col_w));
            let fn_reserve = measure_footnotes_reserve(cur_footnotes, &[], &mut cache.word_cache);
            if (!cur_lines.is_empty() || !cur_prims.is_empty())
                && *cur_y + ih.0 > base_max_y - fn_reserve
            {
                *col_max_y = (*col_max_y).max(*cur_y);
                if *cur_col + 1 < cols_geom.len() {
                    *cur_col += 1;
                    *cur_y = *sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        cols_geom,
                        *sec_band_top_y,
                        *col_max_y,
                    );
                    flush_page(
                        pages,
                        cur_prims,
                        cur_lines,
                        cur_hits,
                        cur_footnotes,
                        cur_text_effects,
                        cur_rubies,
                        cur_wrap_grid,
                        &mut cache.word_cache,
                    );
                    *cur_col = 0;
                    *sec_band_top_y = top_m.0;
                    *cur_y = top_m.0;
                    *col_max_y = top_m.0;
                }
            }
            let (active_col_rel_x, active_col_w) = cols_geom[*cur_col];
            let para_st = maps.para_style_by_u16.get(&att_offset).copied();
            let img_x = match para_st.map(|s| s.alignment) {
                Some(pgx2_model::TextAlignment::Center) => {
                    FpPt(left_m.0 + active_col_rel_x + ((active_col_w - iw.0).max(0) / 2))
                }
                Some(pgx2_model::TextAlignment::Right) => {
                    FpPt(left_m.0 + active_col_rel_x + (active_col_w - iw.0).max(0))
                }
                _ => FpPt(left_m.0 + active_col_rel_x),
            };
            let img_sb = para_st
                .map(|s| FpPt::from_f32(s.space_before_pt.max(0.0)).0)
                .unwrap_or(0);
            let eff_img_sb = if *cur_y > *sec_band_top_y {
                img_sb.saturating_sub(st.prev_space_after).max(0)
            } else {
                0
            };
            let iy = cur_y.saturating_add(eff_img_sb);
            cur_prims.push(PagePrimitive::ImageBox {
                x: img_x,
                y: FpPt(iy),
                width: iw,
                height: ih,
                label: img.file_name.clone(),
                data_uri: meta.inline_image_uris.get(&img.file_name).cloned(),
            });
            let img_sa_pt = para_st
                .map(|s| s.space_after_pt.max(0.0))
                .filter(|&v| v > 0.0)
                .map(|v| v + if cols_geom.len() > 1 { 4.5 } else { 1.5 })
                .unwrap_or(5.5);
            let img_sa_q26 = FpPt::from_f32(img_sa_pt).0;
            *cur_y = iy.saturating_add(ih.0).saturating_add(img_sa_q26);
            *col_max_y = (*col_max_y).max(*cur_y);
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: *u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: *cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: img_x,
                x_right: FpPt(img_x.0 + iw.0),
                y_top: FpPt(iy),
                y_bottom: FpPt(*cur_y),
                fingerprint: img.data_id,
            });
            st.prev_space_after = img_sa_q26;
            *u16_cursor = para_u16_end + 1;
            return Ok(true);
        }

        if let Some(ch_item) = chart_by_u16.get(&att_offset) {
            let (_, col_w) = cols_geom[*cur_col];
            let ch_h = FpPt::from_f32(ch_item.spec.height_pt);
            let ch_w = FpPt::from_f32(ch_item.spec.width_pt).min(FpPt(col_w));
            let fn_reserve = measure_footnotes_reserve(cur_footnotes, &[], &mut cache.word_cache);
            if (!cur_lines.is_empty() || !cur_prims.is_empty())
                && *cur_y + ch_h.0 > base_max_y - fn_reserve
            {
                *col_max_y = (*col_max_y).max(*cur_y);
                if *cur_col + 1 < cols_geom.len() {
                    *cur_col += 1;
                    *cur_y = *sec_band_top_y;
                } else {
                    emit_column_rules_if_needed(
                        cur_prims,
                        sections[active_sec_idx].show_column_rule,
                        left_m.0,
                        cols_geom,
                        *sec_band_top_y,
                        *col_max_y,
                    );
                    flush_page(
                        pages,
                        cur_prims,
                        cur_lines,
                        cur_hits,
                        cur_footnotes,
                        cur_text_effects,
                        cur_rubies,
                        cur_wrap_grid,
                        &mut cache.word_cache,
                    );
                    *cur_col = 0;
                    *sec_band_top_y = top_m.0;
                    *cur_y = top_m.0;
                    *col_max_y = top_m.0;
                }
            }
            let (active_col_rel_x, active_col_w) = cols_geom[*cur_col];
            let para_st = maps.para_style_by_u16.get(&att_offset).copied();
            let active_col_x = match para_st.map(|s| s.alignment) {
                Some(pgx2_model::TextAlignment::Center) => {
                    FpPt(left_m.0 + active_col_rel_x + ((active_col_w - ch_w.0).max(0) / 2))
                }
                Some(pgx2_model::TextAlignment::Right) => {
                    FpPt(left_m.0 + active_col_rel_x + (active_col_w - ch_w.0).max(0))
                }
                _ => FpPt(left_m.0 + active_col_rel_x),
            };
            let is_centered_tight =
                para_st.is_some_and(|s| s.alignment == pgx2_model::TextAlignment::Center);
            let cy = *cur_y + FpPt::from_f32(if is_centered_tight { 2.3 } else { 4.0 }).0;
            let budget_c = SecurityBudget::strict_default();
            let (cdigest, csvg) = layout_and_render_chart_svg(
                ch_item,
                meta.chart_overrides.get(&ch_item.chart_id),
                &budget_c,
            )?;
            cur_prims.push(PagePrimitive::VectorChartBox {
                chart_id: ch_item.chart_id,
                x: active_col_x,
                y: FpPt(cy),
                width: ch_w,
                height: ch_h,
                digest_fnv64: cdigest,
                svg_group_pt: csvg,
            });
            *cur_y = cy + ch_h.0 + FpPt::from_f32(if is_centered_tight { 8.5 } else { 8.0 }).0;
            *col_max_y = (*col_max_y).max(*cur_y);
            block_metrics.push(BlockLayoutMetric {
                block_index: b_idx,
                utf16_min: *u16_cursor,
                utf16_max: para_u16_end,
                page_index: pages.len(),
                section_index: active_sec_idx,
                column_index: *cur_col,
                line_start_idx: cur_lines.len(),
                line_count: 0,
                x_left: active_col_x,
                x_right: FpPt(active_col_x.0 + ch_w.0),
                y_top: FpPt(cy),
                y_bottom: FpPt(*cur_y),
                fingerprint: cdigest,
            });
            st.prev_space_after = 0;
            *u16_cursor = para_u16_end + 1;
            return Ok(true);
        }
    }
    Ok(false)
}
