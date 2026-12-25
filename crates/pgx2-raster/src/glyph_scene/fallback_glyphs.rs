#![forbid(unsafe_code)]

//! Deterministic vector fallback glyph and Hangul syllable path synthesis.

use crate::subpixel_edge::RasterPath2D;

/// Computes or performs `synthesize_fallback_glyph_paths_px` in `fallback_glyphs`.
pub fn synthesize_fallback_glyph_paths_px(
    ch: char,
    x_px: f32,
    baseline_px: f32,
    adv_px: f32,
    size_px: f32,
    italic: bool,
) -> (RasterPath2D, RasterPath2D) {
    let mut strokes = RasterPath2D::new();
    let mut oval_strokes = RasterPath2D::new();
    let mut fills = RasterPath2D::new();
    let cap_h = size_px * 0.72;
    let x_h = size_px * 0.50;
    let desc_h = size_px * 0.20;
    let pad_x = adv_px * 0.12;
    let w = (adv_px - 2.0 * pad_x).max(1.5);

    let map = |nx: f32, ny_up: f32| -> (f32, f32) {
        let shear = if italic { ny_up * 0.18 } else { 0.0 };
        (x_px + pad_x + nx * w + shear, baseline_px - ny_up)
    };
    let mut seg = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let (ax, ay) = map(x0, y0);
        let (bx, by) = map(x1, y1);
        strokes.move_to(ax, ay).line_to(bx, by);
    };
    let mut oval = |cx: f32, cy_up: f32, rx_n: f32, ry_px: f32| {
        let (px, py) = map(cx, cy_up);
        let o = RasterPath2D::ellipse_px(px, py, (rx_n * w).max(0.8), ry_px.max(0.8));
        oval_strokes.append(&o);
    };
    let mut dot = |cx: f32, cy_up: f32, r_px: f32| {
        let (px, py) = map(cx, cy_up);
        fills.append(&RasterPath2D::circle_px(px, py, r_px.max(0.75)));
    };

    let code = ch as u32;
    if (0xAC00..=0xD7A3).contains(&code) {
        let syl = code - 0xAC00;
        let cho = (syl / 588) as u8;
        let jung = ((syl % 588) / 28) as u8;
        let jong = (syl % 28) as u8;
        synthesize_hangul_syllable(&mut seg, &mut oval, cho, jung, jong, cap_h * 1.05);
        strokes.append(&oval_strokes);
        return (strokes, fills);
    }

    if (0x3131..=0x314E).contains(&code) {
        let idx = ((code - 0x3131) % 19) as u8;
        emit_hangul_choseong(
            &mut seg,
            &mut oval,
            idx,
            0.12,
            0.88,
            0.12 * cap_h,
            0.88 * cap_h,
        );
        strokes.append(&oval_strokes);
        return (strokes, fills);
    }
    if (0x314F..=0x3163).contains(&code) {
        let idx = ((code - 0x314F) % 21) as u8;
        emit_hangul_jungseong(&mut seg, idx, 0.12, 0.88, 0.10 * cap_h, 0.92 * cap_h);
        return (strokes, fills);
    }
    if (0x4E00..=0x9FFF).contains(&code) {
        let top = cap_h;
        seg(0.08, 0.08 * top, 0.92, 0.08 * top);
        seg(0.08, 0.92 * top, 0.92, 0.92 * top);
        seg(0.08, 0.08 * top, 0.08, 0.92 * top);
        seg(0.92, 0.08 * top, 0.92, 0.92 * top);
        if (code & 1) != 0 {
            seg(0.50, 0.08 * top, 0.50, 0.92 * top);
        }
        if (code & 2) != 0 {
            seg(0.16, 0.50 * top, 0.84, 0.50 * top);
        }
        if (code & 4) != 0 {
            seg(0.20, 0.22 * top, 0.80, 0.78 * top);
        }
        return (strokes, fills);
    }

    match ch {
        'A' => {
            seg(0.05, 0.0, 0.50, cap_h);
            seg(0.50, cap_h, 0.95, 0.0);
            seg(0.22, 0.34 * cap_h, 0.78, 0.34 * cap_h);
        }
        'B' => {
            seg(0.12, 0.0, 0.12, cap_h);
            seg(0.12, cap_h, 0.68, cap_h);
            seg(0.68, cap_h, 0.85, 0.76 * cap_h);
            seg(0.85, 0.76 * cap_h, 0.68, 0.52 * cap_h);
            seg(0.12, 0.52 * cap_h, 0.72, 0.52 * cap_h);
            seg(0.72, 0.52 * cap_h, 0.88, 0.26 * cap_h);
            seg(0.88, 0.26 * cap_h, 0.68, 0.0);
            seg(0.68, 0.0, 0.12, 0.0);
        }
        'C' => {
            seg(0.88, 0.82 * cap_h, 0.62, cap_h);
            seg(0.62, cap_h, 0.30, cap_h);
            seg(0.30, cap_h, 0.10, 0.72 * cap_h);
            seg(0.10, 0.72 * cap_h, 0.10, 0.28 * cap_h);
            seg(0.10, 0.28 * cap_h, 0.30, 0.0);
            seg(0.30, 0.0, 0.62, 0.0);
            seg(0.62, 0.0, 0.88, 0.18 * cap_h);
        }
        'D' => {
            seg(0.12, 0.0, 0.12, cap_h);
            seg(0.12, cap_h, 0.60, cap_h);
            seg(0.60, cap_h, 0.88, 0.72 * cap_h);
            seg(0.88, 0.72 * cap_h, 0.88, 0.28 * cap_h);
            seg(0.88, 0.28 * cap_h, 0.60, 0.0);
            seg(0.60, 0.0, 0.12, 0.0);
        }
        'E' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.86, cap_h);
            seg(0.14, 0.52 * cap_h, 0.74, 0.52 * cap_h);
            seg(0.14, 0.0, 0.86, 0.0);
        }
        'F' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.86, cap_h);
            seg(0.14, 0.52 * cap_h, 0.74, 0.52 * cap_h);
        }
        'G' => {
            seg(0.86, 0.82 * cap_h, 0.60, cap_h);
            seg(0.60, cap_h, 0.28, cap_h);
            seg(0.28, cap_h, 0.10, 0.72 * cap_h);
            seg(0.10, 0.72 * cap_h, 0.10, 0.28 * cap_h);
            seg(0.10, 0.28 * cap_h, 0.28, 0.0);
            seg(0.28, 0.0, 0.74, 0.0);
            seg(0.74, 0.0, 0.86, 0.45 * cap_h);
            seg(0.52, 0.45 * cap_h, 0.86, 0.45 * cap_h);
        }
        'H' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.86, 0.0, 0.86, cap_h);
            seg(0.14, 0.52 * cap_h, 0.86, 0.52 * cap_h);
        }
        'I' => {
            seg(0.24, cap_h, 0.76, cap_h);
            seg(0.50, 0.0, 0.50, cap_h);
            seg(0.24, 0.0, 0.76, 0.0);
        }
        'J' => {
            seg(0.74, cap_h, 0.74, 0.24 * cap_h);
            seg(0.74, 0.24 * cap_h, 0.50, 0.0);
            seg(0.50, 0.0, 0.26, 0.0);
            seg(0.26, 0.0, 0.12, 0.22 * cap_h);
        }
        'K' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.86, cap_h, 0.18, 0.48 * cap_h);
            seg(0.32, 0.56 * cap_h, 0.88, 0.0);
        }
        'L' => {
            seg(0.14, cap_h, 0.14, 0.0);
            seg(0.14, 0.0, 0.86, 0.0);
        }
        'M' => {
            seg(0.08, 0.0, 0.08, cap_h);
            seg(0.08, cap_h, 0.50, 0.28 * cap_h);
            seg(0.50, 0.28 * cap_h, 0.92, cap_h);
            seg(0.92, cap_h, 0.92, 0.0);
        }
        'N' => {
            seg(0.12, 0.0, 0.12, cap_h);
            seg(0.12, cap_h, 0.88, 0.0);
            seg(0.88, 0.0, 0.88, cap_h);
        }
        'O' | '0' => {
            oval(0.50, 0.50 * cap_h, 0.40, 0.50 * cap_h);
            if ch == '0' {
                seg(0.26, 0.20 * cap_h, 0.74, 0.80 * cap_h);
            }
        }
        'P' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.70, cap_h);
            seg(0.70, cap_h, 0.88, 0.76 * cap_h);
            seg(0.88, 0.76 * cap_h, 0.70, 0.50 * cap_h);
            seg(0.70, 0.50 * cap_h, 0.14, 0.50 * cap_h);
        }
        'Q' => {
            oval(0.50, 0.50 * cap_h, 0.40, 0.50 * cap_h);
            seg(0.58, 0.24 * cap_h, 0.92, -0.10 * cap_h);
        }
        'R' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.70, cap_h);
            seg(0.70, cap_h, 0.88, 0.76 * cap_h);
            seg(0.88, 0.76 * cap_h, 0.70, 0.50 * cap_h);
            seg(0.70, 0.50 * cap_h, 0.14, 0.50 * cap_h);
            seg(0.52, 0.50 * cap_h, 0.88, 0.0);
        }
        'S' => {
            seg(0.84, 0.84 * cap_h, 0.58, cap_h);
            seg(0.58, cap_h, 0.26, cap_h);
            seg(0.26, cap_h, 0.12, 0.76 * cap_h);
            seg(0.12, 0.76 * cap_h, 0.86, 0.30 * cap_h);
            seg(0.86, 0.30 * cap_h, 0.70, 0.0);
            seg(0.70, 0.0, 0.28, 0.0);
            seg(0.28, 0.0, 0.12, 0.18 * cap_h);
        }
        'T' => {
            seg(0.08, cap_h, 0.92, cap_h);
            seg(0.50, 0.0, 0.50, cap_h);
        }
        'U' => {
            seg(0.14, cap_h, 0.14, 0.26 * cap_h);
            seg(0.14, 0.26 * cap_h, 0.36, 0.0);
            seg(0.36, 0.0, 0.64, 0.0);
            seg(0.64, 0.0, 0.86, 0.26 * cap_h);
            seg(0.86, 0.26 * cap_h, 0.86, cap_h);
        }
        'V' => {
            seg(0.08, cap_h, 0.50, 0.0);
            seg(0.50, 0.0, 0.92, cap_h);
        }
        'W' => {
            seg(0.04, cap_h, 0.26, 0.0);
            seg(0.26, 0.0, 0.50, 0.62 * cap_h);
            seg(0.50, 0.62 * cap_h, 0.74, 0.0);
            seg(0.74, 0.0, 0.96, cap_h);
        }
        'X' => {
            seg(0.10, cap_h, 0.90, 0.0);
            seg(0.90, cap_h, 0.10, 0.0);
        }
        'Y' => {
            seg(0.08, cap_h, 0.50, 0.46 * cap_h);
            seg(0.92, cap_h, 0.50, 0.46 * cap_h);
            seg(0.50, 0.46 * cap_h, 0.50, 0.0);
        }
        'Z' => {
            seg(0.10, cap_h, 0.90, cap_h);
            seg(0.90, cap_h, 0.10, 0.0);
            seg(0.10, 0.0, 0.90, 0.0);
        }
        'a' => {
            oval(0.46, 0.44 * x_h, 0.34, 0.42 * x_h);
            seg(0.80, x_h, 0.80, 0.0);
        }
        'b' => {
            seg(0.16, cap_h, 0.16, 0.0);
            oval(0.52, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'c' => {
            seg(0.82, 0.82 * x_h, 0.52, x_h);
            seg(0.52, x_h, 0.18, 0.70 * x_h);
            seg(0.18, 0.70 * x_h, 0.18, 0.30 * x_h);
            seg(0.18, 0.30 * x_h, 0.52, 0.0);
            seg(0.52, 0.0, 0.82, 0.18 * x_h);
        }
        'd' => {
            seg(0.84, cap_h, 0.84, 0.0);
            oval(0.48, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'e' => {
            oval(0.50, 0.52 * x_h, 0.36, 0.46 * x_h);
            seg(0.14, 0.52 * x_h, 0.86, 0.52 * x_h);
        }
        'f' => {
            seg(0.44, 0.0, 0.44, 0.88 * cap_h);
            seg(0.44, 0.88 * cap_h, 0.76, cap_h);
            seg(0.20, x_h, 0.74, x_h);
        }
        'g' => {
            oval(0.48, 0.52 * x_h, 0.34, 0.46 * x_h);
            seg(0.82, x_h, 0.82, -0.75 * desc_h);
            seg(0.82, -0.75 * desc_h, 0.32, -desc_h);
        }
        'h' => {
            seg(0.16, cap_h, 0.16, 0.0);
            seg(0.16, 0.74 * x_h, 0.56, x_h);
            seg(0.56, x_h, 0.84, 0.74 * x_h);
            seg(0.84, 0.74 * x_h, 0.84, 0.0);
        }
        'i' => {
            seg(0.50, 0.0, 0.50, x_h);
            dot(0.50, x_h + 0.22 * cap_h, size_px * 0.07);
        }
        'j' => {
            seg(0.60, x_h, 0.60, -0.75 * desc_h);
            seg(0.60, -0.75 * desc_h, 0.26, -desc_h);
            dot(0.60, x_h + 0.22 * cap_h, size_px * 0.07);
        }
        'k' => {
            seg(0.18, cap_h, 0.18, 0.0);
            seg(0.82, x_h, 0.20, 0.44 * x_h);
            seg(0.38, 0.54 * x_h, 0.84, 0.0);
        }
        'l' => {
            seg(0.50, cap_h, 0.50, 0.0);
        }
        'm' => {
            seg(0.08, x_h, 0.08, 0.0);
            seg(0.08, 0.82 * x_h, 0.50, x_h);
            seg(0.50, x_h, 0.50, 0.0);
            seg(0.50, 0.82 * x_h, 0.92, x_h);
            seg(0.92, x_h, 0.92, 0.0);
        }
        'n' => {
            seg(0.16, x_h, 0.16, 0.0);
            seg(0.16, 0.78 * x_h, 0.58, x_h);
            seg(0.58, x_h, 0.84, 0.76 * x_h);
            seg(0.84, 0.76 * x_h, 0.84, 0.0);
        }
        'o' => {
            oval(0.50, 0.50 * x_h, 0.36, 0.48 * x_h);
        }
        'p' => {
            seg(0.16, x_h, 0.16, -desc_h);
            oval(0.52, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'q' => {
            seg(0.84, x_h, 0.84, -desc_h);
            oval(0.48, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'r' => {
            seg(0.22, x_h, 0.22, 0.0);
            seg(0.22, 0.72 * x_h, 0.62, x_h);
            seg(0.62, x_h, 0.82, 0.88 * x_h);
        }
        's' => {
            seg(0.80, 0.86 * x_h, 0.32, x_h);
            seg(0.32, x_h, 0.16, 0.72 * x_h);
            seg(0.16, 0.72 * x_h, 0.84, 0.32 * x_h);
            seg(0.84, 0.32 * x_h, 0.64, 0.0);
            seg(0.64, 0.0, 0.18, 0.14 * x_h);
        }
        't' => {
            seg(0.46, 0.86 * cap_h, 0.46, 0.0);
            seg(0.18, x_h, 0.78, x_h);
        }
        'u' => {
            seg(0.16, x_h, 0.16, 0.24 * x_h);
            seg(0.16, 0.24 * x_h, 0.46, 0.0);
            seg(0.46, 0.0, 0.84, 0.24 * x_h);
            seg(0.84, x_h, 0.84, 0.0);
        }
        'v' => {
            seg(0.12, x_h, 0.50, 0.0);
            seg(0.50, 0.0, 0.88, x_h);
        }
        'w' => {
            seg(0.06, x_h, 0.28, 0.0);
            seg(0.28, 0.0, 0.50, 0.65 * x_h);
            seg(0.50, 0.65 * x_h, 0.72, 0.0);
            seg(0.72, 0.0, 0.94, x_h);
        }
        'x' => {
            seg(0.14, x_h, 0.86, 0.0);
            seg(0.86, x_h, 0.14, 0.0);
        }
        'y' => {
            seg(0.14, x_h, 0.50, 0.0);
            seg(0.86, x_h, 0.30, -desc_h);
        }
        'z' => {
            seg(0.14, x_h, 0.86, x_h);
            seg(0.86, x_h, 0.14, 0.0);
            seg(0.14, 0.0, 0.86, 0.0);
        }
        '1' => {
            seg(0.26, 0.78 * cap_h, 0.52, cap_h);
            seg(0.52, cap_h, 0.52, 0.0);
            seg(0.24, 0.0, 0.80, 0.0);
        }
        '2' => {
            seg(0.16, 0.78 * cap_h, 0.44, cap_h);
            seg(0.44, cap_h, 0.78, 0.84 * cap_h);
            seg(0.78, 0.84 * cap_h, 0.82, 0.60 * cap_h);
            seg(0.82, 0.60 * cap_h, 0.14, 0.0);
            seg(0.14, 0.0, 0.88, 0.0);
        }
        '3' => {
            seg(0.18, 0.86 * cap_h, 0.56, cap_h);
            seg(0.56, cap_h, 0.84, 0.76 * cap_h);
            seg(0.84, 0.76 * cap_h, 0.44, 0.52 * cap_h);
            seg(0.44, 0.52 * cap_h, 0.86, 0.26 * cap_h);
            seg(0.86, 0.26 * cap_h, 0.54, 0.0);
            seg(0.54, 0.0, 0.16, 0.14 * cap_h);
        }
        '4' => {
            seg(0.68, 0.0, 0.68, cap_h);
            seg(0.68, cap_h, 0.10, 0.32 * cap_h);
            seg(0.10, 0.32 * cap_h, 0.90, 0.32 * cap_h);
        }
        '5' => {
            seg(0.82, cap_h, 0.20, cap_h);
            seg(0.20, cap_h, 0.18, 0.56 * cap_h);
            seg(0.18, 0.56 * cap_h, 0.72, 0.56 * cap_h);
            seg(0.72, 0.56 * cap_h, 0.86, 0.28 * cap_h);
            seg(0.86, 0.28 * cap_h, 0.56, 0.0);
            seg(0.56, 0.0, 0.16, 0.14 * cap_h);
        }
        '6' => {
            seg(0.76, cap_h, 0.26, 0.62 * cap_h);
            seg(0.26, 0.62 * cap_h, 0.16, 0.28 * cap_h);
            oval(0.50, 0.30 * cap_h, 0.34, 0.28 * cap_h);
        }
        '7' => {
            seg(0.12, cap_h, 0.88, cap_h);
            seg(0.88, cap_h, 0.34, 0.0);
        }
        '8' => {
            oval(0.50, 0.76 * cap_h, 0.30, 0.23 * cap_h);
            oval(0.50, 0.28 * cap_h, 0.36, 0.27 * cap_h);
        }
        '9' => {
            oval(0.50, 0.70 * cap_h, 0.34, 0.28 * cap_h);
            seg(0.84, 0.70 * cap_h, 0.36, 0.0);
        }
        '.' => {
            dot(0.50, 0.07 * cap_h, size_px * 0.08);
        }
        ',' => {
            seg(0.54, 0.12 * cap_h, 0.36, -0.14 * cap_h);
        }
        ':' => {
            dot(0.50, 0.10 * cap_h, size_px * 0.075);
            dot(0.50, 0.62 * x_h, size_px * 0.075);
        }
        ';' => {
            dot(0.50, 0.62 * x_h, size_px * 0.075);
            seg(0.54, 0.12 * cap_h, 0.36, -0.14 * cap_h);
        }
        '!' => {
            seg(0.50, 0.26 * cap_h, 0.50, cap_h);
            dot(0.50, 0.07 * cap_h, size_px * 0.08);
        }
        '?' => {
            seg(0.20, 0.80 * cap_h, 0.52, cap_h);
            seg(0.52, cap_h, 0.82, 0.78 * cap_h);
            seg(0.82, 0.78 * cap_h, 0.50, 0.44 * cap_h);
            seg(0.50, 0.44 * cap_h, 0.50, 0.26 * cap_h);
            dot(0.50, 0.07 * cap_h, size_px * 0.08);
        }
        '-' | '\u{2212}' | '\u{2013}' | '\u{2014}' => {
            seg(0.10, 0.44 * cap_h, 0.90, 0.44 * cap_h);
        }
        '_' => {
            seg(0.05, -0.08 * cap_h, 0.95, -0.08 * cap_h);
        }
        '+' => {
            seg(0.12, 0.46 * cap_h, 0.88, 0.46 * cap_h);
            seg(0.50, 0.16 * cap_h, 0.50, 0.76 * cap_h);
        }
        '=' => {
            seg(0.12, 0.58 * cap_h, 0.88, 0.58 * cap_h);
            seg(0.12, 0.32 * cap_h, 0.88, 0.32 * cap_h);
        }
        '±' => {
            seg(0.14, 0.62 * cap_h, 0.86, 0.62 * cap_h);
            seg(0.50, 0.34 * cap_h, 0.50, 0.90 * cap_h);
            seg(0.14, 0.14 * cap_h, 0.86, 0.14 * cap_h);
        }
        '×' | '*' => {
            seg(0.18, 0.22 * cap_h, 0.82, 0.74 * cap_h);
            seg(0.82, 0.22 * cap_h, 0.18, 0.74 * cap_h);
        }
        '/' => {
            seg(0.16, -0.08 * cap_h, 0.84, cap_h);
        }
        '\\' => {
            seg(0.16, cap_h, 0.84, -0.08 * cap_h);
        }
        '(' => {
            seg(0.70, cap_h, 0.32, 0.50 * cap_h);
            seg(0.32, 0.50 * cap_h, 0.70, -0.10 * cap_h);
        }
        ')' => {
            seg(0.30, cap_h, 0.68, 0.50 * cap_h);
            seg(0.68, 0.50 * cap_h, 0.30, -0.10 * cap_h);
        }
        '[' => {
            seg(0.72, cap_h, 0.32, cap_h);
            seg(0.32, cap_h, 0.32, -0.10 * cap_h);
            seg(0.32, -0.10 * cap_h, 0.72, -0.10 * cap_h);
        }
        ']' => {
            seg(0.28, cap_h, 0.68, cap_h);
            seg(0.68, cap_h, 0.68, -0.10 * cap_h);
            seg(0.68, -0.10 * cap_h, 0.28, -0.10 * cap_h);
        }
        '•' => {
            dot(0.50, 0.44 * cap_h, size_px * 0.17);
        }
        '◦' => {
            oval(0.50, 0.44 * cap_h, 0.22, size_px * 0.15);
        }
        '…' => {
            dot(0.18, 0.08 * cap_h, size_px * 0.065);
            dot(0.50, 0.08 * cap_h, size_px * 0.065);
            dot(0.82, 0.08 * cap_h, size_px * 0.065);
        }
        '√' => {
            seg(0.08, 0.36 * cap_h, 0.34, 0.0);
            seg(0.34, 0.0, 0.78, cap_h);
            seg(0.78, cap_h, 0.96, cap_h);
        }
        '∑' | 'Σ' => {
            seg(0.88, cap_h, 0.12, cap_h);
            seg(0.12, cap_h, 0.56, 0.50 * cap_h);
            seg(0.56, 0.50 * cap_h, 0.12, 0.0);
            seg(0.12, 0.0, 0.88, 0.0);
        }
        '∫' => {
            seg(0.74, 1.06 * cap_h, 0.52, 0.92 * cap_h);
            seg(0.52, 0.92 * cap_h, 0.48, -0.04 * cap_h);
            seg(0.48, -0.04 * cap_h, 0.26, -0.18 * cap_h);
        }
        'π' => {
            seg(0.10, x_h, 0.90, x_h);
            seg(0.32, x_h, 0.28, 0.0);
            seg(0.68, x_h, 0.72, 0.0);
        }
        _ => {
            seg(0.16, 0.06 * cap_h, 0.84, 0.06 * cap_h);
            seg(0.84, 0.06 * cap_h, 0.84, 0.82 * cap_h);
            seg(0.84, 0.82 * cap_h, 0.16, 0.82 * cap_h);
            seg(0.16, 0.82 * cap_h, 0.16, 0.06 * cap_h);
        }
    }

    strokes.append(&oval_strokes);
    (strokes, fills)
}

fn synthesize_hangul_syllable(
    seg: &mut dyn FnMut(f32, f32, f32, f32),
    oval: &mut dyn FnMut(f32, f32, f32, f32),
    cho: u8,
    jung: u8,
    jong: u8,
    h: f32,
) {
    let has_jong = jong > 0;
    let is_horiz_vowel = matches!(jung, 8 | 12 | 13 | 17 | 18);
    let is_mixed_vowel = matches!(jung, 9..=11 | 14..=16 | 19);

    if is_horiz_vowel {
        let (cho_bot, cho_top, v_bot, v_top) = if has_jong {
            (0.62 * h, 0.96 * h, 0.36 * h, 0.56 * h)
        } else {
            (0.50 * h, 0.94 * h, 0.12 * h, 0.42 * h)
        };
        emit_hangul_choseong(seg, oval, cho, 0.16, 0.84, cho_bot, cho_top);
        emit_hangul_jungseong(seg, jung, 0.10, 0.90, v_bot, v_top);
    } else if is_mixed_vowel {
        let top_cut = if has_jong { 0.40 * h } else { 0.14 * h };
        emit_hangul_choseong(seg, oval, cho, 0.10, 0.54, top_cut + 0.24 * h, 0.95 * h);
        emit_hangul_jungseong(seg, jung, 0.10, 0.90, top_cut, 0.95 * h);
    } else {
        let bot = if has_jong { 0.40 * h } else { 0.08 * h };
        emit_hangul_choseong(seg, oval, cho, 0.08, 0.52, bot + 0.06 * h, 0.94 * h);
        emit_hangul_jungseong(seg, jung, 0.58, 0.92, bot, 0.96 * h);
    }

    if has_jong {
        let jong_cho_map = match jong {
            1 => 0,
            2 => 1,
            4 => 2,
            7 => 3,
            8 => 5,
            16 => 6,
            17 => 7,
            19 => 9,
            20 => 10,
            21 => 11,
            22 => 12,
            23 => 14,
            24 => 15,
            25 => 16,
            26 => 17,
            _ => 5,
        };
        emit_hangul_choseong(seg, oval, jong_cho_map, 0.18, 0.82, 0.02 * h, 0.30 * h);
    }
}

fn emit_hangul_choseong(
    seg: &mut dyn FnMut(f32, f32, f32, f32),
    oval: &mut dyn FnMut(f32, f32, f32, f32),
    cho: u8,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
) {
    let xm = 0.5 * (x0 + x1);
    let ym = 0.5 * (y0 + y1);
    match cho {
        0 | 1 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, y0);
        }
        2 => {
            seg(x0, y1, x0, y0);
            seg(x0, y0, x1, y0);
        }
        3 | 4 => {
            seg(x0, y1, x1, y1);
            seg(x0, y1, x0, y0);
            seg(x0, y0, x1, y0);
        }
        5 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, ym);
            seg(x1, ym, x0, ym);
            seg(x0, ym, x0, y0);
            seg(x0, y0, x1, y0);
        }
        6 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, y0);
            seg(x1, y0, x0, y0);
            seg(x0, y0, x0, y1);
        }
        7 | 8 => {
            seg(x0, y1, x0, y0);
            seg(x1, y1, x1, y0);
            seg(x0, ym, x1, ym);
            seg(x0, y0, x1, y0);
        }
        9 | 10 => {
            seg(xm, y1, x0, y0);
            seg(xm, y1, x1, y0);
        }
        11 => {
            oval(xm, ym, 0.44 * (x1 - x0), 0.44 * (y1 - y0));
        }
        12 | 13 => {
            seg(x0, y1, x1, y1);
            seg(xm, y1, x0, y0);
            seg(xm, y1, x1, y0);
        }
        14 => {
            seg(xm - 0.14 * (x1 - x0), y1, xm + 0.14 * (x1 - x0), y1);
            seg(x0, y1 - 0.18 * (y1 - y0), x1, y1 - 0.18 * (y1 - y0));
            seg(xm, y1 - 0.18 * (y1 - y0), x0, y0);
            seg(xm, y1 - 0.18 * (y1 - y0), x1, y0);
        }
        15 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, y0);
            seg(x0, ym, x1, ym);
        }
        16 => {
            seg(x0, y1, x1, y1);
            seg(x0, y1, x0, y0);
            seg(x0, ym, x1, ym);
            seg(x0, y0, x1, y0);
        }
        17 => {
            seg(x0, y1, x1, y1);
            seg(x0 + 0.2 * (x1 - x0), y1, x0 + 0.2 * (x1 - x0), y0);
            seg(x1 - 0.2 * (x1 - x0), y1, x1 - 0.2 * (x1 - x0), y0);
            seg(x0, y0, x1, y0);
        }
        _ => {
            seg(xm - 0.18 * (x1 - x0), y1, xm + 0.18 * (x1 - x0), y1);
            seg(x0, y1 - 0.18 * (y1 - y0), x1, y1 - 0.18 * (y1 - y0));
            oval(
                xm,
                y0 + 0.34 * (y1 - y0),
                0.38 * (x1 - x0),
                0.30 * (y1 - y0),
            );
        }
    }
}

fn emit_hangul_jungseong(
    seg: &mut dyn FnMut(f32, f32, f32, f32),
    jung: u8,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
) {
    let xm = 0.5 * (x0 + x1);
    let ym = 0.5 * (y0 + y1);
    match jung {
        0..=3 => {
            let stem = x0 + 0.28 * (x1 - x0);
            seg(stem, y0, stem, y1);
            seg(stem, ym, x1, ym);
            if jung == 2 || jung == 3 {
                seg(stem, ym + 0.20 * (y1 - y0), x1, ym + 0.20 * (y1 - y0));
            }
            if jung == 1 || jung == 3 {
                seg(x1, y0, x1, y1);
            }
        }
        4..=7 => {
            let stem = x1 - 0.22 * (x1 - x0);
            seg(stem, y0, stem, y1);
            seg(x0, ym, stem, ym);
            if jung == 6 || jung == 7 {
                seg(x0, ym + 0.20 * (y1 - y0), stem, ym + 0.20 * (y1 - y0));
            }
            if jung == 5 || jung == 7 {
                seg(x1, y0, x1, y1);
            }
        }
        8 | 12 => {
            seg(x0, y0, x1, y0);
            seg(xm, y0, xm, y1);
            if jung == 12 {
                seg(xm + 0.16 * (x1 - x0), y0, xm + 0.16 * (x1 - x0), y1);
            }
        }
        13 | 17 => {
            seg(x0, y1, x1, y1);
            seg(xm, y1, xm, y0);
            if jung == 17 {
                seg(xm + 0.16 * (x1 - x0), y1, xm + 0.16 * (x1 - x0), y0);
            }
        }
        18 => {
            seg(x0, ym, x1, ym);
        }
        20 => {
            seg(xm, y0, xm, y1);
        }
        _ => {
            let h_y = y0 + 0.25 * (y1 - y0);
            seg(x0, h_y, x1 - 0.18 * (x1 - x0), h_y);
            seg(x1 - 0.10 * (x1 - x0), y0, x1 - 0.10 * (x1 - x0), y1);
        }
    }
}
