#![forbid(unsafe_code)]

use crate::model09::{
    Pages09Cell, Pages09CharStyle, Pages09Chart, Pages09Document, Pages09Equation,
    Pages09FloatingShape, Pages09Footnote, Pages09GraphicStyle, Pages09Inline, Pages09InlineImage,
    Pages09LayoutBlock, Pages09LayoutStyle, Pages09ListStyle, Pages09Metadata, Pages09ParaStyle,
    Pages09Paragraph, Pages09PrintInfo, Pages09Section, Pages09Table,
};
use crate::Legacy09Error;
use pgx2_contracts::{Affine2DQ26, RectQ26, SecurityBudget};
use pgx2_model::{
    build_character_style_object, build_comment_objects, build_footnote_objects,
    build_hyperlink_object, build_inline_image_objects, build_paragraph_style_rich,
    encode_object_attribute_table, encode_table_archive_objects, CanvasPageSpec,
    CharacterStyleSummary, ColumnLayoutSpec, DocumentMode, FacingPagesSpec, FloatingShape,
    FrameColumnSpec, HeaderFooterTriad, InlineImage, LineSpacingMode, LinkedTextFrame,
    LinkedTextThreadGraph, ListKind, PageNumberFormat, PageNumberStartMode, PageSetup, PagesChart,
    PagesDocument, PagesEquation, PagesTable, ParaDataEntry, RgbaColor, SectionMasterSet,
    SectionPageNumbering, SectionStartKind, ShapeAnchor, StyleRun, TabStopAlignment, TableCell,
    TextAlignment, TextCapitalization, TextWrapMode, ThreadColorTag, VerticalTextAlign,
    OBJECT_REPLACEMENT_CHAR, SECTION_BREAK_CHAR,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

pub fn migrate_pages09_to_iwa(doc09: &Pages09Document) -> Result<PagesDocument, Legacy09Error> {
    let pi = &doc09.print_info;
    let (page_width_pt, page_height_pt) =
        if (pi.page_width_pt - 595.0).abs() < 0.05 && (pi.page_height_pt - 842.0).abs() < 0.05 {
            (595.28, 841.89)
        } else {
            (pi.page_width_pt, pi.page_height_pt)
        };
    let width_pad = (page_width_pt - pi.page_width_pt).max(0.0);
    let mut setup = PageSetup::default();
    setup.page_width_pt = page_width_pt;
    setup.page_height_pt = page_height_pt;
    setup.left_margin_pt = pi.left_margin_pt;
    setup.right_margin_pt = pi.right_margin_pt + width_pad;
    setup.top_margin_pt = pi.top_margin_pt;
    setup.bottom_margin_pt = pi.bottom_margin_pt;
    setup.header_margin_pt = pi.header_margin_pt;
    setup.footer_margin_pt = pi.footer_margin_pt;
    setup.paper_id = if (pi.page_width_pt - 612.0).abs() < 4.0 {
        "na-letter".to_string()
    } else {
        "iso-a4".to_string()
    };
    setup.header_text = doc09.header_text.clone();
    setup.footer_text = doc09.footer_text.clone();

    let mut doc = PagesDocument::new_with_setup("", setup).map_err(Legacy09Error::Model)?;

    let mut para_style_map: BTreeMap<String, ObjectId> = BTreeMap::new();
    for raw_ps in doc09.para_styles.values() {
        let mut ps = raw_ps.clone();
        let mut stop_fill = ps.clear_paragraph_fill;
        let mut stop_borders = ps.clear_paragraph_borders;
        let mut stop_tabs = ps.clear_tabs;
        let mut stop_ls = ps.clear_line_spacing;
        let mut stop_color = ps.clear_font_color;
        if let Some(mut parent_key) = ps.parent_ident.clone() {
            for _ in 0..8 {
                let Some(parent_ps) = doc09.resolve_para_style(&parent_key) else {
                    break;
                };
                if ps.font_name.is_none() {
                    ps.font_name = parent_ps.font_name.clone();
                }
                if ps.font_size_pt.is_none() {
                    ps.font_size_pt = parent_ps.font_size_pt;
                }
                if ps.bold.is_none() {
                    ps.bold = parent_ps.bold;
                }
                if ps.italic.is_none() {
                    ps.italic = parent_ps.italic;
                }
                if ps.alignment.is_none() {
                    ps.alignment = parent_ps.alignment;
                }
                if ps.space_before_pt.is_none() {
                    ps.space_before_pt = parent_ps.space_before_pt;
                }
                if ps.space_after_pt.is_none() {
                    ps.space_after_pt = parent_ps.space_after_pt;
                }
                if ps.first_line_indent_pt.is_none() {
                    ps.first_line_indent_pt = parent_ps.first_line_indent_pt;
                }
                if ps.left_indent_pt.is_none() {
                    ps.left_indent_pt = parent_ps.left_indent_pt;
                }
                if ps.right_indent_pt.is_none() {
                    ps.right_indent_pt = parent_ps.right_indent_pt;
                }
                if !stop_color && ps.font_color.is_none() {
                    ps.font_color = parent_ps.font_color;
                }
                if !stop_ls && ps.line_spacing.is_none() && ps.line_spacing_mode.is_none() {
                    ps.line_spacing = parent_ps.line_spacing;
                    ps.line_spacing_mode = parent_ps.line_spacing_mode;
                }
                if !stop_fill && ps.paragraph_fill.is_none() {
                    ps.paragraph_fill = parent_ps.paragraph_fill;
                    if parent_ps.is_callout {
                        ps.is_callout = true;
                    }
                }
                if !stop_tabs && ps.tabs.is_empty() && !parent_ps.tabs.is_empty() {
                    ps.tabs = parent_ps.tabs.clone();
                }
                if !stop_borders && ps.border_sides.is_none() {
                    ps.border_sides = parent_ps.border_sides;
                    if ps.border_width_pt.is_none() {
                        ps.border_width_pt = parent_ps.border_width_pt;
                    }
                    if ps.border_color.is_none() {
                        ps.border_color = parent_ps.border_color;
                    }
                    if ps.border_offset_pt.is_none() {
                        ps.border_offset_pt = parent_ps.border_offset_pt;
                    }
                }
                if ps.widow_control.is_none() {
                    ps.widow_control = parent_ps.widow_control;
                }
                stop_fill |= parent_ps.clear_paragraph_fill;
                stop_borders |= parent_ps.clear_paragraph_borders;
                stop_tabs |= parent_ps.clear_tabs;
                stop_ls |= parent_ps.clear_line_spacing;
                stop_color |= parent_ps.clear_font_color;
                match &parent_ps.parent_ident {
                    Some(next) if next != &parent_key => parent_key = next.clone(),
                    _ => break,
                }
            }
        }
        let effective_callout =
            ps.is_callout && !(ps.clear_paragraph_fill && ps.paragraph_fill.is_none());
        let base_id = match ps.outline_level {
            Some(1) => ObjectId(102),
            Some(2..=6) => ObjectId(103),
            _ if effective_callout => ObjectId(104),
            _ => ObjectId(101),
        };
        let sid = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let font_sz = ps.font_size_pt.unwrap_or(match ps.outline_level {
            Some(1) => 18.0,
            Some(2) => 14.0,
            _ => 12.0,
        });
        let bold_h = ps.bold.unwrap_or(ps.outline_level.is_some());
        let mut obj = build_paragraph_style_rich(
            sid,
            doc.stylesheet_id,
            if ps.name.is_empty() { &ps.id } else { &ps.name },
            &ps.ident,
            Some(base_id),
            false,
            ps.alignment.unwrap_or(TextAlignment::Left),
            ps.keep_with_next,
            ps.page_break_before,
            effective_callout,
            ps.first_line_indent_pt.unwrap_or(0.0),
            ps.left_indent_pt.unwrap_or(0.0),
            ps.space_before_pt.unwrap_or(0.0),
            ps.space_after_pt.unwrap_or(0.0),
            font_sz,
            bold_h,
            ps.italic.unwrap_or(false),
            ps.font_name.as_deref().or(Some("Helvetica")),
            ps.font_color,
            ps.line_spacing,
        );
        if let Some(pm) = obj.primary_message_mut() {
            if ps.clear_font_color && ps.font_color.is_none() {
                let mut cprops = pm
                    .get_bytes(11)
                    .and_then(|b| pgx2_wire::RawMessage::decode(b).ok())
                    .unwrap_or_default();
                cprops.set_bool(6, true);
                pm.set_bytes(11, cprops.encode());
            }
            let mut pprops = pm
                .get_bytes(12)
                .and_then(|b| pgx2_wire::RawMessage::decode(b).ok())
                .unwrap_or_default();
            let mut pprops_dirty = false;

            if let Some(ls_mode) = ps.line_spacing_mode {
                let mut ls_msg = pgx2_wire::RawMessage::default();
                match ls_mode {
                    LineSpacingMode::Multiple(m) => {
                        ls_msg.set_varint(1, 0);
                        ls_msg.set_f32(2, m);
                    }
                    LineSpacingMode::AtLeastPt(pt) => {
                        ls_msg.set_varint(1, 1);
                        ls_msg.set_f32(2, pt);
                    }
                    LineSpacingMode::ExactPt(pt) => {
                        ls_msg.set_varint(1, 2);
                        ls_msg.set_f32(2, pt);
                    }
                    LineSpacingMode::MaximumPt(pt) => {
                        ls_msg.set_varint(1, 3);
                        ls_msg.set_f32(2, pt);
                    }
                    LineSpacingMode::BetweenPt(pt) => {
                        ls_msg.set_varint(1, 4);
                        ls_msg.set_f32(2, pt);
                    }
                    _ => {}
                }
                pprops.set_bytes(13, ls_msg.encode());
                pprops_dirty = true;
            } else if ps.clear_line_spacing {
                pprops.set_bool(12, true);
                pprops_dirty = true;
            }

            if let Some(fill_col) = ps.paragraph_fill {
                pprops.set_bytes(6, fill_col.to_tsp_color_bytes());
                pprops_dirty = true;
            } else if ps.clear_paragraph_fill {
                pprops.set_bool(5, true);
                pprops_dirty = true;
            }

            if let Some(ri) = ps.right_indent_pt.filter(|v| v.is_finite() && *v > 0.0) {
                pprops.set_f32(19, ri);
                pprops_dirty = true;
            }

            if !ps.tabs.is_empty() {
                let mut encoded_tabs = Vec::with_capacity(ps.tabs.len());
                for tab in &ps.tabs {
                    let mut tab_entry = pgx2_wire::RawMessage::default();
                    tab_entry.set_f32(1, tab.position_pt);
                    let align_code = match tab.alignment {
                        TabStopAlignment::Center => 1,
                        TabStopAlignment::Right => 2,
                        TabStopAlignment::Decimal => 3,
                        _ => 0,
                    };
                    tab_entry.set_varint(2, align_code);
                    if !tab.leader.is_empty() {
                        tab_entry.set_str(3, &tab.leader);
                    }
                    encoded_tabs.push(tab_entry.encode());
                }
                let mut tabs_arch = pgx2_wire::RawMessage::default();
                tabs_arch.replace_repeated_bytes(1, encoded_tabs);
                pprops.set_bytes(25, tabs_arch.encode());
                pprops_dirty = true;
            } else if ps.clear_tabs {
                pprops.set_bool(24, true);
                pprops_dirty = true;
            } else if let Some(rtab_pt) = doc09.header_footer_master.right_tab_pt {
                let is_hf_style = ps.ident == "paragraph-style-37"
                    || ps.name.eq_ignore_ascii_case("Header & Footer");
                if is_hf_style {
                    let mut tab_entry = pgx2_wire::RawMessage::default();
                    tab_entry.set_f32(1, rtab_pt);
                    tab_entry.set_varint(2, 2);
                    let mut tabs_arch = pgx2_wire::RawMessage::default();
                    tabs_arch.replace_repeated_bytes(1, vec![tab_entry.encode()]);
                    pprops.set_bytes(25, tabs_arch.encode());
                    pprops_dirty = true;
                }
            }

            if let Some(sides) = ps.border_sides.filter(|&s| s != 0) {
                pprops.set_varint(15, sides as u64);
                pprops.set_varint(45, sides as u64);
                let mut stroke_msg = pgx2_wire::RawMessage::default();
                let bcol = ps.border_color.unwrap_or(RgbaColor {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                });
                stroke_msg.set_bytes(1, bcol.to_tsp_color_bytes());
                stroke_msg.set_f32(2, ps.border_width_pt.unwrap_or(0.5));
                pprops.set_bytes(32, stroke_msg.encode());
                if let Some(off) = ps.border_offset_pt.filter(|v| v.is_finite()) {
                    let mut off_msg = pgx2_wire::RawMessage::default();
                    off_msg.set_f32(1, off);
                    off_msg.set_f32(2, off);
                    pprops.set_bytes(17, off_msg.encode());
                }
                pprops_dirty = true;
            } else if ps.clear_paragraph_borders {
                pprops.set_bool(31, true);
                pprops.set_varint(15, 0);
                pprops_dirty = true;
            }

            if let Some(wc) = ps.widow_control {
                pprops.set_bool(26, wc);
                pprops_dirty = true;
            }

            if pprops_dirty {
                pm.set_bytes(12, pprops.encode());
            }
        }
        doc.upsert_stylesheet_style(obj)
            .map_err(Legacy09Error::Model)?;
        para_style_map.insert(ps.id.clone(), sid);
        if !ps.ident.is_empty() {
            para_style_map.insert(ps.ident.clone(), sid);
        }
    }
    let legacy_footnote_style_id: Option<ObjectId> = doc09.para_styles.values().find_map(|ps| {
        let n = ps.name.to_ascii_lowercase();
        let id = ps.ident.to_ascii_lowercase();
        if n.contains("footnote") || id.contains("footnote") || ps.name.contains("각주") {
            para_style_map
                .get(&ps.id)
                .or_else(|| para_style_map.get(&ps.ident))
                .copied()
        } else {
            None
        }
    });

    let mut char_style_map: BTreeMap<String, ObjectId> = BTreeMap::new();
    for cs in doc09.char_styles.values() {
        let cid = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let font_family = cs.font_name.clone();
        let monospace = font_family.as_deref().is_some_and(|f| {
            f.contains("Courier")
                || f.contains("Menlo")
                || f.contains("Monaco")
                || f.contains("Mono")
                || f.contains("Consolas")
        });
        let bold_from_font = font_family.as_deref().is_some_and(|f| f.contains("Bold"));
        let italic_from_font = font_family
            .as_deref()
            .is_some_and(|f| f.contains("Italic") || f.contains("Oblique"));
        let mut cobj = build_character_style_object(
            cid,
            doc.stylesheet_id,
            &CharacterStyleSummary {
                id: cid,
                bold: cs.bold || bold_from_font,
                italic: cs.italic || italic_from_font,
                underline: cs.underline,
                strikethru: cs.strikethru,
                superscript: cs.superscript,
                subscript: cs.subscript,
                monospace,
                font_size_pt: cs.font_size_pt,
                font_family,
                color: cs.color,
                background_color: cs.background_color,
                ..CharacterStyleSummary::default()
            },
        );
        if cs.tracking.is_some()
            || cs.baseline_shift_pt.is_some()
            || cs.capitalization != TextCapitalization::None
        {
            if let Some(cm) = cobj.primary_message_mut() {
                let mut cprops = cm
                    .get_bytes(11)
                    .and_then(|b| pgx2_wire::RawMessage::decode(b).ok())
                    .unwrap_or_default();
                if let Some(tr) = cs.tracking.filter(|v| v.is_finite()) {
                    cprops.set_f32(27, tr);
                }
                if let Some(bs) = cs.baseline_shift_pt.filter(|v| v.is_finite()) {
                    cprops.set_f32(14, bs);
                }
                if cs.capitalization != TextCapitalization::None {
                    let cap_code = match cs.capitalization {
                        TextCapitalization::AllCaps => 1,
                        TextCapitalization::SmallCaps => 2,
                        TextCapitalization::Title => 3,
                        _ => 0,
                    };
                    cprops.set_varint(13, cap_code);
                }
                cm.set_bytes(11, cprops.encode());
            }
        }
        doc.upsert_stylesheet_style(cobj)
            .map_err(Legacy09Error::Model)?;
        char_style_map.insert(cs.id.clone(), cid);
        if !cs.ident.is_empty() {
            char_style_map.insert(cs.ident.clone(), cid);
        }
    }

    let mut snap = doc.read_body_snapshot().map_err(Legacy09Error::Model)?;
    snap.text.clear();
    snap.para_runs.clear();
    snap.column_runs.clear();
    snap.section_runs.clear();

    let mut u16_pos = 0u32;
    let mut first_para = true;
    let mut pending_sec_col: Option<(ObjectId, ObjectId)> = None;
    let mut anchored_shape_positions: BTreeMap<String, (ObjectId, u32)> = BTreeMap::new();
    let mut pending_charts: Vec<PagesChart> = Vec::new();
    let mut pending_equations: Vec<PagesEquation> = Vec::new();
    let eq_budget = SecurityBudget::strict_default();
    let mut first_section_id: Option<ObjectId> = None;
    let mut created_sections: Vec<(usize, ObjectId, &Pages09Section)> = Vec::new();
    let mut footnote_seq_idx = 0usize;

    for (sec_i, sec) in doc09.sections.iter().enumerate() {
        let sec_style_start = doc09
            .resolve_section_style(&sec.style_ref)
            .and_then(|ss| ss.start_kind);
        for (lay_i, lay) in sec.layouts.iter().enumerate() {
            let ls = doc09
                .resolve_layout_style(&lay.style_ref)
                .cloned()
                .unwrap_or_default();

            let start_kind = if sec_i == 0 && lay_i == 0 {
                SectionStartKind::NextPage
            } else if lay_i > 0 {
                SectionStartKind::ContinuousSamePage
            } else if sec.start_kind == SectionStartKind::NextPage {
                sec_style_start.unwrap_or(sec.start_kind)
            } else {
                sec.start_kind
            };

            if sec_i > 0 || lay_i > 0 {
                if !first_para {
                    snap.text.push('\n');
                    u16_pos += 1;
                }
                first_para = false;
                snap.para_runs.push(StyleRun {
                    utf16_index: u16_pos,
                    style_id: Some(ObjectId(101)),
                });
                snap.list_runs.push(StyleRun {
                    utf16_index: u16_pos,
                    style_id: None,
                });
                snap.text.push(SECTION_BREAK_CHAR);
                u16_pos += 1;
            }

            let sec_id = doc
                .create_section(&sec.name, start_kind)
                .map_err(Legacy09Error::Model)?;
            if first_section_id.is_none() {
                first_section_id = Some(sec_id);
            }
            if lay_i == 0 {
                created_sections.push((sec_i, sec_id, sec));
            }
            let col_id = doc
                .create_column_style(
                    if lay.style_ref.is_empty() {
                        &sec.name
                    } else {
                        &lay.style_ref
                    },
                    start_kind == SectionStartKind::ContinuousSamePage,
                    &ls.columns,
                    ls.show_column_rule,
                )
                .map_err(Legacy09Error::Model)?;
            pending_sec_col = Some((sec_id, col_id));

            for para in &lay.paragraphs {
                let only_layout_or_sec_break = para.inlines.len() == 1
                    && matches!(
                        para.inlines[0],
                        Pages09Inline::LayoutBreak | Pages09Inline::SectionBreak
                    );
                if only_layout_or_sec_break {
                    continue;
                }

                if !first_para {
                    snap.text.push('\n');
                    u16_pos += 1;
                }
                first_para = false;

                if let Some((sid, cid)) = pending_sec_col.take() {
                    snap.section_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(sid),
                    });
                    snap.column_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(cid),
                    });
                }

                let resolved_para_sid = para_style_map
                    .get(&para.style_ref)
                    .copied()
                    .unwrap_or(ObjectId(101));
                snap.para_runs.push(StyleRun {
                    utf16_index: u16_pos,
                    style_id: Some(resolved_para_sid),
                });

                let ps_def = doc09.resolve_para_style(&para.style_ref);
                let list_kind_opt = if para.list_level.is_some() {
                    let k = ps_def
                        .and_then(|p| p.list_style_ref.as_deref())
                        .and_then(|lr| doc09.resolve_list_style(lr))
                        .map(|ls| ls.kind)
                        .unwrap_or(ListKind::Bullet);
                    Some(k)
                } else {
                    ps_def
                        .and_then(|p| p.list_style_ref.as_deref())
                        .and_then(|lr| doc09.resolve_list_style(lr))
                        .and_then(|ls| {
                            if ls.kind == ListKind::None {
                                None
                            } else {
                                Some(ls.kind)
                            }
                        })
                };

                if let Some(lk) = list_kind_opt {
                    let list_sid = match lk {
                        ListKind::Numbered => ObjectId(106),
                        _ => ObjectId(105),
                    };
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(list_sid),
                    });
                    let lvl = para.list_level.unwrap_or(1).saturating_sub(1);
                    snap.para_data.push(ParaDataEntry {
                        utf16_index: u16_pos,
                        first: lvl,
                        second: 0,
                    });
                    if para.restart_list && lk == ListKind::Numbered {
                        snap.para_starts.push(ParaDataEntry {
                            utf16_index: u16_pos,
                            first: 1,
                            second: 0,
                        });
                    }
                } else {
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                }

                for tok in &para.inlines {
                    match tok {
                        Pages09Inline::Text(t) => {
                            snap.char_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                            snap.text.push_str(t);
                            u16_pos += t.encode_utf16().count() as u32;
                        }
                        Pages09Inline::Span { style_ref, text } => {
                            let csid = char_style_map.get(style_ref).copied();
                            snap.char_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: csid,
                            });
                            snap.text.push_str(text);
                            u16_pos += text.encode_utf16().count() as u32;
                            snap.char_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                        }
                        Pages09Inline::AnnotationField { target_id, inlines } => {
                            let ann_start = u16_pos;
                            for sub in inlines {
                                match sub {
                                    Pages09Inline::Text(t) => {
                                        snap.char_runs.push(StyleRun {
                                            utf16_index: u16_pos,
                                            style_id: None,
                                        });
                                        snap.text.push_str(t);
                                        u16_pos += t.encode_utf16().count() as u32;
                                    }
                                    Pages09Inline::Span { style_ref, text } => {
                                        let csid = char_style_map.get(style_ref).copied();
                                        snap.char_runs.push(StyleRun {
                                            utf16_index: u16_pos,
                                            style_id: csid,
                                        });
                                        snap.text.push_str(text);
                                        u16_pos += text.encode_utf16().count() as u32;
                                        snap.char_runs.push(StyleRun {
                                            utf16_index: u16_pos,
                                            style_id: None,
                                        });
                                    }
                                    Pages09Inline::Tab => {
                                        snap.text.push('\t');
                                        u16_pos += 1;
                                    }
                                    Pages09Inline::SoftLineBreak => {
                                        snap.text.push('\u{2028}');
                                        u16_pos += 1;
                                    }
                                    Pages09Inline::Bookmark { text, .. } => {
                                        snap.text.push_str(text);
                                        u16_pos += text.encode_utf16().count() as u32;
                                    }
                                    _ => {}
                                }
                            }
                            let ann_end = u16_pos;
                            if ann_end > ann_start {
                                if let Some(ann) =
                                    doc09.annotations.iter().find(|a| a.target_id == *target_id)
                                {
                                    let hid =
                                        doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                    let cid =
                                        doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                    let aid = if ann.author.is_some() {
                                        Some(
                                            doc.allocate_object_id()
                                                .map_err(Legacy09Error::Model)?,
                                        )
                                    } else {
                                        None
                                    };
                                    let cobjs = build_comment_objects(
                                        hid,
                                        cid,
                                        aid,
                                        ann.author.as_deref(),
                                        &ann.text,
                                    );
                                    doc.upsert_document_objects(cobjs)
                                        .map_err(Legacy09Error::Model)?;
                                    if snap.comment_runs.is_empty() && ann_start > 0 {
                                        snap.comment_runs.push(StyleRun {
                                            utf16_index: 0,
                                            style_id: None,
                                        });
                                    }
                                    snap.comment_runs.push(StyleRun {
                                        utf16_index: ann_start,
                                        style_id: Some(hid),
                                    });
                                    snap.comment_runs.push(StyleRun {
                                        utf16_index: ann_end,
                                        style_id: None,
                                    });
                                }
                            }
                        }
                        Pages09Inline::Tab => {
                            snap.text.push('\t');
                            u16_pos += 1;
                        }
                        Pages09Inline::SoftLineBreak => {
                            snap.text.push('\u{2028}');
                            u16_pos += 1;
                        }
                        Pages09Inline::PageBreak => {
                            snap.text.push('\u{000C}');
                            u16_pos += 1;
                        }
                        Pages09Inline::SectionBreak | Pages09Inline::LayoutBreak => {}
                        Pages09Inline::Hyperlink {
                            href,
                            style_ref,
                            text,
                        } => {
                            let u16_len = text.encode_utf16().count() as u32;
                            let csid = style_ref
                                .as_ref()
                                .and_then(|sr| char_style_map.get(sr).copied());
                            if let Some(cid) = csid {
                                snap.char_runs.push(StyleRun {
                                    utf16_index: u16_pos,
                                    style_id: Some(cid),
                                });
                            }
                            let lid = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                            let lobj = build_hyperlink_object(lid, href, u16_len);
                            doc.upsert_document_objects(vec![lobj])
                                .map_err(Legacy09Error::Model)?;
                            if snap.smartfield_runs.is_empty() && u16_pos > 0 {
                                snap.smartfield_runs.push(StyleRun {
                                    utf16_index: 0,
                                    style_id: None,
                                });
                            }
                            snap.smartfield_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(lid),
                            });
                            snap.smartfield_runs.push(StyleRun {
                                utf16_index: u16_pos + u16_len,
                                style_id: None,
                            });
                            snap.text.push_str(text);
                            u16_pos += u16_len;
                            if csid.is_some() {
                                snap.char_runs.push(StyleRun {
                                    utf16_index: u16_pos,
                                    style_id: None,
                                });
                            }
                        }
                        Pages09Inline::FootnoteRef { index, .. } => {
                            let fn_txt = doc09
                                .footnotes
                                .get(footnote_seq_idx)
                                .or_else(|| doc09.footnotes.get(*index as usize))
                                .or_else(|| doc09.footnotes.first())
                                .map(|f| f.text.as_str())
                                .unwrap_or("Footnote");
                            footnote_seq_idx += 1;
                            let fn_att = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                            let fn_st = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                            let (fa, mut fs) =
                                build_footnote_objects(fn_att, fn_st, doc.stylesheet_id, fn_txt);
                            if let Some(fn_sid) = legacy_footnote_style_id {
                                if let Some(fsm) = fs.primary_message_mut() {
                                    fsm.set_bytes(
                                        5,
                                        encode_object_attribute_table(&[StyleRun {
                                            utf16_index: 0,
                                            style_id: Some(fn_sid),
                                        }]),
                                    );
                                }
                                fs.set_object_references(vec![
                                    doc.stylesheet_id,
                                    fn_sid,
                                    ObjectId(108),
                                ]);
                            }
                            doc.upsert_document_objects(vec![fa, fs])
                                .map_err(Legacy09Error::Model)?;
                            snap.footnote_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(fn_att),
                            });
                            snap.text.push(OBJECT_REPLACEMENT_CHAR);
                            u16_pos += 1;
                        }
                        Pages09Inline::DateTimeField { display_text, .. } => {
                            snap.text.push_str(display_text);
                            u16_pos += display_text.encode_utf16().count() as u32;
                        }
                        Pages09Inline::PageNumberField { cached_value } => {
                            let s = cached_value.to_string();
                            snap.text.push_str(&s);
                            u16_pos += s.encode_utf16().count() as u32;
                        }
                        Pages09Inline::PageCountField { cached_value } => {
                            let s = cached_value.to_string();
                            snap.text.push_str(&s);
                            u16_pos += s.encode_utf16().count() as u32;
                        }
                        Pages09Inline::Bookmark { text, .. } => {
                            snap.text.push_str(text);
                            u16_pos += text.encode_utf16().count() as u32;
                        }
                        Pages09Inline::AttachmentRef { attachment_id } => {
                            if let Some(tbl09) = doc09.tables.get(attachment_id) {
                                let att_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let info_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let model_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let tile_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let str_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;

                                let mut cells = BTreeMap::new();
                                let mut rich_styles = BTreeMap::new();
                                let mut formulas = BTreeMap::new();
                                let mut cell_text_styles = BTreeMap::new();
                                for (&(r, c), cell09) in &tbl09.cells {
                                    cells.insert(
                                        (r, c),
                                        TableCell::from_value(
                                            cell09.value.clone(),
                                            cell09.align,
                                            cell09.row_span.max(1),
                                            cell09.col_span.max(1),
                                            cell09.bold,
                                            cell09.is_header,
                                        ),
                                    );
                                    if cell09.explicit_left {
                                        let mut ts = pgx2_model::TableTextStyleSpec::default();
                                        ts.align = Some(pgx2_model::CellAlign::Auto);
                                        ts.explicit_left = true;
                                        cell_text_styles.insert((r, c), ts);
                                    }
                                    if let Some(bg) = cell09.bg_rgba {
                                        rich_styles.insert(
                                            (r, c),
                                            pgx2_model::TableRichCellStyle {
                                                bg_rgba: Some(bg),
                                                ..pgx2_model::TableRichCellStyle::default()
                                            },
                                        );
                                    }
                                    if let Some(ref fm) = cell09.formula {
                                        formulas.insert((r, c), fm.clone());
                                    }
                                }
                                let is_modern_exported_09 =
                                    tbl09.header_cols > 0 || tbl09.footer_rows > 0;
                                let mut ptbl = PagesTable::new(
                                    att_id,
                                    info_id,
                                    model_id,
                                    tile_id,
                                    str_id,
                                    u16_pos,
                                    tbl09.name.clone(),
                                    tbl09.rows,
                                    tbl09.cols,
                                );
                                ptbl.header_rows = tbl09.header_rows;
                                ptbl.col_widths_pt = tbl09.col_widths_pt.clone();
                                ptbl.default_row_height_pt = tbl09.default_row_height_pt;
                                ptbl.cells = cells;
                                ptbl.ext = pgx2_model::TableRichMetadata {
                                    header_cols: tbl09.header_cols,
                                    footer_rows: tbl09.footer_rows,
                                    row_heights_pt: tbl09.row_heights_pt.clone(),
                                    formulas,
                                    borders: tbl09.borders.clone(),
                                    rich_styles,
                                    legacy_style: !is_modern_exported_09,
                                    cell_text_styles,
                                    ..pgx2_model::TableRichMetadata::default()
                                };
                                let objs = encode_table_archive_objects(&ptbl);
                                doc.upsert_document_objects(objs)
                                    .map_err(Legacy09Error::Model)?;
                                snap.attachment_runs.push(StyleRun {
                                    utf16_index: u16_pos,
                                    style_id: Some(att_id),
                                });
                                snap.text.push(OBJECT_REPLACEMENT_CHAR);
                                u16_pos += 1;
                            } else if let Some(img09) = doc09.inline_images.get(attachment_id) {
                                let fname = img09
                                    .file_path
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or(&img09.file_path)
                                    .to_string();
                                let img_bytes = doc09
                                    .media_assets
                                    .get(&img09.file_path)
                                    .or_else(|| doc09.media_assets.get(&fname))
                                    .cloned()
                                    .unwrap_or_else(|| vec![0x89, b'P', b'N', b'G']);
                                let data_id = doc
                                    .register_media_asset(&fname, img_bytes)
                                    .map_err(Legacy09Error::Model)?;
                                let att_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let img_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let inline_img = InlineImage {
                                    attachment_id: att_id,
                                    image_id: img_id,
                                    data_id,
                                    anchor_utf16: u16_pos,
                                    file_name: fname,
                                    width_pt: img09.width_pt,
                                    height_pt: img09.height_pt,
                                };
                                let (a_obj, i_obj) = build_inline_image_objects(&inline_img);
                                doc.upsert_document_objects(vec![a_obj, i_obj])
                                    .map_err(Legacy09Error::Model)?;
                                snap.attachment_runs.push(StyleRun {
                                    utf16_index: u16_pos,
                                    style_id: Some(att_id),
                                });
                                snap.text.push(OBJECT_REPLACEMENT_CHAR);
                                u16_pos += 1;
                            } else if let Some(ch09) = doc09.charts.get(attachment_id) {
                                let att_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let chart_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                snap.attachment_runs.push(StyleRun {
                                    utf16_index: u16_pos,
                                    style_id: Some(att_id),
                                });
                                pending_charts.push(PagesChart::new(
                                    chart_id,
                                    ShapeAnchor::TextAnchored {
                                        attachment_id: att_id,
                                        anchor_utf16: u16_pos,
                                    },
                                    ch09.x_pt,
                                    ch09.y_pt,
                                    ch09.z_order,
                                    ch09.spec.clone(),
                                ));
                                snap.text.push(OBJECT_REPLACEMENT_CHAR);
                                u16_pos += 1;
                            } else if let Some(eq09) = doc09.equations.get(attachment_id) {
                                let att_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let eq_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                let anchor = ShapeAnchor::TextAnchored {
                                    attachment_id: att_id,
                                    anchor_utf16: u16_pos,
                                };
                                let mut peq = if !eq09.latex_source.trim().is_empty() {
                                    PagesEquation::from_latex(
                                        eq_id,
                                        anchor,
                                        &eq09.latex_source,
                                        eq09.display_mode,
                                        eq09.font_size_pt,
                                        eq09.color_rgba,
                                        &eq_budget,
                                    )
                                    .map_err(|e| Legacy09Error::Model(e.into()))?
                                } else {
                                    PagesEquation::from_mathml(
                                        eq_id,
                                        anchor,
                                        &eq09.mathml,
                                        eq09.font_size_pt,
                                        eq09.color_rgba,
                                        &eq_budget,
                                    )
                                    .map_err(|e| Legacy09Error::Model(e.into()))?
                                };
                                peq.x_pt = eq09.x_pt;
                                peq.y_pt = eq09.y_pt;
                                snap.attachment_runs.push(StyleRun {
                                    utf16_index: u16_pos,
                                    style_id: Some(att_id),
                                });
                                pending_equations.push(peq);
                                snap.text.push(OBJECT_REPLACEMENT_CHAR);
                                u16_pos += 1;
                            } else if doc09.floating_shapes.iter().any(|s| {
                                s.text_anchored_attachment_id.as_deref()
                                    == Some(attachment_id.as_str())
                            }) {
                                let att_id =
                                    doc.allocate_object_id().map_err(Legacy09Error::Model)?;
                                snap.attachment_runs.push(StyleRun {
                                    utf16_index: u16_pos,
                                    style_id: Some(att_id),
                                });
                                anchored_shape_positions
                                    .insert(attachment_id.clone(), (att_id, u16_pos));
                                snap.text.push(OBJECT_REPLACEMENT_CHAR);
                                u16_pos += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some((sid, cid)) = pending_sec_col.take() {
        snap.section_runs.push(StyleRun {
            utf16_index: u16_pos,
            style_id: Some(sid),
        });
        snap.column_runs.push(StyleRun {
            utf16_index: u16_pos,
            style_id: Some(cid),
        });
    }
    if snap.para_runs.is_empty() {
        snap.para_runs.push(StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(101)),
        });
    }
    if snap.section_runs.is_empty() {
        snap.section_runs.push(StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(4)),
        });
    }
    if snap.column_runs.is_empty() {
        snap.column_runs.push(StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(107)),
        });
    }

    doc.write_body_snapshot(&snap)
        .map_err(Legacy09Error::Model)?;

    for ch in &pending_charts {
        doc.upsert_chart(ch).map_err(Legacy09Error::Model)?;
    }
    for fch in &doc09.floating_charts {
        let chart_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        doc.upsert_chart(&PagesChart::new(
            chart_id,
            ShapeAnchor::PageFloating {
                page_index: fch.page_index.unwrap_or(0),
            },
            fch.x_pt,
            fch.y_pt,
            fch.z_order,
            fch.spec.clone(),
        ))
        .map_err(Legacy09Error::Model)?;
    }
    for peq in &pending_equations {
        doc.upsert_equation(peq).map_err(Legacy09Error::Model)?;
    }

    for tbl09 in &doc09.floating_tables {
        let (page_idx, x_pt, y_pt) = tbl09.floating_pos_pt.unwrap_or((0, 72.0, 72.0));
        let att_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let info_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let model_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let tile_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let str_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;

        let mut cells = BTreeMap::new();
        let mut rich_styles = BTreeMap::new();
        let mut formulas = BTreeMap::new();
        let mut cell_text_styles = BTreeMap::new();
        for (&(r, c), cell09) in &tbl09.cells {
            cells.insert(
                (r, c),
                TableCell::from_value(
                    cell09.value.clone(),
                    cell09.align,
                    cell09.row_span.max(1),
                    cell09.col_span.max(1),
                    cell09.bold,
                    cell09.is_header,
                ),
            );
            if cell09.explicit_left {
                let mut ts = pgx2_model::TableTextStyleSpec::default();
                ts.align = Some(pgx2_model::CellAlign::Auto);
                ts.explicit_left = true;
                cell_text_styles.insert((r, c), ts);
            }
            if let Some(bg) = cell09.bg_rgba {
                rich_styles.insert(
                    (r, c),
                    pgx2_model::TableRichCellStyle {
                        bg_rgba: Some(bg),
                        ..pgx2_model::TableRichCellStyle::default()
                    },
                );
            }
            if let Some(ref fm) = cell09.formula {
                formulas.insert((r, c), fm.clone());
            }
        }
        let is_modern_exported_09 = tbl09.header_cols > 0 || tbl09.footer_rows > 0;
        let ext = pgx2_model::TableRichMetadata {
            header_cols: tbl09.header_cols,
            footer_rows: tbl09.footer_rows,
            row_heights_pt: tbl09.row_heights_pt.clone(),
            formulas,
            borders: tbl09.borders.clone(),
            rich_styles,
            floating_pos_pt: Some((page_idx, x_pt, y_pt)),
            legacy_style: !is_modern_exported_09,
            cell_text_styles,
            ..pgx2_model::TableRichMetadata::default()
        };
        let mut ptbl = PagesTable::new(
            att_id,
            info_id,
            model_id,
            tile_id,
            str_id,
            0,
            tbl09.name.clone(),
            tbl09.rows,
            tbl09.cols,
        );
        ptbl.header_rows = tbl09.header_rows;
        ptbl.col_widths_pt = tbl09.col_widths_pt.clone();
        ptbl.default_row_height_pt = tbl09.default_row_height_pt;
        ptbl.cells = cells;
        ptbl.ext = ext;
        doc.register_floating_table(&ptbl, page_idx)
            .map_err(Legacy09Error::Model)?;
    }

    for (idx, img09) in doc09
        .floating_images
        .iter()
        .chain(doc09.master_images.iter())
        .enumerate()
    {
        let is_master_img = idx >= doc09.floating_images.len();
        let (page_idx, x_pt, y_pt) = img09.floating_pos_pt.unwrap_or((0, 72.0, 72.0));
        let fname = img09
            .file_path
            .rsplit('/')
            .next()
            .unwrap_or(&img09.file_path)
            .to_string();
        if let Some(img_bytes) = doc09
            .media_assets
            .get(&img09.file_path)
            .or_else(|| doc09.media_assets.get(&fname))
            .cloned()
        {
            let data_id = doc
                .register_media_asset(&fname, img_bytes)
                .map_err(Legacy09Error::Model)?;
            let z = if is_master_img { 0 } else { 100 + idx as u32 };
            doc.register_floating_image(
                &fname,
                data_id,
                page_idx,
                x_pt,
                y_pt,
                img09.width_pt,
                img09.height_pt,
                z,
            )
            .map_err(Legacy09Error::Model)?;
        }
    }

    if doc09.facing_pages {
        let inner = doc09
            .facing_inner_margin_pt
            .unwrap_or(doc09.print_info.left_margin_pt);
        let outer = doc09
            .facing_outer_margin_pt
            .unwrap_or(doc09.print_info.right_margin_pt);
        doc.set_facing_pages_spec(&FacingPagesSpec::mirrored(
            inner,
            outer,
            doc09.binding_gutter_pt,
        ))
        .map_err(Legacy09Error::Model)?;
    }

    let mut linked_buckets: BTreeMap<u32, Vec<(u32, LinkedTextFrame, String)>> = BTreeMap::new();
    let mut max_canvas_page = doc09.canvas_page_count.saturating_sub(1);
    let max_floating_z = doc09
        .floating_shapes
        .iter()
        .map(|s| s.z_order)
        .max()
        .unwrap_or(0);

    for sh09 in doc09
        .master_shapes
        .iter()
        .filter(|s| s.is_background_master)
        .chain(doc09.floating_shapes.iter())
        .chain(
            doc09
                .master_shapes
                .iter()
                .filter(|s| !s.is_background_master),
        )
    {
        max_canvas_page = max_canvas_page.max(sh09.page_index);
        let shape_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let storage_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let style_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;

        let mut gs = sh09
            .graphic_style_ref
            .as_deref()
            .and_then(|r| doc09.resolve_graphic_style(r))
            .cloned()
            .unwrap_or_default();
        if let Some(mut parent_key) = gs.parent_ident.clone() {
            for _ in 0..6 {
                let Some(parent_gs) = doc09.resolve_graphic_style(&parent_key) else {
                    break;
                };
                if gs.fill_color.is_none() {
                    gs.fill_color = parent_gs.fill_color;
                }
                if gs.stroke_color.is_none() && gs.stroke_width_pt <= 0.0 {
                    gs.stroke_color = parent_gs.stroke_color;
                    gs.stroke_width_pt = parent_gs.stroke_width_pt;
                }
                if !gs.has_shadow {
                    gs.has_shadow = parent_gs.has_shadow;
                }
                if !gs.has_tail_arrow {
                    gs.has_tail_arrow = parent_gs.has_tail_arrow;
                }
                match &parent_gs.parent_ident {
                    Some(next) if next != &parent_key => parent_key = next.clone(),
                    _ => break,
                }
            }
        }
        let mut ls = sh09
            .layout_style_ref
            .as_deref()
            .and_then(|r| doc09.resolve_layout_style(r))
            .cloned()
            .unwrap_or_default();
        if let Some(mut parent_key) = ls.parent_ident.clone() {
            for _ in 0..6 {
                let Some(parent_ls) = doc09.resolve_layout_style(&parent_key) else {
                    break;
                };
                if !ls.has_explicit_padding && parent_ls.has_explicit_padding {
                    ls.padding_pt = parent_ls.padding_pt;
                    ls.has_explicit_padding = true;
                }
                if !ls.has_explicit_vertical_align && parent_ls.has_explicit_vertical_align {
                    ls.vertical_align = parent_ls.vertical_align;
                    ls.has_explicit_vertical_align = true;
                }
                match &parent_ls.parent_ident {
                    Some(next) if next != &parent_key => parent_key = next.clone(),
                    _ => break,
                }
            }
        }
        let is_circular_bezier = sh09
            .bezier_path
            .as_deref()
            .is_some_and(|p| p.bytes().filter(|&b| b == b'C').count() >= 3);
        if !is_circular_bezier {
            if let Some(sx) = sh09.max_attachment_scale_x {
                if (0.1..0.99).contains(&sx) {
                    let inset_x = sh09.width_pt * (1.0 - sx) * 0.5;
                    ls.padding_pt[0] += inset_x;
                    ls.padding_pt[2] += inset_x;
                }
            }
            if let Some(sy) = sh09.max_attachment_scale_y {
                if (0.1..0.99).contains(&sy) {
                    let inset_y = sh09.height_pt * (1.0 - sy) * 0.5;
                    ls.padding_pt[1] += inset_y;
                    ls.padding_pt[3] += inset_y;
                }
            }
        }

        let (bx, by, bw, bh) = if sh09.angle_deg.abs() > 0.05 {
            let base_rect =
                RectQ26::from_pt_xywh(sh09.x_pt, sh09.y_pt, sh09.width_pt, sh09.height_pt);
            let rot = Affine2DQ26::rotation_deg_around(sh09.angle_deg, base_rect.center());
            let aabb = rot.transformed_aabb(base_rect);
            (
                aabb.min_x.to_pt_f32(),
                aabb.min_y.to_pt_f32(),
                aabb.width().to_pt_f32(),
                aabb.height().to_pt_f32(),
            )
        } else {
            (sh09.x_pt, sh09.y_pt, sh09.width_pt, sh09.height_pt)
        };

        let mut box_text = String::new();
        let mut box_para_runs = Vec::new();
        let mut box_u16 = 0u32;
        for (p_idx, p) in sh09.paragraphs.iter().enumerate() {
            if p_idx > 0 {
                box_text.push('\n');
                box_u16 += 1;
            }
            let psid = para_style_map
                .get(&p.style_ref)
                .copied()
                .unwrap_or(ObjectId(101));
            box_para_runs.push(StyleRun {
                utf16_index: box_u16,
                style_id: Some(psid),
            });
            for tok in &p.inlines {
                match tok {
                    Pages09Inline::Text(t) | Pages09Inline::Span { text: t, .. } => {
                        box_text.push_str(t);
                        box_u16 += t.encode_utf16().count() as u32;
                    }
                    Pages09Inline::Tab => {
                        box_text.push('\t');
                        box_u16 += 1;
                    }
                    Pages09Inline::SoftLineBreak => {
                        box_text.push('\u{2028}');
                        box_u16 += 1;
                    }
                    _ => {}
                }
            }
        }

        if let Some(tid) = sh09.linked_thread_id {
            let ord = sh09.linked_order_in_thread.unwrap_or(0);
            let tag = ThreadColorTag::from_u64((tid % 8) as u64);
            let mut lf = LinkedTextFrame::new_box(
                shape_id,
                tid,
                ord,
                tag,
                sh09.page_index,
                bx,
                by,
                bw.max(24.0),
                bh.max(18.0),
            );
            lf.corner_radius_pt = sh09.corner_radius_pt;
            lf.fill_rgba = gs.fill_color;
            lf.stroke_rgba = gs.stroke_color;
            lf.stroke_width_pt = gs.stroke_width_pt;
            lf.vertical_align = ls.vertical_align;
            if let ColumnLayoutSpec::Equal { count, gap_pt } = ls.columns {
                if count > 1 {
                    lf.columns = FrameColumnSpec::equal(count as u8, gap_pt);
                    lf.columns.show_column_rule = ls.show_column_rule;
                }
            }
            linked_buckets
                .entry(tid)
                .or_default()
                .push((ord, lf, box_text));
            continue;
        }

        let anchor = if let Some(att_key) = &sh09.text_anchored_attachment_id {
            if let Some(&(att_id, anchor_u16)) = anchored_shape_positions.get(att_key) {
                ShapeAnchor::TextAnchored {
                    attachment_id: att_id,
                    anchor_utf16: anchor_u16,
                }
            } else {
                ShapeAnchor::PageFloating {
                    page_index: sh09.page_index,
                }
            }
        } else {
            ShapeAnchor::PageFloating {
                page_index: sh09.page_index,
            }
        };

        let is_pure_bezier = sh09.bezier_path.is_some() && box_text.is_empty();
        let (min_w, min_h) = if is_pure_bezier {
            (1.0f32, 1.0f32)
        } else {
            (24.0f32, 18.0f32)
        };
        let shape = FloatingShape {
            shape_id,
            style_id: Some(style_id),
            storage_id,
            anchor,
            x_pt: bx,
            y_pt: by,
            width_pt: bw.max(min_w),
            height_pt: bh.max(min_h),
            corner_radius_pt: sh09.corner_radius_pt,
            padding_pt: ls.padding_pt,
            fill_color: gs.fill_color,
            stroke_color: gs.stroke_color,
            stroke_width_pt: gs.stroke_width_pt,
            has_shadow: gs.has_shadow,
            wrap_mode: gs.wrap_mode,
            vertical_align: ls.vertical_align,
            internal_columns: ls.columns,
            z_order: if sh09.is_background_master {
                0
            } else if sh09.is_master {
                max_floating_z
                    .saturating_add(sh09.z_order)
                    .saturating_add(1)
            } else {
                sh09.z_order.max(1)
            },
            text: box_text,
            para_runs: box_para_runs,
            char_runs: Vec::new(),
            bezier_path: sh09.bezier_path.clone(),
            tail_arrow: gs.has_tail_arrow,
        };
        doc.register_floating_shape(&shape)
            .map_err(Legacy09Error::Model)?;
    }

    if !linked_buckets.is_empty() || doc09.page_layout_mode {
        let graph_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
        let mut graph = LinkedTextThreadGraph::new(graph_id);
        let total_cp = if doc09.page_layout_mode {
            (max_canvas_page + 1).max(doc09.canvas_page_count.max(1))
        } else {
            0
        };
        for pidx in 0..total_cp {
            graph
                .canvas_pages
                .push(CanvasPageSpec::standard(pidx, ObjectId(4)));
        }
        for (tid, mut items) in linked_buckets {
            items.sort_by_key(|x| x.0);
            let mut joined_story = String::new();
            let mut frames = Vec::with_capacity(items.len());
            for (_, frame, part_txt) in items {
                if !part_txt.is_empty() {
                    if !joined_story.is_empty() {
                        joined_story.push('\n');
                    }
                    joined_story.push_str(&part_txt);
                }
                frames.push(frame);
            }
            let st_id = doc.allocate_object_id().map_err(Legacy09Error::Model)?;
            let tag = ThreadColorTag::from_u64((tid % 8) as u64);
            let _ = graph.create_thread(st_id, tag, &joined_story, frames);
        }
        doc.set_linked_thread_graph(&graph)
            .map_err(Legacy09Error::Model)?;
    }

    let hf = &doc09.header_footer_master;
    let has_hf_master = !hf.odd_header.is_empty()
        || !hf.odd_footer.is_empty()
        || !hf.even_header.is_empty()
        || !hf.even_footer.is_empty()
        || !hf.first_header.is_empty()
        || !hf.first_footer.is_empty()
        || hf.page_number_format != PageNumberFormat::Arabic;

    let mut emitted_any_section_master = false;
    for &(sec_i, sec_id, sec) in &created_sections {
        let Some(sec_st) = doc09.resolve_section_style(&sec.style_ref) else {
            continue;
        };
        let lookup_hdr = |name_opt: &Option<String>, fallback: &HeaderFooterTriad| {
            name_opt
                .as_deref()
                .and_then(|n| doc09.named_headers.get(n))
                .cloned()
                .unwrap_or_else(|| {
                    if sec_i == 0 || sec_st.inherit_previous_hf {
                        fallback.clone()
                    } else {
                        HeaderFooterTriad::default()
                    }
                })
        };
        let lookup_ftr = |name_opt: &Option<String>, fallback: &HeaderFooterTriad| {
            name_opt
                .as_deref()
                .and_then(|n| doc09.named_footers.get(n))
                .cloned()
                .unwrap_or_else(|| {
                    if sec_i == 0 || sec_st.inherit_previous_hf {
                        fallback.clone()
                    } else {
                        HeaderFooterTriad::default()
                    }
                })
        };
        let odd_header = lookup_hdr(&sec_st.odd_header_name, &hf.odd_header);
        let odd_footer = lookup_ftr(&sec_st.odd_footer_name, &hf.odd_footer);
        let even_header_raw = lookup_hdr(&sec_st.even_header_name, &hf.even_header);
        let even_footer_raw = lookup_ftr(&sec_st.even_footer_name, &hf.even_footer);
        let first_header = lookup_hdr(&sec_st.first_header_name, &hf.first_header);
        let first_footer = lookup_ftr(&sec_st.first_footer_name, &hf.first_footer);

        let named_fmt = [
            &sec_st.odd_header_name,
            &sec_st.odd_footer_name,
            &sec_st.even_header_name,
            &sec_st.even_footer_name,
            &sec_st.first_header_name,
            &sec_st.first_footer_name,
        ]
        .into_iter()
        .flatten()
        .find_map(|n| doc09.named_hf_number_formats.get(n).copied());

        let num_format = sec_st
            .page_number_format
            .or(named_fmt)
            .unwrap_or(hf.page_number_format);
        let start_mode = if sec_st.page_number_restart {
            PageNumberStartMode::RestartAt(sec_st.page_number_start.max(1))
        } else {
            PageNumberStartMode::ContinueFromPrevious
        };
        let has_sec_specific = !odd_header.is_empty()
            || !odd_footer.is_empty()
            || !even_header_raw.is_empty()
            || !even_footer_raw.is_empty()
            || !first_header.is_empty()
            || !first_footer.is_empty()
            || sec_st.first_page_different
            || sec_st.left_right_different
            || sec_st.page_number_restart
            || !sec_st.inherit_previous_hf
            || num_format != PageNumberFormat::Arabic;
        if !has_sec_specific {
            continue;
        }
        let master = SectionMasterSet {
            master_id: ObjectId(0),
            section_id: sec_id,
            name: if sec_st.name.is_empty() {
                format!("Pages '09 Section Master {}", sec_i + 1)
            } else {
                sec_st.name.clone()
            },
            hide_on_first_page: sec_st.first_page_different
                && first_header.is_empty()
                && first_footer.is_empty(),
            different_left_right: sec_st.left_right_different || hf.left_right_different,
            match_previous_section: sec_i > 0 && sec_st.inherit_previous_hf,
            odd_recto_header: odd_header.clone(),
            odd_recto_footer: odd_footer.clone(),
            even_verso_header: if even_header_raw.is_empty() {
                odd_header
            } else {
                even_header_raw
            },
            even_verso_footer: if even_footer_raw.is_empty() {
                odd_footer
            } else {
                even_footer_raw
            },
            first_page_header: first_header,
            first_page_footer: first_footer,
            numbering: SectionPageNumbering {
                start_mode,
                format: num_format,
                ..SectionPageNumbering::default()
            },
            ..SectionMasterSet::default()
        };
        doc.upsert_section_master(&master)
            .map_err(Legacy09Error::Model)?;
        emitted_any_section_master = true;
    }

    if !emitted_any_section_master && has_hf_master {
        let target_sec = first_section_id.unwrap_or(ObjectId(4));
        let master = SectionMasterSet {
            master_id: ObjectId(0),
            section_id: target_sec,
            name: "Pages '09 Section Master".to_string(),
            hide_on_first_page: false,
            different_left_right: hf.left_right_different,
            match_previous_section: false,
            odd_recto_header: hf.odd_header.clone(),
            odd_recto_footer: hf.odd_footer.clone(),
            even_verso_header: if hf.even_header.is_empty() {
                hf.odd_header.clone()
            } else {
                hf.even_header.clone()
            },
            even_verso_footer: if hf.even_footer.is_empty() {
                hf.odd_footer.clone()
            } else {
                hf.even_footer.clone()
            },
            first_page_header: hf.first_header.clone(),
            first_page_footer: hf.first_footer.clone(),
            numbering: SectionPageNumbering {
                format: hf.page_number_format,
                ..SectionPageNumbering::default()
            },
            ..SectionMasterSet::default()
        };
        doc.upsert_section_master(&master)
            .map_err(Legacy09Error::Model)?;
    }

    if doc09.page_layout_mode {
        doc.set_document_mode(DocumentMode::PageLayout)
            .map_err(Legacy09Error::Model)?;
    }

    Ok(doc)
}

pub fn export_iwa_to_pages09(doc: &mut PagesDocument) -> Result<Pages09Document, Legacy09Error> {
    let setup = doc.page_setup().map_err(Legacy09Error::Model)?;
    let doc_mode = doc.document_mode().map_err(Legacy09Error::Model)?;
    let facing_spec = doc.facing_pages_spec().map_err(Legacy09Error::Model)?;
    let linked_graph = doc.linked_thread_graph().map_err(Legacy09Error::Model)?;
    let snap = doc.read_body_snapshot().map_err(Legacy09Error::Model)?;
    let para_styles_iwa = doc.paragraph_styles().map_err(Legacy09Error::Model)?;
    let char_styles_iwa = doc.character_styles().map_err(Legacy09Error::Model)?;
    let list_styles_iwa = doc.list_styles().map_err(Legacy09Error::Model)?;
    let sections_iwa = doc.sections().map_err(Legacy09Error::Model)?;
    let tables_iwa = doc.tables().map_err(Legacy09Error::Model)?;
    let charts_iwa = doc.charts().map_err(Legacy09Error::Model)?;
    let equations_iwa = doc.equations().map_err(Legacy09Error::Model)?;
    let images_iwa = doc.inline_images().map_err(Legacy09Error::Model)?;
    let footnotes_iwa = doc.footnotes().map_err(Legacy09Error::Model)?;
    let links_iwa = doc.hyperlinks().map_err(Legacy09Error::Model)?;
    let shapes_iwa = doc.floating_shapes().map_err(Legacy09Error::Model)?;

    let mut out = Pages09Document {
        version: "72007061400".to_string(),
        metadata: Pages09Metadata {
            title: "pgx2 Exported Pages '09 Document".to_string(),
            ..Pages09Metadata::default()
        },
        print_info: Pages09PrintInfo {
            page_width_pt: setup.page_width_pt,
            page_height_pt: setup.page_height_pt,
            page_scale: 1.0,
            top_margin_pt: setup.top_margin_pt,
            bottom_margin_pt: setup.bottom_margin_pt,
            left_margin_pt: setup.left_margin_pt,
            right_margin_pt: setup.right_margin_pt,
            header_margin_pt: setup.header_margin_pt,
            footer_margin_pt: setup.footer_margin_pt,
        },
        header_text: setup.header_text,
        footer_text: setup.footer_text,
        page_layout_mode: doc_mode == DocumentMode::PageLayout,
        canvas_page_count: linked_graph.canvas_pages.len() as u32,
        facing_pages: facing_spec.enabled,
        facing_inner_margin_pt: if facing_spec.enabled {
            Some(facing_spec.inner_margin_pt)
        } else {
            None
        },
        facing_outer_margin_pt: if facing_spec.enabled {
            Some(facing_spec.outer_margin_pt)
        } else {
            None
        },
        binding_gutter_pt: facing_spec.binding_gutter_pt,
        ..Pages09Document::default()
    };

    out.list_styles.insert(
        "SFWPListStyle-Bullet".to_string(),
        Pages09ListStyle {
            id: "SFWPListStyle-Bullet".to_string(),
            ident: "liststyle-bullet".to_string(),
            kind: ListKind::Bullet,
        },
    );
    out.list_styles.insert(
        "SFWPListStyle-Number".to_string(),
        Pages09ListStyle {
            id: "SFWPListStyle-Number".to_string(),
            ident: "liststyle-numbered".to_string(),
            kind: ListKind::Numbered,
        },
    );

    let mut para_id_to_09: BTreeMap<ObjectId, String> = BTreeMap::new();
    for ps in &para_styles_iwa {
        let id_str = format!("SFWPParagraphStyle-{}", ps.id.0);
        let ident_str = if ps.identifier.is_empty() {
            id_str.clone()
        } else {
            ps.identifier.clone()
        };
        para_id_to_09.insert(ps.id, id_str.clone());
        out.para_styles.insert(
            id_str.clone(),
            Pages09ParaStyle {
                id: id_str,
                ident: ident_str,
                name: ps.name.clone(),
                parent_ident: None,
                font_name: None,
                font_size_pt: Some(ps.font_size_pt),
                bold: Some(ps.bold_heading),
                italic: None,
                underline: None,
                alignment: Some(ps.alignment),
                space_before_pt: Some(ps.space_before_pt),
                space_after_pt: Some(ps.space_after_pt),
                first_line_indent_pt: Some(ps.first_line_indent_pt),
                left_indent_pt: Some(ps.left_indent_pt),
                keep_with_next: ps.keep_with_next,
                page_break_before: ps.page_break_before,
                outline_level: ps.heading_level,
                is_callout: ps.is_callout,
                list_style_ref: None,
                font_color: ps.text_color,
                line_spacing: ps.line_spacing_multiple,
                paragraph_fill: ps.background_color,
                border_sides: if ps.border_sides != 0 {
                    Some(ps.border_sides)
                } else {
                    None
                },
                border_width_pt: if ps.border_sides != 0 {
                    Some(ps.border_width_pt)
                } else {
                    None
                },
                border_color: ps.border_color,
                border_offset_pt: if ps.border_offset_pt != 0.0 {
                    Some(ps.border_offset_pt)
                } else {
                    None
                },
                ..Pages09ParaStyle::default()
            },
        );
    }

    let mut char_id_to_09: BTreeMap<ObjectId, String> = BTreeMap::new();
    for (&cid, cs) in &char_styles_iwa {
        let id_str = format!("SFWPCharacterStyle-{}", cid.0);
        char_id_to_09.insert(cid, id_str.clone());
        out.char_styles.insert(
            id_str.clone(),
            Pages09CharStyle {
                id: id_str.clone(),
                ident: id_str,
                name: String::new(),
                bold: cs.bold,
                italic: cs.italic,
                underline: cs.underline,
                strikethru: cs.strikethru,
                superscript: cs.superscript,
                subscript: cs.subscript,
                font_name: cs.font_family.clone(),
                font_size_pt: cs.font_size_pt,
                color: cs.color,
                background_color: cs.background_color,
                ..Pages09CharStyle::default()
            },
        );
    }

    for fn_ent in &footnotes_iwa {
        out.footnotes.push(Pages09Footnote {
            index: fn_ent.number.saturating_sub(1),
            mark: fn_ent.number.to_string(),
            text: fn_ent.text.clone(),
        });
    }

    let mut att_u16_to_id: BTreeMap<u32, String> = BTreeMap::new();
    for tbl in &tables_iwa {
        let aid = format!("SLTabularAttachment-{}", tbl.attachment_id.0);
        att_u16_to_id.insert(tbl.anchor_utf16, aid.clone());
        let mut cells = BTreeMap::new();
        for (&(r, c), cell) in &tbl.cells {
            cells.insert(
                (r, c),
                Pages09Cell {
                    value: cell.value.clone(),
                    align: cell.align,
                    is_header: r < tbl.header_rows || cell.shaded,
                    bold: cell.bold,
                    row_span: cell.row_span.max(1),
                    col_span: cell.col_span.max(1),
                    bg_rgba: tbl.ext.rich_styles.get(&(r, c)).and_then(|rs| rs.bg_rgba),
                    explicit_left: false,
                    formula: tbl.ext.formulas.get(&(r, c)).cloned(),
                },
            );
        }
        out.tables.insert(
            aid.clone(),
            Pages09Table {
                attachment_id: aid,
                name: tbl.name.clone(),
                rows: tbl.rows,
                cols: tbl.cols,
                header_rows: tbl.header_rows,
                header_cols: tbl.ext.header_cols,
                footer_rows: tbl.ext.footer_rows,
                col_widths_pt: tbl.col_widths_pt.clone(),
                row_heights_pt: tbl.ext.row_heights_pt.clone(),
                default_row_height_pt: tbl.default_row_height_pt,
                cells,
                borders: tbl.ext.borders.clone(),
                floating_pos_pt: tbl.ext.floating_pos_pt,
            },
        );
    }

    for img in &images_iwa {
        let aid = format!("SLImageAttachment-{}", img.attachment_id.0);
        att_u16_to_id.insert(img.anchor_utf16, aid.clone());
        let data_key = format!("Data/{}", img.file_name);
        if let Some(raw) = doc.package.raw_assets.get(&data_key) {
            out.media_assets.insert(img.file_name.clone(), raw.clone());
        }
        out.inline_images.insert(
            aid.clone(),
            Pages09InlineImage {
                attachment_id: aid,
                file_path: img.file_name.clone(),
                display_name: img.file_name.clone(),
                width_pt: img.width_pt,
                height_pt: img.height_pt,
                floating_pos_pt: None,
            },
        );
    }

    for ch in &charts_iwa {
        match ch.anchor {
            ShapeAnchor::TextAnchored {
                attachment_id,
                anchor_utf16,
            } => {
                let aid = format!("SLChartAttachment-{}", attachment_id.0);
                att_u16_to_id.insert(anchor_utf16, aid.clone());
                out.charts.insert(
                    aid.clone(),
                    Pages09Chart {
                        attachment_id: aid,
                        page_index: None,
                        x_pt: ch.x_pt,
                        y_pt: ch.y_pt,
                        z_order: ch.z_order,
                        spec: ch.spec.clone(),
                    },
                );
            }
            ShapeAnchor::PageFloating { page_index } => {
                out.floating_charts.push(Pages09Chart {
                    attachment_id: format!("SLFloatingChart-{}", ch.chart_id.0),
                    page_index: Some(page_index),
                    x_pt: ch.x_pt,
                    y_pt: ch.y_pt,
                    z_order: ch.z_order,
                    spec: ch.spec.clone(),
                });
            }
        }
    }

    for eq in &equations_iwa {
        if let ShapeAnchor::TextAnchored {
            attachment_id,
            anchor_utf16,
        } = eq.anchor
        {
            let aid = format!("SLEquationAttachment-{}", attachment_id.0);
            att_u16_to_id.insert(anchor_utf16, aid.clone());
            out.equations.insert(
                aid.clone(),
                Pages09Equation {
                    attachment_id: aid,
                    page_index: None,
                    x_pt: eq.x_pt,
                    y_pt: eq.y_pt,
                    latex_source: eq.latex_source.clone(),
                    mathml: eq.mathml.clone(),
                    display_mode: eq.display_mode,
                    font_size_pt: eq.font_size_pt,
                    color_rgba: eq.color_rgba,
                },
            );
        }
    }

    for sh in &shapes_iwa {
        let gs_id = format!("SFDGraphicStyle-{}", sh.shape_id.0);
        out.graphic_styles.insert(
            gs_id.clone(),
            Pages09GraphicStyle {
                id: gs_id.clone(),
                ident: gs_id.clone(),
                parent_ident: None,
                fill_color: sh.fill_color,
                stroke_color: sh.stroke_color,
                stroke_width_pt: sh.stroke_width_pt,
                has_shadow: sh.has_shadow,
                opacity: 1.0,
                wrap_mode: sh.wrap_mode,
                has_tail_arrow: sh.tail_arrow,
            },
        );
        let ls_id = format!("SFWPLayoutStyle-Shape-{}", sh.shape_id.0);
        out.layout_styles.insert(
            ls_id.clone(),
            Pages09LayoutStyle {
                id: ls_id.clone(),
                ident: ls_id.clone(),
                parent_ident: None,
                columns: sh.internal_columns.clone(),
                show_column_rule: false,
                continuous: true,
                padding_pt: sh.padding_pt,
                vertical_align: sh.vertical_align,
                has_explicit_padding: true,
                has_explicit_vertical_align: true,
            },
        );

        let mut box_paras = Vec::new();
        for line in sh.text.split('\n') {
            box_paras.push(Pages09Paragraph {
                style_ref: "paragraph-style-default".to_string(),
                list_level: None,
                restart_list: false,
                inlines: if line.is_empty() {
                    Vec::new()
                } else {
                    vec![Pages09Inline::Text(line.to_string())]
                },
            });
        }

        let (pidx, anchored_opt) = match sh.anchor {
            ShapeAnchor::PageFloating { page_index } => (page_index, None),
            ShapeAnchor::TextAnchored {
                attachment_id,
                anchor_utf16,
            } => {
                let aid = format!("SLAnchoredShape-{}", attachment_id.0);
                att_u16_to_id.insert(anchor_utf16, aid.clone());
                (0, Some(aid))
            }
        };

        out.floating_shapes.push(Pages09FloatingShape {
            id: format!("SLShapeInfo-{}", sh.shape_id.0),
            page_index: pidx,
            x_pt: sh.x_pt,
            y_pt: sh.y_pt,
            width_pt: sh.width_pt,
            height_pt: sh.height_pt,
            angle_deg: 0.0,
            corner_radius_pt: sh.corner_radius_pt,
            bezier_path: sh.bezier_path.clone(),
            graphic_style_ref: Some(gs_id),
            layout_style_ref: Some(ls_id),
            paragraphs: box_paras,
            z_order: sh.z_order,
            text_anchored_attachment_id: anchored_opt,
            linked_thread_id: None,
            linked_order_in_thread: None,
            max_attachment_scale_x: None,
            max_attachment_scale_y: None,
            is_master: false,
            is_background_master: false,
            master_section_ref: None,
        });
    }

    for (&tid, story) in &linked_graph.stories {
        let chain = linked_graph.ordered_frames_for_thread(tid);
        for (ord_idx, lf) in chain.iter().enumerate() {
            let gs_id = format!("SFDGraphicStyle-Thread-{}-{}", tid, lf.frame_id.0);
            out.graphic_styles.insert(
                gs_id.clone(),
                Pages09GraphicStyle {
                    id: gs_id.clone(),
                    ident: gs_id.clone(),
                    parent_ident: None,
                    fill_color: lf.fill_rgba,
                    stroke_color: lf.stroke_rgba,
                    stroke_width_pt: lf.stroke_width_pt,
                    has_shadow: false,
                    opacity: 1.0,
                    wrap_mode: TextWrapMode::NoneOverlay,
                    has_tail_arrow: false,
                },
            );
            let inner_r = lf.inner_content_rect_q26();
            let pad_l = (inner_r.min_x.to_pt_f32() - lf.x_pt).max(0.0);
            let pad_t = (inner_r.min_y.to_pt_f32() - lf.y_pt).max(0.0);
            let pad_r = (lf.x_pt + lf.width_pt - inner_r.max_x.to_pt_f32()).max(0.0);
            let pad_b = (lf.y_pt + lf.height_pt - inner_r.max_y.to_pt_f32()).max(0.0);
            let ls_id = format!("SFWPLayoutStyle-Thread-{}-{}", tid, lf.frame_id.0);
            out.layout_styles.insert(
                ls_id.clone(),
                Pages09LayoutStyle {
                    id: ls_id.clone(),
                    ident: ls_id.clone(),
                    parent_ident: None,
                    columns: ColumnLayoutSpec::equal(
                        lf.columns.count.max(1) as u32,
                        lf.columns.gutter_pt,
                    ),
                    show_column_rule: lf.columns.show_column_rule,
                    continuous: true,
                    padding_pt: [pad_l, pad_t, pad_r, pad_b],
                    vertical_align: lf.vertical_align,
                    has_explicit_padding: true,
                    has_explicit_vertical_align: true,
                },
            );
            let mut paras09 = Vec::new();
            if ord_idx == 0 {
                for line in story.text.split('\n') {
                    paras09.push(Pages09Paragraph {
                        style_ref: "paragraph-style-default".to_string(),
                        list_level: None,
                        restart_list: false,
                        inlines: if line.is_empty() {
                            Vec::new()
                        } else {
                            vec![Pages09Inline::Text(line.to_string())]
                        },
                    });
                }
            }
            out.floating_shapes.push(Pages09FloatingShape {
                id: format!("SLLinkedFrame-{}-{}", tid, lf.frame_id.0),
                page_index: lf.page_index,
                x_pt: lf.x_pt,
                y_pt: lf.y_pt,
                width_pt: lf.width_pt,
                height_pt: lf.height_pt,
                angle_deg: 0.0,
                corner_radius_pt: lf.corner_radius_pt,
                bezier_path: None,
                graphic_style_ref: Some(gs_id),
                layout_style_ref: Some(ls_id),
                paragraphs: paras09,
                z_order: (ord_idx as u32) + 100,
                text_anchored_attachment_id: None,
                linked_thread_id: Some(tid),
                linked_order_in_thread: Some(ord_idx as u32),
                max_attachment_scale_x: None,
                max_attachment_scale_y: None,
                is_master: false,
                is_background_master: false,
                master_section_ref: None,
            });
        }
    }

    let utf16_units: Vec<u16> = snap.text.encode_utf16().collect();
    for (sec_idx, sec) in sections_iwa.iter().enumerate() {
        let lay_id = format!("SFWPLayoutStyle-Sec-{}", sec_idx);
        out.layout_styles.insert(
            lay_id.clone(),
            Pages09LayoutStyle {
                id: lay_id.clone(),
                ident: lay_id.clone(),
                parent_ident: None,
                columns: sec.columns.clone(),
                show_column_rule: sec.show_column_rule,
                continuous: sec.start_kind == SectionStartKind::ContinuousSamePage,
                padding_pt: [0.0, 0.0, 0.0, 0.0],
                vertical_align: VerticalTextAlign::Top,
                has_explicit_padding: true,
                has_explicit_vertical_align: true,
            },
        );

        let st = (sec.utf16_start as usize).min(utf16_units.len());
        let en = (sec.utf16_end as usize).min(utf16_units.len());
        let mut paragraphs = Vec::new();
        let mut p_start = st;

        while p_start <= en {
            let mut p_end = p_start;
            while p_end < en && utf16_units[p_end] != (b'\n' as u16) {
                p_end += 1;
            }
            let slice = &utf16_units[p_start..p_end];
            if !(slice.len() == 1 && slice[0] == (SECTION_BREAK_CHAR as u16)) {
                let p_u16 = p_start as u32;
                let ps_ref = snap
                    .para_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= p_u16 && r.style_id.is_some())
                    .and_then(|r| r.style_id)
                    .and_then(|id| para_id_to_09.get(&id).cloned())
                    .unwrap_or_else(|| "paragraph-style-default".to_string());

                let list_sid = snap
                    .list_runs
                    .iter()
                    .rev()
                    .find(|r| r.utf16_index <= p_u16)
                    .and_then(|r| r.style_id);
                let list_kind = list_sid
                    .and_then(|id| list_styles_iwa.get(&id).copied())
                    .unwrap_or(ListKind::None);
                let list_level = if list_kind != ListKind::None {
                    let lvl = snap
                        .para_data
                        .iter()
                        .rev()
                        .find(|e| e.utf16_index <= p_u16)
                        .map(|e| e.first + 1)
                        .unwrap_or(1);
                    if let Some(ps_mut) = out.para_styles.get_mut(&ps_ref) {
                        ps_mut.list_style_ref = Some(match list_kind {
                            ListKind::Numbered => "SFWPListStyle-Number".to_string(),
                            _ => "SFWPListStyle-Bullet".to_string(),
                        });
                    }
                    Some(lvl)
                } else {
                    None
                };

                let inlines = build_09_inlines_for_range(
                    &utf16_units,
                    p_start,
                    p_end,
                    &snap.char_runs,
                    &char_id_to_09,
                    &links_iwa,
                    &footnotes_iwa,
                    &att_u16_to_id,
                );

                paragraphs.push(Pages09Paragraph {
                    style_ref: ps_ref,
                    list_level,
                    restart_list: false,
                    inlines,
                });
            }
            if p_end >= en {
                break;
            }
            p_start = p_end + 1;
        }

        out.sections.push(Pages09Section {
            name: sec.name.clone(),
            style_ref: format!("section-style-{}", sec_idx),
            start_kind: sec.start_kind,
            layouts: vec![Pages09LayoutBlock {
                style_ref: lay_id,
                paragraphs,
            }],
        });
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_09_inlines_for_range(
    units: &[u16],
    start: usize,
    end: usize,
    char_runs: &[StyleRun],
    char_id_to_09: &BTreeMap<ObjectId, String>,
    links: &[pgx2_model::HyperlinkSpan],
    footnotes: &[pgx2_model::FootnoteEntry],
    att_u16_to_id: &BTreeMap<u32, String>,
) -> Vec<Pages09Inline> {
    let mut out = Vec::new();
    let mut i = start;

    while i < end {
        let u_idx = i as u32;
        if let Some(link) = links.iter().find(|l| {
            l.utf16_start == u_idx && (l.utf16_end as usize) <= end && l.utf16_end > u_idx
        }) {
            let l_end = link.utf16_end as usize;
            let txt = String::from_utf16_lossy(&units[i..l_end]);
            let cstyle = active_char_style_09(char_runs, char_id_to_09, u_idx);
            out.push(Pages09Inline::Hyperlink {
                href: link.url.clone(),
                style_ref: cstyle,
                text: txt,
            });
            i = l_end;
            continue;
        }

        if let Some(fn_ent) = footnotes.iter().find(|f| f.anchor_utf16 == u_idx) {
            out.push(Pages09Inline::FootnoteRef {
                index: fn_ent.number.saturating_sub(1),
                autonumber: true,
            });
            i += 1;
            continue;
        }
        if let Some(aid) = att_u16_to_id.get(&u_idx) {
            out.push(Pages09Inline::AttachmentRef {
                attachment_id: aid.clone(),
            });
            i += 1;
            continue;
        }

        let cu = units[i];
        if cu == (OBJECT_REPLACEMENT_CHAR as u16) || cu == 0x000E {
            i += 1;
            continue;
        }
        if cu == (b'\t' as u16) {
            out.push(Pages09Inline::Tab);
            i += 1;
            continue;
        }
        if cu == (SECTION_BREAK_CHAR as u16) {
            i += 1;
            continue;
        }

        let cur_cstyle = active_char_style_09(char_runs, char_id_to_09, u_idx);
        let run_start = i;
        i += 1;
        while i < end {
            let next_u = i as u32;
            let ncu = units[i];
            if ncu == (OBJECT_REPLACEMENT_CHAR as u16)
                || ncu == 0x000E
                || ncu == (b'\t' as u16)
                || ncu == (SECTION_BREAK_CHAR as u16)
                || footnotes.iter().any(|f| f.anchor_utf16 == next_u)
                || att_u16_to_id.contains_key(&next_u)
                || links.iter().any(|l| l.utf16_start == next_u)
                || active_char_style_09(char_runs, char_id_to_09, next_u) != cur_cstyle
            {
                break;
            }
            i += 1;
        }
        let txt = String::from_utf16_lossy(&units[run_start..i]);
        if !txt.is_empty() {
            if let Some(sr) = cur_cstyle {
                out.push(Pages09Inline::Span {
                    style_ref: sr,
                    text: txt,
                });
            } else {
                out.push(Pages09Inline::Text(txt));
            }
        }
    }
    out
}

fn active_char_style_09(
    char_runs: &[StyleRun],
    char_id_to_09: &BTreeMap<ObjectId, String>,
    u_idx: u32,
) -> Option<String> {
    char_runs
        .iter()
        .rev()
        .find(|r| r.utf16_index <= u_idx)
        .and_then(|r| r.style_id)
        .and_then(|id| char_id_to_09.get(&id).cloned())
}
