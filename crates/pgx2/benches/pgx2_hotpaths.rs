#![forbid(unsafe_code)]

//! Pure-Rust zero-dependency benchmark harness (`harness = false`) exercising
//! PGX2 hot paths: IWA/Snappy SWAR codec, `BitRankUtfIndex`, `Bloom256`,
//! `4x4` POPCNT path rasterizer, and the Cost-Based Query Optimizer.

use pgx2::{DocumentBuilder, Dpi, Utf16Offset};
use pgx2_contracts::SecurityBudget;
use pgx2_drawable::{ColorRgba8, FillRule};
use pgx2_edit::{BitRankUtfIndex, EditorSession};
use pgx2_layout::LayoutConfig;
use pgx2_query::{
    BlockMaxWandCorpusIndex, Bloom256, CostBasedQueryPlanner, CostModel, LogicalPlan,
    QueryOptimizer,
};
use pgx2_raster::{BlendMode, PaintShader, RasterCanvas, RasterPath2D, StrokeStylePx};
use pgx2_snappy::{compress_iwa_chunks, decompress_iwa_chunks, DEFAULT_MAX_STREAM_BYTES};
use std::hint::black_box;
use std::time::Instant;

fn bench_loop<F: FnMut()>(name: &str, iters: usize, mut f: F) {
    for _ in 0..3 {
        f();
    }
    let t0 = Instant::now();
    for _ in 0..iters {
        f();
    }
    let elapsed_ns = t0.elapsed().as_nanos();
    let per_iter_us = (elapsed_ns as f64) / (iters.max(1) as f64) / 1_000.0;
    println!(
        "BENCH {:34} iters={:5} total_ms={:7.2} avg_us={:8.2}",
        name,
        iters,
        (elapsed_ns as f64) / 1_000_000.0,
        per_iter_us
    );
}

fn main() {
    let budget = SecurityBudget::strict_default();

    let mut payload = Vec::with_capacity(128 * 1024);
    for i in 0..2048u32 {
        payload.extend_from_slice(
            format!(
                "PGX2-IWA-SNAPPY-SWAR-RECORD-{:04}: 한글/English/Emoji 🚀 1234567890\n",
                i
            )
            .as_bytes(),
        );
    }
    let compressed = compress_iwa_chunks(&payload);
    bench_loop("snappy_swar_compress_128k", 40, || {
        let out = compress_iwa_chunks(black_box(&payload));
        black_box(out.len());
    });
    bench_loop("snappy_swar_decompress_128k", 80, || {
        let out = decompress_iwa_chunks(black_box(&compressed), DEFAULT_MAX_STREAM_BYTES)
            .unwrap_or_default();
        black_box(out.len());
    });

    let mut unicode_text = String::with_capacity(64 * 1024);
    for i in 0..1024 {
        unicode_text.push_str(&format!(
            "문단 {} — IWA (.pages) UTF-16 rank/select 🚀 {:?}\n",
            i,
            i % 17
        ));
    }
    let rank_idx = BitRankUtfIndex::build(&unicode_text);
    let total_u16 = rank_idx.total_utf16().0;
    bench_loop("bitrank_utf16_to_utf8_x256", 200, || {
        let mut acc = 0usize;
        for step in 0..256u32 {
            let off = (step * 97) % total_u16.max(1);
            if let Ok(u8_off) = rank_idx.to_utf8(black_box(Utf16Offset(off))) {
                acc = acc.wrapping_add(u8_off.0);
            }
        }
        black_box(acc);
    });

    let mut bloom = Bloom256::empty();
    let mut query_mask = Bloom256::empty();
    let tokens = [
        "revenue",
        "forecast",
        "korean",
        "매출원가",
        "typography",
        "hostshell",
        "pages",
        "snappy",
    ];
    for t in &tokens {
        bloom.insert_token(t);
    }
    query_mask.insert_token("revenue");
    query_mask.insert_token("매출원가");

    let mut wand = BlockMaxWandCorpusIndex::new();
    for doc_id in 0..128u32 {
        let body = format!(
            "Document {} revenue forecast typography 매출원가 section {}",
            doc_id,
            doc_id % 9
        );
        let _ = wand.index_text_document(
            &format!("doc-{}.pages", doc_id),
            &format!("Title {}", doc_id),
            &body,
            &budget,
        );
    }
    bench_loop("bloom256_probe_x1024", 400, || {
        let mut hits = 0usize;
        for _ in 0..1024usize {
            if bloom.contains_all_bits(black_box(&query_mask)) {
                hits += 1;
            }
        }
        black_box(hits);
    });
    bench_loop("block_max_wand_top10_128docs", 200, || {
        let (hits, _) = wand.search_block_max_wand_topk(black_box("revenue forecast 매출원가"), 10);
        black_box(hits.len());
    });

    let circle = RasterPath2D::circle_px(180.0, 180.0, 120.0);
    let rect = RasterPath2D::rounded_rect_px(40.0, 40.0, 320.0, 240.0, 16.0);
    bench_loop("raster_4x4_popcnt_fill_stroke", 40, || {
        if let Ok(mut canvas) = RasterCanvas::new_rgba(400, 360, 96, ColorRgba8::WHITE, &budget) {
            let _ = canvas.fill_path(
                &rect,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::rgb(235, 242, 250)),
                BlendMode::SrcOver,
                &budget,
            );
            let _ = canvas.fill_path(
                &circle,
                FillRule::NonZero,
                &PaintShader::Solid(ColorRgba8::rgb(52, 120, 246)),
                BlendMode::SrcOver,
                &budget,
            );
            let _ = canvas.stroke_path(
                &circle,
                &StrokeStylePx::solid(2.5),
                &PaintShader::Solid(ColorRgba8::rgb(15, 23, 42)),
                BlendMode::SrcOver,
                &budget,
            );
            black_box(canvas.rgba.len());
        }
    });

    let mut builder = DocumentBuilder::a4_korean().heading1("Query Optimizer Benchmark");
    for i in 0..40 {
        builder = builder.paragraph(&format!(
            "Paragraph {}: deterministic incremental relayout and cost-based query optimization.",
            i
        ));
    }
    if let Ok(ed) = builder.build_editor() {
        let (sess, _) = ed.into_session_and_layout_config();
        let mut session = EditorSession::new(sess.doc);
        let mut optimizer = QueryOptimizer::new();
        let cfg = LayoutConfig::default();
        let _ = optimizer.execute_incremental_layout(&mut session, &cfg, Dpi::Css96);
        let planner = CostBasedQueryPlanner::new(CostModel::default());
        bench_loop("cost_based_query_optimizer_plan", 500, || {
            let plan = optimizer.optimize(
                &session.doc,
                &session.dirty_paragraphs,
                &LogicalPlan::IncrementalRelayout { dpi: Dpi::Css96 },
            );
            let qplan = planner.plan(&wand, "revenue forecast 매출원가", None, 10, true);
            black_box((plan.active_components, qplan.top_k));
        });
    }
}
