#![forbid(unsafe_code)]

use crate::extensions::{
    extract_ir_with_extensions, materialize_ir_with_extensions, InteropIrExtensions,
};
use crate::html5::{
    build_html5_stylesheet, parse_html_or_xhtml_with_ext_and_assets,
    render_ir_blocks_xhtml_with_ext, Html5ExportStats,
};
use crate::ir::{InteropBlock, InteropDocumentIr, InteropFootnote, InteropImage};
use crate::xml_pull::{
    escape_xml_attr, escape_xml_text, read_opc_ocf_zip, write_opc_ocf_zip, InteropError, XmlArena,
    XmlWriter, ZipOutEntry,
};
use pgx2_contracts::{fnv1a64_fingerprint, SecurityBudget};
use pgx2_model::{DocumentMode, PagesDocument};
use std::collections::BTreeMap;

/// Options controlling EPUB 3.3 metadata, asset externalization, cover image, and fixed-layout rendition.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubExportOptions {
    /// Optional title override (`dc:title`).
    pub title: Option<String>,
    /// Author metadata (`dc:creator`).
    pub author: String,
    /// Last-modified ISO-8601 UTC timestamp (`dcterms:modified`).
    pub modified_iso: String,
    /// Optional BCP-47 language override (`dc:language`).
    pub language: Option<String>,
    /// Optional cover image `(file_name, mime_type, bytes)` emitted with `properties="cover-image"`.
    pub cover_image: Option<(String, String, Vec<u8>)>,
    /// Externalize inline images to `OEBPS/images/*` manifest items instead of inline `data:` URIs.
    pub externalize_images: bool,
    /// Emit EPUB 3.3 fixed-layout rendition metadata (`rendition:layout=pre-paginated`).
    pub fixed_layout: bool,
}

impl Default for EpubExportOptions {
    fn default() -> Self {
        Self {
            title: None,
            author: "pgx2 Pure-Rust Engine".to_string(),
            modified_iso: "2026-12-27T00:00:00Z".to_string(),
            language: None,
            cover_image: None,
            externalize_images: true,
            fixed_layout: false,
        }
    }
}

impl EpubExportOptions {
    /// Sets the `dc:title` override.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the `dc:creator` author metadata.
    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }

    /// Sets the `dcterms:modified` ISO-8601 UTC timestamp.
    pub fn with_modified_iso(mut self, iso: impl Into<String>) -> Self {
        self.modified_iso = iso.into();
        self
    }

    /// Sets the `dc:language` override.
    pub fn with_language(mut self, lang: impl Into<String>) -> Self {
        self.language = Some(lang.into());
        self
    }

    /// Attaches a cover image emitted as `OEBPS/images/cover.<ext>` with `properties="cover-image"`.
    pub fn with_cover_image(
        mut self,
        file_name: impl Into<String>,
        mime_type: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Self {
        self.cover_image = Some((file_name.into(), mime_type.into(), bytes));
        self
    }

    /// Controls whether inline images are externalized into `OEBPS/images/*` archive assets.
    pub fn with_externalize_images(mut self, externalize: bool) -> Self {
        self.externalize_images = externalize;
        self
    }

    /// Enables or disables fixed-layout `rendition:layout=pre-paginated` EPUB output.
    pub fn with_fixed_layout(mut self, fixed: bool) -> Self {
        self.fixed_layout = fixed;
        self
    }
}

const EPUB_MIMETYPE: &[u8] = b"application/epub+zip";
const NS_XHTML: &str = "http://www.w3.org/1999/xhtml";
const NS_EPUB: &str = "http://www.idpf.org/2007/ops";
const NS_OPF: &str = "http://www.idpf.org/2007/opf";
const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
const NS_CONTAINER: &str = "urn:oasis:names:tc:opendocument:xmlns:container";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Epub3ExportStats {
    pub epub_bytes: usize,
    pub archive_entries: usize,
    pub chapter_count: usize,
    pub toc_entry_count: usize,
    pub has_mathml: bool,
    pub has_svg: bool,
}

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

pub struct Epub3Inspector;

impl Epub3Inspector {
    pub fn inspect(
        epub_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Epub3InspectionReport, InteropError> {
        budget.validate()?;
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

pub fn export_pages_to_epub3(
    doc: &mut PagesDocument,
    title_override: Option<&str>,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, Epub3ExportStats), InteropError> {
    let mut opts = EpubExportOptions::default();
    if let Some(t) = title_override {
        opts.title = Some(t.to_string());
    }
    export_pages_to_epub3_with_options(doc, &opts, budget)
}

/// Exports a [`PagesDocument`] to EPUB 3.3 using caller-supplied [`EpubExportOptions`].
#[doc(hidden)]
pub fn export_pages_to_epub3_with_options(
    doc: &mut PagesDocument,
    options: &EpubExportOptions,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, Epub3ExportStats), InteropError> {
    budget.validate()?;
    let mut effective = options.clone();
    if !effective.fixed_layout && doc.document_mode().ok() == Some(DocumentMode::PageLayout) {
        effective.fixed_layout = true;
    }
    let (mut ir, ext) = extract_ir_with_extensions(doc, effective.title.as_deref(), budget)?;
    if let Some(ref lang) = effective.language {
        if !lang.trim().is_empty() {
            ir.language = lang.trim().to_string();
        }
    }
    export_ir_to_epub3_with_options(&ir, &ext, &effective, budget)
}

pub fn export_ir_to_epub3(
    ir: &InteropDocumentIr,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, Epub3ExportStats), InteropError> {
    export_ir_to_epub3_with_options(
        ir,
        &InteropIrExtensions::default(),
        &EpubExportOptions::default(),
        budget,
    )
}

/// Exports [`InteropDocumentIr`] and [`InteropIrExtensions`] to EPUB 3.3 with [`EpubExportOptions`].
#[doc(hidden)]
pub fn export_ir_to_epub3_with_options(
    ir: &InteropDocumentIr,
    ext: &InteropIrExtensions,
    options: &EpubExportOptions,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, Epub3ExportStats), InteropError> {
    budget.validate()?;
    let effective_title = options
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&ir.title);
    let effective_lang = options
        .language
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&ir.language);

    let chapters = partition_ir_into_chapters_with_offsets(ir);
    let mut stats = Epub3ExportStats {
        chapter_count: chapters.len(),
        ..Epub3ExportStats::default()
    };

    let mut chapter_files: Vec<(String, String, Vec<u8>, bool, bool)> =
        Vec::with_capacity(chapters.len());
    let mut toc_entries: Vec<(String, String)> = Vec::new();
    let mut image_assets: Vec<(String, String, String, Vec<u8>)> = Vec::new();

    if let Some((ref cname, ref cmime, ref cbytes)) = options.cover_image {
        if !cbytes.is_empty() {
            budget.check_entry_bytes(cbytes.len())?;
            let ext_str = image_ext_from_mime_or_name(cmime, cname);
            let href = format!("images/cover.{}", ext_str);
            image_assets.push((
                "cover-image".to_string(),
                href,
                cmime.clone(),
                cbytes.clone(),
            ));
        }
    }

    let viewport_wh = if options.fixed_layout {
        Some((
            ir.page_setup.page_width_pt.max(72.0).round() as u32,
            ir.page_setup.page_height_pt.max(72.0).round() as u32,
        ))
    } else {
        None
    };

    for (idx, (ch_title, start_offset, ch_blocks)) in chapters.iter().enumerate() {
        let is_last = idx + 1 == chapters.len();
        let ch_fn = if is_last {
            ir.footnotes.as_slice()
        } else {
            &[]
        };
        let href = format!("chapter_{:03}.xhtml", idx + 1);
        let (xhtml_bytes, ch_stats) = build_chapter_xhtml_ext(
            effective_lang,
            ch_title,
            *start_offset,
            ch_blocks,
            ext,
            ch_fn,
            viewport_wh,
            options.externalize_images,
            &mut image_assets,
        );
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

    let book_hash = fnv1a64_fingerprint(effective_title.as_bytes());
    let book_uid = format!("urn:uuid:pgx2-{:016x}", book_hash);

    let mut entries = Vec::with_capacity(5 + chapter_files.len() + image_assets.len());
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
        build_epub_nav_xhtml(effective_title, effective_lang, &toc_entries),
    ));
    entries.push(ZipOutEntry::deflated(
        "OEBPS/content.opf",
        build_epub_opf_xml(
            effective_title,
            effective_lang,
            &book_uid,
            options,
            &chapter_files,
            &image_assets,
        ),
    ));
    for (_id, href, data, _, _) in chapter_files {
        entries.push(ZipOutEntry::deflated(format!("OEBPS/{}", href), data));
    }
    for (_id, href, _mime, bytes) in image_assets {
        entries.push(ZipOutEntry::stored(format!("OEBPS/{}", href), bytes));
    }

    stats.archive_entries = entries.len();
    let epub_bytes = write_opc_ocf_zip(&entries, budget)?;
    stats.epub_bytes = epub_bytes.len();
    Ok((epub_bytes, stats))
}

fn image_ext_from_mime_or_name(mime: &str, name: &str) -> &'static str {
    let ml = mime.to_ascii_lowercase();
    let nl = name.to_ascii_lowercase();
    if ml.contains("jpeg") || nl.ends_with(".jpg") || nl.ends_with(".jpeg") {
        "jpg"
    } else if ml.contains("gif") || nl.ends_with(".gif") {
        "gif"
    } else if ml.contains("svg") || nl.ends_with(".svg") {
        "svg"
    } else if ml.contains("webp") || nl.ends_with(".webp") {
        "webp"
    } else {
        "png"
    }
}

fn mime_from_path(path: &str) -> &'static str {
    let low = path.to_ascii_lowercase();
    if low.ends_with(".jpg") || low.ends_with(".jpeg") {
        "image/jpeg"
    } else if low.ends_with(".gif") {
        "image/gif"
    } else if low.ends_with(".svg") {
        "image/svg+xml"
    } else if low.ends_with(".webp") {
        "image/webp"
    } else {
        "image/png"
    }
}

fn partition_ir_into_chapters_with_offsets(
    ir: &InteropDocumentIr,
) -> Vec<(String, usize, Vec<InteropBlock>)> {
    let mut chapters: Vec<(String, usize, Vec<InteropBlock>)> = Vec::new();
    let mut cur_title = ir.title.clone();
    let mut cur_start = 0usize;
    let mut cur_blocks: Vec<InteropBlock> = Vec::new();

    for (idx, block) in ir.blocks.iter().enumerate() {
        if let InteropBlock::Heading { level: 1, spans } = block {
            let h1_text: String = spans.iter().map(|s| s.text.as_str()).collect();
            let clean_h1 = h1_text.trim();
            if !cur_blocks.is_empty() {
                chapters.push((
                    cur_title.clone(),
                    cur_start,
                    std::mem::take(&mut cur_blocks),
                ));
                cur_start = idx;
            }
            if !clean_h1.is_empty() {
                cur_title = clean_h1.to_string();
            }
        }
        cur_blocks.push(block.clone());
    }

    if !cur_blocks.is_empty() || chapters.is_empty() {
        chapters.push((cur_title, cur_start, cur_blocks));
    }
    chapters
}

#[allow(clippy::too_many_arguments)]
fn build_chapter_xhtml_ext(
    lang: &str,
    chapter_title: &str,
    block_offset: usize,
    blocks: &[InteropBlock],
    ext: &InteropIrExtensions,
    footnotes: &[InteropFootnote],
    viewport_wh: Option<(u32, u32)>,
    externalize_images: bool,
    image_assets: &mut Vec<(String, String, String, Vec<u8>)>,
) -> (Vec<u8>, Html5ExportStats) {
    let mut stats = Html5ExportStats::default();
    let mut body_buf = String::with_capacity(4096);
    render_ir_blocks_xhtml_with_ext(
        blocks,
        block_offset,
        ext,
        true,
        &mut |im: &InteropImage| {
            if !externalize_images || im.bytes.is_empty() {
                return None;
            }
            let seq = image_assets.len() + 1;
            let ext_str = image_ext_from_mime_or_name(&im.mime_type, &im.file_name);
            let href = format!("images/img_{:03}.{}", seq, ext_str);
            image_assets.push((
                format!("img{:03}", seq),
                href.clone(),
                im.mime_type.clone(),
                im.bytes.clone(),
            ));
            Some(href)
        },
        &mut body_buf,
        &mut stats,
    );

    let viewport_meta = match viewport_wh {
        Some((w, h)) => format!(
            "<meta name=\"viewport\" content=\"width={}, height={}\"/>\n",
            w, h
        ),
        None => String::new(),
    };

    let mut xhtml = String::with_capacity(body_buf.len() + 1024);
    xhtml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n");
    xhtml.push_str(&format!(
        "<html xmlns=\"{}\" xmlns:epub=\"{}\" xml:lang=\"{}\" lang=\"{}\">\n<head>\n<meta charset=\"UTF-8\"/>\n{}<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"styles.css\"/>\n</head>\n<body>\n<article class=\"pgx2-article\">\n",
        NS_XHTML,
        NS_EPUB,
        escape_xml_attr(lang),
        escape_xml_attr(lang),
        viewport_meta,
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
    options: &EpubExportOptions,
    chapters: &[(String, String, Vec<u8>, bool, bool)],
    image_assets: &[(String, String, String, Vec<u8>)],
) -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    let pkg_attrs: &[(&str, &str)] = if options.fixed_layout {
        &[
            ("xmlns", NS_OPF),
            ("version", "3.0"),
            ("unique-identifier", "pub-id"),
            ("xml:lang", lang),
            ("prefix", "rendition: http://www.idpf.org/vocab/rendition/#"),
        ]
    } else {
        &[
            ("xmlns", NS_OPF),
            ("version", "3.0"),
            ("unique-identifier", "pub-id"),
            ("xml:lang", lang),
        ]
    };
    w.open_tag("package", pkg_attrs);
    w.open_tag("metadata", &[("xmlns:dc", NS_DC)]);
    w.text_elem("dc:identifier", &[("id", "pub-id")], uid);
    w.text_elem("dc:title", &[], title);
    w.text_elem("dc:language", &[], lang);
    let author = if options.author.trim().is_empty() {
        "pgx2 Pure-Rust Engine"
    } else {
        options.author.trim()
    };
    w.text_elem("dc:creator", &[], author);
    let modified = if options.modified_iso.trim().is_empty() {
        "2026-12-27T00:00:00Z"
    } else {
        options.modified_iso.trim()
    };
    w.text_elem("meta", &[("property", "dcterms:modified")], modified);
    if options.fixed_layout {
        w.text_elem("meta", &[("property", "rendition:layout")], "pre-paginated");
        w.text_elem("meta", &[("property", "rendition:orientation")], "auto");
        w.text_elem("meta", &[("property", "rendition:spread")], "auto");
    }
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
    for (id, href, mime, _) in image_assets {
        if id == "cover-image" {
            w.empty_tag(
                "item",
                &[
                    ("id", id),
                    ("href", href),
                    ("media-type", mime),
                    ("properties", "cover-image"),
                ],
            );
        } else {
            w.empty_tag("item", &[("id", id), ("href", href), ("media-type", mime)]);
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

fn resolve_relative_epub_path(base_dir: &str, rel_href: &str) -> Option<String> {
    let clean_href = rel_href.split('#').next().unwrap_or(rel_href);
    let clean_href = clean_href.split('?').next().unwrap_or(clean_href);
    if clean_href.is_empty() || clean_href.contains(':') {
        return None;
    }
    let mut segments: Vec<&str> = Vec::new();
    if !clean_href.starts_with('/') {
        for seg in base_dir.split('/') {
            if !seg.is_empty() && seg != "." {
                segments.push(seg);
            }
        }
    }
    for seg in clean_href.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            segments.pop()?;
        } else {
            segments.push(seg);
        }
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

pub fn import_epub3_to_pages(
    epub_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    budget.validate()?;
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
    let mut merged_ext = InteropIrExtensions::default();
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
                        let ch_dir = ch_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                        let (ch_ir, ch_ext) = parse_html_or_xhtml_with_ext_and_assets(
                            ch_str,
                            false,
                            &|src: &str| {
                                let resolved = resolve_relative_epub_path(ch_dir, src)?;
                                let img_bytes = parts.get(&resolved)?;
                                if budget.check_entry_bytes(img_bytes.len()).is_err() {
                                    return None;
                                }
                                Some((mime_from_path(&resolved).to_string(), img_bytes.clone()))
                            },
                            budget,
                        )?;
                        let base_offset = merged.blocks.len();
                        for ((bidx, sidx), se) in ch_ext.span_ext {
                            merged_ext.span_ext.insert((base_offset + bidx, sidx), se);
                        }
                        for (bidx, be) in ch_ext.block_ext {
                            merged_ext.block_ext.insert(base_offset + bidx, be);
                        }
                        merged.blocks.extend(ch_ir.blocks);
                        merged.footnotes.extend(ch_ir.footnotes);
                    }
                }
            }
        }
    }

    materialize_ir_with_extensions(&merged, &merged_ext, budget)
}
