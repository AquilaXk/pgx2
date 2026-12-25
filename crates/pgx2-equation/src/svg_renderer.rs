#![forbid(unsafe_code)]

use crate::mathml::escape_mathml_text;
use crate::tex_box_layout::{EquationPrimitive, TypesetEquation};
use std::fmt::Write as _;

#[inline]
fn snap_pt(pt: f32, ppi: u32) -> f32 {
    let scale = (ppi.max(36) as f32) / 72.0;
    ((pt * scale).round()) / scale
}

#[inline]
fn snap_hairline(pt: f32, ppi: u32) -> f32 {
    let scale = (ppi.max(36) as f32) / 72.0;
    (((pt * scale).floor()) + 0.5) / scale
}

fn rgba_hex(rgba: u32) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        (rgba >> 24) & 0xFF,
        (rgba >> 16) & 0xFF,
        (rgba >> 8) & 0xFF
    )
}

/// Computes or performs `render_equation_standalone_svg` in `svg_renderer`.
pub fn render_equation_standalone_svg(
    eq: &TypesetEquation,
    raw_latex: Option<&str>,
    ppi: u32,
) -> String {
    let eff_ppi = ppi.max(36);
    let scale = (eff_ppi as f32) / 72.0;
    let px_w = (eq.width_pt * scale).ceil().max(1.0) as u32;
    let px_h = (eq.total_height_pt * scale).ceil().max(1.0) as u32;
    let mut svg = String::with_capacity(2048);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {:.2} {:.2}\" data-dpi=\"{}\" data-baseline-y=\"{:.2}\" data-baseline-shift=\"{:.2}\">",
        px_w,
        px_h,
        eq.width_pt,
        eq.total_height_pt,
        eff_ppi,
        eq.baseline_y_pt,
        eq.baseline_shift_pt
    );
    if let Some(tex) = raw_latex {
        let _ = writeln!(svg, "  <desc>{}</desc>", escape_mathml_text(tex));
    }
    svg.push_str(&render_equation_group_svg(eq, 0.0, 0.0, eff_ppi));
    svg.push_str("</svg>\n");
    svg
}

/// Computes or performs `render_equation_at_baseline_svg` in `svg_renderer`.
pub fn render_equation_at_baseline_svg(
    eq: &TypesetEquation,
    x_pt: f32,
    paragraph_baseline_y_pt: f32,
    ppi: u32,
) -> String {
    let top_y = paragraph_baseline_y_pt - eq.baseline_y_pt;
    render_equation_group_svg(eq, x_pt, top_y, ppi)
}

/// Computes or performs `render_equation_group_svg` in `svg_renderer`.
pub fn render_equation_group_svg(
    eq: &TypesetEquation,
    origin_x_pt: f32,
    origin_y_pt: f32,
    ppi: u32,
) -> String {
    let eff_ppi = ppi.max(36);
    let ox = snap_pt(origin_x_pt, eff_ppi);
    let oy = snap_pt(origin_y_pt, eff_ppi);
    let mut g = String::with_capacity(1536);
    let _ = writeln!(
        g,
        "  <g class=\"pgx2-equation\" data-display=\"{}\" transform=\"translate({:.2},{:.2})\">",
        eq.display_mode, ox, oy
    );

    for prim in &eq.primitives {
        match prim {
            EquationPrimitive::GlyphRun {
                x_pt,
                y_baseline_pt,
                text,
                font_size_pt,
                italic,
                bold,
                monospace,
                sans_serif,
                color_rgba,
            } => {
                let family = if *monospace {
                    "Menlo, Courier New, monospace"
                } else if *sans_serif {
                    "Helvetica Neue, Apple SD Gothic Neo, sans-serif"
                } else {
                    "STIX Two Math, Cambria Math, Times New Roman, Apple SD Gothic Neo, serif"
                };
                let style_attr = if *italic {
                    " font-style=\"italic\""
                } else {
                    ""
                };
                let weight_attr = if *bold { " font-weight=\"700\"" } else { "" };
                let _ = writeln!(
                    g,
                    "    <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"{}\" font-size=\"{:.2}\"{}{} fill=\"{}\">{}</text>",
                    snap_pt(*x_pt, eff_ppi),
                    snap_pt(*y_baseline_pt, eff_ppi),
                    family,
                    font_size_pt,
                    style_attr,
                    weight_attr,
                    rgba_hex(*color_rgba),
                    escape_mathml_text(text)
                );
            }
            EquationPrimitive::RuleLine {
                x_pt,
                y_pt,
                width_pt,
                thickness_pt,
                color_rgba,
            } => {
                let sy = snap_hairline(*y_pt, eff_ppi);
                let _ = writeln!(
                    g,
                    "    <line class=\"pgx2-eq-rule\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                    snap_pt(*x_pt, eff_ppi),
                    sy,
                    snap_pt(*x_pt + *width_pt, eff_ppi),
                    sy,
                    rgba_hex(*color_rgba),
                    thickness_pt.max(0.5)
                );
            }
            EquationPrimitive::VectorPath {
                x_offset_pt,
                y_offset_pt,
                path_d,
                stroke_width_pt,
                color_rgba,
            } => {
                let _ = writeln!(
                    g,
                    "    <path class=\"pgx2-eq-path\" transform=\"translate({:.2},{:.2})\" d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                    snap_pt(*x_offset_pt, eff_ppi),
                    snap_pt(*y_offset_pt, eff_ppi),
                    path_d,
                    rgba_hex(*color_rgba),
                    stroke_width_pt.max(0.55)
                );
            }
        }
    }

    g.push_str("  </g>\n");
    g
}
