#![forbid(unsafe_code)]

use crate::xml_pull::InteropError;
use pgx2_calc::CalcValue;
use pgx2_chart::{render_chart_standalone_svg, solve_chart_layout};
use pgx2_contracts::SecurityBudget;
use pgx2_equation::{compile_latex_equation, parse_latex_equation, MathNode};
use pgx2_model::{
    build_character_style_object, build_footnote_objects, build_hyperlink_object,
    build_inline_image_objects, build_paragraph_style_full, encode_equation_archive_objects,
    encode_table_archive_objects, paired_object_spans, CellAlign, CharacterStyleSummary,
    FootnoteEntry, InlineImage, ListKind, PageSetup, PagesChart, PagesDocument, PagesEquation,
    PagesTable, ParaDataEntry, ParagraphStyleSummary, RgbaColor, ShapeAnchor, StyleRun, TableCell,
    TableRichMetadata, TextAlignment, OBJECT_REPLACEMENT_CHAR,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InteropSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethru: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub monospace: bool,
    pub font_size_pt: Option<f32>,
    pub color_hex: Option<String>,
    pub link_url: Option<String>,
    pub footnote_id: Option<u32>,
}

impl InteropSpan {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteropTableCell {
    pub text: String,
    pub number: Option<f64>,
    pub formula: Option<String>,
    pub align: CellAlign,
    pub row_span: u16,
    pub col_span: u16,
    pub bold: bool,
    pub shaded: bool,
}

impl Default for InteropTableCell {
    fn default() -> Self {
        Self {
            text: String::new(),
            number: None,
            formula: None,
            align: CellAlign::Auto,
            row_span: 1,
            col_span: 1,
            bold: false,
            shaded: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteropTable {
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub header_rows: u32,
    pub col_widths_pt: Vec<f32>,
    pub cells: Vec<Vec<InteropTableCell>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteropChart {
    pub title: String,
    pub kind_name: String,
    pub width_pt: f32,
    pub height_pt: f32,
    pub svg_markup: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteropEquation {
    pub latex_source: String,
    pub mathml: String,
    pub display_mode: bool,
    pub font_size_pt: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteropImage {
    pub file_name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub width_pt: f32,
    pub height_pt: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteropFootnote {
    pub number: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InteropBlock {
    Heading {
        level: u8,
        spans: Vec<InteropSpan>,
    },
    Paragraph {
        alignment: TextAlignment,
        spans: Vec<InteropSpan>,
    },
    ListItem {
        ordered: bool,
        level: u8,
        spans: Vec<InteropSpan>,
    },
    Table(InteropTable),
    Chart(InteropChart),
    Equation(InteropEquation),
    Image(InteropImage),
}

#[derive(Debug, Clone)]
pub struct InteropDocumentIr {
    pub title: String,
    pub language: String,
    pub header_text: String,
    pub footer_text: String,
    pub page_setup: PageSetup,
    pub blocks: Vec<InteropBlock>,
    pub footnotes: Vec<InteropFootnote>,
}

impl Default for InteropDocumentIr {
    fn default() -> Self {
        Self {
            title: "Pages Document".to_string(),
            language: "ko".to_string(),
            header_text: String::new(),
            footer_text: String::new(),
            page_setup: PageSetup::default(),
            blocks: Vec::new(),
            footnotes: Vec::new(),
        }
    }
}

pub(crate) fn infer_heading_level_pub(style: &ParagraphStyleSummary) -> Option<u8> {
    infer_heading_level(style)
}

fn infer_heading_level(style: &ParagraphStyleSummary) -> Option<u8> {
    let id_low = style.identifier.to_ascii_lowercase();
    let nm_low = style.name.to_ascii_lowercase();
    if id_low.contains("paragraphstyle-title")
        || nm_low == "title"
        || nm_low == "titel"
        || nm_low == "제목"
    {
        return Some(1);
    }
    for lv in (1..=6u8).rev() {
        let pat_h = format!("heading {}", lv);
        let pat_d = format!("heading-{}", lv);
        let pat_u = format!("überschrift {}", lv);
        let pat_k = format!("제목 {}", lv);
        if id_low.contains(&pat_h)
            || id_low.contains(&pat_d)
            || nm_low == pat_h
            || nm_low == pat_u
            || nm_low == pat_k
        {
            return Some(lv);
        }
    }
    if let Some(lv) = style.heading_level {
        if (1..=6).contains(&lv) {
            return Some(lv);
        }
    }
    if id_low.contains("heading") || nm_low == "heading" || nm_low.starts_with("überschrift") {
        return Some(1);
    }
    None
}

fn infer_mime_from_filename(name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    if low.ends_with(".jpg") || low.ends_with(".jpeg") {
        "image/jpeg"
    } else if low.ends_with(".gif") {
        "image/gif"
    } else if low.ends_with(".tif") || low.ends_with(".tiff") {
        "image/tiff"
    } else if low.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "image/png"
    }
}

impl InteropDocumentIr {
    pub fn extract_from_pages(
        doc: &mut PagesDocument,
        title_override: Option<&str>,
        budget: &SecurityBudget,
    ) -> Result<Self, InteropError> {
        budget.validate()?;
        let page_setup = doc.page_setup().unwrap_or_default();
        let snap = doc.read_body_snapshot()?;
        let para_styles = doc.paragraph_styles()?;
        let char_styles = doc.character_styles()?;
        let list_styles = doc.list_styles()?;
        let hyperlinks = doc.hyperlinks()?;
        let footnotes = doc.footnotes()?;
        let eval_tables = doc
            .tables_with_cached_values(budget)
            .unwrap_or_else(|_| doc.tables().unwrap_or_default());
        let mut charts = doc.charts().unwrap_or_default();
        if charts.iter().any(|ch| ch.spec.has_table_bindings()) {
            let mut sheets = Vec::with_capacity(eval_tables.len());
            for tbl in &eval_tables {
                if let Ok(sh) = tbl.to_sheet_model(budget) {
                    sheets.push(sh);
                }
            }
            for ch in &mut charts {
                if ch.spec.has_table_bindings() {
                    let _ = ch.spec.bind_from_table_sheets(&sheets, budget);
                }
            }
        }
        let equations = doc.equations()?;
        let inline_imgs = doc.inline_images().unwrap_or_default();

        let mut pmap: BTreeMap<ObjectId, ParagraphStyleSummary> = BTreeMap::new();
        for s in para_styles {
            pmap.insert(s.id, s);
        }
        let mut fn_by_u16: BTreeMap<u32, &FootnoteEntry> = BTreeMap::new();
        for f in &footnotes {
            fn_by_u16.insert(f.anchor_utf16, f);
        }
        let mut tbl_by_u16: BTreeMap<u32, &PagesTable> = BTreeMap::new();
        for t in &eval_tables {
            tbl_by_u16.insert(t.anchor_utf16, t);
        }
        let mut chart_by_u16: BTreeMap<u32, &PagesChart> = BTreeMap::new();
        let mut floating_charts: Vec<&PagesChart> = Vec::new();
        for ch in &charts {
            match ch.anchor {
                ShapeAnchor::TextAnchored { anchor_utf16, .. } => {
                    chart_by_u16.insert(anchor_utf16, ch);
                }
                ShapeAnchor::PageFloating { .. } => {
                    floating_charts.push(ch);
                }
            }
        }
        let mut eq_by_u16: BTreeMap<u32, &PagesEquation> = BTreeMap::new();
        let mut floating_eqs: Vec<&PagesEquation> = Vec::new();
        for eq in &equations {
            match eq.anchor {
                ShapeAnchor::TextAnchored { anchor_utf16, .. } => {
                    eq_by_u16.insert(anchor_utf16, eq);
                }
                ShapeAnchor::PageFloating { .. } => {
                    floating_eqs.push(eq);
                }
            }
        }
        let mut img_by_u16: BTreeMap<u32, &InlineImage> = BTreeMap::new();
        for im in &inline_imgs {
            img_by_u16.insert(im.anchor_utf16, im);
        }

        let total_u16 = snap.text.encode_utf16().count() as u32;
        let del_ranges: Vec<(u32, u32)> = paired_object_spans(&snap.deletion_runs, total_u16)
            .into_iter()
            .map(|(s, e, _)| (s, e))
            .collect();

        let mut blocks: Vec<InteropBlock> = Vec::new();
        let mut emitted_tables = Vec::new();
        let mut emitted_charts = Vec::new();
        let mut emitted_eqs = Vec::new();
        let mut first_heading_title: Option<String> = None;

        let mut u16_cursor = 0u32;
        for raw_para in snap.text.split('\n') {
            let para_len_u16 = raw_para.encode_utf16().count() as u32;
            let para_end_u16 = u16_cursor + para_len_u16;

            let trimmed = raw_para.trim_matches(|c: char| {
                c == ' ' || c == '\t' || c == '\u{0005}' || c == '\u{0004}'
            });
            if trimmed == "\u{FFFC}" {
                let att_pos = u16_cursor
                    + raw_para
                        .chars()
                        .take_while(|&c| c != OBJECT_REPLACEMENT_CHAR)
                        .map(|c| c.len_utf16() as u32)
                        .sum::<u32>();
                if let Some(tbl) = tbl_by_u16.get(&att_pos) {
                    blocks.push(InteropBlock::Table(convert_pages_table(tbl)));
                    emitted_tables.push(att_pos);
                    u16_cursor = para_end_u16 + 1;
                    continue;
                }
                if let Some(ch) = chart_by_u16.get(&att_pos) {
                    blocks.push(InteropBlock::Chart(convert_pages_chart(ch, budget)));
                    emitted_charts.push(att_pos);
                    u16_cursor = para_end_u16 + 1;
                    continue;
                }
                if let Some(eq) = eq_by_u16.get(&att_pos) {
                    blocks.push(InteropBlock::Equation(convert_pages_equation(eq, budget)));
                    emitted_eqs.push(att_pos);
                    u16_cursor = para_end_u16 + 1;
                    continue;
                }
                if let Some(im) = img_by_u16.get(&att_pos) {
                    if let Some(ir_im) = extract_inline_image(doc, im) {
                        blocks.push(InteropBlock::Image(ir_im));
                        u16_cursor = para_end_u16 + 1;
                        continue;
                    }
                }
            }

            let active_para = snap
                .para_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= u16_cursor && r.style_id.is_some())
                .and_then(|r| r.style_id)
                .and_then(|id| pmap.get(&id));

            let active_list = snap
                .list_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= u16_cursor)
                .and_then(|r| r.style_id)
                .and_then(|id| list_styles.get(&id).copied())
                .unwrap_or(ListKind::None);

            let list_level = snap
                .para_data
                .iter()
                .rev()
                .find(|d| d.utf16_index <= u16_cursor)
                .map(|d| d.first as u8)
                .unwrap_or(0)
                .min(8);

            let alignment = active_para
                .map(|p| p.alignment)
                .unwrap_or(TextAlignment::Natural);

            let mut spans: Vec<InteropSpan> = Vec::new();
            let mut pos_u16 = u16_cursor;
            let mut pending_inline_blocks: Vec<InteropBlock> = Vec::new();

            for ch in raw_para.chars() {
                let cw = ch.len_utf16() as u32;
                if ch == '\u{0005}' || ch == '\u{0004}' {
                    pos_u16 += cw;
                    continue;
                }
                if del_ranges
                    .iter()
                    .any(|&(ds, de)| pos_u16 >= ds && pos_u16 < de)
                {
                    pos_u16 += cw;
                    continue;
                }
                if ch == OBJECT_REPLACEMENT_CHAR {
                    if let Some(fn_ent) = fn_by_u16.get(&pos_u16) {
                        spans.push(InteropSpan {
                            text: String::new(),
                            footnote_id: Some(fn_ent.number),
                            ..InteropSpan::default()
                        });
                    } else if let Some(eq) = eq_by_u16.get(&pos_u16) {
                        emitted_eqs.push(pos_u16);
                        pending_inline_blocks
                            .push(InteropBlock::Equation(convert_pages_equation(eq, budget)));
                    } else if let Some(tbl) = tbl_by_u16.get(&pos_u16) {
                        emitted_tables.push(pos_u16);
                        pending_inline_blocks.push(InteropBlock::Table(convert_pages_table(tbl)));
                    } else if let Some(cht) = chart_by_u16.get(&pos_u16) {
                        emitted_charts.push(pos_u16);
                        pending_inline_blocks
                            .push(InteropBlock::Chart(convert_pages_chart(cht, budget)));
                    }
                    pos_u16 += cw;
                    continue;
                }

                let link_url = hyperlinks
                    .iter()
                    .find(|h| pos_u16 >= h.utf16_start && pos_u16 < h.utf16_end)
                    .map(|h| h.url.clone());

                let cs: Option<&CharacterStyleSummary> = snap
                    .char_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= pos_u16)
                    .and_then(|r| r.style_id)
                    .and_then(|id| char_styles.get(&id));

                let next_span = InteropSpan {
                    text: String::new(),
                    bold: cs.map(|c| c.bold).unwrap_or(false),
                    italic: cs.map(|c| c.italic).unwrap_or(false),
                    underline: cs.map(|c| c.underline).unwrap_or(false),
                    strikethru: cs.map(|c| c.strikethru).unwrap_or(false),
                    superscript: cs.map(|c| c.superscript).unwrap_or(false),
                    subscript: cs.map(|c| c.subscript).unwrap_or(false),
                    monospace: cs.map(|c| c.monospace).unwrap_or(false),
                    font_size_pt: cs.and_then(|c| c.font_size_pt),
                    color_hex: cs.and_then(|c| c.color.map(|rc| rc.to_css_hex())),
                    link_url,
                    footnote_id: None,
                };

                let norm_ch = if ch == '\u{00A0}' { ' ' } else { ch };
                let can_merge = spans.last().is_some_and(|prev| {
                    prev.footnote_id.is_none()
                        && prev.bold == next_span.bold
                        && prev.italic == next_span.italic
                        && prev.underline == next_span.underline
                        && prev.strikethru == next_span.strikethru
                        && prev.superscript == next_span.superscript
                        && prev.subscript == next_span.subscript
                        && prev.monospace == next_span.monospace
                        && prev.font_size_pt == next_span.font_size_pt
                        && prev.color_hex == next_span.color_hex
                        && prev.link_url == next_span.link_url
                });
                if can_merge {
                    if let Some(prev) = spans.last_mut() {
                        prev.text.push(norm_ch);
                    }
                } else {
                    let mut sp = next_span;
                    sp.text.push(norm_ch);
                    spans.push(sp);
                }
                pos_u16 += cw;
            }

            let has_content = spans
                .iter()
                .any(|s| s.footnote_id.is_some() || !s.text.trim().is_empty());
            if has_content {
                match active_list {
                    ListKind::Bullet => {
                        blocks.push(InteropBlock::ListItem {
                            ordered: false,
                            level: list_level,
                            spans,
                        });
                    }
                    ListKind::Numbered => {
                        blocks.push(InteropBlock::ListItem {
                            ordered: true,
                            level: list_level,
                            spans,
                        });
                    }
                    ListKind::None => {
                        if let Some(lv) = active_para.and_then(infer_heading_level) {
                            if first_heading_title.is_none() {
                                let plain_h: String =
                                    spans.iter().map(|s| s.text.as_str()).collect();
                                if !plain_h.trim().is_empty() {
                                    first_heading_title = Some(plain_h.trim().to_string());
                                }
                            }
                            blocks.push(InteropBlock::Heading { level: lv, spans });
                        } else {
                            blocks.push(InteropBlock::Paragraph { alignment, spans });
                        }
                    }
                }
            }
            blocks.extend(pending_inline_blocks);
            u16_cursor = para_end_u16 + 1;
        }

        for tbl in &eval_tables {
            if !emitted_tables.contains(&tbl.anchor_utf16) {
                blocks.push(InteropBlock::Table(convert_pages_table(tbl)));
            }
        }
        for (&pos, &ch) in &chart_by_u16 {
            if !emitted_charts.contains(&pos) {
                blocks.push(InteropBlock::Chart(convert_pages_chart(ch, budget)));
            }
        }
        for ch in floating_charts {
            blocks.push(InteropBlock::Chart(convert_pages_chart(ch, budget)));
        }
        for (&pos, &eq) in &eq_by_u16 {
            if !emitted_eqs.contains(&pos) {
                blocks.push(InteropBlock::Equation(convert_pages_equation(eq, budget)));
            }
        }
        for eq in floating_eqs {
            blocks.push(InteropBlock::Equation(convert_pages_equation(eq, budget)));
        }

        if let Ok(floating_shapes) = doc.floating_shapes() {
            for sh in &floating_shapes {
                let txt = sh.text.trim();
                if !txt.is_empty() {
                    blocks.push(InteropBlock::Paragraph {
                        alignment: TextAlignment::Natural,
                        spans: vec![InteropSpan::plain(txt)],
                    });
                }
            }
        }

        let ir_footnotes: Vec<InteropFootnote> = footnotes
            .iter()
            .map(|f| InteropFootnote {
                number: f.number,
                text: f.text.trim().to_string(),
            })
            .collect();

        let title = title_override
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .or(first_heading_title)
            .unwrap_or_else(|| "Pages Document".to_string());

        Ok(Self {
            title,
            language: "ko".to_string(),
            header_text: page_setup.header_text.clone(),
            footer_text: page_setup.footer_text.clone(),
            page_setup,
            blocks,
            footnotes: ir_footnotes,
        })
    }

    pub fn materialize_into_pages(
        &self,
        budget: &SecurityBudget,
    ) -> Result<PagesDocument, InteropError> {
        budget.validate()?;
        let mut doc = PagesDocument::new_with_setup("", self.page_setup.clone())?;
        if !self.header_text.is_empty() || !self.footer_text.is_empty() {
            let _ = doc.set_header_footer(&self.header_text, &self.footer_text);
        }

        let mut heading_styles: BTreeMap<u8, ObjectId> = BTreeMap::new();
        heading_styles.insert(1, ObjectId(102));
        heading_styles.insert(2, ObjectId(103));
        for lv in 3..=6u8 {
            let sid = doc.allocate_object_id()?;
            let sz = match lv {
                3 => 14.0,
                4 => 13.0,
                5 => 12.0,
                _ => 11.0,
            };
            let sobj = build_paragraph_style_full(
                sid,
                doc.stylesheet_id,
                &format!("Heading {}", lv),
                &format!("paragraphstyle-heading-{}", lv),
                Some(ObjectId(101)),
                false,
                TextAlignment::Natural,
                true,
                false,
                false,
                0.0,
                0.0,
                8.0,
                4.0,
                sz,
                true,
            );
            doc.upsert_stylesheet_style(sobj)?;
            heading_styles.insert(lv, sid);
        }

        let mut fn_text_map: BTreeMap<u32, String> = BTreeMap::new();
        for f in &self.footnotes {
            fn_text_map.insert(f.number, f.text.clone());
        }

        let mut snap = doc.read_body_snapshot()?;
        snap.text.clear();
        snap.para_runs.clear();
        snap.char_runs.clear();
        snap.list_runs.clear();
        snap.attachment_runs.clear();
        snap.smartfield_runs.clear();
        snap.footnote_runs.clear();
        snap.para_data.clear();

        let mut u16_pos = 0u32;
        let mut first_block = true;

        let push_newline = |text: &mut String, pos: &mut u32, first: &mut bool| {
            if *first {
                *first = false;
            } else {
                text.push('\n');
                *pos += 1;
            }
        };

        for block in &self.blocks {
            match block {
                InteropBlock::Heading { level, spans } => {
                    push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                    let lv = (*level).clamp(1, 6);
                    let sid = heading_styles.get(&lv).copied().unwrap_or(ObjectId(102));
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(sid),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    append_spans_to_snapshot(
                        &mut doc,
                        &mut snap,
                        &mut u16_pos,
                        spans,
                        &fn_text_map,
                    )?;
                }
                InteropBlock::Paragraph { alignment, spans } => {
                    push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                    let sid = if *alignment == TextAlignment::Natural {
                        ObjectId(101)
                    } else {
                        doc.synthesize_alignment_variation(ObjectId(101), *alignment)?
                    };
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(sid),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    append_spans_to_snapshot(
                        &mut doc,
                        &mut snap,
                        &mut u16_pos,
                        spans,
                        &fn_text_map,
                    )?;
                }
                InteropBlock::ListItem {
                    ordered,
                    level,
                    spans,
                } => {
                    push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                    let list_sid = if *ordered {
                        ObjectId(106)
                    } else {
                        ObjectId(105)
                    };
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(list_sid),
                    });
                    snap.para_data.push(ParaDataEntry {
                        utf16_index: u16_pos,
                        first: (*level).min(8) as u32,
                        second: 0,
                    });
                    append_spans_to_snapshot(
                        &mut doc,
                        &mut snap,
                        &mut u16_pos,
                        spans,
                        &fn_text_map,
                    )?;
                }
                InteropBlock::Table(itbl) => {
                    if itbl.rows == 0 || itbl.cols == 0 {
                        continue;
                    }
                    budget.check_table_cells(itbl.rows, itbl.cols)?;
                    push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });

                    let att_id = doc.allocate_object_id()?;
                    let info_id = doc.allocate_object_id()?;
                    let model_id = doc.allocate_object_id()?;
                    let tile_id = doc.allocate_object_id()?;
                    let str_id = doc.allocate_object_id()?;

                    let col_widths = if itbl.col_widths_pt.len() == itbl.cols as usize {
                        itbl.col_widths_pt.clone()
                    } else {
                        let avail = (self.page_setup.page_width_pt
                            - self.page_setup.left_margin_pt
                            - self.page_setup.right_margin_pt)
                            .max(120.0);
                        vec![avail / (itbl.cols.max(1) as f32); itbl.cols as usize]
                    };

                    let mut cells_map = BTreeMap::new();
                    let mut ext = TableRichMetadata::default();
                    for (ri, row_vec) in itbl.cells.iter().enumerate() {
                        for (ci, icell) in row_vec.iter().enumerate() {
                            if (ri as u32) >= itbl.rows || (ci as u32) >= itbl.cols {
                                continue;
                            }
                            let mut tc = if let Some(num) = icell.number {
                                TableCell::number(num)
                            } else if !icell.text.is_empty() {
                                if let Ok(parsed_n) = icell.text.trim().parse::<f64>() {
                                    TableCell::number(parsed_n)
                                } else {
                                    TableCell::text(&icell.text)
                                }
                            } else {
                                TableCell::default()
                            };
                            tc.align = icell.align;
                            tc.row_span = icell.row_span.max(1);
                            tc.col_span = icell.col_span.max(1);
                            tc.bold = icell.bold;
                            tc.shaded = icell.shaded;
                            if let Some(ref f_str) = icell.formula {
                                if !f_str.trim().is_empty() {
                                    let norm = if f_str.trim_start().starts_with('=') {
                                        f_str.trim().to_string()
                                    } else {
                                        format!("={}", f_str.trim())
                                    };
                                    ext.formulas.insert((ri as u32, ci as u32), norm);
                                }
                            }
                            if !matches!(tc.value.to_calc_value(), CalcValue::Empty) {
                                ext.typed_values
                                    .insert((ri as u32, ci as u32), tc.value.to_calc_value());
                            }
                            cells_map.insert((ri as u32, ci as u32), tc);
                        }
                    }

                    let mut ptbl = PagesTable::new(
                        att_id,
                        info_id,
                        model_id,
                        tile_id,
                        str_id,
                        u16_pos,
                        if itbl.name.is_empty() {
                            "Table 1".to_string()
                        } else {
                            itbl.name.clone()
                        },
                        itbl.rows,
                        itbl.cols,
                    );
                    ptbl.header_rows = itbl.header_rows.min(itbl.rows);
                    ptbl.col_widths_pt = col_widths;
                    ptbl.cells = cells_map;
                    ptbl.ext = ext;
                    let objs = encode_table_archive_objects(&ptbl);
                    doc.upsert_document_objects(objs)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                InteropBlock::Equation(ieq) => {
                    push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let eq_id = doc.allocate_object_id()?;
                    let att_id = doc.allocate_object_id()?;
                    let anchor = ShapeAnchor::TextAnchored {
                        attachment_id: att_id,
                        anchor_utf16: u16_pos,
                    };
                    let peq = if !ieq.latex_source.trim().is_empty() {
                        PagesEquation::from_latex(
                            eq_id,
                            anchor,
                            &ieq.latex_source,
                            ieq.display_mode,
                            ieq.font_size_pt.max(8.0),
                            0x0F17_2AFF,
                            budget,
                        )?
                    } else {
                        PagesEquation::from_mathml(
                            eq_id,
                            anchor,
                            &ieq.mathml,
                            ieq.font_size_pt.max(8.0),
                            0x0F17_2AFF,
                            budget,
                        )?
                    };
                    let objs = encode_equation_archive_objects(&peq);
                    doc.upsert_document_objects(objs)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                InteropBlock::Image(iimg) => {
                    if iimg.bytes.is_empty() {
                        continue;
                    }
                    push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let data_id = doc.register_media_asset(&iimg.file_name, iimg.bytes.clone())?;
                    let att_id = doc.allocate_object_id()?;
                    let img_id = doc.allocate_object_id()?;
                    let inline = InlineImage {
                        attachment_id: att_id,
                        image_id: img_id,
                        data_id,
                        anchor_utf16: u16_pos,
                        file_name: iimg.file_name.clone(),
                        width_pt: iimg.width_pt.max(24.0),
                        height_pt: iimg.height_pt.max(24.0),
                    };
                    let (a_obj, i_obj) = build_inline_image_objects(&inline);
                    doc.upsert_document_objects(vec![a_obj, i_obj])?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                InteropBlock::Chart(icht) => {
                    push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let label = format!("[Chart: {} ({})]", icht.title, icht.kind_name);
                    let len_u16 = label.encode_utf16().count() as u32;
                    snap.text.push_str(&label);
                    u16_pos += len_u16;
                }
            }
        }

        if snap.text.is_empty() {
            snap.para_runs.push(StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(101)),
            });
        }

        doc.write_body_snapshot(&snap)?;
        let _ = doc.evaluate_all_tables(budget);
        Ok(doc)
    }

    pub fn parse_equation_ast(
        &self,
        latex: &str,
        budget: &SecurityBudget,
    ) -> Result<MathNode, InteropError> {
        budget.validate()?;
        Ok(parse_latex_equation(latex, budget)?)
    }
}

fn append_spans_to_snapshot(
    doc: &mut PagesDocument,
    snap: &mut pgx2_model::BodyStorageSnapshot,
    u16_pos: &mut u32,
    spans: &[InteropSpan],
    fn_text_map: &BTreeMap<u32, String>,
) -> Result<(), InteropError> {
    for sp in spans {
        if let Some(fn_num) = sp.footnote_id {
            let note_body = fn_text_map
                .get(&fn_num)
                .cloned()
                .unwrap_or_else(|| format!("Footnote {}", fn_num));
            let fn_att = doc.allocate_object_id()?;
            let fn_st = doc.allocate_object_id()?;
            let (fa, fs) = build_footnote_objects(fn_att, fn_st, doc.stylesheet_id, &note_body);
            doc.upsert_document_objects(vec![fa, fs])?;
            snap.footnote_runs.push(StyleRun {
                utf16_index: *u16_pos,
                style_id: Some(fn_att),
            });
            snap.text.push(OBJECT_REPLACEMENT_CHAR);
            *u16_pos += 1;
            continue;
        }
        if sp.text.is_empty() {
            continue;
        }
        let sp_len = sp.text.encode_utf16().count() as u32;
        let has_style = sp.bold
            || sp.italic
            || sp.underline
            || sp.strikethru
            || sp.superscript
            || sp.subscript
            || sp.monospace
            || sp.font_size_pt.is_some()
            || sp.color_hex.is_some()
            || sp.link_url.is_some();

        if has_style {
            let cid = doc.allocate_object_id()?;
            let parsed_color = sp
                .color_hex
                .as_deref()
                .and_then(parse_css_hex_to_rgba_model)
                .or_else(|| {
                    if sp.link_url.is_some() {
                        Some(RgbaColor::ACCENT_BLUE)
                    } else {
                        None
                    }
                });
            let cobj = build_character_style_object(
                cid,
                doc.stylesheet_id,
                &CharacterStyleSummary {
                    id: cid,
                    bold: sp.bold,
                    italic: sp.italic,
                    underline: sp.underline || sp.link_url.is_some(),
                    strikethru: sp.strikethru,
                    superscript: sp.superscript,
                    subscript: sp.subscript,
                    monospace: sp.monospace,
                    font_size_pt: sp.font_size_pt,
                    color: parsed_color,
                    ..CharacterStyleSummary::default()
                },
            );
            doc.upsert_stylesheet_style(cobj)?;
            snap.char_runs.push(StyleRun {
                utf16_index: *u16_pos,
                style_id: Some(cid),
            });
        } else {
            snap.char_runs.push(StyleRun {
                utf16_index: *u16_pos,
                style_id: None,
            });
        }

        if let Some(ref url) = sp.link_url {
            let lid = doc.allocate_object_id()?;
            let lobj = build_hyperlink_object(lid, url, sp_len);
            doc.upsert_document_objects(vec![lobj])?;
            if snap.smartfield_runs.is_empty() && *u16_pos > 0 {
                snap.smartfield_runs.push(StyleRun {
                    utf16_index: 0,
                    style_id: None,
                });
            }
            snap.smartfield_runs.push(StyleRun {
                utf16_index: *u16_pos,
                style_id: Some(lid),
            });
            snap.smartfield_runs.push(StyleRun {
                utf16_index: *u16_pos + sp_len,
                style_id: None,
            });
        }

        snap.text.push_str(&sp.text);
        *u16_pos += sp_len;
    }
    snap.char_runs.push(StyleRun {
        utf16_index: *u16_pos,
        style_id: None,
    });
    Ok(())
}

fn parse_css_hex_to_rgba_model(hex: &str) -> Option<RgbaColor> {
    let h = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if !h.is_ascii() {
        return None;
    }
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).ok()?;
        let g = u8::from_str_radix(&h[2..4], 16).ok()?;
        let b = u8::from_str_radix(&h[4..6], 16).ok()?;
        Some(RgbaColor { r, g, b, a: 255 })
    } else {
        None
    }
}

pub(crate) fn convert_pages_table_pub(tbl: &PagesTable) -> InteropTable {
    convert_pages_table(tbl)
}

pub(crate) fn convert_pages_chart_pub(ch: &PagesChart, budget: &SecurityBudget) -> InteropChart {
    convert_pages_chart(ch, budget)
}

pub(crate) fn convert_pages_equation_pub(
    eq: &PagesEquation,
    budget: &SecurityBudget,
) -> InteropEquation {
    convert_pages_equation(eq, budget)
}

pub(crate) fn extract_inline_image_pub(
    doc: &PagesDocument,
    im: &InlineImage,
) -> Option<InteropImage> {
    extract_inline_image(doc, im)
}

fn convert_pages_table(tbl: &PagesTable) -> InteropTable {
    let mut rows_out = Vec::with_capacity(tbl.rows as usize);
    for r in 0..tbl.rows {
        let mut r_vec = Vec::with_capacity(tbl.cols as usize);
        for c in 0..tbl.cols {
            let tc = tbl.get_cell(r, c);
            let txt = tc.value.display_text();
            let num = match tc.value {
                pgx2_model::CellValue::Number(n) => Some(n),
                _ => None,
            };
            r_vec.push(InteropTableCell {
                text: txt,
                number: num,
                formula: tbl.get_formula(r, c).map(|s| s.to_string()),
                align: tc.align,
                row_span: tc.row_span.max(1),
                col_span: tc.col_span.max(1),
                bold: tc.bold || r < tbl.header_rows,
                shaded: tc.shaded || r < tbl.header_rows,
            });
        }
        rows_out.push(r_vec);
    }
    InteropTable {
        name: tbl.name.clone(),
        rows: tbl.rows,
        cols: tbl.cols,
        header_rows: tbl.header_rows,
        col_widths_pt: tbl.col_widths_pt.clone(),
        cells: rows_out,
    }
}

fn convert_pages_chart(ch: &PagesChart, budget: &SecurityBudget) -> InteropChart {
    let svg = match solve_chart_layout(&ch.spec, budget) {
        Ok(plan) => render_chart_standalone_svg(&plan, 96),
        Err(_) => String::new(),
    };
    InteropChart {
        title: ch.spec.title.clone(),
        kind_name: ch.spec.kind.canonical_name().to_string(),
        width_pt: ch.spec.width_pt,
        height_pt: ch.spec.height_pt,
        svg_markup: svg,
    }
}

fn convert_pages_equation(eq: &PagesEquation, budget: &SecurityBudget) -> InteropEquation {
    let mathml = if !eq.mathml.trim().is_empty() {
        eq.mathml.clone()
    } else if let Ok(bundle) = compile_latex_equation(
        &eq.latex_source,
        eq.font_size_pt,
        eq.display_mode,
        eq.color_rgba,
        budget,
    ) {
        bundle.mathml
    } else {
        String::new()
    };
    InteropEquation {
        latex_source: eq.latex_source.clone(),
        mathml,
        display_mode: eq.display_mode,
        font_size_pt: eq.font_size_pt,
    }
}

fn extract_inline_image(doc: &PagesDocument, im: &InlineImage) -> Option<InteropImage> {
    let path_cand = format!("Data/{}", im.file_name);
    let bytes = doc
        .package
        .raw_assets
        .get(&path_cand)
        .or_else(|| doc.package.raw_assets.get(&im.file_name))
        .cloned()?;
    Some(InteropImage {
        file_name: im.file_name.clone(),
        mime_type: infer_mime_from_filename(&im.file_name).to_string(),
        bytes,
        width_pt: im.width_pt,
        height_pt: im.height_pt,
    })
}
