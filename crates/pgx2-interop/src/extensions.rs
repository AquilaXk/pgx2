#![forbid(unsafe_code)]

//! Additive `#[non_exhaustive]` sidecar IR (`InteropIrExtensions`) preserving rich formatting,
//! comments, tracked changes, multi-section layout, floating textboxes, and per-cell styling
//! across DOCX, RTF, Markdown, HTML5, and EPUB 3.3 without breaking 1.x frozen IR structs.

use crate::ir::{
    convert_pages_chart_pub, convert_pages_equation_pub, convert_pages_table_pub,
    extract_inline_image_pub, infer_heading_level_pub, InteropBlock, InteropDocumentIr,
    InteropEquation, InteropFootnote, InteropImage, InteropSpan, InteropTable,
};
use crate::xml_pull::InteropError;
use pgx2_calc::CalcValue;
use pgx2_contracts::SecurityBudget;
use pgx2_model::{
    build_character_style_object, build_comment_objects, build_footnote_objects,
    build_hyperlink_object, build_inline_image_objects, build_paragraph_style_full,
    build_paragraph_style_rich, encode_equation_archive_objects, encode_table_archive_objects,
    paired_object_spans, BodyStorageSnapshot, CharacterStyleSummary, ColumnLayoutSpec,
    CommentScope, FloatingShape, FootnoteEntry, HeaderFooterTriad, InlineImage, ListKind,
    PageSetup, PagesChart, PagesDocument, PagesEquation, PagesTable, ParaDataEntry,
    ParagraphStyleSummary, RgbaColor, SectionMasterSet, SectionStartKind, ShapeAnchor, StyleRun,
    TableCell, TableRichCellStyle, TableRichMetadata, TextAlignment, TextWrapMode,
    VerticalTextAlign, MSG_CHANGE, OBJECT_REPLACEMENT_CHAR, SECTION_BREAK_CHAR,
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
    format!(
        "#{:02X}{:02X}{:02X}",
        (rgba >> 24) & 0xFF,
        (rgba >> 16) & 0xFF,
        (rgba >> 8) & 0xFF
    )
}

pub(crate) fn parse_css_hex_to_rgba_u32(hex: &str) -> Option<u32> {
    let trimmed = hex.trim();
    let h = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !h.is_ascii() {
        return None;
    }
    let (r, g, b) = match h.len() {
        6 => (
            u8::from_str_radix(&h[0..2], 16).ok()? as u32,
            u8::from_str_radix(&h[2..4], 16).ok()? as u32,
            u8::from_str_radix(&h[4..6], 16).ok()? as u32,
        ),
        3 => {
            let expand = |s: &str| u8::from_str_radix(s, 16).ok().map(|v| (v as u32) * 17);
            (expand(&h[0..1])?, expand(&h[1..2])?, expand(&h[2..3])?)
        }
        _ => return None,
    };
    Some((r << 24) | (g << 16) | (b << 8) | 0xFF)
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
                if let Some(st) = bx.top.or(bx.bottom).or(bx.left).or(bx.right) {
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

fn partition_anchored<T>(
    items: &[T],
    anchor_of: impl Fn(&T) -> ShapeAnchor,
) -> (BTreeMap<u32, &T>, Vec<&T>) {
    let mut anchored = BTreeMap::new();
    let mut floating = Vec::new();
    for item in items {
        match anchor_of(item) {
            ShapeAnchor::TextAnchored { anchor_utf16, .. } => {
                anchored.insert(anchor_utf16, item);
            }
            ShapeAnchor::PageFloating { .. } => floating.push(item),
        }
    }
    (anchored, floating)
}

fn latest_run_style(runs: &[StyleRun], pos: u32, require_some: bool) -> Option<ObjectId> {
    runs.iter()
        .rev()
        .find(|r| r.utf16_index <= pos && (!require_some || r.style_id.is_some()))
        .and_then(|r| r.style_id)
}

fn span_style_matches(a: &InteropSpan, b: &InteropSpan) -> bool {
    a.footnote_id.is_none()
        && (
            a.bold,
            a.italic,
            a.underline,
            a.strikethru,
            a.superscript,
            a.subscript,
            a.monospace,
            a.font_size_pt,
        ) == (
            b.bold,
            b.italic,
            b.underline,
            b.strikethru,
            b.superscript,
            b.subscript,
            b.monospace,
            b.font_size_pt,
        )
        && a.color_hex == b.color_hex
        && a.link_url == b.link_url
}

fn span_ext_is_nonempty(se: &InteropSpanExt) -> bool {
    se.font_family.is_some()
        || se.background_color_hex.is_some()
        || se.tracking_em.is_some()
        || se.capitalization != InteropCapitalization::None
        || !se.comment_ids.is_empty()
        || se.tracked_change.is_some()
}

fn collect_body_comments(
    doc: &mut PagesDocument,
    ext: &mut InteropIrExtensions,
) -> Vec<(u32, u32, u32)> {
    let comments = doc.comments().unwrap_or_default();
    let mut ranges = Vec::new();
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
        ranges.push((cm.utf16_start, cm.utf16_end, cid));
    }
    ranges
}

fn build_section_ext(
    page_setup: &PageSetup,
    column_styles: &BTreeMap<ObjectId, pgx2_model::ColumnStyleSummary>,
    section_masters: &[SectionMasterSet],
) -> InteropSectionExt {
    let max_cols = column_styles
        .values()
        .map(|cs| cs.columns.column_count() as u32)
        .max()
        .unwrap_or(1)
        .clamp(1, 12) as u8;
    let m0 = section_masters.first();
    let non_empty = |f: fn(&SectionMasterSet) -> &HeaderFooterTriad| {
        m0.map(|m| triad_to_string(f(m))).filter(|s| !s.is_empty())
    };
    let first_hdr = non_empty(|m| &m.first_page_header);
    let even_hdr = non_empty(|m| &m.even_verso_header);
    let first_ftr = non_empty(|m| &m.first_page_footer);
    let even_ftr = non_empty(|m| &m.even_verso_footer);

    InteropSectionExt {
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
        title_page: m0
            .is_some_and(|m| m.hide_on_first_page || first_hdr.is_some() || first_ftr.is_some()),
        even_and_odd_headers: m0
            .is_some_and(|m| m.different_left_right || even_hdr.is_some() || even_ftr.is_some()),
        first_header_text: first_hdr,
        even_header_text: even_hdr,
        first_footer_text: first_ftr,
        even_footer_text: even_ftr,
    }
}

struct ExtAnchorMaps<'a> {
    fn_by_u16: BTreeMap<u32, &'a FootnoteEntry>,
    tbl_by_u16: BTreeMap<u32, &'a PagesTable>,
    chart_by_u16: BTreeMap<u32, &'a PagesChart>,
    floating_charts: Vec<&'a PagesChart>,
    eq_by_u16: BTreeMap<u32, &'a PagesEquation>,
    floating_eqs: Vec<&'a PagesEquation>,
    img_by_u16: BTreeMap<u32, &'a InlineImage>,
    emitted_tables: Vec<u32>,
    emitted_charts: Vec<u32>,
    emitted_eqs: Vec<u32>,
}

impl<'a> ExtAnchorMaps<'a> {
    fn build(
        footnotes: &'a [FootnoteEntry],
        tables: &'a [PagesTable],
        charts: &'a [PagesChart],
        equations: &'a [PagesEquation],
        inline_imgs: &'a [InlineImage],
    ) -> Self {
        let (chart_by_u16, floating_charts) = partition_anchored(charts, |c| c.anchor);
        let (eq_by_u16, floating_eqs) = partition_anchored(equations, |e| e.anchor);
        Self {
            fn_by_u16: footnotes.iter().map(|f| (f.anchor_utf16, f)).collect(),
            tbl_by_u16: tables.iter().map(|t| (t.anchor_utf16, t)).collect(),
            chart_by_u16,
            floating_charts,
            eq_by_u16,
            floating_eqs,
            img_by_u16: inline_imgs.iter().map(|im| (im.anchor_utf16, im)).collect(),
            emitted_tables: Vec::new(),
            emitted_charts: Vec::new(),
            emitted_eqs: Vec::new(),
        }
    }

    fn try_emit_standalone(
        &mut self,
        att_pos: u32,
        doc: &PagesDocument,
        budget: &SecurityBudget,
        blocks: &mut Vec<InteropBlock>,
        ext: &mut InteropIrExtensions,
        pending_break: &mut InteropBreakKind,
    ) -> bool {
        if let Some(&tbl) = self.tbl_by_u16.get(&att_pos) {
            let bidx = blocks.len();
            blocks.push(InteropBlock::Table(convert_pages_table_pub(tbl)));
            collect_table_cell_ext(bidx, tbl, ext);
            if *pending_break != InteropBreakKind::None {
                ext.block_ext.entry(bidx).or_default().break_before = *pending_break;
                *pending_break = InteropBreakKind::None;
            }
            self.emitted_tables.push(att_pos);
            return true;
        }
        if let Some(&ch) = self.chart_by_u16.get(&att_pos) {
            blocks.push(InteropBlock::Chart(convert_pages_chart_pub(ch, budget)));
            self.emitted_charts.push(att_pos);
            return true;
        }
        if let Some(&eq) = self.eq_by_u16.get(&att_pos) {
            blocks.push(InteropBlock::Equation(convert_pages_equation_pub(
                eq, budget,
            )));
            self.emitted_eqs.push(att_pos);
            return true;
        }
        if let Some(&im) = self.img_by_u16.get(&att_pos) {
            if let Some(ir_im) = extract_inline_image_pub(doc, im) {
                blocks.push(InteropBlock::Image(ir_im));
                return true;
            }
        }
        false
    }

    fn emit_unplaced(
        &self,
        tables: &[PagesTable],
        budget: &SecurityBudget,
        blocks: &mut Vec<InteropBlock>,
        ext: &mut InteropIrExtensions,
    ) {
        for tbl in tables {
            if !self.emitted_tables.contains(&tbl.anchor_utf16) {
                let bidx = blocks.len();
                blocks.push(InteropBlock::Table(convert_pages_table_pub(tbl)));
                collect_table_cell_ext(bidx, tbl, ext);
            }
        }
        for (&pos, &ch) in &self.chart_by_u16 {
            if !self.emitted_charts.contains(&pos) {
                blocks.push(InteropBlock::Chart(convert_pages_chart_pub(ch, budget)));
            }
        }
        for &ch in &self.floating_charts {
            blocks.push(InteropBlock::Chart(convert_pages_chart_pub(ch, budget)));
        }
        for (&pos, &eq) in &self.eq_by_u16 {
            if !self.emitted_eqs.contains(&pos) {
                blocks.push(InteropBlock::Equation(convert_pages_equation_pub(
                    eq, budget,
                )));
            }
        }
        for &eq in &self.floating_eqs {
            blocks.push(InteropBlock::Equation(convert_pages_equation_pub(
                eq, budget,
            )));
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
    let pmap: BTreeMap<ObjectId, ParagraphStyleSummary> = doc
        .paragraph_styles()?
        .into_iter()
        .map(|s| (s.id, s))
        .collect();
    let char_styles = doc.character_styles()?;
    let list_styles = doc.list_styles()?;
    let hyperlinks = doc.hyperlinks()?;
    let footnotes = doc.footnotes()?;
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
    let comment_ranges = collect_body_comments(doc, &mut ext);

    let total_u16 = snap.text.encode_utf16().count() as u32;
    let ins_ranges: Vec<(u32, u32)> = paired_object_spans(&snap.insertion_runs, total_u16)
        .into_iter()
        .map(|(s, e, _)| (s, e))
        .collect();
    let del_ranges: Vec<(u32, u32)> = paired_object_spans(&snap.deletion_runs, total_u16)
        .into_iter()
        .map(|(s, e, _)| (s, e))
        .collect();

    let mut anchors =
        ExtAnchorMaps::build(&footnotes, &eval_tables, &charts, &equations, &inline_imgs);
    let mut blocks: Vec<InteropBlock> = Vec::new();
    let mut first_heading_title: Option<String> = None;
    let mut pending_break = InteropBreakKind::None;
    let mut u16_cursor = 0u32;

    for raw_para in snap.text.split('\n') {
        let para_end_u16 = u16_cursor + raw_para.encode_utf16().count() as u32;
        let has_section_break = raw_para.contains(SECTION_BREAK_CHAR);
        let has_page_break = raw_para.contains('\u{000C}');
        let trimmed =
            raw_para.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\u{0005}' | '\u{0004}'));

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
            if anchors.try_emit_standalone(
                att_pos,
                doc,
                budget,
                &mut blocks,
                &mut ext,
                &mut pending_break,
            ) {
                u16_cursor = para_end_u16 + 1;
                continue;
            }
        }

        let active_para =
            latest_run_style(&snap.para_runs, u16_cursor, true).and_then(|id| pmap.get(&id));
        let active_list = latest_run_style(&snap.list_runs, u16_cursor, false)
            .and_then(|id| list_styles.get(&id).copied())
            .unwrap_or(ListKind::None);
        let list_level = snap
            .para_data
            .iter()
            .rev()
            .find(|d| d.utf16_index <= u16_cursor)
            .map_or(0, |d| (d.first as u8).min(8));

        let (spans, span_exts, pending_inline_blocks) = collect_paragraph_spans_with_ext(
            raw_para,
            u16_cursor,
            &snap,
            &char_styles,
            &hyperlinks,
            &comment_ranges,
            &ins_ranges,
            &del_ranges,
            &mut anchors,
            budget,
        );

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
            record_block_ext(block_idx, active_para, &mut pending_break, &mut ext);
            push_paragraph_or_list_block(
                active_list,
                list_level,
                active_para,
                spans,
                &mut first_heading_title,
                &mut blocks,
            );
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

    anchors.emit_unplaced(&eval_tables, budget, &mut blocks, &mut ext);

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

    let base_section = build_section_ext(&page_setup, &column_styles, &section_masters);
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

type InlineBlocks<'a> = Vec<(InteropBlock, Option<&'a PagesTable>)>;

#[allow(clippy::too_many_arguments)]
fn collect_paragraph_spans_with_ext<'a>(
    raw_para: &str,
    start_u16: u32,
    snap: &BodyStorageSnapshot,
    char_styles: &BTreeMap<ObjectId, CharacterStyleSummary>,
    hyperlinks: &[pgx2_model::HyperlinkSpan],
    comment_ranges: &[(u32, u32, u32)],
    ins_ranges: &[(u32, u32)],
    del_ranges: &[(u32, u32)],
    anchors: &mut ExtAnchorMaps<'a>,
    budget: &SecurityBudget,
) -> (
    Vec<InteropSpan>,
    Vec<Option<InteropSpanExt>>,
    InlineBlocks<'a>,
) {
    let mut spans: Vec<InteropSpan> = Vec::new();
    let mut span_exts: Vec<Option<InteropSpanExt>> = Vec::new();
    let mut inline_blocks: InlineBlocks<'a> = Vec::new();
    let mut pos_u16 = start_u16;

    for ch in raw_para.chars() {
        let cw = ch.len_utf16() as u32;
        if matches!(ch, '\u{0005}' | '\u{0004}' | '\u{000C}') {
            pos_u16 += cw;
            continue;
        }
        if ch == OBJECT_REPLACEMENT_CHAR {
            if let Some(&fn_ent) = anchors.fn_by_u16.get(&pos_u16) {
                spans.push(InteropSpan {
                    footnote_id: Some(fn_ent.number),
                    ..InteropSpan::default()
                });
                span_exts.push(None);
            } else if let Some(&eq) = anchors.eq_by_u16.get(&pos_u16) {
                anchors.emitted_eqs.push(pos_u16);
                inline_blocks.push((
                    InteropBlock::Equation(convert_pages_equation_pub(eq, budget)),
                    None,
                ));
            } else if let Some(&tbl) = anchors.tbl_by_u16.get(&pos_u16) {
                anchors.emitted_tables.push(pos_u16);
                inline_blocks.push((InteropBlock::Table(convert_pages_table_pub(tbl)), Some(tbl)));
            } else if let Some(&cht) = anchors.chart_by_u16.get(&pos_u16) {
                anchors.emitted_charts.push(pos_u16);
                inline_blocks.push((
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
        let cs = snap
            .char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= pos_u16)
            .and_then(|r| r.style_id)
            .and_then(|id| char_styles.get(&id));

        let tracked_change = if del_ranges.iter().any(|&(s, e)| pos_u16 >= s && pos_u16 < e) {
            Some(InteropTrackedChange::Deletion {
                author: "Author".to_string(),
                date_iso: None,
            })
        } else if ins_ranges.iter().any(|&(s, e)| pos_u16 >= s && pos_u16 < e) {
            Some(InteropTrackedChange::Insertion {
                author: "Author".to_string(),
                date_iso: None,
            })
        } else {
            None
        };
        let comment_ids: Vec<u32> = comment_ranges
            .iter()
            .filter(|&&(s, e, _)| pos_u16 >= s && pos_u16 < e)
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
        let cur_ext_opt = span_ext_is_nonempty(&cur_ext).then_some(cur_ext);

        let next_span = InteropSpan {
            text: String::new(),
            bold: cs.is_some_and(|c| c.bold),
            italic: cs.is_some_and(|c| c.italic),
            underline: cs.is_some_and(|c| c.underline),
            strikethru: cs.is_some_and(|c| c.strikethru),
            superscript: cs.is_some_and(|c| c.superscript),
            subscript: cs.is_some_and(|c| c.subscript),
            monospace: cs.is_some_and(|c| c.monospace),
            font_size_pt: cs.and_then(|c| c.font_size_pt),
            color_hex: cs.and_then(|c| c.color.map(|rc| rc.to_css_hex())),
            link_url,
            footnote_id: None,
        };

        let norm_ch = if ch == '\u{00A0}' { ' ' } else { ch };
        let mergeable = spans
            .last()
            .zip(span_exts.last())
            .is_some_and(|(prev, prev_ext)| {
                span_style_matches(prev, &next_span) && *prev_ext == cur_ext_opt
            });
        if mergeable {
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

    (spans, span_exts, inline_blocks)
}

fn record_block_ext(
    block_idx: usize,
    active_para: Option<&ParagraphStyleSummary>,
    pending_break: &mut InteropBreakKind,
    ext: &mut InteropIrExtensions,
) {
    let mut be = InteropBlockExt::default();
    if *pending_break != InteropBreakKind::None {
        be.break_before = *pending_break;
        *pending_break = InteropBreakKind::None;
    } else if active_para.is_some_and(|p| p.page_break_before) {
        be.break_before = InteropBreakKind::PageBreak;
    }
    if let Some(p) = active_para {
        be.is_callout = p.is_callout;
        if p.name.to_ascii_lowercase().contains("quote")
            || p.identifier.to_ascii_lowercase().contains("quote")
        {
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
}

fn push_paragraph_or_list_block(
    active_list: ListKind,
    list_level: u8,
    active_para: Option<&ParagraphStyleSummary>,
    spans: Vec<InteropSpan>,
    first_heading_title: &mut Option<String>,
    blocks: &mut Vec<InteropBlock>,
) {
    match active_list {
        ListKind::Bullet | ListKind::Numbered => blocks.push(InteropBlock::ListItem {
            ordered: active_list == ListKind::Numbered,
            level: list_level,
            spans,
        }),
        ListKind::None => {
            if let Some(lv) = active_para.and_then(infer_heading_level_pub) {
                if first_heading_title.is_none() {
                    let plain_h: String = spans.iter().map(|s| s.text.as_str()).collect();
                    let t = plain_h.trim();
                    if !t.is_empty() {
                        *first_heading_title = Some(t.to_string());
                    }
                }
                blocks.push(InteropBlock::Heading { level: lv, spans });
            } else {
                let alignment = active_para
                    .map(|p| p.alignment)
                    .unwrap_or(TextAlignment::Natural);
                blocks.push(InteropBlock::Paragraph { alignment, spans });
            }
        }
    }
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

fn push_interval_run(runs: &mut Vec<StyleRun>, start: u32, end: u32, id: ObjectId) {
    if runs.is_empty() && start > 0 {
        runs.push(StyleRun {
            utf16_index: 0,
            style_id: None,
        });
    }
    runs.push(StyleRun {
        utf16_index: start,
        style_id: Some(id),
    });
    runs.push(StyleRun {
        utf16_index: end,
        style_id: None,
    });
}

struct PagesMaterializer<'a> {
    doc: PagesDocument,
    snap: BodyStorageSnapshot,
    u16_pos: u32,
    first_block: bool,
    heading_styles: BTreeMap<u8, ObjectId>,
    quote_style_id: ObjectId,
    comment_id_to_highlight: BTreeMap<u32, ObjectId>,
    fn_text_map: BTreeMap<u32, String>,
    ir: &'a InteropDocumentIr,
    ext: &'a InteropIrExtensions,
    budget: &'a SecurityBudget,
}

impl<'a> PagesMaterializer<'a> {
    fn new(
        ir: &'a InteropDocumentIr,
        ext: &'a InteropIrExtensions,
        budget: &'a SecurityBudget,
    ) -> Result<Self, InteropError> {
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
        apply_section_master_ext(&mut doc, ir, ext);

        let mut heading_styles = BTreeMap::from([(1u8, ObjectId(102)), (2u8, ObjectId(103))]);
        for (lv, sz) in [(3u8, 14.0f32), (4, 13.0), (5, 12.0), (6, 11.0)] {
            let sid = doc.allocate_object_id()?;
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

        let comment_id_to_highlight = register_ext_comments(&mut doc, ext)?;
        let fn_text_map: BTreeMap<u32, String> = ir
            .footnotes
            .iter()
            .map(|f| (f.number, f.text.clone()))
            .collect();

        let mut snap = doc.read_body_snapshot()?;
        clear_body_snapshot(&mut snap);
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

        Ok(Self {
            doc,
            snap,
            u16_pos: 0,
            first_block: true,
            heading_styles,
            quote_style_id,
            comment_id_to_highlight,
            fn_text_map,
            ir,
            ext,
            budget,
        })
    }

    fn advance_block_newline(&mut self) {
        if self.first_block {
            self.first_block = false;
        } else {
            self.snap.text.push('\n');
            self.u16_pos += 1;
        }
    }

    fn begin_block_runs(&mut self, para_style: ObjectId, list_style: Option<ObjectId>) {
        self.advance_block_newline();
        self.snap.para_runs.push(StyleRun {
            utf16_index: self.u16_pos,
            style_id: Some(para_style),
        });
        self.snap.list_runs.push(StyleRun {
            utf16_index: self.u16_pos,
            style_id: list_style,
        });
    }

    fn push_attachment_placeholder(&mut self, att_id: ObjectId) {
        self.snap.attachment_runs.push(StyleRun {
            utf16_index: self.u16_pos,
            style_id: Some(att_id),
        });
        self.snap.text.push(OBJECT_REPLACEMENT_CHAR);
        self.u16_pos += 1;
    }

    fn emit_break_before(
        &mut self,
        break_kind: InteropBreakKind,
        block_idx: usize,
    ) -> Result<(), InteropError> {
        match break_kind {
            InteropBreakKind::SectionBreakNextPage | InteropBreakKind::SectionBreakContinuous => {
                self.advance_block_newline();
                self.snap.text.push(SECTION_BREAK_CHAR);
                self.u16_pos += 1;
                let sk = if break_kind == InteropBreakKind::SectionBreakContinuous {
                    SectionStartKind::ContinuousSamePage
                } else {
                    SectionStartKind::NextPage
                };
                let sec_id = self
                    .doc
                    .create_section(&format!("Section {}", block_idx + 1), sk)?;
                self.snap.section_runs.push(StyleRun {
                    utf16_index: self.u16_pos + 1,
                    style_id: Some(sec_id),
                });
            }
            InteropBreakKind::PageBreak => {
                self.advance_block_newline();
                self.snap.text.push('\u{000C}');
                self.u16_pos += 1;
            }
            InteropBreakKind::None | InteropBreakKind::ColumnBreak => {}
        }
        Ok(())
    }

    fn emit_table(&mut self, block_idx: usize, itbl: &InteropTable) -> Result<(), InteropError> {
        if itbl.rows == 0 || itbl.cols == 0 {
            return Ok(());
        }
        self.budget.check_table_cells(itbl.rows, itbl.cols)?;
        self.begin_block_runs(ObjectId(101), None);

        let att_id = self.doc.allocate_object_id()?;
        let info_id = self.doc.allocate_object_id()?;
        let model_id = self.doc.allocate_object_id()?;
        let tile_id = self.doc.allocate_object_id()?;
        let str_id = self.doc.allocate_object_id()?;

        let col_widths = if itbl.col_widths_pt.len() == itbl.cols as usize {
            itbl.col_widths_pt.clone()
        } else {
            let avail = (self.ir.page_setup.page_width_pt
                - self.ir.page_setup.left_margin_pt
                - self.ir.page_setup.right_margin_pt)
                .max(120.0);
            vec![avail / (itbl.cols.max(1) as f32); itbl.cols as usize]
        };

        let mut cells_map = BTreeMap::new();
        let mut tbl_ext = TableRichMetadata::default();
        for (ri, row_vec) in itbl.cells.iter().enumerate() {
            for (ci, icell) in row_vec.iter().enumerate() {
                let (r, c) = (ri as u32, ci as u32);
                if r >= itbl.rows || c >= itbl.cols {
                    continue;
                }
                let mut tc = if let Some(num) = icell.number {
                    TableCell::number(num)
                } else if !icell.text.is_empty() {
                    icell
                        .text
                        .trim()
                        .parse::<f64>()
                        .map(TableCell::number)
                        .unwrap_or_else(|_| TableCell::text(&icell.text))
                } else {
                    TableCell::default()
                };
                tc.align = icell.align;
                tc.row_span = icell.row_span.max(1);
                tc.col_span = icell.col_span.max(1);
                tc.bold = icell.bold;
                tc.shaded = icell.shaded;
                if let Some(f_str) = icell
                    .formula
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let norm = if f_str.starts_with('=') {
                        f_str.to_string()
                    } else {
                        format!("={}", f_str)
                    };
                    tbl_ext.formulas.insert((r, c), norm);
                }
                let calc_v = tc.value.to_calc_value();
                if !matches!(calc_v, CalcValue::Empty) {
                    tbl_ext.typed_values.insert((r, c), calc_v);
                }
                if let Some(ce) = self.ext.cell_ext.get(&(block_idx, r, c)) {
                    apply_cell_ext_to_rich_meta((r, c), ce, &mut tbl_ext);
                }
                cells_map.insert((r, c), tc);
            }
        }

        let ptbl = PagesTable {
            attachment_id: att_id,
            table_info_id: info_id,
            table_model_id: model_id,
            tile_id,
            string_table_id: str_id,
            anchor_utf16: self.u16_pos,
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
        self.doc.upsert_document_objects(objs)?;
        self.push_attachment_placeholder(att_id);
        Ok(())
    }

    fn emit_equation(&mut self, ieq: &InteropEquation) -> Result<(), InteropError> {
        self.begin_block_runs(ObjectId(101), None);
        let eq_id = self.doc.allocate_object_id()?;
        let att_id = self.doc.allocate_object_id()?;
        let anchor = ShapeAnchor::TextAnchored {
            attachment_id: att_id,
            anchor_utf16: self.u16_pos,
        };
        let peq = if !ieq.latex_source.trim().is_empty() {
            PagesEquation::from_latex(
                eq_id,
                anchor,
                &ieq.latex_source,
                ieq.display_mode,
                ieq.font_size_pt.max(8.0),
                0x0F17_2AFF,
                self.budget,
            )?
        } else {
            PagesEquation::from_mathml(
                eq_id,
                anchor,
                &ieq.mathml,
                ieq.font_size_pt.max(8.0),
                0x0F17_2AFF,
                self.budget,
            )?
        };
        self.doc
            .upsert_document_objects(encode_equation_archive_objects(&peq))?;
        self.push_attachment_placeholder(att_id);
        Ok(())
    }

    fn emit_image(&mut self, iimg: &InteropImage) -> Result<(), InteropError> {
        if iimg.bytes.is_empty() {
            return Ok(());
        }
        self.begin_block_runs(ObjectId(101), None);
        let data_id = self
            .doc
            .register_media_asset(&iimg.file_name, iimg.bytes.clone())?;
        let att_id = self.doc.allocate_object_id()?;
        let img_id = self.doc.allocate_object_id()?;
        let inline = InlineImage {
            attachment_id: att_id,
            image_id: img_id,
            data_id,
            anchor_utf16: self.u16_pos,
            file_name: iimg.file_name.clone(),
            width_pt: iimg.width_pt.max(24.0),
            height_pt: iimg.height_pt.max(24.0),
        };
        let (a_obj, i_obj) = build_inline_image_objects(&inline);
        self.doc.upsert_document_objects(vec![a_obj, i_obj])?;
        self.push_attachment_placeholder(att_id);
        Ok(())
    }

    fn emit_spans(&mut self, block_idx: usize, spans: &[InteropSpan]) -> Result<(), InteropError> {
        for (span_idx, sp) in spans.iter().enumerate() {
            if let Some(fn_num) = sp.footnote_id {
                let note_body = self
                    .fn_text_map
                    .get(&fn_num)
                    .cloned()
                    .unwrap_or_else(|| format!("Footnote {}", fn_num));
                let fn_att = self.doc.allocate_object_id()?;
                let fn_st = self.doc.allocate_object_id()?;
                let (fa, fs) =
                    build_footnote_objects(fn_att, fn_st, self.doc.stylesheet_id, &note_body);
                self.doc.upsert_document_objects(vec![fa, fs])?;
                self.snap.footnote_runs.push(StyleRun {
                    utf16_index: self.u16_pos,
                    style_id: Some(fn_att),
                });
                self.snap.text.push(OBJECT_REPLACEMENT_CHAR);
                self.u16_pos += 1;
                continue;
            }
            if sp.text.is_empty() {
                continue;
            }
            let sp_start = self.u16_pos;
            let sp_len = sp.text.encode_utf16().count() as u32;
            let sp_end = sp_start + sp_len;
            let se = self.ext.span_ext.get(&(block_idx, span_idx));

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

            let style_id = if has_style {
                let cid = self.doc.allocate_object_id()?;
                let parsed_color = sp
                    .color_hex
                    .as_deref()
                    .and_then(parse_css_hex_to_rgba_color)
                    .or_else(|| sp.link_url.as_ref().map(|_| RgbaColor::ACCENT_BLUE));
                let parsed_bg = se
                    .and_then(|e| e.background_color_hex.as_deref())
                    .and_then(parse_css_hex_to_rgba_color);
                let cobj = build_character_style_object(
                    cid,
                    self.doc.stylesheet_id,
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
                self.doc.upsert_stylesheet_style(cobj)?;
                Some(cid)
            } else {
                None
            };
            self.snap.char_runs.push(StyleRun {
                utf16_index: sp_start,
                style_id,
            });

            if let Some(ref url) = sp.link_url {
                let lid = self.doc.allocate_object_id()?;
                let lobj = build_hyperlink_object(lid, url, sp_len);
                self.doc.upsert_document_objects(vec![lobj])?;
                push_interval_run(&mut self.snap.smartfield_runs, sp_start, sp_end, lid);
            }

            if let Some(se) = se {
                if let Some(&hl_id) = se
                    .comment_ids
                    .first()
                    .and_then(|cid| self.comment_id_to_highlight.get(cid))
                {
                    push_interval_run(&mut self.snap.comment_runs, sp_start, sp_end, hl_id);
                }
                if let Some(ref tc) = se.tracked_change {
                    let chg_id = self.doc.allocate_object_id()?;
                    let mut chg_msg = RawMessage::default();
                    let is_ins = matches!(tc, InteropTrackedChange::Insertion { .. });
                    chg_msg.set_varint(1, if is_ins { 1 } else { 2 });
                    let obj = ArchiveObject::new_single(chg_id, MSG_CHANGE, vec![1, 0, 5], chg_msg);
                    self.doc.upsert_document_objects(vec![obj])?;
                    let target_runs = if is_ins {
                        &mut self.snap.insertion_runs
                    } else {
                        &mut self.snap.deletion_runs
                    };
                    push_interval_run(target_runs, sp_start, sp_end, chg_id);
                }
            }

            self.snap.text.push_str(&sp.text);
            self.u16_pos = sp_end;
        }
        self.snap.char_runs.push(StyleRun {
            utf16_index: self.u16_pos,
            style_id: None,
        });
        Ok(())
    }

    fn finish(mut self) -> Result<PagesDocument, InteropError> {
        if self.snap.text.is_empty() {
            self.snap.para_runs.push(StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(101)),
            });
        }
        self.doc.write_body_snapshot(&self.snap)?;

        for (z_idx, tb) in self.ext.floating_textboxes.iter().enumerate() {
            let shape_id = self.doc.allocate_object_id()?;
            let storage_id = self.doc.allocate_object_id()?;
            let style_id = self.doc.allocate_object_id()?;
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
            let _ = self.doc.register_floating_shape(&shape);
        }

        let _ = self.doc.evaluate_all_tables(self.budget);
        Ok(self.doc)
    }
}

fn apply_section_master_ext(
    doc: &mut PagesDocument,
    ir: &InteropDocumentIr,
    ext: &InteropIrExtensions,
) {
    let Some(sec0) = ext.sections.first() else {
        return;
    };
    if !sec0.title_page && !sec0.even_and_odd_headers {
        return;
    }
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
    let centered = |s: &str| HeaderFooterTriad::from_three_strings("", s, "");
    if !ir.header_text.is_empty() {
        master.odd_recto_header = centered(&ir.header_text);
    }
    if !ir.footer_text.is_empty() {
        master.odd_recto_footer = centered(&ir.footer_text);
    }
    if let Some(ref fh) = sec0.first_header_text {
        master.first_page_header = centered(fh);
    }
    if let Some(ref eh) = sec0.even_header_text {
        master.even_verso_header = centered(eh);
    }
    if let Some(ref ff) = sec0.first_footer_text {
        master.first_page_footer = centered(ff);
    }
    if let Some(ref ef) = sec0.even_footer_text {
        master.even_verso_footer = centered(ef);
    }
    let _ = doc.upsert_section_master(&master);
}

fn register_ext_comments(
    doc: &mut PagesDocument,
    ext: &InteropIrExtensions,
) -> Result<BTreeMap<u32, ObjectId>, InteropError> {
    let mut map = BTreeMap::new();
    for cm in &ext.comments {
        let hl_id = doc.allocate_object_id()?;
        let cm_id = doc.allocate_object_id()?;
        let author_opt = (!cm.author.trim().is_empty()).then_some(cm.author.as_str());
        let au_id = if author_opt.is_some() {
            Some(doc.allocate_object_id()?)
        } else {
            None
        };
        let mut objs = build_comment_objects(hl_id, cm_id, au_id, author_opt, &cm.text);
        if cm.resolved {
            if let Some(m) = objs
                .iter_mut()
                .find(|o| o.id == cm_id)
                .and_then(|o| o.primary_message_mut())
            {
                m.set_bool(10, true);
            }
        }
        doc.upsert_document_objects(objs)?;
        map.insert(cm.id, hl_id);
    }
    Ok(map)
}

fn clear_body_snapshot(snap: &mut BodyStorageSnapshot) {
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
}

fn apply_cell_ext_to_rich_meta(
    coord: (u32, u32),
    ce: &InteropCellExt,
    tbl_ext: &mut TableRichMetadata,
) {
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
    tbl_ext.rich_styles.insert(coord, rs);
    if let Some(b_rgba) = ce.border_hex.as_deref().and_then(parse_css_hex_to_rgba_u32) {
        let stroke = BorderStroke {
            rgba: b_rgba,
            width_pt: ce.border_width_pt.unwrap_or(0.75).max(0.25),
            style: BorderLineStyle::Solid,
        };
        tbl_ext.borders.insert(
            coord,
            CellBorderBox {
                top: Some(stroke),
                right: Some(stroke),
                bottom: Some(stroke),
                left: Some(stroke),
            },
        );
    }
}

/// Materializes an [`InteropDocumentIr`] together with its [`InteropIrExtensions`] sidecar into a [`PagesDocument`].
#[doc(hidden)]
pub fn materialize_ir_with_extensions(
    ir: &InteropDocumentIr,
    ext: &InteropIrExtensions,
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    budget.validate()?;
    let mut mat = PagesMaterializer::new(ir, ext, budget)?;

    for (block_idx, block) in ir.blocks.iter().enumerate() {
        let be = ext.block_ext.get(&block_idx);
        if let Some(be) = be {
            mat.emit_break_before(be.break_before, block_idx)?;
        }

        match block {
            InteropBlock::Heading { level, spans } => {
                let lv = (*level).clamp(1, 6);
                let sid = mat
                    .heading_styles
                    .get(&lv)
                    .copied()
                    .unwrap_or(ObjectId(102));
                mat.begin_block_runs(sid, None);
                mat.emit_spans(block_idx, spans)?;
            }
            InteropBlock::Paragraph { alignment, spans } => {
                let sid = if be.is_some_and(|b| b.is_blockquote || b.is_callout) {
                    mat.quote_style_id
                } else if *alignment == TextAlignment::Natural {
                    ObjectId(101)
                } else {
                    mat.doc
                        .synthesize_alignment_variation(ObjectId(101), *alignment)?
                };
                mat.begin_block_runs(sid, None);
                mat.emit_spans(block_idx, spans)?;
            }
            InteropBlock::ListItem {
                ordered,
                level,
                spans,
            } => {
                let list_sid = if *ordered {
                    ObjectId(106)
                } else {
                    ObjectId(105)
                };
                mat.begin_block_runs(ObjectId(101), Some(list_sid));
                mat.snap.para_data.push(ParaDataEntry {
                    utf16_index: mat.u16_pos,
                    first: (*level).min(8) as u32,
                    second: 0,
                });
                mat.emit_spans(block_idx, spans)?;
            }
            InteropBlock::Table(itbl) => mat.emit_table(block_idx, itbl)?,
            InteropBlock::Equation(ieq) => mat.emit_equation(ieq)?,
            InteropBlock::Image(iimg) => mat.emit_image(iimg)?,
            InteropBlock::Chart(icht) => {
                mat.begin_block_runs(ObjectId(101), None);
                let label = format!("[Chart: {} ({})]", icht.title, icht.kind_name);
                mat.u16_pos += label.encode_utf16().count() as u32;
                mat.snap.text.push_str(&label);
            }
        }
    }

    mat.finish()
}
