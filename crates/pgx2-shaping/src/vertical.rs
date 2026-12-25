#![forbid(unsafe_code)]

use crate::gsub::{apply_gsub_table, ShapingSlot};
use crate::linebreak::{analyze_line_break_opportunities, BreakKind, CjkLineWrapPolicy};
use crate::otl_common::GdefTable;
use crate::unicode_props::{ArabicPositionalForm, Script, VerticalOrientation};
use pgx2_contracts::{PointQ26, Q26Pt};
use pgx2_font::{FontFace, SfntTag};

/// Enumerates `WritingMode` variants for `vertical`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritingMode {
    HorizontalTb,
    VerticalRl,
    VerticalLr,
}

impl WritingMode {
    /// Returns whether `WritingMode` satisfies `is_vertical`.
    #[inline]
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::VerticalRl | Self::VerticalLr)
    }
}

/// Enumerates `VerticalGlyphPlacement` variants for `vertical`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalGlyphPlacement {
    Upright,
    Rotated90Cw,
    TateChuYoko { digits: u8 },
}

/// Represents `VerticalPositionedGlyph` (vertical positioned glyph) in `vertical`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerticalPositionedGlyph {
    pub glyph_id: u16,
    pub text: String,
    pub cluster_utf16: u32,
    pub cluster_utf16_len: u16,
    pub center_x: Q26Pt,
    pub top_y: Q26Pt,
    pub baseline_y: Q26Pt,
    pub advance_y: Q26Pt,
    pub placement: VerticalGlyphPlacement,
}

/// Represents `VerticalColumn` (vertical column) in `vertical`.
#[derive(Debug, Clone)]
pub struct VerticalColumn {
    pub column_index: usize,
    pub center_x: Q26Pt,
    pub top_y: Q26Pt,
    pub used_height: Q26Pt,
    pub glyphs: Vec<VerticalPositionedGlyph>,
}

/// Represents `VerticalLayoutResult` (vertical layout result) in `vertical`.
#[derive(Debug, Clone)]
pub struct VerticalLayoutResult {
    pub mode: WritingMode,
    pub column_width: Q26Pt,
    pub column_gap: Q26Pt,
    pub columns: Vec<VerticalColumn>,
    pub vert_substitutions_applied: usize,
}

/// Represents `VerticalLayoutParams` (vertical layout params) in `vertical`.
pub struct VerticalLayoutParams {
    pub mode: WritingMode,
    pub font_size: Q26Pt,
    pub start_x: Q26Pt,
    pub top_y: Q26Pt,
    pub max_column_height: Q26Pt,
    pub column_width: Q26Pt,
    pub column_gap: Q26Pt,
    pub enable_tate_chu_yoko_2digit: bool,
}

/// Computes or performs `layout_vertical_paragraph` in `vertical`.
pub fn layout_vertical_paragraph(
    text: &str,
    base_utf16: u32,
    face: &FontFace,
    gdef: Option<&GdefTable>,
    params: &VerticalLayoutParams,
) -> VerticalLayoutResult {
    let chars: Vec<char> = text.chars().collect();
    let breaks = analyze_line_break_opportunities(text, CjkLineWrapPolicy::CjkStrictKinsoku);
    let vert_features = [
        SfntTag::from_bytes(*b"vrt2"),
        SfntTag::from_bytes(*b"vert"),
        SfntTag::from_bytes(*b"vkna"),
    ];
    let gsub_opt = face.raw_table(SfntTag::GSUB);

    let mut columns: Vec<VerticalColumn> = Vec::new();
    let col_step = if params.mode == WritingMode::VerticalRl {
        -(params.column_width.0 + params.column_gap.0)
    } else {
        params.column_width.0 + params.column_gap.0
    };

    let mut col_idx = 0usize;
    let mut cur_center_x = params.start_x;
    let mut cur_y = params.top_y.0;
    let max_y = params.top_y.0 + params.max_column_height.0.max(params.font_size.0 * 2);
    let mut cur_glyphs: Vec<VerticalPositionedGlyph> = Vec::new();
    let mut subst_count = 0usize;

    let flush_col = |cols: &mut Vec<VerticalColumn>,
                     c_idx: &mut usize,
                     cx: &mut Q26Pt,
                     cy: &mut i32,
                     gvec: &mut Vec<VerticalPositionedGlyph>| {
        let used = (*cy - params.top_y.0).max(0);
        cols.push(VerticalColumn {
            column_index: *c_idx,
            center_x: *cx,
            top_y: params.top_y,
            used_height: Q26Pt(used),
            glyphs: std::mem::take(gvec),
        });
        *c_idx += 1;
        *cx = Q26Pt(cx.0 + col_step);
        *cy = params.top_y.0;
    };

    let is_tcy_pair_start = |idx: usize| -> bool {
        params.enable_tate_chu_yoko_2digit
            && idx + 1 < chars.len()
            && chars[idx].is_ascii_digit()
            && chars[idx + 1].is_ascii_digit()
            && (idx == 0 || !chars[idx - 1].is_ascii_digit())
            && (idx + 2 >= chars.len() || !chars[idx + 2].is_ascii_digit())
    };

    let mut precomputed_gids: Vec<u16> = chars.iter().map(|&c| face.glyph_id(c)).collect();
    if let Some(gsub_raw) = gsub_opt {
        let mut r_start = 0usize;
        let mut r_u16 = base_utf16;
        while r_start < chars.len() {
            let c0 = chars[r_start];
            let c0_u16 = c0.len_utf16() as u32;
            if c0 == '\n' {
                r_u16 += c0_u16;
                r_start += 1;
                continue;
            }
            if is_tcy_pair_start(r_start) {
                r_u16 += 2;
                r_start += 2;
                continue;
            }
            let sc0 = Script::classify(c0);
            let mut run_slots = Vec::new();
            let mut run_indices = Vec::new();
            let mut cursor = r_start;
            let mut slot_u16 = r_u16;
            while cursor < chars.len() {
                let cc = chars[cursor];
                if cc == '\n' || is_tcy_pair_start(cursor) {
                    break;
                }
                let sc = Script::classify(cc);
                if sc != sc0
                    && sc != Script::Common
                    && sc != Script::Inherited
                    && sc0 != Script::Common
                {
                    break;
                }
                let cu16 = cc.len_utf16() as u16;
                run_slots.push(ShapingSlot::new(
                    precomputed_gids[cursor],
                    slot_u16,
                    cu16,
                    ArabicPositionalForm::None,
                ));
                run_indices.push(cursor);
                slot_u16 += cu16 as u32;
                cursor += 1;
            }
            apply_gsub_table(
                gsub_raw,
                gdef,
                sc0.to_opentype_tag(),
                None,
                &vert_features,
                &mut run_slots,
            );
            for slot in &run_slots {
                for &orig_idx in &run_indices {
                    let orig_gid = precomputed_gids[orig_idx];
                    let expected_cluster = base_utf16
                        + chars[..orig_idx]
                            .iter()
                            .map(|ch| ch.len_utf16() as u32)
                            .sum::<u32>();
                    if slot.cluster_utf16 == expected_cluster
                        && slot.gid != 0
                        && slot.gid != orig_gid
                    {
                        precomputed_gids[orig_idx] = slot.gid;
                        subst_count += 1;
                    }
                }
            }
            r_u16 = slot_u16;
            r_start = cursor;
        }
    }

    let mut i = 0usize;
    let mut cur_u16 = base_utf16;

    while i < chars.len() {
        let ch = chars[i];
        let ch_u16 = ch.len_utf16() as u16;

        if ch == '\n' {
            flush_col(
                &mut columns,
                &mut col_idx,
                &mut cur_center_x,
                &mut cur_y,
                &mut cur_glyphs,
            );
            cur_u16 += ch_u16 as u32;
            i += 1;
            continue;
        }

        if params.enable_tate_chu_yoko_2digit
            && ch.is_ascii_digit()
            && i + 1 < chars.len()
            && chars[i + 1].is_ascii_digit()
            && (i == 0 || !chars[i - 1].is_ascii_digit())
            && (i + 2 >= chars.len() || !chars[i + 2].is_ascii_digit())
        {
            let adv_y = params.font_size.0;
            if !cur_glyphs.is_empty() && cur_y + adv_y > max_y {
                flush_col(
                    &mut columns,
                    &mut col_idx,
                    &mut cur_center_x,
                    &mut cur_y,
                    &mut cur_glyphs,
                );
            }
            let pair_str = format!("{}{}", ch, chars[i + 1]);
            let base_off = face.baseline_offset_q26(params.font_size).0;
            cur_glyphs.push(VerticalPositionedGlyph {
                glyph_id: face.glyph_id(ch),
                text: pair_str,
                cluster_utf16: cur_u16,
                cluster_utf16_len: 2,
                center_x: cur_center_x,
                top_y: Q26Pt(cur_y),
                baseline_y: Q26Pt(cur_y + base_off),
                advance_y: Q26Pt(adv_y),
                placement: VerticalGlyphPlacement::TateChuYoko { digits: 2 },
            });
            cur_y += adv_y;
            cur_u16 += 2;
            i += 2;
            continue;
        }

        let base_gid = face.glyph_id(ch);
        let final_gid = precomputed_gids[i];

        let vo = VerticalOrientation::classify(ch);
        let placement = if final_gid != base_gid || vo.prefers_upright() {
            VerticalGlyphPlacement::Upright
        } else {
            VerticalGlyphPlacement::Rotated90Cw
        };

        let adv_units = match placement {
            VerticalGlyphPlacement::Upright => face.glyph_vertical_advance_units(final_gid),
            VerticalGlyphPlacement::Rotated90Cw => face.glyph_advance_units(final_gid),
            VerticalGlyphPlacement::TateChuYoko { .. } => face.units_per_em() as i32,
        };
        let adv_y = face
            .design_units_to_q26(adv_units, params.font_size)
            .0
            .max(16);

        let prev_allows_break = if i == 0 {
            false
        } else {
            breaks.get(i - 1).copied().unwrap_or(BreakKind::Allowed) != BreakKind::Prohibited
        };

        if !cur_glyphs.is_empty() && cur_y + adv_y > max_y && prev_allows_break {
            flush_col(
                &mut columns,
                &mut col_idx,
                &mut cur_center_x,
                &mut cur_y,
                &mut cur_glyphs,
            );
        }

        let origin_y_units = face.glyph_vert_origin_y_units(final_gid);
        let baseline_delta = face
            .design_units_to_q26(origin_y_units, params.font_size)
            .0
            .clamp(adv_y / 2, adv_y);

        cur_glyphs.push(VerticalPositionedGlyph {
            glyph_id: final_gid,
            text: ch.to_string(),
            cluster_utf16: cur_u16,
            cluster_utf16_len: ch_u16,
            center_x: cur_center_x,
            top_y: Q26Pt(cur_y),
            baseline_y: Q26Pt(cur_y + baseline_delta),
            advance_y: Q26Pt(adv_y),
            placement,
        });

        cur_y += adv_y;
        cur_u16 += ch_u16 as u32;
        i += 1;
    }

    if !cur_glyphs.is_empty() || columns.is_empty() {
        flush_col(
            &mut columns,
            &mut col_idx,
            &mut cur_center_x,
            &mut cur_y,
            &mut cur_glyphs,
        );
    }

    VerticalLayoutResult {
        mode: params.mode,
        column_width: params.column_width,
        column_gap: params.column_gap,
        columns,
        vert_substitutions_applied: subst_count,
    }
}

/// Computes or performs `render_vertical_layout_svg` in `vertical`.
pub fn render_vertical_layout_svg(
    layout: &VerticalLayoutResult,
    face: &FontFace,
    font_size: Q26Pt,
    dpi: u32,
    as_vector_outlines: bool,
) -> String {
    let fsz_px = ((font_size.0 as f32) / 64.0) * ((dpi as f32) / 72.0);
    let mut svg = String::with_capacity(4096);
    for col in &layout.columns {
        for g in &col.glyphs {
            if as_vector_outlines && matches!(g.placement, VerticalGlyphPlacement::Upright) {
                let half_adv = face.glyph_advance_q26(g.glyph_id, font_size).0 / 2;
                let origin = PointQ26::new(Q26Pt(g.center_x.0 - half_adv), g.baseline_y);
                if let Ok(outline) =
                    face.extract_scaled_outline(g.glyph_id, font_size, origin, false)
                {
                    let d = outline.to_svg_path_d(dpi);
                    if !d.is_empty() {
                        svg.push_str(&format!("  <path d=\"{}\" fill=\"#1f2328\"/>\n", d));
                        continue;
                    }
                }
            }
            let cx_px = g.center_x.snap_to_pixel_grid(dpi);
            let by_px = g.baseline_y.snap_to_pixel_grid(dpi);
            let ty_px = g.top_y.snap_to_pixel_grid(dpi);
            let mid_y_px = ty_px + (g.advance_y.snap_to_pixel_grid(dpi) / 2);
            let escaped = escape_svg_text(&g.text);
            match g.placement {
                VerticalGlyphPlacement::Upright => {
                    svg.push_str(&format!(
                        "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"{:.2}\" fill=\"#1f2328\">{}</text>\n",
                        cx_px, by_px, fsz_px, escaped
                    ));
                }
                VerticalGlyphPlacement::Rotated90Cw => {
                    svg.push_str(&format!(
                        "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" dominant-baseline=\"central\" transform=\"rotate(90 {} {})\" font-size=\"{:.2}\" fill=\"#1f2328\">{}</text>\n",
                        cx_px, mid_y_px, cx_px, mid_y_px, fsz_px, escaped
                    ));
                }
                VerticalGlyphPlacement::TateChuYoko { .. } => {
                    svg.push_str(&format!(
                        "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"{:.2}\" textLength=\"{:.1}\" lengthAdjust=\"spacingAndGlyphs\" fill=\"#1f2328\">{}</text>\n",
                        cx_px,
                        by_px,
                        fsz_px * 0.86,
                        fsz_px * 0.95,
                        escaped
                    ));
                }
            }
        }
    }
    svg
}

fn escape_svg_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}
