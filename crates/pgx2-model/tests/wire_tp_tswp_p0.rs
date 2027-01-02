#![forbid(unsafe_code)]

//! Regression and adversarial tests for P0-1, P0-2, and P0-3 wire decoding fixes.

use pgx2_container::ComponentSlot;
use pgx2_contracts::SecurityBudget;
use pgx2_model::*;
use pgx2_wire::{encode_reference, ArchiveObject, ObjectId, RawMessage};

fn encode_tsp_rgb(r: f32, g: f32, b: f32, a: f32, color_space: Option<u64>) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, 1);
    m.set_f32(3, r);
    m.set_f32(4, g);
    m.set_f32(5, b);
    m.set_f32(6, a);
    if let Some(cs) = color_space {
        m.set_varint(12, cs);
    }
    m.encode()
}

#[test]
fn p0_3_display_p3_converts_to_srgb_and_srgb_passes_through() {
    let srgb_raw = encode_tsp_rgb(0.85, 0.20, 0.15, 1.0, Some(1));
    let srgb_default = encode_tsp_rgb(0.85, 0.20, 0.15, 1.0, None);
    let p3_raw = encode_tsp_rgb(0.85, 0.20, 0.15, 1.0, Some(2));

    let c_srgb = RgbaColor::from_tsp_color_bytes(&srgb_raw).unwrap();
    let c_def = RgbaColor::from_tsp_color_bytes(&srgb_default).unwrap();
    let c_p3 = RgbaColor::from_tsp_color_bytes(&p3_raw).unwrap();

    assert_eq!(c_srgb, c_def);
    assert_eq!((c_srgb.r, c_srgb.g, c_srgb.b, c_srgb.a), (217, 51, 38, 255));
    assert!(
        c_p3.r > c_srgb.r && c_p3.g < c_srgb.g && c_p3.b < c_srgb.b,
        "Display P3 saturated red must expand R and pull G/B down: p3={c_p3:?} srgb={c_srgb:?}"
    );

    let p3_green =
        RgbaColor::from_tsp_color_bytes(&encode_tsp_rgb(0.10, 0.90, 0.20, 1.0, Some(2))).unwrap();
    let srgb_green =
        RgbaColor::from_tsp_color_bytes(&encode_tsp_rgb(0.10, 0.90, 0.20, 1.0, Some(1))).unwrap();
    assert!(p3_green.g >= srgb_green.g && p3_green.r < srgb_green.r);

    let p3_blue =
        RgbaColor::from_tsp_color_bytes(&encode_tsp_rgb(0.20, 0.30, 0.90, 1.0, Some(2))).unwrap();
    let srgb_blue =
        RgbaColor::from_tsp_color_bytes(&encode_tsp_rgb(0.20, 0.30, 0.90, 1.0, Some(1))).unwrap();
    assert!(p3_blue.b > srgb_blue.b);

    let p3_gray =
        RgbaColor::from_tsp_color_bytes(&encode_tsp_rgb(0.5, 0.5, 0.5, 1.0, Some(2))).unwrap();
    assert!((p3_gray.r as i16 - 128).abs() <= 1);
    assert!((p3_gray.g as i16 - 128).abs() <= 1);
    assert!((p3_gray.b as i16 - 128).abs() <= 1);

    let nan_color = RgbaColor::from_tsp_color_bytes(&encode_tsp_rgb(
        f32::NAN,
        f32::INFINITY,
        0.5,
        1.0,
        Some(2),
    ))
    .unwrap();
    assert_eq!((nan_color.r, nan_color.g, nan_color.a), (0, 0, 255));
}

#[test]
fn p0_1_tp_document_settings_section_and_master_drawables_wire_tags() {
    let mut doc = PagesDocument::new_blank_korean_a4("Section wire test").unwrap();

    {
        let doc_objs = doc
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .unwrap()
            .decode_mut()
            .unwrap();
        let root = doc_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .unwrap();
        let rm = root.primary_message_mut().unwrap();
        assert!(
            rm.get_f32(43).is_none(),
            "new_with_setup must not write float into 10000.f43 printer_id"
        );
        assert_eq!(rm.get_f32(38), Some(1.0));

        rm.set_bool(21, true);
        rm.set_f32(38, 0.85);
        rm.set_bool(39, true);
        rm.set_varint(42, 1);
        rm.set_str(43, "LaserPrinter-01");
        rm.set_bytes(47, encode_reference(ObjectId(7701)));
        rm.replace_repeated_bytes(48, vec![encode_reference(ObjectId(7702))]);

        let settings = doc_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
            .unwrap();
        let sm = settings.primary_message_mut().unwrap();
        sm.set_bool(1, true);
        sm.set_bool(2, false);
        sm.set_bool(3, true);
        sm.set_bool(9, true);
        sm.set_bool(10, true);
        sm.set_bool(18, true);
        sm.set_str(20, ",");
        sm.set_str(21, "de");
        sm.set_str(22, "de_DE");
        sm.set_varint(33, 14);
        sm.set_bool(34, false);

        let sec = doc_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_SECTION))
            .unwrap();
        let sec_m = sec.primary_message_mut().unwrap();
        sec_m.set_varint(20, 0);
        sec_m.set_varint(21, 1);
        sec_m.set_varint(22, 5);
        sec_m.set_bool(28, true);

        let frag = doc_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
            .unwrap();
        let fm = frag.primary_message_mut().unwrap();
        fm.replace_repeated_bytes(
            3,
            vec![
                encode_reference(ObjectId(8801)),
                encode_reference(ObjectId(8802)),
            ],
        );

        let mut tpl_m = RawMessage::default();
        tpl_m.set_str(1, "Cover Template");
        tpl_m.replace_repeated_bytes(2, vec![encode_reference(ObjectId(8803))]);
        tpl_m.set_bool(4, false);
        tpl_m.set_bool(5, true);
        let mut tpl_fill = RawMessage::default();
        tpl_fill.set_bytes(
            1,
            RgbaColor {
                r: 240,
                g: 245,
                b: 250,
                a: 255,
            }
            .to_tsp_color_bytes(),
        );
        tpl_m.set_bytes(6, tpl_fill.encode());
        doc_objs.push(ArchiveObject::new_single(
            ObjectId(7702),
            MSG_PAGE_TEMPLATE,
            vec![1, 0, 5],
            tpl_m,
        ));
    }

    assert_eq!(doc.document_mode().unwrap(), DocumentMode::WordProcessing);
    assert!(
        !doc.facing_pages_spec().unwrap().enabled,
        "10012.f9 hyphenation=true and 10000.f39 vertical=true must not enable facing pages"
    );

    let budget = SecurityBudget::strict_default();
    let dprops = doc.tp_document_properties(&budget).unwrap();
    assert!(dprops.uses_single_header_footer);
    assert!((dprops.page_scale - 0.85).abs() < 1e-4);
    assert!(dprops.lays_out_body_vertically);
    assert_eq!(dprops.orientation, PageOrientation::Landscape);
    assert_eq!(dprops.printer_id, "LaserPrinter-01");
    assert_eq!(dprops.bookmark_storage_id, Some(ObjectId(7701)));
    assert_eq!(dprops.page_template_ids, vec![ObjectId(7702)]);

    let sprops = doc.tp_settings_properties().unwrap();
    assert!(sprops.has_body);
    assert!(!sprops.headers_enabled);
    assert!(sprops.footers_enabled);
    assert!(sprops.hyphenation);
    assert!(sprops.use_ligatures);
    assert!(sprops.document_is_rtl);
    assert_eq!(sprops.decimal_tab, ",");
    assert_eq!(sprops.language, "de");
    assert_eq!(sprops.hyphenation_language, "de_DE");
    assert_eq!(sprops.footnote_gap_pt, 14);
    assert!(!sprops.facing_pages);

    let secs = doc.sections().unwrap();
    assert_eq!(
        secs[0].start_kind,
        SectionStartKind::NextPage,
        "10011.f22=5 page number start must not corrupt f20 section_start_kind"
    );
    assert_eq!(
        secs[0].background_color, None,
        "10011.f28 bool must not be misread as background fill"
    );

    let bg = RgbaColor {
        r: 250,
        g: 240,
        b: 220,
        a: 255,
    };
    assert!(doc
        .set_section_background_color(secs[0].section_id, Some(bg))
        .unwrap());
    let secs_after = doc.sections().unwrap();
    assert_eq!(secs_after[0].background_color, Some(bg));

    let masters = doc.resolved_section_masters().unwrap();
    assert!(masters[0].hide_on_first_page);
    assert_eq!(
        masters[0].numbering.start_mode,
        PageNumberStartMode::RestartAt(5)
    );
    assert_eq!(masters[0].background.fill_top_rgba, Some(bg));

    let templates = doc.page_templates(&budget).unwrap();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0].name, "Cover Template");
    assert!(!templates[0].headers_footers_in_front);
    assert!(templates[0].headers_footers_match_previous_page);
    assert_eq!(
        templates[0].background_color,
        Some(RgbaColor {
            r: 240,
            g: 245,
            b: 250,
            a: 255,
        })
    );
    assert_eq!(templates[0].drawable_ids, vec![ObjectId(8803)]);

    let drawables = doc.master_drawable_ids(&budget).unwrap();
    assert_eq!(
        drawables,
        vec![ObjectId(8803), ObjectId(8801), ObjectId(8802)]
    );

    let tight_budget = SecurityBudget::strict_default()
        .try_with_max_object_graph_nodes(2)
        .unwrap();
    assert!(
        doc.master_drawable_ids(&tight_budget).is_err(),
        "master drawables exceeding SecurityBudget must fail closed"
    );

    let mut legacy_sec_msg = RawMessage::default();
    legacy_sec_msg.set_bool(17, true);
    legacy_sec_msg.set_varint(22, 0);
    legacy_sec_msg.set_str(26, "Legacy Continuous");
    let legacy_sec =
        ArchiveObject::new_single(ObjectId(9901), MSG_SECTION, vec![1, 0, 5], legacy_sec_msg);
    let (_, legacy_kind, _) = decode_section_object(&legacy_sec).unwrap().unwrap();
    assert_eq!(legacy_kind, SectionStartKind::ContinuousSamePage);
}

#[test]
fn p0_2_column_inheritance_para_null_resets_char_tags_and_break_policies() {
    let mut doc = PagesDocument::new_blank_korean_a4("Style inheritance test").unwrap();

    let gp_col = build_column_style_object(
        ObjectId(6001),
        doc.stylesheet_id,
        "Grandparent",
        "col-gp",
        false,
        &ColumnLayoutSpec::equal(1, 0.0),
        false,
    );
    let mut p_sup = RawMessage::default();
    p_sup.set_bytes(3, encode_reference(ObjectId(6001)));
    let mut p_props = RawMessage::default();
    p_props.set_bool(1, true);
    p_props.set_bytes(7, ColumnLayoutSpec::equal(2, 18.0).encode_columns_archive());
    p_props.set_bool(13, true);
    let mut p_msg = RawMessage::default();
    p_msg.set_bytes(1, p_sup.encode());
    p_msg.set_bytes(11, p_props.encode());
    let p_col = ArchiveObject::new_single(ObjectId(6002), MSG_COLUMN_STYLE, vec![1, 0, 5], p_msg);

    let mut c_sup = RawMessage::default();
    c_sup.set_bytes(3, encode_reference(ObjectId(6002)));
    let mut c_msg = RawMessage::default();
    c_msg.set_bytes(1, c_sup.encode());
    let c_col = ArchiveObject::new_single(ObjectId(6003), MSG_COLUMN_STYLE, vec![1, 0, 5], c_msg);

    let resolved_cols = decode_column_styles_resolved(&[&gp_col, &p_col, &c_col]).unwrap();
    let child_col = resolved_cols.get(&ObjectId(6003)).unwrap();
    assert_eq!(
        child_col.columns,
        ColumnLayoutSpec::equal(2, 18.0),
        "grandparent column spec must not overwrite parent"
    );
    assert!(child_col.continuous);
    assert!(child_col.show_column_rule);

    let p_para_id = doc.allocate_object_id().unwrap();
    let c_para_id = doc.allocate_object_id().unwrap();
    let mut p_psup = RawMessage::default();
    p_psup.set_str(1, "ParentCallout");
    p_psup.set_str(2, "paragraph-style-callout");
    let mut tab = RawMessage::default();
    tab.set_f32(1, 120.0);
    tab.set_varint(2, 2);
    let mut tabs = RawMessage::default();
    tabs.replace_repeated_bytes(1, vec![tab.encode()]);
    let mut p_pp = RawMessage::default();
    p_pp.set_bytes(6, RgbaColor::CALLOUT_BG.to_tsp_color_bytes());
    p_pp.set_bool(10, true);
    p_pp.set_bool(14, true);
    p_pp.set_bytes(25, tabs.encode());
    p_pp.set_bool(26, true);
    p_pp.set_bool(41, true);
    p_pp.set_bytes(42, encode_reference(p_para_id));
    p_pp.set_bool(43, true);
    let mut p_pmsg = RawMessage::default();
    p_pmsg.set_bytes(1, p_psup.encode());
    p_pmsg.set_bytes(12, p_pp.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        p_para_id,
        MSG_PARA_STYLE,
        vec![1, 0, 5],
        p_pmsg,
    ))
    .unwrap();

    let mut c_psup = RawMessage::default();
    c_psup.set_bytes(3, encode_reference(p_para_id));
    let mut c_pp = RawMessage::default();
    c_pp.set_bool(5, true);
    c_pp.set_bool(24, true);
    let mut c_pmsg = RawMessage::default();
    c_pmsg.set_bytes(1, c_psup.encode());
    c_pmsg.set_bytes(12, c_pp.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        c_para_id,
        MSG_PARA_STYLE,
        vec![1, 0, 5],
        c_pmsg,
    ))
    .unwrap();

    let pstyles = doc.paragraph_styles().unwrap();
    let child_ps = pstyles.iter().find(|s| s.id == c_para_id).unwrap();
    assert!(child_ps.keep_with_next, "f10 keep_with_next must inherit");
    assert!(
        child_ps.page_break_before,
        "f14 page_break_before must inherit"
    );
    assert!(
        !child_ps.is_callout,
        "f5 fill_null must clear inherited callout fill"
    );

    let ext_paras = doc.extended_paragraph_styles().unwrap();
    let parent_ep = ext_paras.get(&p_para_id).unwrap();
    assert_eq!(parent_ep.show_in_bookmarks_list, Some(true));
    assert_eq!(parent_ep.drop_cap_lines, None);
    let child_ep = ext_paras.get(&c_para_id).unwrap();
    assert_eq!(
        child_ep.paragraph_fill_rgba, None,
        "f5 fill_null must block parent paragraph fill"
    );
    assert!(
        child_ep.tabs.is_empty(),
        "f24 tabs_null must block parent tabs"
    );
    assert_eq!(child_ep.show_in_bookmarks_list, Some(true));

    let policies = doc.paragraph_break_policies().unwrap();
    let p_bp = policies.get(&p_para_id).unwrap();
    assert_eq!(
        p_bp.widow_min_lines, 2,
        "f41 following_paragraph_style_null must not corrupt widow_min_lines"
    );
    assert_eq!(
        p_bp.orphan_min_lines, 2,
        "f42 following_paragraph_style ref must not corrupt orphan_min_lines"
    );

    let custom_bp = ParagraphBreakPolicy {
        keep_lines_together: true,
        widow_orphan_control: true,
        widow_min_lines: 3,
        orphan_min_lines: 4,
    };
    assert!(doc
        .set_paragraph_break_policy(c_para_id, custom_bp)
        .unwrap());
    let updated_policies = doc.paragraph_break_policies().unwrap();
    assert_eq!(updated_policies.get(&c_para_id), Some(&custom_bp));

    let cs_id = doc.allocate_object_id().unwrap();
    let mut cprops = RawMessage::default();
    cprops.set_f32(19, 9.9);
    cprops.set_f32(15, 7.7);
    cprops.set_varint(21, 9);
    cprops.set_f32(14, -2.5);
    cprops.set_varint(16, 2);
    cprops.set_bytes(29, encode_tsp_rgb(0.0, 0.0, 1.0, 1.0, Some(1)));
    cprops.set_bytes(23, encode_tsp_rgb(1.0, 0.0, 0.0, 1.0, Some(1)));
    let mut cmsg = RawMessage::default();
    cmsg.set_bytes(11, cprops.encode());
    doc.upsert_stylesheet_style(ArchiveObject::new_single(
        cs_id,
        MSG_CHAR_STYLE,
        vec![1, 0, 5],
        cmsg,
    ))
    .unwrap();
    let ext_chars = doc.extended_character_styles().unwrap();
    let ec = ext_chars.get(&cs_id).unwrap();
    assert_eq!(ec.tracking, None, "f19 must not be misread as tracking");
    assert_eq!(ec.baseline_shift_pt, Some(-2.5));
    assert_eq!(ec.ligatures, Some(2));
    assert_eq!(
        ec.underline_color,
        Some(RgbaColor {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        })
    );
    assert_eq!(
        ec.strikethrough_color,
        Some(RgbaColor {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        })
    );
}

#[test]
fn p0_2_storage_f24_bidi_and_serialize_snapshot_tags_roundtrip() {
    let mut doc = PagesDocument::new_blank_korean_a4("Hello\nمرحبا بالعالم\nTail").unwrap();
    let bidi_runs = vec![ParaBidiRun::new(0, false), ParaBidiRun::new(6, true)];
    doc.set_body_paragraph_bidi_runs(&bidi_runs).unwrap();
    assert_eq!(doc.body_paragraph_bidi_runs().unwrap(), bidi_runs);

    assert!(
        doc.set_body_paragraph_bidi_runs(&[ParaBidiRun::new(999, true)])
            .is_err(),
        "out-of-bounds UTF-16 BiDi run must fail closed"
    );

    let mut snap = doc.read_body_snapshot().unwrap();
    snap.list_runs = vec![StyleRun {
        utf16_index: 0,
        style_id: Some(ObjectId(105)),
    }];
    snap.smartfield_runs = vec![StyleRun {
        utf16_index: 1,
        style_id: Some(ObjectId(5001)),
    }];
    snap.column_runs = vec![StyleRun {
        utf16_index: 0,
        style_id: Some(ObjectId(107)),
    }];
    snap.footnote_runs = vec![StyleRun {
        utf16_index: 2,
        style_id: Some(ObjectId(5002)),
    }];
    snap.section_runs = vec![StyleRun {
        utf16_index: 0,
        style_id: Some(ObjectId(4)),
    }];
    snap.insertion_runs = vec![StyleRun {
        utf16_index: 3,
        style_id: Some(ObjectId(5003)),
    }];
    snap.deletion_runs = vec![StyleRun {
        utf16_index: 4,
        style_id: Some(ObjectId(5004)),
    }];
    snap.comment_runs = vec![StyleRun {
        utf16_index: 5,
        style_id: Some(ObjectId(5005)),
    }];

    let zip_bytes = doc.serialize_with_body_snapshot_zip_bytes(&snap).unwrap();
    let reopened = PagesDocument::open_zip_bytes(&zip_bytes).unwrap();
    let rt = reopened.read_body_snapshot().unwrap();
    assert_eq!(rt.list_runs, snap.list_runs);
    assert_eq!(rt.smartfield_runs, snap.smartfield_runs);
    assert_eq!(rt.column_runs, snap.column_runs);
    assert_eq!(rt.footnote_runs, snap.footnote_runs);
    assert_eq!(rt.section_runs, snap.section_runs);
    assert_eq!(rt.insertion_runs, snap.insertion_runs);
    assert_eq!(rt.deletion_runs, snap.deletion_runs);
    assert_eq!(rt.comment_runs, snap.comment_runs);
    assert_eq!(reopened.body_paragraph_bidi_runs().unwrap(), bidi_runs);
}

#[test]
fn p0_2_versioned_stylesheet_and_theme_parent_chain_with_cycle_guard() {
    let mut doc = PagesDocument::new_blank_korean_a4("Theme stylesheet test").unwrap();
    let ss_id = doc.stylesheet_id;
    let theme_ss_id = ObjectId(20_000);
    let theme_para_id = ObjectId(20_001);
    let child_para_id = ObjectId(20_002);

    let mut theme_ss_msg = RawMessage::default();
    theme_ss_msg.replace_repeated_bytes(1, vec![encode_reference(theme_para_id)]);
    let theme_ss_obj =
        ArchiveObject::new_single(theme_ss_id, MSG_STYLESHEET, vec![1, 0, 5], theme_ss_msg);
    let theme_para_obj = build_paragraph_style_rich(
        theme_para_id,
        theme_ss_id,
        "Theme Lead",
        "paragraph-style-theme-lead",
        None,
        false,
        TextAlignment::Center,
        true,
        false,
        false,
        0.0,
        12.0,
        8.0,
        4.0,
        16.0,
        true,
        false,
        Some("Georgia"),
        None,
        Some(1.4),
    );

    let mut child_sup = RawMessage::default();
    child_sup.set_str(1, "Doc Child");
    child_sup.set_bytes(3, encode_reference(theme_para_id));
    child_sup.set_bytes(5, encode_reference(ss_id));
    let mut child_msg = RawMessage::default();
    child_msg.set_bytes(1, child_sup.encode());
    let child_para_obj =
        ArchiveObject::new_single(child_para_id, MSG_PARA_STYLE, vec![1, 0, 5], child_msg);

    let old_slot = doc
        .package
        .iwa_components
        .remove("Index/DocumentStylesheet.iwa")
        .unwrap();
    let mut ss_objs = match old_slot {
        ComponentSlot::Decoded { objects, .. } => objects,
        ComponentSlot::Clean(raw) => pgx2_wire::decode_iwa_objects(&raw).unwrap(),
        _ => Vec::new(),
    };
    if let Some(root_ss) = ss_objs.iter_mut().find(|o| o.id == ss_id) {
        if let Some(m) = root_ss.primary_message_mut() {
            m.set_bytes(3, encode_reference(theme_ss_id));
        }
    }
    ss_objs.push(child_para_obj);
    doc.package.iwa_components.insert(
        "Index/DocumentStylesheet-12345.iwa".to_string(),
        ComponentSlot::Decoded {
            original_bytes: Vec::new(),
            objects: ss_objs,
            dirty: true,
        },
    );
    doc.package.iwa_components.insert(
        "Index/Theme-999.iwa".to_string(),
        ComponentSlot::Decoded {
            original_bytes: Vec::new(),
            objects: vec![theme_ss_obj, theme_para_obj],
            dirty: true,
        },
    );

    {
        let meta_objs = doc
            .package
            .iwa_components
            .get_mut("Index/Metadata.iwa")
            .unwrap()
            .decode_mut()
            .unwrap();
        let meta = meta_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
            .unwrap();
        let mm = meta.primary_message_mut().unwrap();
        let mut ci_doc = RawMessage::default();
        ci_doc.set_varint(1, 1);
        ci_doc.set_str(2, "Document");
        let mut ci_ss = RawMessage::default();
        ci_ss.set_varint(1, ss_id.0);
        ci_ss.set_str(2, "DocumentStylesheet");
        ci_ss.set_str(3, "DocumentStylesheet-12345");
        let mut ci_theme = RawMessage::default();
        ci_theme.set_varint(1, theme_ss_id.0);
        ci_theme.set_str(2, "Theme");
        ci_theme.set_str(3, "Theme-999");
        let mut ci_evil = RawMessage::default();
        ci_evil.set_varint(1, 99_999);
        ci_evil.set_str(2, "DocumentStylesheet");
        ci_evil.set_str(3, "../escape");
        mm.replace_repeated_bytes(
            3,
            vec![
                ci_doc.encode(),
                ci_ss.encode(),
                ci_theme.encode(),
                ci_evil.encode(),
            ],
        );
    }

    let keys = doc.stylesheet_component_keys().unwrap();
    assert_eq!(
        keys,
        vec![
            "Index/DocumentStylesheet-12345.iwa".to_string(),
            "Index/Theme-999.iwa".to_string(),
        ]
    );

    let styles = doc.paragraph_styles().unwrap();
    let resolved_child = styles.iter().find(|s| s.id == child_para_id).unwrap();
    assert_eq!(resolved_child.font_family, "Georgia");
    assert_eq!(resolved_child.font_size_pt, 16.0);
    assert_eq!(resolved_child.alignment, TextAlignment::Center);
    assert!(resolved_child.keep_with_next);

    let extra_id = doc.allocate_object_id().unwrap();
    let extra_cs = build_character_style_object(
        extra_id,
        ss_id,
        &CharacterStyleSummary {
            id: extra_id,
            bold: true,
            ..CharacterStyleSummary::default()
        },
    );
    doc.upsert_stylesheet_style(extra_cs).unwrap();
    assert!(doc.character_styles().unwrap().contains_key(&extra_id));

    {
        let theme_objs = doc
            .package
            .iwa_components
            .get_mut("Index/Theme-999.iwa")
            .unwrap()
            .decode_mut()
            .unwrap();
        let theme_ss = theme_objs.iter_mut().find(|o| o.id == theme_ss_id).unwrap();
        theme_ss
            .primary_message_mut()
            .unwrap()
            .set_bytes(3, encode_reference(ss_id));
    }
    let cyc_err = doc.stylesheet_component_keys().unwrap_err();
    assert!(
        matches!(cyc_err, ModelError::CyclicStyleInheritance(_)),
        "cyclic stylesheet parent chain must fail closed: {cyc_err:?}"
    );

    let root_ss_id = ObjectId(30_000);
    {
        let theme_objs = doc
            .package
            .iwa_components
            .get_mut("Index/Theme-999.iwa")
            .unwrap()
            .decode_mut()
            .unwrap();
        let theme_ss = theme_objs.iter_mut().find(|o| o.id == theme_ss_id).unwrap();
        theme_ss
            .primary_message_mut()
            .unwrap()
            .set_bytes(3, encode_reference(root_ss_id));
    }
    let root_ss_obj = ArchiveObject::new_single(
        root_ss_id,
        MSG_STYLESHEET,
        vec![1, 0, 5],
        RawMessage::default(),
    );
    doc.package.iwa_components.insert(
        "Index/Theme-Root.iwa".to_string(),
        ComponentSlot::Decoded {
            original_bytes: Vec::new(),
            objects: vec![root_ss_obj],
            dirty: true,
        },
    );
    let tight_hops = SecurityBudget::strict_default()
        .try_with_max_idref_hops(1)
        .unwrap();
    let hop_err = doc
        .stylesheet_component_keys_with_budget(&tight_hops)
        .unwrap_err();
    assert!(
        matches!(hop_err, ModelError::Budget(_)),
        "exceeding max_idref_hops must fail closed with Budget error: {hop_err:?}"
    );
}

#[test]
fn clean_room_blank_archive_and_footnote_satisfy_pages_14_5_wire_invariants() {
    let mut doc = PagesDocument::new_blank_korean_a4("한글 및 English 문단").unwrap();
    let var_id = doc
        .synthesize_alignment_variation(ObjectId(101), TextAlignment::Justified)
        .unwrap();
    let (fn_att, fn_st) = build_footnote_objects(
        ObjectId(1500),
        ObjectId(1501),
        doc.stylesheet_id,
        "Footnote body",
    );
    assert_eq!(fn_att.primary_type(), Some(MSG_FOOTNOTE_ATTACHMENT));
    let fn_msg = fn_st.primary_message().expect("footnote storage message");
    assert_eq!(fn_msg.get_varint(1), Some(2));
    assert!(fn_msg.get_bytes(5).is_some());
    assert!(fn_msg.get_bytes(6).is_some());
    assert!(fn_msg.get_bytes(7).is_some());
    assert_eq!(fn_msg.get_bool(10), Some(true));
    assert!(fn_msg.get_bytes(14).is_some());
    assert!(fn_msg.get_bytes(24).is_some());

    let zip_bytes = doc.package.to_zip_bytes().unwrap();
    let mut pkg = pgx2_container::PagesPackage::from_zip_bytes(&zip_bytes).unwrap();

    let ss_objs = pkg
        .iwa_components
        .get_mut("Index/DocumentStylesheet.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    let ss_root = ss_objs
        .iter()
        .find(|o| o.primary_type() == Some(MSG_STYLESHEET))
        .expect("stylesheet root");
    let ss_msg = ss_root.primary_message().expect("stylesheet msg");
    assert_eq!(ss_msg.get_bool(4), Some(false));
    assert_eq!(ss_msg.get_bool(6), Some(true));
    let idents: Vec<String> = ss_msg
        .get_all_bytes(2)
        .into_iter()
        .filter_map(|b| RawMessage::decode(b).ok())
        .filter_map(|m| m.get_str(1).ok().flatten().map(str::to_string))
        .collect();
    for req in [
        "paragraph-style-default",
        "column-style-default",
        "text-0-liststyle-None",
        "character-style-null",
        "drawingline-0-drawinglineStyle",
        "svgimport-0-shapestyle",
    ] {
        assert!(
            idents.iter().any(|s| s == req),
            "missing required Pages 14.5 stylesheet identifier: {req}"
        );
    }

    let doc_objs = pkg
        .iwa_components
        .get_mut("Index/Document.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    let root_msg = doc_objs
        .iter()
        .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
        .and_then(|o| o.primary_message())
        .expect("TP.DocumentArchive");
    let theme_id =
        pgx2_wire::decode_reference(root_msg.get_bytes(6).expect("theme ref f6")).unwrap();
    assert!(
        doc_objs
            .iter()
            .any(|o| o.id == theme_id && o.primary_type() == Some(10_001)),
        "TP.ThemeArchive (10001) must exist"
    );
    let body_msg = doc_objs
        .iter()
        .find(|o| o.id == ObjectId(200) && o.primary_type() == Some(MSG_STORAGE))
        .and_then(|o| o.primary_message())
        .expect("body storage");
    assert_eq!(body_msg.get_varint(1), Some(0));
    assert_eq!(body_msg.get_bool(10), Some(true));

    let meta_objs = pkg
        .iwa_components
        .get_mut("Index/Metadata.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    let meta_msg = meta_objs
        .iter()
        .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
        .and_then(|o| o.primary_message())
        .expect("TSP.PackageMetadata");
    assert_eq!(meta_msg.decode_packed_varints(5).unwrap(), vec![2, 0, 0]);
    assert_eq!(meta_msg.decode_packed_varints(6).unwrap(), vec![2, 0, 0]);
    assert_eq!(meta_msg.decode_packed_varints(7).unwrap(), vec![14, 4, 1]);
    assert!(meta_msg.get_varint(1).unwrap_or(0) >= var_id.0);

    let mut found_var_ext_ref = false;
    for comp_b in meta_msg.get_all_bytes(3) {
        let ci = RawMessage::decode(comp_b).unwrap();
        assert_eq!(ci.decode_packed_varints(4).unwrap(), vec![2, 0, 0]);
        assert_eq!(ci.decode_packed_varints(5).unwrap(), vec![2, 0, 0]);
        if ci.get_str(2).unwrap() == Some("Document") {
            for ext_b in ci.get_all_bytes(6) {
                let em = RawMessage::decode(ext_b).unwrap();
                if em.get_varint(1) == Some(100) && em.get_varint(2) == Some(var_id.0) {
                    found_var_ext_ref = true;
                }
            }
        }
    }
    assert!(
        found_var_ext_ref,
        "newly synthesized style variation must be synced into Metadata.iwa Document external_references"
    );

    let mut setup = PageSetup::default();
    setup.header_text = "Header Report".to_string();
    setup.footer_text = "Page {page} / {pages}".to_string();
    let hf_doc = PagesDocument::new_with_setup("Body", setup).unwrap();
    let hf_bytes = hf_doc.package.to_zip_bytes().unwrap();
    let mut hf_pkg = pgx2_container::PagesPackage::from_zip_bytes(&hf_bytes).unwrap();
    let hf_ss = hf_pkg
        .iwa_components
        .get_mut("Index/DocumentStylesheet.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    for oid in [ObjectId(101), ObjectId(102), ObjectId(103), ObjectId(104)] {
        let pm = hf_ss
            .iter()
            .find(|o| o.id == oid && o.primary_type() == Some(MSG_PARA_STYLE))
            .and_then(|o| o.primary_message())
            .expect("canonical para style");
        assert!(
            pm.get_varint(10).unwrap_or(0) > 0,
            "ParagraphStyleArchive {:?} must emit non-zero f10 override_count",
            oid
        );
    }
    let num_list = hf_ss
        .iter()
        .find(|o| o.id == ObjectId(106) && o.primary_type() == Some(MSG_LIST_STYLE))
        .and_then(|o| o.primary_message())
        .expect("numbered list style");
    let f12_em = num_list.get_f32(12).expect("list f12 text indent in ems");
    assert!(
        f12_em > 0.5 && f12_em < 4.0,
        "list f12 text indent must be in ems (got {f12_em})"
    );
    let hf_doc_objs = hf_pkg
        .iwa_components
        .get_mut("Index/Document.iwa")
        .unwrap()
        .ensure_decoded()
        .unwrap();
    let odd_hdr = hf_doc_objs
        .iter()
        .find(|o| o.id == ObjectId(209) && o.primary_type() == Some(MSG_STORAGE))
        .and_then(|o| o.primary_message())
        .expect("odd/default header storage");
    assert_eq!(odd_hdr.get_str(3).unwrap(), Some("Header Report"));
    let odd_ftr = hf_doc_objs
        .iter()
        .find(|o| o.id == ObjectId(212) && o.primary_type() == Some(MSG_STORAGE))
        .and_then(|o| o.primary_message())
        .expect("odd/default footer storage");
    assert!(
        odd_ftr
            .get_str(3)
            .unwrap()
            .unwrap_or("")
            .contains('\u{FFFC}'),
        "footer must materialize {{page}}/{{pages}} as PageNumberAttachmentArchive (2043)"
    );
    assert!(
        hf_doc_objs.iter().any(|o| o.primary_type() == Some(2043)),
        "Document.iwa must contain 2043 PageNumberAttachmentArchive objects"
    );
}
