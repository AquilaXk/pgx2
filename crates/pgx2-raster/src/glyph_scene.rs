#![forbid(unsafe_code)]

use crate::paint_blend::{BlendMode, PaintShader, RasterCanvas, StrokeStylePx};
use crate::subpixel_edge::{
    IntRectPx, RasterError, RasterPath2D, TileDirtyBitmask64, TILE_SIZE_PX,
};
use pgx2_contracts::{Affine2DQ26, PointQ26, Q26Pt, SecurityBudget};
use pgx2_drawable::{
    solve_connector_route, ArrowheadKind, BezierPath, ColorRgba8, DashPattern, DrawableContent,
    DrawableFill, DrawableNode, DrawableStroke, DropShadowSpec, FillRule, GradientStop,
    ImageFillTechnique, LineCap, LineJoin, RectF32,
};
use pgx2_font::{FontFace, FontRegistry, SfntTag};
use pgx2_image::{decode_base64, decode_png, RasterImage};
use pgx2_layout::{InlineSegment, PagePrimitive, PageScene, PositionedLine, SceneGraph};
use pgx2_model::{CellAlign, MasterBorderOrnament, TextAlignment, TocLeaderKind};
use pgx2_shaping::{layout_vertical_paragraph, VerticalLayoutParams};
use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

type SbixPngCacheMap = BTreeMap<(u64, u16, u16), RasterImage>;
type ParallelPageBatchResult = Result<Vec<(Vec<u8>, PageRasterStats)>, RasterError>;

static SBIX_PNG_CACHE: OnceLock<RwLock<SbixPngCacheMap>> = OnceLock::new();

fn decode_sbix_png_cached(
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
fn parse_css_color(s: &str, fallback: ColorRgba8) -> ColorRgba8 {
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
    if cfg.dpi == 0 || cfg.dpi > 2400 {
        return Err(RasterError::InvalidDpi(cfg.dpi));
    }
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

    let total_tiles = (w_px.div_ceil(TILE_SIZE_PX) * h_px.div_ceil(TILE_SIZE_PX)) as usize;
    let stats = PageRasterStats {
        page_index: page.page_number.saturating_sub(1),
        width_px: w_px,
        height_px: h_px,
        dpi: cfg.dpi,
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

struct SpatialPageTileBuckets {
    line_buckets: Vec<Vec<usize>>,
    under_prim_buckets: Vec<Vec<usize>>,
    over_prim_buckets: Vec<Vec<usize>>,
}

fn build_spatial_page_tile_buckets(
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

pub fn render_page_into_canvas(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let mut media_cache: BTreeMap<String, RasterImage> = BTreeMap::new();
    render_page_filtered_into_canvas(
        canvas,
        page,
        None,
        None,
        None,
        &mut media_cache,
        cfg,
        budget,
    )
}

fn render_page_tile_bucket_into_canvas(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    buckets: &SpatialPageTileBuckets,
    tile_idx: usize,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let under = buckets
        .under_prim_buckets
        .get(tile_idx)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let lines = buckets
        .line_buckets
        .get(tile_idx)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let over = buckets
        .over_prim_buckets
        .get(tile_idx)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    render_page_filtered_into_canvas(
        canvas,
        page,
        Some(under),
        Some(lines),
        Some(over),
        media_cache,
        cfg,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_page_filtered_into_canvas(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    under_indices: Option<&[usize]>,
    line_indices: Option<&[usize]>,
    over_indices: Option<&[usize]>,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let q26_px = canvas.q26_to_px();
    let pt_px = canvas.pt_to_px();
    let pw_px = canvas.width as f32;
    let ph_px = canvas.height as f32;
    let left_px = (page.left_margin.0 as f32) * q26_px;
    let right_px = pw_px - (page.right_margin.0 as f32) * q26_px;

    if let Some(mi) = &page.master_info {
        if let (Some(top_h), Some(bot_h)) =
            (&mi.backdrop.fill_top_hex, &mi.backdrop.fill_bottom_hex)
        {
            let c0 = parse_css_color(top_h, cfg.paper_background);
            let c1 = parse_css_color(bot_h, cfg.paper_background);
            if c0 != c1 {
                let page_rect = RectF32::from_xywh(0.0, 0.0, pw_px, ph_px);
                let stops = [GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)];
                let shader = PaintShader::linear_in_rect(page_rect, 90.0, &stops, 1.0);
                let bg_path = RasterPath2D::rect_px(0.0, 0.0, pw_px, ph_px);
                canvas.fill_path(
                    &bg_path,
                    FillRule::NonZero,
                    &shader,
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }

        if !mi.backdrop.is_empty() {
            render_master_ornaments(canvas, page, &mi.backdrop, budget)?;
        }

        if let Some(hb) = &mi.header_band {
            for hl in &hb.lines {
                render_positioned_line(canvas, page, hl, cfg, budget)?;
            }
            if let Some(ry) = hb.rule_y {
                let y = (ry.0 as f32) * q26_px;
                let sw = ((hb.rule_thickness.0 as f32) * q26_px).max(0.8);
                let col = parse_css_color(&hb.rule_color_hex, ColorRgba8::rgb(203, 213, 225));
                draw_line_px(canvas, left_px, y, right_px, y, sw, col, budget)?;
            }
        }
    } else if !page.header_resolved.is_empty() {
        let hy = (page.header_y.0 as f32) * q26_px;
        render_plain_text_run(
            canvas,
            page,
            &page.header_resolved,
            left_px,
            hy,
            9.0 * pt_px,
            false,
            false,
            ColorRgba8::rgb(101, 109, 118),
            cfg.force_procedural_glyphs,
            budget,
        )?;
        draw_line_px(
            canvas,
            left_px,
            hy + 6.0 * pt_px,
            right_px,
            hy + 6.0 * pt_px,
            1.0,
            ColorRgba8::rgb(216, 222, 228),
            budget,
        )?;
    }

    let all_prims: Vec<usize>;
    let under_list: &[usize] = match under_indices {
        Some(s) => s,
        None => {
            all_prims = (0..page.primitives.len()).collect();
            &all_prims
        }
    };
    for &p_i in under_list {
        let prim = &page.primitives[p_i];
        match prim {
            PagePrimitive::CalloutBox {
                x,
                y,
                width,
                height,
            } => {
                let bx = (x.0 as f32) * q26_px;
                let by = (y.0 as f32) * q26_px;
                let bw = (width.0 as f32) * q26_px;
                let bh = (height.0 as f32) * q26_px;
                let box_p = RasterPath2D::rounded_rect_px(bx, by, bw, bh, 4.0 * pt_px);
                canvas.fill_path(
                    &box_p,
                    FillRule::NonZero,
                    &PaintShader::Solid(ColorRgba8::rgb(244, 247, 251)),
                    BlendMode::SrcOver,
                    budget,
                )?;
                canvas.stroke_path(
                    &box_p,
                    &StrokeStylePx::solid(1.0 * pt_px),
                    &PaintShader::Solid(ColorRgba8::rgb(216, 226, 239)),
                    BlendMode::SrcOver,
                    budget,
                )?;
                let bar = RasterPath2D::rounded_rect_px(bx, by, (4.0 * pt_px).max(3.0), bh, 2.0);
                canvas.fill_path(
                    &bar,
                    FillRule::NonZero,
                    &PaintShader::Solid(ColorRgba8::rgb(30, 58, 95)),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            PagePrimitive::ColumnRule { x, y_top, y_bottom } => {
                let rx = (x.0 as f32) * q26_px;
                let ry1 = (y_top.0 as f32) * q26_px;
                let ry2 = (y_bottom.0 as f32) * q26_px;
                if ry2 > ry1 {
                    draw_line_px(
                        canvas,
                        rx,
                        ry1,
                        rx,
                        ry2,
                        1.0 * pt_px,
                        ColorRgba8::rgb(203, 213, 225),
                        budget,
                    )?;
                }
            }
            PagePrimitive::TableSlice {
                x,
                y,
                col_widths,
                rows,
            } => {
                let tx = (x.0 as f32) * q26_px;
                let mut cur_ry = (y.0 as f32) * q26_px;
                let col_px: Vec<f32> = col_widths.iter().map(|w| (w.0 as f32) * q26_px).collect();
                let fsz = 10.0 * pt_px;

                for r in rows {
                    let rh = (r.height.0 as f32) * q26_px;
                    let mut cur_cx = tx;
                    for (ci, cell) in r.cells.iter().enumerate() {
                        let cw = col_px.get(ci).copied().unwrap_or(96.0);
                        let bg_c = if cell.is_header {
                            ColorRgba8::rgb(235, 238, 242)
                        } else if cell.shaded {
                            ColorRgba8::rgb(248, 249, 251)
                        } else {
                            ColorRgba8::WHITE
                        };
                        let cell_rect = RasterPath2D::rect_px(cur_cx, cur_ry, cw, rh);
                        canvas.fill_path(
                            &cell_rect,
                            FillRule::NonZero,
                            &PaintShader::Solid(bg_c),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                        canvas.stroke_path(
                            &cell_rect,
                            &StrokeStylePx::solid(0.75 * pt_px),
                            &PaintShader::Solid(ColorRgba8::rgb(203, 213, 225)),
                            BlendMode::SrcOver,
                            budget,
                        )?;

                        if !cell.display.is_empty() {
                            let fg = ColorRgba8::rgb(0, 0, 0);
                            let bold = cell.bold || cell.is_header;
                            let pad = 6.0 * pt_px;
                            let max_w = (cw - 2.0 * pad).max(8.0);
                            let cell_lines = wrap_cell_text_px(&cell.display, fsz, max_w);
                            let line_step = (fsz * 1.15).max(8.0);
                            let max_visible = ((rh - 4.0) / line_step).floor().max(1.0) as usize;
                            let vis_count = cell_lines.len().min(max_visible);
                            let block_h = (vis_count as f32) * line_step;
                            let first_base = cur_ry + 0.5 * (rh - block_h) + 0.82 * fsz;
                            for (li, ctext) in cell_lines.iter().take(vis_count).enumerate() {
                                let est_w = estimate_text_width_px(ctext, fsz);
                                let tx_pos = match cell.align {
                                    CellAlign::Right => {
                                        (cur_cx + cw - pad - est_w).max(cur_cx + 3.0)
                                    }
                                    CellAlign::Center => {
                                        (cur_cx + 0.5 * (cw - est_w)).max(cur_cx + 3.0)
                                    }
                                    CellAlign::Auto => cur_cx + pad,
                                };
                                render_plain_text_run(
                                    canvas,
                                    page,
                                    ctext,
                                    tx_pos,
                                    first_base + (li as f32) * line_step,
                                    fsz,
                                    bold,
                                    false,
                                    fg,
                                    cfg.force_procedural_glyphs,
                                    budget,
                                )?;
                            }
                        }
                        cur_cx += cw;
                    }
                    cur_ry += rh;
                }
            }
            PagePrimitive::ImageBox {
                x,
                y,
                width,
                height,
                label,
                data_uri,
            } => {
                let ix = (x.0 as f32) * q26_px;
                let iy = (y.0 as f32) * q26_px;
                let iw = ((width.0 as f32) * q26_px).max(2.0);
                let ih = ((height.0 as f32) * q26_px).max(2.0);
                let dst = RectF32::from_xywh(ix, iy, iw, ih);
                let decoded_opt = resolve_inline_or_raw_image(
                    label,
                    data_uri.as_deref(),
                    &page.raw_media_assets,
                    media_cache,
                    budget,
                );
                if let Some(img) = decoded_opt {
                    canvas.blit_rgba_image(
                        img,
                        dst,
                        None,
                        ImageFillTechnique::ScaleToFit,
                        1.0,
                        None,
                    );
                } else {
                    let p = RasterPath2D::rounded_rect_px(ix, iy, iw, ih, 4.0 * pt_px);
                    canvas.fill_path(
                        &p,
                        FillRule::NonZero,
                        &PaintShader::Solid(ColorRgba8::rgb(238, 242, 247)),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                    canvas.stroke_path(
                        &p,
                        &StrokeStylePx::solid(1.0 * pt_px),
                        &PaintShader::Solid(ColorRgba8::rgb(148, 163, 184)),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                }
            }
            PagePrimitive::FootnoteSeparator { x, y, width } => {
                let sx = (x.0 as f32) * q26_px;
                let sy = (y.0 as f32) * q26_px;
                let sw = (width.0 as f32) * q26_px;
                draw_line_px(
                    canvas,
                    sx,
                    sy,
                    sx + sw,
                    sy,
                    0.75 * pt_px,
                    ColorRgba8::rgb(130, 130, 130),
                    budget,
                )?;
            }
            PagePrimitive::HorizontalRule {
                x,
                y,
                width,
                thickness,
                color_hex,
            } => {
                let sx = (x.0 as f32) * q26_px;
                let sy = (y.0 as f32) * q26_px;
                let sw = (width.0 as f32) * q26_px;
                let st = ((thickness.0 as f32) * q26_px).max(0.75);
                let col = parse_css_color(color_hex, ColorRgba8::rgb(110, 110, 110));
                draw_line_px(canvas, sx, sy, sx + sw, sy, st, col, budget)?;
            }
            PagePrimitive::VerticalTextFlow {
                text,
                font_size,
                top_margin,
                bottom_margin,
                mode,
            } => {
                if let Some(face) = &page.shaping_face {
                    let q_size = Q26Pt(font_size.0);
                    let col_w = Q26Pt((q_size.0 * 15) / 10);
                    let col_gap = Q26Pt((q_size.0 * 7) / 10);
                    let start_x = if *mode == pgx2_shaping::WritingMode::VerticalRl {
                        Q26Pt(page.width.0 - page.right_margin.0 - (col_w.0 / 2))
                    } else {
                        Q26Pt(page.left_margin.0 + (col_w.0 / 2))
                    };
                    let max_h =
                        Q26Pt((page.height.0 - top_margin.0 - bottom_margin.0).max(q_size.0 * 4));
                    let vres = layout_vertical_paragraph(
                        text,
                        0,
                        face,
                        None,
                        &VerticalLayoutParams {
                            mode: *mode,
                            font_size: q_size,
                            start_x,
                            top_y: Q26Pt(top_margin.0),
                            max_column_height: max_h,
                            column_width: col_w,
                            column_gap: col_gap,
                            enable_tate_chu_yoko_2digit: true,
                        },
                    );
                    let shader = PaintShader::Solid(ColorRgba8::rgb(31, 35, 40));
                    for col in &vres.columns {
                        for vg in &col.glyphs {
                            let half_adv = face.glyph_advance_q26(vg.glyph_id, q_size).0 / 2;
                            if let Ok(outline) = face.extract_scaled_outline(
                                vg.glyph_id,
                                q_size,
                                PointQ26::new(Q26Pt(vg.center_x.0 - half_adv), vg.baseline_y),
                                false,
                            ) {
                                let gp =
                                    RasterPath2D::from_glyph_outline_px(&outline, q26_px, 0.0, 0.0);
                                canvas.fill_path(
                                    &gp,
                                    FillRule::NonZero,
                                    &shader,
                                    BlendMode::SrcOver,
                                    budget,
                                )?;
                            }
                        }
                    }
                }
            }
            PagePrimitive::TocBlockSlice(toc_slice) => {
                if let Some(hl) = &toc_slice.heading_line {
                    render_positioned_line(canvas, page, hl, cfg, budget)?;
                }
                for ent in &toc_slice.entries {
                    render_positioned_line(canvas, page, &ent.title_line, cfg, budget)?;
                    render_toc_leader(
                        canvas,
                        ent.leader_kind,
                        (ent.leader_x0.0 as f32) * q26_px,
                        (ent.leader_x1.0 as f32) * q26_px,
                        (ent.leader_baseline_y.0 as f32) * q26_px,
                        (ent.leader_font_size.0 as f32) * q26_px,
                        parse_css_color(&ent.leader_color_hex, ColorRgba8::rgb(148, 163, 184)),
                        budget,
                    )?;
                    if let Some(nl) = &ent.number_line {
                        render_positioned_line(canvas, page, nl, cfg, budget)?;
                    }
                }
            }
            PagePrimitive::VectorChartBox {
                x, y, svg_group_pt, ..
            }
            | PagePrimitive::EquationBox {
                x, y, svg_group_pt, ..
            } => {
                let ox_px = (x.0 as f32) * q26_px;
                let oy_px = (y.0 as f32) * q26_px;
                rasterize_svg_group_fragment(
                    canvas,
                    page,
                    svg_group_pt,
                    ox_px,
                    oy_px,
                    pt_px,
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
            }
            PagePrimitive::FloatingShapeBox { .. } | PagePrimitive::LinkedTextFrameBox(_) => {}
        }
    }

    match line_indices {
        Some(l_idxs) => {
            for &li in l_idxs {
                render_positioned_line(canvas, page, &page.lines[li], cfg, budget)?;
            }
        }
        None => {
            for line in &page.lines {
                render_positioned_line(canvas, page, line, cfg, budget)?;
            }
        }
    }

    let all_over: Vec<usize>;
    let over_list: &[usize] = match over_indices {
        Some(s) => s,
        None => {
            all_over = (0..page.primitives.len()).collect();
            &all_over
        }
    };
    for &o_i in over_list {
        let prim = &page.primitives[o_i];
        match prim {
            PagePrimitive::FloatingShapeBox {
                x,
                y,
                width,
                height,
                corner_radius,
                fill_hex,
                stroke_hex,
                stroke_width,
                has_shadow,
                lines,
                ..
            } => {
                let fx = (x.0 as f32) * q26_px;
                let fy = (y.0 as f32) * q26_px;
                let fw = ((width.0 as f32) * q26_px).max(4.0);
                let fh = ((height.0 as f32) * q26_px).max(4.0);
                let rx = ((corner_radius.0 as f32) * q26_px).max(0.0);
                let shape_path = RasterPath2D::rounded_rect_px(fx, fy, fw, fh, rx);

                if *has_shadow {
                    let sh = DropShadowSpec {
                        color: ColorRgba8::rgba(15, 23, 42, 72),
                        angle_deg: 280.0,
                        offset_pt: 3.0,
                        blur_radius_pt: 5.0,
                        opacity: 0.20,
                    };
                    canvas.draw_drop_shadow(&shape_path, FillRule::NonZero, &sh, budget)?;
                }
                if let Some(fh_str) = fill_hex {
                    let c = parse_css_color(fh_str, ColorRgba8::TRANSPARENT);
                    if c.a > 0 {
                        canvas.fill_path(
                            &shape_path,
                            FillRule::NonZero,
                            &PaintShader::Solid(c),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                    }
                }
                if let Some(sh_str) = stroke_hex {
                    let sc = parse_css_color(sh_str, ColorRgba8::TRANSPARENT);
                    let sw = ((stroke_width.0 as f32) * q26_px).max(1.0);
                    if sc.a > 0 && sw > 0.0 {
                        canvas.stroke_path(
                            &shape_path,
                            &StrokeStylePx::solid(sw),
                            &PaintShader::Solid(sc),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                    }
                }
                for fline in lines {
                    render_positioned_line(canvas, page, fline, cfg, budget)?;
                }
            }
            PagePrimitive::LinkedTextFrameBox(lf) => {
                let fx = (lf.x.0 as f32) * q26_px;
                let fy = (lf.y.0 as f32) * q26_px;
                let fw = ((lf.width.0 as f32) * q26_px).max(4.0);
                let fh = ((lf.height.0 as f32) * q26_px).max(4.0);
                let rx = ((lf.corner_radius.0 as f32) * q26_px).max(0.0);
                let fpath = RasterPath2D::rounded_rect_px(fx, fy, fw, fh, rx);

                if let Some(fh_str) = &lf.fill_hex {
                    let c = parse_css_color(fh_str, ColorRgba8::TRANSPARENT);
                    if c.a > 0 {
                        canvas.fill_path(
                            &fpath,
                            FillRule::NonZero,
                            &PaintShader::Solid(c),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                    }
                }
                if let Some(sh_str) = &lf.stroke_hex {
                    let sc = parse_css_color(sh_str, ColorRgba8::TRANSPARENT);
                    let sw = ((lf.stroke_width.0 as f32) * q26_px).max(0.85);
                    if sc.a > 0 {
                        canvas.stroke_path(
                            &fpath,
                            &StrokeStylePx::solid(sw),
                            &PaintShader::Solid(sc),
                            BlendMode::SrcOver,
                            budget,
                        )?;
                    }
                }
                for &(cx, cy1, cy2) in &lf.column_rules {
                    let rx_col = (cx.0 as f32) * q26_px;
                    let ry1 = (cy1.0 as f32) * q26_px;
                    let ry2 = (cy2.0 as f32) * q26_px;
                    if ry2 > ry1 {
                        draw_line_px(
                            canvas,
                            rx_col,
                            ry1,
                            rx_col,
                            ry2,
                            1.0 * pt_px,
                            ColorRgba8::rgb(203, 213, 225),
                            budget,
                        )?;
                    }
                }
                for fline in &lf.lines {
                    render_positioned_line(canvas, page, fline, cfg, budget)?;
                }
                let badge_c = parse_css_color(&lf.badge_hex, ColorRgba8::PAGES_BLUE);
                let badge = RasterPath2D::circle_px(fx + 10.0 * pt_px, fy, 5.0 * pt_px);
                canvas.fill_path(
                    &badge,
                    FillRule::NonZero,
                    &PaintShader::Solid(badge_c),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            _ => {}
        }
    }

    if !page.drawable_scene.nodes.is_empty() {
        let p_idx = page.page_number.saturating_sub(1) as u32;
        let frames = page.drawable_scene.page_frame_lookup(p_idx);
        for dnode in page.drawable_scene.page_nodes_sorted(p_idx) {
            render_drawable_node(
                canvas,
                page,
                dnode,
                Affine2DQ26::IDENTITY,
                1.0,
                &frames,
                media_cache,
                cfg,
                budget,
            )?;
        }
    }

    if let Some(mi) = &page.master_info {
        if let Some(fb) = &mi.footer_band {
            if let Some(ry) = fb.rule_y {
                let y = (ry.0 as f32) * q26_px;
                let sw = ((fb.rule_thickness.0 as f32) * q26_px).max(0.8);
                let col = parse_css_color(&fb.rule_color_hex, ColorRgba8::rgb(203, 213, 225));
                draw_line_px(canvas, left_px, y, right_px, y, sw, col, budget)?;
            }
            for fl in &fb.lines {
                render_positioned_line(canvas, page, fl, cfg, budget)?;
            }
        }
    } else if !page.footer_resolved.is_empty() {
        let fy = (page.footer_y.0 as f32) * q26_px;
        draw_line_px(
            canvas,
            left_px,
            fy - 14.0 * pt_px,
            right_px,
            fy - 14.0 * pt_px,
            1.0,
            ColorRgba8::rgb(216, 222, 228),
            budget,
        )?;
        let fsz = 9.0 * pt_px;
        let est = estimate_text_width_px(&page.footer_resolved, fsz);
        render_plain_text_run(
            canvas,
            page,
            &page.footer_resolved,
            (right_px - est).max(left_px),
            fy,
            fsz,
            false,
            false,
            ColorRgba8::rgb(101, 109, 118),
            cfg.force_procedural_glyphs,
            budget,
        )?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_drawable_node(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    node: &DrawableNode,
    parent_xf: Affine2DQ26,
    inherited_opacity: f32,
    frames: &BTreeMap<pgx2_wire::ObjectId, RectF32>,
    media_cache: &mut BTreeMap<String, RasterImage>,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let pt_px = canvas.pt_to_px();
    let world_xf = node.transform.to_world_affine_q26().compose(parent_xf);
    let eff_opacity = (node.style.opacity * inherited_opacity).clamp(0.0, 1.0);
    if eff_opacity <= 1.0e-3 {
        return Ok(());
    }

    match &node.content {
        DrawableContent::Group { children } => {
            for child in children {
                render_drawable_node(
                    canvas,
                    page,
                    child,
                    world_xf,
                    eff_opacity,
                    frames,
                    media_cache,
                    cfg,
                    budget,
                )?;
            }
        }
        DrawableContent::VectorShape {
            path_source,
            text_caption,
        } => {
            let (local_path, fill_rule) = path_source.resolve_local_path(node.transform.frame);
            let world_bezier = local_path.transformed_affine_q26(world_xf);
            let rpath = RasterPath2D::from_bezier_path_px(&world_bezier, pt_px, 0.0, 0.0);
            let bounds_px = rpath.control_bounds_px();

            if let Some(sh) = &node.style.shadow {
                canvas.draw_drop_shadow(&rpath, fill_rule, sh, budget)?;
            }
            if let DrawableFill::ImageFill {
                asset_name,
                technique,
                ..
            } = &node.style.fill
            {
                if let Some(img) = resolve_inline_or_raw_image(
                    asset_name,
                    None,
                    &page.raw_media_assets,
                    media_cache,
                    budget,
                ) {
                    canvas.push_clip_path(&rpath, fill_rule, budget)?;
                    canvas.blit_rgba_image(
                        img,
                        bounds_px,
                        None,
                        *technique,
                        eff_opacity,
                        node.style.reflection,
                    );
                    canvas.pop_clip();
                }
            } else if let Some(shader) =
                PaintShader::from_drawable_fill(&node.style.fill, bounds_px, eff_opacity)
            {
                canvas.fill_path(&rpath, fill_rule, &shader, BlendMode::SrcOver, budget)?;
            }

            if let Some(st) = &node.style.stroke {
                let s_px = StrokeStylePx::from_drawable_stroke(st, pt_px);
                let col = st.color.with_alpha(
                    ((st.color.a as f32) * eff_opacity)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
                canvas.stroke_path(
                    &rpath,
                    &s_px,
                    &PaintShader::Solid(col),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }

            if !text_caption.is_empty() {
                let tbox = path_source
                    .interior_text_box(node.transform.frame, node.style.text_inset_ltrb_pt);
                let center_pt = world_xf.transform_point(tbox.center().to_q26());
                let fsz = 11.0 * pt_px;
                let est = estimate_text_width_px(text_caption, fsz);
                let cx = center_pt.x.to_pt_f32() * pt_px - 0.5 * est;
                let cy = center_pt.y.to_pt_f32() * pt_px + 0.35 * fsz;
                render_plain_text_run(
                    canvas,
                    page,
                    text_caption,
                    cx,
                    cy,
                    fsz,
                    true,
                    false,
                    ColorRgba8::SLATE_900,
                    cfg.force_procedural_glyphs,
                    budget,
                )?;
            }
        }
        DrawableContent::RasterMedia(media) => {
            let world_rect_pt =
                RectF32::from_q26(world_xf.transformed_aabb(node.transform.frame.to_q26()));
            let dst_px = RectF32::from_xywh(
                world_rect_pt.min_x * pt_px,
                world_rect_pt.min_y * pt_px,
                world_rect_pt.width() * pt_px,
                world_rect_pt.height() * pt_px,
            );
            let (clip_path, fill_rule, crop_opt) = if let Some(mask) = &media.mask {
                let (mp, fr) = mask.mask_shape.resolve_local_path(node.transform.frame);
                let wp = mp.transformed_affine_q26(world_xf);
                (
                    RasterPath2D::from_bezier_path_px(&wp, pt_px, 0.0, 0.0),
                    fr,
                    Some(mask.crop_norm_rect),
                )
            } else {
                let wp = BezierPath::rect(node.transform.frame).transformed_affine_q26(world_xf);
                (
                    RasterPath2D::from_bezier_path_px(&wp, pt_px, 0.0, 0.0),
                    FillRule::NonZero,
                    None,
                )
            };

            if let Some(sh) = &node.style.shadow {
                canvas.draw_drop_shadow(&clip_path, fill_rule, sh, budget)?;
            }
            if let Some(img) = resolve_inline_or_raw_image(
                &media.asset_name,
                None,
                &page.raw_media_assets,
                media_cache,
                budget,
            ) {
                canvas.push_clip_path(&clip_path, fill_rule, budget)?;
                canvas.blit_rgba_image(
                    img,
                    dst_px,
                    crop_opt,
                    ImageFillTechnique::ScaleToFill,
                    eff_opacity,
                    node.style.reflection,
                );
                canvas.pop_clip();
            } else {
                canvas.fill_path(
                    &clip_path,
                    fill_rule,
                    &PaintShader::Solid(ColorRgba8::rgb(226, 232, 240)),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }

            if let Some(st) = &node.style.stroke {
                let s_px = StrokeStylePx::from_drawable_stroke(st, pt_px);
                canvas.stroke_path(
                    &clip_path,
                    &s_px,
                    &PaintShader::Solid(st.color),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }
        DrawableContent::ConnectionLine { start, end, curve } => {
            let routed =
                solve_connector_route(*start, *end, *curve, node.style.stroke.as_ref(), frames);
            let st = node
                .style
                .stroke
                .clone()
                .unwrap_or_else(|| DrawableStroke::solid(ColorRgba8::SLATE_600, 1.5));
            let world_line = routed.stroke_path.transformed_affine_q26(parent_xf);
            let rline = RasterPath2D::from_bezier_path_px(&world_line, pt_px, 0.0, 0.0);
            let s_px = StrokeStylePx::from_drawable_stroke(&st, pt_px);
            let shader = PaintShader::Solid(st.color);
            canvas.stroke_path(&rline, &s_px, &shader, BlendMode::SrcOver, budget)?;

            for (arrow_path, filled) in [&routed.start_marker, &routed.end_marker]
                .into_iter()
                .flatten()
            {
                let wa = arrow_path.transformed_affine_q26(parent_xf);
                let ra = RasterPath2D::from_bezier_path_px(&wa, pt_px, 0.0, 0.0);
                if *filled {
                    canvas.fill_path(
                        &ra,
                        FillRule::NonZero,
                        &shader,
                        BlendMode::SrcOver,
                        budget,
                    )?;
                } else {
                    canvas.stroke_path(&ra, &s_px, &shader, BlendMode::SrcOver, budget)?;
                }
            }
            let _ = ArrowheadKind::None;
        }
    }
    Ok(())
}

fn resolve_inline_or_raw_image<'a>(
    asset_name: &str,
    data_uri: Option<&str>,
    raw_assets: &BTreeMap<String, Vec<u8>>,
    cache: &'a mut BTreeMap<String, RasterImage>,
    budget: &SecurityBudget,
) -> Option<&'a RasterImage> {
    let key = if !asset_name.is_empty() {
        asset_name.to_string()
    } else {
        data_uri.unwrap_or("").chars().take(64).collect()
    };
    if !cache.contains_key(&key) {
        let mut decoded: Option<RasterImage> = None;
        if let Some(raw) = raw_assets
            .get(asset_name)
            .or_else(|| raw_assets.get(&format!("Data/{}", asset_name)))
        {
            decoded = pgx2_image::decode_image_or_passthrough_placeholder(raw, budget)
                .ok()
                .map(|(img, _)| img);
        }
        if decoded.is_none() {
            if let Some(uri) = data_uri {
                if let Some(comma) = uri.find(',') {
                    if let Ok(bytes) = decode_base64(&uri[comma + 1..]) {
                        decoded =
                            pgx2_image::decode_image_or_passthrough_placeholder(&bytes, budget)
                                .ok()
                                .map(|(img, _)| img);
                    }
                }
            }
        }
        if let Some(img) = decoded {
            cache.insert(key.clone(), img);
        }
    }
    cache.get(&key)
}

fn render_master_ornaments(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    backdrop: &pgx2_layout::StampedMasterBackdrop,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let q26_px = canvas.q26_to_px();
    let pw = canvas.width as f32;
    let ph = canvas.height as f32;
    let inset = ((backdrop.border_inset.0 as f32) * q26_px).max(4.0);
    let sw = ((backdrop.border_stroke.0 as f32) * q26_px).max(0.8);
    let col = parse_css_color(&backdrop.border_color_hex, ColorRgba8::SLATE_600);

    match backdrop.border_ornament {
        MasterBorderOrnament::None => {}
        MasterBorderOrnament::SingleHairline => {
            let r = RasterPath2D::rect_px(
                inset,
                inset,
                (pw - 2.0 * inset).max(8.0),
                (ph - 2.0 * inset).max(8.0),
            );
            canvas.stroke_path(
                &r,
                &StrokeStylePx::solid(sw),
                &PaintShader::Solid(col),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        MasterBorderOrnament::DoubleFrame => {
            let r1 = RasterPath2D::rect_px(
                inset,
                inset,
                (pw - 2.0 * inset).max(8.0),
                (ph - 2.0 * inset).max(8.0),
            );
            let in2 = inset + 4.0 * canvas.pt_to_px();
            let r2 = RasterPath2D::rect_px(
                in2,
                in2,
                (pw - 2.0 * in2).max(4.0),
                (ph - 2.0 * in2).max(4.0),
            );
            canvas.stroke_path(
                &r1,
                &StrokeStylePx::solid(sw),
                &PaintShader::Solid(col),
                BlendMode::SrcOver,
                budget,
            )?;
            canvas.stroke_path(
                &r2,
                &StrokeStylePx::solid(0.85),
                &PaintShader::Solid(col),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        MasterBorderOrnament::CornerCropMarks => {
            let arm = 12.0 * canvas.pt_to_px();
            let x0 = inset;
            let y0 = inset;
            let x1 = pw - inset;
            let y1 = ph - inset;
            for (cx, cy, dx, dy) in [
                (x0, y0, arm, arm),
                (x1, y0, -arm, arm),
                (x0, y1, arm, -arm),
                (x1, y1, -arm, -arm),
            ] {
                draw_line_px(canvas, cx, cy, cx + dx, cy, 1.0, col, budget)?;
                draw_line_px(canvas, cx, cy, cx, cy + dy, 1.0, col, budget)?;
            }
        }
        MasterBorderOrnament::AcademicHeaderFooterRules => {
            let lx = (page.left_margin.0 as f32) * q26_px;
            let rx = pw - (page.right_margin.0 as f32) * q26_px;
            let hy = (page.header_y.0 as f32) * q26_px + 8.0 * canvas.pt_to_px();
            let fy = (page.footer_y.0 as f32) * q26_px - 14.0 * canvas.pt_to_px();
            draw_line_px(canvas, lx, hy, rx, hy, 1.0, col, budget)?;
            draw_line_px(canvas, lx, fy, rx, fy, 1.0, col, budget)?;
        }
    }

    if let Some(wm) = &backdrop.watermark_text {
        let fsz = (backdrop.watermark_font_size.0 as f32) * q26_px;
        let est = estimate_text_width_px(wm, fsz);
        let mut wc = parse_css_color(
            &backdrop.watermark_color_hex,
            ColorRgba8::rgb(148, 163, 184),
        );
        wc.a = (backdrop.watermark_opacity.clamp(0.02, 1.0) * 255.0).round() as u8;
        render_plain_text_run(
            canvas,
            page,
            wm,
            0.5 * (pw - est),
            0.5 * (ph + 0.6 * fsz),
            fsz,
            true,
            false,
            wc,
            false,
            budget,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_toc_leader(
    canvas: &mut RasterCanvas,
    kind: TocLeaderKind,
    x0: f32,
    x1: f32,
    baseline_y: f32,
    font_px: f32,
    color: ColorRgba8,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    if kind == TocLeaderKind::None || x1 <= x0 + 6.0 {
        return Ok(());
    }
    let pt_px = canvas.pt_to_px();
    let mut p = RasterPath2D::with_capacity(2);
    match kind {
        TocLeaderKind::SolidRule => {
            let y = baseline_y - 2.0 * pt_px;
            p.move_to(x0, y).line_to(x1, y);
            canvas.stroke_path(
                &p,
                &StrokeStylePx::solid(1.0 * pt_px),
                &PaintShader::Solid(color),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        TocLeaderKind::Dashes => {
            let y = baseline_y - 3.0 * pt_px;
            p.move_to(x0, y).line_to(x1, y);
            let mut st = StrokeStylePx::solid(1.0 * pt_px);
            st.dash_segments_px = vec![4.0 * pt_px, 3.0 * pt_px];
            canvas.stroke_path(
                &p,
                &st,
                &PaintShader::Solid(color),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        TocLeaderKind::Dots | TocLeaderKind::MidDots => {
            let y = if kind == TocLeaderKind::MidDots {
                baseline_y - 0.28 * font_px
            } else {
                baseline_y - 1.2 * pt_px
            };
            p.move_to(x0, y).line_to(x1, y);
            let mut st = StrokeStylePx::solid(1.4 * pt_px);
            st.cap = LineCap::Round;
            st.dash_segments_px = vec![1.2 * pt_px, 4.8 * pt_px];
            canvas.stroke_path(
                &p,
                &st,
                &PaintShader::Solid(color),
                BlendMode::SrcOver,
                budget,
            )?;
        }
        TocLeaderKind::None => {}
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_line_px(
    canvas: &mut RasterCanvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width_px: f32,
    color: ColorRgba8,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let mut p = RasterPath2D::with_capacity(2);
    p.move_to(x0, y0).line_to(x1, y1);
    canvas.stroke_path(
        &p,
        &StrokeStylePx::solid(width_px.max(0.75)),
        &PaintShader::Solid(color),
        BlendMode::SrcOver,
        budget,
    )
}

fn render_positioned_line(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    line: &PositionedLine,
    cfg: &RasterConfig,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let q26_px = canvas.q26_to_px();
    let pt_px = canvas.pt_to_px();
    let lx = (line.x.0 as f32) * q26_px;
    let baseline = (line.baseline_y.0 as f32) * q26_px;
    let fsz_px = ((line.font_size.0 as f32) * q26_px).max(4.0);

    let line_box = IntRectPx::new(
        (lx - 28.0 * pt_px).floor() as i32,
        ((line.y.0 as f32) * q26_px - 6.0).floor() as i32,
        (lx + ((line.width.0.max(line.target_width.0)) as f32) * q26_px + 12.0).ceil() as i32,
        (((line.y.0 + line.height.0) as f32) * q26_px + 8.0).ceil() as i32,
    );
    if line_box.intersect(canvas.scissor).is_empty() {
        return Ok(());
    }

    if let Some(bar_hex) = &line.tracked_change_bar_hex {
        let bar_x = ((page.left_margin.0 as f32) * q26_px - 10.0 * pt_px).max(4.0);
        let bar_y0 = (line.y.0 as f32) * q26_px;
        let bar_y1 = ((line.y.0 + line.height.0) as f32) * q26_px;
        let bar_col = parse_css_color(bar_hex, ColorRgba8::rgb(180, 140, 36));
        draw_line_px(
            canvas,
            bar_x,
            bar_y0,
            bar_x,
            bar_y1,
            1.8 * pt_px,
            bar_col,
            budget,
        )?;
    }

    if let Some(marker) = &line.list_marker {
        let marker_offset = if marker.len() <= 3 && marker == "•" {
            11.0 * pt_px
        } else {
            15.0 * pt_px
        };
        let mx = (lx - marker_offset).max(4.0);
        let marker_col = parse_css_color(&line.color_hex, ColorRgba8::rgb(0, 0, 0));
        render_text_run_styled(
            canvas,
            page,
            marker,
            mx,
            baseline,
            fsz_px,
            &line.font_family,
            false,
            false,
            false,
            0.0,
            marker_col,
            cfg.force_procedural_glyphs,
            budget,
        )?;
    }

    if !cfg.force_procedural_glyphs {
        let has_emoji_or_special = line.text.chars().any(|c| (c as u32) >= 0x2300);
        let has_rich_seg = has_emoji_or_special
            || line.segments.len() > 1
            || line.segments.iter().any(|s| {
                s.strikethrough
                    || s.superscript
                    || s.subscript
                    || s.background_hex.is_some()
                    || s.font_size_override.is_some()
            });
        let face_opt = if line.bold {
            page.bold_shaping_face
                .as_ref()
                .or(page.shaping_face.as_ref())
        } else {
            page.shaping_face.as_ref()
        };
        if !has_rich_seg {
            if let (Some(shaped), Some(face)) = (&line.shaped, face_opt) {
                if render_shaped_line_from_font(
                    canvas,
                    shaped,
                    face,
                    page.font_registry.as_ref(),
                    line,
                    q26_px,
                    budget,
                )? {
                    if line.underline || line.segments.iter().any(|s| s.underline) {
                        let uc = parse_css_color(&line.color_hex, ColorRgba8::rgb(0, 0, 0));
                        let uw = ((line.width.0 as f32) * q26_px).max(2.0);
                        draw_line_px(
                            canvas,
                            lx,
                            baseline + 1.8 * pt_px,
                            lx + uw,
                            baseline + 1.8 * pt_px,
                            (fsz_px * 0.065).max(0.8),
                            uc,
                            budget,
                        )?;
                    }
                    return Ok(());
                }
            }
        }
    }

    let extra_space_px = if line.alignment == TextAlignment::Justified
        && line.target_width.0 > line.width.0
        && line.text.contains(' ')
    {
        let spaces = line.text.chars().filter(|&c| c == ' ').count();
        if spaces > 0 {
            (((line.target_width.0 - line.width.0) as f32) * q26_px) / (spaces as f32)
        } else {
            0.0
        }
    } else {
        0.0
    };

    let fallback_seg: [InlineSegment; 1];
    let segs: &[InlineSegment] = if line.segments.is_empty() {
        fallback_seg = [InlineSegment::plain(
            line.text.clone(),
            line.bold,
            line.italic,
            line.underline,
            line.color_hex.clone(),
        )];
        &fallback_seg
    } else {
        &line.segments
    };

    let max_right_px = ((page.width.0 - page.right_margin.0) as f32) * q26_px;
    let avail_w_px = (max_right_px - lx).max(0.0);
    let mut est_total_w = 0.0f32;
    if segs.len() > 1
        || segs
            .iter()
            .any(|s| s.monospace || s.background_hex.is_some())
    {
        for seg in segs {
            let base_seg_fsz = seg
                .font_size_override
                .map(|fp| ((fp.0 as f32) * q26_px).max(4.0))
                .unwrap_or(fsz_px);
            let eff_fsz = if seg.superscript || seg.subscript {
                base_seg_fsz * 0.65
            } else {
                base_seg_fsz
            };
            let eff_family = seg.font_family.as_deref().unwrap_or(&line.font_family);
            est_total_w += measure_text_run_styled_px(
                page,
                &seg.text,
                eff_fsz,
                eff_family,
                seg.bold,
                seg.italic,
                seg.monospace,
                extra_space_px,
                q26_px,
                cfg.force_procedural_glyphs,
            );
        }
    }
    let (fit_scale, eff_extra_space_px) = if avail_w_px > 24.0 && est_total_w > avail_w_px {
        let target_w = (avail_w_px - 2.0 * pt_px).max(16.0);
        ((target_w / est_total_w).clamp(0.72, 1.0), 0.0)
    } else {
        (1.0, extra_space_px)
    };

    let mut pen_x = lx;
    for seg in segs {
        let seg_start_x = pen_x;
        let col = parse_css_color(&seg.color_hex, ColorRgba8::rgb(0, 0, 0));
        let base_seg_fsz = seg
            .font_size_override
            .map(|fp| ((fp.0 as f32) * q26_px).max(4.0))
            .unwrap_or(fsz_px)
            * fit_scale;
        let (eff_fsz, eff_baseline) = if seg.superscript {
            (base_seg_fsz * 0.65, baseline - base_seg_fsz * 0.34)
        } else if seg.subscript {
            (base_seg_fsz * 0.65, baseline + base_seg_fsz * 0.16)
        } else {
            (base_seg_fsz, baseline)
        };
        let eff_family = seg.font_family.as_deref().unwrap_or(&line.font_family);
        let eff_bold = seg.bold;
        let eff_italic = seg.italic;

        if let Some(bg_hex) = &seg.background_hex {
            let bg_col = parse_css_color(bg_hex, ColorRgba8::TRANSPARENT);
            if bg_col.a > 0 {
                let seg_w = measure_text_run_styled_px(
                    page,
                    &seg.text,
                    eff_fsz,
                    eff_family,
                    eff_bold,
                    eff_italic,
                    seg.monospace,
                    eff_extra_space_px,
                    q26_px,
                    cfg.force_procedural_glyphs,
                );
                if seg_w > 0.5 {
                    let pad_x = 1.5 * pt_px;
                    let rect_y = eff_baseline - eff_fsz * 0.88;
                    let rect_h = eff_fsz * 1.18;
                    let max_bg_w = if avail_w_px > 24.0 {
                        (max_right_px - (seg_start_x - pad_x)).max(0.0)
                    } else {
                        seg_w + 2.0 * pad_x
                    };
                    let bg_rect = RasterPath2D::rect_px(
                        seg_start_x - pad_x,
                        rect_y,
                        (seg_w + 2.0 * pad_x).min(max_bg_w),
                        rect_h,
                    );
                    canvas.fill_path(
                        &bg_rect,
                        FillRule::NonZero,
                        &PaintShader::Solid(bg_col),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                }
            }
        }

        pen_x = render_text_run_styled(
            canvas,
            page,
            &seg.text,
            pen_x,
            eff_baseline,
            eff_fsz,
            eff_family,
            eff_bold,
            eff_italic,
            seg.monospace,
            eff_extra_space_px,
            col,
            cfg.force_procedural_glyphs,
            budget,
        )?;
        if seg.underline || line.underline {
            draw_line_px(
                canvas,
                seg_start_x,
                eff_baseline + 1.8 * pt_px,
                pen_x,
                eff_baseline + 1.8 * pt_px,
                (eff_fsz * 0.065).max(0.8),
                col,
                budget,
            )?;
        }
        if seg.strikethrough {
            draw_line_px(
                canvas,
                seg_start_x,
                eff_baseline - eff_fsz * 0.30,
                pen_x,
                eff_baseline - eff_fsz * 0.30,
                (eff_fsz * 0.075).max(0.85),
                col,
                budget,
            )?;
        }
    }

    Ok(())
}

fn render_shaped_line_from_font(
    canvas: &mut RasterCanvas,
    shaped: &pgx2_shaping::ShapedLine,
    face: &FontFace,
    registry_opt: Option<&FontRegistry>,
    line: &PositionedLine,
    q26_px: f32,
    budget: &SecurityBudget,
) -> Result<bool, RasterError> {
    let q_size = Q26Pt(line.font_size.0);
    let mut pen_x_q26 = line.x.0;
    let mut pen_y_q26 = line.baseline_y.0;
    let mut seg_ranges: Vec<(u32, u32, ColorRgba8, bool)> = Vec::with_capacity(line.segments.len());
    let mut cur_u16 = line.utf16_start;
    for seg in &line.segments {
        let len_u16 = seg.text.encode_utf16().count() as u32;
        let c = parse_css_color(&seg.color_hex, ColorRgba8::rgb(31, 35, 40));
        seg_ranges.push((cur_u16, cur_u16 + len_u16, c, seg.italic || line.italic));
        cur_u16 += len_u16;
    }
    let default_col = parse_css_color(&line.color_hex, ColorRgba8::rgb(31, 35, 40));
    let mut rendered_any = false;

    for g in &shaped.glyphs {
        let active_face = registry_opt.and_then(|r| r.face(g.face_id)).unwrap_or(face);
        let gx = Q26Pt(pen_x_q26 + g.x_offset.0);
        let gy = Q26Pt(pen_y_q26 - g.y_offset.0);
        let (col, italic) = seg_ranges
            .iter()
            .find(|&&(s0, s1, _, _)| g.cluster_utf16 >= s0 && g.cluster_utf16 < s1)
            .map(|&(_, _, c, it)| (c, it))
            .unwrap_or((default_col, line.italic));

        let origin = PointQ26::new(gx, gy);
        let mut drew_color = false;
        if let Ok(Some(layers)) = active_face.extract_colored_outline_layers(
            g.glyph_id,
            0,
            [col.r, col.g, col.b, col.a],
            q_size,
            origin,
        ) {
            for layer in layers {
                if !layer.outline.commands.is_empty() {
                    let gp = RasterPath2D::from_glyph_outline_px(&layer.outline, q26_px, 0.0, 0.0);
                    let lc = ColorRgba8::rgba(
                        layer.rgba[0],
                        layer.rgba[1],
                        layer.rgba[2],
                        layer.rgba[3],
                    );
                    canvas.fill_path(
                        &gp,
                        FillRule::NonZero,
                        &PaintShader::Solid(lc),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                    rendered_any = true;
                    drew_color = true;
                }
            }
        }
        if !drew_color {
            let fsz_px = ((q_size.0 as f32) * q26_px).max(4.0);
            let target_ppem = (fsz_px.ceil() as u16).clamp(16, 160);
            if let Some(sbix_img) =
                decode_sbix_png_cached(active_face, g.glyph_id, target_ppem, budget)
            {
                let dst = RectF32::from_xywh(
                    (gx.0 as f32) * q26_px,
                    (gy.0 as f32) * q26_px - fsz_px * 0.84,
                    fsz_px,
                    fsz_px,
                );
                canvas.blit_rgba_image(
                    &sbix_img,
                    dst,
                    None,
                    ImageFillTechnique::ScaleToFit,
                    1.0,
                    None,
                );
                rendered_any = true;
                drew_color = true;
            }
        }
        if !drew_color {
            if let Ok(outline) =
                active_face.extract_scaled_outline(g.glyph_id, q_size, origin, italic)
            {
                if !outline.commands.is_empty() {
                    let gp = RasterPath2D::from_glyph_outline_px(&outline, q26_px, 0.0, 0.0);
                    canvas.fill_path(
                        &gp,
                        FillRule::NonZero,
                        &PaintShader::Solid(col),
                        BlendMode::SrcOver,
                        budget,
                    )?;
                    rendered_any = true;
                }
            }
        }
        pen_x_q26 += g.x_advance.0;
        pen_y_q26 -= g.y_advance.0;
    }

    Ok(rendered_any || line.text.trim().is_empty())
}

fn wrap_cell_text_px(text: &str, font_size_px: f32, max_width_px: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0f32;
    for word in text.split_whitespace() {
        let ww = estimate_text_width_px(word, font_size_px);
        let sp = if cur.is_empty() {
            0.0
        } else {
            font_size_px * 0.30
        };
        if !cur.is_empty() && cur_w + sp + ww > max_width_px {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0.0;
        }
        if !cur.is_empty() {
            cur.push(' ');
            cur_w += sp;
        }
        cur.push_str(word);
        cur_w += ww;
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

fn resolve_char_face_and_gid<'a>(
    page: &'a PageScene,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    ch: char,
) -> Option<(&'a FontFace, u16)> {
    if let Some(reg) = &page.font_registry {
        if let Some((prim_id, prim_face)) =
            reg.resolve_font_style(font_family, bold, italic, monospace)
        {
            let gid = prim_face.glyph_id(ch);
            if gid != 0 {
                return Some((prim_face, gid));
            }
            if let Some((fb_id, fb_gid)) = reg.resolve_char_fallback(prim_id, ch) {
                if let Some(fb_face) = reg.face(fb_id) {
                    return Some((fb_face, fb_gid));
                }
            }
        }
    }
    let single = if bold {
        page.bold_shaping_face
            .as_ref()
            .or(page.shaping_face.as_ref())
    } else {
        page.shaping_face.as_ref()
    };
    if let Some(f) = single {
        let gid = f.glyph_id(ch);
        if gid != 0 {
            return Some((f, gid));
        }
    }
    if (ch as u32) >= 0x2300 {
        if let Some(eface) = FontRegistry::shared_emoji_face() {
            let gid = eface.glyph_id(ch);
            if gid != 0 {
                return Some((eface, gid));
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn measure_text_run_styled_px(
    page: &PageScene,
    text: &str,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    extra_space_px: f32,
    q26_px: f32,
    force_procedural: bool,
) -> f32 {
    let q_size = Q26Pt(((font_size_px / q26_px).round() as i32).max(64));
    let mut w = 0.0f32;
    for ch in text.chars() {
        if ch == '\u{2007}' {
            w += font_size_px * 0.55;
            continue;
        }
        if (ch as u32) < 0x20 {
            continue;
        }
        if ch == ' ' || ch == '\u{00A0}' {
            if !force_procedural {
                if let Some((face, gid)) =
                    resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ' ')
                {
                    w += (face.glyph_advance_q26(gid, q_size).0 as f32) * q26_px + extra_space_px;
                    continue;
                }
            }
            w += font_size_px * 0.30 + extra_space_px;
            continue;
        }
        if !force_procedural {
            if let Some((face, gid)) =
                resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ch)
            {
                let adv = if face.sbix.is_some()
                    && !face.table_mask().has_truetype_outlines()
                    && !face.table_mask().has_cff_outlines()
                {
                    font_size_px * 1.15
                } else {
                    (face.glyph_advance_q26(gid, q_size).0 as f32) * q26_px
                };
                w += adv;
                continue;
            }
        }
        w += char_advance_fallback_px(ch, font_size_px);
    }
    w
}

#[allow(clippy::too_many_arguments)]
fn render_text_run_styled(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    text: &str,
    start_x_px: f32,
    baseline_y_px: f32,
    font_size_px: f32,
    font_family: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
    extra_space_px: f32,
    color: ColorRgba8,
    force_procedural: bool,
    budget: &SecurityBudget,
) -> Result<f32, RasterError> {
    let mut pen_x = start_x_px;
    let q26_px = canvas.q26_to_px();
    let q_size = Q26Pt(((font_size_px / q26_px).round() as i32).max(64));
    let shader = PaintShader::Solid(color);
    let target_ppem = (font_size_px.ceil() as u16).clamp(16, 160);
    let mut prev_face_fp: u64 = 0;
    let mut prev_gid: u16 = 0;

    for ch in text.chars() {
        if ch == '\u{2007}' {
            pen_x += font_size_px * 0.55;
            prev_gid = 0;
            continue;
        }
        if (ch as u32) < 0x20 || ch == '\u{FE0F}' || ch == '\u{FE0E}' || ch == '\u{200D}' {
            continue;
        }
        if ch == ' ' || ch == '\u{00A0}' {
            if !force_procedural {
                if let Some((face, gid)) =
                    resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ' ')
                {
                    pen_x +=
                        (face.glyph_advance_q26(gid, q_size).0 as f32) * q26_px + extra_space_px;
                    prev_gid = 0;
                    continue;
                }
            }
            pen_x += font_size_px * 0.30 + extra_space_px;
            prev_gid = 0;
            continue;
        }

        let mut drawn_by_font = false;
        if !force_procedural {
            if let Some((face, gid)) =
                resolve_char_face_and_gid(page, font_family, bold, italic, monospace, ch)
            {
                if prev_gid != 0 && prev_face_fp == face.fingerprint {
                    let kern_units = face.pair_kerning_units(prev_gid, gid);
                    if kern_units != 0 {
                        pen_x +=
                            (face.design_units_to_q26(kern_units as i32, q_size).0 as f32) * q26_px;
                    }
                }
                let origin = PointQ26::new(
                    Q26Pt((pen_x / q26_px).round() as i32),
                    Q26Pt((baseline_y_px / q26_px).round() as i32),
                );
                if let Ok(Some(layers)) = face.extract_colored_outline_layers(
                    gid,
                    0,
                    [color.r, color.g, color.b, color.a],
                    q_size,
                    origin,
                ) {
                    for layer in layers {
                        if !layer.outline.commands.is_empty() {
                            let gp = RasterPath2D::from_glyph_outline_px(
                                &layer.outline,
                                q26_px,
                                0.0,
                                0.0,
                            );
                            let lc = ColorRgba8::rgba(
                                layer.rgba[0],
                                layer.rgba[1],
                                layer.rgba[2],
                                layer.rgba[3],
                            );
                            canvas.fill_path(
                                &gp,
                                FillRule::NonZero,
                                &PaintShader::Solid(lc),
                                BlendMode::SrcOver,
                                budget,
                            )?;
                            drawn_by_font = true;
                        }
                    }
                }
                if !drawn_by_font {
                    if let Some(sbix_img) = decode_sbix_png_cached(face, gid, target_ppem, budget) {
                        let em_box = font_size_px * 1.05;
                        let dst = RectF32::from_xywh(
                            pen_x,
                            baseline_y_px - font_size_px * 0.86,
                            em_box,
                            em_box,
                        );
                        canvas.blit_rgba_image(
                            &sbix_img,
                            dst,
                            None,
                            ImageFillTechnique::ScaleToFit,
                            1.0,
                            None,
                        );
                        pen_x += font_size_px * 1.16;
                        prev_face_fp = face.fingerprint;
                        prev_gid = gid;
                        continue;
                    }
                }
                if !drawn_by_font {
                    if let Ok(outline) = face.extract_scaled_outline(gid, q_size, origin, italic) {
                        if !outline.commands.is_empty() {
                            let gp =
                                RasterPath2D::from_glyph_outline_px(&outline, q26_px, 0.0, 0.0);
                            canvas.fill_path(
                                &gp,
                                FillRule::NonZero,
                                &shader,
                                BlendMode::SrcOver,
                                budget,
                            )?;
                            drawn_by_font = true;
                        }
                    }
                }
                pen_x += (face.glyph_advance_q26(gid, q_size).0 as f32) * q26_px;
                prev_face_fp = face.fingerprint;
                prev_gid = gid;
                if drawn_by_font || ch.is_whitespace() {
                    continue;
                }
            }
        }

        if !drawn_by_font {
            let adv = char_advance_fallback_px(ch, font_size_px);
            let (stroke_path, fill_path) = synthesize_fallback_glyph_paths_px(
                ch,
                pen_x,
                baseline_y_px,
                adv,
                font_size_px,
                italic,
            );
            if !fill_path.is_empty() {
                canvas.fill_path(
                    &fill_path,
                    FillRule::NonZero,
                    &shader,
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
            if !stroke_path.is_empty() {
                let base_sw = (font_size_px * if bold { 0.125 } else { 0.088 }).max(0.85);
                let mut st = StrokeStylePx::solid(base_sw);
                st.cap = LineCap::Round;
                st.join = LineJoin::Round;
                canvas.stroke_path(&stroke_path, &st, &shader, BlendMode::SrcOver, budget)?;
            }
            pen_x += adv;
            prev_gid = 0;
        }
    }

    Ok(pen_x)
}

#[allow(clippy::too_many_arguments)]
pub fn render_plain_text_run(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    text: &str,
    x_px: f32,
    baseline_y_px: f32,
    font_size_px: f32,
    bold: bool,
    italic: bool,
    color: ColorRgba8,
    force_procedural: bool,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let _ = render_text_run_styled(
        canvas,
        page,
        text,
        x_px,
        baseline_y_px,
        font_size_px,
        "HelveticaNeue",
        bold,
        italic,
        false,
        0.0,
        color,
        force_procedural,
        budget,
    )?;
    Ok(())
}

#[inline]
pub fn estimate_text_width_px(text: &str, font_size_px: f32) -> f32 {
    text.chars()
        .map(|c| char_advance_fallback_px(c, font_size_px))
        .sum()
}

#[inline]
fn char_advance_fallback_px(ch: char, font_size_px: f32) -> f32 {
    let u = ch as u32;
    if ch == ' ' || ch == '\u{00A0}' {
        font_size_px * 0.31
    } else if (0xAC00..=0xD7A3).contains(&u)
        || (0x1100..=0x11FF).contains(&u)
        || (0x3130..=0x318F).contains(&u)
        || (0x4E00..=0x9FFF).contains(&u)
        || u >= 0x1F300
    {
        font_size_px * 0.94
    } else {
        font_size_px * 0.55
    }
}

pub fn synthesize_fallback_glyph_paths_px(
    ch: char,
    x_px: f32,
    baseline_px: f32,
    adv_px: f32,
    size_px: f32,
    italic: bool,
) -> (RasterPath2D, RasterPath2D) {
    let mut strokes = RasterPath2D::new();
    let mut oval_strokes = RasterPath2D::new();
    let mut fills = RasterPath2D::new();
    let cap_h = size_px * 0.72;
    let x_h = size_px * 0.50;
    let desc_h = size_px * 0.20;
    let pad_x = adv_px * 0.12;
    let w = (adv_px - 2.0 * pad_x).max(1.5);

    let map = |nx: f32, ny_up: f32| -> (f32, f32) {
        let shear = if italic { ny_up * 0.18 } else { 0.0 };
        (x_px + pad_x + nx * w + shear, baseline_px - ny_up)
    };
    let mut seg = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let (ax, ay) = map(x0, y0);
        let (bx, by) = map(x1, y1);
        strokes.move_to(ax, ay).line_to(bx, by);
    };
    let mut oval = |cx: f32, cy_up: f32, rx_n: f32, ry_px: f32| {
        let (px, py) = map(cx, cy_up);
        let o = RasterPath2D::ellipse_px(px, py, (rx_n * w).max(0.8), ry_px.max(0.8));
        oval_strokes.append(&o);
    };
    let mut dot = |cx: f32, cy_up: f32, r_px: f32| {
        let (px, py) = map(cx, cy_up);
        fills.append(&RasterPath2D::circle_px(px, py, r_px.max(0.75)));
    };

    let code = ch as u32;
    if (0xAC00..=0xD7A3).contains(&code) {
        let syl = code - 0xAC00;
        let cho = (syl / 588) as u8;
        let jung = ((syl % 588) / 28) as u8;
        let jong = (syl % 28) as u8;
        synthesize_hangul_syllable(&mut seg, &mut oval, cho, jung, jong, cap_h * 1.05);
        strokes.append(&oval_strokes);
        return (strokes, fills);
    }

    if (0x3131..=0x314E).contains(&code) {
        let idx = ((code - 0x3131) % 19) as u8;
        emit_hangul_choseong(
            &mut seg,
            &mut oval,
            idx,
            0.12,
            0.88,
            0.12 * cap_h,
            0.88 * cap_h,
        );
        strokes.append(&oval_strokes);
        return (strokes, fills);
    }
    if (0x314F..=0x3163).contains(&code) {
        let idx = ((code - 0x314F) % 21) as u8;
        emit_hangul_jungseong(&mut seg, idx, 0.12, 0.88, 0.10 * cap_h, 0.92 * cap_h);
        return (strokes, fills);
    }
    if (0x4E00..=0x9FFF).contains(&code) {
        let top = cap_h;
        seg(0.08, 0.08 * top, 0.92, 0.08 * top);
        seg(0.08, 0.92 * top, 0.92, 0.92 * top);
        seg(0.08, 0.08 * top, 0.08, 0.92 * top);
        seg(0.92, 0.08 * top, 0.92, 0.92 * top);
        if (code & 1) != 0 {
            seg(0.50, 0.08 * top, 0.50, 0.92 * top);
        }
        if (code & 2) != 0 {
            seg(0.16, 0.50 * top, 0.84, 0.50 * top);
        }
        if (code & 4) != 0 {
            seg(0.20, 0.22 * top, 0.80, 0.78 * top);
        }
        return (strokes, fills);
    }

    match ch {
        'A' => {
            seg(0.05, 0.0, 0.50, cap_h);
            seg(0.50, cap_h, 0.95, 0.0);
            seg(0.22, 0.34 * cap_h, 0.78, 0.34 * cap_h);
        }
        'B' => {
            seg(0.12, 0.0, 0.12, cap_h);
            seg(0.12, cap_h, 0.68, cap_h);
            seg(0.68, cap_h, 0.85, 0.76 * cap_h);
            seg(0.85, 0.76 * cap_h, 0.68, 0.52 * cap_h);
            seg(0.12, 0.52 * cap_h, 0.72, 0.52 * cap_h);
            seg(0.72, 0.52 * cap_h, 0.88, 0.26 * cap_h);
            seg(0.88, 0.26 * cap_h, 0.68, 0.0);
            seg(0.68, 0.0, 0.12, 0.0);
        }
        'C' => {
            seg(0.88, 0.82 * cap_h, 0.62, cap_h);
            seg(0.62, cap_h, 0.30, cap_h);
            seg(0.30, cap_h, 0.10, 0.72 * cap_h);
            seg(0.10, 0.72 * cap_h, 0.10, 0.28 * cap_h);
            seg(0.10, 0.28 * cap_h, 0.30, 0.0);
            seg(0.30, 0.0, 0.62, 0.0);
            seg(0.62, 0.0, 0.88, 0.18 * cap_h);
        }
        'D' => {
            seg(0.12, 0.0, 0.12, cap_h);
            seg(0.12, cap_h, 0.60, cap_h);
            seg(0.60, cap_h, 0.88, 0.72 * cap_h);
            seg(0.88, 0.72 * cap_h, 0.88, 0.28 * cap_h);
            seg(0.88, 0.28 * cap_h, 0.60, 0.0);
            seg(0.60, 0.0, 0.12, 0.0);
        }
        'E' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.86, cap_h);
            seg(0.14, 0.52 * cap_h, 0.74, 0.52 * cap_h);
            seg(0.14, 0.0, 0.86, 0.0);
        }
        'F' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.86, cap_h);
            seg(0.14, 0.52 * cap_h, 0.74, 0.52 * cap_h);
        }
        'G' => {
            seg(0.86, 0.82 * cap_h, 0.60, cap_h);
            seg(0.60, cap_h, 0.28, cap_h);
            seg(0.28, cap_h, 0.10, 0.72 * cap_h);
            seg(0.10, 0.72 * cap_h, 0.10, 0.28 * cap_h);
            seg(0.10, 0.28 * cap_h, 0.28, 0.0);
            seg(0.28, 0.0, 0.74, 0.0);
            seg(0.74, 0.0, 0.86, 0.45 * cap_h);
            seg(0.52, 0.45 * cap_h, 0.86, 0.45 * cap_h);
        }
        'H' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.86, 0.0, 0.86, cap_h);
            seg(0.14, 0.52 * cap_h, 0.86, 0.52 * cap_h);
        }
        'I' => {
            seg(0.24, cap_h, 0.76, cap_h);
            seg(0.50, 0.0, 0.50, cap_h);
            seg(0.24, 0.0, 0.76, 0.0);
        }
        'J' => {
            seg(0.74, cap_h, 0.74, 0.24 * cap_h);
            seg(0.74, 0.24 * cap_h, 0.50, 0.0);
            seg(0.50, 0.0, 0.26, 0.0);
            seg(0.26, 0.0, 0.12, 0.22 * cap_h);
        }
        'K' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.86, cap_h, 0.18, 0.48 * cap_h);
            seg(0.32, 0.56 * cap_h, 0.88, 0.0);
        }
        'L' => {
            seg(0.14, cap_h, 0.14, 0.0);
            seg(0.14, 0.0, 0.86, 0.0);
        }
        'M' => {
            seg(0.08, 0.0, 0.08, cap_h);
            seg(0.08, cap_h, 0.50, 0.28 * cap_h);
            seg(0.50, 0.28 * cap_h, 0.92, cap_h);
            seg(0.92, cap_h, 0.92, 0.0);
        }
        'N' => {
            seg(0.12, 0.0, 0.12, cap_h);
            seg(0.12, cap_h, 0.88, 0.0);
            seg(0.88, 0.0, 0.88, cap_h);
        }
        'O' | '0' => {
            oval(0.50, 0.50 * cap_h, 0.40, 0.50 * cap_h);
            if ch == '0' {
                seg(0.26, 0.20 * cap_h, 0.74, 0.80 * cap_h);
            }
        }
        'P' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.70, cap_h);
            seg(0.70, cap_h, 0.88, 0.76 * cap_h);
            seg(0.88, 0.76 * cap_h, 0.70, 0.50 * cap_h);
            seg(0.70, 0.50 * cap_h, 0.14, 0.50 * cap_h);
        }
        'Q' => {
            oval(0.50, 0.50 * cap_h, 0.40, 0.50 * cap_h);
            seg(0.58, 0.24 * cap_h, 0.92, -0.10 * cap_h);
        }
        'R' => {
            seg(0.14, 0.0, 0.14, cap_h);
            seg(0.14, cap_h, 0.70, cap_h);
            seg(0.70, cap_h, 0.88, 0.76 * cap_h);
            seg(0.88, 0.76 * cap_h, 0.70, 0.50 * cap_h);
            seg(0.70, 0.50 * cap_h, 0.14, 0.50 * cap_h);
            seg(0.52, 0.50 * cap_h, 0.88, 0.0);
        }
        'S' => {
            seg(0.84, 0.84 * cap_h, 0.58, cap_h);
            seg(0.58, cap_h, 0.26, cap_h);
            seg(0.26, cap_h, 0.12, 0.76 * cap_h);
            seg(0.12, 0.76 * cap_h, 0.86, 0.30 * cap_h);
            seg(0.86, 0.30 * cap_h, 0.70, 0.0);
            seg(0.70, 0.0, 0.28, 0.0);
            seg(0.28, 0.0, 0.12, 0.18 * cap_h);
        }
        'T' => {
            seg(0.08, cap_h, 0.92, cap_h);
            seg(0.50, 0.0, 0.50, cap_h);
        }
        'U' => {
            seg(0.14, cap_h, 0.14, 0.26 * cap_h);
            seg(0.14, 0.26 * cap_h, 0.36, 0.0);
            seg(0.36, 0.0, 0.64, 0.0);
            seg(0.64, 0.0, 0.86, 0.26 * cap_h);
            seg(0.86, 0.26 * cap_h, 0.86, cap_h);
        }
        'V' => {
            seg(0.08, cap_h, 0.50, 0.0);
            seg(0.50, 0.0, 0.92, cap_h);
        }
        'W' => {
            seg(0.04, cap_h, 0.26, 0.0);
            seg(0.26, 0.0, 0.50, 0.62 * cap_h);
            seg(0.50, 0.62 * cap_h, 0.74, 0.0);
            seg(0.74, 0.0, 0.96, cap_h);
        }
        'X' => {
            seg(0.10, cap_h, 0.90, 0.0);
            seg(0.90, cap_h, 0.10, 0.0);
        }
        'Y' => {
            seg(0.08, cap_h, 0.50, 0.46 * cap_h);
            seg(0.92, cap_h, 0.50, 0.46 * cap_h);
            seg(0.50, 0.46 * cap_h, 0.50, 0.0);
        }
        'Z' => {
            seg(0.10, cap_h, 0.90, cap_h);
            seg(0.90, cap_h, 0.10, 0.0);
            seg(0.10, 0.0, 0.90, 0.0);
        }
        'a' => {
            oval(0.46, 0.44 * x_h, 0.34, 0.42 * x_h);
            seg(0.80, x_h, 0.80, 0.0);
        }
        'b' => {
            seg(0.16, cap_h, 0.16, 0.0);
            oval(0.52, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'c' => {
            seg(0.82, 0.82 * x_h, 0.52, x_h);
            seg(0.52, x_h, 0.18, 0.70 * x_h);
            seg(0.18, 0.70 * x_h, 0.18, 0.30 * x_h);
            seg(0.18, 0.30 * x_h, 0.52, 0.0);
            seg(0.52, 0.0, 0.82, 0.18 * x_h);
        }
        'd' => {
            seg(0.84, cap_h, 0.84, 0.0);
            oval(0.48, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'e' => {
            oval(0.50, 0.52 * x_h, 0.36, 0.46 * x_h);
            seg(0.14, 0.52 * x_h, 0.86, 0.52 * x_h);
        }
        'f' => {
            seg(0.44, 0.0, 0.44, 0.88 * cap_h);
            seg(0.44, 0.88 * cap_h, 0.76, cap_h);
            seg(0.20, x_h, 0.74, x_h);
        }
        'g' => {
            oval(0.48, 0.52 * x_h, 0.34, 0.46 * x_h);
            seg(0.82, x_h, 0.82, -0.75 * desc_h);
            seg(0.82, -0.75 * desc_h, 0.32, -desc_h);
        }
        'h' => {
            seg(0.16, cap_h, 0.16, 0.0);
            seg(0.16, 0.74 * x_h, 0.56, x_h);
            seg(0.56, x_h, 0.84, 0.74 * x_h);
            seg(0.84, 0.74 * x_h, 0.84, 0.0);
        }
        'i' => {
            seg(0.50, 0.0, 0.50, x_h);
            dot(0.50, x_h + 0.22 * cap_h, size_px * 0.07);
        }
        'j' => {
            seg(0.60, x_h, 0.60, -0.75 * desc_h);
            seg(0.60, -0.75 * desc_h, 0.26, -desc_h);
            dot(0.60, x_h + 0.22 * cap_h, size_px * 0.07);
        }
        'k' => {
            seg(0.18, cap_h, 0.18, 0.0);
            seg(0.82, x_h, 0.20, 0.44 * x_h);
            seg(0.38, 0.54 * x_h, 0.84, 0.0);
        }
        'l' => {
            seg(0.50, cap_h, 0.50, 0.0);
        }
        'm' => {
            seg(0.08, x_h, 0.08, 0.0);
            seg(0.08, 0.82 * x_h, 0.50, x_h);
            seg(0.50, x_h, 0.50, 0.0);
            seg(0.50, 0.82 * x_h, 0.92, x_h);
            seg(0.92, x_h, 0.92, 0.0);
        }
        'n' => {
            seg(0.16, x_h, 0.16, 0.0);
            seg(0.16, 0.78 * x_h, 0.58, x_h);
            seg(0.58, x_h, 0.84, 0.76 * x_h);
            seg(0.84, 0.76 * x_h, 0.84, 0.0);
        }
        'o' => {
            oval(0.50, 0.50 * x_h, 0.36, 0.48 * x_h);
        }
        'p' => {
            seg(0.16, x_h, 0.16, -desc_h);
            oval(0.52, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'q' => {
            seg(0.84, x_h, 0.84, -desc_h);
            oval(0.48, 0.50 * x_h, 0.34, 0.48 * x_h);
        }
        'r' => {
            seg(0.22, x_h, 0.22, 0.0);
            seg(0.22, 0.72 * x_h, 0.62, x_h);
            seg(0.62, x_h, 0.82, 0.88 * x_h);
        }
        's' => {
            seg(0.80, 0.86 * x_h, 0.32, x_h);
            seg(0.32, x_h, 0.16, 0.72 * x_h);
            seg(0.16, 0.72 * x_h, 0.84, 0.32 * x_h);
            seg(0.84, 0.32 * x_h, 0.64, 0.0);
            seg(0.64, 0.0, 0.18, 0.14 * x_h);
        }
        't' => {
            seg(0.46, 0.86 * cap_h, 0.46, 0.0);
            seg(0.18, x_h, 0.78, x_h);
        }
        'u' => {
            seg(0.16, x_h, 0.16, 0.24 * x_h);
            seg(0.16, 0.24 * x_h, 0.46, 0.0);
            seg(0.46, 0.0, 0.84, 0.24 * x_h);
            seg(0.84, x_h, 0.84, 0.0);
        }
        'v' => {
            seg(0.12, x_h, 0.50, 0.0);
            seg(0.50, 0.0, 0.88, x_h);
        }
        'w' => {
            seg(0.06, x_h, 0.28, 0.0);
            seg(0.28, 0.0, 0.50, 0.65 * x_h);
            seg(0.50, 0.65 * x_h, 0.72, 0.0);
            seg(0.72, 0.0, 0.94, x_h);
        }
        'x' => {
            seg(0.14, x_h, 0.86, 0.0);
            seg(0.86, x_h, 0.14, 0.0);
        }
        'y' => {
            seg(0.14, x_h, 0.50, 0.0);
            seg(0.86, x_h, 0.30, -desc_h);
        }
        'z' => {
            seg(0.14, x_h, 0.86, x_h);
            seg(0.86, x_h, 0.14, 0.0);
            seg(0.14, 0.0, 0.86, 0.0);
        }
        '1' => {
            seg(0.26, 0.78 * cap_h, 0.52, cap_h);
            seg(0.52, cap_h, 0.52, 0.0);
            seg(0.24, 0.0, 0.80, 0.0);
        }
        '2' => {
            seg(0.16, 0.78 * cap_h, 0.44, cap_h);
            seg(0.44, cap_h, 0.78, 0.84 * cap_h);
            seg(0.78, 0.84 * cap_h, 0.82, 0.60 * cap_h);
            seg(0.82, 0.60 * cap_h, 0.14, 0.0);
            seg(0.14, 0.0, 0.88, 0.0);
        }
        '3' => {
            seg(0.18, 0.86 * cap_h, 0.56, cap_h);
            seg(0.56, cap_h, 0.84, 0.76 * cap_h);
            seg(0.84, 0.76 * cap_h, 0.44, 0.52 * cap_h);
            seg(0.44, 0.52 * cap_h, 0.86, 0.26 * cap_h);
            seg(0.86, 0.26 * cap_h, 0.54, 0.0);
            seg(0.54, 0.0, 0.16, 0.14 * cap_h);
        }
        '4' => {
            seg(0.68, 0.0, 0.68, cap_h);
            seg(0.68, cap_h, 0.10, 0.32 * cap_h);
            seg(0.10, 0.32 * cap_h, 0.90, 0.32 * cap_h);
        }
        '5' => {
            seg(0.82, cap_h, 0.20, cap_h);
            seg(0.20, cap_h, 0.18, 0.56 * cap_h);
            seg(0.18, 0.56 * cap_h, 0.72, 0.56 * cap_h);
            seg(0.72, 0.56 * cap_h, 0.86, 0.28 * cap_h);
            seg(0.86, 0.28 * cap_h, 0.56, 0.0);
            seg(0.56, 0.0, 0.16, 0.14 * cap_h);
        }
        '6' => {
            seg(0.76, cap_h, 0.26, 0.62 * cap_h);
            seg(0.26, 0.62 * cap_h, 0.16, 0.28 * cap_h);
            oval(0.50, 0.30 * cap_h, 0.34, 0.28 * cap_h);
        }
        '7' => {
            seg(0.12, cap_h, 0.88, cap_h);
            seg(0.88, cap_h, 0.34, 0.0);
        }
        '8' => {
            oval(0.50, 0.76 * cap_h, 0.30, 0.23 * cap_h);
            oval(0.50, 0.28 * cap_h, 0.36, 0.27 * cap_h);
        }
        '9' => {
            oval(0.50, 0.70 * cap_h, 0.34, 0.28 * cap_h);
            seg(0.84, 0.70 * cap_h, 0.36, 0.0);
        }
        '.' => {
            dot(0.50, 0.07 * cap_h, size_px * 0.08);
        }
        ',' => {
            seg(0.54, 0.12 * cap_h, 0.36, -0.14 * cap_h);
        }
        ':' => {
            dot(0.50, 0.10 * cap_h, size_px * 0.075);
            dot(0.50, 0.62 * x_h, size_px * 0.075);
        }
        ';' => {
            dot(0.50, 0.62 * x_h, size_px * 0.075);
            seg(0.54, 0.12 * cap_h, 0.36, -0.14 * cap_h);
        }
        '!' => {
            seg(0.50, 0.26 * cap_h, 0.50, cap_h);
            dot(0.50, 0.07 * cap_h, size_px * 0.08);
        }
        '?' => {
            seg(0.20, 0.80 * cap_h, 0.52, cap_h);
            seg(0.52, cap_h, 0.82, 0.78 * cap_h);
            seg(0.82, 0.78 * cap_h, 0.50, 0.44 * cap_h);
            seg(0.50, 0.44 * cap_h, 0.50, 0.26 * cap_h);
            dot(0.50, 0.07 * cap_h, size_px * 0.08);
        }
        '-' | '\u{2212}' | '\u{2013}' | '\u{2014}' => {
            seg(0.10, 0.44 * cap_h, 0.90, 0.44 * cap_h);
        }
        '_' => {
            seg(0.05, -0.08 * cap_h, 0.95, -0.08 * cap_h);
        }
        '+' => {
            seg(0.12, 0.46 * cap_h, 0.88, 0.46 * cap_h);
            seg(0.50, 0.16 * cap_h, 0.50, 0.76 * cap_h);
        }
        '=' => {
            seg(0.12, 0.58 * cap_h, 0.88, 0.58 * cap_h);
            seg(0.12, 0.32 * cap_h, 0.88, 0.32 * cap_h);
        }
        '±' => {
            seg(0.14, 0.62 * cap_h, 0.86, 0.62 * cap_h);
            seg(0.50, 0.34 * cap_h, 0.50, 0.90 * cap_h);
            seg(0.14, 0.14 * cap_h, 0.86, 0.14 * cap_h);
        }
        '×' | '*' => {
            seg(0.18, 0.22 * cap_h, 0.82, 0.74 * cap_h);
            seg(0.82, 0.22 * cap_h, 0.18, 0.74 * cap_h);
        }
        '/' => {
            seg(0.16, -0.08 * cap_h, 0.84, cap_h);
        }
        '\\' => {
            seg(0.16, cap_h, 0.84, -0.08 * cap_h);
        }
        '(' => {
            seg(0.70, cap_h, 0.32, 0.50 * cap_h);
            seg(0.32, 0.50 * cap_h, 0.70, -0.10 * cap_h);
        }
        ')' => {
            seg(0.30, cap_h, 0.68, 0.50 * cap_h);
            seg(0.68, 0.50 * cap_h, 0.30, -0.10 * cap_h);
        }
        '[' => {
            seg(0.72, cap_h, 0.32, cap_h);
            seg(0.32, cap_h, 0.32, -0.10 * cap_h);
            seg(0.32, -0.10 * cap_h, 0.72, -0.10 * cap_h);
        }
        ']' => {
            seg(0.28, cap_h, 0.68, cap_h);
            seg(0.68, cap_h, 0.68, -0.10 * cap_h);
            seg(0.68, -0.10 * cap_h, 0.28, -0.10 * cap_h);
        }
        '•' => {
            dot(0.50, 0.44 * cap_h, size_px * 0.17);
        }
        '◦' => {
            oval(0.50, 0.44 * cap_h, 0.22, size_px * 0.15);
        }
        '…' => {
            dot(0.18, 0.08 * cap_h, size_px * 0.065);
            dot(0.50, 0.08 * cap_h, size_px * 0.065);
            dot(0.82, 0.08 * cap_h, size_px * 0.065);
        }
        '√' => {
            seg(0.08, 0.36 * cap_h, 0.34, 0.0);
            seg(0.34, 0.0, 0.78, cap_h);
            seg(0.78, cap_h, 0.96, cap_h);
        }
        '∑' | 'Σ' => {
            seg(0.88, cap_h, 0.12, cap_h);
            seg(0.12, cap_h, 0.56, 0.50 * cap_h);
            seg(0.56, 0.50 * cap_h, 0.12, 0.0);
            seg(0.12, 0.0, 0.88, 0.0);
        }
        '∫' => {
            seg(0.74, 1.06 * cap_h, 0.52, 0.92 * cap_h);
            seg(0.52, 0.92 * cap_h, 0.48, -0.04 * cap_h);
            seg(0.48, -0.04 * cap_h, 0.26, -0.18 * cap_h);
        }
        'π' => {
            seg(0.10, x_h, 0.90, x_h);
            seg(0.32, x_h, 0.28, 0.0);
            seg(0.68, x_h, 0.72, 0.0);
        }
        _ => {
            seg(0.16, 0.06 * cap_h, 0.84, 0.06 * cap_h);
            seg(0.84, 0.06 * cap_h, 0.84, 0.82 * cap_h);
            seg(0.84, 0.82 * cap_h, 0.16, 0.82 * cap_h);
            seg(0.16, 0.82 * cap_h, 0.16, 0.06 * cap_h);
        }
    }

    strokes.append(&oval_strokes);
    (strokes, fills)
}

fn synthesize_hangul_syllable(
    seg: &mut dyn FnMut(f32, f32, f32, f32),
    oval: &mut dyn FnMut(f32, f32, f32, f32),
    cho: u8,
    jung: u8,
    jong: u8,
    h: f32,
) {
    let has_jong = jong > 0;
    let is_horiz_vowel = matches!(jung, 8 | 12 | 13 | 17 | 18);
    let is_mixed_vowel = matches!(jung, 9..=11 | 14..=16 | 19);

    if is_horiz_vowel {
        let (cho_bot, cho_top, v_bot, v_top) = if has_jong {
            (0.62 * h, 0.96 * h, 0.36 * h, 0.56 * h)
        } else {
            (0.50 * h, 0.94 * h, 0.12 * h, 0.42 * h)
        };
        emit_hangul_choseong(seg, oval, cho, 0.16, 0.84, cho_bot, cho_top);
        emit_hangul_jungseong(seg, jung, 0.10, 0.90, v_bot, v_top);
    } else if is_mixed_vowel {
        let top_cut = if has_jong { 0.40 * h } else { 0.14 * h };
        emit_hangul_choseong(seg, oval, cho, 0.10, 0.54, top_cut + 0.24 * h, 0.95 * h);
        emit_hangul_jungseong(seg, jung, 0.10, 0.90, top_cut, 0.95 * h);
    } else {
        let bot = if has_jong { 0.40 * h } else { 0.08 * h };
        emit_hangul_choseong(seg, oval, cho, 0.08, 0.52, bot + 0.06 * h, 0.94 * h);
        emit_hangul_jungseong(seg, jung, 0.58, 0.92, bot, 0.96 * h);
    }

    if has_jong {
        let jong_cho_map = match jong {
            1 => 0,
            2 => 1,
            4 => 2,
            7 => 3,
            8 => 5,
            16 => 6,
            17 => 7,
            19 => 9,
            20 => 10,
            21 => 11,
            22 => 12,
            23 => 14,
            24 => 15,
            25 => 16,
            26 => 17,
            _ => 5,
        };
        emit_hangul_choseong(seg, oval, jong_cho_map, 0.18, 0.82, 0.02 * h, 0.30 * h);
    }
}

fn emit_hangul_choseong(
    seg: &mut dyn FnMut(f32, f32, f32, f32),
    oval: &mut dyn FnMut(f32, f32, f32, f32),
    cho: u8,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
) {
    let xm = 0.5 * (x0 + x1);
    let ym = 0.5 * (y0 + y1);
    match cho {
        0 | 1 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, y0);
        }
        2 => {
            seg(x0, y1, x0, y0);
            seg(x0, y0, x1, y0);
        }
        3 | 4 => {
            seg(x0, y1, x1, y1);
            seg(x0, y1, x0, y0);
            seg(x0, y0, x1, y0);
        }
        5 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, ym);
            seg(x1, ym, x0, ym);
            seg(x0, ym, x0, y0);
            seg(x0, y0, x1, y0);
        }
        6 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, y0);
            seg(x1, y0, x0, y0);
            seg(x0, y0, x0, y1);
        }
        7 | 8 => {
            seg(x0, y1, x0, y0);
            seg(x1, y1, x1, y0);
            seg(x0, ym, x1, ym);
            seg(x0, y0, x1, y0);
        }
        9 | 10 => {
            seg(xm, y1, x0, y0);
            seg(xm, y1, x1, y0);
        }
        11 => {
            oval(xm, ym, 0.44 * (x1 - x0), 0.44 * (y1 - y0));
        }
        12 | 13 => {
            seg(x0, y1, x1, y1);
            seg(xm, y1, x0, y0);
            seg(xm, y1, x1, y0);
        }
        14 => {
            seg(xm - 0.14 * (x1 - x0), y1, xm + 0.14 * (x1 - x0), y1);
            seg(x0, y1 - 0.18 * (y1 - y0), x1, y1 - 0.18 * (y1 - y0));
            seg(xm, y1 - 0.18 * (y1 - y0), x0, y0);
            seg(xm, y1 - 0.18 * (y1 - y0), x1, y0);
        }
        15 => {
            seg(x0, y1, x1, y1);
            seg(x1, y1, x1, y0);
            seg(x0, ym, x1, ym);
        }
        16 => {
            seg(x0, y1, x1, y1);
            seg(x0, y1, x0, y0);
            seg(x0, ym, x1, ym);
            seg(x0, y0, x1, y0);
        }
        17 => {
            seg(x0, y1, x1, y1);
            seg(x0 + 0.2 * (x1 - x0), y1, x0 + 0.2 * (x1 - x0), y0);
            seg(x1 - 0.2 * (x1 - x0), y1, x1 - 0.2 * (x1 - x0), y0);
            seg(x0, y0, x1, y0);
        }
        _ => {
            seg(xm - 0.18 * (x1 - x0), y1, xm + 0.18 * (x1 - x0), y1);
            seg(x0, y1 - 0.18 * (y1 - y0), x1, y1 - 0.18 * (y1 - y0));
            oval(
                xm,
                y0 + 0.34 * (y1 - y0),
                0.38 * (x1 - x0),
                0.30 * (y1 - y0),
            );
        }
    }
}

fn emit_hangul_jungseong(
    seg: &mut dyn FnMut(f32, f32, f32, f32),
    jung: u8,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
) {
    let xm = 0.5 * (x0 + x1);
    let ym = 0.5 * (y0 + y1);
    match jung {
        0..=3 => {
            let stem = x0 + 0.28 * (x1 - x0);
            seg(stem, y0, stem, y1);
            seg(stem, ym, x1, ym);
            if jung == 2 || jung == 3 {
                seg(stem, ym + 0.20 * (y1 - y0), x1, ym + 0.20 * (y1 - y0));
            }
            if jung == 1 || jung == 3 {
                seg(x1, y0, x1, y1);
            }
        }
        4..=7 => {
            let stem = x1 - 0.22 * (x1 - x0);
            seg(stem, y0, stem, y1);
            seg(x0, ym, stem, ym);
            if jung == 6 || jung == 7 {
                seg(x0, ym + 0.20 * (y1 - y0), stem, ym + 0.20 * (y1 - y0));
            }
            if jung == 5 || jung == 7 {
                seg(x1, y0, x1, y1);
            }
        }
        8 | 12 => {
            seg(x0, y0, x1, y0);
            seg(xm, y0, xm, y1);
            if jung == 12 {
                seg(xm + 0.16 * (x1 - x0), y0, xm + 0.16 * (x1 - x0), y1);
            }
        }
        13 | 17 => {
            seg(x0, y1, x1, y1);
            seg(xm, y1, xm, y0);
            if jung == 17 {
                seg(xm + 0.16 * (x1 - x0), y1, xm + 0.16 * (x1 - x0), y0);
            }
        }
        18 => {
            seg(x0, ym, x1, ym);
        }
        20 => {
            seg(xm, y0, xm, y1);
        }
        _ => {
            let h_y = y0 + 0.25 * (y1 - y0);
            seg(x0, h_y, x1 - 0.18 * (x1 - x0), h_y);
            seg(x1 - 0.10 * (x1 - x0), y0, x1 - 0.10 * (x1 - x0), y1);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn rasterize_svg_group_fragment(
    canvas: &mut RasterCanvas,
    page: &PageScene,
    svg: &str,
    base_ox_px: f32,
    base_oy_px: f32,
    pt_to_px: f32,
    force_procedural: bool,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let mut tx_stack: Vec<(f32, f32)> = vec![(base_ox_px, base_oy_px)];
    let mut idx = 0usize;
    let bytes = svg.as_bytes();

    while idx < bytes.len() {
        let Some(rel_lt) = svg[idx..].find('<') else {
            break;
        };
        let tag_start = idx + rel_lt;
        let Some(rel_gt) = svg[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + rel_gt;
        let tag_body = svg[tag_start + 1..tag_end].trim();
        idx = tag_end + 1;

        if let Some(rest) = tag_body.strip_prefix('/') {
            let close_name = rest.trim();
            if close_name == "g" && tx_stack.len() > 1 {
                tx_stack.pop();
            }
            continue;
        }
        if tag_body.starts_with('!') || tag_body.starts_with('?') {
            continue;
        }

        let self_closing = tag_body.ends_with('/');
        let clean_tag = if self_closing {
            tag_body[..tag_body.len() - 1].trim()
        } else {
            tag_body
        };
        let tag_name = clean_tag.split_whitespace().next().unwrap_or("");
        let (cur_ox, cur_oy) = *tx_stack.last().unwrap_or(&(base_ox_px, base_oy_px));

        match tag_name {
            "g" => {
                let (mut dx, mut dy) = (0.0f32, 0.0f32);
                if let Some(tf) = extract_xml_attr(clean_tag, "transform") {
                    if let Some(tpos) = tf.find("translate(") {
                        let inner = &tf[tpos + 10..];
                        if let Some(end_p) = inner.find(')') {
                            let nums: Vec<f32> = inner[..end_p]
                                .split(|c: char| c == ',' || c.is_whitespace())
                                .filter(|s| !s.is_empty())
                                .filter_map(|s| s.parse::<f32>().ok())
                                .collect();
                            if let Some(&nx) = nums.first() {
                                dx = nx * pt_to_px;
                            }
                            if let Some(&ny) = nums.get(1) {
                                dy = ny * pt_to_px;
                            }
                        }
                    }
                }
                if !self_closing {
                    tx_stack.push((cur_ox + dx, cur_oy + dy));
                }
            }
            "rect" => {
                let rx = attr_f32(clean_tag, "x", 0.0) * pt_to_px + cur_ox;
                let ry = attr_f32(clean_tag, "y", 0.0) * pt_to_px + cur_oy;
                let rw = attr_f32(clean_tag, "width", 0.0) * pt_to_px;
                let rh = attr_f32(clean_tag, "height", 0.0) * pt_to_px;
                let rad = attr_f32(clean_tag, "rx", 0.0) * pt_to_px;
                if rw > 0.0 && rh > 0.0 {
                    let p = RasterPath2D::rounded_rect_px(rx, ry, rw, rh, rad);
                    paint_svg_element_path(canvas, &p, clean_tag, pt_to_px, true, budget)?;
                }
            }
            "line" => {
                let x1 = attr_f32(clean_tag, "x1", 0.0) * pt_to_px + cur_ox;
                let y1 = attr_f32(clean_tag, "y1", 0.0) * pt_to_px + cur_oy;
                let x2 = attr_f32(clean_tag, "x2", 0.0) * pt_to_px + cur_ox;
                let y2 = attr_f32(clean_tag, "y2", 0.0) * pt_to_px + cur_oy;
                let mut p = RasterPath2D::with_capacity(2);
                p.move_to(x1, y1).line_to(x2, y2);
                paint_svg_element_path(canvas, &p, clean_tag, pt_to_px, false, budget)?;
            }
            "circle" => {
                let cx = attr_f32(clean_tag, "cx", 0.0) * pt_to_px + cur_ox;
                let cy = attr_f32(clean_tag, "cy", 0.0) * pt_to_px + cur_oy;
                let r = attr_f32(clean_tag, "r", 0.0) * pt_to_px;
                if r > 0.0 {
                    let p = RasterPath2D::circle_px(cx, cy, r);
                    paint_svg_element_path(canvas, &p, clean_tag, pt_to_px, true, budget)?;
                }
            }
            "ellipse" => {
                let cx = attr_f32(clean_tag, "cx", 0.0) * pt_to_px + cur_ox;
                let cy = attr_f32(clean_tag, "cy", 0.0) * pt_to_px + cur_oy;
                let rx = attr_f32(clean_tag, "rx", 0.0) * pt_to_px;
                let ry = attr_f32(clean_tag, "ry", 0.0) * pt_to_px;
                if rx > 0.0 && ry > 0.0 {
                    let p = RasterPath2D::ellipse_px(cx, cy, rx, ry);
                    paint_svg_element_path(canvas, &p, clean_tag, pt_to_px, true, budget)?;
                }
            }
            "polygon" | "polyline" => {
                if let Some(pts_str) = extract_xml_attr(clean_tag, "points") {
                    let nums: Vec<f32> = pts_str
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    if nums.len() >= 4 {
                        let mut p = RasterPath2D::with_capacity(nums.len() / 2 + 1);
                        p.move_to(nums[0] * pt_to_px + cur_ox, nums[1] * pt_to_px + cur_oy);
                        for pair in nums[2..].as_chunks::<2>().0 {
                            p.line_to(pair[0] * pt_to_px + cur_ox, pair[1] * pt_to_px + cur_oy);
                        }
                        let closed = tag_name == "polygon";
                        if closed {
                            p.close();
                        }
                        paint_svg_element_path(canvas, &p, clean_tag, pt_to_px, closed, budget)?;
                    }
                }
            }
            "path" => {
                if let Some(d_str) = extract_xml_attr(clean_tag, "d") {
                    if let Ok(bp) = BezierPath::parse_svg_d(d_str) {
                        let p = RasterPath2D::from_bezier_path_px(&bp, pt_to_px, cur_ox, cur_oy);
                        paint_svg_element_path(canvas, &p, clean_tag, pt_to_px, true, budget)?;
                    }
                }
            }
            "text" if !self_closing => {
                if let Some(rel_close) = svg[idx..].find("</text>") {
                    let raw_inner = &svg[idx..idx + rel_close];
                    idx += rel_close + 7;
                    let text_str = strip_xml_tags_and_unescape(raw_inner);
                    if !text_str.is_empty() {
                        let mut tx = attr_f32(clean_tag, "x", 0.0) * pt_to_px + cur_ox;
                        let ty = attr_f32(clean_tag, "y", 0.0) * pt_to_px + cur_oy;
                        let fsz = (attr_f32(clean_tag, "font-size", 10.0) * pt_to_px).max(4.5);
                        let anchor = extract_xml_attr(clean_tag, "text-anchor").unwrap_or("start");
                        let est = estimate_text_width_px(&text_str, fsz);
                        if anchor == "middle" {
                            tx -= 0.5 * est;
                        } else if anchor == "end" {
                            tx -= est;
                        }
                        let fill_c = extract_xml_attr(clean_tag, "fill")
                            .map(|f| parse_css_color(f, ColorRgba8::SLATE_900))
                            .unwrap_or(ColorRgba8::SLATE_900);
                        let bold = extract_xml_attr(clean_tag, "font-weight")
                            .map(|w| w == "bold" || w == "700" || w == "600")
                            .unwrap_or(false);
                        let italic = extract_xml_attr(clean_tag, "font-style")
                            .map(|s| s == "italic")
                            .unwrap_or(false);
                        render_plain_text_run(
                            canvas,
                            page,
                            &text_str,
                            tx,
                            ty,
                            fsz,
                            bold,
                            italic,
                            fill_c,
                            force_procedural,
                            budget,
                        )?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn paint_svg_element_path(
    canvas: &mut RasterCanvas,
    path: &RasterPath2D,
    tag_attrs: &str,
    pt_to_px: f32,
    default_fill: bool,
    budget: &SecurityBudget,
) -> Result<(), RasterError> {
    let fill_opacity =
        attr_f32(tag_attrs, "fill-opacity", 1.0) * attr_f32(tag_attrs, "opacity", 1.0);
    let stroke_opacity =
        attr_f32(tag_attrs, "stroke-opacity", 1.0) * attr_f32(tag_attrs, "opacity", 1.0);

    let fill_str = extract_xml_attr(tag_attrs, "fill");
    let should_fill = match fill_str {
        Some(f) => !f.eq_ignore_ascii_case("none") && !f.starts_with("url("),
        None => default_fill,
    };
    if should_fill {
        let mut fc = fill_str
            .map(|f| parse_css_color(f, ColorRgba8::SLATE_900))
            .unwrap_or(ColorRgba8::SLATE_900);
        fc.a = ((fc.a as f32) * fill_opacity.clamp(0.0, 1.0)).round() as u8;
        if fc.a > 0 {
            let fr = match extract_xml_attr(tag_attrs, "fill-rule") {
                Some("evenodd") => FillRule::EvenOdd,
                _ => FillRule::NonZero,
            };
            canvas.fill_path(
                path,
                fr,
                &PaintShader::Solid(fc),
                BlendMode::SrcOver,
                budget,
            )?;
        }
    }

    if let Some(st_str) = extract_xml_attr(tag_attrs, "stroke") {
        if !st_str.eq_ignore_ascii_case("none") {
            let mut sc = parse_css_color(st_str, ColorRgba8::SLATE_900);
            sc.a = ((sc.a as f32) * stroke_opacity.clamp(0.0, 1.0)).round() as u8;
            let sw = (attr_f32(tag_attrs, "stroke-width", 1.0) * pt_to_px).max(0.75);
            if sc.a > 0 && sw > 0.0 {
                let mut st = StrokeStylePx::solid(sw);
                if let Some(da) = extract_xml_attr(tag_attrs, "stroke-dasharray") {
                    let segs: Vec<f32> = da
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .map(|v| (v * pt_to_px).max(0.75))
                        .collect();
                    if segs.len() >= 2 {
                        st.dash_segments_px = segs;
                    }
                }
                let _ = DashPattern::Solid;
                canvas.stroke_path(
                    path,
                    &st,
                    &PaintShader::Solid(sc),
                    BlendMode::SrcOver,
                    budget,
                )?;
            }
        }
    }
    Ok(())
}

fn extract_xml_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut search_from = 0usize;
    while let Some(pos) = tag[search_from..].find(name) {
        let abs = search_from + pos;
        let prev_ok = abs == 0 || tag.as_bytes()[abs - 1].is_ascii_whitespace();
        let after = abs + name.len();
        if prev_ok && after < tag.len() {
            let rest = tag[after..].trim_start();
            if let Some(eq_rest) = rest.strip_prefix('=') {
                let val_rest = eq_rest.trim_start();
                if let Some(q) = val_rest.chars().next() {
                    if q == '"' || q == '\'' {
                        let inner = &val_rest[1..];
                        if let Some(end_q) = inner.find(q) {
                            return Some(&inner[..end_q]);
                        }
                    }
                }
            }
        }
        search_from = after;
    }
    None
}

fn attr_f32(tag: &str, name: &str, default_val: f32) -> f32 {
    extract_xml_attr(tag, name)
        .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
        .unwrap_or(default_val)
}

fn strip_xml_tags_and_unescape(s: &str) -> String {
    let mut raw = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        if ch == '<' {
            in_tag = true;
            continue;
        }
        if ch == '>' {
            in_tag = false;
            continue;
        }
        if !in_tag {
            raw.push(ch);
        }
    }
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub fn count_non_background_pixels(img: &RasterImage, bg: ColorRgba8, tolerance: u8) -> usize {
    let tol = tolerance as i32;
    img.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| {
            (px[0] as i32 - bg.r as i32).abs() > tol
                || (px[1] as i32 - bg.g as i32).abs() > tol
                || (px[2] as i32 - bg.b as i32).abs() > tol
                || (px[3] as i32 - bg.a as i32).abs() > tol
        })
        .count()
}

pub fn compute_ssim_luma_rgba(a: &RasterImage, b: &RasterImage) -> f64 {
    if a.width != b.width || a.height != b.height || a.rgba.is_empty() {
        return 0.0;
    }
    let n = (a.width as usize) * (a.height as usize);
    let n_f = n as f64;
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    for (pa, pb) in a
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
    {
        let lx = 0.299 * (pa[0] as f64) + 0.587 * (pa[1] as f64) + 0.114 * (pa[2] as f64);
        let ly = 0.299 * (pb[0] as f64) + 0.587 * (pb[1] as f64) + 0.114 * (pb[2] as f64);
        sum_x += lx;
        sum_y += ly;
    }
    let mu_x = sum_x / n_f;
    let mu_y = sum_y / n_f;
    let mut var_x = 0.0f64;
    let mut var_y = 0.0f64;
    let mut cov_xy = 0.0f64;
    for (pa, pb) in a
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
    {
        let lx = 0.299 * (pa[0] as f64) + 0.587 * (pa[1] as f64) + 0.114 * (pa[2] as f64);
        let ly = 0.299 * (pb[0] as f64) + 0.587 * (pb[1] as f64) + 0.114 * (pb[2] as f64);
        let dx = lx - mu_x;
        let dy = ly - mu_y;
        var_x += dx * dx;
        var_y += dy * dy;
        cov_xy += dx * dy;
    }
    let denom_n = (n_f - 1.0).max(1.0);
    var_x /= denom_n;
    var_y /= denom_n;
    cov_xy /= denom_n;

    let c1 = (0.01 * 255.0f64).powi(2);
    let c2 = (0.03 * 255.0f64).powi(2);
    let num = (2.0 * mu_x * mu_y + c1) * (2.0 * cov_xy + c2);
    let den = (mu_x * mu_x + mu_y * mu_y + c1) * (var_x + var_y + c2);
    if den <= 1.0e-12 {
        1.0
    } else {
        (num / den).clamp(-1.0, 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisualParityMetrics {
    pub width: u32,
    pub height: u32,
    pub mae_rgb: f64,
    pub rmse_rgb: f64,
    pub within16_pct: f64,
    pub exact_pct: f64,
    pub fg_within16_pct: f64,
    pub fg_mae_rgb: f64,
    pub ink_iou: f64,
    pub ref_ink_pixels: usize,
    pub gen_ink_pixels: usize,
    pub global_ssim: f64,
    pub window_ssim_8x8: f64,
    pub fg_window_ssim_8x8: f64,
}

pub fn resize_rgba_bilinear(src: &RasterImage, dst_w: u32, dst_h: u32) -> RasterImage {
    if src.width == dst_w && src.height == dst_h {
        return src.clone();
    }
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    let mut out = vec![255u8; (dw as usize) * (dh as usize) * 4];
    let sw = src.width.max(1) as f32;
    let sh = src.height.max(1) as f32;
    let sx_scale = sw / (dw as f32);
    let sy_scale = sh / (dh as f32);
    for y in 0..dh {
        let fy = ((y as f32) + 0.5) * sy_scale - 0.5;
        let y0 = (fy.floor() as i32).clamp(0, src.height as i32 - 1) as u32;
        let y1 = (y0 + 1).min(src.height - 1);
        let wy = (fy - (y0 as f32)).clamp(0.0, 1.0);
        for x in 0..dw {
            let fx = ((x as f32) + 0.5) * sx_scale - 0.5;
            let x0 = (fx.floor() as i32).clamp(0, src.width as i32 - 1) as u32;
            let x1 = (x0 + 1).min(src.width - 1);
            let wx = (fx - (x0 as f32)).clamp(0.0, 1.0);
            let p00 = src.pixel_rgba(x0, y0);
            let p10 = src.pixel_rgba(x1, y0);
            let p01 = src.pixel_rgba(x0, y1);
            let p11 = src.pixel_rgba(x1, y1);
            let idx = ((y * dw + x) as usize) * 4;
            for c in 0..4 {
                let top = (p00[c] as f32) * (1.0 - wx) + (p10[c] as f32) * wx;
                let bot = (p01[c] as f32) * (1.0 - wx) + (p11[c] as f32) * wx;
                out[idx + c] = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    RasterImage::new_rgba(dw, dh, out).unwrap_or_else(|_| src.clone())
}

pub fn compute_visual_parity_metrics(
    generated: &RasterImage,
    reference: &RasterImage,
) -> VisualParityMetrics {
    let ref_aligned = if reference.width != generated.width || reference.height != generated.height
    {
        resize_rgba_bilinear(reference, generated.width, generated.height)
    } else {
        reference.clone()
    };
    let w = generated.width as usize;
    let h = generated.height as usize;
    let n = (w * h).max(1);

    let mut abs_sum = 0.0f64;
    let mut sq_sum = 0.0f64;
    let mut exact_cnt = 0usize;
    let mut within16_cnt = 0usize;
    let mut fg_union_cnt = 0usize;
    let mut fg_inter_cnt = 0usize;
    let mut fg_within16_cnt = 0usize;
    let mut fg_abs_sum = 0.0f64;
    let mut ref_ink_cnt = 0usize;
    let mut gen_ink_cnt = 0usize;

    let mut luma_g = vec![0.0f64; n];
    let mut luma_r = vec![0.0f64; n];

    for idx in 0..n {
        let base = idx * 4;
        let gp = &generated.rgba[base..base + 4];
        let rp = &ref_aligned.rgba[base..base + 4];
        let dr = (gp[0] as i32 - rp[0] as i32).abs();
        let dg = (gp[1] as i32 - rp[1] as i32).abs();
        let db = (gp[2] as i32 - rp[2] as i32).abs();
        let max_d = dr.max(dg).max(db);
        let mean_d = ((dr + dg + db) as f64) / 3.0;
        abs_sum += mean_d;
        sq_sum += ((dr * dr + dg * dg + db * db) as f64) / 3.0;
        if max_d == 0 {
            exact_cnt += 1;
        }
        if max_d <= 16 {
            within16_cnt += 1;
        }
        let lg = 0.299 * (gp[0] as f64) + 0.587 * (gp[1] as f64) + 0.114 * (gp[2] as f64);
        let lr = 0.299 * (rp[0] as f64) + 0.587 * (rp[1] as f64) + 0.114 * (rp[2] as f64);
        luma_g[idx] = lg;
        luma_r[idx] = lr;

        let g_ink = lg < 240.0;
        let r_ink = lr < 240.0;
        if r_ink {
            ref_ink_cnt += 1;
        }
        if g_ink {
            gen_ink_cnt += 1;
        }
        if g_ink || r_ink {
            fg_union_cnt += 1;
            fg_abs_sum += mean_d;
            if max_d <= 16 {
                fg_within16_cnt += 1;
            }
        }
        if g_ink && r_ink {
            fg_inter_cnt += 1;
        }
    }

    let c1 = (0.01 * 255.0f64).powi(2);
    let c2 = (0.03 * 255.0f64).powi(2);
    let mut win_sum = 0.0f64;
    let mut win_cnt = 0usize;
    let mut fg_win_sum = 0.0f64;
    let mut fg_win_cnt = 0usize;
    let mut wy = 0usize;
    while wy + 8 <= h {
        let mut wx = 0usize;
        while wx + 8 <= w {
            let mut sx = 0.0f64;
            let mut sy = 0.0f64;
            let mut has_fg = false;
            for dy in 0..8 {
                let row = (wy + dy) * w + wx;
                for dx in 0..8 {
                    let gx = luma_g[row + dx];
                    let ry = luma_r[row + dx];
                    sx += gx;
                    sy += ry;
                    if gx < 240.0 || ry < 240.0 {
                        has_fg = true;
                    }
                }
            }
            let mx = sx / 64.0;
            let my = sy / 64.0;
            let mut vx = 0.0f64;
            let mut vy = 0.0f64;
            let mut cov = 0.0f64;
            for dy in 0..8 {
                let row = (wy + dy) * w + wx;
                for dx in 0..8 {
                    let dxv = luma_g[row + dx] - mx;
                    let dyv = luma_r[row + dx] - my;
                    vx += dxv * dxv;
                    vy += dyv * dyv;
                    cov += dxv * dyv;
                }
            }
            vx /= 63.0;
            vy /= 63.0;
            cov /= 63.0;
            let num = (2.0 * mx * my + c1) * (2.0 * cov + c2);
            let den = (mx * mx + my * my + c1) * (vx + vy + c2);
            let ssim = if den <= 1.0e-12 {
                1.0
            } else {
                (num / den).clamp(-1.0, 1.0)
            };
            win_sum += ssim;
            win_cnt += 1;
            if has_fg {
                fg_win_sum += ssim;
                fg_win_cnt += 1;
            }
            wx += 8;
        }
        wy += 8;
    }

    VisualParityMetrics {
        width: generated.width,
        height: generated.height,
        mae_rgb: abs_sum / (n as f64),
        rmse_rgb: (sq_sum / (n as f64)).sqrt(),
        within16_pct: (within16_cnt as f64) * 100.0 / (n as f64),
        exact_pct: (exact_cnt as f64) * 100.0 / (n as f64),
        fg_within16_pct: if fg_union_cnt > 0 {
            (fg_within16_cnt as f64) * 100.0 / (fg_union_cnt as f64)
        } else {
            100.0
        },
        fg_mae_rgb: if fg_union_cnt > 0 {
            fg_abs_sum / (fg_union_cnt as f64)
        } else {
            0.0
        },
        ink_iou: if fg_union_cnt > 0 {
            (fg_inter_cnt as f64) / (fg_union_cnt as f64)
        } else {
            1.0
        },
        ref_ink_pixels: ref_ink_cnt,
        gen_ink_pixels: gen_ink_cnt,
        global_ssim: compute_ssim_luma_rgba(generated, &ref_aligned),
        window_ssim_8x8: if win_cnt > 0 {
            win_sum / (win_cnt as f64)
        } else {
            1.0
        },
        fg_window_ssim_8x8: if fg_win_cnt > 0 {
            fg_win_sum / (fg_win_cnt as f64)
        } else {
            1.0
        },
    }
}
