#![forbid(unsafe_code)]

//! Parity CLI commands: `init-sample`, `roundtrip`, `validate`, `render-diff`, and `bench --json`.

use pgx2::prelude::*;
use pgx2::{build_sample_pages_bytes, RasterImage};
use pgx2_image::{compute_psnr_rgba_db, decode_png};
use pgx2_raster::{compute_visual_parity_metrics, resize_rgba_bilinear};
use std::fs;
use std::path::Path;
use std::time::Instant;

/// Builds a clean-room multi-feature `.pages` archive compatible with Apple Pages 14.5 reopen.
fn build_pages_native_sample_bytes() -> Result<Vec<u8>, String> {
    let mut editor = DocumentBuilder::a4_korean()
        .margins_pt(54.0, 54.0, 56.0, 56.0)
        .header_footer("pgx2 IWA (.pages) Sample Report", "Page {page} / {pages}")
        .heading1("pgx2 Quarterly Architecture & Typesetting Sample")
        .paragraph_with_footnote(
            "This clean-room sample exercises pure-Rust IWA (.pages) archive serialization, multilingual typography (한글, English, and emoji ✨), callout boxes, footnotes, and structured lists",
            "Generated deterministically by pgx2-cli init-sample with zero external dependencies.",
            " across native macOS Pages.app, CLI, and WebAssembly runtimes.",
            TextAlignment::Justified,
        )
        .callout(
            "Deterministic Engine Guarantees",
            "Zero external crates, #![forbid(unsafe_code)], schema-free Protocol Buffers v2 wire preservation, and 0-LSB Native-to-WASM pixel parity.",
        )
        .heading2("1. Native IWA Archive & Stylesheet Compatibility")
        .paragraph(
            "Clean-room packages emit canonical TSP.PackageMetadata, TP.ThemeArchive, TSS.StylesheetArchive, and TSWP.StorageArchive structures that reopen natively in Apple Pages 14.5 without error dialogs.",
        )
        .heading2("2. Multilingual & Structured Lists")
        .paragraph(
            "한글 조판(Kinsoku 줄바꿈), English kerning, and structured outline lists stay deterministic across platforms.",
        )
        .numbered_list(
            1,
            &[
                "Parse & validate container bounds via SecurityBudget.",
                "Paginate multilingual paragraphs, footnotes, and lists in fixed-point Q26.6.",
                "Rasterize 4x4 POPCNT subpixel RGBA8 frames or emit ISO 32000-1 PDF 1.7.",
            ],
        )
        .bullet_list(&[
            "Lossless IWA wire round-trip preservation",
            "Cross-format export to PDF 1.7, DOCX, HTML5, and EPUB 3.3",
        ])
        .build_editor()
        .map_err(|e| e.to_string())?;
    editor
        .flush_and_save_pages_bytes()
        .map_err(|e| e.to_string())
}

/// Generates a deterministic multi-feature synthetic `.pages` document and writes it to `out_path`.
pub(crate) fn run_init_sample(out_path: &Path) -> Result<(), String> {
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let bytes = build_pages_native_sample_bytes()?;
    let mut verify_ed = Editor::open_bytes(&bytes).map_err(|e| e.to_string())?;
    let (scene, _) = verify_ed.layout(Dpi::Css96).map_err(|e| e.to_string())?;
    fs::write(out_path, &bytes).map_err(|e| e.to_string())?;
    println!(
        "INIT_SAMPLE_OK out={} bytes={} pages={}",
        out_path.display(),
        bytes.len(),
        scene.pages.len()
    );
    Ok(())
}

/// Opens a `.pages` archive, flushes and re-serializes it losslessly to `out_path`.
pub(crate) fn run_roundtrip(in_path: &Path, out_path: &Path) -> Result<(), String> {
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let mut ed = Editor::open_path(in_path).map_err(|e| e.to_string())?;
    let bytes = ed.flush_and_save_pages_bytes().map_err(|e| e.to_string())?;
    fs::write(out_path, &bytes).map_err(|e| e.to_string())?;
    println!(
        "ROUNDTRIP_OK in={} out={} bytes={}",
        in_path.display(),
        out_path.display(),
        bytes.len()
    );
    Ok(())
}

/// Validates container bounds, archive structure, layout pagination, tables, charts, and equations.
pub(crate) fn run_validate(in_path: &Path, strict: bool, emit_json: bool) -> Result<(), String> {
    let (kind, enc) = Editor::inspect_path(in_path).map_err(|e| e.to_string())?;
    if kind.is_encrypted() {
        let iters = enc.as_ref().map(|e| e.pbkdf2_iterations).unwrap_or(0);
        if emit_json {
            println!(
                "{{\"valid\":true,\"encrypted\":true,\"format\":\"{}\",\"pbkdf2Iterations\":{}}}",
                kind.short_code(),
                iters
            );
        } else {
            println!(
                "VALIDATE_OK file={} format={} encrypted=true pbkdf2_iterations={}",
                in_path.display(),
                kind.short_code(),
                iters
            );
        }
        return Ok(());
    }

    let mut ed = Editor::open_path(in_path).map_err(|e| e.to_string())?;
    let (scene, _) = ed.layout(Dpi::Css96).map_err(|e| e.to_string())?;
    let tables = ed.inspect_tables(true).map_err(|e| e.to_string())?;
    let charts = ed.inspect_charts(true).map_err(|e| e.to_string())?;
    let equations = ed.inspect_equations().map_err(|e| e.to_string())?;
    let iwa_cov = ed.audit_iwa_object_coverage().map_err(|e| e.to_string())?;
    let text_chars = ed.session().snapshot().text.chars().count();

    if strict && scene.pages.is_empty() {
        return Err("strict validation failed: document produced 0 pages".to_string());
    }

    if emit_json {
        println!(
            "{{\"valid\":true,\"encrypted\":false,\"format\":\"{}\",\"pages\":{},\"chars\":{},\"tables\":{},\"charts\":{},\"equations\":{},\"iwaTotalObjects\":{},\"iwaKnownObjects\":{},\"iwaUnknownObjects\":{},\"iwaUnknownTypeKinds\":{},\"iwaCoveragePct\":{:.2}}}",
            kind.short_code(),
            scene.pages.len(),
            text_chars,
            tables.table_count,
            charts.chart_count,
            equations.equation_count,
            iwa_cov.total_objects,
            iwa_cov.known_objects,
            iwa_cov.unknown_objects,
            iwa_cov.unknown_types.len(),
            iwa_cov.coverage_pct()
        );
    } else {
        println!(
            "VALIDATE_OK file={} format={} pages={} chars={} tables={} charts={} equations={} iwa_known={}/{} ({:.1}%)",
            in_path.display(),
            kind.short_code(),
            scene.pages.len(),
            text_chars,
            tables.table_count,
            charts.chart_count,
            equations.equation_count,
            iwa_cov.known_objects,
            iwa_cov.total_objects,
            iwa_cov.coverage_pct()
        );
    }
    Ok(())
}

/// Compares two PNG images pixel-by-pixel, emitting JSON metrics, optional visual diff PNG,
/// and returning `EXIT:2` when `mismatch_percent` exceeds `threshold`.
pub(crate) fn run_render_diff(
    a_path: &Path,
    b_path: &Path,
    threshold_opt: Option<f64>,
    diff_out_opt: Option<&Path>,
) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let raw_a = fs::read(a_path).map_err(|e| format!("read {}: {}", a_path.display(), e))?;
    let raw_b = fs::read(b_path).map_err(|e| format!("read {}: {}", b_path.display(), e))?;
    let img_a = decode_png(&raw_a, &budget).map_err(|e| format!("decode a.png: {:?}", e))?;
    let img_b_raw = decode_png(&raw_b, &budget).map_err(|e| format!("decode b.png: {:?}", e))?;
    let dimensions_matched = img_b_raw.width == img_a.width && img_b_raw.height == img_a.height;
    let resampled = !dimensions_matched;
    let img_b = if resampled {
        eprintln!(
            "WARNING: render-diff dimension mismatch ({}x{} vs {}x{}); resampled second image bilinearly",
            img_a.width, img_a.height, img_b_raw.width, img_b_raw.height
        );
        resize_rgba_bilinear(&img_b_raw, img_a.width, img_a.height)
    } else {
        img_b_raw
    };

    let m = compute_visual_parity_metrics(&img_a, &img_b);
    let psnr = compute_psnr_rgba_db(&img_a.rgba, &img_b.rgba, false);
    let psnr_finite = if psnr.is_finite() { psnr } else { 99.99 };

    let total_pixels = ((img_a.width as usize) * (img_a.height as usize)).max(1);
    let mut mismatched_pixels = 0usize;
    let mut exact_mismatched_pixels = 0usize;
    let mut diff_rgba = if diff_out_opt.is_some() {
        vec![0u8; total_pixels * 4]
    } else {
        Vec::new()
    };

    for idx in 0..total_pixels {
        let base = idx * 4;
        let dr = (img_a.rgba[base] as i32 - img_b.rgba[base] as i32).abs();
        let dg = (img_a.rgba[base + 1] as i32 - img_b.rgba[base + 1] as i32).abs();
        let db = (img_a.rgba[base + 2] as i32 - img_b.rgba[base + 2] as i32).abs();
        let da = (img_a.rgba[base + 3] as i32 - img_b.rgba[base + 3] as i32).abs();
        let max_d = dr.max(dg).max(db).max(da);
        if max_d > 0 {
            exact_mismatched_pixels += 1;
        }
        if max_d > 2 {
            mismatched_pixels += 1;
        }
        if !diff_rgba.is_empty() {
            if max_d > 2 {
                let amp = (max_d * 4).clamp(96, 255) as u8;
                diff_rgba[base] = 255;
                diff_rgba[base + 1] = 255u8.saturating_sub(amp);
                diff_rgba[base + 2] = 64;
                diff_rgba[base + 3] = 255;
            } else {
                let luma = ((img_a.rgba[base] as u32 * 77
                    + img_a.rgba[base + 1] as u32 * 150
                    + img_a.rgba[base + 2] as u32 * 29)
                    >> 8) as u8;
                let faded = 180u8.saturating_add(luma / 4);
                diff_rgba[base] = faded;
                diff_rgba[base + 1] = faded;
                diff_rgba[base + 2] = faded;
                diff_rgba[base + 3] = 255;
            }
        }
    }

    if let Some(out_p) = diff_out_opt {
        if let Some(parent) = out_p.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let diff_img = RasterImage::new_rgba(img_a.width, img_a.height, diff_rgba)
            .map_err(|e| format!("{:?}", e))?;
        let png = diff_img.to_png_bytes().map_err(|e| format!("{:?}", e))?;
        fs::write(out_p, &png).map_err(|e| e.to_string())?;
    }

    let mismatch_percent = (mismatched_pixels as f64) * 100.0 / (total_pixels as f64);
    let exact_mismatch_percent = (exact_mismatched_pixels as f64) * 100.0 / (total_pixels as f64);
    let exact_match_percent = 100.0 - exact_mismatch_percent;
    let threshold = threshold_opt.unwrap_or(2.0);
    let passed = mismatch_percent <= threshold;

    println!(
        "{{\"report\":{{\"width\":{},\"height\":{},\"dimensions_matched\":{},\"resampled\":{},\"total_pixels\":{},\"mismatched_pixels\":{},\"mismatch_percent\":{:.4},\"exact_mismatched_pixels\":{},\"exact_mismatch_percent\":{:.4},\"exact_match_percent\":{:.4},\"mae\":{:.4},\"rmse\":{:.4},\"psnr\":{:.4},\"ssim_approx\":{:.6},\"within16_pct\":{:.4}}},\"threshold\":{:.4},\"passed\":{}}}",
        img_a.width,
        img_a.height,
        dimensions_matched,
        resampled,
        total_pixels,
        mismatched_pixels,
        mismatch_percent,
        exact_mismatched_pixels,
        exact_mismatch_percent,
        exact_match_percent,
        m.mae_rgb,
        m.rmse_rgb,
        psnr_finite,
        m.window_ssim_8x8,
        m.within16_pct,
        threshold,
        passed
    );

    if threshold_opt.is_some() && !passed {
        return Err("EXIT:2".to_string());
    }
    Ok(())
}

fn median_us(samples: &mut [u128]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_unstable();
    let mid = samples.len() / 2;
    if samples.len() % 2 == 1 {
        samples[mid] as f64
    } else {
        ((samples[mid - 1] + samples[mid]) as f64) * 0.5
    }
}

/// Runs deterministic end-to-end benchmarks with 1 warm-up pass and median-of-N timings.
pub(crate) fn run_bench_json(in_opt: Option<&Path>, iterations: usize) -> Result<(), String> {
    let iters = iterations.clamp(1, 50);
    let sample_bytes = match in_opt {
        Some(p) => fs::read(p).map_err(|e| e.to_string())?,
        None => build_sample_pages_bytes().map_err(|e| e.to_string())?,
    };
    let budget = SecurityBudget::strict_default();

    let _ = Editor::open_bytes_with_budget(&sample_bytes, &budget).map_err(|e| e.to_string())?;
    let mut parse_samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let _ =
            Editor::open_bytes_with_budget(&sample_bytes, &budget).map_err(|e| e.to_string())?;
        parse_samples.push(t0.elapsed().as_micros());
    }
    let parse_med_us = median_us(&mut parse_samples);

    let mut ed =
        Editor::open_bytes_with_budget(&sample_bytes, &budget).map_err(|e| e.to_string())?;
    let (warm_scene, _) = ed.layout(Dpi::Css96).map_err(|e| e.to_string())?;
    let mut page_count = warm_scene.pages.len();
    let mut layout_samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let (scene, _) = ed.layout(Dpi::Css96).map_err(|e| e.to_string())?;
        page_count = scene.pages.len();
        layout_samples.push(t0.elapsed().as_micros());
    }
    let layout_med_us = median_us(&mut layout_samples);

    let mut index = pgx2_query::BlockMaxWandCorpusIndex::new();
    let _ = index.index_pages_document("sample.pages", &mut ed.session_mut().doc, &budget);
    let (warm_hits, _, _) = ed.search_corpus_block_max_wand(&mut index, "Quarterly", 5);
    let mut query_hits = warm_hits.len();
    let mut query_samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let (hits, _, _) = ed.search_corpus_block_max_wand(&mut index, "Quarterly", 5);
        query_hits = hits.len();
        query_samples.push(t0.elapsed().as_micros());
    }
    let query_med_us = median_us(&mut query_samples);

    let (warm_png, _) = ed
        .render_page_png_bytes(0, Dpi::Css96)
        .map_err(|e| e.to_string())?;
    let mut png_bytes = warm_png.len();
    let mut png_samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let (png, _) = ed
            .render_page_png_bytes(0, Dpi::Css96)
            .map_err(|e| e.to_string())?;
        png_bytes = png.len();
        png_samples.push(t0.elapsed().as_micros());
    }
    let png_med_us = median_us(&mut png_samples);

    let (warm_pdf, _, _) = ed
        .export_pdf_bytes(Some("PGX2 Benchmark"))
        .map_err(|e| e.to_string())?;
    let mut pdf_bytes = warm_pdf.len();
    let mut pdf_samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let (pdf, _, _) = ed
            .export_pdf_bytes(Some("PGX2 Benchmark"))
            .map_err(|e| e.to_string())?;
        pdf_bytes = pdf.len();
        pdf_samples.push(t0.elapsed().as_micros());
    }
    let pdf_med_us = median_us(&mut pdf_samples);

    let (warm_docx, _) = ed
        .export_docx_bytes(Some("PGX2 Benchmark"))
        .map_err(|e| e.to_string())?;
    let mut docx_bytes = warm_docx.len();
    let mut docx_samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let (docx, _) = ed
            .export_docx_bytes(Some("PGX2 Benchmark"))
            .map_err(|e| e.to_string())?;
        docx_bytes = docx.len();
        docx_samples.push(t0.elapsed().as_micros());
    }
    let docx_med_us = median_us(&mut docx_samples);

    let (warm_html, _) = ed
        .export_html5(Some("PGX2 Benchmark"))
        .map_err(|e| e.to_string())?;
    let mut html_bytes = warm_html.len();
    let mut html_samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let (html, _) = ed
            .export_html5(Some("PGX2 Benchmark"))
            .map_err(|e| e.to_string())?;
        html_bytes = html.len();
        html_samples.push(t0.elapsed().as_micros());
    }
    let html_med_us = median_us(&mut html_samples);

    println!(
        "{{\"fileBytes\":{},\"pages\":{},\"iterations\":{},\"warmup\":1,\"statistic\":\"median\",\"parse\":{{\"avgUs\":{:.2},\"medianUs\":{:.2},\"avgMs\":{:.3}}},\"layout\":{{\"avgUs\":{:.2},\"medianUs\":{:.2},\"avgMs\":{:.3}}},\"query\":{{\"avgUs\":{:.2},\"medianUs\":{:.2},\"hits\":{}}},\"export\":{{\"png96dpi\":{{\"avgUs\":{:.2},\"medianUs\":{:.2},\"avgMs\":{:.3},\"bytes\":{}}},\"pdf\":{{\"avgUs\":{:.2},\"medianUs\":{:.2},\"avgMs\":{:.3},\"bytes\":{}}},\"docx\":{{\"avgUs\":{:.2},\"medianUs\":{:.2},\"avgMs\":{:.3},\"bytes\":{}}},\"html5\":{{\"avgUs\":{:.2},\"medianUs\":{:.2},\"avgMs\":{:.3},\"bytes\":{}}}}}}}",
        sample_bytes.len(),
        page_count,
        iters,
        parse_med_us,
        parse_med_us,
        parse_med_us / 1000.0,
        layout_med_us,
        layout_med_us,
        layout_med_us / 1000.0,
        query_med_us,
        query_med_us,
        query_hits,
        png_med_us,
        png_med_us,
        png_med_us / 1000.0,
        png_bytes,
        pdf_med_us,
        pdf_med_us,
        pdf_med_us / 1000.0,
        pdf_bytes,
        docx_med_us,
        docx_med_us,
        docx_med_us / 1000.0,
        docx_bytes,
        html_med_us,
        html_med_us,
        html_med_us / 1000.0,
        html_bytes
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_us_handles_empty_odd_and_even_samples() {
        assert_eq!(median_us(&mut []), 0.0);
        assert_eq!(median_us(&mut [90, 10, 50]), 50.0);
        assert_eq!(median_us(&mut [100, 20, 40, 80]), 60.0);
    }
}
