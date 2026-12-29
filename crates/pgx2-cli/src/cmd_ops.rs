#![forbid(unsafe_code)]

//! CLI subcommand implementations for inspect, render, export, migrate, diff, and query.

use crate::hygiene::{collect_files, resolve_korean_fonts};
use pgx2::prelude::*;
use pgx2_container::read_zip_entries_with_budget;
use pgx2_contracts::{PointQ26, Q26Pt, WaveStatus};
use pgx2_crypto::sha256_digest;
use pgx2_drawable::render_standalone_drawable_svg;
use pgx2_drawable::{
    DrawableContent, DrawableGraphicStyle, DrawableWrapSpec, ImageMaskSpec, ParametricPresetSpec,
    PresetShapeKind, RectF32, VectorPathSource,
};
use pgx2_font::SfntTag;
use pgx2_font::{NameTable, SfntDirectory, TtcDirectory};
use pgx2_image::decode_image;
use pgx2_model::SectionStartKind;
use pgx2_shaping::{OpenTypeFeatureSet, ParagraphDirection, ShapingWordCache, TextShaper};

use std::fs;
use std::path::Path;
use std::time::Instant;

pub(crate) fn run_inspect_table(
    path: &Path,
    evaluate: bool,
    out_svg: Option<&Path>,
) -> Result<(), String> {
    let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
    let report = ed.inspect_tables(evaluate).map_err(|e| e.to_string())?;
    println!(
        "TABLE_INSPECTION file={} {}",
        path.display(),
        report.format_summary()
    );
    for (idx, item) in report.tables.iter().enumerate() {
        println!(
            "  TABLE[{}] name='{}' dims={}x{} hdr=({},{}) ftr={} cells={} formulas={} formats={} conds={} merges={} hidden_rows={} bnc_tiles={} page_slices={}",
            idx,
            item.name,
            item.rows,
            item.cols,
            item.header_rows,
            item.header_cols,
            item.footer_rows,
            item.populated_cells,
            item.formula_cells,
            item.formatted_cells,
            item.conditional_cells,
            item.merge_origins,
            item.hidden_rows,
            item.bnc_tile_count,
            item.page_slice_count
        );
    }
    if let Some(svg_target) = out_svg {
        let rendered = ed
            .render_rich_table_pages_svg(Dpi::Css96, evaluate)
            .map_err(|e| e.to_string())?;
        if let Some((tname, pages)) = rendered.first() {
            if let Some(first_svg) = pages.first() {
                fs::write(svg_target, first_svg).map_err(|e| e.to_string())?;
                println!(
                    "TABLE_SVG_WRITTEN table='{}' pages={} out={}",
                    tname,
                    pages.len(),
                    svg_target.display()
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn map_cli_dpi(dpi_num: u16) -> Dpi {
    match dpi_num {
        72 => Dpi::Points72,
        96 => Dpi::Css96,
        144 => Dpi::Retina144,
        300 => Dpi::Print300,
        other => Dpi::Custom(other.max(36)),
    }
}

pub(crate) fn run_render_png(
    path: &Path,
    out_target: &Path,
    dpi_f32: f32,
    parallel_all: bool,
    font_dir: Option<&Path>,
    font_file: Option<&Path>,
    no_system_fonts: bool,
) -> Result<(), String> {
    if !dpi_f32.is_finite() || !(1.0..=2400.0).contains(&dpi_f32) {
        return Err(format!("invalid DPI: {}", dpi_f32));
    }
    let dpi_num = (dpi_f32.round() as u16).clamp(36, 2400);
    let is_fractional_dpi = (dpi_f32 - (dpi_num as f32)).abs() > 1.0e-3 || dpi_f32 < 36.0;
    let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
    if no_system_fonts {
        *ed.layout_config_mut() = pgx2_layout::LayoutConfig::default();
    }
    if let Some(fd) = font_dir {
        if no_system_fonts {
            let budget = SecurityBudget::strict_default();
            let mut reg = pgx2_font::FontRegistry::new();
            let _ = reg.load_font_dir(fd, &budget);
            if let Some((reg_id, reg_face)) =
                reg.resolve_font_style("HelveticaNeue", false, false, false)
            {
                ed.layout_config_mut().primary_registry_face_id = reg_id;
                ed.layout_config_mut().shaping_face = Some(reg_face.clone());
            } else if let Some(f0) = reg.face(0).cloned() {
                ed.layout_config_mut().shaping_face = Some(f0);
                ed.layout_config_mut().primary_registry_face_id = 0;
            }
            if let Some((_, bold_face)) =
                reg.resolve_font_style("HelveticaNeue", true, false, false)
            {
                ed.layout_config_mut().bold_shaping_face = Some(bold_face.clone());
            }
            ed.layout_config_mut().font_registry = Some(reg);
        } else {
            ed = ed.with_font_dir(fd);
        }
    }
    if let Some(ff) = font_file {
        let raw = fs::read(ff).map_err(|e| e.to_string())?;
        if no_system_fonts {
            let budget = SecurityBudget::strict_default();
            let mut reg = ed
                .layout_config_mut()
                .font_registry
                .take()
                .unwrap_or_else(pgx2_font::FontRegistry::new);
            let ids = reg
                .register_font_collection_bytes(raw, &budget)
                .map_err(|e| e.to_string())?;
            if let Some(&fid) = ids.first() {
                reg.add_alias("Helvetica Neue", fid);
                reg.add_alias("HelveticaNeue", fid);
                if let Some(f0) = reg.face(fid).cloned() {
                    ed.layout_config_mut().shaping_face = Some(f0);
                    ed.layout_config_mut().primary_registry_face_id = fid;
                }
            }
            ed.layout_config_mut().font_registry = Some(reg);
        } else {
            ed = ed.with_font_bytes(raw).map_err(|e| e.to_string())?;
        }
    }
    let dpi = map_cli_dpi(dpi_num);
    let out_is_single_png = out_target
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("png"))
        .unwrap_or(false);
    if out_is_single_png && !parallel_all {
        if let Some(parent) = out_target.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let (png_bytes, stats) = if is_fractional_dpi {
            let budget = SecurityBudget::strict_default();
            let (scene, _) = ed.layout(dpi).map_err(|e| e.to_string())?;
            let page = scene.pages.first().ok_or("document produced 0 pages")?;
            let rcfg = pgx2_raster::RasterConfig::with_dpi(dpi_num as u32);
            let (img, st) =
                pgx2_raster::render_page_scene_rgba_exact_dpi(page, dpi_f32, &rcfg, &budget)
                    .map_err(|e| e.to_string())?;
            let png = img.to_png_bytes().map_err(|e| e.to_string())?;
            (png, st)
        } else {
            ed.render_page_png_bytes(0, dpi)
                .map_err(|e| e.to_string())?
        };
        fs::write(out_target, &png_bytes).map_err(|e| e.to_string())?;
        println!(
            "RENDER_PNG_OK file={} out={} dpi={} px={}x{} bytes={} draw_calls={} aa_pixels={}",
            path.display(),
            out_target.display(),
            stats.dpi,
            stats.width_px,
            stats.height_px,
            png_bytes.len(),
            stats.draw_calls,
            stats.subpixel_aa_pixels
        );
    } else {
        fs::create_dir_all(out_target).map_err(|e| e.to_string())?;
        let batch = if is_fractional_dpi {
            let budget = SecurityBudget::strict_default();
            let (scene, _) = ed.layout(dpi).map_err(|e| e.to_string())?;
            let rcfg = pgx2_raster::RasterConfig::with_dpi(dpi_num as u32);
            let mut out = Vec::with_capacity(scene.pages.len());
            for page in &scene.pages {
                let (img, st) =
                    pgx2_raster::render_page_scene_rgba_exact_dpi(page, dpi_f32, &rcfg, &budget)
                        .map_err(|e| e.to_string())?;
                let png = img.to_png_bytes().map_err(|e| e.to_string())?;
                out.push((png, st));
            }
            out
        } else {
            ed.render_all_pages_png_parallel(dpi)
                .map_err(|e| e.to_string())?
        };
        let mut total_bytes = 0usize;
        for (idx, (png_bytes, stats)) in batch.iter().enumerate() {
            let page_file = out_target.join(format!("page_{:03}.png", idx + 1));
            fs::write(&page_file, png_bytes).map_err(|e| e.to_string())?;
            total_bytes += png_bytes.len();
            println!(
                "  PAGE_PNG[{}] out={} px={}x{} bytes={} tiles={}/{}",
                idx + 1,
                page_file.display(),
                stats.width_px,
                stats.height_px,
                png_bytes.len(),
                stats.dirty_tiles_rendered,
                stats.total_tiles
            );
        }
        println!(
            "RENDER_PNG_BATCH_OK file={} dir={} pages={} dpi={} total_bytes={}",
            path.display(),
            out_target.display(),
            batch.len(),
            dpi.ppi(),
            total_bytes
        );
    }
    Ok(())
}

pub(crate) fn run_export_pdf(
    path: &Path,
    out_pdf: &Path,
    title_opt: Option<&str>,
    inspect_after: bool,
) -> Result<(), String> {
    let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
    if let Some(parent) = out_pdf.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let (pdf_bytes, stats, _plan) = ed.export_pdf_bytes(title_opt).map_err(|e| e.to_string())?;
    fs::write(out_pdf, &pdf_bytes).map_err(|e| e.to_string())?;
    println!(
        "EXPORT_PDF_OK file={} out={} pages={} objects={} bytes={} dedup_hits={} unicode_cids={} links={} outlines={}",
        path.display(),
        out_pdf.display(),
        stats.page_count,
        stats.indirect_objects,
        stats.pdf_bytes,
        stats.deduped_stream_hits,
        stats.unique_unicode_cids,
        stats.link_annotations,
        stats.outline_bookmarks
    );
    if inspect_after {
        let rep = Editor::inspect_pdf_bytes(&pdf_bytes).map_err(|e| e.to_string())?;
        println!(
            "  PDF17_INSPECT version={} binary_marker={} pages={} xref_entries={} verified_offsets={} links={} outlines={} tounicode={} extracted_chars={}",
            rep.version_header,
            rep.has_binary_marker,
            rep.page_count,
            rep.xref_entry_count,
            rep.verified_object_offsets,
            rep.link_annotation_count,
            rep.outline_item_count,
            rep.has_tounicode_cmap,
            rep.extracted_unicode_text.chars().count()
        );
    }
    Ok(())
}

pub(crate) fn run_inspect_chart(
    path: &Path,
    evaluate: bool,
    out_svg: Option<&Path>,
) -> Result<(), String> {
    let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
    let report = ed.inspect_charts(evaluate).map_err(|e| e.to_string())?;
    println!(
        "CHART_INSPECTION file={} {}",
        path.display(),
        report.format_summary()
    );
    for (idx, item) in report.charts.iter().enumerate() {
        println!(
            "  CHART[{}] title='{}' kind={} series={} cats={} points={} bindings={} ticks=({},{}) trendlines={} labels={} digest=0x{:016X}",
            idx,
            item.title,
            item.kind.canonical_name(),
            item.series_count,
            item.category_count,
            item.total_data_points,
            item.has_table_bindings,
            item.primary_ticks,
            item.secondary_ticks,
            item.trendline_count,
            item.placed_label_count,
            item.digest64
        );
    }
    if let Some(svg_target) = out_svg {
        let rendered = ed
            .render_charts_svg(Dpi::Css96, evaluate)
            .map_err(|e| e.to_string())?;
        if let Some((title, svg)) = rendered.first() {
            fs::write(svg_target, svg).map_err(|e| e.to_string())?;
            println!(
                "CHART_SVG_WRITTEN title='{}' out={}",
                title,
                svg_target.display()
            );
        }
    }
    Ok(())
}

pub(crate) fn run_render_equation(
    target: &str,
    emit_mathml: bool,
    out_svg: Option<&Path>,
) -> Result<(), String> {
    let p = Path::new(target);
    if p.exists() && (target.ends_with(".pages") || p.is_dir()) {
        let mut ed = Editor::open_path(p).map_err(|e| e.to_string())?;
        let rep = ed.inspect_equations().map_err(|e| e.to_string())?;
        println!(
            "EQUATION_INSPECTION file={} {}",
            p.display(),
            rep.format_summary()
        );
        for (idx, eq) in rep.equations.iter().enumerate() {
            println!(
                "  EQUATION[{}] display={} size={:.1}pt box=({:.1}x{:.1}+{:.1})pt shift={:.2}pt mathml={} latex='{}'",
                idx,
                eq.display_mode,
                eq.font_size_pt,
                eq.width_pt,
                eq.ascent_pt,
                eq.descent_pt,
                eq.baseline_shift_pt,
                eq.has_mathml,
                eq.latex_source
            );
            if idx == 0 {
                if let Ok((bundle, svg)) = Editor::render_equation_latex_svg(
                    &eq.latex_source,
                    eq.font_size_pt,
                    eq.display_mode,
                    Dpi::Retina144,
                ) {
                    if emit_mathml {
                        println!("{}", bundle.mathml);
                    }
                    if let Some(sp) = out_svg {
                        fs::write(sp, svg).map_err(|e| e.to_string())?;
                        println!("EQUATION_SVG_WRITTEN out={}", sp.display());
                    }
                }
            }
        }
        return Ok(());
    }
    let (bundle, svg) = Editor::render_equation_latex_svg(target, 14.0, true, Dpi::Retina144)
        .map_err(|e| e.to_string())?;
    println!(
        "EQUATION_TYPESET box=({:.2}w, {:.2}a, {:.2}d)pt shift={:.2}pt prims={} digest=0x{:016X}",
        bundle.typeset.width_pt,
        bundle.typeset.ascent_pt,
        bundle.typeset.descent_pt,
        bundle.typeset.baseline_shift_pt,
        bundle.typeset.primitives.len(),
        bundle.digest.0
    );
    if emit_mathml {
        println!("{}", bundle.mathml);
    }
    if let Some(sp) = out_svg {
        fs::write(sp, svg).map_err(|e| e.to_string())?;
        println!("EQUATION_SVG_WRITTEN out={}", sp.display());
    }
    Ok(())
}

pub(crate) fn run_inspect_layout(path: &Path, spread_out: Option<&Path>) -> Result<(), String> {
    let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
    let report = ed.inspect_layout(Dpi::Css96).map_err(|e| e.to_string())?;
    println!(
        "LAYOUT_INSPECTION file={} {}",
        path.display(),
        report.format_summary()
    );
    let (scene, _) = ed.layout(Dpi::Css96).map_err(|e| e.to_string())?;
    for (idx, p) in scene.pages.iter().enumerate() {
        let digest = report.page_digests_fnv64.get(idx).copied().unwrap_or(0);
        println!(
            "  PAGE[{}] size={:.1}x{:.1}pt margins=({:.1},{:.1})pt lines={} prims={} digest=0x{:016X} hdr='{}' ftr='{}'",
            p.page_number,
            p.width.to_f32(),
            p.height.to_f32(),
            p.left_margin.to_f32(),
            p.right_margin.to_f32(),
            p.lines.len(),
            p.primitives.len(),
            digest,
            p.header_resolved,
            p.footer_resolved
        );
    }
    if let Some(out_svg) = spread_out {
        let svg = scene.render_facing_spreads_svg(Dpi::Css96);
        fs::write(out_svg, svg.as_bytes()).map_err(|e| e.to_string())?;
        println!(
            "SPREAD_SVG_WRITTEN path={} bytes={}",
            out_svg.display(),
            svg.len()
        );
    }
    Ok(())
}

pub(crate) fn run_inspect(path: &Path) -> Result<(), String> {
    let (kind, enc) = Editor::inspect_path(path).map_err(|e| e.to_string())?;
    let budget = SecurityBudget::strict_default();
    let member_count = if path.is_file() {
        fs::read(path)
            .ok()
            .and_then(|b| read_zip_entries_with_budget(&b, &budget).ok())
            .map(|v| v.len())
            .unwrap_or(0)
    } else {
        0
    };
    println!(
        "INSPECT path={} format={} encrypted={} legacy09={} zip_members={}",
        path.display(),
        kind.short_code(),
        kind.is_encrypted(),
        kind.is_legacy_09(),
        member_count
    );
    if let Some(summary) = enc {
        println!(
            "  ENCRYPTION version={} pbkdf2_iterations={} hint={:?} encrypted_members={} cleartext_members={} cipher_bytes={}",
            summary.verifier_version,
            summary.pbkdf2_iterations,
            summary.password_hint,
            summary.encrypted_members.len(),
            summary.cleartext_members.len(),
            summary.total_encrypted_bytes
        );
    } else if !kind.is_encrypted() {
        if let Ok(mut ed) = Editor::open_path(path) {
            if let Ok(cov) = ed.audit_iwa_object_coverage() {
                let top_unknown: Vec<String> = cov
                    .unknown_types
                    .iter()
                    .take(8)
                    .map(|u| format!("{}:{}", u.type_id, u.count))
                    .collect();
                println!(
                    "  IWA_COVERAGE components={} total={} known={} unknown={} coverage_pct={:.2}% unknown_types=[{}]",
                    cov.components_scanned,
                    cov.total_objects,
                    cov.known_objects,
                    cov.unknown_objects,
                    cov.coverage_pct(),
                    top_unknown.join(",")
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn run_inspect_font(path: &Path, face_idx_opt: Option<usize>) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let budget = SecurityBudget::strict_default();
    if TtcDirectory::is_ttc(&bytes) && face_idx_opt.is_none() {
        let ttc = TtcDirectory::parse(&bytes, &budget).map_err(|e| e.to_string())?;
        println!(
            "INSPECT_TTC path={} faces={}",
            path.display(),
            ttc.face_offsets.len()
        );
        for (idx, &off) in ttc.face_offsets.iter().enumerate() {
            if let Ok(dir) = SfntDirectory::parse_at(&bytes, off, &budget) {
                let ps = dir
                    .table_slice(&bytes, SfntTag::NAME)
                    .and_then(|s| NameTable::parse(s).ok())
                    .map(|n| n.postscript_name)
                    .unwrap_or_else(|| "<unnamed>".to_string());
                println!(
                    "  FACE[{:02}] offset={} flavor={:?} tables={} mask=0x{:08X} postscript={}",
                    idx,
                    off,
                    dir.flavor,
                    dir.records.len(),
                    dir.table_mask.0,
                    ps
                );
            }
        }
    }
    let idx = face_idx_opt.unwrap_or(0);
    let face = Editor::inspect_font_path(path, idx).map_err(|e| e.to_string())?;
    let mask = face.table_mask();
    println!(
        "INSPECT_FONT path={} face={} flavor={:?} postscript={:?} family={:?} upem={} glyphs={} weight={} italic={} tables={} mask=0x{:08X}",
        path.display(),
        face.face_index,
        face.flavor(),
        face.names.postscript_name,
        face.names.effective_family(),
        face.units_per_em(),
        face.num_glyphs(),
        face.weight_class(),
        face.is_italic(),
        face.directory.records.len(),
        mask.0
    );
    println!(
        "  CAPABILITIES truetype={} cff={} opentype_otl={} aat={} variable={} color={} vertical={}",
        mask.has_truetype_outlines(),
        mask.has_cff_outlines(),
        mask.has_opentype_layout(),
        mask.has_aat_layout(),
        mask.is_variable_font(),
        mask.is_color_font(),
        mask.has_vertical_metrics()
    );
    if let Some(fv) = &face.fvar {
        let axes: Vec<String> = fv
            .axes
            .iter()
            .map(|a| {
                format!(
                    "{}[{:.1}..{:.1}..{:.1}]",
                    a.tag, a.min_value, a.default_value, a.max_value
                )
            })
            .collect();
        println!(
            "  VARIATION axes={} ({}) instances={}",
            fv.axes.len(),
            axes.join(", "),
            fv.instances.len()
        );
    }
    Ok(())
}

pub(crate) fn run_inspect_image(path: &Path, full_decode: bool) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "pages" || path.is_dir() {
        let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
        let assets = ed.inspect_document_media(true).map_err(|e| e.to_string())?;
        let plan = ed.explain_media_lazy_scan(true, Vec::new());
        println!(
            "INSPECT_DOCUMENT_MEDIA path={} assets={}",
            path.display(),
            assets.len()
        );
        for (idx, a) in assets.iter().enumerate() {
            let h = &a.header;
            println!(
                "  MEDIA[{:02}] name={} bytes={} preview={} format={:?} {}x{} depth={} ch={} color={:?} alpha={} orient={:?}",
                idx,
                a.archive_key,
                a.byte_len,
                a.is_preview,
                h.format,
                h.width,
                h.height,
                h.bit_depth,
                h.color_model.channel_count(),
                h.color_model,
                h.has_alpha,
                h.orientation
            );
            if full_decode {
                let img = ed
                    .session()
                    .doc
                    .decode_media_raster(&a.archive_key, &budget)
                    .map_err(|e| e.to_string())?;
                println!(
                    "    DECODED_RGBA pixels={} rgba_bytes={} fnv1a64=0x{:016X}",
                    (img.width as u64) * (img.height as u64),
                    img.rgba.len(),
                    pgx2_image::pixel_fingerprint_fnv1a64(&img)
                );
            }
        }
        print!("{}", plan.explain(&ed.optimizer().stats));
        return Ok(());
    }
    let raw = fs::read(path).map_err(|e| e.to_string())?;
    let hdr = Editor::inspect_image_bytes(&raw).map_err(|e| e.to_string())?;
    println!(
        "INSPECT_IMAGE path={} bytes={} format={:?} {}x{} depth={} ch={} color={:?} subsampling={:?} alpha={} interlaced={} frames={} orient={:?}",
        path.display(),
        raw.len(),
        hdr.format,
        hdr.width,
        hdr.height,
        hdr.bit_depth,
        hdr.color_model.channel_count(),
        hdr.color_model,
        hdr.subsampling,
        hdr.has_alpha,
        hdr.is_progressive_or_interlaced,
        hdr.frame_count,
        hdr.orientation
    );
    if full_decode {
        let img = decode_image(&raw, &budget).map_err(|e| e.to_string())?;
        println!(
            "  DECODED_RGBA {}x{} rgba_bytes={} fnv1a64=0x{:016X}",
            img.width,
            img.height,
            img.rgba.len(),
            pgx2_image::pixel_fingerprint_fnv1a64(&img)
        );
    }
    Ok(())
}

pub(crate) fn run_inspect_drawables(path: &Path, out_svg_opt: Option<&Path>) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
    let scene = ed.inspect_drawables().map_err(|e| e.to_string())?;
    let plan = ed
        .explain_contour_wrap_plan(0, 128)
        .map_err(|e| e.to_string())?;
    println!(
        "INSPECT_DRAWABLES path={} top_level_nodes={}",
        path.display(),
        scene.nodes.len()
    );
    for (idx, n) in scene.nodes.iter().enumerate() {
        let kind_label = match &n.content {
            DrawableContent::VectorShape { path_source, .. } => match path_source {
                VectorPathSource::Preset(p) => format!("Preset({:?})", p.kind),
                VectorPathSource::CustomBezier { .. } => "CustomBezier".to_string(),
            },
            DrawableContent::ConnectionLine { curve, .. } => format!("ConnectionLine({:?})", curve),
            DrawableContent::RasterMedia(m) => format!("RasterMedia({})", m.asset_name),
            DrawableContent::Group { children } => format!("Group(children={})", children.len()),
        };
        println!(
            "  DRAWABLE[{:02}] id={} page={} z={} kind={} wrap={:?} style={}",
            idx,
            n.id.0,
            n.page_index,
            n.z_order,
            kind_label,
            n.wrap.fit_mode,
            pgx2_drawable::preview_style_summary(&n.style)
        );
    }
    print!("{}", plan.explain(&ed.optimizer().stats));
    if let Some(out_svg) = out_svg_opt {
        let setup = ed
            .session_mut()
            .doc
            .page_setup()
            .map_err(|e| e.to_string())?;
        let doc_ref = &ed.session().doc;
        let svg = render_standalone_drawable_svg(
            &scene,
            0,
            setup.page_width_pt,
            setup.page_height_pt,
            96,
            &budget,
            &|k| doc_ref.raw_media_bytes(k),
        );
        fs::write(out_svg, svg).map_err(|e| e.to_string())?;
        println!("DRAWABLES_SVG_WRITTEN path={}", out_svg.display());
    }
    Ok(())
}

pub(crate) fn run_shape_text(
    font_path: &Path,
    text: &str,
    pt_size: f32,
    out_svg_opt: Option<&Path>,
) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let face = FontFace::load_preferred_face(font_path, "Regular", &budget)
        .or_else(|_| FontFace::load_path(font_path, 0, &budget))
        .map_err(|e| e.to_string())?;
    let mut cache = ShapingWordCache::new();
    let feats = OpenTypeFeatureSet::standard_horizontal();
    let q_size = Q26Pt::from_pt_f32(pt_size);
    let shaped = TextShaper::shape_line_single_face(
        text,
        0,
        &face,
        q_size,
        &feats,
        ParagraphDirection::Auto,
        &mut cache,
    );
    println!(
        "SHAPE_TEXT font={:?} size_pt={:.1} glyphs={} total_advance_pt={:.2} base_bidi={} cache_hits={} pruned_checks={}",
        face.names.postscript_name,
        pt_size,
        shaped.glyphs.len(),
        shaped.total_advance.to_pt_f32(),
        shaped.base_bidi_level,
        shaped.word_cache_hits,
        shaped.pruned_table_checks
    );
    for (idx, g) in shaped.glyphs.iter().enumerate() {
        println!(
            "  GLYPH[{:02}] gid={} cluster_u16={}..{} adv_pt={:.2} off=({:.2},{:.2}) bidi={} lig={} mark={}",
            idx,
            g.glyph_id,
            g.cluster_utf16,
            g.cluster_utf16 + (g.cluster_utf16_len as u32),
            g.x_advance.to_pt_f32(),
            g.x_offset.to_pt_f32(),
            g.y_offset.to_pt_f32(),
            g.bidi_level,
            g.is_ligature,
            g.is_mark
        );
    }
    if let Some(out_svg) = out_svg_opt {
        let w_px = (((shaped.total_advance.to_pt_f32() + 48.0) * 96.0) / 72.0).ceil() as i32;
        let h_px = (((pt_size * 2.4 + 32.0) * 96.0) / 72.0).ceil() as i32;
        let paths = shaped.render_svg_vector_paths(
            &face,
            q_size,
            PointQ26::from_pt_f32(20.0, pt_size * 1.45 + 12.0),
            96,
            "#1f2328",
        );
        let mut svg = String::with_capacity(paths.len() + 256);
        svg.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n  <rect width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>\n",
            w_px, h_px, w_px, h_px, w_px, h_px
        ));
        svg.push_str(&paths);
        svg.push_str("</svg>\n");
        fs::write(out_svg, svg).map_err(|e| e.to_string())?;
        println!("SHAPE_SVG_WRITTEN path={}", out_svg.display());
    }
    Ok(())
}

pub(crate) fn run_encrypt(
    in_path: &Path,
    out_path: &Path,
    password: &str,
    hint: Option<&str>,
    iters: u32,
) -> Result<(), String> {
    let mut ed = Editor::open_path(in_path).map_err(|e| e.to_string())?;
    let plain_bytes = ed.flush_and_save_pages_bytes().map_err(|e| e.to_string())?;
    let seed = sha256_digest(&plain_bytes);
    let enc_bytes = ed
        .save_encrypted_pages_bytes_with_options(password, hint, iters, &seed)
        .map_err(|e| e.to_string())?;
    fs::write(out_path, &enc_bytes).map_err(|e| e.to_string())?;
    println!(
        "ENCRYPT_OK in={} out={} bytes={} iterations={}",
        in_path.display(),
        out_path.display(),
        enc_bytes.len(),
        iters
    );
    Ok(())
}

pub(crate) fn run_decrypt(in_path: &Path, out_path: &Path, password: &str) -> Result<(), String> {
    let mut ed = Editor::open_path_with_password(in_path, password).map_err(|e| e.to_string())?;
    let plain_bytes = ed.flush_and_save_pages_bytes().map_err(|e| e.to_string())?;
    fs::write(out_path, &plain_bytes).map_err(|e| e.to_string())?;
    println!(
        "DECRYPT_OK in={} out={} bytes={}",
        in_path.display(),
        out_path.display(),
        plain_bytes.len()
    );
    Ok(())
}

pub(crate) fn run_migrate_09(in_path: &Path, out_path: &Path) -> Result<(), String> {
    let mut ed = Editor::open_path(in_path).map_err(|e| e.to_string())?;
    let iwa_bytes = ed.flush_and_save_pages_bytes().map_err(|e| e.to_string())?;
    fs::write(out_path, &iwa_bytes).map_err(|e| e.to_string())?;
    println!(
        "MIGRATE_09_TO_IWA_OK in={} out={} bytes={}",
        in_path.display(),
        out_path.display(),
        iwa_bytes.len()
    );
    Ok(())
}

pub(crate) fn run_export_09(in_path: &Path, out_path: &Path) -> Result<(), String> {
    let mut ed = Editor::open_path(in_path).map_err(|e| e.to_string())?;
    let legacy_bytes = ed
        .export_pages09_zip_bytes(true)
        .map_err(|e| e.to_string())?;
    fs::write(out_path, &legacy_bytes).map_err(|e| e.to_string())?;
    println!(
        "EXPORT_IWA_TO_09_OK in={} out={} bytes={}",
        in_path.display(),
        out_path.display(),
        legacy_bytes.len()
    );
    Ok(())
}

pub(crate) fn print_roadmap() {
    let manifest = EngineCapabilityManifest::current();
    println!(
        "PGX2 Production Pure-Rust Engine v{} (ABI 0x{:08X}, active_wave={}/{})",
        manifest.engine_version,
        manifest.abi_version_hex,
        manifest.active_wave,
        manifest.total_waves
    );
    for w in &manifest.waves {
        let tag = match w.status {
            WaveStatus::Completed => "[DONE]",
            WaveStatus::Active => "[WORK]",
            WaveStatus::Planned => "[PLAN]",
        };
        println!(
            "  Wave {:02} {} target_loc~{:>6} :: {} ({})",
            w.wave,
            tag,
            w.target_cumulative_loc,
            w.title,
            w.crates.join(", ")
        );
    }
}

pub(crate) fn run_render_sample(
    sample_path: &Path,
    out_dir: &Path,
    dpi_num: u32,
) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let dpi = match dpi_num {
        72 => Dpi::Points72,
        144 => Dpi::Retina144,
        _ => Dpi::Css96,
    };
    let (reg_ttc, bld_ttc) = resolve_korean_fonts();

    let mut ed = Editor::open_path(sample_path).map_err(|e| e.to_string())?;
    if reg_ttc.exists() && bld_ttc.exists() {
        ed = ed.with_korean_system_fonts(&reg_ttc, &bld_ttc);
    }
    let stem = sample_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sample");

    let (scene, analyze) = ed.explain_analyze_layout(dpi).map_err(|e| e.to_string())?;
    let ws_svg = out_dir.join(format!("{}_workspace.svg", stem));
    fs::write(&ws_svg, scene.render_workspace_svg(dpi)).map_err(|e| e.to_string())?;

    for idx in 0..scene.pages.len() {
        if let Some(svg) = scene.render_page_svg_dpi(idx, dpi) {
            let p_svg = out_dir.join(format!("{}_page_{}.svg", stem, idx + 1));
            fs::write(p_svg, svg).map_err(|e| e.to_string())?;
        }
    }
    let md = ed.to_markdown().map_err(|e| e.to_string())?;
    fs::write(out_dir.join(format!("{}.md", stem)), md).map_err(|e| e.to_string())?;

    println!(
        "RENDER_SAMPLE_OK file={} pages={} blocks={} exec_us={}",
        stem,
        scene.pages.len(),
        scene.block_metrics.len(),
        analyze.exec_time_us
    );
    Ok(())
}

fn build_showcase_badge_png() -> Result<Vec<u8>, String> {
    let mut rgba = vec![0u8; 72 * 72 * 4];
    for y in 0..72u32 {
        let dy = (y as i32) - 36;
        for x in 0..72u32 {
            let dx = (x as i32) - 36;
            if dx * dx + dy * dy <= 32 * 32 {
                let idx = ((y * 72 + x) * 4) as usize;
                let r = (36 + (x * 160) / 72) as u8;
                let g = (110 + (y * 110) / 72) as u8;
                rgba[idx..idx + 4].copy_from_slice(&[r, g, 232, 255]);
            }
        }
    }
    RasterImage::new_rgba(72, 72, rgba)
        .map_err(|e| e.to_string())?
        .to_png_bytes()
        .map_err(|e| e.to_string())
}

pub(crate) fn run_render_showcase(
    out_pages: &Path,
    out_canvas_svg: &Path,
    out_p1_svg: &Path,
    out_p2_svg: &Path,
) -> Result<(), String> {
    let (reg_ttc, bld_ttc) = resolve_korean_fonts();
    let badge_png = build_showcase_badge_png()?;
    let diamond_style = DrawableGraphicStyle::pages_accent_blue_gradient();

    let editor = DocumentBuilder::a4_korean()
        .margins_pt(54.0, 54.0, 56.0, 56.0)
        .header_footer(
            "PGX2 Pure-Rust IWA (.pages) Engine (Image Codecs & TSDrawables)",
            "Page {page} of {pages}",
        )
        .system_korean_fonts(&reg_ttc, &bld_ttc)
        .heading1("1. 순수 Rust IWA (.pages) 엔진(pgx2) 이미지 코덱·TSDrawables·비사각형 윤곽선 둘러싸기 통합 보고서")
        .paragraph_with_footnote(
            "본 문서는 외부 크레이트 의존성과 .proto 덤프 없이 순수 안전 Rust 17개 크레이트로 확장된 pgx2 v0.7(Wave 3) 엔진이 PNG/JPEG/TIFF/GIF/BMP 래스터 코덱과 24종 TSDrawables 벡터 도형 및 비사각형 윤곽선·알파 실루엣 줄바꿈을 96 PPI 픽셀 그리드에 직접 렌더링한 결과물입니다",
            "Wave 3에서 pgx2-image(5대 래스터 코덱 + EXIF 정규화 + 64비트 AlphaMaskBitGrid)와 pgx2-drawable(24종 프리셋 + Citardauq 베지어 AABB + ContourWrapBitGrid + 맨해튼 커넥터)이 통합되었습니다.",
            " 상단 1단 표제 배너 바로 아래에서 페이지 분리 없이 2단 균등 레이아웃으로 즉시 전환됩니다.",
            TextAlignment::Justified,
        )
        .section_break_columns(
            "2단 기술 해설 섹션",
            SectionStartKind::ContinuousSamePage,
            2,
            20.0,
            true,
        )
        .floating_preset_shape(
            0,
            ParametricPresetSpec::for_kind(PresetShapeKind::Diamond),
            222.0,
            210.0,
            150.0,
            104.0,
            0.0,
            diamond_style,
            DrawableWrapSpec::contour(9.0),
            "다이아몬드 윤곽선",
        )
        .heading2("2. 비사각형 다각형 및 알파 실루엣 줄바꿈")
        .paragraph_justified(
            "페이지 중앙에 배치된 다이아몬드 벡터 도형(TSD.ShapeArchive 3005)은 Minkowski 외곽 오프셋 다각형을 256밴드 [u64; 4] ContourWrapBitGrid에 사전 슬라이싱하여 상하 꼭짓점 부근에서는 줄 폭을 넓히고 중앙 허리 부근에서는 줄 폭을 정밀하게 좁힙니다.",
        )
        .paragraph_justified(
            "실제 .pages 샘플 6종에 내장된 18개 Apple CoreGraphics JPEG(SOF0 4:2:0 + DRI=46 재시작 마커)를 정수 Loeffler IDCT로 직접 복원하며 메타데이터 조회 시에는 O(1) 헤더 프로브로 픽셀 엔트로피 디코딩을 완전히 생략합니다.",
        )
        .paragraph_justified(
            "투명 배경 PNG의 경우 64비트 워드 패킹 AlphaMaskBitGrid 위에서 TZCNT/LZCNT 명령으로 스캔라인 불투명 경계를 O(1)에 추출하고 마칭 스퀘어와 Ramer-Douglas-Peucker 단순화로 텍스트 둘러싸기 다각형을 자동 합성합니다.",
        )
        .heading2("3. 지연 미디어 프루닝 및 벡터 클리핑")
        .paragraph_justified(
            "pgx2-query 옵티마이저는 MediaHeaderLazyMetadataScan과 ContourWrapBitGridPlan 물리 연산자를 통해 보이지 않는 대용량 이미지의 IDCT/DEFLATE 해제를 건너뛰고 다각형 교차 연산을 O(1) 밴드 조회로 대체합니다.",
        )
        .rich_paragraph(vec![
            Span::bold("전 세대 포맷 및 미디어 호환성: "),
            Span::plain("구형 Pages '09 번들과 암호화 .iwpv2 아카이브, Base64 Data-URI 래스터 및 벡터 클리핑 SVG 렌더링을 "),
            Span::link("적합성 테스트 스위트", "https://github.com/AquilaXk/pgx2"),
            Span::plain("에서 전수 검증합니다."),
        ])
        .section_break_columns(
            "하단 1단 종합 지표 섹션",
            SectionStartKind::ContinuousSamePage,
            1,
            0.0,
            false,
        )
        .callout(
            "v0.7 Wave 3 핵심 아키텍처 요약",
            "17개 순수 Rust 크레이트 체제로 확장되어 PNG/JPEG/TIFF/GIF/BMP 코덱, 64비트 알파 실루엣 비트그리드, 24종 애플 프리셋 도형, 맨해튼 자동 라우팅 커넥터, 비사각형 윤곽선 줄바꿈이 단일 퍼사드로 통합되었습니다.",
        )
        .heading2("4. 서브시스템 실측 요약표 및 2페이지 연장 검증")
        .table(3, |t| {
            t.name("서브시스템 실측 요약표")
                .column_widths_pt(&[135.0, 232.0, 120.0])
                .row_height_pt(24.0)
                .header_row(&[
                    ("크레이트 계층", CellAlign::Auto),
                    ("핵심 비트·미디어·도형·쿼리 메커니즘", CellAlign::Auto),
                    ("실측 지표", CellAlign::Right),
                ]);
            for &(c0, c1, c2) in &[
                ("pgx2-image", "PNG/JPEG(DRI)/TIFF/GIF/BMP + 64비트 알파 그리드", "18개 실측 JPEG"),
                ("pgx2-drawable", "24종 프리셋 + Citardauq 베지어 + 윤곽선 줄바꿈", "다중 현 분할"),
                ("pgx2-font", "64비트 테이블 마스크 + 2048비트 cmap + CID-CFF", "macOS 전 서체"),
                ("pgx2-shaping", "GSUB 1..8 + GPOS 1..9 + BiDi + 2048 단어 캐시", "고속 어절 재사용"),
                ("pgx2-contracts", "PgMicroPt(1/7200in) + PGX2-B001..B011 예산", "폭탄 사전 차단"),
                ("pgx2-crypto", "Midstate PBKDF2-SHA1 + T-table AES + .iwpv2", "1.9x 키 유도 가속"),
                ("pgx2-legacy09", "SWAR LZ77 gzip + XmlArena + 미디어/도형 브리지", "전 샘플 호환"),
                ("pgx2-container", "Slice-by-4 CRC-32 + 64비트 버퍼 DEFLATE", "9x+ 가속"),
                ("pgx2-model", "다단 + 부동 도형 + 미디어/TSDrawables 통합", "실제 샘플 6종"),
                ("pgx2-query", "MediaHeaderLazyScan + ContourWrapBitGridPlan", "지연 디코드"),
            ] {
                t.row_cells(vec![
                    TableCell::text(c0),
                    TableCell::text(c1),
                    TableCell::from_value(
                        CellValue::Text(c2.to_string()),
                        CellAlign::Right,
                        1,
                        1,
                        true,
                        false,
                    ),
                ]);
            }
        })
        .floating_masked_image(
            1,
            "Data/wave3-badge.png",
            badge_png,
            452.0,
            438.0,
            88.0,
            88.0,
            Some(ImageMaskSpec {
                crop_norm_rect: RectF32::from_xywh(0.0, 0.0, 1.0, 1.0),
                mask_shape: VectorPathSource::Preset(ParametricPresetSpec::for_kind(
                    PresetShapeKind::Ellipse,
                )),
            }),
            DrawableWrapSpec::alpha_channel(8.0, 16),
        )
        .paragraph_justified(
            "2페이지에서는 다중 페이지 표의 머리글 자동 반복 직후 이어지는 본문 문단이 우측 원형 마스크 PNG 배지의 알파 실루엣과 만나 가용 폭으로 자동 줄바꿈됩니다. 벡터 마스크 이미지와 다중 페이지 표, 번호 매기기 목록, 하단 각주가 한 문서 안에서 충돌 없이 공존합니다.",
        )
        .numbered_list(
            1,
            &[
                "1단계: 컨테이너·폰트·래스터 헤더 O(1) 프로브(.iwpv2, Pages '09, TTC/OTF, PNG/JPEG/TIFF/GIF/BMP)",
                "2단계: OpenType/AAT 하이브리드 조판 및 TSDrawables 베지어·Minkowski 오프셋 다각형 합성",
                "3단계: [u64; 4] 윤곽선·알파 비트그리드 줄바꿈 및 72 / 96 / 144 PPI 정수 픽셀·Data-URI SVG 출력",
            ],
        )
        .paragraph_with_footnote(
            "2페이지 하단 각주 역시 알파 실루엣 둘러싸기가 적용된 본문과 동일한 페이지 하단에 고정점 예약 방식으로 배치됩니다",
            "2페이지 각주 검증: 래스터 Data-URI 임베딩, 암호화 왕복 및 Pages '09 마이그레이션 이후에도 하단 각주 구분선이 유지됩니다.",
            " 모든 저장 결과는 표준 .pages 아카이브로 무손실 직렬화됩니다.",
            TextAlignment::Justified,
        )
        .build_editor()
        .map_err(|e| e.to_string())?;

    let saved_pages = editor.save_pages_bytes().map_err(|e| e.to_string())?;
    fs::write(out_pages, &saved_pages).map_err(|e| e.to_string())?;
    let mut reopened = Editor::open_bytes(&saved_pages)
        .map_err(|e| e.to_string())?
        .with_korean_system_fonts(&reg_ttc, &bld_ttc);
    let (scene, report) = reopened
        .explain_analyze_layout(Dpi::Css96)
        .map_err(|e| e.to_string())?;

    print!("{}", report.format_tree(&reopened.optimizer().stats));
    let media_plan =
        reopened.explain_media_lazy_scan(false, vec!["Data/wave3-badge.png".to_string()]);
    print!("{}", media_plan.explain(&reopened.optimizer().stats));
    if let Ok(cplan) = reopened.explain_contour_wrap_plan(0, 128) {
        print!("{}", cplan.explain(&reopened.optimizer().stats));
    }

    fs::write(out_canvas_svg, scene.render_workspace_svg(Dpi::Css96)).map_err(|e| e.to_string())?;
    if let Some(s1) = scene.render_page_svg_dpi(0, Dpi::Css96) {
        fs::write(out_p1_svg, s1).map_err(|e| e.to_string())?;
    }
    if let Some(s2) = scene.render_page_svg_dpi(1, Dpi::Css96) {
        fs::write(out_p2_svg, s2).map_err(|e| e.to_string())?;
    }
    let draw_count = reopened
        .inspect_drawables()
        .map(|d| d.nodes.len())
        .unwrap_or(0);
    println!(
        "SHOWCASE_OK pages={} sections={} drawables={} saved_bytes={} memo_hits={} word_cache_hits={}",
        scene.pages.len(),
        reopened.session_mut().doc.sections().map(|v| v.len()).unwrap_or(0),
        draw_count,
        saved_pages.len(),
        reopened.optimizer().memo_cache.hits,
        reopened.optimizer().memo_cache.word_cache.hits
    );
    Ok(())
}

pub(crate) fn run_export_docx_cmd(
    in_p: &Path,
    out_p: &Path,
    title: Option<&str>,
) -> Result<(), String> {
    let mut ed = Editor::open_path(in_p).map_err(|e| e.to_string())?;
    let (bytes, stats) = ed.export_docx_bytes(title).map_err(|e| e.to_string())?;
    fs::write(out_p, &bytes).map_err(|e| e.to_string())?;
    println!(
        "DOCX_EXPORT_OK out={} bytes={} paragraphs={} tables={} equations={} footnotes={}",
        out_p.display(),
        bytes.len(),
        stats.paragraph_count,
        stats.table_count,
        stats.equation_count,
        stats.footnote_count
    );
    Ok(())
}

pub(crate) fn run_import_docx_cmd(in_p: &Path, out_p: &Path) -> Result<(), String> {
    let raw = fs::read(in_p).map_err(|e| e.to_string())?;
    let mut ed = Editor::import_docx_bytes(&raw).map_err(|e| e.to_string())?;
    let saved = ed.flush_and_save_pages_bytes().map_err(|e| e.to_string())?;
    fs::write(out_p, &saved).map_err(|e| e.to_string())?;
    println!(
        "DOCX_IMPORT_OK out={} bytes={}",
        out_p.display(),
        saved.len()
    );
    Ok(())
}

pub(crate) fn run_export_html_cmd(
    in_p: &Path,
    out_p: &Path,
    title: Option<&str>,
) -> Result<(), String> {
    let mut ed = Editor::open_path(in_p).map_err(|e| e.to_string())?;
    let (html, stats) = ed.export_html5(title).map_err(|e| e.to_string())?;
    fs::write(out_p, html.as_bytes()).map_err(|e| e.to_string())?;
    println!(
        "HTML5_EXPORT_OK out={} bytes={} blocks={} charts={} mathml={}",
        out_p.display(),
        html.len(),
        stats.paragraph_count,
        stats.svg_chart_count,
        stats.mathml_equation_count
    );
    Ok(())
}

pub(crate) fn run_import_html_cmd(in_p: &Path, out_p: &Path) -> Result<(), String> {
    let html = fs::read_to_string(in_p).map_err(|e| e.to_string())?;
    let mut ed = Editor::import_html5(&html).map_err(|e| e.to_string())?;
    let saved = ed.flush_and_save_pages_bytes().map_err(|e| e.to_string())?;
    fs::write(out_p, &saved).map_err(|e| e.to_string())?;
    println!(
        "HTML5_IMPORT_OK out={} bytes={}",
        out_p.display(),
        saved.len()
    );
    Ok(())
}

pub(crate) fn run_export_epub_cmd(
    in_p: &Path,
    out_p: &Path,
    title: Option<&str>,
) -> Result<(), String> {
    let mut ed = Editor::open_path(in_p).map_err(|e| e.to_string())?;
    let (bytes, stats) = ed.export_epub3_bytes(title).map_err(|e| e.to_string())?;
    fs::write(out_p, &bytes).map_err(|e| e.to_string())?;
    println!(
        "EPUB3_EXPORT_OK out={} bytes={} chapters={} media={}",
        out_p.display(),
        bytes.len(),
        stats.chapter_count,
        stats.toc_entry_count
    );
    Ok(())
}

pub(crate) fn run_import_epub_cmd(in_p: &Path, out_p: &Path) -> Result<(), String> {
    let raw = fs::read(in_p).map_err(|e| e.to_string())?;
    let mut ed = Editor::import_epub3_bytes(&raw).map_err(|e| e.to_string())?;
    let saved = ed.flush_and_save_pages_bytes().map_err(|e| e.to_string())?;
    fs::write(out_p, &saved).map_err(|e| e.to_string())?;
    println!(
        "EPUB3_IMPORT_OK out={} bytes={}",
        out_p.display(),
        saved.len()
    );
    Ok(())
}

pub(crate) fn run_query_corpus_cmd(dir_p: &Path, query: &str, top_k: usize) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let mut files = Vec::new();
    collect_files(dir_p, &mut files).map_err(|e| e.to_string())?;
    files.sort();
    let mut index = pgx2_query::BlockMaxWandCorpusIndex::new();
    let mut anchor_ed: Option<Editor> = None;
    for f in &files {
        if f.extension().and_then(|e| e.to_str()) == Some("pages") {
            if let Ok(ed) = Editor::open_path(f) {
                let name = f
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("doc.pages");
                let _ =
                    index.index_text_document(name, name, &ed.session().snapshot().text, &budget);
                if anchor_ed.is_none() {
                    anchor_ed = Some(ed);
                }
            }
        }
    }
    let mut ed = match anchor_ed {
        Some(e) => e,
        None => DocumentBuilder::a4_korean()
            .paragraph("empty")
            .build_editor()
            .map_err(|e| e.to_string())?,
    };
    let (hits, metrics, _) = ed.search_corpus_block_max_wand(&mut index, query, top_k);
    println!(
        "QUERY_CORPUS_OK docs={} hits={} blocks_skipped={} full_evals={}",
        metrics.total_docs,
        hits.len(),
        metrics.blocks_skipped_by_upper_bound,
        metrics.full_bm25_evaluations
    );
    for (rank, h) in hits.iter().enumerate() {
        println!(
            "  HIT[{}] uri={} bm25={:.4}",
            rank + 1,
            h.doc_key,
            h.score_bm25
        );
    }
    Ok(())
}

pub(crate) fn run_compile_wasm_cmds(in_p: &Path, out_p: Option<&Path>) -> Result<(), String> {
    let mut ed = Editor::open_path(in_p).map_err(|e| e.to_string())?;
    let (scene, _) = ed.layout(Dpi::Css96).map_err(|e| e.to_string())?;
    let Some(page) = scene.pages.first() else {
        return Err("document produced 0 pages".to_string());
    };
    let compiled = pgx2_wasm::compile_full_page_wasm_commands(page, 96);
    let stats =
        pgx2_wasm::replay_wasm_command_stream(&compiled.bytes).map_err(|e| e.to_string())?;
    if let Some(dst) = out_p {
        fs::write(dst, &compiled.bytes).map_err(|e| e.to_string())?;
    }
    println!(
        "WASM_CMDS_OK bytes={} ops={} text_runs={} vector_ops={} fnv1a64=0x{:016X}",
        compiled.bytes.len(),
        stats.op_count,
        stats.text_runs,
        stats.vector_ops,
        stats.checksum_fnv1a64
    );
    Ok(())
}

pub(crate) fn run_diff_cmd(a: &Path, b_opt: Option<&Path>, dpi_num: u16) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    if let Some(b) = b_opt {
        let mut ed_a = Editor::open_path(a).map_err(|e| e.to_string())?;
        let mut ed_b = Editor::open_path(b).map_err(|e| e.to_string())?;
        let txt_a = ed_a.session().snapshot().text.clone();
        let txt_b = ed_b.session().snapshot().text.clone();
        let lines_a: Vec<&str> = txt_a.lines().collect();
        let lines_b: Vec<&str> = txt_b.lines().collect();
        let tables_a = ed_a
            .session_mut()
            .doc
            .tables()
            .map(|t| t.len())
            .unwrap_or(0);
        let tables_b = ed_b
            .session_mut()
            .doc
            .tables()
            .map(|t| t.len())
            .unwrap_or(0);
        let fns_a = ed_a
            .session_mut()
            .doc
            .footnotes()
            .map(|f| f.len())
            .unwrap_or(0);
        let fns_b = ed_b
            .session_mut()
            .doc
            .footnotes()
            .map(|f| f.len())
            .unwrap_or(0);
        let diff_lines = lines_a
            .iter()
            .zip(lines_b.iter())
            .filter(|(x, y)| x != y)
            .count()
            + lines_a.len().abs_diff(lines_b.len());
        println!(
            "SEMANTIC_DIFF_OK a={} b={} text_equal={} diff_lines={} lines=({},{}) tables=({},{}) footnotes=({},{})",
            a.display(),
            b.display(),
            txt_a == txt_b,
            diff_lines,
            lines_a.len(),
            lines_b.len(),
            tables_a,
            tables_b,
            fns_a,
            fns_b
        );
        return Ok(());
    }

    let mut ed = Editor::open_path(a).map_err(|e| e.to_string())?;
    let dpi = map_cli_dpi(dpi_num);
    let (png_bytes, _) = ed
        .render_page_png_bytes(0, dpi)
        .map_err(|e| e.to_string())?;
    let gen_img = pgx2_image::decode_png(&png_bytes, &budget).map_err(|e| format!("{:?}", e))?;
    let raw_archive = if a.is_dir() {
        let p = a.join("preview.jpg");
        fs::read(&p).map_err(|e| format!("missing preview.jpg in bundle: {}", e))?
    } else {
        let arch = fs::read(a).map_err(|e| e.to_string())?;
        Editor::extract_quicklook_thumbnail_bytes(&arch, &budget)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "archive has no embedded preview.jpg".to_string())?
    };
    let ref_img = decode_image(&raw_archive, &budget).map_err(|e| format!("{:?}", e))?;
    let m = pgx2_raster::compute_visual_parity_metrics(&gen_img, &ref_img);
    println!(
        "VISUAL_DIFF_OK file={} px={}x{} SSIM8={:.4} fgSSIM8={:.4} within16={:.2}% fg_within16={:.2}% MAE={:.2} RMSE={:.2} InkIoU={:.4} ink=({}/{})",
        a.display(),
        m.width,
        m.height,
        m.window_ssim_8x8,
        m.fg_window_ssim_8x8,
        m.within16_pct,
        m.fg_within16_pct,
        m.mae_rgb,
        m.rmse_rgb,
        m.ink_iou,
        m.gen_ink_pixels,
        m.ref_ink_pixels
    );
    Ok(())
}

pub(crate) fn run_explain_query_cmd(
    dir_p: &Path,
    query: &str,
    goal: pgx2_query::OptimizationGoal,
    top_k: usize,
    conjunctive: bool,
) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let mut files = Vec::new();
    collect_files(dir_p, &mut files).map_err(|e| e.to_string())?;
    files.sort();
    let mut index = pgx2_query::BlockMaxWandCorpusIndex::new();
    for f in &files {
        if f.extension().and_then(|e| e.to_str()) == Some("pages") && f.is_file() {
            if let Ok(mut ed) = Editor::open_path(f) {
                let key = f
                    .strip_prefix(dir_p)
                    .unwrap_or(f)
                    .to_string_lossy()
                    .to_string();
                let _ = index.index_pages_document(&key, &mut ed.session_mut().doc, &budget);
            }
        }
    }
    let cost_model = match goal {
        pgx2_query::OptimizationGoal::MinimizeLatency => pgx2_query::CostModel::low_latency(),
        pgx2_query::OptimizationGoal::MinimizeMemory => pgx2_query::CostModel::low_memory(),
        pgx2_query::OptimizationGoal::Balanced { .. } => pgx2_query::CostModel::default(),
        _ => pgx2_query::CostModel::default(),
    };
    let planner = pgx2_query::CostBasedQueryPlanner::new(cost_model);
    let plan = planner.plan(&index, query, None, top_k, conjunctive);
    print!("{}", plan.explain());
    let t0 = Instant::now();
    let (hits, stats) = planner.execute(&mut index, &plan);
    let elapsed_us = t0.elapsed().as_micros();
    println!(
        "EXPLAIN_QUERY_EXEC strategy={} docs_scanned={} bloom_candidates={} hits={} elapsed_us={}",
        plan.strategy.as_str(),
        stats.docs_scanned,
        stats.bloom_candidates,
        stats.hits_returned,
        elapsed_us
    );
    for (rank, h) in hits.iter().enumerate() {
        println!(
            "  HIT[{}] key={} bm25={:.4} matched_terms={}",
            rank + 1,
            h.doc_key,
            h.score_bm25,
            h.matched_terms
        );
    }
    Ok(())
}
