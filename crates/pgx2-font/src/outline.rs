#![forbid(unsafe_code)]

use pgx2_contracts::{PointQ26, Q26Pt, RectQ26};

/// Represents `DesignPoint` (design point) in `outline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DesignPoint {
    pub x: i32,
    pub y: i32,
}

impl DesignPoint {
    /// Creates a new `DesignPoint` instance.
    #[inline]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// Executes `midpoint` on `DesignPoint`.
    #[inline]
    pub const fn midpoint(self, other: Self) -> Self {
        Self {
            x: (self.x + other.x) / 2,
            y: (self.y + other.y) / 2,
        }
    }
}

/// Enumerates `DesignOutlineCmd` variants for `outline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesignOutlineCmd {
    MoveTo(DesignPoint),
    LineTo(DesignPoint),
    QuadTo(DesignPoint, DesignPoint),
    CubicTo(DesignPoint, DesignPoint, DesignPoint),
    Close,
}

/// Represents `DesignGlyphOutline` (design glyph outline) in `outline`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesignGlyphOutline {
    pub glyph_id: u16,
    pub contour_count: u16,
    pub is_compound: bool,
    pub min_x: i32,
    pub min_y: i32,
    pub max_x: i32,
    pub max_y: i32,
    pub commands: Vec<DesignOutlineCmd>,
}

impl DesignGlyphOutline {
    /// Executes `empty` on `DesignGlyphOutline`.
    pub fn empty(glyph_id: u16) -> Self {
        Self {
            glyph_id,
            ..Self::default()
        }
    }

    /// Returns whether `DesignGlyphOutline` satisfies `is_empty`.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Executes `recompute_control_bounds` on `DesignGlyphOutline`.
    pub fn recompute_control_bounds(&mut self) {
        let mut has_pt = false;
        let mut x0 = i32::MAX;
        let mut y0 = i32::MAX;
        let mut x1 = i32::MIN;
        let mut y1 = i32::MIN;

        let mut acc = |p: DesignPoint| {
            has_pt = true;
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        };

        for &cmd in &self.commands {
            match cmd {
                DesignOutlineCmd::MoveTo(p) | DesignOutlineCmd::LineTo(p) => acc(p),
                DesignOutlineCmd::QuadTo(c, p) => {
                    acc(c);
                    acc(p);
                }
                DesignOutlineCmd::CubicTo(c1, c2, p) => {
                    acc(c1);
                    acc(c2);
                    acc(p);
                }
                DesignOutlineCmd::Close => {}
            }
        }

        if has_pt {
            self.min_x = x0;
            self.min_y = y0;
            self.max_x = x1;
            self.max_y = y1;
        } else {
            self.min_x = 0;
            self.min_y = 0;
            self.max_x = 0;
            self.max_y = 0;
        }
    }

    /// Executes `scale_to_page_q26` on `DesignGlyphOutline`.
    pub fn scale_to_page_q26(
        &self,
        units_per_em: u16,
        font_size: Q26Pt,
        origin: PointQ26,
        oblique_shear_q16: i32,
    ) -> GlyphOutline {
        let upem = (units_per_em.max(1)) as i64;
        let size_q = font_size.0 as i64;
        let map_pt = |dp: DesignPoint| -> PointQ26 {
            let sheared_x = (dp.x as i64) + (((dp.y as i64) * (oblique_shear_q16 as i64)) >> 16);
            let dx = divide_rounded_i64(sheared_x * size_q, upem) as i32;
            let dy = divide_rounded_i64((dp.y as i64) * size_q, upem) as i32;
            PointQ26 {
                x: Q26Pt(origin.x.0.saturating_add(dx)),
                y: Q26Pt(origin.y.0.saturating_sub(dy)),
            }
        };

        let mut cmds = Vec::with_capacity(self.commands.len());
        let mut has_pt = false;
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;

        let mut touch = |p: PointQ26| {
            has_pt = true;
            min_x = min_x.min(p.x.0);
            min_y = min_y.min(p.y.0);
            max_x = max_x.max(p.x.0);
            max_y = max_y.max(p.y.0);
        };

        for &cmd in &self.commands {
            match cmd {
                DesignOutlineCmd::MoveTo(p) => {
                    let mp = map_pt(p);
                    touch(mp);
                    cmds.push(OutlineCommand::MoveTo(mp));
                }
                DesignOutlineCmd::LineTo(p) => {
                    let mp = map_pt(p);
                    touch(mp);
                    cmds.push(OutlineCommand::LineTo(mp));
                }
                DesignOutlineCmd::QuadTo(c, p) => {
                    let mc = map_pt(c);
                    let mp = map_pt(p);
                    touch(mc);
                    touch(mp);
                    cmds.push(OutlineCommand::QuadTo(mc, mp));
                }
                DesignOutlineCmd::CubicTo(c1, c2, p) => {
                    let mc1 = map_pt(c1);
                    let mc2 = map_pt(c2);
                    let mp = map_pt(p);
                    touch(mc1);
                    touch(mc2);
                    touch(mp);
                    cmds.push(OutlineCommand::CubicTo(mc1, mc2, mp));
                }
                DesignOutlineCmd::Close => cmds.push(OutlineCommand::Close),
            }
        }

        let bounds = if has_pt {
            RectQ26 {
                min_x: Q26Pt(min_x),
                min_y: Q26Pt(min_y),
                max_x: Q26Pt(max_x),
                max_y: Q26Pt(max_y),
            }
        } else {
            RectQ26::from_xywh(origin.x, origin.y, Q26Pt::ZERO, Q26Pt::ZERO)
        };

        GlyphOutline {
            glyph_id: self.glyph_id,
            contour_count: self.contour_count,
            is_compound: self.is_compound,
            bounds,
            commands: cmds,
        }
    }
}

/// Enumerates `OutlineCommand` variants for `outline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineCommand {
    MoveTo(PointQ26),
    LineTo(PointQ26),
    QuadTo(PointQ26, PointQ26),
    CubicTo(PointQ26, PointQ26, PointQ26),
    Close,
}

/// Represents `GlyphOutline` (glyph outline) in `outline`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphOutline {
    pub glyph_id: u16,
    pub contour_count: u16,
    pub is_compound: bool,
    pub bounds: RectQ26,
    pub commands: Vec<OutlineCommand>,
}

impl GlyphOutline {
    /// Converts `GlyphOutline` using `to_svg_path_d`.
    pub fn to_svg_path_d(&self, dpi: u32) -> String {
        if self.commands.is_empty() {
            return String::new();
        }
        let scale = (dpi.max(1) as f32) / (72.0 * 64.0);
        let mut d = String::with_capacity(self.commands.len() * 20);
        for cmd in &self.commands {
            if !d.is_empty() {
                d.push(' ');
            }
            match *cmd {
                OutlineCommand::MoveTo(p) => {
                    d.push_str(&format!(
                        "M{:.2} {:.2}",
                        (p.x.0 as f32) * scale,
                        (p.y.0 as f32) * scale
                    ));
                }
                OutlineCommand::LineTo(p) => {
                    d.push_str(&format!(
                        "L{:.2} {:.2}",
                        (p.x.0 as f32) * scale,
                        (p.y.0 as f32) * scale
                    ));
                }
                OutlineCommand::QuadTo(c, p) => {
                    d.push_str(&format!(
                        "Q{:.2} {:.2} {:.2} {:.2}",
                        (c.x.0 as f32) * scale,
                        (c.y.0 as f32) * scale,
                        (p.x.0 as f32) * scale,
                        (p.y.0 as f32) * scale
                    ));
                }
                OutlineCommand::CubicTo(c1, c2, p) => {
                    d.push_str(&format!(
                        "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                        (c1.x.0 as f32) * scale,
                        (c1.y.0 as f32) * scale,
                        (c2.x.0 as f32) * scale,
                        (c2.y.0 as f32) * scale,
                        (p.x.0 as f32) * scale,
                        (p.y.0 as f32) * scale
                    ));
                }
                OutlineCommand::Close => d.push('Z'),
            }
        }
        d
    }

    /// Executes `flatten_polyline` on `GlyphOutline`.
    pub fn flatten_polyline(&self, tolerance_q26: i32) -> Vec<Vec<PointQ26>> {
        let tol = tolerance_q26.max(4) as i64;
        let mut contours: Vec<Vec<PointQ26>> = Vec::new();
        let mut current: Vec<PointQ26> = Vec::new();
        let mut cur_pt = PointQ26::default();
        let mut start_pt = PointQ26::default();

        for &cmd in &self.commands {
            match cmd {
                OutlineCommand::MoveTo(p) => {
                    if current.len() >= 2 {
                        contours.push(std::mem::take(&mut current));
                    } else {
                        current.clear();
                    }
                    cur_pt = p;
                    start_pt = p;
                    current.push(p);
                }
                OutlineCommand::LineTo(p) => {
                    current.push(p);
                    cur_pt = p;
                }
                OutlineCommand::QuadTo(c, p) => {
                    flatten_quad_recursive(cur_pt, c, p, tol, 0, &mut current);
                    cur_pt = p;
                }
                OutlineCommand::CubicTo(c1, c2, p) => {
                    flatten_cubic_recursive(cur_pt, c1, c2, p, tol, 0, &mut current);
                    cur_pt = p;
                }
                OutlineCommand::Close => {
                    if !current.is_empty() && cur_pt != start_pt {
                        current.push(start_pt);
                    }
                    if current.len() >= 2 {
                        contours.push(std::mem::take(&mut current));
                    } else {
                        current.clear();
                    }
                    cur_pt = start_pt;
                }
            }
        }
        if current.len() >= 2 {
            contours.push(current);
        }
        contours
    }

    /// Executes `tight_ink_bounds` on `GlyphOutline`.
    pub fn tight_ink_bounds(&self, tolerance_q26: i32) -> RectQ26 {
        let polys = self.flatten_polyline(tolerance_q26);
        let mut has = false;
        let mut x0 = i32::MAX;
        let mut y0 = i32::MAX;
        let mut x1 = i32::MIN;
        let mut y1 = i32::MIN;
        for poly in &polys {
            for p in poly {
                has = true;
                x0 = x0.min(p.x.0);
                y0 = y0.min(p.y.0);
                x1 = x1.max(p.x.0);
                y1 = y1.max(p.y.0);
            }
        }
        if has {
            RectQ26 {
                min_x: Q26Pt(x0),
                min_y: Q26Pt(y0),
                max_x: Q26Pt(x1),
                max_y: Q26Pt(y1),
            }
        } else {
            self.bounds
        }
    }
}

#[inline]
const fn divide_rounded_i64(num: i64, den: i64) -> i64 {
    if num >= 0 {
        (num + den / 2) / den
    } else {
        (num - den / 2) / den
    }
}

#[inline]
const fn mid_q26(a: PointQ26, b: PointQ26) -> PointQ26 {
    PointQ26 {
        x: Q26Pt(((a.x.0 as i64 + b.x.0 as i64) / 2) as i32),
        y: Q26Pt(((a.y.0 as i64 + b.y.0 as i64) / 2) as i32),
    }
}

fn flatten_quad_recursive(
    p0: PointQ26,
    p1: PointQ26,
    p2: PointQ26,
    tol: i64,
    depth: u8,
    out: &mut Vec<PointQ26>,
) {
    let dev_x = ((p0.x.0 as i64) + (p2.x.0 as i64) - 2 * (p1.x.0 as i64)).abs();
    let dev_y = ((p0.y.0 as i64) + (p2.y.0 as i64) - 2 * (p1.y.0 as i64)).abs();
    if depth >= 8 || (dev_x <= tol * 4 && dev_y <= tol * 4) {
        out.push(p2);
        return;
    }
    let m01 = mid_q26(p0, p1);
    let m12 = mid_q26(p1, p2);
    let mid = mid_q26(m01, m12);
    flatten_quad_recursive(p0, m01, mid, tol, depth + 1, out);
    flatten_quad_recursive(mid, m12, p2, tol, depth + 1, out);
}

fn flatten_cubic_recursive(
    p0: PointQ26,
    p1: PointQ26,
    p2: PointQ26,
    p3: PointQ26,
    tol: i64,
    depth: u8,
    out: &mut Vec<PointQ26>,
) {
    let d1x = (2 * (p0.x.0 as i64) + (p3.x.0 as i64) - 3 * (p1.x.0 as i64)).abs();
    let d1y = (2 * (p0.y.0 as i64) + (p3.y.0 as i64) - 3 * (p1.y.0 as i64)).abs();
    let d2x = ((p0.x.0 as i64) + 2 * (p3.x.0 as i64) - 3 * (p2.x.0 as i64)).abs();
    let d2y = ((p0.y.0 as i64) + 2 * (p3.y.0 as i64) - 3 * (p2.y.0 as i64)).abs();
    if depth >= 8 || (d1x.max(d2x) <= tol * 6 && d1y.max(d2y) <= tol * 6) {
        out.push(p3);
        return;
    }
    let m01 = mid_q26(p0, p1);
    let m12 = mid_q26(p1, p2);
    let m23 = mid_q26(p2, p3);
    let m012 = mid_q26(m01, m12);
    let m123 = mid_q26(m12, m23);
    let mid = mid_q26(m012, m123);
    flatten_cubic_recursive(p0, m01, m012, mid, tol, depth + 1, out);
    flatten_cubic_recursive(mid, m123, m23, p3, tol, depth + 1, out);
}
