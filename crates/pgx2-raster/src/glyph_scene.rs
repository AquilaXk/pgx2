#![forbid(unsafe_code)]

//! Scene-graph rasterizer facade (dirty tiles, primitives, shaped text, fallback glyphs, SVG/parity).

mod drawable_ext;
mod fallback_glyphs;
mod primitives;
mod svg_parity;
mod table_widgets;
mod text_render;
mod tiles;

pub use fallback_glyphs::synthesize_fallback_glyph_paths_px;
#[cfg(test)]
pub(crate) use primitives::parse_pages_bezier_to_raster_path;
pub use primitives::render_page_into_canvas;
pub use svg_parity::{
    compute_ssim_luma_rgba, compute_visual_parity_metrics, count_non_background_pixels,
    rasterize_svg_group_fragment, resize_rgba_bilinear, VisualParityMetrics,
};
pub use table_widgets::{
    render_cell_control_widget, render_pages_table_direct, render_raster_cell_fill,
    render_table_title_bar, RasterCellControlWidget, RasterCellFill,
};
#[cfg(test)]
pub(crate) use text_render::snap_baseline_px;
pub use text_render::{estimate_text_width_px, render_plain_text_run};
pub use tiles::{
    compute_page_tile_digests, render_page_scene_rgba, render_page_scene_rgba_exact_dpi,
    render_scene_pages_png_parallel, IncrementalPageFramebuffer, PageRasterStats, RasterConfig,
};
