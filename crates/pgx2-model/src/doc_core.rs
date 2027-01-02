#![forbid(unsafe_code)]

//! `PagesDocument` loading, blank synthesis, page setup, masters, and TOC operations.

use crate::*;
use pgx2_container::{ComponentSlot, ContainerTopology, PagesPackage};
use pgx2_contracts::SecurityBudget;
use pgx2_wire::{decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage};
use std::collections::{BTreeMap, BTreeSet};

impl PagesDocument {
    pub fn open_zip_bytes(bytes: &[u8]) -> Result<Self, ModelError> {
        let package = PagesPackage::from_zip_bytes(bytes)?;
        Self::from_package(package)
    }

    pub fn open_zip_bytes_with_budget(
        bytes: &[u8],
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<Self, ModelError> {
        budget.validate()?;
        let package = PagesPackage::from_zip_bytes_with_budget(bytes, budget)?;
        Self::from_package(package)
    }

    pub fn open_path(path: &std::path::Path) -> Result<Self, ModelError> {
        let package = PagesPackage::open_path(path)?;
        Self::from_package(package)
    }

    pub fn from_package(mut package: PagesPackage) -> Result<Self, ModelError> {
        let (stylesheet_id, body_storage_id, needs_synth_body) = {
            let doc_slot = package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?;
            let doc_objs = doc_slot.ensure_decoded()?;

            let root = doc_objs
                .iter()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                .ok_or(ModelError::NotPagesDocument)?;
            let root_msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;

            if root_msg.get_bytes(15).is_none() {
                return Err(ModelError::NotPagesDocument);
            }

            let stylesheet_id =
                decode_reference(root_msg.get_bytes(2).ok_or(ModelError::MissingStylesheet)?)?;
            let settings_id_opt = root_msg.get_bytes(7).and_then(|b| decode_reference(b).ok());
            let has_body = settings_id_opt
                .and_then(|sid| {
                    doc_objs
                        .iter()
                        .find(|o| o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS))
                })
                .or_else(|| {
                    doc_objs
                        .iter()
                        .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
                })
                .and_then(|so| so.primary_message())
                .and_then(|sm| sm.get_bool(1))
                .unwrap_or(true);
            match root_msg.get_bytes(4) {
                Some(ref_b) => {
                    let bid = decode_reference(ref_b)?;
                    let exists = doc_objs
                        .iter()
                        .any(|o| o.id == bid && o.primary_type() == Some(MSG_STORAGE));
                    if !exists && !has_body {
                        (stylesheet_id, bid, true)
                    } else {
                        (stylesheet_id, bid, false)
                    }
                }
                None if !has_body => (stylesheet_id, ObjectId(200), true),
                None => return Err(ModelError::MissingBodyStorage),
            }
        };

        if needs_synth_body {
            if let Some(doc_slot) = package.iwa_components.get_mut("Index/Document.iwa") {
                let objs = doc_slot.decode_mut()?;
                let mut storage_msg = RawMessage::default();
                storage_msg.set_varint(1, 0);
                storage_msg.set_bytes(2, encode_reference(stylesheet_id));
                let storage_obj = ArchiveObject::new_single(
                    body_storage_id,
                    MSG_STORAGE,
                    vec![1, 0, 5],
                    storage_msg,
                );
                objs.push(storage_obj);
                if let Some(root) = objs
                    .iter_mut()
                    .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                {
                    if let Some(rm) = root.primary_message_mut() {
                        if rm.get_bytes(4).is_none() {
                            rm.set_bytes(4, encode_reference(body_storage_id));
                        }
                    }
                }
            }
        }

        let doc = Self {
            package,
            body_storage_id,
            stylesheet_id,
            meta_generation: 1,
            object_index_cache: std::sync::RwLock::new((0, 0, BTreeMap::new())),
        };
        let _ = doc.read_body_snapshot()?;
        Ok(doc)
    }

    pub fn new_blank_korean_a4(initial_text: &str) -> Result<Self, ModelError> {
        Self::new_with_setup(initial_text, PageSetup::default())
    }

    pub fn new_page_layout_a4(canvas_page_count: usize) -> Result<Self, ModelError> {
        let mut doc = Self::new_with_setup("", PageSetup::default())?;
        let count = canvas_page_count.max(1);
        let graph_id = doc.allocate_object_id()?;
        let mut graph = LinkedTextThreadGraph::new(graph_id);
        for idx in 0..count {
            graph
                .canvas_pages
                .push(CanvasPageSpec::standard(idx as u32, ObjectId(4)));
        }
        doc.set_linked_thread_graph(&graph)?;
        doc.set_document_mode(DocumentMode::PageLayout)?;
        Ok(doc)
    }

    pub fn new_with_setup(initial_text: &str, setup: PageSetup) -> Result<Self, ModelError> {
        let mut pkg = PagesPackage::new(ContainerTopology::FlatZip);

        let stylesheet_id = ObjectId(100);
        let body_para_style_id = ObjectId(101);
        let heading1_style_id = ObjectId(102);
        let heading2_style_id = ObjectId(103);
        let callout_style_id = ObjectId(104);
        let bullet_list_id = ObjectId(105);
        let numbered_list_id = ObjectId(106);
        let default_col_style_id = ObjectId(107);
        let none_list_id = ObjectId(108);
        let null_char_style_id = ObjectId(109);
        let drawingline_shape_style_id = ObjectId(110);
        let svgimport_shape_style_id = ObjectId(111);
        let floating_drawables_id = ObjectId(3);
        let default_section_id = ObjectId(4);
        let theme_id = ObjectId(6);
        let body_storage_id = ObjectId(200);
        let header_storage_id = ObjectId(201);
        let footer_storage_id = ObjectId(202);
        let doc_root_id = ObjectId(1);
        let metadata_id = ObjectId(2);

        let body_style = build_paragraph_style_full(
            body_para_style_id,
            stylesheet_id,
            "본문",
            "paragraph-style-default",
            None,
            false,
            TextAlignment::Left,
            false,
            false,
            false,
            0.0,
            0.0,
            0.0,
            6.0,
            11.0,
            false,
        );
        let h1_style = build_paragraph_style_rich(
            heading1_style_id,
            stylesheet_id,
            "제목 1",
            "paragraph-style-heading-1",
            Some(body_para_style_id),
            false,
            TextAlignment::Left,
            true,
            false,
            false,
            0.0,
            0.0,
            14.0,
            8.0,
            18.0,
            true,
            false,
            Some("HelveticaNeue-Bold"),
            Some(RgbaColor::BLACK),
            None,
        );
        let h2_style = build_paragraph_style_rich(
            heading2_style_id,
            stylesheet_id,
            "제목 2",
            "paragraph-style-heading-2",
            Some(body_para_style_id),
            false,
            TextAlignment::Left,
            true,
            false,
            false,
            0.0,
            0.0,
            10.0,
            5.0,
            13.5,
            true,
            false,
            Some("HelveticaNeue-Bold"),
            Some(RgbaColor::BLACK),
            None,
        );
        let callout_style = build_paragraph_style_rich(
            callout_style_id,
            stylesheet_id,
            "콜아웃 박스",
            "paragraph-style-callout",
            Some(body_para_style_id),
            false,
            TextAlignment::Left,
            false,
            false,
            true,
            10.0,
            10.0,
            6.0,
            8.0,
            10.5,
            false,
            false,
            Some("HelveticaNeue"),
            Some(RgbaColor::BLACK),
            None,
        );
        let bullet_list = build_list_style_object(bullet_list_id, stylesheet_id, ListKind::Bullet);
        let numbered_list =
            build_list_style_object(numbered_list_id, stylesheet_id, ListKind::Numbered);
        let mut default_col_style = build_column_style_object(
            default_col_style_id,
            stylesheet_id,
            "None",
            "column-style-default",
            true,
            &ColumnLayoutSpec::single(),
            false,
        );
        default_col_style.set_object_references(vec![stylesheet_id]);
        let none_list = build_list_style_object(none_list_id, stylesheet_id, ListKind::None);

        let mut null_char_sup = RawMessage::default();
        null_char_sup.set_str(1, "None");
        null_char_sup.set_str(2, "character-style-null");
        null_char_sup.set_bytes(5, encode_reference(stylesheet_id));
        let mut null_char_msg = RawMessage::default();
        null_char_msg.set_bytes(1, null_char_sup.encode());
        null_char_msg.set_varint(10, 0);
        let mut null_char_style = ArchiveObject::new_single(
            null_char_style_id,
            MSG_CHAR_STYLE,
            vec![1, 0, 5],
            null_char_msg,
        );
        null_char_style.set_object_references(vec![stylesheet_id]);

        let make_required_shape_style = |oid: ObjectId, name: &str, ident: &str| -> ArchiveObject {
            let mut style_sup = RawMessage::default();
            style_sup.set_str(1, name);
            style_sup.set_str(2, ident);
            style_sup.set_bytes(5, encode_reference(stylesheet_id));
            let mut tsd_shape_sup = RawMessage::default();
            tsd_shape_sup.set_bytes(1, style_sup.encode());
            tsd_shape_sup.set_varint(10, 0);
            let mut msg = RawMessage::default();
            msg.set_bytes(1, tsd_shape_sup.encode());
            msg.set_varint(2, 0);
            msg.set_bytes(3, encode_reference(body_para_style_id));
            let mut obj = ArchiveObject::new_single(oid, MSG_SHAPE_STYLE, vec![1, 0, 5], msg);
            obj.set_object_references(vec![stylesheet_id, body_para_style_id]);
            obj
        };
        let drawingline_shape_style = make_required_shape_style(
            drawingline_shape_style_id,
            "Drawing Line",
            "drawingline-0-drawinglineStyle",
        );
        let svgimport_shape_style = make_required_shape_style(
            svgimport_shape_style_id,
            "SVG Import",
            "svgimport-0-shapestyle",
        );

        let all_style_ids = vec![
            body_para_style_id,
            heading1_style_id,
            heading2_style_id,
            callout_style_id,
            bullet_list_id,
            numbered_list_id,
            default_col_style_id,
            none_list_id,
            null_char_style_id,
            drawingline_shape_style_id,
            svgimport_shape_style_id,
        ];

        let mut ss_msg = RawMessage::default();
        ss_msg.replace_repeated_bytes(
            1,
            all_style_ids
                .iter()
                .map(|&id| encode_reference(id))
                .collect(),
        );

        let mut ident_entries = Vec::new();
        for (ident, oid) in &[
            ("paragraph-style-default", body_para_style_id),
            ("paragraph-style-heading-1", heading1_style_id),
            ("paragraph-style-heading-2", heading2_style_id),
            ("paragraph-style-callout", callout_style_id),
            ("liststyle-bullet", bullet_list_id),
            ("liststyle-numbered", numbered_list_id),
            ("column-style-default", default_col_style_id),
            ("text-0-liststyle-None", none_list_id),
            ("character-style-null", null_char_style_id),
            ("drawingline-0-drawinglineStyle", drawingline_shape_style_id),
            ("svgimport-0-shapestyle", svgimport_shape_style_id),
        ] {
            let mut e = RawMessage::default();
            e.set_str(1, ident);
            e.set_bytes(2, encode_reference(*oid));
            ident_entries.push(e.encode());
        }
        ss_msg.replace_repeated_bytes(2, ident_entries);
        ss_msg.set_bool(4, false);
        ss_msg.set_bool(6, true);

        let mut ss_obj =
            ArchiveObject::new_single(stylesheet_id, MSG_STYLESHEET, vec![1, 0, 5], ss_msg);
        ss_obj.set_object_references(all_style_ids.clone());

        pkg.iwa_components.insert(
            "Index/DocumentStylesheet.iwa".to_string(),
            ComponentSlot::Decoded {
                original_bytes: Vec::new(),
                objects: vec![
                    ss_obj,
                    body_style,
                    h1_style,
                    h2_style,
                    callout_style,
                    bullet_list,
                    numbered_list,
                    default_col_style,
                    none_list,
                    null_char_style,
                    drawingline_shape_style,
                    svgimport_shape_style,
                ],
                dirty: true,
            },
        );

        let default_para_data = encode_para_data_table(&[ParaDataEntry {
            utf16_index: 0,
            first: 0,
            second: 0,
        }]);
        let mut lang_entry = RawMessage::default();
        lang_entry.set_varint(1, 0);
        let mut lang_table = RawMessage::default();
        lang_table.set_bytes(1, lang_entry.encode());

        let mut storage_msg = RawMessage::default();
        storage_msg.set_varint(1, 0);
        storage_msg.set_bytes(2, encode_reference(stylesheet_id));
        storage_msg.set_str(3, initial_text);
        let init_runs = vec![StyleRun {
            utf16_index: 0,
            style_id: Some(body_para_style_id),
        }];
        storage_msg.set_bytes(5, encode_object_attribute_table(&init_runs));
        storage_msg.set_bytes(6, default_para_data.clone());
        storage_msg.set_bytes(
            7,
            encode_object_attribute_table(&[StyleRun {
                utf16_index: 0,
                style_id: Some(none_list_id),
            }]),
        );
        storage_msg.set_bool(10, true);
        storage_msg.set_bytes(
            12,
            encode_object_attribute_table(&[StyleRun {
                utf16_index: 0,
                style_id: Some(default_col_style_id),
            }]),
        );
        storage_msg.set_bytes(14, default_para_data.clone());
        storage_msg.set_bytes(
            17,
            encode_object_attribute_table(&[StyleRun {
                utf16_index: 0,
                style_id: Some(default_section_id),
            }]),
        );
        storage_msg.set_bytes(24, default_para_data.clone());
        storage_msg.set_bytes(28, lang_table.encode());
        let mut storage_obj =
            ArchiveObject::new_single(body_storage_id, MSG_STORAGE, vec![1, 0, 5], storage_msg);
        storage_obj.set_object_references(vec![
            stylesheet_id,
            body_para_style_id,
            none_list_id,
            default_col_style_id,
            default_section_id,
        ]);
        let floating_obj =
            build_floating_drawables_archive(floating_drawables_id, &BTreeMap::new());
        let settings_id = ObjectId(7);
        let hf_frag_id = ObjectId(143);
        let hdr_center_id = ObjectId(144);
        let hdr_right_id = ObjectId(145);
        let ftr_center_id = ObjectId(146);
        let ftr_right_id = ObjectId(147);
        let hf_frag_left_id = ObjectId(148);
        let hf_frag_right_id = ObjectId(149);

        let mut section_obj = build_section_object(
            default_section_id,
            "Section 1",
            SectionStartKind::NextPage,
            true,
        );
        if let Some(sec_msg) = section_obj.primary_message_mut() {
            sec_msg.set_bytes(23, encode_reference(hf_frag_id));
            sec_msg.set_bytes(24, encode_reference(hf_frag_left_id));
            sec_msg.set_bytes(25, encode_reference(hf_frag_right_id));
            sec_msg.set_str(26, "Blank");
            sec_msg.set_varint(28, 0);
        }
        section_obj.set_object_references(vec![hf_frag_id, hf_frag_left_id, hf_frag_right_id]);

        let mut next_hf_attach_id = 220u64;
        let mut hf_attach_objs: Vec<ArchiveObject> = Vec::new();
        let mut make_hf_storage = |oid: ObjectId, txt: &str| -> ArchiveObject {
            let mut rendered = String::with_capacity(txt.len());
            let mut att_runs: Vec<StyleRun> = Vec::new();
            let mut extra_refs: Vec<ObjectId> = Vec::new();
            let mut rest = txt;
            let mut u16_pos = 0u32;
            while !rest.is_empty() {
                let next_page = rest.find("{page}");
                let next_pages = rest.find("{pages}");
                let hit = match (next_page, next_pages) {
                    (Some(a), Some(b)) => {
                        if b <= a {
                            Some((b, "{pages}", 1u64))
                        } else {
                            Some((a, "{page}", 0u64))
                        }
                    }
                    (Some(a), None) => Some((a, "{page}", 0u64)),
                    (None, Some(b)) => Some((b, "{pages}", 1u64)),
                    (None, None) => None,
                };
                if let Some((pos, tok, kind_code)) = hit {
                    let prefix = &rest[..pos];
                    rendered.push_str(prefix);
                    u16_pos += prefix.encode_utf16().count() as u32;
                    let aid = ObjectId(next_hf_attach_id);
                    next_hf_attach_id += 1;
                    let mut num_super = RawMessage::default();
                    num_super.set_varint(2, kind_code);
                    let mut num_msg = RawMessage::default();
                    num_msg.set_bytes(1, num_super.encode());
                    num_msg.set_varint(2, 0);
                    num_msg.set_str(4, "decimal");
                    hf_attach_objs.push(ArchiveObject::new_single(
                        aid,
                        2043,
                        vec![1, 0, 5],
                        num_msg,
                    ));
                    att_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(aid),
                    });
                    extra_refs.push(aid);
                    rendered.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                    rest = &rest[pos + tok.len()..];
                } else {
                    rendered.push_str(rest);
                    break;
                }
            }
            let mut m = RawMessage::default();
            m.set_varint(1, 1);
            m.set_bytes(2, encode_reference(stylesheet_id));
            m.set_str(3, &rendered);
            m.set_bytes(
                5,
                encode_object_attribute_table(&[StyleRun {
                    utf16_index: 0,
                    style_id: Some(body_para_style_id),
                }]),
            );
            m.set_bytes(6, default_para_data.clone());
            m.set_bytes(
                7,
                encode_object_attribute_table(&[StyleRun {
                    utf16_index: 0,
                    style_id: Some(none_list_id),
                }]),
            );
            if !att_runs.is_empty() {
                m.set_bytes(9, encode_object_attribute_table(&att_runs));
            }
            m.set_bool(10, true);
            m.set_bytes(14, default_para_data.clone());
            m.set_bytes(24, default_para_data.clone());
            let mut obj = ArchiveObject::new_single(oid, MSG_STORAGE, vec![1, 0, 5], m);
            let mut refs = vec![stylesheet_id, body_para_style_id, none_list_id];
            refs.extend(extra_refs);
            obj.set_object_references(refs);
            obj
        };
        let make_hf_frag = |fid: ObjectId,
                            h_ids: [ObjectId; 3],
                            f_ids: [ObjectId; 3]|
         -> ArchiveObject {
            let mut hf_frag_msg = RawMessage::default();
            hf_frag_msg
                .replace_repeated_bytes(1, h_ids.iter().map(|&id| encode_reference(id)).collect());
            hf_frag_msg
                .replace_repeated_bytes(2, f_ids.iter().map(|&id| encode_reference(id)).collect());
            let mut obj = ArchiveObject::new_single(
                fid,
                MSG_HEADER_FOOTER_FRAGMENT,
                vec![1, 0, 5],
                hf_frag_msg,
            );
            obj.set_object_references(vec![
                h_ids[0], h_ids[1], h_ids[2], f_ids[0], f_ids[1], f_ids[2],
            ]);
            obj
        };

        let hdr_obj = make_hf_storage(header_storage_id, &setup.header_text);
        let hdr_c_obj = make_hf_storage(hdr_center_id, "");
        let hdr_r_obj = make_hf_storage(hdr_right_id, "");
        let ftr_obj = make_hf_storage(footer_storage_id, &setup.footer_text);
        let ftr_c_obj = make_hf_storage(ftr_center_id, "");
        let ftr_r_obj = make_hf_storage(ftr_right_id, "");
        let hf_frag_obj = make_hf_frag(
            hf_frag_id,
            [header_storage_id, hdr_center_id, hdr_right_id],
            [footer_storage_id, ftr_center_id, ftr_right_id],
        );

        let hf_l_h_ids = [ObjectId(203), ObjectId(204), ObjectId(205)];
        let hf_l_f_ids = [ObjectId(206), ObjectId(207), ObjectId(208)];
        let hf_frag_left_obj = make_hf_frag(hf_frag_left_id, hf_l_h_ids, hf_l_f_ids);

        let hf_r_h_ids = [ObjectId(209), ObjectId(210), ObjectId(211)];
        let hf_r_f_ids = [ObjectId(212), ObjectId(213), ObjectId(214)];
        let hf_frag_right_obj = make_hf_frag(hf_frag_right_id, hf_r_h_ids, hf_r_f_ids);

        let theme_palette: &[(f32, f32, f32)] = &[
            (1.0, 1.0, 1.0),
            (0.9, 0.9, 0.9),
            (0.6, 0.6, 0.6),
            (0.3, 0.3, 0.3),
            (0.0, 0.0, 0.0),
            (0.2, 0.5, 0.9),
            (0.2, 0.7, 0.4),
            (0.9, 0.7, 0.1),
            (0.9, 0.4, 0.2),
            (0.6, 0.3, 0.8),
        ];
        let mut theme_swatches: Vec<Vec<u8>> = Vec::with_capacity(30);
        for _ in 0..3 {
            for &(r, g, b) in theme_palette {
                let mut col = RawMessage::default();
                col.set_varint(1, 1);
                col.set_f32(3, r);
                col.set_f32(4, g);
                col.set_f32(5, b);
                col.set_f32(6, 1.0);
                col.set_varint(12, 1);
                theme_swatches.push(col.encode());
            }
        }
        let mut tss_theme = RawMessage::default();
        tss_theme.set_str(3, "Blank");
        tss_theme.set_bytes(4, encode_reference(stylesheet_id));
        tss_theme.replace_repeated_bytes(10, theme_swatches);
        let mut tp_theme = RawMessage::default();
        tp_theme.set_bytes(1, tss_theme.encode());
        let mut theme_obj = ArchiveObject::new_single(theme_id, 10_001, vec![1, 0, 5], tp_theme);
        theme_obj.set_object_references(vec![stylesheet_id]);

        let mut settings_msg = RawMessage::default();
        settings_msg.set_bool(1, true);
        settings_msg.set_bool(2, true);
        settings_msg.set_bool(3, true);
        settings_msg.set_bool(9, false);
        settings_msg.set_str(21, "ko");
        settings_msg.set_str(23, "ko_KR");
        settings_msg.set_str(25, "Blank");
        settings_msg.set_bool(34, false);
        let settings_obj =
            ArchiveObject::new_single(settings_id, MSG_TP_SETTINGS, vec![1, 0, 5], settings_msg);

        let mut tsk_doc = RawMessage::default();
        tsk_doc.set_str(4, "ko_KR");
        tsk_doc.set_str(9, "ko_KR");
        let mut super_doc = RawMessage::default();
        super_doc.set_bytes(1, tsk_doc.encode());
        super_doc.set_str(3, "ko");
        let mut root_msg = RawMessage::default();
        root_msg.set_bytes(2, encode_reference(stylesheet_id));
        root_msg.set_bytes(3, encode_reference(floating_drawables_id));
        root_msg.set_bytes(4, encode_reference(body_storage_id));
        root_msg.set_bytes(6, encode_reference(theme_id));
        root_msg.set_bytes(7, encode_reference(settings_id));
        root_msg.set_bytes(15, super_doc.encode());
        root_msg.set_f32(30, setup.page_width_pt);
        root_msg.set_f32(31, setup.page_height_pt);
        root_msg.set_f32(32, setup.left_margin_pt);
        root_msg.set_f32(33, setup.right_margin_pt);
        root_msg.set_f32(34, setup.top_margin_pt);
        root_msg.set_f32(35, setup.bottom_margin_pt);
        root_msg.set_f32(36, setup.header_margin_pt);
        root_msg.set_f32(37, setup.footer_margin_pt);
        root_msg.set_f32(38, 1.0);
        root_msg.set_bool(39, false);
        root_msg.set_bool(40, false);
        root_msg.set_varint(
            42,
            if setup.page_width_pt > setup.page_height_pt {
                1
            } else {
                0
            },
        );
        root_msg.set_str(43, " ");
        root_msg.set_str(44, &setup.paper_id);
        root_msg.set_bool(46, true);
        root_msg.set_bool(49, false);

        let mut root_obj =
            ArchiveObject::new_single(doc_root_id, MSG_TP_DOCUMENT, vec![1, 0, 5], root_msg);
        root_obj.set_object_references(vec![
            stylesheet_id,
            floating_drawables_id,
            body_storage_id,
            theme_id,
            settings_id,
        ]);

        let mut doc_objects = vec![
            root_obj,
            theme_obj,
            settings_obj,
            floating_obj,
            section_obj,
            hf_frag_obj,
            hf_frag_left_obj,
            hf_frag_right_obj,
            storage_obj,
            hdr_obj,
            hdr_c_obj,
            hdr_r_obj,
            ftr_obj,
            ftr_c_obj,
            ftr_r_obj,
        ];
        for (idx, id) in hf_l_h_ids.into_iter().enumerate() {
            let txt = if idx == 0 {
                setup.header_text.as_str()
            } else {
                ""
            };
            doc_objects.push(make_hf_storage(id, txt));
        }
        for (idx, id) in hf_l_f_ids.into_iter().enumerate() {
            let txt = if idx == 0 {
                setup.footer_text.as_str()
            } else {
                ""
            };
            doc_objects.push(make_hf_storage(id, txt));
        }
        for (idx, id) in hf_r_h_ids.into_iter().enumerate() {
            let txt = if idx == 0 {
                setup.header_text.as_str()
            } else {
                ""
            };
            doc_objects.push(make_hf_storage(id, txt));
        }
        for (idx, id) in hf_r_f_ids.into_iter().enumerate() {
            let txt = if idx == 0 {
                setup.footer_text.as_str()
            } else {
                ""
            };
            doc_objects.push(make_hf_storage(id, txt));
        }
        doc_objects.extend(hf_attach_objs);

        pkg.iwa_components.insert(
            "Index/Document.iwa".to_string(),
            ComponentSlot::Decoded {
                original_bytes: Vec::new(),
                objects: doc_objects,
                dirty: true,
            },
        );

        let mut comp_ss = RawMessage::default();
        comp_ss.set_varint(1, stylesheet_id.0);
        comp_ss.set_str(2, "DocumentStylesheet");
        comp_ss.set_packed_varints(4, &[2, 0, 0]);
        comp_ss.set_packed_varints(5, &[2, 0, 0]);
        comp_ss.set_bool(10, false);
        comp_ss.set_varint(12, 1);

        let mut doc_ext_refs: Vec<Vec<u8>> = Vec::with_capacity(all_style_ids.len() + 1);
        for oid in std::iter::once(stylesheet_id).chain(all_style_ids.iter().copied()) {
            let mut ext = RawMessage::default();
            ext.set_varint(1, stylesheet_id.0);
            ext.set_varint(2, oid.0);
            doc_ext_refs.push(ext.encode());
        }
        let mut comp_doc = RawMessage::default();
        comp_doc.set_varint(1, doc_root_id.0);
        comp_doc.set_str(2, "Document");
        comp_doc.set_packed_varints(4, &[2, 0, 0]);
        comp_doc.set_packed_varints(5, &[2, 0, 0]);
        comp_doc.replace_repeated_bytes(6, doc_ext_refs);
        comp_doc.set_bool(10, false);
        comp_doc.set_varint(12, 1);

        let mut meta_msg = RawMessage::default();
        meta_msg.set_varint(1, 1000);
        meta_msg.replace_repeated_bytes(3, vec![comp_ss.encode(), comp_doc.encode()]);
        meta_msg.set_packed_varints(5, &[2, 0, 0]);
        meta_msg.set_packed_varints(6, &[2, 0, 0]);
        meta_msg.set_packed_varints(7, &[14, 4, 1]);
        meta_msg.set_varint(8, 1);
        let meta_obj =
            ArchiveObject::new_single(metadata_id, MSG_PACKAGE_METADATA, vec![1, 0, 5], meta_msg);

        pkg.iwa_components.insert(
            "Index/Metadata.iwa".to_string(),
            ComponentSlot::Decoded {
                original_bytes: Vec::new(),
                objects: vec![meta_obj],
                dirty: true,
            },
        );

        pkg.raw_assets.insert(
            "Metadata/DocumentIdentifier".to_string(),
            b"50475832-454E-4749-8E30-303030303031".to_vec(),
        );

        Self::from_package(pkg)
    }

    pub(crate) fn ensure_tp_settings_id(&mut self) -> Result<ObjectId, ModelError> {
        let existing_sid = {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            let root = doc_objs
                .iter()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                .ok_or(ModelError::NotPagesDocument)?;
            let msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
            msg.get_bytes(7)
                .and_then(|b| decode_reference(b).ok())
                .filter(|sid| {
                    doc_objs
                        .iter()
                        .any(|o| o.id == *sid && o.primary_type() == Some(MSG_TP_SETTINGS))
                })
                .or_else(|| {
                    doc_objs
                        .iter()
                        .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
                        .map(|o| o.id)
                })
        };
        if let Some(sid) = existing_sid {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .decode_mut()?;
            if let Some(root) = doc_objs
                .iter_mut()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            {
                if let Some(rm) = root.primary_message_mut() {
                    if rm.get_bytes(7).is_none() {
                        rm.set_bytes(7, encode_reference(sid));
                    }
                }
            }
            return Ok(sid);
        }

        let new_sid = self.allocate_object_id()?;
        let mut sm = RawMessage::default();
        sm.set_bool(1, true);
        sm.set_bool(9, false);
        sm.set_bool(34, false);
        let s_obj = ArchiveObject::new_single(new_sid, MSG_TP_SETTINGS, vec![1, 0, 5], sm);
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        if let Some(root) = doc_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
        {
            if let Some(rm) = root.primary_message_mut() {
                rm.set_bytes(7, encode_reference(new_sid));
            }
        }
        doc_objs.push(s_obj);
        Ok(new_sid)
    }

    pub fn document_mode(&mut self) -> Result<DocumentMode, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        let sid_opt = msg.get_bytes(7).and_then(|b| decode_reference(b).ok());
        let has_body = sid_opt
            .and_then(|sid| {
                doc_objs
                    .iter()
                    .find(|o| o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .or_else(|| {
                doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .and_then(|so| so.primary_message())
            .and_then(|sm| sm.get_bool(1))
            .unwrap_or(true);
        Ok(DocumentMode::from_has_body_flag(has_body))
    }

    pub fn set_document_mode(&mut self, mode: DocumentMode) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = self.ensure_tp_settings_id()?;
        {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .decode_mut()?;
            for o in doc_objs.iter_mut() {
                if o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS) {
                    if let Some(sm) = o.primary_message_mut() {
                        sm.set_bool(1, mode.has_body_flow());
                    }
                }
            }
        }
        if mode == DocumentMode::PageLayout {
            let mut graph = self.linked_thread_graph()?;
            if graph.canvas_pages.is_empty() {
                let max_page = graph.max_referenced_page_index().unwrap_or(0);
                for idx in 0..=max_page {
                    graph
                        .canvas_pages
                        .push(CanvasPageSpec::standard(idx, ObjectId(4)));
                }
                self.set_linked_thread_graph(&graph)?;
            }
        }
        Ok(())
    }

    pub fn facing_pages_spec(&mut self) -> Result<FacingPagesSpec, ModelError> {
        let setup = self.page_setup()?;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let root_msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        let sid_opt = root_msg.get_bytes(7).and_then(|b| decode_reference(b).ok());
        if let Some(settings_msg) = sid_opt
            .and_then(|sid| {
                doc_objs
                    .iter()
                    .find(|o| o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .or_else(|| {
                doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .and_then(|so| so.primary_message())
        {
            return Ok(decode_facing_pages_fields(
                settings_msg,
                setup.left_margin_pt,
                setup.right_margin_pt,
            )?);
        }
        Ok(FacingPagesSpec {
            enabled: false,
            inner_margin_pt: setup.left_margin_pt,
            outer_margin_pt: setup.right_margin_pt,
            binding_gutter_pt: 0.0,
            creep_per_sheet_pt: 0.0,
            sheets_per_signature: 4,
            start_on_recto: true,
        })
    }

    /// Decodes canonical `TP.DocumentArchive` (`10000`) properties (`f21`, `f38`, `f39`, `f42`, `f43`, `f44`, `f47`, `f48`).
    #[doc(hidden)]
    pub fn tp_document_properties(
        &mut self,
        budget: &SecurityBudget,
    ) -> Result<TpDocumentProperties, ModelError> {
        budget.validate()?;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let root_msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        decode_tp_document_properties(root_msg, budget)
    }

    /// Decodes canonical `TP.SettingsArchive` (`10012`) settings (`f1`, `f2`, `f3`, `f9`, `f10`, `f18`, `f20`, `f21`, `f22`, `f33`, `f34`).
    #[doc(hidden)]
    pub fn tp_settings_properties(&mut self) -> Result<TpSettingsProperties, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let root_msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        let sid_opt = root_msg.get_bytes(7).and_then(|b| decode_reference(b).ok());
        if let Some(settings_msg) = sid_opt
            .and_then(|sid| {
                doc_objs
                    .iter()
                    .find(|o| o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .or_else(|| {
                doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_TP_SETTINGS))
            })
            .and_then(|so| so.primary_message())
        {
            return Ok(decode_tp_settings_properties(settings_msg)?);
        }
        Ok(TpSettingsProperties::default())
    }

    /// Decodes native `TP.PageTemplateArchive` (`10017`) master templates referenced by `10000.f48` or present in `Document.iwa`.
    #[doc(hidden)]
    pub fn page_templates(
        &mut self,
        budget: &SecurityBudget,
    ) -> Result<Vec<PageTemplateSummary>, ModelError> {
        budget.validate()?;
        let doc_props = self.tp_document_properties(budget)?;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let by_id: BTreeMap<ObjectId, &ArchiveObject> =
            doc_objs.iter().map(|o| (o.id, o)).collect();
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let mut total_drawables = 0usize;
        for tid in doc_props.page_template_ids {
            if !seen.insert(tid) {
                continue;
            }
            if let Some(obj) = by_id.get(&tid) {
                if let Some(tpl) = decode_page_template_object(obj, budget)? {
                    total_drawables = total_drawables.saturating_add(tpl.drawable_ids.len());
                    budget.check_object_graph_nodes(total_drawables)?;
                    out.push(tpl);
                }
            }
        }
        for obj in doc_objs {
            if obj.primary_type() != Some(MSG_PAGE_TEMPLATE) || !seen.insert(obj.id) {
                continue;
            }
            if let Some(tpl) = decode_page_template_object(obj, budget)? {
                total_drawables = total_drawables.saturating_add(tpl.drawable_ids.len());
                budget.check_object_graph_nodes(total_drawables)?;
                out.push(tpl);
            }
        }
        Ok(out)
    }

    /// Collects master drawable references from `10143.f3` header/footer fragments and `10017.f2` page templates, bounded by `SecurityBudget`.
    #[doc(hidden)]
    pub fn master_drawable_ids(
        &mut self,
        budget: &SecurityBudget,
    ) -> Result<Vec<ObjectId>, ModelError> {
        budget.validate()?;
        let templates = self.page_templates(budget)?;
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for tpl in templates {
            for did in tpl.drawable_ids {
                if seen.insert(did) {
                    budget.check_object_graph_nodes(out.len().saturating_add(1))?;
                    out.push(did);
                }
            }
        }
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        for obj in doc_objs
            .iter()
            .filter(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
        {
            for did in decode_header_footer_fragment_drawables(obj, budget)? {
                if seen.insert(did) {
                    budget.check_object_graph_nodes(out.len().saturating_add(1))?;
                    out.push(did);
                }
            }
        }
        Ok(out)
    }

    /// Discovers ordered stylesheet `.iwa` component keys via `Metadata.iwa` `ComponentInfo` and `TSS.StylesheetArchive.parent` (`f3`) chains.
    #[doc(hidden)]
    pub fn stylesheet_component_keys(&mut self) -> Result<Vec<String>, ModelError> {
        self.stylesheet_component_keys_with_budget(&SecurityBudget::strict_default())
    }

    /// Discovers ordered stylesheet `.iwa` component keys bounded by an explicit `SecurityBudget`.
    #[doc(hidden)]
    pub fn stylesheet_component_keys_with_budget(
        &mut self,
        budget: &SecurityBudget,
    ) -> Result<Vec<String>, ModelError> {
        budget.validate()?;
        let mut component_by_id: BTreeMap<ObjectId, String> = BTreeMap::new();
        let mut metadata_ss_keys: Vec<String> = Vec::new();
        let mut metadata_theme_keys: Vec<String> = Vec::new();

        let existing_keys: BTreeSet<String> = self.package.iwa_components.keys().cloned().collect();
        let resolve_locator = |loc: &str| -> Option<String> {
            let trimmed = loc.trim();
            if trimmed.is_empty()
                || trimmed.contains("..")
                || trimmed.starts_with('/')
                || trimmed.contains('\\')
            {
                return None;
            }
            let direct = if trimmed.starts_with("Index/") && trimmed.ends_with(".iwa") {
                trimmed.to_string()
            } else if trimmed.ends_with(".iwa") {
                format!("Index/{}", trimmed)
            } else {
                format!("Index/{}.iwa", trimmed)
            };
            if existing_keys.contains(&direct) {
                Some(direct)
            } else {
                None
            }
        };

        if let Some(meta_slot) = self.package.iwa_components.get_mut("Index/Metadata.iwa") {
            let meta_objs = meta_slot.ensure_decoded()?;
            for obj in meta_objs {
                if obj.primary_type() != Some(MSG_PACKAGE_METADATA) {
                    continue;
                }
                let Some(msg) = obj.primary_message() else {
                    continue;
                };
                let comp_infos = msg.get_all_bytes(3);
                budget.check_object_graph_nodes(comp_infos.len())?;
                for ci_b in comp_infos {
                    let Ok(ci) = RawMessage::decode(ci_b) else {
                        continue;
                    };
                    let cid = ObjectId(ci.get_varint(1).unwrap_or(0));
                    let pref = ci.get_str(2).ok().flatten().unwrap_or("");
                    let loc = ci.get_str(3).ok().flatten().unwrap_or("");
                    let resolved = resolve_locator(loc).or_else(|| resolve_locator(pref));
                    if let Some(key) = resolved {
                        if cid.0 != 0 {
                            component_by_id.insert(cid, key.clone());
                        }
                        if pref.starts_with("DocumentStylesheet")
                            || loc.starts_with("DocumentStylesheet")
                        {
                            if !metadata_ss_keys.contains(&key) {
                                metadata_ss_keys.push(key);
                            }
                        } else if (pref.starts_with("Theme") || loc.starts_with("Theme"))
                            && !metadata_theme_keys.contains(&key)
                        {
                            metadata_theme_keys.push(key);
                        }
                    }
                }
            }
        }

        let mut candidate_keys: Vec<String> = Vec::new();
        let push_unique = |dst: &mut Vec<String>, key: String| {
            if !dst.contains(&key) {
                dst.push(key);
            }
        };
        if let Some(primary) = component_by_id.get(&self.stylesheet_id).cloned() {
            push_unique(&mut candidate_keys, primary);
        }
        for k in &metadata_ss_keys {
            push_unique(&mut candidate_keys, k.clone());
        }
        if existing_keys.contains("Index/DocumentStylesheet.iwa") {
            push_unique(
                &mut candidate_keys,
                "Index/DocumentStylesheet.iwa".to_string(),
            );
        }
        for k in &existing_keys {
            if k.starts_with("Index/DocumentStylesheet-") && k.ends_with(".iwa") {
                push_unique(&mut candidate_keys, k.clone());
            }
        }
        for k in &metadata_theme_keys {
            push_unique(&mut candidate_keys, k.clone());
        }
        for k in &existing_keys {
            if (k == "Index/Theme.iwa" || k.starts_with("Index/Theme-")) && k.ends_with(".iwa") {
                push_unique(&mut candidate_keys, k.clone());
            }
        }

        let mut ordered: Vec<String> = Vec::new();
        let mut visited_ss: BTreeSet<ObjectId> = BTreeSet::new();
        let mut cur_ss = if self.stylesheet_id.0 != 0 {
            Some(self.stylesheet_id)
        } else {
            None
        };
        let mut hops = 0usize;

        while let Some(ss_id) = cur_ss {
            if !visited_ss.insert(ss_id) {
                return Err(ModelError::CyclicStyleInheritance(ss_id));
            }
            let mut found_key: Option<String> = component_by_id.get(&ss_id).cloned();
            let mut parent_ss: Option<ObjectId> = None;

            if let Some(ref k) = found_key {
                if let Some(slot) = self.package.iwa_components.get_mut(k) {
                    let objs = slot.ensure_decoded()?;
                    if let Some(ss_obj) = objs
                        .iter()
                        .find(|o| o.id == ss_id && o.primary_type() == Some(MSG_STYLESHEET))
                    {
                        parent_ss = ss_obj
                            .primary_message()
                            .and_then(|m| m.get_bytes(3))
                            .and_then(|b| decode_reference(b).ok());
                    }
                }
            } else {
                for k in &candidate_keys {
                    if let Some(slot) = self.package.iwa_components.get_mut(k) {
                        let objs = slot.ensure_decoded()?;
                        if let Some(ss_obj) = objs
                            .iter()
                            .find(|o| o.id == ss_id && o.primary_type() == Some(MSG_STYLESHEET))
                        {
                            found_key = Some(k.clone());
                            parent_ss = ss_obj
                                .primary_message()
                                .and_then(|m| m.get_bytes(3))
                                .and_then(|b| decode_reference(b).ok());
                            break;
                        }
                    }
                }
            }

            if let Some(k) = found_key {
                if !ordered.contains(&k) {
                    ordered.push(k);
                }
            }
            if let Some(pid) = parent_ss {
                if visited_ss.contains(&pid) {
                    return Err(ModelError::CyclicStyleInheritance(pid));
                }
                hops += 1;
                budget.check_idref_hops(hops)?;
                cur_ss = Some(pid);
            } else {
                break;
            }
        }

        for k in candidate_keys {
            if !ordered.contains(&k) {
                ordered.push(k);
            }
        }
        Ok(ordered)
    }

    pub(crate) fn primary_stylesheet_component_key(&mut self) -> Result<String, ModelError> {
        let keys = self.stylesheet_component_keys()?;
        keys.into_iter().next().ok_or(ModelError::MissingStylesheet)
    }

    pub(crate) fn style_scan_component_keys(&mut self) -> Result<Vec<String>, ModelError> {
        let mut keys = self.stylesheet_component_keys()?;
        if self
            .package
            .iwa_components
            .contains_key("Index/Document.iwa")
            && !keys.iter().any(|k| k == "Index/Document.iwa")
        {
            keys.push("Index/Document.iwa".to_string());
        }
        Ok(keys)
    }

    pub fn set_facing_pages_spec(&mut self, spec: &FacingPagesSpec) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = self.ensure_tp_settings_id()?;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        for o in doc_objs.iter_mut() {
            if o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS) {
                if let Some(sm) = o.primary_message_mut() {
                    encode_facing_pages_fields(sm, spec);
                }
            }
        }
        Ok(())
    }

    pub fn section_masters(&mut self) -> Result<BTreeMap<ObjectId, SectionMasterSet>, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut out = BTreeMap::new();
        for obj in doc_objs {
            if let Some(m) = decode_section_master_object(obj)? {
                out.insert(m.section_id, m);
            }
        }
        Ok(out)
    }

    pub fn resolved_section_masters(&mut self) -> Result<Vec<SectionMasterSet>, ModelError> {
        let setup = self.page_setup()?;
        let sections = self.sections()?;
        let mut explicit = self.section_masters()?;
        let styles = self.paragraph_styles().unwrap_or_default();
        let style_by_id: BTreeMap<ObjectId, ParagraphStyleSummary> =
            styles.into_iter().map(|s| (s.id, s)).collect();
        let char_style_by_id = self.character_styles().unwrap_or_default();
        if let Some(slot) = self.package.iwa_components.get_mut("Index/Document.iwa") {
            let doc_objs = slot.ensure_decoded()?;
            let doc_obj_map: BTreeMap<ObjectId, &ArchiveObject> =
                doc_objs.iter().map(|o| (o.id, o)).collect();
            let read_hf_slot = |sid: ObjectId| -> (
                HeaderFooterSlotSpec,
                Option<(f32, RgbaColor)>,
                Option<TextAlignment>,
            ) {
                let mut slot_spec = HeaderFooterSlotSpec::default();
                let mut rule_spec: Option<(f32, RgbaColor)> = None;
                let mut para_align = None;
                let Some(&sobj) = doc_obj_map
                    .get(&sid)
                    .filter(|o| o.primary_type() == Some(MSG_STORAGE))
                else {
                    return (slot_spec, None, None);
                };
                let Some(m) = sobj.primary_message() else {
                    return (slot_spec, None, None);
                };
                let mut raw = String::new();
                for ch in m.get_all_bytes(3) {
                    if let Ok(part) = std::str::from_utf8(ch) {
                        raw.push_str(part);
                    }
                }
                let att_runs = m
                    .get_bytes(9)
                    .and_then(|b| decode_object_attribute_table(b).ok())
                    .unwrap_or_default();
                let mut out = String::with_capacity(raw.len() + 8);
                let mut u16_pos = 0u32;
                for ch in raw.chars() {
                    if ch == OBJECT_REPLACEMENT_CHAR {
                        let ph = att_runs
                            .iter()
                            .find(|r| r.utf16_index == u16_pos)
                            .and_then(|r| r.style_id)
                            .and_then(|aid| {
                                doc_obj_map.get(&aid).copied().filter(|o| {
                                    matches!(o.primary_type(), Some(MSG_NUMBER_ATTACHMENT | 2043))
                                })
                            })
                            .and_then(|o| {
                                let nm = o.primary_message()?;
                                let ntype = if o.primary_type() == Some(2043) {
                                    nm.get_bytes(1)
                                        .and_then(|b| RawMessage::decode(b).ok())
                                        .and_then(|sm| sm.get_varint(2))
                                        .unwrap_or(0)
                                } else {
                                    nm.get_varint(2).unwrap_or(0)
                                };
                                Some(match ntype {
                                    1 | 2 => "{pages}",
                                    _ => "{page}",
                                })
                            });
                        if let Some(tok) = ph {
                            out.push_str(tok);
                        }
                    } else {
                        out.push(ch);
                    }
                    u16_pos += ch.len_utf16() as u32;
                }
                slot_spec.template = out.trim().to_string();
                if let Some(pruns) = m
                    .get_bytes(5)
                    .and_then(|b| decode_object_attribute_table(b).ok())
                {
                    if let Some(st) = pruns
                        .first()
                        .and_then(|r| r.style_id)
                        .and_then(|psid| style_by_id.get(&psid))
                    {
                        if st.font_size_pt > 4.0 && st.font_size_pt < 36.0 {
                            slot_spec.font_size_pt = st.font_size_pt;
                        }
                        if !st.font_family.is_empty() {
                            slot_spec.font_family = st.font_family.clone();
                        }
                        slot_spec.bold = st.bold_heading;
                        slot_spec.italic = st.italic;
                        if let Some(col) = st.text_color {
                            slot_spec.color = col;
                        }
                        if st.border_sides != 0 && st.border_width_pt > 0.05 {
                            let col = st.border_color.unwrap_or(RgbaColor {
                                r: 203,
                                g: 213,
                                b: 225,
                                a: 255,
                            });
                            rule_spec = Some((st.border_width_pt.clamp(0.4, 3.0), col));
                        }
                        para_align = Some(st.alignment);
                    }
                }
                if let Some(cruns) = m
                    .get_bytes(8)
                    .and_then(|b| decode_object_attribute_table(b).ok())
                {
                    if let Some(cs) = cruns
                        .iter()
                        .filter_map(|r| r.style_id.and_then(|id| char_style_by_id.get(&id)))
                        .find(|c| {
                            c.font_size_pt.is_some()
                                || c.font_family.is_some()
                                || c.color.is_some()
                                || c.bold_explicit.is_some()
                                || c.italic_explicit.is_some()
                                || c.italic
                        })
                    {
                        if let Some(sz) = cs.font_size_pt {
                            if sz.is_finite() && sz > 4.0 && sz < 36.0 {
                                slot_spec.font_size_pt = sz;
                            }
                        }
                        if let Some(ref fam) = cs.font_family {
                            if !fam.is_empty() {
                                slot_spec.font_family = fam.clone();
                            }
                        }
                        if let Some(b) = cs.bold_explicit {
                            slot_spec.bold = b;
                        } else if cs.bold {
                            slot_spec.bold = true;
                        }
                        if let Some(it) = cs.italic_explicit {
                            slot_spec.italic = it;
                        } else if cs.italic {
                            slot_spec.italic = true;
                        }
                        if let Some(col) = cs.color {
                            slot_spec.color = col;
                        }
                    }
                }
                (slot_spec, rule_spec, para_align)
            };
            let read_frag_triads = |fid: ObjectId| -> (HeaderFooterTriad, HeaderFooterTriad) {
                let mut hdr = HeaderFooterTriad::default();
                let mut ftr = HeaderFooterTriad::default();
                let Some(&fobj) = doc_obj_map
                    .get(&fid)
                    .filter(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
                else {
                    return (hdr, ftr);
                };
                let Some(fm) = fobj.primary_message() else {
                    return (hdr, ftr);
                };
                let mut hdr_center_align = None;
                let mut ftr_center_align = None;
                for (i, rb) in fm.get_all_bytes(1).into_iter().take(3).enumerate() {
                    if let Ok(sid) = decode_reference(rb) {
                        let (sp, r_opt, al) = read_hf_slot(sid);
                        if let Some((w, col)) = r_opt {
                            hdr.rule_thickness_pt = w;
                            hdr.rule_color = col;
                        }
                        match i {
                            0 => hdr.left = sp,
                            1 => {
                                hdr.center = sp;
                                hdr_center_align = al;
                            }
                            _ => hdr.right = sp,
                        }
                    }
                }
                if hdr.left.template.is_empty()
                    && hdr.right.template.is_empty()
                    && !hdr.center.template.is_empty()
                {
                    if hdr_center_align == Some(TextAlignment::Right) {
                        hdr.right = std::mem::take(&mut hdr.center);
                    } else if hdr_center_align == Some(TextAlignment::Left) {
                        hdr.left = std::mem::take(&mut hdr.center);
                    }
                }
                for (i, rb) in fm.get_all_bytes(2).into_iter().take(3).enumerate() {
                    if let Ok(sid) = decode_reference(rb) {
                        let (sp, r_opt, al) = read_hf_slot(sid);
                        if let Some((w, col)) = r_opt {
                            ftr.rule_thickness_pt = w;
                            ftr.rule_color = col;
                        }
                        match i {
                            0 => ftr.left = sp,
                            1 => {
                                ftr.center = sp;
                                ftr_center_align = al;
                            }
                            _ => ftr.right = sp,
                        }
                    }
                }
                if ftr.left.template.is_empty()
                    && ftr.right.template.is_empty()
                    && !ftr.center.template.is_empty()
                {
                    if ftr_center_align == Some(TextAlignment::Right) {
                        ftr.right = std::mem::take(&mut ftr.center);
                    } else if ftr_center_align == Some(TextAlignment::Left) {
                        ftr.left = std::mem::take(&mut ftr.center);
                    }
                }
                (hdr, ftr)
            };
            for sec_obj in doc_objs
                .iter()
                .filter(|o| o.primary_type() == Some(MSG_SECTION))
            {
                if explicit.contains_key(&sec_obj.id) {
                    continue;
                }
                let Some(sm) = sec_obj.primary_message() else {
                    continue;
                };
                let match_prev = sm.get_bool(17).unwrap_or(false);
                let diff_first = sm.get_bool(18).unwrap_or(false);
                let diff_even_odd = sm.get_bool(19).unwrap_or(false);
                let hide_first = decode_section_first_page_hides_header_footer(sec_obj);
                let numbering_fields = decode_section_numbering_fields(sec_obj);
                let start_mode = match numbering_fields {
                    Some((1, start)) => PageNumberStartMode::RestartAt(start),
                    _ => PageNumberStartMode::ContinueFromPrevious,
                };
                let bg_fill = decode_section_background_color(sec_obj);
                let f_first = sm.get_bytes(23).and_then(|b| decode_reference(b).ok());
                let f_even = sm.get_bytes(24).and_then(|b| decode_reference(b).ok());
                let f_odd = sm.get_bytes(25).and_then(|b| decode_reference(b).ok());
                let has_section_overrides = hide_first
                    || matches!(start_mode, PageNumberStartMode::RestartAt(_))
                    || bg_fill.is_some();
                if f_first.is_none()
                    && f_even.is_none()
                    && f_odd.is_none()
                    && !has_section_overrides
                {
                    continue;
                }
                let mut master = SectionMasterSet {
                    section_id: sec_obj.id,
                    hide_on_first_page: hide_first,
                    different_left_right: diff_even_odd,
                    match_previous_section: match_prev,
                    numbering: SectionPageNumbering {
                        start_mode,
                        ..SectionPageNumbering::default()
                    },
                    background: MasterBackgroundWatermark {
                        fill_top_rgba: bg_fill,
                        ..MasterBackgroundWatermark::default()
                    },
                    ..SectionMasterSet::default()
                };
                if let Some(fid) = f_odd {
                    let (h, f) = read_frag_triads(fid);
                    master.odd_recto_header = h;
                    master.odd_recto_footer = f;
                }
                if diff_even_odd {
                    if let Some(fid) = f_even {
                        let (h, f) = read_frag_triads(fid);
                        master.even_verso_header = h;
                        master.even_verso_footer = f;
                    }
                }
                if diff_first {
                    if let Some(fid) = f_first {
                        let (h, f) = read_frag_triads(fid);
                        master.first_page_header = h;
                        master.first_page_footer = f;
                    }
                } else if master.odd_recto_header.is_empty() && master.odd_recto_footer.is_empty() {
                    if let Some(fid) = f_first.or(f_even) {
                        let (h, f) = read_frag_triads(fid);
                        master.odd_recto_header = h;
                        master.odd_recto_footer = f;
                    }
                }
                if !master.odd_recto_header.is_empty()
                    || !master.odd_recto_footer.is_empty()
                    || !master.first_page_header.is_empty()
                    || !master.first_page_footer.is_empty()
                    || !master.even_verso_header.is_empty()
                    || !master.even_verso_footer.is_empty()
                    || has_section_overrides
                {
                    explicit.insert(sec_obj.id, master);
                }
            }
        }
        let sec_ids: Vec<ObjectId> = sections.iter().map(|s| s.section_id).collect();
        Ok(resolve_section_master_chain(
            &sec_ids,
            &explicit,
            &setup.header_text,
            &setup.footer_text,
        ))
    }

    pub fn upsert_section_master(
        &mut self,
        master: &SectionMasterSet,
    ) -> Result<ObjectId, ModelError> {
        let mut copy = master.clone();
        if copy.master_id.0 == 0 {
            copy.master_id = self.allocate_object_id()?;
        }
        let existing_id = {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            doc_objs
                .iter()
                .filter_map(|o| decode_section_master_object(o).ok().flatten())
                .find(|m| m.section_id == copy.section_id)
                .map(|m| m.master_id)
        };
        if let Some(eid) = existing_id {
            copy.master_id = eid;
        }
        let mid = copy.master_id;
        let obj = encode_section_master_object(&copy);
        self.upsert_document_objects(vec![obj])?;
        Ok(mid)
    }

    pub fn linked_thread_graph(&mut self) -> Result<LinkedTextThreadGraph, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        for obj in doc_objs {
            if let Some(g) = decode_linked_thread_graph_object(obj)? {
                return Ok(g);
            }
        }
        Ok(LinkedTextThreadGraph::new(ObjectId(0)))
    }

    pub fn set_linked_thread_graph(
        &mut self,
        graph: &LinkedTextThreadGraph,
    ) -> Result<ObjectId, ModelError> {
        let mut copy = graph.clone();
        if copy.archive_id.0 == 0 {
            let existing = {
                let doc_objs = self
                    .package
                    .iwa_components
                    .get_mut("Index/Document.iwa")
                    .ok_or(ModelError::NotPagesDocument)?
                    .ensure_decoded()?;
                doc_objs
                    .iter()
                    .find(|o| o.primary_type() == Some(MSG_LINKED_THREAD_ARCHIVE))
                    .map(|o| o.id)
            };
            copy.archive_id = match existing {
                Some(id) => id,
                None => self.allocate_object_id()?,
            };
        }
        let aid = copy.archive_id;
        let obj = encode_linked_thread_graph_object(&copy);
        self.upsert_document_objects(vec![obj])?;
        Ok(aid)
    }

    pub fn toc_definitions(&mut self) -> Result<Vec<TocDefinition>, ModelError> {
        let snap = self.read_body_snapshot().ok();
        let mut out = Vec::new();
        let mut native_toc_refs: Vec<(ObjectId, Option<ObjectId>, u32)> = Vec::new();
        {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            let mut toc_anchor_by_info: BTreeMap<ObjectId, u32> = BTreeMap::new();
            if let Some(ref s) = snap {
                let mut by_id: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
                for o in doc_objs.iter() {
                    by_id.insert(o.id, o);
                }
                for run in &s.attachment_runs {
                    let Some(att_id) = run.style_id else {
                        continue;
                    };
                    let Some(att_obj) = by_id.get(&att_id) else {
                        continue;
                    };
                    if matches!(
                        att_obj.primary_type(),
                        Some(MSG_TOC_ENTRY | MSG_DRAWABLE_ATTACHMENT)
                    ) {
                        if let Some(am) = att_obj.primary_message() {
                            let target = am.get_bytes(1).and_then(|b| {
                                RawMessage::decode(b)
                                    .ok()
                                    .and_then(|sub| sub.get_bytes(1).map(|x| x.to_vec()))
                                    .and_then(|rb| decode_reference(&rb).ok())
                                    .or_else(|| decode_reference(b).ok())
                            });
                            if let Some(tid) = target {
                                toc_anchor_by_info.insert(tid, run.utf16_index);
                            }
                        }
                    }
                }
            }
            for obj in doc_objs {
                if obj.primary_type() == Some(MSG_TOC_INFO) {
                    let native_settings_ref = obj.primary_message().and_then(|m| {
                        let f1_is_shape = m
                            .get_bytes(1)
                            .and_then(|b| RawMessage::decode(b).ok())
                            .is_some_and(|sub| sub.get_bytes(1).is_some());
                        if f1_is_shape {
                            m.get_bytes(2).and_then(|b| decode_reference(b).ok())
                        } else {
                            None
                        }
                    });
                    if native_settings_ref.is_some() {
                        let anchor = toc_anchor_by_info.get(&obj.id).copied().unwrap_or(0);
                        native_toc_refs.push((obj.id, native_settings_ref, anchor));
                        continue;
                    }
                }
                if let Some(t) = decode_toc_definition_object(obj)? {
                    out.push(t);
                } else if obj.primary_type() == Some(2050) {
                    let settings_ref = obj.primary_message().and_then(|m| {
                        m.get_bytes(2)
                            .or_else(|| m.get_bytes(1))
                            .and_then(|b| decode_reference(b).ok())
                    });
                    let anchor = toc_anchor_by_info.get(&obj.id).copied().unwrap_or(0);
                    native_toc_refs.push((obj.id, settings_ref, anchor));
                }
            }
        }
        if out.is_empty() && !native_toc_refs.is_empty() {
            let native_settings = self.native_toc_settings()?;
            let entry_styles = self.native_toc_entry_styles()?;
            let para_styles = self.paragraph_styles()?;
            for (toc_oid, settings_ref, anchor_u16) in native_toc_refs {
                let matched = settings_ref
                    .and_then(|sid| native_settings.iter().find(|ns| ns.id == sid))
                    .or_else(|| native_settings.first());
                if let Some(ns) = matched {
                    let mut def =
                        build_toc_definition_from_native_2051(ns, &entry_styles, &para_styles);
                    def.toc_id = toc_oid;
                    def.anchor_utf16 = anchor_u16;
                    if anchor_u16 > 0 {
                        def.title.clear();
                    }
                    out.push(def);
                }
            }
        }
        out.sort_by_key(|t| (t.anchor_utf16, t.toc_id.0));
        Ok(out)
    }

    /// Decodes native `2051` (`TSWP.TOCSettingsArchive`) objects across document and stylesheet components.
    #[doc(hidden)]
    pub fn native_toc_settings(&mut self) -> Result<Vec<NativeTocSettings>, ModelError> {
        let mut out = Vec::new();
        let mut comps = Vec::new();
        if self
            .package
            .iwa_components
            .contains_key("Index/Document.iwa")
        {
            comps.push("Index/Document.iwa".to_string());
        }
        for k in self.stylesheet_component_keys()? {
            if !comps.contains(&k) {
                comps.push(k);
            }
        }
        for comp in comps {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                for obj in slot.ensure_decoded()? {
                    if let Some(ns) = decode_toc_settings_2051(obj)? {
                        if !out.iter().any(|x: &NativeTocSettings| x.id == ns.id) {
                            out.push(ns);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Decodes native `2026` (`TSWP.TOCEntryStyleArchive`) objects with parent inheritance resolved.
    #[doc(hidden)]
    pub fn native_toc_entry_styles(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, NativeTocEntryStyle>, ModelError> {
        for comp in self.style_scan_component_keys()? {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let all_objs = self.decoded_object_map();
        let mut out = BTreeMap::new();
        for (&oid, &obj) in &all_objs {
            if let Some(es) = decode_toc_entry_style_2026(obj, &all_objs)? {
                out.insert(oid, es);
            }
        }
        Ok(out)
    }

    fn classify_toc_heading_level(ps: &ParagraphStyleSummary) -> Option<u8> {
        let name_l = ps.name.to_ascii_lowercase();
        let id_l = ps.identifier.to_ascii_lowercase();
        if id_l.contains("heading 1") || id_l.ends_with("heading1") || name_l == "머리말" {
            Some(1u8)
        } else if id_l.contains("heading 2") || id_l.ends_with("heading2") || name_l == "머리말 2"
        {
            Some(2u8)
        } else if id_l.contains("heading 3") || id_l.ends_with("heading3") || name_l == "머리말 3"
        {
            Some(3u8)
        } else if id_l.contains("heading 4") || id_l.ends_with("heading4") {
            Some(4u8)
        } else {
            None
        }
    }

    /// Maps each TOC level (`heading_level`) to native `(font_family, right_tab_stop_pt)` overrides.
    #[doc(hidden)]
    #[allow(clippy::type_complexity)]
    pub fn native_toc_level_overrides(
        &mut self,
    ) -> Result<BTreeMap<u8, (Option<String>, Option<f32>)>, ModelError> {
        let native_settings = self.native_toc_settings()?;
        let entry_styles = self.native_toc_entry_styles()?;
        let para_styles = self.paragraph_styles()?;
        let para_by_id: BTreeMap<ObjectId, &ParagraphStyleSummary> =
            para_styles.iter().map(|s| (s.id, s)).collect();
        let mut out = BTreeMap::new();
        for ns in &native_settings {
            for (idx, ent) in ns.entries.iter().enumerate() {
                if !ent.show_in_toc {
                    continue;
                }
                let lvl = para_by_id
                    .get(&ent.paragraph_style_id)
                    .and_then(|ps| Self::classify_toc_heading_level(ps))
                    .unwrap_or(idx.saturating_add(1).clamp(1, 6) as u8);
                if let Some(es) = ent.entry_style_id.and_then(|eid| entry_styles.get(&eid)) {
                    out.entry(lvl)
                        .or_insert_with(|| (es.font_family.clone(), es.right_tab_stop_pt));
                }
            }
        }
        Ok(out)
    }

    /// Maps each TOC level (`heading_level`) to native page-number `(bold, italic, color)` overrides.
    #[doc(hidden)]
    #[allow(clippy::type_complexity)]
    pub fn native_toc_page_number_styles(
        &mut self,
    ) -> Result<BTreeMap<u8, (Option<bool>, Option<bool>, Option<RgbaColor>)>, ModelError> {
        let native_settings = self.native_toc_settings()?;
        let entry_styles = self.native_toc_entry_styles()?;
        let para_styles = self.paragraph_styles()?;
        let para_by_id: BTreeMap<ObjectId, &ParagraphStyleSummary> =
            para_styles.iter().map(|s| (s.id, s)).collect();
        let mut out = BTreeMap::new();
        for ns in &native_settings {
            for (idx, ent) in ns.entries.iter().enumerate() {
                if !ent.show_in_toc {
                    continue;
                }
                let lvl = para_by_id
                    .get(&ent.paragraph_style_id)
                    .and_then(|ps| Self::classify_toc_heading_level(ps))
                    .unwrap_or(idx.saturating_add(1).clamp(1, 6) as u8);
                if let Some(es) = ent.entry_style_id.and_then(|eid| entry_styles.get(&eid)) {
                    if es.page_number_bold.is_some()
                        || es.page_number_italic.is_some()
                        || es.page_number_color.is_some()
                    {
                        out.entry(lvl).or_insert((
                            es.page_number_bold,
                            es.page_number_italic,
                            es.page_number_color,
                        ));
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn upsert_toc_definition(&mut self, toc: &TocDefinition) -> Result<ObjectId, ModelError> {
        let mut copy = toc.clone();
        if copy.toc_id.0 == 0 {
            copy.toc_id = self.allocate_object_id()?;
        }
        let tid = copy.toc_id;
        let obj = encode_toc_definition_object(&copy);
        self.upsert_document_objects(vec![obj])?;
        Ok(tid)
    }

    pub fn harvest_toc_headings(&mut self) -> Result<Vec<TocCandidateHeading>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let styles = self.paragraph_styles()?;
        let sections = self.sections()?;
        let sec_starts: Vec<u32> = sections.iter().map(|s| s.utf16_start).collect();
        let graph = self.linked_thread_graph()?;
        let graph_opt = if graph.is_empty() { None } else { Some(&graph) };
        Ok(harvest_toc_candidates(
            &snap,
            &styles,
            &sec_starts,
            graph_opt,
            true,
        ))
    }

    pub fn footnote_layout_policy(&mut self) -> Result<FootnoteLayoutPolicy, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        for obj in doc_objs.iter() {
            if obj.primary_type() == Some(MSG_ENDNOTE_CONFIG_LEGACY) {
                if let Some(p) = decode_footnote_policy_object(obj)? {
                    return Ok(p);
                }
            }
        }
        for obj in doc_objs.iter() {
            if obj.primary_type() == Some(MSG_ENDNOTE_CONFIG) {
                if let Some(p) = decode_footnote_policy_object(obj)? {
                    return Ok(p);
                }
            }
        }
        Ok(FootnoteLayoutPolicy::default())
    }

    pub fn set_footnote_layout_policy(
        &mut self,
        policy: &FootnoteLayoutPolicy,
    ) -> Result<ObjectId, ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = self.ensure_tp_settings_id()?;
        let _ = encode_footnote_policy_object;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        for o in doc_objs.iter_mut() {
            if o.id == sid && o.primary_type() == Some(MSG_TP_SETTINGS) {
                if let Some(sm) = o.primary_message_mut() {
                    write_footnote_policy_into_settings_msg(sm, policy);
                }
            }
        }
        Ok(sid)
    }

    pub fn paragraph_break_policies(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, ParagraphBreakPolicy>, ModelError> {
        let mut raw_keep: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_wo: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_wmin: BTreeMap<ObjectId, Option<u8>> = BTreeMap::new();
        let mut raw_omin: BTreeMap<ObjectId, Option<u8>> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut ids: Vec<ObjectId> = Vec::new();
        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            let Some(slot) = self.package.iwa_components.get_mut(&comp) else {
                continue;
            };
            for obj in slot.ensure_decoded()? {
                if obj.primary_type() != Some(MSG_PARA_STYLE) {
                    continue;
                }
                if raw_keep.contains_key(&obj.id) {
                    continue;
                }
                let Some(msg) = obj.primary_message() else {
                    continue;
                };
                if let Some(sup_b) = msg.get_bytes(1) {
                    if let Ok(sup) = RawMessage::decode(sup_b) {
                        if let Some(pid) = sup.get_bytes(3).and_then(|b| decode_reference(b).ok()) {
                            parents.insert(obj.id, pid);
                        }
                    }
                }
                let props_msg = match msg.get_bytes(12) {
                    Some(b) => RawMessage::decode(b)?,
                    None => RawMessage::default(),
                };
                ids.push(obj.id);
                raw_keep.insert(obj.id, props_msg.get_varint(9).map(|v| v != 0));
                raw_wo.insert(obj.id, props_msg.get_varint(26).map(|v| v != 0));
                raw_wmin.insert(
                    obj.id,
                    props_msg.get_varint(81).map(|v| (v as u8).clamp(1, 8)),
                );
                raw_omin.insert(
                    obj.id,
                    props_msg.get_varint(82).map(|v| (v as u8).clamp(1, 8)),
                );
            }
        }
        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for id in ids {
            let mut keep = raw_keep.get(&id).copied().flatten();
            let mut wo = raw_wo.get(&id).copied().flatten();
            let mut wmin = raw_wmin.get(&id).copied().flatten();
            let mut omin = raw_omin.get(&id).copied().flatten();
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            while let Some(pid) = cur {
                if pid == id || hops >= max_hops {
                    break;
                }
                if keep.is_none() {
                    keep = raw_keep.get(&pid).copied().flatten();
                }
                if wo.is_none() {
                    wo = raw_wo.get(&pid).copied().flatten();
                }
                if wmin.is_none() {
                    wmin = raw_wmin.get(&pid).copied().flatten();
                }
                if omin.is_none() {
                    omin = raw_omin.get(&pid).copied().flatten();
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            let widow_orphan_control = wo.unwrap_or(true);
            out.insert(
                id,
                ParagraphBreakPolicy {
                    keep_lines_together: keep.unwrap_or(false),
                    widow_orphan_control,
                    widow_min_lines: if widow_orphan_control {
                        wmin.unwrap_or(2)
                    } else {
                        1
                    },
                    orphan_min_lines: if widow_orphan_control {
                        omin.unwrap_or(2)
                    } else {
                        1
                    },
                },
            );
        }
        Ok(out)
    }

    pub fn set_paragraph_break_policy(
        &mut self,
        style_id: ObjectId,
        policy: ParagraphBreakPolicy,
    ) -> Result<bool, ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            let Some(slot) = self.package.iwa_components.get_mut(&comp) else {
                continue;
            };
            let objs = slot.decode_mut()?;
            if let Some(obj) = objs
                .iter_mut()
                .find(|o| o.id == style_id && o.primary_type() == Some(MSG_PARA_STYLE))
            {
                if let Some(msg) = obj.primary_message_mut() {
                    let mut props_msg = match msg.get_bytes(12) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    props_msg.set_bool(9, policy.keep_lines_together);
                    props_msg.set_bool(26, policy.widow_orphan_control);
                    props_msg.set_varint(81, policy.widow_min_lines.max(1) as u64);
                    props_msg.set_varint(82, policy.orphan_min_lines.max(1) as u64);
                    msg.set_bytes(12, props_msg.encode());
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn to_markdown(&mut self) -> Result<String, ModelError> {
        render_document_markdown(self)
    }

    pub(crate) fn ensure_component_for_object(&mut self, id: ObjectId) -> Result<(), ModelError> {
        if self.decoded_object_map().contains_key(&id) {
            return Ok(());
        }
        let tile_prefix = format!("Index/Tables/Tile-{}", id.0);
        let dl_prefix = format!("Index/Tables/DataList-{}", id.0);
        let matching_keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| {
                k.starts_with(&tile_prefix)
                    || k.starts_with(&dl_prefix)
                    || k.ends_with(&format!("-{}.iwa", id.0))
            })
            .cloned()
            .collect();
        for key in matching_keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                let _ = slot.ensure_decoded()?;
            }
        }
        if !self.decoded_object_map().contains_key(&id) {
            let table_keys: Vec<String> = self
                .package
                .iwa_components
                .keys()
                .filter(|k| k.starts_with("Index/Tables/"))
                .cloned()
                .collect();
            for key in table_keys {
                if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                    if !slot.is_decoded() {
                        let _ = slot.ensure_decoded()?;
                        if self.decoded_object_map().contains_key(&id) {
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn ensure_calculation_engine_decoded(&mut self) -> Result<(), ModelError> {
        let keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| k.starts_with("Index/CalculationEngine"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                let _ = slot.ensure_decoded()?;
            }
        }
        Ok(())
    }

    pub(crate) fn refresh_object_index_cache(&self) {
        let total_decoded_objs: usize = self
            .package
            .iwa_components
            .values()
            .map(|slot| match slot {
                ComponentSlot::Decoded { objects, .. } => objects.len(),
                ComponentSlot::Clean(_) => 0,
                _ => 0,
            })
            .sum();
        if let Ok(guard) = self.object_index_cache.read() {
            if guard.0 == self.meta_generation && guard.1 == total_decoded_objs {
                return;
            }
        }
        let mut loc_map = BTreeMap::new();
        for (comp_key, slot) in &self.package.iwa_components {
            if let ComponentSlot::Decoded { objects, .. } = slot {
                for (idx, o) in objects.iter().enumerate() {
                    loc_map.insert(o.id, (comp_key.clone(), idx));
                }
            }
        }
        if let Ok(mut wguard) = self.object_index_cache.write() {
            *wguard = (self.meta_generation, total_decoded_objs, loc_map);
        }
    }

    pub fn find_decoded_object(&self, id: ObjectId) -> Option<&ArchiveObject> {
        self.refresh_object_index_cache();
        if let Ok(guard) = self.object_index_cache.read() {
            if let Some((comp_key, idx)) = guard.2.get(&id) {
                if let Some(ComponentSlot::Decoded { objects, .. }) =
                    self.package.iwa_components.get(comp_key)
                {
                    if let Some(obj) = objects.get(*idx) {
                        if obj.id == id {
                            return Some(obj);
                        }
                    }
                }
            }
        }
        None
    }

    pub(crate) fn decoded_object_map(&self) -> BTreeMap<ObjectId, &ArchiveObject> {
        self.refresh_object_index_cache();
        let mut map = BTreeMap::new();
        if let Ok(guard) = self.object_index_cache.read() {
            for (&oid, (comp_key, idx)) in &guard.2 {
                if let Some(ComponentSlot::Decoded { objects, .. }) =
                    self.package.iwa_components.get(comp_key)
                {
                    if let Some(obj) = objects.get(*idx) {
                        map.insert(oid, obj);
                    }
                }
            }
            if !map.is_empty() {
                return map;
            }
        }
        for slot in self.package.iwa_components.values() {
            if let ComponentSlot::Decoded { objects, .. } = slot {
                for o in objects {
                    map.insert(o.id, o);
                }
            }
        }
        map
    }

    pub fn page_setup(&mut self) -> Result<PageSetup, ModelError> {
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let root = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .ok_or(ModelError::NotPagesDocument)?;
        let msg = root.primary_message().ok_or(ModelError::NotPagesDocument)?;
        let def = PageSetup::default();

        let read_storage_str = |oid: ObjectId| -> String {
            doc_objs
                .iter()
                .find(|o| o.id == oid && o.primary_type() == Some(MSG_STORAGE))
                .and_then(|o| o.primary_message())
                .map(|m| {
                    let mut raw = String::new();
                    for ch in m.get_all_bytes(3) {
                        if let Ok(part) = std::str::from_utf8(ch) {
                            raw.push_str(part);
                        }
                    }
                    if !raw.contains(OBJECT_REPLACEMENT_CHAR) {
                        return raw;
                    }
                    let att_runs = m
                        .get_bytes(9)
                        .and_then(|b| decode_object_attribute_table(b).ok())
                        .unwrap_or_default();
                    if att_runs.is_empty() {
                        return raw;
                    }
                    let mut out = String::with_capacity(raw.len() + 8);
                    let mut u16_pos = 0u32;
                    for ch in raw.chars() {
                        if ch == OBJECT_REPLACEMENT_CHAR {
                            let placeholder = att_runs
                                .iter()
                                .find(|r| r.utf16_index == u16_pos)
                                .and_then(|r| r.style_id)
                                .and_then(|aid| {
                                    doc_objs.iter().find(|o| {
                                        o.id == aid
                                            && matches!(
                                                o.primary_type(),
                                                Some(MSG_NUMBER_ATTACHMENT | 2043)
                                            )
                                    })
                                })
                                .and_then(|o| {
                                    let m = o.primary_message()?;
                                    let ntype = if o.primary_type() == Some(2043) {
                                        m.get_bytes(1)
                                            .and_then(|b| RawMessage::decode(b).ok())
                                            .and_then(|sm| sm.get_varint(2))
                                            .unwrap_or(0)
                                    } else {
                                        m.get_varint(2).unwrap_or(0)
                                    };
                                    Some(match ntype {
                                        1 | 2 => "{pages}",
                                        _ => "{page}",
                                    })
                                });
                            if let Some(ph) = placeholder {
                                out.push_str(ph);
                            } else {
                                out.push(ch);
                            }
                        } else {
                            out.push(ch);
                        }
                        u16_pos += ch.len_utf16() as u32;
                    }
                    out
                })
                .unwrap_or_default()
        };

        let mut header_text = String::new();
        let mut footer_text = String::new();

        let mut frag_ids = Vec::new();
        for sec_obj in doc_objs
            .iter()
            .filter(|o| o.primary_type() == Some(MSG_SECTION))
        {
            if let Some(sm) = sec_obj.primary_message() {
                for tag in [25u32, 23, 24] {
                    if let Some(fid) = sm.get_bytes(tag).and_then(|b| decode_reference(b).ok()) {
                        if !frag_ids.contains(&fid) {
                            frag_ids.push(fid);
                        }
                    }
                }
            }
        }
        if frag_ids.is_empty() {
            for o in doc_objs
                .iter()
                .filter(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
            {
                frag_ids.push(o.id);
            }
        }

        let join_triad_refs = |refs: Vec<&[u8]>| -> String {
            let mut parts: Vec<String> = Vec::new();
            for rb in refs {
                if let Ok(sid) = decode_reference(rb) {
                    parts.push(read_storage_str(sid));
                }
            }
            while parts.last().map(|s| s.is_empty()).unwrap_or(false) {
                parts.pop();
            }
            if parts.is_empty() {
                String::new()
            } else if parts.len() == 1 {
                parts.remove(0)
            } else {
                parts.join("\t")
            }
        };

        for fid in &frag_ids {
            if let Some(f_obj) = doc_objs
                .iter()
                .find(|o| o.id == *fid && o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
            {
                if let Some(fm) = f_obj.primary_message() {
                    if header_text.is_empty() {
                        let h = join_triad_refs(fm.get_all_bytes(1));
                        if !h.is_empty() {
                            header_text = h;
                        }
                    }
                    if footer_text.is_empty() {
                        let f = join_triad_refs(fm.get_all_bytes(2));
                        if !f.is_empty() {
                            footer_text = f;
                        }
                    }
                }
            }
        }

        if header_text.is_empty() {
            if let Some(hdr_id) = msg.get_bytes(80).and_then(|b| decode_reference(b).ok()) {
                header_text = read_storage_str(hdr_id);
            }
        }
        if footer_text.is_empty() {
            if let Some(ftr_id) = msg.get_bytes(81).and_then(|b| decode_reference(b).ok()) {
                footer_text = read_storage_str(ftr_id);
            }
        }

        let raw_w = msg.get_f32(30).unwrap_or(def.page_width_pt);
        let raw_h = msg.get_f32(31).unwrap_or(def.page_height_pt);
        let (page_width_pt, page_height_pt) =
            if (raw_w - 595.0).abs() < 0.05 && (raw_h - 842.0).abs() < 0.05 {
                (595.28, 841.89)
            } else {
                (raw_w, raw_h)
            };
        Ok(PageSetup {
            page_width_pt,
            page_height_pt,
            left_margin_pt: msg.get_f32(32).unwrap_or(def.left_margin_pt),
            right_margin_pt: msg.get_f32(33).unwrap_or(def.right_margin_pt),
            top_margin_pt: msg.get_f32(34).unwrap_or(def.top_margin_pt),
            bottom_margin_pt: msg.get_f32(35).unwrap_or(def.bottom_margin_pt),
            header_margin_pt: msg.get_f32(36).unwrap_or(def.header_margin_pt),
            footer_margin_pt: msg.get_f32(37).unwrap_or(def.footer_margin_pt),
            paper_id: msg.get_str(44)?.unwrap_or(&def.paper_id).to_string(),
            header_text,
            footer_text,
        })
    }

    pub fn set_header_footer(&mut self, header: &str, footer: &str) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let split_triad = |s: &str| -> [String; 3] {
            let mut it = s.splitn(3, '\t');
            [
                it.next().unwrap_or("").to_string(),
                it.next().unwrap_or("").to_string(),
                it.next().unwrap_or("").to_string(),
            ]
        };
        let h_parts = split_triad(header);
        let f_parts = split_triad(footer);

        let needs_new_frag = {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            !doc_objs
                .iter()
                .any(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
        };

        if needs_new_frag {
            let frag_id = self.allocate_object_id()?;
            let h_ids = [
                self.allocate_object_id()?,
                self.allocate_object_id()?,
                self.allocate_object_id()?,
            ];
            let f_ids = [
                self.allocate_object_id()?,
                self.allocate_object_id()?,
                self.allocate_object_id()?,
            ];
            let ss_id = self.stylesheet_id;
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .decode_mut()?;
            for sec_obj in doc_objs
                .iter_mut()
                .filter(|o| o.primary_type() == Some(MSG_SECTION))
            {
                if let Some(sm) = sec_obj.primary_message_mut() {
                    let r = encode_reference(frag_id);
                    sm.set_bytes(23, r.clone());
                    sm.set_bytes(24, r.clone());
                    sm.set_bytes(25, r);
                }
            }
            let default_para_data = encode_para_data_table(&[ParaDataEntry {
                utf16_index: 0,
                first: 0,
                second: 0,
            }]);
            for i in 0..3 {
                let mut hm = RawMessage::default();
                hm.set_varint(1, 1);
                hm.set_bytes(2, encode_reference(ss_id));
                hm.set_str(3, &h_parts[i]);
                hm.set_bytes(6, default_para_data.clone());
                hm.set_bool(10, true);
                hm.set_bytes(14, default_para_data.clone());
                hm.set_bytes(24, default_para_data.clone());
                doc_objs.push(ArchiveObject::new_single(
                    h_ids[i],
                    MSG_STORAGE,
                    vec![1, 0, 5],
                    hm,
                ));

                let mut fm = RawMessage::default();
                fm.set_varint(1, 1);
                fm.set_bytes(2, encode_reference(ss_id));
                fm.set_str(3, &f_parts[i]);
                fm.set_bytes(6, default_para_data.clone());
                fm.set_bool(10, true);
                fm.set_bytes(14, default_para_data.clone());
                fm.set_bytes(24, default_para_data.clone());
                doc_objs.push(ArchiveObject::new_single(
                    f_ids[i],
                    MSG_STORAGE,
                    vec![1, 0, 5],
                    fm,
                ));
            }
            let mut frag_m = RawMessage::default();
            frag_m
                .replace_repeated_bytes(1, h_ids.iter().map(|&id| encode_reference(id)).collect());
            frag_m
                .replace_repeated_bytes(2, f_ids.iter().map(|&id| encode_reference(id)).collect());
            let mut frag_obj = ArchiveObject::new_single(
                frag_id,
                MSG_HEADER_FOOTER_FRAGMENT,
                vec![1, 0, 5],
                frag_m,
            );
            frag_obj.set_object_references(vec![
                h_ids[0], h_ids[1], h_ids[2], f_ids[0], f_ids[1], f_ids[2],
            ]);
            doc_objs.push(frag_obj);
            return Ok(());
        }

        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;

        let mut hdr_targets: Vec<(ObjectId, String)> = Vec::new();
        let mut ftr_targets: Vec<(ObjectId, String)> = Vec::new();
        for f_obj in doc_objs
            .iter()
            .filter(|o| o.primary_type() == Some(MSG_HEADER_FOOTER_FRAGMENT))
        {
            if let Some(fm) = f_obj.primary_message() {
                for (idx, rb) in fm.get_all_bytes(1).into_iter().take(3).enumerate() {
                    if let Ok(sid) = decode_reference(rb) {
                        hdr_targets.push((sid, h_parts[idx].clone()));
                    }
                }
                for (idx, rb) in fm.get_all_bytes(2).into_iter().take(3).enumerate() {
                    if let Ok(sid) = decode_reference(rb) {
                        ftr_targets.push((sid, f_parts[idx].clone()));
                    }
                }
            }
        }
        let legacy_hdr_id = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .and_then(|r| r.primary_message())
            .and_then(|m| m.get_bytes(80))
            .and_then(|b| decode_reference(b).ok());
        let legacy_ftr_id = doc_objs
            .iter()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .and_then(|r| r.primary_message())
            .and_then(|m| m.get_bytes(81))
            .and_then(|b| decode_reference(b).ok());

        for o in doc_objs.iter_mut() {
            if let Some((_, val)) = hdr_targets.iter().find(|(tid, _)| *tid == o.id) {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, val);
                }
            } else if Some(o.id) == legacy_hdr_id {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, header);
                }
            }
            if let Some((_, val)) = ftr_targets.iter().find(|(tid, _)| *tid == o.id) {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, val);
                }
            } else if Some(o.id) == legacy_ftr_id {
                if let Some(m) = o.primary_message_mut() {
                    m.set_str(3, footer);
                }
            }
        }
        Ok(())
    }

    /// Audits every `.iwa` component in this package and reports exact coverage of known vs.
    /// unhandled IWA object type IDs without mutating `ComponentSlot::Clean` slots.
    pub fn audit_iwa_object_coverage(&self) -> Result<IwaObjectCoverageReport, ModelError> {
        let mut components_scanned = 0usize;
        let mut total_objects = 0usize;
        let mut known_objects = 0usize;
        let mut unknown_objects = 0usize;
        let mut known_type_counts: BTreeMap<u32, usize> = BTreeMap::new();
        let mut unknown_map: BTreeMap<u32, UnknownIwaTypeStat> = BTreeMap::new();

        for (comp_name, slot) in &self.package.iwa_components {
            components_scanned += 1;
            let owned_objs;
            let objs: &[ArchiveObject] = match slot {
                ComponentSlot::Clean(raw) => {
                    owned_objs = pgx2_wire::decode_iwa_objects(raw)?;
                    &owned_objs
                }
                ComponentSlot::Decoded { objects, .. } => objects.as_slice(),
                _ => continue,
            };
            for obj in objs {
                total_objects += 1;
                if let Some(type_id) = obj.primary_type() {
                    if known_iwa_message_name(type_id).is_some() {
                        known_objects += 1;
                        *known_type_counts.entry(type_id).or_insert(0) += 1;
                    } else {
                        unknown_objects += 1;
                        unknown_map
                            .entry(type_id)
                            .and_modify(|s| s.count += 1)
                            .or_insert_with(|| UnknownIwaTypeStat {
                                type_id,
                                count: 1,
                                sample_component: comp_name.clone(),
                                sample_object_id: obj.id.0,
                            });
                    }
                } else {
                    unknown_objects += 1;
                    unknown_map
                        .entry(0)
                        .and_modify(|s| s.count += 1)
                        .or_insert_with(|| UnknownIwaTypeStat {
                            type_id: 0,
                            count: 1,
                            sample_component: comp_name.clone(),
                            sample_object_id: obj.id.0,
                        });
                }
            }
        }

        let mut unknown_types: Vec<UnknownIwaTypeStat> = unknown_map.into_values().collect();
        unknown_types.sort_by(|a, b| b.count.cmp(&a.count).then(a.type_id.cmp(&b.type_id)));
        Ok(IwaObjectCoverageReport {
            components_scanned,
            total_objects,
            known_objects,
            unknown_objects,
            known_type_counts,
            unknown_types,
        })
    }
}

/// Telemetry record for a single unhandled IWA archive message type ID observed during audit.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnknownIwaTypeStat {
    pub type_id: u32,
    pub count: usize,
    pub sample_component: String,
    pub sample_object_id: u64,
}

/// Structured report summarizing known vs. unknown IWA archive object types in a `.pages` package.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IwaObjectCoverageReport {
    pub components_scanned: usize,
    pub total_objects: usize,
    pub known_objects: usize,
    pub unknown_objects: usize,
    pub known_type_counts: BTreeMap<u32, usize>,
    pub unknown_types: Vec<UnknownIwaTypeStat>,
}

impl IwaObjectCoverageReport {
    /// Percentage of IWA archive objects whose primary message type is handled by `pgx2`.
    pub fn coverage_pct(&self) -> f64 {
        if self.total_objects == 0 {
            100.0
        } else {
            ((self.known_objects as f64) * 100.0) / (self.total_objects as f64)
        }
    }
}

/// Returns the canonical subsystem name for a recognized IWA message type ID, or `None` if unknown.
pub const fn known_iwa_message_name(type_id: u32) -> Option<&'static str> {
    match type_id {
        210 => Some("TSK.ViewStateArchive"),
        MSG_ANNOTATION_AUTHOR => Some("TSK.AnnotationAuthorArchive"),
        213 => Some("TSK.AnnotationAuthorStorageArchive"),
        219 => Some("TSK.CommandHistoryArchive"),
        222 => Some("TSK.DocumentSupportArchive"),
        258 => Some("TSK.CollaborationStateArchive"),
        MSG_STYLESHEET => Some("TSS.StylesheetArchive"),
        601 => Some("TSK.CustomFormatListArchive"),
        MSG_STORAGE => Some("TSWP.StorageArchive"),
        2002 => Some("TSWP.SelectionArchive"),
        MSG_DRAWABLE_ATTACHMENT => Some("TSWP.DrawableAttachmentArchive"),
        MSG_NUMBER_ATTACHMENT => Some("TSWP.NumberAttachmentArchive"),
        MSG_FOOTNOTE_ATTACHMENT => Some("TSWP.FootnoteReferenceAttachmentArchive"),
        MSG_SHAPE_INFO => Some("TSWP.ShapeInfoArchive"),
        2010 => Some("TSWP.TOCPageNumberAttachmentArchive"),
        MSG_COMMENT_STORAGE => Some("TSWP.HighlightArchive"),
        MSG_CHAR_STYLE => Some("TSWP.CharacterStyleArchive"),
        MSG_PARA_STYLE => Some("TSWP.ParagraphStyleArchive"),
        MSG_LIST_STYLE => Some("TSWP.ListStyleArchive"),
        MSG_COLUMN_STYLE => Some("TSWP.ColumnStyleArchive"),
        MSG_SHAPE_STYLE => Some("TSWP.ShapeStyleArchive"),
        2026 => Some("TSWP.TOCEntryStyleArchive"),
        2031 => Some("TSWP.BookmarkFieldArchive"),
        MSG_HYPERLINK_FIELD => Some("TSWP.HyperlinkFieldArchive"),
        2043 => Some("TSWP.PageNumberAttachmentArchive"),
        2051 => Some("TSWP.TOCSettingsArchive"),
        2052 => Some("TSWP.TOCEntryDataArchive"),
        MSG_CHANGE => Some("TSWP.ChangeArchive"),
        MSG_CHANGE_SESSION => Some("TSWP.ChangeSessionArchive"),
        MSG_BOOKMARK_STORAGE => Some("TSWP.DocumentBookmarkStorageArchive"),
        MSG_IMAGE => Some("TSD.ImageArchive"),
        pgx2_drawable::MSG_TSD_MEDIA_STYLE => Some("TSD.MediaStyleArchive"),
        3047 => Some("TSD.GuideStorageArchive"),
        MSG_ANNOTATION_AUTHOR_LEGACY => Some("TSK.AnnotationAuthorLegacyArchive"),
        MSG_COMMENT => Some("TSD.CommentStorageArchive"),
        3061 => Some("TSD.CanvasSelectionArchive"),
        3091 => Some("TSD.ViewStateSelectionArchive"),
        3097 => Some("TSD.DrawableSelectionArchive"),
        4000 => Some("TSCE.CalculationEngineArchive"),
        4003 => Some("TSCE.DependencyTrackerArchive"),
        4004 => Some("TSCE.OwnerDependenciesArchive"),
        4008 => Some("TSCE.FormulaOwnerDependenciesArchive"),
        4009 => Some("TSCE.CellDependenciesArchive"),
        4010 => Some("TSCE.VolatileDependenciesArchive"),
        4011 => Some("TSCE.NamedReferenceManagerArchive"),
        5022 => Some("TSCH.ChartStyleArchive"),
        5023 => Some("TSCH.ChartNonStyleArchive"),
        5024 => Some("TSCH.LegendStyleArchive"),
        5025 => Some("TSCH.LegendNonStyleArchive"),
        5026 => Some("TSCH.ChartAxisStyleArchive"),
        5027 => Some("TSCH.ChartAxisNonStyleArchive"),
        5028 => Some("TSCH.ChartSeriesStyleArchive"),
        5029 => Some("TSCH.ChartSeriesNonStyleArchive"),
        5030 => Some("TSCH.ReferenceLineStyleArchive"),
        MSG_TABLE_INFO => Some("TST.TableInfoArchive"),
        MSG_TABLE_MODEL => Some("TST.TableModelArchive"),
        MSG_TABLE_TILE => Some("TST.TileArchive"),
        crate::table::MSG_TABLE_STYLE => Some("TST.TableStyleArchive"),
        crate::table::MSG_TABLE_CELL_STYLE => Some("TST.CellStyleArchive"),
        MSG_TABLE_DATA_LIST => Some("TST.TableDataListArchive"),
        crate::table::MSG_TABLE_HEADER_BUCKET => Some("TST.HeaderStorageBucket"),
        crate::table::MSG_TABLE_STYLE_PRESET => Some("TST.TableStylePresetArchive"),
        6030 => Some("TST.TableViewStateArchive"),
        6198 => Some("TST.TableEditorSelectionArchive"),
        6204 => Some("TST.HiddenStateFormulaOwnerArchive"),
        MSG_TABLE_RICH_PAYLOAD => Some("TST.TableRichPayloadArchive"),
        6220 => Some("TST.TableFilterSetArchive"),
        crate::table::MSG_TABLE_STYLE_NETWORK => Some("TST.TableStyleNetworkArchive"),
        6267 => Some("TST.TableUIDMapArchive"),
        crate::table::MSG_TABLE_STROKE_LAYER => Some("TST.StrokeLayerArchive"),
        crate::table::MSG_TABLE_STROKE_PRESET => Some("TST.StrokePresetArchive"),
        6316 => Some("TST.CategoryOwnerArchive"),
        6317 => Some("TST.CategoryOrderArchive"),
        6318 => Some("TST.CategoryMapArchive"),
        6365 => Some("TST.HeaderNameMgrTileArchive"),
        6366 => Some("TST.HeaderNameMgrArchive"),
        6372 => Some("TST.PivotOwnerRefArchive"),
        6373 => Some("TST.SummaryModelArchive"),
        6383 => Some("TST.SummaryGroupArchive"),
        MSG_TP_DOCUMENT => Some("TP.DocumentArchive"),
        10_001 => Some("TP.ThemeArchive"),
        MSG_FLOATING_DRAWABLES => Some("TP.FloatingDrawablesArchive"),
        MSG_SECTION => Some("TP.SectionArchive"),
        MSG_TP_SETTINGS => Some("TP.SettingsArchive"),
        MSG_DRAWABLES_ZORDER => Some("TP.DrawablesZOrderArchive"),
        10_016 => Some("TP.SectionHintArchive"),
        10_017 => Some("TP.PageTemplateArchive"),
        10_024 => Some("TSWP.DropCapStyleArchive"),
        10_131 => Some("TP.ViewStateArchive"),
        10_132 => Some("TP.UIStateArchive"),
        10_133 => Some("TP.CanvasSelectionArchive"),
        MSG_HEADER_FOOTER_FRAGMENT => Some("TP.HeaderFooterFragmentArchive"),
        10_147 => Some("TP.DocumentViewStateArchive"),
        10_166 => Some("TP.ViewStateSelectionArchive"),
        MSG_PAGE_MASTER => Some("TP.PageMasterArchive"),
        crate::page_master::MSG_PAGE_MASTER_LEGACY => Some("TP.PageMasterLegacyArchive"),
        MSG_PACKAGE_METADATA => Some("TSP.PackageMetadata"),
        11_008 => Some("TSP.ObjectCollection"),
        11_011 => Some("TSP.DocumentMetadata"),
        11_014 => Some("TSP.ObjectContainer"),
        11_015 => Some("TSP.SupportMetadata"),
        crate::chart_equation::MSG_CHART_MEDIATOR => Some("TSCH.ChartMediatorArchive"),
        crate::chart_equation::MSG_CHART_GRID => Some("TSCH.ChartGridArchive"),
        crate::chart_equation::MSG_CHART_PRESET_MODEL => Some("TSCH.ChartPresetModelArchive"),
        MSG_CHART_ARCHIVE => Some("TSCH.ChartArchive"),
        crate::chart_equation::MSG_CHART_ARCHIVE_LEGACY => Some("TSCH.ChartLegacyArchive"),
        MSG_EQUATION_ARCHIVE => Some("EQKit.EquationArchive"),
        crate::chart_equation::MSG_EQUATION_ARCHIVE_LEGACY => Some("EQKit.EquationLegacyArchive"),
        MSG_TOC_INFO => Some("TSWP.TOCInfoArchive"),
        MSG_TOC_ENTRY => Some("TSWP.TOCEntryArchive"),
        MSG_ENDNOTE_CONFIG_LEGACY => Some("TP.FootnoteConfigLegacyArchive"),
        MSG_LINKED_THREAD_ARCHIVE => Some("TP.LinkedThreadArchive"),
        MSG_CANVAS_PAGE_ARCHIVE => Some("TP.CanvasPageArchive"),
        pgx2_drawable::MSG_TSD_SHAPE => Some("TSD.ShapeArchive"),
        pgx2_drawable::MSG_TSD_MASK => Some("TSD.MaskArchive"),
        pgx2_drawable::MSG_TSD_GROUP => Some("TSD.GroupArchive"),
        pgx2_drawable::MSG_TSD_CONNECTION_LINE => Some("TSD.ConnectionLineArchive"),
        _ => None,
    }
}

#[cfg(test)]
mod r15_iwa_coverage_tests {
    use super::*;

    #[test]
    fn r15_showcase_iwa_message_types_are_registered() {
        assert_eq!(
            known_iwa_message_name(2043),
            Some("TSWP.PageNumberAttachmentArchive")
        );
        assert_eq!(
            known_iwa_message_name(6198),
            Some("TST.TableEditorSelectionArchive")
        );
        assert_eq!(
            known_iwa_message_name(10_166),
            Some("TP.ViewStateSelectionArchive")
        );
    }
}
