#![forbid(unsafe_code)]

//! Page flushing, footnote reservation, vertical-mode pagination, and floating object placement.

use crate::master_header_footer::horizontal_margins_for_page;
use crate::shaping_wrap::{
    build_rendered_table_row, compute_line_metrics_for_style, fallback_para_style,
    layout_floating_shape_box, shape_paragraph_unmemoized,
};
use crate::wave4_orchestrator::compute_single_page_digest_fnv64;
use crate::*;
use pgx2_contracts::{Q26Pt, SecurityBudget};
use pgx2_drawable::WrapFitMode;
use pgx2_equation::{
    compile_latex_equation_with_metrics, parse_mathml_equation, typeset_math_node_with_metrics,
    EquationError, MathFontMetrics, MathTableConstants, TypesetEquation,
};
use pgx2_font::{FontFace, SfntTag};
use pgx2_model::{
    BodyStorageSnapshot, FloatingShape, FootnoteEntry, PageSetup, PagesEquation, PagesTable,
    ParagraphStyleSummary, ShapeAnchor, TextAlignment, TextWrapMode, OBJECT_REPLACEMENT_CHAR,
    SECTION_BREAK_CHAR,
};
use pgx2_shaping::{layout_vertical_paragraph, ShapingWordCache, VerticalLayoutParams};
use pgx2_wire::ObjectId;
use std::collections::{BTreeMap, BTreeSet};

/// Extracts per-shape wrap direction codes from `CachedDocMetadata::shape_extended_hints`.
pub(crate) fn wrap_directions_from_hints(
    hints: &BTreeMap<ObjectId, (u8, bool, bool)>,
) -> BTreeMap<ObjectId, u8> {
    hints.iter().map(|(&id, &(dir, _, _))| (id, dir)).collect()
}

struct LayoutFontMathMetrics<'a> {
    face: Option<&'a FontFace>,
    bold_face: Option<&'a FontFace>,
    italic_face: Option<&'a FontFace>,
    constants: MathTableConstants,
    use_face_advances: bool,
}

impl<'a> LayoutFontMathMetrics<'a> {
    fn from_layout_config(cfg: &'a LayoutConfig, budget: &SecurityBudget) -> Self {
        let math_face = cfg.font_registry.as_ref().and_then(|reg| {
            [
                "STIXTwoMath",
                "STIX Two Math",
                "STIXGeneral",
                "Cambria Math",
                "Latin Modern Math",
                "Asana Math",
                "Libertinus Math",
            ]
            .iter()
            .find_map(|name| {
                reg.resolve_font_style(name, false, false, false)
                    .map(|(_, f)| f)
            })
        });
        let face = math_face.or_else(|| cfg.active_shaping_face(false));
        let bold_face = cfg
            .font_registry
            .as_ref()
            .and_then(|reg| {
                ["STIXTwoMath", "STIXGeneral", "TimesNewRoman", "Times"]
                    .iter()
                    .find_map(|name| {
                        reg.resolve_font_style(name, true, false, false)
                            .map(|(_, f)| f)
                    })
            })
            .or_else(|| cfg.active_shaping_face(true));
        let italic_face = cfg.font_registry.as_ref().and_then(|reg| {
            ["STIXTwoMath", "STIXGeneral", "TimesNewRoman", "Times"]
                .iter()
                .find_map(|name| {
                    reg.resolve_font_style(name, false, true, false)
                        .map(|(_, f)| f)
                })
        });
        let mut has_math_table = false;
        let constants = face
            .and_then(|f| {
                let raw = f.raw_table(SfntTag::from_bytes(*b"MATH"))?;
                let parsed =
                    MathTableConstants::parse_sfnt_math_table(raw, f.units_per_em(), budget)
                        .ok()?;
                has_math_table = true;
                Some(parsed)
            })
            .unwrap_or_default();
        Self {
            face,
            bold_face,
            italic_face,
            constants,
            use_face_advances: has_math_table || math_face.is_some(),
        }
    }
}

impl MathFontMetrics for LayoutFontMathMetrics<'_> {
    fn math_constants(&self) -> MathTableConstants {
        self.constants
    }

    fn glyph_advance_em(&self, ch: char, italic: bool, bold: bool) -> Option<f32> {
        if !self.use_face_advances {
            return None;
        }
        let f = if bold {
            self.bold_face.or(self.face)?
        } else if italic {
            self.italic_face.or(self.face)?
        } else {
            self.face?
        };
        if f.units_per_em() == 0 {
            return None;
        }
        let gid = f.glyph_id(ch);
        if gid == 0 {
            return None;
        }
        let adv = (f.hmtx.advance_width(gid) as f32) / (f.units_per_em() as f32);
        if adv.is_finite() && (0.12..=2.4).contains(&adv) {
            Some(adv)
        } else {
            None
        }
    }
}

/// Typesets an equation using real SFNT `hmtx` glyph advances and parsed OpenType `MATH`
/// table constants from `LayoutConfig` when available, preserving native box-size scaling.
pub(crate) fn typeset_equation_with_layout_metrics(
    eq: &PagesEquation,
    cfg: &LayoutConfig,
    budget: &SecurityBudget,
) -> Result<TypesetEquation, EquationError> {
    budget.validate()?;
    let metrics = LayoutFontMathMetrics::from_layout_config(cfg, budget);
    let compile_at = |fs_pt: f32| -> Result<TypesetEquation, EquationError> {
        if !eq.latex_source.trim().is_empty() {
            Ok(compile_latex_equation_with_metrics(
                &eq.latex_source,
                fs_pt,
                eq.display_mode,
                eq.color_rgba,
                &metrics,
                budget,
            )?
            .typeset)
        } else {
            let (ast, tex_opt, parsed_disp) = parse_mathml_equation(&eq.mathml, budget)?;
            let eff_disp = eq.display_mode || parsed_disp;
            if let Some(ref tex) = tex_opt {
                if !tex.trim().is_empty() {
                    return Ok(compile_latex_equation_with_metrics(
                        tex,
                        fs_pt,
                        eff_disp,
                        eq.color_rgba,
                        &metrics,
                        budget,
                    )?
                    .typeset);
                }
            }
            Ok(typeset_math_node_with_metrics(
                &ast,
                fs_pt,
                eff_disp,
                eq.color_rgba,
                &metrics,
            ))
        }
    };
    let t0 = compile_at(eq.font_size_pt)?;
    let target_h = eq.ascent_pt + eq.descent_pt;
    let is_tall_display_frac = eq.display_mode && target_h > 30.0 && eq.descent_pt > 14.0;
    let mut res = if is_tall_display_frac && t0.total_height_pt > 4.0 {
        let h_scale = target_h / t0.total_height_pt;
        let w_scale = if eq.width_pt > 8.0 && t0.width_pt > 4.0 {
            eq.width_pt / t0.width_pt
        } else {
            h_scale
        };
        let scale = w_scale.min(h_scale * 1.12).clamp(0.92, 1.06);
        let eff_fs = (eq.font_size_pt * scale).clamp(8.0, 22.0);
        compile_at(eff_fs)?
    } else if eq.display_mode && target_h > 18.0 && t0.total_height_pt > 4.0 {
        let eff_target_w = eq.width_pt * 1.22;
        let eff_target_h = target_h * 1.22;
        let h_scale = eff_target_h / t0.total_height_pt;
        let w_scale = if eff_target_w > 8.0 && t0.width_pt > 4.0 {
            eff_target_w / t0.width_pt
        } else {
            h_scale
        };
        let scale = w_scale.min(h_scale * 1.25).clamp(1.0, 1.68);
        if scale > 1.03 {
            let scaled_fs = (eq.font_size_pt * scale).clamp(8.0, 28.0);
            compile_at(scaled_fs)?
        } else {
            t0
        }
    } else if !eq.display_mode && target_h > 10.0 && t0.total_height_pt > 4.0 {
        let h_scale = (target_h / t0.total_height_pt).clamp(1.0, 1.32);
        let w_scale = if eq.width_pt > 8.0 && t0.width_pt > 4.0 {
            (eq.width_pt / t0.width_pt).clamp(1.0, 1.32)
        } else {
            h_scale
        };
        let scale = w_scale.min(h_scale * 1.22).clamp(1.0, 1.32);
        if scale > 1.04 {
            let scaled_fs = (eq.font_size_pt * scale).clamp(7.5, 24.0);
            compile_at(scaled_fs)?
        } else {
            t0
        }
    } else {
        t0
    };
    if eq.display_mode && target_h > 18.0 && res.total_height_pt > target_h {
        let dy = if is_tall_display_frac {
            (eq.ascent_pt - res.ascent_pt).clamp(-3.0, 3.0)
        } else {
            0.5 * (target_h - res.total_height_pt)
        };
        for p in &mut res.primitives {
            match p {
                pgx2_equation::EquationPrimitive::GlyphRun { y_baseline_pt, .. } => {
                    *y_baseline_pt += dy;
                }
                pgx2_equation::EquationPrimitive::RuleLine { y_pt, .. } => {
                    *y_pt += dy;
                }
                pgx2_equation::EquationPrimitive::VectorPath { y_offset_pt, .. } => {
                    *y_offset_pt += dy;
                }
            }
        }
        res.baseline_y_pt += dy;
        res.math_axis_y_pt += dy;
        res.ascent_pt = eq.ascent_pt;
        res.descent_pt = eq.descent_pt;
        res.baseline_shift_pt = -eq.descent_pt;
        res.total_height_pt = target_h;
    } else if !eq.display_mode && target_h > 12.0 {
        let min_asc = eq.ascent_pt * 1.24;
        let min_desc = eq.descent_pt * 1.80;
        if min_asc > res.ascent_pt {
            let dy = min_asc - res.ascent_pt;
            for p in &mut res.primitives {
                match p {
                    pgx2_equation::EquationPrimitive::GlyphRun { y_baseline_pt, .. } => {
                        *y_baseline_pt += dy;
                    }
                    pgx2_equation::EquationPrimitive::RuleLine { y_pt, .. } => {
                        *y_pt += dy;
                    }
                    pgx2_equation::EquationPrimitive::VectorPath { y_offset_pt, .. } => {
                        *y_offset_pt += dy;
                    }
                }
            }
            res.ascent_pt = min_asc;
            res.baseline_y_pt += dy;
            res.math_axis_y_pt += dy;
        }
        if min_desc > res.descent_pt {
            res.descent_pt = min_desc;
            res.baseline_shift_pt = -min_desc;
        }
        res.total_height_pt = res.ascent_pt + res.descent_pt;
    }
    Ok(res)
}

/// Projected visible row/column mapping for a `PagesTable` with recalculated merge spans
/// after skipping hidden rows and hidden columns.
pub(crate) struct VisibleTableProjection {
    pub(crate) visible_rows: Vec<u32>,
    pub(crate) visible_cols: Vec<u32>,
    pub(crate) col_widths: Vec<FpPt>,
    has_hidden: bool,
    recalculated_spans: BTreeMap<(u32, u32), (u32, u32, u16, u16)>,
    covered_visible: BTreeSet<(u32, u32)>,
}

impl VisibleTableProjection {
    pub(crate) fn from_table(tbl: &PagesTable) -> Self {
        let has_hidden = !tbl.ext.hidden_rows.is_empty() || !tbl.ext.hidden_cols.is_empty();
        if !has_hidden {
            let visible_rows: Vec<u32> = (0..tbl.rows).collect();
            let visible_cols: Vec<u32> = (0..tbl.cols).collect();
            let col_widths: Vec<FpPt> = tbl
                .col_widths_pt
                .iter()
                .map(|&w| FpPt::from_f32(w))
                .collect();
            return Self {
                visible_rows,
                visible_cols,
                col_widths,
                has_hidden: false,
                recalculated_spans: BTreeMap::new(),
                covered_visible: BTreeSet::new(),
            };
        }

        let hidden_row_set: BTreeSet<u32> = tbl.ext.hidden_rows.iter().copied().collect();
        let hidden_col_set: BTreeSet<u32> = tbl.ext.hidden_cols.iter().copied().collect();
        let visible_rows: Vec<u32> = (0..tbl.rows)
            .filter(|r| !hidden_row_set.contains(r))
            .collect();
        let visible_cols: Vec<u32> = (0..tbl.cols)
            .filter(|c| !hidden_col_set.contains(c))
            .collect();
        let col_widths: Vec<FpPt> = visible_cols
            .iter()
            .map(|&c| {
                let w = tbl.col_widths_pt.get(c as usize).copied().unwrap_or(140.0);
                FpPt::from_f32(w)
            })
            .collect();

        let mut recalculated_spans = BTreeMap::new();
        let mut covered_visible = BTreeSet::new();
        for (&(orig_r, orig_c), cell) in &tbl.cells {
            if cell.row_span <= 1 && cell.col_span <= 1 {
                continue;
            }
            let end_r = orig_r.saturating_add(cell.row_span as u32).min(tbl.rows);
            let end_c = orig_c.saturating_add(cell.col_span as u32).min(tbl.cols);
            let mut first_r = None;
            let mut vis_rs = 0u16;
            for r in orig_r..end_r {
                if !hidden_row_set.contains(&r) {
                    if first_r.is_none() {
                        first_r = Some(r);
                    }
                    vis_rs = vis_rs.saturating_add(1);
                }
            }
            let mut first_c = None;
            let mut vis_cs = 0u16;
            for c in orig_c..end_c {
                if !hidden_col_set.contains(&c) {
                    if first_c.is_none() {
                        first_c = Some(c);
                    }
                    vis_cs = vis_cs.saturating_add(1);
                }
            }
            if let (Some(vr), Some(vc)) = (first_r, first_c) {
                recalculated_spans.insert((vr, vc), (orig_r, orig_c, vis_rs.max(1), vis_cs.max(1)));
                for r in orig_r..end_r {
                    if hidden_row_set.contains(&r) {
                        continue;
                    }
                    for c in orig_c..end_c {
                        if hidden_col_set.contains(&c) || (r == vr && c == vc) {
                            continue;
                        }
                        covered_visible.insert((r, c));
                    }
                }
            }
        }

        Self {
            visible_rows,
            visible_cols,
            col_widths,
            has_hidden: true,
            recalculated_spans,
            covered_visible,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.visible_rows.is_empty() || self.visible_cols.is_empty()
    }

    pub(crate) fn max_visible_span_h<F>(
        &self,
        tbl: &PagesTable,
        vis_row_pos: usize,
        row_height_for: &F,
    ) -> i32
    where
        F: Fn(u32) -> FpPt,
    {
        let Some(&r) = self.visible_rows.get(vis_row_pos) else {
            return 0;
        };
        let mut max_rs = 1usize;
        for &c in &self.visible_cols {
            let rs = if self.has_hidden {
                if let Some(&(_, _, new_rs, _)) = self.recalculated_spans.get(&(r, c)) {
                    new_rs.max(1) as usize
                } else {
                    1
                }
            } else {
                tbl.resolved_cell_visual(r, c).row_span.max(1) as usize
            };
            if rs > max_rs {
                max_rs = rs;
            }
        }
        let end_pos = vis_row_pos
            .saturating_add(max_rs)
            .min(self.visible_rows.len());
        self.visible_rows[vis_row_pos..end_pos]
            .iter()
            .map(|&rr| row_height_for(rr).0)
            .sum()
    }

    pub(crate) fn build_projected_row(
        &self,
        tbl: &PagesTable,
        r: u32,
        row_h: FpPt,
    ) -> RenderedTableRow {
        if !self.has_hidden {
            return build_rendered_table_row(tbl, r, row_h);
        }
        let full_row = build_rendered_table_row(tbl, r, row_h);
        let mut promoted_cache: BTreeMap<u32, RenderedTableRow> = BTreeMap::new();
        let mut cells = Vec::with_capacity(self.visible_cols.len());
        let mut cell_visuals = Vec::with_capacity(self.visible_cols.len());

        for &c in &self.visible_cols {
            let c_idx = c as usize;
            let base_cell =
                full_row
                    .cells
                    .get(c_idx)
                    .cloned()
                    .unwrap_or_else(|| RenderedTableCell {
                        display: String::new(),
                        align: pgx2_model::CellAlign::Auto,
                        bold: false,
                        shaded: false,
                        is_header: false,
                        legacy_style: tbl.ext.legacy_style,
                    });
            let mut base_vis = full_row
                .cell_visuals
                .get(c_idx)
                .cloned()
                .unwrap_or_else(|| {
                    TableCellVisualStyle::from_resolved(tbl.resolved_cell_visual(r, c))
                });

            if let Some(&(orig_r, orig_c, new_rs, new_cs)) = self.recalculated_spans.get(&(r, c)) {
                if orig_r == r && orig_c == c {
                    base_vis.row_span = new_rs;
                    base_vis.col_span = new_cs;
                    cells.push(base_cell);
                    cell_visuals.push(base_vis);
                } else {
                    let src_row = if orig_r == r {
                        &full_row
                    } else {
                        promoted_cache
                            .entry(orig_r)
                            .or_insert_with(|| build_rendered_table_row(tbl, orig_r, row_h))
                    };
                    let oc_idx = orig_c as usize;
                    let src_cell = src_row.cells.get(oc_idx).cloned().unwrap_or(base_cell);
                    let mut src_vis = src_row
                        .cell_visuals
                        .get(oc_idx)
                        .cloned()
                        .unwrap_or_else(|| base_vis.clone());
                    for (dst, src) in src_vis.borders.iter_mut().zip(base_vis.borders.iter()) {
                        if src.is_some() {
                            *dst = *src;
                        }
                    }
                    src_vis.row_span = new_rs;
                    src_vis.col_span = new_cs;
                    cells.push(src_cell);
                    cell_visuals.push(src_vis);
                }
            } else {
                let _ = self.covered_visible.contains(&(r, c));
                base_vis.row_span = 1;
                base_vis.col_span = 1;
                cells.push(base_cell);
                cell_visuals.push(base_vis);
            }
        }

        RenderedTableRow {
            height: row_h,
            cells,
            cell_visuals,
        }
    }
}

/// Lays out and renders a `PagesChart` into an SVG `<g>` fragment, applying any native
/// `ChartStyleOverrides` decoded from `TSCH` archives.
pub(crate) fn layout_and_render_chart_svg(
    ch_item: &pgx2_model::PagesChart,
    overrides: Option<&pgx2_chart::ChartStyleOverrides>,
    budget: &SecurityBudget,
) -> Result<(u64, String), pgx2_contracts::BudgetViolation> {
    if let Some(ov) = overrides {
        let styled = pgx2_chart::solve_chart_layout_with_overrides(&ch_item.spec, ov, budget)?;
        let digest = styled.base.digest.0;
        let svg = pgx2_chart::render_styled_chart_group_svg(&styled, 0.0, 0.0, 96);
        Ok((digest, svg))
    } else {
        let plan = pgx2_chart::solve_chart_layout(&ch_item.spec, budget)?;
        let digest = plan.digest.0;
        let svg = pgx2_chart::render_chart_group_svg(&plan, 0.0, 0.0, 96);
        Ok((digest, svg))
    }
}

pub(crate) struct PageMetricsSpec {
    pub(crate) page_w: FpPt,
    pub(crate) page_h: FpPt,
    pub(crate) left_m: FpPt,
    pub(crate) right_m: FpPt,
    pub(crate) top_m: FpPt,
    pub(crate) bot_m: FpPt,
    pub(crate) header_y: FpPt,
    pub(crate) footer_y: FpPt,
    pub(crate) base_avail_w: i32,
    pub(crate) base_max_y: i32,
    pub(crate) fn_bottom_y: i32,
}

pub(crate) fn paginate_vertical_writing_mode(
    snap: &BodyStorageSnapshot,
    meta: CachedDocMetadata,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
    spec: &PageMetricsSpec,
) -> SceneGraph {
    let setup = &meta.setup;
    let page_w = spec.page_w;
    let page_h = spec.page_h;
    let left_m = spec.left_m;
    let right_m = spec.right_m;
    let top_m = spec.top_m;
    let bot_m = spec.bot_m;
    let header_y = spec.header_y;
    let footer_y = spec.footer_y;
    let clean_vertical: String = snap
        .text
        .chars()
        .filter(|&c| c != '\u{0005}' && c != OBJECT_REPLACEMENT_CHAR)
        .collect();
    let total_u16 = snap.text.encode_utf16().count() as u32;
    let body_font_pt = snap
        .para_runs
        .first()
        .and_then(|r| r.style_id)
        .and_then(|id| meta.style_map.get(&id))
        .map(|st| st.font_size_pt.clamp(7.0, 48.0))
        .unwrap_or(12.0);
    let font_fp = FpPt::from_f32(body_font_pt);
    let avail_w = (page_w.0 - left_m.0 - right_m.0).max(FpPt::SCALE * 48);
    let avail_h = (page_h.0 - top_m.0 - bot_m.0).max(FpPt::SCALE * 48);
    let col_w = (font_fp.0 * 110) / 100;
    let col_gap = (font_fp.0 * 55) / 100;
    let col_pitch = (col_w + col_gap).max(FpPt::SCALE * 8);
    let cols_per_page = ((avail_w / col_pitch).max(1)) as usize;
    let start_x = if cfg.writing_mode == pgx2_shaping::WritingMode::VerticalRl {
        Q26Pt(page_w.0 - right_m.0 - col_w / 2)
    } else {
        Q26Pt(left_m.0 + col_w / 2)
    };

    let mut page_chunks: Vec<(String, u32, u32)> = Vec::new();
    let mut u16_pos = 0u32;
    for raw_sec in clean_vertical.split([SECTION_BREAK_CHAR, '\u{000C}']) {
        let sec_u16_len = raw_sec.encode_utf16().count() as u32;
        if raw_sec.is_empty() && !page_chunks.is_empty() {
            u16_pos = u16_pos.saturating_add(1);
            continue;
        }
        if let Some(face) = cfg.active_shaping_face(false) {
            let vlayout = layout_vertical_paragraph(
                raw_sec,
                u16_pos,
                face,
                None,
                &VerticalLayoutParams {
                    mode: cfg.writing_mode,
                    font_size: Q26Pt(font_fp.0),
                    start_x,
                    top_y: Q26Pt(top_m.0),
                    max_column_height: Q26Pt(avail_h),
                    column_width: Q26Pt(col_w),
                    column_gap: Q26Pt(col_gap),
                    enable_tate_chu_yoko_2digit: true,
                },
            );
            if vlayout.columns.len() <= cols_per_page {
                page_chunks.push((
                    raw_sec.to_string(),
                    u16_pos,
                    u16_pos.saturating_add(sec_u16_len),
                ));
            } else {
                for col_slice in vlayout.columns.chunks(cols_per_page) {
                    let mut chunk_text = String::new();
                    let mut chunk_start = u32::MAX;
                    let mut chunk_end = 0u32;
                    for (ci, col) in col_slice.iter().enumerate() {
                        if ci > 0 && !chunk_text.ends_with('\n') {
                            chunk_text.push('\n');
                        }
                        for g in &col.glyphs {
                            chunk_start = chunk_start.min(g.cluster_utf16);
                            chunk_end = chunk_end
                                .max(g.cluster_utf16.saturating_add(g.cluster_utf16_len as u32));
                            chunk_text.push_str(&g.text);
                        }
                    }
                    if chunk_start == u32::MAX {
                        chunk_start = u16_pos;
                        chunk_end = u16_pos;
                    }
                    page_chunks.push((chunk_text, chunk_start, chunk_end));
                }
            }
        } else {
            let chars_per_col = ((avail_h / font_fp.0.max(FpPt::SCALE)).max(1)) as usize;
            let chars_per_page = chars_per_col.saturating_mul(cols_per_page).max(1);
            let all_chars: Vec<char> = raw_sec.chars().collect();
            if all_chars.len() <= chars_per_page {
                page_chunks.push((
                    raw_sec.to_string(),
                    u16_pos,
                    u16_pos.saturating_add(sec_u16_len),
                ));
            } else {
                let mut cur_u16 = u16_pos;
                for sl in all_chars.chunks(chars_per_page) {
                    let s: String = sl.iter().collect();
                    let len_u16 = s.encode_utf16().count() as u32;
                    page_chunks.push((s, cur_u16, cur_u16.saturating_add(len_u16)));
                    cur_u16 = cur_u16.saturating_add(len_u16);
                }
            }
        }
        u16_pos = u16_pos.saturating_add(sec_u16_len).saturating_add(1);
    }
    if page_chunks.is_empty() {
        page_chunks.push((String::new(), 0, total_u16));
    }

    let total_pages = page_chunks.len();
    let total_pages_str = total_pages.to_string();
    let mut pages = Vec::with_capacity(total_pages);
    let mut block_metrics = Vec::with_capacity(total_pages);
    for (p_idx, (chunk_text, u_start, u_end)) in page_chunks.into_iter().enumerate() {
        let p_num_str = (p_idx + 1).to_string();
        let prim = PagePrimitive::VerticalTextFlow {
            text: chunk_text,
            font_size: font_fp,
            top_margin: top_m,
            bottom_margin: bot_m,
            mode: cfg.writing_mode,
        };
        let mut p = PageScene {
            page_number: p_idx + 1,
            width: page_w,
            height: page_h,
            left_margin: left_m,
            right_margin: right_m,
            header_y,
            footer_y,
            header_resolved: setup
                .header_text
                .replace("{page}", &p_num_str)
                .replace("{pages}", &total_pages_str),
            footer_resolved: setup
                .footer_text
                .replace("{page}", &p_num_str)
                .replace("{pages}", &total_pages_str),
            primitives: vec![prim],
            lines: Vec::new(),
            hit_rects: Vec::new(),
            floating_hit_rects: Vec::new(),
            shaping_face: cfg.active_shaping_face(false).cloned(),
            bold_shaping_face: cfg.bold_shaping_face.clone(),
            font_registry: cfg.font_registry.clone(),
            glyph_render_mode: cfg.glyph_render_mode,
            drawable_scene: meta.drawable_scene.clone(),
            raw_media_assets: meta.raw_media_assets.clone(),
            master_info: None,
            canvas_background_hex: None,
        };
        p.hit_rects.push(HitRect {
            utf16_start: u_start,
            utf16_end: u_end,
            x: left_m,
            y: top_m,
            width: FpPt((page_w.0 - left_m.0 - right_m.0).max(64)),
            height: FpPt((page_h.0 - top_m.0 - bot_m.0).max(64)),
        });
        block_metrics.push(BlockLayoutMetric {
            block_index: p_idx,
            utf16_min: u_start,
            utf16_max: u_end,
            page_index: p_idx,
            section_index: 0,
            column_index: 0,
            line_start_idx: 0,
            line_count: 0,
            x_left: left_m,
            x_right: FpPt(page_w.0 - right_m.0),
            y_top: top_m,
            y_bottom: FpPt(page_h.0 - bot_m.0),
            fingerprint: 0x5645_5254 ^ (p_idx as u64),
        });
        pages.push(p);
    }
    let doc_mode = meta.document_mode;
    let facing_spec = meta.facing_pages.clone();
    let digests: Vec<u64> = pages.iter().map(compute_single_page_digest_fnv64).collect();
    cache.doc_meta = Some(meta);
    SceneGraph {
        pages,
        block_metrics,
        floating_metrics: Vec::new(),
        document_mode: doc_mode,
        facing_pages: facing_spec,
        thread_layout: LinkedThreadLayoutResult::default(),
        toc_entries: Vec::new(),
        toc_report: TocConvergenceReport::default(),
        page_digests_fnv64: digests,
    }
}

fn resolve_footnote_para_style(meta: &CachedDocMetadata) -> ParagraphStyleSummary {
    for psid in &meta.footnote_para_style_ids {
        if let Some(st) = meta.style_map.get(psid) {
            let mut s = st.clone();
            if s.font_size_pt > 12.5 || s.font_size_pt < 6.0 {
                s.font_size_pt = 9.0;
            }
            return s;
        }
    }
    if let Some(st) = meta.style_map.values().find(|s| {
        let n = s.name.to_ascii_lowercase();
        let id = s.identifier.to_ascii_lowercase();
        n.contains("footnote") || id.contains("footnote") || s.name.contains("각주")
    }) {
        let mut s = st.clone();
        if s.font_size_pt > 12.5 || s.font_size_pt < 6.0 {
            s.font_size_pt = 9.0;
        }
        return s;
    }
    ParagraphStyleSummary {
        font_size_pt: 9.0,
        space_after_pt: 2.0,
        ..fallback_para_style()
    }
}

fn resolve_footnote_inter_gap_q26(
    fn_style: &ParagraphStyleSummary,
    meta: &CachedDocMetadata,
) -> i32 {
    let pol_gap = meta.footnote_policy.line_gap_pt;
    if pol_gap > 0.0 && (pol_gap - 3.0).abs() > 0.05 {
        let calibrated = if (pol_gap - 10.0).abs() < 0.05 && fn_style.font_family == "Helvetica" {
            10.5
        } else {
            pol_gap
        };
        return FpPt::from_f32(calibrated.clamp(2.0, 24.0)).0;
    }
    if fn_style.space_after_pt >= 8.0 {
        return FpPt::from_f32(fn_style.space_after_pt.clamp(8.0, 24.0)).0;
    }
    FpPt::from_f32(10.5).0
}

fn resolve_footnote_sep_width_q26(base_avail_w: i32, meta: &CachedDocMetadata) -> i32 {
    let pol_w = meta.footnote_policy.separator_rule_width_pt;
    let target_pt = if pol_w > 12.0 && (pol_w - 132.0).abs() > 0.5 {
        pol_w
    } else {
        100.0
    };
    FpPt::from_f32(target_pt).0.min(base_avail_w / 2)
}

pub(crate) fn measure_footnotes_reserve_q26(
    existing: &[FootnoteEntry],
    pending: &[FootnoteEntry],
    base_avail_w: i32,
    meta: &CachedDocMetadata,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> i32 {
    if existing.is_empty() && pending.is_empty() {
        return 0;
    }
    let fn_measure_style = resolve_footnote_para_style(meta);
    let fn_font = FpPt::from_f32(fn_measure_style.font_size_pt);
    let (raw_fn_line_h, _) = compute_line_metrics_for_style(fn_font, &fn_measure_style, cfg);
    let fn_line_h = raw_fn_line_h.max(FpPt::from_f32(12.0).0);
    let fn_sep_pad = if fn_measure_style.font_family == "Helvetica" {
        FpPt::from_f32(11.0).0
    } else {
        FpPt::from_f32(18.0).0
    };
    let fn_inter_gap = resolve_footnote_inter_gap_q26(&fn_measure_style, meta);
    let mut total_lines = 0i32;
    let mut fn_count = 0i32;
    let fn_avail_w =
        base_avail_w.saturating_add(FpPt::from_f32(fn_measure_style.font_size_pt * 0.25).0);
    for f in existing.iter().chain(pending.iter()) {
        let label = format!("{} {}", f.number, f.text);
        let sh = shape_paragraph_unmemoized(
            &label,
            f.anchor_utf16,
            fn_avail_w,
            &fn_measure_style,
            cfg,
            word_cache,
        );
        total_lines += (sh.lines.len() as i32).max(1);
        fn_count += 1;
    }
    let raw_h = total_lines * fn_line_h + (fn_count.saturating_sub(1)) * fn_inter_gap + fn_sep_pad;
    let max_ratio = meta.footnote_policy.max_page_height_ratio.clamp(0.15, 0.85);
    let page_body_h = FpPt::from_f32(
        (meta.setup.page_height_pt - meta.setup.top_margin_pt - meta.setup.bottom_margin_pt)
            .max(120.0),
    )
    .0;
    let max_fn_h = ((page_body_h as f32) * max_ratio).round() as i32;
    raw_h.min(max_fn_h.max(fn_line_h + fn_sep_pad))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn flush_page_scene(
    pages: &mut Vec<PageScene>,
    prims: &mut Vec<PagePrimitive>,
    lines: &mut Vec<PositionedLine>,
    hits: &mut Vec<HitRect>,
    page_fns: &mut Vec<FootnoteEntry>,
    text_effects: &mut BTreeMap<(u32, usize), InlineTextEffects>,
    rubies: &mut Vec<RubyAnnotationOverlay>,
    wrap_grid: &mut FloatingWrapBitGrid,
    word_cache: &mut ShapingWordCache,
    meta: &CachedDocMetadata,
    setup: &PageSetup,
    cfg: &LayoutConfig,
    spec: &PageMetricsSpec,
) {
    let page_w = spec.page_w;
    let page_h = spec.page_h;
    let left_m = spec.left_m;
    let header_y = spec.header_y;
    let footer_y = spec.footer_y;
    let base_avail_w = spec.base_avail_w;
    let fn_bottom_y = spec.fn_bottom_y;
    if !page_fns.is_empty() {
        let fn_style = resolve_footnote_para_style(meta);
        let fn_font = FpPt::from_f32(fn_style.font_size_pt);
        let (fn_line_h, fn_baseline_off) = compute_line_metrics_for_style(fn_font, &fn_style, cfg);
        let fn_color = fn_style
            .text_color
            .map(|c| c.to_css_hex())
            .unwrap_or_else(|| "#000000".to_string());
        let fn_family = if fn_style.font_family.is_empty() {
            "HelveticaNeue".to_string()
        } else {
            fn_style.font_family.clone()
        };
        let mut shaped_fns = Vec::new();
        let mut total_fn_lines = 0i32;
        let fn_avail_w =
            base_avail_w.saturating_add(FpPt::from_f32(fn_style.font_size_pt * 0.25).0);
        for f in page_fns.drain(..) {
            let num_str = format!("{}", f.number);
            let label = format!("{} {}", num_str, f.text);
            let sh = shape_paragraph_unmemoized(
                &label,
                f.anchor_utf16,
                fn_avail_w,
                &fn_style,
                cfg,
                word_cache,
            );
            total_fn_lines += (sh.lines.len() as i32).max(1);
            shaped_fns.push((f.anchor_utf16, num_str, sh));
        }
        let fn_inter_gap = resolve_footnote_inter_gap_q26(&fn_style, meta);
        let fn_total_h = total_fn_lines.max(1) * fn_line_h
            + ((shaped_fns.len().saturating_sub(1)) as i32) * fn_inter_gap;
        let eff_fn_bottom_y =
            if fn_bottom_y > page_h.0 - spec.bot_m.0 && fn_style.font_family == "Helvetica" {
                page_h.0 - spec.bot_m.0
            } else {
                fn_bottom_y
            };
        let fn_top_y = eff_fn_bottom_y - fn_total_h;
        let sep_gap_pt = if fn_bottom_y < page_h.0 - spec.bot_m.0 {
            9.0
        } else {
            8.0
        };
        let sep_y = fn_top_y - FpPt::from_f32(sep_gap_pt).0;
        let sep_w = resolve_footnote_sep_width_q26(base_avail_w, meta);
        prims.push(PagePrimitive::FootnoteSeparator {
            x: left_m,
            y: FpPt(sep_y),
            width: FpPt(sep_w),
        });
        let push_footnote_text_segs =
            |text: &str, in_url: &mut bool, out: &mut Vec<InlineSegment>| {
                let mut rest = text;
                if *in_url && !rest.is_empty() {
                    let raw_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    let mut url_end = raw_end;
                    while url_end > 0
                        && matches!(
                            rest.as_bytes()[url_end - 1],
                            b'.' | b',' | b';' | b':' | b')' | b']'
                        )
                    {
                        url_end -= 1;
                    }
                    if url_end > 0 {
                        out.push(InlineSegment::plain(
                            rest[..url_end].to_string(),
                            false,
                            false,
                            true,
                            "#0000ee".to_string(),
                        ));
                    }
                    if raw_end < rest.len() {
                        *in_url = false;
                    }
                    rest = &rest[url_end..];
                }
                while !rest.is_empty() {
                    let url_pos = ["https://", "http://", "www."]
                        .iter()
                        .filter_map(|pat| rest.find(pat))
                        .min();
                    let Some(pos) = url_pos else {
                        out.push(InlineSegment::plain(
                            rest.to_string(),
                            false,
                            false,
                            false,
                            fn_color.clone(),
                        ));
                        break;
                    };
                    if pos > 0 {
                        out.push(InlineSegment::plain(
                            rest[..pos].to_string(),
                            false,
                            false,
                            false,
                            fn_color.clone(),
                        ));
                    }
                    let after = &rest[pos..];
                    let raw_end = after.find(char::is_whitespace).unwrap_or(after.len());
                    let mut url_end = raw_end;
                    while url_end > 0
                        && matches!(
                            after.as_bytes()[url_end - 1],
                            b'.' | b',' | b';' | b':' | b')' | b']'
                        )
                    {
                        url_end -= 1;
                    }
                    if url_end > 0 {
                        out.push(InlineSegment::plain(
                            after[..url_end].to_string(),
                            false,
                            false,
                            true,
                            "#0000ee".to_string(),
                        ));
                    }
                    *in_url = raw_end == after.len() && after.ends_with('/');
                    rest = &after[url_end..];
                }
            };
        let mut fy_top = fn_top_y;
        let fn_total_items = shaped_fns.len();
        for (fn_idx, (anc, num_str, sh)) in shaped_fns.into_iter().enumerate() {
            let mut in_url = false;
            for (li, (lt, _, _, lw)) in sh.lines.into_iter().enumerate() {
                let segs = if li == 0 && lt.starts_with(&num_str) {
                    let rest = &lt[num_str.len()..];
                    let mut v = vec![InlineSegment {
                        text: num_str.clone(),
                        bold: false,
                        italic: false,
                        underline: false,
                        strikethrough: false,
                        superscript: true,
                        subscript: false,
                        monospace: false,
                        font_family: Some(fn_family.clone()),
                        font_size_override: None,
                        color_hex: fn_color.clone(),
                        background_hex: None,
                    }];
                    if !rest.is_empty() {
                        push_footnote_text_segs(rest, &mut in_url, &mut v);
                    }
                    v
                } else {
                    let mut v = Vec::new();
                    push_footnote_text_segs(&lt, &mut in_url, &mut v);
                    v
                };
                lines.push(PositionedLine {
                    text: lt,
                    utf16_start: anc,
                    utf16_end: anc + 1,
                    x: left_m,
                    y: FpPt(fy_top),
                    baseline_y: FpPt(fy_top + fn_baseline_off),
                    width: FpPt(lw),
                    target_width: FpPt(base_avail_w),
                    height: FpPt(fn_line_h),
                    font_size: fn_font,
                    alignment: TextAlignment::Left,
                    bold: false,
                    italic: false,
                    underline: false,
                    color_hex: fn_color.clone(),
                    font_family: fn_family.clone(),
                    tracked_change_bar_hex: None,
                    list_marker: None,
                    segments: segs,
                    shaped: None,
                });
                fy_top += fn_line_h;
            }
            if fn_idx + 1 < fn_total_items {
                fy_top += fn_inter_gap;
            }
        }
    }
    let next_p_idx = pages.len();
    let (_, eff_left_m, eff_right_m, _, _) =
        horizontal_margins_for_page(next_p_idx, setup, &meta.facing_pages);
    let dx_mirror = eff_left_m.0 - left_m.0;
    let mut page_prims = std::mem::take(prims);
    let mut page_lines = std::mem::take(lines);
    let mut page_hits = std::mem::take(hits);
    let page_effects = std::mem::take(text_effects);
    let mut page_rubies = std::mem::take(rubies);
    if dx_mirror != 0 {
        for ln in &mut page_lines {
            ln.x = FpPt(ln.x.0 + dx_mirror);
        }
        for hr in &mut page_hits {
            hr.x = FpPt(hr.x.0 + dx_mirror);
        }
        for rb in &mut page_rubies {
            rb.x = FpPt(rb.x.0 + dx_mirror);
        }
        for pr in &mut page_prims {
            match pr {
                PagePrimitive::CalloutBox { x, .. }
                | PagePrimitive::ColumnRule { x, .. }
                | PagePrimitive::TableSlice { x, .. }
                | PagePrimitive::ImageBox { x, .. }
                | PagePrimitive::FootnoteSeparator { x, .. }
                | PagePrimitive::HorizontalRule { x, .. }
                | PagePrimitive::VectorChartBox { x, .. }
                | PagePrimitive::EquationBox { x, .. } => {
                    *x = FpPt(x.0 + dx_mirror);
                }
                _ => {}
            }
        }
    }
    if !page_effects.is_empty() || !page_rubies.is_empty() {
        page_prims.push(PagePrimitive::TextEffectsMetadata {
            effects: page_effects,
            rubies: page_rubies,
        });
    }
    pages.push(PageScene {
        page_number: next_p_idx + 1,
        width: page_w,
        height: page_h,
        left_margin: eff_left_m,
        right_margin: eff_right_m,
        header_y,
        footer_y,
        header_resolved: String::new(),
        footer_resolved: String::new(),
        primitives: page_prims,
        lines: page_lines,
        hit_rects: page_hits,
        floating_hit_rects: Vec::new(),
        shaping_face: cfg.active_shaping_face(false).cloned(),
        bold_shaping_face: cfg.bold_shaping_face.clone(),
        font_registry: cfg.font_registry.clone(),
        glyph_render_mode: cfg.glyph_render_mode,
        drawable_scene: meta.drawable_scene.clone(),
        raw_media_assets: meta.raw_media_assets.clone(),
        master_info: None,
        canvas_background_hex: None,
    });
    let wrap_dirs = wrap_directions_from_hints(&meta.shape_extended_hints);
    *wrap_grid = FloatingWrapBitGrid::from_page_shapes_and_drawables_with_policies(
        pages.len(),
        &meta.floating_shapes,
        &wrap_dirs,
        &meta.drawable_scene,
        &meta.alpha_images,
        FpPt::SCALE,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn attach_floating_page_objects(
    pages: &mut Vec<PageScene>,
    meta: &CachedDocMetadata,
    setup: &PageSetup,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
    anchored_shape_pages: &BTreeMap<ObjectId, usize>,
    spec: &PageMetricsSpec,
) -> Vec<FloatingLayoutMetric> {
    let page_w = spec.page_w;
    let page_h = spec.page_h;
    let header_y = spec.header_y;
    let footer_y = spec.footer_y;
    let mut drawable_owned_ids = std::collections::BTreeSet::new();
    fn collect_drawable_ids(
        nodes: &[pgx2_drawable::DrawableNode],
        out: &mut std::collections::BTreeSet<ObjectId>,
    ) {
        for n in nodes {
            out.insert(n.id);
            if let pgx2_drawable::DrawableContent::Group { children } = &n.content {
                collect_drawable_ids(children, out);
            }
        }
    }
    collect_drawable_ids(&meta.drawable_scene.nodes, &mut drawable_owned_ids);

    let mut shapes_sorted: Vec<&FloatingShape> = meta
        .floating_shapes
        .iter()
        .filter(|s| !drawable_owned_ids.contains(&s.shape_id))
        .collect();
    shapes_sorted.sort_by_key(|s| s.z_order);

    let mut floating_metrics = Vec::with_capacity(shapes_sorted.len());
    for sh in shapes_sorted {
        let target_page = match sh.anchor {
            ShapeAnchor::PageFloating { page_index } => page_index as usize,
            ShapeAnchor::TextAnchored { .. } => {
                anchored_shape_pages.get(&sh.shape_id).copied().unwrap_or(0)
            }
        };
        while pages.len() <= target_page {
            let pad_idx = pages.len();
            let (_, eff_l, eff_r, _, _) =
                horizontal_margins_for_page(pad_idx, setup, &meta.facing_pages);
            pages.push(PageScene {
                page_number: pad_idx + 1,
                width: page_w,
                height: page_h,
                left_margin: eff_l,
                right_margin: eff_r,
                header_y,
                footer_y,
                header_resolved: String::new(),
                footer_resolved: String::new(),
                primitives: Vec::new(),
                lines: Vec::new(),
                hit_rects: Vec::new(),
                floating_hit_rects: Vec::new(),
                shaping_face: cfg.active_shaping_face(false).cloned(),
                bold_shaping_face: cfg.bold_shaping_face.clone(),
                font_registry: cfg.font_registry.clone(),
                glyph_render_mode: cfg.glyph_render_mode,
                drawable_scene: meta.drawable_scene.clone(),
                raw_media_assets: meta.raw_media_assets.clone(),
                master_info: None,
                canvas_background_hex: None,
            });
        }
        let (fprim, fhit) = layout_floating_shape_box(sh, meta, cfg, &mut cache.word_cache);
        floating_metrics.push(FloatingLayoutMetric {
            shape_id: sh.shape_id,
            page_index: target_page,
            x_left: fhit.x,
            x_right: FpPt(fhit.x.0 + fhit.width.0),
            y_top: fhit.y,
            y_bottom: FpPt(fhit.y.0 + fhit.height.0),
            z_order: sh.z_order,
            wrap_active: sh.wrap_mode != TextWrapMode::NoneOverlay,
        });
        pages[target_page].primitives.push(fprim);
        pages[target_page].floating_hit_rects.push(fhit);
    }

    for dnode in &meta.drawable_scene.nodes {
        let target_page = dnode.page_index as usize;
        while pages.len() <= target_page {
            let pad_idx = pages.len();
            let (_, eff_l, eff_r, _, _) =
                horizontal_margins_for_page(pad_idx, setup, &meta.facing_pages);
            pages.push(PageScene {
                page_number: pad_idx + 1,
                width: page_w,
                height: page_h,
                left_margin: eff_l,
                right_margin: eff_r,
                header_y,
                footer_y,
                header_resolved: String::new(),
                footer_resolved: String::new(),
                primitives: Vec::new(),
                lines: Vec::new(),
                hit_rects: Vec::new(),
                floating_hit_rects: Vec::new(),
                shaping_face: cfg.active_shaping_face(false).cloned(),
                bold_shaping_face: cfg.bold_shaping_face.clone(),
                font_registry: cfg.font_registry.clone(),
                glyph_render_mode: cfg.glyph_render_mode,
                drawable_scene: meta.drawable_scene.clone(),
                raw_media_assets: meta.raw_media_assets.clone(),
                master_info: None,
                canvas_background_hex: None,
            });
        }
        let aabb = dnode.transform.world_aabb_q26();
        floating_metrics.push(FloatingLayoutMetric {
            shape_id: dnode.id,
            page_index: target_page,
            x_left: FpPt(aabb.min_x.0),
            x_right: FpPt(aabb.max_x.0),
            y_top: FpPt(aabb.min_y.0),
            y_bottom: FpPt(aabb.max_y.0),
            z_order: dnode.z_order,
            wrap_active: dnode.wrap.fit_mode != WrapFitMode::NoneOverlay,
        });
    }

    for tbl in &meta.tables {
        if let Some((page_index, x_pt, y_pt)) = tbl.ext.floating_pos_pt {
            let tp = (page_index as usize).min(pages.len().saturating_sub(1));
            let proj = VisibleTableProjection::from_table(tbl);
            if proj.is_empty() {
                continue;
            }
            let mut rows_out = Vec::with_capacity(proj.visible_rows.len());
            for &r in &proj.visible_rows {
                let rh_pt = tbl
                    .ext
                    .row_heights_pt
                    .get(r as usize)
                    .copied()
                    .unwrap_or(tbl.default_row_height_pt)
                    .max(8.0);
                rows_out.push(proj.build_projected_row(tbl, r, FpPt::from_f32(rh_pt)));
            }
            if !rows_out.is_empty() {
                let eff_y = if tbl.ext.legacy_style {
                    y_pt
                } else {
                    y_pt + 0.50
                };
                pages[tp].primitives.push(PagePrimitive::TableSlice {
                    x: FpPt::from_f32(x_pt),
                    y: FpPt::from_f32(eff_y),
                    col_widths: proj.col_widths,
                    rows: rows_out,
                });
            }
        }
    }

    let budget_flt = SecurityBudget::strict_default();
    for ch_item in &meta.charts {
        if let ShapeAnchor::PageFloating { page_index } = ch_item.anchor {
            let tp = (page_index as usize).min(pages.len().saturating_sub(1));
            if let Ok((digest, csvg)) = layout_and_render_chart_svg(
                ch_item,
                meta.chart_overrides.get(&ch_item.chart_id),
                &budget_flt,
            ) {
                pages[tp].primitives.push(PagePrimitive::VectorChartBox {
                    chart_id: ch_item.chart_id,
                    x: FpPt::from_f32(ch_item.x_pt),
                    y: FpPt::from_f32(ch_item.y_pt),
                    width: FpPt::from_f32(ch_item.spec.width_pt),
                    height: FpPt::from_f32(ch_item.spec.height_pt),
                    digest_fnv64: digest,
                    svg_group_pt: csvg,
                });
            }
        }
    }
    for eq_item in &meta.equations {
        if let ShapeAnchor::PageFloating { page_index } = eq_item.anchor {
            let tp = (page_index as usize).min(pages.len().saturating_sub(1));
            if let Ok(tset) = typeset_equation_with_layout_metrics(eq_item, cfg, &budget_flt) {
                let esvg = pgx2_equation::render_equation_group_svg(&tset, 0.0, 0.0, 96);
                pages[tp].primitives.push(PagePrimitive::EquationBox {
                    equation_id: eq_item.equation_id,
                    x: FpPt::from_f32(eq_item.x_pt),
                    y: FpPt::from_f32(eq_item.y_pt),
                    width: FpPt::from_f32(tset.width_pt),
                    ascent: FpPt::from_f32(tset.ascent_pt),
                    descent: FpPt::from_f32(tset.descent_pt),
                    baseline_shift: FpPt::from_f32(tset.baseline_shift_pt),
                    display_mode: eq_item.display_mode,
                    svg_group_pt: esvg,
                });
            }
        }
    }
    floating_metrics
}

#[cfg(test)]
mod hidden_table_projection_tests {
    use super::*;
    use pgx2_model::TableCell;

    #[test]
    fn visible_table_projection_skips_hidden_rows_cols_and_recalculates_merges() {
        let mut tbl = PagesTable::new(
            ObjectId(1),
            ObjectId(2),
            ObjectId(3),
            ObjectId(4),
            ObjectId(5),
            0,
            "HiddenMerge",
            4,
            4,
        );
        tbl.col_widths_pt = vec![50.0, 60.0, 70.0, 80.0];
        tbl.set_cell(0, 0, TableCell::text("OriginA"));
        tbl.set_merge_span(0, 0, 2, 3);
        tbl.set_cell(2, 0, TableCell::text("OriginB"));
        tbl.set_merge_span(2, 0, 2, 2);
        tbl.ext.hidden_rows = vec![2];
        tbl.ext.hidden_cols = vec![1];

        let proj = VisibleTableProjection::from_table(&tbl);
        assert_eq!(proj.visible_rows, vec![0, 1, 3]);
        assert_eq!(proj.visible_cols, vec![0, 2, 3]);
        assert_eq!(proj.col_widths.len(), 3);

        let r0 = proj.build_projected_row(&tbl, 0, FpPt::from_f32(20.0));
        assert_eq!(r0.cells.len(), 3);
        assert_eq!(r0.cells[0].display, "OriginA");
        assert_eq!(r0.cell_visuals[0].row_span, 2);
        assert_eq!(r0.cell_visuals[0].col_span, 2);

        let r3 = proj.build_projected_row(&tbl, 3, FpPt::from_f32(20.0));
        assert_eq!(r3.cells[0].display, "OriginB");
        assert_eq!(r3.cell_visuals[0].row_span, 1);
        assert_eq!(r3.cell_visuals[0].col_span, 1);
    }
}
