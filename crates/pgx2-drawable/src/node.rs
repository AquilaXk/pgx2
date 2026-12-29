#![forbid(unsafe_code)]

use crate::bezier::{BezierPath, DrawableError, PathVerb, PointF32, RectF32};
use crate::connector::{solve_connector_route, ConnectorCurveKind, ConnectorEndpoint};
use crate::contour_wrap::{ContourObstacle, ContourWrapBitGrid, WrapFitMode, WrapSidePolicy};
use crate::path_ops::{path_contains_point, path_hits_stroke, FillRule};
use crate::presets::ParametricPresetSpec;
use crate::style::{
    ArrowheadKind, DrawableFill, DrawableGraphicStyle, DrawableStroke, DropShadowSpec,
    ReflectionSpec,
};
use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, RectQ26, SecurityBudget};
use pgx2_image::{AlphaMaskBitGrid, ImageAdjustments, ImageScaleFit, RasterImage};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

/// `TSD.ShapeArchive` IWA message identifier.
pub const MSG_TSD_SHAPE: u32 = 3004;
/// `TSD.ImageArchive` IWA message identifier (extensions 100..=103 carry `TSWP.EquationInfo`).
pub const MSG_TSD_IMAGE: u32 = 3005;
/// `TSD.MaskArchive` IWA message identifier.
pub const MSG_TSD_MASK: u32 = 3006;
/// `TSD.GroupArchive` IWA message identifier.
pub const MSG_TSD_GROUP: u32 = 3008;
/// `TSD.ConnectionLineArchive` IWA message identifier (`3009`).
pub const MSG_TSD_CONNECTION_LINE: u32 = 3009;
pub const MSG_TSD_CONNECTION_LINE_LEGACY: u32 = 3014;
/// `TSD.MediaStyleArchive` IWA message identifier (`3016`).
pub const MSG_TSD_MEDIA_STYLE: u32 = 3016;
/// `TP.DrawablesZOrderArchive` IWA message identifier (`10015`).
pub const MSG_TP_DRAWABLES_ZORDER: u32 = 10_015;

/// Seven standard IWA shape-mask presets for `TSD.MaskArchive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PagesMaskPreset7 {
    Rectangle,
    RoundedRectangle,
    Oval,
    Diamond,
    Polygon,
    FivePointStar,
    Callout,
}

impl PagesMaskPreset7 {
    pub const ALL_7: [Self; 7] = [
        Self::Rectangle,
        Self::RoundedRectangle,
        Self::Oval,
        Self::Diamond,
        Self::Polygon,
        Self::FivePointStar,
        Self::Callout,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub enum VectorPathSource {
    Preset(ParametricPresetSpec),
    CustomBezier {
        path: BezierPath,
        fill_rule: FillRule,
    },
}

impl Default for VectorPathSource {
    fn default() -> Self {
        Self::Preset(ParametricPresetSpec::default())
    }
}

impl VectorPathSource {
    pub fn resolve_local_path(&self, frame: RectF32) -> (BezierPath, FillRule) {
        match self {
            Self::Preset(spec) => (spec.build_bezier_path(frame), spec.kind.default_fill_rule()),
            Self::CustomBezier { path, fill_rule } => (path.fit_into_rect(frame), *fill_rule),
        }
    }

    pub fn interior_text_box(&self, frame: RectF32, padding_ltrb: [f32; 4]) -> RectF32 {
        match self {
            Self::Preset(spec) => spec.interior_text_box(frame, padding_ltrb),
            Self::CustomBezier { .. } => frame.inset_ltrb(
                padding_ltrb[0],
                padding_ltrb[1],
                padding_ltrb[2],
                padding_ltrb[3],
            ),
        }
    }

    pub fn encode_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        match self {
            Self::Preset(spec) => {
                msg.set_varint(1, 0);
                msg.set_bytes(2, spec.encode_path_source_bytes());
            }
            Self::CustomBezier { path, fill_rule } => {
                msg.set_varint(1, 1);
                msg.set_str(3, &path.to_svg_d(3));
                msg.set_varint(
                    4,
                    match fill_rule {
                        FillRule::NonZero => 0,
                        FillRule::EvenOdd => 1,
                    },
                );
            }
        }
        msg.encode()
    }

    pub fn decode_bytes(bytes: &[u8]) -> Result<Self, DrawableError> {
        let msg = RawMessage::decode(bytes).map_err(|_| DrawableError::WireDecode("path_src"))?;
        if msg.get_varint(1).unwrap_or(0) == 1 {
            let d = msg.get_str(3).ok().flatten().unwrap_or("");
            let path = BezierPath::parse_svg_d(d)?;
            let fill_rule = if msg.get_varint(4).unwrap_or(0) == 1 {
                FillRule::EvenOdd
            } else {
                FillRule::NonZero
            };
            Ok(Self::CustomBezier { path, fill_rule })
        } else {
            let pb = msg.get_bytes(2).unwrap_or(bytes);
            let spec = ParametricPresetSpec::decode_path_source_bytes(pb)
                .map_err(|_| DrawableError::WireDecode("preset_spec"))?;
            Ok(Self::Preset(spec))
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageMaskSpec {
    pub crop_norm_rect: RectF32,
    pub mask_shape: VectorPathSource,
}

impl Default for ImageMaskSpec {
    fn default() -> Self {
        Self {
            crop_norm_rect: RectF32::from_xywh(0.0, 0.0, 1.0, 1.0),
            mask_shape: VectorPathSource::default(),
        }
    }
}

impl ImageMaskSpec {
    pub fn from_pages_preset7(preset: PagesMaskPreset7) -> Self {
        use crate::presets::PresetShapeKind;
        let kind = match preset {
            PagesMaskPreset7::Rectangle => PresetShapeKind::Rectangle,
            PagesMaskPreset7::RoundedRectangle => PresetShapeKind::RoundedRectangle,
            PagesMaskPreset7::Oval => PresetShapeKind::Ellipse,
            PagesMaskPreset7::Diamond => PresetShapeKind::Diamond,
            PagesMaskPreset7::Polygon => PresetShapeKind::RegularPolygon,
            PagesMaskPreset7::FivePointStar => PresetShapeKind::Star,
            PagesMaskPreset7::Callout => PresetShapeKind::SpeechBubbleCallout,
        };
        Self {
            crop_norm_rect: RectF32::from_xywh(0.0, 0.0, 1.0, 1.0),
            mask_shape: VectorPathSource::Preset(ParametricPresetSpec::for_kind(kind)),
        }
    }

    pub fn encode_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        msg.set_f32(1, self.crop_norm_rect.min_x);
        msg.set_f32(2, self.crop_norm_rect.min_y);
        msg.set_f32(3, self.crop_norm_rect.width());
        msg.set_f32(4, self.crop_norm_rect.height());
        msg.set_bytes(5, self.mask_shape.encode_bytes());
        msg.encode()
    }

    pub fn decode_bytes(bytes: &[u8]) -> Result<Self, DrawableError> {
        let msg = RawMessage::decode(bytes).map_err(|_| DrawableError::WireDecode("mask"))?;
        let x = msg.get_f32(1).unwrap_or(0.0).clamp(0.0, 1.0);
        let y = msg.get_f32(2).unwrap_or(0.0).clamp(0.0, 1.0);
        let w = msg.get_f32(3).unwrap_or(1.0).clamp(0.01, 1.0);
        let h = msg.get_f32(4).unwrap_or(1.0).clamp(0.01, 1.0);
        let mask_shape = match msg.get_bytes(5) {
            Some(mb) => VectorPathSource::decode_bytes(mb)?,
            None => VectorPathSource::default(),
        };
        Ok(Self {
            crop_norm_rect: RectF32::from_xywh(x, y, w, h),
            mask_shape,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RasterMediaSpec {
    pub asset_name: String,
    pub data_id: u64,
    pub natural_pixel_size: Option<(u32, u32)>,
    pub adjustments: ImageAdjustments,
    pub scale_fit: ImageScaleFit,
    pub mask: Option<ImageMaskSpec>,
}

impl RasterMediaSpec {
    pub fn new(asset_name: impl Into<String>, data_id: u64) -> Self {
        Self {
            asset_name: asset_name.into(),
            data_id,
            natural_pixel_size: None,
            adjustments: ImageAdjustments::default(),
            scale_fit: ImageScaleFit::ScaleToFillCrop,
            mask: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawableWrapSpec {
    pub fit_mode: WrapFitMode,
    pub side_policy: WrapSidePolicy,
    pub margin_pt: f32,
}

impl Default for DrawableWrapSpec {
    fn default() -> Self {
        Self {
            fit_mode: WrapFitMode::AroundContour,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt: 12.0,
        }
    }
}

impl DrawableWrapSpec {
    pub fn none_overlay() -> Self {
        Self {
            fit_mode: WrapFitMode::NoneOverlay,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt: 0.0,
        }
    }

    pub fn contour(margin_pt: f32) -> Self {
        Self {
            fit_mode: WrapFitMode::AroundContour,
            side_policy: WrapSidePolicy::BothSides,
            margin_pt: margin_pt.max(0.0),
        }
    }

    pub fn alpha_channel(margin_pt: f32, alpha_threshold: u8) -> Self {
        Self {
            fit_mode: WrapFitMode::AroundAlphaChannel { alpha_threshold },
            side_policy: WrapSidePolicy::BothSides,
            margin_pt: margin_pt.max(0.0),
        }
    }

    pub fn encode_exterior_wrap_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        match self.fit_mode {
            WrapFitMode::NoneOverlay => {
                msg.set_varint(1, 5);
                msg.set_varint(2, self.side_policy as u64);
                msg.set_f32(4, 0.0);
            }
            WrapFitMode::AroundBoundingBox => {
                msg.set_varint(1, 1);
                msg.set_varint(2, self.side_policy as u64);
                msg.set_varint(3, 0);
                msg.set_f32(4, self.margin_pt);
            }
            WrapFitMode::AroundContour => {
                msg.set_varint(1, 2);
                msg.set_varint(2, self.side_policy as u64);
                msg.set_varint(3, 1);
                msg.set_f32(4, self.margin_pt);
            }
            WrapFitMode::AroundAlphaChannel { alpha_threshold } => {
                msg.set_varint(1, 3);
                msg.set_varint(2, self.side_policy as u64);
                msg.set_varint(3, 2);
                msg.set_f32(4, self.margin_pt);
                msg.set_f32(5, (alpha_threshold as f32) / 255.0);
            }
            WrapFitMode::AboveAndBelow => {
                msg.set_varint(1, 4);
                msg.set_varint(2, self.side_policy as u64);
                msg.set_f32(4, self.margin_pt);
            }
        }
        msg.encode()
    }

    pub fn decode_exterior_wrap_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(bytes)?;
        let kind = msg.get_varint(1).unwrap_or(1);
        let is_native_tsd = msg.get_varint(6).is_some();
        let side_policy = if is_native_tsd {
            match msg.get_varint(2).unwrap_or(2) {
                0 => WrapSidePolicy::LeftOnly,
                1 => WrapSidePolicy::RightOnly,
                _ => WrapSidePolicy::BothSides,
            }
        } else {
            WrapSidePolicy::from_u64(msg.get_varint(2).unwrap_or(0))
        };
        let fit_sub = msg.get_varint(3).unwrap_or(0);
        let margin_pt = msg.get_f32(4).unwrap_or(12.0).max(0.0);
        let alpha_norm = msg.get_f32(5).unwrap_or(0.5).clamp(0.01, 0.99);
        let alpha_threshold = (alpha_norm * 255.0).round() as u8;

        let fit_mode = if is_native_tsd {
            match kind {
                0 | 3 | 5 => WrapFitMode::NoneOverlay,
                2 => WrapFitMode::AboveAndBelow,
                _ => match fit_sub {
                    0 => WrapFitMode::AroundBoundingBox,
                    _ => WrapFitMode::AroundContour,
                },
            }
        } else {
            match kind {
                0 | 5 => WrapFitMode::NoneOverlay,
                2 => WrapFitMode::AroundContour,
                3 => WrapFitMode::AroundAlphaChannel { alpha_threshold },
                4 => WrapFitMode::AboveAndBelow,
                _ => match fit_sub {
                    1 => WrapFitMode::AroundContour,
                    2 => WrapFitMode::AroundAlphaChannel { alpha_threshold },
                    _ => WrapFitMode::AroundBoundingBox,
                },
            }
        };
        Ok(Self {
            fit_mode,
            side_policy,
            margin_pt,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawableTransformSpec {
    pub frame: RectF32,
    pub rotation_deg: f32,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl Default for DrawableTransformSpec {
    fn default() -> Self {
        Self {
            frame: RectF32::from_xywh(72.0, 72.0, 180.0, 120.0),
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
        }
    }
}

impl DrawableTransformSpec {
    pub fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            frame: RectF32::from_xywh(x, y, w, h),
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
        }
    }

    pub fn with_rotation(mut self, deg: f32) -> Self {
        self.rotation_deg = deg;
        self
    }

    pub fn to_world_affine_q26(&self) -> Affine2DQ26 {
        let center_q26 = self.frame.center().to_q26();
        let mut xf = Affine2DQ26::IDENTITY;
        if self.flip_x || self.flip_y {
            let sx = if self.flip_x { -1.0 } else { 1.0 };
            let sy = if self.flip_y { -1.0 } else { 1.0 };
            let to_origin = Affine2DQ26::translate(Q26Pt(-center_q26.x.0), Q26Pt(-center_q26.y.0));
            let scale = Affine2DQ26::scale(sx, sy);
            let back = Affine2DQ26::translate(center_q26.x, center_q26.y);
            xf = to_origin.compose(scale).compose(back);
        }
        if self.rotation_deg.abs() > 1.0e-3 {
            let rot = Affine2DQ26::rotation_deg_around(self.rotation_deg, center_q26);
            xf = xf.compose(rot);
        }
        xf
    }

    pub fn world_aabb_q26(&self) -> RectQ26 {
        self.to_world_affine_q26()
            .transformed_aabb(self.frame.to_q26())
    }

    pub fn encode_geometry_bytes(&self) -> Vec<u8> {
        let mut pt = RawMessage::default();
        pt.set_f32(1, self.frame.min_x);
        pt.set_f32(2, self.frame.min_y);

        let mut sz = RawMessage::default();
        sz.set_f32(1, self.frame.width());
        sz.set_f32(2, self.frame.height());

        let mut flags = 3u64;
        if self.flip_x {
            flags |= 4;
        }
        if self.flip_y {
            flags |= 8;
        }

        let mut gm = RawMessage::default();
        gm.set_bytes(1, pt.encode());
        gm.set_bytes(2, sz.encode());
        gm.set_varint(3, flags);
        if self.rotation_deg.abs() > 1.0e-4 {
            gm.set_f32(4, self.rotation_deg);
        }
        gm.encode()
    }

    pub fn decode_geometry_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let gm = RawMessage::decode(bytes)?;
        let (mut x, mut y) = (72.0f32, 72.0f32);
        let (mut w, mut h) = (180.0f32, 120.0f32);
        if let Some(pb) = gm.get_bytes(1) {
            let pm = RawMessage::decode(pb)?;
            x = pm.get_f32(1).unwrap_or(x);
            y = pm.get_f32(2).unwrap_or(y);
        }
        if let Some(sb) = gm.get_bytes(2) {
            let sm = RawMessage::decode(sb)?;
            w = sm.get_f32(1).unwrap_or(w).max(1.0);
            h = sm.get_f32(2).unwrap_or(h).max(1.0);
        }
        let flags = gm.get_varint(3).unwrap_or(3);
        let rotation_deg = gm.get_f32(4).unwrap_or(0.0);
        Ok(Self {
            frame: RectF32::from_xywh(x, y, w, h),
            rotation_deg,
            flip_x: (flags & 4) != 0,
            flip_y: (flags & 8) != 0,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawableContent {
    VectorShape {
        path_source: VectorPathSource,
        text_caption: String,
    },
    RasterMedia(RasterMediaSpec),
    Group {
        children: Vec<DrawableNode>,
    },
    ConnectionLine {
        start: ConnectorEndpoint,
        end: ConnectorEndpoint,
        curve: ConnectorCurveKind,
    },
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DrawableNode {
    pub id: ObjectId,
    pub page_index: u32,
    pub z_order: u32,
    pub transform: DrawableTransformSpec,
    pub style: DrawableGraphicStyle,
    pub wrap: DrawableWrapSpec,
    pub accessibility_description: String,
    pub locked: bool,
    pub content: DrawableContent,
}

impl DrawableNode {
    /// Creates a new `DrawableNode` with default graphic style and overlay wrap.
    pub fn new(id: ObjectId, transform: DrawableTransformSpec, content: DrawableContent) -> Self {
        Self {
            id,
            page_index: 0,
            z_order: 0,
            transform,
            style: DrawableGraphicStyle::default(),
            wrap: DrawableWrapSpec::default(),
            accessibility_description: String::new(),
            locked: false,
            content,
        }
    }

    pub fn with_page_and_z(mut self, page_index: u32, z_order: u32) -> Self {
        self.page_index = page_index;
        self.z_order = z_order;
        self
    }

    pub fn with_style(mut self, style: DrawableGraphicStyle) -> Self {
        self.style = style;
        self
    }

    pub fn with_wrap(mut self, wrap: DrawableWrapSpec) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn with_accessibility_description(mut self, description: impl Into<String>) -> Self {
        self.accessibility_description = description.into();
        self
    }

    pub fn max_group_depth(&self) -> u32 {
        match &self.content {
            DrawableContent::Group { children } => {
                1 + children
                    .iter()
                    .map(|c| c.max_group_depth())
                    .max()
                    .unwrap_or(0)
            }
            _ => 0,
        }
    }

    pub fn collect_frame_lookup(
        &self,
        parent_xf: Affine2DQ26,
        map: &mut BTreeMap<ObjectId, RectF32>,
    ) {
        let local_xf = self.transform.to_world_affine_q26();
        let combined = local_xf.compose(parent_xf);
        let world_rect =
            RectF32::from_q26(combined.transformed_aabb(self.transform.frame.to_q26()));
        map.insert(self.id, world_rect);
        if let DrawableContent::Group { children } = &self.content {
            for child in children {
                child.collect_frame_lookup(combined, map);
            }
        }
    }

    pub fn append_wrap_obstacles(
        &self,
        parent_xf: Affine2DQ26,
        alpha_lookup: &dyn Fn(&str, u8) -> Option<AlphaMaskBitGrid>,
        node_frames: &BTreeMap<ObjectId, RectF32>,
        out: &mut Vec<ContourObstacle>,
    ) {
        if self.wrap.fit_mode == WrapFitMode::NoneOverlay {
            return;
        }
        let world_xf = self.transform.to_world_affine_q26().compose(parent_xf);

        match &self.content {
            DrawableContent::VectorShape { path_source, .. } => {
                let (local_path, fill_rule) = path_source.resolve_local_path(self.transform.frame);
                let stroke_pad = self
                    .style
                    .stroke
                    .as_ref()
                    .filter(|s| s.width_pt.is_finite() && s.width_pt > 0.0 && s.color.a > 0)
                    .map_or(0.0, |s| s.width_pt * 0.5);
                out.push(ContourObstacle::from_bezier_path(
                    self.id,
                    &local_path,
                    world_xf,
                    self.wrap.margin_pt + stroke_pad,
                    self.wrap.fit_mode,
                    self.wrap.side_policy,
                    fill_rule,
                ));
            }
            DrawableContent::RasterMedia(media) => {
                let stroke_pad = self
                    .style
                    .stroke
                    .as_ref()
                    .filter(|s| s.width_pt.is_finite() && s.width_pt > 0.0 && s.color.a > 0)
                    .map_or(0.0, |s| s.width_pt * 0.5);
                if let Some(mask) = &media.mask {
                    let f = self.transform.frame;
                    let c = mask.crop_norm_rect;
                    let mask_frame = RectF32::from_xywh(
                        f.min_x + c.min_x * f.width(),
                        f.min_y + c.min_y * f.height(),
                        (c.width() * f.width()).max(1.0),
                        (c.height() * f.height()).max(1.0),
                    );
                    let (mask_path, fill_rule) = mask.mask_shape.resolve_local_path(mask_frame);
                    let mode = match self.wrap.fit_mode {
                        WrapFitMode::AroundAlphaChannel { .. } => WrapFitMode::AroundContour,
                        other => other,
                    };
                    out.push(ContourObstacle::from_bezier_path(
                        self.id,
                        &mask_path,
                        world_xf,
                        self.wrap.margin_pt + stroke_pad,
                        mode,
                        self.wrap.side_policy,
                        fill_rule,
                    ));
                    return;
                }
                if let WrapFitMode::AroundAlphaChannel { alpha_threshold } = self.wrap.fit_mode {
                    if let Some(grid) = alpha_lookup(&media.asset_name, alpha_threshold) {
                        out.push(ContourObstacle::from_alpha_mask(
                            self.id,
                            &grid,
                            self.transform.frame.to_q26(),
                            world_xf,
                            self.wrap.margin_pt + stroke_pad,
                            alpha_threshold,
                            self.wrap.side_policy,
                        ));
                        return;
                    }
                }
                out.push(ContourObstacle::from_bounding_box(
                    self.id,
                    world_xf.transformed_aabb(self.transform.frame.to_q26()),
                    self.wrap.margin_pt + stroke_pad,
                    self.wrap.fit_mode == WrapFitMode::AboveAndBelow,
                    self.wrap.side_policy,
                ));
            }
            DrawableContent::Group { children } => {
                if matches!(
                    self.wrap.fit_mode,
                    WrapFitMode::AroundBoundingBox | WrapFitMode::AboveAndBelow
                ) {
                    let max_stroke_pad = children
                        .iter()
                        .filter_map(|c| c.style.stroke.as_ref())
                        .filter(|s| s.width_pt.is_finite() && s.width_pt > 0.0 && s.color.a > 0)
                        .map(|s| s.width_pt * 0.5)
                        .fold(0.0f32, f32::max);
                    out.push(ContourObstacle::from_bounding_box(
                        self.id,
                        world_xf.transformed_aabb(self.transform.frame.to_q26()),
                        self.wrap.margin_pt + max_stroke_pad,
                        self.wrap.fit_mode == WrapFitMode::AboveAndBelow,
                        self.wrap.side_policy,
                    ));
                } else {
                    for child in children {
                        let mut inherited = child.clone();
                        if inherited.wrap.fit_mode == WrapFitMode::NoneOverlay {
                            inherited.wrap = self.wrap;
                        }
                        inherited.append_wrap_obstacles(world_xf, alpha_lookup, node_frames, out);
                    }
                }
            }
            DrawableContent::ConnectionLine { start, end, curve } => {
                let routed = solve_connector_route(
                    *start,
                    *end,
                    *curve,
                    self.style.stroke.as_ref(),
                    node_frames,
                );
                out.push(ContourObstacle::from_bezier_path(
                    self.id,
                    &routed.full_path,
                    parent_xf,
                    self.wrap.margin_pt.max(2.0),
                    self.wrap.fit_mode,
                    self.wrap.side_policy,
                    FillRule::NonZero,
                ));
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawableHitZone {
    FillInterior,
    StrokeOutline,
    ConnectorLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawableHitResult {
    pub drawable_id: ObjectId,
    pub zone: DrawableHitZone,
    pub z_order: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct DrawableSceneLayer {
    pub nodes: Vec<DrawableNode>,
}

impl DrawableSceneLayer {
    pub fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    pub fn push_node(&mut self, node: DrawableNode) {
        self.nodes.push(node);
    }

    pub fn validate_budget(&self, budget: &SecurityBudget) -> Result<(), DrawableError> {
        if budget.validate().is_err() {
            return Err(DrawableError::InvalidDimensions);
        }
        for n in &self.nodes {
            let depth = n.max_group_depth();
            let max_d = budget.max_drawable_group_depth() as u32;
            if depth > max_d {
                return Err(DrawableError::MaxGroupDepthExceeded {
                    depth,
                    max_depth: max_d,
                });
            }
        }
        Ok(())
    }

    pub fn page_nodes_sorted(&self, page_index: u32) -> Vec<&DrawableNode> {
        let mut list: Vec<&DrawableNode> = self
            .nodes
            .iter()
            .filter(|n| n.page_index == page_index)
            .collect();
        list.sort_by_key(|n| (n.z_order, n.id.0));
        list
    }

    pub fn page_frame_lookup(&self, page_index: u32) -> BTreeMap<ObjectId, RectF32> {
        let mut map = BTreeMap::new();
        for n in self.page_nodes_sorted(page_index) {
            n.collect_frame_lookup(Affine2DQ26::IDENTITY, &mut map);
        }
        map
    }

    pub fn build_page_contour_wrap_grid(
        &self,
        page_index: u32,
        decoded_images: &BTreeMap<String, RasterImage>,
    ) -> ContourWrapBitGrid {
        let frames = self.page_frame_lookup(page_index);
        let mut obstacles = Vec::new();
        let alpha_lookup = |name: &str, thresh: u8| -> Option<AlphaMaskBitGrid> {
            let img = decoded_images
                .get(name)
                .or_else(|| decoded_images.get(&format!("Data/{}", name)))?;
            Some(img.alpha_bitgrid(thresh))
        };
        for node in self.page_nodes_sorted(page_index) {
            node.append_wrap_obstacles(
                Affine2DQ26::IDENTITY,
                &alpha_lookup,
                &frames,
                &mut obstacles,
            );
        }
        ContourWrapBitGrid::build_from_obstacles(&obstacles)
    }

    pub fn hit_test_page(&self, page_index: u32, pt: PointF32) -> Option<DrawableHitResult> {
        let frames = self.page_frame_lookup(page_index);
        let sorted = self.page_nodes_sorted(page_index);
        for node in sorted.into_iter().rev() {
            if let Some(hit) = hit_test_single_node(node, Affine2DQ26::IDENTITY, pt, &frames) {
                return Some(hit);
            }
        }
        None
    }

    pub fn hit_test_page_q26(&self, page_index: u32, pt: PointQ26) -> Option<DrawableHitResult> {
        self.hit_test_page(page_index, PointF32::from_q26(pt))
    }

    pub fn encode_to_iwa_objects(&self) -> Vec<ArchiveObject> {
        let mut out = Vec::new();
        for node in &self.nodes {
            encode_node_recursive(node, &mut out);
        }
        out
    }

    pub fn decode_from_iwa_objects(objects: &[ArchiveObject]) -> Result<Self, DrawableError> {
        let mut by_id: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
        let mut child_ids = std::collections::BTreeSet::new();
        let mut z_order_map: BTreeMap<ObjectId, u32> = BTreeMap::new();
        for obj in objects {
            by_id.insert(obj.id, obj);
            if obj.primary_type() == Some(MSG_TSD_GROUP) {
                if let Some(msg) = obj.primary_message() {
                    for cb in msg.get_all_bytes(2) {
                        if let Ok(cid) = decode_reference(cb) {
                            child_ids.insert(cid);
                        }
                    }
                }
            } else if obj.primary_type() == Some(MSG_TP_DRAWABLES_ZORDER) {
                if let Some(msg) = obj.primary_message() {
                    for (idx, rb) in msg.get_all_bytes(1).into_iter().enumerate() {
                        if let Ok(did) = decode_reference(rb) {
                            z_order_map.entry(did).or_insert(idx as u32);
                        }
                    }
                }
            }
        }

        let mut nodes = Vec::new();
        for obj in objects {
            if child_ids.contains(&obj.id) {
                continue;
            }
            if matches!(
                obj.primary_type(),
                Some(
                    MSG_TSD_SHAPE
                        | MSG_TSWP_SHAPE_INFO
                        | MSG_TSD_IMAGE
                        | MSG_TSD_GROUP
                        | MSG_TSD_CONNECTION_LINE
                        | MSG_TSD_CONNECTION_LINE_LEGACY
                )
            ) {
                if let Some(mut node) = decode_node_recursive(obj, &by_id, 0)? {
                    if let Some(&auth_z) = z_order_map.get(&node.id) {
                        node.z_order = auth_z;
                    }
                    nodes.push(node);
                }
            }
        }
        nodes.sort_by_key(|n| (n.page_index, n.z_order, n.id.0));
        Ok(Self { nodes })
    }
}

fn hit_test_single_node(
    node: &DrawableNode,
    parent_xf: Affine2DQ26,
    pt: PointF32,
    frames: &BTreeMap<ObjectId, RectF32>,
) -> Option<DrawableHitResult> {
    let world_xf = node.transform.to_world_affine_q26().compose(parent_xf);
    let stroke_w = node
        .style
        .stroke
        .as_ref()
        .map(|s| s.width_pt)
        .unwrap_or(1.0);

    match &node.content {
        DrawableContent::Group { children } => {
            for child in children.iter().rev() {
                if let Some(hit) = hit_test_single_node(child, world_xf, pt, frames) {
                    return Some(hit);
                }
            }
            None
        }
        DrawableContent::VectorShape { path_source, .. } => {
            let (local_path, fill_rule) = path_source.resolve_local_path(node.transform.frame);
            let world_path = local_path.transformed_affine_q26(world_xf);
            if node.style.fill != DrawableFill::None
                && path_contains_point(&world_path, pt, fill_rule, 0.35)
            {
                return Some(DrawableHitResult {
                    drawable_id: node.id,
                    zone: DrawableHitZone::FillInterior,
                    z_order: node.z_order,
                });
            }
            if node.style.stroke.is_some()
                && path_hits_stroke(&world_path, pt, stroke_w + 2.0, 0.35)
            {
                return Some(DrawableHitResult {
                    drawable_id: node.id,
                    zone: DrawableHitZone::StrokeOutline,
                    z_order: node.z_order,
                });
            }
            None
        }
        DrawableContent::RasterMedia(media) => {
            let (local_path, fill_rule) = match &media.mask {
                Some(m) => m.mask_shape.resolve_local_path(node.transform.frame),
                None => (BezierPath::rect(node.transform.frame), FillRule::NonZero),
            };
            let world_path = local_path.transformed_affine_q26(world_xf);
            if path_contains_point(&world_path, pt, fill_rule, 0.35) {
                Some(DrawableHitResult {
                    drawable_id: node.id,
                    zone: DrawableHitZone::FillInterior,
                    z_order: node.z_order,
                })
            } else {
                None
            }
        }
        DrawableContent::ConnectionLine { start, end, curve } => {
            let routed =
                solve_connector_route(*start, *end, *curve, node.style.stroke.as_ref(), frames);
            let world_path = routed.full_path.transformed_affine_q26(parent_xf);
            if path_hits_stroke(&world_path, pt, stroke_w.max(2.0) + 4.0, 0.35) {
                Some(DrawableHitResult {
                    drawable_id: node.id,
                    zone: DrawableHitZone::ConnectorLine,
                    z_order: node.z_order,
                })
            } else {
                None
            }
        }
    }
}

fn encode_base_drawable_envelope(node: &DrawableNode) -> RawMessage {
    let mut dr = RawMessage::default();
    dr.set_bytes(1, node.transform.encode_geometry_bytes());
    dr.set_bytes(4, node.wrap.encode_exterior_wrap_bytes());
    if !node.accessibility_description.is_empty() {
        dr.set_str(8, &node.accessibility_description);
    }
    if node.locked {
        dr.set_bool(5, true);
    }
    dr.set_varint(14, node.page_index as u64);
    dr.set_varint(15, node.z_order as u64);
    dr.set_bytes(20, encode_inline_style(&node.style));
    dr
}

fn encode_inline_style(style: &DrawableGraphicStyle) -> Vec<u8> {
    let mut sm = RawMessage::default();
    sm.set_bytes(1, style.fill.encode_tsd_fill_bytes());
    if let Some(st) = &style.stroke {
        sm.set_bytes(2, st.encode_tsd_stroke_bytes());
    }
    sm.set_f32(3, style.opacity);
    if let Some(sh) = &style.shadow {
        sm.set_bytes(4, sh.encode_tsd_shadow_bytes());
    }
    sm.set_f32(6, style.text_inset_ltrb_pt[0]);
    sm.set_f32(7, style.text_inset_ltrb_pt[1]);
    sm.set_f32(8, style.text_inset_ltrb_pt[2]);
    sm.set_f32(9, style.text_inset_ltrb_pt[3]);
    sm.encode()
}

fn decode_inline_style(bytes: &[u8]) -> Result<DrawableGraphicStyle, DrawableError> {
    let sm = RawMessage::decode(bytes).map_err(|_| DrawableError::WireDecode("inline_style"))?;
    let fill = sm
        .get_bytes(1)
        .map(DrawableFill::decode_tsd_fill_bytes)
        .transpose()
        .map_err(|_| DrawableError::WireDecode("fill"))?
        .unwrap_or(DrawableFill::None);
    let stroke = sm
        .get_bytes(2)
        .map(DrawableStroke::decode_tsd_stroke_bytes)
        .transpose()
        .map_err(|_| DrawableError::WireDecode("stroke"))?
        .flatten();
    let opacity = sm.get_f32(3).unwrap_or(1.0).clamp(0.0, 1.0);
    let shadow = sm
        .get_bytes(4)
        .map(DropShadowSpec::decode_tsd_shadow_bytes)
        .transpose()
        .map_err(|_| DrawableError::WireDecode("shadow"))?
        .flatten();
    Ok(DrawableGraphicStyle {
        fill,
        stroke,
        opacity,
        shadow,
        reflection: None,
        text_inset_ltrb_pt: [
            sm.get_f32(6).unwrap_or(8.0),
            sm.get_f32(7).unwrap_or(6.0),
            sm.get_f32(8).unwrap_or(8.0),
            sm.get_f32(9).unwrap_or(6.0),
        ],
    })
}

fn encode_node_recursive(node: &DrawableNode, out: &mut Vec<ArchiveObject>) {
    let dr = encode_base_drawable_envelope(node);
    match &node.content {
        DrawableContent::VectorShape {
            path_source,
            text_caption,
        } => {
            let mut msg = RawMessage::default();
            msg.set_bytes(1, dr.encode());
            msg.set_bytes(3, path_source.encode_bytes());
            if !text_caption.is_empty() {
                msg.set_str(9, text_caption);
            }
            out.push(ArchiveObject::new_single(
                node.id,
                MSG_TSD_SHAPE,
                vec![1, 0, 5],
                msg,
            ));
        }
        DrawableContent::RasterMedia(media) => {
            let mut msg = RawMessage::default();
            msg.set_bytes(1, dr.encode());
            if media.data_id > 0 {
                let mut dref = RawMessage::default();
                dref.set_varint(1, media.data_id);
                msg.set_bytes(11, dref.encode());
            }
            msg.set_str(12, &media.asset_name);
            if let Some((pw, ph)) = media.natural_pixel_size {
                let mut nsz = RawMessage::default();
                nsz.set_f32(1, pw as f32);
                nsz.set_f32(2, ph as f32);
                msg.set_bytes(9, nsz.encode());
            }
            if let Some(mask) = &media.mask {
                msg.set_bytes(15, mask.encode_bytes());
            }
            out.push(ArchiveObject::new_single(
                node.id,
                MSG_TSD_IMAGE,
                vec![1, 0, 5],
                msg,
            ));
        }
        DrawableContent::Group { children } => {
            for c in children {
                encode_node_recursive(c, out);
            }
            let mut msg = RawMessage::default();
            msg.set_bytes(1, dr.encode());
            let mut refs = Vec::with_capacity(children.len());
            let mut ref_blobs = Vec::with_capacity(children.len());
            for c in children {
                refs.push(c.id);
                ref_blobs.push(encode_reference(c.id));
            }
            if !ref_blobs.is_empty() {
                msg.replace_repeated_bytes(2, ref_blobs);
            }
            let mut obj = ArchiveObject::new_single(node.id, MSG_TSD_GROUP, vec![1, 0, 5], msg);
            if !refs.is_empty() {
                obj.set_object_references(refs);
            }
            out.push(obj);
        }
        DrawableContent::ConnectionLine { start, end, curve } => {
            let mut msg = RawMessage::default();
            msg.set_bytes(1, dr.encode());
            msg.set_bytes(5, start.encode_bytes());
            msg.set_bytes(6, end.encode_bytes());
            msg.set_bytes(7, curve.encode_bytes());
            out.push(ArchiveObject::new_single(
                node.id,
                MSG_TSD_CONNECTION_LINE,
                vec![1, 0, 5],
                msg,
            ));
        }
    }
}

type DecodedBaseEnvelope = (
    DrawableTransformSpec,
    DrawableWrapSpec,
    String,
    bool,
    u32,
    u32,
    DrawableGraphicStyle,
);

fn try_decode_geometry_strict(bytes: &[u8]) -> Option<DrawableTransformSpec> {
    let gm = RawMessage::decode(bytes).ok()?;
    let pb = gm.get_bytes(1)?;
    let sb = gm.get_bytes(2)?;
    let pm = RawMessage::decode(pb).ok()?;
    let sm = RawMessage::decode(sb).ok()?;
    let x = pm.get_f32(1)?;
    let y = pm.get_f32(2)?;
    let w = sm.get_f32(1)?;
    let h = sm.get_f32(2)?;
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.5 || h <= 0.5
    {
        return None;
    }
    let flags = gm.get_varint(3).unwrap_or(3);
    let rotation_deg = gm.get_f32(4).unwrap_or(0.0);
    Some(DrawableTransformSpec {
        frame: RectF32::from_xywh(x, y, w.max(1.0), h.max(1.0)),
        rotation_deg,
        flip_x: (flags & 4) != 0,
        flip_y: (flags & 8) != 0,
    })
}

fn decode_base_envelope(
    dr_bytes: &[u8],
    is_image: bool,
) -> Result<DecodedBaseEnvelope, DrawableError> {
    let dr = RawMessage::decode(dr_bytes).map_err(|_| DrawableError::WireDecode("drawable_env"))?;
    let mut inner_dr: Option<RawMessage> = None;
    let mut transform = match dr.get_bytes(1) {
        Some(gb) => {
            if let Some(t) = try_decode_geometry_strict(gb) {
                t
            } else if let Ok(nested) = RawMessage::decode(gb) {
                let nested_t = nested
                    .get_bytes(1)
                    .and_then(try_decode_geometry_strict)
                    .or_else(|| {
                        let b2 = nested.get_bytes(1)?;
                        let m2 = RawMessage::decode(b2).ok()?;
                        try_decode_geometry_strict(m2.get_bytes(1)?)
                    });
                inner_dr = Some(nested);
                match nested_t {
                    Some(t) => t,
                    None => DrawableTransformSpec::decode_geometry_bytes(gb)
                        .map_err(|_| DrawableError::WireDecode("geometry"))?,
                }
            } else {
                DrawableTransformSpec::decode_geometry_bytes(gb)
                    .map_err(|_| DrawableError::WireDecode("geometry"))?
            }
        }
        None => DrawableTransformSpec::default(),
    };
    let is_native_drawable =
        dr.get_bytes(2).is_some() || dr.get_bytes(3).is_some() || inner_dr.is_some();
    if is_native_drawable && transform.rotation_deg.abs() > 1.0e-4 {
        let mut cw = (-transform.rotation_deg) % 360.0;
        if cw > 180.0 {
            cw -= 360.0;
        } else if cw <= -180.0 {
            cw += 360.0;
        }
        transform.rotation_deg = cw;
    }
    let wrap_bytes = dr
        .get_bytes(4)
        .or_else(|| dr.get_bytes(3))
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_bytes(4)))
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_bytes(3)));
    let wrap = match wrap_bytes {
        Some(wb) => DrawableWrapSpec::decode_exterior_wrap_bytes(wb)
            .map_err(|_| DrawableError::WireDecode("wrap"))?,
        None => DrawableWrapSpec::none_overlay(),
    };
    let desc = dr
        .get_str(8)
        .ok()
        .flatten()
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_str(8).ok().flatten()))
        .or_else(|| {
            if !is_native_drawable {
                dr.get_str(6)
                    .ok()
                    .flatten()
                    .or_else(|| inner_dr.as_ref().and_then(|m| m.get_str(6).ok().flatten()))
            } else {
                None
            }
        })
        .unwrap_or("")
        .to_string();
    let locked = dr
        .get_bool(5)
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_bool(5)))
        .or_else(|| {
            if !is_native_drawable {
                dr.get_bool(7)
                    .or_else(|| inner_dr.as_ref().and_then(|m| m.get_bool(7)))
            } else {
                None
            }
        })
        .unwrap_or(false);
    let page_index = dr
        .get_varint(14)
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_varint(14)))
        .unwrap_or(0) as u32;
    let z_order = dr
        .get_varint(15)
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_varint(15)))
        .unwrap_or(0) as u32;
    let style = match dr
        .get_bytes(20)
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_bytes(20)))
    {
        Some(sb) => decode_inline_style(sb)?,
        None if is_image => DrawableGraphicStyle {
            fill: DrawableFill::None,
            stroke: None,
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        },
        None => DrawableGraphicStyle::default(),
    };
    Ok((transform, wrap, desc, locked, page_index, z_order, style))
}

fn decode_media_style_3016(
    style_id: ObjectId,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<DrawableGraphicStyle> {
    let mut chain: Vec<&RawMessage> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..16 {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let obj = by_id.get(&cur)?;
        if obj.primary_type() != Some(MSG_TSD_MEDIA_STYLE) {
            break;
        }
        let msg = obj.primary_message()?;
        chain.push(msg);
        let next_parent = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next_parent {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    if chain.is_empty() {
        return None;
    }
    let mut style = DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: None,
        opacity: 1.0,
        shadow: None,
        reflection: None,
        text_inset_ltrb_pt: [0.0; 4],
    };
    for msg in chain.into_iter().rev() {
        let Some(pb) = msg.get_bytes(11) else {
            continue;
        };
        let Ok(props) = RawMessage::decode(pb) else {
            continue;
        };
        if let Some(sb) = props.get_bytes(1) {
            if let Ok(st_opt) = DrawableStroke::decode_tsd_stroke_bytes(sb) {
                style.stroke = st_opt;
            }
        }
        if let Some(op) = props.get_f32(2) {
            if op.is_finite() {
                style.opacity = op.clamp(0.0, 1.0);
            }
        }
        if let Some(shb) = props.get_bytes(3) {
            if let Ok(sh_opt) = DropShadowSpec::decode_tsd_shadow_bytes(shb) {
                style.shadow = sh_opt;
            }
        }
        if let Some(rb) = props.get_bytes(4) {
            if let Ok(rf_opt) = ReflectionSpec::decode_tsd_reflection_bytes(rb) {
                style.reflection = rf_opt;
            }
        }
    }
    Some(style)
}

const MSG_TSWP_SHAPE_INFO: u32 = 2011;
const MSG_TSWP_SHAPE_STYLE: u32 = 2025;
const MSG_TSWP_STORAGE: u32 = 2001;

fn flip_bezier_in_frame(
    path: &BezierPath,
    frame_w: f32,
    frame_h: f32,
    h_flip: bool,
    v_flip: bool,
) -> BezierPath {
    if !h_flip && !v_flip {
        return path.clone();
    }
    let flip_pt = |pt: &mut PointF32| {
        if h_flip {
            pt.x = frame_w - pt.x;
        }
        if v_flip {
            pt.y = frame_h - pt.y;
        }
    };
    let mut out = path.clone();
    for v in &mut out.verbs {
        match v {
            PathVerb::MoveTo(p) | PathVerb::LineTo(p) => flip_pt(p),
            PathVerb::QuadTo { ctrl, to } => {
                flip_pt(ctrl);
                flip_pt(to);
            }
            PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                flip_pt(ctrl1);
                flip_pt(ctrl2);
                flip_pt(to);
            }
            PathVerb::Close => {}
        }
    }
    out
}

fn finalize_native_path_source(
    src: VectorPathSource,
    frame_w: f32,
    frame_h: f32,
    h_flip: bool,
    v_flip: bool,
) -> VectorPathSource {
    if !h_flip && !v_flip {
        return src;
    }
    let rect = RectF32::from_xywh(0.0, 0.0, frame_w.max(1.0), frame_h.max(1.0));
    let (bp, fill_rule) = src.resolve_local_path(rect);
    VectorPathSource::CustomBezier {
        path: flip_bezier_in_frame(&bp, frame_w, frame_h, h_flip, v_flip),
        fill_rule,
    }
}

fn decode_tsp_path_message(pm: &RawMessage, sx: f32, sy: f32) -> Option<(BezierPath, usize)> {
    let mut bp = BezierPath::new();
    let mut curve_count = 0usize;
    let mut has_any = false;
    for eb in pm.get_all_bytes(1) {
        let Ok(em) = RawMessage::decode(eb) else {
            continue;
        };
        let et = em.get_varint(1).unwrap_or(0);
        let pts: Vec<PointF32> = em
            .get_all_bytes(2)
            .into_iter()
            .filter_map(|pb| RawMessage::decode(pb).ok())
            .filter_map(|p| {
                let x = p.get_f32(1)? * sx;
                let y = p.get_f32(2)? * sy;
                (x.is_finite() && y.is_finite()).then_some(PointF32::new(x, y))
            })
            .collect();
        match et {
            1 if !pts.is_empty() => {
                bp.move_to(pts[0].x, pts[0].y);
                has_any = true;
            }
            2 if !pts.is_empty() => {
                bp.line_to(pts[0].x, pts[0].y);
                has_any = true;
            }
            3 if pts.len() >= 2 => {
                bp.quad_to(pts[0].x, pts[0].y, pts[1].x, pts[1].y);
                curve_count += 1;
                has_any = true;
            }
            4 if pts.len() >= 3 => {
                bp.cubic_to(pts[0].x, pts[0].y, pts[1].x, pts[1].y, pts[2].x, pts[2].y);
                curve_count += 1;
                has_any = true;
            }
            5 => {
                bp.close();
            }
            _ => {}
        }
    }
    if has_any {
        Some((bp, curve_count))
    } else {
        None
    }
}

fn decode_native_path_source(bytes: &[u8], frame_w: f32, frame_h: f32) -> Option<VectorPathSource> {
    let ps = RawMessage::decode(bytes).ok()?;
    let h_flip = ps.get_bool(1).unwrap_or(false);
    let v_flip = ps.get_bool(2).unwrap_or(false);

    if let Some(pt_b) = ps.get_bytes(3) {
        if let Ok(pm) = RawMessage::decode(pt_b) {
            let ptype = pm.get_varint(1).unwrap_or(0);
            let spec = match ptype {
                0 | 1 => {
                    let mut s = ParametricPresetSpec::for_kind(
                        crate::presets::PresetShapeKind::ArrowSingle,
                    );
                    if let (Some(pt_msg), Some(sz_msg)) = (
                        pm.get_bytes(2).and_then(|b| RawMessage::decode(b).ok()),
                        pm.get_bytes(3).and_then(|b| RawMessage::decode(b).ok()),
                    ) {
                        let px = pt_msg.get_f32(1).unwrap_or(0.0);
                        let py = pt_msg.get_f32(2).unwrap_or(0.0);
                        let sw = sz_msg.get_f32(1).unwrap_or(frame_w).max(1.0);
                        let sh = sz_msg.get_f32(2).unwrap_or(frame_h).max(1.0);
                        if px.is_finite() && py.is_finite() {
                            s.scalar_a = (1.0 - (px / sw).clamp(0.1, 0.9)).clamp(0.1, 0.85);
                            s.scalar_b = (1.0 - 2.0 * (py / sh).clamp(0.05, 0.45)).clamp(0.1, 0.9);
                        }
                    }
                    s
                }
                10 => ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::ArrowDouble),
                100 => {
                    let mut s =
                        ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::Star);
                    if let Some(pt_msg) = pm.get_bytes(2).and_then(|b| RawMessage::decode(b).ok()) {
                        let pts = pt_msg.get_f32(1).unwrap_or(5.0);
                        let inner = pt_msg.get_f32(2).unwrap_or(0.45);
                        if pts.is_finite() && pts >= 3.0 {
                            s.point_count = (pts.round() as u16).clamp(3, 24);
                        }
                        if inner.is_finite() && inner > 0.05 && inner < 0.98 {
                            s.scalar_a = inner;
                        }
                    }
                    s
                }
                200 => ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::PlusCross),
                _ => ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::Rectangle),
            };
            return Some(finalize_native_path_source(
                VectorPathSource::Preset(spec),
                frame_w,
                frame_h,
                h_flip,
                v_flip,
            ));
        }
    }

    if let Some(sb) = ps.get_bytes(4) {
        if let Ok(sm) = RawMessage::decode(sb) {
            let kind = sm.get_varint(1).unwrap_or(0);
            let scalar = sm.get_f32(2).unwrap_or(0.0);
            let spec = match kind {
                0 if scalar.is_finite() && scalar > 0.1 => {
                    let mut s = ParametricPresetSpec::for_kind(
                        crate::presets::PresetShapeKind::RoundedRectangle,
                    );
                    s.scalar_a = scalar.max(0.0);
                    s
                }
                1 => {
                    let mut s = ParametricPresetSpec::for_kind(
                        crate::presets::PresetShapeKind::RegularPolygon,
                    );
                    if scalar.is_finite() && scalar >= 3.0 {
                        s.point_count = (scalar.round() as u16).clamp(3, 24);
                    }
                    s
                }
                2 => {
                    let mut s =
                        ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::Chevron);
                    if scalar.is_finite() && scalar > 0.0 {
                        s.scalar_a = if scalar > 1.0 {
                            (scalar / frame_w.max(1.0)).clamp(0.08, 0.85)
                        } else {
                            scalar.clamp(0.08, 0.85)
                        };
                    }
                    s
                }
                _ => ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::Rectangle),
            };
            return Some(finalize_native_path_source(
                VectorPathSource::Preset(spec),
                frame_w,
                frame_h,
                h_flip,
                v_flip,
            ));
        }
    }

    if let Some(cb) = ps.get_bytes(6) {
        if let Ok(cm) = RawMessage::decode(cb) {
            let mut spec = ParametricPresetSpec::for_kind(
                crate::presets::PresetShapeKind::SpeechBubbleCallout,
            );
            if let Some(r) = cm.get_f32(2) {
                if r.is_finite() && r >= 0.0 {
                    spec.scalar_a = r;
                }
            }
            return Some(finalize_native_path_source(
                VectorPathSource::Preset(spec),
                frame_w,
                frame_h,
                h_flip,
                v_flip,
            ));
        }
    }

    if let Some(bb) = ps.get_bytes(5) {
        if let Ok(bm) = RawMessage::decode(bb) {
            let mut nat_w = frame_w.max(1.0);
            let mut nat_h = frame_h.max(1.0);
            if let Some(sz_b) = bm.get_bytes(2) {
                if let Ok(sz) = RawMessage::decode(sz_b) {
                    if let (Some(w), Some(h)) = (sz.get_f32(1), sz.get_f32(2)) {
                        if w > 0.5 && h > 0.5 {
                            nat_w = w;
                            nat_h = h;
                        }
                    }
                }
            }
            if let Some(path_b) = bm.get_bytes(3) {
                if let Ok(pm) = RawMessage::decode(path_b) {
                    let sx = if nat_w > 0.5 { frame_w / nat_w } else { 1.0 };
                    let sy = if nat_h > 0.5 { frame_h / nat_h } else { 1.0 };
                    if let Some((bp, curve_count)) = decode_tsp_path_message(&pm, sx, sy) {
                        if !h_flip && !v_flip && curve_count == 4 && bp.verbs.len() <= 8 {
                            return Some(VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                                crate::presets::PresetShapeKind::Ellipse,
                            )));
                        }
                        return Some(VectorPathSource::CustomBezier {
                            path: flip_bezier_in_frame(&bp, frame_w, frame_h, h_flip, v_flip),
                            fill_rule: FillRule::NonZero,
                        });
                    }
                }
            }
        }
    }

    if let Some(eb) = ps.get_bytes(8) {
        if let Ok(em) = RawMessage::decode(eb) {
            let mut bp = BezierPath::new();
            let mut has_any = false;
            if let Some(path_b) = em.get_bytes(3) {
                if let Ok(pm) = RawMessage::decode(path_b) {
                    if let Some((decoded, _)) = decode_tsp_path_message(&pm, 1.0, 1.0) {
                        bp = decoded;
                        has_any = true;
                    }
                }
            }
            if !has_any {
                for sub_b in em.get_all_bytes(1) {
                    let Ok(sub) = RawMessage::decode(sub_b) else {
                        continue;
                    };
                    let closed = sub.get_bool(2).unwrap_or(true);
                    let mut nodes: Vec<(PointF32, PointF32, PointF32)> = Vec::new();
                    for nb in sub.get_all_bytes(1) {
                        let Ok(nm) = RawMessage::decode(nb) else {
                            continue;
                        };
                        let read_pt = |f: u32| -> Option<PointF32> {
                            let pm = RawMessage::decode(nm.get_bytes(f)?).ok()?;
                            let x = pm.get_f32(1)?;
                            let y = pm.get_f32(2)?;
                            (x.is_finite() && y.is_finite()).then_some(PointF32::new(x, y))
                        };
                        if let Some(pos) = read_pt(2) {
                            let in_c = read_pt(1).unwrap_or(pos);
                            let out_c = read_pt(3).unwrap_or(pos);
                            nodes.push((in_c, pos, out_c));
                        }
                    }
                    if nodes.len() >= 2 {
                        bp.move_to(nodes[0].1.x, nodes[0].1.y);
                        for pair in nodes.windows(2) {
                            let (_, p0, c1) = pair[0];
                            let (c2, p1, _) = pair[1];
                            if (c1.x - p0.x).abs() < 1e-4
                                && (c1.y - p0.y).abs() < 1e-4
                                && (c2.x - p1.x).abs() < 1e-4
                                && (c2.y - p1.y).abs() < 1e-4
                            {
                                bp.line_to(p1.x, p1.y);
                            } else {
                                bp.cubic_to(c1.x, c1.y, c2.x, c2.y, p1.x, p1.y);
                            }
                        }
                        if closed {
                            let (_, p0, c1) = nodes[nodes.len() - 1];
                            let (c2, p1, _) = nodes[0];
                            if (c1.x - p0.x).abs() >= 1e-4
                                || (c1.y - p0.y).abs() >= 1e-4
                                || (c2.x - p1.x).abs() >= 1e-4
                                || (c2.y - p1.y).abs() >= 1e-4
                            {
                                bp.cubic_to(c1.x, c1.y, c2.x, c2.y, p1.x, p1.y);
                            }
                            bp.close();
                        }
                        has_any = true;
                    }
                }
            }
            if has_any {
                return Some(VectorPathSource::CustomBezier {
                    path: flip_bezier_in_frame(&bp, frame_w, frame_h, h_flip, v_flip),
                    fill_rule: FillRule::NonZero,
                });
            }
        }
    }
    None
}

fn decode_tsd_line_end_kind(bytes: &[u8]) -> (ArrowheadKind, Option<f32>) {
    let Ok(msg) = RawMessage::decode(bytes) else {
        return (ArrowheadKind::None, None);
    };
    let is_filled = msg.get_bool(4).or_else(|| msg.get_bool(3)).unwrap_or(true);
    let ident = msg
        .get_str(5)
        .ok()
        .flatten()
        .or_else(|| msg.get_str(4).ok().flatten())
        .unwrap_or("");
    let raw_lower = ident.to_ascii_lowercase();
    let lower = raw_lower
        .strip_prefix("tsdlineend")
        .or_else(|| raw_lower.strip_prefix("lineend"))
        .unwrap_or(&raw_lower);
    let path_scale = msg
        .get_bytes(1)
        .and_then(|pb| RawMessage::decode(pb).ok())
        .and_then(|pm| decode_tsp_path_message(&pm, 1.0, 1.0))
        .map(|(bp, _)| {
            let b = bp.exact_bounds();
            let span = b.width().max(b.height());
            if span.is_finite() && span > 0.5 {
                (span / 5.35).clamp(0.45, 2.0)
            } else {
                0.80
            }
        });
    if lower.contains("none") {
        return (ArrowheadKind::None, None);
    }
    if lower.contains("circle") {
        return (ArrowheadKind::Circle, path_scale);
    }
    if lower.contains("diamond") {
        return (ArrowheadKind::Diamond, path_scale);
    }
    if lower.contains("square") {
        return (ArrowheadKind::Square, path_scale);
    }
    if lower.contains("inverted") || lower.contains("stealth") || lower.contains("double") {
        return (ArrowheadKind::StealthBarb, path_scale);
    }
    if lower.contains("open") {
        return (ArrowheadKind::SimpleOpen, path_scale);
    }
    if lower.contains("simple") {
        let kind = if is_filled {
            ArrowheadKind::FilledTriangle
        } else {
            ArrowheadKind::SimpleOpen
        };
        return (kind, path_scale);
    }
    if lower.contains("bar") || lower.contains("line") {
        return (ArrowheadKind::BarStop, path_scale);
    }
    if msg.get_bytes(1).is_some() {
        let kind = if is_filled {
            ArrowheadKind::FilledTriangle
        } else {
            ArrowheadKind::SimpleOpen
        };
        (kind, path_scale)
    } else {
        (ArrowheadKind::None, None)
    }
}

fn decode_shape_style_2025(
    style_id: ObjectId,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<DrawableGraphicStyle> {
    let mut chain: Vec<&RawMessage> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..16 {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let obj = by_id.get(&cur)?;
        if obj.primary_type() != Some(MSG_TSWP_SHAPE_STYLE) {
            break;
        }
        let msg = obj.primary_message()?;
        let tsd_sup = msg.get_bytes(1).and_then(|b| RawMessage::decode(b).ok());
        chain.push(msg);
        let next_parent = tsd_sup
            .as_ref()
            .and_then(|s| s.get_bytes(1))
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next_parent {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    if chain.is_empty() {
        return None;
    }
    let mut style = DrawableGraphicStyle {
        fill: DrawableFill::None,
        stroke: None,
        opacity: 1.0,
        shadow: None,
        reflection: None,
        text_inset_ltrb_pt: [0.0; 4],
    };
    for msg in chain.into_iter().rev() {
        if let Some(tsd_b) = msg.get_bytes(1) {
            if let Ok(tsd) = RawMessage::decode(tsd_b) {
                if let Some(pb) = tsd.get_bytes(11) {
                    if let Ok(props) = RawMessage::decode(pb) {
                        if let Some(fb) = props.get_bytes(1) {
                            if let Ok(f) = DrawableFill::decode_tsd_fill_bytes(fb) {
                                style.fill = f;
                            }
                        }
                        if let Some(sb) = props.get_bytes(2) {
                            if let Ok(st_opt) = DrawableStroke::decode_tsd_stroke_bytes(sb) {
                                style.stroke = st_opt;
                            }
                        }
                        if let Some(op) = props.get_f32(3) {
                            if op.is_finite() {
                                style.opacity = op.clamp(0.0, 1.0);
                            }
                        }
                        if let Some(shb) = props.get_bytes(4) {
                            if let Ok(sh_opt) = DropShadowSpec::decode_tsd_shadow_bytes(shb) {
                                style.shadow = sh_opt;
                            }
                        }
                        if let Some(rb) = props.get_bytes(5) {
                            if let Ok(rf_opt) = ReflectionSpec::decode_tsd_reflection_bytes(rb) {
                                style.reflection = rf_opt;
                            }
                        }
                        if let Some(heb) = props.get_bytes(6) {
                            let (kind, scale_opt) = decode_tsd_line_end_kind(heb);
                            if kind != ArrowheadKind::None {
                                if let Some(ref mut st) = style.stroke {
                                    st.end_arrow = kind;
                                    if let Some(sc) = scale_opt {
                                        st.arrow_scale = sc;
                                    }
                                }
                            }
                        }
                        if let Some(teb) = props.get_bytes(7) {
                            let (kind, scale_opt) = decode_tsd_line_end_kind(teb);
                            if kind != ArrowheadKind::None {
                                if let Some(ref mut st) = style.stroke {
                                    st.start_arrow = kind;
                                    if let Some(sc) = scale_opt {
                                        st.arrow_scale = sc;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(wp_b) = msg.get_bytes(11) {
            if let Ok(wp) = RawMessage::decode(wp_b) {
                if let Some(pad_b) = wp.get_bytes(6) {
                    if let Ok(pm) = RawMessage::decode(pad_b) {
                        style.text_inset_ltrb_pt = [
                            pm.get_f32(1).unwrap_or(0.0),
                            pm.get_f32(2).unwrap_or(0.0),
                            pm.get_f32(3).unwrap_or(0.0),
                            pm.get_f32(4).unwrap_or(0.0),
                        ];
                    }
                }
            }
        }
    }
    Some(style)
}

fn decode_mask_archive_3006(
    mask_id: ObjectId,
    img_w: f32,
    img_h: f32,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<ImageMaskSpec> {
    let obj = by_id.get(&mask_id)?;
    if obj.primary_type() != Some(MSG_TSD_MASK) {
        return None;
    }
    let msg = obj.primary_message()?;
    let mut mx = 0.0f32;
    let mut my = 0.0f32;
    let mut mw = img_w.max(1.0);
    let mut mh = img_h.max(1.0);
    if let Some(dr_b) = msg.get_bytes(1) {
        if let Ok(dr) = RawMessage::decode(dr_b) {
            if let Some(gm_b) = dr.get_bytes(1) {
                if let Ok(t) = DrawableTransformSpec::decode_geometry_bytes(gm_b) {
                    mx = t.frame.min_x;
                    my = t.frame.min_y;
                    if t.frame.width() > 0.5 {
                        mw = t.frame.width();
                    }
                    if t.frame.height() > 0.5 {
                        mh = t.frame.height();
                    }
                }
            }
        }
    }
    let nx = (mx / img_w.max(1.0)).clamp(0.0, 0.99);
    let ny = (my / img_h.max(1.0)).clamp(0.0, 0.99);
    let nw = (mw / img_w.max(1.0)).clamp(0.01, 1.0 - nx);
    let nh = (mh / img_h.max(1.0)).clamp(0.01, 1.0 - ny);
    let mask_shape = msg
        .get_bytes(2)
        .and_then(|pb| decode_native_path_source(pb, mw, mh))
        .unwrap_or_default();
    Some(ImageMaskSpec {
        crop_norm_rect: RectF32::from_xywh(nx, ny, nw, nh),
        mask_shape,
    })
}

fn decode_node_recursive(
    obj: &ArchiveObject,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
    depth: u32,
) -> Result<Option<DrawableNode>, DrawableError> {
    if depth > 64 {
        return Err(DrawableError::MaxGroupDepthExceeded {
            depth,
            max_depth: 64,
        });
    }
    let msg = match obj.primary_message() {
        Some(m) => m,
        None => return Ok(None),
    };
    let dr_bytes = match msg.get_bytes(1) {
        Some(b) => b,
        None => return Ok(None),
    };
    let is_image = obj.primary_type() == Some(MSG_TSD_IMAGE);
    if is_image && (msg.get_bytes(100).is_some() || msg.get_bytes(102).is_some()) {
        return Ok(None);
    }
    if obj.primary_type() == Some(MSG_TSWP_SHAPE_INFO) {
        let shape_msg =
            RawMessage::decode(dr_bytes).map_err(|_| DrawableError::WireDecode("shape_info"))?;
        let Some(inner_dr_b) = shape_msg.get_bytes(1) else {
            return Ok(None);
        };
        let (transform, wrap, accessibility_description, locked, page_index, z_order, mut style) =
            decode_base_envelope(inner_dr_b, false)?;
        if let Some(style_id) = shape_msg
            .get_bytes(2)
            .and_then(|b| decode_reference(b).ok())
        {
            if let Some(resolved) = decode_shape_style_2025(style_id, by_id) {
                style = resolved;
            }
        }
        let path_source = shape_msg
            .get_bytes(3)
            .and_then(|pb| {
                decode_native_path_source(pb, transform.frame.width(), transform.frame.height())
                    .or_else(|| VectorPathSource::decode_bytes(pb).ok())
            })
            .unwrap_or_default();
        let text_caption = msg
            .get_bytes(2)
            .and_then(|b| decode_reference(b).ok())
            .and_then(|sid| by_id.get(&sid))
            .filter(|o| o.primary_type() == Some(MSG_TSWP_STORAGE))
            .and_then(|o| o.primary_message())
            .map(|sm| {
                let mut s = String::new();
                for ch in sm.get_all_bytes(3) {
                    if let Ok(t) = std::str::from_utf8(ch) {
                        s.push_str(t);
                    }
                }
                s
            })
            .unwrap_or_default();
        if style.fill == DrawableFill::None
            && style.stroke.is_none()
            && text_caption.trim().is_empty()
        {
            return Ok(None);
        }
        if style.fill == DrawableFill::None && text_caption.trim().is_empty() {
            if let Some(ref st) = style.stroke {
                if st.start_arrow != ArrowheadKind::None || st.end_arrow != ArrowheadKind::None {
                    if let Some(children) = build_arrowed_line_children(
                        obj.id,
                        page_index,
                        z_order,
                        &transform,
                        &path_source,
                        &style,
                        st,
                        wrap,
                        locked,
                    ) {
                        return Ok(Some(DrawableNode {
                            id: obj.id,
                            page_index,
                            z_order,
                            transform,
                            style: DrawableGraphicStyle {
                                fill: DrawableFill::None,
                                stroke: None,
                                opacity: style.opacity,
                                shadow: None,
                                reflection: None,
                                text_inset_ltrb_pt: [0.0; 4],
                            },
                            wrap,
                            accessibility_description,
                            locked,
                            content: DrawableContent::Group { children },
                        }));
                    }
                }
            }
        }
        return Ok(Some(DrawableNode {
            id: obj.id,
            page_index,
            z_order,
            transform,
            style,
            wrap,
            accessibility_description,
            locked,
            content: DrawableContent::VectorShape {
                path_source,
                text_caption,
            },
        }));
    }
    let (transform, wrap, accessibility_description, locked, page_index, z_order, mut style) =
        decode_base_envelope(dr_bytes, is_image)?;
    if is_image {
        let media_style_id = msg
            .get_bytes(3)
            .and_then(|b| decode_reference(b).ok())
            .or_else(|| {
                RawMessage::decode(dr_bytes)
                    .ok()
                    .and_then(|dr| dr.get_bytes(2).map(|b| b.to_vec()))
                    .and_then(|b| decode_reference(&b).ok())
            });
        if let Some(ms_id) = media_style_id {
            if let Some(resolved_ms) = decode_media_style_3016(ms_id, by_id) {
                style = resolved_ms;
            }
        }
    }

    let content = match obj.primary_type() {
        Some(MSG_TSD_SHAPE) => {
            let path_source = match msg.get_bytes(3) {
                Some(pb) => VectorPathSource::decode_bytes(pb)?,
                None => VectorPathSource::default(),
            };
            let text_caption = msg.get_str(9).ok().flatten().unwrap_or("").to_string();
            DrawableContent::VectorShape {
                path_source,
                text_caption,
            }
        }
        Some(MSG_TSD_IMAGE) => {
            let read_data_ref = |field_no: u32| -> Option<u64> {
                let m = RawMessage::decode(msg.get_bytes(field_no)?).ok()?;
                if m.get_f32(1).is_some() {
                    return None;
                }
                m.get_varint(1).filter(|&id| id > 0)
            };
            let adjusted_ref = read_data_ref(15);
            let data_id = read_data_ref(17)
                .or(adjusted_ref)
                .or_else(|| read_data_ref(11))
                .unwrap_or(0);
            let asset_name = msg
                .get_str(12)
                .ok()
                .flatten()
                .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
                .unwrap_or("")
                .to_string();
            if asset_name.is_empty() && data_id == 0 {
                return Ok(None);
            }
            let natural_pixel_size = msg
                .get_bytes(9)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|m| {
                    let w = m.get_f32(1)?.round() as u32;
                    let h = m.get_f32(2)?.round() as u32;
                    if w > 0 && h > 0 {
                        Some((w, h))
                    } else {
                        None
                    }
                });
            let mut adjustments = ImageAdjustments::default();
            if let Some(adj_b) = msg.get_bytes(14) {
                if let Ok(am) = RawMessage::decode(adj_b) {
                    if let Some(v) = am.get_f32(1).filter(|v| v.is_finite()) {
                        adjustments.exposure_ev = v;
                    }
                    if let Some(v) = am.get_f32(2).filter(|v| v.is_finite()) {
                        adjustments.saturation = v;
                    }
                    if let Some(v) = am.get_f32(3).filter(|v| v.is_finite()) {
                        adjustments.contrast = v;
                    }
                    if let Some(v) = am.get_f32(6).filter(|v| v.is_finite()) {
                        adjustments.sharpen = v;
                    }
                    if let Some(v) = am.get_f32(8).filter(|v| v.is_finite()) {
                        adjustments.temperature = v;
                    }
                    if let Some(v) = am.get_f32(9).filter(|v| v.is_finite()) {
                        adjustments.tint = v;
                    }
                    if let Some(v) = am.get_f32(10).filter(|v| v.is_finite()) {
                        adjustments.black_point = v;
                    }
                    if let Some(v) = am.get_f32(11).filter(|v| v.is_finite()) {
                        adjustments.white_point = v;
                    }
                    if let Some(v) = am.get_f32(12).filter(|v| v.is_finite() && *v > 0.0) {
                        adjustments.gamma = v;
                    }
                }
            }
            let mask = if adjusted_ref.is_none() {
                match msg.get_bytes(15) {
                    Some(mb) => Some(ImageMaskSpec::decode_bytes(mb)?),
                    None => msg
                        .get_bytes(5)
                        .and_then(|rb| decode_reference(rb).ok())
                        .and_then(|mid| {
                            decode_mask_archive_3006(
                                mid,
                                transform.frame.width(),
                                transform.frame.height(),
                                by_id,
                            )
                        }),
                }
            } else {
                msg.get_bytes(5)
                    .and_then(|rb| decode_reference(rb).ok())
                    .and_then(|mid| {
                        decode_mask_archive_3006(
                            mid,
                            transform.frame.width(),
                            transform.frame.height(),
                            by_id,
                        )
                    })
            };
            DrawableContent::RasterMedia(RasterMediaSpec {
                asset_name,
                data_id,
                natural_pixel_size,
                adjustments,
                scale_fit: ImageScaleFit::ScaleToFillCrop,
                mask,
            })
        }
        Some(MSG_TSD_GROUP) => {
            let mut children = Vec::new();
            let gx = transform.frame.min_x;
            let gy = transform.frame.min_y;
            let is_native_group = RawMessage::decode(dr_bytes)
                .map(|dr| dr.get_bytes(20).is_none())
                .unwrap_or(false);
            for cb in msg.get_all_bytes(2) {
                if let Ok(cid) = decode_reference(cb) {
                    if let Some(child_obj) = by_id.get(&cid) {
                        if let Some(mut child_node) =
                            decode_node_recursive(child_obj, by_id, depth + 1)?
                        {
                            let should_translate = is_native_group
                                || child_obj.primary_type() == Some(MSG_TSWP_SHAPE_INFO);
                            if should_translate && (gx.abs() > 1e-4 || gy.abs() > 1e-4) {
                                translate_drawable_subtree(&mut child_node, gx, gy);
                            }
                            children.push(child_node);
                        }
                    }
                }
            }
            DrawableContent::Group { children }
        }
        Some(MSG_TSD_CONNECTION_LINE | MSG_TSD_CONNECTION_LINE_LEGACY) => {
            let start = msg
                .get_bytes(5)
                .map(ConnectorEndpoint::decode_bytes)
                .transpose()
                .map_err(|_| DrawableError::WireDecode("conn_start"))?
                .unwrap_or_default();
            let end = msg
                .get_bytes(6)
                .map(ConnectorEndpoint::decode_bytes)
                .transpose()
                .map_err(|_| DrawableError::WireDecode("conn_end"))?
                .unwrap_or_default();
            let curve = msg
                .get_bytes(7)
                .map(ConnectorCurveKind::decode_bytes)
                .transpose()
                .map_err(|_| DrawableError::WireDecode("conn_curve"))?
                .unwrap_or_default();
            DrawableContent::ConnectionLine { start, end, curve }
        }
        _ => return Ok(None),
    };

    Ok(Some(DrawableNode {
        id: obj.id,
        page_index,
        z_order,
        transform,
        style,
        wrap,
        accessibility_description,
        locked,
        content,
    }))
}

fn extract_open_segment_endpoints(path: &BezierPath) -> Option<(PointF32, PointF32)> {
    if path.verbs.len() != 2 {
        return None;
    }
    match (path.verbs[0], path.verbs[1]) {
        (PathVerb::MoveTo(p0), PathVerb::LineTo(p1)) => {
            if p0.x.is_finite() && p0.y.is_finite() && p1.x.is_finite() && p1.y.is_finite() {
                let d = p1.sub(p0);
                if d.length_sq() > 0.25 {
                    return Some((p0, p1));
                }
            }
            None
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_arrowed_line_children(
    parent_id: ObjectId,
    page_index: u32,
    z_order: u32,
    transform: &DrawableTransformSpec,
    path_source: &VectorPathSource,
    style: &DrawableGraphicStyle,
    st: &DrawableStroke,
    wrap: DrawableWrapSpec,
    locked: bool,
) -> Option<Vec<DrawableNode>> {
    let (local_path, _) = path_source.resolve_local_path(transform.frame);
    let (p0, p1) = extract_open_segment_endpoints(&local_path)?;
    let delta = p1.sub(p0);
    let seg_len = delta.length_sq().sqrt();
    if !seg_len.is_finite() || seg_len <= 0.5 {
        return None;
    }
    let dir = PointF32::new(delta.x / seg_len, delta.y / seg_len);
    let rev_dir = PointF32::new(-dir.x, -dir.y);
    let start_geom =
        st.start_arrow
            .build_oriented_geometry(p0, rev_dir, st.width_pt, st.arrow_scale);
    let end_geom = st
        .end_arrow
        .build_oriented_geometry(p1, dir, st.width_pt, st.arrow_scale);
    if start_geom.is_none() && end_geom.is_none() {
        return None;
    }

    let start_trim = start_geom
        .as_ref()
        .map(|(_, _, pull)| *pull)
        .unwrap_or(0.0)
        .min(seg_len * 0.45);
    let end_trim = end_geom
        .as_ref()
        .map(|(_, _, pull)| *pull)
        .unwrap_or(0.0)
        .min(seg_len * 0.45);
    let sp0 = p0.add(dir.scale(start_trim));
    let sp1 = p1.sub(dir.scale(end_trim));

    let mut shaft_path = BezierPath::with_capacity(2);
    shaft_path.move_to_pt(sp0).line_to_pt(sp1);
    let shaft_frame = shaft_path.exact_bounds();
    let mut shaft_stroke = st.clone();
    shaft_stroke.start_arrow = ArrowheadKind::None;
    shaft_stroke.end_arrow = ArrowheadKind::None;

    let mut children = Vec::with_capacity(3);
    children.push(DrawableNode {
        id: ObjectId(parent_id.0.wrapping_mul(31).wrapping_add(1)),
        page_index,
        z_order,
        transform: DrawableTransformSpec::from_xywh(
            shaft_frame.min_x,
            shaft_frame.min_y,
            shaft_frame.width(),
            shaft_frame.height(),
        ),
        style: DrawableGraphicStyle {
            fill: DrawableFill::None,
            stroke: Some(shaft_stroke.clone()),
            opacity: 1.0,
            shadow: style.shadow,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        },
        wrap,
        accessibility_description: String::new(),
        locked,
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::CustomBezier {
                path: shaft_path,
                fill_rule: FillRule::NonZero,
            },
            text_caption: String::new(),
        },
    });

    for (idx, geom_opt) in [start_geom, end_geom].into_iter().enumerate() {
        let Some((arrow_path, is_filled, _)) = geom_opt else {
            continue;
        };
        let arrow_frame = arrow_path.exact_bounds();
        if !arrow_frame.is_valid() {
            continue;
        }
        let arrow_style = if is_filled {
            DrawableGraphicStyle {
                fill: DrawableFill::Solid(st.color),
                stroke: None,
                opacity: 1.0,
                shadow: style.shadow,
                reflection: None,
                text_inset_ltrb_pt: [0.0; 4],
            }
        } else {
            DrawableGraphicStyle {
                fill: DrawableFill::None,
                stroke: Some(shaft_stroke.clone()),
                opacity: 1.0,
                shadow: style.shadow,
                reflection: None,
                text_inset_ltrb_pt: [0.0; 4],
            }
        };
        children.push(DrawableNode {
            id: ObjectId(parent_id.0.wrapping_mul(31).wrapping_add((idx as u64) + 2)),
            page_index,
            z_order,
            transform: DrawableTransformSpec::from_xywh(
                arrow_frame.min_x,
                arrow_frame.min_y,
                arrow_frame.width(),
                arrow_frame.height(),
            ),
            style: arrow_style,
            wrap,
            accessibility_description: String::new(),
            locked,
            content: DrawableContent::VectorShape {
                path_source: VectorPathSource::CustomBezier {
                    path: arrow_path,
                    fill_rule: FillRule::NonZero,
                },
                text_caption: String::new(),
            },
        });
    }

    Some(children)
}

fn translate_drawable_subtree(node: &mut DrawableNode, dx: f32, dy: f32) {
    fn visit(node: &mut DrawableNode, dx: f32, dy: f32, depth: usize) {
        if depth > 64 {
            return;
        }
        node.transform.frame.min_x += dx;
        node.transform.frame.max_x += dx;
        node.transform.frame.min_y += dy;
        node.transform.frame.max_y += dy;
        if let DrawableContent::Group { children } = &mut node.content {
            for child in children {
                visit(child, dx, dy, depth + 1);
            }
        }
    }
    visit(node, dx, dy, 0);
}
