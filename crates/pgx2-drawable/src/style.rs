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
                display_p3_to_srgb(rf, gf, bf)
            } else {
                (rf, gf, bf)
            };
            Ok(Self::rgba(to_u8(sr), to_u8(sg), to_u8(sb), a))
        }
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.0031308 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

fn display_p3_to_srgb(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);
    let sr = 1.2249401 * lr - 0.2249402 * lg;
    let sg = -0.0420569 * lr + 1.0420571 * lg;
    let sb = -0.0196376 * lr - 0.0786361 * lg + 1.0982737 * lb;
    (linear_to_srgb(sr), linear_to_srgb(sg), linear_to_srgb(sb))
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

    pub fn decode_tsd_fill_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        if bytes.is_empty() {
            return Ok(Self::None);
        }
        let msg = RawMessage::decode(bytes)?;
        if let Some(cb) = msg.get_bytes(1) {
            return Ok(Self::Solid(ColorRgba8::from_tsp_color_bytes(cb)?));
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
            if kind == 1 {
                if let Some((sx, sy, ex, ey, bw, bh)) = transform_grad {
                    let center =
                        PointF32::new((sx / bw).clamp(0.0, 1.0), (sy / bh).clamp(0.0, 1.0));
                    let radius_scale = ((ex - sx).hypot(ey - sy) / bw.hypot(bh)).clamp(0.05, 2.0);
                    return Ok(Self::RadialGradient {
                        center_norm: center,
                        focal_norm: center,
                        radius_scale,
                        stops,
                        opacity,
                    });
                }
                let is_native_tsd = gm.get_bytes(5).is_some() || gm.get_varint(4).is_some();
                return Ok(Self::RadialGradient {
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
                        .unwrap_or(if is_native_tsd { 0.36 } else { 0.65 })
                        .max(0.05),
                    stops,
                    opacity,
                });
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
            return Ok(Self::LinearGradient {
                angle_deg,
                stops,
                opacity,
            });
        }
        if let Some(ib) = msg.get_bytes(3) {
            let im = RawMessage::decode(ib)?;
            let technique = ImageFillTechnique::from_u64(im.get_varint(1).unwrap_or(3));
            let tint = im
                .get_bytes(2)
                .map(ColorRgba8::from_tsp_color_bytes)
                .transpose()?;
            let scale = im.get_f32(4).unwrap_or(1.0).max(0.05);
            let asset_name = im.get_str(6).ok().flatten().unwrap_or("").to_string();
            return Ok(Self::ImageFill {
                asset_name,
                technique,
                tint,
                scale,
            });
        }
        Ok(Self::None)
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
            Self::Custom(v) => v.iter().copied().map(|s| (s * w).max(0.25)).collect(),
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
            let _ = write!(s, "{:.2}", val);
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
        if bytes.is_empty() {
            return Ok(None);
        }
        let msg = RawMessage::decode(bytes)?;
        let width_pt = msg.get_f32(2).unwrap_or(1.0);
        if width_pt <= 0.0 {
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
        let dash = if let Some(db) = msg.get_bytes(6) {
            let dm = RawMessage::decode(db)?;
            let mut pattern_f4: Vec<f32> = Vec::new();
            for f in &dm.fields {
                if f.field_number == 4 {
                    match &f.value {
                        pgx2_wire::FieldValue::Fixed32(b) => {
                            let v = f32::from_le_bytes(*b);
                            if v.is_finite() && v > 0.0 {
                                pattern_f4.push(v);
                            }
                        }
                        pgx2_wire::FieldValue::LengthDelimited(packed) => {
                            for ch in packed.as_chunks::<4>().0 {
                                let v = f32::from_le_bytes(*ch);
                                if v.is_finite() && v > 0.0 {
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
                        if dashes.is_empty() {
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
                let mut custom = Vec::new();
                for idx in 1..=8 {
                    if let Some(v) = dm.get_f32(idx) {
                        if v.is_finite() && v > 0.0 {
                            custom.push(v);
                        }
                    }
                }
                if custom.is_empty() {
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

        Ok(Some(Self {
            color,
            width_pt,
            cap,
            join,
            miter_limit,
            dash,
            start_arrow,
            end_arrow,
            arrow_scale,
        }))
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
        if bytes.is_empty() {
            return Ok(None);
        }
        let msg = RawMessage::decode(bytes)?;
        if !msg.get_bool(6).unwrap_or(false) {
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
        Ok(Some(Self {
            color,
            angle_deg,
            offset_pt: msg.get_f32(3).unwrap_or(4.0).max(0.0),
            blur_radius_pt: (msg.get_varint(4).unwrap_or(6) as f32).max(0.0),
            opacity: msg.get_f32(5).unwrap_or(0.22).clamp(0.0, 1.0),
        }))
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
    /// Decodes a `TSD.ReflectionArchive` message (`f1` = opacity).
    #[doc(hidden)]
    pub fn decode_tsd_reflection_bytes(bytes: &[u8]) -> Result<Option<Self>, WireError> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let msg = RawMessage::decode(bytes)?;
        let opacity = msg.get_f32(1).unwrap_or(0.0);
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
