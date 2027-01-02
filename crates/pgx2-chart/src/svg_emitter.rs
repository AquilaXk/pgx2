#![forbid(unsafe_code)]

use crate::geometry::{ChartLayoutPlan, PointMarkerPrimitive};
use crate::model::{ChartKind, MarkerSymbol};
use crate::style_overrides::{
    AxisTickMarkLocation, ChartLinearGradient, ChartStrokeStyle, StyledChartLayoutPlan,
};
use pgx2_table::snap_pt_to_ppi;
use std::fmt::Write as _;

pub fn rgba_to_hex_and_alpha(rgba: u32) -> (String, f32) {
    let r = ((rgba >> 24) & 0xFF) as u8;
    let g = ((rgba >> 16) & 0xFF) as u8;
    let b = ((rgba >> 8) & 0xFF) as u8;
    let a = (rgba & 0xFF) as f32 / 255.0;
    (format!("#{:02X}{:02X}{:02X}", r, g, b), a)
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[inline]
fn snap_hairline_pt(pt: f32, ppi: u32) -> f32 {
    let scale = (ppi.max(36) as f32) / 72.0;
    (((pt * scale).floor()) + 0.5) / scale
}

pub fn render_chart_standalone_svg(plan: &ChartLayoutPlan, ppi: u32) -> String {
    let eff_ppi = ppi.max(36);
    let scale = (eff_ppi as f32) / 72.0;
    let px_w = (plan.width_pt * scale).round() as u32;
    let px_h = (plan.height_pt * scale).round() as u32;
    let mut svg = String::with_capacity(8192);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {:.2} {:.2}\" data-dpi=\"{}\" data-chart-kind=\"{}\" data-digest=\"0x{:016X}\">",
        px_w,
        px_h,
        plan.width_pt,
        plan.height_pt,
        eff_ppi,
        plan.kind.canonical_name(),
        plan.digest.0
    );
    svg.push_str(&render_chart_group_svg(plan, 0.0, 0.0, eff_ppi));
    svg.push_str("</svg>\n");
    svg
}

pub fn render_chart_group_svg(
    plan: &ChartLayoutPlan,
    origin_x_pt: f32,
    origin_y_pt: f32,
    ppi: u32,
) -> String {
    let eff_ppi = ppi.max(36);
    let ox = snap_pt_to_ppi(origin_x_pt, eff_ppi);
    let oy = snap_pt_to_ppi(origin_y_pt, eff_ppi);
    let mut g = String::with_capacity(8192);
    let _ = writeln!(
        g,
        "  <g class=\"pgx2-chart\" data-kind=\"{}\" transform=\"translate({:.2},{:.2})\">",
        plan.kind.canonical_name(),
        ox,
        oy
    );
    let _ = writeln!(
        g,
        "    <rect x=\"0\" y=\"0\" width=\"{:.2}\" height=\"{:.2}\" rx=\"4\" fill=\"#FFFFFF\" stroke=\"#E2E8F0\" stroke-width=\"0.75\"/>",
        plan.width_pt, plan.height_pt
    );

    if !plan.title.is_empty() {
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"17.0\" text-anchor=\"middle\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"11.5\" font-weight=\"600\" fill=\"#0F172A\">{}</text>",
            plan.width_pt * 0.5,
            escape_xml(&plan.title)
        );
    }
    if !plan.subtitle.is_empty() {
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"30.0\" text-anchor=\"middle\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.8\" fill=\"#64748B\">{}</text>",
            plan.width_pt * 0.5,
            escape_xml(&plan.subtitle)
        );
    }

    let is_radial = plan.kind.is_circular() || plan.kind.is_polar_radar();
    if !is_radial {
        let px0 = snap_hairline_pt(plan.plot_box.x, eff_ppi);
        let py0 = snap_hairline_pt(plan.plot_box.y, eff_ppi);
        let px1 = snap_hairline_pt(plan.plot_box.x + plan.plot_box.w, eff_ppi);
        let py1 = snap_hairline_pt(plan.plot_box.y + plan.plot_box.h, eff_ppi);

        let is_horiz_bar = matches!(plan.kind, ChartKind::BarHorizontal | ChartKind::BarStacked);
        if is_horiz_bar {
            for xt in &plan.x_ticks {
                let gx = snap_hairline_pt(xt.pos_pt, eff_ppi);
                let stroke = if xt.is_zero_axis {
                    "#64748B"
                } else {
                    "#E2E8F0"
                };
                let _ = writeln!(
                    g,
                    "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"0.75\"/>",
                    gx, py0, gx, py1, stroke
                );
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.2\" fill=\"#475569\">{}</text>",
                    gx,
                    py1 + 12.0,
                    escape_xml(&xt.label)
                );
            }
            for yt in &plan.primary_y_ticks {
                let gy = snap_pt_to_ppi(yt.pos_pt, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"end\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.2\" fill=\"#334155\">{}</text>",
                    px0 - 6.0,
                    gy + 3.0,
                    escape_xml(&yt.label)
                );
            }
        } else {
            for yt in &plan.primary_y_ticks {
                let gy = snap_hairline_pt(yt.pos_pt, eff_ppi);
                let stroke = if yt.is_zero_axis {
                    "#64748B"
                } else {
                    "#E2E8F0"
                };
                let _ = writeln!(
                    g,
                    "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"0.75\"/>",
                    px0, gy, px1, gy, stroke
                );
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"end\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.2\" fill=\"#475569\">{}</text>",
                    px0 - 5.0,
                    gy + 3.0,
                    escape_xml(&yt.label)
                );
            }
            for syt in &plan.secondary_y_ticks {
                let gy = snap_hairline_pt(syt.pos_pt, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"start\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.2\" fill=\"#475569\">{}</text>",
                    px1 + 5.0,
                    gy + 3.0,
                    escape_xml(&syt.label)
                );
            }
            for xt in &plan.x_ticks {
                let gx = snap_pt_to_ppi(xt.pos_pt, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.2\" fill=\"#334155\">{}</text>",
                    gx,
                    py1 + 12.0,
                    escape_xml(&xt.label)
                );
            }
        }
        let _ = writeln!(
            g,
            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94A3B8\" stroke-width=\"0.9\"/>",
            px0, py1, px1, py1
        );
        let _ = writeln!(
            g,
            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94A3B8\" stroke-width=\"0.9\"/>",
            px0, py0, px0, py1
        );
        if !plan.secondary_y_ticks.is_empty() {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94A3B8\" stroke-width=\"0.9\"/>",
                px1, py0, px1, py1
            );
        }
    }

    if let Some(ref web) = plan.radar_web {
        for ring in &web.ring_polygons {
            if !ring.is_empty() {
                let mut pts_str = String::new();
                for (idx, &(rx, ry)) in ring.iter().enumerate() {
                    if idx > 0 {
                        pts_str.push(' ');
                    }
                    let _ = write!(pts_str, "{:.2},{:.2}", rx, ry);
                }
                let _ = writeln!(
                    g,
                    "    <polygon points=\"{}\" fill=\"none\" stroke=\"#CBD5E1\" stroke-width=\"0.75\"/>",
                    pts_str
                );
            }
        }
        for &((tx, ty), ref lbl) in &web.spokes {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#CBD5E1\" stroke-width=\"0.75\"/>",
                web.center.0, web.center.1, tx, ty
            );
            let dx = tx - web.center.0;
            let dy = ty - web.center.1;
            let lx = web.center.0 + dx * 1.14;
            let ly = web.center.1 + dy * 1.14 + 3.0;
            let _ = writeln!(
                g,
                "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.2\" fill=\"#334155\">{}</text>",
                lx,
                ly,
                escape_xml(lbl)
            );
        }
    }

    for bar in &plan.bars {
        let (hex, alpha) = rgba_to_hex_and_alpha(bar.color_rgba);
        let bx = snap_pt_to_ppi(bar.rect.x, eff_ppi);
        let by = snap_pt_to_ppi(bar.rect.y, eff_ppi);
        let bw = snap_pt_to_ppi(bar.rect.w, eff_ppi).max(0.75);
        let bh = snap_pt_to_ppi(bar.rect.h, eff_ppi).max(0.75);
        let _ = writeln!(
            g,
            "    <rect class=\"pgx2-chart-bar\" x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"1.2\" fill=\"{}\" fill-opacity=\"{:.2}\"/>",
            bx, by, bw, bh, hex, alpha
        );
    }

    for la in &plan.lines_and_areas {
        let (hex, alpha) = rgba_to_hex_and_alpha(la.color_rgba);
        if let Some(ref area_d) = la.area_fill_path_d {
            let fill_op = if plan.kind == ChartKind::Radar {
                0.22
            } else {
                0.26 * alpha
            };
            let _ = writeln!(
                g,
                "    <path class=\"pgx2-chart-area\" d=\"{}\" fill=\"{}\" fill-opacity=\"{:.2}\" stroke=\"none\"/>",
                area_d, hex, fill_op
            );
        }
        if !la.stroke_path_d.is_empty() && la.stroke_width_pt > 0.0 {
            let dash = if la.dashed {
                " stroke-dasharray=\"4 3\""
            } else {
                ""
            };
            let _ = writeln!(
                g,
                "    <path class=\"pgx2-chart-line\" d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}/>",
                la.stroke_path_d, hex, la.stroke_width_pt, dash
            );
        }
        for mk in &la.markers {
            emit_marker_svg(&mut g, mk);
        }
    }

    let show_pie_leaders = !plan.data_labels.is_empty();
    for wedge in &plan.pie_wedges {
        let (hex, alpha) = rgba_to_hex_and_alpha(wedge.color_rgba);
        let _ = writeln!(
            g,
            "    <path class=\"pgx2-chart-wedge\" d=\"{}\" fill=\"{}\" fill-opacity=\"{:.2}\" stroke=\"#FFFFFF\" stroke-width=\"1.2\"/>",
            wedge.path_d, hex, alpha
        );
        if show_pie_leaders {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94A3B8\" stroke-width=\"0.75\"/>",
                wedge.leader_start.0, wedge.leader_start.1, wedge.leader_elbow.0, wedge.leader_elbow.1
            );
        }
    }

    for wh in &plan.whiskers {
        let (hex, _) = rgba_to_hex_and_alpha(wh.color_rgba);
        let _ = writeln!(
            g,
            "    <line class=\"pgx2-chart-whisker\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"1.0\"/>",
            wh.x1, wh.y1, wh.x2, wh.y2, hex
        );
        if !wh.horizontal {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"1.0\"/>",
                wh.x1 - 3.0, wh.y1, wh.x1 + 3.0, wh.y1, hex
            );
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"1.0\"/>",
                wh.x2 - 3.0, wh.y2, wh.x2 + 3.0, wh.y2, hex
            );
        }
    }

    for (ti, (tr_line, badge)) in plan.trendlines.iter().enumerate() {
        let (hex, _) = rgba_to_hex_and_alpha(tr_line.color_rgba);
        let _ = writeln!(
            g,
            "    <path class=\"pgx2-chart-trendline\" d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-dasharray=\"5 3\"/>",
            tr_line.stroke_path_d, hex, tr_line.stroke_width_pt
        );
        if !badge.is_empty() {
            let bx = plan.plot_box.x + 8.0;
            let by = plan.plot_box.y + 12.0 + (ti as f32) * 12.0;
            let _ = writeln!(
                g,
                "    <text class=\"pgx2-chart-trend-eq\" x=\"{:.2}\" y=\"{:.2}\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"7.8\" fill=\"{}\">{}</text>",
                bx,
                by,
                hex,
                escape_xml(badge)
            );
        }
    }

    for lbl in &plan.data_labels {
        let (hex, _) = rgba_to_hex_and_alpha(lbl.color_rgba);
        let weight = if lbl.bold { "600" } else { "400" };
        let tx = lbl.box_rect.x + lbl.box_rect.w * 0.5;
        let ty = lbl.box_rect.y + lbl.box_rect.h - 3.0;
        let _ = writeln!(
            g,
            "    <text class=\"pgx2-chart-datalabel\" x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
            tx,
            ty,
            lbl.font_size_pt,
            weight,
            hex,
            escape_xml(&lbl.text)
        );
    }

    if !plan.x_axis_title.is_empty() {
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.8\" font-weight=\"500\" fill=\"#334155\">{}</text>",
            plan.plot_box.x + plan.plot_box.w * 0.5,
            plan.plot_box.y + plan.plot_box.h + 24.0,
            escape_xml(&plan.x_axis_title)
        );
    }
    if !plan.primary_y_title.is_empty() {
        let ty = plan.plot_box.y + plan.plot_box.h * 0.5;
        let _ = writeln!(
            g,
            "    <text x=\"12.0\" y=\"{:.2}\" text-anchor=\"middle\" transform=\"rotate(-90 12.0 {:.2})\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.8\" font-weight=\"500\" fill=\"#334155\">{}</text>",
            ty,
            ty,
            escape_xml(&plan.primary_y_title)
        );
    }
    if !plan.secondary_y_title.is_empty() {
        let tx = plan.width_pt - 10.0;
        let ty = plan.plot_box.y + plan.plot_box.h * 0.5;
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" transform=\"rotate(90 {:.2} {:.2})\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.8\" font-weight=\"500\" fill=\"#334155\">{}</text>",
            tx,
            ty,
            tx,
            ty,
            escape_xml(&plan.secondary_y_title)
        );
    }

    for leg in &plan.legend_items {
        let (hex, _) = rgba_to_hex_and_alpha(leg.color_rgba);
        let _ = writeln!(
            g,
            "    <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"2.0\" fill=\"{}\"/>",
            leg.swatch_rect.x, leg.swatch_rect.y, leg.swatch_rect.w, leg.swatch_rect.h, hex
        );
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"8.2\" fill=\"#334155\">{}</text>",
            leg.label_pos.0,
            leg.label_pos.1,
            escape_xml(&leg.text)
        );
    }

    g.push_str("  </g>\n");
    g
}

fn emit_marker_svg(out: &mut String, mk: &PointMarkerPrimitive) {
    let (hex, _) = rgba_to_hex_and_alpha(mk.color_rgba);
    let r = mk.radius_pt;
    match mk.symbol {
        MarkerSymbol::None => {}
        MarkerSymbol::Circle => {
            let _ = writeln!(
                out,
                "    <circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{:.2}\" fill=\"{}\" fill-opacity=\"{:.2}\" stroke=\"#FFFFFF\" stroke-width=\"0.8\"/>",
                mk.x, mk.y, r, hex, mk.fill_alpha
            );
        }
        MarkerSymbol::Square => {
            let _ = writeln!(
                out,
                "    <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\" fill-opacity=\"{:.2}\" stroke=\"#FFFFFF\" stroke-width=\"0.8\"/>",
                mk.x - r,
                mk.y - r,
                r * 2.0,
                r * 2.0,
                hex,
                mk.fill_alpha
            );
        }
        MarkerSymbol::Diamond => {
            let _ = writeln!(
                out,
                "    <polygon points=\"{:.2},{:.2} {:.2},{:.2} {:.2},{:.2} {:.2},{:.2}\" fill=\"{}\" fill-opacity=\"{:.2}\" stroke=\"#FFFFFF\" stroke-width=\"0.8\"/>",
                mk.x,
                mk.y - r * 1.2,
                mk.x + r * 1.2,
                mk.y,
                mk.x,
                mk.y + r * 1.2,
                mk.x - r * 1.2,
                mk.y,
                hex,
                mk.fill_alpha
            );
        }
        MarkerSymbol::TriangleUp => {
            let _ = writeln!(
                out,
                "    <polygon points=\"{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}\" fill=\"{}\" fill-opacity=\"{:.2}\" stroke=\"#FFFFFF\" stroke-width=\"0.8\"/>",
                mk.x,
                mk.y - r * 1.2,
                mk.x + r * 1.1,
                mk.y + r * 0.9,
                mk.x - r * 1.1,
                mk.y + r * 0.9,
                hex,
                mk.fill_alpha
            );
        }
        MarkerSymbol::Cross => {
            let _ = writeln!(
                out,
                "    <path d=\"M {:.2} {:.2} L {:.2} {:.2} M {:.2} {:.2} L {:.2} {:.2}\" stroke=\"{}\" stroke-width=\"1.4\" stroke-linecap=\"round\"/>",
                mk.x - r,
                mk.y - r,
                mk.x + r,
                mk.y + r,
                mk.x - r,
                mk.y + r,
                mk.x + r,
                mk.y - r,
                hex
            );
        }
    }
}

fn format_stroke_attrs(stroke: &ChartStrokeStyle) -> String {
    let (hex, alpha) = rgba_to_hex_and_alpha(stroke.color_rgba);
    let eff_op = (alpha * stroke.opacity).clamp(0.0, 1.0);
    let mut s = format!(
        "stroke=\"{}\" stroke-width=\"{:.2}\"",
        hex,
        stroke.width_pt.max(0.0)
    );
    if eff_op < 0.995 {
        let _ = write!(s, " stroke-opacity=\"{:.2}\"", eff_op);
    }
    if let Some(dash) = stroke.svg_dasharray() {
        let _ = write!(s, " stroke-dasharray=\"{}\"", dash);
    }
    s
}

fn emit_linear_gradient_defs(out: &mut String, styled: &StyledChartLayoutPlan) {
    let grads: Vec<(usize, &ChartLinearGradient)> = styled
        .overrides
        .series_overrides
        .iter()
        .filter_map(|so| {
            so.fill_gradient
                .as_ref()
                .filter(|g| g.stops.len() >= 2)
                .map(|g| (so.series_index, g))
        })
        .collect();
    if grads.is_empty() {
        return;
    }
    out.push_str("    <defs>\n");
    for (si, grad) in grads {
        let rad = (grad.angle_deg as f64).to_radians();
        let dx = (rad.cos() * 0.5) as f32;
        let dy = (rad.sin() * 0.5) as f32;
        let x1 = ((0.5 - dx) * 100.0).clamp(0.0, 100.0);
        let y1 = ((0.5 - dy) * 100.0).clamp(0.0, 100.0);
        let x2 = ((0.5 + dx) * 100.0).clamp(0.0, 100.0);
        let y2 = ((0.5 + dy) * 100.0).clamp(0.0, 100.0);
        let _ = writeln!(
            out,
            "      <linearGradient id=\"pgx2-chart-grad-{}\" x1=\"{:.1}%\" y1=\"{:.1}%\" x2=\"{:.1}%\" y2=\"{:.1}%\">",
            si, x1, y1, x2, y2
        );
        for stop in &grad.stops {
            let (hex, alpha) = rgba_to_hex_and_alpha(stop.color_rgba);
            let eff_op = (alpha * grad.opacity).clamp(0.0, 1.0);
            let _ = writeln!(
                out,
                "        <stop offset=\"{:.1}%\" stop-color=\"{}\" stop-opacity=\"{:.2}\"/>",
                (stop.fraction * 100.0).clamp(0.0, 100.0),
                hex,
                eff_op
            );
        }
        out.push_str("      </linearGradient>\n");
    }
    out.push_str("    </defs>\n");
}

fn series_gradient_style_attr(styled: &StyledChartLayoutPlan, series_idx: usize) -> String {
    let has_grad = styled
        .overrides
        .series_override(series_idx)
        .and_then(|so| so.fill_gradient.as_ref())
        .is_some_and(|g| g.stops.len() >= 2);
    if has_grad {
        format!(" style=\"fill:url(#pgx2-chart-grad-{})\"", series_idx)
    } else {
        String::new()
    }
}

fn tick_span_pair(axis_pos: f32, loc: AxisTickMarkLocation, flip_outward: bool) -> (f32, f32) {
    let out_dir = if flip_outward { 1.0 } else { -1.0 };
    match loc {
        AxisTickMarkLocation::Inside => (axis_pos, axis_pos - out_dir * 3.5),
        AxisTickMarkLocation::Centered => (axis_pos - 2.5, axis_pos + 2.5),
        AxisTickMarkLocation::Outside | AxisTickMarkLocation::None => {
            (axis_pos + out_dir * 3.5, axis_pos)
        }
    }
}

/// Renders a [`StyledChartLayoutPlan`] into a standalone SVG document.
pub fn render_styled_chart_standalone_svg(styled: &StyledChartLayoutPlan, ppi: u32) -> String {
    let eff_ppi = ppi.max(36);
    let scale = (eff_ppi as f32) / 72.0;
    let plan = &styled.base;
    let px_w = (plan.width_pt * scale).round() as u32;
    let px_h = (plan.height_pt * scale).round() as u32;
    let mut svg = String::with_capacity(10_240);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {:.2} {:.2}\" data-dpi=\"{}\" data-chart-kind=\"{}\" data-digest=\"0x{:016X}\" data-percent-100=\"{}\">",
        px_w,
        px_h,
        plan.width_pt,
        plan.height_pt,
        eff_ppi,
        plan.kind.canonical_name(),
        plan.digest.0,
        if styled.normalized_100_percent { "1" } else { "0" }
    );
    svg.push_str(&render_styled_chart_group_svg(styled, 0.0, 0.0, eff_ppi));
    svg.push_str("</svg>\n");
    svg
}

/// Renders a [`StyledChartLayoutPlan`] into an embeddable SVG `<g>` fragment with full style overrides.
pub fn render_styled_chart_group_svg(
    styled: &StyledChartLayoutPlan,
    origin_x_pt: f32,
    origin_y_pt: f32,
    ppi: u32,
) -> String {
    let plan = &styled.base;
    let ov = &styled.overrides;
    let eff_ppi = ppi.max(36);
    let ox = snap_pt_to_ppi(origin_x_pt, eff_ppi);
    let oy = snap_pt_to_ppi(origin_y_pt, eff_ppi);

    let font_family = escape_xml(
        ov.font_family
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Helvetica Neue, Apple SD Gothic Neo, sans-serif"),
    );
    let title_fs = ov.title_font_size_pt.unwrap_or(11.5);
    let subtitle_fs = ov.subtitle_font_size_pt.unwrap_or(8.8);
    let axis_fs = ov.axis_label_font_size_pt.unwrap_or(8.2);
    let legend_fs = ov.legend_font_size_pt.unwrap_or(8.2);
    let (title_hex, _) = rgba_to_hex_and_alpha(ov.title_color_rgba.unwrap_or(0x0F17_2AFF));

    let (bg_hex, bg_alpha) = rgba_to_hex_and_alpha(ov.background_fill_rgba.unwrap_or(0xFFFF_FFFF));
    let border_attrs = match &ov.border_stroke {
        Some(bs) => format_stroke_attrs(bs),
        None => "stroke=\"#E2E8F0\" stroke-width=\"0.75\"".to_string(),
    };

    let mut g = String::with_capacity(10_240);
    let _ = writeln!(
        g,
        "  <g class=\"pgx2-chart\" data-kind=\"{}\" transform=\"translate({:.2},{:.2})\">",
        plan.kind.canonical_name(),
        ox,
        oy
    );
    emit_linear_gradient_defs(&mut g, styled);
    let _ = writeln!(
        g,
        "    <rect class=\"pgx2-chart-bg\" x=\"0\" y=\"0\" width=\"{:.2}\" height=\"{:.2}\" rx=\"4\" fill=\"{}\" fill-opacity=\"{:.2}\" {}/>",
        plan.width_pt, plan.height_pt, bg_hex, bg_alpha, border_attrs
    );

    if let Some(pbg) = ov.plot_background_fill_rgba {
        let (phex, palpha) = rgba_to_hex_and_alpha(pbg);
        let _ = writeln!(
            g,
            "    <rect class=\"pgx2-chart-plot-bg\" x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\" fill-opacity=\"{:.2}\"/>",
            plan.plot_box.x, plan.plot_box.y, plan.plot_box.w, plan.plot_box.h, phex, palpha
        );
    }

    let is_native_tsch = ov
        .border_stroke
        .as_ref()
        .is_some_and(|st| st.width_pt == 0.0 && st.color_rgba == 0);
    let hide_gridlines = ov
        .gridline_stroke
        .as_ref()
        .is_some_and(|st| st.width_pt == 0.0 && st.color_rgba == 0);

    if !plan.title.is_empty() && styled.donut_center_title_pos.is_none() {
        let title_cx = if is_native_tsch {
            plan.plot_box.x + plan.plot_box.w * 0.5
        } else {
            plan.width_pt * 0.5
        };
        let title_weight = if is_native_tsch { "400" } else { "600" };
        let eff_title_fs = if is_native_tsch && ov.title_font_size_pt.is_none() {
            10.5
        } else {
            title_fs
        };
        if is_native_tsch && plan.kind.is_circular() && plan.title.chars().count() > 20 {
            let words: Vec<&str> = plan.title.split_whitespace().collect();
            let split_at = if words.len() >= 2 {
                let max_line_pt = plan.plot_box.w.max(80.0);
                let char_w_pt = eff_title_fs * 0.48;
                let mut acc_pt = 0.0f32;
                let mut best = words.len() - 1;
                for (idx, w) in words.iter().enumerate() {
                    let word_pt = (w.chars().count() as f32) * char_w_pt;
                    let add = if idx == 0 {
                        word_pt
                    } else {
                        char_w_pt * 0.6 + word_pt
                    };
                    if idx > 0 && acc_pt + add > max_line_pt {
                        best = idx;
                        break;
                    }
                    acc_pt += add;
                }
                best
            } else {
                0
            };
            if split_at > 0 && split_at < words.len() {
                let l1 = words[..split_at].join(" ");
                let l2 = words[split_at..].join(" ");
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"9.5\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
                    title_cx, font_family, eff_title_fs, title_weight, title_hex, escape_xml(&l1)
                );
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"23.8\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
                    title_cx, font_family, eff_title_fs, title_weight, title_hex, escape_xml(&l2)
                );
            } else {
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"11.0\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
                    title_cx, font_family, eff_title_fs, title_weight, title_hex, escape_xml(&plan.title)
                );
            }
        } else {
            let ty = if is_native_tsch { 9.3 } else { 17.0 };
            let _ = writeln!(
                g,
                "    <text x=\"{:.2}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
                title_cx,
                ty,
                font_family,
                eff_title_fs,
                title_weight,
                title_hex,
                escape_xml(&plan.title)
            );
        }
    }
    if !plan.subtitle.is_empty() {
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"30.0\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"#64748B\">{}</text>",
            plan.width_pt * 0.5,
            font_family,
            subtitle_fs,
            escape_xml(&plan.subtitle)
        );
    }

    let axis_stroke_attrs = match &ov.axis_stroke {
        Some(st) => format_stroke_attrs(st),
        None => "stroke=\"#94A3B8\" stroke-width=\"0.9\"".to_string(),
    };
    let grid_stroke_attrs = match &ov.gridline_stroke {
        Some(st) => format_stroke_attrs(st),
        None => "stroke=\"#E2E8F0\" stroke-width=\"0.75\"".to_string(),
    };
    let minor_grid_stroke_attrs = match &ov.minor_gridline_stroke {
        Some(st) => format_stroke_attrs(st),
        None => "stroke=\"#F1F5F9\" stroke-width=\"0.50\"".to_string(),
    };

    let is_radial = plan.kind.is_circular() || plan.kind.is_polar_radar();
    if !is_radial {
        let px0 = snap_hairline_pt(plan.plot_box.x, eff_ppi);
        let py0 = snap_hairline_pt(plan.plot_box.y, eff_ppi);
        let px1 = snap_hairline_pt(plan.plot_box.x + plan.plot_box.w, eff_ppi);
        let py1 = snap_hairline_pt(plan.plot_box.y + plan.plot_box.h, eff_ppi);

        let is_horiz_bar = matches!(plan.kind, ChartKind::BarHorizontal | ChartKind::BarStacked);
        if is_horiz_bar {
            for &mx in &styled.x_minor_ticks {
                let gx = snap_hairline_pt(mx, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <line class=\"pgx2-chart-minor-grid\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                    gx, py0, gx, py1, minor_grid_stroke_attrs
                );
            }
            for xt in &plan.x_ticks {
                let gx = snap_hairline_pt(xt.pos_pt, eff_ppi);
                let line_attrs = if xt.is_zero_axis {
                    "stroke=\"#64748B\" stroke-width=\"0.85\""
                } else {
                    &grid_stroke_attrs
                };
                let _ = writeln!(
                    g,
                    "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                    gx, py0, gx, py1, line_attrs
                );
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"#475569\">{}</text>",
                    gx,
                    py1 + 12.0,
                    font_family,
                    axis_fs,
                    escape_xml(&xt.label)
                );
            }
            for yt in &plan.primary_y_ticks {
                let gy = snap_pt_to_ppi(yt.pos_pt, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"end\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"#334155\">{}</text>",
                    px0 - 6.0,
                    gy + 3.0,
                    font_family,
                    axis_fs,
                    escape_xml(&yt.label)
                );
            }
        } else {
            let y_lbl_fill = if is_native_tsch { "#000000" } else { "#475569" };
            for &my in &styled.primary_y_minor_ticks {
                let gy = snap_hairline_pt(my, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <line class=\"pgx2-chart-minor-grid\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                    px0, gy, px1, gy, minor_grid_stroke_attrs
                );
            }
            for &mx in &styled.x_minor_ticks {
                let gx = snap_hairline_pt(mx, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <line class=\"pgx2-chart-minor-grid\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                    gx, py0, gx, py1, minor_grid_stroke_attrs
                );
            }
            if ov.show_x_major_grid == Some(true) {
                for xt in &plan.x_ticks {
                    let gx = snap_hairline_pt(xt.pos_pt, eff_ppi);
                    let _ = writeln!(
                        g,
                        "    <line class=\"pgx2-chart-x-grid\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                        gx, py0, gx, py1, grid_stroke_attrs
                    );
                }
            }
            let emit_y_ticks = ov.show_primary_y_major_ticks == Some(true)
                || (hide_gridlines && ov.show_primary_y_major_ticks != Some(false));
            for yt in &plan.primary_y_ticks {
                let gy = snap_hairline_pt(yt.pos_pt, eff_ppi);
                if hide_gridlines {
                    if yt.is_zero_axis {
                        let _ = writeln!(
                            g,
                            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#64748B\" stroke-width=\"0.85\"/>",
                            px0, gy, px1, gy
                        );
                    }
                } else {
                    let line_attrs = if yt.is_zero_axis {
                        "stroke=\"#64748B\" stroke-width=\"0.85\""
                    } else {
                        &grid_stroke_attrs
                    };
                    let _ = writeln!(
                        g,
                        "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                        px0, gy, px1, gy, line_attrs
                    );
                }
                if emit_y_ticks {
                    let (tx0, tx1) = tick_span_pair(px0, ov.primary_y_tick_location, false);
                    let _ = writeln!(
                        g,
                        "    <line class=\"pgx2-chart-ytick\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#64748B\" stroke-width=\"0.75\"/>",
                        tx0, gy, tx1, gy
                    );
                }
                let y_lbl_x = if is_native_tsch {
                    px0 - 14.5
                } else {
                    px0 - 6.0
                };
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"end\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"{}\">{}</text>",
                    y_lbl_x,
                    gy + 3.2,
                    font_family,
                    axis_fs,
                    y_lbl_fill,
                    escape_xml(&yt.label)
                );
            }
            for syt in &plan.secondary_y_ticks {
                let gy = snap_hairline_pt(syt.pos_pt, eff_ppi);
                if ov.show_secondary_y_major_ticks == Some(true) {
                    let (tx0, tx1) = tick_span_pair(px1, ov.secondary_y_tick_location, true);
                    let _ = writeln!(
                        g,
                        "    <line class=\"pgx2-chart-sec-ytick\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#64748B\" stroke-width=\"0.75\"/>",
                        tx0, gy, tx1, gy
                    );
                }
                let _ = writeln!(
                    g,
                    "    <text class=\"pgx2-chart-secondary-tick\" x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"start\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"{}\">{}</text>",
                    px1 + 5.0,
                    gy + 3.0,
                    font_family,
                    axis_fs,
                    y_lbl_fill,
                    escape_xml(&syt.label)
                );
            }
            let rot = styled.x_tick_angle_deg;
            let emit_x_ticks = ov.show_x_major_ticks == Some(true)
                || (is_native_tsch && hide_gridlines && ov.show_x_major_ticks != Some(false));
            if emit_x_ticks && !plan.x_ticks.is_empty() {
                let (ty0, ty1) = tick_span_pair(py1, ov.x_tick_location, true);
                let is_edge_aligned = matches!(
                    plan.kind,
                    ChartKind::Line | ChartKind::LineArea | ChartKind::AreaStacked
                );
                if is_edge_aligned {
                    for xt in &plan.x_ticks {
                        let tx = snap_hairline_pt(xt.pos_pt, eff_ppi);
                        let _ = writeln!(
                            g,
                            "    <line class=\"pgx2-chart-xtick\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#64748B\" stroke-width=\"0.75\"/>",
                            tx, ty0, tx, ty1
                        );
                    }
                } else {
                    let n_cats = plan.x_ticks.len();
                    let step = plan.plot_box.w / (n_cats as f32);
                    for ci in 0..=n_cats {
                        let tx = snap_hairline_pt(plan.plot_box.x + (ci as f32) * step, eff_ppi);
                        let _ = writeln!(
                            g,
                            "    <line class=\"pgx2-chart-xtick\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#64748B\" stroke-width=\"0.75\"/>",
                            tx, ty0, tx, ty1
                        );
                    }
                }
            }
            let x_lbl_fill = if is_native_tsch { "#000000" } else { "#334155" };
            for xt in &plan.x_ticks {
                let gx = snap_pt_to_ppi(xt.pos_pt, eff_ppi);
                let gy = py1 + if is_native_tsch { 16.0 } else { 12.0 };
                if rot.abs() > 0.5 {
                    let anchor = if rot < 0.0 { "end" } else { "start" };
                    let _ = writeln!(
                        g,
                        "    <text class=\"pgx2-chart-xtick-rotated\" x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"{}\" transform=\"rotate({:.1} {:.2} {:.2})\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"{}\">{}</text>",
                        gx,
                        gy,
                        anchor,
                        rot,
                        gx,
                        gy,
                        font_family,
                        axis_fs,
                        x_lbl_fill,
                        escape_xml(&xt.label)
                    );
                } else {
                    let _ = writeln!(
                        g,
                        "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"{}\">{}</text>",
                        gx,
                        gy,
                        font_family,
                        axis_fs,
                        x_lbl_fill,
                        escape_xml(&xt.label)
                    );
                }
            }
        }
        if ov.show_x_axis_line != Some(false) {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                px0, py1, px1, py1, axis_stroke_attrs
            );
        }
        if ov.show_primary_y_axis_line != Some(false) {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                px0, py0, px0, py1, axis_stroke_attrs
            );
        }
        if !plan.secondary_y_ticks.is_empty() {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                px1, py0, px1, py1, axis_stroke_attrs
            );
        }
    }

    if let Some(ref web) = plan.radar_web {
        for ring in &web.ring_polygons {
            if !ring.is_empty() {
                let mut pts_str = String::new();
                for (idx, &(rx, ry)) in ring.iter().enumerate() {
                    if idx > 0 {
                        pts_str.push(' ');
                    }
                    let _ = write!(pts_str, "{:.2},{:.2}", rx, ry);
                }
                let _ = writeln!(
                    g,
                    "    <polygon points=\"{}\" fill=\"none\" {}/>",
                    pts_str, grid_stroke_attrs
                );
            }
        }
        for &((tx, ty), ref lbl) in &web.spokes {
            let _ = writeln!(
                g,
                "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                web.center.0, web.center.1, tx, ty, grid_stroke_attrs
            );
            let dx = tx - web.center.0;
            let dy = ty - web.center.1;
            let lx = web.center.0 + dx * 1.14;
            let ly = web.center.1 + dy * 1.14 + 3.0;
            let _ = writeln!(
                g,
                "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"#334155\">{}</text>",
                lx,
                ly,
                font_family,
                axis_fs,
                escape_xml(lbl)
            );
        }
    }

    for (bi, bar) in plan.bars.iter().enumerate() {
        let (hex, alpha) = rgba_to_hex_and_alpha(bar.color_rgba);
        let bx = snap_pt_to_ppi(bar.rect.x, eff_ppi);
        let by = snap_pt_to_ppi(bar.rect.y, eff_ppi);
        let bw = snap_pt_to_ppi(bar.rect.w, eff_ppi).max(0.75);
        let bh = snap_pt_to_ppi(bar.rect.h, eff_ppi).max(0.75);
        let outline = styled
            .bar_strokes
            .get(bi)
            .and_then(|o| o.as_ref())
            .map(|st| format!(" {}", format_stroke_attrs(st)))
            .unwrap_or_default();
        let bar_rx = if is_native_tsch { "0" } else { "1.2" };
        let grad_style = series_gradient_style_attr(styled, bar.series_idx);
        let _ = writeln!(
            g,
            "    <rect class=\"pgx2-chart-bar\" x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{}\" fill=\"{}\" fill-opacity=\"{:.2}\"{}{}/>",
            bx, by, bw, bh, bar_rx, hex, alpha, grad_style, outline
        );
    }

    for (li, la) in plan.lines_and_areas.iter().enumerate() {
        let (hex, alpha) = rgba_to_hex_and_alpha(la.color_rgba);
        if let Some(ref area_d) = la.area_fill_path_d {
            let fill_op = if plan.kind == ChartKind::Radar {
                0.22
            } else if is_native_tsch
                && matches!(plan.kind, ChartKind::AreaStacked | ChartKind::LineArea)
            {
                alpha
            } else {
                0.26 * alpha
            };
            let grad_style = series_gradient_style_attr(styled, la.series_idx);
            let _ = writeln!(
                g,
                "    <path class=\"pgx2-chart-area\" d=\"{}\" fill=\"{}\" fill-opacity=\"{:.2}\"{} stroke=\"none\"/>",
                area_d, hex, fill_op, grad_style
            );
        }
        if !la.stroke_path_d.is_empty() && la.stroke_width_pt > 0.0 {
            let stroke_attrs = match styled.line_strokes.get(li).and_then(|o| o.as_ref()) {
                Some(st) => format_stroke_attrs(st),
                None => {
                    let dash = if la.dashed {
                        " stroke-dasharray=\"4 3\""
                    } else {
                        ""
                    };
                    format!(
                        "stroke=\"{}\" stroke-width=\"{:.2}\"{}",
                        hex, la.stroke_width_pt, dash
                    )
                }
            };
            let _ = writeln!(
                g,
                "    <path class=\"pgx2-chart-line\" d=\"{}\" fill=\"none\" {} stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                la.stroke_path_d, stroke_attrs
            );
        }
        for mk in &la.markers {
            emit_marker_svg(&mut g, mk);
        }
    }

    let show_pie_leaders = !plan.data_labels.is_empty();
    let pie_stroke = if is_native_tsch {
        "stroke=\"none\""
    } else {
        "stroke=\"#FFFFFF\" stroke-width=\"1.2\""
    };
    for (wi, wedge) in plan.pie_wedges.iter().enumerate() {
        let (hex, alpha) = rgba_to_hex_and_alpha(wedge.color_rgba);
        let grad_style = series_gradient_style_attr(styled, wedge.slice_idx);
        let _ = writeln!(
            g,
            "    <path class=\"pgx2-chart-wedge\" d=\"{}\" fill=\"{}\" fill-opacity=\"{:.2}\"{} {}/>",
            wedge.path_d, hex, alpha, grad_style, pie_stroke
        );
        let emit_leader = styled
            .pie_show_leaders
            .get(wi)
            .copied()
            .unwrap_or(show_pie_leaders);
        if emit_leader {
            let _ = writeln!(
                g,
                "    <line class=\"pgx2-chart-callout\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94A3B8\" stroke-width=\"0.75\"/>",
                wedge.leader_start.0, wedge.leader_start.1, wedge.leader_elbow.0, wedge.leader_elbow.1
            );
        }
    }
    if let Some((dcx, dcy)) = styled.donut_center_title_pos {
        let eff_title_fs = if is_native_tsch && ov.title_font_size_pt.is_none() {
            10.5
        } else {
            title_fs
        };
        let title_weight = if is_native_tsch { "400" } else { "600" };
        let _ = writeln!(
            g,
            "    <text class=\"pgx2-chart-donut-center-title\" x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
            dcx,
            dcy + eff_title_fs * 0.35,
            font_family,
            eff_title_fs,
            title_weight,
            title_hex,
            escape_xml(&plan.title)
        );
    }

    for rl in &styled.reference_lines {
        let attrs = format_stroke_attrs(&rl.stroke);
        let _ = writeln!(
            g,
            "    <line class=\"pgx2-chart-refline\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
            rl.x1, rl.y1, rl.x2, rl.y2, attrs
        );
        if !rl.label.is_empty() {
            let (lhex, _) = rgba_to_hex_and_alpha(rl.stroke.color_rgba);
            let _ = writeln!(
                g,
                "    <text class=\"pgx2-chart-refline-label\" x=\"{:.2}\" y=\"{:.2}\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"500\" fill=\"{}\">{}</text>",
                rl.label_x,
                rl.label_y,
                font_family,
                (axis_fs - 0.4).max(6.5),
                lhex,
                escape_xml(&rl.label)
            );
        }
    }

    for (wi, wh) in plan.whiskers.iter().enumerate() {
        let attrs = match styled.whisker_strokes.get(wi).and_then(|o| o.as_ref()) {
            Some(st) => format_stroke_attrs(st),
            None => {
                let (hex, _) = rgba_to_hex_and_alpha(wh.color_rgba);
                format!("stroke=\"{}\" stroke-width=\"1.0\"", hex)
            }
        };
        let _ = writeln!(
            g,
            "    <line class=\"pgx2-chart-whisker\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
            wh.x1, wh.y1, wh.x2, wh.y2, attrs
        );
        if wh.horizontal {
            let _ = writeln!(
                g,
                "    <line class=\"pgx2-chart-whisker-cap\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                wh.x1, wh.y1 - 3.0, wh.x1, wh.y1 + 3.0, attrs
            );
            let _ = writeln!(
                g,
                "    <line class=\"pgx2-chart-whisker-cap\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                wh.x2, wh.y2 - 3.0, wh.x2, wh.y2 + 3.0, attrs
            );
        } else {
            let _ = writeln!(
                g,
                "    <line class=\"pgx2-chart-whisker-cap\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                wh.x1 - 3.0, wh.y1, wh.x1 + 3.0, wh.y1, attrs
            );
            let _ = writeln!(
                g,
                "    <line class=\"pgx2-chart-whisker-cap\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                wh.x2 - 3.0, wh.y2, wh.x2 + 3.0, wh.y2, attrs
            );
        }
    }

    for (ti, (tr_line, badge)) in plan.trendlines.iter().enumerate() {
        let (hex, _) = rgba_to_hex_and_alpha(tr_line.color_rgba);
        let _ = writeln!(
            g,
            "    <path class=\"pgx2-chart-trendline\" d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-dasharray=\"5 3\"/>",
            tr_line.stroke_path_d, hex, tr_line.stroke_width_pt
        );
        if !badge.is_empty() {
            let bx = plan.plot_box.x + 8.0;
            let by = plan.plot_box.y + 12.0 + (ti as f32) * 12.0;
            let _ = writeln!(
                g,
                "    <text class=\"pgx2-chart-trend-eq\" x=\"{:.2}\" y=\"{:.2}\" font-family=\"{}\" font-size=\"7.8\" fill=\"{}\">{}</text>",
                bx,
                by,
                font_family,
                hex,
                escape_xml(badge)
            );
        }
    }

    for lbl in &plan.data_labels {
        let (hex, _) = rgba_to_hex_and_alpha(lbl.color_rgba);
        let weight = if lbl.bold { "600" } else { "400" };
        let tx = lbl.box_rect.x + lbl.box_rect.w * 0.5;
        let ty = lbl.box_rect.y + lbl.box_rect.h - 3.0;
        let _ = writeln!(
            g,
            "    <text class=\"pgx2-chart-datalabel\" x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
            tx,
            ty,
            font_family,
            lbl.font_size_pt,
            weight,
            hex,
            escape_xml(&lbl.text)
        );
    }

    let axis_title_weight = if is_native_tsch { "400" } else { "500" };
    let axis_title_fill = if is_native_tsch { "#000000" } else { "#334155" };
    let axis_title_fs = if is_native_tsch {
        axis_fs
    } else {
        axis_fs + 0.6
    };
    if !plan.x_axis_title.is_empty() {
        let title_y =
            (plan.plot_box.y + plan.plot_box.h + if is_native_tsch { 33.5 } else { 24.0 })
                .min(plan.height_pt - 4.0);
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
            plan.plot_box.x + plan.plot_box.w * 0.5,
            title_y,
            font_family,
            axis_title_fs,
            axis_title_weight,
            axis_title_fill,
            escape_xml(&plan.x_axis_title)
        );
    }
    if !plan.primary_y_title.is_empty() {
        let ty = plan.plot_box.y + plan.plot_box.h * 0.5;
        let tx = if is_native_tsch { 9.0 } else { 12.0 };
        let _ = writeln!(
            g,
            "    <text x=\"{:.1}\" y=\"{:.2}\" text-anchor=\"middle\" transform=\"rotate(-90 {:.1} {:.2})\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
            tx,
            ty,
            tx,
            ty,
            font_family,
            axis_title_fs,
            axis_title_weight,
            axis_title_fill,
            escape_xml(&plan.primary_y_title)
        );
    }
    if !plan.secondary_y_title.is_empty() {
        let tx = plan.width_pt - 10.0;
        let ty = plan.plot_box.y + plan.plot_box.h * 0.5;
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" transform=\"rotate(90 {:.2} {:.2})\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"500\" fill=\"#334155\">{}</text>",
            tx,
            ty,
            tx,
            ty,
            font_family,
            axis_fs + 0.6,
            escape_xml(&plan.secondary_y_title)
        );
    }

    if let Some(lbox) = styled.legend_box {
        if ov.legend_fill_rgba.is_some() || ov.legend_border_stroke.is_some() {
            let (lfill_hex, lfill_op) = match ov.legend_fill_rgba {
                Some(c) => rgba_to_hex_and_alpha(c),
                None => ("none".to_string(), 0.0),
            };
            let fill_attr = if ov.legend_fill_rgba.is_some() {
                format!("fill=\"{}\" fill-opacity=\"{:.2}\"", lfill_hex, lfill_op)
            } else {
                "fill=\"none\"".to_string()
            };
            let stroke_attr = match &ov.legend_border_stroke {
                Some(st) => format_stroke_attrs(st),
                None => "stroke=\"none\"".to_string(),
            };
            let _ = writeln!(
                g,
                "    <rect class=\"pgx2-chart-legend-bg\" x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"2\" {} {}/>",
                lbox.x, lbox.y, lbox.w, lbox.h, fill_attr, stroke_attr
            );
        }
    }

    for leg in &plan.legend_items {
        let (hex, alpha) = rgba_to_hex_and_alpha(leg.color_rgba);
        if alpha > 0.001 {
            if is_native_tsch && plan.kind.is_circular() {
                let cx = leg.swatch_rect.x + leg.swatch_rect.w * 0.5;
                let cy = leg.swatch_rect.y + leg.swatch_rect.h * 0.5;
                let r = leg.swatch_rect.w.min(leg.swatch_rect.h) * 0.5;
                let _ = writeln!(
                    g,
                    "    <circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{:.2}\" fill=\"{}\" fill-opacity=\"{:.2}\"/>",
                    cx, cy, r, hex, alpha
                );
            } else if is_native_tsch && plan.kind == ChartKind::Line {
                let ly = leg.swatch_rect.y + leg.swatch_rect.h * 0.55;
                let _ = writeln!(
                    g,
                    "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-opacity=\"{:.2}\" stroke-width=\"1.8\" stroke-linecap=\"round\"/>",
                    leg.swatch_rect.x,
                    ly,
                    leg.swatch_rect.x + leg.swatch_rect.w,
                    ly,
                    hex,
                    alpha
                );
            } else {
                let sw_rx = if is_native_tsch { "0" } else { "2.0" };
                let _ = writeln!(
                    g,
                    "    <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{}\" fill=\"{}\" fill-opacity=\"{:.2}\"/>",
                    leg.swatch_rect.x,
                    leg.swatch_rect.y,
                    leg.swatch_rect.w,
                    leg.swatch_rect.h,
                    sw_rx,
                    hex,
                    alpha
                );
            }
        }
        let leg_fill = if is_native_tsch { "#000000" } else { "#334155" };
        let _ = writeln!(
            g,
            "    <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"{}\" font-size=\"{:.1}\" fill=\"{}\">{}</text>",
            leg.label_pos.0,
            leg.label_pos.1,
            font_family,
            legend_fs,
            leg_fill,
            escape_xml(&leg.text)
        );
    }

    g.push_str("  </g>\n");
    g
}
