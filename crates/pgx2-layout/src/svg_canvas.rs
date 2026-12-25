#![forbid(unsafe_code)]

use crate::master_header_footer::StampedMasterBackdrop;
use crate::shaping_bridge::{
    emit_shaped_line_vector_svg, render_vertical_body_page_svg_fragment, GlyphRenderMode,
};
use crate::{Dpi, FpPt, PagePrimitive, PageScene, PositionedLine, SceneGraph};
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::DrawableSvgEmitter;
use pgx2_model::{CellAlign, MasterBorderOrnament, TextAlignment, TocLeaderKind};

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{000B}' | '\u{000C}' | '\u{2028}' | '\u{2029}' => out.push(' '),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c if c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn emit_svg_defs(svg: &mut String, include_page_shadow: bool, extra_defs: &str) {
    svg.push_str("  <defs>\n");
    if include_page_shadow {
        svg.push_str("    <filter id=\"pages-shadow\" x=\"-4%\" y=\"-2%\" width=\"108%\" height=\"106%\">\n      <feDropShadow dx=\"0\" dy=\"2\" stdDeviation=\"4\" flood-color=\"#0f172a\" flood-opacity=\"0.12\"/>\n    </filter>\n");
    }
    svg.push_str("    <filter id=\"float-shadow\" x=\"-8%\" y=\"-8%\" width=\"118%\" height=\"120%\">\n      <feDropShadow dx=\"0\" dy=\"3\" stdDeviation=\"4\" flood-color=\"#0f172a\" flood-opacity=\"0.14\"/>\n    </filter>\n");
    if !extra_defs.is_empty() {
        svg.push_str(extra_defs);
    }
    svg.push_str("  </defs>\n");
}

fn emit_page_drawable_fragments(page: &PageScene, dpi: Dpi) -> (String, String) {
    if page.drawable_scene.nodes.is_empty() {
        return (String::new(), String::new());
    }
    let page_idx = page.page_number.saturating_sub(1) as u32;
    let budget = SecurityBudget::strict_default();
    let assets = &page.raw_media_assets;
    let lookup = |k: &str| assets.get(k).map(|v| v.as_slice());
    let emitter = DrawableSvgEmitter::new(dpi.ppi().max(1) as u32, &budget, &lookup);
    let mut defs = String::new();
    let mut body = String::new();
    emitter.emit_page_layer(&page.drawable_scene, page_idx, &mut defs, &mut body);
    (defs, body)
}

fn emit_master_gradient_def(page: &PageScene) -> String {
    let Some(mi) = &page.master_info else {
        return String::new();
    };
    if let (Some(top), Some(bot)) = (&mi.backdrop.fill_top_hex, &mi.backdrop.fill_bottom_hex) {
        if top != bot {
            return format!(
                "    <linearGradient id=\"master-bg-p{}\" x1=\"0%\" y1=\"0%\" x2=\"0%\" y2=\"100%\">\n      <stop offset=\"0%\" stop-color=\"{}\"/>\n      <stop offset=\"100%\" stop-color=\"{}\"/>\n    </linearGradient>\n",
                page.page_number, top, bot
            );
        }
    }
    String::new()
}

/// Computes or performs `render_single_page_svg` in `svg_canvas`.
pub fn render_single_page_svg(page: &PageScene, dpi: Dpi) -> String {
    let w_px = dpi.pt_to_px_round(page.width);
    let h_px = dpi.pt_to_px_round(page.height);
    let (mut draw_defs, draw_body) = emit_page_drawable_fragments(page, dpi);
    draw_defs.push_str(&emit_master_gradient_def(page));
    let mut svg = String::with_capacity(12288 + draw_body.len());
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" shape-rendering=\"geometricPrecision\" text-rendering=\"geometricPrecision\">\n",
        w_px, h_px, w_px, h_px
    ));
    emit_svg_defs(&mut svg, false, &draw_defs);
    let base_fill = resolve_page_base_fill(page);
    svg.push_str(&format!(
        "  <rect x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"{}\" fill=\"{}\" stroke=\"#d0d7de\" stroke-width=\"1\"/>\n",
        (w_px - 1).max(1),
        (h_px - 1).max(1),
        base_fill
    ));
    emit_page_body(&mut svg, page, dpi, 0, 0, &draw_body);
    svg.push_str("</svg>\n");
    svg
}

/// Computes or performs `emit_embedded_page_into_svg` in `svg_canvas`.
pub fn emit_embedded_page_into_svg(svg: &mut String, page: &PageScene, dpi: Dpi, ox: i32, oy: i32) {
    let pw = dpi.pt_to_px_round(page.width);
    let ph = dpi.pt_to_px_round(page.height);
    let (draw_defs, draw_body) = emit_page_drawable_fragments(page, dpi);
    let grad_def = emit_master_gradient_def(page);
    if !draw_defs.is_empty() || !grad_def.is_empty() {
        svg.push_str("  <defs>\n");
        svg.push_str(&draw_defs);
        svg.push_str(&grad_def);
        svg.push_str("  </defs>\n");
    }
    let base_fill = resolve_page_base_fill(page);
    svg.push_str(&format!(
        "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" filter=\"url(#spread-shadow)\"/>\n",
        ox, oy, pw, ph, base_fill
    ));
    svg.push_str(&format!(
        "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#c8d1da\" stroke-width=\"1\"/>\n",
        ox,
        oy,
        (pw - 1).max(1),
        (ph - 1).max(1)
    ));
    emit_page_body(svg, page, dpi, ox, oy, &draw_body);
}

fn resolve_page_base_fill(page: &PageScene) -> String {
    if let Some(bg) = &page.canvas_background_hex {
        return bg.clone();
    }
    if let Some(mi) = &page.master_info {
        match (&mi.backdrop.fill_top_hex, &mi.backdrop.fill_bottom_hex) {
            (Some(top), Some(bot)) if top != bot => {
                return format!("url(#master-bg-p{})", page.page_number);
            }
            (Some(top), _) => return top.clone(),
            (None, Some(bot)) => return bot.clone(),
            (None, None) => {}
        }
    }
    "#ffffff".to_string()
}

/// Computes or performs `render_workspace_canvas_svg` in `svg_canvas`.
pub fn render_workspace_canvas_svg(scene: &SceneGraph, dpi: Dpi) -> String {
    if scene.pages.is_empty() {
        return "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"/>"
            .to_string();
    }
    let pad_x = 36i32;
    let pad_top = 44i32;
    let page_gap = 28i32;
    let max_page_w = scene
        .pages
        .iter()
        .map(|p| dpi.pt_to_px_round(p.width))
        .max()
        .unwrap_or(600);
    let total_w = max_page_w + pad_x * 2;
    let mut total_h = pad_top;
    let mut page_draw_frags = Vec::with_capacity(scene.pages.len());
    let mut all_draw_defs = String::new();
    for p in &scene.pages {
        total_h += dpi.pt_to_px_round(p.height) + page_gap;
        let (d_defs, d_body) = emit_page_drawable_fragments(p, dpi);
        all_draw_defs.push_str(&d_defs);
        all_draw_defs.push_str(&emit_master_gradient_def(p));
        page_draw_frags.push(d_body);
    }

    let mut svg = String::with_capacity(16384 * scene.pages.len() + all_draw_defs.len());
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" shape-rendering=\"geometricPrecision\" text-rendering=\"geometricPrecision\">\n",
        total_w, total_h, total_w, total_h
    ));
    emit_svg_defs(&mut svg, true, &all_draw_defs);
    svg.push_str(&format!(
        "  <rect width=\"{}\" height=\"{}\" fill=\"#e9edf2\"/>\n",
        total_w, total_h
    ));
    svg.push_str(&format!(
        "  <rect x=\"0\" y=\"0\" width=\"{}\" height=\"28\" fill=\"#f6f8fa\" stroke=\"#d0d7de\" stroke-width=\"1\"/>\n",
        total_w
    ));

    let mut tick_x = pad_x;
    while tick_x <= pad_x + max_page_w {
        let rel = tick_x - pad_x;
        let tick_h = if rel % 96 == 0 { 9 } else { 4 };
        svg.push_str(&format!(
            "  <line x1=\"{}.5\" y1=\"{}\" x2=\"{}.5\" y2=\"28\" stroke=\"#8c959f\" stroke-width=\"1\"/>\n",
            tick_x,
            28 - tick_h,
            tick_x
        ));
        if rel % 96 == 0 {
            svg.push_str(&format!(
                "  <text x=\"{}\" y=\"15\" font-size=\"9\" fill=\"#57606a\">{}px</text>\n",
                tick_x + 3,
                rel
            ));
        }
        tick_x += 24;
    }

    let mut cur_y = pad_top;
    for (p_idx, page) in scene.pages.iter().enumerate() {
        let pw = dpi.pt_to_px_round(page.width);
        let ph = dpi.pt_to_px_round(page.height);
        let base_fill = resolve_page_base_fill(page);
        svg.push_str(&format!(
            "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" filter=\"url(#pages-shadow)\"/>\n",
            pad_x, cur_y, pw, ph, base_fill
        ));
        svg.push_str(&format!(
            "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#c8d1da\" stroke-width=\"1\"/>\n",
            pad_x,
            cur_y,
            (pw - 1).max(1),
            (ph - 1).max(1)
        ));
        emit_page_body(&mut svg, page, dpi, pad_x, cur_y, &page_draw_frags[p_idx]);
        cur_y += ph + page_gap;
    }

    svg.push_str("</svg>\n");
    svg
}

fn emit_positioned_line(
    svg: &mut String,
    page: &PageScene,
    line: &PositionedLine,
    dpi: Dpi,
    ox: i32,
    oy: i32,
) {
    let lx = ox + dpi.pt_to_px_round(line.x);
    let baseline = oy + dpi.pt_to_px_round(line.baseline_y);
    let fsz = dpi.pt_to_px_f32(line.font_size);
    let weight = if line.bold { "700" } else { "400" };
    let style_attr = if line.italic {
        " font-style=\"italic\""
    } else {
        ""
    };
    let fill = &line.color_hex;

    if let Some(marker) = &line.list_marker {
        let mx = (lx - dpi.pt_to_px_round(FpPt::from_f32(14.0))).max(ox + 4);
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{}\" font-size=\"{:.2}\" font-weight=\"600\" fill=\"#1e3a5f\">{}</text>\n",
            mx,
            baseline,
            fsz,
            xml_escape(marker)
        ));
    }

    if page.glyph_render_mode == GlyphRenderMode::VectorOutlinePaths {
        let face_opt = if line.bold {
            page.bold_shaping_face
                .as_ref()
                .or(page.shaping_face.as_ref())
        } else {
            page.shaping_face.as_ref()
        };
        if let (Some(shaped), Some(face)) = (&line.shaped, face_opt) {
            let paths = emit_shaped_line_vector_svg(
                shaped,
                face,
                page.font_registry.as_ref(),
                line.font_size,
                line.x,
                line.baseline_y,
                dpi,
                ox,
                oy,
                fill,
            );
            svg.push_str(&paths);
            if line.underline {
                let uy = (baseline + 2) as f32 + 0.5;
                let uw = dpi.pt_to_px_round(line.width);
                svg.push_str(&format!(
                    "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
                    lx,
                    uy,
                    lx + uw,
                    uy,
                    fill
                ));
            }
            return;
        }
    }

    if line.segments.len() > 1 {
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{}\" font-size=\"{:.2}\">",
            lx, baseline, fsz
        ));
        for seg in &line.segments {
            let sw = if seg.bold { "700" } else { "400" };
            let si = if seg.italic {
                " font-style=\"italic\""
            } else {
                ""
            };
            let su = if seg.underline {
                " text-decoration=\"underline\""
            } else {
                ""
            };
            svg.push_str(&format!(
                "<tspan font-weight=\"{}\"{}{} fill=\"{}\">{}</tspan>",
                sw,
                si,
                su,
                seg.color_hex,
                xml_escape(&seg.text)
            ));
        }
        svg.push_str("</text>\n");
    } else if line.alignment == TextAlignment::Justified
        && line.target_width.0 > line.width.0
        && line.text.contains(' ')
    {
        let target_px = dpi.pt_to_px_round(line.target_width);
        let seg0 = line.segments.first();
        let w0 = seg0
            .map(|s| if s.bold { "700" } else { "400" })
            .unwrap_or(weight);
        let f0 = seg0.map(|s| s.color_hex.as_str()).unwrap_or(fill);
        let u0 = if seg0.map_or(line.underline, |s| s.underline) {
            " text-decoration=\"underline\""
        } else {
            ""
        };
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{}\" textLength=\"{}\" lengthAdjust=\"spacing\" font-size=\"{:.2}\" font-weight=\"{}\"{}{} fill=\"{}\">{}</text>\n",
            lx,
            baseline,
            target_px,
            fsz,
            w0,
            style_attr,
            u0,
            f0,
            xml_escape(&line.text)
        ));
    } else {
        let seg0 = line.segments.first();
        let w0 = seg0
            .map(|s| if s.bold { "700" } else { "400" })
            .unwrap_or(weight);
        let f0 = seg0.map(|s| s.color_hex.as_str()).unwrap_or(fill);
        let u0 = if seg0.map_or(line.underline, |s| s.underline) {
            " text-decoration=\"underline\""
        } else {
            ""
        };
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{}\" font-size=\"{:.2}\" font-weight=\"{}\"{}{} fill=\"{}\">{}</text>\n",
            lx,
            baseline,
            fsz,
            w0,
            style_attr,
            u0,
            f0,
            xml_escape(&line.text)
        ));
    }

    if line.underline {
        let uy = (baseline + 2) as f32 + 0.5;
        let uw = dpi.pt_to_px_round(line.width);
        svg.push_str(&format!(
            "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
            lx,
            uy,
            lx + uw,
            uy,
            fill
        ));
    }
}

fn emit_master_backdrop_ornaments(
    svg: &mut String,
    backdrop: &StampedMasterBackdrop,
    page: &PageScene,
    dpi: Dpi,
    ox: i32,
    oy: i32,
) {
    let pw = dpi.pt_to_px_round(page.width);
    let ph = dpi.pt_to_px_round(page.height);
    let inset = dpi.pt_to_px_round(backdrop.border_inset).max(4);
    let sw = dpi.pt_to_px_f32(backdrop.border_stroke).max(0.75);
    let col = &backdrop.border_color_hex;

    match backdrop.border_ornament {
        MasterBorderOrnament::None => {}
        MasterBorderOrnament::SingleHairline => {
            svg.push_str(&format!(
                "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\"/>\n",
                ox + inset,
                oy + inset,
                (pw - inset * 2).max(10),
                (ph - inset * 2).max(10),
                col,
                sw
            ));
        }
        MasterBorderOrnament::DoubleFrame => {
            svg.push_str(&format!(
                "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\"/>\n",
                ox + inset,
                oy + inset,
                (pw - inset * 2).max(10),
                (ph - inset * 2).max(10),
                col,
                sw
            ));
            let inner_in = inset + 4;
            svg.push_str(&format!(
                "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"0.75\"/>\n",
                ox + inner_in,
                oy + inner_in,
                (pw - inner_in * 2).max(6),
                (ph - inner_in * 2).max(6),
                col
            ));
        }
        MasterBorderOrnament::CornerCropMarks => {
            let arm = 12i32;
            let x0 = ox + inset;
            let y0 = oy + inset;
            let x1 = ox + pw - inset;
            let y1 = oy + ph - inset;
            for (cx, cy, dx, dy) in [
                (x0, y0, arm, arm),
                (x1, y0, -arm, arm),
                (x0, y1, arm, -arm),
                (x1, y1, -arm, -arm),
            ] {
                svg.push_str(&format!(
                    "  <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
                    cx,
                    cy,
                    cx + dx,
                    cy,
                    col
                ));
                svg.push_str(&format!(
                    "  <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
                    cx,
                    cy,
                    cx,
                    cy + dy,
                    col
                ));
            }
        }
        MasterBorderOrnament::AcademicHeaderFooterRules => {
            let lx = ox + dpi.pt_to_px_round(page.left_margin);
            let rx = ox + pw - dpi.pt_to_px_round(page.right_margin);
            let hy = (oy + dpi.pt_to_px_round(page.header_y) + 8) as f32 + 0.5;
            let fy = (oy + dpi.pt_to_px_round(page.footer_y) - 14) as f32 + 0.5;
            svg.push_str(&format!(
                "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
                lx, hy, rx, hy, col
            ));
            svg.push_str(&format!(
                "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
                lx, fy, rx, fy, col
            ));
        }
    }

    if let Some(wm) = &backdrop.watermark_text {
        let cx = ox + pw / 2;
        let cy = oy + ph / 2;
        let fsz = dpi.pt_to_px_f32(backdrop.watermark_font_size);
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" dominant-baseline=\"central\" font-size=\"{:.1}\" font-weight=\"700\" fill=\"{}\" fill-opacity=\"{:.2}\" transform=\"rotate({:.1} {} {})\">{}</text>\n",
            cx,
            cy,
            fsz,
            backdrop.watermark_color_hex,
            backdrop.watermark_opacity,
            backdrop.watermark_angle_deg,
            cx,
            cy,
            xml_escape(wm)
        ));
    }
}

fn emit_toc_leader(
    svg: &mut String,
    kind: TocLeaderKind,
    x0_px: i32,
    x1_px: i32,
    baseline_px: i32,
    font_px: f32,
    color_hex: &str,
) {
    if kind == TocLeaderKind::None || x1_px <= x0_px + 6 {
        return;
    }
    match kind {
        TocLeaderKind::SolidRule => {
            let y = (baseline_px - 2) as f32 + 0.5;
            svg.push_str(&format!(
                "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
                x0_px, y, x1_px, y, color_hex
            ));
        }
        TocLeaderKind::Dashes => {
            let y = (baseline_px - 3) as f32 + 0.5;
            svg.push_str(&format!(
                "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"1\" stroke-dasharray=\"4 3\"/>\n",
                x0_px, y, x1_px, y, color_hex
            ));
        }
        TocLeaderKind::Dots | TocLeaderKind::MidDots => {
            let y = if kind == TocLeaderKind::MidDots {
                (baseline_px - ((font_px * 0.28) as i32)) as f32 + 0.5
            } else {
                (baseline_px - 1) as f32 + 0.5
            };
            svg.push_str(&format!(
                "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"1.4\" stroke-linecap=\"round\" stroke-dasharray=\"1 5\"/>\n",
                x0_px, y, x1_px, y, color_hex
            ));
        }
        TocLeaderKind::None => {}
    }
}

fn emit_page_body(
    svg: &mut String,
    page: &PageScene,
    dpi: Dpi,
    ox: i32,
    oy: i32,
    drawable_body_fragment: &str,
) {
    svg.push_str(&format!("  <g id=\"pgx2-page-{}\">\n", page.page_number));

    let pw = dpi.pt_to_px_round(page.width);
    let left_px = ox + dpi.pt_to_px_round(page.left_margin);
    let right_px = ox + pw - dpi.pt_to_px_round(page.right_margin);

    if let Some(mi) = &page.master_info {
        if !mi.backdrop.is_empty() {
            emit_master_backdrop_ornaments(svg, &mi.backdrop, page, dpi, ox, oy);
        }
        if let Some(hb) = &mi.header_band {
            for hl in &hb.lines {
                emit_positioned_line(svg, page, hl, dpi, ox, oy);
            }
            if let Some(ry) = hb.rule_y {
                let rule_px = (oy + dpi.pt_to_px_round(ry)) as f32 + 0.5;
                let sw = dpi.pt_to_px_f32(hb.rule_thickness).max(0.75);
                svg.push_str(&format!(
                    "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>\n",
                    left_px, rule_px, right_px, rule_px, hb.rule_color_hex, sw
                ));
            }
        }
    } else if !page.header_resolved.is_empty() {
        let hy = oy + dpi.pt_to_px_round(page.header_y);
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{}\" font-size=\"{:.1}\" fill=\"#656d76\">{}</text>\n",
            left_px,
            hy,
            (9.0 * (dpi.ppi() as f32)) / 72.0,
            xml_escape(&page.header_resolved)
        ));
        let rule_y = (hy + 6) as f32 + 0.5;
        svg.push_str(&format!(
            "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"#d8dee4\" stroke-width=\"1\"/>\n",
            left_px, rule_y, right_px, rule_y
        ));
    }

    for prim in &page.primitives {
        match prim {
            PagePrimitive::CalloutBox {
                x,
                y,
                width,
                height,
            } => {
                let bx = ox + dpi.pt_to_px_round(*x);
                let by = oy + dpi.pt_to_px_round(*y);
                let bw = dpi.pt_to_px_round(*width);
                let bh = dpi.pt_to_px_round(*height);
                svg.push_str(&format!(
                    "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"4\" fill=\"#f4f7fb\" stroke=\"#d8e2ef\" stroke-width=\"1\"/>\n",
                    bx, by, bw, bh
                ));
                svg.push_str(&format!(
                    "  <rect x=\"{}\" y=\"{}\" width=\"4\" height=\"{}\" rx=\"2\" fill=\"#1e3a5f\"/>\n",
                    bx, by, bh
                ));
            }
            PagePrimitive::ColumnRule { x, y_top, y_bottom } => {
                let rx = (ox + dpi.pt_to_px_round(*x)) as f32 + 0.5;
                let ry1 = oy + dpi.pt_to_px_round(*y_top);
                let ry2 = oy + dpi.pt_to_px_round(*y_bottom);
                if ry2 > ry1 {
                    svg.push_str(&format!(
                        "  <line x1=\"{:.1}\" y1=\"{}\" x2=\"{:.1}\" y2=\"{}\" stroke=\"#cbd5e1\" stroke-width=\"1\"/>\n",
                        rx, ry1, rx, ry2
                    ));
                }
            }
            PagePrimitive::TableSlice {
                x,
                y,
                col_widths,
                rows,
            } => {
                let tx = ox + dpi.pt_to_px_round(*x);
                let mut cur_ry = oy + dpi.pt_to_px_round(*y);
                let col_px: Vec<i32> = col_widths.iter().map(|w| dpi.pt_to_px_round(*w)).collect();

                for r in rows {
                    let rh = dpi.pt_to_px_round(r.height);
                    let mut cur_cx = tx;
                    for (ci, cell) in r.cells.iter().enumerate() {
                        let cw = col_px.get(ci).copied().unwrap_or(100);
                        let bg = if cell.is_header {
                            "#1e3a5f"
                        } else if cell.shaded {
                            "#f4f7fb"
                        } else {
                            "#ffffff"
                        };
                        svg.push_str(&format!(
                            "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" fill=\"{}\" stroke=\"#cbd5e1\" stroke-width=\"1\"/>\n",
                            cur_cx, cur_ry, cw, rh, bg
                        ));
                        let fg = if cell.is_header { "#ffffff" } else { "#1f2328" };
                        let weight = if cell.bold || cell.is_header {
                            "700"
                        } else {
                            "400"
                        };
                        let fsz = (10.0 * (dpi.ppi() as f32)) / 72.0;
                        let text_y = cur_ry + ((rh + (fsz as i32)) / 2) - 1;
                        let (tx_pos, anchor) = match cell.align {
                            CellAlign::Right => (cur_cx + cw - 10, "end"),
                            CellAlign::Center => (cur_cx + cw / 2, "middle"),
                            CellAlign::Auto => (cur_cx + 10, "start"),
                        };
                        svg.push_str(&format!(
                            "  <text x=\"{}\" y=\"{}\" text-anchor=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>\n",
                            tx_pos,
                            text_y,
                            anchor,
                            fsz,
                            weight,
                            fg,
                            xml_escape(&cell.display)
                        ));
                        cur_cx += cw;
                    }
                    cur_ry += rh;
                }
            }
            PagePrimitive::ImageBox {
                x,
                y,
                width,
                height,
                label,
                data_uri,
            } => {
                let ix = ox + dpi.pt_to_px_round(*x);
                let iy = oy + dpi.pt_to_px_round(*y);
                let iw = dpi.pt_to_px_round(*width).max(1);
                let ih = dpi.pt_to_px_round(*height).max(1);
                if let Some(uri) = data_uri {
                    svg.push_str(&format!(
                        "  <image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"xMidYMid meet\" href=\"{}\"/>\n",
                        ix, iy, iw, ih, uri
                    ));
                } else {
                    svg.push_str(&format!(
                        "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" rx=\"4\" fill=\"#eef2f7\" stroke=\"#94a3b8\" stroke-width=\"1\"/>\n",
                        ix, iy, iw, ih
                    ));
                    let fsz = (9.5 * (dpi.ppi() as f32)) / 72.0;
                    svg.push_str(&format!(
                        "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"{:.1}\" font-weight=\"600\" fill=\"#334155\">[Media: {}]</text>\n",
                        ix + iw / 2,
                        iy + ih / 2 + 4,
                        fsz,
                        xml_escape(label)
                    ));
                }
            }
            PagePrimitive::FootnoteSeparator { x, y, width } => {
                let sx = ox + dpi.pt_to_px_round(*x);
                let sy = (oy + dpi.pt_to_px_round(*y)) as f32 + 0.5;
                let sw = dpi.pt_to_px_round(*width);
                svg.push_str(&format!(
                    "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"#64748b\" stroke-width=\"1\"/>\n",
                    sx,
                    sy,
                    sx + sw,
                    sy
                ));
            }
            PagePrimitive::HorizontalRule {
                x,
                y,
                width,
                thickness,
                color_hex,
            } => {
                let sx = ox + dpi.pt_to_px_round(*x);
                let sy = (oy + dpi.pt_to_px_round(*y)) as f32 + 0.5;
                let sw = dpi.pt_to_px_round(*width);
                let st = (thickness.to_f32() * (dpi.ppi() as f32 / 72.0)).max(0.75);
                svg.push_str(&format!(
                    "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>\n",
                    sx,
                    sy,
                    sx + sw,
                    sy,
                    color_hex,
                    st
                ));
            }
            PagePrimitive::VerticalTextFlow {
                text,
                font_size,
                top_margin,
                bottom_margin,
                mode,
            } => {
                if let Some(face) = &page.shaping_face {
                    let frag = render_vertical_body_page_svg_fragment(
                        text,
                        face,
                        *font_size,
                        page.width,
                        page.height,
                        page.left_margin,
                        page.right_margin,
                        *top_margin,
                        *bottom_margin,
                        *mode,
                        dpi,
                        ox,
                        oy,
                        page.glyph_render_mode,
                    );
                    svg.push_str(&frag);
                }
            }
            PagePrimitive::TocBlockSlice(toc_slice) => {
                if let Some(hl) = &toc_slice.heading_line {
                    emit_positioned_line(svg, page, hl, dpi, ox, oy);
                }
                for ent in &toc_slice.entries {
                    if ent.include_hyperlink {
                        svg.push_str(&format!(
                            "  <a href=\"#pgx2-page-{}\">\n",
                            ent.target_page_index + 1
                        ));
                    }
                    emit_positioned_line(svg, page, &ent.title_line, dpi, ox, oy);
                    emit_toc_leader(
                        svg,
                        ent.leader_kind,
                        ox + dpi.pt_to_px_round(ent.leader_x0),
                        ox + dpi.pt_to_px_round(ent.leader_x1),
                        oy + dpi.pt_to_px_round(ent.leader_baseline_y),
                        dpi.pt_to_px_f32(ent.leader_font_size),
                        &ent.leader_color_hex,
                    );
                    if let Some(nl) = &ent.number_line {
                        emit_positioned_line(svg, page, nl, dpi, ox, oy);
                    }
                    if ent.include_hyperlink {
                        svg.push_str("  </a>\n");
                    }
                }
            }
            PagePrimitive::VectorChartBox {
                x, y, svg_group_pt, ..
            } => {
                let fx = (ox as f32) + dpi.pt_to_px_f32(*x);
                let fy = (oy as f32) + dpi.pt_to_px_f32(*y);
                let sc = (dpi.ppi() as f32) / 72.0;
                svg.push_str(&format!(
                    "  <g transform=\"translate({:.2} {:.2}) scale({:.4})\">\n",
                    fx, fy, sc
                ));
                svg.push_str(svg_group_pt);
                svg.push_str("  </g>\n");
            }
            PagePrimitive::EquationBox {
                x, y, svg_group_pt, ..
            } => {
                let fx = (ox as f32) + dpi.pt_to_px_f32(*x);
                let fy = (oy as f32) + dpi.pt_to_px_f32(*y);
                let sc = (dpi.ppi() as f32) / 72.0;
                svg.push_str(&format!(
                    "  <g transform=\"translate({:.2} {:.2}) scale({:.4})\">\n",
                    fx, fy, sc
                ));
                svg.push_str(svg_group_pt);
                svg.push_str("  </g>\n");
            }
            PagePrimitive::FloatingShapeBox { .. } | PagePrimitive::LinkedTextFrameBox(_) => {}
        }
    }

    for line in &page.lines {
        emit_positioned_line(svg, page, line, dpi, ox, oy);
    }

    for prim in &page.primitives {
        match prim {
            PagePrimitive::FloatingShapeBox {
                x,
                y,
                width,
                height,
                corner_radius,
                fill_hex,
                stroke_hex,
                stroke_width,
                has_shadow,
                lines,
                ..
            } => {
                let fx = ox + dpi.pt_to_px_round(*x);
                let fy = oy + dpi.pt_to_px_round(*y);
                let fw = dpi.pt_to_px_round(*width).max(4);
                let fh = dpi.pt_to_px_round(*height).max(4);
                let rx = dpi.pt_to_px_round(*corner_radius).max(0);
                let fill_attr = fill_hex.as_deref().unwrap_or("none");
                let stroke_attr = stroke_hex.as_deref().unwrap_or("none");
                let sw_px = dpi.pt_to_px_f32(*stroke_width).max(1.0);
                let shadow_attr = if *has_shadow {
                    " filter=\"url(#float-shadow)\""
                } else {
                    ""
                };
                svg.push_str(&format!(
                    "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{:.2}\"{}/>\n",
                    fx, fy, fw, fh, rx, fill_attr, stroke_attr, sw_px, shadow_attr
                ));
                for fline in lines {
                    emit_positioned_line(svg, page, fline, dpi, ox, oy);
                }
            }
            PagePrimitive::LinkedTextFrameBox(lf) => {
                let fx = ox + dpi.pt_to_px_round(lf.x);
                let fy = oy + dpi.pt_to_px_round(lf.y);
                let fw = dpi.pt_to_px_round(lf.width).max(4);
                let fh = dpi.pt_to_px_round(lf.height).max(4);
                let rx = dpi.pt_to_px_round(lf.corner_radius).max(0);
                let fill_attr = lf.fill_hex.as_deref().unwrap_or("none");
                let stroke_attr = lf.stroke_hex.as_deref().unwrap_or("none");
                let sw_px = dpi.pt_to_px_f32(lf.stroke_width).max(0.75);
                svg.push_str(&format!(
                    "  <rect x=\"{}.5\" y=\"{}.5\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>\n",
                    fx, fy, fw, fh, rx, fill_attr, stroke_attr, sw_px
                ));
                for &(cx, cy1, cy2) in &lf.column_rules {
                    let rx_col = (ox + dpi.pt_to_px_round(cx)) as f32 + 0.5;
                    let ry1 = oy + dpi.pt_to_px_round(cy1);
                    let ry2 = oy + dpi.pt_to_px_round(cy2);
                    if ry2 > ry1 {
                        svg.push_str(&format!(
                            "  <line x1=\"{:.1}\" y1=\"{}\" x2=\"{:.1}\" y2=\"{}\" stroke=\"#cbd5e1\" stroke-width=\"1\"/>\n",
                            rx_col, ry1, rx_col, ry2
                        ));
                    }
                }
                for fline in &lf.lines {
                    emit_positioned_line(svg, page, fline, dpi, ox, oy);
                }
                svg.push_str(&format!(
                    "  <circle cx=\"{}\" cy=\"{}\" r=\"5\" fill=\"{}\"/>\n",
                    fx + 10,
                    fy,
                    lf.badge_hex
                ));
                svg.push_str(&format!(
                    "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"7\" font-weight=\"700\" fill=\"#ffffff\">{}</text>\n",
                    fx + 10,
                    fy + 2,
                    lf.order_in_thread + 1
                ));
                if lf.is_overflowing {
                    let px = fx + fw;
                    let py = fy + fh - 12;
                    svg.push_str(&format!(
                        "  <rect x=\"{}\" y=\"{}\" width=\"10\" height=\"10\" rx=\"2\" fill=\"#ffffff\" stroke=\"#dc2626\" stroke-width=\"1.2\"/>\n",
                        px - 5,
                        py - 5
                    ));
                    svg.push_str(&format!(
                        "  <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#dc2626\" stroke-width=\"1.2\"/>\n",
                        px - 3,
                        py,
                        px + 3,
                        py
                    ));
                    svg.push_str(&format!(
                        "  <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#dc2626\" stroke-width=\"1.2\"/>\n",
                        px,
                        py - 3,
                        px,
                        py + 3
                    ));
                }
            }
            _ => {}
        }
    }

    if !drawable_body_fragment.is_empty() {
        if ox != 0 || oy != 0 {
            svg.push_str(&format!("  <g transform=\"translate({} {})\">\n", ox, oy));
            svg.push_str(drawable_body_fragment);
            svg.push_str("  </g>\n");
        } else {
            svg.push_str(drawable_body_fragment);
        }
    }

    if let Some(mi) = &page.master_info {
        if let Some(fb) = &mi.footer_band {
            if let Some(ry) = fb.rule_y {
                let rule_px = (oy + dpi.pt_to_px_round(ry)) as f32 + 0.5;
                let sw = dpi.pt_to_px_f32(fb.rule_thickness).max(0.75);
                svg.push_str(&format!(
                    "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>\n",
                    left_px, rule_px, right_px, rule_px, fb.rule_color_hex, sw
                ));
            }
            for fl in &fb.lines {
                emit_positioned_line(svg, page, fl, dpi, ox, oy);
            }
        }
    } else if !page.footer_resolved.is_empty() {
        let fy = oy + dpi.pt_to_px_round(page.footer_y);
        let rule_y = (fy - 14) as f32 + 0.5;
        svg.push_str(&format!(
            "  <line x1=\"{}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" stroke=\"#d8dee4\" stroke-width=\"1\"/>\n",
            left_px, rule_y, right_px, rule_y
        ));
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{}\" text-anchor=\"end\" font-size=\"{:.1}\" fill=\"#656d76\">{}</text>\n",
            right_px,
            fy,
            (9.0 * (dpi.ppi() as f32)) / 72.0,
            xml_escape(&page.footer_resolved)
        ));
    }

    svg.push_str("  </g>\n");
}
