#![forbid(unsafe_code)]

use crate::bezier::{BezierPath, DrawableError, PathVerb, PointF32, RectF32};
use crate::connector::{
    solve_connector_route_with_line_ends, ConnectorCurveKind, ConnectorEndpoint, MagnetAnchor,
};
use crate::contour_wrap::{ContourObstacle, ContourWrapBitGrid, WrapFitMode, WrapSidePolicy};
use crate::path_ops::{path_contains_point, path_hits_stroke, FillRule};
use crate::presets::ParametricPresetSpec;
use crate::style::{
    ArrowheadKind, ColorRgba8, DrawableFill, DrawableGraphicStyle, DrawableStroke, DropShadowSpec,
    ExtendedBlendMode, ImageFillExtra, LineJoin, NativeLineEndSpec, ReflectionSpec, ShadowDetails,
    TransformGradientGeometry,
};
use crate::svg_subset::{parse_svg_subset, InlineSvgDocument};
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
/// `TSD.MovieArchive` IWA message identifier (`3007`).
pub const MSG_TSD_MOVIE: u32 = 3007;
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

/// Extended tonal/denoise/auto-enhance fields decoded from `TSD.ImageAdjustmentsArchive`
/// (`f4` highlights, `f5` shadows, `f7` denoise, `f13` enhance).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ExtendedImageAdjustments {
    pub highlights: f32,
    pub shadows: f32,
    pub denoise: f32,
    pub enhance: bool,
}

impl ExtendedImageAdjustments {
    /// Returns `true` when no extended adjustments are active.
    pub fn is_identity(&self) -> bool {
        self.highlights.abs() < 1.0e-4
            && self.shadows.abs() < 1.0e-4
            && self.denoise.abs() < 1.0e-4
            && !self.enhance
    }
}

/// Optional boxed extended metadata on [`RasterMediaSpec`] keeping [`DrawableContent`] compact.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RasterMediaExtra {
    pub mask_transform: Option<DrawableTransformSpec>,
    pub instant_alpha_path: Option<BezierPath>,
    pub extra_adjustments: ExtendedImageAdjustments,
    pub svg_data_id: Option<u64>,
    pub svg_asset_name: Option<String>,
    pub inline_svg: Option<InlineSvgDocument>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RasterMediaSpec {
    pub asset_name: String,
    pub data_id: u64,
    pub natural_pixel_size: Option<(u32, u32)>,
    pub adjustments: ImageAdjustments,
    pub scale_fit: ImageScaleFit,
    pub mask: Option<ImageMaskSpec>,
    /// `true` when `f15` (`adjustedImageData`) or `f17` (`enhancedImageData`) was chosen so
    /// downstream renderers do not double-apply `f14` (`ImageAdjustments`).
    #[doc(hidden)]
    pub uses_prebaked_adjustments: bool,
    /// `true` when decoded from `TSD.MovieArchive` (`3007`) poster or audio-only artwork.
    #[doc(hidden)]
    pub is_movie_poster: bool,
    /// Boxed optional extended media metadata (mask transform, instant alpha, SVG `f23`, extra adjustments).
    #[doc(hidden)]
    pub extra: Option<Box<RasterMediaExtra>>,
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
            uses_prebaked_adjustments: false,
            is_movie_poster: false,
            extra: None,
        }
    }

    /// Returns a mutable handle to the lazily allocated [`RasterMediaExtra`].
    #[doc(hidden)]
    pub fn extra_mut(&mut self) -> &mut RasterMediaExtra {
        self.extra
            .get_or_insert_with(|| Box::new(RasterMediaExtra::default()))
    }

    /// Returns the preserved mask transform (rotation/flip) from `TSD.MaskArchive`.
    #[doc(hidden)]
    pub fn mask_transform(&self) -> Option<DrawableTransformSpec> {
        self.extra.as_ref().and_then(|e| e.mask_transform)
    }

    /// Returns the decoded `TSD.ImageArchive.f10` (`instantAlphaPath`) cutout vector path.
    #[doc(hidden)]
    pub fn instant_alpha_path(&self) -> Option<&BezierPath> {
        self.extra
            .as_ref()
            .and_then(|e| e.instant_alpha_path.as_ref())
    }

    /// Returns extended `TSD.ImageAdjustmentsArchive` fields (`f4`, `f5`, `f7`, `f13`).
    #[doc(hidden)]
    pub fn extra_adjustments(&self) -> ExtendedImageAdjustments {
        self.extra
            .as_ref()
            .map(|e| e.extra_adjustments)
            .unwrap_or_default()
    }

    /// Returns the `TSP.DataReference` ID from `TSD.ImageArchive.f23` (`originalSVGData`).
    #[doc(hidden)]
    pub fn svg_data_id(&self) -> Option<u64> {
        self.extra.as_ref().and_then(|e| e.svg_data_id)
    }

    /// Returns the resolved package asset name for `TSD.ImageArchive.f23` (`originalSVGData`).
    #[doc(hidden)]
    pub fn svg_asset_name(&self) -> Option<&str> {
        self.extra
            .as_ref()
            .and_then(|e| e.svg_asset_name.as_deref())
    }

    /// Returns the parsed inline SVG subset when `TSD.ImageArchive.f23` carried direct SVG XML bytes.
    #[doc(hidden)]
    pub fn inline_svg(&self) -> Option<&InlineSvgDocument> {
        self.extra.as_ref().and_then(|e| e.inline_svg.as_ref())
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

/// Paragraph alignment inside a shape's `TSWP.StorageArchive`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeTextAlignment {
    #[default]
    Left = 0,
    Right = 1,
    Center = 2,
    Justified = 3,
}

impl ShapeTextAlignment {
    /// Decodes a `TSWP` paragraph alignment varint (`0..=4`).
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::Right,
            2 => Self::Center,
            3 => Self::Justified,
            _ => Self::Left,
        }
    }
}

/// Styled character run decoded from a `TSWP.StorageArchive` attached to a shape.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeRichTextRun {
    pub text: String,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub color: Option<ColorRgba8>,
    pub background_color: Option<ColorRgba8>,
    pub baseline_shift_pt: f32,
}

impl Default for ShapeRichTextRun {
    fn default() -> Self {
        Self {
            text: String::new(),
            font_family: None,
            font_size_pt: None,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            color: None,
            background_color: None,
            baseline_shift_pt: 0.0,
        }
    }
}

/// Styled paragraph decoded from a shape's `TSWP.StorageArchive`.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeRichTextParagraph {
    pub alignment: ShapeTextAlignment,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub line_spacing_multiple: f32,
    pub runs: Vec<ShapeRichTextRun>,
}

impl Default for ShapeRichTextParagraph {
    fn default() -> Self {
        Self {
            alignment: ShapeTextAlignment::Left,
            space_before_pt: 0.0,
            space_after_pt: 0.0,
            line_spacing_multiple: 1.0,
            runs: Vec::new(),
        }
    }
}

/// Rich text content preserved from `TSWP.ShapeInfoArchive` (`2011`) alongside plain text.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShapeRichText {
    pub paragraphs: Vec<ShapeRichTextParagraph>,
}

/// Title and caption metadata decoded from `TSD.DrawableArchive` `f10..f13`.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawableCaptionMeta {
    pub title: Option<String>,
    pub title_rich: Option<ShapeRichText>,
    pub title_hidden: bool,
    pub caption: Option<String>,
    pub caption_rich: Option<ShapeRichText>,
    pub caption_hidden: bool,
}

/// Auxiliary wire-decoded metadata attached to a [`DrawableNode`] for downstream renderers.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawableNodeExtensions {
    pub blend_mode: ExtendedBlendMode,
    pub shadow_details: Option<ShadowDetails>,
    pub dash_phase_pt: f32,
    pub stroke_pattern_offset_distance_pt: f32,
    pub start_line_end: Option<NativeLineEndSpec>,
    pub end_line_end: Option<NativeLineEndSpec>,
    pub transform_gradient: Option<TransformGradientGeometry>,
    pub image_fill_extra: Option<ImageFillExtra>,
    pub rich_text: Option<ShapeRichText>,
    pub caption_meta: Option<DrawableCaptionMeta>,
    pub native_connector_path: Option<BezierPath>,
    pub connector_outsets_pt: Option<(f32, f32)>,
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
    /// Auxiliary native wire metadata preserved for raster, PDF, and SVG emitters.
    #[doc(hidden)]
    pub ext: Box<DrawableNodeExtensions>,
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
            ext: Box::default(),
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
                let routed = solve_connector_route_with_line_ends(
                    *start,
                    *end,
                    *curve,
                    self.style.stroke.as_ref(),
                    self.ext.start_line_end.as_ref(),
                    self.ext.end_line_end.as_ref(),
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
                        | MSG_TSD_MOVIE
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
            let routed = solve_connector_route_with_line_ends(
                *start,
                *end,
                *curve,
                node.style.stroke.as_ref(),
                node.ext.start_line_end.as_ref(),
                node.ext.end_line_end.as_ref(),
                frames,
            );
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

fn decode_inline_style(
    bytes: &[u8],
) -> Result<(DrawableGraphicStyle, DrawableNodeExtensions), DrawableError> {
    let sm = RawMessage::decode(bytes).map_err(|_| DrawableError::WireDecode("inline_style"))?;
    let mut ext = DrawableNodeExtensions::default();
    let fill = match sm.get_bytes(1) {
        Some(fb) => {
            let (f, fextra) = DrawableFill::decode_tsd_fill_with_extra(fb)
                .map_err(|_| DrawableError::WireDecode("fill"))?;
            ext.image_fill_extra = fextra.image_fill;
            ext.transform_gradient = fextra.transform_gradient;
            f
        }
        None => DrawableFill::None,
    };
    let stroke = match sm.get_bytes(2) {
        Some(sb) => match DrawableStroke::decode_tsd_stroke_with_phase(sb)
            .map_err(|_| DrawableError::WireDecode("stroke"))?
        {
            Some((st, phase)) => {
                ext.dash_phase_pt = phase;
                Some(st)
            }
            None => None,
        },
        None => None,
    };
    let opacity = sm.get_f32(3).unwrap_or(1.0).clamp(0.0, 1.0);
    let shadow = match sm.get_bytes(4) {
        Some(shb) => match DropShadowSpec::decode_tsd_shadow_with_details(shb)
            .map_err(|_| DrawableError::WireDecode("shadow"))?
        {
            Some((sh, details)) => {
                ext.shadow_details = Some(details);
                Some(sh)
            }
            None => None,
        },
        None => None,
    };
    if let Some(bm) = sm.get_varint(10) {
        ext.blend_mode = ExtendedBlendMode::from_tsd_u64(bm);
    }
    let style = DrawableGraphicStyle {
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
    };
    Ok((style, ext))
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
    DrawableNodeExtensions,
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
    let (style, ext) = match dr
        .get_bytes(20)
        .or_else(|| inner_dr.as_ref().and_then(|m| m.get_bytes(20)))
    {
        Some(sb) => decode_inline_style(sb)?,
        None if is_image => (
            DrawableGraphicStyle {
                fill: DrawableFill::None,
                stroke: None,
                opacity: 1.0,
                shadow: None,
                reflection: None,
                text_inset_ltrb_pt: [0.0; 4],
            },
            DrawableNodeExtensions::default(),
        ),
        None => (
            DrawableGraphicStyle::default(),
            DrawableNodeExtensions::default(),
        ),
    };
    Ok((
        transform, wrap, desc, locked, page_index, z_order, style, ext,
    ))
}

fn decode_media_style_3016(
    style_id: ObjectId,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<(DrawableGraphicStyle, DrawableNodeExtensions)> {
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
    let mut ext = DrawableNodeExtensions::default();
    for msg in chain.into_iter().rev() {
        let Some(pb) = msg.get_bytes(11) else {
            continue;
        };
        let Ok(props) = RawMessage::decode(pb) else {
            continue;
        };
        if let Some(sb) = props.get_bytes(1) {
            if let Ok(st_opt) = DrawableStroke::decode_tsd_stroke_with_phase(sb) {
                match st_opt {
                    Some((st, phase)) => {
                        style.stroke = Some(st);
                        ext.dash_phase_pt = phase;
                    }
                    None => {
                        style.stroke = None;
                        ext.dash_phase_pt = 0.0;
                    }
                }
            }
        }
        if let Some(op) = props.get_f32(2) {
            if op.is_finite() {
                style.opacity = op.clamp(0.0, 1.0);
            }
        }
        if let Some(shb) = props.get_bytes(3) {
            if let Ok(sh_opt) = DropShadowSpec::decode_tsd_shadow_with_details(shb) {
                match sh_opt {
                    Some((sh, details)) => {
                        style.shadow = Some(sh);
                        ext.shadow_details = Some(details);
                    }
                    None => {
                        style.shadow = None;
                        ext.shadow_details = None;
                    }
                }
            }
        }
        if let Some(rb) = props.get_bytes(4) {
            if let Ok(rf_opt) = ReflectionSpec::decode_tsd_reflection_bytes(rb) {
                style.reflection = rf_opt;
            }
        }
    }
    Some((style, ext))
}

const MSG_TSWP_SHAPE_INFO: u32 = 2011;
const MSG_TSWP_CHARACTER_STYLE: u32 = 2021;
const MSG_TSWP_PARAGRAPH_STYLE: u32 = 2022;
const MSG_TSWP_SHAPE_STYLE: u32 = 2025;
const MSG_TSD_SHAPE_STYLE: u32 = 3025;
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
    let (fw, fh) = match path.natural_size {
        Some((nw, nh)) => (
            if nw > 1.0e-4 { nw } else { frame_w },
            if nh > 1.0e-4 { nh } else { frame_h },
        ),
        None => (frame_w, frame_h),
    };
    let flip_pt = |pt: &mut PointF32| {
        if h_flip {
            pt.x = fw - pt.x;
        }
        if v_flip {
            pt.y = fh - pt.y;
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

fn decode_tsp_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let sm = RawMessage::decode(bytes).ok()?;
    let w = sm.get_f32(1)?;
    let h = sm.get_f32(2)?;
    (w.is_finite() && h.is_finite() && w >= 0.0 && h >= 0.0).then_some((w, h))
}

fn decode_tsp_point(bytes: &[u8]) -> Option<PointF32> {
    let pm = RawMessage::decode(bytes).ok()?;
    let x = pm.get_f32(1)?;
    let y = pm.get_f32(2)?;
    (x.is_finite() && y.is_finite()).then_some(PointF32::new(x, y))
}

fn decode_native_path_source(bytes: &[u8], frame_w: f32, frame_h: f32) -> Option<VectorPathSource> {
    let ps = RawMessage::decode(bytes).ok()?;
    if ps.get_varint(4).is_some() || ps.get_bytes(2).is_some() {
        return None;
    }
    let h_flip = ps.get_bool(1).unwrap_or(false);
    let v_flip = ps.get_bool(2).unwrap_or(false);

    if let Some(pt_b) = ps.get_bytes(3) {
        if let Ok(pm) = RawMessage::decode(pt_b) {
            let ptype = pm.get_varint(1).unwrap_or(0);
            let pt_opt = pm.get_bytes(2).and_then(decode_tsp_point);
            let sz_opt = pm
                .get_bytes(3)
                .and_then(decode_tsp_size)
                .filter(|&(w, h)| w > 0.5 && h > 0.5);
            let (sw, sh) = sz_opt.unwrap_or((frame_w.max(1.0), frame_h.max(1.0)));
            let mut eff_h_flip = h_flip;
            let spec = match ptype {
                0 => {
                    eff_h_flip = !h_flip;
                    let mut s = ParametricPresetSpec::for_kind(
                        crate::presets::PresetShapeKind::ArrowSingle,
                    );
                    if let Some(pt) = pt_opt {
                        s.scalar_a = (pt.x / sw).clamp(0.08, 0.88);
                        s.scalar_b = (1.0 - 2.0 * (pt.y / sh).clamp(0.02, 0.48)).clamp(0.08, 0.92);
                    }
                    s
                }
                1 => {
                    let mut s = ParametricPresetSpec::for_kind(
                        crate::presets::PresetShapeKind::ArrowSingle,
                    );
                    if let Some(pt) = pt_opt {
                        s.scalar_a = (1.0 - (pt.x / sw).clamp(0.08, 0.92)).clamp(0.08, 0.88);
                        s.scalar_b = (1.0 - 2.0 * (pt.y / sh).clamp(0.02, 0.48)).clamp(0.08, 0.92);
                    }
                    s
                }
                10 => {
                    let mut s = ParametricPresetSpec::for_kind(
                        crate::presets::PresetShapeKind::ArrowDouble,
                    );
                    if let Some(pt) = pt_opt {
                        let nx = (pt.x / sw).clamp(0.02, 0.98);
                        s.scalar_a = nx.min(1.0 - nx).clamp(0.08, 0.48);
                        s.scalar_b = (1.0 - 2.0 * (pt.y / sh).clamp(0.02, 0.48)).clamp(0.08, 0.92);
                    }
                    s
                }
                100 => {
                    let mut s =
                        ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::Star);
                    if let Some(pt) = pt_opt {
                        if pt.x >= 3.0 {
                            s.point_count = (pt.x.round() as u16).clamp(3, 24);
                        }
                        if pt.y > 0.05 && pt.y < 0.98 {
                            s.scalar_a = pt.y;
                        }
                    }
                    s
                }
                200 => {
                    let mut s =
                        ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::PlusCross);
                    if let Some(pt) = pt_opt {
                        s.scalar_a = (1.0 - 2.0 * (pt.x / sw).clamp(0.02, 0.48)).clamp(0.04, 0.96);
                        s.scalar_b = (1.0 - 2.0 * (pt.y / sh).clamp(0.02, 0.48)).clamp(0.04, 0.96);
                    }
                    s
                }
                _ => ParametricPresetSpec::for_kind(crate::presets::PresetShapeKind::Rectangle),
            };
            return Some(finalize_native_path_source(
                VectorPathSource::Preset(spec),
                frame_w,
                frame_h,
                eff_h_flip,
                v_flip,
            ));
        }
    }

    if let Some(sb) = ps.get_bytes(4) {
        if let Ok(sm) = RawMessage::decode(sb) {
            let kind = sm.get_varint(1).unwrap_or(0);
            let scalar = sm.get_f32(2).unwrap_or(0.0);
            let (nat_w, nat_h) = sm
                .get_bytes(3)
                .and_then(decode_tsp_size)
                .filter(|&(w, h)| w > 0.5 && h > 0.5)
                .unwrap_or((frame_w.max(1.0), frame_h.max(1.0)));
            let is_curve_continuous = sm.get_bool(4).unwrap_or(false);
            let spec = match kind {
                0 if scalar.is_finite() && scalar > 0.1 => {
                    let mut s = ParametricPresetSpec::for_kind(
                        crate::presets::PresetShapeKind::RoundedRectangle,
                    );
                    let scale = (frame_w.max(1.0) / nat_w).min(frame_h.max(1.0) / nat_h);
                    s.scalar_a = (scalar * scale).max(0.0);
                    s.scalar_b = if is_curve_continuous { 1.0 } else { 0.0 };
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
                            (scalar / nat_w.max(1.0)).clamp(0.08, 0.85)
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
            let (nat_w, nat_h) = cm
                .get_bytes(1)
                .and_then(decode_tsp_size)
                .filter(|&(w, h)| w > 0.5 && h > 0.5)
                .unwrap_or((frame_w.max(1.0), frame_h.max(1.0)));
            if let Some(tail_pt) = cm.get_bytes(2).and_then(decode_tsp_point) {
                spec.tail_tip_norm = PointF32::new(tail_pt.x / nat_w, tail_pt.y / nat_h);
            }
            if let Some(tail_sz) = cm.get_f32(3).filter(|v| v.is_finite() && *v > 0.0) {
                let min_side = nat_w.min(nat_h).max(1.0);
                spec.tail_width_ratio = (tail_sz / min_side).clamp(0.06, 0.45);
            }
            if let Some(r) = cm.get_f32(4).filter(|v| v.is_finite() && *v >= 0.0) {
                let scale = (frame_w.max(1.0) / nat_w).min(frame_h.max(1.0) / nat_h);
                spec.scalar_a = (r * scale).max(0.0);
            }
            let center_tail = cm.get_bool(5).unwrap_or(false);
            spec.scalar_b = if center_tail { 1.0 } else { 0.0 };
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
            let nat_sz = bm
                .get_bytes(2)
                .and_then(decode_tsp_size)
                .filter(|&(w, h)| w > 1.0e-4 || h > 1.0e-4);
            if let Some(path_b) = bm.get_bytes(3) {
                if let Ok(pm) = RawMessage::decode(path_b) {
                    if let Some((mut bp, _)) = decode_tsp_path_message(&pm, 1.0, 1.0) {
                        if let Some((nw, nh)) = nat_sz {
                            bp = bp.with_natural_size(nw, nh);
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
            let nat_sz = em
                .get_bytes(2)
                .and_then(decode_tsp_size)
                .filter(|&(w, h)| w > 1.0e-4 || h > 1.0e-4);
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
                            nm.get_bytes(f).and_then(decode_tsp_point)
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
                if let Some((nw, nh)) = nat_sz {
                    bp = bp.with_natural_size(nw, nh);
                }
                return Some(VectorPathSource::CustomBezier {
                    path: flip_bezier_in_frame(&bp, frame_w, frame_h, h_flip, v_flip),
                    fill_rule: FillRule::NonZero,
                });
            }
        }
    }
    None
}

fn decode_tsd_line_end(bytes: &[u8]) -> Option<NativeLineEndSpec> {
    let msg = RawMessage::decode(bytes).ok()?;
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

    let line_join = LineJoin::from_u64(msg.get_varint(2).unwrap_or(0));
    let explicit_filled = msg.get_bool(4).or_else(|| msg.get_bool(3));
    let is_filled = explicit_filled.unwrap_or_else(|| {
        !(lower.contains("open") || lower.contains("bar") || lower.contains("line"))
    });
    let raw_path = msg
        .get_bytes(1)
        .and_then(|pb| RawMessage::decode(pb).ok())
        .and_then(|pm| decode_tsp_path_message(&pm, 1.0, 1.0))
        .map(|(bp, _)| bp);
    let end_point = msg
        .get_bytes(3)
        .and_then(decode_tsp_point)
        .unwrap_or_else(|| {
            raw_path
                .as_ref()
                .map(|p| {
                    let b = p.exact_bounds();
                    if b.is_valid() {
                        PointF32::new(b.center().x, b.min_y)
                    } else {
                        PointF32::ZERO
                    }
                })
                .unwrap_or(PointF32::ZERO)
        });
    let scale = raw_path
        .as_ref()
        .map(|bp| {
            let b = bp.exact_bounds();
            let span = b.width().max(b.height());
            if span.is_finite() && span > 0.5 {
                (span / 5.35).clamp(0.45, 2.0)
            } else {
                0.80
            }
        })
        .unwrap_or(1.0);

    if lower.contains("none") {
        return None;
    }
    let kind = if lower.contains("circle") {
        ArrowheadKind::Circle
    } else if lower.contains("diamond") {
        ArrowheadKind::Diamond
    } else if lower.contains("square") {
        ArrowheadKind::Square
    } else if lower.contains("inverted") || lower.contains("stealth") || lower.contains("double") {
        ArrowheadKind::StealthBarb
    } else if lower.contains("open") {
        ArrowheadKind::SimpleOpen
    } else if lower.contains("simple") {
        if is_filled {
            ArrowheadKind::FilledTriangle
        } else {
            ArrowheadKind::SimpleOpen
        }
    } else if lower.contains("bar") || lower.contains("line") {
        ArrowheadKind::BarStop
    } else if raw_path.is_some() {
        if is_filled {
            ArrowheadKind::FilledTriangle
        } else {
            ArrowheadKind::SimpleOpen
        }
    } else {
        return None;
    };

    Some(NativeLineEndSpec {
        kind,
        path: raw_path,
        end_point,
        is_filled,
        line_join,
        scale,
        identifier: ident.to_string(),
    })
}

fn decode_shape_style_any(
    style_id: ObjectId,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<(DrawableGraphicStyle, DrawableNodeExtensions)> {
    let mut chain: Vec<(u32, &RawMessage)> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..16 {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let obj = by_id.get(&cur)?;
        let ptype = obj.primary_type()?;
        if ptype != MSG_TSWP_SHAPE_STYLE && ptype != MSG_TSD_SHAPE_STYLE {
            break;
        }
        let msg = obj.primary_message()?;
        chain.push((ptype, msg));
        let next_parent = if ptype == MSG_TSWP_SHAPE_STYLE {
            msg.get_bytes(1)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|s| s.get_bytes(1).map(|x| x.to_vec()))
                .and_then(|b| RawMessage::decode(&b).ok())
                .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
                .and_then(|pb| decode_reference(&pb).ok())
        } else {
            msg.get_bytes(1)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
                .and_then(|pb| decode_reference(&pb).ok())
        };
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
    let mut ext = DrawableNodeExtensions::default();
    for (ptype, msg) in chain.into_iter().rev() {
        let tsd_props_bytes = if ptype == MSG_TSWP_SHAPE_STYLE {
            msg.get_bytes(1)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|tsd| tsd.get_bytes(11).map(|x| x.to_vec()))
        } else {
            msg.get_bytes(11).map(|x| x.to_vec())
        };
        if let Some(pb) = tsd_props_bytes {
            if let Ok(props) = RawMessage::decode(&pb) {
                if let Some(fb) = props.get_bytes(1) {
                    if let Ok((f, fextra)) = DrawableFill::decode_tsd_fill_with_extra(fb) {
                        style.fill = f;
                        ext.image_fill_extra = fextra.image_fill;
                        ext.transform_gradient = fextra.transform_gradient;
                    }
                }
                if let Some(sb) = props.get_bytes(2) {
                    if let Ok(st_opt) = DrawableStroke::decode_tsd_stroke_with_phase(sb) {
                        match st_opt {
                            Some((st, phase)) => {
                                style.stroke = Some(st);
                                ext.dash_phase_pt = phase;
                            }
                            None => {
                                style.stroke = None;
                                ext.dash_phase_pt = 0.0;
                            }
                        }
                    }
                }
                if let Some(op) = props.get_f32(3) {
                    if op.is_finite() {
                        style.opacity = op.clamp(0.0, 1.0);
                    }
                }
                if let Some(shb) = props.get_bytes(4) {
                    if let Ok(sh_opt) = DropShadowSpec::decode_tsd_shadow_with_details(shb) {
                        match sh_opt {
                            Some((sh, details)) => {
                                style.shadow = Some(sh);
                                ext.shadow_details = Some(details);
                            }
                            None => {
                                style.shadow = None;
                                ext.shadow_details = None;
                            }
                        }
                    }
                }
                if let Some(rb) = props.get_bytes(5) {
                    if let Ok(rf_opt) = ReflectionSpec::decode_tsd_reflection_bytes(rb) {
                        style.reflection = rf_opt;
                    }
                }
                if let Some(heb) = props.get_bytes(6) {
                    if let Some(le) = decode_tsd_line_end(heb) {
                        if let Some(ref mut st) = style.stroke {
                            st.end_arrow = le.kind;
                            st.arrow_scale = le.scale;
                        }
                        ext.end_line_end = Some(le);
                    }
                }
                if let Some(teb) = props.get_bytes(7) {
                    if let Some(le) = decode_tsd_line_end(teb) {
                        if let Some(ref mut st) = style.stroke {
                            st.start_arrow = le.kind;
                            st.arrow_scale = le.scale;
                        }
                        ext.start_line_end = Some(le);
                    }
                }
            }
        }
        if ptype == MSG_TSWP_SHAPE_STYLE {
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
    }
    Some((style, ext))
}

fn decode_mask_archive_3006(
    mask_id: ObjectId,
    img_w: f32,
    img_h: f32,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<(ImageMaskSpec, Option<DrawableTransformSpec>)> {
    let obj = by_id.get(&mask_id)?;
    if obj.primary_type() != Some(MSG_TSD_MASK) {
        return None;
    }
    let msg = obj.primary_message()?;
    let mut mx = 0.0f32;
    let mut my = 0.0f32;
    let mut mw = img_w.max(1.0);
    let mut mh = img_h.max(1.0);
    let mut mask_transform = None;
    if let Some(dr_b) = msg.get_bytes(1) {
        if let Ok(dr) = RawMessage::decode(dr_b) {
            if let Some(gm_b) = dr.get_bytes(1) {
                if let Ok(mut t) = DrawableTransformSpec::decode_geometry_bytes(gm_b) {
                    if t.rotation_deg.abs() > 1.0e-4 {
                        let mut cw = (-t.rotation_deg) % 360.0;
                        if cw > 180.0 {
                            cw -= 360.0;
                        } else if cw <= -180.0 {
                            cw += 360.0;
                        }
                        t.rotation_deg = cw;
                    }
                    mx = t.frame.min_x;
                    my = t.frame.min_y;
                    if t.frame.width() > 0.5 {
                        mw = t.frame.width();
                    }
                    if t.frame.height() > 0.5 {
                        mh = t.frame.height();
                    }
                    mask_transform = Some(t);
                }
            }
        }
    }
    let denom_w = img_w.max(1.0);
    let denom_h = img_h.max(1.0);
    let nx = if mx.is_finite() { mx / denom_w } else { 0.0 };
    let ny = if my.is_finite() { my / denom_h } else { 0.0 };
    let nw = if mw.is_finite() {
        (mw / denom_w).max(1.0e-4)
    } else {
        1.0
    };
    let nh = if mh.is_finite() {
        (mh / denom_h).max(1.0e-4)
    } else {
        1.0
    };
    let mask_shape = msg
        .get_bytes(2)
        .and_then(|pb| decode_native_path_source(pb, mw, mh))
        .unwrap_or_default();
    Some((
        ImageMaskSpec {
            crop_norm_rect: RectF32::from_xywh(nx, ny, nw, nh),
            mask_shape,
        },
        mask_transform,
    ))
}

#[derive(Debug, Clone, Default)]
struct ResolvedCharProps {
    font_family: Option<String>,
    font_size_pt: Option<f32>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strikethrough: Option<bool>,
    color: Option<ColorRgba8>,
    background_color: Option<ColorRgba8>,
    baseline_shift_pt: Option<f32>,
}

impl ResolvedCharProps {
    fn apply_from_char_props_msg(&mut self, pm: &RawMessage) {
        if let Some(b) = pm.get_bool(1) {
            self.bold = Some(b);
        }
        if let Some(it) = pm.get_bool(2) {
            self.italic = Some(it);
        }
        if let Some(fs) = pm.get_f32(3).filter(|v| v.is_finite() && *v > 0.5) {
            self.font_size_pt = Some(fs);
        }
        if pm.get_bool(4) == Some(true) && pm.get_str(5).ok().flatten().is_none() {
            self.font_family = None;
        }
        if let Ok(Some(fam)) = pm.get_str(5) {
            if !fam.is_empty() {
                self.font_family = Some(fam.to_string());
            }
        }
        if pm.get_bool(6) == Some(true) && pm.get_bytes(7).is_none() {
            self.color = None;
        }
        if let Some(cb) = pm.get_bytes(7) {
            if let Ok(c) = ColorRgba8::from_tsp_color_bytes(cb) {
                self.color = Some(c);
            }
        }
        if let Some(fb) = pm.get_bytes(46) {
            if let Ok(fm) = RawMessage::decode(fb) {
                if let Some(cb) = fm.get_bytes(1) {
                    if let Ok(c) = ColorRgba8::from_tsp_color_bytes(cb) {
                        self.color = Some(c);
                    }
                }
            }
        }
        if let Some(ul) = pm.get_varint(10) {
            self.underline = Some(ul != 0);
        }
        if let Some(st) = pm.get_varint(11) {
            self.strikethrough = Some(st != 0);
        }
        if let Some(bs) = pm.get_f32(14).filter(|v| v.is_finite()) {
            self.baseline_shift_pt = Some(bs);
        }
        if pm.get_bool(25) == Some(true) && pm.get_bytes(26).is_none() {
            self.background_color = None;
        }
        if let Some(bgb) = pm.get_bytes(26) {
            if let Ok(c) = ColorRgba8::from_tsp_color_bytes(bgb) {
                self.background_color = Some(c);
            }
        }
    }

    fn merge_overlay(&self, overlay: &Self) -> Self {
        Self {
            font_family: overlay
                .font_family
                .clone()
                .or_else(|| self.font_family.clone()),
            font_size_pt: overlay.font_size_pt.or(self.font_size_pt),
            bold: overlay.bold.or(self.bold),
            italic: overlay.italic.or(self.italic),
            underline: overlay.underline.or(self.underline),
            strikethrough: overlay.strikethrough.or(self.strikethrough),
            color: overlay.color.or(self.color),
            background_color: overlay.background_color.or(self.background_color),
            baseline_shift_pt: overlay.baseline_shift_pt.or(self.baseline_shift_pt),
        }
    }
}

#[derive(Debug, Clone)]
struct ResolvedParaStyle {
    alignment: ShapeTextAlignment,
    space_before_pt: f32,
    space_after_pt: f32,
    line_spacing_multiple: f32,
    char_props: ResolvedCharProps,
}

impl Default for ResolvedParaStyle {
    fn default() -> Self {
        Self {
            alignment: ShapeTextAlignment::Left,
            space_before_pt: 0.0,
            space_after_pt: 0.0,
            line_spacing_multiple: 1.0,
            char_props: ResolvedCharProps::default(),
        }
    }
}

fn resolve_char_style_2021(
    style_id: ObjectId,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> ResolvedCharProps {
    let mut chain: Vec<&RawMessage> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..16 {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let Some(obj) = by_id.get(&cur) else {
            break;
        };
        if obj.primary_type() != Some(MSG_TSWP_CHARACTER_STYLE) {
            break;
        }
        let Some(msg) = obj.primary_message() else {
            break;
        };
        chain.push(msg);
        let next = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    let mut props = ResolvedCharProps::default();
    for msg in chain.into_iter().rev() {
        if let Some(pb) = msg.get_bytes(11) {
            if let Ok(pm) = RawMessage::decode(pb) {
                props.apply_from_char_props_msg(&pm);
            }
        }
    }
    props
}

fn resolve_para_style_2022(
    style_id: ObjectId,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> ResolvedParaStyle {
    let mut chain: Vec<&RawMessage> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..16 {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let Some(obj) = by_id.get(&cur) else {
            break;
        };
        if obj.primary_type() != Some(MSG_TSWP_PARAGRAPH_STYLE) {
            break;
        }
        let Some(msg) = obj.primary_message() else {
            break;
        };
        chain.push(msg);
        let next = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    let mut out = ResolvedParaStyle::default();
    for msg in chain.into_iter().rev() {
        if let Some(cb) = msg.get_bytes(11) {
            if let Ok(cm) = RawMessage::decode(cb) {
                out.char_props.apply_from_char_props_msg(&cm);
            }
        }
        if let Some(pb) = msg.get_bytes(12) {
            if let Ok(pm) = RawMessage::decode(pb) {
                if let Some(al) = pm.get_varint(1) {
                    out.alignment = ShapeTextAlignment::from_u64(al);
                }
                if let Some(sa) = pm.get_f32(20).filter(|v| v.is_finite() && *v >= 0.0) {
                    out.space_after_pt = sa;
                }
                if let Some(sb) = pm.get_f32(21).filter(|v| v.is_finite() && *v >= 0.0) {
                    out.space_before_pt = sb;
                }
                if let Some(lsb) = pm.get_bytes(13) {
                    if let Ok(lsm) = RawMessage::decode(lsb) {
                        let mode = lsm.get_varint(1).unwrap_or(0);
                        let amt = lsm.get_f32(2).unwrap_or(1.0);
                        if mode == 0 && amt.is_finite() && amt > 0.1 {
                            out.line_spacing_multiple = amt.clamp(0.5, 6.0);
                        }
                    }
                }
            }
        }
    }
    out
}

fn decode_attr_table_runs(storage: &RawMessage, field_no: u32) -> Vec<(usize, Option<ObjectId>)> {
    let Some(tb) = storage.get_bytes(field_no) else {
        return Vec::new();
    };
    let Ok(tm) = RawMessage::decode(tb) else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    for eb in tm.get_all_bytes(1).into_iter().take(8_192) {
        let Ok(em) = RawMessage::decode(eb) else {
            continue;
        };
        let char_idx = em.get_varint(1).unwrap_or(0) as usize;
        let obj_id = em.get_bytes(2).and_then(|b| decode_reference(b).ok());
        runs.push((char_idx, obj_id));
    }
    runs.sort_by_key(|(idx, _)| *idx);
    runs
}

fn utf16_offset_to_utf8_byte(text: &str, utf16_idx: usize) -> usize {
    let mut acc = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if acc >= utf16_idx {
            return byte_idx;
        }
        acc += ch.len_utf16();
    }
    text.len()
}

fn decode_storage_text_and_rich(
    storage_msg: &RawMessage,
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> (String, Option<ShapeRichText>) {
    let mut full_text = String::new();
    for ch in storage_msg.get_all_bytes(3) {
        if let Ok(t) = std::str::from_utf8(ch) {
            full_text.push_str(t);
        }
    }
    if full_text.is_empty() {
        return (full_text, None);
    }

    let para_runs = decode_attr_table_runs(storage_msg, 5);
    let char_runs = decode_attr_table_runs(storage_msg, 8);

    let mut para_spans: Vec<(usize, usize, usize)> = Vec::new();
    let mut p_start_byte = 0usize;
    let mut p_start_u16 = 0usize;
    let mut cur_u16 = 0usize;
    for (bidx, ch) in full_text.char_indices() {
        let next_u16 = cur_u16 + ch.len_utf16();
        if ch == '\n' || ch == '\r' || ch == '\u{2028}' || ch == '\u{2029}' {
            para_spans.push((p_start_byte, bidx, p_start_u16));
            p_start_byte = bidx + ch.len_utf8();
            p_start_u16 = next_u16;
        }
        cur_u16 = next_u16;
    }
    if p_start_byte <= full_text.len() {
        para_spans.push((p_start_byte, full_text.len(), p_start_u16));
    }

    let mut paragraphs = Vec::with_capacity(para_spans.len());
    for (ps_byte, pe_byte, ps_u16) in para_spans {
        let active_para_id = para_runs
            .iter()
            .rev()
            .find(|(idx, _)| *idx <= ps_u16)
            .and_then(|(_, id)| *id);
        let pstyle = active_para_id
            .map(|pid| resolve_para_style_2022(pid, by_id))
            .unwrap_or_default();

        let para_slice = &full_text[ps_byte..pe_byte];
        let para_len_u16: usize = para_slice.chars().map(char::len_utf16).sum();
        let pe_u16 = ps_u16 + para_len_u16;

        let mut split_u16s: Vec<usize> = vec![ps_u16, pe_u16];
        for (cidx, _) in &char_runs {
            if *cidx > ps_u16 && *cidx < pe_u16 {
                split_u16s.push(*cidx);
            }
        }
        split_u16s.sort_unstable();
        split_u16s.dedup();

        let mut runs = Vec::new();
        for win in split_u16s.windows(2) {
            let r_start_u16 = win[0];
            let r_end_u16 = win[1];
            let b0 = utf16_offset_to_utf8_byte(&full_text, r_start_u16).clamp(ps_byte, pe_byte);
            let b1 = utf16_offset_to_utf8_byte(&full_text, r_end_u16).clamp(b0, pe_byte);
            if b0 == b1 && para_len_u16 > 0 {
                continue;
            }
            let active_char_id = char_runs
                .iter()
                .rev()
                .find(|(idx, _)| *idx <= r_start_u16)
                .and_then(|(_, id)| *id);
            let merged = match active_char_id {
                Some(cid) => {
                    let cs = resolve_char_style_2021(cid, by_id);
                    pstyle.char_props.merge_overlay(&cs)
                }
                None => pstyle.char_props.clone(),
            };
            runs.push(ShapeRichTextRun {
                text: full_text[b0..b1].to_string(),
                font_family: merged.font_family,
                font_size_pt: merged.font_size_pt,
                bold: merged.bold.unwrap_or(false),
                italic: merged.italic.unwrap_or(false),
                underline: merged.underline.unwrap_or(false),
                strikethrough: merged.strikethrough.unwrap_or(false),
                color: merged.color,
                background_color: merged.background_color,
                baseline_shift_pt: merged.baseline_shift_pt.unwrap_or(0.0),
            });
        }
        paragraphs.push(ShapeRichTextParagraph {
            alignment: pstyle.alignment,
            space_before_pt: pstyle.space_before_pt,
            space_after_pt: pstyle.space_after_pt,
            line_spacing_multiple: pstyle.line_spacing_multiple,
            runs,
        });
    }

    (full_text, Some(ShapeRichText { paragraphs }))
}

fn extract_caption_storage_ref(
    raw: &[u8],
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<(String, Option<ShapeRichText>)> {
    if let Ok(oid) = decode_reference(raw) {
        if let Some(obj) = by_id.get(&oid) {
            if obj.primary_type() == Some(MSG_TSWP_STORAGE) {
                if let Some(sm) = obj.primary_message() {
                    let (txt, rich) = decode_storage_text_and_rich(sm, by_id);
                    if !txt.is_empty() {
                        return Some((txt, rich));
                    }
                }
            } else if obj.primary_type() == Some(MSG_TSWP_SHAPE_INFO) {
                if let Some(sh) = obj.primary_message() {
                    if let Some(sid) = sh.get_bytes(2).and_then(|b| decode_reference(b).ok()) {
                        if let Some(so) = by_id.get(&sid) {
                            if so.primary_type() == Some(MSG_TSWP_STORAGE) {
                                if let Some(sm) = so.primary_message() {
                                    let (txt, rich) = decode_storage_text_and_rich(sm, by_id);
                                    if !txt.is_empty() {
                                        return Some((txt, rich));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        if !s.is_empty() && !s.chars().any(|c| c.is_control()) {
            return Some((s.to_string(), None));
        }
    }
    None
}

fn decode_drawable_caption_meta(
    dr_bytes: &[u8],
    by_id: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<DrawableCaptionMeta> {
    let dr0 = RawMessage::decode(dr_bytes).ok()?;
    let mut candidates: Vec<RawMessage> = vec![dr0.clone()];
    if let Some(b1) = dr0.get_bytes(1) {
        if let Ok(m1) = RawMessage::decode(b1) {
            if let Some(b2) = m1.get_bytes(1) {
                if let Ok(m2) = RawMessage::decode(b2) {
                    candidates.push(m2);
                }
            }
            candidates.push(m1);
        }
    }

    let mut meta = DrawableCaptionMeta::default();
    let mut any = false;
    for m in &candidates {
        if meta.caption.is_none() {
            if let Some(cb) = m.get_bytes(10) {
                if let Some((txt, rich)) = extract_caption_storage_ref(cb, by_id) {
                    meta.caption = Some(txt);
                    meta.caption_rich = rich;
                    any = true;
                }
            }
        }
        if meta.title.is_none() {
            if let Some(tb) = m.get_bytes(11) {
                if let Some((txt, rich)) = extract_caption_storage_ref(tb, by_id) {
                    meta.title = Some(txt);
                    meta.title_rich = rich;
                    any = true;
                }
            }
        }
        if let Some(ch) = m.get_bool(12) {
            meta.caption_hidden = ch;
            any = true;
        }
        if let Some(th) = m.get_bool(13) {
            meta.title_hidden = th;
            any = true;
        }
    }
    (any && (meta.caption.is_some() || meta.title.is_some())).then_some(meta)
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
    let is_movie = obj.primary_type() == Some(MSG_TSD_MOVIE);
    if is_image && (msg.get_bytes(100).is_some() || msg.get_bytes(102).is_some()) {
        return Ok(None);
    }
    if obj.primary_type() == Some(MSG_TSWP_SHAPE_INFO) {
        let shape_msg =
            RawMessage::decode(dr_bytes).map_err(|_| DrawableError::WireDecode("shape_info"))?;
        let Some(inner_dr_b) = shape_msg.get_bytes(1) else {
            return Ok(None);
        };
        let (
            transform,
            wrap,
            accessibility_description,
            locked,
            page_index,
            z_order,
            mut style,
            mut ext,
        ) = decode_base_envelope(inner_dr_b, false)?;
        if let Some(style_id) = shape_msg
            .get_bytes(2)
            .and_then(|b| decode_reference(b).ok())
        {
            if let Some((resolved, resolved_ext)) = decode_shape_style_any(style_id, by_id) {
                style = resolved;
                ext = resolved_ext;
            }
        }
        if let Some(off) = shape_msg.get_f32(6).filter(|v| v.is_finite()) {
            ext.stroke_pattern_offset_distance_pt = off;
            ext.dash_phase_pt += off;
        }
        ext.caption_meta = decode_drawable_caption_meta(inner_dr_b, by_id);
        let path_source = shape_msg
            .get_bytes(3)
            .and_then(|pb| {
                decode_native_path_source(pb, transform.frame.width(), transform.frame.height())
                    .or_else(|| VectorPathSource::decode_bytes(pb).ok())
            })
            .unwrap_or_default();
        let (text_caption, rich_text) = msg
            .get_bytes(2)
            .and_then(|b| decode_reference(b).ok())
            .and_then(|sid| by_id.get(&sid))
            .filter(|o| o.primary_type() == Some(MSG_TSWP_STORAGE))
            .and_then(|o| o.primary_message())
            .map(|sm| decode_storage_text_and_rich(sm, by_id))
            .unwrap_or_else(|| (String::new(), None));
        ext.rich_text = rich_text;
        if style.fill == DrawableFill::None
            && style.stroke.is_none()
            && text_caption.trim().is_empty()
        {
            return Ok(None);
        }
        if style.fill == DrawableFill::None && text_caption.trim().is_empty() {
            if let Some(ref st) = style.stroke {
                if st.start_arrow != ArrowheadKind::None
                    || st.end_arrow != ArrowheadKind::None
                    || ext.start_line_end.is_some()
                    || ext.end_line_end.is_some()
                {
                    if let Some(children) = build_arrowed_line_children(
                        obj.id,
                        page_index,
                        z_order,
                        &transform,
                        &path_source,
                        &style,
                        st,
                        &ext,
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
                            ext: Box::new(ext),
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
            ext: Box::new(ext),
        }));
    }

    if matches!(
        obj.primary_type(),
        Some(MSG_TSD_CONNECTION_LINE | MSG_TSD_CONNECTION_LINE_LEGACY)
    ) && msg.get_bytes(5).is_none()
        && msg.get_bytes(6).is_none()
        && msg.get_bytes(7).is_none()
    {
        if let Ok(shape_msg) = RawMessage::decode(dr_bytes) {
            if let Some(inner_dr_b) = shape_msg.get_bytes(1) {
                let (
                    transform,
                    wrap,
                    accessibility_description,
                    locked,
                    page_index,
                    z_order,
                    mut style,
                    mut ext,
                ) = decode_base_envelope(inner_dr_b, false)?;
                if let Some(style_id) = shape_msg
                    .get_bytes(2)
                    .and_then(|b| decode_reference(b).ok())
                {
                    if let Some((resolved, resolved_ext)) = decode_shape_style_any(style_id, by_id)
                    {
                        style = resolved;
                        ext = resolved_ext;
                    }
                }
                if let Some(off) = shape_msg.get_f32(6).filter(|v| v.is_finite()) {
                    ext.stroke_pattern_offset_distance_pt = off;
                    ext.dash_phase_pt += off;
                }
                ext.caption_meta = decode_drawable_caption_meta(inner_dr_b, by_id);

                let from_id = msg.get_bytes(2).and_then(|b| decode_reference(b).ok());
                let to_id = msg.get_bytes(3).and_then(|b| decode_reference(b).ok());

                let mut curve = ConnectorCurveKind::CurvedCubic { curvature: 0.35 };
                let mut fallback_start =
                    PointF32::new(transform.frame.min_x, transform.frame.min_y);
                let mut fallback_end = PointF32::new(transform.frame.max_x, transform.frame.max_y);

                if let Some(ps_b) = shape_msg.get_bytes(3) {
                    if let Ok(ps) = RawMessage::decode(ps_b) {
                        let h_flip = ps.get_bool(1).unwrap_or(false);
                        let v_flip = ps.get_bool(2).unwrap_or(false);
                        if let Some(cl_b) = ps.get_bytes(7) {
                            if let Ok(cl) = RawMessage::decode(cl_b) {
                                let cl_type = cl.get_varint(2).unwrap_or(0);
                                curve = if cl_type == 1 {
                                    ConnectorCurveKind::OrthogonalManhattan {
                                        corner_radius_pt: 0.0,
                                        mid_offset_pt: 0.0,
                                    }
                                } else {
                                    ConnectorCurveKind::CurvedCubic { curvature: 0.35 }
                                };
                                let out_from =
                                    cl.get_f32(3).filter(|v| v.is_finite()).unwrap_or(0.0);
                                let out_to = cl.get_f32(4).filter(|v| v.is_finite()).unwrap_or(0.0);
                                if out_from.abs() > 1.0e-4 || out_to.abs() > 1.0e-4 {
                                    ext.connector_outsets_pt = Some((out_from, out_to));
                                }
                                if let Some(bp_b) = cl.get_bytes(1) {
                                    if let Ok(bm) = RawMessage::decode(bp_b) {
                                        let nat_sz = bm
                                            .get_bytes(2)
                                            .and_then(decode_tsp_size)
                                            .filter(|&(w, h)| w > 1.0e-4 || h > 1.0e-4);
                                        if let Some(path_b) = bm.get_bytes(3) {
                                            if let Ok(pm) = RawMessage::decode(path_b) {
                                                if let Some((mut bp, _)) =
                                                    decode_tsp_path_message(&pm, 1.0, 1.0)
                                                {
                                                    if let Some((nw, nh)) = nat_sz {
                                                        bp = bp.with_natural_size(nw, nh);
                                                    }
                                                    let flipped = flip_bezier_in_frame(
                                                        &bp,
                                                        transform.frame.width(),
                                                        transform.frame.height(),
                                                        h_flip,
                                                        v_flip,
                                                    );
                                                    let fitted =
                                                        flipped.fit_into_rect(transform.frame);
                                                    if let Some((p0, p1, _, _)) =
                                                        extract_open_path_endpoints_and_tangents(
                                                            &fitted,
                                                        )
                                                    {
                                                        fallback_start = p0;
                                                        fallback_end = p1;
                                                    }
                                                    ext.native_connector_path = Some(fitted);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else if let Some(src) = decode_native_path_source(
                            ps_b,
                            transform.frame.width(),
                            transform.frame.height(),
                        ) {
                            let (local_p, _) = src.resolve_local_path(transform.frame);
                            if let Some((p0, p1, _, _)) =
                                extract_open_path_endpoints_and_tangents(&local_p)
                            {
                                fallback_start = p0;
                                fallback_end = p1;
                            }
                            ext.native_connector_path = Some(local_p);
                        }
                    }
                }

                let start = match from_id {
                    Some(target_id) => ConnectorEndpoint::Attached {
                        target_id,
                        magnet: MagnetAnchor::AutoNearest,
                    },
                    None => ConnectorEndpoint::FreePoint(fallback_start),
                };
                let end = match to_id {
                    Some(target_id) => ConnectorEndpoint::Attached {
                        target_id,
                        magnet: MagnetAnchor::AutoNearest,
                    },
                    None => ConnectorEndpoint::FreePoint(fallback_end),
                };

                return Ok(Some(DrawableNode {
                    id: obj.id,
                    page_index,
                    z_order,
                    transform,
                    style,
                    wrap,
                    accessibility_description,
                    locked,
                    content: DrawableContent::ConnectionLine { start, end, curve },
                    ext: Box::new(ext),
                }));
            }
        }
    }

    let (
        transform,
        wrap,
        accessibility_description,
        locked,
        page_index,
        z_order,
        mut style,
        mut ext,
    ) = decode_base_envelope(dr_bytes, is_image || is_movie)?;
    ext.caption_meta = decode_drawable_caption_meta(dr_bytes, by_id);

    if is_image || is_movie {
        let media_style_id = msg
            .get_bytes(3)
            .and_then(|b| decode_reference(b).ok())
            .or_else(|| {
                if is_movie {
                    msg.get_bytes(19).and_then(|b| decode_reference(b).ok())
                } else {
                    None
                }
            })
            .or_else(|| {
                RawMessage::decode(dr_bytes)
                    .ok()
                    .and_then(|dr| dr.get_bytes(2).map(|b| b.to_vec()))
                    .and_then(|b| decode_reference(&b).ok())
            });
        if let Some(ms_id) = media_style_id {
            if let Some((resolved_ms, mut ms_ext)) = decode_media_style_3016(ms_id, by_id) {
                ms_ext.caption_meta = ext.caption_meta.take();
                style = resolved_ms;
                ext = ms_ext;
            }
        }
    }

    let content = match obj.primary_type() {
        Some(MSG_TSD_SHAPE) => {
            if let Some(style_id) = msg.get_bytes(2).and_then(|b| decode_reference(b).ok()) {
                if let Some((resolved, mut resolved_ext)) = decode_shape_style_any(style_id, by_id)
                {
                    resolved_ext.caption_meta = ext.caption_meta.take();
                    style = resolved;
                    ext = resolved_ext;
                }
            }
            if let Some(off) = msg.get_f32(6).filter(|v| v.is_finite()) {
                ext.stroke_pattern_offset_distance_pt = off;
                ext.dash_phase_pt += off;
            }
            let path_source = match msg.get_bytes(3) {
                Some(pb) => {
                    if let Some(native) = decode_native_path_source(
                        pb,
                        transform.frame.width(),
                        transform.frame.height(),
                    ) {
                        native
                    } else {
                        VectorPathSource::decode_bytes(pb)?
                    }
                }
                None => VectorPathSource::default(),
            };
            let text_caption = msg.get_str(9).ok().flatten().unwrap_or("").to_string();
            if style.fill == DrawableFill::None && text_caption.trim().is_empty() {
                if let Some(ref st) = style.stroke {
                    if st.start_arrow != ArrowheadKind::None
                        || st.end_arrow != ArrowheadKind::None
                        || ext.start_line_end.is_some()
                        || ext.end_line_end.is_some()
                    {
                        if let Some(children) = build_arrowed_line_children(
                            obj.id,
                            page_index,
                            z_order,
                            &transform,
                            &path_source,
                            &style,
                            st,
                            &ext,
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
                                ext: Box::new(ext),
                            }));
                        }
                    }
                }
            }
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
            let enhanced_ref = read_data_ref(17);
            let adjusted_ref = read_data_ref(15);
            let orig_ref = read_data_ref(11);
            let uses_prebaked_adjustments = enhanced_ref.is_some() || adjusted_ref.is_some();
            let data_id = enhanced_ref.or(adjusted_ref).or(orig_ref).unwrap_or(0);
            let asset_name = msg
                .get_str(12)
                .ok()
                .flatten()
                .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
                .unwrap_or("")
                .to_string();
            let mut svg_data_id = None;
            let mut inline_svg = None;
            if let Some(svg_b) = msg.get_bytes(23) {
                let trimmed = svg_b
                    .iter()
                    .copied()
                    .skip_while(|b| b.is_ascii_whitespace());
                let looks_like_xml = trimmed.take(1).next() == Some(b'<');
                if looks_like_xml {
                    if let Ok(doc) = parse_svg_subset(svg_b, &SecurityBudget::strict_default()) {
                        inline_svg = Some(doc);
                    }
                } else if let Some(did) = read_data_ref(23) {
                    svg_data_id = Some(did);
                }
            }
            if asset_name.is_empty()
                && data_id == 0
                && svg_data_id.is_none()
                && inline_svg.is_none()
            {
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
            let instant_alpha_path = msg
                .get_bytes(10)
                .and_then(|pb| RawMessage::decode(pb).ok())
                .and_then(|pm| decode_tsp_path_message(&pm, 1.0, 1.0))
                .map(|(bp, _)| {
                    if let Some((pw, ph)) = natural_pixel_size {
                        bp.with_natural_size(pw as f32, ph as f32)
                    } else {
                        bp.with_natural_size(transform.frame.width(), transform.frame.height())
                    }
                });
            let mut adjustments = ImageAdjustments::default();
            let mut extra_adjustments = ExtendedImageAdjustments::default();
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
                    if let Some(v) = am.get_f32(4).filter(|v| v.is_finite()) {
                        extra_adjustments.highlights = v;
                    }
                    if let Some(v) = am.get_f32(5).filter(|v| v.is_finite()) {
                        extra_adjustments.shadows = v;
                    }
                    if let Some(v) = am.get_f32(6).filter(|v| v.is_finite()) {
                        adjustments.sharpen = v;
                    }
                    if let Some(v) = am.get_f32(7).filter(|v| v.is_finite()) {
                        extra_adjustments.denoise = v;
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
                    if let Some(enh) = am.get_bool(13) {
                        extra_adjustments.enhance = enh;
                    }
                }
            }
            let mut mask_transform = None;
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
                        })
                        .map(|(m, mt)| {
                            mask_transform = mt;
                            m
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
                    .map(|(m, mt)| {
                        mask_transform = mt;
                        m
                    })
            };
            let has_extra = mask_transform.is_some()
                || instant_alpha_path.is_some()
                || !extra_adjustments.is_identity()
                || svg_data_id.is_some()
                || inline_svg.is_some();
            let extra = has_extra.then(|| {
                Box::new(RasterMediaExtra {
                    mask_transform,
                    instant_alpha_path,
                    extra_adjustments,
                    svg_data_id,
                    svg_asset_name: None,
                    inline_svg,
                })
            });
            DrawableContent::RasterMedia(RasterMediaSpec {
                asset_name,
                data_id,
                natural_pixel_size,
                adjustments,
                scale_fit: ImageScaleFit::ScaleToFillCrop,
                mask,
                uses_prebaked_adjustments,
                is_movie_poster: false,
                extra,
            })
        }
        Some(MSG_TSD_MOVIE) => {
            let read_data_ref = |field_no: u32| -> Option<u64> {
                let m = RawMessage::decode(msg.get_bytes(field_no)?).ok()?;
                if m.get_f32(1).is_some() {
                    return None;
                }
                m.get_varint(1).filter(|&id| id > 0)
            };
            let data_id = read_data_ref(15)
                .or_else(|| read_data_ref(16))
                .or_else(|| read_data_ref(18))
                .unwrap_or(0);
            let asset_name = msg
                .get_str(12)
                .ok()
                .flatten()
                .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
                .unwrap_or("")
                .to_string();
            if data_id == 0 && asset_name.is_empty() {
                return Ok(None);
            }
            let natural_pixel_size = RawMessage::decode(dr_bytes)
                .ok()
                .and_then(|ma| ma.get_bytes(2).map(|b| b.to_vec()))
                .and_then(|b| decode_tsp_size(&b))
                .and_then(|(w, h)| {
                    let rw = w.round() as u32;
                    let rh = h.round() as u32;
                    (rw > 0 && rh > 0).then_some((rw, rh))
                });
            let mut media = RasterMediaSpec::new(asset_name, data_id);
            media.natural_pixel_size = natural_pixel_size;
            media.is_movie_poster = true;
            DrawableContent::RasterMedia(media)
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
        ext: Box::new(ext),
    }))
}

fn extract_open_path_endpoints_and_tangents(
    path: &BezierPath,
) -> Option<(PointF32, PointF32, PointF32, PointF32)> {
    if path.verbs.len() < 2 {
        return None;
    }
    if path.verbs.iter().any(|v| matches!(v, PathVerb::Close)) {
        return None;
    }
    let first_move_count = path
        .verbs
        .iter()
        .filter(|v| matches!(v, PathVerb::MoveTo(_)))
        .count();
    if first_move_count != 1 {
        return None;
    }
    if path.verbs.len() == 2 {
        if let (PathVerb::MoveTo(p0), PathVerb::LineTo(p1)) = (path.verbs[0], path.verbs[1]) {
            if p0.x.is_finite() && p0.y.is_finite() && p1.x.is_finite() && p1.y.is_finite() {
                let d = p1.sub(p0);
                if d.length_sq() > 0.25 {
                    let dir = d.normalized();
                    return Some((p0, p1, dir.scale(-1.0), dir));
                }
            }
            return None;
        }
    }
    let tbl = path.arc_length_table(24);
    if !tbl.total_length_pt.is_finite() || tbl.total_length_pt <= 0.5 {
        return None;
    }
    let (p0, t0) = tbl.point_and_tangent_at_fraction(0.0);
    let (p1, t1) = tbl.point_and_tangent_at_fraction(1.0);
    if !p0.x.is_finite() || !p0.y.is_finite() || !p1.x.is_finite() || !p1.y.is_finite() {
        return None;
    }
    let start_dir_into_tip = if t0.length_sq() > 0.1 {
        t0.normalized().scale(-1.0)
    } else {
        p0.sub(p1).normalized()
    };
    let end_dir_into_tip = if t1.length_sq() > 0.1 {
        t1.normalized()
    } else {
        p1.sub(p0).normalized()
    };
    Some((p0, p1, start_dir_into_tip, end_dir_into_tip))
}

fn trim_open_path_ends(path: &BezierPath, start_trim: f32, end_trim: f32) -> BezierPath {
    if start_trim <= 1.0e-4 && end_trim <= 1.0e-4 {
        return path.clone();
    }
    if path.verbs.len() == 2 {
        if let (PathVerb::MoveTo(p0), PathVerb::LineTo(p1)) = (path.verbs[0], path.verbs[1]) {
            let delta = p1.sub(p0);
            let seg_len = delta.length();
            if seg_len > 0.5 {
                let dir = delta.scale(1.0 / seg_len);
                let sp0 = p0.add(dir.scale(start_trim.min(seg_len * 0.45)));
                let sp1 = p1.sub(dir.scale(end_trim.min(seg_len * 0.45)));
                let mut out = BezierPath::with_capacity(2);
                out.move_to_pt(sp0).line_to_pt(sp1);
                return out;
            }
        }
    }
    let subs = path.flatten(0.35);
    if subs.is_empty() || subs[0].points.len() < 2 {
        return path.clone();
    }
    let mut pts = subs[0].points.clone();
    let mut rem_start = start_trim.max(0.0);
    while rem_start > 1.0e-4 && pts.len() >= 2 {
        let seg_len = pts[0].dist(pts[1]);
        if seg_len <= rem_start && pts.len() > 2 {
            rem_start -= seg_len;
            pts.remove(0);
        } else if seg_len > 1.0e-5 {
            pts[0] = pts[0].lerp(pts[1], (rem_start / seg_len).min(0.9));
            break;
        } else {
            break;
        }
    }
    let mut rem_end = end_trim.max(0.0);
    while rem_end > 1.0e-4 && pts.len() >= 2 {
        let last = pts.len() - 1;
        let seg_len = pts[last].dist(pts[last - 1]);
        if seg_len <= rem_end && pts.len() > 2 {
            rem_end -= seg_len;
            pts.pop();
        } else if seg_len > 1.0e-5 {
            pts[last] = pts[last].lerp(pts[last - 1], (rem_end / seg_len).min(0.9));
            break;
        } else {
            break;
        }
    }
    BezierPath::from_polyline(&pts, false)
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
    ext: &DrawableNodeExtensions,
    wrap: DrawableWrapSpec,
    locked: bool,
) -> Option<Vec<DrawableNode>> {
    let (local_path, _) = path_source.resolve_local_path(transform.frame);
    let (p0, p1, start_dir_into_tip, end_dir_into_tip) =
        extract_open_path_endpoints_and_tangents(&local_path)?;
    let total_len = if local_path.verbs.len() == 2 {
        p1.sub(p0).length()
    } else {
        local_path.arc_length_table(24).total_length_pt
    };
    if !total_len.is_finite() || total_len <= 0.5 {
        return None;
    }

    let start_geom = if let Some(ref le) = ext.start_line_end {
        le.build_oriented_geometry(p0, start_dir_into_tip, st.width_pt, st.arrow_scale)
    } else {
        st.start_arrow
            .build_oriented_geometry(p0, start_dir_into_tip, st.width_pt, st.arrow_scale)
    };
    let end_geom = if let Some(ref le) = ext.end_line_end {
        le.build_oriented_geometry(p1, end_dir_into_tip, st.width_pt, st.arrow_scale)
    } else {
        st.end_arrow
            .build_oriented_geometry(p1, end_dir_into_tip, st.width_pt, st.arrow_scale)
    };
    if start_geom.is_none() && end_geom.is_none() {
        return None;
    }

    let start_trim = start_geom
        .as_ref()
        .map(|(_, _, pull)| *pull)
        .unwrap_or(0.0)
        .min(total_len * 0.45);
    let end_trim = end_geom
        .as_ref()
        .map(|(_, _, pull)| *pull)
        .unwrap_or(0.0)
        .min(total_len * 0.45);

    let shaft_path = trim_open_path_ends(&local_path, start_trim, end_trim);
    let shaft_frame = shaft_path.exact_bounds();
    let mut shaft_stroke = st.clone();
    shaft_stroke.start_arrow = ArrowheadKind::None;
    shaft_stroke.end_arrow = ArrowheadKind::None;
    let shaft_ext = DrawableNodeExtensions {
        dash_phase_pt: ext.dash_phase_pt,
        stroke_pattern_offset_distance_pt: ext.stroke_pattern_offset_distance_pt,
        shadow_details: ext.shadow_details,
        blend_mode: ext.blend_mode,
        ..DrawableNodeExtensions::default()
    };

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
        ext: Box::new(shaft_ext),
    });

    for (idx, geom_opt) in [start_geom, end_geom].into_iter().enumerate() {
        let Some((arrow_path, is_filled, _)) = geom_opt else {
            continue;
        };
        let arrow_frame = arrow_path.exact_bounds();
        if !arrow_frame.is_valid() {
            continue;
        }
        let mut arrow_stroke = shaft_stroke.clone();
        arrow_stroke.dash = crate::style::DashPattern::Solid;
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
                stroke: Some(arrow_stroke),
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
            ext: Box::new(DrawableNodeExtensions {
                shadow_details: ext.shadow_details,
                blend_mode: ext.blend_mode,
                ..DrawableNodeExtensions::default()
            }),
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
