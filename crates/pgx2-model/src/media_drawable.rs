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

/// Represents `EmbeddedMediaAsset` (embedded media asset) in `media_drawable`.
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
    /// Executes `raw_media_bytes` on `PagesDocument`.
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

    /// Executes `probe_all_media_headers` on `PagesDocument`.
    pub fn probe_all_media_headers(
        &mut self,
        include_previews: bool,
        budget: &SecurityBudget,
    ) -> Result<Vec<EmbeddedMediaAsset>, ModelError> {
        let data_names = self.media_data_names().unwrap_or_default();
        let mut rev_ids: BTreeMap<String, u64> = BTreeMap::new();
        for (id, name) in data_names {
            rev_ids.insert(name, id);
        }

        let mut out = Vec::new();
        for (key, bytes) in &self.package.raw_assets {
            let is_preview = key.starts_with("preview") && key.ends_with(".jpg");
            let is_data = key.starts_with("Data/");
            if !is_data && !(include_previews && is_preview) {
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

    /// Executes `decode_media_raster` on `PagesDocument`.
    pub fn decode_media_raster(
        &self,
        key_or_name: &str,
        budget: &SecurityBudget,
    ) -> Result<RasterImage, ModelError> {
        let bytes = self
            .raw_media_bytes(key_or_name)
            .ok_or(ModelError::Image(ImageError::UnrecognizedSignature))?;
        Ok(decode_image(bytes, budget)?)
    }

    /// Executes `drawable_scene` on `PagesDocument`.
    pub fn drawable_scene(&mut self) -> Result<DrawableSceneLayer, ModelError> {
        let inline_img_ids: std::collections::BTreeSet<_> = self
            .inline_images()?
            .into_iter()
            .map(|im| im.image_id)
            .collect();
        let data_names = self.media_data_names().unwrap_or_default();
        let doc_slot = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?;
        let objs = doc_slot.ensure_decoded()?;
        let mut scene = DrawableSceneLayer::decode_from_iwa_objects(objs)?;
        fn resolve_media_names(nodes: &mut [DrawableNode], data_names: &BTreeMap<u64, String>) {
            for n in nodes {
                match &mut n.content {
                    DrawableContent::RasterMedia(media) => {
                        if media.asset_name.is_empty() && media.data_id != 0 {
                            if let Some(name) = data_names.get(&media.data_id) {
                                media.asset_name = name.clone();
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
        resolve_media_names(&mut scene.nodes, &data_names);
        if !inline_img_ids.is_empty() {
            scene.nodes.retain(|n| !inline_img_ids.contains(&n.id));
        }
        Ok(scene)
    }

    /// Executes `combined_drawable_scene` on `PagesDocument`.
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

    /// Executes `upsert_drawable_node` on `PagesDocument`.
    pub fn upsert_drawable_node(&mut self, node: DrawableNode) -> Result<(), ModelError> {
        let mut tmp = DrawableSceneLayer::new();
        tmp.push_node(node);
        let objs = tmp.encode_to_iwa_objects();
        self.upsert_document_objects(objs)
    }

    /// Executes `upsert_drawable_scene` on `PagesDocument`.
    pub fn upsert_drawable_scene(&mut self, scene: &DrawableSceneLayer) -> Result<(), ModelError> {
        let objs = scene.encode_to_iwa_objects();
        self.upsert_document_objects(objs)
    }

    /// Executes `register_floating_image` on `PagesDocument`.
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
        let node = DrawableNode {
            id: img_id,
            page_index,
            z_order,
            transform: DrawableTransformSpec::from_xywh(
                x_pt,
                y_pt,
                width_pt.max(8.0),
                height_pt.max(8.0),
            ),
            style: DrawableGraphicStyle {
                fill: DrawableFill::None,
                stroke: None,
                opacity: 1.0,
                shadow: None,
                reflection: None,
                text_inset_ltrb_pt: [0.0; 4],
            },
            wrap: DrawableWrapSpec::none_overlay(),
            accessibility_description: asset_name.to_string(),
            locked: false,
            content: DrawableContent::RasterMedia(media),
        };
        self.upsert_drawable_node(node)?;
        Ok(img_id)
    }

    /// Returns whether `PagesDocument` satisfies `has_decoded_drawables_fast`.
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
                            | pgx2_drawable::MSG_TSD_GROUP
                            | pgx2_drawable::MSG_TSD_CONNECTION_LINE
                    )
                )
            });
        }
        true
    }
}

/// Computes or performs `floating_shape_to_drawable_node` in `media_drawable`.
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

    DrawableNode {
        id: sh.shape_id,
        page_index,
        z_order: sh.z_order,
        transform: DrawableTransformSpec::from_xywh(sh.x_pt, sh.y_pt, sh.width_pt, sh.height_pt),
        style: DrawableGraphicStyle {
            fill,
            stroke,
            opacity: 1.0,
            shadow,
            reflection: None,
            text_inset_ltrb_pt: sh.padding_pt,
        },
        wrap,
        accessibility_description: String::new(),
        locked: false,
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(
                sh.corner_radius_pt,
            )),
            text_caption: sh.text.clone(),
        },
    }
}
