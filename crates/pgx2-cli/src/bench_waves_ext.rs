#![forbid(unsafe_code)]

//! Wave 6-10 chart, equation, raster, PDF, interop, WAND, and WASM benchmarks.

use crate::bench_waves::median_u128;
use pgx2::prelude::*;
use pgx2::PagesDocument;
use pgx2_layout::{paginate_document, LayoutConfig};

use std::time::Instant;

pub(crate) fn run_wave6_chart_equation_benchmarks() -> Result<(), String> {
    {
        let mut anchors = Vec::with_capacity(512);
        for i in 0..512usize {
            let col = (i % 32) as f32;
            let row = (i / 32) as f32;
            let jitter = ((i * 7) % 11) as f32;
            anchors.push((
                28.0 + col * 28.0 + jitter * 0.4,
                24.0 + row * 34.0,
                38.0,
                13.0,
            ));
        }
        let mut naive_ns = Vec::with_capacity(7);
        let mut bitgrid_ns = Vec::with_capacity(7);
        let mut naive_kept = 0usize;
        let mut bitgrid_kept = 0usize;
        for run in 0..7usize {
            if (run & 1) == 0 {
                let t0 = Instant::now();
                let mut acc_n = 0usize;
                for _ in 0..16 {
                    let placed = pgx2_chart::naive_pairwise_place_labels(960.0, 600.0, &anchors);
                    acc_n = placed.len();
                }
                naive_kept = acc_n;
                naive_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let mut acc_b = 0usize;
                for _ in 0..16 {
                    let mut grid = pgx2_chart::LabelOccupancyBitGrid::new(960.0, 600.0, 4.0);
                    let mut cnt = 0usize;
                    for &(ax, ay, w, h) in &anchors {
                        if grid.try_place_nudged(ax, ay, w, h).is_some() {
                            cnt += 1;
                        }
                    }
                    acc_b = cnt;
                }
                bitgrid_kept = acc_b;
                bitgrid_ns.push(t1.elapsed().as_nanos());
            } else {
                let t1 = Instant::now();
                let mut acc_b = 0usize;
                for _ in 0..16 {
                    let mut grid = pgx2_chart::LabelOccupancyBitGrid::new(960.0, 600.0, 4.0);
                    let mut cnt = 0usize;
                    for &(ax, ay, w, h) in &anchors {
                        if grid.try_place_nudged(ax, ay, w, h).is_some() {
                            cnt += 1;
                        }
                    }
                    acc_b = cnt;
                }
                bitgrid_kept = acc_b;
                bitgrid_ns.push(t1.elapsed().as_nanos());

                let t0 = Instant::now();
                let mut acc_n = 0usize;
                for _ in 0..16 {
                    let placed = pgx2_chart::naive_pairwise_place_labels(960.0, 600.0, &anchors);
                    acc_n = placed.len();
                }
                naive_kept = acc_n;
                naive_ns.push(t0.elapsed().as_nanos());
            }
        }
        assert!(naive_kept > 100 && bitgrid_kept > 100);
        let (nv_m, nv_min, nv_max) = median_u128(naive_ns);
        let (bg_m, bg_min, bg_max) = median_u128(bitgrid_ns);
        println!(
            "BENCH_CHART_BITGRID_LABELS_512X16 naive_kept={} bitgrid_kept={} naive_pairwise_us={:.1} ({:.1}..{:.1}) bitgrid_u64_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            naive_kept,
            bitgrid_kept,
            (nv_m as f64) / 1000.0,
            (nv_min as f64) / 1000.0,
            (nv_max as f64) / 1000.0,
            (bg_m as f64) / 1000.0,
            (bg_min as f64) / 1000.0,
            (bg_max as f64) / 1000.0,
            (nv_m as f64) / (bg_m.max(1) as f64)
        );
    }

    {
        let classes = [
            pgx2_equation::AtomClass::Ord,
            pgx2_equation::AtomClass::Op,
            pgx2_equation::AtomClass::Bin,
            pgx2_equation::AtomClass::Rel,
            pgx2_equation::AtomClass::Open,
            pgx2_equation::AtomClass::Close,
            pgx2_equation::AtomClass::Punct,
            pgx2_equation::AtomClass::Inner,
        ];
        let styles = [
            pgx2_equation::MathStyle::DISPLAY,
            pgx2_equation::MathStyle::TEXT,
            pgx2_equation::MathStyle {
                level: pgx2_equation::MathStyleLevel::Script,
                cramped: false,
            },
            pgx2_equation::MathStyle {
                level: pgx2_equation::MathStyleLevel::ScriptScript,
                cramped: true,
            },
        ];
        let mut queries = Vec::with_capacity(16_384);
        for i in 0..16_384usize {
            let lc = classes[(i * 5 + 1) & 7];
            let rc = classes[(i * 3 + 2) & 7];
            let st = styles[(i >> 3) & 3];
            queries.push((lc, rc, st));
        }
        let mut naive_ns = Vec::with_capacity(7);
        let mut lut_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            if (run & 1) == 0 {
                let t0 = Instant::now();
                let mut sum_a = 0u64;
                for _ in 0..16 {
                    for &(lc, rc, st) in &queries {
                        sum_a = sum_a.wrapping_add(std::hint::black_box(
                            pgx2_equation::naive_atom_spacing_mu(
                                std::hint::black_box(lc),
                                std::hint::black_box(rc),
                                std::hint::black_box(st),
                            ),
                        ) as u64);
                    }
                }
                naive_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let mut sum_b = 0u64;
                for _ in 0..16 {
                    for &(lc, rc, st) in &queries {
                        sum_b = sum_b.wrapping_add(std::hint::black_box(
                            pgx2_equation::lookup_atom_spacing_mu_bitlut(
                                std::hint::black_box(lc),
                                std::hint::black_box(rc),
                                std::hint::black_box(st),
                            ),
                        ) as u64);
                    }
                }
                lut_ns.push(t1.elapsed().as_nanos());
                assert_eq!(sum_a, sum_b);
            } else {
                let t1 = Instant::now();
                let mut sum_b = 0u64;
                for _ in 0..16 {
                    for &(lc, rc, st) in &queries {
                        sum_b = sum_b.wrapping_add(std::hint::black_box(
                            pgx2_equation::lookup_atom_spacing_mu_bitlut(
                                std::hint::black_box(lc),
                                std::hint::black_box(rc),
                                std::hint::black_box(st),
                            ),
                        ) as u64);
                    }
                }
                lut_ns.push(t1.elapsed().as_nanos());

                let t0 = Instant::now();
                let mut sum_a = 0u64;
                for _ in 0..16 {
                    for &(lc, rc, st) in &queries {
                        sum_a = sum_a.wrapping_add(std::hint::black_box(
                            pgx2_equation::naive_atom_spacing_mu(
                                std::hint::black_box(lc),
                                std::hint::black_box(rc),
                                std::hint::black_box(st),
                            ),
                        ) as u64);
                    }
                }
                naive_ns.push(t0.elapsed().as_nanos());
                assert_eq!(sum_a, sum_b);
            }
        }
        let (nv_m, nv_min, nv_max) = median_u128(naive_ns);
        let (lt_m, lt_min, lt_max) = median_u128(lut_ns);
        println!(
            "BENCH_EQUATION_TEX_ATOM_BITLUT_262K branch_table_us={:.1} ({:.1}..{:.1}) nibble_bitlut_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            (nv_m as f64) / 1000.0,
            (nv_min as f64) / 1000.0,
            (nv_max as f64) / 1000.0,
            (lt_m as f64) / 1000.0,
            (lt_min as f64) / 1000.0,
            (lt_max as f64) / 1000.0,
            (nv_m as f64) / (lt_m.max(1) as f64)
        );
    }
    Ok(())
}

pub(crate) fn run_wave7_raster_pdf_benchmarks() -> Result<(), String> {
    let budget = pgx2_contracts::SecurityBudget::strict_default();
    {
        let clip = pgx2_raster::IntRectPx::new(0, 0, 512, 512);
        let star = pgx2_drawable::ParametricPresetSpec::with_star(9, 0.42)
            .build_bezier_path(pgx2_drawable::RectF32::from_xywh(24.3, 22.7, 462.4, 465.2));
        let donut = pgx2_drawable::ParametricPresetSpec::for_kind(
            pgx2_drawable::PresetShapeKind::DonutRing,
        )
        .build_bezier_path(pgx2_drawable::RectF32::from_xywh(68.1, 64.5, 374.0, 378.0));
        let mut segs = pgx2_raster::RasterPath2D::from_bezier_path_px(&star, 1.0, 0.0, 0.0)
            .flatten_segments_px(0.2, true, &budget)
            .map_err(|e| format!("{:?}", e))?;
        let donut_segs = pgx2_raster::RasterPath2D::from_bezier_path_px(&donut, 1.0, 0.0, 0.0)
            .flatten_segments_px(0.2, true, &budget)
            .map_err(|e| format!("{:?}", e))?;
        segs.extend(donut_segs);

        let mut naive_ns = Vec::with_capacity(7);
        let mut popcnt_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            if run % 2 == 0 {
                let t0 = Instant::now();
                let slow = pgx2_raster::naive_point_in_poly_supersample_4x4(
                    std::hint::black_box(&segs),
                    pgx2_drawable::FillRule::EvenOdd,
                    clip,
                );
                naive_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let fast = pgx2_raster::rasterize_segments_coverage_4x4_popcnt(
                    std::hint::black_box(&segs),
                    pgx2_drawable::FillRule::EvenOdd,
                    clip,
                )
                .map_err(|e| format!("{:?}", e))?;
                popcnt_ns.push(t1.elapsed().as_nanos());
                assert!(
                    fast.non_zero_pixel_count() > 20_000 && slow.non_zero_pixel_count() > 20_000
                );
            } else {
                let t1 = Instant::now();
                let fast = pgx2_raster::rasterize_segments_coverage_4x4_popcnt(
                    std::hint::black_box(&segs),
                    pgx2_drawable::FillRule::EvenOdd,
                    clip,
                )
                .map_err(|e| format!("{:?}", e))?;
                popcnt_ns.push(t1.elapsed().as_nanos());

                let t0 = Instant::now();
                let slow = pgx2_raster::naive_point_in_poly_supersample_4x4(
                    std::hint::black_box(&segs),
                    pgx2_drawable::FillRule::EvenOdd,
                    clip,
                );
                naive_ns.push(t0.elapsed().as_nanos());
                assert!(
                    fast.non_zero_pixel_count() > 20_000 && slow.non_zero_pixel_count() > 20_000
                );
            }
        }
        let (nv_m, nv_min, nv_max) = median_u128(naive_ns);
        let (pc_m, pc_min, pc_max) = median_u128(popcnt_ns);
        println!(
            "BENCH_RASTER_4X4_POPCNT_AA_512P naive_supersample_us={:.1} ({:.1}..{:.1}) aet_popcnt_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            (nv_m as f64) / 1000.0,
            (nv_min as f64) / 1000.0,
            (nv_max as f64) / 1000.0,
            (pc_m as f64) / 1000.0,
            (pc_min as f64) / 1000.0,
            (pc_max as f64) / 1000.0,
            (nv_m as f64) / (pc_m.max(1) as f64)
        );
    }
    {
        let text_a = (0..22)
            .map(|i| format!("{}번 문단: 한글과 English 12345 서브픽셀 64x64 타일 더티 비트마스크 증분 렌더링 벤치마크.", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let mut doc_a =
            PagesDocument::new_blank_korean_a4(&text_a).map_err(|e| format!("{:?}", e))?;
        let scene_a = paginate_document(&mut doc_a, &LayoutConfig::default())
            .map_err(|e| format!("{:?}", e))?;
        let mut snap_b = doc_a.read_body_snapshot().map_err(|e| format!("{:?}", e))?;
        snap_b.text = snap_b.text.replacen("1번 문단", "1번 수정", 1);
        doc_a
            .write_body_snapshot(&snap_b)
            .map_err(|e| format!("{:?}", e))?;
        let scene_b = paginate_document(&mut doc_a, &LayoutConfig::default())
            .map_err(|e| format!("{:?}", e))?;

        let cfg = pgx2_raster::RasterConfig::with_dpi(96).with_force_procedural_glyphs(true);
        let (mut fb, _) =
            pgx2_raster::IncrementalPageFramebuffer::new_for_page(&scene_a.pages[0], &cfg, &budget)
                .map_err(|e| format!("{:?}", e))?;

        let mut full_ns = Vec::with_capacity(7);
        let mut tile_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            fb.update_page_incremental(&scene_a.pages[0], &cfg, &budget)
                .map_err(|e| format!("{:?}", e))?;
            if run % 2 == 0 {
                let t0 = Instant::now();
                let (full_img, _) = pgx2_raster::render_page_scene_rgba(
                    std::hint::black_box(&scene_b.pages[0]),
                    &cfg,
                    &budget,
                )
                .map_err(|e| format!("{:?}", e))?;
                full_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let st = fb
                    .update_page_incremental(std::hint::black_box(&scene_b.pages[0]), &cfg, &budget)
                    .map_err(|e| format!("{:?}", e))?;
                tile_ns.push(t1.elapsed().as_nanos());
                assert!(
                    st.dirty_tiles_rendered > 0 && st.dirty_tiles_rendered < st.total_tiles / 2
                );
                assert_eq!(fb.canvas.rgba, full_img.rgba);
            } else {
                let t1 = Instant::now();
                let st = fb
                    .update_page_incremental(std::hint::black_box(&scene_b.pages[0]), &cfg, &budget)
                    .map_err(|e| format!("{:?}", e))?;
                tile_ns.push(t1.elapsed().as_nanos());

                let t0 = Instant::now();
                let (full_img, _) = pgx2_raster::render_page_scene_rgba(
                    std::hint::black_box(&scene_b.pages[0]),
                    &cfg,
                    &budget,
                )
                .map_err(|e| format!("{:?}", e))?;
                full_ns.push(t0.elapsed().as_nanos());
                assert!(
                    st.dirty_tiles_rendered > 0 && st.dirty_tiles_rendered < st.total_tiles / 2
                );
                assert_eq!(fb.canvas.rgba, full_img.rgba);
            }
        }
        let (fl_m, fl_min, fl_max) = median_u128(full_ns);
        let (tl_m, tl_min, tl_max) = median_u128(tile_ns);
        println!(
            "BENCH_RASTER_TILE_DIRTY_MASK_64X64 full_page_us={:.1} ({:.1}..{:.1}) dirty_tile_tzcnt_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            (fl_m as f64) / 1000.0,
            (fl_min as f64) / 1000.0,
            (fl_max as f64) / 1000.0,
            (tl_m as f64) / 1000.0,
            (tl_min as f64) / 1000.0,
            (tl_max as f64) / 1000.0,
            (fl_m as f64) / (tl_m.max(1) as f64)
        );
    }
    Ok(())
}

pub(crate) fn run_wave8_interop_wand_benchmarks() -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let mut index = pgx2_query::BlockMaxWandCorpusIndex::new();
    let mut raw_docs: Vec<Vec<String>> = Vec::with_capacity(2048);
    for i in 0..2048usize {
        let body = if i % 97 == 0 {
            format!(
                "IWA (.pages) 순수 Rust 엔진 비파괴 라운드트립 및 IEEE BID128 고정밀 테이블 코퍼스 타깃 문서 {}.",
                i
            )
        } else {
            format!(
                "일반 레이아웃 문단 텍스트 및 스타일 런 스트림 배경 데이터 항목 번호 {} 표준 문서입니다.",
                i
            )
        };
        index
            .index_text_document(&format!("doc_{}.pages", i), "CorpusDoc", &body, &budget)
            .map_err(|e| format!("{:?}", e))?;
        raw_docs.push(pgx2_query::tokenize_multilingual_bm25(&body));
    }

    let conj_q = "비파괴 라운드트립 BID128";
    let q_tokens = pgx2_query::tokenize_multilingual_bm25(conj_q);
    let mut bloom_naive_us = Vec::new();
    let mut bloom_fast_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let mut c_naive = 0usize;
        for doc_txt in &raw_docs {
            if pgx2_query::naive_linear_token_contains_all(doc_txt, &q_tokens) {
                c_naive += 1;
            }
        }
        bloom_naive_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let (hits, _) = index.search_conjunctive_bloom256(conj_q, 64);
        bloom_fast_us.push(t1.elapsed().as_micros());
        assert_eq!(c_naive, hits.len());
    }
    let (bn_med, bn_min, bn_max) = median_u128(bloom_naive_us);
    let (bf_med, bf_min, bf_max) = median_u128(bloom_fast_us);
    println!(
        "BENCH_QUERY_BLOOM256_FILTER_64K: naive_med={}us ({}..{}) | bloom256_med={}us ({}..{})",
        bn_med, bn_min, bn_max, bf_med, bf_min, bf_max
    );

    let mut wand_naive_us = Vec::new();
    let mut wand_fast_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let (nh, _) = index.naive_full_scan_bm25_topk(conj_q, 10);
        wand_naive_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let (wh, _) = index.search_block_max_wand_topk(conj_q, 10);
        wand_fast_us.push(t1.elapsed().as_micros());
        assert_eq!(nh.len(), wh.len());
    }
    let (wn_med, wn_min, wn_max) = median_u128(wand_naive_us);
    let (wf_med, wf_min, wf_max) = median_u128(wand_fast_us);
    println!(
        "BENCH_QUERY_BLOCK_MAX_WAND_BM25: full_scan_med={}us ({}..{}) | block_max_wand_med={}us ({}..{})",
        wn_med, wn_min, wn_max, wf_med, wf_min, wf_max
    );

    let planner_lat = pgx2_query::CostBasedQueryPlanner::new(pgx2_query::CostModel::low_latency());
    let planner_mem = pgx2_query::CostBasedQueryPlanner::new(pgx2_query::CostModel::low_memory());
    let plan_lat = planner_lat.plan(&index, conj_q, None, 10, false);
    let plan_mem = planner_mem.plan(&index, conj_q, None, 10, false);
    let mut cbo_naive_us = Vec::new();
    let mut cbo_opt_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let (nh, _) = index.naive_full_scan_bm25_topk(conj_q, 10);
        cbo_naive_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let (oh, _) = planner_lat.execute(&mut index, &plan_lat);
        cbo_opt_us.push(t1.elapsed().as_micros());
        assert_eq!(nh.len(), oh.len());
    }
    let (cn_med, cn_min, cn_max) = median_u128(cbo_naive_us);
    let (co_med, co_min, co_max) = median_u128(cbo_opt_us);
    println!(
        "BENCH_COST_BASED_QUERY_OPTIMIZER: latency_plan={:?} (est_cost={:.1}, mem={}B) | memory_plan={:?} (est_cost={:.1}, mem={}B) | naive_med={}us ({}..{}) | cbo_med={}us ({}..{}) speedup={:.2}x",
        plan_lat.strategy,
        plan_lat.chosen_cost.weighted_cost,
        plan_lat.chosen_cost.estimated_memory_bytes,
        plan_mem.strategy,
        plan_mem.chosen_cost.weighted_cost,
        plan_mem.chosen_cost.estimated_memory_bytes,
        cn_med,
        cn_min,
        cn_max,
        co_med,
        co_min,
        co_max,
        (cn_med as f64) / (co_med.max(1) as f64)
    );
    Ok(())
}

pub(crate) fn run_wave9_and_wave10_benchmarks() -> Result<(), String> {
    let mut builder = DocumentBuilder::a4_korean().heading1("Wave 9/10 벤치마크 문서");
    for i in 0..24 {
        builder = builder.paragraph(&format!(
            "문단 {}: 세대형 핸들 및 64x64 증분 타일 WASM 인코딩 측정.",
            i + 1
        ));
    }
    let mut ed = builder.build_editor().map_err(|e| format!("{:?}", e))?;
    let seed_pages = ed
        .flush_and_save_pages_bytes()
        .map_err(|e| format!("{:?}", e))?;

    let arena = pgx2_ffi::FfiHandleArena::new(1024);
    let mut handles = Vec::with_capacity(256);
    let mut linear_table = Vec::with_capacity(256);
    for i in 0..256u64 {
        let h = arena
            .create_corpus_index()
            .map_err(|e| format!("{:?}", e))?;
        handles.push(h);
        linear_table.push((h.0, i));
    }
    let mut ffi_linear_us = Vec::new();
    let mut ffi_arena_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let mut hit_a = 0usize;
        for _ in 0..128 {
            for h in &handles {
                if pgx2_ffi::naive_linear_handle_scan(&linear_table, h.0).is_some() {
                    hit_a += 1;
                }
            }
        }
        ffi_linear_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let mut hit_b = 0usize;
        for _ in 0..128 {
            for h in &handles {
                if arena.contains_valid_handle(*h) {
                    hit_b += 1;
                }
            }
        }
        ffi_arena_us.push(t1.elapsed().as_micros());
        assert_eq!(hit_a, hit_b);
    }
    let (fl_med, fl_min, fl_max) = median_u128(ffi_linear_us);
    let (fa_med, fa_min, fa_max) = median_u128(ffi_arena_us);
    println!(
        "BENCH_FFI_GENERATIONAL_ARENA_LOOKUP: linear_scan_med={}us ({}..{}) | slot_gen_med={}us ({}..{})",
        fl_med, fl_min, fl_max, fa_med, fa_min, fa_max
    );

    let (scene1, _) = ed.layout(Dpi::Css96).map_err(|e| format!("{:?}", e))?;
    let mut vp = pgx2_wasm::WasmIncrementalViewport::new(96);
    let _ = vp.compile_next_frame(&scene1.pages[0]);
    ed.session_mut()
        .replace_text_utf16(Utf16Offset(0), Utf16Offset(0), "Δ", "bench_wasm")
        .map_err(|e| format!("{:?}", e))?;
    let (scene2, _) = ed.layout(Dpi::Css96).map_err(|e| format!("{:?}", e))?;

    let mut wasm_full_us = Vec::new();
    let mut wasm_delta_us = Vec::new();
    let mut full_bytes = 0usize;
    let mut delta_bytes = 0usize;
    for _ in 0..7 {
        let t0 = Instant::now();
        let full = pgx2_wasm::compile_full_page_wasm_commands(&scene2.pages[0], 96);
        wasm_full_us.push(t0.elapsed().as_micros());
        full_bytes = full.bytes.len();

        let mut vp_iter = pgx2_wasm::WasmIncrementalViewport::new(96);
        let _ = vp_iter.compile_next_frame(&scene1.pages[0]);
        let t1 = Instant::now();
        let delta = vp_iter.compile_next_frame(&scene2.pages[0]);
        wasm_delta_us.push(t1.elapsed().as_micros());
        delta_bytes = delta.bytes.len();
    }
    let (wf_med, wf_min, wf_max) = median_u128(wasm_full_us);
    let (wd_med, wd_min, wd_max) = median_u128(wasm_delta_us);
    println!(
        "BENCH_WASM_DIRTY_TILE_CMD_ENCODE: full_med={}us ({}..{}, {}B) | dirty_tile_med={}us ({}..{}, {}B)",
        wf_med, wf_min, wf_max, full_bytes, wd_med, wd_min, wd_max, delta_bytes
    );

    let mut fuzz_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let summary = pgx2_corpus::run_deterministic_fuzz_campaign(0x5047_5832, 512, &seed_pages);
        fuzz_us.push(t0.elapsed().as_micros());
        assert_eq!(summary.panic_count, 0);
    }
    let (fz_med, fz_min, fz_max) = median_u128(fuzz_us);
    println!(
        "BENCH_CORPUS_FAIL_CLOSED_FUZZ_512: med={}us ({}..{}) | panics=0",
        fz_med, fz_min, fz_max
    );
    Ok(())
}
