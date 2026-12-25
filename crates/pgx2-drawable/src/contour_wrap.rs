#![forbid(unsafe_code)]

use crate::bezier::{BezierPath, PointF32, RectF32};
use crate::path_ops::{
    offset_path_outward_polygons, scanline_x_chords_for_polygons, FillRule, OffsetJoinStyle,
};
use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, RectQ26, Q26_SCALE};
use pgx2_image::AlphaMaskBitGrid;
use pgx2_wire::ObjectId;

/// Enumerates `WrapFitMode` variants for `contour_wrap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WrapFitMode {
    NoneOverlay,
    AroundBoundingBox,
    #[default]
    AroundContour,
    AroundAlphaChannel {
        alpha_threshold: u8,
    },
    AboveAndBelow,
}

/// Enumerates `WrapSidePolicy` variants for `contour_wrap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WrapSidePolicy {
    #[default]
    BothSides = 0,
    LeftOnly = 1,
    RightOnly = 2,
    LargestArea = 3,
}

impl WrapSidePolicy {
    /// Constructs `WrapSidePolicy` via `from_u64`.
    pub fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::LeftOnly,
            2 => Self::RightOnly,
            3 => Self::LargestArea,
            _ => Self::BothSides,
        }
    }
}

/// Represents `WrapChordQ26` (wrap chord 26) in `contour_wrap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WrapChordQ26 {
    pub x_left_q26: i32,
    pub x_right_q26: i32,
}

impl WrapChordQ26 {
    /// Creates a new `WrapChordQ26` instance.
    #[inline]
    pub const fn new(x_left_q26: i32, x_right_q26: i32) -> Self {
        Self {
            x_left_q26,
            x_right_q26,
        }
    }

    /// Executes `width_q26` on `WrapChordQ26`.
    #[inline]
    pub const fn width_q26(self) -> i32 {
        self.x_right_q26.saturating_sub(self.x_left_q26)
    }
}

/// Enumerates `ContourBandPlacement` variants for `contour_wrap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContourBandPlacement {
    Unobstructed,
    Available {
        x_q26: i32,
        width_q26: i32,
        all_spans: [WrapChordQ26; 6],
        span_count: usize,
    },
    BlockedJump {
        next_y_q26: i32,
    },
}

/// Represents `ContourObstacle` (contour obstacle) in `contour_wrap`.
#[derive(Debug, Clone)]
pub struct ContourObstacle {
    pub drawable_id: ObjectId,
    pub fit_mode: WrapFitMode,
    pub side_policy: WrapSidePolicy,
    pub fill_rule: FillRule,
    pub margin_pt: f32,
    pub expanded_bounds_q26: RectQ26,
    pub expanded_polygons: Vec<Vec<PointF32>>,
}

impl ContourObstacle {
    /// Constructs `ContourObstacle` via `from_bounding_box`.
    pub fn from_bounding_box(
        drawable_id: ObjectId,
        rect_q26: RectQ26,
        margin_pt: f32,
        above_and_below: bool,
        side_policy: WrapSidePolicy,
    ) -> Self {
        let m_q26 = Q26Pt::from_pt_f32(margin_pt.max(0.0));
        let exp = rect_q26.expand(m_q26);
        let rf = RectF32::from_q26(exp);
        let poly = vec![
            PointF32::new(rf.min_x, rf.min_y),
            PointF32::new(rf.max_x, rf.min_y),
            PointF32::new(rf.max_x, rf.max_y),
            PointF32::new(rf.min_x, rf.max_y),
        ];
        Self {
            drawable_id,
            fit_mode: if above_and_below {
                WrapFitMode::AboveAndBelow
            } else {
                WrapFitMode::AroundBoundingBox
            },
            side_policy,
            fill_rule: FillRule::NonZero,
            margin_pt: margin_pt.max(0.0),
            expanded_bounds_q26: exp,
            expanded_polygons: vec![poly],
        }
    }

    /// Constructs `ContourObstacle` via `from_bezier_path`.
    pub fn from_bezier_path(
        drawable_id: ObjectId,
        local_path: &BezierPath,
        world_transform: Affine2DQ26,
        margin_pt: f32,
        fit_mode: WrapFitMode,
        side_policy: WrapSidePolicy,
        fill_rule: FillRule,
    ) -> Self {
        let world_path = local_path.transformed_affine_q26(world_transform);
        let margin = margin_pt.max(0.0);
        match fit_mode {
            WrapFitMode::NoneOverlay => Self {
                drawable_id,
                fit_mode,
                side_policy,
                fill_rule,
                margin_pt: 0.0,
                expanded_bounds_q26: RectQ26::default(),
                expanded_polygons: Vec::new(),
            },
            WrapFitMode::AroundBoundingBox | WrapFitMode::AboveAndBelow => Self::from_bounding_box(
                drawable_id,
                world_path.exact_bounds_q26(),
                margin,
                fit_mode == WrapFitMode::AboveAndBelow,
                side_policy,
            ),
            WrapFitMode::AroundContour | WrapFitMode::AroundAlphaChannel { .. } => {
                let polys = offset_path_outward_polygons(
                    &world_path,
                    margin,
                    OffsetJoinStyle::Miter { miter_limit: 2.6 },
                    0.35,
                );
                let mut bounds = RectF32::EMPTY;
                for poly in &polys {
                    for &pt in poly {
                        bounds.include_point(pt);
                    }
                }
                let exp_q26 = if bounds.is_valid() {
                    bounds.to_q26()
                } else {
                    world_path
                        .exact_bounds_q26()
                        .expand(Q26Pt::from_pt_f32(margin))
                };
                Self {
                    drawable_id,
                    fit_mode,
                    side_policy,
                    fill_rule,
                    margin_pt: margin,
                    expanded_bounds_q26: exp_q26,
                    expanded_polygons: polys,
                }
            }
        }
    }

    /// Constructs `ContourObstacle` via `from_alpha_mask`.
    pub fn from_alpha_mask(
        drawable_id: ObjectId,
        alpha_grid: &AlphaMaskBitGrid,
        dest_rect_q26: RectQ26,
        world_transform: Affine2DQ26,
        margin_pt: f32,
        alpha_threshold: u8,
        side_policy: WrapSidePolicy,
    ) -> Self {
        let dest_w_pt = dest_rect_q26.width().to_pt_f32().max(1.0);
        let px_per_pt = (alpha_grid.width as f32) / dest_w_pt;
        let dilate_px = ((margin_pt.max(0.0) * px_per_pt).ceil() as u32).min(64);
        let dilated = if dilate_px > 0 {
            alpha_grid.dilate_box_radius(dilate_px)
        } else {
            alpha_grid.clone()
        };
        let raw_poly_q26: Vec<PointQ26> = dilated.extract_wrap_polygon_q26(dest_rect_q26, 64);
        if raw_poly_q26.len() < 3 {
            return Self::from_bounding_box(
                drawable_id,
                world_transform.transformed_aabb(dest_rect_q26),
                margin_pt,
                false,
                side_policy,
            );
        }
        let path = BezierPath::from_q26_polygon(&raw_poly_q26);
        let world_path = path.transformed_affine_q26(world_transform);
        let residual_pt = if dilate_px == 0 {
            margin_pt.max(0.0)
        } else {
            0.0
        };
        let polys =
            offset_path_outward_polygons(&world_path, residual_pt, OffsetJoinStyle::Round, 0.35);
        let mut bounds = RectF32::EMPTY;
        for poly in &polys {
            for &pt in poly {
                bounds.include_point(pt);
            }
        }
        Self {
            drawable_id,
            fit_mode: WrapFitMode::AroundAlphaChannel { alpha_threshold },
            side_policy,
            fill_rule: FillRule::NonZero,
            margin_pt: margin_pt.max(0.0),
            expanded_bounds_q26: bounds.to_q26(),
            expanded_polygons: polys,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct BandBlockedChord {
    x_left_q26: i32,
    x_right_q26: i32,
    y_top_q26: i32,
    y_bottom_q26: i32,
    full_width_barrier: bool,
    side_policy: WrapSidePolicy,
    anchor_center_x_q26: i32,
}

/// Represents `ContourWrapBitGrid` (contour wrap bit grid) in `contour_wrap`.
#[derive(Debug, Clone)]
pub struct ContourWrapBitGrid {
    words: [u64; 4],
    or_summary: u64,
    band_offsets: [u32; 257],
    band_chords: Vec<BandBlockedChord>,
    obstacle_count: usize,
}

impl Default for ContourWrapBitGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl ContourWrapBitGrid {
    /// Constant `BAND_SHIFT_Q26` (BAND SHIFT Q26).
    pub const BAND_SHIFT_Q26: i32 = 8;
    /// Constant `BAND_HEIGHT_Q26` (BAND HEIGHT Q26).
    pub const BAND_HEIGHT_Q26: i32 = 1 << Self::BAND_SHIFT_Q26;
    /// Constant `MAX_BANDS` (MAX BANDS).
    pub const MAX_BANDS: usize = 256;

    /// Creates a new `ContourWrapBitGrid` instance.
    pub fn new() -> Self {
        Self {
            words: [0; 4],
            or_summary: 0,
            band_offsets: [0; 257],
            band_chords: Vec::new(),
            obstacle_count: 0,
        }
    }

    /// Executes `build_from_obstacles` on `ContourWrapBitGrid`.
    pub fn build_from_obstacles(obstacles: &[ContourObstacle]) -> Self {
        let mut words = [0u64; 4];
        let mut per_band: Vec<Vec<BandBlockedChord>> = vec![Vec::new(); Self::MAX_BANDS];
        let mut active_obstacles = 0usize;

        for obs in obstacles {
            if obs.fit_mode == WrapFitMode::NoneOverlay || obs.expanded_bounds_q26.is_empty() {
                continue;
            }
            let y_top = obs.expanded_bounds_q26.min_y.0;
            let y_bot = obs.expanded_bounds_q26.max_y.0;
            if y_bot <= y_top {
                continue;
            }
            active_obstacles += 1;
            let b_start = Self::band_index(y_top);
            let b_end = Self::band_index(y_bot - 1);
            let center_x_q26 = obs.expanded_bounds_q26.center().x.0;

            for b in b_start..=b_end {
                let band_y0_q26 = ((b as i32) << Self::BAND_SHIFT_Q26).max(y_top);
                let band_y1_q26 = if b + 1 == Self::MAX_BANDS {
                    y_bot
                } else {
                    ((b as i32 + 1) << Self::BAND_SHIFT_Q26).min(y_bot)
                };
                if band_y1_q26 <= band_y0_q26 {
                    continue;
                }

                if obs.fit_mode == WrapFitMode::AboveAndBelow {
                    words[b >> 6] |= 1u64 << (b & 63);
                    per_band[b].push(BandBlockedChord {
                        x_left_q26: obs.expanded_bounds_q26.min_x.0,
                        x_right_q26: obs.expanded_bounds_q26.max_x.0,
                        y_top_q26: y_top,
                        y_bottom_q26: y_bot,
                        full_width_barrier: true,
                        side_policy: obs.side_policy,
                        anchor_center_x_q26: center_x_q26,
                    });
                    continue;
                }

                if obs.fit_mode == WrapFitMode::AroundBoundingBox {
                    words[b >> 6] |= 1u64 << (b & 63);
                    per_band[b].push(BandBlockedChord {
                        x_left_q26: obs.expanded_bounds_q26.min_x.0,
                        x_right_q26: obs.expanded_bounds_q26.max_x.0,
                        y_top_q26: y_top,
                        y_bottom_q26: y_bot,
                        full_width_barrier: false,
                        side_policy: obs.side_policy,
                        anchor_center_x_q26: center_x_q26,
                    });
                    continue;
                }

                let sample_ys_pt = [
                    (band_y0_q26 as f32 + 4.0) / (Q26_SCALE as f32),
                    (0.5 * ((band_y0_q26 + band_y1_q26) as f32)) / (Q26_SCALE as f32),
                    ((band_y1_q26 - 4).max(band_y0_q26) as f32) / (Q26_SCALE as f32),
                ];

                let mut merged_chords: Vec<(i32, i32)> = Vec::new();
                for sy in sample_ys_pt {
                    for (xl, xr) in
                        scanline_x_chords_for_polygons(&obs.expanded_polygons, sy, obs.fill_rule)
                    {
                        let l_q26 = Q26Pt::from_pt_f32(xl).0;
                        let r_q26 = Q26Pt::from_pt_f32(xr).0;
                        if r_q26 > l_q26 {
                            merged_chords.push((l_q26, r_q26));
                        }
                    }
                }

                if merged_chords.is_empty() {
                    continue;
                }
                merged_chords.sort_unstable_by_key(|c| c.0);
                let mut coalesced: Vec<(i32, i32)> = Vec::with_capacity(merged_chords.len());
                for (l, r) in merged_chords {
                    if let Some(last) = coalesced.last_mut() {
                        if l <= last.1 + 32 {
                            last.1 = last.1.max(r);
                        } else {
                            coalesced.push((l, r));
                        }
                    } else {
                        coalesced.push((l, r));
                    }
                }

                words[b >> 6] |= 1u64 << (b & 63);
                for (l_q26, r_q26) in coalesced {
                    per_band[b].push(BandBlockedChord {
                        x_left_q26: l_q26,
                        x_right_q26: r_q26,
                        y_top_q26: band_y0_q26,
                        y_bottom_q26: band_y1_q26,
                        full_width_barrier: false,
                        side_policy: obs.side_policy,
                        anchor_center_x_q26: center_x_q26,
                    });
                }
            }
        }

        let mut band_offsets = [0u32; 257];
        let total_chords: usize = per_band.iter().map(|v| v.len()).sum();
        let mut band_chords = Vec::with_capacity(total_chords);
        for b in 0..Self::MAX_BANDS {
            band_offsets[b] = band_chords.len() as u32;
            band_chords.extend_from_slice(&per_band[b]);
        }
        band_offsets[Self::MAX_BANDS] = band_chords.len() as u32;

        Self {
            words,
            or_summary: words[0] | words[1] | words[2] | words[3],
            band_offsets,
            band_chords,
            obstacle_count: active_obstacles,
        }
    }

    /// Returns whether `ContourWrapBitGrid` satisfies `is_empty`.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.or_summary == 0
    }

    /// Executes `obstacle_count` on `ContourWrapBitGrid`.
    #[inline]
    pub fn obstacle_count(&self) -> usize {
        self.obstacle_count
    }

    /// Executes `chord_entry_count` on `ContourWrapBitGrid`.
    #[inline]
    pub fn chord_entry_count(&self) -> usize {
        self.band_chords.len()
    }

    /// Executes `occupied_band_count` on `ContourWrapBitGrid`.
    #[inline]
    pub fn occupied_band_count(&self) -> u32 {
        self.words[0].count_ones()
            + self.words[1].count_ones()
            + self.words[2].count_ones()
            + self.words[3].count_ones()
    }

    /// Executes `occupancy_words` on `ContourWrapBitGrid`.
    #[inline]
    pub fn occupancy_words(&self) -> [u64; 4] {
        self.words
    }

    #[inline]
    fn band_index(y_q26: i32) -> usize {
        let shifted = y_q26.max(0) >> Self::BAND_SHIFT_Q26;
        (shifted as usize).min(Self::MAX_BANDS - 1)
    }

    /// Executes `intersects_vertical_span` on `ContourWrapBitGrid`.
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
            for w in (w0 + 1)..w1 {
                if self.words[w] != 0 {
                    return true;
                }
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

    /// Executes `resolve_band` on `ContourWrapBitGrid`.
    pub fn resolve_band(
        &self,
        col_x_q26: i32,
        col_width_q26: i32,
        y_top_q26: i32,
        line_h_q26: i32,
        min_line_width_q26: i32,
    ) -> ContourBandPlacement {
        if !self.intersects_vertical_span(y_top_q26, line_h_q26) {
            return ContourBandPlacement::Unobstructed;
        }
        let y_bot_q26 = y_top_q26 + line_h_q26;
        let col_r_q26 = col_x_q26 + col_width_q26;
        let b0 = Self::band_index(y_top_q26);
        let b1 = Self::band_index(y_bot_q26 - 1);

        let mut intervals: [WrapChordQ26; 12] = [WrapChordQ26::default(); 12];
        let mut iv_len = 1usize;
        intervals[0] = WrapChordQ26::new(col_x_q26, col_r_q26);

        let mut touched = false;
        let mut earliest_jump_y = i32::MAX;
        let mut prefer_largest = false;

        for b in b0..=b1 {
            if (self.words[b >> 6] & (1u64 << (b & 63))) == 0 {
                continue;
            }
            let start = self.band_offsets[b] as usize;
            let end = self.band_offsets[b + 1] as usize;
            for chord in &self.band_chords[start..end] {
                if chord.y_bottom_q26 <= y_top_q26 || chord.y_top_q26 >= y_bot_q26 {
                    continue;
                }
                if chord.full_width_barrier {
                    touched = true;
                    earliest_jump_y = earliest_jump_y.min(chord.y_bottom_q26);
                    iv_len = 0;
                    break;
                }
                let mut block_l = chord.x_left_q26;
                let mut block_r = chord.x_right_q26;
                match chord.side_policy {
                    WrapSidePolicy::LeftOnly => {
                        block_r = block_r.max(col_r_q26);
                    }
                    WrapSidePolicy::RightOnly => {
                        block_l = block_l.min(col_x_q26);
                    }
                    WrapSidePolicy::LargestArea => {
                        prefer_largest = true;
                        let _ = chord.anchor_center_x_q26;
                    }
                    WrapSidePolicy::BothSides => {}
                }

                if block_r <= col_x_q26 || block_l >= col_r_q26 {
                    continue;
                }
                touched = true;
                earliest_jump_y = earliest_jump_y.min(chord.y_bottom_q26);

                let mut next_ivs: [WrapChordQ26; 12] = [WrapChordQ26::default(); 12];
                let mut next_len = 0usize;
                for iv in &intervals[..iv_len] {
                    if block_r <= iv.x_left_q26 || block_l >= iv.x_right_q26 {
                        if next_len < 12 {
                            next_ivs[next_len] = *iv;
                            next_len += 1;
                        }
                    } else {
                        if block_l > iv.x_left_q26 && next_len < 12 {
                            next_ivs[next_len] = WrapChordQ26::new(iv.x_left_q26, block_l);
                            next_len += 1;
                        }
                        if block_r < iv.x_right_q26 && next_len < 12 {
                            next_ivs[next_len] = WrapChordQ26::new(block_r, iv.x_right_q26);
                            next_len += 1;
                        }
                    }
                }
                intervals = next_ivs;
                iv_len = next_len;
                if iv_len == 0 {
                    break;
                }
            }
            if iv_len == 0 {
                break;
            }
        }

        if !touched {
            return ContourBandPlacement::Unobstructed;
        }

        let mut valid_spans = [WrapChordQ26::default(); 6];
        let mut valid_count = 0usize;
        for iv in &intervals[..iv_len] {
            if iv.width_q26() >= min_line_width_q26 && valid_count < 6 {
                valid_spans[valid_count] = *iv;
                valid_count += 1;
            }
        }

        if valid_count == 0 {
            let jump = if earliest_jump_y == i32::MAX {
                y_bot_q26
            } else {
                earliest_jump_y.max(y_top_q26 + 64)
            };
            return ContourBandPlacement::BlockedJump { next_y_q26: jump };
        }

        let chosen = if prefer_largest || valid_count > 1 {
            valid_spans[..valid_count]
                .iter()
                .copied()
                .max_by_key(|s| s.width_q26())
                .unwrap_or(valid_spans[0])
        } else {
            valid_spans[0]
        };

        ContourBandPlacement::Available {
            x_q26: chosen.x_left_q26,
            width_q26: chosen.width_q26(),
            all_spans: valid_spans,
            span_count: valid_count,
        }
    }
}

/// Computes or performs `naive_polygon_line_wrap` in `contour_wrap`.
pub fn naive_polygon_line_wrap(
    obstacles: &[ContourObstacle],
    col_x_q26: i32,
    col_width_q26: i32,
    y_top_q26: i32,
    line_h_q26: i32,
    min_line_width_q26: i32,
) -> ContourBandPlacement {
    let y_bot_q26 = y_top_q26 + line_h_q26;
    let col_r_q26 = col_x_q26 + col_width_q26;
    let mut intervals = vec![WrapChordQ26::new(col_x_q26, col_r_q26)];
    let mut touched = false;
    let mut earliest_jump_y = i32::MAX;

    let sample_ys_pt = [
        (y_top_q26 as f32 + 4.0) / (Q26_SCALE as f32),
        (0.5 * ((y_top_q26 + y_bot_q26) as f32)) / (Q26_SCALE as f32),
        ((y_bot_q26 - 4).max(y_top_q26) as f32) / (Q26_SCALE as f32),
    ];

    for obs in obstacles {
        if obs.fit_mode == WrapFitMode::NoneOverlay {
            continue;
        }
        let oy0 = obs.expanded_bounds_q26.min_y.0;
        let oy1 = obs.expanded_bounds_q26.max_y.0;
        if oy1 <= y_top_q26 || oy0 >= y_bot_q26 {
            continue;
        }
        if obs.fit_mode == WrapFitMode::AboveAndBelow {
            touched = true;
            earliest_jump_y = earliest_jump_y.min(oy1);
            intervals.clear();
            break;
        }
        for sy in sample_ys_pt {
            let chords = scanline_x_chords_for_polygons(&obs.expanded_polygons, sy, obs.fill_rule);
            for (xl, xr) in chords {
                let mut bl = Q26Pt::from_pt_f32(xl).0;
                let mut br = Q26Pt::from_pt_f32(xr).0;
                match obs.side_policy {
                    WrapSidePolicy::LeftOnly => br = br.max(col_r_q26),
                    WrapSidePolicy::RightOnly => bl = bl.min(col_x_q26),
                    _ => {}
                }
                if br <= col_x_q26 || bl >= col_r_q26 {
                    continue;
                }
                touched = true;
                earliest_jump_y = earliest_jump_y.min(oy1);
                let mut next = Vec::with_capacity(intervals.len() + 1);
                for iv in &intervals {
                    if br <= iv.x_left_q26 || bl >= iv.x_right_q26 {
                        next.push(*iv);
                    } else {
                        if bl > iv.x_left_q26 {
                            next.push(WrapChordQ26::new(iv.x_left_q26, bl));
                        }
                        if br < iv.x_right_q26 {
                            next.push(WrapChordQ26::new(br, iv.x_right_q26));
                        }
                    }
                }
                intervals = next;
            }
        }
    }

    if !touched {
        return ContourBandPlacement::Unobstructed;
    }
    let mut valid_spans = [WrapChordQ26::default(); 6];
    let mut valid_count = 0usize;
    for iv in intervals {
        if iv.width_q26() >= min_line_width_q26 && valid_count < 6 {
            valid_spans[valid_count] = iv;
            valid_count += 1;
        }
    }
    if valid_count == 0 {
        return ContourBandPlacement::BlockedJump {
            next_y_q26: earliest_jump_y.min(y_bot_q26).max(y_top_q26 + 64),
        };
    }
    let chosen = valid_spans[..valid_count]
        .iter()
        .copied()
        .max_by_key(|s| s.width_q26())
        .unwrap_or(valid_spans[0]);
    ContourBandPlacement::Available {
        x_q26: chosen.x_left_q26,
        width_q26: chosen.width_q26(),
        all_spans: valid_spans,
        span_count: valid_count,
    }
}
