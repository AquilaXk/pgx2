#![forbid(unsafe_code)]

use crate::bezier::{BezierPath, PointF32, RectF32, SubpathPolyline};
use std::f32::consts::PI;

/// Enumerates `FillRule` variants for `path_ops`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

impl FillRule {
    /// Executes `svg_attr` on `FillRule`.
    #[inline]
    pub const fn svg_attr(self) -> &'static str {
        match self {
            Self::NonZero => "nonzero",
            Self::EvenOdd => "evenodd",
        }
    }
}

/// Enumerates `OffsetJoinStyle` variants for `path_ops`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OffsetJoinStyle {
    Miter { miter_limit: f32 },
    Round,
    Bevel,
}

impl Default for OffsetJoinStyle {
    fn default() -> Self {
        Self::Miter { miter_limit: 3.0 }
    }
}

/// Computes or performs `polygon_signed_area_f32` in `path_ops`.
pub fn polygon_signed_area_f32(poly: &[PointF32]) -> f32 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

/// Computes or performs `polygon_area_abs_f32` in `path_ops`.
pub fn polygon_area_abs_f32(poly: &[PointF32]) -> f32 {
    polygon_signed_area_f32(poly).abs()
}

/// Computes or performs `polygon_centroid_f32` in `path_ops`.
pub fn polygon_centroid_f32(poly: &[PointF32]) -> PointF32 {
    if poly.is_empty() {
        return PointF32::ZERO;
    }
    if poly.len() < 3 {
        let mut sx = 0.0f32;
        let mut sy = 0.0f32;
        for &p in poly {
            sx += p.x;
            sy += p.y;
        }
        let inv = 1.0 / (poly.len() as f32);
        return PointF32::new(sx * inv, sy * inv);
    }
    let mut area2 = 0.0f32;
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let cross = a.x * b.y - b.x * a.y;
        area2 += cross;
        cx += (a.x + b.x) * cross;
        cy += (a.y + b.y) * cross;
    }
    if area2.abs() <= 1.0e-6 {
        let mut sx = 0.0f32;
        let mut sy = 0.0f32;
        for &p in poly {
            sx += p.x;
            sy += p.y;
        }
        let inv = 1.0 / (poly.len() as f32);
        PointF32::new(sx * inv, sy * inv)
    } else {
        let inv = 1.0 / (3.0 * area2);
        PointF32::new(cx * inv, cy * inv)
    }
}

/// Computes or performs `ensure_clockwise_screen` in `path_ops`.
pub fn ensure_clockwise_screen(poly: &mut [PointF32]) {
    if polygon_signed_area_f32(poly) < 0.0 {
        poly.reverse();
    }
}

/// Computes or performs `ensure_ccw_screen` in `path_ops`.
pub fn ensure_ccw_screen(poly: &mut [PointF32]) {
    if polygon_signed_area_f32(poly) > 0.0 {
        poly.reverse();
    }
}

/// Computes or performs `closest_point_on_segment` in `path_ops`.
#[inline]
pub fn closest_point_on_segment(pt: PointF32, a: PointF32, b: PointF32) -> (PointF32, f32) {
    let ab = b.sub(a);
    let len_sq = ab.length_sq();
    if len_sq <= 1.0e-12 {
        return (a, 0.0);
    }
    let t = (pt.sub(a).dot(ab) / len_sq).clamp(0.0, 1.0);
    (a.add(ab.scale(t)), t)
}

/// Computes or performs `point_to_segment_dist_sq` in `path_ops`.
#[inline]
pub fn point_to_segment_dist_sq(pt: PointF32, a: PointF32, b: PointF32) -> f32 {
    let (proj, _) = closest_point_on_segment(pt, a, b);
    pt.dist_sq(proj)
}

/// Computes or performs `segment_intersection` in `path_ops`.
pub fn segment_intersection(
    a0: PointF32,
    a1: PointF32,
    b0: PointF32,
    b1: PointF32,
) -> Option<PointF32> {
    let r = a1.sub(a0);
    let s = b1.sub(b0);
    let rxs = r.cross(s);
    if rxs.abs() <= 1.0e-8 {
        return None;
    }
    let qp = b0.sub(a0);
    let t = qp.cross(s) / rxs;
    let u = qp.cross(r) / rxs;
    if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
        Some(a0.add(r.scale(t)))
    } else {
        None
    }
}

#[inline]
fn is_left_of_edge(p0: PointF32, p1: PointF32, q: PointF32) -> f32 {
    (p1.x - p0.x) * (q.y - p0.y) - (q.x - p0.x) * (p1.y - p0.y)
}

/// Computes or performs `winding_number_polygon` in `path_ops`.
pub fn winding_number_polygon(pt: PointF32, poly: &[PointF32]) -> i32 {
    if poly.len() < 3 {
        return 0;
    }
    let mut wn = 0i32;
    for i in 0..poly.len() {
        let v0 = poly[i];
        let v1 = poly[(i + 1) % poly.len()];
        if v0.y <= pt.y {
            if v1.y > pt.y && is_left_of_edge(v0, v1, pt) > 0.0 {
                wn += 1;
            }
        } else if v1.y <= pt.y && is_left_of_edge(v0, v1, pt) < 0.0 {
            wn -= 1;
        }
    }
    wn
}

/// Computes or performs `polygon_contains_point` in `path_ops`.
pub fn polygon_contains_point(poly: &[PointF32], pt: PointF32, fill_rule: FillRule) -> bool {
    let wn = winding_number_polygon(pt, poly);
    match fill_rule {
        FillRule::NonZero => wn != 0,
        FillRule::EvenOdd => (wn & 1) != 0,
    }
}

/// Computes or performs `subpaths_contain_point` in `path_ops`.
pub fn subpaths_contain_point(
    subpaths: &[SubpathPolyline],
    pt: PointF32,
    fill_rule: FillRule,
) -> bool {
    let mut total_wn = 0i32;
    for sp in subpaths {
        if sp.points.len() >= 3 {
            total_wn += winding_number_polygon(pt, &sp.points);
        }
    }
    match fill_rule {
        FillRule::NonZero => total_wn != 0,
        FillRule::EvenOdd => (total_wn & 1) != 0,
    }
}

/// Computes or performs `path_contains_point` in `path_ops`.
pub fn path_contains_point(
    path: &BezierPath,
    pt: PointF32,
    fill_rule: FillRule,
    tolerance_pt: f32,
) -> bool {
    let bounds = path.exact_bounds();
    if !bounds.contains(pt) {
        return false;
    }
    let subpaths = path.flatten(tolerance_pt);
    subpaths_contain_point(&subpaths, pt, fill_rule)
}

/// Computes or performs `path_hits_stroke` in `path_ops`.
pub fn path_hits_stroke(
    path: &BezierPath,
    pt: PointF32,
    stroke_width_pt: f32,
    tolerance_pt: f32,
) -> bool {
    let half_w = (0.5 * stroke_width_pt).max(1.0);
    let bounds = path.exact_bounds().expand(half_w + 0.5);
    if !bounds.contains(pt) {
        return false;
    }
    let thresh_sq = half_w * half_w;
    let subpaths = path.flatten(tolerance_pt);
    for sp in &subpaths {
        if sp.points.len() < 2 {
            continue;
        }
        for i in 0..(sp.points.len() - 1) {
            if point_to_segment_dist_sq(pt, sp.points[i], sp.points[i + 1]) <= thresh_sq {
                return true;
            }
        }
        if sp.closed
            && point_to_segment_dist_sq(pt, sp.points[sp.points.len() - 1], sp.points[0])
                <= thresh_sq
        {
            return true;
        }
    }
    false
}

fn clean_dedup_polygon(poly: &[PointF32], eps_sq: f32) -> Vec<PointF32> {
    let mut out: Vec<PointF32> = Vec::with_capacity(poly.len());
    for &p in poly {
        if out.last().is_none_or(|last| last.dist_sq(p) > eps_sq) {
            out.push(p);
        }
    }
    if out.len() >= 2 && out[0].dist_sq(out[out.len() - 1]) <= eps_sq {
        out.pop();
    }
    out
}

/// Computes or performs `offset_closed_polygon_outward` in `path_ops`.
pub fn offset_closed_polygon_outward(
    raw_poly: &[PointF32],
    margin_pt: f32,
    join: OffsetJoinStyle,
) -> Vec<PointF32> {
    let mut poly = clean_dedup_polygon(raw_poly, 1.0e-6);
    if poly.len() < 3 || margin_pt.abs() <= 1.0e-5 {
        return poly;
    }
    ensure_clockwise_screen(&mut poly);

    let n = poly.len();
    let mut normals = Vec::with_capacity(n);
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let dir = b.sub(a).normalized();
        normals.push(PointF32::new(dir.y, -dir.x));
    }

    let mut out = Vec::with_capacity(n * 3);
    for i in 0..n {
        let prev_idx = (i + n - 1) % n;
        let v = poly[i];
        let n0 = normals[prev_idx];
        let n1 = normals[i];

        let p0_end = v.add(n0.scale(margin_pt));
        let p1_start = v.add(n1.scale(margin_pt));

        let cross = n0.cross(n1);
        let dot = n0.dot(n1).clamp(-1.0, 1.0);

        if margin_pt > 0.0 && cross < -1.0e-4 {
            out.push(p0_end);
            out.push(p1_start);
            continue;
        }
        if (1.0 - dot).abs() <= 1.0e-5 {
            out.push(p1_start);
            continue;
        }

        match join {
            OffsetJoinStyle::Bevel => {
                out.push(p0_end);
                out.push(p1_start);
            }
            OffsetJoinStyle::Miter { miter_limit } => {
                let denom = 1.0 + dot;
                if denom <= 1.0e-4 {
                    out.push(p0_end);
                    out.push(p1_start);
                } else {
                    let bisector = n0.add(n1);
                    let miter_vec = bisector.scale(margin_pt / denom);
                    let ratio = miter_vec.length() / margin_pt.abs().max(1.0e-5);
                    if ratio <= miter_limit.max(1.0) {
                        out.push(v.add(miter_vec));
                    } else {
                        out.push(p0_end);
                        out.push(p1_start);
                    }
                }
            }
            OffsetJoinStyle::Round => {
                let a0 = n0.y.atan2(n0.x);
                let mut da = n1.y.atan2(n1.x) - a0;
                while da <= -PI {
                    da += 2.0 * PI;
                }
                while da > PI {
                    da -= 2.0 * PI;
                }
                let steps = ((da.abs() / (PI / 8.0)).ceil() as usize).clamp(1, 12);
                for s in 0..=steps {
                    let ang = a0 + da * ((s as f32) / (steps as f32));
                    let (sn, cs) = ang.sin_cos();
                    out.push(PointF32::new(v.x + cs * margin_pt, v.y + sn * margin_pt));
                }
            }
        }
    }
    clean_dedup_polygon(&out, 1.0e-5)
}

/// Computes or performs `offset_path_outward_polygons` in `path_ops`.
pub fn offset_path_outward_polygons(
    path: &BezierPath,
    margin_pt: f32,
    join: OffsetJoinStyle,
    tolerance_pt: f32,
) -> Vec<Vec<PointF32>> {
    let subpaths = path.flatten(tolerance_pt);
    let mut result = Vec::new();
    for sp in subpaths {
        if sp.points.len() >= 3 {
            let expanded = offset_closed_polygon_outward(&sp.points, margin_pt, join);
            if expanded.len() >= 3 {
                result.push(expanded);
            }
        } else if sp.points.len() == 2 && margin_pt > 0.0 {
            let a = sp.points[0];
            let b = sp.points[1];
            let dir = b.sub(a).normalized();
            let n = PointF32::new(dir.y, -dir.x).scale(margin_pt);
            let ext = dir.scale(margin_pt);
            result.push(vec![
                a.sub(ext).add(n),
                b.add(ext).add(n),
                b.add(ext).sub(n),
                a.sub(ext).sub(n),
            ]);
        }
    }
    result
}

/// Computes or performs `convex_hull_monotone_chain` in `path_ops`.
pub fn convex_hull_monotone_chain(points: &[PointF32]) -> Vec<PointF32> {
    let mut pts: Vec<PointF32> = points
        .iter()
        .copied()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .collect();
    if pts.len() <= 2 {
        return pts;
    }
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| a.dist_sq(*b) <= 1.0e-10);
    if pts.len() <= 2 {
        return pts;
    }

    let mut lower: Vec<PointF32> = Vec::with_capacity(pts.len());
    for &p in &pts {
        while lower.len() >= 2 {
            let q = lower[lower.len() - 2];
            let r = lower[lower.len() - 1];
            if r.sub(q).cross(p.sub(q)) <= 0.0 {
                lower.pop();
            } else {
                break;
            }
        }
        lower.push(p);
    }

    let mut upper: Vec<PointF32> = Vec::with_capacity(pts.len());
    for &p in pts.iter().rev() {
        while upper.len() >= 2 {
            let q = upper[upper.len() - 2];
            let r = upper[upper.len() - 1];
            if r.sub(q).cross(p.sub(q)) <= 0.0 {
                upper.pop();
            } else {
                break;
            }
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Computes or performs `clip_polygon_to_rect_sutherland_hodgman` in `path_ops`.
pub fn clip_polygon_to_rect_sutherland_hodgman(poly: &[PointF32], clip: RectF32) -> Vec<PointF32> {
    if poly.len() < 3 || !clip.is_valid() {
        return Vec::new();
    }

    let clip_half_plane = |input: &[PointF32],
                           inside: &dyn Fn(PointF32) -> bool,
                           intersect: &dyn Fn(PointF32, PointF32) -> PointF32|
     -> Vec<PointF32> {
        if input.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(input.len() + 2);
        let mut s = input[input.len() - 1];
        let mut s_in = inside(s);
        for &e in input {
            let e_in = inside(e);
            if e_in {
                if !s_in {
                    out.push(intersect(s, e));
                }
                out.push(e);
            } else if s_in {
                out.push(intersect(s, e));
            }
            s = e;
            s_in = e_in;
        }
        out
    };

    let stage1 = clip_half_plane(poly, &|p| p.x >= clip.min_x, &|a, b| {
        let dx = b.x - a.x;
        let t = if dx.abs() > 1.0e-8 {
            (clip.min_x - a.x) / dx
        } else {
            0.0
        };
        PointF32::new(clip.min_x, a.y + t * (b.y - a.y))
    });
    let stage2 = clip_half_plane(&stage1, &|p| p.x <= clip.max_x, &|a, b| {
        let dx = b.x - a.x;
        let t = if dx.abs() > 1.0e-8 {
            (clip.max_x - a.x) / dx
        } else {
            0.0
        };
        PointF32::new(clip.max_x, a.y + t * (b.y - a.y))
    });
    let stage3 = clip_half_plane(&stage2, &|p| p.y >= clip.min_y, &|a, b| {
        let dy = b.y - a.y;
        let t = if dy.abs() > 1.0e-8 {
            (clip.min_y - a.y) / dy
        } else {
            0.0
        };
        PointF32::new(a.x + t * (b.x - a.x), clip.min_y)
    });
    clip_half_plane(&stage3, &|p| p.y <= clip.max_y, &|a, b| {
        let dy = b.y - a.y;
        let t = if dy.abs() > 1.0e-8 {
            (clip.max_y - a.y) / dy
        } else {
            0.0
        };
        PointF32::new(a.x + t * (b.x - a.x), clip.max_y)
    })
}

/// Computes or performs `scanline_x_chords_for_polygons` in `path_ops`.
pub fn scanline_x_chords_for_polygons(
    polygons: &[Vec<PointF32>],
    y_pt: f32,
    fill_rule: FillRule,
) -> Vec<(f32, f32)> {
    let mut events: Vec<(f32, i32)> = Vec::new();

    for poly in polygons {
        if poly.len() < 3 {
            continue;
        }
        let n = poly.len();
        for i in 0..n {
            let p0 = poly[i];
            let p1 = poly[(i + 1) % n];
            if (p0.y <= y_pt && p1.y > y_pt) || (p1.y <= y_pt && p0.y > y_pt) {
                let dy = p1.y - p0.y;
                let t = (y_pt - p0.y) / dy;
                let x_hit = p0.x + t * (p1.x - p0.x);
                let dir = if p1.y > p0.y { 1 } else { -1 };
                events.push((x_hit, dir));
            }
        }
    }

    if events.len() < 2 {
        return Vec::new();
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut chords: Vec<(f32, f32)> = Vec::with_capacity(events.len() / 2);
    match fill_rule {
        FillRule::EvenOdd => {
            let mut inside = false;
            let mut enter_x = 0.0f32;
            for &(x, _) in &events {
                if !inside {
                    enter_x = x;
                    inside = true;
                } else {
                    if x > enter_x + 1.0e-5 {
                        if let Some(last) = chords.last_mut() {
                            if enter_x <= last.1 + 1.0e-4 {
                                last.1 = last.1.max(x);
                            } else {
                                chords.push((enter_x, x));
                            }
                        } else {
                            chords.push((enter_x, x));
                        }
                    }
                    inside = false;
                }
            }
        }
        FillRule::NonZero => {
            let mut winding = 0i32;
            let mut enter_x = 0.0f32;
            for &(x, dir) in &events {
                let was_inside = winding != 0;
                winding += dir;
                let now_inside = winding != 0;
                if !was_inside && now_inside {
                    enter_x = x;
                } else if was_inside && !now_inside && x > enter_x + 1.0e-5 {
                    if let Some(last) = chords.last_mut() {
                        if enter_x <= last.1 + 1.0e-4 {
                            last.1 = last.1.max(x);
                        } else {
                            chords.push((enter_x, x));
                        }
                    } else {
                        chords.push((enter_x, x));
                    }
                }
            }
        }
    }
    chords
}
