#![forbid(unsafe_code)]

//! Wave 1-5 interleaved performance benchmarks for `pgx2-cli`.

use crate::hygiene::resolve_korean_fonts;
use pgx2::pgx2_container::{crc32_ieee, read_zip_entries};
use pgx2::pgx2_crypto::{pbkdf2_hmac_sha1_midstate, pbkdf2_hmac_sha1_naive};
use pgx2::pgx2_edit::BitRankUtfIndex;
use pgx2::pgx2_layout::{naive_resolve_band_scan, paginate_document, LayoutConfig};
use pgx2::pgx2_legacy09::{gunzip_bytes, gzip_compress_bytes};
use pgx2::pgx2_snappy::{compress_iwa_chunks, decompress_iwa_chunks, DEFAULT_MAX_STREAM_BYTES};
use pgx2::pgx2_wire::{decode_projected_message, RawMessage};
use pgx2::prelude::*;
use pgx2::{
    decode_image, naive_alpha_row_bounds_rgba, naive_polygon_line_wrap, probe_image_header,
    sha256_digest, Affine2DQ26, ColumnMask, ContourBandPlacement, ContourObstacle,
    FloatingWrapBitGrid, LinkedThreadFlowEngine, ObjectId, OpenTypeMetrics, PagesDocument,
    PointQ26, Q26Pt, Utf8Offset, WrapObstacle,
};
use std::fs;
use std::path::Path;
use std::time::Instant;

fn naive_crc32_bitwise(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn naive_dense_utf_index(text: &str) -> (Vec<Option<usize>>, Vec<Option<u32>>) {
    let mut u16_to_u8 = Vec::with_capacity(text.len() + 1);
    let mut u8_to_u16 = vec![None; text.len() + 1];
    let mut cu = 0u32;
    for (b, ch) in text.char_indices() {
        u8_to_u16[b] = Some(cu);
        u16_to_u8.push(Some(b));
        if ch.len_utf16() == 2 {
            u16_to_u8.push(None);
        }
        cu += ch.len_utf16() as u32;
    }
    u8_to_u16[text.len()] = Some(cu);
    u16_to_u8.push(Some(text.len()));
    (u16_to_u8, u8_to_u16)
}

fn naive_cmap_linear_lookup(face: &FontFace, ch: char) -> u16 {
    face.cmap.lookup_unindexed_slow(ch)
}

pub(crate) fn median_u128(mut v: Vec<u128>) -> (u128, u128, u128) {
    if v.is_empty() {
        return (0, 0, 0);
    }
    v.sort_unstable();
    (v[v.len() / 2], v[0], v.last().copied().unwrap_or(0))
}

pub(crate) fn run_interleaved_benchmarks() -> Result<(), String> {
    let unit = "순수 Rust IWA (.pages) 문서 편집기 엔진 pgx2 비트 최적화 및 쿼리 플래너 성능 기준선 측정 문단입니다. 🦀 ABC 12345!\n";
    let large_text = unit.repeat(2000);
    let raw_bytes = large_text.as_bytes();

    let mut crc_naive_us = Vec::new();
    let mut crc_slice4_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let c1 = naive_crc32_bitwise(raw_bytes);
        crc_naive_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let c2 = crc32_ieee(raw_bytes);
        crc_slice4_us.push(t1.elapsed().as_micros());
        assert_eq!(c1, c2);
    }

    let mut snap_comp_us = Vec::new();
    let mut snap_dec_us = Vec::new();
    let mut comp_len = 0usize;
    for _ in 0..7 {
        let t0 = Instant::now();
        let comp = compress_iwa_chunks(raw_bytes);
        snap_comp_us.push(t0.elapsed().as_micros());
        comp_len = comp.len();

        let t1 = Instant::now();
        let dec = decompress_iwa_chunks(&comp, DEFAULT_MAX_STREAM_BYTES)
            .map_err(|e| format!("{:?}", e))?;
        snap_dec_us.push(t1.elapsed().as_micros());
        assert_eq!(dec.len(), raw_bytes.len());
    }

    let mut gz_comp_us = Vec::new();
    let mut gz_dec_us = Vec::new();
    let mut gz_len = 0usize;
    let budget = SecurityBudget::strict_default();
    for _ in 0..7 {
        let t0 = Instant::now();
        let gz = gzip_compress_bytes(raw_bytes);
        gz_comp_us.push(t0.elapsed().as_micros());
        gz_len = gz.len();

        let t1 = Instant::now();
        let plain = gunzip_bytes(&gz, &budget).map_err(|e| format!("{:?}", e))?;
        gz_dec_us.push(t1.elapsed().as_micros());
        assert_eq!(plain.len(), raw_bytes.len());
    }

    let mut pbkdf_naive_us = Vec::new();
    let mut pbkdf_midstate_us = Vec::new();
    for _ in 0..7 {
        let mut k1 = [0u8; 16];
        let t0 = Instant::now();
        pbkdf2_hmac_sha1_naive(b"Biscuit1987", b"762bb8ba157d2438", 10_000, &mut k1);
        pbkdf_naive_us.push(t0.elapsed().as_micros());

        let mut k2 = [0u8; 16];
        let t1 = Instant::now();
        pbkdf2_hmac_sha1_midstate(b"Biscuit1987", b"762bb8ba157d2438", 10_000, &mut k2);
        pbkdf_midstate_us.push(t1.elapsed().as_micros());
        assert_eq!(k1, k2);
    }

    let mut utf_dense_us = Vec::new();
    let mut utf_bitrank_us = Vec::new();
    let mut dense_mem = 0usize;
    let mut bitrank_mem = 0usize;
    for _ in 0..7 {
        let t0 = Instant::now();
        let (v1, v2) = naive_dense_utf_index(&large_text);
        utf_dense_us.push(t0.elapsed().as_micros());
        dense_mem = v1.capacity() * std::mem::size_of::<Option<usize>>()
            + v2.capacity() * std::mem::size_of::<Option<u32>>();

        let t1 = Instant::now();
        let br = BitRankUtfIndex::build(&large_text);
        utf_bitrank_us.push(t1.elapsed().as_micros());
        bitrank_mem = br.heap_bytes();
        assert_eq!(
            br.to_utf16(Utf8Offset(large_text.len()))
                .map_err(|e| format!("{:?}", e))?
                .0,
            (v1.len() - 1) as u32
        );
    }

    let mut msg = RawMessage::default();
    msg.set_varint(1, 1001);
    msg.set_bytes(3, raw_bytes.to_vec());
    for f in 10..40 {
        msg.set_bytes(f, vec![0x5A; 2048]);
    }
    msg.set_varint(44, 99);
    let wire_blob = msg.encode();

    let mut wire_full_us = Vec::new();
    let mut wire_proj_us = Vec::new();
    let mask = ColumnMask::from_fields(&[1, 44]);
    for _ in 0..7 {
        let t0 = Instant::now();
        let full = RawMessage::decode(&wire_blob).map_err(|e| format!("{:?}", e))?;
        wire_full_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let (proj, _) =
            decode_projected_message(&wire_blob, mask).map_err(|e| format!("{:?}", e))?;
        wire_proj_us.push(t1.elapsed().as_micros());
        assert_eq!(full.get_varint(44), proj.get_varint(44));
    }

    let obstacles: Vec<WrapObstacle> = (0..12)
        .map(|k| WrapObstacle {
            shape_id: ObjectId(9000 + k),
            x_left_q26: (190 + ((k as i32) % 3) * 20) * 64,
            x_right_q26: (370 + ((k as i32) % 3) * 20) * 64,
            y_top_q26: (680 + (k as i32) * 14) * 64,
            y_bottom_q26: (710 + (k as i32) * 14) * 64,
            full_width_barrier: false,
        })
        .collect();
    let mut bitgrid = FloatingWrapBitGrid::new();
    for &o in &obstacles {
        bitgrid.insert_obstacle(o);
    }
    let mut wrap_naive_ns = Vec::new();
    let mut wrap_bitgrid_ns = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let mut acc_naive = 0usize;
        for _page in 0..90 {
            for ln in 0..128 {
                let y = (58 + ln * 6) * 64;
                if !matches!(
                    naive_resolve_band_scan(&obstacles, 54 * 64, 234 * 64, y, 16 * 64, 48 * 64),
                    pgx2::BandPlacement::Unobstructed
                ) {
                    acc_naive += 1;
                }
            }
        }
        wrap_naive_ns.push(t0.elapsed().as_nanos());

        let t1 = Instant::now();
        let mut acc_fast = 0usize;
        for _page in 0..90 {
            for ln in 0..128 {
                let y = (58 + ln * 6) * 64;
                if !matches!(
                    bitgrid.resolve_band(54 * 64, 234 * 64, y, 16 * 64, 48 * 64),
                    pgx2::BandPlacement::Unobstructed
                ) {
                    acc_fast += 1;
                }
            }
        }
        wrap_bitgrid_ns.push(t1.elapsed().as_nanos());
        assert_eq!(acc_naive, acc_fast);
    }

    let mut enc_full_us = Vec::new();
    let mut enc_sel_us = Vec::new();
    let mut pruned_members = 0usize;
    let mut pruned_cipher_bytes = 0usize;
    let magnetar_path = Path::new("fixtures/samples/iwaread_go-magnetar.pages");
    if magnetar_path.exists() {
        let mag_bytes = fs::read(magnetar_path).map_err(|e| format!("{:?}", e))?;
        let mut mag_ed = Editor::open_bytes(&mag_bytes).map_err(|e| format!("{:?}", e))?;
        let seed = sha256_digest(b"bench-iwpv2-seed");
        let enc_mag = mag_ed
            .save_encrypted_pages_bytes_with_options("BenchSecret#1", Some("bench"), 200, &seed)
            .map_err(|e| format!("{:?}", e))?;
        for _ in 0..7 {
            let t0 = Instant::now();
            let full_ed = Editor::open_bytes_with_password(&enc_mag, "BenchSecret#1")
                .map_err(|e| format!("{:?}", e))?;
            let full_len = full_ed.session.snapshot().text.len();
            enc_full_us.push(t0.elapsed().as_micros());

            let t1 = Instant::now();
            let (sel_ed, _plan, dstats) =
                Editor::open_encrypted_projected(&enc_mag, "BenchSecret#1", false, false)
                    .map_err(|e| format!("{:?}", e))?;
            let sel_len = sel_ed.session.snapshot().text.len();
            enc_sel_us.push(t1.elapsed().as_micros());
            assert_eq!(full_len, sel_len);
            pruned_members = dstats.pruned_encrypted_members;
            pruned_cipher_bytes = dstats.pruned_ciphertext_bytes;
        }
    }

    let (reg_ttc, bld_ttc) = resolve_korean_fonts();
    let mut cmap_naive_us = Vec::new();
    let mut cmap_fast_us = Vec::new();
    let mut shape_cold_us = Vec::new();
    let mut shape_cached_us = Vec::new();
    let mut shape_cache_hits = 0usize;
    let mut outline_extract_us = Vec::new();

    if reg_ttc.exists() {
        if let Ok(face) = FontFace::load_preferred_face(&reg_ttc, "Regular", &budget) {
            let probe_chars: Vec<char> = large_text.chars().take(120_000).collect();
            for _ in 0..7 {
                let t0 = Instant::now();
                let mut sum_n = 0u64;
                for &ch in &probe_chars {
                    sum_n = sum_n.wrapping_add(naive_cmap_linear_lookup(&face, ch) as u64);
                }
                cmap_naive_us.push(t0.elapsed().as_micros());

                let t1 = Instant::now();
                let mut sum_f = 0u64;
                for &ch in &probe_chars {
                    sum_f = sum_f.wrapping_add(face.glyph_id(ch) as u64);
                }
                cmap_fast_us.push(t1.elapsed().as_micros());
                assert_eq!(sum_n, sum_f);
            }

            let sample_paras: Vec<String> = (0..180)
                .map(|i| {
                    format!(
                        "{}절: 순수 Rust OpenType GSUB GPOS 조판과 2048슬롯 단어 캐시 AVATAR office 성능 측정입니다.",
                        (i % 12) + 1
                    )
                })
                .collect();
            let feats = OpenTypeFeatureSet::standard_horizontal();
            let q12 = Q26Pt::from_int_pt(12);
            for _ in 0..7 {
                let t0 = Instant::now();
                let mut adv_cold = 0i64;
                for p in &sample_paras {
                    let mut empty_cache = ShapingWordCache::new();
                    let sl = TextShaper::shape_line_single_face(
                        p,
                        0,
                        &face,
                        q12,
                        &feats,
                        ParagraphDirection::LeftToRight,
                        &mut empty_cache,
                    );
                    adv_cold += sl.total_advance.0 as i64;
                }
                shape_cold_us.push(t0.elapsed().as_micros());

                let t1 = Instant::now();
                let mut warm_cache = ShapingWordCache::new();
                let mut adv_warm = 0i64;
                for p in &sample_paras {
                    let sl = TextShaper::shape_line_single_face(
                        p,
                        0,
                        &face,
                        q12,
                        &feats,
                        ParagraphDirection::LeftToRight,
                        &mut warm_cache,
                    );
                    adv_warm += sl.total_advance.0 as i64;
                }
                shape_cached_us.push(t1.elapsed().as_micros());
                shape_cache_hits = warm_cache.hits;
                assert_eq!(adv_cold, adv_warm);
            }

            let outline_gids: Vec<u16> = "순수러스트문서엔진조판베지어곡선ABCDEFGH12345"
                .chars()
                .map(|c| face.glyph_id(c))
                .filter(|&g| g != 0)
                .cycle()
                .take(400)
                .collect();
            for _ in 0..7 {
                let t0 = Instant::now();
                let mut total_cmds = 0usize;
                for &gid in &outline_gids {
                    let out = face
                        .extract_scaled_outline(gid, q12, PointQ26::default(), false)
                        .map_err(|e| format!("{:?}", e))?;
                    total_cmds += out.commands.len();
                }
                outline_extract_us.push(t0.elapsed().as_micros());
                assert!(total_cmds > 400);
            }
        }
    }

    let doc_text = (0..180)
        .map(|i| format!("{}번째 문단: {}", i + 1, unit.trim_end()))
        .collect::<Vec<_>>()
        .join("\n");

    let mut full_doc =
        pgx2::PagesDocument::new_blank_korean_a4(&doc_text).map_err(|e| format!("{:?}", e))?;
    let mut cfg = LayoutConfig::default();
    if reg_ttc.exists() {
        cfg.regular_font = OpenTypeMetrics::load_path(&reg_ttc, "KR").ok();
    }
    if bld_ttc.exists() {
        cfg.bold_font = OpenTypeMetrics::load_path(&bld_ttc, "KR").ok();
    }

    let mut editor = Editor::from_session(
        pgx2::EditorSession::new(
            pgx2::PagesDocument::new_blank_korean_a4(&doc_text).map_err(|e| format!("{:?}", e))?,
        ),
        cfg.clone(),
    );
    let _ = editor.layout(Dpi::Css96).map_err(|e| format!("{:?}", e))?;

    let mut layout_unopt_us = Vec::new();
    let mut layout_opt_us = Vec::new();
    let mut last_analyze = None;
    for iter in 0..7 {
        let t0 = Instant::now();
        let sg_full = paginate_document(&mut full_doc, &cfg).map_err(|e| format!("{:?}", e))?;
        layout_unopt_us.push(t0.elapsed().as_micros());

        let rep = if iter % 2 == 0 { "수정A" } else { "수정B" };
        let t1 = Instant::now();
        editor
            .session
            .replace_text_utf16(Utf16Offset(0), Utf16Offset(3), rep, "keystroke")
            .map_err(|e| format!("{:?}", e))?;
        let (sg_inc, analyze) = editor
            .explain_analyze_layout(Dpi::Css96)
            .map_err(|e| format!("{:?}", e))?;
        layout_opt_us.push(t1.elapsed().as_micros());
        assert_eq!(sg_full.pages.len(), sg_inc.pages.len());
        last_analyze = Some(analyze);
    }

    let (cn_m, cn_min, cn_max) = median_u128(crc_naive_us);
    let (cs_m, cs_min, cs_max) = median_u128(crc_slice4_us);
    let (sc_m, sc_min, sc_max) = median_u128(snap_comp_us);
    let (sd_m, sd_min, sd_max) = median_u128(snap_dec_us);
    let (gc_m, gc_min, gc_max) = median_u128(gz_comp_us);
    let (gd_m, gd_min, gd_max) = median_u128(gz_dec_us);
    let (pn_m, pn_min, pn_max) = median_u128(pbkdf_naive_us);
    let (pm_m, pm_min, pm_max) = median_u128(pbkdf_midstate_us);
    let (ud_m, ud_min, ud_max) = median_u128(utf_dense_us);
    let (ub_m, ub_min, ub_max) = median_u128(utf_bitrank_us);
    let (wf_m, wf_min, wf_max) = median_u128(wire_full_us);
    let (wp_m, wp_min, wp_max) = median_u128(wire_proj_us);
    let (wn_m, wn_min, wn_max) = median_u128(wrap_naive_ns);
    let (wb_m, wb_min, wb_max) = median_u128(wrap_bitgrid_ns);
    let (lu_m, lu_min, lu_max) = median_u128(layout_unopt_us);
    let (lo_m, lo_min, lo_max) = median_u128(layout_opt_us);

    println!(
        "BENCH_PAYLOAD bytes={} snappy_iwa_bytes={} gzip_09_bytes={}",
        raw_bytes.len(),
        comp_len,
        gz_len
    );
    println!(
        "BENCH_CRC32_304KB naive_us={} ({}..{}) slice4_us={} ({}..{}) speedup={:.2}x",
        cn_m,
        cn_min,
        cn_max,
        cs_m,
        cs_min,
        cs_max,
        (cn_m as f64) / (cs_m.max(1) as f64)
    );
    println!(
        "BENCH_SNAPPY_SWAR_304KB comp_us={} ({}..{}) dec_us={} ({}..{})",
        sc_m, sc_min, sc_max, sd_m, sd_min, sd_max
    );
    println!(
        "BENCH_GZIP_SWAR_304KB comp_us={} ({}..{}) dec_us={} ({}..{})",
        gc_m, gc_min, gc_max, gd_m, gd_min, gd_max
    );
    println!(
        "BENCH_PBKDF2_SHA1_10K naive_hmac_us={} ({}..{}) midstate_reg_us={} ({}..{}) speedup={:.2}x",
        pn_m,
        pn_min,
        pn_max,
        pm_m,
        pm_min,
        pm_max,
        (pn_m as f64) / (pm_m.max(1) as f64)
    );
    println!(
        "BENCH_UTF_INDEX_304KB dense_us={} ({}..{}, mem={}B) bitrank_popcnt_us={} ({}..{}, mem={}B) speedup={:.2}x mem_reduction={:.1}x",
        ud_m,
        ud_min,
        ud_max,
        dense_mem,
        ub_m,
        ub_min,
        ub_max,
        bitrank_mem,
        (ud_m as f64) / (ub_m.max(1) as f64),
        (dense_mem as f64) / (bitrank_mem.max(1) as f64)
    );
    println!(
        "BENCH_WIRE_PROJECTION_366KB full_decode_us={} ({}..{}) bitmask_proj_us={} ({}..{}) speedup={:.2}x",
        wf_m,
        wf_min,
        wf_max,
        wp_m,
        wp_min,
        wp_max,
        (wf_m as f64) / (wp_m.max(1) as f64)
    );
    println!(
        "BENCH_WRAP_BITGRID_11520Q naive_us={:.1} ({:.1}..{:.1}) bitgrid_u64x4_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
        (wn_m as f64) / 1000.0,
        (wn_min as f64) / 1000.0,
        (wn_max as f64) / 1000.0,
        (wb_m as f64) / 1000.0,
        (wb_min as f64) / 1000.0,
        (wb_max as f64) / 1000.0,
        (wn_m as f64) / (wb_m.max(1) as f64)
    );
    if !enc_full_us.is_empty() {
        let (ef_m, ef_min, ef_max) = median_u128(enc_full_us);
        let (es_m, es_min, es_max) = median_u128(enc_sel_us);
        println!(
            "BENCH_ENCRYPTED_QUERY_PRUNING_99M full_decrypt_us={} ({}..{}) selective_pruned_us={} ({}..{}) pruned_members={} pruned_bytes={}B speedup={:.2}x",
            ef_m,
            ef_min,
            ef_max,
            es_m,
            es_min,
            es_max,
            pruned_members,
            pruned_cipher_bytes,
            (ef_m as f64) / (es_m.max(1) as f64)
        );
    }
    if !cmap_naive_us.is_empty() {
        let (cmn_m, cmn_min, cmn_max) = median_u128(cmap_naive_us);
        let (cmf_m, cmf_min, cmf_max) = median_u128(cmap_fast_us);
        println!(
            "BENCH_CMAP_BITMAP_120KC linear_us={} ({}..{}) ascii_lut_bmp_bitmap_us={} ({}..{}) speedup={:.2}x",
            cmn_m,
            cmn_min,
            cmn_max,
            cmf_m,
            cmf_min,
            cmf_max,
            (cmn_m as f64) / (cmf_m.max(1) as f64)
        );
    }
    if !shape_cold_us.is_empty() {
        let (shc_m, shc_min, shc_max) = median_u128(shape_cold_us);
        let (shw_m, shw_min, shw_max) = median_u128(shape_cached_us);
        println!(
            "BENCH_SHAPER_WORD_CACHE_180P uncached_us={} ({}..{}) cached_2048_us={} ({}..{}) word_hits={} speedup={:.2}x",
            shc_m,
            shc_min,
            shc_max,
            shw_m,
            shw_min,
            shw_max,
            shape_cache_hits,
            (shc_m as f64) / (shw_m.max(1) as f64)
        );
    }
    if !outline_extract_us.is_empty() {
        let (oe_m, oe_min, oe_max) = median_u128(outline_extract_us);
        println!(
            "BENCH_OUTLINE_BEZIER_400G extract_scale_q26_us={} ({}..{}) per_glyph_ns={}",
            oe_m,
            oe_min,
            oe_max,
            (oe_m * 1000) / 400
        );
    }
    println!(
        "BENCH_KEYSTROKE_E2E_180P full_relayout_us={} ({}..{}) cow_fastpatch_us={} ({}..{}) speedup={:.2}x",
        lu_m,
        lu_min,
        lu_max,
        lo_m,
        lo_min,
        lo_max,
        (lu_m as f64) / (lo_m.max(1) as f64)
    );
    if let Some(rep) = last_analyze {
        print!("{}", rep.format_tree(&editor.optimizer.stats));
    }
    run_wave3_image_and_drawable_benchmarks(&budget)
}

pub(crate) fn run_wave3_image_and_drawable_benchmarks(
    budget: &SecurityBudget,
) -> Result<(), String> {
    let mut real_jpegs: Vec<Vec<u8>> = Vec::new();
    if let Ok(entries) = fs::read_dir("fixtures/samples") {
        let mut paths: Vec<std::path::PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("pages") && p.is_file())
            .collect();
        paths.sort();
        for sp in paths {
            if let Ok(zbytes) = fs::read(&sp) {
                if let Ok(zentries) = read_zip_entries(&zbytes) {
                    for (ename, ebytes) in zentries {
                        if ename.ends_with(".jpg") || ename.ends_with(".jpeg") {
                            real_jpegs.push(ebytes);
                        }
                    }
                }
            }
        }
    }
    if !real_jpegs.is_empty() {
        let mut full_dec_us = Vec::new();
        let mut header_probe_us = Vec::new();
        let mut total_pixels = 0u64;
        for _ in 0..7 {
            let t0 = Instant::now();
            let mut px_dec = 0u64;
            for jb in &real_jpegs {
                let img = decode_image(jb, budget).map_err(|e| format!("{:?}", e))?;
                px_dec += (img.width as u64) * (img.height as u64);
            }
            full_dec_us.push(t0.elapsed().as_micros());

            let t1 = Instant::now();
            let mut px_hdr = 0u64;
            for jb in &real_jpegs {
                let hdr = probe_image_header(jb, budget).map_err(|e| format!("{:?}", e))?;
                px_hdr += (hdr.width as u64) * (hdr.height as u64);
            }
            header_probe_us.push(t1.elapsed().as_micros());
            assert_eq!(px_dec, px_hdr);
            total_pixels = px_hdr;
        }
        let (fd_m, fd_min, fd_max) = median_u128(full_dec_us);
        let (hp_m, hp_min, hp_max) = median_u128(header_probe_us);
        println!(
            "BENCH_IMAGE_HEADER_PROBE_18JPG count={} total_pixels={} full_idct_decode_us={} ({}..{}) lazy_header_probe_us={} ({}..{}) speedup={:.1}x",
            real_jpegs.len(),
            total_pixels,
            fd_m,
            fd_min,
            fd_max,
            hp_m,
            hp_min,
            hp_max,
            (fd_m as f64) / (hp_m.max(1) as f64)
        );
    }

    let mut sil_rgba = vec![0u8; 512 * 512 * 4];
    for y in 0..512u32 {
        let dy = (y as i32) - 256;
        for x in 0..512u32 {
            let dx = (x as i32) - 256;
            if dx * dx + dy * dy <= 210 * 210 {
                let idx = ((y * 512 + x) * 4) as usize;
                sil_rgba[idx..idx + 4].copy_from_slice(&[24, 96, 210, 255]);
            }
        }
    }
    let sil = RasterImage::new_rgba(512, 512, sil_rgba).map_err(|e| format!("{:?}", e))?;
    let mut alpha_naive_us = Vec::new();
    let mut alpha_bitgrid_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let mut sum_n = 0u64;
        for _pass in 0..8 {
            for y in 0..512u32 {
                if let Some((l, r)) = naive_alpha_row_bounds_rgba(512, 512, &sil.rgba, 16, y) {
                    sum_n += (l + r) as u64;
                }
            }
        }
        alpha_naive_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let grid = sil.alpha_bitgrid(16);
        let mut sum_b = 0u64;
        for _pass in 0..8 {
            for y in 0..512u32 {
                if let Some((l, r)) = grid.row_x_bounds(y) {
                    sum_b += (l + r) as u64;
                }
            }
        }
        alpha_bitgrid_us.push(t1.elapsed().as_micros());
        assert_eq!(sum_n, sum_b);
    }
    let (an_m, an_min, an_max) = median_u128(alpha_naive_us);
    let (ab_m, ab_min, ab_max) = median_u128(alpha_bitgrid_us);
    println!(
        "BENCH_ALPHA_BITGRID_512PX_8X naive_rgba_scan_us={} ({}..{}) bitgrid_tzcnt_lzcnt_us={} ({}..{}) speedup={:.2}x",
        an_m,
        an_min,
        an_max,
        ab_m,
        ab_min,
        ab_max,
        (an_m as f64) / (ab_m.max(1) as f64)
    );

    let mut contour_obs = Vec::new();
    for k in 0..8u64 {
        let spec = if k % 2 == 0 {
            ParametricPresetSpec::with_star(5, 0.44)
        } else {
            ParametricPresetSpec::for_kind(PresetShapeKind::Diamond)
        };
        let frame = RectF32::from_xywh(
            190.0 + ((k % 3) as f32) * 18.0,
            90.0 + (k as f32) * 72.0,
            140.0,
            62.0,
        );
        let path = spec.build_bezier_path(frame);
        let rot = Affine2DQ26::rotation_deg_around(
            (k as f32) * 15.0,
            PointQ26::from_pt_f32(frame.min_x + 70.0, frame.min_y + 31.0),
        );
        let obs = ContourObstacle::from_bezier_path(
            ObjectId(9500 + k),
            &path,
            rot,
            8.0,
            WrapFitMode::AroundContour,
            WrapSidePolicy::BothSides,
            FillRule::NonZero,
        );
        contour_obs.push(obs);
    }
    let cgrid = ContourWrapBitGrid::build_from_obstacles(&contour_obs);
    let mut cwrap_naive_ns = Vec::new();
    let mut cwrap_bitgrid_ns = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let mut hits_n = 0usize;
        for _page in 0..90 {
            for ln in 0..128 {
                let y = (58 + ln * 6) * 64;
                if !matches!(
                    naive_polygon_line_wrap(&contour_obs, 54 * 64, 240 * 64, y, 14 * 64, 40 * 64),
                    ContourBandPlacement::Unobstructed
                ) {
                    hits_n += 1;
                }
            }
        }
        cwrap_naive_ns.push(t0.elapsed().as_nanos());

        let t1 = Instant::now();
        let mut hits_b = 0usize;
        for _page in 0..90 {
            for ln in 0..128 {
                let y = (58 + ln * 6) * 64;
                if !matches!(
                    cgrid.resolve_band(54 * 64, 240 * 64, y, 14 * 64, 40 * 64),
                    ContourBandPlacement::Unobstructed
                ) {
                    hits_b += 1;
                }
            }
        }
        cwrap_bitgrid_ns.push(t1.elapsed().as_nanos());
        assert_eq!(hits_n, hits_b);
    }
    let (cwn_m, cwn_min, cwn_max) = median_u128(cwrap_naive_ns);
    let (cwb_m, cwb_min, cwb_max) = median_u128(cwrap_bitgrid_ns);
    println!(
        "BENCH_CONTOUR_WRAP_BITGRID_11520Q naive_poly_us={:.1} ({:.1}..{:.1}) presliced_bitgrid_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
        (cwn_m as f64) / 1000.0,
        (cwn_min as f64) / 1000.0,
        (cwn_max as f64) / 1000.0,
        (cwb_m as f64) / 1000.0,
        (cwb_min as f64) / 1000.0,
        (cwb_max as f64) / 1000.0,
        (cwn_m as f64) / (cwb_m.max(1) as f64)
    );

    {
        let mut graph = LinkedTextThreadGraph::new(ObjectId(9000));
        let mut frames = Vec::with_capacity(16);
        for idx in 0..16u32 {
            let mut lf = LinkedTextFrame::new_box(
                ObjectId(9100 + idx as u64),
                0,
                idx,
                ThreadColorTag::Purple,
                idx / 2,
                50.0 + ((idx % 2) as f32) * 250.0,
                70.0,
                230.0,
                320.0,
            );
            lf.columns = FrameColumnSpec::equal(2, 12.0);
            frames.push(lf);
        }
        let long_story = (0..160)
            .map(|i| format!("연결 프레임 다단 조판 벤치마크 {}번 문장입니다. ", i + 1))
            .collect::<String>();
        let tid = graph.create_thread(ObjectId(9200), ThreadColorTag::Purple, &long_story, frames);
        let budget = SecurityBudget::strict_default();
        let lcfg = LayoutConfig::default();
        let empty_wraps = std::collections::BTreeMap::new();
        let mut naive_thread_ns = Vec::with_capacity(7);
        let mut fast_thread_ns = Vec::with_capacity(7);
        for _ in 0..7 {
            let t0 = Instant::now();
            let mut naive_lines = 0usize;
            for _ in 0..16 {
                let mut wc = ShapingWordCache::default();
                let r = LinkedThreadFlowEngine::flow_all_threads(
                    &graph,
                    &empty_wraps,
                    &lcfg,
                    &mut wc,
                    &budget,
                )
                .map_err(|e| format!("{:?}", e))?;
                naive_lines += r.summaries.get(&tid).map(|s| s.total_lines).unwrap_or(0);
            }
            naive_thread_ns.push(t0.elapsed().as_nanos());

            let t1 = Instant::now();
            let mut wc = ShapingWordCache::default();
            let r_fast = LinkedThreadFlowEngine::flow_all_threads(
                &graph,
                &empty_wraps,
                &lcfg,
                &mut wc,
                &budget,
            )
            .map_err(|e| format!("{:?}", e))?;
            let occ = r_fast
                .summaries
                .get(&tid)
                .map(|s| s.capacity_mask.occupied_frame_count())
                .unwrap_or(0);
            fast_thread_ns.push(t1.elapsed().as_nanos());
            assert!(naive_lines > 0 && occ > 0);
        }
        let (nt_m, nt_min, nt_max) = median_u128(naive_thread_ns);
        let (ft_m, ft_min, ft_max) = median_u128(fast_thread_ns);
        println!(
            "BENCH_LINKED_THREAD_FLOW_16F naive_per_frame_reparse_us={:.1} ({:.1}..{:.1}) single_stream_bitmask_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            (nt_m as f64) / 1000.0,
            (nt_min as f64) / 1000.0,
            (nt_max as f64) / 1000.0,
            (ft_m as f64) / 1000.0,
            (ft_min as f64) / 1000.0,
            (ft_max as f64) / 1000.0,
            (nt_m as f64) / (ft_m.max(1) as f64)
        );
    }

    {
        let mut builder = DocumentBuilder::a4_korean();
        for idx in 0..48 {
            builder = builder
                .heading1(&format!("제{}장 고정점 목차 수렴 검증 섹션", idx + 1))
                .paragraph_justified("고정점 목차 조판기는 64비트 FNV-1a 페이지 번호 다이제스트가 일치하면 1패스에서 즉시 수렴 종료합니다.");
        }
        let mut ed = builder.build_editor().map_err(|e| format!("{:?}", e))?;
        ed.insert_table_of_contents("목차", TocScope::WholeDocument, None)
            .map_err(|e| format!("{:?}", e))?;
        let _ = ed.layout(Dpi::Css96).map_err(|e| format!("{:?}", e))?;

        let mut unmemo_toc_ns = Vec::with_capacity(7);
        let mut digest_toc_ns = Vec::with_capacity(7);
        for _ in 0..7 {
            let t0 = Instant::now();
            let s_full = paginate_document(&mut ed.session.doc, &LayoutConfig::default())
                .map_err(|e| format!("{:?}", e))?;
            unmemo_toc_ns.push(t0.elapsed().as_nanos());

            let t1 = Instant::now();
            let (s_fast, _) = ed.layout(Dpi::Css96).map_err(|e| format!("{:?}", e))?;
            digest_toc_ns.push(t1.elapsed().as_nanos());
            assert_eq!(s_full.toc_entries.len(), s_fast.toc_entries.len());
        }
        let (ut_m, ut_min, ut_max) = median_u128(unmemo_toc_ns);
        let (dt_m, dt_min, dt_max) = median_u128(digest_toc_ns);
        println!(
            "BENCH_TOC_FIXEDPOINT_CONVERGENCE_48H cold_fixedpoint_us={:.1} ({:.1}..{:.1}) digest_early_reuse_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            (ut_m as f64) / 1000.0,
            (ut_min as f64) / 1000.0,
            (ut_max as f64) / 1000.0,
            (dt_m as f64) / 1000.0,
            (dt_min as f64) / 1000.0,
            (dt_max as f64) / 1000.0,
            (ut_m as f64) / (dt_m.max(1) as f64)
        );
    }

    {
        let body_24p = (0..520)
            .map(|i| {
                format!(
                    "24페이지 다이제스트 재사용 벤치마크 {}번째 문단입니다. 변경된 마지막 페이지 1장만 SVG를 재생성하고 앞선 23장은 O(1) 비트마스크로 즉시 재사용합니다.",
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let doc24 =
            PagesDocument::new_blank_korean_a4(&body_24p).map_err(|e| format!("{:?}", e))?;
        let mut ed24 =
            Editor::from_session(pgx2::EditorSession::new(doc24), LayoutConfig::default());
        let (scene_a, _) = ed24.layout(Dpi::Css96).map_err(|e| format!("{:?}", e))?;
        let prev_svgs: Vec<String> = (0..scene_a.pages.len())
            .map(|i| {
                scene_a
                    .render_page_svg_dpi(i, Dpi::Css96)
                    .ok_or_else(|| "page svg out of range".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let prev_digests = scene_a.page_digests_fnv64.clone();
        let end_u16 = ed24.session.utf_index().total_utf16();
        ed24.session
            .replace_text_utf16(
                Utf16Offset(end_u16.0.saturating_sub(4)),
                end_u16,
                "갱신됨",
                "tail_patch",
            )
            .map_err(|e| format!("{:?}", e))?;
        let (scene_b, _) = ed24.layout(Dpi::Css96).map_err(|e| format!("{:?}", e))?;

        let mut full_svg_ns = Vec::with_capacity(7);
        let mut reuse_svg_ns = Vec::with_capacity(7);
        for _ in 0..7 {
            let t0 = Instant::now();
            let full_vec: Vec<String> = (0..scene_b.pages.len())
                .map(|i| {
                    scene_b
                        .render_page_svg_dpi(i, Dpi::Css96)
                        .ok_or_else(|| "page svg out of range".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?;
            full_svg_ns.push(t0.elapsed().as_nanos());

            let t1 = Instant::now();
            let (reused_vec, mask, _) = ed24.optimizer.execute_incremental_page_svgs(
                &ed24.session.doc,
                &ed24.session.dirty_paragraphs,
                &prev_svgs,
                &prev_digests,
                &scene_b,
                Dpi::Css96,
            );
            reuse_svg_ns.push(t1.elapsed().as_nanos());
            assert_eq!(full_vec.len(), reused_vec.len());
            assert_eq!(mask.changed_page_count(), 1);
        }
        let (fs_m, fs_min, fs_max) = median_u128(full_svg_ns);
        let (rs_m, rs_min, rs_max) = median_u128(reuse_svg_ns);
        println!(
            "BENCH_PAGE_PREFIX_REUSE_24P pages={} full_svg_emit_us={:.1} ({:.1}..{:.1}) prefix_digest_reuse_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            scene_b.pages.len(),
            (fs_m as f64) / 1000.0,
            (fs_min as f64) / 1000.0,
            (fs_max as f64) / 1000.0,
            (rs_m as f64) / 1000.0,
            (rs_min as f64) / 1000.0,
            (rs_max as f64) / 1000.0,
            (fs_m as f64) / (rs_m.max(1) as f64)
        );
    }
    Ok(())
}

pub(crate) fn run_wave5_table_calc_benchmarks() -> Result<(), String> {
    {
        let budget = SecurityBudget::batch_corpus();
        let mut sheet =
            TableSheetModel::new("원장 4096", 4096, 12, &budget).map_err(|e| format!("{:?}", e))?;
        sheet.configure_headers_footers(1, 1, 1, true, true);
        for c in 0..12u32 {
            sheet.set_cell_value(CellCoord::new(0, c), CalcValue::Text(format!("COL_{}", c)));
        }
        for r in 1..4095u32 {
            if (r % 2) == 1 {
                sheet.set_cell_value(
                    CellCoord::new(r, 0),
                    CalcValue::Text(format!("ACCT_{:04}", r)),
                );
                for c in 1..12u32 {
                    let val = ((r as f64) * 1.25) + ((c as f64) * 17.5);
                    sheet.set_cell_value(CellCoord::new(r, c), CalcValue::Number(val));
                }
            }
        }
        let packed = sheet.pack_bnc_v5_tiles();
        let empty_map = std::collections::BTreeMap::new();
        let mut full_decode_ns = Vec::with_capacity(7);
        let mut popcnt_proj_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            if (run & 1) == 0 {
                let t0 = Instant::now();
                let mut sum_a = 0.0f64;
                for tile in &packed.tiles {
                    for local_r in 0..256usize {
                        if let Some(enc_r) = &tile.rows[local_r] {
                            for c in 0..12usize {
                                if c < enc_r.col_offsets.len() {
                                    let off = enc_r.col_offsets[c];
                                    if off != 0xFFFF {
                                        if let Some(cur) = pgx2::BncV5Cursor::open(
                                            &enc_r.storage_buf,
                                            off as usize,
                                        ) {
                                            let rec =
                                                cur.decode_record(false, &empty_map, &empty_map);
                                            if c == 5 {
                                                if let CalcValue::Number(v) = rec.value {
                                                    sum_a += v;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                assert!(sum_a > 0.0);
                full_decode_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let mut proj = Vec::with_capacity(2048);
                for tile in &packed.tiles {
                    tile.project_column_f64_popcnt(5, &mut proj);
                }
                let sum_b: f64 = proj.iter().map(|(_, v)| *v).sum();
                assert!((sum_a - sum_b).abs() < 1e-4);
                popcnt_proj_ns.push(t1.elapsed().as_nanos());
            } else {
                let t1 = Instant::now();
                let mut proj = Vec::with_capacity(2048);
                for tile in &packed.tiles {
                    tile.project_column_f64_popcnt(5, &mut proj);
                }
                let sum_b: f64 = proj.iter().map(|(_, v)| *v).sum();
                popcnt_proj_ns.push(t1.elapsed().as_nanos());

                let t0 = Instant::now();
                let mut sum_a = 0.0f64;
                for tile in &packed.tiles {
                    for local_r in 0..256usize {
                        if let Some(enc_r) = &tile.rows[local_r] {
                            for c in 0..12usize {
                                if c < enc_r.col_offsets.len() {
                                    let off = enc_r.col_offsets[c];
                                    if off != 0xFFFF {
                                        if let Some(cur) = pgx2::BncV5Cursor::open(
                                            &enc_r.storage_buf,
                                            off as usize,
                                        ) {
                                            let rec =
                                                cur.decode_record(false, &empty_map, &empty_map);
                                            if c == 5 {
                                                if let CalcValue::Number(v) = rec.value {
                                                    sum_a += v;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                assert!((sum_a - sum_b).abs() < 1e-4);
                full_decode_ns.push(t0.elapsed().as_nanos());
            }
        }
        let (fd_m, fd_min, fd_max) = median_u128(full_decode_ns);
        let (pp_m, pp_min, pp_max) = median_u128(popcnt_proj_ns);
        println!(
            "BENCH_BNC_V5_POPCNT_COL_PROJECT_4096R tiles={} full_row_decode_us={:.1} ({:.1}..{:.1}) popcnt_col_proj_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            packed.tiles.len(),
            (fd_m as f64) / 1000.0,
            (fd_min as f64) / 1000.0,
            (fd_max as f64) / 1000.0,
            (pp_m as f64) / 1000.0,
            (pp_min as f64) / 1000.0,
            (pp_max as f64) / 1000.0,
            (fd_m as f64) / (pp_m.max(1) as f64)
        );
    }

    {
        let budget = SecurityBudget::batch_corpus();
        let mut wb = pgx2::pgx2_calc::CalcWorkbook::new(budget);
        let s0 = wb
            .add_sheet("원장", 1030, 8)
            .map_err(|e| format!("{:?}", e))?;
        for r in 0..1024u32 {
            let row1 = r + 1;
            for c in 0..4u32 {
                wb.set_value(
                    s0,
                    CellCoord::new(r, c),
                    CalcValue::Number(((r + c + 1) as f64) * 2.5),
                );
            }
            let f = format!(
                "=ROUND(SUM(A{}:D{}) * 1.1 + AVERAGE(A{}:D{}), 2)",
                row1, row1, row1, row1
            );
            wb.set_formula(s0, CellCoord::new(r, 4), &f)
                .map_err(|e| format!("{:?}", e))?;
        }
        wb.set_formula(s0, CellCoord::new(1024, 4), "=E6 + E7")
            .map_err(|e| format!("{:?}", e))?;
        wb.set_formula(s0, CellCoord::new(1025, 4), "=ROUND(E1025 * 1.05, 2)")
            .map_err(|e| format!("{:?}", e))?;
        let init_stats = wb.recalc_all().map_err(|e| format!("{:?}", e))?;
        assert_eq!(init_stats.evaluated_cells, 1026);

        let mut full_recalc_ns = Vec::with_capacity(7);
        let mut dirty_dag_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            let v = 100.0 + (run as f64) * 3.0;
            if (run & 1) == 0 {
                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v));
                let t0 = Instant::now();
                let st_full = wb.recalc_all().map_err(|e| format!("{:?}", e))?;
                full_recalc_ns.push(t0.elapsed().as_nanos());
                assert_eq!(st_full.evaluated_cells, 1026);

                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v + 1.0));
                let t1 = Instant::now();
                let st_dirty = wb.recalc_dirty().map_err(|e| format!("{:?}", e))?;
                dirty_dag_ns.push(t1.elapsed().as_nanos());
                assert_eq!(st_dirty.evaluated_cells, 3);
            } else {
                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v + 1.0));
                let t1 = Instant::now();
                let st_dirty = wb.recalc_dirty().map_err(|e| format!("{:?}", e))?;
                dirty_dag_ns.push(t1.elapsed().as_nanos());
                assert_eq!(st_dirty.evaluated_cells, 3);

                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v));
                let t0 = Instant::now();
                let st_full = wb.recalc_all().map_err(|e| format!("{:?}", e))?;
                full_recalc_ns.push(t0.elapsed().as_nanos());
                assert_eq!(st_full.evaluated_cells, 1026);
            }
        }
        let (fr_m, fr_min, fr_max) = median_u128(full_recalc_ns);
        let (dd_m, dd_min, dd_max) = median_u128(dirty_dag_ns);
        println!(
            "BENCH_CALC_DIRTY_DAG_RECALC_1024F formulas=1026 full_recalc_us={:.1} ({:.1}..{:.1}) dirty_subgraph_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            (fr_m as f64) / 1000.0,
            (fr_min as f64) / 1000.0,
            (fr_max as f64) / 1000.0,
            (dd_m as f64) / 1000.0,
            (dd_min as f64) / 1000.0,
            (dd_max as f64) / 1000.0,
            (fr_m as f64) / (dd_m.max(1) as f64)
        );
    }

    {
        let budget = SecurityBudget::batch_corpus();
        let mut sheet = TableSheetModel::new("대형 다중페이지 표", 512, 6, &budget)
            .map_err(|e| format!("{:?}", e))?;
        sheet.configure_headers_footers(2, 1, 1, true, true);
        let mut merge_list = Vec::new();
        for m in 0..48u32 {
            let r = 4 + m * 10;
            if r + 4 < 510 {
                let reg = MergeRegion::new(r, 1, 3, 2);
                sheet
                    .add_merge_region(reg)
                    .map_err(|e| format!("{:?}", e))?;
                merge_list.push(reg);
            }
        }
        let mut naive_ns = Vec::with_capacity(7);
        let mut bitset_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            if (run & 1) == 0 {
                let t0 = Instant::now();
                let mut cuts_a = 0usize;
                for cut_r in 2..511u32 {
                    let mut earliest = None;
                    for r_check in 0..cut_r {
                        for c_check in 0..6u32 {
                            for reg in &merge_list {
                                if r_check >= reg.start_row
                                    && r_check < reg.start_row + (reg.row_span as u32)
                                    && c_check >= reg.start_col
                                    && c_check < reg.start_col + (reg.col_span as u32)
                                    && reg.start_row < cut_r
                                    && (reg.start_row + (reg.row_span as u32)) > cut_r
                                {
                                    earliest = Some(
                                        earliest
                                            .map_or(reg.start_row, |e: u32| e.min(reg.start_row)),
                                    );
                                }
                            }
                        }
                    }
                    if earliest.is_some() {
                        cuts_a += 1;
                    }
                }
                naive_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let mut cuts_b = 0usize;
                for cut_r in 2..511u32 {
                    if sheet
                        .merges
                        .earliest_origin_straddling_row_cut(cut_r)
                        .is_some()
                    {
                        cuts_b += 1;
                    }
                }
                let slices = sheet.slice_across_pages(620.0, 680.0, 480.0);
                assert!(!slices.is_empty());
                assert_eq!(cuts_a, cuts_b);
                bitset_ns.push(t1.elapsed().as_nanos());
            } else {
                let t1 = Instant::now();
                let mut cuts_b = 0usize;
                for cut_r in 2..511u32 {
                    if sheet
                        .merges
                        .earliest_origin_straddling_row_cut(cut_r)
                        .is_some()
                    {
                        cuts_b += 1;
                    }
                }
                let slices = sheet.slice_across_pages(620.0, 680.0, 480.0);
                assert!(!slices.is_empty());
                bitset_ns.push(t1.elapsed().as_nanos());

                let t0 = Instant::now();
                let mut cuts_a = 0usize;
                for cut_r in 2..511u32 {
                    let mut earliest = None;
                    for r_check in 0..cut_r {
                        for c_check in 0..6u32 {
                            for reg in &merge_list {
                                if r_check >= reg.start_row
                                    && r_check < reg.start_row + (reg.row_span as u32)
                                    && c_check >= reg.start_col
                                    && c_check < reg.start_col + (reg.col_span as u32)
                                    && reg.start_row < cut_r
                                    && (reg.start_row + (reg.row_span as u32)) > cut_r
                                {
                                    earliest = Some(
                                        earliest
                                            .map_or(reg.start_row, |e: u32| e.min(reg.start_row)),
                                    );
                                }
                            }
                        }
                    }
                    if earliest.is_some() {
                        cuts_a += 1;
                    }
                }
                assert_eq!(cuts_a, cuts_b);
                naive_ns.push(t0.elapsed().as_nanos());
            }
        }
        let (nv_m, nv_min, nv_max) = median_u128(naive_ns);
        let (bs_m, bs_min, bs_max) = median_u128(bitset_ns);
        println!(
            "BENCH_TABLE_MERGE_BITSET_SLICER_512R merges=48 naive_merge_cut_us={:.1} ({:.1}..{:.1}) bitset_slicer_us={:.1} ({:.1}..{:.1}) speedup={:.2}x",
            (nv_m as f64) / 1000.0,
            (nv_min as f64) / 1000.0,
            (nv_max as f64) / 1000.0,
            (bs_m as f64) / 1000.0,
            (bs_min as f64) / 1000.0,
            (bs_max as f64) / 1000.0,
            (nv_m as f64) / (bs_m.max(1) as f64)
        );
    }
    Ok(())
}
