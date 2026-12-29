#![forbid(unsafe_code)]

//! Tests for `TST.CellStylePropertiesArchive` (fill, vertical alignment, and cell border strokes)
//! decoding, parent-style inheritance, cycle protection, and table round-trip serialization.

use pgx2_model::{
    decode_cell_style_properties_archive, decode_cell_style_properties_message,
    decode_table_from_objects, encode_cell_style_properties_archive, encode_table_archive_objects,
    CellStyleProperties, PagesTable, TableCell, TableRichCellStyle, TableRichMetadata,
};
use pgx2_table::{BncVertAlign, BorderLineStyle, BorderStroke, CellBorderBox};
use pgx2_wire::{encode_reference, ArchiveObject, ObjectId, RawMessage};
use std::collections::BTreeMap;

#[test]
fn cell_style_properties_archive_encodes_and_decodes_fill_borders_and_valign() {
    let props = CellStyleProperties {
        fill_rgba: Some(0xE8F1_FAFF),
        vert_align: Some(BncVertAlign::Bottom),
        borders: CellBorderBox {
            top: Some(BorderStroke::solid(1.5, 0x1122_33FF)),
            right: Some(BorderStroke::dashed(1.0, 0x4455_66FF)),
            bottom: Some(BorderStroke {
                style: BorderLineStyle::Dotted,
                width_pt: 0.75,
                rgba: 0x7788_99FF,
            }),
            left: Some(BorderStroke::none()),
        },
    };
    let wire = encode_cell_style_properties_archive(&props).encode();
    let decoded_msg = RawMessage::decode(&wire).expect("decode wire message");
    let decoded = decode_cell_style_properties_message(&decoded_msg);
    assert_eq!(decoded.fill_rgba, props.fill_rgba);
    assert_eq!(decoded.vert_align, Some(BncVertAlign::Bottom));
    assert_eq!(decoded.borders.top, props.borders.top);
    assert_eq!(decoded.borders.right, props.borders.right);
    assert_eq!(decoded.borders.bottom, props.borders.bottom);
    assert_eq!(decoded.borders.left, Some(BorderStroke::none()));
}

#[test]
fn cell_style_archive_inherits_from_parent_and_guards_cycles() {
    let parent_props = CellStyleProperties {
        fill_rgba: Some(0xF0F0_F0FF),
        vert_align: Some(BncVertAlign::Top),
        borders: CellBorderBox {
            top: Some(BorderStroke::solid(1.0, 0x3333_33FF)),
            bottom: Some(BorderStroke::solid(1.0, 0x3333_33FF)),
            ..CellBorderBox::default()
        },
    };
    let child_props = CellStyleProperties {
        fill_rgba: Some(0xD0E8_FFFF),
        vert_align: None,
        borders: CellBorderBox {
            bottom: Some(BorderStroke::dashed(2.0, 0x0044_AAFF)),
            ..CellBorderBox::default()
        },
    };

    let mut parent_msg = RawMessage::default();
    parent_msg.set_bytes(
        11,
        encode_cell_style_properties_archive(&parent_props).encode(),
    );
    let parent_obj = ArchiveObject::new_single(ObjectId(500), 6004, vec![1, 0, 5], parent_msg);

    let mut super_msg = RawMessage::default();
    super_msg.set_bytes(3, encode_reference(ObjectId(500)));
    let mut child_msg = RawMessage::default();
    child_msg.set_bytes(1, super_msg.encode());
    child_msg.set_bytes(
        11,
        encode_cell_style_properties_archive(&child_props).encode(),
    );
    let child_obj = ArchiveObject::new_single(ObjectId(501), 6004, vec![1, 0, 5], child_msg);

    let mut all = BTreeMap::new();
    all.insert(ObjectId(500), &parent_obj);
    all.insert(ObjectId(501), &child_obj);

    let resolved =
        decode_cell_style_properties_archive(ObjectId(501), &all).expect("resolved style");
    assert_eq!(resolved.fill_rgba, Some(0xD0E8_FFFF));
    assert_eq!(resolved.vert_align, Some(BncVertAlign::Top));
    assert_eq!(resolved.borders.top, parent_props.borders.top);
    assert_eq!(resolved.borders.bottom, child_props.borders.bottom);

    let mut cyc_super = RawMessage::default();
    cyc_super.set_bytes(3, encode_reference(ObjectId(600)));
    let mut cyc_msg = RawMessage::default();
    cyc_msg.set_bytes(1, cyc_super.encode());
    let cyc_obj = ArchiveObject::new_single(ObjectId(600), 6004, vec![1, 0, 5], cyc_msg);
    let mut cyc_map = BTreeMap::new();
    cyc_map.insert(ObjectId(600), &cyc_obj);
    assert!(decode_cell_style_properties_archive(ObjectId(600), &cyc_map).is_none());
}

#[test]
fn table_roundtrip_emits_and_decodes_tst_cell_style_properties_without_private_border_datalist() {
    let mut tbl = PagesTable {
        attachment_id: ObjectId(201),
        table_info_id: ObjectId(202),
        table_model_id: ObjectId(203),
        tile_id: ObjectId(204),
        string_table_id: ObjectId(205),
        anchor_utf16: 0,
        name: "StyledTable".to_string(),
        rows: 3,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: true,
        col_widths_pt: vec![120.0, 120.0],
        default_row_height_pt: 22.0,
        cells: BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };
    tbl.cells.insert((0, 0), TableCell::text("Header"));
    tbl.cells.insert((1, 0), TableCell::text("Body"));
    tbl.cells.insert((2, 1), TableCell::number(42.0));
    tbl.ext.rich_styles.insert(
        (0, 0),
        TableRichCellStyle {
            vert_align: BncVertAlign::Top,
            italic: false,
            bg_rgba: Some(0xDCE8_F8FF),
            fg_rgba: None,
        },
    );
    tbl.set_cell_borders(
        0,
        0,
        CellBorderBox {
            top: Some(BorderStroke::solid(1.5, 0x1A2B_3CFF)),
            bottom: Some(BorderStroke::dashed(1.0, 0x4A5B_6CFF)),
            ..CellBorderBox::default()
        },
    );
    tbl.set_cell_borders(
        2,
        1,
        CellBorderBox::all(BorderStroke::solid(2.0, 0x0077_22FF)),
    );

    let mut objs = encode_table_archive_objects(&tbl);
    assert!(
        objs.iter()
            .filter(|o| o.primary_type() == Some(6004))
            .count()
            >= 3,
        "must emit TST.CellStyleArchive objects for distinct styled cells"
    );

    for obj in &mut objs {
        if matches!(obj.primary_type(), Some(6305 | 6306)) {
            obj.messages.clear();
        }
    }

    let obj_map: BTreeMap<ObjectId, &ArchiveObject> = objs.iter().map(|o| (o.id, o)).collect();
    let decoded = decode_table_from_objects(ObjectId(201), 0, &obj_map)
        .expect("decode table")
        .expect("table present");
    assert_eq!(
        decoded.ext.rich_styles.get(&(0, 0)).and_then(|s| s.bg_rgba),
        Some(0xDCE8_F8FF)
    );
    assert_eq!(
        decoded.ext.rich_styles.get(&(0, 0)).map(|s| s.vert_align),
        Some(BncVertAlign::Top)
    );
    let b00 = decoded.ext.borders.get(&(0, 0)).expect("(0,0) borders");
    assert_eq!(b00.top, Some(BorderStroke::solid(1.5, 0x1A2B_3CFF)));
    assert_eq!(b00.bottom, Some(BorderStroke::dashed(1.0, 0x4A5B_6CFF)));
    let b21 = decoded.ext.borders.get(&(2, 1)).expect("(2,1) borders");
    assert_eq!(b21.left, Some(BorderStroke::solid(2.0, 0x0077_22FF)));
    assert_eq!(b21.right, Some(BorderStroke::solid(2.0, 0x0077_22FF)));
}

#[test]
fn cell_style_f3_text_wrap_does_not_override_f8_valign_and_deprecated_f4_f7_strokes_decode() {
    let mut tsp_col = RawMessage::default();
    tsp_col.set_varint(1, 1);
    tsp_col.set_f32(3, 0.2);
    tsp_col.set_f32(4, 0.4);
    tsp_col.set_f32(5, 0.6);
    tsp_col.set_f32(6, 1.0);
    let mut stroke = RawMessage::default();
    stroke.set_bytes(1, tsp_col.encode());
    stroke.set_f32(2, 1.5);
    let mut dep_wrap = RawMessage::default();
    dep_wrap.set_bytes(1, stroke.encode());

    let mut props_msg = RawMessage::default();
    props_msg.set_varint(3, 1);
    props_msg.set_varint(8, 2);
    props_msg.set_bytes(4, dep_wrap.encode());
    props_msg.set_bytes(6, dep_wrap.encode());

    let decoded = decode_cell_style_properties_message(&props_msg);
    assert_eq!(decoded.vert_align, Some(BncVertAlign::Bottom));
    assert!(decoded.borders.top.is_some());
    assert!(decoded.borders.bottom.is_some());

    let mut wrap_only = RawMessage::default();
    wrap_only.set_varint(3, 1);
    let decoded_wrap_only = decode_cell_style_properties_message(&wrap_only);
    assert_eq!(decoded_wrap_only.vert_align, None);

    let mut tbl = PagesTable {
        attachment_id: ObjectId(301),
        table_info_id: ObjectId(302),
        table_model_id: ObjectId(303),
        tile_id: ObjectId(304),
        string_table_id: ObjectId(305),
        anchor_utf16: 0,
        name: "ExplicitBoldAndValign".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: true,
        col_widths_pt: vec![100.0, 100.0],
        default_row_height_pt: 20.0,
        cells: BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };
    tbl.cells.insert((0, 0), TableCell::text("Hdr"));
    let mut hdr_ts = pgx2_model::TableTextStyleSpec::default();
    hdr_ts.bold = Some(false);
    let mut net = pgx2_model::TableStyleNetwork::default();
    net.header_row_text = Some(hdr_ts);
    tbl.ext.style_network = Some(Box::new(net));
    assert!(!tbl.resolved_cell_visual(0, 0).bold);
}
