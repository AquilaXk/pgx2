#![forbid(unsafe_code)]

//! Single-block incremental fast relayout and top-level `paginate_document` entrypoints.

use crate::paginator::paginate_snapshot_cached;
use crate::shaping_wrap::{
    build_inline_segments_from_runs, ensure_doc_metadata, fallback_para_style,
    shape_paragraph_memoized,
};
use crate::*;
use pgx2_model::{
    BodyStorageSnapshot, DocumentMode, ListKind, ModelError, PagesDocument, TextAlignment,
    OBJECT_REPLACEMENT_CHAR, SECTION_BREAK_CHAR,
};
use pgx2_wire::DirtyBitSet;

/// Computes or performs `try_fast_single_block_relayout_in_place` in `fast_relayout`.
pub fn try_fast_single_block_relayout_in_place(
    doc: &mut PagesDocument,
    snap: &BodyStorageSnapshot,
    dirty_bits: &DirtyBitSet,
    scene: &mut SceneGraph,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> Result<bool, ModelError> {
    if cfg.writing_mode.is_vertical() || dirty_bits.count_ones() != 1 {
        return Ok(false);
    }
    let dirty_idx = dirty_bits.iter_ones().next().unwrap_or(0) as usize;
    let _ = ensure_doc_metadata(doc, cache)?;
    {
        let meta = cache
            .doc_meta
            .as_ref()
            .ok_or(ModelError::NotPagesDocument)?;
        if meta.document_mode != DocumentMode::WordProcessing
            || meta.facing_pages.enabled
            || !meta.linked_threads.is_empty()
            || !meta.toc_definitions.is_empty()
            || !meta.floating_shapes.is_empty()
        {
            return Ok(false);
        }
        if snap.column_runs.len() > 1 || snap.section_runs.len() > 1 {
            return Ok(false);
        }
        if let Some(cid) = snap.column_runs.first().and_then(|r| r.style_id) {
            if let Some(cs) = meta.column_styles.get(&cid) {
                if cs.columns.column_count() > 1 {
                    return Ok(false);
                }
            }
        }
    }

    let mut cur_u16 = 0u32;
    let mut target_para: Option<&str> = None;
    let mut total_paras = 0usize;
    let mut dirty_u16_base = 0u32;
    let mut dirty_u16_end = 0u32;

    for (idx, raw_p) in snap.text.split(['\n', '\r']).enumerate() {
        let len_u16 = raw_p.encode_utf16().count() as u32;
        if idx == dirty_idx {
            target_para = Some(raw_p);
            dirty_u16_base = cur_u16;
            dirty_u16_end = cur_u16 + len_u16;
        }
        cur_u16 += len_u16 + 1;
        total_paras = idx + 1;
    }
    if total_paras != scene.block_metrics.len() {
        return Ok(false);
    }
    let raw_para = match target_para {
        Some(p) => p,
        None => return Ok(false),
    };
    if raw_para.contains(OBJECT_REPLACEMENT_CHAR) || raw_para.contains(SECTION_BREAK_CHAR) {
        return Ok(false);
    }

    let (old_page_idx, old_line_start, old_line_cnt, old_u16_max) = match scene
        .block_metrics
        .get(dirty_idx)
    {
        Some(m) if m.line_count > 0 => (m.page_index, m.line_start_idx, m.line_count, m.utf16_max),
        _ => return Ok(false),
    };
    let page_lines_len = match scene.pages.get(old_page_idx) {
        Some(p) => p.lines.len(),
        None => return Ok(false),
    };
    if old_line_start + old_line_cnt > page_lines_len {
        return Ok(false);
    }

    let (active_style, left_m, left_indent, avail_w) = {
        let meta = cache
            .doc_meta
            .as_ref()
            .ok_or(ModelError::NotPagesDocument)?;
        let active_style = snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= dirty_u16_base && r.style_id.is_some())
            .and_then(|r| r.style_id)
            .and_then(|id| meta.style_map.get(&id))
            .cloned()
            .unwrap_or_else(fallback_para_style);
        if active_style.is_callout || active_style.page_break_before {
            return Ok(false);
        }
        let active_list_kind = snap
            .list_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= dirty_u16_base)
            .and_then(|r| r.style_id)
            .and_then(|id| meta.list_styles.get(&id).copied())
            .unwrap_or(ListKind::None);
        if active_list_kind != ListKind::None {
            return Ok(false);
        }
        let page_w = FpPt::from_f32(meta.setup.page_width_pt);
        let left_m = FpPt::from_f32(meta.setup.left_margin_pt);
        let right_m = FpPt::from_f32(meta.setup.right_margin_pt);
        let base_avail_w = (page_w.0 - left_m.0 - right_m.0).max(FpPt::SCALE * 40);
        let left_indent = FpPt::from_f32(active_style.left_indent_pt).0;
        let avail_w = (base_avail_w - left_indent).max(FpPt::SCALE * 40);
        (active_style, left_m, left_indent, avail_w)
    };

    let clean_para: String = raw_para
        .chars()
        .filter(|&c| c != '\u{0005}' && c != SECTION_BREAK_CHAR)
        .map(|c| if c == '\u{00A0}' { ' ' } else { c })
        .collect();
    let (shaped, fp) = shape_paragraph_memoized(
        &clean_para,
        dirty_u16_base,
        avail_w,
        &active_style,
        cfg,
        cache,
    );

    if shaped.lines.len() != old_line_cnt {
        return Ok(false);
    }

    let u16_delta = (dirty_u16_end as i64) - (old_u16_max as i64);
    let page_mut = &mut scene.pages[old_page_idx];
    let font_fp = FpPt::from_f32(active_style.font_size_pt);
    let color_hex = active_style
        .text_color
        .map(|c| c.to_css_hex())
        .unwrap_or_else(|| "#000000".to_string());
    let meta = cache
        .doc_meta
        .as_ref()
        .ok_or(ModelError::NotPagesDocument)?;

    for (l_idx, (l_text, u_start, u_end, l_w)) in shaped.lines.iter().enumerate() {
        let slot_idx = old_line_start + l_idx;
        let old_y = page_mut.lines[slot_idx].y;
        let is_last_line = l_idx + 1 == shaped.lines.len();
        let line_align = if active_style.alignment == TextAlignment::Justified && is_last_line {
            TextAlignment::Left
        } else {
            active_style.alignment
        };
        let x = match line_align {
            TextAlignment::Right => FpPt(left_m.0 + left_indent + (avail_w - *l_w).max(0)),
            TextAlignment::Center => FpPt(left_m.0 + left_indent + ((avail_w - *l_w).max(0) / 2)),
            _ => FpPt(left_m.0 + left_indent),
        };
        let segments = build_inline_segments_from_runs(
            l_text,
            *u_start,
            &active_style,
            &snap.char_runs,
            &meta.char_styles,
            &meta.hyperlinks,
            &meta.tracked_changes,
            &meta.tracked_change_color_hex,
            &[],
        );
        let has_tc = meta
            .tracked_changes
            .iter()
            .any(|t| *u_end > t.utf16_start && *u_start < t.utf16_end);
        page_mut.lines[slot_idx] = PositionedLine {
            text: l_text.clone(),
            utf16_start: *u_start,
            utf16_end: *u_end,
            x,
            y: old_y,
            baseline_y: FpPt(old_y.0 + shaped.baseline_off),
            width: FpPt(*l_w),
            target_width: FpPt(avail_w),
            height: FpPt(shaped.line_h),
            font_size: font_fp,
            alignment: line_align,
            bold: active_style.bold_heading,
            italic: active_style.italic,
            underline: false,
            color_hex: color_hex.clone(),
            font_family: active_style.font_family.clone(),
            tracked_change_bar_hex: if has_tc {
                Some(meta.tracked_change_color_hex.clone())
            } else {
                None
            },
            list_marker: None,
            segments,
            shaped: shaped.shaped_lines.get(l_idx).cloned().flatten(),
        };
        if slot_idx < page_mut.hit_rects.len() {
            page_mut.hit_rects[slot_idx] = HitRect {
                utf16_start: *u_start,
                utf16_end: *u_end,
                x,
                y: old_y,
                width: FpPt((*l_w).max(FpPt::SCALE * 8)),
                height: FpPt(shaped.line_h),
            };
        }
    }

    scene.block_metrics[dirty_idx].utf16_max = dirty_u16_end;
    scene.block_metrics[dirty_idx].fingerprint = fp;

    if u16_delta != 0 {
        for bm in scene.block_metrics.iter_mut().skip(dirty_idx + 1) {
            bm.utf16_min = ((bm.utf16_min as i64) + u16_delta) as u32;
            bm.utf16_max = ((bm.utf16_max as i64) + u16_delta) as u32;
        }
    }

    if let Some(slot) = scene.page_digests_fnv64.get_mut(old_page_idx) {
        *slot = compute_single_page_digest_fnv64(&scene.pages[old_page_idx]);
    }

    cache.hits += total_paras.saturating_sub(1);
    cache.fast_patch_hits += 1;
    Ok(true)
}

/// Computes or performs `paginate_document` in `fast_relayout`.
pub fn paginate_document(
    doc: &mut PagesDocument,
    cfg: &LayoutConfig,
) -> Result<SceneGraph, ModelError> {
    let mut cache = LayoutMemoCache::default();
    paginate_document_cached(doc, cfg, &mut cache)
}

/// Computes or performs `paginate_document_cached` in `fast_relayout`.
pub fn paginate_document_cached(
    doc: &mut PagesDocument,
    cfg: &LayoutConfig,
    cache: &mut LayoutMemoCache,
) -> Result<SceneGraph, ModelError> {
    let snap = doc.read_body_snapshot()?;
    paginate_snapshot_cached(doc, &snap, cfg, cache)
}

pub(crate) fn emit_column_rules_if_needed(
    prims: &mut Vec<PagePrimitive>,
    show_rule: bool,
    left_m: i32,
    cols_geom: &[(i32, i32)],
    y_top: i32,
    y_bottom: i32,
) {
    if !show_rule || cols_geom.len() <= 1 || y_bottom <= y_top {
        return;
    }
    for i in 0..(cols_geom.len() - 1) {
        let c0_right = left_m + cols_geom[i].0 + cols_geom[i].1;
        let c1_left = left_m + cols_geom[i + 1].0;
        let mid_x = (c0_right + c1_left) / 2;
        prims.push(PagePrimitive::ColumnRule {
            x: FpPt(mid_x),
            y_top: FpPt(y_top),
            y_bottom: FpPt(y_bottom),
        });
    }
}
