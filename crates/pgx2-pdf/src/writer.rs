#![forbid(unsafe_code)]

//! ISO 32000-1 PDF 1.7 document writer orchestrating per-family TrueType subsets,
//! unified table rendering, Type 3 gradients, vector drawables, hierarchical outlines,
//! and comment annotations.

use crate::content_stream::PdfContentStream;
use crate::font_cmap::PdfFontTable;
use crate::objects::{PdfDocumentBuilder, PdfError, PdfObjId, PdfObjectBody, PdfValue};
use crate::shape_effects::{
    build_gradient_function, emit_pdf_floating_shape_geometry, emit_pdf_image_fill_with_technique,
    emit_pdf_reflection_bands, emit_pdf_soft_drop_shadow,
};
use crate::table_render::emit_pdf_table_slice;
use pgx2_contracts::{Affine2DQ26, SecurityBudget};
use pgx2_drawable::{
    solve_connector_route, BezierPath, ColorRgba8, DrawableContent, DrawableFill, DrawableNode,
    DrawableStroke, FillRule, GradientStop, RectF32,
};
use pgx2_image::{decode_base64, decode_image, RasterImage};
use pgx2_layout::{InlineSegment, PagePrimitive, PageScene, PositionedLine, SceneGraph};
use pgx2_model::{
    CommentScope, CommentSpan, HyperlinkSpan, MasterBorderOrnament, TextAlignment, TocLeaderKind,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PdfExportConfig {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub compress_streams: bool,
    pub include_outlines: bool,
    pub include_hyperlinks: bool,
    pub embedded_truetype_font: Option<Vec<u8>>,
    pub embedded_bold_truetype_font: Option<Vec<u8>>,
}

impl Default for PdfExportConfig {
    fn default() -> Self {
        Self {
            title: "Pages Document".to_string(),
            author: "pgx2 Pure-Rust Engine".to_string(),
            subject: "ISO 32000-1 PDF 1.7 Export".to_string(),
            compress_streams: true,
            include_outlines: true,
            include_hyperlinks: true,
            embedded_truetype_font: None,
            embedded_bold_truetype_font: None,
        }
    }
}

impl PdfExportConfig {
    /// Sets the PDF `/Info /Title` metadata string.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets the PDF `/Info /Author` metadata string.
    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }

    /// Sets the PDF `/Info /Subject` metadata string.
    pub fn with_subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = subject.into();
        self
    }

    /// Enables or disables Flate stream compression for content and font streams.
    pub fn with_compress_streams(mut self, enabled: bool) -> Self {
        self.compress_streams = enabled;
        self
    }

    /// Enables or disables hierarchical heading outline bookmarks.
    pub fn with_include_outlines(mut self, enabled: bool) -> Self {
        self.include_outlines = enabled;
        self
    }

    /// Enables or disables clickable URI hyperlink annotations.
    pub fn with_include_hyperlinks(mut self, enabled: bool) -> Self {
        self.include_hyperlinks = enabled;
        self
    }

    /// Embeds a regular-weight TrueType font face subset into the exported PDF.
    pub fn with_embedded_truetype_font(mut self, font_bytes: Vec<u8>) -> Self {
        self.embedded_truetype_font = Some(font_bytes);
        self
    }

    /// Embeds a separate bold-weight TrueType font face subset into the exported PDF.
    pub fn with_embedded_bold_font(mut self, font_bytes: Vec<u8>) -> Self {
        self.embedded_bold_truetype_font = Some(font_bytes);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfExportStats {
    pub pdf_bytes: usize,
    pub page_count: usize,
    pub indirect_objects: usize,
    pub deduped_stream_hits: usize,
    pub unique_unicode_cids: usize,
    pub link_annotations: usize,
    pub outline_bookmarks: usize,
}

#[inline]
fn css_color(hex: &str, fallback: ColorRgba8) -> ColorRgba8 {
    let t = hex.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("transparent") {
        return ColorRgba8::TRANSPARENT;
    }
    ColorRgba8::from_hex(t).unwrap_or(fallback)
}

/// Per-page PDF resource collector for XObjects, shadings, ExtGState alpha dictionaries, and annotations.
pub(crate) struct PageResourceCollector {
    xobjects: Vec<(String, PdfObjId)>,
    shadings: Vec<(String, PdfObjId)>,
    ext_gstates: Vec<(String, PdfObjId)>,
    alpha_gs_map: BTreeMap<u8, String>,
    annots: Vec<PdfObjId>,
    link_annot_count: usize,
}

impl PageResourceCollector {
    fn new() -> Self {
        Self {
            xobjects: Vec::new(),
            shadings: Vec::new(),
            ext_gstates: Vec::new(),
            alpha_gs_map: BTreeMap::new(),
            annots: Vec::new(),
            link_annot_count: 0,
        }
    }

    pub(crate) fn ensure_opacity_gs(
        &mut self,
        doc: &mut PdfDocumentBuilder,
        alpha_u8: u8,
        budget: &SecurityBudget,
    ) -> Result<Option<String>, PdfError> {
        if alpha_u8 >= 254 {
            return Ok(None);
        }
        if let Some(existing) = self.alpha_gs_map.get(&alpha_u8) {
            return Ok(Some(existing.clone()));
        }
        let name = format!("GS{}", self.ext_gstates.len() + 1);
        let a_f = (alpha_u8 as f32) / 255.0;
        let gs_id = doc.add_value(
            PdfValue::Dict(vec![
                ("Type".to_string(), PdfValue::name("ExtGState")),
                ("ca".to_string(), PdfValue::Real(a_f)),
                ("CA".to_string(), PdfValue::Real(a_f)),
            ]),
            budget,
        )?;
        self.alpha_gs_map.insert(alpha_u8, name.clone());
        self.ext_gstates.push((name.clone(), gs_id));
        Ok(Some(name))
    }

    fn register_linear_shading(
        &mut self,
        doc: &mut PdfDocumentBuilder,
        page_h_pt: f32,
        rect_topdown: RectF32,
        angle_deg: f32,
        stops: &[GradientStop],
        budget: &SecurityBudget,
    ) -> Result<String, PdfError> {
        let rad = angle_deg.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let cx = 0.5 * (rect_topdown.min_x + rect_topdown.max_x);
        let cy_top = 0.5 * (rect_topdown.min_y + rect_topdown.max_y);
        let hw = 0.5 * rect_topdown.width().max(1.0);
        let hh = 0.5 * rect_topdown.height().max(1.0);
        let reach = hw * cos_a.abs() + hh * sin_a.abs();

        let x0 = cx - cos_a * reach;
        let y0 = page_h_pt - (cy_top - sin_a * reach);
        let x1 = cx + cos_a * reach;
        let y1 = page_h_pt - (cy_top + sin_a * reach);

        let fn_id = build_gradient_function(
            doc,
            stops,
            ColorRgba8::PAGES_SKY_LIGHT,
            ColorRgba8::PAGES_BLUE,
            budget,
        )?;
        let sh_id = doc.add_value(
            PdfValue::Dict(vec![
                ("ShadingType".to_string(), PdfValue::Int(2)),
                ("ColorSpace".to_string(), PdfValue::name("DeviceRGB")),
                ("Coords".to_string(), PdfValue::rect(x0, y0, x1, y1)),
                ("Function".to_string(), PdfValue::Ref(fn_id)),
                (
                    "Extend".to_string(),
                    PdfValue::Array(vec![PdfValue::Bool(true), PdfValue::Bool(true)]),
                ),
            ]),
            budget,
        )?;
        let name = format!("Sh{}", self.shadings.len() + 1);
        self.shadings.push((name.clone(), sh_id));
        Ok(name)
    }

    #[allow(clippy::too_many_arguments)]
    fn register_radial_shading(
        &mut self,
        doc: &mut PdfDocumentBuilder,
        page_h_pt: f32,
        rect_topdown: RectF32,
        center_norm: pgx2_drawable::PointF32,
        focal_norm: pgx2_drawable::PointF32,
        radius_scale: f32,
        stops: &[GradientStop],
        budget: &SecurityBudget,
    ) -> Result<String, PdfError> {
        let w = rect_topdown.width().max(1.0);
        let h = rect_topdown.height().max(1.0);
        let fx = rect_topdown.min_x + focal_norm.x * w;
        let fy = page_h_pt - (rect_topdown.min_y + focal_norm.y * h);
        let cx = rect_topdown.min_x + center_norm.x * w;
        let cy = page_h_pt - (rect_topdown.min_y + center_norm.y * h);
        let r1 = (w.hypot(h) * radius_scale.max(0.05)).max(1.0);

        let fn_id = build_gradient_function(
            doc,
            stops,
            ColorRgba8::WHITE,
            ColorRgba8::PAGES_BLUE,
            budget,
        )?;
        let sh_id = doc.add_value(
            PdfValue::Dict(vec![
                ("ShadingType".to_string(), PdfValue::Int(3)),
                ("ColorSpace".to_string(), PdfValue::name("DeviceRGB")),
                (
                    "Coords".to_string(),
                    PdfValue::Array(vec![
                        PdfValue::Real(fx),
                        PdfValue::Real(fy),
                        PdfValue::Real(0.0),
                        PdfValue::Real(cx),
                        PdfValue::Real(cy),
                        PdfValue::Real(r1),
                    ]),
                ),
                ("Function".to_string(), PdfValue::Ref(fn_id)),
                (
                    "Extend".to_string(),
                    PdfValue::Array(vec![PdfValue::Bool(true), PdfValue::Bool(true)]),
                ),
            ]),
            budget,
        )?;
        let name = format!("Sh{}", self.shadings.len() + 1);
        self.shadings.push((name.clone(), sh_id));
        Ok(name)
    }

    fn register_raster_image(
        &mut self,
        doc: &mut PdfDocumentBuilder,
        img: &RasterImage,
        budget: &SecurityBudget,
    ) -> Result<String, PdfError> {
        let pixel_count = (img.width as usize) * (img.height as usize);
        let mut rgb = Vec::with_capacity(pixel_count * 3);
        let mut alpha = if img.has_alpha {
            Vec::with_capacity(pixel_count)
        } else {
            Vec::new()
        };
        for px in img.rgba.as_chunks::<4>().0 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
            if img.has_alpha {
                alpha.push(px[3]);
            }
        }

        let smask_id: Option<PdfObjId> = if img.has_alpha {
            let sm_dict = vec![
                ("Type".to_string(), PdfValue::name("XObject")),
                ("Subtype".to_string(), PdfValue::name("Image")),
                ("Width".to_string(), PdfValue::Int(img.width as i64)),
                ("Height".to_string(), PdfValue::Int(img.height as i64)),
                ("ColorSpace".to_string(), PdfValue::name("DeviceGray")),
                ("BitsPerComponent".to_string(), PdfValue::Int(8)),
            ];
            Some(doc.add_deduped_stream(
                0x534D_4153_4B00_0000 ^ ((img.width as u64) << 32) ^ (img.height as u64),
                sm_dict,
                alpha,
                false,
                budget,
            )?)
        } else {
            None
        };

        let mut img_dict = vec![
            ("Type".to_string(), PdfValue::name("XObject")),
            ("Subtype".to_string(), PdfValue::name("Image")),
            ("Width".to_string(), PdfValue::Int(img.width as i64)),
            ("Height".to_string(), PdfValue::Int(img.height as i64)),
            ("ColorSpace".to_string(), PdfValue::name("DeviceRGB")),
            ("BitsPerComponent".to_string(), PdfValue::Int(8)),
        ];
        if let Some(sm) = smask_id {
            img_dict.push(("SMask".to_string(), PdfValue::Ref(sm)));
        }
        let salt = 0x494D_4752_4742_0000
            ^ ((img.width as u64) << 32)
            ^ (img.height as u64)
            ^ smask_id.map(|s| (s.0 as u64) << 16).unwrap_or(0);
        let xobj_id = doc.add_deduped_stream(salt, img_dict, rgb, false, budget)?;
        let name = format!("Im{}", self.xobjects.len() + 1);
        self.xobjects.push((name.clone(), xobj_id));
        Ok(name)
    }

    fn push_link_annot(&mut self, id: PdfObjId) {
        self.annots.push(id);
        self.link_annot_count += 1;
    }

    fn push_text_annot(&mut self, id: PdfObjId) {
        self.annots.push(id);
    }
}

pub fn export_scene_to_pdf17(
    scene: &SceneGraph,
    hyperlinks: &[HyperlinkSpan],
    cfg: &PdfExportConfig,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, PdfExportStats), PdfError> {
    export_scene_to_pdf17_with_comments(
        scene,
        hyperlinks,
        &[],
        cfg,
        cfg.embedded_bold_truetype_font.as_deref(),
        budget,
    )
}

/// Exports a paginated scene to PDF 1.7 with optional bold TrueType font and document comment
/// `/Annot /Subtype /Text` annotations anchored at their document coordinates.
#[doc(hidden)]
pub fn export_scene_to_pdf17_with_comments(
    scene: &SceneGraph,
    hyperlinks: &[HyperlinkSpan],
    comments: &[CommentSpan],
    cfg: &PdfExportConfig,
    bold_truetype_font: Option<&[u8]>,
    budget: &SecurityBudget,
) -> Result<(Vec<u8>, PdfExportStats), PdfError> {
    budget.validate()?;
    if scene.pages.is_empty() {
        return Err(PdfError::EmptyScene);
    }

    let mut doc = PdfDocumentBuilder::new(cfg.compress_streams);
    let catalog_id = doc.reserve_id(budget)?;
    let pages_root_id = doc.reserve_id(budget)?;

    let mut page_ids: Vec<PdfObjId> = Vec::with_capacity(scene.pages.len());
    for _ in &scene.pages {
        page_ids.push(doc.reserve_id(budget)?);
    }

    let scene_registry = scene.pages.iter().find_map(|p| p.font_registry.as_ref());
    let scene_regular = scene.pages.iter().find_map(|p| p.shaping_face.as_ref());
    let scene_bold = scene
        .pages
        .iter()
        .find_map(|p| p.bold_shaping_face.as_ref());
    let mut fonts = PdfFontTable::for_scene(
        scene_registry,
        scene_regular,
        scene_bold,
        cfg.embedded_truetype_font.as_deref(),
        bold_truetype_font,
        budget,
    );

    let mut sorted_comments: Vec<&CommentSpan> = comments.iter().collect();
    sorted_comments.sort_by_key(|c| (c.utf16_start, c.utf16_end, c.comment_id.0));
    let mut emitted_comments: BTreeSet<u64> = BTreeSet::new();

    let mut media_cache: BTreeMap<String, RasterImage> = BTreeMap::new();
    let mut total_link_annots = 0usize;

    let mut per_page_streams: Vec<(PdfObjId, PageResourceCollector, f32, f32)> =
        Vec::with_capacity(scene.pages.len());

    for (p_idx, page) in scene.pages.iter().enumerate() {
        let pw_pt = page.width.to_f32().max(36.0);
        let ph_pt = page.height.to_f32().max(36.0);
        let mut cs = PdfContentStream::new(ph_pt);
        let mut res = PageResourceCollector::new();

        emit_single_page_pdf(
            &mut doc,
            &mut cs,
            &mut res,
            &mut fonts,
            &mut media_cache,
            page,
            &page_ids,
            hyperlinks,
            &sorted_comments,
            &mut emitted_comments,
            cfg,
            budget,
        )?;

        total_link_annots += res.link_annot_count;
        let stream_bytes = cs.into_bytes();
        let content_id = doc.add_stream(Vec::new(), stream_bytes, false, budget)?;
        let _ = p_idx;
        per_page_streams.push((content_id, res, pw_pt, ph_pt));
    }

    if !sorted_comments.is_empty() && emitted_comments.len() < sorted_comments.len() {
        emit_unanchored_comment_annotations(
            &mut doc,
            &mut per_page_streams,
            &sorted_comments,
            &mut emitted_comments,
            budget,
        )?;
    }

    let font_dict_entries = fonts.register_pdf_font_resources(
        &mut doc,
        cfg.embedded_truetype_font.as_deref(),
        budget,
    )?;
    let shared_font_dict_id = doc.add_value(PdfValue::Dict(font_dict_entries), budget)?;

    for (p_idx, (content_id, res, pw_pt, ph_pt)) in per_page_streams.into_iter().enumerate() {
        let mut res_dict = vec![("Font".to_string(), PdfValue::Ref(shared_font_dict_id))];
        if !res.xobjects.is_empty() {
            let xentries = res
                .xobjects
                .into_iter()
                .map(|(k, id)| (k, PdfValue::Ref(id)))
                .collect();
            res_dict.push(("XObject".to_string(), PdfValue::Dict(xentries)));
        }
        if !res.shadings.is_empty() {
            let sentries = res
                .shadings
                .into_iter()
                .map(|(k, id)| (k, PdfValue::Ref(id)))
                .collect();
            res_dict.push(("Shading".to_string(), PdfValue::Dict(sentries)));
        }
        if !res.ext_gstates.is_empty() {
            let gentries = res
                .ext_gstates
                .into_iter()
                .map(|(k, id)| (k, PdfValue::Ref(id)))
                .collect();
            res_dict.push(("ExtGState".to_string(), PdfValue::Dict(gentries)));
        }

        let mut page_dict = vec![
            ("Type".to_string(), PdfValue::name("Page")),
            ("Parent".to_string(), PdfValue::Ref(pages_root_id)),
            (
                "MediaBox".to_string(),
                PdfValue::rect(0.0, 0.0, pw_pt, ph_pt),
            ),
            ("Resources".to_string(), PdfValue::Dict(res_dict)),
            ("Contents".to_string(), PdfValue::Ref(content_id)),
        ];
        if !res.annots.is_empty() {
            let annot_refs = res.annots.into_iter().map(PdfValue::Ref).collect();
            page_dict.push(("Annots".to_string(), PdfValue::Array(annot_refs)));
        }
        doc.set_object(
            page_ids[p_idx],
            PdfObjectBody::Value(PdfValue::Dict(page_dict)),
        );
    }

    let kids_refs: Vec<PdfValue> = page_ids.iter().copied().map(PdfValue::Ref).collect();
    doc.set_object(
        pages_root_id,
        PdfObjectBody::Value(PdfValue::Dict(vec![
            ("Type".to_string(), PdfValue::name("Pages")),
            ("Kids".to_string(), PdfValue::Array(kids_refs)),
            ("Count".to_string(), PdfValue::Int(page_ids.len() as i64)),
        ])),
    );

    let (outlines_id_opt, outline_count) = if cfg.include_outlines && !scene.toc_entries.is_empty()
    {
        let (oid, cnt) = build_pdf_outlines(&mut doc, scene, &page_ids, budget)?;
        (Some(oid), cnt)
    } else {
        (None, 0)
    };

    let mut catalog_dict = vec![
        ("Type".to_string(), PdfValue::name("Catalog")),
        ("Pages".to_string(), PdfValue::Ref(pages_root_id)),
    ];
    if let Some(oid) = outlines_id_opt {
        catalog_dict.push(("Outlines".to_string(), PdfValue::Ref(oid)));
        catalog_dict.push(("PageMode".to_string(), PdfValue::name("UseOutlines")));
    }
    doc.set_object(
        catalog_id,
        PdfObjectBody::Value(PdfValue::Dict(catalog_dict)),
    );

    let info_id = doc.add_value(
        PdfValue::Dict(vec![
            (
                "Title".to_string(),
                PdfValue::Utf16BeHexStr(cfg.title.clone()),
            ),
            (
                "Author".to_string(),
                PdfValue::Utf16BeHexStr(cfg.author.clone()),
            ),
            (
                "Subject".to_string(),
                PdfValue::Utf16BeHexStr(cfg.subject.clone()),
            ),
            (
                "Creator".to_string(),
                PdfValue::LiteralStr(format!(
                    "pgx2 Pure-Rust IWA (.pages) Engine v{}",
                    env!("CARGO_PKG_VERSION")
                )),
            ),
            (
                "Producer".to_string(),
                PdfValue::LiteralStr("pgx2-pdf ISO 32000-1 Writer".to_string()),
            ),
        ]),
        budget,
    )?;

    let bytes = doc.serialize_pdf17(catalog_id, Some(info_id))?;
    let stats = PdfExportStats {
        pdf_bytes: bytes.len(),
        page_count: scene.pages.len(),
        indirect_objects: doc.object_count(),
        deduped_stream_hits: doc.dedup_hits,
        unique_unicode_cids: fonts.unique_unicode_cid_count(),
        link_annotations: total_link_annots,
        outline_bookmarks: outline_count,
    };
    Ok((bytes, stats))
}

/// Builds a hierarchical ISO 32000-1 §12.3.3 `/Outlines` bookmark tree nested by `heading_level`.
fn build_pdf_outlines(
    doc: &mut PdfDocumentBuilder,
    scene: &SceneGraph,
    page_ids: &[PdfObjId],
    budget: &SecurityBudget,
) -> Result<(PdfObjId, usize), PdfError> {
    let n = scene.toc_entries.len();
    let root_id = doc.reserve_id(budget)?;
    let mut node_ids: Vec<PdfObjId> = Vec::with_capacity(n + 1);
    node_ids.push(root_id);
    for _ in 0..n {
        node_ids.push(doc.reserve_id(budget)?);
    }

    let mut parent: Vec<usize> = vec![0; n + 1];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
    let mut stack: Vec<(u8, usize)> = Vec::new();

    for (i, entry) in scene.toc_entries.iter().enumerate() {
        let node_idx = i + 1;
        let lvl = entry.heading_level.max(1);
        while let Some(&(top_lvl, _)) = stack.last() {
            if top_lvl >= lvl {
                stack.pop();
            } else {
                break;
            }
        }
        let parent_idx = stack.last().map(|&(_, ni)| ni).unwrap_or(0);
        parent[node_idx] = parent_idx;
        children[parent_idx].push(node_idx);
        stack.push((lvl, node_idx));
    }

    let mut desc_count: Vec<usize> = vec![0; n + 1];
    for idx in (1..=n).rev() {
        let p = parent[idx];
        desc_count[p] += 1 + desc_count[idx];
    }

    for (i, entry) in scene.toc_entries.iter().enumerate() {
        let node_idx = i + 1;
        let parent_idx = parent[node_idx];
        let siblings = &children[parent_idx];
        let sib_pos = siblings.iter().position(|&s| s == node_idx).unwrap_or(0);

        let target_idx = entry
            .target_page_index
            .min(page_ids.len().saturating_sub(1));
        let target_page_id = page_ids[target_idx];
        let target_ph = scene.pages[target_idx].height.to_f32();

        let mut dict = vec![
            (
                "Title".to_string(),
                PdfValue::Utf16BeHexStr(entry.display_title.clone()),
            ),
            ("Parent".to_string(), PdfValue::Ref(node_ids[parent_idx])),
            (
                "Dest".to_string(),
                PdfValue::Array(vec![
                    PdfValue::Ref(target_page_id),
                    PdfValue::name("XYZ"),
                    PdfValue::Int(0),
                    PdfValue::Real(target_ph),
                    PdfValue::Null,
                ]),
            ),
        ];
        if sib_pos > 0 {
            dict.push((
                "Prev".to_string(),
                PdfValue::Ref(node_ids[siblings[sib_pos - 1]]),
            ));
        }
        if sib_pos + 1 < siblings.len() {
            dict.push((
                "Next".to_string(),
                PdfValue::Ref(node_ids[siblings[sib_pos + 1]]),
            ));
        }
        if let (Some(&first_child), Some(&last_child)) =
            (children[node_idx].first(), children[node_idx].last())
        {
            dict.push(("First".to_string(), PdfValue::Ref(node_ids[first_child])));
            dict.push(("Last".to_string(), PdfValue::Ref(node_ids[last_child])));
            dict.push((
                "Count".to_string(),
                PdfValue::Int(desc_count[node_idx] as i64),
            ));
        }
        doc.set_object(
            node_ids[node_idx],
            PdfObjectBody::Value(PdfValue::Dict(dict)),
        );
    }

    let mut root_dict = vec![("Type".to_string(), PdfValue::name("Outlines"))];
    if let (Some(&first_top), Some(&last_top)) = (children[0].first(), children[0].last()) {
        root_dict.push(("First".to_string(), PdfValue::Ref(node_ids[first_top])));
        root_dict.push(("Last".to_string(), PdfValue::Ref(node_ids[last_top])));
    }
    root_dict.push(("Count".to_string(), PdfValue::Int(desc_count[0] as i64)));
    doc.set_object(root_id, PdfObjectBody::Value(PdfValue::Dict(root_dict)));

    Ok((root_id, n))
}

/// Creates a deterministic PDF `/Annot /Subtype /Text` sticky-note dictionary for a [`CommentSpan`].
fn add_comment_text_annot(
    doc: &mut PdfDocumentBuilder,
    comment: &CommentSpan,
    rect_pdf: [f32; 4],
    budget: &SecurityBudget,
) -> Result<PdfObjId, PdfError> {
    let author = comment
        .author_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Reviewer");
    let subj = if comment.quoted_text.trim().is_empty() {
        "Comment".to_string()
    } else {
        let excerpt: String = comment.quoted_text.trim().chars().take(64).collect();
        format!("Comment: {}", excerpt)
    };
    let nm = format!(
        "pgx2-comment-{}-{}",
        comment.comment_id.0, comment.utf16_start
    );
    doc.add_value(
        PdfValue::Dict(vec![
            ("Type".to_string(), PdfValue::name("Annot")),
            ("Subtype".to_string(), PdfValue::name("Text")),
            (
                "Rect".to_string(),
                PdfValue::rect(rect_pdf[0], rect_pdf[1], rect_pdf[2], rect_pdf[3]),
            ),
            (
                "Contents".to_string(),
                PdfValue::Utf16BeHexStr(comment.comment_text.clone()),
            ),
            ("T".to_string(), PdfValue::Utf16BeHexStr(author.to_string())),
            ("Subj".to_string(), PdfValue::Utf16BeHexStr(subj)),
            ("Name".to_string(), PdfValue::name("Comment")),
            (
                "C".to_string(),
                PdfValue::Array(vec![
                    PdfValue::Real(1.0),
                    PdfValue::Real(0.92),
                    PdfValue::Real(0.35),
                ]),
            ),
            ("Open".to_string(), PdfValue::Bool(false)),
            ("F".to_string(), PdfValue::Int(4)),
            ("NM".to_string(), PdfValue::LiteralStr(nm)),
        ]),
        budget,
    )
}

/// Emits anchored `/Annot /Subtype /Text` annotations for comments whose UTF-16 anchor falls on `page`.
fn emit_page_comment_annotations(
    doc: &mut PdfDocumentBuilder,
    cs: &PdfContentStream,
    res: &mut PageResourceCollector,
    page: &PageScene,
    comments: &[&CommentSpan],
    emitted: &mut BTreeSet<u64>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    if comments.is_empty() {
        return Ok(());
    }
    let pw = page.width.to_f32().max(36.0);
    let ph = page.height.to_f32().max(36.0);
    let icon_sz = 18.0f32;

    for comment in comments {
        if comment.scope != CommentScope::Body || emitted.contains(&comment.comment_id.0) {
            continue;
        }
        let matched = page.lines.iter().find(|ln| {
            let overlaps = comment.utf16_start < ln.utf16_end && comment.utf16_end > ln.utf16_start;
            let point_match = comment.utf16_start == comment.utf16_end
                && comment.utf16_start >= ln.utf16_start
                && comment.utf16_start <= ln.utf16_end;
            overlaps || point_match
        });
        let Some(ln) = matched else {
            continue;
        };

        let anchor_x = if let Some(shaped) = &ln.shaped {
            ln.x.to_f32()
                + shaped
                    .caret_x_for_utf16(comment.utf16_start.saturating_sub(ln.utf16_start))
                    .to_pt_f32()
        } else {
            let span = ln.utf16_end.saturating_sub(ln.utf16_start).max(1) as f32;
            let rel =
                (comment.utf16_start.saturating_sub(ln.utf16_start) as f32 / span).clamp(0.0, 1.0);
            ln.x.to_f32() + ln.width.to_f32() * rel
        };
        let rx0 = anchor_x.clamp(4.0, (pw - icon_sz - 4.0).max(4.0));
        let top_y = ln.y.to_f32().clamp(4.0, (ph - icon_sz - 4.0).max(4.0));
        let ry0 = cs.map_y(top_y + icon_sz);
        let ry1 = cs.map_y(top_y);

        let annot_id =
            add_comment_text_annot(doc, comment, [rx0, ry0, rx0 + icon_sz, ry1], budget)?;
        res.push_text_annot(annot_id);
        emitted.insert(comment.comment_id.0);
    }
    Ok(())
}

/// Places any remaining unanchored (e.g. footnote or out-of-range) comments cleanly in the right margin.
fn emit_unanchored_comment_annotations(
    doc: &mut PdfDocumentBuilder,
    pages: &mut [(PdfObjId, PageResourceCollector, f32, f32)],
    comments: &[&CommentSpan],
    emitted: &mut BTreeSet<u64>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let mut stack_idx = 0usize;
    let last_page_idx = pages.len().saturating_sub(1);
    for comment in comments {
        if emitted.contains(&comment.comment_id.0) {
            continue;
        }
        let target_idx = match comment.scope {
            CommentScope::Footnote { .. } => last_page_idx,
            CommentScope::Body => 0,
        };
        let (_, res, pw, ph) = &mut pages[target_idx];
        let icon_sz = 18.0f32;
        let rx0 = (*pw - icon_sz - 12.0).max(4.0);
        let top_y = (48.0 + (stack_idx as f32) * 24.0).min((*ph - icon_sz - 8.0).max(4.0));
        let ry0 = *ph - (top_y + icon_sz);
        let ry1 = *ph - top_y;
        let annot_id =
            add_comment_text_annot(doc, comment, [rx0, ry0, rx0 + icon_sz, ry1], budget)?;
        res.push_text_annot(annot_id);
        emitted.insert(comment.comment_id.0);
        stack_idx += 1;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_single_page_pdf(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    media_cache: &mut BTreeMap<String, RasterImage>,
    page: &PageScene,
    page_ids: &[PdfObjId],
    hyperlinks: &[HyperlinkSpan],
    comments: &[&CommentSpan],
    emitted_comments: &mut BTreeSet<u64>,
    cfg: &PdfExportConfig,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let pw = page.width.to_f32().max(36.0);
    let ph = page.height.to_f32().max(36.0);
    let left_m = page.left_margin.to_f32();
    let right_x = pw - page.right_margin.to_f32();

    if let Some(bg_hex) = &page.canvas_background_hex {
        let bg = css_color(bg_hex, ColorRgba8::WHITE);
        if bg != ColorRgba8::WHITE && bg.a > 0 {
            cs.save_state();
            cs.set_fill_color(bg);
            cs.rect_topdown(0.0, 0.0, pw, ph);
            cs.fill(FillRule::NonZero);
            cs.restore_state();
        }
    } else if let Some(mi) = &page.master_info {
        match (&mi.backdrop.fill_top_hex, &mi.backdrop.fill_bottom_hex) {
            (Some(t), Some(b)) if t != b => {
                let c0 = css_color(t, ColorRgba8::WHITE);
                let c1 = css_color(b, ColorRgba8::WHITE);
                let sh_name = res.register_linear_shading(
                    doc,
                    ph,
                    RectF32::from_xywh(0.0, 0.0, pw, ph),
                    90.0,
                    &[GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)],
                    budget,
                )?;
                cs.save_state();
                cs.rect_topdown(0.0, 0.0, pw, ph);
                cs.clip(FillRule::NonZero);
                cs.paint_shading(&sh_name);
                cs.restore_state();
            }
            (Some(t), _) => {
                let c = css_color(t, ColorRgba8::WHITE);
                if c != ColorRgba8::WHITE {
                    cs.save_state();
                    cs.set_fill_color(c);
                    cs.rect_topdown(0.0, 0.0, pw, ph);
                    cs.fill(FillRule::NonZero);
                    cs.restore_state();
                }
            }
            _ => {}
        }
    }

    if let Some(mi) = &page.master_info {
        if !mi.backdrop.is_empty() {
            emit_pdf_master_ornaments(doc, cs, res, fonts, page, &mi.backdrop, budget)?;
        }
        if let Some(hb) = &mi.header_band {
            for hl in &hb.lines {
                emit_pdf_positioned_line(doc, cs, res, fonts, page, hl, &[], false, budget)?;
            }
            if let Some(ry) = hb.rule_y {
                let y = ry.to_f32();
                let sw = hb.rule_thickness.to_f32().max(0.5);
                let col = css_color(&hb.rule_color_hex, ColorRgba8::rgb(203, 213, 225));
                draw_pdf_line(cs, left_m, y, right_x, y, sw, col);
            }
        }
    } else if !page.header_resolved.is_empty() {
        let hy = page.header_y.to_f32();
        let _ = cs.draw_styled_text_run_topdown(
            fonts,
            &page.header_resolved,
            "HelveticaNeue",
            left_m,
            hy,
            9.0,
            false,
            false,
            false,
            ColorRgba8::rgb(101, 109, 118),
            0.0,
        );
        draw_pdf_line(
            cs,
            left_m,
            hy + 6.0,
            right_x,
            hy + 6.0,
            0.75,
            ColorRgba8::rgb(216, 222, 228),
        );
    }

    for prim in &page.primitives {
        match prim {
            PagePrimitive::CalloutBox {
                x,
                y,
                width,
                height,
            } => {
                let bx = x.to_f32();
                let by = y.to_f32();
                let bw = width.to_f32();
                let bh = height.to_f32();
                cs.save_state();
                cs.set_fill_color(ColorRgba8::rgb(244, 247, 251));
                cs.rounded_rect_topdown(bx, by, bw, bh, 4.0);
                cs.fill(FillRule::NonZero);
                cs.set_stroke_color(ColorRgba8::rgb(216, 226, 239));
                cs.set_line_width(0.85);
                cs.rounded_rect_topdown(bx, by, bw, bh, 4.0);
                cs.stroke();
                cs.set_fill_color(ColorRgba8::rgb(30, 58, 95));
                cs.rounded_rect_topdown(bx, by, 3.5, bh, 1.5);
                cs.fill(FillRule::NonZero);
                cs.restore_state();
            }
            PagePrimitive::ColumnRule { x, y_top, y_bottom } => {
                let rx = x.to_f32();
                let y0 = y_top.to_f32();
                let y1 = y_bottom.to_f32();
                if y1 > y0 {
                    draw_pdf_line(cs, rx, y0, rx, y1, 0.75, ColorRgba8::rgb(203, 213, 225));
                }
            }
            PagePrimitive::TableSlice {
                x,
                y,
                col_widths,
                rows,
            } => {
                emit_pdf_table_slice(doc, cs, res, fonts, *x, *y, col_widths, rows, budget)?;
            }
            PagePrimitive::ImageBox {
                x,
                y,
                width,
                height,
                label,
                data_uri,
            } => {
                let ix = x.to_f32();
                let iy = y.to_f32();
                let iw = width.to_f32().max(1.0);
                let ih = height.to_f32().max(1.0);
                if let Some(img) = resolve_pdf_media_image(
                    label,
                    data_uri.as_deref(),
                    &page.raw_media_assets,
                    media_cache,
                    budget,
                ) {
                    let im_name = res.register_raster_image(doc, img, budget)?;
                    cs.draw_image_xobject(&im_name, ix, iy, iw, ih);
                } else {
                    cs.save_state();
                    cs.set_fill_color(ColorRgba8::rgb(238, 242, 247));
                    cs.rounded_rect_topdown(ix, iy, iw, ih, 4.0);
                    cs.fill(FillRule::NonZero);
                    cs.restore_state();
                }
            }
            PagePrimitive::FootnoteSeparator { x, y, width } => {
                draw_pdf_line(
                    cs,
                    x.to_f32(),
                    y.to_f32(),
                    x.to_f32() + width.to_f32(),
                    y.to_f32(),
                    0.75,
                    ColorRgba8::rgb(130, 130, 130),
                );
            }
            PagePrimitive::HorizontalRule {
                x,
                y,
                width,
                thickness,
                color_hex,
            } => {
                let col = css_color(color_hex, ColorRgba8::rgb(110, 110, 110));
                draw_pdf_line(
                    cs,
                    x.to_f32(),
                    y.to_f32(),
                    x.to_f32() + width.to_f32(),
                    y.to_f32(),
                    thickness.to_f32().max(0.5),
                    col,
                );
            }
            PagePrimitive::VerticalTextFlow {
                text,
                font_size,
                top_margin,
                ..
            } => {
                let mut vy = top_margin.to_f32() + font_size.to_f32();
                let vx = pw - page.right_margin.to_f32() - font_size.to_f32() * 1.4;
                for ch in text.chars() {
                    if ch == '\n' {
                        continue;
                    }
                    let s = ch.to_string();
                    let _ = cs.draw_styled_text_run_topdown(
                        fonts,
                        &s,
                        "",
                        vx,
                        vy,
                        font_size.to_f32(),
                        false,
                        false,
                        false,
                        ColorRgba8::rgb(31, 35, 40),
                        0.0,
                    );
                    vy += font_size.to_f32() * 1.15;
                }
            }
            PagePrimitive::TocBlockSlice(toc_slice) => {
                if let Some(hl) = &toc_slice.heading_line {
                    emit_pdf_positioned_line(doc, cs, res, fonts, page, hl, &[], false, budget)?;
                }
                for ent in &toc_slice.entries {
                    emit_pdf_positioned_line(
                        doc,
                        cs,
                        res,
                        fonts,
                        page,
                        &ent.title_line,
                        &[],
                        false,
                        budget,
                    )?;
                    emit_pdf_toc_leader(
                        cs,
                        ent.leader_kind,
                        ent.leader_x0.to_f32(),
                        ent.leader_x1.to_f32(),
                        ent.leader_baseline_y.to_f32(),
                        ent.leader_font_size.to_f32(),
                        css_color(&ent.leader_color_hex, ColorRgba8::rgb(148, 163, 184)),
                    );
                    if let Some(nl) = &ent.number_line {
                        emit_pdf_positioned_line(
                            doc,
                            cs,
                            res,
                            fonts,
                            page,
                            nl,
                            &[],
                            false,
                            budget,
                        )?;
                    }
                    if cfg.include_hyperlinks && ent.include_hyperlink {
                        let hr = &ent.hit_rect;
                        let target_idx =
                            ent.target_page_index.min(page_ids.len().saturating_sub(1));
                        let target_ref = page_ids[target_idx];
                        let rx0 = hr.x.to_f32();
                        let ry0 = cs.map_y(hr.y.to_f32() + hr.height.to_f32());
                        let rx1 = hr.x.to_f32() + hr.width.to_f32();
                        let ry1 = cs.map_y(hr.y.to_f32());
                        let annot_id = doc.add_value(
                            PdfValue::Dict(vec![
                                ("Type".to_string(), PdfValue::name("Annot")),
                                ("Subtype".to_string(), PdfValue::name("Link")),
                                ("Rect".to_string(), PdfValue::rect(rx0, ry0, rx1, ry1)),
                                (
                                    "Border".to_string(),
                                    PdfValue::Array(vec![
                                        PdfValue::Int(0),
                                        PdfValue::Int(0),
                                        PdfValue::Int(0),
                                    ]),
                                ),
                                (
                                    "Dest".to_string(),
                                    PdfValue::Array(vec![
                                        PdfValue::Ref(target_ref),
                                        PdfValue::name("XYZ"),
                                        PdfValue::Int(0),
                                        PdfValue::Real(ph),
                                        PdfValue::Null,
                                    ]),
                                ),
                            ]),
                            budget,
                        )?;
                        res.push_link_annot(annot_id);
                    }
                }
            }
            PagePrimitive::VectorChartBox {
                x, y, svg_group_pt, ..
            }
            | PagePrimitive::EquationBox {
                x, y, svg_group_pt, ..
            } => {
                cs.emit_svg_group_fragment(fonts, svg_group_pt, x.to_f32(), y.to_f32());
            }
            PagePrimitive::FloatingShapeBox { .. } | PagePrimitive::LinkedTextFrameBox(_) => {}
            _ => {}
        }
    }

    for line in &page.lines {
        emit_pdf_positioned_line(
            doc,
            cs,
            res,
            fonts,
            page,
            line,
            hyperlinks,
            cfg.include_hyperlinks,
            budget,
        )?;
    }

    for prim in &page.primitives {
        match prim {
            PagePrimitive::FloatingShapeBox {
                x,
                y,
                width,
                height,
                corner_radius,
                fill_hex,
                stroke_hex,
                stroke_width,
                has_shadow,
                bezier_path,
                tail_arrow,
                lines,
                ..
            } => {
                let fill_col = fill_hex
                    .as_deref()
                    .map(|h| css_color(h, ColorRgba8::TRANSPARENT));
                let stroke_col = stroke_hex
                    .as_deref()
                    .map(|h| css_color(h, ColorRgba8::TRANSPARENT));
                emit_pdf_floating_shape_geometry(
                    doc,
                    cs,
                    res,
                    x.to_f32(),
                    y.to_f32(),
                    width.to_f32(),
                    height.to_f32(),
                    corner_radius.to_f32().max(0.0),
                    fill_col,
                    stroke_col,
                    stroke_width.to_f32(),
                    *has_shadow,
                    bezier_path.as_deref(),
                    *tail_arrow,
                    !lines.is_empty(),
                    budget,
                )?;
                for fline in lines {
                    emit_pdf_positioned_line(doc, cs, res, fonts, page, fline, &[], false, budget)?;
                }
            }
            PagePrimitive::LinkedTextFrameBox(lf) => {
                let fx = lf.x.to_f32();
                let fy = lf.y.to_f32();
                let fw = lf.width.to_f32().max(4.0);
                let fh = lf.height.to_f32().max(4.0);
                let rx = lf.corner_radius.to_f32().max(0.0);

                if let Some(fh_str) = &lf.fill_hex {
                    let fc = css_color(fh_str, ColorRgba8::TRANSPARENT);
                    if fc.a > 0 {
                        cs.save_state();
                        cs.set_fill_color(fc);
                        cs.rounded_rect_topdown(fx, fy, fw, fh, rx);
                        cs.fill(FillRule::NonZero);
                        cs.restore_state();
                    }
                }
                if let Some(sh_str) = &lf.stroke_hex {
                    let sc = css_color(sh_str, ColorRgba8::TRANSPARENT);
                    let sw = lf.stroke_width.to_f32().max(0.75);
                    if sc.a > 0 {
                        cs.save_state();
                        cs.set_stroke_color(sc);
                        cs.set_line_width(sw);
                        cs.rounded_rect_topdown(fx, fy, fw, fh, rx);
                        cs.stroke();
                        cs.restore_state();
                    }
                }
                for &(cx, cy1, cy2) in &lf.column_rules {
                    draw_pdf_line(
                        cs,
                        cx.to_f32(),
                        cy1.to_f32(),
                        cx.to_f32(),
                        cy2.to_f32(),
                        0.75,
                        ColorRgba8::rgb(203, 213, 225),
                    );
                }
                for fline in &lf.lines {
                    emit_pdf_positioned_line(doc, cs, res, fonts, page, fline, &[], false, budget)?;
                }
            }
            _ => {}
        }
    }

    if !page.drawable_scene.nodes.is_empty() {
        let p_idx = page.page_number.saturating_sub(1) as u32;
        let frames = page.drawable_scene.page_frame_lookup(p_idx);
        for dnode in page.drawable_scene.page_nodes_sorted(p_idx) {
            emit_pdf_drawable_node(
                doc,
                cs,
                res,
                fonts,
                media_cache,
                page,
                dnode,
                Affine2DQ26::IDENTITY,
                1.0,
                &frames,
                budget,
            )?;
        }
    }

    if let Some(mi) = &page.master_info {
        if let Some(fb) = &mi.footer_band {
            if let Some(ry) = fb.rule_y {
                let y = ry.to_f32();
                let sw = fb.rule_thickness.to_f32().max(0.5);
                let col = css_color(&fb.rule_color_hex, ColorRgba8::rgb(203, 213, 225));
                draw_pdf_line(cs, left_m, y, right_x, y, sw, col);
            }
            for fl in &fb.lines {
                emit_pdf_positioned_line(doc, cs, res, fonts, page, fl, &[], false, budget)?;
            }
        }
    } else if !page.footer_resolved.is_empty() {
        let fy = page.footer_y.to_f32();
        draw_pdf_line(
            cs,
            left_m,
            fy - 14.0,
            right_x,
            fy - 14.0,
            0.75,
            ColorRgba8::rgb(216, 222, 228),
        );
        let est = fonts.measure_text_width_pt(
            &page.footer_resolved,
            "HelveticaNeue",
            9.0,
            false,
            false,
            false,
            0.0,
        );
        let _ = cs.draw_styled_text_run_topdown(
            fonts,
            &page.footer_resolved,
            "HelveticaNeue",
            (right_x - est).max(left_m),
            fy,
            9.0,
            false,
            false,
            false,
            ColorRgba8::rgb(101, 109, 118),
            0.0,
        );
    }

    emit_page_comment_annotations(doc, cs, res, page, comments, emitted_comments, budget)?;

    Ok(())
}

/// Pre-registered PDF fill resource reusable across a vector shape and its reflection bands.
enum PreparedVectorFill {
    None,
    Solid(ColorRgba8),
    Shading {
        name: String,
        opacity: f32,
    },
    Image {
        name: String,
        img: RasterImage,
        technique: pgx2_drawable::ImageFillTechnique,
        tint: Option<ColorRgba8>,
        scale: f32,
    },
}

/// Registers any PDF shading or image XObject needed by `fill` once per shape.
#[allow(clippy::too_many_arguments)]
fn prepare_vector_shape_fill(
    doc: &mut PdfDocumentBuilder,
    res: &mut PageResourceCollector,
    media_cache: &mut BTreeMap<String, RasterImage>,
    page: &PageScene,
    page_h_pt: f32,
    bounds: RectF32,
    fill: &DrawableFill,
    budget: &SecurityBudget,
) -> Result<PreparedVectorFill, PdfError> {
    match fill {
        DrawableFill::None => Ok(PreparedVectorFill::None),
        DrawableFill::Solid(c) => Ok(PreparedVectorFill::Solid(*c)),
        DrawableFill::LinearGradient {
            angle_deg,
            stops,
            opacity,
        } => {
            let name =
                res.register_linear_shading(doc, page_h_pt, bounds, *angle_deg, stops, budget)?;
            Ok(PreparedVectorFill::Shading {
                name,
                opacity: *opacity,
            })
        }
        DrawableFill::RadialGradient {
            center_norm,
            focal_norm,
            radius_scale,
            stops,
            opacity,
        } => {
            let name = res.register_radial_shading(
                doc,
                page_h_pt,
                bounds,
                *center_norm,
                *focal_norm,
                *radius_scale,
                stops,
                budget,
            )?;
            Ok(PreparedVectorFill::Shading {
                name,
                opacity: *opacity,
            })
        }
        DrawableFill::ImageFill {
            asset_name,
            technique,
            tint,
            scale,
        } => {
            if let Some(img) = resolve_pdf_media_image(
                asset_name,
                None,
                &page.raw_media_assets,
                media_cache,
                budget,
            ) {
                let im_copy = img.clone();
                let name = res.register_raster_image(doc, &im_copy, budget)?;
                Ok(PreparedVectorFill::Image {
                    name,
                    img: im_copy,
                    technique: *technique,
                    tint: *tint,
                    scale: *scale,
                })
            } else {
                Ok(PreparedVectorFill::None)
            }
        }
    }
}

/// Emits a pre-registered [`PreparedVectorFill`] and optional [`DrawableStroke`] for a vector shape.
#[allow(clippy::too_many_arguments)]
fn emit_prepared_vector_shape_body(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    world_path: &BezierPath,
    fill_rule: FillRule,
    bounds: RectF32,
    fill: &PreparedVectorFill,
    stroke: Option<&DrawableStroke>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    match fill {
        PreparedVectorFill::None => {}
        PreparedVectorFill::Solid(c) => {
            if c.a > 0 {
                cs.save_state();
                if c.a < 254 {
                    if let Some(gs) = res.ensure_opacity_gs(doc, c.a, budget)? {
                        cs.set_ext_gstate(&gs);
                    }
                }
                cs.set_fill_color(*c);
                cs.append_bezier_path(world_path, 0.0, 0.0);
                cs.fill(fill_rule);
                cs.restore_state();
            }
        }
        PreparedVectorFill::Shading { name, opacity } => {
            cs.save_state();
            let op_u8 = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
            if let Some(gs) = res.ensure_opacity_gs(doc, op_u8, budget)? {
                cs.set_ext_gstate(&gs);
            }
            cs.append_bezier_path(world_path, 0.0, 0.0);
            cs.clip(fill_rule);
            cs.paint_shading(name);
            cs.restore_state();
        }
        PreparedVectorFill::Image {
            name,
            img,
            technique,
            tint,
            scale,
        } => {
            cs.save_state();
            cs.append_bezier_path(world_path, 0.0, 0.0);
            cs.clip(fill_rule);
            emit_pdf_image_fill_with_technique(
                doc, cs, res, name, img, bounds, *technique, *scale, *tint, budget,
            )?;
            cs.restore_state();
        }
    }

    if let Some(st) = stroke {
        if st.color.a > 0 {
            cs.save_state();
            if st.color.a < 254 {
                if let Some(gs) = res.ensure_opacity_gs(doc, st.color.a, budget)? {
                    cs.set_ext_gstate(&gs);
                }
            }
            apply_pdf_stroke_style(cs, st);
            cs.append_bezier_path(world_path, 0.0, 0.0);
            cs.stroke();
            cs.restore_state();
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_pdf_drawable_node(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    media_cache: &mut BTreeMap<String, RasterImage>,
    page: &PageScene,
    node: &DrawableNode,
    parent_xf: Affine2DQ26,
    inherited_opacity: f32,
    frames: &BTreeMap<pgx2_wire::ObjectId, RectF32>,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let world_xf = node.transform.to_world_affine_q26().compose(parent_xf);
    let eff_opacity = (node.style.opacity * inherited_opacity).clamp(0.0, 1.0);
    if eff_opacity <= 1.0e-3 {
        return Ok(());
    }
    let op_u8 = (eff_opacity * 255.0).round() as u8;
    let gs_opt = res.ensure_opacity_gs(doc, op_u8, budget)?;

    match &node.content {
        DrawableContent::Group { children } => {
            for child in children {
                emit_pdf_drawable_node(
                    doc,
                    cs,
                    res,
                    fonts,
                    media_cache,
                    page,
                    child,
                    world_xf,
                    eff_opacity,
                    frames,
                    budget,
                )?;
            }
        }
        DrawableContent::VectorShape {
            path_source,
            text_caption,
        } => {
            let (local_path, fill_rule) = path_source.resolve_local_path(node.transform.frame);
            let world_path = local_path.transformed_affine_q26(world_xf);
            let bounds = world_path.exact_bounds();

            let prepared_fill = prepare_vector_shape_fill(
                doc,
                res,
                media_cache,
                page,
                cs.page_height_pt,
                bounds,
                &node.style.fill,
                budget,
            )?;

            if let Some(sh) = &node.style.shadow {
                emit_pdf_soft_drop_shadow(
                    doc,
                    cs,
                    res,
                    &world_path,
                    fill_rule,
                    sh,
                    eff_opacity,
                    budget,
                )?;
            }

            cs.save_state();
            if let Some(gs) = &gs_opt {
                cs.set_ext_gstate(gs);
            }
            emit_prepared_vector_shape_body(
                doc,
                cs,
                res,
                &world_path,
                fill_rule,
                bounds,
                &prepared_fill,
                node.style.stroke.as_ref(),
                budget,
            )?;

            if !text_caption.is_empty() {
                let tbox = path_source
                    .interior_text_box(node.transform.frame, node.style.text_inset_ltrb_pt);
                let center = world_xf.transform_point(tbox.center().to_q26());
                let est = fonts.measure_text_width_pt(
                    text_caption,
                    "HelveticaNeue",
                    11.0,
                    true,
                    false,
                    false,
                    0.0,
                );
                let _ = cs.draw_styled_text_run_topdown(
                    fonts,
                    text_caption,
                    "HelveticaNeue",
                    center.x.to_pt_f32() - 0.5 * est,
                    center.y.to_pt_f32() + 3.8,
                    11.0,
                    true,
                    false,
                    false,
                    ColorRgba8::SLATE_900,
                    0.0,
                );
            }
            cs.restore_state();

            if let Some(refl) = &node.style.reflection {
                emit_pdf_reflection_bands(
                    doc,
                    cs,
                    res,
                    bounds,
                    refl,
                    eff_opacity,
                    |d, c, r| {
                        emit_prepared_vector_shape_body(
                            d,
                            c,
                            r,
                            &world_path,
                            fill_rule,
                            bounds,
                            &prepared_fill,
                            node.style.stroke.as_ref(),
                            budget,
                        )
                    },
                    budget,
                )?;
            }
        }
        DrawableContent::RasterMedia(media) => {
            let world_rect =
                RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()));
            let (clip_world_path, clip_rule) = match &media.mask {
                Some(mask) => {
                    let (mp, fr) = mask.mask_shape.resolve_local_path(node.transform.frame);
                    (mp.transformed_affine_q26(world_xf), fr)
                }
                None => (
                    BezierPath::rect(node.transform.frame).transformed_affine_q26(world_xf),
                    FillRule::NonZero,
                ),
            };

            if let Some(sh) = &node.style.shadow {
                emit_pdf_soft_drop_shadow(
                    doc,
                    cs,
                    res,
                    &clip_world_path,
                    clip_rule,
                    sh,
                    eff_opacity,
                    budget,
                )?;
            }

            let im_name_opt = if let Some(img) = resolve_pdf_media_image(
                &media.asset_name,
                None,
                &page.raw_media_assets,
                media_cache,
                budget,
            ) {
                Some(res.register_raster_image(doc, img, budget)?)
            } else {
                None
            };

            cs.save_state();
            if let Some(gs) = &gs_opt {
                cs.set_ext_gstate(gs);
            }
            if media.mask.is_some() {
                cs.append_bezier_path(&clip_world_path, 0.0, 0.0);
                cs.clip(clip_rule);
            }
            if let Some(im_name) = &im_name_opt {
                cs.draw_image_xobject(
                    im_name,
                    world_rect.min_x,
                    world_rect.min_y,
                    world_rect.width(),
                    world_rect.height(),
                );
            }
            cs.restore_state();

            if let Some(st) = &node.style.stroke {
                cs.save_state();
                apply_pdf_stroke_style(cs, st);
                cs.append_bezier_path(&clip_world_path, 0.0, 0.0);
                cs.stroke();
                cs.restore_state();
            }

            if let Some(refl) = &node.style.reflection {
                if let Some(im_name) = &im_name_opt {
                    let has_mask = media.mask.is_some();
                    emit_pdf_reflection_bands(
                        doc,
                        cs,
                        res,
                        world_rect,
                        refl,
                        eff_opacity,
                        |_d, c, _r| {
                            if has_mask {
                                c.append_bezier_path(&clip_world_path, 0.0, 0.0);
                                c.clip(clip_rule);
                            }
                            c.draw_image_xobject(
                                im_name,
                                world_rect.min_x,
                                world_rect.min_y,
                                world_rect.width(),
                                world_rect.height(),
                            );
                            Ok(())
                        },
                        budget,
                    )?;
                }
            }
        }
        DrawableContent::ConnectionLine { start, end, curve } => {
            let routed =
                solve_connector_route(*start, *end, *curve, node.style.stroke.as_ref(), frames);
            let st = node
                .style
                .stroke
                .clone()
                .unwrap_or_else(|| DrawableStroke::solid(ColorRgba8::SLATE_600, 1.5));
            let world_line = routed.stroke_path.transformed_affine_q26(parent_xf);
            cs.save_state();
            if let Some(gs) = &gs_opt {
                cs.set_ext_gstate(gs);
            }
            apply_pdf_stroke_style(cs, &st);
            cs.append_bezier_path(&world_line, 0.0, 0.0);
            cs.stroke();

            for (arrow_path, filled) in [&routed.start_marker, &routed.end_marker]
                .into_iter()
                .flatten()
            {
                let wa = arrow_path.transformed_affine_q26(parent_xf);
                if *filled {
                    cs.set_fill_color(st.color);
                    cs.append_bezier_path(&wa, 0.0, 0.0);
                    cs.fill(FillRule::NonZero);
                } else {
                    cs.append_bezier_path(&wa, 0.0, 0.0);
                    cs.stroke();
                }
            }
            cs.restore_state();
        }
    }

    Ok(())
}

fn apply_pdf_stroke_style(cs: &mut PdfContentStream, st: &DrawableStroke) {
    cs.set_stroke_color(st.color);
    cs.set_line_width(st.width_pt);
    cs.set_line_cap(st.cap);
    cs.set_line_join(st.join);
    cs.set_miter_limit(st.miter_limit);
    let dash_segs = st.dash.resolve_segments_pt(st.width_pt);
    cs.set_dash(&dash_segs);
}

#[allow(clippy::too_many_arguments)]
fn emit_pdf_positioned_line(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    page: &PageScene,
    line: &PositionedLine,
    hyperlinks: &[HyperlinkSpan],
    emit_links: bool,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let lx = line.x.to_f32();
    let baseline = line.baseline_y.to_f32();
    let fsz = line.font_size.to_f32().max(4.0);

    if let Some(marker) = &line.list_marker {
        let marker_col = css_color(&line.color_hex, ColorRgba8::rgb(30, 58, 95));
        let _ = cs.draw_styled_text_run_topdown(
            fonts,
            marker,
            &line.font_family,
            (lx - 14.0).max(4.0),
            baseline,
            fsz,
            false,
            false,
            false,
            marker_col,
            0.0,
        );
    }

    let extra_word_pt = if line.alignment == TextAlignment::Justified
        && line.target_width.0 > line.width.0
        && line.text.contains(' ')
    {
        let spaces = line.text.chars().filter(|&c| c == ' ').count();
        if spaces > 0 {
            (line.target_width.to_f32() - line.width.to_f32()) / (spaces as f32)
        } else {
            0.0
        }
    } else {
        0.0
    };

    if let Some(bar_hex) = &line.tracked_change_bar_hex {
        let bx = (lx - 10.0).max(4.0);
        let by0 = line.y.to_f32();
        let by1 = by0 + line.height.to_f32();
        let bc = css_color(bar_hex, ColorRgba8::rgb(180, 140, 36));
        draw_pdf_line(cs, bx, by0, bx, by1, 1.6, bc);
    }

    let has_emoji_or_special = line
        .text
        .chars()
        .any(|c| (c as u32) >= 0x1F300 || c == '\t');
    let has_rich_seg = has_emoji_or_special
        || line.segments.len() > 1
        || line.segments.iter().any(|s| {
            s.bold != line.bold
                || s.italic != line.italic
                || s.strikethrough
                || s.superscript
                || s.subscript
                || s.monospace
                || s.background_hex.is_some()
                || s.font_size_override.is_some()
                || s.font_family
                    .as_deref()
                    .is_some_and(|f| !f.is_empty() && f != line.font_family)
        });

    if !has_rich_seg && line.shaped.is_some() {
        let col = line
            .segments
            .first()
            .map(|s| css_color(&s.color_hex, ColorRgba8::rgb(0, 0, 0)))
            .unwrap_or_else(|| css_color(&line.color_hex, ColorRgba8::rgb(0, 0, 0)));
        if let Some(spans) = fonts.encode_shaped_line(line, page, extra_word_pt) {
            let end_x = cs.draw_styled_spans_topdown(&spans, lx, baseline, fsz, col, extra_word_pt);
            if line.underline || line.segments.iter().any(|s| s.underline) {
                draw_pdf_line(
                    cs,
                    lx,
                    baseline + 1.8,
                    end_x.max(lx + line.width.to_f32()),
                    baseline + 1.8,
                    (fsz * 0.065).max(0.5),
                    col,
                );
            }
            if emit_links {
                emit_line_hyperlinks(
                    doc,
                    cs,
                    res,
                    line,
                    lx,
                    end_x.max(lx + 4.0),
                    line.utf16_start,
                    line.utf16_end,
                    hyperlinks,
                    budget,
                )?;
            }
            return Ok(());
        }
    }

    let fallback: [InlineSegment; 1];
    let segs: &[InlineSegment] = if line.segments.is_empty() {
        fallback = [InlineSegment::plain(
            line.text.clone(),
            line.bold,
            line.italic,
            line.underline,
            line.color_hex.clone(),
        )];
        &fallback
    } else {
        &line.segments
    };

    let mut pen_x = lx;
    let mut seg_u16 = line.utf16_start;

    for seg in segs {
        let seg_start_x = pen_x;
        let col = css_color(&seg.color_hex, ColorRgba8::rgb(0, 0, 0));
        let base_fsz = seg
            .font_size_override
            .map(|fp| fp.to_f32().max(4.0))
            .unwrap_or(fsz);
        let (eff_fsz, eff_baseline) = if seg.superscript {
            (base_fsz * 0.65, baseline - base_fsz * 0.34)
        } else if seg.subscript {
            (base_fsz * 0.65, baseline + base_fsz * 0.16)
        } else {
            (base_fsz, baseline)
        };
        let eff_family = seg.font_family.as_deref().unwrap_or(&line.font_family);
        let eff_bold = seg.bold || line.bold;
        let eff_italic = seg.italic || line.italic;

        if let Some(bg_hex) = &seg.background_hex {
            let bgc = css_color(bg_hex, ColorRgba8::TRANSPARENT);
            if bgc.a > 0 {
                let measured_w = fonts.measure_text_width_pt(
                    &seg.text,
                    eff_family,
                    eff_fsz,
                    eff_bold,
                    eff_italic,
                    seg.monospace,
                    extra_word_pt,
                );
                cs.save_state();
                if bgc.a < 254 {
                    if let Some(gs) = res.ensure_opacity_gs(doc, bgc.a, budget)? {
                        cs.set_ext_gstate(&gs);
                    }
                }
                cs.set_fill_color(bgc);
                cs.rect_topdown(
                    seg_start_x - 1.5,
                    eff_baseline - eff_fsz * 0.85,
                    measured_w + 3.0,
                    eff_fsz * 1.15,
                );
                cs.fill(FillRule::NonZero);
                cs.restore_state();
            }
        }

        if !has_emoji_or_special {
            pen_x = cs.draw_styled_text_run_topdown(
                fonts,
                &seg.text,
                eff_family,
                pen_x,
                eff_baseline,
                eff_fsz,
                eff_bold,
                eff_italic,
                seg.monospace,
                col,
                extra_word_pt,
            );
        } else {
            let mut text_buf = String::with_capacity(seg.text.len());
            let flush_buf = |buf: &mut String,
                             px: &mut f32,
                             cs_mut: &mut PdfContentStream,
                             fonts_mut: &mut PdfFontTable| {
                if buf.is_empty() {
                    return;
                }
                *px = cs_mut.draw_styled_text_run_topdown(
                    fonts_mut,
                    buf,
                    eff_family,
                    *px,
                    eff_baseline,
                    eff_fsz,
                    eff_bold,
                    eff_italic,
                    seg.monospace,
                    col,
                    extra_word_pt,
                );
                buf.clear();
            };

            for ch in seg.text.chars() {
                if (ch as u32) >= 0x1F300 {
                    if let Some(eface) = pgx2_font::FontRegistry::shared_emoji_face() {
                        let egid = eface.glyph_id(ch);
                        if egid != 0 {
                            if let Some(bmp) = eface.extract_sbix_bitmap(egid, 64) {
                                if bmp.graphic_type == pgx2_font::SfntTag::from_bytes(*b"png ") {
                                    if let Ok(img) = pgx2_image::decode_png(bmp.payload, budget) {
                                        flush_buf(&mut text_buf, &mut pen_x, cs, fonts);
                                        if let Ok(im_name) =
                                            res.register_raster_image(doc, &img, budget)
                                        {
                                            cs.draw_image_xobject(
                                                &im_name,
                                                pen_x,
                                                eff_baseline - eff_fsz * 0.85,
                                                eff_fsz * 1.05,
                                                eff_fsz * 1.05,
                                            );
                                            pen_x += eff_fsz * 1.15;
                                            let _ = fonts.intern_unicode_char(ch);
                                            continue;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                text_buf.push(ch);
            }
            flush_buf(&mut text_buf, &mut pen_x, cs, fonts);
        }

        if seg.underline || line.underline {
            draw_pdf_line(
                cs,
                seg_start_x,
                eff_baseline + 1.8,
                pen_x,
                eff_baseline + 1.8,
                (eff_fsz * 0.065).max(0.5),
                col,
            );
        }
        if seg.strikethrough {
            draw_pdf_line(
                cs,
                seg_start_x,
                eff_baseline - eff_fsz * 0.30,
                pen_x,
                eff_baseline - eff_fsz * 0.30,
                (eff_fsz * 0.075).max(0.55),
                col,
            );
        }

        let seg_u16_len = seg.text.encode_utf16().count() as u32;
        let seg_u16_end = seg_u16 + seg_u16_len;
        if emit_links && seg_u16_len > 0 {
            emit_line_hyperlinks(
                doc,
                cs,
                res,
                line,
                seg_start_x,
                pen_x.max(seg_start_x + 4.0),
                seg_u16,
                seg_u16_end,
                hyperlinks,
                budget,
            )?;
        }
        seg_u16 = seg_u16_end;
    }

    Ok(())
}

/// Emits `/Annot /Subtype /Link` URI annotations overlapping UTF-16 range `[u16_start, u16_end)`.
#[allow(clippy::too_many_arguments)]
fn emit_line_hyperlinks(
    doc: &mut PdfDocumentBuilder,
    cs: &PdfContentStream,
    res: &mut PageResourceCollector,
    line: &PositionedLine,
    x0: f32,
    x1: f32,
    u16_start: u32,
    u16_end: u32,
    hyperlinks: &[HyperlinkSpan],
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let y_top = line.y.to_f32();
    let y_bot = y_top + line.height.to_f32();
    for hl in hyperlinks {
        if hl.utf16_start < u16_end && hl.utf16_end > u16_start {
            let annot_id = doc.add_value(
                PdfValue::Dict(vec![
                    ("Type".to_string(), PdfValue::name("Annot")),
                    ("Subtype".to_string(), PdfValue::name("Link")),
                    (
                        "Rect".to_string(),
                        PdfValue::rect(x0, cs.map_y(y_bot), x1, cs.map_y(y_top)),
                    ),
                    (
                        "Border".to_string(),
                        PdfValue::Array(vec![PdfValue::Int(0), PdfValue::Int(0), PdfValue::Int(0)]),
                    ),
                    (
                        "A".to_string(),
                        PdfValue::Dict(vec![
                            ("S".to_string(), PdfValue::name("URI")),
                            ("URI".to_string(), PdfValue::LiteralStr(hl.url.clone())),
                        ]),
                    ),
                ]),
                budget,
            )?;
            res.push_link_annot(annot_id);
        }
    }
    Ok(())
}

fn emit_pdf_master_ornaments(
    doc: &mut PdfDocumentBuilder,
    cs: &mut PdfContentStream,
    res: &mut PageResourceCollector,
    fonts: &mut PdfFontTable,
    page: &PageScene,
    backdrop: &pgx2_layout::StampedMasterBackdrop,
    budget: &SecurityBudget,
) -> Result<(), PdfError> {
    let pw = page.width.to_f32();
    let ph = page.height.to_f32();
    let inset = backdrop.border_inset.to_f32().max(4.0);
    let sw = backdrop.border_stroke.to_f32().max(0.6);
    let col = css_color(&backdrop.border_color_hex, ColorRgba8::SLATE_600);

    match backdrop.border_ornament {
        MasterBorderOrnament::None => {}
        MasterBorderOrnament::SingleHairline => {
            cs.save_state();
            cs.set_stroke_color(col);
            cs.set_line_width(sw);
            cs.rect_topdown(
                inset,
                inset,
                (pw - 2.0 * inset).max(8.0),
                (ph - 2.0 * inset).max(8.0),
            );
            cs.stroke();
            cs.restore_state();
        }
        MasterBorderOrnament::DoubleFrame => {
            cs.save_state();
            cs.set_stroke_color(col);
            cs.set_line_width(sw);
            cs.rect_topdown(
                inset,
                inset,
                (pw - 2.0 * inset).max(8.0),
                (ph - 2.0 * inset).max(8.0),
            );
            cs.stroke();
            let in2 = inset + 4.0;
            cs.set_line_width(0.6);
            cs.rect_topdown(
                in2,
                in2,
                (pw - 2.0 * in2).max(4.0),
                (ph - 2.0 * in2).max(4.0),
            );
            cs.stroke();
            cs.restore_state();
        }
        MasterBorderOrnament::CornerCropMarks => {
            let arm = 12.0;
            let x0 = inset;
            let y0 = inset;
            let x1 = pw - inset;
            let y1 = ph - inset;
            for (cx, cy, dx, dy) in [
                (x0, y0, arm, arm),
                (x1, y0, -arm, arm),
                (x0, y1, arm, -arm),
                (x1, y1, -arm, -arm),
            ] {
                draw_pdf_line(cs, cx, cy, cx + dx, cy, 0.75, col);
                draw_pdf_line(cs, cx, cy, cx, cy + dy, 0.75, col);
            }
        }
        MasterBorderOrnament::AcademicHeaderFooterRules => {
            let lx = page.left_margin.to_f32();
            let rx = pw - page.right_margin.to_f32();
            let hy = page.header_y.to_f32() + 8.0;
            let fy = page.footer_y.to_f32() - 14.0;
            draw_pdf_line(cs, lx, hy, rx, hy, 0.75, col);
            draw_pdf_line(cs, lx, fy, rx, fy, 0.75, col);
        }
    }

    if let Some(wm) = &backdrop.watermark_text {
        let fsz = backdrop.watermark_font_size.to_f32();
        let wc = css_color(
            &backdrop.watermark_color_hex,
            ColorRgba8::rgb(148, 163, 184),
        );
        let op_u8 = (backdrop.watermark_opacity.clamp(0.02, 1.0) * 255.0).round() as u8;
        cs.save_state();
        if let Some(gs) = res.ensure_opacity_gs(doc, op_u8, budget)? {
            cs.set_ext_gstate(&gs);
        }
        let est = fonts.measure_text_width_pt(wm, "HelveticaNeue", fsz, true, false, false, 0.0);
        let _ = cs.draw_styled_text_run_topdown(
            fonts,
            wm,
            "HelveticaNeue",
            0.5 * (pw - est),
            0.5 * (ph + 0.6 * fsz),
            fsz,
            true,
            false,
            false,
            wc,
            0.0,
        );
        cs.restore_state();
    }

    Ok(())
}

fn emit_pdf_toc_leader(
    cs: &mut PdfContentStream,
    kind: TocLeaderKind,
    x0: f32,
    x1: f32,
    baseline_y: f32,
    font_size_pt: f32,
    color: ColorRgba8,
) {
    if kind == TocLeaderKind::None || x1 <= x0 + 6.0 {
        return;
    }
    cs.save_state();
    cs.set_stroke_color(color);
    match kind {
        TocLeaderKind::SolidRule => {
            cs.set_line_width(0.75);
            cs.move_to(x0, baseline_y - 2.0);
            cs.line_to(x1, baseline_y - 2.0);
            cs.stroke();
        }
        TocLeaderKind::Dashes => {
            cs.set_line_width(0.8);
            cs.set_dash(&[4.0, 3.0]);
            cs.move_to(x0, baseline_y - 3.0);
            cs.line_to(x1, baseline_y - 3.0);
            cs.stroke();
        }
        TocLeaderKind::Dots | TocLeaderKind::MidDots => {
            let y = if kind == TocLeaderKind::MidDots {
                baseline_y - 0.28 * font_size_pt
            } else {
                baseline_y - 1.2
            };
            cs.set_line_width(1.2);
            cs.set_line_cap(pgx2_drawable::LineCap::Round);
            cs.set_dash(&[1.0, 4.5]);
            cs.move_to(x0, y);
            cs.line_to(x1, y);
            cs.stroke();
        }
        TocLeaderKind::None => {}
    }
    cs.restore_state();
}

fn draw_pdf_line(
    cs: &mut PdfContentStream,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width_pt: f32,
    color: ColorRgba8,
) {
    cs.save_state();
    cs.set_stroke_color(color);
    cs.set_line_width(width_pt);
    cs.move_to(x0, y0);
    cs.line_to(x1, y1);
    cs.stroke();
    cs.restore_state();
}

fn resolve_pdf_media_image<'a>(
    asset_name: &str,
    data_uri: Option<&str>,
    raw_assets: &BTreeMap<String, Vec<u8>>,
    cache: &'a mut BTreeMap<String, RasterImage>,
    budget: &SecurityBudget,
) -> Option<&'a RasterImage> {
    let key = if !asset_name.is_empty() {
        asset_name.to_string()
    } else {
        data_uri.unwrap_or("").chars().take(64).collect()
    };
    if !cache.contains_key(&key) {
        let mut decoded: Option<RasterImage> = None;
        if let Some(raw) = raw_assets
            .get(asset_name)
            .or_else(|| raw_assets.get(&format!("Data/{}", asset_name)))
        {
            decoded = decode_image(raw, budget).ok();
        }
        if decoded.is_none() {
            if let Some(uri) = data_uri {
                if let Some(comma) = uri.find(',') {
                    if let Ok(bytes) = decode_base64(&uri[comma + 1..]) {
                        decoded = decode_image(&bytes, budget).ok();
                    }
                }
            }
        }
        if let Some(img) = decoded {
            cache.insert(key.clone(), img);
        }
    }
    cache.get(&key)
}
