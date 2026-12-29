#![forbid(unsafe_code)]

//! End-to-end `pgx2::Editor` tests for compressed saves with `Properties.plist` sync,
//! Wave 2 editing APIs, and RTF/Markdown/EPUB3 options facade methods.

use pgx2::prelude::*;
use pgx2::Utf16Offset;
use pgx2_edit::{FindReplaceOptions, ParagraphSpacingIndents};
use pgx2_interop::EpubExportOptions;
use pgx2_model::ListKind;

#[test]
fn editor_compressed_save_syncs_properties_plist_and_shrinks_archive() {
    let repeated =
        "Deterministic pure-Rust IWA document paragraph text for Deflate compression. ".repeat(60);
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("Compressed Package Test")
        .paragraph(&repeated)
        .build_editor()
        .unwrap();
    editor.session_mut().doc.package.raw_assets.insert(
        "Metadata/BuildVersionHistory.plist".to_string(),
        "<plist><array><string>pgx2-compression-test-payload</string></array></plist>"
            .repeat(20)
            .into_bytes(),
    );

    let compressed = editor.save_pages_bytes_compressed().unwrap();
    let stored = editor.flush_and_save_pages_bytes().unwrap();
    assert!(compressed.starts_with(b"PK\x03\x04"));
    assert!(
        compressed.len() < stored.len(),
        "compressed {} should be smaller than stored {}",
        compressed.len(),
        stored.len()
    );

    let budget = SecurityBudget::strict_default();
    let entries = pgx2_container::read_zip_entries_with_budget(&compressed, &budget).unwrap();
    let plist_bytes = entries
        .iter()
        .find(|(k, _)| k == "Metadata/Properties.plist")
        .map(|(_, v)| v.as_slice())
        .expect("Metadata/Properties.plist must be synced");
    let plist_xml = std::str::from_utf8(plist_bytes).unwrap();
    assert!(plist_xml.contains("<key>pageCount</key>"));
    assert!(plist_xml.contains("<key>revision</key>"));
    assert!(plist_xml.contains("<key>buildVersionHistory</key>"));

    let reopened = Editor::open_bytes(&compressed).unwrap();
    assert!(reopened
        .session()
        .snapshot()
        .text
        .contains("Compressed Package Test"));
}

#[test]
fn editor_facade_wave2_editing_and_interop_roundtrip() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("Quarterly Review")
        .paragraph("Alpha alpha report line.")
        .table(2, |t| {
            t.name("Metrics")
                .header_row(&[("Name", CellAlign::Auto), ("Value", CellAlign::Right)])
                .row_cells(vec![TableCell::text("Q1"), TableCell::number(100.0)])
                .row_cells(vec![TableCell::text("Q2"), TableCell::number(200.0)]);
        })
        .build_editor()
        .unwrap();

    let count = editor
        .find_and_replace(
            "alpha",
            "beta",
            &FindReplaceOptions::default()
                .with_case_sensitive(false)
                .with_whole_word(true),
        )
        .unwrap();
    assert_eq!(count, 2);

    let kind = editor
        .toggle_list(Utf16Offset(20), ListKind::Numbered)
        .unwrap();
    assert_eq!(kind, ListKind::Numbered);
    assert_eq!(editor.indent_list(Utf16Offset(20)).unwrap(), 1);
    assert_eq!(editor.outdent_list(Utf16Offset(20)).unwrap(), 0);

    let _sid = editor
        .set_paragraph_spacing_and_indents(
            Utf16Offset(20),
            &ParagraphSpacingIndents::default().with_space_after_pt(12.0),
        )
        .unwrap();

    let hl = editor
        .add_comment(Utf16Offset(0), Utf16Offset(9), Some("QA"), "Looks good")
        .unwrap();
    assert!(editor.resolve_comment(hl, true).unwrap());
    assert!(editor.is_comment_resolved(hl).unwrap());

    editor.table_insert_row(0, 3).unwrap();
    editor
        .table_set_cell_formula(0, 3, 1, Some("=SUM(B2:B3)"))
        .unwrap();
    let (tables, stats) = editor.evaluate_tables().unwrap();
    assert_eq!(stats.evaluated_cells, 1);
    assert_eq!(tables[0].get_cell(3, 1).value, CellValue::Number(300.0));

    let (rtf, rtf_stats) = editor.export_rtf(Some("Facade RTF")).unwrap();
    assert!(rtf_stats.rtf_bytes > 100);
    let mut from_rtf = Editor::import_rtf_bytes(rtf.as_bytes()).unwrap();
    assert!(from_rtf.to_markdown().unwrap().contains("Quarterly Review"));

    let mut from_md = Editor::import_markdown("# Imported MD\n\n- item one\n- item two\n").unwrap();
    assert!(from_md.to_markdown().unwrap().contains("Imported MD"));

    let (epub, estats) = editor
        .export_epub3_bytes_with_options(
            &EpubExportOptions::default().with_author("Facade Author"),
            &SecurityBudget::strict_default(),
        )
        .unwrap();
    assert!(estats.epub_bytes > 500);
    let rep = Editor::inspect_epub3_bytes(&epub).unwrap();
    assert!(rep.valid_ocf_mimetype_header);
}
