#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-equation`: LaTeX & MathML3 parsing, AST budgets,
//! symbol lookup, styled Unicode mapping, Knuth-TeX box layout, matrices, radicals, and SVG output.

use pgx2_contracts::SecurityBudget;
use pgx2_equation::*;

#[test]
fn strip_outer_math_delimiters_detects_inline_and_display_modes() {
    assert_eq!(strip_outer_math_delimiters("$x+1$"), ("x+1", Some(false)));
    assert_eq!(
        strip_outer_math_delimiters("$$E=mc^2$$"),
        ("E=mc^2", Some(true))
    );
    assert_eq!(
        strip_outer_math_delimiters(r"\(a+b\)"),
        ("a+b", Some(false))
    );
    assert_eq!(strip_outer_math_delimiters(r"\[a+b\]"), ("a+b", Some(true)));
    assert_eq!(strip_outer_math_delimiters("x^2"), ("x^2", None));
}

#[test]
fn latex_symbol_lookup_resolves_greek_operators_relations_and_arrows() {
    for (cmd, expected_glyph) in [
        ("alpha", "α"),
        ("beta", "β"),
        ("Gamma", "Γ"),
        ("Omega", "Ω"),
        ("sum", "∑"),
        ("int", "∫"),
        ("infty", "∞"),
        ("leq", "≤"),
        ("geq", "≥"),
        ("neq", "≠"),
        ("rightarrow", "→"),
        ("Rightarrow", "⇒"),
        ("partial", "∂"),
        ("nabla", "∇"),
        ("times", "×"),
        ("cdot", "·"),
    ] {
        let sym = lookup_latex_symbol(cmd).unwrap_or_else(|| panic!("missing symbol {}", cmd));
        assert_eq!(sym.unicode, expected_glyph);
    }
    assert!(TEX_SYMBOL_TABLE.len() >= 100);
    assert!(lookup_latex_symbol("nonexistent_cmd_xyz").is_none());
}

#[test]
fn styled_unicode_mapping_transforms_math_font_variants() {
    let bb = map_styled_unicode_string("RNZ", MathFontVariant::BlackboardBold);
    assert!(bb.contains('ℝ') || bb.contains('ℕ') || bb.contains('ℤ'));
    let cal = map_styled_unicode_string("ABC", MathFontVariant::Calligraphic);
    assert_ne!(cal, "ABC");
    let rm = map_styled_unicode_string("abc", MathFontVariant::Roman);
    assert_eq!(rm, "abc");
}

#[test]
fn compile_latex_quadratic_formula_produces_mathml_and_standalone_svg() {
    let budget = SecurityBudget::strict_default();
    let tex = r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}";
    let bundle = compile_latex_equation(tex, 14.0, true, 0xFF11_1827, &budget).unwrap();
    assert!(bundle.typeset.width_pt > 40.0);
    assert!(bundle.typeset.total_height_pt > 12.0);
    assert!(bundle.typeset.ascent_pt > 0.0);
    assert!(bundle.mathml.contains("<mfrac>"));
    assert!(bundle.mathml.contains("<msqrt>"));
    assert!(bundle.mathml.contains("<msup>"));

    let svg = render_equation_standalone_svg(&bundle.typeset, Some(tex), 96);
    assert!(svg.contains("<svg"));
    assert!(svg.contains("</svg>"));
    let grp = render_equation_group_svg(&bundle.typeset, 10.0, 20.0, 96);
    assert!(grp.contains("<g"));
    let base = render_equation_at_baseline_svg(&bundle.typeset, 10.0, 40.0, 96);
    assert!(base.contains("<g"));
}

#[test]
fn compile_latex_handles_nth_root_scripts_big_operators_and_limits() {
    let budget = SecurityBudget::strict_default();
    let tex = r"\sum_{i=1}^{n} \sqrt[3]{x_i^2 + y_i^2} = \int_{0}^{\infty} e^{-t}\,dt";
    let bundle = compile_latex_equation(tex, 12.0, true, 0xFF00_0000, &budget).unwrap();
    assert!(bundle.mathml.contains("<mroot>"));
    assert!(bundle.mathml.contains("<munderover>") || bundle.mathml.contains("<msubsup>"));
    assert!(bundle.typeset.width_pt > 60.0);
}

#[test]
fn compile_latex_handles_all_matrix_and_cases_environments() {
    let budget = SecurityBudget::strict_default();
    for env in [
        "matrix", "pmatrix", "bmatrix", "Bmatrix", "vmatrix", "Vmatrix", "cases",
    ] {
        let tex = format!(r"\begin{{{env}}} a & b \\ c & d \end{{{env}}}");
        let bundle = compile_latex_equation(&tex, 12.0, true, 0xFF1F_2328, &budget).unwrap();
        assert!(
            bundle.mathml.contains("<mtable>"),
            "env={} missing mtable",
            env
        );
        assert!(bundle.typeset.width_pt > 15.0);
        assert!(bundle.typeset.total_height_pt > 15.0);
    }
}

#[test]
fn compile_latex_handles_stretchy_delimiters_accents_and_text_macros() {
    let budget = SecurityBudget::strict_default();
    let tex = r"\left( \frac{\hat{x} + \vec{y} + \bar{z} + \tilde{w}}{1 + \text{norm}} \right)";
    let bundle = compile_latex_equation(tex, 13.0, true, 0xFF1F_2328, &budget).unwrap();
    assert!(bundle.mathml.contains("<mover"));
    assert!(bundle.mathml.contains("<mtext>norm</mtext>"));
    assert!(bundle.typeset.width_pt > 40.0);
}

#[test]
fn compile_latex_handles_overbrace_underbrace_binom_and_colors() {
    let budget = SecurityBudget::strict_default();
    let tex = r"\binom{n}{k} + \color{#2563eb}{\overbrace{a+b+c}^{3}} + \underbrace{x+y}_{2}";
    let bundle = compile_latex_equation(tex, 12.0, true, 0xFF00_0000, &budget).unwrap();
    assert!(bundle.typeset.width_pt > 40.0);
    assert!(!bundle.typeset.primitives.is_empty());
}

#[test]
fn mathml_roundtrip_parses_and_compiles_without_latex_annotation() {
    let budget = SecurityBudget::strict_default();
    let mml = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\">\
               <mrow><mi>E</mi><mo>=</mo><mfrac><mrow><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></mrow>\
               <msqrt><mn>1</mn><mo>-</mo><msup><mi>v</mi><mn>2</mn></msup></msqrt></mfrac></mrow></math>";
    let bundle = compile_mathml_equation(mml, 14.0, 0xFF11_1111, &budget).unwrap();
    assert!(bundle.typeset.width_pt > 20.0);
    assert!(bundle.mathml.contains("<mfrac>"));
    assert!(bundle.mathml.contains("<msqrt>"));
}

#[test]
fn mathml_with_latex_annotation_prefers_annotation_and_preserves_digest() {
    let budget = SecurityBudget::strict_default();
    let b1 = compile_latex_equation(r"\alpha + \beta", 12.0, false, 0xFF00_0000, &budget).unwrap();
    let b2 = compile_mathml_equation(&b1.mathml, 12.0, 0xFF00_0000, &budget).unwrap();
    assert_eq!(b1.digest, b2.digest);
    assert_eq!(b2.latex_source, r"\alpha + \beta");
}

#[test]
fn equation_digest_changes_on_source_size_mode_or_color() {
    let d0 = EquationDigest64::compute("x+1", 12.0, false, 0xFF00_0000);
    let d1 = EquationDigest64::compute("x+2", 12.0, false, 0xFF00_0000);
    let d2 = EquationDigest64::compute("x+1", 14.0, false, 0xFF00_0000);
    let d3 = EquationDigest64::compute("x+1", 12.0, true, 0xFF00_0000);
    let d4 = EquationDigest64::compute("x+1", 12.0, false, 0xFF00_00FF);
    assert_ne!(d0, d1);
    assert_ne!(d0, d2);
    assert_ne!(d0, d3);
    assert_ne!(d0, d4);
}

#[test]
fn latex_parser_enforces_ast_depth_and_node_budgets_fail_closed() {
    let mut tiny_depth = SecurityBudget::strict_default();
    tiny_depth = tiny_depth.with_max_equation_ast_depth(4);
    let deep = format!("{}{}{}", "{".repeat(12), "x", "}".repeat(12));
    assert!(parse_latex_equation(&deep, &tiny_depth).is_err());

    let mut tiny_nodes = SecurityBudget::strict_default();
    tiny_nodes = tiny_nodes.with_max_equation_nodes(8);
    let wide = "a+b+c+d+e+f+g+h+i+j+k+l";
    assert!(parse_latex_equation(wide, &tiny_nodes).is_err());
}

#[test]
fn mathml_escaping_and_svg_delimiter_and_radical_paths() {
    assert_eq!(
        escape_mathml_text("a < b & c > d"),
        "a &lt; b &amp; c &gt; d"
    );
    let rad = build_radical_sign_svg_path(0.0, 0.0, 20.0, 8.0, 30.0);
    assert!(rad.contains('M') && rad.contains('L'));
    for delim in [
        DelimiterKind::ParenL,
        DelimiterKind::ParenR,
        DelimiterKind::BracketL,
        DelimiterKind::BracketR,
        DelimiterKind::BraceL,
        DelimiterKind::BraceR,
        DelimiterKind::Pipe,
        DelimiterKind::DoublePipe,
    ] {
        let p = build_stretchy_delimiter_svg_path(delim, 0.0, 0.0, 8.0, 36.0)
            .expect("stretchy delimiter path");
        assert!(!p.is_empty());
    }
}

#[test]
fn atom_spacing_bitlut_matches_naive_across_all_math_styles() {
    let classes = [
        AtomClass::Ord,
        AtomClass::Op,
        AtomClass::Bin,
        AtomClass::Rel,
        AtomClass::Open,
        AtomClass::Close,
        AtomClass::Punct,
        AtomClass::Inner,
    ];
    let styles = [
        MathStyle::DISPLAY,
        MathStyle::TEXT,
        MathStyle {
            level: MathStyleLevel::Script,
            cramped: false,
        },
        MathStyle {
            level: MathStyleLevel::ScriptScript,
            cramped: true,
        },
    ];
    for &a in &classes {
        for &b in &classes {
            for &st in &styles {
                assert_eq!(
                    lookup_atom_spacing_mu_bitlut(a, b, st),
                    naive_atom_spacing_mu(a, b, st)
                );
            }
        }
    }
}

#[test]
fn ascii_math_char_classification_distinguishes_operators_relations_and_ordinaries() {
    assert_eq!(classify_ascii_math_char('+').0, AtomClass::Bin);
    assert_eq!(classify_ascii_math_char('=').0, AtomClass::Rel);
    assert_eq!(classify_ascii_math_char('(').0, AtomClass::Open);
    assert_eq!(classify_ascii_math_char(')').0, AtomClass::Close);
    assert_eq!(classify_ascii_math_char(',').0, AtomClass::Punct);
    assert_eq!(classify_ascii_math_char('x').0, AtomClass::Ord);
}

#[test]
fn display_style_fractions_are_taller_than_inline_text_style() {
    let budget = SecurityBudget::strict_default();
    let tex = r"\frac{x^2 + 1}{y^2 + 1}";
    let disp = compile_latex_equation(tex, 12.0, true, 0xFF00_0000, &budget).unwrap();
    let inl = compile_latex_equation(tex, 12.0, false, 0xFF00_0000, &budget).unwrap();
    assert!(disp.typeset.total_height_pt >= inl.typeset.total_height_pt);
}

#[test]
fn mathml_empty_base_superscript_merges_and_display_integral_scales_tall() {
    let budget = SecurityBudget::strict_default();
    let mml = r#"<math display="block">
      <mrow>
        <msubsup>
          <mo stretchy="false">∫</mo>
          <mrow><mo>-</mo><mi>∞</mi></mrow>
          <mrow><mi>∞</mi></mrow>
        </msubsup>
        <msup>
          <mi>e</mi>
          <mrow><mo>-</mo><mi>x</mi><msup><mrow/><mrow><mn>2</mn></mrow></msup></mrow>
        </msup>
      </mrow>
    </math>"#;
    let compiled = compile_mathml_equation(mml, 11.0, 0x0000_00FF, &budget).unwrap();
    assert!(compiled.typeset.total_height_pt > 24.0);
    let svg = render_equation_standalone_svg(&compiled.typeset, None, 96);
    assert!(svg.contains("STIXGeneral"));
    assert!(svg.contains('∫'));
}

#[test]
fn ascii_minus_renders_as_unicode_math_minus_and_integral_limits_stay_compact() {
    let budget = SecurityBudget::strict_default();
    let compiled = compile_latex_equation(
        r"\int_{-\infty}^{\infty} e^{-x^2} dx = \sqrt{\pi}",
        11.0,
        true,
        0x0000_00FF,
        &budget,
    )
    .unwrap();
    let svg = render_equation_standalone_svg(&compiled.typeset, None, 96);
    assert!(svg.contains('\u{2212}'));
    assert!(compiled.typeset.width_pt < 95.0);

    let paren = compile_latex_equation(r"f(x) = -x", 11.0, false, 0x0000_00FF, &budget).unwrap();
    let paren_svg = render_equation_standalone_svg(&paren.typeset, None, 96);
    assert!(paren_svg.contains('\u{2212}'));
    assert!(paren.typeset.width_pt < 55.0);
}

#[test]
fn mathml_munderover_movablelimits_in_fraction_and_empty_mroot_degree() {
    let budget = SecurityBudget::strict_default();
    let mml = r#"<math display="block">
      <mfrac>
        <mrow>
          <munderover>
            <mo>∑</mo>
            <mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow>
            <mi>N</mi>
          </munderover>
          <msub><mi>x</mi><mi>i</mi></msub>
        </mrow>
        <mroot><mi>N</mi><mrow/></mroot>
      </mfrac>
    </math>"#;
    let compiled = compile_mathml_equation(mml, 9.0, 0x0000_00FF, &budget).unwrap();
    assert!(
        compiled.typeset.total_height_pt < 48.0,
        "movablelimits summation inside mfrac must stay compact (got {:.2}pt)",
        compiled.typeset.total_height_pt
    );
    let svg = render_equation_standalone_svg(&compiled.typeset, None, 96);
    assert!(svg.contains('∑'));
    assert!(svg.contains('N'));
}
