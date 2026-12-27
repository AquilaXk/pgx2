#![forbid(unsafe_code)]

//! Wave 2 comprehensive tests for compound undo/redo, find/replace, lists, comments,
//! track changes, table structural ops, drawables, section breaks, and page setup.

use pgx2_edit::{
    EditError, EditorSession, FindReplaceOptions, ParagraphSpacingIndents, Utf16Offset,
};
use pgx2_model::{
    encode_table_archive_objects, CellAlign, ColumnLayoutSpec, FloatingShape, ListKind,
    PagesDocument, PagesTable, RgbaColor, SectionStartKind, ShapeAnchor, StyleRun, TableCell,
    TableRichMetadata, TextWrapMode, VerticalTextAlign, OBJECT_REPLACEMENT_CHAR,
};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

fn make_doc_with_table() -> PagesDocument {
    let mut doc = PagesDocument::new_blank_korean_a4("Header line\n\u{FFFC}\nFooter line").unwrap();
    let att_id = doc.allocate_object_id().unwrap();
    let info_id = doc.allocate_object_id().unwrap();
    let model_id = doc.allocate_object_id().unwrap();
    let tile_id = doc.allocate_object_id().unwrap();
    let str_id = doc.allocate_object_id().unwrap();

    let mut tbl = PagesTable {
        attachment_id: att_id,
        table_info_id: info_id,
        table_model_id: model_id,
        tile_id,
        string_table_id: str_id,
        anchor_utf16: 12,
        name: "Budget".to_string(),
        rows: 3,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: true,
        col_widths_pt: vec![150.0, 120.0],
        default_row_height_pt: 22.0,
        cells: BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };
    tbl.set_cell(0, 0, TableCell::header("Item", CellAlign::Auto));
    tbl.set_cell(0, 1, TableCell::header("Amount", CellAlign::Right));
    tbl.set_cell(1, 0, TableCell::text("Alpha"));
    tbl.set_cell(1, 1, TableCell::number(100.0));
    tbl.set_cell(2, 0, TableCell::text("Beta"));
    tbl.set_cell(2, 1, TableCell::number(250.0));

    let objs = encode_table_archive_objects(&tbl);
    doc.upsert_document_objects(objs).unwrap();
    let mut snap = doc.read_body_snapshot().unwrap();
    snap.attachment_runs.push(StyleRun {
        utf16_index: 12,
        style_id: Some(att_id),
    });
    doc.write_body_snapshot(&snap).unwrap();
    doc
}

#[test]
fn compound_undo_group_reverts_multi_domain_mutations_atomically() {
    let doc = PagesDocument::new_blank_korean_a4("Alpha paragraph\nBeta paragraph").unwrap();
    let mut session = EditorSession::new(doc);
    let orig_text = session.snapshot().text.clone();
    let orig_setup = session.doc.page_setup().unwrap();

    session.begin_undo_group("compound_edit");
    assert!(session.is_in_undo_group());
    session.begin_undo_group("nested_inner");
    session
        .replace_text_utf16(Utf16Offset(0), Utf16Offset(5), "Gamma", "rename")
        .unwrap();
    let _cid = session
        .add_comment(Utf16Offset(0), Utf16Offset(5), Some("QA"), "Check wording")
        .unwrap();
    assert!(!session.end_undo_group());
    assert!(session.is_in_undo_group());

    let mut next_setup = orig_setup.clone();
    next_setup.left_margin_pt = 90.0;
    next_setup.header_text = "Confidential".to_string();
    session.set_page_setup(next_setup).unwrap();

    let (_sec_id, _col_id) = session
        .insert_section_break(
            Utf16Offset(15),
            "Section 2",
            SectionStartKind::NextPage,
            ColumnLayoutSpec::equal(2, 18.0),
            true,
        )
        .unwrap();
    assert!(session.end_undo_group());
    assert!(!session.is_in_undo_group());
    assert_eq!(session.undo_depth(), 1);

    session.flush_to_document().unwrap();
    assert_eq!(session.doc.comments().unwrap().len(), 1);
    assert_eq!(session.doc.page_setup().unwrap().left_margin_pt, 90.0);
    assert!(session.snapshot().text.starts_with("Gamma"));

    let undone = session.undo().unwrap();
    assert_eq!(undone.as_deref(), Some("compound_edit"));
    session.flush_to_document().unwrap();
    assert_eq!(session.snapshot().text, orig_text);
    assert_eq!(session.doc.comments().unwrap().len(), 0);
    assert!(
        (session.doc.page_setup().unwrap().left_margin_pt - orig_setup.left_margin_pt).abs() < 0.01
    );

    let redone = session.redo().unwrap();
    assert_eq!(redone.as_deref(), Some("compound_edit"));
    session.flush_to_document().unwrap();
    assert!(session.snapshot().text.starts_with("Gamma"));
    assert_eq!(session.doc.comments().unwrap().len(), 1);
    assert_eq!(session.doc.page_setup().unwrap().left_margin_pt, 90.0);
}

#[test]
fn find_and_replace_supports_literal_case_insensitive_whole_word_and_undo() {
    let doc = PagesDocument::new_blank_korean_a4("Cat cat caterpillar CAT 한글cat").unwrap();
    let mut session = EditorSession::new(doc);

    let whole_ci = FindReplaceOptions::default()
        .with_case_sensitive(false)
        .with_whole_word(true);
    let matches = session.find_matches("cat", &whole_ci);
    assert_eq!(matches.len(), 3);

    let replaced = session.find_and_replace("cat", "dog", &whole_ci).unwrap();
    assert_eq!(replaced, 3);
    assert_eq!(session.snapshot().text, "dog dog caterpillar dog 한글cat");

    session.undo().unwrap();
    assert_eq!(session.snapshot().text, "Cat cat caterpillar CAT 한글cat");

    let capped = FindReplaceOptions::default()
        .with_case_sensitive(false)
        .with_max_replacements(Some(2));
    let count = session.find_and_replace("cat", "fox", &capped).unwrap();
    assert_eq!(count, 2);
    assert_eq!(session.snapshot().text, "fox fox caterpillar CAT 한글cat");
}

#[test]
fn lists_paragraph_spacing_and_comments_crud_roundtrip_with_undo() {
    let doc = PagesDocument::new_blank_korean_a4("First item\nSecond item").unwrap();
    let mut session = EditorSession::new(doc);

    let k1 = session
        .toggle_list(Utf16Offset(0), ListKind::Bullet)
        .unwrap();
    assert_eq!(k1, ListKind::Bullet);
    let lvl1 = session.indent_list(Utf16Offset(0)).unwrap();
    assert_eq!(lvl1, 1);
    let lvl2 = session.indent_list(Utf16Offset(0)).unwrap();
    assert_eq!(lvl2, 2);
    let lvl3 = session.outdent_list(Utf16Offset(0)).unwrap();
    assert_eq!(lvl3, 1);

    let k_off = session
        .toggle_list(Utf16Offset(0), ListKind::Bullet)
        .unwrap();
    assert_eq!(k_off, ListKind::None);

    let spacing = ParagraphSpacingIndents::default()
        .with_first_line_indent_pt(18.0)
        .with_left_indent_pt(12.0)
        .with_space_before_pt(10.0)
        .with_space_after_pt(14.0)
        .with_line_spacing_multiple(1.5);
    let style_id = session
        .set_paragraph_spacing_and_indents(Utf16Offset(0), &spacing)
        .unwrap();
    let styles = session.doc.paragraph_styles().unwrap();
    let applied = styles.iter().find(|s| s.id == style_id).unwrap();
    assert!((applied.first_line_indent_pt - 18.0).abs() < 0.01);
    assert!((applied.left_indent_pt - 12.0).abs() < 0.01);
    assert!((applied.space_before_pt - 10.0).abs() < 0.01);
    assert!((applied.space_after_pt - 14.0).abs() < 0.01);
    assert_eq!(applied.line_spacing_multiple, Some(1.5));

    let hl_id = session
        .add_comment(Utf16Offset(0), Utf16Offset(5), Some("Alice"), "Review this")
        .unwrap();
    session.flush_to_document().unwrap();
    let comments = session.doc.comments().unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].comment_text, "Review this");
    assert_eq!(comments[0].author_name.as_deref(), Some("Alice"));
    assert!(!session.is_comment_resolved(hl_id).unwrap());

    assert!(session.resolve_comment(hl_id, true).unwrap());
    assert!(session.is_comment_resolved(hl_id).unwrap());
    session.undo().unwrap();
    assert!(!session.is_comment_resolved(hl_id).unwrap());

    assert!(session.delete_comment(hl_id).unwrap());
    session.flush_to_document().unwrap();
    assert!(session.doc.comments().unwrap().is_empty());
    session.undo().unwrap();
    session.flush_to_document().unwrap();
    assert_eq!(session.doc.comments().unwrap().len(), 1);
}

#[test]
fn track_changes_recording_and_single_change_accept_reject() {
    let doc = PagesDocument::new_blank_korean_a4("Hello world!").unwrap();
    let mut session = EditorSession::new(doc);

    session.set_track_changes_enabled(true);
    assert!(session.is_track_changes_enabled());

    session
        .replace_text_utf16(Utf16Offset(6), Utf16Offset(11), "Rust", "edit_noun")
        .unwrap();
    session.flush_to_document().unwrap();
    assert_eq!(session.snapshot().text, "Hello worldRust!");

    let changes = session.doc.tracked_changes().unwrap();
    assert_eq!(changes.len(), 2);
    let del_id = changes
        .iter()
        .find(|c| c.kind == pgx2_model::TrackedChangeKind::Deletion)
        .unwrap()
        .change_id;
    let ins_id = changes
        .iter()
        .find(|c| c.kind == pgx2_model::TrackedChangeKind::Insertion)
        .unwrap()
        .change_id;

    assert!(session.accept_tracked_change_at(del_id).unwrap());
    assert_eq!(session.snapshot().text, "Hello Rust!");

    assert!(session.reject_tracked_change_at(ins_id).unwrap());
    assert_eq!(session.snapshot().text, "Hello !");

    session.undo().unwrap();
    assert_eq!(session.snapshot().text, "Hello Rust!");
    session.undo().unwrap();
    assert_eq!(session.snapshot().text, "Hello worldRust!");
}

#[test]
fn table_structural_mutations_and_undo_redo_preserve_cells_and_formulas() {
    let doc = make_doc_with_table();
    let mut session = EditorSession::new(doc);

    session.table_insert_row(0, 2).unwrap();
    let t = &session.doc.tables().unwrap()[0];
    assert_eq!(t.rows, 4);
    assert_eq!(t.get_cell(3, 0).value.display_text(), "Beta");

    session.table_insert_column(0, 1).unwrap();
    let t = &session.doc.tables().unwrap()[0];
    assert_eq!(t.cols, 3);
    assert_eq!(t.get_cell(1, 2).value.display_text(), "100");

    session.table_merge_cells(0, 2, 0, 1, 2).unwrap();
    let t = &session.doc.tables().unwrap()[0];
    assert_eq!(t.get_cell(2, 0).col_span, 2);

    session
        .table_set_cell_formula(0, 2, 2, Some("=SUM(C2:C2)"))
        .unwrap();
    let t = &session.doc.tables().unwrap()[0];
    assert_eq!(t.get_formula(2, 2), Some("=SUM(C2:C2)"));

    session.table_delete_column(0, 1).unwrap();
    let t = &session.doc.tables().unwrap()[0];
    assert_eq!(t.cols, 2);

    session.table_delete_row(0, 2).unwrap();
    let t = &session.doc.tables().unwrap()[0];
    assert_eq!(t.rows, 3);

    assert!(matches!(
        session.table_delete_row(0, 99),
        Err(EditError::TableIndexOutOfBounds(99))
    ));

    for _ in 0..6 {
        session.undo().unwrap();
    }
    let restored = &session.doc.tables().unwrap()[0];
    assert_eq!(restored.rows, 3);
    assert_eq!(restored.cols, 2);
    assert_eq!(restored.get_cell(2, 0).value.display_text(), "Beta");
}

#[test]
fn drawable_frame_z_order_delete_and_footnote_edit_are_undoable() {
    let doc = PagesDocument::new_blank_korean_a4("Body text").unwrap();
    let mut session = EditorSession::new(doc);

    let shape_id = session.doc.allocate_object_id().unwrap();
    let storage_id = session.doc.allocate_object_id().unwrap();
    let style_id = session.doc.allocate_object_id().unwrap();
    let shape = FloatingShape {
        shape_id,
        storage_id,
        style_id: Some(style_id),
        anchor: ShapeAnchor::PageFloating { page_index: 0 },
        x_pt: 50.0,
        y_pt: 60.0,
        width_pt: 180.0,
        height_pt: 90.0,
        corner_radius_pt: 4.0,
        padding_pt: [6.0; 4],
        fill_color: Some(RgbaColor::CALLOUT_BG),
        stroke_color: Some(RgbaColor::ACCENT_BLUE),
        stroke_width_pt: 1.0,
        has_shadow: false,
        wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 8.0 },
        vertical_align: VerticalTextAlign::Top,
        internal_columns: ColumnLayoutSpec::single(),
        z_order: 1,
        text: "Callout box".to_string(),
        para_runs: vec![StyleRun {
            utf16_index: 0,
            style_id: Some(ObjectId(101)),
        }],
        char_runs: Vec::new(),
        bezier_path: None,
        tail_arrow: false,
    };

    session.insert_floating_shape(shape).unwrap();
    assert_eq!(session.doc.floating_shapes().unwrap().len(), 1);

    assert!(session
        .update_drawable_frame(shape_id, 120.0, 140.0, 260.0, 110.0, Some(15.0))
        .unwrap());
    let moved = &session.doc.floating_shapes().unwrap()[0];
    assert!((moved.x_pt - 120.0).abs() < 0.01);
    assert!((moved.width_pt - 260.0).abs() < 0.01);

    assert!(session.set_drawable_z_order(shape_id, 7).unwrap());
    assert_eq!(session.doc.floating_shapes().unwrap()[0].z_order, 7);

    assert!(session.delete_drawable(shape_id).unwrap());
    assert!(session.doc.floating_shapes().unwrap().is_empty());

    session.undo().unwrap();
    assert_eq!(session.doc.floating_shapes().unwrap().len(), 1);
    assert_eq!(session.doc.floating_shapes().unwrap()[0].z_order, 7);

    session.undo().unwrap();
    assert_eq!(session.doc.floating_shapes().unwrap()[0].z_order, 1);

    session.undo().unwrap();
    assert!((session.doc.floating_shapes().unwrap()[0].x_pt - 50.0).abs() < 0.01);

    session.undo().unwrap();
    assert!(session.doc.floating_shapes().unwrap().is_empty());

    let _fn_id = session
        .insert_footnote_at(Utf16Offset(4), "Original note")
        .unwrap();
    assert!(session.snapshot().text.contains(OBJECT_REPLACEMENT_CHAR));
    session.update_footnote_text(1, "Updated note").unwrap();
    assert_eq!(session.doc.footnotes().unwrap()[0].text, "Updated note");
    session.undo().unwrap();
    assert_eq!(session.doc.footnotes().unwrap()[0].text, "Original note");
}
