#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-corpus`: deterministic structure-aware fuzzing campaign,
//! differential real `.pages` corpus audit, and structured `CorpusAuditError` fail-closed paths.

use pgx2_corpus::*;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn splitmix64_prng_is_deterministic_and_bounds_modulo() {
    let mut a = SplitMix64::new(0xDEAD_BEEF);
    let mut b = SplitMix64::new(0xDEAD_BEEF);
    for _ in 0..32 {
        assert_eq!(a.next_u64(), b.next_u64());
    }
    assert_eq!(a.next_usize(0), 0);
    assert_eq!(a.next_usize(1), 0);
    for _ in 0..32 {
        assert!(a.next_usize(12) < 12);
    }
}

#[test]
fn deterministic_fuzz_campaign_covers_all_twelve_operators_with_zero_panics() {
    let sample = repo_root().join("fixtures/samples/formatting.pages");
    let seed_bytes = std::fs::read(&sample).unwrap();
    let sum1 = run_deterministic_fuzz_campaign(2026_1225, 48, &seed_bytes);
    let sum2 = run_deterministic_fuzz_campaign(2026_1225, 48, &seed_bytes);
    assert_eq!(sum1, sum2);
    assert_eq!(sum1.total_cases, 48);
    assert_eq!(sum1.panic_count, 0);
    assert!(sum1.fail_closed_rejections > 0);
    for count in sum1.operator_counts {
        assert!(count > 0);
    }
    assert_eq!(MutationOperator::ALL_12.len(), 12);
}

#[test]
fn real_pages_differential_audit_passes_on_fixtures_and_rejects_corrupt_bytes() {
    let sample = repo_root().join("fixtures/samples/formatting.pages");
    let raw = std::fs::read(&sample).unwrap();
    let report = audit_real_pages_differential("formatting.pages", &raw).unwrap();
    assert_eq!(report.sample_name, "formatting.pages");
    assert!(report.structural_roundtrip_ok);
    assert!(report.structural_ast_roundtrip_ok);
    assert!(report.edit_undo_exact_match);
    assert!(report.docx_roundtrip_ok);
    assert!(report.docx_ordered_para_pct >= ORDERED_PARAGRAPH_MIN_MATCH_PCT);

    let err = audit_real_pages_differential("bad.pages", b"not a pages archive").unwrap_err();
    assert!(!err.to_string().is_empty());
}

#[test]
fn ordered_structural_ast_audit_verifies_rich_document_elements_strictly() {
    use pgx2::prelude::*;

    let italic_span = Span {
        text: "italic ".to_string(),
        bold: false,
        italic: true,
        underline: false,
        url: None,
    };
    let mut rich_ed = DocumentBuilder::a4_korean()
        .header_footer("AST Audit Header", "AST Audit Footer")
        .heading1("Primary Section Heading")
        .heading2("Secondary Subsection")
        .rich_paragraph(vec![
            Span::plain("Opening "),
            Span::bold("bold "),
            italic_span,
            Span::link("reference", "https://example.org/pgx2-ast"),
        ])
        .bullet_list(&["First ordered list entry", "Second ordered list entry"])
        .table(2, |t| {
            t.header_row(&[("Metric", CellAlign::Auto), ("Value", CellAlign::Right)])
                .row_strings(&["Latency", "12ms"])
                .row_strings(&["Accuracy", "99.9%"]);
        })
        .paragraph_with_footnote(
            "Closing paragraph with ",
            "Structured footnote body",
            " verification.",
            TextAlignment::Left,
        )
        .build_editor()
        .unwrap();

    let budget = SecurityBudget::strict_default();
    let before = capture_structural_ast_snapshot(&mut rich_ed);
    assert!(before.paragraphs.len() >= 5);
    assert!(before.heading_levels.len() >= 2);
    assert!(before.formatting.bold_runs >= 1);
    assert!(before.formatting.italic_runs >= 1);
    assert!(before.formatting.underline_runs >= 1);
    assert!(!before.formatting.font_size_pts_tenths.is_empty());
    assert_eq!(before.tables.len(), 1);
    assert_eq!(before.tables[0].rows, 3);
    assert_eq!(before.tables[0].cols, 2);
    assert!(before.tables[0].cell_texts.iter().any(|c| c == "99.9%"));
    assert_eq!(before.list_items.len(), 2);
    assert_eq!(
        before.headers_footers,
        vec![
            "AST Audit Header".to_string(),
            "AST Audit Footer".to_string()
        ]
    );
    assert_eq!(before.footnotes.len(), 1);
    assert_eq!(
        before.hyperlinks,
        vec!["https://example.org/pgx2-ast".to_string()]
    );

    let ast_rt =
        verify_structural_ast_roundtrip_editor("rich_ast.pages", &mut rich_ed, &budget).unwrap();
    assert!(ast_rt.is_exact_match(), "exact AST mismatch: {:?}", ast_rt);
    assert!(ast_rt.is_interop_structurally_valid());

    let mut reordered = before.clone();
    reordered.paragraphs.reverse();
    let diff_reordered = compare_structural_ast(&before, &reordered);
    assert!(!diff_reordered.paragraph_sequence_exact);
    assert!(!diff_reordered.is_exact_match());
    assert!(diff_reordered.ordered_paragraph_match_pct < 100);
}

#[test]
fn run_level_ast_audit_rejects_every_single_run_style_and_text_mutation() {
    use pgx2::prelude::*;

    let italic_span = Span {
        text: "italic ".to_string(),
        bold: false,
        italic: true,
        underline: false,
        url: None,
    };
    let mut rich_ed = DocumentBuilder::a4_korean()
        .rich_paragraph(vec![
            Span::plain("Alpha "),
            Span::bold("Beta "),
            italic_span,
            Span::link("Gamma", "https://example.org/run-audit"),
        ])
        .paragraph_with_footnote(
            "Footnote anchor ",
            "Run footnote body",
            " tail.",
            TextAlignment::Left,
        )
        .build_editor()
        .unwrap();

    let baseline = capture_structural_ast_snapshot(&mut rich_ed);
    assert_eq!(baseline.paragraph_runs.len(), baseline.paragraphs.len());
    let total_runs: usize = baseline.paragraph_runs.iter().map(|p| p.runs.len()).sum();
    assert!(
        total_runs >= 5,
        "expected multi-run AST, got {}",
        total_runs
    );

    let all_runs: Vec<&StyledRunAst> = baseline
        .paragraph_runs
        .iter()
        .flat_map(|p| p.runs.iter())
        .collect();
    assert!(all_runs.iter().any(|r| r.bold && r.text.contains("Beta")));
    assert!(all_runs
        .iter()
        .any(|r| r.italic && r.text.contains("italic")));
    assert!(all_runs.iter().any(|r| {
        r.hyperlink_url.as_deref() == Some("https://example.org/run-audit")
            && r.text.contains("Gamma")
    }));
    assert!(all_runs.iter().any(|r| r.footnote_marker == Some(1)));

    let identical = compare_structural_ast(&baseline, &baseline);
    assert!(identical.runs_exact);
    assert!(identical.first_run_mismatch.is_none());
    assert!(identical.is_exact_match());

    type RunMutator = (&'static str, fn(&mut StyledRunAst));
    let mutations: [RunMutator; 12] = [
        ("text", |r| r.text.push('!')),
        ("font_family", |r| r.font_family = "Courier".to_string()),
        ("font_size_tenths", |r| {
            r.font_size_tenths = r.font_size_tenths.wrapping_add(10)
        }),
        ("bold", |r| r.bold = !r.bold),
        ("italic", |r| r.italic = !r.italic),
        ("underline", |r| r.underline = !r.underline),
        ("strikethrough", |r| r.strikethrough = !r.strikethrough),
        ("color_rgba", |r| {
            r.color_rgba = Some(match r.color_rgba {
                Some([255, 0, 0, 255]) => [0, 0, 255, 255],
                _ => [255, 0, 0, 255],
            });
        }),
        ("superscript", |r| r.superscript = !r.superscript),
        ("subscript", |r| r.subscript = !r.subscript),
        ("hyperlink_url", |r| {
            r.hyperlink_url = Some("https://example.org/tampered".to_string());
        }),
        ("footnote_marker", |r| r.footnote_marker = Some(99)),
    ];

    for (field_name, mutate) in mutations {
        let mut mutated = baseline.clone();
        let target_run = &mut mutated.paragraph_runs[0].runs[0];
        mutate(target_run);
        let diff = compare_structural_ast(&baseline, &mutated);
        assert!(
            !diff.runs_exact,
            "mutation '{}' should fail runs_exact",
            field_name
        );
        assert!(
            !diff.is_exact_match(),
            "mutation '{}' should fail is_exact_match",
            field_name
        );
        let msg = diff
            .first_run_mismatch
            .as_deref()
            .expect("expected descriptive mismatch message");
        assert!(
            msg.contains(field_name),
            "expected mismatch '{}' to name field '{}'",
            msg,
            field_name
        );
    }
}
