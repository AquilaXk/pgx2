#![forbid(unsafe_code)]

//! Additive `#[non_exhaustive]` sidecar IR (`InteropIrExtensions`) preserving rich formatting,
//! comments, tracked changes, multi-section layout, floating textboxes, and per-cell styling
//! across DOCX, RTF, Markdown, HTML5, and EPUB 3.3 without breaking 1.x frozen IR structs.

use crate::ir::{
    convert_pages_chart_pub, convert_pages_equation_pub, convert_pages_table_pub,
    extract_inline_image_pub, infer_heading_level_pub, InteropBlock, InteropDocumentIr,
    InteropFootnote, InteropSpan,
};
use crate::xml_pull::InteropError;
use pgx2_calc::CalcValue;
use pgx2_contracts::SecurityBudget;
use pgx2_model::{
    build_character_style_object, build_comment_objects, build_footnote_objects,
    build_hyperlink_object, build_inline_image_objects, build_paragraph_style_full,
    build_paragraph_style_rich, encode_equation_archive_objects, encode_table_archive_objects,
    paired_object_spans, CharacterStyleSummary, ColumnLayoutSpec, CommentScope, FloatingShape,
    FootnoteEntry, HeaderFooterTriad, InlineImage, ListKind, PageSetup, PagesChart, PagesDocument,
    PagesEquation, PagesTable, ParaDataEntry, ParagraphStyleSummary, RgbaColor, SectionMasterSet,
    SectionStartKind, ShapeAnchor, StyleRun, TableCell, TableRichCellStyle, TableRichMetadata,
    TextAlignment, TextWrapMode, VerticalTextAlign, MSG_CHANGE, OBJECT_REPLACEMENT_CHAR,
    SECTION_BREAK_CHAR,
};
use pgx2_table::{BncVertAlign, BorderLineStyle, BorderStroke, CellBorderBox};
use pgx2_wire::{ArchiveObject, ObjectId, RawMessage};
use std::collections::BTreeMap;

/// Capitalization transform attached to an [`InteropSpan`] via [`InteropSpanExt`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InteropCapitalization {
    #[default]
    None,
    AllCaps,
    SmallCaps,
}

/// Tracked-change revision kind attached to an [`InteropSpan`] via [`InteropSpanExt`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteropTrackedChange {
    Insertion {
        author: String,
        date_iso: Option<String>,
    },
    Deletion {
        author: String,
        date_iso: Option<String>,
    },
}

/// Break kind emitted immediately before a block via [`InteropBlockExt`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InteropBreakKind {
    #[default]
    None,
    PageBreak,
    ColumnBreak,
    SectionBreakNextPage,
    SectionBreakContinuous,
}

/// Table cell vertical alignment via [`InteropCellExt`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InteropCellVAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

/// Extended per-span metadata keyed by `(block_idx, span_idx)` inside [`InteropIrExtensions`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InteropSpanExt {
    pub font_family: Option<String>,
    pub background_color_hex: Option<String>,
    pub tracking_em: Option<f32>,
    pub capitalization: InteropCapitalization,
    pub comment_ids: Vec<u32>,
    pub tracked_change: Option<InteropTrackedChange>,
}

/// Extended per-block metadata keyed by `block_idx` inside [`InteropIrExtensions`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InteropBlockExt {
    pub break_before: InteropBreakKind,
    pub is_blockquote: bool,
    pub is_callout: bool,
    pub is_horizontal_rule: bool,
    pub bookmark_names: Vec<String>,
}

/// Extended per-table-cell metadata keyed by `(block_idx, row, col)` inside [`InteropIrExtensions`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InteropCellExt {
    pub bg_hex: Option<String>,
    pub fg_hex: Option<String>,
    pub border_hex: Option<String>,
    pub border_width_pt: Option<f32>,
    pub v_align: InteropCellVAlign,
    pub font_size_pt: Option<f32>,
    pub italic: bool,
}

/// Document comment entry carried by [`InteropIrExtensions`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InteropComment {
    pub id: u32,
    pub author: String,
    pub text: String,
    pub resolved: bool,
    pub date_iso: Option<String>,
}

/// Document bookmark anchor carried by [`InteropIrExtensions`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InteropBookmark {
    pub id: u32,
    pub name: String,
    pub block_idx: usize,
}

/// Section layout properties carried by [`InteropIrExtensions`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct InteropSectionExt {
    pub block_idx: usize,
    pub page_width_pt: f32,
    pub page_height_pt: f32,
    pub margins_tblr_pt: [f32; 4],
    pub landscape: bool,
    pub column_count: u8,
    pub title_page: bool,
    pub even_and_odd_headers: bool,
    pub first_header_text: Option<String>,
    pub even_header_text: Option<String>,
    pub first_footer_text: Option<String>,
    pub even_footer_text: Option<String>,
}

impl Default for InteropSectionExt {
    fn default() -> Self {
        let def = PageSetup::default();
        Self {
            block_idx: 0,
            page_width_pt: def.page_width_pt,
            page_height_pt: def.page_height_pt,
            margins_tblr_pt: [
                def.top_margin_pt,
                def.bottom_margin_pt,
                def.left_margin_pt,
                def.right_margin_pt,
            ],
            landscape: false,
            column_count: 1,
            title_page: false,
            even_and_odd_headers: false,
            first_header_text: None,
            even_header_text: None,
            first_footer_text: None,
            even_footer_text: None,
        }
    }
}

/// Floating shape / textbox anchored to the page inside [`InteropIrExtensions`].
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InteropFloatingTextbox {
    pub x_pt: f32,
    pub y_pt: f32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub text: String,
    pub fill_hex: Option<String>,
    pub stroke_hex: Option<String>,
    pub after_block_idx: usize,
}

/// Sidecar container extending [`InteropDocumentIr`] while preserving 1.x frozen public structs.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InteropIrExtensions {
    pub span_ext: BTreeMap<(usize, usize), InteropSpanExt>,
    pub block_ext: BTreeMap<usize, InteropBlockExt>,
    pub cell_ext: BTreeMap<(usize, u32, u32), InteropCellExt>,
    pub comments: Vec<InteropComment>,
    pub bookmarks: Vec<InteropBookmark>,
    pub sections: Vec<InteropSectionExt>,
    pub floating_textboxes: Vec<InteropFloatingTextbox>,
}

impl InteropIrExtensions {
    /// Returns whether this extension container carries any extended metadata.
    pub fn is_empty(&self) -> bool {
        self.span_ext.is_empty()
            && self.block_ext.is_empty()
            && self.cell_ext.is_empty()
            && self.comments.is_empty()
            && self.bookmarks.is_empty()
            && self.sections.is_empty()
            && self.floating_textboxes.is_empty()
    }
}

pub(crate) fn rgba_u32_to_css_hex(rgba: u32) -> String {
    let r = ((rgba >> 24) & 0xFF) as u8;
    let g = ((rgba >> 16) & 0xFF) as u8;
    let b = ((rgba >> 8) & 0xFF) as u8;
    format!("#{:02X}{:02X}{:02X}", r, g, b)
}

pub(crate) fn parse_css_hex_to_rgba_u32(hex: &str) -> Option<u32> {
    let h = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if !h.is_ascii() {
        return None;
    }
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).ok()? as u32;
        let g = u8::from_str_radix(&h[2..4], 16).ok()? as u32;
        let b = u8::from_str_radix(&h[4..6], 16).ok()? as u32;
        Some((r << 24) | (g << 16) | (b << 8) | 0xFF)
    } else if h.len() == 3 {
        let r = u8::from_str_radix(&h[0..1], 16).ok()? as u32;
        let g = u8::from_str_radix(&h[1..2], 16).ok()? as u32;
        let b = u8::from_str_radix(&h[2..3], 16).ok()? as u32;
        let r = (r << 4) | r;
        let g = (g << 4) | g;
        let b = (b << 4) | b;
        Some((r << 24) | (g << 16) | (b << 8) | 0xFF)
    } else {
        None
    }
}

pub(crate) fn parse_css_hex_to_rgba_color(hex: &str) -> Option<RgbaColor> {
    let u = parse_css_hex_to_rgba_u32(hex)?;
    Some(RgbaColor {
        r: ((u >> 24) & 0xFF) as u8,
        g: ((u >> 16) & 0xFF) as u8,
        b: ((u >> 8) & 0xFF) as u8,
        a: 255,
    })
}

fn collect_table_cell_ext(block_idx: usize, tbl: &PagesTable, ext: &mut InteropIrExtensions) {
    for r in 0..tbl.rows {
        for c in 0..tbl.cols {
            let mut ce = InteropCellExt::default();
            let mut any = false;
            if let Some(rs) = tbl.ext.rich_styles.get(&(r, c)) {
                if let Some(bg) = rs.bg_rgba {
                    ce.bg_hex = Some(rgba_u32_to_css_hex(bg));
                    any = true;
                }
                if let Some(fg) = rs.fg_rgba {
                    ce.fg_hex = Some(rgba_u32_to_css_hex(fg));
                    any = true;
                }
                if rs.italic {
                    ce.italic = true;
                    any = true;
                }
                let va = match rs.vert_align {
                    BncVertAlign::Top => InteropCellVAlign::Top,
                    BncVertAlign::Middle => InteropCellVAlign::Center,
                    BncVertAlign::Bottom => InteropCellVAlign::Bottom,
                };
                if va != InteropCellVAlign::Center {
                    ce.v_align = va;
                    any = true;
                }
            }
            if let Some(bx) = tbl.ext.borders.get(&(r, c)) {
                let first_stroke = bx.top.or(bx.bottom).or(bx.left).or(bx.right);
                if let Some(st) = first_stroke {
                    ce.border_hex = Some(rgba_u32_to_css_hex(st.rgba));
                    ce.border_width_pt = Some(st.width_pt);
                    any = true;
                }
            }
            if any {
                ext.cell_ext.insert((block_idx, r, c), ce);
            }
        }
    }
}

/// Extracts both [`InteropDocumentIr`] and its rich [`InteropIrExtensions`] sidecar from `doc`.
#[doc(hidden)]
pub fn extract_ir_with_extensions(
    doc: &mut PagesDocument,
    title_override: Option<&str>,
    budget: &SecurityBudget,
) -> Result<(InteropDocumentIr, InteropIrExtensions), InteropError> {
    budget.validate()?;
    let page_setup = doc.page_setup().unwrap_or_default();
    let snap = doc.read_body_snapshot()?;
    let para_styles = doc.paragraph_styles()?;
    let char_styles = doc.character_styles()?;
    let list_styles = doc.list_styles()?;
    let hyperlinks = doc.hyperlinks()?;
    let footnotes = doc.footnotes()?;
    let comments = doc.comments().unwrap_or_default();
    let column_styles = doc.column_styles().unwrap_or_default();
    let doc_sections = doc.sections().unwrap_or_default();
    let section_masters = doc.resolved_section_masters().unwrap_or_default();
    let (eval_tables, _) = doc
        .evaluate_all_tables(budget)
        .unwrap_or_else(|_| (doc.tables().unwrap_or_default(), Default::default()));
    let (charts, _) = doc
        .evaluate_all_charts(budget)
        .unwrap_or_else(|_| (doc.charts().unwrap_or_default(), Default::default()));
    let equations = doc.equations()?;
    let inline_imgs = doc.inline_images().unwrap_or_default();
    let floating_shapes = doc.floating_shapes().unwrap_or_default();

    let mut ext = InteropIrExtensions::default();

    let mut comment_ranges: Vec<(u32, u32, u32)> = Vec::new();
    for (idx, cm) in comments.iter().enumerate() {
        if cm.scope != CommentScope::Body {
            continue;
        }
        let cid = (idx + 1) as u32;
        let resolved = doc
            .find_decoded_object(cm.comment_id)
            .and_then(|o| o.primary_message())
            .and_then(|m| m.get_bool(10))
            .unwrap_or(false);
        ext.comments.push(InteropComment {
            id: cid,
            author: cm
                .author_name
                .clone()
                .unwrap_or_else(|| "Reviewer".to_string()),
            text: cm.comment_text.clone(),
            resolved,
            date_iso: None,
        });
        comment_ranges.push((cm.utf16_start, cm.utf16_end, cid));
    }

    let total_u16 = snap.text.encode_utf16().count() as u32;
    let ins_ranges: Vec<(u32, u32)> = paired_object_spans(&snap.insertion_runs, total_u16)
        .into_iter()
        .map(|(s, e, _)| (s, e))
        .collect();
    let del_ranges: Vec<(u32, u32)> = paired_object_spans(&snap.deletion_runs, total_u16)
        .into_iter()
        .map(|(s, e, _)| (s, e))
        .collect();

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

    let mut blocks: Vec<InteropBlock> = Vec::new();
    let mut emitted_tables = Vec::new();
    let mut emitted_charts = Vec::new();
    let mut emitted_eqs = Vec::new();
    let mut first_heading_title: Option<String> = None;
    let mut pending_break = InteropBreakKind::None;

    let mut u16_cursor = 0u32;
    for raw_para in snap.text.split('\n') {
        let para_len_u16 = raw_para.encode_utf16().count() as u32;
        let para_end_u16 = u16_cursor + para_len_u16;

        let has_section_break = raw_para.contains(SECTION_BREAK_CHAR);
        let has_page_break = raw_para.contains('\u{000C}');

        let trimmed = raw_para
            .trim_matches(|c: char| c == ' ' || c == '\t' || c == '\u{0005}' || c == '\u{0004}');
        if trimmed.is_empty() && (has_section_break || has_page_break) {
            pending_break = if has_section_break {
                InteropBreakKind::SectionBreakNextPage
            } else {
                InteropBreakKind::PageBreak
            };
            u16_cursor = para_end_u16 + 1;
            continue;
        }

        if trimmed == "\u{FFFC}" {
            let att_pos = u16_cursor
                + raw_para
                    .chars()
                    .take_while(|&c| c != OBJECT_REPLACEMENT_CHAR)
                    .map(|c| c.len_utf16() as u32)
                    .sum::<u32>();
            if let Some(tbl) = tbl_by_u16.get(&att_pos) {
                let bidx = blocks.len();
                blocks.push(InteropBlock::Table(convert_pages_table_pub(tbl)));
                collect_table_cell_ext(bidx, tbl, &mut ext);
                if pending_break != InteropBreakKind::None {
                    ext.block_ext.entry(bidx).or_default().break_before = pending_break;
                    pending_break = InteropBreakKind::None;
                }
                emitted_tables.push(att_pos);
                u16_cursor = para_end_u16 + 1;
                continue;
            }
            if let Some(ch) = chart_by_u16.get(&att_pos) {
                blocks.push(InteropBlock::Chart(convert_pages_chart_pub(ch, budget)));
                emitted_charts.push(att_pos);
                u16_cursor = para_end_u16 + 1;
                continue;
            }
            if let Some(eq) = eq_by_u16.get(&att_pos) {
                blocks.push(InteropBlock::Equation(convert_pages_equation_pub(
                    eq, budget,
                )));
                emitted_eqs.push(att_pos);
                u16_cursor = para_end_u16 + 1;
                continue;
            }
            if let Some(im) = img_by_u16.get(&att_pos) {
                if let Some(ir_im) = extract_inline_image_pub(doc, im) {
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
        let mut span_exts: Vec<Option<InteropSpanExt>> = Vec::new();
        let mut pos_u16 = u16_cursor;
        let mut pending_inline_blocks: Vec<(InteropBlock, Option<&PagesTable>)> = Vec::new();

        for ch in raw_para.chars() {
            let cw = ch.len_utf16() as u32;
            if ch == '\u{0005}' || ch == '\u{0004}' || ch == '\u{000C}' {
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
                    span_exts.push(None);
                } else if let Some(eq) = eq_by_u16.get(&pos_u16) {
                    emitted_eqs.push(pos_u16);
                    pending_inline_blocks.push((
                        InteropBlock::Equation(convert_pages_equation_pub(eq, budget)),
                        None,
                    ));
                } else if let Some(tbl) = tbl_by_u16.get(&pos_u16) {
                    emitted_tables.push(pos_u16);
                    pending_inline_blocks
                        .push((InteropBlock::Table(convert_pages_table_pub(tbl)), Some(tbl)));
                } else if let Some(cht) = chart_by_u16.get(&pos_u16) {
                    emitted_charts.push(pos_u16);
                    pending_inline_blocks.push((
                        InteropBlock::Chart(convert_pages_chart_pub(cht, budget)),
                        None,
                    ));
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

            let tracked_change = if del_ranges
                .iter()
                .any(|&(ds, de)| pos_u16 >= ds && pos_u16 < de)
            {
                Some(InteropTrackedChange::Deletion {
                    author: "Author".to_string(),
                    date_iso: None,
                })
            } else if ins_ranges
                .iter()
                .any(|&(is, ie)| pos_u16 >= is && pos_u16 < ie)
            {
                Some(InteropTrackedChange::Insertion {
                    author: "Author".to_string(),
                    date_iso: None,
                })
            } else {
                None
            };

            let comment_ids: Vec<u32> = comment_ranges
                .iter()
                .filter(|&&(cs_u16, ce_u16, _)| pos_u16 >= cs_u16 && pos_u16 < ce_u16)
                .map(|&(_, _, cid)| cid)
                .collect();

            let cur_ext = InteropSpanExt {
                font_family: cs.and_then(|c| c.font_family.clone()),
                background_color_hex: cs.and_then(|c| c.background_color.map(|rc| rc.to_css_hex())),
                tracking_em: None,
                capitalization: InteropCapitalization::None,
                comment_ids,
                tracked_change,
            };
            let has_ext = cur_ext.font_family.is_some()
                || cur_ext.background_color_hex.is_some()
                || cur_ext.tracking_em.is_some()
                || cur_ext.capitalization != InteropCapitalization::None
                || !cur_ext.comment_ids.is_empty()
                || cur_ext.tracked_change.is_some();
            let cur_ext_opt = if has_ext { Some(cur_ext) } else { None };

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
            let can_merge = spans
                .last()
                .zip(span_exts.last())
                .is_some_and(|(prev, prev_ext)| {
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
                        && *prev_ext == cur_ext_opt
                });
            if can_merge {
                if let Some(prev) = spans.last_mut() {
                    prev.text.push(norm_ch);
                }
            } else {
                let mut sp = next_span;
                sp.text.push(norm_ch);
                spans.push(sp);
                span_exts.push(cur_ext_opt);
            }
            pos_u16 += cw;
        }

        let has_content = spans
            .iter()
            .any(|s| s.footnote_id.is_some() || !s.text.trim().is_empty());
        if has_content {
            let block_idx = blocks.len();
            for (si, se_opt) in span_exts.into_iter().enumerate() {
                if let Some(se) = se_opt {
                    ext.span_ext.insert((block_idx, si), se);
                }
            }
            let mut be = InteropBlockExt::default();
            if pending_break != InteropBreakKind::None {
                be.break_before = pending_break;
                pending_break = InteropBreakKind::None;
            } else if active_para.is_some_and(|p| p.page_break_before) {
                be.break_before = InteropBreakKind::PageBreak;
            }
            if let Some(p) = active_para {
                if p.is_callout {
                    be.is_callout = true;
                }
                let nm_low = p.name.to_ascii_lowercase();
                let id_low = p.identifier.to_ascii_lowercase();
                if nm_low.contains("quote") || id_low.contains("quote") {
                    be.is_blockquote = true;
                }
            }
            if be.break_before != InteropBreakKind::None
                || be.is_blockquote
                || be.is_callout
                || be.is_horizontal_rule
            {
                ext.block_ext.insert(block_idx, be);
            }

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
                    if let Some(lv) = active_para.and_then(infer_heading_level_pub) {
                        if first_heading_title.is_none() {
                            let plain_h: String = spans.iter().map(|s| s.text.as_str()).collect();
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
        if has_section_break {
            pending_break = InteropBreakKind::SectionBreakNextPage;
        }
        for (ib, tbl_opt) in pending_inline_blocks {
            let bidx = blocks.len();
            blocks.push(ib);
            if let Some(tbl) = tbl_opt {
                collect_table_cell_ext(bidx, tbl, &mut ext);
            }
        }
        u16_cursor = para_end_u16 + 1;
    }

    for tbl in &eval_tables {
        if !emitted_tables.contains(&tbl.anchor_utf16) {
            let bidx = blocks.len();
            blocks.push(InteropBlock::Table(convert_pages_table_pub(tbl)));
            collect_table_cell_ext(bidx, tbl, &mut ext);
        }
    }
    for (&pos, &ch) in &chart_by_u16 {
        if !emitted_charts.contains(&pos) {
            blocks.push(InteropBlock::Chart(convert_pages_chart_pub(ch, budget)));
        }
    }
    for ch in floating_charts {
        blocks.push(InteropBlock::Chart(convert_pages_chart_pub(ch, budget)));
    }
    for (&pos, &eq) in &eq_by_u16 {
        if !emitted_eqs.contains(&pos) {
            blocks.push(InteropBlock::Equation(convert_pages_equation_pub(
                eq, budget,
            )));
        }
    }
    for eq in floating_eqs {
        blocks.push(InteropBlock::Equation(convert_pages_equation_pub(
            eq, budget,
        )));
    }

    let last_block_idx = blocks.len().saturating_sub(1);
    for sh in &floating_shapes {
        let txt = sh.text.trim();
        if !txt.is_empty() {
            ext.floating_textboxes.push(InteropFloatingTextbox {
                x_pt: sh.x_pt,
                y_pt: sh.y_pt,
                width_pt: sh.width_pt,
                height_pt: sh.height_pt,
                text: txt.to_string(),
                fill_hex: sh.fill_color.map(|c| c.to_css_hex()),
                stroke_hex: sh.stroke_color.map(|c| c.to_css_hex()),
                after_block_idx: last_block_idx,
            });
        }
    }

    let max_cols = column_styles
        .values()
        .map(|cs| cs.columns.column_count() as u32)
        .max()
        .unwrap_or(1)
        .clamp(1, 12) as u8;

    let first_master = section_masters.first();
    let first_hdr = first_master
        .map(|m| triad_to_string(&m.first_page_header))
        .filter(|s| !s.is_empty());
    let even_hdr = first_master
        .map(|m| triad_to_string(&m.even_verso_header))
        .filter(|s| !s.is_empty());
    let first_ftr = first_master
        .map(|m| triad_to_string(&m.first_page_footer))
        .filter(|s| !s.is_empty());
    let even_ftr = first_master
        .map(|m| triad_to_string(&m.even_verso_footer))
        .filter(|s| !s.is_empty());

    let base_section = InteropSectionExt {
        block_idx: 0,
        page_width_pt: page_setup.page_width_pt,
        page_height_pt: page_setup.page_height_pt,
        margins_tblr_pt: [
            page_setup.top_margin_pt,
            page_setup.bottom_margin_pt,
            page_setup.left_margin_pt,
            page_setup.right_margin_pt,
        ],
        landscape: page_setup.page_width_pt > page_setup.page_height_pt,
        column_count: max_cols,
        title_page: first_master
            .map(|m| m.hide_on_first_page || first_hdr.is_some() || first_ftr.is_some())
            .unwrap_or(false),
        even_and_odd_headers: first_master
            .map(|m| m.different_left_right || even_hdr.is_some() || even_ftr.is_some())
            .unwrap_or(false),
        first_header_text: first_hdr,
        even_header_text: even_hdr,
        first_footer_text: first_ftr,
        even_footer_text: even_ftr,
    };
    if doc_sections.len() > 1
        || base_section.column_count > 1
        || base_section.landscape
        || base_section.title_page
        || base_section.even_and_odd_headers
    {
        ext.sections.push(base_section);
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

    let ir = InteropDocumentIr {
        title,
        language: "ko".to_string(),
        header_text: page_setup.header_text.clone(),
        footer_text: page_setup.footer_text.clone(),
        page_setup,
        blocks,
        footnotes: ir_footnotes,
    };

    Ok((ir, ext))
}

fn triad_to_string(triad: &HeaderFooterTriad) -> String {
    let mut parts: Vec<&str> = vec![
        triad.left.template.as_str(),
        triad.center.template.as_str(),
        triad.right.template.as_str(),
    ];
    while parts.last().is_some_and(|s| s.is_empty()) {
        parts.pop();
    }
    parts.join("\t").trim().to_string()
}

/// Materializes an [`InteropDocumentIr`] together with its [`InteropIrExtensions`] sidecar into a [`PagesDocument`].
#[doc(hidden)]
pub fn materialize_ir_with_extensions(
    ir: &InteropDocumentIr,
    ext: &InteropIrExtensions,
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    budget.validate()?;
    let mut setup = ir.page_setup.clone();
    if let Some(sec0) = ext.sections.first() {
        if sec0.page_width_pt >= 72.0 && sec0.page_height_pt >= 72.0 {
            setup.page_width_pt = sec0.page_width_pt;
            setup.page_height_pt = sec0.page_height_pt;
            setup.top_margin_pt = sec0.margins_tblr_pt[0];
            setup.bottom_margin_pt = sec0.margins_tblr_pt[1];
            setup.left_margin_pt = sec0.margins_tblr_pt[2];
            setup.right_margin_pt = sec0.margins_tblr_pt[3];
        }
    }

    let mut doc = PagesDocument::new_with_setup("", setup)?;
    if !ir.header_text.is_empty() || !ir.footer_text.is_empty() {
        let _ = doc.set_header_footer(&ir.header_text, &ir.footer_text);
    }

    if let Some(sec0) = ext.sections.first() {
        if sec0.title_page || sec0.even_and_odd_headers {
            let sec_id = doc
                .sections()
                .ok()
                .and_then(|s| s.first().map(|x| x.section_id))
                .unwrap_or(ObjectId(4));
            let mut master = SectionMasterSet {
                section_id: sec_id,
                hide_on_first_page: sec0.title_page,
                different_left_right: sec0.even_and_odd_headers,
                ..SectionMasterSet::default()
            };
            if !ir.header_text.is_empty() {
                master.odd_recto_header =
                    HeaderFooterTriad::from_three_strings("", &ir.header_text, "");
            }
            if !ir.footer_text.is_empty() {
                master.odd_recto_footer =
                    HeaderFooterTriad::from_three_strings("", &ir.footer_text, "");
            }
            if let Some(ref fh) = sec0.first_header_text {
                master.first_page_header = HeaderFooterTriad::from_three_strings("", fh, "");
            }
            if let Some(ref eh) = sec0.even_header_text {
                master.even_verso_header = HeaderFooterTriad::from_three_strings("", eh, "");
            }
            if let Some(ref ff) = sec0.first_footer_text {
                master.first_page_footer = HeaderFooterTriad::from_three_strings("", ff, "");
            }
            if let Some(ref ef) = sec0.even_footer_text {
                master.even_verso_footer = HeaderFooterTriad::from_three_strings("", ef, "");
            }
            let _ = doc.upsert_section_master(&master);
        }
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

    let quote_style_id = doc.allocate_object_id()?;
    let quote_obj = build_paragraph_style_rich(
        quote_style_id,
        doc.stylesheet_id,
        "Blockquote",
        "paragraphstyle-blockquote",
        Some(ObjectId(101)),
        false,
        TextAlignment::Natural,
        false,
        false,
        true,
        0.0,
        24.0,
        6.0,
        6.0,
        11.0,
        false,
        true,
        None,
        Some(RgbaColor {
            r: 71,
            g: 85,
            b: 105,
            a: 255,
        }),
        None,
    );
    doc.upsert_stylesheet_style(quote_obj)?;

    let mut comment_id_to_highlight: BTreeMap<u32, ObjectId> = BTreeMap::new();
    for cm in &ext.comments {
        let hl_id = doc.allocate_object_id()?;
        let cm_id = doc.allocate_object_id()?;
        let au_id = if !cm.author.trim().is_empty() {
            Some(doc.allocate_object_id()?)
        } else {
            None
        };
        let mut objs = build_comment_objects(
            hl_id,
            cm_id,
            au_id,
            if cm.author.trim().is_empty() {
                None
            } else {
                Some(cm.author.as_str())
            },
            &cm.text,
        );
        if cm.resolved {
            for o in &mut objs {
                if o.id == cm_id {
                    if let Some(m) = o.primary_message_mut() {
                        m.set_bool(10, true);
                    }
                }
            }
        }
        doc.upsert_document_objects(objs)?;
        comment_id_to_highlight.insert(cm.id, hl_id);
    }

    let mut fn_text_map: BTreeMap<u32, String> = BTreeMap::new();
    for f in &ir.footnotes {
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
    snap.comment_runs.clear();
    snap.insertion_runs.clear();
    snap.deletion_runs.clear();
    snap.para_data.clear();

    if let Some(sec0) = ext.sections.first() {
        if sec0.column_count > 1 {
            let col_id = doc.create_column_style(
                "SectionColumns",
                false,
                &ColumnLayoutSpec::equal(sec0.column_count as u32, 24.0),
                false,
            )?;
            snap.column_runs = vec![StyleRun {
                utf16_index: 0,
                style_id: Some(col_id),
            }];
        }
    }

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

    for (block_idx, block) in ir.blocks.iter().enumerate() {
        let be = ext.block_ext.get(&block_idx);
        if let Some(be) = be {
            match be.break_before {
                InteropBreakKind::SectionBreakNextPage
                | InteropBreakKind::SectionBreakContinuous => {
                    if !first_block {
                        snap.text.push('\n');
                        u16_pos += 1;
                    } else {
                        first_block = false;
                    }
                    snap.text.push(SECTION_BREAK_CHAR);
                    u16_pos += 1;
                    let sk = if be.break_before == InteropBreakKind::SectionBreakContinuous {
                        SectionStartKind::ContinuousSamePage
                    } else {
                        SectionStartKind::NextPage
                    };
                    let sec_id = doc.create_section(&format!("Section {}", block_idx + 1), sk)?;
                    snap.section_runs.push(StyleRun {
                        utf16_index: u16_pos + 1,
                        style_id: Some(sec_id),
                    });
                }
                InteropBreakKind::PageBreak => {
                    if !first_block {
                        snap.text.push('\n');
                        u16_pos += 1;
                    } else {
                        first_block = false;
                    }
                    snap.text.push('\u{000C}');
                    u16_pos += 1;
                }
                InteropBreakKind::None | InteropBreakKind::ColumnBreak => {}
            }
        }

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
                append_spans_with_ext(
                    &mut doc,
                    &mut snap,
                    &mut u16_pos,
                    block_idx,
                    spans,
                    ext,
                    &comment_id_to_highlight,
                    &fn_text_map,
                )?;
            }
            InteropBlock::Paragraph { alignment, spans } => {
                push_newline(&mut snap.text, &mut u16_pos, &mut first_block);
                let sid = if be.is_some_and(|b| b.is_blockquote || b.is_callout) {
                    quote_style_id
                } else if *alignment == TextAlignment::Natural {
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
                append_spans_with_ext(
                    &mut doc,
                    &mut snap,
                    &mut u16_pos,
                    block_idx,
                    spans,
                    ext,
                    &comment_id_to_highlight,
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
                append_spans_with_ext(
                    &mut doc,
                    &mut snap,
                    &mut u16_pos,
                    block_idx,
                    spans,
                    ext,
                    &comment_id_to_highlight,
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
                    let avail = (ir.page_setup.page_width_pt
                        - ir.page_setup.left_margin_pt
                        - ir.page_setup.right_margin_pt)
                        .max(120.0);
                    vec![avail / (itbl.cols.max(1) as f32); itbl.cols as usize]
                };

                let mut cells_map = BTreeMap::new();
                let mut tbl_ext = TableRichMetadata::default();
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
                                tbl_ext.formulas.insert((ri as u32, ci as u32), norm);
                            }
                        }
                        if !matches!(tc.value.to_calc_value(), CalcValue::Empty) {
                            tbl_ext
                                .typed_values
                                .insert((ri as u32, ci as u32), tc.value.to_calc_value());
                        }
                        if let Some(ce) = ext.cell_ext.get(&(block_idx, ri as u32, ci as u32)) {
                            let rs = TableRichCellStyle {
                                vert_align: match ce.v_align {
                                    InteropCellVAlign::Top => BncVertAlign::Top,
                                    InteropCellVAlign::Center => BncVertAlign::Middle,
                                    InteropCellVAlign::Bottom => BncVertAlign::Bottom,
                                },
                                italic: ce.italic,
                                bg_rgba: ce.bg_hex.as_deref().and_then(parse_css_hex_to_rgba_u32),
                                fg_rgba: ce.fg_hex.as_deref().and_then(parse_css_hex_to_rgba_u32),
                            };
                            tbl_ext.rich_styles.insert((ri as u32, ci as u32), rs);
                            if let Some(b_rgba) =
                                ce.border_hex.as_deref().and_then(parse_css_hex_to_rgba_u32)
                            {
                                let stroke = BorderStroke {
                                    rgba: b_rgba,
                                    width_pt: ce.border_width_pt.unwrap_or(0.75).max(0.25),
                                    style: BorderLineStyle::Solid,
                                };
                                tbl_ext.borders.insert(
                                    (ri as u32, ci as u32),
                                    CellBorderBox {
                                        top: Some(stroke),
                                        right: Some(stroke),
                                        bottom: Some(stroke),
                                        left: Some(stroke),
                                    },
                                );
                            }
                        }
                        cells_map.insert((ri as u32, ci as u32), tc);
                    }
                }

                let ptbl = PagesTable {
                    attachment_id: att_id,
                    table_info_id: info_id,
                    table_model_id: model_id,
                    tile_id,
                    string_table_id: str_id,
                    anchor_utf16: u16_pos,
                    name: if itbl.name.is_empty() {
                        "Table 1".to_string()
                    } else {
                        itbl.name.clone()
                    },
                    rows: itbl.rows,
                    cols: itbl.cols,
                    header_rows: itbl.header_rows.min(itbl.rows),
                    repeat_header_rows: true,
                    col_widths_pt: col_widths,
                    default_row_height_pt: 22.0,
                    cells: cells_map,
                    ext: tbl_ext,
                };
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

    for (z_idx, tb) in ext.floating_textboxes.iter().enumerate() {
        let shape_id = doc.allocate_object_id()?;
        let storage_id = doc.allocate_object_id()?;
        let style_id = doc.allocate_object_id()?;
        let shape = FloatingShape {
            shape_id,
            storage_id,
            style_id: Some(style_id),
            anchor: ShapeAnchor::PageFloating { page_index: 0 },
            x_pt: tb.x_pt,
            y_pt: tb.y_pt,
            width_pt: tb.width_pt.max(36.0),
            height_pt: tb.height_pt.max(24.0),
            fill_color: tb.fill_hex.as_deref().and_then(parse_css_hex_to_rgba_color),
            stroke_color: tb
                .stroke_hex
                .as_deref()
                .and_then(parse_css_hex_to_rgba_color),
            stroke_width_pt: if tb.stroke_hex.is_some() { 1.0 } else { 0.0 },
            corner_radius_pt: 0.0,
            padding_pt: [8.0, 8.0, 8.0, 8.0],
            has_shadow: false,
            vertical_align: VerticalTextAlign::Top,
            internal_columns: ColumnLayoutSpec::single(),
            wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 8.0 },
            z_order: z_idx as u32,
            text: tb.text.clone(),
            para_runs: vec![StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(101)),
            }],
            char_runs: Vec::new(),
            bezier_path: None,
            tail_arrow: false,
        };
        let _ = doc.register_floating_shape(&shape);
    }

    let _ = doc.evaluate_all_tables(budget);
    Ok(doc)
}

#[allow(clippy::too_many_arguments)]
fn append_spans_with_ext(
    doc: &mut PagesDocument,
    snap: &mut pgx2_model::BodyStorageSnapshot,
    u16_pos: &mut u32,
    block_idx: usize,
    spans: &[InteropSpan],
    ext: &InteropIrExtensions,
    comment_id_to_highlight: &BTreeMap<u32, ObjectId>,
    fn_text_map: &BTreeMap<u32, String>,
) -> Result<(), InteropError> {
    for (span_idx, sp) in spans.iter().enumerate() {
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
        let sp_start = *u16_pos;
        let sp_len = sp.text.encode_utf16().count() as u32;
        let sp_end = sp_start + sp_len;
        let se = ext.span_ext.get(&(block_idx, span_idx));

        let has_style = sp.bold
            || sp.italic
            || sp.underline
            || sp.strikethru
            || sp.superscript
            || sp.subscript
            || sp.monospace
            || sp.font_size_pt.is_some()
            || sp.color_hex.is_some()
            || sp.link_url.is_some()
            || se.is_some_and(|e| e.font_family.is_some() || e.background_color_hex.is_some());

        if has_style {
            let cid = doc.allocate_object_id()?;
            let parsed_color = sp
                .color_hex
                .as_deref()
                .and_then(parse_css_hex_to_rgba_color)
                .or_else(|| {
                    if sp.link_url.is_some() {
                        Some(RgbaColor::ACCENT_BLUE)
                    } else {
                        None
                    }
                });
            let parsed_bg = se
                .and_then(|e| e.background_color_hex.as_deref())
                .and_then(parse_css_hex_to_rgba_color);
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
                    font_family: se.and_then(|e| e.font_family.clone()),
                    color: parsed_color,
                    background_color: parsed_bg,
                    ..CharacterStyleSummary::default()
                },
            );
            doc.upsert_stylesheet_style(cobj)?;
            snap.char_runs.push(StyleRun {
                utf16_index: sp_start,
                style_id: Some(cid),
            });
        } else {
            snap.char_runs.push(StyleRun {
                utf16_index: sp_start,
                style_id: None,
            });
        }

        if let Some(ref url) = sp.link_url {
            let lid = doc.allocate_object_id()?;
            let lobj = build_hyperlink_object(lid, url, sp_len);
            doc.upsert_document_objects(vec![lobj])?;
            if snap.smartfield_runs.is_empty() && sp_start > 0 {
                snap.smartfield_runs.push(StyleRun {
                    utf16_index: 0,
                    style_id: None,
                });
            }
            snap.smartfield_runs.push(StyleRun {
                utf16_index: sp_start,
                style_id: Some(lid),
            });
            snap.smartfield_runs.push(StyleRun {
                utf16_index: sp_end,
                style_id: None,
            });
        }

        if let Some(se) = se {
            if let Some(&first_cid) = se.comment_ids.first() {
                if let Some(&hl_id) = comment_id_to_highlight.get(&first_cid) {
                    if snap.comment_runs.is_empty() && sp_start > 0 {
                        snap.comment_runs.push(StyleRun {
                            utf16_index: 0,
                            style_id: None,
                        });
                    }
                    snap.comment_runs.push(StyleRun {
                        utf16_index: sp_start,
                        style_id: Some(hl_id),
                    });
                    snap.comment_runs.push(StyleRun {
                        utf16_index: sp_end,
                        style_id: None,
                    });
                }
            }
            if let Some(ref tc) = se.tracked_change {
                let chg_id = doc.allocate_object_id()?;
                let mut chg_msg = RawMessage::default();
                match tc {
                    InteropTrackedChange::Insertion { .. } => {
                        chg_msg.set_varint(1, 1);
                        let obj =
                            ArchiveObject::new_single(chg_id, MSG_CHANGE, vec![1, 0, 5], chg_msg);
                        doc.upsert_document_objects(vec![obj])?;
                        if snap.insertion_runs.is_empty() && sp_start > 0 {
                            snap.insertion_runs.push(StyleRun {
                                utf16_index: 0,
                                style_id: None,
                            });
                        }
                        snap.insertion_runs.push(StyleRun {
                            utf16_index: sp_start,
                            style_id: Some(chg_id),
                        });
                        snap.insertion_runs.push(StyleRun {
                            utf16_index: sp_end,
                            style_id: None,
                        });
                    }
                    InteropTrackedChange::Deletion { .. } => {
                        chg_msg.set_varint(1, 2);
                        let obj =
                            ArchiveObject::new_single(chg_id, MSG_CHANGE, vec![1, 0, 5], chg_msg);
                        doc.upsert_document_objects(vec![obj])?;
                        if snap.deletion_runs.is_empty() && sp_start > 0 {
                            snap.deletion_runs.push(StyleRun {
                                utf16_index: 0,
                                style_id: None,
                            });
                        }
                        snap.deletion_runs.push(StyleRun {
                            utf16_index: sp_start,
                            style_id: Some(chg_id),
                        });
                        snap.deletion_runs.push(StyleRun {
                            utf16_index: sp_end,
                            style_id: None,
                        });
                    }
                }
            }
        }

        snap.text.push_str(&sp.text);
        *u16_pos = sp_end;
    }
    snap.char_runs.push(StyleRun {
        utf16_index: *u16_pos,
        style_id: None,
    });
    Ok(())
}
