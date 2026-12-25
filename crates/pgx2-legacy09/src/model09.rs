#![forbid(unsafe_code)]

use crate::gzip::gunzip_bytes;
use crate::xml_arena::{NodeId, XmlArena, XmlNodeKind};
use crate::Legacy09Error;
use pgx2_container::read_zip_entries;
use pgx2_contracts::SecurityBudget;
use pgx2_model::{
    CellAlign, CellValue, ColumnLayoutSpec, ListKind, RgbaColor, SectionStartKind, TextAlignment,
    TextWrapMode, VerticalTextAlign,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09Metadata {
    pub title: String,
    pub author: String,
    pub keywords: String,
    pub comment: String,
    pub copyright: String,
    pub creation_date: String,
    pub modified_date: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09PrintInfo {
    pub page_width_pt: f32,
    pub page_height_pt: f32,
    pub page_scale: f32,
    pub top_margin_pt: f32,
    pub bottom_margin_pt: f32,
    pub left_margin_pt: f32,
    pub right_margin_pt: f32,
    pub header_margin_pt: f32,
    pub footer_margin_pt: f32,
}

impl Default for Pages09PrintInfo {
    fn default() -> Self {
        Self {
            page_width_pt: 595.28,
            page_height_pt: 841.89,
            page_scale: 1.0,
            top_margin_pt: 56.69,
            bottom_margin_pt: 56.69,
            left_margin_pt: 56.69,
            right_margin_pt: 56.69,
            header_margin_pt: 28.35,
            footer_margin_pt: 28.35,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09ParaStyle {
    pub id: String,
    pub ident: String,
    pub name: String,
    pub parent_ident: Option<String>,
    pub font_name: Option<String>,
    pub font_size_pt: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub alignment: Option<TextAlignment>,
    pub space_before_pt: Option<f32>,
    pub space_after_pt: Option<f32>,
    pub first_line_indent_pt: Option<f32>,
    pub left_indent_pt: Option<f32>,
    pub keep_with_next: bool,
    pub page_break_before: bool,
    pub outline_level: Option<u8>,
    pub is_callout: bool,
    pub list_style_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09CharStyle {
    pub id: String,
    pub ident: String,
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethru: bool,
    pub superscript: bool,
    pub font_size_pt: Option<f32>,
    pub color: Option<RgbaColor>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09LayoutStyle {
    pub id: String,
    pub ident: String,
    pub columns: ColumnLayoutSpec,
    pub show_column_rule: bool,
    pub continuous: bool,
    pub padding_pt: [f32; 4],
    pub vertical_align: VerticalTextAlign,
}

impl Default for Pages09LayoutStyle {
    fn default() -> Self {
        Self {
            id: String::new(),
            ident: String::new(),
            columns: ColumnLayoutSpec::single(),
            show_column_rule: false,
            continuous: true,
            padding_pt: [4.0, 4.0, 4.0, 4.0],
            vertical_align: VerticalTextAlign::Top,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09ListStyle {
    pub id: String,
    pub ident: String,
    pub kind: ListKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09GraphicStyle {
    pub id: String,
    pub ident: String,
    pub parent_ident: Option<String>,
    pub fill_color: Option<RgbaColor>,
    pub stroke_color: Option<RgbaColor>,
    pub stroke_width_pt: f32,
    pub has_shadow: bool,
    pub opacity: f32,
    pub wrap_mode: TextWrapMode,
}

impl Default for Pages09GraphicStyle {
    fn default() -> Self {
        Self {
            id: String::new(),
            ident: String::new(),
            parent_ident: None,
            fill_color: None,
            stroke_color: None,
            stroke_width_pt: 0.0,
            has_shadow: false,
            opacity: 1.0,
            wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 12.0 },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Cell {
    pub value: CellValue,
    pub align: CellAlign,
    pub is_header: bool,
    pub bold: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Table {
    pub attachment_id: String,
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub header_rows: u32,
    pub col_widths_pt: Vec<f32>,
    pub default_row_height_pt: f32,
    pub cells: BTreeMap<(u32, u32), Pages09Cell>,
    pub floating_pos_pt: Option<(u32, f32, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09InlineImage {
    pub attachment_id: String,
    pub file_path: String,
    pub display_name: String,
    pub width_pt: f32,
    pub height_pt: f32,
    pub floating_pos_pt: Option<(u32, f32, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Chart {
    pub attachment_id: String,
    pub page_index: Option<u32>,
    pub x_pt: f32,
    pub y_pt: f32,
    pub z_order: u32,
    pub spec: pgx2_chart::ChartSpec,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Equation {
    pub attachment_id: String,
    pub page_index: Option<u32>,
    pub x_pt: f32,
    pub y_pt: f32,
    pub latex_source: String,
    pub mathml: String,
    pub display_mode: bool,
    pub font_size_pt: f32,
    pub color_rgba: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09FloatingShape {
    pub id: String,
    pub page_index: u32,
    pub x_pt: f32,
    pub y_pt: f32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub angle_deg: f32,
    pub corner_radius_pt: f32,
    pub bezier_path: Option<String>,
    pub graphic_style_ref: Option<String>,
    pub layout_style_ref: Option<String>,
    pub paragraphs: Vec<Pages09Paragraph>,
    pub z_order: u32,
    pub text_anchored_attachment_id: Option<String>,
    pub linked_thread_id: Option<u32>,
    pub linked_order_in_thread: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pages09Footnote {
    pub index: u32,
    pub mark: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pages09Inline {
    Text(String),
    Span {
        style_ref: String,
        text: String,
    },
    Tab,
    SoftLineBreak,
    PageBreak,
    SectionBreak,
    LayoutBreak,
    Hyperlink {
        href: String,
        style_ref: Option<String>,
        text: String,
    },
    FootnoteRef {
        index: u32,
        autonumber: bool,
    },
    DateTimeField {
        format: String,
        display_text: String,
    },
    PageNumberField {
        cached_value: u32,
    },
    PageCountField {
        cached_value: u32,
    },
    Bookmark {
        name: String,
        text: String,
    },
    AttachmentRef {
        attachment_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09Paragraph {
    pub style_ref: String,
    pub list_level: Option<u32>,
    pub restart_list: bool,
    pub inlines: Vec<Pages09Inline>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09LayoutBlock {
    pub style_ref: String,
    pub paragraphs: Vec<Pages09Paragraph>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Section {
    pub name: String,
    pub style_ref: String,
    pub start_kind: SectionStartKind,
    pub layouts: Vec<Pages09LayoutBlock>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09Document {
    pub version: String,
    pub metadata: Pages09Metadata,
    pub print_info: Pages09PrintInfo,
    pub header_text: String,
    pub footer_text: String,
    pub para_styles: BTreeMap<String, Pages09ParaStyle>,
    pub char_styles: BTreeMap<String, Pages09CharStyle>,
    pub layout_styles: BTreeMap<String, Pages09LayoutStyle>,
    pub list_styles: BTreeMap<String, Pages09ListStyle>,
    pub graphic_styles: BTreeMap<String, Pages09GraphicStyle>,
    pub tables: BTreeMap<String, Pages09Table>,
    pub floating_tables: Vec<Pages09Table>,
    pub inline_images: BTreeMap<String, Pages09InlineImage>,
    pub floating_images: Vec<Pages09InlineImage>,
    pub charts: BTreeMap<String, Pages09Chart>,
    pub floating_charts: Vec<Pages09Chart>,
    pub equations: BTreeMap<String, Pages09Equation>,
    pub floating_shapes: Vec<Pages09FloatingShape>,
    pub footnotes: Vec<Pages09Footnote>,
    pub sections: Vec<Pages09Section>,
    pub media_assets: BTreeMap<String, Vec<u8>>,
    pub page_layout_mode: bool,
    pub canvas_page_count: u32,
    pub facing_pages: bool,
    pub facing_inner_margin_pt: Option<f32>,
    pub facing_outer_margin_pt: Option<f32>,
    pub binding_gutter_pt: f32,
}

impl Pages09Document {
    pub fn resolve_para_style(&self, key: &str) -> Option<&Pages09ParaStyle> {
        self.para_styles.get(key).or_else(|| {
            self.para_styles
                .values()
                .find(|s| s.ident == key || s.name == key)
        })
    }

    pub fn resolve_char_style(&self, key: &str) -> Option<&Pages09CharStyle> {
        self.char_styles.get(key).or_else(|| {
            self.char_styles
                .values()
                .find(|s| s.ident == key || s.name == key)
        })
    }

    pub fn resolve_layout_style(&self, key: &str) -> Option<&Pages09LayoutStyle> {
        self.layout_styles
            .get(key)
            .or_else(|| self.layout_styles.values().find(|s| s.ident == key))
    }

    pub fn resolve_list_style(&self, key: &str) -> Option<&Pages09ListStyle> {
        self.list_styles
            .get(key)
            .or_else(|| self.list_styles.values().find(|s| s.ident == key))
    }

    pub fn resolve_graphic_style(&self, key: &str) -> Option<&Pages09GraphicStyle> {
        self.graphic_styles
            .get(key)
            .or_else(|| self.graphic_styles.values().find(|s| s.ident == key))
    }
}

pub fn open_pages09_zip_bytes(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<Pages09Document, Legacy09Error> {
    let entries = read_zip_entries(bytes).map_err(Legacy09Error::Container)?;
    budget
        .check_zip_entry_count(entries.len())
        .map_err(Legacy09Error::Budget)?;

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
            "publication-info" => parse_publication_info(&arena, child, &mut doc.metadata),
            "metadata" => parse_metadata(&arena, child, &mut doc.metadata),
            "slprint-info" | "print-info" => parse_print_info(&arena, child, &mut doc.print_info),
            "stylesheet" => parse_stylesheet(&arena, child, &mut doc, budget)?,
            "headers" => {
                if doc.header_text.is_empty() {
                    doc.header_text = extract_header_footer_text(&arena, child);
                }
            }
            "footers" => {
                if doc.footer_text.is_empty() {
                    doc.footer_text = extract_header_footer_text(&arena, child);
                }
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

fn parse_publication_info(arena: &XmlArena, node: NodeId, meta: &mut Pages09Metadata) {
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

fn extract_header_footer_text(arena: &XmlArena, container: NodeId) -> String {
    for c in arena.children(container) {
        let txt = arena.collect_text_deep(c).trim().to_string();
        if !txt.is_empty() {
            return txt;
        }
    }
    String::new()
}

fn parse_stylesheet(
    arena: &XmlArena,
    ss_node: NodeId,
    doc: &mut Pages09Document,
    budget: &SecurityBudget,
) -> Result<(), Legacy09Error> {
    for group in arena.children(ss_node) {
        if arena.is_element(group, "styles") || arena.is_element(group, "anon-styles") {
            for style_node in arena.children(group) {
                let local = match arena.element_names(style_node) {
                    Some((_, l)) => l,
                    None => continue,
                };
                match local {
                    "paragraphstyle" => {
                        let ps = parse_para_style(arena, style_node);
                        if !ps.id.is_empty() {
                            doc.para_styles.insert(ps.id.clone(), ps);
                        }
                    }
                    "characterstyle" => {
                        let cs = parse_char_style(arena, style_node);
                        if !cs.id.is_empty() {
                            doc.char_styles.insert(cs.id.clone(), cs);
                        }
                    }
                    "layoutstyle" => {
                        let ls = parse_layout_style(arena, style_node);
                        if !ls.id.is_empty() {
                            doc.layout_styles.insert(ls.id.clone(), ls);
                        }
                    }
                    "liststyle" => {
                        let lst = parse_list_style(arena, style_node);
                        if !lst.id.is_empty() {
                            doc.list_styles.insert(lst.id.clone(), lst);
                        }
                    }
                    "graphic-style" => {
                        let gs = parse_graphic_style(arena, style_node, budget)?;
                        if !gs.id.is_empty() {
                            doc.graphic_styles.insert(gs.id.clone(), gs);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn extract_prop_number(arena: &XmlArena, prop_node: NodeId) -> Option<f32> {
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

fn extract_prop_string(arena: &XmlArena, prop_node: NodeId) -> Option<String> {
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

fn extract_prop_color(arena: &XmlArena, prop_node: NodeId) -> Option<RgbaColor> {
    if arena.is_element(prop_node, "color") {
        return decode_sfa_color(arena, prop_node);
    }
    for c in arena.children(prop_node) {
        if arena.is_element(c, "color") {
            if let Some(col) = decode_sfa_color(arena, c) {
                return Some(col);
            }
        }
        if arena.is_element(c, "angle-gradient") {
            if let Some(stops) = arena.first_child_element(c, "stops") {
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

fn decode_sfa_color(arena: &XmlArena, color_node: NodeId) -> Option<RgbaColor> {
    let to_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
    let a = arena.attr_f32(color_node, "a").unwrap_or(1.0);
    if let Some(w) = arena.attr_f32(color_node, "w") {
        let gray = to_u8(w);
        return Some(RgbaColor {
            r: gray,
            g: gray,
            b: gray,
            a: to_u8(a),
        });
    }
    let r = arena.attr_f32(color_node, "r")?;
    let g = arena.attr_f32(color_node, "g").unwrap_or(0.0);
    let b = arena.attr_f32(color_node, "b").unwrap_or(0.0);
    Some(RgbaColor {
        r: to_u8(r),
        g: to_u8(g),
        b: to_u8(b),
        a: to_u8(a),
    })
}

fn parse_para_style(arena: &XmlArena, node: NodeId) -> Pages09ParaStyle {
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
                    if extract_prop_color(arena, prop).is_some() {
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

fn parse_char_style(arena: &XmlArena, node: NodeId) -> Pages09CharStyle {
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

    if let Some(pm) = arena.first_child_element(node, "property-map") {
        for prop in arena.children(pm) {
            let plocal = match arena.element_names(prop) {
                Some((_, l)) => l,
                None => continue,
            };
            match plocal {
                "bold" => cs.bold = extract_prop_number(arena, prop).unwrap_or(0.0) != 0.0,
                "italic" => cs.italic = extract_prop_number(arena, prop).unwrap_or(0.0) != 0.0,
                "underline" => {
                    cs.underline = extract_prop_number(arena, prop).unwrap_or(0.0) != 0.0
                }
                "strikethru" | "word_strikethrough" => {
                    cs.strikethru = extract_prop_number(arena, prop).unwrap_or(0.0) != 0.0
                }
                "superscript" => {
                    cs.superscript = extract_prop_number(arena, prop).unwrap_or(0.0) > 0.0
                }
                "fontSize" => cs.font_size_pt = extract_prop_number(arena, prop),
                "fontColor" => cs.color = extract_prop_color(arena, prop),
                _ => {}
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

    let mut ls = Pages09LayoutStyle {
        id,
        ident,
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
                    }
                }
                "padding" => {
                    for pnode in arena.children(prop) {
                        let l = arena.attr_f32(pnode, "left").unwrap_or(8.0);
                        let t = arena.attr_f32(pnode, "top").unwrap_or(8.0);
                        let r = arena.attr_f32(pnode, "right").unwrap_or(8.0);
                        let b = arena.attr_f32(pnode, "bottom").unwrap_or(8.0);
                        ls.padding_pt = [l, t, r, b];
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
                "fill" => gs.fill_color = extract_prop_color(arena, prop),
                "stroke" => {
                    for sc in arena.children(prop) {
                        if arena.is_element(sc, "stroke") {
                            let w = arena.attr_f32(sc, "width").unwrap_or(0.0);
                            gs.stroke_width_pt = w;
                            if w > 0.0 {
                                gs.stroke_color = extract_prop_color(arena, sc);
                            }
                        }
                    }
                }
                "shadow" => {
                    for sh in arena.children(prop) {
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
                    for wc in arena.children(prop) {
                        let inline_wrap =
                            arena.attr_bool(wc, "inline-wrap-enabled").unwrap_or(true);
                        let margin = arena.attr_f32(wc, "margin").unwrap_or(10.0);
                        let wrap_dir = arena.attr(wc, "type").unwrap_or("around");
                        if !inline_wrap || wrap_dir == "none" {
                            gs.wrap_mode = TextWrapMode::NoneOverlay;
                        } else if wrap_dir == "above-below" || wrap_dir == "largest" {
                            gs.wrap_mode = TextWrapMode::AboveAndBelow { margin_pt: margin };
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

fn parse_single_drawable_shape(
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
    }))
}

fn parse_body_text_storage(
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
            "text-body" => parse_text_body(arena, c, doc),
            _ => {}
        }
    }
    Ok(())
}

fn parse_attachments(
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

fn parse_chart_info_node(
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

fn parse_equation_node(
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

fn parse_tabular_attachment(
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
    let mut row_count_seen = 0u32;
    if let Some(rows_el) = arena.first_child_element(grid_node, "rows") {
        for gr in arena.children(rows_el) {
            if arena.is_element(gr, "grid-row") {
                if row_count_seen == 0 {
                    default_row_height_pt = arena.attr_f32(gr, "height").unwrap_or(24.0);
                }
                row_count_seen += 1;
            }
        }
    }
    if rows == 0 {
        rows = row_count_seen.max(1);
    }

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

                let is_hdr = r < header_rows;
                let (val, align) = if clocal == "n"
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
                    (CellValue::Number(num), CellAlign::Right)
                } else if clocal == "f" {
                    let mut formula_val: Option<(CellValue, CellAlign)> = None;
                    if let Some(res_el) = arena.first_child_element(cell_el, "r") {
                        if let Some(rn) = arena.first_child_element(res_el, "rn") {
                            if let Some(n) = arena.attr(rn, "v").and_then(|s| s.parse::<f64>().ok())
                            {
                                formula_val = Some((CellValue::Number(n), CellAlign::Right));
                            }
                        } else if let Some(rt) = arena.first_child_element(res_el, "rt") {
                            if let Some(s) = arena.attr(rt, "s") {
                                formula_val =
                                    Some((CellValue::Text(s.to_string()), CellAlign::Auto));
                            }
                        } else if let Some(rb) = arena.first_child_element(res_el, "rb") {
                            if let Some(b) = arena.attr_bool(rb, "v") {
                                formula_val = Some((CellValue::Bool(b), CellAlign::Center));
                            }
                        }
                    }
                    formula_val.unwrap_or_else(|| {
                        let fallback = arena.collect_text_deep(cell_el).trim().to_string();
                        (CellValue::Text(fallback), CellAlign::Auto)
                    })
                } else {
                    let ct_child_str = arena
                        .first_child_element(cell_el, "ct")
                        .and_then(|ct| arena.attr(ct, "s"))
                        .map(|s| s.to_string());
                    let txt = ct_child_str
                        .or_else(|| arena.attr(cell_el, "v").map(|s| s.to_string()))
                        .unwrap_or_else(|| arena.collect_text_deep(cell_el).trim().to_string());
                    (CellValue::Text(txt), CellAlign::Auto)
                };

                cells.insert(
                    (r, c),
                    Pages09Cell {
                        value: val,
                        align,
                        is_header: is_hdr,
                        bold: is_hdr,
                    },
                );
            }
        }
    }

    while col_widths_pt.len() < cols as usize {
        col_widths_pt.push(120.0);
    }

    Ok(Some(Pages09Table {
        attachment_id: att_id.to_string(),
        name,
        rows,
        cols,
        header_rows,
        col_widths_pt,
        default_row_height_pt,
        cells,
        floating_pos_pt,
    }))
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

fn parse_image_attachment(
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

fn parse_footnotes(arena: &XmlArena, fn_container: NodeId, doc: &mut Pages09Document) {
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
    for pnode in arena.children(lnode) {
        if arena.is_element(pnode, "p") {
            paragraphs.push(parse_paragraph(arena, pnode));
        }
    }
    Pages09LayoutBlock {
        style_ref,
        paragraphs,
    }
}

fn parse_paragraph(arena: &XmlArena, pnode: NodeId) -> Pages09Paragraph {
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
