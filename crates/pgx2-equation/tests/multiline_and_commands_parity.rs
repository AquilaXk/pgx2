#![forbid(unsafe_code)]

//! Wave 2 parity tests for `pgx2-equation`: multi-line environments (`cases`, `aligned`,
//! `align`, `gather`), `\binom`, `\overset`, `\underset`, `\stackrel`, `\boxed`, `\color`/
//! `\textcolor`, `\phantom`, `\cancel`, height-matched `\left`...`\right` stretchy delimiters,
//! MathML3 round-trip, and fail-closed deeply-nested / malformed input rejection.

use pgx2_contracts::SecurityBudget;
use pgx2_equation::{
    compile_latex_equation, compile_mathml_equation, render_equation_standalone_svg, EquationError,
    EquationPrimitive,
};

#[test]
fn multiline_environments_cases_aligned_align_and_gather_layout_geometry() {
    let budget = SecurityBudget::strict_default();

    let single = compile_latex_equation(r"a = b", 14.0, true, 0x0F17_2AFF, &budget).unwrap();

    let cases = compile_latex_equation(
        r"|x| = \begin{cases} x & x \ge 0 \\ -x & x < 0 \end{cases}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(cases.typeset.total_height_pt > single.typeset.total_height_pt * 1.6);
    assert!(cases.mathml.contains("<mtable>"));
    assert!(cases.mathml.contains("stretchy=\"true\""));

    let aligned = compile_latex_equation(
        r"\begin{aligned} a + b &= c \\ d &= e + f \end{aligned}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(aligned.typeset.total_height_pt > single.typeset.total_height_pt * 1.6);
    assert!(aligned.mathml.contains("<mtable>"));

    let align_env = compile_latex_equation(
        r"\begin{align} x^2 + y^2 &= r^2 \\ x &= r\cos\theta \end{align}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(align_env.typeset.total_height_pt > single.typeset.total_height_pt * 1.6);

    let gather = compile_latex_equation(
        r"\begin{gather} E = mc^2 \\ F = ma \\ p = mv \end{gather}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(gather.typeset.total_height_pt > aligned.typeset.total_height_pt * 1.15);
    assert!(gather.mathml.contains("<mtable>"));
    let gather_svg = render_equation_standalone_svg(&gather.typeset, None, 96);
    assert!(gather_svg.contains("<svg"));
}

#[test]
fn binom_overset_underset_stackrel_boxed_color_phantom_and_cancel() {
    let budget = SecurityBudget::strict_default();

    let binom = compile_latex_equation(r"\binom{n}{k}", 14.0, true, 0x0F17_2AFF, &budget).unwrap();
    assert!(binom.mathml.contains("linethickness=\"0\""));
    assert!(
        binom
            .typeset
            .primitives
            .iter()
            .filter(|p| matches!(p, EquationPrimitive::VectorPath { .. }))
            .count()
            >= 2
    );

    let overset = compile_latex_equation(
        r"A \overset{\text{def}}{=} B \underset{n \to \infty}{\longrightarrow} C \stackrel{?}{=} D",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(overset.mathml.contains("<mover>"));
    assert!(overset.mathml.contains("<munder>"));
    assert!(overset.typeset.ascent_pt > 12.0);
    assert!(overset.typeset.descent_pt > 5.0);

    let stacked = compile_latex_equation(
        r"\overset{b}{\underset{a}{X}}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(stacked.mathml.contains("<munderover>"));

    let plain_x = compile_latex_equation(r"x + 1", 14.0, true, 0x0F17_2AFF, &budget).unwrap();
    let boxed_x =
        compile_latex_equation(r"\boxed{x + 1}", 14.0, true, 0x0F17_2AFF, &budget).unwrap();
    assert!(boxed_x.typeset.width_pt > plain_x.typeset.width_pt + 2.0);
    assert!(boxed_x.typeset.total_height_pt > plain_x.typeset.total_height_pt + 2.0);
    assert!(boxed_x.mathml.contains("<menclose notation=\"box\">"));
    assert!(boxed_x
        .typeset
        .primitives
        .iter()
        .any(|p| matches!(p, EquationPrimitive::VectorPath { .. })));

    let colored = compile_latex_equation(
        r"\textcolor{red}{x} + \color{#16A34A}{y} + \textcolor{#0af}{z}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(colored.mathml.contains("mathcolor=\"#DC2626\""));
    assert!(colored.mathml.contains("mathcolor=\"#16A34A\""));
    assert!(colored.mathml.contains("mathcolor=\"#00AAFF\""));

    let phantom =
        compile_latex_equation(r"\phantom{x + 1}", 14.0, true, 0x0F17_2AFF, &budget).unwrap();
    assert!((phantom.typeset.width_pt - plain_x.typeset.width_pt).abs() < 0.01);
    assert!(phantom.typeset.primitives.is_empty());
    assert!(phantom.mathml.contains("<mphantom>"));

    let hphantom =
        compile_latex_equation(r"\hphantom{x + 1}", 14.0, true, 0x0F17_2AFF, &budget).unwrap();
    assert!((hphantom.typeset.width_pt - plain_x.typeset.width_pt).abs() < 0.01);
    assert!(hphantom.typeset.primitives.is_empty());

    let vphantom =
        compile_latex_equation(r"\vphantom{\frac{a}{b}}", 14.0, true, 0x0F17_2AFF, &budget)
            .unwrap();
    assert!(vphantom.typeset.width_pt <= 4.1);
    assert!(vphantom.typeset.total_height_pt > plain_x.typeset.total_height_pt);
    assert!(vphantom.typeset.primitives.is_empty());

    let cancel = compile_latex_equation(
        r"\cancel{x} + \bcancel{y} + \xcancel{z}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();
    assert!(cancel.mathml.contains("updiagonalstrike"));
    assert!(cancel.mathml.contains("downdiagonalstrike"));
    assert!(
        cancel
            .typeset
            .primitives
            .iter()
            .filter(|p| matches!(p, EquationPrimitive::VectorPath { .. }))
            .count()
            >= 3
    );

    let pure_mml = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><menclose notation=\"box\"><mi>x</mi></menclose><mphantom><mi>y</mi></mphantom><menclose notation=\"updiagonalstrike\"><mi>z</mi></menclose></mrow></math>";
    let roundtrip = compile_mathml_equation(pure_mml, 14.0, 0x0F17_2AFF, &budget).unwrap();
    assert!(roundtrip.mathml.contains("<menclose notation=\"box\">"));
    assert!(roundtrip.mathml.contains("<mphantom>"));
    assert!(roundtrip
        .mathml
        .contains("<menclose notation=\"updiagonalstrike\">"));
}

#[test]
fn stretchy_left_right_delimiters_scale_to_match_tall_subexpressions() {
    let budget = SecurityBudget::strict_default();

    let short =
        compile_latex_equation(r"\left( x \right)", 14.0, true, 0x0F17_2AFF, &budget).unwrap();
    let tall = compile_latex_equation(
        r"\left[ \frac{\frac{a}{b} + c}{\frac{d}{e} + f} \right]",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    )
    .unwrap();

    assert!(tall.typeset.total_height_pt > short.typeset.total_height_pt * 2.0);
    let tall_paths: Vec<&str> = tall
        .typeset
        .primitives
        .iter()
        .filter_map(|p| match p {
            EquationPrimitive::VectorPath { path_d, .. } => Some(path_d.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(tall_paths.len(), 2);
}

#[test]
fn malformed_and_deeply_nested_environments_fail_closed() {
    let budget = SecurityBudget::strict_default();

    let unclosed_env = compile_latex_equation(
        r"\begin{gather} a = b \\ c = d",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    );
    assert!(matches!(unclosed_env, Err(EquationError::Syntax { .. })));

    let unknown_env = compile_latex_equation(
        r"\begin{unknownenv} x \end{unknownenv}",
        14.0,
        true,
        0x0F17_2AFF,
        &budget,
    );
    assert!(matches!(unknown_env, Err(EquationError::Syntax { .. })));

    let unclosed_boxed = compile_latex_equation(r"\boxed{x + 1", 14.0, true, 0x0F17_2AFF, &budget);
    assert!(matches!(unclosed_boxed, Err(EquationError::Syntax { .. })));

    let tiny = SecurityBudget::strict_default().with_max_equation_ast_depth(6);
    let mut nested = String::from("x");
    for _ in 0..12 {
        nested = format!(r"\begin{{gather}} {} \end{{gather}}", nested);
    }
    let err = compile_latex_equation(&nested, 14.0, true, 0x0F17_2AFF, &tiny);
    assert!(matches!(err, Err(EquationError::Budget(_))));

    let mut deep_boxed = String::from("x");
    for _ in 0..12 {
        deep_boxed = format!(r"\boxed{{{}}}", deep_boxed);
    }
    let err2 = compile_latex_equation(&deep_boxed, 14.0, true, 0x0F17_2AFF, &tiny);
    assert!(matches!(err2, Err(EquationError::Budget(_))));
}
