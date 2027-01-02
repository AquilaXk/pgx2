#![forbid(unsafe_code)]

use crate::bezier::{BezierPath, PointF32};
use pgx2_wire::{RawMessage, WireError};
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorRgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for ColorRgba8 {
    fn default() -> Self {
        Self::BLACK
    }
}

impl ColorRgba8 {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    pub const SLATE_900: Self = Self::rgb(15, 23, 42);
    pub const SLATE_600: Self = Self::rgb(71, 85, 105);
    pub const PAGES_BLUE: Self = Self::rgb(37, 99, 235);
    pub const PAGES_SKY_LIGHT: Self = Self::rgb(224, 242, 254);

    #[inline]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[inline]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let clean = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        match clean.len() {
            6 => {
                let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
                let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
                let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
                let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
                let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
                let a = u8::from_str_radix(&clean[6..8], 16).ok()?;
                Some(Self::rgba(r, g, b, a))
            }
            _ => None,
        }
    }

    #[inline]
    pub fn to_hex_rgb(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    #[inline]
    pub fn alpha_f32(self) -> f32 {
        (self.a as f32) / 255.0
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| -> u8 {
            ((a as f32) + ((b as f32) - (a as f32)) * u)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }

    pub fn to_tsp_color_bytes(self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        msg.set_varint(1, 1);
        msg.set_f32(3, (self.r as f32) / 255.0);
        msg.set_f32(4, (self.g as f32) / 255.0);
        msg.set_f32(5, (self.b as f32) / 255.0);
        msg.set_f32(6, (self.a as f32) / 255.0);
        msg.encode()
    }

    pub fn from_tsp_color_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(bytes)?;
        let model = msg.get_varint(1).unwrap_or(1);
        let to_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
        let a = to_u8(msg.get_f32(6).unwrap_or(1.0));
        if model == 3 {
            let w = to_u8(msg.get_f32(11).unwrap_or(0.0));
            Ok(Self::rgba(w, w, w, a))
        } else if model == 2 {
            let c = msg.get_f32(7).unwrap_or(0.0).clamp(0.0, 1.0);
            let m = msg.get_f32(8).unwrap_or(0.0).clamp(0.0, 1.0);
            let y = msg.get_f32(9).unwrap_or(0.0).clamp(0.0, 1.0);
            let k = msg.get_f32(10).unwrap_or(0.0).clamp(0.0, 1.0);
            let r = to_u8((1.0 - c) * (1.0 - k));
            let g = to_u8((1.0 - m) * (1.0 - k));
            let b = to_u8((1.0 - y) * (1.0 - k));
            Ok(Self::rgba(r, g, b, a))
        } else {
            let rf = msg.get_f32(3).unwrap_or(0.0).clamp(0.0, 1.0);
            let gf = msg.get_f32(4).unwrap_or(0.0).clamp(0.0, 1.0);
            let bf = msg.get_f32(5).unwrap_or(0.0).clamp(0.0, 1.0);
            let (sr, sg, sb) = if msg.get_varint(12) == Some(2) {
                pgx2_contracts::display_p3_to_srgb(rf, gf, bf)
            } else {
                (rf, gf, bf)
            };
            Ok(Self::rgba(to_u8(sr), to_u8(sg), to_u8(sb), a))
        }
    }
}

/// All 16 standard PDF / CoreGraphics Porter-Duff and blend modes for drawable compositing.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExtendedBlendMode {
    #[default]
    Normal = 0,
    Multiply = 1,
    Screen = 2,
    Overlay = 3,
    Darken = 4,
    Lighten = 5,
    ColorDodge = 6,
    ColorBurn = 7,
    HardLight = 8,
    SoftLight = 9,
    Difference = 10,
    Exclusion = 11,
    Hue = 12,
    Saturation = 13,
    Color = 14,
    Luminosity = 15,
}

impl ExtendedBlendMode {
    /// Complete ordered list of all 16 PDF / CoreGraphics blend modes.
    pub const ALL_16: [Self; 16] = [
        Self::Normal,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::HardLight,
        Self::SoftLight,
        Self::Difference,
        Self::Exclusion,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    /// Maps a CoreGraphics / `TSD` blend mode integer to [`ExtendedBlendMode`].
    pub const fn from_tsd_u64(v: u64) -> Self {
        match v {
            1 => Self::Multiply,
            2 => Self::Screen,
            3 => Self::Overlay,
            4 => Self::Darken,
            5 => Self::Lighten,
            6 => Self::ColorDodge,
            7 => Self::ColorBurn,
            8 => Self::SoftLight,
            9 => Self::HardLight,
            10 => Self::Difference,
            11 => Self::Exclusion,
            12 => Self::Hue,
            13 => Self::Saturation,
            14 => Self::Color,
            15 => Self::Luminosity,
            _ => Self::Normal,
        }
    }

    /// Returns the PDF `/BM` name for this blend mode (ISO 32000-1 Table 136).
    pub const fn pdf_name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
            Self::Darken => "Darken",
            Self::Lighten => "Lighten",
            Self::ColorDodge => "ColorDodge",
            Self::ColorBurn => "ColorBurn",
            Self::HardLight => "HardLight",
            Self::SoftLight => "SoftLight",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
        }
    }

    /// Returns the CSS/SVG `mix-blend-mode` attribute value.
    pub const fn svg_mix_blend_mode(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::ColorDodge => "color-dodge",
            Self::ColorBurn => "color-burn",
            Self::HardLight => "hard-light",
            Self::SoftLight => "soft-light",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
        }
    }

    /// Composites straight RGBA8 `src` over `dst` using ISO 32000-1 §11.3.5 blend equations.
    pub fn blend_rgba8_pixel(self, dst: [u8; 4], src: [u8; 4]) -> [u8; 4] {
        let sa = (src[3] as f32) / 255.0;
        if sa <= 0.0 {
            return dst;
        }
        let da = (dst[3] as f32) / 255.0;
        let sr = (src[0] as f32) / 255.0;
        let sg = (src[1] as f32) / 255.0;
        let sb = (src[2] as f32) / 255.0;
        if da <= 0.0 {
            return src;
        }
        let dr = (dst[0] as f32) / 255.0;
        let dg = (dst[1] as f32) / 255.0;
        let db = (dst[2] as f32) / 255.0;

        let (br, bg, bb) = match self {
            Self::Normal => (sr, sg, sb),
            Self::Multiply => (dr * sr, dg * sg, db * sb),
            Self::Screen => (dr + sr - dr * sr, dg + sg - dg * sg, db + sb - db * sb),
            Self::Overlay => (
                blend_hard_light_ch(sr, dr),
                blend_hard_light_ch(sg, dg),
                blend_hard_light_ch(sb, db),
            ),
            Self::Darken => (dr.min(sr), dg.min(sg), db.min(sb)),
            Self::Lighten => (dr.max(sr), dg.max(sg), db.max(sb)),
            Self::ColorDodge => (
                blend_color_dodge_ch(dr, sr),
                blend_color_dodge_ch(dg, sg),
                blend_color_dodge_ch(db, sb),
            ),
            Self::ColorBurn => (
                blend_color_burn_ch(dr, sr),
                blend_color_burn_ch(dg, sg),
                blend_color_burn_ch(db, sb),
            ),
            Self::HardLight => (
                blend_hard_light_ch(dr, sr),
                blend_hard_light_ch(dg, sg),
                blend_hard_light_ch(db, sb),
            ),
            Self::SoftLight => (
                blend_soft_light_ch(dr, sr),
                blend_soft_light_ch(dg, sg),
                blend_soft_light_ch(db, sb),
            ),
            Self::Difference => ((dr - sr).abs(), (dg - sg).abs(), (db - sb).abs()),
            Self::Exclusion => (
                dr + sr - 2.0 * dr * sr,
                dg + sg - 2.0 * dg * sg,
                db + sb - 2.0 * db * sb,
            ),
            Self::Hue => {
                let c = blend_set_sat([sr, sg, sb], blend_sat([dr, dg, db]));
                let out = blend_set_lum(c, blend_lum([dr, dg, db]));
                (out[0], out[1], out[2])
            }
            Self::Saturation => {
                let c = blend_set_sat([dr, dg, db], blend_sat([sr, sg, sb]));
                let out = blend_set_lum(c, blend_lum([dr, dg, db]));
                (out[0], out[1], out[2])
            }
            Self::Color => {
                let out = blend_set_lum([sr, sg, sb], blend_lum([dr, dg, db]));
                (out[0], out[1], out[2])
            }
            Self::Luminosity => {
                let out = blend_set_lum([dr, dg, db], blend_lum([sr, sg, sb]));
                (out[0], out[1], out[2])
            }
        };

        let out_a = sa + da * (1.0 - sa);
        if out_a <= 1.0e-6 {
            return [0, 0, 0, 0];
        }
        let comp = |d: f32, s: f32, b: f32| -> u8 {
            let num = (1.0 - sa) * da * d + (1.0 - da) * sa * s + sa * da * b;
            ((num / out_a).clamp(0.0, 1.0) * 255.0).round() as u8
        };
        [
            comp(dr, sr, br),
            comp(dg, sg, bg),
            comp(db, sb, bb),
            (out_a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }
}

#[inline]
fn blend_color_dodge_ch(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        0.0
    } else if s >= 1.0 {
        1.0
    } else {
        (b / (1.0 - s)).min(1.0)
    }
}

#[inline]
fn blend_color_burn_ch(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        1.0
    } else if s <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - b) / s).min(1.0)
    }
}

#[inline]
fn blend_hard_light_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b * (2.0 * s)
    } else {
        let s2 = 2.0 * s - 1.0;
        b + s2 - b * s2
    }
}

#[inline]
fn blend_soft_light_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b - (1.0 - 2.0 * s) * b * (1.0 - b)
    } else {
        let d = if b <= 0.25 {
            ((16.0 * b - 12.0) * b + 4.0) * b
        } else {
            b.sqrt()
        };
        b + (2.0 * s - 1.0) * (d - b)
    }
}

#[inline]
fn blend_lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

#[inline]
fn blend_sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn blend_clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = blend_lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 && (l - n) > 1.0e-6 {
        for ch in &mut c {
            *ch = l + ((*ch - l) * l) / (l - n);
        }
    }
    if x > 1.0 && (x - l) > 1.0e-6 {
        for ch in &mut c {
            *ch = l + ((*ch - l) * (1.0 - l)) / (x - l);
        }
    }
    [
        c[0].clamp(0.0, 1.0),
        c[1].clamp(0.0, 1.0),
        c[2].clamp(0.0, 1.0),
    ]
}

fn blend_set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - blend_lum(c);
    blend_clip_color([c[0] + d, c[1] + d, c[2] + d])
}

fn blend_set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut idx = [0usize, 1usize, 2usize];
    if c[idx[0]] > c[idx[1]] {
        idx.swap(0, 1);
    }
    if c[idx[1]] > c[idx[2]] {
        idx.swap(1, 2);
    }
    if c[idx[0]] > c[idx[1]] {
        idx.swap(0, 1);
    }
    let mut out = [0.0f32; 3];
    let min_v = c[idx[0]];
    let mid_v = c[idx[1]];
    let max_v = c[idx[2]];
    if max_v > min_v {
        out[idx[1]] = ((mid_v - min_v) * s) / (max_v - min_v);
        out[idx[2]] = s;
    }
    out
}

/// Extended metadata decoded from a native `TSD.ImageFillArchive`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ImageFillExtra {
    pub data_id: Option<u64>,
    pub fill_size_pt: Option<(f32, f32)>,
    pub reference_color: Option<ColorRgba8>,
}

/// Exact normalized start/end coordinates preserved from `TSD.TransformGradientArchive`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformGradientGeometry {
    pub start_norm: PointF32,
    pub end_norm: PointF32,
    pub base_size: (f32, f32),
    pub is_radial: bool,
}

/// Auxiliary wire metadata decoded alongside a [`DrawableFill`].
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FillDecodeExtra {
    pub image_fill: Option<ImageFillExtra>,
    pub transform_gradient: Option<TransformGradientGeometry>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    pub fraction: f32,
    pub color: ColorRgba8,
    pub inflection: f32,
}

impl GradientStop {
    #[inline]
    pub fn new(fraction: f32, color: ColorRgba8) -> Self {
        Self {
            fraction: fraction.clamp(0.0, 1.0),
            color,
            inflection: 0.5,
        }
    }

    #[inline]
    pub fn with_inflection(mut self, inflection: f32) -> Self {
        self.inflection = inflection.clamp(0.05, 0.95);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageFillTechnique {
    OriginalSize = 0,
    Stretch = 1,
    Tile = 2,
    #[default]
    ScaleToFill = 3,
    ScaleToFit = 4,
}

impl ImageFillTechnique {
    pub fn from_u64(v: u64) -> Self {
        match v {
            0 => Self::OriginalSize,
            1 => Self::Stretch,
            2 => Self::Tile,
            4 => Self::ScaleToFit,
            _ => Self::ScaleToFill,
        }
    }

    pub const fn svg_preserve_aspect_ratio(self) -> &'static str {
        match self {
            Self::Stretch => "none",
            Self::ScaleToFit | Self::OriginalSize => "xMidYMid meet",
            Self::ScaleToFill | Self::Tile => "xMidYMid slice",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawableFill {
    None,
    Solid(ColorRgba8),
    LinearGradient {
        angle_deg: f32,
        stops: Vec<GradientStop>,
        opacity: f32,
    },
    RadialGradient {
        center_norm: PointF32,
        focal_norm: PointF32,
        radius_scale: f32,
        stops: Vec<GradientStop>,
        opacity: f32,
    },
    ImageFill {
        asset_name: String,
        technique: ImageFillTechnique,
        tint: Option<ColorRgba8>,
        scale: f32,
    },
}

impl Default for DrawableFill {
    fn default() -> Self {
        Self::Solid(ColorRgba8::PAGES_SKY_LIGHT)
    }
}

impl DrawableFill {
    pub fn two_stop_linear(angle_deg: f32, c0: ColorRgba8, c1: ColorRgba8) -> Self {
        Self::LinearGradient {
            angle_deg,
            stops: vec![GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)],
            opacity: 1.0,
        }
    }

    pub fn two_stop_radial(c_inner: ColorRgba8, c_outer: ColorRgba8) -> Self {
        Self::RadialGradient {
            center_norm: PointF32::new(0.5, 0.5),
            focal_norm: PointF32::new(0.38, 0.35),
            radius_scale: 0.65,
            stops: vec![
                GradientStop::new(0.0, c_inner),
                GradientStop::new(1.0, c_outer),
            ],
            opacity: 1.0,
        }
    }

    pub fn primary_solid_fallback(&self) -> Option<ColorRgba8> {
        match self {
            Self::None => None,
            Self::Solid(c) => Some(*c),
            Self::LinearGradient { stops, .. } | Self::RadialGradient { stops, .. } => {
                if stops.is_empty() {
                    Some(ColorRgba8::PAGES_SKY_LIGHT)
                } else if stops.len() == 1 {
                    Some(stops[0].color)
                } else {
                    Some(stops[0].color.lerp(stops[stops.len() - 1].color, 0.5))
                }
            }
            Self::ImageFill { tint, .. } => tint.or(Some(ColorRgba8::rgb(241, 245, 249))),
        }
    }

    pub fn encode_tsd_fill_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        match self {
            Self::None => {}
            Self::Solid(c) => {
                msg.set_bytes(1, c.to_tsp_color_bytes());
            }
            Self::LinearGradient {
                angle_deg,
                stops,
                opacity,
            } => {
                let mut grad = RawMessage::default();
                grad.set_varint(1, 0);
                let mut stop_blobs = Vec::with_capacity(stops.len());
                for st in stops {
                    let mut sm = RawMessage::default();
                    sm.set_bytes(1, st.color.to_tsp_color_bytes());
                    sm.set_f32(2, st.fraction);
                    sm.set_f32(3, st.inflection);
                    stop_blobs.push(sm.encode());
                }
                grad.replace_repeated_bytes(2, stop_blobs);
                grad.set_f32(3, *opacity);
                grad.set_f32(5, *angle_deg);
                msg.set_bytes(2, grad.encode());
            }
            Self::RadialGradient {
                center_norm,
                focal_norm,
                radius_scale,
                stops,
                opacity,
            } => {
                let mut grad = RawMessage::default();
                grad.set_varint(1, 1);
                let mut stop_blobs = Vec::with_capacity(stops.len());
                for st in stops {
                    let mut sm = RawMessage::default();
                    sm.set_bytes(1, st.color.to_tsp_color_bytes());
                    sm.set_f32(2, st.fraction);
                    sm.set_f32(3, st.inflection);
                    stop_blobs.push(sm.encode());
                }
                grad.replace_repeated_bytes(2, stop_blobs);
                grad.set_f32(3, *opacity);
                grad.set_f32(6, center_norm.x);
                grad.set_f32(7, center_norm.y);
                grad.set_f32(8, focal_norm.x);
                grad.set_f32(9, focal_norm.y);
                grad.set_f32(10, *radius_scale);
                msg.set_bytes(2, grad.encode());
            }
            Self::ImageFill {
                asset_name,
                technique,
                tint,
                scale,
            } => {
                let mut im = RawMessage::default();
                im.set_varint(1, *technique as u64);
                if let Some(t) = tint {
                    im.set_bytes(2, t.to_tsp_color_bytes());
                }
                im.set_f32(4, *scale);
                im.set_str(6, asset_name);
                msg.set_bytes(3, im.encode());
            }
        }
        msg.encode()
    }

    /// Parses an unresolved `data_id` placeholder written by native `TSD.ImageFillArchive` decoding.
    #[doc(hidden)]
    pub fn parse_image_data_id(asset_name: &str) -> Option<u64> {
        asset_name
            .strip_prefix("__pgx2_data_id:")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&id| id > 0)
    }

    pub fn decode_tsd_fill_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        Ok(Self::decode_tsd_fill_with_extra(bytes)?.0)
    }

    /// Decodes a `TSD.FillArchive` message along with native image-fill and transform-gradient metadata.
    #[doc(hidden)]
    pub fn decode_tsd_fill_with_extra(bytes: &[u8]) -> Result<(Self, FillDecodeExtra), WireError> {
        let mut extra = FillDecodeExtra::default();
        if bytes.is_empty() {
            return Ok((Self::None, extra));
        }
        let msg = RawMessage::decode(bytes)?;
        if let Some(cb) = msg.get_bytes(1) {
            return Ok((Self::Solid(ColorRgba8::from_tsp_color_bytes(cb)?), extra));
        }
        if let Some(gb) = msg.get_bytes(2) {
            let gm = RawMessage::decode(gb)?;
            let kind = gm.get_varint(1).unwrap_or(0);
            let opacity = gm.get_f32(3).unwrap_or(1.0).clamp(0.0, 1.0);
            let mut stops = Vec::new();
            for sb in gm.get_all_bytes(2) {
                let sm = RawMessage::decode(sb)?;
                let color = sm
                    .get_bytes(1)
                    .map(ColorRgba8::from_tsp_color_bytes)
                    .transpose()?
                    .unwrap_or(ColorRgba8::PAGES_BLUE);
                let fraction = sm.get_f32(2).unwrap_or(0.0).clamp(0.0, 1.0);
                let inflection = sm.get_f32(3).unwrap_or(0.5).clamp(0.05, 0.95);
                stops.push(GradientStop {
                    fraction,
                    color,
                    inflection,
                });
            }
            stops.sort_by(|a, b| a.fraction.total_cmp(&b.fraction));
            let transform_grad = gm.get_bytes(6).and_then(|tb| {
                let tm = RawMessage::decode(tb).ok()?;
                let sp = tm.get_bytes(1).and_then(|b| RawMessage::decode(b).ok())?;
                let ep = tm.get_bytes(2).and_then(|b| RawMessage::decode(b).ok())?;
                let sx = sp.get_f32(1)?;
                let sy = sp.get_f32(2)?;
                let ex = ep.get_f32(1)?;
                let ey = ep.get_f32(2)?;
                let (bw, bh) = tm
                    .get_bytes(3)
                    .and_then(|b| RawMessage::decode(b).ok())
                    .and_then(|sz| Some((sz.get_f32(1)?, sz.get_f32(2)?)))
                    .filter(|&(w, h)| w.is_finite() && h.is_finite() && w > 0.5 && h > 0.5)
                    .unwrap_or((100.0, 100.0));
                if sx.is_finite() && sy.is_finite() && ex.is_finite() && ey.is_finite() {
                    Some((sx, sy, ex, ey, bw, bh))
                } else {
                    None
                }
            });
            if let Some((sx, sy, ex, ey, bw, bh)) = transform_grad {
                extra.transform_gradient = Some(TransformGradientGeometry {
                    start_norm: PointF32::new(sx / bw, sy / bh),
                    end_norm: PointF32::new(ex / bw, ey / bh),
                    base_size: (bw, bh),
                    is_radial: kind == 1,
                });
            }
            if kind == 1 {
                if let Some((sx, sy, ex, ey, bw, bh)) = transform_grad {
                    let center =
                        PointF32::new((sx / bw).clamp(0.0, 1.0), (sy / bh).clamp(0.0, 1.0));
                    let radius_scale = ((ex - sx).hypot(ey - sy) / bw.hypot(bh)).clamp(0.05, 2.0);
                    return Ok((
                        Self::RadialGradient {
                            center_norm: center,
                            focal_norm: center,
                            radius_scale,
                            stops,
                            opacity,
                        },
                        extra,
                    ));
                }
                let is_native_tsd = gm.get_bytes(5).is_some() || gm.get_varint(4).is_some();
                return Ok((
                    Self::RadialGradient {
                        center_norm: PointF32::new(
                            gm.get_f32(6).unwrap_or(0.5),
                            gm.get_f32(7).unwrap_or(0.5),
                        ),
                        focal_norm: PointF32::new(
                            gm.get_f32(8)
                                .unwrap_or(if is_native_tsd { 0.5 } else { 0.4 }),
                            gm.get_f32(9)
                                .unwrap_or(if is_native_tsd { 0.5 } else { 0.4 }),
                        ),
                        radius_scale: gm
                            .get_f32(10)
                            .unwrap_or(if is_native_tsd { 0.50 } else { 0.65 })
                            .max(0.05),
                        stops,
                        opacity,
                    },
                    extra,
                ));
            }
            let angle_deg = gm
                .get_f32(5)
                .or_else(|| {
                    gm.get_bytes(5)
                        .and_then(|b| RawMessage::decode(b).ok())
                        .and_then(|am| am.get_f32(2))
                        .map(|rad| -rad.to_degrees())
                })
                .or_else(|| {
                    transform_grad
                        .map(|(sx, sy, ex, ey, _, _)| (ey - sy).atan2(ex - sx).to_degrees())
                })
                .unwrap_or(90.0);
            return Ok((
                Self::LinearGradient {
                    angle_deg,
                    stops,
                    opacity,
                },
                extra,
            ));
        }
        if let Some(ib) = msg.get_bytes(3) {
            let im = RawMessage::decode(ib)?;
            let is_synthetic =
                im.get_varint(1).is_some() || im.get_f32(4).is_some() || im.get_bytes(2).is_some();
            if is_synthetic {
                let technique = ImageFillTechnique::from_u64(im.get_varint(1).unwrap_or(3));
                let tint = im
                    .get_bytes(2)
                    .map(ColorRgba8::from_tsp_color_bytes)
                    .transpose()?;
                let scale = im.get_f32(4).unwrap_or(1.0).max(0.05);
                let asset_name = im.get_str(6).ok().flatten().unwrap_or("").to_string();
                return Ok((
                    Self::ImageFill {
                        asset_name,
                        technique,
                        tint,
                        scale,
                    },
                    extra,
                ));
            }
            let read_data_ref = |field_no: u32| -> Option<u64> {
                let rb = im.get_bytes(field_no)?;
                let dm = RawMessage::decode(rb).ok()?;
                dm.get_varint(1).filter(|&id| id > 0)
            };
            let f6_str_name = im
                .get_str(6)
                .ok()
                .flatten()
                .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()));
            let data_id = if f6_str_name.is_some() {
                read_data_ref(1)
            } else {
                read_data_ref(6).or_else(|| read_data_ref(1))
            };
            let technique = ImageFillTechnique::from_u64(im.get_varint(2).unwrap_or(0));
            let tint = im
                .get_bytes(3)
                .map(ColorRgba8::from_tsp_color_bytes)
                .transpose()?;
            let fill_size_pt = im
                .get_bytes(4)
                .and_then(|sb| RawMessage::decode(sb).ok())
                .and_then(|sm| {
                    let w = sm.get_f32(1)?;
                    let h = sm.get_f32(2)?;
                    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
                });
            let reference_color = im
                .get_bytes(9)
                .map(ColorRgba8::from_tsp_color_bytes)
                .transpose()?;
            let asset_name = if let Some(s) = f6_str_name {
                s.to_string()
            } else if let Some(did) = data_id {
                format!("__pgx2_data_id:{}", did)
            } else {
                String::new()
            };
            extra.image_fill = Some(ImageFillExtra {
                data_id,
                fill_size_pt,
                reference_color,
            });
            return Ok((
                Self::ImageFill {
                    asset_name,
                    technique,
                    tint,
                    scale: 1.0,
                },
                extra,
            ));
        }
        Ok((Self::None, extra))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineCap {
    #[default]
    Butt = 0,
    Round = 1,
    Square = 2,
}

impl LineCap {
    pub fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::Round,
            2 => Self::Square,
            _ => Self::Butt,
        }
    }

    pub const fn svg_attr(self) -> &'static str {
        match self {
            Self::Butt => "butt",
            Self::Round => "round",
            Self::Square => "square",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineJoin {
    #[default]
    Miter = 0,
    Round = 1,
    Bevel = 2,
}

impl LineJoin {
    pub fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::Round,
            2 => Self::Bevel,
            _ => Self::Miter,
        }
    }

    pub const fn svg_attr(self) -> &'static str {
        match self {
            Self::Miter => "miter",
            Self::Round => "round",
            Self::Bevel => "bevel",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum DashPattern {
    #[default]
    Solid,
    Dashed,
    Dotted,
    DashDot,
    DashDotDot,
    Custom(Vec<f32>),
}

impl DashPattern {
    pub fn resolve_segments_pt(&self, stroke_width_pt: f32) -> Vec<f32> {
        let w = stroke_width_pt.max(0.75);
        match self {
            Self::Solid => Vec::new(),
            Self::Dashed => vec![4.0 * w, 2.5 * w],
            Self::Dotted => vec![w, 2.0 * w],
            Self::DashDot => vec![4.5 * w, 2.0 * w, w, 2.0 * w],
            Self::DashDotDot => vec![4.5 * w, 2.0 * w, w, 1.8 * w, w, 2.0 * w],
            Self::Custom(v) => v
                .iter()
                .copied()
                .map(|s| {
                    if s.is_finite() && s >= 0.0 {
                        s * w
                    } else {
                        0.0
                    }
                })
                .collect(),
        }
    }

    pub fn to_svg_dasharray(&self, stroke_width_pt: f32) -> Option<String> {
        let segs = self.resolve_segments_pt(stroke_width_pt);
        if segs.is_empty() {
            return None;
        }
        let mut s = String::new();
        for (i, &val) in segs.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            if val > 0.0 && val < 0.01 {
                let _ = write!(s, "{:.3}", val);
            } else {
                let _ = write!(s, "{:.2}", val);
            }
        }
        Some(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArrowheadKind {
    #[default]
    None = 0,
    SimpleOpen = 1,
    FilledTriangle = 2,
    StealthBarb = 3,
    Diamond = 4,
    Circle = 5,
    Square = 6,
    BarStop = 7,
}

impl ArrowheadKind {
    pub fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::SimpleOpen,
            2 => Self::FilledTriangle,
            3 => Self::StealthBarb,
            4 => Self::Diamond,
            5 => Self::Circle,
            6 => Self::Square,
            7 => Self::BarStop,
            _ => Self::None,
        }
    }

    pub fn build_oriented_geometry(
        self,
        tip: PointF32,
        dir_into_tip: PointF32,
        stroke_width_pt: f32,
        scale: f32,
    ) -> Option<(BezierPath, bool, f32)> {
        if self == Self::None {
            return None;
        }
        let fwd = {
            let n = dir_into_tip.normalized();
            if n.length_sq() > 0.1 {
                n
            } else {
                PointF32::new(1.0, 0.0)
            }
        };
        let side = fwd.perp_ccw();
        let unit = (stroke_width_pt.max(1.0) * 3.6 + 3.5) * scale.max(0.4);

        match self {
            Self::None => None,
            Self::SimpleOpen => {
                let back = tip.sub(fwd.scale(unit));
                let wing = side.scale(0.56 * unit);
                let mut p = BezierPath::with_capacity(3);
                p.move_to_pt(back.add(wing))
                    .line_to_pt(tip)
                    .line_to_pt(back.sub(wing));
                Some((p, false, 0.0))
            }
            Self::FilledTriangle => {
                let back = tip.sub(fwd.scale(unit));
                let wing = side.scale(0.54 * unit);
                let mut p = BezierPath::with_capacity(4);
                p.move_to_pt(tip)
                    .line_to_pt(back.add(wing))
                    .line_to_pt(back.sub(wing))
                    .close();
                Some((p, true, 0.85 * unit))
            }
            Self::StealthBarb => {
                let back = tip.sub(fwd.scale(1.12 * unit));
                let notch = tip.sub(fwd.scale(0.76 * unit));
                let wing = side.scale(0.55 * unit);
                let mut p = BezierPath::with_capacity(5);
                p.move_to_pt(tip)
                    .line_to_pt(back.add(wing))
                    .line_to_pt(notch)
                    .line_to_pt(back.sub(wing))
                    .close();
                Some((p, true, 0.72 * unit))
            }
            Self::Diamond => {
                let mid = tip.sub(fwd.scale(0.6 * unit));
                let tail = tip.sub(fwd.scale(1.2 * unit));
                let wing = side.scale(0.48 * unit);
                let mut p = BezierPath::with_capacity(5);
                p.move_to_pt(tip)
                    .line_to_pt(mid.add(wing))
                    .line_to_pt(tail)
                    .line_to_pt(mid.sub(wing))
                    .close();
                Some((p, true, 1.05 * unit))
            }
            Self::Circle => {
                let rad = 0.44 * unit;
                let center = tip.sub(fwd.scale(rad));
                Some((BezierPath::circle(center, rad), true, 1.8 * rad))
            }
            Self::Square => {
                let half = 0.42 * unit;
                let c = tip.sub(fwd.scale(half));
                let f_h = fwd.scale(half);
                let s_h = side.scale(half);
                let mut p = BezierPath::with_capacity(5);
                p.move_to_pt(c.add(f_h).add(s_h))
                    .line_to_pt(c.sub(f_h).add(s_h))
                    .line_to_pt(c.sub(f_h).sub(s_h))
                    .line_to_pt(c.add(f_h).sub(s_h))
                    .close();
                Some((p, true, 1.8 * half))
            }
            Self::BarStop => {
                let wing = side.scale(0.6 * unit);
                let mut p = BezierPath::with_capacity(2);
                p.move_to_pt(tip.add(wing)).line_to_pt(tip.sub(wing));
                Some((p, false, 0.0))
            }
        }
    }
}

/// Decoded native `TSD.LineEndArchive` preserving vector path, anchor `end_point`, and fill flag.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct NativeLineEndSpec {
    pub kind: ArrowheadKind,
    pub path: Option<BezierPath>,
    pub end_point: PointF32,
    pub is_filled: bool,
    pub line_join: LineJoin,
    pub scale: f32,
    pub identifier: String,
}

impl NativeLineEndSpec {
    /// Orients this line end at `tip` pointing along `dir_into_tip`, returning
    /// `(path, is_filled, shaft_trim_pt)`.
    pub fn build_oriented_geometry(
        &self,
        tip: PointF32,
        dir_into_tip: PointF32,
        stroke_width_pt: f32,
        arrow_scale: f32,
    ) -> Option<(BezierPath, bool, f32)> {
        if self.kind == ArrowheadKind::None && self.path.is_none() {
            return None;
        }
        let fwd = {
            let n = dir_into_tip.normalized();
            if n.length_sq() > 0.1 {
                n
            } else {
                PointF32::new(1.0, 0.0)
            }
        };
        let side = fwd.perp_cw();
        if let Some(ref raw_path) = self.path {
            if !raw_path.is_empty() {
                let bounds = raw_path.exact_bounds();
                if bounds.is_valid() {
                    let s = stroke_width_pt.max(1.0) * arrow_scale.max(0.25);
                    let tip_local = PointF32::new(
                        if self.end_point.x.is_finite() {
                            self.end_point.x
                        } else {
                            bounds.center().x
                        },
                        bounds.max_y,
                    );
                    let transformed = raw_path.map_points(|p| {
                        let lx = (p.x - tip_local.x) * s;
                        let ly = (p.y - tip_local.y) * s;
                        tip.add(side.scale(lx)).add(fwd.scale(ly))
                    });
                    let trim = ((tip_local.y - self.end_point.y).max(0.0)) * s;
                    return Some((transformed, self.is_filled, trim));
                }
            }
        }
        let (path, _, trim) =
            self.kind
                .build_oriented_geometry(tip, dir_into_tip, stroke_width_pt, arrow_scale)?;
        Some((path, self.is_filled, trim))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawableStroke {
    pub color: ColorRgba8,
    pub width_pt: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    pub dash: DashPattern,
    pub start_arrow: ArrowheadKind,
    pub end_arrow: ArrowheadKind,
    pub arrow_scale: f32,
}

impl Default for DrawableStroke {
    fn default() -> Self {
        Self {
            color: ColorRgba8::rgb(30, 58, 95),
            width_pt: 1.25,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash: DashPattern::Solid,
            start_arrow: ArrowheadKind::None,
            end_arrow: ArrowheadKind::None,
            arrow_scale: 1.0,
        }
    }
}

impl DrawableStroke {
    pub fn solid(color: ColorRgba8, width_pt: f32) -> Self {
        Self {
            color,
            width_pt: width_pt.max(0.0),
            ..Self::default()
        }
    }

    pub fn encode_tsd_stroke_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        msg.set_bytes(1, self.color.to_tsp_color_bytes());
        msg.set_f32(2, self.width_pt);
        msg.set_varint(3, self.cap as u64);
        msg.set_varint(4, self.join as u64);
        msg.set_f32(5, self.miter_limit);
        let segs = self.dash.resolve_segments_pt(1.0);
        if !segs.is_empty() {
            let mut dm = RawMessage::default();
            for (idx, &v) in segs.iter().enumerate() {
                dm.set_f32((idx as u32) + 1, v);
            }
            msg.set_bytes(6, dm.encode());
        }
        if self.start_arrow != ArrowheadKind::None {
            msg.set_varint(10, self.start_arrow as u64);
        }
        if self.end_arrow != ArrowheadKind::None {
            msg.set_varint(11, self.end_arrow as u64);
        }
        if (self.arrow_scale - 1.0).abs() > 1.0e-3 {
            msg.set_f32(12, self.arrow_scale);
        }
        msg.encode()
    }

    pub fn decode_tsd_stroke_bytes(bytes: &[u8]) -> Result<Option<Self>, WireError> {
        Ok(Self::decode_tsd_stroke_with_phase(bytes)?.map(|(st, _)| st))
    }

    /// Decodes a `TSD.StrokeArchive` message along with its `StrokePatternArchive.phase` (`f2`) in points.
    #[doc(hidden)]
    pub fn decode_tsd_stroke_with_phase(bytes: &[u8]) -> Result<Option<(Self, f32)>, WireError> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let msg = RawMessage::decode(bytes)?;
        let width_pt = msg.get_f32(2).unwrap_or(1.0);
        if !width_pt.is_finite() || width_pt <= 0.0 {
            return Ok(None);
        }
        let color = msg
            .get_bytes(1)
            .map(ColorRgba8::from_tsp_color_bytes)
            .transpose()?
            .unwrap_or(ColorRgba8::SLATE_900);
        let cap = LineCap::from_u64(msg.get_varint(3).unwrap_or(0));
        let join = LineJoin::from_u64(msg.get_varint(4).unwrap_or(0));
        let miter_limit = msg.get_f32(5).unwrap_or(4.0).max(1.0);
        let mut phase_pt = 0.0f32;
        let dash = if let Some(db) = msg.get_bytes(6) {
            let dm = RawMessage::decode(db)?;
            if let Some(ph) = dm.get_f32(2) {
                if ph.is_finite() {
                    phase_pt = ph;
                }
            }
            let mut pattern_f4: Vec<f32> = Vec::new();
            for f in &dm.fields {
                if f.field_number == 4 {
                    match &f.value {
                        pgx2_wire::FieldValue::Fixed32(b) => {
                            let v = f32::from_le_bytes(*b);
                            if v.is_finite() && v >= 0.0 {
                                pattern_f4.push(v);
                            }
                        }
                        pgx2_wire::FieldValue::LengthDelimited(packed) => {
                            for ch in packed.as_chunks::<4>().0 {
                                let v = f32::from_le_bytes(*ch);
                                if v.is_finite() && v >= 0.0 {
                                    pattern_f4.push(v);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(pat_kind) = dm.get_varint(1) {
                let count = dm.get_varint(3).unwrap_or(pattern_f4.len() as u64) as usize;
                let mut dashes = pattern_f4;
                if count > 0 && dashes.len() > count {
                    dashes.truncate(count);
                }
                match pat_kind {
                    0 => {
                        if dashes.is_empty() || !dashes.iter().any(|&d| d > 0.0) {
                            return Ok(None);
                        }
                        let norm = width_pt.max(0.75);
                        let scaled = dashes.into_iter().map(|d| d / norm).collect();
                        DashPattern::Custom(scaled)
                    }
                    1 => DashPattern::Solid,
                    2 => return Ok(None),
                    _ => DashPattern::Solid,
                }
            } else {
                phase_pt = 0.0;
                let mut custom = Vec::new();
                for idx in 1..=8 {
                    if let Some(v) = dm.get_f32(idx) {
                        if v.is_finite() && v >= 0.0 {
                            custom.push(v);
                        }
                    }
                }
                if custom.is_empty() || !custom.iter().any(|&d| d > 0.0) {
                    DashPattern::Solid
                } else {
                    DashPattern::Custom(custom)
                }
            }
        } else {
            DashPattern::Solid
        };
        let start_arrow = ArrowheadKind::from_u64(msg.get_varint(10).unwrap_or(0));
        let end_arrow = ArrowheadKind::from_u64(msg.get_varint(11).unwrap_or(0));
        let arrow_scale = msg.get_f32(12).unwrap_or(1.0).max(0.25);

        Ok(Some((
            Self {
                color,
                width_pt,
                cap,
                join,
                miter_limit,
                dash,
                start_arrow,
                end_arrow,
                arrow_scale,
            },
            phase_pt,
        )))
    }
}

/// Shadow category decoded from `TSD.ShadowArchive.type` (`f7`).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShadowKind {
    #[default]
    Drop = 0,
    Contact = 1,
    Curved = 2,
}

impl ShadowKind {
    /// Decodes a `TSD.ShadowType` wire varint.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::Contact,
            2 => Self::Curved,
            _ => Self::Drop,
        }
    }
}

/// Extended shadow parameters from `TSD.ShadowArchive` (`f7`, `f9`, `f10`).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowDetails {
    pub kind: ShadowKind,
    pub contact_height: f32,
    pub contact_offset: f32,
    pub contact_perspective: f32,
    pub curve: f32,
}

impl Default for ShadowDetails {
    fn default() -> Self {
        Self {
            kind: ShadowKind::Drop,
            contact_height: 0.2,
            contact_offset: 0.0,
            contact_perspective: 0.0,
            curve: 0.6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropShadowSpec {
    pub color: ColorRgba8,
    pub angle_deg: f32,
    pub offset_pt: f32,
    pub blur_radius_pt: f32,
    pub opacity: f32,
}

impl Default for DropShadowSpec {
    fn default() -> Self {
        Self {
            color: ColorRgba8::rgba(15, 23, 42, 64),
            angle_deg: 315.0,
            offset_pt: 4.0,
            blur_radius_pt: 6.0,
            opacity: 0.22,
        }
    }
}

impl DropShadowSpec {
    #[inline]
    pub fn dx_dy_pt(&self) -> (f32, f32) {
        let rad = self.angle_deg.to_radians();
        let (s, c) = rad.sin_cos();
        (c * self.offset_pt, -s * self.offset_pt)
    }

    pub fn encode_tsd_shadow_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        msg.set_bytes(1, self.color.to_tsp_color_bytes());
        msg.set_f32(2, self.angle_deg);
        msg.set_f32(3, self.offset_pt);
        msg.set_varint(4, self.blur_radius_pt.round().max(0.0) as u64);
        msg.set_f32(5, self.opacity);
        msg.set_bool(6, true);
        msg.encode()
    }

    pub fn decode_tsd_shadow_bytes(bytes: &[u8]) -> Result<Option<Self>, WireError> {
        Ok(Self::decode_tsd_shadow_with_details(bytes)?.map(|(s, _)| s))
    }

    /// Decodes a `TSD.ShadowArchive` message along with [`ShadowDetails`] (`f7`, `f9`, `f10`).
    ///
    /// Per `TSD.ShadowArchive`, `is_enabled` (`f6`) defaults to `true` when omitted.
    #[doc(hidden)]
    pub fn decode_tsd_shadow_with_details(
        bytes: &[u8],
    ) -> Result<Option<(Self, ShadowDetails)>, WireError> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let msg = RawMessage::decode(bytes)?;
        if !msg.get_bool(6).unwrap_or(true) {
            return Ok(None);
        }
        let color = msg
            .get_bytes(1)
            .map(ColorRgba8::from_tsp_color_bytes)
            .transpose()?
            .unwrap_or(ColorRgba8::rgba(15, 23, 42, 64));
        let raw_angle = msg.get_f32(2).unwrap_or(315.0);
        let angle_deg = if msg.get_varint(7).is_some() {
            -raw_angle
        } else {
            raw_angle
        };
        let mut details = ShadowDetails {
            kind: msg
                .get_varint(7)
                .map(ShadowKind::from_u64)
                .unwrap_or(ShadowKind::Drop),
            ..ShadowDetails::default()
        };
        if let Some(cb) = msg.get_bytes(9) {
            if let Ok(cm) = RawMessage::decode(cb) {
                details.kind = ShadowKind::Contact;
                if let Some(h) = cm.get_f32(2).filter(|v| v.is_finite() && *v >= 0.0) {
                    details.contact_height = h;
                }
                if let Some(off) = cm.get_f32(4).filter(|v| v.is_finite()) {
                    details.contact_offset = off;
                }
                if let Some(persp) = cm.get_f32(5).filter(|v| v.is_finite()) {
                    details.contact_perspective = persp.clamp(0.0, 1.0);
                }
            }
        }
        if let Some(cvb) = msg.get_bytes(10) {
            if let Ok(cvm) = RawMessage::decode(cvb) {
                details.kind = ShadowKind::Curved;
                if let Some(cv) = cvm.get_f32(1).filter(|v| v.is_finite()) {
                    details.curve = cv.clamp(-1.0, 1.0);
                }
            }
        }
        let spec = Self {
            color,
            angle_deg,
            offset_pt: msg.get_f32(3).unwrap_or(4.0).max(0.0),
            blur_radius_pt: (msg.get_varint(4).unwrap_or(6) as f32).max(0.0),
            opacity: msg.get_f32(5).unwrap_or(0.22).clamp(0.0, 1.0),
        };
        Ok(Some((spec, details)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReflectionSpec {
    pub opacity: f32,
    pub fade_height_ratio: f32,
    pub gap_pt: f32,
}

impl Default for ReflectionSpec {
    fn default() -> Self {
        Self {
            opacity: 0.28,
            fade_height_ratio: 0.42,
            gap_pt: 2.0,
        }
    }
}

impl ReflectionSpec {
    /// Decodes a `TSD.ReflectionArchive` message (`f1` = opacity, defaulting to `0.5` when a
    /// non-empty submessage omits `f1`). Returns `Ok(None)` for 0-byte empty submessages, which
    /// style property maps emit as disabled/null placeholders matching `ShadowArchive`.
    #[doc(hidden)]
    pub fn decode_tsd_reflection_bytes(bytes: &[u8]) -> Result<Option<Self>, WireError> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let msg = RawMessage::decode(bytes)?;
        let opacity = msg.get_f32(1).unwrap_or(0.5);
        if !opacity.is_finite() || opacity <= 0.0 {
            return Ok(None);
        }
        Ok(Some(Self {
            opacity: opacity.clamp(0.0, 1.0),
            ..Self::default()
        }))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawableGraphicStyle {
    pub fill: DrawableFill,
    pub stroke: Option<DrawableStroke>,
    pub opacity: f32,
    pub shadow: Option<DropShadowSpec>,
    pub reflection: Option<ReflectionSpec>,
    pub text_inset_ltrb_pt: [f32; 4],
}

impl Default for DrawableGraphicStyle {
    fn default() -> Self {
        Self::pages_default_shape()
    }
}

impl DrawableGraphicStyle {
    pub fn pages_default_shape() -> Self {
        Self {
            fill: DrawableFill::Solid(ColorRgba8::rgb(248, 250, 252)),
            stroke: Some(DrawableStroke::solid(ColorRgba8::rgb(30, 58, 95), 1.0)),
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [10.0, 8.0, 10.0, 8.0],
        }
    }

    pub fn pages_accent_blue_gradient() -> Self {
        Self {
            fill: DrawableFill::two_stop_linear(
                135.0,
                ColorRgba8::rgb(219, 234, 254),
                ColorRgba8::rgb(147, 197, 253),
            ),
            stroke: Some(DrawableStroke::solid(ColorRgba8::rgb(29, 78, 216), 1.5)),
            opacity: 1.0,
            shadow: Some(DropShadowSpec::default()),
            reflection: None,
            text_inset_ltrb_pt: [12.0, 10.0, 12.0, 10.0],
        }
    }

    pub fn pages_callout_amber() -> Self {
        Self {
            fill: DrawableFill::two_stop_linear(
                90.0,
                ColorRgba8::rgb(254, 249, 195),
                ColorRgba8::rgb(253, 224, 71),
            ),
            stroke: Some(DrawableStroke::solid(ColorRgba8::rgb(180, 83, 9), 1.25)),
            opacity: 1.0,
            shadow: Some(DropShadowSpec::default()),
            reflection: None,
            text_inset_ltrb_pt: [12.0, 10.0, 12.0, 10.0],
        }
    }

    pub fn pages_connector_slate(end_arrow: ArrowheadKind) -> Self {
        let mut st = DrawableStroke::solid(ColorRgba8::SLATE_600, 1.5);
        st.cap = LineCap::Round;
        st.join = LineJoin::Round;
        st.end_arrow = end_arrow;
        Self {
            fill: DrawableFill::None,
            stroke: Some(st),
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [4.0, 4.0, 4.0, 4.0],
        }
    }

    pub fn pages_image_frame() -> Self {
        Self {
            fill: DrawableFill::None,
            stroke: None,
            opacity: 1.0,
            shadow: None,
            reflection: None,
            text_inset_ltrb_pt: [0.0; 4],
        }
    }
}
