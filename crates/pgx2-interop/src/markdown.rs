#![forbid(unsafe_code)]

//! Pure-Rust `SecurityBudget`-bounded CommonMark + GFM Markdown importer.

use crate::extensions::{materialize_ir_with_extensions, InteropBlockExt, InteropIrExtensions};
use crate::ir::{InteropBlock, InteropDocumentIr, InteropSpan, InteropTable, InteropTableCell};
use crate::xml_pull::InteropError;
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_model::{CellAlign, PagesDocument, TextAlignment};
use std::collections::BTreeMap;

const MAX_MARKDOWN_LINES: usize = 200_000;

/// Imports Markdown text (CommonMark + GFM tables/strikethrough) into a [`PagesDocument`] under `budget`.
#[doc(hidden)]
pub fn import_markdown_to_pages(
    markdown: &str,
    budget: &SecurityBudget,
) -> Result<PagesDocument, InteropError> {
    let (ir, ext) = parse_markdown_into_ir(markdown, budget)?;
    materialize_ir_with_extensions(&ir, &ext, budget)
}

/// Parses Markdown text into [`InteropDocumentIr`] and [`InteropIrExtensions`] under `budget`.
#[doc(hidden)]
pub fn parse_markdown_into_ir(
    markdown: &str,
    budget: &SecurityBudget,
) -> Result<(InteropDocumentIr, InteropIrExtensions), InteropError> {
    budget.validate()?;
    budget.check_entry_bytes(markdown.len())?;

    let lines: Vec<&str> = markdown.lines().collect();
    if lines.len() > MAX_MARKDOWN_LINES {
        return Err(InteropError::MalformedXml(format!(
            "Markdown line count {} exceeds limit {}",
            lines.len(),
            MAX_MARKDOWN_LINES
        )));
    }

    let max_depth = budget.max_interop_xml_depth().max(4);
    let mut ir = InteropDocumentIr::default();
    let mut ext = InteropIrExtensions::default();

    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence_char = trimmed.chars().next().unwrap_or('`');
            let fence_len = trimmed.chars().take_while(|&c| c == fence_char).count();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                let lt = lines[i].trim();
                let closing = lt.chars().take_while(|&c| c == fence_char).count();
                if closing >= fence_len && lt.chars().all(|c| c == fence_char) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            let body = code_lines.join("\n");
            if !body.is_empty() {
                ir.blocks.push(InteropBlock::Paragraph {
                    alignment: TextAlignment::Left,
                    spans: vec![InteropSpan {
                        text: body,
                        monospace: true,
                        ..InteropSpan::default()
                    }],
                });
            }
            continue;
        }

        if is_horizontal_rule(trimmed) {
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
            i += 1;
            continue;
        }

        if let Some((level, heading_text)) = parse_atx_heading(trimmed) {
            let spans = parse_inline_markdown(heading_text, 0, max_depth)?;
            if ir.title == "Pages Document" && level == 1 {
                let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
                if !plain.trim().is_empty() {
                    ir.title = plain.trim().to_string();
                }
            }
            ir.blocks.push(InteropBlock::Heading { level, spans });
            i += 1;
            continue;
        }

        if i + 1 < lines.len() && is_gfm_table_header(line, lines[i + 1]) {
            let (table, consumed) = parse_gfm_table(&lines[i..], budget)?;
            ir.blocks.push(InteropBlock::Table(table));
            i += consumed;
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim_start();
                if let Some(rest) = t.strip_prefix('>') {
                    quote_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
                    i += 1;
                } else {
                    break;
                }
            }
            let joined = quote_lines.join(" ").trim().to_string();
            if !joined.is_empty() {
                let bidx = ir.blocks.len();
                ext.block_ext.insert(
                    bidx,
                    InteropBlockExt {
                        is_blockquote: true,
                        ..InteropBlockExt::default()
                    },
                );
                let spans = parse_inline_markdown(&joined, 0, max_depth)?;
                ir.blocks.push(InteropBlock::Paragraph {
                    alignment: TextAlignment::Natural,
                    spans,
                });
            }
            continue;
        }

        if let Some((ordered, level, item_text)) = parse_list_item(line) {
            let spans = parse_inline_markdown(item_text, 0, max_depth)?;
            ir.blocks.push(InteropBlock::ListItem {
                ordered,
                level,
                spans,
            });
            i += 1;
            continue;
        }

        if i + 1 < lines.len() {
            let next_t = lines[i + 1].trim();
            if !next_t.is_empty() && next_t.chars().all(|c| c == '=') && next_t.len() >= 3 {
                let spans = parse_inline_markdown(trimmed, 0, max_depth)?;
                if ir.title == "Pages Document" {
                    let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
                    if !plain.trim().is_empty() {
                        ir.title = plain.trim().to_string();
                    }
                }
                ir.blocks.push(InteropBlock::Heading { level: 1, spans });
                i += 2;
                continue;
            }
            if !next_t.is_empty() && next_t.chars().all(|c| c == '-') && next_t.len() >= 3 {
                let spans = parse_inline_markdown(trimmed, 0, max_depth)?;
                ir.blocks.push(InteropBlock::Heading { level: 2, spans });
                i += 2;
                continue;
            }
        }

        let mut para_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let nxt = lines[i];
            let nt = nxt.trim();
            if nt.is_empty()
                || nt.starts_with("```")
                || nt.starts_with("~~~")
                || nt.starts_with('>')
                || is_horizontal_rule(nt)
                || parse_atx_heading(nt).is_some()
                || parse_list_item(nxt).is_some()
                || (i + 1 < lines.len() && is_gfm_table_header(nxt, lines[i + 1]))
            {
                break;
            }
            para_lines.push(nt);
            i += 1;
        }
        let joined = para_lines.join(" ");
        let spans = parse_inline_markdown(&joined, 0, max_depth)?;
        if spans.iter().any(|s| !s.text.trim().is_empty()) {
            ir.blocks.push(InteropBlock::Paragraph {
                alignment: TextAlignment::Natural,
                spans,
            });
        }
    }

    Ok((ir, ext))
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let non_ws: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if non_ws.len() < 3 {
        return false;
    }
    let first = non_ws[0];
    matches!(first, '-' | '*' | '_') && non_ws.iter().all(|&c| c == first)
}

fn parse_atx_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let content = rest.trim().trim_end_matches('#').trim();
    Some((hashes as u8, content))
}

fn parse_list_item(line: &str) -> Option<(bool, u8, &str)> {
    let indent_spaces: usize = line
        .chars()
        .take_while(|&c| c == ' ' || c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let rest = line.trim_start();
    let level = ((indent_spaces / 2).min(8)) as u8;

    if let Some(after) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        return Some((false, level, after.trim()));
    }

    let digit_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_len > 0 && digit_len <= 9 {
        let tail = &rest[digit_len..];
        if let Some(after) = tail.strip_prefix(". ").or_else(|| tail.strip_prefix(") ")) {
            return Some((true, level, after.trim()));
        }
    }
    None
}

fn split_gfm_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let inner = t.strip_prefix('|').unwrap_or(t);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '|' {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn parse_gfm_alignment_row(line: &str) -> Option<Vec<CellAlign>> {
    if !line.contains('|') && !line.contains('-') {
        return None;
    }
    let parts = split_gfm_row(line);
    if parts.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(parts.len());
    for part in &parts {
        let p = part.trim();
        if p.is_empty() {
            return None;
        }
        let left_colon = p.starts_with(':');
        let right_colon = p.ends_with(':');
        let dashes = p.trim_matches(':');
        if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
            return None;
        }
        let align = match (left_colon, right_colon) {
            (true, true) => CellAlign::Center,
            (false, true) => CellAlign::Right,
            _ => CellAlign::Auto,
        };
        aligns.push(align);
    }
    Some(aligns)
}

fn is_gfm_table_header(header_line: &str, sep_line: &str) -> bool {
    if !header_line.contains('|') {
        return false;
    }
    let Some(aligns) = parse_gfm_alignment_row(sep_line) else {
        return false;
    };
    let hcells = split_gfm_row(header_line);
    !hcells.is_empty() && hcells.len() == aligns.len()
}

fn parse_gfm_table(
    slice: &[&str],
    budget: &SecurityBudget,
) -> Result<(InteropTable, usize), InteropError> {
    let header_cells = split_gfm_row(slice[0]);
    let aligns = parse_gfm_alignment_row(slice[1]).unwrap_or_default();
    let cols = header_cells.len();
    let mut rows_vec: Vec<Vec<InteropTableCell>> = Vec::new();

    let hdr_row: Vec<InteropTableCell> = header_cells
        .into_iter()
        .enumerate()
        .map(|(ci, txt)| InteropTableCell {
            text: txt,
            number: None,
            formula: None,
            align: aligns.get(ci).copied().unwrap_or(CellAlign::Auto),
            row_span: 1,
            col_span: 1,
            bold: true,
            shaded: true,
        })
        .collect();
    rows_vec.push(hdr_row);

    let mut consumed = 2usize;
    while consumed < slice.len() {
        let line = slice[consumed];
        let t = line.trim();
        if t.is_empty() || !t.contains('|') {
            break;
        }
        let raw_cells = split_gfm_row(t);
        let mut row_cells = Vec::with_capacity(cols);
        for ci in 0..cols {
            let txt = raw_cells.get(ci).cloned().unwrap_or_default();
            let num = txt.parse::<f64>().ok();
            row_cells.push(InteropTableCell {
                text: txt,
                number: num,
                formula: None,
                align: aligns.get(ci).copied().unwrap_or(CellAlign::Auto),
                row_span: 1,
                col_span: 1,
                bold: false,
                shaded: false,
            });
        }
        rows_vec.push(row_cells);
        consumed += 1;
        budget.check_table_cells(rows_vec.len() as u32, cols as u32)?;
    }

    budget.check_table_cells(rows_vec.len() as u32, cols as u32)?;
    Ok((
        InteropTable {
            name: "Table 1".to_string(),
            rows: rows_vec.len() as u32,
            cols: cols as u32,
            header_rows: 1,
            col_widths_pt: vec![120.0; cols],
            cells: rows_vec,
        },
        consumed,
    ))
}

fn parse_inline_markdown(
    input: &str,
    depth: usize,
    max_depth: usize,
) -> Result<Vec<InteropSpan>, InteropError> {
    if depth > max_depth {
        return Err(InteropError::Budget(
            BudgetViolation::InteropXmlDepthExceeded {
                actual: depth,
                limit: max_depth,
            },
        ));
    }
    let mut out: Vec<InteropSpan> = Vec::new();
    let mut plain_buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    let flush_plain = |buf: &mut String, dst: &mut Vec<InteropSpan>| {
        if !buf.is_empty() {
            dst.push(InteropSpan::plain(std::mem::take(buf)));
        }
    };

    let link_brackets = build_markdown_link_bracket_map(input);
    let last_close_paren = if link_brackets.is_empty() {
        None
    } else {
        input.rfind(')')
    };

    while i < bytes.len() {
        let rest = &input[i..];

        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if let Some(ch) = input[i + 1..].chars().next() {
                plain_buf.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
        }

        if bytes[i] == b'`' {
            if let Some(end_rel) = rest[1..].find('`') {
                flush_plain(&mut plain_buf, &mut out);
                let code_txt = &rest[1..1 + end_rel];
                if !code_txt.is_empty() {
                    out.push(InteropSpan {
                        text: code_txt.to_string(),
                        monospace: true,
                        ..InteropSpan::default()
                    });
                }
                i += 2 + end_rel;
                continue;
            }
        }

        if bytes[i] == b'[' {
            if let Some((label, url, total_len)) =
                parse_markdown_link_indexed(input, i, &link_brackets, last_close_paren)
            {
                flush_plain(&mut plain_buf, &mut out);
                let inner_spans = parse_inline_markdown(label, depth + 1, max_depth)?;
                for mut sp in inner_spans {
                    sp.link_url = Some(url.to_string());
                    out.push(sp);
                }
                i += total_len;
                continue;
            }
        }

        if let Some(after_tilde) = rest.strip_prefix("~~") {
            if let Some(end_rel) = after_tilde.find("~~") {
                if end_rel > 0 {
                    flush_plain(&mut plain_buf, &mut out);
                    let inner_spans =
                        parse_inline_markdown(&after_tilde[..end_rel], depth + 1, max_depth)?;
                    for mut sp in inner_spans {
                        sp.strikethru = true;
                        out.push(sp);
                    }
                    i += 4 + end_rel;
                    continue;
                }
            }
        }

        if rest.starts_with("**") || rest.starts_with("__") {
            let delim = &rest[..2];
            if let Some(end_rel) = rest[2..].find(delim) {
                if end_rel > 0 {
                    flush_plain(&mut plain_buf, &mut out);
                    let inner_spans =
                        parse_inline_markdown(&rest[2..2 + end_rel], depth + 1, max_depth)?;
                    for mut sp in inner_spans {
                        sp.bold = true;
                        out.push(sp);
                    }
                    i += 4 + end_rel;
                    continue;
                }
            }
        }

        if (bytes[i] == b'*' || bytes[i] == b'_')
            && !rest.starts_with("**")
            && !rest.starts_with("__")
        {
            let delim = bytes[i] as char;
            if let Some(end_rel) = rest[1..].find(delim) {
                if end_rel > 0 {
                    flush_plain(&mut plain_buf, &mut out);
                    let inner_spans =
                        parse_inline_markdown(&rest[1..1 + end_rel], depth + 1, max_depth)?;
                    for mut sp in inner_spans {
                        sp.italic = true;
                        out.push(sp);
                    }
                    i += 2 + end_rel;
                    continue;
                }
            }
        }

        if let Some(ch) = rest.chars().next() {
            plain_buf.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    flush_plain(&mut plain_buf, &mut out);
    Ok(out)
}

fn build_markdown_link_bracket_map(input: &str) -> BTreeMap<usize, usize> {
    let bytes = input.as_bytes();
    if !bytes.windows(2).any(|w| w == b"](") {
        return BTreeMap::new();
    }
    let mut stack = Vec::new();
    let mut pairs = BTreeMap::new();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'[' {
            stack.push(idx);
        } else if b == b']' {
            if let Some(open_idx) = stack.pop() {
                if bytes.get(idx + 1) == Some(&b'(') {
                    pairs.insert(open_idx, idx);
                }
            }
        }
    }
    pairs
}

fn parse_markdown_link_indexed<'a>(
    input: &'a str,
    open_idx: usize,
    link_brackets: &BTreeMap<usize, usize>,
    last_close_paren: Option<usize>,
) -> Option<(&'a str, &'a str, usize)> {
    let close_idx = *link_brackets.get(&open_idx)?;
    let paren_open = close_idx + 1;
    let url_start = paren_open + 1;
    let lcp = last_close_paren?;
    if url_start > lcp {
        return None;
    }
    let after_paren = &input[url_start..];
    let close_paren_rel = after_paren.find(')')?;
    let label = &input[open_idx + 1..close_idx];
    let url = after_paren[..close_paren_rel].trim();
    let total = (url_start + close_paren_rel + 1) - open_idx;
    Some((label, url, total))
}
