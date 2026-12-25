#![forbid(unsafe_code)]

use crate::RasterImage;
use pgx2_contracts::{PointQ26, Q26Pt, RectQ26};

/// Represents `AlphaMaskBitGrid` (alpha mask bit grid) in `alpha_mask`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlphaMaskBitGrid {
    pub width: u32,
    pub height: u32,
    pub threshold: u8,
    pub words_per_row: usize,
    pub words: Vec<u64>,
    pub row_nonempty_bits: Vec<u64>,
}

impl AlphaMaskBitGrid {
    /// Constructs `AlphaMaskBitGrid` via `from_image`.
    pub fn from_image(img: &RasterImage, threshold: u8) -> Self {
        Self::from_rgba(img.width, img.height, &img.rgba, threshold)
    }

    /// Constructs `AlphaMaskBitGrid` via `from_rgba`.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8], threshold: u8) -> Self {
        let w = width as usize;
        let h = height as usize;
        let words_per_row = (w + 63) >> 6;
        let mut words = vec![0u64; words_per_row * h];
        let mut row_nonempty_bits = vec![0u64; (h + 63) >> 6];
        let thresh = threshold.max(1);

        for y in 0..h {
            let row_rgba_base = y * w * 4;
            let row_word_base = y * words_per_row;
            let mut row_any = 0u64;

            for wi in 0..words_per_row {
                let x_base = wi << 6;
                let valid_bits = (w - x_base).min(64);
                let mut mask = 0u64;
                for b in 0..valid_bits {
                    let a_off = row_rgba_base + ((x_base + b) << 2) + 3;
                    if a_off < rgba.len() && rgba[a_off] >= thresh {
                        mask |= 1u64 << b;
                    }
                }
                words[row_word_base + wi] = mask;
                row_any |= mask;
            }

            if row_any != 0 {
                row_nonempty_bits[y >> 6] |= 1u64 << (y & 63);
            }
        }

        Self {
            width,
            height,
            threshold: thresh,
            words_per_row,
            words,
            row_nonempty_bits,
        }
    }

    /// Reads `AlphaMaskBitGrid` via `get_bit`.
    #[inline]
    pub fn get_bit(&self, x: u32, y: u32) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let idx = (y as usize) * self.words_per_row + ((x as usize) >> 6);
        ((self.words[idx] >> (x & 63)) & 1) != 0
    }

    /// Updates `AlphaMaskBitGrid` via `set_bit`.
    #[inline]
    pub fn set_bit(&mut self, x: u32, y: u32) {
        if x >= self.width || y >= self.height {
            return;
        }
        let yi = y as usize;
        let idx = yi * self.words_per_row + ((x as usize) >> 6);
        self.words[idx] |= 1u64 << (x & 63);
        self.row_nonempty_bits[yi >> 6] |= 1u64 << (yi & 63);
    }

    /// Executes `opaque_pixel_count` on `AlphaMaskBitGrid`.
    pub fn opaque_pixel_count(&self) -> u64 {
        let mut total = 0u64;
        for &w in &self.words {
            total += w.count_ones() as u64;
        }
        total
    }

    /// Returns whether `AlphaMaskBitGrid` satisfies `is_row_empty`.
    #[inline]
    pub fn is_row_empty(&self, y: u32) -> bool {
        if y >= self.height {
            return true;
        }
        let yi = y as usize;
        ((self.row_nonempty_bits[yi >> 6] >> (yi & 63)) & 1) == 0
    }

    /// Executes `row_x_bounds` on `AlphaMaskBitGrid`.
    pub fn row_x_bounds(&self, y: u32) -> Option<(u32, u32)> {
        if self.is_row_empty(y) {
            return None;
        }
        let base = (y as usize) * self.words_per_row;
        let row_words = &self.words[base..base + self.words_per_row];

        let mut min_x = None;
        for (wi, &word) in row_words.iter().enumerate() {
            if word != 0 {
                min_x = Some(((wi << 6) as u32) + word.trailing_zeros());
                break;
            }
        }

        let mut max_x = 0u32;
        for (wi, &word) in row_words.iter().enumerate().rev() {
            if word != 0 {
                max_x = ((wi << 6) as u32) + (63 - word.leading_zeros()) + 1;
                break;
            }
        }

        min_x.map(|lx| (lx, max_x.min(self.width)))
    }

    /// Executes `band_x_bounds` on `AlphaMaskBitGrid`.
    pub fn band_x_bounds(&self, y_start: u32, y_end: u32) -> Option<(u32, u32)> {
        let y0 = y_start.min(self.height);
        let y1 = y_end.min(self.height);
        if y0 >= y1 || self.words_per_row == 0 {
            return None;
        }

        let mut first_word_idx: Option<usize> = None;
        let mut first_or = 0u64;
        for wi in 0..self.words_per_row {
            let mut acc = 0u64;
            for y in y0..y1 {
                if !self.is_row_empty(y) {
                    acc |= self.words[(y as usize) * self.words_per_row + wi];
                }
            }
            if acc != 0 {
                first_word_idx = Some(wi);
                first_or = acc;
                break;
            }
        }
        let f_wi = first_word_idx?;
        let min_x = ((f_wi << 6) as u32) + first_or.trailing_zeros();

        let mut max_x = min_x + 1;
        for wi in (f_wi..self.words_per_row).rev() {
            let mut acc = 0u64;
            for y in y0..y1 {
                if !self.is_row_empty(y) {
                    acc |= self.words[(y as usize) * self.words_per_row + wi];
                }
            }
            if acc != 0 {
                max_x = ((wi << 6) as u32) + (63 - acc.leading_zeros()) + 1;
                break;
            }
        }

        Some((min_x, max_x.min(self.width)))
    }

    /// Executes `row_opaque_spans` on `AlphaMaskBitGrid`.
    pub fn row_opaque_spans(&self, y: u32) -> Vec<(u32, u32)> {
        if self.is_row_empty(y) {
            return Vec::new();
        }
        let base = (y as usize) * self.words_per_row;
        let row_words = &self.words[base..base + self.words_per_row];
        let mut spans: Vec<(u32, u32)> = Vec::new();
        let mut open_start: Option<u32> = None;

        for (wi, &raw_word) in row_words.iter().enumerate() {
            let word_x0 = (wi << 6) as u32;
            let valid = (self.width.saturating_sub(word_x0)).min(64);
            let valid_mask = if valid == 64 {
                u64::MAX
            } else {
                (1u64 << valid) - 1
            };
            let word = raw_word & valid_mask;

            if word == 0 {
                if let Some(st) = open_start.take() {
                    spans.push((st, word_x0));
                }
                continue;
            }
            if valid == 64 && word == u64::MAX {
                if open_start.is_none() {
                    open_start = Some(word_x0);
                }
                continue;
            }

            let mut bit = 0u32;
            while bit < valid {
                if let Some(st) = open_start {
                    let shifted_inv = (!word) >> bit;
                    let ones = shifted_inv.trailing_zeros().min(valid - bit);
                    bit += ones;
                    if bit < valid {
                        spans.push((st, word_x0 + bit));
                        open_start = None;
                    }
                } else {
                    let shifted = word >> bit;
                    if shifted == 0 {
                        break;
                    }
                    let zeros = shifted.trailing_zeros().min(valid - bit);
                    bit += zeros;
                    if bit < valid {
                        open_start = Some(word_x0 + bit);
                    }
                }
            }
        }

        if let Some(st) = open_start {
            spans.push((st, self.width));
        }
        spans
    }

    /// Executes `tight_opaque_bbox` on `AlphaMaskBitGrid`.
    pub fn tight_opaque_bbox(&self) -> Option<(u32, u32, u32, u32)> {
        let mut min_y: Option<u32> = None;
        let mut max_y = 0u32;
        let mut min_x = u32::MAX;
        let mut max_x = 0u32;

        for y in 0..self.height {
            if let Some((lx, rx)) = self.row_x_bounds(y) {
                if min_y.is_none() {
                    min_y = Some(y);
                }
                max_y = y + 1;
                min_x = min_x.min(lx);
                max_x = max_x.max(rx);
            }
        }

        min_y.map(|ty| (min_x, ty, max_x - min_x, max_y - ty))
    }

    /// Executes `dilate_box_radius` on `AlphaMaskBitGrid`.
    pub fn dilate_box_radius(&self, radius_px: u32) -> Self {
        if radius_px == 0 || self.width == 0 || self.height == 0 {
            return self.clone();
        }
        let h = self.height as usize;
        let wpr = self.words_per_row;
        let last_valid = (self.width as usize) & 63;
        let tail_mask = if last_valid == 0 {
            u64::MAX
        } else {
            (1u64 << last_valid) - 1
        };

        let mut horiz = self.words.clone();
        let mut next_horiz = vec![0u64; horiz.len()];

        let mut rem_r = radius_px;
        while rem_r > 0 {
            let step = rem_r.min(31);
            rem_r -= step;
            for y in 0..h {
                let row_off = y * wpr;
                for wi in 0..wpr {
                    let cur = horiz[row_off + wi];
                    let prev = if wi > 0 { horiz[row_off + wi - 1] } else { 0 };
                    let next = if wi + 1 < wpr {
                        horiz[row_off + wi + 1]
                    } else {
                        0
                    };

                    let mut acc = cur;
                    for s in 1..=step {
                        let sh_right = (cur << s) | (prev >> (64 - s));
                        let sh_left = (cur >> s) | (next << (64 - s));
                        acc |= sh_right | sh_left;
                    }
                    if wi + 1 == wpr {
                        acc &= tail_mask;
                    }
                    next_horiz[row_off + wi] = acc;
                }
            }
            std::mem::swap(&mut horiz, &mut next_horiz);
        }

        let r = radius_px as usize;
        let mut out_words = vec![0u64; horiz.len()];
        let mut out_nonempty = vec![0u64; (h + 63) >> 6];

        for y in 0..h {
            let y0 = y.saturating_sub(r);
            let y1 = (y + r + 1).min(h);
            let dst_off = y * wpr;
            let mut row_any = 0u64;
            for wi in 0..wpr {
                let mut acc = 0u64;
                for sy in y0..y1 {
                    acc |= horiz[sy * wpr + wi];
                }
                out_words[dst_off + wi] = acc;
                row_any |= acc;
            }
            if row_any != 0 {
                out_nonempty[y >> 6] |= 1u64 << (y & 63);
            }
        }

        Self {
            width: self.width,
            height: self.height,
            threshold: self.threshold,
            words_per_row: wpr,
            words: out_words,
            row_nonempty_bits: out_nonempty,
        }
    }

    /// Executes `trace_outer_contour_px` on `AlphaMaskBitGrid`.
    pub fn trace_outer_contour_px(&self) -> Vec<(i32, i32)> {
        let mut start: Option<(i32, i32)> = None;
        'find_seed: for y in 0..self.height {
            if self.is_row_empty(y) {
                continue;
            }
            if let Some((lx, _)) = self.row_x_bounds(y) {
                start = Some((lx as i32, y as i32));
                break 'find_seed;
            }
        }
        let seed = match start {
            Some(s) => s,
            None => return Vec::new(),
        };

        const DIRS: [(i32, i32); 8] = [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ];

        let is_fg = |px: i32, py: i32| -> bool {
            if px < 0 || py < 0 {
                false
            } else {
                self.get_bit(px as u32, py as u32)
            }
        };

        let mut contour = Vec::with_capacity(((self.width + self.height) * 2) as usize);
        contour.push(seed);

        let mut cur = seed;
        let mut backtrack_dir = 4usize;
        let max_steps = ((self.width as usize) * (self.height as usize))
            .saturating_mul(2)
            .clamp(64, 262_144);

        for _ in 0..max_steps {
            let mut found_next: Option<(usize, (i32, i32))> = None;
            for step in 1..=8usize {
                let d = (backtrack_dir + step) & 7;
                let nx = cur.0 + DIRS[d].0;
                let ny = cur.1 + DIRS[d].1;
                if is_fg(nx, ny) {
                    found_next = Some((d, (nx, ny)));
                    break;
                }
            }
            match found_next {
                None => break,
                Some((move_dir, next_pt)) => {
                    if next_pt == seed && contour.len() >= 3 {
                        break;
                    }
                    contour.push(next_pt);
                    cur = next_pt;
                    backtrack_dir = (move_dir + 4) & 7;
                }
            }
        }

        contour
    }

    /// Executes `extract_wrap_polygon_q26` on `AlphaMaskBitGrid`.
    pub fn extract_wrap_polygon_q26(
        &self,
        dest_rect: RectQ26,
        simplify_tolerance_q26: i32,
    ) -> Vec<PointQ26> {
        if self.width == 0 || self.height == 0 {
            return Vec::new();
        }
        let raw_px = self.trace_outer_contour_px();
        if raw_px.is_empty() {
            return Vec::new();
        }
        if raw_px.len() < 3 {
            if let Some((bx, by, bw, bh)) = self.tight_opaque_bbox() {
                let rw = dest_rect.width().0 as i64;
                let rh = dest_rect.height().0 as i64;
                let x0 = dest_rect.min_x.0 + (((bx as i64) * rw) / (self.width as i64)) as i32;
                let y0 = dest_rect.min_y.0 + (((by as i64) * rh) / (self.height as i64)) as i32;
                let x1 =
                    dest_rect.min_x.0 + ((((bx + bw) as i64) * rw) / (self.width as i64)) as i32;
                let y1 =
                    dest_rect.min_y.0 + ((((by + bh) as i64) * rh) / (self.height as i64)) as i32;
                return vec![
                    PointQ26::new(Q26Pt(x0), Q26Pt(y0)),
                    PointQ26::new(Q26Pt(x1), Q26Pt(y0)),
                    PointQ26::new(Q26Pt(x1), Q26Pt(y1)),
                    PointQ26::new(Q26Pt(x0), Q26Pt(y1)),
                ];
            }
            return Vec::new();
        }

        let rw = dest_rect.width().0 as i64;
        let rh = dest_rect.height().0 as i64;
        let sw = (self.width.max(1)) as i64;
        let sh = (self.height.max(1)) as i64;

        let mut pts_q26: Vec<PointQ26> = Vec::with_capacity(raw_px.len());
        for &(px, py) in &raw_px {
            let qx = dest_rect.min_x.0 + ((((px as i64) * 2 + 1) * rw) / (2 * sw)) as i32;
            let qy = dest_rect.min_y.0 + ((((py as i64) * 2 + 1) * rh) / (2 * sh)) as i32;
            let pt = PointQ26::new(Q26Pt(qx), Q26Pt(qy));
            if pts_q26.last() != Some(&pt) {
                pts_q26.push(pt);
            }
        }

        rdp_simplify_closed_polygon_q26(&pts_q26, simplify_tolerance_q26.max(8))
    }
}

/// Computes or performs `naive_alpha_row_bounds_rgba` in `alpha_mask`.
pub fn naive_alpha_row_bounds_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    threshold: u8,
    y: u32,
) -> Option<(u32, u32)> {
    if y >= height || width == 0 {
        return None;
    }
    let w = width as usize;
    let base = (y as usize) * w * 4;
    let thresh = threshold.max(1);
    let mut min_x: Option<u32> = None;
    let mut max_x = 0u32;
    for x in 0..w {
        if rgba[base + x * 4 + 3] >= thresh {
            if min_x.is_none() {
                min_x = Some(x as u32);
            }
            max_x = (x + 1) as u32;
        }
    }
    min_x.map(|lx| (lx, max_x))
}

fn point_segment_dist_sq_q26(p: PointQ26, a: PointQ26, b: PointQ26) -> i64 {
    let dx = (b.x.0 - a.x.0) as i64;
    let dy = (b.y.0 - a.y.0) as i64;
    let px = (p.x.0 - a.x.0) as i64;
    let py = (p.y.0 - a.y.0) as i64;
    let seg_len_sq = dx * dx + dy * dy;
    if seg_len_sq == 0 {
        return px * px + py * py;
    }
    let cross = px * dy - py * dx;
    (cross * cross) / seg_len_sq.max(1)
}

fn rdp_open_chain(pts: &[PointQ26], eps_sq: i64, keep: &mut [bool], i0: usize, i1: usize) {
    if i1 <= i0 + 1 {
        return;
    }
    let a = pts[i0];
    let b = pts[i1];
    let mut best_idx = i0;
    let mut best_d2 = -1i64;
    for (idx, &pt) in pts.iter().enumerate().take(i1).skip(i0 + 1) {
        let d2 = point_segment_dist_sq_q26(pt, a, b);
        if d2 > best_d2 {
            best_d2 = d2;
            best_idx = idx;
        }
    }
    if best_d2 > eps_sq {
        keep[best_idx] = true;
        rdp_open_chain(pts, eps_sq, keep, i0, best_idx);
        rdp_open_chain(pts, eps_sq, keep, best_idx, i1);
    }
}

/// Computes or performs `rdp_simplify_closed_polygon_q26` in `alpha_mask`.
pub fn rdp_simplify_closed_polygon_q26(pts: &[PointQ26], tolerance_q26: i32) -> Vec<PointQ26> {
    if pts.len() <= 4 {
        return pts.to_vec();
    }
    let anchor0 = 0usize;
    let mut anchor1 = pts.len() / 2;
    let mut max_d2 = -1i64;
    for (i, p) in pts.iter().enumerate().skip(1) {
        let dx = (p.x.0 - pts[anchor0].x.0) as i64;
        let dy = (p.y.0 - pts[anchor0].y.0) as i64;
        let d2 = dx * dx + dy * dy;
        if d2 > max_d2 {
            max_d2 = d2;
            anchor1 = i;
        }
    }

    let eps_sq = (tolerance_q26 as i64) * (tolerance_q26 as i64);

    let mut chain_a: Vec<PointQ26> = Vec::with_capacity(anchor1 + 1);
    chain_a.extend_from_slice(&pts[anchor0..=anchor1]);
    let mut keep_a = vec![false; chain_a.len()];
    keep_a[0] = true;
    if let Some(last) = keep_a.last_mut() {
        *last = true;
    }
    rdp_open_chain(&chain_a, eps_sq, &mut keep_a, 0, chain_a.len() - 1);

    let mut chain_b: Vec<PointQ26> = Vec::with_capacity(pts.len() - anchor1 + 1);
    chain_b.extend_from_slice(&pts[anchor1..]);
    chain_b.push(pts[anchor0]);
    let mut keep_b = vec![false; chain_b.len()];
    keep_b[0] = true;
    if let Some(last) = keep_b.last_mut() {
        *last = true;
    }
    rdp_open_chain(&chain_b, eps_sq, &mut keep_b, 0, chain_b.len() - 1);

    let mut simplified = Vec::new();
    for (i, &k) in keep_a.iter().enumerate() {
        if k && i + 1 < chain_a.len() {
            simplified.push(chain_a[i]);
        }
    }
    for (i, &k) in keep_b.iter().enumerate() {
        if k && i + 1 < chain_b.len() {
            simplified.push(chain_b[i]);
        }
    }

    if simplified.len() < 3 {
        pts.to_vec()
    } else {
        simplified
    }
}
