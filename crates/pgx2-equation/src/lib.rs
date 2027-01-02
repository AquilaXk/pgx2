#![forbid(unsafe_code)]

//! LaTeX and MathML3 parser, Knuth-TeX box/glue typesetter, and SVG equation emitter.
//!
//! ```
//! use pgx2_contracts::SecurityBudget;
//! use pgx2_equation::{compile_latex_equation, render_equation_standalone_svg};
//!
//! let budget = SecurityBudget::strict_default();
//! let eq = compile_latex_equation(r"E = mc^2", 14.0, true, 0x0F17_2AFF, &budget)
//!     .expect("compile latex");
//! assert!(eq.mathml.contains("<math"));
//! assert!(render_equation_standalone_svg(&eq.typeset, None, 0x0F17_2AFF).contains("<svg"));
//! ```

mod latex_parser;
mod math_table;
mod mathml;
mod svg_renderer;
mod symbols;
mod tex_box_layout;

pub use latex_parser::EquationError;
#[doc(hidden)]
pub use latex_parser::MathNode;
#[doc(hidden)]
pub use latex_parser::{
    parse_latex_equation, strip_outer_math_delimiters, ColumnAlign, DelimiterSize, MathLength,
    MatrixEnvKind, MultiScriptPair, RowAlign, StyleOverrideAttrs, TableLayoutAttrs,
};
#[doc(hidden)]
pub use math_table::{FallbackMathFontMetrics, MathFontMetrics, MathTableConstants};
#[doc(hidden)]
pub use mathml::{escape_mathml_text, math_node_to_mathml, parse_mathml_equation};
#[doc(hidden)]
pub use svg_renderer::render_equation_standalone_svg;
#[doc(hidden)]
pub use svg_renderer::{render_equation_at_baseline_svg, render_equation_group_svg};
#[doc(hidden)]
pub use symbols::{
    build_radical_sign_svg_path, build_stretchy_delimiter_svg_path, classify_ascii_math_char,
    lookup_latex_symbol, map_styled_unicode_string, AccentKind, AtomClass, DelimiterKind,
    MathFontVariant, ResolvedTexSymbol, TEX_SYMBOL_TABLE,
};
#[doc(hidden)]
pub use tex_box_layout::TypesetEquation;
#[doc(hidden)]
pub use tex_box_layout::{
    lookup_atom_spacing_mu_bitlut, naive_atom_spacing_mu, typeset_math_node,
    typeset_math_node_with_metrics, EquationPrimitive, LocalMathCmd, MathStyle, MathStyleLevel,
    TEX_ATOM_SPACING_BITLUT,
};

use pgx2_contracts::{fnv1a64_fingerprint, SecurityBudget};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(hidden)]
pub struct EquationDigest64(pub u64);

impl EquationDigest64 {
    pub fn compute(source: &str, font_size_pt: f32, display_mode: bool, color_rgba: u32) -> Self {
        let mut buf = Vec::with_capacity(source.len() + 16);
        buf.extend_from_slice(source.as_bytes());
        buf.push(0x1F);
        buf.extend_from_slice(&font_size_pt.to_bits().to_le_bytes());
        buf.push(if display_mode { 1 } else { 0 });
        buf.extend_from_slice(&color_rgba.to_le_bytes());
        Self(fnv1a64_fingerprint(&buf))
    }
}

mod facade_exports {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    #[non_exhaustive]
    pub struct CompiledEquationBundle {
        pub digest: EquationDigest64,
        pub latex_source: String,
        pub mathml: String,
        pub ast: MathNode,
        pub typeset: TypesetEquation,
    }
}

pub use facade_exports::CompiledEquationBundle;

#[doc(hidden)]
pub fn compile_latex_equation(
    latex: &str,
    base_font_size_pt: f32,
    display_mode_default: bool,
    color_rgba: u32,
    budget: &SecurityBudget,
) -> Result<CompiledEquationBundle, EquationError> {
    let fallback = FallbackMathFontMetrics::default();
    compile_latex_equation_with_metrics(
        latex,
        base_font_size_pt,
        display_mode_default,
        color_rgba,
        &fallback,
        budget,
    )
}

#[doc(hidden)]
pub fn compile_latex_equation_with_metrics(
    latex: &str,
    base_font_size_pt: f32,
    display_mode_default: bool,
    color_rgba: u32,
    metrics: &dyn MathFontMetrics,
    budget: &SecurityBudget,
) -> Result<CompiledEquationBundle, EquationError> {
    budget.validate()?;
    let (clean_body, delim_disp) = strip_outer_math_delimiters(latex);
    let disp = delim_disp.unwrap_or(display_mode_default);
    let ast = parse_latex_equation(clean_body, budget)?;
    let mathml = math_node_to_mathml(&ast, Some(clean_body), disp);
    let typeset =
        typeset_math_node_with_metrics(&ast, base_font_size_pt, disp, color_rgba, metrics);
    let digest = EquationDigest64::compute(clean_body, base_font_size_pt, disp, color_rgba);
    Ok(CompiledEquationBundle {
        digest,
        latex_source: clean_body.to_string(),
        mathml,
        ast,
        typeset,
    })
}

#[doc(hidden)]
pub fn compile_mathml_equation(
    mathml_xml: &str,
    base_font_size_pt: f32,
    color_rgba: u32,
    budget: &SecurityBudget,
) -> Result<CompiledEquationBundle, EquationError> {
    let fallback = FallbackMathFontMetrics::default();
    compile_mathml_equation_with_metrics(
        mathml_xml,
        base_font_size_pt,
        color_rgba,
        &fallback,
        budget,
    )
}

#[doc(hidden)]
pub fn compile_mathml_equation_with_metrics(
    mathml_xml: &str,
    base_font_size_pt: f32,
    color_rgba: u32,
    metrics: &dyn MathFontMetrics,
    budget: &SecurityBudget,
) -> Result<CompiledEquationBundle, EquationError> {
    budget.validate()?;
    let (mml_ast, tex_opt, disp) = parse_mathml_equation(mathml_xml, budget)?;
    let latex_src = tex_opt.unwrap_or_default();
    let ast = if !latex_src.trim().is_empty() {
        parse_latex_equation(&latex_src, budget).unwrap_or(mml_ast)
    } else {
        mml_ast
    };
    let canonical_mml = math_node_to_mathml(
        &ast,
        if latex_src.is_empty() {
            None
        } else {
            Some(latex_src.as_str())
        },
        disp,
    );
    let typeset =
        typeset_math_node_with_metrics(&ast, base_font_size_pt, disp, color_rgba, metrics);
    let key_src = if latex_src.is_empty() {
        canonical_mml.as_str()
    } else {
        latex_src.as_str()
    };
    let digest = EquationDigest64::compute(key_src, base_font_size_pt, disp, color_rgba);
    Ok(CompiledEquationBundle {
        digest,
        latex_source: latex_src,
        mathml: canonical_mml,
        ast,
        typeset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_knuth_8x8_atom_spacing_bitlut_matches_naive_across_all_256_states() {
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
        for &st in &styles {
            for &lc in &classes {
                for &rc in &classes {
                    assert_eq!(
                        lookup_atom_spacing_mu_bitlut(lc, rc, st),
                        naive_atom_spacing_mu(lc, rc, st),
                        "mismatch for ({:?}, {:?}) in {:?}",
                        lc,
                        rc,
                        st
                    );
                }
            }
        }
    }

    #[test]
    fn test_quadratic_integral_matrix_cases_and_bidirectional_mathml() {
        let budget = SecurityBudget::strict_default();
        let quad = compile_latex_equation(
            r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
            14.0,
            true,
            0x0F17_2AFF,
            &budget,
        )
        .unwrap();
        assert!(quad.typeset.width_pt > 45.0);
        assert!(quad.typeset.ascent_pt > quad.typeset.descent_pt);
        assert!(quad.typeset.baseline_shift_pt < 0.0);
        assert!(quad.mathml.contains("<mfrac>"));
        assert!(quad.mathml.contains("<msqrt>"));
        assert!(quad.mathml.contains("application/x-tex"));

        let svg = render_equation_standalone_svg(&quad.typeset, Some(&quad.latex_source), 144);
        assert!(svg.contains("class=\"pgx2-eq-rule\""));
        assert!(svg.contains("class=\"pgx2-eq-path\""));

        let from_mml = compile_mathml_equation(&quad.mathml, 14.0, 0x0F17_2AFF, &budget).unwrap();
        assert_eq!(from_mml.latex_source, quad.latex_source);
        assert!((from_mml.typeset.width_pt - quad.typeset.width_pt).abs() < 2.0);

        let mat = compile_latex_equation(
            r"\mathbf{A} = \begin{pmatrix} \alpha_{11} & \beta_{12} \\ \gamma_{21} & \sum_{k=1}^{n} k^2 \end{pmatrix}, \quad f(x) = \begin{cases} \text{양수} & x \ge 0 \\ 0 & x < 0 \end{cases}",
            12.0,
            true,
            0x0F17_2AFF,
            &budget,
        )
        .unwrap();
        assert!(mat.mathml.contains("<mtable>"));
        assert!(mat.mathml.contains("양수"));
        let mat_svg = render_equation_standalone_svg(&mat.typeset, None, 96);
        assert!(mat_svg.contains("양수"));
        assert!(mat_svg.contains("∑"));
    }

    #[test]
    fn test_equation_security_budgets_b019_and_b020() {
        let mut b19 = SecurityBudget::strict_default();
        b19 = b19.with_max_equation_ast_depth(5);
        let deep = r"\frac{\frac{\frac{\frac{1}{2}}{3}}{4}}{5}";
        let err19 = parse_latex_equation(deep, &b19).unwrap_err();
        match err19 {
            EquationError::Budget(bv) => assert_eq!(bv.code(), "PGX2-B019"),
            other => panic!("expected PGX2-B019, got {:?}", other),
        }

        let mut b20 = SecurityBudget::strict_default();
        b20 = b20.with_max_equation_nodes(8);
        let many = "a + b + c + d + e + f + g + h + i + j";
        let err20 = parse_latex_equation(many, &b20).unwrap_err();
        match err20 {
            EquationError::Budget(bv) => assert_eq!(bv.code(), "PGX2-B020"),
            other => panic!("expected PGX2-B020, got {:?}", other),
        }
    }
}
