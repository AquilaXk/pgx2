#![forbid(unsafe_code)]

//! Integration tests for `pgx2-model` `ModelError` `Display`, `Error::source`, and `From`
//! conversions across all error variants and real fail-closed decoding paths.

use pgx2_calc::FormulaParseError;
use pgx2_container::ContainerError;
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::DrawableError;
use pgx2_equation::EquationError;
use pgx2_image::ImageError;
use pgx2_model::{decode_object_attribute_table, ModelError, PagesDocument};
use pgx2_wire::{ObjectId, WireError};
use std::error::Error;

#[test]
fn model_error_display_and_source_cover_all_variants() {
    let budget_err = SecurityBudget::strict_default()
        .check_xml_depth(999)
        .unwrap_err();

    let cases_with_source: Vec<(ModelError, &str)> = vec![
        (
            ModelError::from(ContainerError::InvalidZipSignature),
            "container error:",
        ),
        (
            ModelError::from(WireError::UnexpectedEof),
            "wire decode error:",
        ),
        (
            ModelError::from(ImageError::UnrecognizedSignature),
            "image codec error:",
        ),
        (
            ModelError::from(DrawableError::EmptyPath),
            "drawable geometry error:",
        ),
        (
            ModelError::from(budget_err.clone()),
            "security budget violation:",
        ),
    ];

    for (err, expected_substr) in cases_with_source {
        let msg = err.to_string();
        assert!(
            msg.contains(expected_substr),
            "expected '{}' in '{}'",
            expected_substr,
            msg
        );
        assert!(err.source().is_some(), "expected source for '{}'", msg);
    }

    let cases_without_source: Vec<(ModelError, &str)> = vec![
        (
            ModelError::FormulaSyntax("bad token".to_string()),
            "formula syntax error: bad token",
        ),
        (
            ModelError::EquationSyntax("unclosed brace".to_string()),
            "equation syntax error: unclosed brace",
        ),
        (
            ModelError::NotPagesDocument,
            "does not contain a valid .pages document",
        ),
        (ModelError::MissingBodyStorage, "missing TSWP body storage"),
        (ModelError::MissingStylesheet, "missing TSS stylesheet"),
        (
            ModelError::MissingPackageMetadata,
            "missing IWA package metadata",
        ),
        (
            ModelError::MissingFootnoteStorage(42),
            "missing footnote storage object 42",
        ),
        (ModelError::CorruptTableGraph, "corrupt TST table"),
        (
            ModelError::InvalidUtf16RunBounds {
                run_index: 12,
                utf16_len: 8,
            },
            "index 12 exceeds storage length 8",
        ),
        (
            ModelError::CyclicStyleInheritance(ObjectId(99)),
            "cyclic stylesheet inheritance at object 99",
        ),
    ];

    for (err, expected_substr) in cases_without_source {
        let msg = err.to_string();
        assert!(
            msg.contains(expected_substr),
            "expected '{}' in '{}'",
            expected_substr,
            msg
        );
        assert!(err.source().is_none(), "expected no source for '{}'", msg);
    }

    let from_formula_syntax = ModelError::from(FormulaParseError::UnclosedParen { pos: 3 });
    assert!(matches!(from_formula_syntax, ModelError::FormulaSyntax(_)));
    assert!(from_formula_syntax.to_string().contains("formula syntax"));

    let from_formula_budget = ModelError::from(FormulaParseError::Budget(budget_err.clone()));
    assert!(matches!(from_formula_budget, ModelError::Budget(_)));
    assert!(from_formula_budget.source().is_some());

    let from_eq_syntax = ModelError::from(EquationError::Syntax {
        offset: 5,
        message: "bad command".to_string(),
    });
    assert!(matches!(from_eq_syntax, ModelError::EquationSyntax(_)));
    assert!(from_eq_syntax.to_string().contains("equation syntax"));

    let from_eq_budget = ModelError::from(EquationError::Budget(budget_err));
    assert!(matches!(from_eq_budget, ModelError::Budget(_)));
    assert!(from_eq_budget.source().is_some());
}

#[test]
fn real_corrupt_inputs_produce_formatted_model_errors() {
    let zip_err = PagesDocument::open_zip_bytes(b"not a zip archive")
        .err()
        .expect("expected zip container error");
    assert!(matches!(zip_err, ModelError::Container(_)));
    assert!(zip_err.source().is_some());
    assert!(zip_err.to_string().contains("container error"));

    let attr_err = decode_object_attribute_table(&[0xFF, 0xFF, 0xFF]).unwrap_err();
    let wrapped = ModelError::from(attr_err);
    assert!(wrapped.source().is_some());
    assert!(wrapped.to_string().contains("wire decode error"));
}
