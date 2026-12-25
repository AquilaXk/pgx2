#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

pub fn sample_pages_path(file_name: &str) -> PathBuf {
    workspace_root()
        .join("fixtures")
        .join("samples")
        .join(file_name)
}

pub const REAL_SAMPLE_CORPUS: &[(&str, usize)] = &[
    ("swifttext_Sample.pages", 97_957),
    ("emoji.pages", 99_073),
    ("formatting.pages", 201_411),
    ("kitchen-sink.pages", 242_514),
    ("sample-content.pages", 96_624),
    ("iwaread_go-magnetar.pages", 285_633),
];

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2::prelude::*;
    use pgx2::{
        CharacterStyleSummary, ColumnMask, CommentScope, DiagnosticStage, FloatingShape,
        FloatingWrapBitGrid, LogicalPlan, ObjectId, PagesDocument, PhysicalScanStrategy,
        TrackedChangeKind, Utf8Offset, WrapObstacle,
    };
    use pgx2_container::{
        crc32_ieee, fnv1a_64, inflate_raw_deflate, read_zip_entries, write_stored_zip,
        ContainerError, ContainerTopology, PagesPackage,
    };
    use pgx2_edit::{BitRankUtfIndex, EditError, EditorSession};
    use pgx2_layout::{
        distribute_justify_glue_q26, naive_resolve_band_scan, FpPt, LayoutConfig, OpenTypeMetrics,
        PagePrimitive,
    };
    use pgx2_snappy::{compress_iwa_chunks, decompress_iwa_chunks, DEFAULT_MAX_STREAM_BYTES};
    use pgx2_wire::{
        decode_iwa_objects, decode_projected_message, decode_zigzag_i64, encode_iwa_objects,
        encode_zigzag_i64, ArchiveObject, RawField, RawMessage,
    };
    use std::fs;

    #[test]
    fn corpus_01_all_six_real_pages_samples_exist_and_match_byte_sizes() {
        for &(name, expected_len) in REAL_SAMPLE_CORPUS {
            let p = sample_pages_path(name);
            let bytes = fs::read(&p).unwrap_or_else(|e| panic!("missing {}: {}", p.display(), e));
            assert_eq!(bytes.len(), expected_len, "byte size mismatch for {}", name);
        }
    }

    #[test]
    fn corpus_02_every_iwa_component_in_all_six_real_samples_roundtrips_cleanly() {
        for &(name, _) in REAL_SAMPLE_CORPUS {
            let bytes = fs::read(sample_pages_path(name)).unwrap();
            let mut pkg = PagesPackage::from_zip_bytes(&bytes).unwrap();
            assert!(
                pkg.iwa_components.contains_key("Index/Document.iwa"),
                "{} missing Document.iwa",
                name
            );
            let mut total_objects = 0usize;
            for (comp_name, slot) in pkg.iwa_components.iter_mut() {
                let raw_orig = slot.to_iwa_bytes();
                let decoded = slot
                    .ensure_decoded()
                    .unwrap_or_else(|e| panic!("{} :: {} failed: {:?}", name, comp_name, e));
                total_objects += decoded.len();
                let reencoded = encode_iwa_objects(decoded);
                let redecoded = decode_iwa_objects(&reencoded).unwrap();
                assert_eq!(
                    decoded.len(),
                    redecoded.len(),
                    "object count drift in {} :: {}",
                    name,
                    comp_name
                );
                for (a, b) in decoded.iter().zip(redecoded.iter()) {
                    assert_eq!(a.id, b.id);
                    assert_eq!(a.primary_type(), b.primary_type());
                }
                assert_eq!(slot.to_iwa_bytes(), raw_orig);
            }
            assert!(total_objects >= 10);
        }
    }

    #[test]
    fn corpus_03_swifttext_sample_pages_paragraphs_styles_and_markdown() {
        let mut ed = Editor::open_path(&sample_pages_path("swifttext_Sample.pages")).unwrap();
        let snap = ed.session.snapshot();
        assert_eq!(
            snap.text,
            "Sample Document Title\nThis is the first body paragraph with some words.\nThis is the second body paragraph."
        );
        assert_eq!(snap.text.encode_utf16().count(), 106);
        assert_eq!(snap.para_runs.len(), 3);
        let styles = ed.session.doc.paragraph_styles().unwrap();
        assert!(styles.len() >= 200);

        let md = ed.to_markdown().unwrap();
        assert!(md.contains("Sample Document Title"));
        assert!(md.contains("This is the first body paragraph with some words."));
        assert!(md.contains("This is the second body paragraph."));
    }

    #[test]
    fn corpus_04_emoji_pages_utf16_surrogate_offsets_and_comment_quote() {
        let mut ed = Editor::open_path(&sample_pages_path("emoji.pages")).unwrap();
        let snap = ed.session.snapshot().clone();
        assert_eq!(snap.text.chars().count(), 66);
        assert_eq!(snap.text.encode_utf16().count(), 70);

        let char_styles = ed.session.doc.character_styles().unwrap();
        let bold_run = snap
            .char_runs
            .iter()
            .find(|r| r.style_id.is_some())
            .expect("bold run after emoji");
        assert_eq!(bold_run.utf16_index, 6);
        let cs = char_styles.get(&bold_run.style_id.unwrap()).unwrap();
        assert!(cs.bold);

        let comments = ed.session.doc.comments().unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].utf16_start, 49);
        assert_eq!(comments[0].utf16_end, 59);
        assert_eq!(comments[0].quoted_text, "Commented ");
        assert_eq!(comments[0].comment_text, "comment");
        assert_eq!(comments[0].author_name.as_deref(), Some("Sample Author"));

        let md = ed.to_markdown().unwrap();
        assert!(md.contains("😀😀 **Bold** word here."));
        assert!(md.contains("# Heading after emoji"));
    }

    #[test]
    fn corpus_05_emoji_pages_replace_insert_and_surrogate_split_refusal() {
        let bytes = fs::read(sample_pages_path("emoji.pages")).unwrap();

        let mut ed_split = Editor::open_bytes(&bytes).unwrap();
        let err = ed_split
            .session
            .replace_text_utf16(Utf16Offset(2), Utf16Offset(4), "X", "split_surrogate")
            .unwrap_err();
        assert_eq!(err, EditError::InvalidUtf16Boundary(2));
        let diag = Pgx2Diagnostic::from(err);
        assert_eq!(diag.code, "PGX2-E401");
        assert_eq!(diag.stage, DiagnosticStage::Edit);

        let mut ed_bold = Editor::open_bytes(&bytes).unwrap();
        ed_bold
            .session
            .replace_text_utf16(Utf16Offset(6), Utf16Offset(10), "Stronger", "replace_bold")
            .unwrap();
        let md_bold = ed_bold.to_markdown().unwrap();
        assert!(md_bold.contains("😀😀 **Stronger** word here."));
        let comments_shifted = ed_bold.session.doc.comments().unwrap();
        assert_eq!(comments_shifted[0].quoted_text, "Commented ");

        let mut ed_ins = Editor::open_bytes(&bytes).unwrap();
        ed_ins
            .session
            .replace_text_utf16(Utf16Offset(1), Utf16Offset(1), "🚀", "insert_emoji")
            .unwrap();
        let md_ins = ed_ins.to_markdown().unwrap();
        assert!(md_ins.contains("🚀😀😀 **Bold** word here."));
        let comments_after_ins = ed_ins.session.doc.comments().unwrap();
        assert_eq!(comments_after_ins[0].utf16_start, 51);
        assert_eq!(comments_after_ins[0].quoted_text, "Commented ");

        let mut ed_rep_comment = Editor::open_bytes(&bytes).unwrap();
        ed_rep_comment
            .session
            .replace_text_utf16(
                Utf16Offset(49),
                Utf16Offset(59),
                "Annotated ",
                "replace_commented_word",
            )
            .unwrap();
        ed_rep_comment.session.flush_to_document().unwrap();
        let comments_rep = ed_rep_comment.session.doc.comments().unwrap();
        assert_eq!(comments_rep[0].quoted_text, "Annotated ");
    }

    #[test]
    fn corpus_06_formatting_pages_headings_nested_lists_footnote_link_and_changes() {
        let mut ed = Editor::open_path(&sample_pages_path("formatting.pages")).unwrap();

        let fns = ed.session.doc.footnotes().unwrap();
        assert_eq!(fns.len(), 1);
        assert_eq!(fns[0].anchor_utf16, 134);
        assert_eq!(fns[0].text, "What about it?");

        let char_styles = ed.session.doc.character_styles().unwrap();
        let snap = ed.session.snapshot().clone();
        let fn_char_style = snap
            .char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= 134)
            .and_then(|r| r.style_id)
            .and_then(|id| char_styles.get(&id))
            .expect("footnote superscript style");
        assert!(fn_char_style.superscript);
        assert!(!fn_char_style.underline);

        let has_underlined_run = char_styles.values().any(|c| c.underline);
        assert!(has_underlined_run);

        let links = ed.session.doc.hyperlinks().unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].utf16_start, 385);
        assert_eq!(links[0].utf16_end, 392);
        assert!(!links[0].url.is_empty());

        let changes = ed.session.doc.tracked_changes().unwrap();
        assert_eq!(changes.len(), 2);
        assert!(changes
            .iter()
            .any(|c| c.kind == TrackedChangeKind::Deletion && c.text == " 2"));
        assert!(changes.iter().any(
            |c| c.kind == TrackedChangeKind::Insertion && c.text.contains("This is an insert")
        ));

        let comments = ed.session.doc.comments().unwrap();
        assert!(comments.iter().any(|c| {
            c.scope == CommentScope::Footnote { footnote_number: 1 }
                && c.quoted_text == "about"
                && c.comment_text == "footnote comment"
                && c.author_name.as_deref() == Some("Sample Author")
        }));
        assert!(comments
            .iter()
            .any(|c| c.comment_text.trim() == "Love this"));

        let md = ed.to_markdown().unwrap();
        assert!(md.contains("# Titel"));
        assert!(md.contains("# Heading 1"));
        assert!(md.contains("## Heading 2"));
        assert!(md.contains("### Heading 3"));
        assert!(md.contains("  - "));
        assert!(md.contains("    - "));
        assert!(md.contains("[^1]"));
        assert!(md.contains("[^1]: What about it?"));
        assert!(!md.contains("<u>"));
    }

    #[test]
    fn corpus_07_kitchen_sink_pages_15_4_tracked_changes_lists_and_lossless_resave() {
        let orig_bytes = fs::read(sample_pages_path("kitchen-sink.pages")).unwrap();
        let mut ed = Editor::open_bytes(&orig_bytes).unwrap();

        let orig_meta_hash = fnv1a_64(
            &ed.session
                .doc
                .package
                .iwa_components
                .get("Index/Metadata.iwa")
                .unwrap()
                .to_iwa_bytes(),
        );

        let md = ed.to_markdown().unwrap();
        assert!(md.contains("# Heading 1"));
        assert!(md.contains("## Heading 2"));
        assert!(md.contains("### Heading 3"));
        assert!(md.contains("1. "));

        ed.session
            .replace_text_utf16(Utf16Offset(0), Utf16Offset(0), "Updated ", "prefix_edit")
            .unwrap();
        let saved = ed.flush_and_save_pages_bytes().unwrap();

        let mut reopened = Editor::open_bytes(&saved).unwrap();
        let after_meta_hash = fnv1a_64(
            &reopened
                .session
                .doc
                .package
                .iwa_components
                .get("Index/Metadata.iwa")
                .unwrap()
                .to_iwa_bytes(),
        );
        assert_eq!(orig_meta_hash, after_meta_hash);
        assert!(reopened
            .to_markdown()
            .unwrap()
            .contains("# Updated Heading 1"));
        assert_eq!(reopened.session.doc.footnotes().unwrap().len(), 1);
    }

    #[test]
    fn corpus_08_sample_content_pages_german_styles_editable_footnotes_and_delete_guard() {
        let orig_bytes = fs::read(sample_pages_path("sample-content.pages")).unwrap();
        let mut ed = Editor::open_bytes(&orig_bytes).unwrap();

        let styles = ed.session.doc.paragraph_styles().unwrap();
        assert!(styles.iter().any(|s| s.name == "Titel"));
        assert!(styles.iter().any(|s| s.name == "Überschrift"));
        assert!(styles.iter().any(|s| s.name == "Fußnote"));

        let fns = ed.session.doc.footnotes().unwrap();
        assert_eq!(fns.len(), 2);
        assert!(fns[0]
            .text
            .contains("Camillus: Strategy as a Wicked Problem"));
        assert!(fns[1].text.contains("Design Thinking focuses on the user."));

        let snap_before = ed.session.snapshot().text.clone();
        let err = ed
            .session
            .replace_text_utf16(
                Utf16Offset(1390),
                Utf16Offset(1415),
                "accidental wipe",
                "wipe_footnote",
            )
            .unwrap_err();
        assert_eq!(
            err,
            EditError::ProtectedFootnoteInRange { anchor_utf16: 1403 }
        );
        assert_eq!(Pgx2Diagnostic::from(err).code, "PGX2-E402");
        assert_eq!(ed.session.snapshot().text, snap_before);

        ed.session
            .doc
            .update_footnote_text(1, "Edited first German sample footnote.")
            .unwrap();
        ed.session
            .doc
            .update_footnote_text(2, "Edited second German sample footnote.")
            .unwrap();
        let saved = ed.flush_and_save_pages_bytes().unwrap();
        let mut reopened = Editor::open_bytes(&saved).unwrap();
        let fns2 = reopened.session.doc.footnotes().unwrap();
        assert_eq!(fns2[0].text, "Edited first German sample footnote.");
        assert_eq!(fns2[1].text, "Edited second German sample footnote.");
    }

    #[test]
    fn corpus_09_go_magnetar_pages_three_cross_component_tables_and_nineteen_links() {
        let bytes = fs::read(sample_pages_path("iwaread_go-magnetar.pages")).unwrap();
        let mut ed = Editor::open_bytes(&bytes).unwrap();

        let vp_plan = ed.optimizer.optimize(
            &ed.session.doc,
            &ed.session.dirty_paragraphs,
            &LogicalPlan::ViewportRender {
                dpi: Dpi::Css96,
                y_min_px: 0,
                y_max_px: 1123,
                projected_fields: ColumnMask::from_fields(&[3, 5, 8]),
            },
        );
        assert!(vp_plan.pruned_components.len() >= 90);
        assert!(vp_plan.pruned_iwa_bytes >= 35_000);

        let tables = ed.session.doc.tables().unwrap();
        assert_eq!(tables.len(), 3);
        assert_eq!((tables[0].rows, tables[0].cols), (14, 2));
        assert_eq!(tables[0].get_cell(0, 0).value.display_text(), "Tool");
        assert_eq!(tables[0].get_cell(0, 1).value.display_text(), "Description");
        assert_eq!(tables[0].get_cell(1, 0).value.display_text(), "file_read");
        assert!(tables[0]
            .get_cell(1, 1)
            .value
            .display_text()
            .contains("Read local files"));

        assert_eq!((tables[1].rows, tables[1].cols), (16, 3));
        assert_eq!(tables[1].get_cell(0, 0).value.display_text(), "Command");
        assert_eq!(tables[1].get_cell(1, 0).value.display_text(), "/help");
        assert_eq!(tables[1].get_cell(1, 1).value.display_text(), "/h");

        assert_eq!((tables[2].rows, tables[2].cols), (6, 2));
        assert_eq!(tables[2].get_cell(0, 0).value.display_text(), "Flag");
        assert_eq!(
            tables[2].get_cell(1, 0).value.display_text(),
            "-p <profile>"
        );

        let links = ed.session.doc.hyperlinks().unwrap();
        assert_eq!(links.len(), 19);
        assert!(links
            .iter()
            .any(|l| l.url.contains("github.com/wmentor/go-magnetar")));

        let md = ed.to_markdown().unwrap();
        assert!(md.contains("| Tool | Description |"));
        assert!(md.contains("| Command | Alias | Description |"));
        assert!(md.contains("| Flag | Description |"));
    }

    #[test]
    fn corpus_10_pixel_grid_rendering_across_all_six_real_samples_at_72_96_144_ppi() {
        for &(name, _) in REAL_SAMPLE_CORPUS {
            let mut ed = Editor::open_path(&sample_pages_path(name)).unwrap();
            for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144] {
                let (scene, _) = ed.layout(dpi).unwrap();
                assert!(!scene.pages.is_empty(), "{} produced 0 pages", name);
                let p0_svg = scene.render_page_svg_dpi(0, dpi).unwrap();
                assert!(p0_svg.starts_with("<svg "));
                assert!(p0_svg.contains("x=\"0.5\" y=\"0.5\""));
                for page_idx in 0..scene.pages.len() {
                    let svg = scene.render_page_svg_dpi(page_idx, dpi).unwrap();
                    assert!(
                        !svg.chars()
                            .any(|c| (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r'),
                        "illegal XML 1.0 control char in {} page {}",
                        name,
                        page_idx + 1
                    );
                }
                let ws_svg = scene.render_workspace_svg(dpi);
                assert!(ws_svg.contains("#e9edf2"));
            }
        }
    }

    #[test]
    fn suite_11_snappy_framing_swar_long_match_and_standard_magic_rejection() {
        let payload =
            "애플 Pages IWA 64KiB Snappy 청크 스트림 SWAR 8바이트 매칭 검증 데이터! ".repeat(2400);
        let framed = compress_iwa_chunks(payload.as_bytes());
        assert_eq!(framed[0], 0x00);
        let restored = decompress_iwa_chunks(&framed, DEFAULT_MAX_STREAM_BYTES).unwrap();
        assert_eq!(restored, payload.as_bytes());

        let std_snappy_header = [0xFFu8, 0x06, 0x00, 0x00, b's', b'N', b'a', b'P', b'p', b'Y'];
        assert!(decompress_iwa_chunks(&std_snappy_header, DEFAULT_MAX_STREAM_BYTES).is_err());
    }

    #[test]
    fn suite_12_protobuf_wire_zigzag_unknown_fields_and_u128_column_projection() {
        for n in [
            -9_223_372_036_854_775_808i64,
            -12345,
            -1,
            0,
            1,
            12345,
            i64::MAX,
        ] {
            assert_eq!(decode_zigzag_i64(encode_zigzag_i64(n)), n);
        }

        let mut msg = RawMessage::default();
        msg.set_varint(1, 42);
        msg.set_str(3, "본문 텍스트");
        msg.fields
            .push(RawField::bytes(99, vec![0xDE, 0xAD, 0xBE, 0xEF]));
        let wire = msg.encode();

        let mask = ColumnMask::from_fields(&[1]);
        let (projected, stats) = decode_projected_message(&wire, mask).unwrap();
        assert_eq!(projected.get_varint(1), Some(42));
        assert!(projected.get_bytes(3).is_none());
        assert!(stats.skipped_fields >= 2);

        let full = RawMessage::decode(&wire).unwrap();
        assert_eq!(full.get_bytes(99), Some(&[0xDE, 0xAD, 0xBE, 0xEF][..]));
    }

    #[test]
    fn suite_13_zip_parity_flat_nested_deflate_and_security_path_guards() {
        let fixed_deflate = [
            0xF3u8, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0x28, 0xCF, 0x2F, 0xCA, 0x49, 0x01, 0x00,
        ];
        let plain = b"Hello world";
        assert_eq!(
            inflate_raw_deflate(&fixed_deflate, plain.len(), 1024).unwrap(),
            plain
        );

        let crc = crc32_ieee(plain);
        let name = b"hello.txt";
        let mut zip = Vec::new();
        zip.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&8u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&(fixed_deflate.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(plain.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(name);
        zip.extend_from_slice(&fixed_deflate);
        let entries = read_zip_entries(&zip).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "hello.txt");
        assert_eq!(entries[0].1, plain);

        assert_eq!(
            write_stored_zip(&[("../evil.iwa".to_string(), vec![1])]).unwrap_err(),
            ContainerError::UnsafeEntryPath("../evil.iwa".to_string())
        );

        let legacy_zip =
            write_stored_zip(&[("index.xml".to_string(), b"<xml/>".to_vec())]).unwrap();
        assert_eq!(
            PagesPackage::from_zip_bytes(&legacy_zip).unwrap_err(),
            ContainerError::LegacyIwork09Unsupported
        );
    }

    #[test]
    fn suite_14_package_directory_topology_open_and_atomic_save() {
        let tmp_dir = std::env::temp_dir().join("pgx2_pkg_dir_conformance_test");
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(tmp_dir.join("Index")).unwrap();

        let doc = PagesDocument::new_blank_korean_a4("패키지 디렉터리 토폴로지 테스트").unwrap();
        for (name, slot) in &doc.package.iwa_components {
            let p = tmp_dir.join(name);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(p, slot.to_iwa_bytes()).unwrap();
        }
        let opened = PagesPackage::open_path(&tmp_dir).unwrap();
        assert_eq!(opened.topology, ContainerTopology::PackageDirectory);
        let reopened_doc = PagesDocument::from_package(opened).unwrap();
        assert_eq!(
            reopened_doc.read_body_snapshot().unwrap().text,
            "패키지 디렉터리 토폴로지 테스트"
        );
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn suite_15_stylesheet_cyclic_inheritance_detection_and_variation_dedup() {
        let mut doc = PagesDocument::new_blank_korean_a4("스타일 상속 테스트").unwrap();
        let v1 = doc
            .synthesize_alignment_variation(ObjectId(101), TextAlignment::Center)
            .unwrap();
        let v2 = doc
            .synthesize_alignment_variation(ObjectId(101), TextAlignment::Center)
            .unwrap();
        assert_eq!(v1, v2);

        let cyc_a = pgx2_model::build_paragraph_style_full(
            ObjectId(777),
            doc.stylesheet_id,
            "CycleA",
            "",
            Some(ObjectId(778)),
            true,
            TextAlignment::Left,
            false,
            false,
            false,
            0.0,
            0.0,
            0.0,
            4.0,
            11.0,
            false,
        );
        let cyc_b = pgx2_model::build_paragraph_style_full(
            ObjectId(778),
            doc.stylesheet_id,
            "CycleB",
            "",
            Some(ObjectId(777)),
            true,
            TextAlignment::Left,
            false,
            false,
            false,
            0.0,
            0.0,
            0.0,
            4.0,
            11.0,
            false,
        );
        doc.upsert_stylesheet_style(cyc_a).unwrap();
        doc.upsert_stylesheet_style(cyc_b).unwrap();
        assert_eq!(
            doc.paragraph_styles().unwrap_err(),
            pgx2_model::ModelError::CyclicStyleInheritance(ObjectId(777))
        );
    }

    #[test]
    fn suite_16_table_cell_values_mutation_undo_redo_and_multipage_header_repeat() {
        let mut ed = DocumentBuilder::a4_korean()
            .heading1("다중 페이지 표 분할 테스트")
            .table(3, |t| {
                t.name("대형 재무표")
                    .column_widths_pt(&[160.0, 160.0, 160.0])
                    .row_height_pt(28.0)
                    .header_row(&[
                        ("항목", CellAlign::Auto),
                        ("수치", CellAlign::Right),
                        ("활성", CellAlign::Center),
                    ]);
                for i in 0..38 {
                    t.row_cells(vec![
                        TableCell::text(&format!("행 데이터 {}", i + 1)),
                        TableCell::number((i as f64) * 12.5),
                        TableCell {
                            value: CellValue::Bool(i % 2 == 0),
                            align: CellAlign::Center,
                            ..TableCell::default()
                        },
                    ]);
                }
            })
            .build_editor()
            .unwrap();

        let (scene, _) = ed.layout(Dpi::Css96).unwrap();
        assert!(scene.pages.len() >= 2);
        let p2_has_repeated_header = scene.pages[1].primitives.iter().any(|pr| match pr {
            PagePrimitive::TableSlice { rows, .. } => rows
                .first()
                .map(|r| r.cells[0].is_header && r.cells[0].display == "항목")
                .unwrap_or(false),
            _ => false,
        });
        assert!(p2_has_repeated_header);

        ed.session
            .mutate_table_cell(0, 1, 1, TableCell::number(999.25))
            .unwrap();
        assert_eq!(
            ed.session.doc.tables().unwrap()[0].get_cell(1, 1).value,
            CellValue::Number(999.25)
        );
        ed.undo().unwrap();
        assert_eq!(
            ed.session.doc.tables().unwrap()[0].get_cell(1, 1).value,
            CellValue::Number(0.0)
        );
        ed.redo().unwrap();
        assert_eq!(
            ed.session.doc.tables().unwrap()[0].get_cell(1, 1).value,
            CellValue::Number(999.25)
        );
    }

    #[test]
    fn suite_17_callout_inline_image_footnote_same_page_and_hit_testing() {
        let mut ed = DocumentBuilder::a4_korean()
            .callout(
                "핵심 설계",
                "콜아웃 박스 배경과 테두리가 정확한 픽셀 좌표에 배치됩니다.",
            )
            .inline_image("diagram.png", vec![0x89, b'P', b'N', b'G'], 240.0, 48.0)
            .paragraph_with_footnote(
                "각주가 달린 문장입니다",
                "같은 페이지 하단에 구분선과 함께 배치됩니다.",
                " 이어지는 본문입니다.",
                TextAlignment::Justified,
            )
            .build_editor()
            .unwrap();

        let (scene, _) = ed.layout(Dpi::Css96).unwrap();
        assert_eq!(scene.pages.len(), 1);
        let prims = &scene.pages[0].primitives;
        assert!(prims
            .iter()
            .any(|p| matches!(p, PagePrimitive::CalloutBox { .. })));
        assert!(prims
            .iter()
            .any(|p| matches!(p, PagePrimitive::ImageBox { .. })));
        assert!(prims
            .iter()
            .any(|p| matches!(p, PagePrimitive::FootnoteSeparator { .. })));

        let first_line = &scene.pages[0].lines[0];
        let hit = scene
            .hit_test_utf16(0, FpPt(first_line.x.0 + 64), FpPt(first_line.y.0 + 64))
            .expect("hit test first line");
        assert_eq!(hit, first_line.utf16_start);
    }

    #[test]
    fn suite_18_query_optimizer_explain_analyze_and_fast_in_place_block_patch() {
        let paragraphs = (0..120)
            .map(|i| {
                format!(
                    "{}번 문단: 쿼리 옵티마이저 EXPLAIN ANALYZE 및 제자리 블록 패치 검증 텍스트입니다.",
                    i
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let doc = PagesDocument::new_blank_korean_a4(&paragraphs).unwrap();
        let mut ed = Editor::from_session(EditorSession::new(doc), LayoutConfig::default());

        let (s1, r1) = ed.explain_analyze_layout(Dpi::Css96).unwrap();
        assert!(!r1.fast_in_place_patch);
        assert!(matches!(
            r1.plan.scan_strategy,
            PhysicalScanStrategy::VectorizedSequentialScan { .. }
        ));

        ed.session.type_char_coalesced(Utf16Offset(0), "★").unwrap();
        let (s2, r2) = ed.explain_analyze_layout(Dpi::Css96).unwrap();
        assert!(r2.fast_in_place_patch);
        assert_eq!(r2.actual_blocks_touched, 1);
        assert_eq!(s1.pages.len(), s2.pages.len());
        assert!(s2.pages[0].lines[0].text.starts_with('★'));

        let tree = r2.format_tree(&ed.optimizer.stats);
        assert!(tree.contains("[ANALYZE]"));
        assert!(tree.contains("fast_in_place=true"));
    }

    #[test]
    fn suite_19_bresenham_justify_glue_and_noto_opentype_ttc_subpixel_precision() {
        for (extra_px, gaps) in [(17, 5), (0, 8), (43, 11), (1, 1), (99, 7)] {
            let dist = distribute_justify_glue_q26(extra_px * 64, gaps);
            assert_eq!(dist.len(), gaps);
            let sum: i32 = dist.iter().sum();
            assert_eq!(sum, extra_px * 64);
        }

        let ttc = Path::new("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc");
        if ttc.exists() {
            let ot = OpenTypeMetrics::load_path(ttc, "KR").unwrap();
            assert_eq!(ot.advance_q26('한', FpPt::from_f32(12.0)), 707);
        }

        let idx = BitRankUtfIndex::build("가나다😀ABC");
        assert_eq!(idx.to_utf16(Utf8Offset(9)).unwrap(), Utf16Offset(3));
        assert_eq!(idx.to_utf16(Utf8Offset(13)).unwrap(), Utf16Offset(5));
        assert_eq!(idx.snap_utf16_floor(4), Utf16Offset(3));
    }

    #[test]
    fn suite_20_character_formatting_hyperlink_and_explicit_footnote_deletion() {
        let doc = PagesDocument::new_blank_korean_a4("클린룸 엔진 하이퍼링크 및 문자 서식 테스트")
            .unwrap();
        let mut ed = Editor::from_session(EditorSession::new(doc), LayoutConfig::default());

        ed.session
            .apply_character_style(
                Utf16Offset(0),
                Utf16Offset(3),
                CharacterStyleSummary {
                    bold: true,
                    italic: true,
                    strikethru: true,
                    ..CharacterStyleSummary::default()
                },
            )
            .unwrap();
        ed.session
            .insert_hyperlink(Utf16Offset(7), Utf16Offset(12), "https://example.org/pgx2")
            .unwrap();
        ed.session
            .insert_footnote_at(Utf16Offset(12), "임시 각주 본문")
            .unwrap();

        let md = ed.to_markdown().unwrap();
        assert!(md.contains("**"));
        assert!(md.contains("~~"));
        assert!(md.contains("[하이퍼링크](https://example.org/pgx2)"));
        assert!(md.contains("[^1]: 임시 각주 본문"));

        ed.session.delete_footnote_at(Utf16Offset(12)).unwrap();
        let md_after = ed.to_markdown().unwrap();
        assert!(!md_after.contains("[^1]"));

        let dummy =
            ArchiveObject::new_single(ObjectId(999), 2001, vec![1, 0, 5], RawMessage::default());
        assert_eq!(dummy.primary_type(), Some(2001));
    }

    #[test]
    fn suite_21_real_corpus_sections_column_styles_and_floating_drawables_upgrade() {
        for &(name, _) in REAL_SAMPLE_CORPUS {
            let mut ed = Editor::open_path(&sample_pages_path(name)).unwrap();
            let col_styles = ed.session.doc.column_styles().unwrap();
            assert!(
                !col_styles.is_empty(),
                "{} should decode column styles",
                name
            );
            assert!(
                col_styles
                    .values()
                    .any(|cs| cs.identifier.contains("column-style")
                        || cs.columns.column_count() >= 1),
                "{} missing default column style",
                name
            );
            let sections = ed.session.doc.sections().unwrap();
            assert!(!sections.is_empty(), "{} should decode >= 1 section", name);
            let shapes = ed.session.doc.floating_shapes().unwrap();
            assert!(shapes.is_empty());
        }

        let fmt_bytes = fs::read(sample_pages_path("formatting.pages")).unwrap();
        let mut ed = Editor::open_bytes(&fmt_bytes).unwrap();
        let total_u16 = ed.session.utf_index().total_utf16();
        ed.session
            .set_column_layout_range(
                Utf16Offset(0),
                total_u16,
                ColumnLayoutSpec::equal(2, 18.0),
                true,
                true,
            )
            .unwrap();

        let sh_id = ed.session.doc.allocate_object_id().unwrap();
        let st_id = ed.session.doc.allocate_object_id().unwrap();
        let sty_id = ed.session.doc.allocate_object_id().unwrap();
        ed.session
            .insert_floating_shape(FloatingShape {
                shape_id: sh_id,
                style_id: Some(sty_id),
                storage_id: st_id,
                anchor: ShapeAnchor::PageFloating { page_index: 0 },
                x_pt: 215.0,
                y_pt: 150.0,
                width_pt: 165.0,
                height_pt: 82.0,
                corner_radius_pt: 6.0,
                padding_pt: [10.0, 8.0, 10.0, 8.0],
                fill_color: Some(RgbaColor {
                    r: 254,
                    g: 249,
                    b: 195,
                    a: 255,
                }),
                stroke_color: Some(RgbaColor {
                    r: 30,
                    g: 58,
                    b: 95,
                    a: 255,
                }),
                stroke_width_pt: 1.0,
                has_shadow: true,
                wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 10.0 },
                vertical_align: VerticalTextAlign::Middle,
                internal_columns: ColumnLayoutSpec::single(),
                z_order: 1,
                text: "Real Corpus Floating Callout\nPreserves all footnotes and tracked changes."
                    .to_string(),
                para_runs: Vec::new(),
                char_runs: Vec::new(),
            })
            .unwrap();

        let saved = ed.flush_and_save_pages_bytes().unwrap();
        let mut reopened = Editor::open_bytes(&saved).unwrap();
        assert_eq!(reopened.session.doc.footnotes().unwrap().len(), 1);
        assert_eq!(reopened.session.doc.hyperlinks().unwrap().len(), 1);
        assert_eq!(reopened.session.doc.tracked_changes().unwrap().len(), 2);
        assert_eq!(
            reopened.session.doc.sections().unwrap()[0].columns,
            ColumnLayoutSpec::equal(2, 18.0)
        );
        let r_shapes = reopened.session.doc.floating_shapes().unwrap();
        assert_eq!(r_shapes.len(), 1);
        assert!(r_shapes[0].text.contains("Real Corpus Floating Callout"));
        let (scene, _) = reopened.layout(Dpi::Css96).unwrap();
        let svg = scene.render_page_svg_dpi(0, Dpi::Css96).unwrap();
        assert!(svg.contains("filter=\"url(#float-shadow)\""));
    }

    #[test]
    fn suite_22_multicolumn_equal_nonequal_continuous_and_nextpage_sections() {
        let mut ed = DocumentBuilder::a4_korean()
            .heading1("1단 전체 폭 표제 배너")
            .paragraph("동일 페이지 안에서 1단 배너 바로 아래 2단 균등 레이아웃과 3단 비균등 레이아웃을 전환합니다.")
            .section_break_columns("2단 본문", SectionStartKind::ContinuousSamePage, 2, 18.0, true)
            .paragraph_justified("2단 좌측 열 첫 문단입니다. 열 폭과 구분선 픽셀 스냅을 검증합니다.")
            .paragraph_justified("2단 좌측 열 둘째 문단입니다. 한국어 어절 경계 줄바꿈을 유지합니다.")
            .paragraph_justified("2단 우측 열 셋째 문단입니다. 열 균형 알고리즘으로 우측 열에 배치됩니다.")
            .paragraph_justified("2단 우측 열 넷째 문단입니다. 좌우 열 X 좌표가 서로 겹치지 않습니다.")
            .section_break_custom_columns(
                "3단 비균등 요약",
                SectionStartKind::ContinuousSamePage,
                &[120.0, 211.0, 120.0],
                &[18.0, 18.0],
                true,
            )
            .paragraph("좌측 좁은 열 요약입니다.")
            .paragraph("중앙 넓은 열 핵심 아키텍처 요약 문단입니다.")
            .paragraph("우측 좁은 열 결론입니다.")
            .section_break_columns("2페이지 2단 부록", SectionStartKind::NextPage, 2, 20.0, false)
            .paragraph("NextPage 섹션 브레이크 이후 새 페이지에서 시작하는 첫 열입니다.")
            .paragraph("새 페이지의 두 번째 열 문단입니다.")
            .build_editor()
            .unwrap();

        let secs = ed.session.doc.sections().unwrap();
        assert_eq!(secs.len(), 4);
        assert_eq!(secs[0].columns.column_count(), 1);
        assert_eq!(secs[1].columns.column_count(), 2);
        assert_eq!(secs[2].columns.column_count(), 3);
        assert_eq!(secs[3].start_kind, SectionStartKind::NextPage);

        let (scene, _) = ed.layout(Dpi::Css96).unwrap();
        assert_eq!(scene.pages.len(), 2);

        let sec1_col0: Vec<_> = scene
            .block_metrics
            .iter()
            .filter(|b| b.section_index == 1 && b.column_index == 0 && b.line_count > 0)
            .collect();
        let sec1_col1: Vec<_> = scene
            .block_metrics
            .iter()
            .filter(|b| b.section_index == 1 && b.column_index == 1 && b.line_count > 0)
            .collect();
        assert!(!sec1_col0.is_empty());
        assert!(!sec1_col1.is_empty());
        assert!(sec1_col0[0].x_right.0 <= sec1_col1[0].x_left.0);

        let rule_count = scene.pages[0]
            .primitives
            .iter()
            .filter(|p| matches!(p, PagePrimitive::ColumnRule { .. }))
            .count();
        assert_eq!(rule_count, 3);

        let saved = ed.save_pages_bytes().unwrap();
        let mut reopened = Editor::open_bytes(&saved).unwrap();
        let r_secs = reopened.session.doc.sections().unwrap();
        assert_eq!(r_secs.len(), 4);
        assert_eq!(r_secs[2].columns.column_count(), 3);
    }

    #[test]
    fn suite_23_floating_drawable_shapes_page_and_text_anchored_wire_roundtrip() {
        let mut ed = DocumentBuilder::a4_korean()
            .heading1("부동 도형 및 텍스트 고정 도형 왕복 검증")
            .floating_text_box(|fb| {
                fb.page(0)
                    .rect_pt(330.0, 96.0, 210.0, 110.0)
                    .corner_radius_pt(8.0)
                    .padding_pt(12.0, 10.0, 12.0, 10.0)
                    .fill_rgba(240, 249, 255, 255)
                    .stroke_rgba(3, 105, 161, 255, 1.5)
                    .shadow(true)
                    .wrap_around(12.0)
                    .vertical_align(VerticalTextAlign::Middle)
                    .internal_columns(2, 10.0)
                    .z_order(2)
                    .heading("내부 2단 부동 상자")
                    .paragraph("좌측 내부 열 텍스트입니다.")
                    .paragraph("우측 내부 열 텍스트입니다.");
            })
            .paragraph_justified("본문 첫 문단입니다. 우측 상단 부동 상자 옆에서 줄바꿈됩니다.")
            .floating_text_box(|fb| {
                fb.text_anchored_here()
                    .rect_pt(60.0, 260.0, 460.0, 64.0)
                    .wrap_above_below(8.0)
                    .vertical_align(VerticalTextAlign::Bottom)
                    .z_order(4)
                    .heading("텍스트 고정 배너 상자")
                    .paragraph("상하 분리(AboveAndBelow) 텍스트 둘러싸기 모드를 검증합니다.");
            })
            .paragraph_justified("상하 분리 부동 상자 아래로 점프해 배치되는 후속 본문 문단입니다.")
            .build_editor()
            .unwrap();

        let shapes = ed.session.doc.floating_shapes().unwrap();
        assert_eq!(shapes.len(), 2);
        let page_sh = shapes
            .iter()
            .find(|s| matches!(s.anchor, ShapeAnchor::PageFloating { page_index: 0 }))
            .unwrap();
        assert_eq!(page_sh.internal_columns.column_count(), 2);
        assert_eq!(page_sh.vertical_align, VerticalTextAlign::Middle);

        let anchored_sh = shapes
            .iter()
            .find(|s| matches!(s.anchor, ShapeAnchor::TextAnchored { .. }))
            .unwrap();
        assert_eq!(
            anchored_sh.wrap_mode,
            TextWrapMode::AboveAndBelow { margin_pt: 8.0 }
        );

        let sid0 = page_sh.shape_id;
        ed.session
            .doc
            .update_floating_shape_text(sid0, "갱신된 부동 상자 제목\n좌측 열\n우측 열")
            .unwrap();

        let md = ed.to_markdown().unwrap();
        assert!(md.contains("> 갱신된 부동 상자 제목"));

        let bytes = ed.flush_and_save_pages_bytes().unwrap();
        let mut reopened = Editor::open_bytes(&bytes).unwrap();
        let shapes2 = reopened.session.doc.floating_shapes().unwrap();
        assert_eq!(shapes2.len(), 2);
        assert!(shapes2
            .iter()
            .any(|s| s.text.contains("갱신된 부동 상자 제목")));
    }

    #[test]
    fn suite_24_floating_wrap_bitgrid_parity_and_foreground_zorder_hit_testing() {
        let obs = vec![
            WrapObstacle {
                shape_id: ObjectId(9001),
                x_left_q26: 200 * 64,
                x_right_q26: 360 * 64,
                y_top_q26: 120 * 64,
                y_bottom_q26: 220 * 64,
                full_width_barrier: false,
            },
            WrapObstacle {
                shape_id: ObjectId(9002),
                x_left_q26: 54 * 64,
                x_right_q26: 540 * 64,
                y_top_q26: 340 * 64,
                y_bottom_q26: 400 * 64,
                full_width_barrier: true,
            },
        ];
        let mut grid = FloatingWrapBitGrid::new();
        for &o in &obs {
            grid.insert_obstacle(o);
        }
        assert!(grid.occupied_band_count() > 0);

        for band in 0..200 {
            let y_q26 = (band * 4) * 64;
            let fast = grid.resolve_band(54 * 64, 230 * 64, y_q26, 16 * 64, 48 * 64);
            let naive = naive_resolve_band_scan(&obs, 54 * 64, 230 * 64, y_q26, 16 * 64, 48 * 64);
            assert_eq!(fast, naive, "bitgrid mismatch at y_pt={}", band * 4);
        }

        let long_para =
            "부동 텍스트 상자 둘러싸기 정밀 검증을 위한 한국어 긴 문단입니다. ".repeat(18);
        let mut ed = DocumentBuilder::a4_korean()
            .floating_text_box(|fb| {
                fb.page(0)
                    .rect_pt(320.0, 90.0, 210.0, 95.0)
                    .wrap_around(10.0)
                    .z_order(1)
                    .heading("하위 Z-Order 상자")
                    .paragraph("우측 여백 둘러싸기 상자");
            })
            .floating_text_box(|fb| {
                fb.page(0)
                    .rect_pt(350.0, 110.0, 160.0, 60.0)
                    .wrap_none_overlay()
                    .z_order(5)
                    .heading("최상위 오버레이 상자");
            })
            .paragraph_justified(&long_para)
            .build_editor()
            .unwrap();

        let floating = ed.session.doc.floating_shapes().unwrap();
        let top_id = floating.iter().find(|s| s.z_order == 5).unwrap().shape_id;

        let (scene, _) = ed.layout(Dpi::Css96).unwrap();
        let p0 = &scene.pages[0];
        for ln in &p0.lines {
            let ly0 = ln.y.to_f32();
            let ly1 = (ln.y.0 + ln.height.0) as f32 / 64.0;
            if ly1 > 80.0 && ly0 < 195.0 {
                let right_edge = (ln.x.0 + ln.width.0) as f32 / 64.0;
                assert!(
                    right_edge <= 311.5,
                    "wrapped line collided with floating box: right_edge={}",
                    right_edge
                );
            }
        }

        let hit = scene
            .hit_test_target(0, FpPt::from_f32(380.0), FpPt::from_f32(130.0))
            .expect("hit overlapping floating shapes");
        assert!(matches!(
            hit,
            HitTarget::FloatingShape { shape_id, .. } if shape_id == top_id
        ));
    }

    #[test]
    fn suite_25_spatial_2d_query_optimizer_column_and_floating_box_pruning() {
        let mut ed = DocumentBuilder::a4_korean()
            .columns_with_rule(2, 20.0, true)
            .floating_text_box(|fb| {
                fb.page(0)
                    .rect_pt(380.0, 100.0, 150.0, 80.0)
                    .wrap_around(8.0)
                    .heading("우측 열 전용 부동 상자");
            })
            .paragraph("좌측 열 1번 문단입니다.")
            .paragraph("좌측 열 2번 문단입니다.")
            .paragraph("우측 열 3번 문단입니다.")
            .paragraph("우측 열 4번 문단입니다.")
            .build_editor()
            .unwrap();

        let _ = ed.layout(Dpi::Css96).unwrap();
        let left_plan = ed.explain_spatial_region(Dpi::Css96, 0, 50, 50, 340, 600);
        if let PhysicalScanStrategy::SpatialGridPruningScan {
            matched_blocks,
            pruned_blocks,
            matched_floating_shapes,
            pruned_floating_shapes,
            ..
        } = &left_plan.scan_strategy
        {
            assert!(!matched_blocks.is_empty());
            assert!(*pruned_blocks >= 1);
            assert!(matched_floating_shapes.is_empty());
            assert_eq!(*pruned_floating_shapes, 1);
        } else {
            panic!("expected SpatialGridPruningScan");
        }

        let right_plan = ed.explain_spatial_region(Dpi::Css96, 0, 410, 50, 740, 600);
        if let PhysicalScanStrategy::SpatialGridPruningScan {
            matched_floating_shapes,
            ..
        } = &right_plan.scan_strategy
        {
            assert_eq!(matched_floating_shapes.len(), 1);
        } else {
            panic!("expected SpatialGridPruningScan");
        }
    }

    #[test]
    fn suite_26_contracts_fixed_point_micro_pt_affine2d_and_security_budgets() {
        use pgx2_contracts::{Affine2DQ26, PgMicroPt, PointQ26, Q26Pt, RectQ26, SecurityBudget};

        let pt72 = PgMicroPt::from_int_pt(72);
        assert_eq!(pt72, PgMicroPt::ONE_INCH);
        assert_eq!(pt72.to_twips(), 1440);
        assert_eq!(pt72.to_emu(), 914_400);
        assert_eq!(pt72.to_pixels_round(96), 96);
        assert_eq!(pt72.to_pixels_round(300), 300);

        let sq = RectQ26::from_pt_xywh(100.0, 100.0, 100.0, 100.0);
        let rot = Affine2DQ26::rotation_deg_around(45.0, sq.center());
        let aabb = rot.transformed_aabb(sq);
        assert!((aabb.width().to_pt_f32() - 141.421).abs() < 0.2);
        assert_eq!(
            aabb.center(),
            PointQ26::new(Q26Pt::from_int_pt(150), Q26Pt::from_int_pt(150))
        );

        let budget = SecurityBudget::strict_default();
        assert_eq!(
            budget.check_pbkdf2_iterations(0).unwrap_err().code(),
            "PGX2-B004"
        );
        assert_eq!(
            budget
                .check_pbkdf2_iterations(5_000_000)
                .unwrap_err()
                .code(),
            "PGX2-B004"
        );
        assert_eq!(budget.check_xml_depth(500).unwrap_err().code(), "PGX2-B005");
    }

    #[test]
    fn suite_27_nist_sha_aes_rfc3394_and_midstate_pbkdf2_equivalence() {
        use pgx2_crypto::{
            aes128_cbc_decrypt_pkcs7, aes128_cbc_encrypt_pkcs7, aes128_key_unwrap, aes128_key_wrap,
            aes256_cbc_decrypt_pkcs7, aes256_cbc_encrypt_pkcs7, aes256_key_unwrap, aes256_key_wrap,
            decode_hex, encode_hex_lower, pbkdf2_hmac_sha1_midstate, pbkdf2_hmac_sha1_naive,
            pbkdf2_hmac_sha256_midstate, sha1_digest, sha256_digest,
        };

        assert_eq!(
            encode_hex_lower(&sha1_digest(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            encode_hex_lower(&sha256_digest(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let mut k_fast = [0u8; 32];
        let mut k_naive = [0u8; 32];
        pbkdf2_hmac_sha1_midstate(
            b"CleanRoomPass!2026",
            b"PagesSalt0123456",
            2048,
            &mut k_fast,
        );
        pbkdf2_hmac_sha1_naive(
            b"CleanRoomPass!2026",
            b"PagesSalt0123456",
            2048,
            &mut k_naive,
        );
        assert_eq!(k_fast, k_naive);

        let mut sha256_dk = [0u8; 32];
        pbkdf2_hmac_sha256_midstate(b"password", b"salt", 2, &mut sha256_dk);
        assert_eq!(
            encode_hex_lower(&sha256_dk),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );

        let k128: [u8; 16] = decode_hex("2b7e151628aed2a6abf7158809cf4f3c")
            .unwrap()
            .try_into()
            .unwrap();
        let iv: [u8; 16] = [0x11; 16];
        let msg = b"Apple Pages clean-room AES-128-CBC and AES-256-CBC PKCS7 payload check!";
        let ct128 = aes128_cbc_encrypt_pkcs7(&k128, &iv, msg);
        assert_eq!(aes128_cbc_decrypt_pkcs7(&k128, &iv, &ct128).unwrap(), msg);

        let k256: [u8; 32] = sha256_digest(b"aes256-master-key");
        let ct256 = aes256_cbc_encrypt_pkcs7(&k256, &iv, msg);
        assert_eq!(aes256_cbc_decrypt_pkcs7(&k256, &iv, &ct256).unwrap(), msg);

        let w128 = aes128_key_wrap(&k128, &k256).unwrap();
        assert_eq!(aes128_key_unwrap(&k128, &w128).unwrap(), k256);

        let mut bad_w = w128.clone();
        bad_w[0] ^= 0x01;
        assert!(aes128_key_unwrap(&k128, &bad_w).is_err());

        let w256 = aes256_key_wrap(&k256, &k256).unwrap();
        assert_eq!(aes256_key_unwrap(&k256, &w256).unwrap(), k256);
    }

    #[test]
    fn suite_28_published_pages14_iwpv2_biscuit1987_and_legacy09_verifier_vectors() {
        use pgx2_crypto::{
            encode_hex_lower, sha256_digest, CryptoError, Iwpv2Verifier, LEGACY09_FIXED_SALT,
        };

        let pages14_line = "$iwork$1$2$1$100000$762bb8ba157d243841841407dc4d4efb$c7766893aad3789cb5710eb53f6c94da$26d4b3f994f589e25b582bbcc0c3d305e7e6d5b196aa73bf72b09bec9c66f47f7bd16850bdf575dc9988e45f747384644618fe12df5e43c115a864347d397563";
        let v = Iwpv2Verifier::from_hashcat_23300_line(pages14_line).unwrap();
        let budget = SecurityBudget::strict_default();
        let (key, token) = v.verify_password("Biscuit1987", &budget).unwrap();
        assert_eq!(encode_hex_lower(&key), "43a463e010f16bc9f19f37094793c37f");
        assert_eq!(
            encode_hex_lower(&sha256_digest(&token)[..16]),
            "8b3b774a2171834f30bc0e91cfa43750"
        );
        assert_eq!(
            v.verify_password("", &budget).unwrap_err(),
            CryptoError::EmptyPassword
        );
        assert_eq!(
            v.verify_password("WrongPass", &budget).unwrap_err(),
            CryptoError::InvalidPassword
        );

        let mut salt09 = [0u8; 16];
        salt09[..8].copy_from_slice(LEGACY09_FIXED_SALT);
        let mut key09 = [0u8; 16];
        pgx2_crypto::pbkdf2_hmac_sha1_midstate(
            b"Legacy09Key",
            LEGACY09_FIXED_SALT,
            4000,
            &mut key09,
        );
        let tok09 = [0x42u8; 32];
        let hash09 = sha256_digest(&tok09);
        let mut plain64 = [0u8; 64];
        plain64[..32].copy_from_slice(&tok09);
        plain64[32..].copy_from_slice(&hash09);
        let iv09 = [0x24u8; 16];
        let ct09 = pgx2_crypto::aes128_cbc_encrypt_raw(&key09, &iv09, &plain64).unwrap();
        let mut enc_arr = [0u8; 64];
        enc_arr.copy_from_slice(&ct09);
        let v09 = Iwpv2Verifier {
            version: 1,
            format: 1,
            iterations: 4000,
            salt: salt09,
            salt_len: 8,
            iv: iv09,
            encrypted_check: enc_arr,
        };
        let line09 = v09.to_hashcat_23300_line();
        assert!(line09.starts_with("$iwork$2$1$1$4000$"));
        let reparsed09 = Iwpv2Verifier::from_hashcat_23300_line(&line09).unwrap();
        let (derived09, _) = reparsed09.verify_password("Legacy09Key", &budget).unwrap();
        assert_eq!(derived09, key09);
    }

    #[test]
    fn suite_29_all_six_real_pages_samples_encrypt_iwpv2_inspect_and_lossless_decrypt() {
        use pgx2::sha256_digest;

        let seed = sha256_digest(b"wave1-all-six-samples-iwpv2-seed");
        for &(name, _) in REAL_SAMPLE_CORPUS {
            let orig_bytes = fs::read(sample_pages_path(name)).unwrap();
            let mut ed_orig = Editor::open_bytes(&orig_bytes).unwrap();
            let orig_md = ed_orig.to_markdown().unwrap();
            let orig_tables = ed_orig.session.doc.tables().unwrap().len();
            let orig_fns = ed_orig.session.doc.footnotes().unwrap().len();
            let orig_links = ed_orig.session.doc.hyperlinks().unwrap().len();

            let pw = format!("Pw#{}", name);
            let hint = format!("hint-for-{}", name);
            let enc_zip = ed_orig
                .save_encrypted_pages_bytes_with_options(&pw, Some(&hint), 600, &seed)
                .unwrap();

            let (kind, summary_opt) = Editor::inspect_bytes(&enc_zip).unwrap();
            assert_eq!(kind, ContainerFormatKind::EncryptedIwpv2Zip);
            let summary = summary_opt.expect("encrypted summary");
            assert_eq!(summary.pbkdf2_iterations, 600);
            assert_eq!(summary.password_hint.as_deref(), Some(hint.as_str()));

            let blocked = Editor::open_bytes(&enc_zip)
                .err()
                .expect("expected PGX2-E102");
            assert_eq!(blocked.code, "PGX2-E102");

            let bad_pw = Editor::open_bytes_with_password(&enc_zip, "wrong-password")
                .err()
                .expect("expected PGX2-C002");
            assert_eq!(bad_pw.code, "PGX2-C002");
            assert_eq!(bad_pw.stage, DiagnosticStage::Crypto);

            let mut ed_dec = Editor::open_bytes_with_password(&enc_zip, &pw).unwrap();
            assert_eq!(
                ed_dec.to_markdown().unwrap(),
                orig_md,
                "markdown drift on {}",
                name
            );
            assert_eq!(ed_dec.session.doc.tables().unwrap().len(), orig_tables);
            assert_eq!(ed_dec.session.doc.footnotes().unwrap().len(), orig_fns);
            assert_eq!(ed_dec.session.doc.hyperlinks().unwrap().len(), orig_links);
            let (scene, _) = ed_dec.layout(Dpi::Css96).unwrap();
            assert!(!scene.pages.is_empty());
        }
    }

    #[test]
    fn suite_30_encrypted_query_optimizer_selective_member_pruning_on_go_magnetar() {
        use pgx2::sha256_digest;

        let mag_bytes = fs::read(sample_pages_path("iwaread_go-magnetar.pages")).unwrap();
        let mut mag_ed = Editor::open_bytes(&mag_bytes).unwrap();
        let orig_body = mag_ed.session.snapshot().text.clone();

        let seed = sha256_digest(b"magnetar-selective-pruning-seed");
        let enc_mag = mag_ed
            .save_encrypted_pages_bytes_with_options(
                "Magnetar#2026",
                Some("99-members"),
                500,
                &seed,
            )
            .unwrap();

        let (mut sel_ed, plan, dstats) =
            Editor::open_encrypted_projected(&enc_mag, "Magnetar#2026", false, false).unwrap();
        assert_eq!(dstats.decrypted_members, 3);
        assert!(dstats.pruned_encrypted_members >= 90);
        assert!(dstats.pruned_ciphertext_bytes >= 40_000);
        assert_eq!(sel_ed.session.snapshot().text, orig_body);

        let explain = plan.explain(&sel_ed.optimizer.stats);
        assert!(explain.contains("EncryptedSelectiveMemberScan"));
        assert!(explain.contains("EncryptedMemberPredicatePushdown"));

        let (scene, _) = sel_ed.layout(Dpi::Css96).unwrap();
        assert!(!scene.pages.is_empty());
    }

    #[test]
    fn suite_31_swar_deflate_and_rfc1952_gzip_flags_crc_and_corruption_guards() {
        use pgx2_legacy09::{deflate_compress_fast, gunzip_bytes, gzip_compress_bytes, GzipError};

        let xml_payload = "<sl:document><sf:p>SWAR 64비트 해시체인 DEFLATE 및 RFC 1952 GZIP 무결성 테스트</sf:p></sl:document>\n"
            .repeat(500);
        let raw_deflate = deflate_compress_fast(xml_payload.as_bytes());
        let inflated =
            inflate_raw_deflate(&raw_deflate, xml_payload.len(), 8 * 1024 * 1024).unwrap();
        assert_eq!(inflated, xml_payload.as_bytes());

        let mut gz = gzip_compress_bytes(xml_payload.as_bytes());
        let budget = SecurityBudget::strict_default();
        assert_eq!(gunzip_bytes(&gz, &budget).unwrap(), xml_payload.as_bytes());

        let mut with_fname = Vec::new();
        with_fname.extend_from_slice(&[0x1F, 0x8B, 0x08, 0x08, 0, 0, 0, 0, 0, 0x03]);
        with_fname.extend_from_slice(b"index.xml\0");
        with_fname.extend_from_slice(&gz[10..]);
        assert_eq!(
            gunzip_bytes(&with_fname, &budget).unwrap(),
            xml_payload.as_bytes()
        );

        let crc_pos = gz.len() - 8;
        gz[crc_pos] ^= 0xFF;
        assert!(matches!(
            gunzip_bytes(&gz, &budget).unwrap_err(),
            GzipError::Crc32Mismatch { .. }
        ));
    }

    #[test]
    fn suite_32_xml_arena_namespaces_entities_idref_cycle_guard_and_depth_budget() {
        use pgx2_legacy09::{XmlArena, XmlParseError};

        let xml = "<?xml version=\"1.0\"?><!-- comment --><sl:doc xmlns:sl=\"u:sl\" xmlns:sfa=\"u:sfa\"><sf:a sfa:ID=\"A1\" sf:val=\"&lt;한글&amp;&#x1F680;&gt;\"><![CDATA[raw<cdata>]]></sf:a><sf:a-ref sfa:IDREF=\"C1\"/><sf:b-ref sfa:ID=\"C1\" sfa:IDREF=\"C2\"/><sf:c-ref sfa:ID=\"C2\" sfa:IDREF=\"C1\"/></sl:doc>";
        let mut budget = SecurityBudget::strict_default();
        budget.max_idref_hops = 6;
        let arena = XmlArena::parse(xml, &budget).unwrap();
        let a1 = *arena.sfa_id_index.get("A1").unwrap();
        assert_eq!(arena.attr(a1, "val"), Some("<한글&🚀>"));
        assert_eq!(arena.collect_text_deep(a1), "raw<cdata>");

        let cyc = arena
            .children(arena.root)
            .nth(1)
            .expect("second child a-ref");
        let err = arena.resolve_ref_node(cyc, &budget).unwrap_err();
        assert!(matches!(err, XmlParseError::Budget(b) if b.code() == "PGX2-B008"));

        let mut shallow_budget = SecurityBudget::strict_default();
        shallow_budget.max_xml_depth = 3;
        let deep_xml = "<a><b><c><d/></c></b></a>";
        let derr = XmlArena::parse(deep_xml, &shallow_budget).err().unwrap();
        assert!(matches!(derr, XmlParseError::Budget(b) if b.code() == "PGX2-B005"));
    }

    #[test]
    fn suite_33_pages09_official_schema_multicolumn_table_footnote_link_and_rotated_shape() {
        use pgx2_legacy09::gzip_compress_bytes;

        let mut xml = String::new();
        xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        xml.push_str("<sl:document xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\" xmlns:sf=\"http://developer.apple.com/namespaces/sf\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:sl=\"http://developer.apple.com/namespaces/sl\" sl:version=\"72007061400\">\n");
        xml.push_str("  <sf:metadata><sf:title><sf:string sfa:string=\"Pages 09 Clean-Room Full Schema\"/></sf:title><sf:authors><sf:array-element><sf:string sfa:string=\"pgx2\"/></sf:array-element></sf:authors></sf:metadata>\n");
        xml.push_str("  <sl:slprint-info sfa:ID=\"SLPrintInfo-0\" sl:page-width=\"595.28\" sl:page-height=\"841.89\" sl:page-scale=\"1\"><sf:page-margins sfa:ID=\"SFWPMargins-0\" sf:top=\"56\" sf:left=\"54\" sf:bottom=\"56\" sf:right=\"54\" sf:header=\"28\" sf:footer=\"28\"/></sl:slprint-info>\n");
        xml.push_str("  <sf:stylesheet sfa:ID=\"SFSStylesheet-1\"><sf:styles>\n");
        xml.push_str("    <sf:paragraphstyle sfa:ID=\"p-body\" sf:ident=\"paragraph-style-default\" sf:name=\"Body\"/>\n");
        xml.push_str("    <sf:paragraphstyle sfa:ID=\"p-h1\" sf:ident=\"paragraph-style-heading-1\" sf:name=\"Heading 1\"/>\n");
        xml.push_str("    <sf:characterstyle sfa:ID=\"c-bold\" sf:ident=\"char-bold\"><sf:property-map><sf:bold><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:bold></sf:property-map></sf:characterstyle>\n");
        xml.push_str("    <sf:layoutstyle sfa:ID=\"lay-2col\" sf:ident=\"lay-2col\"><sf:property-map><sf:columns><sf:columns sf:equal-columns=\"true\" sf:number-of-columns=\"2\" sf:equal-column-gap=\"20\"/></sf:columns><sf:columnRule><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:columnRule></sf:property-map></sf:layoutstyle>\n");
        xml.push_str("    <sf:graphic-style sfa:ID=\"gs-rot\" sf:ident=\"gs-rot\"><sf:property-map><sf:fill><sf:color xsi:type=\"sfa:calibrated-rgb-color-type\" sfa:r=\"0.99\" sfa:g=\"0.98\" sfa:b=\"0.88\" sfa:a=\"1\"/></sf:fill><sf:stroke><sf:stroke sf:width=\"1.2\"><sf:color xsi:type=\"sfa:calibrated-rgb-color-type\" sfa:r=\"0.12\" sfa:g=\"0.23\" sfa:b=\"0.37\" sfa:a=\"1\"/></sf:stroke></sf:stroke><sf:shadow><sf:shadow sf:angle=\"45\" sf:offset=\"4\" sf:radius=\"6\" sf:opacity=\"0.4\"/></sf:shadow><sf:external-text-wrap><sf:external-text-wrap sf:inline-wrap-enabled=\"true\" sf:type=\"around\" sf:margin=\"10\"/></sf:external-text-wrap></sf:property-map></sf:graphic-style>\n");
        xml.push_str("  </sf:styles></sf:stylesheet>\n");
        xml.push_str("  <sf:headers><sf:header sf:name=\"SFWPDefaultOddHeaderIdentifier\"><sf:text-storage sf:kind=\"header\" sfa:ID=\"H-1\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:p sf:style=\"p-body\">Pages 09 Header</sf:p></sf:text-body></sf:text-storage></sf:header></sf:headers>\n");
        xml.push_str("  <sl:drawables><sl:page-group sl:page=\"0\">\n");
        xml.push_str("    <sf:drawable-shape sfa:ID=\"Shape-Rot45\" sfa:sfclass=\"shape\">\n");
        xml.push_str("      <sf:geometry sfa:ID=\"G-1\" sf:angle=\"45\"><sf:naturalSize sfa:w=\"100\" sfa:h=\"100\"/><sf:size sfa:w=\"100\" sfa:h=\"100\"/><sf:position sfa:x=\"240\" sfa:y=\"180\"/></sf:geometry>\n");
        xml.push_str("      <sf:style><sf:graphic-style-ref sfa:IDREF=\"gs-rot\"/></sf:style>\n");
        xml.push_str("      <sf:text><sf:text-storage sfa:ID=\"BS-1\" sf:kind=\"textbox\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:layout sf:style=\"layout-style-default\"><sf:p sf:style=\"p-body\">45도 회전 부동 도형</sf:p></sf:layout></sf:text-body></sf:text-storage></sf:text>\n");
        xml.push_str("    </sf:drawable-shape>\n");
        xml.push_str("  </sl:page-group></sl:drawables>\n");
        xml.push_str("  <sf:text-storage sf:kind=\"body\" sfa:ID=\"Body-1\">\n");
        xml.push_str("    <sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/>\n");
        xml.push_str("    <sf:attachments>\n");
        xml.push_str("      <sf:attachment sfa:ID=\"Att-Tbl\" sfa:sfclass=\"\" sf:kind=\"tabular-attachment\"><sf:tabular-info><sf:tabular-model sfa:ID=\"TM-09\" sf:name=\"Pages09Table\" sf:num-header-rows=\"1\"><sf:grid sf:numcols=\"2\" sf:numrows=\"2\"><sf:columns><sf:grid-column sf:width=\"120\"/><sf:grid-column sf:width=\"90\"/></sf:columns><sf:rows><sf:grid-row sf:height=\"24\"/><sf:grid-row sf:height=\"24\"/></sf:rows><sf:datasource><sf:t sf:col=\"0\" sf:row=\"0\" sf:v=\"항목\"/><sf:t sf:col=\"1\" sf:row=\"0\" sf:v=\"수치\"/><sf:t sf:col=\"0\" sf:row=\"1\" sf:v=\"압축률\"/><sf:n sf:col=\"1\" sf:row=\"1\" sf:v=\"91.4\"/></sf:datasource></sf:grid></sf:tabular-model></sf:tabular-info></sf:attachment>\n");
        xml.push_str("    </sf:attachments>\n");
        xml.push_str("    <sf:footnotes><sf:text-storage sfa:ID=\"FN-1\" sf:kind=\"footnote\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:p sf:style=\"p-body\"><sf:footnote-mark sf:mark=\"1\"/> 구형 Pages 09 각주 본문입니다.<sf:footnotebr/></sf:p></sf:text-body></sf:text-storage></sf:footnotes>\n");
        xml.push_str("    <sf:text-body>\n");
        xml.push_str("      <sf:section sf:name=\"Sec1\" sf:style=\"section-style-0\">\n");
        xml.push_str("        <sf:layout sf:style=\"lay-2col\">\n");
        xml.push_str(
            "          <sf:p sf:style=\"p-h1\">Pages 09 2단 마이그레이션 제목<sf:br/></sf:p>\n",
        );
        xml.push_str("          <sf:p sf:style=\"p-body\">한국어 본문과 <sf:span sf:style=\"c-bold\">굵은 강조</sf:span> 및 <sf:link href=\"https://developer.apple.com\">공식 링크</sf:link>와 각주<sf:footnote sf:index=\"0\" sf:autonumber=\"YES\"/>가 함께 변환됩니다.<sf:br/></sf:p>\n");
        xml.push_str("          <sf:p sf:style=\"p-body\">회전된 부동 도형 주변으로 2단 본문이 안전하게 줄바꿈되는지 확인하는 추가 문단입니다. 좌우 열이 회전된 AABB 경계를 침범하지 않습니다.<sf:br/></sf:p>\n");
        xml.push_str("          <sf:p sf:style=\"p-body\"><sf:attachment-ref sfa:IDREF=\"Att-Tbl\" sf:kind=\"tabular-attachment\"/><sf:br/></sf:p>\n");
        xml.push_str("        </sf:layout>\n");
        xml.push_str("      </sf:section>\n");
        xml.push_str("    </sf:text-body>\n");
        xml.push_str("  </sf:text-storage>\n");
        xml.push_str("</sl:document>\n");

        let gz = gzip_compress_bytes(xml.as_bytes());
        let zip09 = write_stored_zip(&[
            ("index.xml.gz".to_string(), gz),
            ("Contents/PkgInfo".to_string(), b"BNDLpgs2".to_vec()),
        ])
        .unwrap();

        let (kind, _) = Editor::inspect_bytes(&zip09).unwrap();
        assert_eq!(kind, ContainerFormatKind::LegacyPages09XmlGzZip);

        let mut ed = Editor::open_bytes(&zip09).unwrap();
        assert_eq!(
            ed.session.doc.page_setup().unwrap().header_text,
            "Pages 09 Header"
        );
        assert_eq!(
            ed.session.doc.sections().unwrap()[0].columns.column_count(),
            2
        );
        assert_eq!(ed.session.doc.tables().unwrap().len(), 1);
        assert_eq!(ed.session.doc.footnotes().unwrap().len(), 1);
        assert_eq!(ed.session.doc.hyperlinks().unwrap().len(), 1);

        let shapes = ed.session.doc.floating_shapes().unwrap();
        assert_eq!(shapes.len(), 1);
        assert!(
            shapes[0].width_pt > 140.0,
            "rotated 100x100 square AABB width={}",
            shapes[0].width_pt
        );

        for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144] {
            let (scene, _) = ed.layout(dpi).unwrap();
            assert!(!scene.pages.is_empty());
            let svg = scene.render_page_svg_dpi(0, dpi).unwrap();
            assert!(svg.contains("45도 회전 부동 도형"));
        }
    }

    #[test]
    fn suite_34_pages09_directory_bundle_topology_auto_open_and_edit() {
        let tmp_dir = std::env::temp_dir().join("pgx2_legacy09_bundle_test.pages");
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(tmp_dir.join("Contents")).unwrap();

        let mut base_ed = DocumentBuilder::a4_korean()
            .heading1("디렉터리 번들 Pages 09 테스트")
            .paragraph("번들 폴더 안의 index.xml.gz를 자동으로 감지해 최신 편집 세션으로 엽니다.")
            .build_editor()
            .unwrap();
        let xml09 = base_ed.export_pages09_xml().unwrap();
        let gz = pgx2::gzip_compress_bytes(xml09.as_bytes());
        fs::write(tmp_dir.join("index.xml.gz"), gz).unwrap();
        fs::write(tmp_dir.join("Contents/PkgInfo"), b"BNDLpgs2").unwrap();

        let (kind, _) = Editor::inspect_path(&tmp_dir).unwrap();
        assert_eq!(kind, ContainerFormatKind::LegacyPages09PackageDir);

        let mut reopened = Editor::open_path(&tmp_dir).unwrap();
        assert!(reopened
            .to_markdown()
            .unwrap()
            .contains("디렉터리 번들 Pages 09 테스트"));
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn suite_35_all_six_real_pages_samples_bidirectional_pages09_export_and_reimport() {
        for &(name, _) in REAL_SAMPLE_CORPUS {
            let orig_bytes = fs::read(sample_pages_path(name)).unwrap();
            let mut ed = Editor::open_bytes(&orig_bytes).unwrap();
            let orig_tables = ed.session.doc.tables().unwrap().len();
            let orig_fns = ed.session.doc.footnotes().unwrap().len();
            let orig_links = ed.session.doc.hyperlinks().unwrap().len();

            let zip09 = ed.export_pages09_zip_bytes(true).unwrap();
            let (kind, _) = Editor::inspect_bytes(&zip09).unwrap();
            assert_eq!(kind, ContainerFormatKind::LegacyPages09XmlGzZip);

            let mut reimported = Editor::open_bytes(&zip09).unwrap();
            assert_eq!(
                reimported.session.doc.tables().unwrap().len(),
                orig_tables,
                "table count drift after 09 roundtrip on {}",
                name
            );
            assert_eq!(
                reimported.session.doc.footnotes().unwrap().len(),
                orig_fns,
                "footnote count drift after 09 roundtrip on {}",
                name
            );
            assert_eq!(
                reimported.session.doc.hyperlinks().unwrap().len(),
                orig_links,
                "hyperlink count drift after 09 roundtrip on {}",
                name
            );
            let (scene, _) = reimported.layout(Dpi::Css96).unwrap();
            assert!(!scene.pages.is_empty());
        }
    }

    #[test]
    fn suite_36_nested_index_zip_encrypted_iwpv2_roundtrip() {
        use pgx2::sha256_digest;

        let mut doc =
            PagesDocument::new_blank_korean_a4("중첩 Index.zip 암호화 토폴로지 왕복 검증").unwrap();
        doc.package.topology = ContainerTopology::NestedIndexZip;
        let mut ed = Editor::from_session(EditorSession::new(doc), LayoutConfig::default());

        let seed = sha256_digest(b"nested-index-zip-seed");
        let enc_bytes = ed
            .save_encrypted_pages_bytes_with_options("NestedPw#9", Some("nested"), 500, &seed)
            .unwrap();
        let (kind, _) = Editor::inspect_bytes(&enc_bytes).unwrap();
        assert_eq!(kind, ContainerFormatKind::EncryptedIwpv2Zip);

        let dec_ed = Editor::open_bytes_with_password(&enc_bytes, "NestedPw#9").unwrap();
        assert_eq!(
            dec_ed.session.doc.package.topology,
            ContainerTopology::NestedIndexZip
        );
        assert_eq!(
            dec_ed.session.snapshot().text,
            "중첩 Index.zip 암호화 토폴로지 왕복 검증"
        );
    }

    #[test]
    fn suite_37_engine_capability_manifest_and_work_capsule_fingerprint_audit() {
        use pgx2::WorkCapsule;

        let manifest = EngineCapabilityManifest::current();
        assert_eq!(manifest.engine_version, env!("CARGO_PKG_VERSION"));
        assert!(manifest.active_wave >= 8);
        assert_eq!(manifest.total_waves, 10);
        assert!(manifest.commands.iter().any(|c| c.name == "encrypt"));
        assert!(manifest.commands.iter().any(|c| c.name == "migrate-09"));
        assert!(manifest.commands.iter().any(|c| c.name == "inspect-font"));
        assert!(manifest.commands.iter().any(|c| c.name == "shape-text"));
        assert!(manifest.commands.iter().any(|c| c.name == "inspect-image"));
        assert!(manifest
            .commands
            .iter()
            .any(|c| c.name == "inspect-drawables"));

        let sample_bytes = fs::read(sample_pages_path("swifttext_Sample.pages")).unwrap();
        let (kind, _) = Editor::inspect_bytes(&sample_bytes).unwrap();
        let cap = WorkCapsule::new(kind, &sample_bytes, SecurityBudget::strict_default());
        assert_eq!(cap.format_kind, ContainerFormatKind::ModernIwaFlatZip);
        assert_eq!(cap.input_bytes, 97_957);
        assert_ne!(cap.fingerprint_fnv1a64, 0);
    }
}

#[cfg(test)]
mod wave2_typography;
#[cfg(test)]
mod wave3_image_drawable;
#[cfg(test)]
mod wave4_pagination;

#[cfg(test)]
mod wave10_v1_freeze;
#[cfg(test)]
mod wave5_table_calc;
#[cfg(test)]
mod wave6_chart_equation;
#[cfg(test)]
mod wave7_raster_pdf;
#[cfg(test)]
mod wave8_interop_wand;
#[cfg(test)]
mod wave9_ffi_wasm;
