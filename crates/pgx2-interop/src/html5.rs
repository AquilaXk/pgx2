#![forbid(unsafe_code)]

use crate::extensions::{
    extract_ir_with_extensions, materialize_ir_with_extensions, InteropBlockExt,
    InteropIrExtensions, InteropSpanExt,
};
use crate::ir::{
    InteropBlock, InteropDocumentIr, InteropEquation, InteropFootnote, InteropImage, InteropSpan,
    InteropTable, InteropTableCell,
};
use crate::xml_pull::{
    escape_xml_attr, escape_xml_text, InteropError, XmlArena, XmlNodeId, XmlNodeKind,
};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_image::{decode_base64, format_data_uri};
use pgx2_model::{CellAlign, PagesDocument, TextAlignment};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Html5ExportStats {
    pub html_bytes: usize,
    pub heading_count: usize,
    pub paragraph_count: usize,
    pub table_count: usize,
    pub svg_chart_count: usize,
    pub mathml_equation_count: usize,
    pub data_uri_images: usize,
    pub footnote_count: usize,
}

pub fn export_pages_to_html5(
    doc: &mut PagesDocument,
    title_override: Option<&str>,
    budget: &SecurityBudget,
) -> Result<(String, Html5ExportStats), InteropError> {
    budget.validate()?;
    let (ir, ext) = extract_ir_with_extensions(doc, title_override, budget)?;
    Ok(export_ir_with_ext_to_html5(&ir, &ext))
}

pub fn export_ir_to_html5(ir: &InteropDocumentIr) -> (String, Html5ExportStats) {
    export_ir_with_ext_to_html5(ir, &InteropIrExtensions::default())
}

pub(crate) fn export_ir_with_ext_to_html5(
    ir: &InteropDocumentIr,
    ext: &InteropIrExtensions,
) -> (String, Html5ExportStats) {
    let mut stats = Html5ExportStats {
        footnote_count: ir.footnotes.len(),
        ..Html5ExportStats::default()
    };

    let mut toc_entries: Vec<(u8, String, String)> = Vec::new();
    let mut sec_idx = 0usize;
    for block in &ir.blocks {
        if let InteropBlock::Heading { level, spans } = block {
            sec_idx += 1;
            let text: String = spans.iter().map(|s| s.text.as_str()).collect();
            toc_entries.push((
                (*level).clamp(1, 6),
                format!("sec-{}", sec_idx),
                text.trim().to_string(),
            ));
        }
    }

    let mut html = String::with_capacity(16_384);
    html.push_str("<!DOCTYPE html>\n<html lang=\"");
    html.push_str(&escape_xml_attr(&ir.language));
    html.push_str("\">\n<head>\n<meta charset=\"UTF-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n<meta name=\"generator\" content=\"pgx2 Pure-Rust Engine v1.0.0\">\n<title>");
    html.push_str(&escape_xml_text(&ir.title));
    html.push_str("</title>\n<style>\n");
    html.push_str(&build_html5_stylesheet(ir));
    html.push_str("\n</style>\n</head>\n<body>\n");

    if !ir.header_text.trim().is_empty() {
        html.push_str("<header class=\"pgx2-running-header\">");
        html.push_str(&escape_xml_text(&ir.header_text));
        html.push_str("</header>\n");
    }

    html.push_str("<main class=\"pgx2-container\">\n");
    if toc_entries.len() >= 2 {
        html.push_str("<nav role=\"doc-toc\" aria-label=\"Table of Contents\" class=\"pgx2-toc\">\n<h2>목차</h2>\n<ol>\n");
        for (lv, id, title) in &toc_entries {
            html.push_str(&format!(
                "<li class=\"toc-lv-{}\"><a href=\"#{}\">{}</a></li>\n",
                lv,
                escape_xml_attr(id),
                escape_xml_text(title)
            ));
        }
        html.push_str("</ol>\n</nav>\n");
    }

    html.push_str("<article class=\"pgx2-article\">\n");
    render_ir_blocks_xhtml_with_ext(
        &ir.blocks,
        0,
        ext,
        false,
        &mut |_im| None,
        &mut html,
        &mut stats,
    );
    html.push_str("</article>\n");

    if !ir.footnotes.is_empty() {
        html.push_str("<aside role=\"doc-endnotes\" class=\"pgx2-footnotes\">\n<ol>\n");
        for f in &ir.footnotes {
            html.push_str(&format!(
                "<li id=\"fn-{}\"><span class=\"fn-body\">{}</span> <a href=\"#fnref-{}\" role=\"doc-backlink\" class=\"fn-back\">\u{21A9}</a></li>\n",
                f.number,
                escape_xml_text(&f.text),
                f.number
            ));
        }
        html.push_str("</ol>\n</aside>\n");
    }

    html.push_str("</main>\n");
    if !ir.footer_text.trim().is_empty() {
        html.push_str("<footer class=\"pgx2-running-footer\">");
        html.push_str(&escape_xml_text(&ir.footer_text));
        html.push_str("</footer>\n");
    }
    html.push_str("</body>\n</html>\n");

    stats.html_bytes = html.len();
    (html, stats)
}

pub fn render_ir_blocks_xhtml(
    blocks: &[InteropBlock],
    strict_xhtml: bool,
    out: &mut String,
    stats: &mut Html5ExportStats,
) {
    let empty_ext = InteropIrExtensions::default();
    render_ir_blocks_xhtml_with_ext(
        blocks,
        0,
        &empty_ext,
        strict_xhtml,
        &mut |_im| None,
        out,
        stats,
    );
}

pub(crate) fn render_ir_blocks_xhtml_with_ext<F>(
    blocks: &[InteropBlock],
    block_offset: usize,
    ext: &InteropIrExtensions,
    strict_xhtml: bool,
    externalize_image: &mut F,
    out: &mut String,
    stats: &mut Html5ExportStats,
) where
    F: FnMut(&InteropImage) -> Option<String>,
{
    let mut active_list: Option<bool> = None;
    let mut heading_seq = 0usize;

    let close_list_if_open = |active: &mut Option<bool>, buf: &mut String| {
        if let Some(ordered) = active.take() {
            if ordered {
                buf.push_str("</ol>\n");
            } else {
                buf.push_str("</ul>\n");
            }
        }
    };

    for (rel_idx, block) in blocks.iter().enumerate() {
        let block_idx = block_offset + rel_idx;
        let be = ext.block_ext.get(&block_idx);
        match block {
            InteropBlock::ListItem {
                ordered,
                level,
                spans,
            } => {
                if active_list != Some(*ordered) {
                    close_list_if_open(&mut active_list, out);
                    if *ordered {
                        out.push_str("<ol class=\"pgx2-list\">\n");
                    } else {
                        out.push_str("<ul class=\"pgx2-list\">\n");
                    }
                    active_list = Some(*ordered);
                }
                let pad_rem = (*level as f32) * 1.25;
                if *level > 0 {
                    out.push_str(&format!("<li style=\"margin-left:{:.2}rem\">", pad_rem));
                } else {
                    out.push_str("<li>");
                }
                render_spans_html_ext(block_idx, spans, ext, out);
                out.push_str("</li>\n");
            }
            other => {
                close_list_if_open(&mut active_list, out);
                match other {
                    InteropBlock::Heading { level, spans } => {
                        stats.heading_count += 1;
                        heading_seq += 1;
                        let lv = (*level).clamp(1, 6);
                        out.push_str(&format!("<h{} id=\"sec-{}\">", lv, heading_seq));
                        render_spans_html_ext(block_idx, spans, ext, out);
                        out.push_str(&format!("</h{}>\n", lv));
                    }
                    InteropBlock::Paragraph { alignment, spans } => {
                        if be.is_some_and(|b| b.is_horizontal_rule) {
                            if strict_xhtml {
                                out.push_str("<hr/>\n");
                            } else {
                                out.push_str("<hr>\n");
                            }
                            continue;
                        }
                        stats.paragraph_count += 1;
                        let is_quote = be.is_some_and(|b| b.is_blockquote || b.is_callout);
                        let cls = match alignment {
                            TextAlignment::Center => " class=\"align-center\"",
                            TextAlignment::Right => " class=\"align-right\"",
                            TextAlignment::Justified => " class=\"align-justify\"",
                            TextAlignment::Natural | TextAlignment::Left => "",
                        };
                        if is_quote {
                            out.push_str("<blockquote>");
                        }
                        out.push_str(&format!("<p{}>", cls));
                        render_spans_html_ext(block_idx, spans, ext, out);
                        out.push_str("</p>");
                        if is_quote {
                            out.push_str("</blockquote>\n");
                        } else {
                            out.push('\n');
                        }
                    }
                    InteropBlock::Table(tbl) => {
                        stats.table_count += 1;
                        render_table_html(tbl, out);
                    }
                    InteropBlock::Chart(cht) => {
                        stats.svg_chart_count += 1;
                        out.push_str("<figure class=\"pgx2-chart-figure\" data-chart-kind=\"");
                        out.push_str(&escape_xml_attr(&cht.kind_name));
                        out.push_str("\">\n");
                        let svg_body = strip_xml_declaration(&cht.svg_markup);
                        if !svg_body.is_empty() {
                            out.push_str(svg_body);
                            out.push('\n');
                        }
                        if !cht.title.is_empty() {
                            out.push_str("<figcaption>");
                            out.push_str(&escape_xml_text(&cht.title));
                            out.push_str("</figcaption>\n");
                        }
                        out.push_str("</figure>\n");
                    }
                    InteropBlock::Equation(eq) => {
                        stats.mathml_equation_count += 1;
                        let wrap_tag = if eq.display_mode { "div" } else { "span" };
                        let cls = if eq.display_mode {
                            "pgx2-math-display"
                        } else {
                            "pgx2-math-inline"
                        };
                        out.push_str(&format!(
                            "<{} class=\"{}\" data-latex=\"{}\">",
                            wrap_tag,
                            cls,
                            escape_xml_attr(&eq.latex_source)
                        ));
                        let mml = strip_xml_declaration(&eq.mathml);
                        if !mml.is_empty() {
                            out.push_str(mml);
                        } else {
                            out.push_str(
                                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mtext>",
                            );
                            out.push_str(&escape_xml_text(&eq.latex_source));
                            out.push_str("</mtext></math>");
                        }
                        out.push_str(&format!("</{}>\n", wrap_tag));
                    }
                    InteropBlock::Image(im) => {
                        let src_url = match externalize_image(im) {
                            Some(rel_href) => rel_href,
                            None => {
                                stats.data_uri_images += 1;
                                format_data_uri(&im.mime_type, &im.bytes)
                            }
                        };
                        out.push_str("<figure class=\"pgx2-image-figure\"><img src=\"");
                        out.push_str(&escape_xml_attr(&src_url));
                        out.push_str("\" alt=\"");
                        out.push_str(&escape_xml_attr(&im.file_name));
                        out.push_str(&format!(
                            "\" width=\"{}\" height=\"{}\"",
                            im.width_pt.round() as u32,
                            im.height_pt.round() as u32
                        ));
                        if strict_xhtml {
                            out.push_str("/></figure>\n");
                        } else {
                            out.push_str("></figure>\n");
                        }
                    }
                    InteropBlock::ListItem { .. } => {}
                }
            }
        }
    }
    close_list_if_open(&mut active_list, out);
}

fn strip_xml_declaration(s: &str) -> &str {
    let t = s.trim();
    if t.starts_with("<?xml") {
        if let Some(end) = t.find("?>") {
            return t[end + 2..].trim();
        }
    }
    t
}

fn is_safe_html_href(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return false;
    }
    if trimmed.starts_with('#') {
        return true;
    }
    if trimmed.starts_with("//") {
        return false;
    }
    if let Some(sep_idx) = trimmed.find([':', '/', '?', '#']) {
        if trimmed.as_bytes()[sep_idx] == b':' {
            let scheme = &trimmed[..sep_idx];
            return scheme.eq_ignore_ascii_case("http")
                || scheme.eq_ignore_ascii_case("https")
                || scheme.eq_ignore_ascii_case("mailto");
        }
    }
    true
}

fn render_spans_html_ext(
    block_idx: usize,
    spans: &[InteropSpan],
    ext: &InteropIrExtensions,
    out: &mut String,
) {
    for (span_idx, sp) in spans.iter().enumerate() {
        if let Some(fn_num) = sp.footnote_id {
            out.push_str(&format!(
                "<sup id=\"fnref-{}\" class=\"pgx2-fnref\"><a href=\"#fn-{}\" role=\"doc-noteref\">[{}]</a></sup>",
                fn_num, fn_num, fn_num
            ));
            continue;
        }
        if sp.text.is_empty() {
            continue;
        }
        let se = ext.span_ext.get(&(block_idx, span_idx));
        let safe_href = sp
            .link_url
            .as_deref()
            .map(str::trim)
            .filter(|url| is_safe_html_href(url));
        if let Some(url) = safe_href {
            out.push_str("<a href=\"");
            out.push_str(&escape_xml_attr(url));
            out.push_str("\">");
        }
        let mut inline_css = Vec::new();
        if let Some(ref hex) = sp.color_hex {
            inline_css.push(format!("color:{}", hex));
        }
        if let Some(sz) = sp.font_size_pt {
            inline_css.push(format!("font-size:{:.1}pt", sz));
        }
        if let Some(bg) = se.and_then(|e| e.background_color_hex.as_deref()) {
            inline_css.push(format!("background-color:{}", bg));
        }
        if let Some(fam) = se.and_then(|e| e.font_family.as_deref()) {
            inline_css.push(format!("font-family:{}", fam));
        }
        if !inline_css.is_empty() {
            out.push_str("<span style=\"");
            out.push_str(&escape_xml_attr(&inline_css.join(";")));
            out.push_str("\">");
        }
        if sp.bold {
            out.push_str("<strong>");
        }
        if sp.italic {
            out.push_str("<em>");
        }
        if sp.underline {
            out.push_str("<u>");
        }
        if sp.strikethru {
            out.push_str("<s>");
        }
        if sp.superscript {
            out.push_str("<sup>");
        } else if sp.subscript {
            out.push_str("<sub>");
        }
        if sp.monospace {
            out.push_str("<code>");
        }

        out.push_str(&escape_xml_text(&sp.text));

        if sp.monospace {
            out.push_str("</code>");
        }
        if sp.superscript {
            out.push_str("</sup>");
        } else if sp.subscript {
            out.push_str("</sub>");
        }
        if sp.strikethru {
            out.push_str("</s>");
        }
        if sp.underline {
            out.push_str("</u>");
        }
        if sp.italic {
            out.push_str("</em>");
        }
        if sp.bold {
            out.push_str("</strong>");
        }
        if !inline_css.is_empty() {
            out.push_str("</span>");
        }
        if safe_href.is_some() {
            out.push_str("</a>");
        }
    }
}

fn render_table_html(tbl: &InteropTable, out: &mut String) {
    let rows = tbl.rows as usize;
    let cols = tbl.cols as usize;
    if rows == 0 || cols == 0 {
        return;
    }

    let mut covered = vec![vec![false; cols]; rows];
    for r in 0..rows {
        for c in 0..cols {
            if covered[r][c] {
                continue;
            }
            if let Some(cell) = tbl.cells.get(r).and_then(|rv| rv.get(c)) {
                let rs = (cell.row_span.max(1) as usize).min(rows - r);
                let cs = (cell.col_span.max(1) as usize).min(cols - c);
                for dr in 0..rs {
                    for dc in 0..cs {
                        if dr != 0 || dc != 0 {
                            covered[r + dr][c + dc] = true;
                        }
                    }
                }
            }
        }
    }

    out.push_str("<table class=\"pgx2-table\" data-table-name=\"");
    out.push_str(&escape_xml_attr(&tbl.name));
    out.push_str("\">\n");
    if !tbl.name.is_empty() {
        out.push_str("<caption>");
        out.push_str(&escape_xml_text(&tbl.name));
        out.push_str("</caption>\n");
    }

    let hdr_cnt = (tbl.header_rows as usize).min(rows);
    if hdr_cnt > 0 {
        out.push_str("<thead>\n");
        for r in 0..hdr_cnt {
            render_table_row_html(tbl, r, cols, true, &covered, out);
        }
        out.push_str("</thead>\n");
    }
    if hdr_cnt < rows {
        out.push_str("<tbody>\n");
        for r in hdr_cnt..rows {
            render_table_row_html(tbl, r, cols, false, &covered, out);
        }
        out.push_str("</tbody>\n");
    }
    out.push_str("</table>\n");
}

fn render_table_row_html(
    tbl: &InteropTable,
    r: usize,
    cols: usize,
    is_hdr: bool,
    covered: &[Vec<bool>],
    out: &mut String,
) {
    out.push_str("<tr>");
    let tag = if is_hdr { "th" } else { "td" };
    for (c, &is_cov) in covered[r].iter().enumerate().take(cols) {
        if is_cov {
            continue;
        }
        let cell = tbl
            .cells
            .get(r)
            .and_then(|rv| rv.get(c))
            .cloned()
            .unwrap_or_default();
        out.push('<');
        out.push_str(tag);
        if cell.row_span > 1 {
            out.push_str(&format!(" rowspan=\"{}\"", cell.row_span));
        }
        if cell.col_span > 1 {
            out.push_str(&format!(" colspan=\"{}\"", cell.col_span));
        }
        if let Some(ref f_str) = cell.formula {
            out.push_str(" data-formula=\"");
            out.push_str(&escape_xml_attr(f_str));
            out.push('"');
        }
        let mut classes = Vec::new();
        match cell.align {
            CellAlign::Center => classes.push("cell-center"),
            CellAlign::Right => classes.push("cell-right"),
            CellAlign::Auto => {}
        }
        if cell.shaded && !is_hdr {
            classes.push("cell-shaded");
        }
        if cell.bold && !is_hdr {
            classes.push("cell-bold");
        }
        if !classes.is_empty() {
            out.push_str(" class=\"");
            out.push_str(&classes.join(" "));
            out.push('"');
        }
        out.push('>');
        out.push_str(&escape_xml_text(&cell.text));
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
    out.push_str("</tr>\n");
}

pub fn build_html5_stylesheet(ir: &InteropDocumentIr) -> String {
    format!(
        "@page {{ size: {:.2}pt {:.2}pt; margin: {:.2}pt {:.2}pt {:.2}pt {:.2}pt; }}\n\
         body {{ font-family: 'Apple SD Gothic Neo', 'Noto Sans KR', -apple-system, BlinkMacSystemFont, sans-serif; color: #0f172a; background: #f8fafc; margin: 0; padding: 2rem 1rem; line-height: 1.65; }}\n\
         .pgx2-container {{ max-width: 794px; margin: 0 auto; background: #ffffff; padding: 3rem 3.5rem; border: 1px solid #e2e8f0; border-radius: 8px; box-shadow: 0 2px 10px rgba(15,23,42,0.04); }}\n\
         .pgx2-running-header, .pgx2-running-footer {{ max-width: 794px; margin: 0.5rem auto; font-size: 0.85rem; color: #64748b; text-align: center; }}\n\
         h1, h2, h3, h4, h5, h6 {{ color: #0f172a; line-height: 1.3; margin-top: 1.6em; margin-bottom: 0.55em; }}\n\
         p {{ margin: 0.65em 0; }}\n\
         .align-center {{ text-align: center; }}\n\
         .align-right {{ text-align: right; }}\n\
         .align-justify {{ text-align: justify; }}\n\
         a {{ color: #2563eb; text-decoration: underline; }}\n\
         code {{ font-family: 'Menlo', 'SFMono-Regular', monospace; background: #f1f5f9; padding: 0.12em 0.35em; border-radius: 4px; font-size: 0.92em; }}\n\
         .pgx2-toc {{ background: #f8fafc; border: 1px solid #e2e8f0; border-radius: 6px; padding: 1rem 1.4rem; margin-bottom: 2rem; }}\n\
         .pgx2-toc h2 {{ margin-top: 0; font-size: 1.05rem; }}\n\
         .pgx2-toc ol {{ margin: 0; padding-left: 1.25rem; }}\n\
         .pgx2-table {{ width: 100%; border-collapse: collapse; margin: 1.25rem 0; font-size: 0.94rem; }}\n\
         .pgx2-table caption {{ text-align: left; font-weight: 600; margin-bottom: 0.4rem; color: #334155; }}\n\
         .pgx2-table th, .pgx2-table td {{ border: 1px solid #cbd5e1; padding: 0.5rem 0.7rem; vertical-align: middle; }}\n\
         .pgx2-table th, .cell-shaded {{ background: #f1f5f9; font-weight: 600; }}\n\
         .cell-center {{ text-align: center; }}\n\
         .cell-right {{ text-align: right; font-variant-numeric: tabular-nums; }}\n\
         .cell-bold {{ font-weight: 600; }}\n\
         .pgx2-chart-figure, .pgx2-image-figure {{ margin: 1.5rem 0; text-align: center; }}\n\
         .pgx2-chart-figure svg, .pgx2-image-figure img {{ max-width: 100%; height: auto; }}\n\
         .pgx2-chart-figure figcaption {{ font-size: 0.88rem; color: #475569; margin-top: 0.4rem; }}\n\
         .pgx2-math-display {{ margin: 1.2rem 0; text-align: center; overflow-x: auto; font-size: 1.1rem; }}\n\
         .pgx2-footnotes {{ margin-top: 2.5rem; padding-top: 1rem; border-top: 1px solid #e2e8f0; font-size: 0.88rem; color: #475569; }}\n\
         @media print {{ body {{ background: #ffffff; padding: 0; }} .pgx2-container {{ border: none; box-shadow: none; padding: 0; max-width: none; }} }}",
        ir.page_setup.page_width_pt,
        ir.page_setup.page_height_pt,
        ir.page_setup.top_margin_pt,
        ir.page_setup.right_margin_pt,
        ir.page_setup.bottom_margin_pt,
        ir.page_setup.left_margin_pt
    )
}

pub fn import_html5_to_pages(
    html_str: &str,
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    budget.validate()?;
    let (ir, ext) = parse_html_or_xhtml_with_ext_and_assets(html_str, true, &|_| None, budget)?;
    materialize_ir_with_extensions(&ir, &ext, budget)
}

pub fn parse_html_or_xhtml_into_ir(
    markup: &str,
    html_mode: bool,
    budget: &SecurityBudget,
) -> Result<InteropDocumentIr, InteropError> {
    let (ir, _) = parse_html_or_xhtml_with_ext_and_assets(markup, html_mode, &|_| None, budget)?;
    Ok(ir)
}

pub(crate) fn parse_html_or_xhtml_with_ext_and_assets<F>(
    markup: &str,
    html_mode: bool,
    resolve_relative_img: &F,
    budget: &SecurityBudget,
) -> Result<(InteropDocumentIr, InteropIrExtensions), InteropError>
where
    F: Fn(&str) -> Option<(String, Vec<u8>)>,
{
    budget.validate()?;
    let arena = XmlArena::parse_xml(markup, html_mode, budget)?;
    let mut ir = InteropDocumentIr::default();
    let mut ext = InteropIrExtensions::default();

    if let Some(title_id) = arena.find_first_local(arena.root, "title") {
        let t = arena.collect_text(title_id).trim().to_string();
        if !t.is_empty() {
            ir.title = t;
        }
    }
    if let Some(hdr_id) = arena.find_first_local(arena.root, "header") {
        if arena
            .node(hdr_id)
            .attr("class")
            .unwrap_or("")
            .contains("pgx2-running-header")
        {
            ir.header_text = arena.collect_text(hdr_id).trim().to_string();
        }
    }
    if let Some(ftr_id) = arena.find_first_local(arena.root, "footer") {
        if arena
            .node(ftr_id)
            .attr("class")
            .unwrap_or("")
            .contains("pgx2-running-footer")
        {
            ir.footer_text = arena.collect_text(ftr_id).trim().to_string();
        }
    }

    let mut aside_nodes = Vec::new();
    arena.find_all_local(arena.root, "aside", &mut aside_nodes);
    for aid in aside_nodes {
        let role = arena.node(aid).attr("role").unwrap_or("");
        let cls = arena.node(aid).attr("class").unwrap_or("");
        if role == "doc-endnotes" || cls.contains("pgx2-footnotes") {
            let mut li_nodes = Vec::new();
            arena.find_all_local(aid, "li", &mut li_nodes);
            for (idx, lid) in li_nodes.into_iter().enumerate() {
                let num = arena
                    .node(lid)
                    .attr("id")
                    .and_then(|s| s.strip_prefix("fn-"))
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or((idx + 1) as u32);
                let body = if let Some(sp_id) = arena.find_first_local(lid, "span") {
                    arena.collect_text(sp_id).trim().to_string()
                } else {
                    arena
                        .collect_text(lid)
                        .trim_end_matches('\u{21A9}')
                        .trim()
                        .to_string()
                };
                ir.footnotes.push(InteropFootnote {
                    number: num,
                    text: body,
                });
            }
        }
    }

    let start_container = arena
        .find_first_local(arena.root, "article")
        .or_else(|| arena.find_first_local(arena.root, "body"))
        .unwrap_or(arena.root);

    walk_html_blocks(
        &arena,
        start_container,
        0,
        false,
        resolve_relative_img,
        budget,
        &mut ir,
        &mut ext,
    )?;
    Ok((ir, ext))
}

#[allow(clippy::too_many_arguments)]
fn walk_html_blocks<F>(
    arena: &XmlArena,
    parent_id: XmlNodeId,
    list_depth: u8,
    in_blockquote: bool,
    resolve_relative_img: &F,
    budget: &SecurityBudget,
    ir: &mut InteropDocumentIr,
    ext: &mut InteropIrExtensions,
) -> Result<(), InteropError>
where
    F: Fn(&str) -> Option<(String, Vec<u8>)>,
{
    for &cid in arena.children_of(parent_id) {
        let node = arena.node(cid);
        let local = node.local_name().to_ascii_lowercase();
        if local.is_empty() {
            continue;
        }
        let role = node.attr("role").unwrap_or("");
        let cls = node.attr("class").unwrap_or("");
        if local == "nav"
            || role == "doc-toc"
            || role == "doc-endnotes"
            || cls.contains("pgx2-footnotes")
            || cls.contains("pgx2-running-header")
            || cls.contains("pgx2-running-footer")
            || local == "head"
            || local == "style"
            || local == "script"
        {
            continue;
        }

        match local.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let lv = local[1..].parse::<u8>().unwrap_or(1).clamp(1, 6);
                let mut spans = Vec::new();
                let mut span_exts = Vec::new();
                collect_html_inline_spans_ext(
                    arena,
                    cid,
                    &InteropSpan::default(),
                    &InteropSpanExt::default(),
                    &mut spans,
                    &mut span_exts,
                );
                if spans.iter().any(|s| !s.text.trim().is_empty()) {
                    let bidx = ir.blocks.len();
                    attach_span_exts(bidx, span_exts, ext);
                    ir.blocks.push(InteropBlock::Heading { level: lv, spans });
                }
            }
            "p" => {
                let style_attr = node.attr("style").unwrap_or("");
                let alignment = parse_css_text_align(style_attr).unwrap_or_else(|| {
                    if cls.contains("align-center") {
                        TextAlignment::Center
                    } else if cls.contains("align-right") {
                        TextAlignment::Right
                    } else if cls.contains("align-justify") {
                        TextAlignment::Justified
                    } else {
                        TextAlignment::Natural
                    }
                });
                let mut spans = Vec::new();
                let mut span_exts = Vec::new();
                collect_html_inline_spans_ext(
                    arena,
                    cid,
                    &InteropSpan::default(),
                    &InteropSpanExt::default(),
                    &mut spans,
                    &mut span_exts,
                );
                if spans
                    .iter()
                    .any(|s| s.footnote_id.is_some() || !s.text.trim().is_empty())
                {
                    let bidx = ir.blocks.len();
                    attach_span_exts(bidx, span_exts, ext);
                    if in_blockquote {
                        ext.block_ext.entry(bidx).or_default().is_blockquote = true;
                    }
                    ir.blocks.push(InteropBlock::Paragraph { alignment, spans });
                }
            }
            "blockquote" => {
                let before_len = ir.blocks.len();
                walk_html_blocks(
                    arena,
                    cid,
                    list_depth,
                    true,
                    resolve_relative_img,
                    budget,
                    ir,
                    ext,
                )?;
                if ir.blocks.len() == before_len {
                    let mut spans = Vec::new();
                    let mut span_exts = Vec::new();
                    collect_html_inline_spans_ext(
                        arena,
                        cid,
                        &InteropSpan::default(),
                        &InteropSpanExt::default(),
                        &mut spans,
                        &mut span_exts,
                    );
                    if spans
                        .iter()
                        .any(|s| s.footnote_id.is_some() || !s.text.trim().is_empty())
                    {
                        let bidx = ir.blocks.len();
                        attach_span_exts(bidx, span_exts, ext);
                        ext.block_ext.insert(
                            bidx,
                            InteropBlockExt {
                                is_blockquote: true,
                                ..InteropBlockExt::default()
                            },
                        );
                        ir.blocks.push(InteropBlock::Paragraph {
                            alignment: TextAlignment::Natural,
                            spans,
                        });
                    }
                }
            }
            "hr" => {
                let bidx = ir.blocks.len();
                ext.block_ext.insert(
                    bidx,
                    InteropBlockExt {
                        is_horizontal_rule: true,
                        ..InteropBlockExt::default()
                    },
                );
                ir.blocks.push(InteropBlock::Paragraph {
                    alignment: TextAlignment::Center,
                    spans: vec![InteropSpan::plain("\u{2014}\u{2014}\u{2014}")],
                });
            }
            "ul" | "ol" => {
                let ordered = local == "ol";
                collect_html_list_items(arena, cid, ordered, list_depth, budget, ir, ext)?;
            }
            "table" => {
                if let Some(itbl) = parse_html_table(arena, cid, budget)? {
                    ir.blocks.push(InteropBlock::Table(itbl));
                }
            }
            "div" | "span" if cls.contains("pgx2-math") => {
                let display_mode = cls.contains("display") || local == "div";
                if let Some(eq) = extract_html_equation(arena, cid, display_mode, budget) {
                    ir.blocks.push(InteropBlock::Equation(eq));
                }
            }
            "math" => {
                if let Some(eq) = extract_html_equation(arena, cid, true, budget) {
                    ir.blocks.push(InteropBlock::Equation(eq));
                }
            }
            "figure" | "img" => {
                let img_node_opt = if local == "img" {
                    Some(cid)
                } else {
                    arena.find_first_local(cid, "img")
                };
                if let Some(imid) = img_node_opt {
                    if let Some(iimg) = parse_html_img(arena, imid, resolve_relative_img) {
                        ir.blocks.push(InteropBlock::Image(iimg));
                    }
                }
            }
            _ => {
                walk_html_blocks(
                    arena,
                    cid,
                    list_depth,
                    in_blockquote,
                    resolve_relative_img,
                    budget,
                    ir,
                    ext,
                )?;
            }
        }
    }
    Ok(())
}

fn attach_span_exts(
    block_idx: usize,
    span_exts: Vec<Option<InteropSpanExt>>,
    ext: &mut InteropIrExtensions,
) {
    for (si, se_opt) in span_exts.into_iter().enumerate() {
        if let Some(se) = se_opt {
            ext.span_ext.insert((block_idx, si), se);
        }
    }
}

fn collect_html_list_items(
    arena: &XmlArena,
    list_id: XmlNodeId,
    ordered: bool,
    depth: u8,
    _budget: &SecurityBudget,
    ir: &mut InteropDocumentIr,
    ext: &mut InteropIrExtensions,
) -> Result<(), InteropError> {
    for &ch in arena.children_of(list_id) {
        if !arena.node(ch).is_element_local("li") {
            continue;
        }
        let mut spans = Vec::new();
        let mut span_exts = Vec::new();
        for &li_child in arena.children_of(ch) {
            let n = arena.node(li_child);
            if n.is_element_local("ul") {
                if !spans.is_empty() {
                    let bidx = ir.blocks.len();
                    attach_span_exts(bidx, std::mem::take(&mut span_exts), ext);
                    ir.blocks.push(InteropBlock::ListItem {
                        ordered,
                        level: depth,
                        spans: std::mem::take(&mut spans),
                    });
                }
                collect_html_list_items(
                    arena,
                    li_child,
                    false,
                    depth.saturating_add(1),
                    _budget,
                    ir,
                    ext,
                )?;
            } else if n.is_element_local("ol") {
                if !spans.is_empty() {
                    let bidx = ir.blocks.len();
                    attach_span_exts(bidx, std::mem::take(&mut span_exts), ext);
                    ir.blocks.push(InteropBlock::ListItem {
                        ordered,
                        level: depth,
                        spans: std::mem::take(&mut spans),
                    });
                }
                collect_html_list_items(
                    arena,
                    li_child,
                    true,
                    depth.saturating_add(1),
                    _budget,
                    ir,
                    ext,
                )?;
            } else {
                collect_html_inline_spans_ext(
                    arena,
                    li_child,
                    &InteropSpan::default(),
                    &InteropSpanExt::default(),
                    &mut spans,
                    &mut span_exts,
                );
            }
        }
        if spans
            .iter()
            .any(|s| s.footnote_id.is_some() || !s.text.trim().is_empty())
        {
            let bidx = ir.blocks.len();
            attach_span_exts(bidx, span_exts, ext);
            ir.blocks.push(InteropBlock::ListItem {
                ordered,
                level: depth,
                spans,
            });
        }
    }
    Ok(())
}

fn collect_html_inline_spans_ext(
    arena: &XmlArena,
    id: XmlNodeId,
    inherited: &InteropSpan,
    inherited_ext: &InteropSpanExt,
    out: &mut Vec<InteropSpan>,
    out_ext: &mut Vec<Option<InteropSpanExt>>,
) {
    let n = arena.node(id);
    match &n.kind {
        XmlNodeKind::Text(t) => {
            if !t.is_empty() {
                let mut sp = inherited.clone();
                sp.text = t.replace('\n', " ");
                out.push(sp);
                let has_ext = inherited_ext.font_family.is_some()
                    || inherited_ext.background_color_hex.is_some();
                out_ext.push(if has_ext {
                    Some(inherited_ext.clone())
                } else {
                    None
                });
            }
        }
        XmlNodeKind::DocumentRoot => {}
        XmlNodeKind::Element { local, .. } => {
            let low = local.to_ascii_lowercase();
            if low == "sup" {
                if let Some(id_attr) = n.attr("id") {
                    if let Some(num_str) = id_attr.strip_prefix("fnref-") {
                        if let Ok(fn_num) = num_str.parse::<u32>() {
                            out.push(InteropSpan {
                                footnote_id: Some(fn_num),
                                ..InteropSpan::default()
                            });
                            out_ext.push(None);
                            return;
                        }
                    }
                }
            }
            if low == "br" {
                let mut sp = inherited.clone();
                sp.text = " ".to_string();
                out.push(sp);
                out_ext.push(None);
                return;
            }
            let mut next = inherited.clone();
            let mut next_ext = inherited_ext.clone();
            if let Some(style_str) = n.attr("style") {
                apply_inline_css_to_span(style_str, &mut next, &mut next_ext);
            }
            match low.as_str() {
                "strong" | "b" => next.bold = true,
                "em" | "i" => next.italic = true,
                "u" => next.underline = true,
                "s" | "del" | "strike" => next.strikethru = true,
                "sup" => next.superscript = true,
                "sub" => next.subscript = true,
                "code" | "tt" => next.monospace = true,
                "mark" => {
                    if next_ext.background_color_hex.is_none() {
                        next_ext.background_color_hex = Some("#FEF08A".to_string());
                    }
                }
                "a" => {
                    if let Some(href) = n.attr("href") {
                        if !href.starts_with("#fn-") {
                            next.link_url = Some(href.to_string());
                        }
                    }
                }
                _ => {}
            }
            for &ch in arena.children_of(id) {
                collect_html_inline_spans_ext(arena, ch, &next, &next_ext, out, out_ext);
            }
        }
    }
}

fn apply_inline_css_to_span(style: &str, sp: &mut InteropSpan, se: &mut InteropSpanExt) {
    for decl in style.split(';') {
        let Some((raw_k, raw_v)) = decl.split_once(':') else {
            continue;
        };
        let key = raw_k.trim().to_ascii_lowercase();
        let val = raw_v.trim();
        match key.as_str() {
            "color" => {
                if let Some(hex) = parse_css_color_to_hex(val) {
                    sp.color_hex = Some(hex);
                }
            }
            "background-color" | "background" => {
                if let Some(hex) = parse_css_color_to_hex(val) {
                    se.background_color_hex = Some(hex);
                }
            }
            "font-size" => {
                if let Some(pt) = parse_css_font_size_pt(val) {
                    sp.font_size_pt = Some(pt);
                }
            }
            "font-family" => {
                let first = val
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches('\'')
                    .trim_matches('"');
                if !first.is_empty() {
                    se.font_family = Some(first.to_string());
                    let lc = first.to_ascii_lowercase();
                    if lc.contains("mono") || lc.contains("menlo") || lc.contains("courier") {
                        sp.monospace = true;
                    }
                }
            }
            "font-weight" => {
                let lc = val.to_ascii_lowercase();
                if lc == "bold" || lc == "bolder" || val.parse::<u16>().is_ok_and(|w| w >= 600) {
                    sp.bold = true;
                }
            }
            "font-style" => {
                let lc = val.to_ascii_lowercase();
                if lc == "italic" || lc == "oblique" {
                    sp.italic = true;
                }
            }
            "text-decoration" | "text-decoration-line" => {
                let lc = val.to_ascii_lowercase();
                if lc.contains("underline") {
                    sp.underline = true;
                }
                if lc.contains("line-through") {
                    sp.strikethru = true;
                }
            }
            _ => {}
        }
    }
}

fn parse_css_text_align(style: &str) -> Option<TextAlignment> {
    for decl in style.split(';') {
        let Some((raw_k, raw_v)) = decl.split_once(':') else {
            continue;
        };
        if raw_k.trim().eq_ignore_ascii_case("text-align") {
            return match raw_v.trim().to_ascii_lowercase().as_str() {
                "center" => Some(TextAlignment::Center),
                "right" | "end" => Some(TextAlignment::Right),
                "justify" => Some(TextAlignment::Justified),
                "left" | "start" => Some(TextAlignment::Left),
                _ => None,
            };
        }
    }
    None
}

fn parse_css_color_to_hex(raw: &str) -> Option<String> {
    let v = raw.trim();
    if let Some(h) = v.strip_prefix('#') {
        if h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("#{}", h.to_ascii_uppercase()));
        }
        if h.len() == 3 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
            let b = h.as_bytes();
            return Some(format!(
                "#{}{}{}{}{}{}",
                (b[0] as char).to_ascii_uppercase(),
                (b[0] as char).to_ascii_uppercase(),
                (b[1] as char).to_ascii_uppercase(),
                (b[1] as char).to_ascii_uppercase(),
                (b[2] as char).to_ascii_uppercase(),
                (b[2] as char).to_ascii_uppercase()
            ));
        }
        return None;
    }
    let low = v.to_ascii_lowercase();
    if let Some(inner) = low
        .strip_prefix("rgb(")
        .or_else(|| low.strip_prefix("rgba("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let nums: Vec<u8> = inner
            .split(',')
            .take(3)
            .filter_map(|p| p.trim().parse::<u16>().ok().map(|n| n.min(255) as u8))
            .collect();
        if nums.len() == 3 {
            return Some(format!("#{:02X}{:02X}{:02X}", nums[0], nums[1], nums[2]));
        }
    }
    match low.as_str() {
        "black" => Some("#000000".to_string()),
        "white" => Some("#FFFFFF".to_string()),
        "red" => Some("#FF0000".to_string()),
        "green" => Some("#008000".to_string()),
        "blue" => Some("#0000FF".to_string()),
        "yellow" => Some("#FFFF00".to_string()),
        "gray" | "grey" => Some("#808080".to_string()),
        _ => None,
    }
}

fn parse_css_font_size_pt(raw: &str) -> Option<f32> {
    let low = raw.trim().to_ascii_lowercase();
    if let Some(num) = low.strip_suffix("pt") {
        let v = num.trim().parse::<f32>().ok()?;
        if v.is_finite() && (4.0..=288.0).contains(&v) {
            return Some(v);
        }
    } else if let Some(num) = low.strip_suffix("px") {
        let v = num.trim().parse::<f32>().ok()? * 0.75;
        if v.is_finite() && (4.0..=288.0).contains(&v) {
            return Some(v);
        }
    } else if let Some(num) = low.strip_suffix("rem").or_else(|| low.strip_suffix("em")) {
        let v = num.trim().parse::<f32>().ok()? * 11.0;
        if v.is_finite() && (4.0..=288.0).contains(&v) {
            return Some(v);
        }
    }
    None
}

fn parse_html_table(
    arena: &XmlArena,
    tbl_id: XmlNodeId,
    budget: &SecurityBudget,
) -> Result<Option<InteropTable>, InteropError> {
    let mut name = arena
        .node(tbl_id)
        .attr("data-table-name")
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        if let Some(cap) = arena.find_first_local(tbl_id, "caption") {
            let t = arena.collect_text(cap).trim().to_string();
            if !t.is_empty() {
                name = t;
            }
        }
    }
    if name.is_empty() {
        name = "Table 1".to_string();
    }

    let mut tr_nodes: Vec<(XmlNodeId, bool)> = Vec::new();
    for &ch in arena.children_of(tbl_id) {
        let cn = arena.node(ch);
        if cn.is_element_local("thead") {
            for &tr in arena.children_of(ch) {
                if arena.node(tr).is_element_local("tr") {
                    tr_nodes.push((tr, true));
                }
            }
        } else if cn.is_element_local("tbody") || cn.is_element_local("tfoot") {
            for &tr in arena.children_of(ch) {
                if arena.node(tr).is_element_local("tr") {
                    tr_nodes.push((tr, false));
                }
            }
        } else if cn.is_element_local("tr") {
            tr_nodes.push((ch, false));
        }
    }
    if tr_nodes.is_empty() {
        return Ok(None);
    }

    let rows_len = tr_nodes.len();
    let rows_u32 =
        u32::try_from(rows_len).map_err(|_| BudgetViolation::TableCellBudgetExceeded {
            rows: u32::MAX,
            cols: 1,
            limit: budget.max_table_cells(),
        })?;
    let mut max_cols = 0usize;
    for &(tr, _) in &tr_nodes {
        let mut csum = 0usize;
        for &td in arena.children_of(tr) {
            let tn = arena.node(td);
            if tn.is_element_local("td") || tn.is_element_local("th") {
                let cs = tn
                    .attr("colspan")
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                csum = csum
                    .checked_add(cs)
                    .ok_or(BudgetViolation::TableCellBudgetExceeded {
                        rows: rows_u32,
                        cols: u32::MAX,
                        limit: budget.max_table_cells(),
                    })?;
                let csum_u32 = u32::try_from(csum).unwrap_or(u32::MAX);
                budget.check_table_cells(rows_u32, csum_u32)?;
            }
        }
        max_cols = max_cols.max(csum);
    }
    if max_cols == 0 {
        return Ok(None);
    }

    let max_cols_u32 = u32::try_from(max_cols).unwrap_or(u32::MAX);
    budget.check_table_cells(rows_u32, max_cols_u32)?;
    let mut grid = vec![vec![InteropTableCell::default(); max_cols]; rows_len];
    let mut occupied = vec![vec![false; max_cols]; rows_len];
    let mut header_rows = 0u32;

    for (r, &(tr, in_thead)) in tr_nodes.iter().enumerate() {
        let mut all_th = true;
        let mut seen_cells = 0usize;
        let mut c_cur = 0usize;

        for &td in arena.children_of(tr) {
            let tn = arena.node(td);
            let is_th = tn.is_element_local("th");
            let is_td = tn.is_element_local("td");
            if !is_th && !is_td {
                continue;
            }
            seen_cells += 1;
            if !is_th {
                all_th = false;
            }

            while c_cur < max_cols && occupied[r][c_cur] {
                c_cur += 1;
            }
            if c_cur >= max_cols {
                break;
            }

            let rs = tn
                .attr("rowspan")
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(1)
                .max(1);
            let cs = tn
                .attr("colspan")
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(1)
                .max(1);
            let cls = tn.attr("class").unwrap_or("");
            let align = if cls.contains("cell-center") {
                CellAlign::Center
            } else if cls.contains("cell-right") {
                CellAlign::Right
            } else {
                CellAlign::Auto
            };
            let txt = arena.collect_text(td).trim().to_string();
            let num = txt.parse::<f64>().ok();
            let formula = tn.attr("data-formula").map(|s| s.to_string());

            grid[r][c_cur] = InteropTableCell {
                text: txt,
                number: num,
                formula,
                align,
                row_span: rs,
                col_span: cs,
                bold: is_th || cls.contains("cell-bold"),
                shaded: is_th || cls.contains("cell-shaded"),
            };

            for dr in 0..(rs as usize).min(rows_len - r) {
                for dc in 0..(cs as usize).min(max_cols - c_cur) {
                    occupied[r + dr][c_cur + dc] = true;
                }
            }
            c_cur += cs as usize;
        }
        if (in_thead || (seen_cells > 0 && all_th)) && header_rows == (r as u32) {
            header_rows += 1;
        }
    }

    Ok(Some(InteropTable {
        name,
        rows: rows_len as u32,
        cols: max_cols as u32,
        header_rows,
        col_widths_pt: Vec::new(),
        cells: grid,
    }))
}

fn extract_html_equation(
    arena: &XmlArena,
    id: XmlNodeId,
    display_mode: bool,
    budget: &SecurityBudget,
) -> Option<InteropEquation> {
    if let Some(ltx) = arena.node(id).attr("data-latex") {
        if !ltx.trim().is_empty() {
            let mml =
                pgx2_equation::compile_latex_equation(ltx, 14.0, display_mode, 0x0F17_2AFF, budget)
                    .map(|b| b.mathml)
                    .unwrap_or_default();
            return Some(InteropEquation {
                latex_source: ltx.to_string(),
                mathml: mml,
                display_mode,
                font_size_pt: 14.0,
            });
        }
    }
    let math_id = arena.find_first_local(id, "math").unwrap_or(id);
    let serialized = serialize_xml_subtree(arena, math_id);
    if let Ok(bundle) =
        pgx2_equation::compile_mathml_equation(&serialized, 14.0, 0x0F17_2AFF, budget)
    {
        return Some(InteropEquation {
            latex_source: bundle.latex_source,
            mathml: bundle.mathml,
            display_mode,
            font_size_pt: 14.0,
        });
    }
    None
}

fn serialize_xml_subtree(arena: &XmlArena, id: XmlNodeId) -> String {
    let mut out = String::new();
    serialize_xml_node_into(arena, id, &mut out);
    out
}

fn serialize_xml_node_into(arena: &XmlArena, id: XmlNodeId, out: &mut String) {
    match &arena.node(id).kind {
        XmlNodeKind::Text(t) => out.push_str(&escape_xml_text(t)),
        XmlNodeKind::DocumentRoot => {
            for &ch in arena.children_of(id) {
                serialize_xml_node_into(arena, ch, out);
            }
        }
        XmlNodeKind::Element { qname, attrs, .. } => {
            out.push('<');
            out.push_str(qname);
            for (k, v) in attrs {
                out.push(' ');
                out.push_str(k);
                out.push_str("=\"");
                out.push_str(&escape_xml_attr(v));
                out.push('"');
            }
            let children = arena.children_of(id);
            if children.is_empty() {
                out.push_str("/>");
            } else {
                out.push('>');
                for &ch in children {
                    serialize_xml_node_into(arena, ch, out);
                }
                out.push_str("</");
                out.push_str(qname);
                out.push('>');
            }
        }
    }
}

fn parse_html_img<F>(
    arena: &XmlArena,
    img_id: XmlNodeId,
    resolve_relative_img: &F,
) -> Option<InteropImage>
where
    F: Fn(&str) -> Option<(String, Vec<u8>)>,
{
    let n = arena.node(img_id);
    let src = n.attr("src")?;
    let w_pt = n
        .attr("width")
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(160.0);
    let h_pt = n
        .attr("height")
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(120.0);

    if let Some(rest) = src.strip_prefix("data:") {
        let (meta, b64) = rest.split_once(";base64,")?;
        let bytes = decode_base64(b64).ok()?;
        let alt = n.attr("alt").unwrap_or("image.png").to_string();
        return Some(InteropImage {
            file_name: alt,
            mime_type: meta.to_string(),
            bytes,
            width_pt: w_pt,
            height_pt: h_pt,
        });
    }

    let (mime, bytes) = resolve_relative_img(src)?;
    let alt = n
        .attr("alt")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| src.rsplit('/').next().unwrap_or("image.png").to_string());
    Some(InteropImage {
        file_name: alt,
        mime_type: mime,
        bytes,
        width_pt: w_pt,
        height_pt: h_pt,
    })
}
