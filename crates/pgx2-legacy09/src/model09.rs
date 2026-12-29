#![forbid(unsafe_code)]

//! Legacy `'09` XML `.pages` document parser and style/drawable loaders.

use crate::model09_parse::{
    parse_body_text_storage, parse_chart_info_node, parse_image_attachment, parse_paragraph,
    parse_tabular_attachment,
};
pub use crate::model09_types::{
    Pages09Annotation, Pages09Cell, Pages09CharStyle, Pages09Chart, Pages09Document,
    Pages09Equation, Pages09FloatingShape, Pages09Footnote, Pages09GraphicStyle, Pages09Inline,
    Pages09InlineImage, Pages09LayoutBlock, Pages09LayoutStyle, Pages09ListStyle, Pages09Metadata,
    Pages09ParaStyle, Pages09Paragraph, Pages09PrintInfo, Pages09Section, Pages09Table,
};

use crate::gzip::gunzip_bytes;
use crate::xml_arena::{NodeId, XmlArena, XmlNodeKind};
use crate::Legacy09Error;
use pgx2_container::read_zip_entries_with_budget;
use pgx2_contracts::SecurityBudget;
use pgx2_model::{
    ColumnLayoutSpec, HeaderFooterSlotSpec, HeaderFooterTriad, ListKind, PageNumberFormat,
    RgbaColor, TextAlignment, TextWrapMode, VerticalTextAlign,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub fn open_pages09_zip_bytes(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<Pages09Document, Legacy09Error> {
    budget.validate().map_err(Legacy09Error::Budget)?;
    let entries = read_zip_entries_with_budget(bytes, budget).map_err(|e| match e {
        pgx2_container::ContainerError::Budget(b) => Legacy09Error::Budget(b),
        other => Legacy09Error::Container(other),
    })?;

    let mut xml_bytes: Option<Vec<u8>> = None;
    let mut media_assets = BTreeMap::new();

    for (name, data) in entries {
        if name == "index.xml.gz" || name.ends_with("/index.xml.gz") {
            xml_bytes = Some(gunzip_bytes(&data, budget).map_err(Legacy09Error::Gzip)?);
        } else if xml_bytes.is_none() && (name == "index.xml" || name.ends_with("/index.xml")) {
            xml_bytes = Some(data);
        } else if !name.starts_with("Contents/")
            && !name.starts_with("QuickLook/")
            && !name.starts_with("Thumbs/")
        {
            let clean_key = name
                .strip_prefix("Data/")
                .unwrap_or(name.as_str())
                .to_string();
            media_assets.insert(clean_key, data);
        }
    }

    let raw_xml = xml_bytes.ok_or(Legacy09Error::MissingIndexXml)?;
    let xml_str = std::str::from_utf8(&raw_xml).map_err(|_| Legacy09Error::InvalidUtf8Xml)?;
    let mut doc = parse_pages09_xml(xml_str, budget)?;
    for (k, v) in media_assets {
        doc.media_assets.insert(k, v);
    }
    Ok(doc)
}

pub fn open_pages09_dir(
    dir: &Path,
    budget: &SecurityBudget,
) -> Result<Pages09Document, Legacy09Error> {
    budget.validate().map_err(Legacy09Error::Budget)?;
    let gz_path = dir.join("index.xml.gz");
    let xml_path = dir.join("index.xml");
    let raw_xml = if gz_path.is_file() {
        let gz = fs::read(&gz_path).map_err(|e| Legacy09Error::Io(e.to_string()))?;
        gunzip_bytes(&gz, budget).map_err(Legacy09Error::Gzip)?
    } else if xml_path.is_file() {
        fs::read(&xml_path).map_err(|e| Legacy09Error::Io(e.to_string()))?
    } else {
        return Err(Legacy09Error::MissingIndexXml);
    };
    let xml_str = std::str::from_utf8(&raw_xml).map_err(|_| Legacy09Error::InvalidUtf8Xml)?;
    let mut doc = parse_pages09_xml(xml_str, budget)?;

    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_file() {
                if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                    if fname != "index.xml" && fname != "index.xml.gz" {
                        if let Ok(data) = fs::read(&p) {
                            doc.media_assets.insert(fname.to_string(), data);
                        }
                    }
                }
            }
        }
    }
    let data_sub = dir.join("Data");
    if data_sub.is_dir() {
        if let Ok(rd) = fs::read_dir(&data_sub) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file() {
                    if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                        if let Ok(data) = fs::read(&p) {
                            doc.media_assets.insert(fname.to_string(), data);
                        }
                    }
                }
            }
        }
    }
    Ok(doc)
}

pub fn parse_pages09_xml(
    xml_src: &str,
    budget: &SecurityBudget,
) -> Result<Pages09Document, Legacy09Error> {
    budget.validate().map_err(Legacy09Error::Budget)?;
    let arena = XmlArena::parse(xml_src, budget).map_err(Legacy09Error::Xml)?;
    let root = arena.root;
    if !arena.is_element(root, "document") {
        return Err(Legacy09Error::NotPages09Document);
    }

    let page_layout_attr = arena
        .attr_bool(root, "page-layout")
        .or_else(|| arena.attr_bool(root, "has-body").map(|hb| !hb))
        .unwrap_or(false);
    let canvas_pages_attr = arena.attr_u32(root, "canvas-pages").unwrap_or(0);
    let facing_attr = arena.attr_bool(root, "facing-pages").unwrap_or(false);
    let inner_attr = arena.attr_f32(root, "inner-margin");
    let outer_attr = arena.attr_f32(root, "outer-margin");
    let gutter_attr = arena.attr_f32(root, "binding-gutter").unwrap_or(0.0);

    let mut doc = Pages09Document {
        version: arena
            .attr(root, "version")
            .unwrap_or("72007061400")
            .to_string(),
        page_layout_mode: page_layout_attr,
        canvas_page_count: canvas_pages_attr,
        facing_pages: facing_attr,
        facing_inner_margin_pt: inner_attr,
        facing_outer_margin_pt: outer_attr,
        binding_gutter_pt: gutter_attr,
        ..Pages09Document::default()
    };

    let mut z_counter = 1u32;

    for child in arena.children(root) {
        let local = match arena.element_names(child) {
            Some((_, l)) => l,
            None => continue,
        };
        match local {
            "publication-info" => parse_publication_info(&arena, child, &mut doc),
            "metadata" => parse_metadata(&arena, child, &mut doc.metadata),
            "slprint-info" | "print-info" => parse_print_info(&arena, child, &mut doc.print_info),
            "stylesheet" => parse_stylesheet(&arena, child, &mut doc, budget)?,
            "headers" => {
                parse_headers_or_footers_container(&arena, child, true, &mut doc, budget);
            }
            "footers" => {
                parse_headers_or_footers_container(&arena, child, false, &mut doc, budget);
            }
            "annotations" => {
                parse_annotations_container(&arena, child, &mut doc);
            }
            "drawables" => {
                parse_drawables_container(&arena, child, &mut doc, &mut z_counter, budget)?
            }
            "text-storage" => {
                let kind = arena.attr(child, "kind").unwrap_or("body");
                if kind == "body" {
                    parse_body_text_storage(&arena, child, &mut doc, &mut z_counter, budget)?;
                }
            }
            _ => {}
        }
    }

    Ok(doc)
}

fn parse_publication_info(arena: &XmlArena, node: NodeId, doc: &mut Pages09Document) {
    let meta = &mut doc.metadata;
    for c in arena.children(node) {
        if arena.is_element(c, "SLCreationDateProperty") {
            if let Some(d) = arena.first_child_element(c, "date") {
                if let Some(v) = arena.attr(d, "val") {
                    meta.creation_date = v.to_string();
                }
            }
        } else if arena.is_element(c, "SLLastModifiedDateProperty") {
            if let Some(d) = arena.first_child_element(c, "date") {
                if let Some(v) = arena.attr(d, "val") {
                    meta.modified_date = v.to_string();
                }
            }
        } else if arena.is_element(c, "SFWPAnnotationsVisibleProperty") {
            if let Some(n) = extract_prop_number(arena, c) {
                doc.annotations_visible = n != 0.0;
            }
        }
    }
}

fn parse_metadata(arena: &XmlArena, node: NodeId, meta: &mut Pages09Metadata) {
    for c in arena.children(node) {
        let local = match arena.element_names(c) {
            Some((_, l)) => l,
            None => continue,
        };
        let val = extract_metadata_string(arena, c);
        if val.is_empty() {
            continue;
        }
        match local {
            "title" => meta.title = val,
            "authors" | "author" => meta.author = val,
            "keywords" => meta.keywords = val,
            "comment" => meta.comment = val,
            "copyright" => meta.copyright = val,
            _ => {}
        }
    }
}

fn extract_metadata_string(arena: &XmlArena, node: NodeId) -> String {
    for c in arena.children(node) {
        if let Some(v) = arena.attr(c, "string") {
            if !v.is_empty() {
                return v.to_string();
            }
        }
        for gc in arena.children(c) {
            if let Some(v) = arena.attr(gc, "string") {
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
    }
    arena.collect_text_deep(node).trim().to_string()
}

fn parse_print_info(arena: &XmlArena, node: NodeId, pi: &mut Pages09PrintInfo) {
    if let Some(w) = arena.attr_f32(node, "page-width") {
        if w > 36.0 {
            pi.page_width_pt = w;
        }
    }
    if let Some(h) = arena.attr_f32(node, "page-height") {
        if h > 36.0 {
            pi.page_height_pt = h;
        }
    }
    if let Some(sc) = arena.attr_f32(node, "page-scale") {
        if sc > 0.05 {
            pi.page_scale = sc;
        }
    }
    for c in arena.children(node) {
        if arena.is_element(c, "page-margins") {
            if let Some(t) = arena.attr_f32(c, "top") {
                pi.top_margin_pt = t;
            }
            if let Some(b) = arena.attr_f32(c, "bottom") {
                pi.bottom_margin_pt = b;
            }
            if let Some(l) = arena.attr_f32(c, "left") {
                pi.left_margin_pt = l;
            }
            if let Some(r) = arena.attr_f32(c, "right") {
                pi.right_margin_pt = r;
            }
            if let Some(hdr) = arena.attr_f32(c, "header") {
                pi.header_margin_pt = hdr;
            }
            if let Some(ftr) = arena.attr_f32(c, "footer") {
                pi.footer_margin_pt = ftr;
            }
        }
    }
}

fn map_pages09_page_number_format(fmt: &str) -> PageNumberFormat {
    match fmt.trim().to_ascii_lowercase().as_str() {
        "lower-alpha" | "alpha-lower" => PageNumberFormat::AlphaLower,
        "upper-alpha" | "alpha-upper" => PageNumberFormat::AlphaUpper,
        "lower-roman" | "roman-lower" => PageNumberFormat::RomanLower,
        "upper-roman" | "roman-upper" => PageNumberFormat::RomanUpper,
        _ => PageNumberFormat::Arabic,
    }
}

fn collect_hf_slot_tokens(
    arena: &XmlArena,
    node: NodeId,
    parts: &mut Vec<String>,
    detected_fmt: &mut Option<PageNumberFormat>,
) {
    for c in arena.children(node) {
        match &arena.node(c).kind {
            XmlNodeKind::Text(t) => {
                let cleaned = t.replace(['\r', '\n'], "");
                if let Some(cur) = parts.last_mut() {
                    cur.push_str(&cleaned);
                }
            }
            XmlNodeKind::Element { local, .. } => match local.as_str() {
                "tab" => {
                    parts.push(String::new());
                }
                "page-number" => {
                    if let Some(fmt_attr) = arena.attr(c, "format") {
                        *detected_fmt = Some(map_pages09_page_number_format(fmt_attr));
                    }
                    if let Some(cur) = parts.last_mut() {
                        cur.push_str("{page}");
                    }
                }
                "page-count" => {
                    if let Some(cur) = parts.last_mut() {
                        cur.push_str("{pages}");
                    }
                }
                "br" | "lnbr" => {
                    if let Some(cur) = parts.last_mut() {
                        if !cur.is_empty() && !cur.ends_with(' ') {
                            cur.push(' ');
                        }
                    }
                }
                _ => collect_hf_slot_tokens(arena, c, parts, detected_fmt),
            },
        }
    }
}

fn parse_single_hf_triad(
    arena: &XmlArena,
    hf_node: NodeId,
    detected_fmt: &mut Option<PageNumberFormat>,
) -> HeaderFooterTriad {
    let mut parts = vec![String::new()];
    collect_hf_slot_tokens(arena, hf_node, &mut parts, detected_fmt);
    let trimmed: Vec<String> = parts.into_iter().map(|s| s.trim().to_string()).collect();
    let has_any = trimmed.iter().any(|s| !s.is_empty());
    if !has_any {
        return HeaderFooterTriad::default();
    }
    let make_slot = |tmpl: &str| HeaderFooterSlotSpec {
        template: tmpl.to_string(),
        font_family: "Helvetica".to_string(),
        font_size_pt: 10.0,
        bold: false,
        italic: false,
        color: RgbaColor {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        },
    };
    let (left, center, right) = match trimmed.len() {
        0 => (String::new(), String::new(), String::new()),
        1 => (trimmed[0].clone(), String::new(), String::new()),
        2 => (trimmed[0].clone(), String::new(), trimmed[1].clone()),
        _ => (trimmed[0].clone(), trimmed[1].clone(), trimmed[2].clone()),
    };
    HeaderFooterTriad {
        left: make_slot(&left),
        center: make_slot(&center),
        right: make_slot(&right),
        rule_thickness_pt: 0.0,
        ..HeaderFooterTriad::default()
    }
}

fn extract_first_right_tabstop_pt(
    arena: &XmlArena,
    style_node: NodeId,
    budget: &SecurityBudget,
) -> Option<f32> {
    let pm = arena.first_child_element(style_node, "property-map")?;
    let tabs_prop = arena.first_child_element(pm, "tabs")?;
    for c in arena.children(tabs_prop) {
        let resolved = arena.resolve_ref_node(c, budget).ok()?;
        if arena.is_element(resolved, "tabs") {
            for ts in arena.children(resolved) {
                if arena.is_element(ts, "tabstop") {
                    let align = arena.attr(ts, "align").unwrap_or("left");
                    if align.eq_ignore_ascii_case("right") {
                        if let Some(pos) = arena.attr_f32(ts, "pos") {
                            if pos.is_finite() && pos > 36.0 {
                                return Some(pos);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn find_hf_para_right_tabstop(
    arena: &XmlArena,
    hf_node: NodeId,
    budget: &SecurityBudget,
) -> Option<f32> {
    let mut stack = vec![hf_node];
    let mut visited = 0usize;
    while let Some(cur) = stack.pop() {
        visited += 1;
        if visited > 512 {
            break;
        }
        if arena.is_element(cur, "p") {
            if let Some(style_key) = arena.attr(cur, "style") {
                if let Some(mut st_node) = arena.lookup_id(style_key) {
                    for _ in 0..6 {
                        if let Some(pos) = extract_first_right_tabstop_pt(arena, st_node, budget) {
                            return Some(pos);
                        }
                        if let Some(pident) = arena.attr(st_node, "parent-ident") {
                            if let Some(pnode) = arena.lookup_id(pident) {
                                st_node = pnode;
                                continue;
                            }
                        }
                        break;
                    }
                }
            }
        }
        for ch in arena.children(cur) {
            stack.push(ch);
        }
    }
    None
}

fn parse_headers_or_footers_container(
    arena: &XmlArena,
    container: NodeId,
    is_header: bool,
    doc: &mut Pages09Document,
    budget: &SecurityBudget,
) {
    let mut detected_fmt: Option<PageNumberFormat> = None;
    for c in arena.children(container) {
        let local = match arena.element_names(c) {
            Some((_, l)) => l,
            None => continue,
        };
        if (is_header && local != "header") || (!is_header && local != "footer") {
            continue;
        }
        let triad = parse_single_hf_triad(arena, c, &mut detected_fmt);
        if triad.is_empty() {
            continue;
        }
        if doc.header_footer_master.right_tab_pt.is_none() {
            if let Some(rtab) = find_hf_para_right_tabstop(arena, c, budget) {
                doc.header_footer_master.right_tab_pt = Some(rtab);
            }
        }
        let name = arena.attr(c, "name").unwrap_or("").to_ascii_lowercase();
        let summary = triad.to_tab_delimited();
        if is_header {
            if name.contains("first") {
                doc.header_footer_master.first_header = triad;
            } else if name.contains("even") {
                doc.header_footer_master.even_header = triad;
            } else {
                doc.header_footer_master.odd_header = triad;
            }
            if doc.header_text.is_empty() {
                doc.header_text = summary;
            }
        } else {
            if name.contains("first") {
                doc.header_footer_master.first_footer = triad;
            } else if name.contains("even") {
                doc.header_footer_master.even_footer = triad;
            } else {
                doc.header_footer_master.odd_footer = triad;
            }
            if doc.footer_text.is_empty() {
                doc.footer_text = summary;
            }
        }
    }
    if let Some(fmt) = detected_fmt {
        doc.header_footer_master.page_number_format = fmt;
    }
}

pub(crate) fn parse_annotations_container(
    arena: &XmlArena,
    container: NodeId,
    doc: &mut Pages09Document,
) {
    for c in arena.children(container) {
        if !arena.is_element(c, "annotation") {
            continue;
        }
        let target_id = arena.attr(c, "target").unwrap_or("").to_string();
        let author = arena.attr(c, "author").map(|s| s.to_string());
        let text = arena
            .collect_text_deep(c)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !target_id.is_empty() || !text.is_empty() {
            doc.annotations.push(Pages09Annotation {
                target_id,
                text,
                author,
            });
        }
    }
}

fn parse_stylesheet(
    arena: &XmlArena,
    ss_node: NodeId,
    doc: &mut Pages09Document,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    let mut stack = vec![ss_node];
    while let Some(cur) = stack.pop() {
        for child in arena.children(cur) {
            let local = match arena.element_names(child) {
                Some((_, l)) => l,
                None => continue,
            };
            match local {
                "paragraphstyle" | "paragraphstyle-ref" => {
                    let target = if local.ends_with("-ref") {
                        arena.resolve_ref_node(child, budget).unwrap_or(child)
                    } else {
                        child
                    };
                    if arena.is_element(target, "paragraphstyle") {
                        let ps = parse_para_style(arena, target, budget);
                        if !ps.id.is_empty() {
                            doc.para_styles.entry(ps.id.clone()).or_insert(ps);
                        }
                    }
                }
                "characterstyle" | "characterstyle-ref" => {
                    let target = if local.ends_with("-ref") {
                        arena.resolve_ref_node(child, budget).unwrap_or(child)
                    } else {
                        child
                    };
                    if arena.is_element(target, "characterstyle") {
                        let cs = parse_char_style(arena, target, budget);
                        if !cs.id.is_empty() {
                            doc.char_styles.entry(cs.id.clone()).or_insert(cs);
                        }
                    }
                }
                "layoutstyle" | "layoutstyle-ref" => {
                    let target = if local.ends_with("-ref") {
                        arena.resolve_ref_node(child, budget).unwrap_or(child)
                    } else {
                        child
                    };
                    if arena.is_element(target, "layoutstyle") {
                        let ls = parse_layout_style(arena, target);
                        if !ls.id.is_empty() {
                            doc.layout_styles.entry(ls.id.clone()).or_insert(ls);
                        }
                    }
                }
                "liststyle" | "liststyle-ref" => {
                    let target = if local.ends_with("-ref") {
                        arena.resolve_ref_node(child, budget).unwrap_or(child)
                    } else {
                        child
                    };
                    if arena.is_element(target, "liststyle") {
                        let lst = parse_list_style(arena, target);
                        if !lst.id.is_empty() {
                            doc.list_styles.entry(lst.id.clone()).or_insert(lst);
                        }
                    }
                }
                "graphic-style" | "graphic-style-ref" => {
                    let target = if local.ends_with("-ref") {
                        arena.resolve_ref_node(child, budget).unwrap_or(child)
                    } else {
                        child
                    };
                    if arena.is_element(target, "graphic-style") {
                        let gs = parse_graphic_style(arena, target, budget)?;
                        if !gs.id.is_empty() {
                            doc.graphic_styles.entry(gs.id.clone()).or_insert(gs);
                        }
                    }
                }
                _ => {}
            }
            stack.push(child);
        }
    }
    Ok(())
}

pub(crate) fn extract_prop_number(arena: &XmlArena, prop_node: NodeId) -> Option<f32> {
    if let Some(v) = arena.attr_f32(prop_node, "number") {
        return Some(v);
    }
    for c in arena.children(prop_node) {
        if let Some(v) = arena.attr_f32(c, "number") {
            return Some(v);
        }
        if let Some(v) = arena.attr_f32(c, "val") {
            return Some(v);
        }
    }
    None
}

pub(crate) fn extract_prop_string(arena: &XmlArena, prop_node: NodeId) -> Option<String> {
    for c in arena.children(prop_node) {
        if let Some(s) = arena.attr(c, "val") {
            return Some(s.to_string());
        }
        if let Some(s) = arena.attr(c, "string") {
            return Some(s.to_string());
        }
    }
    let t = arena.collect_text_deep(prop_node).trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

pub(crate) fn collect_style_parent_chain(
    arena: &XmlArena,
    start_node: NodeId,
    budget: &SecurityBudget,
) -> Vec<NodeId> {
    let max_hops = budget.max_idref_hops().clamp(1, 16);
    let mut chain = Vec::new();
    let mut cur = Some(start_node);
    while let Some(nid) = cur {
        if chain.len() >= max_hops || chain.contains(&nid) {
            break;
        }
        let resolved = arena.resolve_ref_node(nid, budget).unwrap_or(nid);
        if chain.contains(&resolved) {
            break;
        }
        chain.push(resolved);
        cur = arena
            .attr(resolved, "parent-ident")
            .and_then(|pident| arena.lookup_id(pident));
    }
    chain.reverse();
    chain
}

pub(crate) fn extract_prop_color(
    arena: &XmlArena,
    prop_node: NodeId,
    budget: &SecurityBudget,
) -> Option<RgbaColor> {
    let prop_res = arena
        .resolve_ref_node(prop_node, budget)
        .unwrap_or(prop_node);
    if arena.is_element(prop_res, "color") {
        return decode_sfa_color(arena, prop_res);
    }
    for c in arena.children(prop_res) {
        let rc = arena.resolve_ref_node(c, budget).unwrap_or(c);
        if arena.is_element(rc, "color") {
            if let Some(col) = decode_sfa_color(arena, rc) {
                return Some(col);
            }
        }
        if arena.is_element(rc, "angle-gradient") {
            if let Some(stops) = arena.first_child_element(rc, "stops") {
                if let Some(st0) = arena.first_child_element(stops, "gradient-stop") {
                    if let Some(col_node) = arena.first_child_element(st0, "color") {
                        return decode_sfa_color(arena, col_node);
                    }
                }
            }
        }
    }
    None
}

/// Converts a Generic RGB (gamma 1.8) normalized channel to an sRGB byte.
fn generic_rgb_gamma18_to_srgb_u8(v: f32) -> u8 {
    let clamped = v.clamp(0.0, 1.0);
    if clamped <= 0.0 {
        return 0;
    }
    if clamped >= 1.0 {
        return 255;
    }
    let linear = clamped.powf(1.8);
    let srgb = if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (srgb.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn decode_sfa_color(arena: &XmlArena, color_node: NodeId) -> Option<RgbaColor> {
    let is_calibrated = arena
        .attr(color_node, "type")
        .is_some_and(|t| t.contains("calibrated-rgb") || t.contains("calibrated-white"));
    let to_u8 = |v: f32| -> u8 {
        if is_calibrated {
            generic_rgb_gamma18_to_srgb_u8(v)
        } else {
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        }
    };
    let alpha_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
    let a = arena.attr_f32(color_node, "a").unwrap_or(1.0);
    if let Some(w) = arena.attr_f32(color_node, "w") {
        let gray = to_u8(w);
        return Some(RgbaColor {
            r: gray,
            g: gray,
            b: gray,
            a: alpha_u8(a),
        });
    }
    let r = arena.attr_f32(color_node, "r")?;
    let g = arena.attr_f32(color_node, "g").unwrap_or(0.0);
    let b = arena.attr_f32(color_node, "b").unwrap_or(0.0);
    Some(RgbaColor {
        r: to_u8(r),
        g: to_u8(g),
        b: to_u8(b),
        a: alpha_u8(a),
    })
}

fn parse_para_style(arena: &XmlArena, node: NodeId, budget: &SecurityBudget) -> Pages09ParaStyle {
    let id = arena
        .attr(node, "ID")
        .or_else(|| arena.attr(node, "ident"))
        .unwrap_or("")
        .to_string();
    let ident = arena.attr(node, "ident").unwrap_or(&id).to_string();
    let name = arena.attr(node, "name").unwrap_or("").to_string();
    let parent_ident = arena.attr(node, "parent-ident").map(|s| s.to_string());

    let mut ps = Pages09ParaStyle {
        id,
        ident: ident.clone(),
        name: name.clone(),
        parent_ident,
        ..Pages09ParaStyle::default()
    };

    let lower_name = name.to_ascii_lowercase();
    let lower_ident = ident.to_ascii_lowercase();
    if lower_name.contains("heading 1")
        || lower_name.contains("title")
        || lower_name == "제목 1"
        || lower_name == "제목"
        || lower_ident.contains("heading-1")
    {
        ps.outline_level = Some(1);
    } else if lower_name.contains("heading 2")
        || lower_name == "제목 2"
        || lower_ident.contains("heading-2")
    {
        ps.outline_level = Some(2);
    } else if lower_name.contains("heading 3")
        || lower_name == "제목 3"
        || lower_ident.contains("heading-3")
    {
        ps.outline_level = Some(3);
    }
    if lower_ident.contains("callout") || lower_name.contains("callout") {
        ps.is_callout = true;
    }

    if let Some(pm) = arena.first_child_element(node, "property-map") {
        for prop in arena.children(pm) {
            let plocal = match arena.element_names(prop) {
                Some((_, l)) => l,
                None => continue,
            };
            match plocal {
                "fontName" => ps.font_name = extract_prop_string(arena, prop),
                "fontSize" => ps.font_size_pt = extract_prop_number(arena, prop),
                "fontColor" => ps.font_color = extract_prop_color(arena, prop, budget),
                "lineSpacing" => {
                    for lc in arena.children(prop) {
                        if arena.is_element(lc, "linespacing") {
                            let mode = arena.attr(lc, "mode").unwrap_or("relative");
                            if mode == "relative" {
                                if let Some(amt) = arena.attr_f32(lc, "amt") {
                                    if amt > 0.25 && amt < 6.0 {
                                        ps.line_spacing = Some(amt);
                                    }
                                }
                            }
                        }
                    }
                }
                "bold" => ps.bold = extract_prop_number(arena, prop).map(|v| v != 0.0),
                "italic" => ps.italic = extract_prop_number(arena, prop).map(|v| v != 0.0),
                "underline" => ps.underline = extract_prop_number(arena, prop).map(|v| v != 0.0),
                "alignment" => {
                    if let Some(n) = extract_prop_number(arena, prop) {
                        ps.alignment = Some(TextAlignment::from_u64(n.max(0.0) as u64));
                    }
                }
                "spaceBefore" => ps.space_before_pt = extract_prop_number(arena, prop),
                "spaceAfter" => ps.space_after_pt = extract_prop_number(arena, prop),
                "firstLineIndent" => ps.first_line_indent_pt = extract_prop_number(arena, prop),
                "leftIndent" => ps.left_indent_pt = extract_prop_number(arena, prop),
                "keepWithNext" => {
                    ps.keep_with_next = extract_prop_number(arena, prop).unwrap_or(0.0) != 0.0;
                }
                "pageBreakBefore" => {
                    ps.page_break_before = extract_prop_number(arena, prop).unwrap_or(0.0) != 0.0;
                }
                "outlineLevel" => {
                    if let Some(v) = extract_prop_number(arena, prop) {
                        let lv = v as u8;
                        if (1..=6).contains(&lv) {
                            ps.outline_level = Some(lv);
                        }
                    }
                }
                "paragraphFill" => {
                    if extract_prop_color(arena, prop, budget).is_some() {
                        ps.is_callout = true;
                    }
                }
                "listStyle" => {
                    for lc in arena.children(prop) {
                        if let Some(r) = arena.attr(lc, "IDREF").or_else(|| arena.attr(lc, "ID")) {
                            ps.list_style_ref = Some(r.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    ps
}

fn parse_char_style(arena: &XmlArena, node: NodeId, budget: &SecurityBudget) -> Pages09CharStyle {
    let id = arena
        .attr(node, "ID")
        .or_else(|| arena.attr(node, "ident"))
        .unwrap_or("")
        .to_string();
    let ident = arena.attr(node, "ident").unwrap_or(&id).to_string();
    let name = arena.attr(node, "name").unwrap_or("").to_string();

    let mut cs = Pages09CharStyle {
        id,
        ident,
        name,
        ..Pages09CharStyle::default()
    };

    for st_node in collect_style_parent_chain(arena, node, budget) {
        if let Some(pm) = arena.first_child_element(st_node, "property-map") {
            for prop in arena.children(pm) {
                let plocal = match arena.element_names(prop) {
                    Some((_, l)) => l,
                    None => continue,
                };
                match plocal {
                    "bold" => {
                        if let Some(v) = extract_prop_number(arena, prop) {
                            cs.bold = v != 0.0;
                        }
                    }
                    "italic" => {
                        if let Some(v) = extract_prop_number(arena, prop) {
                            cs.italic = v != 0.0;
                        }
                    }
                    "underline" => {
                        if let Some(v) = extract_prop_number(arena, prop) {
                            cs.underline = v != 0.0;
                        }
                    }
                    "strikethru" | "word_strikethrough" => {
                        if let Some(v) = extract_prop_number(arena, prop) {
                            cs.strikethru = v != 0.0;
                        }
                    }
                    "superscript" => {
                        if let Some(v) = extract_prop_number(arena, prop) {
                            cs.superscript = (v.round() as i32) == 1;
                        }
                    }
                    "fontName" => {
                        if let Some(f) = extract_prop_string(arena, prop) {
                            cs.font_name = Some(f);
                        }
                    }
                    "fontSize" => {
                        if let Some(sz) = extract_prop_number(arena, prop) {
                            cs.font_size_pt = Some(sz);
                        }
                    }
                    "fontColor" => {
                        if let Some(c) = extract_prop_color(arena, prop, budget) {
                            cs.color = Some(c);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    cs
}

fn parse_layout_style(arena: &XmlArena, node: NodeId) -> Pages09LayoutStyle {
    let id = arena
        .attr(node, "ID")
        .or_else(|| arena.attr(node, "ident"))
        .unwrap_or("")
        .to_string();
    let ident = arena.attr(node, "ident").unwrap_or(&id).to_string();
    let parent_ident = arena.attr(node, "parent-ident").map(|s| s.to_string());

    let mut ls = Pages09LayoutStyle {
        id,
        ident,
        parent_ident,
        ..Pages09LayoutStyle::default()
    };

    if let Some(pm) = arena.first_child_element(node, "property-map") {
        for prop in arena.children(pm) {
            let plocal = match arena.element_names(prop) {
                Some((_, l)) => l,
                None => continue,
            };
            match plocal {
                "columns" => {
                    for cnode in arena.children(prop) {
                        if arena.is_element(cnode, "columns") {
                            let eq = arena.attr_bool(cnode, "equal-columns").unwrap_or(true);
                            if eq {
                                let count = arena
                                    .attr_u32(cnode, "number-of-columns")
                                    .or_else(|| arena.attr_u32(cnode, "count"))
                                    .unwrap_or(1)
                                    .max(1);
                                let gap = arena
                                    .attr_f32(cnode, "equal-column-gap")
                                    .or_else(|| arena.attr_f32(cnode, "gap"))
                                    .unwrap_or(18.0);
                                ls.columns = ColumnLayoutSpec::equal(count, gap);
                            } else {
                                let mut widths = Vec::new();
                                let mut gaps = Vec::new();
                                for col_el in arena.children(cnode) {
                                    if arena.is_element(col_el, "column") {
                                        if let Some(w) = arena.attr_f32(col_el, "width") {
                                            widths.push(w);
                                        }
                                        if let Some(g) = arena.attr_f32(col_el, "spacing") {
                                            gaps.push(g);
                                        }
                                    }
                                }
                                if widths.len() >= 2 {
                                    if gaps.len() >= widths.len() {
                                        gaps.truncate(widths.len() - 1);
                                    }
                                    ls.columns = ColumnLayoutSpec::NonEqual {
                                        widths_pt: widths,
                                        gaps_pt: gaps,
                                    };
                                }
                            }
                        }
                    }
                }
                "columnRule" => {
                    ls.show_column_rule = extract_prop_number(arena, prop).unwrap_or(0.0) != 0.0;
                }
                "layoutContinuous" => {
                    ls.continuous = extract_prop_number(arena, prop).unwrap_or(1.0) != 0.0;
                }
                "verticalAlignment" => {
                    if let Some(v) = extract_prop_number(arena, prop) {
                        ls.vertical_align = match v as u32 {
                            1 => VerticalTextAlign::Middle,
                            2 => VerticalTextAlign::Bottom,
                            _ => VerticalTextAlign::Top,
                        };
                        ls.has_explicit_vertical_align = true;
                    } else if arena.children(prop).next().is_none() {
                        ls.vertical_align = VerticalTextAlign::Top;
                        ls.has_explicit_vertical_align = true;
                    }
                }
                "padding" => {
                    let children: Vec<NodeId> = arena.children(prop).collect();
                    if children.is_empty() {
                        ls.padding_pt = [0.0, 0.0, 0.0, 0.0];
                        ls.has_explicit_padding = true;
                    } else {
                        for pnode in children {
                            if arena.is_element(pnode, "null") {
                                ls.padding_pt = [0.0, 0.0, 0.0, 0.0];
                                ls.has_explicit_padding = true;
                                continue;
                            }
                            let l = arena.attr_f32(pnode, "left").unwrap_or(0.0);
                            let t = arena.attr_f32(pnode, "top").unwrap_or(0.0);
                            let r = arena.attr_f32(pnode, "right").unwrap_or(0.0);
                            let b = arena.attr_f32(pnode, "bottom").unwrap_or(0.0);
                            ls.padding_pt = [l, t, r, b];
                            ls.has_explicit_padding = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    ls
}

fn parse_list_style(arena: &XmlArena, node: NodeId) -> Pages09ListStyle {
    let id = arena
        .attr(node, "ID")
        .or_else(|| arena.attr(node, "ident"))
        .unwrap_or("")
        .to_string();
    let ident = arena.attr(node, "ident").unwrap_or(&id).to_string();
    let mut kind = ListKind::Bullet;
    if ident.to_ascii_lowercase().contains("number") {
        kind = ListKind::Numbered;
    }
    if let Some(pm) = arena.first_child_element(node, "property-map") {
        let deep = arena.collect_text_deep(pm);
        if deep.contains("number") || arena.first_child_element(pm, "listLabelTypes").is_some() {
            if let Some(lt) = arena.first_child_element(pm, "listLabelTypes") {
                for arr in arena.children(lt) {
                    for el in arena.children(arr) {
                        if let Some(t) = arena.attr(el, "type") {
                            if t.contains("number") || t.contains("decimal") {
                                kind = ListKind::Numbered;
                            } else if t.contains("none") {
                                kind = ListKind::None;
                            }
                        }
                    }
                }
            }
        }
    }
    Pages09ListStyle { id, ident, kind }
}

fn parse_graphic_style(
    arena: &XmlArena,
    node: NodeId,
    budget: &SecurityBudget,
) -> Result<Pages09GraphicStyle, Legacy09Error> {
    let resolved = arena
        .resolve_ref_node(node, budget)
        .map_err(Legacy09Error::Xml)?;
    let id = arena
        .attr(resolved, "ID")
        .or_else(|| arena.attr(resolved, "ident"))
        .unwrap_or("")
        .to_string();
    let ident = arena.attr(resolved, "ident").unwrap_or(&id).to_string();
    let parent_ident = arena.attr(resolved, "parent-ident").map(|s| s.to_string());

    let mut gs = Pages09GraphicStyle {
        id,
        ident,
        parent_ident,
        ..Pages09GraphicStyle::default()
    };

    if let Some(pm) = arena.first_child_element(resolved, "property-map") {
        for prop in arena.children(pm) {
            let plocal = match arena.element_names(prop) {
                Some((_, l)) => l,
                None => continue,
            };
            match plocal {
                "fill" => gs.fill_color = extract_prop_color(arena, prop, budget),
                "stroke" => {
                    for sc_raw in arena.children(prop) {
                        let sc = arena.resolve_ref_node(sc_raw, budget).unwrap_or(sc_raw);
                        if arena.is_element(sc, "stroke") {
                            let mut is_empty_pattern = false;
                            for pc_raw in arena.children(sc) {
                                let pc = arena.resolve_ref_node(pc_raw, budget).unwrap_or(pc_raw);
                                if arena.is_element(pc, "pattern")
                                    && arena.attr(pc, "type") == Some("empty")
                                {
                                    is_empty_pattern = true;
                                }
                            }
                            if is_empty_pattern {
                                gs.stroke_width_pt = 0.0;
                                gs.stroke_color = None;
                            } else {
                                let w = arena.attr_f32(sc, "width").unwrap_or(0.0);
                                gs.stroke_width_pt = w;
                                if w > 0.0 {
                                    gs.stroke_color = extract_prop_color(arena, sc, budget);
                                }
                            }
                        }
                    }
                }
                "tailLineEnd" => {
                    for tc_raw in arena.children(prop) {
                        let tc = arena.resolve_ref_node(tc_raw, budget).unwrap_or(tc_raw);
                        if arena.is_element(tc, "line-end") {
                            gs.has_tail_arrow = true;
                        }
                    }
                }
                "shadow" => {
                    for sh_raw in arena.children(prop) {
                        let sh = arena.resolve_ref_node(sh_raw, budget).unwrap_or(sh_raw);
                        if arena.is_element(sh, "shadow") {
                            let op = arena.attr_f32(sh, "opacity").unwrap_or(0.0);
                            if op > 0.01 {
                                gs.has_shadow = true;
                            }
                        }
                    }
                }
                "opacity" => {
                    if let Some(op) = extract_prop_number(arena, prop) {
                        gs.opacity = op.clamp(0.0, 1.0);
                    }
                }
                "external-text-wrap" | "externalTextWrap" => {
                    for wc_raw in arena.children(prop) {
                        let wc = arena.resolve_ref_node(wc_raw, budget).unwrap_or(wc_raw);
                        let floating_enabled =
                            arena.attr_bool(wc, "floating-wrap-enabled").unwrap_or(true);
                        let inline_wrap =
                            arena.attr_bool(wc, "inline-wrap-enabled").unwrap_or(true);
                        let margin = arena
                            .attr_f32(wc, "margin")
                            .filter(|v| v.is_finite())
                            .unwrap_or(10.0)
                            .max(0.0);
                        let wrap_type = arena
                            .attr(wc, "floating-wrap-type")
                            .or_else(|| arena.attr(wc, "type"))
                            .unwrap_or("around");
                        let wrap_style = arena.attr(wc, "wrap-style").unwrap_or("regular");
                        if !floating_enabled || !inline_wrap || wrap_type == "none" {
                            gs.wrap_mode = TextWrapMode::NoneOverlay;
                        } else if wrap_type == "neither" || wrap_type == "above-below" {
                            gs.wrap_mode = TextWrapMode::AboveAndBelow { margin_pt: margin };
                        } else if wrap_style == "tight" {
                            gs.wrap_mode = TextWrapMode::AroundContour { margin_pt: margin };
                        } else {
                            gs.wrap_mode = TextWrapMode::AroundBoundingBox { margin_pt: margin };
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(gs)
}

fn parse_drawables_container(
    arena: &XmlArena,
    drawables_node: NodeId,
    doc: &mut Pages09Document,
    z_counter: &mut u32,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    let mut has_zero_page = false;
    let mut has_any_page_group = false;
    for group in arena.children(drawables_node) {
        if arena.is_element(group, "page-group") {
            has_any_page_group = true;
            if arena.attr_u32(group, "page") == Some(0) {
                has_zero_page = true;
            }
        }
    }
    let one_based_pages = has_any_page_group && !has_zero_page;

    let parse_drawable_child = |dnode: NodeId,
                                page_idx: u32,
                                doc: &mut Pages09Document,
                                z_counter: &mut u32|
     -> Result<(), Legacy09Error> {
        let resolved = arena
            .resolve_ref_node(dnode, budget)
            .map_err(Legacy09Error::Xml)?;
        let clocal = match arena.element_names(resolved) {
            Some((_, l)) => l,
            None => return Ok(()),
        };
        match clocal {
            "drawable-shape" | "shape" => {
                if let Some(sh) =
                    parse_single_drawable_shape(arena, resolved, page_idx, None, z_counter, budget)?
                {
                    doc.floating_shapes.push(sh);
                }
            }
            "chart-info" => {
                if let Some(ch) =
                    parse_chart_info_node(arena, resolved, "", Some(page_idx), z_counter, budget)?
                {
                    doc.floating_charts.push(ch);
                }
            }
            "tabular-info" | "tabular-model" => {
                let tid = arena.attr(resolved, "ID").unwrap_or("SLFloatingTable");
                if let Some(mut tbl) = parse_tabular_attachment(arena, resolved, tid, budget)? {
                    let (_, gx, gy) = tbl.floating_pos_pt.unwrap_or((page_idx, 72.0, 72.0));
                    tbl.floating_pos_pt = Some((page_idx, gx, gy));
                    doc.floating_tables.push(tbl);
                }
            }
            "media" | "image" => {
                let mid = arena.attr(resolved, "ID").unwrap_or("SLFloatingMedia");
                if let Some(mut img) = parse_image_attachment(arena, resolved, mid, budget)? {
                    let (_, gx, gy) = img.floating_pos_pt.unwrap_or((page_idx, 72.0, 72.0));
                    img.floating_pos_pt = Some((page_idx, gx, gy));
                    doc.floating_images.push(img);
                }
            }
            _ => {}
        }
        Ok(())
    };

    for group in arena.children(drawables_node) {
        let local = match arena.element_names(group) {
            Some((_, l)) => l,
            None => continue,
        };
        if local == "page-group" {
            let raw_page = arena.attr_u32(group, "page").unwrap_or(0);
            let page_idx = if one_based_pages {
                raw_page.saturating_sub(1)
            } else {
                raw_page
            };
            for dnode in arena.children(group) {
                parse_drawable_child(dnode, page_idx, doc, z_counter)?;
            }
        } else {
            parse_drawable_child(group, 0, doc, z_counter)?;
        }
    }
    Ok(())
}

pub(crate) fn parse_single_drawable_shape(
    arena: &XmlArena,
    dnode: NodeId,
    page_index: u32,
    text_anchor_att: Option<String>,
    z_counter: &mut u32,
    budget: &SecurityBudget,
) -> Result<Option<Pages09FloatingShape>, Legacy09Error> {
    let resolved = arena
        .resolve_ref_node(dnode, budget)
        .map_err(Legacy09Error::Xml)?;
    let local = match arena.element_names(resolved) {
        Some((_, l)) => l,
        None => return Ok(None),
    };
    if local != "drawable-shape" && local != "shape" {
        return Ok(None);
    }

    let id = arena
        .attr(resolved, "ID")
        .unwrap_or("SLShapeInfo-0")
        .to_string();
    let mut x_pt = 72.0f32;
    let mut y_pt = 72.0f32;
    let mut width_pt = 160.0f32;
    let mut height_pt = 80.0f32;
    let mut angle_deg = 0.0f32;

    if let Some(geom) = arena.first_child_element(resolved, "geometry") {
        angle_deg = arena.attr_f32(geom, "angle").unwrap_or(0.0);
        if let Some(sz) = arena
            .first_child_element(geom, "size")
            .or_else(|| arena.first_child_element(geom, "naturalSize"))
        {
            width_pt = arena.attr_f32(sz, "w").unwrap_or(width_pt);
            height_pt = arena.attr_f32(sz, "h").unwrap_or(height_pt);
        }
        if let Some(pos) = arena.first_child_element(geom, "position") {
            x_pt = arena.attr_f32(pos, "x").unwrap_or(x_pt);
            y_pt = arena.attr_f32(pos, "y").unwrap_or(y_pt);
        }
    }

    let mut graphic_style_ref = None;
    if let Some(st) = arena.first_child_element(resolved, "style") {
        for sc in arena.children(st) {
            if let Some(r) = arena.attr(sc, "IDREF").or_else(|| arena.attr(sc, "ID")) {
                graphic_style_ref = Some(r.to_string());
            }
        }
    }

    let mut bezier_path = None;
    let mut corner_radius_pt = 0.0f32;
    if let Some(pnode) = arena.first_child_element(resolved, "path") {
        for pc in arena.children(pnode) {
            if let Some(r) = arena
                .attr_f32(pc, "point-radius")
                .or_else(|| arena.attr_f32(pc, "radius"))
            {
                corner_radius_pt = r;
            }
            if let Some(bz) = arena.first_child_element(pc, "bezier") {
                bezier_path = arena.attr(bz, "path").map(|s| s.to_string());
            }
        }
    }

    let mut layout_style_ref = None;
    let mut paragraphs = Vec::new();
    if let Some(tnode) = arena.first_child_element(resolved, "text") {
        layout_style_ref = arena.attr(tnode, "layoutstyle").map(|s| s.to_string());
        if let Some(ts) = arena.first_child_element(tnode, "text-storage") {
            if let Some(tb) = arena.first_child_element(ts, "text-body") {
                for lnode in arena.children(tb) {
                    if arena.is_element(lnode, "section") {
                        for snode in arena.children(lnode) {
                            if arena.is_element(snode, "layout") {
                                if layout_style_ref.is_none() {
                                    layout_style_ref =
                                        arena.attr(snode, "style").map(|s| s.to_string());
                                }
                                for pnode in arena.children(snode) {
                                    if arena.is_element(pnode, "p") {
                                        paragraphs.push(parse_paragraph(arena, pnode));
                                    }
                                }
                            } else if arena.is_element(snode, "p") {
                                paragraphs.push(parse_paragraph(arena, snode));
                            }
                        }
                    } else if arena.is_element(lnode, "layout") {
                        if layout_style_ref.is_none() {
                            layout_style_ref = arena.attr(lnode, "style").map(|s| s.to_string());
                        }
                        for pnode in arena.children(lnode) {
                            if arena.is_element(pnode, "p") {
                                paragraphs.push(parse_paragraph(arena, pnode));
                            }
                        }
                    } else if arena.is_element(lnode, "p") {
                        paragraphs.push(parse_paragraph(arena, lnode));
                    }
                }
            }
        }
    }

    let linked_thread_id = arena.attr_u32(resolved, "text-thread-id");
    let linked_order_in_thread = arena.attr_u32(resolved, "order-in-thread");
    let max_attachment_scale_x = arena.attr_f32(resolved, "max-attachment-scale-x");
    let max_attachment_scale_y = arena.attr_f32(resolved, "max-attachment-scale-y");

    let z = *z_counter;
    *z_counter += 1;

    Ok(Some(Pages09FloatingShape {
        id,
        page_index,
        x_pt,
        y_pt,
        width_pt,
        height_pt,
        angle_deg,
        corner_radius_pt,
        bezier_path,
        graphic_style_ref,
        layout_style_ref,
        paragraphs,
        z_order: z,
        text_anchored_attachment_id: text_anchor_att,
        linked_thread_id,
        linked_order_in_thread,
        max_attachment_scale_x,
        max_attachment_scale_y,
    }))
}
