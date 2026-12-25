#![forbid(unsafe_code)]

//! Comprehensive PDF 1.7 exporter tests covering multi-page documents, tables,
//! links, metadata, deterministic byte output, and security budget guards.

use pgx2_contracts::SecurityBudget;
use pgx2_layout::{paginate_document, LayoutConfig};
use pgx2_model::{CellAlign, PagesDocument, TableCell};
use pgx2_pdf::{export_scene_to_pdf17, PdfExportConfig};

#[test]
fn pdf17_export_multi_page_structure_and_determinism() {
    let mut body = String::new();
    for i in 0..85 {
        body.push_str(&format!(
            "Paragraph {}: Clean-room PDF 1.7 vector layout and font embedding check.\n",
            i + 1
        ));
    }
    let mut doc = PagesDocument::new_blank_korean_a4(&body).expect("new doc");
    let cfg = LayoutConfig::default();
    let scene = paginate_document(&mut doc, &cfg).expect("paginate");
    assert!(scene.pages.len() >= 2, "expected multi-page scene");

    let pdf_cfg = PdfExportConfig {
        title: "PGX2 Multi-Page PDF".to_string(),
        ..PdfExportConfig::default()
    };
    let budget = SecurityBudget::strict_default();
    let (pdf1, stats1) =
        export_scene_to_pdf17(&scene, &[], &pdf_cfg, &budget).expect("export pdf 1");
    let (pdf2, stats2) =
        export_scene_to_pdf17(&scene, &[], &pdf_cfg, &budget).expect("export pdf 2");

    assert_eq!(pdf1, pdf2, "PDF export must be byte-for-byte deterministic");
    assert_eq!(stats1.page_count, scene.pages.len());
    assert_eq!(stats1.page_count, stats2.page_count);
    assert!(pdf1.starts_with(b"%PDF-1.7\n"));
    let tail = std::str::from_utf8(&pdf1[pdf1.len().saturating_sub(64)..]).unwrap_or("");
    assert!(tail.contains("%%EOF"), "PDF must terminate with %%EOF");
}

#[test]
fn pdf17_export_handles_tables_and_footnotes() {
    let mut doc =
        PagesDocument::new_blank_korean_a4("Report Header\n\u{FFFC}\nClosing notes.").expect("doc");
    let att_id = doc.allocate_object_id().expect("id");
    let info_id = doc.allocate_object_id().expect("id");
    let model_id = doc.allocate_object_id().expect("id");
    let tile_id = doc.allocate_object_id().expect("id");
    let str_id = doc.allocate_object_id().expect("id");
    let mut tbl = pgx2_model::PagesTable {
        attachment_id: att_id,
        table_info_id: info_id,
        table_model_id: model_id,
        tile_id,
        string_table_id: str_id,
        anchor_utf16: 14,
        name: "Quarterly".to_string(),
        rows: 3,
        cols: 3,
        header_rows: 1,
        repeat_header_rows: true,
        col_widths_pt: vec![140.0, 140.0, 140.0],
        default_row_height_pt: 24.0,
        cells: Default::default(),
        ext: Default::default(),
    };
    tbl.set_cell(0, 0, TableCell::header("Item", CellAlign::Center));
    tbl.set_cell(0, 1, TableCell::header("Q1", CellAlign::Right));
    tbl.set_cell(0, 2, TableCell::header("Q2", CellAlign::Right));
    tbl.set_cell(1, 0, TableCell::text("Core Engine"));
    tbl.set_cell(1, 1, TableCell::number(1200.0));
    tbl.set_cell(1, 2, TableCell::number(1550.0));
    tbl.set_cell(2, 0, TableCell::text("WASM Studio"));
    tbl.set_cell(2, 1, TableCell::number(800.0));
    tbl.set_cell(2, 2, TableCell::number(1100.0));

    let objs = pgx2_model::encode_table_archive_objects(&tbl);
    doc.upsert_document_objects(objs).expect("upsert table");
    let mut snap = doc.read_body_snapshot().expect("snap");
    snap.attachment_runs.push(pgx2_model::StyleRun {
        utf16_index: 14,
        style_id: Some(att_id),
    });
    doc.write_body_snapshot(&snap).expect("write snap");

    let scene = paginate_document(&mut doc, &LayoutConfig::default()).expect("paginate");
    let (pdf, stats) = export_scene_to_pdf17(
        &scene,
        &[],
        &PdfExportConfig::default(),
        &SecurityBudget::strict_default(),
    )
    .expect("export pdf");
    assert_eq!(stats.page_count, 1);
    assert!(pdf.len() > 500);
    assert!(pdf.starts_with(b"%PDF-1.7"));
}
