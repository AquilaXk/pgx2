#![forbid(unsafe_code)]

use crate::extensions::{
    extract_ir_with_extensions, materialize_ir_with_extensions, InteropBlockExt, InteropBookmark,
    InteropBreakKind, InteropCapitalization, InteropCellExt, InteropCellVAlign, InteropComment,
    InteropFloatingTextbox, InteropIrExtensions, InteropSectionExt, InteropSpanExt,
    InteropTrackedChange,
};
use crate::ir::{
    InteropBlock, InteropDocumentIr, InteropEquation, InteropFootnote, InteropImage, InteropSpan,
    InteropTable, InteropTableCell,
};
use crate::xml_pull::{
    escape_xml_attr, escape_xml_text, read_opc_ocf_zip, write_opc_ocf_zip, InteropError, XmlArena,
    XmlNodeId, XmlNodeKind, XmlWriter, ZipOutEntry,
};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_equation::{parse_latex_equation, DelimiterKind, MathNode};
use pgx2_model::{CellAlign, PagesDocument, TextAlignment};
use std::collections::{BTreeMap, BTreeSet};

fn parse_docx_hex6_color(raw: &str) -> Option<String> {
    if raw.len() == 6 && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", raw))
    } else {
        None
    }
}

const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const NS_WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const NS_WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
const NS_PKG_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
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

pub struct DocxInspector;

impl DocxInspector {
    pub fn inspect(
        docx_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<DocxInspectionReport, InteropError> {
        budget.validate()?;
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

pub fn export_pages_to_docx(
    doc: &mut PagesDocument,
    title_override: Option<&str>,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, DocxExportStats), InteropError> {
    budget.validate()?;
    let (ir, ext) = extract_ir_with_extensions(doc, title_override, budget)?;
    export_ir_with_extensions_to_docx(&ir, &ext, budget)
}

pub fn export_ir_to_docx(
    ir: &InteropDocumentIr,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, DocxExportStats), InteropError> {
    export_ir_with_extensions_to_docx(ir, &InteropIrExtensions::default(), budget)
}

/// Exports [`InteropDocumentIr`] together with its [`InteropIrExtensions`] sidecar to OOXML DOCX.
#[doc(hidden)]
pub fn export_ir_with_extensions_to_docx(
    ir: &InteropDocumentIr,
    ext: &InteropIrExtensions,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, DocxExportStats), InteropError> {
    budget.validate()?;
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

    let has_comments = !ext.comments.is_empty();
    if has_comments {
        rels.push((
            format!("rId{}", next_rid),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
            "comments.xml".to_string(),
            false,
        ));
        next_rid += 1;
    }

    let primary_sec = ext.sections.first().cloned().unwrap_or_else(|| {
        let mut s = InteropSectionExt {
            page_width_pt: ir.page_setup.page_width_pt,
            page_height_pt: ir.page_setup.page_height_pt,
            margins_tblr_pt: [
                ir.page_setup.top_margin_pt,
                ir.page_setup.bottom_margin_pt,
                ir.page_setup.left_margin_pt,
                ir.page_setup.right_margin_pt,
            ],
            landscape: ir.page_setup.page_width_pt > ir.page_setup.page_height_pt,
            ..InteropSectionExt::default()
        };
        if s.page_width_pt < 72.0 {
            s.page_width_pt = 595.28;
        }
        if s.page_height_pt < 72.0 {
            s.page_height_pt = 841.89;
        }
        s
    });

    let has_settings = primary_sec.even_and_odd_headers;
    if has_settings {
        rels.push((
            format!("rId{}", next_rid),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings",
            "settings.xml".to_string(),
            false,
        ));
        next_rid += 1;
    }

    let mut header_parts: Vec<(String, &'static str, String, String)> = Vec::new();
    let mut footer_parts: Vec<(String, &'static str, String, String)> = Vec::new();

    if !ir.header_text.trim().is_empty() {
        let rid = format!("rId{}", next_rid);
        next_rid += 1;
        rels.push((
            rid.clone(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header",
            "header1.xml".to_string(),
            false,
        ));
        header_parts.push((
            rid,
            "default",
            "header1.xml".to_string(),
            ir.header_text.clone(),
        ));
    }
    if let Some(ref fh) = primary_sec.first_header_text {
        if !fh.trim().is_empty() {
            let rid = format!("rId{}", next_rid);
            next_rid += 1;
            let fname = format!("header{}.xml", header_parts.len() + 1);
            rels.push((
                rid.clone(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header",
                fname.clone(),
                false,
            ));
            header_parts.push((rid, "first", fname, fh.clone()));
        }
    }
    if let Some(ref eh) = primary_sec.even_header_text {
        if !eh.trim().is_empty() {
            let rid = format!("rId{}", next_rid);
            next_rid += 1;
            let fname = format!("header{}.xml", header_parts.len() + 1);
            rels.push((
                rid.clone(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header",
                fname.clone(),
                false,
            ));
            header_parts.push((rid, "even", fname, eh.clone()));
        }
    }

    if !ir.footer_text.trim().is_empty() {
        let rid = format!("rId{}", next_rid);
        next_rid += 1;
        rels.push((
            rid.clone(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer",
            "footer1.xml".to_string(),
            false,
        ));
        footer_parts.push((
            rid,
            "default",
            "footer1.xml".to_string(),
            ir.footer_text.clone(),
        ));
    }
    if let Some(ref ff) = primary_sec.first_footer_text {
        if !ff.trim().is_empty() {
            let rid = format!("rId{}", next_rid);
            next_rid += 1;
            let fname = format!("footer{}.xml", footer_parts.len() + 1);
            rels.push((
                rid.clone(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer",
                fname.clone(),
                false,
            ));
            footer_parts.push((rid, "first", fname, ff.clone()));
        }
    }
    if let Some(ref ef) = primary_sec.even_footer_text {
        if !ef.trim().is_empty() {
            let rid = format!("rId{}", next_rid);
            next_rid += 1;
            let fname = format!("footer{}.xml", footer_parts.len() + 1);
            rels.push((
                rid.clone(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer",
                fname.clone(),
                false,
            ));
            footer_parts.push((rid, "even", fname, ef.clone()));
        }
    }

    let mut media_parts: Vec<(String, String, Vec<u8>)> = Vec::new();
    let mut next_bookmark_id = 1u32;
    let mut next_rev_id = 1u32;
    let mut next_doc_pr_id = 100u32;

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
            ("xmlns:wps", NS_WPS),
        ],
    );
    doc_w.open_tag("w:body", &[]);

    for (block_idx, block) in ir.blocks.iter().enumerate() {
        let be = ext.block_ext.get(&block_idx);
        if let Some(be) = be {
            match be.break_before {
                InteropBreakKind::SectionBreakNextPage
                | InteropBreakKind::SectionBreakContinuous => {
                    let sec_cfg = ext
                        .sections
                        .iter()
                        .find(|s| s.block_idx == block_idx)
                        .unwrap_or(&primary_sec);
                    doc_w.open_tag("w:p", &[]);
                    doc_w.open_tag("w:pPr", &[]);
                    write_docx_sect_pr(
                        &mut doc_w,
                        sec_cfg,
                        &header_parts,
                        &footer_parts,
                        Some(
                            if be.break_before == InteropBreakKind::SectionBreakContinuous {
                                "continuous"
                            } else {
                                "nextPage"
                            },
                        ),
                    );
                    doc_w.close_tag("w:pPr");
                    doc_w.close_tag("w:p");
                }
                InteropBreakKind::PageBreak => {
                    doc_w.open_tag("w:p", &[]);
                    doc_w.open_tag("w:r", &[]);
                    doc_w.empty_tag("w:br", &[("w:type", "page")]);
                    doc_w.close_tag("w:r");
                    doc_w.close_tag("w:p");
                }
                InteropBreakKind::ColumnBreak => {
                    doc_w.open_tag("w:p", &[]);
                    doc_w.open_tag("w:r", &[]);
                    doc_w.empty_tag("w:br", &[("w:type", "column")]);
                    doc_w.close_tag("w:r");
                    doc_w.close_tag("w:p");
                }
                InteropBreakKind::None => {}
            }
        }

        let mut block_bookmarks: Vec<(u32, String)> = Vec::new();
        for bm in &ext.bookmarks {
            if bm.block_idx == block_idx {
                block_bookmarks.push((bm.id, bm.name.clone()));
            }
        }
        if let Some(be) = be {
            for bname in &be.bookmark_names {
                if !block_bookmarks.iter().any(|(_, n)| n == bname) {
                    let bid = next_bookmark_id;
                    next_bookmark_id += 1;
                    block_bookmarks.push((bid, bname.clone()));
                }
            }
        }

        match block {
            InteropBlock::Heading { level, spans } => {
                stats.paragraph_count += 1;
                let style_id = format!("Heading{}", (*level).clamp(1, 6));
                doc_w.open_tag("w:p", &[]);
                doc_w.open_tag("w:pPr", &[]);
                doc_w.empty_tag("w:pStyle", &[("w:val", &style_id)]);
                doc_w.close_tag("w:pPr");
                for (bid, bname) in &block_bookmarks {
                    doc_w.empty_tag(
                        "w:bookmarkStart",
                        &[("w:id", &bid.to_string()), ("w:name", bname)],
                    );
                }
                write_docx_spans_ext(
                    &mut doc_w,
                    block_idx,
                    spans,
                    ext,
                    &mut rels,
                    &mut next_rid,
                    &mut next_rev_id,
                    &mut stats,
                );
                for (bid, _) in &block_bookmarks {
                    doc_w.empty_tag("w:bookmarkEnd", &[("w:id", &bid.to_string())]);
                }
                doc_w.close_tag("w:p");
            }
            InteropBlock::Paragraph { alignment, spans } => {
                stats.paragraph_count += 1;
                let is_quote = be.is_some_and(|b| b.is_blockquote || b.is_callout);
                let is_hr = be.is_some_and(|b| b.is_horizontal_rule);
                doc_w.open_tag("w:p", &[]);
                let jc_opt = map_docx_jc(*alignment);
                if jc_opt.is_some() || is_quote || is_hr {
                    doc_w.open_tag("w:pPr", &[]);
                    if let Some(jc) = jc_opt {
                        doc_w.empty_tag("w:jc", &[("w:val", jc)]);
                    }
                    if is_quote {
                        doc_w.empty_tag("w:ind", &[("w:left", "720")]);
                        doc_w.open_tag("w:pBdr", &[]);
                        doc_w.empty_tag(
                            "w:left",
                            &[
                                ("w:val", "single"),
                                ("w:sz", "12"),
                                ("w:space", "8"),
                                ("w:color", "94A3B8"),
                            ],
                        );
                        doc_w.close_tag("w:pBdr");
                    }
                    if is_hr {
                        doc_w.open_tag("w:pBdr", &[]);
                        doc_w.empty_tag(
                            "w:bottom",
                            &[
                                ("w:val", "single"),
                                ("w:sz", "6"),
                                ("w:space", "1"),
                                ("w:color", "CBD5E1"),
                            ],
                        );
                        doc_w.close_tag("w:pBdr");
                    }
                    doc_w.close_tag("w:pPr");
                }
                for (bid, bname) in &block_bookmarks {
                    doc_w.empty_tag(
                        "w:bookmarkStart",
                        &[("w:id", &bid.to_string()), ("w:name", bname)],
                    );
                }
                write_docx_spans_ext(
                    &mut doc_w,
                    block_idx,
                    spans,
                    ext,
                    &mut rels,
                    &mut next_rid,
                    &mut next_rev_id,
                    &mut stats,
                );
                for (bid, _) in &block_bookmarks {
                    doc_w.empty_tag("w:bookmarkEnd", &[("w:id", &bid.to_string())]);
                }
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
                write_docx_spans_ext(
                    &mut doc_w,
                    block_idx,
                    spans,
                    ext,
                    &mut rels,
                    &mut next_rid,
                    &mut next_rev_id,
                    &mut stats,
                );
                doc_w.close_tag("w:p");
            }
            InteropBlock::Table(tbl) => {
                stats.table_count += 1;
                write_docx_table_ext(&mut doc_w, block_idx, tbl, ext, &mut stats);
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
                let ext_name = if im.mime_type.contains("jpeg") {
                    "jpg"
                } else if im.mime_type.contains("gif") {
                    "gif"
                } else {
                    "png"
                };
                let rel_target = format!("media/image{}.{}", idx, ext_name);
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

    for tb in &ext.floating_textboxes {
        next_doc_pr_id += 1;
        stats.paragraph_count += 1;
        write_docx_anchored_textbox(&mut doc_w, next_doc_pr_id, tb);
    }

    let final_sec = ext.sections.last().unwrap_or(&primary_sec);
    write_docx_sect_pr(&mut doc_w, final_sec, &header_parts, &footer_parts, None);
    doc_w.close_tag("w:body");
    doc_w.close_tag("w:document");

    let header_names: Vec<&str> = header_parts.iter().map(|(_, _, n, _)| n.as_str()).collect();
    let footer_names: Vec<&str> = footer_parts.iter().map(|(_, _, n, _)| n.as_str()).collect();

    let mut zip_entries = vec![
        ZipOutEntry::deflated(
            "[Content_Types].xml",
            build_content_types_xml(
                has_footnotes,
                has_comments,
                has_settings,
                &header_names,
                &footer_names,
            ),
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
    if has_comments {
        zip_entries.push(ZipOutEntry::deflated(
            "word/comments.xml",
            build_comments_xml(&ext.comments),
        ));
    }
    if has_settings {
        zip_entries.push(ZipOutEntry::deflated(
            "word/settings.xml",
            build_settings_xml(primary_sec.even_and_odd_headers),
        ));
    }
    for (_, _, fname, txt) in &header_parts {
        zip_entries.push(ZipOutEntry::deflated(
            format!("word/{}", fname),
            build_hdr_ftr_xml("w:hdr", txt),
        ));
    }
    for (_, _, fname, txt) in &footer_parts {
        zip_entries.push(ZipOutEntry::deflated(
            format!("word/{}", fname),
            build_hdr_ftr_xml("w:ftr", txt),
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

fn write_docx_sect_pr(
    w: &mut XmlWriter,
    sec: &InteropSectionExt,
    header_parts: &[(String, &'static str, String, String)],
    footer_parts: &[(String, &'static str, String, String)],
    section_type: Option<&str>,
) {
    let pw_twips = ((sec.page_width_pt.max(72.0) * 20.0).round() as u32).to_string();
    let ph_twips = ((sec.page_height_pt.max(72.0) * 20.0).round() as u32).to_string();
    let mt_twips = ((sec.margins_tblr_pt[0].max(0.0) * 20.0).round() as u32).to_string();
    let mb_twips = ((sec.margins_tblr_pt[1].max(0.0) * 20.0).round() as u32).to_string();
    let ml_twips = ((sec.margins_tblr_pt[2].max(0.0) * 20.0).round() as u32).to_string();
    let mr_twips = ((sec.margins_tblr_pt[3].max(0.0) * 20.0).round() as u32).to_string();

    w.open_tag("w:sectPr", &[]);
    if let Some(st) = section_type {
        w.empty_tag("w:type", &[("w:val", st)]);
    }
    for (rid, htype, _, _) in header_parts {
        w.empty_tag("w:headerReference", &[("w:type", htype), ("r:id", rid)]);
    }
    for (rid, ftype, _, _) in footer_parts {
        w.empty_tag("w:footerReference", &[("w:type", ftype), ("r:id", rid)]);
    }
    if sec.landscape {
        w.empty_tag(
            "w:pgSz",
            &[
                ("w:w", &pw_twips),
                ("w:h", &ph_twips),
                ("w:orient", "landscape"),
            ],
        );
    } else {
        w.empty_tag("w:pgSz", &[("w:w", &pw_twips), ("w:h", &ph_twips)]);
    }
    w.empty_tag(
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
    if sec.column_count > 1 {
        let num_str = sec.column_count.to_string();
        w.empty_tag("w:cols", &[("w:num", &num_str), ("w:space", "480")]);
    }
    if sec.title_page {
        w.empty_tag("w:titlePg", &[]);
    }
    w.close_tag("w:sectPr");
}

fn write_docx_anchored_textbox(w: &mut XmlWriter, doc_pr_id: u32, tb: &InteropFloatingTextbox) {
    let x_emu = ((tb.x_pt.max(0.0) * 12_700.0).round() as i64).to_string();
    let y_emu = ((tb.y_pt.max(0.0) * 12_700.0).round() as i64).to_string();
    let cx = ((tb.width_pt.max(36.0) * 12_700.0).round() as u64).to_string();
    let cy = ((tb.height_pt.max(24.0) * 12_700.0).round() as u64).to_string();
    let id_str = doc_pr_id.to_string();
    let name_str = format!("TextBox {}", doc_pr_id);

    w.open_tag("w:p", &[]);
    w.open_tag("w:r", &[]);
    w.open_tag("w:drawing", &[]);
    w.open_tag(
        "wp:anchor",
        &[
            ("distT", "0"),
            ("distB", "0"),
            ("distL", "114300"),
            ("distR", "114300"),
            ("simplePos", "0"),
            ("relativeHeight", "251658240"),
            ("behindDoc", "0"),
            ("locked", "0"),
            ("layoutInCell", "1"),
            ("allowOverlap", "1"),
        ],
    );
    w.empty_tag("wp:simplePos", &[("x", "0"), ("y", "0")]);
    w.open_tag("wp:positionH", &[("relativeFrom", "page")]);
    w.text_elem("wp:posOffset", &[], &x_emu);
    w.close_tag("wp:positionH");
    w.open_tag("wp:positionV", &[("relativeFrom", "page")]);
    w.text_elem("wp:posOffset", &[], &y_emu);
    w.close_tag("wp:positionV");
    w.empty_tag("wp:extent", &[("cx", &cx), ("cy", &cy)]);
    w.empty_tag("wp:wrapSquare", &[("wrapText", "bothSides")]);
    w.empty_tag("wp:docPr", &[("id", &id_str), ("name", &name_str)]);
    w.open_tag("a:graphic", &[]);
    w.open_tag("a:graphicData", &[("uri", NS_WPS)]);
    w.open_tag("wps:wsp", &[]);
    w.open_tag("wps:spPr", &[]);
    w.open_tag("a:xfrm", &[]);
    w.empty_tag("a:off", &[("x", "0"), ("y", "0")]);
    w.empty_tag("a:ext", &[("cx", &cx), ("cy", &cy)]);
    w.close_tag("a:xfrm");
    w.empty_tag("a:prstGeom", &[("prst", "rect")]);
    if let Some(ref fill) = tb.fill_hex {
        let clean = fill.trim_start_matches('#');
        w.open_tag("a:solidFill", &[]);
        w.empty_tag("a:srgbClr", &[("val", clean)]);
        w.close_tag("a:solidFill");
    }
    if let Some(ref stroke) = tb.stroke_hex {
        let clean = stroke.trim_start_matches('#');
        w.open_tag("a:ln", &[("w", "12700")]);
        w.open_tag("a:solidFill", &[]);
        w.empty_tag("a:srgbClr", &[("val", clean)]);
        w.close_tag("a:solidFill");
        w.close_tag("a:ln");
    }
    w.close_tag("wps:spPr");
    w.open_tag("wps:txbx", &[]);
    w.open_tag("w:txbxContent", &[]);
    for line in tb.text.split('\n') {
        w.open_tag("w:p", &[]);
        w.open_tag("w:r", &[]);
        w.text_elem("w:t", &[("xml:space", "preserve")], line);
        w.close_tag("w:r");
        w.close_tag("w:p");
    }
    w.close_tag("w:txbxContent");
    w.close_tag("wps:txbx");
    w.close_tag("wps:wsp");
    w.close_tag("a:graphicData");
    w.close_tag("a:graphic");
    w.close_tag("wp:anchor");
    w.close_tag("w:drawing");
    w.close_tag("w:r");
    w.close_tag("w:p");
}

fn map_docx_jc(align: TextAlignment) -> Option<&'static str> {
    match align {
        TextAlignment::Center => Some("center"),
        TextAlignment::Right => Some("right"),
        TextAlignment::Justified => Some("both"),
        TextAlignment::Natural | TextAlignment::Left => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn write_docx_spans_ext(
    w: &mut XmlWriter,
    block_idx: usize,
    spans: &[InteropSpan],
    ext: &InteropIrExtensions,
    rels: &mut Vec<(String, &'static str, String, bool)>,
    next_rid: &mut usize,
    next_rev_id: &mut u32,
    stats: &mut DocxExportStats,
) {
    for (span_idx, sp) in spans.iter().enumerate() {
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
        let se = ext.span_ext.get(&(block_idx, span_idx));
        let comment_ids: &[u32] = se.map(|e| e.comment_ids.as_slice()).unwrap_or(&[]);
        for &cid in comment_ids {
            w.empty_tag("w:commentRangeStart", &[("w:id", &cid.to_string())]);
        }

        let rev_kind = se.and_then(|e| e.tracked_change.as_ref());
        let is_deletion = matches!(rev_kind, Some(InteropTrackedChange::Deletion { .. }));
        if let Some(tc) = rev_kind {
            let rid_str = next_rev_id.to_string();
            *next_rev_id += 1;
            let (tag, author, date_opt) = match tc {
                InteropTrackedChange::Insertion { author, date_iso } => {
                    ("w:ins", author.as_str(), date_iso.as_deref())
                }
                InteropTrackedChange::Deletion { author, date_iso } => {
                    ("w:del", author.as_str(), date_iso.as_deref())
                }
            };
            let date_val = date_opt.unwrap_or("2026-12-27T00:00:00Z");
            w.open_tag(
                tag,
                &[
                    ("w:id", &rid_str),
                    ("w:author", author),
                    ("w:date", date_val),
                ],
            );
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
            || sp.link_url.is_some()
            || se.is_some_and(|e| {
                e.font_family.is_some()
                    || e.background_color_hex.is_some()
                    || e.tracking_em.is_some()
                    || e.capitalization != InteropCapitalization::None
            });
        if has_rpr {
            w.open_tag("w:rPr", &[]);
            if let Some(fam) = se.and_then(|e| e.font_family.as_deref()) {
                w.empty_tag(
                    "w:rFonts",
                    &[("w:ascii", fam), ("w:hAnsi", fam), ("w:eastAsia", fam)],
                );
            } else if sp.monospace {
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
            if let Some(se) = se {
                match se.capitalization {
                    InteropCapitalization::AllCaps => w.empty_tag("w:caps", &[]),
                    InteropCapitalization::SmallCaps => w.empty_tag("w:smallCaps", &[]),
                    InteropCapitalization::None => {}
                }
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
            if let Some(bg) = se.and_then(|e| e.background_color_hex.as_deref()) {
                let clean = bg.trim_start_matches('#');
                w.empty_tag(
                    "w:shd",
                    &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", clean)],
                );
            }
            if let Some(tr) = se.and_then(|e| e.tracking_em) {
                let twips = ((tr * 200.0).round() as i32).to_string();
                w.empty_tag("w:spacing", &[("w:val", &twips)]);
            }
            if let Some(sz_pt) = sp.font_size_pt {
                let half_pts = ((sz_pt.max(4.0) * 2.0).round() as u32).to_string();
                w.empty_tag("w:sz", &[("w:val", &half_pts)]);
            }
            w.close_tag("w:rPr");
        }
        if is_deletion {
            w.text_elem("w:delText", &[("xml:space", "preserve")], &sp.text);
        } else {
            w.text_elem("w:t", &[("xml:space", "preserve")], &sp.text);
        }
        w.close_tag("w:r");
        if link_rid.is_some() {
            w.close_tag("w:hyperlink");
        }
        if let Some(tc) = rev_kind {
            match tc {
                InteropTrackedChange::Insertion { .. } => w.close_tag("w:ins"),
                InteropTrackedChange::Deletion { .. } => w.close_tag("w:del"),
            }
        }
        for &cid in comment_ids {
            let cid_s = cid.to_string();
            w.empty_tag("w:commentRangeEnd", &[("w:id", &cid_s)]);
            w.open_tag("w:r", &[]);
            w.empty_tag("w:commentReference", &[("w:id", &cid_s)]);
            w.close_tag("w:r");
        }
    }
}

fn write_docx_table_ext(
    w: &mut XmlWriter,
    block_idx: usize,
    tbl: &InteropTable,
    ext: &InteropIrExtensions,
    stats: &mut DocxExportStats,
) {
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
            let ce = ext.cell_ext.get(&(block_idx, r as u32, c as u32));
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
            if let Some(bhex) = ce.and_then(|e| e.border_hex.as_deref()) {
                let clean = bhex.trim_start_matches('#');
                let sz = ((ce.and_then(|e| e.border_width_pt).unwrap_or(0.75) * 8.0).round()
                    as u32)
                    .clamp(2, 48)
                    .to_string();
                w.open_tag("w:tcBorders", &[]);
                for side in ["top", "left", "bottom", "right"] {
                    w.empty_tag(
                        &format!("w:{}", side),
                        &[
                            ("w:val", "single"),
                            ("w:sz", &sz),
                            ("w:space", "0"),
                            ("w:color", clean),
                        ],
                    );
                }
                w.close_tag("w:tcBorders");
            }
            if let Some(bg) = ce.and_then(|e| e.bg_hex.as_deref()) {
                let clean = bg.trim_start_matches('#');
                w.empty_tag(
                    "w:shd",
                    &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", clean)],
                );
            } else if cell.shaded {
                w.empty_tag(
                    "w:shd",
                    &[
                        ("w:val", "clear"),
                        ("w:color", "auto"),
                        ("w:fill", "F1F5F9"),
                    ],
                );
            }
            if let Some(ce) = ce {
                let va = match ce.v_align {
                    InteropCellVAlign::Top => Some("top"),
                    InteropCellVAlign::Center => None,
                    InteropCellVAlign::Bottom => Some("bottom"),
                };
                if let Some(v) = va {
                    w.empty_tag("w:vAlign", &[("w:val", v)]);
                }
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
                let has_cell_rpr = cell.bold
                    || ce.is_some_and(|e| {
                        e.italic || e.fg_hex.is_some() || e.font_size_pt.is_some()
                    });
                if has_cell_rpr {
                    w.open_tag("w:rPr", &[]);
                    if cell.bold {
                        w.empty_tag("w:b", &[]);
                    }
                    if ce.is_some_and(|e| e.italic) {
                        w.empty_tag("w:i", &[]);
                    }
                    if let Some(fg) = ce.and_then(|e| e.fg_hex.as_deref()) {
                        let clean = fg.trim_start_matches('#');
                        w.empty_tag("w:color", &[("w:val", clean)]);
                    }
                    if let Some(sz) = ce.and_then(|e| e.font_size_pt) {
                        let hp = ((sz.max(4.0) * 2.0).round() as u32).to_string();
                        w.empty_tag("w:sz", &[("w:val", &hp)]);
                    }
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
        _ => {}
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

#[derive(Debug, Clone, Default)]
struct DocxStyleDef {
    based_on: Option<String>,
    outline_level: Option<u8>,
    alignment: Option<TextAlignment>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strikethru: Option<bool>,
    color_hex: Option<String>,
    font_size_pt: Option<f32>,
    font_family: Option<String>,
}

fn parse_docx_styles_map(arena: &XmlArena) -> BTreeMap<String, DocxStyleDef> {
    let mut raw: BTreeMap<String, DocxStyleDef> = BTreeMap::new();
    let mut snodes = Vec::new();
    arena.find_all_local(arena.root, "style", &mut snodes);
    for sid_node in snodes {
        let Some(style_id) = arena.node(sid_node).attr("styleId") else {
            continue;
        };
        let mut def = DocxStyleDef::default();
        for &ch in arena.children_of(sid_node) {
            let cn = arena.node(ch);
            match cn.local_name() {
                "basedOn" => {
                    if let Some(v) = cn.attr("val") {
                        def.based_on = Some(v.to_string());
                    }
                }
                "pPr" => {
                    if let Some(ol) = arena.find_first_local(ch, "outlineLvl") {
                        if let Some(v) = arena
                            .node(ol)
                            .attr("val")
                            .and_then(|s| s.parse::<u8>().ok())
                        {
                            if v < 6 {
                                def.outline_level = Some(v + 1);
                            }
                        }
                    }
                    if let Some(jc) = arena.find_first_local(ch, "jc") {
                        if let Some(val) = arena.node(jc).attr("val") {
                            def.alignment = Some(match val {
                                "center" => TextAlignment::Center,
                                "right" | "end" => TextAlignment::Right,
                                "both" | "distribute" => TextAlignment::Justified,
                                _ => TextAlignment::Left,
                            });
                        }
                    }
                }
                "rPr" => {
                    for &pr in arena.children_of(ch) {
                        let pn = arena.node(pr);
                        match pn.local_name() {
                            "b" => {
                                def.bold = Some(
                                    pn.attr("val")
                                        .map(|v| v != "0" && v != "false")
                                        .unwrap_or(true),
                                );
                            }
                            "i" => {
                                def.italic = Some(
                                    pn.attr("val")
                                        .map(|v| v != "0" && v != "false")
                                        .unwrap_or(true),
                                );
                            }
                            "u" => {
                                def.underline =
                                    Some(pn.attr("val").map(|v| v != "none").unwrap_or(true));
                            }
                            "strike" => def.strikethru = Some(true),
                            "color" => {
                                if let Some(val) = pn.attr("val") {
                                    if let Some(hex) = parse_docx_hex6_color(val) {
                                        def.color_hex = Some(hex);
                                    }
                                }
                            }
                            "sz" => {
                                if let Some(v) = pn.attr("val").and_then(|s| s.parse::<f32>().ok())
                                {
                                    def.font_size_pt = Some((v * 0.5).max(4.0));
                                }
                            }
                            "rFonts" => {
                                if let Some(a) = pn.attr("ascii").or_else(|| pn.attr("hAnsi")) {
                                    if !a.is_empty() {
                                        def.font_family = Some(a.to_string());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        raw.insert(style_id.to_string(), def);
    }

    let mut resolved = BTreeMap::new();
    for (id, base) in &raw {
        let mut merged = base.clone();
        let mut cur = base.based_on.clone();
        let mut hops = 0usize;
        while let Some(pid) = cur {
            if hops >= 16 || pid == *id {
                break;
            }
            if let Some(p) = raw.get(&pid) {
                if merged.outline_level.is_none() {
                    merged.outline_level = p.outline_level;
                }
                if merged.alignment.is_none() {
                    merged.alignment = p.alignment;
                }
                if merged.bold.is_none() {
                    merged.bold = p.bold;
                }
                if merged.italic.is_none() {
                    merged.italic = p.italic;
                }
                if merged.underline.is_none() {
                    merged.underline = p.underline;
                }
                if merged.strikethru.is_none() {
                    merged.strikethru = p.strikethru;
                }
                if merged.color_hex.is_none() {
                    merged.color_hex = p.color_hex.clone();
                }
                if merged.font_size_pt.is_none() {
                    merged.font_size_pt = p.font_size_pt;
                }
                if merged.font_family.is_none() {
                    merged.font_family = p.font_family.clone();
                }
                cur = p.based_on.clone();
            } else {
                break;
            }
            hops += 1;
        }
        resolved.insert(id.clone(), merged);
    }
    resolved
}

type ParsedDocxTable = (InteropTable, BTreeMap<(u32, u32), InteropCellExt>);

#[allow(clippy::too_many_arguments)]
fn parse_docx_sect_pr(
    arena: &XmlArena,
    sect_id: XmlNodeId,
    block_idx: usize,
    rel_targets: &BTreeMap<String, (String, String)>,
    parts: &BTreeMap<String, Vec<u8>>,
    even_and_odd_headers: bool,
    budget: &SecurityBudget,
    ir: &mut InteropDocumentIr,
) -> InteropSectionExt {
    let mut sec = InteropSectionExt {
        block_idx,
        even_and_odd_headers,
        ..InteropSectionExt::default()
    };
    if let Some(pgsz) = arena.find_first_local(sect_id, "pgSz") {
        let n = arena.node(pgsz);
        if let Some(w) = n.attr("w").and_then(|v| v.parse::<f32>().ok()) {
            sec.page_width_pt = (w / 20.0).max(72.0);
        }
        if let Some(h) = n.attr("h").and_then(|v| v.parse::<f32>().ok()) {
            sec.page_height_pt = (h / 20.0).max(72.0);
        }
        sec.landscape = n
            .attr("orient")
            .is_some_and(|v| v.eq_ignore_ascii_case("landscape"))
            || sec.page_width_pt > sec.page_height_pt;
    }
    if let Some(pgmar) = arena.find_first_local(sect_id, "pgMar") {
        let n = arena.node(pgmar);
        if let Some(t) = n.attr("top").and_then(|v| v.parse::<f32>().ok()) {
            sec.margins_tblr_pt[0] = (t / 20.0).max(0.0);
        }
        if let Some(b) = n.attr("bottom").and_then(|v| v.parse::<f32>().ok()) {
            sec.margins_tblr_pt[1] = (b / 20.0).max(0.0);
        }
        if let Some(l) = n.attr("left").and_then(|v| v.parse::<f32>().ok()) {
            sec.margins_tblr_pt[2] = (l / 20.0).max(0.0);
        }
        if let Some(r) = n.attr("right").and_then(|v| v.parse::<f32>().ok()) {
            sec.margins_tblr_pt[3] = (r / 20.0).max(0.0);
        }
    }
    if let Some(cols) = arena.find_first_local(sect_id, "cols") {
        if let Some(num) = arena
            .node(cols)
            .attr("num")
            .and_then(|v| v.parse::<u8>().ok())
        {
            sec.column_count = num.clamp(1, 12);
        }
    }
    if arena.find_first_local(sect_id, "titlePg").is_some() {
        sec.title_page = true;
    }

    let read_part_text = |rid: &str| -> Option<String> {
        let (target, _) = rel_targets.get(rid)?;
        let key = if target.starts_with("word/") {
            target.clone()
        } else {
            format!("word/{}", target.trim_start_matches('/'))
        };
        let bytes = parts.get(&key)?;
        let xml = std::str::from_utf8(bytes).ok()?;
        let sub = XmlArena::parse_xml(xml, false, budget).ok()?;
        let t = sub.collect_text(sub.root).trim().to_string();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    };

    for &ch in arena.children_of(sect_id) {
        let cn = arena.node(ch);
        if cn.is_element_local("headerReference") {
            let htype = cn.attr("type").unwrap_or("default");
            if let Some(rid) = cn.attr("id") {
                if let Some(txt) = read_part_text(rid) {
                    match htype {
                        "first" => sec.first_header_text = Some(txt),
                        "even" => sec.even_header_text = Some(txt),
                        _ => {
                            if ir.header_text.is_empty() {
                                ir.header_text = txt;
                            }
                        }
                    }
                }
            }
        } else if cn.is_element_local("footerReference") {
            let ftype = cn.attr("type").unwrap_or("default");
            if let Some(rid) = cn.attr("id") {
                if let Some(txt) = read_part_text(rid) {
                    match ftype {
                        "first" => sec.first_footer_text = Some(txt),
                        "even" => sec.even_footer_text = Some(txt),
                        _ => {
                            if ir.footer_text.is_empty() {
                                ir.footer_text = txt;
                            }
                        }
                    }
                }
            }
        }
    }
    sec
}

pub fn import_docx_to_pages(
    docx_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    let (ir, ext) = parse_docx_into_ir_with_extensions(docx_bytes, budget)?;
    materialize_ir_with_extensions(&ir, &ext, budget)
}

/// Parses a DOCX archive into [`InteropDocumentIr`] and its rich [`InteropIrExtensions`] sidecar.
#[doc(hidden)]
pub fn parse_docx_into_ir_with_extensions(
    docx_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(InteropDocumentIr, InteropIrExtensions), InteropError> {
    budget.validate()?;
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

    let styles_map = if let Some(st_bytes) = parts.get("word/styles.xml") {
        if let Ok(st_str) = std::str::from_utf8(st_bytes) {
            if let Ok(st_arena) = XmlArena::parse_xml(st_str, false, budget) {
                parse_docx_styles_map(&st_arena)
            } else {
                BTreeMap::new()
            }
        } else {
            BTreeMap::new()
        }
    } else {
        BTreeMap::new()
    };

    let even_and_odd_headers = parts
        .get("word/settings.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| XmlArena::parse_xml(s, false, budget).ok())
        .is_some_and(|a| a.find_first_local(a.root, "evenAndOddHeaders").is_some());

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

    let mut ext = InteropIrExtensions::default();
    if let Some(cm_bytes) = parts.get("word/comments.xml") {
        if let Ok(cm_str) = std::str::from_utf8(cm_bytes) {
            if let Ok(cm_arena) = XmlArena::parse_xml(cm_str, false, budget) {
                let mut cm_nodes = Vec::new();
                cm_arena.find_all_local(cm_arena.root, "comment", &mut cm_nodes);
                for cnode in cm_nodes {
                    let cn = cm_arena.node(cnode);
                    if let Some(id) = cn.attr("id").and_then(|v| v.parse::<u32>().ok()) {
                        let author = cn.attr("author").unwrap_or("Reviewer").to_string();
                        let date_iso = cn.attr("date").map(|s| s.to_string());
                        let text = cm_arena.collect_text(cnode).trim().to_string();
                        ext.comments.push(InteropComment {
                            id,
                            author,
                            text,
                            resolved: false,
                            date_iso,
                        });
                    }
                }
            }
        }
    }

    let mut ir = InteropDocumentIr {
        footnotes,
        ..InteropDocumentIr::default()
    };

    let mut active_comments: BTreeSet<u32> = BTreeSet::new();
    let mut pending_break = InteropBreakKind::None;

    if let Some(body_id) = doc_arena.find_first_local(doc_arena.root, "body") {
        for &child_id in doc_arena.children_of(body_id) {
            let child = doc_arena.node(child_id);
            if child.is_element_local("p") {
                parse_docx_paragraph(
                    &doc_arena,
                    child_id,
                    &styles_map,
                    &rel_targets,
                    &ordered_num_ids,
                    &parts,
                    even_and_odd_headers,
                    budget,
                    &mut active_comments,
                    &mut pending_break,
                    &mut ir,
                    &mut ext,
                )?;
            } else if child.is_element_local("tbl") {
                let block_idx = ir.blocks.len();
                if let Some((itbl, cell_exts)) = parse_docx_table_ext(&doc_arena, child_id, budget)?
                {
                    for ((r, c), ce) in cell_exts {
                        ext.cell_ext.insert((block_idx, r, c), ce);
                    }
                    if pending_break != InteropBreakKind::None {
                        ext.block_ext.entry(block_idx).or_default().break_before = pending_break;
                        pending_break = InteropBreakKind::None;
                    }
                    ir.blocks.push(InteropBlock::Table(itbl));
                }
            } else if child.is_element_local("sectPr") {
                let sec = parse_docx_sect_pr(
                    &doc_arena,
                    child_id,
                    0,
                    &rel_targets,
                    &parts,
                    even_and_odd_headers,
                    budget,
                    &mut ir,
                );
                ir.page_setup.page_width_pt = sec.page_width_pt;
                ir.page_setup.page_height_pt = sec.page_height_pt;
                ir.page_setup.top_margin_pt = sec.margins_tblr_pt[0];
                ir.page_setup.bottom_margin_pt = sec.margins_tblr_pt[1];
                ir.page_setup.left_margin_pt = sec.margins_tblr_pt[2];
                ir.page_setup.right_margin_pt = sec.margins_tblr_pt[3];
                ext.sections.push(sec);
            }
        }
    }

    Ok((ir, ext))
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

#[allow(clippy::too_many_arguments)]
fn parse_docx_paragraph(
    arena: &XmlArena,
    p_id: XmlNodeId,
    styles_map: &BTreeMap<String, DocxStyleDef>,
    rel_targets: &BTreeMap<String, (String, String)>,
    ordered_num_ids: &BTreeMap<String, bool>,
    parts: &BTreeMap<String, Vec<u8>>,
    even_and_odd_headers: bool,
    budget: &SecurityBudget,
    active_comments: &mut BTreeSet<u32>,
    pending_break: &mut InteropBreakKind,
    ir: &mut InteropDocumentIr,
    ext: &mut InteropIrExtensions,
) -> Result<(), InteropError> {
    let mut heading_level: Option<u8> = None;
    let mut list_info: Option<(bool, u8)> = None;
    let mut alignment = TextAlignment::Natural;
    let mut style_defaults: Option<&DocxStyleDef> = None;
    let mut is_blockquote = false;
    let mut is_hr = false;
    let mut para_sect_pr: Option<XmlNodeId> = None;

    for &ch in arena.children_of(p_id) {
        if arena.node(ch).is_element_local("pPr") {
            if let Some(ps) = arena.find_first_local(ch, "pStyle") {
                if let Some(val) = arena.node(ps).attr("val") {
                    if let Some(sdef) = styles_map.get(val) {
                        style_defaults = Some(sdef);
                        if let Some(ol) = sdef.outline_level {
                            heading_level = Some(ol);
                        }
                        if let Some(al) = sdef.alignment {
                            alignment = al;
                        }
                    }
                    let low = val.to_ascii_lowercase();
                    if low == "title" {
                        heading_level = Some(1);
                    } else if let Some(rest) = low.strip_prefix("heading") {
                        if let Ok(lv) = rest.trim().parse::<u8>() {
                            heading_level = Some(lv.clamp(1, 6));
                        }
                    } else if low.contains("quote") {
                        is_blockquote = true;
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
            if let Some(pbdr) = arena.find_first_local(ch, "pBdr") {
                if arena.find_first_local(pbdr, "left").is_some() {
                    is_blockquote = true;
                }
                if arena.find_first_local(pbdr, "bottom").is_some()
                    && arena.find_first_local(pbdr, "left").is_none()
                {
                    is_hr = true;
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
            if let Some(sp) = arena.find_first_local(ch, "sectPr") {
                para_sect_pr = Some(sp);
            }
        }
    }

    let run_style_defaults = if heading_level.is_some() {
        None
    } else {
        style_defaults
    };

    let mut spans: Vec<InteropSpan> = Vec::new();
    let mut span_exts: Vec<Option<InteropSpanExt>> = Vec::new();
    let mut extra_blocks: Vec<InteropBlock> = Vec::new();
    let mut para_bookmarks: Vec<(u32, String)> = Vec::new();
    let mut saw_page_break = false;
    let mut saw_col_break = false;

    for &ch in arena.children_of(p_id) {
        let n = arena.node(ch);
        if n.is_element_local("commentRangeStart") {
            if let Some(id) = n.attr("id").and_then(|v| v.parse::<u32>().ok()) {
                active_comments.insert(id);
            }
        } else if n.is_element_local("commentRangeEnd") {
            if let Some(id) = n.attr("id").and_then(|v| v.parse::<u32>().ok()) {
                active_comments.remove(&id);
            }
        } else if n.is_element_local("bookmarkStart") {
            if let (Some(id), Some(name)) = (
                n.attr("id").and_then(|v| v.parse::<u32>().ok()),
                n.attr("name"),
            ) {
                if !name.is_empty() && !name.starts_with('_') {
                    para_bookmarks.push((id, name.to_string()));
                }
            }
        } else if n.is_element_local("r") {
            let br_kind = collect_docx_run_ext(
                arena,
                ch,
                None,
                None,
                run_style_defaults,
                active_comments,
                rel_targets,
                parts,
                &mut spans,
                &mut span_exts,
                &mut extra_blocks,
                &mut ext.floating_textboxes,
                ir.blocks.len(),
            );
            match br_kind {
                InteropBreakKind::PageBreak => saw_page_break = true,
                InteropBreakKind::ColumnBreak => saw_col_break = true,
                _ => {}
            }
        } else if n.is_element_local("ins") || n.is_element_local("del") {
            let author = n.attr("author").unwrap_or("Author").to_string();
            let date_iso = n.attr("date").map(|s| s.to_string());
            let tc = if n.is_element_local("del") {
                InteropTrackedChange::Deletion { author, date_iso }
            } else {
                InteropTrackedChange::Insertion { author, date_iso }
            };
            for &rch in arena.children_of(ch) {
                if arena.node(rch).is_element_local("r") {
                    let _ = collect_docx_run_ext(
                        arena,
                        rch,
                        None,
                        Some(tc.clone()),
                        run_style_defaults,
                        active_comments,
                        rel_targets,
                        parts,
                        &mut spans,
                        &mut span_exts,
                        &mut extra_blocks,
                        &mut ext.floating_textboxes,
                        ir.blocks.len(),
                    );
                }
            }
        } else if n.is_element_local("hyperlink") {
            let url = n
                .attr("id")
                .and_then(|rid| rel_targets.get(rid))
                .map(|(t, _)| t.clone());
            for &rch in arena.children_of(ch) {
                if arena.node(rch).is_element_local("r") {
                    let _ = collect_docx_run_ext(
                        arena,
                        rch,
                        url.clone(),
                        None,
                        run_style_defaults,
                        active_comments,
                        rel_targets,
                        parts,
                        &mut spans,
                        &mut span_exts,
                        &mut extra_blocks,
                        &mut ext.floating_textboxes,
                        ir.blocks.len(),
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
    if has_spans || is_hr {
        let block_idx = ir.blocks.len();
        for (si, se_opt) in span_exts.into_iter().enumerate() {
            if let Some(se) = se_opt {
                ext.span_ext.insert((block_idx, si), se);
            }
        }
        let mut be = InteropBlockExt {
            break_before: *pending_break,
            is_blockquote,
            is_callout: false,
            is_horizontal_rule: is_hr && !has_spans,
            bookmark_names: Vec::new(),
        };
        *pending_break = InteropBreakKind::None;
        for (bid, bname) in para_bookmarks {
            be.bookmark_names.push(bname.clone());
            ext.bookmarks.push(InteropBookmark {
                id: bid,
                name: bname,
                block_idx,
            });
        }
        if be.break_before != InteropBreakKind::None
            || be.is_blockquote
            || be.is_callout
            || be.is_horizontal_rule
            || !be.bookmark_names.is_empty()
        {
            ext.block_ext.insert(block_idx, be);
        }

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
    } else if saw_page_break {
        *pending_break = InteropBreakKind::PageBreak;
    } else if saw_col_break {
        *pending_break = InteropBreakKind::ColumnBreak;
    }

    if let Some(sp_id) = para_sect_pr {
        let st = arena
            .find_first_local(sp_id, "type")
            .and_then(|t| arena.node(t).attr("val"))
            .unwrap_or("nextPage");
        *pending_break = if st.eq_ignore_ascii_case("continuous") {
            InteropBreakKind::SectionBreakContinuous
        } else {
            InteropBreakKind::SectionBreakNextPage
        };
        let sec = parse_docx_sect_pr(
            arena,
            sp_id,
            ir.blocks.len(),
            rel_targets,
            parts,
            even_and_odd_headers,
            budget,
            ir,
        );
        ext.sections.push(sec);
    }

    ir.blocks.extend(extra_blocks);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn collect_docx_run_ext(
    arena: &XmlArena,
    r_id: XmlNodeId,
    link_url: Option<String>,
    tracked_change: Option<InteropTrackedChange>,
    style_defaults: Option<&DocxStyleDef>,
    active_comments: &BTreeSet<u32>,
    rel_targets: &BTreeMap<String, (String, String)>,
    parts: &BTreeMap<String, Vec<u8>>,
    spans: &mut Vec<InteropSpan>,
    span_exts: &mut Vec<Option<InteropSpanExt>>,
    extra_blocks: &mut Vec<InteropBlock>,
    floating_textboxes: &mut Vec<InteropFloatingTextbox>,
    cur_block_idx: usize,
) -> InteropBreakKind {
    let mut sp = InteropSpan {
        link_url,
        bold: style_defaults.and_then(|d| d.bold).unwrap_or(false),
        italic: style_defaults.and_then(|d| d.italic).unwrap_or(false),
        underline: style_defaults.and_then(|d| d.underline).unwrap_or(false),
        strikethru: style_defaults.and_then(|d| d.strikethru).unwrap_or(false),
        font_size_pt: style_defaults.and_then(|d| d.font_size_pt),
        color_hex: style_defaults.and_then(|d| d.color_hex.clone()),
        ..InteropSpan::default()
    };
    let mut se = InteropSpanExt {
        font_family: style_defaults.and_then(|d| d.font_family.clone()),
        comment_ids: active_comments.iter().copied().collect(),
        tracked_change,
        ..InteropSpanExt::default()
    };
    let mut break_kind = InteropBreakKind::None;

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
                    "caps" => se.capitalization = InteropCapitalization::AllCaps,
                    "smallCaps" => se.capitalization = InteropCapitalization::SmallCaps,
                    "vertAlign" => match pn.attr("val") {
                        Some("superscript") => sp.superscript = true,
                        Some("subscript") => sp.subscript = true,
                        _ => {}
                    },
                    "rFonts" => {
                        if let Some(a) = pn.attr("ascii").or_else(|| pn.attr("hAnsi")) {
                            if !a.is_empty() {
                                se.font_family = Some(a.to_string());
                                if a.to_ascii_lowercase().contains("menlo")
                                    || a.to_ascii_lowercase().contains("mono")
                                    || a.to_ascii_lowercase().contains("courier")
                                {
                                    sp.monospace = true;
                                }
                            }
                        }
                    }
                    "color" => {
                        if let Some(val) = pn.attr("val") {
                            if let Some(hex) = parse_docx_hex6_color(val) {
                                sp.color_hex = Some(hex);
                            }
                        }
                    }
                    "shd" => {
                        if let Some(fill) = pn.attr("fill") {
                            if let Some(hex) = parse_docx_hex6_color(fill) {
                                se.background_color_hex = Some(hex);
                            }
                        }
                    }
                    "spacing" => {
                        if let Some(v) = pn.attr("val").and_then(|s| s.parse::<f32>().ok()) {
                            se.tracking_em = Some(v / 200.0);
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
        } else if cn.is_element_local("t") || cn.is_element_local("delText") {
            sp.text.push_str(&arena.collect_text(ch));
        } else if cn.is_element_local("tab") {
            sp.text.push('\t');
        } else if cn.is_element_local("br") {
            match cn.attr("type") {
                Some("page") => break_kind = InteropBreakKind::PageBreak,
                Some("column") => break_kind = InteropBreakKind::ColumnBreak,
                _ => sp.text.push(' '),
            }
        } else if cn.is_element_local("footnoteReference") {
            if let Some(fid) = cn.attr("id").and_then(|v| v.parse::<u32>().ok()) {
                if !sp.text.is_empty() {
                    spans.push(sp.clone());
                    span_exts.push(wrap_non_empty_span_ext(&se));
                    sp.text.clear();
                }
                spans.push(InteropSpan {
                    footnote_id: Some(fid),
                    ..InteropSpan::default()
                });
                span_exts.push(None);
            }
        } else if cn.is_element_local("drawing") {
            if let Some(txbx_id) = arena.find_first_local(ch, "txbxContent") {
                let tb_text = arena.collect_text(txbx_id).trim().to_string();
                if !tb_text.is_empty() {
                    let (x_pt, y_pt) = extract_anchor_xy_pt(arena, ch);
                    let (w_pt, h_pt) = extract_drawing_extent_pt(arena, ch, (180.0, 80.0));
                    let fill_hex = arena
                        .find_first_local(ch, "solidFill")
                        .and_then(|sf| arena.find_first_local(sf, "srgbClr"))
                        .and_then(|c| arena.node(c).attr("val"))
                        .and_then(parse_docx_hex6_color);
                    floating_textboxes.push(InteropFloatingTextbox {
                        x_pt,
                        y_pt,
                        width_pt: w_pt,
                        height_pt: h_pt,
                        text: tb_text,
                        fill_hex,
                        stroke_hex: None,
                        after_block_idx: cur_block_idx,
                    });
                }
            } else if let Some(blip) = arena.find_first_local(ch, "blip") {
                if let Some(rid) = arena.node(blip).attr("embed") {
                    if let Some((target, _)) = rel_targets.get(rid) {
                        let full_key = if target.starts_with("word/") {
                            target.clone()
                        } else {
                            format!("word/{}", target.trim_start_matches('/'))
                        };
                        if let Some(img_bytes) = parts.get(&full_key) {
                            let (w_pt, h_pt) = extract_drawing_extent_pt(arena, ch, (120.0, 90.0));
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
        span_exts.push(wrap_non_empty_span_ext(&se));
    }
    break_kind
}

fn wrap_non_empty_span_ext(se: &InteropSpanExt) -> Option<InteropSpanExt> {
    if se.font_family.is_some()
        || se.background_color_hex.is_some()
        || se.tracking_em.is_some()
        || se.capitalization != InteropCapitalization::None
        || !se.comment_ids.is_empty()
        || se.tracked_change.is_some()
    {
        Some(se.clone())
    } else {
        None
    }
}

fn extract_drawing_extent_pt(
    arena: &XmlArena,
    drawing_id: XmlNodeId,
    default_wh: (f32, f32),
) -> (f32, f32) {
    arena
        .find_first_local(drawing_id, "extent")
        .map(|ext| {
            let cx = arena
                .node(ext)
                .attr("cx")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or((default_wh.0 as f64) * 12_700.0);
            let cy = arena
                .node(ext)
                .attr("cy")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or((default_wh.1 as f64) * 12_700.0);
            ((cx / 12_700.0) as f32, (cy / 12_700.0) as f32)
        })
        .unwrap_or(default_wh)
}

fn extract_anchor_xy_pt(arena: &XmlArena, drawing_id: XmlNodeId) -> (f32, f32) {
    let x_pt = arena
        .find_first_local(drawing_id, "positionH")
        .and_then(|p| arena.find_first_local(p, "posOffset"))
        .and_then(|o| arena.collect_text(o).trim().parse::<f64>().ok())
        .map(|emu| (emu / 12_700.0) as f32)
        .unwrap_or(72.0);
    let y_pt = arena
        .find_first_local(drawing_id, "positionV")
        .and_then(|p| arena.find_first_local(p, "posOffset"))
        .and_then(|o| arena.collect_text(o).trim().parse::<f64>().ok())
        .map(|emu| (emu / 12_700.0) as f32)
        .unwrap_or(72.0);
    (x_pt, y_pt)
}

fn parse_docx_table_ext(
    arena: &XmlArena,
    tbl_id: XmlNodeId,
    budget: &SecurityBudget,
) -> Result<Option<ParsedDocxTable>, InteropError> {
    let mut name = String::from("Table 1");
    let mut col_widths_pt = Vec::new();
    let mut cell_exts: BTreeMap<(u32, u32), InteropCellExt> = BTreeMap::new();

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
                    if col_widths_pt.len() >= budget.max_table_cells() {
                        return Err(BudgetViolation::TableCellBudgetExceeded {
                            rows: 1,
                            cols: u32::try_from(col_widths_pt.len().saturating_add(1))
                                .unwrap_or(u32::MAX),
                            limit: budget.max_table_cells(),
                        }
                        .into());
                    }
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
        return Ok(None);
    }

    let rows_len = tr_ids.len();
    let rows_u32 =
        u32::try_from(rows_len).map_err(|_| BudgetViolation::TableCellBudgetExceeded {
            rows: u32::MAX,
            cols: 1,
            limit: budget.max_table_cells(),
        })?;
    budget.check_table_cells(
        rows_u32,
        u32::try_from(col_widths_pt.len().max(1)).unwrap_or(u32::MAX),
    )?;

    let mut header_rows = 0u32;
    let mut raw_rows: Vec<Vec<(InteropTableCell, bool, Option<InteropCellExt>)>> =
        Vec::with_capacity(tr_ids.len());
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
            let mut ce = InteropCellExt::default();
            let mut has_ce = false;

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
                if let Some(shd) = arena.find_first_local(tc_pr, "shd") {
                    shaded = true;
                    if let Some(fill) = arena.node(shd).attr("fill") {
                        if let Some(hex) = parse_docx_hex6_color(fill) {
                            ce.bg_hex = Some(hex);
                            has_ce = true;
                        }
                    }
                }
                if let Some(tcb) = arena.find_first_local(tc_pr, "tcBorders") {
                    for side in ["top", "bottom", "left", "right"] {
                        if let Some(sn) = arena.find_first_local(tcb, side) {
                            if let Some(col) = arena.node(sn).attr("color") {
                                if let Some(hex) = parse_docx_hex6_color(col) {
                                    ce.border_hex = Some(hex);
                                    has_ce = true;
                                }
                            }
                            if let Some(sz) = arena
                                .node(sn)
                                .attr("sz")
                                .and_then(|v| v.parse::<f32>().ok())
                            {
                                ce.border_width_pt = Some((sz / 8.0).max(0.25));
                                has_ce = true;
                            }
                            if ce.border_hex.is_some() {
                                break;
                            }
                        }
                    }
                }
                if let Some(va) = arena.find_first_local(tc_pr, "vAlign") {
                    if let Some(v) = arena.node(va).attr("val") {
                        ce.v_align = match v {
                            "top" => InteropCellVAlign::Top,
                            "bottom" => InteropCellVAlign::Bottom,
                            _ => InteropCellVAlign::Center,
                        };
                        if ce.v_align != InteropCellVAlign::Center {
                            has_ce = true;
                        }
                    }
                }
            }

            let txt = arena.collect_text(tc_id).trim().to_string();
            let bold = arena.find_first_local(tc_id, "b").is_some();
            if arena.find_first_local(tc_id, "i").is_some() {
                ce.italic = true;
                has_ce = true;
            }
            if let Some(col_n) = arena.find_first_local(tc_id, "color") {
                if let Some(val) = arena.node(col_n).attr("val") {
                    if let Some(hex) = parse_docx_hex6_color(val) {
                        ce.fg_hex = Some(hex);
                        has_ce = true;
                    }
                }
            }
            if let Some(sz_n) = arena.find_first_local(tc_id, "sz") {
                if let Some(val) = arena
                    .node(sz_n)
                    .attr("val")
                    .and_then(|v| v.parse::<f32>().ok())
                {
                    ce.font_size_pt = Some((val * 0.5).max(4.0));
                    has_ce = true;
                }
            }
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
            row_vec.push((cell, is_vmerge_cont, if has_ce { Some(ce) } else { None }));
            col_sum = col_sum.checked_add(col_span as usize).ok_or(
                BudgetViolation::TableCellBudgetExceeded {
                    rows: rows_u32,
                    cols: u32::MAX,
                    limit: budget.max_table_cells(),
                },
            )?;
            let cols_u32 = u32::try_from(col_sum).unwrap_or(u32::MAX);
            budget.check_table_cells(rows_u32, cols_u32)?;
        }
        max_cols = max_cols.max(col_sum);
        raw_rows.push(row_vec);
    }

    if max_cols == 0 {
        return Ok(None);
    }

    let max_cols_u32 = u32::try_from(max_cols).unwrap_or(u32::MAX);
    budget.check_table_cells(rows_u32, max_cols_u32)?;
    let mut grid = vec![vec![InteropTableCell::default(); max_cols]; rows_len];
    let mut vmerge_origin: Vec<Option<usize>> = vec![None; max_cols];

    for (r, rvec) in raw_rows.into_iter().enumerate() {
        let mut c_cursor = 0usize;
        for (cell, is_vcont, ce_opt) in rvec {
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
                if let Some(ce) = ce_opt {
                    cell_exts.insert((r as u32, c_cursor as u32), ce);
                }
            }
            for dc in 1..cs {
                vmerge_origin[c_cursor + dc] = None;
            }
            c_cursor += cs;
        }
    }

    Ok(Some((
        InteropTable {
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
        },
        cell_exts,
    )))
}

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

fn build_content_types_xml(
    has_footnotes: bool,
    has_comments: bool,
    has_settings: bool,
    header_names: &[&str],
    footer_names: &[&str],
) -> Vec<u8> {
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
    if has_comments {
        w.empty_tag(
            "Override",
            &[
                ("PartName", "/word/comments.xml"),
                (
                    "ContentType",
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml",
                ),
            ],
        );
    }
    if has_settings {
        w.empty_tag(
            "Override",
            &[
                ("PartName", "/word/settings.xml"),
                (
                    "ContentType",
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
                ),
            ],
        );
    }
    for fname in header_names {
        let part = format!("/word/{}", fname);
        w.empty_tag(
            "Override",
            &[
                ("PartName", part.as_str()),
                (
                    "ContentType",
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
                ),
            ],
        );
    }
    for fname in footer_names {
        let part = format!("/word/{}", fname);
        w.empty_tag(
            "Override",
            &[
                ("PartName", part.as_str()),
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

fn build_comments_xml(comments: &[InteropComment]) -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("w:comments", &[("xmlns:w", NS_W)]);
    for cm in comments {
        let id_str = cm.id.to_string();
        let date_str = cm.date_iso.as_deref().unwrap_or("2026-12-27T00:00:00Z");
        w.open_tag(
            "w:comment",
            &[
                ("w:id", &id_str),
                ("w:author", &cm.author),
                ("w:date", date_str),
            ],
        );
        w.open_tag("w:p", &[]);
        w.open_tag("w:r", &[]);
        w.text_elem("w:t", &[("xml:space", "preserve")], &cm.text);
        w.close_tag("w:r");
        w.close_tag("w:p");
        w.close_tag("w:comment");
    }
    w.close_tag("w:comments");
    w.into_bytes()
}

fn build_settings_xml(even_and_odd_headers: bool) -> Vec<u8> {
    let mut w = XmlWriter::with_xml_declaration();
    w.open_tag("w:settings", &[("xmlns:w", NS_W)]);
    if even_and_odd_headers {
        w.empty_tag("w:evenAndOddHeaders", &[]);
    }
    w.close_tag("w:settings");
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
