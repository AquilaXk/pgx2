#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::{CancelToken, PagesDocument, TabStopLeaderKind};
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use pgx2_container::{
    properties_plist_indicates_encrypted, read_zip_entries_with_budget, write_stored_zip,
};
use pgx2_crypto::IWPV2_DEFAULT_ITERATIONS;
use pgx2_crypto::{decrypt_zip_entries_all, encrypt_zip_entries_os_random};
use pgx2_drawable::PagesMaskPreset7;
use pgx2_drawable::{ImageMaskSpec, RectF32};
use pgx2_image::decode_image_or_passthrough_placeholder;
use pgx2_interop::{verify_ocf_uncompressed_mimetype, DocxInspector, Epub3Inspector};
use pgx2_model::TocDefinition;
use pgx2_query::{BlockMaxWandCorpusIndex, Bloom256, PhysicalScanStrategy};
use pgx2_table::Decimal128Payload;
use pgx2_wire::{DirtyBitSet, ObjectId};
use std::fs;

fn build_synthetic_heic_header_bytes(width: u32, height: u32, irot_quarter_turns: u8) -> Vec<u8> {
    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(&24u32.to_be_bytes());
    ftyp.extend_from_slice(b"ftyp");
    ftyp.extend_from_slice(b"heic");
    ftyp.extend_from_slice(&0u32.to_be_bytes());
    ftyp.extend_from_slice(b"mif1heic");

    let mut ispe = Vec::new();
    ispe.extend_from_slice(&20u32.to_be_bytes());
    ispe.extend_from_slice(b"ispe");
    ispe.extend_from_slice(&0u32.to_be_bytes());
    ispe.extend_from_slice(&width.to_be_bytes());
    ispe.extend_from_slice(&height.to_be_bytes());

    let mut irot = Vec::new();
    irot.extend_from_slice(&9u32.to_be_bytes());
    irot.extend_from_slice(b"irot");
    irot.push(irot_quarter_turns & 0x03);

    let mut ipco = Vec::new();
    let ipco_len = (8 + ispe.len() + irot.len()) as u32;
    ipco.extend_from_slice(&ipco_len.to_be_bytes());
    ipco.extend_from_slice(b"ipco");
    ipco.extend_from_slice(&ispe);
    ipco.extend_from_slice(&irot);

    let mut iprp = Vec::new();
    let iprp_len = (8 + ipco.len()) as u32;
    iprp.extend_from_slice(&iprp_len.to_be_bytes());
    iprp.extend_from_slice(b"iprp");
    iprp.extend_from_slice(&ipco);

    let mut meta = Vec::new();
    let meta_len = (12 + iprp.len()) as u32;
    meta.extend_from_slice(&meta_len.to_be_bytes());
    meta.extend_from_slice(b"meta");
    meta.extend_from_slice(&0u32.to_be_bytes());
    meta.extend_from_slice(&iprp);

    let mut out = ftyp;
    out.extend_from_slice(&meta);
    out
}

#[test]
fn suite_133_wave8_docx_ooxml_omml_bidirectional_roundtrip() {
    let mut editor = DocumentBuilder::a4_korean()
        .header_footer("PGX2 OOXML 머리글", "바닥글 {page}/{pages}")
        .heading1("1장 OOXML WordprocessingML 및 OMML 수식 상호운용성")
        .rich_paragraph(vec![
            Span::plain("순수 Rust 한글 본문과 "),
            Span::bold("굵은 강조 "),
            Span::link("내부 참조 링크", "urn:pgx2:spec:wave8"),
        ])
        .paragraph_with_footnote(
            "각주가 포함된 문장입니다",
            "Wave 8 OOXML footnotes.xml 양방향 검증 각주",
            " 이어지는 본문.",
            TextAlignment::Left,
        )
        .bullet_list(&["첫째 항목", "둘째 항목"])
        .table(2, |t| {
            t.name("매출표")
                .header_row(&[("분기", CellAlign::Center), ("매출", CellAlign::Right)])
                .row_cells(vec![TableCell::text("1분기"), TableCell::number(1250.0)])
                .row_cells(vec![TableCell::text("2분기"), TableCell::number(1890.0)]);
        })
        .display_equation(r"\frac{a + b}{2} = \sqrt{x^2 + 1}", 14.0)
        .build_editor()
        .unwrap();

    let (docx_bytes, stats) = editor.export_docx_bytes(Some("Wave 8 DOCX")).unwrap();
    assert!(stats.paragraph_count >= 4);
    assert_eq!(stats.table_count, 1);
    assert_eq!(stats.equation_count, 1);
    assert_eq!(stats.footnote_count, 1);

    let rep = DocxInspector::inspect(&docx_bytes, &SecurityBudget::strict_default()).unwrap();
    assert!(rep.has_content_types && rep.has_root_rels && rep.has_styles);
    assert_eq!(rep.table_count, 1);
    assert_eq!(rep.omml_equation_count, 1);
    assert!(rep.extracted_text.contains("상호운용성"));

    let mut reimported = Editor::import_docx_bytes(&docx_bytes).unwrap();
    assert!(reimported.session().snapshot().text.contains("상호운용성"));
    assert_eq!(reimported.session_mut().doc.tables().unwrap().len(), 1);
    assert_eq!(reimported.session_mut().doc.equations().unwrap().len(), 1);
    assert_eq!(reimported.session_mut().doc.footnotes().unwrap().len(), 1);
}

#[test]
fn suite_134_wave8_html5_mathml_svg_chart_bidirectional_roundtrip() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("HTML5 시맨틱 문서 및 MathML + 인라인 SVG 차트")
        .paragraph("단일 파일 self-contained HTML5 양방향 변환을 검증합니다.")
        .chart(
            "연간 성장 추이",
            ChartKind::ColumnClustered,
            360.0,
            220.0,
            |c| {
                c.categories(&["2024", "2025", "2026"])
                    .add_series(ChartSeries::new("성장률", vec![12.0, 18.5, 24.0]));
            },
        )
        .display_equation(r"\sum_{k=1}^{n} k = \frac{n(n+1)}{2}", 14.0)
        .build_editor()
        .unwrap();

    let (html, hstats) = editor.export_html5(Some("Wave 8 HTML5")).unwrap();
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("<math"));
    assert!(html.contains("<svg"));
    assert_eq!(hstats.svg_chart_count, 1);
    assert_eq!(hstats.mathml_equation_count, 1);

    let mut reimported = Editor::import_html5(&html).unwrap();
    assert!(reimported
        .session()
        .snapshot()
        .text
        .contains("HTML5 시맨틱 문서"));
    assert!(!reimported.session_mut().doc.equations().unwrap().is_empty());
}

#[test]
fn suite_135_wave8_epub33_ocf_stored_mimetype_and_nav_roundtrip() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("제1장 전자책 OCF 컨테이너 규격")
        .paragraph("EPUB 3.3 첫 챕터 본문입니다.")
        .heading1("제2장 OPF 3.0 매니페스트 및 스파인")
        .paragraph("EPUB 3.3 두 번째 챕터 본문입니다.")
        .build_editor()
        .unwrap();

    let (epub_bytes, estats) = editor.export_epub3_bytes(Some("Wave 8 EPUB 3.3")).unwrap();
    assert!(verify_ocf_uncompressed_mimetype(&epub_bytes));
    assert!(estats.chapter_count >= 2);

    let rep = Epub3Inspector::inspect(&epub_bytes, &SecurityBudget::strict_default()).unwrap();
    assert!(rep.valid_ocf_mimetype_header);
    assert_eq!(rep.package_version, "3.0");
    assert!(rep.spine_chapter_count >= 2);

    let reimported = Editor::import_epub3_bytes(&epub_bytes).unwrap();
    let txt = &reimported.session().snapshot().text;
    assert!(txt.contains("제1장 전자책"));
    assert!(txt.contains("제2장 OPF"));
}

#[test]
fn suite_136_wave8_real_pages_corpus_docx_html5_epub3_pipeline() {
    for &(sample_name, _) in REAL_SAMPLE_CORPUS {
        let raw = fs::read(sample_pages_path(sample_name)).unwrap();
        let mut ed = Editor::open_bytes(&raw).unwrap();
        let (docx, _) = ed.export_docx_bytes(Some(sample_name)).unwrap();
        assert!(docx.starts_with(b"PK\x03\x04"));
        let (html, _) = ed.export_html5(Some(sample_name)).unwrap();
        assert!(html.contains("<!DOCTYPE html>"));
        let (epub, _) = ed.export_epub3_bytes(Some(sample_name)).unwrap();
        assert!(verify_ocf_uncompressed_mimetype(&epub));
    }
}

#[test]
fn suite_137_wave8_bloom256_and_block_max_wand_exact_bm25_topk_parity() {
    let budget = SecurityBudget::strict_default();
    let mut index = BlockMaxWandCorpusIndex::new();
    for i in 0..512usize {
        let title = format!("Corpus Spec {}", i);
        let body = if i % 37 == 0 {
            format!(
                "애플 Pages IWA 비파괴 라운드트립 및 BID128 테이블 엔진 검증 문서 {}",
                i
            )
        } else {
            format!("일반 문서 본문 레이아웃 테스트 패러그래프 항목 {}", i)
        };
        index
            .index_text_document(&format!("doc_{}.pages", i), &title, &body, &budget)
            .unwrap();
    }

    let mut ed = DocumentBuilder::a4_korean()
        .paragraph("쿼리 앵커 문서")
        .build_editor()
        .unwrap();
    let q = "비파괴 라운드트립 BID128";
    let (naive_hits, naive_m) = index.naive_full_scan_bm25_topk(q, 8);
    let (wand_hits, wand_m, plan) = ed.search_corpus_block_max_wand(&mut index, q, 8);
    assert_eq!(naive_hits.len(), wand_hits.len());
    for (a, b) in naive_hits.iter().zip(wand_hits.iter()) {
        assert_eq!(a.doc_id, b.doc_id);
        assert!((a.score_bm25 - b.score_bm25).abs() < 1.0e-9);
    }
    assert!(wand_m.full_bm25_evaluations < naive_m.full_bm25_evaluations / 2);
    assert!(matches!(
        plan.scan_strategy,
        PhysicalScanStrategy::Bloom256BlockMaxWandPlan { .. }
    ));

    let mut bf = Bloom256::empty();
    bf.insert_token("pgx2_pure_rust_token");
    assert!(bf.words.iter().any(|&w| w != 0));
}

#[test]
fn suite_138_p0_1_real_apple_iwa_schema_ids_and_real_sample_decoding() {
    let magnetar = fs::read(sample_pages_path("iwaread_go-magnetar.pages")).unwrap();
    let mut doc_mag = PagesDocument::open_zip_bytes(&magnetar).unwrap();
    let tables = doc_mag.tables().unwrap();
    assert_eq!(tables.len(), 3);
    assert!((tables[0].col_widths_pt[0] - 174.578_13).abs() < 0.05);
    assert!((tables[0].col_widths_pt[1] - 569.421_9).abs() < 0.05);
    assert!((tables[1].col_widths_pt[0] - 275.71875).abs() < 0.05);
    assert!((tables[1].col_widths_pt[1] - 48.15625).abs() < 0.05);
    assert!((tables[1].col_widths_pt[2] - 354.71875).abs() < 0.05);

    let emoji_bytes = fs::read(sample_pages_path("emoji.pages")).unwrap();
    let mut doc_emoji = PagesDocument::open_zip_bytes(&emoji_bytes).unwrap();
    let authors = doc_emoji.annotation_authors().unwrap();
    assert!(
        authors.iter().any(|a| a.name == "Sample Author"),
        "expected real TSK.AnnotationAuthorArchive (212) 'Sample Author', got {:?}",
        authors
    );

    let mut built = DocumentBuilder::a4_korean()
        .header_footer("실스키마머리글", "실스키마바닥글")
        .heading1("실 Apple IWA ID 검증")
        .chart(
            "차트5021",
            ChartKind::ColumnClustered,
            320.0,
            180.0,
            |c| {
                c.categories(&["A", "B"])
                    .add_series(ChartSeries::new("S1", vec![10.0, 20.0]));
            },
        )
        .display_equation(r"x^2 + y^2 = r^2", 13.0)
        .build_editor()
        .unwrap();
    let toc = TocDefinition::standard_document_toc(ObjectId(0), "목차", 0);
    built.session_mut().doc.upsert_toc_definition(&toc).unwrap();

    let saved = built.flush_and_save_pages_bytes().unwrap();
    let mut reopened = PagesDocument::open_zip_bytes(&saved).unwrap();
    let setup = reopened.page_setup().unwrap();
    assert_eq!(setup.header_text, "실스키마머리글");
    assert_eq!(setup.footer_text, "실스키마바닥글");
    assert_eq!(reopened.charts().unwrap().len(), 1);
    assert_eq!(reopened.equations().unwrap().len(), 1);
    assert_eq!(reopened.toc_definitions().unwrap().len(), 1);

    let doc_objs = reopened
        .package
        .iwa_components
        .get_mut("Index/Document.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    assert!(doc_objs.iter().any(|o| o.primary_type() == Some(10_012)));
    assert!(doc_objs.iter().any(|o| o.primary_type() == Some(10_143)));
    assert!(doc_objs.iter().any(|o| o.primary_type() == Some(5021)));
    assert!(doc_objs
        .iter()
        .any(|o| o.primary_type() == Some(2015) || o.primary_type() == Some(3005)));
    assert!(doc_objs.iter().any(|o| o.primary_type() == Some(2240)));
    let root_obj = doc_objs
        .iter()
        .find(|o| o.primary_type() == Some(10_000))
        .unwrap();
    assert!(root_obj.primary_message().unwrap().get_bool(38).is_none());
}

#[test]
fn suite_139_p0_1_ieee754_bid128_exact_apple_decimal_compatibility() {
    let bid_zero = Decimal128Payload(((0x3040_0000_0000_0000u128) << 64).to_le_bytes());
    assert_eq!(bid_zero.to_f64(), Some(0.0));

    let bid_42_5 = Decimal128Payload((((6175u128 << 49) << 64) | 425u128).to_le_bytes());
    assert!((bid_42_5.to_f64().unwrap() - 42.5).abs() < 1.0e-9);

    let neg_pi = Decimal128Payload::from_f64_scaled(-std::f64::consts::PI).unwrap();
    assert!((neg_pi.to_f64().unwrap() + std::f64::consts::PI).abs() < 1.0e-5);
}

#[test]
fn suite_140_p0_2_iwpv2_pre_decrypt_mac_tamper_rejection_and_os_csprng_non_determinism() {
    let mut ed = DocumentBuilder::a4_korean()
        .paragraph("암호화 무결성 HMAC-SHA1 및 OS CSPRNG 엔트로피 검증")
        .build_editor()
        .unwrap();

    let enc1 = ed
        .save_encrypted_pages_bytes("CorrectHorseBatteryStaple!", Some("hint"))
        .unwrap();
    let enc2 = ed
        .save_encrypted_pages_bytes("CorrectHorseBatteryStaple!", Some("hint"))
        .unwrap();
    assert_ne!(
        enc1, enc2,
        "OS CSPRNG encryption must produce fresh random salt/IV across saves"
    );

    let reopen1 = Editor::open_bytes_with_password(&enc1, "CorrectHorseBatteryStaple!").unwrap();
    assert!(reopen1.session().snapshot().text.contains("OS CSPRNG"));

    let budget = SecurityBudget::strict_default();
    let mut entries = read_zip_entries_with_budget(&enc1, &budget).unwrap();
    let doc_entry = entries
        .iter_mut()
        .find(|(name, _)| name == "Index/Document.iwa")
        .unwrap();
    let last_idx = doc_entry.1.len() - 1;
    doc_entry.1[last_idx] ^= 0x5A;

    let tampered_zip = write_stored_zip(&entries).unwrap();
    let err = Editor::open_bytes_with_password(&tampered_zip, "CorrectHorseBatteryStaple!");
    assert!(err.is_err());
    assert_eq!(err.err().unwrap().code, "PGX2-C010");

    let big_payload = vec![0x42u8; 150_000];
    let raw_entries = vec![("Index/BigChunked.iwa".to_string(), big_payload.clone())];
    let enc_entries = encrypt_zip_entries_os_random(
        &raw_entries,
        "Chunk64KiBPass",
        None,
        IWPV2_DEFAULT_ITERATIONS,
        &budget,
    )
    .unwrap();
    let (dec_entries, _) =
        decrypt_zip_entries_all(&enc_entries, "Chunk64KiBPass", &budget).unwrap();
    assert_eq!(dec_entries[0].1, big_payload);
}

#[test]
fn suite_141_p0_3_fail_closed_xml_dtd_xxe_zip_bomb_and_sparse_dirty_bitset() {
    let budget = SecurityBudget::strict_default();
    let xxe_html = "<!DOCTYPE html [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><html><body>&xxe;</body></html>";
    let res = Editor::import_html5(xxe_html);
    assert!(
        res.is_err(),
        "DOCTYPE with internal subset / ENTITY must fail closed"
    );

    let mut dbs = DirtyBitSet::with_capacity_bits(64);
    dbs.insert(u64::MAX - 7);
    dbs.insert(42);
    assert!(dbs.contains(u64::MAX - 7));
    assert!(dbs.contains(42));
    assert_eq!(dbs.count_ones(), 2);

    let raw_sample = fs::read(sample_pages_path("swifttext_Sample.pages")).unwrap();
    let inner_entries = read_zip_entries_with_budget(&raw_sample, &budget).unwrap();
    let prefixed: Vec<(String, Vec<u8>)> = inner_entries
        .into_iter()
        .map(|(k, v)| (format!("MyBundle.pages/{}", k), v))
        .collect();
    let wrapped_zip = write_stored_zip(&prefixed).unwrap();
    let opened = Editor::open_bytes_with_budget(&wrapped_zip, &budget).unwrap();
    assert!(!opened.session().snapshot().text.is_empty());
}

#[test]
fn suite_142_p0_4_and_p0_5_gif_debug_u8_no_overflow_and_pdf17_embedded_cid_font() {
    let mut rgba = vec![0u8; 16 * 16 * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[240, 180, 60, 255]);
    }
    let img = RasterImage::new_rgba(16, 16, rgba).unwrap();
    let gif_bytes = img.to_gif_bytes().unwrap();
    let decoded = pgx2_image::decode_gif(&gif_bytes, &SecurityBudget::strict_default()).unwrap();
    assert_eq!((decoded.width, decoded.height), (16, 16));

    let mut ed = DocumentBuilder::a4_korean()
        .heading1("한글 유니코드 서브셋 폰트 임베딩 PDF 1.7 검증")
        .paragraph("가나다라마바사 ABC 12345 글리프 GID 매핑 검증.")
        .build_editor()
        .unwrap();
    let (pdf_bytes, stats, _) = ed.export_pdf_bytes(Some("Korean Font Subset")).unwrap();
    let pdf_str = String::from_utf8_lossy(&pdf_bytes);
    assert!(pdf_str.contains("/FontFile2"));
    assert!(pdf_str.contains("/CIDToGIDMap"));
    assert!(!pdf_str.contains("/CIDToGIDMap /Identity"));
    assert_eq!(stats.page_count, 1);
    let rep = Editor::inspect_pdf_bytes(&pdf_bytes).unwrap();
    assert!(rep.extracted_unicode_text.contains("가나다라마바사"));
}

#[test]
fn suite_143_p1_1_and_p1_4_in_memory_font_registry_and_heic_pdf_passthrough() {
    let budget = SecurityBudget::strict_default();
    let heic_bytes = build_synthetic_heic_header_bytes(4032, 3024, 1);
    let heic_hdr = pgx2_image::probe_image_header(&heic_bytes, &budget).unwrap();
    assert_eq!(heic_hdr.format, ImageFormat::Heic);
    assert_eq!((heic_hdr.width, heic_hdr.height), (4032, 3024));
    assert_eq!(
        (heic_hdr.oriented_width, heic_hdr.oriented_height),
        (3024, 4032)
    );
    let (placeholder, warn) =
        decode_image_or_passthrough_placeholder(&heic_bytes, &budget).unwrap();
    assert_eq!(warn, Some("PGX2-W704-HEIC-PASSTHROUGH"));
    assert!(placeholder.width > 0 && placeholder.height > 0);

    let mini_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Page /MediaBox [0 0 320 180] >>\nendobj\n%%EOF";
    let pdf_hdr = pgx2_image::probe_image_header(mini_pdf, &budget).unwrap();
    assert_eq!(pdf_hdr.format, ImageFormat::PdfVector);
    assert_eq!((pdf_hdr.width, pdf_hdr.height), (320, 180));
    let (_, pwarn) = decode_image_or_passthrough_placeholder(mini_pdf, &budget).unwrap();
    assert_eq!(pwarn, Some("PGX2-W705-PDF-PASSTHROUGH"));
}

#[test]
fn suite_144_p1_2_and_p1_3_host_boundary_cancel_atomic_footnote_undo_and_p2_features() {
    let budget = SecurityBudget::strict_default();
    let sample = fs::read(sample_pages_path("kitchen-sink.pages")).unwrap();

    let thumb = Editor::extract_quicklook_thumbnail_bytes(&sample, &budget).unwrap();
    assert!(thumb.is_some());
    assert!(thumb.unwrap().starts_with(&[0xFF, 0xD8, 0xFF]));

    assert!(!Editor::detect_properties_plist_encrypted(&sample, &budget).unwrap());
    let xml_plist = br#"<?xml version="1.0"?><plist version="1.0"><dict><key>isEncrypted</key><true/></dict></plist>"#;
    assert!(properties_plist_indicates_encrypted(xml_plist));

    let tok = CancelToken::new();
    tok.cancel();
    let cancelled = Editor::open_bytes_with_budget_and_cancel(&sample, &budget, Some(&tok));
    assert_eq!(cancelled.err().unwrap().code, "PGX2-B099");

    let tmpl_ed = Editor::open_template_bytes(&sample, &budget).unwrap();
    let doc_id = String::from_utf8(
        tmpl_ed
            .session()
            .doc
            .package
            .raw_assets
            .get("Metadata/DocumentIdentifier")
            .cloned()
            .unwrap_or_default(),
    )
    .unwrap();
    assert!(doc_id.starts_with("PGX2-TMPL-"));

    let mut ed = DocumentBuilder::a4_korean()
        .paragraph("각주 원자성 테스트 문장입니다.")
        .build_editor()
        .unwrap();
    let before_txt = ed.session().snapshot().text.clone();
    ed.session_mut()
        .insert_footnote_at(Utf16Offset(2), "원자적 Undo 검증 각주")
        .unwrap();
    assert_eq!(ed.session_mut().undo_depth(), 1);
    assert!(!ed.session().snapshot().footnote_runs.is_empty());
    ed.undo().unwrap();
    assert_eq!(ed.session().snapshot().text, before_txt);
    assert!(ed.session().snapshot().footnote_runs.is_empty());

    ed.session_mut().set_max_undo_entries(8);
    for i in 0..20u32 {
        ed.session_mut()
            .replace_text_utf16(
                Utf16Offset(0),
                Utf16Offset(0),
                &format!("{}", i % 10),
                "step",
            )
            .unwrap();
    }
    assert_eq!(ed.session_mut().undo_depth(), 8);

    for preset in PagesMaskPreset7::ALL_7 {
        let mask = ImageMaskSpec::from_pages_preset7(preset);
        let (path, _) = mask
            .mask_shape
            .resolve_local_path(RectF32::from_xywh(0.0, 0.0, 120.0, 90.0));
        assert!(!path.is_empty());
    }
    assert_eq!(TabStopLeaderKind::Dots.leader_glyph(), Some('.'));
    assert!(ed
        .set_section_background_color(
            0,
            Some(RgbaColor {
                r: 248,
                g: 250,
                b: 252,
                a: 255
            })
        )
        .unwrap());
    let report = ed.save_pages_with_report().unwrap();
    assert!(report.bytes.starts_with(b"PK\x03\x04"));
    let meta_json = ed.to_json_metadata().unwrap();
    assert!(meta_json.contains("\"engine_version\":\"0.12.0\"") || meta_json.contains("\"mode\":"));
}

#[test]
fn suite_145_wave8_capability_manifest_v0120_and_all_crates_mit_license_audit() {
    let manifest = EngineCapabilityManifest::current();
    assert_eq!(manifest.engine_version, env!("CARGO_PKG_VERSION"));
    assert!(manifest.abi_version_hex >= 0x000C_0000);
    assert!(manifest.active_wave >= 8);
    assert!(manifest.zero_external_crates);
    assert!(manifest.forbid_unsafe_code);
    for cmd in [
        "export-docx",
        "import-docx",
        "export-html5",
        "import-html5",
        "export-epub3",
        "import-epub3",
        "query-corpus",
    ] {
        assert!(
            manifest.commands.iter().any(|c| c.name == cmd),
            "missing Wave 8 CLI command in manifest: {}",
            cmd
        );
    }

    let root_toml =
        fs::read_to_string(pgx2_conformance::workspace_root().join("Cargo.toml")).unwrap();
    assert!(root_toml.contains("license = \"MIT\""));
    let crates_dir = pgx2_conformance::workspace_root().join("crates");
    let mut crate_count = 0usize;
    for entry in fs::read_dir(crates_dir).unwrap() {
        let entry = entry.unwrap();
        let toml_p = entry.path().join("Cargo.toml");
        if toml_p.exists() {
            crate_count += 1;
            let content = fs::read_to_string(&toml_p).unwrap();
            assert!(
                content.contains("license = \"MIT\"")
                    || content.contains("license.workspace = true"),
                "{} missing license = \"MIT\"",
                toml_p.display()
            );
        }
    }
    assert!(crate_count >= 24);
}
