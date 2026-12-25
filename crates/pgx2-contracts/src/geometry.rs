#![forbid(unsafe_code)]

use std::fmt;

/// Constant `Q26_SCALE` (Q26 SCALE).
pub const Q26_SCALE: i32 = 64;
/// Constant `Q16_ONE` (Q16 ONE).
pub const Q16_ONE: i32 = 65_536;
/// Constant `MICRO_PT_PER_PT` (MICRO PT PER PT).
pub const MICRO_PT_PER_PT: i64 = 100;
/// Constant `MICRO_PT_PER_INCH` (MICRO PT PER INCH).
pub const MICRO_PT_PER_INCH: i64 = 7_200;
/// Constant `TWIPS_PER_PT` (TWIPS PER PT).
pub const TWIPS_PER_PT: i64 = 20;
/// Constant `EMU_PER_PT` (EMU PER PT).
pub const EMU_PER_PT: i64 = 12_700;

const SIN_DEG_Q16: [i32; 91] = [
    0, 1144, 2287, 3430, 4572, 5712, 6850, 7987, 9121, 10252, 11380, 12505, 13626, 14742, 15855,
    16962, 18064, 19161, 20252, 21336, 22415, 23486, 24550, 25607, 26656, 27697, 28729, 29753,
    30767, 31772, 32768, 33754, 34729, 35693, 36647, 37590, 38521, 39441, 40348, 41243, 42126,
    42995, 43852, 44695, 45525, 46341, 47143, 47930, 48703, 49461, 50203, 50931, 51643, 52339,
    53020, 53684, 54332, 54963, 55578, 56175, 56756, 57319, 57865, 58393, 58903, 59396, 59870,
    60326, 60764, 61183, 61584, 61966, 62328, 62672, 62997, 63303, 63589, 63856, 64104, 64332,
    64540, 64729, 64898, 65048, 65177, 65287, 65376, 65446, 65496, 65526, 65536,
];

/// Computes or performs `sin_deg_tenths_q16` in `geometry`.
#[inline]
pub fn sin_deg_tenths_q16(tenths_deg: i32) -> i32 {
    let mut t = tenths_deg % 3600;
    if t < 0 {
        t += 3600;
    }
    let sign = if t >= 1800 { -1 } else { 1 };
    let half = if t >= 1800 { t - 1800 } else { t };
    let quad = if half > 900 { 1800 - half } else { half };
    let whole = (quad / 10) as usize;
    let frac = quad % 10;
    if whole >= 90 {
        return sign * Q16_ONE;
    }
    let s0 = SIN_DEG_Q16[whole];
    let s1 = SIN_DEG_Q16[whole + 1];
    let interp = s0 + ((s1 - s0) * frac + 5) / 10;
    sign * interp
}

/// Computes or performs `cos_deg_tenths_q16` in `geometry`.
#[inline]
pub fn cos_deg_tenths_q16(tenths_deg: i32) -> i32 {
    sin_deg_tenths_q16(tenths_deg + 900)
}

/// Computes or performs `sin_deg_f32_q16` in `geometry`.
#[inline]
pub fn sin_deg_f32_q16(deg: f32) -> i32 {
    if !deg.is_finite() {
        return 0;
    }
    sin_deg_tenths_q16((deg * 10.0).round() as i32)
}

/// Computes or performs `cos_deg_f32_q16` in `geometry`.
#[inline]
pub fn cos_deg_f32_q16(deg: f32) -> i32 {
    if !deg.is_finite() {
        return Q16_ONE;
    }
    cos_deg_tenths_q16((deg * 10.0).round() as i32)
}

/// Represents `Q26Pt` (26 pt) in `geometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Q26Pt(pub i32);

impl Q26Pt {
    /// Constant `ZERO` (ZERO).
    pub const ZERO: Self = Self(0);

    /// Constructs `Q26Pt` via `from_int_pt`.
    #[inline]
    pub const fn from_int_pt(pt: i32) -> Self {
        Self(pt.saturating_mul(Q26_SCALE))
    }

    /// Constructs `Q26Pt` via `from_pt_f32`.
    #[inline]
    pub fn from_pt_f32(pt: f32) -> Self {
        if !pt.is_finite() {
            return Self::ZERO;
        }
        let scaled = (pt * (Q26_SCALE as f32)).round();
        if scaled >= (i32::MAX as f32) {
            Self(i32::MAX)
        } else if scaled <= (i32::MIN as f32) {
            Self(i32::MIN)
        } else {
            Self(scaled as i32)
        }
    }

    /// Converts `Q26Pt` using `to_pt_f32`.
    #[inline]
    pub fn to_pt_f32(self) -> f32 {
        (self.0 as f32) / (Q26_SCALE as f32)
    }

    /// Executes `saturating_add` on `Q26Pt`.
    #[inline]
    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    /// Executes `saturating_sub` on `Q26Pt`.
    #[inline]
    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    /// Executes `abs` on `Q26Pt`.
    #[inline]
    pub const fn abs(self) -> Self {
        Self(self.0.saturating_abs())
    }

    /// Executes `min` on `Q26Pt`.
    #[inline]
    pub const fn min(self, other: Self) -> Self {
        if self.0 <= other.0 {
            self
        } else {
            other
        }
    }

    /// Executes `max` on `Q26Pt`.
    #[inline]
    pub const fn max(self, other: Self) -> Self {
        if self.0 >= other.0 {
            self
        } else {
            other
        }
    }

    /// Executes `snap_to_pixel_grid` on `Q26Pt`.
    #[inline]
    pub const fn snap_to_pixel_grid(self, dpi: u32) -> i32 {
        let dpi_i64 = if dpi == 0 { 72 } else { dpi as i64 };
        let num = (self.0 as i64) * dpi_i64;
        let den = 72i64 * (Q26_SCALE as i64);
        if num >= 0 {
            ((num + den / 2) / den) as i32
        } else {
            ((num - den / 2) / den) as i32
        }
    }

    /// Executes `snap_stroke_half_pixel` on `Q26Pt`.
    #[inline]
    pub fn snap_stroke_half_pixel(self, dpi: u32) -> f32 {
        (self.snap_to_pixel_grid(dpi) as f32) + 0.5
    }

    /// Converts `Q26Pt` using `to_micro_pt`.
    #[inline]
    pub const fn to_micro_pt(self) -> PgMicroPt {
        let num = (self.0 as i64) * MICRO_PT_PER_PT;
        if num >= 0 {
            PgMicroPt((num + 32) / 64)
        } else {
            PgMicroPt((num - 32) / 64)
        }
    }
}

impl fmt::Display for Q26Pt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.2}pt", self.to_pt_f32())
    }
}

impl std::ops::Add for Q26Pt {
    type Output = Self;

    #[inline]
    fn add(self, rhs: Self) -> Self::Output {
        self.saturating_add(rhs)
    }
}

impl std::ops::Sub for Q26Pt {
    type Output = Self;

    #[inline]
    fn sub(self, rhs: Self) -> Self::Output {
        self.saturating_sub(rhs)
    }
}

impl std::ops::AddAssign for Q26Pt {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        *self = self.saturating_add(rhs);
    }
}

impl std::ops::SubAssign for Q26Pt {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        *self = self.saturating_sub(rhs);
    }
}

impl std::ops::Neg for Q26Pt {
    type Output = Self;

    #[inline]
    fn neg(self) -> Self::Output {
        Self(self.0.saturating_neg())
    }
}

/// Represents `PgMicroPt` (pg micro pt) in `geometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct PgMicroPt(pub i64);

impl PgMicroPt {
    /// Constant `ZERO` (ZERO).
    pub const ZERO: Self = Self(0);
    /// Constant `ONE_PT` (ONE PT).
    pub const ONE_PT: Self = Self(MICRO_PT_PER_PT);
    /// Constant `ONE_INCH` (ONE INCH).
    pub const ONE_INCH: Self = Self(MICRO_PT_PER_INCH);

    /// Constructs `PgMicroPt` via `from_int_pt`.
    #[inline]
    pub const fn from_int_pt(pt: i64) -> Self {
        Self(pt.saturating_mul(MICRO_PT_PER_PT))
    }

    /// Constructs `PgMicroPt` via `from_pt_f32`.
    #[inline]
    pub fn from_pt_f32(pt: f32) -> Self {
        if !pt.is_finite() {
            return Self::ZERO;
        }
        Self(((pt as f64) * (MICRO_PT_PER_PT as f64)).round() as i64)
    }

    /// Converts `PgMicroPt` using `to_pt_f32`.
    #[inline]
    pub fn to_pt_f32(self) -> f32 {
        ((self.0 as f64) / (MICRO_PT_PER_PT as f64)) as f32
    }

    /// Constructs `PgMicroPt` via `from_twips`.
    #[inline]
    pub const fn from_twips(twips: i64) -> Self {
        Self(twips.saturating_mul(5))
    }

    /// Converts `PgMicroPt` using `to_twips`.
    #[inline]
    pub const fn to_twips(self) -> i64 {
        if self.0 >= 0 {
            (self.0 + 2) / 5
        } else {
            (self.0 - 2) / 5
        }
    }

    /// Constructs `PgMicroPt` via `from_emu`.
    #[inline]
    pub const fn from_emu(emu: i64) -> Self {
        if emu >= 0 {
            Self((emu + 63) / 127)
        } else {
            Self((emu - 63) / 127)
        }
    }

    /// Converts `PgMicroPt` using `to_emu`.
    #[inline]
    pub const fn to_emu(self) -> i64 {
        self.0.saturating_mul(127)
    }

    /// Constructs `PgMicroPt` via `from_mm`.
    #[inline]
    pub fn from_mm(mm: f64) -> Self {
        if !mm.is_finite() {
            return Self::ZERO;
        }
        Self(((mm * (MICRO_PT_PER_INCH as f64)) / 25.4).round() as i64)
    }

    /// Converts `PgMicroPt` using `to_mm`.
    #[inline]
    pub fn to_mm(self) -> f64 {
        ((self.0 as f64) * 25.4) / (MICRO_PT_PER_INCH as f64)
    }

    /// Converts `PgMicroPt` using `to_q26`.
    #[inline]
    pub const fn to_q26(self) -> Q26Pt {
        let num = self.0 * (Q26_SCALE as i64);
        let q = if num >= 0 {
            (num + 50) / 100
        } else {
            (num - 50) / 100
        };
        if q > (i32::MAX as i64) {
            Q26Pt(i32::MAX)
        } else if q < (i32::MIN as i64) {
            Q26Pt(i32::MIN)
        } else {
            Q26Pt(q as i32)
        }
    }

    /// Converts `PgMicroPt` using `to_pixels_round`.
    #[inline]
    pub const fn to_pixels_round(self, dpi: u32) -> i32 {
        let d = if dpi == 0 { 72 } else { dpi as i64 };
        let num = self.0 * d;
        let den = MICRO_PT_PER_INCH;
        if num >= 0 {
            ((num + den / 2) / den) as i32
        } else {
            ((num - den / 2) / den) as i32
        }
    }
}

/// Represents `PointQ26` (point 26) in `geometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PointQ26 {
    pub x: Q26Pt,
    pub y: Q26Pt,
}

impl PointQ26 {
    /// Creates a new `PointQ26` instance.
    #[inline]
    pub const fn new(x: Q26Pt, y: Q26Pt) -> Self {
        Self { x, y }
    }

    /// Constructs `PointQ26` via `from_pt_f32`.
    #[inline]
    pub fn from_pt_f32(x: f32, y: f32) -> Self {
        Self {
            x: Q26Pt::from_pt_f32(x),
            y: Q26Pt::from_pt_f32(y),
        }
    }
}

/// Represents `SizeQ26` (size 26) in `geometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SizeQ26 {
    pub width: Q26Pt,
    pub height: Q26Pt,
}

impl SizeQ26 {
    /// Creates a new `SizeQ26` instance.
    #[inline]
    pub const fn new(width: Q26Pt, height: Q26Pt) -> Self {
        Self { width, height }
    }

    /// Constructs `SizeQ26` via `from_pt_f32`.
    #[inline]
    pub fn from_pt_f32(w: f32, h: f32) -> Self {
        Self {
            width: Q26Pt::from_pt_f32(w.max(0.0)),
            height: Q26Pt::from_pt_f32(h.max(0.0)),
        }
    }
}

/// Represents `RectQ26` (rect 26) in `geometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RectQ26 {
    pub min_x: Q26Pt,
    pub min_y: Q26Pt,
    pub max_x: Q26Pt,
    pub max_y: Q26Pt,
}

impl RectQ26 {
    /// Constructs `RectQ26` via `from_xywh`.
    #[inline]
    pub const fn from_xywh(x: Q26Pt, y: Q26Pt, w: Q26Pt, h: Q26Pt) -> Self {
        let rx = if w.0 >= 0 { x.saturating_add(w) } else { x };
        let ry = if h.0 >= 0 { y.saturating_add(h) } else { y };
        Self {
            min_x: x,
            min_y: y,
            max_x: rx,
            max_y: ry,
        }
    }

    /// Constructs `RectQ26` via `from_pt_xywh`.
    #[inline]
    pub fn from_pt_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self::from_xywh(
            Q26Pt::from_pt_f32(x),
            Q26Pt::from_pt_f32(y),
            Q26Pt::from_pt_f32(w.max(0.0)),
            Q26Pt::from_pt_f32(h.max(0.0)),
        )
    }

    /// Executes `width` on `RectQ26`.
    #[inline]
    pub const fn width(self) -> Q26Pt {
        let d = self.max_x.0.saturating_sub(self.min_x.0);
        Q26Pt(if d > 0 { d } else { 0 })
    }

    /// Executes `height` on `RectQ26`.
    #[inline]
    pub const fn height(self) -> Q26Pt {
        let d = self.max_y.0.saturating_sub(self.min_y.0);
        Q26Pt(if d > 0 { d } else { 0 })
    }

    /// Returns whether `RectQ26` satisfies `is_empty`.
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.max_x.0 <= self.min_x.0 || self.max_y.0 <= self.min_y.0
    }

    /// Executes `center` on `RectQ26`.
    #[inline]
    pub const fn center(self) -> PointQ26 {
        let cx = ((self.min_x.0 as i64 + self.max_x.0 as i64) / 2) as i32;
        let cy = ((self.min_y.0 as i64 + self.max_y.0 as i64) / 2) as i32;
        PointQ26::new(Q26Pt(cx), Q26Pt(cy))
    }

    /// Executes `contains_point` on `RectQ26`.
    #[inline]
    pub const fn contains_point(self, p: PointQ26) -> bool {
        p.x.0 >= self.min_x.0
            && p.x.0 <= self.max_x.0
            && p.y.0 >= self.min_y.0
            && p.y.0 <= self.max_y.0
    }

    /// Executes `overlaps` on `RectQ26`.
    #[inline]
    pub const fn overlaps(self, other: Self) -> bool {
        self.min_x.0 < other.max_x.0
            && self.max_x.0 > other.min_x.0
            && self.min_y.0 < other.max_y.0
            && self.max_y.0 > other.min_y.0
    }

    /// Executes `expand` on `RectQ26`.
    #[inline]
    pub const fn expand(self, margin: Q26Pt) -> Self {
        Self {
            min_x: self.min_x.saturating_sub(margin),
            min_y: self.min_y.saturating_sub(margin),
            max_x: self.max_x.saturating_add(margin),
            max_y: self.max_y.saturating_add(margin),
        }
    }

    /// Executes `intersection` on `RectQ26`.
    #[inline]
    pub const fn intersection(self, other: Self) -> Option<Self> {
        let ix0 = self.min_x.max(other.min_x);
        let iy0 = self.min_y.max(other.min_y);
        let ix1 = self.max_x.min(other.max_x);
        let iy1 = self.max_y.min(other.max_y);
        if ix0.0 < ix1.0 && iy0.0 < iy1.0 {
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

    /// Executes `union` on `RectQ26`.
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    /// Executes `vertical_band_mask_64` on `RectQ26`.
    pub fn vertical_band_mask_64(self, page_height: Q26Pt) -> u64 {
        if page_height.0 <= 0 || self.is_empty() {
            return 0;
        }
        let y0 = self.min_y.0.clamp(0, page_height.0) as i64;
        let y1 = self.max_y.0.clamp(0, page_height.0) as i64;
        if y1 <= y0 {
            return 0;
        }
        let b0 = ((y0 * 64) / (page_height.0 as i64)).clamp(0, 63) as u32;
        let b1 = (((y1 * 64) + (page_height.0 as i64) - 1) / (page_height.0 as i64))
            .saturating_sub(1)
            .clamp(0, 63) as u32;
        let mut mask = 0u64;
        let mut b = b0;
        while b <= b1 {
            mask |= 1u64 << b;
            b += 1;
        }
        mask
    }
}

/// Represents `Affine2DQ26` (affine 2 26) in `geometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Affine2DQ26 {
    pub a_q16: i32,
    pub b_q16: i32,
    pub c_q16: i32,
    pub d_q16: i32,
    pub tx: Q26Pt,
    pub ty: Q26Pt,
}

impl Default for Affine2DQ26 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2DQ26 {
    /// Constant `IDENTITY` (IDENTITY).
    pub const IDENTITY: Self = Self {
        a_q16: Q16_ONE,
        b_q16: 0,
        c_q16: 0,
        d_q16: Q16_ONE,
        tx: Q26Pt::ZERO,
        ty: Q26Pt::ZERO,
    };

    /// Executes `translate` on `Affine2DQ26`.
    #[inline]
    pub const fn translate(dx: Q26Pt, dy: Q26Pt) -> Self {
        Self {
            tx: dx,
            ty: dy,
            ..Self::IDENTITY
        }
    }

    /// Executes `scale` on `Affine2DQ26`.
    #[inline]
    pub fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a_q16: ((sx * (Q16_ONE as f32)).round()) as i32,
            b_q16: 0,
            c_q16: 0,
            d_q16: ((sy * (Q16_ONE as f32)).round()) as i32,
            tx: Q26Pt::ZERO,
            ty: Q26Pt::ZERO,
        }
    }

    /// Executes `rotation_deg_around` on `Affine2DQ26`.
    pub fn rotation_deg_around(deg: f32, pivot: PointQ26) -> Self {
        let cos_q = cos_deg_f32_q16(deg);
        let sin_q = sin_deg_f32_q16(deg);
        let px = pivot.x.0 as i64;
        let py = pivot.y.0 as i64;
        let rx = ((px * (cos_q as i64) - py * (sin_q as i64) + 32_768) >> 16) as i32;
        let ry = ((px * (sin_q as i64) + py * (cos_q as i64) + 32_768) >> 16) as i32;
        Self {
            a_q16: cos_q,
            b_q16: sin_q,
            c_q16: -sin_q,
            d_q16: cos_q,
            tx: Q26Pt(pivot.x.0.saturating_sub(rx)),
            ty: Q26Pt(pivot.y.0.saturating_sub(ry)),
        }
    }

    /// Executes `transform_point` on `Affine2DQ26`.
    #[inline]
    pub const fn transform_point(self, p: PointQ26) -> PointQ26 {
        let x = p.x.0 as i64;
        let y = p.y.0 as i64;
        let nx = ((x * (self.a_q16 as i64) + y * (self.c_q16 as i64) + 32_768) >> 16) as i32;
        let ny = ((x * (self.b_q16 as i64) + y * (self.d_q16 as i64) + 32_768) >> 16) as i32;
        PointQ26 {
            x: Q26Pt(nx.saturating_add(self.tx.0)),
            y: Q26Pt(ny.saturating_add(self.ty.0)),
        }
    }

    /// Executes `compose` on `Affine2DQ26`.
    pub fn compose(self, after: Self) -> Self {
        let mul_q16 = |x: i32, y: i32| -> i32 { (((x as i64) * (y as i64) + 32_768) >> 16) as i32 };
        let a = mul_q16(after.a_q16, self.a_q16).saturating_add(mul_q16(after.c_q16, self.b_q16));
        let b = mul_q16(after.b_q16, self.a_q16).saturating_add(mul_q16(after.d_q16, self.b_q16));
        let c = mul_q16(after.a_q16, self.c_q16).saturating_add(mul_q16(after.c_q16, self.d_q16));
        let d = mul_q16(after.b_q16, self.c_q16).saturating_add(mul_q16(after.d_q16, self.d_q16));
        let t_pt = after.transform_point(PointQ26::new(self.tx, self.ty));
        Self {
            a_q16: a,
            b_q16: b,
            c_q16: c,
            d_q16: d,
            tx: t_pt.x,
            ty: t_pt.y,
        }
    }

    /// Executes `transformed_aabb` on `Affine2DQ26`.
    pub fn transformed_aabb(self, rect: RectQ26) -> RectQ26 {
        let corners = [
            self.transform_point(PointQ26::new(rect.min_x, rect.min_y)),
            self.transform_point(PointQ26::new(rect.max_x, rect.min_y)),
            self.transform_point(PointQ26::new(rect.max_x, rect.max_y)),
            self.transform_point(PointQ26::new(rect.min_x, rect.max_y)),
        ];
        let mut min_x = corners[0].x;
        let mut max_x = corners[0].x;
        let mut min_y = corners[0].y;
        let mut max_y = corners[0].y;
        let mut i = 1usize;
        while i < 4 {
            min_x = min_x.min(corners[i].x);
            max_x = max_x.max(corners[i].x);
            min_y = min_y.min(corners[i].y);
            max_y = max_y.max(corners[i].y);
            i += 1;
        }
        RectQ26 {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }
}
