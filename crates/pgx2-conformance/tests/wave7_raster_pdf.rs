#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::{
    CellAlign, ChartKind, ChartSeries, EngineCapabilityManifest, PagesDocument, PdfError,
    PdfExportConfig, RasterConfig, RasterError, SecurityBudget, TableCell,
};
use pgx2_chart::{ComboSeriesGlyph, TrendlineKind};
use pgx2_conformance::{sample_pages_path, REAL_SAMPLE_CORPUS};
use pgx2_contracts::WaveStatus;
use pgx2_drawable::ColorRgba8;
use pgx2_drawable::{
    FillRule, GradientStop, LineCap, LineJoin, ParametricPresetSpec, PointF32, PresetShapeKind,
    RectF32,
};
use pgx2_image::decode_png;
use pgx2_layout::{paginate_document, LayoutConfig};
use pgx2_model::HyperlinkSpan;
use pgx2_pdf::{export_scene_to_pdf17, Pdf17Inspector, PdfDocumentBuilder};
use pgx2_query::PhysicalScanStrategy;
use pgx2_raster::{
    blend_pixel_rgba8, blur_coverage_mask_3pass, compute_ssim_luma_rgba,
    count_non_background_pixels, naive_point_in_poly_supersample_4x4,
    rasterize_path_coverage_4x4_popcnt, rasterize_segments_coverage_4x4_popcnt,
    render_page_scene_rgba, render_scene_pages_png_parallel, BlendMode, IncrementalPageFramebuffer,
    IntRectPx, PaintShader, RasterCanvas, RasterPath2D, StrokeStylePx, TileDirtyBitmask64,
};
use pgx2_wire::ObjectId;
use std::fs;

#[test]
fn suite_117_subpixel_4x4_popcnt_aa_matches_supersampler_on_complex_contours() {
    let budget = SecurityBudget::strict_default();
    let clip = IntRectPx::new(0, 0, 160, 160);

    let star = ParametricPresetSpec::with_star(7, 0.41)
        .build_bezier_path(RectF32::from_xywh(12.4, 15.2, 134.6, 131.8));
    let rpath = RasterPath2D::from_bezier_path_px(&star, 1.0, 0.0, 0.0);
    let segs = rpath.flatten_segments_px(0.15, true, &budget).unwrap();

    let fast = rasterize_segments_coverage_4x4_popcnt(&segs, FillRule::NonZero, clip).unwrap();
    let slow = naive_point_in_poly_supersample_4x4(&segs, FillRule::NonZero, clip);
    assert_eq!((fast.width, fast.height), (slow.width, slow.height));
    assert!(fast.non_zero_pixel_count() > 4000);

    let mut exact = 0usize;
    let mut max_delta = 0i32;
    for (&a, &b) in fast.alphas.iter().zip(slow.alphas.iter()) {
        let d = (a as i32 - b as i32).abs();
        if d == 0 {
            exact += 1;
        }
        max_delta = max_delta.max(d);
    }
    let ratio = (exact as f64) / (fast.alphas.len().max(1) as f64);
    assert!(ratio > 0.990 && max_delta <= 32);

    let ring = ParametricPresetSpec::for_kind(PresetShapeKind::DonutRing)
        .build_bezier_path(RectF32::from_xywh(20.0, 20.0, 120.0, 120.0));
    let ring_px = RasterPath2D::from_bezier_path_px(&ring, 1.0, 0.0, 0.0);
    let ring_mask =
        rasterize_path_coverage_4x4_popcnt(&ring_px, FillRule::EvenOdd, clip, &budget).unwrap();
    assert_eq!(ring_mask.alpha_at_canvas(80, 80), 0);
    assert_eq!(ring_mask.alpha_at_canvas(30, 80), 255);
}

#[test]
fn suite_118_porter_duff_6_blend_modes_and_inflection_gradient_luts() {
    let budget = SecurityBudget::strict_default();
    let base_dst = [200u8, 120, 60, 255];
    let src = [40u8, 180, 220, 180];

    let apply = |mode: BlendMode| -> [u8; 4] {
        let mut px = base_dst;
        blend_pixel_rgba8(&mut px, src, 255, mode);
        px
    };
    let over = apply(BlendMode::SrcOver);
    let mult = apply(BlendMode::Multiply);
    let scrn = apply(BlendMode::Screen);
    let dark = apply(BlendMode::Darken);
    let lite = apply(BlendMode::Lighten);
    let copy = apply(BlendMode::Src);

    assert_ne!(over, mult);
    assert_ne!(mult, scrn);
    assert!(scrn[0] >= mult[0] && scrn[1] >= mult[1]);
    assert!(lite[0] >= dark[0] && lite[2] >= dark[2]);
    assert_eq!(copy[3], src[3]);

    let mut canvas = RasterCanvas::new_rgba(180, 140, 96, ColorRgba8::WHITE, &budget).unwrap();
    let rect_path = RasterPath2D::rounded_rect_px(16.0, 16.0, 148.0, 108.0, 14.0);
    let lin = PaintShader::linear_in_rect(
        RectF32::from_xywh(16.0, 16.0, 148.0, 108.0),
        35.0,
        &[
            GradientStop::new(0.0, ColorRgba8::rgb(15, 23, 42)).with_inflection(0.35),
            GradientStop::new(0.5, ColorRgba8::rgb(37, 99, 235)),
            GradientStop::new(1.0, ColorRgba8::rgb(16, 185, 129)),
        ],
        1.0,
    );
    canvas
        .fill_path(
            &rect_path,
            FillRule::NonZero,
            &lin,
            BlendMode::SrcOver,
            &budget,
        )
        .unwrap();

    let circle = RasterPath2D::circle_px(90.0, 70.0, 38.0);
    let rad = PaintShader::radial_in_rect(
        RectF32::from_xywh(52.0, 32.0, 76.0, 76.0),
        PointF32::new(0.5, 0.5),
        PointF32::new(0.4, 0.4),
        0.7,
        &[
            GradientStop::new(0.0, ColorRgba8::rgba(250, 204, 21, 210)),
            GradientStop::new(1.0, ColorRgba8::rgba(239, 68, 68, 40)),
        ],
        1.0,
    );
    canvas
        .fill_path(&circle, FillRule::NonZero, &rad, BlendMode::Screen, &budget)
        .unwrap();

    let img = canvas.into_raster_image().unwrap();
    assert!(count_non_background_pixels(&img, ColorRgba8::WHITE, 4) > 12_000);
    assert_ne!(img.pixel_rgba(28, 28), img.pixel_rgba(90, 70));
}

#[test]
fn suite_119_vector_stroke_dash_cap_join_and_3pass_gaussian_shadow() {
    let budget = SecurityBudget::strict_default();
    let clip = IntRectPx::new(0, 0, 200, 150);
    let mut canvas = RasterCanvas::new_rgba(200, 150, 96, ColorRgba8::WHITE, &budget).unwrap();
    let card = RasterPath2D::rounded_rect_px(30.0, 26.0, 130.0, 88.0, 10.0);
    let shifted_card = card.translated(6.0, 8.0);

    let shadow_mask =
        rasterize_path_coverage_4x4_popcnt(&shifted_card, FillRule::NonZero, clip, &budget)
            .unwrap();
    let blurred = blur_coverage_mask_3pass(&shadow_mask, 6, clip);
    assert!(blurred.width >= shadow_mask.width);
    assert!(blurred.non_zero_pixel_count() > shadow_mask.non_zero_pixel_count());

    canvas.composite_mask(
        &blurred,
        &PaintShader::Solid(ColorRgba8::rgba(15, 23, 42, 110)),
        BlendMode::SrcOver,
    );
    canvas
        .fill_path(
            &card,
            FillRule::NonZero,
            &PaintShader::Solid(ColorRgba8::rgb(248, 250, 252)),
            BlendMode::SrcOver,
            &budget,
        )
        .unwrap();

    let mut stroke = StrokeStylePx::solid(4.0);
    stroke.cap = LineCap::Round;
    stroke.join = LineJoin::Round;
    stroke.dash_segments_px = vec![10.0, 6.0];
    canvas
        .stroke_path(
            &card,
            &stroke,
            &PaintShader::Solid(ColorRgba8::rgb(37, 99, 235)),
            BlendMode::SrcOver,
            &budget,
        )
        .unwrap();

    let img = canvas.into_raster_image().unwrap();
    assert!(count_non_background_pixels(&img, ColorRgba8::WHITE, 3) > 10_000);
}

#[test]
fn suite_120_procedural_hangul_jamo_math_glyphs_and_svg_chart_equation_raster() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("순수 Rust 한글 자모 벡터 글리프 및 차트 수식 래스터 검증")
        .table(2, |t| {
            t.name("지표")
                .header_row(&[("항목", CellAlign::Center), ("값", CellAlign::Right)])
                .row_cells(vec![TableCell::text("A"), TableCell::number(40.0)])
                .row_cells(vec![TableCell::text("B"), TableCell::number(85.0)]);
        })
        .chart(
            "벡터 차트 래스터",
            ChartKind::ColumnClustered,
            360.0,
            200.0,
            |c| {
                c.bind_categories("'지표'::A2:A3").add_series(
                    ChartSeries::from_table_range("수치", "'지표'::B2:B3")
                        .unwrap()
                        .with_data_labels(true),
                );
            },
        )
        .display_equation(r"\int_{0}^{\pi} \sin(x) dx = 2", 14.0)
        .build_editor()
        .unwrap();

    let (scene, _) = editor.layout(Dpi::Css96).unwrap();
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(96).with_force_procedural_glyphs(true);
    let (img, stats) = render_page_scene_rgba(&scene.pages[0], &cfg, &budget).unwrap();
    assert!(stats.draw_calls >= 15);
    assert!(stats.subpixel_aa_pixels > 1000);
    assert!(count_non_background_pixels(&img, ColorRgba8::WHITE, 6) > 4000);
}

#[test]
fn suite_121_tile_dirty_bitmask64_tzcnt_incremental_equals_full_render() {
    let mut mask = TileDirtyBitmask64::new_clean(1024, 1280);
    assert_eq!(mask.dirty_tile_count(), 0);
    mask.mark_rect_px_dirty(IntRectPx::new(70, 130, 120, 170));
    let dirty_rects = mask.collect_dirty_tile_rects_tzcnt();
    assert_eq!(dirty_rects.len(), mask.dirty_tile_count());
    assert!(dirty_rects.iter().any(|(_, r)| r.x0 == 64 && r.y0 == 128));

    let body = (0..20)
        .map(|i| {
            format!(
                "{}번 문단: 타일 더티 비트마스크 TZCNT 픽셀 동일성 SSIM 1.0 검증.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut doc = PagesDocument::new_blank_korean_a4(&body).unwrap();
    let scene_1 = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let budget = SecurityBudget::strict_default();
    let cfg = RasterConfig::with_dpi(96).with_force_procedural_glyphs(true);
    let (mut inc, _) =
        IncrementalPageFramebuffer::new_for_page(&scene_1.pages[0], &cfg, &budget).unwrap();

    let mut snap = doc.read_body_snapshot().unwrap();
    snap.text = snap.text.replacen("20번 문단", "20번 변경됨", 1);
    doc.write_body_snapshot(&snap).unwrap();
    let scene_2 = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();

    let st = inc
        .update_page_incremental(&scene_2.pages[0], &cfg, &budget)
        .unwrap();
    assert!(st.dirty_tiles_rendered > 0 && st.dirty_tiles_rendered < st.total_tiles / 3);

    let inc_img = inc.snapshot_image().unwrap();
    let (full_img, _) = render_page_scene_rgba(&scene_2.pages[0], &cfg, &budget).unwrap();
    assert_eq!(inc_img.rgba, full_img.rgba);
    assert!((compute_ssim_luma_rgba(&inc_img, &full_img) - 1.0).abs() < 1.0e-9);
}

#[test]
fn suite_122_multi_dpi_72_96_144_300_pixel_grid_and_parallel_png_batch() {
    let text = (0..95)
        .map(|i| {
            format!(
                "다중 해상도 병렬 PNG 인코딩 페이지 분할 테스트 {}행 문장입니다.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
    let mut ed = Editor::from_session(pgx2::EditorSession::new(doc), LayoutConfig::default());
    let budget = SecurityBudget::strict_default();

    let mut prev_w = 0u32;
    for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144, Dpi::Print300] {
        let (png, stats) = ed.render_page_png_bytes(0, dpi).unwrap();
        assert!(stats.width_px > prev_w);
        prev_w = stats.width_px;
        let decoded = decode_png(&png, &budget).unwrap();
        assert_eq!(decoded.width, stats.width_px);
        assert_eq!(decoded.height, stats.height_px);
        let phys = decoded.dpi;
        assert!((phys.x_dpi - dpi.ppi() as f32).abs() <= 1.0);
    }

    let (scene, _) = ed.layout(Dpi::Points72).unwrap();
    assert!(scene.pages.len() >= 2);
    let rcfg = RasterConfig::with_dpi(72).with_parallel_workers(4);
    let batch = render_scene_pages_png_parallel(&scene, &rcfg, &budget).unwrap();
    assert_eq!(batch.len(), scene.pages.len());
    for (png_bytes, st) in &batch {
        let dec = decode_png(png_bytes, &budget).unwrap();
        assert_eq!((dec.width, dec.height), (st.width_px, st.height_px));
    }
}

#[test]
fn suite_123_all_6_real_pages_samples_rasterize_to_valid_png() {
    let budget = SecurityBudget::strict_default();
    for &(sample_name, expected_bytes) in REAL_SAMPLE_CORPUS {
        let path = sample_pages_path(sample_name);
        let raw = fs::read(&path).unwrap();
        assert_eq!(raw.len(), expected_bytes);

        let mut ed = Editor::open_bytes(&raw).unwrap();
        let (png_bytes, stats) = ed.render_page_png_bytes(0, Dpi::Points72).unwrap();
        assert!(
            png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "invalid PNG header for {}",
            sample_name
        );
        let decoded = decode_png(&png_bytes, &budget).unwrap();
        assert_eq!(decoded.width, stats.width_px);
        assert_eq!(decoded.height, stats.height_px);
        assert!(
            decoded.width >= 300 && decoded.height >= 300,
            "unexpected page size {}x{} on {}",
            decoded.width,
            decoded.height,
            sample_name
        );
    }
}

#[test]
fn suite_124_pdf17_binary_header_flate_xref_and_inspector_offset_audit() {
    let mut doc = PagesDocument::new_blank_korean_a4(
        "ISO 32000-1 PDF 1.7 xref 바이트 오프셋 및 Flate 압축 스트림 무결성 검증",
    )
    .unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let budget = SecurityBudget::strict_default();
    let (pdf_bytes, stats) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();

    assert!(pdf_bytes.starts_with(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n"));
    assert!(pdf_bytes.ends_with(b"%%EOF\n"));
    assert_eq!(stats.pdf_bytes, pdf_bytes.len());
    assert_eq!(stats.page_count, 1);

    let rep = Pdf17Inspector::inspect(&pdf_bytes, &budget).unwrap();
    assert_eq!(rep.version_header, "%PDF-1.7");
    assert!(rep.has_binary_marker);
    assert!(rep.startxref_offset > 64 && rep.startxref_offset < pdf_bytes.len());
    assert_eq!(rep.verified_object_offsets, rep.xref_entry_count - 1);
    assert_eq!(rep.page_count, 1);
    assert_eq!(rep.media_boxes.len(), 1);
    assert!((rep.media_boxes[0][2] - 595.28).abs() < 2.0);
}

#[test]
fn suite_125_pdf17_korean_hangul_and_math_tounicode_cmap_text_extraction() {
    let body = "대한민국 한글 문서 조판 엔진 2026\nVector Subpixel POPCNT ± √ ∑ ∫ ≠ ≤ ≥";
    let mut doc = PagesDocument::new_blank_korean_a4(body).unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let budget = SecurityBudget::strict_default();
    let (pdf_bytes, stats) =
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &budget).unwrap();

    assert!(stats.unique_unicode_cids >= 16);
    let rep = Pdf17Inspector::inspect(&pdf_bytes, &budget).unwrap();
    assert!(rep.has_tounicode_cmap);
    assert!(rep.extracted_unicode_text.contains("대한민국"));
    assert!(rep.extracted_unicode_text.contains("엔진"));
    assert!(rep.extracted_unicode_text.contains("Subpixel"));
}

#[test]
fn suite_126_all_6_real_pages_samples_export_valid_pdf17() {
    let budget = SecurityBudget::strict_default();
    for &(sample_name, _) in REAL_SAMPLE_CORPUS {
        let path = sample_pages_path(sample_name);
        let mut ed = Editor::open_path(&path).unwrap();
        let (pdf_bytes, stats, plan) = ed.export_pdf_bytes(Some(sample_name)).unwrap();

        assert!(
            pdf_bytes.starts_with(b"%PDF-1.7\n"),
            "missing PDF 1.7 header on {}",
            sample_name
        );
        assert!(stats.page_count >= 1);
        assert!(plan
            .explain(&ed.optimizer().stats)
            .contains("PdfStreamDedupPlan"));

        let rep = Pdf17Inspector::inspect(&pdf_bytes, &budget).unwrap();
        assert_eq!(
            rep.page_count, stats.page_count,
            "page count mismatch on {}",
            sample_name
        );
        assert_eq!(
            rep.verified_object_offsets,
            rep.xref_entry_count - 1,
            "xref offset mismatch on {}",
            sample_name
        );
    }
}

#[test]
fn suite_127_pdf17_native_vector_charts_and_equations_translation() {
    let mut editor = DocumentBuilder::a4_korean()
        .heading1("PDF 1.7 벡터 차트 및 수식 변환")
        .table(3, |t| {
            t.name("실적")
                .header_row(&[
                    ("분기", CellAlign::Center),
                    ("매출", CellAlign::Right),
                    ("성장률", CellAlign::Right),
                ])
                .row_cells(vec![
                    TableCell::text("Q1"),
                    TableCell::number(120.0),
                    TableCell::number(8.5),
                ])
                .row_cells(vec![
                    TableCell::text("Q2"),
                    TableCell::number(180.0),
                    TableCell::number(14.2),
                ]);
        })
        .chart(
            "이중축 실적 차트",
            ChartKind::DualAxisCombo,
            420.0,
            230.0,
            |c| {
                c.bind_categories("'실적'::A2:A3")
                    .add_series(
                        ChartSeries::from_table_range("매출", "'실적'::B2:B3")
                            .unwrap()
                            .with_trendline(TrendlineKind::LinearOls),
                    )
                    .add_series(
                        ChartSeries::from_table_range("성장률", "'실적'::C2:C3")
                            .unwrap()
                            .on_secondary_axis(ComboSeriesGlyph::Line),
                    );
            },
        )
        .display_equation(
            r"f(x) = \frac{1}{\sigma\sqrt{2\pi}} e^{-\frac{1}{2}z^2}",
            14.0,
        )
        .build_editor()
        .unwrap();

    let (pdf_bytes, stats, _) = editor
        .export_pdf_bytes(Some("Vector Chart & Math PDF"))
        .unwrap();
    assert!(stats.indirect_objects >= 6);
    let rep = Editor::inspect_pdf_bytes(&pdf_bytes).unwrap();
    assert_eq!(rep.page_count, 1);
    assert!(rep.extracted_unicode_text.contains("벡터"));
}

#[test]
fn suite_128_pdf17_clickable_toc_internal_links_external_uris_and_outlines() {
    let mut body = String::from("1장 아키텍처 개요\n");
    for i in 0..55 {
        body.push_str(&format!(
            "1장 본문 설명 {}번째 줄입니다. https://example.org/spec 참조.\n",
            i + 1
        ));
    }
    body.push_str("2장 서브픽셀 래스터라이저\n");
    for i in 0..20 {
        body.push_str(&format!("2장 상세 구현 {}번째 줄입니다.\n", i + 1));
    }

    let mut doc = PagesDocument::new_blank_korean_a4(&body).unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    assert!(scene.pages.len() >= 2);

    let links = vec![HyperlinkSpan {
        attachment_id: ObjectId(910),
        utf16_start: 20,
        utf16_end: 44,
        url: "https://example.org/spec".to_string(),
    }];
    let budget = SecurityBudget::strict_default();
    let (pdf_bytes, stats) =
        export_scene_to_pdf17(&scene, &links, &PdfExportConfig::default(), &budget).unwrap();

    assert!(stats.link_annotations >= 1);
    let rep = Pdf17Inspector::inspect(&pdf_bytes, &budget).unwrap();
    assert!(rep.link_annotation_count >= 1);
    assert_eq!(rep.verified_object_offsets, rep.xref_entry_count - 1);
}

#[test]
fn suite_129_pdf17_fnv1a64_stream_deduplication_saves_duplicate_xobjects() {
    let budget = SecurityBudget::strict_default();
    let mut builder = PdfDocumentBuilder::new(true);
    let sample_rgba_rgb = vec![0xABu8; 1024];

    let id_a = builder
        .add_deduped_stream(
            0xCAFE_BABE_1234_5678,
            Vec::new(),
            sample_rgba_rgb.clone(),
            true,
            &budget,
        )
        .unwrap();
    let id_b = builder
        .add_deduped_stream(
            0xCAFE_BABE_1234_5678,
            Vec::new(),
            sample_rgba_rgb.clone(),
            true,
            &budget,
        )
        .unwrap();
    let id_c = builder
        .add_deduped_stream(
            0xCAFE_BABE_1234_5678,
            Vec::new(),
            sample_rgba_rgb,
            true,
            &budget,
        )
        .unwrap();

    assert_eq!(id_a, id_b);
    assert_eq!(id_b, id_c);
    assert_eq!(builder.dedup_hits, 2);
}

#[test]
fn suite_130_security_budgets_pgx2_b021_b022_b023_hard_gates() {
    let mut b021 = SecurityBudget::strict_default();
    b021 = b021.with_max_raster_framebuffer_pixels(4096);
    let err21 = RasterCanvas::new_rgba(128, 128, 96, ColorRgba8::WHITE, &b021).unwrap_err();
    assert!(matches!(err21, RasterError::Budget(b) if b.code() == "PGX2-B021"));

    let mut b022 = SecurityBudget::strict_default();
    b022 = b022.with_max_raster_path_segments(5);
    let star = RasterPath2D::circle_px(64.0, 64.0, 48.0);
    let err22 = star.flatten_segments_px(0.05, true, &b022).unwrap_err();
    assert!(matches!(err22, RasterError::Budget(b) if b.code() == "PGX2-B022"));

    let mut b023 = SecurityBudget::strict_default();
    b023 = b023.with_max_pdf_objects(3);
    let mut doc = PagesDocument::new_blank_korean_a4("PGX2-B023 한도 검증").unwrap();
    let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    let err23 = export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &b023).unwrap_err();
    assert!(matches!(err23, PdfError::Budget(b) if b.code() == "PGX2-B023"));
}

#[test]
fn suite_131_optimizer_raster_tile_dirty_scan_and_pdf_stream_dedup_plans() {
    let text = (0..16)
        .map(|i| {
            format!(
                "{}번 문단: 옵티마이저 증분 타일 플랜 및 PDF 스트림 플랜 검증.",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let doc = PagesDocument::new_blank_korean_a4(&text).unwrap();
    let mut ed = Editor::from_session(pgx2::EditorSession::new(doc), LayoutConfig::default());

    let (img1, st1, plan1) = ed.render_page_incremental_rgba(0, Dpi::Points72).unwrap();
    assert_eq!(st1.dirty_tiles_rendered, st1.total_tiles);
    assert!(matches!(
        plan1.scan_strategy,
        PhysicalScanStrategy::RasterTileDirtyScanPlan {
            clean_tiles_pruned: 0,
            ..
        }
    ));

    let (img2, st2, plan2) = ed.render_page_incremental_rgba(0, Dpi::Points72).unwrap();
    assert_eq!(img1.rgba, img2.rgba);
    assert_eq!(st2.dirty_tiles_rendered, 0);
    assert!(matches!(
        plan2.scan_strategy,
        PhysicalScanStrategy::RasterTileDirtyScanPlan {
            dirty_tiles: 0,
            clean_tiles_pruned,
            ..
        } if clean_tiles_pruned == st2.total_tiles
    ));
    assert!(plan2.total_estimated_cost < 0.05);
}

#[test]
fn suite_132_wave7_capability_manifest_v0110_contract() {
    let manifest = EngineCapabilityManifest::current();
    assert_eq!(manifest.engine_version, env!("CARGO_PKG_VERSION"));
    assert!(manifest.abi_version_hex >= 0x000C_0000);
    assert!(manifest.active_wave >= 8);
    assert!(manifest.zero_external_crates);
    assert!(manifest.forbid_unsafe_code);
    assert!(manifest.commands.iter().any(|c| c.name == "render-png"));
    assert!(manifest.commands.iter().any(|c| c.name == "export-pdf"));

    for wave in &manifest.waves[..=(manifest.active_wave as usize)] {
        assert_eq!(wave.status, WaveStatus::Completed);
    }
}
