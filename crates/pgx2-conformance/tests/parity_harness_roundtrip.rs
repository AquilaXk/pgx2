#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::{
    CalcValue, CellAlign, CellCoord, ChartKind, ChartPalette, ChartSeries, RenderOptions,
    SecurityBudget, TableCell,
};
use pgx2_calc::CmpOp;
use pgx2_chart::ComboSeriesGlyph;
use pgx2_layout::RichTablePaginatedPlan;
use pgx2_model::TableRichCellStyle;
use pgx2_pdf::Pdf17Inspector;
use pgx2_table::{
    combine_row_visibility, decode_hidden_state_6204, decode_table_filter_set_6220, CellDataFormat,
    ColumnNumericSummary, ConditionalFormatRule, ConditionalFormatRuleSet,
    ConditionalRulePredicate, ConditionalStylePatch, DurationDisplayUnit, NegativeNumberStyle,
    COLOR_NEGATIVE_RED_RGBA,
};
use pgx2_wire::{RawField, RawMessage};

const TILE_GRID: usize = 4;

#[derive(Debug, Clone)]
struct ParityMetrics {
    window_ssim_8x8: f64,
    fg_window_ssim_8x8: f64,
    ink_iou: f64,
    ref_ink_px: usize,
    delta_e_76: f64,
    fg_delta_e: f64,
    pastel_fg_iou: f64,
    pastel_fg_w16: f64,
    pastel_fg_delta_e: f64,
    pastel_ref_ink_px: usize,
    pastel_gen_ink_px: usize,
    worst_tile_ssim8: f64,
    worst_tile_ssim8_rc: (usize, usize),
    worst_tile_delta_e: f64,
    worst_tile_delta_e_rc: (usize, usize),
}

fn srgb_u8_to_linear(c: u8) -> f64 {
    let u = (c as f64) / 255.0;
    if u <= 0.04045 {
        u / 12.92
    } else {
        ((u + 0.055) / 1.055).powf(2.4)
    }
}

fn lab_f(t: f64) -> f64 {
    const EPSILON: f64 = 216.0 / 24389.0;
    const KAPPA_SCALE: f64 = 841.0 / 108.0;
    const OFFSET: f64 = 4.0 / 29.0;
    if t > EPSILON {
        t.cbrt()
    } else {
        KAPPA_SCALE * t + OFFSET
    }
}

fn rgb_to_cielab_d65(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let rl = srgb_u8_to_linear(r);
    let gl = srgb_u8_to_linear(g);
    let bl = srgb_u8_to_linear(b);
    let xr = (0.4124564 * rl + 0.3575761 * gl + 0.1804375 * bl) / 0.95047;
    let yr = 0.2126729 * rl + 0.7151522 * gl + 0.0721750 * bl;
    let zr = (0.0193339 * rl + 0.1191920 * gl + 0.9503041 * bl) / 1.08883;
    let fx = lab_f(xr);
    let fy = lab_f(yr);
    let fz = lab_f(zr);
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

fn delta_e_76_rgb(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    if a == b {
        return 0.0;
    }
    let (l1, a1, b1) = rgb_to_cielab_d65(a.0, a.1, a.2);
    let (l2, a2, b2) = rgb_to_cielab_d65(b.0, b.1, b.2);
    let dl = l1 - l2;
    let da = a1 - a2;
    let db = b1 - b2;
    (dl * dl + da * da + db * db).sqrt()
}

fn is_pastel_fg(r: u8, g: u8, b: u8) -> bool {
    let hi = r.max(g).max(b);
    if hi < 252 {
        return true;
    }
    let lo = r.min(g).min(b);
    hi.saturating_sub(lo) > 4
}

fn compute_rgba_parity_metrics(
    w: usize,
    h: usize,
    gen_rgba: &[u8],
    ref_rgba: &[u8],
) -> ParityMetrics {
    let n = w * h;
    assert_eq!(gen_rgba.len(), n * 4);
    assert_eq!(ref_rgba.len(), n * 4);

    let mut lg = vec![0.0f64; n];
    let mut lr = vec![0.0f64; n];
    let mut ref_ink = 0usize;
    let mut fg_union = 0usize;
    let mut fg_inter = 0usize;
    let mut de_sum = 0.0f64;
    let mut fg_de_sum = 0.0f64;
    let mut pastel_ref_ink = 0usize;
    let mut pastel_gen_ink = 0usize;
    let mut pastel_union = 0usize;
    let mut pastel_inter = 0usize;
    let mut pastel_w16 = 0usize;
    let mut pastel_de_sum = 0.0f64;

    let tile_count = TILE_GRID * TILE_GRID;
    let mut tile_px = vec![0usize; tile_count];
    let mut tile_de_sum = vec![0.0f64; tile_count];
    let mut tile_win_sum = vec![0.0f64; tile_count];
    let mut tile_win_cnt = vec![0usize; tile_count];

    for y in 0..h {
        let ty = ((y * TILE_GRID) / h.max(1)).min(TILE_GRID - 1);
        for x in 0..w {
            let tx = ((x * TILE_GRID) / w.max(1)).min(TILE_GRID - 1);
            let tid = ty * TILE_GRID + tx;
            let i = y * w + x;
            let o = i * 4;
            let (gr, gg, gb) = (gen_rgba[o], gen_rgba[o + 1], gen_rgba[o + 2]);
            let (rr, rg, rb) = (ref_rgba[o], ref_rgba[o + 1], ref_rgba[o + 2]);

            let dr = gr.abs_diff(rr);
            let dg = gg.abs_diff(rg);
            let db = gb.abs_diff(rb);
            let md = dr.max(dg).max(db);
            let de = delta_e_76_rgb((gr, gg, gb), (rr, rg, rb));

            de_sum += de;
            tile_px[tid] += 1;
            tile_de_sum[tid] += de;

            let y_g = 0.299 * (gr as f64) + 0.587 * (gg as f64) + 0.114 * (gb as f64);
            let y_r = 0.299 * (rr as f64) + 0.587 * (rg as f64) + 0.114 * (rb as f64);
            lg[i] = y_g;
            lr[i] = y_r;

            let gi = y_g < 240.0;
            let ri = y_r < 240.0;
            if ri {
                ref_ink += 1;
            }
            if gi || ri {
                fg_union += 1;
                fg_de_sum += de;
            }
            if gi && ri {
                fg_inter += 1;
            }

            let pgi = is_pastel_fg(gr, gg, gb);
            let pri = is_pastel_fg(rr, rg, rb);
            if pri {
                pastel_ref_ink += 1;
            }
            if pgi {
                pastel_gen_ink += 1;
            }
            if pgi || pri {
                pastel_union += 1;
                pastel_de_sum += de;
                if md <= 16 {
                    pastel_w16 += 1;
                }
            }
            if pgi && pri {
                pastel_inter += 1;
            }
        }
    }

    let c1 = (0.01 * 255.0_f64).powi(2);
    let c2 = (0.03 * 255.0_f64).powi(2);
    let mut win_sum = 0.0f64;
    let mut win_cnt = 0usize;
    let mut fg_win_sum = 0.0f64;
    let mut fg_win_cnt = 0usize;

    let mut wy = 0usize;
    while wy + 8 <= h {
        let wty = (((wy + 4) * TILE_GRID) / h.max(1)).min(TILE_GRID - 1);
        let mut wx = 0usize;
        while wx + 8 <= w {
            let mut sx = 0.0f64;
            let mut sy = 0.0f64;
            let mut has_fg = false;
            for dy in 0..8 {
                let base = (wy + dy) * w + wx;
                for dx in 0..8 {
                    let vx = lg[base + dx];
                    let vy = lr[base + dx];
                    sx += vx;
                    sy += vy;
                    if vx < 240.0 || vy < 240.0 {
                        has_fg = true;
                    }
                }
            }
            let mx = sx / 64.0;
            let my = sy / 64.0;
            let mut var_x = 0.0f64;
            let mut var_y = 0.0f64;
            let mut cov = 0.0f64;
            for dy in 0..8 {
                let base = (wy + dy) * w + wx;
                for dx in 0..8 {
                    let dxv = lg[base + dx] - mx;
                    let dyv = lr[base + dx] - my;
                    var_x += dxv * dxv;
                    var_y += dyv * dyv;
                    cov += dxv * dyv;
                }
            }
            var_x /= 63.0;
            var_y /= 63.0;
            cov /= 63.0;
            let den = (mx * mx + my * my + c1) * (var_x + var_y + c2);
            let ssim = if den <= 1e-12 {
                1.0
            } else {
                ((2.0 * mx * my + c1) * (2.0 * cov + c2)) / den
            };
            win_sum += ssim;
            win_cnt += 1;
            let wtx = (((wx + 4) * TILE_GRID) / w.max(1)).min(TILE_GRID - 1);
            let wtid = wty * TILE_GRID + wtx;
            tile_win_sum[wtid] += ssim;
            tile_win_cnt[wtid] += 1;
            if has_fg {
                fg_win_sum += ssim;
                fg_win_cnt += 1;
            }
            wx += 8;
        }
        wy += 8;
    }

    let mut worst_tile_ssim = 1.0f64;
    let mut worst_tile_ssim_rc = (0usize, 0usize);
    let mut has_tile_win = false;
    for tid in 0..tile_count {
        if tile_win_cnt[tid] > 0 {
            let t_ssim = tile_win_sum[tid] / (tile_win_cnt[tid] as f64);
            if !has_tile_win || t_ssim < worst_tile_ssim {
                has_tile_win = true;
                worst_tile_ssim = t_ssim;
                worst_tile_ssim_rc = (tid / TILE_GRID, tid % TILE_GRID);
            }
        }
    }

    let mut worst_tile_de = 0.0f64;
    let mut worst_tile_de_rc = (0usize, 0usize);
    for tid in 0..tile_count {
        if tile_px[tid] > 0 {
            let t_de = tile_de_sum[tid] / (tile_px[tid] as f64);
            if t_de > worst_tile_de {
                worst_tile_de = t_de;
                worst_tile_de_rc = (tid / TILE_GRID, tid % TILE_GRID);
            }
        }
    }

    ParityMetrics {
        window_ssim_8x8: win_sum / (win_cnt.max(1) as f64),
        fg_window_ssim_8x8: if fg_win_cnt > 0 {
            fg_win_sum / (fg_win_cnt as f64)
        } else {
            1.0
        },
        ink_iou: if fg_union > 0 {
            (fg_inter as f64) / (fg_union as f64)
        } else {
            1.0
        },
        ref_ink_px: ref_ink,
        delta_e_76: de_sum / (n.max(1) as f64),
        fg_delta_e: if fg_union > 0 {
            fg_de_sum / (fg_union as f64)
        } else {
            0.0
        },
        pastel_fg_iou: if pastel_union > 0 {
            (pastel_inter as f64) / (pastel_union as f64)
        } else {
            1.0
        },
        pastel_fg_w16: if pastel_union > 0 {
            (pastel_w16 as f64) * 100.0 / (pastel_union as f64)
        } else {
            100.0
        },
        pastel_fg_delta_e: if pastel_union > 0 {
            pastel_de_sum / (pastel_union as f64)
        } else {
            0.0
        },
        pastel_ref_ink_px: pastel_ref_ink,
        pastel_gen_ink_px: pastel_gen_ink,
        worst_tile_ssim8: worst_tile_ssim,
        worst_tile_ssim8_rc: worst_tile_ssim_rc,
        worst_tile_delta_e: worst_tile_de,
        worst_tile_delta_e_rc: worst_tile_de_rc,
    }
}

fn compute_png_parity_metrics(
    gen_png: &[u8],
    ref_png: &[u8],
    budget: &SecurityBudget,
) -> ParityMetrics {
    let gen_img = pgx2_image::decode_image(gen_png, budget).expect("decode gen png");
    let ref_img = pgx2_image::decode_image(ref_png, budget).expect("decode ref png");
    assert_eq!(gen_img.width, ref_img.width, "page width mismatch");
    assert_eq!(gen_img.height, ref_img.height, "page height mismatch");
    compute_rgba_parity_metrics(
        gen_img.width as usize,
        gen_img.height as usize,
        &gen_img.rgba,
        &ref_img.rgba,
    )
}

fn paint_rgba_rect(buf: &mut [u8], dims: (usize, usize), rect: [usize; 4], rgb: (u8, u8, u8)) {
    let (w, h) = dims;
    let [x0, y0, x1, y1] = rect;
    for y in y0..y1.min(h) {
        for x in x0..x1.min(w) {
            let o = (y * w + x) * 4;
            buf[o] = rgb.0;
            buf[o + 1] = rgb.1;
            buf[o + 2] = rgb.2;
            buf[o + 3] = 255;
        }
    }
}

fn encode_packed_varints_bytes(vals: &[u64]) -> Vec<u8> {
    let mut out = Vec::new();
    for &v in vals {
        let mut x = v;
        loop {
            let mut b = (x & 0x7F) as u8;
            x >>= 7;
            if x != 0 {
                b |= 0x80;
            }
            out.push(b);
            if x == 0 {
                break;
            }
        }
    }
    out
}

#[test]
fn parity_metrics_cielab_pastel_mask_and_worst_tile_roi_catch_blind_spots() {
    let bw_de = delta_e_76_rgb((0, 0, 0), (255, 255, 255));
    assert!(
        (bw_de - 100.0).abs() < 0.05,
        "expected ~100.0, got {}",
        bw_de
    );

    let (w, h) = (64usize, 64usize);
    let mut ref_iso = vec![255u8; w * h * 4];
    let mut gen_iso = vec![255u8; w * h * 4];
    paint_rgba_rect(&mut ref_iso, (w, h), [16, 16, 48, 48], (222, 20, 36));
    paint_rgba_rect(&mut gen_iso, (w, h), [16, 16, 48, 48], (20, 126, 20));
    let m_iso = compute_rgba_parity_metrics(w, h, &gen_iso, &ref_iso);
    assert!((m_iso.window_ssim_8x8 - 1.0).abs() < 1e-6);
    assert!((m_iso.fg_window_ssim_8x8 - 1.0).abs() < 1e-6);
    assert!((m_iso.ink_iou - 1.0).abs() < 1e-6);
    assert!(
        m_iso.fg_delta_e > 100.0,
        "got fg_delta_e={}",
        m_iso.fg_delta_e
    );
    assert!(m_iso.delta_e_76 > 20.0);
    assert!(m_iso.worst_tile_delta_e > 100.0);

    assert!(!is_pastel_fg(255, 255, 255));
    assert!(is_pastel_fg(248, 249, 251));
    assert!(is_pastel_fg(241, 245, 249));
    assert!(is_pastel_fg(226, 232, 240));
    assert!(is_pastel_fg(255, 253, 245));

    let mut ref_pastel = vec![255u8; w * h * 4];
    let gen_white = vec![255u8; w * h * 4];
    paint_rgba_rect(&mut ref_pastel, (w, h), [4, 8, 60, 24], (248, 249, 251));
    paint_rgba_rect(&mut ref_pastel, (w, h), [4, 32, 60, 48], (241, 245, 249));
    let m_pastel = compute_rgba_parity_metrics(w, h, &gen_white, &ref_pastel);
    assert_eq!(m_pastel.ref_ink_px, 0);
    assert_eq!(m_pastel.pastel_ref_ink_px, 56 * 32);
    assert_eq!(m_pastel.pastel_gen_ink_px, 0);
    assert_eq!(m_pastel.pastel_fg_iou, 0.0);
    assert!(m_pastel.pastel_fg_delta_e > 1.0);

    let (tw, th) = (128usize, 128usize);
    let mut ref_roi = vec![255u8; tw * th * 4];
    let gen_roi = vec![255u8; tw * th * 4];
    paint_rgba_rect(&mut ref_roi, (tw, th), [100, 100, 124, 124], (20, 20, 20));
    let m_roi = compute_rgba_parity_metrics(tw, th, &gen_roi, &ref_roi);
    assert!(m_roi.window_ssim_8x8 > 0.94);
    assert!(m_roi.worst_tile_ssim8 < 0.60);
    assert_eq!(m_roi.worst_tile_ssim8_rc, (3, 3));
    assert_eq!(m_roi.worst_tile_delta_e_rc, (3, 3));
    assert!(m_roi.worst_tile_delta_e > m_roi.delta_e_76 * 10.0);
}

#[test]
fn synthetic_roundtrip_negative_red_accounting_fraction_duration_formats() {
    let budget = SecurityBudget::strict_default();
    let opts = RenderOptions::default().with_dpi(96);

    let mut editor = DocumentBuilder::a4_korean()
        .heading1("Numeric Format Roundtrip Suite")
        .table(3, |t| {
            t.name("FormatLedger")
                .header_row(&[
                    ("Kind", CellAlign::Auto),
                    ("Sample", CellAlign::Right),
                    ("Secondary", CellAlign::Right),
                ])
                .row_cells(vec![
                    TableCell::text("NegRedParen"),
                    TableCell::number(-1250.5),
                    TableCell::number(-987.65),
                ])
                .row_cells(vec![
                    TableCell::text("Accounting"),
                    TableCell::number(4200.0),
                    TableCell::number(0.0),
                ])
                .row_cells(vec![
                    TableCell::text("AccountingNeg"),
                    TableCell::number(-350.25),
                    TableCell::number(3.25),
                ])
                .row_cells(vec![
                    TableCell::text("FractionDur"),
                    TableCell::number(0.5),
                    TableCell::number(0.0),
                ])
                .formula(4, 2, "=DURATION(0, 0, 1, 30, 45)")
                .format(
                    1,
                    1,
                    CellDataFormat::Currency {
                        symbol: "$".to_string(),
                        decimals: 2,
                        thousands_sep: true,
                        neg_style: NegativeNumberStyle::RedParentheses,
                    },
                )
                .format(
                    1,
                    2,
                    CellDataFormat::Number {
                        decimals: 2,
                        thousands_sep: true,
                        neg_style: NegativeNumberStyle::RedText,
                    },
                )
                .format(
                    2,
                    1,
                    CellDataFormat::Accounting {
                        symbol: "$".to_string(),
                        decimals: 2,
                    },
                )
                .format(
                    2,
                    2,
                    CellDataFormat::Accounting {
                        symbol: "$".to_string(),
                        decimals: 2,
                    },
                )
                .format(
                    3,
                    1,
                    CellDataFormat::Accounting {
                        symbol: "$".to_string(),
                        decimals: 2,
                    },
                )
                .format(3, 2, CellDataFormat::Fraction { max_denom: 16 })
                .format(4, 1, CellDataFormat::Fraction { max_denom: 8 })
                .format(
                    4,
                    2,
                    CellDataFormat::Duration(DurationDisplayUnit::HoursMinutesSeconds),
                );
        })
        .build_editor()
        .expect("build format editor")
        .with_system_font_registry();

    editor.evaluate_tables().expect("eval tables pre-save");
    let png_before = editor.render_pages_png(&opts).expect("render pre-save");
    assert!(!png_before.is_empty());

    let saved = editor
        .flush_and_save_pages_bytes()
        .expect("save format doc");
    let mut reopened = Editor::open_bytes_with_budget(&saved, &budget)
        .expect("reopen format doc")
        .with_system_font_registry();
    let (tables, _) = reopened.evaluate_tables().expect("eval reopened tables");
    assert_eq!(tables.len(), 1);
    let tbl = &tables[0];
    assert_eq!(tbl.ext.formats.len(), 8);

    let sheet = tbl.to_sheet_model(&budget).expect("to_sheet_model");
    let d_red_paren = sheet.formatted_display_at(CellCoord::new(1, 1), None);
    assert_eq!(d_red_paren.text, "($1,250.50)");
    assert_eq!(d_red_paren.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));

    let d_red_txt = sheet.formatted_display_at(CellCoord::new(1, 2), None);
    assert_eq!(d_red_txt.text, "-987.65");
    assert_eq!(d_red_txt.override_fg_rgba, Some(COLOR_NEGATIVE_RED_RGBA));

    assert_eq!(
        sheet.formatted_display_at(CellCoord::new(2, 1), None).text,
        "$ 4,200.00"
    );
    assert_eq!(
        sheet.formatted_display_at(CellCoord::new(2, 2), None).text,
        "$ -"
    );
    assert_eq!(
        sheet.formatted_display_at(CellCoord::new(3, 1), None).text,
        "$ (350.25)"
    );
    assert_eq!(
        sheet.formatted_display_at(CellCoord::new(3, 2), None).text,
        "3 1/4"
    );
    assert_eq!(
        sheet.formatted_display_at(CellCoord::new(4, 1), None).text,
        "1/2"
    );
    assert_eq!(
        sheet.formatted_display_at(CellCoord::new(4, 2), None).text,
        "01:30:45"
    );

    let svgs = reopened
        .render_rich_table_pages_svg(Dpi::Css96, true)
        .expect("render table svg");
    let svg0 = &svgs[0].1[0];
    assert!(svg0.contains("($1,250.50)"));
    assert!(svg0.contains("-987.65"));
    assert!(svg0.contains("$ 4,200.00"));
    assert!(svg0.contains("$ (350.25)"));
    assert!(svg0.contains("3 1/4"));
    assert!(svg0.contains("01:30:45"));
    assert!(
        svg0.to_ascii_lowercase().contains("#c62828"),
        "expected negative-red color in SVG"
    );

    let png_after = reopened.render_pages_png(&opts).expect("render reopened");
    assert_eq!(png_before.len(), png_after.len());
    let pm = compute_png_parity_metrics(&png_after[0], &png_before[0], &budget);
    assert_eq!(pm.delta_e_76, 0.0);
    assert_eq!(pm.fg_delta_e, 0.0);
    assert_eq!(pm.pastel_fg_iou, 1.0);
    assert_eq!(pm.pastel_fg_w16, 100.0);
    assert_eq!(pm.worst_tile_ssim8, 1.0);
    assert_eq!(pm.worst_tile_delta_e, 0.0);
}

#[test]
fn synthetic_roundtrip_conditional_styles_and_hidden_rows_cols() {
    let budget = SecurityBudget::strict_default();
    let opts = RenderOptions::default().with_dpi(96);

    let cond_rules = ConditionalFormatRuleSet {
        rules: vec![
            ConditionalFormatRule {
                predicate: ConditionalRulePredicate::NumberCompare(CmpOp::Gt, 100.0),
                patch: ConditionalStylePatch {
                    bg_rgba: Some(0xDCFC_E7FF),
                    fg_rgba: Some(0x1665_34FF),
                    bold: Some(true),
                    italic: None,
                },
            },
            ConditionalFormatRule {
                predicate: ConditionalRulePredicate::NumberCompare(CmpOp::Lt, 0.0),
                patch: ConditionalStylePatch {
                    bg_rgba: Some(0xFEE2_E2FF),
                    fg_rgba: Some(0x991B_1BFF),
                    bold: Some(true),
                    italic: Some(true),
                },
            },
        ],
    };

    let mut editor = DocumentBuilder::a4_korean()
        .heading1("Conditional Style And Hidden Row Suite")
        .table(2, |t| {
            t.name("CondHiddenTable")
                .header_row(&[("Item", CellAlign::Auto), ("Delta", CellAlign::Right)])
                .row_cells(vec![TableCell::text("Row1High"), TableCell::number(180.0)])
                .row_cells(vec![TableCell::text("Row2Hidden"), TableCell::number(55.0)])
                .row_cells(vec![TableCell::text("Row3Neg"), TableCell::number(-40.0)])
                .row_cells(vec![TableCell::text("Row4Hidden"), TableCell::number(12.0)])
                .row_cells(vec![TableCell::text("Row5Mid"), TableCell::number(60.0)])
                .conditional(1, 1, cond_rules.clone())
                .conditional(3, 1, cond_rules.clone())
                .conditional(5, 1, cond_rules.clone());
        })
        .build_editor()
        .expect("build cond hidden doc")
        .with_system_font_registry();

    let mut tables = editor.session_mut().doc.tables().expect("read tables");
    tables[0].ext.hidden_rows = vec![2, 4];
    editor
        .session_mut()
        .doc
        .upsert_table(&tables[0])
        .expect("upsert hidden rows");

    let png_before = editor.render_pages_png(&opts).expect("render before");
    let saved = editor
        .flush_and_save_pages_bytes()
        .expect("save cond hidden doc");
    let mut reopened = Editor::open_bytes_with_budget(&saved, &budget)
        .expect("reopen cond hidden doc")
        .with_system_font_registry();

    let rt_tables = reopened.session_mut().doc.tables().expect("rt tables");
    assert_eq!(rt_tables[0].ext.hidden_rows, vec![2, 4]);
    assert_eq!(rt_tables[0].ext.cond_rules.len(), 3);

    let sheet = rt_tables[0]
        .to_sheet_model(&budget)
        .expect("rt to_sheet_model");
    assert!(sheet.visibility.is_visible(0));
    assert!(sheet.visibility.is_visible(1));
    assert!(!sheet.visibility.is_visible(2));
    assert!(sheet.visibility.is_visible(3));
    assert!(!sheet.visibility.is_visible(4));
    assert!(sheet.visibility.is_visible(5));

    let col_summaries = [
        ColumnNumericSummary::default(),
        ColumnNumericSummary::from_column_values(&[
            CalcValue::Number(180.0),
            CalcValue::Number(-40.0),
            CalcValue::Number(60.0),
        ]),
    ];
    let hi_disp = sheet.formatted_display_at(CellCoord::new(1, 1), Some(&col_summaries));
    assert_eq!(hi_disp.override_bg_rgba, Some(0xDCFC_E7FF));
    assert_eq!(hi_disp.override_fg_rgba, Some(0x1665_34FF));
    assert_eq!(hi_disp.override_bold, Some(true));

    let neg_disp = sheet.formatted_display_at(CellCoord::new(3, 1), Some(&col_summaries));
    assert_eq!(neg_disp.override_bg_rgba, Some(0xFEE2_E2FF));
    assert_eq!(neg_disp.override_fg_rgba, Some(0x991B_1BFF));
    assert_eq!(neg_disp.override_italic, Some(true));

    let mid_disp = sheet.formatted_display_at(CellCoord::new(5, 1), Some(&col_summaries));
    assert_eq!(mid_disp.override_bg_rgba, None);

    let setup = reopened.session_mut().doc.page_setup().expect("page setup");
    let plan =
        RichTablePaginatedPlan::build(&rt_tables[0], &setup, 0.0, &budget).expect("paginated plan");
    assert_eq!(plan.slices.len(), 1);
    assert!(!plan.slices[0].visible_rows.contains(&2));
    assert!(!plan.slices[0].visible_rows.contains(&4));
    assert!(plan.slices[0].visible_rows.contains(&1));
    assert!(plan.slices[0].visible_rows.contains(&3));

    let png_after = reopened.render_pages_png(&opts).expect("render after");
    assert_eq!(png_before.len(), png_after.len());
    let pm = compute_png_parity_metrics(&png_after[0], &png_before[0], &budget);
    assert_eq!(pm.delta_e_76, 0.0);
    assert_eq!(pm.pastel_fg_iou, 1.0);
    assert_eq!(pm.worst_tile_ssim8, 1.0);

    let mut msg_6204 = RawMessage::default();
    msg_6204
        .fields
        .push(RawField::bytes(2, encode_packed_varints_bytes(&[2, 4])));
    msg_6204
        .fields
        .push(RawField::bytes(3, encode_packed_varints_bytes(&[5])));
    msg_6204
        .fields
        .push(RawField::bytes(4, encode_packed_varints_bytes(&[1, 3])));
    let decoded_hidden =
        decode_hidden_state_6204(&msg_6204.encode(), 8, 5, None, &budget).expect("decode 6204");
    assert_eq!(decoded_hidden.user_hidden_rows, vec![2, 4]);
    assert_eq!(decoded_hidden.filter_hidden_rows, vec![5]);
    assert_eq!(decoded_hidden.user_hidden_cols, vec![1, 3]);
    assert!(!decoded_hidden.row_visibility.is_visible(2));
    assert!(!decoded_hidden.row_visibility.is_visible(5));
    assert!(decoded_hidden.row_visibility.is_visible(3));
    assert!(!decoded_hidden.col_visibility.is_visible(1));
    assert!(!decoded_hidden.col_visibility.is_visible(3));
    assert!(decoded_hidden.col_visibility.is_visible(0));

    let mut rule_msg = RawMessage::default();
    rule_msg.set_varint(1, 1);
    rule_msg.set_varint(2, 4);
    rule_msg.set_f64(3, 50.0);
    let mut filter_msg = RawMessage::default();
    filter_msg.set_varint(1, 0);
    filter_msg.set_bool(2, true);
    filter_msg
        .fields
        .push(RawField::bytes(4, rule_msg.encode()));
    let filter_set =
        decode_table_filter_set_6220(&filter_msg.encode(), None, &budget).expect("decode 6220");
    assert!(filter_set.is_enabled);
    let filter_vis = filter_set.evaluate_row_visibility(6, 1, 0, |r, c| {
        if c == 1 {
            match r {
                1 => CalcValue::Number(180.0),
                2 => CalcValue::Number(55.0),
                3 => CalcValue::Number(-40.0),
                4 => CalcValue::Number(12.0),
                5 => CalcValue::Number(60.0),
                _ => CalcValue::Empty,
            }
        } else {
            CalcValue::Empty
        }
    });
    let combined = combine_row_visibility(&decoded_hidden.row_visibility, &filter_vis);
    assert!(combined.is_visible(0));
    assert!(combined.is_visible(1));
    assert!(!combined.is_visible(2));
    assert!(!combined.is_visible(3));
    assert!(!combined.is_visible(4));
    assert!(!combined.is_visible(5));
}

#[test]
fn synthetic_roundtrip_multipage_table_pastel_fills_and_pdf_parity() {
    let budget = SecurityBudget::strict_default();
    let opts = RenderOptions::default().with_dpi(96);

    let mut editor = DocumentBuilder::a4_korean()
        .heading1("Multi-Page Table Pastel Fill Roundtrip")
        .table(3, |t| {
            t.name("LedgerMultiPage")
                .row_height_pt(26.0)
                .repeat_header(true)
                .header_row(&[
                    ("No", CellAlign::Center),
                    ("Description", CellAlign::Auto),
                    ("Amount", CellAlign::Right),
                ])
                .footer_rows(1);
            for i in 1..=42u32 {
                t.row_cells(vec![
                    TableCell::number(i as f64),
                    TableCell::text(&format!("Line Item {:02}", i)),
                    TableCell::number((i as f64) * 50.0),
                ]);
            }
            t.row_cells(vec![
                TableCell::text("Total"),
                TableCell::text(""),
                TableCell::number(0.0),
            ])
            .formula(43, 2, "=SUM(C2:C43)")
            .merge(22, 1, 3, 1);
        })
        .build_editor()
        .expect("build multipage table doc")
        .with_system_font_registry();

    let mut tables = editor.session_mut().doc.tables().expect("read tables");
    for r in 1..=42u32 {
        let pastel_bg = if r % 2 == 0 {
            Some(0xF8F9_FBFF)
        } else {
            Some(0xF1F5_F9FF)
        };
        for c in 0..3u32 {
            tables[0].ext.rich_styles.insert(
                (r, c),
                TableRichCellStyle {
                    bg_rgba: pastel_bg,
                    ..TableRichCellStyle::default()
                },
            );
        }
    }
    editor
        .session_mut()
        .doc
        .upsert_table(&tables[0])
        .expect("upsert pastel styles");

    editor.evaluate_tables().expect("eval pre-save");
    let png_before = editor.render_pages_png(&opts).expect("render before");
    assert!(
        png_before.len() >= 2,
        "expected >= 2 pages, got {}",
        png_before.len()
    );

    let saved = editor
        .flush_and_save_pages_bytes()
        .expect("save multipage table");
    let mut reopened = Editor::open_bytes_with_budget(&saved, &budget)
        .expect("reopen multipage table")
        .with_system_font_registry();
    let (rt_tables, _) = reopened.evaluate_tables().expect("eval reopened");
    assert_eq!(
        rt_tables[0].get_cell(43, 2).value,
        CellValue::Number(45_150.0)
    );

    let setup = reopened.session_mut().doc.page_setup().expect("page setup");
    let plan =
        RichTablePaginatedPlan::build(&rt_tables[0], &setup, 0.0, &budget).expect("paginated plan");
    assert!(plan.slices.len() >= 2);
    for (idx, sl) in plan.slices.iter().enumerate() {
        assert_eq!(sl.visible_rows[0], 0);
        let has_22 = sl.visible_rows.contains(&22);
        let has_24 = sl.visible_rows.contains(&24);
        assert_eq!(has_22, has_24, "vertical merge split across page slices");
        if idx + 1 < plan.slices.len() {
            assert_eq!(sl.footer_row_count, 0);
        } else {
            assert_eq!(sl.footer_row_count, 1);
        }
    }

    let png_after = reopened.render_pages_png(&opts).expect("render reopened");
    assert_eq!(png_before.len(), png_after.len());
    for (pidx, (before, after)) in png_before.iter().zip(png_after.iter()).enumerate() {
        let pm = compute_png_parity_metrics(after, before, &budget);
        assert_eq!(pm.delta_e_76, 0.0, "page {} delta_e drift", pidx + 1);
        assert_eq!(pm.pastel_fg_iou, 1.0, "page {} pastel IoU drift", pidx + 1);
        assert_eq!(
            pm.worst_tile_ssim8,
            1.0,
            "page {} worst tile SSIM drift",
            pidx + 1
        );
        assert!(
            pm.pastel_ref_ink_px > 0,
            "page {} should contain pastel/foreground pixels",
            pidx + 1
        );
    }

    let (pdf_bytes, _, _) = reopened
        .export_pdf_bytes(Some("Multi-Page Table Parity"))
        .expect("export pdf");
    let inspector = Pdf17Inspector::inspect(&pdf_bytes, &budget).expect("inspect pdf");
    assert_eq!(inspector.page_count, png_after.len());
}

#[test]
fn synthetic_roundtrip_charts_table_binding_and_chroma_regression_detection() {
    let budget = SecurityBudget::strict_default();
    let opts = RenderOptions::default().with_dpi(96);

    let mut editor = DocumentBuilder::a4_korean()
        .heading1("Chart Roundtrip And Palette Chroma Parity")
        .table(3, |t| {
            t.name("ChartSource")
                .header_row(&[
                    ("Quarter", CellAlign::Center),
                    ("Revenue", CellAlign::Right),
                    ("Margin", CellAlign::Right),
                ])
                .row_cells(vec![
                    TableCell::text("Q1"),
                    TableCell::number(1200.0),
                    TableCell::number(18.5),
                ])
                .row_cells(vec![
                    TableCell::text("Q2"),
                    TableCell::number(1750.0),
                    TableCell::number(22.0),
                ])
                .row_cells(vec![
                    TableCell::text("Q3"),
                    TableCell::number(2100.0),
                    TableCell::number(0.0),
                ])
                .formula(3, 2, "=ROUND(B4 / 80, 2)");
        })
        .chart(
            "Quarterly Revenue",
            ChartKind::ColumnClustered,
            420.0,
            220.0,
            |c| {
                c.palette(ChartPalette::PagesClassic)
                    .bind_categories("'ChartSource'::A2:A4")
                    .add_series(
                        ChartSeries::from_table_range("Revenue", "'ChartSource'::B2:B4")
                            .expect("bind revenue")
                            .with_data_labels(true),
                    );
            },
        )
        .chart(
            "Dual Axis Performance",
            ChartKind::DualAxisCombo,
            420.0,
            220.0,
            |c| {
                c.palette(ChartPalette::HighContrastAccessible)
                    .bind_categories("'ChartSource'::A2:A4")
                    .primary_y_format("$", "", 0)
                    .secondary_y_format("", "%", 1)
                    .add_series(
                        ChartSeries::from_table_range("Revenue", "'ChartSource'::B2:B4")
                            .expect("bind rev combo"),
                    )
                    .add_series(
                        ChartSeries::from_table_range("Margin", "'ChartSource'::C2:C4")
                            .expect("bind margin combo")
                            .on_secondary_axis(ComboSeriesGlyph::Line)
                            .with_smooth_curve(),
                    );
            },
        )
        .chart("Share Split", ChartKind::Pie, 300.0, 200.0, |c| {
            c.palette(ChartPalette::WarmTerracotta)
                .categories(&["Core", "Cloud", "Edge"])
                .series_values("Mix", &[50.0, 32.0, 18.0]);
        })
        .build_editor()
        .expect("build chart doc")
        .with_system_font_registry();

    let (charts_pre, _) = editor.evaluate_charts().expect("eval charts pre");
    assert_eq!(charts_pre.len(), 3);
    assert_eq!(charts_pre[1].spec.series[1].values[2], 26.25);

    let png_before = editor.render_pages_png(&opts).expect("render charts pre");
    assert!(!png_before.is_empty());

    let saved = editor.flush_and_save_pages_bytes().expect("save chart doc");
    let mut reopened = Editor::open_bytes_with_budget(&saved, &budget)
        .expect("reopen chart doc")
        .with_system_font_registry();
    let (charts_post, _) = reopened.evaluate_charts().expect("eval charts post");
    assert_eq!(charts_post.len(), 3);
    assert_eq!(charts_post[0].spec.categories, vec!["Q1", "Q2", "Q3"]);
    assert_eq!(
        charts_post[0].spec.series[0].values,
        vec![1200.0, 1750.0, 2100.0]
    );
    assert_eq!(
        charts_post[1].spec.series[1].values,
        vec![18.5, 22.0, 26.25]
    );
    assert_eq!(charts_post[2].spec.kind, ChartKind::Pie);

    let png_after = reopened
        .render_pages_png(&opts)
        .expect("render charts post");
    assert_eq!(png_before.len(), png_after.len());
    for (before, after) in png_before.iter().zip(png_after.iter()) {
        let pm = compute_png_parity_metrics(after, before, &budget);
        assert_eq!(pm.delta_e_76, 0.0);
        assert_eq!(pm.fg_delta_e, 0.0);
        assert_eq!(pm.pastel_fg_iou, 1.0);
        assert_eq!(pm.worst_tile_ssim8, 1.0);
        assert_eq!(pm.worst_tile_delta_e, 0.0);
    }

    let decoded_p0 = pgx2_image::decode_image(&png_after[0], &budget).expect("decode chart png");
    let chromatic_px = decoded_p0
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| {
            let hi = px[0].max(px[1]).max(px[2]);
            let lo = px[0].min(px[1]).min(px[2]);
            hi.saturating_sub(lo) > 40
        })
        .count();
    assert!(
        chromatic_px > 200,
        "expected vivid chromatic chart pixels, found {}",
        chromatic_px
    );

    let mut swapped_charts = reopened.session_mut().doc.charts().expect("read charts");
    swapped_charts[0].spec.palette = ChartPalette::WarmTerracotta;
    reopened
        .session_mut()
        .doc
        .upsert_chart(&swapped_charts[0])
        .expect("upsert swapped palette");
    let png_swapped = reopened
        .render_pages_png(&opts)
        .expect("render swapped palette");
    let pm_swap = compute_png_parity_metrics(&png_swapped[0], &png_before[0], &budget);
    assert!(
        pm_swap.fg_delta_e > 1.0 && pm_swap.worst_tile_delta_e > 1.0,
        "palette regression must surface in CIELAB Delta-E: {:?}",
        pm_swap
    );
}
