#![forbid(unsafe_code)]

use crate::bezier::{BezierPath, PointF32, RectF32};
use crate::style::{DrawableStroke, NativeLineEndSpec};
use pgx2_wire::{decode_reference, encode_reference, ObjectId, RawMessage, WireError};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum MagnetAnchor {
    #[default]
    AutoNearest,
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
    CustomNormalized {
        nx: f32,
        ny: f32,
    },
}

impl MagnetAnchor {
    pub fn to_tag_and_norm(self) -> (u64, f32, f32) {
        match self {
            Self::AutoNearest => (0, 0.5, 0.5),
            Self::North => (1, 0.5, 0.0),
            Self::South => (2, 0.5, 1.0),
            Self::East => (3, 1.0, 0.5),
            Self::West => (4, 0.0, 0.5),
            Self::NorthEast => (5, 1.0, 0.0),
            Self::NorthWest => (6, 0.0, 0.0),
            Self::SouthEast => (7, 1.0, 1.0),
            Self::SouthWest => (8, 0.0, 1.0),
            Self::CustomNormalized { nx, ny } => (9, nx, ny),
        }
    }

    pub fn from_tag_and_norm(tag: u64, nx: f32, ny: f32) -> Self {
        match tag {
            1 => Self::North,
            2 => Self::South,
            3 => Self::East,
            4 => Self::West,
            5 => Self::NorthEast,
            6 => Self::NorthWest,
            7 => Self::SouthEast,
            8 => Self::SouthWest,
            9 => Self::CustomNormalized {
                nx: nx.clamp(0.0, 1.0),
                ny: ny.clamp(0.0, 1.0),
            },
            _ => Self::AutoNearest,
        }
    }

    pub fn resolve_on_rect(self, rect: RectF32, toward: PointF32) -> (PointF32, PointF32) {
        if !rect.is_valid() {
            return (PointF32::ZERO, PointF32::new(1.0, 0.0));
        }
        let cx = 0.5 * (rect.min_x + rect.max_x);
        let cy = 0.5 * (rect.min_y + rect.max_y);
        let candidates = [
            (PointF32::new(cx, rect.min_y), PointF32::new(0.0, -1.0)),
            (PointF32::new(cx, rect.max_y), PointF32::new(0.0, 1.0)),
            (PointF32::new(rect.max_x, cy), PointF32::new(1.0, 0.0)),
            (PointF32::new(rect.min_x, cy), PointF32::new(-1.0, 0.0)),
        ];

        match self {
            Self::North => candidates[0],
            Self::South => candidates[1],
            Self::East => candidates[2],
            Self::West => candidates[3],
            Self::NorthEast => (
                PointF32::new(rect.max_x, rect.min_y),
                PointF32::new(
                    std::f32::consts::FRAC_1_SQRT_2,
                    -std::f32::consts::FRAC_1_SQRT_2,
                ),
            ),
            Self::NorthWest => (
                PointF32::new(rect.min_x, rect.min_y),
                PointF32::new(
                    -std::f32::consts::FRAC_1_SQRT_2,
                    -std::f32::consts::FRAC_1_SQRT_2,
                ),
            ),
            Self::SouthEast => (
                PointF32::new(rect.max_x, rect.max_y),
                PointF32::new(
                    std::f32::consts::FRAC_1_SQRT_2,
                    std::f32::consts::FRAC_1_SQRT_2,
                ),
            ),
            Self::SouthWest => (
                PointF32::new(rect.min_x, rect.max_y),
                PointF32::new(
                    -std::f32::consts::FRAC_1_SQRT_2,
                    std::f32::consts::FRAC_1_SQRT_2,
                ),
            ),
            Self::CustomNormalized { nx, ny } => {
                let p = PointF32::new(
                    rect.min_x + nx.clamp(0.0, 1.0) * rect.width(),
                    rect.min_y + ny.clamp(0.0, 1.0) * rect.height(),
                );
                let dir = p.sub(PointF32::new(cx, cy)).normalized();
                (
                    p,
                    if dir.length_sq() > 0.1 {
                        dir
                    } else {
                        PointF32::new(1.0, 0.0)
                    },
                )
            }
            Self::AutoNearest => {
                let dx = (toward.x - cx) / rect.width().max(1.0);
                let dy = (toward.y - cy) / rect.height().max(1.0);
                if dx.abs() >= dy.abs() {
                    if dx >= 0.0 {
                        candidates[2]
                    } else {
                        candidates[3]
                    }
                } else if dy >= 0.0 {
                    candidates[1]
                } else {
                    candidates[0]
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectorEndpoint {
    FreePoint(PointF32),
    Attached {
        target_id: ObjectId,
        magnet: MagnetAnchor,
    },
}

impl Default for ConnectorEndpoint {
    fn default() -> Self {
        Self::FreePoint(PointF32::ZERO)
    }
}

impl ConnectorEndpoint {
    pub fn encode_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        match self {
            Self::FreePoint(p) => {
                msg.set_varint(1, 0);
                msg.set_f32(2, p.x);
                msg.set_f32(3, p.y);
            }
            Self::Attached { target_id, magnet } => {
                let (tag, nx, ny) = magnet.to_tag_and_norm();
                msg.set_varint(1, 1);
                msg.set_bytes(4, encode_reference(*target_id));
                msg.set_varint(5, tag);
                msg.set_f32(6, nx);
                msg.set_f32(7, ny);
            }
        }
        msg.encode()
    }

    pub fn decode_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(bytes)?;
        if msg.get_varint(1).unwrap_or(0) == 1 {
            if let Some(rb) = msg.get_bytes(4) {
                let target_id = decode_reference(rb)?;
                let tag = msg.get_varint(5).unwrap_or(0);
                let nx = msg.get_f32(6).unwrap_or(0.5);
                let ny = msg.get_f32(7).unwrap_or(0.5);
                return Ok(Self::Attached {
                    target_id,
                    magnet: MagnetAnchor::from_tag_and_norm(tag, nx, ny),
                });
            }
        }
        Ok(Self::FreePoint(PointF32::new(
            msg.get_f32(2).unwrap_or(0.0),
            msg.get_f32(3).unwrap_or(0.0),
        )))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectorCurveKind {
    Straight,
    OrthogonalManhattan {
        corner_radius_pt: f32,
        mid_offset_pt: f32,
    },
    CurvedCubic {
        curvature: f32,
    },
}

impl Default for ConnectorCurveKind {
    fn default() -> Self {
        Self::OrthogonalManhattan {
            corner_radius_pt: 8.0,
            mid_offset_pt: 0.0,
        }
    }
}

impl ConnectorCurveKind {
    pub fn encode_bytes(&self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        match self {
            Self::Straight => {
                msg.set_varint(1, 0);
            }
            Self::OrthogonalManhattan {
                corner_radius_pt,
                mid_offset_pt,
            } => {
                msg.set_varint(1, 1);
                msg.set_f32(2, *corner_radius_pt);
                msg.set_f32(3, *mid_offset_pt);
            }
            Self::CurvedCubic { curvature } => {
                msg.set_varint(1, 2);
                msg.set_f32(4, *curvature);
            }
        }
        msg.encode()
    }

    pub fn decode_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let msg = RawMessage::decode(bytes)?;
        Ok(match msg.get_varint(1).unwrap_or(0) {
            1 => Self::OrthogonalManhattan {
                corner_radius_pt: msg.get_f32(2).unwrap_or(8.0).max(0.0),
                mid_offset_pt: msg.get_f32(3).unwrap_or(0.0),
            },
            2 => Self::CurvedCubic {
                curvature: msg.get_f32(4).unwrap_or(0.35),
            },
            _ => Self::Straight,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoutedConnectorGeometry {
    pub full_path: BezierPath,
    pub stroke_path: BezierPath,
    pub start_point: PointF32,
    pub end_point: PointF32,
    pub start_dir_into_tip: PointF32,
    pub end_dir_into_tip: PointF32,
    pub midpoint: PointF32,
    pub start_marker: Option<(BezierPath, bool)>,
    pub end_marker: Option<(BezierPath, bool)>,
}

pub fn solve_connector_route(
    start: ConnectorEndpoint,
    end: ConnectorEndpoint,
    curve: ConnectorCurveKind,
    stroke: Option<&DrawableStroke>,
    node_frames: &BTreeMap<ObjectId, RectF32>,
) -> RoutedConnectorGeometry {
    solve_connector_route_with_line_ends(start, end, curve, stroke, None, None, node_frames)
}

/// Routes a connector between `start` and `end`, honoring optional native `TSD.LineEndArchive`
/// arrowhead geometry and fill semantics when present.
#[doc(hidden)]
pub fn solve_connector_route_with_line_ends(
    start: ConnectorEndpoint,
    end: ConnectorEndpoint,
    curve: ConnectorCurveKind,
    stroke: Option<&DrawableStroke>,
    start_line_end: Option<&NativeLineEndSpec>,
    end_line_end: Option<&NativeLineEndSpec>,
    node_frames: &BTreeMap<ObjectId, RectF32>,
) -> RoutedConnectorGeometry {
    let approx_start = match start {
        ConnectorEndpoint::FreePoint(p) => p,
        ConnectorEndpoint::Attached { target_id, .. } => node_frames
            .get(&target_id)
            .map(|r| r.center())
            .unwrap_or(PointF32::ZERO),
    };
    let approx_end = match end {
        ConnectorEndpoint::FreePoint(p) => p,
        ConnectorEndpoint::Attached { target_id, .. } => node_frames
            .get(&target_id)
            .map(|r| r.center())
            .unwrap_or(PointF32::new(100.0, 0.0)),
    };

    let (p_start, n_start) = match start {
        ConnectorEndpoint::FreePoint(p) => {
            let d = approx_end.sub(p).normalized();
            (
                p,
                if d.length_sq() > 0.1 {
                    d
                } else {
                    PointF32::new(1.0, 0.0)
                },
            )
        }
        ConnectorEndpoint::Attached { target_id, magnet } => match node_frames.get(&target_id) {
            Some(&rect) => magnet.resolve_on_rect(rect, approx_end),
            None => (approx_start, PointF32::new(1.0, 0.0)),
        },
    };

    let (p_end, n_end) = match end {
        ConnectorEndpoint::FreePoint(p) => {
            let d = approx_start.sub(p).normalized();
            (
                p,
                if d.length_sq() > 0.1 {
                    d
                } else {
                    PointF32::new(-1.0, 0.0)
                },
            )
        }
        ConnectorEndpoint::Attached { target_id, magnet } => match node_frames.get(&target_id) {
            Some(&rect) => magnet.resolve_on_rect(rect, p_start),
            None => (approx_end, PointF32::new(-1.0, 0.0)),
        },
    };

    let (full_path, start_dir_into_tip, end_dir_into_tip) = match curve {
        ConnectorCurveKind::Straight => {
            let mut p = BezierPath::with_capacity(2);
            p.move_to_pt(p_start).line_to_pt(p_end);
            let fwd = p_end.sub(p_start).normalized();
            let dir = if fwd.length_sq() > 0.1 {
                fwd
            } else {
                PointF32::new(1.0, 0.0)
            };
            (p, dir.scale(-1.0), dir)
        }
        ConnectorCurveKind::CurvedCubic { curvature } => {
            let dist = p_start.dist(p_end).max(24.0);
            let arm = dist * curvature.abs().clamp(0.15, 0.85);
            let c1 = p_start.add(n_start.scale(arm));
            let c2 = p_end.add(n_end.scale(arm));
            let mut p = BezierPath::with_capacity(2);
            p.move_to_pt(p_start).cubic_to_pts(c1, c2, p_end);
            let d_start = p_start.sub(c1).normalized();
            let d_end = p_end.sub(c2).normalized();
            (
                p,
                if d_start.length_sq() > 0.1 {
                    d_start
                } else {
                    n_start.scale(-1.0)
                },
                if d_end.length_sq() > 0.1 {
                    d_end
                } else {
                    n_end.scale(-1.0)
                },
            )
        }
        ConnectorCurveKind::OrthogonalManhattan {
            corner_radius_pt,
            mid_offset_pt,
        } => build_orthogonal_manhattan_path(
            p_start,
            n_start,
            p_end,
            n_end,
            corner_radius_pt,
            mid_offset_pt,
            node_frames,
        ),
    };

    let arc_tbl = full_path.arc_length_table(24);
    let (midpoint, _) = arc_tbl.point_and_tangent_at_fraction(0.5);

    let mut start_marker = None;
    let mut end_marker = None;
    let mut trim_start = 0.0f32;
    let mut trim_end = 0.0f32;

    if let Some(st) = stroke {
        let start_geom = if let Some(le) = start_line_end {
            le.build_oriented_geometry(p_start, start_dir_into_tip, st.width_pt, st.arrow_scale)
        } else {
            st.start_arrow.build_oriented_geometry(
                p_start,
                start_dir_into_tip,
                st.width_pt,
                st.arrow_scale,
            )
        };
        if let Some((mp, filled, trim)) = start_geom {
            trim_start = trim;
            start_marker = Some((mp, filled));
        }
        let end_geom = if let Some(le) = end_line_end {
            le.build_oriented_geometry(p_end, end_dir_into_tip, st.width_pt, st.arrow_scale)
        } else {
            st.end_arrow.build_oriented_geometry(
                p_end,
                end_dir_into_tip,
                st.width_pt,
                st.arrow_scale,
            )
        };
        if let Some((mp, filled, trim)) = end_geom {
            trim_end = trim;
            end_marker = Some((mp, filled));
        }
    }

    let stroke_path = if (trim_start > 0.0 || trim_end > 0.0)
        && arc_tbl.total_length_pt > (trim_start + trim_end + 4.0)
    {
        trim_polyline_ends(&full_path, trim_start, trim_end)
    } else {
        full_path.clone()
    };

    RoutedConnectorGeometry {
        full_path,
        stroke_path,
        start_point: p_start,
        end_point: p_end,
        start_dir_into_tip,
        end_dir_into_tip,
        midpoint,
        start_marker,
        end_marker,
    }
}

fn build_orthogonal_manhattan_path(
    p_start: PointF32,
    n_start: PointF32,
    p_end: PointF32,
    n_end: PointF32,
    corner_radius_pt: f32,
    mid_offset_pt: f32,
    obstacles: &BTreeMap<ObjectId, RectF32>,
) -> (BezierPath, PointF32, PointF32) {
    let stub = 16.0f32;
    let horiz_start = n_start.x.abs() >= n_start.y.abs();
    let horiz_end = n_end.x.abs() >= n_end.y.abs();

    let mut waypoints: Vec<PointF32> = Vec::with_capacity(6);
    waypoints.push(p_start);

    if horiz_start && horiz_end {
        let mut mid_x = 0.5 * (p_start.x + p_end.x) + mid_offset_pt;
        let min_y = p_start.y.min(p_end.y);
        let max_y = p_start.y.max(p_end.y);
        for rect in obstacles.values() {
            let padded = rect.expand(8.0);
            if mid_x > padded.min_x
                && mid_x < padded.max_x
                && max_y > padded.min_y
                && min_y < padded.max_y
            {
                if (mid_x - padded.min_x).abs() <= (padded.max_x - mid_x).abs() {
                    mid_x = padded.min_x - 6.0;
                } else {
                    mid_x = padded.max_x + 6.0;
                }
            }
        }
        if (p_start.y - p_end.y).abs() <= 0.5 {
            waypoints.push(p_end);
        } else {
            waypoints.push(PointF32::new(mid_x, p_start.y));
            waypoints.push(PointF32::new(mid_x, p_end.y));
            waypoints.push(p_end);
        }
    } else if !horiz_start && !horiz_end {
        let mut mid_y = 0.5 * (p_start.y + p_end.y) + mid_offset_pt;
        let min_x = p_start.x.min(p_end.x);
        let max_x = p_start.x.max(p_end.x);
        for rect in obstacles.values() {
            let padded = rect.expand(8.0);
            if mid_y > padded.min_y
                && mid_y < padded.max_y
                && max_x > padded.min_x
                && min_x < padded.max_x
            {
                if (mid_y - padded.min_y).abs() <= (padded.max_y - mid_y).abs() {
                    mid_y = padded.min_y - 6.0;
                } else {
                    mid_y = padded.max_y + 6.0;
                }
            }
        }
        if (p_start.x - p_end.x).abs() <= 0.5 {
            waypoints.push(p_end);
        } else {
            waypoints.push(PointF32::new(p_start.x, mid_y));
            waypoints.push(PointF32::new(p_end.x, mid_y));
            waypoints.push(p_end);
        }
    } else if horiz_start && !horiz_end {
        let s1 = p_start.add(PointF32::new(n_start.x.signum() * stub, 0.0));
        let corner = PointF32::new(p_end.x, s1.y);
        waypoints.push(s1);
        waypoints.push(corner);
        waypoints.push(p_end);
    } else {
        let s1 = p_start.add(PointF32::new(0.0, n_start.y.signum() * stub));
        let corner = PointF32::new(s1.x, p_end.y);
        waypoints.push(s1);
        waypoints.push(corner);
        waypoints.push(p_end);
    }

    let mut deduped: Vec<PointF32> = Vec::with_capacity(waypoints.len());
    for pt in waypoints {
        if deduped.last().is_none_or(|last| last.dist_sq(pt) > 0.25) {
            deduped.push(pt);
        }
    }
    if deduped.len() < 2 {
        deduped.push(p_end);
    }

    let start_dir = deduped[0].sub(deduped[1]).normalized();
    let end_dir = deduped[deduped.len() - 1]
        .sub(deduped[deduped.len() - 2])
        .normalized();

    let mut path = BezierPath::with_capacity(deduped.len() * 2);
    path.move_to_pt(deduped[0]);
    let rad = corner_radius_pt.max(0.0);
    if rad <= 0.25 || deduped.len() == 2 {
        for &pt in &deduped[1..] {
            path.line_to_pt(pt);
        }
    } else {
        for i in 1..(deduped.len() - 1) {
            let prev = deduped[i - 1];
            let cur = deduped[i];
            let next = deduped[i + 1];
            let d_in = cur.sub(prev);
            let d_out = next.sub(cur);
            let len_in = d_in.length();
            let len_out = d_out.length();
            let r_eff = rad.min(0.45 * len_in).min(0.45 * len_out);
            if r_eff <= 0.25 {
                path.line_to_pt(cur);
            } else {
                let p_enter = cur.sub(d_in.normalized().scale(r_eff));
                let p_exit = cur.add(d_out.normalized().scale(r_eff));
                path.line_to_pt(p_enter);
                path.quad_to(cur.x, cur.y, p_exit.x, p_exit.y);
            }
        }
        path.line_to_pt(deduped[deduped.len() - 1]);
    }

    (
        path,
        if start_dir.length_sq() > 0.1 {
            start_dir
        } else {
            PointF32::new(-1.0, 0.0)
        },
        if end_dir.length_sq() > 0.1 {
            end_dir
        } else {
            PointF32::new(1.0, 0.0)
        },
    )
}

fn trim_polyline_ends(path: &BezierPath, trim_start_pt: f32, trim_end_pt: f32) -> BezierPath {
    let subs = path.flatten(0.35);
    if subs.is_empty() || subs[0].points.len() < 2 {
        return path.clone();
    }
    let mut pts = subs[0].points.clone();

    let mut rem_start = trim_start_pt.max(0.0);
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

    let mut rem_end = trim_end_pt.max(0.0);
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
