#![forbid(unsafe_code)]

use crate::bezier::{BezierPath, PointF32, RectF32, KAPPA_CIRCLE_CUBIC};
use crate::path_ops::FillRule;
use pgx2_wire::{RawMessage, WireError};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Enumerates `PresetShapeKind` variants for `presets`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PresetShapeKind {
    #[default]
    Rectangle = 0,
    RoundedRectangle = 1,
    Ellipse = 2,
    Triangle = 3,
    RightTriangle = 4,
    Diamond = 5,
    RegularPolygon = 6,
    Star = 7,
    ArrowSingle = 8,
    ArrowDouble = 9,
    SpeechBubbleCallout = 10,
    OvalCallout = 11,
    Heart = 12,
    Cloud = 13,
    Chevron = 14,
    Parallelogram = 15,
    Trapezoid = 16,
    PlusCross = 17,
    DonutRing = 18,
    BannerRibbon = 19,
    Cylinder = 20,
    Shield = 21,
    Pentagon = 22,
    Octagon = 23,
}

impl PresetShapeKind {
    /// Constant `ALL_24` (ALL 24).
    pub const ALL_24: [Self; 24] = [
        Self::Rectangle,
        Self::RoundedRectangle,
        Self::Ellipse,
        Self::Triangle,
        Self::RightTriangle,
        Self::Diamond,
        Self::RegularPolygon,
        Self::Star,
        Self::ArrowSingle,
        Self::ArrowDouble,
        Self::SpeechBubbleCallout,
        Self::OvalCallout,
        Self::Heart,
        Self::Cloud,
        Self::Chevron,
        Self::Parallelogram,
        Self::Trapezoid,
        Self::PlusCross,
        Self::DonutRing,
        Self::BannerRibbon,
        Self::Cylinder,
        Self::Shield,
        Self::Pentagon,
        Self::Octagon,
    ];

    /// Constructs `PresetShapeKind` via `from_u64`.
    pub fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::RoundedRectangle,
            2 => Self::Ellipse,
            3 => Self::Triangle,
            4 => Self::RightTriangle,
            5 => Self::Diamond,
            6 => Self::RegularPolygon,
            7 => Self::Star,
            8 => Self::ArrowSingle,
            9 => Self::ArrowDouble,
            10 => Self::SpeechBubbleCallout,
            11 => Self::OvalCallout,
            12 => Self::Heart,
            13 => Self::Cloud,
            14 => Self::Chevron,
            15 => Self::Parallelogram,
            16 => Self::Trapezoid,
            17 => Self::PlusCross,
            18 => Self::DonutRing,
            19 => Self::BannerRibbon,
            20 => Self::Cylinder,
            21 => Self::Shield,
            22 => Self::Pentagon,
            23 => Self::Octagon,
            _ => Self::Rectangle,
        }
    }

    /// Executes `canonical_name` on `PresetShapeKind`.
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Rectangle => "rectangle",
            Self::RoundedRectangle => "rounded-rectangle",
            Self::Ellipse => "ellipse",
            Self::Triangle => "triangle",
            Self::RightTriangle => "right-triangle",
            Self::Diamond => "diamond",
            Self::RegularPolygon => "regular-polygon",
            Self::Star => "star",
            Self::ArrowSingle => "arrow-single",
            Self::ArrowDouble => "arrow-double",
            Self::SpeechBubbleCallout => "speech-bubble-callout",
            Self::OvalCallout => "oval-callout",
            Self::Heart => "heart",
            Self::Cloud => "cloud",
            Self::Chevron => "chevron",
            Self::Parallelogram => "parallelogram",
            Self::Trapezoid => "trapezoid",
            Self::PlusCross => "plus-cross",
            Self::DonutRing => "donut-ring",
            Self::BannerRibbon => "banner-ribbon",
            Self::Cylinder => "cylinder",
            Self::Shield => "shield",
            Self::Pentagon => "pentagon",
            Self::Octagon => "octagon",
        }
    }

    /// Constructs `PresetShapeKind` via `from_name`.
    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        Self::ALL_24
            .into_iter()
            .find(|k| k.canonical_name() == lower)
    }

    /// Executes `default_fill_rule` on `PresetShapeKind`.
    pub const fn default_fill_rule(self) -> FillRule {
        match self {
            Self::DonutRing => FillRule::EvenOdd,
            _ => FillRule::NonZero,
        }
    }
}

/// Represents `ParametricPresetSpec` (parametric preset spec) in `presets`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParametricPresetSpec {
    pub kind: PresetShapeKind,
    pub scalar_a: f32,
    pub scalar_b: f32,
    pub point_count: u16,
    pub tail_tip_norm: PointF32,
    pub tail_width_ratio: f32,
}

impl Default for ParametricPresetSpec {
    fn default() -> Self {
        Self::for_kind(PresetShapeKind::Rectangle)
    }
}

impl ParametricPresetSpec {
    /// Executes `for_kind` on `ParametricPresetSpec`.
    pub fn for_kind(kind: PresetShapeKind) -> Self {
        match kind {
            PresetShapeKind::Rectangle => Self {
                kind,
                scalar_a: 0.0,
                scalar_b: 0.0,
                point_count: 4,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::RoundedRectangle => Self {
                kind,
                scalar_a: 12.0,
                scalar_b: 0.0,
                point_count: 4,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::Triangle => Self {
                kind,
                scalar_a: 0.5,
                scalar_b: 0.0,
                point_count: 3,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::RegularPolygon => Self {
                kind,
                scalar_a: 0.0,
                scalar_b: 0.0,
                point_count: 6,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::Pentagon => Self {
                kind,
                scalar_a: 0.0,
                scalar_b: 0.0,
                point_count: 5,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::Octagon => Self {
                kind,
                scalar_a: 0.0,
                scalar_b: 0.0,
                point_count: 8,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::Star => Self {
                kind,
                scalar_a: 0.42,
                scalar_b: 0.0,
                point_count: 5,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::ArrowSingle | PresetShapeKind::ArrowDouble => Self {
                kind,
                scalar_a: 0.34,
                scalar_b: 0.46,
                point_count: 7,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::SpeechBubbleCallout | PresetShapeKind::OvalCallout => Self {
                kind,
                scalar_a: 12.0,
                scalar_b: 0.0,
                point_count: 0,
                tail_tip_norm: PointF32::new(0.22, 1.24),
                tail_width_ratio: 0.18,
            },
            PresetShapeKind::Chevron => Self {
                kind,
                scalar_a: 0.28,
                scalar_b: 0.0,
                point_count: 6,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::Parallelogram | PresetShapeKind::Trapezoid => Self {
                kind,
                scalar_a: 0.22,
                scalar_b: 0.0,
                point_count: 4,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::PlusCross => Self {
                kind,
                scalar_a: 0.34,
                scalar_b: 0.0,
                point_count: 12,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::DonutRing => Self {
                kind,
                scalar_a: 0.54,
                scalar_b: 0.0,
                point_count: 0,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::BannerRibbon => Self {
                kind,
                scalar_a: 0.18,
                scalar_b: 0.16,
                point_count: 0,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            PresetShapeKind::Cylinder => Self {
                kind,
                scalar_a: 0.18,
                scalar_b: 0.0,
                point_count: 0,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
            _ => Self {
                kind,
                scalar_a: 0.0,
                scalar_b: 0.0,
                point_count: 0,
                tail_tip_norm: PointF32::ZERO,
                tail_width_ratio: 0.0,
            },
        }
    }

    /// Executes `with_corner_radius` on `ParametricPresetSpec`.
    pub fn with_corner_radius(radius_pt: f32) -> Self {
        if radius_pt <= 1.0e-4 {
            Self::for_kind(PresetShapeKind::Rectangle)
        } else {
            let mut s = Self::for_kind(PresetShapeKind::RoundedRectangle);
            s.scalar_a = radius_pt;
            s
        }
    }

    /// Executes `with_star` on `ParametricPresetSpec`.
    pub fn with_star(points: u16, inner_ratio: f32) -> Self {
        Self {
            kind: PresetShapeKind::Star,
            scalar_a: inner_ratio.clamp(0.12, 0.92),
            scalar_b: 0.0,
            point_count: points.clamp(3, 32),
            tail_tip_norm: PointF32::ZERO,
            tail_width_ratio: 0.0,
        }
    }

    /// Executes `with_polygon` on `ParametricPresetSpec`.
    pub fn with_polygon(sides: u16) -> Self {
        Self {
            kind: PresetShapeKind::RegularPolygon,
            scalar_a: 0.0,
            scalar_b: 0.0,
            point_count: sides.clamp(3, 32),
            tail_tip_norm: PointF32::ZERO,
            tail_width_ratio: 0.0,
        }
    }

    /// Executes `with_callout` on `ParametricPresetSpec`.
    pub fn with_callout(
        oval: bool,
        corner_radius_pt: f32,
        tail_tip_norm: PointF32,
        tail_width_ratio: f32,
    ) -> Self {
        Self {
            kind: if oval {
                PresetShapeKind::OvalCallout
            } else {
                PresetShapeKind::SpeechBubbleCallout
            },
            scalar_a: corner_radius_pt.max(0.0),
            scalar_b: 0.0,
            point_count: 0,
            tail_tip_norm,
            tail_width_ratio: tail_width_ratio.clamp(0.06, 0.45),
        }
    }

    /// Executes `build_bezier_path` on `ParametricPresetSpec`.
    pub fn build_bezier_path(&self, frame: RectF32) -> BezierPath {
        if !frame.is_valid() || frame.width() <= 0.0 || frame.height() <= 0.0 {
            return BezierPath::new();
        }
        let x0 = frame.min_x;
        let y0 = frame.min_y;
        let x1 = frame.max_x;
        let y1 = frame.max_y;
        let w = frame.width();
        let h = frame.height();
        let cx = 0.5 * (x0 + x1);
        let cy = 0.5 * (y0 + y1);

        match self.kind {
            PresetShapeKind::Rectangle => BezierPath::rect(frame),
            PresetShapeKind::RoundedRectangle => {
                BezierPath::rounded_rect(frame, self.scalar_a.max(0.0))
            }
            PresetShapeKind::Ellipse => BezierPath::ellipse(frame),
            PresetShapeKind::Triangle => {
                let apex_ratio = if self.scalar_a > 0.0 && self.scalar_a < 1.0 {
                    self.scalar_a
                } else {
                    0.5
                };
                let mut p = BezierPath::with_capacity(4);
                p.move_to(x0 + w * apex_ratio, y0)
                    .line_to(x1, y1)
                    .line_to(x0, y1)
                    .close();
                p
            }
            PresetShapeKind::RightTriangle => {
                let mut p = BezierPath::with_capacity(4);
                p.move_to(x0, y0).line_to(x1, y1).line_to(x0, y1).close();
                p
            }
            PresetShapeKind::Diamond => {
                let mut p = BezierPath::with_capacity(5);
                p.move_to(cx, y0)
                    .line_to(x1, cy)
                    .line_to(cx, y1)
                    .line_to(x0, cy)
                    .close();
                p
            }
            PresetShapeKind::Pentagon => build_regular_ngon(frame, 5),
            PresetShapeKind::Octagon => build_regular_ngon(frame, 8),
            PresetShapeKind::RegularPolygon => {
                build_regular_ngon(frame, self.point_count.clamp(3, 32) as usize)
            }
            PresetShapeKind::Star => {
                let n = self.point_count.clamp(3, 32) as usize;
                let inner_r = if self.scalar_a > 0.05 && self.scalar_a < 0.98 {
                    self.scalar_a
                } else {
                    0.42
                };
                let rx = 0.5 * w;
                let ry = 0.5 * h;
                let total = n * 2;
                let mut p = BezierPath::with_capacity(total + 1);
                for i in 0..total {
                    let ang = -FRAC_PI_2 + (i as f32) * (TAU / (total as f32));
                    let scale = if (i & 1) == 0 { 1.0 } else { inner_r };
                    let (s, c) = ang.sin_cos();
                    let pt = PointF32::new(cx + c * rx * scale, cy + s * ry * scale);
                    if i == 0 {
                        p.move_to_pt(pt);
                    } else {
                        p.line_to_pt(pt);
                    }
                }
                p.close();
                p
            }
            PresetShapeKind::ArrowSingle => {
                let head_w = (self.scalar_a.clamp(0.12, 0.75)) * w;
                let shaft_half = 0.5 * (self.scalar_b.clamp(0.15, 0.85)) * h;
                let neck_x = x1 - head_w;
                let mut p = BezierPath::with_capacity(8);
                p.move_to(x0, cy - shaft_half)
                    .line_to(neck_x, cy - shaft_half)
                    .line_to(neck_x, y0)
                    .line_to(x1, cy)
                    .line_to(neck_x, y1)
                    .line_to(neck_x, cy + shaft_half)
                    .line_to(x0, cy + shaft_half)
                    .close();
                p
            }
            PresetShapeKind::ArrowDouble => {
                let head_w = (self.scalar_a.clamp(0.12, 0.42)) * w;
                let shaft_half = 0.5 * (self.scalar_b.clamp(0.15, 0.85)) * h;
                let lx = x0 + head_w;
                let rx = x1 - head_w;
                let mut p = BezierPath::with_capacity(11);
                p.move_to(x0, cy)
                    .line_to(lx, y0)
                    .line_to(lx, cy - shaft_half)
                    .line_to(rx, cy - shaft_half)
                    .line_to(rx, y0)
                    .line_to(x1, cy)
                    .line_to(rx, y1)
                    .line_to(rx, cy + shaft_half)
                    .line_to(lx, cy + shaft_half)
                    .line_to(lx, y1)
                    .close();
                p
            }
            PresetShapeKind::SpeechBubbleCallout => build_speech_bubble_callout(
                frame,
                self.scalar_a.max(0.0),
                self.tail_tip_norm,
                self.tail_width_ratio,
            ),
            PresetShapeKind::OvalCallout => {
                build_oval_callout(frame, self.tail_tip_norm, self.tail_width_ratio)
            }
            PresetShapeKind::Heart => {
                let mut p = BezierPath::with_capacity(8);
                let top_dip = y0 + 0.28 * h;
                let bottom_tip = PointF32::new(cx, y1);
                p.move_to(cx, top_dip)
                    .cubic_to(cx + 0.14 * w, y0, x1, y0 + 0.04 * h, x1, y0 + 0.36 * h)
                    .cubic_to(
                        x1,
                        y0 + 0.64 * h,
                        cx + 0.22 * w,
                        y0 + 0.82 * h,
                        bottom_tip.x,
                        bottom_tip.y,
                    )
                    .cubic_to(
                        cx - 0.22 * w,
                        y0 + 0.82 * h,
                        x0,
                        y0 + 0.64 * h,
                        x0,
                        y0 + 0.36 * h,
                    )
                    .cubic_to(x0, y0 + 0.04 * h, cx - 0.14 * w, y0, cx, top_dip)
                    .close();
                p
            }
            PresetShapeKind::Cloud => {
                let mut p = BezierPath::with_capacity(9);
                p.move_to(x0 + 0.22 * w, y0 + 0.78 * h)
                    .cubic_to(
                        x0 + 0.02 * w,
                        y0 + 0.78 * h,
                        x0,
                        y0 + 0.48 * h,
                        x0 + 0.18 * w,
                        y0 + 0.40 * h,
                    )
                    .cubic_to(
                        x0 + 0.16 * w,
                        y0 + 0.16 * h,
                        x0 + 0.40 * w,
                        y0 + 0.08 * h,
                        x0 + 0.50 * w,
                        y0 + 0.22 * h,
                    )
                    .cubic_to(
                        x0 + 0.60 * w,
                        y0 + 0.02 * h,
                        x0 + 0.88 * w,
                        y0 + 0.10 * h,
                        x0 + 0.86 * w,
                        y0 + 0.36 * h,
                    )
                    .cubic_to(
                        x1 + 0.02 * w,
                        y0 + 0.42 * h,
                        x1,
                        y0 + 0.78 * h,
                        x0 + 0.80 * w,
                        y0 + 0.78 * h,
                    )
                    .cubic_to(
                        x0 + 0.70 * w,
                        y0 + 0.94 * h,
                        x0 + 0.35 * w,
                        y0 + 0.94 * h,
                        x0 + 0.22 * w,
                        y0 + 0.78 * h,
                    )
                    .close();
                p
            }
            PresetShapeKind::Chevron => {
                let notch = (self.scalar_a.clamp(0.1, 0.48)) * w;
                let mut p = BezierPath::with_capacity(7);
                p.move_to(x0, y0)
                    .line_to(x1 - notch, y0)
                    .line_to(x1, cy)
                    .line_to(x1 - notch, y1)
                    .line_to(x0, y1)
                    .line_to(x0 + notch, cy)
                    .close();
                p
            }
            PresetShapeKind::Parallelogram => {
                let slant = (self.scalar_a.clamp(0.05, 0.45)) * w;
                let mut p = BezierPath::with_capacity(5);
                p.move_to(x0 + slant, y0)
                    .line_to(x1, y0)
                    .line_to(x1 - slant, y1)
                    .line_to(x0, y1)
                    .close();
                p
            }
            PresetShapeKind::Trapezoid => {
                let inset = (self.scalar_a.clamp(0.05, 0.45)) * w;
                let mut p = BezierPath::with_capacity(5);
                p.move_to(x0 + inset, y0)
                    .line_to(x1 - inset, y0)
                    .line_to(x1, y1)
                    .line_to(x0, y1)
                    .close();
                p
            }
            PresetShapeKind::PlusCross => {
                let arm = self.scalar_a.clamp(0.15, 0.70);
                let dx = 0.5 * (1.0 - arm) * w;
                let dy = 0.5 * (1.0 - arm) * h;
                let mut p = BezierPath::with_capacity(13);
                p.move_to(x0 + dx, y0)
                    .line_to(x1 - dx, y0)
                    .line_to(x1 - dx, y0 + dy)
                    .line_to(x1, y0 + dy)
                    .line_to(x1, y1 - dy)
                    .line_to(x1 - dx, y1 - dy)
                    .line_to(x1 - dx, y1)
                    .line_to(x0 + dx, y1)
                    .line_to(x0 + dx, y1 - dy)
                    .line_to(x0, y1 - dy)
                    .line_to(x0, y0 + dy)
                    .line_to(x0 + dx, y0 + dy)
                    .close();
                p
            }
            PresetShapeKind::DonutRing => {
                let mut outer = BezierPath::ellipse(frame);
                let hole_ratio = self.scalar_a.clamp(0.18, 0.85);
                let hw = w * hole_ratio;
                let hh = h * hole_ratio;
                let inner_rect = RectF32::from_xywh(cx - 0.5 * hw, cy - 0.5 * hh, hw, hh);
                let inner = BezierPath::ellipse(inner_rect);
                outer.append_path(&inner);
                outer
            }
            PresetShapeKind::BannerRibbon => {
                let notch_x = (self.scalar_a.clamp(0.08, 0.32)) * w;
                let drop_y = (self.scalar_b.clamp(0.0, 0.25)) * h;
                let mut p = BezierPath::with_capacity(7);
                p.move_to(x0, y0 + drop_y)
                    .line_to(x1, y0 + drop_y)
                    .line_to(x1 - notch_x, cy)
                    .line_to(x1, y1 - drop_y)
                    .line_to(x0, y1 - drop_y)
                    .line_to(x0 + notch_x, cy)
                    .close();
                p
            }
            PresetShapeKind::Cylinder => {
                let cap_ry = (self.scalar_a.clamp(0.08, 0.35)) * h;
                let rx = 0.5 * w;
                let kx = rx * KAPPA_CIRCLE_CUBIC;
                let ky = cap_ry * KAPPA_CIRCLE_CUBIC;
                let top_cy = y0 + cap_ry;
                let bot_cy = (y1 - cap_ry).max(top_cy);
                let mut p = BezierPath::with_capacity(8);
                p.move_to(x0, top_cy)
                    .cubic_to(x0, top_cy - ky, cx - kx, y0, cx, y0)
                    .cubic_to(cx + kx, y0, x1, top_cy - ky, x1, top_cy)
                    .line_to(x1, bot_cy)
                    .cubic_to(x1, bot_cy + ky, cx + kx, y1, cx, y1)
                    .cubic_to(cx - kx, y1, x0, bot_cy + ky, x0, bot_cy)
                    .close();
                p
            }
            PresetShapeKind::Shield => {
                let shoulder_y = y0 + 0.14 * h;
                let waist_y = y0 + 0.56 * h;
                let mut p = BezierPath::with_capacity(7);
                p.move_to(cx, y0)
                    .line_to(x1, shoulder_y)
                    .line_to(x1, waist_y)
                    .cubic_to(x1, y0 + 0.80 * h, cx + 0.24 * w, y0 + 0.92 * h, cx, y1)
                    .cubic_to(x0 + 0.24 * w, y0 + 0.92 * h, x0, y0 + 0.80 * h, x0, waist_y)
                    .line_to(x0, shoulder_y)
                    .close();
                p
            }
        }
    }

    /// Executes `interior_text_box` on `ParametricPresetSpec`.
    pub fn interior_text_box(&self, frame: RectF32, padding_ltrb: [f32; 4]) -> RectF32 {
        let w = frame.width();
        let h = frame.height();
        let base = match self.kind {
            PresetShapeKind::Ellipse | PresetShapeKind::OvalCallout => {
                frame.inset_ltrb(0.145 * w, 0.145 * h, 0.145 * w, 0.145 * h)
            }
            PresetShapeKind::Diamond => frame.inset_ltrb(0.24 * w, 0.24 * h, 0.24 * w, 0.24 * h),
            PresetShapeKind::Triangle => frame.inset_ltrb(0.22 * w, 0.38 * h, 0.22 * w, 0.08 * h),
            PresetShapeKind::Star => frame.inset_ltrb(0.26 * w, 0.26 * h, 0.26 * w, 0.26 * h),
            PresetShapeKind::Heart | PresetShapeKind::Cloud | PresetShapeKind::Shield => {
                frame.inset_ltrb(0.18 * w, 0.22 * h, 0.18 * w, 0.20 * h)
            }
            PresetShapeKind::Cylinder => {
                let cap = self.scalar_a.clamp(0.08, 0.35) * h;
                frame.inset_ltrb(0.06 * w, cap * 1.6, 0.06 * w, cap * 0.8)
            }
            _ => frame,
        };
        base.inset_ltrb(
            padding_ltrb[0],
            padding_ltrb[1],
            padding_ltrb[2],
            padding_ltrb[3],
        )
    }

    /// Executes `encode_path_source_bytes` on `ParametricPresetSpec`.
    pub fn encode_path_source_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        if self.kind == PresetShapeKind::RoundedRectangle {
            msg.set_f32(3, self.scalar_a.max(0.0));
        } else if self.kind == PresetShapeKind::Rectangle {
            msg.set_f32(3, 0.0);
        } else {
            msg.set_f32(3, self.scalar_a);
        }
        msg.set_varint(20, self.kind as u64);
        msg.set_f32(21, self.scalar_a);
        msg.set_f32(22, self.scalar_b);
        msg.set_varint(23, self.point_count as u64);
        msg.set_f32(24, self.tail_tip_norm.x);
        msg.set_f32(25, self.tail_tip_norm.y);
        msg.set_f32(26, self.tail_width_ratio);
        msg.encode()
    }

    /// Executes `decode_path_source_bytes` on `ParametricPresetSpec`.
    pub fn decode_path_source_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(bytes)?;
        if let Some(kind_u) = msg.get_varint(20) {
            let kind = PresetShapeKind::from_u64(kind_u);
            let def = Self::for_kind(kind);
            Ok(Self {
                kind,
                scalar_a: msg.get_f32(21).unwrap_or(def.scalar_a),
                scalar_b: msg.get_f32(22).unwrap_or(def.scalar_b),
                point_count: (msg.get_varint(23).unwrap_or(def.point_count as u64) as u16),
                tail_tip_norm: PointF32::new(
                    msg.get_f32(24).unwrap_or(def.tail_tip_norm.x),
                    msg.get_f32(25).unwrap_or(def.tail_tip_norm.y),
                ),
                tail_width_ratio: msg.get_f32(26).unwrap_or(def.tail_width_ratio),
            })
        } else {
            let rad = msg.get_f32(3).unwrap_or(0.0).max(0.0);
            Ok(Self::with_corner_radius(rad))
        }
    }
}

fn build_regular_ngon(frame: RectF32, sides: usize) -> BezierPath {
    let n = sides.max(3);
    let cx = 0.5 * (frame.min_x + frame.max_x);
    let cy = 0.5 * (frame.min_y + frame.max_y);
    let rx = 0.5 * frame.width();
    let ry = 0.5 * frame.height();
    let mut p = BezierPath::with_capacity(n + 1);
    for i in 0..n {
        let ang = -FRAC_PI_2 + (i as f32) * (TAU / (n as f32));
        let (s, c) = ang.sin_cos();
        let pt = PointF32::new(cx + c * rx, cy + s * ry);
        if i == 0 {
            p.move_to_pt(pt);
        } else {
            p.line_to_pt(pt);
        }
    }
    p.close();
    p
}

fn build_speech_bubble_callout(
    frame: RectF32,
    corner_radius_pt: f32,
    tail_tip_norm: PointF32,
    tail_width_ratio: f32,
) -> BezierPath {
    let x0 = frame.min_x;
    let y0 = frame.min_y;
    let x1 = frame.max_x;
    let y1 = frame.max_y;
    let w = frame.width();
    let h = frame.height();
    let r = corner_radius_pt.clamp(0.0, 0.35 * w.min(h));
    let k = r * KAPPA_CIRCLE_CUBIC;

    let tip = PointF32::new(x0 + tail_tip_norm.x * w, y0 + tail_tip_norm.y * h);
    let tw = (tail_width_ratio.clamp(0.08, 0.38) * w).min((w - 2.0 * r - 4.0).max(4.0));
    let th = (tail_width_ratio.clamp(0.08, 0.38) * h).min((h - 2.0 * r - 4.0).max(4.0));

    let dx_norm = tail_tip_norm.x - 0.5;
    let dy_norm = tail_tip_norm.y - 0.5;
    let side = if dy_norm.abs() >= dx_norm.abs() {
        if dy_norm >= 0.0 {
            2u8
        } else {
            0u8
        }
    } else if dx_norm >= 0.0 {
        1u8
    } else {
        3u8
    };

    let mut p = BezierPath::with_capacity(14);
    p.move_to(x0 + r, y0);

    if side == 0 && tip.y < y0 {
        let base_cx = tip.x.clamp(x0 + r + 0.5 * tw, x1 - r - 0.5 * tw);
        p.line_to(base_cx - 0.5 * tw, y0)
            .line_to_pt(tip)
            .line_to(base_cx + 0.5 * tw, y0);
    }
    p.line_to(x1 - r, y0);
    if r > 0.0 {
        p.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
    }

    if side == 1 && tip.x > x1 {
        let base_cy = tip.y.clamp(y0 + r + 0.5 * th, y1 - r - 0.5 * th);
        p.line_to(x1, base_cy - 0.5 * th)
            .line_to_pt(tip)
            .line_to(x1, base_cy + 0.5 * th);
    }
    p.line_to(x1, y1 - r);
    if r > 0.0 {
        p.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    }

    if side == 2 && tip.y > y1 {
        let base_cx = tip.x.clamp(x0 + r + 0.5 * tw, x1 - r - 0.5 * tw);
        p.line_to(base_cx + 0.5 * tw, y1)
            .line_to_pt(tip)
            .line_to(base_cx - 0.5 * tw, y1);
    }
    p.line_to(x0 + r, y1);
    if r > 0.0 {
        p.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
    }

    if side == 3 && tip.x < x0 {
        let base_cy = tip.y.clamp(y0 + r + 0.5 * th, y1 - r - 0.5 * th);
        p.line_to(x0, base_cy + 0.5 * th)
            .line_to_pt(tip)
            .line_to(x0, base_cy - 0.5 * th);
    }
    p.line_to(x0, y0 + r);
    if r > 0.0 {
        p.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
    }
    p.close();
    p
}

fn build_oval_callout(
    frame: RectF32,
    tail_tip_norm: PointF32,
    tail_width_ratio: f32,
) -> BezierPath {
    let cx = 0.5 * (frame.min_x + frame.max_x);
    let cy = 0.5 * (frame.min_y + frame.max_y);
    let rx = 0.5 * frame.width();
    let ry = 0.5 * frame.height();
    let tip = PointF32::new(
        frame.min_x + tail_tip_norm.x * frame.width(),
        frame.min_y + tail_tip_norm.y * frame.height(),
    );

    let tip_ang = ((tip.y - cy) / ry.max(1.0)).atan2((tip.x - cx) / rx.max(1.0));
    let half_wedge = (tail_width_ratio.clamp(0.08, 0.35)) * 0.85;
    let steps = 28usize;
    let mut p = BezierPath::with_capacity(steps + 4);

    let start_ang = tip_ang + half_wedge;
    let arc_span = TAU - 2.0 * half_wedge;
    for i in 0..=steps {
        let a = start_ang + arc_span * ((i as f32) / (steps as f32));
        let (s, c) = a.sin_cos();
        let pt = PointF32::new(cx + c * rx, cy + s * ry);
        if i == 0 {
            p.move_to_pt(pt);
        } else {
            p.line_to_pt(pt);
        }
    }
    let norm_dist =
        (((tip.x - cx) / rx.max(1.0)).powi(2) + ((tip.y - cy) / ry.max(1.0)).powi(2)).sqrt();
    if norm_dist > 1.02 {
        p.line_to_pt(tip);
    }
    p.close();
    p
}
