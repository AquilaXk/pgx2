#![forbid(unsafe_code)]

//! Body text, table, chart, equation, image, and footnote XML parsers for Pages '09.

use crate::xml_arena::{NodeId, XmlArena, XmlNodeKind};
use crate::Legacy09Error;
use pgx2_contracts::SecurityBudget;
use pgx2_model::{CellAlign, CellValue, SectionStartKind};
use std::collections::BTreeMap;

use crate::model09::{
    collect_style_parent_chain, extract_prop_color, extract_prop_number,
    parse_annotations_container, parse_single_drawable_shape, parse_single_line_drawable,
    Pages09Cell, Pages09Chart, Pages09Document, Pages09Equation, Pages09Footnote, Pages09Inline,
    Pages09InlineImage, Pages09LayoutBlock, Pages09Paragraph, Pages09Section, Pages09Table,
};

pub(crate) fn parse_body_text_storage(
    arena: &XmlArena,
    ts_node: NodeId,
    doc: &mut Pages09Document,
    z_counter: &mut u32,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    for c in arena.children(ts_node) {
        let local = match arena.element_names(c) {
            Some((_, l)) => l,
            None => continue,
        };
        match local {
            "attachments" => parse_attachments(arena, c, doc, z_counter, budget)?,
            "footnotes" => parse_footnotes(arena, c, doc),
            "annotations" => parse_annotations_container(arena, c, doc),
            "text-body" => parse_text_body(arena, c, doc),
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn parse_attachments(
    arena: &XmlArena,
    att_container: NodeId,
    doc: &mut Pages09Document,
    z_counter: &mut u32,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    for att in arena.children(att_container) {
        if !arena.is_element(att, "attachment") {
            continue;
        }
        let att_id = arena.attr(att, "ID").unwrap_or("").to_string();
        if att_id.is_empty() {
            continue;
        }
        for child in arena.children(att) {
            let resolved = arena
                .resolve_ref_node(child, budget)
                .map_err(Legacy09Error::Xml)?;
            let clocal = match arena.element_names(resolved) {
                Some((_, l)) => l,
                None => continue,
            };
            match clocal {
                "tabular-info" | "tabular-model" => {
                    if let Some(tbl) = parse_tabular_attachment(arena, resolved, &att_id, budget)? {
                        doc.tables.insert(att_id.clone(), tbl);
                    }
                }
                "image" | "media" => {
                    if let Some(img) = parse_image_attachment(arena, resolved, &att_id, budget)? {
                        doc.inline_images.insert(att_id.clone(), img);
                    }
                }
                "drawable-shape" | "shape" => {
                    if let Some(sh) = parse_single_drawable_shape(
                        arena,
                        resolved,
                        0,
                        Some(att_id.clone()),
                        z_counter,
                        budget,
                    )? {
                        doc.floating_shapes.push(sh);
                    }
                }
                "line" | "connection-line" => {
                    if let Some(sh) = parse_single_line_drawable(
                        arena,
                        resolved,
                        0,
                        Some(att_id.clone()),
                        z_counter,
                        budget,
                    )? {
                        doc.floating_shapes.push(sh);
                    }
                }
                "chart-info" => {
                    if let Some(ch) =
                        parse_chart_info_node(arena, resolved, &att_id, None, z_counter, budget)?
                    {
                        doc.charts.insert(att_id.clone(), ch);
                    }
                }
                "equation" => {
                    if let Some(eq) = parse_equation_node(arena, resolved, &att_id, None) {
                        doc.equations.insert(att_id.clone(), eq);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn parse_csv_f64_list(raw: &str) -> Vec<f64> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    raw.split(',')
        .filter_map(|t| t.trim().parse::<f64>().ok())
        .collect()
}

pub(crate) fn parse_chart_info_node(
    arena: &XmlArena,
    node: NodeId,
    att_id: &str,
    page_index: Option<u32>,
    z_counter: &mut u32,
    budget: &SecurityBudget,
) -> Result<Option<Pages09Chart>, Legacy09Error> {
    let resolved = arena
        .resolve_ref_node(node, budget)
        .map_err(Legacy09Error::Xml)?;
    if !arena.is_element(resolved, "chart-info") {
        return Ok(None);
    }
    let id_str = if att_id.is_empty() {
        arena
            .attr(resolved, "ID")
            .unwrap_or("SLChart-0")
            .to_string()
    } else {
        att_id.to_string()
    };
    let title = arena.attr(resolved, "title").unwrap_or("").to_string();
    let subtitle = arena.attr(resolved, "subtitle").unwrap_or("").to_string();
    let kind_code = arena.attr_u32(resolved, "kind-code").unwrap_or(0);
    let kind = pgx2_chart::ChartKind::from_code(kind_code);
    let mut x_pt = arena.attr_f32(resolved, "x").unwrap_or(0.0);
    let mut y_pt = arena.attr_f32(resolved, "y").unwrap_or(0.0);
    let mut w_pt = arena.attr_f32(resolved, "w").unwrap_or(440.0);
    let mut h_pt = arena.attr_f32(resolved, "h").unwrap_or(270.0);
    if let Some(geom) = arena.first_child_element(resolved, "geometry") {
        if let Some(sz) = arena
            .first_child_element(geom, "size")
            .or_else(|| arena.first_child_element(geom, "naturalSize"))
        {
            w_pt = arena.attr_f32(sz, "w").unwrap_or(w_pt);
            h_pt = arena.attr_f32(sz, "h").unwrap_or(h_pt);
        }
        if let Some(pos) = arena.first_child_element(geom, "position") {
            x_pt = arena.attr_f32(pos, "x").unwrap_or(x_pt);
            y_pt = arena.attr_f32(pos, "y").unwrap_or(y_pt);
        }
    }
    let mut spec = pgx2_chart::ChartSpec::new(&title, kind, w_pt, h_pt);
    spec.subtitle = subtitle;
    spec.palette =
        pgx2_chart::ChartPalette::from_code(arena.attr_u32(resolved, "palette").unwrap_or(0));
    spec.legend =
        pgx2_chart::LegendPlacement::from_code(arena.attr_u32(resolved, "legend").unwrap_or(1));
    spec.category_binding = arena
        .attr(resolved, "category-binding")
        .and_then(pgx2_chart::SheetCellSpan::parse_qualified_a1);
    spec.primary_y_axis.value_prefix = arena.attr(resolved, "y1-prefix").unwrap_or("").to_string();
    spec.primary_y_axis.value_suffix = arena.attr(resolved, "y1-suffix").unwrap_or("").to_string();
    spec.secondary_y_axis.value_prefix =
        arena.attr(resolved, "y2-prefix").unwrap_or("").to_string();
    spec.secondary_y_axis.value_suffix =
        arena.attr(resolved, "y2-suffix").unwrap_or("").to_string();

    for c in arena.children(resolved) {
        if arena.is_element(c, "categories") {
            for cat_el in arena.children(c) {
                if arena.is_element(cat_el, "cat") {
                    if let Some(v) = arena.attr(cat_el, "v") {
                        spec.categories.push(v.to_string());
                    }
                }
            }
        } else if arena.is_element(c, "series") {
            let sname = arena.attr(c, "name").unwrap_or("Series");
            let vals = arena
                .attr(c, "values")
                .map(parse_csv_f64_list)
                .unwrap_or_default();
            let mut ser = pgx2_chart::ChartSeries::new(sname, vals);
            if let Some(xv) = arena.attr(c, "x-values") {
                ser.x_values = parse_csv_f64_list(xv);
            }
            if let Some(sv) = arena.attr(c, "sizes") {
                ser.bubble_sizes = parse_csv_f64_list(sv);
            }
            ser.axis_role =
                pgx2_chart::ChartAxisRole::from_code(arena.attr_u32(c, "axis-role").unwrap_or(0));
            ser.combo_glyph =
                pgx2_chart::ComboSeriesGlyph::from_code(arena.attr_u32(c, "glyph").unwrap_or(0));
            ser.curve =
                pgx2_chart::CurveInterpolation::from_code(arena.attr_u32(c, "curve").unwrap_or(0));
            ser.show_data_labels = arena.attr_bool(c, "labels").unwrap_or(false);
            ser.trendline = pgx2_chart::TrendlineKind::from_wire_pair(
                arena.attr_u32(c, "trend-kind").unwrap_or(0),
                arena.attr_u32(c, "trend-param").unwrap_or(0),
            );
            ser.value_binding = arena
                .attr(c, "value-binding")
                .and_then(pgx2_chart::SheetCellSpan::parse_qualified_a1);
            spec.series.push(ser);
        }
    }
    let z = arena.attr_u32(resolved, "z").unwrap_or_else(|| {
        let cur = *z_counter;
        *z_counter += 1;
        cur
    });
    Ok(Some(Pages09Chart {
        attachment_id: id_str,
        page_index,
        x_pt,
        y_pt,
        z_order: z,
        spec,
    }))
}

pub(crate) fn parse_equation_node(
    arena: &XmlArena,
    node: NodeId,
    att_id: &str,
    page_index: Option<u32>,
) -> Option<Pages09Equation> {
    if !arena.is_element(node, "equation") {
        return None;
    }
    let latex_source = arena.attr(node, "latex").unwrap_or("").to_string();
    let mathml_attr = arena.attr(node, "mathml").unwrap_or("").to_string();
    let mathml = if !mathml_attr.is_empty() {
        mathml_attr
    } else {
        arena.collect_text_deep(node).trim().to_string()
    };
    let display_mode = arena.attr_bool(node, "display").unwrap_or(false);
    let font_size_pt = arena.attr_f32(node, "font-size").unwrap_or(12.0);
    let color_rgba = arena.attr_u32(node, "color").unwrap_or(0x0F17_2AFF);
    let x_pt = arena.attr_f32(node, "x").unwrap_or(0.0);
    let y_pt = arena.attr_f32(node, "y").unwrap_or(0.0);
    Some(Pages09Equation {
        attachment_id: att_id.to_string(),
        page_index,
        x_pt,
        y_pt,
        latex_source,
        mathml,
        display_mode,
        font_size_pt,
        color_rgba,
    })
}

pub(crate) fn parse_tabular_attachment(
    arena: &XmlArena,
    node: NodeId,
    att_id: &str,
    budget: &SecurityBudget,
) -> Result<Option<Pages09Table>, Legacy09Error> {
    let mut floating_pos_pt = None;
    if let Some(geom) = arena.first_child_element(node, "geometry") {
        if let Some(pos) = arena.first_child_element(geom, "position") {
            if let (Some(px), Some(py)) = (arena.attr_f32(pos, "x"), arena.attr_f32(pos, "y")) {
                floating_pos_pt = Some((0u32, px, py));
            }
        }
    }

    let model_node = if arena.is_element(node, "tabular-model") {
        node
    } else if let Some(m) = arena.first_child_element(node, "tabular-model") {
        arena
            .resolve_ref_node(m, budget)
            .map_err(Legacy09Error::Xml)?
    } else if let Some(mref) = arena.first_child_element(node, "tabular-model-ref") {
        arena
            .resolve_ref_node(mref, budget)
            .map_err(Legacy09Error::Xml)?
    } else {
        return Ok(None);
    };

    let name = arena
        .attr(model_node, "name")
        .unwrap_or("Table 1")
        .to_string();
    let header_rows = arena.attr_u32(model_node, "num-header-rows").unwrap_or(1);
    let header_cols = arena
        .attr_u32(model_node, "num-header-columns")
        .unwrap_or(0);
    let footer_rows = arena.attr_u32(model_node, "num-footer-rows").unwrap_or(0);

    let mut banded_rows_enabled = false;
    let mut banded_fill_rgba: Option<u32> = None;
    let mut default_body_cell_style: Option<NodeId> = None;
    let mut default_hdr_row_cell_style: Option<NodeId> = None;
    let mut default_hdr_col_cell_style: Option<NodeId> = None;
    let mut default_ftr_row_cell_style: Option<NodeId> = None;
    if let Some(style_wrap) = arena
        .first_child_element(node, "style")
        .or_else(|| arena.first_child_element(model_node, "style"))
    {
        for sc in arena.children(style_wrap) {
            if let Ok(ts_root) = arena.resolve_ref_node(sc, budget) {
                for ts_node in collect_style_parent_chain(arena, ts_root, budget) {
                    if let Some(pm) = arena.first_child_element(ts_node, "property-map") {
                        if let Some(br) =
                            arena.first_child_element(pm, "SFTTableBandedRowsProperty")
                        {
                            if let Some(n) = extract_prop_number(arena, br) {
                                banded_rows_enabled = n >= 0.5;
                            }
                        }
                        if let Some(bf) =
                            arena.first_child_element(pm, "SFTTableBandedCellFillProperty")
                        {
                            if let Some(col) = extract_prop_color(arena, bf, budget) {
                                if col.a > 0 {
                                    banded_fill_rgba = Some(
                                        ((col.r as u32) << 24)
                                            | ((col.g as u32) << 16)
                                            | ((col.b as u32) << 8)
                                            | (col.a as u32),
                                    );
                                }
                            }
                        }
                        let resolve_first_child_ref = |prop_name: &str| -> Option<NodeId> {
                            let p = arena.first_child_element(pm, prop_name)?;
                            let ch = arena.children(p).next()?;
                            arena.resolve_ref_node(ch, budget).ok()
                        };
                        if let Some(n) = resolve_first_child_ref("SFTDefaultBodyCellStyleProperty")
                        {
                            default_body_cell_style = Some(n);
                        }
                        if let Some(n) =
                            resolve_first_child_ref("SFTDefaultHeaderRowCellStyleProperty")
                        {
                            default_hdr_row_cell_style = Some(n);
                        }
                        if let Some(n) =
                            resolve_first_child_ref("SFTDefaultHeaderColumnCellStyleProperty")
                        {
                            default_hdr_col_cell_style = Some(n);
                        }
                        if let Some(n) =
                            resolve_first_child_ref("SFTDefaultFooterRowCellStyleProperty")
                        {
                            default_ftr_row_cell_style = Some(n);
                        }
                    }
                }
            }
        }
    }

    let grid_node = match arena.first_child_element(model_node, "grid") {
        Some(g) => g,
        None => return Ok(None),
    };
    let mut cols = arena.attr_u32(grid_node, "numcols").unwrap_or(0);
    let mut rows = arena.attr_u32(grid_node, "numrows").unwrap_or(0);

    let mut col_widths_pt = Vec::new();
    if let Some(cols_el) = arena.first_child_element(grid_node, "columns") {
        for gc in arena.children(cols_el) {
            if arena.is_element(gc, "grid-column") {
                col_widths_pt.push(arena.attr_f32(gc, "width").unwrap_or(120.0));
            }
        }
    }
    if cols == 0 {
        cols = col_widths_pt.len().max(1) as u32;
    }

    let mut default_row_height_pt = 24.0f32;
    let mut row_heights_pt = Vec::new();
    let mut row_count_seen = 0u32;
    if let Some(rows_el) = arena.first_child_element(grid_node, "rows") {
        for gr in arena.children(rows_el) {
            if arena.is_element(gr, "grid-row") {
                let rh = arena.attr_f32(gr, "height").unwrap_or(24.0);
                if row_count_seen == 0 {
                    default_row_height_pt = rh;
                }
                row_heights_pt.push(rh);
                row_count_seen += 1;
            }
        }
    }
    if rows == 0 {
        rows = row_count_seen.max(1);
    }

    type ParaStyleProps = (Option<(CellAlign, bool)>, Option<bool>);
    type ResolvedCellStyle = (Option<u32>, Option<(CellAlign, bool)>, Option<bool>);
    let mut para_style_cache: BTreeMap<u32, ParaStyleProps> = BTreeMap::new();
    let mut layout_style_cache: BTreeMap<u32, ParaStyleProps> = BTreeMap::new();
    let mut cell_style_cache: BTreeMap<u32, ResolvedCellStyle> = BTreeMap::new();

    let resolve_para_style_props =
        |ps_root: NodeId, cache: &mut BTreeMap<u32, ParaStyleProps>| -> ParaStyleProps {
            if let Some(&cached) = cache.get(&ps_root.0) {
                return cached;
            }
            let mut align_info: Option<(CellAlign, bool)> = None;
            let mut bold_opt: Option<bool> = None;
            for ps_node in collect_style_parent_chain(arena, ps_root, budget) {
                let Some(ppm) = arena.first_child_element(ps_node, "property-map") else {
                    continue;
                };
                if let Some(al) = arena.first_child_element(ppm, "alignment") {
                    if let Some(n) = extract_prop_number(arena, al) {
                        let code = n.max(0.0) as u32;
                        align_info = Some(match code {
                            0 => (CellAlign::Auto, true),
                            1 => (CellAlign::Right, false),
                            2 => (CellAlign::Center, false),
                            _ => (CellAlign::Auto, false),
                        });
                    } else if arena.children(al).next().is_none() {
                        align_info = Some((CellAlign::Auto, true));
                    }
                }
                if let Some(bl) = arena.first_child_element(ppm, "bold") {
                    if let Some(v) = extract_prop_number(arena, bl) {
                        bold_opt = Some(v != 0.0);
                    }
                }
            }
            let out = (align_info, bold_opt);
            cache.insert(ps_root.0, out);
            out
        };
    let mut resolve_cell_style_node = |cs_root: NodeId| -> ResolvedCellStyle {
        if let Some(&cached) = cell_style_cache.get(&cs_root.0) {
            return cached;
        }
        let mut bg_rgba = None;
        let mut align_info: Option<(CellAlign, bool)> = None;
        let mut bold_opt: Option<bool> = None;
        for cs_node in collect_style_parent_chain(arena, cs_root, budget) {
            let Some(pm) = arena.first_child_element(cs_node, "property-map") else {
                continue;
            };
            for prop in arena.children(pm) {
                let Some((_, plocal)) = arena.element_names(prop) else {
                    continue;
                };
                if plocal == "fill" {
                    if let Some(col) = extract_prop_color(arena, prop, budget) {
                        if col.a > 0 {
                            bg_rgba = Some(
                                ((col.r as u32) << 24)
                                    | ((col.g as u32) << 16)
                                    | ((col.b as u32) << 8)
                                    | (col.a as u32),
                            );
                        }
                    }
                } else if plocal == "SFTCellStylePropertyParagraphStyle" {
                    for pc in arena.children(prop) {
                        if let Ok(ps_root) = arena.resolve_ref_node(pc, budget) {
                            let (pa, pb) = resolve_para_style_props(ps_root, &mut para_style_cache);
                            if pa.is_some() {
                                align_info = pa;
                            }
                            if pb.is_some() {
                                bold_opt = pb;
                            }
                            break;
                        }
                    }
                } else if plocal == "SFTCellStylePropertyLayoutStyle" {
                    for lc in arena.children(prop) {
                        let Ok(ls_root) = arena.resolve_ref_node(lc, budget) else {
                            continue;
                        };
                        let (la, lb) = if let Some(&cached) = layout_style_cache.get(&ls_root.0) {
                            cached
                        } else {
                            let mut la = None;
                            let mut lb = None;
                            for ls_node in collect_style_parent_chain(arena, ls_root, budget) {
                                let Some(lpm) = arena.first_child_element(ls_node, "property-map")
                                else {
                                    continue;
                                };
                                if let Some(lps) =
                                    arena.first_child_element(lpm, "layoutParagraphStyle")
                                {
                                    for pc in arena.children(lps) {
                                        if let Ok(ps_root) = arena.resolve_ref_node(pc, budget) {
                                            let (pa, pb) = resolve_para_style_props(
                                                ps_root,
                                                &mut para_style_cache,
                                            );
                                            if pa.is_some() {
                                                la = pa;
                                            }
                                            if pb.is_some() {
                                                lb = pb;
                                            }
                                            break;
                                        }
                                    }
                                }
                            }
                            layout_style_cache.insert(ls_root.0, (la, lb));
                            (la, lb)
                        };
                        if la.is_some() {
                            align_info = la;
                        }
                        if lb.is_some() {
                            bold_opt = lb;
                        }
                        break;
                    }
                }
            }
        }
        let out = (bg_rgba, align_info, bold_opt);
        cell_style_cache.insert(cs_root.0, out);
        out
    };
    let region_body_info = default_body_cell_style.map(&mut resolve_cell_style_node);
    let region_hdr_row_info = default_hdr_row_cell_style.map(&mut resolve_cell_style_node);
    let region_hdr_col_info = default_hdr_col_cell_style.map(&mut resolve_cell_style_node);
    let region_ftr_row_info = default_ftr_row_cell_style.map(&mut resolve_cell_style_node);

    let mut cells = BTreeMap::new();
    if let Some(ds) = arena.first_child_element(grid_node, "datasource") {
        let mut grid_pos: Option<u32> = None;
        for cell_el in arena.children(ds) {
            let clocal = match arena.element_names(cell_el) {
                Some((_, l)) => l,
                None => continue,
            };
            if clocal == "cell"
                || clocal == "t"
                || clocal == "n"
                || clocal == "f"
                || clocal == "g"
                || clocal == "o"
                || clocal == "d"
                || clocal == "b"
                || clocal == "text-cell"
                || clocal == "number-cell"
            {
                let explicit_c = arena.attr_u32(cell_el, "col");
                let explicit_r = arena.attr_u32(cell_el, "row");
                let (r, c) = if let (Some(er), Some(ec)) = (explicit_r, explicit_c) {
                    (er, ec)
                } else {
                    let next_pos = if let Some(ct_delta) = arena.attr_u32(cell_el, "ct") {
                        match grid_pos {
                            None => ct_delta,
                            Some(prev) => prev.saturating_add(ct_delta),
                        }
                    } else {
                        match grid_pos {
                            None => 0,
                            Some(prev) => prev.saturating_add(1),
                        }
                    };
                    grid_pos = Some(next_pos);
                    (next_pos / 256, next_pos % 256)
                };
                if clocal == "g" || clocal == "o" {
                    continue;
                }
                rows = rows.max(r + 1);
                cols = cols.max(c + 1);

                let is_hdr_row = r < header_rows;
                let is_hdr_col = c < header_cols;
                let is_ftr_row = footer_rows > 0 && r >= rows.saturating_sub(footer_rows);
                let is_hdr = is_hdr_row || (is_hdr_col && !is_ftr_row);
                let row_span = arena
                    .attr_u32(cell_el, "rowspan")
                    .or_else(|| arena.attr_u32(cell_el, "rspan"))
                    .unwrap_or(1)
                    .clamp(1, 256) as u16;
                let col_span = arena
                    .attr_u32(cell_el, "colspan")
                    .or_else(|| arena.attr_u32(cell_el, "cspan"))
                    .unwrap_or(1)
                    .clamp(1, 256) as u16;
                let region_fallback = if is_hdr_row {
                    region_hdr_row_info
                } else if is_ftr_row {
                    region_ftr_row_info
                } else if is_hdr_col {
                    region_hdr_col_info
                } else {
                    region_body_info
                };
                let (cell_bg, cell_align, cell_bold) = arena
                    .attr(cell_el, "s")
                    .and_then(|sid| arena.lookup_id(sid))
                    .map(&mut resolve_cell_style_node)
                    .unwrap_or((None, None, None));
                let mut style_bg = cell_bg.or_else(|| region_fallback.and_then(|t| t.0));
                let style_align = cell_align.or_else(|| region_fallback.and_then(|t| t.1));
                let style_bold = cell_bold.or_else(|| region_fallback.and_then(|t| t.2));
                if style_bg.is_none()
                    && banded_rows_enabled
                    && !is_hdr_row
                    && !is_hdr_col
                    && !is_ftr_row
                    && r >= header_rows
                    && (r - header_rows) % 2 == 1
                {
                    style_bg = banded_fill_rgba;
                }
                let mut formula_str = None;
                let (val, mut align, mut explicit_left) = if clocal == "n"
                    || clocal == "number-cell"
                    || arena.attr(cell_el, "value-type") == Some("number")
                {
                    let num = arena
                        .attr(cell_el, "v")
                        .or_else(|| arena.attr(cell_el, "value"))
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or_else(|| {
                            arena
                                .collect_text_deep(cell_el)
                                .trim()
                                .parse::<f64>()
                                .unwrap_or(0.0)
                        });
                    let has_implicit_cf = arena.first_child_element(cell_el, "cf").is_some()
                        || arena.first_child_element(cell_el, "cf-ref").is_some();
                    if style_align == Some((CellAlign::Auto, true))
                        || (has_implicit_cf && header_cols == 0 && footer_rows == 0)
                    {
                        (CellValue::Number(num), CellAlign::Auto, true)
                    } else {
                        (CellValue::Number(num), CellAlign::Right, false)
                    }
                } else if clocal == "f" {
                    if let Some(fo) = arena.first_child_element(cell_el, "fo") {
                        if let Some(fs) = arena.attr(fo, "s") {
                            if !fs.is_empty() {
                                formula_str = Some(fs.to_string());
                            }
                        }
                    }
                    let mut formula_val: Option<(CellValue, CellAlign, bool)> = None;
                    if let Some(res_el) = arena.first_child_element(cell_el, "r") {
                        if let Some(rn) = arena.first_child_element(res_el, "rn") {
                            if let Some(n) = arena.attr(rn, "v").and_then(|s| s.parse::<f64>().ok())
                            {
                                formula_val = Some((CellValue::Number(n), CellAlign::Right, false));
                            }
                        } else if let Some(rt) = arena.first_child_element(res_el, "rt") {
                            if let Some(s) = arena.attr(rt, "s") {
                                formula_val =
                                    Some((CellValue::Text(s.to_string()), CellAlign::Auto, false));
                            }
                        } else if let Some(rb) = arena.first_child_element(res_el, "rb") {
                            if let Some(b) = arena.attr_bool(rb, "v") {
                                formula_val = Some((CellValue::Bool(b), CellAlign::Center, false));
                            }
                        }
                    }
                    formula_val.unwrap_or_else(|| {
                        let fallback = arena.collect_text_deep(cell_el).trim().to_string();
                        (CellValue::Text(fallback), CellAlign::Auto, false)
                    })
                } else {
                    let ct_child_str = arena
                        .first_child_element(cell_el, "ct")
                        .and_then(|ct| arena.attr(ct, "s"))
                        .map(|s| s.to_string());
                    let txt = ct_child_str
                        .or_else(|| arena.attr(cell_el, "v").map(|s| s.to_string()))
                        .unwrap_or_else(|| arena.collect_text_deep(cell_el).trim().to_string());
                    (CellValue::Text(txt), CellAlign::Auto, false)
                };
                if let Some((sa, sl)) = style_align {
                    if sa != CellAlign::Auto {
                        align = sa;
                        explicit_left = false;
                    } else if sl {
                        align = CellAlign::Auto;
                        explicit_left = true;
                    }
                }

                cells.insert(
                    (r, c),
                    Pages09Cell {
                        value: val,
                        align,
                        is_header: is_hdr,
                        bold: style_bold.unwrap_or(is_hdr || is_ftr_row),
                        row_span,
                        col_span,
                        bg_rgba: style_bg,
                        explicit_left,
                        formula: formula_str,
                    },
                );
            }
        }
    }

    while col_widths_pt.len() < cols as usize {
        col_widths_pt.push(120.0);
    }

    let borders = parse_tabular_gridline_borders(arena, grid_node, rows, cols, budget);

    Ok(Some(Pages09Table {
        attachment_id: att_id.to_string(),
        name,
        rows,
        cols,
        header_rows,
        header_cols,
        footer_rows,
        col_widths_pt,
        row_heights_pt,
        default_row_height_pt,
        cells,
        borders,
        floating_pos_pt,
    }))
}

/// Resolves `<sf:horizontal-gridline-styles>` and `<sf:vertical-gridline-styles>` stroke runs
/// into per-cell `CellBorderBox` entries by following `<sf:vector-style>` `sf:parent-ident` chains.
fn parse_tabular_gridline_borders(
    arena: &XmlArena,
    grid_node: NodeId,
    rows: u32,
    cols: u32,
    budget: &SecurityBudget,
) -> BTreeMap<(u32, u32), pgx2_model::CellBorderBox> {
    let mut borders: BTreeMap<(u32, u32), pgx2_model::CellBorderBox> = BTreeMap::new();
    let h_el = arena.first_child_element(grid_node, "horizontal-gridline-styles");
    let v_el = arena.first_child_element(grid_node, "vertical-gridline-styles");
    if h_el.is_none() && v_el.is_none() {
        return borders;
    }

    let mut vector_styles_by_ident: BTreeMap<&str, NodeId> = BTreeMap::new();
    for (idx, _) in arena.nodes.iter().enumerate() {
        let nid = NodeId(idx as u32);
        if arena.is_element(nid, "vector-style") {
            if let Some(ident) = arena.attr(nid, "ident") {
                vector_styles_by_ident.insert(ident, nid);
            }
        }
    }

    let resolve_vector_stroke = |vs_ref_node: NodeId| -> Option<pgx2_model::BorderStroke> {
        let mut cur = arena.resolve_ref_node(vs_ref_node, budget).ok()?;
        for _ in 0..8 {
            if let Some(pm) = arena.first_child_element(cur, "property-map") {
                if let Some(sp) = arena.first_child_element(pm, "SFTStrokeProperty") {
                    if arena.first_child_element(sp, "null").is_some() {
                        return None;
                    }
                    if let Some(stroke_el) = arena
                        .first_child_element(sp, "stroke")
                        .and_then(|s| arena.resolve_ref_node(s, budget).ok())
                    {
                        if let Some(pat) = arena.first_child_element(stroke_el, "pattern") {
                            if arena.attr(pat, "type") == Some("empty") {
                                return None;
                            }
                        }
                        let width_pt = arena.attr_f32(stroke_el, "width").unwrap_or(0.5);
                        if width_pt <= 0.01 {
                            return None;
                        }
                        let col = extract_prop_color(arena, stroke_el, budget).unwrap_or(
                            pgx2_model::RgbaColor {
                                r: 0,
                                g: 0,
                                b: 0,
                                a: 255,
                            },
                        );
                        if col.a == 0 {
                            return None;
                        }
                        let rgba = ((col.r as u32) << 24)
                            | ((col.g as u32) << 16)
                            | ((col.b as u32) << 8)
                            | (col.a as u32);
                        return Some(pgx2_model::BorderStroke::solid(width_pt, rgba));
                    }
                }
            }
            let parent_ident = arena.attr(cur, "parent-ident")?;
            cur = *vector_styles_by_ident.get(parent_ident)?;
        }
        None
    };

    if let Some(h_grid) = h_el {
        for run in arena.children(h_grid) {
            if !arena.is_element(run, "style-run") {
                continue;
            }
            let Some(g_idx) = arena.attr_u32(run, "gridline-index") else {
                continue;
            };
            for vs_ref in arena.children(run) {
                let Some((_, l)) = arena.element_names(vs_ref) else {
                    continue;
                };
                if l != "vector-style-ref" && l != "vector-style" {
                    continue;
                }
                let start = arena.attr_u32(vs_ref, "start-index").unwrap_or(0);
                let stop = arena
                    .attr_u32(vs_ref, "stop-index")
                    .unwrap_or(cols)
                    .min(cols);
                let Some(stroke) = resolve_vector_stroke(vs_ref) else {
                    continue;
                };
                for c in start..stop {
                    if g_idx < rows {
                        borders.entry((g_idx, c)).or_default().top = Some(stroke);
                    }
                    if g_idx > 0 && g_idx <= rows {
                        borders.entry((g_idx - 1, c)).or_default().bottom = Some(stroke);
                    }
                }
            }
        }
    }

    if let Some(v_grid) = v_el {
        for run in arena.children(v_grid) {
            if !arena.is_element(run, "style-run") {
                continue;
            }
            let Some(g_idx) = arena.attr_u32(run, "gridline-index") else {
                continue;
            };
            for vs_ref in arena.children(run) {
                let Some((_, l)) = arena.element_names(vs_ref) else {
                    continue;
                };
                if l != "vector-style-ref" && l != "vector-style" {
                    continue;
                }
                let start = arena.attr_u32(vs_ref, "start-index").unwrap_or(0);
                let stop = arena
                    .attr_u32(vs_ref, "stop-index")
                    .unwrap_or(rows)
                    .min(rows);
                let Some(stroke) = resolve_vector_stroke(vs_ref) else {
                    continue;
                };
                for r in start..stop {
                    if g_idx < cols {
                        borders.entry((r, g_idx)).or_default().left = Some(stroke);
                    }
                    if g_idx > 0 && g_idx <= cols {
                        borders.entry((r, g_idx - 1)).or_default().right = Some(stroke);
                    }
                }
            }
        }
    }

    borders
}

fn find_first_data_node(arena: &XmlArena, node: NodeId, depth: usize) -> Option<NodeId> {
    if depth > 12 {
        return None;
    }
    if arena.is_element(node, "data") && arena.attr(node, "path").is_some() {
        return Some(node);
    }
    for c in arena.children(node) {
        if let Some(found) = find_first_data_node(arena, c, depth + 1) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn parse_image_attachment(
    arena: &XmlArena,
    img_node: NodeId,
    att_id: &str,
    budget: &SecurityBudget,
) -> Result<Option<Pages09InlineImage>, Legacy09Error> {
    let mut width_pt = 160.0f32;
    let mut height_pt = 100.0f32;
    let mut floating_pos_pt = None;
    if let Some(geom) = arena.first_child_element(img_node, "geometry") {
        if let Some(sz) = arena
            .first_child_element(geom, "size")
            .or_else(|| arena.first_child_element(geom, "naturalSize"))
        {
            width_pt = arena.attr_f32(sz, "w").unwrap_or(width_pt);
            height_pt = arena.attr_f32(sz, "h").unwrap_or(height_pt);
        }
        if let Some(pos) = arena.first_child_element(geom, "position") {
            if let (Some(px), Some(py)) = (arena.attr_f32(pos, "x"), arena.attr_f32(pos, "y")) {
                floating_pos_pt = Some((0u32, px, py));
            }
        }
    }
    let mut file_path = String::new();
    let mut display_name = String::new();
    for c in arena.children(img_node) {
        let res = arena
            .resolve_ref_node(c, budget)
            .map_err(Legacy09Error::Xml)?;
        if arena.is_element(res, "binary") {
            if let Some(sz) = arena.first_child_element(res, "size") {
                if width_pt <= 0.0 {
                    width_pt = arena.attr_f32(sz, "w").unwrap_or(160.0);
                }
                if height_pt <= 0.0 {
                    height_pt = arena.attr_f32(sz, "h").unwrap_or(100.0);
                }
            }
            if let Some(dnode) = arena.first_child_element(res, "data") {
                file_path = arena.attr(dnode, "path").unwrap_or("image.png").to_string();
                display_name = arena
                    .attr(dnode, "displayname")
                    .unwrap_or(&file_path)
                    .to_string();
            }
        }
    }
    if file_path.is_empty() {
        if let Some(dnode) = find_first_data_node(arena, img_node, 0) {
            file_path = arena.attr(dnode, "path").unwrap_or("").to_string();
            display_name = arena
                .attr(dnode, "displayname")
                .unwrap_or(&file_path)
                .to_string();
        }
    }
    if file_path.is_empty() {
        return Ok(None);
    }
    Ok(Some(Pages09InlineImage {
        attachment_id: att_id.to_string(),
        file_path,
        display_name,
        width_pt,
        height_pt,
        floating_pos_pt,
    }))
}

pub(crate) fn parse_footnotes(arena: &XmlArena, fn_container: NodeId, doc: &mut Pages09Document) {
    let mut idx = 0u32;
    for ts in arena.children(fn_container) {
        if !arena.is_element(ts, "text-storage") {
            continue;
        }
        if let Some(tb) = arena.first_child_element(ts, "text-body") {
            let mut cur_mark = String::new();
            let mut cur_text = String::new();
            let mut has_content = false;

            for p in arena.children(tb) {
                if !arena.is_element(p, "p") {
                    continue;
                }
                let mut hit_fn_break = false;
                collect_footnote_tokens(arena, p, &mut cur_mark, &mut cur_text, &mut hit_fn_break);
                if !cur_text.trim().is_empty() || !cur_mark.is_empty() {
                    has_content = true;
                }
                if hit_fn_break && has_content {
                    let mark = if cur_mark.is_empty() {
                        format!("{}", idx + 1)
                    } else {
                        cur_mark.clone()
                    };
                    doc.footnotes.push(Pages09Footnote {
                        index: idx,
                        mark,
                        text: cur_text.trim().to_string(),
                    });
                    idx += 1;
                    cur_mark.clear();
                    cur_text.clear();
                    has_content = false;
                }
            }
            if has_content && !cur_text.trim().is_empty() {
                let mark = if cur_mark.is_empty() {
                    format!("{}", idx + 1)
                } else {
                    cur_mark
                };
                doc.footnotes.push(Pages09Footnote {
                    index: idx,
                    mark,
                    text: cur_text.trim().to_string(),
                });
                idx += 1;
            }
        }
    }
}

fn collect_footnote_tokens(
    arena: &XmlArena,
    node: NodeId,
    mark: &mut String,
    text: &mut String,
    hit_break: &mut bool,
) {
    for c in arena.children(node) {
        match &arena.node(c).kind {
            XmlNodeKind::Text(t) => text.push_str(t),
            XmlNodeKind::Element { local, .. } => match local.as_str() {
                "footnote-mark" => {
                    if let Some(m) = arena.attr(c, "mark") {
                        *mark = m.to_string();
                    }
                }
                "footnotebr" => {
                    *hit_break = true;
                }
                "br" | "lnbr" => {
                    if !text.is_empty() && !text.ends_with(' ') {
                        text.push(' ');
                    }
                }
                _ => collect_footnote_tokens(arena, c, mark, text, hit_break),
            },
        }
    }
}

fn parse_text_body(arena: &XmlArena, tb_node: NodeId, doc: &mut Pages09Document) {
    let mut sec_idx = 0usize;
    for child in arena.children(tb_node) {
        let local = match arena.element_names(child) {
            Some((_, l)) => l,
            None => continue,
        };
        if local == "section" {
            let name = arena
                .attr(child, "name")
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Section {}", sec_idx + 1));
            let style_ref = arena.attr(child, "style").unwrap_or("").to_string();
            let start_kind = if sec_idx == 0 {
                SectionStartKind::NextPage
            } else if arena.attr(child, "start") == Some("continuous") {
                SectionStartKind::ContinuousSamePage
            } else {
                SectionStartKind::NextPage
            };
            let mut layouts = Vec::new();
            for lnode in arena.children(child) {
                if arena.is_element(lnode, "layout") {
                    layouts.push(parse_layout_block(arena, lnode));
                } else if arena.is_element(lnode, "p") {
                    if layouts.is_empty() {
                        layouts.push(Pages09LayoutBlock::default());
                    }
                    if let Some(last_layout) = layouts.last_mut() {
                        last_layout.paragraphs.push(parse_paragraph(arena, lnode));
                    }
                }
            }
            doc.sections.push(Pages09Section {
                name,
                style_ref,
                start_kind,
                layouts,
            });
            sec_idx += 1;
        } else if local == "layout" {
            if doc.sections.is_empty() {
                doc.sections.push(Pages09Section {
                    name: "Section 1".to_string(),
                    style_ref: String::new(),
                    start_kind: SectionStartKind::NextPage,
                    layouts: Vec::new(),
                });
            }
            if let Some(last_sec) = doc.sections.last_mut() {
                last_sec.layouts.push(parse_layout_block(arena, child));
            }
        }
    }
}

fn parse_layout_block(arena: &XmlArena, lnode: NodeId) -> Pages09LayoutBlock {
    let style_ref = arena.attr(lnode, "style").unwrap_or("").to_string();
    let mut paragraphs = Vec::new();
    let mut pending_page_break = false;
    for pnode in arena.children(lnode) {
        if arena.is_element(pnode, "page-start") {
            let pidx = arena.attr_u32(pnode, "page-index").unwrap_or(0);
            if pidx > 0 {
                pending_page_break = true;
            }
        } else if arena.is_element(pnode, "p") {
            let mut para = parse_paragraph(arena, pnode);
            if pending_page_break {
                let para_has_content = para.inlines.iter().any(|inl| match inl {
                    Pages09Inline::Text(t) => !t.is_empty(),
                    Pages09Inline::Span { text, .. } => !text.is_empty(),
                    Pages09Inline::Hyperlink { text, .. } => !text.is_empty(),
                    Pages09Inline::AnnotationField { inlines, .. } => !inlines.is_empty(),
                    Pages09Inline::Bookmark { text, .. } => !text.is_empty(),
                    Pages09Inline::DateTimeField { display_text, .. } => !display_text.is_empty(),
                    Pages09Inline::FootnoteRef { .. }
                    | Pages09Inline::PageNumberField { .. }
                    | Pages09Inline::PageCountField { .. }
                    | Pages09Inline::AttachmentRef { .. } => true,
                    Pages09Inline::Tab
                    | Pages09Inline::SoftLineBreak
                    | Pages09Inline::PageBreak
                    | Pages09Inline::SectionBreak
                    | Pages09Inline::LayoutBreak => false,
                });
                if para_has_content {
                    para.inlines.insert(0, Pages09Inline::PageBreak);
                } else {
                    paragraphs.push(Pages09Paragraph {
                        style_ref: para.style_ref.clone(),
                        list_level: None,
                        restart_list: false,
                        inlines: vec![Pages09Inline::PageBreak],
                    });
                }
                pending_page_break = false;
            }
            paragraphs.push(para);
        }
    }
    Pages09LayoutBlock {
        style_ref,
        paragraphs,
    }
}

pub(crate) fn parse_paragraph(arena: &XmlArena, pnode: NodeId) -> Pages09Paragraph {
    let style_ref = arena.attr(pnode, "style").unwrap_or("").to_string();
    let list_level = arena.attr_u32(pnode, "list-level");
    let restart_list = arena.attr_bool(pnode, "restart-list").unwrap_or(false);
    let mut inlines = Vec::new();

    for c in arena.children(pnode) {
        parse_inline_node(arena, c, &mut inlines);
    }

    Pages09Paragraph {
        style_ref,
        list_level,
        restart_list,
        inlines,
    }
}

fn parse_inline_node(arena: &XmlArena, node: NodeId, out: &mut Vec<Pages09Inline>) {
    match &arena.node(node).kind {
        XmlNodeKind::Text(t) => {
            let cleaned = normalize_xml_inline_whitespace(t);
            if !cleaned.is_empty() {
                out.push(Pages09Inline::Text(cleaned));
            }
        }
        XmlNodeKind::Element { local, .. } => match local.as_str() {
            "br" => {}
            "lnbr" | "contbr" => out.push(Pages09Inline::SoftLineBreak),
            "pgbr" => out.push(Pages09Inline::PageBreak),
            "sectbr" | "sectbrbr" => out.push(Pages09Inline::SectionBreak),
            "layoutbr" => out.push(Pages09Inline::LayoutBreak),
            "tab" => out.push(Pages09Inline::Tab),
            "span" => {
                let sref = arena.attr(node, "style").unwrap_or("").to_string();
                let mut had_footnote = false;
                for sc in arena.children(node) {
                    if arena.is_element(sc, "footnote") {
                        let fidx = arena.attr_u32(sc, "index").unwrap_or(0);
                        let auto = arena
                            .attr(sc, "autonumber")
                            .map(|v| v != "NO" && v != "false" && v != "0")
                            .unwrap_or(true);
                        out.push(Pages09Inline::FootnoteRef {
                            index: fidx,
                            autonumber: auto,
                        });
                        had_footnote = true;
                    }
                }
                if !had_footnote {
                    let txt = normalize_xml_inline_whitespace(&arena.collect_text_deep(node));
                    if !txt.is_empty() {
                        out.push(Pages09Inline::Span {
                            style_ref: sref,
                            text: txt,
                        });
                    }
                }
            }
            "link" => {
                let href = arena.attr(node, "href").unwrap_or("").to_string();
                let mut sref = None;
                for lc in arena.children(node) {
                    if arena.is_element(lc, "span") {
                        sref = arena.attr(lc, "style").map(|s| s.to_string());
                    }
                }
                let txt = normalize_xml_inline_whitespace(&arena.collect_text_deep(node));
                if !txt.is_empty() {
                    out.push(Pages09Inline::Hyperlink {
                        href,
                        style_ref: sref,
                        text: txt,
                    });
                }
            }
            "footnote" => {
                let fidx = arena.attr_u32(node, "index").unwrap_or(0);
                let auto = arena
                    .attr(node, "autonumber")
                    .map(|v| v != "NO" && v != "false" && v != "0")
                    .unwrap_or(true);
                out.push(Pages09Inline::FootnoteRef {
                    index: fidx,
                    autonumber: auto,
                });
            }
            "date-time" => {
                let fmt = arena.attr(node, "format").unwrap_or("").to_string();
                let txt = normalize_xml_inline_whitespace(&arena.collect_text_deep(node));
                out.push(Pages09Inline::DateTimeField {
                    format: fmt,
                    display_text: txt,
                });
            }
            "page-number" => {
                let v = arena.attr_u32(node, "value").unwrap_or(1);
                out.push(Pages09Inline::PageNumberField { cached_value: v });
            }
            "page-count" => {
                let v = arena.attr_u32(node, "value").unwrap_or(1);
                out.push(Pages09Inline::PageCountField { cached_value: v });
            }
            "bookmark" | "bookmark-ref" | "ghost-text" | "ghost-text-ref" => {
                let bname = arena
                    .attr(node, "name")
                    .or_else(|| arena.attr(node, "IDREF"))
                    .unwrap_or("")
                    .to_string();
                let txt = normalize_xml_inline_whitespace(&arena.collect_text_deep(node));
                if !txt.is_empty() {
                    out.push(Pages09Inline::Bookmark {
                        name: bname,
                        text: txt,
                    });
                }
            }
            "annotation-field" => {
                let target_id = arena.attr(node, "ID").unwrap_or("").to_string();
                let mut inner = Vec::new();
                for sub in arena.children(node) {
                    parse_inline_node(arena, sub, &mut inner);
                }
                if !inner.is_empty() {
                    out.push(Pages09Inline::AnnotationField {
                        target_id,
                        inlines: inner,
                    });
                }
            }
            "attachment-ref" => {
                if let Some(idref) = arena.attr(node, "IDREF") {
                    out.push(Pages09Inline::AttachmentRef {
                        attachment_id: idref.to_string(),
                    });
                }
            }
            _ => {
                for sub in arena.children(node) {
                    parse_inline_node(arena, sub, out);
                }
            }
        },
    }
}

fn normalize_xml_inline_whitespace(s: &str) -> String {
    if !s.contains('\n') && !s.contains('\r') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch == '\n' || ch == '\r' {
            if !out.is_empty() && !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            prev_ws = ch == ' ';
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod r15_legacy09_security_tests {
    use crate::parse_pages09_xml;
    use pgx2_contracts::SecurityBudget;

    #[test]
    fn deep_cell_style_chain_and_tight_idref_budget_are_memoized_and_bounded() {
        let mut styles_xml = String::new();
        styles_xml.push_str(
            r#"<sf:paragraphstyle sfa:ID="p0"><sf:property-map><sf:fontSize><sf:number sfa:number="11" sfa:type="f"/></sf:fontSize></sf:property-map></sf:paragraphstyle>"#,
        );
        for i in 1..=16usize {
            let prev = i - 1;
            styles_xml.push_str(&format!(
                r#"<sf:paragraphstyle sfa:ID="p{i}" sf:parent-ident="p{prev}"><sf:property-map/></sf:paragraphstyle>"#
            ));
        }
        styles_xml.push_str(
            r#"<sf:cell-style sfa:ID="cs0"><sf:property-map><sf:SFTCellStylePropertyParagraphStyle><sf:paragraphstyle-ref sfa:IDREF="p16"/><sf:paragraphstyle-ref sfa:IDREF="p0"/></sf:SFTCellStylePropertyParagraphStyle></sf:property-map></sf:cell-style>"#,
        );
        for i in 1..=16usize {
            let prev = i - 1;
            styles_xml.push_str(&format!(
                r#"<sf:cell-style sfa:ID="cs{i}" sf:parent-ident="cs{prev}"><sf:property-map/></sf:cell-style>"#
            ));
        }
        let xml = format!(
            r#"<?xml version="1.0"?><sl:document xmlns:sl="urn:sl" xmlns:sf="urn:sf" xmlns:sfa="urn:sfa"><sl:stylesheet><sf:styles>{styles_xml}</sf:styles></sl:stylesheet><sf:text-storage><sf:text-body><sf:p sf:style="p16">Hello<sf:attachment-ref sfa:IDREF="att1"/></sf:p></sf:text-body></sf:text-storage></sl:document>"#
        );
        let strict = SecurityBudget::strict_default();
        let doc = parse_pages09_xml(&xml, &strict).expect("valid xml");
        assert!(!doc.para_styles.is_empty());

        let tight = SecurityBudget::strict_default().with_max_idref_hops(1);
        let doc_tight = parse_pages09_xml(&xml, &tight).expect("bounded");
        assert!(!doc_tight.para_styles.is_empty());
    }

    #[test]
    fn non_finite_wrap_margin_is_rejected() {
        let xml = r#"<?xml version="1.0"?><sl:document xmlns:sl="urn:sl" xmlns:sf="urn:sf" xmlns:sfa="urn:sfa"><sl:stylesheet><sf:styles><sf:graphic-style sfa:ID="gs1"><sf:property-map><sf:externalTextWrap><sf:external-text-wrap sf:margin="NaN"/></sf:externalTextWrap></sf:property-map></sf:graphic-style></sf:styles></sl:stylesheet><sf:text-storage><sf:text-body><sf:p>Body</sf:p></sf:text-body></sf:text-storage></sl:document>"#;
        let doc =
            parse_pages09_xml(xml, &SecurityBudget::strict_default()).expect("parses without NaN");
        for gs in doc.graphic_styles.values() {
            if let pgx2_model::TextWrapMode::AroundBoundingBox { margin_pt }
            | pgx2_model::TextWrapMode::AboveAndBelow { margin_pt } = gs.wrap_mode
            {
                assert!(margin_pt.is_finite());
            }
        }
    }
}
