#![forbid(unsafe_code)]

//! Pure-Rust `SecurityBudget`-bounded RTF 1.9 parser and writer.

use crate::extensions::{
    extract_ir_with_extensions, materialize_ir_with_extensions, InteropBlockExt,
    InteropIrExtensions, InteropSpanExt,
};
use crate::ir::{
    InteropBlock, InteropDocumentIr, InteropFootnote, InteropSpan, InteropTable, InteropTableCell,
};
use crate::xml_pull::InteropError;
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_model::{CellAlign, PagesDocument, TextAlignment};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const MAX_RTF_CONTROL_WORDS: usize = 500_000;
const MAX_RTF_TABLE_ROWS: usize = 10_000;
const MAX_RTF_TABLE_COLS: usize = 256;

/// Statistics emitted when exporting a document to RTF 1.9.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RtfExportStats {
    pub rtf_bytes: usize,
    pub paragraph_count: usize,
    pub table_count: usize,
    pub list_item_count: usize,
    pub color_table_entries: usize,
}

/// Exports a [`PagesDocument`] directly to RTF 1.9 text under `budget`.
#[doc(hidden)]
pub fn export_pages_to_rtf(
    doc: &mut PagesDocument,
    title_override: Option<&str>,
    budget: &SecurityBudget,
) -> Result<(String, RtfExportStats), InteropError> {
    budget.validate()?;
    let (ir, ext) = extract_ir_with_extensions(doc, title_override, budget)?;
    export_ir_to_rtf(&ir, &ext, budget)
}

/// Exports [`InteropDocumentIr`] and [`InteropIrExtensions`] to RTF 1.9 text under `budget`.
#[doc(hidden)]
pub fn export_ir_to_rtf(
    ir: &InteropDocumentIr,
    ext: &InteropIrExtensions,
    budget: &SecurityBudget,
) -> Result<(String, RtfExportStats), InteropError> {
    budget.validate()?;
    let mut stats = RtfExportStats::default();

    let mut font_table: Vec<String> = vec!["Helvetica".to_string(), "Menlo".to_string()];
    let mut font_index: BTreeMap<String, usize> = BTreeMap::new();
    font_index.insert("Helvetica".to_string(), 0);
    font_index.insert("Menlo".to_string(), 1);

    let mut color_table: Vec<(u8, u8, u8)> = Vec::new();
    let mut color_index: BTreeMap<String, usize> = BTreeMap::new();

    let mut register_color = |hex: &str| -> Option<usize> {
        let norm = normalize_hex6(hex)?;
        if let Some(&idx) = color_index.get(&norm) {
            return Some(idx);
        }
        let rgb = parse_hex6_rgb(&norm)?;
        color_table.push(rgb);
        let idx = color_table.len();
        color_index.insert(norm, idx);
        Some(idx)
    };

    let mut register_font = |fam: &str| -> usize {
        let trimmed = fam.trim();
        if trimmed.is_empty() {
            return 0;
        }
        if let Some(&idx) = font_index.get(trimmed) {
            return idx;
        }
        let idx = font_table.len();
        font_table.push(trimmed.to_string());
        font_index.insert(trimmed.to_string(), idx);
        idx
    };

    let _ = register_color("#2563EB");
    for block in &ir.blocks {
        let spans_opt = match block {
            InteropBlock::Heading { spans, .. }
            | InteropBlock::Paragraph { spans, .. }
            | InteropBlock::ListItem { spans, .. } => Some(spans.as_slice()),
            _ => None,
        };
        if let Some(spans) = spans_opt {
            for sp in spans {
                if let Some(ref c) = sp.color_hex {
                    let _ = register_color(c);
                }
            }
        }
    }
    for se in ext.span_ext.values() {
        if let Some(ref fam) = se.font_family {
            let _ = register_font(fam);
        }
        if let Some(ref bg) = se.background_color_hex {
            let _ = register_color(bg);
        }
    }

    let mut fn_map: BTreeMap<u32, &str> = BTreeMap::new();
    for f in &ir.footnotes {
        fn_map.insert(f.number, f.text.as_str());
    }

    let mut out = String::with_capacity(4096);
    out.push_str("{\\rtf1\\ansi\\ansicpg65001\\deff0\\uc1\n");

    out.push_str("{\\fonttbl");
    for (idx, fam) in font_table.iter().enumerate() {
        let _ = write!(out, "{{\\f{}\\fnil {};}}", idx, escape_rtf_ascii(fam));
    }
    out.push_str("}\n");

    out.push_str("{\\colortbl;");
    for (r, g, b) in &color_table {
        let _ = write!(out, "\\red{}\\green{}\\blue{};", r, g, b);
    }
    out.push_str("}\n");
    stats.color_table_entries = color_table.len();

    let pw_twips = (ir.page_setup.page_width_pt.max(72.0) * 20.0).round() as u32;
    let ph_twips = (ir.page_setup.page_height_pt.max(72.0) * 20.0).round() as u32;
    let mt_twips = (ir.page_setup.top_margin_pt.max(0.0) * 20.0).round() as u32;
    let mb_twips = (ir.page_setup.bottom_margin_pt.max(0.0) * 20.0).round() as u32;
    let ml_twips = (ir.page_setup.left_margin_pt.max(0.0) * 20.0).round() as u32;
    let mr_twips = (ir.page_setup.right_margin_pt.max(0.0) * 20.0).round() as u32;
    let _ = writeln!(
        out,
        "\\paperw{}\\paperh{}\\margt{}\\margb{}\\margl{}\\margr{}",
        pw_twips, ph_twips, mt_twips, mb_twips, ml_twips, mr_twips
    );

    if !ir.header_text.trim().is_empty() {
        out.push_str("{\\header \\pard\\qc ");
        write_rtf_text(&mut out, ir.header_text.trim());
        out.push_str("\\par}\n");
    }
    if !ir.footer_text.trim().is_empty() {
        out.push_str("{\\footer \\pard\\qc ");
        write_rtf_text(&mut out, ir.footer_text.trim());
        out.push_str("\\par}\n");
    }

    let mut ordered_counter = 0u32;
    for (block_idx, block) in ir.blocks.iter().enumerate() {
        let be = ext.block_ext.get(&block_idx);
        match block {
            InteropBlock::Heading { level, spans } => {
                ordered_counter = 0;
                stats.paragraph_count += 1;
                let half_pts = match (*level).clamp(1, 6) {
                    1 => 44,
                    2 => 34,
                    3 => 28,
                    4 => 26,
                    5 => 24,
                    _ => 22,
                };
                let _ = write!(out, "\\pard\\sa160\\sb240\\b\\fs{} ", half_pts);
                write_rtf_spans(
                    &mut out,
                    block_idx,
                    spans,
                    ext,
                    &font_index,
                    &color_index,
                    &fn_map,
                    true,
                    Some(half_pts),
                );
                out.push_str("\\b0\\fs22\\par\n");
            }
            InteropBlock::Paragraph { alignment, spans } => {
                ordered_counter = 0;
                stats.paragraph_count += 1;
                out.push_str("\\pard");
                out.push_str(map_rtf_align(*alignment));
                if be.is_some_and(|b| b.is_blockquote || b.is_callout) {
                    out.push_str("\\li720");
                }
                out.push_str("\\sa120 ");
                write_rtf_spans(
                    &mut out,
                    block_idx,
                    spans,
                    ext,
                    &font_index,
                    &color_index,
                    &fn_map,
                    false,
                    None,
                );
                out.push_str("\\par\n");
            }
            InteropBlock::ListItem {
                ordered,
                level,
                spans,
            } => {
                stats.paragraph_count += 1;
                stats.list_item_count += 1;
                let li_twips = ((*level as u32).min(8) + 1) * 360;
                let marker = if *ordered {
                    ordered_counter = ordered_counter.saturating_add(1);
                    format!("{}.\\tab ", ordered_counter)
                } else {
                    ordered_counter = 0;
                    "\\bullet\\tab ".to_string()
                };
                let _ = write!(
                    out,
                    "\\pard\\li{}\\fi-240\\sa80 {{\\pntext\\f0 {}}}",
                    li_twips, marker
                );
                write_rtf_spans(
                    &mut out,
                    block_idx,
                    spans,
                    ext,
                    &font_index,
                    &color_index,
                    &fn_map,
                    false,
                    None,
                );
                out.push_str("\\par\n");
            }
            InteropBlock::Table(tbl) => {
                ordered_counter = 0;
                stats.table_count += 1;
                write_rtf_table(&mut out, tbl, &mut stats);
            }
            InteropBlock::Equation(eq) => {
                ordered_counter = 0;
                stats.paragraph_count += 1;
                out.push_str("\\pard\\qc\\f1 ");
                write_rtf_text(&mut out, &eq.latex_source);
                out.push_str("\\f0\\par\n");
            }
            InteropBlock::Chart(cht) => {
                ordered_counter = 0;
                stats.paragraph_count += 1;
                out.push_str("\\pard\\b ");
                write_rtf_text(
                    &mut out,
                    &format!("[Chart: {} ({})]", cht.title, cht.kind_name),
                );
                out.push_str("\\b0\\par\n");
            }
            InteropBlock::Image(im) => {
                ordered_counter = 0;
                stats.paragraph_count += 1;
                out.push_str("\\pard ");
                write_rtf_text(&mut out, &format!("[Image: {}]", im.file_name));
                out.push_str("\\par\n");
            }
        }
    }

    out.push('}');
    budget.check_entry_bytes(out.len())?;
    stats.rtf_bytes = out.len();
    Ok((out, stats))
}

fn map_rtf_align(align: TextAlignment) -> &'static str {
    match align {
        TextAlignment::Center => "\\qc",
        TextAlignment::Right => "\\qr",
        TextAlignment::Justified => "\\qj",
        TextAlignment::Left | TextAlignment::Natural => "\\ql",
    }
}

#[allow(clippy::too_many_arguments)]
fn write_rtf_spans(
    out: &mut String,
    block_idx: usize,
    spans: &[InteropSpan],
    ext: &InteropIrExtensions,
    font_index: &BTreeMap<String, usize>,
    color_index: &BTreeMap<String, usize>,
    fn_map: &BTreeMap<u32, &str>,
    heading_bold: bool,
    heading_half_pts: Option<u32>,
) {
    for (span_idx, sp) in spans.iter().enumerate() {
        if let Some(fn_num) = sp.footnote_id {
            if let Some(note_text) = fn_map.get(&fn_num) {
                out.push_str("{\\super\\chftn}{\\footnote\\pard\\plain ");
                write_rtf_text(out, note_text);
                out.push('}');
            }
            continue;
        }
        if sp.text.is_empty() {
            continue;
        }
        let se = ext.span_ext.get(&(block_idx, span_idx));
        let mut prefix = String::new();
        if let Some(fam) = se.and_then(|e| e.font_family.as_deref()) {
            if let Some(&fidx) = font_index.get(fam.trim()) {
                let _ = write!(prefix, "\\f{}", fidx);
            }
        } else if sp.monospace {
            prefix.push_str("\\f1");
        }
        if sp.bold && !heading_bold {
            prefix.push_str("\\b");
        }
        if sp.italic {
            prefix.push_str("\\i");
        }
        if sp.underline || sp.link_url.is_some() {
            prefix.push_str("\\ul");
        }
        if sp.strikethru {
            prefix.push_str("\\strike");
        }
        if sp.superscript {
            prefix.push_str("\\super");
        } else if sp.subscript {
            prefix.push_str("\\sub");
        }
        if let Some(sz) = sp.font_size_pt {
            let hp = (sz.max(4.0) * 2.0).round() as u32;
            if heading_half_pts != Some(hp) {
                let _ = write!(prefix, "\\fs{}", hp);
            }
        }
        if let Some(ref hex) = sp.color_hex {
            if let Some(norm) = normalize_hex6(hex) {
                if let Some(&ci) = color_index.get(&norm) {
                    let _ = write!(prefix, "\\cf{}", ci);
                }
            }
        } else if sp.link_url.is_some() {
            if let Some(&ci) = color_index.get("2563EB") {
                let _ = write!(prefix, "\\cf{}", ci);
            }
        }
        if let Some(bg) = se.and_then(|e| e.background_color_hex.as_deref()) {
            if let Some(norm) = normalize_hex6(bg) {
                if let Some(&ci) = color_index.get(&norm) {
                    let _ = write!(prefix, "\\highlight{}", ci);
                }
            }
        }

        if prefix.is_empty() {
            write_rtf_text(out, &sp.text);
        } else {
            out.push('{');
            out.push_str(&prefix);
            out.push(' ');
            write_rtf_text(out, &sp.text);
            out.push('}');
        }
    }
}

fn write_rtf_table(out: &mut String, tbl: &InteropTable, stats: &mut RtfExportStats) {
    let rows = tbl.rows as usize;
    let cols = tbl.cols as usize;
    if rows == 0 || cols == 0 {
        return;
    }
    for r in 0..rows {
        out.push_str("\\trowd\\trgaph108");
        if (r as u32) < tbl.header_rows {
            out.push_str("\\trhdr");
        }
        let mut x_acc = 0u32;
        for c in 0..cols {
            let w_pt = tbl.col_widths_pt.get(c).copied().unwrap_or(120.0);
            x_acc = x_acc.saturating_add((w_pt.max(24.0) * 20.0).round() as u32);
            let _ = write!(
                out,
                "\\clbrdrt\\brdrs\\brdrw10\\clbrdrl\\brdrs\\brdrw10\\clbrdrb\\brdrs\\brdrw10\\clbrdrr\\brdrs\\brdrw10\\cellx{}",
                x_acc
            );
        }
        out.push('\n');
        for c in 0..cols {
            stats.paragraph_count += 1;
            let cell = tbl
                .cells
                .get(r)
                .and_then(|rv| rv.get(c))
                .cloned()
                .unwrap_or_default();
            out.push_str("\\pard\\intbl");
            match cell.align {
                CellAlign::Center => out.push_str("\\qc"),
                CellAlign::Right => out.push_str("\\qr"),
                CellAlign::Auto => out.push_str("\\ql"),
            }
            if cell.bold {
                out.push_str("\\b");
            }
            out.push(' ');
            write_rtf_text(out, &cell.text);
            if cell.bold {
                out.push_str("\\b0");
            }
            out.push_str("\\cell");
        }
        out.push_str("\\row\n");
    }
}

fn escape_rtf_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(ch);
            }
            c if c.is_ascii() && (c as u32) >= 0x20 => out.push(c),
            _ => {}
        }
    }
    out
}

fn write_rtf_text(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\t' => out.push_str("\\tab "),
            '\n' => out.push_str("\\line "),
            '\u{00A0}' => out.push_str("\\~"),
            c if c.is_ascii() && (c as u32) >= 0x20 && (c as u32) <= 0x7E => out.push(c),
            c => {
                let mut u16_buf = [0u16; 2];
                for cu in c.encode_utf16(&mut u16_buf) {
                    let signed = *cu as i16;
                    let _ = write!(out, "\\u{}?", signed);
                }
            }
        }
    }
}

fn normalize_hex6(hex: &str) -> Option<String> {
    let h = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(h.to_ascii_uppercase())
    } else if h.len() == 3 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut s = String::with_capacity(6);
        for ch in h.chars() {
            let u = ch.to_ascii_uppercase();
            s.push(u);
            s.push(u);
        }
        Some(s)
    } else {
        None
    }
}

fn parse_hex6_rgb(hex6: &str) -> Option<(u8, u8, u8)> {
    if hex6.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex6[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex6[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex6[4..6], 16).ok()?;
    Some((r, g, b))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RtfDestination {
    Body,
    FontTable,
    ColorTable,
    Header,
    Footer,
    Footnote,
    ListPrefix,
    Ignore,
}

#[derive(Debug, Clone)]
struct RtfState {
    dest: RtfDestination,
    uc: usize,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethru: bool,
    superscript: bool,
    subscript: bool,
    font_idx: usize,
    font_size_half_pt: Option<u32>,
    color_idx: usize,
    bg_color_idx: usize,
    alignment: TextAlignment,
    in_table: bool,
    is_header_row: bool,
    list_ordered: Option<bool>,
    list_level: u8,
    left_indent_twips: i32,
}

impl Default for RtfState {
    fn default() -> Self {
        Self {
            dest: RtfDestination::Body,
            uc: 1,
            bold: false,
            italic: false,
            underline: false,
            strikethru: false,
            superscript: false,
            subscript: false,
            font_idx: 0,
            font_size_half_pt: None,
            color_idx: 0,
            bg_color_idx: 0,
            alignment: TextAlignment::Natural,
            in_table: false,
            is_header_row: false,
            list_ordered: None,
            list_level: 0,
            left_indent_twips: 0,
        }
    }
}

/// Imports RTF 1.9 bytes into a [`PagesDocument`] under `budget`.
#[doc(hidden)]
pub fn import_rtf_to_pages(
    rtf_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    let (ir, ext) = parse_rtf_into_ir(rtf_bytes, budget)?;
    materialize_ir_with_extensions(&ir, &ext, budget)
}

/// Parses RTF 1.9 bytes into [`InteropDocumentIr`] and [`InteropIrExtensions`] under `budget`.
#[doc(hidden)]
pub fn parse_rtf_into_ir(
    rtf_bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<(InteropDocumentIr, InteropIrExtensions), InteropError> {
    budget.validate()?;
    budget.check_entry_bytes(rtf_bytes.len())?;

    let mut start = 0usize;
    if rtf_bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        start = 3;
    }
    while start < rtf_bytes.len() && rtf_bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    let slice = &rtf_bytes[start..];
    if !slice.starts_with(b"{\\rtf") {
        return Err(InteropError::MalformedXml(
            "RTF input must start with '{\\rtf'".to_string(),
        ));
    }

    let max_depth = budget.max_interop_xml_depth().max(1);
    let mut stack: Vec<RtfState> = Vec::with_capacity(32);
    let mut cur = RtfState::default();
    let mut codepage: u32 = 1252;

    let mut font_table: BTreeMap<usize, String> = BTreeMap::new();
    let mut cur_font_decl_idx: Option<usize> = None;
    let mut cur_font_name = String::new();

    let mut color_table: Vec<Option<String>> = vec![None];
    let mut col_r: Option<u8> = None;
    let mut col_g: Option<u8> = None;
    let mut col_b: Option<u8> = None;

    let mut ir = InteropDocumentIr::default();
    let mut ext = InteropIrExtensions::default();

    let mut cur_spans: Vec<InteropSpan> = Vec::new();
    let mut cur_span_exts: Vec<Option<InteropSpanExt>> = Vec::new();
    let mut pending_hex_bytes: Vec<u8> = Vec::new();
    let mut pending_high_surrogate: Option<u16> = None;
    let mut skip_chars: usize = 0;

    let mut pending_table_rows: Vec<(Vec<InteropTableCell>, bool)> = Vec::new();
    let mut cur_row_cells: Vec<InteropTableCell> = Vec::new();
    let mut cur_row_widths_pt: Vec<f32> = Vec::new();
    let mut prev_cellx_twips: i32 = 0;

    let mut header_buf = String::new();
    let mut footer_buf = String::new();
    let mut cur_footnote_buf = String::new();
    let mut list_prefix_buf = String::new();

    let mut control_words_seen = 0usize;
    let mut emitted_bytes = 0usize;
    let max_output_bytes = budget.max_entry_bytes();

    let mut i = 0usize;
    while i < slice.len() {
        let b = slice[i];
        match b {
            b'{' => {
                flush_pending_hex_bytes(
                    &mut pending_hex_bytes,
                    codepage,
                    &cur,
                    &font_table,
                    &color_table,
                    &mut cur_spans,
                    &mut cur_span_exts,
                    &mut header_buf,
                    &mut footer_buf,
                    &mut cur_footnote_buf,
                    &mut list_prefix_buf,
                    &mut cur_font_name,
                    &mut emitted_bytes,
                );
                if stack.len() >= max_depth {
                    return Err(InteropError::Budget(
                        BudgetViolation::InteropXmlDepthExceeded {
                            actual: stack.len() + 1,
                            limit: max_depth,
                        },
                    ));
                }
                stack.push(cur.clone());
                i += 1;
            }
            b'}' => {
                flush_pending_hex_bytes(
                    &mut pending_hex_bytes,
                    codepage,
                    &cur,
                    &font_table,
                    &color_table,
                    &mut cur_spans,
                    &mut cur_span_exts,
                    &mut header_buf,
                    &mut footer_buf,
                    &mut cur_footnote_buf,
                    &mut list_prefix_buf,
                    &mut cur_font_name,
                    &mut emitted_bytes,
                );
                let leaving_dest = cur.dest.clone();
                if leaving_dest == RtfDestination::FontTable {
                    if let Some(fidx) = cur_font_decl_idx.take() {
                        let cleaned = cur_font_name.trim_end_matches(';').trim().to_string();
                        if !cleaned.is_empty() {
                            font_table.insert(fidx, cleaned);
                        }
                        cur_font_name.clear();
                    }
                } else if leaving_dest == RtfDestination::Footnote {
                    let note = cur_footnote_buf.trim().to_string();
                    cur_footnote_buf.clear();
                    if !note.is_empty() {
                        let num = (ir.footnotes.len() + 1) as u32;
                        ir.footnotes.push(InteropFootnote {
                            number: num,
                            text: note,
                        });
                        cur_spans.push(InteropSpan {
                            footnote_id: Some(num),
                            ..InteropSpan::default()
                        });
                        cur_span_exts.push(None);
                    }
                } else if leaving_dest == RtfDestination::ListPrefix {
                    let lp = list_prefix_buf.trim().to_string();
                    list_prefix_buf.clear();
                    if let Some(parent) = stack.last_mut() {
                        if lp.chars().any(|c| c.is_ascii_digit()) {
                            parent.list_ordered = Some(true);
                        } else if !lp.is_empty() {
                            parent.list_ordered = Some(false);
                        }
                    }
                }

                let Some(parent) = stack.pop() else {
                    return Err(InteropError::MalformedXml(
                        "unmatched closing brace '}' in RTF".to_string(),
                    ));
                };
                cur = parent;
                i += 1;
            }
            b'\\' => {
                control_words_seen += 1;
                if control_words_seen > MAX_RTF_CONTROL_WORDS {
                    return Err(InteropError::MalformedXml(
                        "RTF control word limit exceeded".to_string(),
                    ));
                }
                i += 1;
                if i >= slice.len() {
                    break;
                }
                let next_b = slice[i];
                if next_b == b'\'' {
                    if i + 2 >= slice.len() {
                        return Err(InteropError::MalformedXml(
                            "truncated RTF hex escape".to_string(),
                        ));
                    }
                    let h1 = hex_nibble(slice[i + 1]);
                    let h2 = hex_nibble(slice[i + 2]);
                    i += 3;
                    if let (Some(a), Some(b_n)) = (h1, h2) {
                        if skip_chars > 0 {
                            skip_chars -= 1;
                        } else {
                            pending_hex_bytes.push((a << 4) | b_n);
                        }
                    }
                    continue;
                }

                flush_pending_hex_bytes(
                    &mut pending_hex_bytes,
                    codepage,
                    &cur,
                    &font_table,
                    &color_table,
                    &mut cur_spans,
                    &mut cur_span_exts,
                    &mut header_buf,
                    &mut footer_buf,
                    &mut cur_footnote_buf,
                    &mut list_prefix_buf,
                    &mut cur_font_name,
                    &mut emitted_bytes,
                );

                if !next_b.is_ascii_alphabetic() {
                    i += 1;
                    match next_b {
                        b'*' => {
                            if cur.dest == RtfDestination::Body {
                                cur.dest = RtfDestination::Ignore;
                            }
                        }
                        b'\\' | b'{' | b'}' => {
                            if skip_chars > 0 {
                                skip_chars -= 1;
                            } else {
                                push_rtf_char(
                                    next_b as char,
                                    &cur,
                                    &font_table,
                                    &color_table,
                                    &mut cur_spans,
                                    &mut cur_span_exts,
                                    &mut header_buf,
                                    &mut footer_buf,
                                    &mut cur_footnote_buf,
                                    &mut list_prefix_buf,
                                    &mut cur_font_name,
                                    &mut emitted_bytes,
                                );
                            }
                        }
                        b'~' => push_rtf_char(
                            ' ',
                            &cur,
                            &font_table,
                            &color_table,
                            &mut cur_spans,
                            &mut cur_span_exts,
                            &mut header_buf,
                            &mut footer_buf,
                            &mut cur_footnote_buf,
                            &mut list_prefix_buf,
                            &mut cur_font_name,
                            &mut emitted_bytes,
                        ),
                        b'_' => push_rtf_char(
                            '-',
                            &cur,
                            &font_table,
                            &color_table,
                            &mut cur_spans,
                            &mut cur_span_exts,
                            &mut header_buf,
                            &mut footer_buf,
                            &mut cur_footnote_buf,
                            &mut list_prefix_buf,
                            &mut cur_font_name,
                            &mut emitted_bytes,
                        ),
                        b'\n' | b'\r' if cur.dest == RtfDestination::Body => {
                            flush_rtf_paragraph(
                                &cur,
                                &mut cur_spans,
                                &mut cur_span_exts,
                                &mut pending_table_rows,
                                &cur_row_widths_pt,
                                budget,
                                &mut ir,
                                &mut ext,
                            )?;
                        }
                        _ => {}
                    }
                    continue;
                }

                let word_start = i;
                while i < slice.len() && slice[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = std::str::from_utf8(&slice[word_start..i]).unwrap_or("");
                let mut neg = false;
                if i < slice.len() && slice[i] == b'-' {
                    neg = true;
                    i += 1;
                }
                let num_start = i;
                while i < slice.len() && slice[i].is_ascii_digit() {
                    i += 1;
                }
                let param: Option<i32> = if i > num_start {
                    std::str::from_utf8(&slice[num_start..i])
                        .ok()
                        .and_then(|s| s.parse::<i32>().ok())
                        .map(|v| if neg { -v } else { v })
                } else {
                    None
                };
                if i < slice.len() && slice[i] == b' ' {
                    i += 1;
                }

                match word {
                    "ansicpg" => {
                        if let Some(cp) = param {
                            if cp > 0 {
                                codepage = cp as u32;
                            }
                        }
                    }
                    "uc" => {
                        cur.uc = param.unwrap_or(1).clamp(0, 16) as usize;
                    }
                    "u" => {
                        if let Some(raw_val) = param {
                            let code_u16 = (raw_val as i64).rem_euclid(65536) as u16;
                            if (0xD800..=0xDBFF).contains(&code_u16) {
                                pending_high_surrogate = Some(code_u16);
                            } else if (0xDC00..=0xDFFF).contains(&code_u16) {
                                if let Some(hi) = pending_high_surrogate.take() {
                                    let cp = 0x10000
                                        + (((hi as u32 - 0xD800) << 10)
                                            | (code_u16 as u32 - 0xDC00));
                                    if let Some(ch) = char::from_u32(cp) {
                                        push_rtf_char(
                                            ch,
                                            &cur,
                                            &font_table,
                                            &color_table,
                                            &mut cur_spans,
                                            &mut cur_span_exts,
                                            &mut header_buf,
                                            &mut footer_buf,
                                            &mut cur_footnote_buf,
                                            &mut list_prefix_buf,
                                            &mut cur_font_name,
                                            &mut emitted_bytes,
                                        );
                                    }
                                }
                            } else {
                                pending_high_surrogate = None;
                                if let Some(ch) = char::from_u32(code_u16 as u32) {
                                    push_rtf_char(
                                        ch,
                                        &cur,
                                        &font_table,
                                        &color_table,
                                        &mut cur_spans,
                                        &mut cur_span_exts,
                                        &mut header_buf,
                                        &mut footer_buf,
                                        &mut cur_footnote_buf,
                                        &mut list_prefix_buf,
                                        &mut cur_font_name,
                                        &mut emitted_bytes,
                                    );
                                }
                            }
                            skip_chars = cur.uc;
                        }
                    }
                    "fonttbl" => {
                        cur.dest = RtfDestination::FontTable;
                        cur_font_decl_idx = None;
                        cur_font_name.clear();
                    }
                    "colortbl" => {
                        cur.dest = RtfDestination::ColorTable;
                        color_table.clear();
                        color_table.push(None);
                        col_r = None;
                        col_g = None;
                        col_b = None;
                    }
                    "stylesheet" | "info" | "pict" | "object" | "fldinst" | "listtable"
                    | "listoverridetable" | "revtbl" | "rsidtbl" | "generator" => {
                        cur.dest = RtfDestination::Ignore;
                    }
                    "header" | "headerl" | "headerr" | "headerf" => {
                        cur.dest = RtfDestination::Header;
                    }
                    "footer" | "footerl" | "footerr" | "footerf" => {
                        cur.dest = RtfDestination::Footer;
                    }
                    "footnote" => {
                        cur.dest = RtfDestination::Footnote;
                        cur_footnote_buf.clear();
                    }
                    "pntext" | "listtext" => {
                        cur.dest = RtfDestination::ListPrefix;
                        list_prefix_buf.clear();
                    }
                    "red" if cur.dest == RtfDestination::ColorTable => {
                        col_r = Some(param.unwrap_or(0).clamp(0, 255) as u8);
                    }
                    "green" if cur.dest == RtfDestination::ColorTable => {
                        col_g = Some(param.unwrap_or(0).clamp(0, 255) as u8);
                    }
                    "blue" if cur.dest == RtfDestination::ColorTable => {
                        col_b = Some(param.unwrap_or(0).clamp(0, 255) as u8);
                    }
                    "f" => {
                        let fidx = param.unwrap_or(0).max(0) as usize;
                        if cur.dest == RtfDestination::FontTable {
                            cur_font_decl_idx = Some(fidx);
                            cur_font_name.clear();
                        } else {
                            cur.font_idx = fidx;
                        }
                    }
                    "b" => cur.bold = param.unwrap_or(1) != 0,
                    "i" => cur.italic = param.unwrap_or(1) != 0,
                    "ul" | "uld" | "uldb" | "ulw" => cur.underline = param.unwrap_or(1) != 0,
                    "ulnone" => cur.underline = false,
                    "strike" | "striked" => cur.strikethru = param.unwrap_or(1) != 0,
                    "super" => {
                        cur.superscript = true;
                        cur.subscript = false;
                    }
                    "sub" => {
                        cur.subscript = true;
                        cur.superscript = false;
                    }
                    "nosupersub" => {
                        cur.superscript = false;
                        cur.subscript = false;
                    }
                    "fs" => {
                        if let Some(hp) = param {
                            if hp > 0 {
                                cur.font_size_half_pt = Some(hp as u32);
                            }
                        }
                    }
                    "cf" => cur.color_idx = param.unwrap_or(0).max(0) as usize,
                    "highlight" | "cb" => cur.bg_color_idx = param.unwrap_or(0).max(0) as usize,
                    "plain" => {
                        cur.bold = false;
                        cur.italic = false;
                        cur.underline = false;
                        cur.strikethru = false;
                        cur.superscript = false;
                        cur.subscript = false;
                        cur.font_size_half_pt = None;
                        cur.color_idx = 0;
                        cur.bg_color_idx = 0;
                    }
                    "pard" => {
                        cur.alignment = TextAlignment::Natural;
                        cur.in_table = false;
                        cur.list_ordered = None;
                        cur.list_level = 0;
                        cur.left_indent_twips = 0;
                    }
                    "ql" => cur.alignment = TextAlignment::Left,
                    "qc" => cur.alignment = TextAlignment::Center,
                    "qr" => cur.alignment = TextAlignment::Right,
                    "qj" => cur.alignment = TextAlignment::Justified,
                    "li" => {
                        cur.left_indent_twips = param.unwrap_or(0).max(0);
                        if cur.list_ordered.is_some() {
                            cur.list_level =
                                ((cur.left_indent_twips / 360).saturating_sub(1)).clamp(0, 8) as u8;
                        }
                    }
                    "ls" => {
                        if param.unwrap_or(0) > 0 && cur.list_ordered.is_none() {
                            cur.list_ordered = Some(false);
                        }
                    }
                    "ilvl" => {
                        cur.list_level = param.unwrap_or(0).clamp(0, 8) as u8;
                    }
                    "intbl" => cur.in_table = true,
                    "trowd" => {
                        cur.in_table = true;
                        cur.is_header_row = false;
                        cur_row_widths_pt.clear();
                        prev_cellx_twips = 0;
                    }
                    "trhdr" => cur.is_header_row = true,
                    "cellx" => {
                        if let Some(x) = param {
                            let w_twips = x.saturating_sub(prev_cellx_twips).max(240);
                            prev_cellx_twips = x;
                            if cur_row_widths_pt.len() < MAX_RTF_TABLE_COLS {
                                cur_row_widths_pt.push((w_twips as f32) / 20.0);
                            }
                        }
                    }
                    "cell" if cur.dest == RtfDestination::Body => {
                        if cur_row_cells.len() >= MAX_RTF_TABLE_COLS {
                            return Err(InteropError::MalformedXml(
                                "RTF table column limit exceeded".to_string(),
                            ));
                        }
                        let txt: String = cur_spans.iter().map(|s| s.text.as_str()).collect();
                        let bold = cur_spans.iter().any(|s| s.bold);
                        let trimmed = txt.trim().to_string();
                        let num = trimmed.parse::<f64>().ok();
                        let align = match cur.alignment {
                            TextAlignment::Center => CellAlign::Center,
                            TextAlignment::Right => CellAlign::Right,
                            _ => CellAlign::Auto,
                        };
                        cur_row_cells.push(InteropTableCell {
                            text: trimmed,
                            number: num,
                            formula: None,
                            align,
                            row_span: 1,
                            col_span: 1,
                            bold: bold || cur.is_header_row,
                            shaded: cur.is_header_row,
                        });
                        cur_spans.clear();
                        cur_span_exts.clear();
                    }
                    "row" if cur.dest == RtfDestination::Body => {
                        if pending_table_rows.len() >= MAX_RTF_TABLE_ROWS {
                            return Err(InteropError::MalformedXml(
                                "RTF table row limit exceeded".to_string(),
                            ));
                        }
                        if !cur_row_cells.is_empty() {
                            pending_table_rows
                                .push((std::mem::take(&mut cur_row_cells), cur.is_header_row));
                        }
                    }
                    "par" => {
                        if cur.dest == RtfDestination::Body {
                            if cur.in_table {
                                push_rtf_char(
                                    ' ',
                                    &cur,
                                    &font_table,
                                    &color_table,
                                    &mut cur_spans,
                                    &mut cur_span_exts,
                                    &mut header_buf,
                                    &mut footer_buf,
                                    &mut cur_footnote_buf,
                                    &mut list_prefix_buf,
                                    &mut cur_font_name,
                                    &mut emitted_bytes,
                                );
                            } else {
                                flush_rtf_paragraph(
                                    &cur,
                                    &mut cur_spans,
                                    &mut cur_span_exts,
                                    &mut pending_table_rows,
                                    &cur_row_widths_pt,
                                    budget,
                                    &mut ir,
                                    &mut ext,
                                )?;
                            }
                        }
                    }
                    "line" => push_rtf_char(
                        ' ',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "tab" => push_rtf_char(
                        '\t',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "bullet" => push_rtf_char(
                        '\u{2022}',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "emdash" => push_rtf_char(
                        '\u{2014}',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "endash" => push_rtf_char(
                        '\u{2013}',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "lquote" => push_rtf_char(
                        '\u{2018}',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "rquote" => push_rtf_char(
                        '\u{2019}',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "ldblquote" => push_rtf_char(
                        '\u{201C}',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "rdblquote" => push_rtf_char(
                        '\u{201D}',
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    ),
                    "paperw" => {
                        if let Some(tw) = param {
                            if tw >= 1440 {
                                ir.page_setup.page_width_pt = (tw as f32) / 20.0;
                            }
                        }
                    }
                    "paperh" => {
                        if let Some(tw) = param {
                            if tw >= 1440 {
                                ir.page_setup.page_height_pt = (tw as f32) / 20.0;
                            }
                        }
                    }
                    "margt" => {
                        if let Some(tw) = param {
                            if tw >= 0 {
                                ir.page_setup.top_margin_pt = (tw as f32) / 20.0;
                            }
                        }
                    }
                    "margb" => {
                        if let Some(tw) = param {
                            if tw >= 0 {
                                ir.page_setup.bottom_margin_pt = (tw as f32) / 20.0;
                            }
                        }
                    }
                    "margl" => {
                        if let Some(tw) = param {
                            if tw >= 0 {
                                ir.page_setup.left_margin_pt = (tw as f32) / 20.0;
                            }
                        }
                    }
                    "margr" => {
                        if let Some(tw) = param {
                            if tw >= 0 {
                                ir.page_setup.right_margin_pt = (tw as f32) / 20.0;
                            }
                        }
                    }
                    _ => {}
                }
            }
            b'\r' | b'\n' => {
                i += 1;
            }
            other => {
                flush_pending_hex_bytes(
                    &mut pending_hex_bytes,
                    codepage,
                    &cur,
                    &font_table,
                    &color_table,
                    &mut cur_spans,
                    &mut cur_span_exts,
                    &mut header_buf,
                    &mut footer_buf,
                    &mut cur_footnote_buf,
                    &mut list_prefix_buf,
                    &mut cur_font_name,
                    &mut emitted_bytes,
                );
                i += 1;
                if cur.dest == RtfDestination::ColorTable && other == b';' {
                    if let (Some(r), Some(g), Some(b_c)) =
                        (col_r.take(), col_g.take(), col_b.take())
                    {
                        color_table.push(Some(format!("#{:02X}{:02X}{:02X}", r, g, b_c)));
                    } else if color_table.len() > 1 {
                        color_table.push(None);
                    }
                    continue;
                }
                if skip_chars > 0 {
                    skip_chars -= 1;
                    continue;
                }
                if other < 0x80 {
                    push_rtf_char(
                        other as char,
                        &cur,
                        &font_table,
                        &color_table,
                        &mut cur_spans,
                        &mut cur_span_exts,
                        &mut header_buf,
                        &mut footer_buf,
                        &mut cur_footnote_buf,
                        &mut list_prefix_buf,
                        &mut cur_font_name,
                        &mut emitted_bytes,
                    );
                } else {
                    pending_hex_bytes.push(other);
                }
                if emitted_bytes > max_output_bytes {
                    return Err(InteropError::Budget(BudgetViolation::EntryBytesExceeded {
                        actual: emitted_bytes,
                        limit: max_output_bytes,
                    }));
                }
            }
        }
    }

    flush_pending_hex_bytes(
        &mut pending_hex_bytes,
        codepage,
        &cur,
        &font_table,
        &color_table,
        &mut cur_spans,
        &mut cur_span_exts,
        &mut header_buf,
        &mut footer_buf,
        &mut cur_footnote_buf,
        &mut list_prefix_buf,
        &mut cur_font_name,
        &mut emitted_bytes,
    );

    if !stack.is_empty() {
        return Err(InteropError::MalformedXml(
            "unclosed RTF group brace '{'".to_string(),
        ));
    }

    flush_rtf_paragraph(
        &cur,
        &mut cur_spans,
        &mut cur_span_exts,
        &mut pending_table_rows,
        &cur_row_widths_pt,
        budget,
        &mut ir,
        &mut ext,
    )?;
    flush_pending_rtf_table(&mut pending_table_rows, &cur_row_widths_pt, budget, &mut ir)?;

    if !header_buf.trim().is_empty() {
        ir.header_text = header_buf.trim().to_string();
    }
    if !footer_buf.trim().is_empty() {
        ir.footer_text = footer_buf.trim().to_string();
    }
    Ok((ir, ext))
}

#[allow(clippy::too_many_arguments)]
fn flush_rtf_paragraph(
    cur: &RtfState,
    cur_spans: &mut Vec<InteropSpan>,
    cur_span_exts: &mut Vec<Option<InteropSpanExt>>,
    pending_table_rows: &mut Vec<(Vec<InteropTableCell>, bool)>,
    col_widths_pt: &[f32],
    budget: &SecurityBudget,
    ir: &mut InteropDocumentIr,
    ext: &mut InteropIrExtensions,
) -> Result<(), InteropError> {
    flush_pending_rtf_table(pending_table_rows, col_widths_pt, budget, ir)?;
    let spans = std::mem::take(cur_spans);
    let span_exts = std::mem::take(cur_span_exts);
    let has_content = spans
        .iter()
        .any(|s| s.footnote_id.is_some() || !s.text.trim().is_empty());
    if !has_content {
        return Ok(());
    }
    let block_idx = ir.blocks.len();
    for (si, se_opt) in span_exts.into_iter().enumerate() {
        if let Some(se) = se_opt {
            ext.span_ext.insert((block_idx, si), se);
        }
    }

    if let Some(ordered) = cur.list_ordered {
        ir.blocks.push(InteropBlock::ListItem {
            ordered,
            level: cur.list_level.min(8),
            spans,
        });
    } else {
        let heading_lv = infer_rtf_heading_level(&spans);
        if let Some(lv) = heading_lv {
            if ir.title == "Pages Document" {
                let t: String = spans.iter().map(|s| s.text.as_str()).collect();
                if !t.trim().is_empty() {
                    ir.title = t.trim().to_string();
                }
            }
            ir.blocks.push(InteropBlock::Heading { level: lv, spans });
        } else {
            if cur.left_indent_twips >= 600 {
                ext.block_ext.insert(
                    block_idx,
                    InteropBlockExt {
                        is_blockquote: true,
                        ..InteropBlockExt::default()
                    },
                );
            }
            ir.blocks.push(InteropBlock::Paragraph {
                alignment: cur.alignment,
                spans,
            });
        }
    }
    Ok(())
}

fn infer_rtf_heading_level(spans: &[InteropSpan]) -> Option<u8> {
    let first = spans.iter().find(|s| !s.text.trim().is_empty())?;
    if !first.bold {
        return None;
    }
    let sz = first.font_size_pt?;
    if sz >= 20.0 {
        Some(1)
    } else if sz >= 16.0 {
        Some(2)
    } else if sz >= 13.5 {
        Some(3)
    } else {
        None
    }
}

fn flush_pending_rtf_table(
    pending_table_rows: &mut Vec<(Vec<InteropTableCell>, bool)>,
    col_widths_pt: &[f32],
    budget: &SecurityBudget,
    ir: &mut InteropDocumentIr,
) -> Result<(), InteropError> {
    if pending_table_rows.is_empty() {
        return Ok(());
    }
    let rows_data = std::mem::take(pending_table_rows);
    let rows = rows_data.len() as u32;
    let cols = rows_data.iter().map(|(r, _)| r.len()).max().unwrap_or(0) as u32;
    if rows == 0 || cols == 0 {
        return Ok(());
    }
    budget.check_table_cells(rows, cols)?;
    let mut header_rows = 0u32;
    let mut grid = Vec::with_capacity(rows as usize);
    for (ri, (mut row_cells, is_hdr)) in rows_data.into_iter().enumerate() {
        if is_hdr && header_rows == (ri as u32) {
            header_rows += 1;
        }
        row_cells.resize_with(cols as usize, InteropTableCell::default);
        grid.push(row_cells);
    }
    if header_rows == 0 && rows > 1 {
        header_rows = 1;
    }
    let widths = if col_widths_pt.len() == cols as usize {
        col_widths_pt.to_vec()
    } else {
        vec![120.0; cols as usize]
    };
    ir.blocks.push(InteropBlock::Table(InteropTable {
        name: "Table 1".to_string(),
        rows,
        cols,
        header_rows,
        col_widths_pt: widths,
        cells: grid,
    }));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn flush_pending_hex_bytes(
    buf: &mut Vec<u8>,
    codepage: u32,
    cur: &RtfState,
    font_table: &BTreeMap<usize, String>,
    color_table: &[Option<String>],
    cur_spans: &mut Vec<InteropSpan>,
    cur_span_exts: &mut Vec<Option<InteropSpanExt>>,
    header_buf: &mut String,
    footer_buf: &mut String,
    cur_footnote_buf: &mut String,
    list_prefix_buf: &mut String,
    cur_font_name: &mut String,
    emitted_bytes: &mut usize,
) {
    if buf.is_empty() {
        return;
    }
    let raw = std::mem::take(buf);
    let decoded = if codepage == 65001 {
        String::from_utf8_lossy(&raw).into_owned()
    } else {
        raw.iter().map(|&b| decode_cp1252_byte(b)).collect()
    };
    for ch in decoded.chars() {
        push_rtf_char(
            ch,
            cur,
            font_table,
            color_table,
            cur_spans,
            cur_span_exts,
            header_buf,
            footer_buf,
            cur_footnote_buf,
            list_prefix_buf,
            cur_font_name,
            emitted_bytes,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn push_rtf_char(
    ch: char,
    cur: &RtfState,
    font_table: &BTreeMap<usize, String>,
    color_table: &[Option<String>],
    cur_spans: &mut Vec<InteropSpan>,
    cur_span_exts: &mut Vec<Option<InteropSpanExt>>,
    header_buf: &mut String,
    footer_buf: &mut String,
    cur_footnote_buf: &mut String,
    list_prefix_buf: &mut String,
    cur_font_name: &mut String,
    emitted_bytes: &mut usize,
) {
    *emitted_bytes = emitted_bytes.saturating_add(ch.len_utf8());
    match cur.dest {
        RtfDestination::Ignore | RtfDestination::ColorTable => {}
        RtfDestination::FontTable => cur_font_name.push(ch),
        RtfDestination::Header => header_buf.push(ch),
        RtfDestination::Footer => footer_buf.push(ch),
        RtfDestination::Footnote => cur_footnote_buf.push(ch),
        RtfDestination::ListPrefix => list_prefix_buf.push(ch),
        RtfDestination::Body => {
            let fam = font_table.get(&cur.font_idx).cloned();
            let monospace = fam.as_deref().is_some_and(|f| {
                let low = f.to_ascii_lowercase();
                low.contains("menlo") || low.contains("mono") || low.contains("courier")
            });
            let color_hex = color_table.get(cur.color_idx).cloned().flatten();
            let bg_hex = color_table.get(cur.bg_color_idx).cloned().flatten();
            let font_size_pt = cur.font_size_half_pt.map(|hp| (hp as f32) * 0.5);
            let next_sp = InteropSpan {
                text: String::new(),
                bold: cur.bold,
                italic: cur.italic,
                underline: cur.underline,
                strikethru: cur.strikethru,
                superscript: cur.superscript,
                subscript: cur.subscript,
                monospace,
                font_size_pt,
                color_hex,
                link_url: None,
                footnote_id: None,
            };
            let next_se = if fam.is_some() || bg_hex.is_some() {
                Some(InteropSpanExt {
                    font_family: fam,
                    background_color_hex: bg_hex,
                    ..InteropSpanExt::default()
                })
            } else {
                None
            };
            let can_merge =
                cur_spans
                    .last()
                    .zip(cur_span_exts.last())
                    .is_some_and(|(prev, prev_se)| {
                        prev.footnote_id.is_none()
                            && prev.bold == next_sp.bold
                            && prev.italic == next_sp.italic
                            && prev.underline == next_sp.underline
                            && prev.strikethru == next_sp.strikethru
                            && prev.superscript == next_sp.superscript
                            && prev.subscript == next_sp.subscript
                            && prev.monospace == next_sp.monospace
                            && prev.font_size_pt == next_sp.font_size_pt
                            && prev.color_hex == next_sp.color_hex
                            && *prev_se == next_se
                    });
            if can_merge {
                if let Some(last) = cur_spans.last_mut() {
                    last.text.push(ch);
                }
            } else {
                let mut sp = next_sp;
                sp.text.push(ch);
                cur_spans.push(sp);
                cur_span_exts.push(next_se);
            }
        }
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_cp1252_byte(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        other => other as char,
    }
}
