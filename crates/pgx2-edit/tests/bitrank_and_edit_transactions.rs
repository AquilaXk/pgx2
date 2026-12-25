#![forbid(unsafe_code)]

//! Deep test suite for `pgx2-edit`: `BitRankUtfIndex` rank/select bijection over ASCII,
//! Korean Hangul, and UTF-16 surrogate pairs, surrogate-split refusal, `ParagraphSpanIndex`,
//! and transactional editing with Undo/Redo and IME composition.

use pgx2_edit::{BitRankUtfIndex, EditorSession, ParagraphSpanIndex, Utf16Offset, Utf8Offset};
use pgx2_model::PagesDocument;

#[test]
fn bitrank_utf_index_exact_bijection_and_surrogate_split_refusal() {
    let samples = [
        "",
        "ASCII only 0123456789",
        "한글 유니코드 가나다라마바사 아자차카타파하",
        "😀🎉🦀 Emoji surrogate pairs mixed with 한글 & Latin! 🚀✨",
        &"A한😀B가🚀\n".repeat(400),
    ];

    for text in samples {
        let idx = BitRankUtfIndex::build(text);
        let mut expected_u16 = 0u32;
        for (byte_off, ch) in text.char_indices() {
            assert_eq!(
                idx.to_utf16(Utf8Offset(byte_off)).unwrap(),
                Utf16Offset(expected_u16)
            );
            assert_eq!(
                idx.to_utf8(Utf16Offset(expected_u16)).unwrap(),
                Utf8Offset(byte_off)
            );
            if ch.len_utf16() == 2 {
                assert!(
                    idx.to_utf8(Utf16Offset(expected_u16 + 1)).is_err(),
                    "must reject mid-surrogate UTF-16 offset {}",
                    expected_u16 + 1
                );
            }
            if ch.len_utf8() > 1 {
                assert!(
                    idx.to_utf16(Utf8Offset(byte_off + 1)).is_err(),
                    "must reject mid-UTF-8 byte offset {}",
                    byte_off + 1
                );
            }
            expected_u16 += ch.len_utf16() as u32;
        }
        assert_eq!(
            idx.to_utf16(Utf8Offset(text.len())).unwrap(),
            Utf16Offset(expected_u16)
        );
        assert_eq!(
            idx.to_utf8(Utf16Offset(expected_u16)).unwrap(),
            Utf8Offset(text.len())
        );
        assert!(idx.to_utf16(Utf8Offset(text.len() + 1)).is_err());
        assert!(idx.to_utf8(Utf16Offset(expected_u16 + 1)).is_err());
    }
}

#[test]
fn paragraph_span_index_lookup_and_delta_shift() {
    let text = "First line\n두 번째 문단 😀\nThird paragraph";
    let mut pspan = ParagraphSpanIndex::build(text);
    assert_eq!(pspan.len(), 3);
    let (s0, l0) = pspan.unpack(0).unwrap();
    let (s1, l1) = pspan.unpack(1).unwrap();
    let (s2, _) = pspan.unpack(2).unwrap();
    assert_eq!((s0, l0), (0, 10));
    assert_eq!(s1, 11);
    assert_eq!(l1, "두 번째 문단 😀".encode_utf16().count() as u32);
    assert_eq!(pspan.paragraph_at_utf16(0), 0);
    assert_eq!(pspan.paragraph_at_utf16(11), 1);
    assert_eq!(pspan.paragraph_at_utf16(s2), 2);

    pspan.shift_single_paragraph_delta(1, 5);
    assert_eq!(pspan.unpack(1).unwrap().1, l1 + 5);
    assert_eq!(pspan.unpack(2).unwrap().0, s2 + 5);
}

#[test]
fn editor_session_transactional_edits_undo_redo_and_ime_composition() {
    let doc = PagesDocument::new_blank_korean_a4("초기 본문 텍스트 😀 끝").unwrap();
    let mut sess = EditorSession::new(doc);
    let initial = sess.snapshot().text.clone();

    sess.replace_text_utf16(Utf16Offset(0), Utf16Offset(2), "수정된", "edit_1")
        .unwrap();
    assert!(sess.snapshot().text.starts_with("수정된 본문"));

    let emoji_u16 = sess
        .snapshot()
        .text
        .split('😀')
        .next()
        .unwrap()
        .encode_utf16()
        .count() as u32;
    assert!(
        sess.replace_text_utf16(
            Utf16Offset(emoji_u16 + 1),
            Utf16Offset(emoji_u16 + 1),
            "X",
            "bad_surrogate"
        )
        .is_err(),
        "editing inside a surrogate pair must fail closed"
    );

    sess.type_char_coalesced(Utf16Offset(0), "한").unwrap();
    sess.type_char_coalesced(Utf16Offset(1), "글").unwrap();
    assert!(sess.snapshot().text.starts_with("한글수정된"));

    let fn_id = sess
        .insert_footnote_at(Utf16Offset(2), "각주 테스트")
        .unwrap();
    assert!(fn_id.0 > 0);
    assert!(sess.undo_depth() >= 2);

    sess.undo().unwrap();
    sess.undo().unwrap();
    assert!(sess.snapshot().text.starts_with("수정된 본문"));
    sess.undo().unwrap();
    assert_eq!(sess.snapshot().text, initial);

    sess.redo().unwrap();
    assert!(sess.snapshot().text.starts_with("수정된 본문"));
    sess.redo().unwrap();
    assert!(sess.snapshot().text.starts_with("한글수정된"));
}
