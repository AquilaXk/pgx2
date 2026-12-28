#![forbid(unsafe_code)]

use pgx2_contracts::{Affine2DQ26, BudgetViolation, PointQ26, RectQ26, SecurityBudget};
use pgx2_drawable::{BezierPath, DrawableError, FillRule, PathVerb, PointF32, RectF32};
use pgx2_font::{GlyphOutline, OutlineCommand};
use pgx2_image::ImageError;
use std::fmt;

#[non_exhaustive]
#[derive(Debug)]
pub enum RasterError {
    Budget(BudgetViolation),
    Image(ImageError),
    Drawable(DrawableError),
    PageOutOfRange { requested: usize, total: usize },
    InvalidDpi(u32),
}

impl fmt::Display for RasterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(b) => write!(f, "raster budget violation: {}", b),
            Self::Image(e) => write!(f, "raster image codec failure: {}", e),
            Self::Drawable(e) => write!(f, "raster vector path failure: {}", e),
            Self::PageOutOfRange { requested, total } => {
                write!(
                    f,
                    "requested page index {} out of range (total pages: {})",
                    requested, total
                )
            }
            Self::InvalidDpi(dpi) => write!(f, "invalid rasterization DPI {}", dpi),
        }
    }
}

impl std::error::Error for RasterError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Budget(b) => Some(b),
            Self::Image(e) => Some(e),
            Self::Drawable(e) => Some(e),
            _ => None,
        }
    }
}

impl From<BudgetViolation> for RasterError {
    fn from(v: BudgetViolation) -> Self {
        Self::Budget(v)
    }
}

impl From<ImageError> for RasterError {
    fn from(v: ImageError) -> Self {
        Self::Image(v)
    }
}

impl From<DrawableError> for RasterError {
    fn from(v: DrawableError) -> Self {
        Self::Drawable(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntRectPx {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl IntRectPx {
    pub const EMPTY: Self = Self {
        x0: 0,
        y0: 0,
        x1: 0,
        y1: 0,
    };

    #[inline]
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    #[inline]
    pub const fn width(self) -> u32 {
        if self.x1 > self.x0 {
            (self.x1 - self.x0) as u32
        } else {
            0
        }
    }

    #[inline]
    pub const fn height(self) -> u32 {
        if self.y1 > self.y0 {
            (self.y1 - self.y0) as u32
        } else {
            0
        }
    }

    #[inline]
    pub fn intersect(self, other: Self) -> Self {
        let nx0 = self.x0.max(other.x0);
        let ny0 = self.y0.max(other.y0);
        let nx1 = self.x1.min(other.x1);
        let ny1 = self.y1.min(other.y1);
        if nx1 <= nx0 || ny1 <= ny0 {
            Self::EMPTY
        } else {
            Self {
                x0: nx0,
                y0: ny0,
                x1: nx1,
                y1: ny1,
            }
        }
    }

    #[inline]
    pub fn expand(self, pad: i32) -> Self {
        if self.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.saturating_sub(pad),
            y0: self.y0.saturating_sub(pad),
            x1: self.x1.saturating_add(pad),
            y1: self.y1.saturating_add(pad),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PixelCoverageMask {
    pub x0: u32,
    pub y0: u32,
    pub width: u32,
    pub height: u32,
    pub alphas: Vec<u8>,
}

impl PixelCoverageMask {
    pub fn empty() -> Self {
        Self {
            x0: 0,
            y0: 0,
            width: 0,
            height: 0,
            alphas: Vec::new(),
        }
    }

    pub fn full_opaque(x0: u32, y0: u32, width: u32, height: u32) -> Self {
        let count = (width as usize).saturating_mul(height as usize);
        Self {
            x0,
            y0,
            width,
            height,
            alphas: vec![255u8; count],
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.alphas.is_empty()
    }

    #[inline]
    pub fn bounds_px(&self) -> IntRectPx {
        IntRectPx::new(
            self.x0 as i32,
            self.y0 as i32,
            (self.x0 + self.width) as i32,
            (self.y0 + self.height) as i32,
        )
    }

    #[inline]
    pub fn alpha_at_canvas(&self, cx: u32, cy: u32) -> u8 {
        if cx < self.x0 || cy < self.y0 || cx >= self.x0 + self.width || cy >= self.y0 + self.height
        {
            return 0;
        }
        let lx = (cx - self.x0) as usize;
        let ly = (cy - self.y0) as usize;
        self.alphas[ly * (self.width as usize) + lx]
    }

    pub fn non_zero_pixel_count(&self) -> usize {
        self.alphas.iter().filter(|&&a| a > 0).count()
    }

    pub fn coverage_sum_u64(&self) -> u64 {
        self.alphas.iter().map(|&a| a as u64).sum()
    }

    pub fn scale_opacity_in_place(&mut self, opacity_u8: u8) {
        if opacity_u8 == 255 {
            return;
        }
        if opacity_u8 == 0 {
            self.alphas.fill(0);
            return;
        }
        let op = opacity_u8 as u32;
        for a in &mut self.alphas {
            let v = (*a as u32) * op + 128;
            *a = ((v + (v >> 8)) >> 8) as u8;
        }
    }

    pub fn intersect_with_clip(&mut self, clip: &PixelCoverageMask) {
        if self.is_empty() {
            return;
        }
        let w = self.width;
        let h = self.height;
        for ly in 0..h {
            let cy = self.y0 + ly;
            let row_off = (ly as usize) * (w as usize);
            for lx in 0..w {
                let cx = self.x0 + lx;
                let idx = row_off + (lx as usize);
                let cur = self.alphas[idx];
                if cur == 0 {
                    continue;
                }
                let ca = clip.alpha_at_canvas(cx, cy);
                if ca == 0 {
                    self.alphas[idx] = 0;
                } else if ca < 255 {
                    let prod = (cur as u32) * (ca as u32) + 128;
                    self.alphas[idx] = ((prod + (prod >> 8)) >> 8) as u8;
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RasterVerbPx {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Debug, Clone, Default)]
pub struct RasterPath2D {
    pub verbs: Vec<RasterVerbPx>,
}

impl RasterPath2D {
    #[inline]
    pub fn new() -> Self {
        Self { verbs: Vec::new() }
    }

    #[inline]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            verbs: Vec::with_capacity(cap),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    #[inline]
    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.verbs.push(RasterVerbPx::MoveTo(x, y));
        self
    }

    #[inline]
    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.verbs.push(RasterVerbPx::LineTo(x, y));
        self
    }

    #[inline]
    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        self.verbs.push(RasterVerbPx::QuadTo(cx, cy, x, y));
        self
    }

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
        self.verbs
            .push(RasterVerbPx::CubicTo(c1x, c1y, c2x, c2y, x, y));
        self
    }

    #[inline]
    pub fn close(&mut self) -> &mut Self {
        self.verbs.push(RasterVerbPx::Close);
        self
    }

    pub fn append(&mut self, other: &Self) {
        self.verbs.extend_from_slice(&other.verbs);
    }

    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        let mut out = Self::with_capacity(self.verbs.len());
        for &v in &self.verbs {
            let mv = match v {
                RasterVerbPx::MoveTo(x, y) => RasterVerbPx::MoveTo(x + dx, y + dy),
                RasterVerbPx::LineTo(x, y) => RasterVerbPx::LineTo(x + dx, y + dy),
                RasterVerbPx::QuadTo(cx, cy, x, y) => {
                    RasterVerbPx::QuadTo(cx + dx, cy + dy, x + dx, y + dy)
                }
                RasterVerbPx::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    RasterVerbPx::CubicTo(c1x + dx, c1y + dy, c2x + dx, c2y + dy, x + dx, y + dy)
                }
                RasterVerbPx::Close => RasterVerbPx::Close,
            };
            out.verbs.push(mv);
        }
        out
    }

    /// Rotates every path vertex clockwise by `deg` degrees around `(cx, cy)` in pixel coordinates.
    pub(crate) fn rotated_around_px(&self, cx: f32, cy: f32, deg: f32) -> Self {
        if deg.abs() <= 1.0e-4 {
            return self.clone();
        }
        let (sin_a, cos_a) = deg.to_radians().sin_cos();
        let rot = |x: f32, y: f32| -> (f32, f32) {
            let dx = x - cx;
            let dy = y - cy;
            (cx + dx * cos_a - dy * sin_a, cy + dx * sin_a + dy * cos_a)
        };
        let mut out = Self::with_capacity(self.verbs.len());
        for &v in &self.verbs {
            let mv = match v {
                RasterVerbPx::MoveTo(x, y) => {
                    let (nx, ny) = rot(x, y);
                    RasterVerbPx::MoveTo(nx, ny)
                }
                RasterVerbPx::LineTo(x, y) => {
                    let (nx, ny) = rot(x, y);
                    RasterVerbPx::LineTo(nx, ny)
                }
                RasterVerbPx::QuadTo(qcx, qcy, x, y) => {
                    let (ncx, ncy) = rot(qcx, qcy);
                    let (nx, ny) = rot(x, y);
                    RasterVerbPx::QuadTo(ncx, ncy, nx, ny)
                }
                RasterVerbPx::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let (n1x, n1y) = rot(c1x, c1y);
                    let (n2x, n2y) = rot(c2x, c2y);
                    let (nx, ny) = rot(x, y);
                    RasterVerbPx::CubicTo(n1x, n1y, n2x, n2y, nx, ny)
                }
                RasterVerbPx::Close => RasterVerbPx::Close,
            };
            out.verbs.push(mv);
        }
        out
    }

    pub fn rect_px(x: f32, y: f32, w: f32, h: f32) -> Self {
        let mut p = Self::with_capacity(5);
        if w <= 0.0 || h <= 0.0 {
            return p;
        }
        p.move_to(x, y)
            .line_to(x + w, y)
            .line_to(x + w, y + h)
            .line_to(x, y + h)
            .close();
        p
    }

    pub fn rounded_rect_px(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Self {
        if w <= 0.0 || h <= 0.0 {
            return Self::new();
        }
        let r = radius.clamp(0.0, 0.5 * w.min(h));
        if r <= 0.05 {
            return Self::rect_px(x, y, w, h);
        }
        let k = r * 0.552_284_8;
        let x0 = x;
        let y0 = y;
        let x1 = x + w;
        let y1 = y + h;
        let mut p = Self::with_capacity(10);
        p.move_to(x0 + r, y0)
            .line_to(x1 - r, y0)
            .cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r)
            .line_to(x1, y1 - r)
            .cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1)
            .line_to(x0 + r, y1)
            .cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r)
            .line_to(x0, y0 + r)
            .cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0)
            .close();
        p
    }

    pub fn ellipse_px(cx: f32, cy: f32, rx: f32, ry: f32) -> Self {
        if rx <= 0.0 || ry <= 0.0 {
            return Self::new();
        }
        let kx = rx * 0.552_284_8;
        let ky = ry * 0.552_284_8;
        let mut p = Self::with_capacity(6);
        p.move_to(cx, cy - ry)
            .cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy)
            .cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry)
            .cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy)
            .cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry)
            .close();
        p
    }

    pub fn circle_px(cx: f32, cy: f32, r: f32) -> Self {
        Self::ellipse_px(cx, cy, r, r)
    }

    pub fn polygon_px(points: &[(f32, f32)]) -> Self {
        if points.len() < 3 {
            return Self::new();
        }
        let mut p = Self::with_capacity(points.len() + 1);
        p.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            p.line_to(x, y);
        }
        p.close();
        p
    }

    pub fn from_bezier_path_px(
        path: &BezierPath,
        pt_to_px: f32,
        offset_x_px: f32,
        offset_y_px: f32,
    ) -> Self {
        let mut out = Self::with_capacity(path.verbs.len());
        let map = |pt: PointF32| -> (f32, f32) {
            (pt.x * pt_to_px + offset_x_px, pt.y * pt_to_px + offset_y_px)
        };
        for &v in &path.verbs {
            match v {
                PathVerb::MoveTo(p) => {
                    let (x, y) = map(p);
                    out.move_to(x, y);
                }
                PathVerb::LineTo(p) => {
                    let (x, y) = map(p);
                    out.line_to(x, y);
                }
                PathVerb::QuadTo { ctrl, to } => {
                    let (cx, cy) = map(ctrl);
                    let (x, y) = map(to);
                    out.quad_to(cx, cy, x, y);
                }
                PathVerb::CubicTo { ctrl1, ctrl2, to } => {
                    let (c1x, c1y) = map(ctrl1);
                    let (c2x, c2y) = map(ctrl2);
                    let (x, y) = map(to);
                    out.cubic_to(c1x, c1y, c2x, c2y, x, y);
                }
                PathVerb::Close => {
                    out.close();
                }
            }
        }
        out
    }

    pub fn from_bezier_path_affine_px(
        path: &BezierPath,
        xf_pt: Affine2DQ26,
        pt_to_px: f32,
    ) -> Self {
        let transformed = path.transformed_affine_q26(xf_pt);
        Self::from_bezier_path_px(&transformed, pt_to_px, 0.0, 0.0)
    }

    pub fn from_glyph_outline_px(
        outline: &GlyphOutline,
        q26_to_px: f32,
        offset_x_px: f32,
        offset_y_px: f32,
    ) -> Self {
        let mut out = Self::with_capacity(outline.commands.len());
        let map = |pt: PointQ26| -> (f32, f32) {
            (
                (pt.x.0 as f32) * q26_to_px + offset_x_px,
                (pt.y.0 as f32) * q26_to_px + offset_y_px,
            )
        };
        for &cmd in &outline.commands {
            match cmd {
                OutlineCommand::MoveTo(p) => {
                    let (x, y) = map(p);
                    out.move_to(x, y);
                }
                OutlineCommand::LineTo(p) => {
                    let (x, y) = map(p);
                    out.line_to(x, y);
                }
                OutlineCommand::QuadTo(c, p) => {
                    let (cx, cy) = map(c);
                    let (x, y) = map(p);
                    out.quad_to(cx, cy, x, y);
                }
                OutlineCommand::CubicTo(c1, c2, p) => {
                    let (c1x, c1y) = map(c1);
                    let (c2x, c2y) = map(c2);
                    let (x, y) = map(p);
                    out.cubic_to(c1x, c1y, c2x, c2y, x, y);
                }
                OutlineCommand::Close => {
                    out.close();
                }
            }
        }
        out
    }

    pub fn control_bounds_px(&self) -> RectF32 {
        let mut b = RectF32::EMPTY;
        for &v in &self.verbs {
            match v {
                RasterVerbPx::MoveTo(x, y) | RasterVerbPx::LineTo(x, y) => {
                    b.include_point(PointF32::new(x, y));
                }
                RasterVerbPx::QuadTo(cx, cy, x, y) => {
                    b.include_point(PointF32::new(cx, cy));
                    b.include_point(PointF32::new(x, y));
                }
                RasterVerbPx::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    b.include_point(PointF32::new(c1x, c1y));
                    b.include_point(PointF32::new(c2x, c2y));
                    b.include_point(PointF32::new(x, y));
                }
                RasterVerbPx::Close => {}
            }
        }
        b
    }

    /// Flattens path verbs into line segments, reusing `out` to avoid per-path heap allocation.
    pub(crate) fn flatten_segments_into_px(
        &self,
        flatness_px: f32,
        auto_close: bool,
        budget: &SecurityBudget,
        out: &mut Vec<(f32, f32, f32, f32)>,
    ) -> Result<(), RasterError> {
        budget.validate()?;
        out.clear();
        let tol = flatness_px.max(0.05);
        let tol_sq = tol * tol;
        let needed = self.verbs.len() * 2;
        if out.capacity() < needed {
            out.reserve(needed - out.capacity());
        }
        let mut start_x = 0.0f32;
        let mut start_y = 0.0f32;
        let mut cur_x = 0.0f32;
        let mut cur_y = 0.0f32;
        let mut open_subpath = false;

        let push_seg = |x0: f32,
                        y0: f32,
                        x1: f32,
                        y1: f32,
                        segs: &mut Vec<(f32, f32, f32, f32)>|
         -> Result<(), RasterError> {
            if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
                return Ok(());
            }
            if (x1 - x0).abs() <= 1.0e-6 && (y1 - y0).abs() <= 1.0e-6 {
                return Ok(());
            }
            budget.check_raster_path_segments(segs.len() + 1)?;
            segs.push((x0, y0, x1, y1));
            Ok(())
        };

        for &v in &self.verbs {
            match v {
                RasterVerbPx::MoveTo(x, y) => {
                    if auto_close && open_subpath {
                        push_seg(cur_x, cur_y, start_x, start_y, out)?;
                    }
                    start_x = x;
                    start_y = y;
                    cur_x = x;
                    cur_y = y;
                    open_subpath = true;
                }
                RasterVerbPx::LineTo(x, y) => {
                    if !open_subpath {
                        start_x = cur_x;
                        start_y = cur_y;
                        open_subpath = true;
                    }
                    push_seg(cur_x, cur_y, x, y, out)?;
                    cur_x = x;
                    cur_y = y;
                }
                RasterVerbPx::QuadTo(cx, cy, x, y) => {
                    if !open_subpath {
                        start_x = cur_x;
                        start_y = cur_y;
                        open_subpath = true;
                    }
                    flatten_quad_de_casteljau(cur_x, cur_y, cx, cy, x, y, tol_sq, 0, out, budget)?;
                    cur_x = x;
                    cur_y = y;
                }
                RasterVerbPx::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    if !open_subpath {
                        start_x = cur_x;
                        start_y = cur_y;
                        open_subpath = true;
                    }
                    flatten_cubic_de_casteljau(
                        cur_x, cur_y, c1x, c1y, c2x, c2y, x, y, tol_sq, 0, out, budget,
                    )?;
                    cur_x = x;
                    cur_y = y;
                }
                RasterVerbPx::Close => {
                    if open_subpath {
                        push_seg(cur_x, cur_y, start_x, start_y, out)?;
                        cur_x = start_x;
                        cur_y = start_y;
                        open_subpath = false;
                    }
                }
            }
        }
        if auto_close && open_subpath {
            push_seg(cur_x, cur_y, start_x, start_y, out)?;
        }
        Ok(())
    }

    pub fn flatten_segments_px(
        &self,
        flatness_px: f32,
        auto_close: bool,
        budget: &SecurityBudget,
    ) -> Result<Vec<(f32, f32, f32, f32)>, RasterError> {
        let mut segs: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(self.verbs.len() * 2);
        self.flatten_segments_into_px(flatness_px, auto_close, budget, &mut segs)?;
        Ok(segs)
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_quad_de_casteljau(
    x0: f32,
    y0: f32,
    cx: f32,
    cy: f32,
    x2: f32,
    y2: f32,
    tol_sq: f32,
    depth: u8,
    out: &mut Vec<(f32, f32, f32, f32)>,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let dx = x0 + x2 - 2.0 * cx;
    let dy = y0 + y2 - 2.0 * cy;
    let err_sq = 0.0625 * (dx * dx + dy * dy);
    if depth >= 10 || err_sq <= tol_sq {
        if (x2 - x0).abs() > 1.0e-6 || (y2 - y0).abs() > 1.0e-6 {
            budget.check_raster_path_segments(out.len() + 1)?;
            out.push((x0, y0, x2, y2));
        }
        return Ok(());
    }
    let m01x = 0.5 * (x0 + cx);
    let m01y = 0.5 * (y0 + cy);
    let m12x = 0.5 * (cx + x2);
    let m12y = 0.5 * (cy + y2);
    let mx = 0.5 * (m01x + m12x);
    let my = 0.5 * (m01y + m12y);
    flatten_quad_de_casteljau(x0, y0, m01x, m01y, mx, my, tol_sq, depth + 1, out, budget)?;
    flatten_quad_de_casteljau(mx, my, m12x, m12y, x2, y2, tol_sq, depth + 1, out, budget)
}

#[allow(clippy::too_many_arguments)]
fn flatten_cubic_de_casteljau(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    x3: f32,
    y3: f32,
    tol_sq: f32,
    depth: u8,
    out: &mut Vec<(f32, f32, f32, f32)>,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let ux = 3.0 * x1 - 2.0 * x0 - x3;
    let uy = 3.0 * y1 - 2.0 * y0 - y3;
    let vx = 3.0 * x2 - 2.0 * x3 - x0;
    let vy = 3.0 * y2 - 2.0 * y3 - y0;
    let err_sq = 0.0625 * ((ux * ux).max(vx * vx) + (uy * uy).max(vy * vy));
    if depth >= 10 || err_sq <= tol_sq {
        if (x3 - x0).abs() > 1.0e-6 || (y3 - y0).abs() > 1.0e-6 {
            budget.check_raster_path_segments(out.len() + 1)?;
            out.push((x0, y0, x3, y3));
        }
        return Ok(());
    }
    let x01 = 0.5 * (x0 + x1);
    let y01 = 0.5 * (y0 + y1);
    let x12 = 0.5 * (x1 + x2);
    let y12 = 0.5 * (y1 + y2);
    let x23 = 0.5 * (x2 + x3);
    let y23 = 0.5 * (y2 + y3);
    let x012 = 0.5 * (x01 + x12);
    let y012 = 0.5 * (y01 + y12);
    let x123 = 0.5 * (x12 + x23);
    let y123 = 0.5 * (y12 + y23);
    let mx = 0.5 * (x012 + x123);
    let my = 0.5 * (y012 + y123);
    flatten_cubic_de_casteljau(
        x0,
        y0,
        x01,
        y01,
        x012,
        y012,
        mx,
        my,
        tol_sq,
        depth + 1,
        out,
        budget,
    )?;
    flatten_cubic_de_casteljau(
        mx,
        my,
        x123,
        y123,
        x23,
        y23,
        x3,
        y3,
        tol_sq,
        depth + 1,
        out,
        budget,
    )
}

#[derive(Debug, Clone, Copy)]
struct SubScanEdge {
    sy_end: i32,
    x_q16: i64,
    dx_q16: i64,
    winding: i32,
    next_in_bucket: u32,
}

const BUCKET_END: u32 = u32::MAX;

#[inline]
const fn subpixel_ge_mask4(frac_q16: i64) -> u16 {
    let b0 = if 8192 >= frac_q16 { 1u16 } else { 0u16 };
    let b1 = if 24576 >= frac_q16 { 2u16 } else { 0u16 };
    let b2 = if 40960 >= frac_q16 { 4u16 } else { 0u16 };
    let b3 = if 57344 >= frac_q16 { 8u16 } else { 0u16 };
    b0 | b1 | b2 | b3
}

#[inline]
const fn subpixel_lt_mask4(frac_q16: i64) -> u16 {
    let b0 = if 8192 < frac_q16 { 1u16 } else { 0u16 };
    let b1 = if 24576 < frac_q16 { 2u16 } else { 0u16 };
    let b2 = if 40960 < frac_q16 { 4u16 } else { 0u16 };
    let b3 = if 57344 < frac_q16 { 8u16 } else { 0u16 };
    b0 | b1 | b2 | b3
}

#[inline]
fn paint_subscan_span_u16(
    row_masks: &mut [u16],
    box_x0: i32,
    box_x1: i32,
    sub_shift: u32,
    xl_q16: i64,
    xr_q16: i64,
) {
    if xr_q16 <= xl_q16 {
        return;
    }
    let min_q16 = (box_x0 as i64) << 16;
    let max_q16 = (box_x1 as i64) << 16;
    let l = xl_q16.max(min_q16);
    let r = xr_q16.min(max_q16);
    if r <= l {
        return;
    }

    let px_l = (l >> 16) as i32;
    let frac_l = l & 0xFFFF;
    let px_r = (r >> 16) as i32;
    let frac_r = r & 0xFFFF;

    if px_l == px_r {
        if px_l >= box_x0 && px_l < box_x1 {
            let nibble = subpixel_ge_mask4(frac_l) & subpixel_lt_mask4(frac_r);
            row_masks[(px_l - box_x0) as usize] |= nibble << sub_shift;
        }
        return;
    }

    if px_l >= box_x0 && px_l < box_x1 {
        let nl = subpixel_ge_mask4(frac_l);
        row_masks[(px_l - box_x0) as usize] |= nl << sub_shift;
    }

    let full_start = (px_l + 1).max(box_x0);
    let full_end = px_r.min(box_x1);
    if full_end > full_start {
        let full_bits = 0x000Fu16 << sub_shift;
        let i0 = (full_start - box_x0) as usize;
        let i1 = (full_end - box_x0) as usize;
        for slot in &mut row_masks[i0..i1] {
            *slot |= full_bits;
        }
    }

    if frac_r > 0 && px_r >= box_x0 && px_r < box_x1 {
        let nr = subpixel_lt_mask4(frac_r);
        row_masks[(px_r - box_x0) as usize] |= nr << sub_shift;
    }
}

pub fn rasterize_path_coverage_4x4_popcnt(
    path: &RasterPath2D,
    fill_rule: FillRule,
    clip_bounds: IntRectPx,
    budget: &SecurityBudget,
) -> Result<PixelCoverageMask, RasterError> {
    budget.validate()?;
    if path.is_empty() || clip_bounds.is_empty() {
        return Ok(PixelCoverageMask::empty());
    }

    let segs = path.flatten_segments_px(0.125, true, budget)?;
    if segs.is_empty() {
        return Ok(PixelCoverageMask::empty());
    }

    rasterize_segments_coverage_4x4_popcnt(&segs, fill_rule, clip_bounds)
}

pub fn rasterize_segments_coverage_4x4_popcnt(
    segs: &[(f32, f32, f32, f32)],
    fill_rule: FillRule,
    clip_bounds: IntRectPx,
) -> Result<PixelCoverageMask, RasterError> {
    if segs.is_empty() || clip_bounds.is_empty() {
        return Ok(PixelCoverageMask::empty());
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(x0, y0, x1, y1) in segs {
        min_x = min_x.min(x0.min(x1));
        min_y = min_y.min(y0.min(y1));
        max_x = max_x.max(x0.max(x1));
        max_y = max_y.max(y0.max(y1));
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return Ok(PixelCoverageMask::empty());
    }

    let raw_box = IntRectPx::new(
        min_x.floor() as i32,
        min_y.floor() as i32,
        max_x.ceil() as i32,
        max_y.ceil() as i32,
    );
    let bbox = raw_box.intersect(clip_bounds);
    if bbox.is_empty() {
        return Ok(PixelCoverageMask::empty());
    }

    let sy_min = bbox.y0 * 4;
    let sy_max = bbox.y1 * 4;
    let bucket_count = (sy_max - sy_min) as usize;
    let mut buckets = vec![BUCKET_END; bucket_count];
    let mut edge_pool: Vec<SubScanEdge> = Vec::with_capacity(segs.len());

    for &(rx0, ry0, rx1, ry1) in segs {
        if (ry1 - ry0).abs() <= 1.0e-7 {
            continue;
        }
        let (x_top, y_top, x_bot, y_bot, winding) = if ry0 < ry1 {
            (rx0 as f64, ry0 as f64, rx1 as f64, ry1 as f64, 1i32)
        } else {
            (rx1 as f64, ry1 as f64, rx0 as f64, ry0 as f64, -1i32)
        };

        let first_sy = ((y_top * 4.0 - 0.5).ceil() as i32).max(sy_min);
        let end_sy = ((y_bot * 4.0 - 0.5).ceil() as i32).min(sy_max);
        if first_sy >= end_sy {
            continue;
        }

        let inv_dy = (x_bot - x_top) / (y_bot - y_top);
        let y_sample0 = ((first_sy as f64) + 0.5) * 0.25;
        let x_sample0 = x_top + (y_sample0 - y_top) * inv_dy;
        let dx_per_sub = inv_dy * 0.25;

        let x_q16 = (x_sample0 * 65536.0).round() as i64;
        let dx_q16 = (dx_per_sub * 65536.0).round() as i64;
        let b_idx = (first_sy - sy_min) as usize;
        let head = buckets[b_idx];
        let edge_idx = edge_pool.len() as u32;
        edge_pool.push(SubScanEdge {
            sy_end: end_sy,
            x_q16,
            dx_q16,
            winding,
            next_in_bucket: head,
        });
        buckets[b_idx] = edge_idx;
    }

    if edge_pool.is_empty() {
        return Ok(PixelCoverageMask::empty());
    }

    let w_usize = bbox.width() as usize;
    let h_usize = bbox.height() as usize;
    let mut alphas = vec![0u8; w_usize * h_usize];
    let mut row_masks = vec![0u16; w_usize];
    let mut active: Vec<SubScanEdge> = Vec::with_capacity(32);

    for py in bbox.y0..bbox.y1 {
        row_masks.fill(0);
        for s in 0..4i32 {
            let sy = py * 4 + s;
            let b_idx = (sy - sy_min) as usize;
            let mut cur = buckets[b_idx];
            while cur != BUCKET_END {
                let e = edge_pool[cur as usize];
                active.push(e);
                cur = e.next_in_bucket;
            }

            active.retain(|e| e.sy_end > sy);

            if active.len() >= 2 {
                for i in 1..active.len() {
                    let key = active[i];
                    let mut j = i;
                    while j > 0 && active[j - 1].x_q16 > key.x_q16 {
                        active[j] = active[j - 1];
                        j -= 1;
                    }
                    active[j] = key;
                }

                let sub_shift = (s as u32) * 4;
                match fill_rule {
                    FillRule::EvenOdd => {
                        let pairs = active.len() / 2;
                        for p in 0..pairs {
                            let xl = active[2 * p].x_q16;
                            let xr = active[2 * p + 1].x_q16;
                            paint_subscan_span_u16(
                                &mut row_masks,
                                bbox.x0,
                                bbox.x1,
                                sub_shift,
                                xl,
                                xr,
                            );
                        }
                    }
                    FillRule::NonZero => {
                        let mut w_acc = 0i32;
                        let mut span_start = 0i64;
                        for e in &active {
                            let prev = w_acc;
                            w_acc += e.winding;
                            if prev == 0 && w_acc != 0 {
                                span_start = e.x_q16;
                            } else if prev != 0 && w_acc == 0 {
                                paint_subscan_span_u16(
                                    &mut row_masks,
                                    bbox.x0,
                                    bbox.x1,
                                    sub_shift,
                                    span_start,
                                    e.x_q16,
                                );
                            }
                        }
                    }
                }
            }

            for e in &mut active {
                e.x_q16 += e.dx_q16;
            }
        }

        let out_row = ((py - bbox.y0) as usize) * w_usize;
        for (lx, &mask) in row_masks.iter().enumerate() {
            if mask != 0 {
                let hits = mask.count_ones();
                alphas[out_row + lx] = ((hits * 255 + 8) >> 4) as u8;
            }
        }
    }

    Ok(PixelCoverageMask {
        x0: bbox.x0.max(0) as u32,
        y0: bbox.y0.max(0) as u32,
        width: bbox.width(),
        height: bbox.height(),
        alphas,
    })
}

/// Fixed-point 1.0 coverage unit for analytic scanline area integration (Q14).
const ANALYTIC_ONE_I32: i32 = 16_384;
const ANALYTIC_ONE_U32: u32 = 16_384;
const ANALYTIC_ONE_F32: f32 = 16_384.0;

/// Converts an accumulated Q14 analytic signed winding value into a 0..=255 coverage byte.
#[inline]
pub(crate) const fn analytic_winding_to_alpha_u8(acc: i32, fill_rule: FillRule) -> u8 {
    let a = match fill_rule {
        FillRule::NonZero => {
            let mag = acc.unsigned_abs();
            if mag >= ANALYTIC_ONE_U32 {
                ANALYTIC_ONE_U32
            } else {
                mag
            }
        }
        FillRule::EvenOdd => {
            let m = acc.unsigned_abs() & ((ANALYTIC_ONE_U32 * 2) - 1);
            if m > ANALYTIC_ONE_U32 {
                (ANALYTIC_ONE_U32 * 2) - m
            } else {
                m
            }
        }
    };
    ((a * 255 + (ANALYTIC_ONE_U32 >> 1)) >> 14) as u8
}

/// Accumulates exact Q14 signed-area scanline deltas into `deltas` (row stride `bbox.width() + 1`).
/// Returns the clipped integer bounding box if any non-empty coverage region overlaps `clip_bounds`.
pub(crate) fn accumulate_analytic_deltas(
    segs: &[(f32, f32, f32, f32)],
    clip_bounds: IntRectPx,
    deltas: &mut Vec<i32>,
) -> Option<IntRectPx> {
    if segs.is_empty() || clip_bounds.is_empty() {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(x0, y0, x1, y1) in segs {
        min_x = min_x.min(x0.min(x1));
        min_y = min_y.min(y0.min(y1));
        max_x = max_x.max(x0.max(x1));
        max_y = max_y.max(y0.max(y1));
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return None;
    }

    let raw_box = IntRectPx::new(
        min_x.floor() as i32,
        min_y.floor() as i32,
        max_x.ceil() as i32,
        max_y.ceil() as i32,
    );
    let bbox = raw_box.intersect(clip_bounds);
    if bbox.is_empty() {
        return None;
    }

    let w_usize = bbox.width() as usize;
    let h_usize = bbox.height() as usize;
    let stride = w_usize + 1;
    let needed = stride * h_usize;
    deltas.clear();
    deltas.resize(needed, 0);

    let clip_x0_f = bbox.x0 as f32;
    let clip_x1_f = bbox.x1 as f32;
    let clip_y0_f = bbox.y0 as f32;
    let clip_y1_f = bbox.y1 as f32;

    for &(rx0, ry0, rx1, ry1) in segs {
        if (ry1 - ry0).abs() <= 1.0e-7 {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1, winding) = if ry0 < ry1 {
            (rx0, ry0, rx1, ry1, 1i32)
        } else {
            (rx1, ry1, rx0, ry0, -1i32)
        };
        if y1 <= clip_y0_f || y0 >= clip_y1_f {
            continue;
        }
        let dx_dy = (x1 - x0) / (y1 - y0);
        if y0 < clip_y0_f {
            x0 += (clip_y0_f - y0) * dx_dy;
            y0 = clip_y0_f;
        }
        if y1 > clip_y1_f {
            x1 += (clip_y1_f - y1) * dx_dy;
            y1 = clip_y1_f;
        }
        if y1 <= y0 {
            continue;
        }

        let py_start = (y0.floor() as i32).max(bbox.y0);
        let py_end = (y1.ceil() as i32).min(bbox.y1);
        let mut cur_y = y0;
        let mut cur_x = x0;

        for py in py_start..py_end {
            let next_y = ((py + 1) as f32).min(y1);
            let next_x = if py + 1 >= py_end {
                x1
            } else {
                x0 + (next_y - y0) * dx_dy
            };
            let py_f = py as f32;
            let y0_q = ((cur_y - py_f) * ANALYTIC_ONE_F32)
                .round()
                .clamp(0.0, ANALYTIC_ONE_F32) as i32;
            let y1_q = ((next_y - py_f) * ANALYTIC_ONE_F32)
                .round()
                .clamp(0.0, ANALYTIC_ONE_F32) as i32;
            let dh_q = y1_q - y0_q;
            if dh_q == 0 {
                cur_y = next_y;
                cur_x = next_x;
                continue;
            }
            let total_full_q = if winding > 0 { dh_q } else { -dh_q };
            let row_off = ((py - bbox.y0) as usize) * stride;
            let row_slice = &mut deltas[row_off..row_off + stride];

            let (lx_f, rx_f) = if cur_x <= next_x {
                (cur_x, next_x)
            } else {
                (next_x, cur_x)
            };

            if rx_f <= clip_x0_f {
                row_slice[0] += total_full_q;
            } else if lx_f < clip_x1_f {
                let px_min = lx_f.floor() as i32;
                if rx_f <= (px_min + 1) as f32 {
                    if px_min < bbox.x0 {
                        row_slice[0] += total_full_q;
                    } else if px_min < bbox.x1 {
                        let x_mid_rel = (0.5 * (lx_f + rx_f) - (px_min as f32)).clamp(0.0, 1.0);
                        let right_q = ((total_full_q as f32) * x_mid_rel).round() as i32;
                        let left_q = total_full_q - right_q;
                        let idx = (px_min - bbox.x0) as usize;
                        row_slice[idx] += left_q;
                        row_slice[idx + 1] += right_q;
                    }
                } else {
                    let span_x = (rx_f - lx_f).max(1.0e-7);
                    let inv_span_x = 1.0 / span_x;
                    let mut acc_q = 0i32;

                    if lx_f < clip_x0_f {
                        let t_left = ((rx_f.min(clip_x0_f) - lx_f) * inv_span_x).clamp(0.0, 1.0);
                        let sub_q = ((total_full_q as f32) * t_left).round() as i32;
                        row_slice[0] += sub_q;
                        acc_q = sub_q;
                    }

                    let col_start = px_min.max(bbox.x0);
                    let col_end = (rx_f.ceil() as i32).min(bbox.x1);
                    for px in col_start..col_end {
                        let cx0 = lx_f.max(px as f32);
                        let cx1 = rx_f.min((px + 1) as f32);
                        if cx1 <= cx0 {
                            continue;
                        }
                        let t_end = ((cx1 - lx_f) * inv_span_x).clamp(0.0, 1.0);
                        let target_q = if cx1 >= rx_f - 1.0e-6 {
                            total_full_q
                        } else {
                            ((total_full_q as f32) * t_end).round() as i32
                        };
                        let sub_q = target_q - acc_q;
                        acc_q = target_q;
                        let x_mid_rel = (0.5 * (cx0 + cx1) - (px as f32)).clamp(0.0, 1.0);
                        let right_q = ((sub_q as f32) * x_mid_rel).round() as i32;
                        let left_q = sub_q - right_q;
                        let idx = (px - bbox.x0) as usize;
                        row_slice[idx] += left_q;
                        row_slice[idx + 1] += right_q;
                    }
                }
            }

            cur_y = next_y;
            cur_x = next_x;
        }
    }

    let _ = ANALYTIC_ONE_I32;
    Some(bbox)
}

/// Rasterizes flattened line segments using exact 256-level analytic scanline area coverage.
pub(crate) fn rasterize_segments_coverage_analytic(
    segs: &[(f32, f32, f32, f32)],
    fill_rule: FillRule,
    clip_bounds: IntRectPx,
) -> Result<PixelCoverageMask, RasterError> {
    let mut deltas = Vec::new();
    let Some(bbox) = accumulate_analytic_deltas(segs, clip_bounds, &mut deltas) else {
        return Ok(PixelCoverageMask::empty());
    };
    let w_usize = bbox.width() as usize;
    let h_usize = bbox.height() as usize;
    let stride = w_usize + 1;
    let mut alphas = vec![0u8; w_usize * h_usize];

    for ly in 0..h_usize {
        let delta_row = &deltas[ly * stride..ly * stride + w_usize];
        let out_row = &mut alphas[ly * w_usize..(ly + 1) * w_usize];
        let mut acc = 0i32;
        for lx in 0..w_usize {
            acc += delta_row[lx];
            if acc != 0 {
                out_row[lx] = analytic_winding_to_alpha_u8(acc, fill_rule);
            }
        }
    }

    Ok(PixelCoverageMask {
        x0: bbox.x0.max(0) as u32,
        y0: bbox.y0.max(0) as u32,
        width: bbox.width(),
        height: bbox.height(),
        alphas,
    })
}

/// Rasterizes a `RasterPath2D` into a 256-level analytic coverage mask bounded by `clip_bounds`.
pub(crate) fn rasterize_path_coverage_analytic(
    path: &RasterPath2D,
    fill_rule: FillRule,
    clip_bounds: IntRectPx,
    budget: &SecurityBudget,
) -> Result<PixelCoverageMask, RasterError> {
    budget.validate()?;
    if path.is_empty() || clip_bounds.is_empty() {
        return Ok(PixelCoverageMask::empty());
    }
    let segs = path.flatten_segments_px(0.125, true, budget)?;
    if segs.is_empty() {
        return Ok(PixelCoverageMask::empty());
    }
    rasterize_segments_coverage_analytic(&segs, fill_rule, clip_bounds)
}

/// Symmetrically widens a single scanline's 0..=255 coverage row on both left and right edges by
/// `radius_px` (`0.0..=0.5`) without shifting horizontal glyph centroids.
pub(crate) fn smooth_coverage_row_symmetric(src: &[u8], dst: &mut [u8], radius_px: f32) {
    let w = src.len();
    if w == 0 || dst.len() < w {
        return;
    }
    let r = radius_px.clamp(0.0, 0.5);
    let r_q8 = (r * 256.0).round() as u32;
    if r_q8 == 0 {
        dst[..w].copy_from_slice(src);
        return;
    }
    for x in 0..w {
        let c = src[x] as u32;
        let left = if x > 0 { src[x - 1] as u32 } else { 0 };
        let right = if x + 1 < w { src[x + 1] as u32 } else { 0 };
        let nbr = left.max(right);
        let out = if nbr > c {
            c + (((nbr - c) * r_q8 + 128) >> 8)
        } else {
            c
        };
        dst[x] = out.min(255) as u8;
    }
}

/// Dilates a single scanline's 0..=255 coverage row horizontally right by `shift_px` for synthetic bold.
pub(crate) fn dilate_coverage_row_horizontal(src: &[u8], dst: &mut [u8], shift_px: f32) {
    let w = src.len();
    if w == 0 || dst.len() < w {
        return;
    }
    let s = shift_px.clamp(0.0, 3.0);
    if s <= 1.0e-4 {
        dst[..w].copy_from_slice(src);
        return;
    }
    let whole = s.floor() as usize;
    let frac_q8 = ((s - (whole as f32)) * 256.0).round() as u32;
    let inv_q8 = 256 - frac_q8;

    for x in 0..w {
        let mut best = src[x];
        let max_k = whole.min(x);
        for k in 1..=max_k {
            let v = src[x - k];
            if v > best {
                best = v;
            }
        }
        if frac_q8 > 0 && x > whole {
            let cur_w = src[x - whole] as u32;
            let prev_w = src[x - whole - 1] as u32;
            let interp = ((cur_w * inv_q8 + prev_w * frac_q8 + 128) >> 8) as u8;
            if interp > best {
                best = interp;
            }
        }
        dst[x] = best;
    }
}

pub fn naive_point_in_poly_supersample_4x4(
    segs: &[(f32, f32, f32, f32)],
    fill_rule: FillRule,
    clip_bounds: IntRectPx,
) -> PixelCoverageMask {
    if segs.is_empty() || clip_bounds.is_empty() {
        return PixelCoverageMask::empty();
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(x0, y0, x1, y1) in segs {
        min_x = min_x.min(x0.min(x1));
        min_y = min_y.min(y0.min(y1));
        max_x = max_x.max(x0.max(x1));
        max_y = max_y.max(y0.max(y1));
    }
    let bbox = IntRectPx::new(
        min_x.floor() as i32,
        min_y.floor() as i32,
        max_x.ceil() as i32,
        max_y.ceil() as i32,
    )
    .intersect(clip_bounds);
    if bbox.is_empty() {
        return PixelCoverageMask::empty();
    }

    let w_usize = bbox.width() as usize;
    let h_usize = bbox.height() as usize;
    let mut alphas = vec![0u8; w_usize * h_usize];

    for py in bbox.y0..bbox.y1 {
        let row_off = ((py - bbox.y0) as usize) * w_usize;
        for px in bbox.x0..bbox.x1 {
            let mut hits = 0u32;
            for s in 0..4 {
                let sy = (py as f32) + ((2 * s + 1) as f32) * 0.125;
                for k in 0..4 {
                    let sx = (px as f32) + ((2 * k + 1) as f32) * 0.125;
                    if point_in_segments(segs, sx, sy, fill_rule) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                alphas[row_off + ((px - bbox.x0) as usize)] = ((hits * 255 + 8) >> 4) as u8;
            }
        }
    }

    PixelCoverageMask {
        x0: bbox.x0.max(0) as u32,
        y0: bbox.y0.max(0) as u32,
        width: bbox.width(),
        height: bbox.height(),
        alphas,
    }
}

#[inline]
fn point_in_segments(segs: &[(f32, f32, f32, f32)], sx: f32, sy: f32, fill_rule: FillRule) -> bool {
    let mut winding = 0i32;
    let mut parity = false;
    for &(x0, y0, x1, y1) in segs {
        if (y0 <= sy && y1 > sy) || (y1 <= sy && y0 > sy) {
            let t = (sy - y0) / (y1 - y0);
            let x_cross = x0 + t * (x1 - x0);
            if sx < x_cross {
                parity = !parity;
                if y0 < y1 {
                    winding += 1;
                } else {
                    winding -= 1;
                }
            }
        }
    }
    match fill_rule {
        FillRule::EvenOdd => parity,
        FillRule::NonZero => winding != 0,
    }
}

pub const TILE_SIZE_PX: u32 = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileDirtyBitmask64 {
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub tiles_x: u32,
    pub tiles_y: u32,
    pub dirty_words: Vec<u64>,
    pub tile_digests: Vec<u64>,
}

impl TileDirtyBitmask64 {
    pub fn new_all_dirty(canvas_width: u32, canvas_height: u32) -> Self {
        let tiles_x = canvas_width.max(1).div_ceil(TILE_SIZE_PX);
        let tiles_y = canvas_height.max(1).div_ceil(TILE_SIZE_PX);
        let total_tiles = (tiles_x as usize) * (tiles_y as usize);
        let words = total_tiles.div_ceil(64);
        let mut dirty_words = vec![u64::MAX; words];
        let rem = total_tiles % 64;
        if rem != 0 && !dirty_words.is_empty() {
            let last = dirty_words.len() - 1;
            dirty_words[last] = (1u64 << rem) - 1;
        }
        Self {
            canvas_width,
            canvas_height,
            tiles_x,
            tiles_y,
            dirty_words,
            tile_digests: vec![0u64; total_tiles],
        }
    }

    pub fn new_clean(canvas_width: u32, canvas_height: u32) -> Self {
        let tiles_x = canvas_width.max(1).div_ceil(TILE_SIZE_PX);
        let tiles_y = canvas_height.max(1).div_ceil(TILE_SIZE_PX);
        let total_tiles = (tiles_x as usize) * (tiles_y as usize);
        let words = total_tiles.div_ceil(64);
        Self {
            canvas_width,
            canvas_height,
            tiles_x,
            tiles_y,
            dirty_words: vec![0u64; words],
            tile_digests: vec![0u64; total_tiles],
        }
    }

    #[inline]
    pub fn total_tiles(&self) -> usize {
        (self.tiles_x as usize) * (self.tiles_y as usize)
    }

    #[inline]
    pub fn clear_dirty(&mut self) {
        self.dirty_words.fill(0);
    }

    #[inline]
    pub fn mark_tile_dirty(&mut self, tx: u32, ty: u32) {
        if tx >= self.tiles_x || ty >= self.tiles_y {
            return;
        }
        let idx = (ty as usize) * (self.tiles_x as usize) + (tx as usize);
        self.dirty_words[idx >> 6] |= 1u64 << (idx & 63);
    }

    pub fn mark_rect_px_dirty(&mut self, rect: IntRectPx) {
        let canvas = IntRectPx::new(0, 0, self.canvas_width as i32, self.canvas_height as i32);
        let clipped = rect.intersect(canvas);
        if clipped.is_empty() {
            return;
        }
        let tx0 = (clipped.x0 as u32) / TILE_SIZE_PX;
        let ty0 = (clipped.y0 as u32) / TILE_SIZE_PX;
        let tx1 = ((clipped.x1 as u32).saturating_sub(1)) / TILE_SIZE_PX;
        let ty1 = ((clipped.y1 as u32).saturating_sub(1)) / TILE_SIZE_PX;
        for ty in ty0..=ty1.min(self.tiles_y.saturating_sub(1)) {
            for tx in tx0..=tx1.min(self.tiles_x.saturating_sub(1)) {
                self.mark_tile_dirty(tx, ty);
            }
        }
    }

    pub fn mark_rect_q26_dirty(&mut self, rect_pt: RectQ26, dpi: u32) {
        let scale = (dpi.max(1) as f32) / (72.0 * 64.0);
        let px_rect = IntRectPx::new(
            ((rect_pt.min_x.0 as f32) * scale).floor() as i32 - 2,
            ((rect_pt.min_y.0 as f32) * scale).floor() as i32 - 2,
            ((rect_pt.max_x.0 as f32) * scale).ceil() as i32 + 2,
            ((rect_pt.max_y.0 as f32) * scale).ceil() as i32 + 2,
        );
        self.mark_rect_px_dirty(px_rect);
    }

    pub fn update_digests_and_mark_changed(&mut self, next_digests: &[u64]) -> usize {
        self.clear_dirty();
        let n = self.tile_digests.len().min(next_digests.len());
        let mut changed = 0usize;
        for (idx, &next_d) in next_digests.iter().enumerate().take(n) {
            if self.tile_digests[idx] != next_d {
                self.tile_digests[idx] = next_d;
                self.dirty_words[idx >> 6] |= 1u64 << (idx & 63);
                changed += 1;
            }
        }
        changed
    }

    #[inline]
    pub fn dirty_tile_count(&self) -> usize {
        self.dirty_words
            .iter()
            .map(|w| w.count_ones() as usize)
            .sum()
    }

    #[inline]
    pub fn tile_bounds_px(&self, tile_index: usize) -> IntRectPx {
        let tx = (tile_index % (self.tiles_x as usize)) as u32;
        let ty = (tile_index / (self.tiles_x as usize)) as u32;
        let x0 = (tx * TILE_SIZE_PX) as i32;
        let y0 = (ty * TILE_SIZE_PX) as i32;
        let x1 = ((tx + 1) * TILE_SIZE_PX).min(self.canvas_width) as i32;
        let y1 = ((ty + 1) * TILE_SIZE_PX).min(self.canvas_height) as i32;
        IntRectPx::new(x0, y0, x1, y1)
    }

    pub fn collect_dirty_tile_rects_tzcnt(&self) -> Vec<(usize, IntRectPx)> {
        let total = self.total_tiles();
        let mut out = Vec::with_capacity(self.dirty_tile_count());
        for (w_idx, &word_init) in self.dirty_words.iter().enumerate() {
            let mut w = word_init;
            while w != 0 {
                let bit = w.trailing_zeros() as usize;
                let tile_idx = (w_idx << 6) + bit;
                if tile_idx < total {
                    out.push((tile_idx, self.tile_bounds_px(tile_idx)));
                }
                w &= w - 1;
            }
        }
        out
    }
}
