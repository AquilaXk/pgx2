#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-edit`: `BitRankUtfIndex`, `ParagraphSpanIndex`,
//! UTF-16 editing, coalesced typing, fused intervals, styles, tracked changes, and undo/redo.

use pgx2_edit::*;
use pgx2_model::{
    CharacterStyleSummary, ColumnLayoutSpec, PagesDocument, RgbaColor, SectionStartKind,
    TextAlignment,
};

#[test]
fn bit_rank_utf_index_maps_ascii_korean_and_emoji_surrogates_bidirectionally() {
    let text = "A😀한글B🌍끝";
    let idx = BitRankUtfIndex::build(text);
    let total_u16 = text.encode_utf16().count() as u32;
    let mut cur_u16 = 0u32;
    for (b_idx, ch) in text.char_indices() {
        assert_eq!(
            idx.to_utf8(Utf16Offset(cur_u16)).unwrap(),
            Utf8Offset(b_idx)
        );
        assert_eq!(
            idx.to_utf16(Utf8Offset(b_idx)).unwrap(),
            Utf16Offset(cur_u16)
        );
        cur_u16 += ch.len_utf16() as u32;
    }
    assert_eq!(
        idx.to_utf8(Utf16Offset(total_u16)).unwrap(),
        Utf8Offset(text.len())
    );
    assert!(idx.to_utf8(Utf16Offset(total_u16 + 1)).is_err());
}

#[test]
fn paragraph_span_index_tracks_positions_and_shifts_on_single_paragraph_edit() {
    let mut spans = ParagraphSpanIndex::build("Hello\n한글 문단\nEnd");
    assert_eq!(spans.len(), 3);
    assert!(!spans.is_empty());
    assert_eq!(spans.unpack(0), Some((0, 5)));
    assert_eq!(spans.unpack(1), Some((6, 5)));
    assert_eq!(spans.unpack(2), Some((12, 3)));
    assert_eq!(spans.paragraph_at_utf16(0), 0);
    assert_eq!(spans.paragraph_at_utf16(7), 1);
    assert_eq!(spans.paragraph_at_utf16(13), 2);

    spans.shift_single_paragraph_delta(1, 4);
    assert_eq!(spans.unpack(1), Some((6, 9)));
    assert_eq!(spans.unpack(2), Some((16, 3)));
}

#[test]
fn editor_session_replace_coalesced_typing_undo_redo_and_save_roundtrip() {
    let doc = PagesDocument::new_blank_korean_a4("Hello World").unwrap();
    let mut ed = EditorSession::new(doc).with_max_undo_entries(64);
    assert_eq!(ed.max_undo_entries(), 64);

    ed.replace_text_utf16(Utf16Offset(6), Utf16Offset(11), "PGX2", "replace word")
        .unwrap();
    assert_eq!(ed.snapshot().text, "Hello PGX2");
    assert_eq!(ed.undo_depth(), 1);

    ed.type_char_coalesced(Utf16Offset(10), "!").unwrap();
    ed.type_char_coalesced(Utf16Offset(11), "!").unwrap();
    assert_eq!(ed.snapshot().text, "Hello PGX2!!");

    ed.undo().unwrap();
    assert_eq!(ed.snapshot().text, "Hello PGX2");
    assert_eq!(ed.redo_depth(), 1);

    ed.redo().unwrap();
    assert_eq!(ed.snapshot().text, "Hello PGX2!!");

    ed.flush_to_document().unwrap();
    let saved = ed.serialize_pages_bytes().unwrap();
    let reopened = PagesDocument::open_zip_bytes(&saved).unwrap();
    assert_eq!(reopened.read_body_snapshot().unwrap().text, "Hello PGX2!!");
}

#[test]
fn editor_session_fused_intervals_and_styles_hyperlinks_footnotes() {
    let doc = PagesDocument::new_blank_korean_a4("One Two Three Four").unwrap();
    let mut ed = EditorSession::new(doc);

    let intervals = vec![
        FusedReplaceInterval {
            start_utf16: 0,
            end_utf16: 3,
            replacement: "1st".to_string(),
        },
        FusedReplaceInterval {
            start_utf16: 8,
            end_utf16: 13,
            replacement: "3rd".to_string(),
        },
    ];
    ed.apply_fused_intervals(&intervals, "batch replace")
        .unwrap();
    assert_eq!(ed.snapshot().text, "1st Two 3rd Four");

    ed.set_paragraph_alignment(Utf16Offset(0), TextAlignment::Center)
        .unwrap();
    ed.apply_character_style(
        Utf16Offset(0),
        Utf16Offset(3),
        CharacterStyleSummary {
            bold: true,
            italic: true,
            color: Some(RgbaColor::ACCENT_BLUE),
            ..CharacterStyleSummary::default()
        },
    )
    .unwrap();
    ed.insert_hyperlink(Utf16Offset(4), Utf16Offset(7), "https://example.org")
        .unwrap();
    ed.insert_footnote_at(Utf16Offset(7), "Editor inserted footnote")
        .unwrap();
    ed.flush_to_document().unwrap();

    assert!(!ed.doc.hyperlinks().unwrap().is_empty());
    assert!(!ed.doc.footnotes().unwrap().is_empty());

    ed.delete_footnote_at(Utf16Offset(7)).unwrap();
    ed.flush_to_document().unwrap();
    assert!(ed.doc.footnotes().unwrap().is_empty());
}

#[test]
fn editor_session_sections_columns_and_tracked_changes_accept_reject() {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .unwrap()
        .join("fixtures/samples/kitchen-sink.pages");
    let doc_a = PagesDocument::open_path(&p).unwrap();
    let mut ed_a = EditorSession::new(doc_a);
    let accepted = ed_a.accept_all_tracked_changes().unwrap();
    assert!(accepted >= 1);

    let doc_r = PagesDocument::open_path(&p).unwrap();
    let mut ed_r = EditorSession::new(doc_r);
    let rejected = ed_r.reject_all_tracked_changes().unwrap();
    assert!(rejected >= 1);

    let blank = PagesDocument::new_blank_korean_a4("Col A\nCol B").unwrap();
    let mut ed_c = EditorSession::new(blank);
    ed_c.set_column_layout_range(
        Utf16Offset(0),
        Utf16Offset(11),
        ColumnLayoutSpec::equal(2, 14.0),
        true,
        false,
    )
    .unwrap();
    ed_c.insert_section_break(
        Utf16Offset(5),
        "Sec 2",
        SectionStartKind::NextPage,
        ColumnLayoutSpec::single(),
        false,
    )
    .unwrap();
    assert!(ed_c
        .snapshot()
        .text
        .contains(pgx2_model::SECTION_BREAK_CHAR));
}

#[test]
fn editor_rejects_out_of_bounds_utf16_ranges_fail_closed() {
    let doc = PagesDocument::new_blank_korean_a4("Short").unwrap();
    let mut ed = EditorSession::new(doc);
    assert!(ed
        .replace_text_utf16(Utf16Offset(10), Utf16Offset(2), "x", "bad")
        .is_err());
    assert!(ed
        .replace_text_utf16(Utf16Offset(0), Utf16Offset(999), "x", "oob")
        .is_err());
    ed.clear_dirty_paragraphs();
    let _ = ed.paragraph_spans();
    let _ = ed.utf_index();
}
