#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-equation`: TeX/LaTeX parser, MathML bidirectional roundtrip,
//! 4-bit nibble `TEX_ATOM_SPACING_BITLUT` vs naive spacing parity across all atom/style pairs,
//! SVG emission, digest sensitivity, and adversarial depth/malformed fail-closed checks.

use pgx2_contracts::SecurityBudget;
use pgx2_equation::{
    compile_latex_equation, lookup_atom_spacing_mu_bitlut, math_node_to_mathml,
    naive_atom_spacing_mu, parse_latex_equation, parse_mathml_equation,
    render_equation_standalone_svg, AtomClass, EquationDigest64, MathStyle, MathStyleLevel,
};

#[test]
fn atom_spacing_nibble_bitlut_matches_naive_across_all_pairs_and_styles() {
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
        MathStyleLevel::Display,
        MathStyleLevel::Text,
        MathStyleLevel::Script,
        MathStyleLevel::ScriptScript,
    ];
    for &lvl in &styles {
        let st = MathStyle {
            level: lvl,
            cramped: false,
        };
        for &l in &classes {
            for &r in &classes {
                assert_eq!(
                    lookup_atom_spacing_mu_bitlut(l, r, st),
                    naive_atom_spacing_mu(l, r, st),
                    "spacing mismatch for ({:?}, {:?}, {:?})",
                    l,
                    r,
                    lvl
                );
            }
        }
    }
}

#[test]
fn latex_compile_mathml_roundtrip_and_svg_emission() {
    let budget = SecurityBudget::strict_default();
    let exprs = [
        r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        r"\sum_{k=1}^{n} k^2 = \frac{n(n+1)(2n+1)}{6}",
        r"\int_{0}^{\infty} e^{-x^2} \, dx = \frac{\sqrt{\pi}}{2}",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        r"\alpha + \beta \leq \gamma \neq \delta",
    ];

    for latex in exprs {
        let bundle = compile_latex_equation(latex, 14.0, true, 0x111827FF, &budget).unwrap();
        assert!(bundle.typeset.width_pt > 0.0);
        assert!(bundle.typeset.ascent_pt > 0.0);
        assert!(bundle.mathml.contains("<math"));

        let svg = render_equation_standalone_svg(&bundle.typeset, Some(latex), 0x111827FF);
        assert!(svg.contains("<svg") && svg.contains("</svg>"));

        let (reparsed, _, disp) = parse_mathml_equation(&bundle.mathml, &budget).unwrap();
        let re_mathml = math_node_to_mathml(&reparsed, Some(latex), disp);
        assert!(re_mathml.contains("<math"));
    }

    let d1 = EquationDigest64::compute("x^2+y^2=1", 12.0, true, 0x000000FF);
    let d2 = EquationDigest64::compute("x^2+y^2=1", 14.0, true, 0x000000FF);
    let d3 = EquationDigest64::compute("x^2+y^2=2", 12.0, true, 0x000000FF);
    assert_ne!(d1, d2);
    assert_ne!(d1, d3);
}

#[test]
fn adversarial_latex_and_mathml_nesting_bombs_fail_closed() {
    let mut tight = SecurityBudget::strict_default();
    tight = tight.with_max_xml_depth(16);
    tight = tight.with_max_equation_ast_depth(16);

    let deep_braces = format!("{}{}{}", "{".repeat(128), "x", "}".repeat(128));
    assert!(parse_latex_equation(&deep_braces, &tight).is_err());

    let deep_frac = format!("{}{}{}", r"\frac{".repeat(64), "1}{2}".repeat(64), "");
    assert!(parse_latex_equation(&deep_frac, &tight).is_err());

    let deep_mml = format!(
        "<math>{}x{}</math>",
        "<mrow>".repeat(64),
        "</mrow>".repeat(64)
    );
    assert!(parse_mathml_equation(&deep_mml, &tight).is_err());
}
