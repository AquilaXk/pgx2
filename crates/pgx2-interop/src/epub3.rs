#![forbid(unsafe_code)]

use crate::html5::{
    build_html5_stylesheet, parse_html_or_xhtml_into_ir, render_ir_blocks_xhtml, Html5ExportStats,
};
use crate::ir::{InteropBlock, InteropDocumentIr, InteropFootnote};
use crate::xml_pull::{
    escape_xml_attr, escape_xml_text, read_opc_ocf_zip, write_opc_ocf_zip, InteropError, XmlArena,
    XmlWriter, ZipOutEntry,
};
use pgx2_contracts::{fnv1a64_fingerprint, SecurityBudget};
use pgx2_model::PagesDocument;
use std::collections::BTreeMap;

const EPUB_MIMETYPE: &[u8] = b"application/epub+zip";
const NS_XHTML: &str = "http://www.w3.org/1999/xhtml";
const NS_EPUB: &str = "http://www.idpf.org/2007/ops";
const NS_OPF: &str = "http://www.idpf.org/2007/opf";
const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
const NS_CONTAINER: &str = "urn:oasis:names:tc:opendocument:xmlns:container";

/// Represents `Epub3ExportStats` (epub 3 export stats) in `epub3`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Epub3ExportStats {
    pub epub_bytes: usize,
    pub archive_entries: usize,
    pub chapter_count: usize,
    pub toc_entry_count: usize,
    pub has_mathml: bool,
    pub has_svg: bool,
}

/// Represents `Epub3InspectionReport` (epub 3 inspection report) in `epub3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Epub3InspectionReport {
    pub valid_ocf_mimetype_header: bool,
    pub opf_path: String,
    pub package_version: String,
    pub title: String,
    pub language: String,
    pub identifier: String,
    pub manifest_item_count: usize,
    pub spine_chapter_count: usize,
    pub has_nav_document: bool,
    pub extracted_text: String,
}

/// Represents `Epub3Inspector` (epub 3 inspector) in `epub3`.
pub struct Epub3Inspector;

impl Epub3Inspector {
    /// Executes `inspect` on `Epub3Inspector`.
    pub fn inspect(
        epub_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Epub3InspectionReport, InteropError> {
        let valid_ocf_mimetype_header = verify_ocf_uncompressed_mimetype(epub_bytes);
        if !valid_ocf_mimetype_header {
            return Err(InteropError::InvalidEpubContainer(
                "entry #0 must be uncompressed mimetype 'application/epub+zip' at offset 30..58"
                    .to_string(),
            ));
        }

        let parts = read_opc_ocf_zip(epub_bytes, budget)?;
        let container_bytes = parts.get("META-INF/container.xml").ok_or_else(|| {
            InteropError::MissingArchivePart("META-INF/container.xml".to_string())
        })?;
        let container_str = std::str::from_utf8(container_bytes).map_err(|_| {
            InteropError::MalformedXml("non-UTF-8 META-INF/container.xml".to_string())
        })?;
        let container_arena = XmlArena::parse_xml(container_str, false, budget)?;
        let rootfile_id = container_arena
            .find_first_local(container_arena.root, "rootfile")
            .ok_or_else(|| {
                InteropError::InvalidEpubContainer(
                    "missing <rootfile> in container.xml".to_string(),
                )
            })?;
        let opf_path = container_arena
            .node(rootfile_id)
            .attr("full-path")
            .ok_or_else(|| {
                InteropError::InvalidEpubContainer("missing full-path on <rootfile>".to_string())
            })?
            .to_string();

        let opf_bytes = parts
            .get(&opf_path)
            .ok_or_else(|| InteropError::MissingArchivePart(opf_path.clone()))?;
        let opf_str = std::str::from_utf8(opf_bytes)
            .map_err(|_| InteropError::MalformedXml("non-UTF-8 OPF package".to_string()))?;
        let opf_arena = XmlArena::parse_xml(opf_str, false, budget)?;

        let pkg_id = opf_arena
            .find_first_local(opf_arena.root, "package")
            .ok_or_else(|| {
                InteropError::InvalidEpubContainer("missing <package> root in OPF".to_string())
            })?;
        let package_version = opf_arena
            .node(pkg_id)
            .attr("version")
            .unwrap_or("")
            .to_string();

        let title = opf_arena
            .find_first_local(pkg_id, "title")
            .map(|n| opf_arena.collect_text(n).trim().to_string())
            .unwrap_or_default();
        let language = opf_arena
            .find_first_local(pkg_id, "language")
            .map(|n| opf_arena.collect_text(n).trim().to_string())
            .unwrap_or_default();
        let identifier = opf_arena
            .find_first_local(pkg_id, "identifier")
            .map(|n| opf_arena.collect_text(n).trim().to_string())
            .unwrap_or_default();

        let opf_dir = opf_path
            .rsplit_once('/')
            .map(|(d, _)| format!("{}/", d))
            .unwrap_or_default();

        let mut manifest_map: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut has_nav_document = false;
        if let Some(man_id) = opf_arena.find_first_local(pkg_id, "manifest") {
            for &ch in opf_arena.children_of(man_id) {
                let n = opf_arena.node(ch);
                if n.is_element_local("item") {
                    if let (Some(id), Some(href)) = (n.attr("id"), n.attr("href")) {
                        let props = n.attr("properties").unwrap_or("").to_string();
                        if props.split_whitespace().any(|p| p == "nav") {
                            let nav_full = resolve_opf_href(&opf_dir, href);
                            if let Some(nav_b) = parts.get(&nav_full) {
                                if let Ok(nav_s) = std::str::from_utf8(nav_b) {
                                    if XmlArena::parse_xml(nav_s, false, budget).is_ok() {
                                        has_nav_document = true;
                                    }
                                }
                            }
                        }
                        manifest_map.insert(id.to_string(), (href.to_string(), props));
                    }
                }
            }
        }

        let mut spine_hrefs = Vec::new();
        if let Some(sp_id) = opf_arena.find_first_local(pkg_id, "spine") {
            for &ch in opf_arena.children_of(sp_id) {
                let n = opf_arena.node(ch);
                if n.is_element_local("itemref") {
                    if let Some(idref) = n.attr("idref") {
                        let (href, _) = manifest_map.get(idref).ok_or_else(|| {
                            InteropError::InvalidEpubContainer(format!(
                                "unresolved spine idref '{}'",
                                idref
                            ))
                        })?;
                        spine_hrefs.push(resolve_opf_href(&opf_dir, href));
                    }
                }
            }
        }

        let mut chapter_texts = Vec::new();
        for ch_path in &spine_hrefs {
            let ch_bytes = parts
                .get(ch_path)
                .ok_or_else(|| InteropError::MissingArchivePart(ch_path.clone()))?;
            let ch_str = std::str::from_utf8(ch_bytes).map_err(|_| {
                InteropError::MalformedXml(format!("non-UTF-8 XHTML chapter {}", ch_path))
            })?;
            let ch_arena = XmlArena::parse_xml(ch_str, false, budget)?;
            if let Some(body_id) = ch_arena.find_first_local(ch_arena.root, "body") {
                let t = ch_arena.collect_text(body_id).trim().to_string();
                if !t.is_empty() {
                    chapter_texts.push(t);
                }
            }
        }

        Ok(Epub3InspectionReport {
            valid_ocf_mimetype_header,
            opf_path,
            package_version,
            title,
            language,
            identifier,
            manifest_item_count: manifest_map.len(),
            spine_chapter_count: spine_hrefs.len(),
            has_nav_document,
            extracted_text: chapter_texts.join("\n"),
        })
    }
}

/// Computes or performs `verify_ocf_uncompressed_mimetype` in `epub3`.
pub fn verify_ocf_uncompressed_mimetype(epub_bytes: &[u8]) -> bool {
    if epub_bytes.len() < 58 {
        return false;
    }
    if epub_bytes[0..4] != [0x50, 0x4B, 0x03, 0x04] {
        return false;
    }
    let method = u16::from_le_bytes([epub_bytes[8], epub_bytes[9]]);
    let name_len = u16::from_le_bytes([epub_bytes[26], epub_bytes[27]]);
    let extra_len = u16::from_le_bytes([epub_bytes[28], epub_bytes[29]]);
    method == 0
        && name_len == 8
        && extra_len == 0
        && &epub_bytes[30..38] == b"mimetype"
        && &epub_bytes[38..58] == EPUB_MIMETYPE
}

fn resolve_opf_href(opf_dir: &str, href: &str) -> String {
    if href.starts_with('/') {
        href.trim_start_matches('/').to_string()
    } else {
        format!("{}{}", opf_dir, href)
    }
}

/// Computes or performs `export_pages_to_epub3` in `epub3`.
pub fn export_pages_to_epub3(
    doc: &mut PagesDocument,
    title_override: Option<&str>,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, Epub3ExportStats), InteropError> {
    let ir = InteropDocumentIr::extract_from_pages(doc, title_override, budget)?;
    export_ir_to_epub3(&ir, budget)
}

/// Computes or performs `export_ir_to_epub3` in `epub3`.
pub fn export_ir_to_epub3(
    ir: &InteropDocumentIr,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, Epub3ExportStats), InteropError> {
    let chapters = partition_ir_into_chapters(ir);
    let mut stats = Epub3ExportStats {
        chapter_count: chapters.len(),
        ..Epub3ExportStats::default()
    };

    let mut chapter_files: Vec<(String, String, Vec<u8>, bool, bool)> =
        Vec::with_capacity(chapters.len());
    let mut toc_entries: Vec<(String, String)> = Vec::new();

    for (idx, (ch_title, ch_blocks)) in chapters.iter().enumerate() {
        let is_last = idx + 1 == chapters.len();
        let ch_fn = if is_last {
            ir.footnotes.as_slice()
        } else {
            &[]
        };
        let href = format!("chapter_{:03}.xhtml", idx + 1);
        let (xhtml_bytes, ch_stats) = build_chapter_xhtml(&ir.language, ch_title, ch_blocks, ch_fn);
        let ch_math = ch_stats.mathml_equation_count > 0;
        let ch_svg = ch_stats.svg_chart_count > 0;
        if ch_math {
            stats.has_mathml = true;
        }
        if ch_svg {
            stats.has_svg = true;
        }
        toc_entries.push((href.clone(), ch_title.clone()));
        chapter_files.push((
            format!("ch{:03}", idx + 1),
            href,
            xhtml_bytes,
            ch_math,
            ch_svg,
        ));
    }
    stats.toc_entry_count = toc_entries.len();

    let book_hash = fnv1a64_fingerprint(ir.title.as_bytes());
    let book_uid = format!("urn:uuid:pgx2-{:016x}", book_hash);

    let mut entries = Vec::with_capacity(5 + chapter_files.len());
    entries.push(ZipOutEntry::stored("mimetype", EPUB_MIMETYPE.to_vec()));
    entries.push(ZipOutEntry::deflated(
        "META-INF/container.xml",
        build_epub_container_xml(),
    ));
    entries.push(ZipOutEntry::deflated(
        "OEBPS/styles.css",
        build_html5_stylesheet(ir).into_bytes(),
    ));
    entries.push(ZipOutEntry::deflated(
        "OEBPS/nav.xhtml",
        build_epub_nav_xhtml(&ir.title, &ir.language, &toc_entries),
    ));
    entries.push(ZipOutEntry::deflated(
        "OEBPS/content.opf",
        build_epub_opf_xml(&ir.title, &ir.language, &book_uid, &chapter_files),
    ));
    for (_id, href, data, _, _) in chapter_files {
        entries.push(ZipOutEntry::deflated(format!("OEBPS/{}", href), data));
    }

    stats.archive_entries = entries.len();
    let epub_bytes = write_opc_ocf_zip(&entries, budget)?;
    stats.epub_bytes = epub_bytes.len();
    Ok((epub_bytes, stats))
}

fn partition_ir_into_chapters(ir: &InteropDocumentIr) -> Vec<(String, Vec<InteropBlock>)> {
    let mut chapters: Vec<(String, Vec<InteropBlock>)> = Vec::new();
    let mut cur_title = ir.title.clone();
    let mut cur_blocks: Vec<InteropBlock> = Vec::new();

    for block in &ir.blocks {
        if let InteropBlock::Heading { level: 1, spans } = block {
            let h1_text: String = spans.iter().map(|s| s.text.as_str()).collect();
            let clean_h1 = h1_text.trim();
            if !cur_blocks.is_empty() {
                chapters.push((cur_title.clone(), std::mem::take(&mut cur_blocks)));
            }
            if !clean_h1.is_empty() {
                cur_title = clean_h1.to_string();
            }
        }
        cur_blocks.push(block.clone());
    }

    if !cur_blocks.is_empty() || chapters.is_empty() {
        chapters.push((cur_title, cur_blocks));
    }
    chapters
}

fn build_chapter_xhtml(
    lang: &str,
    chapter_title: &str,
    blocks: &[InteropBlock],
    footnotes: &[InteropFootnote],
) -> (Vec<u8>, Html5ExportStats) {
    let mut stats = Html5ExportStats::default();
    let mut body_buf = String::with_capacity(4096);
    render_ir_blocks_xhtml(blocks, true, &mut body_buf, &mut stats);

    let mut xhtml = String::with_capacity(body_buf.len() + 1024);
    xhtml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n");
    xhtml.push_str(&format!(
        "<html xmlns=\"{}\" xmlns:epub=\"{}\" xml:lang=\"{}\" lang=\"{}\">\n<head>\n<meta charset=\"UTF-8\"/>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"styles.css\"/>\n</head>\n<body>\n<article class=\"pgx2-article\">\n",
        NS_XHTML,
        NS_EPUB,
        escape_xml_attr(lang),
        escape_xml_attr(lang),
        escape_xml_text(chapter_title)
    ));
    if body_buf.trim().is_empty() {
        xhtml.push_str("<p>&#160;</p>\n");
    } else {
        xhtml.push_str(&body_buf);
    }
    xhtml.push_str("</article>\n");

    if !footnotes.is_empty() {
        xhtml.push_str(
            "<aside epub:type=\"endnotes\" role=\"doc-endnotes\" class=\"pgx2-footnotes\">\n<ol>\n",
        );
        for f in footnotes {
            xhtml.push_str(&format!(
                "<li id=\"fn-{}\"><span class=\"fn-body\">{}</span> <a href=\"#fnref-{}\" role=\"doc-backlink\" class=\"fn-back\">\u{21A9}</a></li>\n",
                f.number,
                escape_xml_text(&f.text),
                f.number
            ));
        }
        xhtml.push_str("</ol>\n</aside>\n");
    }

    xhtml.push_str("</body>\n</html>\n");
    (xhtml.into_bytes(), stats)
}

fn build_epub_container_xml() -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("container", &[("version", "1.0"), ("xmlns", NS_CONTAINER)]);
    w.open_tag("rootfiles", &[]);
    w.empty_tag(
        "rootfile",
        &[
            ("full-path", "OEBPS/content.opf"),
            ("media-type", "application/oebps-package+xml"),
        ],
    );
    w.close_tag("rootfiles");
    w.close_tag("container");
    w.into_bytes()
}

fn build_epub_nav_xhtml(title: &str, lang: &str, toc_entries: &[(String, String)]) -> Vec<u8> {
    let mut s = String::with_capacity(2048);
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n");
    s.push_str(&format!(
        "<html xmlns=\"{}\" xmlns:epub=\"{}\" xml:lang=\"{}\" lang=\"{}\">\n<head>\n<meta charset=\"UTF-8\"/>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"styles.css\"/>\n</head>\n<body>\n<nav epub:type=\"toc\" role=\"doc-toc\" id=\"toc\">\n<h1>{}</h1>\n<ol>\n",
        NS_XHTML,
        NS_EPUB,
        escape_xml_attr(lang),
        escape_xml_attr(lang),
        escape_xml_text(title),
        escape_xml_text(title)
    ));
    for (href, label) in toc_entries {
        s.push_str(&format!(
            "<li><a href=\"{}\">{}</a></li>\n",
            escape_xml_attr(href),
            escape_xml_text(label)
        ));
    }
    s.push_str("</ol>\n</nav>\n</body>\n</html>\n");
    s.into_bytes()
}

fn build_epub_opf_xml(
    title: &str,
    lang: &str,
    uid: &str,
    chapters: &[(String, String, Vec<u8>, bool, bool)],
) -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag(
        "package",
        &[
            ("xmlns", NS_OPF),
            ("version", "3.0"),
            ("unique-identifier", "pub-id"),
            ("xml:lang", lang),
        ],
    );
    w.open_tag("metadata", &[("xmlns:dc", NS_DC)]);
    w.text_elem("dc:identifier", &[("id", "pub-id")], uid);
    w.text_elem("dc:title", &[], title);
    w.text_elem("dc:language", &[], lang);
    w.text_elem("dc:creator", &[], "pgx2 Clean-Room Engine");
    w.text_elem(
        "meta",
        &[("property", "dcterms:modified")],
        "2026-12-24T00:00:00Z",
    );
    w.close_tag("metadata");

    w.open_tag("manifest", &[]);
    w.empty_tag(
        "item",
        &[
            ("id", "css"),
            ("href", "styles.css"),
            ("media-type", "text/css"),
        ],
    );
    w.empty_tag(
        "item",
        &[
            ("id", "nav"),
            ("href", "nav.xhtml"),
            ("media-type", "application/xhtml+xml"),
            ("properties", "nav"),
        ],
    );
    for (id, href, _, has_math, has_svg) in chapters {
        let props = match (*has_math, *has_svg) {
            (true, true) => Some("mathml svg"),
            (true, false) => Some("mathml"),
            (false, true) => Some("svg"),
            (false, false) => None,
        };
        if let Some(p) = props {
            w.empty_tag(
                "item",
                &[
                    ("id", id),
                    ("href", href),
                    ("media-type", "application/xhtml+xml"),
                    ("properties", p),
                ],
            );
        } else {
            w.empty_tag(
                "item",
                &[
                    ("id", id),
                    ("href", href),
                    ("media-type", "application/xhtml+xml"),
                ],
            );
        }
    }
    w.close_tag("manifest");

    w.open_tag("spine", &[]);
    for (id, _, _, _, _) in chapters {
        w.empty_tag("itemref", &[("idref", id)]);
    }
    w.close_tag("spine");
    w.close_tag("package");
    w.into_bytes()
}

/// Computes or performs `import_epub3_to_pages` in `epub3`.
pub fn import_epub3_to_pages(
    epub_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    if !verify_ocf_uncompressed_mimetype(epub_bytes) {
        return Err(InteropError::InvalidEpubContainer(
            "invalid or compressed mimetype header in EPUB".to_string(),
        ));
    }
    let parts = read_opc_ocf_zip(epub_bytes, budget)?;
    let container_bytes = parts
        .get("META-INF/container.xml")
        .ok_or_else(|| InteropError::MissingArchivePart("META-INF/container.xml".to_string()))?;
    let container_str = std::str::from_utf8(container_bytes)
        .map_err(|_| InteropError::MalformedXml("non-UTF-8 container.xml".to_string()))?;
    let container_arena = XmlArena::parse_xml(container_str, false, budget)?;
    let rf_id = container_arena
        .find_first_local(container_arena.root, "rootfile")
        .ok_or_else(|| InteropError::InvalidEpubContainer("missing rootfile".to_string()))?;
    let opf_path = container_arena
        .node(rf_id)
        .attr("full-path")
        .ok_or_else(|| InteropError::InvalidEpubContainer("missing full-path".to_string()))?;

    let opf_bytes = parts
        .get(opf_path)
        .ok_or_else(|| InteropError::MissingArchivePart(opf_path.to_string()))?;
    let opf_str = std::str::from_utf8(opf_bytes)
        .map_err(|_| InteropError::MalformedXml("non-UTF-8 OPF".to_string()))?;
    let opf_arena = XmlArena::parse_xml(opf_str, false, budget)?;
    let pkg_id = opf_arena
        .find_first_local(opf_arena.root, "package")
        .ok_or_else(|| InteropError::InvalidEpubContainer("missing package".to_string()))?;

    let opf_dir = opf_path
        .rsplit_once('/')
        .map(|(d, _)| format!("{}/", d))
        .unwrap_or_default();

    let mut manifest_hrefs: BTreeMap<String, String> = BTreeMap::new();
    if let Some(man_id) = opf_arena.find_first_local(pkg_id, "manifest") {
        for &ch in opf_arena.children_of(man_id) {
            let n = opf_arena.node(ch);
            if n.is_element_local("item") {
                if let (Some(id), Some(href)) = (n.attr("id"), n.attr("href")) {
                    manifest_hrefs.insert(id.to_string(), resolve_opf_href(&opf_dir, href));
                }
            }
        }
    }

    let mut merged = InteropDocumentIr::default();
    if let Some(t_id) = opf_arena.find_first_local(pkg_id, "title") {
        let t = opf_arena.collect_text(t_id).trim().to_string();
        if !t.is_empty() {
            merged.title = t;
        }
    }

    if let Some(sp_id) = opf_arena.find_first_local(pkg_id, "spine") {
        for &ch in opf_arena.children_of(sp_id) {
            if let Some(idref) = opf_arena.node(ch).attr("idref") {
                if let Some(ch_path) = manifest_hrefs.get(idref) {
                    if let Some(ch_bytes) = parts.get(ch_path) {
                        let ch_str = std::str::from_utf8(ch_bytes).map_err(|_| {
                            InteropError::MalformedXml("non-UTF-8 XHTML chapter".to_string())
                        })?;
                        let ch_ir = parse_html_or_xhtml_into_ir(ch_str, false, budget)?;
                        merged.blocks.extend(ch_ir.blocks);
                        merged.footnotes.extend(ch_ir.footnotes);
                    }
                }
            }
        }
    }

    merged.materialize_into_pages(budget)
}
