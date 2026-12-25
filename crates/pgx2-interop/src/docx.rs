#![forbid(unsafe_code)]

use crate::ir::{
    InteropBlock, InteropDocumentIr, InteropEquation, InteropFootnote, InteropImage, InteropSpan,
    InteropTable, InteropTableCell,
};
use crate::xml_pull::{
    escape_xml_attr, escape_xml_text, read_opc_ocf_zip, write_opc_ocf_zip, InteropError, XmlArena,
    XmlNodeId, XmlNodeKind, XmlWriter, ZipOutEntry,
};
use pgx2_contracts::SecurityBudget;
use pgx2_equation::{parse_latex_equation, DelimiterKind, MathNode};
use pgx2_model::{CellAlign, PagesDocument, TextAlignment};
use std::collections::BTreeMap;

const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const NS_WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const NS_PKG_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// Represents `DocxExportStats` (docx export stats) in `docx`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DocxExportStats {
    pub docx_bytes: usize,
    pub archive_entries: usize,
    pub paragraph_count: usize,
    pub table_count: usize,
    pub equation_count: usize,
    pub hyperlink_count: usize,
    pub footnote_count: usize,
    pub media_count: usize,
}

/// Represents `DocxInspectionReport` (docx inspection report) in `docx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocxInspectionReport {
    pub archive_entries: usize,
    pub has_content_types: bool,
    pub has_root_rels: bool,
    pub has_styles: bool,
    pub paragraph_count: usize,
    pub table_count: usize,
    pub omml_equation_count: usize,
    pub hyperlink_count: usize,
    pub footnote_count: usize,
    pub extracted_text: String,
}

/// Represents `DocxInspector` (docx inspector) in `docx`.
pub struct DocxInspector;

impl DocxInspector {
    /// Executes `inspect` on `DocxInspector`.
    pub fn inspect(
        docx_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<DocxInspectionReport, InteropError> {
        let parts = read_opc_ocf_zip(docx_bytes, budget)?;
        let has_content_types = parts.contains_key("[Content_Types].xml");
        let has_root_rels = parts.contains_key("_rels/.rels");
        let has_styles = parts.contains_key("word/styles.xml");

        let doc_bytes = parts
            .get("word/document.xml")
            .ok_or_else(|| InteropError::MissingArchivePart("word/document.xml".to_string()))?;
        let doc_xml = std::str::from_utf8(doc_bytes)
            .map_err(|_| InteropError::MalformedXml("non-UTF-8 word/document.xml".to_string()))?;
        let arena = XmlArena::parse_xml(doc_xml, false, budget)?;

        let mut p_nodes = Vec::new();
        arena.find_all_local(arena.root, "p", &mut p_nodes);
        let mut tbl_nodes = Vec::new();
        arena.find_all_local(arena.root, "tbl", &mut tbl_nodes);
        let mut eq_nodes = Vec::new();
        arena.find_all_local(arena.root, "oMath", &mut eq_nodes);
        let mut link_nodes = Vec::new();
        arena.find_all_local(arena.root, "hyperlink", &mut link_nodes);
        let mut fn_ref_nodes = Vec::new();
        arena.find_all_local(arena.root, "footnoteReference", &mut fn_ref_nodes);

        let mut text_lines = Vec::new();
        for pid in &p_nodes {
            let txt = arena.collect_text(*pid);
            if !txt.trim().is_empty() {
                text_lines.push(txt);
            }
        }

        Ok(DocxInspectionReport {
            archive_entries: parts.len(),
            has_content_types,
            has_root_rels,
            has_styles,
            paragraph_count: p_nodes.len(),
            table_count: tbl_nodes.len(),
            omml_equation_count: eq_nodes.len(),
            hyperlink_count: link_nodes.len(),
            footnote_count: fn_ref_nodes.len(),
            extracted_text: text_lines.join("\n"),
        })
    }
}

/// Computes or performs `export_pages_to_docx` in `docx`.
pub fn export_pages_to_docx(
    doc: &mut PagesDocument,
    title_override: Option<&str>,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, DocxExportStats), InteropError> {
    let ir = InteropDocumentIr::extract_from_pages(doc, title_override, budget)?;
    export_ir_to_docx(&ir, budget)
}

/// Computes or performs `export_ir_to_docx` in `docx`.
pub fn export_ir_to_docx(
    ir: &InteropDocumentIr,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, DocxExportStats), InteropError> {
    let mut stats = DocxExportStats {
        footnote_count: ir.footnotes.len(),
        ..DocxExportStats::default()
    };

    let mut rels: Vec<(String, &'static str, String, bool)> = vec![
        (
            "rId1".to_string(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
            "styles.xml".to_string(),
            false,
        ),
        (
            "rId2".to_string(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering",
            "numbering.xml".to_string(),
            false,
        ),
    ];
    let mut next_rid = 3usize;

    let has_footnotes = !ir.footnotes.is_empty();
    if has_footnotes {
        rels.push((
            format!("rId{}", next_rid),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes",
            "footnotes.xml".to_string(),
            false,
        ));
        next_rid += 1;
    }

    let mut header_rid: Option<String> = None;
    if !ir.header_text.trim().is_empty() {
        let rid = format!("rId{}", next_rid);
        next_rid += 1;
        rels.push((
            rid.clone(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header",
            "header1.xml".to_string(),
            false,
        ));
        header_rid = Some(rid);
    }

    let mut footer_rid: Option<String> = None;
    if !ir.footer_text.trim().is_empty() {
        let rid = format!("rId{}", next_rid);
        next_rid += 1;
        rels.push((
            rid.clone(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer",
            "footer1.xml".to_string(),
            false,
        ));
        footer_rid = Some(rid);
    }

    let mut media_parts: Vec<(String, String, Vec<u8>)> = Vec::new();
    let mut doc_w = XmlWriter::with_xml_declaration();
    doc_w.open_tag(
        "w:document",
        &[
            ("xmlns:w", NS_W),
            ("xmlns:r", NS_R),
            ("xmlns:m", NS_M),
            ("xmlns:wp", NS_WP),
            ("xmlns:a", NS_A),
            ("xmlns:pic", NS_PIC),
        ],
    );
    doc_w.open_tag("w:body", &[]);

    for block in &ir.blocks {
        match block {
            InteropBlock::Heading { level, spans } => {
                stats.paragraph_count += 1;
                let style_id = format!("Heading{}", (*level).clamp(1, 6));
                doc_w.open_tag("w:p", &[]);
                doc_w.open_tag("w:pPr", &[]);
                doc_w.empty_tag("w:pStyle", &[("w:val", &style_id)]);
                doc_w.close_tag("w:pPr");
                write_docx_spans(&mut doc_w, spans, &mut rels, &mut next_rid, &mut stats);
                doc_w.close_tag("w:p");
            }
            InteropBlock::Paragraph { alignment, spans } => {
                stats.paragraph_count += 1;
                doc_w.open_tag("w:p", &[]);
                if let Some(jc) = map_docx_jc(*alignment) {
                    doc_w.open_tag("w:pPr", &[]);
                    doc_w.empty_tag("w:jc", &[("w:val", jc)]);
                    doc_w.close_tag("w:pPr");
                }
                write_docx_spans(&mut doc_w, spans, &mut rels, &mut next_rid, &mut stats);
                doc_w.close_tag("w:p");
            }
            InteropBlock::ListItem {
                ordered,
                level,
                spans,
            } => {
                stats.paragraph_count += 1;
                let num_id = if *ordered { "2" } else { "1" };
                let ilvl = (*level).min(8).to_string();
                doc_w.open_tag("w:p", &[]);
                doc_w.open_tag("w:pPr", &[]);
                doc_w.open_tag("w:numPr", &[]);
                doc_w.empty_tag("w:ilvl", &[("w:val", &ilvl)]);
                doc_w.empty_tag("w:numId", &[("w:val", num_id)]);
                doc_w.close_tag("w:numPr");
                doc_w.close_tag("w:pPr");
                write_docx_spans(&mut doc_w, spans, &mut rels, &mut next_rid, &mut stats);
                doc_w.close_tag("w:p");
            }
            InteropBlock::Table(tbl) => {
                stats.table_count += 1;
                write_docx_table(&mut doc_w, tbl, &mut stats);
            }
            InteropBlock::Equation(eq) => {
                stats.equation_count += 1;
                stats.paragraph_count += 1;
                doc_w.open_tag("w:p", &[]);
                doc_w.open_tag("m:oMathPara", &[]);
                doc_w.open_tag("m:oMath", &[]);
                if let Ok(ast) = parse_latex_equation(&eq.latex_source, budget) {
                    write_omml_math_node(&mut doc_w, &ast);
                } else {
                    write_omml_run(&mut doc_w, &eq.latex_source);
                }
                doc_w.close_tag("m:oMath");
                doc_w.close_tag("m:oMathPara");
                doc_w.close_tag("w:p");
            }
            InteropBlock::Chart(cht) => {
                stats.paragraph_count += 1;
                doc_w.open_tag("w:p", &[]);
                doc_w.open_tag("w:r", &[]);
                doc_w.open_tag("w:rPr", &[]);
                doc_w.empty_tag("w:b", &[]);
                doc_w.close_tag("w:rPr");
                doc_w.text_elem(
                    "w:t",
                    &[("xml:space", "preserve")],
                    &format!("[Chart: {} ({})]", cht.title, cht.kind_name),
                );
                doc_w.close_tag("w:r");
                doc_w.close_tag("w:p");
            }
            InteropBlock::Image(im) => {
                stats.media_count += 1;
                stats.paragraph_count += 1;
                let idx = media_parts.len() + 1;
                let ext = if im.mime_type.contains("jpeg") {
                    "jpg"
                } else if im.mime_type.contains("gif") {
                    "gif"
                } else {
                    "png"
                };
                let rel_target = format!("media/image{}.{}", idx, ext);
                let zip_path = format!("word/{}", rel_target);
                let rid = format!("rId{}", next_rid);
                next_rid += 1;
                rels.push((
                    rid.clone(),
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
                    rel_target,
                    false,
                ));
                media_parts.push((zip_path, im.mime_type.clone(), im.bytes.clone()));
                write_docx_inline_drawing(&mut doc_w, &rid, idx as u32, im.width_pt, im.height_pt);
            }
        }
    }

    let pw_twips = ((ir.page_setup.page_width_pt.max(72.0) * 20.0).round() as u32).to_string();
    let ph_twips = ((ir.page_setup.page_height_pt.max(72.0) * 20.0).round() as u32).to_string();
    let mt_twips = ((ir.page_setup.top_margin_pt.max(0.0) * 20.0).round() as u32).to_string();
    let mb_twips = ((ir.page_setup.bottom_margin_pt.max(0.0) * 20.0).round() as u32).to_string();
    let ml_twips = ((ir.page_setup.left_margin_pt.max(0.0) * 20.0).round() as u32).to_string();
    let mr_twips = ((ir.page_setup.right_margin_pt.max(0.0) * 20.0).round() as u32).to_string();

    doc_w.open_tag("w:sectPr", &[]);
    if let Some(ref hrid) = header_rid {
        doc_w.empty_tag(
            "w:headerReference",
            &[("w:type", "default"), ("r:id", hrid)],
        );
    }
    if let Some(ref frid) = footer_rid {
        doc_w.empty_tag(
            "w:footerReference",
            &[("w:type", "default"), ("r:id", frid)],
        );
    }
    doc_w.empty_tag("w:pgSz", &[("w:w", &pw_twips), ("w:h", &ph_twips)]);
    doc_w.empty_tag(
        "w:pgMar",
        &[
            ("w:top", &mt_twips),
            ("w:right", &mr_twips),
            ("w:bottom", &mb_twips),
            ("w:left", &ml_twips),
            ("w:header", "720"),
            ("w:footer", "720"),
            ("w:gutter", "0"),
        ],
    );
    doc_w.close_tag("w:sectPr");
    doc_w.close_tag("w:body");
    doc_w.close_tag("w:document");

    let mut zip_entries = vec![
        ZipOutEntry::deflated(
            "[Content_Types].xml",
            build_content_types_xml(has_footnotes, header_rid.is_some(), footer_rid.is_some()),
        ),
        ZipOutEntry::deflated("_rels/.rels", build_root_rels_xml()),
        ZipOutEntry::deflated("word/document.xml", doc_w.into_bytes()),
        ZipOutEntry::deflated(
            "word/_rels/document.xml.rels",
            build_document_rels_xml(&rels),
        ),
        ZipOutEntry::deflated("word/styles.xml", build_styles_xml()),
        ZipOutEntry::deflated("word/numbering.xml", build_numbering_xml()),
    ];
    if has_footnotes {
        zip_entries.push(ZipOutEntry::deflated(
            "word/footnotes.xml",
            build_footnotes_xml(&ir.footnotes),
        ));
    }
    if header_rid.is_some() {
        zip_entries.push(ZipOutEntry::deflated(
            "word/header1.xml",
            build_hdr_ftr_xml("w:hdr", &ir.header_text),
        ));
    }
    if footer_rid.is_some() {
        zip_entries.push(ZipOutEntry::deflated(
            "word/footer1.xml",
            build_hdr_ftr_xml("w:ftr", &ir.footer_text),
        ));
    }
    for (mpath, _mime, mbytes) in media_parts {
        zip_entries.push(ZipOutEntry::stored(mpath, mbytes));
    }

    stats.archive_entries = zip_entries.len();
    let docx_bytes = write_opc_ocf_zip(&zip_entries, budget)?;
    stats.docx_bytes = docx_bytes.len();
    Ok((docx_bytes, stats))
}

fn map_docx_jc(align: TextAlignment) -> Option<&'static str> {
    match align {
        TextAlignment::Center => Some("center"),
        TextAlignment::Right => Some("right"),
        TextAlignment::Justified => Some("both"),
        TextAlignment::Natural | TextAlignment::Left => None,
    }
}

fn write_docx_spans(
    w: &mut XmlWriter,
    spans: &[InteropSpan],
    rels: &mut Vec<(String, &'static str, String, bool)>,
    next_rid: &mut usize,
    stats: &mut DocxExportStats,
) {
    for sp in spans {
        if let Some(fn_num) = sp.footnote_id {
            w.open_tag("w:r", &[]);
            w.open_tag("w:rPr", &[]);
            w.empty_tag("w:vertAlign", &[("w:val", "superscript")]);
            w.close_tag("w:rPr");
            w.empty_tag("w:footnoteReference", &[("w:id", &fn_num.to_string())]);
            w.close_tag("w:r");
            continue;
        }
        if sp.text.is_empty() {
            continue;
        }
        let link_rid = if let Some(ref url) = sp.link_url {
            let rid = format!("rId{}", *next_rid);
            *next_rid += 1;
            rels.push((
                rid.clone(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
                url.clone(),
                true,
            ));
            stats.hyperlink_count += 1;
            Some(rid)
        } else {
            None
        };

        if let Some(ref rid) = link_rid {
            w.open_tag("w:hyperlink", &[("r:id", rid)]);
        }
        w.open_tag("w:r", &[]);
        let has_rpr = sp.bold
            || sp.italic
            || sp.underline
            || sp.strikethru
            || sp.superscript
            || sp.subscript
            || sp.monospace
            || sp.font_size_pt.is_some()
            || sp.color_hex.is_some()
            || sp.link_url.is_some();
        if has_rpr {
            w.open_tag("w:rPr", &[]);
            if sp.monospace {
                w.empty_tag(
                    "w:rFonts",
                    &[
                        ("w:ascii", "Menlo"),
                        ("w:hAnsi", "Menlo"),
                        ("w:cs", "Menlo"),
                    ],
                );
            }
            if sp.bold {
                w.empty_tag("w:b", &[]);
            }
            if sp.italic {
                w.empty_tag("w:i", &[]);
            }
            if sp.underline || sp.link_url.is_some() {
                w.empty_tag("w:u", &[("w:val", "single")]);
            }
            if sp.strikethru {
                w.empty_tag("w:strike", &[]);
            }
            if sp.superscript {
                w.empty_tag("w:vertAlign", &[("w:val", "superscript")]);
            } else if sp.subscript {
                w.empty_tag("w:vertAlign", &[("w:val", "subscript")]);
            }
            if let Some(ref hex) = sp.color_hex {
                let clean = hex.trim_start_matches('#');
                w.empty_tag("w:color", &[("w:val", clean)]);
            } else if sp.link_url.is_some() {
                w.empty_tag("w:color", &[("w:val", "2563EB")]);
            }
            if let Some(sz_pt) = sp.font_size_pt {
                let half_pts = ((sz_pt.max(4.0) * 2.0).round() as u32).to_string();
                w.empty_tag("w:sz", &[("w:val", &half_pts)]);
            }
            w.close_tag("w:rPr");
        }
        w.text_elem("w:t", &[("xml:space", "preserve")], &sp.text);
        w.close_tag("w:r");
        if link_rid.is_some() {
            w.close_tag("w:hyperlink");
        }
    }
}

fn write_docx_table(w: &mut XmlWriter, tbl: &InteropTable, stats: &mut DocxExportStats) {
    w.open_tag("w:tbl", &[]);
    w.open_tag("w:tblPr", &[]);
    if !tbl.name.is_empty() {
        w.empty_tag("w:tblCaption", &[("w:val", &tbl.name)]);
    }
    w.open_tag("w:tblBorders", &[]);
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        w.empty_tag(
            &format!("w:{}", side),
            &[
                ("w:val", "single"),
                ("w:sz", "4"),
                ("w:space", "0"),
                ("w:color", "CBD5E1"),
            ],
        );
    }
    w.close_tag("w:tblBorders");
    w.close_tag("w:tblPr");

    w.open_tag("w:tblGrid", &[]);
    for c in 0..(tbl.cols as usize) {
        let pt = tbl.col_widths_pt.get(c).copied().unwrap_or(120.0);
        let twips = ((pt.max(20.0) * 20.0).round() as u32).to_string();
        w.empty_tag("w:gridCol", &[("w:w", &twips)]);
    }
    w.close_tag("w:tblGrid");

    let rows = tbl.rows as usize;
    let cols = tbl.cols as usize;
    let mut covered_horiz = vec![vec![false; cols]; rows];
    let mut vmerge_cont = vec![vec![false; cols]; rows];

    for r in 0..rows {
        for c in 0..cols {
            if let Some(cell) = tbl.cells.get(r).and_then(|rv| rv.get(c)) {
                let rs = (cell.row_span.max(1) as usize).min(rows.saturating_sub(r));
                let cs = (cell.col_span.max(1) as usize).min(cols.saturating_sub(c));
                for dr in 0..rs {
                    for dc in 0..cs {
                        if dc > 0 {
                            covered_horiz[r + dr][c + dc] = true;
                        } else if dr > 0 {
                            vmerge_cont[r + dr][c] = true;
                        }
                    }
                }
            }
        }
    }

    for r in 0..rows {
        w.open_tag("w:tr", &[]);
        if (r as u32) < tbl.header_rows {
            w.open_tag("w:trPr", &[]);
            w.empty_tag("w:tblHeader", &[]);
            w.close_tag("w:trPr");
        }
        for c in 0..cols {
            if covered_horiz[r][c] {
                continue;
            }
            let cell = tbl
                .cells
                .get(r)
                .and_then(|rv| rv.get(c))
                .cloned()
                .unwrap_or_default();
            w.open_tag("w:tc", &[]);
            w.open_tag("w:tcPr", &[]);
            if cell.col_span > 1 {
                w.empty_tag("w:gridSpan", &[("w:val", &cell.col_span.to_string())]);
            }
            if vmerge_cont[r][c] {
                w.empty_tag("w:vMerge", &[]);
            } else if cell.row_span > 1 {
                w.empty_tag("w:vMerge", &[("w:val", "restart")]);
            }
            if cell.shaded {
                w.empty_tag(
                    "w:shd",
                    &[
                        ("w:val", "clear"),
                        ("w:color", "auto"),
                        ("w:fill", "F1F5F9"),
                    ],
                );
            }
            w.close_tag("w:tcPr");

            stats.paragraph_count += 1;
            w.open_tag("w:p", &[]);
            let jc_opt = match cell.align {
                CellAlign::Center => Some("center"),
                CellAlign::Right => Some("right"),
                CellAlign::Auto => None,
            };
            if jc_opt.is_some() || cell.formula.is_some() {
                w.open_tag("w:pPr", &[]);
                if let Some(jc) = jc_opt {
                    w.empty_tag("w:jc", &[("w:val", jc)]);
                }
                w.close_tag("w:pPr");
            }
            if !vmerge_cont[r][c] && !cell.text.is_empty() {
                w.open_tag("w:r", &[]);
                if cell.bold {
                    w.open_tag("w:rPr", &[]);
                    w.empty_tag("w:b", &[]);
                    w.close_tag("w:rPr");
                }
                w.text_elem("w:t", &[("xml:space", "preserve")], &cell.text);
                w.close_tag("w:r");
            }
            w.close_tag("w:p");
            w.close_tag("w:tc");
        }
        w.close_tag("w:tr");
    }
    w.close_tag("w:tbl");
}

fn write_docx_inline_drawing(w: &mut XmlWriter, rid: &str, doc_pr_id: u32, w_pt: f32, h_pt: f32) {
    let cx = ((w_pt.max(12.0) * 12_700.0).round() as u64).to_string();
    let cy = ((h_pt.max(12.0) * 12_700.0).round() as u64).to_string();
    let id_str = doc_pr_id.to_string();
    let name_str = format!("Picture {}", doc_pr_id);

    w.open_tag("w:p", &[]);
    w.open_tag("w:r", &[]);
    w.open_tag("w:drawing", &[]);
    w.open_tag("wp:inline", &[]);
    w.empty_tag("wp:extent", &[("cx", &cx), ("cy", &cy)]);
    w.empty_tag("wp:docPr", &[("id", &id_str), ("name", &name_str)]);
    w.open_tag("a:graphic", &[]);
    w.open_tag(
        "a:graphicData",
        &[(
            "uri",
            "http://schemas.openxmlformats.org/drawingml/2006/picture",
        )],
    );
    w.open_tag("pic:pic", &[]);
    w.open_tag("pic:blipFill", &[]);
    w.empty_tag("a:blip", &[("r:embed", rid)]);
    w.close_tag("pic:blipFill");
    w.open_tag("pic:spPr", &[]);
    w.open_tag("a:xfrm", &[]);
    w.empty_tag("a:ext", &[("cx", &cx), ("cy", &cy)]);
    w.close_tag("a:xfrm");
    w.close_tag("pic:spPr");
    w.close_tag("pic:pic");
    w.close_tag("a:graphicData");
    w.close_tag("a:graphic");
    w.close_tag("wp:inline");
    w.close_tag("w:drawing");
    w.close_tag("w:r");
    w.close_tag("w:p");
}

fn write_omml_run(w: &mut XmlWriter, text: &str) {
    if text.is_empty() {
        return;
    }
    w.open_tag("m:r", &[]);
    w.text_elem("m:t", &[], text);
    w.close_tag("m:r");
}

/// Computes or performs `write_omml_math_node` in `docx`.
pub fn write_omml_math_node(w: &mut XmlWriter, node: &MathNode) {
    match node {
        MathNode::Row(items) => {
            for item in items {
                write_omml_math_node(w, item);
            }
        }
        MathNode::Symbol { text, .. } => write_omml_run(w, text),
        MathNode::Number(n) => write_omml_run(w, n),
        MathNode::TextRun(t) => write_omml_run(w, t),
        MathNode::Styled { inner, .. } | MathNode::ColorStyled { inner, .. } => {
            write_omml_math_node(w, inner);
        }
        MathNode::SpaceMu(_) => write_omml_run(w, " "),
        MathNode::Fraction { numer, denom, .. } => {
            w.open_tag("m:f", &[]);
            w.open_tag("m:num", &[]);
            write_omml_math_node(w, numer);
            w.close_tag("m:num");
            w.open_tag("m:den", &[]);
            write_omml_math_node(w, denom);
            w.close_tag("m:den");
            w.close_tag("m:f");
        }
        MathNode::Radical { degree, radicand } => {
            w.open_tag("m:rad", &[]);
            if degree.is_none() {
                w.open_tag("m:radPr", &[]);
                w.empty_tag("m:degHide", &[("m:val", "1")]);
                w.close_tag("m:radPr");
            }
            w.open_tag("m:deg", &[]);
            if let Some(deg) = degree {
                write_omml_math_node(w, deg);
            }
            w.close_tag("m:deg");
            w.open_tag("m:e", &[]);
            write_omml_math_node(w, radicand);
            w.close_tag("m:e");
            w.close_tag("m:rad");
        }
        MathNode::SubSup { base, sub, sup, .. } => match (sub, sup) {
            (Some(sb), Some(sp)) => {
                w.open_tag("m:sSubSup", &[]);
                w.open_tag("m:e", &[]);
                write_omml_math_node(w, base);
                w.close_tag("m:e");
                w.open_tag("m:sub", &[]);
                write_omml_math_node(w, sb);
                w.close_tag("m:sub");
                w.open_tag("m:sup", &[]);
                write_omml_math_node(w, sp);
                w.close_tag("m:sup");
                w.close_tag("m:sSubSup");
            }
            (None, Some(sp)) => {
                w.open_tag("m:sSup", &[]);
                w.open_tag("m:e", &[]);
                write_omml_math_node(w, base);
                w.close_tag("m:e");
                w.open_tag("m:sup", &[]);
                write_omml_math_node(w, sp);
                w.close_tag("m:sup");
                w.close_tag("m:sSup");
            }
            (Some(sb), None) => {
                w.open_tag("m:sSub", &[]);
                w.open_tag("m:e", &[]);
                write_omml_math_node(w, base);
                w.close_tag("m:e");
                w.open_tag("m:sub", &[]);
                write_omml_math_node(w, sb);
                w.close_tag("m:sub");
                w.close_tag("m:sSub");
            }
            (None, None) => write_omml_math_node(w, base),
        },
        MathNode::Accent { base, .. } => {
            w.open_tag("m:acc", &[]);
            w.open_tag("m:e", &[]);
            write_omml_math_node(w, base);
            w.close_tag("m:e");
            w.close_tag("m:acc");
        }
        MathNode::LeftRight { left, right, body } => {
            w.open_tag("m:d", &[]);
            w.open_tag("m:dPr", &[]);
            w.empty_tag("m:begChr", &[("m:val", delimiter_to_str(*left))]);
            w.empty_tag("m:endChr", &[("m:val", delimiter_to_str(*right))]);
            w.close_tag("m:dPr");
            w.open_tag("m:e", &[]);
            write_omml_math_node(w, body);
            w.close_tag("m:e");
            w.close_tag("m:d");
        }
        MathNode::Matrix { env, rows } => {
            let (dl, dr) = env.surrounding_delimiters();
            let has_delim = dl != DelimiterKind::DotNone || dr != DelimiterKind::DotNone;
            if has_delim {
                w.open_tag("m:d", &[]);
                w.open_tag("m:dPr", &[]);
                w.empty_tag("m:begChr", &[("m:val", delimiter_to_str(dl))]);
                w.empty_tag("m:endChr", &[("m:val", delimiter_to_str(dr))]);
                w.close_tag("m:dPr");
                w.open_tag("m:e", &[]);
            }
            w.open_tag("m:m", &[]);
            for r in rows {
                w.open_tag("m:mr", &[]);
                for cell in r {
                    w.open_tag("m:e", &[]);
                    write_omml_math_node(w, cell);
                    w.close_tag("m:e");
                }
                w.close_tag("m:mr");
            }
            w.close_tag("m:m");
            if has_delim {
                w.close_tag("m:e");
                w.close_tag("m:d");
            }
        }
    }
}

fn delimiter_to_str(d: DelimiterKind) -> &'static str {
    match d {
        DelimiterKind::ParenL => "(",
        DelimiterKind::ParenR => ")",
        DelimiterKind::BracketL => "[",
        DelimiterKind::BracketR => "]",
        DelimiterKind::BraceL => "{",
        DelimiterKind::BraceR => "}",
        DelimiterKind::Pipe => "|",
        DelimiterKind::DoublePipe => "\u{2016}",
        DelimiterKind::AngleL => "\u{27E8}",
        DelimiterKind::AngleR => "\u{27E9}",
        DelimiterKind::FloorL => "\u{230A}",
        DelimiterKind::FloorR => "\u{230B}",
        DelimiterKind::CeilL => "\u{2308}",
        DelimiterKind::CeilR => "\u{2309}",
        DelimiterKind::Slash => "/",
        DelimiterKind::Backslash => "\\",
        DelimiterKind::DotNone => "",
    }
}

/// Computes or performs `import_docx_to_pages` in `docx`.
pub fn import_docx_to_pages(
    docx_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    let parts = read_opc_ocf_zip(docx_bytes, budget)?;
    let doc_bytes = parts
        .get("word/document.xml")
        .ok_or_else(|| InteropError::MissingArchivePart("word/document.xml".to_string()))?;
    let doc_xml = std::str::from_utf8(doc_bytes)
        .map_err(|_| InteropError::MalformedXml("non-UTF-8 word/document.xml".to_string()))?;
    let doc_arena = XmlArena::parse_xml(doc_xml, false, budget)?;

    let mut rel_targets: BTreeMap<String, (String, String)> = BTreeMap::new();
    if let Some(rel_bytes) = parts.get("word/_rels/document.xml.rels") {
        if let Ok(rel_str) = std::str::from_utf8(rel_bytes) {
            if let Ok(rel_arena) = XmlArena::parse_xml(rel_str, false, budget) {
                let mut rnodes = Vec::new();
                rel_arena.find_all_local(rel_arena.root, "Relationship", &mut rnodes);
                for rid_node in rnodes {
                    let n = rel_arena.node(rid_node);
                    if let (Some(id), Some(target)) = (n.attr("Id"), n.attr("Target")) {
                        let rtype = n.attr("Type").unwrap_or("").to_string();
                        rel_targets.insert(id.to_string(), (target.to_string(), rtype));
                    }
                }
            }
        }
    }

    let mut ordered_num_ids: BTreeMap<String, bool> = BTreeMap::new();
    ordered_num_ids.insert("1".to_string(), false);
    ordered_num_ids.insert("2".to_string(), true);
    if let Some(num_bytes) = parts.get("word/numbering.xml") {
        if let Ok(num_str) = std::str::from_utf8(num_bytes) {
            if let Ok(num_arena) = XmlArena::parse_xml(num_str, false, budget) {
                parse_numbering_kinds(&num_arena, &mut ordered_num_ids);
            }
        }
    }

    let mut footnotes: Vec<InteropFootnote> = Vec::new();
    if let Some(fn_bytes) = parts.get("word/footnotes.xml") {
        if let Ok(fn_str) = std::str::from_utf8(fn_bytes) {
            if let Ok(fn_arena) = XmlArena::parse_xml(fn_str, false, budget) {
                let mut fn_nodes = Vec::new();
                fn_arena.find_all_local(fn_arena.root, "footnote", &mut fn_nodes);
                for fnode in fn_nodes {
                    if let Some(id_str) = fn_arena.node(fnode).attr("id") {
                        if let Ok(num) = id_str.parse::<i32>() {
                            if num > 0 {
                                let txt = fn_arena.collect_text(fnode).trim().to_string();
                                footnotes.push(InteropFootnote {
                                    number: num as u32,
                                    text: txt,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    let mut ir = InteropDocumentIr {
        footnotes,
        ..InteropDocumentIr::default()
    };

    if let Some(body_id) = doc_arena.find_first_local(doc_arena.root, "body") {
        for &child_id in doc_arena.children_of(body_id) {
            let child = doc_arena.node(child_id);
            if child.is_element_local("p") {
                parse_docx_paragraph(
                    &doc_arena,
                    child_id,
                    &rel_targets,
                    &ordered_num_ids,
                    &parts,
                    budget,
                    &mut ir,
                )?;
            } else if child.is_element_local("tbl") {
                if let Some(itbl) = parse_docx_table(&doc_arena, child_id) {
                    ir.blocks.push(InteropBlock::Table(itbl));
                }
            }
        }
    }

    ir.materialize_into_pages(budget)
}

fn parse_numbering_kinds(arena: &XmlArena, out: &mut BTreeMap<String, bool>) {
    let mut abs_map: BTreeMap<String, bool> = BTreeMap::new();
    let mut abs_nodes = Vec::new();
    arena.find_all_local(arena.root, "abstractNum", &mut abs_nodes);
    for aid in abs_nodes {
        let abs_id = arena
            .node(aid)
            .attr("abstractNumId")
            .unwrap_or("")
            .to_string();
        let mut is_ordered = false;
        if let Some(fmt_id) = arena.find_first_local(aid, "numFmt") {
            let val = arena.node(fmt_id).attr("val").unwrap_or("bullet");
            is_ordered = !val.eq_ignore_ascii_case("bullet");
        }
        if !abs_id.is_empty() {
            abs_map.insert(abs_id, is_ordered);
        }
    }
    let mut num_nodes = Vec::new();
    arena.find_all_local(arena.root, "num", &mut num_nodes);
    for nid in num_nodes {
        let num_id = arena.node(nid).attr("numId").unwrap_or("").to_string();
        if let Some(abs_ref) = arena.find_first_local(nid, "abstractNumId") {
            if let Some(val) = arena.node(abs_ref).attr("val") {
                if let Some(&ord) = abs_map.get(val) {
                    out.insert(num_id, ord);
                }
            }
        }
    }
}

fn parse_docx_paragraph(
    arena: &XmlArena,
    p_id: XmlNodeId,
    rel_targets: &BTreeMap<String, (String, String)>,
    ordered_num_ids: &BTreeMap<String, bool>,
    parts: &BTreeMap<String, Vec<u8>>,
    budget: &SecurityBudget,
    ir: &mut InteropDocumentIr,
) -> Result<(), InteropError> {
    let mut heading_level: Option<u8> = None;
    let mut list_info: Option<(bool, u8)> = None;
    let mut alignment = TextAlignment::Natural;

    for &ch in arena.children_of(p_id) {
        if arena.node(ch).is_element_local("pPr") {
            if let Some(ps) = arena.find_first_local(ch, "pStyle") {
                if let Some(val) = arena.node(ps).attr("val") {
                    let low = val.to_ascii_lowercase();
                    if low == "title" {
                        heading_level = Some(1);
                    } else if let Some(rest) = low.strip_prefix("heading") {
                        if let Ok(lv) = rest.trim().parse::<u8>() {
                            heading_level = Some(lv.clamp(1, 6));
                        }
                    }
                }
            }
            if let Some(jc) = arena.find_first_local(ch, "jc") {
                if let Some(val) = arena.node(jc).attr("val") {
                    alignment = match val {
                        "center" => TextAlignment::Center,
                        "right" | "end" => TextAlignment::Right,
                        "both" | "distribute" => TextAlignment::Justified,
                        _ => TextAlignment::Left,
                    };
                }
            }
            if let Some(np) = arena.find_first_local(ch, "numPr") {
                let ilvl = arena
                    .find_first_local(np, "ilvl")
                    .and_then(|n| arena.node(n).attr("val"))
                    .and_then(|v| v.parse::<u8>().ok())
                    .unwrap_or(0);
                let num_id = arena
                    .find_first_local(np, "numId")
                    .and_then(|n| arena.node(n).attr("val"))
                    .unwrap_or("1");
                if num_id != "0" {
                    let ord = ordered_num_ids
                        .get(num_id)
                        .copied()
                        .unwrap_or(num_id == "2");
                    list_info = Some((ord, ilvl));
                }
            }
        }
    }

    let mut spans: Vec<InteropSpan> = Vec::new();
    let mut extra_blocks: Vec<InteropBlock> = Vec::new();

    for &ch in arena.children_of(p_id) {
        let n = arena.node(ch);
        if n.is_element_local("r") {
            collect_docx_run(
                arena,
                ch,
                None,
                rel_targets,
                parts,
                &mut spans,
                &mut extra_blocks,
            );
        } else if n.is_element_local("hyperlink") {
            let url = n
                .attr("id")
                .and_then(|rid| rel_targets.get(rid))
                .map(|(t, _)| t.clone());
            for &rch in arena.children_of(ch) {
                if arena.node(rch).is_element_local("r") {
                    collect_docx_run(
                        arena,
                        rch,
                        url.clone(),
                        rel_targets,
                        parts,
                        &mut spans,
                        &mut extra_blocks,
                    );
                }
            }
        } else if n.is_element_local("oMathPara") || n.is_element_local("oMath") {
            let om_id = if n.is_element_local("oMath") {
                Some(ch)
            } else {
                arena.find_first_local(ch, "oMath")
            };
            if let Some(oid) = om_id {
                let latex = omml_node_to_latex(arena, oid);
                if !latex.trim().is_empty() {
                    let bundle_mml = pgx2_equation::compile_latex_equation(
                        &latex,
                        14.0,
                        true,
                        0x0F17_2AFF,
                        budget,
                    )
                    .map(|b| b.mathml)
                    .unwrap_or_default();
                    extra_blocks.push(InteropBlock::Equation(InteropEquation {
                        latex_source: latex,
                        mathml: bundle_mml,
                        display_mode: true,
                        font_size_pt: 14.0,
                    }));
                }
            }
        }
    }

    let has_spans = spans
        .iter()
        .any(|s| s.footnote_id.is_some() || !s.text.trim().is_empty());
    if has_spans {
        if let Some(lv) = heading_level {
            if ir.title == "Pages Document" {
                let t: String = spans.iter().map(|s| s.text.as_str()).collect();
                if !t.trim().is_empty() {
                    ir.title = t.trim().to_string();
                }
            }
            ir.blocks.push(InteropBlock::Heading { level: lv, spans });
        } else if let Some((ordered, level)) = list_info {
            ir.blocks.push(InteropBlock::ListItem {
                ordered,
                level,
                spans,
            });
        } else {
            ir.blocks.push(InteropBlock::Paragraph { alignment, spans });
        }
    }
    ir.blocks.extend(extra_blocks);
    Ok(())
}

fn collect_docx_run(
    arena: &XmlArena,
    r_id: XmlNodeId,
    link_url: Option<String>,
    rel_targets: &BTreeMap<String, (String, String)>,
    parts: &BTreeMap<String, Vec<u8>>,
    spans: &mut Vec<InteropSpan>,
    extra_blocks: &mut Vec<InteropBlock>,
) {
    let mut sp = InteropSpan {
        link_url,
        ..InteropSpan::default()
    };

    for &ch in arena.children_of(r_id) {
        let cn = arena.node(ch);
        if cn.is_element_local("rPr") {
            for &pr in arena.children_of(ch) {
                let pn = arena.node(pr);
                match pn.local_name() {
                    "b" => {
                        sp.bold = pn
                            .attr("val")
                            .map(|v| v != "0" && v != "false")
                            .unwrap_or(true)
                    }
                    "i" => {
                        sp.italic = pn
                            .attr("val")
                            .map(|v| v != "0" && v != "false")
                            .unwrap_or(true)
                    }
                    "u" => sp.underline = pn.attr("val").map(|v| v != "none").unwrap_or(true),
                    "strike" => sp.strikethru = true,
                    "vertAlign" => match pn.attr("val") {
                        Some("superscript") => sp.superscript = true,
                        Some("subscript") => sp.subscript = true,
                        _ => {}
                    },
                    "rFonts" => {
                        if let Some(a) = pn.attr("ascii") {
                            if a.to_ascii_lowercase().contains("menlo")
                                || a.to_ascii_lowercase().contains("mono")
                                || a.to_ascii_lowercase().contains("courier")
                            {
                                sp.monospace = true;
                            }
                        }
                    }
                    "color" => {
                        if let Some(val) = pn.attr("val") {
                            if val.len() == 6 && !val.eq_ignore_ascii_case("auto") {
                                sp.color_hex = Some(format!("#{}", val));
                            }
                        }
                    }
                    "sz" => {
                        if let Some(val) = pn.attr("val").and_then(|v| v.parse::<f32>().ok()) {
                            sp.font_size_pt = Some((val * 0.5).max(4.0));
                        }
                    }
                    _ => {}
                }
            }
        } else if cn.is_element_local("t") {
            sp.text.push_str(&arena.collect_text(ch));
        } else if cn.is_element_local("tab") {
            sp.text.push('\t');
        } else if cn.is_element_local("br") {
            sp.text.push(' ');
        } else if cn.is_element_local("footnoteReference") {
            if let Some(fid) = cn.attr("id").and_then(|v| v.parse::<u32>().ok()) {
                if !sp.text.is_empty() {
                    spans.push(sp.clone());
                    sp.text.clear();
                }
                spans.push(InteropSpan {
                    footnote_id: Some(fid),
                    ..InteropSpan::default()
                });
            }
        } else if cn.is_element_local("drawing") {
            if let Some(blip) = arena.find_first_local(ch, "blip") {
                if let Some(rid) = arena.node(blip).attr("embed") {
                    if let Some((target, _)) = rel_targets.get(rid) {
                        let full_key = if target.starts_with("word/") {
                            target.clone()
                        } else {
                            format!("word/{}", target.trim_start_matches('/'))
                        };
                        if let Some(img_bytes) = parts.get(&full_key) {
                            let (w_pt, h_pt) = arena
                                .find_first_local(ch, "extent")
                                .map(|ext| {
                                    let cx = arena
                                        .node(ext)
                                        .attr("cx")
                                        .and_then(|v| v.parse::<f64>().ok())
                                        .unwrap_or(1_524_000.0);
                                    let cy = arena
                                        .node(ext)
                                        .attr("cy")
                                        .and_then(|v| v.parse::<f64>().ok())
                                        .unwrap_or(1_143_000.0);
                                    ((cx / 12_700.0) as f32, (cy / 12_700.0) as f32)
                                })
                                .unwrap_or((120.0, 90.0));
                            let fname =
                                target.rsplit('/').next().unwrap_or("image.png").to_string();
                            extra_blocks.push(InteropBlock::Image(InteropImage {
                                file_name: fname,
                                mime_type: "image/png".to_string(),
                                bytes: img_bytes.clone(),
                                width_pt: w_pt,
                                height_pt: h_pt,
                            }));
                        }
                    }
                }
            }
        }
    }

    if !sp.text.is_empty() {
        spans.push(sp);
    }
}

fn parse_docx_table(arena: &XmlArena, tbl_id: XmlNodeId) -> Option<InteropTable> {
    let mut name = String::from("Table 1");
    let mut col_widths_pt = Vec::new();

    for &ch in arena.children_of(tbl_id) {
        let cn = arena.node(ch);
        if cn.is_element_local("tblPr") {
            if let Some(cap) = arena.find_first_local(ch, "tblCaption") {
                if let Some(v) = arena.node(cap).attr("val") {
                    if !v.trim().is_empty() {
                        name = v.trim().to_string();
                    }
                }
            }
        } else if cn.is_element_local("tblGrid") {
            for &gc in arena.children_of(ch) {
                if arena.node(gc).is_element_local("gridCol") {
                    let tw = arena
                        .node(gc)
                        .attr("w")
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(2400.0);
                    col_widths_pt.push((tw / 20.0).max(20.0));
                }
            }
        }
    }

    let mut tr_ids = Vec::new();
    for &ch in arena.children_of(tbl_id) {
        if arena.node(ch).is_element_local("tr") {
            tr_ids.push(ch);
        }
    }
    if tr_ids.is_empty() {
        return None;
    }

    let mut header_rows = 0u32;
    let mut raw_rows: Vec<Vec<(InteropTableCell, bool)>> = Vec::with_capacity(tr_ids.len());
    let mut max_cols = col_widths_pt.len();

    for (ri, &tr_id) in tr_ids.iter().enumerate() {
        if let Some(tr_pr) = arena
            .children_of(tr_id)
            .iter()
            .copied()
            .find(|&id| arena.node(id).is_element_local("trPr"))
        {
            if arena.find_first_local(tr_pr, "tblHeader").is_some() && header_rows == (ri as u32) {
                header_rows += 1;
            }
        }

        let mut row_vec = Vec::new();
        let mut col_sum = 0usize;
        for &tc_id in arena.children_of(tr_id) {
            if !arena.node(tc_id).is_element_local("tc") {
                continue;
            }
            let mut col_span = 1u16;
            let mut is_vmerge_cont = false;
            let mut shaded = false;

            if let Some(tc_pr) = arena
                .children_of(tc_id)
                .iter()
                .copied()
                .find(|&id| arena.node(id).is_element_local("tcPr"))
            {
                if let Some(gs) = arena.find_first_local(tc_pr, "gridSpan") {
                    col_span = arena
                        .node(gs)
                        .attr("val")
                        .and_then(|v| v.parse::<u16>().ok())
                        .unwrap_or(1)
                        .max(1);
                }
                if let Some(vm) = arena.find_first_local(tc_pr, "vMerge") {
                    let val = arena.node(vm).attr("val").unwrap_or("continue");
                    if !val.eq_ignore_ascii_case("restart") {
                        is_vmerge_cont = true;
                    }
                }
                if arena.find_first_local(tc_pr, "shd").is_some() {
                    shaded = true;
                }
            }

            let txt = arena.collect_text(tc_id).trim().to_string();
            let bold = arena.find_first_local(tc_id, "b").is_some();
            let align = arena
                .find_first_local(tc_id, "jc")
                .and_then(|j| arena.node(j).attr("val"))
                .map(|v| match v {
                    "center" => CellAlign::Center,
                    "right" | "end" => CellAlign::Right,
                    _ => CellAlign::Auto,
                })
                .unwrap_or(CellAlign::Auto);

            let num = txt.parse::<f64>().ok();
            let cell = InteropTableCell {
                text: txt,
                number: num,
                formula: None,
                align,
                row_span: 1,
                col_span,
                bold,
                shaded,
            };
            row_vec.push((cell, is_vmerge_cont));
            col_sum += col_span as usize;
        }
        max_cols = max_cols.max(col_sum);
        raw_rows.push(row_vec);
    }

    if max_cols == 0 {
        return None;
    }

    let rows_len = raw_rows.len();
    let mut grid = vec![vec![InteropTableCell::default(); max_cols]; rows_len];
    let mut vmerge_origin: Vec<Option<usize>> = vec![None; max_cols];

    for (r, rvec) in raw_rows.into_iter().enumerate() {
        let mut c_cursor = 0usize;
        for (cell, is_vcont) in rvec {
            if c_cursor >= max_cols {
                break;
            }
            let cs = (cell.col_span as usize).min(max_cols - c_cursor);
            if is_vcont {
                if let Some(orig_r) = vmerge_origin[c_cursor] {
                    grid[orig_r][c_cursor].row_span =
                        grid[orig_r][c_cursor].row_span.saturating_add(1);
                }
            } else {
                vmerge_origin[c_cursor] = Some(r);
                grid[r][c_cursor] = cell;
            }
            for dc in 1..cs {
                vmerge_origin[c_cursor + dc] = None;
            }
            c_cursor += cs;
        }
    }

    Some(InteropTable {
        name,
        rows: rows_len as u32,
        cols: max_cols as u32,
        header_rows: if header_rows == 0 && rows_len > 1 {
            1
        } else {
            header_rows
        },
        col_widths_pt,
        cells: grid,
    })
}

/// Computes or performs `omml_node_to_latex` in `docx`.
pub fn omml_node_to_latex(arena: &XmlArena, id: XmlNodeId) -> String {
    let n = arena.node(id);
    match &n.kind {
        XmlNodeKind::Text(t) => t.clone(),
        XmlNodeKind::DocumentRoot => String::new(),
        XmlNodeKind::Element { local, .. } => match local.as_str() {
            "oMathPara" | "oMath" | "e" | "num" | "den" | "sub" | "sup" | "deg" => {
                let mut s = String::new();
                for &ch in arena.children_of(id) {
                    s.push_str(&omml_node_to_latex(arena, ch));
                }
                s
            }
            "r" => {
                let mut s = String::new();
                for &ch in arena.children_of(id) {
                    if arena.node(ch).is_element_local("t") {
                        s.push_str(&arena.collect_text(ch));
                    }
                }
                map_unicode_math_to_latex(&s)
            }
            "f" => {
                let num = arena
                    .find_first_local(id, "num")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                let den = arena
                    .find_first_local(id, "den")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                format!("\\frac{{{}}}{{{}}}", num, den)
            }
            "rad" => {
                let deg = arena
                    .find_first_local(id, "deg")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                let body = arena
                    .find_first_local(id, "e")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                if deg.trim().is_empty() {
                    format!("\\sqrt{{{}}}", body)
                } else {
                    format!("\\sqrt[{}]{{{}}}", deg.trim(), body)
                }
            }
            "sSup" => {
                let base = arena
                    .find_first_local(id, "e")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                let sup = arena
                    .find_first_local(id, "sup")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                format!("{{{}}}^{{{}}}", base, sup)
            }
            "sSub" => {
                let base = arena
                    .find_first_local(id, "e")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                let sub = arena
                    .find_first_local(id, "sub")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                format!("{{{}}}_{{{}}}", base, sub)
            }
            "sSubSup" => {
                let base = arena
                    .find_first_local(id, "e")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                let sub = arena
                    .find_first_local(id, "sub")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                let sup = arena
                    .find_first_local(id, "sup")
                    .map(|c| omml_node_to_latex(arena, c))
                    .unwrap_or_default();
                format!("{{{}}}_{{{}}}^{{{}}}", base, sub, sup)
            }
            "d" => {
                let beg = arena
                    .find_first_local(id, "begChr")
                    .and_then(|c| arena.node(c).attr("val"))
                    .unwrap_or("(");
                let end = arena
                    .find_first_local(id, "endChr")
                    .and_then(|c| arena.node(c).attr("val"))
                    .unwrap_or(")");
                let mut inner = Vec::new();
                for &ch in arena.children_of(id) {
                    if arena.node(ch).is_element_local("e") {
                        inner.push(omml_node_to_latex(arena, ch));
                    }
                }
                format!("{}{}{}", beg, inner.join(", "), end)
            }
            "m" => {
                let mut rows = Vec::new();
                for &ch in arena.children_of(id) {
                    if arena.node(ch).is_element_local("mr") {
                        let mut cols = Vec::new();
                        for &ec in arena.children_of(ch) {
                            if arena.node(ec).is_element_local("e") {
                                cols.push(omml_node_to_latex(arena, ec));
                            }
                        }
                        rows.push(cols.join(" & "));
                    }
                }
                format!("\\begin{{matrix}} {} \\end{{matrix}}", rows.join(" \\\\ "))
            }
            _ => {
                let mut s = String::new();
                for &ch in arena.children_of(id) {
                    s.push_str(&omml_node_to_latex(arena, ch));
                }
                s
            }
        },
    }
}

fn map_unicode_math_to_latex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\u{00B1}' => out.push_str("\\pm "),
            '\u{2211}' => out.push_str("\\sum "),
            '\u{222B}' => out.push_str("\\int "),
            '\u{221E}' => out.push_str("\\infty "),
            '\u{03C0}' => out.push_str("\\pi "),
            '\u{03C3}' => out.push_str("\\sigma "),
            '\u{03B1}' => out.push_str("\\alpha "),
            '\u{03B2}' => out.push_str("\\beta "),
            '\u{2264}' => out.push_str("\\le "),
            '\u{2265}' => out.push_str("\\ge "),
            '\u{2260}' => out.push_str("\\neq "),
            '\u{00D7}' => out.push_str("\\times "),
            _ => out.push(ch),
        }
    }
    out
}

fn build_content_types_xml(has_footnotes: bool, has_header: bool, has_footer: bool) -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("Types", &[("xmlns", NS_CT)]);
    w.empty_tag(
        "Default",
        &[
            ("Extension", "rels"),
            (
                "ContentType",
                "application/vnd.openxmlformats-package.relationships+xml",
            ),
        ],
    );
    w.empty_tag(
        "Default",
        &[("Extension", "xml"), ("ContentType", "application/xml")],
    );
    w.empty_tag(
        "Default",
        &[("Extension", "png"), ("ContentType", "image/png")],
    );
    w.empty_tag(
        "Default",
        &[("Extension", "jpg"), ("ContentType", "image/jpeg")],
    );
    w.empty_tag(
        "Default",
        &[("Extension", "gif"), ("ContentType", "image/gif")],
    );
    w.empty_tag(
        "Override",
        &[
            ("PartName", "/word/document.xml"),
            (
                "ContentType",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            ),
        ],
    );
    w.empty_tag(
        "Override",
        &[
            ("PartName", "/word/styles.xml"),
            (
                "ContentType",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
            ),
        ],
    );
    w.empty_tag(
        "Override",
        &[
            ("PartName", "/word/numbering.xml"),
            (
                "ContentType",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
            ),
        ],
    );
    if has_footnotes {
        w.empty_tag(
            "Override",
            &[
                ("PartName", "/word/footnotes.xml"),
                (
                    "ContentType",
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml",
                ),
            ],
        );
    }
    if has_header {
        w.empty_tag(
            "Override",
            &[
                ("PartName", "/word/header1.xml"),
                (
                    "ContentType",
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
                ),
            ],
        );
    }
    if has_footer {
        w.empty_tag(
            "Override",
            &[
                ("PartName", "/word/footer1.xml"),
                (
                    "ContentType",
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
                ),
            ],
        );
    }
    w.close_tag("Types");
    w.into_bytes()
}

fn build_root_rels_xml() -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("Relationships", &[("xmlns", NS_PKG_RELS)]);
    w.empty_tag(
        "Relationship",
        &[
            ("Id", "rId1"),
            (
                "Type",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
            ),
            ("Target", "word/document.xml"),
        ],
    );
    w.close_tag("Relationships");
    w.into_bytes()
}

fn build_document_rels_xml(rels: &[(String, &'static str, String, bool)]) -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("Relationships", &[("xmlns", NS_PKG_RELS)]);
    for (id, rtype, target, external) in rels {
        if *external {
            w.empty_tag(
                "Relationship",
                &[
                    ("Id", id),
                    ("Type", rtype),
                    ("Target", target),
                    ("TargetMode", "External"),
                ],
            );
        } else {
            w.empty_tag(
                "Relationship",
                &[("Id", id), ("Type", rtype), ("Target", target)],
            );
        }
    }
    w.close_tag("Relationships");
    w.into_bytes()
}

fn build_styles_xml() -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("w:styles", &[("xmlns:w", NS_W)]);
    w.open_tag(
        "w:style",
        &[
            ("w:type", "paragraph"),
            ("w:default", "1"),
            ("w:styleId", "Normal"),
        ],
    );
    w.empty_tag("w:name", &[("w:val", "Normal")]);
    w.open_tag("w:rPr", &[]);
    w.empty_tag(
        "w:rFonts",
        &[
            ("w:ascii", "Apple SD Gothic Neo"),
            ("w:hAnsi", "Apple SD Gothic Neo"),
            ("w:eastAsia", "Apple SD Gothic Neo"),
        ],
    );
    w.empty_tag("w:sz", &[("w:val", "22")]);
    w.close_tag("w:rPr");
    w.close_tag("w:style");

    for (lv, half_pt) in [
        (1u8, "44"),
        (2, "34"),
        (3, "28"),
        (4, "26"),
        (5, "24"),
        (6, "22"),
    ] {
        let sid = format!("Heading{}", lv);
        let sname = format!("heading {}", lv);
        w.open_tag("w:style", &[("w:type", "paragraph"), ("w:styleId", &sid)]);
        w.empty_tag("w:name", &[("w:val", &sname)]);
        w.empty_tag("w:basedOn", &[("w:val", "Normal")]);
        w.open_tag("w:pPr", &[]);
        w.empty_tag("w:keepNext", &[]);
        w.empty_tag("w:outlineLvl", &[("w:val", &(lv - 1).to_string())]);
        w.close_tag("w:pPr");
        w.open_tag("w:rPr", &[]);
        w.empty_tag("w:b", &[]);
        w.empty_tag("w:sz", &[("w:val", half_pt)]);
        w.close_tag("w:rPr");
        w.close_tag("w:style");
    }
    w.close_tag("w:styles");
    w.into_bytes()
}

fn build_numbering_xml() -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("w:numbering", &[("xmlns:w", NS_W)]);
    for (abs_id, fmt_val, txt_pat) in [("0", "bullet", "\u{2022}"), ("1", "decimal", "%1.")] {
        w.open_tag("w:abstractNum", &[("w:abstractNumId", abs_id)]);
        for lvl in 0..=8u8 {
            let l_str = lvl.to_string();
            let left_twips = ((lvl as u32 + 1) * 720).to_string();
            w.open_tag("w:lvl", &[("w:ilvl", &l_str)]);
            w.empty_tag("w:start", &[("w:val", "1")]);
            w.empty_tag("w:numFmt", &[("w:val", fmt_val)]);
            w.empty_tag("w:lvlText", &[("w:val", txt_pat)]);
            w.open_tag("w:pPr", &[]);
            w.empty_tag("w:ind", &[("w:left", &left_twips), ("w:hanging", "360")]);
            w.close_tag("w:pPr");
            w.close_tag("w:lvl");
        }
        w.close_tag("w:abstractNum");
    }
    w.open_tag("w:num", &[("w:numId", "1")]);
    w.empty_tag("w:abstractNumId", &[("w:val", "0")]);
    w.close_tag("w:num");
    w.open_tag("w:num", &[("w:numId", "2")]);
    w.empty_tag("w:abstractNumId", &[("w:val", "1")]);
    w.close_tag("w:num");
    w.close_tag("w:numbering");
    w.into_bytes()
}

fn build_footnotes_xml(footnotes: &[InteropFootnote]) -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("w:footnotes", &[("xmlns:w", NS_W)]);
    for f in footnotes {
        w.open_tag("w:footnote", &[("w:id", &f.number.to_string())]);
        w.open_tag("w:p", &[]);
        w.open_tag("w:r", &[]);
        w.text_elem("w:t", &[("xml:space", "preserve")], &f.text);
        w.close_tag("w:r");
        w.close_tag("w:p");
        w.close_tag("w:footnote");
    }
    w.close_tag("w:footnotes");
    w.into_bytes()
}

fn build_hdr_ftr_xml(tag: &str, text: &str) -> Vec<u8> {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    s.push_str(&format!(
        "<{} xmlns:w=\"{}\"><w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p></{}>",
        tag,
        escape_xml_attr(NS_W),
        escape_xml_text(text),
        tag
    ));
    s.into_bytes()
}
