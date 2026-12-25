#![forbid(unsafe_code)]

use crate::{
    CharacterStyleSummary, FootnoteEntry, HyperlinkSpan, ListKind, ModelError, PagesDocument,
    PagesTable, ParagraphStyleSummary, OBJECT_REPLACEMENT_CHAR,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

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

fn format_markdown_table(tbl: &PagesTable) -> String {
    if tbl.rows == 0 || tbl.cols == 0 {
        return String::new();
    }
    let mut lines = Vec::with_capacity((tbl.rows as usize) + 1);
    for r in 0..tbl.rows {
        let mut row_cells = Vec::with_capacity(tbl.cols as usize);
        for c in 0..tbl.cols {
            let txt = tbl
                .get_cell(r, c)
                .value
                .display_text()
                .replace('\n', " ")
                .replace('|', "\\|");
            row_cells.push(txt);
        }
        lines.push(format!("| {} |", row_cells.join(" | ")));
        if r == 0 {
            let seps: Vec<&str> = (0..tbl.cols).map(|_| "---").collect();
            lines.push(format!("| {} |", seps.join(" | ")));
        }
    }
    lines.join("\n")
}

/// Computes or performs `render_document_markdown` in `markdown`.
pub fn render_document_markdown(doc: &mut PagesDocument) -> Result<String, ModelError> {
    let snap = doc.read_body_snapshot()?;
    let para_styles = doc.paragraph_styles()?;
    let char_styles = doc.character_styles()?;
    let list_styles = doc.list_styles()?;
    let hyperlinks = doc.hyperlinks()?;
    let footnotes = doc.footnotes()?;
    let tables = doc.tables()?;

    let mut pmap: BTreeMap<ObjectId, ParagraphStyleSummary> = BTreeMap::new();
    for s in para_styles {
        pmap.insert(s.id, s);
    }
    let mut fn_by_u16: BTreeMap<u32, &FootnoteEntry> = BTreeMap::new();
    for f in &footnotes {
        fn_by_u16.insert(f.anchor_utf16, f);
    }
    let mut tbl_by_u16: BTreeMap<u32, &PagesTable> = BTreeMap::new();
    for t in &tables {
        tbl_by_u16.insert(t.anchor_utf16, t);
    }

    let mut del_ranges: Vec<(u32, u32)> = Vec::new();
    let total_u16 = snap.text.encode_utf16().count() as u32;
    for (s, e, _) in crate::rich::paired_object_spans(&snap.deletion_runs, total_u16) {
        del_ranges.push((s, e));
    }

    let mut out_blocks: Vec<String> = Vec::new();
    let mut u16_cursor = 0u32;
    let mut numbered_counters = [1u32; 9];

    for raw_para in snap.text.split('\n') {
        let para_len_u16 = raw_para.encode_utf16().count() as u32;
        let para_end_u16 = u16_cursor + para_len_u16;

        let trimmed = raw_para
            .trim_matches(|c: char| c == ' ' || c == '\t' || c == '\u{0005}' || c == '\u{0004}');
        if trimmed == "\u{FFFC}" {
            let att_pos = u16_cursor
                + raw_para
                    .chars()
                    .take_while(|&c| c != OBJECT_REPLACEMENT_CHAR)
                    .map(|c| c.len_utf16() as u32)
                    .sum::<u32>();
            if let Some(tbl) = tbl_by_u16.get(&att_pos) {
                out_blocks.push(format_markdown_table(tbl));
                u16_cursor = para_end_u16 + 1;
                continue;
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
            .map(|d| d.first as usize)
            .unwrap_or(0)
            .min(8);

        let mut inline_buf = String::with_capacity(raw_para.len() + 16);
        let mut pos_u16 = u16_cursor;

        let mut cur_bold = false;
        let mut cur_italic = false;
        let mut cur_strike = false;
        let mut cur_code = false;
        let mut active_link: Option<&HyperlinkSpan> = None;

        let close_marks =
            |buf: &mut String, b: &mut bool, it: &mut bool, st: &mut bool, cd: &mut bool| {
                if *cd {
                    buf.push('`');
                    *cd = false;
                }
                if *st {
                    buf.push_str("~~");
                    *st = false;
                }
                if *it {
                    buf.push('*');
                    *it = false;
                }
                if *b {
                    buf.push_str("**");
                    *b = false;
                }
            };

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

            if let Some(lk) = active_link {
                if pos_u16 >= lk.utf16_end {
                    close_marks(
                        &mut inline_buf,
                        &mut cur_bold,
                        &mut cur_italic,
                        &mut cur_strike,
                        &mut cur_code,
                    );
                    inline_buf.push_str(&format!("]({})", lk.url));
                    active_link = None;
                }
            }

            if ch == OBJECT_REPLACEMENT_CHAR {
                close_marks(
                    &mut inline_buf,
                    &mut cur_bold,
                    &mut cur_italic,
                    &mut cur_strike,
                    &mut cur_code,
                );
                if let Some(fn_ent) = fn_by_u16.get(&pos_u16) {
                    inline_buf.push_str(&format!("[^{}]", fn_ent.number));
                }
                pos_u16 += cw;
                continue;
            }

            let next_link = hyperlinks
                .iter()
                .find(|h| pos_u16 >= h.utf16_start && pos_u16 < h.utf16_end);
            if active_link.is_none() && next_link.is_some() {
                close_marks(
                    &mut inline_buf,
                    &mut cur_bold,
                    &mut cur_italic,
                    &mut cur_strike,
                    &mut cur_code,
                );
                inline_buf.push('[');
                active_link = next_link;
            }

            let cs: Option<&CharacterStyleSummary> = snap
                .char_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= pos_u16)
                .and_then(|r| r.style_id)
                .and_then(|id| char_styles.get(&id));

            let want_bold = cs.map(|c| c.bold).unwrap_or(false);
            let want_italic = cs.map(|c| c.italic).unwrap_or(false);
            let want_strike = cs.map(|c| c.strikethru).unwrap_or(false);
            let want_code = cs.map(|c| c.monospace).unwrap_or(false);

            if (want_bold != cur_bold)
                || (want_italic != cur_italic)
                || (want_strike != cur_strike)
                || (want_code != cur_code)
            {
                close_marks(
                    &mut inline_buf,
                    &mut cur_bold,
                    &mut cur_italic,
                    &mut cur_strike,
                    &mut cur_code,
                );
                if want_bold {
                    inline_buf.push_str("**");
                    cur_bold = true;
                }
                if want_italic {
                    inline_buf.push('*');
                    cur_italic = true;
                }
                if want_strike {
                    inline_buf.push_str("~~");
                    cur_strike = true;
                }
                if want_code {
                    inline_buf.push('`');
                    cur_code = true;
                }
            }

            let normalized = if ch == '\u{00A0}' { ' ' } else { ch };
            inline_buf.push(normalized);
            pos_u16 += cw;
        }

        close_marks(
            &mut inline_buf,
            &mut cur_bold,
            &mut cur_italic,
            &mut cur_strike,
            &mut cur_code,
        );
        if let Some(lk) = active_link {
            inline_buf.push_str(&format!("]({})", lk.url));
        }

        let clean_line = inline_buf.trim();
        if clean_line.is_empty() {
            if active_list == ListKind::None {
                numbered_counters = [1u32; 9];
            }
            u16_cursor = para_end_u16 + 1;
            continue;
        }

        match active_list {
            ListKind::Bullet => {
                let indent = "  ".repeat(list_level);
                out_blocks.push(format!("{}- {}", indent, clean_line));
            }
            ListKind::Numbered => {
                let indent = "  ".repeat(list_level);
                let n = numbered_counters[list_level];
                numbered_counters[list_level] += 1;
                for deeper in &mut numbered_counters[(list_level + 1)..] {
                    *deeper = 1;
                }
                out_blocks.push(format!("{}{}. {}", indent, n, clean_line));
            }
            ListKind::None => {
                numbered_counters = [1u32; 9];
                if let Some(lv) = active_para.and_then(infer_heading_level) {
                    let hashes = "#".repeat(lv as usize);
                    out_blocks.push(format!("{} {}", hashes, clean_line));
                } else {
                    out_blocks.push(clean_line.to_string());
                }
            }
        }

        u16_cursor = para_end_u16 + 1;
    }

    let charts = doc.charts()?;
    for ch in &charts {
        out_blocks.push(format!(
            "[Chart: {} ({})]",
            ch.spec.title,
            ch.spec.kind.canonical_name()
        ));
    }

    let equations = doc.equations()?;
    for eq in &equations {
        if !eq.latex_source.is_empty() {
            if eq.display_mode {
                out_blocks.push(format!("$${}$$", eq.latex_source));
            } else {
                out_blocks.push(format!("${}$", eq.latex_source));
            }
        }
    }

    let floating = doc.floating_shapes()?;
    for sh in &floating {
        let body = sh.text.trim();
        if !body.is_empty() {
            let quoted = body
                .lines()
                .map(|l| format!("> {}", l))
                .collect::<Vec<_>>()
                .join("\n");
            out_blocks.push(quoted);
        }
    }

    if !footnotes.is_empty() {
        for f in &footnotes {
            out_blocks.push(format!("[^{}]: {}", f.number, f.text.trim()));
        }
    }

    Ok(out_blocks.join("\n\n"))
}
