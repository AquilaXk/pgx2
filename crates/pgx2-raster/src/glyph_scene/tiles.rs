#![forbid(unsafe_code)]

//! Raster config, incremental dirty-tile framebuffer, and parallel page PNG rendering.

use crate::paint_blend::RasterCanvas;
use crate::subpixel_edge::{RasterError, TileDirtyBitmask64, TILE_SIZE_PX};
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::ColorRgba8;
use pgx2_font::{FontFace, SfntTag};
use pgx2_image::{decode_png, RasterImage};
use pgx2_layout::{PagePrimitive, PageScene, SceneGraph};
use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

type SbixPngCacheMap = BTreeMap<(u64, u16, u16), RasterImage>;
#[cfg(not(target_arch = "wasm32"))]
type ParallelPageBatchResult = Result<Vec<(Vec<u8>, PageRasterStats)>, RasterError>;

static SBIX_PNG_CACHE: OnceLock<RwLock<SbixPngCacheMap>> = OnceLock::new();

use super::primitives::{render_page_into_canvas, render_page_tile_bucket_into_canvas};

pub(super) fn decode_sbix_png_cached(
    face: &FontFace,
    gid: u16,
    target_ppem: u16,
    budget: &SecurityBudget,
) -> Option<RasterImage> {
    let key = (face.fingerprint, gid, target_ppem);
    let cache = SBIX_PNG_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()));
    if let Ok(guard) = cache.read() {
        if let Some(hit) = guard.get(&key) {
            return Some(hit.clone());
        }
    }
    let bmp = face.extract_sbix_bitmap(gid, target_ppem)?;
    if bmp.graphic_type != SfntTag::from_bytes(*b"png ") {
        return None;
    }
    let img = decode_png(bmp.payload, budget).ok()?;
    if let Ok(mut guard) = cache.write() {
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(key, img.clone());
    }
    Some(img)
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct RasterConfig {
    pub dpi: u32,
    pub paper_background: ColorRgba8,
    pub force_procedural_glyphs: bool,
    pub parallel_workers: usize,
}

impl Default for RasterConfig {
    fn default() -> Self {
        Self {
            dpi: 96,
            paper_background: ColorRgba8::WHITE,
            force_procedural_glyphs: false,
            parallel_workers: 4,
        }
    }
}

impl RasterConfig {
    pub fn with_dpi(dpi: u32) -> Self {
        Self {
            dpi: dpi.max(36),
            ..Self::default()
        }
    }

    pub fn with_paper_background(mut self, color: ColorRgba8) -> Self {
        self.paper_background = color;
        self
    }

    pub fn with_force_procedural_glyphs(mut self, enabled: bool) -> Self {
        self.force_procedural_glyphs = enabled;
        self
    }

    pub fn with_parallel_workers(mut self, workers: usize) -> Self {
        self.parallel_workers = workers.max(1);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageRasterStats {
    pub page_index: usize,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u32,
    pub draw_calls: usize,
    pub subpixel_aa_pixels: u64,
    pub dirty_tiles_rendered: usize,
    pub total_tiles: usize,
}

#[inline]
pub(super) fn parse_css_color(s: &str, fallback: ColorRgba8) -> ColorRgba8 {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("transparent") {
        return ColorRgba8::TRANSPARENT;
    }
    if let Some(c) = ColorRgba8::from_hex(t) {
        return c;
    }
    match t {
        "white" => ColorRgba8::WHITE,
        "black" => ColorRgba8::BLACK,
        _ => fallback,
    }
}

pub fn render_page_scene_rgba(
    page: &PageScene,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(RasterImage, PageRasterStats), RasterError> {
    budget.validate()?;
    if cfg.dpi == 0 || cfg.dpi > 2400 {
        return Err(RasterError::InvalidDpi(cfg.dpi));
    }
    render_page_scene_rgba_exact_dpi(page, cfg.dpi as f32, cfg, budget)
}

pub fn render_page_scene_rgba_exact_dpi(
    page: &PageScene,
    dpi_f32: f32,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(RasterImage, PageRasterStats), RasterError> {
    budget.validate()?;
    if !dpi_f32.is_finite() || !(1.0..=2400.0).contains(&dpi_f32) {
        return Err(RasterError::InvalidDpi(dpi_f32.round().max(0.0) as u32));
    }
    let scale_q26 = dpi_f32 / (72.0 * 64.0);
    let w_px = (((page.width.0 as f32) * scale_q26).round() as u32).max(1);
    let h_px = (((page.height.0 as f32) * scale_q26).round() as u32).max(1);

    let bg = page
        .canvas_background_hex
        .as_deref()
        .and_then(ColorRgba8::from_hex)
        .unwrap_or(cfg.paper_background);

    let mut canvas = RasterCanvas::new_rgba_exact_dpi(w_px, h_px, dpi_f32, bg, budget)?;
    render_page_into_canvas(&mut canvas, page, cfg, budget)?;

    let total_tiles = (w_px.div_ceil(TILE_SIZE_PX) * h_px.div_ceil(TILE_SIZE_PX)) as usize;
    let stats = PageRasterStats {
        page_index: page.page_number.saturating_sub(1),
        width_px: w_px,
        height_px: h_px,
        dpi: canvas.dpi,
        draw_calls: canvas.draw_calls,
        subpixel_aa_pixels: canvas.subpixel_aa_pixels,
        dirty_tiles_rendered: total_tiles,
        total_tiles,
    };
    let img = canvas.into_raster_image()?;
    Ok((img, stats))
}

#[derive(Debug, Clone)]
pub struct IncrementalPageFramebuffer {
    pub canvas: RasterCanvas,
    pub tile_mask: TileDirtyBitmask64,
    pub base_background: ColorRgba8,
}

impl IncrementalPageFramebuffer {
    pub fn new_for_page(
        page: &PageScene,
        cfg: &RasterConfig,
        budget: &SecurityBudget,
    ) -> Result<(Self, PageRasterStats), RasterError> {
        budget.validate()?;
        let scale_q26 = (cfg.dpi as f32) / (72.0 * 64.0);
        let w_px = (((page.width.0 as f32) * scale_q26).round() as u32).max(1);
        let h_px = (((page.height.0 as f32) * scale_q26).round() as u32).max(1);
        let bg = page
            .canvas_background_hex
            .as_deref()
            .and_then(ColorRgba8::from_hex)
            .unwrap_or(cfg.paper_background);
        let mut canvas = RasterCanvas::new_rgba(w_px, h_px, cfg.dpi, bg, budget)?;
        render_page_into_canvas(&mut canvas, page, cfg, budget)?;
        let mut tile_mask = TileDirtyBitmask64::new_clean(w_px, h_px);
        tile_mask.tile_digests = compute_page_tile_digests(page, &tile_mask, cfg.dpi);
        let total = tile_mask.total_tiles();
        let stats = PageRasterStats {
            page_index: page.page_number.saturating_sub(1),
            width_px: w_px,
            height_px: h_px,
            dpi: cfg.dpi,
            draw_calls: canvas.draw_calls,
            subpixel_aa_pixels: canvas.subpixel_aa_pixels,
            dirty_tiles_rendered: total,
            total_tiles: total,
        };
        Ok((
            Self {
                canvas,
                tile_mask,
                base_background: bg,
            },
            stats,
        ))
    }

    pub fn update_page_incremental(
        &mut self,
        page: &PageScene,
        cfg: &RasterConfig,
        budget: &SecurityBudget,
    ) -> Result<PageRasterStats, RasterError> {
        budget.validate()?;
        let next_digests = compute_page_tile_digests(page, &self.tile_mask, cfg.dpi);
        let changed = self
            .tile_mask
            .update_digests_and_mark_changed(&next_digests);
        self.canvas.draw_calls = 0;
        self.canvas.subpixel_aa_pixels = 0;

        if changed > 0 {
            let dirty_rects = self.tile_mask.collect_dirty_tile_rects_tzcnt();
            let bg = page
                .canvas_background_hex
                .as_deref()
                .and_then(ColorRgba8::from_hex)
                .unwrap_or(self.base_background);
            let spatial_buckets = build_spatial_page_tile_buckets(page, &self.tile_mask, cfg.dpi);
            let mut shared_media_cache: BTreeMap<String, RasterImage> = BTreeMap::new();
            for (tile_idx, rect) in &dirty_rects {
                self.canvas.set_scissor(*rect);
                self.canvas.clear_scissor_region(bg);
                render_page_tile_bucket_into_canvas(
                    &mut self.canvas,
                    page,
                    &spatial_buckets,
                    *tile_idx,
                    &mut shared_media_cache,
                    cfg,
                    budget,
                )?;
            }
            self.canvas.reset_scissor();
        }
        self.tile_mask.clear_dirty();

        Ok(PageRasterStats {
            page_index: page.page_number.saturating_sub(1),
            width_px: self.canvas.width,
            height_px: self.canvas.height,
            dpi: self.canvas.dpi,
            draw_calls: self.canvas.draw_calls,
            subpixel_aa_pixels: self.canvas.subpixel_aa_pixels,
            dirty_tiles_rendered: changed,
            total_tiles: self.tile_mask.total_tiles(),
        })
    }

    pub fn snapshot_image(&self) -> Result<RasterImage, RasterError> {
        self.canvas.clone().into_raster_image()
    }
}

pub fn compute_page_tile_digests(
    page: &PageScene,
    grid: &TileDirtyBitmask64,
    dpi: u32,
) -> Vec<u64> {
    let total = grid.total_tiles();
    let mut digests = vec![0xCBF2_9CE4_8422_2325u64; total];
    let q26_to_px = (dpi.max(1) as f32) / (72.0 * 64.0);

    let mix_u64 = |slot: &mut u64, val: u64| {
        for &b in &val.to_le_bytes() {
            *slot ^= b as u64;
            *slot = slot.wrapping_mul(0x0100_0000_01B3);
        }
    };
    let mix_str = |slot: &mut u64, s: &str| {
        for &b in s.as_bytes() {
            *slot ^= b as u64;
            *slot = slot.wrapping_mul(0x0100_0000_01B3);
        }
    };

    let touch_box =
        |digests: &mut [u64], x0_px: f32, y0_px: f32, x1_px: f32, y1_px: f32, h: u64| {
            let bx0 = (x0_px.floor() as i32 - 3).max(0) as u32;
            let by0 = (y0_px.floor() as i32 - 3).max(0) as u32;
            let bx1 = (x1_px.ceil() as i32 + 3).clamp(0, grid.canvas_width as i32) as u32;
            let by1 = (y1_px.ceil() as i32 + 3).clamp(0, grid.canvas_height as i32) as u32;
            if bx1 <= bx0 || by1 <= by0 {
                return;
            }
            let tx0 = (bx0 / TILE_SIZE_PX).min(grid.tiles_x.saturating_sub(1));
            let ty0 = (by0 / TILE_SIZE_PX).min(grid.tiles_y.saturating_sub(1));
            let tx1 = (bx1.saturating_sub(1) / TILE_SIZE_PX).min(grid.tiles_x.saturating_sub(1));
            let ty1 = (by1.saturating_sub(1) / TILE_SIZE_PX).min(grid.tiles_y.saturating_sub(1));
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    let idx = (ty as usize) * (grid.tiles_x as usize) + (tx as usize);
                    mix_u64(&mut digests[idx], h);
                }
            }
        };

    for ln in &page.lines {
        let mut h = 0x9E37_79B9_7F4A_7C15u64;
        mix_str(&mut h, &ln.text);
        mix_u64(&mut h, (ln.x.0 as u64) | ((ln.y.0 as u64) << 32));
        mix_u64(&mut h, ln.font_size.0 as u64);
        mix_str(&mut h, &ln.color_hex);
        let x0 = (ln.x.0 as f32) * q26_to_px - 20.0;
        let y0 = (ln.y.0 as f32) * q26_to_px - 4.0;
        let x1 = ((ln.x.0 + ln.width.0.max(ln.target_width.0)) as f32) * q26_to_px + 8.0;
        let y1 = ((ln.y.0 + ln.height.0) as f32) * q26_to_px + 6.0;
        touch_box(&mut digests, x0, y0, x1, y1, h);
    }

    for (p_idx, prim) in page.primitives.iter().enumerate() {
        let mut h = 0x517C_C1B7_2722_0A95u64 ^ (p_idx as u64);
        match prim {
            PagePrimitive::CalloutBox {
                x,
                y,
                width,
                height,
            } => {
                mix_u64(&mut h, 1);
                touch_box(
                    &mut digests,
                    (x.0 as f32) * q26_to_px,
                    (y.0 as f32) * q26_to_px,
                    ((x.0 + width.0) as f32) * q26_to_px,
                    ((y.0 + height.0) as f32) * q26_to_px,
                    h,
                );
            }
            PagePrimitive::FloatingShapeBox {
                shape_id,
                x,
                y,
                width,
                height,
                lines,
                ..
            } => {
                mix_u64(&mut h, shape_id.0);
                for l in lines {
                    mix_str(&mut h, &l.text);
                }
                touch_box(
                    &mut digests,
                    (x.0 as f32) * q26_to_px - 16.0,
                    (y.0 as f32) * q26_to_px - 16.0,
                    ((x.0 + width.0) as f32) * q26_to_px + 16.0,
                    ((y.0 + height.0) as f32) * q26_to_px + 16.0,
                    h,
                );
            }
            PagePrimitive::VectorChartBox {
                x,
                y,
                width,
                height,
                digest_fnv64,
                ..
            } => {
                mix_u64(&mut h, *digest_fnv64);
                touch_box(
                    &mut digests,
                    (x.0 as f32) * q26_to_px,
                    (y.0 as f32) * q26_to_px,
                    ((x.0 + width.0) as f32) * q26_to_px,
                    ((y.0 + height.0) as f32) * q26_to_px,
                    h,
                );
            }
            PagePrimitive::EquationBox {
                equation_id,
                x,
                y,
                width,
                ascent,
                descent,
                svg_group_pt,
                ..
            } => {
                mix_u64(&mut h, equation_id.0);
                mix_str(&mut h, svg_group_pt);
                touch_box(
                    &mut digests,
                    (x.0 as f32) * q26_to_px,
                    (y.0 as f32) * q26_to_px,
                    ((x.0 + width.0) as f32) * q26_to_px,
                    ((y.0 + ascent.0 + descent.0) as f32) * q26_to_px,
                    h,
                );
            }
            _ => {
                mix_u64(&mut h, 99);
                touch_box(
                    &mut digests,
                    0.0,
                    0.0,
                    grid.canvas_width as f32,
                    grid.canvas_height as f32,
                    h,
                );
            }
        }
    }

    digests
}

pub fn render_scene_pages_png_parallel(
    scene: &SceneGraph,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<Vec<(Vec<u8>, PageRasterStats)>, RasterError> {
    budget.validate()?;
    if scene.pages.is_empty() {
        return Ok(Vec::new());
    }
    let page_count = scene.pages.len();
    let workers = cfg.parallel_workers.clamp(1, 16).min(page_count);
    if workers <= 1 {
        let mut out = Vec::with_capacity(page_count);
        for p in &scene.pages {
            let (img, stats) = render_page_scene_rgba(p, cfg, budget)?;
            let png = img.to_png_bytes()?;
            out.push((png, stats));
        }
        return Ok(out);
    }

    #[cfg(target_arch = "wasm32")]
    {
        let mut out = Vec::with_capacity(page_count);
        for p in &scene.pages {
            let (img, stats) = render_page_scene_rgba(p, cfg, budget)?;
            let png = img.to_png_bytes()?;
            out.push((png, stats));
        }
        return Ok(out);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let chunk_size = page_count.div_ceil(workers);
        let mut results: Vec<ParallelPageBatchResult> = Vec::with_capacity(workers);

        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for chunk in scene.pages.chunks(chunk_size) {
                let local_cfg = *cfg;
                let local_budget = *budget;
                handles.push(scope.spawn(move || {
                    let mut batch = Vec::with_capacity(chunk.len());
                    for page in chunk {
                        let (img, stats) = render_page_scene_rgba(page, &local_cfg, &local_budget)?;
                        let png = img.to_png_bytes()?;
                        batch.push((png, stats));
                    }
                    Ok(batch)
                }));
            }
            for h in handles {
                match h.join() {
                    Ok(res) => results.push(res),
                    Err(_) => results.push(Err(RasterError::InvalidDpi(cfg.dpi))),
                }
            }
        });

        let mut flat = Vec::with_capacity(page_count);
        for r in results {
            flat.extend(r?);
        }
        Ok(flat)
    }
}

pub(super) struct SpatialPageTileBuckets {
    pub(super) line_buckets: Vec<Vec<usize>>,
    pub(super) under_prim_buckets: Vec<Vec<usize>>,
    pub(super) over_prim_buckets: Vec<Vec<usize>>,
}

pub(super) fn build_spatial_page_tile_buckets(
    page: &PageScene,
    grid: &TileDirtyBitmask64,
    dpi: u32,
) -> SpatialPageTileBuckets {
    let total = grid.total_tiles();
    let mut line_buckets = vec![Vec::new(); total];
    let mut under_prim_buckets = vec![Vec::new(); total];
    let mut over_prim_buckets = vec![Vec::new(); total];
    if total == 0 {
        return SpatialPageTileBuckets {
            line_buckets,
            under_prim_buckets,
            over_prim_buckets,
        };
    }
    let q26_to_px = (dpi.max(1) as f32) / (72.0 * 64.0);
    let insert_box =
        |buckets: &mut [Vec<usize>], item_idx: usize, x0: f32, y0: f32, x1: f32, y1: f32| {
            let bx0 = (x0.floor() as i32 - 8).max(0) as u32;
            let by0 = (y0.floor() as i32 - 8).max(0) as u32;
            let bx1 = (x1.ceil() as i32 + 8).clamp(0, grid.canvas_width as i32) as u32;
            let by1 = (y1.ceil() as i32 + 8).clamp(0, grid.canvas_height as i32) as u32;
            if bx1 <= bx0 || by1 <= by0 {
                return;
            }
            let tx0 = (bx0 / TILE_SIZE_PX).min(grid.tiles_x.saturating_sub(1));
            let ty0 = (by0 / TILE_SIZE_PX).min(grid.tiles_y.saturating_sub(1));
            let tx1 = (bx1.saturating_sub(1) / TILE_SIZE_PX).min(grid.tiles_x.saturating_sub(1));
            let ty1 = (by1.saturating_sub(1) / TILE_SIZE_PX).min(grid.tiles_y.saturating_sub(1));
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    let idx = (ty as usize) * (grid.tiles_x as usize) + (tx as usize);
                    buckets[idx].push(item_idx);
                }
            }
        };

    for (li, ln) in page.lines.iter().enumerate() {
        let x0 = (ln.x.0 as f32) * q26_to_px - 24.0;
        let y0 = (ln.y.0 as f32) * q26_to_px - 8.0;
        let x1 = ((ln.x.0 + ln.width.0.max(ln.target_width.0)) as f32) * q26_to_px + 12.0;
        let y1 = ((ln.y.0 + ln.height.0) as f32) * q26_to_px + 10.0;
        insert_box(&mut line_buckets, li, x0, y0, x1, y1);
    }

    for (pi, prim) in page.primitives.iter().enumerate() {
        match prim {
            PagePrimitive::FloatingShapeBox {
                x,
                y,
                width,
                height,
                ..
            } => {
                insert_box(
                    &mut over_prim_buckets,
                    pi,
                    (x.0 as f32) * q26_to_px - 20.0,
                    (y.0 as f32) * q26_to_px - 20.0,
                    ((x.0 + width.0) as f32) * q26_to_px + 20.0,
                    ((y.0 + height.0) as f32) * q26_to_px + 20.0,
                );
            }
            PagePrimitive::LinkedTextFrameBox(lf) => {
                insert_box(
                    &mut over_prim_buckets,
                    pi,
                    (lf.x.0 as f32) * q26_to_px - 16.0,
                    (lf.y.0 as f32) * q26_to_px - 16.0,
                    ((lf.x.0 + lf.width.0) as f32) * q26_to_px + 16.0,
                    ((lf.y.0 + lf.height.0) as f32) * q26_to_px + 16.0,
                );
            }
            PagePrimitive::CalloutBox {
                x,
                y,
                width,
                height,
            }
            | PagePrimitive::ImageBox {
                x,
                y,
                width,
                height,
                ..
            }
            | PagePrimitive::VectorChartBox {
                x,
                y,
                width,
                height,
                ..
            } => {
                insert_box(
                    &mut under_prim_buckets,
                    pi,
                    (x.0 as f32) * q26_to_px - 4.0,
                    (y.0 as f32) * q26_to_px - 4.0,
                    ((x.0 + width.0) as f32) * q26_to_px + 4.0,
                    ((y.0 + height.0) as f32) * q26_to_px + 4.0,
                );
            }
            PagePrimitive::EquationBox {
                x,
                y,
                width,
                ascent,
                descent,
                ..
            } => {
                insert_box(
                    &mut under_prim_buckets,
                    pi,
                    (x.0 as f32) * q26_to_px - 4.0,
                    (y.0 as f32) * q26_to_px - 4.0,
                    ((x.0 + width.0) as f32) * q26_to_px + 4.0,
                    ((y.0 + ascent.0 + descent.0) as f32) * q26_to_px + 4.0,
                );
            }
            _ => {
                insert_box(
                    &mut under_prim_buckets,
                    pi,
                    0.0,
                    0.0,
                    grid.canvas_width as f32,
                    grid.canvas_height as f32,
                );
            }
        }
    }

    SpatialPageTileBuckets {
        line_buckets,
        under_prim_buckets,
        over_prim_buckets,
    }
}
