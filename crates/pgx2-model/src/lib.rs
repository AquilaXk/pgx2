#![forbid(unsafe_code)]

//! IWA (`.pages`) semantic document model (objects, styles, tables, charts, and drawables).

mod chart_equation;
mod linked_thread;
mod markdown;
mod media_drawable;
mod page_master;
mod rich;
mod section;
mod shape;
mod table;
mod toc_endnote;

#[doc(hidden)]
pub use chart_equation::{
    decode_all_charts, decode_all_charts_with_overrides, decode_all_equations,
    encode_chart_archive_objects, encode_equation_archive_objects, MSG_CHART_ARCHIVE,
    MSG_EQUATION_ARCHIVE,
};
#[doc(hidden)]
pub use chart_equation::{PagesChart, PagesEquation};
#[doc(hidden)]
pub use linked_thread::{
    decode_linked_thread_graph_object, encode_linked_thread_graph_object, CanvasPageSpec,
    FrameColumnSpec, FrameInsetPadding, LinkedTextFrame, LinkedTextThreadGraph, ThreadColorTag,
    ThreadInlineLink, ThreadParagraphStyle, ThreadStoryParagraphView, ThreadStoryStorage,
    MSG_CANVAS_PAGE_ARCHIVE, MSG_LINKED_THREAD_ARCHIVE,
};
#[doc(hidden)]
pub use markdown::render_document_markdown;
#[doc(hidden)]
pub use media_drawable::{floating_shape_to_drawable_node, EmbeddedMediaAsset};
#[doc(hidden)]
pub use page_master::{
    decode_facing_pages_fields, decode_header_footer_fragment_drawables,
    decode_page_template_object, decode_section_master_object, decode_tp_document_properties,
    decode_tp_settings_properties, encode_facing_pages_fields, encode_section_master_object,
    expand_smart_field_template, expand_smart_field_tokens, parse_smart_field_template,
    resolve_section_master_chain, FacingPagesSpec, HeaderFooterSlotSpec, HeaderFooterTriad,
    MasterBackgroundWatermark, MasterBorderOrnament, MasterCapabilityMask64, PageNumberFormat,
    PageNumberStartMode, PageParity, PageTemplateSummary, ResolvedHorizontalMarginsQ26,
    SectionMasterSet, SectionPageNumbering, SmartFieldContext, SmartFieldToken,
    TpDocumentProperties, TpSettingsProperties, MSG_PAGE_MASTER, MSG_PAGE_TEMPLATE,
};
pub use page_master::{DocumentMode, PageOrientation, PaperPreset};
#[doc(hidden)]
pub use pgx2_table::{BorderStroke, CellBorderBox};
pub use rich::RgbaColor;
#[doc(hidden)]
pub use rich::{
    build_character_style_object, build_comment_objects, build_footnote_objects,
    build_hyperlink_object, build_inline_image_objects, build_list_style_object,
    decode_character_style, decode_comments_for_runs, decode_inline_image, decode_list_style_kind,
    decode_para_data_table, decode_tracked_changes, encode_para_data_table, paired_object_spans,
    slice_utf16_range, strip_leading_footnote_mark, CharacterStyleSummary, CommentScope,
    CommentSpan, FootnoteEntry, HyperlinkSpan, InlineImage, ListKind, ListStyleMetrics,
    ParaDataEntry, TrackedChangeKind, TrackedChangeSpan,
};
#[doc(hidden)]
pub use section::{
    build_column_style_object, build_section_object, decode_column_styles_resolved,
    decode_section_background_color, decode_section_first_page_hides_header_footer,
    decode_section_numbering_fields, decode_section_object, set_section_object_background_color,
    ColumnLayoutSpec, ColumnStyleSummary, PagesSection, SectionStartKind, SECTION_BREAK_CHAR,
};
#[doc(hidden)]
pub use shape::{
    build_floating_drawables_archive, build_shape_style_object, decode_all_floating_shapes,
    encode_floating_shape_objects, FloatingShape, ShapeAnchor, TextWrapMode, VerticalTextAlign,
};
#[doc(hidden)]
pub use table::PagesTable;
#[doc(hidden)]
pub use table::{
    decode_cell_style_properties_archive, decode_cell_style_properties_message,
    decode_table_from_info_object, decode_table_from_objects, decode_table_style_network,
    decode_tsd_stroke_archive, encode_cell_style_properties_archive, encode_table_archive_objects,
    encode_tsd_stroke_archive, CellStyleProperties, ResolvedTableCellVisual, TableCellInlineImage,
    TableCellMaskVerb, TableCellRichParagraph, TableCellRichRun, TableRichCellStyle,
    TableRichMetadata, TableStyleNetwork, TableStyleProperties, TableTextStyleSpec,
    MSG_TABLE_STYLE, MSG_TABLE_STYLE_NETWORK, MSG_TABLE_STYLE_PRESET, TST_EMPTY_CELL_SENTINEL,
    TST_TILE_OFFSET_BYTES,
};
pub use table::{CellAlign, CellValue, TableCell};
pub use toc_endnote::FootnotePlacementKind;
#[doc(hidden)]
pub use toc_endnote::{
    assign_hierarchical_prefixes, build_toc_definition_from_native_2051,
    decode_footnote_policy_object, decode_toc_definition_object, decode_toc_entry_style_2026,
    decode_toc_settings_2051, encode_footnote_policy_object, encode_toc_definition_object,
    filter_candidates_for_toc, harvest_toc_candidates, infer_style_heading_level,
    write_footnote_policy_into_settings_msg, FootnoteLayoutPolicy, FootnoteMarkFormat,
    FootnoteNumberingRestart, HeadingSourceOrigin, NativeTocEntryStyle, NativeTocSettings,
    NativeTocSettingsEntry, TocCandidateHeading, TocDefinition, TocLeaderKind, TocLevelRule,
    TocNumberPosition, TocResolvedEntry, TocScope, MSG_ENDNOTE_CONFIG, MSG_ENDNOTE_CONFIG_LEGACY,
    MSG_TOC_ENTRY, MSG_TOC_ENTRY_STYLE, MSG_TOC_INFO, MSG_TOC_SETTINGS,
};

mod doc_core;
mod doc_objects;
mod doc_styles;
mod doc_types;

#[doc(hidden)]
pub use doc_core::known_iwa_message_name;
pub use doc_core::{IwaObjectCoverageReport, UnknownIwaTypeStat};
#[doc(hidden)]
pub use doc_objects::{
    decode_storage_para_bidi, encode_storage_para_bidi, BookmarkSpan, NumberAttachmentKind,
    NumberAttachmentSpan, ParaBidiRun, TrackedChangeMetadata,
};
#[doc(hidden)]
pub use doc_styles::{
    build_paragraph_style_full, build_paragraph_style_rich, DropCapStyleSummary,
    ExtendedCharacterStyle, ExtendedParagraphStyle, LineSpacingMode, TabStopAlignment, TabStopSpec,
    TextCapitalization,
};
pub(crate) use doc_types::ParaBorderSpec;
#[doc(hidden)]
pub use doc_types::{
    decode_object_attribute_table, encode_object_attribute_table, AnnotationAuthorInfo,
    ParagraphBreakPolicy, ParagraphStyleSummary, StyleRun, MSG_ANNOTATION_AUTHOR,
    MSG_ANNOTATION_AUTHOR_LEGACY, MSG_BOOKMARK_STORAGE, MSG_CHANGE, MSG_CHANGE_SESSION,
    MSG_CHAR_STYLE, MSG_COLUMN_STYLE, MSG_COMMENT, MSG_COMMENT_STORAGE, MSG_DRAWABLES_ZORDER,
    MSG_DRAWABLE_ATTACHMENT, MSG_FLOATING_DRAWABLES, MSG_FOOTNOTE_ATTACHMENT,
    MSG_HEADER_FOOTER_FRAGMENT, MSG_HYPERLINK_FIELD, MSG_IMAGE, MSG_LIST_STYLE,
    MSG_NUMBER_ATTACHMENT, MSG_PACKAGE_METADATA, MSG_PARA_STYLE, MSG_SECTION, MSG_SHAPE_INFO,
    MSG_SHAPE_STYLE, MSG_STORAGE, MSG_STYLESHEET, MSG_TABLE_DATA_LIST, MSG_TABLE_INFO,
    MSG_TABLE_MODEL, MSG_TABLE_RICH_PAYLOAD, MSG_TABLE_TILE, MSG_TP_DOCUMENT, MSG_TP_SETTINGS,
    OBJECT_REPLACEMENT_CHAR,
};
#[doc(hidden)]
pub use doc_types::{BodyStorageSnapshot, ModelError};
pub use doc_types::{PageSetup, PagesDocument, TextAlignment};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_wire::ObjectId;
    use std::collections::BTreeMap;

    #[test]
    fn tst_v5_bit_packed_table_and_rich_attachments_roundtrip() {
        let mut doc =
            PagesDocument::new_blank_korean_a4("표 앞 문단\n\u{FFFC}\n표 뒤 각주\u{FFFC} 문단")
                .unwrap();
        let att_id = doc.allocate_object_id().unwrap();
        let info_id = doc.allocate_object_id().unwrap();
        let model_id = doc.allocate_object_id().unwrap();
        let tile_id = doc.allocate_object_id().unwrap();
        let str_id = doc.allocate_object_id().unwrap();

        let mut tbl = PagesTable {
            attachment_id: att_id,
            table_info_id: info_id,
            table_model_id: info_id,
            tile_id,
            string_table_id: str_id,
            anchor_utf16: 7,
            name: "성능 비교표".to_string(),
            rows: 3,
            cols: 2,
            header_rows: 1,
            repeat_header_rows: true,
            col_widths_pt: vec![180.0, 120.0],
            default_row_height_pt: 24.0,
            cells: BTreeMap::new(),
            ext: TableRichMetadata::default(),
        };
        tbl.table_model_id = model_id;
        tbl.set_cell(0, 0, TableCell::header("항목", CellAlign::Auto));
        tbl.set_cell(0, 1, TableCell::header("수치", CellAlign::Right));
        tbl.set_cell(1, 0, TableCell::text("CRC-32 가속"));
        tbl.set_cell(1, 1, TableCell::number(18.5));
        tbl.set_cell(2, 0, TableCell::text("메모리 절감"));
        tbl.set_cell(2, 1, TableCell::number(64.0));

        let fn_att = doc.allocate_object_id().unwrap();
        let fn_st = doc.allocate_object_id().unwrap();
        let (fn_a_obj, fn_s_obj) = build_footnote_objects(
            fn_att,
            fn_st,
            doc.stylesheet_id,
            "1. 실측 릴리즈 벤치마크 기준",
        );

        let mut objs = encode_table_archive_objects(&tbl);
        objs.push(fn_a_obj);
        objs.push(fn_s_obj);
        doc.upsert_document_objects(objs).unwrap();

        let mut snap = doc.read_body_snapshot().unwrap();
        snap.attachment_runs.push(StyleRun {
            utf16_index: 7,
            style_id: Some(att_id),
        });
        snap.footnote_runs.push(StyleRun {
            utf16_index: 15,
            style_id: Some(fn_att),
        });
        doc.write_body_snapshot(&snap).unwrap();

        let saved = doc.package.to_zip_bytes().unwrap();
        let mut reopened = PagesDocument::open_zip_bytes(&saved).unwrap();
        let tables = reopened.tables().unwrap();
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].name, "성능 비교표");
        assert_eq!(
            tables[0].get_cell(1, 0).value,
            CellValue::Text("CRC-32 가속".to_string())
        );
        assert_eq!(tables[0].get_cell(1, 1).value, CellValue::Number(18.5));

        let fns = reopened.footnotes().unwrap();
        assert_eq!(fns.len(), 1);
        assert_eq!(fns[0].text, "1. 실측 릴리즈 벤치마크 기준");

        let unknown_id = reopened.allocate_object_id().unwrap();
        let mut msg = pgx2_wire::RawMessage::default();
        msg.set_varint(1, 77);
        reopened
            .upsert_document_objects(vec![pgx2_wire::ArchiveObject::new_single(
                unknown_id,
                99_999,
                vec![1, 0, 5],
                msg,
            )])
            .unwrap();
        let cov = reopened.audit_iwa_object_coverage().unwrap();
        assert!(cov.total_objects > 0 && cov.known_objects > 0);
        assert_eq!(cov.unknown_objects, 1);
        assert_eq!(cov.unknown_types.len(), 1);
        assert_eq!(cov.unknown_types[0].type_id, 99_999);
        assert!(cov.coverage_pct() > 50.0 && cov.coverage_pct() < 100.0);
    }

    #[test]
    fn page_layout_mode_masters_threads_and_toc_roundtrip_via_zip() {
        let mut doc = PagesDocument::new_page_layout_a4(3).unwrap();
        assert_eq!(doc.document_mode().unwrap(), DocumentMode::PageLayout);

        let facing = FacingPagesSpec::mirrored(70.0, 46.0, 10.0);
        doc.set_facing_pages_spec(&facing).unwrap();

        let master = SectionMasterSet {
            odd_recto_header: HeaderFooterTriad::from_three_strings(
                "매거진 특집",
                "",
                "{page}/{pages}",
            ),
            ..SectionMasterSet::default()
        };
        doc.upsert_section_master(&master).unwrap();

        let mut graph = doc.linked_thread_graph().unwrap();
        assert_eq!(graph.canvas_pages.len(), 3);
        let f0 = LinkedTextFrame::new_box(
            ObjectId(1501),
            0,
            0,
            ThreadColorTag::Purple,
            0,
            60.0,
            80.0,
            220.0,
            300.0,
        );
        let f1 = LinkedTextFrame::new_box(
            ObjectId(1502),
            0,
            1,
            ThreadColorTag::Purple,
            2,
            60.0,
            80.0,
            220.0,
            300.0,
        );
        let st_id = doc.allocate_object_id().unwrap();
        let tid = graph.create_thread(
            st_id,
            ThreadColorTag::Purple,
            "표지 리드 문단\n3페이지 본문으로 이어지는 기사",
            vec![f0, f1],
        );
        let h_style = ThreadParagraphStyle {
            heading_level: Some(1),
            bold: true,
            ..ThreadParagraphStyle::default()
        };
        graph
            .stories
            .get_mut(&tid)
            .unwrap()
            .set_paragraph_style_at(0, h_style);
        doc.set_linked_thread_graph(&graph).unwrap();

        let toc_id = doc.allocate_object_id().unwrap();
        let toc = TocDefinition::canvas_framed_toc(toc_id, "목차", 1, 60.0, 80.0, 460.0, 320.0);
        doc.upsert_toc_definition(&toc).unwrap();

        let zip = doc.package.to_zip_bytes().unwrap();
        let mut reopened = PagesDocument::open_zip_bytes(&zip).unwrap();
        assert_eq!(reopened.document_mode().unwrap(), DocumentMode::PageLayout);
        assert!(reopened.facing_pages_spec().unwrap().enabled);
        assert_eq!(reopened.linked_thread_graph().unwrap().frames.len(), 2);
        assert_eq!(reopened.toc_definitions().unwrap().len(), 1);
        let headings = reopened.harvest_toc_headings().unwrap();
        assert_eq!(headings.len(), 1);
        assert_eq!(headings[0].raw_title, "표지 리드 문단");
    }

    #[test]
    fn wave5_v5_bnc_formulas_formats_and_cross_table_dag_roundtrip() {
        let mut doc = PagesDocument::new_blank_korean_a4("표1\n\u{FFFC}\n표2\n\u{FFFC}\n").unwrap();
        let make_tbl =
            |d: &mut PagesDocument, anchor: u32, name: &str, rows: u32, cols: u32| -> PagesTable {
                let att = d.allocate_object_id().unwrap();
                let info = d.allocate_object_id().unwrap();
                let mdl = d.allocate_object_id().unwrap();
                let tile = d.allocate_object_id().unwrap();
                let st = d.allocate_object_id().unwrap();
                PagesTable {
                    attachment_id: att,
                    table_info_id: info,
                    table_model_id: mdl,
                    tile_id: tile,
                    string_table_id: st,
                    anchor_utf16: anchor,
                    name: name.to_string(),
                    rows,
                    cols,
                    header_rows: 1,
                    repeat_header_rows: true,
                    col_widths_pt: vec![140.0; cols as usize],
                    default_row_height_pt: 22.0,
                    cells: BTreeMap::new(),
                    ext: TableRichMetadata::default(),
                }
            };

        let mut t1 = make_tbl(&mut doc, 3, "원장", 4, 2);
        t1.set_cell(0, 0, TableCell::header("항목", CellAlign::Auto));
        t1.set_cell(0, 1, TableCell::header("매출", CellAlign::Right));
        t1.set_cell(1, 0, TableCell::text("클라우드"));
        t1.set_cell(1, 1, TableCell::number(1200.0));
        t1.set_cell(2, 0, TableCell::text("엔터프라이즈"));
        t1.set_cell(2, 1, TableCell::number(2800.0));
        t1.set_cell(3, 0, TableCell::text("소계"));
        t1.set_formula(3, 1, "=SUM(B2:B3)");
        t1.set_data_format(
            3,
            1,
            pgx2_table::CellDataFormat::Currency {
                symbol: "₩".to_string(),
                decimals: 0,
                thousands_sep: true,
                neg_style: pgx2_table::NegativeNumberStyle::MinusSign,
            },
        );

        let mut t2 = make_tbl(&mut doc, 8, "요약", 2, 2);
        t2.set_cell(0, 0, TableCell::header("지표", CellAlign::Auto));
        t2.set_cell(0, 1, TableCell::header("결과", CellAlign::Right));
        t2.set_cell(1, 0, TableCell::text("부가세 포함"));
        t2.set_formula(1, 1, "='원장'::B4 * 1.1");

        doc.upsert_table(&t1).unwrap();
        doc.upsert_table(&t2).unwrap();

        let budget = pgx2_contracts::SecurityBudget::strict_default();
        let (_, stats) = doc.evaluate_all_tables(&budget).unwrap();
        assert_eq!(stats.evaluated_cells, 2);

        let zip = doc.package.to_zip_bytes().unwrap();
        let mut reopened = PagesDocument::open_zip_bytes(&zip).unwrap();
        let loaded = reopened.tables().unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].get_cell(3, 1).value, CellValue::Number(4000.0));
        assert_eq!(loaded[0].get_formula(3, 1), Some("=SUM(B2:B3)"));
        assert_eq!(loaded[1].get_cell(1, 1).value, CellValue::Number(4400.0));
    }
}
