#![forbid(unsafe_code)]

use crate::{FloatingShape, ModelError, PagesDocument, ShapeAnchor, TextWrapMode};
use pgx2_container::ComponentSlot;
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{
    ColorRgba8, DrawableContent, DrawableFill, DrawableGraphicStyle, DrawableNode,
    DrawableSceneLayer, DrawableStroke, DrawableTransformSpec, DrawableWrapSpec, DropShadowSpec,
    ParametricPresetSpec, VectorPathSource, WrapFitMode, WrapSidePolicy,
};
use pgx2_image::{
    decode_image, probe_image_header, sniff_image_format, ImageError, ImageHeader, RasterImage,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedMediaAsset {
    pub archive_key: String,
    pub file_name: String,
    pub data_id: Option<u64>,
    pub is_preview: bool,
    pub byte_len: usize,
    pub header: ImageHeader,
}

impl PagesDocument {
    pub fn raw_media_bytes(&self, key_or_name: &str) -> Option<&[u8]> {
        if let Some(b) = self.package.raw_assets.get(key_or_name) {
            return Some(b.as_slice());
        }
        let data_prefixed = format!("Data/{}", key_or_name);
        if let Some(b) = self.package.raw_assets.get(&data_prefixed) {
            return Some(b.as_slice());
        }
        let base_only = key_or_name.rsplit('/').next().unwrap_or(key_or_name);
        for (k, v) in &self.package.raw_assets {
            if k.rsplit('/').next() == Some(base_only) {
                return Some(v.as_slice());
            }
        }
        None
    }

    pub fn probe_all_media_headers(
        &mut self,
        include_previews: bool,
        budget: &SecurityBudget,
    ) -> Result<Vec<EmbeddedMediaAsset>, ModelError> {
        budget.validate()?;
        let data_names = self.media_data_names().unwrap_or_default();
        let mut rev_ids: BTreeMap<String, u64> = BTreeMap::new();
        for (id, name) in data_names {
            rev_ids.insert(name, id);
        }

        let mut out = Vec::new();
        for (key, bytes) in &self.package.raw_assets {
            let is_preview = key.starts_with("preview") && key.ends_with(".jpg");
            let is_data = key.starts_with("Data/");
            if !(is_data || include_previews && is_preview) {
                if sniff_image_format(bytes).is_none() {
                    continue;
                }
                if !include_previews && is_preview {
                    continue;
                }
            }
            if sniff_image_format(bytes).is_none() {
                continue;
            }
            let header = probe_image_header(bytes, budget)?;
            let file_name = key.strip_prefix("Data/").unwrap_or(key).to_string();
            let data_id = rev_ids.get(&file_name).copied();
            out.push(EmbeddedMediaAsset {
                archive_key: key.clone(),
                file_name,
                data_id,
                is_preview,
                byte_len: bytes.len(),
                header,
            });
        }
        out.sort_by(|a, b| a.archive_key.cmp(&b.archive_key));
        Ok(out)
    }

    pub fn decode_media_raster(
        &self,
        key_or_name: &str,
        budget: &SecurityBudget,
    ) -> Result<RasterImage, ModelError> {
        budget.validate()?;
        let bytes = self
            .raw_media_bytes(key_or_name)
            .ok_or(ModelError::Image(ImageError::UnrecognizedSignature))?;
        Ok(decode_image(bytes, budget)?)
    }

    pub fn drawable_scene(&mut self) -> Result<DrawableSceneLayer, ModelError> {
        let inline_img_ids: std::collections::BTreeSet<_> = self
            .inline_images()?
            .into_iter()
            .map(|im| im.image_id)
            .collect();
        let floating_shape_ids: std::collections::BTreeSet<_> = self
            .floating_shapes()
            .unwrap_or_default()
            .into_iter()
            .map(|sh| sh.shape_id)
            .collect();
        let setup = self.page_setup().ok();
        let data_names = self.media_data_names().unwrap_or_default();
        for comp in ["Index/Document.iwa", "Index/DocumentStylesheet.iwa"] {
            if let Some(slot) = self.package.iwa_components.get_mut(comp) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let mut combined_objs = Vec::new();
        for comp in ["Index/Document.iwa", "Index/DocumentStylesheet.iwa"] {
            if let Some(ComponentSlot::Decoded { objects, .. }) =
                self.package.iwa_components.get(comp)
            {
                combined_objs.extend(objects.iter().cloned());
            }
        }
        if combined_objs.is_empty() {
            return Err(ModelError::NotPagesDocument);
        }
        let mut h_rel_margin_targets = std::collections::BTreeSet::new();
        for obj in &combined_objs {
            if obj.primary_type() == Some(crate::MSG_DRAWABLE_ATTACHMENT) {
                if let Some(am) = obj.primary_message() {
                    if am.get_varint(2) == Some(1) {
                        if let Some(tid) = am
                            .get_bytes(1)
                            .and_then(|b| pgx2_wire::decode_reference(b).ok())
                        {
                            h_rel_margin_targets.insert(tid);
                        }
                    }
                }
            }
        }
        let mut scene = DrawableSceneLayer::decode_from_iwa_objects(&combined_objs)?;
        if let Some(ref st) = setup {
            let lm = st.left_margin_pt;
            if lm > 0.5 && !h_rel_margin_targets.is_empty() {
                fn shift_node_x(node: &mut DrawableNode, dx: f32) {
                    node.transform.frame.min_x += dx;
                    node.transform.frame.max_x += dx;
                    if let DrawableContent::Group { children } = &mut node.content {
                        for ch in children {
                            shift_node_x(ch, dx);
                        }
                    }
                }
                for n in &mut scene.nodes {
                    if h_rel_margin_targets.contains(&n.id) {
                        shift_node_x(n, lm);
                    }
                }
            }
        }
        resolve_media_names(&mut scene.nodes, &data_names);
        if !inline_img_ids.is_empty() {
            scene.nodes.retain(|n| !inline_img_ids.contains(&n.id));
        }
        if !floating_shape_ids.is_empty() {
            scene.nodes.retain(|n| {
                if !floating_shape_ids.contains(&n.id) {
                    return true;
                }
                matches!(
                    n.style.fill,
                    DrawableFill::LinearGradient { .. }
                        | DrawableFill::RadialGradient { .. }
                        | DrawableFill::ImageFill { .. }
                ) || n.transform.rotation_deg.abs() > 0.1
                    || n.style.reflection.is_some()
                    || n.ext.blend_mode != pgx2_drawable::ExtendedBlendMode::Normal
                    || n.ext.start_line_end.is_some()
                    || n.ext.end_line_end.is_some()
                    || n.ext.caption_meta.is_some()
            });
        }
        Ok(scene)
    }

    /// Returns paragraph-relative vertical anchoring metadata `(anchor_utf16, v_offset_pt)`
    /// for `TSWP.DrawableAttachmentArchive` (`2003`) targets whose `v_rel == 0`.
    #[doc(hidden)]
    pub fn anchored_drawable_para_offsets(
        &mut self,
    ) -> Result<BTreeMap<pgx2_wire::ObjectId, (u32, f32)>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let para_styles = self.paragraph_styles().unwrap_or_default();
        let style_fs: BTreeMap<pgx2_wire::ObjectId, f32> = para_styles
            .into_iter()
            .map(|s| (s.id, s.font_size_pt))
            .collect();
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut by_id = BTreeMap::new();
        for o in doc_objs.iter() {
            by_id.insert(o.id, o);
        }
        let mut out = BTreeMap::new();
        for run in &snap.attachment_runs {
            let Some(att_id) = run.style_id else {
                continue;
            };
            let Some(att) = by_id.get(&att_id) else {
                continue;
            };
            if att.primary_type() != Some(crate::MSG_DRAWABLE_ATTACHMENT) {
                continue;
            }
            let Some(am) = att.primary_message() else {
                continue;
            };
            if am.get_varint(4) == Some(0) {
                if let Some(tid) = am
                    .get_bytes(1)
                    .and_then(|b| pgx2_wire::decode_reference(b).ok())
                {
                    let raw_v_off = am.get_f32(5).filter(|v| v.is_finite()).unwrap_or(0.0);
                    let _ = am.get_f32(3).filter(|v| v.is_finite());
                    let para_fs = snap
                        .para_runs
                        .iter()
                        .rev()
                        .find(|r| r.utf16_index <= run.utf16_index && r.style_id.is_some())
                        .and_then(|r| r.style_id)
                        .and_then(|sid| style_fs.get(&sid).copied())
                        .unwrap_or(10.5);
                    let local_min_y = by_id
                        .get(&tid)
                        .and_then(|to| to.primary_message())
                        .and_then(|tm| {
                            let dr_b = tm.get_bytes(1)?;
                            let dr = pgx2_wire::RawMessage::decode(dr_b).ok()?;
                            let geom_b = dr.get_bytes(1).and_then(|b| {
                                let m = pgx2_wire::RawMessage::decode(b).ok()?;
                                if m.get_bytes(2).is_some() {
                                    Some(b)
                                } else {
                                    None
                                }
                            });
                            let g = if let Some(gb) = geom_b {
                                pgx2_wire::RawMessage::decode(gb).ok()?
                            } else {
                                let inner_dr =
                                    pgx2_wire::RawMessage::decode(dr.get_bytes(1)?).ok()?;
                                pgx2_wire::RawMessage::decode(inner_dr.get_bytes(1)?).ok()?
                            };
                            let pt = pgx2_wire::RawMessage::decode(g.get_bytes(1)?).ok()?;
                            pt.get_f32(2).filter(|v| v.is_finite())
                        })
                        .unwrap_or(raw_v_off);
                    let stroke_overhang = (local_min_y - raw_v_off).clamp(0.0, 4.0);
                    let v_off = raw_v_off + stroke_overhang + para_fs * 0.50;
                    out.insert(tid, (run.utf16_index, v_off));
                }
            }
        }
        Ok(out)
    }

    pub fn combined_drawable_scene(&mut self) -> Result<DrawableSceneLayer, ModelError> {
        let mut scene = self.drawable_scene()?;
        let existing_ids: std::collections::BTreeSet<_> =
            scene.nodes.iter().map(|n| n.id).collect();
        let floating = self.floating_shapes()?;
        for sh in &floating {
            if existing_ids.contains(&sh.shape_id) {
                continue;
            }
            scene.push_node(floating_shape_to_drawable_node(sh));
        }
        Ok(scene)
    }

    pub fn upsert_drawable_node(&mut self, node: DrawableNode) -> Result<(), ModelError> {
        let mut tmp = DrawableSceneLayer::new();
        tmp.push_node(node);
        let objs = tmp.encode_to_iwa_objects();
        self.upsert_document_objects(objs)
    }

    pub fn upsert_drawable_scene(&mut self, scene: &DrawableSceneLayer) -> Result<(), ModelError> {
        let objs = scene.encode_to_iwa_objects();
        self.upsert_document_objects(objs)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_floating_image(
        &mut self,
        asset_name: &str,
        data_id: u64,
        page_index: u32,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
        z_order: u32,
    ) -> Result<pgx2_wire::ObjectId, ModelError> {
        let img_id = self.allocate_object_id()?;
        let media = pgx2_drawable::RasterMediaSpec::new(asset_name, data_id);
        let node = DrawableNode::new(
            img_id,
            DrawableTransformSpec::from_xywh(x_pt, y_pt, width_pt.max(8.0), height_pt.max(8.0)),
            DrawableContent::RasterMedia(media),
        )
        .with_page_and_z(page_index, z_order)
        .with_style(DrawableGraphicStyle {
            fill: DrawableFill::None,
            stroke: None,
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        })
        .with_wrap(DrawableWrapSpec::none_overlay())
        .with_accessibility_description(asset_name);
        self.upsert_drawable_node(node)?;
        Ok(img_id)
    }

    pub fn has_decoded_drawables_fast(&self) -> bool {
        if let Some(ComponentSlot::Decoded { objects, .. }) =
            self.package.iwa_components.get("Index/Document.iwa")
        {
            return objects.iter().any(|o| {
                matches!(
                    o.primary_type(),
                    Some(
                        pgx2_drawable::MSG_TSD_SHAPE
                            | pgx2_drawable::MSG_TSD_IMAGE
                            | pgx2_drawable::MSG_TSD_MOVIE
                            | pgx2_drawable::MSG_TSD_GROUP
                            | pgx2_drawable::MSG_TSD_CONNECTION_LINE
                    )
                )
            });
        }
        true
    }
}

pub fn floating_shape_to_drawable_node(sh: &FloatingShape) -> DrawableNode {
    let page_index = match sh.anchor {
        ShapeAnchor::PageFloating { page_index } => page_index,
        ShapeAnchor::TextAnchored { .. } => 0,
    };
    let fill = match sh.fill_color {
        Some(c) => DrawableFill::Solid(ColorRgba8::rgba(c.r, c.g, c.b, c.a)),
        None => DrawableFill::None,
    };
    let stroke = sh.stroke_color.and_then(|c| {
        if sh.stroke_width_pt > 0.0 {
            Some(DrawableStroke::solid(
                ColorRgba8::rgba(c.r, c.g, c.b, c.a),
                sh.stroke_width_pt,
            ))
        } else {
            None
        }
    });
    let shadow = if sh.has_shadow {
        Some(DropShadowSpec::default())
    } else {
        None
    };
    let wrap = match sh.wrap_mode {
        TextWrapMode::NoneOverlay => DrawableWrapSpec::none_overlay(),
        TextWrapMode::AroundBoundingBox { margin_pt } => DrawableWrapSpec {
            fit_mode: WrapFitMode::AroundBoundingBox,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt,
        },
        TextWrapMode::AroundContour { margin_pt } => DrawableWrapSpec::contour(margin_pt),
        TextWrapMode::AroundAlphaChannel {
            margin_pt,
            alpha_threshold,
        } => DrawableWrapSpec::alpha_channel(margin_pt, alpha_threshold),
        TextWrapMode::AboveAndBelow { margin_pt } => DrawableWrapSpec {
            fit_mode: WrapFitMode::AboveAndBelow,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt,
        },
    };

    DrawableNode::new(
        sh.shape_id,
        DrawableTransformSpec::from_xywh(sh.x_pt, sh.y_pt, sh.width_pt, sh.height_pt),
        DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(
                sh.corner_radius_pt,
            )),
            text_caption: sh.text.clone(),
        },
    )
    .with_page_and_z(page_index, sh.z_order)
    .with_style(DrawableGraphicStyle {
        fill,
        stroke,
        opacity: 1.0,
        shadow,
        reflection: None,
        text_inset_ltrb_pt: sh.padding_pt,
    })
    .with_wrap(wrap)
}

fn resolve_media_names(nodes: &mut [DrawableNode], data_names: &BTreeMap<u64, String>) {
    for n in nodes {
        if let DrawableFill::ImageFill { asset_name, .. } = &mut n.style.fill {
            let data_id = n
                .ext
                .image_fill_extra
                .as_ref()
                .and_then(|e| e.data_id)
                .or_else(|| DrawableFill::parse_image_data_id(asset_name));
            if let Some(did) = data_id {
                if let Some(name) = data_names.get(&did) {
                    *asset_name = name.clone();
                }
            }
        }
        match &mut n.content {
            DrawableContent::RasterMedia(media) => {
                if media.asset_name.is_empty() && media.data_id != 0 {
                    if let Some(name) = data_names.get(&media.data_id) {
                        media.asset_name = name.clone();
                    }
                }
                if media.svg_asset_name().is_none() {
                    if let Some(svg_id) = media.svg_data_id() {
                        if let Some(name) = data_names.get(&svg_id) {
                            media.extra_mut().svg_asset_name = Some(name.clone());
                        }
                    }
                }
            }
            DrawableContent::Group { children } => {
                resolve_media_names(children, data_names);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_drawable::{ImageFillExtra, ImageFillTechnique, RasterMediaSpec};
    use pgx2_wire::ObjectId;

    #[test]
    fn resolve_media_names_populates_image_fill_svg_ref_and_nested_group_media() {
        let mut shape = DrawableNode::new(
            ObjectId(1),
            DrawableTransformSpec::from_xywh(0.0, 0.0, 100.0, 100.0),
            DrawableContent::VectorShape {
                path_source: VectorPathSource::default(),
                text_caption: String::new(),
            },
        );
        shape.style.fill = DrawableFill::ImageFill {
            asset_name: "__pgx2_data_id:42".to_string(),
            technique: ImageFillTechnique::Tile,
            tint: None,
            scale: 1.0,
        };
        shape.ext.image_fill_extra = Some(ImageFillExtra {
            data_id: Some(42),
            fill_size_pt: Some((64.0, 64.0)),
            reference_color: None,
        });

        let mut svg_media = RasterMediaSpec::new("", 0);
        svg_media.extra_mut().svg_data_id = Some(88);
        let svg_node = DrawableNode::new(
            ObjectId(2),
            DrawableTransformSpec::from_xywh(0.0, 0.0, 40.0, 40.0),
            DrawableContent::RasterMedia(svg_media),
        );

        let group = DrawableNode::new(
            ObjectId(3),
            DrawableTransformSpec::from_xywh(0.0, 0.0, 100.0, 100.0),
            DrawableContent::Group {
                children: vec![shape, svg_node],
            },
        );
        let mut nodes = vec![group];
        let mut names = BTreeMap::new();
        names.insert(42, "tile-pattern.png".to_string());
        names.insert(88, "icon.svg".to_string());

        resolve_media_names(&mut nodes, &names);
        if let DrawableContent::Group { children } = &nodes[0].content {
            match &children[0].style.fill {
                DrawableFill::ImageFill { asset_name, .. } => {
                    assert_eq!(asset_name, "tile-pattern.png");
                }
                other => panic!("expected ImageFill, got {:?}", other),
            }
            match &children[1].content {
                DrawableContent::RasterMedia(rm) => {
                    assert_eq!(rm.svg_asset_name(), Some("icon.svg"));
                }
                other => panic!("expected RasterMedia, got {:?}", other),
            }
        } else {
            panic!("expected Group");
        }
    }
}
