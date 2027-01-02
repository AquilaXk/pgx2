#![forbid(unsafe_code)]

use crate::frame_threader::{LinkedThreadFlowEngine, LinkedThreadLayoutResult};
use crate::keep_widow_solver::{FootnoteEndnotePaginator, PreShapedFootnoteInput};
use crate::master_header_footer::{
    finalize_page_masters_on_pages, horizontal_margins_for_page, section_requires_blank_parity_page,
};
use crate::toc_paginator::{
    LaidOutTocPageSlice, TocConvergenceReport, TocFixedPointSolver, TocPageDigest64,
};
use crate::wrap_bitgrid::FloatingWrapBitGrid;
use crate::{
    fallback_para_style, layout_floating_shape_box, shape_paragraph_unmemoized, BlockLayoutMetric,
    CachedDocMetadata, FloatingLayoutMetric, FpPt, InlineSegment, LayoutConfig, PagePrimitive,
    PageScene, PositionedLine, SceneGraph,
};
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::WrapFitMode;
use pgx2_model::{
    harvest_toc_candidates, BodyStorageSnapshot, DocumentMode, FootnoteEntry, FootnoteMarkFormat,
    FootnoteNumberingRestart, FootnotePlacementKind, ModelError, PagesSection,
    ParagraphStyleSummary, SectionStartKind, ShapeAnchor, TextAlignment, TextWrapMode,
    TocResolvedEntry,
};
use pgx2_shaping::ShapingWordCache;
use std::collections::BTreeMap;

#[inline]
fn fnv_mix_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}

#[inline]
fn fnv_mix_i32(h: u64, v: i32) -> u64 {
    fnv_mix_bytes(h, &v.to_le_bytes())
}

pub fn compute_single_page_digest_fnv64(page: &PageScene) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    h = fnv_mix_i32(h, page.page_number as i32);
    h = fnv_mix_i32(h, page.width.0);
    h = fnv_mix_i32(h, page.height.0);
    h = fnv_mix_i32(h, page.left_margin.0);
    h = fnv_mix_i32(h, page.right_margin.0);
    h = fnv_mix_bytes(h, page.header_resolved.as_bytes());
    h = fnv_mix_bytes(h, page.footer_resolved.as_bytes());
    h = fnv_mix_i32(h, page.primitives.len() as i32);

    for ln in &page.lines {
        h = fnv_mix_i32(h, ln.x.0);
        h = fnv_mix_i32(h, ln.baseline_y.0);
        h = fnv_mix_i32(h, ln.width.0);
        h = fnv_mix_bytes(h, ln.text.as_bytes());
    }
    for prim in &page.primitives {
        match prim {
            PagePrimitive::LinkedTextFrameBox(lf) => {
                h = fnv_mix_i32(h, lf.thread_id as i32);
                h = fnv_mix_i32(h, lf.order_in_thread as i32);
                h = fnv_mix_i32(h, lf.lines.len() as i32);
                h = fnv_mix_i32(h, lf.utf16_start as i32);
                h = fnv_mix_i32(h, lf.utf16_end as i32);
            }
            PagePrimitive::TocBlockSlice(ts) => {
                h = fnv_mix_i32(h, ts.entries.len() as i32);
                for e in &ts.entries {
                    h = fnv_mix_i32(h, e.target_page_index as i32);
                    h = fnv_mix_bytes(h, e.formatted_page_label.as_bytes());
                }
            }
            PagePrimitive::FloatingShapeBox { shape_id, x, y, .. } => {
                h = fnv_mix_i32(h, shape_id.0 as i32);
                h = fnv_mix_i32(h, x.0);
                h = fnv_mix_i32(h, y.0);
            }
            PagePrimitive::FootnoteSeparator { x, y, width } => {
                h = fnv_mix_i32(h, x.0);
                h = fnv_mix_i32(h, y.0);
                h = fnv_mix_i32(h, width.0);
            }
            PagePrimitive::VectorChartBox {
                chart_id,
                x,
                y,
                digest_fnv64,
                ..
            } => {
                h = fnv_mix_i32(h, chart_id.0 as i32);
                h = fnv_mix_i32(h, x.0);
                h = fnv_mix_i32(h, y.0);
                h = fnv_mix_bytes(h, &digest_fnv64.to_le_bytes());
            }
            PagePrimitive::EquationBox {
                equation_id,
                x,
                y,
                svg_group_pt,
                ..
            } => {
                h = fnv_mix_i32(h, equation_id.0 as i32);
                h = fnv_mix_i32(h, x.0);
                h = fnv_mix_i32(h, y.0);
                h = fnv_mix_bytes(h, svg_group_pt.as_bytes());
            }
            _ => {
                h = fnv_mix_i32(h, 1);
            }
        }
    }
    h
}

pub fn compute_page_digests_fnv64(pages: &[PageScene]) -> Vec<u64> {
    pages.iter().map(compute_single_page_digest_fnv64).collect()
}

fn make_blank_page_scene(
    page_number: usize,
    meta: &CachedDocMetadata,
    cfg: &LayoutConfig,
    custom_w_pt: Option<f32>,
    custom_h_pt: Option<f32>,
    bg_hex: Option<String>,
) -> PageScene {
    let setup = &meta.setup;
    let w = FpPt::from_f32(custom_w_pt.unwrap_or(setup.page_width_pt));
    let h = FpPt::from_f32(custom_h_pt.unwrap_or(setup.page_height_pt));
    let (_, left_m, right_m, _, _) =
        horizontal_margins_for_page(page_number.saturating_sub(1), setup, &meta.facing_pages);
    let header_y = FpPt::from_f32(setup.header_margin_pt);
    let footer_y = FpPt(h.0 - FpPt::from_f32(setup.footer_margin_pt).0);

    PageScene {
        page_number,
        width: w,
        height: h,
        left_margin: left_m,
        right_margin: right_m,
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
        canvas_background_hex: bg_hex,
    }
}

pub fn paginate_page_layout_mode(
    snap: &BodyStorageSnapshot,
    sections: &[PagesSection],
    meta: &CachedDocMetadata,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> Result<SceneGraph, ModelError> {
    let budget = SecurityBudget::strict_default();
    let mut max_page_idx = meta.linked_threads.max_referenced_page_index().unwrap_or(0) as usize;
    for sh in &meta.floating_shapes {
        if let ShapeAnchor::PageFloating { page_index } = sh.anchor {
            max_page_idx = max_page_idx.max(page_index as usize);
        }
    }
    for dn in &meta.drawable_scene.nodes {
        max_page_idx = max_page_idx.max(dn.page_index as usize);
    }
    for toc in &meta.toc_definitions {
        if let Some(cp) = toc.canvas_page_index {
            max_page_idx = max_page_idx.max(cp as usize);
        }
    }
    let total_pages = (max_page_idx + 1).max(meta.linked_threads.canvas_pages.len().max(1));
    budget.check_paginated_pages(total_pages)?;

    let mut canvas_by_idx = BTreeMap::new();
    for cp in &meta.linked_threads.canvas_pages {
        canvas_by_idx.insert(cp.page_index as usize, cp);
    }

    let mut pages = Vec::with_capacity(total_pages);
    let mut page_sec_indices = Vec::with_capacity(total_pages);
    let mut page_suppress_masters = Vec::with_capacity(total_pages);

    for p_idx in 0..total_pages {
        let cp_opt = canvas_by_idx.get(&p_idx).copied();
        let sec_idx = cp_opt
            .and_then(|cp| sections.iter().position(|s| s.section_id == cp.section_id))
            .unwrap_or(0);
        let bg_hex = cp_opt
            .and_then(|cp| cp.background_rgba)
            .map(|c| c.to_css_hex());
        let cw = cp_opt.and_then(|cp| cp.custom_width_pt);
        let ch = cp_opt.and_then(|cp| cp.custom_height_pt);
        let suppress = cp_opt.map(|cp| cp.suppress_master_objects).unwrap_or(false);

        pages.push(make_blank_page_scene(p_idx + 1, meta, cfg, cw, ch, bg_hex));
        page_sec_indices.push(sec_idx);
        page_suppress_masters.push(suppress);
    }

    let mut floating_metrics = Vec::new();
    let mut shapes_sorted: Vec<_> = meta.floating_shapes.iter().collect();
    shapes_sorted.sort_by_key(|s| s.z_order);
    for sh in shapes_sorted {
        if meta
            .drawable_scene
            .nodes
            .iter()
            .any(|n| n.id == sh.shape_id && n.transform.rotation_deg.abs() > 0.1)
        {
            continue;
        }
        let p_idx = match sh.anchor {
            ShapeAnchor::PageFloating { page_index } => (page_index as usize).min(total_pages - 1),
            ShapeAnchor::TextAnchored { .. } => 0,
        };
        let (fprim, fhit) = layout_floating_shape_box(sh, meta, cfg, word_cache);
        floating_metrics.push(FloatingLayoutMetric {
            shape_id: sh.shape_id,
            page_index: p_idx,
            x_left: fhit.x,
            x_right: FpPt(fhit.x.0 + fhit.width.0),
            y_top: fhit.y,
            y_bottom: FpPt(fhit.y.0 + fhit.height.0),
            z_order: sh.z_order,
            wrap_active: sh.wrap_mode != TextWrapMode::NoneOverlay,
        });
        pages[p_idx].primitives.push(fprim);
        pages[p_idx].floating_hit_rects.push(fhit);
    }

    for dnode in &meta.drawable_scene.nodes {
        let p_idx = (dnode.page_index as usize).min(total_pages - 1);
        let aabb = dnode.transform.world_aabb_q26();
        floating_metrics.push(FloatingLayoutMetric {
            shape_id: dnode.id,
            page_index: p_idx,
            x_left: FpPt(aabb.min_x.0),
            x_right: FpPt(aabb.max_x.0),
            y_top: FpPt(aabb.min_y.0),
            y_bottom: FpPt(aabb.max_y.0),
            z_order: dnode.z_order,
            wrap_active: dnode.wrap.fit_mode != WrapFitMode::NoneOverlay,
        });
    }

    let mut wrap_grids = BTreeMap::new();
    let wrap_dirs =
        crate::paginator_objects::wrap_directions_from_hints(&meta.shape_extended_hints);
    for p_idx in 0..pages.len() {
        let wg = FloatingWrapBitGrid::from_page_shapes_and_drawables_with_policies(
            p_idx,
            &meta.floating_shapes,
            &wrap_dirs,
            &meta.drawable_scene,
            &meta.alpha_images,
            FpPt::SCALE,
        );
        if !wg.is_empty() {
            wrap_grids.insert(p_idx, wg);
        }
    }

    let thread_layout = LinkedThreadFlowEngine::flow_all_threads(
        &meta.linked_threads,
        &wrap_grids,
        cfg,
        word_cache,
        &budget,
    )?;

    for lf in &thread_layout.frames {
        if let Some(page) = pages.get_mut(lf.page_index) {
            page.primitives
                .push(PagePrimitive::LinkedTextFrameBox(lf.clone()));
        }
    }

    for tbl in &meta.tables {
        let (page_index, x_pt, y_pt) = tbl.ext.floating_pos_pt.unwrap_or((
            0,
            meta.setup.left_margin_pt,
            meta.setup.top_margin_pt,
        ));
        let tp = (page_index as usize).min(pages.len().saturating_sub(1));
        let col_widths: Vec<FpPt> = tbl
            .col_widths_pt
            .iter()
            .map(|&w| FpPt::from_f32(w))
            .collect();
        let mut rows_out = Vec::with_capacity(tbl.rows as usize);
        for r in 0..tbl.rows {
            let rh_pt = tbl
                .ext
                .row_heights_pt
                .get(r as usize)
                .copied()
                .unwrap_or(tbl.default_row_height_pt)
                .max(8.0);
            rows_out.push(crate::build_rendered_table_row(
                tbl,
                r,
                FpPt::from_f32(rh_pt),
            ));
        }
        if !rows_out.is_empty() {
            pages[tp].primitives.push(PagePrimitive::TableSlice {
                x: FpPt::from_f32(x_pt),
                y: FpPt::from_f32(y_pt),
                col_widths,
                rows: rows_out,
            });
        }
    }

    for ch_item in &meta.charts {
        let tp = match ch_item.anchor {
            ShapeAnchor::PageFloating { page_index } => {
                (page_index as usize).min(pages.len().saturating_sub(1))
            }
            ShapeAnchor::TextAnchored { .. } => 0,
        };
        if let Ok((digest, csvg)) = crate::paginator_objects::layout_and_render_chart_svg(
            ch_item,
            meta.chart_overrides.get(&ch_item.chart_id),
            &budget,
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
    for eq_item in &meta.equations {
        let tp = match eq_item.anchor {
            ShapeAnchor::PageFloating { page_index } => {
                (page_index as usize).min(pages.len().saturating_sub(1))
            }
            ShapeAnchor::TextAnchored { .. } => 0,
        };
        if let Ok(tset) =
            crate::paginator_objects::typeset_equation_with_layout_metrics(eq_item, cfg, &budget)
        {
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

    let blank_flags = vec![false; pages.len()];
    let mut chapter_titles = vec![String::new(); pages.len()];
    for (&tid, story) in &meta.linked_threads.stories {
        if let Some(sum) = thread_layout.summaries.get(&tid) {
            let paras = story.paragraphs();
            for &(p_pos, _, page_i) in &sum.heading_page_locations {
                if page_i < chapter_titles.len() && chapter_titles[page_i].is_empty() {
                    if let Some(pv) = paras.get(p_pos) {
                        chapter_titles[page_i] = pv.text.trim().to_string();
                    }
                }
            }
        }
    }

    let doc_title = chapter_titles
        .iter()
        .find(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "Pages Layout Document".to_string());

    let master_infos = finalize_page_masters_on_pages(
        &mut pages,
        &page_sec_indices,
        &blank_flags,
        &chapter_titles,
        sections,
        &meta.section_masters,
        &meta.setup,
        &meta.facing_pages,
        &doc_title,
        cfg,
    );
    apply_header_footer_right_tab_stops(&mut pages, meta);

    for (idx, &suppress) in page_suppress_masters.iter().enumerate() {
        if suppress {
            if let Some(p) = pages.get_mut(idx) {
                p.master_info = None;
                p.header_resolved.clear();
                p.footer_resolved.clear();
            }
        }
    }

    let mut toc_entries = Vec::new();
    let mut toc_report = TocConvergenceReport::default();

    if !meta.toc_definitions.is_empty() {
        let style_vec: Vec<ParagraphStyleSummary> = meta.style_map.values().cloned().collect();
        let sec_starts: Vec<u32> = sections.iter().map(|s| s.utf16_start).collect();
        let candidates = harvest_toc_candidates(
            snap,
            &style_vec,
            &sec_starts,
            Some(&meta.linked_threads),
            true,
        );
        toc_entries = TocFixedPointSolver::resolve_entries_for_all_tocs(
            &meta.toc_definitions,
            &candidates,
            &[],
            Some(&thread_layout),
            &master_infos,
            0,
        );
        let digest = TocPageDigest64::compute(&toc_entries);
        let mut pages_spanned = 0usize;
        for toc in &meta.toc_definitions {
            let p_idx = toc.canvas_page_index.unwrap_or(0) as usize;
            let clamped_p = p_idx.min(pages.len() - 1);
            let (bx, by, bw, by_lim) = match toc.canvas_rect_pt {
                Some((x, y, w, h)) => (
                    FpPt::from_f32(x),
                    FpPt::from_f32(y),
                    FpPt::from_f32(w),
                    FpPt::from_f32(y + h),
                ),
                None => {
                    let p = &pages[clamped_p];
                    let top = FpPt::from_f32(meta.setup.top_margin_pt);
                    let bot = FpPt(p.height.0 - FpPt::from_f32(meta.setup.bottom_margin_pt).0);
                    let w = FpPt(
                        (p.width.0 - p.left_margin.0 - p.right_margin.0).max(FpPt::SCALE * 80),
                    );
                    (p.left_margin, top, w, bot)
                }
            };
            let slices = TocFixedPointSolver::layout_toc_into_page_slices(
                toc,
                &toc_entries,
                clamped_p,
                bx,
                by,
                bw,
                by_lim,
                by,
                by_lim,
                false,
                cfg,
            );
            pages_spanned += slices.len();
            for sl in slices {
                if let Some(target_p) = pages.get_mut(sl.page_index) {
                    target_p.primitives.push(PagePrimitive::TocBlockSlice(sl));
                }
            }
        }
        toc_report = TocConvergenceReport {
            toc_count: meta.toc_definitions.len(),
            total_entries: toc_entries.len(),
            passes_executed: 1,
            max_passes_allowed: budget.max_toc_fixedpoint_passes(),
            converged: true,
            early_exit_on_pass_one: true,
            page_shifts_corrected: 0,
            toc_pages_spanned: pages_spanned,
            digest_fnv64: digest.0,
        };
    }

    let page_digests_fnv64 = compute_page_digests_fnv64(&pages);

    Ok(SceneGraph {
        pages,
        block_metrics: Vec::new(),
        floating_metrics,
        document_mode: DocumentMode::PageLayout,
        facing_pages: meta.facing_pages.clone(),
        thread_layout,
        toc_entries,
        toc_report,
        page_digests_fnv64,
    })
}

fn strip_legacy_footnotes_from_pages(pages: &mut [PageScene]) {
    for p in pages.iter_mut() {
        let sep_y = p.primitives.iter().find_map(|pr| match pr {
            PagePrimitive::FootnoteSeparator { y, .. } => Some(y.0),
            _ => None,
        });
        p.primitives
            .retain(|pr| !matches!(pr, PagePrimitive::FootnoteSeparator { .. }));
        p.lines.retain(|ln| {
            let is_old_gray = ln.color_hex == "#4b5563" && ln.segments.is_empty();
            let is_legacy_flushed = sep_y.is_some_and(|sy| {
                ln.y.0 >= sy
                    && ln.shaped.is_none()
                    && ln.utf16_end == ln.utf16_start.saturating_add(1)
            });
            !(is_old_gray || is_legacy_flushed)
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub fn enhance_word_processing_scene(
    mut pages: Vec<PageScene>,
    mut block_metrics: Vec<BlockLayoutMetric>,
    mut floating_metrics: Vec<FloatingLayoutMetric>,
    snap: &BodyStorageSnapshot,
    sections: &[PagesSection],
    meta: &CachedDocMetadata,
    cfg: &LayoutConfig,
    word_cache: &mut ShapingWordCache,
) -> Result<SceneGraph, ModelError> {
    let budget = SecurityBudget::strict_default();
    let style_vec: Vec<ParagraphStyleSummary> = meta.style_map.values().cloned().collect();
    let sec_starts: Vec<u32> = sections.iter().map(|s| s.utf16_start).collect();

    let mut page_sec_map = vec![0usize; pages.len()];
    for p_idx in 0..pages.len() {
        if let Some(bm) = block_metrics.iter().find(|b| b.page_index == p_idx) {
            page_sec_map[p_idx] = bm.section_index;
        } else if p_idx > 0 {
            page_sec_map[p_idx] = page_sec_map[p_idx - 1];
        }
    }

    let mut page_is_blank_parity = vec![false; pages.len()];
    let any_parity_section = sections.iter().skip(1).any(|s| {
        matches!(
            s.start_kind,
            SectionStartKind::OddPage | SectionStartKind::EvenPage
        )
    });

    if any_parity_section {
        let mut new_pages: Vec<PageScene> = Vec::with_capacity(pages.len() + 4);
        let mut new_sec_map: Vec<usize> = Vec::with_capacity(pages.len() + 4);
        let mut new_blank_flags: Vec<bool> = Vec::with_capacity(pages.len() + 4);
        let mut old_to_new_page: Vec<usize> = vec![0; pages.len()];
        let mut prev_sec = page_sec_map.first().copied().unwrap_or(0);

        for (old_idx, page) in pages.into_iter().enumerate() {
            let cur_sec = page_sec_map[old_idx];
            if old_idx > 0 && cur_sec != prev_sec {
                let start_kind = sections
                    .get(cur_sec)
                    .map(|s| s.start_kind)
                    .unwrap_or(SectionStartKind::NextPage);
                if section_requires_blank_parity_page(
                    new_pages.len(),
                    start_kind,
                    &meta.facing_pages,
                ) {
                    let blank =
                        make_blank_page_scene(new_pages.len() + 1, meta, cfg, None, None, None);
                    new_pages.push(blank);
                    new_sec_map.push(prev_sec);
                    new_blank_flags.push(true);
                }
            }
            let mapped_idx = new_pages.len();
            old_to_new_page[old_idx] = mapped_idx;
            let mut p = page;
            p.page_number = mapped_idx + 1;
            new_pages.push(p);
            new_sec_map.push(cur_sec);
            new_blank_flags.push(false);
            prev_sec = cur_sec;
        }

        for bm in &mut block_metrics {
            if let Some(&np) = old_to_new_page.get(bm.page_index) {
                bm.page_index = np;
            }
        }
        for fm in &mut floating_metrics {
            if let Some(&np) = old_to_new_page.get(fm.page_index) {
                fm.page_index = np;
            }
        }

        pages = new_pages;
        page_sec_map = new_sec_map;
        page_is_blank_parity = new_blank_flags;
    }

    let policy = &meta.footnote_policy;
    let needs_advanced_footnotes = !meta.footnotes.is_empty()
        && (policy.placement != FootnotePlacementKind::PageBottomFootnote
            || policy.mark_format != FootnoteMarkFormat::Arabic
            || policy.numbering_restart != FootnoteNumberingRestart::Continuous
            || policy.start_number != 1
            || policy.max_page_height_ratio < 0.44
            || meta.footnotes.iter().any(|f| f.text.chars().count() > 600));

    if needs_advanced_footnotes {
        strip_legacy_footnotes_from_pages(&mut pages);

        let mut located_entries: Vec<(FootnoteEntry, usize, usize)> =
            Vec::with_capacity(meta.footnotes.len());
        for fn_ent in &meta.footnotes {
            let bm_opt = block_metrics
                .iter()
                .find(|bm| {
                    fn_ent.anchor_utf16 >= bm.utf16_min && fn_ent.anchor_utf16 <= bm.utf16_max
                })
                .or_else(|| {
                    block_metrics
                        .iter()
                        .rev()
                        .find(|bm| bm.utf16_min <= fn_ent.anchor_utf16)
                });
            let (sec_i, page_i) = bm_opt
                .map(|b| (b.section_index, b.page_index))
                .unwrap_or((0, 0));
            located_entries.push((fn_ent.clone(), sec_i, page_i));
        }

        let marks = FootnoteEndnotePaginator::assign_formatted_marks(&located_entries, policy);
        let top_m = FpPt::from_f32(meta.setup.top_margin_pt).0;
        let bot_lim = FpPt::from_f32(meta.setup.page_height_pt - meta.setup.bottom_margin_pt).0;
        let left_m = FpPt::from_f32(meta.setup.left_margin_pt).0;
        let right_m = FpPt::from_f32(meta.setup.right_margin_pt).0;
        let avail_w =
            (FpPt::from_f32(meta.setup.page_width_pt).0 - left_m - right_m).max(FpPt::SCALE * 60);

        match policy.placement {
            FootnotePlacementKind::PageBottomFootnote => {
                let fn_style = ParagraphStyleSummary {
                    font_size_pt: policy.font_size_pt.max(7.5),
                    space_after_pt: policy.line_gap_pt,
                    ..fallback_para_style()
                };
                let mut inputs = Vec::with_capacity(located_entries.len());
                for ((entry, sec_i, page_i), mark) in located_entries.into_iter().zip(marks) {
                    let label = format!("[{}] {}", mark, entry.text);
                    let shaped = shape_paragraph_unmemoized(
                        &label,
                        entry.anchor_utf16,
                        avail_w,
                        &fn_style,
                        cfg,
                        word_cache,
                    );
                    let wrapped: Vec<(String, i32)> = shaped
                        .lines
                        .into_iter()
                        .map(|(txt, _, _, w)| (txt, w))
                        .collect();
                    inputs.push(PreShapedFootnoteInput {
                        entry,
                        section_index: sec_i,
                        anchor_page_index: page_i,
                        formatted_mark: mark,
                        wrapped_lines: wrapped,
                        line_height_q26: shaped.line_h,
                        baseline_offset_q26: shaped.baseline_off,
                    });
                }

                let slices = FootnoteEndnotePaginator::paginate_page_bottom_footnotes(
                    &inputs,
                    policy,
                    pages.len(),
                    left_m,
                    avail_w,
                    top_m,
                    bot_lim,
                );
                for sl in slices {
                    while pages.len() <= sl.page_index {
                        let last_sec = page_sec_map.last().copied().unwrap_or(0);
                        pages.push(make_blank_page_scene(
                            pages.len() + 1,
                            meta,
                            cfg,
                            None,
                            None,
                            None,
                        ));
                        page_sec_map.push(last_sec);
                        page_is_blank_parity.push(false);
                    }
                    let target = &mut pages[sl.page_index];
                    target.primitives.push(PagePrimitive::FootnoteSeparator {
                        x: FpPt(left_m),
                        y: FpPt(sl.separator_y_q26),
                        width: FpPt(sl.separator_width_q26),
                    });
                    target.lines.extend(sl.lines);
                    target.hit_rects.extend(sl.hit_rects);
                }
            }
            FootnotePlacementKind::SectionEndnote => {
                let bundles = FootnoteEndnotePaginator::collect_endnote_bundles(
                    &located_entries,
                    policy,
                    sections.len(),
                );
                let fn_style = ParagraphStyleSummary {
                    font_size_pt: policy.font_size_pt.max(8.5),
                    space_after_pt: policy.line_gap_pt,
                    ..fallback_para_style()
                };
                for bundle in bundles {
                    let target_page_idx = page_sec_map
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, &s)| s == bundle.section_index)
                        .map(|(i, _)| i)
                        .unwrap_or(pages.len().saturating_sub(1));
                    let max_existing_y = pages[target_page_idx]
                        .lines
                        .iter()
                        .map(|l| l.y.0 + l.height.0)
                        .max()
                        .unwrap_or(top_m);
                    let mut cur_y = max_existing_y + FpPt::from_f32(16.0).0;
                    let mut active_p = target_page_idx;

                    if cur_y + FpPt::from_f32(36.0).0 > bot_lim {
                        let ins_at = active_p + 1;
                        let blank = make_blank_page_scene(ins_at + 1, meta, cfg, None, None, None);
                        pages.insert(ins_at, blank);
                        page_sec_map.insert(ins_at, bundle.section_index);
                        page_is_blank_parity.insert(ins_at, false);
                        for (idx, p) in pages.iter_mut().enumerate() {
                            p.page_number = idx + 1;
                        }
                        for bm in &mut block_metrics {
                            if bm.page_index >= ins_at {
                                bm.page_index += 1;
                            }
                        }
                        for fm in &mut floating_metrics {
                            if fm.page_index >= ins_at {
                                fm.page_index += 1;
                            }
                        }
                        active_p = ins_at;
                        cur_y = top_m;
                    }

                    if !bundle.heading.is_empty() {
                        let h_fp = FpPt::from_f32(11.5);
                        let h_lh = FpPt::from_f32(16.0).0;
                        let h_seg = InlineSegment::plain(
                            bundle.heading.clone(),
                            true,
                            false,
                            false,
                            "#000000".to_string(),
                        );
                        pages[active_p].lines.push(PositionedLine {
                            text: bundle.heading.clone(),
                            utf16_start: 0,
                            utf16_end: 0,
                            x: FpPt(left_m),
                            y: FpPt(cur_y),
                            baseline_y: FpPt(cur_y + FpPt::from_f32(10.0).0),
                            width: FpPt::from_f32(80.0),
                            target_width: FpPt(avail_w),
                            height: FpPt(h_lh),
                            font_size: h_fp,
                            alignment: TextAlignment::Left,
                            bold: true,
                            italic: false,
                            underline: false,
                            color_hex: "#000000".to_string(),
                            font_family: "HelveticaNeue".to_string(),
                            tracked_change_bar_hex: None,
                            list_marker: None,
                            segments: vec![h_seg],
                            shaped: None,
                        });
                        cur_y += h_lh + FpPt::from_f32(4.0).0;
                    }

                    for (anc_u16, line_str, _) in bundle.lines {
                        let sh = shape_paragraph_unmemoized(
                            &line_str, anc_u16, avail_w, &fn_style, cfg, word_cache,
                        );
                        for (lt, _, _, lw) in sh.lines {
                            if cur_y + sh.line_h > bot_lim {
                                let ins_at = active_p + 1;
                                let blank =
                                    make_blank_page_scene(ins_at + 1, meta, cfg, None, None, None);
                                pages.insert(ins_at, blank);
                                page_sec_map.insert(ins_at, bundle.section_index);
                                page_is_blank_parity.insert(ins_at, false);
                                for (idx, p) in pages.iter_mut().enumerate() {
                                    p.page_number = idx + 1;
                                }
                                for bm in &mut block_metrics {
                                    if bm.page_index >= ins_at {
                                        bm.page_index += 1;
                                    }
                                }
                                for fm in &mut floating_metrics {
                                    if fm.page_index >= ins_at {
                                        fm.page_index += 1;
                                    }
                                }
                                active_p = ins_at;
                                cur_y = top_m;
                            }
                            let seg = InlineSegment::plain(
                                lt.clone(),
                                false,
                                false,
                                false,
                                "#334155".to_string(),
                            );
                            pages[active_p].lines.push(PositionedLine {
                                text: lt,
                                utf16_start: anc_u16,
                                utf16_end: anc_u16 + 1,
                                x: FpPt(left_m),
                                y: FpPt(cur_y),
                                baseline_y: FpPt(cur_y + sh.baseline_off),
                                width: FpPt(lw),
                                target_width: FpPt(avail_w),
                                height: FpPt(sh.line_h),
                                font_size: FpPt::from_f32(fn_style.font_size_pt),
                                alignment: TextAlignment::Left,
                                bold: false,
                                italic: false,
                                underline: false,
                                color_hex: "#334155".to_string(),
                                font_family: "HelveticaNeue".to_string(),
                                tracked_change_bar_hex: None,
                                list_marker: None,
                                segments: vec![seg],
                                shaped: None,
                            });
                            cur_y += sh.line_h + FpPt::from_f32(policy.line_gap_pt).0;
                        }
                    }
                }
            }
            FootnotePlacementKind::DocumentEndnote => {
                let bundles = FootnoteEndnotePaginator::collect_endnote_bundles(
                    &located_entries,
                    policy,
                    sections.len(),
                );
                let fn_style = ParagraphStyleSummary {
                    font_size_pt: policy.font_size_pt.max(9.0),
                    space_after_pt: policy.line_gap_pt,
                    ..fallback_para_style()
                };
                for bundle in bundles {
                    let last_sec = sections.len().saturating_sub(1);
                    let mut active_p = pages.len();
                    pages.push(make_blank_page_scene(
                        active_p + 1,
                        meta,
                        cfg,
                        None,
                        None,
                        None,
                    ));
                    page_sec_map.push(last_sec);
                    page_is_blank_parity.push(false);
                    let mut cur_y = top_m;

                    if !bundle.heading.is_empty() {
                        let h_fp = FpPt::from_f32(14.0);
                        let h_lh = FpPt::from_f32(20.0).0;
                        let h_seg = InlineSegment::plain(
                            bundle.heading.clone(),
                            true,
                            false,
                            false,
                            "#000000".to_string(),
                        );
                        pages[active_p].lines.push(PositionedLine {
                            text: bundle.heading.clone(),
                            utf16_start: 0,
                            utf16_end: 0,
                            x: FpPt(left_m),
                            y: FpPt(cur_y),
                            baseline_y: FpPt(cur_y + FpPt::from_f32(12.0).0),
                            width: FpPt::from_f32(100.0),
                            target_width: FpPt(avail_w),
                            height: FpPt(h_lh),
                            font_size: h_fp,
                            alignment: TextAlignment::Left,
                            bold: true,
                            italic: false,
                            underline: false,
                            color_hex: "#000000".to_string(),
                            font_family: "HelveticaNeue".to_string(),
                            tracked_change_bar_hex: None,
                            list_marker: None,
                            segments: vec![h_seg],
                            shaped: None,
                        });
                        cur_y += h_lh + FpPt::from_f32(6.0).0;
                    }

                    for (anc_u16, line_str, _) in bundle.lines {
                        let sh = shape_paragraph_unmemoized(
                            &line_str, anc_u16, avail_w, &fn_style, cfg, word_cache,
                        );
                        for (lt, _, _, lw) in sh.lines {
                            if cur_y + sh.line_h > bot_lim {
                                active_p = pages.len();
                                pages.push(make_blank_page_scene(
                                    active_p + 1,
                                    meta,
                                    cfg,
                                    None,
                                    None,
                                    None,
                                ));
                                page_sec_map.push(last_sec);
                                page_is_blank_parity.push(false);
                                cur_y = top_m;
                            }
                            let seg = InlineSegment::plain(
                                lt.clone(),
                                false,
                                false,
                                false,
                                "#334155".to_string(),
                            );
                            pages[active_p].lines.push(PositionedLine {
                                text: lt,
                                utf16_start: anc_u16,
                                utf16_end: anc_u16 + 1,
                                x: FpPt(left_m),
                                y: FpPt(cur_y),
                                baseline_y: FpPt(cur_y + sh.baseline_off),
                                width: FpPt(lw),
                                target_width: FpPt(avail_w),
                                height: FpPt(sh.line_h),
                                font_size: FpPt::from_f32(fn_style.font_size_pt),
                                alignment: TextAlignment::Left,
                                bold: false,
                                italic: false,
                                underline: false,
                                color_hex: "#334155".to_string(),
                                font_family: "HelveticaNeue".to_string(),
                                tracked_change_bar_hex: None,
                                list_marker: None,
                                segments: vec![seg],
                                shaped: None,
                            });
                            cur_y += sh.line_h + FpPt::from_f32(policy.line_gap_pt).0;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut thread_layout =
        if !meta.linked_threads.stories.is_empty() && !meta.linked_threads.frames.is_empty() {
            let max_t_page = meta.linked_threads.max_referenced_page_index().unwrap_or(0) as usize;
            while pages.len() <= max_t_page {
                let last_sec = page_sec_map.last().copied().unwrap_or(0);
                pages.push(make_blank_page_scene(
                    pages.len() + 1,
                    meta,
                    cfg,
                    None,
                    None,
                    None,
                ));
                page_sec_map.push(last_sec);
                page_is_blank_parity.push(false);
            }
            let mut wrap_grids = BTreeMap::new();
            let wrap_dirs =
                crate::paginator_objects::wrap_directions_from_hints(&meta.shape_extended_hints);
            for p_idx in 0..pages.len() {
                let wg = FloatingWrapBitGrid::from_page_shapes_and_drawables_with_policies(
                    p_idx,
                    &meta.floating_shapes,
                    &wrap_dirs,
                    &meta.drawable_scene,
                    &meta.alpha_images,
                    FpPt::SCALE,
                );
                if !wg.is_empty() {
                    wrap_grids.insert(p_idx, wg);
                }
            }
            let tl = LinkedThreadFlowEngine::flow_all_threads(
                &meta.linked_threads,
                &wrap_grids,
                cfg,
                word_cache,
                &budget,
            )?;
            for lf in &tl.frames {
                if let Some(p) = pages.get_mut(lf.page_index) {
                    p.primitives
                        .push(PagePrimitive::LinkedTextFrameBox(lf.clone()));
                }
            }
            tl
        } else {
            LinkedThreadLayoutResult::default()
        };

    let candidates = harvest_toc_candidates(
        snap,
        &style_vec,
        &sec_starts,
        if meta.linked_threads.is_empty() {
            None
        } else {
            Some(&meta.linked_threads)
        },
        true,
    );

    let mut chapter_by_body_page = vec![String::new(); pages.len()];
    let mut running_chap = String::new();
    for (p_idx, chap_slot) in chapter_by_body_page
        .iter_mut()
        .enumerate()
        .take(pages.len())
    {
        for cand in &candidates {
            if let pgx2_model::HeadingSourceOrigin::BodyParagraph {
                paragraph_index, ..
            } = cand.origin
            {
                if cand.heading_level == 1 {
                    if let Some(bm) = block_metrics.get(paragraph_index) {
                        if bm.page_index == p_idx {
                            running_chap = cand.raw_title.clone();
                        }
                    }
                }
            }
        }
        *chap_slot = running_chap.clone();
    }

    let doc_title = candidates
        .first()
        .map(|c| c.raw_title.clone())
        .unwrap_or_else(|| "Pages Document".to_string());

    if meta.toc_definitions.is_empty() {
        budget.check_paginated_pages(pages.len())?;
        let _ = finalize_page_masters_on_pages(
            &mut pages,
            &page_sec_map,
            &page_is_blank_parity,
            &chapter_by_body_page,
            sections,
            &meta.section_masters,
            &meta.setup,
            &meta.facing_pages,
            &doc_title,
            cfg,
        );
        apply_header_footer_right_tab_stops(&mut pages, meta);
        let page_digests_fnv64 = compute_page_digests_fnv64(&pages);
        return Ok(SceneGraph {
            pages,
            block_metrics,
            floating_metrics,
            document_mode: DocumentMode::WordProcessing,
            facing_pages: meta.facing_pages.clone(),
            thread_layout,
            toc_entries: Vec::new(),
            toc_report: TocConvergenceReport::default(),
            page_digests_fnv64,
        });
    }

    let top_m = FpPt::from_f32(meta.setup.top_margin_pt);
    let bot_lim = FpPt::from_f32(meta.setup.page_height_pt - meta.setup.bottom_margin_pt);
    let usable_page_h = (bot_lim.0 - top_m.0).max(FpPt::SCALE * 80);

    let flow_tocs: Vec<_> = meta
        .toc_definitions
        .iter()
        .filter(|t| t.canvas_page_index.is_none() && t.anchor_utf16 == 0)
        .collect();
    let inline_tocs: Vec<_> = meta
        .toc_definitions
        .iter()
        .filter(|t| t.canvas_page_index.is_none() && t.anchor_utf16 > 0)
        .collect();
    let canvas_tocs: Vec<_> = meta
        .toc_definitions
        .iter()
        .filter(|t| t.canvas_page_index.is_some())
        .collect();

    let initial_est_toc_pages: usize = flow_tocs
        .iter()
        .map(|t| {
            TocFixedPointSolver::estimate_toc_page_count(
                t,
                &meta.toc_definitions,
                &candidates,
                usable_page_h,
            )
        })
        .sum();

    let mut cur_toc_pages = initial_est_toc_pages;
    let max_passes = budget.max_toc_fixedpoint_passes().max(1);
    let mut pass = 0usize;
    let mut prev_entries: Option<Vec<TocResolvedEntry>> = None;
    let mut prev_digest: Option<TocPageDigest64> = None;
    let mut page_shifts_corrected = 0usize;
    let mut converged = false;

    let mut final_pages = Vec::new();
    let mut final_entries = Vec::new();
    let mut final_digest = TocPageDigest64(0);
    let mut final_toc_pages_spanned = 0usize;

    while pass < max_passes {
        pass += 1;
        budget.check_toc_fixedpoint_passes(pass)?;

        let total_trial_pages = cur_toc_pages + pages.len();
        budget.check_paginated_pages(total_trial_pages)?;

        let mut trial_pages: Vec<PageScene> = Vec::with_capacity(total_trial_pages);
        let mut trial_sec_map: Vec<usize> = Vec::with_capacity(total_trial_pages);
        let mut trial_blank_flags: Vec<bool> = Vec::with_capacity(total_trial_pages);
        let mut trial_chapters: Vec<String> = Vec::with_capacity(total_trial_pages);

        for i in 0..cur_toc_pages {
            trial_pages.push(make_blank_page_scene(i + 1, meta, cfg, None, None, None));
            trial_sec_map.push(0);
            trial_blank_flags.push(false);
            trial_chapters.push(String::new());
        }
        for (b_i, bp) in pages.iter().enumerate() {
            let mut cloned = bp.clone();
            cloned.page_number = cur_toc_pages + b_i + 1;
            trial_pages.push(cloned);
            trial_sec_map.push(page_sec_map[b_i]);
            trial_blank_flags.push(page_is_blank_parity[b_i]);
            trial_chapters.push(chapter_by_body_page[b_i].clone());
        }

        let trial_masters = finalize_page_masters_on_pages(
            &mut trial_pages,
            &trial_sec_map,
            &trial_blank_flags,
            &trial_chapters,
            sections,
            &meta.section_masters,
            &meta.setup,
            &meta.facing_pages,
            &doc_title,
            cfg,
        );
        apply_header_footer_right_tab_stops(&mut trial_pages, meta);

        let resolved = TocFixedPointSolver::resolve_entries_for_all_tocs(
            &meta.toc_definitions,
            &candidates,
            &block_metrics,
            Some(&thread_layout),
            &trial_masters,
            cur_toc_pages,
        );

        if let Some(prev) = &prev_entries {
            page_shifts_corrected += TocFixedPointSolver::count_page_number_diffs(prev, &resolved);
        }

        let mut all_flow_slices: Vec<LaidOutTocPageSlice> = Vec::new();
        let mut next_toc_page_cursor = 0usize;
        for toc in &flow_tocs {
            let ref_p = trial_pages
                .get(next_toc_page_cursor)
                .unwrap_or(&trial_pages[0]);
            let box_x = ref_p.left_margin;
            let box_w = FpPt(
                (ref_p.width.0 - ref_p.left_margin.0 - ref_p.right_margin.0).max(FpPt::SCALE * 80),
            );
            let slices = TocFixedPointSolver::layout_toc_into_page_slices_with_overrides(
                toc,
                &resolved,
                next_toc_page_cursor,
                box_x,
                top_m,
                box_w,
                bot_lim,
                top_m,
                bot_lim,
                true,
                &meta.toc_level_overrides,
                &meta.toc_page_num_styles,
                cfg,
            );
            next_toc_page_cursor += slices.len();
            all_flow_slices.extend(slices);
        }

        let actual_toc_pages = next_toc_page_cursor;
        let curr_digest = TocPageDigest64::compute(&resolved);

        let digest_matched = if pass == 1 {
            actual_toc_pages == cur_toc_pages
        } else {
            actual_toc_pages == cur_toc_pages && prev_digest == Some(curr_digest)
        };

        if digest_matched {
            for sl in all_flow_slices {
                if let Some(tp) = trial_pages.get_mut(sl.page_index) {
                    tp.primitives.push(PagePrimitive::TocBlockSlice(sl));
                }
            }
            let mut canvas_spanned = 0usize;
            for itoc in &inline_tocs {
                let target_fp = 0x70C0_0000_0000_0000 ^ itoc.toc_id.0;
                let anchor_bm = block_metrics.iter().find(|bm| bm.fingerprint == target_fp);
                let (p_idx, bx, by, bw, blim) = if let Some(bm) = anchor_bm {
                    let pi =
                        (bm.page_index + cur_toc_pages).min(trial_pages.len().saturating_sub(1));
                    (
                        pi,
                        bm.x_left,
                        bm.y_top,
                        FpPt((bm.x_right.0 - bm.x_left.0).max(FpPt::SCALE * 80)),
                        bot_lim,
                    )
                } else {
                    let pi = cur_toc_pages.min(trial_pages.len().saturating_sub(1));
                    let p = &trial_pages[pi];
                    (
                        pi,
                        p.left_margin,
                        top_m,
                        FpPt(
                            (p.width.0 - p.left_margin.0 - p.right_margin.0).max(FpPt::SCALE * 80),
                        ),
                        bot_lim,
                    )
                };
                let islices = TocFixedPointSolver::layout_toc_into_page_slices_with_overrides(
                    itoc,
                    &resolved,
                    p_idx,
                    bx,
                    by,
                    bw,
                    blim,
                    top_m,
                    bot_lim,
                    false,
                    &meta.toc_level_overrides,
                    &meta.toc_page_num_styles,
                    cfg,
                );
                canvas_spanned += islices.len();
                for sl in islices {
                    if let Some(tp) = trial_pages.get_mut(sl.page_index) {
                        tp.primitives.push(PagePrimitive::TocBlockSlice(sl));
                    }
                }
            }
            for ctoc in &canvas_tocs {
                let p_idx = (ctoc.canvas_page_index.unwrap_or(0) as usize + cur_toc_pages)
                    .min(trial_pages.len() - 1);
                let (bx, by, bw, blim) = match ctoc.canvas_rect_pt {
                    Some((x, y, w, h)) => (
                        FpPt::from_f32(x),
                        FpPt::from_f32(y),
                        FpPt::from_f32(w),
                        FpPt::from_f32(y + h),
                    ),
                    None => {
                        let p = &trial_pages[p_idx];
                        (
                            p.left_margin,
                            top_m,
                            FpPt(
                                (p.width.0 - p.left_margin.0 - p.right_margin.0)
                                    .max(FpPt::SCALE * 80),
                            ),
                            bot_lim,
                        )
                    }
                };
                let cslices = TocFixedPointSolver::layout_toc_into_page_slices_with_overrides(
                    ctoc,
                    &resolved,
                    p_idx,
                    bx,
                    by,
                    bw,
                    blim,
                    by,
                    blim,
                    false,
                    &meta.toc_level_overrides,
                    &meta.toc_page_num_styles,
                    cfg,
                );
                canvas_spanned += cslices.len();
                for sl in cslices {
                    if let Some(tp) = trial_pages.get_mut(sl.page_index) {
                        tp.primitives.push(PagePrimitive::TocBlockSlice(sl));
                    }
                }
            }

            converged = true;
            final_pages = trial_pages;
            final_entries = resolved;
            final_digest = curr_digest;
            final_toc_pages_spanned = actual_toc_pages + canvas_spanned;
            break;
        }

        cur_toc_pages = actual_toc_pages;
        prev_entries = Some(resolved.clone());
        prev_digest = Some(curr_digest);

        if pass == max_passes {
            for sl in all_flow_slices {
                if let Some(tp) = trial_pages.get_mut(sl.page_index) {
                    tp.primitives.push(PagePrimitive::TocBlockSlice(sl));
                }
            }
            final_pages = trial_pages;
            final_entries = resolved;
            final_digest = curr_digest;
            final_toc_pages_spanned = actual_toc_pages;
        }
    }

    if cur_toc_pages > 0 {
        for bm in &mut block_metrics {
            bm.page_index += cur_toc_pages;
        }
        for fm in &mut floating_metrics {
            fm.page_index += cur_toc_pages;
        }
        for lf in &mut thread_layout.frames {
            lf.page_index += cur_toc_pages;
        }
        for sum in thread_layout.summaries.values_mut() {
            for loc in &mut sum.heading_page_locations {
                loc.2 += cur_toc_pages;
            }
        }
    }

    let toc_report = TocConvergenceReport {
        toc_count: meta.toc_definitions.len(),
        total_entries: final_entries.len(),
        passes_executed: pass,
        max_passes_allowed: max_passes,
        converged,
        early_exit_on_pass_one: converged && pass == 1,
        page_shifts_corrected,
        toc_pages_spanned: final_toc_pages_spanned,
        digest_fnv64: final_digest.0,
    };

    let page_digests_fnv64 = compute_page_digests_fnv64(&final_pages);

    Ok(SceneGraph {
        pages: final_pages,
        block_metrics,
        floating_metrics,
        document_mode: DocumentMode::WordProcessing,
        facing_pages: meta.facing_pages.clone(),
        thread_layout,
        toc_entries: final_entries,
        toc_report,
        page_digests_fnv64,
    })
}

/// Aligns right-hand header/footer tab slots to the document's `Header & Footer` right tab stop
/// (`TSWP.TabsArchive` / legacy `'09` `<sf:tabs>`) when narrower than the full content width.
fn apply_header_footer_right_tab_stops(pages: &mut [PageScene], meta: &CachedDocMetadata) {
    let right_tab_pt = meta
        .style_map
        .values()
        .filter(|st| {
            st.identifier == "paragraph-style-37" || st.name.eq_ignore_ascii_case("Header & Footer")
        })
        .find_map(|st| {
            meta.extended_para_styles
                .get(&st.id)
                .and_then(|ext| {
                    ext.tabs
                        .iter()
                        .find(|t| t.alignment == pgx2_model::TabStopAlignment::Right)
                })
                .map(|t| t.position_pt)
        });
    let Some(rtab_pt) = right_tab_pt else {
        return;
    };
    if !(rtab_pt.is_finite() && rtab_pt > 36.0) {
        return;
    }
    let tab_q26 = FpPt::from_f32(rtab_pt).0;
    for page in pages.iter_mut() {
        let Some(mi) = page.master_info.as_mut() else {
            continue;
        };
        let target_right_q26 = page.left_margin.0 + tab_q26;
        for band_opt in [&mut mi.header_band, &mut mi.footer_band] {
            if let Some(band) = band_opt.as_mut() {
                for line in &mut band.lines {
                    if line.alignment == pgx2_model::TextAlignment::Right {
                        let tab_x = (target_right_q26 - line.width.0).max(page.left_margin.0);
                        if tab_x < line.x.0 {
                            line.x = FpPt(tab_x);
                        }
                    }
                }
            }
        }
    }
}
