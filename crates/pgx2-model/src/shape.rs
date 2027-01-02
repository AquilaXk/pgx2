#![forbid(unsafe_code)]

use crate::{
    decode_object_attribute_table, encode_object_attribute_table, ColumnLayoutSpec, ModelError,
    RgbaColor, StyleRun, MSG_DRAWABLES_ZORDER, MSG_DRAWABLE_ATTACHMENT, MSG_FLOATING_DRAWABLES,
    MSG_SHAPE_INFO, MSG_SHAPE_STYLE, MSG_STORAGE, MSG_TP_DOCUMENT,
};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeAnchor {
    PageFloating {
        page_index: u32,
    },
    TextAnchored {
        attachment_id: ObjectId,
        anchor_utf16: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextWrapMode {
    NoneOverlay,
    AroundBoundingBox { margin_pt: f32 },
    AroundContour { margin_pt: f32 },
    AroundAlphaChannel { margin_pt: f32, alpha_threshold: u8 },
    AboveAndBelow { margin_pt: f32 },
}

impl TextWrapMode {
    pub fn encode_exterior_wrap(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        match self {
            TextWrapMode::NoneOverlay => {
                msg.set_varint(1, 5);
                msg.set_varint(2, 2);
                msg.set_f32(4, 0.0);
            }
            TextWrapMode::AroundBoundingBox { margin_pt } => {
                msg.set_varint(1, 1);
                msg.set_varint(2, 2);
                msg.set_varint(3, 0);
                msg.set_f32(4, *margin_pt);
            }
            TextWrapMode::AroundContour { margin_pt } => {
                msg.set_varint(1, 2);
                msg.set_varint(2, 2);
                msg.set_varint(3, 1);
                msg.set_f32(4, *margin_pt);
            }
            TextWrapMode::AroundAlphaChannel {
                margin_pt,
                alpha_threshold,
            } => {
                msg.set_varint(1, 3);
                msg.set_varint(2, 2);
                msg.set_varint(3, 2);
                msg.set_f32(4, *margin_pt);
                msg.set_f32(5, (*alpha_threshold as f32) / 255.0);
            }
            TextWrapMode::AboveAndBelow { margin_pt } => {
                msg.set_varint(1, 4);
                msg.set_varint(2, 2);
                msg.set_f32(4, *margin_pt);
            }
        }
        msg.encode()
    }

    /// Encodes `TSD.ExteriorTextWrapArchive` with an explicit wrap direction code
    /// (`0 = LeftOnly`, `1 = RightOnly`, `2 = BothSides`, `3 = LargestSide`).
    #[doc(hidden)]
    pub fn encode_exterior_wrap_with_direction(&self, direction: u8) -> Vec<u8> {
        let mut msg = RawMessage::default();
        let dir = (direction as u64).min(3);
        match self {
            TextWrapMode::NoneOverlay => {
                msg.set_varint(1, 5);
                msg.set_varint(2, dir);
                msg.set_f32(4, 0.0);
            }
            TextWrapMode::AroundBoundingBox { margin_pt } => {
                msg.set_varint(1, 1);
                msg.set_varint(2, dir);
                msg.set_varint(3, 0);
                msg.set_f32(4, *margin_pt);
            }
            TextWrapMode::AroundContour { margin_pt } => {
                msg.set_varint(1, 2);
                msg.set_varint(2, dir);
                msg.set_varint(3, 1);
                msg.set_f32(4, *margin_pt);
            }
            TextWrapMode::AroundAlphaChannel {
                margin_pt,
                alpha_threshold,
            } => {
                msg.set_varint(1, 3);
                msg.set_varint(2, dir);
                msg.set_varint(3, 2);
                msg.set_f32(4, *margin_pt);
                msg.set_f32(5, (*alpha_threshold as f32) / 255.0);
            }
            TextWrapMode::AboveAndBelow { margin_pt } => {
                msg.set_varint(1, 4);
                msg.set_varint(2, dir);
                msg.set_f32(4, *margin_pt);
            }
        }
        msg.encode()
    }

    pub fn decode_exterior_wrap(bytes: &[u8]) -> Result<Self, WireError> {
        Self::decode_exterior_wrap_with_direction(bytes).map(|(mode, _)| mode)
    }

    /// Decodes `TSD.ExteriorTextWrapArchive` returning both `TextWrapMode` and the wrap direction
    /// field `f2` (`0 = LeftOnly`, `1 = RightOnly`, `2 = BothSides`, `3 = LargestSide`).
    #[doc(hidden)]
    pub fn decode_exterior_wrap_with_direction(bytes: &[u8]) -> Result<(Self, u8), WireError> {
        let msg = RawMessage::decode(bytes)?;
        let kind = msg.get_varint(1).unwrap_or(1);
        let direction = msg.get_varint(2).unwrap_or(2).min(3) as u8;
        let fit_sub = msg.get_varint(3).unwrap_or(0);
        let margin = msg.get_f32(4).unwrap_or(12.0).max(0.0);
        let alpha_threshold =
            (msg.get_f32(5).unwrap_or(0.5).clamp(0.01, 0.99) * 255.0).round() as u8;
        let mode = match kind {
            0 | 5 => TextWrapMode::NoneOverlay,
            2 => TextWrapMode::AroundContour { margin_pt: margin },
            3 => TextWrapMode::AroundAlphaChannel {
                margin_pt: margin,
                alpha_threshold,
            },
            4 => TextWrapMode::AboveAndBelow { margin_pt: margin },
            _ => match fit_sub {
                1 => TextWrapMode::AroundContour { margin_pt: margin },
                2 => TextWrapMode::AroundAlphaChannel {
                    margin_pt: margin,
                    alpha_threshold,
                },
                _ => TextWrapMode::AroundBoundingBox { margin_pt: margin },
            },
        };
        Ok((mode, direction))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalTextAlign {
    Top = 0,
    Middle = 1,
    Bottom = 2,
}

impl VerticalTextAlign {
    pub fn from_u64(v: u64) -> Self {
        match v {
            1 => VerticalTextAlign::Middle,
            2 => VerticalTextAlign::Bottom,
            _ => VerticalTextAlign::Top,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FloatingShape {
    pub shape_id: ObjectId,
    pub style_id: Option<ObjectId>,
    pub storage_id: ObjectId,
    pub anchor: ShapeAnchor,
    pub x_pt: f32,
    pub y_pt: f32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub corner_radius_pt: f32,
    pub padding_pt: [f32; 4],
    pub fill_color: Option<RgbaColor>,
    pub stroke_color: Option<RgbaColor>,
    pub stroke_width_pt: f32,
    pub has_shadow: bool,
    pub wrap_mode: TextWrapMode,
    pub vertical_align: VerticalTextAlign,
    pub internal_columns: ColumnLayoutSpec,
    pub z_order: u32,
    pub text: String,
    pub para_runs: Vec<StyleRun>,
    pub char_runs: Vec<StyleRun>,
    pub bezier_path: Option<String>,
    pub tail_arrow: bool,
}

impl FloatingShape {
    /// Decodes per-shape extended wrap direction (`0=LeftOnly`, `1=RightOnly`, `2=BothSides`,
    /// `3=LargestSide`), `shrink_to_fit`, and `kFrameAlignJustify` (`vertical_align == 3`) hints
    /// from the document's `TSWP.ShapeInfoArchive` and `TSWP.ShapeStyleArchive` objects.
    #[doc(hidden)]
    pub fn decode_extended_wrap_and_frame_hints(
        doc: &mut crate::PagesDocument,
    ) -> BTreeMap<ObjectId, (u8, bool, bool)> {
        type StyleHintEntry = (Option<ObjectId>, Option<bool>, Option<bool>);
        let mut out = BTreeMap::new();
        let mut style_hints: BTreeMap<ObjectId, StyleHintEntry> = BTreeMap::new();
        let mut shape_records: Vec<(ObjectId, u8, Option<ObjectId>)> = Vec::new();
        let mut comp_keys: Vec<String> = doc.package.iwa_components.keys().cloned().collect();
        comp_keys.sort();
        for key in comp_keys {
            let Some(slot) = doc.package.iwa_components.get_mut(&key) else {
                continue;
            };
            let Ok(objs) = slot.ensure_decoded() else {
                continue;
            };
            for obj in objs {
                match obj.primary_type() {
                    Some(MSG_SHAPE_STYLE) => {
                        let Some(msg) = obj.primary_message() else {
                            continue;
                        };
                        let parent_id = msg
                            .get_bytes(1)
                            .and_then(|b| RawMessage::decode(b).ok())
                            .and_then(|s1| {
                                s1.get_bytes(1)
                                    .and_then(|b| RawMessage::decode(b).ok())
                                    .and_then(|s0| {
                                        s0.get_bytes(3).and_then(|b| decode_reference(b).ok())
                                    })
                                    .or_else(|| {
                                        s1.get_bytes(3).and_then(|b| decode_reference(b).ok())
                                    })
                            });
                        let mut shrink: Option<bool> = None;
                        let mut v_justify: Option<bool> = None;
                        if let Some(pb) = msg.get_bytes(11) {
                            if let Ok(props) = RawMessage::decode(pb) {
                                if let Some(va) = props.get_varint(1) {
                                    v_justify = Some(va == 3);
                                }
                                if let Some(stf) = props.get_bool(8) {
                                    shrink = Some(stf);
                                }
                            }
                        }
                        style_hints.insert(obj.id, (parent_id, shrink, v_justify));
                    }
                    Some(MSG_SHAPE_INFO) => {
                        let Some(msg) = obj.primary_message() else {
                            continue;
                        };
                        let mut dir: u8 = 2;
                        let mut style_id: Option<ObjectId> = None;
                        if let Some(tsd_shape_b) = msg.get_bytes(1) {
                            if let Ok(tsd_shape) = RawMessage::decode(tsd_shape_b) {
                                let direct_style = tsd_shape
                                    .get_bytes(2)
                                    .and_then(|b| decode_reference(b).ok());
                                if let Some(sd_b) = tsd_shape.get_bytes(1) {
                                    if let Ok(sd) = RawMessage::decode(sd_b) {
                                        style_id = direct_style.or_else(|| {
                                            sd.get_bytes(2).and_then(|b| decode_reference(b).ok())
                                        });
                                        let mut found_wrap = false;
                                        if let Some(wr_b) =
                                            sd.get_bytes(3).or_else(|| sd.get_bytes(4))
                                        {
                                            if let Ok((_, d)) =
                                                TextWrapMode::decode_exterior_wrap_with_direction(
                                                    wr_b,
                                                )
                                            {
                                                dir = d;
                                                found_wrap = true;
                                            }
                                        }
                                        if !found_wrap {
                                            if let Some(dr_b) = sd.get_bytes(1) {
                                                if let Ok(dr) = RawMessage::decode(dr_b) {
                                                    if let Some(wr_b) =
                                                        dr.get_bytes(3).or_else(|| dr.get_bytes(4))
                                                    {
                                                        if let Ok((_, d)) =
                                                            TextWrapMode::decode_exterior_wrap_with_direction(wr_b)
                                                        {
                                                            dir = d;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        shape_records.push((obj.id, dir, style_id));
                    }
                    _ => {}
                }
            }
        }
        for (sid, dir, style_id) in shape_records {
            let mut shrink = false;
            let mut v_justify = false;
            let mut cur = style_id;
            let mut hops = 0usize;
            while let Some(id) = cur {
                if hops >= 16 {
                    break;
                }
                hops += 1;
                let Some(&(parent, sh_opt, vj_opt)) = style_hints.get(&id) else {
                    break;
                };
                if let Some(s) = sh_opt {
                    shrink = s;
                    break;
                }
                if let Some(vj) = vj_opt {
                    v_justify = vj;
                }
                cur = parent;
            }
            if !v_justify {
                let mut cur2 = style_id;
                let mut hops2 = 0usize;
                while let Some(id) = cur2 {
                    if hops2 >= 16 {
                        break;
                    }
                    hops2 += 1;
                    let Some(&(parent, _, vj_opt)) = style_hints.get(&id) else {
                        break;
                    };
                    if let Some(vj) = vj_opt {
                        v_justify = vj;
                        break;
                    }
                    cur2 = parent;
                }
            }
            if dir != 2 || shrink || v_justify {
                out.insert(sid, (dir, shrink, v_justify));
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
struct DecodedShapeStyle {
    parent_id: Option<ObjectId>,
    fill_color: Option<RgbaColor>,
    stroke_color: Option<RgbaColor>,
    stroke_width_pt: f32,
    opacity: Option<f32>,
    has_shadow: bool,
    padding_pt: [f32; 4],
    has_explicit_padding: bool,
    vertical_align: VerticalTextAlign,
    has_explicit_vertical_align: bool,
    internal_columns: ColumnLayoutSpec,
}

impl Default for DecodedShapeStyle {
    fn default() -> Self {
        Self {
            parent_id: None,
            fill_color: Some(RgbaColor {
                r: 248,
                g: 250,
                b: 252,
                a: 255,
            }),
            stroke_color: Some(RgbaColor {
                r: 30,
                g: 58,
                b: 95,
                a: 255,
            }),
            stroke_width_pt: 1.0,
            opacity: None,
            has_shadow: false,
            padding_pt: [4.0, 4.0, 4.0, 4.0],
            has_explicit_padding: false,
            vertical_align: VerticalTextAlign::Top,
            has_explicit_vertical_align: false,
            internal_columns: ColumnLayoutSpec::single(),
        }
    }
}

pub fn build_shape_style_object(
    style_id: ObjectId,
    stylesheet_id: ObjectId,
    shape: &FloatingShape,
) -> ArchiveObject {
    let mut style_sup = RawMessage::default();
    style_sup.set_str(2, "textbox-0-shapestyle");
    style_sup.set_bytes(5, encode_reference(stylesheet_id));

    let mut tsd_props = RawMessage::default();
    if let Some(fill) = shape.fill_color {
        let mut fill_msg = RawMessage::default();
        fill_msg.set_bytes(1, fill.to_tsp_color_bytes());
        tsd_props.set_bytes(1, fill_msg.encode());
    }
    if let Some(stroke) = shape.stroke_color {
        let mut stroke_msg = RawMessage::default();
        stroke_msg.set_bytes(1, stroke.to_tsp_color_bytes());
        stroke_msg.set_f32(2, shape.stroke_width_pt.max(0.5));
        tsd_props.set_bytes(2, stroke_msg.encode());
    }
    tsd_props.set_f32(3, 1.0);
    if shape.has_shadow {
        let mut sh = RawMessage::default();
        sh.set_bytes(
            1,
            RgbaColor {
                r: 15,
                g: 23,
                b: 42,
                a: 42,
            }
            .to_tsp_color_bytes(),
        );
        sh.set_f32(2, 315.0);
        sh.set_f32(3, 4.0);
        sh.set_varint(4, 6);
        sh.set_f32(5, 0.16);
        sh.set_bool(6, true);
        tsd_props.set_bytes(4, sh.encode());
    }

    let mut tsd_sup = RawMessage::default();
    tsd_sup.set_bytes(1, style_sup.encode());
    tsd_sup.set_varint(10, 4);
    tsd_sup.set_bytes(11, tsd_props.encode());

    let mut pad_msg = RawMessage::default();
    pad_msg.set_f32(1, shape.padding_pt[0]);
    pad_msg.set_f32(2, shape.padding_pt[1]);
    pad_msg.set_f32(3, shape.padding_pt[2]);
    pad_msg.set_f32(4, shape.padding_pt[3]);

    let mut tswp_props = RawMessage::default();
    tswp_props.set_varint(2, shape.vertical_align as u64);
    tswp_props.set_bytes(4, shape.internal_columns.encode_columns_archive());
    tswp_props.set_bytes(6, pad_msg.encode());

    let mut msg = RawMessage::default();
    msg.set_bytes(1, tsd_sup.encode());
    msg.set_varint(10, 3);
    msg.set_bytes(11, tswp_props.encode());
    ArchiveObject::new_single(style_id, MSG_SHAPE_STYLE, vec![1, 0, 5], msg)
}

fn decode_shape_style(obj: &ArchiveObject) -> Result<Option<DecodedShapeStyle>, WireError> {
    if obj.primary_type() != Some(MSG_SHAPE_STYLE) {
        return Ok(None);
    }
    let msg = match obj.primary_message() {
        Some(m) => m,
        None => return Ok(None),
    };
    let mut out = DecodedShapeStyle {
        fill_color: None,
        stroke_color: None,
        stroke_width_pt: 0.0,
        ..DecodedShapeStyle::default()
    };

    if let Some(tsd_b) = msg.get_bytes(1) {
        let tsd = RawMessage::decode(tsd_b)?;
        if let Some(sup_b) = tsd.get_bytes(1) {
            if let Ok(sup) = RawMessage::decode(sup_b) {
                out.parent_id = sup.get_bytes(3).and_then(|b| decode_reference(b).ok());
            }
        }
        if let Some(tp_b) = tsd.get_bytes(11) {
            let tp = RawMessage::decode(tp_b)?;
            if let Some(fb) = tp.get_bytes(1) {
                if !fb.is_empty() {
                    let fm = RawMessage::decode(fb)?;
                    if let Some(cb) = fm.get_bytes(1) {
                        out.fill_color = Some(RgbaColor::from_tsp_color_bytes(cb)?);
                    }
                }
            }
            if let Some(sb) = tp.get_bytes(2) {
                if !sb.is_empty() {
                    let sm = RawMessage::decode(sb)?;
                    let is_empty_pattern = sm
                        .get_bytes(6)
                        .and_then(|pb| RawMessage::decode(pb).ok())
                        .map(|pm| {
                            let has_pos_dash = pm.fields.iter().any(|f| {
                                f.field_number == 4
                                    && match &f.value {
                                        pgx2_wire::FieldValue::Fixed32(b) => {
                                            f32::from_le_bytes(*b) > 0.0
                                        }
                                        pgx2_wire::FieldValue::LengthDelimited(packed) => packed
                                            .as_chunks::<4>()
                                            .0
                                            .iter()
                                            .any(|ch| f32::from_le_bytes(*ch) > 0.0),
                                        _ => false,
                                    }
                            });
                            match pm.get_varint(1) {
                                Some(0) => !has_pos_dash,
                                Some(2) => !has_pos_dash,
                                _ => false,
                            }
                        })
                        .unwrap_or(false);
                    if !is_empty_pattern {
                        if let Some(cb) = sm.get_bytes(1) {
                            out.stroke_color = Some(RgbaColor::from_tsp_color_bytes(cb)?);
                        }
                        out.stroke_width_pt = sm.get_f32(2).unwrap_or(1.0);
                    }
                }
            }
            if let Some(op) = tp.get_f32(3).filter(|v| v.is_finite()) {
                out.opacity = Some(op.clamp(0.0, 1.0));
            }
            if let Some(sh_b) = tp.get_bytes(4) {
                if !sh_b.is_empty() {
                    let shm = RawMessage::decode(sh_b)?;
                    out.has_shadow = shm.get_bool(6).unwrap_or(false);
                }
            }
        }
    }

    if let Some(wp_b) = msg.get_bytes(11) {
        if !wp_b.is_empty() {
            let wp = RawMessage::decode(wp_b)?;
            if let Some(va) = wp.get_varint(2) {
                out.vertical_align = VerticalTextAlign::from_u64(va);
                out.has_explicit_vertical_align = true;
            }
            if let Some(col_b) = wp.get_bytes(4) {
                out.internal_columns = ColumnLayoutSpec::decode_columns_archive(col_b)?;
            }
            if let Some(pad_b) = wp.get_bytes(6) {
                let pm = RawMessage::decode(pad_b)?;
                out.padding_pt = [
                    pm.get_f32(1).unwrap_or(0.0).max(0.0),
                    pm.get_f32(2).unwrap_or(0.0).max(0.0),
                    pm.get_f32(3).unwrap_or(0.0).max(0.0),
                    pm.get_f32(4).unwrap_or(0.0).max(0.0),
                ];
                out.has_explicit_padding = true;
            }
        }
    }

    Ok(Some(out))
}

pub fn encode_floating_shape_objects(
    shape: &FloatingShape,
    stylesheet_id: ObjectId,
) -> (Vec<ArchiveObject>, Option<ArchiveObject>) {
    let mut storage_msg = RawMessage::default();
    storage_msg.set_varint(1, 3);
    storage_msg.set_bytes(2, encode_reference(stylesheet_id));
    storage_msg.set_str(3, &shape.text);
    if !shape.para_runs.is_empty() {
        storage_msg.set_bytes(5, encode_object_attribute_table(&shape.para_runs));
    }
    if !shape.char_runs.is_empty() {
        storage_msg.set_bytes(8, encode_object_attribute_table(&shape.char_runs));
    }
    let storage_obj =
        ArchiveObject::new_single(shape.storage_id, MSG_STORAGE, vec![1, 0, 5], storage_msg);

    let style_obj_opt = shape
        .style_id
        .map(|sid| build_shape_style_object(sid, stylesheet_id, shape));

    let mut pt_msg = RawMessage::default();
    pt_msg.set_f32(1, shape.x_pt);
    pt_msg.set_f32(2, shape.y_pt);

    let mut sz_msg = RawMessage::default();
    sz_msg.set_f32(1, shape.width_pt);
    sz_msg.set_f32(2, shape.height_pt);

    let mut geom_msg = RawMessage::default();
    geom_msg.set_bytes(1, pt_msg.encode());
    geom_msg.set_bytes(2, sz_msg.encode());
    geom_msg.set_varint(3, 3);

    let mut drawable_msg = RawMessage::default();
    drawable_msg.set_bytes(1, geom_msg.encode());
    drawable_msg.set_bytes(4, shape.wrap_mode.encode_exterior_wrap());
    if shape.z_order > 0 {
        drawable_msg.set_varint(15, shape.z_order as u64);
    }

    let mut styled_drawable = RawMessage::default();
    styled_drawable.set_bytes(1, drawable_msg.encode());
    if let Some(sid) = shape.style_id {
        styled_drawable.set_bytes(2, encode_reference(sid));
    }

    let mut path_src = RawMessage::default();
    path_src.set_f32(3, shape.corner_radius_pt.max(0.0));

    let mut tsd_shape = RawMessage::default();
    tsd_shape.set_bytes(1, styled_drawable.encode());
    tsd_shape.set_bytes(3, path_src.encode());
    if let Some(bp) = &shape.bezier_path {
        tsd_shape.set_str(98, bp);
    }
    if shape.tail_arrow {
        tsd_shape.set_bool(99, true);
    }

    let mut shape_info = RawMessage::default();
    shape_info.set_bytes(1, tsd_shape.encode());
    shape_info.set_bytes(2, encode_reference(shape.storage_id));

    let mut refs = vec![shape.storage_id];
    if let Some(sid) = shape.style_id {
        refs.push(sid);
    }
    let mut shape_obj =
        ArchiveObject::new_single(shape.shape_id, MSG_SHAPE_INFO, vec![1, 0, 5], shape_info);
    shape_obj.set_object_references(refs);

    let mut doc_objs = vec![shape_obj, storage_obj];
    if let ShapeAnchor::TextAnchored { attachment_id, .. } = shape.anchor {
        let mut att_msg = RawMessage::default();
        att_msg.set_bytes(1, encode_reference(shape.shape_id));
        att_msg.set_varint(2, 0);
        att_msg.set_f32(3, shape.x_pt);
        att_msg.set_varint(4, 0);
        att_msg.set_f32(5, shape.y_pt);
        let mut att_obj = ArchiveObject::new_single(
            attachment_id,
            MSG_DRAWABLE_ATTACHMENT,
            vec![1, 0, 5],
            att_msg,
        );
        att_obj.set_object_references(vec![shape.shape_id]);
        doc_objs.push(att_obj);
    }

    (doc_objs, style_obj_opt)
}

pub fn build_floating_drawables_archive(
    archive_id: ObjectId,
    by_page: &BTreeMap<u32, Vec<ObjectId>>,
) -> ArchiveObject {
    let mut groups = Vec::new();
    let mut all_refs = Vec::new();
    for (&page_idx, shape_ids) in by_page {
        if shape_ids.is_empty() {
            continue;
        }
        let mut grp = RawMessage::default();
        grp.set_varint(1, page_idx as u64);
        let encoded_refs: Vec<Vec<u8>> = shape_ids
            .iter()
            .map(|&sid| {
                all_refs.push(sid);
                encode_reference(sid)
            })
            .collect();
        grp.replace_repeated_bytes(2, encoded_refs);
        groups.push(grp.encode());
    }
    let mut msg = RawMessage::default();
    if !groups.is_empty() {
        msg.replace_repeated_bytes(1, groups);
    }
    let mut obj = ArchiveObject::new_single(archive_id, MSG_FLOATING_DRAWABLES, vec![1, 0, 5], msg);
    if !all_refs.is_empty() {
        obj.set_object_references(all_refs);
    }
    obj
}

fn decode_single_shape_info(
    shape_obj: &ArchiveObject,
    anchor: ShapeAnchor,
    z_order: u32,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
    style_cache: &BTreeMap<ObjectId, DecodedShapeStyle>,
) -> Result<Option<FloatingShape>, ModelError> {
    if shape_obj.primary_type() != Some(MSG_SHAPE_INFO) {
        return Ok(None);
    }
    let msg = match shape_obj.primary_message() {
        Some(m) => m,
        None => return Ok(None),
    };
    let storage_id = match msg.get_bytes(2).and_then(|b| decode_reference(b).ok()) {
        Some(id) => id,
        None => return Ok(None),
    };

    let mut x_pt = 72.0f32;
    let mut y_pt = 72.0f32;
    let mut width_pt = 200.0f32;
    let mut height_pt = 96.0f32;
    let mut corner_radius_pt = 0.0f32;
    let mut wrap_mode = TextWrapMode::AroundBoundingBox { margin_pt: 12.0 };
    let mut style_id = None;
    let mut resolved_z = z_order;
    let mut bezier_path = None;
    let mut tail_arrow = false;

    if let Some(tsd_shape_b) = msg.get_bytes(1) {
        let tsd_shape = RawMessage::decode(tsd_shape_b)?;
        if let Ok(Some(bp)) = tsd_shape.get_str(98) {
            if !bp.is_empty() {
                bezier_path = Some(bp.to_string());
            }
        }
        tail_arrow = tsd_shape.get_bool(99).unwrap_or(false);
        if let Some(ps_b) = tsd_shape.get_bytes(3) {
            if let Ok(ps) = RawMessage::decode(ps_b) {
                corner_radius_pt = ps.get_f32(3).unwrap_or(0.0).max(0.0);
            }
        }
        let direct_style_id = tsd_shape
            .get_bytes(2)
            .and_then(|b| decode_reference(b).ok());
        if let Some(sd_b) = tsd_shape.get_bytes(1) {
            let sd = RawMessage::decode(sd_b)?;
            let nested_style_id = sd.get_bytes(2).and_then(|b| decode_reference(b).ok());
            style_id = direct_style_id.or(nested_style_id);

            let decode_drawable = |dr: &RawMessage,
                                   x_out: &mut f32,
                                   y_out: &mut f32,
                                   w_out: &mut f32,
                                   h_out: &mut f32,
                                   wrap_out: &mut TextWrapMode,
                                   z_out: &mut u32|
             -> Result<bool, ModelError> {
                let mut parsed_geom = false;
                if let Some(gm_b) = dr.get_bytes(1) {
                    if let Ok(gm) = RawMessage::decode(gm_b) {
                        if let (Some(pt_b), Some(sz_b)) = (gm.get_bytes(1), gm.get_bytes(2)) {
                            if let (Ok(pt), Ok(sz)) =
                                (RawMessage::decode(pt_b), RawMessage::decode(sz_b))
                            {
                                if let (Some(px), Some(py)) = (pt.get_f32(1), pt.get_f32(2)) {
                                    *x_out = px;
                                    *y_out = py;
                                    parsed_geom = true;
                                }
                                if let Some(pw) = sz.get_f32(1) {
                                    *w_out = pw.max(2.0);
                                }
                                if let Some(ph) = sz.get_f32(2) {
                                    *h_out = ph.max(1.0);
                                }
                            }
                        }
                    }
                }
                if let Some(wr_b) = dr.get_bytes(3).or_else(|| dr.get_bytes(4)) {
                    if let Ok(w) = TextWrapMode::decode_exterior_wrap(wr_b) {
                        *wrap_out = w;
                    }
                }
                if let Some(explicit_z) = dr.get_varint(15) {
                    *z_out = explicit_z as u32;
                }
                Ok(parsed_geom)
            };

            let parsed_direct = decode_drawable(
                &sd,
                &mut x_pt,
                &mut y_pt,
                &mut width_pt,
                &mut height_pt,
                &mut wrap_mode,
                &mut resolved_z,
            )?;
            if !parsed_direct {
                if let Some(dr_b) = sd.get_bytes(1) {
                    if let Ok(dr) = RawMessage::decode(dr_b) {
                        let _ = decode_drawable(
                            &dr,
                            &mut x_pt,
                            &mut y_pt,
                            &mut width_pt,
                            &mut height_pt,
                            &mut wrap_mode,
                            &mut resolved_z,
                        )?;
                    }
                }
            }
        }
    }

    let resolved_style = style_id
        .and_then(|sid| style_cache.get(&sid).cloned())
        .unwrap_or_default();

    let mut text = String::new();
    let mut para_runs = Vec::new();
    let mut char_runs = Vec::new();
    if let Some(st_obj) = all_objs.get(&storage_id) {
        if st_obj.primary_type() == Some(MSG_STORAGE) {
            if let Some(st_msg) = st_obj.primary_message() {
                for ch in st_msg.get_all_bytes(3) {
                    if let Ok(s) = std::str::from_utf8(ch) {
                        text.push_str(s);
                    }
                }
                if let Some(pb) = st_msg.get_bytes(5) {
                    para_runs = decode_object_attribute_table(pb)?;
                }
                if let Some(cb) = st_msg.get_bytes(8) {
                    char_runs = decode_object_attribute_table(cb)?;
                }
            }
        }
    }

    Ok(Some(FloatingShape {
        shape_id: shape_obj.id,
        style_id,
        storage_id,
        anchor,
        x_pt,
        y_pt,
        width_pt,
        height_pt,
        corner_radius_pt,
        padding_pt: resolved_style.padding_pt,
        fill_color: resolved_style.fill_color,
        stroke_color: resolved_style.stroke_color,
        stroke_width_pt: resolved_style.stroke_width_pt,
        has_shadow: resolved_style.has_shadow,
        wrap_mode,
        vertical_align: resolved_style.vertical_align,
        internal_columns: resolved_style.internal_columns,
        z_order: resolved_z,
        text,
        para_runs,
        char_runs,
        bezier_path,
        tail_arrow,
    }))
}

pub fn decode_all_floating_shapes(
    floating_drawables_id: Option<ObjectId>,
    attachment_runs: &[StyleRun],
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<Vec<FloatingShape>, ModelError> {
    let mut style_cache = BTreeMap::new();
    for (&oid, &obj) in all_objs {
        if obj.primary_type() == Some(MSG_SHAPE_STYLE) {
            if let Some(ds) = decode_shape_style(obj)? {
                style_cache.insert(oid, ds);
            }
        }
    }
    let raw_styles = style_cache.clone();
    for (&oid, ds) in &mut style_cache {
        let mut cur = ds.parent_id;
        let mut hops = 0usize;
        while let Some(pid) = cur {
            if pid == oid || hops >= 16 {
                break;
            }
            let Some(p) = raw_styles.get(&pid) else {
                break;
            };
            if ds.fill_color.is_none() {
                ds.fill_color = p.fill_color;
            }
            if ds.stroke_color.is_none() {
                ds.stroke_color = p.stroke_color;
                ds.stroke_width_pt = p.stroke_width_pt;
            }
            if ds.opacity.is_none() {
                ds.opacity = p.opacity;
            }
            if !ds.has_shadow {
                ds.has_shadow = p.has_shadow;
            }
            if !ds.has_explicit_padding && p.has_explicit_padding {
                ds.padding_pt = p.padding_pt;
                ds.has_explicit_padding = true;
            }
            if !ds.has_explicit_vertical_align && p.has_explicit_vertical_align {
                ds.vertical_align = p.vertical_align;
                ds.has_explicit_vertical_align = true;
            }
            cur = p.parent_id;
            hops += 1;
        }
        if let Some(op) = ds.opacity {
            if op < 0.999 {
                if let Some(ref mut fc) = ds.fill_color {
                    fc.a = ((fc.a as f32) * op).round().clamp(0.0, 255.0) as u8;
                }
                if let Some(ref mut sc) = ds.stroke_color {
                    sc.a = ((sc.a as f32) * op).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        if !ds.has_explicit_vertical_align && ds.fill_color.is_some() {
            ds.vertical_align = VerticalTextAlign::Middle;
        }
    }

    let mut out = Vec::new();
    let mut z = 0u32;

    let mut seen_ids = std::collections::BTreeSet::new();
    if let Some(fd_id) = floating_drawables_id {
        if let Some(fd_obj) = all_objs.get(&fd_id) {
            if fd_obj.primary_type() == Some(MSG_FLOATING_DRAWABLES) {
                if let Some(fd_msg) = fd_obj.primary_message() {
                    for grp_b in fd_msg.get_all_bytes(1) {
                        let grp = RawMessage::decode(grp_b)?;
                        let page_index = grp.get_varint(1).unwrap_or(0) as u32;
                        for tag in [3u32, 2u32, 4u32] {
                            for ref_b in grp.get_all_bytes(tag) {
                                let mut cand_ids = Vec::new();
                                if let Ok(sid) = decode_reference(ref_b) {
                                    if all_objs.contains_key(&sid) {
                                        cand_ids.push(sid);
                                    }
                                }
                                if cand_ids.is_empty() {
                                    if let Ok(sub) = RawMessage::decode(ref_b) {
                                        for sub_tag in [1u32, 2u32] {
                                            for sb in sub.get_all_bytes(sub_tag) {
                                                if let Ok(sid) = decode_reference(sb) {
                                                    if all_objs.contains_key(&sid) {
                                                        cand_ids.push(sid);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                for sid in cand_ids {
                                    if !seen_ids.insert(sid) {
                                        continue;
                                    }
                                    if let Some(sobj) = all_objs.get(&sid) {
                                        if let Some(sh) = decode_single_shape_info(
                                            sobj,
                                            ShapeAnchor::PageFloating { page_index },
                                            z,
                                            all_objs,
                                            &style_cache,
                                        )? {
                                            out.push(sh);
                                            z += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    for run in attachment_runs {
        if let Some(att_id) = run.style_id {
            if let Some(att_obj) = all_objs.get(&att_id) {
                if att_obj.primary_type() == Some(MSG_DRAWABLE_ATTACHMENT) {
                    if let Some(att_m) = att_obj.primary_message() {
                        if let Some(target_id) =
                            att_m.get_bytes(1).and_then(|b| decode_reference(b).ok())
                        {
                            if let Some(target_obj) = all_objs.get(&target_id) {
                                if target_obj.primary_type() == Some(MSG_SHAPE_INFO) {
                                    if let Some(mut sh) = decode_single_shape_info(
                                        target_obj,
                                        ShapeAnchor::TextAnchored {
                                            attachment_id: att_id,
                                            anchor_utf16: run.utf16_index,
                                        },
                                        z,
                                        all_objs,
                                        &style_cache,
                                    )? {
                                        if let Some(hx) = att_m.get_f32(3) {
                                            if hx > 0.0 {
                                                sh.x_pt = hx;
                                            }
                                        }
                                        if let Some(vy) = att_m.get_f32(5) {
                                            if vy > 0.0 {
                                                sh.y_pt = vy;
                                            }
                                        }
                                        out.push(sh);
                                        z += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut z_order_map: BTreeMap<ObjectId, u32> = BTreeMap::new();
    let zorder_id = all_objs
        .values()
        .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
        .and_then(|o| o.primary_message())
        .and_then(|m| m.get_bytes(20))
        .and_then(|b| decode_reference(b).ok())
        .or_else(|| {
            all_objs
                .values()
                .find(|o| o.primary_type() == Some(MSG_DRAWABLES_ZORDER))
                .map(|o| o.id)
        });
    if let Some(zid) = zorder_id {
        if let Some(zobj) = all_objs.get(&zid) {
            if let Some(zmsg) = zobj.primary_message() {
                for (idx, rb) in zmsg.get_all_bytes(1).into_iter().enumerate() {
                    if let Ok(did) = decode_reference(rb) {
                        z_order_map.entry(did).or_insert(idx as u32);
                    }
                }
            }
        }
    }
    if !z_order_map.is_empty() {
        for sh in &mut out {
            if let Some(&auth_z) = z_order_map.get(&sh.shape_id) {
                sh.z_order = auth_z;
            }
        }
        out.sort_by_key(|sh| (sh.z_order, sh.shape_id.0));
    }

    Ok(out)
}
