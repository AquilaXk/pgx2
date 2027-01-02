#![forbid(unsafe_code)]

use pgx2_contracts::Affine2DQ26;
use pgx2_drawable::{
    BezierPath, ContourBandPlacement, ContourObstacle, ContourWrapBitGrid, DrawableSceneLayer,
    FillRule, RectF32, WrapChordQ26, WrapFitMode, WrapSidePolicy,
};
use pgx2_image::RasterImage;
use pgx2_model::{FloatingShape, ShapeAnchor, TextWrapMode};
use pgx2_wire::ObjectId;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandPlacement {
    Unobstructed,
    Available { x_q26: i32, width_q26: i32 },
    BlockedJump { next_y_q26: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BandSpansPlacement {
    Unobstructed,
    Spans {
        spans: [(i32, i32); 12],
        count: usize,
    },
    BlockedJump {
        next_y_q26: i32,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct WrapObstacle {
    pub shape_id: ObjectId,
    pub x_left_q26: i32,
    pub x_right_q26: i32,
    pub y_top_q26: i32,
    pub y_bottom_q26: i32,
    pub full_width_barrier: bool,
}

#[derive(Debug, Clone)]
pub struct FloatingWrapBitGrid {
    words: [u64; 4],
    or_summary: u64,
    obstacles: Vec<WrapObstacle>,
    side_policies: Vec<WrapSidePolicy>,
    contour_grid: Option<ContourWrapBitGrid>,
}

impl Default for FloatingWrapBitGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl FloatingWrapBitGrid {
    pub const BAND_SHIFT_Q26: i32 = 8;
    pub const MAX_BANDS: usize = 256;

    #[inline]
    pub fn new() -> Self {
        Self {
            words: [0; 4],
            or_summary: 0,
            obstacles: Vec::new(),
            side_policies: Vec::new(),
            contour_grid: None,
        }
    }

    pub(crate) fn side_policy_from_code(code: u8) -> WrapSidePolicy {
        match code {
            0 => WrapSidePolicy::LeftOnly,
            1 => WrapSidePolicy::RightOnly,
            3 => WrapSidePolicy::LargestArea,
            _ => WrapSidePolicy::BothSides,
        }
    }

    pub fn from_page_shapes(page_index: usize, shapes: &[FloatingShape], scale_q26: i32) -> Self {
        Self::from_page_shapes_with_policies(page_index, shapes, &BTreeMap::new(), scale_q26)
    }

    pub(crate) fn from_page_shapes_with_policies(
        page_index: usize,
        shapes: &[FloatingShape],
        wrap_directions: &BTreeMap<ObjectId, u8>,
        scale_q26: i32,
    ) -> Self {
        let mut grid = Self::new();
        let mut contour_obs = Vec::new();
        for sh in shapes {
            if let ShapeAnchor::PageFloating { page_index: p } = sh.anchor {
                if (p as usize) == page_index {
                    let side_policy = wrap_directions
                        .get(&sh.shape_id)
                        .copied()
                        .map(Self::side_policy_from_code)
                        .unwrap_or(WrapSidePolicy::BothSides);
                    if matches!(sh.wrap_mode, TextWrapMode::AroundContour { .. })
                        && sh.corner_radius_pt > 0.5
                    {
                        let margin = match sh.wrap_mode {
                            TextWrapMode::AroundContour { margin_pt } => margin_pt,
                            _ => 10.0,
                        };
                        let path = BezierPath::rounded_rect(
                            RectF32::from_xywh(sh.x_pt, sh.y_pt, sh.width_pt, sh.height_pt),
                            sh.corner_radius_pt,
                        );
                        contour_obs.push(ContourObstacle::from_bezier_path(
                            sh.shape_id,
                            &path,
                            Affine2DQ26::IDENTITY,
                            margin,
                            WrapFitMode::AroundContour,
                            side_policy,
                            FillRule::NonZero,
                        ));
                    } else {
                        grid.insert_shape_with_side_policy(sh, side_policy, scale_q26);
                    }
                }
            }
        }
        if !contour_obs.is_empty() {
            grid.attach_contour_grid(ContourWrapBitGrid::build_from_obstacles(&contour_obs));
        }
        grid
    }

    pub fn from_page_shapes_and_drawables(
        page_index: usize,
        shapes: &[FloatingShape],
        drawable_scene: &DrawableSceneLayer,
        alpha_images: &BTreeMap<String, RasterImage>,
        scale_q26: i32,
    ) -> Self {
        Self::from_page_shapes_and_drawables_with_policies(
            page_index,
            shapes,
            &BTreeMap::new(),
            drawable_scene,
            alpha_images,
            scale_q26,
        )
    }

    pub(crate) fn from_page_shapes_and_drawables_with_policies(
        page_index: usize,
        shapes: &[FloatingShape],
        wrap_directions: &BTreeMap<ObjectId, u8>,
        drawable_scene: &DrawableSceneLayer,
        alpha_images: &BTreeMap<String, RasterImage>,
        scale_q26: i32,
    ) -> Self {
        let mut grid =
            Self::from_page_shapes_with_policies(page_index, shapes, wrap_directions, scale_q26);
        let d_grid = drawable_scene.build_page_contour_wrap_grid(page_index as u32, alpha_images);
        if !d_grid.is_empty() {
            if let Some(existing) = grid.contour_grid.take() {
                let frames = drawable_scene.page_frame_lookup(page_index as u32);
                let mut combined = Vec::new();
                for sh in shapes {
                    if let ShapeAnchor::PageFloating { page_index: p } = sh.anchor {
                        if (p as usize) == page_index
                            && matches!(sh.wrap_mode, TextWrapMode::AroundContour { .. })
                            && sh.corner_radius_pt > 0.5
                        {
                            let side_policy = wrap_directions
                                .get(&sh.shape_id)
                                .copied()
                                .map(Self::side_policy_from_code)
                                .unwrap_or(WrapSidePolicy::BothSides);
                            let margin = match sh.wrap_mode {
                                TextWrapMode::AroundContour { margin_pt } => margin_pt,
                                _ => 10.0,
                            };
                            let path = BezierPath::rounded_rect(
                                RectF32::from_xywh(sh.x_pt, sh.y_pt, sh.width_pt, sh.height_pt),
                                sh.corner_radius_pt,
                            );
                            combined.push(ContourObstacle::from_bezier_path(
                                sh.shape_id,
                                &path,
                                Affine2DQ26::IDENTITY,
                                margin,
                                WrapFitMode::AroundContour,
                                side_policy,
                                FillRule::NonZero,
                            ));
                        }
                    }
                }
                let alpha_lookup = |name: &str, thresh: u8| {
                    alpha_images
                        .get(name)
                        .or_else(|| alpha_images.get(&format!("Data/{}", name)))
                        .map(|im| im.alpha_bitgrid(thresh))
                };
                for node in drawable_scene.page_nodes_sorted(page_index as u32) {
                    node.append_wrap_obstacles(
                        Affine2DQ26::IDENTITY,
                        &alpha_lookup,
                        &frames,
                        &mut combined,
                    );
                }
                let _ = existing;
                grid.attach_contour_grid(ContourWrapBitGrid::build_from_obstacles(&combined));
            } else {
                grid.attach_contour_grid(d_grid);
            }
        }
        grid
    }

    pub fn attach_contour_grid(&mut self, cg: ContourWrapBitGrid) {
        if cg.is_empty() {
            return;
        }
        let cw = cg.occupancy_words();
        for (dst, &src) in self.words.iter_mut().zip(cw.iter()) {
            *dst |= src;
        }
        self.or_summary = self.words[0] | self.words[1] | self.words[2] | self.words[3];
        self.contour_grid = Some(cg);
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.or_summary == 0
    }

    #[inline]
    pub fn obstacle_count(&self) -> usize {
        self.obstacles.len() + self.contour_grid.as_ref().map_or(0, |c| c.obstacle_count())
    }

    #[inline]
    pub fn occupied_band_count(&self) -> u32 {
        self.words[0].count_ones()
            + self.words[1].count_ones()
            + self.words[2].count_ones()
            + self.words[3].count_ones()
    }

    pub fn insert_shape(&mut self, shape: &FloatingShape, scale_q26: i32) {
        self.insert_shape_with_side_policy(shape, WrapSidePolicy::BothSides, scale_q26);
    }

    pub(crate) fn insert_shape_with_side_policy(
        &mut self,
        shape: &FloatingShape,
        side_policy: WrapSidePolicy,
        scale_q26: i32,
    ) {
        let (margin_pt, full_barrier) = match shape.wrap_mode {
            TextWrapMode::NoneOverlay => return,
            TextWrapMode::AroundBoundingBox { margin_pt }
            | TextWrapMode::AroundContour { margin_pt }
            | TextWrapMode::AroundAlphaChannel { margin_pt, .. } => (margin_pt.max(0.0), false),
            TextWrapMode::AboveAndBelow { margin_pt } => (margin_pt.max(0.0), true),
        };
        let pad_q26 = (margin_pt * (scale_q26 as f32)).round() as i32;
        let x0 = ((shape.x_pt * (scale_q26 as f32)).round() as i32) - pad_q26;
        let x1 = (((shape.x_pt + shape.width_pt) * (scale_q26 as f32)).round() as i32) + pad_q26;
        let y0 = ((shape.y_pt * (scale_q26 as f32)).round() as i32) - pad_q26;
        let y1 = (((shape.y_pt + shape.height_pt) * (scale_q26 as f32)).round() as i32) + pad_q26;
        self.insert_obstacle_with_policy(
            WrapObstacle {
                shape_id: shape.shape_id,
                x_left_q26: x0,
                x_right_q26: x1,
                y_top_q26: y0,
                y_bottom_q26: y1,
                full_width_barrier: full_barrier,
            },
            side_policy,
        );
    }

    pub fn insert_obstacle(&mut self, obs: WrapObstacle) {
        self.insert_obstacle_with_policy(obs, WrapSidePolicy::BothSides);
    }

    pub(crate) fn insert_obstacle_with_policy(
        &mut self,
        obs: WrapObstacle,
        side_policy: WrapSidePolicy,
    ) {
        if obs.y_bottom_q26 <= obs.y_top_q26 || obs.x_right_q26 <= obs.x_left_q26 {
            return;
        }
        let b_start = Self::band_index(obs.y_top_q26);
        let b_end = Self::band_index(obs.y_bottom_q26 - 1);
        for b in b_start..=b_end {
            let w_idx = b >> 6;
            let bit = b & 63;
            self.words[w_idx] |= 1u64 << bit;
        }
        self.or_summary = self.words[0] | self.words[1] | self.words[2] | self.words[3];
        self.obstacles.push(obs);
        self.side_policies.push(side_policy);
    }

    #[inline]
    fn band_index(y_q26: i32) -> usize {
        let shifted = y_q26.max(0) >> Self::BAND_SHIFT_Q26;
        (shifted as usize).min(Self::MAX_BANDS - 1)
    }

    #[inline]
    pub fn intersects_vertical_span(&self, y_top_q26: i32, height_q26: i32) -> bool {
        if self.or_summary == 0 || height_q26 <= 0 {
            return false;
        }
        let b0 = Self::band_index(y_top_q26);
        let b1 = Self::band_index(y_top_q26 + height_q26 - 1);
        let w0 = b0 >> 6;
        let w1 = b1 >> 6;
        if w0 == w1 {
            let span = (b1 - b0 + 1) as u32;
            let mask = if span >= 64 {
                u64::MAX
            } else {
                ((1u64 << span) - 1) << (b0 & 63)
            };
            (self.words[w0] & mask) != 0
        } else {
            let first_mask = u64::MAX << (b0 & 63);
            if (self.words[w0] & first_mask) != 0 {
                return true;
            }
            if self.words[(w0 + 1)..w1].iter().any(|&w| w != 0) {
                return true;
            }
            let last_bits = ((b1 & 63) + 1) as u32;
            let last_mask = if last_bits >= 64 {
                u64::MAX
            } else {
                (1u64 << last_bits) - 1
            };
            (self.words[w1] & last_mask) != 0
        }
    }

    /// Advances `y_top_q26` below any wrapping obstacle that intersects a full-block
    /// rectangle `[x_left_q26, x_left_q26 + width_q26] × [y_top_q26, y_top_q26 + height_q26]`.
    pub fn clear_y_below_obstacles(
        &self,
        x_left_q26: i32,
        width_q26: i32,
        mut y_top_q26: i32,
        height_q26: i32,
    ) -> i32 {
        if self.obstacles.is_empty() {
            return y_top_q26;
        }
        let x_right_q26 = x_left_q26 + width_q26;
        for _ in 0..self.obstacles.len() {
            let y_bot_q26 = y_top_q26 + height_q26.max(64);
            let mut pushed = false;
            for obs in &self.obstacles {
                if obs.y_bottom_q26 <= y_top_q26 || obs.y_top_q26 >= y_bot_q26 {
                    continue;
                }
                if !obs.full_width_barrier
                    && (obs.x_right_q26 <= x_left_q26 || obs.x_left_q26 >= x_right_q26)
                {
                    continue;
                }
                if obs.y_bottom_q26 > y_top_q26 {
                    y_top_q26 = obs.y_bottom_q26;
                    pushed = true;
                }
            }
            if !pushed {
                break;
            }
        }
        y_top_q26
    }

    pub fn resolve_band(
        &self,
        col_x_q26: i32,
        col_width_q26: i32,
        y_top_q26: i32,
        line_h_q26: i32,
        min_line_width_q26: i32,
    ) -> BandPlacement {
        if !self.intersects_vertical_span(y_top_q26, line_h_q26) {
            return BandPlacement::Unobstructed;
        }

        if self.obstacles.is_empty() {
            if let Some(cg) = &self.contour_grid {
                return match cg.resolve_band(
                    col_x_q26,
                    col_width_q26,
                    y_top_q26,
                    line_h_q26,
                    min_line_width_q26,
                ) {
                    ContourBandPlacement::Unobstructed => BandPlacement::Unobstructed,
                    ContourBandPlacement::Available {
                        x_q26, width_q26, ..
                    } => BandPlacement::Available { x_q26, width_q26 },
                    ContourBandPlacement::BlockedJump { next_y_q26 } => {
                        BandPlacement::BlockedJump { next_y_q26 }
                    }
                };
            }
        }

        let y_bot_q26 = y_top_q26 + line_h_q26;
        let col_r_q26 = col_x_q26 + col_width_q26;

        let mut intervals: [(i32, i32); 12] = [(0, 0); 12];
        let mut iv_len = 0usize;
        let mut touched = false;
        let mut earliest_jump_y = i32::MAX;

        if let Some(cg) = &self.contour_grid {
            match cg.resolve_band(col_x_q26, col_width_q26, y_top_q26, line_h_q26, 64) {
                ContourBandPlacement::Unobstructed => {
                    intervals[0] = (col_x_q26, col_r_q26);
                    iv_len = 1;
                }
                ContourBandPlacement::Available {
                    all_spans,
                    span_count,
                    ..
                } => {
                    touched = true;
                    for sp in &all_spans[..span_count.min(12)] {
                        intervals[iv_len] = (sp.x_left_q26, sp.x_right_q26);
                        iv_len += 1;
                    }
                }
                ContourBandPlacement::BlockedJump { next_y_q26 } => {
                    return BandPlacement::BlockedJump { next_y_q26 };
                }
            }
        } else {
            intervals[0] = (col_x_q26, col_r_q26);
            iv_len = 1;
        }

        for (obs_idx, obs) in self.obstacles.iter().enumerate() {
            if obs.y_bottom_q26 <= y_top_q26 || obs.y_top_q26 >= y_bot_q26 {
                continue;
            }
            if obs.full_width_barrier {
                touched = true;
                earliest_jump_y = earliest_jump_y.min(obs.y_bottom_q26);
                iv_len = 0;
                break;
            }
            if obs.x_right_q26 <= col_x_q26 || obs.x_left_q26 >= col_r_q26 {
                continue;
            }
            touched = true;
            earliest_jump_y = earliest_jump_y.min(obs.y_bottom_q26);
            let policy = self
                .side_policies
                .get(obs_idx)
                .copied()
                .unwrap_or(WrapSidePolicy::BothSides);

            let mut next_ivs: [(i32, i32); 12] = [(0, 0); 12];
            let mut next_len = 0usize;
            for &(a, b) in &intervals[..iv_len] {
                if obs.x_right_q26 <= a || obs.x_left_q26 >= b {
                    if next_len < 12 {
                        next_ivs[next_len] = (a, b);
                        next_len += 1;
                    }
                } else {
                    let left_span = (obs.x_left_q26 > a).then_some((a, obs.x_left_q26));
                    let right_span = (obs.x_right_q26 < b).then_some((obs.x_right_q26, b));
                    match policy {
                        WrapSidePolicy::LeftOnly => {
                            if let Some(sp) = left_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                        WrapSidePolicy::RightOnly => {
                            if let Some(sp) = right_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                        WrapSidePolicy::LargestArea => {
                            let chosen = match (left_span, right_span) {
                                (Some(ls), Some(rs)) => {
                                    if (ls.1 - ls.0) >= (rs.1 - rs.0) {
                                        Some(ls)
                                    } else {
                                        Some(rs)
                                    }
                                }
                                (Some(ls), None) => Some(ls),
                                (None, Some(rs)) => Some(rs),
                                (None, None) => None,
                            };
                            if let Some(sp) = chosen {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                        _ => {
                            if let Some(sp) = left_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                            if let Some(sp) = right_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                    }
                }
            }
            intervals = next_ivs;
            iv_len = next_len;
            if iv_len == 0 {
                break;
            }
        }

        if !touched {
            return BandPlacement::Unobstructed;
        }

        let mut best: Option<(i32, i32)> = None;
        for &(a, b) in &intervals[..iv_len] {
            let w = b - a;
            if w >= min_line_width_q26 {
                match best {
                    None => best = Some((a, w)),
                    Some((_, bw)) if w > bw => best = Some((a, w)),
                    _ => {}
                }
            }
        }

        let _ = WrapChordQ26::default();
        match best {
            Some((ax, aw)) => BandPlacement::Available {
                x_q26: ax,
                width_q26: aw,
            },
            None => BandPlacement::BlockedJump {
                next_y_q26: if earliest_jump_y == i32::MAX {
                    y_bot_q26
                } else {
                    earliest_jump_y.max(y_top_q26 + 64)
                },
            },
        }
    }

    pub(crate) fn resolve_band_spans(
        &self,
        col_x_q26: i32,
        col_width_q26: i32,
        y_top_q26: i32,
        line_h_q26: i32,
        min_span_width_q26: i32,
    ) -> BandSpansPlacement {
        if !self.intersects_vertical_span(y_top_q26, line_h_q26) {
            return BandSpansPlacement::Unobstructed;
        }

        let y_bot_q26 = y_top_q26 + line_h_q26;
        let col_r_q26 = col_x_q26 + col_width_q26;
        let mut intervals: [(i32, i32); 12] = [(0, 0); 12];
        let mut iv_len = 0usize;
        let mut touched = false;
        let mut earliest_jump_y = i32::MAX;

        if let Some(cg) = &self.contour_grid {
            match cg.resolve_band(
                col_x_q26,
                col_width_q26,
                y_top_q26,
                line_h_q26,
                min_span_width_q26,
            ) {
                ContourBandPlacement::Unobstructed => {
                    intervals[0] = (col_x_q26, col_r_q26);
                    iv_len = 1;
                }
                ContourBandPlacement::Available {
                    all_spans,
                    span_count,
                    ..
                } => {
                    touched = true;
                    for sp in &all_spans[..span_count.min(12)] {
                        intervals[iv_len] = (sp.x_left_q26, sp.x_right_q26);
                        iv_len += 1;
                    }
                }
                ContourBandPlacement::BlockedJump { next_y_q26 } => {
                    return BandSpansPlacement::BlockedJump { next_y_q26 };
                }
            }
        } else {
            intervals[0] = (col_x_q26, col_r_q26);
            iv_len = 1;
        }

        for (obs_idx, obs) in self.obstacles.iter().enumerate() {
            if obs.y_bottom_q26 <= y_top_q26 || obs.y_top_q26 >= y_bot_q26 {
                continue;
            }
            if obs.full_width_barrier {
                touched = true;
                earliest_jump_y = earliest_jump_y.min(obs.y_bottom_q26);
                iv_len = 0;
                break;
            }
            if obs.x_right_q26 <= col_x_q26 || obs.x_left_q26 >= col_r_q26 {
                continue;
            }
            touched = true;
            earliest_jump_y = earliest_jump_y.min(obs.y_bottom_q26);
            let policy = self
                .side_policies
                .get(obs_idx)
                .copied()
                .unwrap_or(WrapSidePolicy::BothSides);

            let mut next_ivs: [(i32, i32); 12] = [(0, 0); 12];
            let mut next_len = 0usize;
            for &(a, b) in &intervals[..iv_len] {
                if obs.x_right_q26 <= a || obs.x_left_q26 >= b {
                    if next_len < 12 {
                        next_ivs[next_len] = (a, b);
                        next_len += 1;
                    }
                } else {
                    let left_span = (obs.x_left_q26 > a).then_some((a, obs.x_left_q26));
                    let right_span = (obs.x_right_q26 < b).then_some((obs.x_right_q26, b));
                    match policy {
                        WrapSidePolicy::LeftOnly => {
                            if let Some(sp) = left_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                        WrapSidePolicy::RightOnly => {
                            if let Some(sp) = right_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                        WrapSidePolicy::LargestArea => {
                            let chosen = match (left_span, right_span) {
                                (Some(ls), Some(rs)) => {
                                    if (ls.1 - ls.0) >= (rs.1 - rs.0) {
                                        Some(ls)
                                    } else {
                                        Some(rs)
                                    }
                                }
                                (Some(ls), None) => Some(ls),
                                (None, Some(rs)) => Some(rs),
                                (None, None) => None,
                            };
                            if let Some(sp) = chosen {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                        _ => {
                            if let Some(sp) = left_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                            if let Some(sp) = right_span {
                                if next_len < 12 {
                                    next_ivs[next_len] = sp;
                                    next_len += 1;
                                }
                            }
                        }
                    }
                }
            }
            intervals = next_ivs;
            iv_len = next_len;
            if iv_len == 0 {
                break;
            }
        }

        if !touched {
            return BandSpansPlacement::Unobstructed;
        }

        let mut out_spans: [(i32, i32); 12] = [(0, 0); 12];
        let mut count = 0usize;
        for &(a, b) in &intervals[..iv_len] {
            let w = b - a;
            if w >= min_span_width_q26 && count < 12 {
                out_spans[count] = (a, w);
                count += 1;
            }
        }
        if count == 0 {
            BandSpansPlacement::BlockedJump {
                next_y_q26: if earliest_jump_y == i32::MAX {
                    y_bot_q26
                } else {
                    earliest_jump_y.max(y_top_q26 + 64)
                },
            }
        } else {
            out_spans[..count].sort_by_key(|&(x, _)| x);
            BandSpansPlacement::Spans {
                spans: out_spans,
                count,
            }
        }
    }
}

pub fn naive_resolve_band_scan(
    obstacles: &[WrapObstacle],
    col_x_q26: i32,
    col_width_q26: i32,
    y_top_q26: i32,
    line_h_q26: i32,
    min_line_width_q26: i32,
) -> BandPlacement {
    let y_bot = y_top_q26 + line_h_q26;
    let col_r = col_x_q26 + col_width_q26;
    let mut intervals = vec![(col_x_q26, col_r)];
    let mut touched = false;
    let mut earliest_jump = i32::MAX;

    for obs in obstacles {
        if obs.y_bottom_q26 <= y_top_q26 || obs.y_top_q26 >= y_bot {
            continue;
        }
        if obs.full_width_barrier {
            touched = true;
            earliest_jump = earliest_jump.min(obs.y_bottom_q26);
            intervals.clear();
            break;
        }
        if obs.x_right_q26 <= col_x_q26 || obs.x_left_q26 >= col_r {
            continue;
        }
        touched = true;
        earliest_jump = earliest_jump.min(obs.y_bottom_q26);
        let mut next = Vec::with_capacity(intervals.len() + 1);
        for (a, b) in intervals {
            if obs.x_right_q26 <= a || obs.x_left_q26 >= b {
                next.push((a, b));
            } else {
                if obs.x_left_q26 > a {
                    next.push((a, obs.x_left_q26));
                }
                if obs.x_right_q26 < b {
                    next.push((obs.x_right_q26, b));
                }
            }
        }
        intervals = next;
    }

    if !touched {
        return BandPlacement::Unobstructed;
    }

    let mut best: Option<(i32, i32)> = None;
    for (a, b) in intervals {
        let w = b - a;
        if w >= min_line_width_q26 {
            match best {
                None => best = Some((a, w)),
                Some((_, bw)) if w > bw => best = Some((a, w)),
                _ => {}
            }
        }
    }

    match best {
        Some((ax, aw)) => BandPlacement::Available {
            x_q26: ax,
            width_q26: aw,
        },
        None => BandPlacement::BlockedJump {
            next_y_q26: earliest_jump.max(y_top_q26 + 64),
        },
    }
}
