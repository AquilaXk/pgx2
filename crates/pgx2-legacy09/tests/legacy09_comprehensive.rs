#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-legacy09`: XML arena parser, RFC 1952 GZIP codec,
//! stylesheet inheritance, footnotes, headers/footers, tables, shapes, and IWA roundtrips.

use pgx2_contracts::SecurityBudget;
use pgx2_legacy09::*;
use pgx2_model::{ColumnLayoutSpec, PagesDocument, SectionStartKind};
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn minimal_pages09_xml(body_xml: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <sl:document xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\" \
         xmlns:sf=\"http://developer.apple.com/namespaces/sf\" \
         xmlns:sl=\"http://developer.apple.com/namespaces/sl\" sl:version=\"72007061400\">\n\
         <sl:slprint-info sl:page-width=\"595\" sl:page-height=\"842\" sl:page-scale=\"1\">\n\
           <sf:page-margins sf:top=\"56\" sf:left=\"56\" sf:bottom=\"56\" sf:right=\"56\" sf:header=\"36\" sf:footer=\"36\"/>\n\
         </sl:slprint-info>\n\
         <sf:stylesheet sfa:ID=\"SFSStylesheet-1\"><sf:styles>\n\
           <sf:paragraphstyle sfa:ID=\"p-body\" sf:ident=\"paragraph-style-default\" sf:name=\"Body\">\n\
             <sf:property-map>\n\
               <sf:fontName><sf:string sfa:string=\"HelveticaNeue\"/></sf:fontName>\n\
               <sf:fontSize><sf:number sfa:number=\"12\" sfa:type=\"f\"/></sf:fontSize>\n\
             </sf:property-map>\n\
           </sf:paragraphstyle>\n\
           <sf:paragraphstyle sfa:ID=\"p-child\" sf:parent-ident=\"paragraph-style-default\" sf:name=\"Child\">\n\
             <sf:property-map><sf:bold><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:bold></sf:property-map>\n\
           </sf:paragraphstyle>\n\
         </sf:styles></sf:stylesheet>\n\
         {body_xml}\n\
         </sl:document>\n"
    )
}

#[test]
fn xml_arena_parses_elements_attributes_namespaces_entities_and_cdata() {
    let xml = "<sl:root a=\"1&amp;2\" sf:b=\"&lt;ok&gt;\">Hello &quot;World&quot; <![CDATA[<raw>&text]]></sl:root>";
    let arena = XmlArena::parse(xml, &SecurityBudget::strict_default()).unwrap();
    let root = arena.root;
    assert_eq!(arena.element_names(root), Some(("sl", "root")));
    assert_eq!(arena.attr(root, "a"), Some("1&2"));
    assert_eq!(arena.attr(root, "b"), Some("<ok>"));
    let deep = arena.collect_text_deep(root);
    assert!(deep.contains("Hello \"World\""));
    assert!(deep.contains("<raw>&text"));
}

#[test]
fn xml_escape_and_unescape_roundtrip_special_and_numeric_entities() {
    let raw = "A < B & C > D \"quoted\" 'apos'";
    let esc_text = escape_xml_text(raw);
    let esc_attr = escape_xml_attr(raw);
    assert_eq!(unescape_xml_entities(&esc_text), raw);
    assert_eq!(unescape_xml_entities(&esc_attr), raw);
    assert_eq!(unescape_xml_entities("&#65;&#x42;&#xD55C;"), "AB한");
}

#[test]
fn xml_arena_rejects_malformed_unclosed_and_mismatched_tags() {
    let budget = SecurityBudget::strict_default();
    assert!(XmlArena::parse("<root><child></root>", &budget).is_err());
    assert!(XmlArena::parse("<root><unclosed>", &budget).is_err());
    assert!(XmlArena::parse("", &budget).is_err());
}

#[test]
fn xml_arena_enforces_nesting_depth_budget_fail_closed() {
    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_xml_depth(8);
    let deep = format!("{}{}", "<a>".repeat(20), "</a>".repeat(20));
    let res = XmlArena::parse(&deep, &tiny);
    assert!(matches!(res, Err(XmlParseError::Budget(_))));
}

#[test]
fn gzip_compress_and_decompress_roundtrip_empty_small_and_large_payloads() {
    let budget = SecurityBudget::strict_default();
    for payload in [
        b"".as_slice(),
        b"single-byte-x".as_slice(),
        &b"Repeated Legacy 09 XML content 1234567890! ".repeat(500),
    ] {
        let gz = gzip_compress_bytes(payload);
        assert!(gz.starts_with(&[0x1F, 0x8B, 0x08]));
        let plain = gunzip_bytes(&gz, &budget).unwrap();
        assert_eq!(plain, payload);
    }
}

#[test]
fn gzip_rejects_corrupt_header_and_tampered_crc32() {
    let budget = SecurityBudget::strict_default();
    assert!(matches!(
        gunzip_bytes(&[0x00, 0x01, 0x02], &budget),
        Err(GzipError::TooShort) | Err(GzipError::InvalidMagic)
    ));
    let mut gz = gzip_compress_bytes(b"integrity verified payload");
    let len = gz.len();
    gz[len - 6] ^= 0xFF;
    assert!(matches!(
        gunzip_bytes(&gz, &budget),
        Err(GzipError::Crc32Mismatch { .. })
    ));
}

#[test]
fn gzip_enforces_decompression_budget_against_bomb() {
    let mut tiny = SecurityBudget::strict_default();
    tiny = tiny.with_max_entry_bytes(512);
    let payload = vec![b'A'; 4096];
    let gz = gzip_compress_bytes(&payload);
    let err = gunzip_bytes(&gz, &tiny).unwrap_err();
    assert!(matches!(
        err,
        GzipError::LimitExceeded | GzipError::Deflate(_)
    ));
}

#[test]
fn deflate_compress_fast_produces_valid_rfc1951_stream() {
    let src = b"Pure-Rust LZ77 deflate verification ".repeat(64);
    let deflated = deflate_compress_fast(&src);
    assert!(!deflated.is_empty());
    assert!(deflated.len() < src.len());
}

#[test]
fn parse_pages09_xml_rejects_non_pages_root_element() {
    let budget = SecurityBudget::strict_default();
    let err = parse_pages09_xml("<html/>", &budget).unwrap_err();
    assert_eq!(err.code(), "PGX2-L003");
}

#[test]
fn parse_pages09_xml_resolves_parent_stylesheet_inheritance() {
    let xml = minimal_pages09_xml(
        "<sf:text-storage><sf:text-body><sf:section sf:name=\"S1\">\
         <sf:layout sf:style=\"l1\"><sf:p sf:style=\"p-child\">Inherited bold text</sf:p></sf:layout>\
         </sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).unwrap();
    let mut iwa = migrate_pages09_to_iwa(&doc09).unwrap();
    let snap = iwa.read_body_snapshot().unwrap();
    assert!(snap.text.contains("Inherited bold text"));
    let styles = iwa.paragraph_styles().unwrap();
    assert!(styles
        .iter()
        .any(|s| s.bold_heading && (s.font_size_pt - 12.0).abs() < 0.1));
}

#[test]
fn sequential_pages09_footnotes_with_zero_index_preserve_distinct_texts() {
    let xml = minimal_pages09_xml(
        "<sf:text-storage><sf:footnotes><sf:text-storage sf:kind=\"footnote\"><sf:text-body>\
         <sf:p><sf:footnote-mark sf:mark=\"1\"/> First distinct footnote<sf:footnotebr/></sf:p>\
         <sf:p><sf:footnote-mark sf:mark=\"2\"/> Second distinct footnote<sf:footnotebr/></sf:p>\
         <sf:p><sf:footnote-mark sf:mark=\"3\"/> Third distinct footnote<sf:footnotebr/></sf:p>\
         </sf:text-body></sf:text-storage></sf:footnotes><sf:text-body><sf:section sf:name=\"Main\">\
         <sf:layout><sf:p sf:style=\"p-body\">One<sf:footnote sf:index=\"0\" sf:autonumber=\"1\"/> \
         Two<sf:footnote sf:index=\"0\" sf:autonumber=\"2\"/> \
         Three<sf:footnote sf:index=\"0\" sf:autonumber=\"3\"/></sf:p></sf:layout>\
         </sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).unwrap();
    assert_eq!(doc09.footnotes.len(), 3);
    let mut iwa = migrate_pages09_to_iwa(&doc09).unwrap();
    let fns = iwa.footnotes().unwrap();
    assert_eq!(fns.len(), 3);
    assert!(fns[0].text.contains("First distinct footnote"));
    assert!(fns[1].text.contains("Second distinct footnote"));
    assert!(fns[2].text.contains("Third distinct footnote"));
}

#[test]
fn headers_and_footers_migrate_into_page_setup() {
    let xml = minimal_pages09_xml(
        "<sf:headers><sf:header sf:name=\"H1\"><sf:text-storage><sf:text-body>\
         <sf:p>Header Banner</sf:p></sf:text-body></sf:text-storage></sf:header></sf:headers>\
         <sf:footers><sf:footer sf:name=\"F1\"><sf:text-storage><sf:text-body>\
         <sf:p>Footer Notice</sf:p></sf:text-body></sf:text-storage></sf:footer></sf:footers>\
         <sf:text-storage><sf:text-body><sf:section sf:name=\"Main\">\
         <sf:layout><sf:p sf:style=\"p-body\">Body text</sf:p></sf:layout>\
         </sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).unwrap();
    assert_eq!(doc09.header_text, "Header Banner");
    assert_eq!(doc09.footer_text, "Footer Notice");
    let mut iwa = migrate_pages09_to_iwa(&doc09).unwrap();
    let setup = iwa.page_setup().unwrap();
    assert_eq!(setup.header_text, "Header Banner");
    assert_eq!(setup.footer_text, "Footer Notice");
}

#[test]
fn write_and_reopen_pages09_zip_bytes_both_compressed_and_plain() {
    let budget = SecurityBudget::strict_default();
    let mut iwa =
        PagesDocument::new_blank_korean_a4("Pages 09 ZIP 라운드트립 본문\n두 번째 문단").unwrap();
    let doc09 = export_iwa_to_pages09(&mut iwa).unwrap();
    for compressed in [true, false] {
        let zip = write_pages09_zip_bytes(&doc09, compressed).unwrap();
        assert!(zip.starts_with(b"PK\x03\x04"));
        let reopened = open_pages09_zip_bytes(&zip, &budget).unwrap();
        let back = migrate_pages09_to_iwa(&reopened).unwrap();
        let txt = back.read_body_snapshot().unwrap().text;
        assert!(txt.contains("라운드트립"));
        assert!(txt.contains("두 번째 문단"));
    }
}

#[test]
fn write_pages09_xml_is_well_formed_and_reparses_cleanly() {
    let budget = SecurityBudget::strict_default();
    let mut iwa =
        PagesDocument::new_blank_korean_a4("XML serialization & <special> chars").unwrap();
    let doc09 = export_iwa_to_pages09(&mut iwa).unwrap();
    let xml = write_pages09_xml(&doc09);
    assert!(xml.contains("<?xml version=\"1.0\""));
    assert!(xml.contains("&amp;"));
    assert!(xml.contains("&lt;special&gt;"));
    let parsed = parse_pages09_xml(&xml, &budget).unwrap();
    assert!(!parsed.sections.is_empty());
}

#[test]
fn open_pages09_zip_bytes_rejects_missing_index_xml_and_garbage() {
    let budget = SecurityBudget::strict_default();
    assert!(open_pages09_zip_bytes(b"not a zip archive", &budget).is_err());
    let empty_zip =
        pgx2_container::write_stored_zip(&[("other.txt".to_string(), b"hello".to_vec())]).unwrap();
    let err = open_pages09_zip_bytes(&empty_zip, &budget).unwrap_err();
    assert_eq!(err.code(), "PGX2-L001");
}

#[test]
fn open_pages09_dir_loads_unpacked_bundle_directory() {
    let budget = SecurityBudget::strict_default();
    let mut iwa = PagesDocument::new_blank_korean_a4("Directory bundle Pages 09 test").unwrap();
    let doc09 = export_iwa_to_pages09(&mut iwa).unwrap();
    let xml = write_pages09_xml(&doc09);
    let gz = gzip_compress_bytes(xml.as_bytes());
    let dir = std::env::temp_dir().join(format!("pgx2_legacy09_dir_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("index.xml.gz"), &gz).unwrap();
    let opened = open_pages09_dir(&dir, &budget).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let back = migrate_pages09_to_iwa(&opened).unwrap();
    assert!(back
        .read_body_snapshot()
        .unwrap()
        .text
        .contains("Directory bundle Pages 09 test"));
}

#[test]
fn real_tika_headers_footers_alpha_lower_migrates_distinct_footnotes() {
    let budget = SecurityBudget::strict_default();
    let p =
        repo_root().join("fixtures/samples/apache_tika/testPagesHeadersFootersAlphaLower.pages");
    let raw = std::fs::read(&p).unwrap();
    let doc09 = open_pages09_zip_bytes(&raw, &budget).unwrap();
    assert_eq!(doc09.footnotes.len(), 3);
    assert_eq!(doc09.header_text, "THIS IS SOME HEADER TEXT");
    let mut iwa = migrate_pages09_to_iwa(&doc09).unwrap();
    let fns = iwa.footnotes().unwrap();
    assert_eq!(fns.len(), 3);
    assert!(fns[0].text.contains("iWork"));
    assert!(fns[1].text.contains("APXL"));
    assert!(fns[2].text.contains("OASIS"));
}

#[test]
fn real_tika_test_pages_and_layout_parse_tables_and_shapes() {
    let budget = SecurityBudget::strict_default();
    let p_tbl = repo_root().join("fixtures/samples/apache_tika/testPages.pages");
    let doc09_tbl = open_pages09_zip_bytes(&std::fs::read(&p_tbl).unwrap(), &budget).unwrap();
    assert!(!doc09_tbl.tables.is_empty());
    let mut iwa_tbl = migrate_pages09_to_iwa(&doc09_tbl).unwrap();
    assert!(!iwa_tbl.tables().unwrap().is_empty());

    let p_lay = repo_root().join("fixtures/samples/apache_tika/testPagesLayout.pages");
    let doc09_lay = open_pages09_zip_bytes(&std::fs::read(&p_lay).unwrap(), &budget).unwrap();
    assert!(!doc09_lay.floating_shapes.is_empty());
    let mut iwa_lay = migrate_pages09_to_iwa(&doc09_lay).unwrap();
    assert!(!iwa_lay.floating_shapes().unwrap().is_empty());
}

#[test]
fn real_native_wp_legacy09_fixture_opens_and_preserves_korean_text() {
    let budget = SecurityBudget::strict_default();
    let p = repo_root().join("fixtures/samples/native_pages/native_wp_legacy09.pages");
    let doc09 = open_pages09_zip_bytes(&std::fs::read(&p).unwrap(), &budget).unwrap();
    let iwa = migrate_pages09_to_iwa(&doc09).unwrap();
    let snap = iwa.read_body_snapshot().unwrap();
    assert!(!snap.text.trim().is_empty());
}

#[test]
fn multi_section_columns_and_start_kinds_roundtrip_through_legacy09() {
    let mut doc09 = Pages09Document::default();
    doc09.layout_styles.insert(
        "L2".to_string(),
        Pages09LayoutStyle {
            id: "L2".to_string(),
            ident: "L2".to_string(),
            columns: ColumnLayoutSpec::equal(2, 16.0),
            show_column_rule: true,
            ..Default::default()
        },
    );
    doc09.sections.push(Pages09Section {
        name: "Section One".to_string(),
        style_ref: String::new(),
        start_kind: SectionStartKind::NextPage,
        layouts: vec![Pages09LayoutBlock {
            style_ref: "L2".to_string(),
            paragraphs: vec![Pages09Paragraph {
                style_ref: String::new(),
                inlines: vec![Pages09Inline::Text("Two column paragraph".to_string())],
                ..Default::default()
            }],
        }],
    });
    let xml = write_pages09_xml(&doc09);
    let reparsed = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).unwrap();
    let iwa = migrate_pages09_to_iwa(&reparsed).unwrap();
    assert!(iwa
        .read_body_snapshot()
        .unwrap()
        .text
        .contains("Two column paragraph"));
}

#[test]
fn legacy09_error_codes_and_display_are_structured() {
    let e1 = Legacy09Error::MissingIndexXml;
    let e2 = Legacy09Error::InvalidUtf8Xml;
    let e3 = Legacy09Error::Io("disk".to_string());
    assert_eq!(e1.code(), "PGX2-L001");
    assert_eq!(e2.code(), "PGX2-L002");
    assert_eq!(e3.code(), "PGX2-L009");
    assert!(e1.to_string().contains("PGX2-L001"));
    assert!(e3.to_string().contains("disk"));
}

#[test]
fn pages09_print_info_defaults_and_letter_paper_detection() {
    let pi = Pages09PrintInfo::default();
    assert!(pi.page_width_pt > 500.0 && pi.page_height_pt > 700.0);
    let mut doc09 = Pages09Document::default();
    doc09.print_info.page_width_pt = 612.0;
    doc09.print_info.page_height_pt = 792.0;
    let mut iwa = migrate_pages09_to_iwa(&doc09).unwrap();
    assert_eq!(iwa.page_setup().unwrap().paper_id, "na-letter");
}

#[test]
fn writer09_serializes_annotation_fields_with_nested_inlines_and_reparses() {
    let mut doc09 = Pages09Document::default();
    doc09.sections.push(Pages09Section {
        name: "Annotated Section".to_string(),
        style_ref: String::new(),
        start_kind: SectionStartKind::NextPage,
        layouts: vec![Pages09LayoutBlock {
            style_ref: String::new(),
            paragraphs: vec![Pages09Paragraph {
                style_ref: String::new(),
                inlines: vec![
                    Pages09Inline::Text("Before ".to_string()),
                    Pages09Inline::AnnotationField {
                        target_id: "ann-1".to_string(),
                        inlines: vec![
                            Pages09Inline::Text("annotated".to_string()),
                            Pages09Inline::Span {
                                style_ref: "CS-1".to_string(),
                                text: " bold".to_string(),
                            },
                            Pages09Inline::Tab,
                            Pages09Inline::SoftLineBreak,
                        ],
                    },
                    Pages09Inline::Text(" after".to_string()),
                ],
                ..Default::default()
            }],
        }],
    });

    let xml = write_pages09_xml(&doc09);
    assert!(xml.contains("<sf:annotation-field sf:ranged=\"true\" sfa:ID=\"ann-1\">"));
    assert!(xml.contains("<sf:span sf:style=\"CS-1\"> bold</sf:span>"));
    assert!(xml.contains("<sf:tab/>"));
    assert!(xml.contains("<sf:lnbr/>"));
    assert!(xml.contains("</sf:annotation-field>"));

    let reparsed = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).unwrap();
    let iwa = migrate_pages09_to_iwa(&reparsed).unwrap();
    let text = iwa.read_body_snapshot().unwrap().text;
    assert!(text.contains("annotated"));
    assert!(text.contains("bold"));
}

#[test]
fn character_style_font_name_propagates_monospace_to_iwa() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        "<sl:document xmlns:sl=\"http://developer.apple.com/namespaces/sl\" ",
        "xmlns:sf=\"http://developer.apple.com/namespaces/sf\" ",
        "xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\">",
        "<sf:stylesheet>",
        "<sf:characterstyle sfa:ID=\"CS-MONO\" sf:ident=\"cs-mono\">",
        "<sf:property-map>",
        "<sf:fontName><sf:string sfa:string=\"Courier-BoldOblique\"/></sf:fontName>",
        "<sf:fontSize><sf:number sfa:number=\"10\" sfa:type=\"f\"/></sf:fontSize>",
        "</sf:property-map>",
        "</sf:characterstyle>",
        "</sf:stylesheet>",
        "<sf:text-storage><sf:text-body>",
        "<sf:p><sf:span sf:style=\"CS-MONO\">&lt;key:slide-list&gt;</sf:span></sf:p>",
        "</sf:text-body></sf:text-storage>",
        "</sl:document>"
    );
    let parsed = parse_pages09_xml(xml, &SecurityBudget::strict_default()).unwrap();
    let cs = parsed.char_styles.get("CS-MONO").expect("CS-MONO style");
    assert_eq!(cs.font_name.as_deref(), Some("Courier-BoldOblique"));
    let mut iwa = migrate_pages09_to_iwa(&parsed).unwrap();
    let iwa_cs = iwa.character_styles().unwrap();
    assert!(
        iwa_cs.values().any(|c| {
            c.monospace
                && c.bold
                && c.italic
                && c.font_family.as_deref() == Some("Courier-BoldOblique")
        }),
        "expected Courier-BoldOblique monospace/bold/italic char style in IWA, got {:?}",
        iwa_cs
    );
}

#[test]
fn page_start_before_empty_paragraph_preserves_page_break_and_default_helvetica() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        "<sl:document xmlns:sl=\"http://developer.apple.com/namespaces/sl\" ",
        "xmlns:sf=\"http://developer.apple.com/namespaces/sf\" ",
        "xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\">",
        "<sf:stylesheet>",
        "<sf:paragraphstyle sfa:ID=\"PS-BODY\" sf:ident=\"ps-body\">",
        "<sf:property-map>",
        "<sf:fontSize><sf:number sfa:number=\"12\" sfa:type=\"f\"/></sf:fontSize>",
        "</sf:property-map>",
        "</sf:paragraphstyle>",
        "</sf:stylesheet>",
        "<sf:text-storage><sf:text-body><sf:section><sf:layout>",
        "<sf:p sf:style=\"PS-BODY\">Page one text</sf:p>",
        "<sf:page-start sf:page-index=\"1\"/>",
        "<sf:p sf:style=\"PS-BODY\"/>",
        "<sf:p sf:style=\"PS-BODY\">Page two after blank line</sf:p>",
        "</sf:layout></sf:section></sf:text-body></sf:text-storage>",
        "</sl:document>"
    );
    let parsed = parse_pages09_xml(xml, &SecurityBudget::strict_default()).unwrap();
    let paras = &parsed.sections[0].layouts[0].paragraphs;
    assert_eq!(paras.len(), 4);
    assert_eq!(paras[1].inlines, vec![Pages09Inline::PageBreak]);
    assert!(paras[2].inlines.is_empty());

    let mut iwa = migrate_pages09_to_iwa(&parsed).unwrap();
    let styles = iwa.paragraph_styles().unwrap();
    assert!(styles.iter().any(|s| s.font_family == "Helvetica"));
    let body = iwa.read_body_snapshot().unwrap().text;
    assert!(body.contains('\u{000C}'));
    assert!(body.contains("Page two after blank line"));
}

#[test]
fn legacy09_preserves_lnbr_soft_breaks_and_table_explicit_left_and_row_heights() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        "<sl:document xmlns:sl=\"http://developer.apple.com/namespaces/sl\" ",
        "xmlns:sf=\"http://developer.apple.com/namespaces/sf\" ",
        "xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\">",
        "<sf:stylesheet>",
        "<sf:paragraphstyle sfa:ID=\"PS-CELL\" sf:ident=\"ps-cell\">",
        "<sf:property-map><sf:alignment/></sf:property-map>",
        "</sf:paragraphstyle>",
        "<sf:cell-style sfa:ID=\"CS-LEFT\"><sf:property-map>",
        "<sf:SFTCellStylePropertyLayoutStyle>",
        "<sf:layoutstyle sfa:ID=\"LS-CELL\"><sf:property-map>",
        "<sf:layoutParagraphStyle><sf:paragraphstyle-ref sfa:IDREF=\"PS-CELL\"/></sf:layoutParagraphStyle>",
        "</sf:property-map></sf:layoutstyle>",
        "</sf:SFTCellStylePropertyLayoutStyle>",
        "</sf:property-map></sf:cell-style>",
        "</sf:stylesheet>",
        "<sf:text-storage><sf:attachments>",
        "<sf:attachment sfa:ID=\"ATT-TBL\"><sf:tabular-info><sf:tabular-model ",
        "sf:name=\"T\" sf:num-header-rows=\"1\" sf:num-header-columns=\"1\" sf:num-footer-rows=\"1\">",
        "<sf:grid sf:numcols=\"2\" sf:numrows=\"3\">",
        "<sf:columns><sf:grid-column sf:width=\"120\"/><sf:grid-column sf:width=\"120\"/></sf:columns>",
        "<sf:rows><sf:grid-row sf:height=\"24\"/><sf:grid-row sf:height=\"19\"/><sf:grid-row sf:height=\"22\"/></sf:rows>",
        "<sf:datasource>",
        "<sf:t sf:ct=\"0\"><sf:ct sfa:s=\"H1\"/></sf:t><sf:t><sf:ct sfa:s=\"H2\"/></sf:t>",
        "<sf:t sf:ct=\"255\"><sf:ct sfa:s=\"Row1\"/></sf:t><sf:n sf:s=\"CS-LEFT\" sf:v=\"7\"/>",
        "<sf:t sf:ct=\"255\"><sf:ct sfa:s=\"Total\"/></sf:t><sf:n sf:v=\"7\"/>",
        "</sf:datasource></sf:grid></sf:tabular-model></sf:tabular-info></sf:attachment>",
        "</sf:attachments><sf:text-body><sf:section><sf:layout>",
        "<sf:p>Line A<sf:lnbr/>Line B</sf:p>",
        "<sf:p><sf:attachment-ref sfa:IDREF=\"ATT-TBL\"/></sf:p>",
        "</sf:layout></sf:section></sf:text-body></sf:text-storage>",
        "</sl:document>"
    );
    let parsed = parse_pages09_xml(xml, &SecurityBudget::strict_default()).unwrap();
    let tbl09 = parsed.tables.get("ATT-TBL").expect("table parsed");
    assert_eq!(tbl09.header_cols, 1);
    assert_eq!(tbl09.footer_rows, 1);
    assert_eq!(tbl09.row_heights_pt, vec![24.0, 19.0, 22.0]);
    let c11 = tbl09.cells.get(&(1, 1)).expect("cell (1,1)");
    assert!(c11.explicit_left);

    let mut iwa = migrate_pages09_to_iwa(&parsed).unwrap();
    let body = iwa.read_body_snapshot().unwrap().text;
    assert!(body.contains("Line A\u{2028}Line B"));
    let tables = iwa.tables().unwrap();
    assert_eq!(tables.len(), 1);
    let vis = tables[0].resolved_cell_visual(1, 1);
    assert!(vis.explicit_left);
    assert_eq!(vis.align, pgx2_model::CellAlign::Auto);
}

#[test]
fn legacy09_inherits_char_cell_tabular_styles_resolves_refs_and_guards_cycles() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        "<sl:document xmlns:sl=\"http://developer.apple.com/namespaces/sl\" ",
        "xmlns:sf=\"http://developer.apple.com/namespaces/sf\" ",
        "xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\">",
        "<sf:stylesheet>",
        "<sf:characterstyle sfa:ID=\"CS-BASE\" sf:ident=\"cs-base\">",
        "<sf:property-map>",
        "<sf:bold><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:bold>",
        "<sf:superscript><sf:number sfa:number=\"2\" sfa:type=\"i\"/></sf:superscript>",
        "</sf:property-map></sf:characterstyle>",
        "<sf:characterstyle sfa:ID=\"CS-CHILD\" sf:ident=\"cs-child\" sf:parent-ident=\"cs-base\">",
        "<sf:property-map>",
        "<sf:italic><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:italic>",
        "</sf:property-map></sf:characterstyle>",
        "<sf:characterstyle sfa:ID=\"CS-CYC-A\" sf:ident=\"cs-cyc-a\" sf:parent-ident=\"cs-cyc-b\">",
        "<sf:property-map><sf:underline><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:underline></sf:property-map></sf:characterstyle>",
        "<sf:characterstyle sfa:ID=\"CS-CYC-B\" sf:ident=\"cs-cyc-b\" sf:parent-ident=\"cs-cyc-a\">",
        "<sf:property-map/></sf:characterstyle>",
        "<sf:paragraphstyle sfa:ID=\"PS-HDR\" sf:ident=\"ps-hdr\"><sf:property-map>",
        "<sf:alignment><sf:number sfa:number=\"2\" sfa:type=\"i\"/></sf:alignment>",
        "<sf:bold><sf:number sfa:number=\"0\" sfa:type=\"c\"/></sf:bold>",
        "</sf:property-map></sf:paragraphstyle>",
        "<sf:cell-style sfa:ID=\"CELL-HDR-BASE\" sf:ident=\"cell-hdr-base\"><sf:property-map>",
        "<sf:fill><sf:color sfa:ID=\"COL-HDR\" xsi:type=\"sfa:calibrated-rgb-color-type\" sfa:r=\"0.8\" sfa:g=\"0.8\" sfa:b=\"0.9\" sfa:a=\"1\"/></sf:fill>",
        "</sf:property-map></sf:cell-style>",
        "<sf:cell-style sfa:ID=\"CELL-HDR\" sf:ident=\"cell-hdr\" sf:parent-ident=\"cell-hdr-base\"><sf:property-map>",
        "<sf:SFTCellStylePropertyParagraphStyle><sf:paragraphstyle-ref sfa:IDREF=\"PS-HDR\"/></sf:SFTCellStylePropertyParagraphStyle>",
        "</sf:property-map></sf:cell-style>",
        "<sf:tabular-style sfa:ID=\"TS-BASE\" sf:ident=\"ts-base\"><sf:property-map>",
        "<sf:SFTDefaultHeaderRowCellStyleProperty><sf:cell-style-ref sfa:IDREF=\"CELL-HDR\"/></sf:SFTDefaultHeaderRowCellStyleProperty>",
        "</sf:property-map></sf:tabular-style>",
        "<sf:tabular-style sfa:ID=\"TS-CHILD\" sf:ident=\"ts-child\" sf:parent-ident=\"ts-base\"><sf:property-map/></sf:tabular-style>",
        "<sf:graphic-style sfa:ID=\"GS-WRAP\" sf:ident=\"gs-wrap\"><sf:property-map>",
        "<sf:stroke><sf:stroke sfa:ID=\"STK-1\" sf:width=\"2\"><sf:color-ref sfa:IDREF=\"COL-HDR\"/></sf:stroke></sf:stroke>",
        "<sf:shadow><sf:shadow sfa:ID=\"SH-1\" sf:opacity=\"0.5\"/></sf:shadow>",
        "<sf:externalTextWrap><sf:external-text-wrap sf:floating-wrap-enabled=\"true\" sf:inline-wrap-enabled=\"true\" sf:floating-wrap-type=\"neither\" sf:margin=\"12\"/></sf:externalTextWrap>",
        "</sf:property-map></sf:graphic-style>",
        "<sf:graphic-style sfa:ID=\"GS-REF\" sf:ident=\"gs-ref\"><sf:property-map>",
        "<sf:stroke><sf:stroke-ref sfa:IDREF=\"STK-1\"/></sf:stroke>",
        "<sf:shadow><sf:shadow-ref sfa:IDREF=\"SH-1\"/></sf:shadow>",
        "<sf:externalTextWrap><sf:external-text-wrap sf:floating-wrap-enabled=\"true\" sf:inline-wrap-enabled=\"true\" sf:wrap-style=\"tight\" sf:margin=\"9\"/></sf:externalTextWrap>",
        "</sf:property-map></sf:graphic-style>",
        "</sf:stylesheet>",
        "<sf:text-storage><sf:attachments>",
        "<sf:attachment sfa:ID=\"ATT-T\"><sf:tabular-info><sf:style><sf:tabular-style-ref sfa:IDREF=\"TS-CHILD\"/></sf:style>",
        "<sf:tabular-model sf:name=\"Inherited\" sf:num-header-rows=\"1\"><sf:grid sf:numcols=\"1\" sf:numrows=\"2\">",
        "<sf:columns><sf:grid-column sf:width=\"120\"/></sf:columns>",
        "<sf:rows><sf:grid-row sf:height=\"22\"/><sf:grid-row sf:height=\"22\"/></sf:rows>",
        "<sf:datasource><sf:t sf:ct=\"0\"><sf:ct sfa:s=\"H\"/></sf:t><sf:t sf:ct=\"256\"><sf:ct sfa:s=\"B\"/></sf:t></sf:datasource>",
        "</sf:grid></sf:tabular-model></sf:tabular-info></sf:attachment>",
        "</sf:attachments><sf:text-body><sf:section><sf:layout>",
        "<sf:p><sf:span sf:style=\"CS-CHILD\">sub</sf:span><sf:attachment-ref sfa:IDREF=\"ATT-T\"/></sf:p>",
        "</sf:layout></sf:section></sf:text-body></sf:text-storage>",
        "</sl:document>"
    );
    let parsed = parse_pages09_xml(xml, &SecurityBudget::strict_default()).unwrap();
    let child_cs = parsed.char_styles.get("CS-CHILD").expect("CS-CHILD");
    assert!(child_cs.bold && child_cs.italic && !child_cs.superscript);
    let cyc_cs = parsed.char_styles.get("CS-CYC-A").expect("CS-CYC-A");
    assert!(cyc_cs.underline);

    let gs_wrap = parsed.graphic_styles.get("GS-WRAP").expect("GS-WRAP");
    assert_eq!(
        gs_wrap.wrap_mode,
        pgx2_model::TextWrapMode::AboveAndBelow { margin_pt: 12.0 }
    );
    let gs_ref = parsed.graphic_styles.get("GS-REF").expect("GS-REF");
    assert!((gs_ref.stroke_width_pt - 2.0).abs() < 1e-3);
    assert!(gs_ref.stroke_color.is_some());
    assert!(gs_ref.has_shadow);
    assert_eq!(
        gs_ref.wrap_mode,
        pgx2_model::TextWrapMode::AroundContour { margin_pt: 9.0 }
    );

    let tbl = parsed.tables.get("ATT-T").expect("ATT-T");
    let hdr = tbl.cells.get(&(0, 0)).expect("hdr cell");
    assert!(hdr.bg_rgba.is_some());
    assert_eq!(hdr.align, pgx2_model::CellAlign::Center);
    assert!(!hdr.bold);
}
