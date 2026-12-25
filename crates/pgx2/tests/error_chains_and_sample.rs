#![forbid(unsafe_code)]

//! Integration tests for `pgx2` sample document generation, fluent `RenderOptions`,
//! diagnostic conversions, and complete `Display` / `std::error::Error::source` coverage
//! across workspace error enums.

use pgx2::pgx2_calc::FormulaParseError;
use pgx2::pgx2_container::{ContainerError, DeflateError};
use pgx2::pgx2_contracts::SecurityBudget;
use pgx2::pgx2_crypto::CryptoError;
use pgx2::pgx2_drawable::DrawableError;
use pgx2::pgx2_edit::EditError;
use pgx2::pgx2_equation::EquationError;
use pgx2::pgx2_font::FontError;
use pgx2::pgx2_image::ImageError;
use pgx2::pgx2_interop::InteropError;
use pgx2::pgx2_layout::OpenTypeMetricsError;
use pgx2::pgx2_model::ModelError;
use pgx2::pgx2_pdf::PdfError;
use pgx2::pgx2_raster::RasterError;
use pgx2::pgx2_snappy::SnappyError;
use pgx2::pgx2_wire::WireError;
use pgx2::{
    build_sample_editor, build_sample_pages_bytes, EncryptedQueryError, Pgx2Diagnostic,
    RenderOptions,
};
use std::error::Error;

#[test]
fn sample_editor_and_pages_bytes_roundtrip_and_render_options() {
    let mut ed = build_sample_editor().expect("build sample editor");
    let tables = ed.inspect_tables(true).expect("inspect sample tables");
    assert_eq!(tables.table_count, 1);
    assert_eq!(tables.evaluated_formula_cells, 2);

    let charts = ed.inspect_charts(true).expect("inspect sample charts");
    assert_eq!(charts.chart_count, 1);
    assert!(charts.format_summary().contains("charts=1"));

    let eqs = ed.inspect_equations().expect("inspect sample equations");
    assert!(eqs.equation_count >= 2);
    assert!(eqs.format_summary().contains("equations="));

    let bytes = build_sample_pages_bytes().expect("build sample bytes");
    assert!(bytes.starts_with(b"PK\x03\x04"));

    let opts = RenderOptions::default()
        .with_dpi(72)
        .with_system_fonts(false)
        .with_procedural_fallback(true)
        .with_parallel_workers(0);
    assert_eq!(opts.dpi, 72);
    assert!(!opts.use_system_fonts);
    assert!(opts.force_procedural_glyphs);
    assert_eq!(opts.parallel_workers, 1);
}

#[test]
fn container_snappy_wire_calc_and_edit_error_display_and_sources() {
    let budget = SecurityBudget::strict_default()
        .check_xml_depth(999)
        .unwrap_err();

    let snappy_cases: Vec<(SnappyError, &str)> = vec![
        (SnappyError::UnexpectedEof, "unexpected end"),
        (SnappyError::VarintOverflow, "varint"),
        (
            SnappyError::DecompressedLimitExceeded {
                declared: 100,
                limit: 50,
            },
            "exceeds limit 50",
        ),
        (
            SnappyError::InvalidCopyOffset {
                offset: 12,
                output_len: 4,
            },
            "copy offset 12",
        ),
        (
            SnappyError::LengthMismatch {
                expected: 10,
                actual: 8,
            },
            "expected 10, got 8",
        ),
        (SnappyError::InvalidIwaChunkType(0xAB), "0xAB"),
        (
            SnappyError::ChunkLengthOutOfBounds {
                declared: 20,
                remaining: 5,
            },
            "exceeds 5 remaining",
        ),
    ];
    for (err, needle) in snappy_cases {
        assert!(err.to_string().contains(needle));
    }

    let wire_cases: Vec<(WireError, &str, bool)> = vec![
        (
            WireError::Snappy(SnappyError::UnexpectedEof),
            "Snappy decode error",
            true,
        ),
        (WireError::UnexpectedEof, "unexpected end", false),
        (WireError::VarintOverflow, "varint overflow", false),
        (WireError::InvalidWireType(7), "wire type 7", false),
        (WireError::ZeroFieldNumber, "field number 0", false),
        (WireError::UnmatchedGroupEnd(3), "field 3", false),
        (WireError::GroupDepthExceeded, "group nesting", false),
        (
            WireError::SubmessageDepthExceeded,
            "submessage nesting",
            false,
        ),
        (WireError::FieldCountExceeded, "field count limit", false),
        (WireError::RecordCountExceeded, "record count limit", false),
        (WireError::InvalidUtf8, "invalid UTF-8", false),
        (WireError::MissingRequiredField("id"), "field 'id'", false),
    ];
    for (err, needle, has_src) in wire_cases {
        assert!(err.to_string().contains(needle));
        assert_eq!(err.source().is_some(), has_src);
    }

    let container_cases: Vec<(ContainerError, &str, bool)> = vec![
        (ContainerError::MacOsAliasPlaceholder, "macOS alias", false),
        (
            ContainerError::EncryptedIwpv2 {
                pbkdf2_iterations: 4096,
            },
            "4096 PBKDF2",
            false,
        ),
        (
            ContainerError::LegacyIwork09Unsupported,
            "legacy '09",
            false,
        ),
        (ContainerError::InvalidZipSignature, "ZIP archive", false),
        (
            ContainerError::UnsupportedZipCompression {
                entry: "a.bin".to_string(),
                method: 99,
            },
            "method 99",
            false,
        ),
        (
            ContainerError::DeflateCorrupt {
                entry: "b.bin".to_string(),
                detail: DeflateError::UnexpectedEof,
            },
            "corrupt DEFLATE",
            true,
        ),
        (
            ContainerError::Crc32Mismatch {
                entry: "c.bin".to_string(),
                expected: 1,
                actual: 2,
            },
            "CRC-32 mismatch",
            false,
        ),
        (
            ContainerError::UnsafeEntryPath("../x".to_string()),
            "unsafe archive entry",
            false,
        ),
        (
            ContainerError::ZipLimitExceeded("too many"),
            "security limit",
            false,
        ),
        (
            ContainerError::MissingRequiredComponent("Index/Document.iwa"),
            "missing required",
            false,
        ),
        (
            ContainerError::Budget(budget.clone()),
            "budget violation",
            true,
        ),
        (ContainerError::Cancelled, "cancelled", false),
        (
            ContainerError::IoError("io".to_string()),
            "I/O error",
            false,
        ),
        (
            ContainerError::Wire(WireError::UnexpectedEof),
            "wire error",
            true,
        ),
    ];
    for (err, needle, has_src) in container_cases {
        assert!(err.to_string().contains(needle));
        assert_eq!(err.source().is_some(), has_src);
    }

    let calc_cases: Vec<(FormulaParseError, &str, bool)> = vec![
        (
            FormulaParseError::Budget(budget.clone()),
            "budget violation",
            true,
        ),
        (
            FormulaParseError::UnexpectedChar { pos: 1, ch: '@' },
            "unexpected character '@'",
            false,
        ),
        (
            FormulaParseError::UnterminatedString { pos: 2 },
            "unterminated string",
            false,
        ),
        (
            FormulaParseError::UnterminatedTableQuote { pos: 3 },
            "quoted table qualifier",
            false,
        ),
        (
            FormulaParseError::ExpectedExpression { pos: 4 },
            "expected formula expression",
            false,
        ),
        (
            FormulaParseError::UnclosedParen { pos: 5 },
            "unclosed parenthesis",
            false,
        ),
        (
            FormulaParseError::UnclosedArrayBrace { pos: 6 },
            "array literal brace",
            false,
        ),
        (
            FormulaParseError::RaggedArrayLiteral {
                expected_cols: 3,
                got_cols: 2,
            },
            "expected 3 columns, got 2",
            false,
        ),
        (
            FormulaParseError::InvalidRangeEndpoint {
                detail: "bad".to_string(),
            },
            "invalid cell range",
            false,
        ),
        (
            FormulaParseError::TrailingTokens { pos: 9 },
            "trailing tokens",
            false,
        ),
    ];
    for (err, needle, has_src) in calc_cases {
        assert!(err.to_string().contains(needle));
        assert_eq!(err.source().is_some(), has_src);
    }

    let edit_cases: Vec<(EditError, &str, bool)> = vec![
        (
            EditError::Model(ModelError::NotPagesDocument),
            "document model error",
            true,
        ),
        (EditError::InvalidUtf16Boundary(3), "surrogate pair", false),
        (EditError::InvalidUtf8Boundary(5), "char boundary", false),
        (
            EditError::InvertedRange { start: 8, end: 2 },
            "inverted edit range [8, 2)",
            false,
        ),
        (
            EditError::ProtectedFootnoteInRange { anchor_utf16: 4 },
            "protected footnote anchor",
            false,
        ),
        (EditError::TableIndexOutOfBounds(9), "out of bounds", false),
    ];
    for (err, needle, has_src) in edit_cases {
        assert!(err.to_string().contains(needle));
        assert_eq!(err.source().is_some(), has_src);
    }
}

#[test]
fn cross_crate_error_sources_and_pgx2_diagnostics_cover_all_arms() {
    let budget = SecurityBudget::strict_default()
        .check_xml_depth(999)
        .unwrap_err();

    assert!(CryptoError::Budget(budget.clone()).source().is_some());
    assert!(CryptoError::EmptyPassword.source().is_none());

    assert!(EquationError::Budget(budget.clone()).source().is_some());
    assert!(EquationError::Syntax {
        offset: 0,
        message: "x".to_string()
    }
    .source()
    .is_none());

    assert!(ImageError::Budget(budget.clone()).source().is_some());
    assert!(ImageError::UnrecognizedSignature.source().is_none());

    assert!(RasterError::Budget(budget.clone()).source().is_some());
    assert!(RasterError::Image(ImageError::UnrecognizedSignature)
        .source()
        .is_some());
    assert!(RasterError::Drawable(DrawableError::EmptyPath)
        .source()
        .is_some());
    assert!(RasterError::InvalidDpi(0).source().is_none());

    assert!(PdfError::Budget(budget.clone()).source().is_some());
    assert!(PdfError::Image(ImageError::UnrecognizedSignature)
        .source()
        .is_some());
    assert!(PdfError::Drawable(DrawableError::EmptyPath)
        .source()
        .is_some());
    assert!(PdfError::EmptyScene.source().is_none());

    assert!(OpenTypeMetricsError::Font(FontError::EmptyTtcCollection)
        .source()
        .is_some());
    assert!(OpenTypeMetricsError::Io("io".to_string())
        .source()
        .is_none());

    let interop_cases: Vec<(InteropError, bool)> = vec![
        (InteropError::Budget(budget), true),
        (
            InteropError::Container(ContainerError::InvalidZipSignature),
            true,
        ),
        (InteropError::Model(ModelError::NotPagesDocument), true),
        (
            InteropError::Equation(EquationError::Syntax {
                offset: 1,
                message: "e".to_string(),
            }),
            true,
        ),
        (InteropError::Image(ImageError::UnrecognizedSignature), true),
        (InteropError::MalformedXml("bad".to_string()), false),
        (InteropError::MissingArchivePart("p".to_string()), false),
        (InteropError::InvalidEpubContainer("e".to_string()), false),
    ];
    for (err, has_src) in interop_cases {
        assert!(!err.to_string().is_empty());
        assert_eq!(err.source().is_some(), has_src);
    }

    let enc_crypto = EncryptedQueryError::Crypto(CryptoError::InvalidPassword);
    assert!(enc_crypto.source().is_some());
    let enc_model = EncryptedQueryError::Model(ModelError::NotPagesDocument);
    assert!(enc_model.source().is_some());

    let d1 = Pgx2Diagnostic::from(ContainerError::DeflateCorrupt {
        entry: "x.iwa".to_string(),
        detail: DeflateError::UnexpectedEof,
    });
    assert!(d1.message.contains("unexpected EOF"));
    let d2 = Pgx2Diagnostic::from(ContainerError::Cancelled);
    assert!(d2.message.contains("cancelled"));
    let d3 = Pgx2Diagnostic::from(WireError::InvalidUtf8);
    assert!(d3.message.contains("invalid UTF-8"));
    let d4 = Pgx2Diagnostic::from(ModelError::CorruptTableGraph);
    assert!(d4.message.contains("corrupt TST"));
    let d5 = Pgx2Diagnostic::from(EditError::TableIndexOutOfBounds(2));
    assert!(d5.message.contains("table index 2"));
}

#[test]
fn extract_quicklook_thumbnail_bytes_enforces_caller_security_budget() {
    let zip = pgx2_container::write_stored_zip(&[
        ("Index/Document.iwa".to_string(), vec![1u8, 2, 3, 4]),
        (
            "QuickLook/Thumbnail.jpg".to_string(),
            vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10],
        ),
    ])
    .expect("build zip");

    let ok_budget = SecurityBudget::strict_default();
    let thumb = pgx2::Editor::extract_quicklook_thumbnail_bytes(&zip, &ok_budget)
        .expect("extract thumbnail within default budget");
    assert_eq!(thumb, Some(vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]));

    let tight_budget = SecurityBudget::strict_default().with_max_zip_entries(1);
    let err = pgx2::Editor::extract_quicklook_thumbnail_bytes(&zip, &tight_budget)
        .expect_err("tight zip-entry budget must reject multi-entry archive");
    assert!(
        err.message.contains("ZIP")
            || err.message.contains("budget")
            || err.code.starts_with("PGX2-"),
        "unexpected diagnostic: {:?}",
        err
    );
}
