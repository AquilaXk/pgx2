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
    Pages09ParaStyle, Pages09Paragraph, Pages09PrintInfo, Pages09Section, Pages09SectionStyle,
    Pages09TabStop, Pages09Table,
};

use crate::gzip::gunzip_bytes;
use crate::xml_arena::{NodeId, XmlArena, XmlNodeKind, XmlParseError};
use crate::Legacy09Error;
use pgx2_container::read_zip_entries_with_budget;
use pgx2_contracts::SecurityBudget;
use pgx2_model::{
    ColumnLayoutSpec, HeaderFooterSlotSpec, HeaderFooterTriad, LineSpacingMode, ListKind,
    PageNumberFormat, RgbaColor, SectionStartKind, TabStopAlignment, TextAlignment,
    TextCapitalization, TextWrapMode, VerticalTextAlign,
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
            "section-prototypes" => parse_section_prototypes(&arena, child, &mut doc, budget)?,
            "stylesheet" => parse_stylesheet(&arena, child, &mut doc, budget, true)?,
            "headers" => {
                parse_headers_or_footers_container(&arena, child, true, &mut doc, budget, true);
            }
            "footers" => {
                parse_headers_or_footers_container(&arena, child, false, &mut doc, budget, true);
            }
            "annotations" => {
                parse_annotations_container(&arena, child, &mut doc);
            }
            "masters-group" | "master-groups" => {
                parse_master_groups_container(&arena, child, &mut doc, &mut z_counter, budget)?;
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
    overwrite: bool,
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
        let mut entry_fmt: Option<PageNumberFormat> = None;
        let triad = parse_single_hf_triad(arena, c, &mut entry_fmt);
        if let Some(fmt) = entry_fmt {
            detected_fmt = Some(fmt);
        }
        let raw_name = arena.attr(c, "name").unwrap_or("");
        if !raw_name.is_empty() {
            if let Some(fmt) = entry_fmt {
                if overwrite {
                    doc.named_hf_number_formats
                        .insert(raw_name.to_string(), fmt);
                } else {
                    doc.named_hf_number_formats
                        .entry(raw_name.to_string())
                        .or_insert(fmt);
                }
            }
        }
        if triad.is_empty() {
            continue;
        }
        if !raw_name.is_empty() {
            let target_map = if is_header {
                &mut doc.named_headers
            } else {
                &mut doc.named_footers
            };
            if overwrite {
                target_map.insert(raw_name.to_string(), triad.clone());
            } else {
                target_map
                    .entry(raw_name.to_string())
                    .or_insert_with(|| triad.clone());
            }
        }
        if doc.header_footer_master.right_tab_pt.is_none() {
            if let Some(rtab) = find_hf_para_right_tabstop(arena, c, budget) {
                doc.header_footer_master.right_tab_pt = Some(rtab);
            }
        }
        let name = raw_name.to_ascii_lowercase();
        let summary = triad.to_tab_delimited();
        if is_header {
            if name.contains("first") {
                if overwrite || doc.header_footer_master.first_header.is_empty() {
                    doc.header_footer_master.first_header = triad;
                }
            } else if name.contains("even") {
                if overwrite || doc.header_footer_master.even_header.is_empty() {
                    doc.header_footer_master.even_header = triad;
                }
            } else if overwrite || doc.header_footer_master.odd_header.is_empty() {
                doc.header_footer_master.odd_header = triad;
            }
            if doc.header_text.is_empty() {
                doc.header_text = summary;
            }
        } else {
            if name.contains("first") {
                if overwrite || doc.header_footer_master.first_footer.is_empty() {
                    doc.header_footer_master.first_footer = triad;
                }
            } else if name.contains("even") {
                if overwrite || doc.header_footer_master.even_footer.is_empty() {
                    doc.header_footer_master.even_footer = triad;
                }
            } else if overwrite || doc.header_footer_master.odd_footer.is_empty() {
                doc.header_footer_master.odd_footer = triad;
            }
            if doc.footer_text.is_empty() {
                doc.footer_text = summary;
            }
        }
    }
    if let Some(fmt) = detected_fmt {
        if overwrite || doc.header_footer_master.page_number_format == PageNumberFormat::Arabic {
            doc.header_footer_master.page_number_format = fmt;
        }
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

fn parse_section_prototypes(
    arena: &XmlArena,
    container: NodeId,
    doc: &mut Pages09Document,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    let mut visited = 0usize;
    for child in arena.children(container) {
        visited += 1;
        budget
            .check_xml_nodes(visited)
            .map_err(Legacy09Error::Budget)?;
        let local = match arena.element_names(child) {
            Some((_, l)) => l,
            None => continue,
        };
        match local {
            "prototype" => {
                for pchild in arena.children(child) {
                    visited += 1;
                    budget
                        .check_xml_nodes(visited)
                        .map_err(Legacy09Error::Budget)?;
                    if arena.is_element(pchild, "stylesheet") {
                        parse_stylesheet(arena, pchild, doc, budget, false)?;
                    }
                }
            }
            "stylesheet" => {
                parse_stylesheet(arena, child, doc, budget, false)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn collect_stylesheet_ident_index(
    arena: &XmlArena,
    ss_node: NodeId,
    budget: &SecurityBudget,
) -> Result<BTreeMap<String, NodeId>, Legacy09Error> {
    let mut index = BTreeMap::new();
    let mut stack = vec![ss_node];
    let mut visited = 0usize;
    while let Some(cur) = stack.pop() {
        for child in arena.children(cur) {
            visited += 1;
            budget
                .check_xml_nodes(visited)
                .map_err(Legacy09Error::Budget)?;
            if let Some(id_val) = arena.attr(child, "ID") {
                if !id_val.is_empty() {
                    index.insert(id_val.to_string(), child);
                }
            }
            if let Some(ident_val) = arena.attr(child, "ident") {
                if !ident_val.is_empty() {
                    index.entry(ident_val.to_string()).or_insert(child);
                }
            }
            stack.push(child);
        }
    }
    Ok(index)
}

fn resolve_style_ref_checked(
    arena: &XmlArena,
    node: NodeId,
    local: &str,
    budget: &SecurityBudget,
) -> Result<NodeId, Legacy09Error> {
    if local.ends_with("-ref") {
        arena.resolve_ref_node(node, budget).map_err(|e| match e {
            XmlParseError::Budget(b) => Legacy09Error::Budget(b),
            other => Legacy09Error::Xml(other),
        })
    } else {
        Ok(node)
    }
}

fn parse_stylesheet(
    arena: &XmlArena,
    ss_node: NodeId,
    doc: &mut Pages09Document,
    budget: &SecurityBudget,
    overwrite: bool,
) -> Result<(), Legacy09Error> {
    let local_idents = collect_stylesheet_ident_index(arena, ss_node, budget)?;
    let mut stack = vec![ss_node];
    let mut visited = 0usize;
    while let Some(cur) = stack.pop() {
        for child in arena.children(cur) {
            visited += 1;
            budget
                .check_xml_nodes(visited)
                .map_err(Legacy09Error::Budget)?;
            let local = match arena.element_names(child) {
                Some((_, l)) => l,
                None => continue,
            };
            match local {
                "paragraphstyle" | "paragraphstyle-ref" => {
                    let target = resolve_style_ref_checked(arena, child, local, budget)?;
                    if arena.is_element(target, "paragraphstyle") {
                        let ps = parse_para_style(arena, target, budget, Some(&local_idents));
                        if !ps.id.is_empty() {
                            if overwrite {
                                doc.para_styles.insert(ps.id.clone(), ps);
                            } else {
                                doc.para_styles.entry(ps.id.clone()).or_insert(ps);
                            }
                        }
                    }
                }
                "characterstyle" | "characterstyle-ref" => {
                    let target = resolve_style_ref_checked(arena, child, local, budget)?;
                    if arena.is_element(target, "characterstyle") {
                        let cs = parse_char_style(arena, target, budget, Some(&local_idents));
                        if !cs.id.is_empty() {
                            if overwrite {
                                doc.char_styles.insert(cs.id.clone(), cs);
                            } else {
                                doc.char_styles.entry(cs.id.clone()).or_insert(cs);
                            }
                        }
                    }
                }
                "layoutstyle" | "layoutstyle-ref" => {
                    let target = resolve_style_ref_checked(arena, child, local, budget)?;
                    if arena.is_element(target, "layoutstyle") {
                        let ls = parse_layout_style(arena, target);
                        if !ls.id.is_empty() {
                            if overwrite {
                                doc.layout_styles.insert(ls.id.clone(), ls);
                            } else {
                                doc.layout_styles.entry(ls.id.clone()).or_insert(ls);
                            }
                        }
                    }
                }
                "liststyle" | "liststyle-ref" => {
                    let target = resolve_style_ref_checked(arena, child, local, budget)?;
                    if arena.is_element(target, "liststyle") {
                        let lst = parse_list_style(arena, target);
                        if !lst.id.is_empty() {
                            if overwrite {
                                doc.list_styles.insert(lst.id.clone(), lst);
                            } else {
                                doc.list_styles.entry(lst.id.clone()).or_insert(lst);
                            }
                        }
                    }
                }
                "graphic-style" | "graphic-style-ref" => {
                    let target = resolve_style_ref_checked(arena, child, local, budget)?;
                    if arena.is_element(target, "graphic-style") {
                        let gs = parse_graphic_style(arena, target, budget)?;
                        if !gs.id.is_empty() {
                            if overwrite {
                                doc.graphic_styles.insert(gs.id.clone(), gs);
                            } else {
                                doc.graphic_styles.entry(gs.id.clone()).or_insert(gs);
                            }
                        }
                    }
                }
                "sectionstyle" | "sectionstyle-ref" => {
                    let target = resolve_style_ref_checked(arena, child, local, budget)?;
                    if arena.is_element(target, "sectionstyle") {
                        let sec_st =
                            parse_section_style(arena, target, budget, Some(&local_idents));
                        if !sec_st.id.is_empty() {
                            if overwrite {
                                doc.section_styles.insert(sec_st.id.clone(), sec_st);
                            } else {
                                doc.section_styles
                                    .entry(sec_st.id.clone())
                                    .or_insert(sec_st);
                            }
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

pub(crate) fn prop_is_null(arena: &XmlArena, prop_node: NodeId) -> bool {
    arena.first_child_element(prop_node, "null").is_some()
}

pub(crate) fn collect_style_parent_chain(
    arena: &XmlArena,
    start_node: NodeId,
    budget: &SecurityBudget,
) -> Vec<NodeId> {
    collect_style_parent_chain_scoped(arena, start_node, budget, None)
}

fn collect_style_parent_chain_scoped(
    arena: &XmlArena,
    start_node: NodeId,
    budget: &SecurityBudget,
    local_idents: Option<&BTreeMap<String, NodeId>>,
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
        cur = arena.attr(resolved, "parent-ident").and_then(|pident| {
            local_idents
                .and_then(|m| m.get(pident).copied())
                .or_else(|| arena.lookup_id(pident))
        });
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
    let type_attr = arena.attr(color_node, "type").unwrap_or("");
    let is_calibrated =
        type_attr.contains("calibrated-rgb") || type_attr.contains("calibrated-white");
    let to_u8 = |v: f32| -> u8 {
        if is_calibrated {
            generic_rgb_gamma18_to_srgb_u8(v)
        } else {
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        }
    };
    let alpha_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
    let a = arena
        .attr_f32(color_node, "a")
        .filter(|v| v.is_finite())
        .unwrap_or(1.0);

    let c_opt = arena.attr_f32(color_node, "c");
    let m_opt = arena.attr_f32(color_node, "m");
    let y_opt = arena.attr_f32(color_node, "y");
    let k_opt = arena.attr_f32(color_node, "k");
    let is_cmyk = type_attr.to_ascii_lowercase().contains("cmyk")
        || (arena.attr_f32(color_node, "r").is_none()
            && arena.attr_f32(color_node, "w").is_none()
            && (c_opt.is_some() || m_opt.is_some() || y_opt.is_some() || k_opt.is_some()));
    if is_cmyk {
        let c = c_opt.unwrap_or(0.0);
        let m = m_opt.unwrap_or(0.0);
        let y = y_opt.unwrap_or(0.0);
        let k = k_opt.unwrap_or(0.0);
        if !c.is_finite() || !m.is_finite() || !y.is_finite() || !k.is_finite() {
            return None;
        }
        let cc = c.clamp(0.0, 1.0);
        let mm = m.clamp(0.0, 1.0);
        let yy = y.clamp(0.0, 1.0);
        let kk = k.clamp(0.0, 1.0);
        let r_f = (1.0 - cc) * (1.0 - kk);
        let g_f = (1.0 - mm) * (1.0 - kk);
        let b_f = (1.0 - yy) * (1.0 - kk);
        return Some(RgbaColor {
            r: (r_f.clamp(0.0, 1.0) * 255.0).round() as u8,
            g: (g_f.clamp(0.0, 1.0) * 255.0).round() as u8,
            b: (b_f.clamp(0.0, 1.0) * 255.0).round() as u8,
            a: alpha_u8(a),
        });
    }

    if let Some(w) = arena.attr_f32(color_node, "w") {
        if !w.is_finite() {
            return None;
        }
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
    if !r.is_finite() || !g.is_finite() || !b.is_finite() {
        return None;
    }
    Some(RgbaColor {
        r: to_u8(r),
        g: to_u8(g),
        b: to_u8(b),
        a: alpha_u8(a),
    })
}

fn parse_tab_stop_alignment(raw: &str) -> TabStopAlignment {
    match raw.trim().to_ascii_lowercase().as_str() {
        "center" | "1" => TabStopAlignment::Center,
        "right" | "2" => TabStopAlignment::Right,
        "decimal" | "3" => TabStopAlignment::Decimal,
        _ => TabStopAlignment::Left,
    }
}

fn parse_border_sides_token(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    if let Ok(num) = trimmed.parse::<u32>() {
        return Some((num & 0x0F) as u8);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "none" || lower == "empty" {
        return Some(0);
    }
    if lower == "all" || lower == "box" || lower == "outline" {
        return Some(0x0F);
    }
    let mut mask = 0u8;
    for part in lower.split([',', ' ', '|', ';', '+']) {
        match part.trim() {
            "top" | "above" => mask |= 1,
            "bottom" | "below" => mask |= 2,
            "left" => mask |= 4,
            "right" => mask |= 8,
            "top-bottom" | "above-below" => mask |= 3,
            "left-right" => mask |= 12,
            _ => {}
        }
    }
    if mask != 0 {
        Some(mask)
    } else {
        None
    }
}

fn parse_stroke_width_and_color(
    arena: &XmlArena,
    stroke_container: NodeId,
    budget: &SecurityBudget,
) -> Option<(bool, Option<f32>, Option<RgbaColor>)> {
    let resolved = arena
        .resolve_ref_node(stroke_container, budget)
        .unwrap_or(stroke_container);
    if arena.is_element(resolved, "null") {
        return Some((true, None, None));
    }
    if arena.is_element(resolved, "stroke") {
        for pc_raw in arena.children(resolved) {
            let pc = arena.resolve_ref_node(pc_raw, budget).unwrap_or(pc_raw);
            if arena.is_element(pc, "pattern") && arena.attr(pc, "type") == Some("empty") {
                return Some((true, None, None));
            }
        }
        let width_opt = arena
            .attr_f32(resolved, "width")
            .filter(|w| w.is_finite() && *w > 0.0);
        let color_opt = extract_prop_color(arena, resolved, budget);
        return Some((false, width_opt, color_opt));
    }
    None
}

fn apply_para_line_spacing(
    arena: &XmlArena,
    prop: NodeId,
    is_null: bool,
    ps: &mut Pages09ParaStyle,
    budget: &SecurityBudget,
) {
    if is_null {
        ps.line_spacing = None;
        ps.line_spacing_mode = None;
        ps.clear_line_spacing = true;
        return;
    }
    for lc_raw in arena.children(prop) {
        let lc = arena.resolve_ref_node(lc_raw, budget).unwrap_or(lc_raw);
        if arena.is_element(lc, "null") {
            ps.line_spacing = None;
            ps.line_spacing_mode = None;
            ps.clear_line_spacing = true;
            continue;
        }
        if arena.is_element(lc, "linespacing") {
            let mode_raw = arena
                .attr(lc, "mode")
                .unwrap_or("relative")
                .trim()
                .to_ascii_lowercase();
            if let Some(amt) = arena.attr_f32(lc, "amt").filter(|v| v.is_finite()) {
                match mode_raw.as_str() {
                    "relative" | "0" if amt > 0.1 && amt < 10.0 => {
                        ps.line_spacing_mode = Some(LineSpacingMode::Multiple(amt));
                        ps.clear_line_spacing = false;
                        if amt > 0.25 && amt < 6.0 {
                            ps.line_spacing = Some(amt);
                        }
                    }
                    "exact" | "2" if amt > 0.5 && amt < 400.0 => {
                        ps.line_spacing_mode = Some(LineSpacingMode::ExactPt(amt));
                        ps.line_spacing = None;
                        ps.clear_line_spacing = false;
                    }
                    "at-least" | "atleast" | "1" if amt > 0.5 && amt < 400.0 => {
                        ps.line_spacing_mode = Some(LineSpacingMode::AtLeastPt(amt));
                        ps.line_spacing = None;
                        ps.clear_line_spacing = false;
                    }
                    "between" | "4" if (-50.0..400.0).contains(&amt) => {
                        ps.line_spacing_mode = Some(LineSpacingMode::BetweenPt(amt));
                        ps.line_spacing = None;
                        ps.clear_line_spacing = false;
                    }
                    _ => {}
                }
            }
        }
    }
}

fn apply_para_tabs(
    arena: &XmlArena,
    prop: NodeId,
    is_null: bool,
    ps: &mut Pages09ParaStyle,
    budget: &SecurityBudget,
) {
    if is_null {
        ps.tabs.clear();
        ps.clear_tabs = true;
        return;
    }
    for tc_raw in arena.children(prop) {
        let tc = arena.resolve_ref_node(tc_raw, budget).unwrap_or(tc_raw);
        if arena.is_element(tc, "null") {
            ps.tabs.clear();
            ps.clear_tabs = true;
            continue;
        }
        if arena.is_element(tc, "tabs") {
            let mut parsed_tabs = Vec::new();
            for ts in arena.children(tc) {
                if parsed_tabs.len() >= 64 {
                    break;
                }
                if arena.is_element(ts, "tabstop") {
                    if let Some(pos) = arena
                        .attr_f32(ts, "pos")
                        .filter(|v| v.is_finite() && *v >= 0.0)
                    {
                        let align = arena
                            .attr(ts, "align")
                            .map(parse_tab_stop_alignment)
                            .unwrap_or(TabStopAlignment::Left);
                        let leader: String = arena
                            .attr(ts, "leader")
                            .unwrap_or("")
                            .chars()
                            .take(4)
                            .collect();
                        parsed_tabs.push(Pages09TabStop {
                            position_pt: pos,
                            alignment: align,
                            leader,
                        });
                    }
                }
            }
            ps.tabs = parsed_tabs;
            ps.clear_tabs = ps.tabs.is_empty();
        }
    }
}

fn clear_para_borders(ps: &mut Pages09ParaStyle, clear_offset: bool) {
    ps.border_sides = None;
    ps.border_width_pt = None;
    ps.border_color = None;
    if clear_offset {
        ps.border_offset_pt = None;
    }
    ps.clear_paragraph_borders = true;
}

fn inspect_border_node(
    arena: &XmlArena,
    bnode: NodeId,
    ps: &mut Pages09ParaStyle,
    found_border_spec: &mut bool,
    budget: &SecurityBudget,
) {
    if let Some(sides_attr) = arena
        .attr(bnode, "sides")
        .or_else(|| arena.attr(bnode, "positions"))
        .or_else(|| arena.attr(bnode, "type"))
    {
        if let Some(mask) = parse_border_sides_token(sides_attr) {
            *found_border_spec = true;
            if mask == 0 {
                clear_para_borders(ps, false);
            } else {
                ps.border_sides = Some(mask);
                ps.clear_paragraph_borders = false;
            }
        }
    }
    let mut bool_mask = 0u8;
    let mut any_bool_side = false;
    for (attr_name, bit) in [("top", 1u8), ("bottom", 2), ("left", 4), ("right", 8)] {
        if let Some(b) = arena.attr_bool(bnode, attr_name) {
            any_bool_side = true;
            if b {
                bool_mask |= bit;
            }
        }
    }
    if any_bool_side {
        *found_border_spec = true;
        if bool_mask == 0 {
            clear_para_borders(ps, false);
        } else {
            ps.border_sides = Some(bool_mask);
            ps.clear_paragraph_borders = false;
        }
    }
    if let Some(w) = arena
        .attr_f32(bnode, "width")
        .filter(|v| v.is_finite() && *v > 0.0)
    {
        ps.border_width_pt = Some(w);
        *found_border_spec = true;
    }
    if let Some(off) = arena.attr_f32(bnode, "offset").filter(|v| v.is_finite()) {
        ps.border_offset_pt = Some(off);
    }
    if let Some(col) = extract_prop_color(arena, bnode, budget) {
        ps.border_color = Some(col);
        *found_border_spec = true;
    }
}

fn apply_para_borders_prop(
    arena: &XmlArena,
    prop: NodeId,
    is_null: bool,
    ps: &mut Pages09ParaStyle,
    budget: &SecurityBudget,
) {
    if is_null {
        clear_para_borders(ps, true);
        return;
    }
    let mut found_border_spec = false;
    if let Some(v) = extract_prop_number(arena, prop).filter(|v| v.is_finite()) {
        let mask = (v.max(0.0).round() as u32 & 0x0F) as u8;
        found_border_spec = true;
        if mask == 0 {
            clear_para_borders(ps, false);
        } else {
            ps.border_sides = Some(mask);
            ps.clear_paragraph_borders = false;
        }
    }
    inspect_border_node(arena, prop, ps, &mut found_border_spec, budget);
    for bc_raw in arena.children(prop) {
        let bc = arena.resolve_ref_node(bc_raw, budget).unwrap_or(bc_raw);
        if arena.is_element(bc, "null") {
            clear_para_borders(ps, true);
            continue;
        }
        if let Some((cleared, width_opt, color_opt)) =
            parse_stroke_width_and_color(arena, bc, budget)
        {
            found_border_spec = true;
            if cleared {
                clear_para_borders(ps, false);
            } else {
                if width_opt.is_some() {
                    ps.border_width_pt = width_opt;
                }
                if color_opt.is_some() {
                    ps.border_color = color_opt;
                }
                ps.clear_paragraph_borders = false;
            }
        } else {
            inspect_border_node(arena, bc, ps, &mut found_border_spec, budget);
            for bsub in arena.children(bc) {
                if let Some((cleared, width_opt, color_opt)) =
                    parse_stroke_width_and_color(arena, bsub, budget)
                {
                    found_border_spec = true;
                    if cleared {
                        clear_para_borders(ps, false);
                    } else {
                        if width_opt.is_some() {
                            ps.border_width_pt = width_opt;
                        }
                        if color_opt.is_some() {
                            ps.border_color = color_opt;
                        }
                        ps.clear_paragraph_borders = false;
                    }
                }
            }
        }
    }
    if found_border_spec
        && !ps.clear_paragraph_borders
        && ps.border_sides.is_none()
        && (ps.border_width_pt.is_some() || ps.border_color.is_some())
    {
        ps.border_sides = Some(0x0F);
    }
}

fn parse_para_style(
    arena: &XmlArena,
    node: NodeId,
    budget: &SecurityBudget,
    local_idents: Option<&BTreeMap<String, NodeId>>,
) -> Pages09ParaStyle {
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
    let name_implies_callout = lower_ident.contains("callout") || lower_name.contains("callout");
    if name_implies_callout {
        ps.is_callout = true;
    }

    for st_node in collect_style_parent_chain_scoped(arena, node, budget, local_idents) {
        let Some(pm) = arena.first_child_element(st_node, "property-map") else {
            continue;
        };
        for prop in arena.children(pm) {
            let plocal = match arena.element_names(prop) {
                Some((_, l)) => l,
                None => continue,
            };
            let is_null = prop_is_null(arena, prop);
            match plocal {
                "fontName" => {
                    if is_null {
                        ps.font_name = None;
                    } else if let Some(s) = extract_prop_string(arena, prop) {
                        ps.font_name = Some(s);
                    }
                }
                "fontSize" => {
                    if is_null {
                        ps.font_size_pt = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite() && *v > 0.0)
                    {
                        ps.font_size_pt = Some(v);
                    }
                }
                "fontColor" => {
                    if is_null {
                        ps.font_color = None;
                        ps.clear_font_color = true;
                    } else if let Some(col) = extract_prop_color(arena, prop, budget) {
                        ps.font_color = Some(col);
                        ps.clear_font_color = false;
                    }
                }
                "lineSpacing" => {
                    apply_para_line_spacing(arena, prop, is_null, &mut ps, budget);
                }
                "bold" => {
                    if is_null {
                        ps.bold = None;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ps.bold = Some(v != 0.0);
                    }
                }
                "italic" => {
                    if is_null {
                        ps.italic = None;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ps.italic = Some(v != 0.0);
                    }
                }
                "underline" => {
                    if is_null {
                        ps.underline = None;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ps.underline = Some(v != 0.0);
                    }
                }
                "alignment" => {
                    if is_null {
                        ps.alignment = None;
                    } else if let Some(n) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ps.alignment = Some(TextAlignment::from_u64(n.max(0.0) as u64));
                    }
                }
                "spaceBefore" => {
                    if is_null {
                        ps.space_before_pt = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ps.space_before_pt = Some(v);
                    }
                }
                "spaceAfter" => {
                    if is_null {
                        ps.space_after_pt = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ps.space_after_pt = Some(v);
                    }
                }
                "firstLineIndent" => {
                    if is_null {
                        ps.first_line_indent_pt = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ps.first_line_indent_pt = Some(v);
                    }
                }
                "leftIndent" => {
                    if is_null {
                        ps.left_indent_pt = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ps.left_indent_pt = Some(v);
                    }
                }
                "rightIndent" => {
                    if is_null {
                        ps.right_indent_pt = Some(0.0);
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite() && *v >= 0.0)
                    {
                        ps.right_indent_pt = Some(v);
                    }
                }
                "keepWithNext" => {
                    if is_null {
                        ps.keep_with_next = false;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ps.keep_with_next = v != 0.0;
                    }
                }
                "pageBreakBefore" => {
                    if is_null {
                        ps.page_break_before = false;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ps.page_break_before = v != 0.0;
                    }
                }
                "widowControl" => {
                    if is_null {
                        ps.widow_control = None;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ps.widow_control = Some(v != 0.0);
                    }
                }
                "outlineLevel" => {
                    if is_null {
                        ps.outline_level = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        let lv = v.max(0.0) as u8;
                        if (1..=6).contains(&lv) {
                            ps.outline_level = Some(lv);
                        } else if lv == 0 {
                            ps.outline_level = None;
                        }
                    }
                }
                "paragraphFill" => {
                    if is_null {
                        ps.paragraph_fill = None;
                        ps.clear_paragraph_fill = true;
                        if !name_implies_callout {
                            ps.is_callout = false;
                        }
                    } else if let Some(col) = extract_prop_color(arena, prop, budget) {
                        ps.paragraph_fill = Some(col);
                        ps.clear_paragraph_fill = false;
                        if col.a > 0 {
                            ps.is_callout = true;
                        }
                    }
                }
                "tabs" => {
                    apply_para_tabs(arena, prop, is_null, &mut ps, budget);
                }
                "paragraphBorderType" => {
                    if is_null {
                        clear_para_borders(&mut ps, true);
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        let mask = (v.max(0.0).round() as u32 & 0x0F) as u8;
                        if mask == 0 {
                            clear_para_borders(&mut ps, false);
                        } else {
                            ps.border_sides = Some(mask);
                            ps.clear_paragraph_borders = false;
                        }
                    }
                }
                "paragraphStroke" => {
                    if is_null {
                        clear_para_borders(&mut ps, false);
                    } else {
                        for sc in arena.children(prop) {
                            if let Some((cleared, width_opt, color_opt)) =
                                parse_stroke_width_and_color(arena, sc, budget)
                            {
                                if cleared {
                                    clear_para_borders(&mut ps, false);
                                } else {
                                    if width_opt.is_some() {
                                        ps.border_width_pt = width_opt;
                                    }
                                    if color_opt.is_some() {
                                        ps.border_color = color_opt;
                                    }
                                    ps.clear_paragraph_borders = false;
                                }
                            }
                        }
                    }
                }
                "paragraphRuleOffset" => {
                    if is_null {
                        ps.border_offset_pt = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ps.border_offset_pt = Some(v);
                    } else {
                        for vc in arena.children(prop) {
                            if let Some(pt) = arena.first_child_element(vc, "point").or_else(|| {
                                if arena.is_element(vc, "point") {
                                    Some(vc)
                                } else {
                                    None
                                }
                            }) {
                                if let Some(off) = arena
                                    .attr_f32(pt, "y")
                                    .or_else(|| arena.attr_f32(pt, "x"))
                                    .filter(|v| v.is_finite())
                                {
                                    ps.border_offset_pt = Some(off);
                                }
                            }
                        }
                    }
                }
                "paragraphBorders" => {
                    apply_para_borders_prop(arena, prop, is_null, &mut ps, budget);
                }
                "listStyle" => {
                    if is_null {
                        ps.list_style_ref = None;
                        ps.clear_list_style = true;
                    } else {
                        for lc in arena.children(prop) {
                            if arena.is_element(lc, "null") {
                                ps.list_style_ref = None;
                                ps.clear_list_style = true;
                            } else if let Some(r) =
                                arena.attr(lc, "IDREF").or_else(|| arena.attr(lc, "ID"))
                            {
                                ps.list_style_ref = Some(r.to_string());
                                ps.clear_list_style = false;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    ps
}

fn parse_char_style(
    arena: &XmlArena,
    node: NodeId,
    budget: &SecurityBudget,
    local_idents: Option<&BTreeMap<String, NodeId>>,
) -> Pages09CharStyle {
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

    for st_node in collect_style_parent_chain_scoped(arena, node, budget, local_idents) {
        if let Some(pm) = arena.first_child_element(st_node, "property-map") {
            for prop in arena.children(pm) {
                let plocal = match arena.element_names(prop) {
                    Some((_, l)) => l,
                    None => continue,
                };
                let is_null = prop_is_null(arena, prop);
                match plocal {
                    "bold" => {
                        if is_null {
                            cs.bold = false;
                        } else if let Some(v) = extract_prop_number(arena, prop) {
                            cs.bold = v != 0.0;
                        }
                    }
                    "italic" => {
                        if is_null {
                            cs.italic = false;
                        } else if let Some(v) = extract_prop_number(arena, prop) {
                            cs.italic = v != 0.0;
                        }
                    }
                    "underline" => {
                        if is_null {
                            cs.underline = false;
                        } else if let Some(v) = extract_prop_number(arena, prop) {
                            cs.underline = v != 0.0;
                        }
                    }
                    "strikethru" | "word_strikethrough" => {
                        if is_null {
                            cs.strikethru = false;
                        } else if let Some(v) = extract_prop_number(arena, prop) {
                            cs.strikethru = v != 0.0;
                        }
                    }
                    "superscript" => {
                        if is_null {
                            cs.superscript = false;
                            cs.subscript = false;
                        } else if let Some(v) =
                            extract_prop_number(arena, prop).filter(|v| v.is_finite())
                        {
                            let code = v.round() as i32;
                            cs.superscript = code == 1;
                            cs.subscript = code == -1 || code == 2;
                        }
                    }
                    "fontName" => {
                        if is_null {
                            cs.font_name = None;
                        } else if let Some(f) = extract_prop_string(arena, prop) {
                            cs.font_name = Some(f);
                        }
                    }
                    "fontSize" => {
                        if is_null {
                            cs.font_size_pt = None;
                        } else if let Some(sz) =
                            extract_prop_number(arena, prop).filter(|v| v.is_finite() && *v > 0.0)
                        {
                            cs.font_size_pt = Some(sz);
                        }
                    }
                    "fontColor" => {
                        if is_null {
                            cs.color = None;
                        } else if let Some(c) = extract_prop_color(arena, prop, budget) {
                            cs.color = Some(c);
                        }
                    }
                    "textBackground" => {
                        if is_null {
                            cs.background_color = None;
                        } else if let Some(c) = extract_prop_color(arena, prop, budget) {
                            cs.background_color = Some(c);
                        }
                    }
                    "capitalization" => {
                        if is_null {
                            cs.capitalization = TextCapitalization::None;
                        } else if let Some(v) =
                            extract_prop_number(arena, prop).filter(|v| v.is_finite())
                        {
                            cs.capitalization =
                                TextCapitalization::from_u64(v.max(0.0).round() as u64);
                        } else if let Some(s) = extract_prop_string(arena, prop) {
                            cs.capitalization = match s.trim().to_ascii_lowercase().as_str() {
                                "all-caps" | "allcaps" | "uppercase" => TextCapitalization::AllCaps,
                                "small-caps" | "smallcaps" => TextCapitalization::SmallCaps,
                                "title" | "capitalize" => TextCapitalization::Title,
                                _ => TextCapitalization::None,
                            };
                        }
                    }
                    "tracking" => {
                        if is_null {
                            cs.tracking = None;
                        } else if let Some(v) =
                            extract_prop_number(arena, prop).filter(|v| v.is_finite())
                        {
                            cs.tracking = Some(v);
                        }
                    }
                    "baselineShift" => {
                        if is_null {
                            cs.baseline_shift_pt = None;
                        } else if let Some(v) =
                            extract_prop_number(arena, prop).filter(|v| v.is_finite())
                        {
                            cs.baseline_shift_pt = Some(v);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    cs
}

fn parse_section_style(
    arena: &XmlArena,
    node: NodeId,
    budget: &SecurityBudget,
    local_idents: Option<&BTreeMap<String, NodeId>>,
) -> Pages09SectionStyle {
    let id = arena
        .attr(node, "ID")
        .or_else(|| arena.attr(node, "ident"))
        .unwrap_or("")
        .to_string();
    let ident = arena.attr(node, "ident").unwrap_or(&id).to_string();
    let name = arena.attr(node, "name").unwrap_or("").to_string();
    let parent_ident = arena.attr(node, "parent-ident").map(|s| s.to_string());

    let mut ss = Pages09SectionStyle {
        id,
        ident,
        name,
        parent_ident,
        ..Pages09SectionStyle::default()
    };

    let parse_pagemaster_hf =
        |prop_node: NodeId, hdr_slot: &mut Option<String>, ftr_slot: &mut Option<String>| {
            if prop_is_null(arena, prop_node) {
                *hdr_slot = None;
                *ftr_slot = None;
                return;
            }
            for pm_raw in arena.children(prop_node) {
                let pm = arena.resolve_ref_node(pm_raw, budget).unwrap_or(pm_raw);
                if arena.is_element(pm, "null") {
                    *hdr_slot = None;
                    *ftr_slot = None;
                    continue;
                }
                if arena.is_element(pm, "pagemaster") {
                    if let Some(h) = arena.attr(pm, "header") {
                        if !h.is_empty() {
                            *hdr_slot = Some(h.to_string());
                        }
                    }
                    if let Some(f) = arena.attr(pm, "footer") {
                        if !f.is_empty() {
                            *ftr_slot = Some(f.to_string());
                        }
                    }
                }
            }
        };

    for st_node in collect_style_parent_chain_scoped(arena, node, budget, local_idents) {
        let Some(pm) = arena.first_child_element(st_node, "property-map") else {
            continue;
        };
        for prop in arena.children(pm) {
            let plocal = match arena.element_names(prop) {
                Some((_, l)) => l,
                None => continue,
            };
            let is_null = prop_is_null(arena, prop);
            match plocal {
                "startKind" => {
                    if is_null {
                        ss.start_kind = None;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ss.start_kind = Some(match v.round() as i32 {
                            1 => SectionStartKind::OddPage,
                            2 => SectionStartKind::EvenPage,
                            _ => SectionStartKind::NextPage,
                        });
                    }
                }
                "inheritPreviousHF" | "matchPreviousSection" => {
                    if is_null {
                        ss.inherit_previous_hf = false;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ss.inherit_previous_hf = v != 0.0;
                    }
                }
                "pageMasterFirstPageDifferent" => {
                    if is_null {
                        ss.first_page_different = false;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ss.first_page_different = v != 0.0;
                    }
                }
                "pageMasterLeftRightPagesDifferent" => {
                    if is_null {
                        ss.left_right_different = false;
                    } else if let Some(v) = extract_prop_number(arena, prop) {
                        ss.left_right_different = v != 0.0;
                    }
                }
                "sectionPageNumberKind" => {
                    if is_null {
                        ss.page_number_restart = false;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ss.page_number_restart = (v.round() as i32) == 1;
                    }
                }
                "sectionPageNumberStart" => {
                    if is_null {
                        ss.page_number_start = 1;
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ss.page_number_start = (v.round() as i64).clamp(1, 100_000) as u32;
                    }
                }
                "sectionPageNumberFormat" | "pageNumberFormat" => {
                    if is_null {
                        ss.page_number_format = None;
                    } else if let Some(s) = extract_prop_string(arena, prop) {
                        ss.page_number_format = Some(map_pages09_page_number_format(&s));
                    } else if let Some(v) =
                        extract_prop_number(arena, prop).filter(|v| v.is_finite())
                    {
                        ss.page_number_format = Some(match v.round() as i32 {
                            1 => PageNumberFormat::RomanLower,
                            2 => PageNumberFormat::RomanUpper,
                            3 => PageNumberFormat::AlphaLower,
                            4 => PageNumberFormat::AlphaUpper,
                            _ => PageNumberFormat::Arabic,
                        });
                    }
                }
                "firstPageMaster" => {
                    parse_pagemaster_hf(prop, &mut ss.first_header_name, &mut ss.first_footer_name);
                }
                "oddPageMaster" => {
                    parse_pagemaster_hf(prop, &mut ss.odd_header_name, &mut ss.odd_footer_name);
                }
                "evenPageMaster" => {
                    parse_pagemaster_hf(prop, &mut ss.even_header_name, &mut ss.even_footer_name);
                }
                _ => {}
            }
        }
    }
    ss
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

struct DrawableWalkCtx<'a> {
    page_idx: u32,
    offset_x: f32,
    offset_y: f32,
    depth: usize,
    is_master: bool,
    is_background_master: bool,
    master_section_ref: Option<&'a str>,
}

fn parse_master_groups_container(
    arena: &XmlArena,
    container: NodeId,
    doc: &mut Pages09Document,
    z_counter: &mut u32,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    let mut visited_drawables = 0usize;
    let mut active_groups = Vec::new();
    parse_master_groups_inner(
        arena,
        container,
        doc,
        z_counter,
        budget,
        &mut visited_drawables,
        &mut active_groups,
    )
}

fn parse_master_groups_inner(
    arena: &XmlArena,
    container: NodeId,
    doc: &mut Pages09Document,
    z_counter: &mut u32,
    budget: &SecurityBudget,
    visited_drawables: &mut usize,
    active_groups: &mut Vec<u32>,
) -> Result<(), Legacy09Error> {
    for child in arena.children(container) {
        let local = match arena.element_names(child) {
            Some((_, l)) => l,
            None => continue,
        };
        match local {
            "section-drawables" => {
                let page_start = arena.attr_u32(child, "page-start").unwrap_or(0);
                let sec_ref = arena.attr(child, "name");
                for sd_child in arena.children(child) {
                    let sd_local = match arena.element_names(sd_child) {
                        Some((_, l)) => l,
                        None => continue,
                    };
                    match sd_local {
                        "backgroundmaster-group" => {
                            let ctx = DrawableWalkCtx {
                                page_idx: page_start,
                                offset_x: 0.0,
                                offset_y: 0.0,
                                depth: 1,
                                is_master: true,
                                is_background_master: true,
                                master_section_ref: sec_ref,
                            };
                            for dnode in arena.children(sd_child) {
                                parse_drawable_node_recursive(
                                    arena,
                                    dnode,
                                    &ctx,
                                    doc,
                                    z_counter,
                                    budget,
                                    visited_drawables,
                                    active_groups,
                                )?;
                            }
                        }
                        "foregroundmaster-group" => {
                            let ctx = DrawableWalkCtx {
                                page_idx: page_start,
                                offset_x: 0.0,
                                offset_y: 0.0,
                                depth: 1,
                                is_master: true,
                                is_background_master: false,
                                master_section_ref: sec_ref,
                            };
                            for dnode in arena.children(sd_child) {
                                parse_drawable_node_recursive(
                                    arena,
                                    dnode,
                                    &ctx,
                                    doc,
                                    z_counter,
                                    budget,
                                    visited_drawables,
                                    active_groups,
                                )?;
                            }
                        }
                        "style" => {}
                        _ => {
                            let ctx = DrawableWalkCtx {
                                page_idx: page_start,
                                offset_x: 0.0,
                                offset_y: 0.0,
                                depth: 1,
                                is_master: true,
                                is_background_master: false,
                                master_section_ref: sec_ref,
                            };
                            parse_drawable_node_recursive(
                                arena,
                                sd_child,
                                &ctx,
                                doc,
                                z_counter,
                                budget,
                                visited_drawables,
                                active_groups,
                            )?;
                        }
                    }
                }
            }
            "backgroundmaster-group" => {
                let ctx = DrawableWalkCtx {
                    page_idx: 0,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    depth: 1,
                    is_master: true,
                    is_background_master: true,
                    master_section_ref: None,
                };
                for dnode in arena.children(child) {
                    parse_drawable_node_recursive(
                        arena,
                        dnode,
                        &ctx,
                        doc,
                        z_counter,
                        budget,
                        visited_drawables,
                        active_groups,
                    )?;
                }
            }
            "foregroundmaster-group" => {
                let ctx = DrawableWalkCtx {
                    page_idx: 0,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    depth: 1,
                    is_master: true,
                    is_background_master: false,
                    master_section_ref: None,
                };
                for dnode in arena.children(child) {
                    parse_drawable_node_recursive(
                        arena,
                        dnode,
                        &ctx,
                        doc,
                        z_counter,
                        budget,
                        visited_drawables,
                        active_groups,
                    )?;
                }
            }
            "page-group" => {
                let page_idx = arena.attr_u32(child, "page").unwrap_or(0);
                let ctx = DrawableWalkCtx {
                    page_idx,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    depth: 1,
                    is_master: true,
                    is_background_master: false,
                    master_section_ref: None,
                };
                for dnode in arena.children(child) {
                    parse_drawable_node_recursive(
                        arena,
                        dnode,
                        &ctx,
                        doc,
                        z_counter,
                        budget,
                        visited_drawables,
                        active_groups,
                    )?;
                }
            }
            _ => {
                let ctx = DrawableWalkCtx {
                    page_idx: 0,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    depth: 1,
                    is_master: true,
                    is_background_master: false,
                    master_section_ref: None,
                };
                parse_drawable_node_recursive(
                    arena,
                    child,
                    &ctx,
                    doc,
                    z_counter,
                    budget,
                    visited_drawables,
                    active_groups,
                )?;
            }
        }
    }
    Ok(())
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
    let mut visited_drawables = 0usize;
    let mut active_groups = Vec::new();

    for group in arena.children(drawables_node) {
        let local = match arena.element_names(group) {
            Some((_, l)) => l,
            None => continue,
        };
        if local == "masters-group" || local == "master-groups" {
            parse_master_groups_inner(
                arena,
                group,
                doc,
                z_counter,
                budget,
                &mut visited_drawables,
                &mut active_groups,
            )?;
        } else if local == "page-group" {
            let raw_page = arena.attr_u32(group, "page").unwrap_or(0);
            let page_idx = if one_based_pages {
                raw_page.saturating_sub(1)
            } else {
                raw_page
            };
            let ctx = DrawableWalkCtx {
                page_idx,
                offset_x: 0.0,
                offset_y: 0.0,
                depth: 1,
                is_master: false,
                is_background_master: false,
                master_section_ref: None,
            };
            for dnode in arena.children(group) {
                parse_drawable_node_recursive(
                    arena,
                    dnode,
                    &ctx,
                    doc,
                    z_counter,
                    budget,
                    &mut visited_drawables,
                    &mut active_groups,
                )?;
            }
        } else {
            let ctx = DrawableWalkCtx {
                page_idx: 0,
                offset_x: 0.0,
                offset_y: 0.0,
                depth: 1,
                is_master: false,
                is_background_master: false,
                master_section_ref: None,
            };
            parse_drawable_node_recursive(
                arena,
                group,
                &ctx,
                doc,
                z_counter,
                budget,
                &mut visited_drawables,
                &mut active_groups,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn parse_drawable_node_recursive(
    arena: &XmlArena,
    dnode: NodeId,
    ctx: &DrawableWalkCtx<'_>,
    doc: &mut Pages09Document,
    z_counter: &mut u32,
    budget: &SecurityBudget,
    visited_drawables: &mut usize,
    active_groups: &mut Vec<u32>,
) -> Result<(), Legacy09Error> {
    *visited_drawables += 1;
    budget
        .check_xml_nodes(*visited_drawables)
        .map_err(Legacy09Error::Budget)?;
    budget
        .check_xml_depth(ctx.depth)
        .map_err(Legacy09Error::Budget)?;

    let resolved = arena.resolve_ref_node(dnode, budget).map_err(|e| match e {
        XmlParseError::Budget(b) => Legacy09Error::Budget(b),
        other => Legacy09Error::Xml(other),
    })?;
    let clocal = match arena.element_names(resolved) {
        Some((_, l)) => l,
        None => return Ok(()),
    };
    match clocal {
        "group" => {
            if active_groups.contains(&resolved.0) {
                budget
                    .check_idref_hops(budget.max_idref_hops().saturating_add(1))
                    .map_err(Legacy09Error::Budget)?;
                return Ok(());
            }
            let (mut gx, mut gy) = (0.0f32, 0.0f32);
            if let Some(geom) = arena.first_child_element(resolved, "geometry") {
                if let Some(pos) = arena.first_child_element(geom, "position") {
                    gx = arena
                        .attr_f32(pos, "x")
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0);
                    gy = arena
                        .attr_f32(pos, "y")
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0);
                }
            }
            let next_ctx = DrawableWalkCtx {
                page_idx: ctx.page_idx,
                offset_x: ctx.offset_x + gx,
                offset_y: ctx.offset_y + gy,
                depth: ctx.depth + 1,
                is_master: ctx.is_master,
                is_background_master: ctx.is_background_master,
                master_section_ref: ctx.master_section_ref,
            };
            active_groups.push(resolved.0);
            let walk_res = (|| -> Result<(), Legacy09Error> {
                for gchild in arena.children(resolved) {
                    let glocal = match arena.element_names(gchild) {
                        Some((_, l)) => l,
                        None => continue,
                    };
                    if glocal == "geometry" || glocal == "style" || glocal == "wrap" {
                        continue;
                    }
                    if glocal == "drawables" || glocal == "children" {
                        for nested in arena.children(gchild) {
                            parse_drawable_node_recursive(
                                arena,
                                nested,
                                &next_ctx,
                                doc,
                                z_counter,
                                budget,
                                visited_drawables,
                                active_groups,
                            )?;
                        }
                    } else {
                        parse_drawable_node_recursive(
                            arena,
                            gchild,
                            &next_ctx,
                            doc,
                            z_counter,
                            budget,
                            visited_drawables,
                            active_groups,
                        )?;
                    }
                }
                Ok(())
            })();
            active_groups.pop();
            walk_res?;
        }
        "drawable-shape" | "shape" => {
            register_inline_graphic_style(arena, resolved, doc, budget)?;
            if let Some(mut sh) =
                parse_single_drawable_shape(arena, resolved, ctx.page_idx, None, z_counter, budget)?
            {
                sh.x_pt += ctx.offset_x;
                sh.y_pt += ctx.offset_y;
                sh.is_master = ctx.is_master;
                sh.is_background_master = ctx.is_background_master;
                sh.master_section_ref = ctx.master_section_ref.map(|s| s.to_string());
                if ctx.is_master {
                    doc.master_shapes.push(sh);
                } else {
                    doc.floating_shapes.push(sh);
                }
            }
        }
        "line" | "connection-line" => {
            register_inline_graphic_style(arena, resolved, doc, budget)?;
            if let Some(mut sh) =
                parse_single_line_drawable(arena, resolved, ctx.page_idx, None, z_counter, budget)?
            {
                sh.x_pt += ctx.offset_x;
                sh.y_pt += ctx.offset_y;
                sh.is_master = ctx.is_master;
                sh.is_background_master = ctx.is_background_master;
                sh.master_section_ref = ctx.master_section_ref.map(|s| s.to_string());
                if ctx.is_master {
                    doc.master_shapes.push(sh);
                } else {
                    doc.floating_shapes.push(sh);
                }
            }
        }
        "chart-info" => {
            if let Some(mut ch) =
                parse_chart_info_node(arena, resolved, "", Some(ctx.page_idx), z_counter, budget)?
            {
                ch.x_pt += ctx.offset_x;
                ch.y_pt += ctx.offset_y;
                doc.floating_charts.push(ch);
            }
        }
        "tabular-info" | "tabular-model" => {
            let tid = arena.attr(resolved, "ID").unwrap_or("SLFloatingTable");
            if let Some(mut tbl) = parse_tabular_attachment(arena, resolved, tid, budget)? {
                let (_, gx, gy) = tbl.floating_pos_pt.unwrap_or((ctx.page_idx, 72.0, 72.0));
                tbl.floating_pos_pt = Some((ctx.page_idx, gx + ctx.offset_x, gy + ctx.offset_y));
                doc.floating_tables.push(tbl);
            }
        }
        "media" | "image" => {
            let mid = arena.attr(resolved, "ID").unwrap_or("SLFloatingMedia");
            if let Some(mut img) = parse_image_attachment(arena, resolved, mid, budget)? {
                let (_, gx, gy) = img.floating_pos_pt.unwrap_or((ctx.page_idx, 72.0, 72.0));
                img.floating_pos_pt = Some((ctx.page_idx, gx + ctx.offset_x, gy + ctx.offset_y));
                if ctx.is_master {
                    doc.master_images.push(img);
                } else {
                    doc.floating_images.push(img);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn register_inline_graphic_style(
    arena: &XmlArena,
    drawable_node: NodeId,
    doc: &mut Pages09Document,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    let Some(st) = arena.first_child_element(drawable_node, "style") else {
        return Ok(());
    };
    for sc in arena.children(st) {
        if arena.is_element(sc, "graphic-style") {
            let gs = parse_graphic_style(arena, sc, budget)?;
            if !gs.id.is_empty() {
                doc.graphic_styles.entry(gs.id.clone()).or_insert(gs);
            }
        }
    }
    Ok(())
}

pub(crate) fn parse_single_line_drawable(
    arena: &XmlArena,
    dnode: NodeId,
    page_index: u32,
    text_anchor_att: Option<String>,
    z_counter: &mut u32,
    budget: &SecurityBudget,
) -> Result<Option<Pages09FloatingShape>, Legacy09Error> {
    let resolved = arena.resolve_ref_node(dnode, budget).map_err(|e| match e {
        XmlParseError::Budget(b) => Legacy09Error::Budget(b),
        other => Legacy09Error::Xml(other),
    })?;
    let local = match arena.element_names(resolved) {
        Some((_, l)) => l,
        None => return Ok(None),
    };
    if local != "line" && local != "connection-line" {
        return Ok(None);
    }

    let id = arena
        .attr(resolved, "ID")
        .unwrap_or("SLLineInfo-0")
        .to_string();

    let mut x_pt = 0.0f32;
    let mut y_pt = 0.0f32;
    let mut width_pt = 0.0f32;
    let mut height_pt = 0.0f32;
    let mut angle_deg = 0.0f32;
    let mut has_geom = false;

    if let Some(geom) = arena.first_child_element(resolved, "geometry") {
        has_geom = true;
        angle_deg = arena
            .attr_f32(geom, "angle")
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        if let Some(sz) = arena
            .first_child_element(geom, "size")
            .or_else(|| arena.first_child_element(geom, "naturalSize"))
        {
            width_pt = arena
                .attr_f32(sz, "w")
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(width_pt);
            height_pt = arena
                .attr_f32(sz, "h")
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(height_pt);
        }
        if let Some(pos) = arena.first_child_element(geom, "position") {
            x_pt = arena
                .attr_f32(pos, "x")
                .filter(|v| v.is_finite())
                .unwrap_or(x_pt);
            y_pt = arena
                .attr_f32(pos, "y")
                .filter(|v| v.is_finite())
                .unwrap_or(y_pt);
        }
    }

    let mut bezier_path = None;
    if let Some(pnode) = arena.first_child_element(resolved, "path") {
        for pc in arena.children(pnode) {
            if let Some(bz) = arena.first_child_element(pc, "bezier") {
                bezier_path = arena.attr(bz, "path").map(|s| s.to_string());
            }
        }
    }

    let head_pt = arena.first_child_element(resolved, "head").and_then(|h| {
        let hx = arena.attr_f32(h, "x").filter(|v| v.is_finite())?;
        let hy = arena.attr_f32(h, "y").filter(|v| v.is_finite())?;
        Some((hx, hy))
    });
    let tail_pt = arena.first_child_element(resolved, "tail").and_then(|t| {
        let tx = arena.attr_f32(t, "x").filter(|v| v.is_finite())?;
        let ty = arena.attr_f32(t, "y").filter(|v| v.is_finite())?;
        Some((tx, ty))
    });

    if let (Some((hx, hy)), Some((tx, ty))) = (head_pt, tail_pt) {
        let min_x = hx.min(tx);
        let min_y = hy.min(ty);
        x_pt = min_x;
        y_pt = min_y;
        width_pt = (tx - hx).abs();
        height_pt = (ty - hy).abs();
        if bezier_path.is_none() {
            bezier_path = Some(format!(
                "M {:.3} {:.3} L {:.3} {:.3}",
                hx - min_x,
                hy - min_y,
                tx - min_x,
                ty - min_y
            ));
        }
    } else if has_geom && bezier_path.is_none() {
        bezier_path = Some(format!("M 0 0 L {:.3} {:.3}", width_pt, height_pt));
    } else if !has_geom && bezier_path.is_none() {
        return Ok(None);
    }

    let mut graphic_style_ref = None;
    if let Some(st) = arena.first_child_element(resolved, "style") {
        for sc in arena.children(st) {
            if let Some(r) = arena.attr(sc, "IDREF").or_else(|| arena.attr(sc, "ID")) {
                graphic_style_ref = Some(r.to_string());
            }
        }
    }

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
        corner_radius_pt: 0.0,
        bezier_path,
        graphic_style_ref,
        layout_style_ref: None,
        paragraphs: Vec::new(),
        z_order: z,
        text_anchored_attachment_id: text_anchor_att,
        linked_thread_id: None,
        linked_order_in_thread: None,
        max_attachment_scale_x: None,
        max_attachment_scale_y: None,
        is_master: false,
        is_background_master: false,
        master_section_ref: None,
    }))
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
        is_master: false,
        is_background_master: false,
        master_section_ref: None,
    }))
}
