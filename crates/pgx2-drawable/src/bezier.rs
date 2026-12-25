#![forbid(unsafe_code)]

use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, RectQ26};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::fmt::{self, Write as _};

/// Constant `KAPPA_CIRCLE_CUBIC` (KAPPA CIRCLE CUBIC).
pub const KAPPA_CIRCLE_CUBIC: f32 = 0.552_284_8;

/// Enumerates `DrawableError` variants for `bezier`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrawableError {
    EmptyPath,
    SyntaxError {
        offset: usize,
        message: &'static str,
    },
    InvalidNumericToken {
        offset: usize,
    },
    InvalidDimensions,
    MaxGroupDepthExceeded {
        depth: u32,
        max_depth: u32,
    },
    WireDecode(&'static str),
    MediaDecode(String),
}

impl fmt::Display for DrawableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPath => write!(f, "drawable path has zero verbs"),
            Self::SyntaxError { offset, message } => {
                write!(f, "SVG path syntax error at byte {}: {}", offset, message)
            }
            Self::InvalidNumericToken { offset } => {
                write!(f, "invalid numeric token in SVG path at byte {}", offset)
            }
            Self::InvalidDimensions => write!(f, "invalid zero or negative drawable dimensions"),
            Self::MaxGroupDepthExceeded { depth, max_depth } => {
                write!(
                    f,
                    "drawable group nesting depth {} exceeds budget {}",
                    depth, max_depth
                )
            }
            Self::WireDecode(msg) => write!(f, "drawable wire decode failure: {}", msg),
            Self::MediaDecode(msg) => write!(f, "drawable media decode failure: {}", msg),
        }
    }
}

impl std::error::Error for DrawableError {}

/// Represents `PointF32` (point 32) in `bezier`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PointF32 {
    pub x: f32,
    pub y: f32,
}

impl PointF32 {
    /// Constant `ZERO` (ZERO).
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    /// Creates a new `PointF32` instance.
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Constructs `PointF32` via `from_q26`.
    #[inline]
    pub fn from_q26(p: PointQ26) -> Self {
        Self {
            x: p.x.to_pt_f32(),
            y: p.y.to_pt_f32(),
        }
    }

    /// Converts `PointF32` using `to_q26`.
    #[inline]
    pub fn to_q26(self) -> PointQ26 {
        PointQ26::from_pt_f32(self.x, self.y)
    }

    /// Executes `add` on `PointF32`.
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn add(self, rhs: Self) -> Self {
        Self {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
        }
    }

    /// Executes `sub` on `PointF32`.
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn sub(self, rhs: Self) -> Self {
        Self {
            x: self.x - rhs.x,
            y: self.y - rhs.y,
        }
    }

    /// Executes `scale` on `PointF32`.
    #[inline]
    pub fn scale(self, s: f32) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
        }
    }

    /// Executes `dot` on `PointF32`.
    #[inline]
    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y
    }

    /// Executes `cross` on `PointF32`.
    #[inline]
    pub fn cross(self, rhs: Self) -> f32 {
        self.x * rhs.y - self.y * rhs.x
    }

    /// Executes `length_sq` on `PointF32`.
    #[inline]
    pub fn length_sq(self) -> f32 {
        self.x * self.x + self.y * self.y
    }

    /// Executes `length` on `PointF32`.
    #[inline]
    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    /// Executes `dist_sq` on `PointF32`.
    #[inline]
    pub fn dist_sq(self, other: Self) -> f32 {
        self.sub(other).length_sq()
    }

    /// Executes `dist` on `PointF32`.
    #[inline]
    pub fn dist(self, other: Self) -> f32 {
        self.dist_sq(other).sqrt()
    }

    /// Executes `normalized` on `PointF32`.
    #[inline]
    pub fn normalized(self) -> Self {
        let len = self.length();
        if len > 1.0e-6 && len.is_finite() {
            Self {
                x: self.x / len,
                y: self.y / len,
            }
        } else {
            Self::ZERO
        }
    }

    /// Executes `perp_ccw` on `PointF32`.
    #[inline]
    pub fn perp_ccw(self) -> Self {
        Self {
            x: -self.y,
            y: self.x,
        }
    }

    /// Executes `perp_cw` on `PointF32`.
    #[inline]
    pub fn perp_cw(self) -> Self {
        Self {
            x: self.y,
            y: -self.x,
        }
    }

    /// Executes `lerp` on `PointF32`.
    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }

    /// Executes `apply_affine_q26` on `PointF32`.
    #[inline]
    pub fn apply_affine_q26(self, xf: Affine2DQ26) -> Self {
        Self::from_q26(xf.transform_point(self.to_q26()))
    }

    /// Executes `snap_to_dpi_pt` on `PointF32`.
    #[inline]
    pub fn snap_to_dpi_pt(self, dpi: u32, half_pixel: bool) -> Self {
        let d = if dpi == 0 { 72.0 } else { dpi as f32 };
        let scale = d / 72.0;
        let px_x = (self.x * scale).round();
        let px_y = (self.y * scale).round();
        if half_pixel {
            Self {
                x: (px_x + 0.5) / scale,
                y: (px_y + 0.5) / scale,
            }
        } else {
            Self {
                x: px_x / scale,
                y: px_y / scale,
            }
        }
    }
}

/// Represents `RectF32` (rect 32) in `bezier`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF32 {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl Default for RectF32 {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl RectF32 {
    /// Constant `EMPTY` (EMPTY).
    pub const EMPTY: Self = Self {
        min_x: f32::INFINITY,
        min_y: f32::INFINITY,
        max_x: f32::NEG_INFINITY,
        max_y: f32::NEG_INFINITY,
    };

    /// Constructs `RectF32` via `from_xywh`.
    #[inline]
    pub fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        let w_pos = w.max(0.0);
        let h_pos = h.max(0.0);
        Self {
            min_x: x,
            min_y: y,
            max_x: x + w_pos,
            max_y: y + h_pos,
        }
    }

    /// Constructs `RectF32` via `from_q26`.
    #[inline]
    pub fn from_q26(r: RectQ26) -> Self {
        Self {
            min_x: r.min_x.to_pt_f32(),
            min_y: r.min_y.to_pt_f32(),
            max_x: r.max_x.to_pt_f32(),
            max_y: r.max_y.to_pt_f32(),
        }
    }

    /// Converts `RectF32` using `to_q26`.
    #[inline]
    pub fn to_q26(self) -> RectQ26 {
        if !self.is_valid() {
            return RectQ26::default();
        }
        RectQ26 {
            min_x: Q26Pt::from_pt_f32(self.min_x),
            min_y: Q26Pt::from_pt_f32(self.min_y),
            max_x: Q26Pt::from_pt_f32(self.max_x),
            max_y: Q26Pt::from_pt_f32(self.max_y),
        }
    }

    /// Returns whether `RectF32` satisfies `is_valid`.
    #[inline]
    pub fn is_valid(self) -> bool {
        self.min_x.is_finite()
            && self.min_y.is_finite()
            && self.max_x.is_finite()
            && self.max_y.is_finite()
            && self.max_x >= self.min_x
            && self.max_y >= self.min_y
    }

    /// Returns whether `RectF32` satisfies `is_empty`.
    #[inline]
    pub fn is_empty(self) -> bool {
        !self.is_valid()
            || (self.max_x - self.min_x <= 1.0e-6)
            || (self.max_y - self.min_y <= 1.0e-6)
    }

    /// Executes `width` on `RectF32`.
    #[inline]
    pub fn width(self) -> f32 {
        if self.is_valid() {
            (self.max_x - self.min_x).max(0.0)
        } else {
            0.0
        }
    }

    /// Executes `height` on `RectF32`.
    #[inline]
    pub fn height(self) -> f32 {
        if self.is_valid() {
            (self.max_y - self.min_y).max(0.0)
        } else {
            0.0
        }
    }

    /// Executes `center` on `RectF32`.
    #[inline]
    pub fn center(self) -> PointF32 {
        if self.is_valid() {
            PointF32::new(
                0.5 * (self.min_x + self.max_x),
                0.5 * (self.min_y + self.max_y),
            )
        } else {
            PointF32::ZERO
        }
    }

    /// Executes `include_point` on `RectF32`.
    #[inline]
    pub fn include_point(&mut self, p: PointF32) {
        if !p.x.is_finite() || !p.y.is_finite() {
            return;
        }
        if p.x < self.min_x {
            self.min_x = p.x;
        }
        if p.x > self.max_x {
            self.max_x = p.x;
        }
        if p.y < self.min_y {
            self.min_y = p.y;
        }
        if p.y > self.max_y {
            self.max_y = p.y;
        }
    }

    /// Executes `union` on `RectF32`.
    #[inline]
    pub fn union(self, other: Self) -> Self {
        if !self.is_valid() {
            return other;
        }
        if !other.is_valid() {
            return self;
        }
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    /// Executes `intersection` on `RectF32`.
    #[inline]
    pub fn intersection(self, other: Self) -> Option<Self> {
        if !self.is_valid() || !other.is_valid() {
            return None;
        }
        let ix0 = self.min_x.max(other.min_x);
        let iy0 = self.min_y.max(other.min_y);
        let ix1 = self.max_x.min(other.max_x);
        let iy1 = self.max_y.min(other.max_y);
        if ix1 >= ix0 && iy1 >= iy0 {
            Some(Self {
                min_x: ix0,
                min_y: iy0,
                max_x: ix1,
                max_y: iy1,
            })
        } else {
            None
        }
    }

    /// Executes `expand` on `RectF32`.
    #[inline]
    pub fn expand(self, margin: f32) -> Self {
        if !self.is_valid() {
            return self;
        }
        let nx0 = self.min_x - margin;
        let ny0 = self.min_y - margin;
        let nx1 = self.max_x + margin;
        let ny1 = self.max_y + margin;
        if nx1 < nx0 || ny1 < ny0 {
            let c = self.center();
            Self::from_xywh(c.x, c.y, 0.0, 0.0)
        } else {
            Self {
                min_x: nx0,
                min_y: ny0,
                max_x: nx1,
                max_y: ny1,
            }
        }
    }

    /// Executes `inset_ltrb` on `RectF32`.
    #[inline]
    pub fn inset_ltrb(self, left: f32, top: f32, right: f32, bottom: f32) -> Self {
        if !self.is_valid() {
            return self;
        }
        let nx0 = self.min_x + left;
        let ny0 = self.min_y + top;
        let nx1 = (self.max_x - right).max(nx0);
        let ny1 = (self.max_y - bottom).max(ny0);
        Self {
            min_x: nx0,
            min_y: ny0,
            max_x: nx1,
            max_y: ny1,
        }
    }

    /// Executes `contains` on `RectF32`.
    #[inline]
    pub fn contains(self, p: PointF32) -> bool {
        self.is_valid()
            && p.x >= self.min_x
            && p.x <= self.max_x
            && p.y >= self.min_y
            && p.y <= self.max_y
    }
}

/// Enumerates `PathVerb` variants for `bezier`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathVerb {
    MoveTo(PointF32),
    LineTo(PointF32),
    QuadTo {
        ctrl: PointF32,
        to: PointF32,
    },
    CubicTo {
        ctrl1: PointF32,
        ctrl2: PointF32,
        to: PointF32,
    },
    Close,
}

/// Represents `CubicSegment` (cubic segment) in `bezier`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicSegment {
    pub p0: PointF32,
    pub p1: PointF32,
    pub p2: PointF32,
    pub p3: PointF32,
}

impl CubicSegment {
    /// Creates a new `CubicSegment` instance.
    #[inline]
    pub const fn new(p0: PointF32, p1: PointF32, p2: PointF32, p3: PointF32) -> Self {
        Self { p0, p1, p2, p3 }
    }

    /// Constructs `CubicSegment` via `from_line`.
    #[inline]
    pub fn from_line(p0: PointF32, p1: PointF32) -> Self {
        Self {
            p0,
            p1: p0.lerp(p1, 1.0 / 3.0),
            p2: p0.lerp(p1, 2.0 / 3.0),
            p3: p1,
        }
    }

    /// Constructs `CubicSegment` via `from_quad`.
    #[inline]
    pub fn from_quad(p0: PointF32, ctrl: PointF32, p2: PointF32) -> Self {
        let c1 = PointF32::new(
            p0.x + (2.0 / 3.0) * (ctrl.x - p0.x),
            p0.y + (2.0 / 3.0) * (ctrl.y - p0.y),
        );
        let c2 = PointF32::new(
            p2.x + (2.0 / 3.0) * (ctrl.x - p2.x),
            p2.y + (2.0 / 3.0) * (ctrl.y - p2.y),
        );
        Self {
            p0,
            p1: c1,
            p2: c2,
            p3: p2,
        }
    }

    /// Executes `eval` on `CubicSegment`.
    #[inline]
    pub fn eval(&self, t: f32) -> PointF32 {
        let u = 1.0 - t;
        let uu = u * u;
        let tt = t * t;
        let w0 = uu * u;
        let w1 = 3.0 * uu * t;
        let w2 = 3.0 * u * tt;
        let w3 = tt * t;
        PointF32::new(
            w0 * self.p0.x + w1 * self.p1.x + w2 * self.p2.x + w3 * self.p3.x,
            w0 * self.p0.y + w1 * self.p1.y + w2 * self.p2.y + w3 * self.p3.y,
        )
    }

    /// Executes `derivative` on `CubicSegment`.
    #[inline]
    pub fn derivative(&self, t: f32) -> PointF32 {
        let u = 1.0 - t;
        let d0 = self.p1.sub(self.p0);
        let d1 = self.p2.sub(self.p1);
        let d2 = self.p3.sub(self.p2);
        let w0 = 3.0 * u * u;
        let w1 = 6.0 * u * t;
        let w2 = 3.0 * t * t;
        PointF32::new(
            w0 * d0.x + w1 * d1.x + w2 * d2.x,
            w0 * d0.y + w1 * d1.y + w2 * d2.y,
        )
    }

    /// Executes `second_derivative` on `CubicSegment`.
    #[inline]
    pub fn second_derivative(&self, t: f32) -> PointF32 {
        let u = 1.0 - t;
        let dd0 = self.p2.sub(self.p1.scale(2.0)).add(self.p0);
        let dd1 = self.p3.sub(self.p2.scale(2.0)).add(self.p1);
        PointF32::new(6.0 * (u * dd0.x + t * dd1.x), 6.0 * (u * dd0.y + t * dd1.y))
    }

    /// Executes `tangent_unit` on `CubicSegment`.
    #[inline]
    pub fn tangent_unit(&self, t: f32) -> PointF32 {
        let d = self.derivative(t);
        if d.length_sq() > 1.0e-10 {
            d.normalized()
        } else {
            self.p3.sub(self.p0).normalized()
        }
    }

    /// Executes `split_at` on `CubicSegment`.
    #[inline]
    pub fn split_at(&self, t: f32) -> (Self, Self) {
        let p01 = self.p0.lerp(self.p1, t);
        let p12 = self.p1.lerp(self.p2, t);
        let p23 = self.p2.lerp(self.p3, t);
        let p012 = p01.lerp(p12, t);
        let p123 = p12.lerp(p23, t);
        let mid = p012.lerp(p123, t);
        (
            Self::new(self.p0, p01, p012, mid),
            Self::new(mid, p123, p23, self.p3),
        )
    }

    /// Executes `subsegment` on `CubicSegment`.
    pub fn subsegment(&self, t0: f32, t1: f32) -> Self {
        let a = t0.clamp(0.0, 1.0);
        let b = t1.clamp(0.0, 1.0);
        if (b - a).abs() <= 1.0e-6 {
            let p = self.eval(a);
            return Self::new(p, p, p, p);
        }
        let (_, right) = self.split_at(a);
        let rem = 1.0 - a;
        if rem <= 1.0e-6 {
            return right;
        }
        let local_t = ((b - a) / rem).clamp(0.0, 1.0);
        let (sub, _) = right.split_at(local_t);
        sub
    }

    /// Executes `exact_tight_bbox` on `CubicSegment`.
    pub fn exact_tight_bbox(&self) -> RectF32 {
        let mut rect = RectF32::EMPTY;
        rect.include_point(self.p0);
        rect.include_point(self.p3);

        for axis in 0..2 {
            let (v0, v1, v2, v3) = if axis == 0 {
                (
                    self.p0.x as f64,
                    self.p1.x as f64,
                    self.p2.x as f64,
                    self.p3.x as f64,
                )
            } else {
                (
                    self.p0.y as f64,
                    self.p1.y as f64,
                    self.p2.y as f64,
                    self.p3.y as f64,
                )
            };
            let a = -v0 + 3.0 * v1 - 3.0 * v2 + v3;
            let b = 2.0 * (v0 - 2.0 * v1 + v2);
            let c = v1 - v0;

            if a.abs() < 1.0e-12 {
                if b.abs() > 1.0e-12 {
                    let t = -c / b;
                    if t > 0.0 && t < 1.0 {
                        rect.include_point(self.eval(t as f32));
                    }
                }
            } else {
                let disc = b * b - 4.0 * a * c;
                if disc >= 0.0 {
                    let root = disc.sqrt();
                    let q = if b >= 0.0 {
                        -0.5 * (b + root)
                    } else {
                        -0.5 * (b - root)
                    };
                    if q.abs() > 1.0e-15 {
                        let t1 = q / a;
                        let t2 = c / q;
                        if t1 > 0.0 && t1 < 1.0 {
                            rect.include_point(self.eval(t1 as f32));
                        }
                        if t2 > 0.0 && t2 < 1.0 {
                            rect.include_point(self.eval(t2 as f32));
                        }
                    } else {
                        let t = -0.5 * b / a;
                        if t > 0.0 && t < 1.0 {
                            rect.include_point(self.eval(t as f32));
                        }
                    }
                }
            }
        }
        rect
    }

    /// Executes `flatness_sq` on `CubicSegment`.
    #[inline]
    pub fn flatness_sq(&self) -> f32 {
        let ux = 3.0 * self.p1.x - 2.0 * self.p0.x - self.p3.x;
        let uy = 3.0 * self.p1.y - 2.0 * self.p0.y - self.p3.y;
        let vx = 3.0 * self.p2.x - 2.0 * self.p3.x - self.p0.x;
        let vy = 3.0 * self.p2.y - 2.0 * self.p3.y - self.p0.y;
        let mx = (ux * ux).max(vx * vx);
        let my = (uy * uy).max(vy * vy);
        (mx + my) * (1.0 / 16.0)
    }

    /// Executes `arc_length_gauss5` on `CubicSegment`.
    pub fn arc_length_gauss5(&self) -> f32 {
        const ABSCISSAE: [f32; 5] = [0.046_910_08, 0.230_765_34, 0.5, 0.769_234_66, 0.953_089_9];
        const WEIGHTS: [f32; 5] = [
            0.118_463_44,
            0.239_314_33,
            0.284_444_45,
            0.239_314_33,
            0.118_463_44,
        ];
        let mut sum = 0.0f32;
        for i in 0..5 {
            let d = self.derivative(ABSCISSAE[i]);
            sum += WEIGHTS[i] * d.length();
        }
        sum
    }

    /// Executes `flatten_into` on `CubicSegment`.
    pub fn flatten_into(&self, tol_sq: f32, depth: u8, out: &mut Vec<PointF32>) {
        if depth >= 12 || self.flatness_sq() <= tol_sq {
            out.push(self.p3);
            return;
        }
        let (left, right) = self.split_at(0.5);
        left.flatten_into(tol_sq, depth + 1, out);
        right.flatten_into(tol_sq, depth + 1, out);
    }
}

/// Represents `SubpathPolyline` (subpath polyline) in `bezier`.
#[derive(Debug, Clone, PartialEq)]
pub struct SubpathPolyline {
    pub points: Vec<PointF32>,
    pub closed: bool,
}

impl SubpathPolyline {
    /// Executes `bounds` on `SubpathPolyline`.
    pub fn bounds(&self) -> RectF32 {
        let mut r = RectF32::EMPTY;
        for &p in &self.points {
            r.include_point(p);
        }
        r
    }

    /// Executes `perimeter` on `SubpathPolyline`.
    pub fn perimeter(&self) -> f32 {
        if self.points.len() < 2 {
            return 0.0;
        }
        let mut len = 0.0f32;
        for i in 0..(self.points.len() - 1) {
            len += self.points[i].dist(self.points[i + 1]);
        }
        if self.closed {
            len += self.points[self.points.len() - 1].dist(self.points[0]);
        }
        len
    }
}

/// Represents `ArcLengthSample` (arc length sample) in `bezier`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcLengthSample {
    pub distance_pt: f32,
    pub point: PointF32,
    pub tangent: PointF32,
}

/// Represents `PathArcLengthTable` (path arc length table) in `bezier`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PathArcLengthTable {
    pub samples: Vec<ArcLengthSample>,
    pub total_length_pt: f32,
}

impl PathArcLengthTable {
    /// Executes `point_and_tangent_at_distance` on `PathArcLengthTable`.
    pub fn point_and_tangent_at_distance(&self, s: f32) -> (PointF32, PointF32) {
        if self.samples.is_empty() {
            return (PointF32::ZERO, PointF32::new(1.0, 0.0));
        }
        if self.samples.len() == 1 || s <= 0.0 {
            let first = self.samples[0];
            return (first.point, first.tangent);
        }
        if s >= self.total_length_pt {
            let last = self.samples[self.samples.len() - 1];
            return (last.point, last.tangent);
        }
        let idx = match self
            .samples
            .binary_search_by(|probe| probe.distance_pt.total_cmp(&s))
        {
            Ok(exact) => return (self.samples[exact].point, self.samples[exact].tangent),
            Err(ins) => ins.clamp(1, self.samples.len() - 1),
        };
        let a = self.samples[idx - 1];
        let b = self.samples[idx];
        let span = (b.distance_pt - a.distance_pt).max(1.0e-6);
        let u = ((s - a.distance_pt) / span).clamp(0.0, 1.0);
        let pt = a.point.lerp(b.point, u);
        let tan = a.tangent.lerp(b.tangent, u).normalized();
        (
            pt,
            if tan.length_sq() > 0.1 {
                tan
            } else {
                a.tangent
            },
        )
    }

    /// Executes `point_and_tangent_at_fraction` on `PathArcLengthTable`.
    #[inline]
    pub fn point_and_tangent_at_fraction(&self, u: f32) -> (PointF32, PointF32) {
        self.point_and_tangent_at_distance(u.clamp(0.0, 1.0) * self.total_length_pt)
    }
}

/// Represents `BezierPath` (bezier path) in `bezier`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BezierPath {
    pub verbs: Vec<PathVerb>,
}

impl BezierPath {
    /// Creates a new `BezierPath` instance.
    #[inline]
    pub fn new() -> Self {
        Self { verbs: Vec::new() }
    }

    /// Executes `with_capacity` on `BezierPath`.
    #[inline]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            verbs: Vec::with_capacity(cap),
        }
    }

    /// Returns whether `BezierPath` satisfies `is_empty`.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    /// Executes `verb_count` on `BezierPath`.
    #[inline]
    pub fn verb_count(&self) -> usize {
        self.verbs.len()
    }

    /// Executes `move_to` on `BezierPath`.
    #[inline]
    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.verbs.push(PathVerb::MoveTo(PointF32::new(x, y)));
        self
    }

    /// Executes `move_to_pt` on `BezierPath`.
    #[inline]
    pub fn move_to_pt(&mut self, p: PointF32) -> &mut Self {
        self.verbs.push(PathVerb::MoveTo(p));
        self
    }

    /// Executes `line_to` on `BezierPath`.
    #[inline]
    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.verbs.push(PathVerb::LineTo(PointF32::new(x, y)));
        self
    }

    /// Executes `line_to_pt` on `BezierPath`.
    #[inline]
    pub fn line_to_pt(&mut self, p: PointF32) -> &mut Self {
        self.verbs.push(PathVerb::LineTo(p));
        self
    }

    /// Executes `quad_to` on `BezierPath`.
    #[inline]
    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        self.verbs.push(PathVerb::QuadTo {
            ctrl: PointF32::new(cx, cy),
            to: PointF32::new(x, y),
        });
        self
    }

    /// Executes `cubic_to` on `BezierPath`.
    #[inline]
    pub fn cubic_to(
        &mut self,
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    ) -> &mut Self {
        self.verbs.push(PathVerb::CubicTo {
            ctrl1: PointF32::new(c1x, c1y),
            ctrl2: PointF32::new(c2x, c2y),
            to: PointF32::new(x, y),
        });
        self
    }

    /// Executes `cubic_to_pts` on `BezierPath`.
    #[inline]
    pub fn cubic_to_pts(&mut self, ctrl1: PointF32, ctrl2: PointF32, to: PointF32) -> &mut Self {
        self.verbs.push(PathVerb::CubicTo { ctrl1, ctrl2, to });
        self
    }

    /// Executes `close` on `BezierPath`.
    #[inline]
    pub fn close(&mut self) -> &mut Self {
        self.verbs.push(PathVerb::Close);
        self
    }

    /// Executes `append_path` on `BezierPath`.
    pub fn append_path(&mut self, other: &Self) -> &mut Self {
        self.verbs.extend_from_slice(&other.verbs);
        self
    }

    /// Executes `current_point` on `BezierPath`.
    pub fn current_point(&self) -> PointF32 {
        let mut subpath_start = PointF32::ZERO;
        let mut cur = PointF32::ZERO;
        for &v in &self.verbs {
            match v {
                PathVerb::MoveTo(p) => {
                    subpath_start = p;
                    cur = p;
                }
                PathVerb::LineTo(p)
                | PathVerb::QuadTo { to: p, .. }
                | PathVerb::CubicTo { to: p, .. } => {
                    cur = p;
                }
                PathVerb::Close => {
                    cur = subpath_start;
                }
            }
        }
        cur
    }

    /// Executes `arc_svg` on `BezierPath`.
    pub fn arc_svg(
        &mut self,
        mut rx: f32,
        mut ry: f32,
        x_axis_rotation_deg: f32,
        large_arc: bool,
        sweep: bool,
        end: PointF32,
    ) -> &mut Self {
        let start = self.current_point();
        if start.dist_sq(end) <= 1.0e-10 {
            return self;
        }
        rx = rx.abs();
        ry = ry.abs();
        if rx <= 1.0e-6 || ry <= 1.0e-6 {
            return self.line_to_pt(end);
        }

        let phi = x_axis_rotation_deg.to_radians();
        let (sin_phi, cos_phi) = phi.sin_cos();

        let dx2 = 0.5 * (start.x - end.x);
        let dy2 = 0.5 * (start.y - end.y);
        let x1p = cos_phi * dx2 + sin_phi * dy2;
        let y1p = -sin_phi * dx2 + cos_phi * dy2;

        let rx_sq = rx * rx;
        let ry_sq = ry * ry;
        let x1p_sq = x1p * x1p;
        let y1p_sq = y1p * y1p;

        let lambda = x1p_sq / rx_sq + y1p_sq / ry_sq;
        if lambda > 1.0 {
            let root = lambda.sqrt();
            rx *= root;
            ry *= root;
        }

        let rx_sq = rx * rx;
        let ry_sq = ry * ry;
        let num = (rx_sq * ry_sq - rx_sq * y1p_sq - ry_sq * x1p_sq).max(0.0);
        let den = (rx_sq * y1p_sq + ry_sq * x1p_sq).max(1.0e-12);
        let sign = if large_arc == sweep { -1.0 } else { 1.0 };
        let coef = sign * (num / den).sqrt();

        let cxp = coef * ((rx * y1p) / ry);
        let cyp = coef * (-(ry * x1p) / rx);

        let cx = cos_phi * cxp - sin_phi * cyp + 0.5 * (start.x + end.x);
        let cy = sin_phi * cxp + cos_phi * cyp + 0.5 * (start.y + end.y);

        let vec_angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
            let dot = ux * vx + uy * vy;
            let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy))
                .sqrt()
                .max(1.0e-12);
            let cos_a = (dot / len).clamp(-1.0, 1.0);
            let ang = cos_a.acos();
            if ux * vy - uy * vx < 0.0 {
                -ang
            } else {
                ang
            }
        };

        let ux = (x1p - cxp) / rx;
        let uy = (y1p - cyp) / ry;
        let vx = (-x1p - cxp) / rx;
        let vy = (-y1p - cyp) / ry;

        let theta1 = vec_angle(1.0, 0.0, ux, uy);
        let mut dtheta = vec_angle(ux, uy, vx, vy);
        if !sweep && dtheta > 0.0 {
            dtheta -= TAU;
        } else if sweep && dtheta < 0.0 {
            dtheta += TAU;
        }

        let seg_count = ((dtheta.abs() / FRAC_PI_2).ceil() as usize).max(1);
        let step = dtheta / (seg_count as f32);
        let alpha = (4.0 / 3.0) * (0.25 * step).tan();

        let map_unit = |x: f32, y: f32| -> PointF32 {
            let sx = x * rx;
            let sy = y * ry;
            PointF32::new(
                cos_phi * sx - sin_phi * sy + cx,
                sin_phi * sx + cos_phi * sy + cy,
            )
        };
        let map_deriv = |dx: f32, dy: f32| -> PointF32 {
            let sx = dx * rx;
            let sy = dy * ry;
            PointF32::new(cos_phi * sx - sin_phi * sy, sin_phi * sx + cos_phi * sy)
        };

        for i in 0..seg_count {
            let a0 = theta1 + (i as f32) * step;
            let a1 = a0 + step;
            let (s0, c0) = a0.sin_cos();
            let (s1, c1) = a1.sin_cos();

            let p0 = map_unit(c0, s0);
            let p3 = if i + 1 == seg_count {
                end
            } else {
                map_unit(c1, s1)
            };
            let t0 = map_deriv(-s0, c0);
            let t1 = map_deriv(-s1, c1);
            let c_pt1 = p0.add(t0.scale(alpha));
            let c_pt2 = p3.sub(t1.scale(alpha));
            self.cubic_to_pts(c_pt1, c_pt2, p3);
        }
        self
    }

    /// Executes `rect` on `BezierPath`.
    pub fn rect(r: RectF32) -> Self {
        let mut p = Self::with_capacity(5);
        if !r.is_valid() {
            return p;
        }
        p.move_to(r.min_x, r.min_y)
            .line_to(r.max_x, r.min_y)
            .line_to(r.max_x, r.max_y)
            .line_to(r.min_x, r.max_y)
            .close();
        p
    }

    /// Executes `rounded_rect` on `BezierPath`.
    pub fn rounded_rect(r: RectF32, radius_pt: f32) -> Self {
        if !r.is_valid() {
            return Self::new();
        }
        let max_r = 0.5 * r.width().min(r.height());
        let rad = radius_pt.clamp(0.0, max_r);
        if rad <= 1.0e-4 {
            return Self::rect(r);
        }
        let k = rad * KAPPA_CIRCLE_CUBIC;
        let x0 = r.min_x;
        let y0 = r.min_y;
        let x1 = r.max_x;
        let y1 = r.max_y;

        let mut p = Self::with_capacity(10);
        p.move_to(x0 + rad, y0)
            .line_to(x1 - rad, y0)
            .cubic_to(x1 - rad + k, y0, x1, y0 + rad - k, x1, y0 + rad)
            .line_to(x1, y1 - rad)
            .cubic_to(x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1)
            .line_to(x0 + rad, y1)
            .cubic_to(x0 + rad - k, y1, x0, y1 - rad + k, x0, y1 - rad)
            .line_to(x0, y0 + rad)
            .cubic_to(x0, y0 + rad - k, x0 + rad - k, y0, x0 + rad, y0)
            .close();
        p
    }

    /// Executes `ellipse` on `BezierPath`.
    pub fn ellipse(r: RectF32) -> Self {
        if !r.is_valid() {
            return Self::new();
        }
        let cx = 0.5 * (r.min_x + r.max_x);
        let cy = 0.5 * (r.min_y + r.max_y);
        let rx = 0.5 * r.width();
        let ry = 0.5 * r.height();
        let kx = rx * KAPPA_CIRCLE_CUBIC;
        let ky = ry * KAPPA_CIRCLE_CUBIC;

        let mut p = Self::with_capacity(6);
        p.move_to(cx, cy - ry)
            .cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy)
            .cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry)
            .cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy)
            .cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry)
            .close();
        p
    }

    /// Executes `circle` on `BezierPath`.
    pub fn circle(center: PointF32, radius: f32) -> Self {
        let r = radius.max(0.0);
        Self::ellipse(RectF32::from_xywh(
            center.x - r,
            center.y - r,
            2.0 * r,
            2.0 * r,
        ))
    }

    /// Constructs `BezierPath` via `from_polyline`.
    pub fn from_polyline(points: &[PointF32], closed: bool) -> Self {
        if points.is_empty() {
            return Self::new();
        }
        let mut p = Self::with_capacity(points.len() + usize::from(closed));
        p.move_to_pt(points[0]);
        for &pt in &points[1..] {
            p.line_to_pt(pt);
        }
        if closed {
            p.close();
        }
        p
    }

    /// Constructs `BezierPath` via `from_q26_polygon`.
    pub fn from_q26_polygon(points: &[PointQ26]) -> Self {
        if points.is_empty() {
            return Self::new();
        }
        let mut p = Self::with_capacity(points.len() + 1);
        p.move_to_pt(PointF32::from_q26(points[0]));
        for &pt in &points[1..] {
            p.line_to_pt(PointF32::from_q26(pt));
        }
        p.close();
        p
    }

    /// Executes `map_points` on `BezierPath`.
    pub fn map_points<F: FnMut(PointF32) -> PointF32>(&self, mut f: F) -> Self {
        let mut out = Self::with_capacity(self.verbs.len());
        for &v in &self.verbs {
            let mapped = match v {
                PathVerb::MoveTo(p) => PathVerb::MoveTo(f(p)),
                PathVerb::LineTo(p) => PathVerb::LineTo(f(p)),
                PathVerb::QuadTo { ctrl, to } => PathVerb::QuadTo {
                    ctrl: f(ctrl),
                    to: f(to),
                },
                PathVerb::CubicTo { ctrl1, ctrl2, to } => PathVerb::CubicTo {
                    ctrl1: f(ctrl1),
                    ctrl2: f(ctrl2),
                    to: f(to),
                },
                PathVerb::Close => PathVerb::Close,
            };
            out.verbs.push(mapped);
        }
        out
    }

    /// Executes `transformed_affine_q26` on `BezierPath`.
    pub fn transformed_affine_q26(&self, xf: Affine2DQ26) -> Self {
        self.map_points(|p| p.apply_affine_q26(xf))
    }

    /// Executes `translated` on `BezierPath`.
    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        self.map_points(|p| PointF32::new(p.x + dx, p.y + dy))
    }

    /// Executes `scaled_about` on `BezierPath`.
    pub fn scaled_about(&self, sx: f32, sy: f32, origin: PointF32) -> Self {
        self.map_points(|p| {
            PointF32::new(
                origin.x + (p.x - origin.x) * sx,
                origin.y + (p.y - origin.y) * sy,
            )
        })
    }

    /// Executes `rotated_deg_around` on `BezierPath`.
    pub fn rotated_deg_around(&self, deg: f32, pivot: PointF32) -> Self {
        let rad = deg.to_radians();
        let (s, c) = rad.sin_cos();
        self.map_points(|p| {
            let dx = p.x - pivot.x;
            let dy = p.y - pivot.y;
            PointF32::new(pivot.x + dx * c - dy * s, pivot.y + dx * s + dy * c)
        })
    }

    /// Executes `fit_into_rect` on `BezierPath`.
    pub fn fit_into_rect(&self, dst: RectF32) -> Self {
        let src = self.exact_bounds();
        if !src.is_valid() || !dst.is_valid() {
            return self.clone();
        }
        let sw = src.width().max(1.0e-6);
        let sh = src.height().max(1.0e-6);
        let sx = dst.width() / sw;
        let sy = dst.height() / sh;
        self.map_points(|p| {
            PointF32::new(
                dst.min_x + (p.x - src.min_x) * sx,
                dst.min_y + (p.y - src.min_y) * sy,
            )
        })
    }

    /// Executes `exact_bounds` on `BezierPath`.
    pub fn exact_bounds(&self) -> RectF32 {
        let mut bounds = RectF32::EMPTY;
        let mut start = PointF32::ZERO;
        let mut cur = PointF32::ZERO;
        let mut has_cur = false;

        for &v in &self.verbs {
            match v {
                PathVerb::MoveTo(p) => {
                    bounds.include_point(p);
                    start = p;
                    cur = p;
                    has_cur = true;
                }
                PathVerb::LineTo(p) => {
                    if !has_cur {
                        start = p;
                        has_cur = true;
                    }
                    bounds.include_point(cur);
                    bounds.include_point(p);
                    cur = p;
                }
                PathVerb::QuadTo { ctrl, to } => {
                    if !has_cur {
                        start = cur;
                        has_cur = true;
                    }
                    let cub = CubicSegment::from_quad(cur, ctrl, to);
                    bounds = bounds.union(cub.exact_tight_bbox());
                    cur = to;
                }
                PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                    if !has_cur {
                        start = cur;
                        has_cur = true;
                    }
                    let cub = CubicSegment::new(cur, ctrl1, ctrl2, to);
                    bounds = bounds.union(cub.exact_tight_bbox());
                    cur = to;
                }
                PathVerb::Close => {
                    if has_cur {
                        cur = start;
                    }
                }
            }
        }
        bounds
    }

    /// Executes `exact_bounds_q26` on `BezierPath`.
    #[inline]
    pub fn exact_bounds_q26(&self) -> RectQ26 {
        self.exact_bounds().to_q26()
    }

    /// Executes `flatten` on `BezierPath`.
    pub fn flatten(&self, tolerance_pt: f32) -> Vec<SubpathPolyline> {
        let tol = tolerance_pt.max(0.05);
        let tol_sq = tol * tol;
        let mut subpaths = Vec::new();
        let mut current_pts: Vec<PointF32> = Vec::new();
        let mut start = PointF32::ZERO;
        let mut cur = PointF32::ZERO;

        let flush_open = |pts: &mut Vec<PointF32>, out: &mut Vec<SubpathPolyline>| {
            if pts.len() >= 2 {
                out.push(SubpathPolyline {
                    points: std::mem::take(pts),
                    closed: false,
                });
            } else {
                pts.clear();
            }
        };

        for &v in &self.verbs {
            match v {
                PathVerb::MoveTo(p) => {
                    flush_open(&mut current_pts, &mut subpaths);
                    start = p;
                    cur = p;
                    current_pts.push(p);
                }
                PathVerb::LineTo(p) => {
                    if current_pts.is_empty() {
                        start = cur;
                        current_pts.push(cur);
                    }
                    if current_pts
                        .last()
                        .is_none_or(|last| last.dist_sq(p) > 1.0e-8)
                    {
                        current_pts.push(p);
                    }
                    cur = p;
                }
                PathVerb::QuadTo { ctrl, to } => {
                    if current_pts.is_empty() {
                        start = cur;
                        current_pts.push(cur);
                    }
                    let cub = CubicSegment::from_quad(cur, ctrl, to);
                    cub.flatten_into(tol_sq, 0, &mut current_pts);
                    cur = to;
                }
                PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                    if current_pts.is_empty() {
                        start = cur;
                        current_pts.push(cur);
                    }
                    let cub = CubicSegment::new(cur, ctrl1, ctrl2, to);
                    cub.flatten_into(tol_sq, 0, &mut current_pts);
                    cur = to;
                }
                PathVerb::Close => {
                    if current_pts.len() >= 2 {
                        if let Some(last) = current_pts.last() {
                            if last.dist_sq(start) <= 1.0e-6 {
                                current_pts.pop();
                            }
                        }
                        if current_pts.len() >= 2 {
                            subpaths.push(SubpathPolyline {
                                points: std::mem::take(&mut current_pts),
                                closed: true,
                            });
                        } else {
                            current_pts.clear();
                        }
                    } else {
                        current_pts.clear();
                    }
                    cur = start;
                }
            }
        }
        flush_open(&mut current_pts, &mut subpaths);
        subpaths
    }

    /// Executes `flatten_primary_closed_q26` on `BezierPath`.
    pub fn flatten_primary_closed_q26(&self, tolerance_pt: f32) -> Vec<PointQ26> {
        let subs = self.flatten(tolerance_pt);
        let chosen = subs
            .iter()
            .filter(|s| s.closed || s.points.len() >= 3)
            .max_by(|a, b| a.perimeter().total_cmp(&b.perimeter()));
        match chosen {
            Some(sp) => sp.points.iter().map(|p| p.to_q26()).collect(),
            None => Vec::new(),
        }
    }

    /// Executes `arc_length_table` on `BezierPath`.
    pub fn arc_length_table(&self, steps_per_curve: usize) -> PathArcLengthTable {
        let steps = steps_per_curve.clamp(4, 128);
        let mut samples = Vec::new();
        let mut cum = 0.0f32;
        let mut start = PointF32::ZERO;
        let mut cur = PointF32::ZERO;
        let mut initialized = false;

        let push_seg = |seg: CubicSegment,
                        n_steps: usize,
                        cum_dist: &mut f32,
                        out: &mut Vec<ArcLengthSample>| {
            if out.is_empty() {
                out.push(ArcLengthSample {
                    distance_pt: 0.0,
                    point: seg.p0,
                    tangent: seg.tangent_unit(0.0),
                });
            }
            let mut prev = seg.p0;
            for step_i in 1..=n_steps {
                let t = (step_i as f32) / (n_steps as f32);
                let pt = seg.eval(t);
                *cum_dist += prev.dist(pt);
                out.push(ArcLengthSample {
                    distance_pt: *cum_dist,
                    point: pt,
                    tangent: seg.tangent_unit(t),
                });
                prev = pt;
            }
        };

        for &v in &self.verbs {
            match v {
                PathVerb::MoveTo(p) => {
                    start = p;
                    cur = p;
                    initialized = true;
                }
                PathVerb::LineTo(p) => {
                    if !initialized {
                        start = cur;
                        initialized = true;
                    }
                    push_seg(CubicSegment::from_line(cur, p), 1, &mut cum, &mut samples);
                    cur = p;
                }
                PathVerb::QuadTo { ctrl, to } => {
                    if !initialized {
                        start = cur;
                        initialized = true;
                    }
                    push_seg(
                        CubicSegment::from_quad(cur, ctrl, to),
                        steps,
                        &mut cum,
                        &mut samples,
                    );
                    cur = to;
                }
                PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                    if !initialized {
                        start = cur;
                        initialized = true;
                    }
                    push_seg(
                        CubicSegment::new(cur, ctrl1, ctrl2, to),
                        steps,
                        &mut cum,
                        &mut samples,
                    );
                    cur = to;
                }
                PathVerb::Close => {
                    if initialized && cur.dist_sq(start) > 1.0e-8 {
                        push_seg(
                            CubicSegment::from_line(cur, start),
                            1,
                            &mut cum,
                            &mut samples,
                        );
                    }
                    cur = start;
                }
            }
        }

        PathArcLengthTable {
            samples,
            total_length_pt: cum,
        }
    }

    /// Executes `total_arc_length` on `BezierPath`.
    pub fn total_arc_length(&self) -> f32 {
        let mut sum = 0.0f32;
        let mut start = PointF32::ZERO;
        let mut cur = PointF32::ZERO;
        let mut has_cur = false;
        for &v in &self.verbs {
            match v {
                PathVerb::MoveTo(p) => {
                    start = p;
                    cur = p;
                    has_cur = true;
                }
                PathVerb::LineTo(p) => {
                    if has_cur {
                        sum += cur.dist(p);
                    }
                    cur = p;
                    has_cur = true;
                }
                PathVerb::QuadTo { ctrl, to } => {
                    let cub = CubicSegment::from_quad(cur, ctrl, to);
                    sum += cub.arc_length_gauss5();
                    cur = to;
                    has_cur = true;
                }
                PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                    let cub = CubicSegment::new(cur, ctrl1, ctrl2, to);
                    sum += cub.arc_length_gauss5();
                    cur = to;
                    has_cur = true;
                }
                PathVerb::Close => {
                    if has_cur {
                        sum += cur.dist(start);
                        cur = start;
                    }
                }
            }
        }
        sum
    }

    /// Converts `BezierPath` using `to_svg_d`.
    pub fn to_svg_d(&self, precision: u8) -> String {
        let mut out = String::with_capacity(self.verbs.len() * 18);
        let prec = (precision as usize).min(4);
        let write_num = |buf: &mut String, val: f32| {
            let clean = if val.abs() < 1.0e-5 { 0.0 } else { val };
            let start_len = buf.len();
            let _ = write!(buf, "{:.*}", prec, clean);
            if prec > 0 && buf[start_len..].contains('.') {
                while buf.ends_with('0') {
                    buf.pop();
                }
                if buf.ends_with('.') {
                    buf.pop();
                }
            }
        };

        for (i, &v) in self.verbs.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            match v {
                PathVerb::MoveTo(p) => {
                    out.push('M');
                    write_num(&mut out, p.x);
                    out.push(' ');
                    write_num(&mut out, p.y);
                }
                PathVerb::LineTo(p) => {
                    out.push('L');
                    write_num(&mut out, p.x);
                    out.push(' ');
                    write_num(&mut out, p.y);
                }
                PathVerb::QuadTo { ctrl, to } => {
                    out.push('Q');
                    write_num(&mut out, ctrl.x);
                    out.push(' ');
                    write_num(&mut out, ctrl.y);
                    out.push(' ');
                    write_num(&mut out, to.x);
                    out.push(' ');
                    write_num(&mut out, to.y);
                }
                PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                    out.push('C');
                    write_num(&mut out, ctrl1.x);
                    out.push(' ');
                    write_num(&mut out, ctrl1.y);
                    out.push(' ');
                    write_num(&mut out, ctrl2.x);
                    out.push(' ');
                    write_num(&mut out, ctrl2.y);
                    out.push(' ');
                    write_num(&mut out, to.x);
                    out.push(' ');
                    write_num(&mut out, to.y);
                }
                PathVerb::Close => {
                    out.push('Z');
                }
            }
        }
        out
    }

    /// Converts `BezierPath` using `to_pixel_snapped_svg_d`.
    pub fn to_pixel_snapped_svg_d(&self, dpi: u32, half_pixel_stroke: bool) -> String {
        let snapped = self.map_points(|p| p.snap_to_dpi_pt(dpi, half_pixel_stroke));
        snapped.to_svg_d(2)
    }

    /// Executes `parse_svg_d` on `BezierPath`.
    pub fn parse_svg_d(input: &str) -> Result<Self, DrawableError> {
        let bytes = input.as_bytes();
        let mut pos = 0usize;
        let mut path = Self::new();
        let mut cur = PointF32::ZERO;
        let mut subpath_start = PointF32::ZERO;
        let mut prev_cubic_ctrl: Option<PointF32> = None;
        let mut prev_quad_ctrl: Option<PointF32> = None;
        let mut active_cmd: Option<u8> = None;

        let skip_sep = |p: &mut usize| {
            while *p < bytes.len() {
                let b = bytes[*p];
                if b.is_ascii_whitespace() || b == b',' {
                    *p += 1;
                } else {
                    break;
                }
            }
        };

        let parse_number = |p: &mut usize| -> Result<f32, DrawableError> {
            skip_sep(p);
            let start_idx = *p;
            if start_idx >= bytes.len() {
                return Err(DrawableError::InvalidNumericToken { offset: start_idx });
            }
            if bytes[*p] == b'+' || bytes[*p] == b'-' {
                *p += 1;
            }
            let mut saw_digit = false;
            while *p < bytes.len() && bytes[*p].is_ascii_digit() {
                saw_digit = true;
                *p += 1;
            }
            if *p < bytes.len() && bytes[*p] == b'.' {
                *p += 1;
                while *p < bytes.len() && bytes[*p].is_ascii_digit() {
                    saw_digit = true;
                    *p += 1;
                }
            }
            if !saw_digit {
                return Err(DrawableError::InvalidNumericToken { offset: start_idx });
            }
            if *p < bytes.len() && (bytes[*p] == b'e' || bytes[*p] == b'E') {
                let exp_pos = *p;
                *p += 1;
                if *p < bytes.len() && (bytes[*p] == b'+' || bytes[*p] == b'-') {
                    *p += 1;
                }
                let mut exp_digits = false;
                while *p < bytes.len() && bytes[*p].is_ascii_digit() {
                    exp_digits = true;
                    *p += 1;
                }
                if !exp_digits {
                    *p = exp_pos;
                }
            }
            let token = std::str::from_utf8(&bytes[start_idx..*p])
                .map_err(|_| DrawableError::InvalidNumericToken { offset: start_idx })?;
            token
                .parse::<f32>()
                .map_err(|_| DrawableError::InvalidNumericToken { offset: start_idx })
        };

        let parse_flag = |p: &mut usize| -> Result<bool, DrawableError> {
            skip_sep(p);
            if *p >= bytes.len() {
                return Err(DrawableError::InvalidNumericToken { offset: *p });
            }
            match bytes[*p] {
                b'0' => {
                    *p += 1;
                    Ok(false)
                }
                b'1' => {
                    *p += 1;
                    Ok(true)
                }
                _ => Err(DrawableError::SyntaxError {
                    offset: *p,
                    message: "expected 0 or 1 SVG arc flag",
                }),
            }
        };

        loop {
            skip_sep(&mut pos);
            if pos >= bytes.len() {
                break;
            }
            let b = bytes[pos];
            let cmd = if b.is_ascii_alphabetic() {
                pos += 1;
                active_cmd = Some(b);
                b
            } else {
                match active_cmd {
                    Some(c) => c,
                    None => {
                        return Err(DrawableError::SyntaxError {
                            offset: pos,
                            message: "SVG path must begin with MoveTo command",
                        })
                    }
                }
            };

            match cmd {
                b'M' | b'm' => {
                    let mut x = parse_number(&mut pos)?;
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b'm' {
                        x += cur.x;
                        y += cur.y;
                    }
                    let pt = PointF32::new(x, y);
                    path.move_to_pt(pt);
                    cur = pt;
                    subpath_start = pt;
                    prev_cubic_ctrl = None;
                    prev_quad_ctrl = None;
                    active_cmd = Some(if cmd == b'm' { b'l' } else { b'L' });
                }
                b'L' | b'l' => {
                    let mut x = parse_number(&mut pos)?;
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b'l' {
                        x += cur.x;
                        y += cur.y;
                    }
                    let pt = PointF32::new(x, y);
                    path.line_to_pt(pt);
                    cur = pt;
                    prev_cubic_ctrl = None;
                    prev_quad_ctrl = None;
                }
                b'H' | b'h' => {
                    let mut x = parse_number(&mut pos)?;
                    if cmd == b'h' {
                        x += cur.x;
                    }
                    let pt = PointF32::new(x, cur.y);
                    path.line_to_pt(pt);
                    cur = pt;
                    prev_cubic_ctrl = None;
                    prev_quad_ctrl = None;
                }
                b'V' | b'v' => {
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b'v' {
                        y += cur.y;
                    }
                    let pt = PointF32::new(cur.x, y);
                    path.line_to_pt(pt);
                    cur = pt;
                    prev_cubic_ctrl = None;
                    prev_quad_ctrl = None;
                }
                b'Q' | b'q' => {
                    let mut cx = parse_number(&mut pos)?;
                    let mut cy = parse_number(&mut pos)?;
                    let mut x = parse_number(&mut pos)?;
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b'q' {
                        cx += cur.x;
                        cy += cur.y;
                        x += cur.x;
                        y += cur.y;
                    }
                    path.quad_to(cx, cy, x, y);
                    prev_quad_ctrl = Some(PointF32::new(cx, cy));
                    prev_cubic_ctrl = None;
                    cur = PointF32::new(x, y);
                }
                b'T' | b't' => {
                    let mut x = parse_number(&mut pos)?;
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b't' {
                        x += cur.x;
                        y += cur.y;
                    }
                    let ctrl = match prev_quad_ctrl {
                        Some(pc) => PointF32::new(2.0 * cur.x - pc.x, 2.0 * cur.y - pc.y),
                        None => cur,
                    };
                    path.quad_to(ctrl.x, ctrl.y, x, y);
                    prev_quad_ctrl = Some(ctrl);
                    prev_cubic_ctrl = None;
                    cur = PointF32::new(x, y);
                }
                b'C' | b'c' => {
                    let mut c1x = parse_number(&mut pos)?;
                    let mut c1y = parse_number(&mut pos)?;
                    let mut c2x = parse_number(&mut pos)?;
                    let mut c2y = parse_number(&mut pos)?;
                    let mut x = parse_number(&mut pos)?;
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b'c' {
                        c1x += cur.x;
                        c1y += cur.y;
                        c2x += cur.x;
                        c2y += cur.y;
                        x += cur.x;
                        y += cur.y;
                    }
                    path.cubic_to(c1x, c1y, c2x, c2y, x, y);
                    prev_cubic_ctrl = Some(PointF32::new(c2x, c2y));
                    prev_quad_ctrl = None;
                    cur = PointF32::new(x, y);
                }
                b'S' | b's' => {
                    let mut c2x = parse_number(&mut pos)?;
                    let mut c2y = parse_number(&mut pos)?;
                    let mut x = parse_number(&mut pos)?;
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b's' {
                        c2x += cur.x;
                        c2y += cur.y;
                        x += cur.x;
                        y += cur.y;
                    }
                    let c1 = match prev_cubic_ctrl {
                        Some(pc) => PointF32::new(2.0 * cur.x - pc.x, 2.0 * cur.y - pc.y),
                        None => cur,
                    };
                    path.cubic_to(c1.x, c1.y, c2x, c2y, x, y);
                    prev_cubic_ctrl = Some(PointF32::new(c2x, c2y));
                    prev_quad_ctrl = None;
                    cur = PointF32::new(x, y);
                }
                b'A' | b'a' => {
                    let rx = parse_number(&mut pos)?;
                    let ry = parse_number(&mut pos)?;
                    let rot = parse_number(&mut pos)?;
                    let large_arc = parse_flag(&mut pos)?;
                    let sweep = parse_flag(&mut pos)?;
                    let mut x = parse_number(&mut pos)?;
                    let mut y = parse_number(&mut pos)?;
                    if cmd == b'a' {
                        x += cur.x;
                        y += cur.y;
                    }
                    let dst = PointF32::new(x, y);
                    path.arc_svg(rx, ry, rot, large_arc, sweep, dst);
                    cur = dst;
                    prev_cubic_ctrl = None;
                    prev_quad_ctrl = None;
                }
                b'Z' | b'z' => {
                    path.close();
                    cur = subpath_start;
                    prev_cubic_ctrl = None;
                    prev_quad_ctrl = None;
                    active_cmd = None;
                }
                _ => {
                    return Err(DrawableError::SyntaxError {
                        offset: pos.saturating_sub(1),
                        message: "unsupported SVG path command verb",
                    });
                }
            }
        }
        let _ = PI;
        Ok(path)
    }
}
