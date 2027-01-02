#![forbid(unsafe_code)]

//! P1-5 tests for `pgx2-equation`: OpenType `MATH` table `MathConstants` parser,
//! pluggable `MathFontMetrics` hook, calibrated fallback glyph widths, radical roof &
//! `\mroot` degree layout, MathML attribute completeness (`mspace`, `mstyle`, `mfrac`,
//! `mi`, `mo`, `mmultiscripts`, `mtable`), LaTeX style switches / font macros / sizing
//! delimiters, and adversarial fail-closed budget & clamping guards.

use pgx2_contracts::SecurityBudget;
use pgx2_equation::{
    compile_latex_equation, compile_latex_equation_with_metrics, compile_mathml_equation,
    compile_mathml_equation_with_metrics, parse_latex_equation, parse_mathml_equation,
    render_equation_standalone_svg, typeset_math_node_with_metrics, EquationError,
    EquationPrimitive, MathFontMetrics, MathTableConstants,
};

fn build_valid_sfnt_math_table(upem: u16) -> Vec<u8> {
    let const_off: u16 = 10;
    let total_len = (const_off as usize) + 214;
    let mut buf = vec![0u8; total_len];

    buf[0..2].copy_from_slice(&1u16.to_be_bytes());
    buf[2..4].copy_from_slice(&0u16.to_be_bytes());
    buf[4..6].copy_from_slice(&const_off.to_be_bytes());
    buf[6..8].copy_from_slice(&0u16.to_be_bytes());
    buf[8..10].copy_from_slice(&0u16.to_be_bytes());

    let c = const_off as usize;
    buf[c..c + 2].copy_from_slice(&73i16.to_be_bytes());
    buf[c + 2..c + 4].copy_from_slice(&55i16.to_be_bytes());
    buf[c + 4..c + 6].copy_from_slice(&(upem * 2).to_be_bytes());
    buf[c + 6..c + 8].copy_from_slice(&(((upem as f32) * 1.65) as u16).to_be_bytes());

    let write_rec = |b: &mut [u8], rec_idx: usize, val: i16, dev_off: u16| {
        let off = c + 8 + rec_idx * 4;
        b[off..off + 2].copy_from_slice(&val.to_be_bytes());
        b[off + 2..off + 4].copy_from_slice(&dev_off.to_be_bytes());
    };

    let scale = |em: f32| -> i16 { (em * (upem as f32)).round() as i16 };
    write_rec(&mut buf, 1, scale(0.25), 0);
    write_rec(&mut buf, 4, scale(0.21), 0);
    write_rec(&mut buf, 7, scale(0.41), 0);
    write_rec(&mut buf, 8, scale(0.32), 0);
    write_rec(&mut buf, 11, scale(0.20), 0);
    write_rec(&mut buf, 14, scale(0.16), 0);
    write_rec(&mut buf, 16, scale(0.16), 0);
    write_rec(&mut buf, 22, scale(0.18), 0);
    write_rec(&mut buf, 28, scale(0.58), 0);
    write_rec(&mut buf, 29, scale(0.68), 0);
    write_rec(&mut buf, 30, scale(0.50), 0);
    write_rec(&mut buf, 31, scale(0.62), 0);
    write_rec(&mut buf, 32, scale(0.07), 0);
    write_rec(&mut buf, 33, scale(0.12), 0);
    write_rec(&mut buf, 34, scale(0.05), 0);
    write_rec(&mut buf, 35, scale(0.07), 0);
    write_rec(&mut buf, 36, scale(0.12), 0);
    write_rec(&mut buf, 37, scale(0.25), 0);
    write_rec(&mut buf, 38, scale(0.11), 0);
    write_rec(&mut buf, 39, scale(0.13), 0);
    write_rec(&mut buf, 42, scale(0.12), 0);
    write_rec(&mut buf, 45, scale(0.06), 0);
    write_rec(&mut buf, 46, scale(0.09), 0);
    write_rec(&mut buf, 47, scale(0.048), 0);
    write_rec(&mut buf, 48, scale(0.04), 0);
    write_rec(&mut buf, 49, scale(0.15), 0);
    write_rec(&mut buf, 50, scale(-0.55), 0);

    buf[c + 212..c + 214].copy_from_slice(&60i16.to_be_bytes());
    buf
}

#[test]
fn opentype_math_table_parser_extracts_exact_constants_and_fails_closed_on_malformed() {
    let budget = SecurityBudget::strict_default();
    let bytes = build_valid_sfnt_math_table(1000);
    let parsed = MathTableConstants::parse_sfnt_math_table(&bytes, 1000, &budget).unwrap();

    assert!((parsed.script_percent_scale_down - 0.73).abs() < 1e-4);
    assert!((parsed.script_script_percent_scale_down - 0.55).abs() < 1e-4);
    assert!((parsed.axis_height_em - 0.25).abs() < 1e-3);
    assert!((parsed.fraction_rule_thickness_em - 0.05).abs() < 1e-3);
    assert!((parsed.fraction_numerator_display_style_shift_up_em - 0.68).abs() < 1e-3);
    assert!((parsed.radical_vertical_gap_em - 0.06).abs() < 1e-3);
    assert!((parsed.radical_rule_thickness_em - 0.048).abs() < 1e-3);
    assert!((parsed.radical_kern_after_degree_em - (-0.55)).abs() < 1e-3);
    assert!((parsed.radical_degree_bottom_raise_percent - 0.60).abs() < 1e-4);

    assert!(MathTableConstants::parse_sfnt_math_table(&bytes, 0, &budget).is_err());
    assert!(MathTableConstants::parse_sfnt_math_table(&bytes[..8], 1000, &budget).is_err());
    assert!(MathTableConstants::parse_sfnt_math_table(&bytes[..100], 1000, &budget).is_err());

    let mut bad_ver = bytes.clone();
    bad_ver[0..2].copy_from_slice(&2u16.to_be_bytes());
    assert!(MathTableConstants::parse_sfnt_math_table(&bad_ver, 1000, &budget).is_err());

    let mut bad_const_off = bytes.clone();
    bad_const_off[4..6].copy_from_slice(&4u16.to_be_bytes());
    assert!(MathTableConstants::parse_sfnt_math_table(&bad_const_off, 1000, &budget).is_err());

    let mut bad_dev_off = bytes.clone();
    bad_dev_off[10 + 8 + 4 + 2..10 + 8 + 4 + 4].copy_from_slice(&9999u16.to_be_bytes());
    assert!(MathTableConstants::parse_sfnt_math_table(&bad_dev_off, 1000, &budget).is_err());

    let mut bad_pct = bytes.clone();
    bad_pct[10..12].copy_from_slice(&150i16.to_be_bytes());
    assert!(MathTableConstants::parse_sfnt_math_table(&bad_pct, 1000, &budget).is_err());

    let mut bad_deg_pct = bytes.clone();
    bad_deg_pct[10 + 212..10 + 214].copy_from_slice(&(-5i16).to_be_bytes());
    assert!(MathTableConstants::parse_sfnt_math_table(&bad_deg_pct, 1000, &budget).is_err());

    let tiny_budget = SecurityBudget::strict_default().with_max_entry_bytes(64);
    let budget_err = MathTableConstants::parse_sfnt_math_table(&bytes, 1000, &tiny_budget);
    assert!(matches!(budget_err, Err(EquationError::Budget(_))));
}

struct WideCustomMetrics {
    constants: MathTableConstants,
    glyph_em: f32,
}

impl MathFontMetrics for WideCustomMetrics {
    fn math_constants(&self) -> MathTableConstants {
        self.constants
    }

    fn glyph_advance_em(&self, _ch: char, _italic: bool, _bold: bool) -> Option<f32> {
        Some(self.glyph_em)
    }
}

#[test]
fn custom_math_font_metrics_hook_drives_advances_and_rule_geometry() {
    let budget = SecurityBudget::strict_default();
    let default_eq =
        compile_latex_equation(r"\frac{a+b}{c+d}", 12.0, true, 0x1111_11FF, &budget).unwrap();

    let custom_constants = MathTableConstants {
        fraction_rule_thickness_em: 0.20,
        ..MathTableConstants::default()
    };
    let wide_metrics = WideCustomMetrics {
        constants: custom_constants,
        glyph_em: 1.15,
    };

    let custom_eq = compile_latex_equation_with_metrics(
        r"\frac{a+b}{c+d}",
        12.0,
        true,
        0x1111_11FF,
        &wide_metrics,
        &budget,
    )
    .unwrap();

    assert!(custom_eq.typeset.width_pt > default_eq.typeset.width_pt * 1.4);
    let custom_rule = custom_eq
        .typeset
        .primitives
        .iter()
        .find_map(|p| match p {
            EquationPrimitive::RuleLine { thickness_pt, .. } => Some(*thickness_pt),
            _ => None,
        })
        .expect("fraction rule");
    assert!((custom_rule - 2.4).abs() < 0.05);

    let ast = parse_latex_equation("x + y", &budget).unwrap();
    let ts = typeset_math_node_with_metrics(&ast, 12.0, false, 0x0000_00FF, &wide_metrics);
    assert!(ts.width_pt > 36.0);

    let mml_eq = compile_mathml_equation_with_metrics(
        "<math><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &wide_metrics,
        &budget,
    )
    .unwrap();
    assert!(mml_eq.typeset.width_pt > 36.0);
}

#[test]
fn calibrated_fallback_widths_and_radical_roof_geometry() {
    let budget = SecurityBudget::strict_default();
    let narrow = compile_latex_equation("iii", 12.0, false, 0x0000_00FF, &budget).unwrap();
    let medium = compile_latex_equation("xxx", 12.0, false, 0x0000_00FF, &budget).unwrap();
    let wide = compile_latex_equation("WWW", 12.0, false, 0x0000_00FF, &budget).unwrap();
    assert!(narrow.typeset.width_pt < medium.typeset.width_pt);
    assert!(medium.typeset.width_pt < wide.typeset.width_pt);

    let iota = compile_latex_equation(r"\iota", 12.0, false, 0x0000_00FF, &budget).unwrap();
    let omega = compile_latex_equation(r"\omega", 12.0, false, 0x0000_00FF, &budget).unwrap();
    assert!(iota.typeset.width_pt < omega.typeset.width_pt);

    let epq = compile_latex_equation(
        r"E(P, Q) = \frac{\sum_{i=1}^{N} (2\mu_i\nu_i + c_1)}{\sqrt{N(\sigma^2 + c_2)}}",
        10.6,
        true,
        0x1E29_3BFF,
        &budget,
    )
    .unwrap();
    assert!(
        epq.typeset.total_height_pt < 42.0,
        "E(P, Q) total_height_pt={:.2}pt",
        epq.typeset.total_height_pt
    );
    let plain_x = compile_latex_equation("x", 12.0, false, 0x0000_00FF, &budget).unwrap();
    let sqrt_x = compile_latex_equation(r"\sqrt{x}", 12.0, false, 0x0000_00FF, &budget).unwrap();
    assert!(
        sqrt_x.typeset.ascent_pt - plain_x.typeset.ascent_pt < 3.6,
        "radical roof padding should stay bounded (delta={:.2}pt)",
        sqrt_x.typeset.ascent_pt - plain_x.typeset.ascent_pt
    );
    let tight_rad = WideCustomMetrics {
        constants: MathTableConstants {
            radical_vertical_gap_em: 0.05,
            radical_extra_ascender_em: 0.02,
            ..MathTableConstants::default()
        },
        glyph_em: 0.50,
    };
    let sqrt_tight = compile_latex_equation_with_metrics(
        r"\sqrt{x}",
        12.0,
        false,
        0x0000_00FF,
        &tight_rad,
        &budget,
    )
    .unwrap();
    assert!(sqrt_tight.typeset.ascent_pt < sqrt_x.typeset.ascent_pt);

    let mroot =
        compile_latex_equation(r"\sqrt[3]{x + y}", 12.0, true, 0x0000_00FF, &budget).unwrap();
    let mroot_wide_deg =
        compile_latex_equation(r"\sqrt[n+1]{x + y}", 12.0, true, 0x0000_00FF, &budget).unwrap();
    assert!(mroot_wide_deg.typeset.width_pt > mroot.typeset.width_pt);
}

#[test]
fn mathml_mspace_units_named_spaces_and_adversarial_clamping() {
    let budget = SecurityBudget::strict_default();
    let base = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let thin = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mspace width=\"thinmathspace\"/><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let thick = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mspace width=\"veryverythickmathspace\"/><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let pt_space = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mspace width=\"18pt\"/><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let px_space = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mspace width=\"24px\"/><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let ex_space = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mspace width=\"4ex\"/><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();

    assert!(thin.typeset.width_pt > base.typeset.width_pt + 1.5);
    assert!(thick.typeset.width_pt > thin.typeset.width_pt + 1.5);
    assert!((pt_space.typeset.width_pt - px_space.typeset.width_pt).abs() < 0.05);
    assert!(ex_space.typeset.width_pt > base.typeset.width_pt + 15.0);

    let huge_em = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mspace width=\"9999999em\" height=\"999999em\"/><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(huge_em.typeset.width_pt.is_finite());
    assert!(huge_em.typeset.width_pt <= 270.0);
    assert!(huge_em.typeset.total_height_pt <= 140.0);

    let huge_pt = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mspace width=\"1e30pt\"/><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(huge_pt.typeset.width_pt.is_finite());
    assert!(huge_pt.typeset.width_pt <= 270.0);
}

#[test]
fn mathml_mstyle_mfrac_bevelled_linethickness_and_mi_variants() {
    let budget = SecurityBudget::strict_default();

    let styled = compile_mathml_equation(
        "<math><mstyle mathsize=\"150%\" mathcolor=\"#2563EB\" mathbackground=\"#FEF08A\" mathvariant=\"bold\" displaystyle=\"true\"><mi>x</mi></mstyle></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(matches!(
        styled.typeset.primitives.first(),
        Some(EquationPrimitive::RuleLine {
            color_rgba: 0xFEF0_8AFF,
            ..
        })
    ));
    let glyph = styled
        .typeset
        .primitives
        .iter()
        .find_map(|p| match p {
            EquationPrimitive::GlyphRun {
                font_size_pt,
                bold,
                color_rgba,
                ..
            } => Some((*font_size_pt, *bold, *color_rgba)),
            _ => None,
        })
        .expect("styled glyph");
    assert!((glyph.0 - 18.0).abs() < 0.1);
    assert!(glyph.1);
    assert_eq!(glyph.2, 0x2563_EBFF);

    let bevelled = compile_mathml_equation(
        "<math><mfrac bevelled=\"true\"><mi>a</mi><mi>b</mi></mfrac></math>",
        14.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(bevelled.mathml.contains("bevelled=\"true\""));
    assert!(bevelled
        .typeset
        .primitives
        .iter()
        .any(|p| matches!(p, EquationPrimitive::VectorPath { .. })));
    assert!(!bevelled
        .typeset
        .primitives
        .iter()
        .any(|p| matches!(p, EquationPrimitive::RuleLine { .. })));

    let thick_frac = compile_mathml_equation(
        "<math><mfrac linethickness=\"2.5pt\"><mi>a</mi><mi>b</mi></mfrac></math>",
        14.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let rule_t = thick_frac
        .typeset
        .primitives
        .iter()
        .find_map(|p| match p {
            EquationPrimitive::RuleLine { thickness_pt, .. } => Some(*thickness_pt),
            _ => None,
        })
        .expect("thick fraction rule");
    assert!((rule_t - 2.5).abs() < 0.05);

    for (variant, expected_sample) in [
        ("normal", "A"),
        ("italic", "A"),
        ("bold", "A"),
        ("bold-italic", "A"),
        ("sans-serif", "A"),
        ("monospace", "A"),
        ("double-struck", "𝔸"),
        ("script", "𝒜"),
        ("fraktur", "𝔄"),
    ] {
        let mml = format!("<math><mi mathvariant=\"{}\">A</mi></math>", variant);
        let compiled = compile_mathml_equation(&mml, 12.0, 0x0000_00FF, &budget).unwrap();
        assert!(compiled
            .mathml
            .contains(&format!("mathvariant=\"{}\"", variant)));
        let svg = render_equation_standalone_svg(&compiled.typeset, None, 96);
        assert!(
            svg.contains(expected_sample),
            "variant={} expected {} in SVG",
            variant,
            expected_sample
        );
    }
}

#[test]
fn mathml_mo_attrs_mmultiscripts_and_mtable_attributes() {
    let budget = SecurityBudget::strict_default();

    let tight_mo = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mo lspace=\"0em\" rspace=\"0em\">+</mo><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let wide_mo = compile_mathml_equation(
        "<math><mrow><mi>a</mi><mo lspace=\"1.0em\" rspace=\"1.0em\">+</mo><mi>b</mi></mrow></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(wide_mo.typeset.width_pt > tight_mo.typeset.width_pt + 20.0);

    let big_op = compile_mathml_equation(
        "<math display=\"block\"><mo largeop=\"true\">∑</mo></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let small_op = compile_mathml_equation(
        "<math display=\"block\"><mo largeop=\"false\">∑</mo></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(big_op.typeset.total_height_pt > small_op.typeset.total_height_pt * 1.25);

    let movable_false = compile_mathml_equation(
        "<math display=\"block\"><munderover><mo movablelimits=\"false\">∑</mo><mi>i</mi><mi>n</mi></munderover></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(movable_false.typeset.total_height_pt > 20.0);

    let multi = compile_mathml_equation(
        "<math><mmultiscripts><mi>X</mi><mi>a</mi><mi>b</mi><none/><mi>c</mi><mprescripts/><mn>92</mn><mn>238</mn></mmultiscripts></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(multi.mathml.contains("<mmultiscripts>"));
    assert!(multi.mathml.contains("<mprescripts/>"));
    assert!(multi.mathml.contains("<none/>"));
    let x_pos = multi
        .typeset
        .primitives
        .iter()
        .find_map(|p| match p {
            EquationPrimitive::GlyphRun { x_pt, text, .. } if text == "X" => Some(*x_pt),
            _ => None,
        })
        .expect("base X");
    let pre_pos = multi
        .typeset
        .primitives
        .iter()
        .find_map(|p| match p {
            EquationPrimitive::GlyphRun { x_pt, text, .. } if text == "238" => Some(*x_pt),
            _ => None,
        })
        .expect("pre 238");
    let post_pos = multi
        .typeset
        .primitives
        .iter()
        .find_map(|p| match p {
            EquationPrimitive::GlyphRun { x_pt, text, .. } if text == "c" => Some(*x_pt),
            _ => None,
        })
        .expect("post c");
    assert!(pre_pos < x_pos && x_pos < post_pos);

    let tight_tbl = compile_mathml_equation(
        "<math><mtable columnalign=\"left right\" rowalign=\"top bottom\" columnspacing=\"0.2em\" rowspacing=\"0.1em\"><mtr><mtd><mi>a</mi></mtd><mtd><mi>bbbb</mi></mtd></mtr><mtr><mtd><mi>cccc</mi></mtd><mtd><mi>d</mi></mtd></mtr></mtable></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let wide_tbl = compile_mathml_equation(
        "<math><mtable columnalign=\"left right\" rowalign=\"top bottom\" columnspacing=\"2.5em\" rowspacing=\"1.5em\"><mtr><mtd><mi>a</mi></mtd><mtd><mi>bbbb</mi></mtd></mtr><mtr><mtd><mi>cccc</mi></mtd><mtd><mi>d</mi></mtd></mtr></mtable></math>",
        12.0,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(wide_tbl.typeset.width_pt > tight_tbl.typeset.width_pt + 20.0);
    assert!(wide_tbl.typeset.total_height_pt > tight_tbl.typeset.total_height_pt + 12.0);
    assert!(wide_tbl.mathml.contains("columnalign=\"left right\""));
    assert!(wide_tbl.mathml.contains("rowalign=\"top bottom\""));

    let tiny_depth = SecurityBudget::strict_default().with_max_equation_ast_depth(8);
    let mut deep_ms = String::from("<mi>x</mi>");
    for _ in 0..16 {
        deep_ms = format!(
            "<mmultiscripts>{}<mi>a</mi><mi>b</mi><mprescripts/><mi>c</mi><mi>d</mi></mmultiscripts>",
            deep_ms
        );
    }
    let deep_xml = format!("<math>{}</math>", deep_ms);
    let err = parse_mathml_equation(&deep_xml, &tiny_depth);
    assert!(matches!(err, Err(EquationError::Budget(_))));
}

#[test]
fn latex_style_switches_text_math_variants_and_sizing_delimiters() {
    let budget = SecurityBudget::strict_default();

    let norm_frac = compile_latex_equation(
        r"\frac{\sum_{i=1}^n i}{2}",
        12.0,
        false,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let disp_frac = compile_latex_equation(
        r"\frac{\displaystyle \sum_{i=1}^n i}{2}",
        12.0,
        false,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    assert!(disp_frac.typeset.total_height_pt > norm_frac.typeset.total_height_pt);

    let sc = compile_latex_equation(
        r"x + {\scriptstyle y} + {\scriptscriptstyle z}",
        14.0,
        true,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let size_of = |ch: &str| -> f32 {
        sc.typeset
            .primitives
            .iter()
            .find_map(|p| match p {
                EquationPrimitive::GlyphRun {
                    text, font_size_pt, ..
                } if text == ch => Some(*font_size_pt),
                _ => None,
            })
            .unwrap()
    };
    assert!(size_of("x") > size_of("y"));
    assert!(size_of("y") > size_of("z"));

    let styled_tex = compile_latex_equation(
        r"\textbf{bold} + \textit{ital} + \mathrm{d} + \mathbf{v} + \mathbb{R} + \mathcal{L} + \mathfrak{g}",
        12.0,
        true,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let has_bold_text = styled_tex.typeset.primitives.iter().any(|p| {
        matches!(
            p,
            EquationPrimitive::GlyphRun {
                text,
                bold: true,
                ..
            } if text == "bold"
        )
    });
    let has_italic_text = styled_tex.typeset.primitives.iter().any(|p| {
        matches!(
            p,
            EquationPrimitive::GlyphRun {
                text,
                italic: true,
                ..
            } if text == "ital"
        )
    });
    let svg = render_equation_standalone_svg(&styled_tex.typeset, None, 96);
    assert!(has_bold_text);
    assert!(has_italic_text);
    assert!(svg.contains('ℝ'));
    assert!(svg.contains('ℒ'));
    assert!(svg.contains('𝔤'));

    let b1 = compile_latex_equation(r"\bigl( x \bigr)", 12.0, true, 0x0000_00FF, &budget).unwrap();
    let b2 = compile_latex_equation(r"\Bigl( x \Bigr)", 12.0, true, 0x0000_00FF, &budget).unwrap();
    let b3 =
        compile_latex_equation(r"\biggl[ x \biggr]", 12.0, true, 0x0000_00FF, &budget).unwrap();
    let b4 =
        compile_latex_equation(r"\Biggl\{ x \Biggr\}", 12.0, true, 0x0000_00FF, &budget).unwrap();
    assert!(b1.typeset.total_height_pt < b2.typeset.total_height_pt);
    assert!(b2.typeset.total_height_pt < b3.typeset.total_height_pt);
    assert!(b3.typeset.total_height_pt < b4.typeset.total_height_pt);
    assert!(
        b4.typeset
            .primitives
            .iter()
            .filter(|p| matches!(p, EquationPrimitive::VectorPath { .. }))
            .count()
            >= 2
    );
}
